use super::*;
use crate::api::build_router;
use reqwest::Client;

#[tokio::test]
async fn mcp_is_local_separate_revocable_and_never_echoes_keys() {
    let (_dir, st) = crate::remote::tests::test_state();
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", socket.local_addr().unwrap());
    let service =
        build_router(st.clone()).into_make_service_with_connect_info::<std::net::SocketAddr>();
    let server = tokio::spawn(async move { axum::serve(socket, service).await.unwrap() });
    let key_url = format!("{origin}/api/v1/local-mcp");
    let url = format!("{origin}/mcp");
    let c = Client::builder().no_proxy().build().unwrap();
    let post = |key: &str, method: &str, params: Value| {
        c.post(&url)
            .bearer_auth(key)
            .json(&json!({"jsonrpc":"2.0","id":7,"method":method,"params":params}))
    };
    assert_eq!(
        c.post(&key_url)
            .header("Origin", "https://example.org")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        c.post(&key_url)
            .header("X-Forwarded-For", "192.168.1.10")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let issued: Value = c.post(&key_url).send().await.unwrap().json().await.unwrap();
    let key = issued["key"].as_str().unwrap();
    assert_eq!(
        config(&st).unwrap().unwrap().0,
        PairingManager::token_hash(key)
    );
    let status: Value = c.get(&key_url).send().await.unwrap().json().await.unwrap();
    assert!(status["enabled"] == true && status.get("key").is_none());
    assert_eq!(
        post("bad", "initialize", json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        post(key, "ping", json!({}))
            .header("Forwarded", "for=other")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        c.get(format!("{origin}/api/v1/settings"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let init: Value = post(key, "initialize", json!({"protocolVersion":"2025-06-18"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    let list: Value = post(key, "tools/list", json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["name"] == "generate"));
    let bad: Value = post(
        key,
        "tools/call",
        json!({"name":"generate","arguments":{"path":"somewhere"}}),
    )
    .send()
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(bad["error"]["code"], -32602);
    let second: Value = c.post(&key_url).send().await.unwrap().json().await.unwrap();
    let new = second["key"].as_str().unwrap();
    assert_ne!(key, new);
    assert_eq!(
        post(key, "ping", json!({})).send().await.unwrap().status(),
        401
    );
    assert_eq!(
        post(new, "ping", json!({})).send().await.unwrap().status(),
        200
    );
    c.delete(&key_url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(
        post(new, "ping", json!({})).send().await.unwrap().status(),
        401
    );
    assert!(config(&st).unwrap().is_none());
    server.abort();
}

#[tokio::test]
async fn model_settings_are_validated_and_scoped() {
    let (_dir, st) = crate::remote::tests::test_state();
    let secret = issue(State(st.clone())).await;
    assert_eq!(secret.status(), 200);
    let digest = config(&st).unwrap().unwrap().0;
    let model: crate::db::ModelRecord = serde_json::from_value(json!({
        "id":"test","display_name":"SDXL","format":"safetensors","verified":true,
        "task":"text-to-image","size_bytes":100,"sha256":"demo","local_path":"private-file",
        "source":"local_import","engine_hint":"auto","created_at_ms":1
    }))
    .unwrap();
    st.db.register_blob_and_model(&model).unwrap();
    for invalid in [
        json!({"width":123}),
        json!({"steps":9999}),
        json!({"model_path":"secret"}),
        json!({"cfg":-1}),
    ] {
        assert!(tools::call(
            &st,
            &digest,
            "configure_model",
            &json!({"model_id":"test","settings":invalid})
        )
        .await
        .is_err());
    }
    tools::call(
        &st,
        &digest,
        "configure_model",
        &json!({"model_id":"test","settings":{"steps":6,"seed":1}}),
    )
    .await
    .unwrap();
    let listed = tools::call(&st, &digest, "list_models", &json!({}))
        .await
        .unwrap();
    assert!(!listed.to_string().contains("private-file"));
    let models: Value =
        serde_json::from_str(listed["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(models[0]["settings"]["steps"], 6);
    assert_eq!(models[0]["settings"]["width"], 1024);
    assert!(tools::call(
        &st,
        &digest,
        "generate",
        &json!({"model_id":"test","task":"text-to-image","prompt":"--help"})
    )
    .await
    .is_err());
}
