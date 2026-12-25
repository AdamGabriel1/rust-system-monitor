// rust-system-monitor - src/ui/processes_view.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Process table.
//!
//! Rows are long-lived objects updated in place, so selection, scroll
//! position and expanded branches survive every refresh. Filtering happens
//! in Rust; the surviving rows are placed into nested list stores:
//!
//! ```text
//! root ListStore ─ TreeListModel ─ SortListModel ─ SingleSelection ─ ColumnView
//!  └ row.children (only filled in tree mode)
//! ```

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, gio, glib, pango};
use libadwaita as adw;

use crate::backend::actions::Signal;
use crate::backend::process::{Pid, ProcessInfo, ProcessStatus};
use crate::format;
use crate::i18n::{tr, trf};
use crate::ui::context::Context;
use crate::ui::meter::set_class;
use crate::ui::process_actions::{self, Target};
use crate::ui::process_dialog::ProcessDialog;
use crate::ui::settings::{Choice, Scope};

/// Key of the root store; no visible process has PID 0.
const ROOT: Pid = 0;

mod imp {
    use super::*;
    use std::cell::OnceCell;

    #[derive(Default)]
    pub struct ProcessRow {
        pub info: RefCell<Option<ProcessInfo>>,
        pub children: OnceCell<gio::ListStore>,
        /// Store the row is in: `ROOT`, a parent PID, or `None` if hidden.
        pub container: Cell<Option<Pid>>,
        /// Appeared in the latest refresh.
        pub fresh: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ProcessRow {
        const NAME: &'static str = "RsmProcessRow";
        type Type = super::ProcessRow;
    }

    impl ObjectImpl for ProcessRow {}
}

glib::wrapper! {
    pub struct ProcessRow(ObjectSubclass<imp::ProcessRow>);
}

impl ProcessRow {
    fn new(info: ProcessInfo, fresh: bool) -> Self {
        let row: Self = glib::Object::new();
        row.imp().info.replace(Some(info));
        row.imp().fresh.set(fresh);
        row
    }

    fn with<R>(&self, read: impl FnOnce(&ProcessInfo) -> R) -> R {
        read(self.imp().info.borrow().as_ref().expect("set in new()"))
    }

    fn children(&self) -> &gio::ListStore {
        self.imp()
            .children
            .get_or_init(gio::ListStore::new::<ProcessRow>)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    Name,
    User,
    Cpu,
    Memory,
    DiskRead,
    DiskWrite,
    Pid,
    Threads,
    Status,
    Nice,
    Time,
    Virtual,
    Command,
}

impl Column {
    const ALL: [Self; 13] = [
        Self::Name,
        Self::User,
        Self::Cpu,
        Self::Memory,
        Self::DiskRead,
        Self::DiskWrite,
        Self::Pid,
        Self::Threads,
        Self::Status,
        Self::Nice,
        Self::Time,
        Self::Virtual,
        Self::Command,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::User => "user",
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::DiskRead => "disk-read",
            Self::DiskWrite => "disk-write",
            Self::Pid => "pid",
            Self::Threads => "threads",
            Self::Status => "status",
            Self::Nice => "nice",
            Self::Time => "time",
            Self::Virtual => "virtual",
            Self::Command => "command",
        }
    }

    fn title(self) -> &'static str {
        tr(match self {
            Self::Name => "Name",
            Self::User => "User",
            Self::Cpu => "CPU",
            Self::Memory => "Memory",
            Self::DiskRead => "Disk Read",
            Self::DiskWrite => "Disk Write",
            Self::Pid => "PID",
            Self::Threads => "Threads",
            Self::Status => "Status",
            Self::Nice => "Nice",
            Self::Time => "CPU Time",
            Self::Virtual => "Virtual",
            Self::Command => "Command",
        })
    }

    fn is_text(self) -> bool {
        matches!(self, Self::Name | Self::User | Self::Status | Self::Command)
    }

    fn compare(self, a: &ProcessInfo, b: &ProcessInfo) -> Ordering {
        let rate = |v: Option<f64>| v.unwrap_or(-1.0);
        match self {
            Self::Name => {
                let lower = |p: &ProcessInfo| p.name.to_lowercase();
                lower(a).cmp(&lower(b))
            }
            Self::User => a.user.cmp(&b.user),
            // Most processes sit at 0%; order those by memory so that the
            // list does not look random.
            Self::Cpu => a
                .cpu_percent
                .total_cmp(&b.cpu_percent)
                .then(a.memory_bytes.cmp(&b.memory_bytes)),
            Self::Memory => a.memory_bytes.cmp(&b.memory_bytes),
            Self::DiskRead => rate(a.disk_read).total_cmp(&rate(b.disk_read)),
            Self::DiskWrite => rate(a.disk_write).total_cmp(&rate(b.disk_write)),
            Self::Pid => Ordering::Equal,
            Self::Threads => a.threads.cmp(&b.threads),
            Self::Status => a.status.cmp(&b.status),
            Self::Nice => a.nice.cmp(&b.nice),
            Self::Time => a.cpu_time_secs.cmp(&b.cpu_time_secs),
            Self::Virtual => a.virtual_bytes.cmp(&b.virtual_bytes),
            Self::Command => a.cmdline.cmp(&b.cmdline),
        }
        .then(a.pid.cmp(&b.pid))
    }

