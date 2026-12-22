//! Isolated per-branch workspace database, consistent SQLite Backup snapshots,
//! materialized isolated checkouts, unified diffs, and TTL cleanup.
//!
//! Design invariants (Stage 9):
//! - Each branch owns its own SQLite DB (`workspace.db`) storing overlay files, KV state,
//!   and secret-scrubbed tool-call logs (never raw secret values).
//! - Consistent snapshots ALWAYS use the SQLite Online Backup API (`rusqlite::backup::Backup`),
//!   never a raw file copy of an active WAL-mode `.db`.
//! - External compilers/tests run in a materialized isolated checkout directory without exposing
//!   write access to the main project tree or shared `.git` metadata.

use crate::trust::sanitize::SanitizedText;
use anyhow::{anyhow, bail, ensure, Context, Result};
use chrono::Utc;
use rusqlite::{backup::Backup, params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    "__pycache__",
    ".venv",
    ".gradle",
];
const MAX_MATERIALIZED_FILE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BranchMeta {
    pub branch_id: String,
    pub project_id: String,
    pub base_commit: Option<String>,
    pub parent_branch_id: Option<String>,
    pub status: String, // "active" | "ready" | "applied" | "discarded" | "interrupted"
    pub assumption_note: Option<String>,
    pub final_choice: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BranchFileEntry {
    pub rel_path: String,
    pub sha256: String,
    pub size_bytes: usize,
    pub mode: u32,
    pub deleted: bool,
    pub revision: String,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BranchDiffItem {
    pub rel_path: String,
    pub kind: String, // "added" | "modified" | "deleted" | "conflict"
    pub base_sha256: Option<String>,
    pub branch_sha256: Option<String>,
    pub current_sha256: Option<String>,
    pub unified_diff: String,
    /// The file would be made runnable (Unix only). Part of what an approval signs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub executable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BranchDiffReport {
    pub branch_id: String,
    pub has_conflicts: bool,
    pub items: Vec<BranchDiffItem>,
}

impl BranchDiffReport {
    /// What an approval signs: every path, both sides and the text of the change.
    pub fn fingerprint(&self) -> String {
        sha256_hex(serde_json::to_string(self).unwrap_or_default().as_bytes())
    }
}

/// A path component that Windows or macOS would resolve to git metadata or to a parent folder:
/// `.GIT`, `.git.`, `.git `, `git~1`, or a name made only of dots and spaces.
pub fn is_unsafe_component(name: &str) -> bool {
    let trimmed = name.trim_end_matches(['.', ' ']).to_ascii_lowercase();
    trimmed.is_empty()
        || trimmed == ".git"
        || trimmed.strip_prefix("git~").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

pub fn normalize_rel_path(raw: &str) -> Result<String> {
    let cleaned = raw.trim().replace('\\', "/");
    ensure!(
        !cleaned.is_empty() && !cleaned.contains(':') && !cleaned.contains('\0'),
        "Недопустимый относительный путь: «{raw}»"
    );
    let mut parts = Vec::new();
    for comp in Path::new(&cleaned).components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(p) => {
                let s = p.to_str().ok_or_else(|| anyhow!("Некорректный UTF-8 в пути"))?;
                ensure!(!is_unsafe_component(s), "Запись в .git запрещена");
                parts.push(s.to_owned());
            }
            _ => bail!("Путь выходит за пределы рабочей копии: «{raw}»"),
        }
    }
    ensure!(!parts.is_empty(), "Пустой относительный путь");
    ensure!(
        parts.first().map(String::as_str) != Some(".git"),
        "Изменение метаданных .git в изолированной ветке запрещено"
    );
    Ok(parts.join("/"))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn revision_of(bytes: &[u8]) -> String {
    format!("r-{}", &sha256_hex(bytes)[..12])
}

pub fn branch_dir(data_dir: &Path, branch_id: &str) -> Result<PathBuf> {
    ensure!(
        !branch_id.is_empty()
            && branch_id.len() <= 80
            && branch_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "Некорректный идентификатор ветки"
    );
    Ok(data_dir.join("workspace-branches").join(branch_id))
}

#[allow(dead_code)]
pub fn branch_db_path(data_dir: &Path, branch_id: &str) -> Result<PathBuf> {
    Ok(branch_dir(data_dir, branch_id)?.join("workspace.db"))
}

pub struct BranchWorkspace {
    pub branch_id: String,
    pub dir: PathBuf,
    #[allow(dead_code)]
    pub db_path: PathBuf,
    conn: Connection,
}

impl BranchWorkspace {
    pub fn create(
        data_dir: &Path,
        project_id: &str,
        base_commit: Option<String>,
        parent_branch_id: Option<String>,
        assumption_note: Option<String>,
        ttl_ms: i64,
    ) -> Result<Self> {
        let branch_id = format!("br-{}", Uuid::new_v4().simple());
        let dir = branch_dir(data_dir, &branch_id)?;
        std::fs::create_dir_all(&dir)?;
        let db_path = dir.join("workspace.db");
        let conn = open_branch_conn(&db_path)?;
        let now = Utc::now().timestamp_millis();
        let expires_at_ms = now.saturating_add(ttl_ms.max(60_000));
        conn.execute(
            "INSERT INTO ws_meta(singleton, branch_id, project_id, base_commit, parent_branch_id, status, assumption_note, final_choice, created_at_ms, updated_at_ms, expires_at_ms)
             VALUES (1, ?1, ?2, ?3, ?4, 'active', ?5, NULL, ?6, ?6, ?7)",
            params![
                branch_id,
                project_id,
                base_commit,
                parent_branch_id,
                assumption_note,
                now,
                expires_at_ms
            ],
        )?;
        Ok(Self {
            branch_id,
            dir,
            db_path,
            conn,
        })
    }

    pub fn open(data_dir: &Path, branch_id: &str) -> Result<Self> {
        let dir = branch_dir(data_dir, branch_id)?;
        let db_path = dir.join("workspace.db");
        ensure!(db_path.is_file(), "База ветки {branch_id} не найдена");
        let conn = open_branch_conn(&db_path)?;
        Ok(Self {
            branch_id: branch_id.to_owned(),
            dir,
            db_path,
            conn,
        })
    }

    pub fn meta(&self) -> Result<BranchMeta> {
        self.conn
            .query_row(
                "SELECT branch_id, project_id, base_commit, parent_branch_id, status, assumption_note, final_choice, created_at_ms, updated_at_ms, expires_at_ms
                 FROM ws_meta WHERE singleton=1",
                [],
                |r| {
                    Ok(BranchMeta {
                        branch_id: r.get(0)?,
                        project_id: r.get(1)?,
                        base_commit: r.get(2)?,
                        parent_branch_id: r.get(3)?,
                        status: r.get(4)?,
                        assumption_note: r.get(5)?,
                        final_choice: r.get(6)?,
                        created_at_ms: r.get(7)?,
                        updated_at_ms: r.get(8)?,
                        expires_at_ms: r.get(9)?,
                    })
                },
            )
            .map_err(Into::into)
    }

    pub fn set_status(&self, status: &str, final_choice: Option<&str>) -> Result<()> {
        let now = Utc::now().timestamp_millis();
        self.conn.execute(
            "UPDATE ws_meta SET status=?1, final_choice=COALESCE(?2, final_choice), updated_at_ms=?3 WHERE singleton=1",
            params![status, final_choice, now],
        )?;
        Ok(())
    }

    /// Captures base file hashes of the project root before any edits happen in this branch.
    pub fn record_base_file(&self, rel_path: &str, base_bytes: Option<&[u8]>) -> Result<()> {
        let rel = normalize_rel_path(rel_path)?;
        let base_sha = base_bytes.map(sha256_hex);
        let base_content = base_bytes.map(|b| b.to_vec());
        self.conn.execute(
            "INSERT OR IGNORE INTO ws_base_snapshots(rel_path, base_sha256, base_content)
             VALUES (?1, ?2, ?3)",
            params![rel, base_sha, base_content],
        )?;
        Ok(())
    }

    /// Writes or updates a file in the branch overlay (never touches the main project tree).
    pub fn put_file(&self, rel_path: &str, content: &[u8], mode: u32, base_bytes: Option<&[u8]>) -> Result<BranchFileEntry> {
        let rel = normalize_rel_path(rel_path)?;
        self.record_base_file(&rel, base_bytes)?;
        let sha = sha256_hex(content);
        let rev = revision_of(content);
        let now = Utc::now().timestamp_millis();
        self.conn.execute(
            "INSERT INTO ws_files(rel_path, content, sha256, mode, deleted, revision, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6)
             ON CONFLICT(rel_path) DO UPDATE SET
               content=excluded.content, sha256=excluded.sha256, mode=excluded.mode,
               deleted=0, revision=excluded.revision, updated_at_ms=excluded.updated_at_ms",
            params![rel, content, sha, mode, rev, now],
        )?;
        Ok(BranchFileEntry {
            rel_path: rel,
            sha256: sha,
            size_bytes: content.len(),
            mode,
            deleted: false,
            revision: rev,
            updated_at_ms: now,
        })
    }

    /// Marks a file as deleted in the branch overlay.
    pub fn delete_file(&self, rel_path: &str, base_bytes: Option<&[u8]>) -> Result<()> {
        let rel = normalize_rel_path(rel_path)?;
        self.record_base_file(&rel, base_bytes)?;
        let now = Utc::now().timestamp_millis();
        self.conn.execute(
            "INSERT INTO ws_files(rel_path, content, sha256, mode, deleted, revision, updated_at_ms)
             VALUES (?1, X'', '', 0, 1, 'r-deleted', ?2)
             ON CONFLICT(rel_path) DO UPDATE SET
               content=X'', sha256='', deleted=1, revision='r-deleted', updated_at_ms=excluded.updated_at_ms",
            params![rel, now],
        )?;
        Ok(())
    }

    pub fn read_overlay_file(&self, rel_path: &str) -> Result<Option<(Vec<u8>, bool)>> {
        let rel = normalize_rel_path(rel_path)?;
        self.conn
            .query_row(
                "SELECT content, deleted FROM ws_files WHERE rel_path=?1",
                [&rel],
                |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)? != 0)),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_overlay_files(&self) -> Result<Vec<BranchFileEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT rel_path, length(content), sha256, mode, deleted, revision, updated_at_ms
             FROM ws_files ORDER BY rel_path ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(BranchFileEntry {
                rel_path: r.get(0)?,
                size_bytes: r.get::<_, i64>(1)? as usize,
                sha256: r.get(2)?,
                mode: r.get::<_, u32>(3)?,
                deleted: r.get::<_, i64>(4)? != 0,
                revision: r.get(5)?,
                updated_at_ms: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn put_kv(&self, key: &str, value: &str) -> Result<()> {
        // Never allow raw secrets into branch KV.
        let (clean, _) = SanitizedText::from_untrusted(value);
        let now = Utc::now().timestamp_millis();
        self.conn.execute(
            "INSERT INTO ws_kv(k, v, updated_at_ms) VALUES (?1, ?2, ?3)
             ON CONFLICT(k) DO UPDATE SET v=excluded.v, updated_at_ms=excluded.updated_at_ms",
            params![key, clean.as_str(), now],
        )?;
        Ok(())
    }

    pub fn get_kv(&self, key: &str) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT v FROM ws_kv WHERE k=?1", [key], |r| r.get(0))
            .optional()
            .map_err(Into::into)
    }

    /// Appends a tool-call audit record with all secret patterns scrubbed via Stage 8 SanitizedText.
    pub fn log_tool_call(&self, tool_name: &str, args_summary: &str, result_summary: &str, status: &str) -> Result<()> {
        let (safe_args, _) = SanitizedText::from_untrusted(args_summary);
        let (safe_res, _) = SanitizedText::from_untrusted(result_summary);
        let now = Utc::now().timestamp_millis();
        self.conn.execute(
            "INSERT INTO ws_tool_calls(id, tool_name, args_redacted, result_redacted, status, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                Uuid::new_v4().to_string(),
                tool_name,
                safe_args.as_str(),
                safe_res.as_str(),
                status,
                now
            ],
        )?;
        Ok(())
    }

    /// Takes a transactionally consistent snapshot of this branch DB using SQLite's Online Backup API.
    /// Safe even when concurrent WAL writers are active on `workspace.db`.
    pub fn snapshot_to(&self, dest_db_path: &Path) -> Result<()> {
        if let Some(parent) = dest_db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut dst = Connection::open(dest_db_path)?;
        {
            let backup = Backup::new(&self.conn, &mut dst)?;
            backup.run_to_completion(64, Duration::from_millis(5), None)?;
        }
        // Checkpoint the destination into a single self-contained file.
        let _ = dst.execute_batch("PRAGMA journal_mode=DELETE;");
        Ok(())
    }

    /// Creates an independent what-if child branch using a consistent SQLite Backup snapshot.
    pub fn fork(&self, data_dir: &Path, assumption_note: Option<String>, ttl_ms: i64) -> Result<Self> {
        let child_id = format!("br-{}", Uuid::new_v4().simple());
        let child_dir = branch_dir(data_dir, &child_id)?;
        std::fs::create_dir_all(&child_dir)?;
        let child_db = child_dir.join("workspace.db");
        self.snapshot_to(&child_db)?;
        let conn = open_branch_conn(&child_db)?;
        let now = Utc::now().timestamp_millis();
        let expires_at_ms = now.saturating_add(ttl_ms.max(60_000));
        conn.execute(
            "UPDATE ws_meta SET branch_id=?1, parent_branch_id=?2, status='active', assumption_note=?3, final_choice=NULL, created_at_ms=?4, updated_at_ms=?4, expires_at_ms=?5 WHERE singleton=1",
            params![child_id, self.branch_id, assumption_note, now, expires_at_ms],
        )?;
        Ok(Self {
            branch_id: child_id,
            dir: child_dir,
            db_path: child_db,
            conn,
        })
    }

    /// Materializes the project working tree + this branch's overlay into a fresh isolated directory
    /// for external compilers/test runners without giving write access to the original project or `.git`.
    pub fn materialize_isolated_checkout(&self, project_root: &Path) -> Result<PathBuf> {
        let checkout = self.dir.join("checkout");
        if checkout.exists() {
            std::fs::remove_dir_all(&checkout)?;
        }
        std::fs::create_dir_all(&checkout)?;
        let canon_proj = project_root.canonicalize().context("Папка проекта недоступна")?;
        copy_tree_isolated(&canon_proj, &canon_proj, &checkout)?;

        // Apply overlay changes strictly inside `checkout`.
        let mut stmt = self
            .conn
            .prepare("SELECT rel_path, content, deleted FROM ws_files ORDER BY rel_path ASC")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, i64>(2)? != 0,
            ))
        })?;
        for row in rows {
            let (rel, content, deleted) = row?;
            let rel = normalize_rel_path(&rel)?;
            let target = checkout.join(&rel);
            if deleted {
                if target.is_file() {
                    std::fs::remove_file(&target)?;
                }
            } else {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&target, &content)?;
            }
        }
        Ok(checkout)
    }

    /// Computes diff of all branch changes against the recorded base snapshot AND detects conflicts
    /// if the original project tree was modified since the branch forked.
    pub fn diff_against_project(&self, project_root: &Path) -> Result<BranchDiffReport> {
        let canon_proj = project_root.canonicalize().context("Папка проекта недоступна")?;
        let mut stmt = self.conn.prepare(
            "SELECT f.rel_path, f.content, f.sha256, f.deleted, b.base_sha256, b.base_content, f.mode
             FROM ws_files f
             LEFT JOIN ws_base_snapshots b ON b.rel_path = f.rel_path
             ORDER BY f.rel_path ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)? != 0,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<Vec<u8>>>(5)?,
                r.get::<_, u32>(6)?,
            ))
        })?;

        let mut items = Vec::new();
        let mut has_conflicts = false;
        for row in rows {
            let (rel, content, branch_sha, deleted, base_sha, base_content, mode) = row?;
            let cur_path = canon_proj.join(&rel);
            let cur_bytes = std::fs::read(&cur_path).ok();
            let cur_sha = cur_bytes.as_deref().map(sha256_hex);

            let conflict = cur_sha != base_sha;
            if conflict {
                has_conflicts = true;
            }
            let kind = if conflict {
                "conflict"
            } else if deleted {
                "deleted"
            } else if base_sha.is_none() {
                "added"
            } else {
                "modified"
            };
            let old_text = base_content
                .as_deref()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default();
            let new_text = if deleted {
                String::new()
            } else {
                String::from_utf8_lossy(&content).into_owned()
            };
            let diff = simple_unified_diff(&rel, &old_text, &new_text);
            items.push(BranchDiffItem {
                rel_path: rel,
                kind: kind.into(),
                base_sha256: base_sha,
                branch_sha256: (!deleted).then_some(branch_sha),
                current_sha256: cur_sha,
                unified_diff: diff,
                executable: !deleted && mode & 0o111 != 0,
            });
        }
        Ok(BranchDiffReport {
            branch_id: self.branch_id.clone(),
            has_conflicts,
            items,
        })
    }

    /// Publishes branch changes into `project_root` ONLY when there are no base-revision conflicts
    /// (unless caller explicitly resolved them). Atomic per-file via temporary file in target dir.
    pub fn apply_to_project(&self, project_root: &Path) -> Result<Vec<String>> {
        self.apply_reviewed(project_root, None)
    }

    /// `approved` is the fingerprint of the diff the user signed: anything else is not written.
    pub fn apply_reviewed(&self, project_root: &Path, approved: Option<&str>) -> Result<Vec<String>> {
        // One read snapshot, so what is checked is exactly what gets written.
        let snapshot = self.conn.unchecked_transaction()?;
        let diff = self.diff_against_project(project_root)?;
        if let Some(approved) = approved {
            ensure!(diff.fingerprint() == approved, "Изменения стали другими после подтверждения. Проверьте их ещё раз.");
        }
        ensure!(
            !diff.has_conflicts,
            "Обнаружен конфликт: исходные файлы проекта изменились после создания ветки. Проверьте diff обеих сторон."
        );
        let canon_proj = project_root.canonicalize().context("Папка проекта недоступна")?;
        let mut stmt = self
            .conn
            .prepare("SELECT rel_path, content, deleted, mode FROM ws_files ORDER BY rel_path ASC")?;
        let rows: Vec<(String, Vec<u8>, bool, u32)> = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, i64>(2)? != 0,
                    r.get::<_, u32>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        snapshot.commit()?;

        let mut applied = Vec::with_capacity(rows.len());
        for (rel, content, deleted, mode) in rows {
            let rel = normalize_rel_path(&rel)?;
            ensure_no_symlink_inside(&canon_proj, &rel)?;
            let target = canon_proj.join(&rel);
            if deleted {
                if target.is_file() {
                    std::fs::remove_file(&target)?;
                }
            } else {
                let existing_perms = std::fs::metadata(&target).ok().map(|m| m.permissions());
                let parent = target.parent().ok_or_else(|| anyhow!("Нет родительской папки"))?;
                std::fs::create_dir_all(parent)?;
                let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
                std::io::Write::write_all(&mut tmp, &content)?;
                tmp.as_file().sync_all()?;
                if let Some(perms) = existing_perms {
                    let _ = std::fs::set_permissions(tmp.path(), perms);
                } else {
                    #[cfg(unix)]
                    if mode & 0o111 != 0 {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o755));
                    }
                    let _ = mode;
                }
                tmp.persist(&target).map_err(|e| anyhow!("Не удалось сохранить {rel}: {}", e.error))?;
            }
            applied.push(rel);
        }
        self.set_status("applied", Some("applied"))?;
        Ok(applied)
    }

    /// Total bytes stored in the branch overlay (for enforcing `DEFAULT_FORK_MAX_DISK_BYTES`).
    pub fn overlay_total_bytes(&self) -> Result<u64> {
        let sum: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(length(content)), 0) FROM ws_files WHERE deleted=0",
            [],
            |r| r.get(0),
        )?;
        Ok(sum.max(0) as u64)
    }

    /// Deletes the branch directory completely without touching the original project folder.
    pub fn discard(self) -> Result<()> {
        drop(self.conn);
        if self.dir.exists() {
            std::fs::remove_dir_all(&self.dir)?;
        }
        Ok(())
    }
}

