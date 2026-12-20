use super::dictation::{Lang, Progress};
use crate::{api::AppState, backends::install, hardware::HardwareSnapshot};
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use tokio::io::AsyncReadExt;

#[derive(Clone, Copy)]
struct FileSpec {
    name: &'static str,
    src: &'static str,
    size: u64,
    sha: &'static str,
}

const LARGE: FileSpec = FileSpec {
    name:"whisper/ggml-large-v3-turbo-q5_0.bin",
    src:"ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin",
    size:574041195,
    sha:"394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
};
const SMALL: FileSpec = FileSpec {
    name: "whisper/ggml-small-q5_1.bin",
    src:
        "ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q5_1.bin",
    size: 190085487,
    sha: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
};
const VAD: FileSpec = FileSpec {
    name:"vad/ggml-silero-v5.1.2.bin",
    src:"ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v5.1.2.bin",
    size:885098,
    sha:"29940d98d42b91fbd05ce489f3ecf7c72f0a42f027e4875919a28fb4c04ea2cf",
};
const EN: FileSpec = FileSpec {
    name:"postproc/lfm3-1.7b-q4_k_m.gguf",
    src:"LiquidAI/LFM3-1.7B-GGUF/resolve/cd0c74c575b5c416f3011b5b4c298077f26ca8c2/LFM3-1.7B-Q4_K_M.gguf",
    size:1099627808,
    sha:"3793e1e6e2266919d6e015287221b41100175a98eddaba92e111aed3b05c93c4",
};
const RU: FileSpec = FileSpec {
    name:"postproc/qwen3.5-2b-q4_k_m.gguf",
    src:"unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae/Qwen3.5-2B-Q4_K_M.gguf",
    size:1280835840,
    sha:"aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223",
};

fn whisper_archive(cuda: bool) -> Option<(&'static str, u64, &'static str)> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") if cuda => (
            "whisper-bin-win-cuda-12.4.0-x64.zip",
            735571214,
            "34f872ce724ca1ff0a4afca481853e5ee74250f8cb22153e499f953562846039",
        ),
        ("windows", "x86_64") => (
            "whisper-bin-x64.zip",
            9168428,
            "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b",
        ),
        ("windows", "aarch64") => (
            "whisper-bin-win-cpu-arm64.zip",
            4379517,
            "4e522946827dcbc517d3cd7ee8d6cfe760e8143076924ac8513622694aa3ccfd",
        ),
        ("linux", "x86_64") => (
            "whisper-bin-ubuntu-x64.tar.gz",
            10413708,
            "a6199027fe5b4239c84171d2bca4c0ff44ec86a515494d5a39b237b212d429bd",
        ),
        ("linux", "aarch64") => (
            "whisper-bin-ubuntu-arm64.tar.gz",
            4623550,
            "da2e86ac058e1db0281167355428665b82c0d92e4506d186a3894bec55ceefef",
        ),
        ("macos", "aarch64") => (
            "source.tar.gz",
            10065406,
            "6896da37782405144d9c26160d51bac9eca265dfe6b15c744b25342aa46fd56b",
        ),
        _ => return None,
    })
}

