use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;
use sysinfo::{Disks, System};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuInfo {
    pub brand: String,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub usage_percent: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuInfo {
    pub index: usize,
    pub name: String,
    pub vendor: String, // "nvidia" | "amd" | "apple" | "intel" | "unknown"
    pub vram_total_mb: u64,
    pub vram_used_mb: u64,
    pub vram_free_mb: u64,
    pub temperature_c: Option<f32>,
    pub utilization_percent: Option<f32>,
    pub driver_version: Option<String>,
    pub accelerators: Vec<String>, // e.g. ["cuda", "vulkan"]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskInfo {
    pub mount_point: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareSnapshot {
    pub os: String,
    pub arch: String,
    pub cpu: CpuInfo,
    pub ram_total_mb: u64,
    pub ram_used_mb: u64,
    pub ram_available_mb: u64,
    pub gpus: Vec<GpuInfo>,
    pub storage: DiskInfo,
    pub available_accelerators: Vec<String>,
    pub sampled_at_ms: i64,
}

#[allow(dead_code)]
impl HardwareSnapshot {
    /// Keep a reserve for the OS and inference buffers. A missing GPU is
    /// expected on CPU hosts, and is not by itself a pressure signal.
    pub fn memory_pressure(&self) -> bool {
        self.ram_available_mb < 2048 || self.primary_gpu().is_some_and(|gpu| {
            gpu.vram_total_mb > 0 && gpu.vram_free_mb < 450
        })
    }

    /// The same machine once the models loaded now are gone: what the next launch can count on.
    /// 900 MB of video memory and 8 GB of RAM stay with the desktop.
    pub fn without_models(&self) -> HardwareSnapshot {
        let mut hw = self.clone();
        for gpu in &mut hw.gpus {
            gpu.vram_free_mb = gpu.vram_free_mb.max(gpu.vram_total_mb.saturating_sub(900));
        }
        hw.ram_available_mb = hw.ram_available_mb.max(hw.ram_total_mb.saturating_sub(8192));
        hw
    }

    pub fn primary_gpu(&self) -> Option<&GpuInfo> {
        self.gpus.iter().max_by_key(|g| g.vram_total_mb)
    }

    pub fn total_vram_mb(&self) -> u64 {
        self.gpus.iter().map(|g| g.vram_total_mb).sum()
    }

    pub fn free_vram_mb(&self) -> u64 {
        self.gpus.iter().map(|g| g.vram_free_mb).sum()
    }
}

pub fn probe_hardware(storage_path: &Path) -> HardwareSnapshot {
    let mut sys = System::new_all();
    sys.refresh_memory();
    sys.refresh_cpu_usage();

    let cpu_brand = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown CPU".to_string());
    let physical_cores = sys.physical_core_count().unwrap_or_else(|| sys.cpus().len());
    let logical_cores = sys.cpus().len().max(1);
    let usage_percent = sys.global_cpu_usage();

    let ram_total_mb = sys.total_memory() / (1024 * 1024);
    let ram_available_mb = sys.available_memory() / (1024 * 1024);
    let ram_used_mb = ram_total_mb.saturating_sub(ram_available_mb);

    let gpus = detect_gpus(ram_total_mb);

    let mut available_accelerators: Vec<String> = Vec::new();
    for gpu in &gpus {
        for acc in &gpu.accelerators {
            if !available_accelerators.contains(acc) {
                available_accelerators.push(acc.clone());
            }
        }
    }
    if !available_accelerators.iter().any(|a| a == "cpu") {
        available_accelerators.push("cpu".to_string());
    }

    let storage = detect_disk(storage_path);

    HardwareSnapshot {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        cpu: CpuInfo {
            brand: cpu_brand,
            physical_cores,
            logical_cores,
            usage_percent,
        },
        ram_total_mb,
        ram_used_mb,
        ram_available_mb,
        gpus,
        storage,
        available_accelerators,
        sampled_at_ms: chrono::Utc::now().timestamp_millis(),
    }
}

fn detect_disk(storage_path: &Path) -> DiskInfo {
    let disks = Disks::new_with_refreshed_list();
    let canonical = storage_path
        .canonicalize()
        .unwrap_or_else(|_| storage_path.to_path_buf());
    let canonical_str = canonical.to_string_lossy().to_lowercase();

    let mut best: Option<&sysinfo::Disk> = None;
    let mut best_len = 0usize;
    for disk in disks.list() {
        let mount = disk.mount_point().to_string_lossy().to_lowercase();
        let norm_canonical = canonical_str.trim_start_matches(r"\\?\");
        if norm_canonical.starts_with(&mount) && mount.len() >= best_len {
            best = Some(disk);
            best_len = mount.len();
        }
    }
    let chosen = best.or_else(|| disks.list().first());
    match chosen {
        Some(d) => DiskInfo {
            mount_point: d.mount_point().to_string_lossy().to_string(),
            total_bytes: d.total_space(),
            available_bytes: d.available_space(),
        },
        None => DiskInfo {
            mount_point: storage_path.to_string_lossy().to_string(),
            total_bytes: 0,
            available_bytes: 0,
        },
    }
}

fn detect_gpus(ram_total_mb: u64) -> Vec<GpuInfo> {
    let mut gpus = detect_nvidia_gpus();
    if !gpus.is_empty() {
        return gpus;
    }

    #[cfg(target_os = "macos")]
    {
        if std::env::consts::ARCH == "aarch64" {
            // Apple Silicon unified memory
            let unified_vram = (ram_total_mb * 75) / 100;
            gpus.push(GpuInfo {
                index: 0,
                name: "Apple Silicon GPU".to_string(),
                vendor: "apple".to_string(),
                vram_total_mb: unified_vram,
                vram_used_mb: 0,
                vram_free_mb: unified_vram,
                temperature_c: None,
                utilization_percent: None,
                driver_version: None,
                accelerators: vec!["metal".to_string(), "mps".to_string()],
            });
            return gpus;
        }
    }

    #[cfg(target_os = "windows")]
    {
        gpus.extend(detect_windows_fallback_gpus());
    }

    let _ = ram_total_mb;
    gpus
}

fn detect_nvidia_gpus() -> Vec<GpuInfo> {
    let output = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.total,memory.free,memory.used,temperature.gpu,utilization.gpu,driver_version",
            "--format=csv,noheader,nounits",
        ])
        .output();

    let Ok(out) = output else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut gpus = Vec::new();
    for (idx, line) in stdout.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.split(',').map(|s| s.trim()).collect();
        if parts.len() < 7 {
            continue;
        }
        let name = parts[0].to_string();
        let vram_total_mb = parts[1].parse::<f64>().unwrap_or(0.0).round() as u64;
        let vram_free_mb = parts[2].parse::<f64>().unwrap_or(0.0).round() as u64;
        let vram_used_mb = parts[3].parse::<f64>().unwrap_or(0.0).round() as u64;
        let temperature_c = parts[4].parse::<f32>().ok();
        let utilization_percent = parts[5].parse::<f32>().ok();
        let driver_version = Some(parts[6].to_string()).filter(|s| !s.is_empty());

        gpus.push(GpuInfo {
            index: idx,
            name,
            vendor: "nvidia".to_string(),
            vram_total_mb,
            vram_used_mb,
            vram_free_mb,
            temperature_c,
            utilization_percent,
            driver_version,
            accelerators: vec!["cuda".to_string(), "vulkan".to_string()],
        });
    }
    gpus
}

