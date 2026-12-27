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
    BudgetWarning {
        key_id: String,
        daily_warning: bool,
        monthly_warning: bool,
        currency: String,
    },
}

pub struct AppState {
    pub(crate) gateway: local_mcp::Gateway,
    pub voice: crate::voice::dictation::Runtime,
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
    pub remote: crate::remote::RemoteAccess,
    pub agent: crate::agent::AgentHub,
    pub mcp: crate::mcp::McpPool,
    pub sites: crate::sites::Sites,
    pub engine_install: Mutex<EngineInstall>,
    pub inference: crate::inference::InferenceHub,
}

/// Progress of the engine build being downloaded, if any.
#[derive(Debug, Clone, Default, Serialize)]
pub struct EngineInstall {
    pub variant: String,
    pub model_id: Option<String>,
    /// What is happening now, in words.
    pub stage: String,
    /// idle | downloading | ready | failed
    pub status: String,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub error: Option<String>,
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

mod agent_key;
mod agent_mcp;
pub(crate) mod local_mcp;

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
        .route("/api/v1/models/{id}/engine", get(model_engine))
        .route("/api/v1/engines", get(engine_catalog))
        .route("/api/v1/engines/install", get(engine_install_status).post(install_engine))
        .route("/api/v1/host/browse", get(browse_host))
        .route("/api/v1/disks", get(list_disks).put(choose_disk))
        .route("/api/v1/messages/{id}/check", post(check_item))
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
        .route("/api/v1/projects", get(crate::projects::list).post(crate::projects::create))
        .route("/api/v1/projects/attach", post(crate::projects::attach))
        .route("/api/v1/canvas/preview", post(crate::canvas::preview))
        .route("/api/v1/history/delta", get(history_delta))
        .route("/api/v1/chats", get(list_chats).post(create_chat))
        .route("/api/v1/chats/{id}", delete(delete_chat).patch(edit_chat))
        .route(
            "/api/v1/chats/{id}/messages",
            get(list_chat_messages).post(append_chat_message),
        )
        .route("/api/v1/chats/{chat_id}/revision", post(commit_chat_revision))
        .route("/api/v1/chats/{chat_id}/branch", post(switch_chat_branch))
        .route("/api/v1/chats/{chat_id}/branch/open", post(open_history_branch))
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
        .route("/api/v1/mcp/status", get(mcp_status))
        .route("/api/v1/mcp/servers", get(mcp_list_servers).post(mcp_upsert_server))
        .route("/api/v1/mcp/servers/{id}", delete(mcp_delete_server))
        .route("/api/v1/mcp/servers/{id}/discover", post(mcp_discover_tools))
        .route("/api/v1/mcp/servers/{id}/call", post(mcp_call_tool))
        .route("/api/v1/tools/binaries", get(list_native_binaries))
        .route("/api/v1/tools/binaries/{id}/install", post(install_native_binary))
        .route("/api/v1/tools/binaries/{id}", delete(uninstall_native_binary))
        .route("/api/v1/skills", get(list_skills))
        .route("/api/v1/kv/snapshots", get(kv_list_snapshots))
        .route("/api/v1/kv/snapshots/save", post(kv_save_snapshot))
        .route("/api/v1/kv/snapshots/{id}/restore", post(kv_restore_snapshot))
        .route("/api/v1/kv/snapshots/{id}", delete(kv_delete_snapshot))
        .route("/api/v1/voice/status", get(voice_status))
        .route("/api/v1/voice/dictionary", get(voice_dictionary).put(save_voice_dictionary))
        .route("/api/v1/voice/download", post(voice_download))
        .route("/api/v1/voice/prepare", post(voice_prepare))
        .route("/api/v1/voice/cancel", post(voice_cancel))
        .route("/voice/status", get(voice_status))
        .route("/voice/download", post(voice_download))
        .route("/voice/prepare", post(voice_prepare))
        .route("/voice/cancel", post(voice_cancel))
        .route("/voice/transcribe", post(voice_transcribe))
        .route("/api/v1/voice/install", post(voice_install))
        .route("/api/v1/voice/transcribe", post(voice_transcribe))
        .route("/api/v1/voice/speak", post(voice_speak))
        // Pairing, External Apps & Network Diagnostics
        .route("/api/v1/pairing/qr", post(create_pairing_qr))
        .route("/api/v1/pairing/complete", post(complete_pairing))
        .route("/api/v1/pairing/clients", get(list_paired_clients))
        .route("/api/v1/pairing/clients/{id}", delete(revoke_paired_client))
        .route("/api/v1/network/diagnostics", get(network_diagnostics))
        // Remote access: iroh P2P + Cloudflare relay + LAN, set up on the host before the app opens
        .route("/api/v1/remote/status", get(remote_status))
        .route("/api/v1/remote/selftest", post(remote_selftest))
        .route("/api/v1/cloudflare/oauth/start", post(cloudflare_oauth_start))
        .route("/api/v1/cloudflare/oauth/callback", get(cloudflare_oauth_callback))
        .route("/api/v1/host/stop", post(stop_host))
        // Unified Update System (Vetro Collection principles)
        .route("/api/v1/updates/status", get(updates_status))
        // Live WebSocket stream
        .route("/api/v1/ws", get(ws_handler))
        .merge(local_mcp::routes())
        .merge(agent_key::routes())
        .merge(agent_mcp::routes())
        .merge(crate::providers::routes())
        .merge(crate::budgets::routes())
        .merge(crate::timers::routes())
        .merge(crate::trust::routes())
        .merge(crate::workspaces::routes())
        .merge(crate::inference::routes())
        .merge(crate::apps::routes())
        .merge(crate::agent::routes())
        .merge(crate::generation::routes())
        .merge(crate::sites::routes())
        .merge(crate::vca::routes())
        .layer(middleware::from_fn_with_state(state.clone(), require_client))
        .with_state(state)
}

