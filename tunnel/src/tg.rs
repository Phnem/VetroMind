//! The Telegram route: ordinary HTTP byte streams carried between two bots of the owner.
//!
//! Every client device has its own bot and its own key; the host has one bot. Telegram delivers whole messages, so the
//! streams are multiplexed: what both directions produce is batched into packets, sealed, and sent as one text message
//! or one document. The pace follows Telegram's advice of about one message per second in a chat, so whatever arrives
//! while a packet waits its turn travels in that packet.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use anyhow::{anyhow, bail, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use hkdf::Hkdf;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio::time::Instant;

const VERSION: u8 = 1;
const HEADER: usize = 1 + 8 + 8 + 8;
const NONCE: usize = 12;
/// A packet older than this is refused: Telegram keeps updates for a day, a click must not replay a day later.
const MAX_AGE_MS: u64 = 10 * 60 * 1000;
/// Well under the 20 MB a bot may download.
const MAX_BATCH: usize = 8 * 1024 * 1024;
const CHUNK: usize = 32 * 1024;
const COALESCE: Duration = Duration::from_millis(100);
const BURST: f64 = 5.0;
const PER_SECOND: f64 = 1.0;
const TEXT_PREFIX: &str = "V1.";
const TEXT_LIMIT: usize = 4096;
const CAPTION: &str = "V1";

const OPEN: u8 = 1;
const DATA: u8 = 2;
const FIN: u8 = 3;
const RESET: u8 = 4;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// What a client device needs to reach its host.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TgRoute {
    /// Token of this device's own bot.
    pub token: String,
    /// Username of the host's bot, without `@`.
    pub host_bot: String,
    /// 32 random bytes, base64url without padding. Never sent to Telegram.
    pub psk: String,
}

impl TgRoute {
    pub fn key(&self) -> Result<[u8; 32]> {
        let raw = B64.decode(self.psk.trim())?;
        raw.try_into().map_err(|_| anyhow!("the Telegram key must be 32 bytes"))
    }
}

/// The text behind the host's QR; a laptop without a camera pastes the same text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingCode {
    pub host_id: String,
    pub host_name: String,
    /// One-time token of the pairing API.
    pub token: String,
    pub exp: i64,
    pub tg: TgRoute,
}

const CODE_PREFIX: &str = "vetromind://tg?d=";

impl PairingCode {
    pub fn encode(&self) -> String {
        format!("{CODE_PREFIX}{}", B64.encode(serde_json::to_vec(self).expect("plain struct")))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let body = text.trim().strip_prefix(CODE_PREFIX).ok_or_else(|| anyhow!("this is not a Vetro Mind connection code"))?;
        let code: PairingCode = serde_json::from_slice(&B64.decode(body)?)?;
        code.tg.key()?;
        Ok(code)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Frame {
    kind: u8,
    stream: u32,
    data: Vec<u8>,
}

struct Packet {
    session: u64,
    seq: u64,
    frames: Vec<Frame>,
}

fn cipher(psk: &[u8; 32], from_host: bool) -> Aes256Gcm {
    let mut key = [0u8; 32];
    let label: &[u8] = if from_host { b"vetro-tg-h2c" } else { b"vetro-tg-c2h" };
    Hkdf::<Sha256>::new(None, psk).expand(label, &mut key).expect("32 bytes is a valid HKDF output length");
    Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key))
}

fn seal(aead: &Aes256Gcm, session: u64, seq: u64, frames: &[Frame]) -> Vec<u8> {
    let mut plain = Vec::new();
    for f in frames {
        plain.push(f.kind);
        plain.extend_from_slice(&f.stream.to_be_bytes());
        plain.extend_from_slice(&(f.data.len() as u32).to_be_bytes());
        plain.extend_from_slice(&f.data);
    }
    let mut out = vec![VERSION];
    for part in [session, seq, now_ms()] {
        out.extend_from_slice(&part.to_be_bytes());
    }
    let mut nonce = [0u8; NONCE];
    rand::thread_rng().fill_bytes(&mut nonce);
    let sealed = aead
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: &plain, aad: &out })
        .expect("AES-GCM encryption does not fail for in-memory buffers");
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    out
}

