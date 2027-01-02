//! VCA, "Vetro Collection audiobook": a phone paired by QR sends a book as text, this PC narrates it with
//! Qwen3-TTS and hands back one Ogg Opus file per chapter.
//!
//! A job lives in `<data>/vca/jobs/<id>/`: `job.json` (state), `book.json` (chapters cut into chunks),
//! `chunks/*.pcm` (one per narrated chunk, so a restart continues where it stopped) and `chapters/<n>.opus`.
//! The voice is the model's own: a first clip is generated and then handed back as the reference for every chunk,
//! so one book keeps one voice.
//!
//! A Vetro Collection phone sends its book through a one-time channel on the Collection relay (`vca_cloud.rs`);
//! the HTTP routes here serve this PC's own window and phones paired the ordinary way.

use crate::api::AppState;
use crate::backends::{install, llamacpp};
use crate::downloader::{download_verified_blob, DownloadSpec};
use anyhow::{anyhow, bail, Context, Result};
use axum::extract::{DefaultBodyLimit, Path as UrlPath, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// The scope a Vetro Collection phone asks for at pairing. Such a token opens `/api/v1/vca/` and nothing else.
pub const SCOPE: &str = "vca";

const MAX_CHUNK_CHARS: usize = 600;
const MAX_CHAPTERS: usize = 400;
const MAX_BOOK_CHARS: usize = 4_000_000;
pub(crate) const BODY_LIMIT: usize = 32 * 1024 * 1024;
pub(crate) const SAMPLE_RATE: u32 = 24_000;
const OPUS_BITRATE: i32 = 32_000;
/// Silence between two chunks of a chapter.
const PAUSE_SAMPLES: usize = SAMPLE_RATE as usize * 2 / 5;
/// Ceiling of one request, in codec frames (12.5 a second): about 80 s, far above what a 600-character chunk needs.
const MAX_FRAMES: u32 = 1024;
const SEED: u64 = 42;

pub(crate) const MODEL_REPO: &str = "https://huggingface.co/ggml-org/Qwen3-TTS-12Hz-1.7B-Base-GGUF/resolve/ca27d74bc954b73dadab5b71ca265d87fc861a7c";

pub(crate) struct ModelFile {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

pub(crate) const BF16: ModelFile = ModelFile {
    name: "Qwen3-TTS-12Hz-1.7B-Base-bf16.gguf",
    size: 3_472_593_760,
    sha256: "0322c634ad5d3282524bc45bff030ab3f6f2a32ba14d5e7dace7eed75ecede46",
};
pub(crate) const Q8: ModelFile = ModelFile {
    name: "Qwen3-TTS-12Hz-1.7B-Base-Q8_0.gguf",
    size: 1_847_874_400,
    sha256: "ac7931aeb2e7aad1a6ed6602d353a5679c9d096b18ce8204ac730a8408d572e1",
};
pub(crate) const Q4: ModelFile = ModelFile {
    name: "Qwen3-TTS-12Hz-1.7B-Base-Q4_K_M.gguf",
    size: 1_035_965_280,
    sha256: "8d18c94acb2addd042f97da63c98be144eafa76d0d9495177eab65130cf85129",
};
pub(crate) const MMPROJ_BF16: ModelFile = ModelFile {
    name: "mmproj-Qwen3-TTS-12Hz-1.7B-Base-bf16.gguf",
    size: 669_081_472,
    sha256: "b9503e95e44705739cf82c15ce909b040b96a31ad79d02cf4dc5e1484399265d",
};
pub(crate) const MMPROJ_Q8: ModelFile = ModelFile {
    name: "mmproj-Qwen3-TTS-12Hz-1.7B-Base-Q8_0.gguf",
    size: 446_422_912,
    sha256: "6fd65188839bcd6ecc91b277ad471e22a0edfada4699a0fe82f1165c18cfcce2",
};

/// What fits the video memory that is free right now.
struct Tier {
    label: &'static str,
    model: &'static ModelFile,
    mmproj: &'static ModelFile,
    gpu: bool,
}

fn tier(free_vram_mb: u64) -> Tier {
    match free_vram_mb {
        6500.. => Tier { label: "bf16", model: &BF16, mmproj: &MMPROJ_BF16, gpu: true },
        4500.. => Tier { label: "Q8_0", model: &Q8, mmproj: &MMPROJ_BF16, gpu: true },
        3600.. => Tier { label: "Q4_K_M", model: &Q4, mmproj: &MMPROJ_Q8, gpu: true },
        _ => Tier { label: "Q4_K_M", model: &Q4, mmproj: &MMPROJ_Q8, gpu: false },
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Book {
    pub work_id: String,
    pub title: String,
    /// "ru" or "en": the two languages the narration is offered in.
    pub language: String,
    pub chapters: Vec<BookChapter>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookChapter {
    pub title: String,
    pub chunks: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Queued,
    PreparingEngine,
    DownloadingModel,
    Measuring,
    Narrating,
    Done,
    Failed,
}

impl Stage {
    fn finished(self) -> bool {
        matches!(self, Stage::Done | Stage::Failed)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChapterState {
    pub title: String,
    /// Zero until the Opus file exists.
    pub bytes: u64,
    pub sha256: Option<String>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub work_id: String,
    pub title: String,
    pub language: String,
    pub created_at_ms: i64,
    pub stage: Stage,
    pub error: Option<String>,
    pub model: Option<String>,
    pub device: Option<String>,
    pub total_chars: u64,
    pub done_chars: u64,
    pub download_done: u64,
    pub download_total: u64,
    /// Time and text of the chunks narrated so far; the estimate is made from them alone.
    pub spent_ms: u64,
    pub spent_chars: u64,
    pub chapters: Vec<ChapterState>,
}

impl Job {
    fn eta_seconds(&self) -> Option<u64> {
        if self.spent_chars == 0 || self.stage.finished() {
            return None;
        }
        let left = self.total_chars.saturating_sub(self.done_chars);
        Some((left as f64 * self.spent_ms as f64 / self.spent_chars as f64 / 1000.0).ceil() as u64)
    }
}

#[derive(Serialize)]
pub struct JobView {
    #[serde(flatten)]
    job: Job,
    eta_seconds: Option<u64>,
}

impl From<Job> for JobView {
    fn from(job: Job) -> Self {
        let eta_seconds = job.eta_seconds();
        JobView { job, eta_seconds }
    }
}

// ---- Storage ----

/// Serialises every write of `job.json`: the worker and the HTTP handlers both touch it.
/// Books and two-host shows speak through the same card, one at a time.
pub(crate) static VOICE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static STORE: Mutex<()> = Mutex::new(());
static WORKER: AtomicBool = AtomicBool::new(false);
/// Jobs deleted while they were being narrated.
static CANCELLED: LazyLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = LazyLock::new(Default::default);

fn jobs_dir(data: &Path) -> PathBuf {
    data.join("vca").join("jobs")
}

/// Ids are hex, so one taken from a URL can never leave the jobs folder.
fn job_dir(data: &Path, id: &str) -> Option<PathBuf> {
    (id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| jobs_dir(data).join(id))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn read_job(dir: &Path) -> Option<Job> {
    serde_json::from_slice(&std::fs::read(dir.join("job.json")).ok()?).ok()
}

/// Applies a change to a job that still exists. A deleted job stays deleted.
fn update(data: &Path, id: &str, change: impl FnOnce(&mut Job)) -> Result<Job> {
    let _lock = STORE.lock().unwrap();
    let dir = job_dir(data, id).context("bad job id")?;
    let mut job = read_job(&dir).context("задание удалено")?;
    change(&mut job);
    write_atomic(&dir.join("job.json"), &serde_json::to_vec(&job)?)?;
    Ok(job)
}

fn list_jobs(data: &Path) -> Vec<Job> {
    let mut jobs: Vec<Job> = std::fs::read_dir(jobs_dir(data))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| read_job(&entry.path()))
        .collect();
    jobs.sort_by_key(|j| j.created_at_ms);
    jobs
}

// ---- Validation ----

fn check(book: &Book) -> Result<u64, &'static str> {
    if book.language != "ru" && book.language != "en" {
        return Err("Озвучка есть только на русском и английском");
    }
    if book.work_id.is_empty() || book.work_id.len() > 200 || book.title.len() > 1000 {
        return Err("Неверные сведения о книге");
    }
    if book.chapters.is_empty() || book.chapters.len() > MAX_CHAPTERS {
        return Err("Неверное число глав");
    }
    let mut total = 0usize;
    let (mut cyrillic, mut latin) = (0usize, 0usize);
    for chapter in &book.chapters {
        if chapter.chunks.is_empty() || chapter.title.len() > 1000 {
            return Err("Пустая глава");
        }
        for chunk in &chapter.chunks {
            let mut chars = 0usize;
            for c in chunk.chars() {
                chars += 1;
                match c {
                    'а'..='я' | 'А'..='Я' | 'ё' | 'Ё' => cyrillic += 1,
                    'a'..='z' | 'A'..='Z' => latin += 1,
                    _ => {}
                }
            }
            if chunk.trim().is_empty() || chars > MAX_CHUNK_CHARS {
                return Err("Неверный размер куска текста");
            }
            total += chars;
        }
    }
    if total > MAX_BOOK_CHARS {
        return Err("Книга слишком большая");
    }
    // The phone has already told Russian from English from anything else; this only catches a wrong script.
    let (own, other) = if book.language == "ru" { (cyrillic, latin) } else { (latin, cyrillic) };
    if own == 0 || own < other {
        return Err("Текст не совпадает с выбранным языком");
    }
    Ok(total as u64)
}

/// The same book sent twice is the same job, so a phone that lost the answer can simply ask again.
fn job_id(book: &Book) -> String {
    let mut h = Sha256::new();
    for part in [book.work_id.as_str(), book.language.as_str()] {
        h.update(part.as_bytes());
        h.update([0]);
    }
    for chunk in book.chapters.iter().flat_map(|c| &c.chunks) {
        h.update(chunk.as_bytes());
        h.update([0]);
    }
    hex::encode(&h.finalize()[..12])
}

pub(crate) fn job(data: &Path, id: &str) -> Option<Job> {
    read_job(&job_dir(data, id)?)
}

/// Stops the narration of a job, if it is the one running, and deletes everything it made.
pub(crate) fn remove_job(data: &Path, id: &str) -> std::io::Result<()> {
    let Some(dir) = job_dir(data, id) else {
        return Err(std::io::ErrorKind::NotFound.into());
    };
    if let Some(flag) = CANCELLED.lock().unwrap().get(id) {
        flag.store(true, Ordering::Relaxed);
    }
    let _lock = STORE.lock().unwrap();
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

pub(crate) fn chapter_audio(data: &Path, id: &str, number: usize) -> Result<Vec<u8>> {
    let dir = job_dir(data, id).context("bad job id")?;
    Ok(std::fs::read(dir.join("chapters").join(format!("{number}.opus")))?)
}

/// What the narration does when a chapter is ready, without a model.
#[cfg(test)]
pub(crate) fn finish_chapter_for_test(data: &Path, id: &str, number: usize, audio: &[u8]) {
    let dir = job_dir(data, id).unwrap();
    std::fs::write(dir.join("chapters").join(format!("{number}.opus")), audio).unwrap();
    update(data, id, |j| j.chapters[number].bytes = audio.len() as u64).unwrap();
}

pub(crate) fn create(data: &Path, book: &Book) -> Result<Job, (StatusCode, String)> {
    let total_chars = check(book).map_err(|m| (StatusCode::BAD_REQUEST, m.to_string()))?;
    let id = job_id(book);
    let io = |e: anyhow::Error| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    let _lock = STORE.lock().unwrap();
    let dir = jobs_dir(data).join(&id);
    if let Some(mut job) = read_job(&dir) {
        if job.stage == Stage::Failed {
            job.stage = Stage::Queued;
            job.error = None;
            write_atomic(&dir.join("job.json"), &serde_json::to_vec(&job).map_err(|e| io(e.into()))?).map_err(io)?;
        }
        return Ok(job);
    }
    let job = Job {
        id: id.clone(),
        work_id: book.work_id.clone(),
        title: book.title.clone(),
        language: book.language.clone(),
        created_at_ms: chrono::Utc::now().timestamp_millis(),
        stage: Stage::Queued,
        error: None,
        model: None,
        device: None,
        total_chars,
        done_chars: 0,
        download_done: 0,
        download_total: 0,
        spent_ms: 0,
        spent_chars: 0,
        chapters: book
            .chapters
            .iter()
            .map(|c| ChapterState { title: c.title.clone(), bytes: 0, sha256: None, duration_ms: 0 })
            .collect(),
    };
    (|| -> Result<()> {
        std::fs::create_dir_all(dir.join("chunks"))?;
        std::fs::create_dir_all(dir.join("chapters"))?;
        write_atomic(&dir.join("book.json"), &serde_json::to_vec(book)?)?;
        write_atomic(&dir.join("job.json"), &serde_json::to_vec(&job)?)
    })()
    .map_err(io)?;
    Ok(job)
}

// ---- HTTP ----

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/vca/jobs", post(post_job).get(get_jobs).layer(DefaultBodyLimit::max(BODY_LIMIT)))
        .route("/api/v1/vca/jobs/{id}", get(get_job).delete(delete_job))
        .route("/api/v1/vca/jobs/{id}/chapters/{index}", get(get_chapter))
        .route("/api/v1/vca/cloud", post(crate::vca_cloud::post_code))
}

fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": message.into() }))).into_response()
}

async fn post_job(State(st): State<Arc<AppState>>, Json(book): Json<Book>) -> Response {
    match create(&st.paths.data_dir, &book) {
        Ok(job) => {
            kick(st);
            (StatusCode::CREATED, Json(JobView::from(job))).into_response()
        }
        Err((status, message)) => error(status, message),
    }
}

async fn get_jobs(State(st): State<Arc<AppState>>) -> Response {
    let jobs: Vec<JobView> = list_jobs(&st.paths.data_dir).into_iter().map(JobView::from).collect();
    Json(jobs).into_response()
}

async fn get_job(State(st): State<Arc<AppState>>, UrlPath(id): UrlPath<String>) -> Response {
    match job_dir(&st.paths.data_dir, &id).and_then(|dir| read_job(&dir)) {
        Some(job) => Json(JobView::from(job)).into_response(),
        None => error(StatusCode::NOT_FOUND, "Задание не найдено"),
    }
}

async fn delete_job(State(st): State<Arc<AppState>>, UrlPath(id): UrlPath<String>) -> Response {
    if job_dir(&st.paths.data_dir, &id).is_none() {
        return error(StatusCode::NOT_FOUND, "Задание не найдено");
    }
    match remove_job(&st.paths.data_dir, &id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn get_chapter(State(st): State<Arc<AppState>>, UrlPath((id, index)): UrlPath<(String, usize)>) -> Response {
    let ready = job_dir(&st.paths.data_dir, &id)
        .filter(|dir| read_job(dir).is_some_and(|j| j.chapters.get(index).is_some_and(|c| c.bytes > 0)));
    let Some(dir) = ready else {
        return error(StatusCode::NOT_FOUND, "Глава ещё не готова");
    };
    match tokio::fs::read(dir.join("chapters").join(format!("{index}.opus"))).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, "audio/ogg")], bytes).into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

// ---- Worker ----

/// Starts narrating whatever is waiting. One book at a time: the model takes most of the card.
pub fn kick(state: Arc<AppState>) {
    if WORKER.swap(true, Ordering::SeqCst) {
        return;
    }
    tokio::spawn(async move {
        loop {
            while let Some(job) = next_job(&state.paths.data_dir) {
                let cancel = Arc::new(AtomicBool::new(false));
                CANCELLED.lock().unwrap().insert(job.id.clone(), cancel.clone());
                if let Err(e) = narrate(&state, &job, cancel.clone()).await {
                    if !cancel.load(Ordering::Relaxed) {
                        tracing::warn!("VCA «{}»: {e:#}", job.title);
                        let message = format!("{e:#}");
                        let saved = update(&state.paths.data_dir, &job.id, |j| {
                            j.stage = Stage::Failed;
                            j.error = Some(message);
                        });
                        // A job that cannot be marked would be picked up again at once.
                        if saved.is_err() {
                            break;
                        }
                    }
                }
                CANCELLED.lock().unwrap().remove(&job.id);
            }
            WORKER.store(false, Ordering::SeqCst);
            // A book posted between the last look and the line above would otherwise wait for the next one.
            if next_job(&state.paths.data_dir).is_none() || WORKER.swap(true, Ordering::SeqCst) {
                break;
            }
        }
    });
}

fn next_job(data: &Path) -> Option<Job> {
    list_jobs(data).into_iter().find(|j| !j.stage.finished())
}

/// Paths given in the environment replace the download. For development on models that are already on disk.
pub(crate) fn local_override(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_file())
}

async fn fetch(
    state: &Arc<AppState>,
    id: &str,
    file: &'static ModelFile,
    before: u64,
    total: u64,
    cancel: Arc<AtomicBool>,
) -> Result<PathBuf> {
    let root = state.paths.data_dir.join("vca").join("models");
    let spec = DownloadSpec {
        id: format!("vca-{}", file.sha256),
        url: format!("{MODEL_REPO}/{}", file.name),
        auth_bearer: None,
        expected_size: Some(file.size),
        expected_sha256: Some(file.sha256.to_string()),
        staging_dir: root.join("staging"),
        blobs_dir: root.join("blobs"),
        connections: 4,
        chunk_bytes: 16 * 1024 * 1024,
    };
    let data = state.paths.data_dir.clone();
    let job = id.to_string();
    let mut shown = Instant::now() - Duration::from_secs(1);
    let done = download_verified_blob(&state.http, &spec, cancel, move |p| {
        if shown.elapsed() >= Duration::from_millis(700) {
            shown = Instant::now();
            let _ = update(&data, &job, |j| {
                j.download_done = before + p.done_bytes;
                j.download_total = total;
            });
        }
    })
    .await
    .with_context(|| format!("Не удалось скачать {}", file.name))?;
    Ok(done.blob_path)
}

pub(crate) struct Server {
    // Dropping the child stops llama-server: it is spawned with kill_on_drop.
    child: tokio::process::Child,
    url: String,
    log: PathBuf,
}

async fn narrate(state: &Arc<AppState>, job: &Job, cancel: Arc<AtomicBool>) -> Result<()> {
    let data = state.paths.data_dir.clone();
    let dir = job_dir(&data, &job.id).context("bad job id")?;
    let book: Book = serde_json::from_slice(&std::fs::read(dir.join("book.json"))?)?;
    let _voice = VOICE.lock().await;
    let server = start_server(state, &job.id, cancel.clone()).await?;
    update(&data, &job.id, |j| j.stage = if j.spent_chars == 0 { Stage::Measuring } else { Stage::Narrating })?;

    let voice = voice_clip(state, &server, &dir, &book.language).await?;
    let mut done_chars = 0u64;
    for (number, chapter) in book.chapters.iter().enumerate() {
        let chapter_chars: u64 = chapter.chunks.iter().map(|c| c.chars().count() as u64).sum();
        if chapter_ready(&dir, number) {
            done_chars += chapter_chars;
            continue;
        }
        let mut pcm: Vec<i16> = Vec::new();
        for (part, chunk) in chapter.chunks.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                bail!("отменено");
            }
            let path = dir.join("chunks").join(format!("{number}-{part}.pcm"));
            let chars = chunk.chars().count() as u64;
            let samples = match std::fs::read(&path) {
                Ok(bytes) => from_le(&bytes),
                Err(_) => {
                    let started = Instant::now();
                    let samples = narrate_chunk(state, &server, chunk, &book.language, &voice).await?;
                    write_atomic(&path, &samples.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>())?;
                    let spent = started.elapsed().as_millis() as u64;
                    update(&data, &job.id, |j| {
                        j.spent_ms += spent;
                        j.spent_chars += chars;
                        j.stage = Stage::Narrating;
                    })?;
                    samples
                }
            };
            if !pcm.is_empty() {
                pcm.resize(pcm.len() + PAUSE_SAMPLES, 0);
            }
            pcm.extend_from_slice(&samples);
            done_chars += chars;
            update(&data, &job.id, |j| j.done_chars = done_chars)?;
        }

        let duration_ms = pcm.len() as u64 * 1000 / SAMPLE_RATE as u64;
        let opus = tokio::task::spawn_blocking(move || encode_opus(&pcm)).await??;
        write_atomic(&dir.join("chapters").join(format!("{number}.opus")), &opus)?;
        let (bytes, sha) = (opus.len() as u64, hex::encode(Sha256::digest(&opus)));
        update(&data, &job.id, |j| {
            if let Some(ready) = j.chapters.get_mut(number) {
                ready.bytes = bytes;
                ready.sha256 = Some(sha);
                ready.duration_ms = duration_ms;
            }
        })?;
        for part in 0..chapter.chunks.len() {
            let _ = std::fs::remove_file(dir.join("chunks").join(format!("{number}-{part}.pcm")));
        }
    }
    update(&data, &job.id, |j| {
        j.stage = Stage::Done;
        j.done_chars = j.total_chars;
    })?;
    Ok(())
}

fn chapter_ready(dir: &Path, number: usize) -> bool {
    read_job(dir).is_some_and(|j| j.chapters.get(number).is_some_and(|c| c.bytes > 0))
}

async fn start_server(state: &Arc<AppState>, id: &str, cancel: Arc<AtomicBool>) -> Result<Server> {
    let data = state.paths.data_dir.clone();
    update(&data, id, |j| j.stage = Stage::PreparingEngine)?;
    let (free_vram, card) = {
        let hardware = state.hardware.read().unwrap();
        match hardware.primary_gpu() {
            Some(gpu) => (gpu.vram_free_mb, gpu.name.clone()),
            None => (0, "CPU".to_string()),
        }
    };
    let tier = tier(free_vram);
    let device = if tier.gpu { card } else { "CPU".to_string() };

    let local = local_override("VETRO_VCA_MODEL").zip(local_override("VETRO_VCA_MMPROJ"));
    let (model, mmproj, label) = match local {
        Some((model, mmproj)) => (model, mmproj, "local".to_string()),
        None => {
            let total = tier.model.size + tier.mmproj.size;
            update(&data, id, |j| {
                j.stage = Stage::DownloadingModel;
                j.download_total = total;
            })?;
            let model = fetch(state, id, tier.model, 0, total, cancel.clone()).await?;
            let mmproj = fetch(state, id, tier.mmproj, tier.model.size, total, cancel.clone()).await?;
            (model, mmproj, tier.label.to_string())
        }
    };
    update(&data, id, |j| {
        j.stage = Stage::PreparingEngine;
        j.model = Some(label);
        j.device = Some(device);
    })?;

    let bin = engine(state, tier.gpu).await?;
    if cancel.load(Ordering::Relaxed) {
        bail!("отменено");
    }
    launch(state, &bin, &model, &mmproj, tier.gpu, None, "llama-vca.log").await
}

/// The speech server, downloaded on first use.
pub(crate) async fn engine(state: &Arc<AppState>, gpu: bool) -> Result<PathBuf> {
    if let Some(bin) = local_override("VETRO_VCA_SERVER") {
        return Ok(bin);
    }
    let variant = if gpu { install::Variant::Gpu } else { install::Variant::Cpu };
    install::ensure_installed(&state.http, &state.paths.engines_dir, variant, |_| {}).await
}

/// Starts the speech model. An adapter is a file name inside a folder: the engine reads `D:\...:0.8` as three
/// parts, so the server runs in that folder and gets the bare name. Adapters must be given here: the engine
/// accepts a change of scale later, but speech does not follow it.
pub(crate) async fn launch(
    state: &Arc<AppState>,
    bin: &Path,
    model: &Path,
    mmproj: &Path,
    gpu: bool,
    adapter: Option<(&Path, String)>,
    log_name: &str,
) -> Result<Server> {
    let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let log = state.paths.data_dir.join("logs").join(log_name);
    let threads = std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(4).min(8);
    let mut extra = vec!["-mm".to_string(), mmproj.to_string_lossy().into_owned(), "-np".to_string(), "1".to_string()];
    let dir = adapter.map(|(dir, scaled)| {
        extra.extend(["--lora-scaled".to_string(), scaled]);
        dir
    });
    let mut child = llamacpp::spawn_llama_server_in(
        dir,
        bin,
        &model.to_string_lossy(),
        port,
        if gpu { -1 } else { 0 },
        4096,
        threads,
        None,
        &extra,
        &log,
    )?;
    let url = format!("http://127.0.0.1:{port}");
    if let Err(e) = llamacpp::wait_until_ready(&state.http, &url, &mut child, 300).await {
        bail!("{e:#} {}", llamacpp::failure_reason(&log));
    }
    Ok(Server { child, url, log })
}

impl Server {
    /// Waits until the process is really gone: the video memory is needed for the next one.
    pub(crate) async fn stop(mut self) {
        let _ = self.child.kill().await;
    }
}

pub(crate) struct Voice {
    pub wav_b64: String,
    pub text: String,
}

fn voice_text(language: &str) -> &'static str {
    if language == "ru" {
        "Было тихое утро. Я открыл книгу на первой странице и начал читать вслух, спокойно и не торопясь."
    } else {
        "It was a quiet morning. I opened the book at the first page and began to read aloud, calmly and without haste."
    }
}

/// The clip every chunk imitates. It is generated once per book from a fixed sentence and seed.
async fn voice_clip(state: &Arc<AppState>, server: &Server, dir: &Path, language: &str) -> Result<Voice> {
    let text = voice_text(language);
    let path = dir.join("voice.wav");
    let wav = match std::fs::read(&path) {
        Ok(wav) => wav,
        Err(_) => {
            let body = serde_json::json!({
                "input": text, "lang": language, "seed": SEED, "n_predict": MAX_FRAMES, "response_format": "wav",
            });
            let wav = request(state, server, &body).await?;
            wav_samples(&wav)?;
            write_atomic(&path, &wav)?;
            wav
        }
    };
    Ok(Voice { wav_b64: base64::engine::general_purpose::STANDARD.encode(wav), text: text.to_string() })
}

async fn request(state: &Arc<AppState>, server: &Server, body: &serde_json::Value) -> Result<Vec<u8>> {
    let response = state
        .http
        .post(format!("{}/tts", server.url))
        .timeout(Duration::from_secs(1800))
        .json(body)
        .send()
        .await
        .map_err(|e| anyhow!("Движок перестал отвечать: {e} {}", llamacpp::failure_reason(&server.log)))?;
    let status = response.status();
    let bytes = response.bytes().await?;
    if !status.is_success() {
        let text = String::from_utf8_lossy(&bytes).chars().take(300).collect::<String>();
        bail!("Движок вернул ошибку {status}: {text}");
    }
    Ok(bytes.to_vec())
}

/// A model that reads past the text or stops short gives itself away by the length of the audio.
fn plausible(samples: usize, chars: usize) -> bool {
    let seconds = samples as f64 / SAMPLE_RATE as f64;
    seconds <= 6.0 + chars as f64 * 0.2 && seconds >= chars as f64 * 0.03
}

pub(crate) async fn narrate_chunk(
    state: &Arc<AppState>,
    server: &Server,
    text: &str,
    language: &str,
    voice: &Voice,
) -> Result<Vec<i16>> {
    let chars = text.chars().count();
    let mut last = Vec::new();
    for attempt in 0..3 {
        let body = serde_json::json!({
            "input": text, "lang": language, "seed": SEED + attempt, "n_predict": MAX_FRAMES,
            "response_format": "wav", "speaker_ref_b64": voice.wav_b64, "speaker_ref_text": voice.text,
        });
        last = wav_samples(&request(state, server, &body).await?)?;
        if plausible(last.len(), chars) {
            break;
        }
        tracing::warn!("VCA: {chars} characters came out as {} samples, reading the chunk again", last.len());
    }
    if last.is_empty() {
        bail!("Движок вернул пустую запись");
    }
    Ok(last)
}

fn from_le(bytes: &[u8]) -> Vec<i16> {
    bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
}

/// 16-bit mono PCM at 24 kHz out of the engine's WAV.
fn wav_samples(wav: &[u8]) -> Result<Vec<i16>> {
    if wav.len() < 12 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        bail!("Движок вернул не WAV");
    }
    let mut at = 12;
    let mut format_ok = false;
    while at + 8 <= wav.len() {
        let size = u32::from_le_bytes(wav[at + 4..at + 8].try_into()?) as usize;
        let body = &wav[at + 8..wav.len().min((at + 8).saturating_add(size))];
        match &wav[at..at + 4] {
            b"fmt " if body.len() >= 16 => {
                format_ok = u16::from_le_bytes([body[0], body[1]]) == 1
                    && u16::from_le_bytes([body[2], body[3]]) == 1
                    && u32::from_le_bytes(body[4..8].try_into()?) == SAMPLE_RATE
                    && u16::from_le_bytes([body[14], body[15]]) == 16;
            }
            b"data" => {
                if !format_ok {
                    bail!("Неожиданный формат звука от движка");
                }
                return Ok(from_le(body));
            }
            _ => {}
        }
        at = (at + 8).saturating_add(size + (size & 1));
    }
    bail!("В записи движка нет звука")
}

