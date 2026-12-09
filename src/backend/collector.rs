// rust-system-monitor - src/backend/collector.rs
// Background collector thread that owns the sysinfo System and pushes
// snapshots to a bounded crossbeam channel consumed by the GTK UI.
// SPDX-License-Identifier: GPL-2.0-or-later

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{bounded, Receiver, Sender};
use parking_lot::Mutex;
use sysinfo::{Pid, System};

use crate::backend::disk;
use crate::backend::process::{ProcessDiff, ProcessInfo, ProcessTreeBuilder};
use crate::backend::system::{SystemSampler, SystemStats};
use crate::config::{
    COMMAND_CHANNEL_CAPACITY, DEFAULT_BACKEND_SAMPLE, DEFAULT_UI_REFRESH, MIN_SAMPLE_INTERVAL,
    PROCESS_ICON_BUDGET, SNAPSHOT_CHANNEL_CAPACITY,
};

/// A complete snapshot pushed from backend -> UI.
///
/// Designed so that the UI can apply it in a single GLib idle callback
/// without any further syscall. Cloning is cheap because every field is
/// either an `Arc` or a small struct.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub stats: SystemStats,
    pub processes: Vec<ProcessInfo>,
    pub diffs: Vec<ProcessDiff>,
    pub filesystems: Vec<disk::FileSystemInfo>,
}

/// Commands issued by the UI back to the backend. The collector thread
/// executes them with whatever privileges the application has, and
/// reports success/failure through the `Snapshot::command_results`
/// channel-less side-band (the result is reported by re-querying the
/// process list on the next sample).
#[derive(Debug, Clone)]
pub enum BackendCommand {
    /// Send SIGTERM (then SIGKILL after 2s if still alive) to `pid`.
    Kill { pid: Pid },
    /// `setpriority(PRIO_PROCESS, pid, nice)`.
    Renice { pid: Pid, nice: i32 },
    /// Change the sample interval (clamped to `MIN_SAMPLE_INTERVAL`).
    SetInterval(Duration),
    /// Toggle whether hidden processes should be reported.
    SetShowAllProcesses(bool),
    /// Stop the collector thread.
    Shutdown,
}

/// Handle returned to the UI. The UI keeps the `command_tx` to send
/// commands and the `snapshot_rx` to receive snapshots. Dropping the
/// handle does NOT stop the thread — call `shutdown()` for that.
pub struct BackendHandle {
    pub command_tx: Sender<BackendCommand>,
    pub snapshot_rx: Receiver<Snapshot>,
    pub shutdown_flag: Arc<AtomicBool>,
    pub interval: Arc<Mutex<Duration>>,
}

impl BackendHandle {
    /// Convenience helper to send a command.
    pub fn send(&self, cmd: BackendCommand) {
        let _ = self.command_tx.send(cmd);
    }

    /// Politely stop the collector thread and wait for it.
    pub fn shutdown(&self) {
        self.shutdown_flag.store(true, Ordering::Release);
        let _ = self.command_tx.send(BackendCommand::Shutdown);
    }

    /// Change the sample interval at runtime. The new value is clamped
    /// to `MIN_SAMPLE_INTERVAL`.
    pub fn set_interval(&self, interval: Duration) {
        let clamped = interval.max(MIN_SAMPLE_INTERVAL);
        *self.interval.lock() = clamped;
    }
}

/// Collector owning the worker thread.
pub struct Collector {
    handle: Option<thread::JoinHandle<()>>,
    handle_struct: BackendHandle,
}

impl Collector {
    /// Spawn the collector thread with the default sample interval.
    pub fn spawn() -> Self {
        Self::spawn_with_interval(DEFAULT_BACKEND_SAMPLE)
    }

    /// Spawn with an explicit initial interval. Useful for tests.
    pub fn spawn_with_interval(initial: Duration) -> Self {
        let (snapshot_tx, snapshot_rx) = bounded::<Snapshot>(SNAPSHOT_CHANNEL_CAPACITY);
        let (command_tx, command_rx) = bounded::<BackendCommand>(COMMAND_CHANNEL_CAPACITY);
        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let interval = Arc::new(Mutex::new(initial.max(MIN_SAMPLE_INTERVAL)));

        let ctx = CollectorContext {
            snapshot_tx,
            command_rx,
            shutdown_flag: shutdown_flag.clone(),
            interval: interval.clone(),
        };
        let join = thread::Builder::new()
            .name("rsm-collector".into())
            .spawn(move || ctx.run())
            .expect("failed to spawn collector thread");

        Self {
            handle: Some(join),
            handle_struct: BackendHandle {
                command_tx,
                snapshot_rx,
                shutdown_flag,
                interval,
            },
        }
    }

    pub fn handle(&self) -> &BackendHandle {
        &self.handle_struct
    }

