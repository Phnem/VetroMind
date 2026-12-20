use super::*;
use crate::{backends::diffusion, db::ModelRecord, scheduler::Source};
use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::Bytes;
use image::{GenericImageView, ImageFormat};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, VecDeque},
    io::Cursor,
    sync::atomic::{AtomicI64, Ordering},
    time::Duration,
};
use tokio::task::AbortHandle;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub cfg: f64,
    pub seed: i64,
    pub cpu: bool,
    pub temperature: f64,
    pub max_tokens: u32,
}
impl Settings {
    pub fn defaults(model: &ModelRecord) -> Self {
        let name = model.display_name.to_lowercase();
        let size = if name.contains("sdxl") || name.contains("sd-xl") {
            1024
        } else {
            512
        };
        Self {
            width: size,
            height: size,
            steps: 20,
            cfg: 7.,
            seed: -1,
            cpu: false,
            temperature: 0.7,
            max_tokens: 1024,
        }
    }
    pub fn merge(&self, patch: Option<&Value>) -> Result<Self> {
        let mut v = serde_json::to_value(self)?;
        if let Some(p) = patch {
            for (k, value) in p.as_object().context("settings must be an object")? {
                v[k] = value.clone();
            }
        }
        let next: Self = serde_json::from_value(v)?;
        ensure!(
            [next.width, next.height]
                .iter()
                .all(|n| (128..=2048).contains(n) && n % 64 == 0),
            "Size must be 128..2048, multiples of 64"
        );
        ensure!(
            (1..=100).contains(&next.steps)
                && (0.0..=30.0).contains(&next.cfg)
                && (-1..=2147483647).contains(&next.seed),
            "Invalid steps, guidance or seed"
        );
        ensure!(
            (0.0..=2.0).contains(&next.temperature) && (1..=8192).contains(&next.max_tokens),
            "Invalid temperature or token budget"
        );
        Ok(next)
    }
}

pub fn encode(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}
enum Output {
    Image { original: Bytes, preview: Bytes },
    Text(String),
}
struct Job {
    id: Uuid,
    model: String,
    settings: Settings,
    status: &'static str,
    abort: Option<AbortHandle>,
    result: Option<Result<Output, String>>,
}
#[derive(Default)]
pub(super) struct Work {
    jobs: VecDeque<Job>,
    pub downloads: HashSet<String>,
}

impl Work {
    pub fn reset(&mut self, st: &AppState) {
        for job in self.jobs.drain(..) {
            if let Some(h) = job.abort {
                h.abort()
            }
        }
        let cancels = st.download_cancels.lock().unwrap();
        for id in self.downloads.drain() {
            if let Some(c) = cancels.get(&id) {
                c.store(true, Ordering::Relaxed)
            }
        }
    }
    fn find(&self, id: Uuid) -> Result<&Job> {
        self.jobs
            .iter()
            .find(|j| j.id == id)
            .context("Unknown or expired job")
    }
    pub fn png(&self, id: Uuid) -> Result<Bytes> {
        match self.find(id)?.result.as_ref() {
            Some(Ok(Output::Image { original, .. })) => Ok(original.clone()),
            _ => Err(anyhow!("PNG not available")),
        }
    }
    pub fn resources(&self) -> Vec<Value> {
        self.jobs.iter().filter(|j|matches!(&j.result,Some(Ok(Output::Image{..})))).map(|j|{
            json!({"uri":format!("vetro://image/{}",j.id),"name":format!("{}.png",j.id),"mimeType":"image/png"})
        }).collect()
    }
    pub fn cancel(&mut self, id: Uuid) -> Result<()> {
        let j = self
            .jobs
            .iter_mut()
            .find(|j| j.id == id)
            .context("Unknown job")?;
        j.abort.take().context("Job already finished")?.abort();
        j.status = "cancelled";
        Ok(())
    }
    pub fn inspect(&self, st: &AppState, id: Uuid, preview: bool) -> Result<Value> {
        let job = self.find(id)?;
        let mut meta =
            json!({"job_id":id,"model_id":job.model,"status":job.status,"settings":job.settings});
        match &job.result {
            Some(Ok(Output::Text(answer))) => meta["text"] = answer.clone().into(),
            Some(Err(error)) => meta["error"] = error.clone().into(),
            Some(Ok(Output::Image {
                original,
                preview: small,
            })) => {
                meta["uri"] = format!("vetro://image/{id}").into();
                meta["bytes"] = original.len().into();
                meta["download_url"] = format!("{}/files/{id}", endpoint(st)).into();
                meta["download_auth"]="Use the same Authorization: Bearer header via a local environment variable. Never append the key to the URL.".into();
                let mut response = text_result(meta);
                if preview {
                    response["content"]
                        .as_array_mut()
                        .unwrap()
                        .push(image_block(small))
                }
                return Ok(response);
            }
            None => {}
        }
        Ok(text_result(meta))
    }
}
pub fn image_block(png: &[u8]) -> Value {
    json!({"type":"image","data":encode(png),"mimeType":"image/png"})
}

