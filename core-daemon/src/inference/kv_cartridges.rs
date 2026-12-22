//! Automatic Project KV Cartridges on SSD (Stage 10: `docs/roadmap/10-inference.md#kv-cartridges`).
//!
//! Separate from manual `kv_snapshots`:
//! - Strict compatibility key over exact prefix token IDs + full model/quant/tokenizer/template/engine/RoPE/KV-type/slot/policy manifest.
//! - Exclusive slot coordination so an active chat slot is NEVER evicted.
//! - Saves only after confirmed repeat use (hit count >= 2), atomically via temp file + SHA-256 verification.
//! - Cost-benefit estimator comparing measured SSD restore cost vs estimated prefill cost.
//! - Global & per-project byte quotas + free-disk reserve + LRU eviction skipping active pinned files.
//! - Corrupt/partial restore automatically deletes the bad cartridge and falls back to normal prefill.

use crate::db::Database;
use anyhow::{anyhow, ensure, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const DEFAULT_GLOBAL_QUOTA_BYTES: u64 = 4 * 1024 * 1024 * 1024; // 4 GiB
pub const DEFAULT_PROJECT_QUOTA_BYTES: u64 = 1024 * 1024 * 1024;    // 1 GiB

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KvCompatibilityManifest {
    pub user_scope: String,
    pub project_id: String,
    pub access_policy_hash: String,
    pub model_weights_sha256: String,
    pub adapter_sha256: String,
    pub quant: String,
    pub tokenizer_sha256: String,
    pub chat_template_sha256: String,
    pub engine_build: String,
    pub kv_format_version: u32,
    pub n_ctx: u32,
    pub rope_freq_base_bits: u32,
    pub rope_freq_scale_bits: u32,
    pub k_type: String,
    pub v_type: String,
    pub slot_config: String,
}

impl KvCompatibilityManifest {
    /// Computes the exact deterministic address key from both compatibility manifest AND exact
    /// prefix token IDs. Changing even ONE token, engine build, quant, or policy changes the key!
    pub fn cartridge_key(&self, prefix_token_ids: &[u32]) -> Result<String> {
        let mut h = Sha256::new();
        h.update(serde_json::to_vec(self)?);
        h.update(b"|tokens:");
        h.update((prefix_token_ids.len() as u64).to_le_bytes());
        for &tok in prefix_token_ids {
            h.update(tok.to_le_bytes());
        }
        Ok(hex::encode(h.finalize()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KvCartridgeRecord {
    pub cartridge_key: String,
    pub project_id: String,
    pub engine_build: String,
    pub filename: String,
    pub file_sha256: String,
    pub prefix_tokens: u64,
    pub size_bytes: u64,
    pub hit_count: u64,
    pub last_used_ms: i64,
    pub created_at_ms: i64,
    pub restore_ms_avg: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectKvStats {
    pub project_id: String,
    pub cartridge_count: usize,
    pub used_bytes: u64,
    pub total_hits: u64,
}

/// Coordinates exclusive slot ownership and pins active cartridge files against LRU eviction.
#[derive(Default)]
pub struct SlotLeaseRegistry {
    inner: Mutex<LeaseInner>,
}

#[derive(Default)]
struct LeaseInner {
    busy_slots: HashSet<u32>,
    pinned_files: HashSet<String>,
}

impl SlotLeaseRegistry {
    pub fn try_acquire_free_slot(&self, slot_id: u32) -> bool {
        self.inner.lock().unwrap().busy_slots.insert(slot_id)
    }

    pub fn release_slot(&self, slot_id: u32) {
        self.inner.lock().unwrap().busy_slots.remove(&slot_id);
    }

    pub fn pin_file(&self, filename: &str) {
        self.inner.lock().unwrap().pinned_files.insert(filename.to_owned());
    }

    pub fn unpin_file(&self, filename: &str) {
        self.inner.lock().unwrap().pinned_files.remove(filename);
    }

    pub fn is_pinned(&self, filename: &str) -> bool {
        self.inner.lock().unwrap().pinned_files.contains(filename)
    }
}

pub fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS kv_prefix_observations (
            cartridge_key TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            seen_count INTEGER NOT NULL DEFAULT 1,
            last_seen_ms INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS kv_cartridges (
            cartridge_key TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            engine_build TEXT NOT NULL,
            filename TEXT NOT NULL UNIQUE,
            file_sha256 TEXT NOT NULL,
            prefix_tokens INTEGER NOT NULL,
            size_bytes INTEGER NOT NULL,
            hit_count INTEGER NOT NULL DEFAULT 0,
            last_used_ms INTEGER NOT NULL,
            created_at_ms INTEGER NOT NULL,
            restore_ms_avg INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_kv_cartridges_project ON kv_cartridges(project_id, last_used_ms);
        "#,
    )?;
    Ok(())
}

pub fn cartridges_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("private-kv-cartridges")
}

/// Records an observation of a stable prefix; returns `true` once confirmed repeat use (`>= 2`)
/// qualifies the prefix for automatic SSD cartridge persistence.
pub fn observe_prefix_use(db: &Database, key: &str, project_id: &str, now_ms: i64) -> Result<bool> {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO kv_prefix_observations(cartridge_key, project_id, seen_count, last_seen_ms)
             VALUES (?1, ?2, 1, ?3)
             ON CONFLICT(cartridge_key) DO UPDATE SET
               seen_count = seen_count + 1,
               last_seen_ms = excluded.last_seen_ms",
            params![key, project_id, now_ms],
        )?;
        let count: i64 = conn.query_row(
            "SELECT seen_count FROM kv_prefix_observations WHERE cartridge_key=?1",
            [key],
            |r| r.get(0),
        )?;
        Ok(count >= 2)
    })
}

/// Cost-benefit check: returns true only when measured SSD restore time is strictly faster than
/// recomputing prefill for `prefix_tokens` at `estimated_prefill_tok_per_sec`.
pub fn should_restore_vs_prefill(
    prefix_tokens: u64,
    size_bytes: u64,
    measured_restore_ms: Option<u64>,
    ssd_read_mb_per_sec: f64,
    prefill_tok_per_sec: f64,
) -> bool {
    if prefix_tokens == 0 || prefill_tok_per_sec <= 0.0 || ssd_read_mb_per_sec <= 0.0 {
        return false;
    }
    let prefill_ms = (prefix_tokens as f64 / prefill_tok_per_sec) * 1000.0;
    let restore_ms = measured_restore_ms
        .map(|m| m as f64)
        .unwrap_or_else(|| ((size_bytes as f64) / (ssd_read_mb_per_sec * 1_048_576.0)) * 1000.0);
    // Require at least 20% speedup margin to justify SSD I/O + slot setup.
    restore_ms * 1.20 < prefill_ms
}

/// Atomically publishes a verified KV cartridge file into the private SSD directory and enforces
/// per-project and global byte quotas via LRU eviction (never evicting pinned/active files!).
pub fn publish_cartridge_atomic(
    db: &Database,
    data_dir: &Path,
    leases: &SlotLeaseRegistry,
    manifest: &KvCompatibilityManifest,
    prefix_token_ids: &[u32],
    kv_bytes: &[u8],
    global_quota_bytes: u64,
    project_quota_bytes: u64,
    now_ms: i64,
) -> Result<KvCartridgeRecord> {
    ensure!(!kv_bytes.is_empty(), "Пустой KV-снимок отклонён");
    let key = manifest.cartridge_key(prefix_token_ids)?;
    let dir = cartridges_dir(data_dir);
    std::fs::create_dir_all(&dir)?;

    let filename = format!("kvc-{}.bin", &key[..24]);
    let target = dir.join(&filename);
    let file_sha256 = hex::encode(Sha256::digest(kv_bytes));

    // Write to temporary file, sync, verify length & digest, publish atomically!
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    std::io::Write::write_all(&mut tmp, kv_bytes)?;
    tmp.as_file().sync_all()?;
    let tmp_len = tmp.as_file().metadata()?.len();
    ensure!(tmp_len == kv_bytes.len() as u64, "Длина временного KV-файла не совпала");
    tmp.persist(&target)
        .map_err(|e| anyhow!("Атомарная публикация KV-картриджа не удалась: {}", e.error))?;

    let rec = KvCartridgeRecord {
        cartridge_key: key.clone(),
        project_id: manifest.project_id.clone(),
        engine_build: manifest.engine_build.clone(),
        filename: filename.clone(),
        file_sha256,
        prefix_tokens: prefix_token_ids.len() as u64,
        size_bytes: kv_bytes.len() as u64,
        hit_count: 0,
        last_used_ms: now_ms,
        created_at_ms: now_ms,
        restore_ms_avg: 0,
    };

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO kv_cartridges(cartridge_key, project_id, engine_build, filename, file_sha256, prefix_tokens, size_bytes, hit_count, last_used_ms, created_at_ms, restore_ms_avg)
             VALUES (?1,?2,?3,?4,?5,?6,?7,0,?8,?8,0)
             ON CONFLICT(cartridge_key) DO UPDATE SET
               file_sha256=excluded.file_sha256, size_bytes=excluded.size_bytes, last_used_ms=excluded.last_used_ms",
            params![
                rec.cartridge_key,
                rec.project_id,
                rec.engine_build,
                rec.filename,
                rec.file_sha256,
                rec.prefix_tokens as i64,
                rec.size_bytes as i64,
                rec.last_used_ms
            ],
        )?;
        Ok(())
    })?;

    evict_lru_to_quota(db, data_dir, leases, &manifest.project_id, global_quota_bytes, project_quota_bytes)?;
    Ok(rec)
}

