// rust-system-monitor - src/backend/process.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Process sampling.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use procfs::process::{Process, Stat};

pub type Pid = i32;

/// `PF_KTHREAD` in the kernel's `include/linux/sched.h`.
const PF_KTHREAD: u32 = 0x0020_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProcessStatus {
    Running,
    Sleeping,
    /// Blocked in the kernel, usually on I/O.
    Waiting,
    Stopped,
    Zombie,
    Idle,
    Unknown,
}

impl ProcessStatus {
    fn from_code(code: char) -> Self {
        match code {
            'R' => Self::Running,
            'S' => Self::Sleeping,
            'D' => Self::Waiting,
            'T' | 't' => Self::Stopped,
            'Z' | 'X' | 'x' => Self::Zombie,
            'I' => Self::Idle,
            _ => Self::Unknown,
        }
    }

    /// English label; the UI translates it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Sleeping => "Sleeping",
            Self::Waiting => "Waiting",
            Self::Stopped => "Stopped",
            Self::Zombie => "Zombie",
            Self::Idle => "Idle",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessInfo {
    pub pid: Pid,
    pub ppid: Pid,
    pub name: Arc<str>,
    /// Empty for kernel threads.
    pub cmdline: Arc<str>,
    pub user: Arc<str>,
    pub uid: u32,
    pub status: ProcessStatus,
    /// 100.0 means one fully used core.
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    pub virtual_bytes: u64,
    pub cpu_time_secs: u64,
    pub nice: i32,
    pub threads: u32,
    /// Start time in clock ticks since boot. Together with `pid` this
    /// identifies a process even if the PID is reused.
    pub start_ticks: u64,
    /// Bytes per second; `None` when the kernel denies access, as it does
    /// for processes of other users.
    pub disk_read: Option<f64>,
    pub disk_write: Option<f64>,
    pub is_kernel_thread: bool,
}

/// What is kept per process between two samples.
struct Tracked {
    start_ticks: u64,
    cpu_ticks: u64,
    /// Bytes read / written so far.
    io: Option<(u64, u64)>,
    io_denied: bool,
    comm: String,
    name: Arc<str>,
    cmdline: Arc<str>,
}

pub struct ProcessSampler {
    tracked: HashMap<Pid, Tracked>,
    users: HashMap<u32, Arc<str>>,
    last_sample: Instant,
    ticks_per_second: u64,
    page_size: u64,
}

impl Default for ProcessSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessSampler {
    pub fn new() -> Self {
        Self {
            tracked: HashMap::new(),
            users: HashMap::new(),
            last_sample: Instant::now(),
            ticks_per_second: procfs::ticks_per_second().max(1),
            page_size: procfs::page_size(),
        }
    }

    /// All processes, ordered by PID. Rates are averages since the
    /// previous call and zero for processes seen for the first time.
    pub fn sample(&mut self) -> Vec<ProcessInfo> {
        let now = Instant::now();
        let elapsed = now
            .duration_since(self.last_sample)
            .as_secs_f64()
            .max(0.001);
        self.last_sample = now;

        let mut previous = std::mem::take(&mut self.tracked);
        let mut list = Vec::with_capacity(previous.len() + 16);
        for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<Pid>().ok())
            else {
                continue;
            };
            // A process may exit at any point between these reads.
            let Ok(process) = Process::new(pid) else {
                continue;
            };
            let (Ok(stat), Ok(uid)) = (process.stat(), process.uid()) else {
                continue;
            };
            let info = self.inspect(&process, stat, uid, previous.remove(&pid), elapsed);
            list.push(info);
        }
        list.sort_unstable_by_key(|p| p.pid);
        list
    }

    fn inspect(
        &mut self,
        process: &Process,
        stat: Stat,
        uid: u32,
        previous: Option<Tracked>,
        elapsed: f64,
    ) -> ProcessInfo {
        let previous = previous.filter(|p| p.start_ticks == stat.starttime);
        let is_kernel_thread = stat.flags & PF_KTHREAD != 0;
        let cpu_ticks = stat.utime + stat.stime;

        let (mut cpu_percent, mut disk_read, mut disk_write) = (0.0, None, None);
        let io_denied = is_kernel_thread || previous.as_ref().is_some_and(|p| p.io_denied);
        let io = if io_denied {
            None
        } else {
            process.io().ok().map(|io| (io.read_bytes, io.write_bytes))
        };
        if let Some(prev) = &previous {
            let seconds =
                cpu_ticks.saturating_sub(prev.cpu_ticks) as f64 / self.ticks_per_second as f64;
            cpu_percent = (seconds / elapsed * 100.0) as f32;
            if let (Some(old), Some(new)) = (prev.io, io) {
                disk_read = Some(new.0.saturating_sub(old.0) as f64 / elapsed);
                disk_write = Some(new.1.saturating_sub(old.1) as f64 / elapsed);
            }
        } else if io.is_some() {
            (disk_read, disk_write) = (Some(0.0), Some(0.0));
        }

        // The command line only changes on exec(), which also changes
        // `comm`, so there is no need to read it on every sample.
        let (name, cmdline) = match &previous {
            Some(p) if p.comm == stat.comm => (p.name.clone(), p.cmdline.clone()),
            _ => {
                let args = if is_kernel_thread {
                    Vec::new()
                } else {
                    process.cmdline().unwrap_or_default()
                };
                (
                    full_name(&stat.comm, &args).into(),
                    args.join(" ").trim().into(),
                )
            }
        };

        self.tracked.insert(
            stat.pid,
            Tracked {
                start_ticks: stat.starttime,
                cpu_ticks,
                io,
                io_denied: io.is_none(),
                comm: stat.comm,
                name: Arc::clone(&name),
                cmdline: Arc::clone(&cmdline),
            },
        );
        let user = self
            .users
            .entry(uid)
            .or_insert_with(|| user_name(uid).into())
            .clone();

        ProcessInfo {
            pid: stat.pid,
            ppid: stat.ppid,
            name,
            cmdline,
            user,
            uid,
            status: ProcessStatus::from_code(stat.state),
            cpu_percent,
            memory_bytes: stat.rss * self.page_size,
            virtual_bytes: stat.vsize,
            cpu_time_secs: cpu_ticks / self.ticks_per_second,
            nice: stat.nice as i32,
            threads: stat.num_threads.max(0) as u32,
            start_ticks: stat.starttime,
            disk_read,
            disk_write,
            is_kernel_thread,
        }
    }
}

