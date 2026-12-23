//! Inbound Streamable HTTP. This is independent of the outbound MCP client and pairing tokens.
mod jobs;
mod tools;
use super::AppState;
use crate::pairing::PairingManager;
use anyhow::{anyhow, ensure, Context, Result};
use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use rusqlite::OptionalExtension;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Default)]
pub(crate) struct Gateway {
    work: Mutex<jobs::Work>,
    serial: tokio::sync::Mutex<()>,
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/local-mcp", get(status).post(issue).delete(revoke))
        .route("/mcp", post(rpc))
        .route("/mcp/files/{id}", get(original))
        .layer(DefaultBodyLimit::max(128 * 1024))
}

fn endpoint(st: &AppState) -> String {
    format!("http://127.0.0.1:{}/mcp", st.bind_port)
}

fn config(st: &AppState) -> Result<Option<(String, i64)>> {
    st.db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT digest,issued FROM local_mcp_key WHERE slot=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
    })
}
fn authorized(st: &AppState, hash: &str) -> bool {
    matches!(config(st),Ok(Some((digest,_))) if digest==hash)
}
fn authenticate(st: &AppState, h: &HeaderMap) -> Option<String> {
    let token = h
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")?;
    if !token.starts_with("vmcp_") || token.len() != 69 {
        return None;
    }
    let hash = PairingManager::token_hash(token);
    authorized(st, &hash).then_some(hash)
}
fn secret_response(result: Result<Value>) -> Response {
    let mut resp = match result {
        Ok(v) => Json(v).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":"Не удалось сохранить состояние MCP"})),
        )
            .into_response(),
    };
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    resp
}
async fn status(State(st): State<Arc<AppState>>) -> Response {
    secret_response(
        config(&st).map(
            |v| json!({"endpoint":endpoint(&st),"enabled":v.is_some(),"issued":v.map(|(_,t)|t)}),
        ),
    )
}
async fn issue(State(st): State<Arc<AppState>>) -> Response {
    let key = format!("vmcp_{}", hex::encode(rand::random::<[u8; 32]>()));
    let now = chrono::Utc::now().timestamp_millis();
    let mut work = st.gateway.work.lock().unwrap();
    secret_response(
        st.db
            .with_conn(|c| {
                c.execute(
                    "INSERT OR REPLACE INTO local_mcp_key VALUES(1,?1,?2)",
                    rusqlite::params![PairingManager::token_hash(&key), now],
                )?;
                Ok(())
            })
            .map(|_| {
                work.reset(&st);
                json!({"endpoint":endpoint(&st),"enabled":true,"issued":now,"key":key})
            }),
    )
}
async fn revoke(State(st): State<Arc<AppState>>) -> Response {
    let mut work = st.gateway.work.lock().unwrap();
    secret_response(
        st.db
            .with_conn(|c| {
                c.execute("DELETE FROM local_mcp_key", [])?;
                Ok(())
            })
            .map(|_| {
                work.reset(&st);
                json!({"endpoint":endpoint(&st),"enabled":false})
            }),
    )
}

async fn original(State(st): State<Arc<AppState>>, h: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let work = st.gateway.work.lock().unwrap();
    if authenticate(&st, &h).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match work.png(id) {
        Ok(data) => (
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            data,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(super) const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
fn fail(id: &Value, code: i32, message: &str) -> Response {
    Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})).into_response()
}
fn text_result(v: Value) -> Value {
    json!({"content":[{"type":"text","text":v.to_string()}]})
}

async fn rpc(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let Some(owner) = authenticate(&st, &headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if let Some(v) = headers.get("mcp-protocol-version") {
        if !VERSIONS.contains(&v.to_str().unwrap_or_default()) {
            return StatusCode::BAD_REQUEST.into_response();
        }
    }
    let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
        return fail(&Value::Null, -32700, "Parse error");
    };
    let id = &msg["id"];
    if msg["jsonrpc"] != "2.0"
        || !msg["method"].is_string()
        || !(id.is_null() || id.is_string() || id.is_number())
    {
        return fail(&Value::Null, -32600, "Invalid Request");
    }
    if msg.get("id").is_none() {
        return StatusCode::ACCEPTED.into_response();
    }
    let params = &msg["params"];
    let result = match msg["method"].as_str().unwrap() {
        "initialize" => {
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| VERSIONS.contains(v))
                .unwrap_or(VERSIONS[0]);
            json!({"protocolVersion":version,"serverInfo":{"name":"vetro-mind","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"tools":{},"resources":{}},
            "instructions":"Look up installed models first. Download exact files from Hugging Face only when requested. Poll download_status and job_status. For images use a complete single-file Stable Diffusion model. Review the preview, iterate with generate, then retrieve the original PNG. Never include the access key in prompts."})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":tools::list()}),
        "resources/list" => json!({"resources":st.gateway.work.lock().unwrap().resources()}),
        "resources/templates/list" => json!({"resourceTemplates":[]}),
        "resources/read" => {
            let Some(uri) = params["uri"].as_str() else {
                return fail(id, -32602, "Expected URI");
            };
            let Some(job) = uri
                .strip_prefix("vetro://image/")
                .and_then(|id| id.parse().ok())
            else {
                return fail(id, -32002, "Unknown resource");
            };
            let work = st.gateway.work.lock().unwrap();
            if !authorized(&st, &owner) {
                return StatusCode::UNAUTHORIZED.into_response();
            }
            let Ok(data) = work.png(job) else {
                return fail(id, -32002, "Unknown resource");
            };
            json!({"contents":[{"uri":uri,"mimeType":"image/png","blob":jobs::encode(&data)}]})
        }
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return fail(id, -32602, "Missing tool name");
            };
            let Some(spec) = tools::list().into_iter().find(|t| t["name"] == name) else {
                return fail(id, -32602, "Unknown tool");
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !args.is_object()
                || args
                    .as_object()
                    .unwrap()
                    .keys()
                    .any(|k| spec["inputSchema"]["properties"].get(k).is_none())
            {
                return fail(id, -32602, "Invalid arguments");
            }
            match tools::call(&st, &owner, name, &args).await {
                Ok(v) => v,
                Err(e) => json!({"isError":true,"content":[{"type":"text","text":e.to_string()}]}),
            }
        }
        _ => return fail(id, -32601, "Method not found"),
    };
    if !authorized(&st, &owner) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"jsonrpc":"2.0","id":id,"result":result})),
    )
        .into_response()
}

#[cfg(test)]
mod tests;
