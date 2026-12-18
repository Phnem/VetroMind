//! Локальный RAG + Reranker на встроенном SQLite + FTS5 + векторном поиске.
//! Без внешних баз данных: индексирует локальные папки, Markdown, код и PDF.

use anyhow::{bail, Result};
use flate2::read::ZlibDecoder;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const EMBED_DIM: usize = 64;
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const CHUNK_CHARS: usize = 900;
const CHUNK_OVERLAP: usize = 150;

const SUPPORTED_TEXT_EXTS: &[&str] = &[
    "md", "markdown", "txt", "rs", "kt", "kts", "java", "py", "ts", "tsx", "js", "jsx", "json",
    "toml", "yaml", "yml", "sql", "xml", "html", "css", "c", "cpp", "h", "hpp", "go", "sh", "ps1",
];

const IGNORED_DIRS: &[&str] = &[
    ".git",
    "target",
    "build",
    "node_modules",
    ".gradle",
    ".idea",
    ".kotlin",
    "__pycache__",
    ".venv",
    "dist",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RagSourceRecord {
    pub id: String,
    pub path: String,
    pub name: String,
    pub file_count: usize,
    pub chunk_count: usize,
    pub indexed_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RagSearchHit {
    pub chunk_id: String,
    pub source_id: String,
    pub file_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub snippet: String,
    pub lexical_score: f32,
    pub vector_score: f32,
    pub rerank_score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RagSearchResponse {
    pub query: String,
    pub reranker_mode: String,
    pub total_chunks_searched: usize,
    pub hits: Vec<RagSearchHit>,
}

pub fn init_rag_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS rag_sources (
            id TEXT PRIMARY KEY,
            path TEXT NOT NULL UNIQUE,
            name TEXT NOT NULL,
            file_count INTEGER NOT NULL DEFAULT 0,
            chunk_count INTEGER NOT NULL DEFAULT 0,
            indexed_at_ms INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS rag_chunks (
            id TEXT PRIMARY KEY,
            source_id TEXT NOT NULL,
            file_path TEXT NOT NULL,
            start_line INTEGER NOT NULL,
            end_line INTEGER NOT NULL,
            content TEXT NOT NULL,
            embedding BLOB NOT NULL,
            FOREIGN KEY(source_id) REFERENCES rag_sources(id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_rag_chunks_source ON rag_chunks(source_id);

        CREATE VIRTUAL TABLE IF NOT EXISTS rag_chunks_fts USING fts5(
            chunk_id UNINDEXED,
            file_path,
            content,
            tokenize='unicode61'
        );
        "#,
    )?;
    Ok(())
}

pub fn list_sources(conn: &Connection) -> Result<Vec<RagSourceRecord>> {
    let mut stmt = conn.prepare(
        "SELECT id, path, name, file_count, chunk_count, indexed_at_ms
         FROM rag_sources ORDER BY indexed_at_ms DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(RagSourceRecord {
            id: r.get(0)?,
            path: r.get(1)?,
            name: r.get(2)?,
            file_count: r.get::<_, i64>(3)? as usize,
            chunk_count: r.get::<_, i64>(4)? as usize,
            indexed_at_ms: r.get(5)?,
        })
    })?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

pub fn delete_source(conn: &Connection, source_id: &str) -> Result<bool> {
    conn.execute(
        "DELETE FROM rag_chunks_fts WHERE chunk_id IN (SELECT id FROM rag_chunks WHERE source_id = ?1)",
        params![source_id],
    )?;
    let n = conn.execute("DELETE FROM rag_sources WHERE id = ?1", params![source_id])?;
    Ok(n > 0)
}

/// Индексирует файл или папку (Markdown, код, PDF) в SQLite + FTS5 + локальные векторы.
pub fn index_path(conn: &mut Connection, raw_path: &str, name: Option<&str>) -> Result<RagSourceRecord> {
    let target = PathBuf::from(raw_path.trim());
    if !target.exists() {
        bail!("Путь не найден: {}", target.display());
    }
    let canonical = target.canonicalize().unwrap_or(target.clone());
    let path_str = canonical.to_string_lossy().to_string();
    let display_name = name
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
        .or_else(|| {
            canonical
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "Локальный источник".into());

    let mut files = Vec::new();
    collect_files(&canonical, &mut files, 0)?;

    let now = chrono::Utc::now().timestamp_millis();
    let tx = conn.transaction()?;

    // Если путь уже был проиндексирован — обновляем атомарно
    let existing_id: Option<String> = tx
        .query_row(
            "SELECT id FROM rag_sources WHERE path = ?1",
            params![path_str],
            |r| r.get(0),
        )
        .ok();
    let source_id = existing_id.unwrap_or_else(|| Uuid::new_v4().to_string());

    tx.execute(
        "DELETE FROM rag_chunks_fts WHERE chunk_id IN (SELECT id FROM rag_chunks WHERE source_id = ?1)",
        params![source_id],
    )?;
    tx.execute("DELETE FROM rag_chunks WHERE source_id = ?1", params![source_id])?;

    tx.execute(
        "INSERT OR REPLACE INTO rag_sources (id, path, name, file_count, chunk_count, indexed_at_ms)
         VALUES (?1, ?2, ?3, 0, 0, ?4)",
        params![source_id, path_str, display_name, now],
    )?;

    let mut indexed_files = 0usize;
    let mut total_chunks = 0usize;

    {
        let mut ins_chunk = tx.prepare(
            "INSERT INTO rag_chunks (id, source_id, file_path, start_line, end_line, content, embedding)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        let mut ins_fts = tx.prepare(
            "INSERT INTO rag_chunks_fts (chunk_id, file_path, content) VALUES (?1, ?2, ?3)",
        )?;

        for fpath in &files {
            let Some(text) = read_document_text(fpath) else {
                continue;
            };
            if text.trim().is_empty() {
                continue;
            }
            indexed_files += 1;
            let rel_path = fpath
                .strip_prefix(&canonical)
                .unwrap_or(fpath)
                .to_string_lossy()
                .to_string();
            let display_file = if rel_path.is_empty() {
                fpath
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("file")
                    .to_string()
            } else {
                rel_path
            };

            let chunks = split_into_chunks(&text);
            for (start_line, end_line, chunk_text) in chunks {
                let cid = Uuid::new_v4().to_string();
                let vec = compute_local_embedding(&chunk_text);
                let blob = encode_embedding(&vec);
                ins_chunk.execute(params![
                    cid,
                    source_id,
                    display_file,
                    start_line as i64,
                    end_line as i64,
                    chunk_text,
                    blob
                ])?;
                ins_fts.execute(params![cid, display_file, chunk_text])?;
                total_chunks += 1;
            }
        }
    }

    tx.execute(
        "UPDATE rag_sources SET file_count = ?1, chunk_count = ?2, indexed_at_ms = ?3 WHERE id = ?4",
        params![indexed_files as i64, total_chunks as i64, now, source_id],
    )?;
    tx.commit()?;

    Ok(RagSourceRecord {
        id: source_id,
        path: path_str,
        name: display_name,
        file_count: indexed_files,
        chunk_count: total_chunks,
        indexed_at_ms: now,
    })
}

/// Гибридный поиск: SQLite FTS5 BM25 + локальный векторный поиск + RRF + локальный реранкер.
pub fn hybrid_search(
    conn: &Connection,
    query: &str,
    top_k: usize,
    source_id: Option<&str>,
) -> Result<RagSearchResponse> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(RagSearchResponse {
            query: String::new(),
            reranker_mode: "hybrid_fts5_vector_local_reranker".into(),
            total_chunks_searched: 0,
            hits: Vec::new(),
        });
    }

    let limit = top_k.clamp(1, 30);
    let q_vec = compute_local_embedding(q);
    let q_terms = tokenize_terms(q);

    // 1. FTS5 BM25 кандидаты
    let mut fts_ranks: HashMap<String, (usize, f32)> = HashMap::new();
    let fts_query = build_fts5_query(&q_terms);
    if !fts_query.is_empty() {
        let mut stmt = conn.prepare(
            "SELECT chunk_id, bm25(rag_chunks_fts) as score
             FROM rag_chunks_fts
             WHERE rag_chunks_fts MATCH ?1
             ORDER BY score ASC
             LIMIT 40",
        )?;
        if let Ok(rows) = stmt.query_map(params![fts_query], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)? as f32))
        }) {
            for (idx, row) in rows.flatten().enumerate() {
                // bm25 в SQLite FTS5 отрицательный (чем меньше, тем лучше)
                let norm = (-row.1).max(0.0);
                fts_ranks.insert(row.0, (idx + 1, norm));
            }
        };
    }

    // 2. Векторный поиск по сохранённым эмбеддингам (cosine similarity)
    struct ChunkRow {
        id: String,
        source_id: String,
        file_path: String,
        start_line: usize,
        end_line: usize,
        content: String,
        vec_score: f32,
    }

    let mut all_scored: Vec<ChunkRow> = Vec::new();
    let mut sql = String::from(
        "SELECT id, source_id, file_path, start_line, end_line, content, embedding FROM rag_chunks",
    );
    if source_id.is_some() {
        sql.push_str(" WHERE source_id = ?1");
    }
    let mut stmt = conn.prepare(&sql)?;
    let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(String, String, String, i64, i64, String, Vec<u8>)> {
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
            r.get(6)?,
        ))
    };

    let rows_iter: Vec<_> = if let Some(sid) = source_id {
        stmt.query_map(params![sid], map_row)?
            .filter_map(|r| r.ok())
            .collect()
    } else {
        stmt.query_map([], map_row)?
            .filter_map(|r| r.ok())
            .collect()
    };

    let total_chunks = rows_iter.len();
    for (id, sid, file_path, sline, eline, content, blob) in rows_iter {
        let emb = decode_embedding(&blob);
        let sim = cosine_similarity(&q_vec, &emb);
        all_scored.push(ChunkRow {
            id,
            source_id: sid,
            file_path,
            start_line: sline as usize,
            end_line: eline as usize,
            content,
            vec_score: sim,
        });
    }

    all_scored.sort_by(|a, b| b.vec_score.total_cmp(&a.vec_score));
    let mut vec_ranks: HashMap<String, usize> = HashMap::new();
    for (idx, row) in all_scored.iter().take(40).enumerate() {
        vec_ranks.insert(row.id.clone(), idx + 1);
    }

    // 3. RRF + локальный реранкер (покрытие терминов + точная фраза + плотность совпадений + имя файла)
    let mut candidates: Vec<RagSearchHit> = Vec::new();
    let q_lower = q.to_lowercase();
    for row in all_scored {
        let fts_entry = fts_ranks.get(&row.id);
        let vec_rank = vec_ranks.get(&row.id);
        if fts_entry.is_none() && vec_rank.is_none() {
            continue;
        }
        let rrf_lex = fts_entry.map(|(r, _)| 1.0 / (60.0 + *r as f32)).unwrap_or(0.0);
        let rrf_vec = vec_rank.map(|r| 1.0 / (60.0 + *r as f32)).unwrap_or(0.0);
        let lex_raw = fts_entry.map(|(_, s)| *s).unwrap_or(0.0);

        let rerank = local_rerank_score(&q_lower, &q_terms, &row.file_path, &row.content, rrf_lex + rrf_vec, row.vec_score);
        candidates.push(RagSearchHit {
            chunk_id: row.id,
            source_id: row.source_id,
            file_path: row.file_path,
            start_line: row.start_line,
            end_line: row.end_line,
            snippet: row.content.chars().take(600).collect(),
            lexical_score: lex_raw,
            vector_score: row.vec_score,
            rerank_score: rerank,
        });
    }

    candidates.sort_by(|a, b| b.rerank_score.total_cmp(&a.rerank_score));
    candidates.truncate(limit);

    Ok(RagSearchResponse {
        query: q.to_string(),
        reranker_mode: "hybrid_fts5_vector_local_reranker".into(),
        total_chunks_searched: total_chunks,
        hits: candidates,
    })
}

