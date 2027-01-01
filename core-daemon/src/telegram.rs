//! The host's side of the Telegram route.
//!
//! The owner creates one bot by hand and pastes its token. That bot does the rest: it turns on bot-to-bot mode and bot
//! management for itself, and every client device gets a bot of its own, created by the owner with one confirmation.

use crate::api::{build_router, is_local_request, AppState};
use anyhow::{anyhow, bail, Result};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use base64::Engine;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as ConnBuilder;
use hyper_util::service::TowerToHyperService;
use rand::RngCore;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use vetro_tunnel::tg::{
    encode_key, exchange_key, host_link, new_exchange, readable, sender_is, spawn_sender, Bot, Mark, PairingCode, TgRoute,
};
use vetro_tunnel::TunnelConfig;

/// An account may own about twenty bots.
const SLOTS: usize = 20;
const ADD_WINDOW: Duration = Duration::from_secs(10 * 60);
const PEER: [u8; 4] = [100, 64, 0, 3];
const NO_FREE_BOT: &str = "no_free_bot";

/// Marks a request that arrived through the bot in this slot.
#[derive(Clone, Copy)]
pub struct TgDevice(pub usize);

#[derive(Serialize, Deserialize, Clone)]
struct Host {
    token: String,
    username: String,
    /// The Telegram user who confirmed the first device; nobody else may add one.
    owner: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Device {
    bot_id: i64,
    username: String,
    token: String,
    psk: String,
    client_id: Option<String>,
}

#[derive(Default)]
pub struct Hub {
    task: Mutex<Option<JoinHandle<()>>>,
    links: Mutex<HashMap<usize, mpsc::Sender<Vec<u8>>>>,
    /// The link under the new key of a device that has just paired; it replaces the old one with its first packet.
    next: Mutex<HashMap<usize, ([u8; 32], mpsc::Sender<Vec<u8>>)>>,
    /// Username suggested for the bot being created, and when.
    pending: Mutex<Option<(String, Instant)>>,
    error: Mutex<String>,
}

/// The newest packet taken under each key, kept across restarts so that an old one is not obeyed twice.
mod marks {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::path::Path;

    /// Packets expire after minutes, so a mark nobody has touched for a day guards nothing.
    const KEEP_MS: i64 = 24 * 60 * 60 * 1000;
    static FILE: Mutex<()> = Mutex::new(());

    #[derive(Serialize, Deserialize)]
    struct Entry {
        mark: Mark,
        at_ms: i64,
    }

    fn name(psk: &[u8; 32]) -> String {
        hex::encode(Sha256::digest(psk))
    }

