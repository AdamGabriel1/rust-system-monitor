// rust-system-monitor - src/backend/system.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! System-wide figures: CPU, memory, network, disks, GPU, sensors, power.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Instant;

use procfs::{Current, Meminfo};

use crate::backend::battery::{self, Battery};
use crate::backend::gpu::{GpuProvider, GpuSample};
use crate::backend::temperature::{self, TemperatureSensor};

#[derive(Debug, Clone, Default)]
pub struct CpuStats {
    /// 0..=1
    pub usage: f32,
    pub per_core: Vec<f32>,
    /// Mean of the current core frequencies.
    pub frequency_mhz: Option<u32>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MemoryStats {
    pub total: u64,
    /// What applications hold: total minus available.
    pub used: u64,
    pub available: u64,
    /// Reclaimable page cache and buffers.
    pub cached: u64,
    pub swap_total: u64,
    pub swap_used: u64,
}

/// A pair of byte counters: received/sent or read/written.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Traffic {
    pub in_total: u64,
    pub out_total: u64,
    /// Bytes per second.
    pub in_rate: f64,
    pub out_rate: f64,
}

#[derive(Debug, Clone)]
pub struct Channel {
    /// Interface or block device name.
    pub name: String,
    pub traffic: Traffic,
}

#[derive(Debug, Clone, Default)]
pub struct SystemStats {
    pub cpu: CpuStats,
    pub memory: MemoryStats,
    /// Sum over the physical interfaces.
    pub network: Traffic,
    pub interfaces: Vec<Channel>,
    /// Sum over the physical disks.
    pub disk: Traffic,
    pub disks: Vec<Channel>,
    pub load_average: [f32; 3],
    pub uptime_secs: u64,
    pub gpus: Vec<GpuSample>,
    pub temperatures: Vec<TemperatureSensor>,
    pub batteries: Vec<Battery>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct CpuTimes {
    busy: u64,
    total: u64,
}

impl CpuTimes {
    fn usage_since(self, previous: Self) -> f32 {
        let total = self.total.saturating_sub(previous.total);
        if total == 0 {
            return 0.0;
        }
        (self.busy.saturating_sub(previous.busy) as f32 / total as f32).min(1.0)
    }
}

/// Aggregate and per-core times. Cores are keyed by number because offline
/// cores disappear from the file.
fn parse_cpu_times(stat: &str) -> (CpuTimes, Vec<(usize, CpuTimes)>) {
    let mut all = CpuTimes::default();
    let mut cores = Vec::new();
    for line in stat.lines() {
        let Some(rest) = line.strip_prefix("cpu") else {
            break; // The cpu lines come first.
        };
        let mut fields = rest.split(' ');
        let id = fields.next().unwrap_or_default();
        // user nice system idle iowait irq softirq steal; the remaining
        // guest fields are already part of user and nice.
        let mut times = CpuTimes::default();
        for (i, value) in fields.filter(|f| !f.is_empty()).take(8).enumerate() {
            let value: u64 = value.parse().unwrap_or(0);
            times.total += value;
            if i != 3 && i != 4 {
                times.busy += value;
            }
        }
        match id.parse() {
            Ok(core) => cores.push((core, times)),
            Err(_) => all = times,
        }
    }
    (all, cores)
}

/// Turns cumulative counters into rates.
#[derive(Default)]
struct RateMeter {
    previous: HashMap<String, (u64, u64)>,
}

impl RateMeter {
    fn update(&mut self, counters: Vec<(String, u64, u64)>, elapsed: f64) -> Vec<Channel> {
        let mut next = HashMap::with_capacity(counters.len());
        let channels = counters
            .into_iter()
            .map(|(name, in_total, out_total)| {
                // Counters restart when a device is replugged.
                let (old_in, old_out) = self
                    .previous
                    .get(&name)
                    .copied()
                    .unwrap_or((in_total, out_total));
                next.insert(name.clone(), (in_total, out_total));
                Channel {
                    name,
                    traffic: Traffic {
                        in_total,
                        out_total,
                        in_rate: in_total.saturating_sub(old_in) as f64 / elapsed,
                        out_rate: out_total.saturating_sub(old_out) as f64 / elapsed,
                    },
                }
            })
            .collect();
        self.previous = next;
        channels
    }
}

fn sum<'a>(channels: impl Iterator<Item = &'a Channel>) -> Traffic {
    channels.fold(Traffic::default(), |acc, c| Traffic {
        in_total: acc.in_total + c.traffic.in_total,
        out_total: acc.out_total + c.traffic.out_total,
        in_rate: acc.in_rate + c.traffic.in_rate,
        out_rate: acc.out_rate + c.traffic.out_rate,
    })
}

fn network_counters() -> Vec<(String, u64, u64)> {
    let mut list: Vec<_> = procfs::net::dev_status()
        .unwrap_or_default()
        .into_values()
        .filter(|dev| dev.name != "lo")
        .map(|dev| (dev.name, dev.recv_bytes, dev.sent_bytes))
        .collect();
    list.sort();
    list
}

/// Traffic through a VPN or a container bridge is counted a second time on
/// the hardware interface that carries it, so only hardware is summed.
fn network_total(interfaces: &[Channel]) -> Traffic {
    let is_physical = |c: &&Channel| {
        Path::new("/sys/class/net")
            .join(&c.name)
            .join("device")
            .exists()
    };
    if interfaces.iter().any(|c| is_physical(&c)) {
        sum(interfaces.iter().filter(is_physical))
    } else {
        sum(interfaces.iter())
    }
}