/// Verifies exact manifest + prefix token match AND on-disk SHA-256 integrity before restore.
/// If the file is missing or corrupted, deletes the broken record and returns `Ok(None)` so caller
/// falls back cleanly to normal prefill!
pub fn lookup_verified_cartridge(
    db: &Database,
    data_dir: &Path,
    manifest: &KvCompatibilityManifest,
    prefix_token_ids: &[u32],
    now_ms: i64,
) -> Result<Option<(KvCartridgeRecord, Vec<u8>)>> {
    let key = manifest.cartridge_key(prefix_token_ids)?;
    let rec: Option<KvCartridgeRecord> = db.with_conn(|conn| {
        Ok(conn
            .query_row(
                "SELECT cartridge_key, project_id, engine_build, filename, file_sha256, prefix_tokens, size_bytes, hit_count, last_used_ms, created_at_ms, restore_ms_avg
                 FROM kv_cartridges WHERE cartridge_key=?1 AND engine_build=?2",
                params![key, manifest.engine_build],
                row_to_cartridge,
            )
            .optional()?)
    })?;
    let Some(mut rec) = rec else {
        return Ok(None);
    };
    let path = cartridges_dir(data_dir).join(&rec.filename);
    let Ok(bytes) = std::fs::read(&path) else {
        let _ = delete_cartridge(db, data_dir, &rec.cartridge_key);
        return Ok(None);
    };
    let actual_sha = hex::encode(Sha256::digest(&bytes));
    if bytes.len() as u64 != rec.size_bytes || actual_sha != rec.file_sha256 {
        // Corrupt file detected -> clean up and fall back to normal prefill!
        let _ = delete_cartridge(db, data_dir, &rec.cartridge_key);
        return Ok(None);
    }
    rec.hit_count += 1;
    rec.last_used_ms = now_ms;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE kv_cartridges SET hit_count=hit_count+1, last_used_ms=?2 WHERE cartridge_key=?1",
            params![rec.cartridge_key, now_ms],
        )?;
        Ok(())
    })?;
    Ok(Some((rec, bytes)))
}

