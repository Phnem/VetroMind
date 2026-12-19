//! Cloudflare route. The Worker in the owner's account pipes two WebSockets together and never sees plaintext:
//! the phone opens `/s/<sid>`, the host's standing agent connection is told `open <sid>` and answers with `/h/<sid>`,
//! then both ends run an AES-GCM handshake keyed by the pre-shared key from the QR.

use crate::config::{routing_id, CfRoute};
use crate::crypt::{Cipher, Opener, Sealer, NONCE_LEN};
use anyhow::{anyhow, bail, Context, Result};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use rand::RngCore;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const FRAME: usize = 16 * 1024;
type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

fn ws_url(base: &str, path: &str) -> Result<String> {
    let base = base.trim().trim_end_matches('/');
    let swapped = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("http://") {
        // Plain ws:// would carry the relay token in the clear: only for a Worker running on this machine.
        let host = rest.split(['/', ':']).next().unwrap_or("");
        if !matches!(host, "127.0.0.1" | "localhost") && !rest.starts_with("[::1]") {
            bail!("relay address must be https:// (http:// is only for a Worker on this machine)");
        }
        format!("ws://{rest}")
    } else {
        bail!("relay address must start with http:// or https://");
    };
    Ok(format!("{swapped}{path}"))
}

async fn dial(url: &str, auth: Option<&str>) -> Result<Ws> {
    let mut request = url.into_client_request()?;
    if let Some(token) = auth {
        request.headers_mut().insert("x-vetro-auth", HeaderValue::from_str(token)?);
    }
    let (ws, _) = tokio::time::timeout(Duration::from_secs(12), tokio_tungstenite::connect_async(request))
        .await
        .context("relay did not answer in time")?
        .context("relay refused the connection")?;
    Ok(ws)
}

async fn next_text(ws: &mut Ws, wanted: &str) -> Result<()> {
    let wait = async {
        while let Some(msg) = ws.next().await {
            match msg? {
                Message::Text(t) if t.as_str() == wanted => return Ok(()),
                Message::Close(_) => bail!("relay closed the stream: the host is offline"),
                _ => {}
            }
        }
        bail!("relay closed the stream")
    };
    tokio::time::timeout(Duration::from_secs(12), wait).await.context("host did not answer through the relay")?
}

async fn next_binary(ws: &mut Ws) -> Result<Vec<u8>> {
    let wait = async {
        while let Some(msg) = ws.next().await {
            match msg? {
                Message::Binary(b) => return Ok(b.to_vec()),
                Message::Close(_) => bail!("relay closed during the handshake"),
                _ => {}
            }
        }
        bail!("relay closed during the handshake")
    };
    tokio::time::timeout(Duration::from_secs(12), wait).await.context("handshake timed out")?
}

/// Phone side: open one encrypted stream to the host through the relay.
pub async fn connect_stream(route: &CfRoute) -> Result<DuplexStream> {
    let psk = route.psk_bytes()?;
    let mut sid = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut sid);
    let url = ws_url(&route.url, &format!("/s/{}?rt={}", hex::encode(sid), routing_id(&psk)))?;
    let mut ws = dial(&url, None).await?;
    next_text(&mut ws, "ready").await?;

    let mut client_nonce = [0u8; NONCE_LEN];
    rand::thread_rng().fill_bytes(&mut client_nonce);
    ws.send(Message::Binary(client_nonce.to_vec().into())).await?;
    let reply = next_binary(&mut ws).await?;
    if reply.len() <= NONCE_LEN {
        bail!("relay handshake reply is too short");
    }
    let (host_nonce, proof) = reply.split_at(NONCE_LEN);
    let mut cipher = Cipher::new(&psk, &client_nonce, host_nonce, false);
    if cipher.open(proof)? != b"ok" {
        bail!("host failed the relay handshake");
    }
    Ok(pump(ws, cipher))
}

/// Host side of one stream: wait for the phone's nonce, prove knowledge of the key, return the decrypted stream.
async fn accept_stream(mut ws: Ws, psk: &[u8; 32]) -> Result<DuplexStream> {
    let client_nonce = next_binary(&mut ws).await?;
    if client_nonce.len() != NONCE_LEN {
        bail!("bad client nonce");
    }
    let mut host_nonce = [0u8; NONCE_LEN];
    rand::thread_rng().fill_bytes(&mut host_nonce);
    let mut cipher = Cipher::new(psk, &client_nonce, &host_nonce, true);
    let mut reply = host_nonce.to_vec();
    reply.extend_from_slice(&cipher.seal(b"ok"));
    ws.send(Message::Binary(reply.into())).await?;
    Ok(pump(ws, cipher))
}

/// Joins an encrypted WebSocket to an in-memory duplex pipe and returns the caller's end of it.
fn pump(ws: Ws, cipher: Cipher) -> DuplexStream {
    let (user, inner) = duplex(128 * 1024);
    let (sink, stream) = ws.split();
    let (read_half, write_half) = tokio::io::split(inner);
    let Cipher { sealer, opener } = cipher;
    tokio::spawn(async move {
        let mut up = tokio::spawn(upstream(read_half, sink, sealer));
        let mut down = tokio::spawn(downstream(stream, write_half, opener));
        tokio::select! {
            _ = &mut up => { let _ = tokio::time::timeout(Duration::from_secs(10), &mut down).await; down.abort(); }
            _ = &mut down => { up.abort(); }
        }
    });
    user
}

