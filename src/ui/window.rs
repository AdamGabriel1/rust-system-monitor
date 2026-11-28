// rust-system-monitor - src/ui/window.rs
// Top-level window: AdwToolbarView + tab bar + snapshot pump.
// SPDX-License-Identifier: GPL-2.0-or-later

use std::rc::Rc;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Application, ApplicationWindow};
use libadwaita as adw;

use crate::backend::{BackendCommand, BackendHandle, Collector, Snapshot};
use crate::config::{DEFAULT_UI_REFRESH, REFRESH_PRESETS_SECS};
use crate::ui::{
    file_systems_view::FilesystemsView, processes_view::ProcessesView,
    resources_view::ResourcesView,
};

/// The main window owns the three tab views, the collector handle, and
/// a GLib timeout source that polls the snapshot channel.
pub struct MainWindow {
    win: ApplicationWindow,
    collector: Collector,
    // Views are stored as `Rc<...>` because all three `*View::new`
    // constructors return `Rc<Self>` to allow the closures they hand to
    // GLib signals to capture a strong reference.
    processes: Rc<ProcessesView>,
    resources: Rc<ResourcesView>,
    filesystems: Rc<FilesystemsView>,
}

impl MainWindow {
    pub fn new(app: &Application) -> Rc<Self> {
        // Adwaita-style window: we wrap a `gtk::ApplicationWindow` and
        // pack an `adw::ToolbarView` inside it. We use `ApplicationWindow`
        // directly rather than `adw::ApplicationWindow` so that we have
        // access to low-level styling hooks (e.g. setting the cursor
        // theme) if we ever need them.
        let win = ApplicationWindow::builder()
            .application(app)
            .title("Rust System Monitor")
            .default_width(960)
            .default_height(640)
            .build();

        let header = adw::HeaderBar::builder()
            .show_end_title_buttons(true)
            .build();

        // Refresh-rate dropdown in the header. `gtk4::StringList::new`
        // expects `&[&str]`, so we build an owned `Vec<String>` first
        // and then collect references into a second slice.
        let refresh_strings: Vec<String> = REFRESH_PRESETS_SECS
            .iter()
            .map(|s| format!("{s}s"))
            .collect();
        let refresh_str_refs: Vec<&str> = refresh_strings.iter().map(|s| s.as_str()).collect();
        let refresh_model = gtk4::StringList::new(&refresh_str_refs);
        // Keep the owned strings alive for the lifetime of the model.
        std::mem::forget(refresh_strings);
        let refresh_dropdown = gtk4::DropDown::builder().model(&refresh_model).build();
        refresh_dropdown.set_selected(0);
        let refresh_label = gtk4::Label::builder().label("Refresh").build();
        let refresh_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        refresh_box.append(&refresh_label);
        refresh_box.append(&refresh_dropdown);

        let refresh_popover = gtk4::Popover::builder().child(&refresh_box).build();
        let refresh_button = gtk4::MenuButton::builder()
            .icon_name("view-refresh-symbolic")
            .popover(&refresh_popover)
            .tooltip_text("Refresh interval")
            .build();

        // "End process" button lives in the header for quick access.
        let kill_button = gtk4::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("End selected process")
            .build();

        header.pack_start(&refresh_button);
        header.pack_end(&kill_button);

        // `AdwToolbarView` separates the top-bar (header) from the main
        // content area. We build it empty, then add the header to the
        // top bar and the main content below.
        let toolbar = adw::ToolbarView::new();

        // Tab bar with three tabs.
        let content_stack = gtk4::Stack::builder()
            .transition_type(gtk4::StackTransitionType::Crossfade)
            .build();
        content_stack.set_vexpand(true);
        content_stack.set_hexpand(true);

        // The collector is started before the views so the views can be
        // wired up with the handle in their constructors.
        let collector = Collector::spawn();
        let handle: &BackendHandle = collector.handle();

        let processes = ProcessesView::new(handle);
        let resources = ResourcesView::new(handle);
        let filesystems = FilesystemsView::new();

        // `gtk4::Stack::add_titled(child, name, title)` in gtk4-rs 0.9
        // takes `name` as `Option<&str>` (matching the C signature) and
        // `title` as `&str`.
        content_stack.add_titled(processes.widget(), Some("processes"), "Processes");
        content_stack.add_titled(resources.widget(), Some("resources"), "Resources");
        content_stack.add_titled(filesystems.widget(), Some("filesystems"), "File Systems");

        // `gtk4::StackSwitcher` is used as the tab bar. It is reliable
        // across all GTK 4 versions and renders identically to GNOME's
        // own style for stack-based content. libadwaita's `ViewSwitcher`
        // has gone through API churn across 1.4/1.5; we keep the
        // libadwaita integration in the header bar and toolbar, which
        // is where the visual identity comes from.
        let switcher = gtk4::StackSwitcher::builder().stack(&content_stack).build();
        switcher.set_margin_top(6);
        switcher.set_margin_bottom(6);
        switcher.set_margin_start(12);
        switcher.set_margin_end(12);

        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(0)
            .build();
        content.append(&switcher);
        content.append(&content_stack);

        // `AdwToolbarView` exposes `add_top_bar` (note: not
        // `add_to_top_bar`) and `set_content`. The header bar is added
        // to the top bar; the switcher + stack becomes the main content.
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&content));

        let root = adw::Clamp::builder()
            .child(&toolbar)
            .maximum_size(1400)
            .tightening_threshold(900)
            .build();

        win.set_child(Some(&root));

        // Wire up the kill button to the processes view's selection.
        let processes_widget = processes.clone();
        kill_button.connect_clicked(glib::clone!(@strong processes_widget => move |_| {
            processes_widget.kill_selected();
        }));

        // Wire up the refresh dropdown. `handle.command_tx` is a public
        // field on `BackendHandle`; we clone the `Sender` and move it
        // into the closure. `connect_notify_local(Some("selected"), ...)`
        // is the canonical way to react to a `notify::selected` signal.
        let handle_clone = handle.command_tx.clone();
        refresh_dropdown.connect_notify_local(Some("selected"), move |dd, _| {
            let idx = dd.selected() as usize;
            if let Some(&secs) = REFRESH_PRESETS_SECS.get(idx) {
                let _ = handle_clone.send(BackendCommand::SetInterval(Duration::from_secs(secs)));
            }
        });

        let this = Rc::new(Self {
            win,
            collector,
            processes,
            resources,
            filesystems,
        });

        // Snapshot pump: poll the channel every `DEFAULT_UI_REFRESH` and
        // dispatch the snapshot to whichever tab is visible. We capture
        // an `Rc<MainWindow>` clone in the closure so the views survive
        // as long as the timeout source is alive.
        let this_clone = Rc::clone(&this);
        glib::source::timeout_add_local(
            DEFAULT_UI_REFRESH,
            glib::clone!(@strong this_clone => @default-return glib::ControlFlow::Continue, move || {
                this_clone.pump_snapshots();
                glib::ControlFlow::Continue
            }),
        );

        // Stop the collector when the window is closed so that the
        // process exits cleanly. `shutdown_flag` is a public field.
        let collector_for_close = this.collector.handle().shutdown_flag.clone();
        let command_tx = this.handle().command_tx.clone();
        this.win.connect_close_request(move |_| {
            collector_for_close.store(true, std::sync::atomic::Ordering::Release);
            let _ = command_tx.send(BackendCommand::Shutdown);
            glib::Propagation::Proceed
        });

        this
    }

    pub fn present(&self) {
        self.win.present();
    }

    pub fn widget(&self) -> &ApplicationWindow {
        &self.win
    }

    pub fn handle(&self) -> &BackendHandle {
        self.collector.handle()
    }

    /// Drain pending snapshots. We process the most recent snapshot only
    /// if more than one is queued; the UI never needs to redraw stale
    /// intermediate states, so we coalesce.
    fn pump_snapshots(self: &Rc<Self>) {
        let rx = &self.collector.handle().snapshot_rx;
        let mut latest: Option<Snapshot> = None;
        while let Ok(snap) = rx.try_recv() {
            latest = Some(snap);
        }
        if let Some(snap) = latest {
            // Dispatch to all tabs. The tabs themselves decide whether
            // the snapshot is relevant to their visible state.
            self.processes.apply_snapshot(&snap);
            self.resources.apply_snapshot(&snap);
            self.filesystems.apply_snapshot(&snap);
        }
    }
}

// `BackendHandle` exposes `command_tx`, `snapshot_rx`, `shutdown_flag`
// and `interval` as public fields, so we have no need for accessor
// methods or wrapper traits here. The `Rc<MainWindow>` captured by the
// GLib timeout source is sufficient to keep everything alive.
