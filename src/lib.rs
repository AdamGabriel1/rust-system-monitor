// rust-system-monitor - src/lib.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Library half of the monitor.
//!
//! [`backend`] never touches GTK, so it builds and tests on a headless
//! machine with `--no-default-features`. The `ui` module needs GTK 4 and
//! libadwaita and sits behind the `ui` feature.

pub mod backend;
pub mod config;
pub mod format;
pub mod i18n;

#[cfg(feature = "ui")]
pub mod ui;
