// rust-system-monitor - src/ui/resources_view.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Graphs of everything the machine is busy with.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, glib, pango};
use libadwaita as adw;

use crate::backend::gpu::GpuSample;
use crate::backend::system::{Channel, SystemStats};
use crate::backend::temperature::TemperatureSensor;
use crate::config::HISTORY_CAPACITY;
use crate::format;
use crate::i18n::{tr, trf};
use crate::ui::chart::{HistoryChart, Scale};
use crate::ui::context::Context;
use crate::ui::meter::{set_class, Meter};

pub const CPU: u32 = 0x3584e4;
pub const MEMORY: u32 = 0xc061cb;
const SWAP: u32 = 0xe5a50a;
const DOWNLOAD: u32 = 0x2ec27e;
const UPLOAD: u32 = 0xff7800;
const DISK_READ: u32 = 0x33b2c9;
const DISK_WRITE: u32 = 0xed5b6f;
const GPU: u32 = 0x7f8cff;
const TEMPERATURE: u32 = 0xe66100;

/// Sensors shown before the list is cut.
const MAX_SENSORS: usize = 8;

pub fn color(rgb: u32) -> gdk::RGBA {
    let channel = |shift: u32| ((rgb >> shift) & 0xff) as f32 / 255.0;
    gdk::RGBA::new(channel(16), channel(8), channel(0), 1.0)
}

/// Evenly spread hues, one per CPU core.
fn core_color(index: usize, count: usize) -> gdk::RGBA {
    let hue = index as f32 / count.max(1) as f32 * 6.0;
    let ramp = |offset: f32| {
        let distance = ((hue + offset).rem_euclid(6.0) - 3.0).abs() - 1.0;
        0.25 + 0.65 * distance.clamp(0.0, 1.0)
    };
    gdk::RGBA::new(ramp(0.0), ramp(4.0), ramp(2.0), 1.0)
}

struct Card {
    root: gtk4::Box,
    header: gtk4::Box,
    value: gtk4::Label,
    subtitle: gtk4::Label,
    chart: HistoryChart,
    legend: gtk4::Label,
    /// Extra widgets below the graph.
    body: gtk4::Box,
}

impl Card {
    fn new(title: &str, icon: &str, chart: HistoryChart) -> Self {
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        header.append(&gtk4::Image::from_icon_name(icon));
        header.append(
            &gtk4::Label::builder()
                .label(title)
                .css_classes(["heading"])
                .build(),
        );
        let subtitle = gtk4::Label::builder()
            .css_classes(["dim-label", "caption", "numeric"])
            .ellipsize(pango::EllipsizeMode::End)
            // Long names must not force the cards into a single column.
            .max_width_chars(12)
            .hexpand(true)
            .xalign(0.0)
            .build();
        header.append(&subtitle);
        let value = gtk4::Label::builder()
            .css_classes(["resource-value"])
            .build();
        header.append(&value);
        let legend = gtk4::Label::builder()
            .css_classes(["caption", "numeric"])
            .wrap(true)
            .max_width_chars(40)
            .xalign(0.0)
            .build();
        let body = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .visible(false)
            .build();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .css_classes(["card", "resource-card"])
            .build();
        root.append(&header);
        root.append(&chart);
        root.append(&legend);
        root.append(&body);
        Self {
            root,
            header,
            value,
            subtitle,
            chart,
            legend,
            body,
        }
    }

    /// Coloured dots with captions; every caption is plain text.
    fn set_legend(&self, entries: &[(u32, String)]) {
        let markup: Vec<String> = entries
            .iter()
            .map(|(rgb, text)| {
                format!(
                    "<span foreground=\"#{rgb:06x}\">●</span> {}",
                    glib::markup_escape_text(text)
                )
            })
            .collect();
        self.legend.set_markup(&markup.join("     "));
    }
}

fn series(name: &str, rgb: u32) -> (String, gdk::RGBA, VecDeque<f32>) {
    (name.to_owned(), color(rgb), VecDeque::new())
}

