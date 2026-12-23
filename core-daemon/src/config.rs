use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Профиль баланса скорости и качества (док. 02, раздел 3.2)
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PerformanceProfile {
    Speed,
    Balanced,
    Quality,
}

impl Default for PerformanceProfile {
    fn default() -> Self {
        Self::Balanced
    }
}

/// Роль устройства (док. 02, раздел 1)
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeviceRole {
    Unset,
    InferenceHost,
    RemoteClient,
}

impl Default for DeviceRole {
    fn default() -> Self {
        Self::Unset
    }
}

/// Трёхуровневые настройки Vetro AI (док. 02, раздел 3; док. 03, разделы 3-6)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    // --- Роль и интерфейс ---
    pub device_role: DeviceRole,
    pub dark_theme: bool,

    // --- Основные пользовательские настройки (уровень 2) ---
    pub profile: PerformanceProfile,
    pub do_not_disturb: bool,
    pub vram_limit_percent: u8,
    pub models_dir: String,
    pub allow_large_auto_downloads: bool,
    pub auto_unload_minutes: u32,
    pub auto_start_host: bool,
    pub lan_remote_enabled: bool,
    pub cloud_relay_enabled: bool,
    pub cloud_relay_url: String,

    // --- Облачный GPU (док. 03, разделы 3-4; док. 04, раздел 3) ---
    pub cloud_default_time_limit_minutes: u32,
    pub cloud_idle_shutdown_minutes: u32,
    pub cloud_warning_before_limit_minutes: u32,

    // --- Расширенные настройки (уровень 3) ---
    pub preferred_engine: String, // "auto" | "llama_cpp" | "localai"
    pub preferred_accelerator: String, // "auto" | "cuda" | "rocm" | "vulkan" | "metal" | "cpu"
    pub manual_gpu_layers: Option<i32>,
    pub manual_context_length: Option<u32>,
    pub manual_threads: Option<u32>,
    pub manual_batch_size: Option<u32>,
    pub kv_cache_quant: String, // "f16" | "q8_0" | "q4_0"
    pub download_parallel_connections: usize,
    /// Mount point of the disk new models are downloaded to; empty means the disk of the data folder.
    pub download_disk: String,
    pub download_speed_limit_kbps: Option<u64>,
    pub auto_update_engines: bool,
    /// "auto" | "cuda" | "standard": which llama.cpp build to use once the user has chosen one.
    pub engine_variant: String,
    /// Summarise earlier messages before the context window overflows.
    pub auto_compact_enabled: bool,
    pub agent_forget_enabled: bool,
    pub agent_forget_excluded_models: Vec<String>,
    pub auto_compact_percent: u8,
    pub auto_update_models_require_confirm: bool,

    // --- Нативные модули и скиллы (переключатели в Настройках + ленивая установка) ---
    pub module_graft_enabled: bool,
    pub module_rag_enabled: bool,
    pub module_web_search_enabled: bool,
    pub searxng_url: String,
    pub module_mcp_enabled: bool,
    pub module_kv_cache_enabled: bool,
    pub module_voice_enabled: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        let default_models_dir = default_data_dir()
            .join("models")
            .to_string_lossy()
            .to_string();
        Self {
            device_role: DeviceRole::Unset,
            dark_theme: true,
            profile: PerformanceProfile::Balanced,
            do_not_disturb: false,
            vram_limit_percent: 85,
            models_dir: default_models_dir,
            allow_large_auto_downloads: false,
            auto_unload_minutes: 15,
            auto_start_host: false,
            lan_remote_enabled: false,
            cloud_relay_enabled: false,
            cloud_relay_url: String::new(),
            cloud_default_time_limit_minutes: 120,
            cloud_idle_shutdown_minutes: 3,
            cloud_warning_before_limit_minutes: 3,
            preferred_engine: "auto".to_string(),
            preferred_accelerator: "auto".to_string(),
            manual_gpu_layers: None,
            manual_context_length: None,
            manual_threads: None,
            manual_batch_size: None,
            kv_cache_quant: "f16".to_string(),
            download_parallel_connections: 6,
            download_disk: String::new(),
            download_speed_limit_kbps: None,
            auto_update_engines: true,
            engine_variant: "auto".to_string(),
            auto_compact_enabled: true,
            agent_forget_enabled: true,
            agent_forget_excluded_models: Vec::new(),
            auto_compact_percent: 80,
            auto_update_models_require_confirm: true,
            module_graft_enabled: true,
            module_rag_enabled: true,
            module_web_search_enabled: false,
            searxng_url: String::new(),
            module_mcp_enabled: true,
            module_kv_cache_enabled: true,
            module_voice_enabled: false,
        }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct HostPaths {
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    pub blobs_dir: PathBuf,
    pub staging_dir: PathBuf,
    pub engines_dir: PathBuf,
    pub artifacts_dir: PathBuf,
    pub kv_snapshots_dir: PathBuf,
}

impl HostPaths {
    pub fn from_data_dir(data_dir: PathBuf) -> std::io::Result<Self> {
        let blobs_dir = data_dir.join("blobs").join("sha256");
        let staging_dir = data_dir.join("staging");
        let engines_dir = data_dir.join("engines");
        let artifacts_dir = data_dir.join("artifacts");
        let models_dir = data_dir.join("models");
        let kv_snapshots_dir = data_dir.join("kv_snapshots");
        for dir in [
            &data_dir,
            &blobs_dir,
            &staging_dir,
            &engines_dir,
            &artifacts_dir,
            &models_dir,
            &kv_snapshots_dir,
        ] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(Self {
            db_path: data_dir.join("vetro_ai.db"),
            data_dir,
            blobs_dir,
            staging_dir,
            engines_dir,
            artifacts_dir,
            kv_snapshots_dir,
        })
    }
}

pub fn default_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let mind = PathBuf::from(&local).join("VetroMind");
            let legacy = PathBuf::from(&local).join("VetroAI");
            if !mind.exists() && legacy.exists() {
                return legacy;
            }
            return mind;
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let mind = PathBuf::from(&home).join(".vetro-mind");
        let legacy = PathBuf::from(&home).join(".vetro-ai");
        if !mind.exists() && legacy.exists() {
            return legacy;
        }
        return mind;
    }
    PathBuf::from(".vetro-mind-data")
}