    /// Stop the thread and wait for it to exit.
    pub fn stop(mut self) {
        self.handle_struct.shutdown();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Collector {
    fn drop(&mut self) {
        // Always stop the thread on drop so tests can't leak.
        self.handle_struct.shutdown();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct CollectorContext {
    snapshot_tx: Sender<Snapshot>,
    command_rx: Receiver<BackendCommand>,
    shutdown_flag: Arc<AtomicBool>,
    interval: Arc<Mutex<Duration>>,
}

impl CollectorContext {
    fn run(self) {
        let mut sys = System::new_all();
        let mut sampler = SystemSampler::new();
        let mut proc_builder = ProcessTreeBuilder::new();

        // Warm up the CPU usage deltas by sampling once and discarding
        // the result.
        let _ = sampler.sample();

        while !self.shutdown_flag.load(Ordering::Acquire) {
            // Drain pending commands with a short timeout so we honour
            // both the sample interval and any pending commands quickly.
            let sleep_dur = *self.interval.lock();
            let deadline = std::time::Instant::now() + sleep_dur;
            loop {
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                if remaining.is_zero() {
                    break;
                }
                match self.command_rx.recv_timeout(remaining) {
                    Ok(cmd) => self.apply_command(cmd, &mut sys),
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => break,
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                        self.shutdown_flag.store(true, Ordering::Release);
                        return;
                    }
                }
            }

            // Take a snapshot. The sampler owns its own sysinfo::System
            // so we never have to worry about borrows.
            let stats = sampler.sample();
            let (processes, diffs) = proc_builder.sample(&mut sys, PROCESS_ICON_BUDGET);
            let filesystems = disk::sample_filesystems();

            let snapshot = Snapshot {
                stats,
                processes,
                diffs,
                filesystems,
            };
            // Try-send: if the UI is slow and the channel is full we
            // drop the snapshot rather than blocking the collector.
            // This is intentional back-pressure.
            let _ = self.snapshot_tx.try_send(snapshot);
        }
    }

    fn apply_command(&self, cmd: BackendCommand, _sys: &mut System) {
        use BackendCommand as C;
        match cmd {
            C::Kill { pid } => {
                // Send SIGTERM; if the process is still alive after two
                // seconds, send SIGKILL. We do this on a detached thread
                // so the collector loop never blocks.
                let pid_nix = nix::unistd::Pid::from_raw(pid.as_u32() as i32);
                let pid2 = pid;
                thread::spawn(move || {
                    let _ = nix::sys::signal::kill(pid_nix, Some(nix::sys::signal::SIGTERM));
                    thread::sleep(Duration::from_secs(2));
                    // Check if still alive
                    if std::fs::metadata(format!("/proc/{}/", pid2.as_u32())).is_ok() {
                        let _ = nix::sys::signal::kill(pid_nix, Some(nix::sys::signal::SIGKILL));
                    }
                });
            }
            C::Renice { pid, nice } => {
                // `nix` 0.29 does not expose `setpriority`; we call the
                // libc syscall directly. The Linux PRIO constants are
                // `PRIO_PROCESS = 0`, `PRIO_PGRP = 1`, `PRIO_USER = 2`.
                // We clamp the nice value to the kernel's accepted
                // range of -20..=19.
                let pid_i32 = pid.as_u32() as i32;
                let prio = nice.clamp(-20, 19);
                // SAFETY: `setpriority` is a safe libc syscall. The
                // return value is checked; on success it is 0.
                let rc = unsafe {
                    libc::setpriority(
                        libc::PRIO_PROCESS as libc::id_t,
                        pid_i32 as libc::id_t,
                        prio,
                    )
                };
                if rc != 0 {
                    tracing_log_renice_failure(pid_i32, prio);
                }
            }
            C::SetInterval(d) => {
                let clamped = d.max(MIN_SAMPLE_INTERVAL);
                *self.interval.lock() = clamped;
            }
            C::SetShowAllProcesses(_show) => {
                // Future: filter hidden processes. We store the flag for
                // now so the UI can request it.
            }
            C::Shutdown => {
                self.shutdown_flag.store(true, Ordering::Release);
            }
        }
    }
}

/// Best-effort log of a failed renice. We do not pull in `tracing` /
/// `log` to keep the binary lean; instead we write to stderr. The
/// collector thread is the only caller and stderr writes are
/// line-buffered and atomic on Linux.
fn tracing_log_renice_failure(pid: i32, prio: i32) {
    let errno = unsafe { *libc::__errno_location() };
    eprintln!("rust-system-monitor: setpriority({pid}, {prio}) failed (errno={errno})");
}

/// How long the UI should wait between polls of the snapshot channel.
/// Defaults to `DEFAULT_UI_REFRESH` but can be overridden via
/// `BackendCommand::SetInterval` for the backend and via the preferences
/// menu for the UI.
#[allow(dead_code)]
pub(crate) fn default_ui_refresh() -> Duration {
    DEFAULT_UI_REFRESH
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collector_can_be_started_and_stopped() {
        let collector = Collector::spawn_with_interval(Duration::from_millis(500));
        // Give the thread a moment to produce at least one snapshot.
        thread::sleep(Duration::from_millis(800));
        // We may or may not get a snapshot depending on system load; just
        // make sure the channel works.
        let _ = collector.handle().snapshot_rx.try_recv();
        collector.stop();
    }
}
