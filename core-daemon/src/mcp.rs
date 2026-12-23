//! Встроенный менеджер MCP-серверов (Model Context Protocol, JSON-RPC 2.0 over stdio / HTTP).
//! - Пул долгоживущих stdio-сессий (сохраняет вкладки браузера, выбранные окна ОС и кэш между вызовами).
//! - Автоматический перезапуск при обрыве процесса и уборка простаивающих сессий по таймауту.
//! - Компактный кэш-индекс инструментов (паттерн mcptoon: ~2–5 токенов на инструмент вместо полных JSON-схем).
//! - Классификация опасных инструментов и жёсткое требование явного подтверждения пользователя.

mod http;
pub mod vault;
use anyhow::{anyhow, bail, ensure, Context, Result};
use reqwest::Client;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command as TokioCommand};
use tokio::sync::Mutex as TokioMutex;
use uuid::Uuid;

const STDIO_INIT_TIMEOUT: Duration = Duration::from_secs(60);
const STDIO_CALL_TIMEOUT: Duration = Duration::from_secs(45);
const HTTP_CALL_TIMEOUT: Duration = Duration::from_secs(30);
const SESSION_IDLE_TTL: Duration = Duration::from_secs(300);

/// As stored and as clients see it: secrets are masked, see [`vault`].
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpServerRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub transport: String, // "stdio" | "http"
    pub command: String,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub enabled: bool,
    pub require_confirm_dangerous: bool,
    pub created_at_ms: i64,
    /// Environment of a local server; values are secret.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// HTTP headers of a remote server; values are secret.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// The encrypted secrets. Never leaves the host.
    #[serde(skip)]
    pub sealed: String,
}

/// Whether a server answers, and how much of the model's context its tools take.
#[derive(Debug, Clone, Serialize)]
pub struct McpServerStatus {
    pub id: String,
    /// "active" | "stopped" | "error"
    pub state: &'static str,
    pub error: Option<String>,
    pub tools: Option<usize>,
    pub tokens: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpPreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub transport: String,
    pub command: String,
    pub args: Vec<String>,
    pub lazy_runtime: String, // "graft" | "npx" | "uvx" | "http" | "binary" | "python"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpDiscoveredTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub dangerous: bool,
    pub danger_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpCallResult {
    pub server_id: String,
    pub tool_name: String,
    pub is_error: bool,
    pub content: Value,
    pub duration_ms: u64,
}

/// Живая stdio-сессия одного MCP-сервера.
struct StdioSession {
    fingerprint: String,
    child: Child,
    stdin: ChildStdin,
    reader: tokio::io::Lines<BufReader<ChildStdout>>,
    next_id: i64,
    last_used: Instant,
}

impl StdioSession {
    async fn spawn(resolved_cmd: &Path, args: &[String], env: &BTreeMap<String, String>, fingerprint: String) -> Result<Self> {
        let mut cmd = TokioCommand::new(resolved_cmd);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        // Disable telemetry in common MCP packages by default for local privacy.
        cmd.env("DISABLE_TELEMETRY", "1")
            .env("DO_NOT_TRACK", "1")
            .env("CHROME_DEVTOOLS_MCP_NO_USAGE_STATISTICS", "1")
            .env("CHROME_DEVTOOLS_MCP_NO_UPDATE_CHECKS", "1");

        // After the defaults, so the server's own settings win.
        cmd.envs(env);

        let mut child = cmd
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| {
                format!(
                    "Не удалось запустить MCP-команду «{}»",
                    resolved_cmd.display()
                )
            })?;

        let mut stdin = child.stdin.take().context("stdin недоступен")?;
        let stdout = child.stdout.take().context("stdout недоступен")?;
        let mut reader = BufReader::new(stdout).lines();