fn open(aead: &Aes256Gcm, packet: &[u8], now: u64) -> Result<Packet> {
    if packet.len() < HEADER + NONCE || packet[0] != VERSION {
        bail!("not a packet of this version");
    }
    let number = |at: usize| u64::from_be_bytes(packet[at..at + 8].try_into().expect("eight bytes"));
    let (head, rest) = packet.split_at(HEADER);
    let plain = aead
        .decrypt(Nonce::from_slice(&rest[..NONCE]), Payload { msg: &rest[NONCE..], aad: head })
        .map_err(|_| anyhow!("the packet failed authentication"))?;
    if now.abs_diff(number(17)) > MAX_AGE_MS {
        bail!("the packet is too old, or the clocks disagree by more than ten minutes");
    }
    let mut frames = Vec::new();
    let mut left = plain.as_slice();
    while !left.is_empty() {
        if left.len() < 9 {
            bail!("truncated frame");
        }
        let len = u32::from_be_bytes(left[5..9].try_into().expect("four bytes")) as usize;
        if left.len() - 9 < len {
            bail!("truncated frame");
        }
        frames.push(Frame {
            kind: left[0],
            stream: u32::from_be_bytes(left[1..5].try_into().expect("four bytes")),
            data: left[9..9 + len].to_vec(),
        });
        left = &left[9 + len..];
    }
    Ok(Packet { session: number(1), seq: number(9), frames })
}

/// Session and sequence number of what this side sends.
#[derive(Clone, Copy)]
struct Outgoing {
    session: u64,
    seq: u64,
}

struct Entry {
    /// `None` once the peer finished writing.
    incoming: Option<mpsc::UnboundedSender<Option<Vec<u8>>>>,
    reader: AbortHandle,
}

struct Mux {
    host: bool,
    streams: HashMap<u32, Entry>,
    frames: mpsc::Sender<(u64, Frame)>,
    out: Arc<Mutex<Outgoing>>,
    expected: Option<u64>,
}

impl Mux {
    fn session(&self) -> u64 {
        self.out.lock().unwrap().session
    }

    /// The other end of a stream the app (client) or the router (host) holds.
    fn attach(&mut self, id: u32) -> DuplexStream {
        let (user, ours) = tokio::io::duplex(256 * 1024);
        let (mut read, mut write) = tokio::io::split(ours);
        let (incoming, mut rx) = mpsc::unbounded_channel::<Option<Vec<u8>>>();
        let session = self.session();
        let frames = self.frames.clone();
        let reader = tokio::spawn(async move {
            let mut buf = vec![0u8; CHUNK];
            loop {
                let (kind, data) = match read.read(&mut buf).await {
                    Ok(0) => (FIN, Vec::new()),
                    Ok(n) => (DATA, buf[..n].to_vec()),
                    Err(_) => (RESET, Vec::new()),
                };
                if frames.send((session, Frame { kind, stream: id, data })).await.is_err() || kind != DATA {
                    break;
                }
            }
        })
        .abort_handle();
        let frames = self.frames.clone();
        tokio::spawn(async move {
            while let Some(Some(data)) = rx.recv().await {
                if write.write_all(&data).await.is_err() {
                    let _ = frames.send((session, Frame { kind: RESET, stream: id, data: Vec::new() })).await;
                    return;
                }
            }
            let _ = write.shutdown().await;
        });
        self.streams.retain(|_, e| e.incoming.is_some() || !e.reader.is_finished());
        self.streams.insert(id, Entry { incoming: Some(incoming), reader });
        user
    }

