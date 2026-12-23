//! The MCP server another agent drives the harness through (Streamable HTTP, `/agent/mcp`).
//!
//! It adds no power of its own: every tool is a request to the host's router made with the caller's agent key,
//! so what `agent_key::closed` shuts stays shut here too.
mod reference;
#[cfg(test)]
mod tests;

use super::{agent_key, build_router, is_local_request, local_mcp, AppState};
use anyhow::{anyhow, ensure, Context, Result};
use axum::{
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, State},
    http::{header, HeaderMap, Method, Request, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use base64::Engine;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tower::ServiceExt;

pub(crate) const PATH: &str = "/agent/mcp";
/// What a tool hands back to a model at most; a longer answer is cut and says so.
const TEXT_LIMIT: usize = 60_000;
const BODY_LIMIT: usize = 8 * 1024 * 1024;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/agent/mcp", post(rpc)).layer(DefaultBodyLimit::max(4 * 1024 * 1024))
}

struct Caller {
    st: Arc<AppState>,
    key: String,
    peer: SocketAddr,
    local: bool,
}

const INSTRUCTIONS: &str = "Vetro Mind is an AI harness on the user's computer: chats, projects, local and cloud models, \
tools that run commands and edit files, media generation and more. To give it work use start_task, then follow it with \
task_status and answer its cards with answer_card. Everything else it can do is reached with api_request; read \
api_reference first to learn the paths and bodies. Saved keys, device pairing, protected-mode codes and GPU rentals are \
closed to you. Ask your user before approving or doing anything that deletes, overwrites, spends or sends data.";

fn tool(name: &str, description: &str, properties: Value, required: &[&str], read_only: bool) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": properties, "required": required, "additionalProperties": false},
        "annotations": {"readOnlyHint": read_only, "destructiveHint": !read_only},
    })
}

/// The tools with their schemas: what `tools/list` answers and what the settings screen shows.
pub(crate) fn tools() -> Value {
    let string = |what: &str| json!({"type": "string", "description": what});
    json!([
        tool("list_projects", "Project folders the harness works in.", json!({}), &[], true),
        tool("list_chats", "Chats, newest first. Give project_id to see one project's chats.",
            json!({"project_id": string("Only chats of this project")}), &[], true),
        tool("read_chat", "The latest messages of a chat.",
            json!({"chat_id": string("Chat id"), "limit": {"type": "integer", "description": "How many, 20 by default, 100 at most"}}),
            &["chat_id"], true),
        tool("list_models", "Models a task can use: local ones, cloud ones and those loaded now.", json!({}), &[], true),
        tool("start_task", "Give the harness a task. It can read and edit files and run commands. Returns run_id at once; follow it with task_status.",
            json!({
                "text": string("The task"),
                "model": string("Model id from list_models. By default the chat's model, else the local model already running"),
                "project_id": string("Work inside this project folder"),
                "chat_id": string("Continue this chat instead of starting a new one"),
                "agent": {"type": "boolean", "description": "Allow tools (default true); false is a plain answer"}
            }), &["text"], false),
        tool("task_status", "Wait for a task to finish or to ask something, then report its status, pending card and text.",
            json!({"run_id": string("From start_task"), "wait_seconds": {"type": "integer", "description": "How long to wait, 20 by default, 50 at most"}}),
            &["run_id"], true),
        tool("list_tasks", "Tasks running now and whether they wait for an answer.", json!({}), &[], true),
        tool("answer_card", "Answer the card a task waits on. For an approval give decision; for questions give values or skipped.",
            json!({
                "run_id": string("The task"),
                "request_id": string("pending.id from task_status"),
                "decision": {"type": "string", "enum": ["approve", "reject"]},
                "comment": string("Why it is rejected"),
                "values": {"type": "object", "description": "Answers by question id, for example {\"q1\": \"yes\"}"},
                "skipped": {"type": "boolean", "description": "Leave the questions to the model"}
            }), &["run_id", "request_id"], false),
        tool("stop_task", "Stop a running task.", json!({"run_id": string("The task")}), &["run_id"], false),
        tool("api_reference", "Every request the harness accepts from you, with what it does and its body. Areas: basics, settings, chats, tasks, models, providers, projects, files, branches, generation, voice, modules, mcp, pipelines, apps, cloud, remote, protected, inference.",
            json!({"area": string("One area; omit for the list of all requests")}), &[], true),
        tool("api_request", "Make any request from api_reference.",
            json!({
                "method": {"type": "string", "enum": ["GET", "POST", "PUT", "PATCH", "DELETE"]},
                "path": string("Path with its query, for example /api/v1/search?q=report"),
                "body": {"description": "JSON body"}
            }), &["method", "path"], false),
    ])
}

