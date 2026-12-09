// rust-system-monitor - src/backend/system.rs
// System-wide stats: CPU, memory, swap, network, GPU, temperature.
// SPDX-License-Identifier: GPL-2.0-or-later

use std::collections::VecDeque;

use sysinfo::{CpuRefreshKind, MemoryRefreshKind, Networks, System};

use crate::backend::gpu::GpuProvider;
use crate::backend::temperature::TemperatureProvider;
use crate::config::HISTORY_CAPACITY;

/// CPU history sample: one `(usage_0..1, frequency_mhz)` pair per core.
#[derive(Debug, Clone)]
pub struct CpuSample {
    pub per_core_usage: Vec<f32>,
    pub global_usage: f32,
    /// Per-core frequency in MHz, when available.
    pub frequencies_mhz: Vec<Option<u64>>,
}

/// Rolling buffer of CPU samples used to draw the resources graph.
#[derive(Debug, Clone)]
pub struct CpuHistory {
    pub samples: VecDeque<CpuSample>,
    pub capacity: usize,
}

impl CpuHistory {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(8);
        Self {
            samples: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    pub fn push(&mut self, sample: CpuSample) {
        if self.samples.len() == self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
    }

    pub fn last(&self) -> Option<&CpuSample> {
        self.samples.back()
    }
}

impl Default for CpuHistory {
    fn default() -> Self {
        Self::new(HISTORY_CAPACITY)
    }
}

/// Memory + swap snapshot in bytes.
#[derive(Debug, Clone, Copy, Default)]
pub struct MemoryStats {
    pub total: u64,
    pub used: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_used: u64,
}

/// Network counters since boot.
#[derive(Debug, Clone, Copy, Default)]
pub struct NetworkStats {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub rx_packets: u64,
    pub tx_packets: u64,
}

/// A single point on the memory graph.
#[derive(Debug, Clone, Copy)]
pub struct MemorySample {
    pub ram_used: u64,
    pub ram_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
}

#[derive(Debug, Clone)]
pub struct ResourceHistory<T: Clone> {
    pub samples: VecDeque<T>,
    pub capacity: usize,
}

impl<T: Clone> ResourceHistory<T> {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(8);
        Self {
            samples: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    pub fn push(&mut self, sample: T) {
        if self.samples.len() == self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.samples.iter()
    }
}

/// Aggregated GPU sample. Each entry corresponds to one GPU detected by
/// the platform-specific provider (NVIDIA/AMD/Intel).
#[derive(Debug, Clone)]
pub struct GpuSnapshot {
    pub devices: Vec<GpuDeviceSample>,
}

#[derive(Debug, Clone)]
pub struct GpuDeviceSample {
    pub vendor: String,
    pub model: String,
    pub usage_percent: Option<f32>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub temperature_c: Option<f32>,
    pub fan_percent: Option<f32>,
    pub power_watts: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct TemperatureSnapshot {
    pub sensors: Vec<TemperatureSensor>,
}

#[derive(Debug, Clone)]
pub struct TemperatureSensor {
    pub label: String,
    pub temp_c: f32,
    pub high_c: Option<f32>,
    pub critical_c: Option<f32>,
}

/// Top-level snapshot pushed to the UI channel.
#[derive(Debug, Clone)]
pub struct SystemStats {
    pub cpu: CpuSample,
    pub memory: MemoryStats,
    pub network: NetworkStats,
    pub load_avg: [f64; 3],
    pub uptime_secs: u64,
    pub gpu: GpuSnapshot,
    pub temperature: TemperatureSnapshot,
}

/// Sampler that owns its `sysinfo::System` and the GPU / temperature
/// providers. Designed to live inside the collector thread.
pub struct SystemSampler {
    sys: System,
    networks: Networks,
    gpu: GpuProvider,
    temperature: TemperatureProvider,
}

impl SystemSampler {
    pub fn new() -> Self {
        let mut sys = System::new();
        sys.refresh_cpu_specifics(CpuRefreshKind::everything().with_frequency());
        sys.refresh_memory_specifics(MemoryRefreshKind::everything());
        // Since sysinfo 0.30, `Networks` is a separate type. We refresh
        // it on every sample because the cost is negligible (a single
        // read of `/proc/net/dev`).
        let mut networks = Networks::new_with_refreshed_list();
        networks.refresh();
        Self {
            sys,
            networks,
            gpu: GpuProvider::detect(),
            temperature: TemperatureProvider::detect(),
        }
    }

    /// Take a single snapshot. CPU usage in `sysinfo` needs *two* samples
    /// (because it is computed as delta of jiffies), so the first call
    /// will report zeros; subsequent calls report real numbers.
    pub fn sample(&mut self) -> SystemStats {
        // First refresh CPU so the next tick has a delta to compare with.
        self.sys
            .refresh_cpu_specifics(CpuRefreshKind::everything().with_frequency());
        // Tiny sleep so the kernel bookkeeping actually advances; sysinfo
        // documents this requirement.
        std::thread::sleep(std::time::Duration::from_millis(50));
        self.sys
            .refresh_cpu_specifics(CpuRefreshKind::everything().with_frequency());
        self.sys
            .refresh_memory_specifics(MemoryRefreshKind::everything());
        self.networks.refresh();

        let cpus = self.sys.cpus();
        let per_core_usage: Vec<f32> = cpus.iter().map(|c| c.cpu_usage() / 100.0).collect();
        let global_usage = self.sys.global_cpu_usage() / 100.0;
        let frequencies_mhz: Vec<Option<u64>> = cpus.iter().map(|c| Some(c.frequency())).collect();

        let total = self.sys.total_memory();
        let used = self.sys.used_memory();
        let available = self.sys.available_memory();
        let swap_total = self.sys.total_swap();
        let swap_used = self.sys.used_swap();

        let (rx_bytes, tx_bytes, rx_packets, tx_packets) =
            self.networks
                .list()
                .iter()
                .fold((0u64, 0u64, 0u64, 0u64), |acc, (_, n)| {
                    (
                        acc.0 + n.total_received(),
                        acc.1 + n.total_transmitted(),
                        acc.2 + n.total_packets_received(),
                        acc.3 + n.total_packets_transmitted(),
                    )
                });

        let load_avg = sysinfo::System::load_average();
        let uptime_secs = System::uptime();

        let gpu = self.gpu.sample();
        let temperature = self.temperature.sample();

        SystemStats {
            cpu: CpuSample {
                per_core_usage,
                global_usage,
                frequencies_mhz,
            },
            memory: MemoryStats {
                total,
                used,
                available,
                swap_total,
                swap_used,
            },
            network: NetworkStats {
                rx_bytes,
                tx_bytes,
                rx_packets,
                tx_packets,
            },
            load_avg: [load_avg.one, load_avg.five, load_avg.fifteen],
            uptime_secs,
            gpu,
            temperature,
        }
    }
}

impl Default for SystemSampler {
    fn default() -> Self {
        Self::new()
    }
}
