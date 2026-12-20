//! stable-diffusion.cpp: one pinned binary for photos and video. Never run code from a model repository.
//!
//! Two callers: the local MCP gateway (`render`, complete single-file SD 1.x/SDXL checkpoints) and the chat
//! generator (`run`, split GGUF models such as Qwen-Image or MiniMax H3 with a separate text encoder and VAE).
use super::install::{self, Variant};
use crate::api::AppState;
use crate::db::ModelRecord;
use anyhow::{ensure, Context, Result};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    process::Command,
    sync::{mpsc, watch},
};

const RELEASE: &str = "master-1276-24a221f";
const PREFIX: &str = "sd-master-24a221f-bin-";
const CLI: &str = if cfg!(windows) { "sd-cli.exe" } else { "sd-cli" };

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accel {
    /// NVIDIA CUDA 12 build with its own runtime libraries (driver 551 or newer).
    Cuda,
    Vulkan,
    Cpu,
}

impl Accel {
    /// The best build this machine can run. `driver` is the NVIDIA driver version, when there is one.
    pub fn pick(has_gpu: bool, driver: Option<&str>) -> Accel {
        if Variant::cuda_for(driver).is_some() {
            Accel::Cuda
        } else if has_gpu || cfg!(target_os = "macos") {
            Accel::Vulkan
        } else {
            Accel::Cpu
        }
    }
}

struct Archive {
    name: String,
    sha256: &'static str,
    size: u64,
}

fn bin(suffix: &str, sha256: &'static str, size: u64) -> Archive {
    Archive { name: format!("{PREFIX}{suffix}.zip"), sha256, size }
}

/// (folder suffix, archives). Every archive of a build is unpacked into the same folder.
fn archives(accel: Accel) -> Option<(&'static str, Vec<Archive>)> {
    use std::env::consts::{ARCH, OS};
    Some(match (OS, ARCH, accel) {
        ("windows", "x86_64", Accel::Cuda) => ("win-cuda12-x64", vec![
            bin("win-cuda12-x64", "65e04a210ca48c92d03afdabae1572e0c64d42cfc1a901acd6a265af4c52a58d", 445_936_471),
            Archive { name: "cudart-sd-bin-win-cu12-x64.zip".into(), sha256: "fe20366827d357c00797eebb58244dddab7fd9a348d70090c3871004c320f38d", size: 563_452_046 },
        ]),
        ("windows", "x86_64", Accel::Vulkan) => ("win-vulkan-x64", vec![bin("win-vulkan-x64", "d2e34006b7cc66d430ee9ced5ce87fa9926ad1e560fc62f1ae230002035dc6e5", 32_799_274)]),
        ("windows", "x86_64", Accel::Cpu) => ("win-cpu-x64", vec![bin("win-cpu-x64", "cea27c6205f170093bf1bc3c3b95ce0281dc0245073382277428d8ab9c2a4748", 20_718_442)]),
        ("linux", "x86_64", Accel::Cuda | Accel::Vulkan) => ("Linux-Ubuntu-24.04-x86_64-vulkan", vec![bin("Linux-Ubuntu-24.04-x86_64-vulkan", "166de35ef52531db135bfcd80a1735e8afa92a836ad8d72c4de52063a9110d1a", 48_697_147)]),
        ("linux", "x86_64", Accel::Cpu) => ("Linux-Ubuntu-24.04-x86_64", vec![bin("Linux-Ubuntu-24.04-x86_64", "572d2f3a314f1e0db80a8723d5d0cc50be318e82a76ef7710f4c97741f032375", 35_488_156)]),
        ("macos", "aarch64", _) => ("Darwin-macOS-26.7.3-arm64", vec![bin("Darwin-macOS-26.7.3-arm64", "588c11ae7dcce1edfda5c19fc61a254a44e58a224b96a7b9cc2a025658a179ca", 48_773_643)]),
        _ => return None,
    })
}

/// Download size of the engine for this machine, for the card that says what is being fetched.
pub fn download_size(accel: Accel) -> Option<u64> {
    archives(accel).map(|(_, a)| a.iter().map(|x| x.size).sum())
}

