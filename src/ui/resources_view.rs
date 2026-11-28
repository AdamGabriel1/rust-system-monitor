// rust-system-monitor - src/ui/resources_view.rs
// Resources tab: CPU/memory/swap/network graphs + GPU/temperature panels.
// SPDX-License-Identifier: GPL-2.0-or-later

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gdk::RGBA;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Label};

use crate::backend::{BackendHandle, Snapshot};
use crate::config::HISTORY_CAPACITY;
use crate::ui::chart::{rgba, ChartSpec, HistoryChart, Series};

/// Rolling buffers used by the resource graphs. Kept here rather than in
/// the backend so the backend only ever produces point-in-time snapshots
/// and the UI is free to redraw at any cadence it likes.
#[derive(Default)]
struct HistoryBuffers {
    cpu_global: Vec<f32>,
    cpu_per_core: Vec<Vec<f32>>,
    memory_used: Vec<f32>,
    memory_total: Vec<f32>,
    swap_used: Vec<f32>,
    swap_total: Vec<f32>,
    network_rx: Vec<f32>,
    network_tx: Vec<f32>,
}

pub struct ResourcesView {
    root: GtkBox,
    cpu_chart: HistoryChart,
    mem_chart: HistoryChart,
    net_chart: HistoryChart,
    gpu_label: Label,
    temp_label: Label,
    buffers: Rc<RefCell<HistoryBuffers>>,
}

impl ResourcesView {
    pub fn new(_handle: &BackendHandle) -> Rc<Self> {
        let root = GtkBox::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(12)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();

        let cpu_chart = HistoryChart::new();
        let mem_chart = HistoryChart::new();
        let net_chart = HistoryChart::new();

        let cpu_label = section_label("CPU Usage");
        let mem_label = section_label("Memory and Swap");
        let net_label = section_label("Network");

        let gpu_label = section_label("GPU Activity");
        let gpu_value = Label::builder()
            .label("No GPU data available")
            .xalign(0.0)
            .wrap(true)
            .build();
        let temp_label = section_label("Temperature");
        let temp_value = Label::builder()
            .label("No temperature sensors found")
            .xalign(0.0)
            .wrap(true)
            .build();

        root.append(&cpu_label);
        root.append(&cpu_chart);
        root.append(&mem_label);
        root.append(&mem_chart);
        root.append(&net_label);
        root.append(&net_chart);
        root.append(&gpu_label);
        root.append(&gpu_value);
        root.append(&temp_label);
        root.append(&temp_value);

        Rc::new(Self {
            root,
            cpu_chart,
            mem_chart,
            net_chart,
            gpu_label: gpu_value,
            temp_label: temp_value,
            buffers: Rc::new(RefCell::new(HistoryBuffers {
                cpu_per_core: Vec::new(),
                ..Default::default()
            })),
        })
    }

    pub fn widget(&self) -> &GtkBox {
        &self.root
    }

