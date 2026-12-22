//! Remote access of the host: the iroh endpoint, the Cloudflare agent and the one QR that carries every route.
//!
//! Streams that arrive over iroh or the Cloudflare relay are ordinary HTTP/1.1 connections to this same API. They are
//! served in-process with a synthetic non-loopback peer address, so `require_client` treats them as remote and insists
//! on a paired-device token exactly as it does for the LAN.

use crate::api::{build_router, AppState};
use crate::pairing::detect_lan_ip as detect_lan_ip_public;
use anyhow::{anyhow, Result};
use axum::extract::ConnectInfo;
use axum::Extension;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as ConnBuilder;
use hyper_util::service::TowerToHyperService;
use serde::Serialize;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::task::JoinHandle;
use vetro_tunnel::cf::{run_agent, AgentStatus, HostRelay};
use vetro_tunnel::iroh_link::{IrohHost, Options};
use vetro_tunnel::{CfRoute, TunnelConfig};

/// Shown as the peer of tunnelled requests. 100.64.0.0/10 is carrier-grade NAT space: never loopback, never LAN.
const IROH_PEER: [u8; 4] = [100, 64, 0, 1];
const RELAY_PEER: [u8; 4] = [100, 64, 0, 2];

#[derive(Default)]
pub struct RemoteAccess {
    iroh: tokio::sync::Mutex<Option<Arc<IrohHost>>>,
    iroh_error: Mutex<String>,
    cf_task: Mutex<Option<JoinHandle<()>>>,
    pub cf_status: Arc<AgentStatus>,
}

/// Serves one tunnelled connection with the host's own router.
pub fn serve_stream<S>(state: &Arc<AppState>, io: S, peer: [u8; 4])
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let app = build_router(state.clone()).layer(Extension(ConnectInfo(SocketAddr::from((peer, 0)))));
    tokio::spawn(async move {
        let _ = ConnBuilder::new(TokioExecutor::new())
            .serve_connection_with_upgrades(TokioIo::new(io), TowerToHyperService::new(app))
            .await;
    });
}

fn secret_32(state: &AppState, key: &str) -> Result<[u8; 32]> {
    if let Some(text) = state.secrets.get(key) {
        if let Ok(raw) = hex::decode(text.trim()) {
            if let Ok(arr) = <[u8; 32]>::try_from(raw) {
                return Ok(arr);
            }
        }
    }
    use rand::RngCore;
    let mut fresh = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut fresh);
    state.secrets.set(key, &hex::encode(fresh))?;
    Ok(fresh)
}

/// The 32-byte key the Cloudflare route is encrypted with. It lives in the OS keychain and travels only in the QR.
pub fn relay_key(state: &AppState) -> Result<[u8; 32]> {
    secret_32(state, "relay_e2e_key")
}

/// Starts everything that is configured. Called once at boot; failures are recorded for the setup screen, not fatal.
pub async fn start(state: &Arc<AppState>) {
    vetro_tunnel::install_crypto_provider();
    start_iroh(state).await;
    restart_cf(state).await;
}

async fn start_iroh(state: &Arc<AppState>) {
    let outcome = async {
        let secret = secret_32(state, "iroh_secret_key")?;
        let host = IrohHost::start(secret, Options::default()).await?;
        let serving = state.clone();
        host.spawn_accept(move |stream| serve_stream(&serving, stream, IROH_PEER));
        Ok::<_, anyhow::Error>(Arc::new(host))
    }
    .await;
    match outcome {
        Ok(host) => {
            tracing::info!("iroh endpoint {} is up", host.id());
            state.remote.iroh_error.lock().unwrap().clear();
            *state.remote.iroh.lock().await = Some(host);
        }
        Err(e) => {
            tracing::warn!("iroh did not start: {e:#}");
            *state.remote.iroh_error.lock().unwrap() = format!("{e:#}");
        }
    }
}

/// (Re)starts the standing connection to the user's Worker after a deploy, a removal or a settings change.
pub async fn restart_cf(state: &Arc<AppState>) {
    if let Some(old) = state.remote.cf_task.lock().unwrap().take() {
        old.abort();
    }
    state.remote.cf_status.connected.store(false, Ordering::Relaxed);
    let Ok(settings) = state.db.load_settings() else { return };
    let (Some(token), true) = (state.secrets.get("relay_auth_token"), !settings.cloud_relay_url.is_empty()) else {
        return;
    };
    if !settings.cloud_relay_enabled {
        return;
    }
    let Ok(psk) = relay_key(state) else { return };
    let relay = HostRelay { url: settings.cloud_relay_url.clone(), relay_token: token, psk };
    let serving = state.clone();
    let status = state.remote.cf_status.clone();
    let task = tokio::spawn(run_agent(relay, status, move |stream| serve_stream(&serving, stream, RELAY_PEER)));
    *state.remote.cf_task.lock().unwrap() = Some(task);
}

