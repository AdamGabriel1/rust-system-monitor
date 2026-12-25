// rust-system-monitor - src/ui/process_actions.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Signals and priority changes with confirmation, privilege escalation
//! and feedback.

use std::ffi::OsString;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::backend::actions::{self, ActionError, Signal};
use crate::backend::process::Pid;
use crate::backend::{Command, ProcessInfo};
use crate::i18n::{tr, trf};
use crate::ui::context::Context;

#[derive(Debug, Clone)]
pub struct Target {
    pub pid: Pid,
    pub start_ticks: u64,
    pub name: Rc<str>,
}

impl From<&ProcessInfo> for Target {
    fn from(info: &ProcessInfo) -> Self {
        Self {
            pid: info.pid,
            start_ticks: info.start_ticks,
            name: Rc::from(&*info.name),
        }
    }
}

/// Ending a process can lose data, so those signals ask first.
pub fn signal(
    context: &Rc<Context>,
    parent: &impl IsA<gtk4::Widget>,
    target: Target,
    signal: Signal,
) {
    let (heading, body, button) = match signal {
        Signal::Terminate => (
            "End “{}”?",
            "Unsaved work in this process may be lost.",
            "_End Process",
        ),
        Signal::Kill => (
            "Force “{}” to quit?",
            "The process gets no chance to save its data. Use this only if it does not respond.",
            "_Force Quit",
        ),
        Signal::Stop | Signal::Continue => {
            send(context, target, signal);
            return;
        }
    };
    let dialog = adw::AlertDialog::new(Some(&trf(heading, &[&target.name])), Some(tr(body)));
    dialog.add_responses(&[("cancel", tr("_Cancel")), ("confirm", tr(button))]);
    dialog.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    dialog.connect_response(
        Some("confirm"),
        glib::clone!(
            #[strong]
            context,
            move |_, _| send(&context, target.clone(), signal)
        ),
    );
    dialog.present(Some(parent));
}

fn send(context: &Rc<Context>, target: Target, signal: Signal) {
    let done = match signal {
        Signal::Terminate => "Asked “{}” to end",
        Signal::Kill => "“{}” was forced to quit",
        Signal::Stop => "“{}” is paused",
        Signal::Continue => "“{}” continues",
    };
    let result = actions::send_signal(target.pid, target.start_ticks, signal);
    finish(context, target.clone(), result, done, move || {
        vec![
            "kill".into(),
            "-s".into(),
            signal.name().into(),
            target.pid.to_string().into(),
        ]
    });
}

pub fn set_nice(context: &Rc<Context>, target: Target, nice: i32) {
    let result = actions::set_nice(target.pid, target.start_ticks, nice);
    let pid = target.pid;
    finish(
        context,
        target,
        result,
        "Changed the priority of “{}”",
        move || {
            let mut command: Vec<OsString> = vec![
                "renice".into(),
                "-n".into(),
                nice.to_string().into(),
                "-p".into(),
            ];
            command.extend(
                actions::thread_ids(pid)
                    .iter()
                    .map(|tid| OsString::from(tid.to_string())),
            );
            command
        },
    );
}

fn finish(
    context: &Rc<Context>,
    target: Target,
    result: Result<(), ActionError>,
    done: &'static str,
    privileged: impl FnOnce() -> Vec<OsString>,
) {
    match result {
        Ok(()) => {
            context.toast(&trf(done, &[&target.name]));
            context.collector.send(Command::Refresh);
        }
        Err(ActionError::Gone) => {
            context.toast(&trf("“{}” is no longer running", &[&target.name]));
        }
        Err(ActionError::Other(error)) => context.toast(&error.to_string()),
        Err(ActionError::PermissionDenied) => {
            let command = privileged();
            let context = Rc::clone(context);
            glib::spawn_future_local(async move {
                run_privileged(&context, &target, &command, done).await;
            });
        }
    }
}

/// Only the single command runs as root (through polkit), never this app.
async fn run_privileged(
    context: &Rc<Context>,
    target: &Target,
    command: &[OsString],
    done: &'static str,
) {
    let mut argv = vec![OsString::from("pkexec")];
    argv.extend_from_slice(command);
    let argv: Vec<_> = argv.iter().map(|a| a.as_os_str()).collect();
    let process = match gio::Subprocess::newv(&argv, gio::SubprocessFlags::STDERR_SILENCE) {
        Ok(process) => process,
        Err(_) => {
            context.toast(tr(
                "Administrator rights are needed, but pkexec is not installed",
            ));
            return;
        }
    };
    if process.wait_future().await.is_err() {
        return;
    }
    let status = if process.has_exited() {
        process.exit_status()
    } else {
        -1
    };
    match status {
        0 => {
            context.toast(&trf(done, &[&target.name]));
            context.collector.send(Command::Refresh);
        }
        // The user closed the password dialog; they know.
        126 => {}
        127 => context.toast(tr("Not authorized")),
        _ => context.toast(&trf("The action on “{}” failed", &[&target.name])),
    }
}
