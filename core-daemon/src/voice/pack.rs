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

pub(crate) fn whisper_archive(cuda: bool) -> Option<(&'static str, u64, &'static str)> {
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
pub(crate) fn binary(dir: &Path) -> Option<PathBuf> {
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
    files: [FileSpec; 5],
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
                if lang == Lang::Ru { RU_VOICE } else { EN_VOICE },
                if lang == Lang::Ru { RU_META } else { EN_META },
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
        binary(&self.runtime_dir()).map(|bin| crate::runtime_updates::preferred(&self.runtime_dir(), bin)).or_else(|| super::find_binary("whisper-server"))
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
            && (piper_archive().is_none() || piper(&self.root).is_some())
    }
    pub fn needed(&self) -> u64 {
        let mut n = self
            .files
            .iter()
            .filter(|f| !self.present(f))
            .map(|f| f.size)
            .sum::<u64>();
        if piper(&self.root).is_none() {
            n += piper_archive().map_or(0, |(_, size, _)| size)
        }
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
            let archive = self.root.join("downloads").join(name);
            let out = stage.path().join("runtime");
            let url = if name == "source.tar.gz" {
                "https://codeload.github.com/ggml-org/whisper.cpp/tar.gz/refs/tags/b5907".to_owned()
            } else {
                format!("https://github.com/ggml-org/whisper.cpp/releases/download/b5907/{name}")
            };
            fetch(http, &url, &archive, size, hash, |n| progress.add(n)).await?;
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
            let _ = tokio::fs::remove_file(&archive).await;
        }
        install::ensure_installed(http, &self.engines, self.variant(), |n| progress.add(n)).await?;
        ensure_piper(&self.root, http, progress).await?;
        for f in &self.files {
            if self.present(f) {
                continue;
            }
            let path = self.root.join(f.name);
            let url = format!("https://huggingface.co/{}", f.src);
            fetch(http, &url, &path, f.size, f.sha, |n| progress.add(n)).await?;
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

const RU_VOICE: FileSpec = FileSpec { name:"tts/ru_RU-dmitri-medium.onnx", src:"rhasspy/piper-voices/resolve/d5de91c972ba5a13cea0e77a63fda1623faac2c1/ru/ru_RU/dmitri/medium/ru_RU-dmitri-medium.onnx", size:63201294, sha:"f073356ebc4bd0f80c5af58df2953a5988bd5bdab1eb38635ce960b071fbefcb" };
const RU_META: FileSpec = FileSpec { name:"tts/ru_RU-dmitri-medium.onnx.json", src:"rhasspy/piper-voices/resolve/d5de91c972ba5a13cea0e77a63fda1623faac2c1/ru/ru_RU/dmitri/medium/ru_RU-dmitri-medium.onnx.json", size:4824, sha:"667ef3117bc642c2892dff7690d8bdc8ca4228aeaa783b2dc1416df632855e0d" };
const EN_VOICE: FileSpec = FileSpec { name:"tts/en_US-ljspeech-medium.onnx", src:"rhasspy/piper-voices/resolve/496a42ec36e99a5b544de784a102fbbb35b9967d/en/en_US/ljspeech/medium/en_US-ljspeech-medium.onnx", size:63531379, sha:"6f52a751e2349abe7a76735eb09dc1875298c77ea2342ffd2fef79ff81b87f22" };
const EN_META: FileSpec = FileSpec { name:"tts/en_US-ljspeech-medium.onnx.json", src:"rhasspy/piper-voices/resolve/496a42ec36e99a5b544de784a102fbbb35b9967d/en/en_US/ljspeech/medium/en_US-ljspeech-medium.onnx.json", size:4972, sha:"141d612cc0a95ed7efc1ca936b845c2364967f2e9217c5dbfcf69fc4d6c65860" };
pub(super) fn voice_model(root: &Path, lang: Lang) -> PathBuf {
    root.join(if lang == Lang::Ru {
        RU_VOICE.name
    } else {
        EN_VOICE.name
    })
}
fn piper_archive() -> Option<(&'static str, u64, &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some((
            "piper_windows_amd64.zip",
            22477236,
            "f3c58906402b24f3a96d92145f58acba6d86c9b5db896d207f78dc80811efcea",
        )),
        ("macos", "aarch64") => Some((
            "piper_macos_aarch64.tar.gz",
            19146957,
            "6b1eb03b3735946cb35216e063e7eebcc33a6bbf5dd96ec0217959bf1cdcb0cc",
        )),
        ("macos", "x86_64") => Some((
            "piper_macos_x64.tar.gz",
            19146927,
            "ced85c0a3df13945b1e623b878a48fdc2854d5c485b4b67f62857cf551deaf8b",
        )),
        ("linux", "x86_64") => Some((
            "piper_linux_x86_64.tar.gz",
            26460462,
            "a50cb45f355b7af1f6d758c1b360717877ba0a398cc8cbe6d2a7a3a26e225992",
        )),
        ("linux", "aarch64") => Some((
            "piper_linux_aarch64.tar.gz",
            26004717,
            "fea0fd2d87c54dbc7078d0f878289f404bd4d6eea6e7444a77835d1537ab88eb",
        )),
        _ => None,
    }
}
pub(super) fn piper(root: &Path) -> Option<PathBuf> {
    let bin = root
        .join("piper-2023.11.14-2/piper")
        .join(if cfg!(windows) { "piper.exe" } else { "piper" });
    bin.is_file()
        .then_some(bin)
        .or_else(|| super::find_binary("piper"))
}
async fn ensure_piper(root: &Path, http: &reqwest::Client, progress: &Progress) -> Result<()> {
    if piper(root).is_some() {
        return Ok(());
    }
    let Some((name, size, hash)) = piper_archive() else {
        return Ok(());
    };
    let stage = tempfile::tempdir_in(root)?;
    let archive = root.join("downloads").join(name);
    let out = stage.path().join("out");
    tokio::fs::create_dir(&out).await?;
    let url = format!("https://github.com/rhasspy/piper/releases/download/2023.11.14-2/{name}");
    fetch(http, &url, &archive, size, hash, |n| progress.add(n)).await?;
    install::unpack(&archive, &out).await?;
    ensure!(
        out.join("piper")
            .join(if cfg!(windows) { "piper.exe" } else { "piper" })
            .is_file(),
        "Missing Piper executable"
    );
    tokio::fs::rename(out, root.join("piper-2023.11.14-2")).await?;
    let _ = tokio::fs::remove_file(&archive).await;
    Ok(())
}