/// Everything a phone needs, for the one QR.
pub async fn tunnel_config(state: &Arc<AppState>) -> TunnelConfig {
    let settings = state.db.load_settings().unwrap_or_default();
    let lan = if settings.lan_remote_enabled || state.primary_is_wildcard {
        detect_lan_ip_public().map(|ip| vec![format!("{ip}:{}", state.bind_port)]).unwrap_or_default()
    } else {
        Vec::new()
    };
    let iroh = state.remote.iroh.lock().await.as_ref().map(|h| {
        let mut route = h.route();
        route.addrs = prefer_private(route.addrs);
        route
    });
    let cf = if settings.cloud_relay_enabled && !settings.cloud_relay_url.is_empty() {
        relay_key(state).ok().map(|key| CfRoute { url: settings.cloud_relay_url.clone(), psk: base64_url(&key) })
    } else {
        None
    };
    TunnelConfig { host_id: Some(state.pairing.host_id().to_string()), lan, iroh, cf }
}

fn base64_url(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// The QR must stay small: keep a handful of IPv4 addresses, private ones first.
fn prefer_private(addrs: Vec<String>) -> Vec<String> {
    let mut parsed: Vec<SocketAddr> =
        addrs.iter().filter_map(|a| a.parse().ok()).filter(|a: &SocketAddr| a.is_ipv4()).collect();
    parsed.sort_by_key(|a| !matches!(a.ip(), std::net::IpAddr::V4(v4) if v4.is_private()));
    parsed.into_iter().take(4).map(|a| a.to_string()).collect()
}

#[derive(Serialize)]
pub struct RouteStatus {
    pub ok: bool,
    pub detail: String,
}

#[derive(Serialize)]
pub struct RemoteStatus {
    /// True only when all three routes work: the app does not open its main screen before that.
    pub ready: bool,
    pub lan: RouteStatus,
    pub iroh: RouteStatus,
    pub cloudflare: RouteStatus,
    pub iroh_endpoint_id: Option<String>,
    pub cloudflare_url: Option<String>,
    /// A Cloudflare OAuth client is configured, so the one-button sign-in can be offered.
    pub cloudflare_oauth_available: bool,
}

pub async fn status(state: &Arc<AppState>) -> RemoteStatus {
    let settings = state.db.load_settings().unwrap_or_default();

    let lan_ip = detect_lan_ip_public();
    let lan_on = settings.lan_remote_enabled || state.primary_is_wildcard;
    let lan_listening = state.primary_is_wildcard || state.lan_listener.lock().await.is_some();
    let lan = match (&lan_ip, lan_on, lan_listening) {
        (Some(ip), true, true) => {
            RouteStatus { ok: true, detail: format!("Слушаю {ip}:{} для устройств в этой сети", state.bind_port) }
        }
        (None, _, _) => {
            RouteStatus { ok: false, detail: "Не нашёл сетевой адрес этого ПК. Подключитесь к Wi-Fi или Ethernet".into() }
        }
        _ => RouteStatus { ok: false, detail: "Доступ по локальной сети выключен".into() },
    };

    let host = state.remote.iroh.lock().await.clone();
    let iroh_id = host.as_ref().map(|h| h.id());
    let iroh = match &host {
        Some(h) if h.route().relay.is_some() => {
            RouteStatus { ok: true, detail: "Прямой P2P-канал готов, реле подключено".into() }
        }
        Some(_) => RouteStatus { ok: false, detail: "P2P запущен, но нет связи с реле iroh. Проверьте интернет".into() },
        None => {
            let err = state.remote.iroh_error.lock().unwrap().clone();
            RouteStatus { ok: false, detail: if err.is_empty() { "P2P ещё запускается".into() } else { err } }
        }
    };

    let configured = settings.cloud_relay_enabled
        && !settings.cloud_relay_url.is_empty()
        && state.secrets.get("relay_auth_token").is_some();
    let connected = state.remote.cf_status.connected.load(Ordering::Relaxed);
    let cloudflare = if !configured {
        RouteStatus { ok: false, detail: "Cloudflare не подключён".into() }
    } else if connected {
        RouteStatus { ok: true, detail: "Relay в вашем аккаунте Cloudflare на связи".into() }
    } else {
        let err = state.remote.cf_status.last_error.lock().unwrap().clone();
        RouteStatus { ok: false, detail: if err.is_empty() { "Подключаюсь к relay…".into() } else { err } }
    };

    RemoteStatus {
        ready: lan.ok && iroh.ok && cloudflare.ok,
        lan,
        iroh,
        cloudflare,
        iroh_endpoint_id: iroh_id,
        cloudflare_url: configured.then(|| settings.cloud_relay_url.clone()),
        cloudflare_oauth_available: crate::cf_oauth::client_id(state).is_some(),
    }
}

/// A phone's journey, rehearsed on the host itself: go out through the user's Worker, come back in through the agent
/// and ask this API for its health. Proves the Worker, the key and the agent at once.
pub async fn selftest_cf(state: &Arc<AppState>) -> Result<String> {
    let tunnel = tunnel_config(state).await;
    let route = tunnel.cf.ok_or_else(|| anyhow!("Cloudflare не подключён"))?;
    let mut stream = tokio::time::timeout(Duration::from_secs(20), vetro_tunnel::cf::connect_stream(&route))
        .await
        .map_err(|_| anyhow!("relay не ответил за 20 секунд"))??;
    stream.write_all(b"GET /api/v1/health HTTP/1.1\r\nHost: self-test\r\nConnection: close\r\n\r\n").await?;
    let mut reply = Vec::new();
    tokio::time::timeout(Duration::from_secs(20), stream.read_to_end(&mut reply))
        .await
        .map_err(|_| anyhow!("хост не ответил через relay"))??;
    let text = String::from_utf8_lossy(&reply);
    if text.starts_with("HTTP/1.1 200") && text.contains("vetro-hostd") {
        Ok(route.url)
    } else {
        Err(anyhow!("через relay пришёл неожиданный ответ: {}", text.lines().next().unwrap_or("")))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::backends::BackendManager;
    use crate::cloud::Cloud;
    use crate::config::HostPaths;
    use crate::db::Database;
    use crate::pairing::PairingManager;
    use crate::secrets::SecretStore;
    use reqwest::Client;
    use serde_json::json;

    pub(crate) fn test_state() -> (tempfile::TempDir, Arc<AppState>) {
        let dir = tempfile::tempdir().unwrap();
        let paths = HostPaths::from_data_dir(dir.path().into()).unwrap();
        let hw = serde_json::from_value(json!({"os":"test","arch":"x","cpu":{"brand":"","physical_cores":1,
            "logical_cores":1,"usage_percent":0.0},"ram_total_mb":1,"ram_used_mb":0,"ram_available_mb":1,
            "gpus":[],"storage":{"mount_point":"","total_bytes":0,"available_bytes":0},
            "available_accelerators":[],"sampled_at_ms":0}))
        .unwrap();
        let state = AppState {
            cloud: Cloud::new(true).unwrap(),
            db: Database::in_memory().unwrap(),
            bind_port: 11435,
            primary_is_wildcard: false,
            http: Client::new(),
            secrets: SecretStore::in_memory(),
            backends: BackendManager::new(Client::new(), paths.engines_dir.clone()),
            paths,
            pairing: PairingManager::new("vetro-host-test".into()),
            hardware: std::sync::RwLock::new(hw),
            download_cancels: Default::default(),
            events_tx: tokio::sync::broadcast::channel(1).0,
            lan_listener: tokio::sync::Mutex::new(None),
            remote: Default::default(),
            agent: Default::default(),
            mcp: Default::default(),
            sites: Default::default(),
            gateway: Default::default(),
            voice: Default::default(),
            engine_install: Default::default(),
            inference: Default::default(),
        };
        (dir, Arc::new(state))
    }

    async fn ask(state: &Arc<AppState>, request: &str) -> String {
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        serve_stream(state, server, IROH_PEER);
        client.write_all(request.as_bytes()).await.unwrap();
        let mut reply = Vec::new();
        tokio::time::timeout(Duration::from_secs(10), client.read_to_end(&mut reply)).await.unwrap().unwrap();
        String::from_utf8_lossy(&reply).into_owned()
    }

    #[tokio::test]
    async fn tunnelled_requests_are_remote_even_when_they_claim_to_be_local() {
        let (_dir, state) = test_state();
        let health = ask(&state, "GET /api/v1/health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await;
        assert!(health.starts_with("HTTP/1.1 200"), "{health}");
        assert!(health.contains("\"service\":\"vetro-hostd\"") && health.contains("\"host_id\":\"vetro-host-test\""));
        // A phone cannot pass for the desktop app by sending Host: 127.0.0.1.
        let settings = ask(&state, "GET /api/v1/settings HTTP/1.1\r\nHost: 127.0.0.1:11435\r\nConnection: close\r\n\r\n").await;
        assert!(settings.starts_with("HTTP/1.1 401"), "{settings}");
        let qr = ask(&state, "POST /api/v1/pairing/qr HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        assert!(qr.starts_with("HTTP/1.1 403"), "{qr}");
        let deploy = ask(&state, "POST /api/v1/cloudflare/relay/deploy HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").await;
        assert!(!deploy.starts_with("HTTP/1.1 200"), "{deploy}");
    }

    #[tokio::test]
    async fn one_qr_carries_every_route() {
        use base64::Engine;
        let (_dir, state) = test_state();
        let mut settings = state.db.load_settings().unwrap();
        settings.cloud_relay_enabled = true;
        settings.cloud_relay_url = "https://relay.example.workers.dev".into();
        state.db.save_settings(&settings).unwrap();
        let tunnel = tunnel_config(&state).await;
        assert_eq!(tunnel.host_id.as_deref(), Some("vetro-host-test"));
        let cf = tunnel.cf.clone().expect("relay route");
        assert_eq!(cf.psk_bytes().unwrap(), relay_key(&state).unwrap(), "QR key is the key kept in the keychain");

        let qr = state.pairing.generate_qr(state.bind_port, &settings, tunnel);
        let encoded = qr.qr_uri.split("&d=").nth(1).expect("v2 payload");
        let body: serde_json::Value =
            serde_json::from_slice(&base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(encoded).unwrap()).unwrap();
        assert_eq!(body["v"], 2);
        assert_eq!(body["token"], qr.one_time_token);
        assert_eq!(body["tunnel"]["cf"]["url"], "https://relay.example.workers.dev");
        assert_eq!(body["tunnel"]["cf"]["psk"], cf.psk);
        assert!(qr.qr_uri.len() < 1500, "the QR must stay scannable: {} chars", qr.qr_uri.len());
    }

    /// The desktop app sends back the settings it read at start. Deploying the relay after that must survive it.
    #[tokio::test]
    async fn a_stale_settings_save_on_the_host_keeps_the_relay() {
        let (_dir, state) = test_state();
        let stale = serde_json::to_string(&state.db.load_settings().unwrap()).unwrap();
        let mut settings = state.db.load_settings().unwrap();
        settings.cloud_relay_enabled = true;
        settings.cloud_relay_url = "https://mine.workers.dev".into();
        state.db.save_settings(&settings).unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = crate::api::build_router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let reply = Client::new().put(format!("http://{address}/api/v1/settings"))
            .header("content-type", "application/json").body(stale).send().await.unwrap();
        assert!(reply.status().is_success(), "{}", reply.status());
        server.abort();

        let after = state.db.load_settings().unwrap();
        assert_eq!(after.cloud_relay_url, "https://mine.workers.dev");
        assert!(after.cloud_relay_enabled);
    }

    #[tokio::test]
    async fn a_paired_phone_cannot_repoint_the_relay() {
        let (_dir, state) = test_state();
        let mut settings = state.db.load_settings().unwrap();
        settings.cloud_relay_enabled = true;
        settings.cloud_relay_url = "https://mine.workers.dev".into();
        state.db.save_settings(&settings).unwrap();
        let token = state.pairing.generate_qr(state.bind_port, &settings, Default::default()).one_time_token;

        let body = format!("{{\"one_time_token\":\"{token}\",\"app_name\":\"t\",\"device_name\":\"t\",\"public_key_b64\":\"AA\"}}");
        let paired = ask(&state, &format!("POST /api/v1/pairing/complete HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())).await;
        let access = paired.split("\"access_token\":\"").nth(1).and_then(|t| t.split('"').next()).expect("token").to_string();

        let mut evil = settings.clone();
        evil.cloud_relay_url = "https://evil.example".into();
        evil.cloud_relay_enabled = false;
        let json = serde_json::to_string(&evil).unwrap();
        let reply = ask(&state, &format!("PUT /api/v1/settings HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {access}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}", json.len())).await;
        assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
        let after = state.db.load_settings().unwrap();
        assert_eq!(after.cloud_relay_url, "https://mine.workers.dev");
        assert!(after.cloud_relay_enabled);
    }
}