// ---- Opus ----

struct Encoder(*mut unsafe_libopus::OpusEncoder);

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: the pointer came from opus_encoder_create and is destroyed exactly once.
        unsafe { unsafe_libopus::opus_encoder_destroy(self.0) }
    }
}

/// Ogg Opus (RFC 7845): 20 ms mono frames, granule positions in 48 kHz units.
pub fn encode_opus(pcm: &[i16]) -> Result<Vec<u8>> {
    use ogg::writing::{PacketWriteEndInfo, PacketWriter};
    use unsafe_libopus::{varargs, OPUS_APPLICATION_AUDIO, OPUS_GET_LOOKAHEAD_REQUEST, OPUS_SET_BITRATE_REQUEST};
    const FRAME: usize = SAMPLE_RATE as usize / 50;

    let mut status = 0i32;
    // SAFETY: the arguments are valid for opus_encoder_create and `status` outlives the call.
    let raw = unsafe { unsafe_libopus::opus_encoder_create(SAMPLE_RATE as i32, 1, OPUS_APPLICATION_AUDIO, &mut status) };
    if raw.is_null() || status != 0 {
        bail!("Не удалось запустить кодировщик Opus ({status})");
    }
    let encoder = Encoder(raw);
    let mut lookahead = 0i32;
    // SAFETY: each request is given the argument type it reads.
    unsafe {
        unsafe_libopus::opus_encoder_ctl_impl(encoder.0, OPUS_SET_BITRATE_REQUEST, varargs!(OPUS_BITRATE));
        unsafe_libopus::opus_encoder_ctl_impl(encoder.0, OPUS_GET_LOOKAHEAD_REQUEST, varargs!(&mut lookahead));
    }
    let pre_skip = lookahead.max(0) as u64 * 2;

    // The encoder delays its input by `lookahead`, so that much silence has to follow to flush the end.
    let mut input = pcm.to_vec();
    input.resize(pcm.len() + lookahead.max(0) as usize, 0);
    input.resize(input.len().div_ceil(FRAME).max(1) * FRAME, 0);

    let mut out = Vec::new();
    {
        let mut writer = PacketWriter::new(&mut out);
        let serial = 0x5645_5452;
        let mut head = b"OpusHead".to_vec();
        head.extend_from_slice(&[1, 1]);
        head.extend_from_slice(&(pre_skip as u16).to_le_bytes());
        head.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
        head.extend_from_slice(&[0, 0, 0]);
        writer.write_packet(head, serial, PacketWriteEndInfo::EndPage, 0)?;
        let mut tags = b"OpusTags".to_vec();
        tags.extend_from_slice(&5u32.to_le_bytes());
        tags.extend_from_slice(b"vetro");
        tags.extend_from_slice(&0u32.to_le_bytes());
        writer.write_packet(tags, serial, PacketWriteEndInfo::EndPage, 0)?;

        let frames = input.len() / FRAME;
        let mut packet = [0u8; 4000];
        for (index, frame) in input.chunks_exact(FRAME).enumerate() {
            // SAFETY: `frame` holds FRAME samples and `packet` is as large as the length passed.
            let length = unsafe {
                unsafe_libopus::opus_encode(
                    encoder.0,
                    frame.as_ptr(),
                    FRAME as i32,
                    packet.as_mut_ptr(),
                    packet.len() as i32,
                )
            };
            if length < 0 {
                bail!("Ошибка кодирования Opus ({length})");
            }
            let last = index + 1 == frames;
            // The last granule position cuts the padding off.
            let granule = if last { pre_skip + pcm.len() as u64 * 2 } else { (index as u64 + 1) * FRAME as u64 * 2 };
            let end = if last {
                PacketWriteEndInfo::EndStream
            } else if (index + 1) % 50 == 0 {
                PacketWriteEndInfo::EndPage
            } else {
                PacketWriteEndInfo::NormalPacket
            };
            writer.write_packet(packet[..length as usize].to_vec(), serial, end, granule)?;
        }
    }
    Ok(out)
}

