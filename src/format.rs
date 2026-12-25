// rust-system-monitor - src/format.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Human-readable formatting of quantities.

use crate::i18n::tr;

/// Byte count in IEC units.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    // 1023.95 is where one decimal place would round up to "1024.0".
    while value >= 1023.95 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Throughput; `bits` selects decimal bits per second instead of bytes.
pub fn rate(bytes_per_sec: f64, bits: bool) -> String {
    if !bits {
        return format!("{}/s", size(bytes_per_sec.max(0.0).round() as u64));
    }
    const UNITS: [&str; 5] = ["bit/s", "kbit/s", "Mbit/s", "Gbit/s", "Tbit/s"];
    let mut value = bytes_per_sec.max(0.0) * 8.0;
    let mut unit = 0;
    while value >= 999.95 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value:.0} {}", UNITS[0])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn percent(fraction: f64) -> String {
    format!("{:.0}%", fraction * 100.0)
}

/// Accumulated CPU time as `m:ss` or `h:mm:ss`.
pub fn cpu_time(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Elapsed wall time, two most significant units.
pub fn duration(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60);
    let (first, second) = if d > 0 {
        ((d, tr("d")), (h, "h"))
    } else if h > 0 {
        ((h, "h"), (m, "min"))
    } else {
        ((m, "min"), (secs % 60, "s"))
    };
    match (first.0, second.0) {
        (0, n) => format!("{n} {}", second.1),
        (n, 0) => format!("{n} {}", first.1),
        (n, rest) => format!("{n} {} {rest} {}", first.1, second.1),
    }
}

/// Smallest "round" value that is >= `value`, for graph axes. Rounds in
/// powers of two so that byte axes read 64 KiB, 128 KiB, ...
pub fn nice_ceiling(value: f64, floor: f64) -> f64 {
    let mut top = floor.max(1.0);
    while top < value {
        top *= 2.0;
    }
    top
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(1023), "1023 B");
        assert_eq!(size(1024), "1.0 KiB");
        assert_eq!(size(1536 * 1024), "1.5 MiB");
        assert_eq!(
            size(1024 * 1024 - 1),
            "1.0 MiB",
            "must not print 1024.0 KiB"
        );
    }

    #[test]
    fn rates() {
        assert_eq!(rate(2048.0, false), "2.0 KiB/s");
        assert_eq!(rate(125_000.0, true), "1.0 Mbit/s");
        assert_eq!(rate(-5.0, false), "0 B/s");
    }

    #[test]
    fn times() {
        assert_eq!(cpu_time(59), "0:59");
        assert_eq!(cpu_time(3_661), "1:01:01");
        assert_eq!(duration(42), "42 s");
        assert_eq!(duration(0), "0 s");
        assert_eq!(duration(60), "1 min");
        assert_eq!(duration(3_700), "1 h 1 min");
    }

    #[test]
    fn axis_ceiling_covers_the_value() {
        assert_eq!(nice_ceiling(0.0, 1024.0), 1024.0);
        assert_eq!(nice_ceiling(1500.0, 1024.0), 2048.0);
        assert_eq!(nice_ceiling(2048.0, 1024.0), 2048.0);
    }
}
