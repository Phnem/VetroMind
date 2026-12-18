use crate::backends::BackendStatus;
use anyhow::{bail, Result};
use std::path::PathBuf;

pub fn find_localai_binary() -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        "local-ai.exe"
    } else {
        "local-ai"
    };
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn detect_localai() -> BackendStatus {
    let external = std::env::var("VETRO_LOCALAI_URL").ok();
    if let Some(bin) = find_localai_binary() {
        BackendStatus {
            id: "localai".into(),
            display_name: "LocalAI (Unified Server)".into(),
            available: true,
            version: Some("local binary".into()),
            binary_path: Some(bin.to_string_lossy().to_string()),
            capabilities: vec![
                "text-generation".into(),
                "text-to-image".into(),
                "text-to-video".into(),
                "audio".into(),
                "embeddings".into(),
            ],
        }
    } else if let Some(url) = external {
        BackendStatus {
            id: "localai".into(),
            display_name: "LocalAI (External Endpoint)".into(),
            available: true,
            version: Some(url),
            binary_path: None,
            capabilities: vec![
                "text-generation".into(),
                "text-to-image".into(),
                "audio".into(),
            ],
        }
    } else {
        BackendStatus {
            id: "localai".into(),
            display_name: "LocalAI (Unified Server)".into(),
            available: false,
            version: None,
            binary_path: None,
            capabilities: vec![
                "text-generation".into(),
                "text-to-image".into(),
                "text-to-video".into(),
                "audio".into(),
            ],
        }
    }
}

pub fn resolve_or_spawn_localai(_port: u16) -> Result<String> {
    if let Ok(url) = std::env::var("VETRO_LOCALAI_URL") {
        return Ok(url);
    }
    bail!(
        "LocalAI не установлен локально и переменная VETRO_LOCALAI_URL не задана. Для GGUF-моделей используйте движок llama.cpp."
    )
}
