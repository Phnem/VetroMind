use super::*;
use crate::api::build_router;
use crate::db::PairedClientRecord;
use reqwest::Client;
use serde_json::Value;

#[test]
fn the_key_opens_everything_but_what_holds_takes_or_spends_keys() {
    for (method, path) in [
        (Method::GET, "/api/v1/settings"),
        (Method::PUT, "/api/v1/settings"),
        (Method::DELETE, "/api/v1/chats/c"),
        (Method::POST, "/api/v1/agent/runs"),
        (Method::GET, "/api/v1/agent/runs/r/events"),
        (Method::POST, "/agent/mcp"),
        (Method::POST, "/api/v1/mcp/servers"),
        (Method::POST, "/api/v1/downloads"),
        (Method::DELETE, "/api/v1/models/m"),
        (Method::POST, "/api/v1/projects/attach"),
        (Method::POST, "/api/v1/host/stop"),
        (Method::GET, "/api/v1/ws"),
        (Method::GET, "/api/v1/secrets/status"),
        (Method::PATCH, "/api/v1/providers/1"),
        (Method::POST, "/api/v1/providers/1/refresh"),
        (Method::GET, "/api/v1/cloud/sessions"),
        (Method::DELETE, "/api/v1/cloud/sessions/s"),
        (Method::GET, "/api/v1/cloudflare/relay"),
        (Method::GET, "/api/v1/trust/status"),
        (Method::POST, "/api/v1/trust/sanitize"),
    ] {
        assert!(!closed(&method, path), "{method} {path}");
    }
    for (method, path) in [
        (Method::PUT, "/api/v1/secrets/vast_api_key"),
        (Method::DELETE, "/api/v1/secrets/vast_api_key"),
        (Method::GET, "/api/v1/agent-key"),
        (Method::POST, "/api/v1/agent-key"),
        (Method::POST, "/api/v1/pairing/qr"),
        (Method::GET, "/api/v1/pairing/clients"),
        (Method::GET, "/api/v1/local-mcp"),
        (Method::POST, "/mcp"),
        (Method::POST, "/api/v1/providers"),
        (Method::DELETE, "/api/v1/providers/1"),
        (Method::POST, "/api/v1/cloud/sessions"),
        (Method::POST, "/api/v1/cloud/sessions/s/extend"),
        (Method::POST, "/api/v1/cloud/colab/start"),
        (Method::POST, "/api/v1/cloud/tpu/connect"),
        (Method::POST, "/api/v1/cloud/colab/oauth/start"),
        (Method::DELETE, "/api/v1/cloudflare/relay"),
        (Method::POST, "/api/v1/cloudflare/relay/deploy"),
        (Method::GET, "/api/v1/cloudflare/oauth/callback"),
        (Method::POST, "/api/v1/media/relay"),
        (Method::POST, "/api/v1/trust/secret-store"),
        (Method::POST, "/api/v1/trust/dotenv"),
        (Method::POST, "/api/v1/trust/enrollment-code"),
        (Method::POST, "/api/v1/trust/disable"),
    ] {
        assert!(closed(&method, path), "{method} {path}");
    }
}

