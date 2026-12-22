//! Copy-Pointer / Byte-Splice Editing (Stage 9: `docs/roadmap/09-workspaces.md#byte-splice`).
//!
//! Allows assembling a file from exact byte/line slices of source files plus only the new text:
//! ```json
//! {
//!   "target": "f7",
//!   "revision": "r-a1b2c3d4e5f6",
//!   "parts": [
//!     {"ref": "f7", "lines": [1, 88]},
//!     {"text": "New line\r\n"},
//!     {"ref": "f7", "lines": [90, 120]}
//!   ]
//! }
//! ```
//! Also accepts the tool-parameter shorthand `<<REF path:12-88>>` ONLY in the `parts` argument
//! (NEVER re-interpreted inside chat text, source files, or inserted literal text blocks).
//!
//! Guarantees:
//! - Exact byte preservation: CRLF, LF, UTF-8 BOM, empty lines, and absence of trailing newline.
//! - Rejects UTF-8 codepoint splits, binary/non-UTF-8 text files, path escapes, symlinks escaping root,
//!   secret spans copied via reference, stale revisions, and concurrent file edits (TOCTOU check).
//! - Atomic write via temporary file in target parent directory preserving existing file permissions.

use crate::trust::sanitize::scan_text;
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Component, Path, PathBuf},
};