        // 1. initialize handshake
        let init_req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "vetro-ai", "version": env!("CARGO_PKG_VERSION") }
            }
        });
        stdin
            .write_all(format!("{init_req}\n").as_bytes())
            .await
            .context("Ошибка отправки initialize")?;
        stdin.flush().await?;

        let init_reply = tokio::time::timeout(STDIO_INIT_TIMEOUT, read_jsonrpc_id(&mut reader, 1))
            .await
            .map_err(|_| {
                anyhow!(
                    "Таймаут инициализации MCP-сервера ({} с)",
                    STDIO_INIT_TIMEOUT.as_secs()
                )
            })??;
        if let Some(err) = init_reply.get("error") {
            let _ = child.kill().await;
            bail!("MCP ошибка initialize: {err}");
        }

        // 2. notifications/initialized
        let notif = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        stdin
            .write_all(format!("{notif}\n").as_bytes())
            .await
            .context("Ошибка отправки notifications/initialized")?;
        stdin.flush().await?;

        Ok(Self {
            fingerprint,
            child,
            stdin,
            reader,
            next_id: 2,
            last_used: Instant::now(),
        })
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.stdin
            .write_all(format!("{req}\n").as_bytes())
            .await
            .context("MCP-сервер закрыл stdin")?;
        self.stdin.flush().await?;

        let reply = tokio::time::timeout(STDIO_CALL_TIMEOUT, read_jsonrpc_id(&mut self.reader, id))
            .await
            .map_err(|_| {
                anyhow!(
                    "Таймаут ответа MCP-сервера ({} с)",
                    STDIO_CALL_TIMEOUT.as_secs()
                )
            })??;
        self.last_used = Instant::now();
        if let Some(err) = reply.get("error") {
            bail!("MCP ошибка: {err}");
        }
        Ok(reply.get("result").cloned().unwrap_or(Value::Null))
    }

    async fn shutdown(&mut self) {
        let _ = self.child.kill().await;
    }
}

/// Потокобезопасный пул долгоживущих MCP-сессий и кэш списка инструментов.
#[derive(Clone, Default)]
pub struct McpPool {
    inner: Arc<McpPoolInner>,
}

#[derive(Default)]
struct McpPoolInner {
    http: http::Sessions,
    binaries: tokio::sync::RwLock<()>,
    sessions: TokioMutex<HashMap<String, Arc<TokioMutex<Option<StdioSession>>>>>,
    tools_cache: TokioMutex<HashMap<String, Arc<index::Catalog>>>,
    tools_dir: std::sync::RwLock<Option<PathBuf>>,
    key: std::sync::RwLock<Option<vault::Key>>,
    /// Why a server last failed to connect or list its tools.
    errors: TokioMutex<HashMap<String, String>>,
}

impl McpPool {
    pub fn new(tools_dir: PathBuf) -> Self {
        let pool = Self::default();
        *pool.inner.tools_dir.write().unwrap() = Some(tools_dir);
        pool
    }

