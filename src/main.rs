// rust-system-monitor - src/main.rs
// SPDX-License-Identifier: GPL-2.0-or-later

#[cfg(feature = "ui")]
fn main() -> gtk4::glib::ExitCode {
    rust_system_monitor::ui::run()
}

#[cfg(not(feature = "ui"))]
fn main() -> std::process::ExitCode {
    eprintln!("rust-system-monitor was built without the `ui` feature.");
    std::process::ExitCode::FAILURE
}
