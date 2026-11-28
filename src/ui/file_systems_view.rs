// rust-system-monitor - src/ui/file_systems_view.rs
// File Systems tab.
// SPDX-License-Identifier: GPL-2.0-or-later

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{
    Box as GtkBox, ColumnView, ColumnViewColumn, Label, ListItem, SignalListItemFactory,
    SingleSelection,
};

use crate::backend::disk::FileSystemInfo;
use crate::backend::Snapshot;

/// GObject wrapper around `FileSystemInfo` so we can bind it to a
/// `ColumnView`.
mod imp {
    use super::*;
    use gtk4::glib::ParamSpec;
    use std::cell::OnceCell;

    #[derive(Debug, Default)]
    pub struct FsRow {
        pub info: OnceCell<FileSystemInfo>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FsRow {
        const NAME: &'static str = "RsmFsRow";
        type Type = super::FsRow;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for FsRow {
        fn properties() -> &'static [ParamSpec] {
            use once_cell::sync::Lazy;
            static PROPERTIES: Lazy<Vec<ParamSpec>> = Lazy::new(|| {
                use glib::ParamSpecFloat as Psf;
                use glib::ParamSpecString as Ps;
                use glib::ParamSpecUInt64 as Pu64;
                vec![
                    Ps::builder("device").read_only().build(),
                    Ps::builder("mount-point").read_only().build(),
                    Ps::builder("fs-type").read_only().build(),
                    Pu64::builder("total").read_only().build(),
                    Pu64::builder("used").read_only().build(),
                    Pu64::builder("available").read_only().build(),
                    Psf::builder("used-percent").read_only().build(),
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
                "device" => info.device.to_value(),
                "mount-point" => info.mount_point.to_value(),
                "fs-type" => info.fs_type.to_value(),
                "total" => info.total_bytes.to_value(),
                "used" => info.used_bytes.to_value(),
                "available" => info.available_bytes.to_value(),
                "used-percent" => info.used_percent().to_value(),
                _ => glib::Value::from_type(pspec.value_type()),
            }
        }
    }
}

glib::wrapper! {
    pub struct FsRow(ObjectSubclass<imp::FsRow>);
}

impl FsRow {
    pub fn new(info: FileSystemInfo) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().info.set(info).expect("FsRow::set once");
        // Same rationale as ProcessRow: skipping notify because the
        // ColumnView reads the property lazily through
        // `ObjectImpl::property()`.
        obj
    }
}

pub struct FilesystemsView {
    root: GtkBox,
    store: gio::ListStore,
    items: Rc<RefCell<Vec<FsRow>>>,
}

impl FilesystemsView {
    pub fn new() -> Rc<Self> {
        let store = gio::ListStore::new::<FsRow>();
        let selection = SingleSelection::new(Some(store.clone()));
        let column_view = ColumnView::builder()
            .model(&selection)
            .show_row_separators(false)
            .build();

        let device_col = make_text_column("Device", "device");
        let mount_col = make_text_column("Mount Point", "mount-point");
        let type_col = make_text_column("Type", "fs-type");
        let total_col = make_size_column("Total", "total");
        let used_col = make_size_column("Used", "used");
        let avail_col = make_size_column("Available", "available");
        let pct_col = make_percent_column("Used %", "used-percent");

        for col in [
            device_col, mount_col, type_col, total_col, used_col, avail_col, pct_col,
        ] {
            column_view.append_column(&col);
        }

        let scrolled = gtk4::ScrolledWindow::builder()
            .child(&column_view)
            .hexpand(true)
            .vexpand(true)
            .build();
        let root = GtkBox::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(0)
            .build();
        root.append(&scrolled);

        Rc::new(Self {
            root,
            store,
            items: Rc::new(RefCell::new(Vec::new())),
        })
    }

    pub fn widget(&self) -> &GtkBox {
        &self.root
    }