fn llama_bytes(weak: bool) -> u64 {
    match (std::env::consts::OS, std::env::consts::ARCH, weak) {
        ("windows", "x86_64", true) => 27602208,
        ("windows", "x86_64", false) => 30913214,
        ("windows", "aarch64", true) => 15429236,
        ("windows", "aarch64", false) => 19098945,
        ("linux", "x86_64", true) => 24681205,
        ("linux", "x86_64", false) => 29248369,
        ("linux", "aarch64", true) => 20070476,
        ("linux", "aarch64", false) => 24616188,
        ("macos", "aarch64", _) => 17756043,
        _ => 0,
    }
}
fn binary(dir: &Path) -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        "whisper-server.exe"
    } else {
        "whisper-server"
    };
    [
        "",
        "Release",
        "bin",
        "whisper-bin-ubuntu-x64",
        "whisper-bin-ubuntu-arm64",
    ]
    .iter()
    .map(|sub| dir.join(sub).join(exe))
    .find(|p| p.is_file())
}
fn weak_machine(hw: &HardwareSnapshot) -> bool {
    hw.ram_total_mb < 12000
        || (!cfg!(target_os = "macos") && !hw.gpus.iter().any(|g| g.vram_total_mb >= 4096))
}
// Keep only verification stamps in the running host. On restart all files are checked again.
#[derive(Default, Clone)]
pub(super) struct Verified(Arc<Mutex<HashMap<&'static str, SystemTime>>>);

pub struct Pack {
    verified: Verified,
    root: PathBuf,
    engines: PathBuf,
    pub lang: Lang,
    pub weak: bool,
    pub cuda: bool,
    pub low_memory: bool,
    files: [FileSpec; 3],
}
impl Pack {
    pub fn new(st: &AppState, lang: Lang) -> Self {
        let hw = st.hardware.read().unwrap();
        let weak = weak_machine(&hw);
        let gpu = hw.primary_gpu();
        let cuda = !weak
            && cfg!(all(windows, target_arch = "x86_64"))
            && gpu.is_some_and(|g| {
                g.accelerators.iter().any(|a| a == "cuda")
                    && g.driver_version
                        .as_deref()
                        .and_then(|s| s.split('.').next()?.parse::<u32>().ok())
                        .is_some_and(|n| n >= 552)
            });
        let low_memory = gpu.is_some_and(|g| g.vram_free_mb < 3500);
        Self {
            verified: st.voice.verified.clone(),
            lang,
            weak,
            cuda,
            low_memory,
            engines: st.paths.engines_dir.clone(),
            root: super::voice_dir(&st.paths.engines_dir),
            files: [
                if weak { SMALL } else { LARGE },
                VAD,
                if lang == Lang::Ru { RU } else { EN },
            ],
        }
    }
    fn variant(&self) -> install::Variant {
        if self.weak {
            install::Variant::Cpu
        } else {
            install::Variant::Gpu
        }
    }
    fn runtime_dir(&self) -> PathBuf {
        self.root.join(if self.cuda {
            "whisper-b5907-cuda"
        } else {
            "whisper-b5907"
        })
    }
    pub fn whisper(&self) -> Option<PathBuf> {
        binary(&self.runtime_dir()).or_else(|| super::find_binary("whisper-server"))
    }
    pub fn llama(&self) -> Option<PathBuf> {
        install::installed(&self.engines, self.variant())
    }
    pub fn asr(&self) -> PathBuf {
        self.root.join(self.files[0].name)
    }
    pub fn vad(&self) -> PathBuf {
        self.root.join(VAD.name)
    }
    pub fn editor(&self) -> PathBuf {
        self.root.join(self.files[2].name)
    }
    fn present(&self, f: &FileSpec) -> bool {
        self.root
            .join(f.name)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() == f.size)
    }
    pub fn installed(&self) -> bool {
        self.files.iter().all(|f| self.present(f))
            && self.whisper().is_some()
            && self.llama().is_some()
    }
    pub fn needed(&self) -> u64 {
        let mut n = self
            .files
            .iter()
            .filter(|f| !self.present(f))
            .map(|f| f.size)
            .sum::<u64>();
        if self.whisper().is_none() {
            n += whisper_archive(self.cuda).map_or(0, |(_, size, _)| size)
        }
        if self.llama().is_none() {
            n += llama_bytes(self.weak)
        }
        n
    }
    pub async fn install(&self, http: &reqwest::Client, progress: &Progress) -> Result<()> {
        tokio::fs::create_dir_all(&self.root).await?;
        if self.whisper().is_none() {
            let (name, size, hash) = whisper_archive(self.cuda)
                .context("Install whisper-server in PATH for this platform")?;
            let stage = tempfile::tempdir_in(&self.root)?;
            let archive = stage.path().join("runtime.part");
            let out = stage.path().join("runtime");
            let url = if name == "source.tar.gz" {
                "https://codeload.github.com/ggml-org/whisper.cpp/tar.gz/refs/tags/b5907".to_owned()
            } else {
                format!("https://github.com/ggml-org/whisper.cpp/releases/download/b5907/{name}")
            };
            let res = http
                .get(url)
                .timeout(Duration::from_secs(300))
                .send()
                .await?
                .error_for_status()?;
            install::save(res, &archive, Some(hash), size, |n| progress.add(n)).await?;
            tokio::fs::create_dir(&out).await?;
            install::unpack(&archive, &out).await?;
            #[cfg(target_os = "macos")]
            {
                use tokio::process::Command;
                let src = out.join("whisper.cpp-b5907");
                let build = stage.path().join("build");
                let ok = Command::new("cmake")
                    .arg("-S")
                    .arg(&src)
                    .arg("-B")
                    .arg(&build)
                    .args([
                        "-DCMAKE_BUILD_TYPE=Release",
                        "-DBUILD_SHARED_LIBS=OFF",
                        "-DWHISPER_BUILD_TESTS=OFF",
                        "-DWHISPER_BUILD_SERVER=ON",
                        "-DGGML_METAL_EMBED_LIBRARY=ON",
                    ])
                    .kill_on_drop(true)
                    .status()
                    .await?;
                ensure!(ok.success(), "Install CMake and the Command Line Tools");
                ensure!(
                    Command::new("cmake")
                        .arg("--build")
                        .arg(&build)
                        .args(["--target", "whisper-server", "-j", "4"])
                        .kill_on_drop(true)
                        .status()
                        .await?
                        .success(),
                    "whisper-server compilation failed"
                );
                tokio::fs::rename(build.join("bin/whisper-server"), out.join("whisper-server"))
                    .await?;
                tokio::fs::rename(src, stage.path().join("source")).await?;
            }
            ensure!(binary(&out).is_some(), "Missing whisper-server in archive");
            tokio::fs::rename(out, self.runtime_dir()).await?;
        }
        install::ensure_installed(http, &self.engines, self.variant(), |n| progress.add(n)).await?;
        for f in &self.files {
            if self.present(f) {
                continue;
            }
            let path = self.root.join(f.name);
            let folder = path.parent().unwrap();
            tokio::fs::create_dir_all(folder).await?;
            let dir = tempfile::tempdir_in(folder)?;
            let tmp = dir.path().join("weights.part");
            let res = http
                .get(format!("https://huggingface.co/{}", f.src))
                .timeout(Duration::from_secs(3600))
                .send()
                .await?
                .error_for_status()?;
            install::save(res, &tmp, Some(f.sha), f.size, |n| progress.add(n)).await?;
            tokio::fs::rename(&tmp, &path).await?;
            self.verified
                .0
                .lock()
                .unwrap()
                .insert(f.name, path.metadata()?.modified()?);
        }
        ensure!(self.installed(), "Language pack is incomplete");
        Ok(())
    }
    pub async fn verify(&self) -> Result<()> {
        let mut buf = vec![0u8; 1024 * 1024];
        for f in self.files {
            let path = self.root.join(f.name);
            let modified = path.metadata()?.modified()?;
            if self.verified.0.lock().unwrap().get(f.name) == Some(&modified) {
                continue;
            }
            let mut input = tokio::fs::File::open(&path).await?;
            let mut digest = Sha256::new();
            loop {
                let n = input.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                digest.update(&buf[..n]);
            }
            if hex::encode(digest.finalize()) != f.sha {
                drop(input);
                tokio::fs::rename(&path, path.with_extension("invalid")).await?;
                anyhow::bail!("SHA-256 mismatch. Download the language pack again.");
            }
            self.verified.0.lock().unwrap().insert(f.name, modified);
        }
        Ok(())
    }
}

pub(super) fn has_weights(root: &Path) -> bool {
    let has = |f: FileSpec| {
        root.join(f.name)
            .metadata()
            .is_ok_and(|m| m.len() == f.size)
    };
    has(VAD) && (has(LARGE) || has(SMALL)) && (has(EN) || has(RU))
}
