use super::*;
use crate::{
    db::{DownloadRecord, ModelRecord},
    hf,
};
use jobs::Settings;
use std::sync::atomic::Ordering;

pub(super) fn list() -> Vec<Value> {
    let string = json!({"type":"string","minLength":1});
    let task = json!({"type":"string","enum":["text-to-image","text-generation"]});
    let settings = json!({"type":"object","additionalProperties":false,"properties":{
        "width":{"type":"integer","minimum":128,"maximum":2048,"multipleOf":64},
        "height":{"type":"integer","minimum":128,"maximum":2048,"multipleOf":64},
        "cfg":{"type":"number","minimum":0,"maximum":30},
        "steps":{"type":"integer","minimum":1,"maximum":100},
        "seed":{"type":"integer","minimum":-1,"maximum":2147483647,"description":"-1 chooses a fresh seed. Use the returned seed to refine a prompt."},
        "cpu":{"type":"boolean","description":"Force CPU for image generation."},
        "max_tokens":{"type":"integer","minimum":1,"maximum":8192},
        "temperature":{"type":"number","minimum":0,"maximum":2}
    }});
    let tool = |name: &str, description: &str, props: Value, required: &[&str]| {
        json!({"name":name,"description":description,
        "inputSchema":{"type":"object","properties":props,"required":required,"additionalProperties":false}})
    };
    vec![
        tool("list_models","List installed local Vetro models and MCP generation settings.",json!({}),&[]),
        tool("search_models","Search Hugging Face. For images prefer complete SD 1.x or SDXL checkpoints, not LoRAs, split weights or Diffusers folders.",json!({"query":string,"task":task}),&["query"]),
        tool("model_files","Inspect exact downloadable files and memory advice before downloading.",json!({"repo":string}),&["repo"]),
        tool("download_model","Install one verified Hugging Face file in Vetro. May use significant disk and network. Only when requested. Poll download_status.",json!({"repo":string,"filename":string,"task":task}),&["repo","filename","task"]),
        tool("download_status","Track an MCP download. On completion use model_id.",json!({"download_id":string}),&["download_id"]),
        tool("cancel_download","Cancel a download requested with this MCP key.",json!({"download_id":string}),&["download_id"]),
        tool("configure_model","Save per-model MCP generation defaults. Pass an empty settings object with reset=true to restore automatic defaults. Does not change other chats.",json!({"model_id":string,"settings":settings,"reset":{"type":"boolean"}}),&["model_id","settings"]),
        tool("generate","Queue local generation. Automatic engine install on first use. Use task=text-to-image for a complete SD checkpoint, text-generation for a GGUF chat model. Repeat with revised prompts/settings, each job preserves its own original.",json!({"model_id":string,"task":task,"prompt":string,"negative_prompt":{"type":"string"},"settings":settings}),&["model_id","prompt","task"]),
        tool("job_status","Poll every few seconds for text or an image preview and original PNG URI. Keep originals before restart or eviction (last 12 jobs).",json!({"job_id":string,"preview":{"type":"boolean"}}),&["job_id"]),
        tool("cancel_job","Cancel an outstanding MCP generation.",json!({"job_id":string}),&["job_id"]),
        tool("get_image","Retrieve the original lossless PNG as MCP image data. For large files use the authenticated download_url from job_status instead.",json!({"job_id":string}),&["job_id"])
    ]
}

