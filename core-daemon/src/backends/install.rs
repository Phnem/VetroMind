//! Pinned official llama.cpp release archives. Never run an installer or
//! change the user's PATH. Only publish a verified, runnable directory.
use anyhow::{bail, ensure, Context, Result};
use reqwest::Client;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::{io::AsyncWriteExt, process::Command};

const VERSION: &str = "b13418";
const MAX_BYTES: u64 = 40 * 1024 * 1024;

struct Package {
    suffix: &'static str,
    sha256: &'static str,
}

fn package(gpu: bool) -> Option<Package> {
    use std::env::consts::{ARCH, OS};
    let (suffix, sha256) = match (OS, ARCH, gpu) {
        ("windows", "x86_64", true) => (
            "win-vulkan-x64.zip",
            "a11727d76da7202156f9f06b46a06b043d09c6071465c590301c45f25cb8ea0a",
        ),
        ("windows", "x86_64", false) => (
            "win-cpu-x64.zip",
            "04e64b1c07fb7ef70a332fcb6ed44accbc444ef56600b3b4046cfdbf870d36b9",
        ),
        ("windows", "aarch64", true) => (
            "win-vulkan-arm64.zip",
            "a303b216d5a4d4fd86f722b3a54842df4e28891381b5d9ac54a1d2156fb9c04d",
        ),
        ("windows", "aarch64", false) => (
            "win-cpu-arm64.zip",
            "9ecd19f1a734625b3832ba5cb5b553c2de76adb89897604b3de33c16d7254290",
        ),
        ("linux", "x86_64", true) => (
            "ubuntu-vulkan-x64.tar.gz",
            "07d460140ef88c75309d2052c8bf76c85bad5260976e8b1610e94fd4e31cc7f5",
        ),
        ("linux", "x86_64", false) => (
            "ubuntu-x64.tar.gz",
            "acc02513631850b59f377104d043a054681a10d73a111e5933c52745c90a0f39",
        ),
        ("linux", "aarch64", true) => (
            "ubuntu-vulkan-arm64.tar.gz",
            "e3bd32a5bc79d0a83a261792cb663adf41f9b91f7b144ad6a9789ec96753d89b",
        ),
        ("linux", "aarch64", false) => (
            "ubuntu-arm64.tar.gz",
            "245f8c1b91f27df7b4270030b46dfe29faf16548b3a72d3ecd152958d86e2acb",
        ),
        ("macos", "aarch64", _) => (
            "macos-arm64.tar.gz",
            "b6e79526234c31dc9f464cc192ef40458c392471823652b1ad437bde417f2b8f",
        ),
        _ => return None,
    };
    Some(Package { suffix, sha256 })
}

fn server(dir: &Path) -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    };
    [dir.to_owned(), dir.join(format!("llama-{VERSION}"))]
        .into_iter()
        .map(|p| p.join(exe))
        .find(|p| p.is_file())
}

impl Package {
    fn name(&self) -> String {
        format!("llama-{VERSION}-bin-{}", self.suffix)
    }

    fn destination(&self, root: &Path) -> PathBuf {
        root.join(self.name().split('.').next().unwrap())
    }
}

pub fn installed(root: &Path, gpu: bool) -> Option<PathBuf> {
    let package = package(gpu)?;
    server(&package.destination(root))
}

async fn download(mut response: reqwest::Response, archive: &Path, digest: &str) -> Result<()> {
    let mut hasher = Sha256::new();
    let mut size = 0;
    let mut file = tokio::fs::File::create_new(archive).await?;
    while let Some(chunk) = response.chunk().await? {
        size += chunk.len() as u64;
        ensure!(size <= MAX_BYTES, "Неожиданный размер архива llama.cpp");
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    ensure!(
        hex::encode(hasher.finalize()) == digest,
        "Не совпала SHA-256 архива llama.cpp. Установка отменена."
    );
    Ok(())
}

async fn run(mut command: Command) -> Result<()> {
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let status = tokio::time::timeout(
        Duration::from_secs(40),
        command
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status(),
    )
    .await??;
    ensure!(status.success(), "Код завершения {status}");
    Ok(())
}

pub async fn ensure_installed(client: &Client, root: &Path, gpu: bool) -> Result<PathBuf> {
    if let Some(bin) = installed(root, gpu) {
        return Ok(bin);
    }
    let pkg = package(gpu)
        .context("Для этой платформы установите llama-server вручную и добавьте в PATH")?;
    let name = pkg.name();
    let target = pkg.destination(root);
    if target.exists() {
        bail!(
            "Неполная установка llama.cpp в {}. Проверьте папку движка.",
            target.display()
        );
    }
    let staging = tempfile::Builder::new()
        .prefix(".llama-")
        .tempdir_in(root)?;
    let archive = staging.path().join(&name);
    let unpacked = staging.path().join("unpacked");
    let url = format!("https://github.com/ggml-org/llama.cpp/releases/download/{VERSION}/{name}");
    tracing::info!(%name, "Installing llama.cpp for local inference");
    let response = client
        .get(url)
        .timeout(Duration::from_secs(240))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .context(
            "Не удалось скачать llama.cpp с GitHub. Проверьте подключение и повторите запуск.",
        )?;
    download(response, &archive, pkg.sha256).await?;
    tokio::fs::create_dir(&unpacked).await?;
    #[cfg(windows)]
    let tar = PathBuf::from(std::env::var_os("SystemRoot").context("SystemRoot не задан")?)
        .join("System32/tar.exe");
    #[cfg(not(windows))]
    let tar = "/usr/bin/tar";
    let mut unpack = Command::new(tar);
    unpack
        .arg("-xf")
        .arg(&archive)
        .arg("-C")
        .arg(&unpacked)
        .env_remove("TAR_OPTIONS");
    run(unpack)
        .await
        .context("Не удалось распаковать llama.cpp системной утилитой tar")?;
    let bin = server(&unpacked).context("В архиве не найден llama-server")?;
    let mut check = Command::new(&bin);
    check.arg("--version");
    run(check)
        .await
        .context("Проверка запуска llama-server не пройдена. Проверьте драйверы и зависимости.")?;
    tokio::fs::rename(&unpacked, &target).await?;
    server(&target).context("Не удалось опубликовать llama.cpp")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn corrupt_download_cannot_be_published() {
        let dir = tempfile::tempdir().unwrap();
        let response = axum::http::Response::new("bad archive").into();
        let err = download(response, &dir.path().join("archive"), "wrong")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("SHA-256"));
        assert!(installed(dir.path(), false).is_none());
    }

    #[tokio::test]
    #[ignore = "Downloads and verifies pinned release binaries in a temporary folder"]
    async fn official_archives_start_and_reuse_local_cache() {
        let dir = tempfile::tempdir().unwrap();
        let client = Client::builder()
            .user_agent("VetroAI-Host/test")
            .build()
            .unwrap();
        for gpu in [false, true] {
            let bin = ensure_installed(&client, dir.path(), gpu).await.unwrap();
            assert!(bin.is_file());
            assert_eq!(
                bin,
                ensure_installed(&client, dir.path(), gpu).await.unwrap()
            );
        }
    }
}
