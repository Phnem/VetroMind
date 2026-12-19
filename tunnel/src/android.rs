//! JNI surface for the Android app (`ai.vetro.net.VetroTunnelNative`).
//!
//! The app hands over the routes from the pairing QR as JSON, gets a loopback port back and points its ordinary HTTP
//! client at `http://127.0.0.1:<port>`. The proxy picks LAN, iroh or Cloudflare per connection.

use crate::iroh_link::Options;
use crate::{Tunnel, TunnelConfig};
use jni::objects::{JClass, JObject, JString};
use jni::sys::{jint, jstring};
use jni::JNIEnv;
use std::ffi::c_void;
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

/// iroh reads the active network's DNS servers through JNI, which needs the JVM and an application context. The global
/// reference is leaked on purpose: both pointers must stay valid until the process exits.
fn publish_android_context(env: &mut JNIEnv, context: &JObject) -> bool {
    static DONE: OnceLock<bool> = OnceLock::new();
    *DONE.get_or_init(|| {
        let (Ok(vm), Ok(global)) = (env.get_java_vm(), env.new_global_ref(context)) else { return false };
        let raw = global.as_obj().as_raw() as *mut c_void;
        std::mem::forget(global);
        unsafe { iroh::dns::install_android_jni_context(vm.get_java_vm_pointer() as *mut c_void, raw) };
        true
    })
}

/// Starts (or restarts) the proxy. Returns the loopback port, or -1 when the config is unusable.
#[no_mangle]
pub extern "system" fn Java_ai_vetro_net_VetroTunnelNative_start(
    mut env: JNIEnv,
    _class: JClass,
    context: JObject,
    config: JString,
) -> jint {
    if !publish_android_context(&mut env, &context) {
        return -1;
    }
    let Ok(text) = env.get_string(&config) else { return -1 };
    let Ok(cfg) = serde_json::from_str::<TunnelConfig>(&String::from(text)) else { return -1 };
    let rt = runtime();
    if let Some(old) = slot().lock().unwrap().take() {
        old.stop();
    }
    match rt.block_on(Tunnel::start(cfg, Options::default())) {
        Ok(tunnel) => {
            let port = tunnel.port as jint;
            *slot().lock().unwrap() = Some(tunnel);
            port
        }
        Err(_) => -1,
    }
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