pub const MAX_SPLICE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_SPLICE_PARTS: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileMapEntry {
    pub id: String,       // "f1", "f2", ...
    pub path: String,     // normalized forward-slash relative path
    pub revision: String, // "r-<12 hex sha256>"
    pub size_bytes: usize,
    pub lines: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileMap {
    pub entries: Vec<FileMapEntry>,
}

impl FileMap {
    /// Builds a deterministic project file map with short IDs (`f1`..`fN`) and content revisions.
    pub fn build(root: &Path, rel_paths: &[String]) -> Result<Self> {
        let canon = root.canonicalize().context("Папка проекта недоступна")?;
        let mut sorted: Vec<String> = rel_paths.to_vec();
        sorted.sort();
        sorted.dedup();
        let mut entries = Vec::new();
        for (idx, rel) in sorted.into_iter().enumerate() {
            let full = resolve_safe_path(&canon, &rel)?;
            let Ok(bytes) = std::fs::read(&full) else {
                continue;
            };
            if bytes.len() > MAX_SPLICE_BYTES || bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
                continue;
            }
            let lines = line_byte_ranges(&bytes).len();
            entries.push(FileMapEntry {
                id: format!("f{}", idx + 1),
                path: rel,
                revision: revision_hex(&bytes),
                size_bytes: bytes.len(),
                lines,
            });
        }
        Ok(Self { entries })
    }

    pub fn resolve_handle(&self, id_or_path: &str) -> Option<&FileMapEntry> {
        let q = id_or_path.trim().replace('\\', "/");
        let base = q.split_once('@').map_or(q.as_str(), |(b, _)| b.trim());
        self.entries
            .iter()
            .find(|e| e.id == base || e.path == base)
    }

    /// Merges Stage 10 `context_map` source IDs (`code1`, `log2`, `doc3`, ...) so `splice_edit`
    /// accepts the exact same IDs and `id@revision` handles as `peek`.
    pub fn extend_virtual_entries(&mut self, virtual_entries: Vec<FileMapEntry>) {
        for ve in virtual_entries {
            if !self.entries.iter().any(|e| e.id == ve.id) {
                self.entries.push(ve);
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SplicePart {
    Ref {
        #[serde(rename = "ref")]
        source: String,
        #[serde(default)]
        lines: Option<[usize; 2]>, // 1-based inclusive [start, end]
        #[serde(default)]
        bytes: Option<[usize; 2]>, // 0-based half-open [start, end)
    },
    Text {
        text: String,
    },
    Shorthand(String), // ONLY accepted as a top-level item in `parts`: `<<REF path:12-88>>`
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpliceRequest {
    /// File ID (`f7`) or relative path (`src/main.rs`).
    pub target: String,
    /// Required revision (`r-...`) when modifying an existing file; omit or empty for a brand new file.
    #[serde(default)]
    pub revision: Option<String>,
    /// Optional explicit revision pins per source (`{ "f7": "r-..." }`).
    #[serde(default)]
    pub source_revisions: BTreeMap<String, String>,
    /// Structured sequence of references and literal text blocks.
    pub parts: Vec<SplicePart>,
    /// Allow repeated identical source slices (e.g. report assembly). Still shown in diff.
    #[serde(default)]
    pub allow_duplicate_ranges: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplicePlan {
    pub target_rel: String,
    pub target_full: PathBuf,
    pub old_bytes: Option<Vec<u8>>,
    pub assembled_bytes: Vec<u8>,
    pub new_revision: String,
    pub source_hashes: BTreeMap<String, String>,
    pub target_hash_before: Option<String>,
    pub copied_bytes: usize,
    pub inserted_bytes: usize,
    pub duplicate_range_warnings: Vec<String>,
}

pub fn revision_hex(bytes: &[u8]) -> String {
    format!("r-{}", &hex::encode(Sha256::digest(bytes))[..12])
}

/// Computes exact half-open byte ranges `[start, end)` for every 1-based line in `bytes`.
/// Preserves original line endings (`\r\n` or `\n`), UTF-8 BOM on line 1, empty lines,
/// and absence of a trailing newline on the final line.
pub fn line_byte_ranges(bytes: &[u8]) -> Vec<(usize, usize)> {
    if bytes.is_empty() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut start = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            ranges.push((start, i + 1));
            start = i + 1;
        }
    }
    if start < bytes.len() {
        ranges.push((start, bytes.len()));
    }
    ranges
}

fn resolve_safe_path(canon_root: &Path, raw: &str) -> Result<PathBuf> {
    let clean = raw.trim().replace('\\', "/");
    ensure!(
        !clean.is_empty() && !clean.contains(':') && !clean.contains('\0'),
        "Недопустимый путь: «{raw}»"
    );
    let mut rel = PathBuf::new();
    for comp in Path::new(&clean).components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(p) => {
                let s = p.to_str().ok_or_else(|| anyhow!("Некорректный UTF-8 в пути"))?;
                ensure!(!crate::workspaces::store::is_unsafe_component(s), "Доступ к .git запрещён");
                rel.push(p);
            }
            _ => bail!("Путь выходит за пределы проекта: «{raw}»"),
        }
    }
    ensure!(!rel.as_os_str().is_empty(), "Пустой путь");
    let full = canon_root.join(&rel);
    // Reject symlinks escaping project root along existing prefix.
    if let Some(existing) = full.ancestors().find(|p| p.symlink_metadata().is_ok()) {
        if existing.starts_with(canon_root) {
            let meta = std::fs::symlink_metadata(existing)?;
            ensure!(!meta.file_type().is_symlink(), "Симлинки запрещены для splice_edit");
            ensure!(
                existing.canonicalize().is_ok_and(|c| c.starts_with(canon_root)),
                "Выход за пределы проекта через ссылку запрещён"
            );
        }
    }
    Ok(full)
}

fn parse_shorthand_part(s: &str) -> Result<(String, usize, usize)> {
    let trimmed = s.trim();
    let inner = trimmed
        .strip_prefix("<<REF ")
        .and_then(|rest| rest.strip_suffix(">>"))
        .ok_or_else(|| {
            anyhow!(
                "Строковый элемент parts должен быть ссылкой формата <<REF path:start-end>> (для буквального текста используйте {{\"text\": ...}})"
            )
        })?;
    let (src, range) = inner
        .rsplit_once(':')
        .ok_or_else(|| anyhow!("Некорректный формат ссылки: {trimmed}"))?;
    let (a, b) = range
        .split_once('-')
        .ok_or_else(|| anyhow!("Некорректный диапазон строк в ссылке: {trimmed}"))?;
    let start: usize = a.trim().parse().context("Некорректный номер начальной строки")?;
    let end: usize = b.trim().parse().context("Некорректный номер конечной строки")?;
    Ok((src.trim().to_owned(), start, end))
}

fn validate_text_utf8(bytes: &[u8], label: &str) -> Result<()> {
    ensure!(
        !bytes.contains(&0),
        "Файл «{label}» является бинарным: текстовый splice_edit отклонён"
    );
    ensure!(
        std::str::from_utf8(bytes).is_ok(),
        "Файл «{label}» не в кодировке UTF-8: текстовый splice_edit отклонён"
    );
    Ok(())
}

/// Validates every reference, revision, UTF-8 boundary, secret filter, and assembles the exact
/// output bytes in memory without modifying the filesystem yet.
pub fn plan_splice(
    project_root: &Path,
    file_map: Option<&FileMap>,
    req: &SpliceRequest,
) -> Result<SplicePlan> {
    ensure!(
        !req.parts.is_empty() && req.parts.len() <= MAX_SPLICE_PARTS,
        "Число частей parts должно быть от 1 до {MAX_SPLICE_PARTS}"
    );
    let canon_root = project_root.canonicalize().context("Папка проекта недоступна")?;

    let resolve_id = |raw: &str| -> Result<(String, Option<String>)> {
        let trimmed = raw.trim();
        let (base, inline_rev) = match trimmed.split_once('@') {
            Some((b, r)) if !r.trim().is_empty() => (b.trim(), Some(r.trim().to_owned())),
            _ => (trimmed, None),
        };
        if let Some(map) = file_map {
            if let Some(entry) = map.resolve_handle(base) {
                if let Some(ref ir) = inline_rev {
                    ensure!(
                        ir == &entry.revision,
                        "Устаревшая ссылка «{raw}»: в карте ревизия {}, запрошена {ir}",
                        entry.revision
                    );
                }
                return Ok((entry.path.clone(), Some(inline_rev.unwrap_or_else(|| entry.revision.clone()))));
            }
        }
        Ok((base.replace('\\', "/"), inline_rev))
    };

    let (target_rel, map_target_rev) = resolve_id(&req.target)?;
    let target_full = resolve_safe_path(&canon_root, &target_rel)?;

    // Check target existing bytes & revision pin!
    let old_bytes = if target_full.exists() {
        let b = std::fs::read(&target_full)?;
        validate_text_utf8(&b, &target_rel)?;
        Some(b)
    } else {
        None
    };
    let target_hash_before = old_bytes.as_deref().map(|b| hex::encode(Sha256::digest(b)));
    if let Some(ref existing) = old_bytes {
        let cur_rev = revision_hex(existing);
        if let Some(expected) = req
            .revision
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or(map_target_rev.as_deref())
        {
            ensure!(
                expected == cur_rev,
                "Конфликт ревизии цели «{target_rel}»: ожидалась {expected}, на диске {cur_rev}. Запросите новую карту файлов."
            );
        }
    } else if let Some(expected) = req.revision.as_deref().filter(|s| !s.trim().is_empty()) {
        bail!("Конфликт ревизии: файл «{target_rel}» отсутствует (ожидалась ревизия {expected})");
    }

    // Cache loaded source files once so all refs in this operation read one frozen snapshot!
    let mut loaded_sources: HashMap<String, (Vec<u8>, Vec<(usize, usize)>, String)> = HashMap::new();
    let mut source_hashes: BTreeMap<String, String> = BTreeMap::new();
    let mut seen_ranges: HashMap<(String, usize, usize), usize> = HashMap::new();
    let mut duplicate_range_warnings = Vec::new();
    let mut prev_target_end: Option<usize> = None;

    let mut out = Vec::new();
    let mut copied_bytes = 0usize;
    let mut inserted_bytes = 0usize;

    for part in &req.parts {
        match part {
            SplicePart::Text { text } => {
                // Note: literal text is NEVER scanned for <<REF ...>> markers!
                ensure!(
                    scan_text(text, 0, &[]).is_empty(),
                    "Вставляемый текст содержит неразрешённый секрет: операция заблокирована"
                );
                let b = text.as_bytes();
                ensure!(
                    out.len().saturating_add(b.len()) <= MAX_SPLICE_BYTES,
                    "Результат splice_edit превышает лимит {} байт",
                    MAX_SPLICE_BYTES
                );
                out.extend_from_slice(b);
                inserted_bytes += b.len();
            }
            SplicePart::Ref { source, lines, bytes } => {
                let (src_rel, map_src_rev) = resolve_id(source)?;
                let (src_bytes, src_lines, src_rev) = load_source_cached(
                    &canon_root,
                    &src_rel,
                    &mut loaded_sources,
                    &mut source_hashes,
                )?;
                if let Some(expected) = req
                    .source_revisions
                    .get(source)
                    .or_else(|| req.source_revisions.get(&src_rel))
                    .map(String::as_str)
                    .or(map_src_rev.as_deref())
                {
                    ensure!(
                        expected == src_rev,
                        "Устаревшая ссылка на «{src_rel}»: ожидалась ревизия {expected}, текущая {src_rev}"
                    );
                }

                let (b_start, b_end) = match (lines, bytes) {
                    (Some([s, e]), None) => {
                        ensure!(
                            *s >= 1 && *e >= *s && *e <= src_lines.len(),
                            "Диапазон строк [{s}, {e}] вне файла «{src_rel}» (всего строк: {})",
                            src_lines.len()
                        );
                        (src_lines[*s - 1].0, src_lines[*e - 1].1)
                    }
                    (None, Some([s, e])) => {
                        ensure!(
                            *s <= *e && *e <= src_bytes.len(),
                            "Диапазон байтов [{s}, {e}) вне файла «{src_rel}» (размер: {})",
                            src_bytes.len()
                        );
                        let src_str = std::str::from_utf8(src_bytes)?;
                        ensure!(
                            src_str.is_char_boundary(*s) && src_str.is_char_boundary(*e),
                            "Диапазон байтов [{s}, {e}) разрывает символ UTF-8 в «{src_rel}»"
                        );
                        (*s, *e)
                    }
                    _ => bail!("В ссылке ref укажите ровно одно поле: lines или bytes"),
                };

                let slice = &src_bytes[b_start..b_end];
                // Never allow copying secret spans via copy-pointer reference!
                if let Ok(slice_str) = std::str::from_utf8(slice) {
                    ensure!(
                        scan_text(slice_str, 0, &[]).is_empty(),
                        "Ссылка на «{src_rel}» [{b_start}..{b_end}] содержит секрет: копирование через ссылку запрещено"
                    );
                }
                let count = seen_ranges
                    .entry((src_rel.clone(), b_start, b_end))
                    .and_modify(|c| *c += 1)
                    .or_insert(1);
                if *count > 1 {
                    ensure!(
                        req.allow_duplicate_ranges,
                        "Повторная вставка диапазона {src_rel}[{b_start}..{b_end}] отклонена: укажите allow_duplicate_ranges=true для намеренного повтора"
                    );
                    duplicate_range_warnings.push(format!(
                        "Повторная вставка диапазона {src_rel}[{b_start}..{b_end}]"
                    ));
                }
                if src_rel == target_rel {
                    if let Some(pe) = prev_target_end {
                        if b_start < pe {
                            duplicate_range_warnings.push(format!(
                                "Перестановка диапазона {src_rel}[{b_start}..{b_end}] (после байта {pe})"
                            ));
                        } else if b_start > pe {
                            duplicate_range_warnings.push(format!(
                                "Пропущен исходный фрагмент {src_rel}[{pe}..{b_start}]"
                            ));
                        }
                    }
                    prev_target_end = Some(b_end);
                }
                ensure!(
                    out.len().saturating_add(slice.len()) <= MAX_SPLICE_BYTES,
                    "Результат splice_edit превышает лимит {} байт",
                    MAX_SPLICE_BYTES
                );
                out.extend_from_slice(slice);
                copied_bytes += slice.len();
            }
            SplicePart::Shorthand(raw) => {
                let (src_token, start_line, end_line) = parse_shorthand_part(raw)?;
                let (src_rel, map_src_rev) = resolve_id(&src_token)?;
                let (src_bytes, src_lines, src_rev) = load_source_cached(
                    &canon_root,
                    &src_rel,
                    &mut loaded_sources,
                    &mut source_hashes,
                )?;
                if let Some(expected) = req
                    .source_revisions
                    .get(&src_token)
                    .or_else(|| req.source_revisions.get(&src_rel))
                    .map(String::as_str)
                    .or(map_src_rev.as_deref())
                {
                    ensure!(
                        expected == src_rev,
                        "Устаревшая ссылка на «{src_rel}»: ожидалась ревизия {expected}, текущая {src_rev}"
                    );
                }
                ensure!(
                    start_line >= 1 && end_line >= start_line && end_line <= src_lines.len(),
                    "Диапазон строк [{start_line}, {end_line}] вне файла «{src_rel}» (всего строк: {})",
                    src_lines.len()
                );
                let b_start = src_lines[start_line - 1].0;
                let b_end = src_lines[end_line - 1].1;
                let slice = &src_bytes[b_start..b_end];
                if let Ok(slice_str) = std::str::from_utf8(slice) {
                    ensure!(
                        scan_text(slice_str, 0, &[]).is_empty(),
                        "Ссылка {raw} содержит секрет: копирование через ссылку запрещено"
                    );
                }
                let count = seen_ranges
                    .entry((src_rel.clone(), b_start, b_end))
                    .and_modify(|c| *c += 1)
                    .or_insert(1);
                if *count > 1 {
                    ensure!(
                        req.allow_duplicate_ranges,
                        "Повторная вставка диапазона {src_rel}[{b_start}..{b_end}] отклонена: укажите allow_duplicate_ranges=true для намеренного повтора"
                    );
                    duplicate_range_warnings.push(format!(
                        "Повторная вставка диапазона {src_rel}[{b_start}..{b_end}]"
                    ));
                }
                if src_rel == target_rel {
                    if let Some(pe) = prev_target_end {
                        if b_start < pe {
                            duplicate_range_warnings.push(format!(
                                "Перестановка диапазона {src_rel}[{b_start}..{b_end}] (после байта {pe})"
                            ));
                        } else if b_start > pe {
                            duplicate_range_warnings.push(format!(
                                "Пропущен исходный фрагмент {src_rel}[{pe}..{b_start}]"
                            ));
                        }
                    }
                    prev_target_end = Some(b_end);
                }
                ensure!(
                    out.len().saturating_add(slice.len()) <= MAX_SPLICE_BYTES,
                    "Результат splice_edit превышает лимит {} байт",
                    MAX_SPLICE_BYTES
                );
                out.extend_from_slice(slice);
                copied_bytes += slice.len();
            }
        }
    }

    // Final output must be valid UTF-8 text.
    validate_text_utf8(&out, &target_rel)?;
    let new_revision = revision_hex(&out);

    Ok(SplicePlan {
        target_rel,
        target_full,
        old_bytes,
        assembled_bytes: out,
        new_revision,
        source_hashes,
        target_hash_before,
        copied_bytes,
        inserted_bytes,
        duplicate_range_warnings,
    })
}

fn load_source_cached<'a>(
    canon_root: &Path,
    src_rel: &str,
    cache: &'a mut HashMap<String, (Vec<u8>, Vec<(usize, usize)>, String)>,
    hashes: &mut BTreeMap<String, String>,
) -> Result<&'a (Vec<u8>, Vec<(usize, usize)>, String)> {
    if !cache.contains_key(src_rel) {
        let full = resolve_safe_path(canon_root, src_rel)?;
        let bytes = std::fs::read(&full)
            .with_context(|| format!("Не удалось прочитать исходный файл «{src_rel}»"))?;
        ensure!(
            bytes.len() <= MAX_SPLICE_BYTES,
            "Исходный файл «{src_rel}» больше лимита {} байт",
            MAX_SPLICE_BYTES
        );
        validate_text_utf8(&bytes, src_rel)?;
        let sha = hex::encode(Sha256::digest(&bytes));
        let rev = revision_hex(&bytes);
        let ranges = line_byte_ranges(&bytes);
        hashes.insert(src_rel.to_owned(), sha);
        cache.insert(src_rel.to_owned(), (bytes, ranges, rev));
    }
    Ok(cache.get(src_rel).unwrap())
}

