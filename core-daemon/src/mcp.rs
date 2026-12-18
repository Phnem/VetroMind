//! Встроенный менеджер MCP-серверов (Model Context Protocol, JSON-RPC 2.0 over stdio / HTTP).
//! - Установка и подключение пресетов в пару кликов с ленивым запуском.
//! - Классификация опасных инструментов и жёсткое требование явного подтверждения пользователя.

use anyhow::{anyhow, bail, ensure, Context, Result};
use reqwest::Client;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command as TokioCommand;
use uuid::Uuid;

const DANGEROUS_VERBS: &[&str] = &[
    "write", "delete", "remove", "rm", "exec", "run", "shell", "bash", "cmd", "powershell",
    "commit", "push", "drop", "alter", "insert", "update", "modify", "create", "mkdir", "send",
    "post", "put", "patch", "install", "uninstall", "kill", "stop", "chmod", "chown", "move",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpPreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub transport: String,
    pub command: String,
    pub args: Vec<String>,
    pub lazy_runtime: String, // "graft" | "npx" | "uvx" | "http"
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
    Ok(())
}

pub fn curated_presets() -> Vec<McpPreset> {
    vec![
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
    ]
}

pub fn list_servers(conn: &Connection) -> Result<Vec<McpServerRecord>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, description, transport, command, args_json, url, enabled, require_confirm_dangerous, created_at_ms
         FROM mcp_servers ORDER BY created_at_ms DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        let args_str: String = r.get(5)?;
        let args: Vec<String> = serde_json::from_str(&args_str).unwrap_or_default();
        Ok(McpServerRecord {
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
    conn.execute(
        "INSERT OR REPLACE INTO mcp_servers (
            id, name, description, transport, command, args_json, url, enabled, require_confirm_dangerous, created_at_ms
         ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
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
pub fn classify_tool_danger(name: &str, description: &str, annotations: Option<&Value>) -> (bool, Option<String>) {
    if let Some(ann) = annotations {
        if ann["destructiveHint"].as_bool() == Some(true) {
            return (true, Some("Инструмент помечен сервером как деструктивный (destructiveHint)".into()));
        }
        if ann["readOnlyHint"].as_bool() == Some(true) {
            return (false, None);
        }
    }
    let combined = format!("{} {}", name.to_lowercase(), description.to_lowercase());
    for verb in DANGEROUS_VERBS {
        if combined
            .split(|c: char| !c.is_alphanumeric())
            .any(|tok| tok == *verb)
        {
            return (
                true,
                Some(format!(
                    "Возможна операция с побочными эффектами («{verb}»). Требуется явное подтверждение."
                )),
            );
        }
    }
    (false, None)
}

/// Опрашивает список инструментов MCP-сервера (`initialize` -> `tools/list`).
pub async fn discover_tools(http: &Client, server: &McpServerRecord) -> Result<Vec<McpDiscoveredTool>> {
    ensure!(server.enabled, "MCP-сервер «{}» выключен", server.name);
    let result = send_jsonrpc(http, server, "tools/list", json!({})).await?;
    let raw_tools = result["tools"].as_array().cloned().unwrap_or_default();
    let tools = raw_tools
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
        .collect();
    Ok(tools)
}

/// Выполняет вызов инструмента MCP с обязательным гейтом подтверждения для опасных операций.
pub async fn call_tool(
    http: &Client,
    server: &McpServerRecord,
    tool_name: &str,
    arguments: Value,
    confirmed_by_user: bool,
) -> Result<McpCallResult> {
    ensure!(server.enabled, "MCP-сервер «{}» выключен", server.name);
    let (dangerous, reason) = classify_tool_danger(tool_name, "", None);
    if server.require_confirm_dangerous && dangerous && !confirmed_by_user {
        bail!(
            "Требуется явное подтверждение пользователя для инструмента «{tool_name}»: {}",
            reason.unwrap_or_else(|| "операция с побочными эффектами".into())
        );
    }

    let t0 = std::time::Instant::now();
    let res = send_jsonrpc(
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

async fn send_jsonrpc(
    http: &Client,
    server: &McpServerRecord,
    method: &str,
    params: Value,
) -> Result<Value> {
    match server.transport.as_str() {
        "http" => {
            let url = server
                .url
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .context("Для HTTP MCP-сервера не задан URL")?;
            let body = json!({
                "jsonrpc": "2.0",
                "id": Uuid::new_v4().to_string(),
                "method": method,
                "params": params,
            });
            let resp = http
                .post(url)
                .json(&body)
                .timeout(Duration::from_secs(15))
                .send()
                .await
                .context("HTTP MCP-сервер не отвечает")?;
            ensure!(resp.status().is_success(), "MCP HTTP ошибка {}", resp.status().as_u16());
            let v: Value = resp.json().await?;
            if let Some(err) = v.get("error") {
                bail!("MCP ошибка: {err}");
            }
            Ok(v.get("result").cloned().unwrap_or(v))
        }
        "stdio" => {
            ensure!(!server.command.trim().is_empty(), "Не указана команда запуска MCP-сервера");
            let mut cmd = TokioCommand::new(server.command.trim());
            #[cfg(windows)]
            cmd.creation_flags(0x08000000);
            let mut child = cmd
                .args(&server.args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .with_context(|| format!("Не удалось запустить MCP-команду «{}»", server.command))?;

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
            stdin.write_all(format!("{init_req}\n").as_bytes()).await?;
            stdin.flush().await?;

            let _ = tokio::time::timeout(Duration::from_secs(12), read_jsonrpc_id(&mut reader, 1)).await??;

            // 2. notifications/initialized
            let notif = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
            stdin.write_all(format!("{notif}\n").as_bytes()).await?;

            // 3. target request
            let req = json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": method,
                "params": params,
            });
            stdin.write_all(format!("{req}\n").as_bytes()).await?;
            stdin.flush().await?;

            let reply = tokio::time::timeout(Duration::from_secs(15), read_jsonrpc_id(&mut reader, 2))
                .await
                .map_err(|_| anyhow!("Таймаут ответа MCP-сервера (15 с)"))??;

            let _ = child.kill().await;
            if let Some(err) = reply.get("error") {
                bail!("MCP ошибка: {err}");
            }
            Ok(reply.get("result").cloned().unwrap_or(Value::Null))
        }
        other => bail!("Неизвестный транспорт MCP: {other}"),
    }
}

async fn read_jsonrpc_id(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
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
        };
        upsert_server(&conn, &rec).unwrap();
        assert_eq!(list_servers(&conn).unwrap().len(), 1);

        let (d_write, _) = classify_tool_danger("write_file", "Writes content", None);
        assert!(d_write);
        let (d_read, _) = classify_tool_danger(
            "read_file",
            "Reads file",
            Some(&json!({"readOnlyHint": true})),
        );
        assert!(!d_read);

        let client = Client::new();
        let err = call_tool(&client, &rec, "delete_file", json!({}), false).await;
        assert!(err.is_err());
        assert!(err.unwrap_err().to_string().contains("подтверждение"));
    }
}
