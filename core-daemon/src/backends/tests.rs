use super::*;
use axum::{body::Body, routing::post, Json, Router};
use futures_util::{stream, StreamExt};
use std::time::Duration;

async fn mock_completion(Json(req): Json<ChatCompletionRequest>) -> Body {
    if req.stream {
        let first = stream::once(async {
            Ok::<_, std::io::Error>("data: {\"choices\":[{\"delta\":{\"content\":\"first\"}}]}\n\n")
        });
        Body::from_stream(first.chain(stream::pending()))
    } else {
        Body::from(r#"{"choices":[{"message":{"content":"second"}}]}"#)
    }
}

#[tokio::test]
async fn stream_holds_model_until_cancelled_then_pipeline_runs() {
    tokio::time::timeout(Duration::from_secs(5), async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new().route("/v1/chat/completions", post(mock_completion));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let manager = BackendManager::new(
            Client::builder().no_proxy().build().unwrap(),
            Default::default(),
        );
        manager.active.lock().await.insert(
            "m".into(),
            ActiveProcess {
                magnitude: None,
                remote: None,
                info: RunningModelInfo {
                    model_id: "m".into(),
                    model_name: "Test".into(),
                    backend: "test".into(),
                    port: addr.port(),
                    endpoint_url: format!("http://{addr}"),
                    status: "ready".into(),
                    gpu_layers: 0,
                    context_length: 128,
                    started_at_ms: 0,
                    last_used_ms: 0,
                },
                child: None,
                last_used: Arc::default(),
            },
        );
        let req: ChatCompletionRequest = serde_json::from_str(
            r#"{"model":"m","stream":true,"messages":[{"role":"user","content":"private"}]}"#,
        )
        .unwrap();
        let (response, ticket) = manager.forward_chat_request("m", &req).await.unwrap();
        let mut stream =
            crate::api::scheduled_body(response, ticket, true, None).into_data_stream();
        let chunk = stream.next().await.unwrap().unwrap();
        assert!(std::str::from_utf8(&chunk).unwrap().contains("first"));

        let mut pipeline = Box::pin(manager.complete_once("m", &req));
        assert!(futures_util::poll!(&mut pipeline).is_pending());
        let snapshot = manager.scheduler.snapshot();
        assert_eq!(snapshot.jobs.len(), 2);
        assert_eq!(snapshot.jobs[0].response_bytes, chunk.len() as u64);
        assert!(!serde_json::to_string(&snapshot)
            .unwrap()
            .contains("private"));
        assert_eq!(manager.unload_idle_models(1).await, 0);
        assert!(manager.unload_others("next").await.is_empty(), "a working model must stay");
        assert!(manager.stop_model("m").await.is_err());
        assert!(manager.scheduler.cancel(&snapshot.jobs[0].id));
        let end = stream.next().await.unwrap().unwrap();
        assert!(std::str::from_utf8(&end).unwrap().contains("cancelled"));
        assert!(stream.next().await.is_none());
        assert_eq!(pipeline.await.unwrap(), "second");
        assert!(manager.scheduler.snapshot().jobs.is_empty());
        assert_eq!(manager.unload_idle_models(1).await, 0);

        let (response, ticket) = manager.forward_chat_request("m", &req).await.unwrap();
        drop(crate::api::scheduled_body(response, ticket, true, None));
        assert!(!manager.scheduler.busy("m"));
        assert!(manager.holds_memory().await && manager.unload_others("m").await.is_empty());
        assert_eq!(manager.unload_others("next").await, ["m"]);
        assert!(!manager.holds_memory().await);
        server.abort();
    })
    .await
    .unwrap();
}