    fn text(self, p: &ProcessInfo, cpu_divisor: f32) -> String {
        let rate = |v: Option<f64>| match v {
            None => "—".into(),
            Some(v) if v < 1.0 => String::new(),
            Some(v) => format::rate(v, false),
        };
        match self {
            Self::Name => p.name.to_string(),
            Self::User => p.user.to_string(),
            Self::Cpu => format!("{:.1}%", p.cpu_percent / cpu_divisor),
            Self::Memory => format::size(p.memory_bytes),
            Self::DiskRead => rate(p.disk_read),
            Self::DiskWrite => rate(p.disk_write),
            Self::Pid => p.pid.to_string(),
            Self::Threads => p.threads.to_string(),
            Self::Status => tr(p.status.label()).to_owned(),
            Self::Nice => p.nice.to_string(),
            Self::Time => format::cpu_time(p.cpu_time_secs),
            Self::Virtual => format::size(p.virtual_bytes),
            Self::Command => p.cmdline.to_string(),
        }
    }

    /// Strength of the background tint, 0 (none) to 3.
    fn level(self, p: &ProcessInfo, threads: usize, total_memory: u64) -> usize {
        let above = |value: f64, limits: [f64; 3]| limits.iter().filter(|l| value >= **l).count();
        match self {
            // Relative to one core, but never above "warning" for a
            // process that keeps a small part of a big machine busy.
            Self::Cpu => {
                let of_machine = p.cpu_percent as f64 / threads.max(1) as f64;
                let level = above(p.cpu_percent as f64, [5.0, 40.0, 80.0]);
                if of_machine < 10.0 {
                    level.min(2)
                } else {
                    level
                }
            }
            Self::Memory => above(
                p.memory_bytes as f64 / total_memory.max(1) as f64,
                [0.03, 0.10, 0.25],
            ),
            _ => 0,
        }
    }
}

/// A table cell currently showing a row.
struct Cell_ {
    column: Column,
    row: ProcessRow,
    label: gtk4::Label,
    name: Option<NameCell>,
}

#[derive(Clone)]
struct NameCell {
    expander: gtk4::TreeExpander,
    icon: gtk4::Image,
}

type Cells = Rc<RefCell<HashMap<gtk4::ListItem, Cell_>>>;

pub struct ProcessesView {
    context: Rc<Context>,
    root: gtk4::Box,
    search_bar: gtk4::SearchBar,
    search_entry: gtk4::SearchEntry,
    column_view: gtk4::ColumnView,
    columns: Vec<(Column, gtk4::ColumnViewColumn, gtk4::CustomSorter)>,
    selection: gtk4::SingleSelection,
    scroller: gtk4::ScrolledWindow,
    stack: gtk4::Stack,
    summary: gtk4::Label,
    context_menu: gtk4::PopoverMenu,
    actions: gio::SimpleActionGroup,

    store: gio::ListStore,
    rows: RefCell<HashMap<Pid, ProcessRow>>,
    cells: Cells,
    selected: Cell<Option<Pid>>,
    /// Set while the model changes, when selection signals are noise.
    updating: Cell<bool>,
    tree: Rc<Cell<bool>>,
    total_memory: Cell<u64>,
    dialog: RefCell<Weak<ProcessDialog>>,
}