#[cfg(target_os = "windows")]
fn detect_windows_fallback_gpus() -> Vec<GpuInfo> {
    let output = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "Get-CimInstance Win32_VideoController | ForEach-Object { \"$($_.Name)|$($_.AdapterRAM)|$($_.DriverVersion)\" }",
        ])
        .output();
    let Ok(out) = output else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut gpus = Vec::new();
    for (idx, line) in stdout.lines().enumerate() {
        let parts: Vec<&str> = line.trim().split('|').collect();
        if parts.len() < 3 || parts[0].is_empty() {
            continue;
        }
        let name = parts[0].to_string();
        let vram_bytes = parts[1].parse::<u64>().unwrap_or(0);
        let vram_mb = vram_bytes / (1024 * 1024);
        let lower = name.to_lowercase();
        let (vendor, accelerators) = if lower.contains("nvidia") {
            ("nvidia", vec!["cuda".to_string(), "vulkan".to_string()])
        } else if lower.contains("amd") || lower.contains("radeon") {
            ("amd", vec!["vulkan".to_string(), "rocm".to_string()])
        } else if lower.contains("intel") {
            ("intel", vec!["vulkan".to_string()])
        } else {
            ("unknown", vec!["vulkan".to_string()])
        };
        gpus.push(GpuInfo {
            index: idx,
            name,
            vendor: vendor.to_string(),
            vram_total_mb: vram_mb,
            vram_used_mb: 0,
            vram_free_mb: vram_mb,
            temperature_c: None,
            utilization_percent: None,
            driver_version: Some(parts[2].to_string()).filter(|s| !s.is_empty()),
            accelerators,
        });
    }
    gpus
}
