// rust-system-monitor - src/backend/collector.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Background sampling thread.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::backend::disk::{self, FileSystemInfo};
use crate::backend::process::{ProcessInfo, ProcessSampler};
use crate::backend::system::{SystemSampler, SystemStats};
use crate::config::{FILESYSTEM_INTERVAL, MIN_SAMPLE_INTERVAL};

/// Point-in-time state of the machine.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub stats: SystemStats,
    /// `None` while process sampling is switched off.
    pub processes: Option<Vec<ProcessInfo>>,
    pub filesystems: Arc<Vec<FileSystemInfo>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Change the sampling interval (clamped to `MIN_SAMPLE_INTERVAL`).
    SetInterval(Duration),
    /// Scanning every process is by far the most expensive part of a
    /// sample, so the UI turns it off while no view shows processes.
    SetProcessSampling(bool),
    SetPaused(bool),
    /// Sample now instead of waiting for the interval to elapse.
    Refresh,
    Shutdown,
}

/// Owns the sampling thread; dropping it stops the thread.
pub struct Collector {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Collector {
    /// `sink` runs on the collector thread for each snapshot. It must not
    /// block.
    pub fn spawn(interval: Duration, sink: impl FnMut(Snapshot) + Send + 'static) -> Self {
        let (commands, receiver) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("rsm-collector".into())
            .spawn(move || run(interval.max(MIN_SAMPLE_INTERVAL), receiver, sink))
            .expect("failed to spawn the collector thread");
        Self {
            commands,
            thread: Some(thread),
        }
    }

    pub fn send(&self, command: Command) {
        // Only fails once the thread is gone, when nothing is left to do.
        let _ = self.commands.send(command);
    }
}

impl Drop for Collector {
    fn drop(&mut self) {
        self.send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(mut interval: Duration, commands: Receiver<Command>, mut sink: impl FnMut(Snapshot)) {
    let mut system = SystemSampler::new();
    let mut processes = ProcessSampler::new();
    let filesystems = spawn_filesystem_thread();
    let mut sample_processes = true;
    let mut paused = false;

    // Usage figures are differences between two samples. Prime them and
    // publish the first real snapshot quickly rather than after a full
    // interval.
    processes.sample();
    let mut deadline = Instant::now() + Duration::from_millis(250).min(interval);

    loop {
        let command = if paused {
            commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            commands.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        };
        match command {
            Ok(Command::SetInterval(new)) => {
                interval = new.max(MIN_SAMPLE_INTERVAL);
                deadline = deadline.min(Instant::now() + interval);
                continue;
            }
            Ok(Command::SetProcessSampling(on)) => {
                let turned_on = on && !sample_processes;
                sample_processes = on;
                if !turned_on {
                    continue;
                }
            }
            Ok(Command::SetPaused(on)) => {
                paused = on;
                if on {
                    continue;
                }
            }
            Ok(Command::Refresh) => {}
            Ok(Command::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }

        sink(Snapshot {
            stats: system.sample(),
            processes: sample_processes.then(|| processes.sample()),
            filesystems: filesystems
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        });
        deadline = Instant::now() + interval;
    }
}

type SharedFilesystems = Arc<Mutex<Arc<Vec<FileSystemInfo>>>>;

/// Never joined: it may be stuck in `statvfs` on an unreachable server. It
/// exits by itself once the collector has dropped its handle.
fn spawn_filesystem_thread() -> SharedFilesystems {
    let shared = SharedFilesystems::default();
    let weak = Arc::downgrade(&shared);
    let spawned = thread::Builder::new()
        .name("rsm-filesystems".into())
        .spawn(move || loop {
            let list = Arc::new(disk::sample_filesystems());
            match weak.upgrade() {
                Some(shared) => *shared.lock().unwrap_or_else(PoisonError::into_inner) = list,
                None => return,
            }
            thread::sleep(FILESYSTEM_INTERVAL);
        });
    if let Err(error) = spawned {
        eprintln!("rust-system-monitor: file systems unavailable: {error}");
    }
    shared
}
