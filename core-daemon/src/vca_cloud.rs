//! The way a Vetro Collection phone reaches this PC: a one-time channel on the Vetro Cloudflare relay.
//!
//! This PC shows a QR with a random secret. The phone opens the channel and puts the book there; this PC narrates it
//! and puts the status and the finished chapters back; the phone deletes the channel when it has them. Nothing is set
//! up by the user, and the relay only ever holds ciphertext under keys made from the secret in the QR.
//!
//! A session lives in `<data>/vca/cloud/<channel id>.json`, so a restart goes on where it stopped.

use crate::api::{is_local_request, AppState};
use crate::vca::{self, Book, JobView, Stage};
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use anyhow::{anyhow, bail, Result};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use ring::hmac;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The relay (Vetro Collection repository, `tools/vca-relay`). The variable is for running against a local copy.
const RELAY: &str = "https://vca.vetrostudio.bid";
const RELAY_ENV: &str = "VETRO_VCA_RELAY";
/// How long a shown QR may wait to be scanned.
const QR_TTL_MS: i64 = 10 * 60 * 1000;
/// A code with less than this left is not shown again.
const QR_MARGIN_MS: i64 = 2 * 60 * 1000;
/// A phone that opened a channel and never sent the book.
const BOOK_WAIT_MS: i64 = 24 * 60 * 60 * 1000;
/// The relay forgets a channel after this.
const LIFETIME_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const TICK: Duration = Duration::from_secs(3);
/// The same book as over HTTP, sealed: nonce and tag on top.
const BOOK_LIMIT: usize = vca::BODY_LIMIT + 12 + 16;
const LISTING_LIMIT: usize = 1024 * 1024;

/// The body of an answer, or `None` as soon as it turns out longer than `limit`, whatever its headers say.
async fn read_up_to(mut answer: reqwest::Response, limit: usize) -> Result<Option<Vec<u8>>> {
    let mut body = Vec::new();
    while let Some(chunk) = answer.chunk().await? {
        if body.len() + chunk.len() > limit {
            return Ok(None);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Some(body))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Session {
    secret: String,
    created_ms: i64,
    /// The phone has opened the channel: the QR is used up.
    #[serde(default)]
    scanned: bool,
    #[serde(default)]
    job_id: Option<String>,
    #[serde(default)]
    uploaded: BTreeSet<usize>,
}

struct Keys {
    id: String,
    access: String,
    cipher: Aes256Gcm,
}

impl Keys {
    fn of(secret: &str) -> Result<Keys> {
        let secret = URL_SAFE_NO_PAD.decode(secret)?;
        if secret.len() != 32 {
            bail!("bad channel secret");
        }
        let key = hmac::Key::new(hmac::HMAC_SHA256, &secret);
        let derive = |label: &str| hmac::sign(&key, label.as_bytes()).as_ref().to_vec();
        Ok(Keys {
            id: hex::encode(&derive("vetro-vca/id")[..16]),
            access: hex::encode(derive("vetro-vca/access")),
            cipher: Aes256Gcm::new_from_slice(&derive("vetro-vca/enc")).map_err(|_| anyhow!("bad key"))?,
        })
    }

    /// The object's name is bound into the ciphertext, so one object cannot be passed off as another.
    fn seal(&self, name: &str, plain: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        let aad = format!("{}/{name}", self.id);
        let sealed = self
            .cipher
            .encrypt(Nonce::from_slice(&nonce), Payload { msg: plain, aad: aad.as_bytes() })
            .map_err(|_| anyhow!("cannot encrypt"))?;
        Ok([nonce.to_vec(), sealed].concat())
    }

    fn open(&self, name: &str, blob: &[u8]) -> Result<Vec<u8>> {
        if blob.len() < 12 {
            bail!("too short");
        }
        let (nonce, sealed) = blob.split_at(12);
        let aad = format!("{}/{name}", self.id);
        self.cipher
            .decrypt(Nonce::from_slice(nonce), Payload { msg: sealed, aad: aad.as_bytes() })
            .map_err(|_| anyhow!("cannot decrypt: not from the phone that scanned this code"))
    }
}

static SESSIONS: Mutex<()> = Mutex::new(());

fn dir(data: &Path) -> PathBuf {
    data.join("vca").join("cloud")
}

fn path(data: &Path, id: &str) -> PathBuf {
    dir(data).join(format!("{id}.json"))
}

fn save(data: &Path, id: &str, session: &Session) -> Result<()> {
    std::fs::create_dir_all(dir(data))?;
    let file = path(data, id);
    let tmp = file.with_extension("tmp");
    write_private(&tmp, &serde_json::to_vec(session)?)?;
    std::fs::rename(&tmp, file)?;
    Ok(())
}

/// The file holds the channel's secret: nobody but this user may read it. On Windows the profile folder sees to that.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(bytes)
}

fn sessions(data: &Path) -> Vec<(String, Session)> {
    std::fs::read_dir(dir(data))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|e| e == "json"))
        .filter_map(|entry| {
            let session: Session = serde_json::from_slice(&std::fs::read(entry.path()).ok()?).ok()?;
            Some((Keys::of(&session.secret).ok()?.id, session))
        })
        .collect()
}

