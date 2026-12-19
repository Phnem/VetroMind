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
    /// Active parameters of a mixture-of-experts model ("A3B" in the name), if any.
    #[serde(default)]
    pub active_params_b: Option<f32>,
    /// Quantizations found among the repository's GGUF files, smallest first.
    #[serde(default)]
    pub quantizations: Vec<String>,
    pub advice: HardwareAdvice,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HfModelFile {
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: Option<String>,
    pub quantization: Option<String>,
    pub download_url: String,
    /// "model" | "mmproj" (vision) | "mtp" | "dflash" (speculative drafters) | "shard"
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default)]
    pub params_b: Option<f32>,
    #[serde(default)]
    pub active_params_b: Option<f32>,
    pub advice: HardwareAdvice,
    /// The version to take on this computer. One per repository.
    #[serde(default)]
    pub recommended: bool,
    /// Files fetched together with this one: vision, drafters.
    #[serde(default)]
    pub companions: Vec<String>,
}

fn default_kind() -> String {
    "model".into()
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
    #[serde(default)]
    pub params_b: Option<f32>,
    #[serde(default)]
    pub active_params_b: Option<f32>,
    pub files: Vec<HfModelFile>,
}

#[derive(Debug, Default, Deserialize)]
struct RawParamCount {
    #[serde(default)]
    total: Option<u64>,
}

/// What a file is for, judged by its name: drafters and the vision projector are not chat models.
pub fn file_kind(filename: &str) -> &'static str {
    let lower = filename.to_lowercase();
    if lower.contains("mmproj") {
        "mmproj"
    } else if lower.contains("dflash") {
        "dflash"
    } else if lower.split(|c: char| !c.is_ascii_alphanumeric()).any(|t| t == "mtp") {
        "mtp"
    } else if lower.contains("-of-") {
        "shard"
    } else {
        "model"
    }
}