    fn reset_all(&mut self) {
        for (_, entry) in self.streams.drain() {
            entry.reader.abort();
        }
    }

    /// Takes one packet of the peer; returns the streams it opened (host side only).
    fn receive(&mut self, packet: Packet) -> Vec<DuplexStream> {
        let mine = self.session();
        if self.host {
            if packet.session < mine {
                return Vec::new();
            }
            if packet.session > mine {
                // The client restarted: nothing of its previous run can be answered any more.
                self.reset_all();
                *self.out.lock().unwrap() = Outgoing { session: packet.session, seq: now_ms() };
                self.expected = None;
            }
        } else if packet.session != mine {
            return Vec::new();
        }
        if let Some(expected) = self.expected {
            if packet.seq < expected {
                return Vec::new();
            }
            // A lost packet leaves holes in the streams; better to fail them than to hand out corrupt bytes.
            if packet.seq > expected {
                self.reset_all();
            }
        }
        self.expected = Some(packet.seq + 1);

        let mut opened = Vec::new();
        for frame in packet.frames {
            let id = frame.stream;
            match frame.kind {
                OPEN if self.host => opened.push(self.attach(id)),
                DATA => match self.streams.get(&id).and_then(|e| e.incoming.as_ref()) {
                    Some(tx) => {
                        let _ = tx.send(Some(frame.data));
                    }
                    None => {
                        let session = self.session();
                        let _ = self.frames.try_send((session, Frame { kind: RESET, stream: id, data: Vec::new() }));
                    }
                },
                FIN => {
                    if let Some(tx) = self.streams.get_mut(&id).and_then(|e| e.incoming.take()) {
                        let _ = tx.send(None);
                    }
                }
                RESET => {
                    if let Some(entry) = self.streams.remove(&id) {
                        entry.reader.abort();
                    }
                }
                _ => {}
            }
        }
        opened
    }
}

/// Batches frames into packets and hands them over one at a time, at Telegram's pace.
async fn flush(
    aead: Aes256Gcm,
    out: Arc<Mutex<Outgoing>>,
    mut frames: mpsc::Receiver<(u64, Frame)>,
    wire: mpsc::Sender<Vec<u8>>,
) {
    let mut tokens = BURST;
    let mut refilled = Instant::now();
    while let Some(first) = frames.recv().await {
        tokio::time::sleep(COALESCE).await;
        loop {
            tokens = (tokens + refilled.elapsed().as_secs_f64() * PER_SECOND).min(BURST);
            refilled = Instant::now();
            if tokens >= 1.0 {
                break;
            }
            tokio::time::sleep(Duration::from_secs_f64((1.0 - tokens) / PER_SECOND)).await;
        }
        // Wait for the transport first: whatever is produced meanwhile joins this packet.
        let Ok(slot) = wire.reserve().await else { return };
        tokens -= 1.0;
        let mut batch = vec![first];
        let mut size = batch[0].1.data.len();
        while size < MAX_BATCH {
            let Ok(next) = frames.try_recv() else { break };
            size += next.1.data.len();
            batch.push(next);
        }
        let now = {
            let mut out = out.lock().unwrap();
            let now = *out;
            out.seq += 1;
            now
        };
        let mut merged: Vec<Frame> = Vec::new();
        for (session, frame) in batch {
            if session != now.session {
                continue;
            }
            match merged.last_mut() {
                Some(last) if last.kind == DATA && frame.kind == DATA && last.stream == frame.stream => {
                    last.data.extend_from_slice(&frame.data)
                }
                _ => merged.push(frame),
            }
        }
        slot.send(seal(&aead, now.session, now.seq, &merged));
    }
}

fn mux(psk: &[u8; 32], host: bool, session: u64, wire: mpsc::Sender<Vec<u8>>) -> Mux {
    let out = Arc::new(Mutex::new(Outgoing { session, seq: now_ms() }));
    let (frames, rx) = mpsc::channel(256);
    tokio::spawn(flush(cipher(psk, host), out.clone(), rx, wire));
    Mux { host, streams: HashMap::new(), frames, out, expected: None }
}

