use crate::advisor::{evaluate_installed, evaluate_model, ModelSpec};
use crate::backends::{BackendManager, ChatCompletionRequest};
use crate::cloud::{self, Cloud, Confirm, Extension, Search};
use crate::config::{AppSettings, HostPaths};
use crate::db::{
    ChatMessageRecord, ChatSession, Database, DownloadRecord, ModelRecord, PairedClientRecord,
    PipelineRecord,
};
use crate::downloader::{download_verified_blob, DownloadSpec, DEFAULT_CHUNK_BYTES};
use crate::gguf::inspect_local_model;
use crate::hardware::{probe_hardware, HardwareSnapshot};
use crate::hf::{fetch_model_detail, search_models};
use crate::pairing::{detect_lan_ip, PairingManager};
use crate::pipelines::{compile_pipeline, execute_pipeline, PipelineGraph};
use crate::scheduler::{JobError, Ticket};
use crate::secrets::SecretStore;
use crate::updater::default_update_statuses;
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path, Query, Request, State};
use axum::middleware::{self, Next};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostEvent {
    HardwareTick {
        snapshot: HardwareSnapshot,
    },
    DownloadUpdated {
        download: DownloadRecord,
    },
    ModelStateChanged {
        model_id: String,
        status: String,
    },
    CloudAlert {
        session_id: String,
        minutes_remaining: i64,
        warning_3m_active: bool,
    },
}

pub struct AppState {
    pub cloud: Cloud,
    pub paths: HostPaths,
    pub bind_port: u16,
    pub primary_is_wildcard: bool,
    pub db: Database,
    pub secrets: SecretStore,
    pub http: Client,
    pub backends: BackendManager,
    pub pairing: PairingManager,
    pub hardware: RwLock<HardwareSnapshot>,
    pub download_cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub events_tx: broadcast::Sender<HostEvent>,
    pub lan_listener: tokio::sync::Mutex<Option<(String, tokio::sync::oneshot::Sender<()>)>>,
}

/// Dynamically starts or stops the non-loopback LAN HTTP listener without restarting `vetro-hostd`.
pub async fn sync_lan_listener(state: &Arc<AppState>, enabled: bool) -> Option<String> {
    if state.primary_is_wildcard {
        return detect_lan_ip().map(|ip| format!("{ip}:{}", state.bind_port));
    }
    let mut guard = state.lan_listener.lock().await;
    if !enabled {
        if let Some((addr, tx)) = guard.take() {
            let _ = tx.send(());
            tracing::info!("Stopped live LAN listener on http://{addr}");
        }
        return None;
    }
    let Some(lan_ip) = detect_lan_ip() else {
        return None;
    };
    let target = format!("{lan_ip}:{}", state.bind_port);
    if let Some((ref existing, _)) = *guard {
        if existing == &target {
            return Some(target);
        }
    }
    if let Some((old, tx)) = guard.take() {
        let _ = tx.send(());
        tracing::info!("Restarting LAN listener from {old} to {target}");
    }
    match tokio::net::TcpListener::bind(&target).await {
        Ok(listener) => {
            let (tx, rx) = tokio::sync::oneshot::channel::<()>();
            let app = build_router(state.clone());
            let target_log = target.clone();
            tokio::spawn(async move {
                tracing::info!("Vetro Mind live LAN listener bound on http://{target_log}");
                let _ = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
                    .with_graceful_shutdown(async move {
                        let _ = rx.await;
                    })
                    .await;
            });
            *guard = Some((target.clone(), tx));
            Some(target)
        }
        Err(e) => {
            tracing::warn!("Could not bind live LAN listener on {target}: {e}");
            None
        }
    }
}

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        // Health & Hardware
        .route("/api/v1/health", get(health))
        .route("/api/v1/hardware", get(get_hardware))
        .route("/api/v1/backends", get(get_backends))
        // Settings & OS Secret Vault
        .route("/api/v1/settings", get(get_settings).put(put_settings))
        .route("/api/v1/secrets/status", get(get_secrets_status))
        .route(
            "/api/v1/secrets/{key}",
            put(put_secret).delete(delete_secret),
        )
        // Hugging Face Hub & Hardware Advisor
        .route("/api/v1/hf/search", get(hf_search))
        .route("/api/v1/hf/model/{*repo_id}", get(hf_model_detail))
        .route("/api/v1/advisor/evaluate", post(advisor_evaluate))
        // Models & Unified Storage
        .route("/api/v1/models", get(list_models))
        .route("/api/v1/models/storage", get(storage_summary))
        .route("/api/v1/models/import", post(import_local_model))
        .route("/api/v1/models/{id}/launch-plan", get(model_launch_plan))
        .route("/api/v1/models/{id}", delete(delete_model))
        .route("/api/v1/models/{id}/start", post(start_model))
        .route("/api/v1/models/{id}/stop", post(stop_model))
        .route("/api/v1/models/running", get(list_running_models))
        // Safe Chunked Downloads
        .route(
            "/api/v1/downloads",
            get(list_downloads).post(start_download),
        )
        .route("/api/v1/downloads/{id}/cancel", post(cancel_download))
        // Chats & OpenAI-Compatible Streaming Inference API (also used by Vetro Collection)
        .route("/api/v1/jobs", get(list_jobs))
        .route("/api/v1/jobs/{id}", delete(cancel_job))
        .route("/api/v1/search", get(search_everything))
        .route("/api/v1/media/pull", post(media_pull))
        .route("/api/v1/media/relay", post(media_relay_ticket))
        .route("/api/v1/cloudflare/relay", get(cloudflare_status).delete(cloudflare_remove))
        .route("/api/v1/cloudflare/relay/deploy", post(cloudflare_deploy))
        .route("/api/v1/media/{id}", get(media_get).put(media_put))
        .route("/api/v1/chats", get(list_chats).post(create_chat))
        .route("/api/v1/chats/{id}", delete(delete_chat).patch(edit_chat))
        .route(
            "/api/v1/chats/{id}/messages",
            get(list_chat_messages).post(append_chat_message),
        )
        .route("/v1/models", get(openai_list_models))
        .route("/v1/chat/completions", post(openai_chat_completions))
        // Vetro Pipelines (Visual DAG Compiler + Workflow Engine)
        .route("/api/v1/pipelines", get(list_pipelines).post(save_pipeline))
        .route("/api/v1/pipelines/{id}", delete(delete_pipeline))
        .route("/api/v1/pipelines/validate", post(validate_pipeline))
        .route("/api/v1/pipelines/{id}/run", post(run_pipeline))
        // Cloud GPU Manager (Vast.ai, Runpod, Google Cloud TPU, Google Colab BYO + Watchdog)
        .route("/api/v1/cloud/tpu/nodes", get(list_tpu_nodes))
        .route("/api/v1/cloud/tpu/probe", post(probe_tpu))
        .route("/api/v1/cloud/tpu/connect", post(connect_tpu))
        .route("/api/v1/cloud/colab/status", get(colab_status))
        .route("/api/v1/cloud/colab/recommend", get(colab_recommend))
        .route("/api/v1/cloud/colab/oauth/start", post(colab_oauth_start))
        .route("/api/v1/cloud/colab/oauth/exchange", post(colab_oauth_exchange))
        .route("/api/v1/cloud/colab/start", post(colab_start))
        .route("/api/v1/cloud/offers", get(cloud_offers))
        .route(
            "/api/v1/cloud/sessions",
            get(list_cloud_sessions).post(start_cloud_session),
        )
        .route(
            "/api/v1/cloud/sessions/{id}/extend",
            post(extend_cloud_session),
        )
        .route("/api/v1/cloud/sessions/{id}", delete(stop_cloud_session))
        // Native Modules & Skills Switchboard (Graft, Local RAG+Reranker, WebFetch, MCP, KV-Cache, Voice)
        .route("/api/v1/modules/overview", get(modules_overview))
        .route("/api/v1/modules/graft/status", get(graft_status))
        .route("/api/v1/modules/graft/query", post(graft_query))
        .route("/api/v1/modules/graft/refresh", post(graft_refresh))
        .route("/api/v1/rag/sources", get(rag_list_sources))
        .route("/api/v1/rag/index", post(rag_index_path))
        .route("/api/v1/rag/sources/{id}", delete(rag_delete_source))
        .route("/api/v1/rag/search", post(rag_search))
        .route("/api/v1/web/search", post(web_search_handler))
        .route("/api/v1/web/fetch", post(web_fetch_handler))
        .route("/api/v1/mcp/presets", get(mcp_presets))
        .route("/api/v1/mcp/servers", get(mcp_list_servers).post(mcp_upsert_server))
        .route("/api/v1/mcp/servers/{id}", delete(mcp_delete_server))
        .route("/api/v1/mcp/servers/{id}/discover", post(mcp_discover_tools))
        .route("/api/v1/mcp/servers/{id}/call", post(mcp_call_tool))
        .route("/api/v1/kv/snapshots", get(kv_list_snapshots))
        .route("/api/v1/kv/snapshots/save", post(kv_save_snapshot))
        .route("/api/v1/kv/snapshots/{id}/restore", post(kv_restore_snapshot))
        .route("/api/v1/kv/snapshots/{id}", delete(kv_delete_snapshot))
        .route("/api/v1/voice/status", get(voice_status))
        .route("/api/v1/voice/install", post(voice_install))
        .route("/api/v1/voice/transcribe", post(voice_transcribe))
        .route("/api/v1/voice/speak", post(voice_speak))
        // Pairing, External Apps & Network Diagnostics
        .route("/api/v1/pairing/qr", post(create_pairing_qr))
        .route("/api/v1/pairing/complete", post(complete_pairing))
        .route("/api/v1/pairing/clients", get(list_paired_clients))
        .route("/api/v1/pairing/clients/{id}", delete(revoke_paired_client))
        .route("/api/v1/network/diagnostics", get(network_diagnostics))
        // Unified Update System (Vetro Collection principles)
        .route("/api/v1/updates/status", get(updates_status))
        // Live WebSocket stream
        .route("/api/v1/ws", get(ws_handler))
        .layer(middleware::from_fn_with_state(state.clone(), require_client))
        .with_state(state)
}

