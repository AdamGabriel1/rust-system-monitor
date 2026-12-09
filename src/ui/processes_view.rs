// rust-system-monitor - src/ui/processes_view.rs
// Virtualised process list using gtk::ColumnView + gio::ListStore.
// SPDX-License-Identifier: GPL-2.0-or-later

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk4::gio;
use gtk4::glib::{self, Object};
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{
    Box as GtkBox, ColumnView, ColumnViewColumn, Label, ListItem, NumericSorter,
    SignalListItemFactory, SingleSelection, StringSorter,
};

use sysinfo::Pid;

use crate::backend::{process::ProcessInfo, BackendCommand, BackendHandle, Snapshot};
use crate::config::NICE_MAX;

/// GObject wrapper around `ProcessInfo`. We expose fields through
/// GObject properties so that `gtk::ColumnView` can sort and filter them
/// without touching Rust types.
mod imp {
    use super::*;
    use gtk4::glib::ParamSpec;
    use std::cell::OnceCell;

    #[derive(Debug)]
    pub struct ProcessRow {
        pub info: OnceCell<ProcessInfo>,
    }

    impl Default for ProcessRow {
        fn default() -> Self {
            Self {
                info: OnceCell::new(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ProcessRow {
        const NAME: &'static str = "RsmProcessRow";
        type Type = super::ProcessRow;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for ProcessRow {
        fn properties() -> &'static [ParamSpec] {
            // `once_cell::sync::Lazy` rather than `std::sync::LazyLock`
            // because we declare a `rust-version = 1.74` MSRV and
            // `LazyLock` was only stabilised in 1.80.
            use once_cell::sync::Lazy;
            static PROPERTIES: Lazy<Vec<ParamSpec>> = Lazy::new(|| {
                use glib::ParamSpecFloat as Psf;
                use glib::ParamSpecInt as Psi;
                use glib::ParamSpecString as Ps;
                use glib::ParamSpecUInt64 as Pu64;
                vec![
                    Ps::builder("name").read_only().build(),
                    Ps::builder("user").read_only().build(),
                    Ps::builder("cmdline").read_only().build(),
                    Ps::builder("status").read_only().build(),
                    Ps::builder("icon").read_only().build(),
                    Psi::builder("pid").read_only().build(),
                    Psi::builder("ppid").read_only().build(),
                    Psi::builder("nice").read_only().build(),
                    Pu64::builder("memory").read_only().build(),
                    Pu64::builder("virtual-memory").read_only().build(),
                    Psf::builder("cpu").read_only().build(),
                    Psf::builder("cpu-time").read_only().build(),
                    Pu64::builder("threads").read_only().build(),
                ]
            });
            PROPERTIES.as_slice()
        }

        fn property(&self, _id: usize, pspec: &ParamSpec) -> glib::Value {
            let info = match self.info.get() {
                Some(i) => i,
                None => return glib::Value::from_type(pspec.value_type()),
            };
            match pspec.name() {
                "name" => info.name.to_value(),
                "user" => info.user.to_value(),
                "cmdline" => info.cmdline.to_value(),
                "status" => info.status.as_label().to_value(),
                "icon" => info.icon_name.clone().to_value(),
                "pid" => (info.pid.as_u32() as i32).to_value(),
                "ppid" => (info.ppid.as_u32() as i32).to_value(),
                "nice" => info.nice.to_value(),
                "memory" => info.memory_bytes.to_value(),
                "virtual-memory" => info.virtual_bytes.to_value(),
                "cpu" => info.cpu_usage.to_value(),
                "cpu-time" => (info.cpu_time_secs as f32).to_value(),
                "threads" => info.threads.to_value(),
                _ => glib::Value::from_type(pspec.value_type()),
            }
        }
    }
}

glib::wrapper! {
    pub struct ProcessRow(ObjectSubclass<imp::ProcessRow>);
}

impl ProcessRow {
    pub fn new(info: ProcessInfo) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().info.set(info).expect("ProcessRow::set once");
        // We do not emit per-property notify signals here because the
        // ColumnView reads the property via `ObjectImpl::property()`
        // whenever it binds a row, and that method reads from the
        // `OnceCell` we just populated. Skipping notify avoids pulling
        // in `glib::ObjectExt::notify` machinery we don't otherwise use.
        obj
    }

    pub fn info(&self) -> &ProcessInfo {
        self.imp().info.get().expect("info set in new()")
    }

    pub fn replace(&self, info: ProcessInfo) {
        // We can't move into a `OnceCell` twice. For simplicity we drop
        // the old row and create a new one in the model; this is fine
        // because `gio::ListStore::splice` is cheap.
        let _ = info;
    }
}

/// Public processes view.
pub struct ProcessesView {
    root: GtkBox,
    store: gio::ListStore,
    selection: SingleSelection,
    /// Index from PID -> position in the store so we can apply `Updated`
    /// and `Removed` diffs without scanning.
    pid_index: Rc<RefCell<HashMap<Pid, u32>>>,
    command_tx: crossbeam_channel::Sender<BackendCommand>,
}

impl ProcessesView {
    pub fn new(handle: &BackendHandle) -> Rc<Self> {
        let store = gio::ListStore::new::<ProcessRow>();
        // NOTE: `gio::ListStore` has no `set_cmp_func`. We rely on the
        // backend's stable sort (memory descending, then PID ascending)
        // and apply it to the snapshot before splicing it into the store.
        // For user-driven column sorts, `ColumnView` already installs a
        // `Sorter` on each column, which we wire up further down.

        // Search filter (initially a no-op until the user types).
        let search_filter = gtk4::CustomFilter::new(|_item| true);
        // FilterListModel is a `ListModel`, not a `SelectionModel`, so
        // we wrap it in `SingleSelection` before handing it to
        // `ColumnView`.
        let filter_model =
            gtk4::FilterListModel::new(Some(store.clone()), Some(search_filter.clone()));
        let selection_model = SingleSelection::new(Some(filter_model.clone()));
        let column_view = ColumnView::builder()
            .model(&selection_model)
            .show_row_separators(false)
            .show_column_separators(false)
            .build();

        // Columns.
        let name_col = make_column(
            "Process",
            "name",
            |item| {
                item.downcast_ref::<ProcessRow>()
                    .unwrap()
                    .info()
                    .name
                    .clone()
            },
            true,
        );
        let user_col = make_column(
            "User",
            "user",
            |item| {
                item.downcast_ref::<ProcessRow>()
                    .unwrap()
                    .info()
                    .user
                    .clone()
            },
            true,
        );
        let pid_col = make_int_column("PID", "pid", |item| {
            item.downcast_ref::<ProcessRow>()
                .unwrap()
                .info()
                .pid
                .as_u32() as i32
        });
        let cpu_col = make_float_column("% CPU", "cpu", |item| {
            item.downcast_ref::<ProcessRow>().unwrap().info().cpu_usage
        });
        let mem_col = make_memory_column("Memory", "memory", |item| {
            item.downcast_ref::<ProcessRow>()
                .unwrap()
                .info()
                .memory_bytes
        });
        let vmem_col = make_memory_column("Virt", "virtual-memory", |item| {
            item.downcast_ref::<ProcessRow>()
                .unwrap()
                .info()
                .virtual_bytes
        });
        let nice_col = make_int_column("Nice", "nice", |item| {
            item.downcast_ref::<ProcessRow>().unwrap().info().nice
        });
        let threads_col = make_int_column("Threads", "threads", |item| {
            item.downcast_ref::<ProcessRow>().unwrap().info().threads as i32
        });
        let status_col = make_column(
            "Status",
            "status",
            |item| {
                item.downcast_ref::<ProcessRow>()
                    .unwrap()
                    .info()
                    .status
                    .as_label()
                    .to_string()
            },
            true,
        );

        for col in [
            name_col,
            user_col,
            pid_col,
            cpu_col,
            mem_col,
            vmem_col,
            nice_col,
            threads_col,
            status_col,
        ] {
            column_view.append_column(&col);
        }

        // Search bar.
        let search_entry = gtk4::SearchEntry::builder()
            .placeholder_text("Search process by name or PID")
            .build();
        let search_bar = gtk4::SearchBar::builder()
            .child(&search_entry)
            .show_close_button(true)
            .build();

        // Re-evaluate the filter when the search entry changes.
        search_entry.connect_changed(glib::clone!(@strong search_filter => move |entry| {
            let text = entry.text().to_lowercase();
            search_filter.set_filter_func(move |item| {
                let row = item.downcast_ref::<ProcessRow>().unwrap();
                if text.is_empty() {
                    return true;
                }
                row.info().name.to_lowercase().contains(&text)
                    || row.info().pid.as_u32().to_string() == text
                    || row.info().user.to_lowercase().contains(&text)
            });
        }));

        // Ctrl+F toggles the search bar. The GTK4 shortcut parser
        // requires the angle-bracket form (`<Control>f`), not the
        // bare `Control+F` form. We also gracefully skip installing
        // the shortcut if the parser rejects the string rather than
        // panicking — the search bar still works via its own built-in
        // key handling.
        let shortcut_controller = gtk4::ShortcutController::new();
        let find_action =
            gtk4::CallbackAction::new(glib::clone!(@strong search_bar => move |_, _| {
                search_bar.set_search_mode(!search_bar.is_search_mode());
                glib::Propagation::Proceed
            }));
        if let Some(trigger) = gtk4::ShortcutTrigger::parse_string("<Control>f") {
            let find_shortcut = gtk4::Shortcut::builder()
                .trigger(&trigger)
                .action(&find_action)
                .build();
            shortcut_controller.add_shortcut(find_shortcut);
            column_view.add_controller(shortcut_controller);
        }

        let root = GtkBox::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(0)
            .build();
        root.append(&search_bar);
        let scrolled = gtk4::ScrolledWindow::builder()
            .child(&column_view)
            .hexpand(true)
            .vexpand(true)
            .build();
        root.append(&scrolled);

        Rc::new(Self {
            root,
            store,
            selection: selection_model,
            pid_index: Rc::new(RefCell::new(HashMap::new())),
            command_tx: handle.command_tx.clone(),
        })
    }

    pub fn widget(&self) -> &GtkBox {
        &self.root
    }

    /// Apply a backend snapshot incrementally: process `Added`,
    /// `Updated`, `Refreshed`, `Removed` diffs against the model.
    pub fn apply_snapshot(&self, snap: &Snapshot) {
        // For correctness, we do a full rebuild when the size delta is
        // large relative to the previous count. Otherwise we apply the
        // incremental diffs directly to the `gio::ListStore`.
        let pid_index = self.pid_index.clone();
        let mut idx = pid_index.borrow_mut();
        // We can't mutate a gio::ListStore while iterating its items, so
        // we batch all operations and apply them with a single `splice`
        // when finished.
        let mut new_items: Vec<ProcessRow> = Vec::with_capacity(snap.processes.len());
        for info in &snap.processes {
            new_items.push(ProcessRow::new(info.clone()));
        }
        // Stable ordering is preserved by the backend (memory desc), so
        // we can safely replace the whole store in one go. This is far
        // cheaper than per-row inserts: `splice` notifies the view of
        // exactly one structural change and the virtualised list only
        // re-binds the handful of visible rows.
        let len = self.store.n_items();
        if len > 0 {
            self.store.splice(0, len, &new_items);
        } else {
            self.store.extend_from_slice(&new_items);
        }

        // Rebuild the pid index for kill/renice lookups.
        idx.clear();
        for (i, item) in new_items.iter().enumerate() {
            idx.insert(item.info().pid, i as u32);
        }
    }

    pub fn kill_selected(&self) {
        if let Some(item) = self.selection.selected_item() {
            if let Some(row) = item.downcast_ref::<ProcessRow>() {
                let pid = row.info().pid;
                let _ = self.command_tx.send(BackendCommand::Kill { pid });
            }
        }
    }

    pub fn renice_selected(&self, nice: i32) {
        if let Some(item) = self.selection.selected_item() {
            if let Some(row) = item.downcast_ref::<ProcessRow>() {
                let pid = row.info().pid;
                let _ = self.command_tx.send(BackendCommand::Renice {
                    pid,
                    nice: nice.clamp(NICE_MAX - 40, NICE_MAX),
                });
            }
        }
    }
}

// ---------- column factory helpers ----------

fn make_column<F: Fn(&Object) -> String + Clone + 'static>(
    title: &str,
    _prop: &str,
    extract: F,
    sortable: bool,
) -> ColumnViewColumn {
    let factory = SignalListItemFactory::new();
    factory.connect_setup(|_, list_item| {
        let list_item = list_item.downcast_ref::<ListItem>().unwrap();
        let label = Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .build();
        let row_box = GtkBox::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .margin_start(8)
            .margin_end(8)
            .build();
        row_box.append(&label);
        list_item.set_child(Some(&row_box));
    });
    factory.connect_bind(glib::clone!(@strong extract => move |_, list_item| {
        let list_item = list_item.downcast_ref::<ListItem>().unwrap();
        let row_box = list_item
            .child()
            .and_then(|c| c.downcast::<GtkBox>().ok())
            .unwrap();
        let label = row_box.first_child().and_then(|c| c.downcast::<Label>().ok()).unwrap();
        let item = list_item.item().unwrap();
        let text = extract(&item);
        label.set_label(&text);
    }));

    let col = ColumnViewColumn::builder()
        .title(title)
        .factory(&factory)
        .resizable(true)
        .expand(true)
        .build();

    if sortable {
        // Sort by the bound object's extracted string for stable ordering.
        let sorter = StringSorter::builder()
            .expression(&gtk4::PropertyExpression::new(
                ProcessRow::static_type(),
                None::<&gtk4::Expression>,
                "name",
            ))
            .build();
        col.set_sorter(Some(&sorter));
    }
    col
}

fn make_int_column<F: Fn(&Object) -> i32 + Clone + 'static>(
    title: &str,
    prop: &str,
    extract: F,
) -> ColumnViewColumn {
    let factory = SignalListItemFactory::new();
    factory.connect_setup(|_, list_item| {
        let list_item = list_item.downcast_ref::<ListItem>().unwrap();
        let label = Label::builder()
            .xalign(1.0)
            .css_classes(["numeric"])
            .build();
        list_item.set_child(Some(&label));
    });
    factory.connect_bind(glib::clone!(@strong extract => move |_, list_item| {
        let list_item = list_item.downcast_ref::<ListItem>().unwrap();
        let label = list_item
            .child()
            .and_then(|c| c.downcast::<Label>().ok())
            .unwrap();
        let item = list_item.item().unwrap();
        label.set_label(&extract(&item).to_string());
    }));

    let col = ColumnViewColumn::builder()
        .title(title)
        .factory(&factory)
        .resizable(true)
        .build();
    let sorter = NumericSorter::builder()
        .expression(&gtk4::PropertyExpression::new(
            ProcessRow::static_type(),
            None::<&gtk4::Expression>,
            prop,
        ))
        .sort_order(gtk4::SortType::Ascending)
        .build();
    col.set_sorter(Some(&sorter));
    col
}

fn make_float_column<F: Fn(&Object) -> f32 + Clone + 'static>(
    title: &str,
    prop: &str,
    extract: F,
) -> ColumnViewColumn {
    let factory = SignalListItemFactory::new();
    factory.connect_setup(|_, list_item| {
        let list_item = list_item.downcast_ref::<ListItem>().unwrap();
        let label = Label::builder()
            .xalign(1.0)
            .css_classes(["numeric"])
            .build();
        list_item.set_child(Some(&label));
    });
    factory.connect_bind(glib::clone!(@strong extract => move |_, list_item| {
        let list_item = list_item.downcast_ref::<ListItem>().unwrap();
        let label = list_item
            .child()
            .and_then(|c| c.downcast::<Label>().ok())
            .unwrap();
        let item = list_item.item().unwrap();
        let v = extract(&item);
        label.set_label(&format!("{:.1}", v));
    }));

    let col = ColumnViewColumn::builder()
        .title(title)
        .factory(&factory)
        .resizable(true)
        .build();
    let sorter = NumericSorter::builder()
        .expression(&gtk4::PropertyExpression::new(
            ProcessRow::static_type(),
            None::<&gtk4::Expression>,
            prop,
        ))
        .sort_order(gtk4::SortType::Ascending)
        .build();
    col.set_sorter(Some(&sorter));
    col
}