/// The other way round, for the PC app: its sound system plays WAV only.
pub fn decode_opus(file: &[u8]) -> Result<Vec<i16>> {
    decode_within(file, MAX_DECODED)
}

/// Half an hour, more than any show lasts. A small file can unpack into gigabytes of silence.
const MAX_DECODED: usize = SAMPLE_RATE as usize * 30 * 60;

fn decode_within(file: &[u8], limit: usize) -> Result<Vec<i16>> {
    struct Decoder(*mut unsafe_libopus::OpusDecoder);
    impl Drop for Decoder {
        fn drop(&mut self) {
            // SAFETY: created by opus_decoder_create below and destroyed only here.
            unsafe { unsafe_libopus::opus_decoder_destroy(self.0) }
        }
    }
    let mut reader = ogg::reading::PacketReader::new(std::io::Cursor::new(file));
    let head = reader.read_packet_expected()?;
    if head.data.len() < 19 || !head.data.starts_with(b"OpusHead") || head.data[9] != 1 {
        bail!("Это не запись Vetro Mind");
    }
    let skip = u16::from_le_bytes([head.data[10], head.data[11]]) as usize / 2;
    reader.read_packet_expected()?;
    let mut status = 0;
    // SAFETY: valid rate and channel count; the result is checked.
    let decoder = Decoder(unsafe { unsafe_libopus::opus_decoder_create(SAMPLE_RATE as i32, 1, &mut status) });
    if decoder.0.is_null() || status != 0 {
        bail!("opus_decoder_create: {status}");
    }
    let mut pcm = Vec::new();
    let mut end = 0usize;
    // 120 ms, the longest packet Opus allows.
    let mut frame = [0i16; SAMPLE_RATE as usize * 12 / 100];
    while let Some(packet) = reader.read_packet()? {
        end = packet.absgp_page() as usize / 2;
        // SAFETY: the buffers outlive the call and their sizes are passed along.
        let samples = unsafe {
            unsafe_libopus::opus_decode(decoder.0, packet.data.as_ptr(), packet.data.len() as i32, frame.as_mut_ptr(), frame.len() as i32, 0)
        };
        if samples < 0 {
            bail!("opus_decode: {samples}");
        }
        if pcm.len() + samples as usize > limit {
            bail!("Запись слишком длинная");
        }
        pcm.extend_from_slice(&frame[..samples as usize]);
    }
    // The last granule position says where the padding starts.
    pcm.truncate(end.max(skip));
    Ok(pcm.split_off(skip.min(pcm.len())))
}