#[derive(Serialize)]
pub struct Code {
    pub qr: String,
    pub expires_at_ms: i64,
}

fn qr_text(session: &Session, host_name: &str) -> String {
    let body = serde_json::json!({ "v": 1, "s": session.secret, "n": host_name });
    format!("vetromind://vca?d={}", URL_SAFE_NO_PAD.encode(body.to_string()))
}

/// The code to show now: the one already waiting, or a new one. `true` when it is new and needs a driver.
fn current_code(data: &Path, now: i64, host_name: &str) -> Result<(String, Code, bool)> {
    let _lock = SESSIONS.lock().unwrap();
    let waiting = sessions(data)
        .into_iter()
        .find(|(_, s)| !s.scanned && s.created_ms + QR_TTL_MS - now > QR_MARGIN_MS);
    let (id, session, new) = match waiting {
        Some((id, session)) => (id, session, false),
        None => {
            let mut secret = [0u8; 32];
            rand::thread_rng().fill_bytes(&mut secret);
            let session = Session {
                secret: URL_SAFE_NO_PAD.encode(secret),
                created_ms: now,
                scanned: false,
                job_id: None,
                uploaded: BTreeSet::new(),
            };
            let id = Keys::of(&session.secret)?.id;
            save(data, &id, &session)?;
            (id, session, true)
        }
    };
    let code = Code { qr: qr_text(&session, host_name), expires_at_ms: session.created_ms + QR_TTL_MS };
    Ok((id, code, new))
}

struct Channel<'a> {
    http: &'a reqwest::Client,
    base: String,
    keys: Keys,
}

impl Channel<'_> {
    fn url(&self, name: &str) -> String {
        format!("{}/v1/channels/{}{}{name}", self.base, self.keys.id, if name.is_empty() { "" } else { "/" })
    }

    fn request(&self, method: reqwest::Method, name: &str) -> reqwest::RequestBuilder {
        self.http.request(method, self.url(name)).header("x-channel-key", &self.keys.access).timeout(Duration::from_secs(600))
    }

    /// The names in the channel; `None` when there is no channel.
    async fn list(&self) -> Result<Option<BTreeMap<String, u64>>> {
        #[derive(Deserialize)]
        struct Listing {
            objects: BTreeMap<String, u64>,
        }
        let answer = self.request(reqwest::Method::GET, "").send().await?;
        if answer.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let body = read_up_to(answer.error_for_status()?, LISTING_LIMIT).await?.ok_or_else(|| anyhow!("the listing is too long"))?;
        Ok(Some(serde_json::from_slice::<Listing>(&body)?.objects))
    }

    /// `None` when the object is longer than `limit`.
    async fn get(&self, name: &str, limit: usize) -> Result<Option<Vec<u8>>> {
        let answer = self.request(reqwest::Method::GET, name).send().await?.error_for_status()?;
        read_up_to(answer, limit).await?.map(|blob| self.keys.open(name, &blob)).transpose()
    }

    async fn put(&self, name: &str, plain: &[u8]) -> Result<()> {
        let blob = self.keys.seal(name, plain)?;
        self.request(reqwest::Method::PUT, name).body(blob).send().await?.error_for_status()?;
        Ok(())
    }
}

