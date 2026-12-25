// rust-system-monitor - src/backend/mod.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! System data collection, fully decoupled from GTK.
//!
//! The [`collector`] thread samples `/proc` and `/sys` and hands each
//! [`Snapshot`] to a callback. File systems are measured on a separate
//! thread because `statvfs(2)` can block forever on a dead network mount.

pub mod actions;
pub mod battery;
pub mod collector;
pub mod disk;
pub mod gpu;
pub mod host;
pub mod process;
pub mod system;
pub mod temperature;

pub use collector::{Collector, Command, Snapshot};
pub use process::{Pid, ProcessInfo};
pub use system::SystemStats;

use std::path::Path;
use std::str::FromStr;

/// Read and parse a single-value sysfs attribute.
pub(crate) fn read_value<T: FromStr>(path: impl AsRef<Path>) -> Option<T> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Read a sysfs attribute as text; `None` when missing or blank.
pub(crate) fn read_text(path: impl AsRef<Path>) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
