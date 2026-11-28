// rust-system-monitor - src/backend/temperature.rs
// Temperature sensor sampling via /sys/class/hwmon.
// SPDX-License-Identifier: GPL-2.0-or-later

use std::fs;
use std::path::Path;

use crate::backend::system::{TemperatureSensor, TemperatureSnapshot};

/// Provider that walks `/sys/class/hwmon` on every sample. The cost is
/// roughly one syscall per sensor; a typical laptop has 6-12 sensors, so
/// this is negligible.
pub struct TemperatureProvider {
    /// True if `/sys/class/hwmon` exists at all. Allows us to skip the
    /// directory walk on systems without hwmon support (some containers).
    available: bool,
}

impl TemperatureProvider {
    pub fn detect() -> Self {
        Self {
            available: Path::new("/sys/class/hwmon").is_dir(),
        }
    }

    pub fn sample(&self) -> TemperatureSnapshot {
        let mut sensors: Vec<TemperatureSensor> = Vec::new();
        if !self.available {
            return TemperatureSnapshot { sensors };
        }
        let entries = match fs::read_dir("/sys/class/hwmon") {
            Ok(e) => e,
            Err(_) => return TemperatureSnapshot { sensors },
        };
        for entry in entries.flatten() {
            let hwmon_dir = entry.path();
            let name = fs::read_to_string(hwmon_dir.join("name"))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| "hwmon".into());
            // Iterate over temp1_input, temp2_input, ...
            for i in 1..=24 {
                let input = hwmon_dir.join(format!("temp{i}_input"));
                if !input.exists() {
                    break;
                }
                let raw = match fs::read_to_string(&input) {
                    Ok(s) => s,
                    Err(_) => continue,
                };
                let milli: u64 = match raw.trim().parse() {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                let temp_c = milli as f32 / 1000.0;
                let label = fs::read_to_string(hwmon_dir.join(format!("temp{i}_label")))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|_| format!("{name} {i}"));
                let high_c = read_temp_threshold(&hwmon_dir, i, "max");
                let critical_c = read_temp_threshold(&hwmon_dir, i, "crit");
                sensors.push(TemperatureSensor {
                    label: format!("{label} ({name})"),
                    temp_c,
                    high_c,
                    critical_c,
                });
            }
        }
        // Sort so the most alarming sensors appear first.
        sensors.sort_by(|a, b| {
            b.temp_c
                .partial_cmp(&a.temp_c)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        TemperatureSnapshot { sensors }
    }
}

fn read_temp_threshold(hwmon_dir: &Path, i: usize, kind: &str) -> Option<f32> {
    let p = hwmon_dir.join(format!("temp{i}_{kind}"));
    let raw = fs::read_to_string(p).ok()?;
    let milli: u64 = raw.trim().parse().ok()?;
    Some(milli as f32 / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_is_safe() {
        let p = TemperatureProvider::detect();
        let _ = p.sample();
    }
}
