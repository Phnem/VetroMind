//! Zero-LLM Context Virtualization & `peek(id, range)` (Stage 10: `docs/roadmap/10-inference.md#context-map`).
//!
//! Pure-CPU local indexing with zero embeddings and zero extra LLM calls:
//! - Source code (`code`): declarations, signatures, imports/deps, nesting, unique symbol IDs.
//! - Logs (`log`): normalized error/warning groups, frequency, first/last examples, linked stacks.
//! - PDF (`pdf`): page map, headings, tables, and explicit `needs_ocr` flag for scanned pages
//!   (uses extracted-representation coordinates, never binary PDF byte offsets).
//! - Plain text (`text`): headings and numbered line/byte ranges.
//!
//! Guarantees:
//! - Uses the exact same 1-based inclusive line & 0-based half-open byte numbering as Stage 9 `splice_edit`.
//! - Masks secrets via Stage 8 `SanitizedText` BEFORE issuing maps and on EVERY `peek` read.
//! - Detects stale revisions on file modification and returns an updated map.
//! - Enforces map size caps, per-read limits (with continuation cursors), and total peek read budgets.
//! - Clears derived indexes immediately on permission revocation.

use crate::{
    trust::sanitize::{scan_text, SanitizedText},
    workspaces::splice::{line_byte_ranges, revision_hex},
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    io::Read,
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

pub const PARSER_VERSION: u32 = 1;
pub const SMALL_FILE_DIRECT_THRESHOLD_BYTES: usize = 8 * 1024;
pub const MAX_SOURCE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_MAP_ITEMS: usize = 120;
pub const MAX_PEEK_BYTES: usize = 16 * 1024;
pub const MAX_PEEKS_PER_SCOPE: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Code,
    Log,
    Pdf,
    Text,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AddressingKind {
    LinesAndBytes,
    LogOccurrences,
    PdfExtractedBlocks,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeSymbol {
    pub symbol_id: String, // unique even when names collide, e.g. "sym:1", "sym:2"
    pub name: String,
    pub kind: String, // "fn" | "struct" | "class" | "impl" | "interface" | "mod" | "def"
    pub signature: String,
    pub parent: Option<String>,
    pub start_line: usize, // 1-based inclusive
    pub end_line: usize,   // 1-based inclusive
    pub start_byte: usize, // 0-based
    pub end_byte: usize,   // 0-based exclusive
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogGroup {
    pub group_id: String, // "err:1", ...
    pub severity: String, // "ERROR" | "WARN" | "FATAL"
    pub template: String,
    pub count: usize,
    pub first_line: usize,
    pub last_line: usize,
    pub first_example: String,
    pub last_example: String,
    pub sample_lines: Vec<usize>,
    pub stack_end_line: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfPageSummary {
    pub page: usize, // 1-based
    pub char_count: usize,
    pub needs_ocr: bool,
    pub headings: Vec<String>,
    pub table_count: usize,
    pub blocks: Vec<PdfBlock>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfBlock {
    pub block_id: String, // "p1:b1"
    pub kind: String,     // "heading" | "paragraph" | "table" | "scan_notice"
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextSection {
    pub section_id: String,
    pub heading: String,
    pub start_line: usize,
    pub end_line: usize,
    pub start_byte: usize,
    pub end_byte: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentMap {
    pub source_id: String, // e.g. "src1", "log1", "pdf1"
    pub path: String,
    pub content_sha256: String,
    pub revision: String,
    pub kind: SourceKind,
    pub addressing: AddressingKind,
    pub parser_version: u32,
    pub scope_id: String,
    pub size_bytes: usize,
    pub total_lines: usize,
    pub direct_read_recommended: bool,
    pub dependencies: Vec<String>,
    pub symbols: Vec<CodeSymbol>,
    pub log_groups: Vec<LogGroup>,
    pub pdf_pages: Vec<PdfPageSummary>,
    pub sections: Vec<TextSection>,
    pub omitted_items: usize,
    pub secret_findings_redacted: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PeekRange {
    #[serde(default)]
    pub lines: Option<[usize; 2]>, // 1-based inclusive
    #[serde(default)]
    pub bytes: Option<[usize; 2]>, // 0-based half-open
    #[serde(default)]
    pub symbol: Option<String>, // symbol_id or symbol name
    #[serde(default)]
    pub group: Option<String>, // log group_id
    #[serde(default)]
    pub occurrence: Option<usize>, // 0-based index into sample_lines
    #[serde(default)]
    pub page: Option<usize>, // 1-based PDF page
    #[serde(default)]
    pub block: Option<String>, // PDF block_id
    #[serde(default)]
    pub max_bytes: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeekResponse {
    pub source_id: String,
    pub revision: String,
    pub result_id: String, // compatible with `forget`
    pub addressing: AddressingKind,
    pub actual_lines: Option<[usize; 2]>,
    pub actual_bytes: Option<[usize; 2]>,
    pub actual_page: Option<usize>,
    pub text: String,
    pub truncated: bool,
    pub continuation: Option<PeekRange>,
    pub secret_findings_redacted: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StaleMapError {
    pub error: String,
    pub updated_map: DocumentMap,
}

struct CachedSource {
    map: DocumentMap,
    full_path: PathBuf,
}

/// In-memory index cache scoped by `scope_id` (project/chat), immediately clearable on revocation.
#[derive(Default)]
pub struct ContextVirtualizer {
    inner: Mutex<VirtualizerState>,
}

#[derive(Default)]
struct VirtualizerState {
    next_id: usize,
    next_result: usize,
    /// source_id -> CachedSource
    by_id: HashMap<String, CachedSource>,
    /// (scope_id, rel_path) -> source_id
    by_path: HashMap<(String, String), String>,
    /// scope_id -> number of peeks performed
    peek_counts: HashMap<String, usize>,
}

impl ContextVirtualizer {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::default()
    }

    /// Indexes a project file locally on CPU and returns its compact, secret-redacted `DocumentMap`.
    pub fn build_or_get_map(
        &self,
        scope_id: &str,
        project_root: &Path,
        rel_path: &str,
    ) -> Result<DocumentMap> {
        let canon_root = project_root.canonicalize().context("Папка проекта недоступна")?;
        let (full, norm_rel) = resolve_safe(&canon_root, rel_path)?;
        let bytes = std::fs::read(&full).with_context(|| format!("Файл «{norm_rel}» недоступен"))?;
        ensure!(
            bytes.len() <= MAX_SOURCE_BYTES,
            "Файл «{norm_rel}» превышает лимит индексации ({MAX_SOURCE_BYTES} байт)"
        );
        let sha = hex::encode(Sha256::digest(&bytes));
        let rev = revision_hex(&bytes);

        {
            let guard = self.inner.lock().unwrap();
            if let Some(id) = guard.by_path.get(&(scope_id.to_owned(), norm_rel.clone())) {
                if let Some(cached) = guard.by_id.get(id) {
                    if cached.map.content_sha256 == sha && cached.map.parser_version == PARSER_VERSION {
                        return Ok(cached.map.clone());
                    }
                }
            }
        }

        let source_id = {
            let mut guard = self.inner.lock().unwrap();
            if let Some(existing) = guard.by_path.get(&(scope_id.to_owned(), norm_rel.clone())) {
                existing.clone()
            } else {
                guard.next_id += 1;
                let prefix = detect_kind(&norm_rel, &bytes);
                let pfx = match prefix {
                    SourceKind::Code => "code",
                    SourceKind::Log => "log",
                    SourceKind::Pdf => "pdf",
                    SourceKind::Text => "doc",
                };
                format!("{pfx}{}", guard.next_id)
            }
        };

        let map = index_document(&source_id, scope_id, &norm_rel, &bytes, sha, rev)?;
        let mut guard = self.inner.lock().unwrap();
        guard
            .by_path
            .insert((scope_id.to_owned(), norm_rel), source_id.clone());
        guard.by_id.insert(
            source_id,
            CachedSource {
                map: map.clone(),
                full_path: full,
            },
        );
        Ok(map)
    }

    /// Reads a targeted slice using `id@rev` (or `id`) and structured `PeekRange`.
    /// Checks revision freshness, masks secrets, enforces read budgets, and assigns `result_id`.
    pub fn peek(
        &self,
        scope_id: &str,
        id_spec: &str,
        range: &PeekRange,
    ) -> std::result::Result<PeekResponse, StaleMapError> {
        let (raw_id, expected_rev) = match id_spec.trim().split_once('@') {
            Some((id, r)) => (id.trim(), Some(r.trim())),
            None => (id_spec.trim(), None),
        };

        let (cached_map, full_path, result_id) = {
            let mut guard = self.inner.lock().unwrap();
            let cur_count = guard.peek_counts.get(scope_id).copied().unwrap_or(0);
            if cur_count >= MAX_PEEKS_PER_SCOPE {
                return Err(StaleMapError {
                    error: format!("Достигнут лимит дочитываний peek ({MAX_PEEKS_PER_SCOPE}) для этой задачи"),
                    updated_map: empty_error_map(raw_id, scope_id),
                });
            }
            let Some((map, full_path)) = guard
                .by_id
                .get(raw_id)
                .map(|e| (e.map.clone(), e.full_path.clone()))
            else {
                return Err(StaleMapError {
                    error: format!("Источник «{raw_id}» не найден или права доступа отозваны"),
                    updated_map: empty_error_map(raw_id, scope_id),
                });
            };
            if map.scope_id != scope_id {
                return Err(StaleMapError {
                    error: "Доступ к источнику из другой области проекта запрещён".into(),
                    updated_map: empty_error_map(raw_id, scope_id),
                });
            }
            *guard.peek_counts.entry(scope_id.to_owned()).or_insert(0) += 1;
            guard.next_result += 1;
            (map, full_path, format!("peek:{}", guard.next_result))
        };

        let bytes = match std::fs::read(&full_path) {
            Ok(b) => b,
            Err(e) => {
                return Err(StaleMapError {
                    error: format!("Файл недоступен: {e}"),
                    updated_map: cached_map,
                });
            }
        };
        let cur_sha = hex::encode(Sha256::digest(&bytes));
        let cur_rev = revision_hex(&bytes);

        // If source changed on disk (or caller supplied an outdated @revision), rebuild & return fresh map!
        if cur_sha != cached_map.content_sha256 || expected_rev.is_some_and(|r| r != cur_rev) {
            let updated = index_document(
                &cached_map.source_id,
                scope_id,
                &cached_map.path,
                &bytes,
                cur_sha,
                cur_rev.clone(),
            )
            .unwrap_or(cached_map.clone());
            let mut guard = self.inner.lock().unwrap();
            if let Some(slot) = guard.by_id.get_mut(&updated.source_id) {
                slot.map = updated.clone();
            }
            return Err(StaleMapError {
                error: format!(
                    "Адрес «{id_spec}» устарел: файл «{}» изменился (актуальная ревизия {cur_rev}). Используйте обновлённую карту.",
                    updated.path
                ),
                updated_map: updated,
            });
        }

        let max_bytes = range.max_bytes.unwrap_or(MAX_PEEK_BYTES).min(MAX_PEEK_BYTES).max(256);

        // PDF addressing uses extracted pages/blocks, NEVER raw binary offsets!
        if cached_map.kind == SourceKind::Pdf {
            let page_num = range.page.unwrap_or(1);
            let Some(page) = cached_map.pdf_pages.iter().find(|p| p.page == page_num) else {
                return Err(StaleMapError {
                    error: format!("Страница {page_num} не найдена в PDF (всего страниц: {})", cached_map.pdf_pages.len()),
                    updated_map: cached_map,
                });
            };
            let raw_text = if page.needs_ocr {
                format!("[Страница {page_num}: скан без текстового слоя — требуется OCR; содержимое не выдумывается]")
            } else if let Some(ref bid) = range.block {
                page.blocks
                    .iter()
                    .find(|b| b.block_id == *bid)
                    .map(|b| b.text.clone())
                    .unwrap_or_else(|| format!("Блок {bid} не найден на странице {page_num}"))
            } else {
                page.blocks
                    .iter()
                    .map(|b| format!("[{}] {}", b.block_id, b.text))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let (clean, findings) = SanitizedText::from_untrusted(&raw_text);
            let (sliced, truncated) = truncate_utf8(clean.as_str(), max_bytes);
            let next_page = (page_num < cached_map.pdf_pages.len()).then(|| PeekRange {
                page: Some(page_num + 1),
                ..Default::default()
            });
            return Ok(PeekResponse {
                source_id: cached_map.source_id,
                revision: cur_rev,
                result_id,
                addressing: AddressingKind::PdfExtractedBlocks,
                actual_lines: None,
                actual_bytes: None,
                actual_page: Some(page_num),
                text: sliced,
                truncated,
                continuation: next_page,
                secret_findings_redacted: findings.len(),
            });
        }

        let line_ranges = line_byte_ranges(&bytes);
        let (b_start, b_end, line_span) = if let Some(ref sym_query) = range.symbol {
            let Some(sym) = cached_map
                .symbols
                .iter()
                .find(|s| s.symbol_id == *sym_query || s.name == *sym_query)
            else {
                return Err(StaleMapError {
                    error: format!("Символ «{sym_query}» не найден в карте «{}»", cached_map.path),
                    updated_map: cached_map,
                });
            };
            (sym.start_byte, sym.end_byte, Some([sym.start_line, sym.end_line]))
        } else if let Some(ref group_id) = range.group {
            let Some(grp) = cached_map.log_groups.iter().find(|g| g.group_id == *group_id) else {
                return Err(StaleMapError {
                    error: format!("Группа лога «{group_id}» не найдена"),
                    updated_map: cached_map,
                });
            };
            let occ_idx = range.occurrence.unwrap_or(0);
            let anchor = *grp
                .sample_lines
                .get(occ_idx)
                .unwrap_or(&grp.first_line);
            let start_l = anchor.saturating_sub(2).max(1);
            let end_l = grp
                .stack_end_line
                .filter(|_| occ_idx == 0)
                .unwrap_or(anchor + 10)
                .min(line_ranges.len().max(1));
            let bs = line_ranges.get(start_l - 1).map(|r| r.0).unwrap_or(0);
            let be = line_ranges.get(end_l - 1).map(|r| r.1).unwrap_or(bytes.len());
            (bs, be, Some([start_l, end_l]))
        } else if let Some([s, e]) = range.lines {
            if line_ranges.is_empty() || s < 1 || e < s || s > line_ranges.len() {
                return Err(StaleMapError {
                    error: format!("Диапазон строк [{s}, {e}] вне файла (всего строк: {})", line_ranges.len()),
                    updated_map: cached_map,
                });
            }
            let clamped_e = e.min(line_ranges.len());
            (
                line_ranges[s - 1].0,
                line_ranges[clamped_e - 1].1,
                Some([s, clamped_e]),
            )
        } else if let Some([s, e]) = range.bytes {
            if s > e || e > bytes.len() {
                return Err(StaleMapError {
                    error: format!("Диапазон байтов [{s}, {e}) вне файла (размер: {})", bytes.len()),
                    updated_map: cached_map,
                });
            }
            (s, e, None)
        } else {
            let end_l = line_ranges.len().min(60);
            if end_l == 0 {
                (0, 0, Some([1, 1]))
            } else {
                (0, line_ranges[end_l - 1].1, Some([1, end_l]))
            }
        };

        let slice = &bytes[b_start..b_end.min(bytes.len())];
        // Slice raw bytes BEFORE redaction so `actual_end_byte` and `continuation` stay 100% exact
        // in original file coordinates even when secret redaction changes string byte length!
        let (raw_chunk, truncated) = if let Ok(valid_utf8) = std::str::from_utf8(slice) {
            if valid_utf8.len() <= max_bytes {
                (valid_utf8.to_owned(), false)
            } else {
                let mut cut = max_bytes;
                while cut > 0 && !valid_utf8.is_char_boundary(cut) {
                    cut -= 1;
                }
                (valid_utf8[..cut].to_owned(), true)
            }
        } else if std::str::from_utf8(&bytes).is_ok() {
            return Err(StaleMapError {
                error: format!("Диапазон байтов [{b_start}, {b_end}) разрывает символ UTF-8 в «{}»", cached_map.path),
                updated_map: cached_map,
            });
        } else {
            let take_len = slice.len().min(max_bytes);
            (String::from_utf8_lossy(&slice[..take_len]).into_owned(), slice.len() > take_len)
        };
        let raw_consumed = if std::str::from_utf8(slice).is_ok() {
            raw_chunk.len()
        } else {
            slice.len().min(max_bytes)
        };
        let actual_end_byte = b_start + raw_consumed;
        // Scan the whole file, not the slice: a range can start inside a key or a private key block.
        let (out_text, hidden) = redact_range(&bytes, b_start, actual_end_byte);
        let continuation = if truncated && actual_end_byte < b_end {
            Some(PeekRange {
                bytes: Some([actual_end_byte, b_end]),
                max_bytes: Some(max_bytes),
                ..Default::default()
            })
        } else {
            None
        };

        Ok(PeekResponse {
            source_id: cached_map.source_id,
            revision: cur_rev,
            result_id,
            addressing: cached_map.addressing,
            actual_lines: line_span,
            actual_bytes: Some([b_start, actual_end_byte]),
            actual_page: None,
            text: out_text,
            truncated,
            continuation,
            secret_findings_redacted: hidden,
        })
    }

    /// Resets the per-run peek read counter at the start of a new agent task while keeping cached maps.
    pub fn reset_run_budget(&self, scope_id: &str) {
        self.inner.lock().unwrap().peek_counts.remove(scope_id);
    }

    /// Exports non-PDF cached text/code/log sources as Stage 9 `FileMapEntry` handles so `splice_edit`
    /// accepts `code1`, `log2`, `doc3` (and `code1@r-...`) seamlessly alongside `f1..fN`.
    pub fn splice_entries_for_scope(&self, scope_id: &str) -> Vec<crate::workspaces::splice::FileMapEntry> {
        let guard = self.inner.lock().unwrap();
        let mut out: Vec<crate::workspaces::splice::FileMapEntry> = guard
            .by_id
            .values()
            .filter(|v| v.map.scope_id == scope_id && v.map.kind != SourceKind::Pdf)
            .map(|v| crate::workspaces::splice::FileMapEntry {
                id: v.map.source_id.clone(),
                path: v.map.path.clone(),
                revision: v.map.revision.clone(),
                size_bytes: v.map.size_bytes,
                lines: v.map.total_lines,
            })
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Immediately wipes all derived indexes and read budgets for a revoked scope/project!
    pub fn revoke_scope(&self, scope_id: &str) -> usize {
        let mut guard = self.inner.lock().unwrap();
        guard.peek_counts.remove(scope_id);
        let ids: Vec<String> = guard
            .by_id
            .iter()
            .filter(|(_, v)| v.map.scope_id == scope_id)
            .map(|(k, _)| k.clone())
            .collect();
        for id in &ids {
            guard.by_id.remove(id);
        }
        guard.by_path.retain(|(sc, _), _| sc != scope_id);
        ids.len()
    }
}

fn empty_error_map(source_id: &str, scope_id: &str) -> DocumentMap {
    DocumentMap {
        source_id: source_id.to_owned(),
        path: String::new(),
        content_sha256: String::new(),
        revision: String::new(),
        kind: SourceKind::Text,
        addressing: AddressingKind::LinesAndBytes,
        parser_version: PARSER_VERSION,
        scope_id: scope_id.to_owned(),
        size_bytes: 0,
        total_lines: 0,
        direct_read_recommended: false,
        dependencies: Vec::new(),
        symbols: Vec::new(),
        log_groups: Vec::new(),
        pdf_pages: Vec::new(),
        sections: Vec::new(),
        omitted_items: 0,
        secret_findings_redacted: 0,
    }
}

/// The text of `bytes[from..to]` with every secret of the whole file that reaches into it replaced.
fn redact_range(bytes: &[u8], from: usize, to: usize) -> (String, usize) {
    // Each invalid byte becomes one `?`, so offsets in this copy equal offsets in the file.
    let mut text = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        text.push_str(chunk.valid());
        text.extend(chunk.invalid().iter().map(|_| '?'));
    }
    let boundary = |mut at: usize| {
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    };
    let (from, to) = (boundary(from.min(text.len())), boundary(to.min(text.len())));
    let mut out = String::new();
    let (mut cursor, mut hidden) = (from, 0);
    for found in scan_text(&text, 0, &[]) {
        if found.end <= cursor || found.start >= to {
            continue;
        }
        out.push_str(&text[cursor..found.start.max(cursor)]);
        out.push_str(&format!("{{{{SECRET:{}}}}}", found.suggested_var));
        cursor = found.end.min(to);
        hidden += 1;
    }
    out.push_str(&text[cursor..to]);
    (out, hidden)
}

fn truncate_utf8(s: &str, max_bytes: usize) -> (String, bool) {
    if s.len() <= max_bytes {
        return (s.to_owned(), false);
    }
    let mut cut = max_bytes;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    (s[..cut].to_owned(), true)
}

fn resolve_safe(canon_root: &Path, raw: &str) -> Result<(PathBuf, String)> {
    let clean = raw.trim().replace('\\', "/");
    ensure!(
        !clean.is_empty() && !clean.contains(':') && !clean.contains('\0'),
        "Недопустимый путь: «{raw}»"
    );
    let mut parts = Vec::new();
    for comp in Path::new(&clean).components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(p) => {
                let s = p.to_str().ok_or_else(|| anyhow!("Некорректный UTF-8"))?;
                ensure!(!crate::workspaces::store::is_unsafe_component(s), "Доступ к .git запрещён");
                parts.push(s.to_owned());
            }
            _ => bail!("Путь выходит за пределы проекта: «{raw}»"),
        }
    }
    ensure!(!parts.is_empty(), "Пустой путь");
    let norm = parts.join("/");
    let full = canon_root.join(&norm);
    let resolved = full.canonicalize().with_context(|| format!("Файл «{norm}» не найден"))?;
    ensure!(resolved.starts_with(canon_root), "Выход за пределы проекта через ссылку запрещён");
    Ok((resolved, norm))
}

fn detect_kind(path: &str, bytes: &[u8]) -> SourceKind {
    let ext = path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    if ext == "pdf" || bytes.starts_with(b"%PDF-") {
        return SourceKind::Pdf;
    }
    if ext == "log" || path.to_ascii_lowercase().contains(".log.") {
        return SourceKind::Log;
    }
    if matches!(
        ext.as_str(),
        "rs" | "kt" | "kts" | "java" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "c" | "h" | "cpp" | "cs"
    ) {
        return SourceKind::Code;
    }
    SourceKind::Text
}

fn index_document(
    source_id: &str,
    scope_id: &str,
    rel_path: &str,
    bytes: &[u8],
    sha: String,
    rev: String,
) -> Result<DocumentMap> {
    let kind = detect_kind(rel_path, bytes);
    let direct_read_recommended = kind != SourceKind::Pdf && bytes.len() <= SMALL_FILE_DIRECT_THRESHOLD_BYTES;

    match kind {
        SourceKind::Pdf => {
            let (pages, redacted) = parse_pdf_summary(bytes);
            Ok(DocumentMap {
                source_id: source_id.to_owned(),
                path: rel_path.to_owned(),
                content_sha256: sha,
                revision: rev,
                kind,
                addressing: AddressingKind::PdfExtractedBlocks,
                parser_version: PARSER_VERSION,
                scope_id: scope_id.to_owned(),
                size_bytes: bytes.len(),
                total_lines: 0,
                direct_read_recommended: false,
                dependencies: Vec::new(),
                symbols: Vec::new(),
                log_groups: Vec::new(),
                pdf_pages: pages,
                sections: Vec::new(),
                omitted_items: 0,
                secret_findings_redacted: redacted,
            })
        }
        SourceKind::Log => {
            let line_ranges = line_byte_ranges(bytes);
            let text = String::from_utf8_lossy(bytes);
            let (groups, omitted, redacted) = index_log(&text);
            Ok(DocumentMap {
                source_id: source_id.to_owned(),
                path: rel_path.to_owned(),
                content_sha256: sha,
                revision: rev,
                kind,
                addressing: AddressingKind::LogOccurrences,
                parser_version: PARSER_VERSION,
                scope_id: scope_id.to_owned(),
                size_bytes: bytes.len(),
                total_lines: line_ranges.len(),
                direct_read_recommended,
                dependencies: Vec::new(),
                symbols: Vec::new(),
                log_groups: groups,
                pdf_pages: Vec::new(),
                sections: Vec::new(),
                omitted_items: omitted,
                secret_findings_redacted: redacted,
            })
        }
        SourceKind::Code => {
            let line_ranges = line_byte_ranges(bytes);
            let text = String::from_utf8_lossy(bytes);
            let (deps, symbols, omitted, redacted) = index_code(&text, &line_ranges);
            Ok(DocumentMap {
                source_id: source_id.to_owned(),
                path: rel_path.to_owned(),
                content_sha256: sha,
                revision: rev,
                kind,
                addressing: AddressingKind::LinesAndBytes,
                parser_version: PARSER_VERSION,
                scope_id: scope_id.to_owned(),
                size_bytes: bytes.len(),
                total_lines: line_ranges.len(),
                direct_read_recommended,
                dependencies: deps,
                symbols,
                log_groups: Vec::new(),
                pdf_pages: Vec::new(),
                sections: Vec::new(),
                omitted_items: omitted,
                secret_findings_redacted: redacted,
            })
        }
        SourceKind::Text => {
            let line_ranges = line_byte_ranges(bytes);
            let text = String::from_utf8_lossy(bytes);
            let (sections, omitted, redacted) = index_plain_text(&text, &line_ranges);
            Ok(DocumentMap {
                source_id: source_id.to_owned(),
                path: rel_path.to_owned(),
                content_sha256: sha,
                revision: rev,
                kind,
                addressing: AddressingKind::LinesAndBytes,
                parser_version: PARSER_VERSION,
                scope_id: scope_id.to_owned(),
                size_bytes: bytes.len(),
                total_lines: line_ranges.len(),
                direct_read_recommended,
                dependencies: Vec::new(),
                symbols: Vec::new(),
                log_groups: Vec::new(),
                pdf_pages: Vec::new(),
                sections,
                omitted_items: omitted,
                secret_findings_redacted: redacted,
            })
        }
    }
}

fn index_code(text: &str, line_ranges: &[(usize, usize)]) -> (Vec<String>, Vec<CodeSymbol>, usize, usize) {
    let mut deps = Vec::new();
    let mut symbols = Vec::new();
    let mut omitted = 0usize;
    let mut redacted = 0usize;
    let mut scope_stack: Vec<(String, i32)> = Vec::new();
    let mut brace_depth: i32 = 0;

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        let (clean_line, f) = SanitizedText::from_untrusted(trimmed);
        redacted += f.len();
        let line = clean_line.as_str();

        if line.starts_with("use ") || line.starts_with("import ") || line.starts_with("from ") || line.starts_with("#include ") {
            if deps.len() < 40 {
                deps.push(line.chars().take(120).collect());
            }
        }

        if let Some((kind, name)) = extract_code_decl(line) {
            let parent = scope_stack.last().map(|(n, _)| n.clone());
            let end_line = find_block_end(text, idx, line_ranges.len());
            let start_byte = line_ranges.get(idx).map(|r| r.0).unwrap_or(0);
            let end_byte = line_ranges.get(end_line - 1).map(|r| r.1).unwrap_or(start_byte);
            if symbols.len() < MAX_MAP_ITEMS {
                let sym_id = format!("sym:{}", symbols.len() + 1);
                symbols.push(CodeSymbol {
                    symbol_id: sym_id,
                    name: name.clone(),
                    kind: kind.to_owned(),
                    signature: line.chars().take(140).collect(),
                    parent,
                    start_line: line_no,
                    end_line,
                    start_byte,
                    end_byte,
                });
            } else {
                omitted += 1;
            }
            if matches!(kind, "struct" | "class" | "impl" | "interface" | "mod" | "object") {
                scope_stack.push((name, brace_depth));
            }
        }

        for ch in trimmed.chars() {
            if ch == '{' {
                brace_depth += 1;
            } else if ch == '}' {
                brace_depth = (brace_depth - 1).max(0);
                while scope_stack.last().is_some_and(|(_, d)| *d >= brace_depth) {
                    scope_stack.pop();
                }
            }
        }
    }

    (deps, symbols, omitted, redacted)
}

fn extract_code_decl(line: &str) -> Option<(&'static str, String)> {
    let stripped = line
        .trim_start_matches("pub(crate) ")
        .trim_start_matches("pub(super) ")
        .trim_start_matches("pub ")
        .trim_start_matches("private ")
        .trim_start_matches("internal ")
        .trim_start_matches("protected ")
        .trim_start_matches("export ")
        .trim_start_matches("default ")
        .trim_start_matches("suspend ")
        .trim_start_matches("async ")
        .trim_start_matches("unsafe ")
        .trim_start_matches("data ")
        .trim_start_matches("sealed ");

    let patterns = [
        ("fn ", "fn"),
        ("fun ", "fn"),
        ("function ", "fn"),
        ("def ", "def"),
        ("struct ", "struct"),
        ("class ", "class"),
        ("interface ", "interface"),
        ("object ", "object"),
        ("impl ", "impl"),
        ("mod ", "mod"),
    ];
    for (pfx, kind) in patterns {
        if let Some(rest) = stripped.strip_prefix(pfx) {
            let name: String = rest
                .trim_start_matches('<')
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':')
                .collect();
            if !name.is_empty() {
                return Some((kind, name));
            }
        }
    }
    None
}

fn find_block_end(text: &str, start_idx: usize, total_lines: usize) -> usize {
    let mut depth = 0i32;
    let mut saw_brace = false;
    for (offset, line) in text.lines().skip(start_idx).take(400).enumerate() {
        for ch in line.chars() {
            if ch == '{' {
                depth += 1;
                saw_brace = true;
            } else if ch == '}' {
                depth -= 1;
            }
        }
        if saw_brace && depth <= 0 {
            return (start_idx + offset + 1).min(total_lines.max(1));
        }
        if !saw_brace && offset > 0 && line.trim().ends_with(';') {
            return (start_idx + offset + 1).min(total_lines.max(1));
        }
    }
    (start_idx + 1).min(total_lines.max(1))
}

fn normalize_log_template(line: &str) -> String {
    let mut out = String::with_capacity(line.len().min(160));
    let mut in_num = false;
    for ch in line.chars().take(200) {
        if ch.is_ascii_digit() {
            if !in_num {
                out.push('#');
                in_num = true;
            }
        } else {
            in_num = false;
            out.push(ch);
        }
    }
    out.trim().to_owned()
}

fn index_log(text: &str) -> (Vec<LogGroup>, usize, usize) {
    let mut map: BTreeMap<String, LogGroup> = BTreeMap::new();
    let mut last_group_key: Option<String> = None;
    let mut redacted = 0usize;

    for (idx, raw) in text.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw.trim();
        let upper = trimmed.to_ascii_uppercase();
        let severity = if upper.contains("FATAL") || upper.contains("PANIC") {
            Some("FATAL")
        } else if upper.contains("ERROR") || upper.contains("EXCEPTION") {
            Some("ERROR")
        } else if upper.contains("WARN") {
            Some("WARN")
        } else {
            None
        };

        if let Some(sev) = severity {
            let (clean, f) = SanitizedText::from_untrusted(trimmed);
            redacted += f.len();
            let tmpl = normalize_log_template(clean.as_str());
            let key = format!("{sev}:{tmpl}");
            let entry = map.entry(key.clone()).or_insert_with(|| LogGroup {
                group_id: String::new(),
                severity: sev.to_owned(),
                template: tmpl.clone(),
                count: 0,
                first_line: line_no,
                last_line: line_no,
                first_example: clean.as_str().chars().take(180).collect(),
                last_example: clean.as_str().chars().take(180).collect(),
                sample_lines: Vec::new(),
                stack_end_line: None,
            });
            entry.count += 1;
            entry.last_line = line_no;
            entry.last_example = clean.as_str().chars().take(180).collect();
            if entry.sample_lines.len() < 12 {
                entry.sample_lines.push(line_no);
            }
            last_group_key = Some(key);
        } else if raw.starts_with("    at ")
            || raw.starts_with("\tat ")
            || trimmed.starts_with("Caused by:")
            || trimmed.starts_with("stack backtrace:")
        {
            if let Some(ref k) = last_group_key {
                if let Some(entry) = map.get_mut(k) {
                    if entry.count == 1 {
                        entry.stack_end_line = Some(line_no);
                    }
                }
            }
        } else {
            last_group_key = None;
        }
    }

    let mut groups: Vec<LogGroup> = map.into_values().collect();
    // Sort: FATAL/ERROR first, then rare root causes & high-frequency groups preserved!
    groups.sort_by(|a, b| {
        let rank = |s: &str| match s {
            "FATAL" => 0,
            "ERROR" => 1,
            _ => 2,
        };
        rank(&a.severity)
            .cmp(&rank(&b.severity))
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| a.first_line.cmp(&b.first_line))
    });
    let omitted = groups.len().saturating_sub(MAX_MAP_ITEMS);
    groups.truncate(MAX_MAP_ITEMS);
    for (i, g) in groups.iter_mut().enumerate() {
        g.group_id = format!("err:{}", i + 1);
    }
    (groups, omitted, redacted)
}

fn index_plain_text(text: &str, line_ranges: &[(usize, usize)]) -> (Vec<TextSection>, usize, usize) {
    let mut sections = Vec::new();
    let mut redacted = 0usize;
    let total = line_ranges.len();
    for (idx, raw) in text.lines().enumerate() {
        let t = raw.trim();
        if t.starts_with('#') || (t.len() > 2 && t.len() < 90 && t.ends_with(':') && !t.contains("  ")) {
            let (clean, f) = SanitizedText::from_untrusted(t);
            redacted += f.len();
            sections.push(TextSection {
                section_id: format!("sec:{}", sections.len() + 1),
                heading: clean.as_str().to_owned(),
                start_line: idx + 1,
                end_line: total.max(idx + 1),
                start_byte: line_ranges.get(idx).map(|r| r.0).unwrap_or(0),
                end_byte: line_ranges.last().map(|r| r.1).unwrap_or(0),
            });
        }
    }
    if sections.is_empty() && total > 0 {
        let chunk = 100usize;
        let mut s = 1usize;
        while s <= total && sections.len() < MAX_MAP_ITEMS {
            let e = (s + chunk - 1).min(total);
            sections.push(TextSection {
                section_id: format!("sec:{}", sections.len() + 1),
                heading: format!("Строки {s}–{e}"),
                start_line: s,
                end_line: e,
                start_byte: line_ranges[s - 1].0,
                end_byte: line_ranges[e - 1].1,
            });
            s = e + 1;
        }
    } else {
        for i in 0..sections.len().saturating_sub(1) {
            let next_start = sections[i + 1].start_line.saturating_sub(1).max(sections[i].start_line);
            sections[i].end_line = next_start;
            sections[i].end_byte = line_ranges.get(next_start - 1).map(|r| r.1).unwrap_or(sections[i].start_byte);
        }
    }
    let omitted = sections.len().saturating_sub(MAX_MAP_ITEMS);
    sections.truncate(MAX_MAP_ITEMS);
    (sections, omitted, redacted)
}

/// Pure-Rust bounded PDF text/page/scan detector: extracts text blocks from uncompressed &
/// FlateDecode page streams, detects tables (aligned tab/pipe rows), and explicitly flags
/// scanned image-only pages as `needs_ocr = true` without fabricating any text.
fn parse_pdf_summary(bytes: &[u8]) -> (Vec<PdfPageSummary>, usize) {
    let mut pages = Vec::new();
    let mut redacted = 0usize;
    let raw = String::from_utf8_lossy(bytes);

    // Split streams (`stream` ... `endstream`) and extract PDF literal text operators `(...) Tj` / `[...] TJ`.
    let mut pos = 0usize;
    let mut page_texts: Vec<String> = Vec::new();
    // Offsets come from the bytes: a lossy copy of binary data has different ones.
    let find = |from: usize, needle: &[u8]| -> Option<usize> {
        bytes.get(from..)?.windows(needle.len()).position(|w| w == needle)
    };
    while let Some(s_rel) = find(pos, b"stream") {
        let s_idx = pos + s_rel + 6;
        let data_start = if bytes.get(s_idx..s_idx + 2) == Some(b"\r\n") {
            s_idx + 2
        } else if bytes.get(s_idx) == Some(&b'\n') {
            s_idx + 1
        } else {
            pos = s_idx;
            continue;
        };
        let Some(e_rel) = find(data_start, b"endstream") else {
            break;
        };
        let stream_bytes = &bytes[data_start..data_start + e_rel];
        pos = data_start + e_rel + 9;

        // Bound decompressed stream to 2 MiB to prevent zip-bomb DoS.
        let decoded = {
            let mut dec = ZlibDecoder::new(stream_bytes);
            let mut out = Vec::new();
            let mut buf = [0u8; 4096];
            let mut ok = true;
            loop {
                match dec.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if out.len() + n > 2 * 1024 * 1024 {
                            ok = false;
                            break;
                        }
                        out.extend_from_slice(&buf[..n]);
                    }
                    Err(_) => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok && !out.is_empty() {
                String::from_utf8_lossy(&out).into_owned()
            } else {
                String::from_utf8_lossy(stream_bytes).into_owned()
            }
        };

        let extracted = extract_pdf_tj_text(&decoded);
        if !extracted.trim().is_empty() {
            page_texts.push(extracted);
        } else if decoded.contains("/Image") || decoded.contains("Do") {
            // Image-only stream (scanned page)
            page_texts.push(String::new());
        }
        if page_texts.len() >= 200 {
            break;
        }
    }

    // Count declared `/Type /Page` objects if streams were fewer (e.g. empty/scanned pages).
    let declared_pages = raw
        .match_indices("/Type /Page")
        .filter(|(i, _)| !raw[*i..].starts_with("/Type /Pages"))
        .count();
    while page_texts.len() < declared_pages.min(200) {
        page_texts.push(String::new());
    }

    for (i, text) in page_texts.into_iter().enumerate() {
        let page_no = i + 1;
        let trimmed = text.trim();
        let needs_ocr = trimmed.is_empty();
        let mut blocks = Vec::new();
        let mut headings = Vec::new();
        let mut table_count = 0usize;

        if needs_ocr {
            blocks.push(PdfBlock {
                block_id: format!("p{page_no}:scan"),
                kind: "scan_notice".into(),
                text: "Текстовый слой отсутствует (скан) — требуется OCR.".into(),
            });
        } else {
            let (clean, f) = SanitizedText::from_untrusted(trimmed);
            redacted += f.len();
            for (bi, line) in clean.as_str().lines().take(60).enumerate() {
                let l = line.trim();
                if l.is_empty() {
                    continue;
                }
                let is_table = l.contains('|') || l.contains('\t');
                let is_heading = !is_table && l.len() <= 80 && (l.starts_with('#') || bi == 0);
                if is_table {
                    table_count += 1;
                }
                if is_heading && headings.len() < 8 {
                    headings.push(l.to_owned());
                }
                blocks.push(PdfBlock {
                    block_id: format!("p{page_no}:b{}", blocks.len() + 1),
                    kind: if is_table {
                        "table"
                    } else if is_heading {
                        "heading"
                    } else {
                        "paragraph"
                    }
                    .into(),
                    text: l.to_owned(),
                });
            }
        }

        pages.push(PdfPageSummary {
            page: page_no,
            char_count: trimmed.chars().count(),
            needs_ocr,
            headings,
            table_count,
            blocks,
        });
    }
    (pages, redacted)
}

fn extract_pdf_tj_text(stream: &str) -> String {
    let mut out = String::new();
    let bytes = stream.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'(' {
            i += 1;
            let mut cur = String::new();
            let mut escaped = false;
            while i < bytes.len() {
                let b = bytes[i];
                i += 1;
                if escaped {
                    match b {
                        b'n' => cur.push('\n'),
                        b't' => cur.push('\t'),
                        _ => cur.push(b as char),
                    }
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b')' {
                    break;
                } else {
                    cur.push(b as char);
                }
            }
            // Only collect strings followed closely by Tj or TJ
            let lookahead = &bytes[i..bytes.len().min(i + 24)];
            if lookahead.windows(2).any(|w| w == b"Tj" || w == b"TJ") || lookahead.contains(&b']') {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&cur);
            }
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_300kb_log_duplicate_code_symbols_pdf_with_scan_and_enforces_stale_revision_and_revocation() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let virt = ContextVirtualizer::new();

        // 1) 300 KB log with thousands of repeated errors + 1 rare fatal root cause + secret redaction!
        let mut log_buf = String::with_capacity(320_000);
        for i in 0..3500 {
            log_buf.push_str(&format!(
                "2026-12-21T10:00:{:02}Z ERROR connection timeout to worker-{} token=sk-ant-api03-1234567890abcdefghijklmnop\n",
                i % 60,
                i
            ));
        }
        log_buf.push_str("2026-12-21T11:00:00Z FATAL disk quota exceeded on /var/lib/vetro\n");
        log_buf.push_str("    at storage::write_page (storage.rs:42)\n");
        std::fs::write(root.join("app.log"), &log_buf).unwrap();

        let t0 = std::time::Instant::now();
        let log_map = virt.build_or_get_map("proj-1", root, "app.log").unwrap();
        assert!(t0.elapsed().as_millis() < 2000);
        assert_eq!(log_map.kind, SourceKind::Log);
        assert!(log_map.size_bytes > 300_000);
        assert!(log_map.secret_findings_redacted > 0);
        assert_eq!(log_map.log_groups[0].severity, "FATAL");
        assert_eq!(log_map.log_groups[0].count, 1);
        assert_eq!(log_map.log_groups[1].count, 3500);
        assert!(!log_map.log_groups[1].first_example.contains("sk-ant-api03-"));

        // Peek specific rare FATAL group occurrence + linked stack!
        let peek_fatal = virt
            .peek(
                "proj-1",
                &format!("{}@{}", log_map.source_id, log_map.revision),
                &PeekRange {
                    group: Some("err:1".into()),
                    occurrence: Some(0),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(peek_fatal.text.contains("disk quota exceeded"));
        assert!(peek_fatal.text.contains("storage.rs:42"));

        // 2) Code file with duplicate symbol names -> unique symbol_ids!
        let code = "use std::io;\nstruct A {\n  fn run() {\n    let x = 1;\n  }\n}\nstruct B {\n  fn run() {\n    let y = 2;\n  }\n}\n";
        std::fs::write(root.join("dup.rs"), code).unwrap();
        let code_map = virt.build_or_get_map("proj-1", root, "dup.rs").unwrap();
        let runs: Vec<&CodeSymbol> = code_map.symbols.iter().filter(|s| s.name == "run").collect();
        assert_eq!(runs.len(), 2);
        assert_ne!(runs[0].symbol_id, runs[1].symbol_id);
        assert_eq!(runs[0].parent.as_deref(), Some("A"));
        assert_eq!(runs[1].parent.as_deref(), Some("B"));

        // Peek second `run` by unique symbol_id!
        let p2 = virt
            .peek(
                "proj-1",
                &format!("{}@{}", code_map.source_id, code_map.revision),
                &PeekRange {
                    symbol: Some(runs[1].symbol_id.clone()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(p2.text.contains("let y = 2"));

        // Stale revision detection after modifying dup.rs!
        std::fs::write(root.join("dup.rs"), format!("{code}// modified\n")).unwrap();
        let stale = virt.peek(
            "proj-1",
            &format!("{}@{}", code_map.source_id, code_map.revision),
            &PeekRange {
                lines: Some([1, 2]),
                ..Default::default()
            },
        );
        assert!(stale.is_err());
        assert_ne!(stale.unwrap_err().updated_map.revision, code_map.revision);

        // 3) PDF with text/table page + scanned image-only page!
        let pdf = b"%PDF-1.4\n1 0 obj << /Type /Page >> endobj\n2 0 obj << /Length 60 >> stream\nBT (Report Title) Tj (ColA | ColB) Tj ET\nendstream endobj\n3 0 obj << /Type /Page >> endobj\n4 0 obj << /Length 12 >> stream\n/Image1 Do\nendstream endobj\n%%EOF";
        std::fs::write(root.join("report.pdf"), pdf).unwrap();
        let pdf_map = virt.build_or_get_map("proj-1", root, "report.pdf").unwrap();
        assert_eq!(pdf_map.kind, SourceKind::Pdf);
        assert_eq!(pdf_map.pdf_pages.len(), 2);
        assert!(!pdf_map.pdf_pages[0].needs_ocr);
        assert_eq!(pdf_map.pdf_pages[0].table_count, 1);
        assert!(pdf_map.pdf_pages[1].needs_ocr);

        let scan_peek = virt
            .peek(
                "proj-1",
                &pdf_map.source_id,
                &PeekRange {
                    page: Some(2),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(scan_peek.text.contains("OCR"));

        // 4) Revoking scope clears derived indexes and blocks further peeks!
        assert!(virt.revoke_scope("proj-1") >= 3);
        assert!(virt.peek("proj-1", &log_map.source_id, &PeekRange::default()).is_err());
    }

    #[test]
    fn peek_continuation_stays_utf8_exact_even_when_secret_redaction_changes_chunk_byte_length() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let virt = ContextVirtualizer::new();

        // Construct UTF-8 text with a 56-byte OpenAI key (redacts to shorter `{{SECRET:...}}`) followed by Cyrillic text > 300 bytes.
        let tail_ru = "Проверка точного продолжения UTF-8 после маскирования секрета!\n".repeat(6);
        let content = format!(
            "Начало файла\nOPENAI_API_KEY=sk-proj-1234567890abcdefghijklmnopqrstuvwxyzABCD\n{tail_ru}"
        );
        std::fs::write(root.join("notes.txt"), content.as_bytes()).unwrap();

        let map = virt.build_or_get_map("proj-c", root, "notes.txt").unwrap();
        let first = virt
            .peek(
                "proj-c",
                &format!("{}@{}", map.source_id, map.revision),
                &PeekRange {
                    bytes: Some([0, content.len()]),
                    max_bytes: Some(260),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(first.truncated);
        assert!(first.secret_findings_redacted >= 1);
        assert!(!first.text.contains("sk-proj-"));

        // Follow continuation chain to the end and verify every chunk is clean UTF-8 without mid-codepoint error!
        let mut combined = first.text.clone();
        let mut next = first.continuation;
        while let Some(r) = next {
            let chunk = virt
                .peek("proj-c", &format!("{}@{}", map.source_id, map.revision), &r)
                .expect("continuation must land on valid UTF-8 boundary");
            combined.push_str(&chunk.text);
            next = chunk.continuation;
        }
        assert!(!combined.contains('\u{FFFD}'));
        assert!(combined.ends_with("после маскирования секрета!\n"));
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn a_range_that_starts_inside_a_secret_shows_none_of_it() {
        let key = concat!("sk-proj-", "1234567890abcdefghijklmnopqrstuvwxyz");
        let text = format!("name=x\n{key}\ntail\n");
        let inside = text.find("abcdef").unwrap();
        let (out, hidden) = redact_range(text.as_bytes(), inside, text.len());
        assert_eq!(hidden, 1);
        assert!(!out.contains("abcdef") && out.ends_with("\ntail\n"), "{out}");

        let pem = "a\n-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcw\nq83vEjRWeJCrze8SNFZ4kA\n-----END PRIVATE KEY-----\nb\n";
        let middle = pem.find("q83v").unwrap();
        let (out, hidden) = redact_range(pem.as_bytes(), middle, middle + 10);
        assert!(hidden == 1 && !out.contains("q83v"), "{out}");
    }

    #[test]
    fn binary_pdf_bytes_and_cyrillic_do_not_panic() {
        let mut pdf = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\xff\xfe\xfd\n1 0 obj\nstream\n".to_vec();
        pdf.extend_from_slice(b"(Hello) Tj\nendstream\n");
        parse_pdf_summary(&pdf);
        for padding in 0..30 {
            extract_pdf_tj_text(&format!("(a){}{}", " ".repeat(padding), "я".repeat(30)));
        }
    }
}
