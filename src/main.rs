// rust-system-monitor - src/main.rs
// Entry point.
// SPDX-License-Identifier: GPL-2.0-or-later
//
// Rust System Monitor — a high-performance reimplementation of GNOME
// System Monitor using GTK4, libadwaita, sysinfo and procfs.
//
// See `README.md` for build instructions and architecture notes.

#![allow(clippy::needless_lifetimes)]

use std::process::ExitCode;

// The crate also exports a library (see `src/lib.rs`) so the integration
// tests under `tests/` can import the backend types. The binary entry
// point pulls in the UI feature, which is on by default.
#[cfg(feature = "ui")]
use rust_system_monitor::ui;

fn main() -> ExitCode {
    #[cfg(not(feature = "ui"))]
    {
        eprintln!("rust-system-monitor was built without the `ui` feature.");
        eprintln!("Rebuild with `cargo build --release` (default features).");
        return ExitCode::FAILURE;
    }
    #[cfg(feature = "ui")]
    {
        // GTK initialisation happens lazily inside `Application::new` via
        // gtk4's `Application::startup` hook, which calls
        // `libadwaita::init()` before the first window is constructed.
        let app = ui::Application::new();
        let code = app.run();
        if code.value() == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }
}
