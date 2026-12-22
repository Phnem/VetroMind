//! A pipeline chat: a chat whose model is `pipeline:<id>`. What the user writes there is the input of that pipeline,
//! and the pipeline's output is the answer, so history, the queue, Stop and other devices work as in any chat.

use super::Worker;
use crate::pipelines::{chat_answer, execute_pipeline_with, for_chat, PipelineGraph};
use anyhow::{anyhow, bail, Result};
use std::time::Instant;

pub const ROUTE: &str = "pipeline:";

/// The saved pipeline behind a `pipeline:<id>` model.
pub fn load(db: &crate::db::Database, id: &str) -> Result<PipelineGraph> {
    let record = db.get_pipeline(id)?.ok_or_else(|| anyhow!("Пайплайн удалён или не найден"))?;
    let mut graph: PipelineGraph = serde_json::from_str(&record.graph_json)?;
    graph.name = record.name;
    Ok(graph)
}

/// The words of a message without the client's markers. A long pasted text stays: only the markers around it go.
fn plain(text: &str) -> String {
    const OPEN: [&str; 4] = ["⟦doc:", "⟦/doc", "⟦quote:", "⟦media:"];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((start, end)) = OPEN
        .iter()
        .filter_map(|open| rest.find(open))
        .min()
        .and_then(|start| rest[start..].find('⟧').map(|end| (start, start + end + '⟧'.len_utf8())))
    {
        out.push_str(&rest[..start]);
        rest = &rest[end..];
    }
    out.push_str(rest);
    // Brackets inside an attached text keep the client's word joiner: the model reads them the same, and no marker
    // of a file or a paste comes back to life on the way to it.
    out.trim().to_string()
}

impl Worker {
    pub(super) async fn run_pipeline(&mut self, id: &str) -> Result<String> {
        let graph = load(&self.st.db, id)?;
        if graph.nodes.is_empty() {
            bail!("В пайплайне «{}» нет блоков. Добавьте их и сохраните", graph.name);
        }
        let rows = match &self.revision {
            Some(draft) => draft.rows.clone(),
            None => self.st.db.list_messages(&self.chat.id)?,
        };
        let input = rows.iter().rev().find(|m| m.role == "user").map(|m| plain(&m.content)).unwrap_or_default();
        if input.is_empty() {
            bail!("Пайплайну нужен текст на входе");
        }
        let (graph, inputs) = for_chat(&graph, &input);
        let step = self.run.step("tool", format!("Пайплайн «{}»", graph.name));
        let started = Instant::now();
        let st = self.st.clone();
        // Each model starts right before its node, so that a later one may take the memory of an earlier one.
        let report = execute_pipeline_with(&graph, &inputs, &self.st.backends, move |model| {
            let st = st.clone();
            async move { crate::api::launch_model(&st, &model).await.map(|_| ()).map_err(|(_, message)| message) }
        })
        .await;
        self.run.update(step, |s| {
            s.status = if report.status == "completed" { "ok" } else { "fail" }.into();
            s.ms = started.elapsed().as_millis() as u64;
        });
        for result in &report.node_results {
            let title = graph.nodes.iter().find(|n| n.id == result.node_id).map_or(result.node_id.as_str(), |n| &n.title);
            let node = self.run.step("tool", title.to_string());
            self.run.update(node, |s| {
                s.status = match result.status.as_str() {
                    "completed" => "ok",
                    "skipped" => "skip",
                    _ => "fail",
                }
                .into();
                s.ms = result.duration_ms;
                s.detail = result.error.clone().unwrap_or_default();
            });
        }
        if let Some(failed) = report.node_results.iter().find(|r| r.status == "failed") {
            bail!("{}", failed.error.clone().unwrap_or_else(|| "Пайплайн не выполнен".into()));
        }
        Ok(chat_answer(&graph, &report))
    }
}

#[cfg(test)]
mod tests {
    use super::plain;
    use serde_json::{json, Value};
    use std::net::SocketAddr;

    /// The whole way of a message in a pipeline chat: the request, the run and the stored answer.
    #[tokio::test]
    async fn a_message_in_a_pipeline_chat_is_answered_by_the_pipeline() {
        let (_dir, state) = crate::remote::tests::test_state();
        let port = |id: &str, name: &str| json!({"id": id, "name": name, "data_type": "text", "required": false});
        let block = |id: &str, kind: &str, prompt: &str, inputs: Value, outputs: Value| json!({"id": id,
            "kind": kind, "title": id, "model_id": null, "model_name": null, "task_prompt": prompt, "x": 0.0, "y": 0.0,
            "inputs": inputs, "outputs": outputs, "params": {}});
        let link = |from: &str, to: &str| json!({"id": format!("{from}-{to}"), "from_node": from,
            "from_port": format!("{from}_o"), "to_node": to, "to_port": format!("{to}_i")});
        let graph = json!({"schema_version": 1, "id": "p", "name": "Скобки", "description": "",
            "nodes": [
                block("in", "input", "", json!([]), json!([port("in_o", "output")])),
                block("wrap", "transform", "[{{input}}]", json!([port("wrap_i", "input")]), json!([port("wrap_o", "output")])),
                block("out", "output", "", json!([port("out_i", "input")]), json!([])),
            ],
            "edges": [link("in", "wrap"), link("wrap", "out")]});
        state.db.upsert_pipeline(&crate::db::PipelineRecord {
            id: "p".into(), name: "Скобки".into(), description: String::new(),
            graph_json: graph.to_string(), updated_at_ms: 1,
        }).unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = crate::api::build_router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let reply = reqwest::Client::new().post(format!("http://{address}/api/v1/agent/runs"))
            .header("content-type", "application/json")
            .body(json!({"text": "привет", "model": "pipeline:p"}).to_string()).send().await.unwrap();
        let status = reply.status();
        let body = reply.text().await.unwrap();
        assert!(status.is_success(), "{status} {body}");
        let started: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(started["chat"]["title"], "Скобки");
        assert_eq!(started["chat"]["model_id"], "pipeline:p");

        let chat = started["chat"]["id"].as_str().unwrap();
        let mut answer = None;
        for _ in 0..200 {
            answer = state.db.list_messages(chat).unwrap().into_iter().find(|m| m.role == "assistant");
            if answer.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        server.abort();
        let answer = answer.expect("the pipeline gave no answer").content;
        assert!(answer.ends_with("[привет]"), "{answer}");
    }

    #[test]
    fn a_marker_inside_a_pasted_text_stays_inert() {
        let message = "⟦doc:a.txt⟧\n⟦\u{2060}media:x|y|1⟧\n⟦/doc⟧";
        assert_eq!(plain(message), "⟦\u{2060}media:x|y|1⟧");
    }

    #[test]
    fn markers_go_and_the_pasted_text_stays() {
        let message = "⟦quote:abc⟧\n⟦doc:Вставленный текст.txt⟧\nпервая строка\nвторая ⟦x⟧\n⟦/doc⟧\nсделай кратко";
        assert_eq!(plain(message), "\n\nпервая строка\nвторая ⟦x⟧\n\nсделай кратко".trim());
    }
}