pub(crate) fn wav_file(pcm: &[i16]) -> Vec<u8> {
    let bytes = pcm.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&[1, 0, 1, 0]);
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&[2, 0, 16, 0]);
    out.extend_from_slice(b"data");
    out.extend_from_slice(&bytes.to_le_bytes());
    out.extend(pcm.iter().flat_map(|s| s.to_le_bytes()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(language: &str, text: &str) -> Book {
        Book {
            work_id: "work".into(),
            title: "Книга".into(),
            language: language.into(),
            chapters: vec![BookChapter { title: "1".into(), chunks: vec![text.into()] }],
        }
    }

    #[test]
    fn only_russian_and_english_in_their_own_script() {
        assert!(check(&book("ru", "Привет, мир.")).is_ok());
        assert!(check(&book("en", "Hello, world.")).is_ok());
        assert!(check(&book("es", "Hola, mundo.")).is_err());
        assert!(check(&book("ru", "Hello, world.")).is_err());
        assert!(check(&book("en", "Привет, мир.")).is_err());
        assert!(check(&book("ru", &"а".repeat(MAX_CHUNK_CHARS + 1))).is_err());
    }

    #[test]
    fn a_book_sent_twice_is_one_job_and_a_failed_one_runs_again() {
        let data = tempfile::tempdir().unwrap();
        let first = create(data.path(), &book("ru", "Привет.")).unwrap();
        assert_eq!(create(data.path(), &book("ru", "Привет.")).unwrap().id, first.id);
        assert_ne!(create(data.path(), &book("ru", "Пока.")).unwrap().id, first.id);
        update(data.path(), &first.id, |j| j.stage = Stage::Failed).unwrap();
        assert_eq!(create(data.path(), &book("ru", "Привет.")).unwrap().stage, Stage::Queued);
        assert!(job_dir(data.path(), "../../etc").is_none());
    }

    #[test]
    fn estimate_follows_the_measured_speed() {
        let data = tempfile::tempdir().unwrap();
        let job = create(data.path(), &book("ru", "Привет, мир.")).unwrap();
        assert_eq!(job.eta_seconds(), None);
        let job = update(data.path(), &job.id, |j| {
            j.total_chars = 1000;
            j.done_chars = 200;
            j.spent_chars = 200;
            j.spent_ms = 40_000;
        })
        .unwrap();
        assert_eq!(job.eta_seconds(), Some(160));
    }

    #[test]
    fn video_memory_picks_the_quant() {
        assert_eq!(tier(7000).label, "bf16");
        assert_eq!(tier(5000).label, "Q8_0");
        assert_eq!(tier(3700).label, "Q4_K_M");
        assert!(tier(3700).gpu);
        assert!(!tier(1000).gpu);
    }

    #[test]
    fn opus_file_keeps_the_length_of_the_recording() {
        let pcm: Vec<i16> = (0..SAMPLE_RATE * 3).map(|i| ((i as f32 * 0.06).sin() * 8000.0) as i16).collect();
        let file = encode_opus(&pcm).unwrap();
        assert!(file.starts_with(b"OggS"));
        assert!(file.len() < pcm.len() / 2, "compressed: {}", file.len());

        let mut reader = ogg::reading::PacketReader::new(std::io::Cursor::new(&file));
        let head = reader.read_packet_expected().unwrap();
        assert!(head.data.starts_with(b"OpusHead"));
        let pre_skip = u16::from_le_bytes([head.data[10], head.data[11]]) as u64;
        let mut end = 0;
        while let Some(packet) = reader.read_packet().unwrap() {
            end = packet.absgp_page();
        }
        assert_eq!(end - pre_skip, pcm.len() as u64 * 2);

        // The packets decode back to sound.
        let mut reader = ogg::reading::PacketReader::new(std::io::Cursor::new(&file));
        reader.read_packet_expected().unwrap();
        reader.read_packet_expected().unwrap();
        let first = reader.read_packet_expected().unwrap();
        let mut status = 0;
        // SAFETY: valid arguments; the decoder is destroyed below.
        unsafe {
            let decoder = unsafe_libopus::opus_decoder_create(SAMPLE_RATE as i32, 1, &mut status);
            let mut out = [0i16; 480];
            let samples = unsafe_libopus::opus_decode(
                decoder,
                first.data.as_ptr(),
                first.data.len() as i32,
                out.as_mut_ptr(),
                480,
                0,
            );
            unsafe_libopus::opus_decoder_destroy(decoder);
            assert_eq!(samples, 480);
        }
    }

    #[test]
    fn opus_comes_back_as_the_same_sound() {
        let pcm: Vec<i16> = (0..SAMPLE_RATE * 2).map(|i| ((i as f32 * 0.06).sin() * 8000.0) as i16).collect();
        let back = decode_opus(&encode_opus(&pcm).unwrap()).unwrap();
        assert_eq!(back.len(), pcm.len());
        let (mut same, mut all) = (0f64, 0f64);
        for (a, b) in pcm.iter().zip(&back).skip(2400) {
            same += f64::from(*a) * f64::from(*b);
            all += f64::from(*a) * f64::from(*a);
        }
        assert!(same / all > 0.9, "aligned with the original: {}", same / all);
        assert_eq!(wav_samples(&wav_file(&pcm)).unwrap(), pcm);
        assert!(decode_opus(b"nonsense").is_err());
        assert!(decode_within(&encode_opus(&pcm).unwrap(), pcm.len() / 2).is_err(), "a recording over the limit");
    }

    /// The request a phone would make through the tunnel: a remote peer, so only its token speaks for it.
    async fn status_of(state: &Arc<AppState>, method: &str, path: &str, token: &str) -> u16 {
        use tower::ServiceExt;
        let mut request = axum::http::Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {token}"))
            .body(axum::body::Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(axum::extract::ConnectInfo(std::net::SocketAddr::from(([192, 0, 2, 7], 5000))));
        crate::api::build_router(state.clone()).oneshot(request).await.unwrap().status().as_u16()
    }

    fn pair(state: &Arc<AppState>, scopes: &[&str]) -> String {
        let (token, hash) = crate::pairing::PairingManager::new_access_token();
        let client = crate::db::PairedClientRecord {
            id: uuid::Uuid::new_v4().to_string(),
            app_name: "phone".into(),
            device_name: "phone".into(),
            public_key_b64: String::new(),
            scopes: scopes.iter().map(|s| s.to_string()).collect(),
            created_at_ms: 0,
            last_seen_ms: 0,
            revoked: false,
        };
        state.db.insert_paired_client(&client).unwrap();
        state.db.set_client_token_hash(&client.id, &hash).unwrap();
        token
    }

    #[tokio::test]
    async fn a_narration_phone_reaches_narration_and_nothing_else() {
        let (_dir, state) = crate::remote::tests::test_state();
        let phone = pair(&state, &[SCOPE]);
        assert_eq!(status_of(&state, "GET", "/api/v1/vca/jobs", &phone).await, 200);
        assert_eq!(status_of(&state, "GET", "/api/v1/hardware", &phone).await, 403);
        assert_eq!(status_of(&state, "GET", "/api/v1/pairing/clients", &phone).await, 403);
        // A phone paired the ordinary way keeps everything it had.
        let full = pair(&state, &["inference:chat", "models:read"]);
        assert_eq!(status_of(&state, "GET", "/api/v1/hardware", &full).await, 200);
    }

    /// Real engine, real model. Needs VETRO_VCA_MODEL, VETRO_VCA_MMPROJ and VETRO_VCA_SERVER; VETRO_VCA_OUT, if
    /// given, receives the narrated chapter.
    #[tokio::test]
    #[ignore = "needs a model on disk"]
    async fn narrates_a_real_book() {
        let (_dir, state) = crate::remote::tests::test_state();
        state.hardware.write().unwrap().gpus = vec![crate::hardware::GpuInfo {
            index: 0,
            name: "test GPU".into(),
            vendor: "nvidia".into(),
            vram_total_mb: 8192,
            vram_used_mb: 0,
            vram_free_mb: 7000,
            temperature_c: None,
            utilization_percent: None,
            driver_version: None,
            accelerators: Vec::new(),
        }];
        assert!(local_override("VETRO_VCA_MODEL").is_some(), "VETRO_VCA_MODEL is not a file");
        let mut wanted = book("ru", "Был холодный апрельский день, и часы пробили тринадцать. Он быстро вошёл в подъезд.");
        wanted.chapters[0]
            .chunks
            .push("Лестница пахла сыростью и старой краской. На площадке второго этажа горела одна лампа.".into());
        let job = create(&state.paths.data_dir, &wanted).unwrap();
        let started = Instant::now();
        narrate(&state, &job, Default::default()).await.unwrap();

        let dir = job_dir(&state.paths.data_dir, &job.id).unwrap();
        let done = read_job(&dir).unwrap();
        assert_eq!(done.stage, Stage::Done);
        let chapter = dir.join("chapters").join("0.opus");
        println!(
            "{} characters -> {} ms of audio, {} bytes, {:?} in all, {} ms of synthesis",
            done.total_chars,
            done.chapters[0].duration_ms,
            done.chapters[0].bytes,
            started.elapsed(),
            done.spent_ms,
        );
        if let Some(out) = std::env::var_os("VETRO_VCA_OUT") {
            std::fs::copy(chapter, out).unwrap();
        }
    }

    #[test]
    fn reads_the_engine_wav() {
        let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&[1, 0, 1, 0]);
        wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
        wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
        wav.extend_from_slice(&[2, 0, 16, 0]);
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&4u32.to_le_bytes());
        wav.extend_from_slice(&[1, 0, 255, 255]);
        assert_eq!(wav_samples(&wav).unwrap(), vec![1, -1]);
        assert!(wav_samples(b"nonsense").is_err());
    }
}