/// Opens streams to the host.
#[derive(Clone)]
pub struct Connector {
    requests: mpsc::Sender<oneshot::Sender<DuplexStream>>,
}

impl Connector {
    pub async fn open(&self) -> Result<DuplexStream> {
        let (tx, rx) = oneshot::channel();
        self.requests.send(tx).await.map_err(|_| anyhow!("the Telegram link is closed"))?;
        rx.await.map_err(|_| anyhow!("the Telegram link is closed"))
    }
}

/// The client end over any transport: packets go out through `wire`, those of the host come in through `inbound`.
pub fn client_link(psk: &[u8; 32], wire: mpsc::Sender<Vec<u8>>, mut inbound: mpsc::Receiver<Vec<u8>>) -> Connector {
    let mut mux = mux(psk, false, now_ms(), wire);
    let aead = cipher(psk, true);
    let (requests, mut open_rx) = mpsc::channel::<oneshot::Sender<DuplexStream>>(16);
    tokio::spawn(async move {
        let mut next_id = 0u32;
        loop {
            tokio::select! {
                request = open_rx.recv() => {
                    let Some(reply) = request else { break };
                    next_id += 1;
                    let stream = mux.attach(next_id);
                    let open = Frame { kind: OPEN, stream: next_id, data: Vec::new() };
                    let session = mux.session();
                    if mux.frames.send((session, open)).await.is_err() {
                        break;
                    }
                    let _ = reply.send(stream);
                }
                packet = inbound.recv() => {
                    let Some(packet) = packet else { break };
                    match open(&aead, &packet, now_ms()) {
                        Ok(packet) => { mux.receive(packet); }
                        Err(e) => tracing::warn!("telegram: {e:#}"),
                    }
                }
            }
        }
        mux.reset_all();
    });
    Connector { requests }
}

pub fn encode_key(key: &[u8; 32]) -> String {
    B64.encode(key)
}

/// One side of the key exchange that follows pairing: the secret to keep and the public key to send.
pub fn new_exchange() -> ([u8; 32], String) {
    let mut secret = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut secret);
    let public = x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(secret));
    (secret, B64.encode(public.as_bytes()))
}

/// Whether [`exchange_key`] can work with this public key.
pub fn usable_public(their_public: &str) -> bool {
    exchange_key(&[0; 32], new_exchange().0, their_public).is_ok()
}

/// The key both sides move to. Whoever saw the connection code knows `code_psk` but neither secret.
pub fn exchange_key(code_psk: &[u8; 32], secret: [u8; 32], their_public: &str) -> Result<[u8; 32]> {
    let public: [u8; 32] = B64.decode(their_public)?.try_into().map_err(|_| anyhow!("a public key is 32 bytes"))?;
    let shared = x25519_dalek::StaticSecret::from(secret).diffie_hellman(&x25519_dalek::PublicKey::from(public));
    if !shared.was_contributory() {
        bail!("the public key is not usable");
    }
    let mut key = [0u8; 32];
    Hkdf::<Sha256>::new(Some(code_psk), shared.as_bytes())
        .expand(b"vetro-tg-rekey", &mut key)
        .expect("32 bytes is a valid HKDF output length");
    Ok(key)
}

/// A short secret readable only with `key`, for the answer that still travels under the old one.
pub fn seal_text(key: &[u8; 32], text: &str) -> String {
    let mut out = vec![0u8; NONCE];
    rand::thread_rng().fill_bytes(&mut out);
    let sealed = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key))
        .encrypt(Nonce::from_slice(&out), text.as_bytes())
        .expect("AES-GCM encryption does not fail for in-memory buffers");
    out.extend(sealed);
    B64.encode(out)
}

