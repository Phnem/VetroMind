//! The client's loopback proxy. The app's HTTP client talks to `127.0.0.1:<port>`; for every connection the proxy picks
//! a route to the host (LAN when it works, Telegram otherwise), remembers what failed and falls back.

use crate::config::TunnelConfig;
use crate::{install_crypto_provider, tg, Stream};
use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteKind {
    Lan,
    Telegram,
}

/// In the order they are tried.
const ALL: [RouteKind; 2] = [RouteKind::Lan, RouteKind::Telegram];
const NONE: u8 = u8::MAX;
/// A route that just failed is tried last for this long, so a dead LAN address does not delay every request.
const COOLDOWN: Duration = Duration::from_secs(20);
/// Telegram always opens, so the LAN is retried more rarely while Telegram can carry the traffic.
const COOLDOWN_WITH_TELEGRAM: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Serialize)]
pub struct RouteState {
    pub kind: RouteKind,
    pub configured: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TunnelStatus {
    pub port: u16,
    pub active: Option<RouteKind>,
    pub routes: Vec<RouteState>,
}

struct Shared {
    cfg: TunnelConfig,
    telegram: Mutex<Option<tg::Connector>>,
    last_ok: AtomicU8,
    failed_at: Mutex<[Option<Instant>; 2]>,
    errors: Mutex<[Option<String>; 2]>,
}

pub struct Tunnel {
    pub port: u16,
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

impl Tunnel {
    pub async fn start(cfg: TunnelConfig) -> Result<Tunnel> {
        install_crypto_provider();
        if cfg.lan.is_empty() && cfg.tg.is_none() {
            bail!("the code carries no route to the host");
        }
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(Shared {
            cfg,
            telegram: Mutex::new(None),
            last_ok: AtomicU8::new(NONE),
            failed_at: Mutex::new([None; 2]),
            errors: Mutex::new([None, None]),
        });
        let loop_shared = shared.clone();
        let task = tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let shared = loop_shared.clone();
                tokio::spawn(async move {
                    let _ = sock.set_nodelay(true);
                    let _ = bridge(shared, sock).await;
                });
            }
        });
        Ok(Tunnel { port, shared, task })
    }

    pub async fn status(&self) -> TunnelStatus {
        let errors = self.shared.errors.lock().await.clone();
        let last = self.shared.last_ok.load(Ordering::Relaxed);
        TunnelStatus {
            port: self.port,
            active: ALL.get(last as usize).copied(),
            routes: ALL
                .iter()
                .enumerate()
                .map(|(i, kind)| RouteState {
                    kind: *kind,
                    configured: self.shared.configured(*kind),
                    error: errors[i].clone(),
                })
                .collect(),
        }
    }

    pub fn stop(self) {
        self.task.abort();
    }
}

async fn bridge(shared: Arc<Shared>, mut sock: TcpStream) -> Result<()> {
    let mut stream = shared.open().await?;
    tokio::io::copy_bidirectional(&mut sock, &mut stream).await?;
    let _ = sock.shutdown().await;
    Ok(())
}

impl Shared {
    fn configured(&self, kind: RouteKind) -> bool {
        match kind {
            RouteKind::Lan => !self.cfg.lan.is_empty(),
            RouteKind::Telegram => self.cfg.tg.is_some(),
        }
    }

    async fn open(&self) -> Result<Box<dyn Stream>> {
        let now = Instant::now();
        let failed = *self.failed_at.lock().await;
        let cooldown = if self.cfg.tg.is_some() { COOLDOWN_WITH_TELEGRAM } else { COOLDOWN };
        let mut order: Vec<usize> = (0..ALL.len()).filter(|i| self.configured(ALL[*i])).collect();
        // A recently failed route goes last; the stable sort keeps the LAN first otherwise.
        order.sort_by_key(|i| failed[*i].is_some_and(|t| now.duration_since(t) < cooldown));
        let mut problems = Vec::new();
        for i in order {
            match self.try_route(ALL[i]).await {
                Ok(stream) => {
                    self.last_ok.store(i as u8, Ordering::Relaxed);
                    self.errors.lock().await[i] = None;
                    return Ok(stream);
                }
                Err(e) => {
                    self.failed_at.lock().await[i] = Some(Instant::now());
                    let text = format!("{e:#}");
                    self.errors.lock().await[i] = Some(text.clone());
                    problems.push(format!("{:?}: {text}", ALL[i]));
                }
            }
        }
        Err(anyhow!("host is unreachable ({})", problems.join("; ")))
    }

    async fn try_route(&self, kind: RouteKind) -> Result<Box<dyn Stream>> {
        match kind {
            RouteKind::Lan => {
                let mut last = anyhow!("no LAN address");
                for addr in &self.cfg.lan {
                    match tokio::time::timeout(Duration::from_millis(1500), TcpStream::connect(addr)).await {
                        Ok(Ok(sock)) => {
                            // A private address can belong to someone else's network: only trust it if the thing
                            // behind it says it is this host.
                            if self.is_our_host(addr).await {
                                return Ok(Box::new(sock));
                            }
                            last = anyhow!("{addr} answers but is not this host");
                        }
                        Ok(Err(e)) => last = e.into(),
                        Err(_) => last = anyhow!("{addr} did not answer"),
                    }
                }
                Err(last)
            }
            RouteKind::Telegram => {
                let route = self.cfg.tg.as_ref().ok_or_else(|| anyhow!("no Telegram route"))?;
                let link = {
                    let mut slot = self.telegram.lock().await;
                    if slot.is_none() {
                        *slot = Some(tg::connect(route)?);
                    }
                    slot.as_ref().unwrap().clone()
                };
                Ok(Box::new(link.open().await?))
            }
        }
    }

    async fn is_our_host(&self, addr: &str) -> bool {
        let Some(want) = self.cfg.host_id.as_deref().filter(|h| !h.is_empty()) else { return true };
        let probe = async {
            let mut sock = TcpStream::connect(addr).await.ok()?;
            sock.write_all(b"GET /api/v1/health HTTP/1.0\r\nHost: probe\r\n\r\n").await.ok()?;
            let mut body = Vec::new();
            sock.take(4096).read_to_end(&mut body).await.ok()?;
            let text = String::from_utf8_lossy(&body);
            Some(text.contains("\"service\":\"vetro-hostd\"") && text.contains(&format!("\"host_id\":\"{want}\"")))
        };
        matches!(tokio::time::timeout(Duration::from_millis(1500), probe).await, Ok(Some(true)))
    }
}