fn arg<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 8192 && !s.contains('\0'))
        .with_context(|| format!("Invalid {k}"))
}
fn flag(v: &Value, key: &str, default: bool) -> Result<bool> {
    v.get(key)
        .map_or(Ok(default), |v| v.as_bool().context("Boolean expected"))
}
fn repo_id(s: &str) -> Result<&str> {
    ensure!(
        s.len() <= 193
            && s.split('/').count() == 2
            && s.split('/').all(|p| !p.is_empty()
                && !p.starts_with('.')
                && !p.contains("..")
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))),
        "Expected owner/repository"
    );
    Ok(s)
}
fn safe_file(f: &hf::HfModelFile) -> bool {
    f.kind == "model"
        && f.size_bytes > 0
        && f.sha256
            .as_ref()
            .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        && f.filename.split('/').all(|p| {
            !p.is_empty()
                && !p.starts_with('.')
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._- ()+".contains(&b))
        })
}
fn task(a: &Value) -> Result<&str> {
    let name = arg(a, "task")?;
    ensure!(
        matches!(name, "text-generation" | "text-to-image"),
        "Unsupported task"
    );
    Ok(name)
}
fn settings(st: &AppState, model: &ModelRecord) -> Result<Settings> {
    let raw: Option<String> = st.db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT options FROM local_mcp_settings WHERE model=?1",
            [&model.id],
            |r| r.get(0),
        )
        .optional()?)
    })?;
    let patch = raw.as_deref().map(serde_json::from_str).transpose()?;
    Settings::defaults(model).merge(patch.as_ref())
}
async fn catalog(st: &Arc<AppState>, owner: &str, name: &str, a: &Value) -> Result<Value> {
    let hw = super::super::latest_hw(st).await;
    let config = st.db.load_settings()?;
    let token = st.secrets.get("hf_access_token");
    if name == "search_models" {
        let q = arg(a, "query")?;
        ensure!(q.len() <= 160, "Shorten query");
        let filter = if a.get("task").is_some() {
            Some(task(a)?)
        } else {
            None
        };
        let rows = hf::search_models(&st.http, q, filter, 12, token.as_deref(), &hw, &config)
            .await
            .context("Hugging Face search failed")?;
        return Ok(json!(rows
            .iter()
            .filter(|m| filter.is_none_or(|f| m.task == f))
            .map(
                |m| json!({"repo":m.repo_id,"task":m.task,"gated":m.gated,"downloads":m.downloads})
            )
            .collect::<Vec<_>>()));
    }
    let repo = repo_id(arg(a, "repo")?)?;
    let detail = hf::fetch_model_detail(&st.http, repo, token.as_deref(), &hw, &config)
        .await
        .context("Could not read repository. Check name and Hugging Face access.")?;
    ensure!(
        detail.repo_id.eq_ignore_ascii_case(repo),
        "Repository identifier mismatch"
    );
    if name == "model_files" {
        return Ok(
            json!({"repo":repo,"task":detail.task,"license":detail.license,"files":detail.files.iter().filter(|f|safe_file(f)).map(|f|json!({
            "filename":f.filename,"bytes":f.size_bytes,"advice":f.advice.summary,"recommended":f.recommended
        })).collect::<Vec<_>>() }),
        );
    }
    let task = task(a)?;
    let filename = arg(a, "filename")?;
    let file = detail
        .files
        .into_iter()
        .find(|f| f.filename == filename && safe_file(f))
        .context("Choose one complete file with an LFS SHA-256 from model_files")?;
    ensure!(
        task == "text-to-image" || filename.to_lowercase().ends_with(".gguf"),
        "Chat models require a GGUF file"
    );
    let mut work = st.gateway.work.lock().unwrap();
    ensure!(authorized(st, owner), "Key revoked");
    if let Some(m) = st.db.list_models()?.into_iter().find(|m| {
        m.verified
            && Some(&m.sha256) == file.sha256.as_ref()
            && std::path::Path::new(&m.local_path).is_file()
    }) {
        return Ok(json!({"status":"completed","model_id":m.id,"reused":true}));
    }
    {
        let active = st.download_cancels.lock().unwrap();
        if let Some(d) = st
            .db
            .list_downloads()?
            .iter()
            .find(|d| d.expected_sha256 == file.sha256 && active.contains_key(&d.id))
        {
            ensure!(
                work.downloads.contains(&d.id),
                "Already downloading in Vetro. Check list_models when finished."
            );
            return Ok(json!({"status":"downloading","download_id":d.id}));
        }
        ensure!(
            work.downloads
                .iter()
                .filter(|id| active.contains_key(*id))
                .count()
                < 2,
            "Two downloads already running"
        )
    }
    let id = Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    let record = DownloadRecord {
        id: id.clone(),
        model_name: format!("{repo} · {filename}"),
        hf_repo_id: repo.into(),
        filename: file.filename,
        url: file.download_url,
        expected_sha256: file.sha256,
        total_bytes: file.size_bytes,
        downloaded_bytes: 0,
        speed_bps: 0,
        status: "downloading".into(),
        error_message: None,
        created_at_ms: now,
        updated_at_ms: now,
    };
    super::super::spawn_download(st, record, file.quantization, task.into())?;
    work.downloads.insert(id.clone());
    Ok(json!({"status":"downloading","download_id":id,"total_bytes":file.size_bytes}))
}

