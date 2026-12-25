// rust-system-monitor - src/ui/system_view.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Facts about the machine, its uptime and its batteries.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::backend::battery::Battery;
use crate::backend::system::SystemStats;
use crate::format;
use crate::i18n::{tr, trf};
use crate::ui::context::Context;
use crate::ui::meter::Meter;
use crate::ui::process_dialog::property_row;

struct BatteryRow {
    root: adw::ActionRow,
    meter: Meter,
}

pub struct SystemView {
    root: adw::PreferencesPage,
    uptime: adw::ActionRow,
    memory: adw::ActionRow,
    gpu: adw::ActionRow,
    battery_group: adw::PreferencesGroup,
    batteries: RefCell<Vec<BatteryRow>>,
}

impl SystemView {
    pub fn new(context: &Rc<Context>) -> Rc<Self> {
        let host = &context.host;
        let root = adw::PreferencesPage::new();

        let software = adw::PreferencesGroup::builder()
            .title(tr("Software"))
            .build();
        let copy = gtk4::Button::builder()
            .icon_name("edit-copy-symbolic")
            .tooltip_text(tr("Copy System Report"))
            .valign(gtk4::Align::Center)
            .css_classes(["flat"])
            .build();
        software.set_header_suffix(Some(&copy));
        let uptime = property_row(tr("Uptime"), "");
        let desktop = match (&host.desktop, &host.session) {
            (Some(desktop), Some(session)) => Some(format!("{desktop} ({session})")),
            (desktop, session) => desktop.clone().or_else(|| session.clone()),
        };
        software.add(&property_row(tr("Computer Name"), &host.hostname));
        software.add(&property_row(tr("Operating System"), &host.os));
        software.add(&property_row(
            tr("Kernel"),
            &format!("{} ({})", host.kernel, host.architecture),
        ));
        if let Some(desktop) = &desktop {
            software.add(&property_row(tr("Desktop"), desktop));
        }
        software.add(&uptime);

        let hardware = adw::PreferencesGroup::builder()
            .title(tr("Hardware"))
            .build();
        let memory = property_row(tr("Memory"), "");
        let gpu = property_row(tr("Graphics"), "");
        if let Some(model) = &host.model {
            hardware.add(&property_row(tr("Model"), model));
        }
        hardware.add(&property_row(
            tr("Processor"),
            &trf(
                "{} · {} cores, {} threads",
                &[&host.cpu_model, &host.cpu_cores, &host.cpu_threads],
            ),
        ));
        hardware.add(&memory);
        hardware.add(&gpu);

        let battery_group = adw::PreferencesGroup::builder()
            .title(tr("Battery"))
            .build();
        root.add(&software);
        root.add(&hardware);
        root.add(&battery_group);

        let view = Rc::new(Self {
            root,
            uptime,
            memory,
            gpu,
            battery_group,
            batteries: RefCell::default(),
        });
        copy.connect_clicked(glib::clone!(
            #[weak]
            view,
            #[weak]
            context,
            move |button| {
                button.clipboard().set_text(&view.report(&context));
                context.toast(tr("Copied to clipboard"));
            }
        ));
        view
    }

    pub fn widget(&self) -> &adw::PreferencesPage {
        &self.root
    }

    pub fn update(&self, stats: &SystemStats) {
        self.uptime
            .set_subtitle(&format::duration(stats.uptime_secs));
        self.memory.set_subtitle(&format::size(stats.memory.total));
        let names: Vec<String> = stats
            .gpus
            .iter()
            .map(|g| format!("{} {}", g.vendor, g.model))
            .collect();
        self.gpu.set_visible(!names.is_empty());
        self.gpu.set_subtitle(&names.join("\n"));
        self.update_batteries(&stats.batteries);
    }

    fn update_batteries(&self, batteries: &[Battery]) {
        self.battery_group.set_visible(!batteries.is_empty());
        let mut rows = self.batteries.borrow_mut();
        if rows.len() != batteries.len() {
            for row in rows.drain(..) {
                self.battery_group.remove(&row.root);
            }
            for battery in batteries {
                let root = property_row(battery.model.as_deref().unwrap_or(&battery.name), "");
                let meter = Meter::new();
                meter.set_hexpand(false);
                root.add_suffix(&meter);
                self.battery_group.add(&root);
                rows.push(BatteryRow { root, meter });
            }
        }
        for (row, battery) in rows.iter().zip(batteries) {
            let mut facts = vec![tr(status_label(&battery.status)).to_owned()];
            if let Some(percent) = battery.percent {
                facts.insert(0, format!("{percent:.0}%"));
                row.meter.set_value(percent as f64 / 100.0, 2.0, 2.0);
            }
            facts.extend(battery.watts.map(|w| format!("{w:.1} W")));
            facts.extend(
                battery
                    .health
                    .map(|h| trf("{} of original capacity", &[&format::percent(h as f64)])),
            );
            facts.extend(battery.cycles.map(|c| trf("{} cycles", &[&c])));
            row.root.set_subtitle(&facts.join(" · "));
        }
    }

    /// Plain text for bug reports.
    fn report(&self, context: &Context) -> String {
        let host = &context.host;
        let mut lines = vec![
            format!("OS: {}", host.os),
            format!("Kernel: {} ({})", host.kernel, host.architecture),
        ];
        lines.extend(host.desktop.as_ref().map(|d| format!("Desktop: {d}")));
        lines.extend(host.model.as_ref().map(|m| format!("Model: {m}")));
        lines.push(format!(
            "CPU: {} ({} cores, {} threads)",
            host.cpu_model, host.cpu_cores, host.cpu_threads
        ));
        for (name, row) in [("Memory", &self.memory), ("GPU", &self.gpu)] {
            let value = row.subtitle().unwrap_or_default();
            if !value.is_empty() {
                lines.push(format!("{name}: {}", value.replace('\n', ", ")));
            }
        }
        lines.join("\n")
    }
}

fn status_label(kernel: &str) -> &'static str {
    match kernel {
        "Charging" => "Charging",
        "Discharging" => "Discharging",
        "Full" => "Full",
        "Not charging" => "Not charging",
        _ => "Unknown",
    }
}
