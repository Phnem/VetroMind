//! Which inference engine suits this model on this machine.
//!
//! The decision is data, not code: `engines.json` lists engines (what they run, on which OS and GPUs, with which
//! limits), model families (how to recognise them) and rules (when an engine earns extra points). This module only
//! recognises the family, filters out engines that cannot work, scores the rest and explains itself.
//!
//! Family recognition does not trust the repository name. A fine-tune, an uncensored or merged variant or a
//! re-quantisation keeps the architecture of its base model, so the GGUF `general.architecture` comes first, then the
//! lineage fields the file carries (`basename`, `base_model`, `finetune`), and the file or repository name only last.

use crate::db::ModelRecord;
use crate::hardware::HardwareSnapshot;
use anyhow::Context as _;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

const BUILTIN: &str = include_str!("../engines.json");

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Family {
    pub id: String,
    pub name: String,
    pub task: String,
    #[serde(default)]
    pub moe: Option<bool>,
    #[serde(default)]
    pub architectures: Vec<String>,
    #[serde(default)]
    pub name_tokens: Vec<String>,
    /// Part of the file that is a lookup table read from disk on demand and needs no memory.
    #[serde(default)]
    pub disk_share: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Engine {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub license: String,
    /// universal | specialist | cloud | browser
    pub role: String,
    /// bundled: this app can install and run it today. managed: it can for `managed_families` on supported hardware.
    /// external: known to the catalog, not installable yet.
    pub support: String,
    #[serde(default)]
    pub managed_families: Vec<String>,
    pub tasks: Vec<String>,
    pub formats: Vec<String>,
    #[serde(default)]
    pub os: Vec<String>,
    #[serde(default)]
    pub gpu_vendors: Vec<String>,
    #[serde(default)]
    pub requires_gpu: bool,
    #[serde(default)]
    pub min_vram_mb: u64,
    #[serde(default)]
    pub min_ram_mb: u64,
    #[serde(default)]
    pub min_nvidia_driver: Option<u32>,
    #[serde(default)]
    pub min_safe_version_after: Option<String>,
    /// Empty: any family. Otherwise only these.
    #[serde(default)]
    pub families: Vec<String>,
    /// Empty: any architecture. Otherwise only these, for an engine that does not take whole families.
    #[serde(default)]
    pub architectures: Vec<String>,
    /// Offered only for families that no other engine lists: it fills the gaps and competes with none of them.
    #[serde(default)]
    pub fills_gaps: bool,
    #[serde(default)]
    pub quant_deny: Vec<String>,
    /// Runs only weights converted for it, not an arbitrary file of the same format.
    #[serde(default)]
    pub own_builds_only: bool,
    /// Needs a second machine.
    #[serde(default)]
    pub cluster: bool,
    #[serde(default)]
    pub base_score: i32,
    #[serde(default)]
    pub strengths: Vec<String>,
    #[serde(default)]
    pub caveats: Vec<String>,
    /// Where the engine itself comes from. An empty `sha256` means a page, not a file.
    #[serde(default)]
    pub downloads: Vec<Download>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Download {
    pub label: String,
    pub url: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct When {
    #[serde(default)]
    pub family: Vec<String>,
    #[serde(default)]
    pub task: Vec<String>,
    #[serde(default)]
    pub moe: Option<bool>,
    #[serde(default)]
    pub os: Vec<String>,
    #[serde(default)]
    pub gpu_vendor: Vec<String>,
    #[serde(default)]
    pub gpu_name_any: Vec<String>,
    #[serde(default)]
    pub vram_mb_min: Option<u64>,
    #[serde(default)]
    pub vram_mb_max: Option<u64>,
    #[serde(default)]
    pub ram_mb_min: Option<u64>,
    #[serde(default)]
    pub ram_mb_max: Option<u64>,
    /// fits | spills | exceeds | no_gpu
    #[serde(default)]
    pub fit: Vec<String>,
    #[serde(default)]
    pub format: Vec<String>,
    #[serde(default)]
    pub quant_any: Vec<String>,
    #[serde(default)]
    pub cpu_brand_any: Vec<String>,
    /// Only for the rented-GPU list.
    #[serde(default)]
    pub cloud: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Rule {
    pub id: String,
    pub engines: Vec<String>,
    pub score: i32,
    #[serde(default)]
    pub when: When,
    pub why: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Catalog {
    pub schema: u32,
    #[serde(default)]
    pub updated: String,
    pub families: Vec<Family>,
    pub engines: Vec<Engine>,
    pub rules: Vec<Rule>,
}

impl Catalog {
    pub fn builtin() -> Catalog {
        serde_json::from_str(BUILTIN).expect("the built-in engines.json is valid")
    }

    /// A copy of `engines.json` in the data directory replaces the built-in one, so new engines and corrected family
    /// names ship without a new build. A broken copy is reported and ignored.
    pub fn load(data_dir: &Path) -> (Catalog, Option<String>) {
        let path = data_dir.join("engines.json");
        let Ok(text) = std::fs::read_to_string(&path) else { return (Self::builtin(), None) };
        let parsed = serde_json::from_str::<Catalog>(&text)
            .context("не разобрался в engines.json")
            .and_then(|c| match c.problems().first() {
                Some(p) => Err(anyhow::anyhow!("{p}")),
                None => Ok(c),
            });
        match parsed {
            Ok(c) => (c, None),
            Err(e) => (Self::builtin(), Some(format!("{}: {e:#}; использую встроенный каталог", path.display()))),
        }
    }

    /// Dangling references and duplicates: a catalog with any of them is not used.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for e in &self.engines {
            if !seen.insert(e.id.as_str()) {
                out.push(format!("движок {} указан дважды", e.id));
            }
            for f in &e.families {
                if !self.families.iter().any(|x| &x.id == f) {
                    out.push(format!("движок {}: неизвестное семейство {f}", e.id));
                }
            }
        }
        let mut seen = HashSet::new();
        for f in &self.families {
            if !seen.insert(f.id.as_str()) {
                out.push(format!("семейство {} указано дважды", f.id));
            }
        }
        for r in &self.rules {
            for id in &r.engines {
                if !self.engines.iter().any(|e| &e.id == id) {
                    out.push(format!("правило {}: неизвестный движок {id}", r.id));
                }
            }
            for f in &r.when.family {
                if !self.families.iter().any(|x| &x.id == f) {
                    out.push(format!("правило {}: неизвестное семейство {f}", r.id));
                }
            }
        }
        out
    }
}

/// What is known about the model, wherever it came from.
#[derive(Debug, Clone, Default)]
pub struct ModelProfile {
    /// text | vision | image | video | audio | 3d
    pub task: String,
    /// gguf | safetensors | exl3 | mlx | openvino | basalt | ...
    pub format: String,
    pub architecture: Option<String>,
    /// Every name the model goes by: display name, repository, file and folder, and the lineage fields of the file.
    pub names: Vec<String>,
    /// Names the file itself gives as its origin (base model, basename, finetune): trusted more than a file name.
    pub lineage: Vec<String>,
    pub quantization: Option<String>,
    pub is_moe: Option<bool>,
    pub size_mb: u64,
    /// The file declares itself a fine-tune of something.
    pub declared_finetune: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct FamilyMatch {
    pub id: Option<String>,
    pub name: Option<String>,
    /// architecture | lineage | name | none
    pub matched_by: String,
    /// high: architecture and names agree. medium: architecture or file lineage. low: only a name. none.
    pub confidence: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub role: String,
    pub score: i32,
    pub installed: bool,
    /// This app can install and run it today.
    pub installable: bool,
    pub url: String,
    pub license: String,
    pub reasons: Vec<String>,
    pub caveats: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Rejected {
    pub id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Recommendation {
    pub task: String,
    pub format: String,
    pub family: FamilyMatch,
    /// A fine-tune, merge, uncensored or re-quantised variant rather than the official release.
    pub derivative: bool,
    /// fits | spills | exceeds | no_gpu
    pub fit: String,
    /// Best engine that can run here, installable or not.
    pub best: Option<String>,
    /// Best engine this app can install and run today.
    pub best_installable: Option<String>,
    /// What to fall back to when the chosen engine fails to load the model.
    pub fallback: Option<String>,
    pub ranked: Vec<Candidate>,
    /// Engines for rented GPUs (Linux servers) that would suit this model.
    pub cloud: Vec<Candidate>,
    pub rejected: Vec<Rejected>,
    pub notes: Vec<String>,
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

const DERIVATIVE_MARKERS: &[&str] = &[
    "abliterat", "uncensor", "heretic", "unfilter", "jailbreak", "dolphin", "merge", "merged", "finetune", "lora", "distill", "unslop",
    "nsfw", "erp", "roleplay",
];

fn os_key(os: &str) -> &'static str {
    let o = os.to_ascii_lowercase();
    if o.contains("win") {
        "windows"
    } else if o.contains("mac") || o.contains("darwin") || o.contains("os x") {
        "macos"
    } else {
        "linux"
    }
}

/// The machine: what `HardwareSnapshot` knows, in the terms the catalog uses.
pub struct Machine {
    pub os: &'static str,
    pub gpus: Vec<(String, String, u64, Option<String>)>, // vendor, name, vram_total_mb, driver
    pub vram_mb: u64,
    pub ram_total_mb: u64,
    pub ram_available_mb: u64,
    pub cpu_brand: String,
    /// Evaluating a rented Linux GPU server instead of this machine.
    pub cloud: bool,
}

impl Machine {
    pub fn from_hardware(hw: &HardwareSnapshot) -> Machine {
        Machine {
            os: os_key(&hw.os),
            gpus: hw
                .gpus
                .iter()
                .map(|g| (g.vendor.to_ascii_lowercase(), g.name.to_ascii_uppercase(), g.vram_total_mb, g.driver_version.clone()))
                .collect(),
            vram_mb: hw.total_vram_mb(),
            ram_total_mb: hw.ram_total_mb,
            ram_available_mb: hw.ram_available_mb,
            cpu_brand: hw.cpu.brand.to_ascii_uppercase(),
            cloud: false,
        }
    }

    fn fit(&self, size_mb: u64) -> &'static str {
        if self.vram_mb == 0 {
            return "no_gpu";
        }
        let need = size_mb as f64 * 1.15;
        if need <= self.vram_mb as f64 {
            "fits"
        } else if size_mb as f64 <= self.vram_mb as f64 + self.ram_available_mb as f64 * 0.85 {
            "spills"
        } else {
            "exceeds"
        }
    }

    fn nvidia_driver(&self) -> Option<u32> {
        self.gpus
            .iter()
            .filter(|g| g.0 == "nvidia")
            .filter_map(|g| g.3.as_deref())
            .filter_map(|d| d.split('.').next()?.trim().parse::<u32>().ok())
            .max()
    }
}

pub fn recognise_family(catalog: &Catalog, profile: &ModelProfile) -> FamilyMatch {
    let arch = profile.architecture.as_deref().map(norm).filter(|a| !a.is_empty());
    let by_arch = arch.as_ref().and_then(|a| {
        catalog.families.iter().position(|f| f.architectures.iter().any(|x| norm(x) == *a))
    });
    let find_by = |haystack: &str| {
        catalog.families.iter().position(|f| f.name_tokens.iter().any(|t| !t.is_empty() && haystack.contains(&norm(t))))
    };
    let lineage_hay = profile.lineage.iter().map(|n| norm(n)).collect::<Vec<_>>().join("|");
    let all_hay = profile.names.iter().chain(profile.lineage.iter()).map(|n| norm(n)).collect::<Vec<_>>().join("|");
    let by_lineage = find_by(&lineage_hay);
    let by_name = find_by(&all_hay);

    let make = |idx: usize, matched_by: &str, confidence: &str| FamilyMatch {
        id: Some(catalog.families[idx].id.clone()),
        name: Some(catalog.families[idx].name.clone()),
        matched_by: matched_by.into(),
        confidence: confidence.into(),
    };
    // The catalog lists specific families before generic ones, so a lower position is the more specific answer: a file
    // with the generic `qwen3moe` architecture that says it is Qwen3.6 is the specific family.
    match (by_arch, by_lineage.or(by_name)) {
        (Some(a), Some(n)) if a == n => make(a, "architecture", "high"),
        (Some(a), Some(n)) if n < a => make(n, if by_lineage == Some(n) { "lineage" } else { "name" }, "medium"),
        (Some(a), _) => make(a, "architecture", "medium"),
        (None, Some(n)) => make(n, if by_lineage == Some(n) { "lineage" } else { "name" }, if by_lineage == Some(n) { "medium" } else { "low" }),
        (None, None) => FamilyMatch { id: None, name: None, matched_by: "none".into(), confidence: "none".into() },
    }
}

fn contains_any(haystack: &str, needles: &[String]) -> bool {
    let h = haystack.to_ascii_uppercase();
    needles.iter().any(|n| h.contains(&n.to_ascii_uppercase()))
}

struct Ctx<'a> {
    profile: &'a ModelProfile,
    machine: &'a Machine,
    family: &'a FamilyMatch,
    moe: bool,
    fit: &'static str,
}

fn rule_matches(w: &When, ctx: &Ctx) -> bool {
    let p = ctx.profile;
    let m = ctx.machine;
    if !w.family.is_empty() && !ctx.family.id.as_ref().is_some_and(|f| w.family.contains(f)) {
        return false;
    }
    if !w.task.is_empty() && !w.task.iter().any(|t| *t == p.task) {
        return false;
    }
    if let Some(moe) = w.moe {
        if ctx.moe != moe {
            return false;
        }
    }
    if !w.os.is_empty() && !w.os.iter().any(|o| o == m.os) {
        return false;
    }
    if !w.gpu_vendor.is_empty() && !m.gpus.iter().any(|g| w.gpu_vendor.contains(&g.0)) {
        return false;
    }
    if !w.gpu_name_any.is_empty() && !m.gpus.iter().any(|g| contains_any(&g.1, &w.gpu_name_any)) {
        return false;
    }
    if w.vram_mb_min.is_some_and(|v| m.vram_mb < v) || w.vram_mb_max.is_some_and(|v| m.vram_mb > v) {
        return false;
    }
    if w.ram_mb_min.is_some_and(|v| m.ram_total_mb < v) || w.ram_mb_max.is_some_and(|v| m.ram_total_mb > v) {
        return false;
    }
    if !w.fit.is_empty() && !w.fit.iter().any(|f| f == ctx.fit) {
        return false;
    }
    if !w.format.is_empty() && !w.format.iter().any(|f| *f == p.format) {
        return false;
    }
    if !w.quant_any.is_empty() && !p.quantization.as_deref().is_some_and(|q| contains_any(q, &w.quant_any)) {
        return false;
    }
    if !w.cpu_brand_any.is_empty() && !w.cpu_brand_any.iter().any(|b| m.cpu_brand.contains(&b.to_ascii_uppercase())) {
        return false;
    }
    if let Some(cloud) = w.cloud {
        if cloud != m.cloud {
            return false;
        }
    }
    true
}

/// Why an engine cannot run this model here, or None.
fn blocker(e: &Engine, ctx: &Ctx) -> Option<String> {
    let p = ctx.profile;
    let m = ctx.machine;
    if e.cluster {
        return Some("нужны два компьютера в быстрой сети".into());
    }
    let task_ok = e.tasks.iter().any(|t| *t == p.task) || (p.task == "vision" && e.tasks.iter().any(|t| t == "text"));
    if !task_ok {
        return Some(format!("не умеет задачу «{}»", p.task));
    }
    if !e.formats.iter().any(|f| *f == p.format) {
        return Some(format!("формат {} не поддерживается (нужен {})", p.format, e.formats.join("/")));
    }
    if let Some(q) = p.quantization.as_deref() {
        if let Some(bad) = e.quant_deny.iter().find(|d| q.to_ascii_uppercase().contains(&d.to_ascii_uppercase())) {
            return Some(format!("не принимает квантование {bad}"));
        }
    }
    if !e.families.is_empty() {
        match &ctx.family.id {
            Some(f) if e.families.contains(f) => {}
            Some(f) => return Some(format!("не поддерживает семейство {f}")),
            None => return Some("семейство модели не определено, а движок работает только с перечисленными".into()),
        }
    }
    if !e.architectures.is_empty()
        && !p.architecture.as_deref().is_some_and(|a| e.architectures.iter().any(|x| norm(x) == norm(a)))
    {
        return Some("не поддерживает эту архитектуру".into());
    }
    if !m.cloud {
        if e.role == "cloud" || e.role == "browser" {
            return Some("для арендованных GPU / браузера, не для этого ПК".into());
        }
        if !e.os.is_empty() && !e.os.iter().any(|o| o == m.os) {
            return Some(format!("нет сборки под {}", m.os));
        }
        let has_gpu = !m.gpus.is_empty();
        if e.requires_gpu && !has_gpu {
            return Some("нужна видеокарта".into());
        }
        if !e.gpu_vendors.is_empty() && has_gpu && !m.gpus.iter().any(|g| e.gpu_vendors.contains(&g.0)) {
            return Some(format!("нужна GPU: {}", e.gpu_vendors.join("/")));
        }
        if e.min_vram_mb > 0 && m.vram_mb < e.min_vram_mb {
            return Some(format!("нужно минимум {} МБ VRAM", e.min_vram_mb));
        }
        if e.min_ram_mb > 0 && m.ram_total_mb < e.min_ram_mb {
            return Some(format!("нужно минимум {} ГБ RAM", e.min_ram_mb / 1024));
        }
        if let (Some(min), Some(have)) = (e.min_nvidia_driver, m.nvidia_driver()) {
            if have < min {
                return Some(format!("нужен драйвер NVIDIA {min}+ (стоит {have})"));
            }
        }
    }
    None
}

pub fn recommend(catalog: &Catalog, profile: &ModelProfile, machine: &Machine, installed: &[String]) -> Recommendation {
    let family = recognise_family(catalog, profile);
    let family_def = family.id.as_ref().and_then(|id| catalog.families.iter().find(|f| &f.id == id));
    let moe = profile.is_moe.or(family_def.and_then(|f| f.moe)).unwrap_or(false);
    let fit = if machine.cloud { "fits" } else { machine.fit((profile.size_mb as f64 * (1.0 - family_def.map_or(0.0, |f| f.disk_share.clamp(0.0, 0.9)))) as u64) };
    let hay = profile.names.iter().chain(profile.lineage.iter()).map(|n| n.to_ascii_lowercase()).collect::<Vec<_>>().join("|");
    let derivative = profile.declared_finetune || DERIVATIVE_MARKERS.iter().any(|m| hay.contains(m));

    let server = Machine { os: "linux", gpus: Vec::new(), vram_mb: 0, ram_total_mb: 0, ram_available_mb: 0, cpu_brand: String::new(), cloud: true };
    let mut ranked = Vec::new();
    let mut cloud = Vec::new();
    let mut rejected = Vec::new();
    for e in &catalog.engines {
        // Rented-GPU engines are judged on a hypothetical server, not on this machine.
        let on_server = e.role == "cloud";
        let judged = Ctx {
            profile,
            machine: if on_server { &server } else { machine },
            family: &family,
            moe,
            fit: if on_server { "fits" } else { fit },
        };
        let taken = e.fills_gaps.then(|| {
            let family = family.id.as_ref()?;
            let other = catalog.engines.iter().find(|o| !o.fills_gaps && o.families.contains(family))?;
            Some(format!("это семейство берёт {}", other.name))
        }).flatten();
        if let Some(reason) = taken.or_else(|| blocker(e, &judged)) {
            rejected.push(Rejected { id: e.id.clone(), reason });
            continue;
        }
        let mut score = e.base_score;
        let mut reasons = Vec::new();
        let mut caveats = e.caveats.clone();
        for r in catalog.rules.iter().filter(|r| r.engines.contains(&e.id)) {
            if rule_matches(&r.when, &judged) {
                score += r.score;
                reasons.push(format!("{} ({:+})", r.why, r.score));
            }
        }
        if e.own_builds_only {
            score -= 15;
            caveats.push("работает со своими сборками весов: обычный файл этого формата может не подойти".into());
        }
        if !e.families.is_empty() {
            match family.confidence.as_str() {
                "low" => {
                    score -= 10;
                    caveats.push("семейство угадано только по имени файла: проверьте, что это именно та архитектура".into());
                }
                "medium" if derivative => {
                    score -= 5;
                    caveats.push("модификация официальной модели: ядра написаны под оригинальные веса, при сбое откат на запасной движок".into());
                }
                _ => {}
            }
        }
        if let Some(v) = &e.min_safe_version_after {
            caveats.push(format!("ставить версию новее {v}: в более ранних есть известная уязвимость"));
        }
        let candidate = Candidate {
            id: e.id.clone(),
            name: e.name.clone(),
            role: e.role.clone(),
            score,
            installed: installed.iter().any(|i| i == &e.id),
            installable: e.support == "bundled"
                || e.support == "managed"
                    && !on_server
                    && machine.os == "windows"
                    && machine.nvidia_driver().is_some_and(|d| d >= 580)
                    // A gap filler has already passed by its architecture list.
                    && (e.fills_gaps || family.id.as_ref().is_some_and(|f| e.managed_families.contains(f))),
            url: e.url.clone(),
            license: e.license.clone(),
            reasons,
            caveats,
        };
        if on_server { cloud.push(candidate) } else { ranked.push(candidate) }
    }
    let by_score = |a: &Candidate, b: &Candidate| b.score.cmp(&a.score).then(b.installed.cmp(&a.installed)).then(a.id.cmp(&b.id));
    ranked.sort_by(by_score);
    cloud.sort_by(by_score);

    let best = ranked.first().map(|c| c.id.clone());
    let best_installable = ranked.iter().find(|c| c.installable).map(|c| c.id.clone());
    let fallback = ranked
        .iter()
        .filter(|c| c.role == "universal" && Some(&c.id) != best.as_ref())
        .max_by_key(|c| (c.installable, c.score))
        .map(|c| c.id.clone());

    let mut notes = Vec::new();
    match family.id.as_deref() {
        Some(_) => notes.push(format!(
            "Семейство: {} (определено по: {}, уверенность: {}).",
            family.name.as_deref().unwrap_or("?"),
            match family.matched_by.as_str() {
                "architecture" => "архитектуре файла",
                "lineage" => "происхождению из метаданных",
                _ => "имени",
            },
            family.confidence
        )),
        None => notes.push("Семейство модели не распознано: подобраны только универсальные движки.".into()),
    }
    if derivative {
        notes.push("Это модификация (дообучение, слияние, снятая цензура или перекодирование): выбор опирается на архитектуру базовой модели, а не на название.".into());
    }
    match fit {
        "spills" => notes.push("Модель больше видеопамяти, но помещается в VRAM + RAM: нужен движок с выгрузкой.".into()),
        "exceeds" => notes.push("Модель не помещается ни в VRAM, ни в VRAM + свободную RAM: нужен меньший квант, SSD-стриминг или облачный GPU.".into()),
        "no_gpu" => notes.push("Видеокарты нет: решает CPU-движок и размер квантования.".into()),
        _ => {}
    }
    if best.is_some() && best != best_installable {
        notes.push(match &best_installable {
            Some(b) => format!("Лучший движок пока нельзя установить из приложения; сейчас запустится {b}."),
            None => "Подходящий движок пока нельзя установить из приложения.".into(),
        });
    }

    Recommendation {
        task: profile.task.clone(),
        format: profile.format.clone(),
        family,
        derivative,
        fit: fit.to_string(),
        best,
        best_installable,
        fallback,
        ranked,
        cloud,
        rejected,
        notes,
    }
}

fn task_of(raw: &str) -> &'static str {
    let t = raw.to_ascii_lowercase();
    if t.contains("video") {
        "video"
    } else if t.contains("image") || t.contains("diffusion") {
        "image"
    } else if t.contains("audio") || t.contains("speech") || t.contains("tts") || t.contains("music") {
        "audio"
    } else if t.contains("3d") {
        "3d"
    } else if t.contains("vision") || t.contains("vlm") || t.contains("multimodal") {
        "vision"
    } else {
        "text"
    }
}

/// Quantisation hints the file name carries when the header does not (NVFP4, EXL3, AWQ, GPTQ, IQ1_S, ...).
fn quant_from_names(names: &[String]) -> Option<String> {
    let hay = names.iter().map(|n| n.to_ascii_uppercase()).collect::<Vec<_>>().join("|");
    [
        "NVFP4", "MXFP4", "AWQ", "GPTQ", "EXL3", "FP8", "IQ1_S", "IQ1_M", "IQ2_XXS", "IQ2_XS", "IQ2_S", "IQ2_M", "TQ2", "IQ3", "IQ4",
        "Q8_0", "Q6_K", "Q5_K", "Q4_K", "Q4_0", "Q3_K", "Q2_K", "BF16", "F16",
    ]
    .iter()
    .find(|q| hay.contains(*q))
    .map(|q| q.to_string())
}

/// Builds the profile of a registered model: header first, then the names.
/// The advisor judges a model as llama.cpp would run it. A sparse model that is too big for that may still run here
/// on an engine made for such models, so "rent a cloud GPU" is only said when that engine does not help either.
pub fn refine_advice(
    mut advice: crate::advisor::HardwareAdvice, spec: &crate::advisor::ModelSpec, hw: &HardwareSnapshot,
) -> crate::advisor::HardwareAdvice {
    use crate::advisor::CompatibilityLevel::{CloudRecommended, CpuOnly, PartialOffload};
    use crate::backends::polystrata;
    let driver = hw.gpus.iter().find(|g| g.vendor == "nvidia").and_then(|g| g.driver_version.as_deref());
    let memory = hw.ram_total_mb + hw.gpus.iter().map(|g| g.vram_total_mb).max().unwrap_or(0);
    if !spec.is_moe || spec.format != "gguf" || !advice.disk_space_ok || advice.weights_mb > memory
        || !matches!(advice.compatibility, CloudRecommended | CpuOnly | PartialOffload) || !polystrata::supported(driver)
    {
        return advice;
    }
    let profile = ModelProfile {
        task: "text".into(), format: spec.format.clone(), architecture: None, names: vec![spec.name.clone()], lineage: vec![],
        quantization: Some(spec.quantization.clone()), is_moe: Some(true), size_mb: advice.weights_mb, declared_finetune: false,
    };
    let rec = recommend(&Catalog::builtin(), &profile, &Machine::from_hardware(hw), &[]);
    if rec.best_installable.as_deref() != Some(polystrata::ID) {
        return advice;
    }
    advice.compatibility = PartialOffload;
    advice.badge_label = "Запустится на PolyStrata".into();
    advice.summary = format!(
        "Модель (~{:.0} ГБ) больше видеопамяти, но активна только её часть. PolyStrata держит экспертов в оперативной памяти и на диске, приложение предложит установить его.",
        advice.weights_mb as f64 / 1024.0
    );
    advice.recommended_engine = "PolyStrata".into();
    advice.recommended_accelerator = "cuda".into();
    advice.recommended_gpu_layers = -1;
    advice.recommended_context = polystrata::CONTEXT;
    advice.moe_expert_offload = true;
    advice.cloud_recommended = false;
    advice.estimated_tps_range = "~8–25 ток/с".into();
    advice.confidence = "low".into();
    advice
}

pub fn profile_of(model: &ModelRecord) -> ModelProfile {
    let path = Path::new(&model.local_path);
    let mut names = vec![model.display_name.clone()];
    names.extend(model.hf_repo_id.clone());
    if let Some(f) = path.file_name().and_then(|n| n.to_str()) {
        names.push(f.to_string());
    }
    if let Some(d) = path.parent().and_then(|d| d.file_name()).and_then(|n| n.to_str()) {
        names.push(d.to_string());
    }
    let mut lineage = Vec::new();
    let mut architecture = model.architecture.clone();
    let mut quantization = model.quantization.clone();
    let mut is_moe = None;
    let mut declared_finetune = false;
    if model.format.eq_ignore_ascii_case("gguf") {
        let (traits, moe, _, _) = crate::launch::model_spec_traits(path);
        is_moe = Some(moe);
        architecture = traits.architecture.clone().or(architecture);
        quantization = quantization.or(traits.quantization.clone());
        for n in [&traits.base_model, &traits.basename, &traits.finetune].into_iter().flatten() {
            lineage.push(n.clone());
        }
        declared_finetune = traits.finetune.is_some() || traits.base_model.is_some();
        names.extend(traits.name.clone());
    }
    let quantization = quantization.or_else(|| quant_from_names(&names));
    ModelProfile {
        task: task_of(&model.task).into(),
        format: model.format.to_ascii_lowercase(),
        architecture,
        names,
        lineage,
        quantization,
        is_moe,
        size_mb: model.size_bytes.div_ceil(1024 * 1024),
        declared_finetune,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Gpu = (String, String, u64, Option<String>);

    fn gpu(vendor: &str, name: &str, vram: u64, driver: &str) -> Gpu {
        (vendor.into(), name.to_ascii_uppercase(), vram, Some(driver.into()))
    }

    fn pc(os: &'static str, gpus: Vec<Gpu>, ram_gb: u64) -> Machine {
        let vram_mb = gpus.iter().map(|g| g.2).sum();
        Machine { os, gpus, vram_mb, ram_total_mb: ram_gb * 1024, ram_available_mb: ram_gb * 1024 * 3 / 4, cpu_brand: "AMD RYZEN 7 7800X3D".into(), cloud: false }
    }

    fn llm(file: &str, arch: Option<&str>, quant: &str, size_gb: u64) -> ModelProfile {
        ModelProfile {
            task: "text".into(),
            format: "gguf".into(),
            architecture: arch.map(str::to_string),
            names: vec![file.to_string()],
            quantization: Some(quant.into()),
            is_moe: Some(true),
            size_mb: size_gb * 1024,
            ..Default::default()
        }
    }

    fn rec(p: &ModelProfile, m: &Machine) -> Recommendation {
        recommend(&Catalog::builtin(), p, m, &[])
    }

    #[test]
    fn builtin_catalog_is_consistent() {
        let c = Catalog::builtin();
        assert!(c.problems().is_empty(), "{:?}", c.problems());
        assert!(c.engines.iter().any(|e| e.id == "llama.cpp" && e.support == "bundled"));
    }

    #[test]
    fn big_moe_that_spills_prefers_expert_offload_engines_but_needs_a_new_driver() {
        let machine = pc("windows", vec![gpu("nvidia", "RTX 4070", 12288, "576.80")], 32);
        let r = rec(&llm("Qwen3.6-35B-A3B-Q4_K_M.gguf", Some("qwen35moe"), "Q4_K_M", 21), &machine);
        assert_eq!(r.family.id.as_deref(), Some("qwen36-moe"));
        assert_eq!(r.fit, "spills");
        assert!(matches!(r.best.as_deref(), Some("strata") | Some("polystrata") | Some("avalon")), "{:?}", r.best);
        assert_eq!(r.best_installable.as_deref(), Some("llama.cpp"));
        let pos = |id: &str| r.ranked.iter().position(|c| c.id == id).unwrap();
        assert!(pos("strata") < pos("llama.cpp"));
    }

    /// The file this was reported for: 37.4 GB, `qwen4exp`, uncensored, on 8 GB of video memory and 32 GB of RAM.
    #[test]
    fn qwen4_moe_on_a_small_card_gets_polystrata() {
        let mut p = llm("Qwen4-35B-A3B-Q4_K_M.gguf", Some("qwen4exp"), "Q4_K_M", 35);
        p.lineage = vec!["Qwen4-35B-A3B".into(), "UNCENSORED".into()];
        p.declared_finetune = true;
        for free_gb in [8, 14, 24] {
            let mut machine = pc("windows", vec![gpu("nvidia", "RTX 3060 Ti", 8192, "621.47")], 32);
            machine.ram_available_mb = free_gb * 1024;
            let r = rec(&p, &machine);
            assert_eq!(r.family.id.as_deref(), Some("qwen4-moe"));
            assert_eq!(r.best_installable.as_deref(), Some("polystrata"), "{:?}", r.ranked);
            assert!(r.ranked[1].id == "strata", "{:?}", r.ranked);
        }
        // The same architecture field is written by the larger Flash model.
        let big = rec(&llm("Qwen3.8-Flash-Next-IQ2_XS.gguf", Some("qwen4exp"), "IQ2_XS", 70), &pc("windows", vec![gpu("nvidia", "RTX 4070", 12288, "621.47")], 64));
        assert_eq!(big.family.id.as_deref(), Some("qwen-next"));
    }

    #[test]
    fn magnitude_only_fills_the_gaps() {
        let small = pc("windows", vec![gpu("nvidia", "RTX 3060 Ti", 8192, "621.47")], 32);
        // Dense Qwen 3.5: no specialised engine lists its family.
        let mut dense = llm("Qwen3.5-27B-Q4_K_M.gguf", Some("qwen35"), "Q4_K_M", 16);
        dense.is_moe = Some(false);
        let r = rec(&dense, &small);
        assert!(r.ranked.iter().any(|c| c.id == "magnitude" && c.installable), "{:?}", r.rejected);
        assert_eq!(r.best_installable.as_deref(), Some("llama.cpp"), "{:?}", r.ranked);
        // An architecture nobody else knows, too large for the card.
        let r = rec(&llm("Nemotron-3-Nano-30B-Q4_K_M.gguf", Some("nemotron_h_moe"), "Q4_K_M", 18), &small);
        assert_eq!(r.best_installable.as_deref(), Some("magnitude"), "{:?}", r.ranked);
        // A family with its own engine keeps it, and an architecture Magnitude does not run stays without it.
        for (file, arch) in [
            ("Qwen3.6-35B-A3B.gguf", "qwen35moe"), ("Qwen4-35B-A3B.gguf", "qwen4exp"), ("gemma-4-31B.gguf", "gemma4"),
            ("LFM2-24B.gguf", "lfm2moe"), ("Llama-4-Scout.gguf", "llama4"), ("Qwen3-30B-A3B.gguf", "qwen3moe"),
        ] {
            let r = rec(&llm(file, Some(arch), "Q4_K_M", 20), &small);
            assert!(r.ranked.iter().all(|c| c.id != "magnitude"), "{file}: {:?}", r.ranked);
        }
    }

    #[test]
    fn a_model_that_fits_does_not_need_the_specialists() {
        let machine = pc("windows", vec![gpu("nvidia", "RTX 4090", 24576, "576.80")], 64);
        let r = rec(&llm("Qwen3.6-35B-A3B-Q4_K_M.gguf", Some("qwen35moe"), "Q4_K_M", 14), &machine);
        assert_eq!(r.fit, "fits");
        assert_eq!(r.best.as_deref(), Some("llama.cpp"));
    }

    #[test]
    fn uncensored_finetune_keeps_the_base_family_through_the_architecture() {
        let machine = pc("windows", vec![gpu("nvidia", "RTX 4070", 12288, "576.80")], 32);
        let mut p = llm("Cthulhu-Unfiltered-RP-35B-Q4_K_M.gguf", Some("qwen35moe"), "Q4_K_M", 21);
        p.declared_finetune = true;
        let r = rec(&p, &machine);
        assert_eq!(r.family.id.as_deref(), Some("qwen36-moe"), "the name says nothing, the architecture does");
        assert_eq!(r.family.matched_by, "architecture");
        assert!(r.derivative);
        assert!(r.ranked.iter().any(|c| c.id == "strata"));
        assert!(r.notes.iter().any(|n| n.contains("модификация")));
    }

    #[test]
    fn lineage_in_the_file_beats_a_misleading_generic_architecture() {
        let machine = pc("linux", vec![gpu("nvidia", "RTX 4070", 12288, "576.80")], 32);
        let mut p = llm("my-merge-Q4_K_M.gguf", Some("qwen3moe"), "Q4_K_M", 21);
        p.lineage = vec!["Qwen3.6-35B-A3B".into()];
        p.declared_finetune = true;
        let r = rec(&p, &machine);
        assert_eq!(r.family.id.as_deref(), Some("qwen36-moe"));
        assert_eq!(r.family.matched_by, "lineage");
    }

    #[test]
    fn a_name_alone_is_accepted_but_marked_low_and_penalised_for_family_locked_engines() {
        let machine = pc("windows", vec![gpu("nvidia", "RTX 4070", 12288, "576.80")], 32);
        let r = rec(&llm("Qwen4-35B-A3B-abliterated-Q4_K_M.gguf", None, "Q4_K_M", 21), &machine);
        assert_eq!(r.family.id.as_deref(), Some("qwen4-moe"));
        assert_eq!(r.family.confidence, "low");
        assert!(r.derivative);
        assert!(r.ranked.iter().find(|c| c.id == "avalon").unwrap().caveats.iter().any(|c| c.contains("угадано")));
    }

    #[test]
    fn unknown_family_gets_only_universal_engines() {
        let machine = pc("windows", vec![gpu("nvidia", "RTX 4070", 12288, "576.80")], 32);
        let r = rec(&llm("some-brand-new-model-7B-Q4_K_M.gguf", Some("brandnewarch"), "Q4_K_M", 5), &machine);
        assert!(r.family.id.is_none());
        assert!(r.rejected.iter().any(|x| x.id == "strata" && x.reason.contains("не определено")));
        assert_eq!(r.best.as_deref(), Some("llama.cpp"));
    }

    #[test]
    fn extreme_low_bit_quants_go_to_ik_llama() {
        let machine = pc("linux", vec![gpu("nvidia", "RTX 3090", 24576, "570.10")], 64);
        let r = rec(&llm("Llama-4-Q2-IQ1_S.gguf", Some("llama"), "IQ1_S", 12), &machine);
        assert_eq!(r.best.as_deref(), Some("ik_llama.cpp"));
        assert_eq!(r.best_installable.as_deref(), Some("llama.cpp"));
        let amd = pc("linux", vec![gpu("amd", "RX 7900 XT", 20480, "24.1")], 64);
        assert!(rec(&llm("Llama-4-IQ1_S.gguf", Some("llama"), "IQ1_S", 12), &amd).rejected.iter().any(|x| x.id == "ik_llama.cpp"));
    }

    #[test]
    fn hardware_gates_are_enforced() {
        let old_driver = pc("windows", vec![gpu("nvidia", "RTX 3060", 12288, "535.98")], 32);
        let r = rec(&llm("Qwen4-35B-A3B-Q4_K_M.gguf", Some("qwen4moe"), "Q4_K_M", 21), &old_driver);
        assert!(r.rejected.iter().any(|x| x.id == "basalt" && x.reason.contains("драйвер")), "{:?}", r.rejected);
        let fresh = pc("windows", vec![gpu("nvidia", "RTX 5070", 12288, "591.10")], 32);
        let r = rec(&llm("Qwen4-35B-A3B-Q4_K_M.gguf", Some("qwen4moe"), "Q4_K_M", 21), &fresh);
        assert!(r.ranked.iter().any(|c| c.id == "basalt"));
        let mac = pc("macos", vec![gpu("apple", "M3 MAX", 98304, "")], 96);
        let r = rec(&llm("DeepSeek-V4-Flash-Q4_K_M.gguf", Some("deepseek2"), "Q4_K_M", 80), &mac);
        assert!(r.rejected.iter().any(|x| x.id == "exllamav3"));
        assert!(r.ranked.iter().any(|c| c.id == "ds4"));
        let small = pc("macos", vec![gpu("apple", "M2", 16384, "")], 16);
        let r = rec(&llm("DeepSeek-V4-Flash-Q4_K_M.gguf", Some("deepseek2"), "Q4_K_M", 8), &small);
        assert!(r.rejected.iter().any(|x| x.id == "ds4" && x.reason.contains("RAM")));
    }

    #[test]
    fn tensorfold_refuses_the_quants_it_cannot_read() {
        let machine = pc("linux", vec![gpu("nvidia", "RTX 5090", 32768, "590.10")], 64);
        let r = rec(&llm("Qwen3.6-35B-A3B-NVFP4.gguf", Some("qwen35moe"), "NVFP4", 20), &machine);
        assert!(r.rejected.iter().any(|x| x.id == "tensorfold" && x.reason.contains("NVFP4")));
    }

    #[test]
    fn exl3_weights_need_exllamav3_and_llama_cpp_cannot_be_the_fallback() {
        let machine = pc("windows", vec![gpu("nvidia", "RTX 4090", 24576, "576.80")], 64);
        let mut p = llm("Llama-3.3-70B-exl3-4.0bpw", Some("llama"), "EXL3", 36);
        p.format = "exl3".into();
        p.is_moe = Some(false);
        let r = rec(&p, &machine);
        assert_eq!(r.best.as_deref(), Some("exllamav3"));
        assert_eq!(r.best_installable, None);
        assert!(r.rejected.iter().any(|x| x.id == "llama.cpp" && x.reason.contains("формат")));
        assert!(r.notes.iter().any(|n| n.contains("нельзя установить")));
    }

    #[test]
    fn video_on_a_weak_gpu_goes_to_wangp_and_server_engines_are_listed_separately() {
        let machine = pc("windows", vec![gpu("nvidia", "RTX 3060", 8192, "576.80")], 32);
        let p = ModelProfile {
            task: "video".into(),
            format: "safetensors".into(),
            names: vec!["Wan2.2-T2V-A14B".into()],
            size_mb: 28 * 1024,
            ..Default::default()
        };
        let r = rec(&p, &machine);
        assert_eq!(r.family.id.as_deref(), Some("wan"));
        assert_eq!(r.best.as_deref(), Some("wangp"));
        assert!(r.cloud.iter().any(|c| c.id == "xdit" || c.id == "vllm-omni"));
        assert!(r.ranked.iter().all(|c| c.role != "cloud"));
    }

    #[test]
    fn image_models_default_to_stable_diffusion_cpp_with_nunchaku_for_small_nvidia_cards() {
        let machine = pc("windows", vec![gpu("nvidia", "RTX 4060", 8192, "576.80")], 32);
        let p = ModelProfile { task: "image".into(), format: "safetensors".into(), names: vec!["FLUX.1-dev".into()], size_mb: 23 * 1024, ..Default::default() };
        let r = rec(&p, &machine);
        assert_eq!(r.family.id.as_deref(), Some("flux"));
        let top: Vec<_> = r.ranked.iter().take(3).map(|c| c.id.as_str()).collect();
        assert!(top.contains(&"stable-diffusion.cpp"), "{top:?}");
    }

    /// A GGUF header the way a fine-tuner's tools write it: its own file name, the base model's architecture and lineage.
    fn write_gguf(path: &std::path::Path, strings: &[(&str, &str)], ints: &[(&str, u32)]) {
        use std::io::Write;
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(b"GGUF").unwrap();
        f.write_all(&3u32.to_le_bytes()).unwrap();
        f.write_all(&0u64.to_le_bytes()).unwrap();
        f.write_all(&((strings.len() + ints.len()) as u64).to_le_bytes()).unwrap();
        let key = |f: &mut std::fs::File, k: &str| {
            f.write_all(&(k.len() as u64).to_le_bytes()).unwrap();
            f.write_all(k.as_bytes()).unwrap();
        };
        for (k, v) in strings {
            key(&mut f, k);
            f.write_all(&8u32.to_le_bytes()).unwrap();
            f.write_all(&(v.len() as u64).to_le_bytes()).unwrap();
            f.write_all(v.as_bytes()).unwrap();
        }
        for (k, v) in ints {
            key(&mut f, k);
            f.write_all(&4u32.to_le_bytes()).unwrap();
            f.write_all(&v.to_le_bytes()).unwrap();
        }
    }

    fn record(path: &std::path::Path, display: &str, size_gb: u64) -> ModelRecord {
        ModelRecord {
            id: "m1".into(),
            display_name: display.into(),
            hf_repo_id: None,
            hf_revision: None,
            task: "text-generation".into(),
            format: "gguf".into(),
            architecture: None,
            quantization: None,
            params_billion: None,
            context_length: None,
            size_bytes: size_gb * 1024 * 1024 * 1024,
            sha256: String::new(),
            local_path: path.to_string_lossy().into_owned(),
            verified: false,
            source: "local_import".into(),
            license: None,
            description: None,
            engine_hint: String::new(),
            created_at_ms: 0,
        }
    }

    #[test]
    fn a_real_header_of_an_abliterated_quant_resolves_to_the_base_family() {
        let dir = tempfile::tempdir().unwrap();
        // Nothing in the file name or display name says "Qwen": only the header does.
        let path = dir.path().join("Nightshade-v3-heretic-i1-Q4_K_M.gguf");
        write_gguf(
            &path,
            &[
                ("general.architecture", "qwen35moe"),
                ("general.name", "Nightshade v3"),
                ("general.basename", "Qwen3.6-35B-A3B"),
                ("general.finetune", "heretic"),
                ("general.base_model.0.name", "Qwen3.6 35B A3B"),
            ],
            &[("general.file_type", 15), ("qwen35moe.expert_count", 128), ("qwen35moe.expert_used_count", 8)],
        );
        let profile = profile_of(&record(&path, "Nightshade v3", 21));
        assert_eq!(profile.architecture.as_deref(), Some("qwen35moe"));
        assert_eq!(profile.quantization.as_deref(), Some("Q4_K_M"));
        assert_eq!(profile.is_moe, Some(true));
        assert!(profile.declared_finetune);
        assert!(profile.lineage.iter().any(|l| l.contains("Qwen3.6")));

        let machine = pc("windows", vec![gpu("nvidia", "RTX 4070", 12288, "576.80")], 32);
        let r = rec(&profile, &machine);
        assert_eq!(r.family.id.as_deref(), Some("qwen36-moe"));
        assert_eq!(r.family.confidence, "high", "architecture and lineage agree");
        assert!(r.derivative);
        assert!(r.ranked.iter().any(|c| c.id == "strata"), "{:?}", r.rejected);
    }

    #[test]
    fn a_header_without_any_lineage_still_works_through_the_architecture() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mystery.gguf");
        write_gguf(&path, &[("general.architecture", "gemma3")], &[("general.file_type", 7)]);
        let profile = profile_of(&record(&path, "mystery", 8));
        let machine = pc("windows", vec![gpu("nvidia", "RTX 4090", 24576, "576.80")], 64);
        let r = rec(&profile, &machine);
        assert_eq!(r.family.id.as_deref(), Some("gemma"));
        assert_eq!(r.family.matched_by, "architecture");
        assert_eq!(r.best.as_deref(), Some("llama.cpp"));
    }

    #[test]
    fn a_broken_user_catalog_is_ignored_with_a_message() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("engines.json"), "{ not json").unwrap();
        let (c, warn) = Catalog::load(dir.path());
        assert!(warn.is_some());
        assert!(!c.engines.is_empty());
        let mut broken = Catalog::builtin();
        broken.rules[0].engines.push("no-such-engine".into());
        std::fs::write(dir.path().join("engines.json"), serde_json::to_string(&broken).unwrap()).unwrap();
        assert!(Catalog::load(dir.path()).1.unwrap().contains("no-such-engine"));
        let mut ok = Catalog::builtin();
        ok.updated = "custom".into();
        std::fs::write(dir.path().join("engines.json"), serde_json::to_string(&ok).unwrap()).unwrap();
        let (c, warn) = Catalog::load(dir.path());
        assert!(warn.is_none());
        assert_eq!(c.updated, "custom");
    }
}