fn is_physical_disk(name: &str) -> bool {
    // Partitions are not listed in /sys/block; loop, zram, dm and md
    // devices are, but only repeat (or never cause) physical I/O.
    !["loop", "ram", "zram", "dm-", "md", "sr", "fd"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        && Path::new("/sys/block").join(name).exists()
}

fn disk_counters() -> Vec<(String, u64, u64)> {
    // The kernel always counts 512-byte sectors here.
    procfs::diskstats()
        .unwrap_or_default()
        .into_iter()
        .filter(|d| is_physical_disk(&d.name))
        .map(|d| (d.name, d.sectors_read * 512, d.sectors_written * 512))
        .collect()
}

fn memory() -> MemoryStats {
    let Ok(info) = Meminfo::current() else {
        return MemoryStats::default();
    };
    let available = info.mem_available.unwrap_or(info.mem_free + info.cached);
    MemoryStats {
        total: info.mem_total,
        used: info.mem_total.saturating_sub(available),
        available,
        cached: (info.buffers + info.cached + info.s_reclaimable.unwrap_or(0))
            .saturating_sub(info.shmem.unwrap_or(0)),
        swap_total: info.swap_total,
        swap_used: info.swap_total.saturating_sub(info.swap_free),
    }
}

fn frequency_mhz(cores: &[(usize, CpuTimes)]) -> Option<u32> {
    let khz: Vec<u64> = cores
        .iter()
        .filter_map(|(id, _)| {
            super::read_value(format!(
                "/sys/devices/system/cpu/cpu{id}/cpufreq/scaling_cur_freq"
            ))
        })
        .collect();
    (!khz.is_empty()).then(|| (khz.iter().sum::<u64>() / khz.len() as u64 / 1000) as u32)
}

pub struct SystemSampler {
    cpu_all: CpuTimes,
    cpu_cores: HashMap<usize, CpuTimes>,
    network: RateMeter,
    disks: RateMeter,
    gpu: GpuProvider,
    last_sample: Instant,
}

impl Default for SystemSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemSampler {
    /// Also takes the baseline that the first `sample()` is compared with.
    pub fn new() -> Self {
        let mut sampler = Self {
            cpu_all: CpuTimes::default(),
            cpu_cores: HashMap::new(),
            network: RateMeter::default(),
            disks: RateMeter::default(),
            gpu: GpuProvider::detect(),
            last_sample: Instant::now(),
        };
        sampler.sample();
        sampler
    }

    /// Rates and usages are averages since the previous call.
    pub fn sample(&mut self) -> SystemStats {
        let now = Instant::now();
        let elapsed = now
            .duration_since(self.last_sample)
            .as_secs_f64()
            .max(0.001);
        self.last_sample = now;

        let (all, cores) = parse_cpu_times(&fs::read_to_string("/proc/stat").unwrap_or_default());
        let cpu = CpuStats {
            usage: all.usage_since(self.cpu_all),
            per_core: cores
                .iter()
                .map(|(id, times)| {
                    times.usage_since(self.cpu_cores.get(id).copied().unwrap_or_default())
                })
                .collect(),
            frequency_mhz: frequency_mhz(&cores),
        };
        self.cpu_all = all;
        self.cpu_cores = cores.into_iter().collect();

        let interfaces = self.network.update(network_counters(), elapsed);
        let disks = self.disks.update(disk_counters(), elapsed);
        let load = procfs::LoadAverage::current().ok();

        SystemStats {
            cpu,
            memory: memory(),
            network: network_total(&interfaces),
            interfaces,
            disk: sum(disks.iter()),
            disks,
            load_average: load.map_or([0.0; 3], |l| [l.one, l.five, l.fifteen]),
            uptime_secs: procfs::Uptime::current().map_or(0, |u| u.uptime as u64),
            gpus: self.gpu.sample(elapsed),
            temperatures: temperature::sample(Path::new("/sys/class/hwmon")),
            batteries: battery::sample(Path::new("/sys/class/power_supply")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_usage_excludes_idle_and_iowait() {
        let (all0, cores0) = parse_cpu_times("cpu  0 0 0 0 0 0 0 0 0 0\ncpu3 0 0 0 0 0 0 0 0\n");
        let (all1, cores1) =
            parse_cpu_times("cpu  20 0 5 60 15 0 0 0 20 0\ncpu3 50 0 0 50 0 0 0 0\nintr 1 2 3\n");
        assert_eq!(all1.usage_since(all0), 0.25);
        assert_eq!(cores1[0].0, 3, "core numbers survive offline cores");
        assert_eq!(cores1[0].1.usage_since(cores0[0].1), 0.5);
        assert_eq!(all1.usage_since(all1), 0.0);
    }

    #[test]
    fn rates_are_per_second_and_survive_counter_resets() {
        let mut meter = RateMeter::default();
        let step = |m: &mut RateMeter, i, o| m.update(vec![("eth0".into(), i, o)], 2.0)[0].traffic;
        assert_eq!(step(&mut meter, 1_000, 0).in_rate, 0.0, "no spike at start");
        assert_eq!(step(&mut meter, 5_000, 100).in_rate, 2_000.0);
        assert_eq!(step(&mut meter, 10, 100).in_rate, 0.0);
    }

    #[test]
    fn sampling_this_machine_gives_plausible_values() {
        let mut sampler = SystemSampler::new();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let stats = sampler.sample();
        assert!(!stats.cpu.per_core.is_empty());
        assert!((0.0..=1.0).contains(&stats.cpu.usage));
        assert!(stats.memory.used > 0 && stats.memory.used <= stats.memory.total);
        assert!(stats.uptime_secs > 0);
    }
}
