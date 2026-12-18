use crate::backends::BackendStatus;
use anyhow::{bail, Result};
use reqwest::Client;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tokio::process::{Child, Command as TokioCommand};

pub fn find_llama_server_binary() -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    };

    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if !dir.is_absolute() {
                continue;
            }
            let candidate = dir.join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    // Стандартный путь winget на Windows
    #[cfg(target_os = "windows")]
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let winget_dir = PathBuf::from(local)
            .join("Microsoft")
            .join("WinGet")
            .join("Packages");
        if let Ok(entries) = std::fs::read_dir(&winget_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if name.contains("llamacpp") {
                    let candidate = entry.path().join(exe_name);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
    }

    None
}

pub fn detect_llama_cpp(root: &Path) -> BackendStatus {
    if let Some(bin) = find_llama_server_binary()
        .or_else(|| super::install::installed(root, true))
        .or_else(|| super::install::installed(root, false))
    {
        let mut command = Command::new(&bin);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x08000000);
        let version = command.arg("--version").output().ok().and_then(|o| {
            let text = format!(
                "{}\n{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            text.lines()
                .find(|l| l.contains("version:") || l.contains("build"))
                .map(|l| l.trim().to_string())
        });
        BackendStatus {
            id: "llama_cpp".into(),
            display_name: "llama.cpp (llama-server)".into(),
            available: true,
            version,
            binary_path: Some(bin.to_string_lossy().to_string()),
            capabilities: vec![
                "text-generation".into(),
                "reasoning".into(),
                "embeddings".into(),
                "gguf".into(),
            ],
        }
    } else {
        BackendStatus {
            id: "llama_cpp".into(),
            display_name: "llama.cpp (llama-server)".into(),
            available: false,
            version: None,
            binary_path: None,
            capabilities: vec!["text-generation".into(), "gguf".into()],
        }
    }
}

pub fn spawn_llama_server(
    bin: &Path,
    model_path: &str,
    port: u16,
    gpu_layers: i32,
    ctx_size: u32,
    threads: u32,
    slot_save_path: Option<&Path>,
    extra_args: &[String],
) -> Result<Child> {
    let ngl = if gpu_layers < 0 {
        "999".to_string()
    } else {
        gpu_layers.to_string()
    };

    tracing::info!(
        bin = %bin.display(),
        model = model_path,
        port = port,
        ngl = %ngl,
        ctx = ctx_size,
        threads = threads,
        "Spawning llama-server"
    );

    let mut command = TokioCommand::new(bin);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut args = vec![
        "-m".to_string(),
        model_path.to_string(),
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        port.to_string(),
        "-ngl".to_string(),
        ngl,
        "-c".to_string(),
        ctx_size.to_string(),
        "-t".to_string(),
        threads.to_string(),
    ];
    if let Some(save_dir) = slot_save_path {
        let _ = std::fs::create_dir_all(save_dir);
        args.push("--slot-save-path".to_string());
        args.push(save_dir.to_string_lossy().to_string());
    }

    args.extend(extra_args.iter().cloned());

    let child = command
        .args(&args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;

    Ok(child)
}

pub async fn wait_until_ready(
    client: &Client,
    base_url: &str,
    child: &mut Child,
    timeout_secs: u64,
) -> Result<()> {
    let health_url = format!("{base_url}/health");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
    while std::time::Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            bail!("llama-server остановился при запуске ({status}). Проверьте модель и доступную память.");
        }
        if let Ok(resp) = client
            .get(&health_url)
            .timeout(std::time::Duration::from_secs(2))
            .send()
            .await
        {
            if resp.status().is_success() {
                return Ok(());
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    }
    bail!("llama-server не вышел в состояние готовности за {timeout_secs} сек");
}