/// A silent connection (Wi-Fi switched off, host asleep) never errors by itself.
const STALL: Duration = Duration::from_secs(45);

fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

async fn fetch(
    http: &reqwest::Client,
    url: &str,
    dest: &Path,
    size: u64,
    sha: &str,
    progress: impl FnMut(u64),
) -> Result<()> {
    fetch_with(http, url, dest, size, sha, STALL, progress).await
}

/// Saves `url` as `dest` with an exact size and SHA-256. The unfinished transfer stays next to the
/// destination as `<dest>.part`: a lost network, a cancel or a host restart continues with the
/// first missing byte instead of downloading gigabytes again. `progress` receives the bytes of
/// the kept part once, then every new piece.
async fn fetch_with(
    http: &reqwest::Client,
    url: &str,
    dest: &Path,
    size: u64,
    sha: &str,
    stall: Duration,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    let part = part_path(dest);
    if let Some(dir) = part.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let mut kept = match tokio::fs::metadata(&part).await {
        Ok(m) if m.is_file() && m.len() <= size => m.len(),
        Ok(_) => {
            tokio::fs::remove_file(&part).await?;
            0
        }
        Err(_) => 0,
    };
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        if kept > 0 {
            let mut old = tokio::fs::File::open(&part).await?;
            loop {
                let n = old.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
        }
        let mut request = http.get(url).timeout(Duration::from_secs(3600 * 6));
        if kept > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={kept}-"));
        }
        let mut response = if kept < size { Some(request.send().await?) } else { None };
        if let Some(r) = &response {
            let status = r.status();
            let restart = kept > 0
                && matches!(
                    status,
                    reqwest::StatusCode::OK | reqwest::StatusCode::RANGE_NOT_SATISFIABLE
                );
            if restart {
                // The server does not resume (or the kept part is not a prefix): start over.
                let _ = tokio::fs::remove_file(&part).await;
                kept = 0;
                hasher = Sha256::new();
                if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
                    continue;
                }
            } else {
                ensure!(
                    status.is_success(),
                    "Download failed: HTTP {}",
                    status.as_u16()
                );
            }
        }
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&part)
            .await?;
        if kept > 0 {
            progress(kept);
        }
        let mut total = kept;
        let streamed: Result<()> = async {
            while let Some(r) = response.as_mut() {
                let chunk = tokio::time::timeout(stall, r.chunk()).await.map_err(|_| {
                    anyhow::anyhow!("Download stalled: no data for {} s", stall.as_secs())
                })??;
                let Some(chunk) = chunk else { break };
                total += chunk.len() as u64;
                ensure!(total <= size, "The server sent more data than expected");
                hasher.update(&chunk);
                file.write_all(&chunk).await?;
                progress(chunk.len() as u64);
            }
            Ok(())
        }
        .await;
        // Whatever arrived before an error stays on disk, so the next start continues from it.
        let flushed = file.flush().await;
        drop(file);
        if total > size {
            let _ = tokio::fs::remove_file(&part).await;
        }
        streamed?;
        flushed?;
        ensure!(total == size, "Download ended early: {total} of {size} bytes");
        if hex::encode(hasher.finalize()) != sha {
            tokio::fs::remove_file(&part).await?;
            anyhow::bail!("SHA-256 mismatch. Download the file again.");
        }
        tokio::fs::rename(&part, dest).await?;
        return Ok(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        extract::State,
        http::{header, HeaderMap, Response, StatusCode},
        Router,
    };
    use futures_util::StreamExt;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Instant,
    };

    #[derive(Clone)]
    struct Fake {
        body: Arc<Vec<u8>>,
        honour_range: bool,
        cut_first: Option<usize>,
        hang_after: Option<usize>,
        extra: usize,
        pace: Duration,
        seen: Arc<Mutex<Vec<Option<String>>>>,
        hits: Arc<AtomicUsize>,
    }

    impl Fake {
        fn new(len: usize) -> Self {
            Self {
                body: Arc::new((0..len).map(|i| (i * 31 + i / 7) as u8).collect()),
                honour_range: true,
                cut_first: None,
                hang_after: None,
                extra: 0,
                pace: Duration::ZERO,
                seen: Default::default(),
                hits: Default::default(),
            }
        }
        fn sha(&self) -> String {
            hex::encode(Sha256::digest(self.body.as_slice()))
        }
        async fn serve(&self) -> String {
            async fn handle(State(f): State<Fake>, headers: HeaderMap) -> Response<Body> {
                let hit = f.hits.fetch_add(1, Ordering::SeqCst);
                let range = headers
                    .get(header::RANGE)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                f.seen.lock().unwrap().push(range.clone());
                let start = f
                    .honour_range
                    .then(|| {
                        range
                            .as_deref()?
                            .strip_prefix("bytes=")?
                            .strip_suffix('-')?
                            .parse::<usize>()
                            .ok()
                    })
                    .flatten()
                    .unwrap_or(0);
                let mut tail = f.body[start..].to_vec();
                tail.extend(std::iter::repeat(7u8).take(f.extra));
                let declared = tail.len();
                let cut = f.cut_first.filter(|_| hit == 0);
                let sent = cut.or(f.hang_after).map_or(declared, |n| n.min(declared));
                let mut items: Vec<Result<bytes::Bytes, std::io::Error>> = tail[..sent]
                    .chunks(8 * 1024)
                    .map(|c| Ok(bytes::Bytes::copy_from_slice(c)))
                    .collect();
                if cut.is_some() {
                    items.push(Err(std::io::Error::other("connection reset")));
                }
                let pace = f.pace;
                let mut stream = futures_util::stream::iter(items)
                    .then(move |item| async move {
                        tokio::time::sleep(pace).await;
                        item
                    })
                    .boxed();
                if f.hang_after.is_some() && cut.is_none() {
                    stream = stream.chain(futures_util::stream::pending()).boxed();
                }
                Response::builder()
                    .status(if start > 0 { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK })
                    .header(header::CONTENT_LENGTH, declared)
                    .body(Body::from_stream(stream))
                    .unwrap()
            }
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/file", listener.local_addr().unwrap());
            let app = Router::new().fallback(handle).with_state(self.clone());
            tokio::spawn(async move { axum::serve(listener, app).await });
            url
        }
    }

    fn client() -> reqwest::Client {
        reqwest::Client::builder().no_proxy().build().unwrap()
    }

    async fn run(fake: &Fake, url: &str, dest: &Path, stall: Duration) -> (Result<()>, u64) {
        let done = Arc::new(AtomicUsize::new(0));
        let counter = done.clone();
        let result = fetch_with(
            &client(),
            url,
            dest,
            fake.body.len() as u64,
            &fake.sha(),
            stall,
            move |n| {
                counter.fetch_add(n as usize, Ordering::SeqCst);
            },
        )
        .await;
        (result, done.load(Ordering::SeqCst) as u64)
    }

    #[tokio::test]
    async fn an_interrupted_download_continues_from_the_kept_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("tts/voice.onnx");
        let mut fake = Fake::new(300_000);
        fake.cut_first = Some(100_000);
        let url = fake.serve().await;

        let (first, _) = run(&fake, &url, &dest, Duration::from_secs(5)).await;
        assert!(first.is_err(), "a cut connection must fail the attempt");
        assert!(!dest.exists());
        let kept = std::fs::metadata(part_path(&dest)).unwrap().len();
        assert!(kept > 0 && kept <= 100_000, "kept {kept}");

        let (second, counted) = run(&fake, &url, &dest, Duration::from_secs(5)).await;
        second.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), *fake.body);
        assert!(!part_path(&dest).exists());
        assert_eq!(counted, 300_000, "the kept part is counted once, never twice");
        assert_eq!(
            fake.seen.lock().unwrap().last().unwrap().as_deref(),
            Some(format!("bytes={kept}-").as_str())
        );
    }

    #[tokio::test]
    async fn a_server_that_ignores_ranges_gets_a_clean_restart() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("file.bin");
        let mut fake = Fake::new(50_000);
        fake.honour_range = false;
        std::fs::write(part_path(&dest), &fake.body[..1000]).unwrap();
        let url = fake.serve().await;
        let (result, counted) = run(&fake, &url, &dest, Duration::from_secs(5)).await;
        result.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), *fake.body);
        assert_eq!(counted, 50_000);
    }

    #[tokio::test]
    async fn switching_language_switches_the_editor_and_the_voice_but_not_the_listener() {
        let (_tmp, st) = crate::remote::tests::test_state();
        let (ru, en) = (Pack::new(&st, Lang::Ru), Pack::new(&st, Lang::En));
        assert_eq!(ru.asr(), en.asr());
        assert_eq!(ru.vad(), en.vad());
        assert_ne!(ru.editor(), en.editor());
        let (ru_voice, en_voice) = (voice_model(&ru.root, Lang::Ru), voice_model(&ru.root, Lang::En));
        assert_ne!(ru_voice, en_voice);
        assert!(ru_voice.to_string_lossy().contains("ru_RU") && en_voice.to_string_lossy().contains("en_US"));
        // Each language lists its own voice and config for download; nothing is installed yet.
        assert!(!ru.installed() && !en.installed());
        assert!(ru.needed() > 1_000_000_000 && en.needed() > 1_000_000_000);
    }

    #[tokio::test]
    async fn a_finished_part_is_verified_without_another_request() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("file.bin");
        let fake = Fake::new(20_000);
        std::fs::write(part_path(&dest), &*fake.body).unwrap();
        let url = fake.serve().await;
        let (result, counted) = run(&fake, &url, &dest, Duration::from_secs(5)).await;
        result.unwrap();
        assert_eq!(fake.hits.load(Ordering::SeqCst), 0);
        assert_eq!(counted, 20_000);
        assert_eq!(std::fs::read(&dest).unwrap(), *fake.body);
    }

    #[tokio::test]
    async fn damaged_or_oversized_data_is_never_kept() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("file.bin");
        let fake = Fake::new(10_000);
        let url = fake.serve().await;
        let wrong = fetch_with(&client(), &url, &dest, 10_000, &"0".repeat(64), STALL, |_| {}).await;
        assert!(wrong.unwrap_err().to_string().contains("SHA-256"));
        assert!(!dest.exists() && !part_path(&dest).exists());

        let mut big = Fake::new(10_000);
        big.extra = 500;
        let url = big.serve().await;
        let (result, _) = run(&big, &url, &dest, Duration::from_secs(5)).await;
        assert!(result.unwrap_err().to_string().contains("more data"));
        assert!(!dest.exists() && !part_path(&dest).exists());
    }

    #[tokio::test]
    async fn a_silent_network_fails_fast_and_keeps_the_part() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("file.bin");
        let mut fake = Fake::new(100_000);
        fake.hang_after = Some(30_000);
        let url = fake.serve().await;
        let started = Instant::now();
        let (result, _) = run(&fake, &url, &dest, Duration::from_millis(400)).await;
        assert!(result.unwrap_err().to_string().contains("stalled"));
        assert!(started.elapsed() < Duration::from_secs(5));
        let kept = std::fs::metadata(part_path(&dest)).unwrap().len();
        assert!(kept > 0 && kept <= 30_000, "kept {kept}");
    }

    #[tokio::test]
    async fn cancelling_keeps_the_part_for_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("file.bin");
        let mut fake = Fake::new(200_000);
        fake.pace = Duration::from_millis(25);
        let url = fake.serve().await;
        // Cancelling a download drops its future, exactly like `Runtime::start` does.
        let first_bytes = async {
            let deadline = Instant::now() + Duration::from_secs(20);
            while std::fs::metadata(part_path(&dest)).map_or(0, |m| m.len()) == 0 {
                assert!(Instant::now() < deadline, "no data arrived");
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::select! {
            r = run(&fake, &url, &dest, Duration::from_secs(5)) => {
                panic!("the slow transfer ended before the cancel: {:?}", r.0.is_ok())
            }
            _ = first_bytes => {}
        }
        let kept = std::fs::metadata(part_path(&dest)).unwrap().len();
        assert!(kept > 0 && kept < 200_000, "kept {kept}");

        fake.pace = Duration::ZERO;
        let url = fake.serve().await;
        let (result, counted) = run(&fake, &url, &dest, Duration::from_secs(5)).await;
        result.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), *fake.body);
        assert_eq!(counted, 200_000);
    }
}
