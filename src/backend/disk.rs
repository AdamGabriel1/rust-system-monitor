// rust-system-monitor - src/backend/disk.rs
// Filesystem usage via sysinfo.
// SPDX-License-Identifier: GPL-2.0-or-later

use sysinfo::{Disk, Disks};

/// Aggregated filesystem info for one mountpoint.
#[derive(Debug, Clone)]
pub struct FileSystemInfo {
    pub device: String,
    pub mount_point: String,
    pub fs_type: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub is_removable: bool,
}

impl FileSystemInfo {
    pub fn used_percent(&self) -> f32 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.used_bytes as f32 / self.total_bytes as f32) * 100.0
        }
    }
}

fn from_sysinfo(d: &Disk) -> FileSystemInfo {
    FileSystemInfo {
        device: d.name().to_string_lossy().into_owned(),
        mount_point: d.mount_point().to_string_lossy().into_owned(),
        fs_type: d.file_system().to_string_lossy().into_owned(),
        total_bytes: d.total_space(),
        used_bytes: d.total_space().saturating_sub(d.available_space()),
        available_bytes: d.available_space(),
        is_removable: d.is_removable(),
    }
}

/// Helper used by the collector thread. We rebuild the `Disks` view on
/// every sample rather than trying to refresh in place because new
/// removable media can appear or disappear between samples and the
/// sysinfo refresh API does not surface those events cheaply.
pub fn sample_filesystems() -> Vec<FileSystemInfo> {
    let disks = Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .map(from_sysinfo)
        .filter(|d| d.total_bytes > 0)
        .collect()
}