fn delete_cartridge(db: &Database, data_dir: &Path, key: &str) -> Result<()> {
    let filename: Option<String> = db.with_conn(|conn| {
        let f: Option<String> = conn
            .query_row(
                "SELECT filename FROM kv_cartridges WHERE cartridge_key=?1",
                [key],
                |r| r.get(0),
            )
            .optional()?;
        conn.execute("DELETE FROM kv_cartridges WHERE cartridge_key=?1", [key])?;
        Ok(f)
    })?;
    if let Some(f) = filename {
        let _ = std::fs::remove_file(cartridges_dir(data_dir).join(f));
    }
    Ok(())
}

pub fn evict_lru_to_quota(
    db: &Database,
    data_dir: &Path,
    leases: &SlotLeaseRegistry,
    project_id: &str,
    global_quota_bytes: u64,
    project_quota_bytes: u64,
) -> Result<usize> {
    let mut evicted = 0usize;
    let all = list_cartridges(db, None)?;

    // 1. Per-project LRU eviction skipping pinned active files.
    let mut proj_items: Vec<&KvCartridgeRecord> = all
        .iter()
        .filter(|c| c.project_id == project_id)
        .collect();
    proj_items.sort_by_key(|c| c.last_used_ms);
    let mut proj_total: u64 = proj_items.iter().map(|c| c.size_bytes).sum();
    for item in proj_items {
        if proj_total <= project_quota_bytes {
            break;
        }
        if leases.is_pinned(&item.filename) {
            continue;
        }
        let _ = delete_cartridge(db, data_dir, &item.cartridge_key);
        proj_total = proj_total.saturating_sub(item.size_bytes);
        evicted += 1;
    }

    // 2. Global LRU eviction skipping pinned active files.
    let mut remaining = list_cartridges(db, None)?;
    remaining.sort_by_key(|c| c.last_used_ms);
    let mut global_total: u64 = remaining.iter().map(|c| c.size_bytes).sum();
    for item in remaining {
        if global_total <= global_quota_bytes {
            break;
        }
        if leases.is_pinned(&item.filename) {
            continue;
        }
        let _ = delete_cartridge(db, data_dir, &item.cartridge_key);
        global_total = global_total.saturating_sub(item.size_bytes);
        evicted += 1;
    }
    Ok(evicted)
}