fn reference_text(area: Option<&str>) -> Result<String> {
    let lines: Vec<String> = reference::CATALOG
        .iter()
        .filter(|(a, ..)| area.is_none_or(|wanted| wanted == *a))
        .map(|(area, method, path, what, body)| {
            let body = if body.is_empty() { String::new() } else { format!("  {body}") };
            format!("[{area}] {method} {path} — {what}{body}")
        })
        .collect();
    ensure!(!lines.is_empty(), "There is no such area");
    Ok(lines.join("\n"))
}

/// One request through the host's own router, as the caller. Its locality is kept, so what only this
/// computer may do stays so for an agent on the network.
async fn call(cx: &Caller, method: Method, path: &str, body: Option<&Value>) -> Result<Response> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "127.0.0.1")
        .header(header::AUTHORIZATION, format!("Bearer {}", cx.key));
    if !cx.local {
        request = request.header("x-forwarded-for", cx.peer.ip().to_string());
    }
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    let mut request = request.body(body.map_or_else(Body::empty, |v| Body::from(v.to_string())))?;
    request.extensions_mut().insert(ConnectInfo(cx.peer));
    Ok(build_router(cx.st.clone()).oneshot(request).await?)
}

async fn read(cx: &Caller, method: Method, path: &str, body: Option<&Value>) -> Result<Value> {
    let response = call(cx, method, path, body).await?;
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), BODY_LIMIT).await.context("The answer is too large")?;
    let value = match bytes.is_empty() {
        true => json!({"ok": true}),
        false => serde_json::from_slice(&bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned())),
    };
    ensure!(status.is_success(), "{}: {}", status.as_u16(), value["error"].as_str().map_or_else(|| value.to_string(), str::to_string));
    Ok(value)
}

async fn get(cx: &Caller, path: &str) -> Result<Value> {
    read(cx, Method::GET, path, None).await
}

fn clip(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((at, _)) => format!("{}\n… cut: {} characters more", &text[..at], text[at..].chars().count()),
        None => text.to_string(),
    }
}

fn text(value: impl Into<String>) -> Vec<Value> {
    vec![json!({"type": "text", "text": clip(&value.into(), TEXT_LIMIT)})]
}

/// An id that goes into a path must stay one segment of it.
fn segment<'a>(args: &'a Value, name: &str) -> Result<&'a str> {
    let id = args[name].as_str().filter(|s| !s.is_empty()).ok_or_else(|| anyhow!("{name} is required"))?;
    ensure!(
        id != "." && id != ".." && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c)),
        "{name} is not an id"
    );
    Ok(id)
}

/// The first event of a run's stream is its whole state.
async fn snapshot(cx: &Caller, run: &str) -> Result<Option<Value>> {
    let response = call(cx, Method::GET, &format!("/api/v1/agent/runs/{run}/events"), None).await?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    ensure!(response.status().is_success(), "{}", response.status());
    let mut stream = response.into_body().into_data_stream();
    let mut seen = Vec::new();
    let event = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(chunk) = stream.next().await {
            seen.extend_from_slice(&chunk?);
            let text = String::from_utf8_lossy(&seen);
            if let Some((first, _)) = text.split_once("\n\n") {
                let data = first.lines().find_map(|l| l.strip_prefix("data:")).unwrap_or_default();
                return Ok::<_, anyhow::Error>(serde_json::from_str(data.trim())?);
            }
        }
        Err(anyhow!("The task sent no state"))
    })
    .await??;
    Ok(Some(event))
}

