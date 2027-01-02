//! Photo and video generation for the chat.
//!
//! The agent's `generate_media` tool and the REST endpoint share this one pipeline: pick a model and a recipe for its
//! family, size the picture to the card's memory, fetch the missing parts (engine, text encoder, VAE), free the video
//! memory the chat model holds, run the engine and report every stage as it happens. The progress is a plain
//! `GenState` that the chat shows on its placeholder card.
//!
//! Recipes live in `generation.json`; a copy of it in the data folder replaces the built-in one.
use crate::agent::tools::{valid_space, Workspace};
use crate::api::{AppState, HostEvent};
use crate::backends::diffusion::{self, Accel, Event, Spec};
use crate::db::ModelRecord;
use crate::engines;
use anyhow::{anyhow, bail, ensure, Context, Result};
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;

const BUILTIN: &str = include_str!("../generation.json");
/// Video memory below which the chat model is stopped while the picture is made.
pub(crate) const SHARED_VRAM_MB: u64 = 24_000;

// ---------- recipes ----------

#[derive(Debug, Clone, Deserialize)]
pub struct Catalog {
    pub image_megapixels: Vec<MegaPixels>,
    pub video: Vec<VideoTier>,
    pub families: HashMap<String, Family>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MegaPixels {
    pub vram_mb_min: u64,
    pub mp: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VideoTier {
    pub vram_mb_min: u64,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub steps: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Family {
    pub kind: String,
    pub steps: u32,
    pub cfg: f32,
    #[serde(default)]
    pub sampler: Option<String>,
    #[serde(default)]
    pub flow_shift: Option<f32>,
    pub multiple: u32,
    #[serde(default)]
    pub fps: Option<u32>,
    /// The text encoder runs on the processor (required by MiniMax H3).
    #[serde(default)]
    pub te_cpu: bool,
    #[serde(default)]
    pub companions: Vec<Companion>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Companion {
    /// llm | vae | audio_vae
    pub role: String,
    pub url: String,
    pub file: String,
    pub sha256: String,
    pub size: u64,
}

impl Companion {
    fn flag(&self) -> &'static str {
        match self.role.as_str() {
            "llm" => "--llm",
            "audio_vae" => "--audio-vae",
            "clip_l" => "--clip_l",
            "t5xxl" => "--t5xxl",
            _ => "--vae",
        }
    }
}

impl Catalog {
    pub fn builtin() -> Self {
        serde_json::from_str(BUILTIN).expect("generation.json is part of the build")
    }

    pub fn load(data_dir: &Path) -> Self {
        std::fs::read_to_string(data_dir.join("generation.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).map_err(|e| tracing::warn!("generation.json ignored: {e}")).ok())
            .unwrap_or_else(Self::builtin)
    }
}

// ---------- requests and progress ----------

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Request {
    #[serde(default)]
    pub chat_id: String,
    /// image | video
    pub kind: String,
    pub prompt: String,
    #[serde(default)]
    pub negative: String,
    /// A model id or part of its name. Empty means the first suitable model.
    #[serde(default)]
    pub model: Option<String>,
    /// `16:9`, `3:4`, `1024x768`. Empty means square for photos and 16:9 for video.
    #[serde(default)]
    pub aspect: Option<String>,
    #[serde(default)]
    pub seconds: Option<f32>,
    #[serde(default)]
    pub steps: Option<u32>,
    #[serde(default)]
    pub seed: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct GenState {
    pub id: String,
    pub chat_id: String,
    pub kind: String,
    pub prompt: String,
    pub model: String,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub fps: u32,
    pub seed: u64,
    /// prepare | download | loading | sampling | decoding | saving | done
    pub stage: String,
    /// Share of the current stage, 0..1. Absent while nobody knows how long it will take.
    pub progress: Option<f32>,
    pub step: u32,
    pub steps: u32,
    /// One line for the card: what is happening now.
    pub detail: String,
    /// run | done | error | cancelled
    pub status: String,
    /// Path inside the chat's folder, once the file exists.
    pub path: Option<String>,
    pub error: Option<String>,
    pub started_at_ms: i64,
    pub ms: u64,
}

pub struct Job {
    state: watch::Sender<GenState>,
    cancel: watch::Sender<bool>,
    /// Chat models stopped to make room. Whoever started the job brings them back.
    pub unloaded: Mutex<Vec<String>>,
}

impl Job {
    pub fn snapshot(&self) -> GenState {
        self.state.borrow().clone()
    }

    pub fn watch(&self) -> watch::Receiver<GenState> {
        self.state.subscribe()
    }

    pub fn cancel(&self) {
        let _ = self.cancel.send(true);
    }

    fn update(&self, f: impl FnOnce(&mut GenState)) {
        self.state.send_modify(f);
    }
}

fn hub() -> &'static Mutex<HashMap<String, Arc<Job>>> {
    static HUB: OnceLock<Mutex<HashMap<String, Arc<Job>>>> = OnceLock::new();
    HUB.get_or_init(Default::default)
}

pub fn job(id: &str) -> Option<Arc<Job>> {
    hub().lock().unwrap().get(id).cloned()
}

// ---------- the plan ----------

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub fps: u32,
    pub steps: u32,
    pub cfg: f32,
    pub sampler: Option<String>,
    pub flow_shift: Option<f32>,
    pub offload: bool,
    pub text_on_cpu: bool,
    /// What the plan changed about the request, in words for the model that asked.
    pub notes: Vec<String>,
}

/// `16:9`, `16/9`, `1024x768` or `portrait`, as a width over height.
pub fn parse_aspect(text: &str, default: f64) -> f64 {
    let t = text.trim().to_ascii_lowercase().replace(['х', '×', '*'], "x");
    let ratio = |a: &str, b: &str| match (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
        (Ok(a), Ok(b)) if a > 0.0 && b > 0.0 => Some(a / b),
        _ => None,
    };
    let parsed = t.split_once([':', '/', 'x']).and_then(|(a, b)| ratio(a, b)).or(match t.as_str() {
        "square" | "квадрат" => Some(1.0),
        "portrait" | "вертикаль" => Some(3.0 / 4.0),
        "landscape" | "горизонталь" => Some(4.0 / 3.0),
        _ => None,
    });
    parsed.filter(|r| (0.2..=5.0).contains(r)).unwrap_or(default)
}

/// A width and height close to `area` pixels with the given ratio, each a multiple of `multiple`.
fn fit(ratio: f64, area: f64, multiple: u32, min: u32, max: u32) -> (u32, u32) {
    let m = f64::from(multiple.max(1));
    let snap = |v: f64| ((v / m).round() * m).clamp(f64::from(min), f64::from(max)) as u32;
    let w = (area * ratio).sqrt();
    (snap(w), snap(w / ratio))
}

pub fn plan(cat: &Catalog, fam: &Family, req: &Request, vram_mb: u64) -> Result<Plan> {
    ensure!(fam.kind == req.kind, "Эта модель делает {}, а запрошено {}", if fam.kind == "video" { "видео" } else { "изображения" }, if req.kind == "video" { "видео" } else { "изображение" });
    let video = req.kind == "video";
    let ratio = parse_aspect(req.aspect.as_deref().unwrap_or_default(), if video { 16.0 / 9.0 } else { 1.0 });
    let mut notes = Vec::new();
    let (width, height, frames, fps, steps);
    if video {
        let tier = cat.video.iter().find(|t| vram_mb >= t.vram_mb_min).or(cat.video.last()).context("В generation.json нет размеров видео")?;
        (width, height) = fit(ratio, f64::from(tier.width) * f64::from(tier.height), fam.multiple, 128, 1920);
        fps = fam.fps.unwrap_or(24);
        // Video models want 4k + 1 frames.
        let wanted = req.seconds.map(|s| (s.clamp(0.2, 30.0) * fps as f32).round() as u32).unwrap_or(tier.frames);
        let capped = wanted.min(tier.frames).max(5);
        frames = ((capped - 1) / 4) * 4 + 1;
        if wanted > tier.frames {
            notes.push(format!("длина ограничена памятью видеокарты: {frames} кадров, около {:.1} с", frames as f32 / fps as f32));
        }
        steps = req.steps.map_or(tier.steps, |s| s.clamp(1, 30));
    } else {
        let mp = cat.image_megapixels.iter().find(|t| vram_mb >= t.vram_mb_min).or(cat.image_megapixels.last()).map_or(0.5, |t| t.mp);
        (width, height) = fit(ratio, mp * 1_000_000.0, fam.multiple, 256, 2048);
        (frames, fps) = (0, 0);
        steps = req.steps.map_or(fam.steps, |s| s.clamp(1, 60));
    }
    if vram_mb > 0 && vram_mb < 12_000 {
        notes.push(format!("размер подобран под {} ГБ видеопамяти: {width}×{height}", vram_mb / 1024));
    }
    Ok(Plan {
        width,
        height,
        frames,
        fps,
        steps,
        cfg: fam.cfg,
        sampler: fam.sampler.clone(),
        flow_shift: fam.flow_shift,
        offload: vram_mb < SHARED_VRAM_MB,
        text_on_cpu: fam.te_cpu,
        notes,
    })
}

// ---------- model choice ----------

pub(crate) fn vram_mb(st: &AppState) -> u64 {
    st.hardware.read().unwrap().gpus.iter().map(|g| g.vram_total_mb).max().unwrap_or(0)
}

/// The model to use and its family id.
pub fn choose(st: &AppState, cat: &Catalog, req: &Request) -> Result<(ModelRecord, String)> {
    let known = engines::Catalog::load(&st.paths.data_dir).0;
    let wanted = req.model.as_deref().map(str::trim).filter(|m| !m.is_empty() && *m != "auto").map(str::to_ascii_lowercase);
    let mut candidates = Vec::new();
    let mut skipped = Vec::new();
    for model in st.db.list_models()? {
        if !Path::new(&model.local_path).exists() {
            continue;
        }
        let profile = engines::profile_of(&model);
        if profile.task != req.kind {
            continue;
        }
        let name_hit = wanted.as_ref().is_some_and(|w| model.id.eq_ignore_ascii_case(w) || model.display_name.to_ascii_lowercase().contains(w.as_str()) || model.hf_repo_id.as_deref().is_some_and(|r| r.to_ascii_lowercase().contains(w.as_str())));
        if wanted.is_some() && !name_hit {
            continue;
        }
        match engines::recognise_family(&known, &profile).id {
            Some(family) if cat.families.contains_key(&family) => candidates.push((model, family)),
            Some(family) => skipped.push(format!("{} ({family})", model.display_name)),
            None => skipped.push(model.display_name.clone()),
        }
    }
    candidates.into_iter().next().ok_or_else(|| {
        let what = if req.kind == "video" { "видео" } else { "изображений" };
        if skipped.is_empty() {
            anyhow!("Нет скачанной модели для {what}. Добавьте её в разделе моделей: для фото подойдёт Qwen-Image, для видео MiniMax H3.")
        } else {
            anyhow!("Для моделей {} пока нет рецепта запуска. Поддерживаются семейства: {}.", skipped.join(", "), cat.families.keys().cloned().collect::<Vec<_>>().join(", "))
        }
    })
}

/// The kinds of work this machine has a model for, so the agent is offered the tool only when it can succeed.
pub fn available(st: &AppState) -> Vec<&'static str> {
    let cat = Catalog::load(&st.paths.data_dir);
    ["image", "video"]
        .into_iter()
        .filter(|kind| choose(st, &cat, &Request { kind: (*kind).into(), ..Default::default() }).is_ok())
        .collect()
}

// ---------- parts that come with the model ----------

fn companions_dir(st: &AppState, family: &str) -> PathBuf {
    st.paths.data_dir.join("generation").join(family)
}

async fn sha_of(path: PathBuf) -> Result<String> {
    tokio::task::spawn_blocking(move || -> Result<String> {
        use std::io::Read;
        let mut file = std::fs::File::open(&path)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(hex::encode(hasher.finalize()))
    })
    .await?
}

/// Fetches one file, continuing after a dropped connection, and publishes it only when its hash matches.
async fn fetch(st: &AppState, part: &Companion, dir: &Path, mut seen: impl FnMut(u64)) -> Result<PathBuf> {
    tokio::fs::create_dir_all(dir).await?;
    let dest = dir.join(&part.file);
    let marker = dir.join(format!("{}.ok", part.file));
    let temp = dir.join(format!("{}.part", part.file));
    if dest.is_file() && marker.is_file() && dest.metadata()?.len() == part.size {
        seen(part.size);
        return Ok(dest);
    }
    // A file placed here by hand is trusted once its hash is right.
    if dest.is_file() {
        if dest.metadata()?.len() == part.size && sha_of(dest.clone()).await? == part.sha256 {
            tokio::fs::write(&marker, &part.sha256).await?;
            seen(part.size);
            return Ok(dest);
        }
        bail!("Файл {} не совпадает с эталоном. Удалите его, и он будет скачан заново.", dest.display());
    }
    let mut have = temp.metadata().map(|m| m.len()).unwrap_or(0);
    if have > part.size {
        tokio::fs::remove_file(&temp).await?;
        have = 0;
    }
    let mut hasher = Sha256::new();
    if have > 0 {
        let mut file = tokio::fs::File::open(&temp).await?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = file.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
    }
    seen(have);
    let mut failures = 0;
    while have < part.size {
        let attempt: Result<()> = async {
            let mut request = st.http.get(&part.url).timeout(Duration::from_secs(6 * 3600));
            if have > 0 {
                request = request.header("Range", format!("bytes={have}-"));
            }
            let mut response = request.send().await?.error_for_status()?;
            if have > 0 && response.status() != StatusCode::PARTIAL_CONTENT {
                bail!("Сервер не поддержал докачку");
            }
            let mut file = tokio::fs::OpenOptions::new().create(true).append(true).open(&temp).await?;
            while let Some(chunk) = tokio::time::timeout(Duration::from_secs(60), response.chunk()).await?? {
                ensure!(have + chunk.len() as u64 <= part.size, "Файл больше ожидаемого");
                file.write_all(&chunk).await?;
                hasher.update(&chunk);
                have += chunk.len() as u64;
                seen(chunk.len() as u64);
            }
            file.flush().await?;
            Ok(())
        }
        .await;
        if let Err(e) = attempt {
            failures += 1;
            tracing::warn!("{}: загрузка прервана ({e:#}), попытка {failures}", part.file);
            if failures >= 10 {
                return Err(e.context(format!("Не удалось скачать {}", part.file)));
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    }
    ensure!(hex::encode(hasher.finalize()) == part.sha256, "Не совпала SHA-256 файла {}. Загрузка отменена.", part.file);
    tokio::fs::rename(&temp, &dest).await?;
    tokio::fs::write(&marker, &part.sha256).await?;
    Ok(dest)
}

fn gb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1e9).replace('.', ",")
}

// ---------- the job ----------

fn short_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..10].to_string()
}

/// Validates the request, plans it and starts the work in the background.
pub async fn start(st: &Arc<AppState>, req: Request) -> Result<Arc<Job>> {
    ensure!(valid_space(&req.chat_id), "Не указан чат");
    ensure!(matches!(req.kind.as_str(), "image" | "video"), "kind должен быть image или video");
    ensure!(!req.prompt.trim().is_empty(), "Пустое описание");
    let cat = Catalog::load(&st.paths.data_dir);
    let (model, family) = choose(st, &cat, &req)?;
    let fam = cat.families[&family].clone();
    let plan = plan(&cat, &fam, &req, vram_mb(st))?;
    let id = short_id();
    let seed = req.seed.unwrap_or_else(|| u64::from(rand::random::<u32>()));
    let state = GenState {
        id: id.clone(),
        chat_id: req.chat_id.clone(),
        kind: req.kind.clone(),
        prompt: req.prompt.trim().to_string(),
        model: model.display_name.clone(),
        width: plan.width,
        height: plan.height,
        frames: plan.frames,
        fps: plan.fps,
        seed,
        stage: "prepare".into(),
        progress: None,
        steps: plan.steps,
        detail: "Готовлюсь".into(),
        status: "run".into(),
        started_at_ms: chrono::Utc::now().timestamp_millis(),
        ..Default::default()
    };
    let job = Arc::new(Job { state: watch::channel(state).0, cancel: watch::channel(false).0, unloaded: Mutex::default() });
    {
        let mut jobs = hub().lock().unwrap();
        // The hub is a window onto recent work, not a store: files live in the chat's folder.
        if jobs.len() > 64 {
            jobs.retain(|_, j| j.snapshot().status == "run");
        }
        jobs.insert(id.clone(), job.clone());
    }
    let (st, task) = (st.clone(), job.clone());
    tokio::spawn(async move {
        let started = Instant::now();
        let outcome = pipeline(&st, &task, &req, &model, &family, &fam, &plan, &id, seed).await;
        let cancelled = outcome.as_ref().err().is_some_and(|e| e.downcast_ref::<crate::scheduler::JobError>().is_some_and(|j| matches!(j, crate::scheduler::JobError::Cancelled)));
        task.update(|s| {
            s.ms = started.elapsed().as_millis() as u64;
            match &outcome {
                Ok(path) => {
                    s.status = "done".into();
                    s.stage = "done".into();
                    s.progress = Some(1.0);
                    s.path = Some(path.clone());
                    s.detail = String::new();
                }
                Err(_) if cancelled => {
                    s.status = "cancelled".into();
                    s.detail = "Остановлено".into();
                }
                Err(e) => {
                    tracing::warn!("Генерация не удалась: {e:#}");
                    s.status = "error".into();
                    s.error = Some(format!("{e:#}"));
                }
            }
        });
    });
    Ok(job)
}

#[allow(clippy::too_many_arguments)]
async fn pipeline(st: &Arc<AppState>, job: &Arc<Job>, req: &Request, model: &ModelRecord, family: &str, fam: &Family, plan: &Plan, id: &str, seed: u64) -> Result<String> {
    let video = req.kind == "video";
    let hw = st.hardware.read().unwrap().clone();
    let driver = hw.gpus.iter().find(|g| g.vendor == "nvidia").and_then(|g| g.driver_version.clone());
    let accel = Accel::pick(!hw.gpus.is_empty(), driver.as_deref());

    // 1. The engine and the parts that come with the model.
    let engine_size = diffusion::download_size(accel).unwrap_or(0);
    let cli = {
        let mut done = 0u64;
        let mut last = Instant::now() - Duration::from_secs(1);
        diffusion::ensure_cli(st, accel, |n| {
            done += n;
            if last.elapsed() > Duration::from_millis(200) {
                last = Instant::now();
                job.update(|s| {
                    s.stage = "download".into();
                    s.progress = Some((done as f32 / engine_size.max(1) as f32).min(1.0));
                    s.detail = format!("Скачиваю движок stable-diffusion.cpp · {} из {} ГБ", gb(done), gb(engine_size));
                });
            }
        })
        .await
        .context("Не удалось подготовить движок")?
    };
    let dir = companions_dir(st, family);
    let total: u64 = fam.companions.iter().map(|c| c.size).sum();
    let mut paths = Vec::new();
    let mut seen = 0u64;
    let mut last = Instant::now() - Duration::from_secs(1);
    for part in &fam.companions {
        let name = part.file.clone();
        let path = fetch(st, part, &dir, |n| {
            seen += n;
            if last.elapsed() > Duration::from_millis(250) {
                last = Instant::now();
                job.update(|s| {
                    s.stage = "download".into();
                    s.progress = Some((seen as f32 / total.max(1) as f32).min(1.0));
                    s.detail = format!("Скачиваю {name} · {} из {} ГБ", gb(seen), gb(total));
                });
            }
        })
        .await?;
        paths.push((part.flag().to_string(), diffusion::plain(&path)));
    }

    // 2. Room for the engine: the chat model stops while the picture is made, and the caller starts it again.
    job.update(|s| {
        s.stage = "loading".into();
        s.progress = None;
        s.detail = "Освобождаю видеопамять".into();
    });
    if vram_mb(st) <= SHARED_VRAM_MB && st.backends.holds_memory().await {
        let gone = st.backends.unload_others("").await;
        if !gone.is_empty() {
            for model_id in &gone {
                let _ = st.events_tx.send(HostEvent::ModelStateChanged { model_id: model_id.clone(), status: "stopped".into() });
            }
            job.unloaded.lock().unwrap().extend(gone);
            // The driver gives video memory back a moment after the process ends.
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
    }

    // 3. The engine.
    let space = Workspace::for_chat(&st, &req.chat_id)?;
    let rel = format!("generated/{id}.{}", if video { "webm" } else { "png" });
    let (out, _) = space.resolve(&rel).map_err(anyhow::Error::msg)?;
    let spec = Spec {
        video,
        model: diffusion::plain(&Path::new(&model.local_path).canonicalize()?),
        split: !fam.companions.is_empty(),
        parts: paths,
        width: plan.width,
        height: plan.height,
        steps: plan.steps,
        cfg: plan.cfg,
        seed,
        sampler: plan.sampler.clone(),
        flow_shift: plan.flow_shift,
        frames: plan.frames,
        fps: plan.fps,
        prompt: req.prompt.trim().to_string(),
        negative: req.negative.trim().to_string(),
        out: out.clone(),
        accel,
        offload: plan.offload,
        text_on_cpu: plan.text_on_cpu,
    };
    job.update(|s| {
        s.detail = format!("Загружаю модель {}", model.display_name);
        s.stage = "loading".into();
    });
    let mut cancel = job.cancel.subscribe();
    let watcher = job.clone();
    let mut last_step = Instant::now() - Duration::from_secs(1);
    let mut last_load = last_step;
    let result = diffusion::run(&cli, &spec, &mut cancel, move |event| match event {
        Event::Stage(stage) => watcher.update(|s| {
            s.stage = stage.into();
            s.progress = (stage == "sampling").then_some(0.0);
            s.detail = match stage {
                "loading" => format!("Загружаю модель {}", s.model),
                "encoding" => "Читаю описание".into(),
                "sampling" => format!("Шаг 0 из {}", s.steps),
                "decoding" if s.kind == "video" => "Собираю кадры".into(),
                "decoding" => "Собираю изображение".into(),
                "saving" => "Сохраняю".into(),
                _ => String::new(),
            };
        }),
        Event::Load(done, all) => {
            if last_load.elapsed() > Duration::from_millis(150) || done == all {
                last_load = Instant::now();
                watcher.update(|s| {
                    // The decoder is read once more after sampling; that must not send the card back to the start.
                    if matches!(s.stage.as_str(), "sampling" | "decoding" | "saving") {
                        return;
                    }
                    s.stage = "loading".into();
                    s.progress = Some(done as f32 / all.max(1) as f32);
                    s.detail = format!("Загружаю модель · {done} из {all}");
                });
            }
        }
        Event::Step(step, steps) => {
            if last_step.elapsed() > Duration::from_millis(100) || step == steps {
                last_step = Instant::now();
                watcher.update(|s| {
                    // Decoding the video in tiles prints bars of its own; they are not sampling steps.
                    if s.stage == "decoding" {
                        s.progress = Some(step as f32 / steps.max(1) as f32);
                        s.detail = format!("Собираю кадры · {step} из {steps}");
                        return;
                    }
                    if s.stage == "saving" {
                        return;
                    }
                    s.stage = "sampling".into();
                    s.step = step;
                    s.steps = steps;
                    s.progress = Some(step as f32 / steps.max(1) as f32);
                    s.detail = format!("Шаг {step} из {steps}");
                });
            }
        }
    })
    .await;
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&out).await;
        return Err(e);
    }
    ensure!(out.metadata().is_ok_and(|m| m.len() > 0), "Движок не создал файл");
    Ok(rel)
}

