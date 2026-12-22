//! Stage 8: Protected mode, Android Key Attestation verification, phone-signed HITL approvals,
//! HPKE secret storage, single-use nonce permits, policy classification, and safe `.env` export.

pub mod attestation;
pub mod cbor;
pub mod hpke;
pub mod protocol;
pub mod proxy;
pub mod sanitize;

use crate::{api::AppState, db::Database, secrets::SecretStore};
use anyhow::{anyhow, bail, ensure, Result};
use attestation::{
    parse_google_revocation_status_json, verify_android_attestation_chain_with_policy,
    AttestationPolicy, DEFAULT_ALLOWED_ANDROID_PACKAGES, GOOGLE_ATTESTATION_ROOT_SPKI_SHA256,
};
use axum::{
    extract::{ConnectInfo, Path as UrlPath, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use base64::Engine;
use chrono::Utc;
use protocol::{
    HitlOperationPayload, TrustEnvelope, MAX_TTL_MS, OP_HITL_APPROVE, OP_SECRET_STORE,
    PROTOCOL_DOMAIN, PROTOCOL_VERSION,
};
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use sanitize::{RevisionExclusion, SanitizedText};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, OnceLock},
};
use uuid::Uuid;
use zeroize::Zeroizing;

pub const DEFAULT_TTL_MS: i64 = 120_000;
const ATTESTATION_CHALLENGE_TTL_MS: i64 = 5 * 60 * 1000;
const ENROLLMENT_CODE_TTL_MS: i64 = 5 * 60 * 1000;
const REVOCATION_CACHE_TTL_MS: i64 = 6 * 60 * 60 * 1000;
const GOOGLE_ATTESTATION_STATUS_URL: &str = "https://android.googleapis.com/attestation/status";
const HPKE_INFO_SECRET_STORE: &[u8] = b"vetro.trust.secret_store.v1";

static GOOGLE_REVOCATION_CACHE: OnceLock<Mutex<Option<(i64, HashSet<String>)>>> = OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrustDevice {
    pub device_id: String,
    pub key_id: String,
    pub host_id: String,
    pub device_name: String,
    pub p256_public_key_b64: String,
    pub key_fingerprint: String,
    /// Derived strictly from verified Android Key Attestation ("strongbox" | "tee").
    pub attestation_level: String,
    pub hardware_backed: bool,
    pub created_at_ms: i64,
    pub rotated_from_key_id: Option<String>,
    pub revoked_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttestationChallenge {
    pub challenge_id: String,
    pub challenge_b64: String,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrollmentCode {
    pub code_id: String,
    pub code: String,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
}

/// Client registration payload: NEVER accepts self-reported `hardware_backed` or `attestation_level`!
/// Hardware security level is derived exclusively from verifying `attestation_chain_b64`.
#[derive(Debug, Clone, Deserialize)]
pub struct RegisterDeviceInput {
    pub device_id: String,
    pub key_id: String,
    pub device_name: String,
    pub p256_public_key_b64: String,
    pub attestation_challenge_id: String,
    pub attestation_chain_b64: Vec<String>,
    /// Required when NO active trusted device exists (initial bind or post-revoke recovery):
    /// single-use secret code generated locally on the host via `POST /api/v1/trust/enrollment-code`.
    #[serde(default)]
    pub enrollment_code: Option<String>,
    /// Required whenever an active trusted device already exists on this host:
    /// must be a valid P-256 signed HITL envelope from an already-active device.
    #[serde(default)]
    pub approval_envelope_b64: Option<String>,
}

/// Key rotation payload: REQUIRES a P-256 signature from the OLD active key AND
/// a verified Android Key Attestation chain for the NEW hardware key.
#[derive(Debug, Clone, Deserialize)]
pub struct RotateDeviceKeyInput {
    pub new_key_id: String,
    pub p256_public_key_b64: String,
    pub attestation_challenge_id: String,
    pub attestation_chain_b64: Vec<String>,
    /// Mandatory signed CBOR envelope produced by the device's CURRENT active key.
    pub signed_envelope_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrustChallenge {
    pub request_id: String,
    pub nonce_b64: String,
    pub host_id: String,
    pub project_id: String,
    pub op_type: String,
    pub payload_hash_hex: String,
    pub frozen_payload_json: String,
    pub status: String,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermitReceipt {
    pub request_id: String,
    pub op_type: String,
    pub project_id: String,
    pub device_id: String,
    pub key_id: String,
    pub status: String,
    pub detail: String,
    pub consumed_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperationRisk {
    Safe,
    Critical(String),
}

/// Fail-closed operation risk classifier shared across chat, queue, MCP, Freefall, timers, and API.
pub fn classify_operation(
    tool_id: &str,
    action: &str,
    command: Option<&str>,
    outside_sandbox: bool,
    involves_secret: bool,
) -> OperationRisk {
    if involves_secret {
        return OperationRisk::Critical("Применение или экспорт секрета требует подтверждения".into());
    }
    if outside_sandbox {
        return OperationRisk::Critical("Действие за пределами песочницы проекта требует подтверждения".into());
    }
    let tool = tool_id.trim().to_ascii_lowercase();
    let act = action.trim().to_ascii_lowercase();

    if tool.contains("freefall") || tool.contains("drive") {
        if act.contains("observe") || act.contains("screenshot") {
            return OperationRisk::Critical("Доступ к экрану в Freefall требует подтверждения".into());
        }
        return OperationRisk::Critical("Управление ПК (Freefall Drive) требует пошагового подтверждения".into());
    }

    if matches!(
        tool.as_str(),
        "delete_file"
            | "write_file"
            | "edit_file"
            | "splice_edit"
            | "install_skill"
            | "generate_media"
            | "secret_store"
            | "secret_export"
            | "dotenv_export"
            | "payment"
            | "publish"
    ) {
        return OperationRisk::Critical(format!("Критическая операция: {tool_id}"));
    }

    if tool == "browser" {
        if matches!(act.as_str(), "snapshot" | "read" | "get_title" | "get_url") {
            return OperationRisk::Safe;
        }
        return OperationRisk::Critical(format!("Действие в браузере ({action}) требует подтверждения"));
    }

    if tool == "run_command" || act == "exec" {
        let cmd = command.unwrap_or("").to_ascii_lowercase();
        let dangerous_tokens = [
            "git push",
            "rm -rf",
            "del /s",
            "remove-item",
            "sudo ",
            "chmod ",
            "chown ",
            "mkfs",
            "dd if=",
            "diskpart",
            "format ",
            "shutdown",
            "reg add",
            "reg delete",
            "net user",
            "curl ",
            "wget ",
            "invoke-webrequest",
            "npm publish",
            "cargo publish",
        ];
        if dangerous_tokens.iter().any(|d| cmd.contains(d)) {
            return OperationRisk::Critical("Разрушительная, привилегированная или сетевая команда требует подтверждения".into());
        }
        return OperationRisk::Critical("Выполнение произвольной команды требует подтверждения".into());
    }

    if matches!(
        act.as_str(),
        "post" | "put" | "patch" | "delete" | "publish" | "pay" | "export" | "edit" | "write"
    ) {
        return OperationRisk::Critical(format!("Изменяющая операция ({act}) требует подтверждения"));
    }

    if matches!(
        tool.as_str(),
        "list_files" | "read_file" | "search_files" | "file_map" | "context_map" | "peek" | "timer_list" | "run_mini_app"
    ) {
        return OperationRisk::Safe;
    }

    // Unknown operations always require confirmation (fail-closed).
    OperationRisk::Critical(format!("Неизвестная операция ({tool_id}) требует подтверждения"))
}

pub fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS trust_devices (
            device_id TEXT PRIMARY KEY,
            key_id TEXT NOT NULL UNIQUE,
            host_id TEXT NOT NULL,
            device_name TEXT NOT NULL,
            p256_public_key_b64 TEXT NOT NULL,
            key_fingerprint TEXT NOT NULL,
            attestation_level TEXT NOT NULL,
            hardware_backed INTEGER NOT NULL DEFAULT 0,
            created_at_ms INTEGER NOT NULL,
            rotated_from_key_id TEXT,
            revoked_at_ms INTEGER
        );

        CREATE TABLE IF NOT EXISTS trust_state (
            singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
            protected_mode_enabled INTEGER NOT NULL DEFAULT 0,
            updated_at_ms INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS trust_enrollment_codes (
            code_id TEXT PRIMARY KEY,
            code_sha256 TEXT NOT NULL UNIQUE,
            issued_at_ms INTEGER NOT NULL,
            expires_at_ms INTEGER NOT NULL,
            consumed_at_ms INTEGER
        );

        CREATE TABLE IF NOT EXISTS trust_attestation_challenges (
            challenge_id TEXT PRIMARY KEY,
            challenge BLOB NOT NULL UNIQUE,
            issued_at_ms INTEGER NOT NULL,
            expires_at_ms INTEGER NOT NULL,
            consumed_at_ms INTEGER
        );

        CREATE TABLE IF NOT EXISTS trust_challenges (
            request_id TEXT PRIMARY KEY,
            nonce BLOB NOT NULL UNIQUE,
            host_id TEXT NOT NULL,
            project_id TEXT NOT NULL,
            op_type TEXT NOT NULL,
            payload_hash BLOB NOT NULL,
            frozen_payload_json TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending',
            receipt_json TEXT,
            issued_at_ms INTEGER NOT NULL,
            expires_at_ms INTEGER NOT NULL,
            consumed_at_ms INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_trust_challenges_status
            ON trust_challenges(status, expires_at_ms);

        -- Metadata only: secret values are NEVER stored in SQLite.
        CREATE TABLE IF NOT EXISTS trust_project_secrets (
            project_id TEXT NOT NULL,
            var_name TEXT NOT NULL,
            keyring_alias TEXT NOT NULL,
            created_at_ms INTEGER NOT NULL,
            updated_at_ms INTEGER NOT NULL,
            PRIMARY KEY (project_id, var_name)
        );
        "#,
    )?;
    Ok(())
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/trust/status", get(status_handler))
        .route(
            "/api/v1/trust/enrollment-code",
            post(create_enrollment_code_handler),
        )
        .route("/api/v1/trust/disable", post(disable_protected_mode_handler))
        .route(
            "/api/v1/trust/attestation-challenge",
            post(create_attestation_challenge_handler),
        )
        .route(
            "/api/v1/trust/devices",
            get(list_devices_handler).post(register_device_handler),
        )
        .route("/api/v1/trust/devices/{id}", delete(revoke_device_handler))
        .route(
            "/api/v1/trust/devices/{id}/rotate",
            post(rotate_device_handler),
        )
        .route(
            "/api/v1/trust/challenges",
            get(list_pending_challenges_handler).post(create_challenge_handler),
        )
        .route("/api/v1/trust/hitl-approve", post(hitl_approve_handler))
        .route("/api/v1/trust/secret-store", post(secret_store_handler))
        .route("/api/v1/trust/dotenv", post(dotenv_export_handler))
        .route("/api/v1/trust/sanitize", post(sanitize_handler))
        .route("/api/v1/trust/proxy", post(secret_proxy_handler))
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn allowed_attestation_roots() -> Vec<String> {
    let mut roots: Vec<String> = GOOGLE_ATTESTATION_ROOT_SPKI_SHA256
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    // Explicit test-only root anchor allowed ONLY when running with in-memory test vault.
    if std::env::var("VETRO_SECRET_BACKEND").is_ok_and(|v| v == "memory") {
        if let Ok(extra) = std::env::var("VETRO_TRUST_TEST_ROOT_SHA256") {
            let clean = extra.trim().to_ascii_lowercase();
            if clean.len() == 64 && clean.bytes().all(|b| b.is_ascii_hexdigit()) {
                roots.push(clean);
            }
        }
    }
    roots
}

pub fn host_x25519_keypair(secrets: &SecretStore) -> Result<(Zeroizing<[u8; 32]>, [u8; 32])> {
    if let Some(hex_sk) = secrets.get("trust_host_x25519") {
        let bytes = hex::decode(hex_sk.trim())
            .map_err(|_| anyhow!("Повреждён ключ X25519 хоста в системном хранилище"))?;
        ensure!(bytes.len() == 32, "Некорректная длина ключа X25519 хоста");
        let mut sk = Zeroizing::new([0u8; 32]);
        sk.copy_from_slice(&bytes);
        let pk = hpke::x25519_public(&sk);
        return Ok((sk, pk));
    }
    let (sk, pk) = hpke::generate_key_pair();
    let hex_sk = Zeroizing::new(hex::encode(&*sk));
    secrets.set("trust_host_x25519", &hex_sk)?;
    Ok((sk, pk))
}

pub fn pubkey_fingerprint(bytes: &[u8]) -> String {
    let h = hex::encode(Sha256::digest(bytes));
    h[..24].to_owned()
}

pub fn allowed_apk_sig_digests() -> Vec<String> {
    std::env::var("VETRO_TRUST_ANDROID_APK_SHA256")
        .ok()
        .map(|raw| {
            raw.split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .collect()
        })
        .unwrap_or_default()
}

/// Google's list of revoked attestation keys. Without a recent copy a phone cannot be trusted.
async fn load_revoked_serials(http: &reqwest::Client) -> anyhow::Result<HashSet<String>> {
    let now = now_ms();
    let cache = GOOGLE_REVOCATION_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((ts, ref set)) = *guard {
            if now.saturating_sub(ts) < REVOCATION_CACHE_TTL_MS {
                return Ok(set.clone());
            }
        }
    }
    // Unit tests run offline.
    if cfg!(test) {
        return Ok(HashSet::new());
    }
    if let Ok(resp) = http
        .get(GOOGLE_ATTESTATION_STATUS_URL)
        .timeout(std::time::Duration::from_secs(6))
        .send()
        .await
    {
        if let Ok(body) = resp.text().await {
            if let Ok(parsed) = parse_google_revocation_status_json(&body) {
                if let Ok(mut guard) = cache.lock() {
                    *guard = Some((now, parsed.clone()));
                }
                return Ok(parsed);
            }
        }
    }
    if let Ok(guard) = cache.lock() {
        if let Some((ts, ref set)) = *guard {
            if now.saturating_sub(ts) < 7 * 24 * 60 * 60 * 1000 {
                return Ok(set.clone());
            }
        }
    }
    anyhow::bail!("Не удалось получить список отозванных ключей Google. Проверьте интернет и повторите")
}

pub fn active_device_count(db: &Database) -> usize {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM trust_devices WHERE revoked_at_ms IS NULL AND hardware_backed=1",
            [],
            |r| r.get::<_, i64>(0),
        )? as usize)
    })
    .unwrap_or(0)
}

fn is_protected_flag_set(conn: &Connection) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT protected_mode_enabled FROM trust_state WHERE singleton=1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .is_some_and(|v| v != 0))
}

