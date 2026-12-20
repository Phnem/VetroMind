//! Кроссплатформенный менеджер нативных бинарников для Computer Use и Браузера:
//! - `agent-browser` (Vercel Labs, Apache-2.0) — быстрый Rust CLI/MCP для браузера без Docker.
//! - `cua-driver` (trycua/cua, MIT) — кроссплатформенный Rust-драйвер ОС (4 компактных MCP-инструмента).
//! - `munim-computer-use` (Apache-2.0) — 5.6 МБ UIA+OCR MCP-сервер с политиками и защитой паролей.
//!
//! Бинарники скачиваются лениво по явному запросу пользователя в `<data_dir>/tools/<id>/`
//! и автоматически подхватываются в `McpPool` и встроенном инструменте `browser`.

use anyhow::{bail, ensure, Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchiveKind {
    RawBinary,
    Zip,
    TarGz,
}

#[derive(Debug, Clone)]
struct AssetSpec {
    url: String,
    kind: ArchiveKind,
    exe_name: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeToolStatus {
    pub id: String,
    pub name: String,
    pub version: String,
    pub license: String,
    pub description: String,
    pub size_hint: String,
    pub supported: bool,
    pub installed: bool,
    pub source: String, // "managed" | "path" | "none"
    pub binary_path: Option<String>,
}

const TOOL_IDS: &[&str] = &["agent-browser", "cua-driver", "munim-computer-use"];

pub fn is_known_tool(id: &str) -> bool {
    TOOL_IDS.contains(&id)
}

fn tool_meta(id: &str) -> Option<(&'static str, &'static str, &'static str, &'static str, &'static str)> {
    match id {
        "agent-browser" => Some((
            "Agent Browser",
            "0.45.1",
            "Apache-2.0",
            "Нативный Rust-браузер по Accessibility-дереву (@e1) без Docker. Использует установленный Chrome/Edge.",
            "~24 МБ",
        )),
        "cua-driver" => Some((
            "Cua Driver",
            "0.79.3",
            "MIT",
            "Кроссплатформенный фоновый драйвер ОС и браузера (всего 4 MCP-инструмента, ~2K токенов).",
            "~32 МБ",
        )),
        "munim-computer-use" => Some((
            "Munim Computer Use",
            "0.20.1",
            "Apache-2.0",
            "Компактный MCP с UIA+OCR, политиками allow/ask/block, защитой паролей и стоп-клавишей Esc×2.",
            "~2 МБ",
        )),
        _ => None,
    }
}

fn exe_filename(id: &str) -> &'static str {
    if cfg!(windows) {
        match id {
            "agent-browser" => "agent-browser.exe",
            "cua-driver" => "cua-driver.exe",
            "munim-computer-use" => "munim-computer-use.exe",
            _ => "",
        }
    } else {
        match id {
            "agent-browser" => "agent-browser",
            "cua-driver" => "cua-driver",
            "munim-computer-use" => "munim-computer-use",
            _ => "",
        }
    }
}

fn asset_for_platform(id: &str, os: &str, arch: &str) -> Option<AssetSpec> {
    match id {
        "agent-browser" => {
            let tag = "v0.45.1";
            let (file, exe) = match (os, arch) {
                ("windows", "x86_64") => ("agent-browser-win32-x64.exe", "agent-browser.exe"),
                ("macos", "aarch64") => ("agent-browser-darwin-arm64", "agent-browser"),
                ("macos", "x86_64") => ("agent-browser-darwin-x64", "agent-browser"),
                ("linux", "x86_64") => ("agent-browser-linux-x64", "agent-browser"),
                ("linux", "aarch64") => ("agent-browser-linux-arm64", "agent-browser"),
                _ => return None,
            };
            Some(AssetSpec {
                url: format!("https://github.com/vercel-labs/agent-browser/releases/download/{tag}/{file}"),
                kind: ArchiveKind::RawBinary,
                exe_name: exe,
            })
        }
        "cua-driver" => {
            let tag = "cua-driver-rs-v0.79.3";
            let ver = "0.79.3";
            let (file, kind, exe) = match (os, arch) {
                ("windows", "x86_64") => (format!("cua-driver-rs-{ver}-windows-x86_64-binary.zip"), ArchiveKind::Zip, "cua-driver.exe"),
                ("windows", "aarch64") => (format!("cua-driver-rs-{ver}-windows-arm64-binary.zip"), ArchiveKind::Zip, "cua-driver.exe"),
                ("macos", "aarch64" | "x86_64") => (format!("cua-driver-rs-{ver}-darwin-universal-binary.tar.gz"), ArchiveKind::TarGz, "cua-driver"),
                ("linux", "x86_64") => (format!("cua-driver-rs-{ver}-linux-x86_64-binary.tar.gz"), ArchiveKind::TarGz, "cua-driver"),
                ("linux", "aarch64") => (format!("cua-driver-rs-{ver}-linux-arm64-binary.tar.gz"), ArchiveKind::TarGz, "cua-driver"),
                _ => return None,
            };
            Some(AssetSpec {
                url: format!("https://github.com/trycua/cua/releases/download/{tag}/{file}"),
                kind,
                exe_name: exe,
            })
        }
        "munim-computer-use" => {
            let tag = "v0.20.1";
            let (file, kind, exe) = match (os, arch) {
                ("windows", "x86_64") => ("munim-computer-use-windows-x64.zip", ArchiveKind::Zip, "munim-computer-use.exe"),
                ("macos", "aarch64" | "x86_64") => ("munim-computer-use-macos-universal.zip", ArchiveKind::Zip, "munim-computer-use"),
                ("linux", "x86_64") => ("munim-computer-use-linux-x64.tar.gz", ArchiveKind::TarGz, "munim-computer-use"),
                ("linux", "aarch64") => ("munim-computer-use-linux-arm64.tar.gz", ArchiveKind::TarGz, "munim-computer-use"),
                _ => return None,
            };
            Some(AssetSpec {
                url: format!("https://github.com/munimtechnologies/munim-computer-use/releases/download/{tag}/{file}"),
                kind,
                exe_name: exe,
            })
        }
        _ => None,
    }
}

/// Ищет бинарник сначала в `<tools_dir>/<id>/`, затем в системном `PATH`.
pub fn resolve_managed_or_path(command: &str, tools_dir: Option<&Path>) -> Option<PathBuf> {
    let base = command.trim().trim_end_matches(".exe");
    if is_known_tool(base) {
        if let Some(dir) = tools_dir {
            if let Some(found) = find_managed_binary(dir, base) {
                return Some(found);
            }
        }
        if let Some(found) = find_on_path(exe_filename(base)) {
            return Some(found);
        }
    }
    None
}

fn find_managed_binary(tools_dir: &Path, id: &str) -> Option<PathBuf> {
    let target_name = exe_filename(id);
    if target_name.is_empty() {
        return None;
    }
    let root = tools_dir.join(id);
    let direct = root.join(target_name);
    if direct.is_file() {
        return Some(direct);
    }
    find_file_recursive(&root, target_name, 0)
}

fn find_file_recursive(dir: &Path, file_name: &str, depth: usize) -> Option<PathBuf> {
    if depth > 4 || !dir.is_dir() {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() && p.file_name().and_then(|n| n.to_str()) == Some(file_name) {
            return Some(p);
        }
        if p.is_dir() {
            if let Some(found) = find_file_recursive(&p, file_name, depth + 1) {
                return Some(found);
            }
        }
    }
    None
}

fn find_on_path(file_name: &str) -> Option<PathBuf> {
    if file_name.is_empty() {
        return None;
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join(file_name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

pub fn list_statuses(tools_dir: &Path) -> Vec<NativeToolStatus> {
    TOOL_IDS
        .iter()
        .filter_map(|&id| status_of(tools_dir, id))
        .collect()
}

pub fn status_of(tools_dir: &Path, id: &str) -> Option<NativeToolStatus> {
    let (name, version, license, description, size_hint) = tool_meta(id)?;
    let supported = asset_for_platform(id, std::env::consts::OS, std::env::consts::ARCH).is_some();
    let (installed, source, binary_path) = if let Some(p) = find_managed_binary(tools_dir, id) {
        (true, "managed".to_string(), Some(p.to_string_lossy().to_string()))
    } else if let Some(p) = find_on_path(exe_filename(id)) {
        (true, "path".to_string(), Some(p.to_string_lossy().to_string()))
    } else {
        (false, "none".to_string(), None)
    };
    Some(NativeToolStatus {
        id: id.to_string(),
        name: name.to_string(),
        version: version.to_string(),
        license: license.to_string(),
        description: description.to_string(),
        size_hint: size_hint.to_string(),
        supported,
        installed,
        source,
        binary_path,
    })
}

/// Скачивает и распаковывает официальный релиз бинарника в `<tools_dir>/<id>/`.
pub async fn install_binary(http: &Client, tools_dir: &Path, id: &str) -> Result<NativeToolStatus> {
    ensure!(is_known_tool(id), "Неизвестный нативный инструмент: {id}");
    let spec = asset_for_platform(id, std::env::consts::OS, std::env::consts::ARCH)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Для платформы {}/{} нет готовой сборки «{id}»",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        })?;

    let dest_dir = tools_dir.join(id);
    let staging_dir = tools_dir.join(format!(".staging-{id}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&staging_dir)
        .with_context(|| format!("Не удалось создать папку {}", staging_dir.display()))?;

    let result = async {
        tracing::info!(tool = id, url = %spec.url, "Downloading native tool binary");
        let resp = http
            .get(&spec.url)
            .timeout(std::time::Duration::from_secs(180))
            .send()
            .await
            .context("Не удалось скачать релиз с GitHub")?;
        ensure!(
            resp.status().is_success(),
            "GitHub вернул HTTP {} при скачивании «{id}»",
            resp.status().as_u16()
        );

        let bytes = resp.bytes().await.context("Ошибка чтения тела релиза")?;
        use sha2::{Digest, Sha256};
        let digests: serde_json::Value = serde_json::from_str(include_str!("native-digests.json"))?;
        let file = spec.url.rsplit('/').next().unwrap_or_default();
        ensure!(digests[file] == hex::encode(Sha256::digest(&bytes)), "Не совпала SHA-256 релиза {file}");

        match spec.kind {
            ArchiveKind::RawBinary => {
                let target = staging_dir.join(spec.exe_name);
                let mut f = tokio::fs::File::create(&target).await?;
                f.write_all(&bytes).await?;
                f.flush().await?;
                set_executable_if_unix(&target)?;
            }
            ArchiveKind::Zip => {
                let zip_path = staging_dir.join("archive.zip");
                tokio::fs::write(&zip_path, &bytes).await?;
                extract_zip(&zip_path, &staging_dir).await?;
                let _ = std::fs::remove_file(&zip_path);
            }
            ArchiveKind::TarGz => {
                let tgz_path = staging_dir.join("archive.tar.gz");
                tokio::fs::write(&tgz_path, &bytes).await?;
                extract_tar_gz(&tgz_path, &staging_dir).await?;
                let _ = std::fs::remove_file(&tgz_path);
            }
        }

        let found = find_file_recursive(&staging_dir, spec.exe_name, 0)
            .ok_or_else(|| anyhow::anyhow!("После распаковки не найден файл {}", spec.exe_name))?;
        set_executable_if_unix(&found)?;

        let backup = tools_dir.join(format!(".previous-{id}-{}", uuid::Uuid::new_v4()));
        let replacing = dest_dir.exists();
        if replacing { std::fs::rename(&dest_dir, &backup)?; }
        if let Err(e) = std::fs::rename(&staging_dir, &dest_dir) {
            if replacing { std::fs::rename(&backup, &dest_dir)?; }
            return Err(e.into());
        }
        if replacing { let _ = std::fs::remove_dir_all(backup); }
        Ok::<(), anyhow::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(e);
    }

    status_of(tools_dir, id)
        .filter(|s| s.installed)
        .ok_or_else(|| anyhow::anyhow!("Установка завершилась, но бинарник «{id}» не найден"))
}

pub fn uninstall_binary(tools_dir: &Path, id: &str) -> Result<bool> {
    ensure!(is_known_tool(id), "Неизвестный нативный инструмент: {id}");
    let dest = tools_dir.join(id);
    if dest.exists() {
        std::fs::remove_dir_all(&dest)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

/// Находит установленный системный Chrome/Chromium/Edge для работы `agent-browser` без докачки 150 МБ браузера.
pub fn find_system_browser() -> Option<PathBuf> {
    #[cfg(windows)]
    let candidates: &[&str] = &[
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe",
    ];
    #[cfg(target_os = "macos")]
    let candidates: &[&str] = &[
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
    ];
    #[cfg(all(unix, not(target_os = "macos")))]
    let candidates: &[&str] = &[
        "/usr/bin/google-chrome",
        "/usr/bin/google-chrome-stable",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/usr/bin/microsoft-edge",
    ];

    for c in candidates {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }
    #[cfg(windows)]
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let p = PathBuf::from(local).join(r"Google\Chrome\Application\chrome.exe");
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

async fn extract_zip(zip_path: &Path, dest: &Path) -> Result<()> {
    let archive = zip_path.to_owned();
    let root = dest.to_owned();
    tokio::task::spawn_blocking(move || -> Result<()> {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(archive)?)?;
        zip.extract(root)?;
        Ok(())
    }).await?
}

async fn extract_tar_gz(tgz_path: &Path, dest: &Path) -> Result<()> {
    let mut cmd = tokio::process::Command::new("tar");
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let out = cmd
        .arg("-xzf")
        .arg(tgz_path)
        .arg("-C")
        .arg(dest)
        .output()
        .await
        .context("Не удалось запустить tar")?;
    if !out.status.success() {
        bail!(
            "tar завершился с ошибкой: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(())
}

fn set_executable_if_unix(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path)?.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(path, perms)?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_assets_cover_win_mac_linux() {
        for id in TOOL_IDS {
            for (os, arch) in [
                ("windows", "x86_64"),
                ("macos", "aarch64"),
                ("macos", "x86_64"),
                ("linux", "x86_64"),
                ("linux", "aarch64"),
            ] {
                let asset = asset_for_platform(id, os, arch);
                assert!(asset.is_some(), "missing asset for {id} on {os}/{arch}");
                let url = asset.unwrap().url;
                assert!(url.starts_with("https://github.com/"));
                let sums: serde_json::Value = serde_json::from_str(include_str!("native-digests.json")).unwrap();
                assert_eq!(sums[url.rsplit('/').next().unwrap()].as_str().unwrap().len(),64);
            }
        }
    }

    #[test]
    fn resolves_managed_binary_before_path() {
        let dir = tempfile::tempdir().unwrap();
        let tool_dir = dir.path().join("munim-computer-use");
        std::fs::create_dir_all(&tool_dir).unwrap();
        let exe = tool_dir.join(exe_filename("munim-computer-use"));
        std::fs::write(&exe, b"stub").unwrap();
        let resolved = resolve_managed_or_path("munim-computer-use", Some(dir.path())).unwrap();
        assert_eq!(resolved, exe);
        let st = status_of(dir.path(), "munim-computer-use").unwrap();
        assert!(st.installed);
        assert_eq!(st.source, "managed");
    }
}