/// Starts the chat model again if the job had stopped it.
pub async fn restore(st: &Arc<AppState>, job: &Job, keep: &str) {
    let gone = std::mem::take(&mut *job.unloaded.lock().unwrap());
    if gone.iter().any(|m| m == keep) {
        if let Err((_, message)) = crate::api::launch_model(st, keep).await {
            tracing::warn!("Модель {keep} не запустилась после генерации: {message}");
        }
    }
}

// ---------- fences in saved messages ----------

/// Block the chat draws as a picture or a video. Lives in the message text like `vetro-files`.
pub fn fence(state: &GenState) -> String {
    let body = json!({
        "chat": state.chat_id, "path": state.path, "kind": state.kind, "width": state.width, "height": state.height,
        "frames": state.frames, "fps": state.fps, "prompt": state.prompt, "seed": state.seed, "model": state.model, "ms": state.ms,
    });
    format!("```vetro-gen\n{body}\n```")
}

/// `content` without the `vetro-gen` and `vetro-show` blocks that point at `path`. None when nothing was removed.
pub fn strip_fence(content: &str, path: &str) -> Option<String> {
    let pictures = strip_fence_of("```vetro-gen\n", content, path);
    strip_fence_of("```vetro-show\n", pictures.as_deref().unwrap_or(content), path).or(pictures)
}