/// Fail-closed protected mode check: returns true if protected mode was enabled (even if all
/// devices were revoked and host is in recovery state) OR an active hardware device exists.
pub fn is_protected_mode_active(db: &Database) -> bool {
    db.with_conn(|conn| {
        if is_protected_flag_set(conn)? {
            return Ok(true);
        }
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM trust_devices WHERE revoked_at_ms IS NULL AND hardware_backed=1)",
            [],
            |r| r.get::<_, bool>(0),
        )?)
    })
    // A database that cannot answer must not open the gate.
    .unwrap_or(true)
}

/// The registered, still trusted device that signed an incoming transfer. The key comes from this
/// host's own records, never from the request.
pub fn transfer_signer(db: &Database, signed_envelope_b64: Option<&str>, host_id: &str, now: i64) -> anyhow::Result<Vec<u8>> {
    use anyhow::{ensure, Context};
    let signed = signed_envelope_b64
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .context("Отсутствует подпись манифеста переноса")?;
    let raw = base64::engine::general_purpose::STANDARD.decode(signed)?;
    let env = protocol::TrustEnvelope::decode_signed_strict(&raw)?;
    ensure!(env.host_id == host_id, "Подпись выдана для другого хоста");
    ensure!(now <= env.expires_at && now + 5_000 >= env.issued_at, "Срок подписи переноса истёк или ещё не наступил");
    let key: Option<String> = db.with_conn(|conn| {
        Ok(conn
            .query_row(
                "SELECT p256_public_key_b64 FROM trust_devices
                 WHERE device_id=?1 AND key_id=?2 AND host_id=?3 AND revoked_at_ms IS NULL AND hardware_backed=1",
                rusqlite::params![env.device_id, env.key_id, host_id],
                |r| r.get(0),
            )
            .optional()?)
    })?;
    let key = key.context("Подпись сделана незарегистрированным или отозванным устройством")?;
    Ok(base64::engine::general_purpose::STANDARD.decode(key)?)
}

pub fn is_recovery_required(db: &Database) -> bool {
    is_protected_mode_active(db) && active_device_count(db) == 0
}

/// Generates a single-use, high-entropy enrollment secret on the local host (valid 5 minutes).
/// Only its SHA-256 digest is stored in SQLite.
pub fn issue_enrollment_code(db: &Database, now: i64) -> Result<EnrollmentCode> {
    let code_id = Uuid::new_v4().to_string();
    let mut raw = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut raw);
    let hex_upper = hex::encode_upper(raw);
    let code = format!(
        "VT-{}-{}-{}-{}",
        &hex_upper[0..8],
        &hex_upper[8..16],
        &hex_upper[16..24],
        &hex_upper[24..32]
    );
    let code_sha256 = hex::encode(Sha256::digest(code.as_bytes()));
    let expires_at_ms = now.saturating_add(ENROLLMENT_CODE_TTL_MS);
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO trust_enrollment_codes(code_id, code_sha256, issued_at_ms, expires_at_ms)
             VALUES (?1,?2,?3,?4)",
            params![code_id, code_sha256, now, expires_at_ms],
        )?;
        Ok(EnrollmentCode {
            code_id,
            code,
            issued_at_ms: now,
            expires_at_ms,
        })
    })
}

fn consume_enrollment_code(conn: &Connection, raw_code: &str, now: i64) -> Result<()> {
    let trimmed = raw_code.trim();
    ensure!(!trimmed.is_empty(), "Требуется одноразовый код привязки, созданный на самом хосте");
    let code_sha256 = hex::encode(Sha256::digest(trimmed.as_bytes()));
    let row: Option<(String, i64, Option<i64>)> = conn
        .query_row(
            "SELECT code_id, expires_at_ms, consumed_at_ms
             FROM trust_enrollment_codes WHERE code_sha256=?1",
            [&code_sha256],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((code_id, exp, consumed)) = row else {
        bail!("Неверный одноразовый код привязки");
    };
    ensure!(consumed.is_none(), "Одноразовый код привязки уже использован");
    ensure!(now <= exp, "Срок действия кода привязки истёк — создайте новый на хосте");
    let changed = conn.execute(
        "UPDATE trust_enrollment_codes SET consumed_at_ms=?2 WHERE code_id=?1 AND consumed_at_ms IS NULL",
        params![code_id, now],
    )?;
    ensure!(changed == 1, "Одноразовый код привязки уже использован");
    Ok(())
}

/// Explicitly disables protected mode on the local host (revoking all remaining devices,
/// pending challenges, and unused enrollment codes).
pub fn disable_protected_mode(db: &Database, now: i64) -> Result<()> {
    db.with_conn_mut(|conn| {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE trust_devices SET revoked_at_ms=?1 WHERE revoked_at_ms IS NULL",
            [now],
        )?;
        tx.execute(
            "UPDATE trust_challenges SET status='revoked' WHERE status='pending'",
            [],
        )?;
        tx.execute(
            "UPDATE trust_enrollment_codes SET consumed_at_ms=?1 WHERE consumed_at_ms IS NULL",
            [now],
        )?;
        tx.execute(
            "INSERT INTO trust_state(singleton, protected_mode_enabled, updated_at_ms)
             VALUES (1, 0, ?1)
             ON CONFLICT(singleton) DO UPDATE SET protected_mode_enabled=0, updated_at_ms=?1",
            [now],
        )?;
        tx.commit()?;
        Ok(())
    })
}

pub fn issue_attestation_challenge(db: &Database, now: i64) -> Result<AttestationChallenge> {
    let challenge_id = Uuid::new_v4().to_string();
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    let expires_at_ms = now.saturating_add(ATTESTATION_CHALLENGE_TTL_MS);
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO trust_attestation_challenges(challenge_id, challenge, issued_at_ms, expires_at_ms)
             VALUES (?1,?2,?3,?4)",
            params![challenge_id, bytes.as_slice(), now, expires_at_ms],
        )?;
        Ok(AttestationChallenge {
            challenge_id,
            challenge_b64: base64::engine::general_purpose::STANDARD.encode(bytes),
            issued_at_ms: now,
            expires_at_ms,
        })
    })
}