async fn upstream(
    mut from_app: tokio::io::ReadHalf<DuplexStream>,
    mut sink: SplitSink<Ws, Message>,
    mut sealer: Sealer,
) {
    let mut buf = vec![0u8; FRAME];
    loop {
        match from_app.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if sink.send(Message::Binary(sealer.seal(&buf[..n]).into())).await.is_err() {
                    return;
                }
            }
        }
    }
    let _ = sink.send(Message::Close(None)).await;
}

async fn downstream(
    mut stream: SplitStream<Ws>,
    mut to_app: tokio::io::WriteHalf<DuplexStream>,
    mut opener: Opener,
) {
    while let Some(msg) = stream.next().await {
        match msg {
            Ok(Message::Binary(frame)) => match opener.open(&frame) {
                Ok(plain) => {
                    if to_app.write_all(&plain).await.is_err() {
                        return;
                    }
                }
                Err(_) => return,
            },
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => {}
        }
    }
    let _ = to_app.shutdown().await;
}

/// What the host's agent reports to the setup screen.
#[derive(Default)]
pub struct AgentStatus {
    pub connected: AtomicBool,
    pub streams_served: AtomicU64,
    pub last_error: Mutex<String>,
}

pub struct HostRelay {
    pub url: String,
    /// The Worker's shared secret (`RELAY_TOKEN`); only the host holds it.
    pub relay_token: String,
    pub psk: [u8; 32],
}

/// Keeps one standing connection to the Worker and serves every stream the phone opens. Runs until dropped.
pub async fn run_agent<F>(relay: HostRelay, status: Arc<AgentStatus>, serve: F)
where
    F: Fn(DuplexStream) + Send + Sync + 'static,
{
    let serve = Arc::new(serve);
    let route = routing_id(&relay.psk);
    let mut backoff = 1u64;
    loop {
        let result = agent_session(&relay, &route, &status, serve.clone()).await;
        status.connected.store(false, Ordering::Relaxed);
        if let Err(e) = result {
            *status.last_error.lock().unwrap() = format!("{e:#}");
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(30);
    }
}

async fn agent_session<F>(relay: &HostRelay, route: &str, status: &Arc<AgentStatus>, serve: Arc<F>) -> Result<()>
where
    F: Fn(DuplexStream) + Send + Sync + 'static,
{
    let url = ws_url(&relay.url, &format!("/agent?rt={route}"))?;
    let mut ws = dial(&url, Some(&relay.relay_token)).await?;
    status.connected.store(true, Ordering::Relaxed);
    status.last_error.lock().unwrap().clear();
    let mut ticker = tokio::time::interval(Duration::from_secs(25));
    loop {
        tokio::select! {
            _ = ticker.tick() => ws.send(Message::Text("ping".into())).await?,
            msg = ws.next() => {
                let Some(msg) = msg else { return Err(anyhow!("relay closed the agent connection")) };
                match msg? {
                    Message::Text(t) => {
                        let Ok(v) = serde_json::from_str::<serde_json::Value>(t.as_str()) else { continue };
                        if v["t"] == "open" {
                            let Some(sid) = v["sid"].as_str().filter(|s| s.len() == 24 && s.chars().all(|c| c.is_ascii_hexdigit())) else { continue };
                            let (url, token, psk) = (ws_url(&relay.url, &format!("/h/{sid}?rt={route}"))?, relay.relay_token.clone(), relay.psk);
                            let (serve, status) = (serve.clone(), status.clone());
                            tokio::spawn(async move {
                                let outcome = async {
                                    let ws = dial(&url, Some(&token)).await?;
                                    accept_stream(ws, &psk).await
                                }
                                .await;
                                match outcome {
                                    Ok(stream) => {
                                        status.streams_served.fetch_add(1, Ordering::Relaxed);
                                        serve(stream)
                                    }
                                    Err(e) => *status.last_error.lock().unwrap() = format!("{e:#}"),
                                }
                            });
                        }
                    }
                    Message::Close(_) => return Err(anyhow!("relay closed the agent connection")),
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod url_tests {
    use super::ws_url;

    #[test]
    fn plain_http_is_for_this_machine_only() {
        assert_eq!(ws_url("https://r.workers.dev/", "/agent").unwrap(), "wss://r.workers.dev/agent");
        assert_eq!(ws_url("http://127.0.0.1:8788", "/agent").unwrap(), "ws://127.0.0.1:8788/agent");
        assert!(ws_url("http://localhost:8788", "/x").is_ok());
        assert!(ws_url("http://evil.example", "/agent").is_err());
        assert!(ws_url("http://127.0.0.1.evil.example", "/agent").is_err());
        assert!(ws_url("ftp://x", "/agent").is_err());
    }
}