fn strip_fence_of(open: &str, content: &str, path: &str) -> Option<String> {
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    let mut removed = false;
    while let Some(start) = rest.find(open) {
        let body_at = start + open.len();
        let Some(len) = rest[body_at..].find("\n```") else { break };
        let body = &rest[body_at..body_at + len];
        let end = body_at + len + 4;
        if serde_json::from_str::<serde_json::Value>(body).ok().is_some_and(|v| v["path"] == path) {
            out.push_str(rest[..start].trim_end());
            rest = rest[end..].trim_start_matches('\n');
            if !out.is_empty() && !rest.is_empty() {
                out.push_str("\n\n");
            }
            removed = true;
        } else {
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        }
    }
    out.push_str(rest);
    removed.then(|| out.trim().to_string())
}

pub(crate) fn valid_generated(path: &str) -> bool {
    path.strip_prefix("generated/").is_some_and(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) && !name.contains(".."))
}

// ---------- REST ----------

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/generate", post(generate_http))
        .route("/api/v1/generate/{id}", get(generate_state))
        .route("/api/v1/generate/{id}/cancel", post(generate_cancel))
        .route("/api/v1/chats/{chat}/generated", axum::routing::delete(generated_delete))
}

fn failure(code: StatusCode, message: impl std::fmt::Display) -> Response {
    (code, Json(json!({ "error": message.to_string() }))).into_response()
}

