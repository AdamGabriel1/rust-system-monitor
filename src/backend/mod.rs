// rust-system-monitor - src/backend/mod.rs
// Backend module: system data collection that is fully decoupled from GTK.
// SPDX-License-Identifier: GPL-2.0-or-later

//! Backend of the monitor.
//!
//! The backend runs in its own thread (see [`collector`]) and periodically
//! publishes a [`Snapshot`] of the system state to a bounded channel.
//! The GTK UI consumes the snapshot on the main thread inside a GLib idle
//! callback, so the GTK thread never blocks and the backend never touches
//! GObject directly.
//!
//! Architecture:
//!
//! ```text
//!   ┌────────────────────┐  crossbeam  ┌────────────────────┐
//!   │  collector thread  │ ─────────▶  │  GTK main thread   │
//!   │  sysinfo / procfs  │  Snapshot   │  ColumnView /      │
//!   │  GPU / temp / disk │             │  Cairo charts      │
//!   └────────────────────┘ ◀─────────  └────────────────────┘
//!            ▲                  Command (kill/renice/priority)
//!            │
//!   ┌────────┴───────────┐
//!   │  rayon worker pool │  (parses /proc/<pid>/* in parallel)
//!   └────────────────────┘
//! ```

pub mod collector;
pub mod disk;
pub mod gpu;
pub mod process;
pub mod system;
pub mod temperature;

pub use collector::{BackendCommand, BackendHandle, Collector, Snapshot};
pub use process::{ProcessDiff, ProcessInfo, ProcessTreeBuilder};
pub use system::{CpuHistory, GpuSnapshot, ResourceHistory, SystemStats, TemperatureSnapshot};
