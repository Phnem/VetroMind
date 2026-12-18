use crate::advisor::{evaluate_model, HardwareAdvice, ModelSpec};
use crate::config::AppSettings;
use crate::gguf::infer_quant_from_filename;
use crate::hardware::HardwareSnapshot;
use anyhow::Result;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::path::Path;

const HF_API_BASE: &str = "https://huggingface.co";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HfModelSummary {
    pub repo_id: String,
    pub author: String,
    pub name: String,
    pub task: String,
    pub downloads: u64,
    pub likes: u64,
    pub gated: bool,
    pub tags: Vec<String>,
    pub estimated_params_b: Option<f32>,
    pub advice: HardwareAdvice,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HfModelFile {
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: Option<String>,
    pub quantization: Option<String>,
    pub download_url: String,
    pub advice: HardwareAdvice,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HfModelDetail {
    pub repo_id: String,
    pub task: String,
    pub gated: bool,
    pub license: Option<String>,
    pub downloads: u64,
    pub likes: u64,
    pub tags: Vec<String>,
    pub files: Vec<HfModelFile>,
}

#[derive(Debug, Deserialize)]
struct RawHfModel {
    id: String,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    likes: u64,
    #[serde(default)]
    pipeline_tag: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    gated: serde_json::Value,
    #[serde(default)]
    siblings: Vec<RawHfSibling>,
}

#[derive(Debug, Deserialize)]
struct RawHfSibling {
    rfilename: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    lfs: Option<RawHfLfs>,
}

#[derive(Debug, Deserialize)]
struct RawHfLfs {
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    sha256: Option<String>,
}

pub async fn search_models(
    client: &Client,
    query: &str,
    task: Option<&str>,
    limit: usize,
    hf_token: Option<&str>,
    hw: &HardwareSnapshot,
    settings: &AppSettings,
) -> Result<Vec<HfModelSummary>> {
    let mut url = format!(
        "{HF_API_BASE}/api/models?sort=downloads&direction=-1&limit={}",
        limit.clamp(1, 40)
    );
    let effective_query = if query.trim().is_empty() {
        "GGUF"
    } else {
        query.trim()
    };
    url.push_str(&format!("&search={}", urlencoding_simple(effective_query)));
    if let Some(t) = task.filter(|t| !t.is_empty() && *t != "all") {
        url.push_str(&format!("&pipeline_tag={}", urlencoding_simple(t)));
    }

    let mut req = client.get(&url);
    if let Some(tok) = hf_token {
        req = req.bearer_auth(tok);
    }

    let resp = req.send().await?;
    if !resp.status().is_success() {
        return Ok(fallback_curated_catalog(hw, settings));
    }

    let raw: Vec<RawHfModel> = resp.json().await.unwrap_or_default();
    if raw.is_empty() {
        return Ok(fallback_curated_catalog(hw, settings));
    }

    let results = raw
        .into_iter()
        .map(|m| {
            let (author, name) = m
                .id
                .split_once('/')
                .map(|(a, n)| (a.to_string(), n.to_string()))
                .unwrap_or_else(|| ("community".to_string(), m.id.clone()));
            let is_gated = match &m.gated {
                serde_json::Value::Bool(b) => *b,
                serde_json::Value::String(s) => !s.is_empty() && s != "false",
                _ => false,
            };
            let task = m
                .pipeline_tag
                .unwrap_or_else(|| infer_task_from_tags(&m.tags));
            let est_params = infer_params_from_name(&m.id);
            let format = if m.id.to_lowercase().contains("gguf")
                || m.tags.iter().any(|t| t.eq_ignore_ascii_case("gguf"))
            {
                "gguf"
            } else {
                "safetensors"
            };
            let spec = ModelSpec {
                name: m.id.clone(),
                task: task.clone(),
                format: format.to_string(),
                quantization: "Q4_K_M".to_string(),
                weights_size_bytes: None,
                params_billion: Some(est_params.unwrap_or(7.0)),
                is_moe: m.id.to_lowercase().contains("moe") || m.id.to_lowercase().contains("a3b"),
                active_params_billion: None,
                context_length: 8192,
                block_count: None,
            };
            let advice = evaluate_model(&spec, hw, settings);
            HfModelSummary {
                repo_id: m.id,
                author,
                name,
                task,
                downloads: m.downloads,
                likes: m.likes,
                gated: is_gated,
                tags: m.tags.into_iter().take(6).collect(),
                estimated_params_b: est_params,
                advice,
            }
        })
        .collect();

    Ok(results)
}

pub async fn fetch_model_detail(
    client: &Client,
    repo_id: &str,
    hf_token: Option<&str>,
    hw: &HardwareSnapshot,
    settings: &AppSettings,
) -> Result<HfModelDetail> {
    let url = format!("{HF_API_BASE}/api/models/{repo_id}?blobs=true");
    let mut req = client.get(&url);
    if let Some(tok) = hf_token {
        req = req.bearer_auth(tok);
    }
    let resp = req.send().await?;
    let raw: RawHfModel = resp.json().await?;
    let is_gated = match &raw.gated {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::String(s) => !s.is_empty() && s != "false",
        _ => false,
    };
    let task = raw
        .pipeline_tag
        .unwrap_or_else(|| infer_task_from_tags(&raw.tags));
    let license = raw
        .tags
        .iter()
        .find_map(|t| t.strip_prefix("license:"))
        .map(|s| s.to_string());
    let est_params = infer_params_from_name(&raw.id);

    let mut files: Vec<HfModelFile> = raw
        .siblings
        .into_iter()
        .filter(|s| {
            let lower = s.rfilename.to_lowercase();
            lower.ends_with(".gguf") || lower.ends_with(".safetensors")
        })
        .map(|s| {
            let size = s
                .lfs
                .as_ref()
                .and_then(|l| l.size)
                .or(s.size)
                .unwrap_or(0);
            let sha = s.lfs.and_then(|l| l.sha256);
            let quant = infer_quant_from_filename(Path::new(&s.rfilename));
            let fmt = if s.rfilename.to_lowercase().ends_with(".gguf") {
                "gguf"
            } else {
                "safetensors"
            };
            let spec = ModelSpec {
                name: format!("{}/{}", raw.id, s.rfilename),
                task: task.clone(),
                format: fmt.to_string(),
                quantization: quant.clone().unwrap_or_else(|| "Q4_K_M".to_string()),
                weights_size_bytes: if size > 0 { Some(size) } else { None },
                params_billion: est_params,
                is_moe: raw.id.to_lowercase().contains("moe"),
                active_params_billion: None,
                context_length: 8192,
                block_count: None,
            };
            let advice = evaluate_model(&spec, hw, settings);
            HfModelFile {
                download_url: format!("{HF_API_BASE}/{}/resolve/main/{}", raw.id, s.rfilename),
                filename: s.rfilename,
                size_bytes: size,
                sha256: sha,
                quantization: quant,
                advice,
            }
        })
        .collect();

    files.sort_by_key(|f| f.size_bytes);

    Ok(HfModelDetail {
        repo_id: raw.id,
        task,
        gated: is_gated,
        license,
        downloads: raw.downloads,
        likes: raw.likes,
        tags: raw.tags.into_iter().take(12).collect(),
        files,
    })
}

fn infer_task_from_tags(tags: &[String]) -> String {
    for t in tags {
        let l = t.to_lowercase();
        if l.contains("text-to-image") || l.contains("diffusers") || l.contains("flux") {
            return "text-to-image".to_string();
        }
        if l.contains("text-to-video") || l.contains("video") {
            return "text-to-video".to_string();
        }
        if l.contains("audio") || l.contains("tts") || l.contains("whisper") {
            return "audio".to_string();
        }
    }
    "text-generation".to_string()
}

pub fn infer_params_from_name(name: &str) -> Option<f32> {
    let upper = name.to_uppercase();
    for token in upper.split(|c: char| !c.is_ascii_alphanumeric() && c != '.') {
        if let Some(num_str) = token.strip_suffix('B') {
            if let Ok(val) = num_str.parse::<f32>() {
                if (0.1..=700.0).contains(&val) {
                    return Some(val);
                }
            }
        }
    }
    None
}

fn urlencoding_simple(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Резервный каталог, если сеть временно недоступна (с реальным расчётом Hardware Advisor под текущее железо)
fn fallback_curated_catalog(hw: &HardwareSnapshot, settings: &AppSettings) -> Vec<HfModelSummary> {
    let items = [
        ("Qwen/Qwen2.5-7B-Instruct-GGUF", "text-generation", 7.6, false),
        ("bartowski/Llama-3.2-3B-Instruct-GGUF", "text-generation", 3.2, false),
        ("Qwen/Qwen2.5-Coder-14B-Instruct-GGUF", "text-generation", 14.7, false),
        ("bartowski/Qwen2.5-32B-Instruct-GGUF", "text-generation", 32.5, false),
        ("black-forest-labs/FLUX.1-dev", "text-to-image", 12.0, true),
    ];
    items
        .into_iter()
        .map(|(repo, task, params, gated)| {
            let (author, name) = repo.split_once('/').unwrap_or(("hf", repo));
            let spec = ModelSpec {
                name: repo.into(),
                task: task.into(),
                format: if repo.contains("GGUF") { "gguf" } else { "safetensors" }.into(),
                quantization: "Q4_K_M".into(),
                weights_size_bytes: None,
                params_billion: Some(params),
                is_moe: false,
                active_params_billion: None,
                context_length: 8192,
                block_count: None,
            };
            HfModelSummary {
                repo_id: repo.into(),
                author: author.into(),
                name: name.into(),
                task: task.into(),
                downloads: 0,
                likes: 0,
                gated,
                tags: vec!["offline-preview".into()],
                estimated_params_b: Some(params),
                advice: evaluate_model(&spec, hw, settings),
            }
        })
        .collect()
}
