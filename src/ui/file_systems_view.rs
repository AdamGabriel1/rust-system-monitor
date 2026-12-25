// rust-system-monitor - src/ui/file_systems_view.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Mounted file systems and how full they are.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gio, glib, pango};
use libadwaita as adw;

use crate::backend::disk::FileSystemInfo;
use crate::format;
use crate::i18n::{tr, trf};
use crate::ui::context::Context;
use crate::ui::meter::Meter;

struct Row {
    /// Identifies the row between updates.
    key: (String, String),
    root: adw::PreferencesRow,
    meter: Meter,
    percent: gtk4::Label,
    usage: gtk4::Label,
}

pub struct FileSystemsView {
    context: Rc<Context>,
    root: gtk4::Stack,
    list: gtk4::ListBox,
    rows: RefCell<Vec<Row>>,
}

impl FileSystemsView {
    pub fn new(context: &Rc<Context>) -> Self {
        let list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .css_classes(["boxed-list"])
            .valign(gtk4::Align::Start)
            .build();
        let clamp = adw::Clamp::builder()
            .maximum_size(860)
            .margin_top(18)
            .margin_bottom(18)
            .margin_start(12)
            .margin_end(12)
            .child(&list)
            .build();
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&clamp)
            .build();
        let empty = adw::StatusPage::builder()
            .icon_name("drive-harddisk-symbolic")
            .title(tr("No File Systems"))
            .build();
        let root = gtk4::Stack::new();
        root.add_named(&empty, Some("empty"));
        root.add_named(&scroller, Some("list"));
        Self {
            context: Rc::clone(context),
            root,
            list,
            rows: RefCell::default(),
        }
    }

    pub fn widget(&self) -> &gtk4::Stack {
        &self.root
    }

    pub fn update(&self, filesystems: &[FileSystemInfo]) {
        let mut rows = self.rows.borrow_mut();
        let same = rows.len() == filesystems.len()
            && rows
                .iter()
                .zip(filesystems)
                .all(|(row, fs)| row.key.0 == fs.device && row.key.1 == fs.mount_point);
        if !same {
            self.list.remove_all();
            *rows = filesystems.iter().map(|fs| self.build_row(fs)).collect();
            for row in rows.iter() {
                self.list.append(&row.root);
            }
            self.root
                .set_visible_child_name(if rows.is_empty() { "empty" } else { "list" });
        }
        for (row, fs) in rows.iter().zip(filesystems) {
            let used = fs.used_fraction();
            row.meter.set_value(used, 0.8, 0.92);
            row.percent.set_label(&format::percent(used));
            row.usage.set_label(&trf(
                "{} used · {} free · {} total",
                &[
                    &format::size(fs.used_bytes),
                    &format::size(fs.available_bytes),
                    &format::size(fs.total_bytes),
                ],
            ));
        }
    }

    fn build_row(&self, fs: &FileSystemInfo) -> Row {
        let icon = gtk4::Image::builder()
            .icon_name(if fs.is_network {
                "folder-remote-symbolic"
            } else if fs.is_removable {
                "media-removable-symbolic"
            } else {
                "drive-harddisk-symbolic"
            })
            .valign(gtk4::Align::Center)
            .css_classes(["fs-icon"])
            .build();
        let title = gtk4::Label::builder()
            .label(&fs.mount_point)
            .css_classes(["heading"])
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::Middle)
            .build();
        let percent = gtk4::Label::builder()
            .css_classes(["heading", "numeric"])
            .build();
        let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        top.append(&title);
        top.append(&percent);

        let mut description = format!("{} · {}", fs.device, fs.fs_type);
        if !fs.also_mounted_at.is_empty() {
            description += " · ";
            description += &trf("also at {}", &[&fs.also_mounted_at.join(", ")]);
        }
        let caption = |text: &str| {
            gtk4::Label::builder()
                .label(text)
                .tooltip_text(text)
                .css_classes(["caption", "dim-label", "numeric"])
                .xalign(0.0)
                .ellipsize(pango::EllipsizeMode::End)
                .build()
        };
        let usage = caption("");
        usage.set_tooltip_text(None);
        let meter = Meter::new();
        let middle = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(5)
            .hexpand(true)
            .build();
        middle.append(&top);
        middle.append(&meter);
        middle.append(&usage);
        middle.append(&caption(&description));

        let open = gtk4::Button::builder()
            .icon_name("folder-open-symbolic")
            .tooltip_text(tr("Open in Files"))
            .valign(gtk4::Align::Center)
            .css_classes(["flat"])
            .build();
        let context = Rc::downgrade(&self.context);
        let folder = gio::File::for_path(&fs.mount_point);
        open.connect_clicked(move |button| {
            let window = button.root().and_downcast::<gtk4::Window>();
            let context = context.clone();
            gtk4::FileLauncher::new(Some(&folder)).launch(
                window.as_ref(),
                gio::Cancellable::NONE,
                move |result| {
                    if let (Err(error), Some(context)) = (result, context.upgrade()) {
                        if !error.matches(gtk4::DialogError::Dismissed) {
                            context.toast(error.message());
                        }
                    }
                },
            );
        });

        let content = gtk4::Box::builder()
            .spacing(14)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(14)
            .margin_end(10)
            .build();
        content.append(&icon);
        content.append(&middle);
        content.append(&open);
        let root = adw::PreferencesRow::builder()
            .title(glib::markup_escape_text(&fs.mount_point))
            .activatable(false)
            .child(&content)
            .build();
        Row {
            key: (fs.device.clone(), fs.mount_point.clone()),
            root,
            meter,
            percent,
            usage,
        }
    }
}
