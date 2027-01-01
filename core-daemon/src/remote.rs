//! Remote access of the host: the Telegram bots and the optional local-network address.
//!
//! What arrives through Telegram is an ordinary HTTP/1.1 connection to this same API, served in-process with a
//! synthetic non-loopback peer address (see `telegram`), so `require_client` treats it as remote and insists on a
//! paired-device token exactly as it does for the LAN.

use crate::api::AppState;
use crate::pairing::detect_lan_ip;
use std::sync::Arc;
use vetro_tunnel::TunnelConfig;

#[derive(Default)]
pub struct RemoteAccess {
    pub telegram: crate::telegram::Hub,
}

/// Starts everything that is configured. Called once at boot; failures are recorded for the setup screen, not fatal.
pub async fn start(state: &Arc<AppState>) {
    vetro_tunnel::install_crypto_provider();
    crate::telegram::start(state);
}

/// The local-network way in, for the QR that offers it as a fallback.
pub fn tunnel_config(state: &Arc<AppState>) -> TunnelConfig {
    let settings = state.db.load_settings().unwrap_or_default();
    let lan = if settings.lan_remote_enabled || state.primary_is_wildcard {
        detect_lan_ip().map(|ip| vec![format!("{ip}:{}", state.bind_port)]).unwrap_or_default()
    } else {
        Vec::new()
    };
    TunnelConfig { host_id: Some(state.pairing.host_id().to_string()), lan, tg: None }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::api::build_router;
    use crate::backends::BackendManager;
    use crate::cloud::Cloud;
    use crate::config::HostPaths;
    use crate::db::Database;
    use crate::pairing::PairingManager;
    use crate::secrets::SecretStore;
    use axum::extract::ConnectInfo;
    use axum::Extension;
    use hyper_util::rt::{TokioExecutor, TokioIo};
    use hyper_util::server::conn::auto::Builder as ConnBuilder;
    use hyper_util::service::TowerToHyperService;
    use reqwest::Client;
    use serde_json::json;
    use std::net::SocketAddr;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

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

    /// One request arriving the way a tunnelled one does: from a peer that is neither this machine nor the LAN.
    async fn ask(state: &Arc<AppState>, request: &str) -> String {
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        let peer = SocketAddr::from(([100, 64, 0, 1], 0));
        let app = build_router(state.clone()).layer(Extension(ConnectInfo(peer)));
        tokio::spawn(async move {
            let _ = ConnBuilder::new(TokioExecutor::new())
                .serve_connection_with_upgrades(TokioIo::new(server), TowerToHyperService::new(app))
                .await;
        });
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
    }
}
