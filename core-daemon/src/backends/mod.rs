pub mod install;
pub mod diffusion;
pub mod llamacpp;
pub mod localai;
pub mod magnitude;
pub(crate) mod guard;
pub mod polystrata;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use crate::advisor::HardwareAdvice;
use crate::db::ModelRecord;
use crate::scheduler::{JobError, Scheduler, Source, Ticket};
use anyhow::{anyhow, bail, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use tokio::process::Child;
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackendStatus {
    pub id: String,
    pub display_name: String,
    pub available: bool,
    pub version: Option<String>,
    pub binary_path: Option<String>,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunningModelInfo {
    pub model_id: String,
    pub model_name: String,
    pub backend: String,
    pub port: u16,
    pub endpoint_url: String,
    pub status: String, // "starting" | "ready" | "error"
    pub gpu_layers: i32,
    pub context_length: u32,
    pub started_at_ms: i64,
    pub last_used_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessagePayload {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatCompletionRequest {
    pub model: String,
    pub messages: Vec<ChatMessagePayload>,
    #[serde(default)]
    pub stream: bool,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub top_p: Option<f32>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub seed: Option<i64>,
    #[serde(default)]
    pub chat_id: Option<String>,
}

/// The engine chosen for one model in place of llama.cpp.
pub enum Chosen {
    /// With its prepared run configuration.
    PolyStrata(PathBuf),
    /// With the context to load the model with.
    Magnitude(u32),
}

struct ActiveProcess {
    /// The name Magnitude gave the model: requests must use it.
    /// The name Magnitude gave the model, and the effort "Auto" stands for with it.
    magnitude: Option<(String, &'static str)>,
    remote: Option<(Client, i64)>,
    info: RunningModelInfo,
    child: Option<Child>,
    last_used: Arc<AtomicI64>,
}

/// Stops a server together with the engine process it started itself.
async fn end(child: &mut Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        let _ = tokio::process::Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).creation_flags(0x08000000).output().await;
    }
    let _ = child.kill().await;
}

pub struct BackendManager {
    client: Client,
    engines: std::path::PathBuf,
    active: Arc<Mutex<HashMap<String, ActiveProcess>>>,
    next_port: Arc<Mutex<u16>>,
    pub scheduler: Scheduler,
    pub lifecycle: Mutex<()>,
}

impl BackendManager {
    pub fn new(client: Client, engines: std::path::PathBuf) -> Self {
        Self {
            client,
            engines,
            scheduler: Scheduler::default(),
            lifecycle: Mutex::new(()),
            active: Arc::new(Mutex::new(HashMap::new())),
            next_port: Arc::new(Mutex::new(11500)),
        }
    }

    pub fn detect_backends(&self) -> Vec<BackendStatus> {
        vec![
            llamacpp::detect_llama_cpp(&self.engines),
            localai::detect_localai(),
        ]
    }

    pub async fn list_running(&self) -> Vec<RunningModelInfo> {
        let mut map = self.active.lock().await;
        // Проверяем, не завершился ли дочерний процесс
        let mut dead = Vec::new();
        for (id, proc) in map.iter_mut() {
            proc.info.last_used_ms = proc.last_used.load(Ordering::Acquire);
            if let Some(ref mut child) = proc.child {
                if let Ok(Some(_)) = child.try_wait() {
                    dead.push(id.clone());
                }
            }
        }
        for id in dead {
            map.remove(&id);
        }
        map.values().map(|p| p.info.clone()).collect()
    }

    pub async fn get_running(&self, model_id: &str) -> Option<RunningModelInfo> {
        let mut map = self.active.lock().await;
        if let Some(proc) = map.get_mut(model_id) {
            if let Some(child) = &mut proc.child {
                if let Ok(Some(_)) = child.try_wait() {
                    map.remove(model_id);
                    return None;
                }
            }
            proc.info.last_used_ms = proc.last_used.load(Ordering::Acquire);
            return Some(proc.info.clone());
        }
        None
    }

    pub async fn start_model(
        &self,
        model: &ModelRecord,
        advice: &HardwareAdvice,
        server: Option<PathBuf>,
        companions: &[crate::launch::Sidecar],
        chosen: Option<Chosen>,
    ) -> Result<RunningModelInfo> {
        if !model.verified {
            bail!("Запрещён запуск непроверенной или неполной модели (док. 04, раздел 1).");
        }
        if let Some(existing) = self.get_running(&model.id).await {
            return Ok(existing);
        }

        let port = {
            let mut p = self.next_port.lock().await;
            let assigned = *p;
            *p = if *p >= 11599 { 11500 } else { *p + 1 };
            assigned
        };

        let engine = match chosen {
            Some(Chosen::PolyStrata(_)) => polystrata::ID,
            Some(Chosen::Magnitude(_)) => magnitude::ID,
            None if model.format == "gguf" || advice.recommended_engine == "llama_cpp" => "llama_cpp",
            None => "localai",
        };
        let mut served = None;

        // Requests the server decodes at once and the context of each; the scheduler admits as many.
        let mut slots = (1u32, advice.recommended_context);
        let (child, endpoint_url) = match engine {
            "llama_cpp" => {
                let bin = match server {
                    Some(bin) => bin,
                    None if model.format == "gguf" => {
                        install::ensure_installed(
                            &self.client,
                            &self.engines,
                            if advice.recommended_gpu_layers != 0 { install::Variant::Gpu } else { install::Variant::Cpu },
                            |_| {},
                        )
                        .await?
                    }
                    None => bail!("Для этой модели нужен совместимый движок"),
                };
                let kv_dir = self
                    .engines
                    .parent()
                    .unwrap_or(&self.engines)
                    .join("kv_snapshots");
                let mut current_bin = bin;
                let mut fallbacks = 0u8;
                loop {
                    let caps = crate::launch::probe_caps(&current_bin);
                    let plan = crate::launch::plan(Path::new(&model.local_path), advice, caps, companions);
                    let log = kv_dir.with_file_name("logs").join(format!("llama-{port}.log"));
                    slots = (plan.slots, plan.slot_context);
                    for note in &plan.notes {
                        tracing::info!(model = %model.display_name, "{note}");
                    }
                    let spawn_res = llamacpp::spawn_llama_server(
                        &current_bin,
                        &model.local_path,
                        port,
                        advice.recommended_gpu_layers,
                        // llama-server divides the context between its slots.
                        plan.slots * plan.slot_context,
                        advice.recommended_threads,
                        Some(&kv_dir),
                        &plan.extra_args,
                        &log,
                    );
                    let mut child = match spawn_res {
                        Ok(child) => child,
                        Err(e) => {
                            if fallbacks < 2 && crate::runtime_updates::reject(&current_bin) {
                                if let Some(prev) = crate::runtime_updates::fallback_for(&current_bin) {
                                    tracing::warn!(
                                        failed = %current_bin.display(),
                                        fallback = %prev.display(),
                                        "Managed llama-server failed to spawn; rolling back to previous build"
                                    );
                                    current_bin = prev;
                                    fallbacks += 1;
                                    continue;
                                }
                            }
                            return Err(e);
                        }
                    };
                    guard::tie(&child);
                    let url = format!("http://127.0.0.1:{port}");
                    // A model larger than free memory is read from disk, which can take minutes.
                    match llamacpp::wait_until_ready(&self.client, &url, &mut child, 600).await {
                        Ok(()) => break (Some(child), url),
                        Err(e) => {
                            let exited = child.try_wait().ok().flatten().is_some()
                                || e.to_string().contains("остановился при запуске");
                            end(&mut child).await;
                            let rolled_back = crate::runtime_updates::reject(&current_bin);
                            if exited && rolled_back && fallbacks < 2 {
                                if let Some(prev) = crate::runtime_updates::fallback_for(&current_bin) {
                                    tracing::warn!(
                                        failed = %current_bin.display(),
                                        fallback = %prev.display(),
                                        "Managed llama-server exited during startup; rolling back to previous build"
                                    );
                                    current_bin = prev;
                                    fallbacks += 1;
                                    continue;
                                }
                            }
                            let reason = llamacpp::failure_reason(&log);
                            bail!("{e}{}", if reason.is_empty() { String::new() } else { format!(" Причина из журнала: {reason}") });
                        }
                    }
                }
            }
            magnitude::ID => {
                let context = match chosen { Some(Chosen::Magnitude(context)) => context, _ => magnitude::CONTEXT };
                slots = (1, context);
                let folder = magnitude::model_folder(&self.engines, model)?;
                let log = self.engines.with_file_name("logs").join("magnitude.log");
                let mut child = magnitude::spawn_server(&self.engines, &folder, &log)?;
                guard::tie(&child);
                // Measuring the disk leaves a 256 MB file in the folder the server was pointed at.
                let probe = folder.join(".storage-probe");
                let ours = !probe.exists();
                let clean = || if ours { let _ = std::fs::remove_file(&probe); };
                match magnitude::load(&self.client, &self.engines, &mut child, &folder, model.size_bytes as u64, context).await {
                    Ok(name) => served = Some((name, magnitude::auto_effort(Path::new(&model.local_path)))),
                    Err(e) => {
                        end(&mut child).await;
                        clean();
                        bail!("{e} Для этой модели можно выбрать llama.cpp в её карточке.");
                    }
                }
                clean();
                (Some(child), format!("http://127.0.0.1:{}/inference", magnitude::PORT))
            }
            polystrata::ID => {
                let config = match &chosen { Some(Chosen::PolyStrata(config)) => config.as_path(), _ => Path::new("") };
                let log = self.engines.with_file_name("logs").join(format!("polystrata-{port}.log"));
                let mut child = polystrata::spawn_server(&self.engines, config, port, &log)?;
                guard::tie(&child);
                let url = format!("http://127.0.0.1:{port}");
                if let Err(e) = polystrata::wait_until_loaded(&self.client, &url, &mut child, 900).await {
                    end(&mut child).await;
                    let reason = llamacpp::failure_reason(&log);
                    bail!("{e}{} Для этой модели можно выбрать llama.cpp в её карточке.", if reason.is_empty() { String::new() } else { format!(" Причина из журнала: {reason}.") });
                }
                (Some(child), url)
            }
            "localai" => {
                let url = localai::resolve_or_spawn_localai(port)?;
                (None, url)
            }
            other => bail!("Неизвестный движок: {other}"),
        };

        let now = chrono::Utc::now().timestamp_millis();
        let info = RunningModelInfo {
            model_id: model.id.clone(),
            model_name: model.display_name.clone(),
            backend: engine.to_string(),
            port,
            endpoint_url,
            status: "ready".to_string(),
            // PolyStrata and Magnitude split a model between the card and RAM themselves.
            gpu_layers: if chosen.is_some() { -1 } else { advice.recommended_gpu_layers },
            context_length: match &chosen {
                Some(Chosen::PolyStrata(config)) => polystrata::context_of(config),
                _ => slots.1,
            },
            started_at_ms: now,
            last_used_ms: now,
        };
        self.scheduler.set_slots(&model.id, slots.0);

        self.active.lock().await.insert(
            model.id.clone(),
            ActiveProcess {
                magnitude: served,
                remote: None,
                info: info.clone(),
                last_used: Arc::new(AtomicI64::new(now)),
                child,
            },
        );
        Ok(info)
    }

    pub async fn attach_cloud(
        &self,
        id: String,
        s: &crate::db::CloudSessionRecord,
        client: Client,
        url: String,
    ) {
        let info = RunningModelInfo {
            model_id: id.clone(),
            model_name: s.model_id.clone(),
            backend: s.provider.clone(),
            port: 0,
            endpoint_url: url,
            status: "ready".into(),
            gpu_layers: -1,
            context_length: 8192,
            started_at_ms: s.started_at_ms,
            last_used_ms: s.last_activity_ms,
        };
        self.active.lock().await.insert(
            id,
            ActiveProcess {
                magnitude: None,
                info,
                child: None,
                remote: Some((client, s.expires_at_ms)),
                last_used: Arc::new(AtomicI64::new(s.last_activity_ms)),
            },
        );
    }

    pub async fn extend_cloud(&self, id: &str, end: i64) {
        if let Some((_, expiry)) = self
            .active
            .lock()
            .await
            .get_mut(id)
            .and_then(|p| p.remote.as_mut())
        {
            *expiry = end;
        }
    }

    pub async fn detach_cloud(&self, id: &str) {
        let mut map = self.active.lock().await;
        map.remove(id);
        for job in self
            .scheduler
            .snapshot()
            .jobs
            .into_iter()
            .filter(|j| j.model_id == id)
        {
            self.scheduler.cancel(&job.id);
        }
    }

    pub async fn stop_model(&self, model_id: &str) -> Result<bool> {
        let removed = {
            let mut map = self.active.lock().await;
            if map.get(model_id).is_some_and(|p| p.remote.is_some()) {
                bail!("Завершите аренду в разделе Cloud GPU")
            }
            if self.scheduler.busy(model_id) {
                return Err(JobError::Busy.into());
            }
            map.remove(model_id)
        };
        if let Some(mut proc) = removed {
            if let Some(ref mut child) = proc.child {
                end(child).await;
            }
            return Ok(true);
        }
        Ok(false)
    }

    pub async fn stop_all(&self) {
        let mut map = self.active.lock().await;
        for (_, mut proc) in map.drain() {
            if let Some(ref mut child) = proc.child {
                end(child).await;
            }
        }
    }

    pub async fn unload_idle_models(&self, idle_minutes: u32) -> usize {
        if idle_minutes == 0 {
            return 0;
        }
        let cutoff = chrono::Utc::now().timestamp_millis() - i64::from(idle_minutes) * 60_000;
        self.unload_where(|_, p| p.last_used.load(Ordering::Acquire) < cutoff).await.len()
    }

    /// Frees the memory of every local model that is not working now, except the one about to start.
    pub async fn unload_others(&self, keep: &str) -> Vec<String> {
        self.unload_where(|id, _| id != keep).await
    }

    /// The same for one model.
    pub async fn unload_only(&self, model_id: &str) -> Vec<String> {
        self.unload_where(|id, _| id == model_id).await
    }

    pub async fn holds_memory(&self) -> bool {
        self.active.lock().await.values().any(|p| p.remote.is_none())
    }

    async fn unload_where(&self, wanted: impl Fn(&str, &ActiveProcess) -> bool) -> Vec<String> {
        let removed = {
            let mut map = self.active.lock().await;
            let ids: Vec<_> = map
                .iter()
                .filter(|(id, p)| {
                    p.remote.is_none()
                        && !self.scheduler.busy(id)
                        && wanted(id, p)
                })
                .map(|(id, _)| id.clone())
                .collect();
            ids.into_iter()
                .filter_map(|id| map.remove(&id))
                .collect::<Vec<_>>()
        };
        let mut gone = Vec::with_capacity(removed.len());
        for mut proc in removed {
            if let Some(child) = &mut proc.child {
                end(child).await;
            }
            tracing::info!(model_id = %proc.info.model_id, "Auto-unloaded idle model");
            gone.push(proc.info.model_id);
        }
        gone
    }

    /// The llama-server build to use. An explicit choice wins, then a CUDA build the user installed, then
    /// whatever llama.cpp is on this machine.
    pub fn pick_server(&self, choice: &str, driver: Option<&str>) -> Option<(PathBuf, &'static str)> {
        let cuda = || install::Variant::cuda_for(driver).and_then(|v| install::installed(&self.engines, v)).map(|p| (p, "cuda"));
        let standard = || {
            llamacpp::find_llama_server_binary()
                .or_else(|| install::installed(&self.engines, install::Variant::Gpu))
                .or_else(|| install::installed(&self.engines, install::Variant::Cpu))
                .map(|p| (p, "standard"))
        };
        if choice == "standard" { standard() } else { cuda().or_else(standard) }
    }

    pub fn engines_dir(&self) -> &Path {
        &self.engines
    }

    /// A chat request passed as is, with tools, progress and timing fields the typed request does not have.
    pub async fn forward_raw(&self, model_id: &str, body: serde_json::Value) -> Result<(reqwest::Response, Ticket)> {
        self.request(model_id, body, Source::Chat).await
    }

    async fn request(
        &self,
        model_id: &str,
        mut body: serde_json::Value,
        source: Source,
    ) -> Result<(reqwest::Response, Ticket)> {
        // Register under the same lock used by stop and auto-unload.
        let (url, client, served_model, magnitude_model, mut ticket) = {
            let map = self.active.lock().await;
            let proc = map
                .get(model_id)
                .ok_or_else(|| anyhow!("Модель '{model_id}' не запущена"))?;
            let client = if let Some((client, expiry)) = &proc.remote {
                if chrono::Utc::now().timestamp_millis() >= *expiry {
                    bail!("Лимит аренды исчерпан")
                }
                client.clone()
            } else {
                self.client.clone()
            };
            let ticket = self
                .scheduler
                .submit(model_id, source, proc.last_used.clone())?;
            (
                format!("{}/v1/chat/completions", proc.info.endpoint_url),
                client,
                (proc.info.backend == "tpu").then(|| proc.info.model_name.clone()),
                proc.magnitude.clone(),
                ticket,
            )
        };
        ticket.wait().await?;
        if crate::cloud::cloud_model(model_id) {
            let map = self.active.lock().await;
            let expiry = map
                .get(model_id)
                .and_then(|p| p.remote.as_ref())
                .map(|(_, end)| *end);
            if !expiry.is_some_and(|end| end > chrono::Utc::now().timestamp_millis()) {
                bail!("Аренда завершилась во время ожидания");
            }
        }
        crate::media::inline_images(&mut body);
        if let Some((name, auto_effort)) = &magnitude_model {
            magnitude::adapt(&mut body, name, auto_effort);
        }
        let request = if let Some(model) = served_model {
            body["model"] = model.into();
            if let Some(fields) = body.as_object_mut() {
                let local_only = ["chat_id", "timings_per_token", "return_progress", "chat_template_kwargs"];
                fields.retain(|name, v| !local_only.contains(&name.as_str()) && !v.is_null());
            }
            client.post(url).json(&body)
        } else {
            client.post(url).json(&body)
        };
        let response = tokio::select! {
            biased;
            err = ticket.cancelled() => return Err(err.into()),
            result = request.send() => result?,
        };
        Ok((response, ticket))
    }

    pub async fn complete_once(
        &self,
        model_id: &str,
        req: &ChatCompletionRequest,
    ) -> Result<String> {
        let mut body = req.clone();
        body.stream = false;
        let (resp, mut ticket) = self.request(model_id, serde_json::to_value(&body)?, Source::Pipeline).await?;
        let status = resp.status();
        let data = tokio::select! {
            biased;
            err = ticket.cancelled() => return Err(err.into()),
            result = resp.bytes() => result?,
        };
        if !status.is_success() {
            bail!(
                "Ошибка инференса ({status}): {}",
                String::from_utf8_lossy(&data)
            );
        }
        let json: serde_json::Value = serde_json::from_slice(&data)?;
        Ok(json["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .to_string())
    }

    pub async fn forward_chat_request(
        &self,
        model_id: &str,
        req: &ChatCompletionRequest,
    ) -> Result<(reqwest::Response, Ticket)> {
        self.request(model_id, serde_json::to_value(req)?, Source::Chat).await
    }
}