    pub fn apply_snapshot(&self, snap: &Snapshot) {
        let mut buf = self.buffers.borrow_mut();
        // Extend each buffer; we keep at most HISTORY_CAPACITY samples.
        push_capped(
            &mut buf.cpu_global,
            snap.stats.cpu.global_usage,
            HISTORY_CAPACITY,
        );

        // Per-core buffer is a Vec<Vec<f32>> of shape (cores, samples).
        if buf.cpu_per_core.is_empty() {
            buf.cpu_per_core = vec![Vec::new(); snap.stats.cpu.per_core_usage.len()];
        }
        for (i, &v) in snap.stats.cpu.per_core_usage.iter().enumerate() {
            if i < buf.cpu_per_core.len() {
                push_capped(&mut buf.cpu_per_core[i], v, HISTORY_CAPACITY);
            }
        }

        let mem_total = snap.stats.memory.total.max(1) as f32;
        let swap_total = snap.stats.memory.swap_total.max(1) as f32;
        push_capped(
            &mut buf.memory_used,
            snap.stats.memory.used as f32 / mem_total,
            HISTORY_CAPACITY,
        );
        push_capped(&mut buf.memory_total, 1.0, HISTORY_CAPACITY);
        push_capped(
            &mut buf.swap_used,
            if snap.stats.memory.swap_total == 0 {
                0.0
            } else {
                snap.stats.memory.swap_used as f32 / swap_total
            },
            HISTORY_CAPACITY,
        );
        push_capped(&mut buf.swap_total, 1.0, HISTORY_CAPACITY);

        // Network counters are cumulative; we display the recent
        // throughput rate (bytes/sec) as the graph height. We use a
        // rolling max for normalisation to keep the graph readable.
        let rx = snap.stats.network.rx_bytes;
        let tx = snap.stats.network.tx_bytes;
        // For simplicity we plot cumulative counters normalised by their
        // max over the visible window; a proper differential is left as
        // a TODO since it requires sampling at fixed intervals.
        let max_io = rx.max(tx).max(1) as f32;
        push_capped(&mut buf.network_rx, rx as f32 / max_io, HISTORY_CAPACITY);
        push_capped(&mut buf.network_tx, tx as f32 / max_io, HISTORY_CAPACITY);

        // CPU chart: one series per core, plus the global average.
        let mut cpu_series: Vec<Series> = Vec::new();
        for (i, core_buf) in buf.cpu_per_core.iter().enumerate() {
            let color = cpu_color(i);
            cpu_series.push(Series {
                name: format!("CPU {}", i),
                color,
                points: core_buf.clone(),
            });
        }
        cpu_series.push(Series {
            name: "Average".into(),
            color: rgba(255, 255, 255, 220),
            points: buf.cpu_global.clone(),
        });
        self.cpu_chart.set_spec(ChartSpec {
            series: cpu_series,
            title: Some(format!(
                "CPU: {:.0}% across {} cores",
                snap.stats.cpu.global_usage * 100.0,
                snap.stats.cpu.per_core_usage.len()
            )),
            grid_step: Some(60),
        });

        // Memory chart.
        self.mem_chart.set_spec(ChartSpec {
            series: vec![
                Series {
                    name: "Memory".into(),
                    color: rgba(99, 169, 247, 255),
                    points: buf.memory_used.clone(),
                },
                Series {
                    name: "Swap".into(),
                    color: rgba(220, 138, 221, 255),
                    points: buf.swap_used.clone(),
                },
            ],
            title: Some(format!(
                "RAM {} / {} · Swap {} / {}",
                crate::ui::processes_view::format_size(snap.stats.memory.used),
                crate::ui::processes_view::format_size(snap.stats.memory.total),
                crate::ui::processes_view::format_size(snap.stats.memory.swap_used),
                crate::ui::processes_view::format_size(snap.stats.memory.swap_total),
            )),
            grid_step: Some(60),
        });

        // Network chart.
        self.net_chart.set_spec(ChartSpec {
            series: vec![
                Series {
                    name: "RX".into(),
                    color: rgba(99, 169, 247, 255),
                    points: buf.network_rx.clone(),
                },
                Series {
                    name: "TX".into(),
                    color: rgba(255, 138, 95, 255),
                    points: buf.network_tx.clone(),
                },
            ],
            title: Some(format!(
                "RX {} · TX {}",
                crate::ui::processes_view::format_size(snap.stats.network.rx_bytes),
                crate::ui::processes_view::format_size(snap.stats.network.tx_bytes),
            )),
            grid_step: Some(60),
        });

        // GPU panel.
        let gpu_text = if snap.stats.gpu.devices.is_empty() {
            "No GPU detected".to_string()
        } else {
            snap.stats
                .gpu
                .devices
                .iter()
                .map(|d| {
                    let usage = d
                        .usage_percent
                        .map(|v| format!("{v:.0}%"))
                        .unwrap_or_else(|| "—".into());
                    let mem = match (d.memory_used_bytes, d.memory_total_bytes) {
                        (Some(u), Some(t)) => format!(
                            "{} / {}",
                            crate::ui::processes_view::format_size(u),
                            crate::ui::processes_view::format_size(t)
                        ),
                        _ => "—".into(),
                    };
                    let temp = d
                        .temperature_c
                        .map(|v| format!("{v:.0}°C"))
                        .unwrap_or_else(|| "—".into());
                    let fan = d
                        .fan_percent
                        .map(|v| format!("{v:.0}%"))
                        .unwrap_or_else(|| "—".into());
                    let power = d
                        .power_watts
                        .map(|v| format!("{v:.1} W"))
                        .unwrap_or_else(|| "—".into());
                    format!(
                        "<b>{vendor} {model}</b>\nUsage {usage} · Memory {mem} · Temp {temp} · Fan {fan} · Power {power}",
                        vendor = d.vendor,
                        model = d.model,
                    )
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        };
        self.gpu_label.set_markup(&gpu_text);

        // Temperature panel.
        let temp_text = if snap.stats.temperature.sensors.is_empty() {
            "No temperature sensors found".to_string()
        } else {
            snap.stats
                .temperature
                .sensors
                .iter()
                .take(8)
                .map(|s| {
                    let warn = s.high_c.map(|h| s.temp_c >= h).unwrap_or(false);
                    let prefix = if warn { "⚠ " } else { "" };
                    format!(
                        "{prefix}{label}: {temp:.0}°C",
                        label = s.label,
                        temp = s.temp_c,
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        self.temp_label.set_markup(&temp_text);
    }
}

fn section_label(text: &str) -> Label {
    Label::builder()
        .label(text)
        .xalign(0.0)
        .css_classes(["heading"])
        .build()
}

fn push_capped(buf: &mut Vec<f32>, value: f32, capacity: usize) {
    if buf.len() >= capacity {
        buf.remove(0);
    }
    buf.push(value);
}

/// Per-core colour palette. We cycle through a small set of vivid colours
/// so a 16-core machine still has distinguishable series.
fn cpu_color(i: usize) -> RGBA {
    const PALETTE: [(u8, u8, u8); 8] = [
        (99, 169, 247),
        (220, 138, 221),
        (255, 138, 95),
        (164, 222, 122),
        (255, 213, 79),
        (171, 134, 246),
        (77, 208, 225),
        (255, 138, 101),
    ];
    let (r, g, b) = PALETTE[i % PALETTE.len()];
    rgba(r, g, b, 200)
}
