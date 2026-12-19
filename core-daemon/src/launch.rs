//! Turns a registered local model into a concrete llama-server command line: what kind of model it is
//! (dense or mixture-of-experts), which companion files sit next to it (vision projector, MTP / DFlash
//! drafter) and which of those the installed llama-server can actually use.

use crate::advisor::{HardwareAdvice, ModelSpec};
use crate::gguf::{read_traits, ModelTraits};
use crate::hf::{file_kind, infer_active_params_from_name, infer_params_from_name};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
pub struct Sidecar {
    /// mmproj | mtp | dflash
    pub kind: String,
    /// Original file name; a downloaded file is stored under its hash.
    pub name: String,
    pub path: String,
}

/// Flags the installed llama-server understands, read once from `--help`.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct ServerCaps {
    pub mmproj: bool,
    pub model_draft: bool,
    pub spec_type: bool,
    pub cpu_moe: bool,
    pub cache_ram: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LaunchPlan {
    pub is_moe: bool,
    pub expert_count: Option<u32>,
    pub expert_used_count: Option<u32>,
    pub params_b: Option<f32>,
    pub active_params_b: Option<f32>,
    pub sidecars: Vec<Sidecar>,
    pub extra_args: Vec<String>,
    /// Human-readable decisions, including what was found but left unused and why.
    pub notes: Vec<String>,
}

pub fn parse_caps(help: &str) -> ServerCaps {
    ServerCaps {
        mmproj: help.contains("--mmproj"),
        model_draft: help.contains("--model-draft") || help.contains("-md,"),
        spec_type: help.contains("--spec-type"),
        cpu_moe: help.contains("--cpu-moe"),
        cache_ram: help.contains("--cache-ram"),
    }
}

pub fn probe_caps(bin: &Path) -> ServerCaps {
    // One answer per binary: the user can switch between engine builds while the host is running.
    static CAPS: Mutex<Option<HashMap<PathBuf, ServerCaps>>> = Mutex::new(None);
    let mut known = CAPS.lock().unwrap();
    *known.get_or_insert_with(HashMap::new).entry(bin.to_path_buf()).or_insert_with(|| {
        let mut cmd = std::process::Command::new(bin);
        cmd.arg("--help");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        match cmd.output() {
            Ok(out) => {
                let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
                text.push_str(&String::from_utf8_lossy(&out.stderr));
                parse_caps(&text)
            }
            Err(_) => ServerCaps::default(),
        }
    })
}

/// The family part of a model file name: lower case, quantization and "-gguf" removed, so that
/// `Qwen4-35B-A3B-Q4_K_M.gguf` and `mtp-Qwen4-35B-A3B-Q4_K_M.gguf` meet at `qwen4-35b-a3b`.
pub fn family_stem(file_name: &str) -> String {
    let lower = file_name.to_lowercase();
    let base = lower.strip_suffix(".gguf").unwrap_or(&lower);
    let mut parts: Vec<&str> = base.split(['-', '_', '.']).collect();
    let is_quant = |p: &str| {
        let p = p.trim();
        p.starts_with('q') && p.chars().nth(1).is_some_and(|c| c.is_ascii_digit())
            || p.starts_with("iq")
            || matches!(p, "f16" | "f32" | "bf16" | "k" | "m" | "s" | "l" | "xl" | "xs" | "0" | "1")
    };
    while parts.last().is_some_and(|p| is_quant(p)) {
        parts.pop();
    }
    let noise = ["mtp", "dflash", "dflash2", "mmproj", "gguf", "uncensored"];
    parts.retain(|p| !noise.contains(p) && !p.is_empty());
    parts.join("-")
}

/// Companion files in the model's folder and one level below it that belong to the same family.
pub fn find_sidecars(model: &Path) -> Vec<Sidecar> {
    let Some(dir) = model.parent() else { return vec![] };
    let own = model.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let stem = family_stem(own);
    if stem.is_empty() {
        return vec![];
    }
    let mut folders: Vec<PathBuf> = vec![dir.to_path_buf()];
    if let Ok(read) = std::fs::read_dir(dir) {
        folders.extend(read.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
    }
    let mut found = Vec::new();
    for folder in folders {
        let Ok(read) = std::fs::read_dir(&folder) else { continue };
        for entry in read.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
            if name == own || !name.to_lowercase().ends_with(".gguf") {
                continue;
            }
            let kind = file_kind(name);
            if !matches!(kind, "mmproj" | "mtp" | "dflash") {
                continue;
            }
            if family_stem(name).contains(&stem) || stem.contains(&family_stem(name)) {
                found.push(Sidecar { kind: kind.to_string(), name: name.to_string(), path: path.to_string_lossy().into_owned() });
            }
        }
    }
    found.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.path.cmp(&b.path)));
    found
}

