// rust-system-monitor - src/ui/mod.rs
// GTK4 + libadwaita frontend.
// SPDX-License-Identifier: GPL-2.0-or-later

//! Frontend.
//!
//! The UI is split into one module per tab, plus a thin `application`
//! bootstrap and a `window` that hosts the `AdwToolbarView` with the
//! tab bar. Each tab owns its own state and is driven by a snapshot
//! delivered via the `BackendHandle`.
//!
//! The `clone!` macro from glib-rs 0.20 exists in two flavours: the
//! old-style `clone!(@weak x => ...)` syntax (which is deprecated but
//! still compiles) and the new `clone!(weak x, || ...)` syntax. We use
//! the old style because it is more readable and the migration is
//! mechanical; the deprecation warning is silenced at the module level.

#![allow(deprecated)]

pub mod application;
pub mod chart;
pub mod file_systems_view;
pub mod processes_view;
pub mod resources_view;
pub mod window;

pub use application::Application;
pub use chart::HistoryChart;
pub use window::MainWindow;