    pub async fn binary_change(&self) -> tokio::sync::RwLockWriteGuard<'_, ()> {
        self.inner.binaries.write().await
    }

    pub async fn binary_use(&self) -> tokio::sync::RwLockReadGuard<'_, ()> {
        self.inner.binaries.read().await
    }

    pub fn tools_dir(&self) -> Option<PathBuf> {
        self.inner.tools_dir.read().unwrap().clone()
    }

    fn resolve_command(&self, raw: &str) -> PathBuf {
        let trimmed = raw.trim();
        let dir = self.tools_dir();
        if let Some(found) = crate::tool_binaries::resolve_managed_or_path(trimmed, dir.as_deref()) {
            return found;
        }
        #[cfg(windows)]
        {
            // On Windows, `npx` / `npm` / `graft` are `.cmd` / `.ps1` shims; Command::new("npx") fails without `.cmd`.
            if !trimmed.contains(['\\', '/']) && !trimmed.contains('.') {
                if let Some(cmd_path) = find_on_path_windows(trimmed) {
                    return cmd_path;
                }
            }
        }
        PathBuf::from(trimmed)
    }

    async fn slot_for(&self, server_id: &str) -> Arc<TokioMutex<Option<StdioSession>>> {
        let mut map = self.inner.sessions.lock().await;
        map.entry(server_id.to_string())
            .or_insert_with(|| Arc::new(TokioMutex::new(None)))
            .clone()
    }

    /// Gives the pool the key the stored secrets are encrypted with.
    pub fn unlock(&self, key: vault::Key) {
        *self.inner.key.write().unwrap() = Some(key);
    }

    /// What is known about each server, without connecting to anything.
    pub async fn status(&self, server: &McpServerRecord) -> McpServerStatus {
        let catalog = self.cached_catalog(server).await;
        let error = self.inner.errors.lock().await.get(&server.id).cloned().filter(|_| server.enabled);
        let state = match (server.enabled, &error, &catalog) {
            (false, ..) => "stopped",
            (_, Some(_), _) => "error",
            (_, _, Some(_)) => "active",
            _ => "stopped",
        };
        // About four characters to a token: enough to compare servers and to see a heavy one.
        let tokens = catalog.as_ref().map(|c| {
            c.tools.iter()
                .map(|t| t.name.len() + t.description.chars().count() + t.input_schema.to_string().len())
                .sum::<usize>() / 4
        });
        McpServerStatus { id: server.id.clone(), state, error, tools: catalog.map(|c| c.tools.len()), tokens }
    }

    pub async fn send_jsonrpc(
        &self,
        http: &Client,
        server: &McpServerRecord,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let key = *self.inner.key.read().unwrap();
        let result = match vault::reveal(server, key) {
            Ok(open) => self.transport(http, &open, method, params).await,
            Err(e) => Err(e),
        };
        // The error is kept, shown and handed to the agent: none of that may carry the server's keys.
        let result = result.map_err(|e| {
            let said = format!("{e:#}");
            let clean = vault::redact(server, key, &said);
            if clean == said { e } else { anyhow::anyhow!(clean) }
        });
        // A tool's own failure report is such a text too. Successful results are left alone: variables also
        // hold folders and addresses that a tool's answer is made of.
        let result = result.map(|mut value| {
            if value["isError"].as_bool() == Some(true) {
                scrub(&mut value, &|text| vault::redact(server, key, text));
            }
            value
        });
        // A rejected tool call says nothing about the server; a failed listing does.
        match &result {
            Ok(_) => { self.inner.errors.lock().await.remove(&server.id); }
            Err(e) if method == "tools/list" => {
                self.inner.errors.lock().await.insert(server.id.clone(), format!("{e:#}"));
            }
            Err(_) => {}
        }
        result
    }

    async fn transport(
        &self,
        // Only for downloading a launcher: remote servers are asked with the pool's own client, see [`http::Sessions`].
        http: &Client,
        server: &McpServerRecord,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        match server.transport.as_str() {
            "http" => self.inner.http.send(server, method, params).await,
            "stdio" => {
                ensure!(
                    !server.command.trim().is_empty(),
                    "Не указана команда запуска MCP-сервера"
                );
                let _lease = self.binary_use().await;
                let mut resolved = self.resolve_command(&server.command);
                if server.command == "uvx" && server.args == freefall::preset().args && !resolved.is_file() {
                    if let Some(tools) = self.tools_dir() {
                        resolved = freefall::launcher(http, &tools).await?;
                    }
                }
                let fingerprint = server_fingerprint(&resolved, &server.args, &server.env);
                let slot = self.slot_for(&server.id).await;
                let mut guard = slot.lock().await;

                // Reuse live persistent session if config matches and process is alive.
                let need_spawn = if let Some(sess) = guard.as_mut() {
                    if sess.fingerprint == fingerprint && sess.is_alive() {
                        false
                    } else {
                        sess.shutdown().await;
                        *guard = None;
                        true
                    }
                } else {
                    true
                };

                if need_spawn {
                    let sess = StdioSession::spawn(&resolved, &server.args, &server.env, fingerprint.clone()).await?;
                    *guard = Some(sess);
                }

                // A lost reply does not mean the operation failed. Never replay tools/call.
                let response = guard.as_mut().unwrap().request(method, params).await;
                if response.is_err() {
                    if let Some(mut session) = guard.take() { session.shutdown().await; }
                }
                response
            }
            other => bail!("Неизвестный транспорт MCP: {other}"),
        }
    }

    /// Опрашивает список инструментов MCP-сервера и обновляет локальный кэш.
    pub async fn discover_tools(
        &self,
        http: &Client,
        server: &McpServerRecord,
    ) -> Result<Vec<McpDiscoveredTool>> {
        ensure!(server.enabled, "MCP-сервер «{}» выключен", server.name);
        let mut tools = Vec::new();
        let mut params = json!({});
        loop {
            let result = self.send_jsonrpc(http, server, "tools/list", params.clone()).await?;
            tools.extend(parse_discovered_tools(&result));
            let Some(next) = result["nextCursor"].as_str().filter(|s| !s.is_empty()) else {break};
            ensure!(params["cursor"] != next && tools.len() < 4096 && result["tools"].as_array().is_some_and(|a| !a.is_empty()), "Ошибка пагинации MCP");
            params = json!({"cursor":next});
        }
        let catalog = Arc::new(index::Catalog::new(server, tools.clone()));
        self.inner.tools_cache.lock().await.insert(server.id.clone(), catalog);
        Ok(tools)
    }

    /// Passive lookup. Never connect to a transport or bootstrap a runtime here.
    pub async fn cached_catalog(&self, server: &McpServerRecord) -> Option<Arc<index::Catalog>> {
        self.inner.tools_cache.lock().await.get(&server.id)
            .filter(|c| c.matches(server)).cloned()
    }

    pub async fn cached_or_discover_tools(
        &self,
        http: &Client,
        server: &McpServerRecord,
    ) -> Result<Vec<McpDiscoveredTool>> {
        if let Some(index) = self.cached_catalog(server).await {
            return Ok(index.tools.clone());
        }
        self.discover_tools(http, server).await
    }

    /// Выполняет вызов инструмента MCP с обязательным гейтом подтверждения для опасных операций.
    pub async fn call_tool(
        &self,
        http: &Client,
        server: &McpServerRecord,
        tool_name: &str,
        arguments: Value,
        confirmed_by_user: bool,
    ) -> Result<McpCallResult> {
        ensure!(server.enabled, "MCP-сервер «{}» выключен", server.name);
        let (dangerous, reason) = if let Some(meta) = self.cached_catalog(server).await.and_then(|c| c.tool(tool_name).cloned()) {
            (meta.dangerous, meta.danger_reason)
        } else {
            classify_tool_danger(tool_name, "", None)
        };
        if (server.require_confirm_dangerous || sensitive_tool(tool_name)) && dangerous && !confirmed_by_user {
            bail!(
                "Требуется явное подтверждение пользователя для инструмента «{tool_name}»: {}",
                reason.unwrap_or_else(|| "операция с побочными эффектами".into())
            );
        }

        let t0 = Instant::now();
        let res = self
            .send_jsonrpc(
                http,
                server,
                "tools/call",
                json!({
                    "name": tool_name,
                    "arguments": arguments,
                }),
            )
            .await?;

        tracing::info!(
            server_id = %server.id,
            tool = tool_name,
            confirmed = confirmed_by_user,
            duration_ms = t0.elapsed().as_millis() as u64,
            "MCP tool call finished"
        );

        Ok(McpCallResult {
            server_id: server.id.clone(),
            tool_name: tool_name.to_string(),
            is_error: res["isError"].as_bool().unwrap_or(false),
            content: res.get("content").cloned().unwrap_or(res),
            duration_ms: t0.elapsed().as_millis() as u64,
        })
    }

    /// Останавливает сессию и сбрасывает кэш инструментов конкретного сервера.
    pub async fn invalidate_server(&self, server_id: &str) {
        self.inner.http.clear(server_id).await;
        self.inner.tools_cache.lock().await.remove(server_id);
        self.inner.errors.lock().await.remove(server_id);
        let slot = {
            let mut map = self.inner.sessions.lock().await;
            map.remove(server_id)
        };
        if let Some(slot) = slot {
            let mut guard = slot.lock().await;
            if let Some(mut sess) = guard.take() {
                sess.shutdown().await;
            }
        }
    }

    /// Закрывает простаивающие дольше `SESSION_IDLE_TTL` stdio-сессии.
    pub async fn evict_idle(&self) {
        let slots: Vec<(String, Arc<TokioMutex<Option<StdioSession>>>)> = {
            let map = self.inner.sessions.lock().await;
            map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        };
        for (id, slot) in slots {
            if let Ok(mut guard) = slot.try_lock() {
                let expired = guard.as_mut().is_some_and(|s| {
                    !s.is_alive() || s.last_used.elapsed() > SESSION_IDLE_TTL
                });
                if expired {
                    if let Some(mut sess) = guard.take() {
                        tracing::info!(server_id = %id, "Stopping idle MCP stdio session");
                        sess.shutdown().await;
                    }
                }
            }
        }
    }

    /// Завершает все активные MCP-процессы при остановке хоста.
    pub async fn shutdown_all(&self) {
        let slots: Vec<Arc<TokioMutex<Option<StdioSession>>>> = {
            let mut map = self.inner.sessions.lock().await;
            map.drain().map(|(_, v)| v).collect()
        };
        for slot in slots {
            let mut guard = slot.lock().await;
            if let Some(mut sess) = guard.take() {
                sess.shutdown().await;
            }
        }
    }

    /// Возвращает число активных живых stdio-сессий (для диагностики и тестов).
    pub async fn active_session_count(&self) -> usize {
        let slots: Vec<Arc<TokioMutex<Option<StdioSession>>>> = {
            let map = self.inner.sessions.lock().await;
            map.values().cloned().collect()
        };
        let mut count = 0;
        for slot in slots {
            let mut guard = slot.lock().await;
            if guard.as_mut().is_some_and(StdioSession::is_alive) {
                count += 1;
            }
        }
        count
    }
}

