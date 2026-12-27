mod branches;
mod history;
use crate::config::AppSettings;
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelRecord {
    pub id: String,
    pub display_name: String,
    pub hf_repo_id: Option<String>,
    pub hf_revision: Option<String>,
    pub task: String,
    pub format: String,
    pub architecture: Option<String>,
    pub quantization: Option<String>,
    pub params_billion: Option<f32>,
    pub context_length: Option<u32>,
    pub size_bytes: u64,
    pub sha256: String,
    pub local_path: String,
    pub verified: bool,
    pub source: String, // "huggingface" | "local_import"
    pub license: Option<String>,
    pub description: Option<String>,
    pub engine_hint: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadRecord {
    pub id: String,
    pub model_name: String,
    pub hf_repo_id: String,
    pub filename: String,
    pub url: String,
    pub expected_sha256: Option<String>,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub speed_bps: u64,
    pub status: String, // "queued" | "downloading" | "verifying" | "completed" | "paused" | "cancelled" | "failed"
    pub error_message: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatSession {
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    pub id: String,
    pub title: String,
    pub model_id: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChatMessageRecord {
    pub id: String,
    pub chat_id: String,
    pub role: String, // "system" | "user" | "assistant"
    pub content: String,
    pub model_id: Option<String>,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    /// "chat" | "message" | "file"
    pub kind: String,
    pub chat_id: String,
    pub chat_title: String,
    pub message_id: Option<String>,
    pub title: String,
    pub snippet: String,
}

/// `[name]\ntext` is how text attachments are stored; `⟦media:uuid|name|size⟧` is a binary one.
fn split_attachment(content: &str) -> (Option<&str>, &str) {
    if let Some(rest) = content.strip_prefix('[') {
        if let Some(end) = rest.find("]\n") {
            let name = &rest[..end];
            if end <= 120 && !name.is_empty() && !name.contains('\n') {
                return (Some(name), &rest[end + 2..]);
            }
        }
    }
    if let Some(start) = content.find("⟦media:") {
        let tail = &content[start + "⟦media:".len()..];
        if let Some(end) = tail.find('⟧') {
            if let Some(name) = tail[..end].split('|').nth(1) {
                return (Some(name), content);
            }
        }
    }
    (None, content)
}

/// Sets the mark of the n-th `- [ ]` line outside code blocks.
fn tick(content: &str, index: usize, checked: bool) -> Option<String> {
    let mut fenced = false;
    let mut seen = 0;
    let mut done = false;
    let lines: Vec<String> = content
        .split('\n')
        .map(|line| {
            let body = line.trim_start();
            if body.starts_with("```") {
                fenced = !fenced;
            }
            let item = !fenced && ["- [ ]", "- [x]", "- [X]", "* [ ]", "* [x]"].iter().any(|m| body.starts_with(m));
            if !item {
                return line.to_string();
            }
            seen += 1;
            if seen != index + 1 {
                return line.to_string();
            }
            done = true;
            let pad = line.len() - body.len();
            format!("{}{}[{}]{}", &line[..pad], &body[..2], if checked { "x" } else { " " }, &body[5..])
        })
        .collect();
    done.then(|| lines.join("\n"))
}

#[cfg(test)]
mod search_text_tests {
    use super::{snippet_around, visible_text};

    fn snippet(content: &str, needle: &str) -> Option<String> {
        let shown = visible_text(content);
        let lower = shown.to_lowercase();
        lower.find(needle).map(|at| snippet_around(&shown, at, &lower))
    }

    #[test]
    fn service_data_is_neither_matched_nor_quoted() {
        let answer = "```vetro-steps\n{\"steps\":[{\"detail\":\"Текстовый документ (2).txt\"}]}\n```\n\nГотово.\nПрикрепи этот **документ** к списку";
        assert_eq!(snippet(answer, "документ").unwrap(), "Прикрепи этот документ к списку");
        assert_eq!(snippet("```vetro-steps\n{\"steps\":[{\"detail\":\"документ\"}]}\n```\n\nГотово.", "документ"), None);
        assert_eq!(snippet("⟦quote:ZG9j⟧\nА это ⟦media:1|отчёт.pdf|20⟧", "отчёт").unwrap(), "А это отчёт.pdf");
    }

    #[test]
    fn a_long_line_is_cut_at_words() {
        let text = format!("{}документ {}", "слово ".repeat(30), "хвост ".repeat(30));
        let cut = snippet(&text, "документ").unwrap();
        assert!(cut.starts_with("…слово") && cut.ends_with('…') && cut.contains("документ"), "{cut}");
    }
}

#[cfg(test)]
mod checklist_tests {
    #[test]
    fn ticks_only_the_chosen_item() {
        let text = "План\n```\n- [ ] код\n```\n- [ ] один\n  - [x] два";
        assert_eq!(super::tick(text, 0, true).unwrap(), "План\n```\n- [ ] код\n```\n- [x] один\n  - [x] два");
        assert_eq!(super::tick(text, 1, false).unwrap(), "План\n```\n- [ ] код\n```\n- [ ] один\n  - [ ] два");
        assert!(super::tick(text, 2, true).is_none());
    }
}

/// What a reader sees of a message: without the blocks the app draws from run data, the client's markers and
/// the Markdown signs. Search looks here, so it never matches or quotes the JSON of an agent's steps.
fn visible_text(content: &str) -> String {
    const OPEN: [&str; 4] = ["⟦doc:", "⟦/doc", "⟦quote:", "⟦media:"];
    let shown = crate::agent::context::strip_meta(content);
    let mut text = String::with_capacity(shown.len());
    let mut rest = shown.as_str();
    while let Some((open, start, end)) = OPEN
        .iter()
        .filter_map(|open| rest.find(open).map(|start| (*open, start)))
        .min_by_key(|(_, start)| *start)
        .and_then(|(open, start)| rest[start..].find('⟧').map(|end| (open, start, start + end)))
    {
        text.push_str(&rest[..start]);
        let body = &rest[start + open.len()..end];
        // The name of an attachment is on its card, so it can be searched for.
        match open {
            "⟦media:" => text.push_str(body.split('|').nth(1).unwrap_or_default()),
            "⟦doc:" => text.push_str(body),
            _ => {}
        }
        rest = &rest[end + '⟧'.len_utf8()..];
    }
    text.push_str(rest);
    text.replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .lines()
        .map(|line| line.trim_start_matches(['#', '>', ' ']))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// About 110 characters around the match. It begins at the matched line when that is close, else at a word.
fn snippet_around(text: &str, pos_in_lower: usize, lower: &str) -> String {
    // Counted in characters: lowercasing can change how many bytes come before the match.
    let chars: Vec<char> = text.chars().collect();
    let at = lower[..pos_in_lower].chars().count().min(chars.len());
    let mut start = at.saturating_sub(40);
    if let Some(line) = chars[start..at].iter().rposition(|c| *c == '\n') {
        start += line + 1;
    } else if start > 0 && chars[start - 1] != '\n' {
        if let Some(space) = chars[start..at].iter().position(|c| c.is_whitespace()) {
            start += space + 1;
        }
    }
    let window: String = chars[start..].iter().take(110).collect();
    let flat = window.replace('\n', " ");
    let prefix = if start > 0 && chars[start - 1] != '\n' { "…" } else { "" };
    let suffix = if chars.len() > start + 110 { "…" } else { "" };
    format!("{prefix}{}{suffix}", flat.trim())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub graph_json: String,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedClientRecord {
    pub id: String,
    pub app_name: String,
    pub device_name: String,
    pub public_key_b64: String,
    pub scopes: Vec<String>,
    pub created_at_ms: i64,
    pub last_seen_ms: i64,
    pub revoked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudSessionRecord {
    pub id: String,
    pub provider: String, // "vast_ai" | "runpod"
    pub external_instance_id: Option<String>,
    pub model_id: String,
    pub gpu_name: String,
    pub hourly_rate_usd: f64,
    pub time_limit_minutes: u32,
    pub idle_timeout_minutes: u32,
    pub status: String, // "provisioning" | "running" | "warning_3m" | "stopping" | "terminated" | "failed"
    pub endpoint_url: Option<String>,
    pub started_at_ms: i64,
    pub last_activity_ms: i64,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageSummary {
    pub total_unique_blob_bytes: u64,
    pub logical_model_bytes: u64,
    pub deduplicated_saved_bytes: u64,
    pub model_count: usize,
    pub unique_blob_count: usize,
}

#[derive(Clone)]
pub struct Database {
    conn: std::sync::Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;",
        )?;
        let db = Self {
            conn: std::sync::Arc::new(Mutex::new(conn)),
        };
        db.migrate()?;
        Ok(db)
    }

    #[allow(dead_code)]
    pub fn in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let db = Self {
            conn: std::sync::Arc::new(Mutex::new(conn)),
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS kv_settings (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS model_blobs (
                sha256 TEXT PRIMARY KEY,
                file_path TEXT NOT NULL,
                size_bytes INTEGER NOT NULL,
                ref_count INTEGER NOT NULL DEFAULT 1,
                created_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS models (
                id TEXT PRIMARY KEY,
                display_name TEXT NOT NULL,
                hf_repo_id TEXT,
                hf_revision TEXT,
                task TEXT NOT NULL,
                format TEXT NOT NULL,
                architecture TEXT,
                quantization TEXT,
                params_billion REAL,
                context_length INTEGER,
                size_bytes INTEGER NOT NULL,
                sha256 TEXT NOT NULL,
                local_path TEXT NOT NULL,
                verified INTEGER NOT NULL DEFAULT 1,
                source TEXT NOT NULL,
                license TEXT,
                description TEXT,
                engine_hint TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS downloads (
                id TEXT PRIMARY KEY,
                model_name TEXT NOT NULL,
                hf_repo_id TEXT NOT NULL,
                filename TEXT NOT NULL,
                url TEXT NOT NULL,
                expected_sha256 TEXT,
                total_bytes INTEGER NOT NULL DEFAULT 0,
                downloaded_bytes INTEGER NOT NULL DEFAULT 0,
                speed_bps INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL,
                error_message TEXT,
                created_at_ms INTEGER NOT NULL,
                updated_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                root TEXT NOT NULL UNIQUE
            );
            CREATE TABLE IF NOT EXISTS chats (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                model_id TEXT,
                created_at_ms INTEGER NOT NULL,
                updated_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS chat_messages (
                id TEXT PRIMARY KEY,
                chat_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL,
                model_id TEXT,
                created_at_ms INTEGER NOT NULL,
                FOREIGN KEY(chat_id) REFERENCES chats(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS chat_requests (
                id TEXT PRIMARY KEY,
                chat_id TEXT NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
                fingerprint BLOB NOT NULL,
                payload TEXT,
                run_id TEXT,
                message_id TEXT
            );
            CREATE INDEX IF NOT EXISTS pending_prompts ON chat_requests(chat_id) WHERE payload IS NOT NULL;

            CREATE TABLE IF NOT EXISTS chat_summaries (
                chat_id TEXT PRIMARY KEY,
                upto_ms INTEGER NOT NULL,
                text TEXT NOT NULL,
                FOREIGN KEY(chat_id) REFERENCES chats(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS model_companions (
                hf_repo_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                filename TEXT NOT NULL,
                path TEXT NOT NULL,
                size_bytes INTEGER NOT NULL,
                PRIMARY KEY (hf_repo_id, filename)
            );

            CREATE TABLE IF NOT EXISTS model_engines (
                model_id TEXT PRIMARY KEY,
                engine TEXT NOT NULL,
                config TEXT NOT NULL DEFAULT ''
            );

            CREATE TABLE IF NOT EXISTS pipelines (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL,
                graph_json TEXT NOT NULL,
                updated_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS paired_clients (
                id TEXT PRIMARY KEY,
                app_name TEXT NOT NULL,
                device_name TEXT NOT NULL,
                public_key_b64 TEXT NOT NULL,
                scopes_json TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL,
                last_seen_ms INTEGER NOT NULL,
                revoked INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS cloud_benchmarks (
                id INTEGER PRIMARY KEY,
                fingerprint TEXT NOT NULL,
                tokens INTEGER NOT NULL,
                elapsed_ms REAL NOT NULL,
                recorded_at_ms INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS cloud_benchmark_by_model ON cloud_benchmarks(fingerprint,id);
            CREATE TABLE IF NOT EXISTS cloud_sessions (
                id TEXT PRIMARY KEY,
                provider TEXT NOT NULL,
                external_instance_id TEXT,
                model_id TEXT NOT NULL,
                gpu_name TEXT NOT NULL,
                hourly_rate_usd REAL NOT NULL,
                time_limit_minutes INTEGER NOT NULL,
                idle_timeout_minutes INTEGER NOT NULL,
                status TEXT NOT NULL,
                endpoint_url TEXT,
                started_at_ms INTEGER NOT NULL,
                last_activity_ms INTEGER NOT NULL,
                expires_at_ms INTEGER NOT NULL
            );
            UPDATE cloud_sessions SET status = 'legacy' WHERE external_instance_id IS NULL
                AND status IN ('running','warning_3m','provisioning');
            "#,
        )?;
        branches::migrate(&conn)?;
        if !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('chats') WHERE name='pinned')",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            conn.execute("ALTER TABLE chats ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0", [])?;
        }
        if !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('chats') WHERE name='project_id')",
            [], |r| r.get::<_, bool>(0),
        )? {
            conn.execute("ALTER TABLE chats ADD COLUMN project_id TEXT REFERENCES projects(id)", [])?;
        }
        if !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('paired_clients') WHERE name='token_hash')",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            conn.execute("ALTER TABLE paired_clients ADD COLUMN token_hash TEXT", [])?;
        }
        conn.execute_batch("CREATE TABLE IF NOT EXISTS api_sources (
            id TEXT PRIMARY KEY, provider TEXT NOT NULL, active INTEGER NOT NULL,
            models TEXT NOT NULL, selected TEXT NOT NULL);
            CREATE UNIQUE INDEX IF NOT EXISTS active_source ON api_sources(provider) WHERE active=1;")?;
        history::migrate(&conn)?;
        crate::rag::init_rag_schema(&conn)?;
        crate::mcp::init_mcp_schema(&conn)?;
        crate::mcp::freefall::seed(&conn)?;
        // The key of an external agent: only its hash is kept here, the key itself is in the OS vault.
        conn.execute_batch("CREATE TABLE IF NOT EXISTS agent_api_key (
            slot INTEGER PRIMARY KEY CHECK(slot=1), digest TEXT NOT NULL,
            network INTEGER NOT NULL DEFAULT 0, issued INTEGER NOT NULL)")?;
        conn.execute_batch("CREATE TABLE IF NOT EXISTS local_mcp_key (
            slot INTEGER PRIMARY KEY CHECK(slot=1), digest TEXT NOT NULL, issued INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS local_mcp_settings (
            model TEXT PRIMARY KEY REFERENCES models(id) ON DELETE CASCADE, options TEXT NOT NULL);")?;
        crate::kv_cache::init_kv_schema(&conn)?;
        crate::budgets::init_schema(&conn)?;
        crate::timers::init_schema(&conn)?;
        crate::trust::init_schema(&conn)?;
        crate::workspaces::init_schema(&conn)?;
        crate::inference::init_schema(&conn)?;
        crate::apps::init_schema(&conn)?;
        Ok(())
    }

    pub fn with_conn<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T>,
    {
        let conn = self.conn.lock().unwrap();
        f(&conn)
    }

    pub fn with_conn_mut<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> Result<T>,
    {
        let mut conn = self.conn.lock().unwrap();
        f(&mut conn)
    }

    // ---- Settings ----
    pub fn load_settings(&self) -> Result<AppSettings> {
        let conn = self.conn.lock().unwrap();
        let json: Option<String> = conn
            .query_row(
                "SELECT value_json FROM kv_settings WHERE key = 'app_settings'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match json {
            Some(s) => Ok(serde_json::from_str(&s).unwrap_or_default()),
            None => Ok(AppSettings::default()),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let json = serde_json::to_string(settings)?;
        conn.execute(
            "INSERT INTO kv_settings (key, value_json) VALUES ('app_settings', ?1)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
            params![json],
        )?;
        Ok(())
    }

    // ---- Unified Blob Store & Models (док. 04, раздел 7) ----
    pub fn register_blob_and_model(&self, model: &ModelRecord) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;

        let existing_blob: Option<i64> = tx
            .query_row(
                "SELECT ref_count FROM model_blobs WHERE sha256 = ?1",
                params![model.sha256],
                |r| r.get(0),
            )
            .optional()?;

        if let Some(rc) = existing_blob {
            tx.execute(
                "UPDATE model_blobs SET ref_count = ?1 WHERE sha256 = ?2",
                params![rc + 1, model.sha256],
            )?;
        } else {
            tx.execute(
                "INSERT INTO model_blobs (sha256, file_path, size_bytes, ref_count, created_at_ms)
                 VALUES (?1, ?2, ?3, 1, ?4)",
                params![
                    model.sha256,
                    model.local_path,
                    model.size_bytes as i64,
                    model.created_at_ms
                ],
            )?;
        }

        tx.execute(
            "INSERT OR REPLACE INTO models (
                id, display_name, hf_repo_id, hf_revision, task, format, architecture,
                quantization, params_billion, context_length, size_bytes, sha256, local_path,
                verified, source, license, description, engine_hint, created_at_ms
            ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
            params![
                model.id,
                model.display_name,
                model.hf_repo_id,
                model.hf_revision,
                model.task,
                model.format,
                model.architecture,
                model.quantization,
                model.params_billion,
                model.context_length,
                model.size_bytes as i64,
                model.sha256,
                model.local_path,
                if model.verified { 1 } else { 0 },
                model.source,
                model.license,
                model.description,
                model.engine_hint,
                model.created_at_ms,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_models(&self) -> Result<Vec<ModelRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, display_name, hf_repo_id, hf_revision, task, format, architecture,
                    quantization, params_billion, context_length, size_bytes, sha256, local_path,
                    verified, source, license, description, engine_hint, created_at_ms
             FROM models ORDER BY created_at_ms DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ModelRecord {
                id: r.get(0)?,
                display_name: r.get(1)?,
                hf_repo_id: r.get(2)?,
                hf_revision: r.get(3)?,
                task: r.get(4)?,
                format: r.get(5)?,
                architecture: r.get(6)?,
                quantization: r.get(7)?,
                params_billion: r.get(8)?,
                context_length: r.get(9)?,
                size_bytes: r.get::<_, i64>(10)? as u64,
                sha256: r.get(11)?,
                local_path: r.get(12)?,
                verified: r.get::<_, i64>(13)? != 0,
                source: r.get(14)?,
                license: r.get(15)?,
                description: r.get(16)?,
                engine_hint: r.get(17)?,
                created_at_ms: r.get(18)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn get_model(&self, id: &str) -> Result<Option<ModelRecord>> {
        let models = self.list_models()?;
        Ok(models.into_iter().find(|m| m.id == id))
    }

    /// Удаляет модель и уменьшает ref_count блоба. Возвращает путь файла к удалению ТОЛЬКО если ref_count == 0.
    pub fn delete_model_and_decrement_blob(&self, id: &str) -> Result<Option<String>> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;

        let found: Option<(String, String)> = tx
            .query_row(
                "SELECT sha256, source FROM models WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        let Some((sha256, source)) = found else {
            return Ok(None);
        };

        tx.execute("DELETE FROM models WHERE id = ?1", params![id])?;
        tx.execute("DELETE FROM model_engines WHERE model_id = ?1", params![id])?;

        let blob: Option<(String, i64)> = tx
            .query_row(
                "SELECT file_path, ref_count FROM model_blobs WHERE sha256 = ?1",
                params![sha256],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        let mut path_to_delete = None;
        if let Some((file_path, rc)) = blob {
            if rc <= 1 {
                tx.execute("DELETE FROM model_blobs WHERE sha256 = ?1", params![sha256])?;
                // Не удаляем внешние файлы пользователя, импортированные по ссылке
                if source != "local_import" {
                    path_to_delete = Some(file_path);
                }
            } else {
                tx.execute(
                    "UPDATE model_blobs SET ref_count = ?1 WHERE sha256 = ?2",
                    params![rc - 1, sha256],
                )?;
            }
        }
        tx.commit()?;
        Ok(path_to_delete)
    }

    #[allow(dead_code)]
    pub fn find_blob_path(&self, sha256: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let p: Option<String> = conn
            .query_row(
                "SELECT file_path FROM model_blobs WHERE sha256 = ?1",
                params![sha256],
                |r| r.get(0),
            )
            .optional()?;
        Ok(p)
    }

    pub fn storage_summary(&self) -> Result<StorageSummary> {
        let conn = self.conn.lock().unwrap();
        let (unique_bytes, unique_count): (i64, i64) = conn.query_row(
            "SELECT COALESCE(SUM(size_bytes), 0), COUNT(*) FROM model_blobs",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (logical_bytes, model_count): (i64, i64) = conn.query_row(
            "SELECT COALESCE(SUM(size_bytes), 0), COUNT(*) FROM models",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(StorageSummary {
            total_unique_blob_bytes: unique_bytes as u64,
            logical_model_bytes: logical_bytes as u64,
            deduplicated_saved_bytes: (logical_bytes - unique_bytes).max(0) as u64,
            model_count: model_count as usize,
            unique_blob_count: unique_count as usize,
        })
    }

    // ---- Downloads ----
    pub fn upsert_download(&self, d: &DownloadRecord) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO downloads (
                id, model_name, hf_repo_id, filename, url, expected_sha256,
                total_bytes, downloaded_bytes, speed_bps, status, error_message,
                created_at_ms, updated_at_ms
            ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                d.id,
                d.model_name,
                d.hf_repo_id,
                d.filename,
                d.url,
                d.expected_sha256,
                d.total_bytes as i64,
                d.downloaded_bytes as i64,
                d.speed_bps as i64,
                d.status,
                d.error_message,
                d.created_at_ms,
                d.updated_at_ms,
            ],
        )?;
        Ok(())
    }

    pub fn list_downloads(&self) -> Result<Vec<DownloadRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, model_name, hf_repo_id, filename, url, expected_sha256,
                    total_bytes, downloaded_bytes, speed_bps, status, error_message,
                    created_at_ms, updated_at_ms
             FROM downloads ORDER BY updated_at_ms DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(DownloadRecord {
                id: r.get(0)?,
                model_name: r.get(1)?,
                hf_repo_id: r.get(2)?,
                filename: r.get(3)?,
                url: r.get(4)?,
                expected_sha256: r.get(5)?,
                total_bytes: r.get::<_, i64>(6)? as u64,
                downloaded_bytes: r.get::<_, i64>(7)? as u64,
                speed_bps: r.get::<_, i64>(8)? as u64,
                status: r.get(9)?,
                error_message: r.get(10)?,
                created_at_ms: r.get(11)?,
                updated_at_ms: r.get(12)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    // ---- Chats & Messages ----
    pub fn upsert_chat(&self, chat: &ChatSession) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO chats (id, title, model_id, created_at_ms, updated_at_ms, pinned, project_id)
             VALUES (?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(id) DO UPDATE SET title=excluded.title, model_id=excluded.model_id, updated_at_ms=excluded.updated_at_ms",
            params![chat.id, chat.title, chat.model_id, chat.created_at_ms, chat.updated_at_ms, chat.pinned, chat.project_id],
        )?;
        Ok(())
    }

    pub fn list_chats(&self) -> Result<Vec<ChatSession>> {
        Self::read_chats(&self.conn.lock().unwrap())
    }

    fn read_chats(conn: &Connection) -> Result<Vec<ChatSession>> {
        let mut stmt = conn.prepare(
            "SELECT id, title, model_id, created_at_ms, updated_at_ms, pinned, project_id FROM chats ORDER BY pinned DESC, updated_at_ms DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ChatSession {
                pinned: r.get(5)?,
                project_id: r.get(6)?,
                id: r.get(0)?,
                title: r.get(1)?,
                model_id: r.get(2)?,
                created_at_ms: r.get(3)?,
                updated_at_ms: r.get(4)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn edit_chat(&self, id: &str, title: Option<&str>, pinned: Option<bool>) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute(
            "UPDATE chats SET title=COALESCE(?1,title), pinned=COALESCE(?2,pinned) WHERE id=?3",
            params![title, pinned, id],
        )? == 1)
    }

    pub fn delete_chat(&self, chat_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM chats WHERE id = ?1", params![chat_id])?;
        Ok(())
    }

    /// Compacted part of a chat: messages up to the returned time are represented by the text.
    pub fn chat_summary(&self, chat_id: &str) -> Result<Option<(i64, String)>> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row("SELECT upto_ms, text FROM chat_summaries WHERE chat_id = ?1", params![chat_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    }

    pub fn save_chat_summary(&self, chat_id: &str, upto_ms: i64, text: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("INSERT OR REPLACE INTO chat_summaries (chat_id, upto_ms, text) VALUES (?1,?2,?3)", params![chat_id, upto_ms, text])?;
        Ok(())
    }

    /// Ticks the n-th checklist item of a message, so every device sees the same list.
    pub fn set_check(&self, message_id: &str, index: usize, checked: bool) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let Some(content) = conn
            .query_row("SELECT content FROM chat_messages WHERE id = ?1", params![message_id], |r| r.get::<_, String>(0))
            .optional()?
        else {
            return Ok(None);
        };
        let Some(next) = tick(&content, index, checked) else { return Ok(None) };
        conn.execute("UPDATE chat_messages SET content = ?1 WHERE id = ?2", params![next, message_id])?;
        Ok(Some(next))
    }

    // ---- Companion files (vision projector, speculative drafters) of downloaded models ----
    pub fn add_companion(&self, repo: &str, kind: &str, filename: &str, path: &str, size: u64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO model_companions (hf_repo_id, kind, filename, path, size_bytes) VALUES (?1,?2,?3,?4,?5)",
            params![repo, kind, filename, path, size as i64],
        )?;
        Ok(())
    }

    /// (kind, filename, path) of the companions that are still on disk.
    pub fn companions(&self, repo: &str) -> Result<Vec<(String, String, String)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT kind, filename, path FROM model_companions WHERE hf_repo_id = ?1 ORDER BY filename")?;
        let rows = stmt.query_map(params![repo], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.filter_map(|r| r.ok()).filter(|r: &(String, String, String)| Path::new(&r.2).is_file()).collect())
    }

    /// The engine chosen for one model and the path of its prepared configuration.
    pub fn model_engine(&self, model_id: &str) -> Result<Option<(String, String)>> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.query_row("SELECT engine, config FROM model_engines WHERE model_id = ?1", params![model_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
    }

    pub fn set_model_engine(&self, model_id: &str, engine: &str, config: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("INSERT OR REPLACE INTO model_engines (model_id, engine, config) VALUES (?1,?2,?3)", params![model_id, engine, config])?;
        Ok(())
    }

    /// Forgets the companions of a repository that has no models left and returns files nobody else uses.
    pub fn release_companions(&self, repo: &str) -> Result<Vec<String>> {
        let conn = self.conn.lock().unwrap();
        let used: i64 = conn.query_row("SELECT COUNT(*) FROM models WHERE hf_repo_id = ?1", params![repo], |r| r.get(0))?;
        if used > 0 {
            return Ok(vec![]);
        }
        let paths: Vec<String> = {
            let mut stmt = conn.prepare("SELECT path FROM model_companions WHERE hf_repo_id = ?1")?;
            let rows = stmt.query_map(params![repo], |r| r.get(0))?;
            rows.filter_map(|r| r.ok()).collect()
        };
        conn.execute("DELETE FROM model_companions WHERE hf_repo_id = ?1", params![repo])?;
        let mut free = Vec::new();
        for path in paths {
            let shared: i64 = conn.query_row(
                "SELECT (SELECT COUNT(*) FROM model_companions WHERE path = ?1) + (SELECT COUNT(*) FROM models WHERE local_path = ?1)",
                params![path],
                |r| r.get(0),
            )?;
            if shared == 0 {
                free.push(path);
            }
        }
        Ok(free)
    }

    /// Case-insensitive (Unicode-aware) search over chat titles, messages and attached files.
    /// A file is a message that starts with `[name]` on its own line or carries a media marker.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let needle = query.trim().to_lowercase();
        if needle.chars().count() < 2 {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().unwrap();
        let mut hits = Vec::new();
        let mut stmt = conn.prepare("SELECT id, title FROM chats ORDER BY updated_at_ms DESC")?;
        let chats: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(|r| r.ok())
            .collect();
        for (id, title) in &chats {
            if title.to_lowercase().contains(&needle) {
                hits.push(SearchHit {
                    kind: "chat".into(),
                    chat_id: id.clone(),
                    chat_title: title.clone(),
                    message_id: None,
                    title: title.clone(),
                    snippet: String::new(),
                });
            }
        }
        let titles: std::collections::HashMap<&str, &str> =
            chats.iter().map(|(i, t)| (i.as_str(), t.as_str())).collect();
        let mut stmt = conn.prepare(
            "WITH RECURSIVE active(id) AS (
               SELECT id FROM chat_messages WHERE parent_id IS NULL AND chosen=1
               UNION ALL
               SELECT m.id FROM chat_messages m JOIN active a ON m.parent_id=a.id WHERE m.chosen=1
             ) SELECT m.id, m.chat_id, m.content FROM chat_messages m JOIN active a ON a.id=m.id
             WHERE m.role != 'tool' ORDER BY m.created_at_ms DESC",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            if hits.len() >= limit {
                break;
            }
            let (id, chat_id, content): (String, String, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
            // The stored text first, which is cheap; then only what is shown of it.
            if !content.to_lowercase().replace("**", "").contains(&needle) {
                continue;
            }
            let shown = visible_text(&content);
            let lower = shown.to_lowercase();
            let Some(pos) = lower.find(&needle) else {
                continue;
            };
            let Some(chat_title) = titles.get(chat_id.as_str()) else {
                continue;
            };
            let (file_name, _) = split_attachment(&content);
            let kind = if file_name.is_some() { "file" } else { "message" };
            hits.push(SearchHit {
                kind: kind.into(),
                chat_id,
                chat_title: chat_title.to_string(),
                message_id: Some(id),
                title: file_name.map(str::to_string).unwrap_or_else(|| chat_title.to_string()),
                snippet: snippet_around(&shown, pos, &lower),
            });
        }
        Ok(hits)
    }

    // ---- Pipelines ----
    pub fn upsert_pipeline(&self, p: &PipelineRecord) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO pipelines (id, name, description, graph_json, updated_at_ms)
             VALUES (?1,?2,?3,?4,?5)",
            params![p.id, p.name, p.description, p.graph_json, p.updated_at_ms],
        )?;
        Ok(())
    }

    pub fn list_pipelines(&self) -> Result<Vec<PipelineRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, description, graph_json, updated_at_ms FROM pipelines ORDER BY updated_at_ms DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(PipelineRecord {
                id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
                graph_json: r.get(3)?,
                updated_at_ms: r.get(4)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn get_pipeline(&self, id: &str) -> Result<Option<PipelineRecord>> {
        let conn = self.conn.lock().unwrap();
        let rec = conn
            .query_row(
                "SELECT id, name, description, graph_json, updated_at_ms FROM pipelines WHERE id = ?1",
                params![id],
                |r| {
                    Ok(PipelineRecord {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        description: r.get(2)?,
                        graph_json: r.get(3)?,
                        updated_at_ms: r.get(4)?,
                    })
                },
            )
            .optional()?;
        Ok(rec)
    }

    pub fn delete_pipeline(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM pipelines WHERE id = ?1", params![id])?;
        Ok(())
    }

    // ---- Paired Clients (док. 04, раздел 10) ----
    pub fn insert_paired_client(&self, c: &PairedClientRecord) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let scopes_json = serde_json::to_string(&c.scopes)?;
        conn.execute(
            "INSERT OR REPLACE INTO paired_clients (
                id, app_name, device_name, public_key_b64, scopes_json, created_at_ms, last_seen_ms, revoked
            ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                c.id,
                c.app_name,
                c.device_name,
                c.public_key_b64,
                scopes_json,
                c.created_at_ms,
                c.last_seen_ms,
                if c.revoked { 1 } else { 0 }
            ],
        )?;
        Ok(())
    }

    /// Stores the SHA-256 of the access token issued at pairing. The token itself is never kept.
    pub fn set_client_token_hash(&self, id: &str, hash: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE paired_clients SET token_hash = ?2 WHERE id = ?1", params![id, hash])?;
        Ok(())
    }

    /// Returns the id of the non-revoked client that owns this token hash and marks it as seen.
    pub fn authenticate_client(&self, hash: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let id: Option<String> = conn
            .query_row(
                "SELECT id FROM paired_clients WHERE token_hash = ?1 AND revoked = 0",
                params![hash],
                |r| r.get(0),
            )
            .ok();
        if let Some(id) = &id {
            conn.execute(
                "UPDATE paired_clients SET last_seen_ms = ?2 WHERE id = ?1",
                params![id, chrono::Utc::now().timestamp_millis()],
            )?;
        }
        Ok(id)
    }

    /// What the client asked to be allowed to do when it paired.
    pub fn client_scopes(&self, id: &str) -> Result<Vec<String>> {
        let conn = self.conn.lock().unwrap();
        let json: String =
            conn.query_row("SELECT scopes_json FROM paired_clients WHERE id = ?1", params![id], |r| r.get(0))?;
        Ok(serde_json::from_str(&json)?)
    }

    pub fn list_paired_clients(&self) -> Result<Vec<PairedClientRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, app_name, device_name, public_key_b64, scopes_json, created_at_ms, last_seen_ms, revoked
             FROM paired_clients ORDER BY created_at_ms DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let scopes_str: String = r.get(4)?;
            let scopes: Vec<String> = serde_json::from_str(&scopes_str).unwrap_or_default();
            Ok(PairedClientRecord {
                id: r.get(0)?,
                app_name: r.get(1)?,
                device_name: r.get(2)?,
                public_key_b64: r.get(3)?,
                scopes,
                created_at_ms: r.get(5)?,
                last_seen_ms: r.get(6)?,
                revoked: r.get::<_, i64>(7)? != 0,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn revoke_paired_client(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE paired_clients SET revoked = 1 WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn record_benchmark(&self, fingerprint: &str, tokens: u64, ms: f64) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO cloud_benchmarks(fingerprint,tokens,elapsed_ms,recorded_at_ms)
            VALUES (?1,?2,?3,?4)",
            params![
                fingerprint,
                tokens,
                ms,
                chrono::Utc::now().timestamp_millis()
            ],
        )?;
        tx.execute("DELETE FROM cloud_benchmarks WHERE fingerprint=?1 AND id <=
            (SELECT id FROM cloud_benchmarks WHERE fingerprint=?1 ORDER BY id DESC LIMIT 1 OFFSET 100)",[fingerprint])?;
        tx.commit()?;
        Ok(())
    }

    pub fn speeds(&self, fingerprint: &str) -> Result<Vec<f64>> {
        let conn = self.conn.lock().unwrap();
        let mut query = conn.prepare(
            "SELECT tokens*1000.0/elapsed_ms AS speed FROM cloud_benchmarks
            WHERE fingerprint=?1 AND recorded_at_ms>=?2 ORDER BY speed",
        )?;
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(90)).timestamp_millis();
        let rows = query.query_map(params![fingerprint, cutoff], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    // ---- Cloud Sessions ----
    pub fn upsert_cloud_session(&self, s: &CloudSessionRecord) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO cloud_sessions (
                id, provider, external_instance_id, model_id, gpu_name, hourly_rate_usd,
                time_limit_minutes, idle_timeout_minutes, status, endpoint_url,
                started_at_ms, last_activity_ms, expires_at_ms
            ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                s.id,
                s.provider,
                s.external_instance_id,
                s.model_id,
                s.gpu_name,
                s.hourly_rate_usd,
                s.time_limit_minutes,
                s.idle_timeout_minutes,
                s.status,
                s.endpoint_url,
                s.started_at_ms,
                s.last_activity_ms,
                s.expires_at_ms
            ],
        )?;
        Ok(())
    }

    pub fn list_cloud_sessions(&self) -> Result<Vec<CloudSessionRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, provider, external_instance_id, model_id, gpu_name, hourly_rate_usd,
                    time_limit_minutes, idle_timeout_minutes, status, endpoint_url,
                    started_at_ms, last_activity_ms, expires_at_ms
             FROM cloud_sessions ORDER BY started_at_ms DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(CloudSessionRecord {
                id: r.get(0)?,
                provider: r.get(1)?,
                external_instance_id: r.get(2)?,
                model_id: r.get(3)?,
                gpu_name: r.get(4)?,
                hourly_rate_usd: r.get(5)?,
                time_limit_minutes: r.get(6)?,
                idle_timeout_minutes: r.get(7)?,
                status: r.get(8)?,
                endpoint_url: r.get(9)?,
                started_at_ms: r.get(10)?,
                last_activity_ms: r.get(11)?,
                expires_at_ms: r.get(12)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paired_client_token_authenticates_until_revoked() {
        let db = Database::in_memory().unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        let client = PairedClientRecord {
            id: "c1".into(),
            app_name: "Vetro Mind".into(),
            device_name: "Phone".into(),
            public_key_b64: "k".into(),
            scopes: vec![],
            created_at_ms: now,
            last_seen_ms: now,
            revoked: false,
        };
        db.insert_paired_client(&client).unwrap();
        let (token, hash) = crate::pairing::PairingManager::new_access_token();
        assert_ne!(token, hash);
        db.set_client_token_hash("c1", &hash).unwrap();
        assert_eq!(db.authenticate_client(&crate::pairing::PairingManager::token_hash(&token)).unwrap().as_deref(), Some("c1"));
        assert_eq!(db.authenticate_client(&crate::pairing::PairingManager::token_hash("guess")).unwrap(), None);
        // A client paired before tokens existed has no hash and cannot authenticate.
        assert_eq!(db.authenticate_client("").unwrap(), None);
        db.revoke_paired_client("c1").unwrap();
        assert_eq!(db.authenticate_client(&hash).unwrap(), None);
    }

    #[test]
    fn blob_deduplication_and_ref_counting_works() {
        let db = Database::in_memory().unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        let m1 = ModelRecord {
            id: "m1".into(),
            display_name: "Model A".into(),
            hf_repo_id: Some("org/model".into()),
            hf_revision: Some("main".into()),
            task: "text-generation".into(),
            format: "gguf".into(),
            architecture: Some("llama".into()),
            quantization: Some("Q4_K_M".into()),
            params_billion: Some(7.0),
            context_length: Some(8192),
            size_bytes: 4_000_000_000,
            sha256: "abc123".into(),
            local_path: "/blobs/abc123".into(),
            verified: true,
            source: "huggingface".into(),
            license: None,
            description: None,
            engine_hint: "llama_cpp".into(),
            created_at_ms: now,
        };
        let mut m2 = m1.clone();
        m2.id = "m2".into();
        m2.display_name = "Model A (Engine B)".into();

        db.register_blob_and_model(&m1).unwrap();
        db.register_blob_and_model(&m2).unwrap();

        let summary = db.storage_summary().unwrap();
        assert_eq!(summary.model_count, 2);
        assert_eq!(summary.unique_blob_count, 1);
        assert_eq!(summary.deduplicated_saved_bytes, 4_000_000_000);

        // Deleting m1 must NOT delete the shared blob
        let del1 = db.delete_model_and_decrement_blob("m1").unwrap();
        assert!(del1.is_none());

        // Deleting m2 drops ref_count to 0 -> returns blob path for physical removal
        let del2 = db.delete_model_and_decrement_blob("m2").unwrap();
        assert_eq!(del2.as_deref(), Some("/blobs/abc123"));
    }
}

#[test]
fn chat_metadata_survives_reopen_and_pin_does_not_rename() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("chat.db");
    let db = Database::open(&path).unwrap();
    for n in 1..=2 {
        db.upsert_chat(&ChatSession {
            project_id: None,
            id: n.to_string(), title: "original".into(), pinned: false,
            model_id: None, created_at_ms: n, updated_at_ms: n,
        }).unwrap();
    }
    assert!(db.edit_chat("1", Some("renamed"), None).unwrap());
    assert!(db.edit_chat("1", None, Some(true)).unwrap());
    assert!(!db.edit_chat("missing", None, Some(true)).unwrap());
    drop(db);
    let db = Database::open(&path).unwrap();
    let chats = db.list_chats().unwrap();
    assert_eq!(chats[0].title, "renamed");
    assert!(chats[0].pinned);
    assert!(db.edit_chat("1", None, Some(false)).unwrap());
    assert_eq!(db.list_chats().unwrap()[0].id, "2");
}

#[test]
fn edit_and_rollback_preserve_branches_and_clear_stale_summary() {
    let db = Database::in_memory().unwrap();
    db.upsert_chat(&ChatSession {
        project_id: None,
        id: "c1".into(),
        title: "Chat".into(),
        pinned: false,
        model_id: None,
        created_at_ms: 1,
        updated_at_ms: 1,
    })
    .unwrap();
    for (id, role, content, ts) in [
        ("u1", "user", "First prompt", 10),
        ("a1", "assistant", "First reply", 20),
        ("u2", "user", "Second prompt", 30),
        ("a2", "assistant", "Second reply", 40),
    ] {
        db.add_message(&ChatMessageRecord {
            id: id.into(),
            chat_id: "c1".into(),
            role: role.into(),
            content: content.into(),
            model_id: None,
            created_at_ms: ts,
        })
        .unwrap();
    }
    db.save_chat_summary("c1", 35, "Old summary including u2").unwrap();

    let prepare = |id, text| Revision::prepare(db.list_messages("c1").unwrap(), Some(id), text, Some("a2"));
    assert!(prepare("a1", Some("no")).is_err());
    assert!(prepare("u1", None).is_err());
    let edit = prepare("u2", Some("Second prompt v2")).unwrap();
    let regen = prepare("a1", None).unwrap();
    assert_eq!(regen.rows.len(), 1);
    assert_eq!(edit.rows[2].content, "Second prompt v2");
    assert_eq!(db.list_messages("c1").unwrap().len(), 4);
    let mut answer = ChatMessageRecord { id:"a1".into(), chat_id:"c1".into(), role:"assistant".into(), content:"Updated".into(), model_id:None, created_at_ms:50 };
    assert!(db.commit_revision(&edit,&answer).is_err()); // duplicate ID rolls back the entire change
    assert_eq!(db.list_messages("c1").unwrap()[2].content,"Second prompt");
    assert!(db.chat_summary("c1").unwrap().is_some());
    answer.id="new".into();
    db.commit_revision(&edit,&answer).unwrap();
    assert!(db.commit_revision(&regen,&answer).is_err());
    let rows = db.list_messages("c1").unwrap();
    assert_eq!(rows[2].content,"Second prompt v2");
    assert_eq!(rows[3].content,"Updated");
    assert_ne!(rows[2].id, "u2");
    let view = db.visible_messages("c1").unwrap();
    assert_eq!((view[2].branch_index, view[2].branch_count), (2,2));
    assert!(db.switch_branch("c1", &rows[2].id, -1, "a2").is_err());
    assert!(db.switch_branch("c1", &rows[2].id, 1, "new").is_err());
    let original = db.switch_branch("c1", &rows[2].id, -1, "new").unwrap();
    assert_eq!(original[3].message.id,"a2");
    assert!(db.search("Updated",10).unwrap().is_empty());
    answer.id = "other-model".into();
    answer.model_id = Some("other".into());
    db.commit_revision(&regen,&answer).unwrap();
    let split = db.visible_messages("c1").unwrap();
    assert_eq!(split.len(), 2);
    assert_eq!(split[1].branch_index, 2);
    assert_eq!(split[1].message.model_id.as_deref(),Some("other"));
    assert!(db.switch_branch("c1","u2",1,"other-model").is_err());
    let restored = db.switch_branch("c1","other-model",-1,"other-model").unwrap();
    assert_eq!(restored[3].message.id,"a2");
    let edited = db.switch_branch("c1","u2",1,"a2").unwrap();
    assert_eq!(edited[3].message.id,"new");
    db.switch_branch("c1","a1",1,"new").unwrap();
    db.switch_branch("c1","other-model",-1,"other-model").unwrap();
    assert_eq!(db.list_messages("c1").unwrap(),rows);
    assert!(db.chat_summary("c1").unwrap().is_none());
}


pub struct Revision {
    fork: usize,
    original: Vec<ChatMessageRecord>,
    pub rows: Vec<ChatMessageRecord>,
}

impl Revision {
    pub fn prepare(original: Vec<ChatMessageRecord>, target: Option<&str>, new_text: Option<&str>, last: Option<&str>) -> Result<Self> {
        anyhow::ensure!(last.is_none() || original.last().map(|m| m.id.as_str()) == last, "История уже изменилась");
        let i = match target {
            Some(id) => original.iter().position(|m| m.id == id),
            None => original.iter().rposition(|m| m.role == "user"),
        }.ok_or_else(|| anyhow::anyhow!("Сообщение не найдено"))?;
        let end = if let Some(text) = new_text {
            anyhow::ensure!(target.is_some() && original[i].role == "user" && !text.trim().is_empty(), "Можно изменить только запрос пользователя");
            i
        } else if target.is_some() {
            anyhow::ensure!(original[i].role == "assistant", "Выберите ответ модели");
            original[..i].iter().rposition(|m| m.role == "user").ok_or_else(|| anyhow::anyhow!("Нет исходного запроса"))?
        } else { i };
        let mut rows = original[..=end].to_vec();
        let fork = if let Some(text) = new_text {
            rows[end].content = text.into();
            rows[end].id = uuid::Uuid::new_v4().to_string();
            end
        } else if target.is_some() { i } else { end + 1 };
        Ok(Self { original, rows, fork })
    }
}