/// Caption, bar and value in one line; reused by cores and sensors.
struct MeterRow {
    root: gtk4::Box,
    name: gtk4::Label,
    meter: Meter,
    value: gtk4::Label,
}

impl MeterRow {
    fn new(name_chars: i32) -> Self {
        let name = gtk4::Label::builder()
            .css_classes(["caption", "dim-label"])
            .xalign(0.0)
            .width_chars(name_chars)
            .max_width_chars(name_chars.max(4))
            .ellipsize(pango::EllipsizeMode::End)
            .build();
        let meter = Meter::new();
        let value = gtk4::Label::builder()
            .css_classes(["caption", "numeric"])
            .xalign(1.0)
            .width_chars(5)
            .build();
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        root.append(&name);
        root.append(&meter);
        root.append(&value);
        Self {
            root,
            name,
            meter,
            value,
        }
    }
}

pub struct ResourcesView {
    context: Rc<Context>,
    root: gtk4::ScrolledWindow,
    grid: gtk4::FlowBox,
    cpu: Card,
    cores: gtk4::FlowBox,
    core_rows: RefCell<Vec<MeterRow>>,
    /// Past usage per core, needed when the graph switches modes.
    cpu_history: RefCell<(VecDeque<f32>, Vec<VecDeque<f32>>)>,
    per_core: Cell<bool>,
    memory: Card,
    network: Card,
    disk: Card,
    gpus: RefCell<Vec<Card>>,
    temperature: Card,
    sensor_rows: RefCell<Vec<MeterRow>>,
}

impl ResourcesView {
    pub fn new(context: &Rc<Context>) -> Rc<Self> {
        let rate = |context: &Rc<Context>| {
            let context = Rc::downgrade(context);
            move |v: f64| {
                let bits = context
                    .upgrade()
                    .is_some_and(|c| c.settings.get().network_in_bits);
                format::rate(v, bits)
            }
        };
        let cpu = Card::new(
            tr("CPU"),
            "utilities-system-monitor-symbolic",
            HistoryChart::new(tr("CPU"), Scale::Unit, format::percent),
        );
        let per_core = gtk4::ToggleButton::builder()
            .label(tr("Per Core"))
            .css_classes(["flat", "caption"])
            .valign(gtk4::Align::Center)
            .tooltip_text(tr("Draw one line per core"))
            .build();
        cpu.header
            .insert_child_after(&per_core, Some(&cpu.subtitle));
        let cores = gtk4::FlowBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .homogeneous(true)
            .min_children_per_line(2)
            .max_children_per_line(4)
            .column_spacing(18)
            .build();
        cpu.body.append(&cores);
        cpu.body.set_visible(true);

        let memory = Card::new(
            tr("Memory"),
            "media-flash-symbolic",
            HistoryChart::new(tr("Memory"), Scale::Unit, format::percent),
        );
        memory
            .chart
            .set_series(vec![series(tr("Memory"), MEMORY), series(tr("Swap"), SWAP)]);
        let network = Card::new(
            tr("Network"),
            "network-transmit-receive-symbolic",
            HistoryChart::new(tr("Network"), Scale::Auto(16384.0), rate(context)),
        );
        network.chart.set_series(vec![
            series(tr("Download"), DOWNLOAD),
            series(tr("Upload"), UPLOAD),
        ]);
        let disk = Card::new(
            tr("Disk"),
            "drive-harddisk-symbolic",
            HistoryChart::new(tr("Disk"), Scale::Auto(131072.0), |v| {
                format::rate(v, false)
            }),
        );
        disk.chart.set_series(vec![
            series(tr("Read"), DISK_READ),
            series(tr("Write"), DISK_WRITE),
        ]);
        let temperature = Card::new(
            tr("Temperature"),
            "weather-clear-symbolic",
            HistoryChart::new(tr("Temperature"), Scale::Auto(100.0), |v| {
                format!("{v:.0} °C")
            }),
        );
        temperature
            .chart
            .set_series(vec![series(tr("Hottest sensor"), TEMPERATURE)]);

        // Two columns where they fit, one on narrow windows.
        let grid = gtk4::FlowBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .homogeneous(false)
            .min_children_per_line(1)
            .max_children_per_line(2)
            .column_spacing(12)
            .row_spacing(12)
            .css_classes(["cards"])
            .build();
        for card in [&memory, &network, &disk, &temperature] {
            append_unfocusable(&grid, &card.root);
        }
        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(12)
            .margin_top(12)
            .margin_bottom(18)
            .margin_start(12)
            .margin_end(12)
            .build();
        content.append(&cpu.root);
        content.append(&grid);
        let root = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(
                &adw::Clamp::builder()
                    .maximum_size(1200)
                    .tightening_threshold(900)
                    .child(&content)
                    .build(),
            )
            .build();

        let view = Rc::new(Self {
            context: Rc::clone(context),
            root,
            grid,
            cpu,
            cores,
            core_rows: RefCell::default(),
            cpu_history: RefCell::default(),
            per_core: Cell::new(false),
            memory,
            network,
            disk,
            gpus: RefCell::default(),
            temperature,
            sensor_rows: RefCell::default(),
        });
        view.rebuild_cpu_series();
        per_core.connect_toggled(glib::clone!(
            #[weak]
            view,
            move |button| {
                view.per_core.set(button.is_active());
                view.rebuild_cpu_series();
            }
        ));
        view
    }

