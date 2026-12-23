//! The key another agent uses to drive the harness. It reaches everything except what holds, takes or
//! spends the owner's keys (see `closed`). From another computer it works only when the owner switched
//! that on.
use super::AppState;
use crate::pairing::PairingManager;
use anyhow::Result;
use axum::{
    extract::State,
    http::{header, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use rusqlite::OptionalExtension;
use serde_json::json;
use std::sync::Arc;

/// Tells an agent key apart from a paired device token and from the MCP key.
pub(crate) const PREFIX: &str = "vak_";
const SECRET: &str = "agent_api_key";

pub fn routes() -> Router<Arc<AppState>> {
    // Only this computer manages the key: `require_client` refuses these routes to everyone else.
    Router::new().route("/api/v1/agent-key", get(status).post(issue).patch(reach).delete(revoke))
}

struct Config {
    digest: String,
    network: bool,
}

fn config(st: &AppState) -> Result<Option<Config>> {
    st.db.with_conn(|c| {
        Ok(c.query_row("SELECT digest,network FROM agent_api_key WHERE slot=1", [], |r| {
            Ok(Config { digest: r.get(0)?, network: r.get(1)? })
        })
        .optional()?)
    })
}

/// What stays shut to an agent: the places that hold, take or spend the owner's keys. Everything else the
/// host can do is open to it.
pub(super) fn closed(method: &Method, path: &str) -> bool {
    let read = method == Method::GET;
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match parts.as_slice() {
        // Its own key, the local MCP key, and the tokens of paired devices.
        ["mcp", ..] | ["api", "v1", "agent-key" | "local-mcp" | "pairing", ..] => true,
        ["api", "v1", "secrets", "status"] => !read,
        ["api", "v1", "secrets", ..] => true,
        // Adding an account takes its key; removing one throws the key away. Choosing models does neither.
        ["api", "v1", "providers"] => !read,
        ["api", "v1", "providers", _] => method == Method::DELETE,
        ["api", "v1", "cloudflare", "oauth", ..] | ["api", "v1", "cloud", "colab", "oauth", ..] => true,
        ["api", "v1", "cloudflare", ..] => !read,
        // Renting spends money through the owner's saved key. Stopping a rental stays open.
        ["api", "v1", "cloud", "sessions"] => !read,
        ["api", "v1", "cloud", "sessions", _, "extend"] => true,
        ["api", "v1", "cloud", "colab", "start"] | ["api", "v1", "cloud", "tpu", "connect"] => true,
        // Mints an upload ticket out of the relay's secret.
        ["api", "v1", "media", "relay"] => true,
        // Protected mode: its codes, devices, signatures and stored secrets.
        ["api", "v1", "trust", "sanitize"] => false,
        ["api", "v1", "trust", ..] => !read,
        _ => false,
    }
}

/// Whether a request carrying this key may go on. `local` is the same test the rest of the host uses.
pub(crate) fn admit(
    st: &AppState,
    token: &str,
    local: bool,
    method: &Method,
    path: &str,
) -> std::result::Result<(), (StatusCode, &'static str)> {
    let found = config(st).ok().flatten().filter(|c| c.digest == PairingManager::token_hash(token));
    let Some(key) = found else {
        return Err((StatusCode::UNAUTHORIZED, "Ключ агента не действует: его заменили или отозвали"));
    };
    if !local && !key.network {
        return Err((StatusCode::FORBIDDEN, "Ключ агента действует только на этом ПК"));
    }
    if closed(method, path) {
        return Err((StatusCode::FORBIDDEN, "Это закрыто для ключа агента: здесь ключи, пароли или аренда GPU"));
    }
    Ok(())
}

async fn describe(st: &Arc<AppState>) -> Response {
    let answer = match config(st) {
        Ok(found) => {
            // The key itself lives in the OS vault; the database holds only its hash.
            let key = found.as_ref().and_then(|c| {
                st.secrets.get(SECRET).filter(|k| PairingManager::token_hash(k) == c.digest)
            });
            let network = found.as_ref().is_some_and(|c| c.network);
            let lan = if network { crate::remote::tunnel_config(st).await.lan } else { Vec::new() };
            Json(json!({
                "endpoint": format!("http://127.0.0.1:{}", st.bind_port),
                "mcp": format!("http://127.0.0.1:{}{}", st.bind_port, super::agent_mcp::PATH),
                "tools": super::agent_mcp::tools(),
                "enabled": found.is_some(),
                "network": network,
                "lan": lan.iter().map(|a| format!("http://{a}")).collect::<Vec<_>>(),
                "key": key,
            }))
            .into_response()
        }
        Err(e) => failed(e),
    };
    no_store(answer)
}

fn no_store(mut answer: Response) -> Response {
    answer.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    answer
}

fn failed(error: anyhow::Error) -> Response {
    tracing::warn!("Agent key state: {error}");
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "Не удалось сохранить ключ агента" }))).into_response()
}

async fn status(State(st): State<Arc<AppState>>) -> Response {
    describe(&st).await
}

/// Creates the key, or replaces it: the old one stops working at once. The network switch stays as it was.
async fn issue(State(st): State<Arc<AppState>>) -> Response {
    let key = format!("{PREFIX}{}", hex::encode(rand::random::<[u8; 32]>()));
    let saved = st.secrets.set(SECRET, &key).and_then(|()| {
        st.db.with_conn(|c| {
            c.execute(
                "INSERT INTO agent_api_key(slot,digest,network,issued) VALUES(1,?1,0,?2)
                 ON CONFLICT(slot) DO UPDATE SET digest=?1,issued=?2",
                rusqlite::params![PairingManager::token_hash(&key), chrono::Utc::now().timestamp_millis()],
            )?;
            Ok(())
        })
    });
    match saved {
        Ok(()) => describe(&st).await,
        Err(e) => no_store(failed(e)),
    }
}

#[derive(serde::Deserialize)]
struct Reach {
    network: bool,
}

async fn reach(State(st): State<Arc<AppState>>, Json(body): Json<Reach>) -> Response {
    let saved = st.db.with_conn(|c| {
        c.execute("UPDATE agent_api_key SET network=?1 WHERE slot=1", [body.network])?;
        Ok(())
    });
    match saved {
        Ok(()) => describe(&st).await,
        Err(e) => no_store(failed(e)),
    }
}

async fn revoke(State(st): State<Arc<AppState>>) -> Response {
    // The row goes first: without it the key opens nothing, even if the vault refuses to forget it.
    let removed = st.db.with_conn(|c| {
        c.execute("DELETE FROM agent_api_key", [])?;
        Ok(())
    });
    if let Err(e) = removed {
        return no_store(failed(e));
    }
    if let Err(e) = st.secrets.delete(SECRET) {
        tracing::warn!("The revoked agent key stayed in the vault: {e}");
    }
    describe(&st).await
}

#[cfg(test)]
mod tests;