fn ensure_no_symlink_inside(canon_root: &Path, rel: &str) -> Result<()> {
    let mut cur = canon_root.to_path_buf();
    for seg in rel.split('/') {
        cur.push(seg);
        if let Ok(meta) = std::fs::symlink_metadata(&cur) {
            ensure!(
                !meta.file_type().is_symlink(),
                "Симлинки внутри рабочей папки запрещены при публикации ветки: «{rel}»"
            );
        }
    }
    Ok(())
}

fn open_branch_conn(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch(
        r#"
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;

        CREATE TABLE IF NOT EXISTS ws_meta (
            singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
            branch_id TEXT NOT NULL,
            project_id TEXT NOT NULL,
            base_commit TEXT,
            parent_branch_id TEXT,
            status TEXT NOT NULL,
            assumption_note TEXT,
            final_choice TEXT,
            created_at_ms INTEGER NOT NULL,
            updated_at_ms INTEGER NOT NULL,
            expires_at_ms INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS ws_base_snapshots (
            rel_path TEXT PRIMARY KEY,
            base_sha256 TEXT,
            base_content BLOB
        );

        CREATE TABLE IF NOT EXISTS ws_files (
            rel_path TEXT PRIMARY KEY,
            content BLOB NOT NULL,
            sha256 TEXT NOT NULL,
            mode INTEGER NOT NULL DEFAULT 420,
            deleted INTEGER NOT NULL DEFAULT 0,
            revision TEXT NOT NULL,
            updated_at_ms INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS ws_kv (
            k TEXT PRIMARY KEY,
            v TEXT NOT NULL,
            updated_at_ms INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS ws_tool_calls (
            id TEXT PRIMARY KEY,
            tool_name TEXT NOT NULL,
            args_redacted TEXT NOT NULL,
            result_redacted TEXT NOT NULL,
            status TEXT NOT NULL,
            created_at_ms INTEGER NOT NULL
        );
        "#,
    )?;
    Ok(conn)
}

fn copy_tree_isolated(root: &Path, cur: &Path, dest: &Path) -> Result<()> {
    for entry in std::fs::read_dir(cur)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            // Refuse symlinks when materializing isolated build checkouts.
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if ft.is_dir() {
            if SKIP_DIRS.contains(&name_str.as_ref()) {
                continue;
            }
            let next_dest = dest.join(&name);
            std::fs::create_dir_all(&next_dest)?;
            copy_tree_isolated(root, &entry.path(), &next_dest)?;
        } else if ft.is_file() {
            let meta = entry.metadata()?;
            if meta.len() > MAX_MATERIALIZED_FILE_BYTES {
                continue;
            }
            // Never copy .env files into an isolated optimistic checkout!
            if name_str == ".env" || name_str.starts_with(".env.") {
                continue;
            }
            std::fs::copy(entry.path(), dest.join(&name))?;
        }
    }
    Ok(())
}

pub fn list_branches(data_dir: &Path) -> Result<Vec<BranchMeta>> {
    let base = data_dir.join("workspace-branches");
    if !base.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&base)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        if let Ok(ws) = BranchWorkspace::open(data_dir, &id) {
            if let Ok(meta) = ws.meta() {
                out.push(meta);
            }
        }
    }
    out.sort_by_key(|m| std::cmp::Reverse(m.created_at_ms));
    Ok(out)
}

