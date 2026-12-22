//! Only update Vetro-managed binary installations. Each release lives alongside
//! the pinned original. No PATH edits, replacing running binaries or shell scripts.
use crate::{
    api::AppState,
    backends::install,
    hardware::HardwareSnapshot,
    voice::{pack, voice_dir},
};
use anyhow::{anyhow, ensure, Result};
use serde_json::Value;
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};

const UPDATES: &str = ".vetro-updates";
const MAX: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct Upstream {
    pub api_base: String,
    pub download_base: String,
}

impl Default for Upstream {
    fn default() -> Self {
        Self {
            api_base: "https://api.github.com".to_owned(),
            download_base: "https://github.com".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UpdateOutcome {
    Activated,
    RejectedProbe,
}

fn number(tag: &str) -> Option<u32> {
    let value = tag.strip_prefix('b')?.parse().ok()?;
    (format!("b{value}") == tag).then_some(value)
}

fn releases(base: &Path) -> Vec<(u32, PathBuf)> {
    let mut items: Vec<_> = fs::read_dir(base.join(UPDATES))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            if !e.file_type().ok()?.is_dir() {
                return None;
            }
            Some((number(e.file_name().to_str()?)?, e.path()))
        })
        .collect();
    items.sort_by_key(|x| std::cmp::Reverse(x.0));
    items
}

fn locate(dir: &Path, build: u32, exe: &OsStr) -> Option<PathBuf> {
    [
        dir.to_owned(),
        dir.join(format!("llama-b{build}")),
        dir.join("Release"),
        dir.join("bin"),
        dir.join("whisper-bin-ubuntu-x64"),
        dir.join("whisper-bin-ubuntu-arm64"),
    ]
    .into_iter()
    .map(|d| d.join(exe))
    .find(|p| p.is_file())
}

fn locate_original(base: &Path, exe: &OsStr) -> Option<PathBuf> {
    [
        base.to_owned(),
        base.join(format!("llama-{}", install::VERSION)),
        base.join("Release"),
        base.join("bin"),
        base.join("whisper-bin-ubuntu-x64"),
        base.join("whisper-bin-ubuntu-arm64"),
    ]
    .into_iter()
    .map(|d| d.join(exe))
    .find(|p| p.is_file())
}

pub fn preferred(base: &Path, original: PathBuf) -> PathBuf {
    releases(base)
        .into_iter()
        .find_map(|(v, dir)| {
            if !dir.join("ready").is_file() || dir.join("failed").exists() {
                return None;
            }
            locate(&dir, v, original.file_name()?)
        })
        .unwrap_or(original)
}

/// Active managed update tag (e.g. `"b13565"`) when a side-by-side update overrides the pinned build.
pub fn active_version(base: &Path) -> Option<String> {
    releases(base).into_iter().find_map(|(v, dir)| {
        (dir.join("ready").is_file() && !dir.join("failed").exists()).then(|| format!("b{v}"))
    })
}

fn managed_release_dir(bin: &Path) -> Option<PathBuf> {
    bin.ancestors().skip(1).take(2).find_map(|dir| {
        let updates = dir.parent()?;
        if updates.file_name() == Some(OsStr::new(UPDATES)) && dir.join("ready").is_file() {
            Some(dir.to_path_buf())
        } else {
            None
        }
    })
}

/// Marks a Vetro-managed update release as failed so future launches roll back.
/// Returns `true` only when `bin` belonged to a managed update (never touches manual paths or pinned installs).
pub fn reject(bin: &Path) -> bool {
    let Some(dir) = managed_release_dir(bin) else {
        return false;
    };
    if let Err(e) = fs::write(dir.join("failed"), b"startup") {
        tracing::warn!("Runtime rollback failed: {e}");
        return false;
    }
    true
}

/// Resolves the next working server binary (previous update or pinned original) after rejecting `bin`.
pub fn fallback_for(bin: &Path) -> Option<PathBuf> {
    let release_dir = managed_release_dir(bin)?;
    let base = release_dir.parent()?.parent()?;
    let exe = bin.file_name()?;
    let original = locate_original(base, exe)?;
    let next = preferred(base, original);
    (next != bin).then_some(next)
}

/// Reclaims orphaned temp folders, shrinks failed release payloads down to their marker file,
/// and keeps at most two valid updates alongside the pinned original.
fn cleanup_updates(base: &Path) {
    let updates = base.join(UPDATES);
    if let Ok(entries) = fs::read_dir(&updates) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let valid_tag = name.to_str().and_then(number).is_some();
            if !valid_tag {
                let path = entry.path();
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    let _ = fs::remove_dir_all(path);
                } else {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }

    let mut valid = 0usize;
    let mut latest_valid: Option<u32> = None;
    for (v, dir) in releases(base) {
        let failed = dir.join("failed").exists();
        let ready = dir.join("ready").is_file();
        if failed {
            if latest_valid.is_some_and(|ok| v < ok) {
                let _ = fs::remove_dir_all(&dir);
            } else {
                // Keep only the tiny `failed` tombstone so we don't re-download a broken build
                // while reclaiming hundreds of MB of unusable binaries.
                if let Ok(children) = fs::read_dir(&dir) {
                    for child in children.flatten() {
                        if child.file_name() == OsStr::new("failed") {
                            continue;
                        }
                        let path = child.path();
                        if child.file_type().is_ok_and(|t| t.is_dir()) {
                            let _ = fs::remove_dir_all(path);
                        } else {
                            let _ = fs::remove_file(path);
                        }
                    }
                }
            }
            continue;
        }
        if ready {
            valid += 1;
            latest_valid.get_or_insert(v);
            if valid > 2 {
                let _ = fs::remove_dir_all(dir);
            }
        } else {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

fn mark_probe_failed(updates: &Path, version: u32, reason: &str) {
    let dir = updates.join(format!("b{version}"));
    if fs::create_dir_all(&dir).is_ok() {
        let _ = fs::write(dir.join("failed"), reason.as_bytes());
    }
}

fn nvidia_cuda_driver(hw: &HardwareSnapshot) -> Option<String> {
    hw.gpus
        .iter()
        .find(|g| g.vendor == "nvidia" && g.accelerators.iter().any(|a| a == "cuda"))
        .and_then(|g| g.driver_version.clone())
}

fn whisper_cuda_supported(hw: &HardwareSnapshot) -> bool {
    cfg!(all(windows, target_arch = "x86_64"))
        && hw.primary_gpu().is_some_and(|g| {
            g.accelerators.iter().any(|a| a == "cuda")
                && g.driver_version
                    .as_deref()
                    .and_then(|s| s.split('.').next()?.trim().parse::<u32>().ok())
                    .is_some_and(|n| n >= 552)
        })
}

pub(crate) fn active_whisper_update(engines_dir: &Path) -> Option<String> {
    let root = voice_dir(engines_dir);
    ["whisper-b5907-cuda", "whisper-b5907"]
        .into_iter()
        .find_map(|name| {
            let dir = root.join(name);
            pack::binary(&dir)?;
            active_version(&dir)
        })
}

struct Asset {
    name: String,
    digest: String,
    size: u64,
}

fn candidate(list: &Value, floor: u32, names: &[String]) -> Option<(u32, Vec<Asset>)> {
    list.as_array()?
        .iter()
        .filter_map(|r| {
            // Both upstreams publish their numbered binary channel as prereleases.
            // Only b<digits> is accepted, never arbitrary RC tags.
            if r["draft"] != false {
                return None;
            }
            let tag = r["tag_name"].as_str()?;
            let v = number(tag)?;
            if v <= floor {
                return None;
            }
            let mut size = 0u64;
            let files = names
                .iter()
                .map(|template| {
                    let name = template.replace(install::VERSION, tag);
                    let asset = r["assets"].as_array()?.iter().find(|a| a["name"] == name)?;
                    let hash = asset["digest"].as_str()?.strip_prefix("sha256:")?;
                    let len = asset["size"].as_u64()?;
                    size = size.checked_add(len)?;
                    if hash.len() != 64
                        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                        || len == 0
                        || size > MAX
                    {
                        return None;
                    }
                    Some(Asset {
                        name,
                        digest: hash.to_ascii_lowercase(),
                        size: len,
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            Some((v, files))
        })
        .max_by_key(|p| p.0)
}

async fn idle(st: &AppState) -> bool {
    st.db.load_settings().is_ok_and(|s| s.auto_update_engines)
        && st.engine_install.lock().unwrap().status != "downloading"
        && st.voice.idle()
        && st.backends.scheduler.snapshot().jobs.is_empty()
        && st.backends.list_running().await.is_empty()
}

async fn update_with(
    st: &AppState,
    upstream: &Upstream,
    base: &Path,
    repo: &str,
    version: u32,
    assets: Vec<Asset>,
) -> Result<UpdateOutcome> {
    let updates = base.join(UPDATES);
    fs::create_dir_all(&updates)?;
    cleanup_updates(base);
    let stage = tempfile::tempdir_in(&updates)?;
    let files = stage.path().join("new");
    fs::create_dir(&files)?;
    for asset in assets {
        ensure!(idle(st).await, "host busy");
        let url = format!(
            "{}/ggml-org/{repo}/releases/download/b{version}/{}",
            upstream.download_base.trim_end_matches('/'),
            asset.name
        );
        let response = st
            .http
            .get(url)
            .timeout(Duration::from_secs(1800))
            .send()
            .await?
            .error_for_status()?;
        let tmp = stage.path().join(&asset.name);
        install::save(response, &tmp, Some(&asset.digest), asset.size, |_| {}).await?;
        ensure!(tmp.metadata()?.len() == asset.size, "incomplete archive");
        install::unpack(&tmp, &files).await?;
    }
    let llama = repo == "llama.cpp";
    let exe = format!(
        "{}-server{}",
        if llama { "llama" } else { "whisper" },
        std::env::consts::EXE_SUFFIX
    );
    let Some(path) = locate(&files, version, exe.as_ref()) else {
        mark_probe_failed(&updates, version, "missing_binary");
        tracing::warn!(repo, version, "Runtime archive missing expected binary; excluded");
        return Ok(UpdateOutcome::RejectedProbe);
    };
    let mut cmd = Command::new(&path);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.arg(if llama { "--version" } else { "--help" })
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let probe_ok = match timeout(Duration::from_secs(30), cmd.status()).await {
        Ok(Ok(status)) => status.success(),
        _ => false,
    };
    if !probe_ok {
        mark_probe_failed(&updates, version, "probe");
        tracing::warn!(repo, version, "Runtime probe failed; release excluded from future runs");
        return Ok(UpdateOutcome::RejectedProbe);
    }

    // Serialize publication against model starts/stops so a version switch only happens while idle.
    let _lifecycle = st
        .backends
        .lifecycle
        .try_lock()
        .map_err(|_| anyhow!("host busy"))?;
    ensure!(idle(st).await, "host busy");
    let dest = updates.join(format!("b{version}"));
    if dest.exists() {
        ensure!(!dest.join("ready").is_file(), "release already published");
        fs::remove_dir_all(&dest)?;
    }
    fs::write(files.join("ready"), b"1")?;
    fs::rename(&files, &dest)?;
    cleanup_updates(base);
    tracing::info!(repo, version, "Activated local runtime update");
    Ok(UpdateOutcome::Activated)
}

async fn check_with(st: &AppState, upstream: &Upstream) -> Result<()> {
    let hw = st.hardware.read().unwrap().clone();
    let driver = nvidia_cuda_driver(&hw);
    let allow_whisper_cuda = whisper_cuda_supported(&hw);

    let mut whisper = vec![];
    for cuda in [false, true] {
        if cuda && !allow_whisper_cuda {
            continue;
        }
        let dir = voice_dir(&st.paths.engines_dir).join(if cuda {
            "whisper-b5907-cuda"
        } else {
            "whisper-b5907"
        });
        if pack::binary(&dir).is_none() {
            continue;
        }
        if let Some((name, _, _)) = pack::whisper_archive(cuda).filter(|a| a.0 != "source.tar.gz") {
            whisper.push((dir, vec![name.to_owned()]));
        }
    }

    let mut last_err: Option<anyhow::Error> = None;
    for (repo, pin, targets) in [
        (
            "llama.cpp",
            install::VERSION,
            install::update_targets_for(&st.paths.engines_dir, driver.as_deref()),
        ),
        ("whisper.cpp", "b5907", whisper),
    ] {
        if targets.is_empty() || !idle(st).await {
            continue;
        }
        let url = format!(
            "{}/repos/ggml-org/{repo}/releases?per_page=15",
            upstream.api_base.trim_end_matches('/')
        );
        let data = match st
            .http
            .get(url)
            .timeout(Duration::from_secs(25))
            .send()
            .await
            .and_then(|r| r.error_for_status())
        {
            Ok(resp) => match resp.json::<Value>().await {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!(repo, "Runtime release feed decode failed: {e}");
                    last_err = Some(e.into());
                    continue;
                }
            },
            Err(e) => {
                tracing::warn!(repo, "Runtime release feed unavailable: {e}");
                last_err = Some(e.into());
                continue;
            }
        };
        for (base, names) in targets {
            cleanup_updates(&base);
            let floor = releases(&base)
                .first()
                .map(|r| r.0)
                .unwrap_or_else(|| number(pin).unwrap());
            if let Some((v, assets)) = candidate(&data, floor, &names) {
                match update_with(st, upstream, &base, repo, v, assets).await {
                    Ok(UpdateOutcome::Activated | UpdateOutcome::RejectedProbe) => {}
                    Err(e) => {
                        tracing::warn!(repo, version = v, "Runtime update deferred: {e}");
                        last_err = Some(e);
                    }
                }
            }
        }
    }
    if let Some(err) = last_err {
        return Err(err);
    }
    Ok(())
}

async fn check(st: &AppState) -> Result<()> {
    check_with(st, &Upstream::default()).await
}

pub async fn monitor(st: Arc<AppState>) {
    sleep(Duration::from_secs(180)).await;
    loop {
        let wait = if idle(&st).await {
            match check(&st).await {
                Ok(()) => 86400,
                Err(e) => {
                    tracing::debug!("Runtime check deferred: {e}");
                    3600
                }
            }
        } else {
            600
        };
        sleep(Duration::from_secs(wait)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::{CpuInfo, DiskInfo, GpuInfo};
    use axum::{
        extract::State as AxumState,
        http::StatusCode,
        response::IntoResponse,
        routing::get,
        Json, Router,
    };
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn requires_exact_numbered_verified_assets() {
        let names = vec![format!("llama-{}-x64.zip", install::VERSION)];
        let mut data = serde_json::json!([{"tag_name":"b99999","prerelease":false,"draft":false,"assets":[{"name":"llama-b99999-x64.zip","size":300,"digest":format!("sha256:{}","f".repeat(64))}]}]);
        assert!(candidate(&data, 3, &names).is_some());
        assert!(candidate(&data, 99999, &names).is_none());
        assert!(candidate(&data, 3, &["wrong.zip".into()]).is_none());
        data[0]["prerelease"] = Value::Bool(true);
        assert!(candidate(&data, 3, &names).is_some());
        data[0]["draft"] = Value::Bool(true);
        assert!(candidate(&data, 3, &names).is_none());
        data[0]["draft"] = Value::Bool(false);
        // Non-bN tags must be rejected
        data[0]["tag_name"] = Value::String("v1.0.0-rc1".into());
        assert!(candidate(&data, 3, &names).is_none());
        data[0]["tag_name"] = Value::String("b099999".into());
        assert!(candidate(&data, 3, &names).is_none());
        data[0]["tag_name"] = Value::String("b99999".into());
        // Missing / malformed / oversized digest or size rejected
        data[0]["assets"][0]["digest"] = Value::Null;
        assert!(candidate(&data, 3, &names).is_none());
        data[0]["assets"][0]["digest"] = Value::String("sha256:nothex".into());
        assert!(candidate(&data, 3, &names).is_none());
        data[0]["assets"][0]["digest"] = Value::String(format!("sha256:{}", "a".repeat(64)));
        data[0]["assets"][0]["size"] = Value::Number(0.into());
        assert!(candidate(&data, 3, &names).is_none());
        data[0]["assets"][0]["size"] = Value::Number((MAX + 1).into());
        assert!(candidate(&data, 3, &names).is_none());
    }

    #[test]
    fn failed_release_restores_previous_server_and_never_touches_manual_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("managed");
        fs::create_dir_all(&base).unwrap();
        let exe_name = format!("llama-server{}", std::env::consts::EXE_SUFFIX);
        let original = base.join(&exe_name);
        fs::write(&original, b"pinned").unwrap();
        for v in [2, 3] {
            let dir = base.join(UPDATES).join(format!("b{v}"));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("ready"), "1").unwrap();
            fs::write(dir.join(&exe_name), format!("v{v}")).unwrap();
        }
        assert_eq!(active_version(&base).as_deref(), Some("b3"));
        let current = preferred(&base, original.clone());
        assert!(current.ends_with(format!("b3{}{exe_name}", std::path::MAIN_SEPARATOR)));
        assert!(reject(&current));
        assert_eq!(
            fallback_for(&current),
            Some(base.join(UPDATES).join("b2").join(&exe_name))
        );
        let last = preferred(&base, original.clone());
        assert!(last.ends_with(format!("b2{}{exe_name}", std::path::MAIN_SEPARATOR)));
        assert!(reject(&last));
        assert_eq!(fallback_for(&last), Some(original.clone()));
        assert_eq!(preferred(&base, original.clone()), original);
        assert_eq!(active_version(&base), None);

        // Pinned original and external manual binaries are never rejected.
        assert!(!reject(&original));
        let manual = tmp.path().join("user-custom-bin").join(&exe_name);
        fs::create_dir_all(manual.parent().unwrap()).unwrap();
        fs::write(&manual, b"manual").unwrap();
        assert!(!reject(&manual));
        assert!(fallback_for(&manual).is_none());
        assert_eq!(fs::read(&manual).unwrap(), b"manual");
    }

    #[test]
    fn cleanup_reclaims_orphan_temps_and_failed_payloads_while_keeping_tombstones() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let updates = base.join(UPDATES);
        fs::create_dir_all(updates.join(".tmp-crashed")).unwrap();
        fs::write(updates.join(".tmp-crashed").join("partial.zip"), vec![1u8; 4096]).unwrap();

        // Newest release failed: keep marker, drop bulky payload.
        let failed_new = updates.join("b200");
        fs::create_dir_all(&failed_new).unwrap();
        fs::write(failed_new.join("failed"), b"startup").unwrap();
        fs::write(failed_new.join("ready"), b"1").unwrap();
        fs::write(failed_new.join("big.dll"), vec![9u8; 8192]).unwrap();

        // Three valid older releases: keep 2 newest (b199, b198), prune b197.
        for v in [199, 198, 197] {
            let dir = updates.join(format!("b{v}"));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("ready"), b"1").unwrap();
            fs::write(dir.join("llama-server"), b"bin").unwrap();
        }
        // Older failed tombstone below latest valid (b199) can be removed completely.
        let failed_old = updates.join("b195");
        fs::create_dir_all(&failed_old).unwrap();
        fs::write(failed_old.join("failed"), b"probe").unwrap();

        cleanup_updates(base);

        assert!(!updates.join(".tmp-crashed").exists(), "orphan temp dir must be removed");
        assert!(failed_new.join("failed").is_file(), "newest failed marker must stay");
        assert!(!failed_new.join("big.dll").exists(), "failed payload must be reclaimed");
        assert!(!failed_new.join("ready").exists(), "ready marker removed from failed dir");
        assert!(updates.join("b199").is_dir());
        assert!(updates.join("b198").is_dir());
        assert!(!updates.join("b197").exists(), "third valid release must be pruned");
        assert!(!failed_old.exists(), "superseded failed tombstone must be pruned");
    }

    #[test]
    fn accelerator_checks_skip_cuda_without_gpu_or_with_old_driver() {
        let base_hw = |gpus: Vec<GpuInfo>| HardwareSnapshot {
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            cpu: CpuInfo {
                brand: "Test CPU".into(),
                physical_cores: 4,
                logical_cores: 8,
                usage_percent: 0.0,
            },
            ram_total_mb: 16384,
            ram_used_mb: 4096,
            ram_available_mb: 12288,
            gpus,
            storage: DiskInfo {
                mount_point: "/".into(),
                total_bytes: 100_000_000_000,
                available_bytes: 50_000_000_000,
            },
            available_accelerators: vec!["cpu".into()],
            sampled_at_ms: 0,
        };

        // No GPU at all
        let no_gpu = base_hw(vec![]);
        assert!(nvidia_cuda_driver(&no_gpu).is_none());
        assert!(!whisper_cuda_supported(&no_gpu));

        // Incompatible older NVIDIA driver (520 < 551/552)
        let old_drv = base_hw(vec![GpuInfo {
            index: 0,
            name: "RTX 3060".into(),
            vendor: "nvidia".into(),
            vram_total_mb: 12288,
            vram_used_mb: 1000,
            vram_free_mb: 11288,
            temperature_c: None,
            utilization_percent: None,
            driver_version: Some("520.10".into()),
            accelerators: vec!["cuda".into(), "vulkan".into()],
        }]);
        assert!(!whisper_cuda_supported(&old_drv));

        // Verify install::update_targets_for skips CUDA folders without compatible driver
        let tmp = tempfile::tempdir().unwrap();
        let exe = format!("llama-server{}", std::env::consts::EXE_SUFFIX);
        let cuda13_dir = tmp.path().join(format!("llama-{}-bin-win-cuda-13-5", install::VERSION));
        fs::create_dir_all(&cuda13_dir).unwrap();
        fs::write(cuda13_dir.join(&exe), b"cuda13").unwrap();
        let targets_no_gpu = install::update_targets_for(tmp.path(), None);
        assert!(targets_no_gpu.is_empty(), "CUDA must not be targeted without a compatible driver");
        let targets_old_drv = install::update_targets_for(tmp.path(), Some("520.10"));
        assert!(targets_old_drv.is_empty(), "CUDA 13.5 must not be targeted on driver 520");
    }

    /// Creates a real tar/zip archive containing an executable probe binary.
    /// On Windows we copy `cmd.exe` (which exits 0 for `--version`/`--help`? No: we use the current test
    /// harness or a tiny native executable? Wait: on Windows `where.exe` / `hostname.exe` exits 0 for `/?`,
    /// whereas `cmd.exe /c` needs `/c`. Even better: use `rust`'s own `std::env::current_exe()` or a tiny
    /// helper — let's check what exits 0 on `--version` and `--help`!)
    fn probe_binary_bytes(succeeds: bool) -> Vec<u8> {
        // On Windows, `tar.exe` accepts `--version` and `--help` (exit 0), while `find.exe` rejects `--version` and `--help` (exit non-zero)!
        // On Unix, `/bin/true` always exits 0 and `/bin/false` always exits 1 regardless of arguments.
        #[cfg(windows)]
        {
            let sys32 = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
            let src = if succeeds {
                sys32.join("tar.exe")
            } else {
                sys32.join("find.exe")
            };
            fs::read(src).unwrap()
        }
        #[cfg(not(windows))]
        {
            let src = if succeeds {
                ["/bin/true", "/usr/bin/true"]
            } else {
                ["/bin/false", "/usr/bin/false"]
            }
            .into_iter()
            .find(|p| Path::new(p).is_file())
            .unwrap();
            fs::read(src).unwrap()
        }
    }

    async fn make_archive(archive_name: &str, entry_name: &str, content: &[u8]) -> Vec<u8> {
        let work = tempfile::tempdir().unwrap();
        let src_dir = work.path().join("src");
        fs::create_dir(&src_dir).unwrap();
        let entry_path = src_dir.join(entry_name);
        fs::write(&entry_path, content).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&entry_path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let out = work.path().join(archive_name);
        #[cfg(windows)]
        let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/tar.exe");
        #[cfg(not(windows))]
        let tar = PathBuf::from("/usr/bin/tar");
        let mut cmd = Command::new(tar);
        if archive_name.ends_with(".zip") {
            cmd.args(["-a", "-cf"]);
        } else {
            cmd.args(["-czf"]);
        }
        let status = cmd
            .arg(&out)
            .arg("-C")
            .arg(&src_dir)
            .arg(entry_name)
            .status()
            .await
            .unwrap();
        assert!(status.success(), "tar failed creating test archive {archive_name}");
        fs::read(out).unwrap()
    }

    #[derive(Clone)]
    struct MockServer {
        releases: Arc<std::sync::Mutex<HashMap<String, Value>>>,
        blobs: Arc<std::sync::Mutex<HashMap<String, (StatusCode, Vec<u8>)>>>,
        download_hits: Arc<AtomicUsize>,
        api_fail: Arc<std::sync::atomic::AtomicBool>,
    }

    impl MockServer {
        fn new() -> Self {
            Self {
                releases: Default::default(),
                blobs: Default::default(),
                download_hits: Default::default(),
                api_fail: Default::default(),
            }
        }

        async fn start(&self) -> Upstream {
            async fn list(
                AxumState(m): AxumState<MockServer>,
                axum::extract::Path(repo): axum::extract::Path<String>,
            ) -> impl IntoResponse {
                if m.api_fail.load(Ordering::SeqCst) {
                    return (StatusCode::INTERNAL_SERVER_ERROR, Json(Value::Null)).into_response();
                }
                let body = m
                    .releases
                    .lock()
                    .unwrap()
                    .get(&repo)
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!([]));
                (StatusCode::OK, Json(body)).into_response()
            }
            async fn blob(
                AxumState(m): AxumState<MockServer>,
                axum::extract::Path((repo, tag, file)): axum::extract::Path<(String, String, String)>,
            ) -> impl IntoResponse {
                m.download_hits.fetch_add(1, Ordering::SeqCst);
                let key = format!("{repo}/{tag}/{file}");
                if let Some((code, bytes)) = m.blobs.lock().unwrap().get(&key).cloned() {
                    return (code, bytes).into_response();
                }
                (StatusCode::NOT_FOUND, Vec::<u8>::new()).into_response()
            }

            let app = Router::new()
                .route("/repos/ggml-org/{repo}/releases", get(list))
                .route("/ggml-org/{repo}/releases/download/{tag}/{file}", get(blob))
                .with_state(self.clone());
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            let base = format!("http://{addr}");
            Upstream {
                api_base: base.clone(),
                download_base: base,
            }
        }
    }

    fn seed_pinned_llama_cpu(root: &Path) -> (PathBuf, String) {
        let targets_before = install::update_targets_for(root, None);
        assert!(targets_before.is_empty());
        // Create the pinned CPU directory using the exact expected folder name.
        let suffix = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "x86_64") => "win-cpu-x64.zip",
            ("windows", "aarch64") => "win-cpu-arm64.zip",
            ("linux", "x86_64") => "ubuntu-x64.tar.gz",
            ("linux", "aarch64") => "ubuntu-arm64.tar.gz",
            ("macos", "aarch64") => "macos-arm64.tar.gz",
            other => panic!("unsupported test platform {other:?}"),
        };
        let archive_tpl = format!("llama-{}-bin-{suffix}", install::VERSION);
        let folder = archive_tpl.split('.').next().unwrap();
        let dir = root.join(folder);
        fs::create_dir_all(&dir).unwrap();
        let exe = format!("llama-server{}", std::env::consts::EXE_SUFFIX);
        let original = dir.join(exe);
        fs::write(&original, probe_binary_bytes(true)).unwrap();
        (original, archive_tpl)
    }

    #[tokio::test]
    async fn end_to_end_llama_and_whisper_updates_verify_probe_switch_and_rollback() {
        let (_tmp, mut state) = crate::remote::tests::test_state();
        Arc::get_mut(&mut state).unwrap().http = reqwest::Client::builder().no_proxy().build().unwrap();
        let root = state.paths.engines_dir.clone();
        fs::create_dir_all(&root).unwrap();

        let (llama_orig, llama_tpl) = seed_pinned_llama_cpu(&root);
        let llama_exe = format!("llama-server{}", std::env::consts::EXE_SUFFIX);
        let llama_name = llama_tpl.replace(install::VERSION, "b90001");
        let llama_zip = make_archive(&llama_name, &llama_exe, &probe_binary_bytes(true)).await;
        let llama_sha = hex::encode(Sha256::digest(&llama_zip));

        // Seed whisper-server pinned CPU install as well (on platforms with binary archives).
        let whisper_info = pack::whisper_archive(false).filter(|a| a.0 != "source.tar.gz");
        let whisper_dir = voice_dir(&root).join("whisper-b5907");
        let whisper_exe = format!("whisper-server{}", std::env::consts::EXE_SUFFIX);
        let whisper_orig = whisper_dir.join(&whisper_exe);

        let mock = MockServer::new();
        mock.releases.lock().unwrap().insert(
            "llama.cpp".into(),
            serde_json::json!([{
                "tag_name": "b90001",
                "draft": false,
                "prerelease": true,
                "assets": [{
                    "name": llama_name,
                    "size": llama_zip.len(),
                    "digest": format!("sha256:{llama_sha}")
                }]
            }]),
        );
        mock.blobs.lock().unwrap().insert(
            format!("llama.cpp/b90001/{llama_name}"),
            (StatusCode::OK, llama_zip),
        );

        if let Some((w_name, _, _)) = whisper_info {
            fs::create_dir_all(&whisper_dir).unwrap();
            fs::write(&whisper_orig, probe_binary_bytes(true)).unwrap();
            let w_zip = make_archive(w_name, &whisper_exe, &probe_binary_bytes(true)).await;
            let w_sha = hex::encode(Sha256::digest(&w_zip));
            mock.releases.lock().unwrap().insert(
                "whisper.cpp".into(),
                serde_json::json!([{
                    "tag_name": "b6001",
                    "draft": false,
                    "prerelease": false,
                    "assets": [{
                        "name": w_name,
                        "size": w_zip.len(),
                        "digest": format!("sha256:{w_sha}")
                    }]
                }]),
            );
            mock.blobs.lock().unwrap().insert(
                format!("whisper.cpp/b6001/{w_name}"),
                (StatusCode::OK, w_zip),
            );
        }

        let upstream = mock.start().await;
        check_with(&state, &upstream).await.unwrap();

        let llama_new = install::installed(&root, install::Variant::Cpu).unwrap();
        assert_ne!(llama_new, llama_orig);
        assert!(llama_new.to_string_lossy().contains("b90001"));
        assert!(reject(&llama_new));
        assert_eq!(fallback_for(&llama_new), Some(llama_orig.clone()));
        assert_eq!(install::installed(&root, install::Variant::Cpu).unwrap(), llama_orig);

        if whisper_info.is_some() {
            let w_new = preferred(&whisper_dir, whisper_orig.clone());
            assert_ne!(w_new, whisper_orig);
            assert!(w_new.to_string_lossy().contains("b6001"));
            assert!(reject(&w_new));
            assert_eq!(preferred(&whisper_dir, whisper_orig.clone()), whisper_orig);
        }
    }

    #[tokio::test]
    async fn busy_host_or_corrupt_download_or_network_error_never_switches_version() {
        let (_tmp, mut state) = crate::remote::tests::test_state();
        Arc::get_mut(&mut state).unwrap().http = reqwest::Client::builder().no_proxy().build().unwrap();
        let root = state.paths.engines_dir.clone();
        fs::create_dir_all(&root).unwrap();
        let (llama_orig, llama_tpl) = seed_pinned_llama_cpu(&root);
        let llama_exe = format!("llama-server{}", std::env::consts::EXE_SUFFIX);
        let llama_name = llama_tpl.replace(install::VERSION, "b90010");
        let good_zip = make_archive(&llama_name, &llama_exe, &probe_binary_bytes(true)).await;
        let good_sha = hex::encode(Sha256::digest(&good_zip));

        let mock = MockServer::new();
        mock.releases.lock().unwrap().insert(
            "llama.cpp".into(),
            serde_json::json!([{
                "tag_name": "b90010",
                "draft": false,
                "prerelease": false,
                "assets": [{
                    "name": llama_name,
                    "size": good_zip.len(),
                    "digest": format!("sha256:{good_sha}")
                }]
            }]),
        );
        // 1) Busy host (engine_install downloading): must skip without hitting download.
        mock.blobs.lock().unwrap().insert(
            format!("llama.cpp/b90010/{llama_name}"),
            (StatusCode::OK, good_zip.clone()),
        );
        let upstream = mock.start().await;
        state.engine_install.lock().unwrap().status = "downloading".into();
        check_with(&state, &upstream).await.unwrap();
        assert_eq!(mock.download_hits.load(Ordering::SeqCst), 0);
        assert_eq!(install::installed(&root, install::Variant::Cpu).unwrap(), llama_orig);
        state.engine_install.lock().unwrap().status = "idle".into();

        // 2) Busy host (lifecycle mutex held during model start/stop): update defers cleanly.
        let lock = state.backends.lifecycle.lock().await;
        assert!(check_with(&state, &upstream).await.is_err());
        assert_eq!(install::installed(&root, install::Variant::Cpu).unwrap(), llama_orig);
        drop(lock);

        // 3) Network failure (HTTP 500 on release feed): returns Err so monitor retries in 1h.
        mock.api_fail.store(true, Ordering::SeqCst);
        assert!(check_with(&state, &upstream).await.is_err());
        assert_eq!(install::installed(&root, install::Variant::Cpu).unwrap(), llama_orig);
        mock.api_fail.store(false, Ordering::SeqCst);

        // 4) Corrupt archive (bytes do not match advertised SHA-256): never published & NOT blacklisted.
        let mut corrupt = good_zip.clone();
        corrupt[0] ^= 0xFF;
        mock.blobs.lock().unwrap().insert(
            format!("llama.cpp/b90010/{llama_name}"),
            (StatusCode::OK, corrupt),
        );
        assert!(check_with(&state, &upstream).await.is_err());
        assert_eq!(install::installed(&root, install::Variant::Cpu).unwrap(), llama_orig);

        // 5) Once network serves valid bytes, same b90010 succeeds because corrupt download didn't blacklist it.
        mock.blobs.lock().unwrap().insert(
            format!("llama.cpp/b90010/{llama_name}"),
            (StatusCode::OK, good_zip),
        );
        check_with(&state, &upstream).await.unwrap();
        assert!(install::installed(&root, install::Variant::Cpu)
            .unwrap()
            .to_string_lossy()
            .contains("b90010"));
    }

    #[tokio::test]
    async fn failing_probe_blacklists_broken_release_without_redownloading() {
        let (_tmp, mut state) = crate::remote::tests::test_state();
        Arc::get_mut(&mut state).unwrap().http = reqwest::Client::builder().no_proxy().build().unwrap();
        let root = state.paths.engines_dir.clone();
        fs::create_dir_all(&root).unwrap();
        let (llama_orig, llama_tpl) = seed_pinned_llama_cpu(&root);
        let llama_exe = format!("llama-server{}", std::env::consts::EXE_SUFFIX);
        let llama_name = llama_tpl.replace(install::VERSION, "b90020");
        let bad_probe_zip = make_archive(&llama_name, &llama_exe, &probe_binary_bytes(false)).await;
        let bad_sha = hex::encode(Sha256::digest(&bad_probe_zip));

        let mock = MockServer::new();
        mock.releases.lock().unwrap().insert(
            "llama.cpp".into(),
            serde_json::json!([{
                "tag_name": "b90020",
                "draft": false,
                "prerelease": false,
                "assets": [{
                    "name": llama_name,
                    "size": bad_probe_zip.len(),
                    "digest": format!("sha256:{bad_sha}")
                }]
            }]),
        );
        mock.blobs.lock().unwrap().insert(
            format!("llama.cpp/b90020/{llama_name}"),
            (StatusCode::OK, bad_probe_zip),
        );
        let upstream = mock.start().await;

        check_with(&state, &upstream).await.unwrap();
        assert_eq!(mock.download_hits.load(Ordering::SeqCst), 1);
        assert_eq!(install::installed(&root, install::Variant::Cpu).unwrap(), llama_orig);

        // Second check must NOT download b90020 again because probe failure blacklisted it.
        check_with(&state, &upstream).await.unwrap();
        assert_eq!(mock.download_hits.load(Ordering::SeqCst), 1);
        assert_eq!(install::installed(&root, install::Variant::Cpu).unwrap(), llama_orig);
    }

    #[tokio::test]
    #[ignore = "downloads and executes a real upstream CPU release"]
    async fn official_cpu_upgrade() -> Result<()> {
        let (_tmp, mut state) = crate::remote::tests::test_state();
        Arc::get_mut(&mut state).unwrap().http = reqwest::Client::builder()
            .user_agent("VetroMind-Test")
            .build()?;
        let root = &state.paths.engines_dir;
        fs::create_dir_all(root)?;
        let old =
            install::ensure_installed(&state.http, root, install::Variant::Cpu, |_| {}).await?;
        check(&state).await?;
        let new = install::installed(root, install::Variant::Cpu).unwrap();
        println!("server {:?}", new.strip_prefix(root)?);
        ensure!(new != old, "no new compatible release activated");
        reject(&new);
        assert_eq!(
            install::installed(root, install::Variant::Cpu).unwrap(),
            old
        );
        Ok(())
    }
}
