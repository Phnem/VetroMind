use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

const GGUF_MAGIC: &[u8; 4] = b"GGUF";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalModelInspection {
    pub format: String, // "gguf" | "safetensors" | "unknown"
    pub file_size_bytes: u64,
    pub sha256: String,
    pub gguf_version: Option<u32>,
    pub tensor_count: Option<u64>,
    pub architecture: Option<String>,
    pub model_name: Option<String>,
    pub quantization: Option<String>,
    pub context_length: Option<u32>,
    pub block_count: Option<u32>,
    pub embedding_length: Option<u32>,
    pub estimated_params_b: Option<f32>,
}

/// Инспектирует локальный файл модели (док. 02, раздел 2):
/// считывает бинарные метаданные GGUF или safetensors и вычисляет SHA-256.
pub fn inspect_local_model(path: &Path, progress: impl FnMut(u64)) -> Result<LocalModelInspection> {
    if !path.is_file() {
        bail!("Файл модели не найден: {}", path.display());
    }
    let meta = std::fs::metadata(path)?;
    let file_size_bytes = meta.len();
    let sha256 = hash_file(path, progress)?;

    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();

    if ext == "gguf" {
        match parse_gguf_header(path) {
            Ok(hdr) => {
                let quant = hdr
                    .file_type
                    .and_then(gguf_file_type_name)
                    .map(|s| s.to_string())
                    .or_else(|| infer_quant_from_filename(path));
                let est_params = estimate_params_from_size_and_quant(
                    file_size_bytes,
                    quant.as_deref().unwrap_or("Q4_K_M"),
                );
                return Ok(LocalModelInspection {
                    format: "gguf".to_string(),
                    file_size_bytes,
                    sha256,
                    gguf_version: Some(hdr.version),
                    tensor_count: Some(hdr.tensor_count),
                    architecture: hdr.architecture,
                    model_name: hdr.model_name,
                    quantization: quant,
                    context_length: hdr.context_length,
                    block_count: hdr.block_count,
                    embedding_length: hdr.embedding_length,
                    estimated_params_b: Some(est_params),
                });
            }
            Err(err) => {
                tracing::warn!("GGUF header parse fallback for {}: {err}", path.display());
            }
        }
    }

    let quant = infer_quant_from_filename(path);
    let est_params = estimate_params_from_size_and_quant(
        file_size_bytes,
        quant.as_deref().unwrap_or(if ext == "safetensors" { "F16" } else { "Q4_K_M" }),
    );
    Ok(LocalModelInspection {
        format: if ext == "safetensors" {
            "safetensors".to_string()
        } else if ext == "gguf" {
            "gguf".to_string()
        } else {
            "unknown".to_string()
        },
        file_size_bytes,
        sha256,
        gguf_version: None,
        tensor_count: None,
        architecture: None,
        model_name: path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string()),
        quantization: quant,
        context_length: None,
        block_count: None,
        embedding_length: None,
        estimated_params_b: Some(est_params),
    })
}

pub fn compute_sha256(path: &Path) -> Result<String> {
    hash_file(path, |_| {})
}

/// `progress` gets the number of bytes read so far.
fn hash_file(path: &Path, mut progress: impl FnMut(u64)) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    let mut done = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        done += n as u64;
        progress(done);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[derive(Debug)]
struct GgufHeader {
    version: u32,
    tensor_count: u64,
    architecture: Option<String>,
    model_name: Option<String>,
    file_type: Option<u32>,
    context_length: Option<u32>,
    block_count: Option<u32>,
    embedding_length: Option<u32>,
    expert_count: Option<u32>,
    expert_used_count: Option<u32>,
    nextn_layers: Option<u32>,
    kv_values_per_token: Option<u32>,
    basename: Option<String>,
    finetune: Option<String>,
    base_model: Option<String>,
    thinking_opt_in: bool,
}

