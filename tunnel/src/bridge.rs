//! JNI surface for the Android and desktop apps (`ai.vetro.net.VetroTunnelNative`).
//!
//! The app hands over the routes from the pairing QR as JSON, gets a loopback port back and points its ordinary HTTP
//! client at `http://127.0.0.1:<port>`. The proxy takes the LAN when it can and Telegram otherwise.

use crate::{Tunnel, TunnelConfig};
use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{jint, jstring};
use jni::JNIEnv;
use std::sync::{Mutex, OnceLock};
use tokio::runtime::Runtime;

fn runtime() -> &'static Runtime {
    static RT: OnceLock<Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        crate::install_crypto_provider();
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("vetro-tunnel")
            .build()
            .expect("tokio runtime")
    })
}

fn slot() -> &'static Mutex<Option<Tunnel>> {
    static SLOT: OnceLock<Mutex<Option<Tunnel>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// Starts (or restarts) the proxy. Returns the loopback port, or -1 when the config is unusable.
#[no_mangle]
pub extern "system" fn Java_ai_vetro_net_VetroTunnelNative_start(
    mut env: JNIEnv,
    _class: JClass,
    config: JString,
) -> jint {
    let Ok(text) = env.get_string(&config) else { return -1 };
    let Ok(cfg) = serde_json::from_str::<TunnelConfig>(&String::from(text)) else { return -1 };
    let rt = runtime();
    if let Some(old) = slot().lock().unwrap().take() {
        old.stop();
    }
    match rt.block_on(Tunnel::start(cfg)) {
        Ok(tunnel) => {
            let port = tunnel.port as jint;
            *slot().lock().unwrap() = Some(tunnel);
            port
        }
        Err(_) => -1,
    }
}

/// The dictation in progress (`ai.vetro.net.VetroAsrNative`).
static DICTATION: Mutex<Option<crate::asr::Dictation>> = Mutex::new(None);

#[no_mangle]
pub extern "system" fn Java_ai_vetro_net_VetroAsrNative_start(mut env: JNIEnv, _class: JClass, dir: JString, lang: JString) {
    let Ok(dir) = env.get_string(&dir).map(String::from) else { return };
    let Ok(lang) = env.get_string(&lang).map(String::from) else { return };
    *DICTATION.lock().unwrap() = Some(crate::asr::Dictation::start(dir.into(), lang));
}

/// Returns the text recognized so far.
#[no_mangle]
pub extern "system" fn Java_ai_vetro_net_VetroAsrNative_push(env: JNIEnv, _class: JClass, pcm: JByteArray) -> jstring {
    let text = match (env.convert_byte_array(&pcm), DICTATION.lock().unwrap().as_ref()) {
        (Ok(bytes), Some(dictation)) => dictation.push(&bytes),
        _ => String::new(),
    };
    env.new_string(text).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// Returns the whole text, or null when recognition did not work.
#[no_mangle]
pub extern "system" fn Java_ai_vetro_net_VetroAsrNative_finish(env: JNIEnv, _class: JClass) -> jstring {
    let dictation = DICTATION.lock().unwrap().take();
    match dictation.map(crate::asr::Dictation::finish) {
        Some(Ok(text)) => env.new_string(text).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut()),
        _ => std::ptr::null_mut(),
    }
}

/// The secret of the key exchange in progress.
static EXCHANGE: Mutex<Option<[u8; 32]>> = Mutex::new(None);

/// A public key to send with the pairing request.
#[no_mangle]
pub extern "system" fn Java_ai_vetro_net_VetroTunnelNative_newKey(env: JNIEnv, _class: JClass) -> jstring {
    let (secret, public) = crate::tg::new_exchange();
    *EXCHANGE.lock().unwrap() = Some(secret);
    env.new_string(public).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// Takes the host's answer: `{"tunnel": <routes with the new key>, "access_token": …}`, or an empty string.
#[no_mangle]
pub extern "system" fn Java_ai_vetro_net_VetroTunnelNative_finishPairing(
    mut env: JNIEnv,
    _class: JClass,
    config: JString,
    host_public: JString,
    sealed_token: JString,
) -> jstring {
    let mut text = |value: &JString| env.get_string(value).map(String::from).unwrap_or_default();
    let (config, host_public, sealed_token) = (text(&config), text(&host_public), text(&sealed_token));
    let out = finish_pairing(&config, &host_public, &sealed_token).unwrap_or_default();
    env.new_string(out).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

fn finish_pairing(config: &str, host_public: &str, sealed_token: &str) -> anyhow::Result<String> {
    let mut config: TunnelConfig = serde_json::from_str(config)?;
    let route = config.tg.as_mut().ok_or_else(|| anyhow::anyhow!("no Telegram route"))?;
    let secret = EXCHANGE.lock().unwrap().take().ok_or_else(|| anyhow::anyhow!("no exchange in progress"))?;
    let key = crate::tg::exchange_key(&route.key()?, secret, host_public)?;
    let access_token = crate::tg::open_text(&key, sealed_token)?;
    route.psk = crate::tg::encode_key(&key);
    Ok(serde_json::json!({ "tunnel": serde_json::to_string(&config)?, "access_token": access_token }).to_string())
}

/// JSON of the active route and each route's last error, for the connection screen.
#[no_mangle]
pub extern "system" fn Java_ai_vetro_net_VetroTunnelNative_status(env: JNIEnv, _class: JClass) -> jstring {
    let json = {
        let guard = slot().lock().unwrap();
        match guard.as_ref() {
            Some(tunnel) => {
                let status = runtime().block_on(tunnel.status());
                serde_json::to_string(&status).unwrap_or_else(|_| "{}".into())
            }
            None => "{}".into(),
        }
    };
    env.new_string(json).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_ai_vetro_net_VetroTunnelNative_stop(_env: JNIEnv, _class: JClass) {
    if let Some(old) = slot().lock().unwrap().take() {
        old.stop();
    }
}
