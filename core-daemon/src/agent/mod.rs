//! Agent runs. A run lives on the host, not in the app that started it: a phone can go to sleep, a PC can open the
//! same chat, and both attach to the same event stream. The loop streams the model, executes its tools in the
//! chat's own folder and stops on every question or risky action until somebody answers the card. Text typed into
//! the chat is never taken for an answer.

pub mod context;
pub mod guards;
mod catalog;
mod folder;
pub(crate) mod queue;
mod memory;
mod pipeline_run;
mod selection;
#[cfg(test)]
mod benchmark;
pub mod tools;

use crate::api::AppState;
use crate::db::{ChatMessageRecord, ChatSession};
use anyhow::{anyhow, bail, Result};
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, oneshot, watch};

const MAX_STEPS: usize = 48;
const KEEP_FINISHED: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Step {
    pub id: u32,
    /// say | think | read | list | search | write | edit | delete | command | web | ask | compact | engine
    pub kind: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// run | ok | fail | skip
    pub status: String,
    #[serde(default)]
    pub ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Usage {
    pub context: u32,
    pub used: u32,
    pub generated: u32,
    pub tps: Option<f64>,
    /// Share of the prompt already read, 0..1, while the model has not produced anything yet.
    pub reading: Option<f32>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RunState {
    pub id: String,
    pub chat_id: String,
    pub model_id: String,
    pub agent: bool,
    /// starting | reading | thinking | writing | tool | waiting | done | error | cancelled
    pub status: String,
    pub steps: Vec<Step>,
    pub pending: Option<Value>,
    pub usage: Usage,
    pub error: Option<String>,
    pub message: Option<ChatMessageRecord>,
    pub started_at_ms: i64,
    /// Photos and videos being made by this run: the chat draws a placeholder card for each.
    pub gens: Vec<crate::generation::GenState>,
}

#[derive(Default)]
struct Live {
    state: RunState,
    text: String,
    think: String,
    cursor: u64,
    recent: VecDeque<(usize, Value)>,
    replay_bytes: usize,
}

impl Live {
    // Called under the same lock as the state change and subscription. Never replay
    // a partial suffix if a large state or a long disconnect evicted the cursor.
    fn publish(&mut self, tx: &broadcast::Sender<Value>, mut event: Value) {
        self.cursor += 1;
        event["seq"] = self.cursor.into();
        let size = event.to_string().len();
        self.replay_bytes += size;
        self.recent.push_back((size, event.clone()));
        while self.recent.len() > 512 || self.replay_bytes > 512 * 1024 {
            if let Some((old, _)) = self.recent.pop_front() {
                self.replay_bytes -= old;
            } else { break; }
        }
        let _ = tx.send(event);
    }
}

pub struct Run {
    live: Mutex<Live>,
    tx: broadcast::Sender<Value>,
    waiting: Mutex<Option<(String, oneshot::Sender<Value>)>>,
    /// Time spent on cards: the user's, not the model's.
    waited: Mutex<Duration>,
    /// Questions the user left to the model. They are never put on a card again.
    declined: Mutex<Vec<String>>,
    cancel: watch::Sender<bool>,
    finished: Mutex<Option<Instant>>,
}

impl Run {
    fn new(state: RunState) -> Arc<Self> {
        Arc::new(Self {
            live: Mutex::new(Live { state, ..Default::default() }),
            tx: broadcast::channel(2048).0,
            waiting: Mutex::new(None),
            waited: Mutex::new(Duration::ZERO),
            declined: Mutex::new(vec![]),
            cancel: watch::channel(false).0,
            finished: Mutex::new(None),
        })
    }

    fn active(&self) -> bool {
        self.finished.lock().unwrap().is_none()
    }

    // Events are sent while `live` is locked, so a subscriber that takes a snapshot under the same lock can
    // neither miss an event nor see one twice.
    fn change(&self, f: impl FnOnce(&mut RunState)) {
        let mut live = self.live.lock().unwrap();
        f(&mut live.state);
        let event = json!({ "t": "state", "state": live.state });
        live.publish(&self.tx, event);
    }

    fn status(&self, status: &str) {
        if self.live.lock().unwrap().state.status != status {
            self.change(|s| s.status = status.into());
        }
    }

    fn push_text(&self, d: &str) {
        if d.is_empty() { return }
        let mut live = self.live.lock().unwrap();
        live.text.push_str(d);
        let event = json!({ "t": "text", "d": d });
        live.publish(&self.tx, event);
    }

    fn push_think(&self, d: &str) {
        if d.is_empty() { return }
        let mut live = self.live.lock().unwrap();
        live.think.push_str(d);
        let event = json!({ "t": "think", "d": d });
        live.publish(&self.tx, event);
    }

    fn clear(&self) {
        let mut live = self.live.lock().unwrap();
        live.text.clear();
        live.think.clear();
        let event = json!({ "t": "clear" });
        live.publish(&self.tx, event);
    }

    fn usage(&self, f: impl FnOnce(&mut Usage)) {
        let mut live = self.live.lock().unwrap();
        f(&mut live.state.usage);
        let event = json!({ "t": "usage", "usage": live.state.usage });
        live.publish(&self.tx, event);
    }

    pub fn step(&self, kind: &str, title: impl Into<String>) -> u32 {
        let mut id = 0;
        self.change(|s| {
            id = s.steps.last().map_or(1, |x| x.id + 1);
            s.steps.push(Step { id, kind: kind.into(), title: title.into(), status: "run".into(), ..Default::default() });
        });
        id
    }

    pub fn update(&self, id: u32, f: impl FnOnce(&mut Step)) {
        self.change(|s| {
            if let Some(step) = s.steps.iter_mut().find(|x| x.id == id) {
                f(step);
            }
        });
    }

    fn subscribe(&self, after: Option<u64>) -> (VecDeque<Value>, broadcast::Receiver<Value>) {
        let live = self.live.lock().unwrap();
        let rx = self.tx.subscribe();
        if let Some(cursor) = after {
            let available = live.cursor - live.recent.len() as u64;
            if (available..=live.cursor).contains(&cursor) &&
                (cursor < live.cursor || !matches!(live.state.status.as_str(), "done" | "error" | "cancelled")) {
                let skip = (cursor - available) as usize;
                return (live.recent.iter().skip(skip).map(|(_, event)| event.clone()).collect(), rx);
            }
        }
        let snap = json!({ "t": "snap", "seq": live.cursor, "state": live.state, "text": live.text, "think": live.think });
        (VecDeque::from([snap]), rx)
    }

    /// Puts a card in front of the user and waits for an answer to that very card.
    pub async fn ask(&self, mut card: Value) -> Value {
        let id = uuid::Uuid::new_v4().to_string();
        card["id"] = id.clone().into();
        let (tx, rx) = oneshot::channel();
        *self.waiting.lock().unwrap() = Some((id, tx));
        self.change(|s| {
            s.pending = Some(card);
            s.status = "waiting".into();
        });
        let asked = Instant::now();
        let answer = rx.await.unwrap_or_else(|_| json!({ "decision": "reject", "skipped": true }));
        *self.waited.lock().unwrap() += asked.elapsed();
        self.change(|s| {
            s.pending = None;
            s.status = "tool".into();
        });
        answer
    }
}

#[derive(Default)]
pub struct AgentHub {
    // Serialize the check-and-register step with edits and branch selection.
    pub(crate) starting: Mutex<()>,
    runs: Mutex<HashMap<String, Arc<Run>>>,
}

impl AgentHub {
    fn get(&self, id: &str) -> Option<Arc<Run>> {
        self.runs.lock().unwrap().get(id).cloned()
    }

    pub fn active_in(&self, chat_id: &str) -> bool {
        self.runs.lock().unwrap().values().any(|r| r.active() && r.live.lock().unwrap().state.chat_id == chat_id)
    }

    fn insert(&self, id: &str, run: Arc<Run>) {
        let mut runs = self.runs.lock().unwrap();
        runs.retain(|_, r| r.finished.lock().unwrap().is_none_or(|t| t.elapsed() < KEEP_FINISHED));
        runs.insert(id.into(), run);
    }
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/agent/queue/{chat}", get(queue::list).post(queue::enqueue))
        .route("/api/v1/agent/queue/{chat}/resume", post(queue::resume))
        .route("/api/v1/agent/queue/{chat}/{request}", axum::routing::delete(queue::remove))
        .route("/api/v1/agent/receipt", post(queue::lookup))
        .route("/api/v1/agent/revisions", post(start_run))
        .route("/api/v1/agent/runs", get(list_runs).post(start_run))
        .route("/api/v1/agent/runs/{id}", axum::routing::delete(cancel_run))
        .route("/api/v1/agent/runs/{id}/progress", get(run_progress))
        .route("/api/v1/agent/runs/{id}/events", get(run_events))
        .route("/api/v1/agent/runs/{id}/answer", post(answer_run))
}

fn fail(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StartRun {
    pub request_id: Option<String>,
    pub after_run: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub chat_id: Option<String>,
    #[serde(default)]
    pub text: String,
    pub model: String,
    #[serde(default)]
    pub agent: bool,
    /// Override the host default for one run (e.g. a small model or an A/B comparison).
    #[serde(default)]
    pub forget: Option<bool>,
    /// Runs the last user message again after an error, without adding a new one.
    #[serde(default)]
    pub retry: bool,
    #[serde(default)]
    pub revision_target: Option<String>,
    #[serde(default)]
    pub expected_last: Option<String>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub top_p: Option<f32>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    /// Narrows the tools of a run started without the user watching (a timer). It can only take away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<RunLimits>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RunLimits {
    pub allow_network: bool,
    pub allow_tools: Vec<String>,
}

impl RunLimits {
    /// Tools that stay on this computer and cannot widen their own permissions.
    const LOCAL: [&'static str; 15] = [
        "list_files", "read_file", "search_files", "write_file", "edit_file", "splice_edit", "delete_file",
        "file_map", "context_map", "peek", "ask_user", "forget", "load_skill", "timer_list", "timer_cancel",
    ];

    pub fn permits(&self, tool: &str) -> bool {
        // A deferred run must never schedule another one with wider permissions.
        if tool == "timer_set" {
            return false;
        }
        if matches!(tool, "ask_user" | "forget") {
            return true;
        }
        (self.allow_network || Self::LOCAL.contains(&tool))
            && (self.allow_tools.is_empty() || self.allow_tools.iter().any(|t| t == tool))
    }
}

/// Secrets leave the message before it is titled, fingerprinted, queued or stored.
fn scrub(req: &mut StartRun) {
    let (clean, findings) = crate::trust::sanitize::SanitizedText::from_untrusted(&req.text);
    if !findings.is_empty() {
        tracing::warn!(count = findings.len(), "Redacted secret(s) from an incoming message");
        req.text = clean.into_string();
    }
}

async fn start_run(State(st): State<Arc<AppState>>, Json(mut req): Json<StartRun>) -> Response {
    scrub(&mut req);
    let _starting = st.agent.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if req.after_run.is_some() {
        return fail(StatusCode::BAD_REQUEST, "Используйте очередь чата");
    }
    match queue::receipt(&st, &req) {
        Ok(Some(response)) => return response,
        Ok(None) => (),
        Err(e) => return fail(StatusCode::CONFLICT, e.to_string()),
    }
    begin_locked(st.clone(), req, false)
}

// Call only under AgentHub::starting. Register the next run before releasing the gate.
fn begin_locked(st: Arc<AppState>, req: StartRun, from_queue: bool) -> Response {
    if req.text.trim().is_empty() && !req.retry {
        return fail(StatusCode::BAD_REQUEST, "Пустое сообщение");
    }
    let now = chrono::Utc::now().timestamp_millis();
    let chats = st.db.list_chats().unwrap_or_default();
    let existing_chat = req.chat_id.as_ref().and_then(|id| chats.iter().find(|c| &c.id == id)).cloned();
    let target_proj_for_slash = existing_chat
        .as_ref()
        .and_then(|c| c.project_id.clone())
        .or_else(|| req.project_id.clone());

    // Stage 11: Check if `/slash-command <input>` matches an enabled local deterministic mini-app
    // BEFORE requiring any running LLM or external API key (executes with 0 LLM calls even offline!).
    let matched_mini_app = if !req.retry {
        let trimmed = req.text.trim_start();
        if let (Some(rest), Some(pid)) = (trimmed.strip_prefix('/'), target_proj_for_slash.as_deref()) {
            let split_at = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let cmd_name = &rest[..split_at];
            let app_input = rest[split_at..].trim().to_owned();
            crate::apps::runtime::find_enabled_by_slash(&st.db, pid, cmd_name)
                .ok()
                .flatten()
                .map(|app| (app, app_input))
        } else {
            None
        }
    } else {
        None
    };

    if matched_mini_app.is_none() && req.model.starts_with("api:") {
        if let Err(e) = crate::providers::context(&st.db, &req.model) {
            return fail(StatusCode::BAD_REQUEST, e.to_string());
        }
    }
    let pipeline = match req.model.strip_prefix(pipeline_run::ROUTE) {
        Some(id) => match pipeline_run::load(&st.db, id) {
            Ok(graph) => Some(graph),
            Err(e) => return fail(StatusCode::BAD_REQUEST, e.to_string()),
        },
        None => None,
    };
    let chat = match existing_chat {
        Some(c) => c,
        None if req.retry || req.chat_id.is_some() => return fail(StatusCode::NOT_FOUND, "Чат не найден"),
        None => {
            if let Some(project) = req.project_id.as_deref() {
                if let Err(e) = crate::projects::root(&st.db, project) {
                    return fail(StatusCode::BAD_REQUEST, e.to_string());
                }
            }
            let chat = ChatSession {
                project_id: req.project_id.clone(),
                id: uuid::Uuid::new_v4().to_string(),
                title: pipeline.as_ref().map_or_else(|| context::chat_title(&req.text), |graph| graph.name.clone()),
                model_id: Some(req.model.clone()),
                created_at_ms: now,
                updated_at_ms: now,
                pinned: false,
            };
            if let Err(e) = st.db.upsert_chat(&chat) {
                return fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
            }
            chat
        }
    };
    if req.project_id.is_some() && req.project_id != chat.project_id {
        return fail(StatusCode::CONFLICT, "Чат принадлежит другому проекту");
    }
    let space = match tools::Workspace::for_project(&st, &chat.id, chat.project_id.as_deref()) {
        Ok(space) => space,
        Err(e) => return fail(StatusCode::CONFLICT, e.to_string()),
    };
    if !from_queue && queue::pending(&st.db, &chat.id).unwrap_or(true) {
        return fail(StatusCode::CONFLICT, "Сначала продолжите или очистите очередь");
    }
    if st.agent.active_in(&chat.id) {
        return fail(StatusCode::CONFLICT, "В этом чате уже идёт работа. Ответьте в карточке или остановите её");
    }
    let mut message = None;
    let mut revision = None;
    if req.retry {
        let text = (!req.text.is_empty()).then_some(req.text.as_str());
        match st.db.list_messages(&chat.id).and_then(|rows|
            crate::db::Revision::prepare(rows, req.revision_target.as_deref(), text, req.expected_last.as_deref())) {
            Ok(draft) => revision = Some(draft),
            Err(e) => return fail(StatusCode::CONFLICT, e.to_string()),
        }
    } else {
        let (clean_text, findings) = crate::trust::sanitize::SanitizedText::from_untrusted(&req.text);
        if !findings.is_empty() {
            tracing::warn!(count = findings.len(), "Redacted secret(s) before storing chat message");
        }
        let msg = ChatMessageRecord {
            id: uuid::Uuid::new_v4().to_string(),
            chat_id: chat.id.clone(),
            role: "user".into(),
            content: clean_text.into_string(),
            model_id: Some(req.model.clone()),
            created_at_ms: now,
        };
        message = Some(msg);
    }
    let id = uuid::Uuid::new_v4().to_string();
    if let Err(e) = queue::claim(&st.db, &chat.id, &req, &id, message.as_ref(), from_queue) {
        return fail(StatusCode::CONFLICT, e.to_string());
    }
    if let Some((app, app_input)) = matched_mini_app {
        return finish_direct_mini_app_run(st, id, chat, req.model, message, app, &app_input, now);
    }
    let run = Run::new(RunState {
        id: id.clone(),
        chat_id: chat.id.clone(),
        model_id: req.model.clone(),
        agent: req.agent,
        status: "starting".into(),
        started_at_ms: now,
        ..Default::default()
    });
    st.agent.insert(&id, run.clone());
    let chat_out = chat.clone();
    tokio::spawn(async move {
        let mut cancelled = run.cancel.subscribe();
        let mut worker = Worker::with_space(st.clone(), run.clone(), req, chat, space);
        worker.revision = revision;
        let outcome = tokio::select! {
            _ = cancelled.wait_for(|c| *c) => None,
            r = worker.drive() => Some(r),
        };
        worker.finish(outcome).await;
    });
    Json(json!({ "run_id": id, "chat": chat_out, "message": message })).into_response()
}

/// Stage 11: Executes an enabled deterministic mini-app directly from `/slash-command` with ZERO LLM calls
/// (`llm_calls == 0`), rendering a native `vetro-a2ui` card in chat even when all models are stopped and offline!
fn finish_direct_mini_app_run(
    st: Arc<AppState>,
    run_id: String,
    chat: ChatSession,
    model_id: String,
    user_message: Option<ChatMessageRecord>,
    app: crate::apps::runtime::PublishedMiniApp,
    input_text: &str,
    now: i64,
) -> Response {
    let run = Run::new(RunState {
        id: run_id.clone(),
        chat_id: chat.id.clone(),
        model_id: model_id.clone(),
        agent: false,
        status: "tool".into(),
        started_at_ms: now,
        ..Default::default()
    });
    st.agent.insert(&run_id, run.clone());
    let step_id = run.step(
        "tool",
        format!("Мини-приложение /{} · v{} (LLM=0)", app.slash_command, app.active_version),
    );
    let exec_res = crate::apps::runtime::execute_mini_app(&st.db, &app.app_id, input_text);
    let (step_status, body_md, mini_json) = match exec_res {
        Ok(out) if out.status == "ok" => {
            let mut md = String::new();
            if let Some(ref card) = out.a2ui {
                let items: Vec<Value> = card
                    .fields
                    .iter()
                    .map(|(l, v)| json!({ "label": l, "value": v }))
                    .collect();
                let a2ui_payload = json!({
                    "title": card.title,
                    "subtitle": card.subtitle.clone().unwrap_or_else(|| format!("v{} · 0 токенов LLM · {} мс", out.version, out.duration_ms)),
                    "items": items,
                });
                md.push_str(&format!("```vetro-a2ui\n{a2ui_payload}\n```\n"));
            } else if let Some(ref val) = out.output {
                md.push_str(&format!("```json\n{}\n```\n", serde_json::to_string_pretty(val).unwrap_or_default()));
            }
            ("ok", md, serde_json::to_value(&out).unwrap_or_default())
        }
        Ok(out) => {
            let fb_note = if let Some(ref fb) = out.fallback {
                let usd = (fb.estimated_cost_micros as f64) / 1_000_000.0;
                format!(
                    "**Детерминированный разбор `/{}` (v{}) не подошёл к формату входа** (вызовов LLM: `0`).\n\n\
                     - Причина: {}\n\
                     - Предложение: выполнить разовый вызов модели (~{} токенов, оценка стоимости этапа 7: `${:.6}` {}). Рабочая версия мини-приложения не изменена.",
                    app.slash_command, app.active_version, fb.reason, fb.estimated_prompt_tokens, usd, fb.currency
                )
            } else {
                format!("Мини-приложение `/{}` завершилось со статусом `{}` (LLM=0).", app.slash_command, out.status)
            };
            ("skip", fb_note, serde_json::to_value(&out).unwrap_or_default())
        }
        Err(e) => (
            "fail",
            format!("Ошибка запуска мини-приложения `/{}` (LLM=0): {e}", app.slash_command),
            json!({ "error": e.to_string(), "llm_calls": 0 }),
        ),
    };
    run.update(step_id, |s| {
        s.status = step_status.into();
    });
    let state = run.live.lock().unwrap().state.clone();
    let head = json!({
        "steps": state.steps,
        "ms": state.steps.first().map(|s| s.ms).unwrap_or(0),
        "tokens": 0,
        "tps": Value::Null,
        "compactions": 0,
        "status": "done",
    });
    let full_content = format!("```vetro-steps\n{head}\n```\n\n{}", body_md.trim());
    let record = ChatMessageRecord {
        id: uuid::Uuid::new_v4().to_string(),
        chat_id: chat.id.clone(),
        role: "assistant".into(),
        content: full_content,
        model_id: Some(format!("mini-app:{}", app.app_id)),
        created_at_ms: chrono::Utc::now().timestamp_millis(),
    };
    let saved = st.db.add_message(&record);
    *run.finished.lock().unwrap() = Some(Instant::now());
    run.change(|s| {
        s.pending = None;
        s.error = saved.as_ref().err().map(ToString::to_string);
        s.status = if saved.is_err() { "error" } else { "done" }.into();
        s.message = saved.is_ok().then_some(record);
    });
    if saved.is_ok() {
        queue::advance(&st, &chat.id);
    }
    Json(json!({
        "run_id": run_id,
        "chat": chat,
        "message": user_message,
        "mini_app": mini_json,
    }))
    .into_response()
}

async fn list_runs(State(st): State<Arc<AppState>>) -> Response {
    let runs = st.agent.runs.lock().unwrap();
    let list: Vec<Value> = runs
        .values()
        .filter(|r| r.active())
        .map(|r| {
            let live = r.live.lock().unwrap();
            json!({ "id": live.state.id, "chat_id": live.state.chat_id, "status": live.state.status, "waiting": live.state.pending.is_some() })
        })
        .collect();
    Json(list).into_response()
}

// Keep background clients off the token stream. No prompt, path, arguments or generated text.
async fn run_progress(State(st): State<Arc<AppState>>, UrlPath(id): UrlPath<String>) -> Response {
    let Some(run) = st.agent.get(&id) else { return StatusCode::NOT_FOUND.into_response() };
    let (mut result, message) = {
        let live = run.live.lock().unwrap();
        let state = &live.state;
        let steps: Vec<_> = state.steps.iter()
            .filter(|step| step.status == "ok" && step.ms >= 30_000)
            .map(|step| step.id).collect();
        let media: Vec<_> = state.gens.iter().filter(|gen| gen.status == "done")
            .map(|gen| json!({"id":gen.id, "kind":gen.kind})).collect();
        (json!({"status":state.status, "chat":state.chat_id, "steps":steps, "media":media}),
            state.message.as_ref().map(|m| m.id.clone()))
    };
    if let Some(message) = message {
        if let Ok(branch) = st.db.with_conn(|c| Ok(c.query_row(
            "SELECT branch_id FROM chat_messages WHERE id=?1", [message], |r| r.get::<_,Option<String>>(0)
        )?)) {
            result["branch"] = json!(branch);
            result["saved"] = json!(true);
        }
    }
    ([("cache-control", "no-store")], Json(result)).into_response()
}

async fn cancel_run(State(st): State<Arc<AppState>>, UrlPath(id): UrlPath<String>) -> Response {
    match st.agent.get(&id) {
        Some(run) => {
            run.cancel.send_replace(true);
            Json(json!({ "cancelled": true })).into_response()
        }
        None => fail(StatusCode::NOT_FOUND, "Запуск не найден"),
    }
}

async fn answer_run(State(st): State<Arc<AppState>>, UrlPath(id): UrlPath<String>, Json(body): Json<Value>) -> Response {
    let Some(run) = st.agent.get(&id) else { return fail(StatusCode::NOT_FOUND, "Запуск не найден") };
    let mut waiting = run.waiting.lock().unwrap();
    let asked = body["request_id"].as_str().unwrap_or_default();
    if waiting.as_ref().is_none_or(|(id, _)| id != asked) {
        return fail(StatusCode::CONFLICT, "На этот вопрос уже ответили");
    }
    let (_, tx) = waiting.take().unwrap();
    let _ = tx.send(body);
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
struct EventCursor { after: Option<u64> }

async fn run_events(State(st): State<Arc<AppState>>, UrlPath(id): UrlPath<String>, Query(cursor): Query<EventCursor>) -> Response {
    let Some(run) = st.agent.get(&id) else { return fail(StatusCode::NOT_FOUND, "Запуск не найден") };
    let (backlog, rx) = run.subscribe(cursor.after);
    fn terminal(v: &Value) -> bool {
        matches!(v["state"]["status"].as_str(), Some("done" | "error" | "cancelled"))
    }
    let stream = futures_util::stream::unfold((backlog, rx, run, false), |(mut backlog, mut rx, run, over)| async move {
        if over {
            return None;
        }
        let event = match backlog.pop_front() {
            Some(snap) => snap,
            None => match rx.recv().await {
                Ok(v) => v,
                // A slow client lost events: start over from a fresh snapshot.
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let (mut snap, fresh) = run.subscribe(None);
                    rx = fresh;
                    snap.pop_front()?
                }
                Err(_) => return None,
            },
        };
        let over = terminal(&event);
        let out = Ok::<_, std::convert::Infallible>(Event::default().id(event["seq"].to_string()).data(event.to_string()));
        Some((out, (backlog, rx, run, over)))
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(10))).into_response()
}

#[derive(Debug, Default, Clone)]
struct CallBuf {
    id: String,
    name: String,
    args: String,
    step: Option<u32>,
    shown: usize,
}

#[derive(Debug, Default)]
struct Reply {
    text: String,
    calls: Vec<CallBuf>,
    finish: String,
}

/// Collects deltas and forwards them in small batches, so a fast model does not flood a phone with events.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) { self.0.abort() }
}

struct Pacer {
    text: String,
    think: String,
    last: Instant,
}

impl Pacer {
    fn flush(&mut self, run: &Run, force: bool) {
        if force || self.last.elapsed() > Duration::from_millis(70) {
            run.push_think(&std::mem::take(&mut self.think));
            run.push_text(&std::mem::take(&mut self.text));
            self.last = Instant::now();
        }
    }
}

pub struct Worker {
    pub st: Arc<AppState>,
    pub run: Arc<Run>,
    req: StartRun,
    chat: ChatSession,
    pub space: tools::Workspace,
    history: Vec<Value>,
    /// Everything since the user's latest message: assistant tool calls and tool results.
    tail: Vec<Value>,
    summary: String,
    run_summary: String,
    native_tools: bool,
    /// Real tokens per estimated token, learned from the server's own counts.
    ratio: f64,
    ctx: u32,
    /// Thinking level when the user left it on Auto.
    default_effort: Option<&'static str>,
    generated: u32,
    started: Instant,
    before: HashMap<String, (u64, u128)>,
    compactions: u32,
    memory: memory::Memory,
    selection: selection::Selection,
    catalog: Mutex<std::collections::BTreeSet<String>>,
    revision: Option<crate::db::Revision>,
}

impl Worker {
    #[cfg(test)]
    fn new(st: Arc<AppState>, run: Arc<Run>, req: StartRun, chat: ChatSession) -> Self {
        let space = tools::Workspace::for_project(&st, &chat.id, chat.project_id.as_deref()).unwrap();
        Self::with_space(st,run,req,chat,space)
    }

    fn with_space(st: Arc<AppState>, run: Arc<Run>, req: StartRun, chat: ChatSession, space: tools::Workspace) -> Self {
        let before = space.listing().into_iter().map(|f| (f.path, (f.size, f.modified))).collect();
        Self {
            st, run, req, chat, space, before, selection: Default::default(), revision: None, catalog: Default::default(),
            history: vec![], tail: vec![], summary: String::new(), run_summary: String::new(),
            native_tools: true, ratio: 1.0, ctx: 8192, default_effort: None, generated: 0, started: Instant::now(), compactions: 0, memory: Default::default(),
        }
    }

    pub(crate) fn permits(&self, tool: &str) -> bool {
        self.req.limits.as_ref().is_none_or(|limits| limits.permits(tool))
    }

    async fn ensure_model(&mut self) -> Result<()> {
        if self.req.model.is_empty() || self.req.model == "auto" {
            let running = self.st.backends.list_running().await;
            self.req.model = running.first().map(|m| m.model_id.clone()).ok_or_else(|| anyhow!("Нет запущенной модели"))?;
        }
        if self.req.model.starts_with("api:") {
            self.ctx = crate::providers::context(&self.st.db, &self.req.model)?;
            self.run.usage(|u| u.context = self.ctx);
            return Ok(());
        }
        let info = match self.st.backends.get_running(&self.req.model).await {
            Some(info) => info,
            None => {
                let step = self.run.step("engine", "Запускаю модель");
                let t = Instant::now();
                let started = crate::api::launch_model(&self.st, &self.req.model).await;
                self.run.update(step, |s| {
                    s.ms = t.elapsed().as_millis() as u64;
                    s.status = if started.is_ok() { "ok" } else { "fail" }.into();
                });
                started.map_err(|(_, msg)| anyhow!(msg))?
            }
        };
        // PolyStrata starts Qwen4 at "high": a minute of thinking before a simple answer. Auto means quick here.
        // Magnitude starts at "high" too.
        self.default_effort = (info.backend == crate::backends::polystrata::ID || info.backend == crate::backends::magnitude::ID)
            .then_some("low");
        self.ctx = info.context_length.max(2048);
        self.run.usage(|u| u.context = info.context_length);
        Ok(())
    }

    async fn drive(&mut self) -> Result<String> {
        let scope = self.chat.project_id.clone().unwrap_or_else(|| self.chat.id.clone());
        self.st.inference.virtualizer.reset_run_budget(&scope);
        if let Some(id) = self.req.model.strip_prefix(pipeline_run::ROUTE).map(str::to_owned) {
            return self.run_pipeline(&id).await;
        }
        self.ensure_model().await?;
        if let Some(boundary) = self.load_history()? {
            self.migrate_context(boundary).await?;
        }
        let mut tool_defs = tools::definitions(&self.st, self.req.agent, self.req.model.starts_with("api:"));
        tool_defs.retain(|d| self.permits(d["function"]["name"].as_str().unwrap_or_default()));
        self.memory.enabled = self.req.agent && self.req.forget.unwrap_or_else(|| {
            let settings = self.st.db.load_settings().unwrap_or_default();
            settings.agent_forget_enabled && !settings.agent_forget_excluded_models.contains(&self.req.model)
        });
        if self.memory.enabled { tool_defs.push(memory::definition()); }
        let mut invalid_forgets = 0;
        let mut nudged = false;
        let mut overflow_retries = 0;
        for turn in 0..MAX_STEPS {
            self.memory.turn = turn;
            let current = selection::select(self, &tool_defs).await;
            self.make_room(&current, false).await?;
            let last_chance = turn + 1 == MAX_STEPS;
            let reply = match self.stream(if last_chance { &[] } else { &current }).await {
                Ok(r) => r,
                Err(e) if overflow_retries < 2 && context::is_overflow(&e.to_string()) => {
                    overflow_retries += 1;
                    self.make_room(&current, true).await?;
                    continue;
                }
                Err(e) => return Err(e),
            };
            if reply.calls.is_empty() {
                if !nudged && self.req.agent && context::asks_in_text(&reply.text) {
                    nudged = true;
                    self.park_text("say");
                    self.tail.push(json!({ "role": "assistant", "content": reply.text }));
                    self.tail.push(json!({ "role": "user", "content": context::NUDGE_CARD }));
                    continue;
                }
                if reply.text.trim().is_empty() {
                    if nudged || last_chance {
                        bail!(if reply.finish == "length" { "Модель исчерпала лимит токенов на размышления и не дала ответа. Увеличьте Max tokens или контекст" } else { "Модель вернула пустой ответ" });
                    }
                    nudged = true;
                    self.tail.push(json!({ "role": "user", "content": context::NUDGE_REPORT }));
                    continue;
                }
                return Ok(reply.text);
            }
            self.record_calls(&reply);
            for call in reply.calls {
                self.selection.step(&call.name, &call.args);
                let (key, permitted) = self.memory.permit(&call.name, &call.args);
                let step = call.step.unwrap_or_else(|| self.run.step(tools::kind_of(&call.name), tools::live_title(&call.name, &call.args)));
                let t = Instant::now();
                let waited = *self.run.waited.lock().unwrap();
                self.run.status("tool");
                let mut out = if !permitted {
                    tools::ToolOut::fail("Этот же вызов с теми же аргументами уже выполнялся дважды. Измени подход или заверши работу отчётом.")
                } else if call.name == "forget" {
                    self.memory.forget(&mut self.tail, &call.args)
                } else {
                    tools::execute(self, step, &call.name, &call.args).await
                };
                // Small models can get stuck retrying IDs lost to automatic compaction.
                if call.name == "forget" && self.memory.enabled {
                    if out.status == "ok" {
                        invalid_forgets = 0;
                    } else {
                        invalid_forgets += 1;
                        if invalid_forgets >= 2 {
                            self.memory.flush(&mut self.tail, true);
                            self.memory.enabled = false;
                            tool_defs.retain(|tool| tool["function"]["name"] != "forget");
                            out.text.push_str(" До конца задачи forget отключён. Продолжай основную задачу. Контекст сожмётся автоматически при необходимости.");
                            out.title = Some("Освобождение контекста приостановлено до конца задачи".into());
                        }
                    }
                }
                let waited = *self.run.waited.lock().unwrap() - waited;
                self.run.update(step, |s| {
                    s.ms = t.elapsed().saturating_sub(waited).as_millis() as u64;
                    s.status = out.status.into();
                    if let Some(title) = &out.title { s.title = title.clone() }
                    if let Some(path) = &out.path { s.path = Some(path.clone()) }
                    if out.diff.is_some() { s.diff = out.diff.clone() }
                    if !out.detail.is_empty() { s.detail = out.detail.clone() }
                });
                let limit = (self.ctx as usize * 3 / 4).clamp(2500, 16_000);
                // Cleaned before it is cut: the cut may fall inside a key and leave a tail the filter cannot recognise.
                let (clean, found) = crate::trust::sanitize::SanitizedText::from_untrusted(&out.text);
                if !found.is_empty() {
                    tracing::warn!(tool = %call.name, count = found.len(), "Redacted secret(s) in tool output");
                }
                let body = self.memory.label(self.tail.len(), if self.selection.direct.contains_key(&call.name) { "mcp_call" } else { &call.name }, key, if permitted { out.status } else { "skip" }, context::clip(clean.as_str(), limit));
                self.record_result(&call, body);
            }
        }
        bail!("Достигнут предел в {MAX_STEPS} шагов")
    }

    // Switch on the first send, never when browsing a model list. The complete original
    // transcript stays in SQLite. Commit the new boundary only after a usable summary.
    async fn migrate_context(&mut self, boundary: i64) -> Result<()> {
        let step = self.run.step("compact", "Переношу контекст в новую модель");
        let start = Instant::now();
        let n = self.history.len() - 1;
        let result = self.summarise(&self.summary, &self.history[..n]).await;
        let detail = match result {
            Ok(summary) => {
                if self.revision.is_none() { self.st.db.save_chat_summary(&self.chat.id, boundary, &summary)?; }
                self.summary = summary;
                self.history.drain(..n);
                self.compactions += 1;
                "Предыдущая переписка перенесена в сводку"
            }
            Err(_) => "Сводка недоступна, использую историю диалога",
        };
        self.run.update(step, |s| {
            s.status = "ok".into();
            s.detail = detail.into();
            s.ms = start.elapsed().as_millis() as u64;
        });
        Ok(())
    }

    fn load_history(&mut self) -> Result<Option<i64>> {
        let rows = match &self.revision {
            Some(draft) => draft.rows.clone(),
            None => self.st.db.list_messages(&self.chat.id)?,
        };
        let saved = self.st.db.chat_summary(&self.chat.id)?.filter(|(ts,_)|
            self.revision.is_none() || rows.last().is_some_and(|r| r.created_at_ms > *ts));
        let cut = saved.as_ref().map_or(0, |s| s.0);
        self.summary = saved.map(|s| s.1).unwrap_or_default();
        let space = &self.space;
        let (agent, ctx) = (self.req.agent, self.ctx);
        self.history = context::history(&rows, cut, |expanded| {
            if agent { tools::materialize(space, &expanded) } else { tools::inline_files(&expanded, ctx) }
        });
        // Checked after joining: a failed turn leaves no answer, so its text arrives together with the next one.
        for message in self.history.iter_mut().filter(|m| m["role"] == "user") {
            let text = message["content"].as_str().unwrap_or_default().to_string();
            message["content"] = tools::fit_message(agent.then_some(space), text, ctx).into();
        }
        if self.history.is_empty() {
            bail!("Нет сообщения для ответа");
        }
        let last = rows.iter().rev().find(|r| r.role == "user");
        if self.req.agent {
            self.selection.init(last.map_or(&self.req.text, |row| &row.content), &self.before);
        }
        let prev = rows.iter().rev().find(|r| r.role == "assistant" && r.created_at_ms > cut);
        Ok(match (prev, last) {
            (Some(prev), Some(last)) if self.history.len() >= 2
                && prev.created_at_ms < last.created_at_ms
                && prev.model_id.as_deref().is_some_and(|id| id != self.req.model) => Some(prev.created_at_ms),
            _ => None,
        })
    }

    fn messages(&self, tool_defs: &[Value]) -> Vec<Value> {
        let mut system = context::system_prompt(self.req.agent, self.req.model.starts_with("api:"), &self.space, &self.st, self.chat.project_id.as_deref());
        let can_forget = self.memory.enabled && tool_defs.iter().any(|t| t["function"]["name"] == "forget");
        if can_forget {
            system.push_str(memory::GUIDE);
        }
        if !self.native_tools && !tool_defs.is_empty() {
            system.push_str(&context::textual_tools(tool_defs));
        }
        if !self.summary.is_empty() {
            system.push_str(&format!("\n\n## Краткое содержание более ранней переписки\n{}", self.summary));
        }
        if !self.run_summary.is_empty() {
            system.push_str(&format!("\n\n## Что уже сделано в текущей задаче\n{}", self.run_summary));
        }
        let mut out = vec![json!({ "role": "system", "content": system })];
        out.extend(self.history.iter().cloned());
        out.extend(self.tail.iter().cloned());
        // Volatile hints belong only to this request, after the cacheable prefix.
        if can_forget {
            let cost = self.cost(&out, tool_defs);
            if let Some(hint) = self.memory.hint(&self.tail, cost, self.ctx, self.ratio) {
                if let Some(last) = out.last_mut().filter(|m| {
                    (m["role"] == "tool" && m["name"] != "forget") ||
                        m["content"].as_str().is_some_and(|s| s.starts_with("<tool_response ") && !s.starts_with("<tool_response name=\"forget\">") && s.ends_with("</tool_response>"))
                }) {
                    let text = last["content"].as_str().unwrap_or_default();
                    last["content"] = format!("{text}\n{hint}").into();
                }
            }
        }
        out
    }

    fn estimate(&self, tool_defs: &[Value]) -> u32 {
        self.cost(&self.messages(tool_defs), tool_defs)
    }

    fn cost(&self, messages: &[Value], tool_defs: &[Value]) -> u32 {
        let tools: usize = if self.native_tools { tool_defs.iter().map(context::tokens_of).sum() } else { 0 };
        let total: usize = messages.iter().map(context::tokens_of).sum::<usize>() + tools;
        (total as f64 * self.ratio) as u32
    }

    /// Auto-compaction. Old tool output goes first because it costs nothing to drop; then the model itself
    /// summarises earlier turns (kept in the database for the next message) and earlier steps of this run.
    async fn make_room(&mut self, tool_defs: &[Value], force: bool) -> Result<()> {
        let settings = self.st.db.load_settings().unwrap_or_default();
        let limit = (u64::from(self.ctx) * u64::from(settings.auto_compact_percent.clamp(40, 95)) / 100) as u32;
        let mut used = self.estimate(tool_defs);
        if self.memory.flush(&mut self.tail, force || used >= limit) {
            used = self.estimate(tool_defs);
        }
        self.run.usage(|u| u.used = used);
        if !settings.auto_compact_enabled && !force {
            return Ok(());
        }
        if used < limit && !force {
            return Ok(());
        }
        let step = self.run.step("compact", "Сжимаю контекст");
        let t = Instant::now();
        let target = self.ctx * 55 / 100;
        let _ = crate::inference::branch_context::collapse_superseded_failed_tail_results(&mut self.tail, 2);
        context::shrink_results(&mut self.tail, 2);
        let mut after = self.estimate(tool_defs);
        let mut failed = None;
        if after > target && self.history.len() > 1 {
            let old: Vec<Value> = self.history.drain(..self.history.len() - 1).collect();
            match self.summarise(&self.summary.clone(), &old).await {
                Ok(text) => {
                    self.summary = text;
                    // The newest message stays verbatim; everything before it now lives in the summary.
                    let rows = self.st.db.list_messages(&self.chat.id)?;
                    let last_user = rows.iter().rposition(|r| r.role == "user").unwrap_or(0);
                    if let Some(prev) = last_user.checked_sub(1).and_then(|i| rows.get(i)) {
                        if self.revision.is_none() { self.st.db.save_chat_summary(&self.chat.id, prev.created_at_ms, &self.summary)?; }
                    }
                }
                Err(e) => {
                    failed = Some(e.to_string());
                    let keep = old.len().saturating_sub(2);
                    self.history.splice(0..0, old.into_iter().skip(keep));
                }
            }
            after = self.estimate(tool_defs);
        }
        if after > target && self.tail.len() > 4 {
            let cut = context::safe_cut(&self.tail, 4);
            if cut > 0 {
                self.memory.drain(cut);
                let old: Vec<Value> = self.tail.drain(..cut).collect();
                match self.summarise(&self.run_summary.clone(), &old).await {
                    Ok(text) => self.run_summary = text,
                    Err(e) => {
                        failed = Some(e.to_string());
                        self.run_summary = context::mechanical_summary(&self.run_summary, &old);
                    }
                }
            }
            after = self.estimate(tool_defs);
        }
        self.compactions += 1;
        self.run.usage(|u| u.used = after);
        self.run.update(step, |s| {
            s.ms = t.elapsed().as_millis() as u64;
            s.status = if failed.is_some() { "fail" } else { "ok" }.into();
            s.title = format!("Контекст сжат: {used} → {after} токенов");
            s.detail = failed.unwrap_or_default();
        });
        Ok(())
    }

    async fn summarise(&self, previous: &str, old: &[Value]) -> Result<String> {
        let room = (self.ctx as usize).saturating_sub(1400);
        let body = json!({
            "model": self.req.model,
            "messages": [
                { "role": "system", "content": context::SUMMARY_PROMPT },
                { "role": "user", "content": context::transcript(previous, old, room) }
            ],
            "stream": false, "temperature": 0.2, "max_tokens": 900,
            "chat_template_kwargs": { "enable_thinking": false },
        });
        let (resp, _ticket, hold) = crate::providers::forward_budgeted(
            &self.st,
            &self.req.model,
            body,
            crate::providers::ForwardBudget::new("summary"),
        )
        .await?;
        let ok = resp.status().is_success();
        let value: Value = resp.json().await?;
        if let Some(hold) = hold {
            let prompt_tokens = value["usage"]["prompt_tokens"].as_u64().unwrap_or(0);
            let completion_tokens = value["usage"]["completion_tokens"].as_u64().unwrap_or(0);
            let exact_cost_micros = value["usage"]["cost"]
                .as_f64()
                .filter(|c| c.is_finite() && *c >= 0.0)
                .map(|c| (c * 1_000_000.0).round() as i64);
            let _ = hold.settle(crate::budgets::ActualUsage {
                prompt_tokens,
                completion_tokens,
                exact_cost_micros,
            });
        }
        let text = context::split_think(value["choices"][0]["message"]["content"].as_str().unwrap_or_default()).1;
        if !ok || text.trim().is_empty() {
            bail!("Модель не составила краткое содержание");
        }
        Ok(context::clip(text.trim(), 5000))
    }

    fn park_text(&self, kind: &str) {
        let text = self.run.live.lock().unwrap().text.trim().to_string();
        if !text.is_empty() {
            let id = self.run.step(kind, context::clip(&text, 600));
            self.run.update(id, |s| s.status = "ok".into());
        }
        self.run.clear();
    }

    fn record_calls(&mut self, reply: &Reply) {
        if !self.native_tools {
            let calls: String = reply.calls.iter().map(|c| {
                let args = serde_json::from_str::<Value>(&c.args).ok().filter(Value::is_object).unwrap_or_else(|| json!({}));
                let call = json!({"name":c.name,"arguments":args});
                format!("\n<tool_call>{call}</tool_call>")
            }).collect();
            self.tail.push(json!({ "role": "assistant", "content": format!("{}{calls}", reply.text) }));
            return;
        }
        let calls: Vec<Value> = reply.calls.iter().map(|c| {
            // Templates re-parse the arguments, so broken JSON must not travel back to the model.
            let args = if serde_json::from_str::<Value>(&c.args).is_ok_and(|v| v.is_object()) { c.args.clone() } else { "{}".into() };
            json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": args } })
        }).collect();
        self.tail.push(json!({ "role": "assistant", "content": reply.text, "tool_calls": calls }));
    }

    fn record_result(&mut self, call: &CallBuf, text: String) {
        let (clean, findings) = crate::trust::sanitize::SanitizedText::from_untrusted(&text);
        if !findings.is_empty() {
            tracing::warn!(tool = %call.name, count = findings.len(), "Redacted secret(s) in tool output");
        }
        let text = clean.into_string();
        self.tail.push(if self.native_tools {
            json!({ "role": "tool", "tool_call_id": call.id, "name": call.name, "content": text })
        } else {
            json!({ "role": "user", "content": format!("<tool_response name=\"{}\">\n{text}\n</tool_response>", call.name) })
        });
    }

    async fn stream(&mut self, tool_defs: &[Value]) -> Result<Reply> {
        self.run.clear();
        self.run.status("reading");
        let mut attempt = 0;
        let mut unknown_price_approved = false;
        let (resp, ticket, hold) = loop {
            let mut messages = self.messages(tool_defs);
            let mut used = self.cost(&messages, tool_defs);
            if used.saturating_add(256) > self.ctx {
                let tools = used.saturating_sub(self.cost(&messages, &[]));
                context::squeeze(&mut messages, (f64::from((self.ctx * 2 / 3).saturating_sub(tools)) / self.ratio) as usize);
                used = self.cost(&messages, tool_defs);
            }
            let room = self.ctx.saturating_sub(used).saturating_sub(64).max(256);
            let max_tokens = if self.req.model.starts_with("api:") {
                self.req.max_tokens.unwrap_or(if self.req.agent { 4096 } else { 2048 }).min(room)
            } else if self.req.agent { room } else { self.req.max_tokens.unwrap_or(2048).min(room) };
            let mut body = json!({
                "model": self.req.model, "messages": messages, "stream": true,
                "stream_options": { "include_usage": true },
                "temperature": self.req.temperature.unwrap_or(0.7), "top_p": self.req.top_p.unwrap_or(0.9),
                "max_tokens": max_tokens, "chat_id": self.chat.id,
                "timings_per_token": true, "return_progress": true,
            });
            if let Some(effort) = self.req.reasoning_effort.as_deref().or(self.default_effort) { body["reasoning_effort"] = effort.into() }
            if self.native_tools && !tool_defs.is_empty() { body["tools"] = tool_defs.into() }
            let mut meta = crate::providers::ForwardBudget::new(if attempt > 0 || self.req.retry { "retry" } else { "chat" });
            meta.owner_approved_unknown_price = unknown_price_approved;
            match crate::providers::forward_budgeted(&self.st, &self.req.model, body, meta).await {
                Ok((resp, ticket, hold)) if resp.status().is_success() => break (resp, ticket, hold),
                Ok((resp, _, _)) => {
                    let status = resp.status();
                    let text = resp.text().await.unwrap_or_default();
                    let low = text.to_lowercase();
                    if self.native_tools && !context::is_overflow(&low) && (low.contains("tool") || low.contains("jinja") || low.contains("template")) {
                        // This server or chat template has no tool support: describe the tools in the prompt instead.
                        self.native_tools = false;
                        continue;
                    }
                    let msg = serde_json::from_str::<Value>(&text).ok()
                        .and_then(|v| v["error"]["message"].as_str().or(v["error"].as_str()).map(str::to_string)).unwrap_or(text);
                    bail!("Движок ответил {status}: {}", context::clip(&msg, 400));
                }
                Err(e) if e.downcast_ref::<crate::budgets::BudgetError>()
                    .is_some_and(|b| matches!(b, crate::budgets::BudgetError::UnknownPrice { .. })) => {
                    let answer = self.run.ask(json!({
                        "type": "approval",
                        "title": "Неизвестная цена модели",
                        "detail": e.to_string(),
                        "approve_label": "Разрешить вызов",
                        "deny_label": "Отменить",
                    })).await;
                    if answer["approved"].as_bool() == Some(true) {
                        unknown_price_approved = true;
                        continue;
                    }
                    bail!("Вызов отменён: цена модели неизвестна при строгом лимите бюджета");
                }
                Err(e) if self.req.model.starts_with("api:") && self.native_tools && !tool_defs.is_empty()
                    && e.to_string().contains("tools") => {
                    self.native_tools = false;
                    continue;
                }
                Err(e) if attempt < 1 && !self.req.model.starts_with("api:") && !crate::cloud::cloud_model(&self.req.model) => {
                    attempt += 1;
                    tracing::warn!("Model request failed, trying once more: {e}");
                    // The model may have been unloaded while a card was waiting for its answer.
                    tokio::time::sleep(Duration::from_millis(700)).await;
                    self.ensure_model().await?;
                }
                Err(e) => return Err(e),
            }
        };
        if resp.extensions().get::<crate::providers::ImagesDropped>().is_some() {
            let step = self.run.step("engine", "Картинка не отправлена: модель или провайдер её не принимают");
            self.run.update(step, |s| s.status = "ok".into());
        }
        let estimated = self.estimate(tool_defs).max(1) as f64 / self.ratio;
        self.consume(resp, ticket, hold, estimated).await
    }

    async fn consume(&mut self, resp: reqwest::Response, mut ticket: crate::scheduler::Ticket, hold: Option<crate::budgets::BudgetHold>, estimated: f64) -> Result<Reply> {
        let run = self.run.clone();
        let mut meter = if crate::cloud::cloud_model(&self.req.model) {
            crate::cloud::metrics::Meter::new(self.st.clone(), &self.req.model).await
        } else { None };
        // PolyStrata reports its speed in the last chunk only, and to its monitor all the time.
        let speed = {
            let base = self.st.backends.list_running().await.into_iter()
                .find(|m| m.model_id == self.req.model && m.backend == crate::backends::polystrata::ID).map(|m| m.endpoint_url);
            base.map(|base| {
                let (run, http, before) = (self.run.clone(), self.st.http.clone(), self.generated);
                AbortOnDrop(tokio::spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_millis(1200)).await;
                        let Ok(r) = http.get(format!("{base}/metrics")).timeout(Duration::from_secs(3)).send().await else { continue };
                        let Ok(v) = r.json::<Value>().await else { continue };
                        let n = v["live"]["generated"].as_u64().unwrap_or(0) as u32;
                        if let Some(tps) = v["live"]["tok_s"].as_f64().filter(|t| *t > 0.0 && n >= 6) {
                            run.usage(|u| { u.tps = Some(tps); u.generated = before + n; u.reading = None });
                        }
                    }
                }))
            })
        };
        let mut bytes = resp.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        let mut raw = String::new();
        let (mut shown_text, mut shown_think) = (0usize, 0usize);
        let mut pace = Pacer { text: String::new(), think: String::new(), last: Instant::now() };
        let mut reply = Reply::default();
        let mut think_from: Option<Instant> = None;
        let mut first: Option<Instant> = None;
        let mut chunks = 0u32;
        let mut call_usage = 0u32;
        let mut billed_prompt = 0u64;
        let mut billed_completion = 0u64;
        let mut billed_exact_cost: Option<i64> = None;
        let mut last_usage = Instant::now();
        let mut last_live = Instant::now();
        let mut timed = false;
        let mut done = false;
        let mut entropy_monitor = crate::inference::entropy::EntropyMonitor::new(
            crate::inference::entropy::EntropyProfile::default_for(
                if self.req.agent { "code" } else { "prose" },
                f64::from(self.req.temperature.unwrap_or(0.7)),
                5,
            ),
        );
        while !done {
            let chunk = tokio::select! {
                biased;
                err = ticket.cancelled() => return Err(err.into()),
                c = tokio::time::timeout(Duration::from_secs(1800), bytes.next()) => match c {
                    Ok(Some(Ok(c))) => c,
                    Ok(Some(Err(e))) => bail!("Связь с движком прервалась: {e}"),
                    Ok(None) => break,
                    Err(_) => bail!("Движок не отвечает 30 минут"),
                },
            };
            if let Some(m) = &mut meter { m.push(&chunk, true) }
            ticket.progress(chunk.len());
            buf.extend_from_slice(&chunk);
            while let Some(end) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=end).collect();
                let Some(payload) = line.strip_prefix(b"data:") else { continue };
                let payload = payload.trim_ascii();
                if payload == b"[DONE]" { done = true; break }
                let Ok(v) = serde_json::from_slice::<Value>(payload) else { continue };
                if !v["error"].is_null() {
                    if self.req.model.starts_with("api:") { bail!("Провайдер прервал генерацию") }
                    bail!("{}", v["error"]["message"].as_str().unwrap_or("Ошибка генерации"));
                }
                if let Some(p) = v.get("prompt_progress").filter(|p| p.is_object()) {
                    let (total, processed) = (p["total"].as_f64().unwrap_or(0.0), p["processed"].as_f64().unwrap_or(0.0));
                    if total > 0.0 { run.usage(|u| u.reading = Some((processed / total) as f32)) }
                }
                if let Some(prompt) = v["usage"]["prompt_tokens"].as_u64() {
                    self.ratio = (prompt as f64 / estimated).clamp(0.4, 2.5);
                    let completion = v["usage"]["completion_tokens"].as_u64().unwrap_or(0) as u32;
                    billed_prompt = prompt;
                    billed_completion = u64::from(completion);
                    if let Some(cost) = v["usage"]["cost"].as_f64().filter(|c| c.is_finite() && *c >= 0.0) {
                        billed_exact_cost = Some((cost * 1_000_000.0).round() as i64);
                    }
                    call_usage = completion;
                    run.usage(|u| u.used = prompt as u32 + completion);
                }
                if let Some(tps) = v["timings"]["predicted_per_second"].as_f64().filter(|t| t.is_finite() && *t > 0.0) {
                    let n = v["timings"]["predicted_n"].as_u64().unwrap_or(0) as u32;
                    call_usage = n;
                    timed = true;
                    // The first few tokens say nothing about speed.
                    if n >= 6 && last_usage.elapsed() > Duration::from_millis(500) {
                        last_usage = Instant::now();
                        let total = self.generated + n;
                        run.usage(|u| { u.tps = Some(tps); u.generated = total; u.reading = None });
                    }
                }
                let choice = &v["choices"][0];
                if let Some(f) = choice["finish_reason"].as_str() { reply.finish = f.into() }
                if let Some(lp_items) = choice["logprobs"]["content"].as_array() {
                    let policy = crate::inference::entropy::EscalationPolicy {
                        logprobs_supported: true,
                        auto_cloud_check_enabled: false,
                        allow_network: false,
                        remaining_budget_micros: 0,
                        estimated_check_cost_micros: 0,
                    };
                    for item in lp_items {
                        let top: Vec<f64> = item["top_logprobs"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|x| x["logprob"].as_f64())
                            .collect();
                        if let crate::inference::entropy::EscalationAction::SoftHighlight { span_id, cursor } =
                            entropy_monitor.observe_token(Some(&top), false, u64::from(chunks), &raw, &policy)
                        {
                            tracing::debug!(span_id = %span_id, cursor, "Stage 10 soft entropy highlight");
                        }
                    }
                }
                let delta = &choice["delta"];
                let reasoning = delta["reasoning_content"].as_str().or(delta["reasoning"].as_str()).unwrap_or_default();
                let content = delta["content"].as_str().unwrap_or_default();
                if !reasoning.is_empty() || !content.is_empty() || delta["tool_calls"].is_array() {
                    chunks += 1;
                    let since = *first.get_or_insert_with(Instant::now);
                    // Engines that send no timings: one chunk is about one token.
                    if !timed && speed.is_none() && chunks >= 12 && last_usage.elapsed() > Duration::from_millis(700) && since.elapsed() > Duration::from_secs(1) {
                        last_usage = Instant::now();
                        let (tps, total) = (f64::from(chunks) / since.elapsed().as_secs_f64(), self.generated + chunks);
                        run.usage(|u| { u.tps = Some(tps); u.generated = total; u.reading = None });
                    }
                }
                if !reasoning.is_empty() {
                    think_from.get_or_insert_with(Instant::now);
                    run.status("thinking");
                    pace.think.push_str(reasoning);
                }
                if !content.is_empty() {
                    raw.push_str(content);
                    let (think, text, open) = context::live_split(&raw, !self.native_tools);
                    if think.len() > shown_think {
                        think_from.get_or_insert_with(Instant::now);
                        run.status("thinking");
                        pace.think.push_str(&think[shown_think..]);
                        shown_think = think.len();
                    }
                    if text.len() > shown_text && !open {
                        if let Some(t) = think_from.take() { pace.flush(&run, true); park_think(&run, t) }
                        run.status("writing");
                        pace.text.push_str(&text[shown_text..]);
                        shown_text = text.len();
                    }
                }
                for part in delta["tool_calls"].as_array().into_iter().flatten() {
                    let index = part["index"].as_u64().unwrap_or(0) as usize;
                    if index > 31 { continue }
                    if reply.calls.len() <= index {
                        pace.flush(&run, true);
                        if let Some(t) = think_from.take() { park_think(&run, t) }
                        self.park_text("say");
                        reply.calls.resize(index + 1, CallBuf::default());
                    }
                    let call = &mut reply.calls[index];
                    if let Some(id) = part["id"].as_str().filter(|s| !s.is_empty()) { call.id = id.into() }
                    if let Some(name) = part["function"]["name"].as_str() { call.name.push_str(name) }
                    if let Some(args) = part["function"]["arguments"].as_str() { call.args.push_str(args) }
                    if call.step.is_none() && !call.name.is_empty() {
                        run.status("tool");
                        call.step = Some(run.step(tools::kind_of(&call.name), tools::live_title(&call.name, &call.args)));
                    } else if let Some(step) = call.step.filter(|_| call.args.len() > call.shown + 24 && last_live.elapsed() > Duration::from_millis(400)) {
                        last_live = Instant::now();
                        call.shown = call.args.len();
                        let title = tools::live_title(&call.name, &call.args);
                        run.update(step, |s| s.title = title);
                    }
                }
                pace.flush(&run, false);
            }
        }
        pace.flush(&run, true);
        if let Some(t) = think_from.take() { park_think(&run, t) }
        if call_usage == 0 { call_usage = chunks }
        if let Some(hold) = hold {
            let prompt_tokens = if billed_prompt > 0 { billed_prompt } else { estimated.round().max(0.0) as u64 };
            let completion_tokens = if billed_completion > 0 { billed_completion } else { u64::from(call_usage) };
            let _ = hold.settle(crate::budgets::ActualUsage {
                prompt_tokens,
                completion_tokens,
                exact_cost_micros: billed_exact_cost,
            });
        }
        self.generated += call_usage;
        let seconds = first.map_or(0.0, |t| t.elapsed().as_secs_f64());
        let total = self.generated;
        run.usage(|u| {
            u.generated = total;
            u.reading = None;
            if u.tps.is_none() && seconds > 0.2 { u.tps = Some(f64::from(chunks) / seconds) }
        });
        let (_, text) = context::split_think(&raw);
        reply.text = text;
        if reply.calls.is_empty() {
            let (text, calls) = context::textual_calls(&reply.text);
            if !calls.is_empty() {
                self.run.clear();
                if !text.trim().is_empty() {
                    let id = run.step("say", context::clip(text.trim(), 600));
                    run.update(id, |s| s.status = "ok".into());
                }
                reply.text = text;
                reply.calls = calls.into_iter().map(|(name, args)| CallBuf { name, args, ..Default::default() }).collect();
            }
        }
        reply.calls.retain(|c| !c.name.is_empty());
        for call in &mut reply.calls {
            if call.id.is_empty() { call.id = format!("call_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]) }
        }
        Ok(reply)
    }

    /// Writes the report that replaces the live steps: steps and files travel inside the message as fenced
    /// blocks, so any device that opens the chat later sees the same thing.
    async fn finish(self, outcome: Option<Result<String>>) {
        self.run.waiting.lock().unwrap().take();
        let (status, body, error) = match outcome {
            Some(Ok(text)) => ("done", text, None),
            Some(Err(e)) if e.downcast_ref::<crate::scheduler::JobError>().is_some_and(|j| matches!(j, crate::scheduler::JobError::Cancelled)) => ("cancelled", self.partial(), None),
            Some(Err(e)) => ("error", self.partial(), Some(e.to_string())),
            None => ("cancelled", self.partial(), None),
        };
        let mut state = self.run.live.lock().unwrap().state.clone();
        for s in &mut state.steps {
            if s.status == "run" { s.status = "skip".into() }
        }
        // Pictures and videos have their own card; they are not listed as plain files as well.
        let files: Vec<_> = self.space.changed(&self.before).into_iter().filter(|f| !f.path.starts_with("generated/")).collect();
        let made: Vec<_> = state.gens.iter().filter(|g| g.status == "done" && g.path.is_some()).collect();
        let mut out = String::new();
        // A plain answer without any work needs no steps header.
        let worked = state.steps.iter().any(|s| s.kind != "think") || self.generated > 0;
        if worked {
            let head = json!({
                "steps": state.steps, "ms": self.started.elapsed().saturating_sub(*self.run.waited.lock().unwrap()).as_millis() as u64,
                "tokens": self.generated, "tps": state.usage.tps, "compactions": self.compactions, "status": status,
            });
            out.push_str(&format!("```vetro-steps\n{head}\n```\n\n"));
        }
        // The picture or video comes first, as it did while it was being made; the words under it.
        for gen in made {
            out.push_str(&format!("{}\n\n", crate::generation::fence(gen)));
        }
        out.push_str(body.trim());
        if status == "cancelled" { out.push_str("\n\n_Остановлено_") }
        if let Some(e) = &error {
            out.push_str(&format!("\n\n```vetro-error\n{}\n```", json!({ "message": e })));
        }
        if !files.is_empty() {
            out.push_str(&format!("\n\n```vetro-files\n{}\n```", json!({ "chat": self.chat.id, "files": files })));
        }
        let record = ChatMessageRecord {
            id: uuid::Uuid::new_v4().to_string(),
            chat_id: self.chat.id.clone(),
            role: "assistant".into(),
            content: out.trim().to_string(),
            model_id: Some(self.req.model.clone()),
            created_at_ms: chrono::Utc::now().timestamp_millis(),
        };
        // The chat may have been deleted while the run was going: nothing to save then.
        let _starting = self.st.agent.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let commit = match &self.revision {
            Some(draft) if status == "done" && !body.trim().is_empty() => Some(self.st.db.commit_revision(draft, &record)),
            Some(_) => None,
            None => Some(self.st.db.add_message(&record)),
        };
        let saved = commit.transpose();
        if let Err(e) = &saved { tracing::warn!("Could not save the answer: {e}") }
        self.space.drop_if_empty();
        let advance = status == "done" && matches!(saved, Ok(Some(())));
        if status == "done" && error.is_none() {
            if let Some(ref pid) = self.chat.project_id {
                let has_failures = state.steps.iter().any(|s| matches!(s.status.as_str(), "fail" | "skip"));
                let tool_seq: Vec<String> = state
                    .steps
                    .iter()
                    .filter(|s| !matches!(s.kind.as_str(), "think" | "say" | "compact" | "engine"))
                    .map(|s| s.kind.clone())
                    .collect();
                if !has_failures && !tool_seq.is_empty() {
                    let trace = crate::apps::detector::ScenarioTraceInput {
                        project_id: pid.clone(),
                        input_kind: "agent_task".into(),
                        sample_input: self.req.text.clone(),
                        tool_sequence: tool_seq,
                        output_keys: vec!["report".into()],
                        succeeded: true,
                        cancelled: false,
                        ambiguous: false,
                    };
                    let _ = crate::apps::detector::record_trace_and_check_suggestion(
                        &self.st.db,
                        &trace,
                        chrono::Utc::now().timestamp_millis(),
                    );
                }
            }
        }
        *self.run.finished.lock().unwrap() = Some(Instant::now());
        self.run.change(|s| {
            s.steps = state.steps;
            s.pending = None;
            s.error = saved.as_ref().err().map(ToString::to_string).or(error);
            s.status = if saved.is_err() { "error" } else { status }.into();
            s.message = matches!(saved, Ok(Some(()))).then_some(record);
        });
        if advance { queue::advance(&self.st, &self.chat.id); }
    }

    fn partial(&self) -> String {
        self.run.live.lock().unwrap().text.clone()
    }
}