    pub fn widget(&self) -> &gtk4::ScrolledWindow {
        &self.root
    }

    /// Apply the graph length and sampling interval.
    pub fn configure(&self, samples: u32, interval_ms: u32) {
        let gpus = self.gpus.borrow();
        let cards = [
            &self.cpu,
            &self.memory,
            &self.network,
            &self.disk,
            &self.temperature,
        ];
        for card in cards.into_iter().chain(gpus.iter()) {
            card.chart.set_window(samples as usize, interval_ms);
        }
    }

    pub fn update(&self, stats: &SystemStats) {
        self.update_cpu(stats);
        self.update_memory(stats);
        self.update_traffic(stats);
        self.update_gpus(&stats.gpus);
        self.update_temperature(&stats.temperatures);
    }

    fn rebuild_cpu_series(&self) {
        let history = self.cpu_history.borrow();
        let (total, cores) = &*history;
        self.cpu.chart.set_series(if self.per_core.get() {
            cores
                .iter()
                .enumerate()
                .map(|(i, points)| {
                    let name = trf("Core {}", &[&(i + 1)]);
                    (name, core_color(i, cores.len()), points.clone())
                })
                .collect()
        } else {
            vec![(tr("CPU").to_owned(), color(CPU), total.clone())]
        });
    }

    fn update_cpu(&self, stats: &SystemStats) {
        let cpu = &stats.cpu;
        let cores_changed = {
            let mut history = self.cpu_history.borrow_mut();
            let changed = history.1.len() != cpu.per_core.len();
            if changed {
                history.1 = vec![VecDeque::new(); cpu.per_core.len()];
            }
            let remember = |points: &mut VecDeque<f32>, value| {
                if points.len() > HISTORY_CAPACITY {
                    points.pop_front();
                }
                points.push_back(value);
            };
            remember(&mut history.0, cpu.usage);
            for (points, &value) in history.1.iter_mut().zip(&cpu.per_core) {
                remember(points, value);
            }
            changed
        };
        if cores_changed {
            self.cores.remove_all();
            self.cores
                .set_max_children_per_line(cpu.per_core.len().clamp(2, 4) as u32);
            let rows: Vec<MeterRow> = (0..cpu.per_core.len())
                .map(|i| {
                    let row = MeterRow::new(4);
                    row.name.set_label(&format!("#{}", i + 1));
                    append_unfocusable(&self.cores, &row.root);
                    row
                })
                .collect();
            self.core_rows.replace(rows);
            self.rebuild_cpu_series();
        } else if self.per_core.get() {
            self.cpu.chart.push(&cpu.per_core);
        } else {
            self.cpu.chart.push(&[cpu.usage]);
        }
        for (row, &usage) in self.core_rows.borrow().iter().zip(&cpu.per_core) {
            row.meter.set_value(usage as f64, 0.8, 0.95);
            row.value.set_label(&format::percent(usage as f64));
        }

        self.cpu.value.set_label(&format::percent(cpu.usage as f64));
        self.cpu.subtitle.set_label(&self.context.host.cpu_model);
        let [one, five, fifteen] = stats.load_average;
        let mut legend = trf(
            "Load average {} · {} · {}",
            &[
                &format!("{one:.2}"),
                &format!("{five:.2}"),
                &format!("{fifteen:.2}"),
            ],
        );
        if let Some(mhz) = cpu.frequency_mhz {
            legend += &format!("     {:.2} GHz", mhz as f64 / 1000.0);
        }
        self.cpu.legend.set_label(&legend);
    }

