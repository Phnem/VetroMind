//! Persistent deferred tasks (timers) bound to a chat, branch, task and explicit permissions.
//!
//! - Timers never inherit one-time approval signatures (Stage 8 invariant).
//! - Deleting a chat cascades and removes its timers.
//! - Revoking an API key immediately blocks pending/overdue timers bound to that key.
//! - On host startup or after a long PC sleep, missed timers become `overdue` instead of silently
//!   firing stale paid work; normal due timers fire at most once through the chat queue with a
//!   fresh budget check.

use crate::{
    api::AppState,
    budgets::{self, BudgetError},
    db::Database,
};
use anyhow::{anyhow, ensure, Result};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

/// If wall clock jumped ahead of monotonic time by more than this during PC sleep,
/// timers older than `SLEEP_OVERDUE_GRACE_MS` are surfaced as `overdue` rather than auto-fired.
const SLEEP_JUMP_THRESHOLD_MS: i64 = 60_000;
const SLEEP_OVERDUE_GRACE_MS: i64 = 5 * 60_000;

/// Explicit permissions saved with a deferred task.
/// By construction, this struct carries NO one-time approval tokens or Stage 8 signatures.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TimerPermissions {
    pub agent: bool,
    pub allow_network: bool,
    pub allow_tools: Vec<String>,
    pub allow_unknown_price: bool,
}