fn local_rerank_score(
    q_lower: &str,
    q_terms: &[String],
    file_path: &str,
    content: &str,
    rrf: f32,
    vec_sim: f32,
) -> f32 {
    let text_lower = content.to_lowercase();
    let path_lower = file_path.to_lowercase();
    let exact_phrase_bonus = if q_lower.len() >= 4 && text_lower.contains(q_lower) {
        0.35
    } else {
        0.0
    };
    let mut matched_terms = 0usize;
    let mut path_hits = 0usize;
    for t in q_terms {
        if text_lower.contains(t.as_str()) {
            matched_terms += 1;
        }
        if path_lower.contains(t.as_str()) {
            path_hits += 1;
        }
    }
    let coverage = if q_terms.is_empty() {
        0.0
    } else {
        matched_terms as f32 / q_terms.len() as f32
    };
    let path_bonus = (path_hits as f32 * 0.08).min(0.24);
    rrf * 18.0 + vec_sim * 0.45 + coverage * 0.45 + exact_phrase_bonus + path_bonus
}

fn collect_files(path: &Path, out: &mut Vec<PathBuf>, depth: usize) -> Result<()> {
    if depth > 10 || out.len() >= 2500 {
        return Ok(());
    }
    if path.is_file() {
        if is_supported_file(path) {
            out.push(path.to_path_buf());
        }
        return Ok(());
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let name = entry.file_name().to_string_lossy().to_string();
            if IGNORED_DIRS.contains(&name.as_str()) || name.starts_with('.') {
                continue;
            }
            collect_files(&p, out, depth + 1)?;
        } else if is_supported_file(&p) {
            out.push(p);
        }
    }
    Ok(())
}

