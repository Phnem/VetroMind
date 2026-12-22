//! Stage 9: Isolated workspace branches, Copy-Pointer/Byte-Splice editing,
//! Non-Blocking Optimistic Fork, and Portable Encrypted Project Transfer.

pub mod fork;
pub mod splice;
pub mod store;
pub mod transfer;

use crate::{api::AppState, db::Database};
use anyhow::Result;
use axum::{
    extract::{Path as UrlPath, Query, State},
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

pub fn init_schema(conn: &Connection) -> Result<()> {
    fork::init_schema(conn)?;
    transfer::init_schema(conn)?;
    Ok(())
}

pub fn recover_on_startup(db: &Database, data_dir: &std::path::Path) {
    let now = Utc::now().timestamp_millis();
    if let Ok((recovered, deleted)) = store::cleanup_and_recover_branches(data_dir, now) {
        if recovered > 0 || deleted > 0 {
            tracing::info!(recovered, deleted, "Recovered/cleaned workspace branches on startup");
        }
    }
    if let Ok(interrupted) = fork::mark_interrupted_on_startup(db, now) {
        if interrupted > 0 {
            tracing::info!(interrupted, "Marked unfinished optimistic forks as interrupted");
        }
    }
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        // Branch workspaces (isolated SQLite overlay + Backup snapshots + diff/apply/discard)
        .route("/api/v1/workspaces/branches", get(list_branches_handler).post(create_branch_handler))
        .route("/api/v1/workspaces/branches/{id}", delete(discard_branch_handler))
        .route("/api/v1/workspaces/branches/{id}/files", get(list_branch_files_handler).post(put_branch_file_handler))
        .route("/api/v1/workspaces/branches/{id}/kv/{key}", get(get_branch_kv_handler).post(put_branch_kv_handler))
        .route("/api/v1/workspaces/branches/{id}/checkout", post(checkout_branch_handler))
        .route("/api/v1/workspaces/branches/{id}/fork", post(fork_branch_handler))
        .route("/api/v1/workspaces/branches/{id}/diff", get(diff_branch_handler))
        .route("/api/v1/workspaces/branches/{id}/apply", post(apply_branch_handler))
        // Copy-Pointer / Byte-Splice file map & preview
        .route("/api/v1/workspaces/projects/{id}/file-map", get(project_file_map_handler))
        .route("/api/v1/workspaces/projects/{id}/splice", post(project_splice_handler))
        // Non-Blocking Optimistic Fork
        .route("/api/v1/workspaces/forks", get(list_forks_handler))
        .route("/api/v1/workspaces/forks/start", post(start_fork_handler))
        .route("/api/v1/workspaces/forks/{question_id}/ready", post(ready_fork_handler))
        .route("/api/v1/workspaces/forks/{question_id}/apply", post(apply_fork_handler))
        .route("/api/v1/workspaces/forks/{question_id}/discard", post(discard_fork_handler))
        // Portable Encrypted Project Transfer (Factory-AI/vfs style delta + resumable chunks)
        .route("/api/v1/workspaces/transfers/export", post(export_transfer_handler))
        .route("/api/v1/workspaces/transfers/import/begin", post(begin_import_handler))
        .route("/api/v1/workspaces/transfers/import/sealed", post(import_sealed_handler))
        .route("/api/v1/workspaces/transfers/{id}/chunks/{sha}", post(upload_chunk_handler))
        .route("/api/v1/workspaces/transfers/{id}/stage", post(stage_import_handler))
        .route("/api/v1/workspaces/transfers/{id}/publish", post(publish_import_handler))
}

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

// ---- Branch handlers ----

async fn list_branches_handler(State(st): State<Arc<AppState>>) -> Response {
    match store::list_branches(&st.paths.data_dir) {
        Ok(list) => Json(list).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct CreateBranchBody {
    project_id: String,
    #[serde(default)]
    base_commit: Option<String>,
    #[serde(default)]
    assumption_note: Option<String>,
    #[serde(default)]
    ttl_ms: Option<i64>,
}

async fn create_branch_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<CreateBranchBody>,
) -> Response {
    let ttl = body.ttl_ms.unwrap_or(fork::DEFAULT_FORK_TTL_MS);
    match store::BranchWorkspace::create(
        &st.paths.data_dir,
        &body.project_id,
        body.base_commit,
        None,
        body.assumption_note,
        ttl,
    )
    .and_then(|ws| ws.meta())
    {
        Ok(meta) => Json(meta).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn diff_branch_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> Response {
    let Ok(ws) = store::BranchWorkspace::open(&st.paths.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "Ветка не найдена");
    };
    let Ok(meta) = ws.meta() else {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "Повреждены метаданные ветки");
    };
    let Ok(root) = crate::projects::root(&st.db, &meta.project_id) else {
        return err(StatusCode::NOT_FOUND, "Проект не найден");
    };
    match ws.diff_against_project(&root) {
        Ok(diff) => Json(diff).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize, Default)]
struct SignedApplyBody {
    #[serde(default)]
    signed_envelope_b64: Option<String>,
}

async fn apply_branch_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<SignedApplyBody>,
) -> Response {
    let Ok(ws) = store::BranchWorkspace::open(&st.paths.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "Ветка не найдена");
    };
    let Ok(meta) = ws.meta() else {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "Повреждены метаданные ветки");
    };
    let Ok(root) = crate::projects::root(&st.db, &meta.project_id) else {
        return err(StatusCode::NOT_FOUND, "Проект не найден");
    };
    let Ok(diff) = ws.diff_against_project(&root) else {
        return err(StatusCode::BAD_REQUEST, "Не удалось вычислить diff ветки");
    };
    if diff.has_conflicts {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": "Конфликт ревизий: исходные файлы проекта изменились", "diff": diff })),
        )
            .into_response();
    }
    let mut approved = None;
    if crate::trust::is_protected_mode_active(&st.db) {
        approved = Some(diff.fingerprint());
        let op = crate::trust::protocol::HitlOperationPayload {
            policy_version: 1,
            tool_id: "workspace_branch_apply".into(),
            action: "apply".into(),
            argv: vec![],
            cwd: root.to_string_lossy().into_owned(),
            target_path: id.clone(),
            destination: meta.project_id.clone(),
            params_canonical: format!("branch_id={id};files={}", diff.items.len()),
            content_sha256: diff.fingerprint(),
            file_snapshot_sha256: "".into(),
            amount_display: "".into(),
            secret_names: vec![],
        };
        let answer = json!({ "signed_envelope_b64": body.signed_envelope_b64 });
        if let Err(e) = crate::trust::enforce_protected_answer(&st, &meta.project_id, &op, &answer) {
            let challenge = crate::trust::prepare_protected_challenge(&st, &meta.project_id, &op, "Применение ветки к проекту").ok().flatten();
            return (StatusCode::FORBIDDEN, Json(json!({ "error": e.to_string(), "trust_challenge": challenge }))).into_response();
        }
    }
    match ws.apply_reviewed(&root, approved.as_deref()) {
        Ok(applied) => Json(json!({ "applied": applied, "diff": diff })).into_response(),
        Err(e) => err(StatusCode::CONFLICT, e.to_string()),
    }
}

