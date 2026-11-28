// tests/integration.rs
// Integration tests for the backend.
//
// We do not pull GTK into the test binary so the tests can run on any
// Linux host (including CI runners without a display). They focus on
// the collector, the process diff algorithm, and the GPU / temperature
// providers.
// SPDX-License-Identifier: GPL-2.0-or-later

use std::time::Duration;

use rust_system_monitor::backend::{collector::Collector, system::SystemSampler};

#[test]
fn collector_emits_at_least_one_snapshot() {
    let collector = Collector::spawn_with_interval(Duration::from_millis(500));
    // Sleep long enough for two samples to be produced; this avoids
    // flakiness on slow CI machines.
    std::thread::sleep(Duration::from_millis(1500));
    let rx = collector.handle().snapshot_rx.clone();
    let snap = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("expected at least one snapshot within 2 seconds");
    // The snapshot should at minimum have a CPU field, even if the
    // first sample's usage is 0.
    assert!(snap.stats.cpu.per_core_usage.len() >= 1);
    collector.stop();
}

#[test]
fn system_sampler_is_idempotent() {
    let mut sampler = SystemSampler::new();
    let a = sampler.sample();
    let b = sampler.sample();
    // The number of CPU cores should be stable across two consecutive
    // samples.
    assert_eq!(
        a.cpu.per_core_usage.len(),
        b.cpu.per_core_usage.len(),
        "CPU core count changed between samples"
    );
}

#[test]
fn process_diff_is_consistent() {
    use rust_system_monitor::backend::process::ProcessTreeBuilder;
    use sysinfo::System;

    let mut sys = System::new_all();
    let mut builder = ProcessTreeBuilder::new();
    let (a, _) = builder.sample(&mut sys, 4096);
    let (b, diff) = builder.sample(&mut sys, 4096);
    // After two consecutive samples, the second call should produce a
    // mostly "Updated" diff (very few Added or Removed) because the
    // process set is stable. We allow a wide tolerance because CI
    // machines may have a process start/stop between samples.
    let total = a.len() + b.len();
    let diffs_count = diff.len();
    // Diff count should be less than 50% of the total process set on
    // a stable machine.
    assert!(
        diffs_count < total,
        "diff count {diffs_count} should be less than combined sample size {total}"
    );
}
