// rust-system-monitor - src/ui/context.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! State shared by all parts of the window.

use std::collections::HashMap;

use gtk4::gio;
use gtk4::prelude::*;
use libadwaita as adw;

use crate::backend::host::HostInfo;
use crate::backend::Collector;
use crate::ui::settings::SettingsStore;

pub struct Context {
    pub settings: SettingsStore,
    pub collector: Collector,
    pub host: HostInfo,
    pub toasts: adw::ToastOverlay,
    /// Icons of installed applications by executable name.
    icons: HashMap<String, gio::Icon>,
}

impl Context {
    pub fn new(settings: SettingsStore, collector: Collector) -> Self {
        Self {
            settings,
            collector,
            host: HostInfo::read(),
            toasts: adw::ToastOverlay::new(),
            icons: application_icons(),
        }
    }

    pub fn toast(&self, message: &str) {
        let toast = adw::Toast::builder()
            .title(gtk4::glib::markup_escape_text(message))
            .timeout(4)
            .build();
        self.toasts.add_toast(toast);
    }

    pub fn icon_for(&self, process_name: &str) -> Option<&gio::Icon> {
        self.icons
            .get(process_name)
            .or_else(|| self.icons.get(&process_name.to_lowercase()))
    }
}

fn application_icons() -> HashMap<String, gio::Icon> {
    // Launchers that would otherwise claim the icon of whichever
    // application happens to be started through them.
    const LAUNCHERS: [&str; 9] = [
        "env", "sh", "bash", "flatpak", "snap", "python", "python3", "java", "pkexec",
    ];
    gio::AppInfo::all()
        .into_iter()
        .filter_map(|app| {
            let executable = app.executable();
            let name = executable.file_name()?.to_str()?;
            (!LAUNCHERS.contains(&name)).then_some((name.to_owned(), app.icon()?))
        })
        .collect()
}
