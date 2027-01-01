use serde::{Deserialize, Serialize};

/// Everything a device needs to reach its host, as carried by the connection code or the local-network QR.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TunnelConfig {
    /// Identity of the host; the LAN route only trusts an address that answers with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    /// `host:port` pairs on the host's local network, tried first.
    #[serde(default)]
    pub lan: Vec<String>,
    /// This device's own bot and key; reaches the host from any network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tg: Option<crate::tg::TgRoute>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A profile saved by an earlier version may still name routes that no longer exist.
    #[test]
    fn reads_a_saved_profile_with_removed_routes() {
        let old = r#"{"lan":["192.168.0.5:11435"],"iroh":{"id":"abc"},"cf":{"url":"https://r.workers.dev","psk":"k"}}"#;
        let cfg: TunnelConfig = serde_json::from_str(old).unwrap();
        assert_eq!(cfg.lan, vec!["192.168.0.5:11435"]);
        assert!(cfg.tg.is_none());
    }
}
