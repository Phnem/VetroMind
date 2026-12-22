//! Sandboxed Deterministic Mini-App Runtime, Manifest Validator, A2UI Cards, and Catalog Lifecycle
//! (Stage 11: `docs/roadmap/11-apps.md`).
//!
//! Guarantees:
//! - Zero LLM calls (`llm_calls == 0`) on successful deterministic runs; works completely offline
//!   even when every local/cloud model is stopped.
//! - Zero network, zero env vars, zero shell, zero secrets, zero filesystem writes by default.
//! - Bounded input bytes, output bytes, instruction steps, and runtime duration.
//! - Declarative native A2UI card schema strictly forbids executable code / scripts / JS URLs.
//! - Full validation against original + independent holdout test vectors before publishing.
//! - Versioned catalog with rollback, disable/enable, delete, and slash-command binding.
//! - On unknown/unparseable input format, returns structured `FallbackSuggested` with Stage 7 cost
//!   estimate without modifying the working app version.

use crate::{db::Database, trust::sanitize::scan_text};
use anyhow::{anyhow, bail, ensure, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::time::Instant;

pub const MAX_INPUT_BYTES: usize = 512 * 1024;
pub const MAX_OUTPUT_BYTES: usize = 256 * 1024;
pub const MAX_PROGRAM_STEPS: usize = 64;
pub const MAX_ROWS_PROCESSED: usize = 10_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MiniAppPermissions {
    #[serde(default)]
    pub allow_network: bool,
    #[serde(default)]
    pub allow_fs_write: bool,
    #[serde(default)]
    pub allow_shell: bool,
    #[serde(default)]
    pub allow_secrets: bool,
    /// Optional declared side-effect action routed strictly through Stage 8 signed broker.
    #[serde(default)]
    pub brokered_action: Option<String>,
}

impl Default for MiniAppPermissions {
    fn default() -> Self {
        Self {
            allow_network: false,
            allow_fs_write: false,
            allow_shell: false,
            allow_secrets: false,
            brokered_action: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonFieldSchema {
    pub name: String,
    /// "string" | "number" | "integer" | "boolean" | "array"
    pub field_type: String,
    #[serde(default = "default_true")]
    pub required: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimpleJsonSchema {
    #[serde(default)]
    pub fields: Vec<JsonFieldSchema>,
}

/// Safe, bounded declarative transformation instructions (zero arbitrary code execution).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum MiniAppStep {
    /// Extracts value after `prefix` (case-insensitive) from matching line into `target`.
    ExtractAfterPrefix {
        prefix: String,
        target: String,
        #[serde(default)]
        as_number: bool,
        #[serde(default)]
        required: bool,
    },
    /// Parses delimited rows (CSV/TSV/pipe) with header line into an array of objects under `target`.
    ParseTable {
        delimiter: String,
        target: String,
        #[serde(default)]
        numeric_columns: Vec<String>,
    },
    /// Aggregates a numeric column from an array field (`sum` | `count` | `min` | `max`).
    AggregateColumn {
        source_array: String,
        column: String,
        func: String,
        target: String,
    },
    /// Counts lines containing `needle` (case-insensitive) into integer `target`.
    CountMatchingLines {
        needle: String,
        target: String,
    },
    /// Sets a constant metadata field.
    SetConst {
        target: String,
        value: Value,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct A2UiFieldSpec {
    pub label: String,
    pub field_key: String,
    #[serde(default)]
    pub unit: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct A2UiCardSpec {
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub fields: Vec<A2UiFieldSpec>,
    #[serde(default)]
    pub table_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MiniAppTestVector {
    pub name: String,
    pub input_text: String,
    pub expected_output: Value,
    #[serde(default)]
    pub is_holdout: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MiniAppManifest {
    pub app_id: String,
    pub version: u32,
    pub project_id: String,
    pub slash_command: String, // e.g. "parse-report"
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub permissions: MiniAppPermissions,
    pub input_schema: SimpleJsonSchema,
    pub output_schema: SimpleJsonSchema,
    pub steps: Vec<MiniAppStep>,
    pub a2ui_card: A2UiCardSpec,
    #[serde(default)]
    pub test_vectors: Vec<MiniAppTestVector>,
}

impl MiniAppManifest {
    pub fn content_hash(&self) -> Result<String> {
        let bytes = serde_json::to_vec(self)?;
        Ok(hex::encode(Sha256::digest(&bytes)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VectorCheckResult {
    pub name: String,
    pub is_holdout: bool,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationReport {
    pub passed: bool,
    pub manifest_sha256: String,
    pub vector_results: Vec<VectorCheckResult>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderedA2UiCard {
    pub title: String,
    pub subtitle: Option<String>,
    pub fields: Vec<(String, String)>,
    pub table_rows: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FallbackProposal {
    pub reason: String,
    pub estimated_prompt_tokens: u64,
    pub estimated_cost_micros: i64,
    pub currency: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MiniAppRunOutput {
    pub app_id: String,
    pub version: u32,
    pub status: String, // "ok" | "fallback_suggested"
    pub llm_calls: u32, // ALWAYS 0 for deterministic runs!
    pub duration_ms: u64,
    pub output: Option<Value>,
    pub a2ui: Option<RenderedA2UiCard>,
    pub fallback: Option<FallbackProposal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishedMiniApp {
    pub app_id: String,
    pub project_id: String,
    pub active_version: u32,
    pub slash_command: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub manifest_sha256: String,
    pub manifest: MiniAppManifest,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

pub fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS mini_apps (
            app_id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            active_version INTEGER NOT NULL,
            slash_command TEXT NOT NULL,
            name TEXT NOT NULL,
            description TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 1,
            created_at_ms INTEGER NOT NULL,
            updated_at_ms INTEGER NOT NULL,
            UNIQUE(project_id, slash_command)
        );

        CREATE TABLE IF NOT EXISTS mini_app_versions (
            app_id TEXT NOT NULL REFERENCES mini_apps(app_id) ON DELETE CASCADE,
            version INTEGER NOT NULL,
            manifest_json TEXT NOT NULL,
            manifest_sha256 TEXT NOT NULL,
            created_at_ms INTEGER NOT NULL,
            PRIMARY KEY (app_id, version)
        );
        "#,
    )?;
    Ok(())
}

/// Locale-aware number parser supporting spaces, non-breaking spaces, comma decimals (`1 234,56`,
/// `0,500`, `-0,125`), currency suffixes (`1 250,50 USD`, `$42.10`, `99,90 ₽`), and US formatting (`1,234.56`).
pub fn parse_localized_number(raw: &str) -> Result<f64> {
    let chars: Vec<char> = raw.chars().collect();
    let had_space_group = chars.windows(3).any(|w| {
        w[0].is_ascii_digit()
            && matches!(w[1], ' ' | '\u{00A0}' | '\u{202F}' | '\'')
            && w[2].is_ascii_digit()
    });
    let mut cleaned = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_digit() || matches!(ch, '-' | '+' | '.' | ',') {
            cleaned.push(ch);
        }
    }
    ensure!(!cleaned.is_empty(), "Число не найдено в «{raw}»");
    let normalized = match (cleaned.rfind(','), cleaned.rfind('.')) {
        (Some(c), Some(d)) if c > d => cleaned.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => cleaned.replace(',', ""),
        (Some(c), None) => {
            let comma_count = cleaned.matches(',').count();
            let after = cleaned.len() - c - 1;
            let before = cleaned[..c].trim_start_matches(['+', '-']);
            if comma_count > 1 {
                // Multiple commas (`1,234,567`) -> always thousands separators
                cleaned.replace(',', "")
            } else if had_space_group || before.is_empty() || before == "0" || after != 3 {
                // `1 234,500`, `0,500`, `-0,125`, `1250,50` -> always decimal comma!
                cleaned.replace(',', ".")
            } else {
                // Single comma, 1..digits non-zero integer part, no space grouping, exact 3 trailing digits (`1,000`)
                cleaned.replace(',', "")
            }
        }
        (None, _) => cleaned,
    };
    let val: f64 = normalized
        .parse()
        .map_err(|_| anyhow!("Некорректное число «{raw}»"))?;
    ensure!(val.is_finite(), "Число не конечно");
    // Round tiny floating noise to 6 decimals for deterministic comparisons.
    Ok((val * 1_000_000.0).round() / 1_000_000.0)
}

/// Unicode-aware case-insensitive prefix stripper (panic-free even when lowercasing changes UTF-8 byte length).
fn strip_prefix_unicode_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let mut s_chars = s.char_indices();
    for p_ch in prefix.chars() {
        let (_, s_ch) = s_chars.next()?;
        if !s_ch.to_lowercase().eq(p_ch.to_lowercase()) {
            return None;
        }
    }
    let rest_offset = s_chars.next().map_or(s.len(), |(idx, _)| idx);
    Some(&s[rest_offset..])
}

fn validate_a2ui_safe(spec: &A2UiCardSpec) -> Result<()> {
    let check = |s: &str| -> Result<()> {
        let low = s.to_ascii_lowercase();
        ensure!(
            !low.contains("<script") && !low.contains("javascript:") && !low.contains("eval(") && !low.contains("onerror="),
            "В декларативной карточке A2UI запрещён исполняемый код"
        );
        Ok(())
    };
    check(&spec.title)?;
    if let Some(ref sub) = spec.subtitle {
        check(sub)?;
    }
    if let Some(ref tk) = spec.table_key {
        check(tk)?;
    }
    for f in &spec.fields {
        check(&f.label)?;
        check(&f.field_key)?;
        if let Some(ref u) = f.unit {
            check(u)?;
        }
    }
    Ok(())
}

fn validate_input_schema(schema: &SimpleJsonSchema, input_text: &str) -> Result<()> {
    ensure!(
        !input_text.contains('\0'),
        "Двоичные данные с NUL-байтом не допускаются для текстового мини-приложения"
    );
    let trimmed = input_text.trim();
    if schema.fields.iter().any(|f| f.required) {
        ensure!(!trimmed.is_empty(), "Пустой вход при наличии обязательных полей схемы");
    }
    if trimmed.starts_with('{') {
        if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(trimmed) {
            validate_output_schema(schema, &obj)?;
        }
    }
    Ok(())
}

fn validate_output_schema(schema: &SimpleJsonSchema, out: &Map<String, Value>) -> Result<()> {
    for f in &schema.fields {
        let Some(v) = out.get(&f.name) else {
            if f.required {
                bail!("В результате отсутствует обязательное поле «{}»", f.name);
            }
            continue;
        };
        let ok = match f.field_type.as_str() {
            "string" => v.is_string(),
            "number" => v.is_number(),
            "integer" => v.is_i64() || v.is_u64(),
            "boolean" => v.is_boolean(),
            "array" => v.is_array(),
            _ => true,
        };
        ensure!(
            ok,
            "Поле «{}» имеет неверный тип (ожидался {})",
            f.name,
            f.field_type
        );
    }
    Ok(())
}

fn run_pipeline_raw(manifest: &MiniAppManifest, input_text: &str) -> Result<Map<String, Value>> {
    ensure!(
        input_text.len() <= MAX_INPUT_BYTES,
        "Вход превышает лимит мини-приложения ({MAX_INPUT_BYTES} байт)"
    );
    validate_input_schema(&manifest.input_schema, input_text)?;
    ensure!(
        !manifest.steps.is_empty() && manifest.steps.len() <= MAX_PROGRAM_STEPS,
        "Число шагов программы должно быть от 1 до {MAX_PROGRAM_STEPS}"
    );
    ensure!(
        !manifest.permissions.allow_network
            && !manifest.permissions.allow_fs_write
            && !manifest.permissions.allow_shell
            && !manifest.permissions.allow_secrets,
        "Песочница мини-приложения запрещает сеть, запись на диск, shell и прямой доступ к секретам"
    );

    let mut out = Map::new();
    let lines: Vec<&str> = input_text.lines().take(MAX_ROWS_PROCESSED).collect();

    for step in &manifest.steps {
        match step {
            MiniAppStep::ExtractAfterPrefix {
                prefix,
                target,
                as_number,
                required,
            } => {
                let found = lines.iter().find_map(|line| {
                    let trimmed = line.trim();
                    strip_prefix_unicode_ci(trimmed, prefix).map(|rest| rest.trim().to_owned())
                });
                match found {
                    Some(val) if !val.is_empty() => {
                        if *as_number {
                            let n = parse_localized_number(&val)?;
                            out.insert(target.clone(), json!(n));
                        } else {
                            out.insert(target.clone(), json!(val));
                        }
                    }
                    _ => {
                        if *required {
                            bail!("Не найдено обязательное поле с префиксом «{prefix}»");
                        }
                    }
                }
            }
            MiniAppStep::ParseTable {
                delimiter,
                target,
                numeric_columns,
            } => {
                ensure!(!delimiter.is_empty(), "Пустой разделитель таблицы");
                let table_lines: Vec<&str> = lines
                    .iter()
                    .copied()
                    .filter(|l| l.contains(delimiter.as_str()))
                    .collect();
                ensure!(table_lines.len() >= 2, "Таблица с разделителем «{delimiter}» не найдена");
                let headers: Vec<String> = table_lines[0]
                    .split(delimiter.as_str())
                    .map(|h| h.trim().to_owned())
                    .collect();
                let mut rows = Vec::new();
                for line in &table_lines[1..] {
                    let cells: Vec<&str> = line.split(delimiter.as_str()).map(str::trim).collect();
                    if cells.len() != headers.len() {
                        continue;
                    }
                    let mut row_obj = Map::new();
                    for (col, cell) in headers.iter().zip(cells.iter()) {
                        let col_low = col.to_lowercase();
                        if numeric_columns.iter().any(|nc| nc.to_lowercase() == col_low) {
                            let n = parse_localized_number(cell)?;
                            row_obj.insert(col.clone(), json!(n));
                        } else {
                            row_obj.insert(col.clone(), json!(*cell));
                        }
                    }
                    rows.push(Value::Object(row_obj));
                }
                out.insert(target.clone(), Value::Array(rows));
            }
            MiniAppStep::AggregateColumn {
                source_array,
                column,
                func,
                target,
            } => {
                let arr = out
                    .get(source_array)
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("Массив «{source_array}» не найден"))?;
                let nums: Vec<f64> = arr
                    .iter()
                    .filter_map(|row| row.get(column).and_then(Value::as_f64))
                    .collect();
                let res = match func.as_str() {
                    "sum" => (nums.iter().sum::<f64>() * 1_000_000.0).round() / 1_000_000.0,
                    "count" => nums.len() as f64,
                    "min" => nums.iter().copied().fold(f64::INFINITY, f64::min),
                    "max" => nums.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                    other => bail!("Неизвестная агрегация: {other}"),
                };
                ensure!(res.is_finite(), "Пустая выборка для агрегации {func}({column})");
                if func == "count" {
                    out.insert(target.clone(), json!(nums.len() as i64));
                } else {
                    out.insert(target.clone(), json!(res));
                }
            }
            MiniAppStep::CountMatchingLines { needle, target } => {
                let low = needle.to_lowercase();
                let count = lines
                    .iter()
                    .filter(|l| l.to_lowercase().contains(&low))
                    .count();
                out.insert(target.clone(), json!(count as i64));
            }
            MiniAppStep::SetConst { target, value } => {
                out.insert(target.clone(), value.clone());
            }
        }
    }

    let serialized_len = serde_json::to_vec(&out)?.len();
    ensure!(
        serialized_len <= MAX_OUTPUT_BYTES,
        "Размер результата превышает лимит ({MAX_OUTPUT_BYTES} байт)"
    );
    validate_output_schema(&manifest.output_schema, &out)?;
    Ok(out)
}

fn render_a2ui(spec: &A2UiCardSpec, data: &Map<String, Value>) -> RenderedA2UiCard {
    let fields = spec
        .fields
        .iter()
        .map(|f| {
            let raw = match data.get(&f.field_key) {
                Some(Value::String(s)) => s.clone(),
                Some(v) => v.to_string(),
                None => "—".into(),
            };
            let formatted = match &f.unit {
                Some(u) if !u.is_empty() && raw != "—" => format!("{raw} {u}"),
                _ => raw,
            };
            let (clean_val, _) = crate::trust::sanitize::SanitizedText::from_untrusted(&formatted);
            (f.label.clone(), clean_val.into_string())
        })
        .collect();
    let table_rows = spec
        .table_key
        .as_deref()
        .and_then(|k| data.get(k))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    RenderedA2UiCard {
        title: spec.title.clone(),
        subtitle: spec.subtitle.clone(),
        fields,
        table_rows,
    }
}

/// Validates manifest structure, permissions, A2UI safety, and EVERY test vector (including holdout).
pub fn validate_manifest(manifest: &MiniAppManifest) -> Result<ValidationReport> {
    let mut errors = Vec::new();
    let mut vector_results = Vec::new();

    if manifest.app_id.trim().is_empty() || manifest.slash_command.trim().is_empty() {
        errors.push("Укажите app_id и slash_command".into());
    }
    if !manifest
        .slash_command
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        errors.push("slash_command может содержать только латиницу, цифры, '-' и '_'".into());
    }
    if let Err(e) = validate_a2ui_safe(&manifest.a2ui_card) {
        errors.push(e.to_string());
    }
    if manifest.permissions.allow_network
        || manifest.permissions.allow_fs_write
        || manifest.permissions.allow_shell
        || manifest.permissions.allow_secrets
    {
        errors.push("По умолчанию мини-приложению запрещены сеть, запись на диск, shell и секреты".into());
    }
    if manifest.test_vectors.is_empty() {
        errors.push("Необходим хотя бы один тестовый вектор для проверки мини-приложения".into());
    }

    for vec in &manifest.test_vectors {
        match run_pipeline_raw(manifest, &vec.input_text) {
            Ok(actual_map) => {
                let actual = Value::Object(actual_map);
                if actual == vec.expected_output {
                    vector_results.push(VectorCheckResult {
                        name: vec.name.clone(),
                        is_holdout: vec.is_holdout,
                        passed: true,
                        detail: "Совпадение с эталоном".into(),
                    });
                } else {
                    errors.push(format!("Расхождение на тесте «{}»", vec.name));
                    vector_results.push(VectorCheckResult {
                        name: vec.name.clone(),
                        is_holdout: vec.is_holdout,
                        passed: false,
                        detail: format!("Ожидалось {}, получено {}", vec.expected_output, actual),
                    });
                }
            }
            Err(e) => {
                errors.push(format!("Ошибка на тесте «{}»: {e}", vec.name));
                vector_results.push(VectorCheckResult {
                    name: vec.name.clone(),
                    is_holdout: vec.is_holdout,
                    passed: false,
                    detail: e.to_string(),
                });
            }
        }
    }

    let manifest_sha256 = manifest.content_hash()?;
    Ok(ValidationReport {
        passed: errors.is_empty(),
        manifest_sha256,
        vector_results,
        errors,
    })
}

/// Publishes a validated mini-app version into the project catalog after explicit consent.
/// Changing code or permissions requires a strictly newer `version`.
pub fn publish_mini_app(
    db: &Database,
    manifest: &MiniAppManifest,
    user_consented: bool,
    now_ms: i64,
) -> Result<(PublishedMiniApp, ValidationReport)> {
    ensure!(user_consented, "Публикация мини-приложения требует явного согласия пользователя");
    let report = validate_manifest(manifest)?;
    ensure!(
        report.passed,
        "Мини-приложение не прошло проверку тестовых векторов: {}",
        report.errors.join("; ")
    );
    let mjson = serde_json::to_string(manifest)?;
    let sha = report.manifest_sha256.clone();

    db.with_conn_mut(|conn| {
        let tx = conn.transaction()?;
        let existing: Option<(String, u32, String)> = tx
            .query_row(
                "SELECT m.project_id, m.active_version, v.manifest_sha256
                 FROM mini_apps m JOIN mini_app_versions v
                   ON m.app_id=v.app_id AND m.active_version=v.version
                 WHERE m.app_id=?1",
                [&manifest.app_id],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u32, r.get(2)?)),
            )
            .optional()?;
        if let Some((owner_proj, active_ver, active_sha)) = existing {
            ensure!(
                owner_proj == manifest.project_id,
                "Мини-приложение «{}» принадлежит другому проекту",
                manifest.app_id
            );
            let max_ver: u32 = tx
                .query_row(
                    "SELECT COALESCE(MAX(version), 0) FROM mini_app_versions WHERE app_id=?1",
                    [&manifest.app_id],
                    |r| r.get::<_, i64>(0),
                )? as u32;
            let same_ver_sha: Option<String> = tx
                .query_row(
                    "SELECT manifest_sha256 FROM mini_app_versions WHERE app_id=?1 AND version=?2",
                    params![manifest.app_id, manifest.version as i64],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(existing_ver_sha) = same_ver_sha {
                ensure!(
                    existing_ver_sha == sha,
                    "Версия v{} уже существует с другим кодом/разрешениями (макс. версия v{max_ver}) — опубликуйте v{}",
                    manifest.version,
                    max_ver + 1
                );
            } else if active_sha != sha || manifest.version <= max_ver {
                ensure!(
                    manifest.version > max_ver.max(active_ver),
                    "Изменение кода или разрешений требует новой версии > v{} (передана v{})",
                    max_ver.max(active_ver),
                    manifest.version
                );
            }
            tx.execute(
                "UPDATE mini_apps SET active_version=?2, slash_command=?3, name=?4, description=?5, enabled=1, updated_at_ms=?6
                 WHERE app_id=?1",
                params![
                    manifest.app_id,
                    manifest.version as i64,
                    manifest.slash_command,
                    manifest.name,
                    manifest.description,
                    now_ms
                ],
            )?;
        } else {
            tx.execute(
                "INSERT INTO mini_apps(app_id, project_id, active_version, slash_command, name, description, enabled, created_at_ms, updated_at_ms)
                 VALUES (?1,?2,?3,?4,?5,?6,1,?7,?7)",
                params![
                    manifest.app_id,
                    manifest.project_id,
                    manifest.version as i64,
                    manifest.slash_command,
                    manifest.name,
                    manifest.description,
                    now_ms
                ],
            )?;
        }
        tx.execute(
            "INSERT OR IGNORE INTO mini_app_versions(app_id, version, manifest_json, manifest_sha256, created_at_ms)
             VALUES (?1,?2,?3,?4,?5)",
            params![manifest.app_id, manifest.version as i64, mjson, sha, now_ms],
        )?;
        tx.commit()?;
        Ok(())
    })?;

    let published = get_mini_app(db, &manifest.app_id)?.ok_or_else(|| anyhow!("Не найдено после публикации"))?;
    Ok((published, report))
}

/// Runs a published mini-app deterministically with ZERO LLM calls (`llm_calls == 0`).
/// If the input format is unknown or unparseable, returns `fallback_suggested` with a Stage 7 cost
/// estimate for a one-off model call without touching the installed app version.
pub fn execute_mini_app(db: &Database, app_id: &str, input_text: &str) -> Result<MiniAppRunOutput> {
    let started = Instant::now();
    let app = get_mini_app(db, app_id)?.ok_or_else(|| anyhow!("Мини-приложение «{app_id}» не найдено"))?;
    ensure!(app.enabled, "Мини-приложение «{}» отключено", app.name);

    // Cheap integrity & secret check before execution.
    let actual_hash = app.manifest.content_hash()?;
    ensure!(
        actual_hash == app.manifest_sha256,
        "Хэш манифеста мини-приложения не совпал — запуск заблокирован"
    );
    ensure!(
        scan_text(input_text, 0, &[]).is_empty(),
        "Входные данные содержат неразрешённый секрет — запуск мини-приложения заблокирован"
    );

    match run_pipeline_raw(&app.manifest, input_text) {
        Ok(out_map) => {
            let a2ui = render_a2ui(&app.manifest.a2ui_card, &out_map);
            Ok(MiniAppRunOutput {
                app_id: app.app_id,
                version: app.active_version,
                status: "ok".into(),
                llm_calls: 0,
                duration_ms: started.elapsed().as_millis() as u64,
                output: Some(Value::Object(out_map)),
                a2ui: Some(a2ui),
                fallback: None,
            })
        }
        Err(reason) => {
            // Estimate one-off LLM fallback cost (Stage 7 micros: ~$0.002 per 1k tokens default baseline).
            let est_tokens = (input_text.len() as u64 / 3).saturating_add(256);
            let est_micros = ((est_tokens as i64) * 2).max(100);
            Ok(MiniAppRunOutput {
                app_id: app.app_id,
                version: app.active_version,
                status: "fallback_suggested".into(),
                llm_calls: 0,
                duration_ms: started.elapsed().as_millis() as u64,
                output: None,
                a2ui: None,
                fallback: Some(FallbackProposal {
                    reason: reason.to_string(),
                    estimated_prompt_tokens: est_tokens,
                    estimated_cost_micros: est_micros,
                    currency: "USD".into(),
                }),
            })
        }
    }
}

pub fn rollback_mini_app(db: &Database, app_id: &str, target_version: u32, now_ms: i64) -> Result<PublishedMiniApp> {
    db.with_conn(|conn| {
        let mjson: Option<String> = conn
            .query_row(
                "SELECT manifest_json FROM mini_app_versions WHERE app_id=?1 AND version=?2",
                params![app_id, target_version as i64],
                |r| r.get(0),
            )
            .optional()?;
        let Some(mjson) = mjson else {
            bail!("Версия v{target_version} мини-приложения не найдена");
        };
        let target_manifest: MiniAppManifest = serde_json::from_str(&mjson)?;
        conn.execute(
            "UPDATE mini_apps SET active_version=?2, slash_command=?3, name=?4, description=?5, updated_at_ms=?6 WHERE app_id=?1",
            params![
                app_id,
                target_version as i64,
                target_manifest.slash_command,
                target_manifest.name,
                target_manifest.description,
                now_ms
            ],
        )?;
        Ok(())
    })?;
    get_mini_app(db, app_id)?.ok_or_else(|| anyhow!("Мини-приложение не найдено"))
}

pub fn set_mini_app_enabled(db: &Database, app_id: &str, enabled: bool, now_ms: i64) -> Result<bool> {
    db.with_conn(|conn| {
        let changed = conn.execute(
            "UPDATE mini_apps SET enabled=?2, updated_at_ms=?3 WHERE app_id=?1",
            params![app_id, if enabled { 1 } else { 0 }, now_ms],
        )?;
        Ok(changed == 1)
    })
}

pub fn delete_mini_app(db: &Database, app_id: &str) -> Result<bool> {
    db.with_conn_mut(|conn| {
        let tx = conn.transaction()?;
        let _ = tx.execute("DELETE FROM mini_app_versions WHERE app_id=?1", [app_id])?;
        let changed = tx.execute("DELETE FROM mini_apps WHERE app_id=?1", [app_id])?;
        tx.commit()?;
        Ok(changed == 1)
    })
}

/// Finds an enabled mini-app in `project_id` matching `/slash_command` (case-insensitive).
pub fn find_enabled_by_slash(
    db: &Database,
    project_id: &str,
    slash_cmd: &str,
) -> Result<Option<PublishedMiniApp>> {
    let clean = slash_cmd.trim().trim_start_matches('/');
    if clean.is_empty() {
        return Ok(None);
    }
    let aid: Option<String> = db.with_conn(|conn| {
        Ok(conn
            .query_row(
                "SELECT app_id FROM mini_apps WHERE project_id=?1 AND LOWER(slash_command)=LOWER(?2) AND enabled=1",
                params![project_id, clean],
                |r| r.get(0),
            )
            .optional()?)
    })?;
    match aid {
        Some(id) => get_mini_app(db, &id),
        None => Ok(None),
    }
}

pub fn get_mini_app(db: &Database, app_id: &str) -> Result<Option<PublishedMiniApp>> {
    db.with_conn(|conn| {
        let row: Option<(String, String, i64, String, String, String, i64, String, String, i64, i64)> = conn
            .query_row(
                "SELECT m.app_id, m.project_id, m.active_version, m.slash_command, m.name, m.description, m.enabled, v.manifest_sha256, v.manifest_json, m.created_at_ms, m.updated_at_ms
                 FROM mini_apps m JOIN mini_app_versions v
                   ON m.app_id=v.app_id AND m.active_version=v.version
                 WHERE m.app_id=?1",
                [app_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                        r.get(10)?,
                    ))
                },
            )
            .optional()?;
        let Some((aid, pid, ver, cmd, name, desc, enabled, sha, mjson, created, updated)) = row else {
            return Ok(None);
        };
        let manifest: MiniAppManifest = serde_json::from_str(&mjson)?;
        Ok(Some(PublishedMiniApp {
            app_id: aid,
            project_id: pid,
            active_version: ver as u32,
            slash_command: cmd,
            name,
            description: desc,
            enabled: enabled != 0,
            manifest_sha256: sha,
            manifest,
            created_at_ms: created,
            updated_at_ms: updated,
        }))
    })
}

pub fn list_mini_apps(db: &Database, project_id: Option<&str>) -> Result<Vec<PublishedMiniApp>> {
    let ids: Vec<String> = db.with_conn(|conn| {
        let mut out = Vec::new();
        if let Some(pid) = project_id {
            let mut stmt = conn.prepare("SELECT app_id FROM mini_apps WHERE project_id=?1 ORDER BY updated_at_ms DESC")?;
            for r in stmt.query_map([pid], |r| r.get::<_, String>(0))? {
                out.push(r?);
            }
        } else {
            let mut stmt = conn.prepare("SELECT app_id FROM mini_apps ORDER BY updated_at_ms DESC")?;
            for r in stmt.query_map([], |r| r.get::<_, String>(0))? {
                out.push(r?);
            }
        }
        Ok(out)
    })?;
    let mut apps = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(app) = get_mini_app(db, &id)? {
            apps.push(app);
        }
    }
    Ok(apps)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_report_manifest(version: u32) -> MiniAppManifest {
        MiniAppManifest {
            app_id: "invoice-parser".into(),
            version,
            project_id: "proj-1".into(),
            slash_command: "parse-invoice".into(),
            name: "Разбор отчёта".into(),
            description: "Извлекает поставщика, сумму (с учётом локалей) и таблицу позиций без LLM".into(),
            permissions: MiniAppPermissions::default(),
            input_schema: SimpleJsonSchema { fields: vec![] },
            output_schema: SimpleJsonSchema {
                fields: vec![
                    JsonFieldSchema { name: "vendor".into(), field_type: "string".into(), required: true },
                    JsonFieldSchema { name: "total".into(), field_type: "number".into(), required: true },
                    JsonFieldSchema { name: "item_sum".into(), field_type: "number".into(), required: true },
                ],
            },
            steps: vec![
                MiniAppStep::ExtractAfterPrefix {
                    prefix: "Vendor:".into(),
                    target: "vendor".into(),
                    as_number: false,
                    required: true,
                },
                MiniAppStep::ExtractAfterPrefix {
                    prefix: "Total:".into(),
                    target: "total".into(),
                    as_number: true,
                    required: true,
                },
                MiniAppStep::ParseTable {
                    delimiter: "|".into(),
                    target: "items".into(),
                    numeric_columns: vec!["Amount".into()],
                },
                MiniAppStep::AggregateColumn {
                    source_array: "items".into(),
                    column: "Amount".into(),
                    func: "sum".into(),
                    target: "item_sum".into(),
                },
            ],
            a2ui_card: A2UiCardSpec {
                title: "Сводка отчёта".into(),
                subtitle: Some("Детерминированный разбор (0 токенов)".into()),
                fields: vec![
                    A2UiFieldSpec { label: "Поставщик".into(), field_key: "vendor".into(), unit: None },
                    A2UiFieldSpec { label: "Итого".into(), field_key: "total".into(), unit: Some("USD".into()) },
                ],
                table_key: Some("items".into()),
            },
            test_vectors: vec![
                MiniAppTestVector {
                    name: "us-locale".into(),
                    input_text: "Vendor: Acme Corp\nTotal: $1,250.50\nItem | Amount\nGPU | 1,000.00\nSSD | 250.50".into(),
                    expected_output: json!({
                        "vendor": "Acme Corp",
                        "total": 1250.5,
                        "items": [{"Item": "GPU", "Amount": 1000.0}, {"Item": "SSD", "Amount": 250.5}],
                        "item_sum": 1250.5
                    }),
                    is_holdout: false,
                },
                MiniAppTestVector {
                    name: "ru-locale-holdout".into(),
                    input_text: "Vendor: ООО Ветро\nTotal: 1 250,50 ₽\nItem | Amount\nA | 1 000,00\nB | 250,50".into(),
                    expected_output: json!({
                        "vendor": "ООО Ветро",
                        "total": 1250.5,
                        "items": [{"Item": "A", "Amount": 1000.0}, {"Item": "B", "Amount": 250.5}],
                        "item_sum": 1250.5
                    }),
                    is_holdout: true,
                },
            ],
        }
    }

    #[test]
    fn deterministic_zero_llm_execution_a2ui_safety_fallback_versioning_and_rollback() {
        let db = Database::in_memory().unwrap();
        let t0 = 1_800_000_000_000i64;
        let m1 = sample_report_manifest(1);

        // 1) Executable code in A2UI or network permission MUST fail validation!
        let mut xss = m1.clone();
        xss.a2ui_card.title = "<script>alert(1)</script>".into();
        assert!(!validate_manifest(&xss).unwrap().passed);

        let mut net = m1.clone();
        net.permissions.allow_network = true;
        assert!(!validate_manifest(&net).unwrap().passed);

        // 2) Publish v1 with consent (passes both US and RU locale holdout vectors!).
        let (pub1, rep1) = publish_mini_app(&db, &m1, true, t0).unwrap();
        assert!(rep1.passed);
        assert_eq!(pub1.active_version, 1);

        // 3) Run completely offline with ZERO LLM calls!
        let out = execute_mini_app(
            &db,
            "invoice-parser",
            "Vendor: TestLab\nTotal: 2 500,25 USD\nItem | Amount\nX | 2 500,25",
        )
        .unwrap();
        assert_eq!(out.status, "ok");
        assert_eq!(out.llm_calls, 0);
        assert_eq!(out.output.as_ref().unwrap()["total"], json!(2500.25));
        assert_eq!(out.a2ui.as_ref().unwrap().fields[0].1, "TestLab");

        // 4) Unknown/corrupted format suggests one-off LLM fallback with cost estimate, never breaks v1!
        let fb = execute_mini_app(&db, "invoice-parser", "random unstructured text without fields").unwrap();
        assert_eq!(fb.status, "fallback_suggested");
        assert_eq!(fb.llm_calls, 0);
        assert!(fb.fallback.unwrap().estimated_cost_micros > 0);

        // 5) Modifying manifest without bumping version MUST fail; bumping to v2 succeeds & rollback to v1 works!
        let mut m2_same_ver = m1.clone();
        m2_same_ver.description = "Updated v2".into();
        assert!(publish_mini_app(&db, &m2_same_ver, true, t0 + 1000).is_err());

        let mut m2 = m2_same_ver;
        m2.version = 2;
        let (pub2, _) = publish_mini_app(&db, &m2, true, t0 + 2000).unwrap();
        assert_eq!(pub2.active_version, 2);

        let rolled = rollback_mini_app(&db, "invoice-parser", 1, t0 + 3000).unwrap();
        assert_eq!(rolled.active_version, 1);

        // 6) Disable blocks execution; delete removes cleanly.
        assert!(set_mini_app_enabled(&db, "invoice-parser", false, t0 + 4000).unwrap());
        assert!(execute_mini_app(&db, "invoice-parser", "Vendor: A\nTotal: 1\nItem | Amount\nX | 1").is_err());
        assert!(delete_mini_app(&db, "invoice-parser").unwrap());
    }

    #[test]
    fn parses_zero_leading_three_decimal_comma_cyrillic_prefixes_and_blocks_historical_version_overwrite_or_cross_project_hijack() {
        // 1) Localized number edge cases: 0,500 -> 0.5 (NOT 500!), -0,125 -> -0.125, 1 234,500 -> 1234.5, 1,000 -> 1000.0
        assert_eq!(parse_localized_number("0,500 кг").unwrap(), 0.5);
        assert_eq!(parse_localized_number("-0,125").unwrap(), -0.125);
        assert_eq!(parse_localized_number("1 234,500 ₽").unwrap(), 1234.5);
        assert_eq!(parse_localized_number("1,000 USD").unwrap(), 1000.0);
        assert_eq!(parse_localized_number("1,234,567").unwrap(), 1_234_567.0);

        // 2) Cyrillic case-insensitive prefix ("итого:" matching "ИТОГО: 0,500")
        let db = Database::in_memory().unwrap();
        let t0 = 1_800_000_000_000i64;
        let mut ru_m1 = MiniAppManifest {
            app_id: "ru-weight".into(),
            version: 1,
            project_id: "proj-a".into(),
            slash_command: "parse-weight".into(),
            name: "Весовой контроль".into(),
            description: "Разбор кириллических полей".into(),
            permissions: MiniAppPermissions::default(),
            input_schema: SimpleJsonSchema {
                fields: vec![JsonFieldSchema { name: "raw".into(), field_type: "string".into(), required: true }],
            },
            output_schema: SimpleJsonSchema {
                fields: vec![JsonFieldSchema { name: "kg".into(), field_type: "number".into(), required: true }],
            },
            steps: vec![MiniAppStep::ExtractAfterPrefix {
                prefix: "итого:".into(),
                target: "kg".into(),
                as_number: true,
                required: true,
            }],
            a2ui_card: A2UiCardSpec {
                title: "Вес".into(),
                subtitle: None,
                fields: vec![A2UiFieldSpec { label: "Масса".into(), field_key: "kg".into(), unit: Some("кг".into()) }],
                table_key: None,
            },
            test_vectors: vec![MiniAppTestVector {
                name: "cyrillic-upper".into(),
                input_text: "ИТОГО: 0,500 кг".into(),
                expected_output: json!({ "kg": 0.5 }),
                is_holdout: true,
            }],
        };
        publish_mini_app(&db, &ru_m1, true, t0).unwrap();

        // Publish v2, then rollback to v1
        ru_m1.version = 2;
        ru_m1.description = "v2".into();
        publish_mini_app(&db, &ru_m1, true, t0 + 1000).unwrap();
        let rolled = rollback_mini_app(&db, "ru-weight", 1, t0 + 2000).unwrap();
        assert_eq!(rolled.active_version, 1);
        assert_eq!(rolled.description, "Разбор кириллических полей");

        // Attempting to overwrite historical v2 with different code after rollback to v1 MUST fail!
        let mut overwrite_v2 = ru_m1.clone();
        overwrite_v2.version = 2;
        overwrite_v2.description = "tampered v2".into();
        assert!(publish_mini_app(&db, &overwrite_v2, true, t0 + 3000).is_err());

        // Cross-project hijack of same app_id MUST fail!
        let mut hijack = ru_m1.clone();
        hijack.version = 3;
        hijack.project_id = "proj-b".into();
        assert!(publish_mini_app(&db, &hijack, true, t0 + 4000).is_err());

        // Legitimate v3 in same project succeeds!
        let mut v3 = ru_m1;
        v3.version = 3;
        v3.description = "clean v3".into();
        assert_eq!(publish_mini_app(&db, &v3, true, t0 + 5000).unwrap().0.active_version, 3);
    }
}
