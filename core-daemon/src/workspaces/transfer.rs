//! Portable Encrypted Project Transfer Format (Stage 9: `docs/roadmap/09-workspaces.md`).
//!
//! Pure Rust portable workspace delta bundle inspired by Factory-AI/vfs (no external CLI):
//! - Captures separately:
//!   1. `base_commit` pin & branch name
//!   2. `index_entries` (staged changes relative to HEAD: add/modify/delete/rename/mode)
//!   3. `worktree_entries` (working-tree changes relative to index: modify/delete/mode/binary)
//!   4. `untracked_entries` (explicitly allow-listed untracked files only)
//! - Content-addressed SHA-256 compressed chunks (64 KiB) enabling resumable transfer by missing hashes.
//! - Excludes by default: `.env*`, secrets (via Stage 8 `sanitize_text`), caches (`node_modules`,
//!   `target`, `build`, `.gradle`, etc.), logs, nested `.git` repos, symlinks escaping root, absolute paths.
//! - Detects case-folding collisions (e.g. `Readme.md` vs `readme.md` for Windows/macOS portability),
//!   records git submodules & LFS pointers safely without corrupting them.
//! - Encrypts transfer payload to recipient host's X25519 key via RFC 9180 HPKE (`trust::hpke`) and
//!   verifies P-256 manifest signature before unpacking into a temporary isolated staging folder.
//! - Never transfers old permits, timers, or secret keys; never runs git hooks; rejects duplicate imports!

use crate::{
    db::Database,
    trust::{
        cbor::{self, Cbor},
        hpke,
        protocol::{TrustEnvelope, OP_HITL_APPROVE, PROTOCOL_DOMAIN, PROTOCOL_VERSION},
        sanitize::scan_text,
    },
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::Engine;
use flate2::{read::ZlibDecoder, write::ZlibEncoder, Compression};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    process::Command,
};
use uuid::Uuid;

pub const TRANSFER_FORMAT_VERSION: u64 = 1;
pub const CHUNK_SIZE_BYTES: usize = 64 * 1024;
const HPKE_INFO_TRANSFER: &[u8] = b"vetro.workspace.transfer.v1";