fn find_bin(root: &Path) -> Option<PathBuf> {
    [root.join(CLI), root.join("bin").join(CLI)].into_iter().find(|p| p.is_file())
}

/// Windows hands out `\\?\` paths from `canonicalize`; C programs and their option parsers stumble on them.
pub fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => path.to_owned(),
    }
}

async fn unzip(archive: &Path, out: &Path) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        let status = Command::new("/usr/bin/unzip").arg("-q").arg(archive).arg("-d").arg(out)
            .env_remove("UNZIP").env_remove("UNZIPOPT").kill_on_drop(true).status().await?;
        ensure!(status.success(), "unzip failed");
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    install::unpack(archive, out).await
}

/// Installs (once) and returns the path of `sd-cli`. `progress` receives the size of every downloaded piece.
pub async fn ensure_cli(st: &AppState, accel: Accel, mut progress: impl FnMut(u64) + Send) -> Result<PathBuf> {
    let root = &st.paths.engines_dir;
    if let Some(path) = find_bin(&root.join("stable-diffusion.cpp")) {
        return Ok(path);
    }
    let (suffix, files) = archives(accel).context("Для этой платформы установите sd-cli в engines/stable-diffusion.cpp")?;
    let target = root.join(format!("sd-{RELEASE}-{suffix}"));
    if let Some(found) = find_bin(&target) {
        return Ok(found);
    }
    tokio::fs::create_dir_all(root).await?;
    let dir = tempfile::Builder::new().prefix(".sd-").tempdir_in(root)?;
    let out = dir.path().join("out");
    tokio::fs::create_dir(&out).await?;
    for Archive { name, sha256, size } in files {
        let archive = dir.path().join(&name);
        let url = format!("https://github.com/leejet/stable-diffusion.cpp/releases/download/{RELEASE}/{name}");
        let response = st.http.get(url).timeout(Duration::from_secs(3600)).send().await?.error_for_status()
            .context("Не удалось скачать stable-diffusion.cpp с GitHub")?;
        install::save(response, &archive, Some(sha256), size + 1024 * 1024, &mut progress).await?;
        unzip(&archive, &out).await?;
        let _ = tokio::fs::remove_file(&archive).await;
    }
    let found = find_bin(&out).context("В архиве нет sd-cli")?;
    let relative = found.strip_prefix(&out)?.to_owned();
    let _ = tokio::fs::remove_dir(&target).await;
    tokio::fs::rename(&out, &target).await?;
    Ok(target.join(relative))
}

// ---------- complete single-file checkpoints (MCP gateway) ----------

pub struct Options {
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub cfg: f32,
    pub seed: u32,
    pub cpu: bool,
}

pub async fn render(st: &Arc<AppState>, model: &ModelRecord, opts: &Options, prompt: &str, negative: &str) -> Result<Vec<u8>> {
    let hw = st.hardware.read().unwrap().clone();
    let driver = hw.gpus.iter().find(|g| g.vendor == "nvidia").and_then(|g| g.driver_version.clone());
    let accel = if opts.cpu { Accel::Cpu } else { Accel::pick(!hw.gpus.is_empty(), driver.as_deref()) };
    let cli = ensure_cli(st, accel, |_| {}).await?;
    let work = tempfile::tempdir_in(&st.paths.artifacts_dir)?;
    let out = work.path().join("image.png");
    let spec = Spec {
        video: false,
        model: plain(&Path::new(&model.local_path).canonicalize()?),
        split: false,
        parts: vec![],
        width: opts.width,
        height: opts.height,
        steps: opts.steps,
        cfg: opts.cfg,
        seed: u64::from(opts.seed),
        sampler: None,
        flow_shift: None,
        frames: 0,
        fps: 0,
        prompt: prompt.to_owned(),
        negative: negative.to_owned(),
        out: out.clone(),
        accel,
        offload: false,
        text_on_cpu: false,
    };
    let (_tx, mut cancel) = watch::channel(false);
    run(&cli, &spec, &mut cancel, |_| {}).await.context("sd-cli failed. Use a complete SD 1.x or SDXL single-file checkpoint. Check RAM/VRAM or try cpu=true.")?;
    ensure!(out.metadata()?.len() <= 32 * 1024 * 1024, "Output too large");
    Ok(tokio::fs::read(out).await?)
}