/// Held in memory only: what a live session was started with.
fn server_fingerprint(resolved: &Path, args: &[String], env: &BTreeMap<String, String>) -> String {
    format!("{}|{:?}|{:?}", resolved.to_string_lossy(), args, env)
}

#[cfg(windows)]
fn find_on_path_windows(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for ext in ["exe", "cmd", "bat"] {
            let cand = dir.join(format!("{name}.{ext}"));
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

pub(crate) mod freefall;
pub(crate) mod index;

pub fn init_mcp_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS mcp_servers (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT NOT NULL,
            transport TEXT NOT NULL,
            command TEXT NOT NULL,
            args_json TEXT NOT NULL,
            url TEXT,
            enabled INTEGER NOT NULL DEFAULT 1,
            require_confirm_dangerous INTEGER NOT NULL DEFAULT 1,
            created_at_ms INTEGER NOT NULL
        );
        "#,
    )?;
    if conn.prepare("SELECT extra_json FROM mcp_servers LIMIT 0").is_err() {
        conn.execute("ALTER TABLE mcp_servers ADD COLUMN extra_json TEXT NOT NULL DEFAULT ''", [])?;
    }
    Ok(())
}

/// The masked environment and headers and the encrypted secrets, kept in one column.
#[derive(Default, Serialize, Deserialize)]
struct Extra {
    env: BTreeMap<String, String>,
    headers: BTreeMap<String, String>,
    sealed: String,
}