/// What the launcher needs from the header without hashing the file again.
#[derive(Debug, Clone, Default)]
pub struct ModelTraits {
    pub architecture: Option<String>,
    pub block_count: Option<u32>,
    pub expert_count: Option<u32>,
    pub expert_used_count: Option<u32>,
    /// Multi-token prediction layers kept inside the model's own file.
    pub nextn_layers: Option<u32>,
    /// Numbers the attention cache keeps for one token of context, over all layers.
    pub kv_values_per_token: Option<u32>,
    pub context_length: Option<u32>,
    /// `general.name`, `general.basename`, `general.finetune` and the first `general.base_model.*`: what the file says it
    /// was made from. Fine-tunes keep the architecture of their base model, and these fields often keep its name.
    pub name: Option<String>,
    pub basename: Option<String>,
    pub finetune: Option<String>,
    pub base_model: Option<String>,
    pub quantization: Option<String>,
    /// The chat template thinks only when asked to (small Qwen 3.5 and the like).
    pub thinking_opt_in: bool,
}

pub fn read_traits(path: &Path) -> Option<ModelTraits> {
    let hdr = parse_gguf_header(path).ok()?;
    Some(ModelTraits {
        architecture: hdr.architecture,
        block_count: hdr.block_count,
        expert_count: hdr.expert_count,
        expert_used_count: hdr.expert_used_count,
        nextn_layers: hdr.nextn_layers,
        kv_values_per_token: hdr.kv_values_per_token,
        context_length: hdr.context_length,
        name: hdr.model_name.clone(),
        basename: hdr.basename.clone(),
        finetune: hdr.finetune.clone(),
        base_model: hdr.base_model.clone(),
        quantization: hdr.file_type.and_then(gguf_file_type_name).map(str::to_string),
        thinking_opt_in: hdr.thinking_opt_in,
    })
}

fn read_u8<R: Read>(r: &mut R) -> Result<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    Ok(b[0])
}
fn read_u16<R: Read>(r: &mut R) -> Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_le_bytes(b))
}
fn read_u32<R: Read>(r: &mut R) -> Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}
fn read_u64<R: Read>(r: &mut R) -> Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}
fn read_gguf_string<R: Read>(r: &mut R) -> Result<String> {
    let len = read_u64(r)? as usize;
    if len > 16 * 1024 * 1024 {
        bail!("gguf string too long: {len}");
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).to_string())
}

enum GgufValue {
    String(String),
    UInt(u64),
    Other,
}

fn read_gguf_value<R: Read>(r: &mut R, vtype: u32) -> Result<GgufValue> {
    match vtype {
        0 => Ok(GgufValue::UInt(read_u8(r)? as u64)),  // UINT8
        1 => Ok(GgufValue::UInt(read_u8(r)? as u64)),  // INT8
        2 => Ok(GgufValue::UInt(read_u16(r)? as u64)), // UINT16
        3 => Ok(GgufValue::UInt(read_u16(r)? as u64)), // INT16
        4 => Ok(GgufValue::UInt(read_u32(r)? as u64)), // UINT32
        5 => Ok(GgufValue::UInt(read_u32(r)? as u64)), // INT32
        6 => {
            let _ = read_u32(r)?;
            Ok(GgufValue::Other)
        } // FLOAT32
        7 => {
            let _ = read_u8(r)?;
            Ok(GgufValue::Other)
        } // BOOL
        8 => Ok(GgufValue::String(read_gguf_string(r)?)), // STRING
        9 => {
            // ARRAY: elem_type(u32), len(u64), elements...
            let elem_type = read_u32(r)?;
            let count = read_u64(r)?;
            if count > 2_000_000 {
                bail!("gguf array too large: {count}");
            }
            for _ in 0..count {
                let _ = read_gguf_value(r, elem_type)?;
            }
            Ok(GgufValue::Other)
        }
        10 => Ok(GgufValue::UInt(read_u64(r)?)), // UINT64
        11 => Ok(GgufValue::UInt(read_u64(r)?)), // INT64
        12 => {
            let _ = read_u64(r)?;
            Ok(GgufValue::Other)
        } // FLOAT64
        other => Err(anyhow!("unknown GGUF value type: {other}")),
    }
}

