//! Stage 11: Repeatable Scenarios & Local Deterministic Mini-Apps with Native A2UI Cards.

pub mod detector;
pub mod runtime;

use crate::api::AppState;
use anyhow::Result;
use axum::{
    extract::{Path as UrlPath, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

pub fn init_schema(conn: &Connection) -> Result<()> {
    detector::init_schema(conn)?;
    runtime::init_schema(conn)?;
    Ok(())
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/apps", get(list_apps_handler).post(publish_app_handler))
        .route("/api/v1/apps/validate", post(validate_app_handler))
        .route("/api/v1/apps/traces", post(record_trace_handler))
        .route("/api/v1/apps/{id}", get(get_app_handler).delete(delete_app_handler))
        .route("/api/v1/apps/{id}/run", post(run_app_handler))
        .route("/api/v1/apps/{id}/rollback", post(rollback_app_handler))
        .route("/api/v1/apps/{id}/enabled", post(toggle_app_handler))
}

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

#[derive(Deserialize, Default)]
struct ListAppsQuery {
    project_id: Option<String>,
}

async fn list_apps_handler(
    State(st): State<Arc<AppState>>,
    Query(q): Query<ListAppsQuery>,
) -> Response {
    match runtime::list_mini_apps(&st.db, q.project_id.as_deref()) {
        Ok(apps) => Json(apps).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn get_app_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> Response {
    match runtime::get_mini_app(&st.db, &id) {
        Ok(Some(app)) => Json(app).into_response(),
        Ok(None) => err(StatusCode::NOT_FOUND, "Мини-приложение не найдено"),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn validate_app_handler(Json(manifest): Json<runtime::MiniAppManifest>) -> Response {
    match runtime::validate_manifest(&manifest) {
        Ok(report) => Json(report).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct PublishAppBody {
    manifest: runtime::MiniAppManifest,
    #[serde(default)]
    user_consented: bool,
    #[serde(default)]
    signed_envelope_b64: Option<String>,
}

async fn publish_app_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<PublishAppBody>,
) -> Response {
    if crate::trust::is_protected_mode_active(&st.db) {
        let mhash = body.manifest.content_hash().unwrap_or_default();
        let op = crate::trust::protocol::HitlOperationPayload {
            policy_version: 1,
            tool_id: "mini_app_publish".into(),
            action: "publish".into(),
            argv: vec![],
            cwd: "".into(),
            target_path: body.manifest.app_id.clone(),
            destination: body.manifest.project_id.clone(),
            params_canonical: format!("app_id={};v={};cmd={}", body.manifest.app_id, body.manifest.version, body.manifest.slash_command),
            content_sha256: mhash,
            file_snapshot_sha256: "".into(),
            amount_display: "".into(),
            secret_names: vec![],
        };
        let answer = json!({ "signed_envelope_b64": body.signed_envelope_b64 });
        if let Err(e) = crate::trust::enforce_protected_answer(&st, &body.manifest.project_id, &op, &answer) {
            let challenge = crate::trust::prepare_protected_challenge(&st, &body.manifest.project_id, &op, "Публикация мини-приложения").ok().flatten();
            return (StatusCode::FORBIDDEN, Json(json!({ "error": e.to_string(), "trust_challenge": challenge }))).into_response();
        }
    }
    match runtime::publish_mini_app(&st.db, &body.manifest, body.user_consented, now_ms()) {
        Ok((app, report)) => Json(json!({ "app": app, "validation": report })).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct RunAppBody {
    input_text: String,
}

async fn run_app_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<RunAppBody>,
) -> Response {
    match runtime::execute_mini_app(&st.db, &id, &body.input_text) {
        Ok(out) => Json(out).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct RollbackBody {
    version: u32,
    #[serde(default)]
    signed_envelope_b64: Option<String>,
}

async fn rollback_app_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<RollbackBody>,
) -> Response {
    if crate::trust::is_protected_mode_active(&st.db) {
        let Some(existing) = runtime::get_mini_app(&st.db, &id).ok().flatten() else {
            return err(StatusCode::NOT_FOUND, "Мини-приложение не найдено");
        };
        let op = crate::trust::protocol::HitlOperationPayload {
            policy_version: 1,
            tool_id: "mini_app_rollback".into(),
            action: "publish".into(),
            argv: vec![],
            cwd: "".into(),
            target_path: id.clone(),
            destination: existing.project_id.clone(),
            params_canonical: format!("app_id={id};rollback_to={}", body.version),
            content_sha256: "".into(),
            file_snapshot_sha256: existing.manifest_sha256,
            amount_display: "".into(),
            secret_names: vec![],
        };
        let answer = json!({ "signed_envelope_b64": body.signed_envelope_b64 });
        if let Err(e) = crate::trust::enforce_protected_answer(&st, &existing.project_id, &op, &answer) {
            let challenge = crate::trust::prepare_protected_challenge(&st, &existing.project_id, &op, "Откат версии мини-приложения").ok().flatten();
            return (StatusCode::FORBIDDEN, Json(json!({ "error": e.to_string(), "trust_challenge": challenge }))).into_response();
        }
    }
    match runtime::rollback_mini_app(&st.db, &id, body.version, now_ms()) {
        Ok(app) => Json(app).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct ToggleBody {
    enabled: bool,
    #[serde(default)]
    signed_envelope_b64: Option<String>,
}

async fn toggle_app_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<ToggleBody>,
) -> Response {
    if crate::trust::is_protected_mode_active(&st.db) {
        let Some(existing) = runtime::get_mini_app(&st.db, &id).ok().flatten() else {
            return err(StatusCode::NOT_FOUND, "Мини-приложение не найдено");
        };
        let op = crate::trust::protocol::HitlOperationPayload {
            policy_version: 1,
            tool_id: "mini_app_toggle".into(),
            action: "edit".into(),
            argv: vec![],
            cwd: "".into(),
            target_path: id.clone(),
            destination: existing.project_id.clone(),
            params_canonical: format!("app_id={id};enabled={}", body.enabled),
            content_sha256: "".into(),
            file_snapshot_sha256: existing.manifest_sha256,
            amount_display: "".into(),
            secret_names: vec![],
        };
        let answer = json!({ "signed_envelope_b64": body.signed_envelope_b64 });
        if let Err(e) = crate::trust::enforce_protected_answer(&st, &existing.project_id, &op, &answer) {
            let challenge = crate::trust::prepare_protected_challenge(&st, &existing.project_id, &op, "Изменение статуса мини-приложения").ok().flatten();
            return (StatusCode::FORBIDDEN, Json(json!({ "error": e.to_string(), "trust_challenge": challenge }))).into_response();
        }
    }
    match runtime::set_mini_app_enabled(&st.db, &id, body.enabled, now_ms()) {
        Ok(true) => Json(json!({ "app_id": id, "enabled": body.enabled })).into_response(),
        Ok(false) => err(StatusCode::NOT_FOUND, "Мини-приложение не найдено"),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize, Default)]
struct DeleteAppQuery {
    #[serde(default)]
    signed_envelope_b64: Option<String>,
}

async fn delete_app_handler(
    State(st): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<DeleteAppQuery>,
) -> Response {
    if crate::trust::is_protected_mode_active(&st.db) {
        let Some(existing) = runtime::get_mini_app(&st.db, &id).ok().flatten() else {
            return err(StatusCode::NOT_FOUND, "Мини-приложение не найдено");
        };
        let op = crate::trust::protocol::HitlOperationPayload {
            policy_version: 1,
            tool_id: "mini_app_delete".into(),
            action: "delete".into(),
            argv: vec![],
            cwd: "".into(),
            target_path: id.clone(),
            destination: existing.project_id.clone(),
            params_canonical: format!("app_id={id}"),
            content_sha256: "".into(),
            file_snapshot_sha256: existing.manifest_sha256,
            amount_display: "".into(),
            secret_names: vec![],
        };
        let answer = json!({ "signed_envelope_b64": q.signed_envelope_b64 });
        if let Err(e) = crate::trust::enforce_protected_answer(&st, &existing.project_id, &op, &answer) {
            let challenge = crate::trust::prepare_protected_challenge(&st, &existing.project_id, &op, "Удаление мини-приложения").ok().flatten();
            return (StatusCode::FORBIDDEN, Json(json!({ "error": e.to_string(), "trust_challenge": challenge }))).into_response();
        }
    }
    match runtime::delete_mini_app(&st.db, &id) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => err(StatusCode::NOT_FOUND, "Мини-приложение не найдено"),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn record_trace_handler(
    State(st): State<Arc<AppState>>,
    Json(trace): Json<detector::ScenarioTraceInput>,
) -> Response {
    match detector::record_trace_and_check_suggestion(&st.db, &trace, now_ms()) {
        Ok(suggestion) => Json(json!({ "suggestion": suggestion })).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}
