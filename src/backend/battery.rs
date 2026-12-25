// rust-system-monitor - src/backend/battery.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Batteries exposed through `/sys/class/power_supply`.

use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct Battery {
    pub name: String,
    pub model: Option<String>,
    pub percent: Option<f32>,
    /// Untranslated kernel state: `Charging`, `Discharging`, `Full`, ...
    pub status: String,
    pub watts: Option<f32>,
    /// Full capacity relative to the design capacity, 0..=1.
    pub health: Option<f32>,
    pub cycles: Option<u32>,
}

pub fn sample(root: &Path) -> Vec<Battery> {
    let mut batteries: Vec<Battery> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| read(&entry.path()))
        .collect();
    batteries.sort_by(|a, b| a.name.cmp(&b.name));
    batteries
}

fn read(dir: &Path) -> Option<Battery> {
    let text = |file: &str| super::read_text(dir.join(file));
    let number = |file: &str| super::read_value::<f64>(dir.join(file));
    // `scope=Device` marks batteries of mice, headsets and the like.
    if text("type")? != "Battery" || text("scope").as_deref() == Some("Device") {
        return None;
    }
    let micro_watts =
        number("power_now").or_else(|| Some(number("current_now")? * number("voltage_now")? / 1e6));
    let health = number("energy_full")
        .zip(number("energy_full_design"))
        .or_else(|| number("charge_full").zip(number("charge_full_design")))
        .filter(|(_, design)| *design > 0.0)
        .map(|(full, design)| (full / design) as f32);
    Some(Battery {
        name: dir.file_name()?.to_string_lossy().into_owned(),
        model: text("model_name"),
        percent: number("capacity").map(|v| v as f32),
        status: text("status").unwrap_or_else(|| "Unknown".into()),
        watts: micro_watts
            .map(|uw| (uw.abs() / 1e6) as f32)
            .filter(|w| *w > 0.0),
        health,
        // Many controllers report 0 when they do not count cycles.
        cycles: super::read_value(dir.join("cycle_count")).filter(|c| *c > 0),
    })
}
