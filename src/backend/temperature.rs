// rust-system-monitor - src/backend/temperature.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Temperature sensors exposed through `/sys/class/hwmon`.

use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct TemperatureSensor {
    /// Kernel name of the chip, e.g. `coretemp`.
    pub chip: String,
    pub label: String,
    pub celsius: f32,
    pub high: Option<f32>,
    pub critical: Option<f32>,
}

impl TemperatureSensor {
    /// Temperature at which this sensor deserves attention.
    pub fn warning_threshold(&self) -> f32 {
        self.high
            .or(self.critical.map(|c| c - 10.0))
            .unwrap_or(85.0)
    }

    pub fn is_hot(&self) -> bool {
        self.celsius >= self.warning_threshold()
    }
}

/// Hottest first.
pub fn sample(root: &Path) -> Vec<TemperatureSensor> {
    let mut sensors = Vec::new();
    for hwmon in fs::read_dir(root).into_iter().flatten().flatten() {
        let dir = hwmon.path();
        let chip = super::read_text(dir.join("name")).unwrap_or_else(|| "hwmon".into());
        // Indices may start anywhere and have gaps (coretemp numbers them
        // by core id), so list the files instead of counting up.
        for file in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = file.file_name();
            let Some(index) = name
                .to_str()
                .and_then(|n| n.strip_prefix("temp")?.strip_suffix("_input"))
            else {
                continue;
            };
            let read = |kind: &str| {
                super::read_value::<i64>(dir.join(format!("temp{index}_{kind}")))
                    .map(|milli| milli as f32 / 1000.0)
            };
            let Some(celsius) = read("input") else {
                continue;
            };
            sensors.push(TemperatureSensor {
                label: super::read_text(dir.join(format!("temp{index}_label")))
                    .unwrap_or_else(|| chip.clone()),
                chip: chip.clone(),
                celsius,
                // Firmware reports 0 or absurd values for "not set".
                high: read("max").filter(|t| (1.0..200.0).contains(t)),
                critical: read("crit").filter(|t| (1.0..200.0).contains(t)),
            });
        }
    }
    sensors.sort_by(|a, b| {
        b.celsius
            .total_cmp(&a.celsius)
            .then_with(|| (&a.chip, &a.label).cmp(&(&b.chip, &b.label)))
    });
    sensors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensors_with_gaps_and_negative_values_are_read() {
        let root = std::env::temp_dir().join(format!("rsm-hwmon-{}", std::process::id()));
        let chip = root.join("hwmon0");
        fs::create_dir_all(&chip).unwrap();
        for (file, value) in [
            ("name", "coretemp\n"),
            ("temp2_input", "61000\n"),
            ("temp2_label", "Core 0\n"),
            ("temp2_crit", "105000\n"),
            ("temp7_input", "-5000\n"),
            ("temp7_max", "0\n"),
        ] {
            fs::write(chip.join(file), value).unwrap();
        }
        let sensors = sample(&root);
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(sensors.len(), 2);
        assert_eq!(
            (sensors[0].label.as_str(), sensors[0].celsius),
            ("Core 0", 61.0)
        );
        assert_eq!(sensors[0].warning_threshold(), 95.0);
        assert_eq!(
            (sensors[1].label.as_str(), sensors[1].celsius),
            ("coretemp", -5.0)
        );
        assert_eq!(sensors[1].high, None);
    }
}