#[tokio::test]
async fn the_key_is_host_managed_and_off_the_network_until_switched_on() {
    let (_dir, st) = crate::remote::tests::test_state();
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", socket.local_addr().unwrap());
    let service = build_router(st.clone()).into_make_service_with_connect_info::<std::net::SocketAddr>();
    let server = tokio::spawn(async move { axum::serve(socket, service).await.unwrap() });
    let c = Client::builder().no_proxy().build().unwrap();
    let manage = format!("{origin}/api/v1/agent-key");
    let url = |path: &str| format!("{origin}{path}");
    // A forwarding header is what a tunnel or another computer looks like to the host.
    let away = |request: reqwest::RequestBuilder| request.header("X-Forwarded-For", "192.168.1.10");

    let none: Value = c.get(&manage).send().await.unwrap().json().await.unwrap();
    assert!(none["enabled"] == false && none["key"].is_null());

    let issued: Value = c.post(&manage).send().await.unwrap().json().await.unwrap();
    let key = issued["key"].as_str().unwrap().to_string();
    assert!(key.starts_with(PREFIX) && key.len() == 68 && issued["network"] == false);
    let again: Value = c.get(&manage).send().await.unwrap().json().await.unwrap();
    assert_eq!(again["key"], key.as_str(), "the owner can read the key again");

    let status = |request: reqwest::RequestBuilder| async move { request.send().await.unwrap().status().as_u16() };
    assert_eq!(status(c.get(url("/api/v1/chats")).bearer_auth(&key)).await, 200);
    assert_eq!(status(c.get(url("/api/v1/projects")).bearer_auth(&key)).await, 200);
    let empty_run = c.post(url("/api/v1/agent/runs")).bearer_auth(&key).json(&serde_json::json!({"model":"auto","text":""}));
    assert_eq!(status(empty_run).await, 400, "the run reaches the harness");
    assert_eq!(status(c.get(url("/api/v1/settings")).bearer_auth(&key)).await, 200);
    // Carrying the key narrows a caller even on this computer.
    let secret = c.put(url("/api/v1/secrets/vast_api_key")).bearer_auth(&key).json(&serde_json::json!({"value":"x"}));
    assert_eq!(status(secret).await, 403);
    assert_eq!(status(c.get(&manage).bearer_auth(&key)).await, 403);
    // Spelling a shut address with escapes reaches no route at all.
    let spelled = c.put(url("/api/v1/%73ecrets/vast_api_key")).bearer_auth(&key).json(&serde_json::json!({"value":"x"}));
    assert_eq!(status(spelled).await, 404);
    assert!(st.secrets.get("vast_api_key").is_none());
    assert_eq!(status(c.get(url("/api/v1/chats")).bearer_auth(format!("{PREFIX}{}", "0".repeat(64)))).await, 401);
    assert_eq!(status(c.get(url("/api/v1/chats")).bearer_auth(&key).header("Origin", "https://example.org")).await, 403);

    assert_eq!(status(away(c.get(url("/api/v1/chats")).bearer_auth(&key))).await, 403);
    assert_eq!(status(c.patch(&manage).json(&serde_json::json!({"network":true}))).await, 200);
    assert_eq!(status(away(c.get(url("/api/v1/chats")).bearer_auth(&key))).await, 200);
    assert_eq!(status(away(c.get(url("/api/v1/secrets/status")).bearer_auth(&key))).await, 200);
    assert_eq!(status(away(c.get(url("/api/v1/pairing/clients")).bearer_auth(&key))).await, 403);
    assert_eq!(status(away(c.get(url("/api/v1/chats")))).await, 401);

    // A paired phone uses the host but cannot read, replace or open up the agent key.
    let (phone, hash) = PairingManager::new_access_token();
    let now = chrono::Utc::now().timestamp_millis();
    st.db.insert_paired_client(&PairedClientRecord {
        id: "c1".into(), app_name: "Vetro Mind".into(), device_name: "Phone".into(), public_key_b64: "k".into(),
        scopes: vec![], created_at_ms: now, last_seen_ms: now, revoked: false,
    }).unwrap();
    st.db.set_client_token_hash("c1", &hash).unwrap();
    assert_eq!(status(away(c.get(&manage).bearer_auth(&phone))).await, 403);
    assert_eq!(status(away(c.post(&manage).bearer_auth(&phone))).await, 403);
    let overwrite = away(c.put(url("/api/v1/secrets/agent_api_key")).bearer_auth(&phone))
        .json(&serde_json::json!({"value":"mine"}));
    assert_eq!(status(overwrite).await, 403);

    // Asking the host to fetch its own address does not turn the asker into a program on this computer.
    let myself = Client::builder().no_proxy()
        .user_agent(format!("{}test", crate::updater::SELF_AGENT)).build().unwrap();
    for target in [manage.clone(), url("/api/v1/local-mcp"), url("/api/v1/chats")] {
        assert_eq!(status(myself.get(&target)).await, 403, "{target}");
        let asked = crate::webfetch::fetch_page(&myself, &target, true).await;
        assert!(asked.unwrap_err().to_string().contains("403"), "{target}");
    }

    // A browser on this computer is not a program on it either, whatever it calls itself.
    for header in ["sec-fetch-site", "sec-fetch-dest"] {
        assert_eq!(status(c.get(&manage).header(header, "none")).await, 403, "{header}");
    }
    // Node's fetch sends the mode alone and stays a program; Cloudflare's way back is meant for a browser.
    assert_eq!(status(c.get(url("/api/v1/chats")).header("sec-fetch-mode", "cors")).await, 200);
    let back = url("/api/v1/cloudflare/oauth/callback");
    assert_ne!(status(c.get(back).header("sec-fetch-site", "cross-site")).await, 403);

    let rotated: Value = c.post(&manage).send().await.unwrap().json().await.unwrap();
    let next = rotated["key"].as_str().unwrap().to_string();
    assert!(next != key && rotated["network"] == true);
    assert_eq!(status(c.get(url("/api/v1/chats")).bearer_auth(&key)).await, 401);
    assert_eq!(status(c.get(url("/api/v1/chats")).bearer_auth(&next)).await, 200);

    let revoked: Value = c.delete(&manage).send().await.unwrap().json().await.unwrap();
    assert!(revoked["enabled"] == false && revoked["key"].is_null() && revoked["network"] == false);
    assert_eq!(status(c.get(url("/api/v1/chats")).bearer_auth(&next)).await, 401);
    assert!(st.secrets.get(SECRET).is_none());
    server.abort();
}