const DEFAULT_EXCLUDED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    "__pycache__",
    ".venv",
    ".gradle",
    ".vetro-logs",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChunkRef {
    pub sha256: String,
    pub raw_size: usize,
    pub compressed_size: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeltaEntry {
    pub path: String,
    #[serde(default)]
    pub old_path: Option<String>, // populated for renames
    /// "add" | "modify" | "delete" | "rename" | "submodule" | "lfs_pointer"
    pub kind: String,
    pub mode: u32,
    pub is_binary: bool,
    pub size_bytes: usize,
    pub sha256: String,
    pub chunks: Vec<ChunkRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferManifest {
    pub version: u64,
    pub transfer_id: String,
    pub project_id: String,
    pub branch_name: Option<String>,
    pub base_commit: Option<String>,
    pub cursor: Option<String>,
    pub created_at_ms: i64,
    pub index_entries: Vec<DeltaEntry>,
    pub worktree_entries: Vec<DeltaEntry>,
    pub untracked_entries: Vec<DeltaEntry>,
    pub excluded_paths: Vec<String>,
    pub total_raw_bytes: u64,
    pub chunk_hashes: Vec<String>,
}

impl TransferManifest {
    /// Deterministic CBOR SHA-256 digest of the manifest for signing & tamper verification.
    pub fn canonical_hash(&self) -> Result<[u8; 32]> {
        let json_bytes = serde_json::to_vec(self)?;
        let map = Cbor::map_from_text(vec![
            ("base_commit", Cbor::Text(self.base_commit.clone().unwrap_or_default())),
            ("chunk_count", Cbor::Uint(self.chunk_hashes.len() as u64)),
            ("manifest_sha256", Cbor::Bytes(Sha256::digest(&json_bytes).to_vec())),
            ("project_id", Cbor::Text(self.project_id.clone())),
            ("transfer_id", Cbor::Text(self.transfer_id.clone())),
            ("v", Cbor::Uint(self.version)),
        ])?;
        let encoded = cbor::encode(&map);
        Ok(Sha256::digest(&encoded).into())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportOptions {
    pub project_id: String,
    #[serde(default)]
    pub cursor: Option<String>,
    /// Explicitly allow-listed untracked relative paths to include.
    #[serde(default)]
    pub allowed_untracked: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct BuiltTransferBundle {
    pub manifest: TransferManifest,
    /// chunk_sha256 -> zlib-compressed bytes
    pub chunks: BTreeMap<String, Vec<u8>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedTransferEnvelope {
    pub transfer_id: String,
    pub manifest: TransferManifest,
    pub manifest_hash_hex: String,
    /// HPKE encapsulated key (32 bytes base64) for recipient host's X25519 key.
    pub hpke_enc_b64: String,
    /// HPKE-encrypted JSON map `{ chunk_sha256: base64(zlib_bytes) }`.
    pub hpke_ciphertext_b64: String,
    /// Optional phone-signed P-256 TrustEnvelope (required in protected mode).
    #[serde(default)]
    pub signed_envelope_b64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StagedImportReport {
    pub transfer_id: String,
    pub staging_dir: String,
    pub base_commit_matches: bool,
    pub manifest_base_commit: Option<String>,
    pub target_head_commit: Option<String>,
    pub index_changes: usize,
    pub worktree_changes: usize,
    pub untracked_files: usize,
    pub conflicts: Vec<String>,
}

pub fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS workspace_transfers (
            transfer_id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            direction TEXT NOT NULL, -- 'export' | 'import'
            manifest_json TEXT NOT NULL,
            manifest_hash_hex TEXT NOT NULL,
            status TEXT NOT NULL,    -- 'uploading' | 'staged' | 'published' | 'rejected'
            staging_dir TEXT,
            created_at_ms INTEGER NOT NULL,
            updated_at_ms INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS workspace_transfer_chunks (
            transfer_id TEXT NOT NULL,
            chunk_sha256 TEXT NOT NULL,
            compressed_bytes BLOB NOT NULL,
            raw_size INTEGER NOT NULL,
            PRIMARY KEY (transfer_id, chunk_sha256)
        );
        "#,
    )?;
    Ok(())
}

fn run_git(root: &Path, args: &[&str]) -> Option<std::process::Output> {
    let mut cmd = Command::new("git");
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x08000000);
    cmd.current_dir(root)
        // Never execute git hooks or external diff/smudge filters!
        .args(["-c", "core.hooksPath=/dev/null", "-c", "core.autocrlf=false", "-c", "core.fsmonitor=false"])
        .args(args)
        .output()
        .ok()
}

/// Uncommitted work larger than this is not a plausible transfer.
const MAX_TRANSFER_BYTES: usize = 2 * 1024 * 1024 * 1024;

/// `transfer_id` names the staging folder, so only the form the exporter produces is accepted.
fn ensure_transfer_id(id: &str) -> Result<()> {
    ensure!(
        id.strip_prefix("tr-").is_some_and(|h| h.len() == 32 && h.bytes().all(|b| b.is_ascii_hexdigit())),
        "Недопустимый идентификатор переноса"
    );
    Ok(())
}

/// Never inflates more than one chunk, whatever the sender claims.
fn inflate_chunk(compressed: &[u8]) -> Result<Vec<u8>> {
    let mut raw = Vec::new();
    ZlibDecoder::new(compressed).take(CHUNK_SIZE_BYTES as u64 + 1).read_to_end(&mut raw)?;
    ensure!(raw.len() <= CHUNK_SIZE_BYTES, "Блок переноса больше допустимого");
    Ok(raw)
}

/// Reads a staged file and checks it is still the one the manifest (and the approval) described.
fn staged_bytes(dir: &Path, rel: &str, expected_sha: &str) -> Result<Vec<u8>> {
    let bytes = std::fs::read(dir.join(rel))?;
    ensure!(
        hex::encode(Sha256::digest(&bytes)) == expected_sha,
        "Распакованный файл «{rel}» изменился после проверки"
    );
    Ok(bytes)
}

/// What a phone approves when it allows a publish: the manifest itself and what it will do.
pub fn publish_binding(db: &Database, transfer_id: &str) -> Result<(String, String)> {
    db.with_conn(|conn| {
        let (hash, json): (String, String) = conn.query_row(
            "SELECT manifest_hash_hex, manifest_json FROM workspace_transfers WHERE transfer_id=?1",
            [transfer_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let manifest: TransferManifest = serde_json::from_str(&json)?;
        let entries = manifest
            .index_entries
            .iter()
            .chain(&manifest.worktree_entries)
            .chain(&manifest.untracked_entries);
        let total = entries.clone().count();
        let deletes = entries.filter(|e| e.kind == "delete").count();
        Ok((hash, format!("transfer_id={transfer_id};writes={};deletes={deletes}", total - deletes)))
    })
}

fn normalize_safe_transfer_path(raw: &str) -> Result<String> {
    let s = raw.trim().replace('\\', "/");
    ensure!(
        !s.is_empty() && !s.starts_with('/') && !s.contains(':') && !s.contains('\0'),
        "Абсолютный или недопустимый путь в пакете переноса запрещён: «{raw}»"
    );
    let mut parts = Vec::new();
    for comp in Path::new(&s).components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(p) => {
                let name = p.to_str().ok_or_else(|| anyhow!("Некорректный UTF-8 в пути"))?;
                ensure!(!crate::workspaces::store::is_unsafe_component(name), "Файлы .git не переносятся");
                parts.push(name.to_owned());
            }
            _ => bail!("Выход за корень проекта запрещён: «{raw}»"),
        }
    }
    ensure!(!parts.is_empty(), "Пустой путь");
    Ok(parts.join("/"))
}

fn is_excluded_by_default(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    let segments: Vec<&str> = lower.split('/').collect();
    if segments.iter().any(|seg| DEFAULT_EXCLUDED_DIRS.contains(seg)) {
        return true;
    }
    if let Some(file) = segments.last() {
        if *file == ".env"
            || file.starts_with(".env.")
            || file.ends_with(".log")
            || file.ends_with(".pem")
            || file.ends_with(".key")
        {
            return true;
        }
    }
    false
}

fn looks_like_lfs_pointer(bytes: &[u8]) -> bool {
    bytes.len() <= 512
        && bytes.starts_with(b"version https://git-lfs.github.com/spec/v1\n")
}

fn contains_secret_bytes(bytes: &[u8]) -> bool {
    if bytes.contains(&0) {
        return false;
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return !scan_text(text, 0, &[]).is_empty();
    }
    false
}

fn chunk_blob(bytes: &[u8], chunk_store: &mut BTreeMap<String, Vec<u8>>) -> Result<Vec<ChunkRef>> {
    let mut refs = Vec::new();
    for slice in bytes.chunks(CHUNK_SIZE_BYTES) {
        let sha = hex::encode(Sha256::digest(slice));
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(slice)?;
        let compressed = enc.finish()?;
        let compressed_size = compressed.len();
        chunk_store.entry(sha.clone()).or_insert(compressed);
        refs.push(ChunkRef {
            sha256: sha,
            raw_size: slice.len(),
            compressed_size,
        });
    }
    Ok(refs)
}

fn reassemble_blob(chunks: &[ChunkRef], store: &HashMap<String, Vec<u8>>, expected_sha: &str, expected_size: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for c in chunks {
        let compressed = store
            .get(&c.sha256)
            .ok_or_else(|| anyhow!("Отсутствует блок {}", c.sha256))?;
        ensure!(
            compressed.len() == c.compressed_size,
            "Повреждён размер сжатого блока {}",
            c.sha256
        );
        let raw = inflate_chunk(compressed)?;
        ensure!(raw.len() == c.raw_size, "Повреждён размер блока {}", c.sha256);
        let actual_sha = hex::encode(Sha256::digest(&raw));
        ensure!(
            actual_sha == c.sha256,
            "Не совпала контрольная сумма блока {} (получено {actual_sha})",
            c.sha256
        );
        out.extend_from_slice(&raw);
    }
    ensure!(out.len() == expected_size, "Размер восстановленного файла не совпадает с манифестом");
    let full_sha = hex::encode(Sha256::digest(&out));
    ensure!(full_sha == expected_sha, "Хэш восстановленного файла не совпадает с манифестом");
    Ok(out)
}

fn check_case_collisions<'a>(paths: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut seen: HashMap<String, String> = HashMap::new();
    for p in paths {
        let key = p.to_ascii_lowercase();
        if let Some(prev) = seen.get(&key) {
            if prev != p {
                bail!("Конфликт регистра путей в пакете переноса: «{prev}» и «{p}»");
            }
        } else {
            seen.insert(key, p.to_owned());
        }
    }
    Ok(())
}

/// Builds a portable, secret-free delta bundle separating Git index (staged), working tree
/// (unstaged), and explicitly allowed untracked files.
pub fn export_project_bundle(project_root: &Path, opts: &ExportOptions, now_ms: i64) -> Result<BuiltTransferBundle> {
    let canon_root = project_root.canonicalize().context("Папка проекта недоступна")?;
    let base_commit = run_git(&canon_root, &["rev-parse", "HEAD"])
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty());
    let branch_name = run_git(&canon_root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty() && s != "HEAD");

    let mut chunks: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut index_entries = Vec::new();
    let mut worktree_entries = Vec::new();
    let mut untracked_entries = Vec::new();
    let mut excluded_paths = Vec::new();
    let mut total_raw_bytes = 0u64;

    // Non-Git plain folder project fallback: pack all safe non-excluded regular files into `worktree_entries`.
    let has_git = canon_root.join(".git").exists();
    if !has_git && base_commit.is_none() {
        fn walk_plain(
            root: &Path,
            dir: &Path,
            chunks: &mut BTreeMap<String, Vec<u8>>,
            worktree_entries: &mut Vec<DeltaEntry>,
            excluded_paths: &mut Vec<String>,
            total_raw_bytes: &mut u64,
        ) -> Result<()> {
            let Ok(rd) = std::fs::read_dir(dir) else {
                return Ok(());
            };
            let mut items: Vec<_> = rd.flatten().collect();
            items.sort_by_key(|e| e.file_name());
            for item in items {
                let p = item.path();
                let Ok(meta) = std::fs::symlink_metadata(&p) else {
                    continue;
                };
                let Ok(rel_os) = p.strip_prefix(root) else {
                    continue;
                };
                let raw_rel = rel_os.to_string_lossy().replace('\\', "/");
                let Ok(rel) = normalize_safe_transfer_path(&raw_rel) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    excluded_paths.push(rel);
                    continue;
                }
                if is_excluded_by_default(&rel) {
                    if meta.is_file() {
                        excluded_paths.push(rel);
                    }
                    continue;
                }
                if meta.is_dir() {
                    if p.join(".git").exists() {
                        excluded_paths.push(rel);
                        continue;
                    }
                    walk_plain(root, &p, chunks, worktree_entries, excluded_paths, total_raw_bytes)?;
                } else if meta.is_file() {
                    let blob = std::fs::read(&p)?;
                    if contains_secret_bytes(&blob) {
                        excluded_paths.push(rel);
                        continue;
                    }
                    let kind = if looks_like_lfs_pointer(&blob) { "lfs_pointer" } else { "add" };
                    let is_binary = blob.contains(&0);
                    let sha = hex::encode(Sha256::digest(&blob));
                    let crefs = chunk_blob(&blob, chunks)?;
                    *total_raw_bytes += blob.len() as u64;
                    worktree_entries.push(DeltaEntry {
                        path: rel,
                        old_path: None,
                        kind: kind.into(),
                        mode: 0o100644,
                        is_binary,
                        size_bytes: blob.len(),
                        sha256: sha,
                        chunks: crefs,
                    });
                }
            }
            Ok(())
        }
        walk_plain(
            &canon_root,
            &canon_root,
            &mut chunks,
            &mut worktree_entries,
            &mut excluded_paths,
            &mut total_raw_bytes,
        )?;
    }

    // 1. Staged changes relative to HEAD (`git diff --cached --name-status -M`).
    if let Some(out) = run_git(&canon_root, &["diff", "--cached", "--name-status", "-M", "-z"]) {
        if out.status.success() {
            let tokens: Vec<&[u8]> = out.stdout.split(|&b| b == 0).filter(|t| !t.is_empty()).collect();
            let mut i = 0;
            while i < tokens.len() {
                let status = String::from_utf8_lossy(tokens[i]);
                i += 1;
                if status.starts_with('R') && i + 1 < tokens.len() {
                    let old_p = normalize_safe_transfer_path(&String::from_utf8_lossy(tokens[i]))?;
                    let new_p = normalize_safe_transfer_path(&String::from_utf8_lossy(tokens[i + 1]))?;
                    i += 2;
                    if is_excluded_by_default(&new_p) {
                        excluded_paths.push(new_p);
                        continue;
                    }
                    let blob = run_git(&canon_root, &["show", &format!(":{new_p}")])
                        .filter(|o| o.status.success())
                        .map(|o| o.stdout)
                        .unwrap_or_default();
                    if contains_secret_bytes(&blob) {
                        excluded_paths.push(new_p);
                        continue;
                    }
                    let is_binary = blob.contains(&0);
                    let sha = hex::encode(Sha256::digest(&blob));
                    let crefs = chunk_blob(&blob, &mut chunks)?;
                    total_raw_bytes += blob.len() as u64;
                    index_entries.push(DeltaEntry {
                        path: new_p,
                        old_path: Some(old_p),
                        kind: "rename".into(),
                        mode: 0o100644,
                        is_binary,
                        size_bytes: blob.len(),
                        sha256: sha,
                        chunks: crefs,
                    });
                } else if i < tokens.len() {
                    let p = normalize_safe_transfer_path(&String::from_utf8_lossy(tokens[i]))?;
                    i += 1;
                    if is_excluded_by_default(&p) {
                        excluded_paths.push(p);
                        continue;
                    }
                    if status.starts_with('D') {
                        index_entries.push(DeltaEntry {
                            path: p,
                            old_path: None,
                            kind: "delete".into(),
                            mode: 0,
                            is_binary: false,
                            size_bytes: 0,
                            sha256: String::new(),
                            chunks: Vec::new(),
                        });
                    } else {
                        let blob = run_git(&canon_root, &["show", &format!(":{p}")])
                            .filter(|o| o.status.success())
                            .map(|o| o.stdout)
                            .unwrap_or_default();
                        if contains_secret_bytes(&blob) {
                            excluded_paths.push(p);
                            continue;
                        }
                        let kind = if looks_like_lfs_pointer(&blob) {
                            "lfs_pointer"
                        } else if status.starts_with('A') {
                            "add"
                        } else {
                            "modify"
                        };
                        let is_binary = blob.contains(&0);
                        let sha = hex::encode(Sha256::digest(&blob));
                        let crefs = chunk_blob(&blob, &mut chunks)?;
                        total_raw_bytes += blob.len() as u64;
                        index_entries.push(DeltaEntry {
                            path: p,
                            old_path: None,
                            kind: kind.into(),
                            mode: 0o100644,
                            is_binary,
                            size_bytes: blob.len(),
                            sha256: sha,
                            chunks: crefs,
                        });
                    }
                }
            }
        }
    }

    // 2. Working tree changes relative to index (`git diff --name-status -z`).
    if let Some(out) = run_git(&canon_root, &["diff", "--name-status", "-z"]) {
        if out.status.success() {
            let tokens: Vec<&[u8]> = out.stdout.split(|&b| b == 0).filter(|t| !t.is_empty()).collect();
            let mut i = 0;
            while i + 1 < tokens.len() {
                let status = String::from_utf8_lossy(tokens[i]);
                let p = normalize_safe_transfer_path(&String::from_utf8_lossy(tokens[i + 1]))?;
                i += 2;
                if is_excluded_by_default(&p) {
                    excluded_paths.push(p);
                    continue;
                }
                let full = canon_root.join(&p);
                if status.starts_with('D') || !full.exists() {
                    worktree_entries.push(DeltaEntry {
                        path: p,
                        old_path: None,
                        kind: "delete".into(),
                        mode: 0,
                        is_binary: false,
                        size_bytes: 0,
                        sha256: String::new(),
                        chunks: Vec::new(),
                    });
                    continue;
                }
                let meta = std::fs::symlink_metadata(&full)?;
                if meta.file_type().is_symlink() {
                    // Reject symlinks escaping root!
                    let resolved = full.canonicalize().ok();
                    if !resolved.as_ref().is_some_and(|r| r.starts_with(&canon_root)) {
                        excluded_paths.push(p);
                        continue;
                    }
                }
                if meta.is_dir() {
                    // Submodule or nested git repository -> record safely without packing nested `.git`
                    if full.join(".git").exists() {
                        worktree_entries.push(DeltaEntry {
                            path: p,
                            old_path: None,
                            kind: "submodule".into(),
                            mode: 0o160000,
                            is_binary: false,
                            size_bytes: 0,
                            sha256: String::new(),
                            chunks: Vec::new(),
                        });
                    }
                    continue;
                }
                let blob = std::fs::read(&full)?;
                if contains_secret_bytes(&blob) {
                    excluded_paths.push(p);
                    continue;
                }
                let kind = if looks_like_lfs_pointer(&blob) {
                    "lfs_pointer"
                } else {
                    "modify"
                };
                let is_binary = blob.contains(&0);
                let sha = hex::encode(Sha256::digest(&blob));
                let crefs = chunk_blob(&blob, &mut chunks)?;
                total_raw_bytes += blob.len() as u64;
                worktree_entries.push(DeltaEntry {
                    path: p,
                    old_path: None,
                    kind: kind.into(),
                    mode: 0o100644,
                    is_binary,
                    size_bytes: blob.len(),
                    sha256: sha,
                    chunks: crefs,
                });
            }
        }
    }

    // 3. Explicitly allowed untracked files ONLY (respecting .gitignore!).
    let allowed_set: BTreeSet<String> = opts
        .allowed_untracked
        .iter()
        .filter_map(|p| normalize_safe_transfer_path(p).ok())
        .collect();
    if !allowed_set.is_empty() {
        if let Some(out) = run_git(&canon_root, &["ls-files", "--others", "--exclude-standard", "-z"]) {
            if out.status.success() {
                for raw in out.stdout.split(|&b| b == 0).filter(|t| !t.is_empty()) {
                    let p = normalize_safe_transfer_path(&String::from_utf8_lossy(raw))?;
                    if !allowed_set.contains(&p) {
                        continue;
                    }
                    if is_excluded_by_default(&p) {
                        excluded_paths.push(p);
                        continue;
                    }
                    let full = canon_root.join(&p);
                    if std::fs::symlink_metadata(&full)
                        .map(|m| m.file_type().is_symlink())
                        .unwrap_or(true)
                    {
                        excluded_paths.push(p);
                        continue;
                    }
                    let blob = std::fs::read(&full)?;
                    if contains_secret_bytes(&blob) {
                        excluded_paths.push(p);
                        continue;
                    }
                    let is_binary = blob.contains(&0);
                    let sha = hex::encode(Sha256::digest(&blob));
                    let crefs = chunk_blob(&blob, &mut chunks)?;
                    total_raw_bytes += blob.len() as u64;
                    untracked_entries.push(DeltaEntry {
                        path: p,
                        old_path: None,
                        kind: "add".into(),
                        mode: 0o100644,
                        is_binary,
                        size_bytes: blob.len(),
                        sha256: sha,
                        chunks: crefs,
                    });
                }
            }
        }
    }

    // Reject case-folding collisions across all entries for Windows/macOS portability!
    check_case_collisions(
        index_entries
            .iter()
            .chain(worktree_entries.iter())
            .chain(untracked_entries.iter())
            .map(|e| e.path.as_str()),
    )?;

    let chunk_hashes: Vec<String> = chunks.keys().cloned().collect();
    let manifest = TransferManifest {
        version: TRANSFER_FORMAT_VERSION,
        transfer_id: format!("tr-{}", Uuid::new_v4().simple()),
        project_id: opts.project_id.clone(),
        branch_name,
        base_commit,
        cursor: opts.cursor.clone(),
        created_at_ms: now_ms,
        index_entries,
        worktree_entries,
        untracked_entries,
        excluded_paths,
        total_raw_bytes,
        chunk_hashes,
    };

    Ok(BuiltTransferBundle { manifest, chunks })
}

/// Encrypts a bundle's chunks to the recipient host's X25519 public key using Stage 8 HPKE Base.
pub fn seal_bundle_for_recipient(
    bundle: &BuiltTransferBundle,
    recipient_host_id: &str,
    recipient_x25519_pk: &[u8; 32],
    signed_envelope_b64: Option<String>,
) -> Result<EncryptedTransferEnvelope> {
    let manifest_hash = bundle.manifest.canonical_hash()?;
    let manifest_hash_hex = hex::encode(manifest_hash);
    let aad = format!(
        "vetro.transfer.v1|{}|{}|{}",
        recipient_host_id, bundle.manifest.transfer_id, manifest_hash_hex
    );
    let b64 = base64::engine::general_purpose::STANDARD;
    let encoded_chunks: BTreeMap<String, String> = bundle
        .chunks
        .iter()
        .map(|(k, v)| (k.clone(), b64.encode(v)))
        .collect();
    let pt = serde_json::to_vec(&encoded_chunks)?;
    let (enc, ct) = hpke::seal_base(recipient_x25519_pk, HPKE_INFO_TRANSFER, aad.as_bytes(), &pt)?;
    Ok(EncryptedTransferEnvelope {
        transfer_id: bundle.manifest.transfer_id.clone(),
        manifest: bundle.manifest.clone(),
        manifest_hash_hex,
        hpke_enc_b64: b64.encode(enc),
        hpke_ciphertext_b64: b64.encode(ct),
        signed_envelope_b64,
    })
}

/// Decrypts an incoming HPKE-sealed bundle using the local host's X25519 secret key.
pub fn open_sealed_bundle(
    env: &EncryptedTransferEnvelope,
    local_host_id: &str,
    local_x25519_sk: &[u8; 32],
    verify_signer_pubkey: Option<&[u8]>,
) -> Result<HashMap<String, Vec<u8>>> {
    ensure!(
        env.manifest.version == TRANSFER_FORMAT_VERSION,
        "Неподдерживаемая версия формата переноса"
    );
    let recomputed = env.manifest.canonical_hash()?;
    let recomputed_hex = hex::encode(recomputed);
    ensure!(
        recomputed_hex == env.manifest_hash_hex,
        "Хэш манифеста не совпадает с содержимым (возможна подмена)"
    );

    if let Some(pk) = verify_signer_pubkey {
        let sig_b64 = env
            .signed_envelope_b64
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| anyhow!("Отсутствует подпись манифеста переноса"))?;
        let raw_env = base64::engine::general_purpose::STANDARD.decode(sig_b64.trim())?;
        let parsed = TrustEnvelope::decode_signed_strict(&raw_env)?;
        ensure!(parsed.version == PROTOCOL_VERSION && parsed.domain == PROTOCOL_DOMAIN, "Неверный конверт подписи");
        ensure!(parsed.op_type == OP_HITL_APPROVE, "Неверный тип операции подписи");
        ensure!(parsed.payload_hash == recomputed, "Подпись не соответствует хэшу манифеста");
        parsed.verify_p256(pk)?;
    }

    let b64 = base64::engine::general_purpose::STANDARD;
    let enc = b64.decode(env.hpke_enc_b64.trim())?;
    ensure!(enc.len() == 32, "Некорректная длина HPKE enc");
    let mut enc_arr = [0u8; 32];
    enc_arr.copy_from_slice(&enc);
    let ct = b64.decode(env.hpke_ciphertext_b64.trim())?;
    let aad = format!(
        "vetro.transfer.v1|{}|{}|{}",
        local_host_id, env.manifest.transfer_id, recomputed_hex
    );
    let pt = hpke::open_base(local_x25519_sk, &enc_arr, HPKE_INFO_TRANSFER, aad.as_bytes(), &ct)?;
    let map_b64: BTreeMap<String, String> = serde_json::from_slice(&pt)?;
    let mut out = HashMap::with_capacity(map_b64.len());
    for (k, v) in map_b64 {
        out.insert(k, b64.decode(v)?);
    }
    Ok(out)
}

/// Registers and stores all verified chunks from an already-decrypted HPKE bundle in one call.
pub fn import_opened_bundle(
    db: &Database,
    manifest: &TransferManifest,
    chunks: &HashMap<String, Vec<u8>>,
    now: i64,
) -> Result<()> {
    let missing = begin_resumable_import(db, manifest, now)?;
    for sha in &missing {
        let compressed = chunks
            .get(sha)
            .ok_or_else(|| anyhow!("В расшифрованном пакете отсутствует блок {sha}"))?;
        store_import_chunk(db, &manifest.transfer_id, sha, compressed)?;
    }
    Ok(())
}

/// Registers an incoming transfer manifest for resumable chunked upload and returns the list
/// of chunk hashes still missing on this host. Rejects duplicate already-published imports!
pub fn begin_resumable_import(db: &Database, manifest: &TransferManifest, now: i64) -> Result<Vec<String>> {
    ensure!(
        manifest.version == TRANSFER_FORMAT_VERSION,
        "Неподдерживаемая версия манифеста переноса"
    );
    ensure_transfer_id(&manifest.transfer_id)?;
    check_case_collisions(
        manifest
            .index_entries
            .iter()
            .chain(manifest.worktree_entries.iter())
            .chain(manifest.untracked_entries.iter())
            .map(|e| e.path.as_str()),
    )?;
    let mut total = 0usize;
    for entry in manifest
        .index_entries
        .iter()
        .chain(manifest.worktree_entries.iter())
        .chain(manifest.untracked_entries.iter())
    {
        ensure!(
            entry.chunks.iter().all(|c| c.raw_size <= CHUNK_SIZE_BYTES),
            "Недопустимый размер блока в манифесте"
        );
        let declared = entry.chunks.iter().fold(0usize, |sum, c| sum.saturating_add(c.raw_size));
        ensure!(
            entry.chunks.is_empty() || declared == entry.size_bytes,
            "Размер файла в манифесте не совпадает с суммой блоков"
        );
        total = total.saturating_add(declared);
        ensure!(total <= MAX_TRANSFER_BYTES, "Пакет переноса слишком велик");
        normalize_safe_transfer_path(&entry.path)?;
        if let Some(ref old) = entry.old_path {
            normalize_safe_transfer_path(old)?;
        }
    }

    let hash_hex = hex::encode(manifest.canonical_hash()?);
    let manifest_json = serde_json::to_string(manifest)?;

    db.with_conn(|conn| {
        let existing: Option<(String, String)> = conn
            .query_row(
                "SELECT status, manifest_hash_hex FROM workspace_transfers WHERE transfer_id=?1",
                [&manifest.transfer_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((status, prev_hash)) = existing {
            ensure!(
                status != "published",
                "Повторный импорт уже опубликованного пакета {} запрещён",
                manifest.transfer_id
            );
            ensure!(
                prev_hash == hash_hex,
                "Манифест для {} изменился между попытками передачи",
                manifest.transfer_id
            );
        } else {
            conn.execute(
                "INSERT INTO workspace_transfers(transfer_id, project_id, direction, manifest_json, manifest_hash_hex, status, created_at_ms, updated_at_ms)
                 VALUES (?1, ?2, 'import', ?3, ?4, 'uploading', ?5, ?5)",
                params![manifest.transfer_id, manifest.project_id, manifest_json, hash_hex, now],
            )?;
        }
        let mut stmt = conn.prepare(
            "SELECT chunk_sha256 FROM workspace_transfer_chunks WHERE transfer_id=?1",
        )?;
        let have: HashSet<String> = stmt
            .query_map([&manifest.transfer_id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?;
        let missing: Vec<String> = manifest
            .chunk_hashes
            .iter()
            .filter(|h| !have.contains(*h))
            .cloned()
            .collect();
        Ok(missing)
    })
}

/// Stores one uploaded compressed chunk after verifying its decompressed SHA-256 matches `expected_sha`.
pub fn store_import_chunk(
    db: &Database,
    transfer_id: &str,
    expected_sha: &str,
    compressed_bytes: &[u8],
) -> Result<()> {
    let raw = inflate_chunk(compressed_bytes)
        .map_err(|_| anyhow!("Повреждённый или слишком большой сжатый блок {expected_sha}"))?;
    let actual = hex::encode(Sha256::digest(&raw));
    ensure!(
        actual == expected_sha,
        "Повреждённый блок переноса: ожидался {expected_sha}, получен {actual}"
    );
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR IGNORE INTO workspace_transfer_chunks(transfer_id, chunk_sha256, compressed_bytes, raw_size)
             VALUES (?1, ?2, ?3, ?4)",
            params![transfer_id, expected_sha, compressed_bytes, raw.len() as i64],
        )?;
        Ok(())
    })
}

/// Unpacks a verified transfer into a temporary isolated staging directory WITHOUT modifying
/// `target_project_root`, checking `base_commit` pin, paths, hashes, and conflicts.
pub fn stage_verified_import(
    db: &Database,
    data_dir: &Path,
    transfer_id: &str,
    target_project_root: &Path,
    now: i64,
) -> Result<StagedImportReport> {
    let (manifest, chunk_map) = db.with_conn(|conn| {
        let row: Option<(String, String)> = conn
            .query_row(
                "SELECT manifest_json, status FROM workspace_transfers WHERE transfer_id=?1",
                [transfer_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((mjson, status)) = row else {
            bail!("Перенос {transfer_id} не найден");
        };
        ensure!(status != "published", "Пакет {transfer_id} уже был опубликован ранее");
        let manifest: TransferManifest = serde_json::from_str(&mjson)?;
        let mut stmt = conn.prepare(
            "SELECT chunk_sha256, compressed_bytes FROM workspace_transfer_chunks WHERE transfer_id=?1",
        )?;
        let chunks: HashMap<String, Vec<u8>> = stmt
            .query_map([transfer_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        Ok((manifest, chunks))
    })?;

    // Ensure every chunk is present before staging.
    for needed in &manifest.chunk_hashes {
        ensure!(chunk_map.contains_key(needed), "Не хватает блока {needed} — докачайте недостающие блоки");
    }

    ensure_transfer_id(&manifest.transfer_id)?;
    let staging_dir = data_dir
        .join("workspace-transfers")
        .join(format!("stage-{}", manifest.transfer_id));
    if staging_dir.exists() {
        std::fs::remove_dir_all(&staging_dir)?;
    }
    let idx_dir = staging_dir.join("index");
    let wt_dir = staging_dir.join("worktree");
    let unt_dir = staging_dir.join("untracked");
    std::fs::create_dir_all(&idx_dir)?;
    std::fs::create_dir_all(&wt_dir)?;
    std::fs::create_dir_all(&unt_dir)?;

    let write_entries = |base: &Path, entries: &[DeltaEntry]| -> Result<()> {
        for e in entries {
            let rel = normalize_safe_transfer_path(&e.path)?;
            if e.kind == "delete" || e.kind == "submodule" {
                continue;
            }
            let bytes = reassemble_blob(&e.chunks, &chunk_map, &e.sha256, e.size_bytes)?;
            let dst = base.join(&rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&dst, &bytes)?;
        }
        Ok(())
    };
    write_entries(&idx_dir, &manifest.index_entries)?;
    write_entries(&wt_dir, &manifest.worktree_entries)?;
    write_entries(&unt_dir, &manifest.untracked_entries)?;

    let target_head = run_git(target_project_root, &["rev-parse", "HEAD"])
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty());

    let mut conflicts = Vec::new();
    let base_commit_matches = manifest.base_commit == target_head;
    if !base_commit_matches {
        conflicts.push(format!(
            "Базовый коммит пакета ({:?}) не совпадает с HEAD целевого проекта ({:?})",
            manifest.base_commit, target_head
        ));
    }

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workspace_transfers SET status='staged', staging_dir=?2, updated_at_ms=?3 WHERE transfer_id=?1",
            params![transfer_id, staging_dir.to_string_lossy().as_ref(), now],
        )?;
        Ok(())
    })?;

    Ok(StagedImportReport {
        transfer_id: manifest.transfer_id,
        staging_dir: staging_dir.to_string_lossy().into_owned(),
        base_commit_matches,
        manifest_base_commit: manifest.base_commit,
        target_head_commit: target_head,
        index_changes: manifest.index_entries.len(),
        worktree_changes: manifest.worktree_entries.len(),
        untracked_files: manifest.untracked_entries.len(),
        conflicts,
    })
}

/// Publishes a staged, verified transfer into `target_project_root` (preserving staged index vs
/// unstaged working tree separation!) ONLY when base commit matches and target tree is clean.
pub fn publish_staged_import(
    db: &Database,
    transfer_id: &str,
    target_project_root: &Path,
    now: i64,
) -> Result<()> {
    let canon_target = target_project_root.canonicalize().context("Целевая папка недоступна")?;
    let (manifest, staging_dir) = db.with_conn(|conn| {
        let row: Option<(String, String, Option<String>)> = conn
            .query_row(
                "SELECT manifest_json, status, staging_dir FROM workspace_transfers WHERE transfer_id=?1",
                [transfer_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((mjson, status, sdir)) = row else {
            bail!("Перенос {transfer_id} не найден");
        };
        ensure!(status == "staged", "Сначала выполните проверку и распаковку в изоляцию (статус: {status})");
        let sdir = sdir.ok_or_else(|| anyhow!("Папка staging не найдена"))?;
        Ok((serde_json::from_str::<TransferManifest>(&mjson)?, PathBuf::from(sdir)))
    })?;

    // Check commit pin & clean target tree!
    let target_has_git = canon_target.join(".git").exists();
    let target_head = run_git(&canon_target, &["rev-parse", "HEAD"])
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty());
    ensure!(
        manifest.base_commit == target_head,
        "Несовпадение базового коммита: публикация отменена, существующая папка не изменена"
    );
    if target_has_git {
        let dirty = run_git(&canon_target, &["status", "--porcelain"])
            .map(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
            .unwrap_or(false);
        ensure!(
            !dirty,
            "В целевой папке есть незакоммиченные изменения: перезапись существующего рабочего дерева запрещена"
        );
    } else {
        // Non-git target folder: reject overwriting any existing differing file!
        for e in manifest
            .index_entries
            .iter()
            .chain(manifest.worktree_entries.iter())
            .chain(manifest.untracked_entries.iter())
        {
            let rel = normalize_safe_transfer_path(&e.path)?;
            ensure_no_symlink_escape(&canon_target, &rel)?;
            let dst = canon_target.join(&rel);
            if dst.exists() {
                bail!("В целевой папке уже существует файл «{rel}»: перезапись существующего дерева запрещена");
            }
        }
    }

    // Verify everything before the first write, so a changed file never leaves a half-applied tree.
    for (dir, entries) in [
        ("index", &manifest.index_entries),
        ("worktree", &manifest.worktree_entries),
        ("untracked", &manifest.untracked_entries),
    ] {
        for e in entries.iter().filter(|e| e.kind != "delete" && e.kind != "submodule") {
            let rel = normalize_safe_transfer_path(&e.path)?;
            staged_bytes(&staging_dir.join(dir), &rel, &e.sha256)?;
        }
    }

    // 1. Apply staged index entries & stage them in Git index.
    let idx_dir = staging_dir.join("index");
    for e in &manifest.index_entries {
        let rel = normalize_safe_transfer_path(&e.path)?;
        ensure_no_symlink_escape(&canon_target, &rel)?;
        if e.kind == "rename" {
            if let Some(ref old) = e.old_path {
                let old_rel = normalize_safe_transfer_path(old)?;
                ensure_no_symlink_escape(&canon_target, &old_rel)?;
                let old_full = canon_target.join(&old_rel);
                if old_full.is_file() {
                    let _ = std::fs::remove_file(&old_full);
                }
                if target_has_git {
                    let _ = run_git(&canon_target, &["rm", "--cached", "--ignore-unmatch", &old_rel]);
                }
            }
        }
        let dst = canon_target.join(&rel);
        if e.kind == "delete" {
            if dst.is_file() {
                std::fs::remove_file(&dst)?;
            }
            if target_has_git {
                let _ = run_git(&canon_target, &["rm", "--cached", "--ignore-unmatch", &rel]);
            }
        } else if e.kind != "submodule" {
            let bytes = staged_bytes(&idx_dir, &rel, &e.sha256)?;
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&dst, &bytes)?;
            if target_has_git {
                let _ = run_git(&canon_target, &["add", "--", &rel]);
            }
        }
    }

    // 2. Apply unstaged worktree entries WITHOUT staging them!
    let wt_dir = staging_dir.join("worktree");
    for e in &manifest.worktree_entries {
        let rel = normalize_safe_transfer_path(&e.path)?;
        ensure_no_symlink_escape(&canon_target, &rel)?;
        let dst = canon_target.join(&rel);
        if e.kind == "delete" {
            if dst.is_file() {
                std::fs::remove_file(&dst)?;
            }
        } else if e.kind != "submodule" {
            let bytes = staged_bytes(&wt_dir, &rel, &e.sha256)?;
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&dst, &bytes)?;
        }
    }

    // 3. Apply explicitly allowed untracked files.
    let unt_dir = staging_dir.join("untracked");
    for e in &manifest.untracked_entries {
        let rel = normalize_safe_transfer_path(&e.path)?;
        ensure_no_symlink_escape(&canon_target, &rel)?;
        let dst = canon_target.join(&rel);
        let bytes = staged_bytes(&unt_dir, &rel, &e.sha256)?;
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&dst, &bytes)?;
    }

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workspace_transfers SET status='published', updated_at_ms=?2 WHERE transfer_id=?1",
            params![transfer_id, now],
        )?;
        Ok(())
    })?;
    let _ = std::fs::remove_dir_all(&staging_dir);
    Ok(())
}

