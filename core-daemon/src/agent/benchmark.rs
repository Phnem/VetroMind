//! Opt-in end-to-end A/B. Synthetic data and an in-memory host, independent of personal chats.
use super::*;

const EXPECTED: [&str; 8] = [
    "LIME41", "MOON52", "FROST13", "JADE86", "SUN24", "SKY39", "LAKE62", "PINE78",
];

fn register(
    st: &AppState,
    provider: &str,
    model: &str,
    key: &str,
) -> Result<(uuid::Uuid, ChatSession)> {
    let source = uuid::Uuid::new_v4();
    let catalog = json!([{"id":model,"name":model,"context":8192}]);
    st.db.with_conn(|c| {
        c.execute(
            "INSERT INTO api_sources(id,provider,active,models,selected) VALUES (?1,?2,1,?3,?4)",
            rusqlite::params![
                source.to_string(),
                provider,
                catalog.to_string(),
                json!([model]).to_string()
            ],
        )?;
        Ok(())
    })?;
    st.secrets.save_provider_key(source, key)?;
    let chat = ChatSession {
        project_id: None,
        id: "benchmark".into(),
        title: "Context A/B".into(),
        model_id: None,
        created_at_ms: 1,
        updated_at_ms: 1,
        pinned: false,
    };
    st.db.upsert_chat(&chat)?;
    Ok((source, chat))
}

#[tokio::test]
#[ignore = "requires a running local llama-server or a configured test provider"]
async fn compare_forget() -> Result<()> {
    let provider = std::env::var("VETRO_BENCH_PROVIDER")?;
    let model = std::env::var("VETRO_BENCH_MODEL")?;
    let key = if provider.starts_with("http://127.0.0.1:") {
        "local".to_owned()
    } else {
        std::env::var("VETRO_BENCH_KEY")?
    };
    for enabled in [false, true] {
        let (_dir, st) = crate::remote::tests::test_state();
        let (source, chat) = register(&st, &provider, &model, &key)?;
        let space = tools::Workspace::open(&st.paths.data_dir, &chat.id);
        std::fs::create_dir_all(&space.root)?;
        let files = [
            "start", "leaf", "rock", "ocean", "sky", "tree", "sun", "path",
        ];
        let chained = std::env::var_os("VETRO_BENCH_CHAIN").is_some();
        for (i, answer) in EXPECTED.iter().enumerate() {
            let mut lines = String::new();
            let next = files
                .get(i + 1)
                .map_or("END".into(), |s| format!("{s}.txt"));
            let n = if chained { 36 } else { 54 };
            for j in 0..n {
                if j == 11 + i * (if chained { 2 } else { 4 }) {
                    lines.push_str(&format!("STATUS=ACTIVE release={answer}"));
                    if chained {
                        lines.push_str(&format!(" next={next}"));
                    }
                    lines.push('\n');
                }
                lines.push_str(&format!(
                    "status=archived component={i:02} build={j:02} superseded record\n"
                ));
            }
            let path = if chained {
                format!("{}.txt", files[i])
            } else {
                format!("log{}.txt", i + 1)
            };
            std::fs::write(space.root.join(path), lines)?;
        }
        let prompt = if chained {
            "Проведи аудит цепочки релизов. Начни со start.txt. В каждом журнале найди строку STATUS=ACTIVE, сохрани значение release и перейди к файлу из поля next. Читай файлы целиком через read_file по одному, до next=END. После проверки каждого файла важны только release и следующий путь. В финале верни восемь кодов release через пробел в порядке обхода. Ничего не меняй, команды не нужны."
        } else {
            "Проведи аудит восьми журналов log1.txt – log8.txt. Прочитай каждый полностью через read_file по одному файлу за ход по порядку. В каждом найди единственный STATUS=ACTIVE. Верни только восемь значений release для этих строк в порядке файлов через пробел. Не изменяй файлы, не используй команды, не задавай вопросов. Длинные архивные записи после проверки больше не нужны."
        };
        st.db.add_message(&ChatMessageRecord {
            id: "request".into(),
            chat_id: chat.id.clone(),
            role: "user".into(),
            content: prompt.into(),
            model_id: None,
            created_at_ms: 2,
        })?;
        let req: StartRun =
            serde_json::from_value(json!({"model":format!("api:{source}:{model}"),"agent":true,
            "forget":enabled,"temperature":0.0,"max_tokens":1024}))?;
        let run = Run::new(RunState::default());
        let mut worker = Worker::new(st, run.clone(), req, chat);
        let start = Instant::now();
        let result = tokio::time::timeout(Duration::from_secs(300), worker.drive()).await;
        let seconds = start.elapsed().as_secs_f32();
        let answer = match result {
            Ok(Ok(a)) => a,
            Ok(Err(e)) => format!("ERROR {e}"),
            Err(_) => "TIMEOUT".into(),
        };
        let live = run.live.lock().unwrap();
        let steps = &live.state.steps;
        let successful = |kind: &str| {
            steps
                .iter()
                .filter(|s| s.kind == kind && s.status == "ok")
                .count()
        };
        let words = answer
            .split(|c: char| !c.is_ascii_alphanumeric())
            .collect::<Vec<_>>();
        let found = EXPECTED.iter().filter(|code| words.contains(code)).count();
        for step in steps
            .iter()
            .filter(|s| matches!(s.kind.as_str(), "read" | "compact" | "forget"))
        {
            println!(
                "{} {} {} {}",
                step.kind, step.status, step.title, step.detail
            );
        }
        println!("AB model={model} forget={enabled} seconds={seconds:.2} compact={} reads={} forget_ok={} found={found}/8 ordered_exact={} generated={} answer={:?}",
            worker.compactions,successful("read"),successful("forget"), answer.trim()==EXPECTED.join(" "),worker.generated,context::clip(&answer,350));
    }
    Ok(())
}

