// rust-system-monitor - src/backend/host.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Facts about the machine that do not change while the app runs.

use std::collections::HashSet;
use std::fs;

#[derive(Debug, Clone, Default)]
pub struct HostInfo {
    pub hostname: String,
    pub os: String,
    pub kernel: String,
    pub architecture: &'static str,
    pub model: Option<String>,
    pub cpu_model: String,
    pub cpu_threads: usize,
    pub cpu_cores: usize,
    pub desktop: Option<String>,
    pub session: Option<String>,
}

impl HostInfo {
    pub fn read() -> Self {
        let cpuinfo = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        let (cpu_model, cpu_threads, cpu_cores) = parse_cpuinfo(&cpuinfo);
        let os_release = fs::read_to_string("/etc/os-release").unwrap_or_default();
        Self {
            hostname: super::read_text("/proc/sys/kernel/hostname").unwrap_or_default(),
            os: os_name(&os_release),
            kernel: super::read_text("/proc/sys/kernel/osrelease").unwrap_or_default(),
            architecture: std::env::consts::ARCH,
            model: hardware_model(),
            cpu_model,
            cpu_threads,
            cpu_cores,
            desktop: env("XDG_CURRENT_DESKTOP"),
            session: env("XDG_SESSION_TYPE"),
        }
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn hardware_model() -> Option<String> {
    let dmi = |file: &str| {
        super::read_text(format!("/sys/class/dmi/id/{file}")).filter(|v| {
            // Placeholders that board vendors forget to fill in.
            let v = v.to_ascii_lowercase();
            !v.contains("o.e.m")
                && !v.contains("system manufacturer")
                && !v.contains("default string")
        })
    };
    match (dmi("sys_vendor"), dmi("product_name")) {
        (Some(vendor), Some(product)) if !product.starts_with(&vendor) => {
            Some(format!("{vendor} {product}"))
        }
        (vendor, product) => product.or(vendor),
    }
}

fn os_name(os_release: &str) -> String {
    let field = |key: &str| {
        os_release
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .map(|v| v.trim_matches(|c| c == '"' || c == '\'').to_owned())
    };
    field("PRETTY_NAME")
        .or_else(|| field("NAME"))
        .unwrap_or_else(|| "Linux".into())
}

/// `(model, threads, physical cores)`
fn parse_cpuinfo(text: &str) -> (String, usize, usize) {
    let mut model = String::new();
    let mut threads = 0;
    let mut package = "0";
    let mut cores = HashSet::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "processor" => threads += 1,
            "model name" | "Model" if model.is_empty() => {
                model = value.split_whitespace().collect::<Vec<_>>().join(" ");
            }
            "physical id" => package = value,
            "core id" => {
                cores.insert((package.to_owned(), value.to_owned()));
            }
            _ => {}
        }
    }
    // ARM kernels do not list core ids.
    let cores = if cores.is_empty() {
        threads
    } else {
        cores.len()
    };
    (model, threads, cores)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpuinfo_counts_threads_and_cores() {
        let text = "\
processor : 0\nmodel name : Fast  CPU\nphysical id : 0\ncore id : 0\n
processor : 1\nmodel name : Fast  CPU\nphysical id : 0\ncore id : 0\n
processor : 2\nmodel name : Fast  CPU\nphysical id : 0\ncore id : 1\n";
        assert_eq!(parse_cpuinfo(text), ("Fast CPU".into(), 3, 2));
    }

    #[test]
    fn os_name_prefers_the_pretty_name() {
        assert_eq!(
            os_name("NAME=Foo\nPRETTY_NAME=\"Foo Linux 1\"\n"),
            "Foo Linux 1"
        );
        assert_eq!(os_name(""), "Linux");
    }
}
