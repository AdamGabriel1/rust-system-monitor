// rust-system-monitor - src/ui/settings.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! User preferences, stored as a key file in `$XDG_CONFIG_HOME`.

use std::cell::{Ref, RefCell};
use std::path::PathBuf;

use gtk4::glib::{self, KeyFile, KeyFileFlags};

use crate::config::{DEFAULT_SAMPLE_INTERVAL, HISTORY_CAPACITY, MIN_SAMPLE_INTERVAL};

const GROUP: &str = "Settings";

/// A setting with a fixed set of values, each with a stable name for the
/// key file and an English label for the UI.
pub trait Choice: Copy + PartialEq + 'static {
    const ALL: &'static [(Self, &'static str, &'static str)];

    fn index(self) -> u32 {
        Self::ALL.iter().position(|c| c.0 == self).unwrap_or(0) as u32
    }

    fn from_index(index: u32) -> Self {
        Self::ALL[(index as usize).min(Self::ALL.len() - 1)].0
    }

    fn name(self) -> &'static str {
        Self::ALL[self.index() as usize].1
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|c| c.1 == name).map(|c| c.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Theme {
    System,
    Light,
    Dark,
}

impl Choice for Theme {
    const ALL: &'static [(Self, &'static str, &'static str)] = &[
        (Self::System, "system", "Follow System"),
        (Self::Light, "light", "Light"),
        (Self::Dark, "dark", "Dark"),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scope {
    All,
    Mine,
    Active,
}

impl Choice for Scope {
    const ALL: &'static [(Self, &'static str, &'static str)] = &[
        (Self::All, "all", "All"),
        (Self::Mine, "mine", "Mine"),
        (Self::Active, "active", "Active"),
    ];
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub interval_ms: u32,
    /// Number of samples visible in the graphs.
    pub graph_samples: u32,
    pub animations: bool,
    pub theme: Theme,
    pub network_in_bits: bool,
    /// Show process CPU usage as a share of the whole machine.
    pub divide_cpu: bool,
    pub tree: bool,
    pub scope: Scope,
    pub hidden_columns: Vec<String>,
    pub sort_column: String,
    pub sort_descending: bool,
    pub page: String,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            interval_ms: DEFAULT_SAMPLE_INTERVAL.as_millis() as u32,
            graph_samples: 60,
            animations: true,
            theme: Theme::System,
            network_in_bits: false,
            divide_cpu: false,
            tree: false,
            scope: Scope::All,
            hidden_columns: ["virtual", "time", "nice", "command"]
                .map(String::from)
                .into(),
            sort_column: "cpu".into(),
            sort_descending: true,
            page: "processes".into(),
            width: 980,
            height: 680,
            maximized: false,
        }
    }
}

impl Settings {
    /// Missing or invalid entries fall back to their defaults.
    fn from_key_file(file: &KeyFile) -> Self {
        let default = Self::default();
        let int = |key: &str, min: i32, max: i32| {
            file.integer(GROUP, key).ok().map(|v| v.clamp(min, max))
        };
        let boolean = |key: &str, fallback| file.boolean(GROUP, key).unwrap_or(fallback);
        let text = |key: &str| file.string(GROUP, key).ok().map(String::from);
        Self {
            interval_ms: int(
                "interval-ms",
                MIN_SAMPLE_INTERVAL.as_millis() as i32,
                60_000,
            )
            .map_or(default.interval_ms, |v| v as u32),
            graph_samples: int("graph-samples", 30, HISTORY_CAPACITY as i32)
                .map_or(default.graph_samples, |v| v as u32),
            animations: boolean("animations", default.animations),
            theme: text("theme")
                .and_then(|t| Theme::from_name(&t))
                .unwrap_or(default.theme),
            network_in_bits: boolean("network-in-bits", default.network_in_bits),
            divide_cpu: boolean("divide-cpu", default.divide_cpu),
            tree: boolean("tree", default.tree),
            scope: text("scope")
                .and_then(|t| Scope::from_name(&t))
                .unwrap_or(default.scope),
            hidden_columns: text("hidden-columns").map_or(default.hidden_columns, |t| {
                t.split(',')
                    .filter(|c| !c.is_empty())
                    .map(String::from)
                    .collect()
            }),
            sort_column: text("sort-column").unwrap_or(default.sort_column),
            sort_descending: boolean("sort-descending", default.sort_descending),
            page: text("page").unwrap_or(default.page),
            width: int("width", 360, 10_000).unwrap_or(default.width),
            height: int("height", 300, 10_000).unwrap_or(default.height),
            maximized: boolean("maximized", default.maximized),
        }
    }

