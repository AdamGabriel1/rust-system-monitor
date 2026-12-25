// rust-system-monitor - src/backend/gpu.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! GPU monitoring for NVIDIA, AMD and Intel.
//!
//! * NVIDIA (proprietary driver): one `nvidia-smi` query per sample.
//! * AMD: `gpu_busy_percent` and friends from sysfs.
//! * Intel (i915 / xe): there is no busy counter readable without
//!   privileges, so usage is the share of time spent outside the RC6
//!   power-saving state.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuSample {
    pub vendor: &'static str,
    pub model: String,
    /// 0..=1
    pub usage: Option<f32>,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
    pub celsius: Option<f32>,
    pub fan_rpm: Option<u32>,
    pub fan_percent: Option<f32>,
    pub watts: Option<f32>,
    pub frequency_mhz: Option<u32>,
}

struct Card {
    /// `/sys/class/drm/card0`
    drm: PathBuf,
    /// `/sys/class/drm/card0/device`
    device: PathBuf,
    hwmon: Option<PathBuf>,
    vendor: &'static str,
    model: String,
    /// Cumulative idle time counter in milliseconds, and its last value.
    idle_counter: Option<(PathBuf, u64)>,
}

pub struct GpuProvider {
    cards: Vec<Card>,
    nvidia_smi: Option<PathBuf>,
}

impl GpuProvider {
    pub fn detect() -> Self {
        // `nvidia-smi` is slow and useless without the kernel driver.
        let nvidia_smi = Path::new("/proc/driver/nvidia")
            .is_dir()
            .then(|| std::env::var_os("PATH"))
            .flatten()
            .and_then(|path| {
                std::env::split_paths(&path)
                    .map(|dir| dir.join("nvidia-smi"))
                    .find(|p| p.is_file())
            });
        Self {
            cards: discover_cards(),
            nvidia_smi,
        }
    }

    /// `elapsed` is the time in seconds since the previous call.
    pub fn sample(&mut self, elapsed: f64) -> Vec<GpuSample> {
        let mut samples = self
            .nvidia_smi
            .as_deref()
            .map(sample_nvidia)
            .unwrap_or_default();
        samples.extend(self.cards.iter_mut().map(|card| card.sample(elapsed)));
        samples
    }
}