    fn update_memory(&self, stats: &SystemStats) {
        let m = &stats.memory;
        let share = |part: u64, whole: u64| {
            if whole == 0 {
                0.0
            } else {
                part as f64 / whole as f64
            }
        };
        let (used, swap) = (share(m.used, m.total), share(m.swap_used, m.swap_total));
        self.memory.chart.push(&[used as f32, swap as f32]);
        self.memory.value.set_label(&format::percent(used));
        self.memory
            .subtitle
            .set_label(&trf("{} cached", &[&format::size(m.cached)]));
        let swap_text = if m.swap_total == 0 {
            tr("No swap").to_owned()
        } else {
            format!(
                "{} {} / {}",
                tr("Swap"),
                format::size(m.swap_used),
                format::size(m.swap_total)
            )
        };
        self.memory.set_legend(&[
            (
                MEMORY,
                format!("{} / {}", format::size(m.used), format::size(m.total)),
            ),
            (SWAP, swap_text),
        ]);
    }

    fn update_traffic(&self, stats: &SystemStats) {
        let bits = self.context.settings.get().network_in_bits;
        let (net, disk) = (&stats.network, &stats.disk);
        self.network
            .chart
            .push(&[net.in_rate as f32, net.out_rate as f32]);
        self.network
            .value
            .set_label(&format::rate(net.in_rate + net.out_rate, bits));
        self.network.subtitle.set_label(&busiest(&stats.interfaces));
        self.network.set_legend(&[
            (
                DOWNLOAD,
                trf(
                    "Down {} ({} total)",
                    &[
                        &format::rate(net.in_rate, bits),
                        &format::size(net.in_total),
                    ],
                ),
            ),
            (
                UPLOAD,
                trf(
                    "Up {} ({} total)",
                    &[
                        &format::rate(net.out_rate, bits),
                        &format::size(net.out_total),
                    ],
                ),
            ),
        ]);

        self.disk
            .chart
            .push(&[disk.in_rate as f32, disk.out_rate as f32]);
        self.disk
            .value
            .set_label(&format::rate(disk.in_rate + disk.out_rate, false));
        self.disk.subtitle.set_label(&busiest(&stats.disks));
        self.disk.set_legend(&[
            (
                DISK_READ,
                trf(
                    "Read {} ({} total)",
                    &[
                        &format::rate(disk.in_rate, false),
                        &format::size(disk.in_total),
                    ],
                ),
            ),
            (
                DISK_WRITE,
                trf(
                    "Write {} ({} total)",
                    &[
                        &format::rate(disk.out_rate, false),
                        &format::size(disk.out_total),
                    ],
                ),
            ),
        ]);
    }

