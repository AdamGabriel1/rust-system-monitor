// rust-system-monitor - src/ui/window.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Main window: pages, header bar and the flow of snapshots.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use futures_channel::mpsc;
use futures_util::StreamExt;
use gtk4::prelude::*;
use gtk4::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::backend::{Collector, Command, Snapshot};
use crate::config::{
    APPLICATION_ID, APPLICATION_NAME, SNAPSHOT_CHANNEL_CAPACITY, VERSION, WEBSITE,
};
use crate::i18n::tr;
use crate::ui::context::Context;
use crate::ui::file_systems_view::FileSystemsView;
use crate::ui::processes_view::ProcessesView;
use crate::ui::resources_view::ResourcesView;
use crate::ui::settings::{Settings, SettingsStore, Theme};
use crate::ui::system_view::SystemView;
use crate::ui::{preferences, screenshot};

pub struct MainWindow {
    context: Rc<Context>,
    window: adw::ApplicationWindow,
    stack: adw::ViewStack,
    processes: Rc<ProcessesView>,
    resources: Rc<ResourcesView>,
    storage: FileSystemsView,
    system: Rc<SystemView>,
    /// Latest state, for pages that were hidden when it arrived.
    latest: RefCell<Option<Snapshot>>,
    sampling_processes: Cell<bool>,
}

impl MainWindow {
    pub fn new(app: &adw::Application) -> Rc<Self> {
        let settings = SettingsStore::load();
        let interval = Duration::from_millis(settings.get().interval_ms.into());
        let (mut sender, receiver) = mpsc::channel(SNAPSHOT_CHANNEL_CAPACITY);
        let collector = Collector::spawn(interval, move |snapshot| {
            // If the UI lags behind, dropping a snapshot beats queueing.
            let _ = sender.try_send(snapshot);
        });
        let context = Rc::new(Context::new(settings, collector));

        let processes = ProcessesView::new(&context);
        let resources = ResourcesView::new(&context);
        let storage = FileSystemsView::new(&context);
        let system = SystemView::new(&context);

        let stack = adw::ViewStack::new();
        // Cross-fading pages needs libadwaita 1.7; harmless before.
        if stack.has_property("enable-transitions", None) {
            stack.set_property("enable-transitions", true);
        }
        let pages: [(&gtk4::Widget, &str, &'static str, &str); 4] = [
            (
                processes.widget().upcast_ref(),
                "processes",
                "Processes",
                "view-list-symbolic",
            ),
            (
                resources.widget().upcast_ref(),
                "resources",
                "Resources",
                "utilities-system-monitor-symbolic",
            ),
            (
                storage.widget().upcast_ref(),
                "storage",
                "Storage",
                "drive-harddisk-symbolic",
            ),
            (
                system.widget().upcast_ref(),
                "system",
                "System",
                "computer-symbolic",
            ),
        ];
        for (widget, name, title, icon) in pages {
            stack.add_titled_with_icon(widget, Some(name), tr(title), icon);
        }

        let switcher = adw::ViewSwitcher::builder()
            .stack(&stack)
            .policy(adw::ViewSwitcherPolicy::Wide)
            .build();
        let switcher_bar = adw::ViewSwitcherBar::builder().stack(&stack).build();

        let search = gtk4::ToggleButton::builder()
            .icon_name("edit-find-symbolic")
            .tooltip_text(tr("Search Processes"))
            .build();
        search
            .bind_property("active", processes.search_bar(), "search-mode-enabled")
            .bidirectional()
            .sync_create()
            .build();
        let pause = gtk4::ToggleButton::builder()
            .icon_name("media-playback-pause-symbolic")
            .tooltip_text(tr("Pause Updates"))
            .action_name("win.pause")
            .build();
        let menu_button = gtk4::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text(tr("Main Menu"))
            .primary(true)
            .menu_model(&main_menu())
            .build();
        let header = adw::HeaderBar::builder().title_widget(&switcher).build();
        header.pack_start(&search);
        header.pack_end(&menu_button);
        header.pack_end(&pause);

        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        context.toasts.set_child(Some(&stack));
        view.set_content(Some(&context.toasts));
        view.add_bottom_bar(&switcher_bar);

        let (width, height, maximized) = {
            let s = context.settings.get();
            (s.width, s.height, s.maximized)
        };
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title(APPLICATION_NAME)
            .default_width(width)
            .default_height(height)
            .width_request(360)
            .height_request(300)
            .maximized(maximized)
            .content(&view)
            .build();
        processes
            .search_bar()
            .set_key_capture_widget(Some(processes.widget()));

        // On narrow windows the page switcher moves to the bottom.
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            680.0,
            adw::LengthUnit::Sp,
        ));
        let title = adw::WindowTitle::new(APPLICATION_NAME, "");
        narrow.add_setter(&switcher_bar, "reveal", Some(&true.to_value()));
        narrow.add_setter(&header, "title-widget", Some(&title.to_value()));
        window.add_breakpoint(narrow);

