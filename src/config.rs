// rust-system-monitor - src/config.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Application-wide constants.

use std::time::Duration;

/// Must match the basename of the `.desktop` file and of the icons:
/// Wayland compositors use it to find both.
pub const APPLICATION_ID: &str = "com.github.rust-system-monitor";
pub const APPLICATION_NAME: &str = "Rust System Monitor";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const WEBSITE: &str = "https://github.com/AdamGabriel1/rust-system-monitor";

pub const DEFAULT_SAMPLE_INTERVAL: Duration = Duration::from_millis(1000);
/// Lower bound for the sampling interval, so that the monitor can never
/// become the busiest process on the machine.
pub const MIN_SAMPLE_INTERVAL: Duration = Duration::from_millis(250);
/// How often mounted file systems are measured. They change slowly.
pub const FILESYSTEM_INTERVAL: Duration = Duration::from_secs(5);

/// Samples retained for each graph (the longest selectable window).
pub const HISTORY_CAPACITY: usize = 600;

/// Snapshots queued towards the UI before new ones are dropped.
pub const SNAPSHOT_CHANNEL_CAPACITY: usize = 2;

pub const NICE_MIN: i32 = -20;
pub const NICE_MAX: i32 = 19;