fn parse_gguf_header(path: &Path) -> Result<GgufHeader> {
    let file = File::open(path)?;
    let mut r = BufReader::new(file);
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic)?;
    if &magic != GGUF_MAGIC {
        bail!("invalid GGUF magic");
    }
    let version = read_u32(&mut r)?;
    if !(2..=3).contains(&version) {
        bail!("unsupported GGUF version: {version}");
    }
    let tensor_count = read_u64(&mut r)?;
    let kv_count = read_u64(&mut r)?;

    let mut strings: HashMap<String, String> = HashMap::new();
    let mut ints: HashMap<String, u64> = HashMap::new();

    for _ in 0..kv_count.min(4096) {
        let key = read_gguf_string(&mut r)?;
        let vtype = read_u32(&mut r)?;
        // Skip huge tokenizer arrays quickly by still reading them (usually <200k strings)
        match read_gguf_value(&mut r, vtype)? {
            GgufValue::String(s) => {
                strings.insert(key, s);
            }
            GgufValue::UInt(v) => {
                ints.insert(key, v);
            }
            GgufValue::Other => {}
        }
    }

    let architecture = strings.get("general.architecture").cloned();
    let model_name = strings.get("general.name").cloned();
    let file_type = ints.get("general.file_type").map(|&v| v as u32);
    let prefix = architecture.as_deref().unwrap_or("llama");
    let context_length = ints
        .get(&format!("{prefix}.context_length"))
        .map(|&v| v as u32);
    let block_count = ints
        .get(&format!("{prefix}.block_count"))
        .map(|&v| v as u32);
    let embedding_length = ints
        .get(&format!("{prefix}.embedding_length"))
        .map(|&v| v as u32);
    let expert_count = ints.get(&format!("{prefix}.expert_count")).map(|&v| v as u32);
    let expert_used_count = ints.get(&format!("{prefix}.expert_used_count")).map(|&v| v as u32);
    let nextn_layers = ints.get(&format!("{prefix}.nextn_predict_layers")).map(|&v| v as u32);
    let kv_values_per_token = {
        let int = |key: &str| ints.get(&format!("{prefix}.{key}")).copied().filter(|&v| v > 0);
        // Compressed attention stores something else entirely, and a per-layer list of heads is not kept here.
        let plain = int("attention.key_length_mla").is_none();
        let head = || Some(int("embedding_length")? / int("attention.head_count")?);
        plain.then(|| {
            let heads = int("attention.head_count_kv")?;
            let key = int("attention.key_length").or_else(head)?;
            let value = int("attention.value_length").or_else(head)?;
            let layers = int("block_count")?;
            // Hybrid models keep the cache only in every n-th layer, the others have a state of fixed size.
            let layers = int("full_attention_interval").map_or(layers, |n| layers.div_ceil(n));
            u32::try_from(layers * heads * (key + value)).ok()
        }).flatten()
    };
    let basename = strings.get("general.basename").cloned();
    let finetune = strings.get("general.finetune").cloned();
    let base_model = strings.get("general.base_model.0.name").cloned();
    let thinking_opt_in = strings.get("tokenizer.chat_template").is_some_and(|t| t.contains("enable_thinking is true"));

    Ok(GgufHeader {
        thinking_opt_in,
        basename,
        finetune,
        base_model,
        expert_count,
        expert_used_count,
        nextn_layers,
        kv_values_per_token,
        version,
        tensor_count,
        architecture,
        model_name,
        file_type,
        context_length,
        block_count,
        embedding_length,
    })
}

