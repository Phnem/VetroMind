//! iroh route: QUIC by public key. One QUIC connection per phone, one bidirectional stream per HTTP connection.

use crate::config::IrohRoute;
use crate::Stream;
use anyhow::{anyhow, Context, Result};
use iroh::endpoint::{presets, Connection};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, SecretKey, TransportAddr};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

pub const ALPN: &[u8] = b"vetro/tunnel/1";

/// Options that differ between production and loopback tests.
#[derive(Default, Clone)]
pub struct Options {
    /// Talk to no relay and no address-lookup service; peers must be given direct addresses.
    pub offline: bool,
}

fn builder(opts: &Options) -> iroh::endpoint::Builder {
    if opts.offline {
        Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled)
    } else {
        Endpoint::builder(presets::N0)
    }
}

/// The host's long-lived endpoint. Its secret key is generated once and stored by the caller.
pub struct IrohHost {
    pub endpoint: Endpoint,
}

impl IrohHost {
    pub async fn start(secret: [u8; 32], opts: Options) -> Result<Self> {
        let endpoint = builder(&opts)
            .secret_key(SecretKey::from_bytes(&secret))
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .map_err(|e| anyhow!("iroh could not start: {e}"))?;
        Ok(Self { endpoint })
    }

    pub fn id(&self) -> String {
        self.endpoint.id().to_string()
    }

    /// What goes into the QR: home relay and direct addresses known right now.
    pub fn route(&self) -> IrohRoute {
        let addr = self.endpoint.addr();
        let relay = addr.relay_urls().next().map(|r| r.to_string());
        let addrs = addr.ip_addrs().map(|a| a.to_string()).collect();
        IrohRoute { id: self.id(), relay, addrs }
    }

    /// Wait until a home relay answers (needs the internet) or give up.
    pub async fn online(&self, wait: Duration) -> bool {
        tokio::time::timeout(wait, self.endpoint.online()).await.is_ok()
    }

    /// Serves every stream every peer opens. The caller decides what a stream carries.
    pub fn spawn_accept<F>(&self, serve: F)
    where
        F: Fn(Box<dyn Stream>) + Send + Sync + 'static,
    {
        let endpoint = self.endpoint.clone();
        let serve = Arc::new(serve);
        tokio::spawn(async move {
            while let Some(incoming) = endpoint.accept().await {
                let serve = serve.clone();
                tokio::spawn(async move {
                    let Ok(conn) = incoming.await else { return };
                    while let Ok((send, recv)) = conn.accept_bi().await {
                        serve(Box::new(tokio::io::join(recv, send)));
                    }
                });
            }
        });
    }
}

/// Phone side: keeps one connection to the host and opens a stream per request.
pub struct IrohClient {
    endpoint: Endpoint,
    target: EndpointAddr,
    conn: Mutex<Option<Connection>>,
}

impl IrohClient {
    pub async fn new(route: &IrohRoute, opts: Options) -> Result<Self> {
        let endpoint = builder(&opts).bind().await.map_err(|e| anyhow!("iroh could not start: {e}"))?;
        let id: EndpointId = route.id.parse().map_err(|e| anyhow!("bad host id in the QR: {e}"))?;
        let mut addrs: Vec<TransportAddr> = route
            .addrs
            .iter()
            .filter_map(|a| a.parse::<SocketAddr>().ok())
            .map(TransportAddr::Ip)
            .collect();
        if let Some(relay) = route.relay.as_deref().and_then(|r| r.parse::<RelayUrl>().ok()) {
            addrs.push(TransportAddr::Relay(relay));
        }
        Ok(Self { endpoint, target: EndpointAddr::from_parts(id, addrs), conn: Mutex::new(None) })
    }

    async fn connection(&self) -> Result<Connection> {
        let mut slot = self.conn.lock().await;
        if let Some(conn) = slot.as_ref() {
            if conn.close_reason().is_none() {
                return Ok(conn.clone());
            }
        }
        let conn = self
            .endpoint
            .connect(self.target.clone(), ALPN)
            .await
            .map_err(|e| anyhow!("host is not reachable over iroh: {e}"))?;
        *slot = Some(conn.clone());
        Ok(conn)
    }

    pub async fn open(&self) -> Result<Box<dyn Stream>> {
        let conn = self.connection().await?;
        match conn.open_bi().await {
            Ok((send, recv)) => Ok(Box::new(tokio::io::join(recv, send))),
            Err(_) => {
                // The cached connection died between calls: dial again once.
                *self.conn.lock().await = None;
                let (send, recv) = self.connection().await?.open_bi().await.context("could not open an iroh stream")?;
                Ok(Box::new(tokio::io::join(recv, send)))
            }
        }
    }

    pub async fn close(&self) {
        self.endpoint.close().await;
    }
}
