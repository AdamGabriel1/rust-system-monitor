// rust-system-monitor - src/config.rs
// Application-wide configuration constants.
// SPDX-License-Identifier: GPL-2.0-or-later

use std::time::Duration;

/// Application metadata used by GApplication / libadwaita.
pub const APPLICATION_ID: &str = "com.github.RustSystemMonitor";
pub const APPLICATION_NAME: &str = "Rust System Monitor";
/// Version string shown in the About dialog.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Default UI refresh interval (how often the GTK widgets are repainted
/// from the latest snapshot available in the UI channel).
pub const DEFAULT_UI_REFRESH: Duration = Duration::from_millis(1000);

/// Backend sampling interval. The backend thread polls `/proc` and
/// `sysinfo` at this cadence, then emits a `Snapshot` to the UI channel.
pub const DEFAULT_BACKEND_SAMPLE: Duration = Duration::from_millis(1000);

/// Minimum interval the backend is allowed to sample at. Prevents users
/// from melting their CPU by configuring an absurd refresh rate.
pub const MIN_SAMPLE_INTERVAL: Duration = Duration::from_millis(250);

/// Length of the circular buffer used to keep historical samples for the
/// resource graphs. At a 1-second sample this represents 10 minutes of
/// history, which matches the upstream GNOME System Monitor default.
pub const HISTORY_CAPACITY: usize = 600;

/// When the process list exceeds this count we skip per-process icon
/// resolution entirely to keep memory bounded. The threshold is well
/// above the count of processes on a typical desktop.
pub const PROCESS_ICON_BUDGET: usize = 4096;

/// Hard cap on the number of process rows we materialise into the
/// `gio::ListStore`. With virtualisation (`gtk::ColumnView`) only the
/// visible rows are bound to widgets, so this is mostly a safety bound.
pub const PROCESS_ROW_CAP: usize = 1 << 16;

/// Channel capacity for backend -> UI communication. Bounded to provide
/// natural back-pressure if the UI is slower than the sampler.
pub const SNAPSHOT_CHANNEL_CAPACITY: usize = 4;

/// Channel capacity for high-priority UI -> backend commands (kill,
/// renice, ...). Smaller because commands are rare and must not linger.
pub const COMMAND_CHANNEL_CAPACITY: usize = 16;

/// Nice priority bounds (Linux PRIO). Valid range is -20..=19.
pub const NICE_MIN: i32 = -20;
pub const NICE_MAX: i32 = 19;

/// Available UI refresh presets (seconds) shown in the preferences menu.
pub const REFRESH_PRESETS_SECS: &[u64] = &[1, 2, 5, 10];

/// Helper that turns a "seconds" preset into a `Duration`.
pub fn preset_to_duration(secs: u64) -> Duration {
    Duration::from_secs(secs)
}