#[derive(Debug, PartialEq)]
enum Tick {
    Wait,
    /// A book has just become a job.
    Narrate,
    Over,
}

/// The session ends. The job goes with it unless it failed (it can be continued with a new code) or another session
/// is waiting for the same book.
fn finish(data: &Path, id: &str, session: &Session) -> Tick {
    let _ = std::fs::remove_file(path(data, id));
    if let Some(job) = &session.job_id {
        let shared = sessions(data).iter().any(|(_, s)| s.job_id.as_deref() == Some(job));
        if !shared && vca::job(data, job).is_some_and(|j| j.stage != Stage::Failed) {
            let _ = vca::remove_job(data, job);
        }
    }
    Tick::Over
}

/// One look at the channel. `sent` is the status the phone already has.
async fn tick(data: &Path, http: &reqwest::Client, base: &str, id: &str, sent: &mut Vec<u8>, now: i64) -> Result<Tick> {
    let Some(mut session) = std::fs::read(path(data, id)).ok().and_then(|b| serde_json::from_slice::<Session>(&b).ok())
    else {
        return Ok(Tick::Over);
    };
    let age = now - session.created_ms;
    let channel = Channel { http, base: base.to_string(), keys: Keys::of(&session.secret)? };
    let listing = match channel.list().await? {
        Some(listing) if age < LIFETIME_MS => listing,
        // Not scanned yet, unless the code is too old for that.
        None if !session.scanned && age < QR_TTL_MS => return Ok(Tick::Wait),
        _ => return Ok(finish(data, id, &session)),
    };
    if !session.scanned {
        session.scanned = true;
        save(data, id, &session)?;
    }

    let Some(job_id) = session.job_id.clone() else {
        let Some(size) = listing.get("book") else {
            return Ok(if age < BOOK_WAIT_MS { Tick::Wait } else { finish(data, id, &session) });
        };
        let plain = if *size > BOOK_LIMIT as u64 { None } else { channel.get("book", BOOK_LIMIT).await? };
        let Some(plain) = plain else {
            // Over first, so that it is not fetched again whatever happens to the answer.
            let over = finish(data, id, &session);
            let _ = channel.put("status", &refusal("Книга слишком большая")).await;
            return Ok(over);
        };
        let made = serde_json::from_slice::<Book>(&plain)
            .map_err(|_| "Телефон прислал непонятную книгу".to_string())
            .and_then(|book| vca::create(data, &book).map_err(|(_, message)| message));
        return match made {
            Ok(job) => {
                session.job_id = Some(job.id);
                save(data, id, &session)?;
                Ok(Tick::Narrate)
            }
            Err(message) => {
                channel.put("status", &refusal(&message)).await?;
                let _ = std::fs::remove_file(path(data, id));
                Ok(Tick::Over)
            }
        };
    };

    let Some(job) = vca::job(data, &job_id) else {
        channel.put("status", &refusal("Книгу убрали на ПК")).await?;
        let _ = std::fs::remove_file(path(data, id));
        return Ok(Tick::Over);
    };
    // The chapters first: the status must not announce one that is not there yet.
    for (number, chapter) in job.chapters.iter().enumerate() {
        if chapter.bytes > 0 && !session.uploaded.contains(&number) {
            let audio = vca::chapter_audio(data, &job_id, number)?;
            channel.put(&format!("ch-{number}"), &audio).await?;
            session.uploaded.insert(number);
            save(data, id, &session)?;
        }
    }
    let status = serde_json::to_vec(&JobView::from(job))?;
    let mark = Sha256::digest(&status).to_vec();
    if *sent != mark {
        channel.put("status", &status).await?;
        *sent = mark;
    }
    Ok(Tick::Wait)
}