/// Marks active branches interrupted on startup (without replaying commands) and removes expired ones.
pub fn cleanup_and_recover_branches(data_dir: &Path, now_ms: i64) -> Result<(usize, usize)> {
    let mut recovered = 0usize;
    let mut deleted = 0usize;
    for meta in list_branches(data_dir)? {
        if meta.expires_at_ms <= now_ms || meta.status == "discarded" {
            if let Ok(ws) = BranchWorkspace::open(data_dir, &meta.branch_id) {
                let _ = ws.discard();
                deleted += 1;
            }
        } else if meta.status == "active" {
            if let Ok(ws) = BranchWorkspace::open(data_dir, &meta.branch_id) {
                let _ = ws.set_status("interrupted", None);
                recovered += 1;
            }
        }
    }
    Ok((recovered, deleted))
}

pub fn simple_unified_diff(rel_path: &str, old: &str, new: &str) -> String {
    if old == new {
        return String::new();
    }
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut out = format!("--- a/{rel_path}\n+++ b/{rel_path}\n");
    let old_set: BTreeSet<&str> = old_lines.iter().copied().collect();
    let new_set: BTreeSet<&str> = new_lines.iter().copied().collect();
    let mut emitted = 0usize;
    for line in &old_lines {
        if !new_set.contains(line) {
            out.push('-');
            out.push_str(line);
            out.push('\n');
            emitted += 1;
            if emitted >= 200 {
                break;
            }
        }
    }
    for line in &new_lines {
        if !old_set.contains(line) {
            out.push('+');
            out.push_str(line);
            out.push('\n');
            emitted += 1;
            if emitted >= 400 {
                break;
            }
        }
    }
    if emitted == 0 {
        // Pure line reordering or newline-only change
        let mut counts: BTreeMap<&str, isize> = BTreeMap::new();
        for l in &old_lines {
            *counts.entry(l).or_default() -= 1;
        }
        for l in &new_lines {
            *counts.entry(l).or_default() += 1;
        }
        out.push_str(&format!("@@ {} -> {} lines @@\n", old_lines.len(), new_lines.len()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consistent_backup_snapshot_under_concurrent_wal_writes_and_isolated_diff() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(proj.join("hello.txt"), b"hello world\n").unwrap();
        std::fs::write(proj.join(".env"), b"OPENAI_API_KEY=sk-secret-do-not-copy-1234567890\n").unwrap();

        let ws = BranchWorkspace::create(
            &data_dir,
            "proj-1",
            Some("abc123".into()),
            None,
            Some("Try variant A".into()),
            600_000,
        )
        .unwrap();

        // Write files + log a secret-bearing tool output (must be redacted!).
        let beacon = "sk-ant-api03-1234567890abcdefghijklmnop";
        ws.put_file("hello.txt", b"hello variant A\n", 0o644, Some(b"hello world\n"))
            .unwrap();
        ws.log_tool_call("run_command", &format!("token={beacon}"), "ok", "ok")
            .unwrap();

        // Concurrent WAL writer thread + SQLite Backup API snapshot.
        let db_path = ws.db_path.clone();
        let writer = std::thread::spawn(move || {
            let c = open_branch_conn(&db_path).unwrap();
            for i in 0..40 {
                let _ = c.execute(
                    "INSERT OR REPLACE INTO ws_kv(k, v, updated_at_ms) VALUES (?1, ?2, ?3)",
                    params![format!("k-{i}"), format!("v-{i}"), i as i64],
                );
            }
        });
        let snap_path = tmp.path().join("snap.db");
        ws.snapshot_to(&snap_path).unwrap();
        writer.join().unwrap();

        // Snapshot DB must be completely valid & contain NO raw secret beacon!
        let snap_conn = Connection::open(&snap_path).unwrap();
        let integrity: String = snap_conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
        assert_eq!(integrity, "ok");
        let raw_snap = std::fs::read(&snap_path).unwrap();
        assert!(!raw_snap.windows(beacon.len()).any(|w| w == beacon.as_bytes()));

        // Materialized isolated checkout has modified hello.txt, NO .env, and original project untouched!
        let checkout = ws.materialize_isolated_checkout(&proj).unwrap();
        assert_eq!(std::fs::read(checkout.join("hello.txt")).unwrap(), b"hello variant A\n");
        assert!(!checkout.join(".env").exists());
        assert_eq!(std::fs::read(proj.join("hello.txt")).unwrap(), b"hello world\n");

        // Conflict detection if original project file changed externally!
        std::fs::write(proj.join("hello.txt"), b"external edit\n").unwrap();
        let diff = ws.diff_against_project(&proj).unwrap();
        assert!(diff.has_conflicts);
        assert!(ws.apply_to_project(&proj).is_err());

        // Restore base -> apply succeeds cleanly!
        std::fs::write(proj.join("hello.txt"), b"hello world\n").unwrap();
        let applied = ws.apply_to_project(&proj).unwrap();
        assert_eq!(applied, vec!["hello.txt"]);
        assert_eq!(std::fs::read(proj.join("hello.txt")).unwrap(), b"hello variant A\n");
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn git_aliases_and_dot_names_are_unsafe() {
        for name in [".git", ".GIT", ".git.", ".git ", "git~1", "GIT~12", "..", ". ."] {
            assert!(is_unsafe_component(name), "{name:?}");
        }
        for name in [".gitignore", ".github", "git", "git~", "a.git", "src"] {
            assert!(!is_unsafe_component(name), "{name:?}");
        }
        assert!(normalize_rel_path("sub/.Git./config").is_err());
    }

    #[test]
    fn an_approval_does_not_carry_over_to_a_runnable_version_of_the_same_file() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let ws = BranchWorkspace::create(&tmp.path().join("data"), "p", None, None, None, 600_000).unwrap();
        ws.put_file("run.sh", b"echo ok\n", 0o644, None).unwrap();
        let approved = ws.diff_against_project(&project).unwrap().fingerprint();
        ws.put_file("run.sh", b"echo ok\n", 0o755, None).unwrap();
        assert!(ws.apply_reviewed(&project, Some(&approved)).is_err());
        assert!(!project.join("run.sh").exists());
    }
}