async fn discard_branch_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> Response {
    let Ok(ws) = store::BranchWorkspace::open(&st.paths.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "Ветка не найдена");
    };
    match ws.discard() {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize, Default)]
struct ForkBranchBody {
    #[serde(default)]
    assumption_note: Option<String>,
    #[serde(default)]
    ttl_ms: Option<i64>,
}

async fn fork_branch_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<ForkBranchBody>,
) -> Response {
    let Ok(ws) = store::BranchWorkspace::open(&st.paths.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "Ветка не найдена");
    };
    let ttl = body.ttl_ms.unwrap_or(fork::DEFAULT_FORK_TTL_MS);
    match ws.fork(&st.paths.data_dir, body.assumption_note, ttl).and_then(|c| c.meta()) {
        Ok(meta) => Json(meta).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize, Default)]
struct BranchFileQuery {
    path: Option<String>,
}

async fn list_branch_files_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<BranchFileQuery>,
) -> Response {
    let Ok(ws) = store::BranchWorkspace::open(&st.paths.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "Ветка не найдена");
    };
    if let Some(ref p) = q.path {
        return match ws.read_overlay_file(p) {
            Ok(Some((bytes, deleted))) => Json(json!({
                "rel_path": p,
                "deleted": deleted,
                "content_b64": base64::engine::general_purpose::STANDARD.encode(bytes),
            }))
            .into_response(),
            Ok(None) => err(StatusCode::NOT_FOUND, "Файл не найден в оверлее ветки"),
            Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
        };
    }
    match ws.list_overlay_files() {
        Ok(files) => Json(files).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct PutBranchFileBody {
    rel_path: String,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    deleted: bool,
    #[serde(default = "default_file_mode")]
    mode: u32,
}

fn default_file_mode() -> u32 {
    0o100644
}

async fn put_branch_file_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<PutBranchFileBody>,
) -> Response {
    let Ok(ws) = store::BranchWorkspace::open(&st.paths.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "Ветка не найдена");
    };
    let Ok(meta) = ws.meta() else {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "Повреждены метаданные ветки");
    };
    let Ok(root) = crate::projects::root(&st.db, &meta.project_id) else {
        return err(StatusCode::NOT_FOUND, "Проект не найден");
    };
    if let Err(e) = fork::allow_action_in_optimistic_fork(
        if body.deleted { "delete_file" } else { "write_file" },
        if body.deleted { "delete" } else { "write" },
        None,
    ) {
        return err(StatusCode::FORBIDDEN, e.to_string());
    }
    let Ok(rel) = store::normalize_rel_path(&body.rel_path) else {
        return err(StatusCode::BAD_REQUEST, "Недопустимый относительный путь");
    };
    let base_bytes = std::fs::read(root.join(&rel)).ok();
    if body.deleted {
        return match ws.delete_file(&rel, base_bytes.as_deref()) {
            Ok(()) => {
                let _ = ws.log_tool_call("delete_file", &rel, "deleted", "ok");
                Json(json!({ "rel_path": rel, "deleted": true })).into_response()
            }
            Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
        };
    }
    let text = body.content.unwrap_or_default();
    if !crate::trust::sanitize::scan_text(&text, 0, &[]).is_empty() {
        return err(StatusCode::FORBIDDEN, "Запись секрета в изолированную ветку заблокирована");
    }
    let projected = ws
        .overlay_total_bytes()
        .unwrap_or(0)
        .saturating_add(text.len() as u64);
    if projected > fork::DEFAULT_FORK_MAX_DISK_BYTES {
        return err(StatusCode::PAYLOAD_TOO_LARGE, "Превышена дисковая квота изолированной ветки");
    }
    match ws.put_file(&rel, text.as_bytes(), body.mode, base_bytes.as_deref()) {
        Ok(entry) => {
            let _ = ws.log_tool_call("write_file", &rel, &entry.revision, "ok");
            Json(entry).into_response()
        }
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn get_branch_kv_handler(
    State(st): State<Arc<AppState>>,
    UrlPath((id, key)): UrlPath<(String, String)>,
) -> Response {
    let Ok(ws) = store::BranchWorkspace::open(&st.paths.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "Ветка не найдена");
    };
    match ws.get_kv(&key) {
        Ok(Some(v)) => Json(json!({ "key": key, "value": v })).into_response(),
        Ok(None) => err(StatusCode::NOT_FOUND, "Ключ не найден"),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct BranchKvBody {
    value: String,
}

async fn put_branch_kv_handler(
    State(st): State<Arc<AppState>>,
    UrlPath((id, key)): UrlPath<(String, String)>,
    Json(body): Json<BranchKvBody>,
) -> Response {
    let Ok(ws) = store::BranchWorkspace::open(&st.paths.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "Ветка не найдена");
    };
    match ws.put_kv(&key, &body.value) {
        Ok(()) => Json(json!({ "key": key, "ok": true })).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn checkout_branch_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> Response {
    let Ok(ws) = store::BranchWorkspace::open(&st.paths.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "Ветка не найдена");
    };
    let Ok(meta) = ws.meta() else {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "Повреждены метаданные ветки");
    };
    let Ok(root) = crate::projects::root(&st.db, &meta.project_id) else {
        return err(StatusCode::NOT_FOUND, "Проект не найден");
    };
    match ws.materialize_isolated_checkout(&root) {
        Ok(dir) => Json(json!({ "branch_id": id, "checkout_dir": dir.to_string_lossy() })).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

// ---- Byte-Splice handlers ----

async fn project_file_map_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(project_id): UrlPath<String>,
) -> Response {
    let Ok(root) = crate::projects::root(&st.db, &project_id) else {
        return err(StatusCode::NOT_FOUND, "Проект не найден");
    };
    let ws = crate::agent::tools::Workspace::for_project(&st, "map", Some(&project_id));
    let Ok(ws) = ws else {
        return err(StatusCode::BAD_REQUEST, "Рабочая папка недоступна");
    };
    let rels: Vec<String> = ws.listing().into_iter().map(|f| f.path).collect();
    match splice::FileMap::build(&root, &rels) {
        Ok(mut map) => {
            map.extend_virtual_entries(st.inference.virtualizer.splice_entries_for_scope(&project_id));
            Json(map).into_response()
        }
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct ApiSpliceBody {
    #[serde(flatten)]
    req: splice::SpliceRequest,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    signed_envelope_b64: Option<String>,
}

async fn project_splice_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(project_id): UrlPath<String>,
    Json(body): Json<ApiSpliceBody>,
) -> Response {
    let Ok(root) = crate::projects::root(&st.db, &project_id) else {
        return err(StatusCode::NOT_FOUND, "Проект не найден");
    };
    let ws = match crate::agent::tools::Workspace::for_project(&st, "splice", Some(&project_id)) {
        Ok(w) => w,
        Err(e) => return err(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let rels: Vec<String> = ws.listing().into_iter().map(|f| f.path).collect();
    let mut map = splice::FileMap::build(&root, &rels).ok();
    if let Some(ref mut m) = map {
        m.extend_virtual_entries(st.inference.virtualizer.splice_entries_for_scope(&project_id));
    }
    let plan = match splice::plan_splice(&root, map.as_ref(), &body.req) {
        Ok(p) => p,
        Err(e) => return err(StatusCode::CONFLICT, e.to_string()),
    };
    if body.dry_run {
        return Json(json!({
            "target": plan.target_rel,
            "new_revision": plan.new_revision,
            "copied_bytes": plan.copied_bytes,
            "inserted_bytes": plan.inserted_bytes,
            "warnings": plan.duplicate_range_warnings,
        }))
        .into_response();
    }
    if crate::trust::is_protected_mode_active(&st.db) {
        let op = crate::trust::protocol::HitlOperationPayload {
            policy_version: 1,
            tool_id: "splice_edit".into(),
            action: "edit".into(),
            argv: vec![],
            cwd: root.to_string_lossy().into_owned(),
            target_path: plan.target_rel.clone(),
            destination: "".into(),
            params_canonical: format!("target={};copied={};inserted={}", plan.target_rel, plan.copied_bytes, plan.inserted_bytes),
            content_sha256: store::sha256_hex(&plan.assembled_bytes),
            file_snapshot_sha256: plan.target_hash_before.clone().unwrap_or_default(),
            amount_display: "".into(),
            secret_names: vec![],
        };
        let answer = json!({ "signed_envelope_b64": body.signed_envelope_b64 });
        if let Err(e) = crate::trust::enforce_protected_answer(&st, &project_id, &op, &answer) {
            let challenge = crate::trust::prepare_protected_challenge(&st, &project_id, &op, "Правка файла splice_edit").ok().flatten();
            return (StatusCode::FORBIDDEN, Json(json!({ "error": e.to_string(), "trust_challenge": challenge }))).into_response();
        }
    }
    match splice::commit_splice(&root, &plan) {
        Ok(()) => Json(json!({
            "target": plan.target_rel,
            "new_revision": plan.new_revision,
            "copied_bytes": plan.copied_bytes,
            "inserted_bytes": plan.inserted_bytes,
        }))
        .into_response(),
        Err(e) => err(StatusCode::CONFLICT, e.to_string()),
    }
}

// ---- Optimistic Fork handlers ----

#[derive(Deserialize, Default)]
struct ListForksQuery {
    task_id: Option<String>,
}

async fn list_forks_handler(
    State(st): State<Arc<AppState>>,
    Query(q): Query<ListForksQuery>,
) -> Response {
    match fork::list_forks(&st.db, q.task_id.as_deref()) {
        Ok(list) => Json(list).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct StartForkBody {
    candidate: fork::ForkCandidate,
    #[serde(default)]
    base_commit: Option<String>,
}

async fn start_fork_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<StartForkBody>,
) -> Response {
    let now = now_ms();
    if fork::get_fork(&st.db, &body.candidate.question_id).ok().flatten().is_none() {
        if let Err(e) = fork::register_waiting_question(
            &st.db,
            &body.candidate.question_id,
            &body.candidate.task_id,
            &body.candidate.project_id,
            now,
        ) {
            return err(StatusCode::BAD_REQUEST, e.to_string());
        }
    }
    match fork::start_optimistic_fork(&st.db, &st.paths.data_dir, &body.candidate, body.base_commit, now) {
        Ok(fork::TransitionOutcome::ForkStarted { branch_id }) => {
            Json(json!({ "status": "fork_running", "branch_id": branch_id })).into_response()
        }
        Ok(fork::TransitionOutcome::AlreadyClaimed { current_status }) => {
            err(StatusCode::CONFLICT, format!("Вопрос уже перешёл в состояние «{current_status}»"))
        }
        Ok(fork::TransitionOutcome::UserWonEarly) => {
            err(StatusCode::CONFLICT, "Пользователь уже ответил")
        }
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize, Default)]
struct ReadyForkBody {
    #[serde(default)]
    test_report: String,
}

async fn ready_fork_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(question_id): UrlPath<String>,
    Json(body): Json<ReadyForkBody>,
) -> Response {
    match fork::mark_fork_ready(&st.db, &st.paths.data_dir, &question_id, &body.test_report, now_ms()) {
        Ok(rec) => Json(rec).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn apply_fork_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(question_id): UrlPath<String>,
    Json(body): Json<SignedApplyBody>,
) -> Response {
    let Ok(Some(rec)) = fork::get_fork(&st.db, &question_id) else {
        return err(StatusCode::NOT_FOUND, "Форк не найден");
    };
    let Ok(root) = crate::projects::root(&st.db, &rec.project_id) else {
        return err(StatusCode::NOT_FOUND, "Проект не найден");
    };
    let mut approved = None;
    if crate::trust::is_protected_mode_active(&st.db) {
        // The approval covers the changes themselves, not just the question that produced them.
        let diff = rec
            .branch_id
            .as_deref()
            .and_then(|bid| store::BranchWorkspace::open(&st.paths.data_dir, bid).ok())
            .and_then(|ws| ws.diff_against_project(&root).ok());
        let Some(diff) = diff else {
            return err(StatusCode::BAD_REQUEST, "Не удалось вычислить diff форка");
        };
        let op = crate::trust::protocol::HitlOperationPayload {
            policy_version: 1,
            tool_id: "optimistic_fork_apply".into(),
            action: "apply".into(),
            argv: vec![],
            cwd: root.to_string_lossy().into_owned(),
            target_path: rec.branch_id.clone().unwrap_or_default(),
            destination: rec.project_id.clone(),
            params_canonical: format!("question_id={question_id};files={}", diff.items.len()),
            content_sha256: diff.fingerprint(),
            file_snapshot_sha256: "".into(),
            amount_display: "".into(),
            secret_names: vec![],
        };
        approved = Some(diff.fingerprint());
        let answer = json!({ "signed_envelope_b64": body.signed_envelope_b64 });
        if let Err(e) = crate::trust::enforce_protected_answer(&st, &rec.project_id, &op, &answer) {
            let challenge = crate::trust::prepare_protected_challenge(&st, &rec.project_id, &op, "Применение оптимистичного форка").ok().flatten();
            return (StatusCode::FORBIDDEN, Json(json!({ "error": e.to_string(), "trust_challenge": challenge }))).into_response();
        }
    }
    match fork::apply_fork(&st.db, &st.paths.data_dir, &question_id, &root, approved.as_deref(), now_ms()) {
        Ok((applied, diff)) if diff.has_conflicts => (
            StatusCode::CONFLICT,
            Json(json!({ "error": "Конфликт: исходные файлы проекта изменились", "applied": applied, "diff": diff })),
        )
            .into_response(),
        Ok((applied, diff)) => Json(json!({ "applied": applied, "diff": diff })).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize, Default)]
struct DiscardForkBody {
    #[serde(default)]
    switch_to_option: Option<String>,
}

async fn discard_fork_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(question_id): UrlPath<String>,
    Json(body): Json<DiscardForkBody>,
) -> Response {
    match fork::discard_or_switch_fork(
        &st.db,
        &st.paths.data_dir,
        &question_id,
        body.switch_to_option.as_deref(),
        now_ms(),
    ) {
        Ok(rec) => Json(rec).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

// ---- Portable Transfer handlers ----

#[derive(Deserialize)]
struct ExportTransferBody {
    project_id: String,
    #[serde(default)]
    cursor: Option<String>,
    #[serde(default)]
    allowed_untracked: Vec<String>,
    #[serde(default)]
    recipient_host_id: Option<String>,
    #[serde(default)]
    recipient_x25519_public_b64: Option<String>,
    #[serde(default)]
    signed_envelope_b64: Option<String>,
}

async fn export_transfer_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<ExportTransferBody>,
) -> Response {
    let Ok(root) = crate::projects::root(&st.db, &body.project_id) else {
        return err(StatusCode::NOT_FOUND, "Проект не найден");
    };
    let bundle = match transfer::export_project_bundle(
        &root,
        &transfer::ExportOptions {
            project_id: body.project_id,
            cursor: body.cursor,
            allowed_untracked: body.allowed_untracked,
        },
        now_ms(),
    ) {
        Ok(b) => b,
        Err(e) => return err(StatusCode::BAD_REQUEST, e.to_string()),
    };

    if let (Some(rx_host), Some(rx_pk_b64)) = (body.recipient_host_id, body.recipient_x25519_public_b64) {
        let Ok(pk_bytes) = base64::engine::general_purpose::STANDARD.decode(rx_pk_b64.trim()) else {
            return err(StatusCode::BAD_REQUEST, "Некорректный base64 ключа получателя X25519");
        };
        if pk_bytes.len() != 32 {
            return err(StatusCode::BAD_REQUEST, "Ключ X25519 получателя должен быть 32 байта");
        }
        let mut pk_arr = [0u8; 32];
        pk_arr.copy_from_slice(&pk_bytes);
        return match transfer::seal_bundle_for_recipient(&bundle, &rx_host, &pk_arr, body.signed_envelope_b64) {
            Ok(env) => Json(env).into_response(),
            Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        };
    }

    let b64 = base64::engine::general_purpose::STANDARD;
    let chunks_b64: std::collections::BTreeMap<String, String> = bundle
        .chunks
        .iter()
        .map(|(k, v)| (k.clone(), b64.encode(v)))
        .collect();
    let manifest_hash_hex = bundle
        .manifest
        .canonical_hash()
        .map(hex::encode)
        .unwrap_or_default();
    Json(json!({
        "manifest": bundle.manifest,
        "manifest_hash_hex": manifest_hash_hex,
        "chunks_b64": chunks_b64,
    }))
    .into_response()
}

async fn begin_import_handler(
    State(st): State<Arc<AppState>>,
    Json(manifest): Json<transfer::TransferManifest>,
) -> Response {
    match transfer::begin_resumable_import(&st.db, &manifest, now_ms()) {
        Ok(missing) => Json(json!({
            "transfer_id": manifest.transfer_id,
            "missing_chunks": missing,
        }))
        .into_response(),
        Err(e) => err(StatusCode::CONFLICT, e.to_string()),
    }
}

#[derive(Deserialize)]
struct ImportSealedBody {
    envelope: transfer::EncryptedTransferEnvelope,
}

async fn import_sealed_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<ImportSealedBody>,
) -> Response {
    let Ok((host_sk, _)) = crate::trust::host_x25519_keypair(&st.secrets) else {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "Не удалось получить ключ X25519 хоста");
    };
    let host_id = st.pairing.host_id();
    let signer_bytes = if crate::trust::is_protected_mode_active(&st.db) {
        let signed = body.envelope.signed_envelope_b64.as_deref();
        match crate::trust::transfer_signer(&st.db, signed, &host_id, now_ms()) {
            Ok(pk) => Some(pk),
            Err(e) => return err(StatusCode::FORBIDDEN, e.to_string()),
        }
    } else {
        None
    };
    let chunks = match transfer::open_sealed_bundle(
        &body.envelope,
        &host_id,
        &host_sk,
        signer_bytes.as_deref(),
    ) {
        Ok(c) => c,
        Err(e) => return err(StatusCode::BAD_REQUEST, e.to_string()),
    };
    match transfer::import_opened_bundle(&st.db, &body.envelope.manifest, &chunks, now_ms()) {
        Ok(()) => Json(json!({
            "transfer_id": body.envelope.transfer_id,
            "missing_chunks": Vec::<String>::new(),
            "chunks_imported": chunks.len(),
        }))
        .into_response(),
        Err(e) => err(StatusCode::CONFLICT, e.to_string()),
    }
}

#[derive(Deserialize)]
struct UploadChunkBody {
    compressed_b64: String,
}

async fn upload_chunk_handler(
    State(st): State<Arc<AppState>>,
    UrlPath((transfer_id, sha)): UrlPath<(String, String)>,
    Json(body): Json<UploadChunkBody>,
) -> Response {
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(body.compressed_b64.trim()) else {
        return err(StatusCode::BAD_REQUEST, "Некорректный base64 блока");
    };
    match transfer::store_import_chunk(&st.db, &transfer_id, &sha, &bytes) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct TargetProjectBody {
    target_project_id: String,
    #[serde(default)]
    signed_envelope_b64: Option<String>,
}

async fn stage_import_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(transfer_id): UrlPath<String>,
    Json(body): Json<TargetProjectBody>,
) -> Response {
    let Ok(root) = crate::projects::root(&st.db, &body.target_project_id) else {
        return err(StatusCode::NOT_FOUND, "Целевой проект не найден");
    };
    match transfer::stage_verified_import(&st.db, &st.paths.data_dir, &transfer_id, &root, now_ms()) {
        Ok(report) => Json(report).into_response(),
        Err(e) => err(StatusCode::CONFLICT, e.to_string()),
    }
}

async fn publish_import_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(transfer_id): UrlPath<String>,
    Json(body): Json<TargetProjectBody>,
) -> Response {
    let Ok(root) = crate::projects::root(&st.db, &body.target_project_id) else {
        return err(StatusCode::NOT_FOUND, "Целевой проект не найден");
    };
    if crate::trust::is_protected_mode_active(&st.db) {
        let Ok((manifest_hash, summary)) = transfer::publish_binding(&st.db, &transfer_id) else {
            return err(StatusCode::NOT_FOUND, "Перенос не найден");
        };
        let op = crate::trust::protocol::HitlOperationPayload {
            policy_version: 1,
            tool_id: "workspace_transfer_publish".into(),
            action: "publish".into(),
            argv: vec![],
            cwd: root.to_string_lossy().into_owned(),
            target_path: transfer_id.clone(),
            destination: body.target_project_id.clone(),
            params_canonical: summary,
            content_sha256: manifest_hash,
            file_snapshot_sha256: "".into(),
            amount_display: "".into(),
            secret_names: vec![],
        };
        let answer = json!({ "signed_envelope_b64": body.signed_envelope_b64 });
        if let Err(e) = crate::trust::enforce_protected_answer(&st, &body.target_project_id, &op, &answer) {
            let challenge = crate::trust::prepare_protected_challenge(&st, &body.target_project_id, &op, "Публикация перенесённого проекта").ok().flatten();
            return (StatusCode::FORBIDDEN, Json(json!({ "error": e.to_string(), "trust_challenge": challenge }))).into_response();
        }
    }
    match transfer::publish_staged_import(&st.db, &transfer_id, &root, now_ms()) {
        Ok(()) => Json(json!({ "status": "published", "transfer_id": transfer_id })).into_response(),
        Err(e) => err(StatusCode::CONFLICT, e.to_string()),
    }
}
