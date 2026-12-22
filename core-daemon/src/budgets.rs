//! Per-key budget accounting without storing secret key values.
//!
//! Every billable attempt reserves its upper-bound estimate in a single SQLite `IMMEDIATE`
//! transaction under a unique `attempt_id`, then reconciles to actual usage on completion
//! (or releases automatically on drop/cancel/error). Day and month windows are anchored in
//! the user's configured timezone.

use crate::{api::AppState, db::Database};
use anyhow::{anyhow, ensure, Result};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, put},
    Json, Router,
};
use chrono::{Datelike, FixedOffset, TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum BudgetError {
    #[error("Ключ провайдера отозван или удалён")]
    KeyRevoked,
    #[error("Цена для модели «{model_id}» неизвестна при строгом лимите бюджета")]
    UnknownPrice { key_id: String, model_id: String },
    #[error("Превышен дневной лимит бюджета ({used_display} + {reserved_display} > {limit_display} {currency})")]
    DailyLimitExceeded {
        used_display: String,
        reserved_display: String,
        limit_display: String,
        currency: String,
    },
    #[error("Превышен месячный лимит бюджета ({used_display} + {reserved_display} > {limit_display} {currency})")]
    MonthlyLimitExceeded {
        used_display: String,
        reserved_display: String,
        limit_display: String,
        currency: String,
    },
    #[error("{0}")]
    Internal(#[from] anyhow::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeyBudget {
    pub key_id: String,
    pub currency: String,
    pub timezone: String,
    pub daily_limit_micros: Option<i64>,
    pub monthly_limit_micros: Option<i64>,
    pub strict: bool,
    pub warn_percent: u8,
    pub revoked_at_ms: Option<i64>,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetConfigInput {
    #[serde(default = "default_currency")]
    pub currency: String,
    #[serde(default = "default_timezone")]
    pub timezone: String,
    pub daily_limit_micros: Option<i64>,
    pub monthly_limit_micros: Option<i64>,
    #[serde(default = "default_true")]
    pub strict: bool,
    #[serde(default = "default_warn_percent")]
    pub warn_percent: u8,
}

fn default_currency() -> String {
    "USD".into()
}
fn default_timezone() -> String {
    "UTC".into()
}
fn default_true() -> bool {
    true
}
fn default_warn_percent() -> u8 {
    80
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelPrice {
    pub key_id: String,
    pub model_id: String,
    pub prompt_per_million_micros: i64,
    pub completion_per_million_micros: i64,
    pub currency: String,
    pub source: String,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetPriceInput {
    pub model_id: String,
    pub prompt_per_million_micros: i64,
    pub completion_per_million_micros: i64,
    #[serde(default = "default_currency")]
    pub currency: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetLedgerEntry {
    pub attempt_id: String,
    pub key_id: String,
    pub model_id: String,
    pub kind: String,
    pub status: String,
    pub reserved_micros: i64,
    pub actual_micros: i64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub day_key: String,
    pub month_key: String,
    pub created_at_ms: i64,
    pub settled_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetSummary {
    pub config: KeyBudget,
    pub day_key: String,
    pub month_key: String,
    pub day_spent_micros: i64,
    pub day_reserved_micros: i64,
    pub month_spent_micros: i64,
    pub month_reserved_micros: i64,
    pub daily_warning: bool,
    pub monthly_warning: bool,
}

#[derive(Debug, Clone)]
pub struct ReserveRequest {
    pub attempt_id: String,
    pub key_id: String,
    pub model_id: String,
    /// "chat" | "retry" | "summary" | "timer" | "escalation"
    pub kind: String,
    pub estimated_prompt_tokens: u64,
    pub max_completion_tokens: u64,
    pub owner_approved_unknown_price: bool,
}

#[derive(Debug, Clone)]
pub struct ReservationInfo {
    pub attempt_id: String,
    pub key_id: String,
    #[allow(dead_code)]
    pub reserved_micros: i64,
    pub currency: String,
    pub daily_warning: bool,
    pub monthly_warning: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ActualUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    /// Exact provider-reported cost in micros (e.g. OpenRouter `usage.cost * 1e6`), if provided.
    pub exact_cost_micros: Option<i64>,
}

/// RAII handle for an active reservation. If dropped before `settle()`, it is released when the
/// request never reached the provider, and charged in full once it has.
pub struct BudgetHold {
    db: Database,
    info: ReservationInfo,
    finished: bool,
    /// Estimated prompt and completion tokens of a request that was sent.
    sent: Option<(u64, u64)>,
}

impl BudgetHold {
    pub fn new(db: Database, info: ReservationInfo) -> Self {
        Self {
            db,
            info,
            finished: false,
            sent: None,
        }
    }

    /// The request is leaving, so the provider may bill for it even if we stop listening.
    pub fn mark_sent(&mut self, prompt_tokens: u64, completion_tokens: u64) {
        self.sent = Some((prompt_tokens, completion_tokens));
    }

    /// The provider never got the request, or refused it.
    pub fn mark_unsent(&mut self) {
        self.sent = None;
    }

    pub fn info(&self) -> &ReservationInfo {
        &self.info
    }

    pub fn settle(mut self, usage: ActualUsage) -> Result<i64> {
        self.finished = true;
        settle_at(&self.db, &self.info.attempt_id, usage, now_ms())
    }
}

impl Drop for BudgetHold {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let _ = match self.sent {
            Some((prompt_tokens, completion_tokens)) => {
                let usage = ActualUsage { prompt_tokens, completion_tokens, exact_cost_micros: None };
                settle_at(&self.db, &self.info.attempt_id, usage, now_ms()).map(|_| ())
            }
            None => release_at(&self.db, &self.info.attempt_id, now_ms()),
        };
    }
}

pub fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS key_budgets (
            key_id TEXT PRIMARY KEY,
            currency TEXT NOT NULL DEFAULT 'USD',
            timezone TEXT NOT NULL DEFAULT 'UTC',
            daily_limit_micros INTEGER,
            monthly_limit_micros INTEGER,
            strict INTEGER NOT NULL DEFAULT 1,
            warn_percent INTEGER NOT NULL DEFAULT 80,
            revoked_at_ms INTEGER,
            updated_at_ms INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS model_prices (
            key_id TEXT NOT NULL,
            model_id TEXT NOT NULL,
            prompt_per_million_micros INTEGER NOT NULL,
            completion_per_million_micros INTEGER NOT NULL,
            currency TEXT NOT NULL DEFAULT 'USD',
            source TEXT NOT NULL DEFAULT 'manual',
            updated_at_ms INTEGER NOT NULL,
            PRIMARY KEY (key_id, model_id)
        );

        CREATE TABLE IF NOT EXISTS budget_ledger (
            attempt_id TEXT PRIMARY KEY,
            key_id TEXT NOT NULL,
            model_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            status TEXT NOT NULL,
            reserved_micros INTEGER NOT NULL,
            actual_micros INTEGER NOT NULL DEFAULT 0,
            prompt_tokens INTEGER NOT NULL DEFAULT 0,
            completion_tokens INTEGER NOT NULL DEFAULT 0,
            day_key TEXT NOT NULL,
            month_key TEXT NOT NULL,
            created_at_ms INTEGER NOT NULL,
            settled_at_ms INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_budget_ledger_key_day
            ON budget_ledger(key_id, day_key, status);
        CREATE INDEX IF NOT EXISTS idx_budget_ledger_key_month
            ON budget_ledger(key_id, month_key, status);
        "#,
    )?;
    Ok(())
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/budgets", get(list_budgets_handler))
        .route(
            "/api/v1/budgets/{key_id}",
            get(get_budget_handler).put(put_budget_handler),
        )
        .route("/api/v1/budgets/{key_id}/prices", put(put_price_handler))
        .route("/api/v1/budgets/{key_id}/ledger", get(list_ledger_handler))
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn format_micros(micros: i64) -> String {
    let sign = if micros < 0 { "-" } else { "" };
    let abs = micros.unsigned_abs();
    let whole = abs / 1_000_000;
    let frac = (abs % 1_000_000) / 100; // 4 decimal places
    format!("{sign}{whole}.{frac:04}")
}

/// Parses UTC, fixed offsets (`+03:00`, `-05:30`, `UTC+3`), or common IANA timezone names.
pub fn parse_timezone(raw: &str) -> Result<FixedOffset> {
    let tz = raw.trim();
    if tz.eq_ignore_ascii_case("UTC") || tz.eq_ignore_ascii_case("Z") || tz.eq_ignore_ascii_case("GMT") {
        return Ok(FixedOffset::east_opt(0).unwrap());
    }
    let named: Option<i32> = match tz {
        "Europe/London" | "Etc/UTC" | "Etc/GMT" => Some(0),
        "Europe/Berlin" | "Europe/Paris" | "Europe/Warsaw" | "Europe/Prague" | "Europe/Rome" | "Europe/Madrid" => Some(3600),
        "Europe/Kyiv" | "Europe/Kiev" | "Europe/Helsinki" | "Europe/Riga" | "Europe/Vilnius" | "Europe/Bucharest" | "Europe/Athens" => Some(2 * 3600),
        "Europe/Moscow" | "Europe/Minsk" | "Europe/Istanbul" | "Asia/Riyadh" => Some(3 * 3600),
        "Asia/Dubai" | "Asia/Baku" | "Asia/Tbilisi" | "Asia/Yerevan" | "Europe/Samara" => Some(4 * 3600),
        "Asia/Yekaterinburg" | "Asia/Tashkent" | "Asia/Almaty" => Some(5 * 3600),
        "Asia/Kolkata" | "Asia/Calcutta" => Some(5 * 3600 + 1800),
        "Asia/Omsk" | "Asia/Bishkek" => Some(6 * 3600),
        "Asia/Novosibirsk" | "Asia/Krasnoyarsk" | "Asia/Bangkok" | "Asia/Jakarta" => Some(7 * 3600),
        "Asia/Irkutsk" | "Asia/Shanghai" | "Asia/Singapore" | "Asia/Hong_Kong" => Some(8 * 3600),
        "Asia/Tokyo" | "Asia/Seoul" | "Asia/Yakutsk" => Some(9 * 3600),
        "Asia/Vladivostok" | "Australia/Sydney" => Some(10 * 3600),
        "America/Sao_Paulo" => Some(-3 * 3600),
        "America/New_York" | "America/Toronto" => Some(-5 * 3600),
        "America/Chicago" => Some(-6 * 3600),
        "America/Denver" => Some(-7 * 3600),
        "America/Los_Angeles" | "America/Vancouver" => Some(-8 * 3600),
        _ => None,
    };
    if let Some(secs) = named {
        return FixedOffset::east_opt(secs).ok_or_else(|| anyhow!("Некорректный часовой пояс: {tz}"));
    }
    let stripped = tz
        .strip_prefix("UTC")
        .or_else(|| tz.strip_prefix("utc"))
        .or_else(|| tz.strip_prefix("GMT"))
        .unwrap_or(tz);
    let (sign, rest) = if let Some(r) = stripped.strip_prefix('+') {
        (1i32, r)
    } else if let Some(r) = stripped.strip_prefix('-') {
        (-1i32, r)
    } else {
        anyhow::bail!("Неподдерживаемый часовой пояс: {tz}");
    };
    let (h_str, m_str) = rest.split_once(':').unwrap_or((rest, "0"));
    let hours: i32 = h_str.parse().map_err(|_| anyhow!("Некорректный часовой пояс: {tz}"))?;
    let mins: i32 = m_str.parse().map_err(|_| anyhow!("Некорректный часовой пояс: {tz}"))?;
    ensure!(
        (0..=14).contains(&hours) && (0..60).contains(&mins) && !(hours == 14 && mins > 0),
        "Часовой пояс вне допустимого диапазона: {tz}"
    );
    let secs = sign * (hours * 3600 + mins * 60);
    FixedOffset::east_opt(secs).ok_or_else(|| anyhow!("Некорректный часовой пояс: {tz}"))
}

pub fn period_keys(now_ms: i64, tz: &str) -> Result<(String, String)> {
    let offset = parse_timezone(tz)?;
    let dt = Utc
        .timestamp_millis_opt(now_ms)
        .single()
        .ok_or_else(|| anyhow!("Некорректная метка времени"))?
        .with_timezone(&offset);
    let day = format!("{:04}-{:02}-{:02}", dt.year(), dt.month(), dt.day());
    let month = format!("{:04}-{:02}", dt.year(), dt.month());
    Ok((day, month))
}

fn validate_currency(raw: &str) -> Result<String> {
    let cur = raw.trim().to_ascii_uppercase();
    ensure!(
        cur.len() == 3 && cur.bytes().all(|b| b.is_ascii_uppercase()),
        "Валюта должна быть 3-буквенным кодом (например, USD, EUR, RUB)"
    );
    Ok(cur)
}

pub fn upsert_budget(db: &Database, key_id: &str, input: &BudgetConfigInput) -> Result<KeyBudget> {
    let key_id = key_id.trim();
    ensure!(!key_id.is_empty(), "Пустой идентификатор ключа");
    let currency = validate_currency(&input.currency)?;
    parse_timezone(&input.timezone)?;
    ensure!(
        input.daily_limit_micros.is_none_or(|v| v >= 0)
            && input.monthly_limit_micros.is_none_or(|v| v >= 0),
        "Лимит бюджета не может быть отрицательным"
    );
    ensure!(
        (1..=100).contains(&input.warn_percent),
        "Порог предупреждения должен быть от 1 до 100%"
    );
    let now = now_ms();
    db.with_conn(|conn| {
        let existing_revoked: Option<i64> = conn
            .query_row(
                "SELECT revoked_at_ms FROM key_budgets WHERE key_id=?1",
                [key_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        conn.execute(
            "INSERT INTO key_budgets(key_id, currency, timezone, daily_limit_micros, monthly_limit_micros, strict, warn_percent, revoked_at_ms, updated_at_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(key_id) DO UPDATE SET
               currency=excluded.currency,
               timezone=excluded.timezone,
               daily_limit_micros=excluded.daily_limit_micros,
               monthly_limit_micros=excluded.monthly_limit_micros,
               strict=excluded.strict,
               warn_percent=excluded.warn_percent,
               updated_at_ms=excluded.updated_at_ms",
            params![
                key_id,
                currency,
                input.timezone.trim(),
                input.daily_limit_micros,
                input.monthly_limit_micros,
                if input.strict { 1 } else { 0 },
                i64::from(input.warn_percent),
                existing_revoked,
                now
            ],
        )?;
        Ok(KeyBudget {
            key_id: key_id.to_owned(),
            currency,
            timezone: input.timezone.trim().to_owned(),
            daily_limit_micros: input.daily_limit_micros,
            monthly_limit_micros: input.monthly_limit_micros,
            strict: input.strict,
            warn_percent: input.warn_percent,
            revoked_at_ms: existing_revoked,
            updated_at_ms: now,
        })
    })
}

pub fn set_model_price(
    db: &Database,
    key_id: &str,
    model_id: &str,
    prompt_per_million_micros: i64,
    completion_per_million_micros: i64,
    currency: &str,
    source: &str,
) -> Result<ModelPrice> {
    let currency = validate_currency(currency)?;
    ensure!(
        !key_id.trim().is_empty() && !model_id.trim().is_empty(),
        "Укажите ключ и модель"
    );
    ensure!(
        prompt_per_million_micros >= 0 && completion_per_million_micros >= 0,
        "Цена не может быть отрицательной"
    );
    let now = now_ms();
    db.with_conn(|conn| {
        upsert_model_price_conn(
            conn,
            key_id.trim(),
            model_id.trim(),
            prompt_per_million_micros,
            completion_per_million_micros,
            &currency,
            source,
            now,
        )
    })
}

pub(crate) fn upsert_model_price_conn(
    conn: &Connection,
    key_id: &str,
    model_id: &str,
    prompt_per_million_micros: i64,
    completion_per_million_micros: i64,
    currency: &str,
    source: &str,
    now: i64,
) -> Result<ModelPrice> {
    conn.execute(
        "INSERT INTO model_prices(key_id, model_id, prompt_per_million_micros, completion_per_million_micros, currency, source, updated_at_ms)
         VALUES (?1,?2,?3,?4,?5,?6,?7)
         ON CONFLICT(key_id, model_id) DO UPDATE SET
           prompt_per_million_micros = CASE WHEN model_prices.source='manual' AND excluded.source='catalog' THEN model_prices.prompt_per_million_micros ELSE excluded.prompt_per_million_micros END,
           completion_per_million_micros = CASE WHEN model_prices.source='manual' AND excluded.source='catalog' THEN model_prices.completion_per_million_micros ELSE excluded.completion_per_million_micros END,
           currency = CASE WHEN model_prices.source='manual' AND excluded.source='catalog' THEN model_prices.currency ELSE excluded.currency END,
           source = CASE WHEN model_prices.source='manual' AND excluded.source='catalog' THEN model_prices.source ELSE excluded.source END,
           updated_at_ms = excluded.updated_at_ms",
        params![
            key_id,
            model_id,
            prompt_per_million_micros,
            completion_per_million_micros,
            currency,
            source,
            now
        ],
    )?;
    Ok(ModelPrice {
        key_id: key_id.to_owned(),
        model_id: model_id.to_owned(),
        prompt_per_million_micros,
        completion_per_million_micros,
        currency: currency.to_owned(),
        source: source.to_owned(),
        updated_at_ms: now,
    })
}

pub(crate) fn mark_key_revoked(conn: &Connection, key_id: &str, now_ms: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO key_budgets(key_id, currency, timezone, strict, warn_percent, revoked_at_ms, updated_at_ms)
         VALUES (?1, 'USD', 'UTC', 1, 80, ?2, ?2)
         ON CONFLICT(key_id) DO UPDATE SET revoked_at_ms=excluded.revoked_at_ms, updated_at_ms=excluded.updated_at_ms",
        params![key_id, now_ms],
    )?;
    // Release any lingering in-flight reservations for this revoked key.
    conn.execute(
        "UPDATE budget_ledger SET status='released', actual_micros=0, settled_at_ms=?2
         WHERE key_id=?1 AND status='reserved'",
        params![key_id, now_ms],
    )?;
    Ok(())
}

fn load_budget(conn: &Connection, key_id: &str) -> Result<Option<KeyBudget>> {
    Ok(conn
        .query_row(
            "SELECT key_id, currency, timezone, daily_limit_micros, monthly_limit_micros, strict, warn_percent, revoked_at_ms, updated_at_ms
             FROM key_budgets WHERE key_id=?1",
            [key_id],
            |r| {
                Ok(KeyBudget {
                    key_id: r.get(0)?,
                    currency: r.get(1)?,
                    timezone: r.get(2)?,
                    daily_limit_micros: r.get(3)?,
                    monthly_limit_micros: r.get(4)?,
                    strict: r.get::<_, i64>(5)? != 0,
                    warn_percent: r.get::<_, i64>(6)?.clamp(1, 100) as u8,
                    revoked_at_ms: r.get(7)?,
                    updated_at_ms: r.get(8)?,
                })
            },
        )
        .optional()?)
}

fn lookup_price(conn: &Connection, key_id: &str, model_id: &str, currency: &str) -> Result<Option<ModelPrice>> {
    for candidate_key in [key_id, "*"] {
        let row = conn
            .query_row(
                "SELECT key_id, model_id, prompt_per_million_micros, completion_per_million_micros, currency, source, updated_at_ms
                 FROM model_prices WHERE key_id=?1 AND model_id=?2 AND currency=?3",
                params![candidate_key, model_id, currency],
                |r| {
                    Ok(ModelPrice {
                        key_id: r.get(0)?,
                        model_id: r.get(1)?,
                        prompt_per_million_micros: r.get(2)?,
                        completion_per_million_micros: r.get(3)?,
                        currency: r.get(4)?,
                        source: r.get(5)?,
                        updated_at_ms: r.get(6)?,
                    })
                },
            )
            .optional()?;
        if row.is_some() {
            return Ok(row);
        }
    }
    Ok(None)
}

pub fn calculate_cost_micros(
    price: &ModelPrice,
    prompt_tokens: u64,
    completion_tokens: u64,
) -> i64 {
    let prompt = (u128::from(prompt_tokens) * u128::from(price.prompt_per_million_micros.max(0) as u64))
        .div_ceil(1_000_000);
    let completion = (u128::from(completion_tokens)
        * u128::from(price.completion_per_million_micros.max(0) as u64))
    .div_ceil(1_000_000);
    (prompt + completion).min(i64::MAX as u128) as i64
}

fn period_exposure(
    conn: &Connection,
    key_id: &str,
    column: &str,
    key: &str,
) -> Result<(i64, i64)> {
    let sql = format!(
        "SELECT
            COALESCE(SUM(CASE WHEN status='settled' THEN actual_micros ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN status='reserved' THEN reserved_micros ELSE 0 END), 0)
         FROM budget_ledger WHERE key_id=?1 AND {column}=?2"
    );
    Ok(conn.query_row(&sql, params![key_id, key], |r| Ok((r.get(0)?, r.get(1)?)))?)
}

fn is_warning(used_plus_reserved: i64, limit: Option<i64>, warn_percent: u8) -> bool {
    limit.is_some_and(|lim| {
        lim > 0 && u128::from(used_plus_reserved.max(0) as u64) * 100 >= u128::from(lim as u64) * u128::from(warn_percent)
    })
}

fn check_key_active(conn: &Connection, key_id: &str, cfg: &Option<KeyBudget>) -> Result<(), BudgetError> {
    if cfg.as_ref().is_some_and(|c| c.revoked_at_ms.is_some()) {
        return Err(BudgetError::KeyRevoked);
    }
    // If api_sources has entries and this key is a UUID matching api_sources, ensure it hasn't been deleted.
    if Uuid::parse_str(key_id).is_ok() {
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM api_sources WHERE id=?1)",
                [key_id],
                |r| r.get(0),
            )
            .map_err(|e| BudgetError::Internal(e.into()))?;
        if !exists {
            return Err(BudgetError::KeyRevoked);
        }
    }
    Ok(())
}

/// Atomically reserves the upper-bound estimated cost for a billable attempt inside an
/// `IMMEDIATE` transaction. Idempotent by `attempt_id`.
pub fn reserve_at(
    db: &Database,
    req: &ReserveRequest,
    now_ms: i64,
) -> std::result::Result<ReservationInfo, BudgetError> {
    if req.attempt_id.trim().is_empty() {
        return Err(BudgetError::Internal(anyhow!("Пустой идентификатор попытки")));
    }
    db.with_conn_mut(|conn| {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| anyhow!(e))?;

        // Idempotent retry of the same attempt_id.
        if let Some((existing_key, existing_model, existing_reserved)) = tx
            .query_row(
                "SELECT key_id, model_id, reserved_micros FROM budget_ledger WHERE attempt_id=?1",
                [&req.attempt_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)),
            )
            .optional()
            .map_err(|e| anyhow!(e))?
        {
            if existing_key != req.key_id || existing_model != req.model_id {
                return Ok(Err(BudgetError::Internal(anyhow!(
                    "Идентификатор попытки уже занят другим запросом"
                ))));
            }
            let cfg = load_budget(&tx, &req.key_id)?;
            let currency = cfg.as_ref().map_or_else(|| "USD".to_owned(), |c| c.currency.clone());
            tx.commit().map_err(|e| anyhow!(e))?;
            return Ok(Ok(ReservationInfo {
                attempt_id: req.attempt_id.clone(),
                key_id: req.key_id.clone(),
                reserved_micros: existing_reserved,
                currency,
                daily_warning: false,
                monthly_warning: false,
            }));
        }

        let cfg = load_budget(&tx, &req.key_id)?;
        if let Err(err) = check_key_active(&tx, &req.key_id, &cfg) {
            return Ok(Err(err));
        }

        let currency = cfg.as_ref().map_or_else(|| "USD".to_owned(), |c| c.currency.clone());
        let tz = cfg.as_ref().map_or_else(|| "UTC".to_owned(), |c| c.timezone.clone());
        let strict = cfg.as_ref().is_some_and(|c| c.strict);
        let warn_percent = cfg.as_ref().map_or(80, |c| c.warn_percent);
        let daily_limit = cfg.as_ref().and_then(|c| c.daily_limit_micros);
        let monthly_limit = cfg.as_ref().and_then(|c| c.monthly_limit_micros);
        let has_limit = daily_limit.is_some() || monthly_limit.is_some();

        let (day_key, month_key) = period_keys(now_ms, &tz)?;
        let price = lookup_price(&tx, &req.key_id, &req.model_id, &currency)?;
        let reserved_micros = match &price {
            Some(p) => calculate_cost_micros(
                p,
                req.estimated_prompt_tokens,
                req.max_completion_tokens,
            ),
            None => {
                if strict && has_limit && !req.owner_approved_unknown_price {
                    return Ok(Err(BudgetError::UnknownPrice {
                        key_id: req.key_id.clone(),
                        model_id: req.model_id.clone(),
                    }));
                }
                0
            }
        };

        let (day_spent, day_reserved) = period_exposure(&tx, &req.key_id, "day_key", &day_key)?;
        let (month_spent, month_reserved) =
            period_exposure(&tx, &req.key_id, "month_key", &month_key)?;
        let day_used = day_spent + day_reserved;
        let month_used = month_spent + month_reserved;

        if strict {
            if let Some(lim) = daily_limit {
                if day_used.saturating_add(reserved_micros) > lim {
                    return Ok(Err(BudgetError::DailyLimitExceeded {
                        used_display: format_micros(day_used),
                        reserved_display: format_micros(reserved_micros),
                        limit_display: format_micros(lim),
                        currency: currency.clone(),
                    }));
                }
            }
            if let Some(lim) = monthly_limit {
                if month_used.saturating_add(reserved_micros) > lim {
                    return Ok(Err(BudgetError::MonthlyLimitExceeded {
                        used_display: format_micros(month_used),
                        reserved_display: format_micros(reserved_micros),
                        limit_display: format_micros(lim),
                        currency: currency.clone(),
                    }));
                }
            }
        }

        tx.execute(
            "INSERT INTO budget_ledger(attempt_id, key_id, model_id, kind, status, reserved_micros, actual_micros, prompt_tokens, completion_tokens, day_key, month_key, created_at_ms)
             VALUES (?1,?2,?3,?4,'reserved',?5,0,0,0,?6,?7,?8)",
            params![
                req.attempt_id,
                req.key_id,
                req.model_id,
                req.kind,
                reserved_micros,
                day_key,
                month_key,
                now_ms
            ],
        )
        .map_err(|e| anyhow!(e))?;
        tx.commit().map_err(|e| anyhow!(e))?;

        let daily_warning = is_warning(day_used.saturating_add(reserved_micros), daily_limit, warn_percent);
        let monthly_warning = is_warning(month_used.saturating_add(reserved_micros), monthly_limit, warn_percent);

        Ok(Ok(ReservationInfo {
            attempt_id: req.attempt_id.clone(),
            key_id: req.key_id.clone(),
            reserved_micros,
            currency,
            daily_warning,
            monthly_warning,
        }))
    })
    .unwrap_or_else(|e| Err(BudgetError::Internal(e)))
}

pub fn reserve(
    db: &Database,
    req: &ReserveRequest,
) -> std::result::Result<BudgetHold, BudgetError> {
    let info = reserve_at(db, req, now_ms())?;
    Ok(BudgetHold::new(db.clone(), info))
}

/// Read-only budget pre-check used by deferred timers before enqueueing a task.
pub fn precheck_at(
    db: &Database,
    key_id: &str,
    model_id: &str,
    estimated_prompt_tokens: u64,
    max_completion_tokens: u64,
    owner_approved_unknown_price: bool,
    now_ms: i64,
) -> std::result::Result<(), BudgetError> {
    db.with_conn(|conn| {
        let cfg = load_budget(conn, key_id)?;
        if let Err(err) = check_key_active(conn, key_id, &cfg) {
            return Ok(Err(err));
        }
        let Some(cfg) = cfg else {
            return Ok(Ok(()));
        };
        let has_limit = cfg.daily_limit_micros.is_some() || cfg.monthly_limit_micros.is_some();
        let price = lookup_price(conn, key_id, model_id, &cfg.currency)?;
        let estimated = match &price {
            Some(p) => calculate_cost_micros(p, estimated_prompt_tokens, max_completion_tokens),
            None => {
                if cfg.strict && has_limit && !owner_approved_unknown_price {
                    return Ok(Err(BudgetError::UnknownPrice {
                        key_id: key_id.to_owned(),
                        model_id: model_id.to_owned(),
                    }));
                }
                0
            }
        };
        let (day_key, month_key) = period_keys(now_ms, &cfg.timezone)?;
        let (day_spent, day_reserved) = period_exposure(conn, key_id, "day_key", &day_key)?;
        let (month_spent, month_reserved) = period_exposure(conn, key_id, "month_key", &month_key)?;
        if cfg.strict {
            if let Some(lim) = cfg.daily_limit_micros {
                let used = day_spent + day_reserved;
                if used.saturating_add(estimated) > lim {
                    return Ok(Err(BudgetError::DailyLimitExceeded {
                        used_display: format_micros(used),
                        reserved_display: format_micros(estimated),
                        limit_display: format_micros(lim),
                        currency: cfg.currency.clone(),
                    }));
                }
            }
            if let Some(lim) = cfg.monthly_limit_micros {
                let used = month_spent + month_reserved;
                if used.saturating_add(estimated) > lim {
                    return Ok(Err(BudgetError::MonthlyLimitExceeded {
                        used_display: format_micros(used),
                        reserved_display: format_micros(estimated),
                        limit_display: format_micros(lim),
                        currency: cfg.currency.clone(),
                    }));
                }
            }
        }
        Ok(Ok(()))
    })
    .unwrap_or_else(|e| Err(BudgetError::Internal(e)))
}

/// Reconciles a reserved attempt to its actual billed cost in a single transaction.
pub fn settle_at(db: &Database, attempt_id: &str, usage: ActualUsage, now_ms: i64) -> Result<i64> {
    db.with_conn_mut(|conn| {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some((key_id, model_id, status, existing_actual)) = tx
            .query_row(
                "SELECT key_id, model_id, status, actual_micros FROM budget_ledger WHERE attempt_id=?1",
                [attempt_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()?
        else {
            anyhow::bail!("Запись бюджета не найдена");
        };
        if status == "settled" {
            return Ok(existing_actual);
        }
        if status == "released" {
            return Ok(0);
        }
        let currency = load_budget(&tx, &key_id)?
            .map_or_else(|| "USD".to_owned(), |c| c.currency);
        let actual = if let Some(exact) = usage.exact_cost_micros {
            exact.max(0)
        } else if let Some(price) = lookup_price(&tx, &key_id, &model_id, &currency)? {
            calculate_cost_micros(&price, usage.prompt_tokens, usage.completion_tokens)
        } else {
            0
        };
        tx.execute(
            "UPDATE budget_ledger
             SET status='settled', actual_micros=?2, prompt_tokens=?3, completion_tokens=?4, settled_at_ms=?5
             WHERE attempt_id=?1 AND status='reserved'",
            params![
                attempt_id,
                actual,
                usage.prompt_tokens as i64,
                usage.completion_tokens as i64,
                now_ms
            ],
        )?;
        tx.commit()?;
        Ok(actual)
    })
}

/// Releases an unused reservation (cancellation, network failure, or early abort).
pub fn release_at(db: &Database, attempt_id: &str, now_ms: i64) -> Result<()> {
    db.with_conn_mut(|conn| {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE budget_ledger SET status='released', actual_micros=0, settled_at_ms=?2
             WHERE attempt_id=?1 AND status='reserved'",
            params![attempt_id, now_ms],
        )?;
        tx.commit()?;
        Ok(())
    })
}

pub fn summary_at(db: &Database, key_id: &str, now_ms: i64) -> Result<Option<BudgetSummary>> {
    db.with_conn(|conn| {
        let Some(cfg) = load_budget(conn, key_id)? else {
            return Ok(None);
        };
        let (day_key, month_key) = period_keys(now_ms, &cfg.timezone)?;
        let (day_spent, day_reserved) = period_exposure(conn, key_id, "day_key", &day_key)?;
        let (month_spent, month_reserved) = period_exposure(conn, key_id, "month_key", &month_key)?;
        Ok(Some(BudgetSummary {
            daily_warning: is_warning(day_spent + day_reserved, cfg.daily_limit_micros, cfg.warn_percent),
            monthly_warning: is_warning(month_spent + month_reserved, cfg.monthly_limit_micros, cfg.warn_percent),
            config: cfg,
            day_key,
            month_key,
            day_spent_micros: day_spent,
            day_reserved_micros: day_reserved,
            month_spent_micros: month_spent,
            month_reserved_micros: month_reserved,
        }))
    })
}

pub fn list_summaries_at(db: &Database, now_ms: i64) -> Result<Vec<BudgetSummary>> {
    let ids = db.with_conn(|conn| {
        let mut stmt = conn.prepare("SELECT key_id FROM key_budgets ORDER BY updated_at_ms DESC")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(s) = summary_at(db, &id, now_ms)? {
            out.push(s);
        }
    }
    Ok(out)
}

pub fn list_ledger(db: &Database, key_id: &str, limit: usize) -> Result<Vec<BudgetLedgerEntry>> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT attempt_id, key_id, model_id, kind, status, reserved_micros, actual_micros, prompt_tokens, completion_tokens, day_key, month_key, created_at_ms, settled_at_ms
             FROM budget_ledger WHERE key_id=?1 ORDER BY created_at_ms DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![key_id, limit as i64], |r| {
            Ok(BudgetLedgerEntry {
                attempt_id: r.get(0)?,
                key_id: r.get(1)?,
                model_id: r.get(2)?,
                kind: r.get(3)?,
                status: r.get(4)?,
                reserved_micros: r.get(5)?,
                actual_micros: r.get(6)?,
                prompt_tokens: r.get::<_, i64>(7)?.max(0) as u64,
                completion_tokens: r.get::<_, i64>(8)?.max(0) as u64,
                day_key: r.get(9)?,
                month_key: r.get(10)?,
                created_at_ms: r.get(11)?,
                settled_at_ms: r.get(12)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// Estimates prompt tokens conservatively from an OpenAI-compatible JSON request body.
pub fn estimate_request_tokens(body: &serde_json::Value) -> (u64, u64) {
    // A picture is billed by its pixels, not by the length of its base64. This is about the most that one
    // costs at any of the supported providers.
    const IMAGE_TOKENS: u64 = 4800;
    let (mut prompt_bytes, mut images) = (0u64, 0u64);
    for message in body.get("messages").and_then(|v| v.as_array()).into_iter().flatten() {
        prompt_bytes += message.to_string().len() as u64;
        for part in message["content"].as_array().into_iter().flatten() {
            if part["type"] == "image_url" {
                prompt_bytes = prompt_bytes.saturating_sub(part.to_string().len() as u64);
                images += 1;
            }
        }
    }
    prompt_bytes += body
        .get("tools")
        .map(|v| v.to_string().len() as u64)
        .unwrap_or(0);
    // Conservative upper bound (~3 bytes per token + system framing margin).
    let prompt_tokens = (prompt_bytes / 3)
        .saturating_add(images * IMAGE_TOKENS)
        .saturating_add(64);
    let max_completion = body
        .get("max_completion_tokens")
        .or_else(|| body.get("max_tokens"))
        .and_then(|v| v.as_u64())
        .unwrap_or(2048);
    (prompt_tokens, max_completion)
}

/// Parses provider per-token price string (e.g. OpenRouter `"0.000003"`) into micros per 1M tokens.
pub fn parse_per_token_price_to_per_million_micros(raw: &serde_json::Value) -> Option<i64> {
    let usd_per_token = raw
        .as_f64()
        .or_else(|| raw.as_str()?.trim().parse::<f64>().ok())?;
    if !usd_per_token.is_finite() || usd_per_token < 0.0 {
        return None;
    }
    // 1 USD = 1e6 micros; per 1M tokens = usd_per_token * 1e6 * 1e6 = usd_per_token * 1e12.
    let scaled = (usd_per_token * 1_000_000_000_000.0).round();
    if scaled > i64::MAX as f64 {
        return None;
    }
    Some(scaled as i64)
}

// ---- HTTP API handlers ----

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

async fn list_budgets_handler(State(st): State<Arc<AppState>>) -> Response {
    match list_summaries_at(&st.db, now_ms()) {
        Ok(list) => Json(list).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn get_budget_handler(
    State(st): State<Arc<AppState>>,
    Path(key_id): Path<String>,
) -> Response {
    match summary_at(&st.db, &key_id, now_ms()) {
        Ok(Some(summary)) => Json(summary).into_response(),
        Ok(None) => err(StatusCode::NOT_FOUND, "Бюджет для этого ключа не настроен"),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn put_budget_handler(
    State(st): State<Arc<AppState>>,
    Path(key_id): Path<String>,
    Json(input): Json<BudgetConfigInput>,
) -> Response {
    match upsert_budget(&st.db, &key_id, &input)
        .and_then(|_| summary_at(&st.db, &key_id, now_ms()))
    {
        Ok(Some(summary)) => Json(summary).into_response(),
        Ok(None) => err(StatusCode::INTERNAL_SERVER_ERROR, "Не удалось сохранить бюджет"),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn put_price_handler(
    State(st): State<Arc<AppState>>,
    Path(key_id): Path<String>,
    Json(input): Json<SetPriceInput>,
) -> Response {
    match set_model_price(
        &st.db,
        &key_id,
        &input.model_id,
        input.prompt_per_million_micros,
        input.completion_per_million_micros,
        &input.currency,
        "manual",
    ) {
        Ok(price) => Json(price).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn list_ledger_handler(
    State(st): State<Arc<AppState>>,
    Path(key_id): Path<String>,
) -> Response {
    match list_ledger(&st.db, &key_id, 100) {
        Ok(rows) => Json(rows).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn seed_source(db: &Database, id: &str) {
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO api_sources(id, provider, active, models, selected) VALUES (?1,'openrouter',1,'[]','[]')",
                [id],
            )?;
            Ok(())
        })
        .unwrap();
    }

    fn ms(y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
        Utc.with_ymd_and_hms(y, m, d, h, min, 0)
            .unwrap()
            .timestamp_millis()
    }

    #[test]
    fn strict_limit_requires_known_price_unless_owner_approves() {
        let db = Database::in_memory().unwrap();
        let key_id = Uuid::new_v4().to_string();
        seed_source(&db, &key_id);
        upsert_budget(
            &db,
            &key_id,
            &BudgetConfigInput {
                currency: "USD".into(),
                timezone: "UTC".into(),
                daily_limit_micros: Some(1_000_000),
                monthly_limit_micros: Some(10_000_000),
                strict: true,
                warn_percent: 80,
            },
        )
        .unwrap();

        let mut req = ReserveRequest {
            attempt_id: Uuid::new_v4().to_string(),
            key_id: key_id.clone(),
            model_id: "unknown/model".into(),
            kind: "chat".into(),
            estimated_prompt_tokens: 1000,
            max_completion_tokens: 1000,
            owner_approved_unknown_price: false,
        };
        let err = reserve_at(&db, &req, ms(2026, 6, 1, 10, 0)).unwrap_err();
        assert!(matches!(err, BudgetError::UnknownPrice { .. }));

        // With explicit owner approval, unknown price call is allowed.
        req.owner_approved_unknown_price = true;
        let ok = reserve_at(&db, &req, ms(2026, 6, 1, 10, 0)).unwrap();
        assert_eq!(ok.reserved_micros, 0);
    }

    #[test]
    fn reserve_settle_release_idempotency_and_concurrent_contention() {
        let db = Database::in_memory().unwrap();
        let key_id = Uuid::new_v4().to_string();
        seed_source(&db, &key_id);
        upsert_budget(
            &db,
            &key_id,
            &BudgetConfigInput {
                currency: "USD".into(),
                timezone: "UTC".into(),
                daily_limit_micros: Some(100_000), // $0.10
                monthly_limit_micros: Some(500_000),
                strict: true,
                warn_percent: 70,
            },
        )
        .unwrap();
        // $10 / 1M prompt, $30 / 1M completion -> 2000 prompt = $0.02 (20_000), 2000 completion = $0.06 (60_000) -> max $0.08 (80_000)
        set_model_price(&db, &key_id, "m1", 10_000_000, 30_000_000, "USD", "manual").unwrap();

        let t = ms(2026, 6, 1, 12, 0);
        // Launch 8 concurrent reservations for $0.08 against a $0.10 daily cap: EXACTLY ONE must win!
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let db = db.clone();
                let key_id = key_id.clone();
                std::thread::spawn(move || {
                    reserve_at(
                        &db,
                        &ReserveRequest {
                            attempt_id: Uuid::new_v4().to_string(),
                            key_id,
                            model_id: "m1".into(),
                            kind: "chat".into(),
                            estimated_prompt_tokens: 2000,
                            max_completion_tokens: 2000,
                            owner_approved_unknown_price: false,
                        },
                        t,
                    )
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let wins: Vec<_> = results.into_iter().filter_map(Result::ok).collect();
        assert_eq!(wins.len(), 1, "only one concurrent attempt may fit within daily cap");
        assert!(wins[0].daily_warning, "80% >= 70% must trigger daily warning");

        // Replaying the exact same attempt_id is idempotent (no double charge).
        let replay = reserve_at(
            &db,
            &ReserveRequest {
                attempt_id: wins[0].attempt_id.clone(),
                key_id: key_id.clone(),
                model_id: "m1".into(),
                kind: "chat".into(),
                estimated_prompt_tokens: 2000,
                max_completion_tokens: 2000,
                owner_approved_unknown_price: false,
            },
            t,
        )
        .unwrap();
        assert_eq!(replay.reserved_micros, 80_000);

        // Actual reply only used 1000 prompt + 500 completion -> $0.01 + $0.015 = $0.025 (25_000 micros).
        let actual = settle_at(
            &db,
            &wins[0].attempt_id,
            ActualUsage {
                prompt_tokens: 1000,
                completion_tokens: 500,
                exact_cost_micros: None,
            },
            t + 1000,
        )
        .unwrap();
        assert_eq!(actual, 25_000);

        // Releasing/cancelling another attempt frees its reservation completely.
        let hold_req = ReserveRequest {
            attempt_id: Uuid::new_v4().to_string(),
            key_id: key_id.clone(),
            model_id: "m1".into(),
            kind: "summary".into(),
            estimated_prompt_tokens: 1000,
            max_completion_tokens: 1000,
            owner_approved_unknown_price: false,
        };
        let r2 = reserve_at(&db, &hold_req, t + 2000).unwrap();
        assert_eq!(r2.reserved_micros, 40_000);
        release_at(&db, &r2.attempt_id, t + 2500).unwrap();

        let sum = summary_at(&db, &key_id, t + 3000).unwrap().unwrap();
        assert_eq!(sum.day_spent_micros, 25_000);
        assert_eq!(sum.day_reserved_micros, 0);
    }

    #[test]
    fn timezone_day_and_month_rollover_resets_limits() {
        let db = Database::in_memory().unwrap();
        let key_id = Uuid::new_v4().to_string();
        seed_source(&db, &key_id);
        // UTC+03:00 (Moscow): 2026-06-30 20:30 UTC is 2026-06-30 23:30 +03:00;
        // 2026-06-30 21:05 UTC is ALREADY 2026-07-01 00:05 +03:00 (new day AND new month!).
        upsert_budget(
            &db,
            &key_id,
            &BudgetConfigInput {
                currency: "USD".into(),
                timezone: "Europe/Moscow".into(),
                daily_limit_micros: Some(50_000),
                monthly_limit_micros: Some(50_000),
                strict: true,
                warn_percent: 80,
            },
        )
        .unwrap();
        set_model_price(&db, &key_id, "m1", 50_000_000, 0, "USD", "manual").unwrap();

        let before_midnight = ms(2026, 6, 30, 20, 30);
        let r1 = reserve_at(
            &db,
            &ReserveRequest {
                attempt_id: Uuid::new_v4().to_string(),
                key_id: key_id.clone(),
                model_id: "m1".into(),
                kind: "chat".into(),
                estimated_prompt_tokens: 1000,
                max_completion_tokens: 0,
                owner_approved_unknown_price: false,
            },
            before_midnight,
        )
        .unwrap();
        settle_at(
            &db,
            &r1.attempt_id,
            ActualUsage {
                prompt_tokens: 1000,
                completion_tokens: 0,
                exact_cost_micros: None,
            },
            before_midnight + 1000,
        )
        .unwrap();

        // Still June 30 in Moscow -> daily & monthly limits exhausted.
        let blocked = reserve_at(
            &db,
            &ReserveRequest {
                attempt_id: Uuid::new_v4().to_string(),
                key_id: key_id.clone(),
                model_id: "m1".into(),
                kind: "retry".into(),
                estimated_prompt_tokens: 1000,
                max_completion_tokens: 0,
                owner_approved_unknown_price: false,
            },
            ms(2026, 6, 30, 20, 50),
        );
        assert!(matches!(blocked, Err(BudgetError::DailyLimitExceeded { .. })));

        // 21:05 UTC = 00:05 July 1 in Moscow -> both day AND month rolled over!
        let after_midnight = ms(2026, 6, 30, 21, 5);
        let r2 = reserve_at(
            &db,
            &ReserveRequest {
                attempt_id: Uuid::new_v4().to_string(),
                key_id: key_id.clone(),
                model_id: "m1".into(),
                kind: "escalation".into(),
                estimated_prompt_tokens: 1000,
                max_completion_tokens: 0,
                owner_approved_unknown_price: false,
            },
            after_midnight,
        )
        .unwrap();
        assert_eq!(r2.reserved_micros, 50_000);
        let sum = summary_at(&db, &key_id, after_midnight).unwrap().unwrap();
        assert_eq!(sum.day_key, "2026-07-01");
        assert_eq!(sum.month_key, "2026-07");
    }

    #[test]
    fn revoked_key_blocks_reservations_and_releases_pending() {
        let db = Database::in_memory().unwrap();
        let key_id = Uuid::new_v4().to_string();
        seed_source(&db, &key_id);
        upsert_budget(
            &db,
            &key_id,
            &BudgetConfigInput {
                currency: "USD".into(),
                timezone: "+02:00".into(),
                daily_limit_micros: Some(1_000_000),
                monthly_limit_micros: None,
                strict: true,
                warn_percent: 80,
            },
        )
        .unwrap();
        set_model_price(&db, &key_id, "m1", 10_000_000, 10_000_000, "USD", "manual").unwrap();
        let t = ms(2026, 6, 1, 9, 0);
        let _r = reserve_at(
            &db,
            &ReserveRequest {
                attempt_id: Uuid::new_v4().to_string(),
                key_id: key_id.clone(),
                model_id: "m1".into(),
                kind: "chat".into(),
                estimated_prompt_tokens: 1000,
                max_completion_tokens: 1000,
                owner_approved_unknown_price: false,
            },
            t,
        )
        .unwrap();

        db.with_conn(|c| mark_key_revoked(c, &key_id, t + 1000)).unwrap();
        let sum = summary_at(&db, &key_id, t + 2000).unwrap().unwrap();
        assert_eq!(sum.day_reserved_micros, 0);
        assert!(sum.config.revoked_at_ms.is_some());

        let err = reserve_at(
            &db,
            &ReserveRequest {
                attempt_id: Uuid::new_v4().to_string(),
                key_id,
                model_id: "m1".into(),
                kind: "timer".into(),
                estimated_prompt_tokens: 100,
                max_completion_tokens: 100,
                owner_approved_unknown_price: false,
            },
            t + 2000,
        );
        assert!(matches!(err, Err(BudgetError::KeyRevoked)));
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn dropping_a_sent_request_keeps_the_money_spent() {
        let db = Database::in_memory().unwrap();
        db.with_conn(|c| Ok(init_schema(c)?)).unwrap();
        let status = |id: &str| -> String {
            db.with_conn(|c| {
                Ok(c.query_row("SELECT status FROM budget_ledger WHERE attempt_id=?1", [id], |r| r.get(0))?)
            })
            .unwrap()
        };
        let hold = |id: &str| {
            reserve(
                &db,
                &ReserveRequest {
                    attempt_id: id.into(),
                    key_id: "key".into(),
                    model_id: "m".into(),
                    kind: "chat".into(),
                    estimated_prompt_tokens: 10,
                    max_completion_tokens: 10,
                    owner_approved_unknown_price: false,
                },
            )
            .unwrap()
        };
        drop(hold("never-sent"));
        assert_eq!(status("never-sent"), "released");
        let mut sent = hold("sent");
        sent.mark_sent(10, 10);
        drop(sent);
        assert_eq!(status("sent"), "settled");
    }
}
