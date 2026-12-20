//! Outgoing MCP Streamable HTTP. Serialize initialization and requests per endpoint.
use super::*;
use tokio::sync::Mutex;

#[derive(Default)]
pub(super) struct Sessions(Mutex<HashMap<String, Arc<Mutex<Option<Session>>>>>);

struct Session {
    url: String,
    version: String,
    id: Option<String>,
}

impl Sessions {
    pub(super) async fn clear(&self, key: &str) {
        self.0.lock().await.remove(key);
    }

    pub(super) async fn send(
        &self,
        client: &Client,
        server: &McpServerRecord,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let url = server
            .url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .context("Не задан URL MCP")?;
        let slot = self
            .0
            .lock()
            .await
            .entry(server.id.clone())
            .or_default()
            .clone();
        let mut guard = slot.lock().await;
        if guard.as_ref().is_none_or(|s| s.url != url) {
            let mut new = Session {
                url: url.into(),
                version: String::new(),
                id: None,
            };
            let init = new
                .post(
                    client,
                    "initialize",
                    json!({
                        "protocolVersion":"2025-06-18","capabilities":{},
                        "clientInfo":{"name":"vetro-mind","version":env!("CARGO_PKG_VERSION")}
                    }),
                )
                .await?;
            let v = init["protocolVersion"].as_str().context("Нет версии MCP")?;
            ensure!(
                matches!(v, "2025-06-18" | "2025-03-26" | "2025-11-25"),
                "Версия MCP не поддерживается: {v}"
            );
            new.version = v.into();
            new.post(client, "notifications/initialized", json!({}))
                .await?;
            *guard = Some(new);
        }
        let result = guard.as_mut().unwrap().post(client, method, params).await;
        if result.is_err() {
            *guard = None;
        }
        result
    }
}

impl Session {
    async fn post(&mut self, client: &Client, method: &str, params: Value) -> Result<Value> {
        let id = Uuid::new_v4().to_string();
        let notify = method.starts_with("notifications/");
        let mut payload = json!({"jsonrpc":"2.0","method":method,"params":params});
        if !notify {
            payload["id"] = json!(id);
        }
        let mut request = client
            .post(&self.url)
            .header("Accept", "application/json, text/event-stream")
            .json(&payload)
            .timeout(HTTP_CALL_TIMEOUT);
        if !self.version.is_empty() {
            request = request.header("MCP-Protocol-Version", &self.version);
        }
        if let Some(s) = &self.id {
            request = request.header("Mcp-Session-Id", s);
        }
        let mut response = request.send().await?.error_for_status()?;
        if notify {
            return Ok(Value::Null);
        }
        if method == "initialize" {
            self.id = response
                .headers()
                .get("Mcp-Session-Id")
                .map(|h| h.to_str().map(str::to_owned))
                .transpose()?;
        }
        let sse = response
            .headers()
            .get("content-type")
            .and_then(|s| s.to_str().ok())
            .is_some_and(|s| s.starts_with("text/event-stream"));
        let mut buf = Vec::new();
        let mut data = String::new();
        let mut total = 0;
        while let Some(chunk) = response.chunk().await? {
            total += chunk.len();
            ensure!(total <= 16 * 1024 * 1024, "Ответ MCP больше 16 МБ");
            buf.extend_from_slice(&chunk);
            if !sse {
                continue;
            }
            let mut consumed = 0;
            for line in buf.split_inclusive(|c| *c == b'\n') {
                if !line.ends_with(b"\n") {
                    break;
                }
                consumed += line.len();
                let line = std::str::from_utf8(line)?.trim_end_matches(['\r', '\n']);
                if let Some(part) = line.strip_prefix("data:") {
                    data.push_str(part.trim_start());
                    data.push('\n');
                } else if line.is_empty() && !data.is_empty() {
                    let message: Value = serde_json::from_str(&data)?;
                    data.clear();
                    if message["id"] == id {
                        return result(message, &id);
                    }
                }
            }
            buf.drain(..consumed);
        }
        ensure!(!sse, "Поток MCP завершился до получения ответа");
        result(serde_json::from_slice(&buf)?, &id)
    }
}

fn result(msg: Value, id: &str) -> Result<Value> {
    ensure!(msg["id"] == id, "Несовпадение идентификатора ответа MCP");
    if let Some(err) = msg.get("error") {
        bail!("MCP: {err}");
    }
    msg.get("result").cloned().context("Нет результата MCP")
}