// ---------- the chat generator ----------

pub struct Spec {
    pub video: bool,
    /// The checkpoint (`-m`) or, when `split`, the diffusion model alone (`--diffusion-model`).
    pub model: PathBuf,
    pub split: bool,
    /// (flag, file): `--llm`, `--vae`, `--audio-vae`, ...
    pub parts: Vec<(String, PathBuf)>,
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub cfg: f32,
    pub seed: u64,
    pub sampler: Option<String>,
    pub flow_shift: Option<f32>,
    pub frames: u32,
    pub fps: u32,
    pub prompt: String,
    pub negative: String,
    pub out: PathBuf,
    pub accel: Accel,
    /// Keep weights in RAM and move layers to the card as they are needed.
    pub offload: bool,
    /// Run the text encoder on the processor.
    pub text_on_cpu: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// loading | encoding | sampling | decoding | saving
    Stage(&'static str),
    /// Denoising step `a` of `b`.
    Step(u32, u32),
    /// Weight tensor `a` of `b` read from disk.
    Load(u32, u32),
}

/// What one line of sd-cli output means for the progress card.
pub fn parse_line(line: &str) -> Option<Event> {
    let low = line.to_ascii_lowercase();
    // Progress bars: `|=====>      | 7/20 - 3.10s/it` while sampling, `|####   | 47/338 - 1.4GB/s` while loading.
    if let Some(bar) = line.rfind('|') {
        let count = line[bar + 1..].split_whitespace().next().unwrap_or_default();
        if let Some((a, b)) = count.split_once('/') {
            if let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) {
                if b > 0 && a <= b {
                    let fill = &line[..bar];
                    if fill.contains(['=', '>']) {
                        return Some(Event::Step(a, b));
                    }
                    if fill.contains('#') {
                        return Some(Event::Load(a, b));
                    }
                }
            }
        }
    }
    if low.contains("encode_prompt") && !low.contains("completed") {
        return Some(Event::Stage("encoding"));
    }
    if low.contains("sampling started") {
        return Some(Event::Stage("sampling"));
    }
    if low.contains("sample completed") {
        return Some(Event::Stage("decoding"));
    }
    if low.contains("save result") {
        return Some(Event::Stage("saving"));
    }
    None
}

type Reader = Box<dyn tokio::io::AsyncRead + Unpin + Send>;