    fn to_key_file(&self) -> KeyFile {
        let file = KeyFile::new();
        file.set_integer(GROUP, "interval-ms", self.interval_ms as i32);
        file.set_integer(GROUP, "graph-samples", self.graph_samples as i32);
        file.set_boolean(GROUP, "animations", self.animations);
        file.set_string(GROUP, "theme", self.theme.name());
        file.set_boolean(GROUP, "network-in-bits", self.network_in_bits);
        file.set_boolean(GROUP, "divide-cpu", self.divide_cpu);
        file.set_boolean(GROUP, "tree", self.tree);
        file.set_string(GROUP, "scope", self.scope.name());
        file.set_string(GROUP, "hidden-columns", &self.hidden_columns.join(","));
        file.set_string(GROUP, "sort-column", &self.sort_column);
        file.set_boolean(GROUP, "sort-descending", self.sort_descending);
        file.set_string(GROUP, "page", &self.page);
        file.set_integer(GROUP, "width", self.width);
        file.set_integer(GROUP, "height", self.height);
        file.set_boolean(GROUP, "maximized", self.maximized);
        file
    }
}

type Listener = Box<dyn Fn(&Settings)>;

pub struct SettingsStore {
    path: PathBuf,
    data: RefCell<Settings>,
    listeners: RefCell<Vec<Listener>>,
}

impl SettingsStore {
    pub fn load() -> Self {
        let path = glib::user_config_dir()
            .join("rust-system-monitor")
            .join("settings.ini");
        let file = KeyFile::new();
        // A missing file is the normal case on first start.
        let data = match file.load_from_file(&path, KeyFileFlags::NONE) {
            Ok(()) => Settings::from_key_file(&file),
            Err(_) => Settings::default(),
        };
        Self {
            path,
            data: RefCell::new(data),
            listeners: RefCell::default(),
        }
    }

    pub fn get(&self) -> Ref<'_, Settings> {
        self.data.borrow()
    }

    /// Change settings; saves and notifies if anything is different.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) {
        let mut new = self.data.borrow().clone();
        change(&mut new);
        if new == *self.data.borrow() {
            return;
        }
        self.data.replace(new.clone());
        self.save(&new);
        for listener in self.listeners.borrow().iter() {
            listener(&new);
        }
    }

    /// Call `listener` now and after every change.
    pub fn observe(&self, listener: impl Fn(&Settings) + 'static) {
        let current = self.data.borrow().clone();
        listener(&current);
        self.listeners.borrow_mut().push(Box::new(listener));
    }

    fn save(&self, settings: &Settings) {
        let result = std::fs::create_dir_all(self.path.parent().expect("path has a parent"))
            .and_then(|()| std::fs::write(&self.path, settings.to_key_file().to_data().as_str()));
        if let Err(error) = result {
            eprintln!("rust-system-monitor: could not save settings: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_round_trip() {
        let settings = Settings {
            interval_ms: 2000,
            theme: Theme::Dark,
            scope: Scope::Mine,
            tree: true,
            hidden_columns: vec!["user".into(), "pid".into()],
            sort_column: "memory".into(),
            ..Settings::default()
        };
        assert_eq!(Settings::from_key_file(&settings.to_key_file()), settings);
    }

    #[test]
    fn invalid_values_are_replaced() {
        let file = KeyFile::new();
        file.set_string(GROUP, "theme", "neon");
        file.set_integer(GROUP, "interval-ms", 1);
        file.set_string(GROUP, "tree", "maybe");
        let settings = Settings::from_key_file(&file);
        assert_eq!(settings.theme, Theme::System);
        assert_eq!(settings.interval_ms, 250);
        assert!(!settings.tree);
    }
}
