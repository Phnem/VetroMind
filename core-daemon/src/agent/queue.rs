//! A pending request owns its frozen settings and attachment markers. Consuming a
//! request and appending the user turn share one transaction. On restart no paid
//! work is replayed automatically: unclaimed rows wait for explicit resume.
use super::*;
use crate::db::Database;
use anyhow::{ensure, Context};
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};

pub(crate) fn pending(db: &Database, chat: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM chat_requests WHERE chat_id=?1 AND payload IS NOT NULL)",
            [chat],
            |r| r.get(0),
        )?)
    })
}

fn fingerprint(req: &StartRun) -> Result<Vec<u8>> {
    Ok(Sha256::digest(serde_json::to_vec(req)?).to_vec())
}

pub(super) fn receipt(st: &AppState, req: &StartRun) -> Result<Option<Response>> {
    let Some(key) = req.request_id.as_deref() else {
        return Ok(None);
    };
    ensure!(
        uuid::Uuid::parse_str(key).is_ok(),
        "Некорректный идентификатор запроса"
    );
    let previous = st.db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT chat_id,fingerprint,run_id,message_id FROM chat_requests WHERE id=?1",
            [key],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()?)
    })?;
    let Some((chat, hash, run_id, message_id)) = previous else {
        return Ok(None);
    };
    ensure!(
        hash == fingerprint(req)?,
        "Этот идентификатор уже использован"
    );
    if req.after_run.is_some() {
        return Ok(Some(StatusCode::NO_CONTENT.into_response()));
    }
    let chat = st
        .db
        .list_chats()?
        .into_iter()
        .find(|c| c.id == chat)
        .context("Чат удалён")?;
    let message = st
        .db
        .list_messages(&chat.id)?
        .into_iter()
        .find(|m| Some(&m.id) == message_id.as_ref());
    Ok(Some(
        Json(json!({"chat":chat,"run_id":run_id,"message":message})).into_response(),
    ))
}

// Read-only acknowledgement recovery. An older host will return 404 instead of
// accepting a second billable generation after a lost POST response.
pub(super) async fn lookup(State(st): State<Arc<AppState>>, Json(req): Json<StartRun>) -> Response {
    let _gate = st.agent.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    match receipt(&st, &req) {
        Ok(Some(response)) => response,
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => fail(StatusCode::CONFLICT, e.to_string()),
    }
}

pub(super) fn claim(
    db: &Database,
    chat: &str,
    req: &StartRun,
    run: &str,
    msg: Option<&ChatMessageRecord>,
    queued: bool,
) -> Result<()> {
    db.with_conn_mut(|conn| {
        let tx = conn.transaction()?;
        if let Some(m) = msg {
            Database::append_turn(&tx, m)?;
        }
        let message = msg.map(|m| m.id.as_str());
        if queued {
            let changed = tx.execute(
                "UPDATE chat_requests SET payload=NULL,run_id=?3,message_id=?4
                 WHERE chat_id=?1 AND id=?2 AND payload IS NOT NULL",
                params![chat, req.request_id, run, message],
            )?;
            ensure!(changed == 1, "Запрос уже обработан");
        } else if let Some(id) = &req.request_id {
            tx.execute(
                "INSERT INTO chat_requests(id,chat_id,fingerprint,run_id,message_id)
                 VALUES(?1,?2,?3,?4,?5)",
                params![id, chat, fingerprint(req)?, run, message],
            )?;
        }
        tx.commit()?;
        Ok(())
    })
}

fn next(db: &Database, chat: &str) -> Result<Option<StartRun>> {
    let item = db.with_conn(|c| {
        let row = c.query_row(
            "SELECT payload FROM chat_requests WHERE chat_id=?1 AND payload IS NOT NULL ORDER BY rowid LIMIT 1",
            [chat], |r| r.get::<_, String>(0),
        );
        Ok(row.optional()?)
    })?;
    Ok(item.map(|s| serde_json::from_str(&s)).transpose()?)
}