fn discover_cards() -> Vec<Card> {
    let mut paths: Vec<PathBuf> = fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            // "card0", but not connectors ("card0-DP-1") or "renderD128".
            entry
                .file_name()
                .to_str()
                .and_then(|n| n.strip_prefix("card"))
                .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    let pci_ids = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"]
        .iter()
        .find_map(|path| fs::read(path).ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    paths
        .into_iter()
        .filter_map(|drm| Card::open(drm, &pci_ids))
        .collect()
}

impl Card {
    fn open(drm: PathBuf, pci_ids: &str) -> Option<Self> {
        let device = drm.join("device");
        let vendor_id = super::read_text(device.join("vendor"))?;
        let device_id = super::read_text(device.join("device"))?;
        let vendor = match vendor_id.as_str() {
            "0x1002" => "AMD",
            "0x8086" => "Intel",
            // NVIDIA goes through nvidia-smi; everything else (virtio,
            // simpledrm) is a frame buffer without a GPU to measure.
            _ => return None,
        };
        let model = pci_device_name(
            pci_ids,
            vendor_id.trim_start_matches("0x"),
            device_id.trim_start_matches("0x"),
        )
        .unwrap_or_else(|| format!("PCI {device_id}"));
        let idle_counter = [
            drm.join("gt/gt0/rc6_residency_ms"),
            drm.join("power/rc6_residency_ms"),
            device.join("tile0/gt0/gtidle/idle_residency_ms"),
        ]
        .into_iter()
        .find_map(|path| super::read_value(&path).map(|value| (path, value)));
        Some(Self {
            hwmon: fs::read_dir(device.join("hwmon"))
                .ok()
                .and_then(|mut dir| dir.next()?.ok())
                .map(|entry| entry.path()),
            drm,
            device,
            vendor,
            model,
            idle_counter,
        })
    }

    fn sample(&mut self, elapsed: f64) -> GpuSample {
        let idle_based = self.idle_counter.as_mut().and_then(|(path, last)| {
            let now: u64 = super::read_value(&*path)?;
            let idle = now.saturating_sub(std::mem::replace(last, now)) as f64;
            Some((1.0 - idle / (elapsed * 1000.0)).clamp(0.0, 1.0) as f32)
        });
        let usage = super::read_value::<f32>(self.device.join("gpu_busy_percent"))
            .map(|percent| (percent / 100.0).clamp(0.0, 1.0))
            .or(idle_based);
        let hwmon = |file: &str| {
            let dir = self.hwmon.as_ref()?;
            super::read_value::<f64>(dir.join(file))
        };
        GpuSample {
            vendor: self.vendor,
            model: self.model.clone(),
            usage,
            memory_used: super::read_value(self.device.join("mem_info_vram_used")),
            memory_total: super::read_value(self.device.join("mem_info_vram_total")),
            celsius: hwmon("temp1_input").map(|milli| (milli / 1000.0) as f32),
            fan_rpm: hwmon("fan1_input").map(|rpm| rpm as u32),
            fan_percent: hwmon("pwm1").map(|pwm| (pwm / 255.0 * 100.0) as f32),
            watts: hwmon("power1_average")
                .or_else(|| hwmon("power1_input"))
                .map(|micro| (micro / 1e6) as f32),
            frequency_mhz: super::read_value(self.drm.join("gt_act_freq_mhz"))
                .or_else(|| hwmon("freq1_input").map(|hz| (hz / 1e6) as u32)),
        }
    }
}

/// Look up a device in the `pci.ids` database: vendors start at column 0,
/// their devices are indented by one tab.
fn pci_device_name(db: &str, vendor: &str, device: &str) -> Option<String> {
    db.lines()
        .skip_while(|line| !line.starts_with(vendor))
        .skip(1)
        .take_while(|line| line.starts_with('\t') || line.starts_with('#') || line.is_empty())
        .find_map(|line| line.strip_prefix('\t')?.strip_prefix(device))
        .map(|name| {
            // "Navi 23 [Radeon RX 6600]": the bracketed part is the
            // name people know.
            match (name.rfind('['), name.rfind(']')) {
                (Some(open), Some(close)) if open < close => &name[open + 1..close],
                _ => name,
            }
            .trim()
            .to_owned()
        })
}

fn sample_nvidia(smi: &Path) -> Vec<GpuSample> {
    let output = Command::new(smi)
        .args([
            "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu,fan.speed,power.draw,clocks.gr",
            "--format=csv,noheader,nounits",
        ])
        .output();
    match output {
        Ok(output) if output.status.success() => {
            parse_nvidia(&String::from_utf8_lossy(&output.stdout))
        }
        _ => Vec::new(),
    }
}

fn parse_nvidia(csv: &str) -> Vec<GpuSample> {
    const MIB: u64 = 1024 * 1024;
    csv.lines()
        .filter_map(|line| {
            // Unsupported values read "[N/A]" and simply fail to parse.
            let fields: Vec<&str> = line.split(',').map(str::trim).collect();
            let &[name, usage, used, total, temp, fan, power, clock] = fields.as_slice() else {
                return None;
            };
            Some(GpuSample {
                vendor: "NVIDIA",
                model: name.trim_start_matches("NVIDIA ").to_owned(),
                usage: usage.parse::<f32>().ok().map(|p| p / 100.0),
                memory_used: used.parse::<u64>().ok().map(|m| m * MIB),
                memory_total: total.parse::<u64>().ok().map(|m| m * MIB),
                celsius: temp.parse().ok(),
                fan_rpm: None,
                fan_percent: fan.parse().ok(),
                watts: power.parse().ok(),
                frequency_mhz: clock.parse().ok(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pci_names_are_looked_up_within_the_vendor() {
        let db = "# comment\n1001  Other\n\t73ff  Wrong\n1002  AMD\n\t0f31  Plain name\n\
                  \t73ff  Navi 23 [Radeon RX 6600]\n\t\t1002 0001  Sub\n8086  Intel\n\t9999  X\n";
        let name = |v, d| pci_device_name(db, v, d);
        assert_eq!(name("1002", "73ff").as_deref(), Some("Radeon RX 6600"));
        assert_eq!(name("1002", "0f31").as_deref(), Some("Plain name"));
        assert_eq!(
            name("1002", "9999"),
            None,
            "must not run into the next vendor"
        );
    }

    #[test]
    fn nvidia_csv_tolerates_missing_values() {
        let gpus =
            parse_nvidia("NVIDIA GeForce GTX 1650, 37, 512, 4096, 55, [N/A], 21.5, 1500\nbad\n");
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].model, "GeForce GTX 1650");
        assert_eq!(gpus[0].usage, Some(0.37));
        assert_eq!(gpus[0].memory_used, Some(512 << 20));
        assert_eq!(gpus[0].fan_percent, None);
    }
}