/// Atomically publishes a validated `SplicePlan` after re-verifying every source & target hash
/// right before persistence (eliminating TOCTOU races), preserving existing file permissions.
pub fn commit_splice(project_root: &Path, plan: &SplicePlan) -> Result<()> {
    let canon_root = project_root.canonicalize().context("Папка проекта недоступна")?;

    // Re-verify all source hashes right before publish!
    for (rel, expected_sha) in &plan.source_hashes {
        let full = resolve_safe_path(&canon_root, rel)?;
        let cur = std::fs::read(&full)
            .with_context(|| format!("Конфликт: исходный файл «{rel}» исчез перед записью"))?;
        let cur_sha = hex::encode(Sha256::digest(&cur));
        ensure!(
            &cur_sha == expected_sha,
            "Конфликт: исходный файл «{rel}» изменился до публикации. Запросите новую карту файлов."
        );
    }

    // Re-verify target hash right before publish!
    let cur_target = std::fs::read(&plan.target_full).ok();
    let cur_target_sha = cur_target.as_deref().map(|b| hex::encode(Sha256::digest(b)));
    ensure!(
        cur_target_sha == plan.target_hash_before,
        "Конфликт: целевой файл «{}» изменился до публикации.",
        plan.target_rel
    );

    let existing_perms = std::fs::metadata(&plan.target_full)
        .ok()
        .map(|m| m.permissions());

    let parent = plan
        .target_full
        .parent()
        .ok_or_else(|| anyhow!("Нет родительской папки для {}", plan.target_rel))?;
    std::fs::create_dir_all(parent)?;

    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    std::io::Write::write_all(&mut tmp, &plan.assembled_bytes)?;
    tmp.as_file().sync_all()?;
    if let Some(perms) = existing_perms {
        let _ = std::fs::set_permissions(tmp.path(), perms);
    }
    tmp.persist(&plan.target_full)
        .map_err(|e| anyhow!("Атомарная запись «{}» не удалась: {}", plan.target_rel, e.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_bom_crlf_empty_lines_no_trailing_nl_and_literal_ref_markers() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        // File with UTF-8 BOM + CRLF + empty line + literal <<REF ...>> text + multibyte UTF-8 + NO trailing newline!
        let original: Vec<u8> = [
            "\u{FEFF}Первая строка\r\n".as_bytes(),
            "\r\n".as_bytes(),
            "Литерал <<REF doc.txt:1-1>> не должен раскрываться\r\n".as_bytes(),
            "Старая строка 4\r\n".as_bytes(),
            "Финал без переноса — проверка UTF-8".as_bytes(),
        ]
        .concat();
        std::fs::write(root.join("doc.txt"), &original).unwrap();

        let map = FileMap::build(root, &["doc.txt".into()]).unwrap();
        assert_eq!(map.entries.len(), 1);
        assert_eq!(map.entries[0].id, "f1");
        assert_eq!(map.entries[0].lines, 5);

        let req = SpliceRequest {
            target: "f1".into(),
            revision: Some(map.entries[0].revision.clone()),
            source_revisions: BTreeMap::new(),
            parts: vec![
                SplicePart::Ref {
                    source: "f1".into(),
                    lines: Some([1, 3]),
                    bytes: None,
                },
                SplicePart::Text {
                    text: "Новая строка 4 <<REF f1:1-1>>\r\n".into(),
                },
                SplicePart::Shorthand("<<REF f1:5-5>>".into()),
            ],
            allow_duplicate_ranges: false,
        };

        let plan = plan_splice(root, Some(&map), &req).unwrap();
        commit_splice(root, &plan).unwrap();

        let expected: Vec<u8> = [
            "\u{FEFF}Первая строка\r\n".as_bytes(),
            "\r\n".as_bytes(),
            "Литерал <<REF doc.txt:1-1>> не должен раскрываться\r\n".as_bytes(),
            "Новая строка 4 <<REF f1:1-1>>\r\n".as_bytes(),
            "Финал без переноса — проверка UTF-8".as_bytes(),
        ]
        .concat();
        assert_eq!(std::fs::read(root.join("doc.txt")).unwrap(), expected);
    }

    #[test]
    fn rejects_utf8_split_binary_stale_revision_secret_copy_and_toctou_race() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        // 1) UTF-8 mid-codepoint byte split MUST be rejected.
        std::fs::write(root.join("utf8.txt"), "Привет\n".as_bytes()).unwrap();
        let bad_utf8 = SpliceRequest {
            target: "out.txt".into(),
            revision: None,
            source_revisions: BTreeMap::new(),
            parts: vec![SplicePart::Ref {
                source: "utf8.txt".into(),
                lines: None,
                bytes: Some([0, 1]), // splits 2-byte Cyrillic 'П'
            }],
            allow_duplicate_ranges: false,
        };
        assert!(plan_splice(root, None, &bad_utf8).is_err());

        // 2) Binary file MUST be rejected.
        std::fs::write(root.join("bin.dat"), b"\x00\x01\x02\xFF").unwrap();
        let bin_req = SpliceRequest {
            target: "out.txt".into(),
            revision: None,
            source_revisions: BTreeMap::new(),
            parts: vec![SplicePart::Ref {
                source: "bin.dat".into(),
                lines: None,
                bytes: Some([0, 2]),
            }],
            allow_duplicate_ranges: false,
        };
        assert!(plan_splice(root, None, &bin_req).is_err());

        // 3) Stale revision MUST be rejected.
        let stale = SpliceRequest {
            target: "utf8.txt".into(),
            revision: Some("r-000000000000".into()),
            source_revisions: BTreeMap::new(),
            parts: vec![SplicePart::Text { text: "x".into() }],
            allow_duplicate_ranges: false,
        };
        assert!(plan_splice(root, None, &stale).is_err());

        // 4) Copying a secret span via ref MUST be blocked!
        std::fs::write(
            root.join("secret.txt"),
            b"safe line\nOPENAI_API_KEY=sk-proj-1234567890abcdefghijklmnopqrstuvwxyz\n",
        )
        .unwrap();
        let copy_secret = SpliceRequest {
            target: "leak.txt".into(),
            revision: None,
            source_revisions: BTreeMap::new(),
            parts: vec![SplicePart::Ref {
                source: "secret.txt".into(),
                lines: Some([2, 2]),
                bytes: None,
            }],
            allow_duplicate_ranges: false,
        };
        assert!(plan_splice(root, None, &copy_secret).is_err());

        // 5) TOCTOU: concurrent change to target between plan & commit MUST abort publish!
        let map = FileMap::build(root, &["utf8.txt".into()]).unwrap();
        let ok_req = SpliceRequest {
            target: "f1".into(),
            revision: Some(map.entries[0].revision.clone()),
            source_revisions: BTreeMap::new(),
            parts: vec![SplicePart::Text { text: "Updated\n".into() }],
            allow_duplicate_ranges: false,
        };
        let plan = plan_splice(root, Some(&map), &ok_req).unwrap();
        std::fs::write(root.join("utf8.txt"), b"Concurrent external edit!\n").unwrap();
        assert!(commit_splice(root, &plan).is_err());
        assert_eq!(std::fs::read(root.join("utf8.txt")).unwrap(), b"Concurrent external edit!\n");
    }

    #[test]
    fn supports_context_map_handles_enforces_duplicate_range_flag_and_blocks_source_toctou() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("mod_a.rs"), "fn alpha() {}\nfn beta() {}\n").unwrap();

        let mut map = FileMap::build(root, &["mod_a.rs".into()]).unwrap();
        let rev = map.entries[0].revision.clone();
        map.extend_virtual_entries(vec![FileMapEntry {
            id: "code1".into(),
            path: "mod_a.rs".into(),
            revision: rev.clone(),
            size_bytes: 27,
            lines: 2,
        }]);

        // Duplicate range without `allow_duplicate_ranges: true` MUST be rejected.
        let dup_blocked = SpliceRequest {
            target: "report.md".into(),
            revision: None,
            source_revisions: BTreeMap::new(),
            parts: vec![
                SplicePart::Ref {
                    source: format!("code1@{rev}"),
                    lines: Some([1, 1]),
                    bytes: None,
                },
                SplicePart::Ref {
                    source: "code1".into(),
                    lines: Some([1, 1]),
                    bytes: None,
                },
            ],
            allow_duplicate_ranges: false,
        };
        assert!(plan_splice(root, Some(&map), &dup_blocked).is_err());

        // With `allow_duplicate_ranges: true`, report assembly succeeds and records warning.
        let mut dup_ok = dup_blocked;
        dup_ok.allow_duplicate_ranges = true;
        let plan = plan_splice(root, Some(&map), &dup_ok).unwrap();
        assert_eq!(plan.duplicate_range_warnings.len(), 1);

        // Source TOCTOU: modifying referenced source `mod_a.rs` before `commit_splice` MUST abort!
        std::fs::write(root.join("mod_a.rs"), "fn tampered() {}\n").unwrap();
        assert!(commit_splice(root, &plan).is_err());
        assert!(!root.join("report.md").exists());
    }
}
