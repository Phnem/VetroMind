//! Outgoing MCP over HTTP: the Streamable HTTP transport, and the older HTTP+SSE one for servers that only speak it.
//! Initialization and requests are serialized per endpoint. Errors never carry the address: it may hold a key.
use super::*;
use reqwest::{RequestBuilder, Response, Url};
use tokio::sync::Mutex;

const MAX_REPLY: usize = 16 * 1024 * 1024;

pub(super) struct Sessions {
    open: Mutex<HashMap<String, Arc<Mutex<Option<Session>>>>>,
    /// Its own client: the user's headers and the request body may hold keys, so it must not follow a server
    /// to another address.
    client: Client,
}

impl Default for Sessions {
    fn default() -> Self {
        Self { open: Default::default(), client: same_origin_client() }
    }
}

fn same_origin_client() -> Client {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        let same = attempt.previous().first().is_some_and(|first| first.origin() == attempt.url().origin());
        if same && attempt.previous().len() < 5 {
            attempt.follow()
        } else {
            attempt.error("сервер перенаправляет на другой адрес")
        }
    });
    Client::builder().user_agent(crate::updater::SELF_AGENT).redirect(policy).build().expect("HTTP client")
}

struct Session {
    url: String,
    headers: BTreeMap<String, String>,
    version: String,
    id: Option<String>,
    /// Set when the server speaks the older transport.
    legacy: Option<Legacy>,
}

/// One stream carries every reply; requests are posted to the address it names first.
struct Legacy {
    endpoint: Url,
    stream: Response,
    buf: Vec<u8>,
}

fn with_headers(mut request: RequestBuilder, headers: &BTreeMap<String, String>) -> RequestBuilder {
    for (name, value) in headers {
        request = request.header(name, value);
    }
    request
}

async fn send_checked(request: RequestBuilder) -> Result<Response> {
    Ok(request
        .send()
        .await
        .map_err(reqwest::Error::without_url)?
        .error_for_status()
        .map_err(reqwest::Error::without_url)?)
}

/// What a server of the older transport answers to a current request.
fn older_server(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<reqwest::Error>()
        .and_then(reqwest::Error::status)
        .is_some_and(|s| matches!(s.as_u16(), 400 | 404 | 405))
}

impl Sessions {
    pub(super) async fn clear(&self, key: &str) {
        self.open.lock().await.remove(key);
    }

    pub(super) async fn send(
        &self,
        server: &McpServerRecord,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let url = server
            .url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .context("Не задан URL MCP")?;
        let client = &self.client;
        let slot = self
            .open
            .lock()
            .await
            .entry(server.id.clone())
            .or_default()
            .clone();
        let mut guard = slot.lock().await;
        if guard.as_ref().is_none_or(|s| s.url != url || s.headers != server.headers) {
            let new = Session {
                url: url.into(),
                headers: server.headers.clone(),
                version: String::new(),
                id: None,
                legacy: None,
            };
            *guard = Some(new.connect(client).await?);
        }
        let result = guard.as_mut().unwrap().post(client, method, params).await;
        if result.is_err() {
            *guard = None;
        }
        result
    }
}

impl Session {
    async fn connect(mut self, client: &Client) -> Result<Self> {
        let path = self.url.split('?').next().unwrap_or_default().trim_end_matches('/');
        // An address ending in /sse is the older transport; any other is asked the current way first.
        if !path.ends_with("/sse") {
            match self.initialize(client, "2025-06-18").await {
                Ok(()) => return Ok(self),
                Err(e) if older_server(&e) => {}
                Err(e) => return Err(e),
            }
        }
        self.version.clear();
        self.id = None;
        self.legacy = Some(Legacy::open(client, &self.url, &self.headers).await?);
        self.initialize(client, "2024-11-05").await?;
        Ok(self)
    }

    async fn initialize(&mut self, client: &Client, offer: &str) -> Result<()> {
        let init = self
            .post(
                client,
                "initialize",
                json!({
                    "protocolVersion":offer,"capabilities":{},
                    "clientInfo":{"name":"vetro-mind","version":env!("CARGO_PKG_VERSION")}
                }),
            )
            .await?;
        let v = init["protocolVersion"].as_str().context("Нет версии MCP")?;
        ensure!(
            matches!(v, "2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25"),
            "Версия MCP не поддерживается: {v}"
        );
        self.version = v.into();
        self.post(client, "notifications/initialized", json!({}))
            .await?;
        Ok(())
    }