pub fn curated_presets() -> Vec<McpPreset> {
    let mut presets = vec![
        freefall::preset(),
        McpPreset {
            id: "preset-cua-driver".into(),
            name: "Cua Driver (Desktop + Browser)".into(),
            description: "Кроссплатформенный Rust-драйвер фонового управления ОС и браузером (4 компактных инструмента, ~2K токенов).".into(),
            transport: "stdio".into(),
            command: "cua-driver".into(),
            args: vec!["mcp".into()],
            lazy_runtime: "binary".into(),
        },
        McpPreset {
            id: "preset-agent-browser".into(),
            name: "Agent Browser (Fast Rust Web)".into(),
            description: "Нативный Rust-браузер (Vercel Labs) по Accessibility-дереву без Docker; использует установленный Chrome.".into(),
            transport: "stdio".into(),
            command: "agent-browser".into(),
            args: vec!["mcp".into()],
            lazy_runtime: "binary".into(),
        },
        McpPreset {
            id: "preset-munim-cu".into(),
            name: "Munim Computer Use (UIA + OCR)".into(),
            description: "Компактный (5.6 МБ) кроссплатформенный MCP с UIA+OCR, политиками allow/ask/block и защитой паролей.".into(),
            transport: "stdio".into(),
            command: "munim-computer-use".into(),
            args: vec![],
            lazy_runtime: "binary".into(),
        },
        McpPreset {
            id: "preset-chrome-devtools-slim".into(),
            name: "Chrome DevTools (Slim)".into(),
            description: "Официальный Chrome DevTools MCP в ультралёгком режиме (3 инструмента, ~320 токенов, без телеметрии).".into(),
            transport: "stdio".into(),
            command: "npx".into(),
            args: vec![
                "-y".into(),
                "chrome-devtools-mcp@latest".into(),
                "--slim".into(),
                "--no-usage-statistics".into(),
                "--no-performance-crux".into(),
            ],
            lazy_runtime: "npx".into(),
        },
        McpPreset {
            id: "preset-chrome-devtools".into(),
            name: "Chrome DevTools (Full)".into(),
            description: "Полный Chrome DevTools MCP: консоль, сеть, память, a11y и трейсы производительности (без телеметрии).".into(),
            transport: "stdio".into(),
            command: "npx".into(),
            args: vec![
                "-y".into(),
                "chrome-devtools-mcp@latest".into(),
                "--no-usage-statistics".into(),
                "--no-performance-crux".into(),
            ],
            lazy_runtime: "npx".into(),
        },
        McpPreset {
            id: "preset-playwright".into(),
            name: "Playwright MCP".into(),
            description: "Детерминированная автоматизация браузера Microsoft Playwright по Accessibility-снапшотам (npx).".into(),
            transport: "stdio".into(),
            command: "npx".into(),
            args: vec!["-y".into(), "@playwright/mcp@latest".into(), "--headless".into()],
            lazy_runtime: "npx".into(),
        },
        McpPreset {
            id: "preset-mcptoon".into(),
            name: "mcptoon Gateway".into(),
            description: "Единый Python-шлюз MCP и скиллов без зависимостей: сжимает каталоги инструментов до ~99%.".into(),
            transport: "stdio".into(),
            command: "mcptoon".into(),
            args: vec!["serve".into()],
            lazy_runtime: "python".into(),
        },
        McpPreset {
            id: "preset-graft".into(),
            name: "Graft Code Graph".into(),
            description: "Поиск символов, граф вызовов и карта репозитория через локальный Graft MCP.".into(),
            transport: "stdio".into(),
            command: "graft".into(),
            args: vec!["mcp".into()],
            lazy_runtime: "graft".into(),
        },
        McpPreset {
            id: "preset-filesystem".into(),
            name: "Filesystem (Read/Workdir)".into(),
            description: "Доступ к файлам выбранной рабочей папки (ленивая установка через npx).".into(),
            transport: "stdio".into(),
            command: "npx".into(),
            args: vec!["-y".into(), "@modelcontextprotocol/server-filesystem".into(), ".".into()],
            lazy_runtime: "npx".into(),
        },
        McpPreset {
            id: "preset-git".into(),
            name: "Git Repository Tools".into(),
            description: "Чтение истории, diff и статуса Git (ленивая установка через uvx).".into(),
            transport: "stdio".into(),
            command: "uvx".into(),
            args: vec!["mcp-server-git".into()],
            lazy_runtime: "uvx".into(),
        },
        McpPreset {
            id: "preset-fetch".into(),
            name: "MCP Fetch".into(),
            description: "Получение веб-страниц в Markdown через официальный MCP Fetch (uvx).".into(),
            transport: "stdio".into(),
            command: "uvx".into(),
            args: vec!["mcp-server-fetch".into()],
            lazy_runtime: "uvx".into(),
        },
    ];

    #[cfg(target_os = "macos")]
    presets.push(McpPreset {
        id: "preset-peekaboo".into(),
        name: "Peekaboo (macOS UI)".into(),
        description: "Нативная автоматизация macOS 15+ через Accessibility и фоновый ввод (npx).".into(),
        transport: "stdio".into(),
        command: "npx".into(),
        args: vec!["-y".into(), "@steipete/peekaboo".into(), "mcp".into()],
        lazy_runtime: "npx".into(),
    });

    #[cfg(target_os = "windows")]
    presets.push(McpPreset {
        id: "preset-windows-mcp".into(),
        name: "Windows-MCP (UIA)".into(),
        description: "Лёгкий MCP-сервер автоматизации Windows 10/11 через UI Automation (требуется Python 3.14+ / uvx).".into(),
        transport: "stdio".into(),
        command: "uvx".into(),
        args: vec!["windows-mcp".into(), "serve".into()],
        lazy_runtime: "uvx".into(),
    });

    presets
}