        let this = Rc::new(Self {
            context,
            window,
            stack,
            processes,
            resources,
            storage,
            system,
            latest: RefCell::default(),
            sampling_processes: Cell::new(true),
        });
        this.install_actions(app);
        this.observe_settings();
        this.receive(receiver);

        let page = this.context.settings.get().page.clone();
        if this.stack.child_by_name(&page).is_some() {
            this.stack.set_visible_child_name(&page);
        }
        let on_page = glib::clone!(
            #[weak]
            this,
            #[weak]
            search,
            move |stack: &adw::ViewStack| {
                let is_processes = stack.visible_child_name().as_deref() == Some("processes");
                search.set_visible(is_processes);
                this.adjust_sampling();
                this.show_latest();
            }
        );
        on_page(&this.stack);
        this.stack.connect_visible_child_notify(on_page);
        // Set by the compositor while no part of the window is visible.
        this.window.connect_suspended_notify(glib::clone!(
            #[weak]
            this,
            move |_| this.adjust_sampling()
        ));
        screenshot::run_if_requested(&this.window, &this.stack, &this.processes);
        this
    }

    pub fn present(&self) {
        self.window.present();
    }

    /// `callback` runs when the user closes the window.
    pub fn connect_closed(self: &Rc<Self>, callback: impl Fn() + 'static) {
        self.window.connect_close_request(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |window| {
                let (width, height) = window.default_size();
                this.context.settings.update(|s| {
                    (s.width, s.height) = (width, height);
                    s.maximized = window.is_maximized();
                    if let Some(page) = this.stack.visible_child_name() {
                        s.page = page.into();
                    }
                });
                callback();
                glib::Propagation::Proceed
            }
        ));
    }

    fn receive(self: &Rc<Self>, mut receiver: mpsc::Receiver<Snapshot>) {
        let this = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Some(mut snapshot) = receiver.next().await {
                // Only the newest one matters.
                while let Ok(newer) = receiver.try_recv() {
                    snapshot = newer;
                }
                let Some(this) = this.upgrade() else {
                    return;
                };
                // The graphs need every sample, visible or not.
                this.resources.update(&snapshot.stats);
                this.latest.replace(Some(snapshot));
                this.show_latest();
                // Also notices when a details dialog was closed.
                this.adjust_sampling();
            }
        });
    }

    fn show_latest(&self) {
        let latest = self.latest.borrow();
        let Some(snapshot) = &*latest else {
            return;
        };
        if let Some(list) = &snapshot.processes {
            self.processes.update(list, snapshot.stats.memory.total);
        }
        match self.stack.visible_child_name().as_deref() {
            Some("storage") => self.storage.update(&snapshot.filesystems),
            Some("system") => self.system.update(&snapshot.stats),
            _ => {}
        }
    }

    /// Scan processes only while somebody looks at them.
    fn adjust_sampling(&self) {
        let on_page = self.stack.visible_child_name().as_deref() == Some("processes");
        let wanted = !self.window.is_suspended() && (on_page || self.processes.has_dialog());
        if self.sampling_processes.replace(wanted) != wanted {
            self.context
                .collector
                .send(Command::SetProcessSampling(wanted));
        }
    }

    fn observe_settings(self: &Rc<Self>) {
        let this = Rc::downgrade(self);
        let applied: RefCell<Option<Settings>> = RefCell::default();
        self.context.settings.observe(move |new| {
            let Some(this) = this.upgrade() else {
                return;
            };
            let old = applied.replace(Some(new.clone()));
            let changed = |same: fn(&Settings, &Settings) -> bool| {
                old.as_ref().is_none_or(|old| !same(old, new))
            };
            if changed(|a, b| a.interval_ms == b.interval_ms) {
                let interval = Duration::from_millis(new.interval_ms.into());
                this.context.collector.send(Command::SetInterval(interval));
            }
            if changed(|a, b| (a.graph_samples, a.interval_ms) == (b.graph_samples, b.interval_ms))
            {
                this.resources.configure(new.graph_samples, new.interval_ms);
            }
            if changed(|a, b| a.theme == b.theme) {
                adw::StyleManager::default().set_color_scheme(match new.theme {
                    Theme::System => adw::ColorScheme::Default,
                    Theme::Light => adw::ColorScheme::ForceLight,
                    Theme::Dark => adw::ColorScheme::ForceDark,
                });
            }
            if changed(|a, b| a.animations == b.animations) {
                if let Some(gtk) = gtk4::Settings::default() {
                    // GTK, libadwaita and our widgets all follow this one.
                    // When on, the preference of the desktop still counts.
                    if new.animations {
                        gtk.reset_property("gtk-enable-animations");
                    } else {
                        gtk.set_gtk_enable_animations(false);
                    }
                }
            }
        });
    }

    fn install_actions(self: &Rc<Self>, app: &adw::Application) {
        let add = |name: &str, run: fn(&Rc<Self>)| {
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |_, _| run(&this)
            ));
            self.window.add_action(&action);
        };
        add("preferences", |w| preferences::show(&w.context, &w.window));
        add("about", |w| about().present(Some(&w.window)));
        add("shortcuts", |w| shortcuts().present(Some(&w.window)));
        add("close", |w| w.window.close());
        add("refresh", |w| w.context.collector.send(Command::Refresh));
        add("search", |w| {
            w.stack.set_visible_child_name("processes");
            let bar = w.processes.search_bar();
            bar.set_search_mode(!bar.is_search_mode());
        });

        let pause = gio::SimpleAction::new_stateful("pause", None, &false.to_variant());
        pause.connect_change_state(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |action, state| {
                if let Some(paused) = state.and_then(|s| s.get::<bool>()) {
                    action.set_state(&paused.to_variant());
                    this.context.collector.send(Command::SetPaused(paused));
                }
            }
        ));
        self.window.add_action(&pause);

        let page = gio::SimpleAction::new("page", Some(glib::VariantTy::STRING));
        page.connect_activate(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_, name| {
                if let Some(name) = name.and_then(|n| n.str()) {
                    this.stack.set_visible_child_name(name);
                }
            }
        ));
        self.window.add_action(&page);

        for (action, keys) in [
            ("win.preferences", "<Control>comma"),
            ("win.shortcuts", "<Control>question"),
            ("win.close", "<Control>q"),
            ("win.refresh", "<Control>r"),
            ("win.search", "<Control>f"),
            ("win.pause", "<Control>p"),
            ("win.page::processes", "<Alt>1"),
            ("win.page::resources", "<Alt>2"),
            ("win.page::storage", "<Alt>3"),
            ("win.page::system", "<Alt>4"),
        ] {
            app.set_accels_for_action(action, &[keys]);
        }
    }
}