pub async fn run(cli: &Path, spec: &Spec, cancel: &mut watch::Receiver<bool>, mut on: impl FnMut(Event) + Send) -> Result<()> {
    let work = spec.out.parent().context("Нет папки для результата")?;
    tokio::fs::create_dir_all(work).await?;
    let mut cmd = Command::new(plain(&cli.canonicalize()?));
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.current_dir(work).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    if spec.video {
        cmd.args(["--mode", "vid_gen", "--video-frames"]).arg(spec.frames.to_string()).arg("--fps").arg(spec.fps.to_string());
    }
    cmd.arg(if spec.split { "--diffusion-model" } else { "-m" }).arg(&spec.model);
    for (flag, file) in &spec.parts {
        cmd.arg(flag).arg(file);
    }
    cmd.arg("-o").arg(&spec.out)
        .arg("-W").arg(spec.width.to_string())
        .arg("-H").arg(spec.height.to_string())
        .arg("--steps").arg(spec.steps.to_string())
        .arg("--cfg-scale").arg(spec.cfg.to_string())
        .arg("-s").arg(spec.seed.to_string())
        .args(["--auto-fit", "on", "--diffusion-fa"]);
    if let Some(sampler) = &spec.sampler {
        cmd.arg("--sampling-method").arg(sampler);
    }
    if let Some(shift) = spec.flow_shift {
        cmd.arg("--flow-shift").arg(shift.to_string());
    }
    if spec.accel == Accel::Cpu {
        cmd.args(["--backend", "cpu"]);
    } else if spec.text_on_cpu {
        cmd.args(["--backend", "te=cpu"]);
    }
    if spec.offload && spec.accel != Accel::Cpu {
        cmd.arg("--offload-to-cpu");
    }
    if u64::from(spec.width) * u64::from(spec.height) > 768 * 768 {
        cmd.arg("--vae-tiling");
    }
    // Prompts travel as separate arguments. A fresh folder holds no LoRAs or embeddings to pull in.
    if !spec.negative.is_empty() {
        cmd.arg("-n").arg(&spec.negative);
    }
    cmd.arg("-p").arg(&spec.prompt);
    let mut child = cmd.spawn().context("Не удалось запустить sd-cli")?;

    // sd-cli redraws its progress bar with a carriage return, so lines end at \r as well as \n.
    let (tx, mut lines) = mpsc::unbounded_channel::<String>();
    let streams: [Option<Reader>; 2] = [child.stdout.take().map(|s| Box::new(s) as Reader), child.stderr.take().map(|s| Box::new(s) as Reader)];
    for mut stream in streams.into_iter().flatten() {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut line = Vec::new();
            let mut chunk = [0u8; 4096];
            while let Ok(n) = stream.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                for &b in &chunk[..n] {
                    if b == b'\n' || b == b'\r' {
                        if !line.is_empty() {
                            let _ = tx.send(String::from_utf8_lossy(&line).into_owned());
                            line.clear();
                        }
                    } else if line.len() < 4096 {
                        line.push(b);
                    }
                }
            }
            if !line.is_empty() {
                let _ = tx.send(String::from_utf8_lossy(&line).into_owned());
            }
        });
    }
    drop(tx);
    let mut tail: VecDeque<String> = VecDeque::new();
    on(Event::Stage("loading"));
    let status = loop {
        tokio::select! {
            line = lines.recv() => match line {
                Some(line) => {
                    if let Some(event) = parse_line(&line) { on(event) }
                    tracing::debug!(target: "sd-cli", "{line}");
                    tail.push_back(line);
                    if tail.len() > 14 { tail.pop_front(); }
                }
                None => break child.wait().await?,
            },
            // The guard `wait_for` returns must not live across the next await, hence the block.
            _ = async { let _ = cancel.wait_for(|c| *c).await; } => {
                let _ = child.kill().await;
                return Err(crate::scheduler::JobError::Cancelled.into());
            }
        }
    };
    ensure!(
        status.success() && spec.out.is_file(),
        "sd-cli завершился с ошибкой ({status}). {}",
        tail.iter().rev().take(6).rev().cloned().collect::<Vec<_>>().join(" | ")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_bar_lines_become_steps() {
        assert_eq!(parse_line("  |=========>                                       | 7/20 - 3.10s/it"), Some(Event::Step(7, 20)));
        assert_eq!(parse_line("|==================================================| 20/20 - 1.52s/it"), Some(Event::Step(20, 20)));
        assert_eq!(parse_line("  |#######                                           |  47/338 -   1.43GB/s\u{1b}[K"), Some(Event::Load(47, 338)));
        // Lines that merely mention encoding and decoding are not stages.
        assert_eq!(parse_line("[I] using VAE for encoding / decoding --- component_builders.cpp:187"), None);
        assert_eq!(parse_line("[I] loading tensors completed, taking 1.85s"), None);
        assert_eq!(parse_line("[I] sampling started: method=euler, steps=20 --- sampling.cpp:59"), Some(Event::Stage("sampling")));
        assert_eq!(parse_line("[I] sample completed in 75.34 s --- executor.cpp:22"), Some(Event::Stage("decoding")));
        assert_eq!(parse_line("[I] vae_decode completed in 865.63 ms"), None);
    }

    #[test]
    fn engine_build_follows_the_machine() {
        assert_eq!(Accel::pick(false, None), if cfg!(target_os = "macos") { Accel::Vulkan } else { Accel::Cpu });
        assert_eq!(Accel::pick(true, Some("400.1")), Accel::Vulkan);
        if cfg!(all(windows, target_arch = "x86_64")) {
            assert_eq!(Accel::pick(true, Some("621.47")), Accel::Cuda);
            assert_eq!(download_size(Accel::Cuda), Some(445_936_471 + 563_452_046));
        }
    }
}
