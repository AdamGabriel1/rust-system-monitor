// rust-system-monitor - src/ui/application.rs
// GApplication bootstrap with libadwaita.
// SPDX-License-Identifier: GPL-2.0-or-later

use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;

use crate::config;
use crate::ui::window::MainWindow;

/// The `gio::Application` wrapper. We implement it manually rather than
/// using the `gtk::Application` builder pattern so that we can hook
/// `activate` cleanly and own the `MainWindow` lifecycle.
#[derive(Debug)]
pub struct Application {
    app: gtk4::Application,
}

impl Application {
    pub fn new() -> Self {
        let app = gtk4::Application::builder()
            .application_id(config::APPLICATION_ID)
            .flags(gio::ApplicationFlags::FLAGS_NONE)
            .build();

        // Initialise libadwaita as early as possible so the GTK theme
        // is already set up before the first window is constructed. The
        // `Result` is intentionally discarded: if libadwaita fails to
        // initialise the app cannot proceed anyway, and panicking inside
        // a GApplication startup hook produces confusing diagnostics.
        app.connect_startup(|_| {
            let _ = libadwaita::init();
        });

        app.connect_activate(move |gtk_app| {
            let win = MainWindow::new(gtk_app);
            win.present();
        });

        Self { app }
    }

    pub fn run(&self) -> glib::ExitCode {
        // Pass empty args to argv: we do not currently parse any CLI
        // flags. If we add any in the future, use clap + `Application::run`
        // with the parsed argv.
        self.app.run_with_args::<&str>(&[])
    }
}

impl Default for Application {
    fn default() -> Self {
        Self::new()
    }
}
