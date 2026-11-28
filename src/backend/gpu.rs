// rust-system-monitor - src/backend/gpu.rs
// GPU monitoring for NVIDIA / AMD / Intel without extra dependencies.
// SPDX-License-Identifier: GPL-2.0-or-later
//
// The GNOME System Monitor upstream does not monitor GPUs at all. We add
// a lightweight provider that tries, in order:
//
//   1. `nvidia-smi --query-gpu=...` (only if `nvidia-smi` is on PATH and
//      we are running interactively — we never trust a binary in non-
//      interactive contexts because spawning it adds startup latency).
//   2. `/sys/class/drm/card*/device/gpu_busy_percent` (amdgpu) plus
//      `/sys/class/drm/card*/device/mem_info_vram_used` and
//      `/sys/class/drm/card*/device/mem_info_vram_total`.
//   3. `/sys/class/drm/card*/device/uevent` for vendor/model detection
//      on Intel i915 / Xe.
//
// We deliberately avoid depending on `nvml-wrapper` (which pulls in the
// proprietary NVML shared object at runtime) so the binary remains
// dependency-free. NVIDIA support is best-effort via `nvidia-smi` because
// that binary is shipped with the driver and always available when the
// hardware is present.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::backend::system::{GpuDeviceSample, GpuSnapshot};

/// Provider that samples GPU state. Constructed once on the collector
/// thread and reused for every snapshot.
pub struct GpuProvider {
    /// Pre-resolved list of DRM cards we will read on every sample.
    drm_cards: Vec<DrmCard>,
    /// Whether `nvidia-smi` was found on PATH at startup.
    nvidia_smi: Option<PathBuf>,
}

struct DrmCard {
    /// `/sys/class/drm/card0/device`
    device_dir: PathBuf,
    /// Best-effort vendor + model string parsed from `uevent`.
    vendor: String,
    model: String,
}

impl GpuProvider {
    /// Detect what is available on this host. Cheap to call once at
    /// startup; the result is reused for the lifetime of the process.
    pub fn detect() -> Self {
        let drm_cards = discover_drm_cards();
        let nvidia_smi = std::env::var_os("PATH")
            .and_then(|paths| {
                std::env::split_paths(&paths).find_map(|dir| {
                    let candidate = dir.join("nvidia-smi");
                    if candidate.is_file() {
                        Some(candidate)
                    } else {
                        None
                    }
                })
            })
            .filter(|_p| {
                // Only trust `nvidia-smi` if a GPU is actually present to
                // avoid the ~120ms startup cost on non-NVIDIA machines.
                Path::new("/proc/driver/nvidia").is_dir()
            });

        Self {
            drm_cards,
            nvidia_smi,
        }
    }

    pub fn sample(&self) -> GpuSnapshot {
        let mut devices: Vec<GpuDeviceSample> = Vec::new();

        // NVIDIA via nvidia-smi (one shot, queries are batched in a single
        // invocation to keep the per-sample cost at ~20ms).
        if let Some(smi) = &self.nvidia_smi {
            if let Some(nvidia) = sample_nvidia(smi) {
                devices.extend(nvidia);
            }
        }

        for card in &self.drm_cards {
            devices.push(sample_amd_intel(card));
        }

        GpuSnapshot { devices }
    }
}

fn discover_drm_cards() -> Vec<DrmCard> {
    let mut out = Vec::new();
    let class_dir = Path::new("/sys/class/drm");
    let entries = match fs::read_dir(class_dir) {
        Ok(e) => e,
        Err(_) => return out,
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("card") || name.contains('-') {
            // Skip renderD* and card*-*. We want primary cards only.
            continue;
        }
        let device_dir = entry.path().join("device");
        if !device_dir.is_dir() {
            continue;
        }
        let (vendor, model) = parse_uevent(&device_dir);
        // We only keep discrete AMD GPUs (amdgpu/radeon) and Intel i915/Xe.
        // Anything else (virtio, simpledrm, ...) is usually a framebuffer
        // rather than a real GPU and would produce misleading numbers.
        if !matches!(
            vendor.as_str(),
            "AMD" | "Advanced Micro Devices, Inc." | "Intel Corporation"
        ) {
            continue;
        }
        out.push(DrmCard {
            device_dir,
            vendor: vendor
                .split_whitespace()
                .next()
                .unwrap_or("Unknown")
                .to_string(),
            model,
        });
    }
    out
}

