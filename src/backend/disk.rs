// rust-system-monitor - src/backend/disk.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Mounted file systems.

use std::collections::HashMap;
use std::path::Path;

use nix::sys::statvfs::statvfs;

#[derive(Debug, Clone, PartialEq)]
pub struct FileSystemInfo {
    pub device: String,
    pub mount_point: String,
    /// Other places where the same device is mounted (btrfs subvolumes,
    /// bind mounts).
    pub also_mounted_at: Vec<String>,
    pub fs_type: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub is_removable: bool,
    pub is_network: bool,
}

impl FileSystemInfo {
    /// Used share as `df` computes it: blocks reserved for root count
    /// neither as used nor as available.
    pub fn used_fraction(&self) -> f64 {
        let usable = self.used_bytes + self.available_bytes;
        if usable == 0 {
            0.0
        } else {
            self.used_bytes as f64 / usable as f64
        }
    }
}

#[derive(Debug, PartialEq)]
struct Mount {
    device: String,
    mount_points: Vec<String>,
    fs_type: String,
}

fn is_network(fs_type: &str) -> bool {
    matches!(
        fs_type,
        "nfs" | "nfs4" | "cifs" | "smb3" | "ceph" | "9p" | "fuse.sshfs" | "fuse.rclone"
    )
}

/// `/proc/mounts` writes blanks in paths as octal escapes (`\040`).
fn unescape(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let octal = (bytes[i] == b'\\')
            .then(|| field.get(i + 1..i + 4))
            .flatten()
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        if let Some(byte) = octal {
            out.push(byte);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Real storage only, one entry per device.
fn parse_mounts(text: &str) -> Vec<Mount> {
    let mut mounts: Vec<Mount> = Vec::new();
    let mut by_device: HashMap<String, usize> = HashMap::new();
    for line in text.lines() {
        let mut fields = line.split(' ');
        let (Some(device), Some(mount_point), Some(fs_type)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        // squashfs images (snaps, live media) are always 100% full.
        let is_storage = device.starts_with("/dev/") || fs_type == "zfs" || is_network(fs_type);
        if !is_storage || matches!(fs_type, "squashfs" | "devtmpfs") {
            continue;
        }
        let (device, mount_point) = (unescape(device), unescape(mount_point));
        if let Some(&index) = by_device.get(&device) {
            let points = &mut mounts[index].mount_points;
            if !points.contains(&mount_point) {
                points.push(mount_point);
            }
        } else {
            by_device.insert(device.clone(), mounts.len());
            mounts.push(Mount {
                device,
                mount_points: vec![mount_point],
                fs_type: fs_type.to_owned(),
            });
        }
    }
    for mount in &mut mounts {
        // The shortest path is the most meaningful one ("/" over "/var/log").
        mount.mount_points.sort_by_key(|p| (p.len(), p.clone()));
    }
    mounts
}

fn is_removable(device: &str) -> bool {
    let Ok(real) = std::fs::canonicalize(device) else {
        return false;
    };
    let Some(name) = real.file_name() else {
        return false;
    };
    let Ok(sys) = std::fs::canonicalize(Path::new("/sys/class/block").join(name)) else {
        return false;
    };
    // Partitions have no `removable` attribute; their parent disk does.
    let flag = super::read_value::<u8>(sys.join("removable"))
        .or_else(|| super::read_value(sys.parent()?.join("removable")));
    flag == Some(1)
}

pub fn sample_filesystems() -> Vec<FileSystemInfo> {
    let text = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    let mut list: Vec<FileSystemInfo> = parse_mounts(&text)
        .into_iter()
        .filter_map(|mut mount| {
            let mount_point = mount.mount_points.remove(0);
            let stat = statvfs(mount_point.as_str()).ok()?;
            let block = stat.fragment_size() as u64;
            let total_bytes = stat.blocks() as u64 * block;
            (total_bytes > 0).then(|| FileSystemInfo {
                used_bytes: (stat.blocks() as u64).saturating_sub(stat.blocks_free() as u64)
                    * block,
                available_bytes: stat.blocks_available() as u64 * block,
                total_bytes,
                is_removable: is_removable(&mount.device),
                is_network: is_network(&mount.fs_type),
                device: mount.device,
                also_mounted_at: mount.mount_points,
                fs_type: mount.fs_type,
                mount_point,
            })
        })
        .collect();
    list.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounts_are_filtered_and_grouped_by_device() {
        let text = "\
proc /proc proc rw 0 0
/dev/sda2 /var/log btrfs rw,subvol=/@log 0 0
/dev/sda2 / btrfs rw,subvol=/@ 0 0
tmpfs /tmp tmpfs rw 0 0
/dev/loop3 /snap/core squashfs ro 0 0
/dev/sdb1 /run/media/me/My\\040Disk vfat rw 0 0
nas:/export /mnt/nas nfs4 rw 0 0
";
        let mounts = parse_mounts(text);
        assert_eq!(mounts.len(), 3);
        assert_eq!(mounts[0].mount_points, ["/", "/var/log"]);
        assert_eq!(mounts[1].mount_points, ["/run/media/me/My Disk"]);
        assert_eq!(mounts[2].fs_type, "nfs4");
    }

    #[test]
    fn unescape_leaves_other_backslashes_alone() {
        assert_eq!(unescape(r"a\040b\011c"), "a b\tc");
        assert_eq!(unescape(r"end\04"), r"end\04");
        assert_eq!(unescape(r"\é1"), r"\é1");
    }

    #[test]
    fn used_fraction_ignores_reserved_blocks() {
        let fs = FileSystemInfo {
            device: String::new(),
            mount_point: String::new(),
            also_mounted_at: vec![],
            fs_type: String::new(),
            total_bytes: 100,
            used_bytes: 45,
            available_bytes: 45,
            is_removable: false,
            is_network: false,
        };
        assert_eq!(fs.used_fraction(), 0.5);
    }
}
