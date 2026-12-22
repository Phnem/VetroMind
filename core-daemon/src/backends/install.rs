//! Pinned official llama.cpp release archives. Never run an installer or
//! change the user's PATH. Only publish a verified, runnable directory.
use anyhow::{bail, ensure, Context, Result};
use reqwest::Client;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::{io::AsyncWriteExt, process::Command};

pub(crate) const VERSION: &str = "b13418";
const MAX_BYTES: u64 = 40 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// NVIDIA build with its own CUDA runtime, so the user installs nothing else.
    Cuda13,
    Cuda12,
    Gpu,
    Cpu,
}

impl Variant {
    /// The newest CUDA build this driver can run. CUDA 13 needs driver 580, CUDA 12.4 needs 551.
    pub fn cuda_for(driver: Option<&str>) -> Option<Variant> {
        let major: u32 = driver?.split('.').next()?.trim().parse().ok()?;
        if !cfg!(all(windows, target_arch = "x86_64")) {
            return None;
        }
        match major {
            580.. => Some(Variant::Cuda13),
            551.. => Some(Variant::Cuda12),
            _ => None,
        }
    }
}

struct Archive {
    name: String,
    sha256: &'static str,
    /// Exact size where the release page states it, otherwise the general limit.
    limit: u64,
}

/// (folder, archives). Every archive of a build is unpacked into the same folder.
fn build(variant: Variant) -> Option<(String, Vec<Archive>)> {
    let cuda = |v: &str, bin: (&'static str, u64), runtime: (&'static str, u64)| {
        let file = |prefix: String, (sha256, limit): (&'static str, u64)| Archive { name: format!("{prefix}-bin-win-cuda-{v}-x64.zip"), sha256, limit };
        (format!("llama-{VERSION}-bin-win-cuda-{}", v.replace('.', "-")), vec![file(format!("llama-{VERSION}"), bin), file("cudart-llama".into(), runtime)])
    };
    match variant {
        Variant::Cuda13 => Some(cuda(
            "13.5",
            ("e330e083e2f7087127257dc9e7a96d48accf331c27af24b76f718dd00381817c", 230_060_563),
            ("c2bf4cc202bfbaaa7a0b75f5082457c3811326947bb216059b72839d844e9cba", 426_314_199),
        )),
        Variant::Cuda12 => Some(cuda(
            "12.4",
            ("cf3b381c1ecfa6bbbc8b77b981eb7c2086aec6a9a7db4ed8962a9ec1e2be0e1b", 390_178_095),
            ("8c79a9b226de4b3cacfd1f83d24f962d0773be79f1e7b75c6af4ded7e32ae1d6", 391_443_627),
        )),
        Variant::Gpu | Variant::Cpu => {
            let p = package(variant == Variant::Gpu)?;
            let name = p.name();
            let folder = name.split('.').next().unwrap().to_string();
            Some((folder, vec![Archive { name, sha256: p.sha256, limit: MAX_BYTES }]))
        }
    }
}

/// Download size of a build in bytes, if the release states it.
pub fn download_size(variant: Variant) -> Option<u64> {
    let (_, archives) = build(variant)?;
    archives.iter().all(|a| a.limit != MAX_BYTES).then(|| archives.iter().map(|a| a.limit).sum())
}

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
}

pub fn installed(root: &Path, variant: Variant) -> Option<PathBuf> {
    let dir = root.join(build(variant)?.0);
    let old = server(&dir)?;
    Some(crate::runtime_updates::preferred(&dir, old))
}

pub(crate) fn update_targets_for(root: &Path, driver: Option<&str>) -> Vec<(PathBuf, Vec<String>)> {
    use std::collections::HashSet;
    use Variant::*;
    let cuda_major: Option<u32> = driver
        .and_then(|d| d.split('.').next()?.trim().parse().ok());
    let mut seen = HashSet::new();
    [Cpu, Gpu, Cuda12, Cuda13]
        .into_iter()
        .filter(|v| match v {
            Cuda13 => cfg!(all(windows, target_arch = "x86_64")) && cuda_major.is_some_and(|m| m >= 580),
            Cuda12 => cfg!(all(windows, target_arch = "x86_64")) && cuda_major.is_some_and(|m| m >= 551),
            Cpu | Gpu => true,
        })
        .filter_map(|v| {
            let (folder, archives) = build(v)?;
            let dir = root.join(folder);
            if !seen.insert(dir.clone()) {
                return None;
            }
            server(&dir)?;
            Some((dir, archives.into_iter().map(|a| a.name).collect()))
        })
        .collect()
}