fn consume_attestation_challenge(conn: &Connection, challenge_id: &str, now: i64) -> Result<Vec<u8>> {
    let row: Option<(Vec<u8>, i64, Option<i64>)> = conn
        .query_row(
            "SELECT challenge, expires_at_ms, consumed_at_ms
             FROM trust_attestation_challenges WHERE challenge_id=?1",
            [challenge_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((challenge, exp, consumed)) = row else {
        bail!("Attestation challenge не найден");
    };
    ensure!(consumed.is_none(), "Attestation challenge уже использован");
    ensure!(now <= exp, "Срок действия attestation challenge истёк");
    let changed = conn.execute(
        "UPDATE trust_attestation_challenges SET consumed_at_ms=?2 WHERE challenge_id=?1 AND consumed_at_ms IS NULL",
        params![challenge_id, now],
    )?;
    ensure!(changed == 1, "Attestation challenge уже использован");
    Ok(challenge)
}

fn decode_chain_b64(chain_b64: &[String]) -> Result<Vec<Vec<u8>>> {
    ensure!(!chain_b64.is_empty(), "Отсутствует цепочка аттестации Android Keystore");
    chain_b64
        .iter()
        .map(|s| {
            base64::engine::general_purpose::STANDARD
                .decode(s.trim())
                .map_err(|_| anyhow!("Некорректный base64 сертификата в цепочке аттестации"))
        })
        .collect()
}

pub fn device_register_payload(device_id: &str, key_id: &str, pk_bytes: &[u8]) -> HitlOperationPayload {
    HitlOperationPayload {
        policy_version: 1,
        tool_id: "trust_device".into(),
        action: "register_device".into(),
        argv: vec![],
        cwd: "".into(),
        target_path: "".into(),
        destination: device_id.to_owned(),
        params_canonical: format!("device_id={device_id};key_id={key_id}"),
        content_sha256: hex::encode(Sha256::digest(pk_bytes)),
        file_snapshot_sha256: "".into(),
        amount_display: "".into(),
        secret_names: vec![],
    }
}

pub fn device_rotate_payload(device_id: &str, new_key_id: &str, new_pk_bytes: &[u8]) -> HitlOperationPayload {
    HitlOperationPayload {
        policy_version: 1,
        tool_id: "trust_device".into(),
        action: "rotate_key".into(),
        argv: vec![],
        cwd: "".into(),
        target_path: "".into(),
        destination: device_id.to_owned(),
        params_canonical: format!("device_id={device_id};new_key_id={new_key_id}"),
        content_sha256: hex::encode(Sha256::digest(new_pk_bytes)),
        file_snapshot_sha256: "".into(),
        amount_display: "".into(),
        secret_names: vec![],
    }
}

pub fn device_revoke_payload(device_id: &str) -> HitlOperationPayload {
    HitlOperationPayload {
        policy_version: 1,
        tool_id: "trust_device".into(),
        action: "revoke_device".into(),
        argv: vec![],
        cwd: "".into(),
        target_path: "".into(),
        destination: device_id.to_owned(),
        params_canonical: format!("device_id={device_id}"),
        content_sha256: "".into(),
        file_snapshot_sha256: "".into(),
        amount_display: "".into(),
        secret_names: vec![],
    }
}

pub fn register_device_with_roots(
    db: &Database,
    host_id: &str,
    input: &RegisterDeviceInput,
    allowed_roots: &[&str],
    now: i64,
) -> Result<TrustDevice> {
    let empty_revoked = HashSet::new();
    let apk_sigs_owned = allowed_apk_sig_digests();
    let apk_sigs: Vec<&str> = apk_sigs_owned.iter().map(String::as_str).collect();
    let policy = AttestationPolicy {
        allowed_root_spki_hashes: allowed_roots,
        allowed_packages: DEFAULT_ALLOWED_ANDROID_PACKAGES,
        allowed_apk_sig_sha256: &apk_sigs,
        revoked_serials: &empty_revoked,
        now_ms: now,
    };
    register_device_with_policy(db, host_id, input, &policy)
}

pub fn register_device_with_policy(
    db: &Database,
    host_id: &str,
    input: &RegisterDeviceInput,
    policy: &AttestationPolicy<'_>,
) -> Result<TrustDevice> {
    let now = policy.now_ms;
    let device_id = input.device_id.trim();
    let key_id = input.key_id.trim();
    let device_name = input.device_name.trim();
    ensure!(
        !device_id.is_empty() && !key_id.is_empty() && !device_name.is_empty(),
        "Укажите device_id, key_id и device_name"
    );
    let pk_bytes = base64::engine::general_purpose::STANDARD
        .decode(input.p256_public_key_b64.trim())
        .map_err(|_| anyhow!("Некорректный base64 публичного ключа P-256"))?;
    protocol::extract_p256_uncompressed_point(&pk_bytes)?;
    let chain_der = decode_chain_b64(&input.attestation_chain_b64)?;

    let has_active_device = active_device_count(db) > 0;
    // If an active trusted device already exists, adding another device MUST be approved
    // by a valid single-use P-256 permit signed by an already-active device!
    if has_active_device {
        let env_b64 = input
            .approval_envelope_b64
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                anyhow!("Добавление нового устройства при активном защищённом режиме требует подписанного допуска от уже привязанного устройства")
            })?;
        let raw_env = base64::engine::general_purpose::STANDARD
            .decode(env_b64.trim())
            .map_err(|_| anyhow!("Некорректный base64 подписанного допуска"))?;
        let expected_hash = device_register_payload(device_id, key_id, &pk_bytes).payload_hash()?;
        match verify_and_consume_permit(
            db,
            host_id,
            OP_HITL_APPROVE,
            &raw_env,
            Some(expected_hash),
            now,
        )? {
            PermitVerification::Consumed { .. } => {}
            PermitVerification::ReplayReceipt(_) => {
                bail!("Одноразовый допуск на добавление устройства уже использован");
            }
        }
    }

    let fp = pubkey_fingerprint(&pk_bytes);

    db.with_conn_mut(|conn| {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Never allow resurrecting a revoked device or overwriting an existing device_id!
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM trust_devices WHERE device_id=?1)",
            [device_id],
            |r| r.get(0),
        )?;
        ensure!(
            !exists,
            "Устройство с этим device_id уже зарегистрировано или отозвано (перерегистрация запрещена)"
        );

        // When no active device exists (initial bind OR recovery after revoking lost phone),
        // strictly require a host-local single-use enrollment code!
        let active_now: i64 = tx.query_row(
            "SELECT COUNT(*) FROM trust_devices WHERE revoked_at_ms IS NULL AND hardware_backed=1",
            [],
            |r| r.get(0),
        )?;
        if active_now == 0 {
            let code = input.enrollment_code.as_deref().unwrap_or("");
            consume_enrollment_code(&tx, code, now)?;
        } else {
            ensure!(
                has_active_device,
                "Состояние устройств изменилось во время регистрации — повторите с подписью активного устройства"
            );
        }

        let challenge = consume_attestation_challenge(&tx, input.attestation_challenge_id.trim(), now)?;
        let verified = verify_android_attestation_chain_with_policy(&chain_der, &challenge, &pk_bytes, policy)?;

        let dev = TrustDevice {
            device_id: device_id.to_owned(),
            key_id: key_id.to_owned(),
            host_id: host_id.to_owned(),
            device_name: device_name.to_owned(),
            p256_public_key_b64: input.p256_public_key_b64.trim().to_owned(),
            key_fingerprint: fp,
            attestation_level: verified.attestation_level,
            hardware_backed: verified.hardware_backed,
            created_at_ms: now,
            rotated_from_key_id: None,
            revoked_at_ms: None,
        };

        tx.execute(
            "INSERT INTO trust_devices(device_id, key_id, host_id, device_name, p256_public_key_b64, key_fingerprint, attestation_level, hardware_backed, created_at_ms, rotated_from_key_id, revoked_at_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,NULL,NULL)",
            params![
                dev.device_id,
                dev.key_id,
                dev.host_id,
                dev.device_name,
                dev.p256_public_key_b64,
                dev.key_fingerprint,
                dev.attestation_level,
                if dev.hardware_backed { 1 } else { 0 },
                dev.created_at_ms
            ],
        )?;
        // Persist protected_mode_enabled=1 so revoking the last device fails CLOSED into recovery state!
        tx.execute(
            "INSERT INTO trust_state(singleton, protected_mode_enabled, updated_at_ms)
             VALUES (1, 1, ?1)
             ON CONFLICT(singleton) DO UPDATE SET protected_mode_enabled=1, updated_at_ms=?1",
            [now],
        )?;
        tx.commit()?;
        Ok(dev)
    })
}

pub fn list_devices(db: &Database) -> Result<Vec<TrustDevice>> {
    db.with_conn(list_devices_conn)
}

/// Immediately revokes a paired signing device and invalidates all pending approval challenges.
/// NOTE: Does NOT turn off `trust_state.protected_mode_enabled` — revoking the last active device
/// puts the host into fail-closed recovery mode (`recovery_required = true`) until a new device
/// is enrolled with a host-local enrollment code or protected mode is explicitly disabled on the host.
pub fn revoke_device(db: &Database, device_id: &str, now: i64) -> Result<bool> {
    db.with_conn_mut(|conn| {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE trust_devices SET revoked_at_ms=?2 WHERE device_id=?1 AND revoked_at_ms IS NULL",
            params![device_id, now],
        )?;
        if changed == 1 {
            tx.execute(
                "UPDATE trust_challenges SET status='revoked' WHERE status='pending'",
                [],
            )?;
            // Ensure protected_mode_enabled remains locked=1 even if this was the sole active device.
            tx.execute(
                "INSERT INTO trust_state(singleton, protected_mode_enabled, updated_at_ms)
                 VALUES (1, 1, ?1)
                 ON CONFLICT(singleton) DO UPDATE SET protected_mode_enabled=1, updated_at_ms=?1",
                [now],
            )?;
        }
        tx.commit()?;
        Ok(changed == 1)
    })
}

/// Rotates a device's P-256 key ONLY after verifying:
/// 1. A valid single-use P-256 permit signed by the device's CURRENT active key over the new key's hash.
/// 2. A valid Android Key Attestation chain for the NEW hardware key bound to a fresh challenge.
pub fn rotate_device_key_with_roots(
    db: &Database,
    host_id: &str,
    device_id: &str,
    input: &RotateDeviceKeyInput,
    allowed_roots: &[&str],
    now: i64,
) -> Result<TrustDevice> {
    let empty_revoked = HashSet::new();
    let apk_sigs_owned = allowed_apk_sig_digests();
    let apk_sigs: Vec<&str> = apk_sigs_owned.iter().map(String::as_str).collect();
    let policy = AttestationPolicy {
        allowed_root_spki_hashes: allowed_roots,
        allowed_packages: DEFAULT_ALLOWED_ANDROID_PACKAGES,
        allowed_apk_sig_sha256: &apk_sigs,
        revoked_serials: &empty_revoked,
        now_ms: now,
    };
    rotate_device_key_with_policy(db, host_id, device_id, input, &policy)
}

pub fn rotate_device_key_with_policy(
    db: &Database,
    host_id: &str,
    device_id: &str,
    input: &RotateDeviceKeyInput,
    policy: &AttestationPolicy<'_>,
) -> Result<TrustDevice> {
    let now = policy.now_ms;
    let new_key_id = input.new_key_id.trim();
    ensure!(!new_key_id.is_empty(), "Укажите new_key_id");
    let pk_bytes = base64::engine::general_purpose::STANDARD
        .decode(input.p256_public_key_b64.trim())
        .map_err(|_| anyhow!("Некорректный base64 нового ключа"))?;
    protocol::extract_p256_uncompressed_point(&pk_bytes)?;
    let chain_der = decode_chain_b64(&input.attestation_chain_b64)?;

    let raw_env = base64::engine::general_purpose::STANDARD
        .decode(input.signed_envelope_b64.trim())
        .map_err(|_| anyhow!("Некорректный base64 подписи старого ключа"))?;
    let expected_hash = device_rotate_payload(device_id, new_key_id, &pk_bytes).payload_hash()?;

    // Verify and atomically consume the permit signed by the OLD key of THIS device!
    let old_key_id = match verify_and_consume_permit(
        db,
        host_id,
        OP_HITL_APPROVE,
        &raw_env,
        Some(expected_hash),
        now,
    )? {
        PermitVerification::Consumed { envelope } => {
            ensure!(
                envelope.device_id == device_id,
                "Ротация должна быть подписана старым ключом того же устройства"
            );
            envelope.key_id
        }
        PermitVerification::ReplayReceipt(_) => {
            bail!("Одноразовый допуск ротации уже использован");
        }
    };

    ensure!(old_key_id != new_key_id, "Новый key_id должен отличаться от старого");
    let fp = pubkey_fingerprint(&pk_bytes);

    db.with_conn_mut(|conn| {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let challenge = consume_attestation_challenge(&tx, input.attestation_challenge_id.trim(), now)?;
        let verified = verify_android_attestation_chain_with_policy(&chain_der, &challenge, &pk_bytes, policy)?;

        let changed = tx.execute(
            "UPDATE trust_devices
             SET key_id=?2, p256_public_key_b64=?3, key_fingerprint=?4, attestation_level=?5, hardware_backed=1, rotated_from_key_id=?6, created_at_ms=?7
             WHERE device_id=?1 AND key_id=?6 AND revoked_at_ms IS NULL",
            params![
                device_id,
                new_key_id,
                input.p256_public_key_b64.trim(),
                fp,
                verified.attestation_level,
                old_key_id,
                now
            ],
        )?;
        ensure!(changed == 1, "Устройство не найдено, отозвано или ключ уже изменён");
        tx.execute(
            "UPDATE trust_challenges SET status='revoked' WHERE status='pending'",
            [],
        )?;
        tx.commit()?;
        let devices = list_devices_conn(conn)?;
        devices
            .into_iter()
            .find(|d| d.device_id == device_id)
            .ok_or_else(|| anyhow!("Устройство не найдено после ротации"))
    })
}