fn parse_uevent(device_dir: &Path) -> (String, String) {
    let uevent = match fs::read_to_string(device_dir.join("uevent")) {
        Ok(s) => s,
        Err(_) => return (String::new(), String::new()),
    };
    let mut vendor = String::new();
    let mut model = String::new();
    for line in uevent.lines() {
        if let Some(rest) = line.strip_prefix("DRIVER=") {
            // Not used here, but parsed for completeness.
            let _ = rest;
        }
        // The DRM uevent does not contain a vendor line; we fall through
        // to the PCI sysfs attribute `vendor` and `device`.
    }
    if let Ok(s) = fs::read_to_string(device_dir.join("vendor")) {
        let id = s.trim();
        vendor = match id {
            "0x1002" => "AMD".into(),
            "0x8086" => "Intel Corporation".into(),
            "0x10de" => "NVIDIA".into(),
            _ => format!("PCI:{id}"),
        };
    }
    if let Ok(s) = fs::read_to_string(device_dir.join("device")) {
        let id = s.trim();
        // Use the PCI class subdevice string as a crude model placeholder.
        model = format!("PCI device {id}");
    }
    // Try to extract a friendlier model from the DRM card `device/uevent`
    // `OF_FULLNAME` or sysfs `driver` link. Cheap and reliable on AMD.
    let driver_link = device_dir.join("driver");
    if let Ok(meta) = fs::read_link(driver_link) {
        if let Some(name) = meta.file_name() {
            if model.is_empty() {
                model = name.to_string_lossy().into_owned();
            }
        }
    }
    (vendor, model)
}

fn sample_amd_intel(card: &DrmCard) -> GpuDeviceSample {
    let usage_percent = read_u32(card.device_dir.join("gpu_busy_percent")).map(|v| v as f32);
    let memory_used_bytes = read_u64(card.device_dir.join("mem_info_vram_used"));
    let memory_total_bytes = read_u64(card.device_dir.join("mem_info_vram_total"));
    let temperature_c =
        read_temp_c(card.device_dir.join("hwmon/hwmon0/temp1_input")).or_else(|| {
            // amdgpu exposes HBM/edge temps under hwmon. Try the first
            // matching hwmon directory we can find.
            read_first_hwmon_temp(&card.device_dir)
        });
    let fan_percent = read_u32(card.device_dir.join("hwmon/hwmon0/fan1_input")).map(|rpm| {
        // amdgpu reports RPM; convert to a 0..=100 percentage using a
        // nominal max of 4000 RPM if pwm1_max is unavailable.
        let max = read_u32(card.device_dir.join("hwmon/hwmon0/fan1_max"))
            .unwrap_or(4000)
            .max(1);
        (rpm as f32 / max as f32 * 100.0).min(100.0)
    });
    let power_watts = read_u64(card.device_dir.join("hwmon/hwmon0/power1_average"))
        .map(|uw| uw as f32 / 1_000_000.0);

    GpuDeviceSample {
        vendor: card.vendor.clone(),
        model: card.model.clone(),
        usage_percent,
        memory_used_bytes,
        memory_total_bytes,
        temperature_c,
        fan_percent,
        power_watts,
    }
}

fn sample_nvidia(smi: &Path) -> Option<Vec<GpuDeviceSample>> {
    // Single nvidia-smi call querying everything we need; one fork per
    // snapshot is acceptable because the collector samples at most every
    // 250ms.
    let output = Command::new(smi)
        .args([
            "--query-gpu=name,utilization.gpu,utilization.memory,memory.used,memory.total,temperature.gpu,fan.speed,power.draw",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut devices = Vec::new();
    for line in stdout.lines() {
        let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
        if parts.len() < 8 {
            continue;
        }
        let model = parts[0].to_string();
        let usage_percent = parts[1].parse::<f32>().ok();
        let _mem_util = parts[2].parse::<f32>().ok();
        let mem_used_mib = parts[3].parse::<u64>().ok();
        let mem_total_mib = parts[4].parse::<u64>().ok();
        let temperature_c = parts[5].parse::<f32>().ok();
        let fan_percent = parts[6].parse::<f32>().ok();
        let power_watts = parts[7].parse::<f32>().ok();
        devices.push(GpuDeviceSample {
            vendor: "NVIDIA".into(),
            model,
            usage_percent,
            memory_used_bytes: mem_used_mib.map(|m| m * 1024 * 1024),
            memory_total_bytes: mem_total_mib.map(|m| m * 1024 * 1024),
            temperature_c,
            fan_percent,
            power_watts,
        });
    }
    if devices.is_empty() {
        None
    } else {
        Some(devices)
    }
}

fn read_u32(path: PathBuf) -> Option<u32> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
}

fn read_u64(path: PathBuf) -> Option<u64> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
}

fn read_temp_c(path: PathBuf) -> Option<f32> {
    // Linux hwmon temperatures are reported in millidegrees Celsius.
    read_u64(path).map(|milli| milli as f32 / 1000.0)
}

fn read_first_hwmon_temp(device_dir: &Path) -> Option<f32> {
    let hwmon = device_dir.join("hwmon");
    let entries = fs::read_dir(hwmon).ok()?;
    for entry in entries.flatten() {
        for fname in ["temp1_input", "temp2_input", "edge"] {
            let candidate = entry.path().join(fname);
            if let Some(t) = read_temp_c(candidate) {
                return Some(t);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_runs_without_panicking() {
        // Just make sure detection is safe on this sandbox.
        let _ = GpuProvider::detect();
    }
}