/// Size facts for the advisor: header expert counts first, the model's name as a fallback.
pub fn model_spec_traits(path: &Path) -> (ModelTraits, bool, Option<f32>, Option<f32>) {
    let traits = read_traits(path).unwrap_or_default();
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let params = infer_params_from_name(name).or_else(|| path.parent().and_then(|d| d.file_name()).and_then(|n| n.to_str()).and_then(infer_params_from_name));
    let active = infer_active_params_from_name(name)
        .or_else(|| path.parent().and_then(|d| d.file_name()).and_then(|n| n.to_str()).and_then(infer_active_params_from_name));
    let is_moe = traits.expert_count.is_some_and(|n| n > 1) || active.is_some_and(|a| params.is_some_and(|p| a < p));
    (traits, is_moe, params, active)
}

/// Fills the advisor's spec with what the header says (the registry only keeps a size-based guess).
pub fn apply_traits(spec: &mut ModelSpec, path: &Path) -> (ModelTraits, Option<f32>, Option<f32>) {
    let (traits, is_moe, params, active) = model_spec_traits(path);
    spec.is_moe = is_moe;
    if is_moe {
        // A name like "35B-A3B" is more trustworthy than a size/bit-width estimate, which is skewed by mixed quants.
        if let Some(p) = params {
            spec.params_billion = Some(p);
        }
        spec.active_params_billion = active;
    }
    if spec.block_count.is_none() {
        spec.block_count = traits.block_count;
    }
    spec.kv_values_per_token = traits.kv_values_per_token;
    (traits, params, active)
}

/// `extra` are companions downloaded from the model's repository.
pub fn plan(model: &Path, advice: &HardwareAdvice, caps: ServerCaps, extra: &[Sidecar]) -> LaunchPlan {
    let (traits, is_moe, params, active) = model_spec_traits(model);
    let mut sidecars = find_sidecars(model);
    for side in extra {
        if !sidecars.iter().any(|s| s.kind == side.kind) {
            sidecars.push(side.clone());
        }
    }
    // One conversation at a time: the whole context belongs to it, and idle prompts do not eat system memory.
    let mut extra: Vec<String> = vec!["--parallel".into(), "1".into()];
    if caps.cache_ram {
        extra.extend(["--cache-ram".into(), "1024".into()]);
    }
    let mut notes = Vec::new();

    if is_moe {
        notes.push(format!(
            "Разреженная модель (MoE){}: {} из {} экспертов на токен.",
            traits.architecture.as_deref().map(|a| format!(", архитектура {a}")).unwrap_or_default(),
            traits.expert_used_count.map_or("?".to_string(), |n| n.to_string()),
            traits.expert_count.map_or("?".to_string(), |n| n.to_string()),
        ));
    }
    if advice.moe_expert_offload {
        if caps.cpu_moe {
            extra.push("--cpu-moe".to_string());
            notes.push("Эксперты оставлены в оперативной памяти (--cpu-moe), на GPU — внимание и KV-кэш.".into());
        } else {
            notes.push("Эксперты нужно держать в RAM, но установленный llama-server не знает --cpu-moe: обновите движок.".into());
        }
    }

    let mtp = sidecars.iter().find(|s| s.kind == "mtp");
    let own_mtp = mtp.is_none() && traits.nextn_layers.is_some_and(|n| n > 0);
    let dflash = sidecars.iter().find(|s| s.kind == "dflash");
    let draft = mtp.map(|s| (s, "draft-mtp")).or_else(|| dflash.map(|s| {
        let two = s.name.to_lowercase().contains("dflash2");
        (s, if two { "draft-dflash2" } else { "draft-dflash" })
    }));
    match draft {
        // The prediction layers sit in the model's own file: no second file to load, and nothing beats them.
        _ if own_mtp => {
            if caps.spec_type {
                extra.extend(["--spec-type".into(), "draft-mtp".into(), "--spec-draft-n-max".into(), "3".into()]);
                notes.push("MTP-слои встроены в файл модели: спекулятивное декодирование включено (draft-mtp).".into());
            } else {
                notes.push("В файле модели есть MTP-слои, но установленный llama-server не поддерживает --spec-type: обновите движок.".into());
            }
        }
        Some((side, kind)) if caps.model_draft && caps.spec_type => {
            extra.extend(["-md".into(), side.path.clone(), "--spec-type".into(), kind.into(), "--spec-draft-n-max".into(), "3".into()]);
            notes.push(format!("Подключён драфтер для спекулятивного декодирования: {kind} ({}).", side.name));
        }
        Some((side, _)) => notes.push(format!("Найден драфтер {}, но установленный llama-server не поддерживает спекулятивное декодирование.", side.name)),
        None => {}
    }
    if let (Some(mtp), Some(dflash)) = (mtp, dflash) {
        notes.push(format!("DFlash ({}) найден, но используется один драфтер за раз — выбран MTP ({}).", dflash.name, mtp.name));
    }

    if let Some(proj) = sidecars.iter().find(|s| s.kind == "mmproj") {
        if caps.mmproj {
            extra.extend(["--mmproj".into(), proj.path.clone()]);
            // The projector is ~1 GB; with a tight GPU budget keep it off the GPU.
            if advice.available_vram_budget_mb < 6144 {
                extra.push("--no-mmproj-offload".into());
            }
            notes.push(format!("Подключён проектор зрения ({}): модель сможет принимать изображения.", proj.name));
        } else {
            notes.push("Найден проектор зрения, но llama-server не поддерживает --mmproj.".into());
        }
    }
    if sidecars.is_empty() && !own_mtp {
        notes.push("У модели нет отдельных файлов зрения или ускорения (mmproj, MTP, DFlash).".into());
    }
    LaunchPlan {
        is_moe,
        expert_count: traits.expert_count,
        expert_used_count: traits.expert_used_count,
        params_b: params,
        active_params_b: active,
        sidecars,
        extra_args: extra,
        notes,
    }
}

