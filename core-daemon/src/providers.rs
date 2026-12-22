//! External model sources. A route is bound to a single vault entry, never to a mutable provider alias.
use crate::{
    api::AppState,
    db::Database,
    scheduler::{Source, Ticket},
    secrets::SecretStore,
};
use anyhow::{anyhow, bail, ensure, Result};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use reqwest::Client;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    sync::{atomic::AtomicI64, Arc},
    time::Duration,
};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Model {
    id: String,
    name: String,
    context: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prompt_price_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    completion_price_micros: Option<i64>,
}
#[derive(Serialize)]
struct Account {
    id: Uuid,
    provider: String,
    active: bool,
    models: Vec<Model>,
    selected: Vec<String>,
}
#[derive(Deserialize)]
struct Add {
    provider: String,
    key: String,
}
#[derive(Deserialize)]
struct Change {
    selected: Option<Vec<String>>,
    activate: Option<bool>,
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/providers", get(list).post(add))
        .route(
            "/api/v1/providers/{id}",
            axum::routing::patch(change).delete(remove),
        )
        .route("/api/v1/providers/{id}/refresh", post(refresh))
}

fn endpoint(p: &str) -> Result<&str> {
    Ok(match p {
        #[cfg(test)]
        url if url.starts_with("http://127.0.0.1:") => url,
        "openrouter" => "https://openrouter.ai/api/v1",
        "openai" => "https://api.openai.com/v1",
        "anthropic" => "https://api.anthropic.com/v1",
        "gemini" => "https://generativelanguage.googleapis.com/v1beta",
        "groq" => "https://api.groq.com/openai/v1",
        "deepseek" => "https://api.deepseek.com",
        "mistral" => "https://api.mistral.ai/v1",
        "xai" => "https://api.x.ai/v1",
        _ => bail!("Неизвестный провайдер"),
    })
}

// No user-defined hosts or redirects: each key is checked only by its selected provider.
fn http() -> Result<Client> {
    Ok(Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .build()?)
}

fn validate_key(p: &str, key: &str) -> Result<()> {
    endpoint(p)?;
    ensure!(
        (12..=2048).contains(&key.len()) && key.bytes().all(|x| x.is_ascii_graphic()),
        "Проверьте формат ключа"
    );
    for (prefix, name) in [
        ("sk-ant-", "anthropic"),
        ("sk-or-", "openrouter"),
        ("sk-proj-", "openai"),
        ("sk-svcacct-", "openai"),
        ("gsk_", "groq"),
        ("AIza", "gemini"),
        ("AQ.", "gemini"),
        ("xai-", "xai"),
    ] {
        if key.starts_with(prefix) {
            ensure!(name == p, "Ключ не соответствует провайдеру");
            break;
        }
    }
    Ok(())
}

fn model_page(p: &str, body: &Value) -> Result<Vec<Model>> {
    let data = body[if p == "gemini" { "models" } else { "data" }]
        .as_array()
        .ok_or_else(|| anyhow!("Сервис не вернул список моделей"))?;
    Ok(data
        .iter()
        .filter_map(|m| {
            let id = if p == "gemini" {
                if !m["supportedGenerationMethods"]
                    .as_array()?
                    .iter()
                    .any(|v| v == "generateContent")
                {
                    return None;
                }
                m["name"].as_str()?.trim_start_matches("models/")
            } else {
                m["id"].as_str()?
            };
            if m["active"] == false || m["deprecated"] == true {
                return None;
            }
            if id.is_empty() || id.len() > 400 || id.chars().any(char::is_control) {
                return None;
            }
            let lower = id.to_ascii_lowercase();
            if [
                "embedding",
                "whisper",
                "moderation",
                "transcribe",
                "dall-e",
                "tts-",
                "rerank",
                "realtime",
                "gpt-image",
                "imagen-",
                "veo-",
                "sora-",
            ]
            .iter()
            .any(|x| lower.contains(x))
            {
                return None;
            }
            if m.pointer("/architecture/output_modalities")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.iter().any(|v| v == "text"))
            {
                return None;
            }
            if m.pointer("/capabilities/completion_chat")
                .and_then(Value::as_bool)
                == Some(false)
            {
                return None;
            }
            let name = ["display_name", "displayName", "name"]
                .iter()
                .find_map(|k| m[*k].as_str())
                .unwrap_or(id);
            let context = [
                "context_length",
                "inputTokenLimit",
                "max_input_tokens",
                "context_window",
                "max_context_length",
            ]
            .iter()
            .find_map(|k| m[*k].as_u64())
            .unwrap_or(0)
            .min(8_000_000) as u32;
            let prompt_price_micros = m
                .pointer("/pricing/prompt")
                .and_then(crate::budgets::parse_per_token_price_to_per_million_micros);
            let completion_price_micros = m
                .pointer("/pricing/completion")
                .and_then(crate::budgets::parse_per_token_price_to_per_million_micros);
            Some(Model {
                id: id.to_string(),
                name: name.chars().take(160).collect(),
                context,
                prompt_price_micros,
                completion_price_micros,
            })
        })
        .collect())
}