fn ensure_no_symlink_escape(canon_root: &Path, rel: &str) -> Result<()> {
    let mut cur = canon_root.to_path_buf();
    for seg in rel.split('/') {
        cur.push(seg);
        if let Ok(meta) = std::fs::symlink_metadata(&cur) {
            ensure!(
                !meta.file_type().is_symlink(),
                "Публикация через симлинк внутри целевой папки запрещена: «{rel}»"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_ok(dir: &Path, args: &[&str]) {
        let out = run_git(dir, args).expect("git failed to spawn");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn portable_transfer_preserves_partial_staged_crlf_utf8_rename_delete_binary_and_blocks_secrets_tamper_and_replay() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src_repo");
        let dst = tmp.path().join("dst_repo");
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&src).unwrap();

        // Initialize source git repo with base files (UTF-8, CRLF, file to rename, file to delete, binary).
        git_ok(&src, &["init"]);
        git_ok(&src, &["config", "user.email", "test@vetro.local"]);
        git_ok(&src, &["config", "user.name", "Vetro Test"]);
        git_ok(&src, &["config", "core.autocrlf", "false"]);

        std::fs::write(src.join("partial.txt"), "base line 1\r\nbase line 2\r\n").unwrap();
        std::fs::write(src.join("old_name.txt"), "Привет мир\n").unwrap();
        std::fs::write(src.join("to_delete.txt"), "delete me\n").unwrap();
        std::fs::write(src.join("img.bin"), &[0x00, 0x89, 0x50, 0x4E, 0x47, 0xFF]).unwrap();
        git_ok(&src, &["add", "."]);
        git_ok(&src, &["commit", "-m", "initial"]);

        // Clone clean destination repo at exact same base commit!
        git_ok(tmp.path(), &["clone", src.to_str().unwrap(), dst.to_str().unwrap()]);
        git_ok(&dst, &["config", "core.autocrlf", "false"]);

        // Now create complex state in src:
        // 1) Partially staged file (HEAD != index != worktree!) with CRLF + UTF-8!
        std::fs::write(src.join("partial.txt"), "staged UTF-8 Привет\r\nbase line 2\r\n").unwrap();
        git_ok(&src, &["add", "partial.txt"]);
        std::fs::write(src.join("partial.txt"), "staged UTF-8 Привет\r\nunstaged worktree line\r\n").unwrap();

        // 2) Staged rename + staged delete + unstaged binary change + allowed untracked + excluded .env!
        git_ok(&src, &["mv", "old_name.txt", "renamed.txt"]);
        git_ok(&src, &["rm", "to_delete.txt"]);
        std::fs::write(src.join("img.bin"), &[0x00, 0xDE, 0xAD, 0xBE, 0xEF, 0x42]).unwrap();
        std::fs::write(src.join("notes.txt"), "allowed untracked\n").unwrap();
        std::fs::write(src.join(".env"), "OPENAI_API_KEY=sk-secret-never-export-1234567890\n").unwrap();
        std::fs::write(src.join("leaked.txt"), "token=sk-ant-api03-1234567890abcdefghijklmnop\n").unwrap();

        let t0 = 1_800_000_000_000i64;
        let bundle = export_project_bundle(
            &src,
            &ExportOptions {
                project_id: "proj-x".into(),
                cursor: Some("msg-42".into()),
                allowed_untracked: vec!["notes.txt".into(), ".env".into(), "leaked.txt".into()],
            },
            t0,
        )
        .unwrap();

        // .env & secret-bearing untracked file MUST be excluded!
        assert!(bundle.manifest.excluded_paths.iter().any(|p| p == ".env"));
        assert!(bundle.manifest.excluded_paths.iter().any(|p| p == "leaked.txt"));
        assert_eq!(bundle.manifest.untracked_entries.len(), 1);
        assert_eq!(bundle.manifest.untracked_entries[0].path, "notes.txt");

        // Seal & open with HPKE RFC 9180!
        let (rx_sk, rx_pk) = hpke::generate_key_pair();
        let sealed = seal_bundle_for_recipient(&bundle, "host-b", &rx_pk, None).unwrap();
        let opened_chunks = open_sealed_bundle(&sealed, "host-b", &rx_sk, None).unwrap();
        assert_eq!(opened_chunks.len(), bundle.chunks.len());

        // Corrupted chunk MUST fail verification without changing destination!
        let db = Database::in_memory().unwrap();
        let missing1 = begin_resumable_import(&db, &bundle.manifest, t0).unwrap();
        assert_eq!(missing1.len(), bundle.manifest.chunk_hashes.len());
        assert!(store_import_chunk(&db, &bundle.manifest.transfer_id, &missing1[0], b"corrupted").is_err());

        // Resumable upload: upload half, check missing list shrinks, upload rest!
        let split = (missing1.len() / 2).max(1);
        for h in &missing1[..split] {
            store_import_chunk(&db, &bundle.manifest.transfer_id, h, &opened_chunks[h]).unwrap();
        }
        let missing2 = begin_resumable_import(&db, &bundle.manifest, t0 + 1000).unwrap();
        assert_eq!(missing2.len(), missing1.len() - split);
        for h in &missing2 {
            store_import_chunk(&db, &bundle.manifest.transfer_id, h, &opened_chunks[h]).unwrap();
        }
        assert!(begin_resumable_import(&db, &bundle.manifest, t0 + 2000).unwrap().is_empty());

        // Stage into isolation & publish cleanly to destination!
        let staged = stage_verified_import(&db, &data, &bundle.manifest.transfer_id, &dst, t0 + 3000).unwrap();
        assert!(staged.base_commit_matches);
        assert!(staged.conflicts.is_empty());

        publish_staged_import(&db, &bundle.manifest.transfer_id, &dst, t0 + 4000).unwrap();

        // Verify destination has EXACT byte-for-byte staged index vs worktree separation, CRLF, UTF-8, rename, delete, binary!
        let dst_index_partial = run_git(&dst, &["show", ":partial.txt"]).unwrap().stdout;
        assert_eq!(dst_index_partial, b"staged UTF-8 \xD0\x9F\xD1\x80\xD0\xB8\xD0\xB2\xD0\xB5\xD1\x82\r\nbase line 2\r\n");
        assert_eq!(
            std::fs::read(dst.join("partial.txt")).unwrap(),
            b"staged UTF-8 \xD0\x9F\xD1\x80\xD0\xB8\xD0\xB2\xD0\xB5\xD1\x82\r\nunstaged worktree line\r\n"
        );
        assert!(dst.join("renamed.txt").is_file());
        assert!(!dst.join("old_name.txt").exists());
        assert!(!dst.join("to_delete.txt").exists());
        assert_eq!(std::fs::read(dst.join("img.bin")).unwrap(), &[0x00, 0xDE, 0xAD, 0xBE, 0xEF, 0x42]);
        assert_eq!(std::fs::read(dst.join("notes.txt")).unwrap(), b"allowed untracked\n");
        assert!(!dst.join(".env").exists());
        assert!(!dst.join("leaked.txt").exists());

        // Duplicate import of same transfer_id MUST be rejected!
        assert!(begin_resumable_import(&db, &bundle.manifest, t0 + 5000).is_err());

        // Case-folding collision MUST be rejected!
        assert!(check_case_collisions(["Readme.md", "readme.md"].into_iter()).is_err());
    }

    #[test]
    fn non_git_plain_project_exports_and_imports_via_sealed_bundle_without_overwriting_existing_files() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("plain_src");
        let dst_clean = tmp.path().join("plain_dst");
        let dst_busy = tmp.path().join("plain_busy");
        let data = tmp.path().join("data");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir_all(&dst_clean).unwrap();
        std::fs::create_dir_all(&dst_busy).unwrap();

        std::fs::write(src.join("hello.txt"), "Привет без Git\r\n").unwrap();
        std::fs::write(src.join("sub/data.json"), "{\"ok\":true}\n").unwrap();
        std::fs::write(src.join(".env"), "OPENAI_API_KEY=sk-proj-1234567890abcdefghijklmnop\n").unwrap();

        let t0 = 1_800_000_000_000i64;
        let bundle = export_project_bundle(
            &src,
            &ExportOptions {
                project_id: "plain-1".into(),
                cursor: None,
                allowed_untracked: vec![],
            },
            t0,
        )
        .unwrap();
        assert!(bundle.manifest.base_commit.is_none());
        assert_eq!(bundle.manifest.worktree_entries.len(), 2);
        assert!(bundle.manifest.excluded_paths.contains(&".env".to_string()));

        let (rx_sk, rx_pk) = hpke::generate_key_pair();
        let env = seal_bundle_for_recipient(&bundle, "host-rx", &rx_pk, None).unwrap();
        let opened = open_sealed_bundle(&env, "host-rx", &rx_sk, None).unwrap();

        let db = Database::in_memory().unwrap();
        import_opened_bundle(&db, &env.manifest, &opened, t0).unwrap();
        stage_verified_import(&db, &data, &env.transfer_id, &dst_clean, t0 + 100).unwrap();

        // Target with pre-existing conflicting file MUST refuse publish!
        std::fs::write(dst_busy.join("hello.txt"), "existing").unwrap();
        assert!(publish_staged_import(&db, &env.transfer_id, &dst_busy, t0 + 200).is_err());

        // Clean target folder publishes byte-for-byte!
        publish_staged_import(&db, &env.transfer_id, &dst_clean, t0 + 300).unwrap();
        assert_eq!(std::fs::read(dst_clean.join("hello.txt")).unwrap(), "Привет без Git\r\n".as_bytes());
        assert_eq!(std::fs::read(dst_clean.join("sub/data.json")).unwrap(), b"{\"ok\":true}\n");
        assert!(!dst_clean.join(".env").exists());
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn transfer_id_cannot_leave_the_staging_folder() {
        assert!(ensure_transfer_id(&format!("tr-{}", uuid::Uuid::new_v4().simple())).is_ok());
        for bad in ["..", "tr-../../x", "../../Documents", "C:\\Users", "tr-", ""] {
            assert!(ensure_transfer_id(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_chunk_that_inflates_past_its_size_is_refused() {
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        std::io::Write::write_all(&mut encoder, &vec![0u8; CHUNK_SIZE_BYTES * 64]).unwrap();
        assert!(inflate_chunk(&encoder.finish().unwrap()).is_err());
    }
}