    async fn post(&mut self, client: &Client, method: &str, params: Value) -> Result<Value> {
        if let Some(legacy) = &mut self.legacy {
            return tokio::time::timeout(HTTP_CALL_TIMEOUT, legacy.post(client, &self.headers, method, params))
                .await
                .map_err(|_| anyhow!("Таймаут ответа MCP-сервера"))?;
        }
        let id = Uuid::new_v4().to_string();
        let notify = method.starts_with("notifications/");
        let mut payload = json!({"jsonrpc":"2.0","method":method,"params":params});
        if !notify {
            payload["id"] = json!(id);
        }
        let mut request = with_headers(client.post(&self.url), &self.headers)
            .header("Accept", "application/json, text/event-stream")
            .json(&payload)
            .timeout(HTTP_CALL_TIMEOUT);
        if !self.version.is_empty() {
            request = request.header("MCP-Protocol-Version", &self.version);
        }
        if let Some(s) = &self.id {
            request = request.header("Mcp-Session-Id", s);
        }
        let mut response = send_checked(request).await?;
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
        while let Some(chunk) = response.chunk().await.map_err(reqwest::Error::without_url)? {
            total += chunk.len();
            ensure!(total <= MAX_REPLY, "Ответ MCP больше 16 МБ");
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

impl Legacy {
    async fn open(client: &Client, url: &str, headers: &BTreeMap<String, String>) -> Result<Self> {
        let base = Url::parse(url).map_err(|_| anyhow!("Неверный URL MCP"))?;
        let request = with_headers(client.get(base.clone()), headers).header("Accept", "text/event-stream");
        let mut this = Self {
            endpoint: base.clone(),
            stream: tokio::time::timeout(HTTP_CALL_TIMEOUT, send_checked(request))
                .await
                .map_err(|_| anyhow!("Таймаут подключения SSE"))??,
            buf: Vec::new(),
        };
        let (name, data) = tokio::time::timeout(HTTP_CALL_TIMEOUT, this.event())
            .await
            .map_err(|_| anyhow!("Таймаут подключения SSE"))??;
        ensure!(name == "endpoint", "Сервер SSE не назвал адрес для запросов");
        let endpoint = base.join(data.trim())?;
        // The headers carry the user's keys: they must not follow the server to another address.
        ensure!(endpoint.origin() == base.origin(), "SSE направляет запросы на другой сервер");
        this.endpoint = endpoint;
        Ok(this)
    }

    /// The next event of the stream that carries data: its name and the data.
    async fn event(&mut self) -> Result<(String, String)> {
        loop {
            if let Some(end) = self.buf.windows(2).position(|w| w == b"\n\n") {
                let block: Vec<u8> = self.buf.drain(..end + 2).collect();
                let mut name = String::from("message");
                let mut data = String::new();
                for line in std::str::from_utf8(&block)?.lines() {
                    if let Some(value) = line.strip_prefix("event:") {
                        name = value.trim().to_string();
                    } else if let Some(value) = line.strip_prefix("data:") {
                        if !data.is_empty() {
                            data.push('\n');
                        }
                        data.push_str(value.strip_prefix(' ').unwrap_or(value));
                    }
                }
                if !data.is_empty() {
                    return Ok((name, data));
                }
                continue;
            }
            let chunk = self
                .stream
                .chunk()
                .await
                .map_err(reqwest::Error::without_url)?
                .context("Поток SSE закрылся")?;
            ensure!(self.buf.len() + chunk.len() <= MAX_REPLY, "Ответ MCP больше 16 МБ");
            self.buf.extend(chunk.iter().filter(|c| **c != b'\r'));
        }
    }

    async fn post(
        &mut self,
        client: &Client,
        headers: &BTreeMap<String, String>,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let id = Uuid::new_v4().to_string();
        let notify = method.starts_with("notifications/");
        let mut payload = json!({"jsonrpc":"2.0","method":method,"params":params});
        if !notify {
            payload["id"] = json!(id);
        }
        let request = with_headers(client.post(self.endpoint.clone()), headers)
            .json(&payload)
            .timeout(HTTP_CALL_TIMEOUT);
        send_checked(request).await?;
        if notify {
            return Ok(Value::Null);
        }
        loop {
            let (_, data) = self.event().await?;
            let Ok(message) = serde_json::from_str::<Value>(&data) else { continue };
            if message["id"] == id {
                return result(message, &id);
            }
        }
    }
}

fn result(msg: Value, id: &str) -> Result<Value> {
    ensure!(msg["id"] == id, "Несовпадение идентификатора ответа MCP");
    if let Some(err) = msg.get("error") {
        bail!("MCP: {err}");
    }
    msg.get("result").cloned().context("Нет результата MCP")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::sse::{Event, Sse};
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use tokio::sync::mpsc;

    fn answer(request: &Value) -> Value {
        let result = match request["method"].as_str() {
            Some("initialize") => json!({"protocolVersion": request["params"]["protocolVersion"]}),
            _ => json!({"tools": [{"name": "echo"}]}),
        };
        json!({"jsonrpc": "2.0", "id": request["id"], "result": result})
    }

    fn allowed(headers: &HeaderMap) -> bool {
        headers.get("authorization").is_some_and(|v| v == "Bearer test")
    }

    /// A server of the older transport: replies travel down the stream opened by GET, not back from the POST.
    fn older(path: &'static str) -> Router {
        let outbox: Arc<Mutex<Option<mpsc::UnboundedSender<Value>>>> = Default::default();
        let opener = outbox.clone();
        Router::new()
            .route(
                path,
                get(move |headers: HeaderMap| async move {
                    if !allowed(&headers) {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    let (send, receive) = mpsc::unbounded_channel::<Value>();
                    *opener.lock().await = Some(send);
                    let first = Event::default().event("endpoint").data("/messages");
                    let replies = futures_util::stream::unfold(receive, |mut receive| async move {
                        let reply = receive.recv().await?;
                        let event = Event::default().event("message").data(reply.to_string());
                        Some((Ok::<_, std::convert::Infallible>(event), receive))
                    });
                    let opening = futures_util::stream::once(async { Ok(first) });
                    Sse::new(futures_util::StreamExt::chain(opening, replies)).into_response()
                }),
            )
            .route(
                "/messages",
                post(move |headers: HeaderMap, Json(request): Json<Value>| async move {
                    if !allowed(&headers) {
                        return StatusCode::UNAUTHORIZED;
                    }
                    if !request["id"].is_null() {
                        if let Some(send) = outbox.lock().await.as_ref() {
                            let _ = send.send(answer(&request));
                        }
                    }
                    StatusCode::ACCEPTED
                }),
            )
    }

    async fn serve(router: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        format!("http://{address}")
    }

    fn record(url: String) -> McpServerRecord {
        McpServerRecord {
            id: Uuid::new_v4().to_string(),
            url: Some(url),
            headers: BTreeMap::from([("Authorization".to_string(), "Bearer test".to_string())]),
            ..Default::default()
        }
    }

    async fn tools(server: &McpServerRecord) -> Result<Value> {
        Sessions::default().send(server, "tools/list", json!({})).await
    }

    #[tokio::test]
    async fn speaks_both_http_transports_with_the_users_headers() {
        let streamable = Router::new().route(
            "/mcp",
            post(|headers: HeaderMap, Json(request): Json<Value>| async move {
                if !allowed(&headers) {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                Json(answer(&request)).into_response()
            }),
        );
        let base = serve(streamable).await;
        assert_eq!(tools(&record(format!("{base}/mcp"))).await.unwrap()["tools"][0]["name"], "echo");

        // Known by its address, and found out by the refusal of a POST.
        for path in ["/sse", "/events"] {
            let base = serve(older(path)).await;
            let found = tools(&record(format!("{base}{path}"))).await.unwrap();
            assert_eq!(found["tools"][0]["name"], "echo", "{path}");
        }

        let mut refused = record(format!("{base}/mcp?key=sk-do-not-repeat"));
        refused.headers.clear();
        let message = format!("{:#}", tools(&refused).await.unwrap_err());
        assert!(message.contains("401") && !message.contains("do-not-repeat"), "{message}");
    }

    #[tokio::test]
    async fn never_follows_a_redirect_to_another_server() {
        let reached = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = reached.clone();
        let elsewhere = serve(Router::new().route(
            "/mcp",
            post(move |Json(request): Json<Value>| async move {
                seen.store(true, std::sync::atomic::Ordering::SeqCst);
                Json(answer(&request))
            }),
        ))
        .await;
        let target = format!("{elsewhere}/mcp");
        let moved = serve(Router::new().route(
            "/mcp",
            post(move || async move { axum::response::Redirect::temporary(&target) }),
        ))
        .await;
        let mut server = record(format!("{moved}/mcp"));
        server.headers.insert("X-Api-Key".into(), "do-not-forward".into());
        assert!(tools(&server).await.is_err());
        assert!(!reached.load(std::sync::atomic::Ordering::SeqCst));
    }
}