pub(crate) fn is_local_request(addr: &SocketAddr, headers: &axum::http::HeaderMap) -> bool {
    let proxied = [
        "cf-connecting-ip",
        "cf-ray",
        "x-forwarded-for",
        "x-forwarded-host",
        "x-real-ip",
        "forwarded",
    ]
    .iter()
    .any(|h| headers.contains_key(*h));
    !proxied && addr.ip().to_canonical().is_loopback()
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
    let local = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|c| is_local_request(&c.0, req.headers()));
    if !local && matches!(path.as_str(), "/api/v1/trust/enrollment-code" | "/api/v1/trust/disable") {
        return err_resp(
            StatusCode::FORBIDDEN,
            "Управление кодами привязки и выключение защищённого режима доступны только на самом хосте",
        );
    }
    if !local && path == "/api/v1/projects/attach" {
        return err_resp(StatusCode::FORBIDDEN, "Добавить существующую папку можно только на хосте");
    }
    if !local && (path.starts_with("/mcp") || path.starts_with("/api/v1/local-mcp")) {
        return err_resp(StatusCode::FORBIDDEN, "Локальный MCP доступен только на хосте");
    }
    if !local && path == "/api/v1/agent-key" {
        return err_resp(StatusCode::FORBIDDEN, "Ключом агента управляют только на самом хосте");
    }
    if !local && path.starts_with("/api/v1/mcp/") && req.method() != axum::http::Method::GET {
        return err_resp(StatusCode::FORBIDDEN, "MCP-серверами управляет только хост");
    }
    if !local
        && path.starts_with("/api/v1/tools/binaries/")
        && req.method() != axum::http::Method::GET
    {
        return err_resp(
            StatusCode::FORBIDDEN,
            "Установка и удаление нативных бинарников доступны только на хосте",
        );
    }
    if local {
        // The host fetches pages and files for whoever asks. Such a request comes from this computer without
        // a key, so it must not count as a program on it: that would hand the asker all that only this PC may do.
        if req.headers().get(header::USER_AGENT).and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with(crate::updater::SELF_AGENT)) {
            return err_resp(StatusCode::FORBIDDEN, "Хост не открывает собственный API по чужой просьбе");
        }
        // A browser on this computer, the agent's own included, names itself with these headers on every request,
        // redirects too. Only the page Cloudflare sends the user back to is meant for one. Plain programs send
        // neither (Node's fetch sends Sec-Fetch-Mode alone).
        if path != "/api/v1/cloudflare/oauth/callback"
            && (req.headers().contains_key("sec-fetch-site") || req.headers().contains_key("sec-fetch-dest"))
        {
            return err_resp(StatusCode::FORBIDDEN, "Запрос из браузера или с чужим адресом отклонён");
        }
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
    }
    // An agent key narrows what its bearer may do wherever the request comes from, this computer included.
    let agent = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ")).map(str::trim)
        .filter(|t| t.starts_with(agent_key::PREFIX));
    if let Some(token) = agent {
        return match agent_key::admit(&st, token, local, req.method(), &path) {
            Ok(()) => next.run(req).await,
            Err((status, why)) => err_resp(status, why),
        };
    }
    if local {
        if !path.starts_with("/mcp") && req.headers().get(header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok()).is_some_and(|v| v.starts_with("Bearer vmcp_")) {
            return err_resp(StatusCode::FORBIDDEN, "Ключ MCP действует только на /mcp");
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
    let client = token
        .map(PairingManager::token_hash)
        .and_then(|hash| st.db.authenticate_client(&hash).ok().flatten());
    let Some(client) = client else {
        return err_resp(StatusCode::UNAUTHORIZED, "Устройство не сопряжено с этим хостом. Отсканируйте QR-код на ПК");
    };
    // A Vetro Collection phone paired to have books narrated, not to use this PC.
    match st.db.client_scopes(&client) {
        Ok(scopes) if !scopes.iter().any(|s| s == crate::vca::SCOPE) => next.run(req).await,
        Ok(_) if path.starts_with("/api/v1/vca/") => next.run(req).await,
        _ => err_resp(StatusCode::FORBIDDEN, "Это подключение открывает только озвучку книг"),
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
        "host_id": st.pairing.host_id(),
        "pid": std::process::id(),
        "version": crate::updater::APP_VERSION,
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

async fn put_settings(State(st): State<Arc<AppState>>, Json(mut settings): Json<AppSettings>) -> Response {
    let before = st.db.load_settings().unwrap_or_default();
    // The relay is owned by the /cloudflare endpoints. A client sends back the whole settings object it read earlier,
    // and a copy read before the relay was deployed would otherwise erase it. It also keeps a paired phone from
    // pointing the host's relay token somewhere else.
    settings.cloud_relay_enabled = before.cloud_relay_enabled;
    settings.cloud_relay_url = before.cloud_relay_url.clone();
    // Owned by /disks: a client that saves settings it read earlier must not move the downloads back.
    settings.download_disk = before.download_disk.clone();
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

/// Keys that make up the host's own identity and remote-access setup. A paired phone may use the host but must not
/// be able to swap these out.
const HOST_ONLY_SECRETS: &[&str] = &[
    "relay_auth_token",
    "relay_e2e_key",
    "iroh_secret_key",
    "cloudflare_api_token",
    "cloudflare_account_id",
    "cloudflare_oauth_client_id",
    "cloudflare_oauth_refresh",
    "mcp_vault_key",
    "agent_api_key",
];

fn host_only_secret_refusal(key: &str, addr: &SocketAddr, headers: &axum::http::HeaderMap) -> Option<Response> {
    if !HOST_ONLY_SECRETS.contains(&key) {
        return None;
    }
    let proxied = ["cf-connecting-ip", "x-forwarded-for", "forwarded"].iter().any(|h| headers.contains_key(*h));
    if proxied || !addr.ip().to_canonical().is_loopback() {
        return Some(err_resp(StatusCode::FORBIDDEN, "Этот ключ меняется только на самом хосте"));
    }
    None
}

async fn put_secret(
    State(st): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
    Path(key): Path<String>,
    Json(body): Json<PutSecretBody>,
) -> Response {
    if let Some(refusal) = host_only_secret_refusal(&key, &addr, &headers) {
        return refusal;
    }
    let _guard = if matches!(
        key.as_str(),
        "vast_api_key" | "runpod_api_key" | "gcp_tpu_token"
    ) {
        // Saving a key is open to a paired phone and to a host with LAN access; renting with it is not (cloud.rs).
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
        Ok(()) => {
            if key == "relay_auth_token" {
                crate::remote::restart_cf(&st).await;
            }
            Json(serde_json::json!({ "ok": true, "key": key })).into_response()
        }
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn delete_secret(
    State(st): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
    Path(key): Path<String>,
) -> Response {
    if let Some(refusal) = host_only_secret_refusal(&key, &addr, &headers) {
        return refusal;
    }
    let _guard = if matches!(
        key.as_str(),
        "vast_api_key" | "runpod_api_key" | "gcp_tpu_token"
    ) {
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
    let hw = latest_hw(&st).await;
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
    let hw = latest_hw(&st).await;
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
    let hw = latest_hw(&st).await;
    let settings = st.db.load_settings().unwrap_or_default();
    Json(crate::engines::refine_advice(evaluate_model(&spec, &hw, &settings), &spec, &hw))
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
    /// Answer at once and report hashing progress in the downloads list. The record's id becomes the model's id.
    #[serde(default)]
    background: bool,
}

async fn import_local_model(
    State(st): State<Arc<AppState>>,
    Json(body): Json<ImportModelBody>,
) -> Response {
    if !body.background {
        let id = uuid::Uuid::new_v4().to_string();
        return match import_file(&st, body, id, |_| {}).await {
            Ok(model) => Json(model).into_response(),
            Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
        };
    }
    let size = match std::fs::metadata(&body.path) {
        Ok(m) if m.is_file() => m.len(),
        _ => return err_resp(StatusCode::NOT_FOUND, "Такого файла нет на компьютере"),
    };
    let now = chrono::Utc::now().timestamp_millis();
    let filename = std::path::Path::new(&body.path).file_name().and_then(|n| n.to_str()).unwrap_or("model").to_string();
    let rec = DownloadRecord {
        id: uuid::Uuid::new_v4().to_string(),
        model_name: body.display_name.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| filename.trim_end_matches(".gguf").to_string()),
        hf_repo_id: String::new(),
        filename,
        url: String::new(),
        expected_sha256: None,
        total_bytes: size,
        downloaded_bytes: 0,
        speed_bps: 0,
        status: "verifying".into(),
        error_message: None,
        created_at_ms: now,
        updated_at_ms: now,
    };
    if let Err(e) = st.db.upsert_download(&rec) {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    let mut progress = rec.clone();
    let reply = rec.clone();
    tokio::spawn(async move {
        let live = st.clone();
        let started = std::time::Instant::now();
        let mut last = started;
        let mut tick = rec.clone();
        let result = import_file(&st, body, rec.id.clone(), move |done| {
            if last.elapsed().as_millis() < 500 { return }
            last = std::time::Instant::now();
            tick.downloaded_bytes = done;
            tick.speed_bps = (done as f64 / started.elapsed().as_secs_f64().max(0.1)) as u64;
            tick.updated_at_ms = chrono::Utc::now().timestamp_millis();
            let _ = live.db.upsert_download(&tick);
        }).await;
        progress.updated_at_ms = chrono::Utc::now().timestamp_millis();
        match result {
            Ok(_) => { progress.status = "completed".into(); progress.downloaded_bytes = size }
            Err(e) => { progress.status = "failed".into(); progress.error_message = Some(e.to_string()) }
        }
        let _ = st.db.upsert_download(&progress);
        let _ = st.events_tx.send(HostEvent::DownloadUpdated { download: progress });
    });
    Json(reply).into_response()
}

async fn import_file(st: &Arc<AppState>, body: ImportModelBody, id: String, progress: impl FnMut(u64) + Send + 'static) -> anyhow::Result<ModelRecord> {
    let path = PathBuf::from(&body.path);
    let info = tokio::task::spawn_blocking(move || inspect_local_model(&path, progress)).await??;
    let name = PathBuf::from(&body.path).file_stem().and_then(|s| s.to_str()).unwrap_or("Local Model").to_string();
    let model = ModelRecord {
        id,
        display_name: body.display_name.filter(|s| !s.trim().is_empty()).or(info.model_name.clone()).unwrap_or_else(|| name.clone()),
        hf_repo_id: body.hf_repo_id,
        hf_revision: None,
        task: body.task.unwrap_or_else(|| "text-generation".to_string()),
        format: info.format.clone(),
        architecture: info.architecture,
        quantization: info.quantization,
        // "35B-A3B" in the name is exact; the size-based figure is a guess.
        params_billion: crate::hf::infer_params_from_name(&name).or(info.estimated_params_b),
        context_length: info.context_length,
        size_bytes: info.file_size_bytes,
        sha256: info.sha256,
        local_path: body.path,
        verified: true,
        source: "local_import".to_string(),
        license: None,
        description: Some("Импортированная локальная модель (заголовок проверен).".into()),
        engine_hint: if info.format == "gguf" { "llama_cpp" } else { "localai" }.to_string(),
        created_at_ms: chrono::Utc::now().timestamp_millis(),
    };
    st.db.register_blob_and_model(&model)?;
    Ok(model)
}

#[derive(Deserialize)]
struct BrowseQuery {
    #[serde(default)]
    path: String,
}

/// Folders and model files of this computer, so a phone can add a model that is already on the PC's disk.
async fn browse_host(State(st): State<Arc<AppState>>, Query(q): Query<BrowseQuery>) -> Response {
    let wanted = q.path.trim().to_string();
    let models_dir = st.db.load_settings().map(|s| s.models_dir).unwrap_or_default();
    let listed = tokio::task::spawn_blocking(move || {
        let entry = |name: String, path: &std::path::Path, size: u64| serde_json::json!({ "name": name, "path": path.to_string_lossy(), "size": size });
        if wanted.is_empty() {
            let mut dirs: Vec<_> = sysinfo::Disks::new_with_refreshed_list().list().iter().map(|d| entry(d.mount_point().to_string_lossy().into_owned(), d.mount_point(), 0)).collect();
            if !models_dir.is_empty() && std::path::Path::new(&models_dir).is_dir() {
                dirs.push(entry("Папка моделей".into(), std::path::Path::new(&models_dir), 0));
            }
            return Ok(serde_json::json!({ "path": "", "parent": null, "dirs": dirs, "files": [] }));
        }
        let dir = std::path::Path::new(&wanted);
        let (mut dirs, mut files) = (Vec::new(), Vec::new());
        for e in std::fs::read_dir(dir).map_err(|e| format!("Папка недоступна: {e}"))?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(meta) = e.metadata() else { continue };
            if name.starts_with(['.', '$']) { continue }
            let low = name.to_lowercase();
            if meta.is_dir() { dirs.push(entry(name, &e.path(), 0)) }
            else if low.ends_with(".gguf") || low.ends_with(".safetensors") {
                let mut f = entry(name.clone(), &e.path(), meta.len());
                f["kind"] = crate::hf::file_kind(&name).into();
                files.push(f);
            }
        }
        let key = |v: &serde_json::Value| v["name"].as_str().unwrap_or_default().to_lowercase();
        dirs.sort_by_key(key);
        files.sort_by_key(key);
        let parent = dir.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        Ok::<_, String>(serde_json::json!({ "path": wanted, "parent": parent, "dirs": dirs, "files": files }))
    }).await;
    match listed {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct CheckBody {
    index: usize,
    checked: bool,
}

async fn check_item(State(st): State<Arc<AppState>>, Path(id): Path<String>, Json(body): Json<CheckBody>) -> Response {
    match st.db.set_check(&id, body.index, body.checked) {
        Ok(Some(content)) => Json(serde_json::json!({ "content": content })).into_response(),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Пункт не найден"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn delete_model(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let _guard = st.backends.lifecycle.lock().await;
    if let Err(e) = st.backends.stop_model(&id).await {
        return err_resp(StatusCode::CONFLICT, e.to_string());
    }
    let repo = st.db.get_model(&id).ok().flatten().and_then(|m| m.hf_repo_id);
    let removed = st.db.delete_model_and_decrement_blob(&id);
    if let (Ok(_), Some(repo)) = (&removed, repo) {
        for path in st.db.release_companions(&repo).unwrap_or_default() {
            let _ = std::fs::remove_file(path);
        }
    }
    match removed {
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
    match launch_model(&st, &id).await {
        Ok(info) => Json(info).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}

/// The machine as the next launch will find it: models that are loaded now give their memory back first.
async fn planning_hw(st: &AppState, hw: HardwareSnapshot) -> HardwareSnapshot {
    if st.backends.holds_memory().await { hw.without_models() } else { hw }
}

async fn latest_hw(st: &AppState) -> HardwareSnapshot {
    let hw = st.hardware.read().unwrap().clone();
    planning_hw(st, hw).await
}

/// Everything the launch decision needs: size facts from the file itself and the advisor's verdict.
fn assess(model: &ModelRecord, hw: &HardwareSnapshot, settings: &AppSettings) -> (ModelSpec, crate::advisor::HardwareAdvice) {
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
        kv_values_per_token: None,
    };
    crate::launch::apply_traits(&mut spec, std::path::Path::new(&model.local_path));
    let advice = evaluate_installed(&spec, hw, settings);
    (spec, advice)
}

fn companions_of(st: &AppState, model: &ModelRecord) -> Vec<crate::launch::Sidecar> {
    let Some(repo) = model.hf_repo_id.as_deref().filter(|r| !r.is_empty()) else { return vec![] };
    st.db.companions(repo).unwrap_or_default().into_iter()
        .map(|(kind, name, path)| crate::launch::Sidecar { kind, name, path }).collect()
}

fn nvidia_driver(hw: &HardwareSnapshot) -> Option<String> {
    hw.gpus.iter().find(|g| g.vendor == "nvidia").and_then(|g| g.driver_version.clone())
}

pub(crate) async fn launch_model(st: &Arc<AppState>, id: &str) -> Result<crate::backends::RunningModelInfo, (StatusCode, String)> {
    // Serialize launches so a second launch observes memory allocated by the first.
    let _guard = st.backends.lifecycle.lock().await;
    if let Some(existing) = st.backends.get_running(id).await {
        return Ok(existing);
    }
    let model = match st.db.get_model(id) {
        Ok(Some(m)) => m,
        Ok(None) => return Err((StatusCode::NOT_FOUND, "Модель не найдена".into())),
        Err(e) => return Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    };

    st.voice.sweep(true, true);
    let settings = st.db.load_settings().unwrap_or_default();
    st.backends
        .unload_idle_models(settings.auto_unload_minutes)
        .await;
    let path = st.paths.data_dir.clone();
    let probe = || { let path = path.clone(); tokio::task::spawn_blocking(move || probe_hardware(&path)) };
    let unmeasured = |_| (StatusCode::SERVICE_UNAVAILABLE, "Не удалось измерить свободную память".to_string());
    let mut hw = probe().await.map_err(unmeasured)?;
    use crate::backends::{magnitude, polystrata, Chosen};
    let chosen = match st.db.model_engine(id) {
        Ok(Some((engine, config))) if engine == polystrata::ID => Some(Chosen::PolyStrata(PathBuf::from(config))),
        Ok(Some((engine, _))) if engine == magnitude::ID => {
            Some(Chosen::Magnitude(settings.manual_context_length.unwrap_or(magnitude::CONTEXT).max(4096)))
        }
        _ => None,
    };
    // Switching models: one that only sits in memory must not push the new one onto the processor.
    if st.backends.holds_memory().await {
        let plan = |hw: &HardwareSnapshot| {
            let (_, a) = assess(&model, hw, &settings);
            (a.recommended_gpu_layers, a.recommended_context, a.moe_expert_offload)
        };
        if chosen.is_some() || plan(&hw) != plan(&hw.without_models()) {
            let gone = st.backends.unload_others(id).await;
            if !gone.is_empty() {
                for model_id in gone {
                    let _ = st.events_tx.send(HostEvent::ModelStateChanged { model_id, status: "stopped".into() });
                }
                // The driver gives video memory back a moment after the process ends.
                tokio::time::sleep(std::time::Duration::from_millis(800)).await;
                hw = probe().await.map_err(unmeasured)?;
            }
        }
    }
    st.backends
        .scheduler
        .configure(settings.do_not_disturb, hw.memory_pressure());
    *st.hardware.write().unwrap() = hw.clone();
    let (_, advice) = assess(&model, &hw, &settings);
    if let (Some(Chosen::PolyStrata(config)), Some(context)) = (&chosen, settings.manual_context_length) {
        if let Err(e) = crate::backends::polystrata::set_context(config, context.max(4096)) {
            tracing::warn!("PolyStrata context was not changed: {e:#}");
        }
    }
    if model.format == "gguf" && chosen.is_none() {
        if advice.recommended_gpu_layers == 0 && !advice.moe_expert_offload
            && advice.total_required_mb > advice.available_ram_budget_mb
        {
            return Err((StatusCode::CONFLICT, format!(
                "{} Освободите память, уменьшите контекст или выберите более компактное квантование.", advice.summary
            )));
        }
        if settings
            .manual_gpu_layers
            .is_some_and(|n| n != advice.recommended_gpu_layers)
        {
            return Err((StatusCode::CONFLICT, format!(
                "Для заданного числа слоёв не хватает свободной памяти или выбран CPU. Установите {} слоёв либо включите автоматический выбор.", advice.recommended_gpu_layers
            )));
        }
    }

    let server = st.backends.pick_server(&settings.engine_variant, nvidia_driver(&hw).as_deref()).map(|(path, _)| path);
    match st.backends.start_model(&model, &advice, server, &companions_of(st, &model), chosen).await {
        Ok(running) => {
            let _ = st.events_tx.send(HostEvent::ModelStateChanged {
                model_id: id.to_string(),
                status: "ready".into(),
            });
            Ok(running)
        }
        Err(e) => Err((StatusCode::BAD_REQUEST, e.to_string())),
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

/// Mount points of the host's disks with their free and total bytes.
fn disks() -> Vec<(std::path::PathBuf, u64, u64)> {
    let mut list: Vec<_> = sysinfo::Disks::new_with_refreshed_list()
        .list()
        .iter()
        .filter(|d| d.total_space() > 0 && !d.is_read_only())
        .map(|d| (d.mount_point().to_path_buf(), d.available_space(), d.total_space()))
        .collect();
    list.sort();
    list.dedup_by(|a, b| a.0 == b.0);
    list
}

/// The disk a folder is on: the longest mount point it lies under.
fn disk_of<'a>(folder: &std::path::Path, mounts: impl Iterator<Item = &'a std::path::PathBuf>) -> Option<&'a std::path::PathBuf> {
    // Compared as text with one kind of slash, and only at a folder boundary: `/mnt/data` does not hold `/mnt/database`.
    let plain = |p: &std::path::Path| {
        let text = p.to_string_lossy().trim_start_matches(r"\\?\").replace('\\', "/").to_lowercase();
        format!("{}/", text.trim_end_matches('/'))
    };
    let folder = plain(folder);
    mounts
        .filter(|m| folder.starts_with(&plain(m)))
        .max_by_key(|m| m.as_os_str().len())
}

#[cfg(test)]
mod disk_tests {
    use super::disk_of;
    use std::path::{Path, PathBuf};

    #[test]
    fn a_private_folder_stays_usable_by_its_owner() {
        let folder = std::env::temp_dir().join(format!("vetro-private-{}", uuid::Uuid::new_v4()));
        assert!(super::make_private(&folder, true));
        // Doing it again on a folder that is there already succeeds.
        assert!(super::make_private(&folder, true));
        let inside = folder.join("blobs");
        std::fs::create_dir(&inside).unwrap();
        std::fs::write(inside.join("file"), b"model").unwrap();
        assert_eq!(std::fs::read(inside.join("file")).unwrap(), b"model");
        assert!(!super::make_private(&inside.join("file"), true));
        let tag = super::folder_tag(&folder).unwrap();
        assert_eq!(super::folder_tag(&folder), Some(tag));
        #[cfg(windows)]
        {
            let listing = std::process::Command::new("icacls").arg(&folder).output().unwrap();
            let listing = String::from_utf8_lossy(&listing.stdout);
            assert!(!listing.contains("(I)"), "still inherits: {listing}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn finds_the_disk_a_folder_is_on() {
        let mounts: Vec<PathBuf> = [r"C:\", r"D:\", "/", "/mnt/data"].into_iter().map(PathBuf::from).collect();
        let found = |folder: &str| disk_of(Path::new(folder), mounts.iter()).map(|m| m.to_string_lossy().into_owned());
        assert_eq!(found("D:/Vetro/data"), Some(r"D:\".into()));
        assert_eq!(found(r"\\?\c:\Users\x"), Some(r"C:\".into()));
        assert_eq!(found("/mnt/data/models"), Some("/mnt/data".into()));
        assert_eq!(found("/mnt/database"), Some("/".into()));
    }
}

/// Staging and blob folders on the chosen disk. The data folder's own disk keeps the usual ones, and so does a disk
/// that is no longer connected.
fn download_dirs(paths: &crate::config::HostPaths, chosen: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let usual = (paths.staging_dir.clone(), paths.blobs_dir.clone());
    if chosen.is_empty() {
        return usual;
    }
    let all = disks();
    let Some((mount, ..)) = all.iter().find(|d| d.0.to_string_lossy() == chosen) else { return usual };
    if disk_of(&paths.data_dir, all.iter().map(|d| &d.0)) == Some(mount) {
        return usual;
    }
    let Some(tag) = folder_tag(&paths.data_dir) else { return usual };
    let root = mount.join(format!("VetroMind-{tag}"));
    if !make_private(&root, keeps_permissions(mount)) {
        tracing::warn!("{} cannot be closed to other users: downloading to the data folder", root.display());
        return usual;
    }
    (root.join("staging"), root.join("blobs").join("sha256"))
}

/// Ends the name of the folders made on other disks. Nobody else can guess it, so no one can have made such a folder
/// before us. Kept in the data folder.
fn folder_tag(data_dir: &std::path::Path) -> Option<String> {
    let file = data_dir.join("disk_folder");
    if let Ok(text) = std::fs::read_to_string(&file) {
        let tag = text.trim();
        if tag.len() == 8 && tag.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(tag.to_string());
        }
    }
    let tag = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    std::fs::write(&file, &tag).ok()?;
    Some(tag)
}

/// Whether the disk's file system has owners and permissions; the FAT family has none.
fn keeps_permissions(mount: &std::path::Path) -> bool {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks.list().iter().filter(|d| d.mount_point() == mount).all(|d| {
        let name = d.file_system().to_string_lossy().to_ascii_lowercase();
        !matches!(name.as_str(), "fat" | "fat32" | "exfat" | "vfat" | "msdos")
    })
}

/// Makes `folder` a real folder that only this user, SYSTEM and Administrators can write to, and says whether it
/// managed to: at the root of a disk anyone on the PC may write. On a disk without permissions there is none to set.
fn make_private(folder: &std::path::Path, permissions: bool) -> bool {
    // A link in place of the folder would send the files elsewhere.
    if folder.symlink_metadata().is_ok_and(|m| !m.is_dir()) || std::fs::create_dir_all(folder).is_err() {
        return false;
    }
    if !permissions {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700)).is_ok()
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Owner rights, SYSTEM and Administrators, in place of everything inherited from the disk.
        std::process::Command::new("icacls")
            .arg(folder)
            .args(["/inheritance:r", "/grant:r", "*S-1-3-4:(OI)(CI)F", "*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F"])
            .creation_flags(0x0800_0000)
            .output()
            .is_ok_and(|done| done.status.success())
    }
}

fn disk_list(st: &AppState, chosen: &str) -> Vec<serde_json::Value> {
    let all = disks();
    let own = disk_of(&st.paths.data_dir, all.iter().map(|d| &d.0)).cloned();
    let connected = all.iter().any(|d| d.0.to_string_lossy() == chosen);
    all.iter()
        .map(|(mount, free, total)| {
            let name = mount.to_string_lossy();
            let picked = if connected { name == chosen } else { Some(mount) == own.as_ref() };
            serde_json::json!({ "mount": name, "free": free, "total": total, "chosen": picked })
        })
        .collect()
}

async fn list_disks(State(st): State<Arc<AppState>>) -> Response {
    let chosen = st.db.load_settings().unwrap_or_default().download_disk;
    Json(disk_list(&st, &chosen)).into_response()
}

#[derive(Deserialize)]
struct ChooseDiskBody {
    mount: String,
}

async fn choose_disk(State(st): State<Arc<AppState>>, Json(body): Json<ChooseDiskBody>) -> Response {
    // Only a whole disk the host itself listed, never an arbitrary path from the client.
    if !disks().iter().any(|d| d.0.to_string_lossy() == body.mount) {
        return err_resp(StatusCode::BAD_REQUEST, "Такого диска на хосте нет".to_string());
    }
    let mut settings = st.db.load_settings().unwrap_or_default();
    settings.download_disk = body.mount;
    match st.db.save_settings(&settings) {
        Ok(()) => Json(disk_list(&st, &settings.download_disk)).into_response(),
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

/// A model is downloaded together with its companions: the vision projector and speculative drafters published
/// in the same repository.
async fn start_download(
    State(st): State<Arc<AppState>>,
    Json(body): Json<StartDownloadBody>,
) -> Response {
    let now = chrono::Utc::now().timestamp_millis();
    let rec = DownloadRecord {
        id: uuid::Uuid::new_v4().to_string(),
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
    let task = body.task.unwrap_or_else(|| "text-generation".into());
    if let Err(e) = spawn_download(&st, rec.clone(), body.quantization, task) {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    if crate::hf::file_kind(&rec.filename) == "model" && !rec.hf_repo_id.is_empty() {
        let (st, main) = (st.clone(), rec.clone());
        tokio::spawn(async move {
            if let Err(e) = queue_companions(&st, &main).await {
                tracing::warn!("Companion files of {} were not queued: {e}", main.hf_repo_id);
            }
        });
    }
    Json(rec).into_response()
}

async fn queue_companions(st: &Arc<AppState>, main: &DownloadRecord) -> anyhow::Result<()> {
    let settings = st.db.load_settings().unwrap_or_default();
    let hw = latest_hw(st).await;
    let token = st.secrets.get("hf_access_token");
    let detail = fetch_model_detail(&st.http, &main.hf_repo_id, token.as_deref(), &hw, &settings).await?;
    let have = st.db.companions(&main.hf_repo_id)?;
    let busy = st.db.list_downloads()?;
    for file in crate::launch::choose_companions(&detail.files, &main.filename) {
        let running = busy.iter().any(|d| d.hf_repo_id == main.hf_repo_id && d.filename == file.filename && d.status == "downloading" && st.download_cancels.lock().unwrap().contains_key(&d.id));
        if running || have.iter().any(|(_, name, _)| name == &file.filename) {
            continue;
        }
        let now = chrono::Utc::now().timestamp_millis();
        spawn_download(st, DownloadRecord {
            id: uuid::Uuid::new_v4().to_string(),
            model_name: main.model_name.clone(),
            hf_repo_id: main.hf_repo_id.clone(),
            filename: file.filename.clone(),
            url: file.download_url.clone(),
            expected_sha256: file.sha256.clone(),
            total_bytes: file.size_bytes,
            downloaded_bytes: 0,
            speed_bps: 0,
            status: "downloading".into(),
            error_message: None,
            created_at_ms: now,
            updated_at_ms: now,
        }, None, String::new())?;
    }
    Ok(())
}

/// The finished model gets the id of its download record, so a device can tell which of its downloads it became.
fn spawn_download(st: &Arc<AppState>, rec: DownloadRecord, quant: Option<String>, task: String) -> anyhow::Result<()> {
    st.db.upsert_download(&rec)?;
    let cancel = Arc::new(AtomicBool::new(false));
    st.download_cancels.lock().unwrap().insert(rec.id.clone(), cancel.clone());
    let st = st.clone();
    tokio::spawn(async move {
        let settings = st.db.load_settings().unwrap_or_default();
        // A file already stored is reused where it is instead of being fetched again onto another disk.
        let stored = rec.expected_sha256.as_ref().is_some_and(|h| st.paths.blobs_dir.join(h.to_lowercase()).is_file());
        let (staging_dir, blobs_dir) = download_dirs(&st.paths, if stored { "" } else { &settings.download_disk });
        let spec = DownloadSpec {
            id: rec.id.clone(),
            url: rec.url.clone(),
            auth_bearer: st.secrets.get("hf_access_token"),
            expected_size: (rec.total_bytes > 0).then_some(rec.total_bytes),
            expected_sha256: rec.expected_sha256.clone(),
            staging_dir,
            blobs_dir,
            connections: settings.download_parallel_connections,
            chunk_bytes: DEFAULT_CHUNK_BYTES,
        };
        let shared = Arc::new(Mutex::new(rec.clone()));
        let (live, shared_cb) = (st.clone(), shared.clone());
        let res = download_verified_blob(&st.http, &spec, cancel.clone(), move |p| {
            let mut r = shared_cb.lock().unwrap();
            r.downloaded_bytes = p.done_bytes;
            if p.total_bytes > 0 {
                r.total_bytes = p.total_bytes;
            }
            r.speed_bps = p.speed_bps;
            r.updated_at_ms = chrono::Utc::now().timestamp_millis();
            let _ = live.db.upsert_download(&r);
            let _ = live.events_tx.send(HostEvent::DownloadUpdated { download: r.clone() });
        })
        .await;
        st.download_cancels.lock().unwrap().remove(&rec.id);

        let mut last = shared.lock().unwrap().clone();
        last.updated_at_ms = chrono::Utc::now().timestamp_millis();
        last.speed_bps = 0;
        let outcome = res.and_then(|done| {
            last.downloaded_bytes = done.size_bytes;
            last.total_bytes = done.size_bytes;
            let path = done.blob_path.to_string_lossy().to_string();
            let kind = crate::hf::file_kind(&last.filename);
            if matches!(kind, "mmproj" | "mtp" | "dflash") {
                return st.db.add_companion(&last.hf_repo_id, kind, &last.filename, &path, done.size_bytes);
            }
            let is_gguf = last.filename.to_lowercase().ends_with(".gguf");
            let traits = if is_gguf { crate::gguf::read_traits(&done.blob_path).unwrap_or_default() } else { Default::default() };
            st.db.register_blob_and_model(&ModelRecord {
                id: last.id.clone(),
                display_name: last.model_name.clone(),
                hf_repo_id: Some(last.hf_repo_id.clone()),
                hf_revision: Some("main".into()),
                task: task.clone(),
                format: if is_gguf { "gguf" } else { "safetensors" }.into(),
                architecture: traits.architecture,
                quantization: quant.or(traits.quantization),
                params_billion: crate::hf::infer_params_from_name(&last.filename).or_else(|| crate::hf::infer_params_from_name(&last.hf_repo_id)),
                context_length: traits.context_length.or(Some(8192)),
                size_bytes: done.size_bytes,
                sha256: done.sha256,
                local_path: path,
                verified: true,
                source: "huggingface".into(),
                license: None,
                description: Some(format!("Загружено из {}", last.hf_repo_id)),
                engine_hint: if task == "text-to-image" { "stable-diffusion.cpp" } else if is_gguf { "llama_cpp" } else { "localai" }.into(),
                created_at_ms: chrono::Utc::now().timestamp_millis(),
            })
        });
        match outcome {
            Ok(()) => last.status = "completed".into(),
            Err(e) => {
                last.status = if cancel.load(Ordering::Relaxed) { "cancelled" } else { "failed" }.into();
                last.error_message = Some(e.to_string());
            }
        }
        let _ = st.db.upsert_download(&last);
        let _ = st.events_tx.send(HostEvent::DownloadUpdated { download: last });
    });
    Ok(())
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

#[derive(Deserialize, Default)]
#[serde(default)]
struct HistoryCursor {
    epoch: String,
    after: i64,
}

async fn history_delta(State(st): State<Arc<AppState>>, Query(q): Query<HistoryCursor>) -> Response {
    match st.db.history_delta(&q.epoch, q.after) {
        Ok(delta) => ([("cache-control", "no-store")], Json(delta)).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn list_chats(State(st): State<Arc<AppState>>) -> Response {
    match st.db.chat_history() {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct CreateChatBody {
    project_id: Option<String>,
    title: String,
    #[serde(default)]
    model_id: Option<String>,
}

async fn create_chat(
    State(st): State<Arc<AppState>>,
    Json(body): Json<CreateChatBody>,
) -> Response {
    let now = chrono::Utc::now().timestamp_millis();
    if let Some(id) = body.project_id.as_deref() {
        if let Err(e) = crate::projects::root(&st.db, id) {
            return err_resp(StatusCode::BAD_REQUEST, e.to_string());
        }
    }
    let chat = ChatSession {
        project_id: body.project_id,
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

fn invalidate_chat_inference_caches(st: &AppState, chat_id: &str) {
    let scope = st
        .db
        .list_chats()
        .ok()
        .and_then(|list| list.into_iter().find(|c| c.id == chat_id))
        .and_then(|c| c.project_id)
        .unwrap_or_else(|| chat_id.to_owned());
    st.inference.prewarm.invalidate_project(&scope);
    st.inference.virtualizer.reset_run_budget(&scope);
}

async fn delete_chat(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    invalidate_chat_inference_caches(&st, &id);
    match st.db.delete_chat(&id) {
        Ok(()) => Json(serde_json::json!({ "deleted": true })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn list_chat_messages(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match st.db.visible_messages(&id) {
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
    let _starting = st.agent.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if st.agent.active_in(&chat_id) || crate::agent::queue::pending(&st.db, &chat_id).unwrap_or(true) {
        return err_resp(StatusCode::CONFLICT, "Чат занят");
    }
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

#[derive(Deserialize)]
struct HistorySelection {
    branch: Option<String>,
    expected_updated_at: i64,
}

async fn open_history_branch(
    State(st): State<Arc<AppState>>, Path(chat): Path<String>, Json(body): Json<HistorySelection>,
) -> Response {
    let _starting = st.agent.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if st.agent.active_in(&chat) || crate::agent::queue::pending(&st.db, &chat).unwrap_or(true) {
        return err_resp(StatusCode::CONFLICT, "Чат занят");
    }
    match st.db.open_history_branch(&chat, body.branch.as_deref(), body.expected_updated_at) {
        Ok(rows) => {
            invalidate_chat_inference_caches(&st, &chat);
            Json(rows).into_response()
        }
        Err(e) => err_resp(StatusCode::CONFLICT, e.to_string()),
    }
}

#[derive(Deserialize)]
struct BranchBody {
    at: String,
    direction: i32,
    expected_last: String,
}

async fn switch_chat_branch(
    State(st): State<Arc<AppState>>, Path(chat): Path<String>, Json(body): Json<BranchBody>,
) -> Response {
    let _starting = st.agent.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if st.agent.active_in(&chat) || crate::agent::queue::pending(&st.db, &chat).unwrap_or(true) {
        return err_resp(StatusCode::CONFLICT, "Чат занят");
    }
    match st.db.switch_branch(&chat, &body.at, body.direction, &body.expected_last) {
        Ok(rows) => {
            invalidate_chat_inference_caches(&st, &chat);
            Json(rows).into_response()
        }
        Err(e) => err_resp(StatusCode::CONFLICT, e.to_string()),
    }
}

#[derive(Deserialize)]
struct RevisionBody {
    target: String,
    expected_last: String,
    edit: Option<String>,
    answer: String,
    model: String,
}

async fn commit_chat_revision(
    State(st): State<Arc<AppState>>, Path(chat_id): Path<String>, Json(body): Json<RevisionBody>,
) -> Response {
    let _starting = st.agent.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if st.agent.active_in(&chat_id) || crate::agent::queue::pending(&st.db, &chat_id).unwrap_or(true) {
        return err_resp(StatusCode::CONFLICT, "Чат занят");
    }
    let result = st.db.list_messages(&chat_id).and_then(|rows| {
        let draft = crate::db::Revision::prepare(rows, Some(&body.target), body.edit.as_deref(), Some(&body.expected_last))?;
        st.db.commit_revision(&draft, &ChatMessageRecord {
            id: uuid::Uuid::new_v4().to_string(), chat_id: chat_id.clone(), role: "assistant".into(),
            model_id: Some(body.model), content: body.answer, created_at_ms: chrono::Utc::now().timestamp_millis(),
        })?;
        st.db.visible_messages(&chat_id)
    });
    match result {
        Ok(rows) => {
            invalidate_chat_inference_caches(&st, &chat_id);
            Json(rows).into_response()
        }
        Err(e) => err_resp(StatusCode::CONFLICT, e.to_string()),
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
            "active_sessions": st.mcp.active_session_count().await,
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

/// Each server's state, tool count and token weight, from what the host already knows. Connects to nothing.
async fn mcp_status(State(st): State<Arc<AppState>>) -> Response {
    let servers = match st.db.with_conn(crate::mcp::list_servers) {
        Ok(list) => list,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let mut out = Vec::with_capacity(servers.len());
    for server in &servers {
        out.push(st.mcp.status(server).await);
    }
    Json(out).into_response()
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
    let rec_id = rec.id.clone();
    let previous = match st.db.with_conn(|c| crate::mcp::get_server(c, &rec_id)) {
        Ok(found) => found,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    // Secrets are encrypted before anything is written, and only the masked record goes back to the client.
    let rec = match crate::mcp::vault::protect(rec, previous.as_ref(), || crate::mcp::vault::key(&st.secrets)) {
        Ok(stored) => stored,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    };
    if let Some(key) = crate::mcp::vault::existing_key(&st.secrets) {
        st.mcp.unlock(key);
    }
    match st.db.with_conn(|c| crate::mcp::upsert_server(c, &rec)) {
        Ok(()) => {
            st.mcp.invalidate_server(&rec_id).await;
            Json(rec).into_response()
        }
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn mcp_delete_server(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match st.db.with_conn(|c| crate::mcp::delete_server(c, &id)) {
        Ok(deleted) => {
            st.mcp.invalidate_server(&id).await;
            Json(serde_json::json!({ "deleted": deleted })).into_response()
        }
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
    match st.mcp.discover_tools(&st.http, &srv).await {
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
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    signed_envelope_b64: Option<String>,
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
    let mut confirmed_by_user = body.confirmed_by_user;
    if crate::trust::is_protected_mode_active(&st.db) {
        let low_tool = body.tool_name.to_ascii_lowercase();
        if low_tool.contains("freefall") && !low_tool.contains("observe") {
            return err_resp(
                StatusCode::FORBIDDEN,
                "Freefall Drive заблокирован в защищённом режиме при отсутствии пошагового подтверждения.",
            );
        }
        let sensitive = crate::mcp::sensitive_tool(&body.tool_name);
        let (dangerous, _) = crate::mcp::classify_tool_danger(&body.tool_name, "", None);
        let risk = crate::trust::classify_operation(
            &body.tool_name,
            "mcp_call",
            None,
            false,
            sensitive || dangerous,
        );
        if matches!(risk, crate::trust::OperationRisk::Critical(_)) || dangerous || sensitive {
            let scope = body
                .project_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("global");
            let args_canonical = serde_json::to_string(&body.arguments).unwrap_or_default();
            let args_sha = {
                use sha2::{Digest, Sha256};
                hex::encode(Sha256::digest(args_canonical.as_bytes()))
            };
            let op = crate::trust::protocol::HitlOperationPayload {
                policy_version: 1,
                tool_id: format!("mcp:{}:{}", srv.id, body.tool_name),
                action: "mcp_call".into(),
                argv: vec![],
                cwd: String::new(),
                target_path: String::new(),
                destination: srv.name.clone(),
                params_canonical: args_canonical,
                content_sha256: args_sha,
                file_snapshot_sha256: String::new(),
                amount_display: String::new(),
                secret_names: vec![],
            };
            let Some(env_b64) = body.signed_envelope_b64.as_deref().filter(|s| !s.trim().is_empty()) else {
                let challenge = crate::trust::prepare_protected_challenge(
                    &st,
                    scope,
                    &op,
                    "Прямой вызов MCP требует подписи телефона",
                )
                .ok()
                .flatten();
                return (
                    StatusCode::FORBIDDEN,
                    Json(serde_json::json!({
                        "error": "Защищённый режим требует одноразовую подпись телефона для этого вызова MCP.",
                        "trust_challenge": challenge,
                    })),
                )
                    .into_response();
            };
            let answer = serde_json::json!({ "signed_envelope_b64": env_b64 });
            if let Err(e) = crate::trust::enforce_protected_answer(&st, scope, &op, &answer) {
                return err_resp(StatusCode::FORBIDDEN, e.to_string());
            }
            confirmed_by_user = true;
        }
    }
    match st
        .mcp
        .call_tool(
            &st.http,
            &srv,
            &body.tool_name,
            body.arguments,
            confirmed_by_user,
        )
        .await
    {
        Ok(res) => Json(res).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

// ---- Native Tool Binaries (agent-browser, cua-driver, munim-computer-use) & Skills ----

async fn list_native_binaries(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let dir = st.paths.data_dir.join("tools");
    Json(crate::tool_binaries::list_statuses(&dir))
}

async fn install_native_binary(
    State(st): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    let _exclusive = st.mcp.binary_change().await;
    let servers = st.db.with_conn(crate::mcp::list_servers).unwrap_or_default();
    for srv in servers {
        if srv.transport == "stdio" && std::path::Path::new(&srv.command).file_stem()
            .is_some_and(|name| name == id.as_str()) {
            st.mcp.invalidate_server(&srv.id).await;
        }
    }
    let dir = st.paths.data_dir.join("tools");
    match crate::tool_binaries::install_binary(&st.http, &dir, &id).await {
        Ok(status) => Json(status).into_response(),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e.to_string()),
    }
}

async fn uninstall_native_binary(
    State(st): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    let _exclusive = st.mcp.binary_change().await;
    let servers = st.db.with_conn(crate::mcp::list_servers).unwrap_or_default();
    for srv in servers {
        if srv.transport == "stdio" && std::path::Path::new(&srv.command).file_stem()
            .is_some_and(|name| name == id.as_str()) {
            st.mcp.invalidate_server(&srv.id).await;
        }
    }
    let dir = st.paths.data_dir.join("tools");
    match crate::tool_binaries::uninstall_binary(&dir, &id) {
        Ok(removed) => Json(serde_json::json!({ "removed": removed })).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn list_skills(State(st): State<Arc<AppState>>) -> impl IntoResponse {
    let skills = crate::skills::discover_skills(None, Some(&st.paths.data_dir));
    Json(skills)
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

use crate::voice::dictation::{Lang, Runtime as VoiceRuntime};
use crate::voice::dictionary::{Settings as VoiceDictionary, CATALOG as VOICE_TERMS};

async fn voice_dictionary(State(st): State<Arc<AppState>>) -> Response {
    match VoiceDictionary::read(&st.db) {
        Ok(settings) => Json(serde_json::json!({
            "catalog": &*VOICE_TERMS, "packs": settings.packs, "entries": settings.entries,
        })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn save_voice_dictionary(
    State(st): State<Arc<AppState>>,
    Json(settings): Json<VoiceDictionary>,
) -> Response {
    match settings.save(&st.db) {
        Ok(()) => Json(settings).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct VoiceQuery {
    lang: Option<Lang>,
}

async fn voice_status(State(st): State<Arc<AppState>>, Query(q): Query<VoiceQuery>) -> Response {
    let mut value = st.voice.status(&st, q.lang.unwrap_or_default());
    if q.lang.is_none() {
        let legacy = crate::voice::detect_voice_status(&st.paths.engines_dir);
        value.as_object_mut().unwrap().extend(serde_json::json!(legacy).as_object().unwrap().clone());
    }
    Json(value).into_response()
}

fn start_voice(st: Arc<AppState>, q: VoiceQuery, download: bool) -> Response {
    if !st.db.load_settings().unwrap_or_default().module_voice_enabled {
        return err_resp(StatusCode::FORBIDDEN, "Голосовой контур выключен в Настройках");
    }
    let lang = q.lang.unwrap_or_default();
    match VoiceRuntime::start(st.clone(), lang, download) {
        Ok(()) => Json(st.voice.status(&st, lang)).into_response(),
        Err(e) => err_resp(StatusCode::CONFLICT, e.to_string()),
    }
}

async fn voice_download(State(st): State<Arc<AppState>>, Query(q): Query<VoiceQuery>) -> Response {
    start_voice(st, q, true)
}

async fn voice_prepare(State(st): State<Arc<AppState>>, Query(q): Query<VoiceQuery>) -> Response {
    start_voice(st, q, false)
}

async fn voice_cancel(State(st): State<Arc<AppState>>, Query(q): Query<VoiceQuery>) -> Response {
    let lang = q.lang.unwrap_or_default();
    st.voice.cancel(lang);
    Json(st.voice.status(&st, lang)).into_response()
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
    if matches!(body.component.as_str(), "asr" | "whisper") {
        return start_voice(st, VoiceQuery { lang: None }, true);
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
    Query(q): Query<VoiceQuery>,
    Json(body): Json<VoiceTranscribeBody>,
) -> Response {
    let settings = st.db.load_settings().unwrap_or_default();
    if !settings.module_voice_enabled {
        return err_resp(StatusCode::FORBIDDEN, "Голосовой контур выключен в Настройках");
    }
    let lang = q.lang.unwrap_or_else(|| match body.language.as_deref() {
        Some("en") => Lang::En,
        _ => Lang::Ru,
    });
    match st.voice.transcribe(&st, lang, &body.audio_wav_b64).await {
        Ok(out) => Json(out).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct VoiceSpeakBody {
    #[serde(default)]
    lang: crate::voice::dictation::Lang,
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
        crate::voice::synthesize_speech(&engines, &body.text, body.play_locally, body.lang)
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
    let tunnel = crate::remote::tunnel_config(&st).await;
    Json(st.pairing.generate_qr(st.bind_port, &settings, tunnel))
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

/// The host is deliberately left running when the window goes. After a silent update the newer app asks
/// the older host to give way.
pub static STOP: tokio::sync::Notify = tokio::sync::Notify::const_new();

async fn stop_host(ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: axum::http::HeaderMap) -> Response {
    if !is_local_request(&addr, &headers) {
        return err_resp(StatusCode::FORBIDDEN, "Остановить хост можно только на нём самом");
    }
    STOP.notify_one();
    StatusCode::NO_CONTENT.into_response()
}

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
    let llama_update = crate::backends::install::has_managed_update(st.backends.engines_dir());
    let whisper_update = crate::runtime_updates::active_whisper_update(st.backends.engines_dir());
    let whisper_ver = crate::voice::detect_voice_status(st.backends.engines_dir())
        .asr_ready
        .then(|| whisper_update.clone().unwrap_or_else(|| "b5907".into()));
    Json(default_update_statuses(
        llama_ver,
        llama_update,
        whisper_ver,
        whisper_update,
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
            crate::remote::restart_cf(&st).await;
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
    let _ = st.secrets.delete("cloudflare_oauth_refresh");
    crate::remote::restart_cf(&st).await;
    match remote {
        Some(Err(e)) => err_resp(StatusCode::BAD_GATEWAY, format!("Связь удалена на хосте, но Worker в Cloudflare остался: {e}")),
        Some(Ok(())) => Json(serde_json::json!({ "removed_remote": true })).into_response(),
        None => Json(serde_json::json!({ "removed_remote": false })).into_response(),
    }
}

/// Which engine suits this model on this machine, with the reasons and the engines that were ruled out.
async fn model_engine(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let model = match st.db.get_model(&id) {
        Ok(Some(m)) => m,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Модель не найдена"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let data_dir = st.paths.data_dir.clone();
    let probe_dir = data_dir.clone();
    let Ok(hw) = tokio::task::spawn_blocking(move || probe_hardware(&probe_dir)).await else {
        return err_resp(StatusCode::SERVICE_UNAVAILABLE, "Не удалось измерить железо");
    };
    let hw = planning_hw(&st, hw).await;
    let (catalog, warning) = crate::engines::Catalog::load(&data_dir);
    let profile = crate::engines::profile_of(&model);
    let mut installed = Vec::new();
    if crate::backends::llamacpp::find_llama_server_binary().is_some() {
        installed.push("llama.cpp".to_string());
    }
    if crate::backends::polystrata::Home::new(st.backends.engines_dir()).present() {
        installed.push(crate::backends::polystrata::ID.to_string());
    }
    if crate::backends::magnitude::Home::new(st.backends.engines_dir()).present() {
        installed.push(crate::backends::magnitude::ID.to_string());
    }
    let machine = crate::engines::Machine::from_hardware(&hw);
    let rec = crate::engines::recommend(&catalog, &profile, &machine, &installed);
    let settings = st.db.load_settings().unwrap_or_default();
    let (options, active, decision_needed) = engine_options(&st, &hw, &settings, &model, &rec);
    let context_for = |own: bool, llama: u32| if own { settings.manual_context_length.unwrap_or(crate::backends::polystrata::CONTEXT) } else { llama };
    let poly = active.as_deref() == Some(crate::backends::polystrata::ID);
    let magnitude = active.as_deref() == Some(crate::backends::magnitude::ID);
    // These two split a model between the card and RAM themselves.
    let own = poly || magnitude;
    let (_, advice) = assess(&model, &hw, &settings);
    let sidecars = {
        let mut found = crate::launch::find_sidecars(std::path::Path::new(&model.local_path));
        found.extend(companions_of(&st, &model));
        found
    };
    // What will really be used: PolyStrata takes the MTP drafter only, llama.cpp one drafter at a time, MTP first.
    let mut companions: std::collections::BTreeSet<&str> = sidecars.iter().map(|s| s.kind.as_str())
        .filter(|kind| (!poly || *kind == "mtp") && (!magnitude || *kind == "mmproj")).collect();
    if !own &&crate::gguf::read_traits(std::path::Path::new(&model.local_path)).and_then(|t| t.nextn_layers).is_some_and(|n| n > 0) {
        companions.insert("mtp");
    }
    if companions.contains("mtp") {
        companions.remove("dflash");
    }
    Json(serde_json::json!({
        "model_id": model.id,
        "options": options,
        "active": active,
        "decision_needed": decision_needed,
        "setup": {
            "context": context_for(own, advice.recommended_context),
            "gpu_layers": if own { -1 } else { advice.recommended_gpu_layers },
            "experts_in_ram": poly || advice.moe_expert_offload,
            "companions": companions,
            "expected_tps": if own {serde_json::Value::Null } else { serde_json::json!(advice.estimated_tps_range) },
            "auto_compact": settings.auto_compact_enabled,
        },
        "model": model.display_name,
        "catalog": { "updated": catalog.updated, "engines": catalog.engines.len(), "warning": warning },
        "architecture": profile.architecture,
        "quantization": profile.quantization,
        "recommendation": rec,
    }))
    .into_response()
}

/// Engines this machine can choose between for one model, the one that would start now, and whether the choice is
/// still the user's to make.
fn engine_options(
    st: &AppState, hw: &HardwareSnapshot, settings: &AppSettings, model: &ModelRecord, rec: &crate::engines::Recommendation,
) -> (Vec<serde_json::Value>, Option<String>, bool) {
    use crate::backends::{install::{download_size, installed, Variant}, magnitude, polystrata};
    let driver = nvidia_driver(hw);
    let chosen = st.db.model_engine(&model.id).ok().flatten().map(|(engine, _)| engine);
    let llama = st.backends.pick_server(&settings.engine_variant, driver.as_deref()).map(|(_, v)| v.to_string());
    let active = if chosen.as_deref().is_some_and(|c| c == polystrata::ID || c == magnitude::ID) { chosen.clone() } else { llama.clone() };
    let mut options = Vec::new();
    // Offered only where the catalog ranks it, which is where no other specialised engine takes the family.
    let gap = model.format == "gguf"
        && magnitude::supported(driver.as_deref())
        && rec.ranked.iter().any(|c| c.id == magnitude::ID && c.installable);
    let gap_best = gap && rec.best_installable.as_deref() == Some(magnitude::ID);
    if gap {
        options.push(serde_json::json!({
            "id": magnitude::ID, "title": "Magnitude", "recommended": gap_best,
            "reason": "Других специальных движков для этой архитектуры нет. Magnitude держит лишнюю часть модели в оперативной памяти; первый запуск около пяти минут замеряет компьютер.",
            "installed": magnitude::Home::new(st.backends.engines_dir()).present(), "size_bytes": magnitude::DOWNLOAD_BYTES,
        }));
    }
    let poly = model.format == "gguf"
        && polystrata::supported(driver.as_deref())
        && rec.ranked.iter().any(|c| c.id == polystrata::ID && c.installable);
    let poly_best = poly && rec.best_installable.as_deref() == Some(polystrata::ID);
    if poly {
        options.push(serde_json::json!({
            "id": polystrata::ID, "title": "PolyStrata", "recommended": poly_best,
            "reason": if poly_best {
                "Модель больше видеопамяти. PolyStrata держит экспертов в оперативной памяти, словарь n-грамм на диске и ускоряет ответ MTP-драфтером, если он есть у модели."
            } else { "Движок для моделей с экспертами, которые не помещаются в видеопамять." },
            "installed": polystrata::Home::new(st.backends.engines_dir()).present(), "size_bytes": polystrata::DOWNLOAD_BYTES,
        }));
    }
    let cuda = Variant::cuda_for(driver.as_deref());
    if let Some(variant) = cuda {
        options.push(serde_json::json!({
            "id": "cuda", "title": "llama.cpp для NVIDIA (CUDA)", "recommended": !poly_best && !gap_best,
            "reason": "Своя сборка под вашу видеокарту: быстрее читает запрос и отвечает, чем универсальная.",
            "installed": installed(st.backends.engines_dir(), variant).is_some(), "size_bytes": download_size(variant),
        }));
    }
    let standard = st.backends.pick_server("standard", None).is_some();
    options.push(serde_json::json!({
        "id": "standard", "title": "Стандартный llama.cpp (Vulkan)", "recommended": cuda.is_none() && !poly_best && !gap_best,
        "reason": "Работает на любой видеокарте и на процессоре, занимает мало места.",
        "installed": standard, "size_bytes": if standard { None } else { Some(38_000_000u64) },
    }));
    let cuda_ready = cuda.is_some_and(|v| installed(st.backends.engines_dir(), v).is_some());
    let undecided = chosen.is_none()
        && (poly_best || gap_best || settings.engine_variant == "auto"&& (cuda.is_some() && !cuda_ready || llama.is_none()));
    (options, active, undecided)
}

async fn engine_install_status(State(st): State<Arc<AppState>>) -> Response {
    Json(st.engine_install.lock().unwrap().clone()).into_response()
}

#[derive(Deserialize)]
struct InstallEngineBody {
    variant: String,
    /// The model the choice is for. PolyStrata is prepared per model, so it needs one.
    #[serde(default)]
    model_id: Option<String>,
}

/// Remembers the user's choice and downloads the build if it is missing. Progress: GET on the same path.
async fn install_engine(State(st): State<Arc<AppState>>, Json(body): Json<InstallEngineBody>) -> Response {
    use crate::backends::{install::{download_size, ensure_installed, installed, Variant}, magnitude, polystrata};
    let hw = st.hardware.read().unwrap().clone();
    let driver = nvidia_driver(&hw);
    let model = match body.model_id.as_deref().map(|id| st.db.get_model(id)) {
        Some(Ok(Some(m))) => Some(m),
        Some(_) => return err_resp(StatusCode::NOT_FOUND, "Модель не найдена"),
        None => None,
    };
    let poly = body.variant == polystrata::ID;
    let gap = body.variant == magnitude::ID;
    let variant = match body.variant.as_str() {
        magnitude::ID if model.is_none() => return err_resp(StatusCode::BAD_REQUEST, "Укажите модель для Magnitude"),
        magnitude::ID if !magnitude::supported(driver.as_deref()) => {
            return err_resp(StatusCode::BAD_REQUEST, "Magnitude нужна видеокарта NVIDIA и драйвер 580 или новее");
        }
        magnitude::ID => Variant::Gpu,
        polystrata::ID if model.is_none() => return err_resp(StatusCode::BAD_REQUEST, "Укажите модель для PolyStrata"),
        polystrata::ID if !polystrata::supported(driver.as_deref()) => {
            return err_resp(StatusCode::BAD_REQUEST, "PolyStrata нужна видеокарта NVIDIA и драйвер 580 или новее");
        }
        polystrata::ID => Variant::Gpu,
        "cuda" => match Variant::cuda_for(driver.as_deref()) {
            Some(v) => v,
            None => return err_resp(StatusCode::BAD_REQUEST, "Сборка CUDA не подходит этому компьютеру или драйверу"),
        },
        "standard" => Variant::Gpu,
        _ => return err_resp(StatusCode::BAD_REQUEST, "Неизвестный движок"),
    };
    let ready = if gap {
        magnitude::Home::new(st.backends.engines_dir()).present()
    } else {
        !poly && (installed(st.backends.engines_dir(), variant).is_some()
            || body.variant == "standard" && st.backends.pick_server("standard", None).is_some())
    };
    let choose = |st: &AppState, value: &str, model_id: Option<&str>| -> anyhow::Result<()> {
        if let Some(id) = model_id {
            st.db.set_model_engine(id, value, "")?;
        }
        // Magnitude belongs to its models only; it says nothing about which llama.cpp the others use.
        if value == magnitude::ID {
            return Ok(());
        }
        let mut settings = st.db.load_settings().unwrap_or_default();
        settings.engine_variant = value.to_string();
        st.db.save_settings(&settings)
    };
    {
        let mut now = st.engine_install.lock().unwrap();
        if now.status == "downloading" {
            return err_resp(StatusCode::CONFLICT, "Движок уже скачивается");
        }
        let first = !polystrata::Home::new(st.backends.engines_dir()).present();
        *now = EngineInstall {
            variant: body.variant.clone(),
            model_id: body.model_id.clone(),
            stage: if ready { "" } else if poly { "Готовлю установку" } else { "Скачиваю движок" }.into(),
            status: if ready { "ready" } else { "downloading" }.into(),
            total_bytes: match () {
                _ if ready || poly && !first => 0,
                _ if poly => polystrata::DOWNLOAD_BYTES,
                _ if gap => magnitude::DOWNLOAD_BYTES,
                _ => download_size(variant).unwrap_or(38_000_000),
            },
            ..Default::default()
        };
    }
    if ready {
        if let Err(e) = choose(&st, &body.variant, body.model_id.as_deref()) {
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        }
        if let Some(model) = &model {
            // A model that works right now keeps its engine until the next start.
            if st.backends.stop_model(&model.id).await.unwrap_or(false) {
                let _ = st.events_tx.send(HostEvent::ModelStateChanged { model_id: model.id.clone(), status: "stopped".into() });
            }
        }
    } else {
        let st = st.clone();
        tokio::spawn(async move {
            let live = st.clone();
            let root = st.backends.engines_dir().to_path_buf();
            let result = match &model {
                Some(model) if poly => {
                    let context = st.db.load_settings().ok().and_then(|s| s.manual_context_length).unwrap_or(polystrata::CONTEXT);
                    polystrata::prepare(&st.http, &root, model, &companions_of(&st, model), context, move |p| {
                        let mut now = live.engine_install.lock().unwrap();
                        match p {
                            polystrata::Progress::Stage(s) => now.stage = s,
                            polystrata::Progress::Bytes(n) => now.done_bytes += n,
                        }
                    }).await.and_then(|config| st.db.set_model_engine(&model.id, polystrata::ID, &config.to_string_lossy()))
                }
                _ if gap => magnitude::install(&st.http, &root, move |p| {
                    let mut now = live.engine_install.lock().unwrap();
                    match p {
                        polystrata::Progress::Stage(s) => now.stage = s,
                        polystrata::Progress::Bytes(n) => now.done_bytes += n,
                    }
                }).await.and_then(|_| choose(&st, &body.variant, body.model_id.as_deref())),
                _ => ensure_installed(&st.http, &root, variant, move |n| live.engine_install.lock().unwrap().done_bytes += n).await
                    .and_then(|_| choose(&st, &body.variant, body.model_id.as_deref())),
            };
            if result.is_ok() {
                // The next start must use the new engine.
                if let Some(model) = &model {
                    let _ = st.backends.stop_model(&model.id).await;
                }
            }
            let mut now = st.engine_install.lock().unwrap();
            now.stage.clear();
            match result {
                Ok(()) => { now.status = "ready".into(); now.done_bytes = now.total_bytes }
                Err(e) => { tracing::warn!("Engine installation failed: {e:#}"); now.status = "failed".into(); now.error = Some(format!("{e:#}")) }
            }
        });
    }
    Json(st.engine_install.lock().unwrap().clone()).into_response()
}

/// The engine catalog the host decides from (the built-in one or the owner's `engines.json`).
async fn engine_catalog(State(st): State<Arc<AppState>>) -> Response {
    let (catalog, warning) = crate::engines::Catalog::load(&st.paths.data_dir);
    Json(serde_json::json!({ "warning": warning, "catalog": catalog })).into_response()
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
    let hw = planning_hw(&st, hw).await;
    let (spec, advice) = assess(&model, &hw, &settings);
    let bin = st.backends.pick_server(&settings.engine_variant, nvidia_driver(&hw).as_deref()).map(|(path, _)| path);
    let caps = bin.as_deref().map(crate::launch::probe_caps).unwrap_or_default();
    let plan = crate::launch::plan(std::path::Path::new(&model.local_path), &advice, caps, &companions_of(&st, &model));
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


// ---------------------------------------------------------------------------------------------
// Remote access gate (LAN + iroh + Cloudflare) and Cloudflare OAuth
// ---------------------------------------------------------------------------------------------

async fn remote_status(State(st): State<Arc<AppState>>) -> Response {
    Json(crate::remote::status(&st).await).into_response()
}

async fn remote_selftest(
    State(st): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
) -> Response {
    if let Some(refusal) = this_machine_only(&addr, &headers) {
        return refusal;
    }
    match crate::remote::selftest_cf(&st).await {
        Ok(url) => Json(serde_json::json!({ "ok": true, "url": url })).into_response(),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e.to_string()),
    }
}

#[derive(Deserialize, Default)]
struct OauthStartBody {
    #[serde(default)]
    account_id: Option<String>,
}

async fn cloudflare_oauth_start(
    State(st): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
    body: Option<Json<OauthStartBody>>,
) -> Response {
    if let Some(refusal) = this_machine_only(&addr, &headers) {
        return refusal;
    }
    let Some(client) = crate::cf_oauth::client_id(&st) else {
        return err_resp(
            StatusCode::PRECONDITION_FAILED,
            "В этой сборке нет OAuth-клиента Cloudflare. Подключите Cloudflare по API-токену (кнопка ниже)",
        );
    };
    let account = body
        .and_then(|Json(b)| b.account_id)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let redirect = format!("http://127.0.0.1:{}/api/v1/cloudflare/oauth/callback", st.bind_port);
    match crate::cf_oauth::begin(&client, &redirect, account) {
        Ok(url) => Json(serde_json::json!({ "url": url, "redirect_uri": redirect })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct OauthCallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

fn oauth_page(ok: bool, message: &str) -> Response {
    let (title, tone) = if ok { ("Cloudflare подключён", "#2e7d32") } else { ("Не получилось подключить Cloudflare", "#c62828") };
    let escaped = message.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let html = format!(
        "<!doctype html><meta charset=utf-8><title>Vetro Mind</title><body style=\"font-family:system-ui;background:#111;color:#eee;display:grid;place-items:center;height:100vh;margin:0\"><div style=\"max-width:30em;text-align:center\"><h2 style=\"color:{tone}\">{title}</h2><p>{escaped}</p><p style=\"opacity:.6\">Это окно можно закрыть и вернуться в Vetro Mind.</p></div>"
    );
    (
        if ok { StatusCode::OK } else { StatusCode::BAD_REQUEST },
        [(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-store")],
        html,
    )
        .into_response()
}

async fn cloudflare_oauth_callback(
    State(st): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
    Query(q): Query<OauthCallbackQuery>,
) -> Response {
    if let Some(refusal) = this_machine_only(&addr, &headers) {
        return refusal;
    }
    if let Some(error) = q.error {
        return oauth_page(false, &format!("Cloudflare отклонил вход: {}", q.error_description.unwrap_or(error)));
    }
    let (Some(code), Some(state_param)) = (q.code, q.state) else {
        return oauth_page(false, "В ответе Cloudflare нет кода авторизации");
    };
    let outcome = async {
        let pending = crate::cf_oauth::take_pending(&state_param)?;
        let tokens = crate::cf_oauth::exchange(&st.http, &pending, &code).await?;
        let account = match pending.account_id.clone() {
            Some(id) => id,
            None => crate::cf_oauth::discover_account(&st.http, &tokens.access).await?,
        };
        let reuse = st.secrets.get("relay_auth_token");
        let done = crate::cloudflare::deploy(&st.http, &account, &tokens.access, crate::cloudflare::DEFAULT_WORKER_NAME, reuse).await?;
        st.secrets.set("relay_auth_token", &done.relay_secret)?;
        st.secrets.set("cloudflare_account_id", &account)?;
        if let Some(refresh) = &tokens.refresh {
            st.secrets.set("cloudflare_oauth_refresh", refresh)?;
        }
        let mut settings = st.db.load_settings()?;
        settings.cloud_relay_enabled = true;
        settings.cloud_relay_url = done.url.clone();
        st.db.save_settings(&settings)?;
        anyhow::Ok(done.url)
    }
    .await;
    match outcome {
        Ok(url) => {
            crate::remote::restart_cf(&st).await;
            oauth_page(true, &format!("Relay развёрнут в вашем аккаунте: {url}"))
        }
        Err(e) => oauth_page(false, &e.to_string()),
    }
}