/// A 1.4 MB export attached to a chat on a 32k model, plus earlier turns that already overflow it: every
/// request has to fit, and the agent has to be able to find a line in the middle of the file.
#[tokio::test]
async fn a_large_attachment_never_overflows_the_model() -> Result<()> {
    use axum::{http::StatusCode, routing::post, Json, Router};
    const CONTEXT: usize = 32_768;
    let bodies = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let capture = bodies.clone();
    let handler = move |Json(body): Json<Value>| {
        let capture = capture.clone();
        async move {
            let mut requests = capture.lock().unwrap();
            let size = (body["messages"].to_string().len() + body["tools"].to_string().len()) / 4;
            let agent = body["tools"].is_array();
            let searched = body["messages"].as_array().unwrap().iter().any(|m| m["role"] == "tool");
            requests.push(body);
            if size > CONTEXT {
                return (StatusCode::BAD_REQUEST, json!({"error":{"message":"request exceeds the context window"}}).to_string());
            }
            let (delta, finish) = if agent && !searched {
                (json!({"tool_calls":[{"index":0,"id":"find","type":"function",
                    "function":{"name":"search_files","arguments":json!({"query":"def parse_chats"}).to_string()}}]}), "tool_calls")
            } else {
                (json!({"content":"done"}), "stop")
            };
            (StatusCode::OK, format!("data: {}\n\ndata: [DONE]\n\n", json!({"choices":[{"index":0,"delta":delta,"finish_reason":finish}]})))
        }
    };
    let app = Router::new().route("/v1/chat/completions", post(handler));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    crate::media::init(std::env::temp_dir().join("vetro-test-media"));
    let record = "{\"role\":\"user\",\"content\":\"обычная реплика из экспорта\"},";
    let export = format!("[{}{{\"content\":\"def parse_chats(path): return 42\"}},{}]", record.repeat(9_000), record.repeat(9_000));
    let id = uuid::Uuid::new_v4().to_string();
    let attached = format!("ключ {}\n{export}", concat!("sk-", "1234567890abcdefghijklmnop"));
    let chunks = futures_util::stream::iter([Ok::<_, std::io::Error>(attached.into_bytes())]);
    crate::media::store_stream(&id, "export.json", Some("application/json"), "test", chunks).await?;

    for agent in [true, false] {
        let (_dir, st) = crate::remote::tests::test_state();
        let (source, chat) = register(&st, &url, "fixture", "local")?;
        st.db.with_conn(|c| {
            let catalog = json!([{"id":"fixture","name":"fixture","context":CONTEXT}]);
            c.execute("UPDATE api_sources SET models=?1", [catalog.to_string()])?;
            Ok(())
        })?;
        let marker = format!("⟦media:{id}|export.json|{}⟧", export.len());
        let turns = [
            ("user", format!("{marker}\nнайди скрипт")),
            ("assistant", "Вижу только имя.".into()),
            ("user", export.clone()),
            ("assistant", String::new()),
            ("user", "найди этот файл сам".into()),
        ];
        for (at, (role, content)) in turns.into_iter().enumerate() {
            st.db.add_message(&ChatMessageRecord {
                id: format!("m{at}"), chat_id: chat.id.clone(), role: role.into(), content,
                model_id: None, created_at_ms: at as i64 + 2,
            })?;
        }
        let req = serde_json::from_value(json!({"model":format!("api:{source}:fixture"),"agent":agent,"forget":false}))?;
        let mut worker = Worker::new(st.clone(), Run::new(RunState::default()), req, chat.clone());
        let answer = tokio::time::timeout(Duration::from_secs(60), worker.drive()).await??;
        assert_eq!(answer, "done", "agent={agent}");
        let requests = std::mem::take(&mut *bodies.lock().unwrap());
        let messages = requests.last().unwrap()["messages"].to_string();
        assert!(messages.contains("найди этот файл сам"), "agent={agent}");
        assert!(!messages.contains("1234567890abcdef"), "a key inside an attachment never reaches the model, agent={agent}");
        if agent {
            assert_eq!(requests.len(), 2);
            assert!(messages.contains("приложен файл uploads/export.json"));
            assert!(messages.contains("def parse_chats(path): return 42"), "the agent must reach the middle of the file");
        } else {
            assert_eq!(requests.len(), 1);
            assert!(messages.contains("обычная реплика из экспорта"), "without tools the ends of the file travel along");
        }
    }
    std::fs::remove_file(crate::media::data_path(&id)?)?;
    server.abort();
    Ok(())
}

