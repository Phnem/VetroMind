//! Stage 10: Zero-LLM Context Virtualization (`context_map`/`peek`), Auto-KV Cartridges,
//! Active Branch Causal Pruning, Entropy Escalation, and Local Speculative Prewarm.

pub mod branch_context;
pub mod context_map;
pub mod entropy;
pub mod kv_cartridges;
pub mod prewarm;

use crate::api::AppState;
use anyhow::Result;
use axum::{
    extract::{Path as UrlPath, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use base64::Engine;
use chrono::Utc;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

#[derive(Default)]
pub struct InferenceHub {
    pub virtualizer: context_map::ContextVirtualizer,
    pub slot_leases: kv_cartridges::SlotLeaseRegistry,
    pub prewarm: prewarm::PrewarmCoordinator,
}

pub fn init_schema(conn: &Connection) -> Result<()> {
    kv_cartridges::init_schema(conn)?;
    Ok(())
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/inference/context-map", post(context_map_handler))
        .route("/api/v1/inference/peek", post(peek_handler))
        .route("/api/v1/inference/context-map/{scope_id}", delete(revoke_context_map_handler))
        .route("/api/v1/inference/kv-cartridges/observe", post(kv_observe_handler))
        .route("/api/v1/inference/kv-cartridges/publish", post(kv_publish_handler))
        .route("/api/v1/inference/kv-cartridges/lookup", post(kv_lookup_handler))
        .route("/api/v1/inference/kv-cartridges/slot-lease", post(kv_slot_lease_handler))
        .route("/api/v1/inference/kv-cartridges/{project_id}", get(kv_stats_handler).delete(kv_clear_handler))
        .route("/api/v1/inference/branch-context/prune", post(branch_prune_handler))
        .route("/api/v1/inference/entropy/evaluate", post(entropy_eval_handler))
        .route("/api/v1/inference/prewarm/submit", post(prewarm_submit_handler))
        .route("/api/v1/inference/prewarm/consume", post(prewarm_consume_handler))
        .route("/api/v1/inference/prewarm/invalidate/{project_id}", post(prewarm_invalidate_handler))
}

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

#[derive(Deserialize)]
struct ContextMapBody {
    project_id: String,
    path: String,
}

async fn context_map_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<ContextMapBody>,
) -> Response {
    let Ok(root) = crate::projects::root(&st.db, &body.project_id) else {
        return err(StatusCode::NOT_FOUND, "Проект не найден");
    };
    match st.inference.virtualizer.build_or_get_map(&body.project_id, &root, &body.path) {
        Ok(map) => Json(map).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct PeekBody {
    project_id: String,
    id: String,
    #[serde(default)]
    range: context_map::PeekRange,
}

async fn peek_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<PeekBody>,
) -> Response {
    match st.inference.virtualizer.peek(&body.project_id, &body.id, &body.range) {
        Ok(resp) => Json(resp).into_response(),
        Err(stale) => (StatusCode::CONFLICT, Json(stale)).into_response(),
    }
}

async fn revoke_context_map_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(scope_id): UrlPath<String>,
) -> Response {
    let removed = st.inference.virtualizer.revoke_scope(&scope_id);
    let _ = kv_cartridges::clear_project_cartridges(&st.db, &st.paths.data_dir, &scope_id);
    st.inference.prewarm.invalidate_project(&scope_id);
    Json(json!({ "revoked_sources": removed })).into_response()
}

async fn kv_stats_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(project_id): UrlPath<String>,
) -> Response {
    match kv_cartridges::project_stats(&st.db, &project_id) {
        Ok(stats) => Json(stats).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn kv_clear_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(project_id): UrlPath<String>,
) -> Response {
    match kv_cartridges::clear_project_cartridges(&st.db, &st.paths.data_dir, &project_id) {
        Ok(cleared) => Json(json!({ "cleared": cleared })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct PruneBody {
    active_branch_id: String,
    steps: Vec<branch_context::BranchStep>,
}

async fn branch_prune_handler(Json(body): Json<PruneBody>) -> Response {
    Json(branch_context::build_derived_branch_context(&body.active_branch_id, &body.steps)).into_response()
}

#[derive(Deserialize)]
struct EntropyEvalBody {
    top_logprobs: Vec<f64>,
    #[serde(default)]
    is_full_vocab: bool,
}

async fn entropy_eval_handler(Json(body): Json<EntropyEvalBody>) -> Response {
    Json(entropy::compute_token_entropy(&body.top_logprobs, body.is_full_vocab)).into_response()
}

async fn prewarm_invalidate_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(project_id): UrlPath<String>,
) -> Response {
    let removed = st.inference.prewarm.invalidate_project(&project_id);
    Json(json!({ "invalidated": removed })).into_response()
}

#[derive(Deserialize)]
struct KvObserveBody {
    manifest: kv_cartridges::KvCompatibilityManifest,
    prefix_token_ids: Vec<u32>,
    #[serde(default)]
    size_bytes: u64,
    #[serde(default)]
    measured_restore_ms: Option<u64>,
    #[serde(default = "default_ssd_mb_s")]
    ssd_read_mb_per_sec: f64,
    #[serde(default = "default_prefill_tps")]
    prefill_tok_per_sec: f64,
}

fn default_ssd_mb_s() -> f64 {
    1500.0
}

fn default_prefill_tps() -> f64 {
    600.0
}

async fn kv_observe_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<KvObserveBody>,
) -> Response {
    let Ok(key) = body.manifest.cartridge_key(&body.prefix_token_ids) else {
        return err(StatusCode::BAD_REQUEST, "Не удалось вычислить ключ KV-картриджа");
    };
    let now = Utc::now().timestamp_millis();
    match kv_cartridges::observe_prefix_use(&st.db, &key, &body.manifest.project_id, now) {
        Ok(repeat_confirmed) => {
            let faster_than_prefill = kv_cartridges::should_restore_vs_prefill(
                body.prefix_token_ids.len() as u64,
                body.size_bytes,
                body.measured_restore_ms,
                body.ssd_read_mb_per_sec,
                body.prefill_tok_per_sec,
            );
            Json(json!({
                "cartridge_key": key,
                "repeat_confirmed": repeat_confirmed,
                "faster_than_prefill": faster_than_prefill,
            }))
            .into_response()
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct KvPublishBody {
    manifest: kv_cartridges::KvCompatibilityManifest,
    prefix_token_ids: Vec<u32>,
    kv_bytes_b64: String,
    #[serde(default)]
    global_quota_bytes: Option<u64>,
    #[serde(default)]
    project_quota_bytes: Option<u64>,
}

async fn kv_publish_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<KvPublishBody>,
) -> Response {
    let Ok(kv_bytes) = base64::engine::general_purpose::STANDARD.decode(body.kv_bytes_b64.trim()) else {
        return err(StatusCode::BAD_REQUEST, "Некорректный base64 KV-снимка");
    };
    let gq = body
        .global_quota_bytes
        .unwrap_or(kv_cartridges::DEFAULT_GLOBAL_QUOTA_BYTES);
    let pq = body
        .project_quota_bytes
        .unwrap_or(kv_cartridges::DEFAULT_PROJECT_QUOTA_BYTES);
    let now = Utc::now().timestamp_millis();
    match kv_cartridges::publish_cartridge_atomic(
        &st.db,
        &st.paths.data_dir,
        &st.inference.slot_leases,
        &body.manifest,
        &body.prefix_token_ids,
        &kv_bytes,
        gq,
        pq,
        now,
    ) {
        Ok(rec) => Json(rec).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct KvLookupBody {
    manifest: kv_cartridges::KvCompatibilityManifest,
    prefix_token_ids: Vec<u32>,
    #[serde(default)]
    slot_id: u32,
}

async fn kv_lookup_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<KvLookupBody>,
) -> Response {
    if !st.inference.slot_leases.try_acquire_free_slot(body.slot_id) {
        return err(StatusCode::CONFLICT, "Слот занят активным диалогом: вытеснение запрещено");
    }
    let now = Utc::now().timestamp_millis();
    let res = kv_cartridges::lookup_verified_cartridge(
        &st.db,
        &st.paths.data_dir,
        &body.manifest,
        &body.prefix_token_ids,
        now,
    );
    st.inference.slot_leases.release_slot(body.slot_id);
    match res {
        Ok(Some((rec, bytes))) => {
            let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
            Json(json!({ "hit": true, "record": rec, "kv_bytes_b64": b64 })).into_response()
        }
        Ok(None) => Json(json!({ "hit": false })).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct KvSlotLeaseBody {
    filename: String,
    pin: bool,
}

async fn kv_slot_lease_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<KvSlotLeaseBody>,
) -> Response {
    if body.pin {
        st.inference.slot_leases.pin_file(&body.filename);
    } else {
        st.inference.slot_leases.unpin_file(&body.filename);
    }
    Json(json!({
        "filename": body.filename,
        "pinned": st.inference.slot_leases.is_pinned(&body.filename),
    }))
    .into_response()
}

#[derive(Deserialize)]
struct PrewarmSubmitBody {
    key: prewarm::PrewarmKey,
    gate: prewarm::PrewarmGate,
    #[serde(default)]
    prepared_snippets: Vec<String>,
}

async fn prewarm_submit_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<PrewarmSubmitBody>,
) -> Response {
    let now = Utc::now().timestamp_millis();
    match st
        .inference
        .prewarm
        .store_if_allowed(&body.key, &body.gate, body.prepared_snippets, now)
    {
        Ok(entry) => Json(entry).into_response(),
        Err(reason) => err(StatusCode::CONFLICT, reason),
    }
}

async fn prewarm_consume_handler(
    State(st): State<Arc<AppState>>,
    Json(key): Json<prewarm::PrewarmKey>,
) -> Response {
    let now = Utc::now().timestamp_millis();
    match st.inference.prewarm.take_matching(&key, now) {
        Some(entry) => Json(json!({ "hit": true, "entry": entry })).into_response(),
        None => Json(json!({ "hit": false })).into_response(),
    }
}