fn dispatch(st: &Arc<AppState>, chat: &str) -> Response {
    match next(&st.db, chat) {
        Ok(Some(req)) => begin_locked(st.clone(), req, true),
        Ok(None) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) fn advance(st: &Arc<AppState>, chat: &str) {
    if !dispatch(st, chat).status().is_success() {
        tracing::warn!("Could not dispatch next chat request; left paused");
    }
}

pub(super) async fn list(
    State(st): State<Arc<AppState>>,
    UrlPath(chat): UrlPath<String>,
) -> Response {
    let _gate = st.agent.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let items = st.db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT id, json_extract(payload,'$.text'), json_extract(payload,'$.model')
             FROM chat_requests WHERE chat_id=?1 AND payload IS NOT NULL ORDER BY rowid",
        )?;
        let rows = stmt.query_map([&chat], |r| {
            let text: String = r.get(1)?;
            // A quote can be much longer than the preview limit. Cut after a
            // complete marker, never halfway through an encoded attachment.
            let folded = super::context::fold_docs(&text);
            let mut preview = folded.trim_start();
            while preview.starts_with("⟦quote:") || preview.starts_with("⟦media:") {
                let Some((_, tail)) = preview.split_once('⟧') else {
                    break;
                };
                preview = tail.trim_start();
            }
            let preview: String = preview.chars().take(200).collect();
            Ok(json!({"id":r.get::<_,String>(0)?,"text":preview,"model":r.get::<_,String>(2)?}))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    });
    match items {
        Ok(items) => {
            Json(json!({"paused":!items.is_empty()&&!st.agent.active_in(&chat),"items":items}))
                .into_response()
        }
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

fn push(st: &Arc<AppState>, chat: &str, req: StartRun) -> Result<Response> {
    ensure!(
        req.chat_id.as_deref() == Some(chat)
            && !req.retry
            && req.revision_target.is_none()
            && !req.text.trim().is_empty(),
        "Нужен новый запрос для этого чата"
    );
    let id = req.request_id.as_deref().context("Не указан ID запроса")?;
    if let Some(response) = receipt(st, &req)? {
        return Ok(response);
    }
    let run = st
        .agent
        .get(req.after_run.as_deref().context("Не указан запуск")?)
        .context("Обновите чат")?;
    let (completed, message) = {
        let live = run.live.lock().unwrap();
        ensure!(live.state.chat_id == chat, "Запуск из другого чата");
        (
            live.state.status == "done",
            live.state.message.as_ref().map(|m| m.id.clone()),
        )
    };
    let session = st
        .db
        .list_chats()?
        .into_iter()
        .find(|c| c.id == chat)
        .context("Чат удалён")?;
    ensure!(session.project_id == req.project_id, "Чат другого проекта");
    let finished = !run.active();
    if finished {
        // A send can arrive just after the last token. Never attach it to another branch.
        let last = st.db.list_messages(chat)?.pop();
        ensure!(
            !st.agent.active_in(chat) && message.is_some() && message == last.map(|m| m.id),
            "Диалог изменился. Проверьте ветку"
        );
    }
    st.db.with_conn(|c| {
        let (count, bytes): (i64, i64) = c.query_row(
            "SELECT count(*),coalesce(sum(length(cast(payload AS blob))),0) FROM chat_requests
            WHERE chat_id=?1 AND payload IS NOT NULL",
            [chat],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let payload = serde_json::to_string(&req)?;
        ensure!(
            count < 32 && bytes + payload.len() as i64 <= 16 * 1024 * 1024,
            "Очередь заполнена"
        );
        c.execute(
            "INSERT INTO chat_requests(id,chat_id,fingerprint,payload) VALUES(?1,?2,?3,?4)",
            params![id, chat, fingerprint(&req)?, payload],
        )?;
        Ok(())
    })?;
    if finished && completed {
        advance(st, chat);
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub(super) async fn enqueue(
    State(st): State<Arc<AppState>>,
    UrlPath(chat): UrlPath<String>,
    Json(mut req): Json<StartRun>,
) -> Response {
    super::scrub(&mut req);
    let _gate = st.agent.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    push(&st, &chat, req).unwrap_or_else(|e| fail(StatusCode::CONFLICT, e.to_string()))
}

pub(super) async fn resume(
    State(st): State<Arc<AppState>>,
    UrlPath(chat): UrlPath<String>,
) -> Response {
    let _gate = st.agent.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if st.agent.active_in(&chat) {
        return fail(StatusCode::CONFLICT, "Чат занят");
    }
    dispatch(&st, &chat)
}

pub(super) async fn remove(
    State(st): State<Arc<AppState>>,
    UrlPath((chat, id)): UrlPath<(String, String)>,
) -> Response {
    let _gate = st.agent.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    match st.db.with_conn(|c|Ok(c.execute("UPDATE chat_requests SET payload=NULL WHERE chat_id=?1 AND id=?2 AND payload IS NOT NULL",params![chat,id])?)){
        Ok(1)=>StatusCode::NO_CONTENT.into_response(),
        Ok(_)=>fail(StatusCode::CONFLICT,"Запрос уже не в очереди"),
        Err(e)=>fail(StatusCode::INTERNAL_SERVER_ERROR,e.to_string()),
    }
}

/// Dispatches a scheduled deferred task once through the chat's FIFO queue (or immediately if idle).
pub(crate) fn enqueue_deferred(
    st: &Arc<AppState>,
    chat_id: &str,
    project_id: Option<String>,
    model_id: &str,
    task: &str,
    agent: bool,
    limits: super::RunLimits,
    request_id: &str,
) -> Result<()> {
    let mut req = StartRun {
        request_id: Some(request_id.to_owned()),
        after_run: None,
        project_id,
        chat_id: Some(chat_id.to_owned()),
        text: task.to_owned(),
        model: model_id.to_owned(),
        agent,
        forget: None,
        retry: false,
        revision_target: None,
        expected_last: None,
        temperature: None,
        top_p: None,
        max_tokens: None,
        reasoning_effort: None,
        limits: Some(limits),
    };
    super::scrub(&mut req);
    let _gate = st.agent.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if receipt(st, &req)?.is_some() {
        return Ok(());
    }
    if !st.agent.active_in(chat_id) && !pending(&st.db, chat_id)? {
        let resp = begin_locked(st.clone(), req, false);
        ensure!(
            resp.status().is_success(),
            "Не удалось запустить отложенную задачу ({})",
            resp.status()
        );
        return Ok(());
    }
    st.db.with_conn(|c| {
        let (count, bytes): (i64, i64) = c.query_row(
            "SELECT count(*),coalesce(sum(length(cast(payload AS blob))),0) FROM chat_requests
            WHERE chat_id=?1 AND payload IS NOT NULL",
            [chat_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let payload = serde_json::to_string(&req)?;
        ensure!(
            count < 32 && bytes + payload.len() as i64 <= 16 * 1024 * 1024,
            "Очередь заполнена"
        );
        c.execute(
            "INSERT INTO chat_requests(id,chat_id,fingerprint,payload) VALUES(?1,?2,?3,?4)",
            params![request_id, chat_id, fingerprint(&req)?, payload],
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    async fn body(resp: Response) -> Value {
        assert!(resp.status().is_success(), "{}", resp.status());
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    // The model is a real loopback HTTP stream. Hold the first response until all
    // requests have arrived, so the test doesn't depend on the speed of CI.
    async fn scenario(cancel: bool) {
        let (_tmp, st) = crate::remote::tests::test_state();
        let gate = Arc::new(tokio::sync::Notify::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let wait = gate.clone();
        let service=axum::Router::new().route("/v1/chat/completions",axum::routing::post(move ||{
            let wait=wait.clone();
            let n=count.fetch_add(1,Ordering::SeqCst);
            async move {
                if n==0 { wait.notified().await; }
                ([("content-type","text/event-stream")],"data: {\"choices\":[{\"delta\":{\"content\":\"hello\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n")
            }
        }));
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", socket.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(socket, service).await.unwrap() });
        let session = crate::db::CloudSessionRecord {
            id: "test".into(),
            provider: "mock".into(),
            external_instance_id: None,
            model_id: "test".into(),
            gpu_name: "test".into(),
            hourly_rate_usd: 0.,
            time_limit_minutes: 60,
            idle_timeout_minutes: 0,
            status: "running".into(),
            endpoint_url: None,
            started_at_ms: 0,
            last_activity_ms: 0,
            expires_at_ms: i64::MAX,
        };
        st.backends
            .attach_cloud(
                "mock".into(),
                &session,
                reqwest::Client::builder().no_proxy().build().unwrap(),
                url,
            )
            .await;
        let req = json!({"text":"one","model":"mock","request_id":uuid::Uuid::new_v4()});
        let start = || {
            start_run(
                State(st.clone()),
                Json(serde_json::from_value(req.clone()).unwrap()),
            )
        };
        let first = body(start().await).await;
        let run = first["run_id"].as_str().unwrap();
        let chat = first["chat"]["id"].as_str().unwrap();
        assert_eq!(body(start().await).await["run_id"], run);
        let receipt = lookup(
            State(st.clone()),
            Json(serde_json::from_value(req.clone()).unwrap()),
        )
        .await;
        assert_eq!(body(receipt).await["run_id"], run);
        let mut ids = Vec::new();
        for text in ["two", "discard", "three"] {
            let id = uuid::Uuid::new_v4().to_string();
            let mut item =
                json!({"text":text,"model":"mock","request_id":id,"after_run":run,"chat_id":chat});
            let send = |v: Value| {
                enqueue(
                    State(st.clone()),
                    UrlPath(chat.into()),
                    Json(serde_json::from_value(v).unwrap()),
                )
            };
            for _ in 0..2 {
                assert_eq!(send(item.clone()).await.status(), StatusCode::NO_CONTENT);
            }
            item["text"] = json!("changed");
            assert_eq!(send(item).await.status(), StatusCode::CONFLICT);
            ids.push(id);
        }
        assert!(
            remove(State(st.clone()), UrlPath((chat.into(), ids[1].clone())))
                .await
                .status()
                .is_success()
        );
        assert_eq!(next(&st.db, chat).unwrap().unwrap().text, "two");
        assert_eq!(
            resume(State(st.clone()), UrlPath(chat.into()))
                .await
                .status(),
            StatusCode::CONFLICT
        );
        let until_idle = || async {
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                loop {
                    {
                        let _lock = st.agent.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        if !st.agent.active_in(chat) {
                            return;
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap()
        };
        if cancel {
            while calls.load(Ordering::SeqCst) == 0 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            cancel_run(State(st.clone()), UrlPath(run.into())).await;
            until_idle().await;
            let queue = body(list(State(st.clone()), UrlPath(chat.into())).await).await;
            assert_eq!(queue["paused"], true);
            assert_eq!(queue["items"].as_array().unwrap().len(), 2);
            assert!(resume(State(st.clone()), UrlPath(chat.into()))
                .await
                .status()
                .is_success());
        }
        gate.notify_one();
        until_idle().await;
        let rows = st.db.list_messages(chat).unwrap();
        assert_eq!(
            rows.iter()
                .filter(|m| m.role == "user")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>(),
            ["one", "two", "three"],
            "{rows:?}"
        );
        assert!(!pending(&st.db, chat).unwrap());
        let progress = body(run_progress(State(st.clone()), UrlPath(run.into())).await).await;
        assert_eq!(
            progress["status"],
            if cancel { "cancelled" } else { "done" }
        );
        assert_eq!(progress["chat"], chat);
        assert!(progress.get("message").is_none());
        assert!(progress.get("text").is_none());
        if !cancel {
            assert_eq!(progress["saved"], true);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        server.abort();
    }

    #[tokio::test]
    async fn fifo_and_duplicate_delivery() {
        scenario(false).await;
    }

    #[tokio::test]
    async fn cancellation_requires_manual_resume() {
        tokio::time::timeout(std::time::Duration::from_secs(10), scenario(true))
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn queued_text_cannot_approve_a_card_or_change_the_branch() {
    let (_dir, st) = crate::remote::tests::test_state();
    st.db
        .upsert_chat(&crate::db::ChatSession {
            id: "chat".into(),
            title: "Test".into(),
            model_id: None,
            project_id: None,
            pinned: false,
            created_at_ms: 1,
            updated_at_ms: 1,
        })
        .unwrap();
    let run = Run::new(RunState {
        id: "current".into(),
        chat_id: "chat".into(),
        ..Default::default()
    });
    st.agent.insert("current", run.clone());
    let asking = {
        let run = run.clone();
        tokio::spawn(async move { run.ask(json!({"type":"approval"})).await })
    };
    while run.live.lock().unwrap().state.pending.is_none() {
        tokio::task::yield_now().await;
    }
    let request = json!({"request_id":uuid::Uuid::new_v4(),"chat_id":"chat","after_run":"current",
        "text":"approve","model":"model","temperature":0.25});
    assert!(enqueue(
        State(st.clone()),
        UrlPath("chat".into()),
        Json(serde_json::from_value(request).unwrap())
    )
    .await
    .status()
    .is_success());
    assert!(run.waiting.lock().unwrap().is_some());
    assert!(!asking.is_finished());
    asking.abort();
    st.agent.runs.lock().unwrap().clear();
    let queue = list(State(st.clone()), UrlPath("chat".into())).await;
    assert_eq!(
        serde_json::from_slice::<Value>(
            &axum::body::to_bytes(queue.into_body(), 65536)
                .await
                .unwrap()
        )
        .unwrap()["paused"],
        true
    );
    let request = json!({"chat_id":"chat","text":"out of order","model":"model"});
    assert_eq!(
        start_run(
            State(st.clone()),
            Json(serde_json::from_value(request).unwrap())
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        next(&st.db, "chat").unwrap().unwrap().temperature,
        Some(0.25)
    );
    st.db.delete_chat("chat").unwrap();
    assert!(!pending(&st.db, "chat").unwrap());
}
