// rust-system-monitor - src/backend/process.rs
// Process data model and tree builder.
// SPDX-License-Identifier: GPL-2.0-or-later

use std::collections::HashMap;
use std::time::Instant;

use rayon::prelude::*;
use sysinfo::{Pid, ProcessRefreshKind, System};

/// Lightweight, `Copy`-able process status tag. We deliberately avoid
/// keeping `sysinfo::ProcessStatus` directly so that the diff algorithm
/// can compare snapshots cheaply and so that the GTK layer never depends
/// on the sysinfo version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ProcessStatus {
    Running,
    Sleeping,
    Idle,
    Zombie,
    Stopped,
    Uninterruptible,
    Unknown,
}

impl ProcessStatus {
    pub fn as_label(self) -> &'static str {
        match self {
            ProcessStatus::Running => "Running",
            ProcessStatus::Sleeping => "Sleeping",
            ProcessStatus::Idle => "Idle",
            ProcessStatus::Zombie => "Zombie",
            ProcessStatus::Stopped => "Stopped",
            ProcessStatus::Uninterruptible => "Uninterruptible",
            ProcessStatus::Unknown => "Unknown",
        }
    }
}

/// A single process row, fully owned. We rebuild one of these per PID
/// per sample. Fields are kept plain (no `Arc`, no `Mutex`) so the whole
/// snapshot can be cheaply cloned for the UI channel.
#[derive(Debug, Clone)]
pub struct ProcessInfo {
    pub pid: Pid,
    pub ppid: Pid,
    pub name: String,
    pub cmdline: String,
    pub user: String,
    pub uid: u32,
    pub status: ProcessStatus,
    /// CPU usage 0..=1 * cores (matches `sysinfo` semantics: a fully
    /// busy single core on an 8-core machine reports 0.125 per tick).
    pub cpu_usage: f32,
    /// Resident set size in bytes.
    pub memory_bytes: u64,
    /// Virtual memory size in bytes.
    pub virtual_bytes: u64,
    /// Cumulative CPU time (user + system) in seconds.
    pub cpu_time_secs: u64,
    pub nice: i32,
    pub threads: u64,
    pub start_time: Instant,
    pub icon_name: Option<String>,
}