fn gguf_file_type_name(ft: u32) -> Option<&'static str> {
    Some(match ft {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        7 => "Q8_0",
        8 => "Q5_0",
        9 => "Q5_1",
        10 => "Q2_K",
        11 => "Q3_K_S",
        12 => "Q3_K_M",
        13 => "Q3_K_L",
        14 => "Q4_K_S",
        15 => "Q4_K_M",
        16 => "Q5_K_S",
        17 => "Q5_K_M",
        18 => "Q6_K",
        19 => "IQ2_XXS",
        20 => "IQ2_XS",
        21 => "Q2_K_S",
        22 => "IQ3_XS",
        23 => "IQ3_XXS",
        24 => "IQ1_S",
        25 => "IQ4_NL",
        26 => "IQ3_S",
        27 => "IQ3_M",
        28 => "IQ2_S",
        29 => "IQ2_M",
        30 => "IQ4_XS",
        31 => "IQ1_M",
        32 => "BF16",
        _ => return None,
    })
}

pub fn infer_quant_from_filename(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy().to_uppercase();
    for q in [
        "Q4_K_M", "Q4_K_S", "Q5_K_M", "Q5_K_S", "Q6_K", "Q8_0", "Q3_K_M", "Q3_K_L", "Q3_K_S",
        "Q2_K", "IQ4_XS", "IQ4_NL", "IQ3_M", "IQ2_M", "F16", "BF16", "F32", "Q4_0",
    ] {
        if name.contains(q) {
            return Some(q.to_string());
        }
    }
    None
}

pub fn bits_per_weight(quant: &str) -> f32 {
    let q = quant.to_uppercase();
    if q.contains("F32") {
        32.0
    } else if q.contains("F16") || q.contains("BF16") {
        16.0
    } else if q.contains("Q8") {
        8.5
    } else if q.contains("Q6") {
        6.6
    } else if q.contains("Q5") {
        5.7
    } else if q.contains("Q4") || q.contains("IQ4") {
        4.8
    } else if q.contains("Q3") || q.contains("IQ3") {
        3.9
    } else if q.contains("Q2") || q.contains("IQ2") {
        3.0
    } else if q.contains("IQ1") {
        2.0
    } else {
        4.8
    }
}

pub fn estimate_params_from_size_and_quant(size_bytes: u64, quant: &str) -> f32 {
    let bpw = bits_per_weight(quant);
    let bytes_per_param = bpw / 8.0;
    let params = (size_bytes as f64) / (bytes_per_param as f64) / 1e9;
    ((params * 10.0).round() / 10.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn parses_minimal_gguf_v3_header() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("demo-q4_k_m.gguf");
        let mut f = File::create(&path).unwrap();
        f.write_all(b"GGUF").unwrap();
        f.write_all(&3u32.to_le_bytes()).unwrap(); // version 3
        f.write_all(&120u64.to_le_bytes()).unwrap(); // tensor_count
        f.write_all(&3u64.to_le_bytes()).unwrap(); // kv_count

        // KV 1: general.architecture = "llama"
        let write_str = |f: &mut File, s: &str| {
            f.write_all(&(s.len() as u64).to_le_bytes()).unwrap();
            f.write_all(s.as_bytes()).unwrap();
        };
        write_str(&mut f, "general.architecture");
        f.write_all(&8u32.to_le_bytes()).unwrap();
        write_str(&mut f, "llama");

        // KV 2: general.file_type = 15 (Q4_K_M)
        write_str(&mut f, "general.file_type");
        f.write_all(&4u32.to_le_bytes()).unwrap();
        f.write_all(&15u32.to_le_bytes()).unwrap();

        // KV 3: llama.context_length = 8192
        write_str(&mut f, "llama.context_length");
        f.write_all(&4u32.to_le_bytes()).unwrap();
        f.write_all(&8192u32.to_le_bytes()).unwrap();

        let info = inspect_local_model(&path, |_| {}).unwrap();
        assert_eq!(info.format, "gguf");
        assert_eq!(info.gguf_version, Some(3));
        assert_eq!(info.architecture.as_deref(), Some("llama"));
        assert_eq!(info.quantization.as_deref(), Some("Q4_K_M"));
        assert_eq!(info.context_length, Some(8192));
        assert_eq!(info.sha256.len(), 64);
    }
}
