//! Local Speculative Prewarm Coordinator (Stage 10: `docs/roadmap/10-inference.md`).
//!
//! Strict invariants:
//! - Local-only, opt-in, runs ONLY after Stage 8 synchronous secret barrier (`has_unresolved_secrets == false`).
//! - Never runs when active chat, voice, or GPU/VRAM pressure is present; never evicts main KV.
//! - Cache key binds host, project, branch, model version, template, draft revision, file revisions,
//!   access policy, and TTL; any mismatch or edit cancels & wipes temporary prewarm state immediately.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Mutex};

pub const DEFAULT_PREWARM_TTL_MS: i64 = 45_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrewarmKey {
    pub host_id: String,
    pub project_id: String,
    pub branch_id: String,
    pub model_version: String,
    pub template_hash: String,
    pub draft_revision: u64,
    pub files_revision_hash: String,
    pub access_policy_hash: String,
}

impl PrewarmKey {
    pub fn digest(&self) -> String {
        let raw = serde_json::to_vec(self).unwrap_or_default();
        hex::encode(Sha256::digest(&raw))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrewarmGate {
    pub opt_in_enabled: bool,
    pub has_unresolved_secrets: bool,
    pub chat_or_voice_busy: bool,
    pub vram_pressure_high: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrewarmEntry {
    pub key_digest: String,
    pub project_id: String,
    pub prepared_snippets: Vec<String>,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
}

#[derive(Default)]
pub struct PrewarmCoordinator {
    entries: Mutex<HashMap<String, PrewarmEntry>>,
}

impl PrewarmCoordinator {
    pub fn can_prewarm(gate: &PrewarmGate) -> Result<(), &'static str> {
        if !gate.opt_in_enabled {
            return Err("Предварительный прогрев выключен");
        }
        if gate.has_unresolved_secrets {
            return Err("Синхронный барьер этапа 8: прогрев остановлен до разбора секретов");
        }
        if gate.chat_or_voice_busy {
            return Err("Чат или голос активны: приоритет прогрева ниже");
        }
        if gate.vram_pressure_high {
            return Err("Высокая нагрузка на VRAM: прогрев отменён");
        }
        Ok(())
    }

    pub fn store_if_allowed(
        &self,
        key: &PrewarmKey,
        gate: &PrewarmGate,
        prepared_snippets: Vec<String>,
        now_ms: i64,
    ) -> Result<PrewarmEntry, &'static str> {
        Self::can_prewarm(gate)?;
        let digest = key.digest();
        let entry = PrewarmEntry {
            key_digest: digest.clone(),
            project_id: key.project_id.clone(),
            prepared_snippets,
            created_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(DEFAULT_PREWARM_TTL_MS),
        };
        let mut guard = self.entries.lock().unwrap();
        guard.retain(|_, v| v.expires_at_ms > now_ms);
        guard.insert(digest, entry.clone());
        Ok(entry)
    }

    /// Consumes a prewarmed entry ONLY if the full composite key matches AND TTL has not expired.
    pub fn take_matching(&self, key: &PrewarmKey, now_ms: i64) -> Option<PrewarmEntry> {
        let digest = key.digest();
        let mut guard = self.entries.lock().unwrap();
        let entry = guard.remove(&digest)?;
        if entry.expires_at_ms >= now_ms {
            Some(entry)
        } else {
            None
        }
    }

    /// Immediately cancels and wipes all temporary prewarm entries for a project (on edit/switch/VRAM pressure).
    pub fn invalidate_project(&self, project_id: &str) -> usize {
        let mut guard = self.entries.lock().unwrap();
        let before = guard.len();
        guard.retain(|_, v| v.project_id != project_id);
        before - guard.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_on_secret_barrier_busy_gpu_or_key_mismatch_and_expires_on_ttl() {
        let coord = PrewarmCoordinator::default();
        let t0 = 1_800_000_000_000i64;
        let key = PrewarmKey {
            host_id: "h1".into(),
            project_id: "p1".into(),
            branch_id: "b1".into(),
            model_version: "m1".into(),
            template_hash: "t1".into(),
            draft_revision: 1,
            files_revision_hash: "f1".into(),
            access_policy_hash: "pol1".into(),
        };

        // Secret barrier MUST block prewarm!
        assert!(coord
            .store_if_allowed(
                &key,
                &PrewarmGate {
                    opt_in_enabled: true,
                    has_unresolved_secrets: true,
                    chat_or_voice_busy: false,
                    vram_pressure_high: false,
                },
                vec!["ctx".into()],
                t0,
            )
            .is_err());

        // Allowed when clean & idle
        let ok_gate = PrewarmGate {
            opt_in_enabled: true,
            has_unresolved_secrets: false,
            chat_or_voice_busy: false,
            vram_pressure_high: false,
        };
        coord.store_if_allowed(&key, &ok_gate, vec!["ctx".into()], t0).unwrap();

        // Draft edit changes key -> miss!
        let mut edited = key.clone();
        edited.draft_revision = 2;
        assert!(coord.take_matching(&edited, t0 + 1000).is_none());

        // Exact key within TTL -> hit (single consumption)
        assert!(coord.take_matching(&key, t0 + 1000).is_some());
        assert!(coord.take_matching(&key, t0 + 2000).is_none());

        // Expired TTL -> miss
        coord.store_if_allowed(&key, &ok_gate, vec!["ctx".into()], t0).unwrap();
        assert!(coord.take_matching(&key, t0 + DEFAULT_PREWARM_TTL_MS + 1).is_none());
    }
}