impl Default for TimerPermissions {
    fn default() -> Self {
        Self {
            agent: true,
            allow_network: false,
            allow_tools: Vec::new(),
            allow_unknown_price: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduledTimer {
    pub id: String,
    pub chat_id: String,
    pub branch_id: Option<String>,
    pub project_id: Option<String>,
    pub model_id: String,
    pub key_id: Option<String>,
    pub task: String,
    pub permissions: TimerPermissions,
    pub due_at_ms: i64,
    pub timezone: String,
    /// "pending" | "overdue" | "queued" | "cancelled" | "blocked_budget" | "blocked_key_revoked" | "failed"
    pub status: String,
    pub request_id: Option<String>,
    pub error_message: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub fired_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateTimerInput {
    pub chat_id: String,
    #[serde(default)]
    pub branch_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    pub model_id: String,
    pub task: String,
    #[serde(default)]
    pub due_at_ms: Option<i64>,
    #[serde(default)]
    pub due_at: Option<String>,
    #[serde(default)]
    pub delay_seconds: Option<u64>,
    #[serde(default = "default_tz")]
    pub timezone: String,
    #[serde(default)]
    pub permissions: TimerPermissions,
}

fn default_tz() -> String {
    "UTC".into()
}

#[derive(Debug, Deserialize, Default)]
struct ListQuery {
    chat_id: Option<String>,
    status: Option<String>,
}

pub fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS scheduled_timers (
            id TEXT PRIMARY KEY,
            chat_id TEXT NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
            branch_id TEXT,
            project_id TEXT,
            model_id TEXT NOT NULL,
            key_id TEXT,
            task TEXT NOT NULL,
            permissions_json TEXT NOT NULL,
            due_at_ms INTEGER NOT NULL,
            timezone TEXT NOT NULL DEFAULT 'UTC',
            status TEXT NOT NULL DEFAULT 'pending',
            request_id TEXT,
            error_message TEXT,
            created_at_ms INTEGER NOT NULL,
            updated_at_ms INTEGER NOT NULL,
            fired_at_ms INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_scheduled_timers_status_due
            ON scheduled_timers(status, due_at_ms);
        CREATE INDEX IF NOT EXISTS idx_scheduled_timers_chat
            ON scheduled_timers(chat_id, status);
        CREATE INDEX IF NOT EXISTS idx_scheduled_timers_key
            ON scheduled_timers(key_id, status);
        "#,
    )?;
    Ok(())
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/timers", get(list_handler).post(create_handler))
        .route("/api/v1/timers/{id}", delete(cancel_handler))
        .route("/api/v1/timers/{id}/run", post(run_now_handler))
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn extract_key_id(model_id: &str) -> Option<String> {
    model_id
        .strip_prefix("api:")
        .and_then(|rest| rest.split_once(':'))
        .map(|(id, _)| id.to_owned())
}

pub fn extract_provider_model(model_id: &str) -> Option<(String, String)> {
    model_id
        .strip_prefix("api:")
        .and_then(|rest| rest.split_once(':'))
        .map(|(id, m)| (id.to_owned(), m.to_owned()))
}

fn parse_due_at(input: &CreateTimerInput, now: i64) -> Result<i64> {
    if let Some(ms) = input.due_at_ms {
        ensure!(ms > now, "Срок таймера должен быть в будущем");
        return Ok(ms);
    }
    if let Some(raw) = input.due_at.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let dt = DateTime::parse_from_rfc3339(raw)
            .map_err(|_| anyhow!("Укажите due_at в формате RFC 3339 (например, 2026-12-21T18:00:00+03:00)"))?;
        let ms = dt.timestamp_millis();
        ensure!(ms > now, "Срок таймера должен быть в будущем");
        return Ok(ms);
    }
    if let Some(secs) = input.delay_seconds {
        ensure!(secs >= 1 && secs <= 366 * 86400, "Задержка должна быть от 1 секунды до 366 дней");
        return Ok(now.saturating_add((secs as i64).saturating_mul(1000)));
    }
    anyhow::bail!("Укажите delay_seconds, due_at или due_at_ms");
}

fn active_branch_id(conn: &Connection, chat_id: &str) -> Result<Option<String>> {
    // Capture the active path's current branch_id (or active leaf id if linear).
    let leaf: Option<(String, Option<String>)> = conn
        .query_row(
            "WITH RECURSIVE path(id, depth, branch_id) AS (
               SELECT id, 0, branch_id FROM chat_messages WHERE chat_id=?1 AND parent_id IS NULL AND chosen=1
               UNION ALL
               SELECT c.id, p.depth+1, c.branch_id FROM path p JOIN chat_messages c
                 ON c.parent_id=p.id AND c.chat_id=?1 AND c.chosen=1
             )
             SELECT id, branch_id FROM path ORDER BY depth DESC LIMIT 1",
            [chat_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(leaf.map(|(id, branch)| branch.unwrap_or(id)))
}

fn row_to_timer(r: &rusqlite::Row<'_>) -> rusqlite::Result<ScheduledTimer> {
    let perms_json: String = r.get(7)?;
    let permissions = serde_json::from_str(&perms_json).unwrap_or_default();
    Ok(ScheduledTimer {
        id: r.get(0)?,
        chat_id: r.get(1)?,
        branch_id: r.get(2)?,
        project_id: r.get(3)?,
        model_id: r.get(4)?,
        key_id: r.get(5)?,
        task: r.get(6)?,
        permissions,
        due_at_ms: r.get(8)?,
        timezone: r.get(9)?,
        status: r.get(10)?,
        request_id: r.get(11)?,
        error_message: r.get(12)?,
        created_at_ms: r.get(13)?,
        updated_at_ms: r.get(14)?,
        fired_at_ms: r.get(15)?,
    })
}

const SELECT_FIELDS: &str = "SELECT id, chat_id, branch_id, project_id, model_id, key_id, task, permissions_json, due_at_ms, timezone, status, request_id, error_message, created_at_ms, updated_at_ms, fired_at_ms FROM scheduled_timers";

pub fn create_timer_at(
    db: &Database,
    input: &CreateTimerInput,
    now: i64,
) -> Result<ScheduledTimer> {
    let task = input.task.trim();
    ensure!(!task.is_empty(), "Опишите задачу для таймера");
    ensure!(task.len() <= 16_000, "Текст задачи слишком длинный");
    ensure!(!input.model_id.trim().is_empty(), "Укажите модель для таймера");
    budgets::parse_timezone(&input.timezone)?;
    let due_at_ms = parse_due_at(input, now)?;

    let key_id = extract_key_id(&input.model_id);
    db.with_conn(|conn| {
        let chat_project: Option<Option<String>> = conn
            .query_row(
                "SELECT project_id FROM chats WHERE id=?1",
                [&input.chat_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(chat_project) = chat_project else {
            anyhow::bail!("Чат не найден");
        };
        if input.project_id.is_some() && input.project_id != chat_project {
            anyhow::bail!("Чат принадлежит другому проекту");
        }
        let branch_id = match &input.branch_id {
            Some(b) if !b.trim().is_empty() => Some(b.trim().to_owned()),
            _ => active_branch_id(conn, &input.chat_id)?,
        };
        let id = Uuid::new_v4().to_string();
        let perms_json = serde_json::to_string(&input.permissions)?;
        conn.execute(
            "INSERT INTO scheduled_timers(id, chat_id, branch_id, project_id, model_id, key_id, task, permissions_json, due_at_ms, timezone, status, created_at_ms, updated_at_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'pending',?11,?11)",
            params![
                id,
                input.chat_id,
                branch_id,
                chat_project,
                input.model_id.trim(),
                key_id,
                task,
                perms_json,
                due_at_ms,
                input.timezone.trim(),
                now
            ],
        )?;
        Ok(ScheduledTimer {
            id,
            chat_id: input.chat_id.clone(),
            branch_id,
            project_id: chat_project,
            model_id: input.model_id.trim().to_owned(),
            key_id,
            task: task.to_owned(),
            permissions: input.permissions.clone(),
            due_at_ms,
            timezone: input.timezone.trim().to_owned(),
            status: "pending".into(),
            request_id: None,
            error_message: None,
            created_at_ms: now,
            updated_at_ms: now,
            fired_at_ms: None,
        })
    })
}

pub fn list_timers(
    db: &Database,
    chat_id: Option<&str>,
    status: Option<&str>,
) -> Result<Vec<ScheduledTimer>> {
    db.with_conn(|conn| {
        let mut sql = SELECT_FIELDS.to_owned();
        let mut clauses = Vec::new();
        let mut values: Vec<String> = Vec::new();
        if let Some(c) = chat_id.filter(|s| !s.trim().is_empty()) {
            values.push(c.trim().to_owned());
            clauses.push(format!("chat_id = ?{}", values.len()));
        }
        if let Some(s) = status.filter(|s| !s.trim().is_empty()) {
            values.push(s.trim().to_owned());
            clauses.push(format!("status = ?{}", values.len()));
        }
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        sql.push_str(" ORDER BY due_at_ms ASC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = match values.as_slice() {
            [] => stmt.query_map([], row_to_timer)?,
            [a] => stmt.query_map([a], row_to_timer)?,
            [a, b] => stmt.query_map([a, b], row_to_timer)?,
            _ => unreachable!(),
        };
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

pub fn cancel_timer_at(db: &Database, timer_id: &str, now: i64) -> Result<bool> {
    db.with_conn(|conn| {
        let changed = conn.execute(
            "UPDATE scheduled_timers SET status='cancelled', updated_at_ms=?2
             WHERE id=?1 AND status IN ('pending','overdue')",
            params![timer_id, now],
        )?;
        Ok(changed == 1)
    })
}

pub(crate) fn cancel_for_revoked_key(conn: &Connection, key_id: &str, now: i64) -> Result<usize> {
    let changed = conn.execute(
        "UPDATE scheduled_timers
         SET status='blocked_key_revoked', error_message='Ключ провайдера отозван', updated_at_ms=?2
         WHERE key_id=?1 AND status IN ('pending','overdue')",
        params![key_id, now],
    )?;
    Ok(changed)
}

/// Marks all pending timers whose deadline passed while the host was stopped as `overdue`.
pub fn mark_overdue_on_startup(db: &Database, now: i64) -> Result<usize> {
    db.with_conn(|conn| {
        let changed = conn.execute(
            "UPDATE scheduled_timers
             SET status='overdue', error_message='Срок истёк пока хост был выключен', updated_at_ms=?1
             WHERE status='pending' AND due_at_ms < ?1",
            [now],
        )?;
        Ok(changed)
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FireOutcome {
    Queued { timer_id: String, request_id: String },
    MarkedOverdue { timer_id: String },
    BlockedBudget { timer_id: String, reason: String },
    BlockedKeyRevoked { timer_id: String },
    Skipped { timer_id: String, reason: String },
}

/// Atomically claims one due (or explicitly triggered overdue) timer after re-verifying its
/// chat, key status, and budget, then dispatches it ONCE into the chat queue.
pub fn fire_timer_at(
    st: &Arc<AppState>,
    timer_id: &str,
    allow_overdue: bool,
    now: i64,
) -> Result<FireOutcome> {
    let allowed_status = if allow_overdue { "overdue" } else { "pending" };
    // Step 1: Read candidate timer.
    let candidate = st.db.with_conn(|conn| {
        Ok(conn
            .query_row(
                &format!("{SELECT_FIELDS} WHERE id=?1"),
                [timer_id],
                row_to_timer,
            )
            .optional()?)
    })?;
    let Some(timer) = candidate else {
        return Ok(FireOutcome::Skipped {
            timer_id: timer_id.to_owned(),
            reason: "Таймер не найден".into(),
        });
    };
    if timer.status != allowed_status {
        return Ok(FireOutcome::Skipped {
            timer_id: timer.id,
            reason: format!("Статус таймера: {}", timer.status),
        });
    }
    if !allow_overdue && timer.due_at_ms > now {
        return Ok(FireOutcome::Skipped {
            timer_id: timer.id,
            reason: "Срок ещё не наступил".into(),
        });
    }

    // Step 2: Fresh budget & key check BEFORE claiming/enqueueing.
    if let Some((key_id, provider_model)) = extract_provider_model(&timer.model_id) {
        let est_prompt = (timer.task.len() as u64 / 3).saturating_add(128);
        let est_max_out = if timer.permissions.agent { 4096 } else { 2048 };
        match budgets::precheck_at(
            &st.db,
            &key_id,
            &provider_model,
            est_prompt,
            est_max_out,
            timer.permissions.allow_unknown_price,
            now,
        ) {
            Ok(()) => {}
            Err(BudgetError::KeyRevoked) => {
                let _ = st.db.with_conn(|c| {
                    c.execute(
                        "UPDATE scheduled_timers SET status='blocked_key_revoked', error_message='Ключ провайдера отозван', updated_at_ms=?2
                         WHERE id=?1 AND status=?3",
                        params![timer.id, now, allowed_status],
                    )?;
                    Ok(())
                });
                return Ok(FireOutcome::BlockedKeyRevoked { timer_id: timer.id });
            }
            Err(err) => {
                let reason = err.to_string();
                let _ = st.db.with_conn(|c| {
                    c.execute(
                        "UPDATE scheduled_timers SET status='blocked_budget', error_message=?2, updated_at_ms=?3
                         WHERE id=?1 AND status=?4",
                        params![timer.id, reason, now, allowed_status],
                    )?;
                    Ok(())
                });
                return Ok(FireOutcome::BlockedBudget {
                    timer_id: timer.id,
                    reason,
                });
            }
        }
    }

    // Step 3: Atomically transition pending/overdue -> queued with a unique request_id.
    let request_id = Uuid::new_v4().to_string();
    let claimed = st.db.with_conn_mut(|conn| {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let chat_exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM chats WHERE id=?1)",
            [&timer.chat_id],
            |r| r.get(0),
        )?;
        if !chat_exists {
            return Ok(false);
        }
        let changed = tx.execute(
            "UPDATE scheduled_timers
             SET status='queued', request_id=?2, error_message=NULL, updated_at_ms=?3, fired_at_ms=?3
             WHERE id=?1 AND status=?4",
            params![timer.id, request_id, now, allowed_status],
        )?;
        tx.commit()?;
        Ok(changed == 1)
    })?;
    if !claimed {
        return Ok(FireOutcome::Skipped {
            timer_id: timer.id,
            reason: "Таймер уже обработан или чат удалён".into(),
        });
    }

    // Step 4: Dispatch once through the existing chat queue.
    if let Err(e) = crate::agent::queue::enqueue_deferred(
        st,
        &timer.chat_id,
        timer.project_id.clone(),
        &timer.model_id,
        &timer.task,
        timer.permissions.agent,
        crate::agent::RunLimits {
            allow_network: timer.permissions.allow_network,
            allow_tools: timer.permissions.allow_tools.clone(),
        },
        &request_id,
    ) {
        let msg = e.to_string();
        let _ = st.db.with_conn(|c| {
            c.execute(
                "UPDATE scheduled_timers SET status='failed', error_message=?2, updated_at_ms=?3 WHERE id=?1",
                params![timer.id, msg, now],
            )?;
            Ok(())
        });
        return Ok(FireOutcome::Skipped {
            timer_id: timer.id,
            reason: msg,
        });
    }

    Ok(FireOutcome::Queued {
        timer_id: timer.id,
        request_id,
    })
}

/// Processes all due pending timers at `now`. When `sleep_jump` is true (the PC just woke from
/// sleep), timers that missed their deadline by more than `SLEEP_OVERDUE_GRACE_MS` are marked
/// `overdue` instead of silently firing stale work.
pub fn tick_at(st: &Arc<AppState>, now: i64, sleep_jump: bool) -> Result<Vec<FireOutcome>> {
    let due_ids: Vec<(String, i64)> = st.db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, due_at_ms FROM scheduled_timers WHERE status='pending' AND due_at_ms <= ?1 ORDER BY due_at_ms ASC",
        )?;
        let rows = stmt.query_map([now], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })?;

    let mut outcomes = Vec::with_capacity(due_ids.len());
    for (id, due_at_ms) in due_ids {
        if sleep_jump && now.saturating_sub(due_at_ms) > SLEEP_OVERDUE_GRACE_MS {
            let changed = st.db.with_conn(|conn| {
                Ok(conn.execute(
                    "UPDATE scheduled_timers
                     SET status='overdue', error_message='Срок истёк во время сна ПК', updated_at_ms=?2
                     WHERE id=?1 AND status='pending'",
                    params![id, now],
                )?)
            })?;
            if changed == 1 {
                outcomes.push(FireOutcome::MarkedOverdue { timer_id: id });
            }
            continue;
        }
        outcomes.push(fire_timer_at(st, &id, false, now)?);
    }
    Ok(outcomes)
}

pub async fn monitor(st: Arc<AppState>) {
    let mut last_wall = now_ms();
    let mut last_mono = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let wall = now_ms();
        let mono_elapsed = last_mono.elapsed().as_millis() as i64;
        let wall_elapsed = wall.saturating_sub(last_wall);
        let sleep_jump = wall_elapsed - mono_elapsed > SLEEP_JUMP_THRESHOLD_MS;
        last_wall = wall;
        last_mono = Instant::now();

        match tick_at(&st, wall, sleep_jump) {
            Ok(outcomes) => {
                for outcome in outcomes {
                    tracing::info!(?outcome, "Processed scheduled timer");
                }
            }
            Err(e) => tracing::warn!("Timer tick error: {e}"),
        }
    }
}

// ---- Agent tool helpers ----

pub fn tool_set(
    db: &Database,
    chat_id: &str,
    project_id: Option<String>,
    model_id: &str,
    args: &Value,
) -> Result<String> {
    let task = args["task"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Укажите непустой текст задачи в поле task"))?;
    let delay_seconds = args["delay_seconds"].as_u64();
    let due_at = args["due_at"].as_str().map(str::to_owned);
    let timezone = args["timezone"].as_str().unwrap_or("UTC").to_owned();
    let allow_network = args["allow_network"].as_bool().unwrap_or(false);
    let agent = args["agent"].as_bool().unwrap_or(true);
    let allow_tools = args["allow_tools"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();

    // Never accept one-time approval signatures or unknown-price overrides from model tool calls.
    let input = CreateTimerInput {
        chat_id: chat_id.to_owned(),
        branch_id: None,
        project_id,
        model_id: model_id.to_owned(),
        task: task.to_owned(),
        due_at_ms: None,
        due_at,
        delay_seconds,
        timezone,
        permissions: TimerPermissions {
            agent,
            allow_network,
            allow_tools,
            allow_unknown_price: false,
        },
    };
    let timer = create_timer_at(db, &input, now_ms())?;
    let due_iso = DateTime::<Utc>::from_timestamp_millis(timer.due_at_ms)
        .map(|d| d.to_rfc3339())
        .unwrap_or_else(|| timer.due_at_ms.to_string());
    Ok(format!(
        "Таймер создан: id={} · срок={} ({}) · чат={} · ветка={}",
        timer.id,
        due_iso,
        timer.timezone,
        timer.chat_id,
        timer.branch_id.as_deref().unwrap_or("main")
    ))
}

pub fn tool_list(db: &Database, chat_id: &str, args: &Value) -> Result<String> {
    let chat_only = args["chat_only"].as_bool().unwrap_or(true);
    let status = args["status"].as_str();
    let timers = list_timers(db, chat_only.then_some(chat_id), status)?;
    if timers.is_empty() {
        return Ok("Запланированных таймеров нет.".into());
    }
    let lines: Vec<String> = timers
        .into_iter()
        .map(|t| {
            let due = DateTime::<Utc>::from_timestamp_millis(t.due_at_ms)
                .map(|d| d.to_rfc3339())
                .unwrap_or_else(|| t.due_at_ms.to_string());
            let err = t
                .error_message
                .as_deref()
                .map(|e| format!(" · {e}"))
                .unwrap_or_default();
            format!(
                "- {} [{}] {} · {}{}",
                t.id,
                t.status,
                due,
                t.task.chars().take(120).collect::<String>(),
                err
            )
        })
        .collect();
    Ok(lines.join("\n"))
}

pub fn tool_cancel(db: &Database, args: &Value) -> Result<String> {
    let id = args["timer_id"]
        .as_str()
        .or_else(|| args["id"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Укажите timer_id"))?;
    if cancel_timer_at(db, id, now_ms())? {
        Ok(format!("Таймер {id} отменён."))
    } else {
        anyhow::bail!("Таймер {id} не найден или уже завершён")
    }
}

// ---- HTTP API handlers ----

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

async fn list_handler(
    State(st): State<Arc<AppState>>,
    Query(q): Query<ListQuery>,
) -> Response {
    match list_timers(&st.db, q.chat_id.as_deref(), q.status.as_deref()) {
        Ok(timers) => {
            let overdue_count = timers.iter().filter(|t| t.status == "overdue").count();
            Json(json!({ "timers": timers, "overdue_count": overdue_count })).into_response()
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn create_handler(
    State(st): State<Arc<AppState>>,
    Json(input): Json<CreateTimerInput>,
) -> Response {
    match create_timer_at(&st.db, &input, now_ms()) {
        Ok(timer) => Json(timer).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn cancel_handler(
    State(st): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    match cancel_timer_at(&st.db, &id, now_ms()) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => err(StatusCode::NOT_FOUND, "Таймер не найден или уже завершён"),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn run_now_handler(
    State(st): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    match fire_timer_at(&st, &id, true, now_ms()) {
        Ok(FireOutcome::Queued { timer_id, request_id }) => {
            Json(json!({ "status": "queued", "timer_id": timer_id, "request_id": request_id }))
                .into_response()
        }
        Ok(FireOutcome::BlockedBudget { reason, .. }) => err(StatusCode::PAYMENT_REQUIRED, reason),
        Ok(FireOutcome::BlockedKeyRevoked { .. }) => err(StatusCode::CONFLICT, "Ключ провайдера отозван"),
        Ok(FireOutcome::Skipped { reason, .. }) => err(StatusCode::CONFLICT, reason),
        Ok(FireOutcome::MarkedOverdue { .. }) => err(StatusCode::CONFLICT, "Таймер просрочен"),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budgets::{set_model_price, upsert_budget, BudgetConfigInput};
    use crate::db::ChatSession;

    fn seed_chat(st: &AppState, chat_id: &str) {
        st.db
            .upsert_chat(&ChatSession {
                id: chat_id.into(),
                title: "Timer chat".into(),
                model_id: None,
                project_id: None,
                pinned: false,
                created_at_ms: 1,
                updated_at_ms: 1,
            })
            .unwrap();
    }

    fn seed_api_source(st: &AppState, key_id: &str, model: &str) {
        let models = serde_json::json!([{ "id": model, "name": model, "context": 8192 }]);
        let selected = serde_json::json!([model]);
        st.db
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO api_sources(id, provider, active, models, selected) VALUES (?1,'openrouter',1,?2,?3)",
                    params![key_id, models.to_string(), selected.to_string()],
                )?;
                Ok(())
            })
            .unwrap();
    }

    #[tokio::test]
    async fn timer_lifecycle_restart_overdue_sleep_cancel_chat_delete_and_key_revoke() {
        let (_tmp, st) = crate::remote::tests::test_state();
        seed_chat(&st, "chat-1");
        seed_chat(&st, "chat-2");

        let t0 = 1_800_000_000_000i64;
        // 1) Startup marks missed pending timers as overdue without auto-firing.
        let missed = create_timer_at(
            &st.db,
            &CreateTimerInput {
                chat_id: "chat-1".into(),
                branch_id: Some("branch-a".into()),
                project_id: None,
                model_id: "local-m".into(),
                task: "Check morning build".into(),
                due_at_ms: Some(t0 + 10_000),
                due_at: None,
                delay_seconds: None,
                timezone: "UTC".into(),
                permissions: TimerPermissions::default(),
            },
            t0,
        )
        .unwrap();
        assert_eq!(mark_overdue_on_startup(&st.db, t0 + 20_000).unwrap(), 1);
        let rows = list_timers(&st.db, Some("chat-1"), Some("overdue")).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, missed.id);

        // 2) Cancel overdue timer.
        assert!(cancel_timer_at(&st.db, &missed.id, t0 + 21_000).unwrap());
        assert!(!cancel_timer_at(&st.db, &missed.id, t0 + 22_000).unwrap());

        // 3) Long PC sleep marks stale timer overdue instead of firing blindly.
        let sleep_timer = create_timer_at(
            &st.db,
            &CreateTimerInput {
                chat_id: "chat-1".into(),
                branch_id: None,
                project_id: None,
                model_id: "local-m".into(),
                task: "Run while awake".into(),
                due_at_ms: Some(t0 + 60_000),
                due_at: None,
                delay_seconds: None,
                timezone: "UTC".into(),
                permissions: TimerPermissions::default(),
            },
            t0,
        )
        .unwrap();
        let outcomes = tick_at(&st, t0 + 60_000 + SLEEP_OVERDUE_GRACE_MS + 1000, true).unwrap();
        assert_eq!(
            outcomes,
            vec![FireOutcome::MarkedOverdue {
                timer_id: sleep_timer.id.clone()
            }]
        );

        // 4) Deleting a chat cascades and removes its timers.
        let chat2_timer = create_timer_at(
            &st.db,
            &CreateTimerInput {
                chat_id: "chat-2".into(),
                branch_id: None,
                project_id: None,
                model_id: "local-m".into(),
                task: "Disappears with chat".into(),
                due_at_ms: Some(t0 + 120_000),
                due_at: None,
                delay_seconds: None,
                timezone: "UTC".into(),
                permissions: TimerPermissions::default(),
            },
            t0,
        )
        .unwrap();
        assert!(!list_timers(&st.db, Some("chat-2"), None).unwrap().is_empty());
        st.db.delete_chat("chat-2").unwrap();
        assert!(list_timers(&st.db, Some("chat-2"), None).unwrap().is_empty());
        assert!(!cancel_timer_at(&st.db, &chat2_timer.id, t0 + 5000).unwrap());

        // 5) Budget re-check blocks timer when daily cap is exhausted, and key revocation blocks timer.
        let key_id = Uuid::new_v4().to_string();
        seed_api_source(&st, &key_id, "paid/model");
        upsert_budget(
            &st.db,
            &key_id,
            &BudgetConfigInput {
                currency: "USD".into(),
                timezone: "UTC".into(),
                daily_limit_micros: Some(10), // tiny cap
                monthly_limit_micros: None,
                strict: true,
                warn_percent: 80,
            },
        )
        .unwrap();
        set_model_price(&st.db, &key_id, "paid/model", 50_000_000, 50_000_000, "USD", "manual")
            .unwrap();
        let over_budget = create_timer_at(
            &st.db,
            &CreateTimerInput {
                chat_id: "chat-1".into(),
                branch_id: None,
                project_id: None,
                model_id: format!("api:{key_id}:paid/model"),
                task: "Expensive background job".into(),
                due_at_ms: Some(t0 + 10_000),
                due_at: None,
                delay_seconds: None,
                timezone: "UTC".into(),
                permissions: TimerPermissions::default(),
            },
            t0,
        )
        .unwrap();
        let res = fire_timer_at(&st, &over_budget.id, false, t0 + 10_000).unwrap();
        assert!(matches!(res, FireOutcome::BlockedBudget { .. }));

        // Revoking key cancels/blocks pending timer bound to it.
        let key_timer = create_timer_at(
            &st.db,
            &CreateTimerInput {
                chat_id: "chat-1".into(),
                branch_id: None,
                project_id: None,
                model_id: format!("api:{key_id}:paid/model"),
                task: "Uses revoked key".into(),
                due_at_ms: Some(t0 + 50_000),
                due_at: None,
                delay_seconds: None,
                timezone: "UTC".into(),
                permissions: TimerPermissions::default(),
            },
            t0,
        )
        .unwrap();
        st.db
            .with_conn(|c| {
                budgets::mark_key_revoked(c, &key_id, t0 + 25_000)?;
                cancel_for_revoked_key(c, &key_id, t0 + 25_000)?;
                Ok(())
            })
            .unwrap();
        let after = list_timers(&st.db, Some("chat-1"), Some("blocked_key_revoked")).unwrap();
        assert!(after.iter().any(|t| t.id == key_timer.id));
    }

    #[tokio::test]
    async fn due_timer_fires_exactly_once_through_queue() {
        let (_tmp, st) = crate::remote::tests::test_state();
        seed_chat(&st, "chat-fire");
        let service = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(|| async {
                (
                    [("content-type", "text/event-stream")],
                    "data: {\"choices\":[{\"delta\":{\"content\":\"done\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                )
            }),
        );
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", socket.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(socket, service).await.unwrap() });
        let session = crate::db::CloudSessionRecord {
            id: "mock".into(),
            provider: "mock".into(),
            external_instance_id: None,
            model_id: "mock".into(),
            gpu_name: "mock".into(),
            hourly_rate_usd: 0.0,
            time_limit_minutes: 60,
            idle_timeout_minutes: 0,
            status: "running".into(),
            endpoint_url: None,
            started_at_ms: 0,
            last_activity_ms: 0,
            expires_at_ms: i64::MAX,
        };
        st.backends
            .attach_cloud(
                "mock".into(),
                &session,
                reqwest::Client::builder().no_proxy().build().unwrap(),
                url,
            )
            .await;

        let t0 = 1_800_000_000_000i64;
        let timer = create_timer_at(
            &st.db,
            &CreateTimerInput {
                chat_id: "chat-fire".into(),
                branch_id: None,
                project_id: None,
                model_id: "mock".into(),
                task: "Scheduled ping".into(),
                due_at_ms: Some(t0 + 5_000),
                due_at: None,
                delay_seconds: None,
                timezone: "UTC".into(),
                permissions: TimerPermissions {
                    agent: false,
                    ..Default::default()
                },
            },
            t0,
        )
        .unwrap();

        let first = fire_timer_at(&st, &timer.id, false, t0 + 5_000).unwrap();
        assert!(matches!(first, FireOutcome::Queued { .. }), "{first:?}");
        // Second fire attempt on the same timer MUST be skipped (fire once invariant).
        let second = fire_timer_at(&st, &timer.id, false, t0 + 5_001).unwrap();
        assert!(matches!(second, FireOutcome::Skipped { .. }), "{second:?}");

        // Wait for the queued run to complete and verify message appeared once.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if !st.agent.active_in("chat-fire") {
                    let msgs = st.db.list_messages("chat-fire").unwrap();
                    if msgs.iter().any(|m| m.role == "assistant") {
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();

        let msgs = st.db.list_messages("chat-fire").unwrap();
        assert_eq!(msgs.iter().filter(|m| m.role == "user").count(), 1);
        assert_eq!(msgs.iter().filter(|m| m.role == "assistant").count(), 1);
        server.abort();
    }
}