pub fn open_text(key: &[u8; 32], sealed: &str) -> Result<String> {
    let raw = B64.decode(sealed)?;
    if raw.len() < NONCE {
        bail!("too short");
    }
    let plain = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key))
        .decrypt(Nonce::from_slice(&raw[..NONCE]), &raw[NONCE..])
        .map_err(|_| anyhow!("sealed with another key"))?;
    Ok(String::from_utf8(plain)?)
}

/// Whether this packet of a client is sealed with `psk`.
pub fn readable(psk: &[u8; 32], packet: &[u8]) -> bool {
    open(&cipher(psk, false), packet, now_ms()).is_ok()
}

/// Session and number of the newest packet taken under a key. They only grow.
pub type Mark = (u64, u64);

/// The host end for one client device. Returns where to put that device's packets, and the streams it opens.
///
/// Telegram may hand out a packet again after the host restarts, and so may whoever holds the device's bot. `seen` is
/// the newest packet taken under this key before; `record` keeps each new mark, before the packet has any effect.
pub fn host_link(
    psk: &[u8; 32],
    wire: mpsc::Sender<Vec<u8>>,
    mut seen: Option<Mark>,
    mut record: impl FnMut(Mark) + Send + 'static,
) -> (mpsc::Sender<Vec<u8>>, mpsc::Receiver<DuplexStream>) {
    let mut mux = mux(psk, true, 0, wire);
    let aead = cipher(psk, false);
    let (inbound, mut packets) = mpsc::channel::<Vec<u8>>(64);
    let (accept, streams) = mpsc::channel(64);
    tokio::spawn(async move {
        while let Some(packet) = packets.recv().await {
            match open(&aead, &packet, now_ms()) {
                Ok(packet) => {
                    let mark = (packet.session, packet.seq);
                    if seen.is_some_and(|seen| mark <= seen) {
                        continue;
                    }
                    seen = Some(mark);
                    record(mark);
                    for stream in mux.receive(packet) {
                        if accept.send(stream).await.is_err() {
                            return;
                        }
                    }
                }
                Err(e) => tracing::warn!("telegram: {e:#}"),
            }
        }
        mux.reset_all();
    });
    (inbound, streams)
}

/// The few calls of the Bot API this needs.
#[derive(Clone)]
pub struct Bot {
    token: String,
    base: String,
    http: reqwest::Client,
}

impl Bot {
    pub fn new(token: impl Into<String>) -> Self {
        crate::install_crypto_provider();
        Self { token: token.into(), base: "https://api.telegram.org".into(), http: reqwest::Client::new() }
    }

    /// Errors never carry the request URL: it contains the token.
    async fn finish(request: reqwest::RequestBuilder) -> Result<Value, (anyhow::Error, Option<u64>)> {
        let failed = |e: reqwest::Error| (anyhow!("Telegram is unreachable: {}", e.without_url()), None);
        let body: Value = request.send().await.map_err(failed)?.json().await.map_err(failed)?;
        if body["ok"] == true {
            return Ok(body["result"].clone());
        }
        let text = body["description"].as_str().unwrap_or("unknown error");
        Err((anyhow!("Telegram refused: {text}"), body["parameters"]["retry_after"].as_u64()))
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let url = format!("{}/bot{}/{method}", self.base, self.token);
        let request = self.http.post(url).timeout(Duration::from_secs(70)).json(&params);
        Self::finish(request).await.map_err(|(e, _)| e)
    }

