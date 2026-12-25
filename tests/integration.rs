// rust-system-monitor - tests/integration.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! End-to-end tests of the collector against the running kernel. They need
//! neither a display nor GTK.

use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use rust_system_monitor::backend::{Collector, Command, Snapshot};

const TIMEOUT: Duration = Duration::from_secs(10);

fn start(interval: Duration) -> (Collector, Receiver<Snapshot>) {
    let (tx, rx) = mpsc::channel();
    let collector = Collector::spawn(interval, move |snapshot| {
        let _ = tx.send(snapshot);
    });
    (collector, rx)
}

#[test]
fn snapshots_contain_the_own_process() {
    let (_collector, rx) = start(Duration::from_millis(250));
    let snapshot = rx.recv_timeout(TIMEOUT).unwrap();
    let me = std::process::id() as i32;
    let processes = snapshot.processes.unwrap();
    assert!(processes.iter().any(|p| p.pid == me));
    assert!(snapshot.stats.memory.total > 0);
}

#[test]
fn process_sampling_can_be_switched_off_and_on() {
    let (collector, rx) = start(Duration::from_millis(250));
    collector.send(Command::SetProcessSampling(false));
    let without = rx.iter().take(20).any(|s| s.processes.is_none());
    assert!(without);
    collector.send(Command::SetProcessSampling(true));
    let with = rx.iter().take(20).any(|s| s.processes.is_some());
    assert!(with);
}

#[test]
fn pause_stops_snapshots_and_resume_is_immediate() {
    let (collector, rx) = start(Duration::from_secs(5));
    rx.recv_timeout(TIMEOUT).unwrap();
    collector.send(Command::SetPaused(true));
    assert!(rx.recv_timeout(Duration::from_millis(700)).is_err());
    collector.send(Command::SetPaused(false));
    rx.recv_timeout(Duration::from_secs(3))
        .expect("resuming must not wait for the 5 s interval");
}

#[test]
fn dropping_the_collector_does_not_wait_for_the_interval() {
    let (collector, rx) = start(Duration::from_secs(60));
    rx.recv_timeout(TIMEOUT).unwrap();
    let begin = Instant::now();
    drop(collector);
    assert!(begin.elapsed() < Duration::from_secs(5));
}