/// "A3B" / "A22B" in a repository name: the active parameters of a mixture-of-experts model.
pub fn infer_active_params_from_name(name: &str) -> Option<f32> {
    let upper = name.to_uppercase();
    for token in upper.split(|c: char| !c.is_ascii_alphanumeric() && c != '.') {
        if let Some(num) = token.strip_prefix('A').and_then(|t| t.strip_suffix('B')) {
            if let Ok(v) = num.parse::<f32>() {
                if (0.1..=700.0).contains(&v) {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn round1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

fn quant_rank(q: &str) -> u32 {
    (crate::gguf::bits_per_weight(q) * 10.0) as u32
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
    #[serde(default)]
    gguf: Option<RawParamCount>,
    #[serde(default)]
    safetensors: Option<RawParamCount>,
}

impl RawHfModel {
    /// Parameter count in billions: the repository's own metadata first, the name as a fallback.
    fn params_b(&self) -> Option<f32> {
        let counted = self
            .gguf
            .as_ref()
            .and_then(|g| g.total)
            .or_else(|| self.safetensors.as_ref().and_then(|s| s.total))
            .filter(|n| *n > 50_000_000)
            .map(|n| round1(n as f32 / 1e9));
        // The counter may add up several files of a repository; a name like "35B" is then the one to trust.
        match (counted, infer_params_from_name(&self.id)) {
            (Some(n), Some(named)) if (n / named - 1.0).abs() > 0.3 => Some(named),
            (counted, named) => counted.or(named),
        }
    }

    fn quantizations(&self) -> Vec<String> {
        let mut found: Vec<String> = self
            .siblings
            .iter()
            .filter(|s| s.rfilename.to_lowercase().ends_with(".gguf") && file_kind(&s.rfilename) == "model")
            .filter_map(|s| infer_quant_from_filename(Path::new(&s.rfilename)))
            .collect();
        found.sort_by_key(|q| quant_rank(q));
        found.dedup();
        found
    }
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
    // `expand` asks the Hub for the parameter count and the file list of every hit in one request.
    let mut url = format!(
        "{HF_API_BASE}/api/models?sort=downloads&direction=-1&limit={}\
         &expand[]=downloads&expand[]=likes&expand[]=tags&expand[]=pipeline_tag&expand[]=gated\
         &expand[]=gguf&expand[]=safetensors&expand[]=siblings",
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
            let est_params = m.params_b();
            let active_params = infer_active_params_from_name(&m.id);
            let quantizations = m.quantizations();
            let task = m
                .pipeline_tag
                .unwrap_or_else(|| infer_task_from_tags(&m.tags));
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
                is_moe: active_params.is_some() || m.id.to_lowercase().contains("moe"),
                active_params_billion: active_params,
                context_length: 8192,
                block_count: None,
                kv_values_per_token: None,
            };
            let advice = crate::engines::refine_advice(evaluate_model(&spec, hw, settings), &spec, hw);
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
                active_params_b: active_params,
                quantizations,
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
    let repo_params = raw.params_b();
    let repo_active = infer_active_params_from_name(&raw.id);
    let task = raw
        .pipeline_tag
        .unwrap_or_else(|| infer_task_from_tags(&raw.tags));
    let license = raw
        .tags
        .iter()
        .find_map(|t| t.strip_prefix("license:"))
        .map(|s| s.to_string());
    let est_params = repo_params;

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
            let kind = file_kind(&s.rfilename);
            // A drafter or projector is not the base model: its own name carries its size, or none.
            let file_params = infer_params_from_name(&s.rfilename).or(if kind == "model" || kind == "shard" { repo_params } else { None });
            let file_active = infer_active_params_from_name(&s.rfilename).or(if kind == "model" || kind == "shard" { repo_active } else { None });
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
                is_moe: file_active.is_some() || raw.id.to_lowercase().contains("moe"),
                active_params_billion: file_active,
                context_length: 8192,
                block_count: None,
                kv_values_per_token: None,
            };
            let advice = crate::engines::refine_advice(evaluate_model(&spec, hw, settings), &spec, hw);
            HfModelFile {
                download_url: format!("{HF_API_BASE}/{}/resolve/main/{}", raw.id, s.rfilename),
                filename: s.rfilename,
                size_bytes: size,
                sha256: sha,
                quantization: quant,
                kind: kind.to_string(),
                params_b: file_params,
                active_params_b: file_active,
                advice,
                recommended: false,
                companions: vec![],
            }
        })
        .collect();

    files.sort_by_key(|f| f.size_bytes);
    let best = crate::launch::recommend_file(&files).map(|f| f.filename.clone());
    let companions: Vec<Vec<String>> = files.iter()
        .map(|f| if f.kind == "model" { crate::launch::choose_companions(&files, &f.filename).iter().map(|c| c.filename.clone()).collect() } else { vec![] })
        .collect();
    for (file, own) in files.iter_mut().zip(companions) {
        file.recommended = best.as_ref() == Some(&file.filename);
        file.companions = own;
    }

    Ok(HfModelDetail {
        repo_id: raw.id,
        task,
        gated: is_gated,
        license,
        downloads: raw.downloads,
        likes: raw.likes,
        tags: raw.tags.into_iter().take(12).collect(),
        params_b: repo_params,
        active_params_b: repo_active,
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
                kv_values_per_token: None,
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
                active_params_b: None,
                quantizations: vec!["Q4_K_M".into()],
                advice: evaluate_model(&spec, hw, settings),
            }
        })
        .collect()
}

#[cfg(test)]
mod catalog_tests {
    use super::*;

    #[test]
    fn reads_size_and_experts_from_names() {
        assert_eq!(infer_params_from_name("unsloth/Qwen4-35B-A3B-GGUF"), Some(35.0));
        assert_eq!(infer_active_params_from_name("unsloth/Qwen4-35B-A3B-GGUF"), Some(3.0));
        assert_eq!(infer_active_params_from_name("meta-llama/Llama-3.1-8B"), None);
    }

    #[test]
    fn tells_drafters_and_projectors_from_models() {
        assert_eq!(file_kind("MTP/dflash-Qwen4-35B-A3B-Q4_K_M.gguf"), "dflash");
        assert_eq!(file_kind("mtp-Qwen4-35B-A3B-Q4_K_M.gguf"), "mtp");
        assert_eq!(file_kind("mmproj-F16.gguf"), "mmproj");
        assert_eq!(file_kind("Qwen4-35B-A3B-Q4_K_M.gguf"), "model");
        assert_eq!(file_kind("model-00001-of-00003.gguf"), "shard");
    }
}