    /// Sends one packet to another bot, waiting out Telegram's limits.
    pub async fn send_packet(&self, peer: &str, packet: &[u8]) -> Result<()> {
        let chat = format!("@{peer}");
        let text = format!("{TEXT_PREFIX}{}", B64.encode(packet));
        let mut attempt = 0u64;
        loop {
            let request = if text.len() <= TEXT_LIMIT {
                self.http
                    .post(format!("{}/bot{}/sendMessage", self.base, self.token))
                    .json(&json!({ "chat_id": chat, "text": text, "disable_notification": true }))
            } else {
                let file = reqwest::multipart::Part::bytes(packet.to_vec()).file_name("packet.bin");
                let form = reqwest::multipart::Form::new()
                    .text("chat_id", chat.clone())
                    .text("caption", CAPTION)
                    .text("disable_notification", "true")
                    .part("document", file);
                self.http.post(format!("{}/bot{}/sendDocument", self.base, self.token)).multipart(form)
            };
            match Self::finish(request.timeout(Duration::from_secs(300))).await {
                Ok(_) => return Ok(()),
                Err((e, retry_after)) => {
                    attempt += 1;
                    if attempt >= 5 {
                        return Err(e);
                    }
                    tokio::time::sleep(Duration::from_secs(retry_after.unwrap_or(attempt))).await;
                }
            }
        }
    }

    /// Long poll. Updates up to `offset - 1` are confirmed by asking.
    pub async fn updates(&self, offset: i64) -> Result<Vec<Value>> {
        let params = json!({ "offset": offset, "timeout": 50, "allowed_updates": ["message", "managed_bot"] });
        Ok(self.call("getUpdates", params).await?.as_array().cloned().unwrap_or_default())
    }

    /// The packet a message carries, if it is one.
    pub async fn packet(&self, message: &Value) -> Result<Option<Vec<u8>>> {
        if let Some(body) = message["text"].as_str().and_then(|t| t.strip_prefix(TEXT_PREFIX)) {
            return Ok(Some(B64.decode(body)?));
        }
        if message["caption"] != CAPTION {
            return Ok(None);
        }
        let Some(id) = message["document"]["file_id"].as_str() else { return Ok(None) };
        let file = self.call("getFile", json!({ "file_id": id })).await?;
        let path = file["file_path"].as_str().ok_or_else(|| anyhow!("Telegram gave no file path"))?;
        let url = format!("{}/file/bot{}/{path}", self.base, self.token);
        let failed = |e: reqwest::Error| anyhow!("download from Telegram failed: {}", e.without_url());
        let response = self.http.get(url).timeout(Duration::from_secs(300)).send().await.map_err(failed)?;
        Ok(Some(response.error_for_status().map_err(failed)?.bytes().await.map_err(failed)?.to_vec()))
    }
}

/// Is this message from the bot we are paired with? Anyone can write to a bot, so everything else is ignored.
pub fn sender_is(message: &Value, username: &str) -> bool {
    message["from"]["is_bot"] == true
        && message["from"]["username"].as_str().is_some_and(|u| u.eq_ignore_ascii_case(username))
}

/// Sends what a link produces to one peer, in order.
pub fn spawn_sender(bot: Bot, peer: String) -> mpsc::Sender<Vec<u8>> {
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(1);
    tokio::spawn(async move {
        while let Some(packet) = rx.recv().await {
            if let Err(e) = bot.send_packet(&peer, &packet).await {
                tracing::warn!("telegram: {e:#}");
            }
        }
    });
    tx
}