fn is_supported_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() == 0 || meta.len() > MAX_FILE_BYTES {
        return false;
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    ext == "pdf" || SUPPORTED_TEXT_EXTS.contains(&ext.as_str())
}

fn read_document_text(path: &Path) -> Option<String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "pdf" {
        let raw = std::fs::read(path).ok()?;
        let extracted = extract_pdf_text(&raw);
        if extracted.trim().is_empty() {
            None
        } else {
            Some(extracted)
        }
    } else {
        let bytes = std::fs::read(path).ok()?;
        // Пропускаем бинарные файлы с нулевыми байтами
        if bytes.iter().take(512).any(|&b| b == 0) {
            return None;
        }
        Some(String::from_utf8_lossy(&bytes).to_string())
    }
}

/// Лёгкий встроенный парсер текста PDF (поддерживает обычные и FlateDecode потоки без внешних библиотек).
pub fn extract_pdf_text(data: &[u8]) -> String {
    let mut out = String::new();
    // 1. Извлекаем текст напрямую из незашифрованных/несжатых операторов (...) Tj
    extract_pdf_operators(data, &mut out);

    // 2. Ищем stream ... endstream и пробуем распаковать FlateDecode (zlib)
    let mut pos = 0usize;
    while let Some(idx) = find_subslice(&data[pos..], b"stream") {
        let mut s_start = pos + idx + 6;
        if s_start < data.len() && data[s_start] == b'\r' {
            s_start += 1;
        }
        if s_start < data.len() && data[s_start] == b'\n' {
            s_start += 1;
        }
        let Some(end_rel) = find_subslice(&data[s_start..], b"endstream") else {
            break;
        };
        let stream_bytes = &data[s_start..s_start + end_rel];
        let mut decoder = ZlibDecoder::new(stream_bytes);
        let mut decoded = Vec::new();
        if decoder.read_to_end(&mut decoded).is_ok() && !decoded.is_empty() {
            extract_pdf_operators(&decoded, &mut out);
        }
        pos = s_start + end_rel + 9;
    }
    out
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn extract_pdf_operators(buf: &[u8], out: &mut String) {
    let mut i = 0usize;
    while i < buf.len() {
        if buf[i] == b'(' {
            i += 1;
            let mut depth = 1usize;
            let mut literal = Vec::new();
            while i < buf.len() && depth > 0 {
                let c = buf[i];
                if c == b'\\' && i + 1 < buf.len() {
                    i += 1;
                    match buf[i] {
                        b'n' => literal.push(b'\n'),
                        b'r' => literal.push(b'\r'),
                        b't' => literal.push(b'\t'),
                        other => literal.push(other),
                    }
                } else if c == b'(' {
                    depth += 1;
                    literal.push(c);
                } else if c == b')' {
                    depth -= 1;
                    if depth > 0 {
                        literal.push(c);
                    }
                } else {
                    literal.push(c);
                }
                i += 1;
            }
            let s = String::from_utf8_lossy(&literal);
            let cleaned: String = s
                .chars()
                .filter(|c| !c.is_control() || *c == '\n' || *c == ' ')
                .collect();
            if cleaned.trim().len() >= 2 {
                if !out.is_empty() && !out.ends_with('\n') && !out.ends_with(' ') {
                    out.push(' ');
                }
                out.push_str(cleaned.trim());
            }
        } else {
            i += 1;
        }
    }
}

fn split_into_chunks(text: &str) -> Vec<(usize, usize, String)> {
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut start = 0usize;
    while start < lines.len() {
        let mut cur = String::new();
        let mut end = start;
        while end < lines.len() {
            if !cur.is_empty() && cur.len() + lines[end].len() + 1 > CHUNK_CHARS {
                break;
            }
            if !cur.is_empty() {
                cur.push('\n');
            }
            cur.push_str(lines[end]);
            end += 1;
        }
        if end == start {
            cur.push_str(&lines[start].chars().take(CHUNK_CHARS).collect::<String>());
            end = start + 1;
        }
        chunks.push((start + 1, end, cur));
        if end >= lines.len() {
            break;
        }
        // Перекрытие по строкам (~CHUNK_OVERLAP символов)
        let mut back = end;
        let mut overlap_chars = 0usize;
        while back > start + 1 && overlap_chars < CHUNK_OVERLAP {
            back -= 1;
            overlap_chars += lines[back].len() + 1;
        }
        start = back.max(start + 1);
    }
    chunks
}

fn tokenize_terms(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in text.split(|c: char| !c.is_alphanumeric() && c != '_') {
        let t = raw.to_lowercase();
        if t.chars().count() >= 2 && seen.insert(t.clone()) {
            out.push(t);
        }
    }
    out
}

fn build_fts5_query(terms: &[String]) -> String {
    terms
        .iter()
        .take(10)
        .map(|t| format!("\"{}\"", t.replace('"', "")))
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// Детерминированный локальный эмбеддинг (слово + символьные триграммы -> L2-нормированный вектор).
fn compute_local_embedding(text: &str) -> [f32; EMBED_DIM] {
    let mut v = [0.0f32; EMBED_DIM];
    let lower = text.to_lowercase();
    for tok in lower.split(|c: char| !c.is_alphanumeric() && c != '_') {
        if tok.len() < 2 {
            continue;
        }
        let h = fnv1a(tok.as_bytes());
        let idx = (h as usize) % EMBED_DIM;
        let sign = if (h >> 63) == 0 { 1.0 } else { -1.0 };
        v[idx] += sign * 2.0;

        let chars: Vec<char> = tok.chars().collect();
        if chars.len() >= 3 {
            for w in chars.windows(3) {
                let tri: String = w.iter().collect();
                let th = fnv1a(tri.as_bytes());
                let tidx = (th as usize) % EMBED_DIM;
                let tsign = if (th >> 63) == 0 { 1.0 } else { -1.0 };
                v[tidx] += tsign * 0.7;
            }
        }
    }
    let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-6 {
        for x in &mut v {
            *x /= norm;
        }
    }
    v
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn encode_embedding(v: &[f32; EMBED_DIM]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(EMBED_DIM * 4);
    for f in v {
        buf.extend_from_slice(&f.to_le_bytes());
    }
    buf
}

fn decode_embedding(blob: &[u8]) -> [f32; EMBED_DIM] {
    let mut v = [0.0f32; EMBED_DIM];
    for (i, chunk) in blob.chunks_exact(4).take(EMBED_DIM).enumerate() {
        v[i] = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
    }
    v
}

fn cosine_similarity(a: &[f32; EMBED_DIM], b: &[f32; EMBED_DIM]) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_markdown_code_and_pdf_and_reranks_hybrid_hits() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("architecture.md"),
            "# Vetro AI\nColab Watchdog polls A100 slots every 30 seconds without burning compute units.\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("math.rs"),
            "pub fn add(a: i32, b: i32) -> i32 { a + b }\n",
        )
        .unwrap();
        // Минимальный PDF с текстовым оператором
        std::fs::write(
            dir.path().join("spec.pdf"),
            b"%PDF-1.4\n1 0 obj <<>> stream\nBT (Prompt Caching KV snapshots on disk) Tj ET\nendstream endobj\n",
        )
        .unwrap();

        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        init_rag_schema(&conn).unwrap();

        let src = index_path(&mut conn, dir.path().to_str().unwrap(), Some("Docs")).unwrap();
        assert_eq!(src.file_count, 3);
        assert!(src.chunk_count >= 3);

        let res = hybrid_search(&conn, "Colab Watchdog A100 30 seconds", 5, None).unwrap();
        assert!(!res.hits.is_empty());
        assert!(res.hits[0].file_path.contains("architecture.md"));

        let pdf_res = hybrid_search(&conn, "KV snapshots disk", 5, None).unwrap();
        assert!(!pdf_res.hits.is_empty());
        assert!(pdf_res.hits[0].file_path.contains("spec.pdf"));

        assert!(delete_source(&conn, &src.id).unwrap());
        assert!(list_sources(&conn).unwrap().is_empty());
    }
}