impl ProcessInfo {
    /// Compute the set of fields that the UI cares about, so the UI can
    /// decide whether to re-bind a row or skip it (the most common case
    /// when only CPU usage changed by less than a rounding unit).
    pub fn key_fields(&self) -> ProcessKeyFields {
        ProcessKeyFields {
            cpu_usage_milli: (self.cpu_usage * 1000.0) as u32,
            memory_bytes: self.memory_bytes,
            status: self.status,
            nice: self.nice,
            threads: self.threads,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProcessKeyFields {
    pub cpu_usage_milli: u32,
    pub memory_bytes: u64,
    pub status: ProcessStatus,
    pub nice: i32,
    pub threads: u64,
}

/// Incremental update for a single PID. The UI receives a `Vec<ProcessDiff>`
/// per snapshot and only touches the rows that actually changed.
#[derive(Debug, Clone)]
pub enum ProcessDiff {
    /// New PID since last snapshot.
    Added(ProcessInfo),
    /// Existing PID whose `key_fields()` differ.
    Updated { pid: Pid, info: ProcessInfo },
    /// Row that only changed transient fields (cmdline, user, icon). The
    /// UI may skip repainting CPU/memory cells if it wishes.
    Refreshed { pid: Pid, info: ProcessInfo },
    /// PID that has terminated.
    Removed(Pid),
}

/// Builder that turns a freshly-sampled `sysinfo::System` into a sorted
/// `Vec<ProcessInfo>` plus an incremental `Vec<ProcessDiff>`.
pub struct ProcessTreeBuilder {
    /// Previous snapshot keyed by PID, retained between calls so we can
    /// emit `Added`/`Updated`/`Removed` events.
    prev: HashMap<Pid, ProcessInfo>,
    /// Cache of UID -> username to avoid hitting `/etc/passwd` repeatedly.
    user_cache: HashMap<u32, String>,
    /// Cached icon guesses per process name.
    icon_cache: HashMap<String, Option<String>>,
}

impl ProcessTreeBuilder {
    pub fn new() -> Self {
        Self {
            prev: HashMap::new(),
            user_cache: HashMap::new(),
            icon_cache: HashMap::new(),
        }
    }

    /// Read all processes from `sysinfo`, enrich them with `procfs` for
    /// the fields `sysinfo` does not expose (threads, accurate RSS) and
    /// produce an incremental diff against the previous call.
    pub fn sample(
        &mut self,
        sys: &mut System,
        icon_budget: usize,
    ) -> (Vec<ProcessInfo>, Vec<ProcessDiff>) {
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::everything().with_cpu(),
        );

        let total = sys.processes().len();
        let mut next: Vec<ProcessInfo> = Vec::with_capacity(total);
        let mut procfs_status: HashMap<Pid, procfs::process::Stat> = HashMap::new();

        // Parse /proc/<pid>/stat in parallel for thread count + accurate
        // RSS. The cost is dominated by syscalls, so rayon wins clearly
        // once the PID count exceeds ~256.
        let pids: Vec<Pid> = sys.processes().keys().copied().collect();
        let stats: Vec<(Pid, Option<procfs::process::Stat>)> = if pids.len() > 256 {
            pids.par_iter()
                .map(|&pid| {
                    let pid_i32 = pid.as_u32() as i32;
                    (
                        pid,
                        procfs::process::Process::new(pid_i32)
                            .and_then(|p| p.stat())
                            .ok(),
                    )
                })
                .collect()
        } else {
            pids.iter()
                .map(|&pid| {
                    let pid_i32 = pid.as_u32() as i32;
                    (
                        pid,
                        procfs::process::Process::new(pid_i32)
                            .and_then(|p| p.stat())
                            .ok(),
                    )
                })
                .collect()
        };
        for (pid, stat) in stats {
            if let Some(s) = stat {
                procfs_status.insert(pid, s);
            }
        }

        let resolve_icons = total <= icon_budget;

        for (&pid, proc) in sys.processes() {
            let stat = procfs_status.get(&pid);
            let threads = stat.map(|s| s.num_threads as u64).unwrap_or(1);
            let virtual_bytes = stat.map(|s| s.vsize).unwrap_or(proc.virtual_memory());
            let cpu_time_secs = stat
                .map(|s| {
                    let ticks = procfs::ticks_per_second().max(1);
                    (s.utime + s.stime) / ticks
                })
                .unwrap_or(0);
            // sysinfo 0.32 dropped `Process::nice()`. We read it from
            // /proc/<pid>/stat via procfs. The field is `nice` (i64) and
            // we narrow it to i32, which is more than enough for the
            // Linux nice range (-20..=19).
            let nice = stat.map(|s| s.nice as i32).unwrap_or(0);

            // sysinfo's `Uid` implements `Deref<Target = u32>`; we
            // double-deref to obtain a `u32`. This avoids relying on a
            // `.as_u32()` accessor that has been added and removed
            // across sysinfo releases.
            let uid = proc.user_id().map(|u| **u).unwrap_or(0);
            let user = self
                .user_cache
                .entry(uid)
                .or_insert_with(|| resolve_username(uid))
                .clone();

            let icon_name = if resolve_icons {
                self.icon_cache
                    .entry(proc.name().to_string_lossy().into_owned())
                    .or_insert_with(|| guess_icon_for_name(&proc.name().to_string_lossy()))
                    .clone()
            } else {
                None
            };

            let cmdline_string = proc
                .cmd()
                .iter()
                .map(|s| s.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(" ");

            let info = ProcessInfo {
                pid,
                ppid: proc.parent().unwrap_or(Pid::from_u32(0)),
                name: proc.name().to_string_lossy().into_owned(),
                cmdline: cmdline_string,
                user,
                uid,
                status: classify(proc.status()),
                cpu_usage: proc.cpu_usage(),
                memory_bytes: proc.memory(),
                virtual_bytes,
                cpu_time_secs,
                nice,
                threads,
                start_time: Instant::now(),
                icon_name,
            };
            next.push(info);
        }

        // Stable sort by descending memory then PID so the most relevant
        // rows appear first in the (virtualised) list.
        next.sort_by(|a, b| {
            b.memory_bytes
                .cmp(&a.memory_bytes)
                .then_with(|| a.pid.cmp(&b.pid))
        });

        let mut diffs: Vec<ProcessDiff> = Vec::with_capacity(next.len() / 8 + 8);
        for info in &next {
            match self.prev.get(&info.pid) {
                None => diffs.push(ProcessDiff::Added(info.clone())),
                Some(prev) => {
                    if info.key_fields() != prev.key_fields() {
                        diffs.push(ProcessDiff::Updated {
                            pid: info.pid,
                            info: info.clone(),
                        });
                    } else {
                        // Only transient fields changed.
                        if info.cmdline != prev.cmdline
                            || info.user != prev.user
                            || info.icon_name != prev.icon_name
                        {
                            diffs.push(ProcessDiff::Refreshed {
                                pid: info.pid,
                                info: info.clone(),
                            });
                        }
                    }
                }
            }
        }
        // Detect removed PIDs.
        let next_set: std::collections::HashSet<Pid> = next.iter().map(|p| p.pid).collect();
        for pid in self.prev.keys() {
            if !next_set.contains(pid) {
                diffs.push(ProcessDiff::Removed(*pid));
            }
        }

        self.prev.clear();
        self.prev.extend(next.iter().map(|p| (p.pid, p.clone())));

        (next, diffs)
    }
}

impl Default for ProcessTreeBuilder {
    fn default() -> Self {
        Self::new()
    }
}

fn classify(status: sysinfo::ProcessStatus) -> ProcessStatus {
    use sysinfo::ProcessStatus as S;
    match status {
        S::Run => ProcessStatus::Running,
        S::Sleep => ProcessStatus::Sleeping,
        S::Idle => ProcessStatus::Idle,
        S::Zombie => ProcessStatus::Zombie,
        S::Stop => ProcessStatus::Stopped,
        S::UninterruptibleDiskSleep => ProcessStatus::Uninterruptible,
        _ => ProcessStatus::Unknown,
    }
}

fn resolve_username(uid: u32) -> String {
    // Try `nix` first (pure-syscall getpwuid) then fall back to scanning
    // /etc/passwd manually. We intentionally avoid spawning `id -u`.
    use nix::unistd::Uid;
    match nix::unistd::User::from_uid(Uid::from_raw(uid)) {
        Ok(Some(user)) => user.name,
        _ => {
            // Cheap last-resort fallback.
            if let Ok(s) = std::fs::read_to_string("/etc/passwd") {
                for line in s.lines() {
                    let mut it = line.split(':');
                    if let (Some(name), Some(id)) = (it.next(), it.nth(1)) {
                        if id.parse::<u32>().map(|v| v == uid).unwrap_or(false) {
                            return name.to_string();
                        }
                    }
                }
            }
            uid.to_string()
        }
    }
}

/// Best-effort desktop icon name for a process. We keep this tiny to
/// avoid pulling in `gdk-pixbuf` or an XDG icon cache at the backend
/// layer; the frontend resolves the icon to a `gtk::IconPaintable` on
/// demand. The desktop spec maps many binary names to icons already
/// (e.g. `firefox` -> `firefox`), so the common case is the identity
/// mapping.
fn guess_icon_for_name(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if lower.is_empty() || lower.contains('/') {
        return None;
    }
    // Filter out obvious junk so we don't ship bizarre icon lookups.
    if !lower
        .chars()
        .next()
        .map(|c| c.is_ascii_alphabetic())
        .unwrap_or(false)
    {
        return None;
    }
    Some(lower)
}

// Disk info lives in its own module (`crate::backend::disk`); the UI
// imports it directly from there.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_guess_is_lowercased() {
        assert_eq!(guess_icon_for_name("Firefox"), Some("firefox".into()));
        assert_eq!(guess_icon_for_name("/usr/bin/x"), None);
        assert_eq!(guess_icon_for_name(""), None);
    }

    #[test]
    fn classify_status_runs() {
        assert_eq!(
            classify(sysinfo::ProcessStatus::Run),
            ProcessStatus::Running
        );
        assert_eq!(
            classify(sysinfo::ProcessStatus::Zombie),
            ProcessStatus::Zombie
        );
    }
}