fn preview(bytes: Vec<u8>, opts: &Settings) -> Result<Output> {
    let reader = image::ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png);
    ensure!(
        reader.into_dimensions()? == (opts.width, opts.height),
        "Unexpected size from image engine"
    );
    let img = image::load_from_memory_with_format(&bytes, ImageFormat::Png)?;
    let mut out = Cursor::new(Vec::new());
    if img.dimensions().0.max(img.height()) > 512 {
        img.thumbnail(512, 512)
    } else {
        img
    }
    .write_to(&mut out, ImageFormat::Png)?;
    Ok(Output::Image {
        original: bytes.into(),
        preview: out.into_inner().into(),
    })
}

pub fn submit(
    st: &Arc<AppState>,
    owner: &str,
    model: ModelRecord,
    mut opts: Settings,
    image: bool,
    prompt: String,
    negative: String,
) -> Result<Value> {
    let mut work = st.gateway.work.lock().unwrap();
    ensure!(authorized(st, owner), "Key revoked");
    ensure!(
        work.jobs.iter().filter(|j| j.abort.is_some()).count() < 4,
        "Four jobs already queued. Wait or cancel a job."
    );
    while work.jobs.len() >= 12 {
        let i = work
            .jobs
            .iter()
            .position(|j| j.abort.is_none())
            .context("Queue full")?;
        work.jobs.remove(i);
    }
    if image && opts.seed < 0 {
        opts.seed = rand::random::<i32>().unsigned_abs().min(i32::MAX as u32) as i64;
    }
    let id = Uuid::new_v4();
    let state = st.clone();
    let task_settings = opts.clone();
    let model_id = model.id.clone();
    let task = tokio::spawn(async move {
        let st = state;
        let _slot = st.gateway.serial.lock().await;
        {
            let mut work = st.gateway.work.lock().unwrap();
            let Some(j) = work
                .jobs
                .iter_mut()
                .find(|j| j.id == id && j.abort.is_some())
            else {
                return;
            };
            j.status = "running";
        }
        let generation = run(&st, &model, task_settings, image, prompt, negative);
        let result = tokio::time::timeout(Duration::from_secs(1800), generation)
            .await
            .unwrap_or_else(|_| Err(anyhow!("Generation timed out")));
        let mut work = st.gateway.work.lock().unwrap();
        if let Some(j) = work
            .jobs
            .iter_mut()
            .find(|j| j.id == id && j.abort.is_some())
        {
            j.status = if result.is_ok() {
                "completed"
            } else {
                "failed"
            };
            j.result = Some(result.map_err(|e| e.to_string()));
            j.abort = None;
        }
    });
    work.jobs.push_back(Job {
        id,
        model: model_id,
        settings: opts,
        status: "queued",
        abort: Some(task.abort_handle()),
        result: None,
    });
    Ok(json!({"job_id":id,"status":"queued","poll":"job_status"}))
}

async fn run(
    st: &Arc<AppState>,
    model: &ModelRecord,
    opts: Settings,
    image: bool,
    prompt: String,
    negative: String,
) -> Result<Output> {
    if image {
        let mut ticket = st.backends.scheduler.submit(
            &model.id,
            Source::Pipeline,
            Arc::new(AtomicI64::default()),
        )?;
        ticket.wait().await?;
        let args = diffusion::Options {
            width: opts.width,
            height: opts.height,
            steps: opts.steps,
            cfg: opts.cfg as f32,
            seed: opts.seed as u32,
            cpu: opts.cpu,
        };
        let data = tokio::select! {
            e=ticket.cancelled()=>return Err(e.into()),
            res=diffusion::render(st,model,&args,&prompt,&negative)=>res?,
        };
        tokio::task::spawn_blocking(move || preview(data, &opts)).await?
    } else {
        ensure!(
            model.format == "gguf",
            "Local text generation requires GGUF"
        );
        crate::api::launch_model(st, &model.id)
            .await
            .map_err(|(_, msg)| anyhow!(msg))?;
        let body = json!({"model":model.id,"messages":[{"role":"user","content":prompt}],"stream":false,
            "temperature":opts.temperature,"max_tokens":opts.max_tokens});
        let (resp, mut ticket) = st.backends.forward_raw(&model.id, body).await?;
        let value: Value = tokio::select! {
            e=ticket.cancelled()=>return Err(e.into()),
            res=resp.error_for_status()?.json()=>res?,
        };
        Ok(Output::Text(
            value["choices"][0]["message"]["content"]
                .as_str()
                .context("No text from model")?
                .into(),
        ))
    }
}

#[cfg(test)]
#[test]
fn preview_is_smaller_and_original_is_lossless() {
    let mut raw = Cursor::new(Vec::new());
    image::RgbImage::new(768, 384)
        .write_to(&mut raw, ImageFormat::Png)
        .unwrap();
    let opts = Settings {
        width: 768,
        height: 384,
        steps: 4,
        cfg: 1.,
        cpu: false,
        seed: 2,
        max_tokens: 12,
        temperature: 0.5,
    };
    let Output::Image { original, preview } = preview(raw.get_ref().clone(), &opts).unwrap() else {
        panic!()
    };
    assert_eq!(&original[..], raw.get_ref());
    assert_eq!(
        image::load_from_memory(&preview).unwrap().dimensions(),
        (512, 256)
    );
}
