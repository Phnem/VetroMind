//! Repeatable Scenario Detector (Stage 11: `docs/roadmap/11-apps.md`).
//!
//! Tracks secret-scrubbed normalized execution traces within a project:
//! - Ignores cancelled, failed, confidential (secret-bearing), and ambiguous runs.
//! - After >= 2 successful repeats with matching `(input_kind, tool_sequence, output_keys)`,
//!   surfaces a "Сохранить как инструмент" suggestion explaining inputs, outputs, and permissions.

use crate::{db::Database, trust::sanitize::scan_text};
use anyhow::Result;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScenarioTraceInput {
    pub project_id: String,
    pub input_kind: String, // e.g. "structured_report" | "log" | "receipt"
    pub sample_input: String,
    pub tool_sequence: Vec<String>,
    pub output_keys: Vec<String>,
    pub succeeded: bool,
    pub cancelled: bool,
    pub ambiguous: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSaveSuggestion {
    pub signature: String,
    pub project_id: String,
    pub input_kind: String,
    pub tool_sequence: Vec<String>,
    pub output_keys: Vec<String>,
    pub repeat_count: usize,
    pub title: String,
    pub explanation: String,
}

pub fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS scenario_traces (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            signature TEXT NOT NULL,
            input_kind TEXT NOT NULL,
            tool_sequence_json TEXT NOT NULL,
            output_keys_json TEXT NOT NULL,
            created_at_ms INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_scenario_traces_proj_sig
            ON scenario_traces(project_id, signature);
        "#,
    )?;
    Ok(())
}

pub fn normalized_signature(input_kind: &str, tool_sequence: &[String], output_keys: &[String]) -> String {
    let mut keys: Vec<String> = output_keys.iter().map(|k| k.trim().to_ascii_lowercase()).collect();
    keys.sort();
    keys.dedup();
    let seq: Vec<String> = tool_sequence.iter().map(|t| t.trim().to_ascii_lowercase()).collect();
    let payload = format!(
        "{}|{}|{}",
        input_kind.trim().to_ascii_lowercase(),
        seq.join("->"),
        keys.join(",")
    );
    hex::encode(Sha256::digest(payload.as_bytes()))[..24].to_owned()
}

/// Records an execution trace if clean, successful, non-cancelled, non-ambiguous, and secret-free.
/// Returns `Some(ToolSaveSuggestion)` once the scenario has succeeded >= 2 times in this project!
pub fn record_trace_and_check_suggestion(
    db: &Database,
    trace: &ScenarioTraceInput,
    now_ms: i64,
) -> Result<Option<ToolSaveSuggestion>> {
    // Strictly ignore cancelled, failed, ambiguous, or secret-bearing runs!
    if !trace.succeeded || trace.cancelled || trace.ambiguous {
        return Ok(None);
    }
    if !scan_text(&trace.sample_input, 0, &[]).is_empty() {
        return Ok(None);
    }
    if trace.tool_sequence.is_empty() || trace.output_keys.is_empty() {
        return Ok(None);
    }

    let sig = normalized_signature(&trace.input_kind, &trace.tool_sequence, &trace.output_keys);
    let seq_json = serde_json::to_string(&trace.tool_sequence)?;
    let keys_json = serde_json::to_string(&trace.output_keys)?;
    let id = uuid::Uuid::new_v4().to_string();

    let count: usize = db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO scenario_traces(id, project_id, signature, input_kind, tool_sequence_json, output_keys_json, created_at_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![id, trace.project_id, sig, trace.input_kind, seq_json, keys_json, now_ms],
        )?;
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM scenario_traces WHERE project_id=?1 AND signature=?2",
            params![trace.project_id, sig],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    })?;

    if count < 2 {
        return Ok(None);
    }

    Ok(Some(ToolSaveSuggestion {
        signature: sig,
        project_id: trace.project_id.clone(),
        input_kind: trace.input_kind.clone(),
        tool_sequence: trace.tool_sequence.clone(),
        output_keys: trace.output_keys.clone(),
        repeat_count: count,
        title: "Сохранить как инструмент".into(),
        explanation: format!(
            "Сценарий для «{}» успешно повторился {} раз(а). Вход: текст ({}), выход: [{}]. Права по умолчанию: только выбранный ввод (без сети, shell, записи на диск и секретов).",
            trace.input_kind,
            count,
            trace.input_kind,
            trace.output_keys.join(", ")
        ),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_tool_only_after_two_clean_repeats_and_ignores_failed_cancelled_secret_or_ambiguous() {
        let db = Database::in_memory().unwrap();
        let t0 = 1_800_000_000_000i64;
        let base = ScenarioTraceInput {
            project_id: "proj-1".into(),
            input_kind: "structured_report".into(),
            sample_input: "Total: 1 250,50 USD\nStatus: OK".into(),
            tool_sequence: vec!["read_file".into(), "extract_fields".into()],
            output_keys: vec!["total".into(), "status".into()],
            succeeded: true,
            cancelled: false,
            ambiguous: false,
        };

        // Failed / cancelled / ambiguous / secret runs are ignored!
        let mut failed = base.clone();
        failed.succeeded = false;
        assert!(record_trace_and_check_suggestion(&db, &failed, t0).unwrap().is_none());

        let mut cancelled = base.clone();
        cancelled.cancelled = true;
        assert!(record_trace_and_check_suggestion(&db, &cancelled, t0).unwrap().is_none());

        let mut secret = base.clone();
        secret.sample_input = "API=sk-ant-api03-1234567890abcdefghijklmnop".into();
        assert!(record_trace_and_check_suggestion(&db, &secret, t0).unwrap().is_none());

        // 1st clean run -> None; 2nd clean run -> ToolSaveSuggestion!
        assert!(record_trace_and_check_suggestion(&db, &base, t0 + 1000).unwrap().is_none());
        let sug = record_trace_and_check_suggestion(&db, &base, t0 + 2000).unwrap().unwrap();
        assert_eq!(sug.repeat_count, 2);
        assert_eq!(sug.title, "Сохранить как инструмент");
    }
}