fn park_think(run: &Run, since: Instant) {
    let think = {
        let mut live = run.live.lock().unwrap();
        let think = std::mem::take(&mut live.think);
        if !think.is_empty() {
            live.publish(&run.tx, json!({"t":"clear", "keep_text":true}));
        }
        think
    };
    let ms = since.elapsed().as_millis() as u64;
    if think.trim().is_empty() { return }
    let id = run.step("think", "Размышление");
    run.update(id, |s| {
        s.status = "ok".into();
        s.ms = ms;
        s.detail = context::clip(think.trim(), 1500);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_card_accepts_one_answer_and_only_its_own() {
        let run = Run::new(RunState::default());
        let asking = { let run = run.clone(); tokio::spawn(async move { run.ask(json!({ "type": "approval" })).await }) };
        let id = loop {
            if let Some(p) = run.live.lock().unwrap().state.pending.clone() { break p["id"].as_str().unwrap().to_string() }
            tokio::task::yield_now().await;
        };
        assert!(run.waiting.lock().unwrap().as_ref().is_some_and(|(x, _)| *x == id));
        assert!(!asking.is_finished(), "the run must block until the card is answered");
        let (_, tx) = run.waiting.lock().unwrap().take().unwrap();
        tx.send(json!({ "decision": "approve" })).unwrap();
        assert_eq!(asking.await.unwrap()["decision"], "approve");
        assert!(run.live.lock().unwrap().state.pending.is_none());
    }

    #[test]
    fn cursor_replays_only_the_gap_and_recovers_from_eviction() {
        let run = Run::new(RunState::default());
        run.push_text("old");
        let (initial, _) = run.subscribe(None);
        let cursor = initial[0]["seq"].as_u64();
        run.clear();
        run.push_think("думаю");
        run.push_text("готово");
        let (gap, mut rx) = run.subscribe(cursor);
        assert_eq!(gap.iter().map(|x|x["t"].as_str().unwrap()).collect::<Vec<_>>(), ["clear","think","text"]);
        assert_eq!(gap[2]["seq"],4);
        run.status("writing");
        assert_eq!(rx.try_recv().unwrap()["seq"],5);
        assert!(run.subscribe(Some(5)).0.is_empty());
        for _ in 0..513 { run.push_text("x"); }
        let (snapshot, _) = run.subscribe(cursor);
        assert_eq!(snapshot.len(),1);
        assert_eq!(snapshot[0]["t"],"snap");
        assert_eq!(snapshot[0]["text"],format!("готово{}", "x".repeat(513)));
        assert_eq!(run.subscribe(Some(u64::MAX)).0[0]["t"],"snap");
        let last = snapshot[0]["seq"].as_u64();
        run.status("done");
        let (tail, _) = run.subscribe(last);
        assert_eq!(tail[0]["state"]["status"],"done");
        assert_eq!(run.subscribe(tail[0]["seq"].as_u64()).0[0]["t"],"snap");
    }

    #[test]
    fn a_late_subscriber_sees_everything_once() {
        let run = Run::new(RunState::default());
        run.push_text("при");
        let (mut initial, mut rx) = run.subscribe(None);
        let snap = initial.pop_front().unwrap();
        run.push_text("вет");
        assert_eq!(snap["text"], "при");
        assert_eq!(rx.try_recv().unwrap()["d"], "вет");
        assert!(rx.try_recv().is_err());
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn a_deferred_run_cannot_widen_its_own_permissions() {
        let offline = RunLimits::default();
        assert!(offline.permits("read_file") && offline.permits("ask_user"));
        for tool in ["timer_set", "run_command", "web_search", "open_app", "mcp__server__tool"] {
            assert!(!offline.permits(tool), "{tool}");
        }
        let narrowed = RunLimits { allow_network: true, allow_tools: vec!["web_search".into()] };
        assert!(narrowed.permits("web_search") && !narrowed.permits("write_file"));
        assert!(!RunLimits { allow_network: true, allow_tools: vec!["timer_set".into()] }.permits("timer_set"));
    }
}
