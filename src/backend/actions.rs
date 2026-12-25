// rust-system-monitor - src/backend/actions.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Signals and priorities.
//!
//! Every action takes the start time of the process next to its PID. If
//! the PID has been reused since the process was listed, the action fails
//! with [`ActionError::Gone`] instead of hitting an innocent process.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use procfs::process::Process;

use crate::backend::process::Pid;
use crate::config::{NICE_MAX, NICE_MIN};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Terminate,
    Kill,
    Stop,
    Continue,
}

impl Signal {
    fn number(self) -> libc::c_int {
        match self {
            Self::Terminate => libc::SIGTERM,
            Self::Kill => libc::SIGKILL,
            Self::Stop => libc::SIGSTOP,
            Self::Continue => libc::SIGCONT,
        }
    }

    /// Name as understood by `kill -s`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Terminate => "TERM",
            Self::Kill => "KILL",
            Self::Stop => "STOP",
            Self::Continue => "CONT",
        }
    }
}

#[derive(Debug)]
pub enum ActionError {
    /// The process has exited.
    Gone,
    /// Needs administrator rights.
    PermissionDenied,
    Other(io::Error),
}

impl From<io::Error> for ActionError {
    fn from(error: io::Error) -> Self {
        match error.raw_os_error() {
            Some(libc::ESRCH) => Self::Gone,
            Some(libc::EPERM | libc::EACCES) => Self::PermissionDenied,
            _ => Self::Other(error),
        }
    }
}

/// Whether `pid` still is the process that started at `start_ticks`.
pub fn is_same_process(pid: Pid, start_ticks: u64) -> bool {
    Process::new(pid)
        .and_then(|p| p.stat())
        .is_ok_and(|stat| stat.starttime == start_ticks)
}

/// PID 0 and negative PIDs address whole process groups, and signalling
/// init takes the system down.
fn check_target(pid: Pid) -> Result<(), ActionError> {
    if pid > 1 {
        Ok(())
    } else {
        Err(ActionError::Other(io::ErrorKind::InvalidInput.into()))
    }
}

pub fn send_signal(pid: Pid, start_ticks: u64, signal: Signal) -> Result<(), ActionError> {
    check_target(pid)?;
    // A pidfd keeps pointing at the same process even if it exits and the
    // PID is reused between the check and the signal.
    // SAFETY: plain system call without pointers.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error().into());
    }
    // SAFETY: the kernel just returned this descriptor; nobody else owns it.
    let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    if !is_same_process(pid, start_ticks) {
        return Err(ActionError::Gone);
    }
    // SAFETY: a null siginfo is allowed and means "as sent by kill(2)".
    let result = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd.as_raw_fd(),
            signal.number(),
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    if result < 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

/// Thread ids of a process. On Linux priorities belong to threads, so
/// changing a process means changing all of them.
pub fn thread_ids(pid: Pid) -> Vec<Pid> {
    Process::new(pid)
        .and_then(|p| p.tasks())
        .map(|tasks| tasks.flatten().map(|task| task.tid).collect())
        .unwrap_or_default()
}

pub fn set_nice(pid: Pid, start_ticks: u64, nice: i32) -> Result<(), ActionError> {
    check_target(pid)?;
    if !is_same_process(pid, start_ticks) {
        return Err(ActionError::Gone);
    }
    let nice = nice.clamp(NICE_MIN, NICE_MAX);
    for tid in thread_ids(pid) {
        // SAFETY: plain system call without pointers.
        if unsafe { libc::setpriority(libc::PRIO_PROCESS, tid as libc::id_t, nice) } == 0 {
            continue;
        }
        match ActionError::from(io::Error::last_os_error()) {
            // Single threads may finish while we iterate.
            ActionError::Gone => {}
            error => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Child, Command};

    fn sleeper() -> (Child, Pid, u64) {
        let child = Command::new("sleep").arg("60").spawn().unwrap();
        let pid = child.id() as Pid;
        let start = Process::new(pid).unwrap().stat().unwrap().starttime;
        (child, pid, start)
    }

    #[test]
    fn terminate_reaches_the_process() {
        let (mut child, pid, start) = sleeper();
        send_signal(pid, start, Signal::Terminate).unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGTERM));
        assert!(matches!(
            send_signal(pid, start, Signal::Terminate),
            Err(ActionError::Gone)
        ));
    }

    #[test]
    fn a_reused_pid_is_left_alone() {
        let (mut child, pid, start) = sleeper();
        let result = send_signal(pid, start + 1, Signal::Kill);
        let nice = set_nice(pid, start + 1, 5);
        let alive = child.try_wait().unwrap().is_none();
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(matches!(result, Err(ActionError::Gone)));
        assert!(matches!(nice, Err(ActionError::Gone)));
        assert!(alive);
    }

    #[test]
    fn process_groups_and_init_are_refused() {
        for pid in [-1, 0, 1] {
            assert!(matches!(
                send_signal(pid, 0, Signal::Kill),
                Err(ActionError::Other(_))
            ));
        }
    }

    #[test]
    fn nice_can_be_raised() {
        let (mut child, pid, start) = sleeper();
        let result = set_nice(pid, start, 19);
        let nice = Process::new(pid).unwrap().stat().unwrap().nice;
        child.kill().unwrap();
        child.wait().unwrap();
        result.unwrap();
        assert_eq!(nice, 19);
    }
}
