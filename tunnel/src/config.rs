use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Everything a phone needs to reach its host, as carried by the single pairing QR.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TunnelConfig {
    /// Identity of the host the QR was made on; the LAN route only trusts an address that answers with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    /// `host:port` pairs on the host's local network, tried first.
    #[serde(default)]
    pub lan: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iroh: Option<IrohRoute>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cf: Option<CfRoute>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IrohRoute {
    /// The host's endpoint id (its public key, as printed by iroh).
    pub id: String,
    /// Home relay the host announced, used when direct paths fail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    /// Direct UDP addresses seen when the QR was made.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addrs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CfRoute {
    /// `https://<worker>.<account>.workers.dev`
    pub url: String,
    /// 32 random bytes, base64url without padding. Never sent to Cloudflare.
    pub psk: String,
}

impl CfRoute {
    pub fn psk_bytes(&self) -> anyhow::Result<[u8; 32]> {
        let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(self.psk.trim())?;
        raw.try_into().map_err(|_| anyhow::anyhow!("relay key must be 32 bytes"))
    }

    /// Public name of the host's room on the relay. Derived, so knowing it reveals nothing about the key.
    pub fn routing_id(&self) -> anyhow::Result<String> {
        Ok(routing_id(&self.psk_bytes()?))
    }
}

pub fn routing_id(psk: &[u8; 32]) -> String {
    let mut h = Sha256::new();
    h.update(b"vetro-route-v1");
    h.update(psk);
    hex::encode(&h.finalize()[..16])
}

pub fn new_psk() -> String {
    use rand::RngCore;
    let mut raw = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut raw);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw)
}

/// What the single pairing QR says, after decoding.
#[derive(Debug, Clone)]
pub struct Pairing {
    pub host_id: String,
    pub host_name: String,
    pub token: String,
    pub expires_at_ms: i64,
    pub tunnel: TunnelConfig,
}

/// Parses `vetromind://pair?v=2&d=<base64url JSON>`.
pub fn parse_pairing_uri(uri: &str) -> anyhow::Result<Pairing> {
    let encoded = uri
        .trim()
        .strip_prefix("vetromind://pair?")
        .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("d=")))
        .ok_or_else(|| anyhow::anyhow!("this is not a Vetro Mind pairing code"))?;
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(encoded)?;
    let body: serde_json::Value = serde_json::from_slice(&raw)?;
    if body["v"] != 2 {
        anyhow::bail!("pairing code version {} is not supported", body["v"]);
    }
    let text = |key: &str| body[key].as_str().map(str::to_string).ok_or_else(|| anyhow::anyhow!("pairing code lacks {key}"));
    Ok(Pairing {
        host_id: text("host_id")?,
        host_name: body["host_name"].as_str().unwrap_or("Vetro Mind").to_string(),
        token: text("token")?,
        expires_at_ms: body["exp"].as_i64().unwrap_or(0),
        tunnel: serde_json::from_value(body["tunnel"].clone())?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_what_the_host_writes() {
        let body = serde_json::json!({
            "v": 2, "host_id": "vetro-host-x", "host_name": "PC", "token": "t0k", "exp": 1,
            "tunnel": { "host_id": "vetro-host-x", "lan": ["192.168.0.5:11435"],
                        "iroh": { "id": "abc", "addrs": ["192.168.0.5:5555"] },
                        "cf": { "url": "https://r.workers.dev", "psk": new_psk() } }
        });
        let uri = format!("vetromind://pair?v=2&d={}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(body.to_string()));
        let p = parse_pairing_uri(&uri).unwrap();
        assert_eq!(p.token, "t0k");
        assert_eq!(p.tunnel.lan, vec!["192.168.0.5:11435"]);
        assert_eq!(p.tunnel.iroh.unwrap().id, "abc");
        assert!(p.tunnel.cf.unwrap().psk_bytes().is_ok());
        assert!(parse_pairing_uri("vetromind://pair?v=1&host=x").is_err());
        assert!(parse_pairing_uri("https://example.com").is_err());
    }
}
