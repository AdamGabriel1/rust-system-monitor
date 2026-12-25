// rust-system-monitor - src/ui/process_dialog.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Live details of one process.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::backend::actions::Signal;
use crate::backend::process::{Pid, ProcessDetails, ProcessInfo};
use crate::format;
use crate::i18n::{tr, trf};
use crate::ui::chart::{HistoryChart, Scale};
use crate::ui::context::Context;
use crate::ui::process_actions::{self, Target};
use crate::ui::resources_view::{color, CPU, MEMORY};

pub struct ProcessDialog {
    context: Rc<Context>,
    target: Target,
    dialog: adw::Dialog,
    banner: adw::Banner,
    end: gtk4::Button,
    cpu: HistoryChart,
    memory: HistoryChart,
    status: adw::ActionRow,
    cpu_row: adw::ActionRow,
    memory_row: adw::ActionRow,
    disk: adw::ActionRow,
    threads: adw::ActionRow,
    files: adw::ActionRow,
    /// Reading memory maps is slow, so details refresh less often.
    refreshes: Cell<u32>,
}

impl ProcessDialog {
    pub fn new(context: &Rc<Context>, info: &ProcessInfo) -> Rc<Self> {
        let details = ProcessDetails::read(info.pid).unwrap_or_default();
        let target = Target::from(info);

        let chart = |title: &str, rgb, scale, format: fn(f64) -> String| {
            let chart = HistoryChart::new(title, scale, format);
            chart.set_series(vec![(title.to_owned(), color(rgb), VecDeque::new())]);
            let settings = context.settings.get();
            chart.set_window(60, settings.interval_ms);
            let heading = gtk4::Label::builder()
                .label(title)
                .xalign(0.0)
                .css_classes(["heading"])
                .build();
            let side = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
            side.append(&heading);
            side.append(&chart);
            (chart, side)
        };
        let (cpu, cpu_box) = chart(tr("CPU"), CPU, Scale::Auto(8.0), |v| format!("{v:.0}%"));
        let (memory, memory_box) = chart(tr("Memory"), MEMORY, Scale::Auto(1048576.0), |v| {
            format::size(v as u64)
        });
        let charts = gtk4::Box::builder().spacing(12).homogeneous(true).build();
        charts.append(&cpu_box);
        charts.append(&memory_box);

        let live = adw::PreferencesGroup::new();
        let [status, cpu_row, memory_row, disk, threads, files] =
            ["Status", "CPU", "Memory", "Disk", "Threads", "Open Files"].map(|title| {
                let row = property_row(tr(title), "");
                live.add(&row);
                row
            });

        let identity = adw::PreferencesGroup::new();
        let path = |p: Option<std::path::PathBuf>| p.map(|p| p.display().to_string());
        let fixed = [
            ("PID", Some(info.pid.to_string())),
            ("Parent PID", Some(info.ppid.to_string())),
            ("User", Some(info.user.to_string())),
            ("Started", started(info.start_ticks)),
            ("Executable", path(details.executable.clone())),
            (
                "Command",
                Some(info.cmdline.to_string()).filter(|c| !c.is_empty()),
            ),
            ("Working Directory", path(details.working_dir.clone())),
            ("Unit", details.unit.clone()),
        ];
        for (title, value) in fixed {
            if let Some(value) = value {
                identity.add(&property_row(tr(title), &value));
            }
        }

        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(18)
            .margin_top(12)
            .margin_bottom(24)
            .margin_start(18)
            .margin_end(18)
            .build();
        content.append(&charts);
        content.append(&live);
        content.append(&identity);

        let end = gtk4::Button::builder()
            .label(tr("_End Process"))
            .use_underline(true)
            .css_classes(["destructive-action"])
            .build();
        let header = adw::HeaderBar::new();
        header.pack_start(&end);
        let banner = adw::Banner::new(tr("This process has ended"));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.add_top_bar(&banner);
        view.set_content(Some(
            &gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .propagate_natural_height(true)
                .child(&content)
                .build(),
        ));
        let dialog = adw::Dialog::builder()
            .title(&*info.name)
            .content_width(560)
            .content_height(640)
            .child(&view)
            .build();

        let this = Rc::new(Self {
            context: Rc::clone(context),
            target,
            dialog,
            banner,
            end,
            cpu,
            memory,
            status,
            cpu_row,
            memory_row,
            disk,
            threads,
            files,
            refreshes: Cell::new(0),
        });
        this.end.connect_clicked(glib::clone!(
            #[weak]
            this,
            move |button| process_actions::signal(
                &this.context,
                button,
                this.target.clone(),
                Signal::Terminate
            )
        ));
        // The dialog widget keeps this object alive until it is closed.
        let alive = Cell::new(Some(Rc::clone(&this)));
        this.dialog.connect_closed(move |_| drop(alive.take()));
        this.update(Some(info));
        this
    }

    pub fn pid(&self) -> Pid {
        self.target.pid
    }

    pub fn present(&self, parent: &impl IsA<gtk4::Widget>) {
        self.dialog.present(Some(parent));
    }

    /// `None` once the process is gone.
    pub fn update(&self, info: Option<&ProcessInfo>) {
        let info = info.filter(|p| p.start_ticks == self.target.start_ticks);
        self.banner.set_revealed(info.is_none());
        self.end.set_sensitive(info.is_some());
        let Some(info) = info else {
            return;
        };
        self.cpu.push(&[info.cpu_percent]);
        self.memory.push(&[info.memory_bytes as f32]);

        self.status.set_subtitle(tr(info.status.label()));
        self.cpu_row.set_subtitle(&trf(
            "{}% · {} of CPU time",
            &[
                &format!("{:.1}", info.cpu_percent),
                &format::cpu_time(info.cpu_time_secs),
            ],
        ));
        self.threads
            .set_subtitle(&format!("{} · nice {}", info.threads, info.nice));
        self.disk.set_visible(info.disk_read.is_some());
        if let (Some(read), Some(write)) = (info.disk_read, info.disk_write) {
            self.disk.set_subtitle(&trf(
                "Reading {} · Writing {}",
                &[&format::rate(read, false), &format::rate(write, false)],
            ));
        }

        let count = self.refreshes.replace(self.refreshes.get() + 1);
        if count % 5 != 0 {
            return;
        }
        let details = ProcessDetails::read(info.pid).unwrap_or_default();
        let mut memory = trf("{} resident", &[&format::size(info.memory_bytes)]);
        if let Some(pss) = details.proportional_bytes {
            memory += " · ";
            memory += &trf("{} without shared parts", &[&format::size(pss)]);
        }
        if let Some(swap) = details.swap_bytes.filter(|s| *s > 0) {
            memory += " · ";
            memory += &trf("{} in swap", &[&format::size(swap)]);
        }
        self.memory_row.set_subtitle(&memory);
        self.files.set_visible(details.open_files.is_some());
        if let Some(files) = details.open_files {
            self.files.set_subtitle(&files.to_string());
        }
    }
}

/// Read-only row: small title, prominent selectable value.
pub fn property_row(title: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .subtitle_selectable(true)
        .css_classes(["property"])
        .build();
    row.set_subtitle(value);
    row
}

fn started(start_ticks: u64) -> Option<String> {
    let boot = procfs::boot_time_secs().ok()?;
    let seconds = boot + start_ticks / procfs::ticks_per_second().max(1);
    let time = glib::DateTime::from_unix_local(seconds as i64).ok()?;
    time.format("%x %X").ok().map(String::from)
}