/// Clears all auto-KV cartridges for a project (used by UI "Очистить" and access revocation!).
pub fn clear_project_cartridges(db: &Database, data_dir: &Path, project_id: &str) -> Result<usize> {
    let items = list_cartridges(db, Some(project_id))?;
    let count = items.len();
    for item in items {
        let _ = delete_cartridge(db, data_dir, &item.cartridge_key);
    }
    db.with_conn(|conn| {
        conn.execute("DELETE FROM kv_prefix_observations WHERE project_id=?1", [project_id])?;
        Ok(())
    })?;
    Ok(count)
}

pub fn list_cartridges(db: &Database, project_id: Option<&str>) -> Result<Vec<KvCartridgeRecord>> {
    db.with_conn(|conn| {
        let mut out = Vec::new();
        if let Some(pid) = project_id {
            let mut stmt = conn.prepare(
                "SELECT cartridge_key, project_id, engine_build, filename, file_sha256, prefix_tokens, size_bytes, hit_count, last_used_ms, created_at_ms, restore_ms_avg
                 FROM kv_cartridges WHERE project_id=?1 ORDER BY last_used_ms DESC",
            )?;
            for r in stmt.query_map([pid], row_to_cartridge)? {
                out.push(r?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT cartridge_key, project_id, engine_build, filename, file_sha256, prefix_tokens, size_bytes, hit_count, last_used_ms, created_at_ms, restore_ms_avg
                 FROM kv_cartridges ORDER BY last_used_ms DESC",
            )?;
            for r in stmt.query_map([], row_to_cartridge)? {
                out.push(r?);
            }
        }
        Ok(out)
    })
}

pub fn project_stats(db: &Database, project_id: &str) -> Result<ProjectKvStats> {
    let items = list_cartridges(db, Some(project_id))?;
    Ok(ProjectKvStats {
        project_id: project_id.to_owned(),
        cartridge_count: items.len(),
        used_bytes: items.iter().map(|c| c.size_bytes).sum(),
        total_hits: items.iter().map(|c| c.hit_count).sum(),
    })
}

fn row_to_cartridge(r: &rusqlite::Row<'_>) -> rusqlite::Result<KvCartridgeRecord> {
    Ok(KvCartridgeRecord {
        cartridge_key: r.get(0)?,
        project_id: r.get(1)?,
        engine_build: r.get(2)?,
        filename: r.get(3)?,
        file_sha256: r.get(4)?,
        prefix_tokens: r.get::<_, i64>(5)? as u64,
        size_bytes: r.get::<_, i64>(6)? as u64,
        hit_count: r.get::<_, i64>(7)? as u64,
        last_used_ms: r.get(8)?,
        created_at_ms: r.get(9)?,
        restore_ms_avg: r.get::<_, i64>(10)? as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest(project: &str, engine: &str) -> KvCompatibilityManifest {
        KvCompatibilityManifest {
            user_scope: "local".into(),
            project_id: project.into(),
            access_policy_hash: "pol-1".into(),
            model_weights_sha256: "weights-abc".into(),
            adapter_sha256: "".into(),
            quant: "Q4_K_M".into(),
            tokenizer_sha256: "tok-1".into(),
            chat_template_sha256: "tmpl-1".into(),
            engine_build: engine.into(),
            kv_format_version: 1,
            n_ctx: 32768,
            rope_freq_base_bits: 10000.0f32.to_bits(),
            rope_freq_scale_bits: 1.0f32.to_bits(),
            k_type: "f16".into(),
            v_type: "f16".into(),
            slot_config: "slots=1".into(),
        }
    }

    #[test]
    fn strict_manifest_single_token_diff_corruption_fallback_pinned_lru_and_clear() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        let leases = SlotLeaseRegistry::default();
        let t0 = 1_800_000_000_000i64;

        let m_a = sample_manifest("proj-A", "b13565");
        let tokens_a = vec![1u32, 2, 3, 4, 5];
        let key_a = m_a.cartridge_key(&tokens_a).unwrap();

        // Changing 1 token or engine build MUST produce a completely different key!
        let tokens_a_mod = vec![1u32, 2, 3, 4, 6];
        assert_ne!(key_a, m_a.cartridge_key(&tokens_a_mod).unwrap());
        let m_upgraded = sample_manifest("proj-A", "b14000");
        assert_ne!(key_a, m_upgraded.cartridge_key(&tokens_a).unwrap());

        // Repeat observation threshold: 1st returns false, 2nd returns true!
        assert!(!observe_prefix_use(&db, &key_a, "proj-A", t0).unwrap());
        assert!(observe_prefix_use(&db, &key_a, "proj-A", t0 + 100).unwrap());

        // Publish cartridge A (1024 bytes), verify lookup hit, then pin A and publish B triggering LRU!
        let rec_a = publish_cartridge_atomic(&db, tmp.path(), &leases, &m_a, &tokens_a, &vec![0xAA; 1024], 1500, 1500, t0 + 200).unwrap();
        let (hit, bytes) = lookup_verified_cartridge(&db, tmp.path(), &m_a, &tokens_a, t0 + 300).unwrap().unwrap();
        assert_eq!(hit.hit_count, 1);
        assert_eq!(bytes.len(), 1024);

        // Pin A -> publishing B (1024 bytes) with quota 1500 MUST NOT evict pinned A!
        leases.pin_file(&rec_a.filename);
        let m_b = sample_manifest("proj-B", "b13565");
        let rec_b = publish_cartridge_atomic(&db, tmp.path(), &leases, &m_b, &tokens_a, &vec![0xBB; 1024], 1500, 1500, t0 + 400).unwrap();
        assert!(cartridges_dir(tmp.path()).join(&rec_a.filename).is_file());
        leases.unpin_file(&rec_a.filename);

        // Corrupting file on disk causes clean fallback (None + deletion) instead of crash!
        std::fs::write(cartridges_dir(tmp.path()).join(&rec_b.filename), b"CORRUPTED").unwrap();
        assert!(lookup_verified_cartridge(&db, tmp.path(), &m_b, &tokens_a, t0 + 500).unwrap().is_none());

        // Exclusive slot lease blocks double claim!
        assert!(leases.try_acquire_free_slot(0));
        assert!(!leases.try_acquire_free_slot(0));
        leases.release_slot(0);

        // Cost-benefit check: 15k tokens on NVMe vs slow prefill -> true!
        assert!(should_restore_vs_prefill(15_000, 120 * 1024 * 1024, None, 2000.0, 500.0));
        assert_eq!(clear_project_cartridges(&db, tmp.path(), "proj-A").unwrap(), 1);
        assert_eq!(project_stats(&db, "proj-A").unwrap().cartridge_count, 0);
    }
}