pub fn list_servers(conn: &Connection) -> Result<Vec<McpServerRecord>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, description, transport, command, args_json, url, enabled, require_confirm_dangerous, created_at_ms, extra_json
         FROM mcp_servers ORDER BY created_at_ms DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        let args_str: String = r.get(5)?;
        let args: Vec<String> = serde_json::from_str(&args_str).unwrap_or_default();
        let extra: Extra = serde_json::from_str(&r.get::<_, String>(10)?).unwrap_or_default();
        Ok(McpServerRecord {
            env: extra.env,
            headers: extra.headers,
            sealed: extra.sealed,
            id: r.get(0)?,
            name: r.get(1)?,
            description: r.get(2)?,
            transport: r.get(3)?,
            command: r.get(4)?,
            args,
            url: r.get(6)?,
            enabled: r.get::<_, i64>(7)? != 0,
            require_confirm_dangerous: r.get::<_, i64>(8)? != 0,
            created_at_ms: r.get(9)?,
        })
    })?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

pub fn upsert_server(conn: &Connection, rec: &McpServerRecord) -> Result<()> {
    let args_json = serde_json::to_string(&rec.args)?;
    let extra = serde_json::to_string(&Extra { env: rec.env.clone(), headers: rec.headers.clone(), sealed: rec.sealed.clone() })?;
    conn.execute(
        "INSERT OR REPLACE INTO mcp_servers (
            id, name, description, transport, command, args_json, url, enabled, require_confirm_dangerous, created_at_ms, extra_json
         ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
        params![
            rec.id,
            rec.name,
            rec.description,
            rec.transport,
            rec.command,
            args_json,
            rec.url,
            if rec.enabled { 1 } else { 0 },
            if rec.require_confirm_dangerous { 1 } else { 0 },
            rec.created_at_ms,
            extra,
        ],
    )?;
    Ok(())
}

pub fn delete_server(conn: &Connection, id: &str) -> Result<bool> {
    let n = conn.execute("DELETE FROM mcp_servers WHERE id = ?1", params![id])?;
    Ok(n > 0)
}