fn status_error(status: StatusCode) -> anyhow::Error {
    anyhow!(match status.as_u16() {
        401 | 403 => "Ключ отклонён или недостаточно прав",
        402 => "Недостаточно средств у провайдера",
        429 => "Лимит запросов провайдера исчерпан. Повторите позже",
        404 => "Модель или API недоступны для этого ключа",
        500..=599 => "Сервис временно недоступен",
        _ => "Провайдер отклонил запрос. Проверьте модель и параметры",
    })
}

async fn catalog(p: &str, key: &str) -> Result<Vec<Model>> {
    validate_key(p, key)?;
    let base = endpoint(p)?;
    let client = http()?;
    let request = |suffix: &str| {
        let r = client
            .get(format!("{base}/{suffix}"))
            .timeout(Duration::from_secs(15));
        match p {
            "gemini" => r.header("x-goog-api-key", key),
            "anthropic" => r
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01"),
            _ => r.bearer_auth(key),
        }
    };
    // OpenRouter also has a public catalogue. A successful public GET is not proof of validity.
    if p == "openrouter" {
        let auth = fetch(request("key")).await?;
        ensure!(auth["data"].is_object(), "Сервис не подтвердил ключ");
    }
    let mut models = vec![];
    let mut page = String::new();
    for _ in 0..30 {
        let mut r = request(if p == "openrouter" {
            "models/user"
        } else {
            "models"
        });
        if p == "gemini" {
            r = r.query(&[("pageSize", "1000")]);
            if !page.is_empty() {
                r = r.query(&[("pageToken", &page)])
            }
        } else if p == "anthropic" {
            r = r.query(&[("limit", "100")]);
            if !page.is_empty() {
                r = r.query(&[("after_id", &page)])
            }
        }
        let data = fetch(r).await?;
        models.extend(model_page(p, &data)?);
        let next = match p {
            "gemini" => data["nextPageToken"].as_str(),
            "anthropic" if data["has_more"] == true => data["last_id"].as_str(),
            _ => None,
        };
        let Some(next) = next.filter(|s| !s.is_empty()) else {
            break;
        };
        ensure!(next != page, "Ошибка пагинации провайдера");
        page = next.to_string();
    }
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models.dedup_by(|a, b| a.id == b.id);
    ensure!(
        !models.is_empty(),
        "Ключ принят, но доступных чат-моделей нет"
    );
    Ok(models)
}

async fn fetch(r: reqwest::RequestBuilder) -> Result<Value> {
    let response = r
        .send()
        .await
        .map_err(|_| anyhow!("Не удалось связаться с провайдером. Проверьте сеть"))?;
    if !response.status().is_success() {
        return Err(status_error(response.status()));
    }
    response
        .json()
        .await
        .map_err(|_| anyhow!("Некорректный ответ провайдера"))
}

fn accounts(conn: &Connection) -> Result<Vec<Account>> {
    let mut stmt =
        conn.prepare("SELECT id,provider,active,models,selected FROM api_sources ORDER BY rowid")?;
    let mut rows = stmt.query([])?;
    let mut result = vec![];
    while let Some(r) = rows.next()? {
        result.push(Account {
            id: r.get::<_, String>(0)?.parse()?,
            provider: r.get(1)?,
            active: r.get(2)?,
            models: serde_json::from_str(&r.get::<_, String>(3)?)?,
            selected: serde_json::from_str(&r.get::<_, String>(4)?)?,
        });
    }
    Ok(result)
}

fn account(conn: &Connection, id: Uuid) -> Result<Account> {
    accounts(conn)?
        .into_iter()
        .find(|a| a.id == id)
        .ok_or_else(|| anyhow!("Источник уже удалён"))
}