    fn read(data: &Path) -> HashMap<String, Entry> {
        std::fs::read(data.join("telegram_seen.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn last(data: &Path, psk: &[u8; 32]) -> Option<Mark> {
        let _lock = FILE.lock().unwrap();
        read(data).get(&name(psk)).map(|e| e.mark)
    }

    pub fn record(data: &Path, psk: &[u8; 32], mark: Mark) -> Result<()> {
        let _lock = FILE.lock().unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        let mut all = read(data);
        all.retain(|_, e| now - e.at_ms < KEEP_MS);
        all.insert(name(psk), Entry { mark, at_ms: now });
        let tmp = data.join("telegram_seen.tmp");
        std::fs::write(&tmp, serde_json::to_vec(&all)?)?;
        std::fs::rename(&tmp, data.join("telegram_seen.json"))?;
        Ok(())
    }
}

fn load<T: DeserializeOwned>(state: &AppState, key: &str) -> Option<T> {
    serde_json::from_str(&state.secrets.get(key)?).ok()
}

fn save<T: Serialize>(state: &AppState, key: &str, value: &T) -> Result<()> {
    state.secrets.set(key, &serde_json::to_string(value)?)
}

fn slot_key(slot: usize) -> String {
    format!("tg_device_{slot}")
}

fn devices(state: &AppState) -> Vec<(usize, Device)> {
    (0..SLOTS).filter_map(|slot| Some((slot, load(state, &slot_key(slot))?))).collect()
}

/// The paired client using this bot, unless it was revoked since.
fn user_of(state: &AppState, device: &Device) -> Option<crate::db::PairedClientRecord> {
    let id = device.client_id.as_deref()?;
    state.db.list_paired_clients().ok()?.into_iter().find(|c| c.id == id && !c.revoked)
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut raw = [0u8; N];
    rand::thread_rng().fill_bytes(&mut raw);
    raw
}

fn new_key() -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

/// Takes the token of the bot the owner made by hand.
async fn setup(state: &Arc<AppState>, token: &str) -> Result<String> {
    let token = token.trim().to_string();
    let bot = Bot::new(token.clone());
    let me = bot.call("getMe", json!({})).await?;
    let username = me["username"].as_str().ok_or_else(|| anyhow!("Telegram gave no username"))?.to_string();
    bot.call("setMySettings", json!({ "can_communicate_with_bots": true, "can_manage_bots": true })).await?;
    let previous: Option<Host> = load(state, "tg_host");
    let same = previous.as_ref().is_some_and(|h| h.username == username);
    if !same {
        // The device bots belong to the previous host bot and cannot be managed by this one.
        for slot in 0..SLOTS {
            let _ = state.secrets.delete(&slot_key(slot));
        }
    }
    let owner = previous.filter(|_| same).and_then(|h| h.owner);
    save(state, "tg_host", &Host { token, username: username.clone(), owner })?;
    start(state);
    Ok(username)
}

/// (Re)starts polling the host bot and the links of every device.
pub fn start(state: &Arc<AppState>) {
    let hub = &state.remote.telegram;
    if let Some(old) = hub.task.lock().unwrap().take() {
        old.abort();
    }
    hub.links.lock().unwrap().clear();
    hub.next.lock().unwrap().clear();
    let Some(host) = load::<Host>(state, "tg_host") else { return };
    for (slot, device) in devices(state) {
        attach(state, &host, slot, &device);
    }
    let serving = state.clone();
    *hub.task.lock().unwrap() = Some(tokio::spawn(poll(serving, host)));
}

fn key_of(host: &Host, device: &Device) -> Option<[u8; 32]> {
    TgRoute { token: device.token.clone(), host_bot: host.username.clone(), psk: device.psk.clone() }.key().ok()
}

/// Opens the link to one device; an earlier link in the same slot ends.
fn attach(state: &Arc<AppState>, host: &Host, slot: usize, device: &Device) {
    let Some(psk) = key_of(host, device) else { return };
    let inbound = open_link(state, host, slot, device, &psk);
    state.remote.telegram.next.lock().unwrap().remove(&slot);
    state.remote.telegram.links.lock().unwrap().insert(slot, inbound);
}

fn open_link(state: &Arc<AppState>, host: &Host, slot: usize, device: &Device, psk: &[u8; 32]) -> mpsc::Sender<Vec<u8>> {
    let wire = spawn_sender(Bot::new(host.token.clone()), device.username.clone());
    let (data, key) = (state.paths.data_dir.clone(), *psk);
    let (inbound, mut streams) = host_link(psk, wire, marks::last(&data, psk), move |mark| {
        if let Err(e) = marks::record(&data, &key, mark) {
            tracing::warn!("telegram: the last packet was not written down: {e:#}");
        }
    });
    let serving = state.clone();
    tokio::spawn(async move {
        while let Some(stream) = streams.recv().await {
            let app = build_router(serving.clone())
                .layer(Extension(ConnectInfo(SocketAddr::from((PEER, 0)))))
                .layer(Extension(TgDevice(slot)));
            tokio::spawn(async move {
                let _ = ConnBuilder::new(TokioExecutor::new())
                    .serve_connection_with_upgrades(TokioIo::new(stream), TowerToHyperService::new(app))
                    .await;
            });
        }
    });
    inbound
}

/// Moves a device that has just paired to a key the connection code does not reveal. Returns the host's public key and
/// the new key; the old link keeps serving until the device speaks under the new one, so this answer still reaches it.
pub fn rekey(state: &Arc<AppState>, slot: usize, device_public: &str) -> Option<(String, [u8; 32])> {
    let host: Host = load(state, "tg_host")?;
    let mut device: Device = load(state, &slot_key(slot))?;
    let (secret, public) = new_exchange();
    let psk = exchange_key(&key_of(&host, &device)?, secret, device_public).ok()?;
    device.psk = encode_key(&psk);
    save(state, &slot_key(slot), &device).ok()?;
    let inbound = open_link(state, &host, slot, &device, &psk);
    state.remote.telegram.next.lock().unwrap().insert(slot, (psk, inbound));
    Some((public, psk))
}

/// Where a packet of this device goes. The first one under the new key ends the old link.
fn link_for(hub: &Hub, slot: usize, packet: &[u8]) -> Option<mpsc::Sender<Vec<u8>>> {
    let mut next = hub.next.lock().unwrap();
    if next.get(&slot).is_some_and(|(psk, _)| readable(psk, packet)) {
        let (_, inbound) = next.remove(&slot)?;
        hub.links.lock().unwrap().insert(slot, inbound);
    }
    hub.links.lock().unwrap().get(&slot).cloned()
}

async fn poll(state: Arc<AppState>, mut host: Host) {
    let bot = Bot::new(host.token.clone());
    let mut offset = 0i64;
    loop {
        let updates = match bot.updates(offset).await {
            Ok(updates) => updates,
            Err(e) => {
                tracing::warn!("telegram: {e:#}");
                *state.remote.telegram.error.lock().unwrap() = format!("{e:#}");
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }
        };
        state.remote.telegram.error.lock().unwrap().clear();
        for update in updates {
            offset = update["update_id"].as_i64().map_or(offset, |id| id + 1);
            if update["managed_bot"].is_object() {
                if let Err(e) = add_bot(&state, &bot, &mut host, &update["managed_bot"]).await {
                    tracing::warn!("telegram: the new device bot was not accepted: {e:#}");
                }
                continue;
            }
            let message = &update["message"];
            let Some((slot, _)) = devices(&state).into_iter().find(|(_, d)| sender_is(message, &d.username)) else {
                continue;
            };
            match bot.packet(message).await {
                Ok(Some(packet)) => {
                    if let Some(link) = link_for(&state.remote.telegram, slot, &packet) {
                        let _ = link.send(packet).await;
                    }
                }
                Ok(None) => {}
                Err(e) => tracing::warn!("telegram: {e:#}"),
            }
        }
    }
}

/// Anyone who knows the host bot's name can open a creation link for it, so a new bot counts only while the owner is
/// adding a device, and only from the owner (the first time: only with the name that was just suggested).
fn welcome(owner: Option<i64>, suggested: Option<&str>, creator: i64, username: &str) -> bool {
    let Some(suggested) = suggested else { return false };
    match owner {
        Some(owner) => owner == creator,
        None => suggested.eq_ignore_ascii_case(username),
    }
}

async fn add_bot(state: &Arc<AppState>, bot: &Bot, host: &mut Host, update: &Value) -> Result<()> {
    let creator = update["user"]["id"].as_i64().ok_or_else(|| anyhow!("no creator"))?;
    let bot_id = update["bot"]["id"].as_i64().ok_or_else(|| anyhow!("no bot"))?;
    let username = update["bot"]["username"].as_str().ok_or_else(|| anyhow!("no bot name"))?.to_string();
    let pending = state.remote.telegram.pending.lock().unwrap().clone();
    let suggested = pending.filter(|(_, at)| at.elapsed() < ADD_WINDOW).map(|(name, _)| name);
    if !welcome(host.owner, suggested.as_deref(), creator, &username) {
        bail!("nobody is adding a device, or @{username} was created by someone else");
    }
    let taken = devices(state);
    let slot = taken
        .iter()
        .find(|(_, d)| d.bot_id == bot_id)
        .map(|(slot, _)| *slot)
        .or_else(|| (0..SLOTS).find(|slot| taken.iter().all(|(used, _)| used != slot)))
        .ok_or_else(|| anyhow!("all {SLOTS} device slots are taken"))?;
    let token = bot.call("getManagedBotToken", json!({ "user_id": bot_id })).await?;
    let token = token.as_str().ok_or_else(|| anyhow!("Telegram gave no token"))?.to_string();
    Bot::new(token.clone()).call("setMySettings", json!({ "can_communicate_with_bots": true })).await?;
    let device = Device { bot_id, username, token, psk: new_key(), client_id: None };
    save(state, &slot_key(slot), &device)?;
    host.owner = Some(creator);
    save(state, "tg_host", host)?;
    *state.remote.telegram.pending.lock().unwrap() = None;
    attach(state, host, slot, &device);
    Ok(())
}

/// The link that opens Telegram's "create a bot" window for the next device.
fn add_device(state: &AppState) -> Result<String> {
    let host: Host = load(state, "tg_host").ok_or_else(|| anyhow!("Сначала подключите бота этого ПК"))?;
    let name = format!("vm_{}_bot", hex::encode(random_bytes::<4>()));
    *state.remote.telegram.pending.lock().unwrap() = Some((name.clone(), Instant::now()));
    Ok(format!("https://t.me/newbot/{}/{name}?name=VetroMind%20Device", host.username))
}

/// A connection code for a free bot, valid for five minutes and for one client.
async fn connection_code(state: &Arc<AppState>) -> Result<(String, i64)> {
    let host: Host = load(state, "tg_host").ok_or_else(|| anyhow!("Сначала подключите бота этого ПК"))?;
    let (slot, mut device) = devices(state)
        .into_iter()
        .find(|(_, d)| user_of(state, d).is_none())
        .ok_or_else(|| anyhow!(NO_FREE_BOT))?;
    // Whatever held an earlier code, or the bot before it was revoked, is left with a dead token and key.
    let bot = Bot::new(host.token.clone());
    let token = bot.call("replaceManagedBotToken", json!({ "user_id": device.bot_id })).await?;
    device.token = token.as_str().ok_or_else(|| anyhow!("Telegram gave no token"))?.to_string();
    Bot::new(device.token.clone()).call("setMySettings", json!({ "can_communicate_with_bots": true })).await?;
    device.psk = new_key();
    device.client_id = None;
    save(state, &slot_key(slot), &device)?;
    attach(state, &host, slot, &device);

    let qr = state.pairing.generate_qr(state.bind_port, TunnelConfig::default());
    let code = PairingCode {
        host_id: qr.host_id,
        host_name: qr.host_name,
        token: qr.one_time_token,
        exp: qr.expires_at_ms,
        tg: TgRoute { token: device.token, host_bot: host.username, psk: device.psk },
    };
    Ok((code.encode(), qr.expires_at_ms))
}

/// A client finished pairing through the bot in `slot`: the bot is taken now.
pub fn bind(state: &AppState, slot: usize, client_id: &str) {
    if let Some(mut device) = load::<Device>(state, &slot_key(slot)) {
        device.client_id = Some(client_id.to_string());
        if let Err(e) = save(state, &slot_key(slot), &device) {
            tracing::warn!("telegram: the device was not saved: {e:#}");
        }
    }
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/telegram", get(status))
        .route("/api/v1/telegram/host", post(set_host))
        .route("/api/v1/telegram/devices", post(new_device))
        .route("/api/v1/telegram/code", post(new_code))
}

/// Tokens and bots are managed on the host only; `require_client` lets paired devices through, this does not.
fn refused(addr: &SocketAddr, headers: &HeaderMap) -> Option<Response> {
    (!is_local_request(addr, headers))
        .then(|| error(StatusCode::FORBIDDEN, "Telegram настраивается только на самом хосте".into()))
}

fn error(status: StatusCode, message: String) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

async fn status(State(st): State<Arc<AppState>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap) -> Response {
    if let Some(no) = refused(&addr, &headers) {
        return no;
    }
    let host: Option<Host> = load(&st, "tg_host");
    let devices: Vec<Value> = devices(&st)
        .into_iter()
        .map(|(slot, d)| {
            let user = user_of(&st, &d);
            json!({ "slot": slot, "bot": d.username, "free": user.is_none(), "device": user.map(|u| u.device_name) })
        })
        .collect();
    let problem = st.remote.telegram.error.lock().unwrap().clone();
    Json(json!({
        "configured": host.is_some(),
        "bot": host.map(|h| h.username),
        "devices": devices,
        "error": problem,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct HostBody {
    token: String,
}

async fn set_host(
    State(st): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<HostBody>,
) -> Response {
    if let Some(no) = refused(&addr, &headers) {
        return no;
    }
    match setup(&st, &body.token).await {
        Ok(bot) => Json(json!({ "bot": bot })).into_response(),
        Err(e) => error(StatusCode::BAD_REQUEST, format!("{e:#}")),
    }
}

async fn new_device(State(st): State<Arc<AppState>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap) -> Response {
    if let Some(no) = refused(&addr, &headers) {
        return no;
    }
    match add_device(&st) {
        Ok(url) => Json(json!({ "url": url })).into_response(),
        Err(e) => error(StatusCode::CONFLICT, format!("{e:#}")),
    }
}

async fn new_code(State(st): State<Arc<AppState>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap) -> Response {
    if let Some(no) = refused(&addr, &headers) {
        return no;
    }
    match connection_code(&st).await {
        Ok((code, expires_at_ms)) => Json(json!({ "code": code, "expires_at_ms": expires_at_ms })).into_response(),
        Err(e) if e.to_string() == NO_FREE_BOT => error(StatusCode::CONFLICT, NO_FREE_BOT.into()),
        Err(e) => error(StatusCode::BAD_GATEWAY, format!("{e:#}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_survive_a_restart_and_belong_to_one_key() {
        let data = tempfile::tempdir().unwrap();
        let (one, two) = ([1u8; 32], [2u8; 32]);
        assert_eq!(marks::last(data.path(), &one), None);
        marks::record(data.path(), &one, (5, 9)).unwrap();
        marks::record(data.path(), &two, (6, 1)).unwrap();
        marks::record(data.path(), &one, (5, 10)).unwrap();
        assert_eq!(marks::last(data.path(), &one), Some((5, 10)));
        assert_eq!(marks::last(data.path(), &two), Some((6, 1)));
    }

    #[test]
    fn only_the_owner_adds_devices_and_only_while_adding() {
        assert!(welcome(None, Some("vm_ab_bot"), 7, "VM_ab_bot"));
        assert!(!welcome(None, Some("vm_ab_bot"), 7, "evil_bot"), "a stranger before there is an owner");
        assert!(welcome(Some(7), Some("vm_ab_bot"), 7, "renamed_bot"));
        assert!(!welcome(Some(7), Some("vm_ab_bot"), 8, "vm_ab_bot"), "someone else");
        assert!(!welcome(Some(7), None, 7, "vm_ab_bot"), "nobody is adding a device");
    }
}
