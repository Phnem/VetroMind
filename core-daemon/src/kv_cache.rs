//! Prompt Caching / KV-cache snapshots — сохранение и мгновенное восстановление
//! разогретого состояния контекста llama.cpp (`--slot-save-path`, `/slots/0?action=save|restore`).

use anyhow::{bail, ensure, Context, Result};
use reqwest::Client;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KvSnapshotRecord {
    pub id: String,
    pub name: String,
    pub model_id: String,
    pub chat_id: Option<String>,
    pub filename: String,
    pub token_count: u64,
    pub size_bytes: u64,
    pub created_at_ms: i64,
}

pub fn init_kv_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS kv_snapshots (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            model_id TEXT NOT NULL,
            chat_id TEXT,
            filename TEXT NOT NULL,
            token_count INTEGER NOT NULL DEFAULT 0,
            size_bytes INTEGER NOT NULL DEFAULT 0,
            created_at_ms INTEGER NOT NULL
        );
        "#,
    )?;
    Ok(())
}

pub fn list_snapshots(conn: &Connection) -> Result<Vec<KvSnapshotRecord>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, model_id, chat_id, filename, token_count, size_bytes, created_at_ms
         FROM kv_snapshots ORDER BY created_at_ms DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(KvSnapshotRecord {
            id: r.get(0)?,
            name: r.get(1)?,
            model_id: r.get(2)?,
            chat_id: r.get(3)?,
            filename: r.get(4)?,
            token_count: r.get::<_, i64>(5)? as u64,
            size_bytes: r.get::<_, i64>(6)? as u64,
            created_at_ms: r.get(7)?,
        })
    })?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

pub fn insert_snapshot(conn: &Connection, s: &KvSnapshotRecord) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO kv_snapshots (
            id, name, model_id, chat_id, filename, token_count, size_bytes, created_at_ms
         ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            s.id,
            s.name,
            s.model_id,
            s.chat_id,
            s.filename,
            s.token_count as i64,
            s.size_bytes as i64,
            s.created_at_ms,
        ],
    )?;
    Ok(())
}

pub fn delete_snapshot(conn: &Connection, kv_dir: &Path, id: &str) -> Result<bool> {
    let rec = list_snapshots(conn)?.into_iter().find(|s| s.id == id);
    let Some(snap) = rec else {
        return Ok(false);
    };
    conn.execute("DELETE FROM kv_snapshots WHERE id = ?1", params![id])?;
    let file_path = kv_dir.join(&snap.filename);
    if file_path.is_file() {
        let _ = std::fs::remove_file(file_path);
    }
    Ok(true)
}

/// Сохраняет разогретый KV-кэш слота 0 запущенной `llama-server` на диск.
pub async fn save_slot_snapshot(
    http: &Client,
    endpoint_url: &str,
    kv_dir: &Path,
    model_id: &str,
    chat_id: Option<String>,
    name: &str,
) -> Result<KvSnapshotRecord> {
    std::fs::create_dir_all(kv_dir)?;
    let id = Uuid::new_v4().to_string();
    let filename = format!("kv-{}.bin", id.replace('-', ""));
    let url = format!("{}/slots/0?action=save", endpoint_url.trim_end_matches('/'));

    let resp = http
        .post(&url)
        .json(&json!({ "filename": filename }))
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .context("Не удалось обратиться к llama-server для сохранения KV-снимка")?;
    ensure!(
        resp.status().is_success(),
        "llama-server отклонил сохранение KV-снимка (HTTP {}). Убедитесь, что модель запущена с включённым Prompt Caching.",
        resp.status().as_u16()
    );
    let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
    let token_count = body["n_saved"]
        .as_u64()
        .or_else(|| body["tokens_saved"].as_u64())
        .unwrap_or(0);
    let disk_size = std::fs::metadata(kv_dir.join(&filename))
        .map(|m| m.len())
        .ok()
        .or_else(|| body["n_written"].as_u64())
        .unwrap_or(0);

    Ok(KvSnapshotRecord {
        id,
        name: if name.trim().is_empty() {
            "Снимок контекста".into()
        } else {
            name.trim().to_string()
        },
        model_id: model_id.to_string(),
        chat_id,
        filename,
        token_count,
        size_bytes: disk_size,
        created_at_ms: chrono::Utc::now().timestamp_millis(),
    })
}

/// Восстанавливает ранее сохранённый KV-снимок в слот 0 активной `llama-server`.
pub async fn restore_slot_snapshot(
    http: &Client,
    endpoint_url: &str,
    snap: &KvSnapshotRecord,
) -> Result<Value> {
    if snap.filename.contains('/') || snap.filename.contains('\\') || snap.filename.contains("..") {
        bail!("Недопустимое имя файла KV-снимка");
    }
    let url = format!("{}/slots/0?action=restore", endpoint_url.trim_end_matches('/'));
    let resp = http
        .post(&url)
        .json(&json!({ "filename": snap.filename }))
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .context("Не удалось обратиться к llama-server для восстановления KV-снимка")?;
    ensure!(
        resp.status().is_success(),
        "llama-server отклонил восстановление KV-снимка (HTTP {})",
        resp.status().as_u16()
    );
    let body: Value = resp.json().await.unwrap_or_else(|_| json!({"restored": true}));
    Ok(json!({
        "restored": true,
        "snapshot_id": snap.id,
        "name": snap.name,
        "n_restored": body["n_restored"].as_u64().unwrap_or(snap.token_count),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::Query, routing::post, Json, Router};
    use std::collections::HashMap;

    #[tokio::test]
    async fn saves_and_restores_kv_snapshot_against_llama_slots_api() {
        let dir = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());

        let app = Router::new().route(
            "/slots/0",
            post(|Query(q): Query<HashMap<String, String>>, Json(body): Json<Value>| async move {
                let action = q.get("action").map(String::as_str).unwrap_or("");
                let file = body["filename"].as_str().unwrap_or("");
                assert!(file.starts_with("kv-") && file.ends_with(".bin"));
                if action == "save" {
                    Json(json!({"n_saved": 2048, "n_written": 16_777_216}))
                } else {
                    Json(json!({"n_restored": 2048}))
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let conn = Connection::open_in_memory().unwrap();
        init_kv_schema(&conn).unwrap();

        let http = Client::new();
        let snap = save_slot_snapshot(&http, &base, dir.path(), "m1", Some("c1".into()), "System Prompt")
            .await
            .unwrap();
        assert_eq!(snap.token_count, 2048);
        insert_snapshot(&conn, &snap).unwrap();
        assert_eq!(list_snapshots(&conn).unwrap().len(), 1);

        let restored = restore_slot_snapshot(&http, &base, &snap).await.unwrap();
        assert_eq!(restored["restored"], true);
        assert_eq!(restored["n_restored"], 2048);

        assert!(delete_snapshot(&conn, dir.path(), &snap.id).unwrap());
        server.abort();
    }
}