    fn update_gpus(&self, gpus: &[GpuSample]) {
        let mut cards = self.gpus.borrow_mut();
        if cards.len() != gpus.len() {
            for card in cards.drain(..) {
                if let Some(child) = card.root.parent() {
                    self.grid.remove(&child);
                }
            }
            let settings = self.context.settings.get();
            for _ in gpus {
                let chart = HistoryChart::new(tr("GPU"), Scale::Unit, format::percent);
                chart.set_window(settings.graph_samples as usize, settings.interval_ms);
                chart.set_series(vec![series(tr("GPU"), GPU)]);
                let card = Card::new(tr("GPU"), "video-display-symbolic", chart);
                append_unfocusable(&self.grid, &card.root);
                cards.push(card);
            }
        }
        for (card, gpu) in cards.iter().zip(gpus) {
            card.chart.push(&[gpu.usage.unwrap_or(0.0)]);
            card.value.set_label(
                &gpu.usage
                    .map_or("—".into(), |usage| format::percent(usage as f64)),
            );
            let model = format!("{} {}", gpu.vendor, gpu.model);
            card.subtitle.set_label(&model);
            card.subtitle.set_tooltip_text(Some(&model));

            let mut facts = Vec::new();
            if let (Some(used), Some(total)) = (gpu.memory_used, gpu.memory_total) {
                facts.push(format!("{} / {}", format::size(used), format::size(total)));
            }
            facts.extend(gpu.frequency_mhz.map(|v| format!("{v} MHz")));
            facts.extend(gpu.celsius.map(|v| format!("{v:.0} °C")));
            facts.extend(gpu.watts.map(|v| format!("{v:.1} W")));
            facts.extend(gpu.fan_rpm.map(|v| format!("{v} rpm")).or_else(|| {
                gpu.fan_percent
                    .map(|v| trf("Fan {}%", &[&format!("{v:.0}")]))
            }));
            card.legend.set_label(&facts.join("  ·  "));
        }
    }

    fn update_temperature(&self, sensors: &[TemperatureSensor]) {
        let Some(hottest) = sensors.first() else {
            // Virtual machines usually have no sensors at all.
            if let Some(child) = self.temperature.root.parent() {
                child.set_visible(false);
            }
            return;
        };
        self.temperature.chart.push(&[hottest.celsius]);
        self.temperature
            .value
            .set_label(&format!("{:.0} °C", hottest.celsius));
        set_class(&self.temperature.value, "hot", hottest.is_hot());
        self.temperature.subtitle.set_label(&sensor_name(hottest));
        self.temperature.legend.set_visible(false);

        // A stable order; sorted by heat the bars would keep jumping.
        let mut listed: Vec<&TemperatureSensor> = sensors.iter().take(MAX_SENSORS).collect();
        listed.sort_by(|a, b| (&a.chip, &a.label).cmp(&(&b.chip, &b.label)));
        let mut rows = self.sensor_rows.borrow_mut();
        while rows.len() < listed.len() {
            let row = MeterRow::new(18);
            self.temperature.body.append(&row.root);
            self.temperature.body.set_visible(true);
            rows.push(row);
        }
        for (i, row) in rows.iter().enumerate() {
            row.root.set_visible(i < listed.len());
        }
        for (row, sensor) in rows.iter().zip(listed) {
            let limit = sensor.critical.or(sensor.high).unwrap_or(100.0) as f64;
            let warning = sensor.warning_threshold() as f64 / limit;
            row.name.set_label(&sensor_name(sensor));
            row.meter
                .set_value(sensor.celsius as f64 / limit, warning.min(0.95), 0.96);
            row.value.set_label(&format!("{:.0} °C", sensor.celsius));
        }
    }
}

fn sensor_name(sensor: &TemperatureSensor) -> String {
    if sensor.label == sensor.chip {
        sensor.chip.clone()
    } else {
        format!("{} · {}", sensor.label, sensor.chip)
    }
}

/// Name of the device with the most traffic right now, else overall.
fn busiest(channels: &[Channel]) -> String {
    let key = |c: &&Channel| {
        let t = &c.traffic;
        (
            (t.in_rate + t.out_rate) as u64,
            t.in_total.saturating_add(t.out_total),
        )
    };
    channels
        .iter()
        .max_by_key(key)
        .map(|c| c.name.clone())
        .unwrap_or_default()
}

/// Cards and meters are not interactive; keep them out of the tab order.
fn append_unfocusable(flow: &gtk4::FlowBox, child: &impl IsA<gtk4::Widget>) {
    let wrapper = gtk4::FlowBoxChild::builder()
        .child(child)
        .focusable(false)
        .build();
    flow.append(&wrapper);
}