    pub fn apply_snapshot(&self, snap: &Snapshot) {
        let mut rows = self.items.borrow_mut();
        rows.clear();
        rows.extend(snap.filesystems.iter().cloned().map(FsRow::new));
        let len = self.store.n_items();
        if len > 0 {
            self.store.splice(0, len, &rows);
        } else {
            self.store.extend_from_slice(&rows);
        }
    }
}

fn make_text_column(title: &str, prop: &str) -> ColumnViewColumn {
    // `prop` must be captured by the 'static closure below; convert
    // the borrowed string into an owned one first.
    let prop = prop.to_string();
    let factory = SignalListItemFactory::new();
    factory.connect_setup(|_, list_item| {
        let list_item = list_item.downcast_ref::<ListItem>().unwrap();
        let label = Label::builder().xalign(0.0).build();
        list_item.set_child(Some(&label));
    });
    factory.connect_bind(move |_, list_item| {
        let list_item = list_item.downcast_ref::<ListItem>().unwrap();
        let label = list_item
            .child()
            .and_then(|c| c.downcast::<Label>().ok())
            .unwrap();
        let item = list_item.item().unwrap();
        let row = item.downcast_ref::<FsRow>().unwrap();
        let value = match prop.as_str() {
            "device" => &row.imp().info.get().unwrap().device,
            "mount-point" => &row.imp().info.get().unwrap().mount_point,
            "fs-type" => &row.imp().info.get().unwrap().fs_type,
            _ => "",
        };
        label.set_label(value);
    });

    ColumnViewColumn::builder()
        .title(title)
        .factory(&factory)
        .resizable(true)
        .expand(true)
        .build()
}

fn make_size_column(title: &str, prop: &str) -> ColumnViewColumn {
    let prop = prop.to_string();
    let factory = SignalListItemFactory::new();
    factory.connect_setup(|_, list_item| {
        let list_item = list_item.downcast_ref::<ListItem>().unwrap();
        let label = Label::builder()
            .xalign(1.0)
            .css_classes(["numeric"])
            .build();
        list_item.set_child(Some(&label));
    });
    factory.connect_bind(move |_, list_item| {
        let list_item = list_item.downcast_ref::<ListItem>().unwrap();
        let label = list_item
            .child()
            .and_then(|c| c.downcast::<Label>().ok())
            .unwrap();
        let item = list_item.item().unwrap();
        let row = item.downcast_ref::<FsRow>().unwrap();
        let info = row.imp().info.get().unwrap();
        let bytes = match prop.as_str() {
            "total" => info.total_bytes,
            "used" => info.used_bytes,
            "available" => info.available_bytes,
            _ => 0,
        };
        label.set_label(&crate::ui::processes_view::format_size(bytes));
    });

    ColumnViewColumn::builder()
        .title(title)
        .factory(&factory)
        .resizable(true)
        .build()
}

fn make_percent_column(title: &str, prop: &str) -> ColumnViewColumn {
    let prop = prop.to_string();
    let factory = SignalListItemFactory::new();
    factory.connect_setup(|_, list_item| {
        let list_item = list_item.downcast_ref::<ListItem>().unwrap();
        let label = Label::builder()
            .xalign(1.0)
            .css_classes(["numeric"])
            .build();
        list_item.set_child(Some(&label));
    });
    factory.connect_bind(move |_, list_item| {
        let list_item = list_item.downcast_ref::<ListItem>().unwrap();
        let label = list_item
            .child()
            .and_then(|c| c.downcast::<Label>().ok())
            .unwrap();
        let item = list_item.item().unwrap();
        let row = item.downcast_ref::<FsRow>().unwrap();
        let info = row.imp().info.get().unwrap();
        let pct = match prop.as_str() {
            "used-percent" => info.used_percent(),
            _ => 0.0,
        };
        label.set_label(&format!("{:.1}%", pct));
    });

    ColumnViewColumn::builder()
        .title(title)
        .factory(&factory)
        .resizable(true)
        .build()
}