fn main_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let data = gio::Menu::new();
    data.append(Some(tr("_Refresh Now")), Some("win.refresh"));
    menu.append_section(None, &data);
    let app = gio::Menu::new();
    app.append(Some(tr("_Preferences")), Some("win.preferences"));
    app.append(Some(tr("_Keyboard Shortcuts")), Some("win.shortcuts"));
    app.append(Some(tr("_About Rust System Monitor")), Some("win.about"));
    menu.append_section(None, &app);
    menu
}

fn about() -> adw::AboutDialog {
    adw::AboutDialog::builder()
        .application_name(APPLICATION_NAME)
        .application_icon(APPLICATION_ID)
        .version(VERSION)
        .developer_name("Adam Gabriel")
        .website(WEBSITE)
        .issue_url(format!("{WEBSITE}/issues"))
        .license_type(gtk4::License::Gpl20)
        .comments(tr("A light and fast system monitor"))
        .build()
}

fn shortcuts() -> adw::Dialog {
    let page = adw::PreferencesPage::new();
    let groups: [(&'static str, &[(&'static str, &str)]); 2] = [
        (
            "General",
            &[
                ("Search processes", "<Control>f"),
                ("Pause updates", "<Control>p"),
                ("Refresh now", "<Control>r"),
                ("Switch page", "<Alt>1...4"),
                ("Preferences", "<Control>comma"),
                ("Quit", "<Control>q"),
            ],
        ),
        (
            "Selected Process",
            &[
                ("Details", "Return"),
                ("End process", "Delete"),
                ("Force quit", "<Shift>Delete"),
                ("Copy command", "<Control>c"),
            ],
        ),
    ];
    for (title, entries) in groups {
        let group = adw::PreferencesGroup::builder().title(tr(title)).build();
        for (label, keys) in entries {
            let row = adw::ActionRow::builder().title(tr(label)).build();
            #[allow(deprecated)] // The replacement needs libadwaita 1.8.
            let keys = gtk4::ShortcutLabel::builder()
                .accelerator(*keys)
                .valign(gtk4::Align::Center)
                .build();
            row.add_suffix(&keys);
            group.add(&row);
        }
        page.add(&group);
    }
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&page));
    adw::Dialog::builder()
        .title(tr("Keyboard Shortcuts"))
        .content_width(460)
        .content_height(620)
        .child(&view)
        .build()
}
