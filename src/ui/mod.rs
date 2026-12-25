// rust-system-monitor - src/ui/mod.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! GTK 4 / libadwaita front end.
//!
//! [`window`] owns everything: it starts the collector, receives its
//! snapshots on the main thread and passes them to one module per page.

mod chart;
mod context;
mod file_systems_view;
mod meter;
mod preferences;
mod process_actions;
mod process_dialog;
mod processes_view;
mod resources_view;
mod screenshot;
mod settings;
mod system_view;
mod window;

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, glib};
use libadwaita as adw;

use crate::config::{APPLICATION_ID, APPLICATION_NAME, VERSION};
use window::MainWindow;

/// Run the application until its window is closed.
pub fn run() -> glib::ExitCode {
    glib::set_application_name(APPLICATION_NAME);
    let app = adw::Application::builder()
        .application_id(APPLICATION_ID)
        .build();

    app.add_main_option(
        "version",
        glib::Char::from(b'v'),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        "Print the version and exit",
        None,
    );
    app.connect_handle_local_options(|_, options| {
        if options.contains("version") {
            println!("{APPLICATION_NAME} {VERSION}");
            0
        } else {
            -1 // Continue starting up.
        }
    });

    app.connect_startup(|_| {
        let provider = gtk4::CssProvider::new();
        provider.load_from_string(include_str!("../../data/style.css"));
        gtk4::style_context_add_provider_for_display(
            &gdk::Display::default().expect("GTK has a display after startup"),
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        gtk4::Window::set_default_icon_name(APPLICATION_ID);
    });

    // Keeps the window alive; cleared when it closes, which also stops the
    // collector thread.
    let window: Rc<RefCell<Option<Rc<MainWindow>>>> = Rc::default();
    app.connect_activate(move |app| {
        if let Some(window) = &*window.borrow() {
            window.present();
            return;
        }
        let new = MainWindow::new(app);
        new.connect_closed(glib::clone!(
            #[weak]
            window,
            move || {
                window.take();
            }
        ));
        new.present();
        window.replace(Some(new));
    });
    app.run()
}