impl ProcessesView {
    pub fn new(context: &Rc<Context>) -> Rc<Self> {
        let tree = Rc::new(Cell::new(context.settings.get().tree));
        let store = gio::ListStore::new::<ProcessRow>();
        let tree_model = gtk4::TreeListModel::new(
            store.clone(),
            false,
            true,
            glib::clone!(
                #[strong]
                tree,
                move |item| {
                    let row = item.downcast_ref::<ProcessRow>()?;
                    tree.get().then(|| row.children().clone().upcast())
                }
            ),
        );
        let column_view = gtk4::ColumnView::builder()
            .css_classes(["processes"])
            .reorderable(false)
            .build();
        let sorter = gtk4::TreeListRowSorter::new(column_view.sorter());
        let sorted = gtk4::SortListModel::new(Some(tree_model), Some(sorter));
        let selection = gtk4::SingleSelection::builder()
            .model(&sorted)
            .autoselect(false)
            .can_unselect(true)
            .build();
        column_view.set_model(Some(&selection));

        let search_entry = gtk4::SearchEntry::builder()
            .placeholder_text(tr("Name, command, user or PID"))
            .hexpand(true)
            .build();
        let search_bar = gtk4::SearchBar::builder()
            .child(
                &adw::Clamp::builder()
                    .maximum_size(480)
                    .child(&search_entry)
                    .build(),
            )
            .build();
        search_bar.connect_entry(&search_entry);

        let scroller = gtk4::ScrolledWindow::builder()
            .child(&column_view)
            .vexpand(true)
            .build();
        let empty = adw::StatusPage::builder()
            .icon_name("edit-find-symbolic")
            .title(tr("No Processes Found"))
            .description(tr("Try a different search or filter."))
            .vexpand(true)
            .build();
        let stack = gtk4::Stack::builder()
            .transition_type(gtk4::StackTransitionType::Crossfade)
            .build();
        stack.add_named(&scroller, Some("list"));
        stack.add_named(&empty, Some("empty"));

        // Toolbar below the table.
        let scope =
            gtk4::DropDown::from_strings(&Scope::ALL.iter().map(|c| tr(c.2)).collect::<Vec<_>>());
        scope.set_selected(context.settings.get().scope.index());
        scope.set_tooltip_text(Some(tr("Choose which processes are listed")));
        let tree_button = gtk4::ToggleButton::builder()
            .icon_name("view-list-symbolic")
            .tooltip_text(tr("Show as Tree"))
            .active(tree.get())
            .build();
        let summary = gtk4::Label::builder()
            .css_classes(["dim-label", "caption", "numeric"])
            .ellipsize(pango::EllipsizeMode::End)
            .hexpand(true)
            .xalign(0.0)
            .build();
        let details = gtk4::Button::builder()
            .icon_name("dialog-information-symbolic")
            .tooltip_text(tr("Details"))
            .action_name("proc.details")
            .build();
        let end = gtk4::Button::builder()
            .label(tr("_End"))
            .tooltip_text(tr("End process"))
            .use_underline(true)
            .css_classes(["destructive-action"])
            .action_name("proc.end")
            .build();
        let toolbar = gtk4::Box::builder()
            .spacing(6)
            .css_classes(["toolbar", "process-toolbar"])
            .build();
        toolbar.append(&scope);
        toolbar.append(&tree_button);
        toolbar.append(&summary);
        toolbar.append(&details);
        toolbar.append(&end);

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.append(&search_bar);
        root.append(&stack);
        root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        root.append(&toolbar);

        let context_menu = gtk4::PopoverMenu::from_model(Some(&context_menu_model()));
        context_menu.set_has_arrow(false);
        context_menu.set_halign(gtk4::Align::Start);
        context_menu.set_parent(&root);
        root.connect_destroy(glib::clone!(
            #[weak]
            context_menu,
            move |_| context_menu.unparent()
        ));

        let view = Rc::new_cyclic(|weak: &Weak<Self>| {
            let cells = Cells::default();
            let columns = Column::ALL
                .iter()
                .map(|&column| {
                    let (view_column, sorter) = build_column(column, &cells, weak);
                    column_view.append_column(&view_column);
                    (column, view_column, sorter)
                })
                .collect();
            Self {
                context: Rc::clone(context),
                root,
                search_bar,
                search_entry,
                column_view,
                columns,
                selection,
                scroller,
                stack,
                summary,
                context_menu,
                actions: gio::SimpleActionGroup::new(),
                store,
                rows: RefCell::default(),
                cells,
                selected: Cell::new(None),
                updating: Cell::new(false),
                tree,
                total_memory: Cell::new(0),
                dialog: RefCell::default(),
            }
        });

        view.install_columns();
        view.install_actions();
        view.install_shortcuts();

        view.search_entry.connect_search_changed(glib::clone!(
            #[weak]
            view,
            move |_| {
                view.rearrange();
                view.scroll_to_top();
            }
        ));
        view.selection.connect_selected_item_notify(glib::clone!(
            #[weak]
            view,
            move |_| {
                if !view.updating.get() {
                    view.selected
                        .set(view.selected_row().map(|r| r.with(|p| p.pid)));
                    view.update_actions();
                }
            }
        ));
        view.column_view.connect_activate(glib::clone!(
            #[weak]
            view,
            move |_, _| view.show_details()
        ));
        scope.connect_selected_notify(glib::clone!(
            #[weak]
            view,
            move |dropdown| {
                let scope = Scope::from_index(dropdown.selected());
                view.context.settings.update(|s| s.scope = scope);
                view.rearrange();
                view.scroll_to_top();
            }
        ));
        tree_button.connect_toggled(glib::clone!(
            #[weak]
            view,
            move |button| view.set_tree(button.is_active())
        ));
        view
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn search_bar(&self) -> &gtk4::SearchBar {
        &self.search_bar
    }

    /// Whether a details dialog needs process data even while another
    /// page is visible.
    pub fn has_dialog(&self) -> bool {
        self.dialog.borrow().upgrade().is_some()
    }

    /// Take over a new list of processes.
    pub fn update(self: &Rc<Self>, processes: &[ProcessInfo], total_memory: u64) {
        self.total_memory.set(total_memory);
        {
            let mut rows = self.rows.borrow_mut();
            let first_time = rows.is_empty();
            let alive: HashMap<Pid, u64> =
                processes.iter().map(|p| (p.pid, p.start_ticks)).collect();
            let gone: Vec<Pid> = rows
                .iter()
                .filter(|(pid, row)| alive.get(pid) != Some(&row.with(|p| p.start_ticks)))
                .map(|(pid, _)| *pid)
                .collect();
            let gone: Vec<ProcessRow> = gone.iter().filter_map(|pid| rows.remove(pid)).collect();
            self.updating.set(true);
            for row in &gone {
                if self.selected.get() == Some(row.with(|p| p.pid)) {
                    self.selected.set(None);
                }
                self.take_out(&rows, row);
            }
            for info in processes {
                match rows.get(&info.pid) {
                    Some(row) => {
                        row.imp().info.replace(Some(info.clone()));
                        row.imp().fresh.set(false);
                    }
                    None => {
                        rows.insert(info.pid, ProcessRow::new(info.clone(), !first_time));
                    }
                }
            }
        }
        self.rearrange();

        let dialog = self.dialog.borrow().upgrade();
        if let Some(dialog) = dialog {
            dialog.update(processes.iter().find(|p| p.pid == dialog.pid()));
        }
    }

    /// Apply filter, tree structure and sort order to the current rows.
    fn rearrange(self: &Rc<Self>) {
        self.updating.set(true);
        let at_top = self.scroller.vadjustment().value() < 1.0;
        // Sort before inserting: the model merges new rows into the old
        // ones and relies on those being in order, but their values have
        // just changed.
        if let Some(sorter) = self.primary_sorter() {
            sorter.changed(gtk4::SorterChange::Different);
        }
        self.place_rows();
        self.restore_selection();
        self.updating.set(false);

        self.render_cells();
        self.update_summary();
        self.update_actions();
        // GTK keeps the first visible row in place, which would make the
        // view follow that process around instead of showing the top.
        if at_top {
            self.scroll_to_top();
        }
    }

    fn place_rows(&self) {
        let rows = self.rows.borrow();
        let settings = self.context.settings.get();
        let query = self.search_entry.text().trim().to_lowercase();
        let own_uid = nix::unistd::Uid::current().as_raw();
        let visible: HashSet<Pid> = rows
            .iter()
            .filter(|(_, row)| {
                row.with(|p| in_scope(p, settings.scope, own_uid) && matches_query(p, &query))
            })
            .map(|(pid, _)| *pid)
            .collect();
        drop(settings);

        let mut added: HashMap<Pid, Vec<ProcessRow>> = HashMap::new();
        for (pid, row) in rows.iter() {
            let wanted = visible.contains(pid).then(|| {
                if self.tree.get() {
                    visible_ancestor(&rows, &visible, *pid)
                } else {
                    ROOT
                }
            });
            if wanted == row.imp().container.get() {
                continue;
            }
            self.take_out(&rows, row);
            row.imp().container.set(wanted);
            if let Some(container) = wanted {
                added.entry(container).or_default().push(row.clone());
            }
        }
        for (container, new) in added {
            if let Some(store) = self.store_of(&rows, container) {
                store.extend_from_slice(&new);
            }
        }
        let page = if visible.is_empty() && !rows.is_empty() {
            "empty"
        } else {
            "list"
        };
        self.stack.set_visible_child_name(page);
    }

    fn store_of(&self, rows: &HashMap<Pid, ProcessRow>, container: Pid) -> Option<gio::ListStore> {
        if container == ROOT {
            Some(self.store.clone())
        } else {
            rows.get(&container).map(|row| row.children().clone())
        }
    }

    fn take_out(&self, rows: &HashMap<Pid, ProcessRow>, row: &ProcessRow) {
        let Some(container) = row.imp().container.take() else {
            return;
        };
        // The parent may be gone already, together with its store.
        if let Some(store) = self.store_of(rows, container) {
            if let Some(position) = store.find(row) {
                store.remove(position);
            }
        }
    }

    fn set_tree(self: &Rc<Self>, tree: bool) {
        if tree == self.tree.replace(tree) {
            return;
        }
        self.context.settings.update(|s| s.tree = tree);
        // The model asks for children only when a row is inserted.
        self.updating.set(true);
        self.store.remove_all();
        for row in self.rows.borrow().values() {
            row.imp().container.set(None);
            row.children().remove_all();
        }
        self.rearrange();
        self.scroll_to_top();
    }

    fn primary_sorter(&self) -> Option<&gtk4::CustomSorter> {
        let sorter = self
            .column_view
            .sorter()?
            .downcast::<gtk4::ColumnViewSorter>()
            .ok()?;
        let primary = sorter.primary_sort_column()?;
        self.columns
            .iter()
            .find(|(_, column, _)| *column == primary)
            .map(|(_, _, sorter)| sorter)
    }

    fn selected_row(&self) -> Option<ProcessRow> {
        row_of(&self.selection.selected_item()?)
    }

    fn selected_target(&self) -> Option<Target> {
        self.selected_row().map(|row| row.with(|p| Target::from(p)))
    }

    fn restore_selection(&self) {
        let current = self.selected_row().map(|r| r.with(|p| p.pid));
        let wanted = self.selected.get();
        if current == wanted {
            return;
        }
        let position = wanted.and_then(|pid| {
            (0..self.selection.n_items()).find(|&i| {
                self.selection
                    .item(i)
                    .and_then(|item| row_of(&item))
                    .is_some_and(|row| row.with(|p| p.pid) == pid)
            })
        });
        self.selection
            .set_selected(position.unwrap_or(gtk4::INVALID_LIST_POSITION));
        if position.is_none() {
            self.selected.set(None);
        }
    }

    fn scroll_to_top(&self) {
        if self.selection.n_items() > 0 {
            self.column_view
                .scroll_to(0, None, gtk4::ListScrollFlags::NONE, None);
        }
    }

    fn update_summary(&self) {
        let rows = self.rows.borrow();
        let running = rows
            .values()
            .filter(|r| r.with(|p| p.status == ProcessStatus::Running))
            .count();
        let shown = rows
            .values()
            .filter(|r| r.imp().container.get().is_some())
            .count();
        self.summary.set_label(&trf(
            "{} of {} processes · {} running",
            &[&shown, &rows.len(), &running],
        ));
    }

    fn render_cells(&self) {
        for cell in self.cells.borrow().values() {
            self.render(cell);
        }
    }

    fn render(&self, cell: &Cell_) {
        let threads = self.context.host.cpu_threads.max(1);
        let divisor = if self.context.settings.get().divide_cpu {
            threads as f32
        } else {
            1.0
        };
        cell.row.with(|p| {
            cell.label.set_label(&cell.column.text(p, divisor));
            if matches!(cell.column, Column::Cpu | Column::Memory) {
                let level = cell.column.level(p, threads, self.total_memory.get());
                for (i, class) in ["level-1", "level-2", "level-3"].iter().enumerate() {
                    set_class(&cell.label, class, level == i + 1);
                }
            }
            if let Some(name) = &cell.name {
                let tree = self.tree.get();
                name.expander.set_indent_for_depth(tree);
                name.expander
                    .set_hide_expander(!tree || cell.row.children().n_items() == 0);
                name.expander.set_indent_for_icon(tree);
                set_class(&cell.label, "fresh", cell.row.imp().fresh.get());
                set_class(&cell.label, "dim-label", p.is_kernel_thread);
                let tooltip = if p.cmdline.is_empty() {
                    &p.name
                } else {
                    &p.cmdline
                };
                // Some programs have command lines of many kilobytes.
                let short: String = tooltip.chars().take(300).collect();
                cell.label.set_tooltip_text(Some(&short));
            }
        });
    }

    /// Called when a cell starts to show a (different) row.
    fn bind(&self, item: &gtk4::ListItem, cell: Cell_) {
        if let Some(name) = &cell.name {
            let icon = cell.row.with(|p| self.context.icon_for(&p.name).cloned());
            match icon {
                Some(icon) => name.icon.set_from_gicon(&icon),
                None => name
                    .icon
                    .set_icon_name(Some("application-x-executable-symbolic")),
            }
            set_class(&name.icon, "dim-label", icon_is_generic(&name.icon));
        }
        self.render(&cell);
        self.cells.borrow_mut().insert(item.clone(), cell);
    }

    fn install_columns(self: &Rc<Self>) {
        // Right-click on the table header to choose columns.
        let group = gio::SimpleActionGroup::new();
        let menu = gio::Menu::new();
        let hidden = self.context.settings.get().hidden_columns.clone();
        for (column, view_column, _) in &self.columns {
            view_column.set_header_menu(Some(&menu));
            if *column == Column::Name {
                continue;
            }
            view_column.set_visible(!hidden.iter().any(|id| id == column.id()));
            group.add_action(&gio::PropertyAction::new(
                column.id(),
                view_column,
                "visible",
            ));
            menu.append(
                Some(column.title()),
                Some(&format!("columns.{}", column.id())),
            );
            view_column.connect_visible_notify(glib::clone!(
                #[weak(rename_to = view)]
                self,
                move |_| view.save_hidden_columns()
            ));
        }
        self.column_view
            .insert_action_group("columns", Some(&group));

        let (id, descending) = {
            let settings = self.context.settings.get();
            (settings.sort_column.clone(), settings.sort_descending)
        };
        let sorted_by = self
            .columns
            .iter()
            .find(|(column, _, _)| column.id() == id)
            .or(self.columns.first());
        if let Some((_, column, _)) = sorted_by {
            let order = if descending {
                gtk4::SortType::Descending
            } else {
                gtk4::SortType::Ascending
            };
            self.column_view.sort_by_column(Some(column), order);
        }
        if let Some(sorter) = self.column_view.sorter() {
            sorter.connect_changed(glib::clone!(
                #[weak(rename_to = view)]
                self,
                move |sorter, _| {
                    if !view.updating.get() {
                        view.save_sort_order(sorter);
                    }
                }
            ));
        }
    }

    fn save_hidden_columns(&self) {
        let hidden = self
            .columns
            .iter()
            .filter(|(_, column, _)| !column.is_visible())
            .map(|(column, _, _)| column.id().to_owned())
            .collect();
        self.context.settings.update(|s| s.hidden_columns = hidden);
    }

    fn save_sort_order(&self, sorter: &gtk4::Sorter) {
        let Some(sorter) = sorter.downcast_ref::<gtk4::ColumnViewSorter>() else {
            return;
        };
        let primary = sorter.primary_sort_column();
        let column = self
            .columns
            .iter()
            .find(|(_, c, _)| Some(c) == primary.as_ref());
        if let Some((column, _, _)) = column {
            let descending = sorter.primary_sort_order() == gtk4::SortType::Descending;
            self.context.settings.update(|s| {
                s.sort_column = column.id().into();
                s.sort_descending = descending;
            });
        }
    }

    fn install_actions(self: &Rc<Self>) {
        let add = |name: &str, run: fn(&Rc<Self>)| {
            let action = gio::SimpleAction::new(name, None);
            action.set_enabled(false);
            action.connect_activate(glib::clone!(
                #[weak(rename_to = view)]
                self,
                move |_, _| run(&view)
            ));
            self.actions.add_action(&action);
        };
        add("details", |v| v.show_details());
        add("end", |v| v.signal_selected(Signal::Terminate));
        add("kill", |v| v.signal_selected(Signal::Kill));
        add("stop", |v| v.signal_selected(Signal::Stop));
        add("continue", |v| v.signal_selected(Signal::Continue));
        add("copy-pid", |v| v.copy(|p| p.pid.to_string()));
        add("copy-command", |v| {
            v.copy(|p| {
                if p.cmdline.is_empty() {
                    p.name.to_string()
                } else {
                    p.cmdline.to_string()
                }
            })
        });
        let nice = gio::SimpleAction::new("nice", Some(glib::VariantTy::INT32));
        nice.set_enabled(false);
        nice.connect_activate(glib::clone!(
            #[weak(rename_to = view)]
            self,
            move |_, value| {
                let value = value.and_then(|v| v.get::<i32>());
                if let (Some(value), Some(target)) = (value, view.selected_target()) {
                    process_actions::set_nice(&view.context, target, value);
                }
            }
        ));
        self.actions.add_action(&nice);
        self.root.insert_action_group("proc", Some(&self.actions));
    }

    fn update_actions(&self) {
        let status = self.selected_row().map(|r| r.with(|p| p.status));
        for name in self.actions.list_actions() {
            let enabled = match name.as_str() {
                "stop" => status.is_some_and(|s| s != ProcessStatus::Stopped),
                "continue" => status == Some(ProcessStatus::Stopped),
                _ => status.is_some(),
            };
            if let Some(action) = self
                .actions
                .lookup_action(&name)
                .and_downcast::<gio::SimpleAction>()
            {
                action.set_enabled(enabled);
            }
        }
    }

    /// Limited to the table: Delete must keep its meaning in the search
    /// entry.
    fn install_shortcuts(&self) {
        let controller = gtk4::ShortcutController::new();
        for (keys, action) in [
            ("Delete", "proc.end"),
            ("<Shift>Delete", "proc.kill"),
            ("<Alt>Return", "proc.details"),
            ("<Control>c", "proc.copy-command"),
        ] {
            controller.add_shortcut(gtk4::Shortcut::new(
                gtk4::ShortcutTrigger::parse_string(keys),
                Some(gtk4::NamedAction::new(action)),
            ));
        }
        self.column_view.add_controller(controller);
    }

    fn signal_selected(&self, signal: Signal) {
        if let Some(target) = self.selected_target() {
            process_actions::signal(&self.context, &self.root, target, signal);
        }
    }

    fn copy(&self, text: impl Fn(&ProcessInfo) -> String) {
        if let Some(row) = self.selected_row() {
            self.root.clipboard().set_text(&row.with(text));
            self.context.toast(tr("Copied to clipboard"));
        }
    }

    fn show_details(&self) {
        let Some(row) = self.selected_row() else {
            return;
        };
        let dialog = row.with(|p| ProcessDialog::new(&self.context, p));
        self.dialog.replace(Rc::downgrade(&dialog));
        dialog.present(&self.root);
    }

    pub fn show_details_of(&self, pid: Pid) {
        self.selected.set(Some(pid));
        self.restore_selection();
        self.show_details();
    }

    /// Select the row under the pointer and open its menu.
    fn open_menu(&self, item: &gtk4::ListItem, widget: &gtk4::Widget, x: f64, y: f64) {
        self.selection.set_selected(item.position());
        let point = gtk4::graphene::Point::new(x as f32, y as f32);
        if let Some(point) = widget.compute_point(&self.root, &point) {
            self.context_menu.set_pointing_to(Some(&gdk::Rectangle::new(
                point.x() as i32,
                point.y() as i32,
                1,
                1,
            )));
            self.context_menu.popup();
        }
    }
}

fn icon_is_generic(icon: &gtk4::Image) -> bool {
    icon.icon_name().as_deref() == Some("application-x-executable-symbolic")
}

fn row_of(item: &glib::Object) -> Option<ProcessRow> {
    item.downcast_ref::<gtk4::TreeListRow>()?
        .item()
        .and_downcast()
}

fn in_scope(p: &ProcessInfo, scope: Scope, own_uid: u32) -> bool {
    match scope {
        Scope::All => true,
        Scope::Mine => p.uid == own_uid,
        Scope::Active => p.cpu_percent >= 0.1 || p.status == ProcessStatus::Running,
    }
}

fn matches_query(p: &ProcessInfo, query: &str) -> bool {
    query.is_empty()
        || p.name.to_lowercase().contains(query)
        || p.user.to_lowercase() == query
        || p.pid.to_string() == query
        || p.cmdline.to_lowercase().contains(query)
}

/// Closest ancestor that is not filtered out, or `ROOT`.
fn visible_ancestor(rows: &HashMap<Pid, ProcessRow>, visible: &HashSet<Pid>, pid: Pid) -> Pid {
    let mut current = pid;
    // Processes are not read atomically, so do not rely on the absence of
    // cycles.
    for _ in 0..64 {
        let Some(parent) = rows.get(&current).map(|r| r.with(|p| p.ppid)) else {
            break;
        };
        if visible.contains(&parent) {
            return parent;
        }
        current = parent;
    }
    ROOT
}

fn build_column(
    column: Column,
    cells: &Cells,
    view: &Weak<ProcessesView>,
) -> (gtk4::ColumnViewColumn, gtk4::CustomSorter) {
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(glib::clone!(
        #[strong]
        view,
        move |_, item| {
            let item = item.downcast_ref::<gtk4::ListItem>().expect("a list item");
            let child = build_cell(column);
            let click = gtk4::GestureClick::builder()
                .button(gdk::BUTTON_SECONDARY)
                .build();
            click.connect_pressed(glib::clone!(
                #[strong]
                view,
                #[weak]
                item,
                move |gesture, _, x, y| {
                    if let (Some(view), Some(widget)) = (view.upgrade(), gesture.widget()) {
                        gesture.set_state(gtk4::EventSequenceState::Claimed);
                        view.open_menu(&item, &widget, x, y);
                    }
                }
            ));
            child.add_controller(click);
            item.set_child(Some(&child));
        }
    ));
    factory.connect_bind(glib::clone!(
        #[strong]
        view,
        move |_, item| {
            let item = item.downcast_ref::<gtk4::ListItem>().expect("a list item");
            let (Some(view), Some(tree_row), Some(child)) = (
                view.upgrade(),
                item.item().and_downcast::<gtk4::TreeListRow>(),
                item.child(),
            ) else {
                return;
            };
            let Some(row) = tree_row.item().and_downcast::<ProcessRow>() else {
                return;
            };
            let (label, name) = match child.downcast::<gtk4::TreeExpander>() {
                Ok(expander) => {
                    expander.set_list_row(Some(&tree_row));
                    let content = expander.child().expect("set in build_cell()");
                    let icon = content.first_child().and_downcast().expect("an image");
                    let label = content.last_child().and_downcast().expect("a label");
                    (label, Some(NameCell { expander, icon }))
                }
                Err(label) => (label.downcast().expect("a label"), None),
            };
            view.bind(
                item,
                Cell_ {
                    column,
                    row,
                    label,
                    name,
                },
            );
        }
    ));
    factory.connect_unbind(glib::clone!(
        #[strong]
        cells,
        move |_, item| {
            let item = item.downcast_ref::<gtk4::ListItem>().expect("a list item");
            if let Some(cell) = cells.borrow_mut().remove(item) {
                // Otherwise a recycled cell would replay the animation.
                cell.label.remove_css_class("fresh");
                if let Some(name) = cell.name {
                    name.expander.set_list_row(None);
                }
            }
        }
    ));

    let sorter = gtk4::CustomSorter::new(move |a, b| {
        match (
            a.downcast_ref::<ProcessRow>(),
            b.downcast_ref::<ProcessRow>(),
        ) {
            (Some(a), Some(b)) => a.with(|a| b.with(|b| column.compare(a, b))).into(),
            _ => gtk4::Ordering::Equal,
        }
    });
    let view_column = gtk4::ColumnViewColumn::builder()
        .id(column.id())
        .title(column.title())
        .factory(&factory)
        .sorter(&sorter)
        .resizable(true)
        .expand(matches!(column, Column::Name | Column::Command))
        .build();
    (view_column, sorter)
}

fn build_cell(column: Column) -> gtk4::Widget {
    let label = gtk4::Label::new(None);
    if column.is_text() {
        label.set_xalign(0.0);
        label.set_ellipsize(pango::EllipsizeMode::End);
    } else {
        label.set_xalign(1.0);
        label.add_css_class("numeric");
        // Keeps columns from twitching as numbers change.
        label.set_width_chars(match column {
            Column::Memory | Column::Virtual => 9,
            Column::DiskRead | Column::DiskWrite => 10,
            _ => 6,
        });
    }
    label.add_css_class(if matches!(column, Column::Cpu | Column::Memory) {
        "usage"
    } else {
        "plain"
    });
    match column {
        Column::Name => {
            label.set_width_chars(16);
            label.set_hexpand(true);
            let icon = gtk4::Image::builder().pixel_size(16).build();
            let content = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
            content.append(&icon);
            content.append(&label);
            gtk4::TreeExpander::builder()
                .child(&content)
                .build()
                .upcast()
        }
        Column::Command => {
            label.set_width_chars(24);
            label.upcast()
        }
        Column::User => {
            label.set_max_width_chars(14);
            label.set_width_chars(8);
            label.upcast()
        }
        Column::Status => {
            label.set_width_chars(11);
            label.upcast()
        }
        _ => label.upcast(),
    }
}

fn context_menu_model() -> gio::Menu {
    let section = |entries: &[(&'static str, &str)]| {
        let menu = gio::Menu::new();
        for (label, action) in entries {
            menu.append(Some(tr(label)), Some(action));
        }
        menu
    };
    let priority = section(&[
        ("Very High", "proc.nice(-20)"),
        ("High", "proc.nice(-5)"),
        ("Normal", "proc.nice(0)"),
        ("Low", "proc.nice(5)"),
        ("Very Low", "proc.nice(19)"),
    ]);
    let manage = section(&[("Pause", "proc.stop"), ("Continue", "proc.continue")]);
    manage.append_submenu(Some(tr("Priority")), &priority);

    let menu = gio::Menu::new();
    menu.append_section(None, &section(&[("Details", "proc.details")]));
    menu.append_section(None, &manage);
    menu.append_section(
        None,
        &section(&[
            ("Copy PID", "proc.copy-pid"),
            ("Copy Command", "proc.copy-command"),
        ]),
    );
    menu.append_section(
        None,
        &section(&[("_End Process", "proc.end"), ("_Force Quit", "proc.kill")]),
    );
    menu
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: Pid, name: &str, cpu: f32) -> ProcessInfo {
        ProcessInfo {
            pid,
            ppid: 1,
            name: name.into(),
            cmdline: format!("/usr/bin/{name} --flag").into(),
            user: "ana".into(),
            uid: 1000,
            status: ProcessStatus::Sleeping,
            cpu_percent: cpu,
            memory_bytes: 1 << 20,
            virtual_bytes: 0,
            cpu_time_secs: 0,
            nice: 0,
            threads: 1,
            start_ticks: 0,
            disk_read: None,
            disk_write: Some(0.0),
            is_kernel_thread: false,
        }
    }

    #[test]
    fn search_covers_name_command_user_and_exact_pid() {
        let p = process(4242, "Firefox", 0.0);
        for query in ["", "fire", "--flag", "ana", "4242"] {
            assert!(matches_query(&p, query), "{query:?}");
        }
        assert!(!matches_query(&p, "42"), "PIDs match only as a whole");
    }

    #[test]
    fn scopes() {
        let p = process(5, "idle", 0.0);
        assert!(in_scope(&p, Scope::Mine, 1000));
        assert!(!in_scope(&p, Scope::Mine, 0));
        assert!(!in_scope(&p, Scope::Active, 1000));
    }

    #[test]
    fn sorting_is_total_and_breaks_ties_by_pid() {
        let (a, b) = (process(1, "Zed", 1.0), process(2, "alpha", 1.0));
        assert_eq!(Column::Cpu.compare(&a, &b), Ordering::Less);
        assert_eq!(Column::Name.compare(&a, &b), Ordering::Greater);
        assert_eq!(Column::DiskRead.compare(&a, &b), Ordering::Less);
    }

    /// Needs a display, for example
    /// `xvfb-run cargo test --lib -- --ignored`.
    #[test]
    #[ignore = "needs a display"]
    fn table_keeps_its_state_across_updates() {
        let config = std::env::temp_dir().join(format!("rsm-test-{}", std::process::id()));
        std::env::set_var("XDG_CONFIG_HOME", &config);
        adw::init().unwrap();
        let collector =
            crate::backend::Collector::spawn(std::time::Duration::from_secs(60), |_| {});
        let context = Rc::new(Context::new(
            crate::ui::settings::SettingsStore::load(),
            collector,
        ));
        let view = ProcessesView::new(&context);
        let listed = || -> Vec<(Pid, u32)> {
            (0..view.selection.n_items())
                .map(|i| {
                    let item = view.selection.item(i).unwrap();
                    let depth = item.downcast_ref::<gtk4::TreeListRow>().unwrap().depth();
                    (row_of(&item).unwrap().with(|p| p.pid), depth)
                })
                .collect()
        };
        let child = |pid, ppid, name, cpu| ProcessInfo {
            ppid,
            ..process(pid, name, cpu)
        };
        let mut list = vec![
            child(1, 0, "init", 1.0),
            child(2, 1, "shell", 5.0),
            child(3, 2, "editor", 9.0),
            child(4, 1, "daemon", 3.0),
        ];
        let show = |list: &[ProcessInfo]| view.update(list, 1 << 30);

        // Sorted by CPU usage, highest first.
        show(&list);
        assert_eq!(listed(), [(3, 0), (2, 0), (4, 0), (1, 0)]);

        // The selection follows the process when the order changes.
        view.selection.set_selected(2);
        assert_eq!(view.selected_target().unwrap().pid, 4);
        list[3].cpu_percent = 50.0;
        list.push(child(5, 1, "new", 60.0));
        show(&list);
        assert_eq!(listed()[..2], [(5, 0), (4, 0)]);
        assert_eq!(view.selected_target().unwrap().pid, 4);

        // Children are nested below their parents.
        view.set_tree(true);
        assert_eq!(listed(), [(1, 0), (5, 1), (4, 1), (2, 1), (3, 2)]);
        assert_eq!(view.selected_target().unwrap().pid, 4);

        // Without its parent, a process moves up to the next ancestor.
        list.retain(|p| p.pid != 2);
        list[1].ppid = 1;
        show(&list);
        assert_eq!(listed(), [(1, 0), (5, 1), (4, 1), (3, 1)]);

        // Searching hides everything else, including parents.
        view.search_entry.set_text("editor");
        view.rearrange();
        assert_eq!(listed(), [(3, 0)]);
        view.search_entry.set_text("");
        view.rearrange();
        assert_eq!(listed().len(), 4);

        // A reused PID is a different process: no stale selection.
        view.set_tree(false);
        view.selection.set_selected(0);
        assert_eq!(view.selected_target().unwrap().pid, 5);
        list.last_mut().unwrap().start_ticks = 99;
        show(&list);
        assert_eq!(listed().len(), 4);
        assert!(view.selected_target().is_none());

        ending_a_process_asks_first(&view);
        std::fs::remove_dir_all(config).unwrap();
    }

    /// Part of the test above, as GTK is tied to a single thread.
    fn ending_a_process_asks_first(view: &Rc<ProcessesView>) {
        use libadwaita::prelude::*;
        use std::os::unix::process::ExitStatusExt;

        let window = adw::Window::builder().content(view.widget()).build();
        window.present();
        let settle = || {
            let end = std::time::Instant::now() + std::time::Duration::from_millis(300);
            while std::time::Instant::now() < end {
                glib::MainContext::default().iteration(false);
            }
        };
        let mut victim = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let pid = victim.id() as Pid;
        let mut sampler = crate::backend::process::ProcessSampler::new();
        view.update(&sampler.sample(), 1 << 30);
        view.selected.set(Some(pid));
        view.restore_selection();
        view.update_actions();
        let answer = |response: &str| {
            WidgetExt::activate_action(view.widget(), "proc.end", None).unwrap();
            settle();
            let dialog = window.visible_dialog().expect("a confirmation dialog");
            let detail = glib::Quark::from_str(response);
            dialog.emit_by_name_with_details::<()>("response", detail, &[&response]);
            dialog.force_close();
            settle();
        };

        answer("cancel");
        assert!(victim.try_wait().unwrap().is_none(), "cancel must not kill");
        answer("confirm");
        let status = victim.try_wait().unwrap();
        victim.kill().ok();
        victim.wait().unwrap();
        assert_eq!(status.and_then(|s| s.signal()), Some(15));
        window.close();
    }

    #[test]
    fn unreadable_and_idle_disk_rates_look_different() {
        let p = process(1, "a", 0.0);
        assert_eq!(Column::DiskRead.text(&p, 1.0), "—");
        assert_eq!(Column::DiskWrite.text(&p, 1.0), "");
    }
}
