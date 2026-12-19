use crate::config::AppSettings;
use vetro_tunnel::TunnelConfig;
use base64::Engine;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;

/// Краткоживущий одноразовый QR-код для сопряжения Vetro Remote Client / Vetro Collection (док. 04, раздел 10.1).
/// Не содержит закрытых ключей!
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingQrPayload {
    pub protocol_version: u32,
    pub host_id: String,
    pub host_name: String,
    pub lan_url: String,
    pub relay_url: Option<String>,
    pub host_pubkey_fingerprint: String,
    pub one_time_token: String,
    pub expires_at_ms: i64,
    pub qr_uri: String,
    /// Every route to this host (LAN, iroh, Cloudflare) in one place; the QR carries the same data.
    pub tunnel: TunnelConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkDiagnosticItem {
    pub route: String, // "lan" | "direct_remote" | "cloud_relay"
    pub label: String,
    pub status: String, // "ready" | "disabled" | "unreachable" | "fallback_active"
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkDiagnosticsReport {
    pub active_route: String,
    pub e2ee_enabled: bool,
    pub items: Vec<NetworkDiagnosticItem>,
    pub checked_at_ms: i64,
}

struct PendingToken {
    expires_at_ms: i64,
    consumed: bool,
}

pub struct PairingManager {
    host_id: String,
    host_fingerprint: String,
    tokens: Mutex<HashMap<String, PendingToken>>,
}

impl PairingManager {
    pub fn new(host_id: String) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(host_id.as_bytes());
        hasher.update(b":vetro-host-identity-v1");
        let fp = hex::encode(hasher.finalize());
        Self {
            host_id,
            host_fingerprint: fp[..24].to_string(),
            tokens: Mutex::new(HashMap::new()),
        }
    }

    pub fn host_id(&self) -> &str {
        &self.host_id
    }

    pub fn generate_qr(&self, bind_port: u16, settings: &AppSettings, tunnel: TunnelConfig) -> PairingQrPayload {
        let mut raw = [0u8; 24];
        rand::thread_rng().fill_bytes(&mut raw);
        let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
        let now = chrono::Utc::now().timestamp_millis();
        let expires = now + 5 * 60 * 1000; // 5 минут

        {
            let mut map = self.tokens.lock().unwrap();
            map.retain(|_, v| !v.consumed && v.expires_at_ms > now);
            map.insert(
                token.clone(),
                PendingToken {
                    expires_at_ms: expires,
                    consumed: false,
                },
            );
        }

        let host_name = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "Vetro-Host".to_string());
        let lan_ip = detect_lan_ip().unwrap_or_else(|| "127.0.0.1".to_string());
        let lan_url = format!("http://{lan_ip}:{bind_port}");
        let relay_url = if settings.cloud_relay_enabled && !settings.cloud_relay_url.is_empty() {
            Some(settings.cloud_relay_url.clone())
        } else {
            None
        };

        // One QR for every route. The payload is compact JSON in base64url; `fp` stays for older readers.
        let body = serde_json::json!({
            "v": 2,
            "host_id": self.host_id,
            "host_name": host_name,
            "fp": self.host_fingerprint,
            "token": token,
            "exp": expires,
            "tunnel": tunnel,
        });
        let qr_uri = format!(
            "vetromind://pair?v=2&d={}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(body.to_string())
        );

        PairingQrPayload {
            protocol_version: 1,
            host_id: self.host_id.clone(),
            host_name,
            lan_url,
            relay_url,
            host_pubkey_fingerprint: self.host_fingerprint.clone(),
            one_time_token: token,
            expires_at_ms: expires,
            qr_uri,
            tunnel,
        }
    }

    /// A fresh 256-bit access token for a client that finished pairing, and its stored hash.
    pub fn new_access_token() -> (String, String) {
        let mut raw = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut raw);
        let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
        let hash = Self::token_hash(&token);
        (token, hash)
    }

    pub fn token_hash(token: &str) -> String {
        hex::encode(Sha256::digest(token.as_bytes()))
    }

    pub fn consume_token(&self, token: &str) -> bool {
        let now = chrono::Utc::now().timestamp_millis();
        let mut map = self.tokens.lock().unwrap();
        if let Some(entry) = map.get_mut(token) {
            if !entry.consumed && entry.expires_at_ms > now {
                entry.consumed = true;
                return true;
            }
        }
        false
    }

    pub fn network_diagnostics(
        &self,
        bind_port: u16,
        settings: &AppSettings,
    ) -> NetworkDiagnosticsReport {
        let lan_ip = detect_lan_ip();
        let lan_item = match (&lan_ip, settings.lan_remote_enabled) {
            (Some(ip), true) => NetworkDiagnosticItem {
                route: "lan".into(),
                label: "Локальная сеть (LAN)".into(),
                status: "ready".into(),
                detail: format!("Хост доступен в локальной сети по адресу {ip}:{bind_port} (только для сопряжённых клиентов)."),
            },
            (Some(ip), false) => NetworkDiagnosticItem {
                route: "lan".into(),
                label: "Локальная сеть (LAN)".into(),
                status: "disabled".into(),
                detail: format!("Локальный адрес {ip}, но удалённый LAN-доступ выключен в настройках безопасности (слушается только 127.0.0.1)."),
            },
            (None, _) => NetworkDiagnosticItem {
                route: "lan".into(),
                label: "Локальная сеть (LAN)".into(),
                status: "unreachable".into(),
                detail: "Локальный сетевой интерфейс не обнаружен.".into(),
            },
        };

        let relay_item = if settings.cloud_relay_enabled && !settings.cloud_relay_url.is_empty() {
            NetworkDiagnosticItem {
                route: "cloud_relay".into(),
                label: "Облачный Relay (BYOC / E2EE)".into(),
                status: "ready".into(),
                detail: format!(
                    "Автоматический fallback через {} со сквозным шифрованием (relay не читает трафик).",
                    settings.cloud_relay_url
                ),
            }
        } else {
            NetworkDiagnosticItem {
                route: "cloud_relay".into(),
                label: "Облачный Relay (BYOC / E2EE)".into(),
                status: "disabled".into(),
                detail: "Не настроен. Укажите URL собственного Cloudflare Workers relay для доступа вне дома.".into(),
            }
        };

        let active_route = if settings.lan_remote_enabled {
            "lan".to_string()
        } else if settings.cloud_relay_enabled && !settings.cloud_relay_url.is_empty() {
            "cloud_relay".to_string()
        } else {
            "localhost_only".to_string()
        };

        NetworkDiagnosticsReport {
            active_route,
            e2ee_enabled: true,
            items: vec![lan_item, relay_item],
            checked_at_ms: chrono::Utc::now().timestamp_millis(),
        }
    }
}

pub fn detect_lan_ip() -> Option<String> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    let addr = sock.local_addr().ok()?;
    let ip = addr.ip();
    if ip.is_loopback() {
        return None;
    }
    Some(ip.to_string())
}
