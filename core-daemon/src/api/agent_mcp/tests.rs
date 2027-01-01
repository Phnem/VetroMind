use super::reference::CATALOG;
use super::*;
use crate::api::agent_key::closed;
use axum::http::Method;
use reqwest::Client;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};

/// Every file whose routes `build_router` merges.
const SOURCES: &[&str] = &[
    include_str!("../mod.rs"),
    include_str!("../agent_key.rs"),
    include_str!("../local_mcp/mod.rs"),
    include_str!("../../agent/mod.rs"),
    include_str!("../../apps/mod.rs"),
    include_str!("../../budgets.rs"),
    include_str!("../../generation.rs"),
    include_str!("../../inference/mod.rs"),
    include_str!("../../providers.rs"),
    include_str!("../../sites.rs"),
    include_str!("../../telegram.rs"),
    include_str!("../../timers.rs"),
    include_str!("../../trust/mod.rs"),
    include_str!("../../workspaces/mod.rs"),
];

fn routes_in(source: &str) -> Vec<(Method, String)> {
    let mut found = Vec::new();
    for piece in source.split(".route(").skip(1) {
        // The call ends where its parenthesis closes.
        let mut depth = 1;
        let end = piece
            .char_indices()
            .find(|(_, c)| {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                depth == 0
            })
            .map_or(piece.len(), |(at, _)| at);
        let Some((path, methods)) = piece[..end].trim_start().strip_prefix('"').and_then(|rest| rest.split_once('"')) else {
            continue;
        };
        for (name, method) in [("get(", Method::GET), ("post(", Method::POST), ("put(", Method::PUT), ("patch(", Method::PATCH), ("delete(", Method::DELETE)] {
            let used = methods
                .match_indices(name)
                .any(|(at, _)| !methods[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_'));
            if used {
                found.push((method, path.to_string()));
            }
        }
    }
    found
}

fn concrete(path: &str) -> String {
    path.split('/').map(|part| if part.starts_with('{') { "x" } else { part }).collect::<Vec<_>>().join("/")
}

#[test]
fn every_route_is_described_to_the_agent_or_shut_to_it() {
    // A file's inline tests declare routes of their stand-in servers: those are not the host's.
    let routes: Vec<_> = SOURCES.iter().flat_map(|s| routes_in(s.split("mod tests {").next().unwrap_or(s))).collect();
    assert!(routes.len() > 200, "only {} routes were read", routes.len());
    let described = |method: &Method, path: &str| CATALOG.iter().any(|(_, m, p, ..)| *m == method.as_str() && *p == path);
    let missing: Vec<String> = routes
        .iter()
        .filter(|(method, path)| !closed(method, &concrete(path)) && !described(method, path))
        .map(|(method, path)| format!("{method} {path}"))
        .collect();
    assert!(missing.is_empty(), "describe these in reference.rs or close them: {missing:#?}");
    let stale: Vec<String> = CATALOG
        .iter()
        .filter(|(_, method, path, ..)| {
            !routes.iter().any(|(m, p)| m.as_str() == *method && p == path)
                || closed(&method.parse().unwrap(), &concrete(path))
        })
        .map(|(_, method, path, ..)| format!("{method} {path}"))
        .collect();
    assert!(stale.is_empty(), "described but absent or shut: {stale:#?}");
}

#[tokio::test]
async fn an_agent_drives_a_task_through_mcp() {
    let (_dir, st) = crate::remote::tests::test_state();
    // A model on loopback: it first asks one question, then answers.
    let calls = Arc::new(AtomicUsize::new(0));
    let heard = Arc::new(Mutex::new(String::new()));
    let (count, seen) = (calls.clone(), heard.clone());
    let model = axum::Router::new().route(
        "/v1/chat/completions",
        post(move |body: String| {
            let first = count.fetch_add(1, Ordering::SeqCst) == 0;
            let choice = if first {
                let arguments = json!({"title": "Уточнение", "questions": [{"question": "Цвет?", "type": "single", "options": ["Синий", "Зелёный"]}]});
                json!({"delta": {"tool_calls": [{"index": 0, "id": "c1", "type": "function", "function": {"name": "ask_user", "arguments": arguments.to_string()}}]}, "finish_reason": "tool_calls"})
            } else {
                *seen.lock().unwrap() = body;
                json!({"delta": {"content": "Готово"}, "finish_reason": "stop"})
            };
            async move {
                ([("content-type", "text/event-stream")], format!("data: {}\n\ndata: [DONE]\n\n", json!({"choices": [choice]})))
            }
        }),
    );
    let model_socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_url = format!("http://{}", model_socket.local_addr().unwrap());
    let model_server = tokio::spawn(async move { axum::serve(model_socket, model).await.unwrap() });
    let session = crate::db::CloudSessionRecord {
        id: "test".into(), provider: "mock".into(), external_instance_id: None, model_id: "test".into(),
        gpu_name: "test".into(), hourly_rate_usd: 0., time_limit_minutes: 60, idle_timeout_minutes: 0,
        status: "running".into(), endpoint_url: None, started_at_ms: 0, last_activity_ms: 0, expires_at_ms: i64::MAX,
    };
    st.backends.attach_cloud("mock".into(), &session, Client::builder().no_proxy().build().unwrap(), model_url).await;

    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", socket.local_addr().unwrap());
    let service = build_router(st.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let server = tokio::spawn(async move { axum::serve(socket, service).await.unwrap() });
    let c = Client::builder().no_proxy().build().unwrap();
    let manage = format!("{origin}/api/v1/agent-key");
    let issued: Value = c.post(&manage).send().await.unwrap().json().await.unwrap();
    let key = issued["key"].as_str().unwrap().to_string();
    assert!(issued["mcp"].as_str().unwrap().ends_with(PATH));
    assert_eq!(issued["tools"], tools());

    let url = format!("{origin}{PATH}");
    let request = |method: &str, params: Value| {
        c.post(&url).bearer_auth(&key).json(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
    };
    let rpc = |method: &'static str, params: Value| {
        let sent = request(method, params);
        async move { sent.send().await.unwrap().json::<Value>().await.unwrap()["result"].clone() }
    };
    let tool = |name: &'static str, arguments: Value| {
        let sent = request("tools/call", json!({"name": name, "arguments": arguments}));
        async move {
            let result = sent.send().await.unwrap().json::<Value>().await.unwrap()["result"].clone();
            (result["content"][0]["text"].as_str().unwrap_or_default().to_string(), result["isError"].as_bool().unwrap())
        }
    };
    let parsed = |text: &str| serde_json::from_str::<Value>(text).unwrap();

    // The address needs the key even on this computer, and a paired or made-up one is not it.
    let bare = c.post(&url).json(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}));
    assert_eq!(bare.send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    let wrong = c.post(&url).bearer_auth(format!("vak_{}", "0".repeat(64))).json(&json!({}));
    assert_eq!(wrong.send().await.unwrap().status(), StatusCode::UNAUTHORIZED);

    let hello = rpc("initialize", json!({"protocolVersion": "2025-06-18"})).await;
    assert_eq!(hello["protocolVersion"], "2025-06-18");
    assert_eq!(hello["serverInfo"]["name"], "vetro-harness");
    let notified = c.post(&url).bearer_auth(&key).json(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    assert_eq!(notified.send().await.unwrap().status(), StatusCode::ACCEPTED);

    let listed = rpc("tools/list", json!({})).await;
    for entry in listed["tools"].as_array().unwrap() {
        assert_eq!(entry["inputSchema"]["type"], "object");
        let sent = request("tools/call", json!({"name": entry["name"], "arguments": {}}));
        let answer: Value = sent.send().await.unwrap().json().await.unwrap();
        assert!(!answer.to_string().contains("There is no tool"), "{} is listed but not handled", entry["name"]);
    }
    let guide = rpc("resources/read", json!({"uri": "vetro://api-reference"})).await;
    assert!(guide["contents"][0]["text"].as_str().unwrap().contains("PUT /api/v1/settings"));

    let (settings, failed) = tool("api_request", json!({"method": "GET", "path": "/api/v1/settings"})).await;
    assert!(!failed && settings.starts_with("200\n"), "{settings}");
    for (method, path) in [("PUT", "/api/v1/secrets/vast_api_key"), ("GET", "/api/v1/agent-key"), ("POST", "/api/v1/pairing/qr")] {
        let (answer, failed) = tool("api_request", json!({"method": method, "path": path, "body": {"value": "x"}})).await;
        assert!(failed && answer.starts_with("403\n"), "{method} {path}: {answer}");
    }
    assert!(st.secrets.get("vast_api_key").is_none());
    let (stream, failed) = tool("api_request", json!({"method": "GET", "path": "/api/v1/agent/runs/x/events"})).await;
    assert!(failed && stream.contains("task_status"), "{stream}");

    // A whole task: start it, meet its question, answer, read the reply.
    let (started, failed) = tool("start_task", json!({"text": "Спроси цвет", "model": "mock"})).await;
    assert!(!failed, "{started}");
    let started = parsed(&started);
    let (run, chat) = (started["run_id"].as_str().unwrap().to_string(), started["chat_id"].as_str().unwrap().to_string());
    let (waiting, failed) = tool("task_status", json!({"run_id": run, "wait_seconds": 30})).await;
    let waiting = parsed(&waiting);
    assert!(!failed && waiting["pending"]["type"] == "ask", "{waiting}");
    let question = waiting["pending"]["questions"][0]["id"].as_str().unwrap().to_string();
    let (answered, failed) = tool("answer_card", json!({"run_id": run, "request_id": waiting["pending"]["id"], "values": {question: "Синий"}})).await;
    assert!(!failed, "{answered}");
    let (done, _) = tool("task_status", json!({"run_id": run, "wait_seconds": 30})).await;
    let done = parsed(&done);
    assert!(done["finished"] == true && done["status"] == "done", "{done}");
    assert!(done["reply"].as_str().unwrap().contains("Готово"), "{done}");
    assert!(heard.lock().unwrap().contains("Синий"), "the answer reaches the model");
    let (history, _) = tool("read_chat", json!({"chat_id": chat})).await;
    assert!(history.contains("Спроси цвет") && history.contains("Готово"), "{history}");
    let (chats, _) = tool("list_chats", json!({})).await;
    assert!(chats.contains(&chat));

    // From elsewhere it works only when switched on, and what needs this computer still does.
    let away = |request: reqwest::RequestBuilder| request.header("X-Forwarded-For", "192.168.1.10");
    let ping = || request("ping", json!({}));
    assert_eq!(away(ping()).send().await.unwrap().status(), StatusCode::FORBIDDEN);
    c.patch(&manage).json(&json!({"network": true})).send().await.unwrap();
    assert_eq!(away(ping()).send().await.unwrap().status(), StatusCode::OK);
    let attach = request("tools/call", json!({"name": "api_request", "arguments": {"method": "POST", "path": "/api/v1/projects/attach", "body": {"path": "C:/"}}}));
    let refused: Value = away(attach).send().await.unwrap().json().await.unwrap();
    assert!(refused["result"]["content"][0]["text"].as_str().unwrap().starts_with("403\n"), "{refused}");

    server.abort();
    model_server.abort();
}