fn save(
    db: &Database,
    secrets: &SecretStore,
    p: &str,
    key: &str,
    models: Vec<Model>,
) -> Result<()> {
    db.with_conn(|conn| {
        let tx = conn.unchecked_transaction()?;
        let existing = accounts(&tx)?;
        for a in &existing {
            ensure!(
                secrets.provider_key(a.id)?.as_deref() != Some(key),
                "Такой ключ уже подключён"
            );
        }
        let id = Uuid::new_v4();
        let active = !existing.iter().any(|a| a.provider == p);
        tx.execute(
            "INSERT INTO api_sources VALUES (?1,?2,?3,?4,'[]')",
            params![id.to_string(), p, active, serde_json::to_string(&models)?],
        )?;
        sync_catalog_prices(&tx, &id.to_string(), &models)?;
        secrets.save_provider_key(id, key)?;
        if let Err(e) = tx.commit() {
            let _ = secrets.delete_provider_key(id);
            return Err(e.into());
        }
        Ok(())
    })
}

fn modify(db: &Database, id: Uuid, c: Change) -> Result<()> {
    db.with_conn(|conn| {
        let tx = conn.unchecked_transaction()?;
        let source = account(&tx, id)?;
        if let Some(ids) = c.selected {
            ensure!(ids.len() <= 3, "Можно выбрать не более трёх моделей");
            for (i, m) in ids.iter().enumerate() {
                ensure!(
                    !ids[..i].contains(m) && source.models.iter().any(|x| x.id == *m),
                    "Модель недоступна или уже выбрана"
                );
            }
            tx.execute(
                "UPDATE api_sources SET selected=?1 WHERE id=?2",
                params![serde_json::to_string(&ids)?, id.to_string()],
            )?;
        }
        if c.activate == Some(true) {
            tx.execute(
                "UPDATE api_sources SET active=0 WHERE provider=?1",
                [&source.provider],
            )?;
            tx.execute(
                "UPDATE api_sources SET active=1 WHERE id=?1",
                [id.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(())
    })
}

fn forget(db: &Database, secrets: &SecretStore, id: Uuid) -> Result<()> {
    db.with_conn(|conn| {
        let tx = conn.unchecked_transaction()?;
        let old = account(&tx, id)?;
        let original = secrets.provider_key(id)?;
        tx.execute("DELETE FROM api_sources WHERE id=?1", [id.to_string()])?;
        let now = chrono::Utc::now().timestamp_millis();
        crate::budgets::mark_key_revoked(&tx, &id.to_string(), now)?;
        crate::timers::cancel_for_revoked_key(&tx, &id.to_string(), now)?;
        if old.active {
            tx.execute(
                "UPDATE api_sources SET active=1 WHERE rowid=(
                    SELECT MIN(rowid) FROM api_sources WHERE provider=?1
                )",
                [old.provider],
            )?;
        }
        secrets.delete_provider_key(id)?;
        if let Err(e) = tx.commit() {
            if let Some(key) = original {
                secrets.save_provider_key(id, &key)?;
            }
            return Err(e.into());
        }
        Ok(())
    })
}

fn answer(db: &Database, action: Result<()>) -> Response {
    match action.and_then(|_| db.with_conn(accounts)) {
        Ok(data) => Json(data).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":e.to_string()})),
        )
            .into_response(),
    }
}
async fn list(State(st): State<Arc<AppState>>) -> Response {
    answer(&st.db, Ok(()))
}
async fn add(State(st): State<Arc<AppState>>, Json(input): Json<Add>) -> Response {
    let key = input.key.trim();
    let checked = async {
        validate_key(&input.provider, key)?;
        // Reject reused credentials before attempting a network request, even under another label.
        st.db.with_conn(|conn| {
            for a in accounts(conn)? {
                ensure!(
                    st.secrets.provider_key(a.id)?.as_deref() != Some(key),
                    "Такой ключ уже подключён"
                );
            }
            Ok(())
        })?;
        let models = catalog(&input.provider, key).await?;
        save(&st.db, &st.secrets, &input.provider, key, models)
    };
    answer(
        &st.db,
        tokio::time::timeout(Duration::from_secs(45), checked)
            .await
            .unwrap_or_else(|_| Err(anyhow!("Время проверки истекло"))),
    )
}
async fn change(
    State(st): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
    Json(c): Json<Change>,
) -> Response {
    answer(&st.db, modify(&st.db, id, c))
}
async fn remove(State(st): State<Arc<AppState>>, Path(id): Path<Uuid>) -> Response {
    answer(&st.db, forget(&st.db, &st.secrets, id))
}
async fn refresh(State(st): State<Arc<AppState>>, Path(id): Path<Uuid>) -> Response {
    let update = async {
        let old = st.db.with_conn(|conn| account(conn, id))?;
        let key = st
            .secrets
            .provider_key(id)?
            .ok_or_else(|| anyhow!("Ключ не найден в хранилище"))?;
        let models = catalog(&old.provider, &key).await?;
        st.db.with_conn(|conn| {
            let mut latest = account(conn, id)?;
            latest
                .selected
                .retain(|m| models.iter().any(|v| v.id == *m));
            conn.execute(
                "UPDATE api_sources SET models=?1, selected=?2 WHERE id=?3",
                params![
                    serde_json::to_string(&models)?,
                    serde_json::to_string(&latest.selected)?,
                    id.to_string()
                ],
            )?;
            sync_catalog_prices(conn, &id.to_string(), &models)?;
            Ok(())
        })
    };
    answer(
        &st.db,
        tokio::time::timeout(Duration::from_secs(45), update)
            .await
            .unwrap_or_else(|_| Err(anyhow!("Время обновления истекло"))),
    )
}

fn resolve(db: &Database, route: &str) -> Result<(Uuid, String, Model)> {
    let (id, model) = route
        .strip_prefix("api:")
        .and_then(|s| s.split_once(':'))
        .ok_or_else(|| anyhow!("Неверный идентификатор модели"))?;
    let source = db.with_conn(|conn| account(conn, id.parse()?))?;
    ensure!(
        source.active,
        "Выбран другой ключ этого провайдера. Выберите модель заново"
    );
    ensure!(
        source.selected.iter().any(|s| s == model),
        "Выберите модель в библиотеке"
    );
    let item = source
        .models
        .into_iter()
        .find(|m| m.id == model)
        .ok_or_else(|| anyhow!("Модель отсутствует в каталоге"))?;
    Ok((source.id, source.provider, item))
}
pub fn context(db: &Database, route: &str) -> Result<u32> {
    let (_, _, m) = resolve(db, route)?;
    Ok(if m.context == 0 { 8192 } else { m.context })
}

fn prepare(p: &str, m: &str, mut body: Value) -> Result<Value> {
    let fields = body
        .as_object_mut()
        .ok_or_else(|| anyhow!("Не удалось собрать запрос"))?;
    fields.retain(|k, v| {
        !v.is_null()
            && matches!(
                k.as_str(),
                "messages"
                    | "stream"
                    | "temperature"
                    | "top_p"
                    | "max_tokens"
                    | "tools"
                    | "reasoning_effort"
                    | "stream_options"
            )
    });
    fields.insert("model".into(), m.into());
    if !matches!(p, "openai" | "groq" | "openrouter" | "deepseek") {
        fields.remove("reasoning_effort");
    }
    if matches!(p, "anthropic" | "gemini" | "mistral") {
        fields.remove("stream_options");
    }
    if p == "anthropic" {
        fields.remove("top_p");
        fields.remove("temperature");
    }
    if p == "openai" {
        if let Some(max) = fields.remove("max_tokens") {
            fields.insert("max_completion_tokens".into(), max);
        }
        if m.starts_with("gpt-5") || m.starts_with('o') {
            fields.remove("temperature");
            fields.remove("top_p");
        }
    }
    Ok(body)
}

fn sync_catalog_prices(conn: &Connection, key_id: &str, models: &[Model]) -> Result<()> {
    let now = chrono::Utc::now().timestamp_millis();
    for m in models {
        if let (Some(prompt), Some(completion)) = (m.prompt_price_micros, m.completion_price_micros) {
            crate::budgets::upsert_model_price_conn(
                conn,
                key_id,
                &m.id,
                prompt,
                completion,
                "USD",
                "catalog",
                now,
            )?;
        }
    }
    Ok(())
}

/// Turns attachment markers into image parts, in user messages only: cloud APIs refuse pictures in any
/// other role. True if at least one picture went in.
fn attach_images(body: &mut Value) -> bool {
    let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut attached = false;
    // In textual tool mode a tool's output travels as a user message: a marker inside it (from a web page or a
    // file) is not an attachment of the user's and must not pull a stored picture into the request.
    let from_user = |m: &&mut Value| m["role"] == "user" && !m["content"].as_str().is_some_and(|c| c.starts_with("<tool_response"));
    for message in messages.iter_mut().filter(from_user) {
        let mut one = json!({ "messages": [message.take()] });
        crate::media::inline_images(&mut one);
        *message = one["messages"][0].take();
        attached |= message["content"].is_array();
    }
    attached
}

const DROPPED_PICTURE: &str = "[пользователь приложил картинку, но она не передана: эта модель или провайдер не принимают такое изображение. Скажи об этом пользователю]";

/// The same messages as plain text, with a note where each picture was.
fn drop_images(body: &mut Value) {
    let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) else {
        return;
    };
    for message in messages {
        let Some(parts) = message["content"].as_array() else {
            continue;
        };
        let text: Vec<&str> = parts
            .iter()
            .map(|p| p["text"].as_str().unwrap_or(DROPPED_PICTURE))
            .collect();
        message["content"] = text.join("\n").into();
    }
}