#[tokio::test]
async fn tool_roundtrip_preserves_transcript_and_allows_rereading() -> Result<()> {
    use axum::{routing::post, Json, Router};
    let bodies = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let capture = bodies.clone();
    let handler = move |Json(body): Json<Value>| {
        let capture = capture.clone();
        async move {
            let mut requests = capture.lock().unwrap();
            let index = requests.len();
            requests.push(body);
            let (delta, finish) = if index >= 7 {
                (json!({"content":"done"}), "stop")
            } else {
                let (name, args) = match index {
                    3 => ("forget", json!({"results":[1,2],"note":"port 8080"})),
                    5 | 6 => ("forget", json!({"results":[999],"note":"stale ID"})),
                    _ => ("read_file", json!({"path":"config.rs"})),
                };
                (
                    json!({"tool_calls":[{"index":0,"id":format!("call{index}"),"type":"function",
                    "function":{"name":name,"arguments":args.to_string()}}]}),
                    "tool_calls",
                )
            };
            let chunk = json!({"choices":[{"index":0,"delta":delta,"finish_reason":finish}]});
            format!("data: {chunk}\n\ndata: [DONE]\n\n")
        }
    };
    let app = Router::new().route("/v1/chat/completions", post(handler));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    for mode in [Some(true), Some(false), None] {
        let enabled = mode == Some(true);
        let (_dir, st) = crate::remote::tests::test_state();
        let (source, chat) = register(&st, &url, "fixture", "local")?;
        let space = tools::Workspace::open(&st.paths.data_dir, &chat.id);
        std::fs::create_dir_all(&space.root)?;
        std::fs::write(space.root.join("config.rs"), "ORIGINAL_PORT = 8080")?;
        st.db.add_message(&ChatMessageRecord {
            id: "user".into(),
            chat_id: chat.id.clone(),
            role: "user".into(),
            content: "inspect config".into(),
            model_id: None,
            created_at_ms: 2,
        })?;
        let route = format!("api:{source}:fixture");
        if mode.is_none() {
            let mut settings = st.db.load_settings()?;
            settings.agent_forget_excluded_models.push(route.clone());
            st.db.save_settings(&settings)?;
        }
        let req = serde_json::from_value(json!({"model":route,"agent":true,"forget":mode}))?;
        let run = Run::new(RunState::default());
        let mut worker = Worker::new(st.clone(), run.clone(), req, chat.clone());
        let answer = tokio::time::timeout(Duration::from_secs(15), worker.drive()).await??;
        assert_eq!(answer, "done");
        let requests = std::mem::take(&mut *bodies.lock().unwrap());
        assert_eq!(requests.len(), 8);
        assert!(!requests[7]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["function"]["name"] == "forget"));
        assert!(!requests[7]["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains(memory::GUIDE));

        assert_eq!(
            requests[0]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["function"]["name"] == "forget"),
            enabled
        );
        let tool = |r: usize, id: &str| {
            requests[r]["messages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|msg| msg["tool_call_id"] == id)
                .unwrap()["content"]
                .as_str()
                .unwrap()
        };
        assert!(tool(3, "call0").contains("ORIGINAL_PORT"));
        assert!(tool(3, "call2").contains("дважды"));
        // #1 is three turns old and stays in the cached prefix until the next flush.
        assert!(tool(4, "call0").contains("ORIGINAL_PORT"));
        assert_eq!(tool(4, "call1").contains("ORIGINAL_PORT"), !enabled);
        assert_eq!(tool(4, "call1").contains("port 8080"), enabled);
        assert_eq!(tool(5, "call4").contains("ORIGINAL_PORT"), enabled);
        assert_eq!(requests[5]["messages"][1]["content"], "inspect config");
        assert_eq!(st.db.list_messages(&chat.id)?[0].content, "inspect config");
        assert_eq!(
            run.live
                .lock()
                .unwrap()
                .state
                .steps
                .iter()
                .filter(|s| s.kind == "read" && s.status == "ok")
                .count(),
            if enabled { 3 } else { 2 }
        );
    }
    server.abort();
    Ok(())
}

#[test]
fn skill_tools_follow_agent_and_web_permissions() -> Result<()> {
    let (_tmp, st) = crate::remote::tests::test_state();
    for web in [false, true] {
        let mut settings = st.db.load_settings()?;
        settings.module_web_search_enabled = web;
        st.db.save_settings(&settings)?;
        for external in [false, true] {
            for agent in [false, true] {
                let defs = tools::definitions(&st, agent, external);
                let has = |name: &str| defs.iter().any(|t| t["function"]["name"] == name);
                assert_eq!(has("load_skill"), agent);
                assert_eq!(has("find_skills"), agent && (web || external));
                assert_eq!(has("install_skill"), agent && (web || external));
            }
        }
    }
    Ok(())
}

#[tokio::test]
#[ignore = "Live skills.sh and GitHub download to temporary workspace"]
async fn live_catalog_approval_roundtrip() -> Result<()> {
    let (_tmp, st) = crate::remote::tests::test_state();
    let (_, chat) = register(&st, "http://localhost", "fixture", "local")?;
    let req = serde_json::from_value(json!({"model":"api:fixture:test","agent":true}))?;
    let run = Run::new(RunState::default());
    let worker = Worker::new(st, run.clone(), req, chat);
    let args = json!({"id":"anthropics/skills/frontend-design"});
    assert!(catalog::execute(&worker,"install_skill",&args).await.text.contains("find_skills"));
    let hits = catalog::execute(&worker, "find_skills", &json!({"query":"frontend-design"})).await;
    assert!(hits.text.contains(args["id"].as_str().unwrap()), "{}",hits.text);
    let path = worker.space.root.join(".agents/skills/frontend-design/SKILL.md");
    for decision in ["reject","approve"] {
        let respond = async {
            loop {
                if let Some((_,tx)) = run.waiting.lock().unwrap().take() {
                    assert!(!path.exists());
                    let _ = tx.send(json!({"decision":decision}));
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let result = tokio::select! {
            result = catalog::execute(&worker,"install_skill",&args) => result,
            _ = tokio::time::sleep(Duration::from_secs(50)) => panic!("catalog timeout"),
            _ = async { respond.await; std::future::pending::<()>().await } => unreachable!(),
        };
        assert_eq!(path.is_file(), decision=="approve", "{}", result.text);
    }
    assert!(crate::skills::load_skill("frontend-design",Some(&worker.space.root),None).is_some());
    Ok(())
}

#[tokio::test]
async fn project_tools_read_and_write_the_registered_folder() -> Result<()> {
    let (_tmp, st) = crate::remote::tests::test_state();
    let (_,mut chat) = register(&st, "http://localhost", "fixture", "local")?;
    let folder = tempfile::tempdir()?;
    std::fs::write(folder.path().join("readme.md"),"From the host project")?;
    let path=folder.path().canonicalize()?;
    st.db.with_conn(|conn| {
        conn.execute("INSERT INTO projects VALUES ('project1','demo',?1)",[path.to_str().unwrap()])?;
        Ok(())
    })?;
    chat.id="projectchat".into();
    chat.project_id=Some("project1".into());
    st.db.upsert_chat(&chat)?;
    let req = serde_json::from_value(json!({"model":"test","agent":true}))?;
    let worker = Worker::new(st, Run::new(RunState::default()), req, chat);
    let read = tools::execute(&worker,1,"read_file",r#"{"path":"readme.md"}"#).await;
    assert!(read.text.contains("From the host project"));
    let write = tools::execute(&worker,2,"write_file",r#"{"path":"result.txt","content":"ok"}"#).await;
    assert_eq!(write.status,"ok");
    assert_eq!(std::fs::read_to_string(path.join("result.txt"))?,"ok");
    Ok(())
}

/// Two chats of one project: the folder they share.
fn project_pair(st: &Arc<AppState>) -> Result<(tempfile::TempDir, std::path::PathBuf, Worker, Worker)> {
    let (_, template) = register(st, "http://localhost", "fixture", "local")?;
    let folder = tempfile::tempdir()?;
    let path = folder.path().canonicalize()?;
    st.db.with_conn(|conn| {
        conn.execute("INSERT INTO projects VALUES ('shared','demo',?1)", [path.to_str().unwrap()])?;
        Ok(())
    })?;
    let mut workers = Vec::new();
    for id in ["chat-a", "chat-b"] {
        let mut chat = template.clone();
        chat.id = id.into();
        chat.project_id = Some("shared".into());
        st.db.upsert_chat(&chat)?;
        let req = serde_json::from_value(json!({"model":"test","agent":true}))?;
        workers.push(Worker::new(st.clone(), Run::new(RunState::default()), req, chat));
    }
    let second = workers.pop().unwrap();
    let first = workers.pop().unwrap();
    Ok((folder, path, first, second))
}

#[tokio::test]
async fn a_change_waits_while_another_chat_holds_the_project_folder() -> Result<()> {
    let (_tmp, st) = crate::remote::tests::test_state();
    let (_folder, path, a, b) = project_pair(&st)?;
    // A command of the other chat is running in the same folder.
    let other = folder::hold(&b.space.root).await;
    let write = tools::execute(&a, 1, "write_file", r#"{"path":"result.txt","content":"ok"}"#);
    tokio::pin!(write);
    assert!(tokio::time::timeout(Duration::from_millis(150), &mut write).await.is_err(), "must wait for the folder");
    assert!(!path.join("result.txt").exists());
    drop(other);
    let out = tokio::time::timeout(Duration::from_secs(5), write).await?;
    assert_eq!(out.status, "ok", "{}", out.text);
    assert_eq!(std::fs::read_to_string(path.join("result.txt"))?, "ok");
    Ok(())
}

#[tokio::test]
async fn an_edit_never_overwrites_a_change_made_while_its_card_waited() -> Result<()> {
    let (_tmp, st) = crate::remote::tests::test_state();
    let (_folder, path, a, _b) = project_pair(&st)?;
    std::fs::write(path.join("notes.txt"), "one two three")?;
    let edit = tools::execute(&a, 1, "edit_file", r#"{"path":"notes.txt","old_text":"two","new_text":"2"}"#);
    let respond = async {
        loop {
            if let Some((_, tx)) = a.run.waiting.lock().unwrap().take() {
                // Another chat saves the file before this one is approved.
                std::fs::write(path.join("notes.txt"), "one two three, changed by another chat").unwrap();
                let _ = tx.send(json!({"decision":"approve"}));
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let (out, ()) = tokio::time::timeout(Duration::from_secs(10), async { tokio::join!(edit, respond) }).await?;
    assert_eq!(out.status, "fail", "{}", out.text);
    assert!(out.text.contains("изменился"), "{}", out.text);
    assert_eq!(std::fs::read_to_string(path.join("notes.txt"))?, "one two three, changed by another chat");
    Ok(())
}