fn list_devices_conn(conn: &Connection) -> Result<Vec<TrustDevice>> {
    let mut stmt = conn.prepare(
        "SELECT device_id, key_id, host_id, device_name, p256_public_key_b64, key_fingerprint, attestation_level, hardware_backed, created_at_ms, rotated_from_key_id, revoked_at_ms
         FROM trust_devices ORDER BY created_at_ms DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(TrustDevice {
            device_id: r.get(0)?,
            key_id: r.get(1)?,
            host_id: r.get(2)?,
            device_name: r.get(3)?,
            p256_public_key_b64: r.get(4)?,
            key_fingerprint: r.get(5)?,
            attestation_level: r.get(6)?,
            hardware_backed: r.get::<_, i64>(7)? != 0,
            created_at_ms: r.get(8)?,
            rotated_from_key_id: r.get(9)?,
            revoked_at_ms: r.get(10)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn issue_challenge(
    db: &Database,
    host_id: &str,
    project_id: &str,
    op_type: &str,
    payload_hash: [u8; 32],
    frozen_payload_json: String,
    ttl_ms: i64,
    now: i64,
) -> Result<TrustChallenge> {
    ensure!(
        op_type == OP_HITL_APPROVE || op_type == OP_SECRET_STORE,
        "Неизвестный тип операции: {op_type}"
    );
    ensure!(
        (5_000..=MAX_TTL_MS).contains(&ttl_ms),
        "TTL должен быть от 5 до 300 секунд"
    );
    let request_id = Uuid::new_v4().to_string();
    let mut nonce = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut nonce);
    let expires_at_ms = now.saturating_add(ttl_ms);

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO trust_challenges(request_id, nonce, host_id, project_id, op_type, payload_hash, frozen_payload_json, status, issued_at_ms, expires_at_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,'pending',?8,?9)",
            params![
                request_id,
                nonce.as_slice(),
                host_id,
                project_id,
                op_type,
                payload_hash.as_slice(),
                frozen_payload_json,
                now,
                expires_at_ms
            ],
        )?;
        Ok(TrustChallenge {
            request_id,
            nonce_b64: base64::engine::general_purpose::STANDARD.encode(nonce),
            host_id: host_id.to_owned(),
            project_id: project_id.to_owned(),
            op_type: op_type.to_owned(),
            payload_hash_hex: hex::encode(payload_hash),
            frozen_payload_json,
            status: "pending".into(),
            issued_at_ms: now,
            expires_at_ms,
        })
    })
}

/// Shared HITL enforcement helper used by `apply`, `delete_file`, `run_command`, `mcp_call`,
/// timers, and direct API executors whenever protected mode is active.
pub fn prepare_protected_challenge(
    st: &AppState,
    project_id: &str,
    op: &HitlOperationPayload,
    risk_reason: &str,
) -> Result<Option<Value>> {
    if !is_protected_mode_active(&st.db) {
        return Ok(None);
    }
    let hash = op.payload_hash()?;
    let frozen = serde_json::to_string(op)?;
    let ch = issue_challenge(
        &st.db,
        st.pairing.host_id(),
        project_id,
        OP_HITL_APPROVE,
        hash,
        frozen,
        DEFAULT_TTL_MS,
        now_ms(),
    )?;
    Ok(Some(json!({
        "request_id": ch.request_id,
        "nonce_b64": ch.nonce_b64,
        "host_id": ch.host_id,
        "project_id": ch.project_id,
        "op_type": ch.op_type,
        "payload_hash_hex": ch.payload_hash_hex,
        "issued_at_ms": ch.issued_at_ms,
        "expires_at_ms": ch.expires_at_ms,
        "risk_reason": risk_reason,
        "hitl_payload": op,
    })))
}

/// Verifies and atomically consumes the phone-signed permit attached to a card answer before
/// executing a critical operation. In protected mode, a plain `"decision": "approve"` without a
/// valid P-256 signature over the exact recomputed `HitlOperationPayload` is ALWAYS rejected.
pub fn enforce_protected_answer(
    st: &AppState,
    project_id: &str,
    op: &HitlOperationPayload,
    answer: &Value,
) -> Result<()> {
    if !is_protected_mode_active(&st.db) {
        return Ok(());
    }
    let env_b64 = answer["signed_envelope_b64"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            anyhow!("Защищённый режим активен: требуется биометрическая подпись привязанного телефона")
        })?;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(env_b64)
        .map_err(|_| anyhow!("Некорректный base64 подписанного допуска"))?;
    let expected_hash = op.payload_hash()?;
    match verify_and_consume_permit(
        &st.db,
        st.pairing.host_id(),
        OP_HITL_APPROVE,
        &raw,
        Some(expected_hash),
        now_ms(),
    )? {
        PermitVerification::Consumed { envelope } => {
            ensure!(
                envelope.project_id == project_id,
                "Подмена проекта в криптографическом допуске"
            );
            Ok(())
        }
        PermitVerification::ReplayReceipt(_) => {
            bail!("Одноразовый допуск уже был использован ранее")
        }
    }
}

#[derive(Debug, Clone)]
pub enum PermitVerification {
    Consumed { envelope: TrustEnvelope },
    ReplayReceipt(PermitReceipt),
}

pub fn verify_and_consume_permit(
    db: &Database,
    expected_host_id: &str,
    expected_op_type: &str,
    signed_cbor: &[u8],
    recomputed_payload_hash: Option<[u8; 32]>,
    now: i64,
) -> Result<PermitVerification> {
    let env = TrustEnvelope::decode_signed_strict(signed_cbor)?;
    ensure!(env.version == PROTOCOL_VERSION, "Неподдерживаемая версия конверта");
    ensure!(env.domain == PROTOCOL_DOMAIN, "Неверный домен конверта");
    ensure!(env.host_id == expected_host_id, "Конверт адресован другому хосту");
    ensure!(env.op_type == expected_op_type, "Подмена типа операции");
    if let Some(expected_hash) = recomputed_payload_hash {
        ensure!(
            env.payload_hash == expected_hash,
            "Подмена параметров операции (не совпал payload_hash)"
        );
    }

    db.with_conn_mut(|conn| {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let device: Option<(String, bool, Option<i64>, String)> = tx
            .query_row(
                "SELECT p256_public_key_b64, hardware_backed, revoked_at_ms, host_id
                 FROM trust_devices WHERE device_id=?1 AND key_id=?2",
                params![env.device_id, env.key_id],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((pk_b64, hw_backed, revoked_at, dev_host)) = device else {
            bail!("Устройство или ключ не зарегистрированы");
        };
        ensure!(revoked_at.is_none(), "Устройство отозвано");
        ensure!(hw_backed, "Требуется аппаратный ключ устройства");
        ensure!(dev_host == expected_host_id, "Устройство привязано к другому хосту");

        let pk_bytes = base64::engine::general_purpose::STANDARD.decode(&pk_b64)?;
        env.verify_p256(&pk_bytes)?;

        let row: Option<(String, String, Vec<u8>, String, Option<String>, i64)> = tx
            .query_row(
                "SELECT project_id, op_type, payload_hash, status, receipt_json, expires_at_ms
                 FROM trust_challenges WHERE request_id=?1 AND nonce=?2 AND host_id=?3",
                params![env.request_id, env.nonce.as_slice(), expected_host_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()?;
        let Some((proj, op, stored_hash, status, receipt_json, challenge_exp)) = row
        else {
            bail!("Запрос или одноразовый nonce не найден");
        };
        ensure!(proj == env.project_id, "Подмена проекта в подтверждении");
        ensure!(op == env.op_type, "Подмена типа операции в подтверждении");
        let unbound_secret_store =
            op == OP_SECRET_STORE && stored_hash.as_slice() == [0u8; 32].as_slice();
        if !unbound_secret_store {
            ensure!(
                stored_hash.as_slice() == env.payload_hash.as_slice(),
                "Хэш операции изменился — разрешение аннулировано"
            );
        }

        if status == "consumed" {
            let receipt: PermitReceipt = receipt_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(PermitReceipt {
                    request_id: env.request_id.clone(),
                    op_type: env.op_type.clone(),
                    project_id: env.project_id.clone(),
                    device_id: env.device_id.clone(),
                    key_id: env.key_id.clone(),
                    status: "consumed".into(),
                    detail: "Повторная доставка подтверждённой операции".into(),
                    consumed_at_ms: now,
                });
            tx.commit()?;
            return Ok(PermitVerification::ReplayReceipt(receipt));
        }
        ensure!(status == "pending", "Запрос уже отклонён, отозван или истёк ({status})");

        let effective_exp = challenge_exp.min(env.expires_at);
        if now > effective_exp {
            tx.execute(
                "UPDATE trust_challenges SET status='expired' WHERE request_id=?1 AND status='pending'",
                [&env.request_id],
            )?;
            tx.commit()?;
            bail!("Срок действия подтверждения (TTL) истёк");
        }
        ensure!(now + 5_000 >= env.issued_at, "Время выпуска конверта в будущем");

        let initial_receipt = PermitReceipt {
            request_id: env.request_id.clone(),
            op_type: env.op_type.clone(),
            project_id: env.project_id.clone(),
            device_id: env.device_id.clone(),
            key_id: env.key_id.clone(),
            status: "consumed".into(),
            detail: "Разрешение подтверждено".into(),
            consumed_at_ms: now,
        };
        let changed = tx.execute(
            "UPDATE trust_challenges
             SET status='consumed', consumed_at_ms=?2, receipt_json=?3, payload_hash=?5
             WHERE request_id=?1 AND nonce=?4 AND status='pending'",
            params![
                env.request_id,
                now,
                serde_json::to_string(&initial_receipt)?,
                env.nonce.as_slice(),
                env.payload_hash.as_slice()
            ],
        )?;
        ensure!(changed == 1, "Конкурентное повторное потребление разрешения");
        tx.commit()?;
        Ok(PermitVerification::Consumed { envelope: env })
    })
}

pub fn save_receipt(db: &Database, receipt: &PermitReceipt) -> Result<()> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE trust_challenges SET receipt_json=?2 WHERE request_id=?1",
            params![receipt.request_id, serde_json::to_string(receipt)?],
        )?;
        Ok(())
    })
}

