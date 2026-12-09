// rust-system-monitor - src/lib.rs
// Library entry point so integration tests under `tests/` can import
// the backend types. The binary entry point lives in `main.rs`.
// SPDX-License-Identifier: GPL-2.0-or-later

#![allow(clippy::needless_lifetimes)]

pub mod backend;
pub mod config;

// The `ui` module pulls in `gtk4` and `libadwaita`, which we do not want
// to require when running unit tests on a headless CI. We expose it only
// when the `ui` feature is enabled (which is on by default for the bin).
#[cfg(feature = "ui")]
pub mod ui;

/// Convenience re-exports for tests and external consumers.
pub use backend::{Collector, ProcessInfo, SystemStats};