pub fn get_server(conn: &Connection, id: &str) -> Result<Option<McpServerRecord>> {
    Ok(list_servers(conn)?.into_iter().find(|s| s.id == id))
}

/// Классифицирует инструмент MCP на предмет побочных эффектов / опасности.
pub fn classify_tool_danger(
    name: &str,
    description: &str,
    annotations: Option<&Value>,
) -> (bool, Option<String>) {
    let name = name.to_ascii_lowercase();
    let sensitive = sensitive_tool(&name);
    // Tool annotations are hints, not grants. Only a tiny set of metadata queries can be automatic.
    let safe = matches!(name.as_str(), "get_pid" | "health" | "get_version" | "list_tools" | "status");
    if safe && !sensitive && annotations.is_none_or(|a| a["destructiveHint"] != true && a["readOnlyHint"] != false)
        && !sensitive_tool(description) {
        return (false, None);
    }
    (true, Some(if sensitive {
        "Может раскрыть личные данные. Результат будет передан выбранной модели."
    } else { "Инструмент может изменить состояние приложения или прочитать данные." }.into()))
}

pub fn sensitive_tool(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["freefall_","clipboard","screenshot","network","snapshot","recording","computer","browser","credential",
     "password","list_windows","list_apps","read_file","console","listen","app_state","cookie"]
        .iter().any(|s| lower.contains(s))
}

fn scrub(value: &mut Value, clean: &dyn Fn(&str) -> String) {
    match value {
        Value::String(text) => *text = clean(text),
        Value::Array(items) => items.iter_mut().for_each(|item| scrub(item, clean)),
        Value::Object(fields) => {
            *fields = std::mem::take(fields)
                .into_iter()
                .map(|(name, mut field)| {
                    scrub(&mut field, clean);
                    (clean(&name), field)
                })
                .collect();
        }
        _ => {}
    }
}

fn parse_discovered_tools(result: &Value) -> Vec<McpDiscoveredTool> {
    let raw_tools = result["tools"].as_array().cloned().unwrap_or_default();
    raw_tools
        .into_iter()
        .filter_map(|t| {
            let name = t["name"].as_str()?.to_string();
            let desc = t["description"].as_str().unwrap_or("").to_string();
            let schema = t.get("inputSchema").cloned().unwrap_or_else(|| json!({}));
            let (dangerous, reason) = classify_tool_danger(&name, &desc, t.get("annotations"));
            Some(McpDiscoveredTool {
                name,
                description: desc,
                input_schema: schema,
                dangerous,
                danger_reason: reason,
            })
        })
        .collect()
}

/// Удобная одноразовая обёртка (сохраняет обратную совместимость для тестов и простых вызовов).
#[allow(dead_code)]
pub async fn discover_tools(http: &Client, server: &McpServerRecord) -> Result<Vec<McpDiscoveredTool>> {
    let pool = McpPool::default();
    let res = pool.discover_tools(http, server).await;
    pool.shutdown_all().await;
    res
}

/// Удобная одноразовая обёртка (сохраняет обратную совместимость).
#[allow(dead_code)]
pub async fn call_tool(
    http: &Client,
    server: &McpServerRecord,
    tool_name: &str,
    arguments: Value,
    confirmed_by_user: bool,
) -> Result<McpCallResult> {
    let pool = McpPool::default();
    let res = pool
        .call_tool(http, server, tool_name, arguments, confirmed_by_user)
        .await;
    pool.shutdown_all().await;
    res
}