/// Vision projector and drafters worth downloading together with `main`: one file of each kind, same family,
/// preferring the projector in half precision and the drafter in the model's own quantization.
pub fn choose_companions<'a>(files: &'a [crate::hf::HfModelFile], main: &str) -> Vec<&'a crate::hf::HfModelFile> {
    let base = |path: &str| path.rsplit('/').next().unwrap_or(path).to_string();
    let stem = family_stem(&base(main));
    let main_file = files.iter().find(|f| f.filename == main);
    let quant = main_file.and_then(|f| f.quantization.clone()).unwrap_or_default();
    let main_size = main_file.map_or(u64::MAX, |f| f.size_bytes.max(1));
    ["mmproj", "mtp", "dflash"].into_iter().filter_map(|kind| {
        files.iter()
            .filter(|f| f.kind == kind && f.filename.to_lowercase().ends_with(".gguf") && f.size_bytes < main_size && f.size_bytes <= 4_000_000_000)
            .filter(|f| {
                let own = family_stem(&base(&f.filename));
                own.is_empty() || own.contains(&stem) || stem.contains(&own)
            })
            .min_by_key(|f| {
                let name = f.filename.to_lowercase();
                let rank = if kind == "mmproj" {
                    if name.contains("f16") { 0 } else if name.contains("q8") { 1 } else { 2 }
                } else if !quant.is_empty() && f.quantization.as_deref() == Some(quant.as_str()) { 0 } else if name.contains("q8") { 1 } else { 2 };
                (rank, f.size_bytes)
            })
    }).collect()
}

/// The version worth taking on this computer: the one that fits best, then the best balance of quality and speed.
pub fn recommend_file(files: &[crate::hf::HfModelFile]) -> Option<&crate::hf::HfModelFile> {
    use crate::advisor::CompatibilityLevel::*;
    // Good quants first: below four bits answers get worse, above five the speed is spent for little.
    const ORDER: [&str; 10] = ["Q4_K_M", "Q4_K_XL", "Q5_K_M", "Q4_K_S", "Q5_K_S", "IQ4_XS", "IQ4_NL", "Q4_0", "Q6_K", "Q8_0"];
    files.iter()
        .filter(|f| f.kind == "model" && f.filename.to_lowercase().ends_with(".gguf"))
        .min_by_key(|f| {
            let fit = match f.advice.compatibility {
                FitsInVram => 0,
                PartialOffload => 1,
                CpuOnly => 2,
                CloudRecommended => 3,
                Incompatible => 4,
            };
            let quant = f.quantization.as_deref().unwrap_or_default();
            (fit, ORDER.iter().position(|q| *q == quant).unwrap_or(ORDER.len()), f.size_bytes)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn family_stem_ignores_quant_and_role_prefixes() {
        assert_eq!(family_stem("Qwen4-35B-A3B-Q4_K_M.gguf"), "qwen4-35b-a3b");
        assert_eq!(family_stem("mtp-Qwen4-35B-A3B-Q4_K_M.gguf"), "qwen4-35b-a3b");
        assert_eq!(family_stem("mmproj-Qwen4-35B-A3B-BF16.gguf"), "qwen4-35b-a3b");
        assert_eq!(family_stem("Qwen4-35B-A3B-Dflash2-Q8_0.gguf"), "qwen4-35b-a3b");
    }

    #[test]
    fn finds_sidecars_in_folder_and_subfolder() {
        let dir = std::env::temp_dir().join(format!("vetro-launch-{}", std::process::id()));
        let sub = dir.join("dflash2");
        std::fs::create_dir_all(&sub).unwrap();
        for f in ["Qwen4-35B-A3B-Q4_K_M.gguf", "mtp-Qwen4-35B-A3B-Q4_K_M.gguf", "mmproj-Qwen4-35B-A3B-BF16.gguf", "other-7B-Q4_K_M.gguf"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        std::fs::write(sub.join("Qwen4-35B-A3B-Dflash2-Q8_0.gguf"), b"x").unwrap();
        let found = find_sidecars(&dir.join("Qwen4-35B-A3B-Q4_K_M.gguf"));
        let kinds: Vec<_> = found.iter().map(|s| s.kind.as_str()).collect();
        assert_eq!(kinds, ["dflash", "mmproj", "mtp"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn caps_come_from_help_text() {
        let c = parse_caps("-cmoe, --cpu-moe\n--mmproj FILE\n--spec-draft-model, -md, --model-draft FNAME\n--spec-type none,draft-mtp");
        assert!(c.cpu_moe && c.mmproj && c.model_draft && c.spec_type);
        assert!(!parse_caps("--ctx-size").cpu_moe);
    }
}
