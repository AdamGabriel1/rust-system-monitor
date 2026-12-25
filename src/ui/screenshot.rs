// rust-system-monitor - src/ui/screenshot.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Self-portraits for the README and the software centre.
//!
//! With `RSM_SCREENSHOT_DIR` set, the app saves pictures of its pages and
//! dialogs to that directory and quits. See `scripts/grab-screenshot.sh`.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use futures_channel::oneshot;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::ui::processes_view::ProcessesView;

pub fn run_if_requested(
    window: &adw::ApplicationWindow,
    stack: &adw::ViewStack,
    processes: &Rc<ProcessesView>,
) {
    let Some(dir) = std::env::var_os("RSM_SCREENSHOT_DIR").map(PathBuf::from) else {
        return;
    };
    let seconds = std::env::var("RSM_SCREENSHOT_DELAY")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);
    let (window, stack, processes) = (window.clone(), stack.clone(), Rc::clone(processes));
    glib::spawn_future_local(async move {
        // The first page also waits for the graphs to fill.
        let mut delay = seconds;
        for page in ["resources", "processes", "storage", "system"] {
            stack.set_visible_child_name(page);
            capture(&window, &dir, page, delay).await;
            delay = 3;
        }
        stack.set_visible_child_name("processes");
        processes.show_details_of(std::process::id() as i32);
        capture(&window, &dir, "details", 8).await;
        close_dialog(&window).await;
        let _ = WidgetExt::activate_action(&window, "win.preferences", None);
        capture(&window, &dir, "preferences", 6).await;
        // With a dialog open, close() would only close the dialog.
        close_dialog(&window).await;
        window.close();
    });
}

async fn close_dialog(window: &adw::ApplicationWindow) {
    if let Some(dialog) = window.visible_dialog() {
        dialog.force_close();
    }
    glib::timeout_future(Duration::from_secs(1)).await;
}

async fn capture(window: &adw::ApplicationWindow, dir: &Path, name: &str, delay: u64) {
    glib::timeout_future(Duration::from_secs(delay)).await;
    let path = dir.join(format!("{name}.png"));
    match save_after_paint(window, &path).await {
        Ok(()) => println!("{}", path.display()),
        Err(error) => eprintln!("rust-system-monitor: {name}: {error}"),
    }
}

/// While a layout is pending GTK has nothing to capture. Right after a
/// frame was painted is the one moment when that cannot be the case.
async fn save_after_paint(window: &adw::ApplicationWindow, path: &Path) -> Result<(), String> {
    let clock = window.frame_clock().ok_or("the window is not visible")?;
    let (sender, receiver) = oneshot::channel();
    let sender = Cell::new(Some(sender));
    let handler = clock.connect_after_paint(glib::clone!(
        #[weak]
        window,
        #[to_owned]
        path,
        move |_| {
            if let Some(sender) = sender.take() {
                let _ = sender.send(save(&window, &path).map_err(|e| e.to_string()));
            }
        }
    ));
    window.queue_draw();
    let result = receiver.await;
    clock.disconnect(handler);
    result.unwrap_or_else(|_| Err("the window was closed".into()))
}

fn save(window: &adw::ApplicationWindow, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let (width, height) = (window.width() as f64, window.height() as f64);
    let snapshot = gtk4::Snapshot::new();
    gtk4::WidgetPaintable::new(Some(window)).snapshot(&snapshot, width, height);
    let node = snapshot.to_node().ok_or("nothing was drawn")?;
    let renderer = window.renderer().ok_or("the window has no renderer")?;
    renderer.render_texture(&node, None).save_to_png(path)?;
    Ok(())
}