/// The kernel cuts `comm` at 15 bytes. Recover the full name from the
/// command line when it is clearly the same program.
fn full_name(comm: &str, args: &[String]) -> String {
    if comm.len() >= 15 {
        // For scripts the program is the second argument.
        for arg in args.iter().take(2) {
            let base = arg.rsplit('/').next().unwrap_or(arg);
            let base = base.split(' ').next().unwrap_or(base);
            if base.starts_with(comm) {
                return base.to_owned();
            }
        }
    }
    comm.to_owned()
}

fn user_name(uid: u32) -> String {
    match nix::unistd::User::from_uid(uid.into()) {
        Ok(Some(user)) => user.name,
        _ => uid.to_string(),
    }
}

/// Facts that are too expensive to collect for every process.
#[derive(Debug, Clone, Default)]
pub struct ProcessDetails {
    pub executable: Option<PathBuf>,
    pub working_dir: Option<PathBuf>,
    /// systemd unit or scope the process belongs to.
    pub unit: Option<String>,
    pub open_files: Option<usize>,
    /// Resident memory with shared pages divided among their users.
    pub proportional_bytes: Option<u64>,
    pub swap_bytes: Option<u64>,
}

impl ProcessDetails {
    pub fn read(pid: Pid) -> Option<Self> {
        let process = Process::new(pid).ok()?;
        let rollup = process.smaps_rollup().ok();
        let field = |name: &str| {
            let map = rollup.as_ref()?.memory_map_rollup.0.first()?;
            map.extension.map.get(name).copied()
        };
        Some(Self {
            executable: process.exe().ok(),
            working_dir: process.cwd().ok(),
            unit: std::fs::read_to_string(format!("/proc/{pid}/cgroup"))
                .ok()
                .and_then(|text| systemd_unit(&text)),
            open_files: process.fd_count().ok(),
            proportional_bytes: field("Pss"),
            swap_bytes: field("SwapPss"),
        })
    }
}

fn systemd_unit(cgroup: &str) -> Option<String> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    path.rsplit('/')
        .find(|part| part.ends_with(".service") || part.ends_with(".scope"))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn truncated_names_are_completed() {
        let long = "xdg-desktop-por";
        assert_eq!(
            full_name(long, &args(&["/usr/lib/xdg-desktop-portal-gtk", "-r"])),
            "xdg-desktop-portal-gtk"
        );
        assert_eq!(
            full_name(
                "networkd-dispat",
                &args(&["python3", "/usr/bin/networkd-dispatcher"])
            ),
            "networkd-dispatcher"
        );
    }

    #[test]
    fn names_set_by_the_process_are_kept() {
        assert_eq!(
            full_name("Web Content", &args(&["/usr/lib/firefox"])),
            "Web Content"
        );
        assert_eq!(
            full_name("exactly15bytes_", &args(&["/bin/other"])),
            "exactly15bytes_"
        );
    }

    #[test]
    fn unit_is_the_innermost_service_or_scope() {
        let text = "0::/user.slice/user@1000.service/app.slice/app-foo.scope\n";
        assert_eq!(systemd_unit(text).as_deref(), Some("app-foo.scope"));
        assert_eq!(systemd_unit("0::/\n"), None);
    }

    #[test]
    fn own_process_is_sampled_with_cpu_usage() {
        let me = std::process::id() as Pid;
        let mut sampler = ProcessSampler::new();
        sampler.sample();
        let start = Instant::now();
        while start.elapsed().as_millis() < 300 {
            std::hint::black_box(0);
        }
        let list = sampler.sample();
        let own = list.iter().find(|p| p.pid == me).expect("own process");
        assert!(
            own.cpu_percent > 5.0,
            "busy loop measured {}%",
            own.cpu_percent
        );
        assert!(own.memory_bytes > 0 && !own.is_kernel_thread);
        assert!(own.disk_read.is_some(), "own I/O counters are readable");
        assert!(list.windows(2).all(|w| w[0].pid < w[1].pid));
    }

    #[test]
    fn details_of_own_process() {
        let details = ProcessDetails::read(std::process::id() as Pid).unwrap();
        assert_eq!(details.executable, std::env::current_exe().ok());
        assert!(details.open_files.unwrap() > 0);
        assert!(details.proportional_bytes.unwrap() > 0);
    }
}