async fn task_status(cx: &Caller, args: &Value) -> Result<Vec<Value>> {
    let run = segment(args, "run_id")?;
    let wait = Duration::from_secs(args["wait_seconds"].as_u64().unwrap_or(20).min(50));
    let began = tokio::time::Instant::now();
    loop {
        let Some(snap) = snapshot(cx, run).await? else {
            return Ok(text("This task is no longer kept. Its reply is in the chat: use read_chat."));
        };
        let state = &snap["state"];
        let status = state["status"].as_str().unwrap_or_default();
        let over = matches!(status, "done" | "error" | "cancelled");
        if over || !state["pending"].is_null() || began.elapsed() >= wait {
            let reply = state["message"]["content"].as_str().or(snap["text"].as_str()).unwrap_or_default();
            let steps: Vec<_> = state["steps"].as_array().into_iter().flatten()
                .map(|s| format!("{} ({})", s["title"].as_str().unwrap_or_default(), s["status"].as_str().unwrap_or_default()))
                .collect();
            return Ok(text(json!({
                "status": status,
                "finished": over,
                "chat_id": state["chat_id"],
                "pending": state["pending"],
                "error": state["error"],
                "steps": steps,
                "reply": clip(reply, TEXT_LIMIT / 2),
            }).to_string()));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

async fn start_task(cx: &Caller, args: &Value) -> Result<Vec<Value>> {
    let task = args["text"].as_str().filter(|t| !t.trim().is_empty()).context("text is required")?;
    let chat = args["chat_id"].as_str();
    let model = match (args["model"].as_str(), chat) {
        (Some(model), _) => model.to_string(),
        (None, Some(chat)) => get(cx, "/api/v1/chats").await?.as_array().into_iter().flatten()
            .find(|c| c["id"] == chat).and_then(|c| c["model_id"].as_str().map(str::to_string))
            .unwrap_or_else(|| "auto".into()),
        (None, None) => "auto".into(),
    };
    let body = json!({"model": model, "text": task, "agent": args["agent"].as_bool().unwrap_or(true),
        "chat_id": chat, "project_id": args["project_id"]});
    let started = read(cx, Method::POST, "/api/v1/agent/runs", Some(&body)).await?;
    Ok(text(json!({"run_id": started["run_id"], "chat_id": started["chat"]["id"]}).to_string()))
}

async fn list_models(cx: &Caller) -> Result<Vec<Value>> {
    let installed = get(cx, "/api/v1/models").await?;
    let local: Vec<_> = installed.as_array().into_iter().flatten()
        .map(|m| json!({"id": m["id"], "name": m["display_name"], "task": m["task"], "format": m["format"]}))
        .collect();
    let accounts = get(cx, "/api/v1/providers").await?;
    let cloud: Vec<_> = accounts.as_array().into_iter().flatten().filter(|a| a["active"] == true)
        .flat_map(|a| a["selected"].as_array().into_iter().flatten().filter_map(Value::as_str)
            .map(|m| json!({"id": format!("api:{}:{m}", a["id"].as_str().unwrap_or_default()), "provider": a["provider"]})))
        .collect();
    let running = get(cx, "/api/v1/models/running").await?;
    let loaded: Vec<_> = running.as_array().into_iter().flatten().map(|m| m["model_id"].clone()).collect();
    Ok(text(json!({"local": local, "cloud": cloud, "loaded": loaded}).to_string()))
}

async fn api_request(cx: &Caller, args: &Value) -> Result<(Vec<Value>, bool)> {
    let method = match args["method"].as_str().unwrap_or_default() {
        "GET" => Method::GET,
        "POST" => Method::POST,
        "PUT" => Method::PUT,
        "PATCH" => Method::PATCH,
        "DELETE" => Method::DELETE,
        _ => return Err(anyhow!("method must be GET, POST, PUT, PATCH or DELETE")),
    };
    let path = args["path"].as_str().context("path is required")?;
    ensure!(path.starts_with('/') && !path.starts_with("//") && !path.contains('#'), "path must start with a single /");
    let route = path.split('?').next().unwrap_or(path);
    ensure!(route != PATH, "That is this MCP server itself");
    ensure!(route != "/api/v1/ws" && !route.ends_with("/events"), "A live stream cannot be read here: use task_status");
    let mut body = Some(args["body"].clone()).filter(|v| !v.is_null());
    if let (true, Some(Value::Object(map))) = (route == "/v1/chat/completions", body.as_mut()) {
        map.insert("stream".into(), false.into());
    }
    let response = call(cx, method, path, body.as_ref()).await?;
    let status = response.status();
    let kind = response.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let bytes = tokio::time::timeout(Duration::from_secs(300), axum::body::to_bytes(response.into_body(), BODY_LIMIT))
        .await.context("The answer did not end in five minutes")?.context("The answer is too large")?;
    let failed = !status.is_success();
    let content = if kind.starts_with("image/") && !failed {
        vec![json!({"type": "image", "mimeType": kind, "data": base64::engine::general_purpose::STANDARD.encode(&bytes)})]
    } else {
        match std::str::from_utf8(&bytes) {
            Ok(body) => text(format!("{}\n{body}", status.as_u16())),
            Err(_) => text(format!("{}\nbinary answer, {} bytes, {kind}", status.as_u16(), bytes.len())),
        }
    };
    Ok((content, failed))
}

/// Runs a tool; the flag says the harness refused or failed.
async fn run_tool(cx: &Caller, name: &str, args: &Value) -> Result<(Vec<Value>, bool)> {
    let done = |content| Ok((content, false));
    match name {
        "list_projects" => done(text(get(cx, "/api/v1/projects").await?.to_string())),
        "list_chats" => {
            let all = get(cx, "/api/v1/chats").await?;
            let project = args["project_id"].as_str();
            let chats: Vec<_> = all.as_array().into_iter().flatten()
                .filter(|c| project.is_none_or(|p| c["project_id"] == p))
                .take(200)
                .map(|c| json!({"id": c["id"], "title": c["title"], "project_id": c["project_id"], "model_id": c["model_id"], "updated_at_ms": c["updated_at_ms"]}))
                .collect();
            done(text(Value::Array(chats).to_string()))
        }
        "read_chat" => {
            let chat = segment(args, "chat_id")?;
            let all = get(cx, &format!("/api/v1/chats/{chat}/messages")).await?;
            let all = all.as_array().cloned().unwrap_or_default();
            let keep = args["limit"].as_u64().unwrap_or(20).clamp(1, 100) as usize;
            let latest: Vec<_> = all.iter().skip(all.len().saturating_sub(keep))
                .map(|m| json!({"role": m["role"], "content": clip(m["content"].as_str().unwrap_or_default(), 8_000), "model_id": m["model_id"]}))
                .collect();
            done(text(Value::Array(latest).to_string()))
        }
        "list_models" => done(list_models(cx).await?),
        "start_task" => done(start_task(cx, args).await?),
        "task_status" => done(task_status(cx, args).await?),
        "list_tasks" => done(text(get(cx, "/api/v1/agent/runs").await?.to_string())),
        "answer_card" => {
            let run = segment(args, "run_id")?;
            let request = args["request_id"].as_str().context("request_id is required")?;
            let mut answer = json!({"request_id": request});
            if let Some(decision) = args["decision"].as_str() {
                answer["decision"] = decision.into();
                answer["approved"] = (decision == "approve").into();
            }
            for field in ["comment", "values", "skipped"] {
                if !args[field].is_null() {
                    answer[field] = args[field].clone();
                }
            }
            done(text(read(cx, Method::POST, &format!("/api/v1/agent/runs/{run}/answer"), Some(&answer)).await?.to_string()))
        }
        "stop_task" => {
            let run = segment(args, "run_id")?;
            done(text(read(cx, Method::DELETE, &format!("/api/v1/agent/runs/{run}"), None).await?.to_string()))
        }
        "api_reference" => done(text(reference_text(args["area"].as_str())?)),
        "api_request" => api_request(cx, args).await,
        _ => Err(anyhow!("There is no tool {name}")),
    }
}

fn fail(id: &Value, code: i32, message: &str) -> Response {
    Json(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})).into_response()
}

async fn rpc(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    // Unlike the rest of the host, this address needs the key on this computer too.
    let local = is_local_request(&peer, &headers);
    let key = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ")).map(str::trim)
        .filter(|t| agent_key::admit(&st, t, local, &Method::POST, PATH).is_ok());
    let Some(key) = key else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let cx = Caller { key: key.to_string(), st, peer, local };
    let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
        return fail(&Value::Null, -32700, "Parse error");
    };
    let id = &msg["id"];
    let Some(method) = msg["method"].as_str().filter(|_| msg["jsonrpc"] == "2.0") else {
        return fail(&Value::Null, -32600, "Invalid Request");
    };
    if msg.get("id").is_none() {
        return StatusCode::ACCEPTED.into_response();
    }
    let params = &msg["params"];
    const GUIDE: &str = "vetro://api-reference";
    let result = match method {
        "initialize" => {
            let version = params["protocolVersion"].as_str().filter(|v| local_mcp::VERSIONS.contains(v))
                .unwrap_or(local_mcp::VERSIONS[0]);
            json!({"protocolVersion": version, "serverInfo": {"name": "vetro-harness", "version": env!("CARGO_PKG_VERSION")},
                "capabilities": {"tools": {}, "resources": {}}, "instructions": INSTRUCTIONS})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "resources/list" => json!({"resources": [{"uri": GUIDE, "name": "API reference",
            "description": "Every request the harness accepts from an agent", "mimeType": "text/plain"}]}),
        "resources/templates/list" => json!({"resourceTemplates": []}),
        "resources/read" => {
            if params["uri"] != GUIDE {
                return fail(id, -32002, "Unknown resource");
            }
            json!({"contents": [{"uri": GUIDE, "mimeType": "text/plain", "text": reference_text(None).unwrap_or_default()}]})
        }
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return fail(id, -32602, "Expected a tool name");
            };
            let (content, failed) = run_tool(&cx, name, &params["arguments"]).await
                .unwrap_or_else(|e| (text(e.to_string()), true));
            json!({"content": content, "isError": failed})
        }
        _ => return fail(id, -32601, "Method not found"),
    };
    Json(json!({"jsonrpc": "2.0", "id": id, "result": result})).into_response()
}