/// Set on a response whose request had to leave the pictures out.
#[derive(Debug, Clone, Copy)]
pub struct ImagesDropped;

#[derive(Debug, Clone)]
pub struct ForwardBudget {
    pub attempt_id: String,
    pub kind: String,
    pub owner_approved_unknown_price: bool,
}

impl ForwardBudget {
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            attempt_id: Uuid::new_v4().to_string(),
            kind: kind.into(),
            owner_approved_unknown_price: false,
        }
    }
}

pub async fn forward_budgeted(
    st: &AppState,
    route: &str,
    body: Value,
    meta: ForwardBudget,
) -> Result<(reqwest::Response, Ticket, Option<crate::budgets::BudgetHold>)> {
    if !route.starts_with("api:") {
        let (resp, ticket) = st.backends.forward_raw(route, body).await?;
        return Ok((resp, ticket, None));
    }
    let mut ticket =
        st.backends
            .scheduler
            .submit(route, Source::Chat, Arc::new(AtomicI64::new(0)))?;
    ticket.wait().await?;
    let (id, p, m) = resolve(&st.db, route)?;
    let key = st
        .secrets
        .provider_key(id)?
        .ok_or_else(|| anyhow!("Ключ не найден в хранилище"))?;
    let mut prepared = prepare(&p, &m.id, body)?;
    let mut has_images = attach_images(&mut prepared);
    let (mut est_prompt, max_completion) = crate::budgets::estimate_request_tokens(&prepared);
    let mut hold = crate::budgets::reserve(
        &st.db,
        &crate::budgets::ReserveRequest {
            attempt_id: meta.attempt_id,
            key_id: id.to_string(),
            model_id: m.id.clone(),
            kind: meta.kind,
            estimated_prompt_tokens: est_prompt,
            max_completion_tokens: max_completion,
            owner_approved_unknown_price: meta.owner_approved_unknown_price,
        },
    )?;
    if hold.info().daily_warning || hold.info().monthly_warning {
        let info = hold.info();
        let _ = st.events_tx.send(crate::api::HostEvent::BudgetWarning {
            key_id: info.key_id.clone(),
            daily_warning: info.daily_warning,
            monthly_warning: info.monthly_warning,
            currency: info.currency.clone(),
        });
    }
    let suffix = if p == "gemini" {
        "openai/chat/completions"
    } else {
        "chat/completions"
    };
    let url = format!("{}/{suffix}", endpoint(&p)?);
    let client = http()?;
    let mut dropped = false;
    let mut response = loop {
        let request = client
            .post(&url)
            .bearer_auth(&key)
            .timeout(Duration::from_secs(900))
            .json(&prepared);
        // Marked before sending: dropping this future at any later point must not free the money.
        hold.mark_sent(est_prompt, max_completion);
        let response = tokio::select! {
            err=ticket.cancelled()=>return Err(err.into()),
            result=request.send()=>match result {
                Ok(response) => response,
                Err(e) => {
                    if e.is_connect() || e.is_builder() {
                        hold.mark_unsent();
                    }
                    return Err(anyhow!("Ошибка соединения с API провайдера"));
                }
            },
        };
        if response.status().is_success() {
            break response;
        }
        // Refused by the provider, so nothing is billed.
        hold.mark_unsent();
        let status = response.status();
        // A picture stays in the history, so refusing it would fail every later turn as well. Providers word
        // that refusal too differently to recognise: any rejection of the request is retried once as text.
        if has_images && matches!(status.as_u16(), 400 | 404 | 413 | 415 | 422) {
            drop_images(&mut prepared);
            est_prompt = crate::budgets::estimate_request_tokens(&prepared).0;
            (has_images, dropped) = (false, true);
            continue;
        }
        // Do not echo upstream errors or headers, which may contain credentials.
        if status == StatusCode::BAD_REQUEST {
            let reason = response.text().await.unwrap_or_default().to_lowercase();
            if reason.contains("tool") {
                bail!("API не поддерживает tools")
            }
            if reason.contains("context") {
                bail!("context length exceeded")
            }
        }
        return Err(status_error(status));
    };
    if dropped {
        response.extensions_mut().insert(ImagesDropped);
    }
    Ok((response, ticket, Some(hold)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn models() -> Vec<Model> {
        (0..4)
            .map(|i| Model {
                id: format!("test/{i}:free"),
                name: i.to_string(),
                context: 4096,
                prompt_price_micros: None,
                completion_price_micros: None,
            })
            .collect()
    }
    #[test]
    fn isolated_credentials_one_active_and_three_selections() {
        let db = Database::in_memory().unwrap();
        let vault = SecretStore::in_memory();
        save(&db, &vault, "openrouter", "one", models()).unwrap();
        assert!(save(&db, &vault, "openrouter", "one", models()).is_err());
        save(&db, &vault, "openrouter", "two", models()).unwrap();
        save(&db, &vault, "anthropic", "three", models()).unwrap();
        let sources = db.with_conn(accounts).unwrap();
        let (a, b) = (sources[0].id, sources[1].id);
        assert!(sources[0].active && !sources[1].active && sources[2].active);
        let update = |id, n, activate| {
            modify(
                &db,
                id,
                Change {
                    selected: Some(models().into_iter().take(n).map(|m| m.id).collect()),
                    activate: Some(activate),
                },
            )
        };
        assert!(update(a, 4, false).is_err());
        assert!(modify(
            &db,
            a,
            Change {
                selected: Some(vec!["unknown".into()]),
                activate: None
            }
        )
        .is_err());
        update(a, 3, false).unwrap();
        let route = format!("api:{a}:test/0:free");
        assert_eq!(context(&db, &route).unwrap(), 4096);
        assert!(resolve(&db, &format!("api:{a}:test/3:free")).is_err());
        update(b, 2, true).unwrap();
        assert!(resolve(&db, &route).is_err());
        assert!(db.with_conn(accounts).unwrap()[2].active);
        assert_eq!(vault.provider_key(b).unwrap().unwrap(), "two");
        forget(&db, &vault, b).unwrap();
        assert_eq!(source_id(&db, &route), a);
        assert!(vault.provider_key(b).unwrap().is_none());
    }
    fn source_id(db: &Database, id: &str) -> Uuid {
        resolve(db, id).unwrap().0
    }
    #[test]
    fn catalogs_are_dynamic_and_only_chat_models() {
        let page = json!({"models":[{"name":"models/future","supportedGenerationMethods":["generateContent"],"inputTokenLimit":30000},{"name":"models/embedding","supportedGenerationMethods":["embedContent"]}]});
        let models = model_page("gemini", &page).unwrap();
        assert_eq!(
            (&*models[0].id, models[0].context, models.len()),
            ("future", 30000, 1)
        );
        let omni = json!({"data":[{"id":"vendor/a:free","context_length":51200},{"id":"x","architecture":{"output_modalities":["audio"]}}]});
        assert_eq!(model_page("openrouter", &omni).unwrap().len(), 1);
        assert!(model_page("openai", &json!({"error":"bad"})).is_err());
        assert!(validate_key("openai", "sk-or-fake-test-key").is_err());
        assert!(endpoint("https://example.invalid").is_err());
        let input = json!({"model":"api:uuid:test","chat_id":"private","return_progress":true,"messages":[],"max_tokens":30});
        let body = prepare("openai", "gpt-5", input).unwrap();
        assert_eq!(
            body,
            json!({"model":"gpt-5","messages":[],"max_completion_tokens":30})
        );
    }

    async fn serve(router: Router) -> String {
        let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", tcp.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(tcp, router).await.unwrap() });
        url
    }

    /// A provider with one selected model, a stored picture and the chat marker that points at it.
    async fn picture_fixture(upstream: &str, state: &AppState) -> (String, String, String) {
        save(&state.db, &state.secrets, upstream, "fixture-valid", models()).unwrap();
        let id = state.db.with_conn(accounts).unwrap()[0].id;
        let selected = Some(vec![models()[0].id.clone()]);
        modify(&state.db, id, Change { selected, activate: None }).unwrap();
        crate::media::init(std::env::temp_dir().join("vetro-test-media"));
        let picture = Uuid::new_v4().to_string();
        let bytes = futures_util::stream::iter([Ok::<_, std::io::Error>(vec![7u8; 30_000])]);
        crate::media::store_stream(&picture, "cat.png", Some("image/png"), "test", bytes)
            .await
            .unwrap();
        let marker = format!("⟦media:{picture}|cat.png|30000⟧");
        (format!("api:{id}:{}", models()[0].id), picture, marker)
    }

    #[tokio::test]
    async fn pictures_reach_the_provider_as_image_parts() {
        let (_dir, state) = crate::remote::tests::test_state();
        let calls = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let captured = calls.clone();
        let upstream = serve(Router::new().route(
            "/chat/completions",
            post(move |Json(body): Json<Value>| async move {
                captured.lock().unwrap().push(body);
                Json(json!({"choices":[{"message":{"content":"a cat"}}]}))
            }),
        ))
        .await;
        let (route, picture, marker) = picture_fixture(&upstream, &state).await;
        let body = json!({"messages":[
            {"role":"assistant","content":marker},
            {"role":"user","content":format!("{marker}\nwhat is this?")},
            {"role":"user","content":format!("<tool_response name=\"read_file\">\n{marker}\n</tool_response>")},
        ]});
        let (response, _ticket, _hold) =
            forward_budgeted(&state, &route, body, ForwardBudget::new("chat")).await.unwrap();
        assert!(response.status().is_success());

        let calls = calls.lock().unwrap();
        let sent = &calls[0]["messages"];
        assert_eq!(sent[1]["content"][0]["type"], "image_url", "{sent}");
        assert!(sent[1]["content"][0]["image_url"]["url"].as_str().unwrap().starts_with("data:image/png;base64,"));
        assert_eq!(sent[1]["content"][1]["text"], "\nwhat is this?");
        // Cloud APIs refuse pictures outside user messages, and a tool's output is not the user's attachment.
        assert!(sent[0]["content"].is_string() && sent[2]["content"].is_string(), "{sent}");
        // 30 000 bytes of picture are 40 000 of base64: counted as text they would reserve 13 000 tokens.
        let estimate = crate::budgets::estimate_request_tokens(&calls[0]).0;
        assert!((1_000..8_000).contains(&estimate), "{estimate}");
        std::fs::remove_file(crate::media::data_path(&picture).unwrap()).unwrap();
    }

    /// A model without vision: the chat keeps the picture in its history, and every turn must still be answered.
    #[tokio::test]
    async fn a_model_without_vision_answers_from_text_on_every_turn() {
        let (_dir, state) = crate::remote::tests::test_state();
        let calls = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let captured = calls.clone();
        let upstream = serve(Router::new().route(
            "/chat/completions",
            post(move |Json(body): Json<Value>| async move {
                let pictures = body["messages"].to_string().contains("image_url");
                captured.lock().unwrap().push(body);
                if pictures {
                    // The wording of a real provider that does not say "image" in a helpful way.
                    return (StatusCode::BAD_REQUEST, "messages[1].content must be a string").into_response();
                }
                "data: {\"choices\":[{\"delta\":{\"content\":\"text-answer\"}}]}\n\ndata: [DONE]\n\n".into_response()
            }),
        ))
        .await;
        let (route, picture, marker) = picture_fixture(&upstream, &state).await;
        let host = serve(crate::agent::routes().with_state(state.clone())).await;
        let client = Client::builder().no_proxy().build().unwrap();
        let mut chat = None::<String>;
        for (turn, text) in [format!("{marker}\nwhat is this?"), "and now?".into()].iter().enumerate() {
            let result: Value = client.post(format!("{host}/api/v1/agent/runs"))
                .json(&json!({"chat_id":chat,"model":route,"text":text}))
                .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
            let chat_id = result["chat"]["id"].as_str().unwrap().to_string();
            tokio::time::timeout(Duration::from_secs(5), async {
                while state.db.list_messages(&chat_id).unwrap().len() < (turn + 1) * 2 {
                    tokio::time::sleep(Duration::from_millis(12)).await;
                }
            })
            .await
            .unwrap();
            let answer = state.db.list_messages(&chat_id).unwrap().pop().unwrap().content;
            assert!(answer.contains("text-answer"), "{answer}");
            assert!(answer.contains("Картинка не отправлена"), "the user is told: {answer}");
            chat = Some(chat_id);
        }
        let calls = calls.lock().unwrap();
        // Each turn: refused with the picture, then accepted as text with a note.
        assert_eq!(calls.len(), 4);
        for accepted in [&calls[1], &calls[3]] {
            assert!(accepted["messages"].to_string().contains("картинку, но она не передана"), "{accepted}");
        }
        std::fs::remove_file(crate::media::data_path(&picture).unwrap()).unwrap();
    }

    #[tokio::test]
    async fn verify_key_then_switch_models_mid_chat() {
        use axum::http::HeaderMap;
        let (_dir, state) = crate::remote::tests::test_state();
        let calls = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let captured = calls.clone();
        let upstream = serve(Router::new()
            .route("/models", get(|headers: HeaderMap| async move {
                if headers["authorization"] != "Bearer fixture-valid" {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                Json(json!({"data":[{"id":"one"},{"id":"two"}]})).into_response()
            }))
            .route("/chat/completions", post(move |headers: HeaderMap, Json(body):Json<Value>| async move {
                assert_eq!(headers["authorization"], "Bearer fixture-valid");
                captured.lock().unwrap().push(body.clone());
                if body["stream"] == false {
                    return Json(json!({"choices":[{"message":{"content":"summary-of-first"}}]})).into_response()
                }
                "data: {\"choices\":[{\"delta\":{\"content\":\"fixture-answer\"}}]}\n\ndata: [DONE]\n\n".into_response()
            }))).await;
        let host = serve(
            routes()
                .merge(crate::agent::routes())
                .with_state(state.clone()),
        )
        .await;
        let client = Client::builder().no_proxy().build().unwrap();
        let url = format!("{host}/api/v1/providers");
        let add = |key: &str| {
            client
                .post(&url)
                .json(&json!({"key":key,"provider":upstream}))
        };
        let failure = add("fixture-wrong").send().await.unwrap();
        assert_eq!(failure.status(), StatusCode::BAD_REQUEST);
        assert!(!failure.text().await.unwrap().contains("fixture-wrong"));
        assert!(state.db.with_conn(accounts).unwrap().is_empty());
        let sources: Value = add("fixture-valid")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(!sources.to_string().contains("fixture-valid"));
        let id = sources[0]["id"].as_str().unwrap();
        client
            .patch(format!("{url}/{id}"))
            .json(&json!({"selected":["one","two"]}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let mut chat = None::<String>;
        for (i, model) in ["one", "two", "two"].iter().enumerate() {
            let result:Value = client.post(format!("{host}/api/v1/agent/runs"))
                .json(&json!({"chat_id":chat,"model":format!("api:{id}:{model}"),"text":format!("turn-{i}")}))
                .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
            let chat_id = result["chat"]["id"].as_str().unwrap();
            chat = Some(chat_id.to_string());
            tokio::time::timeout(Duration::from_secs(5), async {
                while state.db.list_messages(chat_id).unwrap().len() < (i + 1) * 2 {
                    tokio::time::sleep(Duration::from_millis(12)).await;
                }
            })
            .await
            .unwrap();
            let rows = state.db.list_messages(chat_id).unwrap();
            assert!(
                rows.last().unwrap().content.contains("fixture-answer"),
                "{:?}",
                rows.last()
            );
            assert_eq!(rows[0].content, "turn-0");
        }
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 4);
        assert_eq!(calls[0]["model"], "one");
        assert_eq!(calls[1]["model"], "two");
        assert_eq!(calls[1]["stream"], false);
        assert!(calls[1]["messages"].to_string().contains("turn-0"));
        assert!(!calls[1]["messages"].to_string().contains("turn-1"));
        for request in &calls[2..] {
            assert_eq!(request["model"], "two");
            assert!(request["messages"].to_string().contains("summary-of-first"));
            assert!(!request["messages"].to_string().contains("turn-0"));
            assert!(request["messages"].to_string().contains("turn-1"));
        }
    }
}