/// Connects a client device through its bot. Cheap: nothing is sent before the first stream.
pub fn connect(route: &TgRoute) -> Result<Connector> {
    let psk = route.key()?;
    let bot = Bot::new(route.token.clone());
    let wire = spawn_sender(bot.clone(), route.host_bot.clone());
    let (tx, inbound) = mpsc::channel(64);
    let peer = route.host_bot.clone();
    tokio::spawn(async move {
        let mut offset = 0i64;
        loop {
            let updates = tokio::select! {
                updates = bot.updates(offset) => updates,
                _ = tx.closed() => return,
            };
            let updates = match updates {
                Ok(updates) => updates,
                Err(e) => {
                    tracing::warn!("telegram: {e:#}");
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    continue;
                }
            };
            for update in updates {
                offset = update["update_id"].as_i64().map_or(offset, |id| id + 1);
                let message = &update["message"];
                if !sender_is(message, &peer) {
                    continue;
                }
                match bot.packet(message).await {
                    Ok(Some(packet)) => {
                        if tx.send(packet).await.is_err() {
                            return;
                        }
                    }
                    Ok(None) => {}
                    Err(e) => tracing::warn!("telegram: {e:#}"),
                }
            }
        }
    });
    Ok(client_link(&psk, wire, inbound))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [7u8; 32];

    #[test]
    fn both_sides_reach_a_key_the_code_alone_does_not_give() {
        let (client_secret, client_public) = new_exchange();
        let (host_secret, host_public) = new_exchange();
        let client = exchange_key(&KEY, client_secret, &host_public).unwrap();
        assert_eq!(client, exchange_key(&KEY, host_secret, &client_public).unwrap());
        assert_ne!(client, KEY);
        let sealed = seal_text(&client, "access");
        assert_eq!(open_text(&client, &sealed).unwrap(), "access");
        assert!(open_text(&KEY, &sealed).is_err(), "the old key reads nothing");
        assert!(exchange_key(&KEY, client_secret, &encode_key(&[0; 32])).is_err());
        assert!(usable_public(&host_public));
        assert!(!usable_public(&encode_key(&[0; 32])) && !usable_public("") && !usable_public("AAAA"));
    }

    /// Two links joined back to back; the host echoes every stream. `sent` counts the client's packets.
    fn echo_pair() -> (Connector, Arc<Mutex<usize>>) {
        let (client_wire, mut from_client) = mpsc::channel::<Vec<u8>>(1);
        let (host_wire, mut from_host) = mpsc::channel::<Vec<u8>>(1);
        let (to_client, client_inbound) = mpsc::channel(64);
        let (to_host, mut streams) = host_link(&KEY, host_wire, None, |_| {});
        let sent = Arc::new(Mutex::new(0));
        let count = sent.clone();
        tokio::spawn(async move {
            while let Some(p) = from_client.recv().await {
                *count.lock().unwrap() += 1;
                let _ = to_host.send(p).await;
            }
        });
        tokio::spawn(async move {
            while let Some(p) = from_host.recv().await {
                let _ = to_client.send(p).await;
            }
        });
        tokio::spawn(async move {
            while let Some(stream) = streams.recv().await {
                tokio::spawn(async move {
                    let (mut r, mut w) = tokio::io::split(stream);
                    let _ = tokio::io::copy(&mut r, &mut w).await;
                    let _ = w.shutdown().await;
                });
            }
        });
        (client_link(&KEY, client_wire, client_inbound), sent)
    }

    async fn roundtrip(link: &Connector, data: Vec<u8>) -> Vec<u8> {
        let stream = link.open().await.unwrap();
        let (mut r, mut w) = tokio::io::split(stream);
        let writer = tokio::spawn(async move {
            w.write_all(&data).await.unwrap();
            w.shutdown().await.unwrap();
        });
        let mut back = Vec::new();
        r.read_to_end(&mut back).await.unwrap();
        writer.await.unwrap();
        back
    }

    #[tokio::test(start_paused = true)]
    async fn streams_cross_intact_and_share_packets() {
        let (link, sent) = echo_pair();
        let big: Vec<u8> = (0..2_000_000u32).map(|i| i as u8).collect();
        let small: Vec<Vec<u8>> = (0..10u8).map(|i| vec![i; 100]).collect();
        let (a, b) = tokio::join!(
            roundtrip(&link, big.clone()),
            futures_util::future::join_all(small.iter().map(|s| roundtrip(&link, s.clone())))
        );
        assert_eq!(a, big);
        assert_eq!(b, small);
        // Eleven streams, but nowhere near eleven messages each.
        assert!(*sent.lock().unwrap() < 20, "{}", sent.lock().unwrap());
    }

    #[test]
    fn packets_are_authenticated_directed_and_expire() {
        let frames = vec![Frame { kind: DATA, stream: 3, data: b"hello".to_vec() }];
        let packet = seal(&cipher(&KEY, false), 5, 9, &frames);
        let got = open(&cipher(&KEY, false), &packet, now_ms()).unwrap();
        assert_eq!((got.session, got.seq, got.frames), (5, 9, frames));
        assert!(open(&cipher(&KEY, true), &packet, now_ms()).is_err(), "reflected packet");
        assert!(open(&cipher(&[8; 32], false), &packet, now_ms()).is_err(), "wrong key");
        assert!(open(&cipher(&KEY, false), &packet, now_ms() + MAX_AGE_MS + 1000).is_err(), "stale");
        let mut forged = packet.clone();
        forged[9] ^= 1;
        assert!(open(&cipher(&KEY, false), &forged, now_ms()).is_err(), "altered sequence number");
    }

    #[tokio::test]
    async fn a_replayed_packet_opens_nothing_and_a_lost_one_resets() {
        let (wire, _rx) = mpsc::channel(8);
        let mut host = mux(&KEY, true, 0, wire);
        let open_frame = |id| Frame { kind: OPEN, stream: id, data: Vec::new() };
        let packet = |seq, id| Packet { session: 100, seq, frames: vec![open_frame(id)] };
        let _first = host.receive(packet(1, 1));
        assert_eq!(host.streams.len(), 1);
        assert!(host.receive(packet(1, 2)).is_empty(), "replay");
        let _third = host.receive(packet(3, 3));
        assert_eq!(host.streams.keys().copied().collect::<Vec<_>>(), [3], "the gap dropped stream 1");
    }

    #[tokio::test(start_paused = true)]
    async fn a_packet_from_before_the_restart_opens_nothing() {
        let packet = |session, seq| {
            seal(&cipher(&KEY, false), session, seq, &[Frame { kind: OPEN, stream: 1, data: Vec::new() }])
        };
        let marks = Arc::new(Mutex::new(Vec::new()));
        let link = |seen| {
            let marks = marks.clone();
            host_link(&KEY, mpsc::channel(8).0, seen, move |mark| marks.lock().unwrap().push(mark))
        };
        let (inbound, mut streams) = link(None);
        inbound.send(packet(100, 7)).await.unwrap();
        assert!(streams.recv().await.is_some());
        let last = *marks.lock().unwrap().last().unwrap();
        assert_eq!(last, (100, 7));

        let (inbound, mut streams) = link(Some(last));
        for (session, seq) in [(100, 7), (100, 6), (99, 50)] {
            inbound.send(packet(session, seq)).await.unwrap();
        }
        assert!(tokio::time::timeout(Duration::from_secs(5), streams.recv()).await.is_err(), "replay");
        inbound.send(packet(100, 8)).await.unwrap();
        assert!(streams.recv().await.is_some(), "the same run of the client goes on");
        assert_eq!(*marks.lock().unwrap(), [(100, 7), (100, 8)]);
    }

    #[test]
    fn the_connection_code_roundtrips() {
        let code = PairingCode {
            host_id: "h".into(),
            host_name: "PC".into(),
            token: "t".into(),
            exp: 1,
            tg: TgRoute { token: "1:abc".into(), host_bot: "pc_bot".into(), psk: B64.encode(KEY) },
        };
        let back = PairingCode::parse(&format!(" {} ", code.encode())).unwrap();
        assert_eq!(back.tg.host_bot, "pc_bot");
        assert!(PairingCode::parse("vetromind://pair?v=2&d=x").is_err());
        assert!(sender_is(&json!({"from": {"is_bot": true, "username": "PC_bot"}}), "pc_bot"));
        assert!(!sender_is(&json!({"from": {"is_bot": false, "username": "pc_bot"}}), "pc_bot"));
    }
}