pub(crate) fn has_managed_update(root: &Path) -> Option<String> {
    use Variant::*;
    [Cuda13, Cuda12, Gpu, Cpu].into_iter().find_map(|v| {
        let dir = root.join(build(v)?.0);
        server(&dir)?;
        crate::runtime_updates::active_version(&dir)
    })
}

async fn download(response: reqwest::Response, archive: &Path, digest: &str, limit: u64, progress: impl FnMut(u64)) -> Result<()> {
    save(response, archive, Some(digest), limit, progress).await
}

pub(crate) async fn save(mut response: reqwest::Response, archive: &Path, digest: Option<&str>, limit: u64, mut progress: impl FnMut(u64)) -> Result<()> {
    let mut hasher = Sha256::new();
    let mut size = 0;
    let mut file = tokio::fs::File::create_new(archive).await?;
    while let Some(chunk) = response.chunk().await? {
        size += chunk.len() as u64;
        ensure!(size <= limit, "Неожиданный размер архива движка");
        progress(chunk.len() as u64);
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    ensure!(
        digest.is_none_or(|d| hex::encode(hasher.finalize()) == d),
        "Не совпала SHA-256 архива движка. Установка отменена."
    );
    Ok(())
}

async fn run(mut command: Command) -> Result<()> {
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let status = tokio::time::timeout(
        Duration::from_secs(240),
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

pub(crate) async fn unpack(archive: &Path, into: &Path) -> Result<()> {
    #[cfg(windows)]
    let tar = PathBuf::from(std::env::var_os("SystemRoot").context("SystemRoot не задан")?)
        .join("System32/tar.exe");
    #[cfg(not(windows))]
    let tar = "/usr/bin/tar";
    let mut command = Command::new(tar);
    command.arg("-xf").arg(archive).arg("-C").arg(into).env_remove("TAR_OPTIONS");
    run(command).await.context("Не удалось распаковать движок системной утилитой tar")
}

/// `progress` receives the size of every downloaded piece.
pub async fn ensure_installed(client: &Client, root: &Path, variant: Variant, mut progress: impl FnMut(u64) + Send) -> Result<PathBuf> {
    if let Some(bin) = installed(root, variant) {
        return Ok(bin);
    }
    let (folder, archives) = build(variant)
        .context("Для этой платформы установите llama-server вручную и добавьте в PATH")?;
    let target = root.join(folder);
    if target.exists() {
        bail!(
            "Неполная установка llama.cpp в {}. Проверьте папку движка.",
            target.display()
        );
    }
    let staging = tempfile::Builder::new()
        .prefix(".llama-")
        .tempdir_in(root)?;
    let unpacked = staging.path().join("unpacked");
    tokio::fs::create_dir(&unpacked).await?;
    for Archive { name, sha256, limit } in archives {
    let archive = staging.path().join(&name);
    let url = format!("https://github.com/ggml-org/llama.cpp/releases/download/{VERSION}/{name}");
    tracing::info!(%name, "Installing llama.cpp for local inference");
    let response = client
        .get(url)
        .timeout(Duration::from_secs(3600))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .context(
            "Не удалось скачать llama.cpp с GitHub. Проверьте подключение и повторите запуск.",
        )?;
    download(response, &archive, sha256, limit, &mut progress).await?;
    unpack(&archive, &unpacked).await?;
    }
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
        let err = download(response, &dir.path().join("archive"), "wrong", MAX_BYTES, |_| {})
            .await
            .unwrap_err();
        assert!(err.to_string().contains("SHA-256"));
        assert!(installed(dir.path(), Variant::Cpu).is_none());
    }

    #[test]
    fn cuda_build_follows_the_driver() {
        if cfg!(all(windows, target_arch = "x86_64")) {
            assert_eq!(Variant::cuda_for(Some("621.47")), Some(Variant::Cuda13));
            assert_eq!(Variant::cuda_for(Some("560.94")), Some(Variant::Cuda12));
            assert_eq!(download_size(Variant::Cuda13), Some(656_374_762));
        }
        assert_eq!(Variant::cuda_for(Some("471.11")), None);
        assert_eq!(Variant::cuda_for(None), None);
    }

    #[tokio::test]
    #[ignore = "Downloads and verifies pinned release binaries in a temporary folder"]
    async fn official_archives_start_and_reuse_local_cache() {
        let dir = tempfile::tempdir().unwrap();
        let client = Client::builder()
            .user_agent("VetroAI-Host/test")
            .build()
            .unwrap();
        for gpu in [Variant::Cpu, Variant::Gpu] {
            let bin = ensure_installed(&client, dir.path(), gpu, |_| {}).await.unwrap();
            assert!(bin.is_file());
            assert_eq!(
                bin,
                ensure_installed(&client, dir.path(), gpu, |_| {}).await.unwrap()
            );
        }
    }
}