async fn generate_http(State(st): State<Arc<AppState>>, Json(req): Json<Request>) -> Response {
    match start(&st, req).await {
        Ok(job) => Json(job.snapshot()).into_response(),
        Err(e) => failure(StatusCode::BAD_REQUEST, format!("{e:#}")),
    }
}

async fn generate_state(UrlPath(id): UrlPath<String>) -> Response {
    match job(&id) {
        Some(job) => Json(job.snapshot()).into_response(),
        None => failure(StatusCode::NOT_FOUND, "Такой генерации нет"),
    }
}

async fn generate_cancel(UrlPath(id): UrlPath<String>) -> Response {
    match job(&id) {
        Some(job) => {
            job.cancel();
            Json(json!({ "ok": true })).into_response()
        }
        None => failure(StatusCode::NOT_FOUND, "Такой генерации нет"),
    }
}

#[derive(Deserialize)]
struct PathQuery {
    path: String,
}

/// Removes the file and every mention of it from the chat's saved messages.
async fn generated_delete(State(st): State<Arc<AppState>>, UrlPath(chat): UrlPath<String>, Query(q): Query<PathQuery>) -> Response {
    if !valid_space(&chat) || !valid_generated(&q.path) {
        return failure(StatusCode::BAD_REQUEST, "Недопустимый путь");
    }
    let file = match Workspace::for_chat(&st,&chat).and_then(|space|space.resolve(&q.path).map_err(anyhow::Error::msg)) {
        Ok((path,_)) => path,
        Err(e) => return failure(StatusCode::CONFLICT, e.to_string()),
    };
    let removed_file = std::fs::remove_file(&file).is_ok();
    let edited = (|| -> Result<usize> {
        let mut count = 0;
        for message in st.db.list_messages(&chat)? {
            if let Some(next) = strip_fence(&message.content, &q.path) {
                st.db.with_conn(|c| Ok(c.execute("UPDATE chat_messages SET content=?2 WHERE id=?1 AND chat_id=?3", rusqlite::params![message.id, next, chat])?))?;
                count += 1;
            }
        }
        Ok(count)
    })();
    match edited {
        Ok(messages) => Json(json!({ "file": removed_file, "messages": messages })).into_response(),
        Err(e) => failure(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat() -> Catalog {
        Catalog::builtin()
    }

    #[test]
    fn catalog_is_complete() {
        let c = cat();
        for (id, f) in &c.families {
            assert!(f.steps > 0 && f.multiple > 0, "{id}");
            for part in &f.companions {
                assert_eq!(part.sha256.len(), 64, "{id}/{}", part.file);
                assert!(part.url.starts_with("https://") && part.size > 0);
            }
        }
        assert!(c.families["minimax-h3"].te_cpu && c.families["minimax-h3"].fps == Some(24));
        // Every family has a recipe and the engine table knows its id.
        let known = engines::Catalog::builtin();
        for id in c.families.keys().filter(|id| *id != "sd") {
            assert!(known.families.iter().any(|f| &f.id == id), "{id} is not in engines.json");
        }
    }

    #[test]
    fn aspect_words_and_numbers() {
        assert!((parse_aspect("16:9", 1.0) - 16.0 / 9.0).abs() < 1e-9);
        assert!((parse_aspect("1024x768", 1.0) - 4.0 / 3.0).abs() < 1e-9);
        assert!((parse_aspect("9/16", 1.0) - 0.5625).abs() < 1e-9);
        assert_eq!(parse_aspect("", 1.5), 1.5);
        assert_eq!(parse_aspect("0:5", 1.0), 1.0);
        assert_eq!(parse_aspect("100:1", 1.0), 1.0);
    }

    fn request(kind: &str, aspect: &str) -> Request {
        Request { chat_id: "c".into(), kind: kind.into(), prompt: "p".into(), aspect: Some(aspect.into()), ..Default::default() }
    }

    #[test]
    fn photo_size_follows_aspect_and_memory() {
        let c = cat();
        let q = &c.families["qwen-image"];
        let small = plan(&c, q, &request("image", "16:9"), 8192).unwrap();
        assert!(small.width > small.height && small.width % 16 == 0 && small.height % 16 == 0);
        assert!(small.offload && f64::from(small.width * small.height) < 0.6e6);
        let big = plan(&c, q, &request("image", "16:9"), 32768).unwrap();
        assert!(big.width * big.height > small.width * small.height * 2 && !big.offload);
        let tall = plan(&c, q, &request("image", "9:16"), 8192).unwrap();
        assert!(tall.height > tall.width);
    }

    #[test]
    fn video_frames_are_four_k_plus_one_and_capped() {
        let c = cat();
        let h3 = &c.families["minimax-h3"];
        let mut r = request("video", "16:9");
        r.seconds = Some(1.0);
        let p = plan(&c, h3, &r, 8192).unwrap();
        assert_eq!((p.frames - 1) % 4, 0);
        assert_eq!(p.fps, 24);
        assert!(p.text_on_cpu && p.cfg == 1.0);
        r.seconds = Some(20.0);
        let long = plan(&c, h3, &r, 8192).unwrap();
        assert!(long.frames <= 49 && long.notes.iter().any(|n| n.contains("ограничена")));
        assert!(plan(&c, h3, &request("image", "1:1"), 8192).is_err());
    }

    #[test]
    fn fence_roundtrip_and_delete() {
        let state = GenState { chat_id: "c".into(), kind: "image".into(), path: Some("generated/a1.png".into()), prompt: "кот".into(), ..Default::default() };
        let other = GenState { path: Some("generated/b2.png".into()), ..state.clone() };
        let text = format!("Вот:\n\n{}\n\n{}\n\n```vetro-files\n{{}}\n```", fence(&state), fence(&other));
        let cut = strip_fence(&text, "generated/a1.png").unwrap();
        assert!(!cut.contains("a1.png") && cut.contains("b2.png") && cut.contains("vetro-files") && cut.starts_with("Вот:"));
        assert!(strip_fence(&cut, "generated/a1.png").is_none());
        let only = strip_fence(&fence(&state), "generated/a1.png").unwrap();
        assert!(only.is_empty());
    }

    #[test]
    fn only_generated_names_can_be_deleted() {
        assert!(valid_generated("generated/ab12.png"));
        assert!(!valid_generated("generated/../x.png"));
        assert!(!valid_generated("other/ab12.png"));
        assert!(!valid_generated("generated/a/b.png"));
        assert!(!valid_generated("generated/"));
    }
}