/// Every route except health and pairing completion needs either a connection from this machine
/// (the desktop app, USB reverse tunnel) or the access token issued when a phone paired by QR.
/// Pairing management (QR, list, revoke) is limited to this machine.
async fn require_client(State(st): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    if matches!(path.as_str(), "/api/v1/health" | "/api/v1/pairing/complete") {
        return next.run(req).await;
    }
    // A tunnel or reverse proxy (cloudflared, nginx) terminates on 127.0.0.1, so a loopback peer address alone
    // proves nothing: such requests announce themselves with forwarding headers and must carry a paired token.
    let proxied = ["cf-connecting-ip", "cf-ray", "x-forwarded-for", "x-forwarded-host", "x-real-ip", "forwarded"]
        .iter()
        .any(|h| req.headers().contains_key(*h));
    let local = !proxied
        && req
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .is_some_and(|c| c.0.ip().to_canonical().is_loopback());
    if local {
        // The desktop app and the USB tunnel are not browsers: they send no Origin and address the host
        // as 127.0.0.1/localhost. A web page that reaches this port through DNS rebinding or a local
        // proxy carries a foreign Host or an Origin header and is refused.
        let host_ok = req
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .map(|h| h.rsplit_once(':').filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit())).map_or(h, |(n, _)| n))
            .is_some_and(|h| matches!(h, "127.0.0.1" | "localhost" | "[::1]"));
        if !host_ok || req.headers().contains_key(header::ORIGIN) {
            return err_resp(StatusCode::FORBIDDEN, "Запрос из браузера или с чужим адресом отклонён");
        }
        return next.run(req).await;
    }
    if path.starts_with("/api/v1/pairing/") {
        return err_resp(StatusCode::FORBIDDEN, "Сопряжением управляют только на самом хосте");
    }
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let known = token
        .map(PairingManager::token_hash)
        .and_then(|hash| st.db.authenticate_client(&hash).ok().flatten())
        .is_some();
    if known {
        next.run(req).await
    } else {
        err_resp(StatusCode::UNAUTHORIZED, "Устройство не сопряжено с этим хостом. Отсканируйте QR-код на ПК")
    }
}

fn err_resp(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": msg.into() }))).into_response()
}

async fn health(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let running = st.backends.list_running().await.len();
    Json(serde_json::json!({
        "status": "ok",
        "app": "Vetro Mind",
        "service": "vetro-hostd",
        "pid": std::process::id(),
        "version": "0.4-Alpha",
        "running_models": running,
    }))
}

async fn get_hardware(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    Json(st.hardware.read().unwrap().clone())
}

async fn get_backends(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    Json(st.backends.detect_backends())
}