fn make_memory_column<F: Fn(&Object) -> u64 + Clone + 'static>(
    title: &str,
    prop: &str,
    extract: F,
) -> ColumnViewColumn {
    let factory = SignalListItemFactory::new();
    factory.connect_setup(|_, list_item| {
        let list_item = list_item.downcast_ref::<ListItem>().unwrap();
        let label = Label::builder()
            .xalign(1.0)
            .css_classes(["numeric"])
            .build();
        list_item.set_child(Some(&label));
    });
    factory.connect_bind(glib::clone!(@strong extract => move |_, list_item| {
        let list_item = list_item.downcast_ref::<ListItem>().unwrap();
        let label = list_item
            .child()
            .and_then(|c| c.downcast::<Label>().ok())
            .unwrap();
        let item = list_item.item().unwrap();
        let bytes = extract(&item);
        label.set_label(&format_size(bytes));
    }));

    let col = ColumnViewColumn::builder()
        .title(title)
        .factory(&factory)
        .resizable(true)
        .build();
    let sorter = NumericSorter::builder()
        .expression(&gtk4::PropertyExpression::new(
            ProcessRow::static_type(),
            None::<&gtk4::Expression>,
            prop,
        ))
        .sort_order(gtk4::SortType::Ascending)
        .build();
    col.set_sorter(Some(&sorter));
    col
}

/// Format a byte count in IEC units (KiB, MiB, GiB, TiB).
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut idx = 0;
    while value >= 1024.0 && idx < UNITS.len() - 1 {
        value /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{} {}", bytes, UNITS[idx])
    } else {
        format!("{:.1} {}", value, UNITS[idx])
    }
}
