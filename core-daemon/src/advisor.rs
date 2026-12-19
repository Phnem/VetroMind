use crate::config::{AppSettings, PerformanceProfile};
use crate::gguf::bits_per_weight;
use crate::hardware::HardwareSnapshot;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelSpec {
    pub name: String,
    pub task: String, // "text-generation" | "text-to-image" | "text-to-video" | "audio"
    pub format: String, // "gguf" | "safetensors" | "diffusers"
    pub quantization: String,
    pub weights_size_bytes: Option<u64>,
    pub params_billion: Option<f32>,
    pub is_moe: bool,
    pub active_params_billion: Option<f32>,
    pub context_length: u32,
    pub block_count: Option<u32>,
    /// From the file itself; a typical model is assumed without it.
    #[serde(default)]
    pub kv_values_per_token: Option<u32>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompatibilityLevel {
    FitsInVram,
    PartialOffload,
    CpuOnly,
    CloudRecommended,
    Incompatible,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudOfferRecommendation {
    pub tier: String, // "cheapest" | "optimal" | "fastest"
    pub title: String,
    pub gpu_name: String,
    pub gpu_count: u32,
    pub vram_total_gb: u32,
    pub hourly_rate_usd: f64,
    pub estimated_session_usd: f64,
    pub estimated_tps_range: String,
    pub confidence: String,  // "high" | "medium" | "low"
    pub rental_type: String, // "on_demand" | "interruptible"
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareAdvice {
    pub compatibility: CompatibilityLevel,
    pub badge_label: String,
    pub summary: String,
    pub recommended_engine: String,
    pub recommended_accelerator: String,
    pub recommended_quantization: String,
    pub recommended_gpu_layers: i32, // -1 = all layers on GPU, 0 = CPU only, N = partial
    pub recommended_context: u32,
    pub recommended_threads: u32,
    pub weights_mb: u64,
    pub kv_cache_mb: u64,
    pub runtime_overhead_mb: u64,
    pub total_required_mb: u64,
    pub available_vram_budget_mb: u64,
    pub available_ram_budget_mb: u64,
    pub estimated_tps_range: String,
    pub confidence: String,
    pub disk_space_ok: bool,
    pub cloud_recommended: bool,
    pub cloud_tiers: Vec<CloudOfferRecommendation>,
    /// Mixture-of-experts model whose expert tensors stay in system RAM (`--cpu-moe`) while attention,
    /// shared layers and the KV cache live on the GPU.
    #[serde(default)]
    pub moe_expert_offload: bool,
}

/// Детерминированный Hardware Advisor (док. 02, раздел 7; док. 03, раздел 7).
/// Рассчитывает веса, KV-cache, служебные буферы и выдаёт честный прогноз с уровнем уверенности.
pub fn evaluate_model(
    spec: &ModelSpec,
    hw: &HardwareSnapshot,
    settings: &AppSettings,
) -> HardwareAdvice {
    evaluate(spec, hw, settings, true)
}

/// A registered model already occupies disk space. Do not charge it for a
/// second download during launch.
pub fn evaluate_installed(
    spec: &ModelSpec,
    hw: &HardwareSnapshot,
    settings: &AppSettings,
) -> HardwareAdvice {
    evaluate(spec, hw, settings, false)
}

fn evaluate(
    spec: &ModelSpec,
    hw: &HardwareSnapshot,
    settings: &AppSettings,
    downloading: bool,
) -> HardwareAdvice {
    let profile = settings.profile;

    // 1. Оценка размера весов в МБ
    let weights_mb = if let Some(bytes) = spec.weights_size_bytes.filter(|&b| b > 0) {
        bytes.div_ceil(1024 * 1024)
    } else {
        let params_b = spec.params_billion.unwrap_or(7.0);
        let bpw = bits_per_weight(&spec.quantization);
        ((params_b as f64 * bpw as f64 / 8.0) * 1024.0).round() as u64
    };

    // 2. Контекстное окно с учётом профиля и ручного переопределения
    let mut target_ctx = settings.manual_context_length.unwrap_or_else(|| {
        let base = spec.context_length.max(2048);
        match profile {
            PerformanceProfile::Speed => base.min(4096),
            PerformanceProfile::Balanced => base.min(8192),
            PerformanceProfile::Quality => base.min(16384),
        }
    });

    // 3. Оценка KV-cache в МБ (учитывая GQA и kv_cache_quant)
    let layers = spec.block_count.filter(|&n| n > 0).unwrap_or_else(|| {
        let p = spec.params_billion.unwrap_or(7.0);
        if p <= 3.5 {
            28
        } else if p <= 9.0 {
            32
        } else if p <= 16.0 {
            40
        } else if p <= 36.0 {
            64
        } else {
            80
        }
    });
    let kv_bytes_per_elem: f64 = match settings.kv_cache_quant.as_str() {
        "q4_0" => 0.55,
        "q8_0" => 1.05,
        _ => 2.0,
    };
    // Типичное GQA: ~8 kv-голов * 128 dim * 2 (K+V)
    let kv_bytes_per_token = spec.kv_values_per_token.map_or((layers as f64) * 8.0 * 128.0 * 2.0, f64::from) * kv_bytes_per_elem;
    let kv_mb = |ctx: u32| ((kv_bytes_per_token * ctx as f64) / (1024.0 * 1024.0)).ceil() as u64;
    let mut kv_cache_mb = kv_mb(target_ctx);

    // 4. Активации + CUDA/Vulkan граф + служебные буферы
    let runtime_overhead_mb = if spec.task.contains("video") {
        2400
    } else if spec.task.contains("image") {
        1400
    } else {
        (512 + weights_mb / 12).min(2048)
    };

    // 5. Доступный бюджет VRAM и RAM с учётом настроек пользователя
    let limit_pct = settings.vram_limit_percent.clamp(25, 95) as u64;
    let dnd_factor: u64 = if settings.do_not_disturb { 70 } else { 100 };

    let primary_gpu = hw.primary_gpu();
    let total_vram_mb = primary_gpu.map(|g| g.vram_total_mb).unwrap_or(0);
    let free_vram_mb = primary_gpu.map(|g| g.vram_free_mb).unwrap_or(0);
    let cpu_only = settings.preferred_accelerator == "cpu" || settings.manual_gpu_layers == Some(0);
    let effective_vram_budget = if !cpu_only && total_vram_mb > 0 {
        let capped = (total_vram_mb * limit_pct / 100)
            .min(free_vram_mb)
            .saturating_sub(450);
        capped * dnd_factor / 100
    } else {
        0
    };

    // Agent work and long chats need room: take more context while the model still fits the GPU whole.
    if settings.manual_context_length.is_none() && spec.kv_values_per_token.is_some() && profile != PerformanceProfile::Speed {
        let roomy = [32768, 24576, 16384, 12288].into_iter()
            .find(|&ctx| ctx <= spec.context_length && weights_mb + kv_mb(ctx) + runtime_overhead_mb <= effective_vram_budget * 95 / 100);
        if let Some(ctx) = roomy.filter(|&ctx| ctx > target_ctx) {
            target_ctx = ctx;
            kv_cache_mb = kv_mb(ctx);
        }
    }
    let total_required_mb = weights_mb + kv_cache_mb + runtime_overhead_mb;

    let effective_ram_budget = (hw.ram_available_mb.saturating_sub(2048)) * dnd_factor / 100;

    // 6. Выбор движка и ускорителя
    let recommended_engine = if settings.preferred_engine != "auto" {
        settings.preferred_engine.clone()
    } else if spec.format == "gguf" || spec.task == "text-generation" {
        "llama_cpp".to_string()
    } else {
        "localai".to_string()
    };

    let recommended_accelerator = if settings.preferred_accelerator != "auto" {
        settings.preferred_accelerator.clone()
    } else if hw.available_accelerators.iter().any(|a| a == "cuda") {
        "cuda".to_string()
    } else if hw.available_accelerators.iter().any(|a| a == "metal") {
        "metal".to_string()
    } else if hw.available_accelerators.iter().any(|a| a == "rocm") {
        "rocm".to_string()
    } else if hw.available_accelerators.iter().any(|a| a == "vulkan") {
        "vulkan".to_string()
    } else {
        "cpu".to_string()
    };

    let recommended_threads = settings.manual_threads.unwrap_or_else(|| {
        let phys = hw.cpu.physical_cores as u32;
        if settings.do_not_disturb {
            (phys / 2).max(2)
        } else {
            phys.max(2)
        }
    });

    // 7. Проверка места на диске (требуется >= 1.15x веса для безопасного .part и распаковки)
    let required_disk_bytes =
        ((u128::from(weights_mb) * 1024 * 1024 * 115 / 100).min(u128::from(u64::MAX))) as u64;
    let disk_space_ok = !downloading
        || hw.storage.available_bytes == 0
        || hw.storage.available_bytes >= required_disk_bytes;

    // Reserve the entire KV cache and backend buffers before assigning
    // whole layers. Rounding up here would overcommit a busy GPU.
    let max_layers = (effective_vram_budget
        .saturating_sub(kv_cache_mb + runtime_overhead_mb)
        .saturating_mul(u64::from(layers))
        / weights_mb.max(1))
    .min(u64::from(layers));
    let offloaded_layers = settings
        .manual_gpu_layers
        .filter(|&n| n >= 0)
        .map_or(max_layers, |n| max_layers.min(n as u64));
    let gpu_weights =
        (u128::from(weights_mb) * u128::from(offloaded_layers) / u128::from(layers)) as u64;
    let ram_weights = weights_mb.saturating_sub(gpu_weights);

    // 8. Вынесение вердикта совместимости и расчёт gpu_layers
    let (mut compatibility, mut badge_label, mut summary, mut gpu_layers, mut tps_range, mut confidence, mut cloud_recommended) =
        if !disk_space_ok {
            (
                CompatibilityLevel::Incompatible,
                "Мало места на диске".to_string(),
                format!(
                    "Требуется ~{:.1} ГБ свободного места, доступно {:.1} ГБ.",
                    required_disk_bytes as f64 / 1e9,
                    hw.storage.available_bytes as f64 / 1e9
                ),
                0,
                "—".to_string(),
                "high".to_string(),
                true,
            )
        } else if effective_vram_budget >= total_required_mb
            && offloaded_layers == u64::from(layers)
        {
            let est_low = estimate_gpu_tps(weights_mb, spec.is_moe, total_vram_mb, 0.75);
            let est_high = estimate_gpu_tps(weights_mb, spec.is_moe, total_vram_mb, 1.25);
            (
                CompatibilityLevel::FitsInVram,
                "Поместится в VRAM".to_string(),
                format!(
                    "Модель полностью разместится на GPU (~{:.1} ГБ из {:.1} ГБ доступного бюджета VRAM).",
                    total_required_mb as f64 / 1024.0,
                    effective_vram_budget as f64 / 1024.0
                ),
                settings.manual_gpu_layers.unwrap_or(-1),
                format!("~{:.0}–{:.0} ток/с", est_low, est_high),
                "medium".to_string(),
                false,
            )
        } else if offloaded_layers > 0
            && effective_ram_budget >= ram_weights
            && spec.format == "gguf"
        {
            let gpu_share = offloaded_layers as f64 / layers as f64;
            let est_low = (4.0 + gpu_share * 14.0).max(2.0);
            let est_high = (8.0 + gpu_share * 24.0).max(5.0);
            (
                CompatibilityLevel::PartialOffload,
                "Частичный GPU offload".to_string(),
                format!(
                    "Частичная загрузка (~{:.1} ГБ нужно, бюджет GPU ~{:.1} ГБ). ~{} из {} слоёв уйдут на GPU, остальное в RAM.",
                    total_required_mb as f64 / 1024.0,
                    effective_vram_budget as f64 / 1024.0,
                    offloaded_layers,
                    layers
                ),
                offloaded_layers as i32,
                format!("~{:.0}–{:.0} ток/с", est_low, est_high),
                "low".to_string(),
                total_required_mb > effective_vram_budget * 2,
            )
        } else if effective_ram_budget >= total_required_mb && spec.format == "gguf" {
            let speed_low = (28.0 / (weights_mb as f64 / 1024.0).max(1.0)).clamp(1.0, 18.0);
            let speed_high = (speed_low * 1.6).min(30.0);
            let heavy = total_required_mb > 14_000;
            (
                if heavy {
                    CompatibilityLevel::CloudRecommended
                } else {
                    CompatibilityLevel::CpuOnly
                },
                if heavy {
                    "Лучше в облаке".to_string()
                } else {
                    "Только CPU".to_string()
                },
                format!(
                    "Запуск возможен в системной RAM (~{:.1} ГБ из {:.1} ГБ свободных). Скорость на CPU будет невысокой.",
                    total_required_mb as f64 / 1024.0,
                    effective_ram_budget as f64 / 1024.0
                ),
                0,
                format!("~{:.1}–{:.1} ток/с", speed_low, speed_high),
                "low".to_string(),
                heavy,
            )
        } else {
            (
                CompatibilityLevel::CloudRecommended,
                "Требуется Cloud GPU".to_string(),
                format!(
                    "Локальной памяти недостаточно (~{:.1} ГБ требуется, доступно {:.1} ГБ VRAM + {:.1} ГБ RAM). Рекомендуется аренда облачного GPU.",
                    total_required_mb as f64 / 1024.0,
                    effective_vram_budget as f64 / 1024.0,
                    effective_ram_budget as f64 / 1024.0
                ),
                0,
                "Локально недоступно".to_string(),
                "high".to_string(),
                true,
            )
        };

    // A sparse model only touches a few experts per token. Keeping the expert tensors in RAM (memory-mapped, so
    // they may even exceed free RAM) and only the dense part on the GPU turns "needs a cloud GPU" into a local
    // run. Judging it by its total weight, as for a dense model, would refuse something that runs fine.
    let mut moe_expert_offload = false;
    if spec.is_moe && spec.format == "gguf" && disk_space_ok && gpu_layers <= 0
        && matches!(compatibility, CompatibilityLevel::CloudRecommended | CompatibilityLevel::CpuOnly | CompatibilityLevel::PartialOffload)
    {
        if let (Some(active), Some(total)) = (spec.active_params_billion, spec.params_billion) {
            if total > 0.0 && active > 0.0 && active < total && effective_vram_budget > 0 {
                // Attention + shared tensors + embeddings: well above the active share, never below ~1 GB.
                let hot_mb = ((weights_mb as f64 * f64::from(active / total) * 1.35) as u64).max(1024);
                // Compute buffers stay small when the experts do not run on the GPU.
                let gpu_needs = hot_mb + kv_cache_mb + runtime_overhead_mb.min(1024);
                let ram_total = hw.ram_total_mb.max(1);
                if effective_vram_budget >= gpu_needs && weights_mb <= ram_total * 115 / 100 {
                    moe_expert_offload = true;
                    compatibility = CompatibilityLevel::PartialOffload;
                    badge_label = "MoE: эксперты в RAM".to_string();
                    summary = format!(
                        "Разреженная модель: ~{:.1} из {:.0} млрд параметров активны на токен. На GPU уйдут внимание, общие слои и KV-кэш (~{:.1} ГБ), эксперты (~{:.1} ГБ) останутся в оперативной памяти и подгружаются через mmap.",
                        active, total, gpu_needs as f64 / 1024.0, weights_mb.saturating_sub(hot_mb) as f64 / 1024.0
                    );
                    gpu_layers = -1;
                    tps_range = "~8–25 ток/с".to_string();
                    confidence = "low".to_string();
                    cloud_recommended = false;
                }
            }
        }
    }

    let recommended_quantization = recommend_quant(spec, effective_vram_budget, profile);
    let cloud_tiers =
        build_cloud_tiers(total_required_mb, settings.cloud_default_time_limit_minutes);

    HardwareAdvice {
        compatibility,
        badge_label,
        summary,
        recommended_engine,
        recommended_accelerator: if gpu_layers == 0 {
            "cpu".into()
        } else {
            recommended_accelerator
        },
        recommended_quantization,
        recommended_gpu_layers: gpu_layers,
        recommended_context: target_ctx,
        recommended_threads,
        weights_mb,
        kv_cache_mb,
        runtime_overhead_mb,
        total_required_mb,
        available_vram_budget_mb: effective_vram_budget,
        available_ram_budget_mb: effective_ram_budget,
        estimated_tps_range: tps_range,
        confidence,
        disk_space_ok,
        cloud_recommended,
        cloud_tiers,
        moe_expert_offload,
    }
}

fn estimate_gpu_tps(weights_mb: u64, is_moe: bool, vram_mb: u64, scale: f64) -> f64 {
    // Грубая оценка по пропускной способности памяти класса GPU (с явной маркировкой confidence = medium)
    let bw_gb_s = if vram_mb >= 24_000 {
        900.0
    } else if vram_mb >= 12_000 {
        500.0
    } else {
        400.0
    };
    let effective_gb = (weights_mb as f64 / 1024.0).max(0.8) * if is_moe { 0.45 } else { 1.0 };
    ((bw_gb_s * 0.58 / effective_gb) * scale).clamp(4.0, 220.0)
}

fn recommend_quant(spec: &ModelSpec, vram_budget_mb: u64, profile: PerformanceProfile) -> String {
    if !spec.quantization.is_empty() && spec.quantization != "auto" {
        return spec.quantization.clone();
    }
    let params = spec.params_billion.unwrap_or(7.0);
    if vram_budget_mb == 0 {
        return "Q4_K_M".to_string();
    }
    let q8_mb = (params * 1024.0 * 1.08) as u64;
    let q6_mb = (params * 1024.0 * 0.85) as u64;
    let q5_mb = (params * 1024.0 * 0.72) as u64;
    let q4_mb = (params * 1024.0 * 0.62) as u64;

    match profile {
        PerformanceProfile::Quality => {
            if vram_budget_mb > q8_mb + 1800 {
                "Q8_0"
            } else if vram_budget_mb > q6_mb + 1600 {
                "Q6_K"
            } else if vram_budget_mb > q5_mb + 1400 {
                "Q5_K_M"
            } else {
                "Q4_K_M"
            }
        }
        PerformanceProfile::Speed => {
            if vram_budget_mb > q4_mb + 1200 {
                "Q4_K_M"
            } else {
                "IQ4_XS"
            }
        }
        PerformanceProfile::Balanced => {
            if vram_budget_mb > q5_mb + 1600 {
                "Q5_K_M"
            } else if vram_budget_mb > q4_mb + 1200 {
                "Q4_K_M"
            } else {
                "IQ4_XS"
            }
        }
    }
    .to_string()
}

/// Три облачных предложения: «Самый дешёвый», «Оптимальный», «Самый быстрый» (док. 02, раздел 6-7)
pub fn build_cloud_tiers(
    total_required_mb: u64,
    default_limit_minutes: u32,
) -> Vec<CloudOfferRecommendation> {
    let req_gb = ((total_required_mb as f64) / 1024.0).ceil() as u32;
    let hours = (default_limit_minutes.max(30) as f64) / 60.0;

    if req_gb <= 22 {
        vec![
            CloudOfferRecommendation {
                tier: "cheapest".into(),
                title: "Самый дешёвый".into(),
                gpu_name: "RTX 3090 / 4090 (Interruptible)".into(),
                gpu_count: 1,
                vram_total_gb: 24,
                hourly_rate_usd: 0.24,
                estimated_session_usd: (0.24 * hours * 100.0).round() / 100.0,
                estimated_tps_range: "~45–85 ток/с".into(),
                confidence: "medium".into(),
                rental_type: "interruptible".into(),
                notes: "Прерываемый инстанс: ниже цена, но может быть остановлен провайдером. Диск и трафик оплачиваются отдельно.".into(),
            },
            CloudOfferRecommendation {
                tier: "optimal".into(),
                title: "Оптимальный".into(),
                gpu_name: "RTX 4090 (On-Demand)".into(),
                gpu_count: 1,
                vram_total_gb: 24,
                hourly_rate_usd: 0.42,
                estimated_session_usd: (0.42 * hours * 100.0).round() / 100.0,
                estimated_tps_range: "~65–110 ток/с".into(),
                confidence: "medium".into(),
                rental_type: "on_demand".into(),
                notes: "Стабильная аренда On-Demand с хорошим балансом цены и пропускной способности памяти.".into(),
            },
            CloudOfferRecommendation {
                tier: "fastest".into(),
                title: "Самый быстрый".into(),
                gpu_name: "RTX 5090 / H100 SXM".into(),
                gpu_count: 1,
                vram_total_gb: 32,
                hourly_rate_usd: 0.95,
                estimated_session_usd: (0.95 * hours * 100.0).round() / 100.0,
                estimated_tps_range: "~120–190 ток/с".into(),
                confidence: "low".into(),
                rental_type: "on_demand".into(),
                notes: "Максимальная скорость генерации и запас VRAM под длинный контекст.".into(),
            },
        ]
    } else if req_gb <= 44 {
        vec![
            CloudOfferRecommendation {
                tier: "cheapest".into(),
                title: "Самый дешёвый".into(),
                gpu_name: "2× RTX 3090 (Interruptible)".into(),
                gpu_count: 2,
                vram_total_gb: 48,
                hourly_rate_usd: 0.46,
                estimated_session_usd: (0.46 * hours * 100.0).round() / 100.0,
                estimated_tps_range: "~25–45 ток/с".into(),
                confidence: "low".into(),
                rental_type: "interruptible".into(),
                notes: "Две GPU: учитывается меж-GPU обмен PCIe; возможна остановка interruptible-аренды.".into(),
            },
            CloudOfferRecommendation {
                tier: "optimal".into(),
                title: "Оптимальный".into(),
                gpu_name: "A6000 / L40S 48GB".into(),
                gpu_count: 1,
                vram_total_gb: 48,
                hourly_rate_usd: 0.78,
                estimated_session_usd: (0.78 * hours * 100.0).round() / 100.0,
                estimated_tps_range: "~35–60 ток/с".into(),
                confidence: "medium".into(),
                rental_type: "on_demand".into(),
                notes: "Одна GPU на 48 ГБ без потерь на меж-GPU пересылки.".into(),
            },
            CloudOfferRecommendation {
                tier: "fastest".into(),
                title: "Самый быстрый".into(),
                gpu_name: "H100 80GB SXM".into(),
                gpu_count: 1,
                vram_total_gb: 80,
                hourly_rate_usd: 2.15,
                estimated_session_usd: (2.15 * hours * 100.0).round() / 100.0,
                estimated_tps_range: "~85–140 ток/с".into(),
                confidence: "medium".into(),
                rental_type: "on_demand".into(),
                notes: "Высокая пропускная способность HBM3 и большой запас под контекст.".into(),
            },
        ]
    } else {
        vec![
            CloudOfferRecommendation {
                tier: "cheapest".into(),
                title: "Самый дешёвый".into(),
                gpu_name: "A100 80GB PCIe (Interruptible)".into(),
                gpu_count: 1,
                vram_total_gb: 80,
                hourly_rate_usd: 1.05,
                estimated_session_usd: (1.05 * hours * 100.0).round() / 100.0,
                estimated_tps_range: "~22–40 ток/с".into(),
                confidence: "low".into(),
                rental_type: "interruptible".into(),
                notes: "Минимальная ставка для 80 ГБ VRAM; прерываемая аренда.".into(),
            },
            CloudOfferRecommendation {
                tier: "optimal".into(),
                title: "Оптимальный".into(),
                gpu_name: "H100 80GB SXM".into(),
                gpu_count: 1,
                vram_total_gb: 80,
                hourly_rate_usd: 2.15,
                estimated_session_usd: (2.15 * hours * 100.0).round() / 100.0,
                estimated_tps_range: "~45–80 ток/с".into(),
                confidence: "medium".into(),
                rental_type: "on_demand".into(),
                notes: "Оптимальное соотношение скорости и стоимости для крупных моделей.".into(),
            },
            CloudOfferRecommendation {
                tier: "fastest".into(),
                title: "Самый быстрый".into(),
                gpu_name: "2× H100 80GB NVLink".into(),
                gpu_count: 2,
                vram_total_gb: 160,
                hourly_rate_usd: 4.30,
                estimated_session_usd: (4.30 * hours * 100.0).round() / 100.0,
                estimated_tps_range: "~85–140 ток/с".into(),
                confidence: "low".into(),
                rental_type: "on_demand".into(),
                notes: "Максимальный запас памяти и высокая скорость при длинном контексте.".into(),
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::{CpuInfo, DiskInfo, GpuInfo};

    fn sample_hw(vram_mb: u64, ram_avail_mb: u64) -> HardwareSnapshot {
        HardwareSnapshot {
            os: "windows".into(),
            arch: "x86_64".into(),
            cpu: CpuInfo {
                brand: "Ryzen 5 5600".into(),
                physical_cores: 6,
                logical_cores: 12,
                usage_percent: 10.0,
            },
            ram_total_mb: 32768,
            ram_used_mb: 32768 - ram_avail_mb,
            ram_available_mb: ram_avail_mb,
            gpus: vec![GpuInfo {
                index: 0,
                name: "RTX 3060 Ti".into(),
                vendor: "nvidia".into(),
                vram_total_mb: vram_mb,
                vram_used_mb: 400,
                vram_free_mb: vram_mb - 400,
                temperature_c: Some(52.0),
                utilization_percent: Some(5.0),
                driver_version: Some("621.47".into()),
                accelerators: vec!["cuda".into(), "vulkan".into()],
            }],
            storage: DiskInfo {
                mount_point: "D:\\".into(),
                total_bytes: 1_000_000_000_000,
                available_bytes: 200_000_000_000,
            },
            available_accelerators: vec!["cuda".into(), "vulkan".into(), "cpu".into()],
            sampled_at_ms: 0,
        }
    }

    #[test]
    fn launch_reacts_to_free_memory_and_skips_download_space_check() {
        let mut hw = sample_hw(8192, 16000);
        let mut settings = AppSettings::default();
        let spec = ModelSpec {
            name: "test".into(),
            task: "text-generation".into(),
            format: "gguf".into(),
            quantization: "Q4_K_M".into(),
            weights_size_bytes: Some(4096 << 20),
            params_billion: None,
            is_moe: false,
            active_params_billion: None,
            context_length: 4096,
            block_count: Some(32),
            kv_values_per_token: None,
        };
        hw.storage.available_bytes = 1;
        assert!(!evaluate_model(&spec, &hw, &settings).disk_space_ok);
        assert_eq!(
            evaluate_installed(&spec, &hw, &settings).recommended_gpu_layers,
            -1
        );
        hw.gpus[0].vram_free_mb = 4000;
        let advice = evaluate_installed(&spec, &hw, &settings);
        assert_eq!(advice.available_vram_budget_mb, 3550);
        assert_eq!(advice.compatibility, CompatibilityLevel::PartialOffload);
        assert!(advice.recommended_gpu_layers > 0 && advice.recommended_gpu_layers < 32);
        settings.manual_gpu_layers = Some(3);
        assert_eq!(
            evaluate_installed(&spec, &hw, &settings).recommended_gpu_layers,
            3
        );
        settings.manual_gpu_layers = None;
        settings.preferred_accelerator = "cpu".into();
        assert_eq!(
            evaluate_installed(&spec, &hw, &settings).recommended_gpu_layers,
            0
        );
        settings.preferred_accelerator = "auto".into();
        hw.gpus[0].vram_free_mb = 300;
        assert!(hw.memory_pressure());
        let cpu = evaluate_installed(&spec, &hw, &settings);
        assert_eq!(cpu.recommended_accelerator, "cpu");
        assert_eq!(cpu.recommended_gpu_layers, 0);
    }

    #[test]
    fn small_7b_q4_fits_in_8gb_vram() {
        let hw = sample_hw(8192, 20000);
        let settings = AppSettings::default();
        let spec = ModelSpec {
            name: "Qwen2.5-7B-Instruct-Q4_K_M".into(),
            task: "text-generation".into(),
            format: "gguf".into(),
            quantization: "Q4_K_M".into(),
            weights_size_bytes: Some(4_500_000_000),
            params_billion: Some(7.6),
            is_moe: false,
            active_params_billion: None,
            context_length: 4096,
            block_count: Some(28),
            kv_values_per_token: None,
        };
        let advice = evaluate_model(&spec, &hw, &settings);
        assert_eq!(advice.compatibility, CompatibilityLevel::FitsInVram);
        assert_eq!(advice.recommended_gpu_layers, -1);
        assert_eq!(advice.recommended_accelerator, "cuda");
    }

    #[test]
    fn large_35b_triggers_partial_offload_and_cloud_recommendation_on_8gb() {
        let hw = sample_hw(8192, 24000);
        let settings = AppSettings::default();
        let spec = ModelSpec {
            name: "Command-R-35B-Q4_K_M".into(),
            task: "text-generation".into(),
            format: "gguf".into(),
            quantization: "Q4_K_M".into(),
            weights_size_bytes: Some(20_500_000_000),
            params_billion: Some(35.0),
            is_moe: false,
            active_params_billion: None,
            context_length: 8192,
            block_count: Some(40),
            kv_values_per_token: None,
        };
        let advice = evaluate_model(&spec, &hw, &settings);
        assert_eq!(advice.compatibility, CompatibilityLevel::PartialOffload);
        assert!(advice.cloud_recommended);
        assert_eq!(advice.cloud_tiers.len(), 3);
    }

    #[test]
    fn sparse_model_runs_with_experts_in_ram_instead_of_asking_for_a_cloud_gpu() {
        // 8 GB GPU, 32 GB RAM, the 37 GB / 35B-A3B file from the field report.
        let hw = sample_hw(8192, 26000);
        let settings = AppSettings::default();
        let mut spec = ModelSpec {
            name: "Qwen4-35B-A3B".into(),
            task: "text-generation".into(),
            format: "gguf".into(),
            quantization: "Q4_K_M".into(),
            weights_size_bytes: Some(37_449_203_072),
            params_billion: Some(35.0),
            is_moe: false,
            active_params_billion: None,
            context_length: 1_048_576,
            block_count: Some(40),
            kv_values_per_token: None,
        };
        let dense = evaluate_installed(&spec, &hw, &settings);
        assert!(!dense.moe_expert_offload);
        assert_eq!(dense.compatibility, CompatibilityLevel::CloudRecommended);

        spec.is_moe = true;
        spec.active_params_billion = Some(3.0);
        let sparse = evaluate_installed(&spec, &hw, &settings);
        assert!(sparse.moe_expert_offload, "{}", sparse.summary);
        assert_eq!(sparse.compatibility, CompatibilityLevel::PartialOffload);
        assert_eq!(sparse.recommended_gpu_layers, -1);
        assert!(!sparse.cloud_recommended);
    }
}