async fn get_settings(State(st): State<Arc<AppState>>) -> Response {
    match st.db.load_settings() {
        Ok(s) => Json(s).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn put_settings(
    State(st): State<Arc<AppState>>,
    Json(settings): Json<AppSettings>,
) -> Response {
    match st.db.save_settings(&settings) {
        Ok(()) => {
            st.backends.scheduler.configure(
                settings.do_not_disturb,
                st.hardware.read().unwrap().memory_pressure(),
            );
            sync_lan_listener(&st, settings.lan_remote_enabled).await;
            Json(settings).into_response()
        }
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn get_secrets_status(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    Json(st.secrets.statuses())
}

#[derive(Deserialize)]
struct PutSecretBody {
    value: String,
}

async fn put_secret(
    State(st): State<Arc<AppState>>,
    Path(key): Path<String>,
    Json(body): Json<PutSecretBody>,
) -> Response {
    let _guard = if matches!(
        key.as_str(),
        "vast_api_key" | "runpod_api_key" | "gcp_tpu_token"
    ) {
        if !st.cloud.local {
            return err_resp(
                StatusCode::FORBIDDEN,
                "Для управления ключом GPU отключите LAN и перезапустите хост",
            );
        }
        let guard = st.cloud.gate.lock().await;
        if cloud::occupied(&st).unwrap_or(true) && st.secrets.get(&key).is_some() {
            return err_resp(StatusCode::CONFLICT, "Сначала завершите аренду GPU");
        }
        st.cloud.quotes_invalidate().await;
        Some(guard)
    } else {
        None
    };
    match st.secrets.set(&key, &body.value) {
        Ok(()) => Json(serde_json::json!({ "ok": true, "key": key })).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn delete_secret(State(st): State<Arc<AppState>>, Path(key): Path<String>) -> Response {
    let _guard = if matches!(
        key.as_str(),
        "vast_api_key" | "runpod_api_key" | "gcp_tpu_token"
    ) {
        if !st.cloud.local {
            return err_resp(
                StatusCode::FORBIDDEN,
                "Для управления ключом GPU отключите LAN и перезапустите хост",
            );
        }
        let guard = st.cloud.gate.lock().await;
        if cloud::occupied(&st).unwrap_or(true) {
            return err_resp(StatusCode::CONFLICT, "Сначала завершите аренду GPU");
        }
        st.cloud.quotes_invalidate().await;
        Some(guard)
    } else {
        None
    };
    match st.secrets.delete(&key) {
        Ok(()) => Json(serde_json::json!({ "ok": true, "key": key })).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct HfSearchQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    task: Option<String>,
    #[serde(default = "default_limit")]
    limit: usize,
}
fn default_limit() -> usize {
    18
}

async fn hf_search(State(st): State<Arc<AppState>>, Query(q): Query<HfSearchQuery>) -> Response {
    let hw = st.hardware.read().unwrap().clone();
    let settings = st.db.load_settings().unwrap_or_default();
    let token = st.secrets.get("hf_access_token");
    match search_models(
        &st.http,
        &q.q,
        q.task.as_deref(),
        q.limit,
        token.as_deref(),
        &hw,
        &settings,
    )
    .await
    {
        Ok(items) => Json(items).into_response(),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e.to_string()),
    }
}

async fn hf_model_detail(State(st): State<Arc<AppState>>, Path(repo_id): Path<String>) -> Response {
    let hw = st.hardware.read().unwrap().clone();
    let settings = st.db.load_settings().unwrap_or_default();
    let token = st.secrets.get("hf_access_token");
    let clean_repo = repo_id.trim_start_matches('/');
    match fetch_model_detail(&st.http, clean_repo, token.as_deref(), &hw, &settings).await {
        Ok(detail) => Json(detail).into_response(),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e.to_string()),
    }
}

async fn advisor_evaluate(
    State(st): State<Arc<AppState>>,
    Json(spec): Json<ModelSpec>,
) -> impl IntoResponse {
    let hw = st.hardware.read().unwrap().clone();
    let settings = st.db.load_settings().unwrap_or_default();
    Json(evaluate_model(&spec, &hw, &settings))
}

async fn list_models(State(st): State<Arc<AppState>>) -> Response {
    match st.db.list_models() {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn storage_summary(State(st): State<Arc<AppState>>) -> Response {
    match st.db.storage_summary() {
        Ok(s) => Json(s).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct ImportModelBody {
    path: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    hf_repo_id: Option<String>,
    #[serde(default)]
    task: Option<String>,
}

async fn import_local_model(
    State(st): State<Arc<AppState>>,
    Json(body): Json<ImportModelBody>,
) -> Response {
    let path_buf = PathBuf::from(&body.path);
    let inspect_res = tokio::task::spawn_blocking(move || inspect_local_model(&path_buf)).await;
    let info = match inspect_res {
        Ok(Ok(i)) => i,
        Ok(Err(e)) => return err_resp(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };

    let display_name = body
        .display_name
        .filter(|s| !s.trim().is_empty())
        .or(info.model_name.clone())
        .unwrap_or_else(|| {
            PathBuf::from(&body.path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Local Model")
                .to_string()
        });

    let model = ModelRecord {
        id: uuid::Uuid::new_v4().to_string(),
        display_name,
        hf_repo_id: body.hf_repo_id,
        hf_revision: None,
        task: body.task.unwrap_or_else(|| "text-generation".to_string()),
        format: info.format.clone(),
        architecture: info.architecture,
        quantization: info.quantization,
        params_billion: info.estimated_params_b,
        context_length: info.context_length,
        size_bytes: info.file_size_bytes,
        sha256: info.sha256,
        local_path: body.path,
        verified: true,
        source: "local_import".to_string(),
        license: None,
        description: Some("Импортированная локальная модель (заголовок проверен).".into()),
        engine_hint: if info.format == "gguf" {
            "llama_cpp".to_string()
        } else {
            "localai".to_string()
        },
        created_at_ms: chrono::Utc::now().timestamp_millis(),
    };

    if let Err(e) = st.db.register_blob_and_model(&model) {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    Json(model).into_response()
}

async fn delete_model(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let _guard = st.backends.lifecycle.lock().await;
    if let Err(e) = st.backends.stop_model(&id).await {
        return err_resp(StatusCode::CONFLICT, e.to_string());
    }
    match st.db.delete_model_and_decrement_blob(&id) {
        Ok(Some(blob_path)) => {
            let _ = std::fs::remove_file(&blob_path);
            Json(serde_json::json!({ "deleted": true, "blob_removed": true })).into_response()
        }
        Ok(None) => {
            Json(serde_json::json!({ "deleted": true, "blob_removed": false })).into_response()
        }
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn start_model(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    // Serialize launches so a second launch observes memory allocated by the first.
    let _guard = st.backends.lifecycle.lock().await;
    if let Some(existing) = st.backends.get_running(&id).await {
        return Json(existing).into_response();
    }
    let model = match st.db.get_model(&id) {
        Ok(Some(m)) => m,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Модель не найдена"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };

    let settings = st.db.load_settings().unwrap_or_default();
    st.backends
        .unload_idle_models(settings.auto_unload_minutes)
        .await;
    let path = st.paths.data_dir.clone();
    let Ok(hw) = tokio::task::spawn_blocking(move || probe_hardware(&path)).await else {
        return err_resp(
            StatusCode::SERVICE_UNAVAILABLE,
            "Не удалось измерить свободную память",
        );
    };
    st.backends
        .scheduler
        .configure(settings.do_not_disturb, hw.memory_pressure());
    *st.hardware.write().unwrap() = hw.clone();
    let spec = ModelSpec {
        name: model.display_name.clone(),
        task: model.task.clone(),
        format: model.format.clone(),
        quantization: model
            .quantization
            .clone()
            .unwrap_or_else(|| "Q4_K_M".into()),
        weights_size_bytes: Some(model.size_bytes),
        params_billion: model.params_billion,
        is_moe: false,
        active_params_billion: None,
        context_length: model.context_length.unwrap_or(8192),
        block_count: None,
    };
    let mut spec = spec;
    crate::launch::apply_traits(&mut spec, std::path::Path::new(&model.local_path));
    let advice = evaluate_installed(&spec, &hw, &settings);
    if model.format == "gguf" {
        if advice.recommended_gpu_layers == 0 && !advice.moe_expert_offload
            && advice.total_required_mb > advice.available_ram_budget_mb
        {
            return err_resp(StatusCode::CONFLICT, format!(
                "{} Освободите память, уменьшите контекст или выберите более компактное квантование.", advice.summary
            ));
        }
        if settings
            .manual_gpu_layers
            .is_some_and(|n| n != advice.recommended_gpu_layers)
        {
            return err_resp(StatusCode::CONFLICT, format!(
                "Для заданного числа слоёв не хватает свободной памяти или выбран CPU. Установите {} слоёв либо включите автоматический выбор.", advice.recommended_gpu_layers
            ));
        }
    }

    match st.backends.start_model(&model, &advice).await {
        Ok(running) => {
            let _ = st.events_tx.send(HostEvent::ModelStateChanged {
                model_id: id,
                status: "ready".into(),
            });
            Json(running).into_response()
        }
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn stop_model(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let _guard = st.backends.lifecycle.lock().await;
    match st.backends.stop_model(&id).await {
        Ok(stopped) => {
            let _ = st.events_tx.send(HostEvent::ModelStateChanged {
                model_id: id,
                status: "stopped".into(),
            });
            Json(serde_json::json!({ "stopped": stopped })).into_response()
        }
        Err(e) => err_resp(StatusCode::CONFLICT, e.to_string()),
    }
}

async fn list_running_models(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    Json(st.backends.list_running().await)
}

async fn list_downloads(State(st): State<Arc<AppState>>) -> Response {
    match st.db.list_downloads() {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct StartDownloadBody {
    model_name: String,
    hf_repo_id: String,
    filename: String,
    url: String,
    #[serde(default)]
    expected_size: Option<u64>,
    #[serde(default)]
    expected_sha256: Option<String>,
    #[serde(default)]
    quantization: Option<String>,
    #[serde(default)]
    task: Option<String>,
}

async fn start_download(
    State(st): State<Arc<AppState>>,
    Json(body): Json<StartDownloadBody>,
) -> Response {
    let now = chrono::Utc::now().timestamp_millis();
    let id = uuid::Uuid::new_v4().to_string();
    let rec = DownloadRecord {
        id: id.clone(),
        model_name: body.model_name.clone(),
        hf_repo_id: body.hf_repo_id.clone(),
        filename: body.filename.clone(),
        url: body.url.clone(),
        expected_sha256: body.expected_sha256.clone(),
        total_bytes: body.expected_size.unwrap_or(0),
        downloaded_bytes: 0,
        speed_bps: 0,
        status: "downloading".into(),
        error_message: None,
        created_at_ms: now,
        updated_at_ms: now,
    };

    if let Err(e) = st.db.upsert_download(&rec) {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }

    let cancel = Arc::new(AtomicBool::new(false));
    st.download_cancels
        .lock()
        .unwrap()
        .insert(id.clone(), cancel.clone());

    let state_bg = st.clone();
    let rec_bg = rec.clone();
    let quant = body.quantization.clone();
    let task = body.task.unwrap_or_else(|| "text-generation".into());

    tokio::spawn(async move {
        let settings = state_bg.db.load_settings().unwrap_or_default();
        let hf_token = state_bg.secrets.get("hf_access_token");
        let spec = DownloadSpec {
            id: rec_bg.id.clone(),
            url: rec_bg.url.clone(),
            auth_bearer: hf_token,
            expected_size: if rec_bg.total_bytes > 0 {
                Some(rec_bg.total_bytes)
            } else {
                None
            },
            expected_sha256: rec_bg.expected_sha256.clone(),
            staging_dir: state_bg.paths.staging_dir.clone(),
            blobs_dir: state_bg.paths.blobs_dir.clone(),
            connections: settings.download_parallel_connections,
            chunk_bytes: DEFAULT_CHUNK_BYTES,
        };

        let st_prog = state_bg.clone();
        let rec_prog = Arc::new(Mutex::new(rec_bg.clone()));
        let rec_prog_cb = rec_prog.clone();

        let res = download_verified_blob(&state_bg.http, &spec, cancel.clone(), move |p| {
            let mut r = rec_prog_cb.lock().unwrap();
            r.downloaded_bytes = p.done_bytes;
            if p.total_bytes > 0 {
                r.total_bytes = p.total_bytes;
            }
            r.speed_bps = p.speed_bps;
            r.updated_at_ms = chrono::Utc::now().timestamp_millis();
            let _ = st_prog.db.upsert_download(&r);
            let _ = st_prog.events_tx.send(HostEvent::DownloadUpdated {
                download: r.clone(),
            });
        })
        .await;

        state_bg.download_cancels.lock().unwrap().remove(&rec_bg.id);

        let mut final_rec = rec_prog.lock().unwrap().clone();
        final_rec.updated_at_ms = chrono::Utc::now().timestamp_millis();
        match res {
            Ok(done) => {
                final_rec.status = "completed".into();
                final_rec.downloaded_bytes = done.size_bytes;
                final_rec.total_bytes = done.size_bytes;
                final_rec.speed_bps = 0;
                let _ = state_bg.db.upsert_download(&final_rec);

                let blob_path_str = done.blob_path.to_string_lossy().to_string();
                let is_gguf = final_rec.filename.to_lowercase().ends_with(".gguf");
                let model = ModelRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    display_name: final_rec.model_name.clone(),
                    hf_repo_id: Some(final_rec.hf_repo_id.clone()),
                    hf_revision: Some("main".into()),
                    task,
                    format: if is_gguf { "gguf" } else { "safetensors" }.into(),
                    architecture: None,
                    quantization: quant,
                    params_billion: crate::hf::infer_params_from_name(&final_rec.hf_repo_id),
                    context_length: Some(8192),
                    size_bytes: done.size_bytes,
                    sha256: done.sha256,
                    local_path: blob_path_str,
                    verified: true,
                    source: "huggingface".into(),
                    license: None,
                    description: Some(format!("Загружено из {}", final_rec.hf_repo_id)),
                    engine_hint: if is_gguf { "llama_cpp" } else { "localai" }.into(),
                    created_at_ms: chrono::Utc::now().timestamp_millis(),
                };
                let _ = state_bg.db.register_blob_and_model(&model);
            }
            Err(err) => {
                final_rec.status = if cancel.load(Ordering::Relaxed) {
                    "cancelled".into()
                } else {
                    "failed".into()
                };
                final_rec.error_message = Some(err.to_string());
                final_rec.speed_bps = 0;
                let _ = state_bg.db.upsert_download(&final_rec);
            }
        }
        let _ = state_bg.events_tx.send(HostEvent::DownloadUpdated {
            download: final_rec,
        });
    });

    Json(rec).into_response()
}

async fn cancel_download(
    State(st): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let found = {
        let map = st.download_cancels.lock().unwrap();
        if let Some(flag) = map.get(&id) {
            flag.store(true, Ordering::Relaxed);
            true
        } else {
            false
        }
    };
    Json(serde_json::json!({ "cancelled": found }))
}


// ---- Global search & chat attachments ----

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

async fn search_everything(State(st): State<Arc<AppState>>, Query(query): Query<SearchQuery>) -> Response {
    let st = st.clone();
    match tokio::task::spawn_blocking(move || st.db.search(&query.q, 40)).await {
        Ok(Ok(hits)) => Json(hits).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct MediaPullBody {
    id: String,
    name: String,
    #[serde(default)]
    mime: Option<String>,
    /// Candidate addresses in the order they should be tried: the phone's LAN URLs, then the relay.
    urls: Vec<String>,
    /// One-time secret the phone expects in `X-Vetro-Token`.
    #[serde(default)]
    token: Option<String>,
}

async fn media_pull(State(st): State<Arc<AppState>>, Json(body): Json<MediaPullBody>) -> Response {
    if !crate::media::valid_id(&body.id) || body.urls.is_empty() || body.urls.len() > 8 {
        return err_resp(StatusCode::BAD_REQUEST, "Проверьте идентификатор и адреса вложения");
    }
    let settings = st.db.load_settings().unwrap_or_default();
    let relay = (settings.cloud_relay_enabled && !settings.cloud_relay_url.is_empty())
        .then(|| settings.cloud_relay_url.clone());
    let client = match Client::builder()
        .connect_timeout(std::time::Duration::from_secs(4))
        .timeout(std::time::Duration::from_secs(600))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(c) => c,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let mut failures = Vec::new();
    for raw in &body.urls {
        let Ok(url) = reqwest::Url::parse(raw) else {
            failures.push("неверный адрес".to_string());
            continue;
        };
        if !crate::media::allowed_pull_url(&url, &body.id, relay.as_deref()) {
            failures.push("адрес не разрешён".to_string());
            continue;
        }
        let via = if url.scheme() == "https" { "relay" } else { "lan" };
        let mut request = client.get(url.clone());
        if let Some(token) = &body.token {
            request = request.header("X-Vetro-Token", token);
        }
        let response = match request.send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(_) | Err(_) => {
                // Upstream status and error text are not reported back: the caller must not be able
                // to use this endpoint to probe what answers on the local network.
                failures.push("источник недоступен".to_string());
                continue;
            }
        };
        if response.content_length().is_some_and(|n| n > crate::media::MAX_BYTES) {
            return err_resp(StatusCode::PAYLOAD_TOO_LARGE, "Вложение больше 100 МБ");
        }
        return match crate::media::store_stream(
            &body.id,
            &body.name,
            body.mime.as_deref(),
            via,
            response.bytes_stream(),
        )
        .await
        {
            Ok(meta) => Json(meta).into_response(),
            Err(e) => err_resp(StatusCode::BAD_GATEWAY, e.to_string()),
        };
    }
    err_resp(StatusCode::BAD_GATEWAY, format!("Не удалось забрать файл: {}", failures.join("; ")))
}

/// A paired client has no access to the host keychain, so the host hands out the relay address and a
/// five-minute signed upload ticket (never the relay secret) when the direct path to the phone failed.
async fn media_relay_ticket(State(st): State<Arc<AppState>>) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    let token = st.secrets.get("relay_auth_token").filter(|t| !t.is_empty());
    match (settings.cloud_relay_enabled && !settings.cloud_relay_url.is_empty(), token) {
        (true, Some(token)) => Json(serde_json::json!({
            "upload_url": format!("{}/media", settings.cloud_relay_url.trim_end_matches('/')),
            "token": crate::media::mint_relay_ticket(&token, crate::media::MAX_BYTES),
            "max_bytes": crate::media::MAX_BYTES,
        }))
        .into_response(),
        _ => err_resp(StatusCode::NOT_FOUND, "Облачный relay не настроен на хосте"),
    }
}

#[derive(Deserialize)]
struct MediaPutQuery {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    mime: Option<String>,
}

async fn media_put(Path(id): Path<String>, Query(query): Query<MediaPutQuery>, body: Body) -> Response {
    if !crate::media::valid_id(&id) {
        return err_resp(StatusCode::BAD_REQUEST, "Некорректный идентификатор вложения");
    }
    let name = query.name.unwrap_or_else(|| "file".into());
    match crate::media::store_stream(&id, &name, query.mime.as_deref(), "direct", body.into_data_stream()).await {
        Ok(meta) => Json(meta).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn media_get(Path(id): Path<String>) -> Response {
    match crate::media::read_bytes(&id).await {
        Ok((meta, bytes)) => Response::builder()
            .header(header::CONTENT_TYPE, meta.mime)
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
            .header(header::CONTENT_DISPOSITION, "attachment")
            .body(Body::from(bytes))
            .unwrap(),
        Err(_) => err_resp(StatusCode::NOT_FOUND, "Вложение не найдено"),
    }
}

// ---- Chats & OpenAI-Compatible API ----

async fn list_chats(State(st): State<Arc<AppState>>) -> Response {
    match st.db.list_chats() {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct CreateChatBody {
    title: String,
    #[serde(default)]
    model_id: Option<String>,
}

async fn create_chat(
    State(st): State<Arc<AppState>>,
    Json(body): Json<CreateChatBody>,
) -> Response {
    let now = chrono::Utc::now().timestamp_millis();
    let chat = ChatSession {
        pinned: false,
        id: uuid::Uuid::new_v4().to_string(),
        title: body.title,
        model_id: body.model_id,
        created_at_ms: now,
        updated_at_ms: now,
    };
    match st.db.upsert_chat(&chat) {
        Ok(()) => Json(chat).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct EditChatBody {
    title: Option<String>,
    pinned: Option<bool>,
}

async fn edit_chat(
    State(st): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<EditChatBody>,
) -> Response {
    let title = body.title.as_deref().map(str::trim);
    if title.is_some_and(|t| t.is_empty() || t.chars().count() > 160)
        || (title.is_none() && body.pinned.is_none()) {
        return err_resp(StatusCode::BAD_REQUEST, "Проверьте название и параметры чата");
    }
    match st.db.edit_chat(&id, title, body.pinned) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => err_resp(StatusCode::NOT_FOUND, "Чат не найден"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn delete_chat(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match st.db.delete_chat(&id) {
        Ok(()) => Json(serde_json::json!({ "deleted": true })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn list_chat_messages(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match st.db.list_messages(&id) {
        Ok(msgs) => Json(msgs).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct AppendMessageBody {
    role: String,
    content: String,
    #[serde(default)]
    model_id: Option<String>,
}

async fn append_chat_message(
    State(st): State<Arc<AppState>>,
    Path(chat_id): Path<String>,
    Json(body): Json<AppendMessageBody>,
) -> Response {
    let msg = ChatMessageRecord {
        id: uuid::Uuid::new_v4().to_string(),
        chat_id,
        role: body.role,
        content: body.content,
        model_id: body.model_id,
        created_at_ms: chrono::Utc::now().timestamp_millis(),
    };
    match st.db.add_message(&msg) {
        Ok(()) => Json(msg).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn list_jobs(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    Json(st.backends.scheduler.snapshot())
}

async fn cancel_job(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    if st.backends.scheduler.cancel(&id) {
        StatusCode::ACCEPTED.into_response()
    } else {
        err_resp(
            StatusCode::NOT_FOUND,
            "Задание уже завершено или не найдено",
        )
    }
}

// Keep the ticket through the last body chunk, including when the backend
// returns immediately with SSE headers. Dropping the body releases the slot.
pub(crate) fn scheduled_body(
    upstream: reqwest::Response,
    ticket: Ticket,
    sse: bool,
    meter: Option<cloud::metrics::Meter>,
) -> Body {
    let stream = futures_util::stream::unfold(
        Some((upstream.bytes_stream(), ticket, meter)),
        move |state| async move {
            let (mut stream, mut ticket, mut meter) = state?;
            tokio::select! {
                biased;
                err = ticket.cancelled() => {
                    let end = if sse {
                        Ok(bytes::Bytes::from_static(b"\n\ndata: {\"error\":{\"message\":\"cancelled\",\"code\":\"cancelled\"}}\n\ndata: [DONE]\n\n"))
                    } else {
                        Err(std::io::Error::other(err))
                    };
                    Some((end, None))
                }
                chunk = stream.next() => match chunk {
                    None=>{ if !sse {if let Some(m)=&mut meter {m.finish()}} None },
                    Some(Ok(bytes)) => {
                        if let Some(m)=&mut meter { m.push(&bytes,sse); }
                        ticket.progress(bytes.len());
                        Some((Ok(bytes), Some((stream, ticket,meter))))
                    }
                    Some(Err(e)) => Some((Err(std::io::Error::other(e)), None)),
                },
            }
        },
    );
    Body::from_stream(stream)
}

async fn openai_list_models(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let running = st.backends.list_running().await;
    let data: Vec<serde_json::Value> = running
        .into_iter()
        .map(|r| {
            serde_json::json!({
                "id": r.model_id,
                "object": "model",
                "owned_by": "vetro-ai",
                "display_name": r.model_name,
                "backend": r.backend
            })
        })
        .collect();
    Json(serde_json::json!({ "object": "list", "data": data }))
}

async fn openai_chat_completions(
    State(st): State<Arc<AppState>>,
    Json(req): Json<ChatCompletionRequest>,
) -> Response {
    // Разрешаем обращение как по model_id, так и к первой запущенной модели если model == "auto"
    let target_id = if req.model == "auto" || req.model.is_empty() {
        let running = st.backends.list_running().await;
        match running.iter().find(|m| !cloud::cloud_model(&m.model_id)) {
            Some(r) => r.model_id.clone(),
            None => {
                return err_resp(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Нет запущенной локальной модели. Перейдите в «Мои модели» и запустите модель.",
                );
            }
        }
    } else {
        req.model.clone()
    };

    match st.backends.forward_chat_request(&target_id, &req).await {
        Ok((upstream, ticket)) => {
            let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::OK);
            let content_type = upstream
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or(if req.stream {
                    "text/event-stream"
                } else {
                    "application/json"
                })
                .to_string();

            let body = scheduled_body(
                upstream,
                ticket,
                content_type.starts_with("text/event-stream"),
                if status.is_success() && cloud::cloud_model(&target_id) {
                    cloud::metrics::Meter::new(st.clone(), &target_id).await
                } else {
                    None
                },
            );
            Response::builder()
                .status(status)
                .header(header::CONTENT_TYPE, content_type)
                .body(body)
                .unwrap()
        }
        Err(e) => {
            let status = match e.downcast_ref::<JobError>() {
                Some(JobError::Full) => StatusCode::TOO_MANY_REQUESTS,
                Some(JobError::Cancelled | JobError::Busy) => StatusCode::CONFLICT,
                None => StatusCode::BAD_REQUEST,
            };
            err_resp(status, e.to_string())
        }
    }
}

// ---- Vetro Pipelines ----

async fn list_pipelines(State(st): State<Arc<AppState>>) -> Response {
    match st.db.list_pipelines() {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn save_pipeline(
    State(st): State<Arc<AppState>>,
    Json(graph): Json<PipelineGraph>,
) -> Response {
    let json = match serde_json::to_string(&graph) {
        Ok(j) => j,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let rec = PipelineRecord {
        id: graph.id.clone(),
        name: graph.name.clone(),
        description: graph.description.clone(),
        graph_json: json,
        updated_at_ms: chrono::Utc::now().timestamp_millis(),
    };
    match st.db.upsert_pipeline(&rec) {
        Ok(()) => Json(rec).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn delete_pipeline(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match st.db.delete_pipeline(&id) {
        Ok(()) => Json(serde_json::json!({ "deleted": true })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn validate_pipeline(Json(graph): Json<PipelineGraph>) -> impl IntoResponse {
    Json(compile_pipeline(&graph))
}

#[derive(Deserialize, Default)]
struct RunPipelineBody {
    #[serde(default)]
    inputs: HashMap<String, String>,
    #[serde(default)]
    graph: Option<PipelineGraph>,
}

async fn run_pipeline(
    State(st): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<RunPipelineBody>,
) -> Response {
    let graph = if let Some(g) = body.graph {
        g
    } else {
        match st.db.get_pipeline(&id) {
            Ok(Some(rec)) => match serde_json::from_str::<PipelineGraph>(&rec.graph_json) {
                Ok(g) => g,
                Err(e) => return err_resp(StatusCode::BAD_REQUEST, e.to_string()),
            },
            Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Пайплайн не найден"),
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    };

    let report = execute_pipeline(&graph, &body.inputs, &st.backends).await;
    Json(report).into_response()
}

// ---- Cloud GPU Manager ----

fn cloud_response<T: Serialize>(result: anyhow::Result<T>) -> Response {
    match result {
        Ok(data) => Json(data).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn probe_tpu(State(st): State<Arc<AppState>>, Json(q): Json<cloud::tpu::Probe>) -> Response {
    cloud_response(st.cloud.probe_tpu(&st, q).await)
}

async fn connect_tpu(State(st): State<Arc<AppState>>, Json(q): Json<Confirm>) -> Response {
    cloud_response(st.cloud.connect_tpu(&st, q).await)
}

async fn cloud_offers(State(st): State<Arc<AppState>>, Query(q): Query<Search>) -> Response {
    cloud_response(st.cloud.search(&st, q).await)
}

async fn list_cloud_sessions(State(st): State<Arc<AppState>>) -> Response {
    cloud_response(
        st.db.list_cloud_sessions().map(
            |sessions| serde_json::json!({"alerts":cloud::alerts(&sessions),"stats":st.cloud.current_stats(&st,&sessions),"sessions":sessions}),
        ),
    )
}

async fn start_cloud_session(
    State(st): State<Arc<AppState>>,
    Json(body): Json<Confirm>,
) -> Response {
    // Once submitted the create request must be reconciled even if the UI disconnects.
    cloud_response(
        tokio::spawn(async move { st.cloud.start(&st, body).await })
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("Проверьте состояние аренды"))),
    )
}

async fn extend_cloud_session(
    State(st): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<Extension>,
) -> Response {
    cloud_response(st.cloud.extend(&st, &id, body).await)
}

async fn stop_cloud_session(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    cloud_response(st.cloud.stop(&st, &id).await)
}

// ---- Stage 5 TPU Discovery & Google Colab BYO Provider + Watchdog ----

#[derive(Deserialize)]
struct TpuNodesQuery {
    project: String,
    zone: String,
}

async fn list_tpu_nodes(
    State(st): State<Arc<AppState>>,
    Query(q): Query<TpuNodesQuery>,
) -> Response {
    cloud_response(st.cloud.list_tpu_nodes(&st, &q.project, &q.zone).await)
}

async fn colab_status(State(st): State<Arc<AppState>>) -> Response {
    cloud_response(st.cloud.colab.fetch_status(&st).await)
}

#[derive(Deserialize)]
struct ColabRecommendQuery {
    #[serde(default = "default_colab_task")]
    task_kind: String,
    #[serde(default)]
    required_vram_gb: u32,
    #[serde(default)]
    preferred_tier: Option<String>,
}
fn default_colab_task() -> String {
    "light_inference".into()
}

async fn colab_recommend(Query(q): Query<ColabRecommendQuery>) -> impl IntoResponse {
    Json(cloud::colab::ColabController::recommend_tier(
        &q.task_kind,
        q.required_vram_gb,
        q.preferred_tier.as_deref(),
    ))
}

async fn colab_oauth_start(State(st): State<Arc<AppState>>) -> Response {
    cloud_response(st.cloud.colab.start_oauth(&st).await)
}

async fn colab_oauth_exchange(
    State(st): State<Arc<AppState>>,
    Json(body): Json<cloud::colab::ColabOAuthExchangeRequest>,
) -> Response {
    cloud_response(st.cloud.colab.exchange_oauth_code(&st, body).await)
}

async fn colab_start(
    State(st): State<Arc<AppState>>,
    Json(body): Json<cloud::colab::ColabStartRequest>,
) -> Response {
    let local = st.cloud.local;
    cloud_response(st.cloud.colab.start_session(&st, local, body).await)
}

// ---- Native Modules & Skills Switchboard ----

async fn modules_overview(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let settings = st.db.load_settings().unwrap_or_default();
    let graft = crate::graft_mod::detect_graft(None);
    let voice = crate::voice::detect_voice_status(&st.paths.engines_dir);
    let rag_sources = st
        .db
        .with_conn(crate::rag::list_sources)
        .unwrap_or_default()
        .len();
    let mcp_servers = st
        .db
        .with_conn(crate::mcp::list_servers)
        .unwrap_or_default()
        .len();
    let kv_snapshots = st
        .db
        .with_conn(crate::kv_cache::list_snapshots)
        .unwrap_or_default()
        .len();

    Json(serde_json::json!({
        "graft": {
            "enabled": settings.module_graft_enabled,
            "status": graft,
        },
        "rag": {
            "enabled": settings.module_rag_enabled,
            "sources_count": rag_sources,
            "engine": "sqlite_fts5_vector_local_reranker",
        },
        "web_search": {
            "enabled": settings.module_web_search_enabled,
            "searxng_configured": !settings.searxng_url.trim().is_empty(),
        },
        "mcp": {
            "enabled": settings.module_mcp_enabled,
            "servers_count": mcp_servers,
        },
        "kv_cache": {
            "enabled": settings.module_kv_cache_enabled,
            "snapshots_count": kv_snapshots,
        },
        "voice": {
            "enabled": settings.module_voice_enabled,
            "status": voice,
        },
    }))
}

async fn graft_status() -> impl IntoResponse {
    Json(crate::graft_mod::detect_graft(None))
}

#[derive(Deserialize)]
struct GraftQueryBody {
    query: String,
    #[serde(default)]
    repo_path: Option<String>,
    #[serde(default = "default_graft_limit")]
    limit: usize,
}
fn default_graft_limit() -> usize {
    12
}

async fn graft_query(State(st): State<Arc<AppState>>, Json(body): Json<GraftQueryBody>) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    if !settings.module_graft_enabled {
        return err_resp(StatusCode::FORBIDDEN, "Модуль Graft выключен в Настройках");
    }
    let hint = body.repo_path.as_deref().map(std::path::Path::new);
    match crate::graft_mod::query_graft(hint, &body.query, body.limit) {
        Ok(res) => Json(res).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize, Default)]
struct GraftRefreshBody {
    #[serde(default)]
    repo_path: Option<String>,
}

async fn graft_refresh(
    State(st): State<Arc<AppState>>,
    Json(body): Json<GraftRefreshBody>,
) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    if !settings.module_graft_enabled {
        return err_resp(StatusCode::FORBIDDEN, "Модуль Graft выключен в Настройках");
    }
    let path_opt = body.repo_path.map(PathBuf::from);
    let res = tokio::task::spawn_blocking(move || {
        crate::graft_mod::refresh_graft_cli(path_opt.as_deref())
    })
    .await;
    match res {
        Ok(Ok(out)) => Json(serde_json::json!({ "ok": true, "output": out })).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

// ---- Local RAG + Reranker ----

async fn rag_list_sources(State(st): State<Arc<AppState>>) -> Response {
    match st.db.with_conn(crate::rag::list_sources) {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct RagIndexBody {
    path: String,
    #[serde(default)]
    name: Option<String>,
}

async fn rag_index_path(
    State(st): State<Arc<AppState>>,
    Json(body): Json<RagIndexBody>,
) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    if !settings.module_rag_enabled {
        return err_resp(StatusCode::FORBIDDEN, "Локальный RAG выключен в Настройках");
    }
    let st_bg = st.clone();
    let res = tokio::task::spawn_blocking(move || {
        st_bg
            .db
            .with_conn_mut(|c| crate::rag::index_path(c, &body.path, body.name.as_deref()))
    })
    .await;
    match res {
        Ok(Ok(src)) => Json(src).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn rag_delete_source(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match st.db.with_conn(|c| crate::rag::delete_source(c, &id)) {
        Ok(deleted) => Json(serde_json::json!({ "deleted": deleted })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct RagSearchBody {
    query: String,
    #[serde(default = "default_rag_top_k")]
    top_k: usize,
    #[serde(default)]
    source_id: Option<String>,
}
fn default_rag_top_k() -> usize {
    6
}

async fn rag_search(State(st): State<Arc<AppState>>, Json(body): Json<RagSearchBody>) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    if !settings.module_rag_enabled {
        return err_resp(StatusCode::FORBIDDEN, "Локальный RAG выключен в Настройках");
    }
    match st.db.with_conn(|c| {
        crate::rag::hybrid_search(c, &body.query, body.top_k, body.source_id.as_deref())
    }) {
        Ok(res) => Json(res).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

// ---- Web Search / Fetch ----

#[derive(Deserialize)]
struct WebSearchBody {
    query: String,
    #[serde(default = "default_web_limit")]
    limit: usize,
}
fn default_web_limit() -> usize {
    6
}

async fn web_search_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<WebSearchBody>,
) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    if !settings.module_web_search_enabled {
        return err_resp(
            StatusCode::FORBIDDEN,
            "Встроенный Web Search / Fetch выключен в Настройках",
        );
    }
    let searx = (!settings.searxng_url.trim().is_empty()).then_some(settings.searxng_url.as_str());
    match crate::webfetch::web_search(&st.http, &body.query, searx, body.limit).await {
        Ok(res) => Json(res).into_response(),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e.to_string()),
    }
}

#[derive(Deserialize)]
struct WebFetchBody {
    url: String,
    #[serde(default)]
    allow_localhost: bool,
}

async fn web_fetch_handler(
    State(st): State<Arc<AppState>>,
    Json(body): Json<WebFetchBody>,
) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    if !settings.module_web_search_enabled {
        return err_resp(
            StatusCode::FORBIDDEN,
            "Встроенный Web Search / Fetch выключен в Настройках",
        );
    }
    match crate::webfetch::fetch_page(&st.http, &body.url, body.allow_localhost).await {
        Ok(res) => Json(res).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

// ---- Built-in MCP Server Manager ----

async fn mcp_presets() -> impl IntoResponse {
    Json(crate::mcp::curated_presets())
}

async fn mcp_list_servers(State(st): State<Arc<AppState>>) -> Response {
    match st.db.with_conn(crate::mcp::list_servers) {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn mcp_upsert_server(
    State(st): State<Arc<AppState>>,
    Json(mut rec): Json<crate::mcp::McpServerRecord>,
) -> Response {
    if rec.id.trim().is_empty() {
        rec.id = uuid::Uuid::new_v4().to_string();
    }
    if rec.created_at_ms == 0 {
        rec.created_at_ms = chrono::Utc::now().timestamp_millis();
    }
    match st.db.with_conn(|c| crate::mcp::upsert_server(c, &rec)) {
        Ok(()) => Json(rec).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn mcp_delete_server(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match st.db.with_conn(|c| crate::mcp::delete_server(c, &id)) {
        Ok(deleted) => Json(serde_json::json!({ "deleted": deleted })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn mcp_discover_tools(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    if !settings.module_mcp_enabled {
        return err_resp(StatusCode::FORBIDDEN, "Менеджер MCP выключен в Настройках");
    }
    let srv = match st.db.with_conn(|c| crate::mcp::get_server(c, &id)) {
        Ok(Some(s)) => s,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "MCP-сервер не найден"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    match crate::mcp::discover_tools(&st.http, &srv).await {
        Ok(tools) => Json(tools).into_response(),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e.to_string()),
    }
}

#[derive(Deserialize)]
struct McpCallBody {
    tool_name: String,
    #[serde(default)]
    arguments: serde_json::Value,
    #[serde(default)]
    confirmed_by_user: bool,
}

async fn mcp_call_tool(
    State(st): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<McpCallBody>,
) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    if !settings.module_mcp_enabled {
        return err_resp(StatusCode::FORBIDDEN, "Менеджер MCP выключен в Настройках");
    }
    let srv = match st.db.with_conn(|c| crate::mcp::get_server(c, &id)) {
        Ok(Some(s)) => s,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "MCP-сервер не найден"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    match crate::mcp::call_tool(
        &st.http,
        &srv,
        &body.tool_name,
        body.arguments,
        body.confirmed_by_user,
    )
    .await
    {
        Ok(res) => Json(res).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

// ---- Prompt Caching / KV-Cache Snapshots ----

async fn kv_list_snapshots(State(st): State<Arc<AppState>>) -> Response {
    match st.db.with_conn(crate::kv_cache::list_snapshots) {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct KvSaveBody {
    model_id: String,
    #[serde(default)]
    chat_id: Option<String>,
    #[serde(default)]
    name: String,
}

async fn kv_save_snapshot(
    State(st): State<Arc<AppState>>,
    Json(body): Json<KvSaveBody>,
) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    if !settings.module_kv_cache_enabled {
        return err_resp(StatusCode::FORBIDDEN, "Prompt Caching / KV-снимки выключены в Настройках");
    }
    let Some(running) = st.backends.get_running(&body.model_id).await else {
        return err_resp(StatusCode::BAD_REQUEST, "Указанная модель сейчас не запущена");
    };
    match crate::kv_cache::save_slot_snapshot(
        &st.http,
        &running.endpoint_url,
        &st.paths.kv_snapshots_dir,
        &body.model_id,
        body.chat_id,
        &body.name,
    )
    .await
    {
        Ok(snap) => {
            if let Err(e) = st.db.with_conn(|c| crate::kv_cache::insert_snapshot(c, &snap)) {
                return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
            }
            Json(snap).into_response()
        }
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn kv_restore_snapshot(
    State(st): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    if !settings.module_kv_cache_enabled {
        return err_resp(StatusCode::FORBIDDEN, "Prompt Caching / KV-снимки выключены в Настройках");
    }
    let snap = match st.db.with_conn(crate::kv_cache::list_snapshots) {
        Ok(list) => match list.into_iter().find(|s| s.id == id) {
            Some(s) => s,
            None => return err_resp(StatusCode::NOT_FOUND, "KV-снимок не найден"),
        },
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let Some(running) = st.backends.get_running(&snap.model_id).await else {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Запустите модель этого снимка перед восстановлением KV-кэша",
        );
    };
    match crate::kv_cache::restore_slot_snapshot(&st.http, &running.endpoint_url, &snap).await {
        Ok(res) => Json(res).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn kv_delete_snapshot(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match st
        .db
        .with_conn(|c| crate::kv_cache::delete_snapshot(c, &st.paths.kv_snapshots_dir, &id))
    {
        Ok(deleted) => Json(serde_json::json!({ "deleted": deleted })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

// ---- Voice Loop (ASR + TTS, Lazy Install) ----

async fn voice_status(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    Json(crate::voice::detect_voice_status(&st.paths.engines_dir))
}

#[derive(Deserialize)]
struct VoiceInstallBody {
    component: String, // "asr" | "tts"
}

async fn voice_install(
    State(st): State<Arc<AppState>>,
    Json(body): Json<VoiceInstallBody>,
) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    if !settings.module_voice_enabled {
        return err_resp(StatusCode::FORBIDDEN, "Голосовой контур выключен в Настройках");
    }
    let engines = st.paths.engines_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        crate::voice::lazy_install_component(&engines, &body.component)
    })
    .await;
    match res {
        Ok(Ok(msg)) => Json(serde_json::json!({ "ok": true, "message": msg })).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct VoiceTranscribeBody {
    audio_wav_b64: String,
    #[serde(default)]
    language: Option<String>,
}

async fn voice_transcribe(
    State(st): State<Arc<AppState>>,
    Json(body): Json<VoiceTranscribeBody>,
) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    if !settings.module_voice_enabled {
        return err_resp(StatusCode::FORBIDDEN, "Голосовой контур выключен в Настройках");
    }
    let engines = st.paths.engines_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        crate::voice::transcribe_wav_b64(&engines, &body.audio_wav_b64, body.language.as_deref())
    })
    .await;
    match res {
        Ok(Ok(out)) => Json(out).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct VoiceSpeakBody {
    text: String,
    #[serde(default)]
    play_locally: bool,
}

async fn voice_speak(
    State(st): State<Arc<AppState>>,
    Json(body): Json<VoiceSpeakBody>,
) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    if !settings.module_voice_enabled {
        return err_resp(StatusCode::FORBIDDEN, "Голосовой контур выключен в Настройках");
    }
    let engines = st.paths.engines_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        crate::voice::synthesize_speech(&engines, &body.text, body.play_locally)
    })
    .await;
    match res {
        Ok(Ok(out)) => Json(out).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

// ---- Pairing & Network Diagnostics ----

async fn create_pairing_qr(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let settings = st.db.load_settings().unwrap_or_default();
    if settings.lan_remote_enabled {
        sync_lan_listener(&st, true).await;
    }
    Json(st.pairing.generate_qr(st.bind_port, &settings))
}

#[derive(Deserialize)]
struct CompletePairingBody {
    one_time_token: String,
    app_name: String,
    device_name: String,
    public_key_b64: String,
    #[serde(default)]
    scopes: Vec<String>,
}

async fn complete_pairing(
    State(st): State<Arc<AppState>>,
    Json(body): Json<CompletePairingBody>,
) -> Response {
    if !st.pairing.consume_token(&body.one_time_token) {
        return err_resp(
            StatusCode::UNAUTHORIZED,
            "Одноразовый QR-токен недействителен или просрочен",
        );
    }
    let now = chrono::Utc::now().timestamp_millis();
    let scopes = if body.scopes.is_empty() {
        vec!["inference:chat".into(), "models:read".into()]
    } else {
        body.scopes
    };
    let client = PairedClientRecord {
        id: uuid::Uuid::new_v4().to_string(),
        app_name: body.app_name,
        device_name: body.device_name,
        public_key_b64: body.public_key_b64,
        scopes,
        created_at_ms: now,
        last_seen_ms: now,
        revoked: false,
    };
    let (access_token, token_hash) = PairingManager::new_access_token();
    match st.db.insert_paired_client(&client).and_then(|_| st.db.set_client_token_hash(&client.id, &token_hash)) {
        Ok(()) => {
            // The token is shown exactly once, in this response.
            let mut out = serde_json::to_value(&client).unwrap_or_default();
            out["access_token"] = access_token.into();
            Json(out).into_response()
        }
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn list_paired_clients(State(st): State<Arc<AppState>>) -> Response {
    match st.db.list_paired_clients() {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn revoke_paired_client(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match st.db.revoke_paired_client(&id) {
        Ok(()) => Json(serde_json::json!({ "revoked": true, "id": id })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn network_diagnostics(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let settings = st.db.load_settings().unwrap_or_default();
    Json(st.pairing.network_diagnostics(st.bind_port, &settings))
}

// ---- Unified Update System ----

async fn updates_status(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let settings = st.db.load_settings().unwrap_or_default();
    let backends = st.backends.detect_backends();
    let llama_ver = backends
        .iter()
        .find(|b| b.id == "llama_cpp")
        .and_then(|b| b.version.clone());
    let localai_ver = backends
        .iter()
        .find(|b| b.id == "localai")
        .and_then(|b| b.version.clone());
    Json(default_update_statuses(
        llama_ver,
        localai_ver,
        settings.auto_update_engines,
        settings.auto_update_models_require_confirm,
    ))
}

// ---- WebSocket live stream ----

async fn ws_handler(ws: WebSocketUpgrade, State(st): State<Arc<AppState>>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, st))
}

async fn handle_ws(mut socket: WebSocket, st: Arc<AppState>) {
    let mut rx = st.events_tx.subscribe();
    let initial = st.hardware.read().unwrap().clone();
    if let Ok(txt) = serde_json::to_string(&HostEvent::HardwareTick { snapshot: initial }) {
        let _ = socket.send(Message::Text(txt.into())).await;
    }
    while let Ok(evt) = rx.recv().await {
        if let Ok(txt) = serde_json::to_string(&evt) {
            if socket.send(Message::Text(txt.into())).await.is_err() {
                break;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Cloudflare relay (bring-your-own account)
// ---------------------------------------------------------------------------------------------

fn this_machine_only(addr: &SocketAddr, headers: &axum::http::HeaderMap) -> Option<Response> {
    let proxied = ["cf-connecting-ip", "x-forwarded-for", "forwarded"].iter().any(|h| headers.contains_key(*h));
    if proxied || !addr.ip().to_canonical().is_loopback() {
        return Some(err_resp(StatusCode::FORBIDDEN, "Cloudflare подключается только на самом хосте"));
    }
    None
}

async fn cloudflare_status(State(st): State<Arc<AppState>>) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    Json(serde_json::json!({
        "connected": settings.cloud_relay_enabled && !settings.cloud_relay_url.is_empty() && st.secrets.get("relay_auth_token").is_some(),
        "url": settings.cloud_relay_url,
        "has_api_token": st.secrets.get("cloudflare_api_token").is_some(),
        "account_id": st.secrets.get("cloudflare_account_id").unwrap_or_default(),
    }))
    .into_response()
}

#[derive(Deserialize)]
struct CloudflareDeployBody {
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    api_token: Option<String>,
    #[serde(default)]
    worker_name: Option<String>,
    /// Keep the token in the host keychain for a later redeploy or removal.
    #[serde(default)]
    remember_token: bool,
}

async fn cloudflare_deploy(
    State(st): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
    Json(body): Json<CloudflareDeployBody>,
) -> Response {
    if let Some(refusal) = this_machine_only(&addr, &headers) {
        return refusal;
    }
    let account = body.account_id.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
        .or_else(|| st.secrets.get("cloudflare_account_id"));
    let token = body.api_token.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
        .or_else(|| st.secrets.get("cloudflare_api_token"));
    let (Some(account), Some(token)) = (account, token) else {
        return err_resp(StatusCode::BAD_REQUEST, "Укажите Account ID и API-токен Cloudflare");
    };
    let worker = body.worker_name.filter(|v| !v.trim().is_empty()).unwrap_or_else(|| crate::cloudflare::DEFAULT_WORKER_NAME.into());
    let reuse = st.secrets.get("relay_auth_token");
    match crate::cloudflare::deploy(&st.http, &account, &token, &worker, reuse).await {
        Ok(done) => {
            let saved = (|| -> anyhow::Result<()> {
                st.secrets.set("relay_auth_token", &done.relay_secret)?;
                st.secrets.set("cloudflare_account_id", &account)?;
                if body.remember_token {
                    st.secrets.set("cloudflare_api_token", &token)?;
                }
                let mut settings = st.db.load_settings()?;
                settings.cloud_relay_enabled = true;
                settings.cloud_relay_url = done.url.clone();
                st.db.save_settings(&settings)
            })();
            match saved {
                Ok(()) => Json(serde_json::json!({ "url": done.url, "redeployed": done.redeployed })).into_response(),
                Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Worker развёрнут, но настройки не сохранены: {e}")),
            }
        }
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e.to_string()),
    }
}

async fn cloudflare_remove(
    State(st): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
) -> Response {
    if let Some(refusal) = this_machine_only(&addr, &headers) {
        return refusal;
    }
    // Remote removal needs the token again; without it only the local link is cut.
    let remote = match (st.secrets.get("cloudflare_account_id"), st.secrets.get("cloudflare_api_token")) {
        (Some(account), Some(token)) => {
            Some(crate::cloudflare::remove(&st.http, &account, &token, crate::cloudflare::DEFAULT_WORKER_NAME).await)
        }
        _ => None,
    };
    let _ = st.secrets.delete("relay_auth_token");
    let _ = st.secrets.delete("cloudflare_api_token");
    let _ = st.secrets.delete("cloudflare_account_id");
    if let Ok(mut settings) = st.db.load_settings() {
        settings.cloud_relay_enabled = false;
        settings.cloud_relay_url.clear();
        let _ = st.db.save_settings(&settings);
    }
    match remote {
        Some(Err(e)) => err_resp(StatusCode::BAD_GATEWAY, format!("Связь удалена на хосте, но Worker в Cloudflare остался: {e}")),
        Some(Ok(())) => Json(serde_json::json!({ "removed_remote": true })).into_response(),
        None => Json(serde_json::json!({ "removed_remote": false })).into_response(),
    }
}

/// Dry run of what `start` would do: the advisor's verdict and the exact extra llama-server arguments,
/// without loading anything.
async fn model_launch_plan(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let model = match st.db.get_model(&id) {
        Ok(Some(m)) => m,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Модель не найдена"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let settings = st.db.load_settings().unwrap_or_default();
    let data_dir = st.paths.data_dir.clone();
    let Ok(hw) = tokio::task::spawn_blocking(move || probe_hardware(&data_dir)).await else {
        return err_resp(StatusCode::SERVICE_UNAVAILABLE, "Не удалось измерить свободную память");
    };
    let mut spec = ModelSpec {
        name: model.display_name.clone(),
        task: model.task.clone(),
        format: model.format.clone(),
        quantization: model.quantization.clone().unwrap_or_else(|| "Q4_K_M".into()),
        weights_size_bytes: Some(model.size_bytes),
        params_billion: model.params_billion,
        is_moe: false,
        active_params_billion: None,
        context_length: model.context_length.unwrap_or(8192),
        block_count: None,
    };
    crate::launch::apply_traits(&mut spec, std::path::Path::new(&model.local_path));
    let advice = evaluate_installed(&spec, &hw, &settings);
    let bin = crate::backends::llamacpp::find_llama_server_binary();
    let caps = bin.as_deref().map(crate::launch::probe_caps).unwrap_or_default();
    let plan = crate::launch::plan(std::path::Path::new(&model.local_path), &advice, caps);
    Json(serde_json::json!({
        "model": model.display_name,
        "binary": bin.map(|b| b.to_string_lossy().into_owned()),
        "caps": caps,
        "settings": {
            "profile": settings.profile,
            "kv_cache_quant": settings.kv_cache_quant,
            "manual_gpu_layers": settings.manual_gpu_layers,
        },
        "spec": { "params_b": spec.params_billion, "active_params_b": spec.active_params_billion, "is_moe": spec.is_moe, "block_count": spec.block_count },
        "advice": advice,
        "plan": plan,
    }))
    .into_response()
}