#[derive(Debug, Deserialize)]
struct SecretStorePlaintext {
    var_name: String,
    secret_value: String,
    project_id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SecretStoreSubmission {
    pub signed_envelope_b64: String,
    pub var_name: String,
    pub enc_b64: String,
    pub ciphertext_b64: String,
}

pub fn validate_var_name(name: &str) -> Result<String> {
    let n = name.trim();
    ensure!(
        !n.is_empty()
            && n.len() <= 64
            && (n.as_bytes()[0].is_ascii_uppercase() || n.as_bytes()[0] == b'_')
            && n.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'),
        "Имя секрета должно состоять из A-Z, 0-9 и _ (начинаясь с буквы или _)"
    );
    Ok(n.to_owned())
}

pub fn project_secret_alias(project_id: &str, var_name: &str) -> String {
    let mut h = Sha256::new();
    h.update(project_id.as_bytes());
    h.update(b":");
    h.update(var_name.as_bytes());
    format!("trust-secret-{}", &hex::encode(h.finalize())[..32])
}

pub fn execute_secret_store(
    db: &Database,
    secrets: &SecretStore,
    host_id: &str,
    sub: &SecretStoreSubmission,
    now: i64,
) -> Result<PermitReceipt> {
    let var_name = validate_var_name(&sub.var_name)?;
    let signed_cbor = base64::engine::general_purpose::STANDARD
        .decode(sub.signed_envelope_b64.trim())
        .map_err(|_| anyhow!("Некорректный base64 конверта"))?;
    let enc_vec = base64::engine::general_purpose::STANDARD
        .decode(sub.enc_b64.trim())
        .map_err(|_| anyhow!("Некорректный base64 HPKE enc"))?;
    ensure!(enc_vec.len() == 32, "HPKE enc должен быть 32 байта");
    let mut enc = [0u8; 32];
    enc.copy_from_slice(&enc_vec);
    let ciphertext = base64::engine::general_purpose::STANDARD
        .decode(sub.ciphertext_b64.trim())
        .map_err(|_| anyhow!("Некорректный base64 ciphertext"))?;
    ensure!(!ciphertext.is_empty() && ciphertext.len() <= 64 * 1024, "Некорректный размер шифротекста");

    let expected_hash = protocol::secret_store_payload_hash(
        &var_name,
        hpke::KEM_ID_X25519_SHA256,
        hpke::KDF_ID_HKDF_SHA256,
        hpke::AEAD_ID_AES_256_GCM,
        &enc,
        &ciphertext,
    )?;

    let env = match verify_and_consume_permit(
        db,
        host_id,
        OP_SECRET_STORE,
        &signed_cbor,
        Some(expected_hash),
        now,
    )? {
        PermitVerification::ReplayReceipt(r) => return Ok(r),
        PermitVerification::Consumed { envelope } => envelope,
    };

    let (sk_r, _) = host_x25519_keypair(secrets)?;
    let aad = protocol::secret_store_aad(
        &env.host_id,
        &env.device_id,
        &env.project_id,
        &env.request_id,
        env.expires_at,
    )?;
    let plaintext = hpke::open_base(&sk_r, &enc, HPKE_INFO_SECRET_STORE, &aad, &ciphertext)?;
    let parsed: SecretStorePlaintext = serde_json::from_slice(&plaintext)
        .map_err(|_| anyhow!("Некорректная структура расшифрованного секрета"))?;
    let secret_val = Zeroizing::new(parsed.secret_value);
    ensure!(parsed.var_name == var_name, "Несовпадение var_name внутри шифротекста");
    ensure!(parsed.project_id == env.project_id, "Несовпадение project_id внутри шифротекста");
    ensure!(!secret_val.trim().is_empty(), "Пустое значение секрета");

    let alias = project_secret_alias(&env.project_id, &var_name);
    secrets.save_trust_secret(&alias, &secret_val)?;

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO trust_project_secrets(project_id, var_name, keyring_alias, created_at_ms, updated_at_ms)
             VALUES (?1,?2,?3,?4,?4)
             ON CONFLICT(project_id, var_name) DO UPDATE SET keyring_alias=excluded.keyring_alias, updated_at_ms=excluded.updated_at_ms",
            params![env.project_id, var_name, alias, now],
        )?;
        Ok(())
    })?;

    let receipt = PermitReceipt {
        request_id: env.request_id,
        op_type: OP_SECRET_STORE.into(),
        project_id: env.project_id,
        device_id: env.device_id,
        key_id: env.key_id,
        status: "stored".into(),
        detail: format!("Секрет {var_name} сохранён в системном хранилище"),
        consumed_at_ms: now,
    };
    save_receipt(db, &receipt)?;
    Ok(receipt)
}

pub fn write_secret_to_dotenv(
    project_root: &Path,
    rel_dotenv: &str,
    var_name: &str,
    secret_value: &str,
) -> Result<PathBuf> {
    let var = validate_var_name(var_name)?;
    ensure!(
        !secret_value.contains(['\n', '\r', '\0']),
        "Секрет для .env не может содержать переводы строк"
    );
    let canon_root = project_root
        .canonicalize()
        .map_err(|_| anyhow!("Корневая папка проекта недоступна"))?;
    let rel = Path::new(rel_dotenv);
    ensure!(!rel.is_absolute(), "Путь .env должен быть относительным");
    for comp in rel.components() {
        ensure!(
            matches!(comp, std::path::Component::Normal(_)),
            "Недопустимый путь .env"
        );
    }

    let mut cur = canon_root.clone();
    for comp in rel.components() {
        cur.push(comp);
        if let Ok(meta) = std::fs::symlink_metadata(&cur) {
            ensure!(!meta.file_type().is_symlink(), "Симлинки на пути к .env запрещены");
        }
    }
    ensure!(cur.starts_with(&canon_root), "Выход за пределы проекта запрещён");

    let mut git_ignore = Command::new("git");
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut git_ignore, 0x08000000);
    let ignored = git_ignore
        .current_dir(&canon_root)
        .args(["check-ignore", "-q", rel_dotenv])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    ensure!(ignored, "Запись в {rel_dotenv} запрещена: файл не исключён в .gitignore");

    let mut git_tracked = Command::new("git");
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut git_tracked, 0x08000000);
    let tracked = git_tracked
        .current_dir(&canon_root)
        .args(["ls-files", "--error-unmatch", rel_dotenv])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(true);
    ensure!(!tracked, "Запись в {rel_dotenv} запрещена: файл уже отслеживается в индексе Git");

    let mut lines: Vec<String> = std::fs::read_to_string(&cur)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with(&format!("{var}=")))
        .map(str::to_owned)
        .collect();
    lines.push(format!("{var}={secret_value}"));
    let content = Zeroizing::new(format!("{}\n", lines.join("\n")));
    std::fs::write(&cur, content.as_bytes())?;
    Ok(cur)
}

// ---- HTTP API handlers ----

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

async fn status_handler(State(st): State<Arc<AppState>>) -> Response {
    let active_devices = active_device_count(&st.db);
    let protected_mode = is_protected_mode_active(&st.db);
    let recovery_required = is_recovery_required(&st.db);
    let x25519 = host_x25519_keypair(&st.secrets).ok().map(|(_, pk)| {
        (
            base64::engine::general_purpose::STANDARD.encode(pk),
            pubkey_fingerprint(&pk),
        )
    });
    Json(json!({
        "host_id": st.pairing.host_id(),
        "protected_mode": protected_mode,
        "recovery_required": recovery_required,
        "active_devices": active_devices,
        "host_x25519_public_b64": x25519.as_ref().map(|x| &x.0),
        "host_x25519_fingerprint": x25519.as_ref().map(|x| &x.1),
    }))
    .into_response()
}