pub(super) async fn call(st: &Arc<AppState>, owner: &str, name: &str, a: &Value) -> Result<Value> {
    let result = match name {
        "list_models" => {
            let mut models = vec![];
            for m in st.db.list_models()?.into_iter().filter(|m| m.verified) {
                models.push(json!({"model_id":m.id,"name":m.display_name,"task":m.task,"format":m.format,"bytes":m.size_bytes,"settings":settings(st,&m)?}));
            }
            json!(models)
        }
        "search_models" | "model_files" | "download_model" => tokio::time::timeout(
            std::time::Duration::from_secs(40),
            catalog(st, owner, name, a),
        )
        .await
        .context("Catalog timed out")??,
        "download_status" | "cancel_download" => {
            let id = arg(a, "download_id")?;
            let work = st.gateway.work.lock().unwrap();
            ensure!(
                authorized(st, owner) && work.downloads.contains(id),
                "Unknown download"
            );
            if name == "cancel_download" {
                st.download_cancels
                    .lock()
                    .unwrap()
                    .get(id)
                    .context("Already finished")?
                    .store(true, Ordering::Relaxed);
                json!({"status":"cancelling"})
            } else {
                let d = st
                    .db
                    .list_downloads()?
                    .into_iter()
                    .find(|d| d.id == id)
                    .context("Download not found")?;
                json!({"status":d.status,"bytes":d.downloaded_bytes,"total":d.total_bytes,"model_id":(d.status=="completed").then_some(id),
                    "error":d.error_message.map(|_|"Download failed. Check the Vetro download queue for details.")})
            }
        }
        "generate" | "configure_model" => {
            let model = st
                .db
                .get_model(arg(a, "model_id")?)?
                .filter(|m| m.verified)
                .context("Select an installed model from list_models")?;
            let base = if flag(a, "reset", false)? {
                Settings::defaults(&model)
            } else {
                settings(st, &model)?
            };
            let opts = base.merge(a.get("settings"))?;
            if name == "configure_model" {
                let _work = st.gateway.work.lock().unwrap();
                ensure!(authorized(st, owner), "Key revoked");
                ensure!(a.get("settings").is_some(), "Specify settings");
                st.db.with_conn(|c| {
                    c.execute(
                        "INSERT OR REPLACE INTO local_mcp_settings VALUES(?1,?2)",
                        rusqlite::params![model.id, serde_json::to_string(&opts)?],
                    )?;
                    Ok(())
                })?;
                json!(opts)
            } else {
                let image = task(a)? == "text-to-image";
                let prompt = arg(a, "prompt")?;
                let negative = match a.get("negative_prompt") {
                    None => "",
                    Some(v) if v == "" => "",
                    _ => arg(a, "negative_prompt")?,
                };
                if image {
                    ensure!(
                        [prompt, negative].iter().all(|p| !p.starts_with('-')
                            && !p.starts_with('@')
                            && !p.to_ascii_lowercase().contains("<lora:")),
                        "Use plain text prompts"
                    );
                }
                jobs::submit(
                    st,
                    owner,
                    model,
                    opts,
                    image,
                    prompt.into(),
                    negative.into(),
                )?
            }
        }
        "job_status" | "get_image" | "cancel_job" => {
            let id = arg(a, "job_id")?.parse().context("Invalid job_id")?;
            let mut work = st.gateway.work.lock().unwrap();
            ensure!(authorized(st, owner), "Key revoked");
            if name == "cancel_job" {
                work.cancel(id)?;
            }
            if name == "get_image" {
                return Ok(json!({"content":[jobs::image_block(&work.png(id)?)]}));
            }
            return work.inspect(st, id, flag(a, "preview", true)?);
        }
        _ => return Err(anyhow!("Unknown tool")),
    };
    Ok(text_result(result))
}
