// rust-system-monitor - src/ui/preferences.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Preferences dialog. Every change applies immediately.

use std::rc::Rc;

use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::i18n::{tr, trf};
use crate::ui::context::Context;
use crate::ui::settings::{Choice, Settings, Theme};

const INTERVALS_MS: [u32; 6] = [500, 1000, 2000, 3000, 5000, 10_000];
const GRAPH_SAMPLES: [u32; 5] = [30, 60, 120, 300, 600];

pub fn show(context: &Rc<Context>, parent: &impl IsA<gtk4::Widget>) {
    let settings = context.settings.get().clone();

    let updates = adw::PreferencesGroup::builder()
        .title(tr("Updates"))
        .build();
    updates.add(&number_row(
        context,
        ("Update Interval", "Longer intervals use less power"),
        &INTERVALS_MS,
        settings.interval_ms,
        |ms| trf("{} s", &[&(ms as f64 / 1000.0)]),
        |s, value| s.interval_ms = value,
    ));
    updates.add(&number_row(
        context,
        ("Graph Length", "Number of measurements visible at once"),
        &GRAPH_SAMPLES,
        settings.graph_samples,
        |n| n.to_string(),
        |s, value| s.graph_samples = value,
    ));

    let appearance = adw::PreferencesGroup::builder()
        .title(tr("Appearance"))
        .build();
    let labels: Vec<&str> = Theme::ALL.iter().map(|c| tr(c.2)).collect();
    appearance.add(&combo_row(
        context,
        ("Style", ""),
        &labels,
        settings.theme.index(),
        |s, index| s.theme = Theme::from_index(index),
    ));
    appearance.add(&switch_row(
        context,
        ("Animations", "Turn off to reduce motion and CPU usage"),
        settings.animations,
        |s, on| s.animations = on,
    ));

    let units = adw::PreferencesGroup::builder().title(tr("Units")).build();
    units.add(&switch_row(
        context,
        ("Network Speed in Bits", ""),
        settings.network_in_bits,
        |s, on| s.network_in_bits = on,
    ));
    units.add(&switch_row(
        context,
        (
            "Divide Process CPU Usage by Core Count",
            "100% then means the whole processor instead of one core",
        ),
        settings.divide_cpu,
        |s, on| s.divide_cpu = on,
    ));

    let page = adw::PreferencesPage::new();
    page.add(&updates);
    page.add(&appearance);
    page.add(&units);
    let dialog = adw::PreferencesDialog::builder()
        .title(tr("Preferences"))
        .build();
    dialog.add(&page);
    dialog.present(Some(parent));
}

type Text = (&'static str, &'static str);

fn switch_row(
    context: &Rc<Context>,
    (title, subtitle): Text,
    active: bool,
    apply: fn(&mut Settings, bool),
) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .title(tr(title))
        .subtitle(tr(subtitle))
        .active(active)
        .build();
    let context = Rc::clone(context);
    row.connect_active_notify(move |row| {
        context.settings.update(|s| apply(s, row.is_active()));
    });
    row
}

fn combo_row(
    context: &Rc<Context>,
    (title, subtitle): Text,
    labels: &[&str],
    selected: u32,
    apply: impl Fn(&mut Settings, u32) + 'static,
) -> adw::ComboRow {
    let row = adw::ComboRow::builder()
        .title(tr(title))
        .subtitle(tr(subtitle))
        .model(&gtk4::StringList::new(labels))
        .selected(selected)
        .build();
    let context = Rc::clone(context);
    row.connect_selected_notify(move |row| {
        context.settings.update(|s| apply(s, row.selected()));
    });
    row
}

fn number_row(
    context: &Rc<Context>,
    text: Text,
    values: &'static [u32],
    current: u32,
    label: fn(u32) -> String,
    apply: fn(&mut Settings, u32),
) -> adw::ComboRow {
    let labels: Vec<String> = values.iter().map(|v| label(*v)).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    // A hand-edited value shows as the closest preset.
    let selected = (0..values.len())
        .min_by_key(|&i| values[i].abs_diff(current))
        .unwrap_or(0);
    combo_row(context, text, &labels, selected as u32, move |s, index| {
        if let Some(&value) = values.get(index as usize) {
            apply(s, value);
        }
    })
}