async fn create_enrollment_code_handler(State(st): State<Arc<AppState>>) -> Response {
    match issue_enrollment_code(&st.db, now_ms()) {
        Ok(code) => Json(code).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct DisableProtectedModeBody {
    #[serde(default)]
    confirm_host_disable: bool,
}

async fn disable_protected_mode_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<DisableProtectedModeBody>,
) -> Response {
    if !body.confirm_host_disable {
        return err(
            StatusCode::BAD_REQUEST,
            "Подтвердите явное выключение защищённого режима на хосте (confirm_host_disable=true)",
        );
    }
    match disable_protected_mode(&st.db, now_ms()) {
        Ok(()) => Json(json!({ "protected_mode": false, "recovery_required": false })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn create_attestation_challenge_handler(State(st): State<Arc<AppState>>) -> Response {
    match issue_attestation_challenge(&st.db, now_ms()) {
        Ok(ch) => Json(ch).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn list_devices_handler(State(st): State<Arc<AppState>>) -> Response {
    match list_devices(&st.db) {
        Ok(list) => Json(list).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn register_device_handler(
    State(st): State<Arc<AppState>>,
    Json(input): Json<RegisterDeviceInput>,
) -> Response {
    let owned_roots = allowed_attestation_roots();
    let root_refs: Vec<&str> = owned_roots.iter().map(String::as_str).collect();
    let apk_sigs_owned = allowed_apk_sig_digests();
    let apk_sigs: Vec<&str> = apk_sigs_owned.iter().map(String::as_str).collect();
    let revoked = match load_revoked_serials(&st.http).await {
        Ok(list) => list,
        Err(e) => return err(StatusCode::SERVICE_UNAVAILABLE, e.to_string()),
    };
    let policy = AttestationPolicy {
        allowed_root_spki_hashes: &root_refs,
        allowed_packages: DEFAULT_ALLOWED_ANDROID_PACKAGES,
        allowed_apk_sig_sha256: &apk_sigs,
        revoked_serials: &revoked,
        now_ms: now_ms(),
    };
    match register_device_with_policy(&st.db, st.pairing.host_id(), &input, &policy) {
        Ok(dev) => Json(dev).into_response(),
        Err(e) => err(StatusCode::FORBIDDEN, e.to_string()),
    }
}

#[derive(Deserialize, Default)]
struct RevokeDeviceQuery {
    #[serde(default)]
    confirm_local_host: bool,
    #[serde(default)]
    signed_envelope_b64: Option<String>,
}

async fn revoke_device_handler(
    State(st): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<RevokeDeviceQuery>,
) -> Response {
    let now = now_ms();
    if let Some(env_b64) = q.signed_envelope_b64.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(env_b64) else {
            return err(StatusCode::BAD_REQUEST, "Некорректный base64 подписи отзыва");
        };
        let Ok(expected_hash) = device_revoke_payload(&id).payload_hash() else {
            return err(StatusCode::INTERNAL_SERVER_ERROR, "Ошибка хэширования запроса отзыва");
        };
        match verify_and_consume_permit(
            &st.db,
            st.pairing.host_id(),
            OP_HITL_APPROVE,
            &raw,
            Some(expected_hash),
            now,
        ) {
            Ok(PermitVerification::Consumed { .. }) => {}
            Ok(PermitVerification::ReplayReceipt(_)) => {
                return err(StatusCode::CONFLICT, "Одноразовый допуск отзыва уже использован");
            }
            Err(e) => return err(StatusCode::FORBIDDEN, e.to_string()),
        }
    } else {
        let local = crate::api::is_local_request(&addr, &headers);
        if !local {
            return err(
                StatusCode::FORBIDDEN,
                "Удалённый отзыв устройства требует подпись активного устройства (signed_envelope_b64). Отзыв потерянного телефона без подписи возможен только локально на хосте.",
            );
        }
        if !q.confirm_local_host {
            return err(
                StatusCode::FORBIDDEN,
                "Для локального отзыва устройства на хосте требуется явное подтверждение (confirm_local_host=true). После отзыва последнего телефона защищённый режим останется в режиме восстановления.",
            );
        }
    }
    match revoke_device(&st.db, &id, now) {
        Ok(true) => Json(json!({
            "revoked": true,
            "protected_mode": is_protected_mode_active(&st.db),
            "recovery_required": is_recovery_required(&st.db),
        }))
        .into_response(),
        Ok(false) => err(StatusCode::NOT_FOUND, "Устройство не найдено или уже отозвано"),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn rotate_device_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(input): Json<RotateDeviceKeyInput>,
) -> Response {
    let owned_roots = allowed_attestation_roots();
    let root_refs: Vec<&str> = owned_roots.iter().map(String::as_str).collect();
    let apk_sigs_owned = allowed_apk_sig_digests();
    let apk_sigs: Vec<&str> = apk_sigs_owned.iter().map(String::as_str).collect();
    let revoked = match load_revoked_serials(&st.http).await {
        Ok(list) => list,
        Err(e) => return err(StatusCode::SERVICE_UNAVAILABLE, e.to_string()),
    };
    let policy = AttestationPolicy {
        allowed_root_spki_hashes: &root_refs,
        allowed_packages: DEFAULT_ALLOWED_ANDROID_PACKAGES,
        allowed_apk_sig_sha256: &apk_sigs,
        revoked_serials: &revoked,
        now_ms: now_ms(),
    };
    match rotate_device_key_with_policy(&st.db, st.pairing.host_id(), &id, &input, &policy) {
        Ok(dev) => Json(dev).into_response(),
        Err(e) => err(StatusCode::FORBIDDEN, e.to_string()),
    }
}

#[derive(Deserialize)]
struct CreateChallengeBody {
    project_id: String,
    op_type: String,
    #[serde(default)]
    payload_hash_hex: Option<String>,
    #[serde(default)]
    hitl_payload: Option<HitlOperationPayload>,
    #[serde(default = "default_ttl")]
    ttl_ms: i64,
}

fn default_ttl() -> i64 {
    DEFAULT_TTL_MS
}

async fn create_challenge_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<CreateChallengeBody>,
) -> Response {
    let (hash, frozen_json) = if let Some(hitl) = body.hitl_payload {
        match hitl.payload_hash().and_then(|h| Ok((h, serde_json::to_string(&hitl)?))) {
            Ok(v) => v,
            Err(e) => return err(StatusCode::BAD_REQUEST, e.to_string()),
        }
    } else if let Some(hex_str) = body.payload_hash_hex {
        let Ok(bytes) = hex::decode(hex_str.trim()) else {
            return err(StatusCode::BAD_REQUEST, "Некорректный hex payload_hash");
        };
        if bytes.len() != 32 {
            return err(StatusCode::BAD_REQUEST, "payload_hash должен быть 32 байта");
        }
        let mut h = [0u8; 32];
        h.copy_from_slice(&bytes);
        (h, "{}".into())
    } else if body.op_type == OP_SECRET_STORE {
        ([0u8; 32], "{}".into())
    } else {
        return err(StatusCode::BAD_REQUEST, "Укажите hitl_payload или payload_hash_hex");
    };

    match issue_challenge(
        &st.db,
        st.pairing.host_id(),
        &body.project_id,
        &body.op_type,
        hash,
        frozen_json,
        body.ttl_ms,
        now_ms(),
    ) {
        Ok(ch) => Json(ch).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn list_pending_challenges_handler(State(st): State<Arc<AppState>>) -> Response {
    let now = now_ms();
    let res = st.db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT request_id, nonce, host_id, project_id, op_type, payload_hash, frozen_payload_json, status, issued_at_ms, expires_at_ms
             FROM trust_challenges WHERE status='pending' AND expires_at_ms > ?1 ORDER BY issued_at_ms ASC",
        )?;
        let rows = stmt.query_map([now], |r| {
            let nonce: Vec<u8> = r.get(1)?;
            let hash: Vec<u8> = r.get(5)?;
            Ok(TrustChallenge {
                request_id: r.get(0)?,
                nonce_b64: base64::engine::general_purpose::STANDARD.encode(nonce),
                host_id: r.get(2)?,
                project_id: r.get(3)?,
                op_type: r.get(4)?,
                payload_hash_hex: hex::encode(hash),
                frozen_payload_json: r.get(6)?,
                status: r.get(7)?,
                issued_at_ms: r.get(8)?,
                expires_at_ms: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    });
    match res {
        Ok(list) => Json(list).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct HitlApproveBody {
    signed_envelope_b64: String,
    #[serde(default)]
    hitl_payload: Option<HitlOperationPayload>,
}

async fn hitl_approve_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<HitlApproveBody>,
) -> Response {
    let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(body.signed_envelope_b64.trim()) else {
        return err(StatusCode::BAD_REQUEST, "Некорректный base64 конверта");
    };
    let expected_hash = match body.hitl_payload {
        Some(p) => match p.payload_hash() {
            Ok(h) => Some(h),
            Err(e) => return err(StatusCode::BAD_REQUEST, e.to_string()),
        },
        None => None,
    };
    match verify_and_consume_permit(
        &st.db,
        st.pairing.host_id(),
        OP_HITL_APPROVE,
        &raw,
        expected_hash,
        now_ms(),
    ) {
        Ok(PermitVerification::ReplayReceipt(receipt)) => Json(receipt).into_response(),
        Ok(PermitVerification::Consumed { envelope }) => {
            let receipt = PermitReceipt {
                request_id: envelope.request_id,
                op_type: envelope.op_type,
                project_id: envelope.project_id,
                device_id: envelope.device_id,
                key_id: envelope.key_id,
                status: "approved".into(),
                detail: "Одноразовый допуск принят".into(),
                consumed_at_ms: now_ms(),
            };
            let _ = save_receipt(&st.db, &receipt);
            Json(receipt).into_response()
        }
        Err(e) => err(StatusCode::FORBIDDEN, e.to_string()),
    }
}

async fn secret_store_handler(
    State(st): State<Arc<AppState>>,
    Json(sub): Json<SecretStoreSubmission>,
) -> Response {
    match execute_secret_store(&st.db, &st.secrets, st.pairing.host_id(), &sub, now_ms()) {
        Ok(receipt) => Json(receipt).into_response(),
        Err(e) => err(StatusCode::FORBIDDEN, e.to_string()),
    }
}

#[derive(Deserialize)]
struct DotenvExportBody {
    signed_envelope_b64: String,
    project_id: String,
    rel_dotenv: String,
    var_name: String,
}

async fn dotenv_export_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<DotenvExportBody>,
) -> Response {
    let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(body.signed_envelope_b64.trim()) else {
        return err(StatusCode::BAD_REQUEST, "Некорректный base64 конверта");
    };
    let hitl = HitlOperationPayload {
        policy_version: 1,
        tool_id: "dotenv_export".into(),
        action: "export".into(),
        argv: vec![],
        cwd: "".into(),
        target_path: body.rel_dotenv.clone(),
        destination: "".into(),
        params_canonical: format!("project_id={};var_name={}", body.project_id, body.var_name),
        content_sha256: "".into(),
        file_snapshot_sha256: "".into(),
        amount_display: "".into(),
        secret_names: vec![body.var_name.clone()],
    };
    let Ok(expected_hash) = hitl.payload_hash() else {
        return err(StatusCode::BAD_REQUEST, "Не удалось вычислить хэш операции");
    };
    let Ok(root) = crate::projects::root(&st.db, &body.project_id) else {
        return err(StatusCode::NOT_FOUND, "Проект не найден");
    };
    match verify_and_consume_permit(
        &st.db,
        st.pairing.host_id(),
        OP_HITL_APPROVE,
        &raw,
        Some(expected_hash),
        now_ms(),
    ) {
        Ok(PermitVerification::Consumed { envelope }) => {
            if envelope.project_id != body.project_id {
                return err(StatusCode::FORBIDDEN, "Подмена проекта");
            }
            let alias = project_secret_alias(&body.project_id, &body.var_name);
            let Ok(Some(val)) = st.secrets.get_trust_secret(&alias) else {
                return err(StatusCode::NOT_FOUND, "Секрет не найден в системном хранилище");
            };
            let secret = Zeroizing::new(val);
            match write_secret_to_dotenv(&root, &body.rel_dotenv, &body.var_name, &secret) {
                Ok(_) => Json(json!({ "status": "exported", "var_name": body.var_name })).into_response(),
                Err(e) => err(StatusCode::FORBIDDEN, e.to_string()),
            }
        }
        Ok(PermitVerification::ReplayReceipt(_)) => {
            err(StatusCode::CONFLICT, "Одноразовый допуск для .env уже использован")
        }
        Err(e) => err(StatusCode::FORBIDDEN, e.to_string()),
    }
}

#[derive(Deserialize)]
struct SanitizeBody {
    text: String,
    #[serde(default)]
    revision: u64,
    #[serde(default)]
    exclusions: Vec<RevisionExclusion>,
}

async fn sanitize_handler(Json(body): Json<SanitizeBody>) -> Response {
    let (sanitized, findings) = SanitizedText::redact(&body.text, body.revision, &body.exclusions);
    Json(json!({
        "sanitized_text": sanitized,
        "findings": findings,
        "has_secrets": !findings.is_empty(),
    }))
    .into_response()
}

#[derive(Deserialize)]
struct ApprovedProxyBody {
    signed_envelope_b64: String,
    request: proxy::SecretProxyRequest,
}

/// Everything that shapes the outgoing request, in a stable order, so none of it can be swapped
/// after the phone has signed.
fn proxy_canonical(request: &proxy::SecretProxyRequest) -> String {
    let headers: std::collections::BTreeMap<_, _> = request.headers.iter().collect();
    json!([request.url, request.inject_header, request.inject_prefix, headers]).to_string()
}

async fn secret_proxy_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<ApprovedProxyBody>,
) -> Response {
    let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(body.signed_envelope_b64.trim()) else {
        return err(StatusCode::BAD_REQUEST, "Некорректный base64 конверта");
    };
    let hitl = HitlOperationPayload {
        policy_version: 1,
        tool_id: "secret_proxy".into(),
        action: body.request.method.to_ascii_uppercase(),
        argv: vec![],
        cwd: "".into(),
        target_path: "".into(),
        destination: body.request.approved_host.clone(),
        params_canonical: proxy_canonical(&body.request),
        content_sha256: hex::encode(Sha256::digest(
            body.request.body.as_deref().unwrap_or("").as_bytes(),
        )),
        file_snapshot_sha256: "".into(),
        amount_display: "".into(),
        secret_names: vec![body.request.secret_name.clone()],
    };
    let Ok(expected_hash) = hitl.payload_hash() else {
        return err(StatusCode::BAD_REQUEST, "Не удалось вычислить хэш прокси-запроса");
    };
    match verify_and_consume_permit(
        &st.db,
        st.pairing.host_id(),
        OP_HITL_APPROVE,
        &raw,
        Some(expected_hash),
        now_ms(),
    ) {
        Ok(PermitVerification::Consumed { envelope }) => {
            if envelope.project_id != body.request.project_id {
                return err(StatusCode::FORBIDDEN, "Подмена проекта");
            }
            let alias = project_secret_alias(&body.request.project_id, &body.request.secret_name);
            let Ok(Some(val)) = st.secrets.get_trust_secret(&alias) else {
                return err(StatusCode::NOT_FOUND, "Секрет не найден в системном хранилище");
            };
            match proxy::execute_secret_proxy(&body.request, Zeroizing::new(val)).await {
                Ok(resp) => Json(resp).into_response(),
                Err(e) => err(StatusCode::BAD_GATEWAY, e.to_string()),
            }
        }
        Ok(PermitVerification::ReplayReceipt(_)) => {
            err(StatusCode::CONFLICT, "Одноразовый допуск для прокси уже использован")
        }
        Err(e) => err(StatusCode::FORBIDDEN, e.to_string()),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use attestation::test_certs::make_attested_chain;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub(crate) fn make_p256_key() -> (EcdsaKeyPair, Vec<u8>, String) {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let kp = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        let spki = protocol::spki_from_uncompressed_p256(kp.public_key().as_ref()).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&spki);
        (kp, spki, b64)
    }

    pub(crate) fn enroll_test_device(
        db: &Database,
        host_id: &str,
        device_id: &str,
        key_id: &str,
        sec_level: u8,
        approval: Option<String>,
        now: i64,
    ) -> Result<(EcdsaKeyPair, EcdsaKeyPair, String, TrustDevice)> {
        let code = if approval.is_none() && active_device_count(db) == 0 {
            Some(issue_enrollment_code(db, now)?.code)
        } else {
            None
        };
        enroll_test_device_with_code(db, host_id, device_id, key_id, sec_level, code, approval, now)
    }

    pub(crate) fn enroll_test_device_with_code(
        db: &Database,
        host_id: &str,
        device_id: &str,
        key_id: &str,
        sec_level: u8,
        enrollment_code: Option<String>,
        approval: Option<String>,
        now: i64,
    ) -> Result<(EcdsaKeyPair, EcdsaKeyPair, String, TrustDevice)> {
        let (root_kp, _, _) = make_p256_key();
        let (leaf_kp, _, leaf_b64) = make_p256_key();
        let ch = issue_attestation_challenge(db, now)?;
        let ch_bytes = base64::engine::general_purpose::STANDARD.decode(&ch.challenge_b64)?;
        let (chain, root_hash) = make_attested_chain(&leaf_kp, &root_kp, sec_level, &ch_bytes);
        let chain_b64 = chain
            .into_iter()
            .map(|c| base64::engine::general_purpose::STANDARD.encode(c))
            .collect();
        let dev = register_device_with_roots(
            db,
            host_id,
            &RegisterDeviceInput {
                device_id: device_id.into(),
                key_id: key_id.into(),
                device_name: format!("Device {device_id}"),
                p256_public_key_b64: leaf_b64,
                attestation_challenge_id: ch.challenge_id,
                attestation_chain_b64: chain_b64,
                enrollment_code,
                approval_envelope_b64: approval,
            },
            &[&root_hash],
            now,
        )?;
        Ok((leaf_kp, root_kp, root_hash, dev))
    }

    pub(crate) fn sign_challenge(
        kp: &EcdsaKeyPair,
        ch: &TrustChallenge,
        device_id: &str,
        key_id: &str,
    ) -> Vec<u8> {
        let rng = SystemRandom::new();
        let mut payload_hash = [0u8; 32];
        payload_hash.copy_from_slice(&hex::decode(&ch.payload_hash_hex).unwrap());
        let nonce = base64::engine::general_purpose::STANDARD
            .decode(&ch.nonce_b64)
            .unwrap();
        let mut env = TrustEnvelope {
            version: PROTOCOL_VERSION,
            domain: PROTOCOL_DOMAIN.into(),
            host_id: ch.host_id.clone(),
            device_id: device_id.into(),
            key_id: key_id.into(),
            project_id: ch.project_id.clone(),
            op_type: ch.op_type.clone(),
            request_id: ch.request_id.clone(),
            payload_hash,
            nonce,
            issued_at: ch.issued_at_ms,
            expires_at: ch.expires_at_ms,
            signature: vec![],
        };
        let unsigned = env.unsigned_cbor().unwrap();
        env.signature = kp.sign(&rng, &unsigned).unwrap().as_ref().to_vec();
        env.encode_signed().unwrap()
    }

    #[test]
    fn blocks_software_attestation_revoked_resurrection_unapproved_second_device_and_unsigned_rotation() {
        let db = Database::in_memory().unwrap();
        let host_id = "vetro-host-sec";
        let t0 = 1_800_000_000_000i64;

        // 0) First enrollment WITHOUT a host-issued single-use enrollment_code MUST fail!
        assert!(enroll_test_device_with_code(&db, host_id, "open-1", "k-open", 2, None, None, t0).is_err());
        assert!(!is_protected_mode_active(&db));

        // 1) Software-attested key (SecurityLevel=0) MUST be rejected even with a valid enrollment code!
        assert!(enroll_test_device(&db, host_id, "soft-1", "k-soft", 0, None, t0).is_err());
        assert!(!is_protected_mode_active(&db));

        // 2) Valid StrongBox-attested device with host-local enrollment code enrolls and activates protected mode.
        let (kp1, _, _, dev1) = enroll_test_device(&db, host_id, "pixel-1", "k-1", 2, None, t0).unwrap();
        assert_eq!(dev1.attestation_level, "strongbox");
        assert!(dev1.hardware_backed);
        assert!(is_protected_mode_active(&db));

        // 3) Adding a 2nd device WITHOUT approval from an existing active device MUST fail!
        assert!(enroll_test_device(&db, host_id, "rogue-2", "k-rogue", 2, None, t0 + 1000).is_err());

        // 4) Adding a 2nd device WITH a valid signed permit from pixel-1 succeeds!
        let (root2, _, _) = make_p256_key();
        let (leaf2, spki2, b64_2) = make_p256_key();
        let reg_op = device_register_payload("pixel-2", "k-2", &spki2);
        let reg_ch = issue_challenge(
            &db,
            host_id,
            "host",
            OP_HITL_APPROVE,
            reg_op.payload_hash().unwrap(),
            serde_json::to_string(&reg_op).unwrap(),
            60_000,
            t0 + 1000,
        )
        .unwrap();
        let approval_signed = base64::engine::general_purpose::STANDARD
            .encode(sign_challenge(&kp1, &reg_ch, "pixel-1", "k-1"));
        let att_ch2 = issue_attestation_challenge(&db, t0 + 1000).unwrap();
        let att_bytes2 = base64::engine::general_purpose::STANDARD.decode(&att_ch2.challenge_b64).unwrap();
        let (chain2, root_hash2) = make_attested_chain(&leaf2, &root2, 1, &att_bytes2);
        let dev2 = register_device_with_roots(
            &db,
            host_id,
            &RegisterDeviceInput {
                device_id: "pixel-2".into(),
                key_id: "k-2".into(),
                device_name: "Pixel 2".into(),
                p256_public_key_b64: b64_2,
                attestation_challenge_id: att_ch2.challenge_id,
                attestation_chain_b64: chain2
                    .into_iter()
                    .map(|c| base64::engine::general_purpose::STANDARD.encode(c))
                    .collect(),
                enrollment_code: None,
                approval_envelope_b64: Some(approval_signed),
            },
            &[&root_hash2],
            t0 + 1500,
        )
        .unwrap();
        assert_eq!(dev2.attestation_level, "tee");

        // 5) Rotating pixel-1's key signed by WRONG device (pixel-2) MUST fail!
        let (new_kp, new_spki, new_b64) = make_p256_key();
        let rot_op = device_rotate_payload("pixel-1", "k-1-v2", &new_spki);
        let rot_ch_bad = issue_challenge(
            &db,
            host_id,
            "host",
            OP_HITL_APPROVE,
            rot_op.payload_hash().unwrap(),
            serde_json::to_string(&rot_op).unwrap(),
            60_000,
            t0 + 2000,
        )
        .unwrap();
        let bad_rot_sig = base64::engine::general_purpose::STANDARD
            .encode(sign_challenge(&leaf2, &rot_ch_bad, "pixel-2", "k-2"));
        let att_rot1 = issue_attestation_challenge(&db, t0 + 2000).unwrap();
        let att_rot1_bytes = base64::engine::general_purpose::STANDARD.decode(&att_rot1.challenge_b64).unwrap();
        let (rot_chain1, rot_root1) = make_attested_chain(&new_kp, &root2, 2, &att_rot1_bytes);
        assert!(rotate_device_key_with_roots(
            &db,
            host_id,
            "pixel-1",
            &RotateDeviceKeyInput {
                new_key_id: "k-1-v2".into(),
                p256_public_key_b64: new_b64.clone(),
                attestation_challenge_id: att_rot1.challenge_id,
                attestation_chain_b64: rot_chain1
                    .into_iter()
                    .map(|c| base64::engine::general_purpose::STANDARD.encode(c))
                    .collect(),
                signed_envelope_b64: bad_rot_sig,
            },
            &[&rot_root1],
            t0 + 2100,
        )
        .is_err());

        // 6) Rotating pixel-1's key signed by pixel-1's OLD key succeeds!
        let rot_ch_ok = issue_challenge(
            &db,
            host_id,
            "host",
            OP_HITL_APPROVE,
            rot_op.payload_hash().unwrap(),
            serde_json::to_string(&rot_op).unwrap(),
            60_000,
            t0 + 2200,
        )
        .unwrap();
        let ok_rot_sig = base64::engine::general_purpose::STANDARD
            .encode(sign_challenge(&kp1, &rot_ch_ok, "pixel-1", "k-1"));
        let att_rot2 = issue_attestation_challenge(&db, t0 + 2200).unwrap();
        let att_rot2_bytes = base64::engine::general_purpose::STANDARD.decode(&att_rot2.challenge_b64).unwrap();
        let (rot_chain2, rot_root2) = make_attested_chain(&new_kp, &root2, 2, &att_rot2_bytes);
        let rotated = rotate_device_key_with_roots(
            &db,
            host_id,
            "pixel-1",
            &RotateDeviceKeyInput {
                new_key_id: "k-1-v2".into(),
                p256_public_key_b64: new_b64,
                attestation_challenge_id: att_rot2.challenge_id,
                attestation_chain_b64: rot_chain2
                    .into_iter()
                    .map(|c| base64::engine::general_purpose::STANDARD.encode(c))
                    .collect(),
                signed_envelope_b64: ok_rot_sig,
            },
            &[&rot_root2],
            t0 + 2300,
        )
        .unwrap();
        assert_eq!(rotated.key_id, "k-1-v2");
        assert_eq!(rotated.rotated_from_key_id.as_deref(), Some("k-1"));

        // 7) Revoking pixel-2 permanently blocks resurrecting device_id="pixel-2"!
        assert!(revoke_device(&db, "pixel-2", t0 + 3000).unwrap());
        let (_, spki_res, b64_res) = make_p256_key();
        let res_op = device_register_payload("pixel-2", "k-2-new", &spki_res);
        let res_ch = issue_challenge(
            &db,
            host_id,
            "host",
            OP_HITL_APPROVE,
            res_op.payload_hash().unwrap(),
            serde_json::to_string(&res_op).unwrap(),
            60_000,
            t0 + 3100,
        )
        .unwrap();
        let res_sig = base64::engine::general_purpose::STANDARD
            .encode(sign_challenge(&new_kp, &res_ch, "pixel-1", "k-1-v2"));
        let att_res = issue_attestation_challenge(&db, t0 + 3100).unwrap();
        let att_res_bytes = base64::engine::general_purpose::STANDARD.decode(&att_res.challenge_b64).unwrap();
        let (res_chain, res_root) = make_attested_chain(&new_kp, &root2, 2, &att_res_bytes);
        assert!(register_device_with_roots(
            &db,
            host_id,
            &RegisterDeviceInput {
                device_id: "pixel-2".into(),
                key_id: "k-2-new".into(),
                device_name: "Resurrected".into(),
                p256_public_key_b64: b64_res,
                attestation_challenge_id: att_res.challenge_id,
                attestation_chain_b64: res_chain
                    .into_iter()
                    .map(|c| base64::engine::general_purpose::STANDARD.encode(c))
                    .collect(),
                enrollment_code: None,
                approval_envelope_b64: Some(res_sig),
            },
            &[&res_root],
            t0 + 3200,
        )
        .is_err());

        // 8) Revoking the LAST active device MUST NOT silently disable protected mode!
        //    It locks into recovery_required=true and re-enrolling requires a fresh host enrollment code!
        assert!(revoke_device(&db, "pixel-1", t0 + 4000).unwrap());
        assert!(is_protected_mode_active(&db));
        assert!(is_recovery_required(&db));
        // Trying to register a replacement WITHOUT a host enrollment code MUST fail!
        assert!(enroll_test_device_with_code(&db, host_id, "pixel-3", "k-3", 2, None, None, t0 + 4100).is_err());
        // With a fresh host enrollment code, recovery enrollment succeeds and exits recovery_required!
        let (_, _, _, dev3) = enroll_test_device(&db, host_id, "pixel-3", "k-3", 2, None, t0 + 4200).unwrap();
        assert_eq!(dev3.device_id, "pixel-3");
        assert!(is_protected_mode_active(&db));
        assert!(!is_recovery_required(&db));
        // Explicit host-local disable turns off protected mode cleanly.
        disable_protected_mode(&db, t0 + 4300).unwrap();
        assert!(!is_protected_mode_active(&db));
        assert!(!is_recovery_required(&db));
    }

    #[test]
    fn hitl_concurrent_replay_ttl_tamper_and_revocation_invariants() {
        let db = Database::in_memory().unwrap();
        let host_id = "vetro-host-1";
        let t0 = 1_800_000_000_000i64;
        let (kp, _, _, _) = enroll_test_device(&db, host_id, "pixel-9", "k-1", 2, None, t0).unwrap();

        let op = HitlOperationPayload {
            policy_version: 1,
            tool_id: "run_command".into(),
            action: "exec".into(),
            argv: vec!["git".into(), "push".into()],
            cwd: "/proj".into(),
            target_path: "".into(),
            destination: "github.com".into(),
            params_canonical: "{}".into(),
            content_sha256: "".into(),
            file_snapshot_sha256: "abc".into(),
            amount_display: "".into(),
            secret_names: vec![],
        };
        let hash = op.payload_hash().unwrap();
        let ch = issue_challenge(
            &db,
            host_id,
            "proj-1",
            OP_HITL_APPROVE,
            hash,
            serde_json::to_string(&op).unwrap(),
            60_000,
            t0,
        )
        .unwrap();
        let signed = sign_challenge(&kp, &ch, "pixel-9", "k-1");

        // Parameter swap & op_type swap rejected before consumption.
        let mut swapped = op.clone();
        swapped.file_snapshot_sha256 = "TAMPERED".into();
        assert!(verify_and_consume_permit(&db, host_id, OP_HITL_APPROVE, &signed, Some(swapped.payload_hash().unwrap()), t0 + 1000).is_err());
        assert!(verify_and_consume_permit(&db, host_id, OP_SECRET_STORE, &signed, Some(hash), t0 + 1000).is_err());

        // Concurrent duplicate approvals: AT MOST ONE consumes, others receive ReplayReceipt!
        let executions = Arc::new(AtomicUsize::new(0));
        let replays = Arc::new(AtomicUsize::new(0));
        let handles: Vec<_> = (0..6)
            .map(|_| {
                let db = db.clone();
                let signed = signed.clone();
                let execs = executions.clone();
                let reps = replays.clone();
                std::thread::spawn(move || {
                    match verify_and_consume_permit(&db, host_id, OP_HITL_APPROVE, &signed, Some(hash), t0 + 2000).unwrap() {
                        PermitVerification::Consumed { .. } => { execs.fetch_add(1, Ordering::SeqCst); }
                        PermitVerification::ReplayReceipt(_) => { reps.fetch_add(1, Ordering::SeqCst); }
                    }
                })
            })
            .collect();
        for h in handles { h.join().unwrap(); }
        assert_eq!(executions.load(Ordering::SeqCst), 1);
        assert_eq!(replays.load(Ordering::SeqCst), 5);

        // Expired TTL & revocation during in-flight biometrics fail.
        let ch_exp = issue_challenge(&db, host_id, "proj-1", OP_HITL_APPROVE, hash, "{}".into(), 10_000, t0).unwrap();
        let signed_exp = sign_challenge(&kp, &ch_exp, "pixel-9", "k-1");
        assert!(verify_and_consume_permit(&db, host_id, OP_HITL_APPROVE, &signed_exp, Some(hash), t0 + 15_000).is_err());

        let ch_rev = issue_challenge(&db, host_id, "proj-1", OP_HITL_APPROVE, hash, "{}".into(), 60_000, t0).unwrap();
        let signed_rev = sign_challenge(&kp, &ch_rev, "pixel-9", "k-1");
        assert!(revoke_device(&db, "pixel-9", t0 + 3000).unwrap());
        // Revoking the sole device keeps protected mode fail-closed (recovery_required=true)!
        assert!(is_protected_mode_active(&db));
        assert!(is_recovery_required(&db));
        assert!(verify_and_consume_permit(&db, host_id, OP_HITL_APPROVE, &signed_rev, Some(hash), t0 + 4000).is_err());
    }

    #[test]
    fn secret_store_hpke_end_to_end_never_leaks_beacon_to_sqlite() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("trust.db");
        let db = Database::open(&db_path).unwrap();
        let secrets = SecretStore::in_memory();
        let host_id = "vetro-host-secret";
        let t0 = 1_800_000_000_000i64;
        let beacon = "sk-beacon-SUPERSECRET-9876543210abcdef";

        let (_, host_pk) = host_x25519_keypair(&secrets).unwrap();
        let (kp, _, _, _) = enroll_test_device(&db, host_id, "phone-a", "k-a", 2, None, t0).unwrap();

        let mut ch = issue_challenge(&db, host_id, "proj-sec", OP_SECRET_STORE, [0u8; 32], "{}".into(), 60_000, t0).unwrap();
        let aad = protocol::secret_store_aad(host_id, "phone-a", "proj-sec", &ch.request_id, ch.expires_at_ms).unwrap();
        let pt = serde_json::json!({
            "var_name": "OPENAI_API_KEY",
            "secret_value": beacon,
            "project_id": "proj-sec"
        })
        .to_string();
        let (enc, ct) = hpke::seal_base(&host_pk, HPKE_INFO_SECRET_STORE, &aad, pt.as_bytes()).unwrap();
        let real_hash = protocol::secret_store_payload_hash(
            "OPENAI_API_KEY",
            hpke::KEM_ID_X25519_SHA256,
            hpke::KDF_ID_HKDF_SHA256,
            hpke::AEAD_ID_AES_256_GCM,
            &enc,
            &ct,
        )
        .unwrap();
        ch.payload_hash_hex = hex::encode(real_hash);
        let signed = sign_challenge(&kp, &ch, "phone-a", "k-a");

        let receipt = execute_secret_store(
            &db,
            &secrets,
            host_id,
            &SecretStoreSubmission {
                signed_envelope_b64: base64::engine::general_purpose::STANDARD.encode(&signed),
                var_name: "OPENAI_API_KEY".into(),
                enc_b64: base64::engine::general_purpose::STANDARD.encode(enc),
                ciphertext_b64: base64::engine::general_purpose::STANDARD.encode(&ct),
            },
            t0 + 1000,
        )
        .unwrap();
        assert_eq!(receipt.status, "stored");
        assert!(!receipt.detail.contains(beacon));

        let alias = project_secret_alias("proj-sec", "OPENAI_API_KEY");
        assert_eq!(secrets.get_trust_secret(&alias).unwrap().as_deref(), Some(beacon));
        let raw_db = std::fs::read(&db_path).unwrap();
        assert!(!raw_db.windows(beacon.len()).any(|w| w == beacon.as_bytes()));
    }

    #[test]
    fn dotenv_write_requires_gitignore_and_untracked_and_rejects_escape() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert!(Command::new("git").current_dir(root).arg("init").status().unwrap().success());
        assert!(write_secret_to_dotenv(root, ".env", "OPENAI_API_KEY", "sk-123").is_err());
        std::fs::write(root.join(".gitignore"), ".env\n").unwrap();
        let written = write_secret_to_dotenv(root, ".env", "OPENAI_API_KEY", "sk-123").unwrap();
        assert!(std::fs::read_to_string(&written).unwrap().contains("OPENAI_API_KEY=sk-123"));
        assert!(write_secret_to_dotenv(root, "../.env", "OPENAI_API_KEY", "sk-123").is_err());
    }

    #[test]
    fn policy_classifier_is_fail_closed_for_unknown_and_critical_ops() {
        assert_eq!(classify_operation("read_file", "read", None, false, false), OperationRisk::Safe);
        assert!(matches!(classify_operation("read_file", "read", None, true, false), OperationRisk::Critical(_)));
        assert!(matches!(classify_operation("read_file", "read", None, false, true), OperationRisk::Critical(_)));
        assert!(matches!(classify_operation("run_command", "exec", Some("git push origin main"), false, false), OperationRisk::Critical(_)));
        assert!(matches!(classify_operation("freefall_click", "click", None, false, false), OperationRisk::Critical(_)));
        assert!(matches!(classify_operation("mystery_plugin_action", "mutate", None, false, false), OperationRisk::Critical(_)));
    }
}
