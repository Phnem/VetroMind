#![allow(dead_code)]
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Same as AppMeta.VERSION in the app.
pub const APP_VERSION: &str = "1.0.1-Beta_Hotfix2";

/// How the host names itself when it fetches for someone. Its own API refuses this name, so a page or a file
/// asked for at the host's address never passes for a program on this computer.
pub const SELF_AGENT: &str = "VetroMind-Host/";

/// Класс обновляемой сущности в единой системе обновлений Vetro AI (док. 03, раздел 6)
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UpdateComponentKind {
    App,
    Engine,
    Dependency,
    Model,
}

/// Состояние обновления — прямой перенос конечного автомата UpdateState из Vetro Collection
/// (`AppUpdateManager.kt` / `UpdateModels.kt`), живущего в фоновом демоне независимо от UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum UnifiedUpdateState {
    Unavailable,
    Idle,
    Checking,
    UpToDate { checked_at_ms: i64 },
    Available {
        target_version: String,
        size_bytes: u64,
        sha256: Option<String>,
        requires_user_confirmation: bool,
        changelog: Option<String>,
    },
    Downloading {
        target_version: String,
        done_bytes: u64,
        total_bytes: u64,
        speed_bps: u64,
    },
    Ready {
        target_version: String,
        rollback_available: bool,
    },
    Failed {
        reason: String, // "check" | "download" | "verify" | "install"
        detail: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComponentUpdateStatus {
    pub id: String,
    pub kind: UpdateComponentKind,
    pub display_name: String,
    pub current_version: String,
    pub policy: String, // "auto_with_rollback" | "confirm_required" | "manual"
    pub state: UnifiedUpdateState,
}

/// Заложенный интерфейс дельтовых обновлений (док. 04, раздел 5).
/// Реализация самого бинарного патчинга подключается после стабилизации полных загрузок;
/// при несовпадении исходного/целевого SHA-256 или низкой экономии выполняется fallback на полную загрузку.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeltaPatchManifest {
    pub base_sha256: String,
    pub target_sha256: String,
    pub patch_url: String,
    pub patch_size_bytes: u64,
    pub full_size_bytes: u64,
}

pub trait DeltaPatchStrategy: Send + Sync {
    fn can_apply(&self, manifest: &DeltaPatchManifest) -> bool {
        // Если патч даёт меньше 20% экономии — выгоднее и надёжнее полная загрузка
        manifest.full_size_bytes > 0
            && manifest.patch_size_bytes < (manifest.full_size_bytes * 80 / 100)
    }

    fn apply_patch(
        &self,
        base_file: &Path,
        patch_file: &Path,
        staging_output: &Path,
        manifest: &DeltaPatchManifest,
    ) -> Result<()>;
}

/// Заглушка стратегии по умолчанию: всегда делегирует к полной проверенной загрузке.
pub struct FullDownloadFallbackStrategy;

impl DeltaPatchStrategy for FullDownloadFallbackStrategy {
    fn can_apply(&self, _manifest: &DeltaPatchManifest) -> bool {
        false
    }

    fn apply_patch(
        &self,
        _base_file: &Path,
        _patch_file: &Path,
        _staging_output: &Path,
        _manifest: &DeltaPatchManifest,
    ) -> Result<()> {
        anyhow::bail!("Delta patching not yet enabled; fall back to full verified download")
    }
}

pub fn default_update_statuses(
    llama_version: Option<String>,
    llama_managed_update: Option<String>,
    whisper_version: Option<String>,
    whisper_managed_update: Option<String>,
    localai_version: Option<String>,
    auto_update_engines: bool,
    models_require_confirm: bool,
) -> Vec<ComponentUpdateStatus> {
    let now = chrono::Utc::now().timestamp_millis();
    let engine_policy = if auto_update_engines {
        "auto_with_rollback"
    } else {
        "confirm_required"
    };
    let managed_state = |tag: Option<String>| match tag {
        Some(target_version) => UnifiedUpdateState::Ready {
            target_version,
            rollback_available: true,
        },
        None => UnifiedUpdateState::Idle,
    };
    vec![
        ComponentUpdateStatus {
            id: "vetro-mind-app".into(),
            kind: UpdateComponentKind::App,
            display_name: "Vetro Mind (App & Daemon)".into(),
            current_version: APP_VERSION.into(),
            policy: "auto_with_rollback".into(),
            state: UnifiedUpdateState::UpToDate { checked_at_ms: now },
        },
        ComponentUpdateStatus {
            id: "engine-llama-cpp".into(),
            kind: UpdateComponentKind::Engine,
            display_name: "llama.cpp (llama-server)".into(),
            current_version: llama_version
                .or_else(|| llama_managed_update.clone())
                .unwrap_or_else(|| "не установлен (ленивая установка)".into()),
            policy: engine_policy.into(),
            state: managed_state(llama_managed_update),
        },
        ComponentUpdateStatus {
            id: "engine-whisper-cpp".into(),
            kind: UpdateComponentKind::Engine,
            display_name: "whisper.cpp (whisper-server)".into(),
            current_version: whisper_version
                .or_else(|| whisper_managed_update.clone())
                .unwrap_or_else(|| "не установлен (ленивая установка)".into()),
            policy: engine_policy.into(),
            state: managed_state(whisper_managed_update),
        },
        ComponentUpdateStatus {
            id: "engine-localai".into(),
            kind: UpdateComponentKind::Engine,
            display_name: "LocalAI".into(),
            current_version: localai_version.unwrap_or_else(|| "не установлен (опционально)".into()),
            policy: engine_policy.into(),
            state: UnifiedUpdateState::Idle,
        },
        ComponentUpdateStatus {
            id: "models-registry".into(),
            kind: UpdateComponentKind::Model,
            display_name: "Установленные модели".into(),
            current_version: "Ревизии Hugging Face".into(),
            policy: if models_require_confirm {
                "confirm_required".into()
            } else {
                "auto_with_rollback".into()
            },
            state: UnifiedUpdateState::Idle,
        },
    ]
}