fn refusal(message: &str) -> Vec<u8> {
    serde_json::json!({ "id": "", "stage": "failed", "error": message }).to_string().into_bytes()
}

fn relay() -> String {
    std::env::var(RELAY_ENV).unwrap_or_else(|_| RELAY.to_string()).trim_end_matches('/').to_string()
}

fn drive(state: Arc<AppState>, id: String) {
    tokio::spawn(async move {
        let base = relay();
        let mut sent = Vec::new();
        loop {
            let now = chrono::Utc::now().timestamp_millis();
            match tick(&state.paths.data_dir, &state.http, &base, &id, &mut sent, now).await {
                Ok(Tick::Over) => break,
                Ok(Tick::Narrate) => vca::kick(state.clone()),
                Ok(Tick::Wait) => {}
                Err(e) => tracing::debug!("VCA channel: {e:#}"),
            }
            tokio::time::sleep(TICK).await;
        }
    });
}

/// Goes on with the channels that were open when the daemon stopped.
pub fn resume(state: Arc<AppState>) {
    for (id, _) in sessions(&state.paths.data_dir) {
        drive(state.clone(), id);
    }
}

/// `POST /api/v1/vca/cloud`: the code this PC's window shows. It carries the secret, so only the host may ask.
pub async fn post_code(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    if !is_local_request(&addr, &headers) {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": "Код показывается только на самом ПК" })))
            .into_response();
    }
    let host = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "Vetro Mind".into());
    match current_code(&state.paths.data_dir, chrono::Utc::now().timestamp_millis(), &host) {
        Ok((id, code, new)) => {
            if new {
                drive(state.clone(), id);
            }
            Json(code).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e.to_string() }))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;
    use axum::extract::Path as UrlPath;
    use axum::routing::get;
    use axum::Router;

    type Objects = Arc<Mutex<Option<BTreeMap<String, Vec<u8>>>>>;

    /// The relay as far as the PC sees it; `None` while no phone has opened the channel.
    async fn fake_relay(objects: Objects) -> String {
        let listing = objects.clone();
        let app = Router::new()
            .route(
                "/v1/channels/{id}",
                get(move || async move {
                    match listing.lock().unwrap().as_ref() {
                        Some(all) => Json(serde_json::json!({
                            "objects": all.iter().map(|(k, v)| (k.clone(), v.len())).collect::<BTreeMap<_, _>>()
                        }))
                        .into_response(),
                        None => StatusCode::NOT_FOUND.into_response(),
                    }
                }),
            )
            .route(
                "/v1/channels/{id}/{name}",
                get({
                    let objects = objects.clone();
                    move |UrlPath((_, name)): UrlPath<(String, String)>| async move {
                        objects.lock().unwrap().as_ref().and_then(|all| all.get(&name).cloned()).ok_or(StatusCode::NOT_FOUND)
                    }
                })
                .put(move |UrlPath((_, name)): UrlPath<(String, String)>, body: Bytes| async move {
                    objects.lock().unwrap().as_mut().map(|all| all.insert(name, body.to_vec()));
                    StatusCode::NO_CONTENT
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{address}")
    }

    /// The same numbers as in Vetro Collection's test: both sides must derive the same channel and keys.
    #[test]
    fn keys_match_the_phone() {
        let keys = Keys::of("AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA").unwrap();
        assert_eq!(keys.id, "31165b071ba72287f27faa79827fced2");
        assert_eq!(keys.access, "fad201d0fdda313383acfedac06d29ac5dd7769d701af72c7a72f4906c711840");
        let blob = hex::decode("070707070707070707070707ee6928e9c0a52a39244c0de3332bab799486d8ce56").unwrap();
        assert_eq!(keys.open("book", &blob).unwrap(), b"hello");
        assert!(keys.open("status", &blob).is_err());
    }

    #[tokio::test]
    async fn an_answer_is_read_only_up_to_its_limit() {
        vetro_tunnel::install_crypto_provider();
        let objects: Objects = Arc::new(Mutex::new(Some(BTreeMap::from([("book".to_string(), vec![7u8; 100_000])]))));
        let url = format!("{}/v1/channels/x/book", fake_relay(objects).await);
        let get = || async { reqwest::get(&url).await.unwrap() };
        assert_eq!(read_up_to(get().await, 100_000).await.unwrap().unwrap().len(), 100_000);
        assert!(read_up_to(get().await, 99_999).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_book_that_is_too_big_ends_the_session() {
        vetro_tunnel::install_crypto_provider();
        let data = tempfile::tempdir().unwrap();
        let data = data.path();
        let objects: Objects = Arc::new(Mutex::new(Some(BTreeMap::from([("book".to_string(), vec![7u8; BOOK_LIMIT + 1])]))));
        let base = fake_relay(objects.clone()).await;
        let (id, _, _) = current_code(data, 1_000, "PC").unwrap();
        let keys = Keys::of(&sessions(data)[0].1.secret).unwrap();
        let over = tick(data, &reqwest::Client::new(), &base, &id, &mut Vec::new(), 2_000).await.unwrap();
        assert_eq!(over, Tick::Over);
        assert!(!path(data, &id).exists());
        let status = objects.lock().unwrap().as_ref().unwrap()["status"].clone();
        assert!(String::from_utf8(keys.open("status", &status).unwrap()).unwrap().contains("failed"));
    }

    #[tokio::test]
    async fn a_book_comes_through_the_channel_and_its_audio_goes_back() {
        vetro_tunnel::install_crypto_provider();
        let data = tempfile::tempdir().unwrap();
        let data = data.path();
        let objects: Objects = Default::default();
        let base = fake_relay(objects.clone()).await;
        let http = reqwest::Client::new();
        let (id, code, new) = current_code(data, 1_000, "PC").unwrap();
        assert!(new && code.qr.starts_with("vetromind://vca?d="));
        assert_eq!(current_code(data, 2_000, "PC").unwrap().0, id, "the same code while it waits");
        let keys = Keys::of(&sessions(data)[0].1.secret).unwrap();
        let mut sent = Vec::new();
        assert_eq!(tick(data, &http, &base, &id, &mut sent, 2_000).await.unwrap(), Tick::Wait);

        let book = serde_json::json!({ "work_id": "w", "title": "Книга", "language": "ru",
            "chapters": [{ "title": "1", "chunks": ["Привет, мир."] }] });
        let sealed = keys.seal("book", book.to_string().as_bytes()).unwrap();
        *objects.lock().unwrap() = Some(BTreeMap::from([("book".to_string(), sealed)]));
        assert_eq!(tick(data, &http, &base, &id, &mut sent, 3_000).await.unwrap(), Tick::Narrate);
        assert_ne!(current_code(data, 3_000, "PC").unwrap().0, id, "a scanned code is used up");

        let job_id = sessions(data).into_iter().find(|(i, _)| *i == id).unwrap().1.job_id.unwrap();
        vca::finish_chapter_for_test(data, &job_id, 0, b"OggS-audio");
        tick(data, &http, &base, &id, &mut sent, 4_000).await.unwrap();
        let stored = |name: &str| objects.lock().unwrap().as_ref().unwrap()[name].clone();
        assert_eq!(keys.open("ch-0", &stored("ch-0")).unwrap(), b"OggS-audio");
        let status: serde_json::Value = serde_json::from_slice(&keys.open("status", &stored("status")).unwrap()).unwrap();
        assert_eq!(status["chapters"][0]["bytes"], 10);

        // The phone has everything and deletes the channel.
        *objects.lock().unwrap() = None;
        assert_eq!(tick(data, &http, &base, &id, &mut sent, 5_000).await.unwrap(), Tick::Over);
        assert!(vca::job(data, &job_id).is_none());
        assert!(!path(data, &id).exists());
    }
}