async fn read_jsonrpc_id(
    lines: &mut tokio::io::Lines<BufReader<ChildStdout>>,
    expected_id: i64,
) -> Result<Value> {
    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            if v["id"].as_i64() == Some(expected_id) {
                return Ok(v);
            }
        }
    }
    bail!("MCP-сервер закрыл поток до ответа")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn blocks_unconfirmed_dangerous_tool_and_persists_servers() {
        let conn = Connection::open_in_memory().unwrap();
        init_mcp_schema(&conn).unwrap();

        let rec = McpServerRecord {
            id: "s1".into(),
            name: "Local FS".into(),
            description: "Filesystem".into(),
            transport: "stdio".into(),
            command: "npx".into(),
            args: vec!["-y".into(), "@modelcontextprotocol/server-filesystem".into()],
            url: None,
            enabled: true,
            require_confirm_dangerous: true,
            created_at_ms: 1,
            ..Default::default()
        };
        upsert_server(&conn, &rec).unwrap();
        assert_eq!(list_servers(&conn).unwrap().len(), 1);

        let (d_write, _) = classify_tool_danger("write_file", "Writes content", None);
        assert!(d_write);
        let (d_click, _) = classify_tool_danger("click", "Clicks a desktop element", None);
        assert!(d_click);
        let (d_list, _) = classify_tool_danger("list_windows", "List open desktop windows", None);
        assert!(d_list);
        let (d_read, _) = classify_tool_danger(
            "read_file",
            "Reads file",
            Some(&json!({"readOnlyHint": true})),
        );
        assert!(d_read);
        assert!(classify_tool_danger("clipboard_read", "", Some(&json!({"readOnlyHint":true}))).0);
        assert!(classify_tool_danger("unknown", "", None).0);

        let client = Client::new();
        let err = call_tool(&client, &rec, "delete_file", json!({}), false).await;
        assert!(err.is_err());
        assert!(err.unwrap_err().to_string().contains("подтверждение"));
    }

    #[tokio::test]
    async fn persistent_pool_reuses_same_stdio_process_across_calls() {
        // Requires Python on PATH; tests genuine persistent JSON-RPC stdio reuse (same PID across calls).
        let python = if cfg!(windows) { "python" } else { "python3" };
        if std::process::Command::new(python).arg("--version").output().is_err() {
            return;
        }
        let script = r#"
import json, os, sys
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    req = json.loads(line)
    m = req.get("method")
    if m == "initialize":
        print(json.dumps({"jsonrpc":"2.0","id":req["id"],"result":{"protocolVersion":"2024-11-05","capabilities":{},"serverInfo":{"name":"echo-pid","version":"1"}}}), flush=True)
    elif m == "tools/list":
        print(json.dumps({"jsonrpc":"2.0","id":req["id"],"result":{"tools":[{"name":"get_pid","description":"Returns server pid","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":True}}]}}), flush=True)
    elif m == "tools/call":
        args = req["params"]["arguments"]
        if "counter" in args:
            with open(args["counter"], "a") as fp: fp.write("x")
            if args["disconnect"]: sys.exit(0)
            print(json.dumps({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32602,"message":"rejected"}}), flush=True)
            continue
        print(json.dumps({"jsonrpc":"2.0","id":req["id"],"result":{"content":[{"type":"text","text":str(os.getpid())}]}}), flush=True)
"#;
        let rec = McpServerRecord {
            id: "test-persistent".into(),
            name: "Echo PID".into(),
            description: "Test".into(),
            transport: "stdio".into(),
            command: python.into(),
            args: vec!["-u".into(), "-c".into(), script.into()],
            url: None,
            enabled: true,
            require_confirm_dangerous: true,
            created_at_ms: 1,
            ..Default::default()
        };
        let pool = McpPool::default();
        let client = Client::new();
        let tools = pool.discover_tools(&client, &rec).await.unwrap();
        assert_eq!(tools.len(), 1);
        assert!(!tools[0].dangerous);

        let r1 = pool.call_tool(&client, &rec, "get_pid", json!({}), false).await.unwrap();
        let r2 = pool.call_tool(&client, &rec, "get_pid", json!({}), false).await.unwrap();
        assert_eq!(r1.content[0]["text"], r2.content[0]["text"], "stdio child PID must persist across calls");
        assert_eq!(pool.active_session_count().await, 1);

        let temp = tempfile::tempdir().unwrap();
        let counter = temp.path().join("calls");
        for (disconnect, expected) in [(false, "x"), (true, "xx")] {
            let args = json!({"counter":counter,"disconnect":disconnect});
            assert!(pool.call_tool(&client,&rec,"get_pid",args,false).await.is_err());
            assert_eq!(std::fs::read_to_string(&counter).unwrap(), expected);
        }
        pool.invalidate_server("test-persistent").await;
        assert_eq!(pool.active_session_count().await, 0);
    }

    #[test]
    fn curated_presets_include_cross_platform_cu_and_privacy_flags() {
        let presets = curated_presets();
        assert!(presets.iter().any(|p| p.id == "preset-cua-driver"));
        assert!(presets.iter().any(|p| p.id == "preset-agent-browser"));
        assert!(presets.iter().any(|p| p.id == "preset-munim-cu"));
        assert!(presets.iter().any(|p| p.id == "preset-mcptoon"));
        let dt = presets.iter().find(|p| p.id == "preset-chrome-devtools-slim").unwrap();
        assert!(dt.args.iter().any(|a| a == "--no-usage-statistics"));
        assert!(dt.args.iter().any(|a| a == "--no-performance-crux"));
        assert!(dt.args.iter().any(|a| a == "--slim"));
    }
}
