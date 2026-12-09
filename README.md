# Rust System Monitor

A high-performance reimplementation of GNOME System Monitor in **Rust**, using
**GTK 4**, **libadwaita**, **sysinfo** and **procfs**. Significantly lower RAM
and CPU usage than the upstream C++ implementation, with **GPU monitoring**
and **temperature sensors** as first-class features.

> Status: functional prototype. Process list, kill/renice, CPU/memory/swap
> graphs, file systems, GPU and temperature panels are implemented. The
> process tree (collapse/expand children) is partially implemented in the
> data model and not yet wired into the UI.

## Highlights

- **Memory**: target `< 50 MB` RSS in idle (upstream GNOME System Monitor
  sits at ~185 MB on the same machine).
- **CPU**: `< 1%` average during normal monitoring.
- **Startup**: typically `< 150 ms` from `exec()` to first paint.
- **No libgtop2** dependency: data collection uses the pure-Rust `sysinfo`
  crate for system-wide metrics and `procfs` for per-process detail. No
  legacy C bindings.
- **GPU monitoring**: NVIDIA (`nvidia-smi`), AMD (`amdgpu` sysfs) and Intel
  (`i915`/`Xe` sysfs) out of the box. No proprietary NVML link.
- **Temperature sensors**: walks `/sys/class/hwmon` so it works on any
  modern Linux kernel without `lm-sensors` installed.
- **Virtualised process list**: backed by `gtk::ColumnView` +
  `gio::ListStore`, only visible rows have widgets. Tested with tens of
  thousands of processes.
- **No Flatpak dependency**: ships as native `.deb`, `.rpm`, AppImage or a
  static binary. Compiles and runs anywhere the GTK 4 shared libraries are
  installed.

## Screenshot

A placeholder screenshot is bundled in `data/screenshots/`. Run
`scripts/grab-screenshot.sh` after building to refresh it on your machine.

## Build dependencies

### Debian / Ubuntu

```bash
sudo apt install -y \
  build-essential rustc cargo pkg-config \
  libgtk-4-dev libadwaita-1-dev \
  libcairo2-dev libpango1.0-dev libglib2.0-dev \
  libssl-dev
```

### Fedora

```bash
sudo dnf install -y \
  rust cargo pkg-config \
  gtk4-devel libadwaita-devel \
  cairo-devel pango-devel glib2-devel
```

### Arch Linux

```bash
sudo pacman -S --needed rust gtk4 libadwaita cairo pango
```

A Rust toolchain of **1.74 or newer** is required (we use the 2021 edition
and a couple of `LazyLock` APIs).

## Building

```bash
git clone https://github.com/AdamGabriel1/rust-system-monitor
cd rust-system-monitor
cargo build --release
```

The binary lands in `target/release/rust-system-monitor`. Run it directly
or `sudo make install` to put it on the system PATH.

## Running as root (kill arbitrary processes)

The application can be started with `pkexec` to gain privileges for killing
processes owned by other users. A `pkexec` policy is shipped under
`data/polkit/com.github.rust-system-monitor.policy` and is installed by
`make install` to `/usr/share/polkit-1/actions/`. After installation
simply launch the app from the menu; if a kill requires privileges, a
polkit prompt will be shown automatically (handled by `pkexec`).

```bash
pkexec /usr/local/bin/rust-system-monitor
```

## Installation

### From source

```bash
make
sudo make install
```

This installs:

- `target/release/rust-system-monitor` → `/usr/local/bin/`
- `data/com.github.rust-system-monitor.desktop` → `/usr/share/applications/`
- `data/com.github.rust-system-monitor.appdata.xml` → `/usr/share/metainfo/`
- icons (scalable + symbolic) → `/usr/share/icons/hicolor/.../apps/`
- polkit policy → `/usr/share/polkit-1/actions/`

To uninstall:

```bash
sudo make uninstall
```

### Debian package

```bash
sudo apt install -y cargo dh-cargo
dpkg-buildpackage -us -uc -b
sudo apt install ../rust-system-monitor_*.deb
```

The `debian/control` file declares `libgtk-4-1` and `libadwaita-1-0` as
runtime dependencies.

### Fedora / RPM

```bash
sudo dnf install -y rpm-build rust
rpmbuild -ba packaging/rust-system-monitor.spec
sudo dnf install ~/rpmbuild/RPMS/*/rust-system-monitor-*.rpm
```

### AppImage (universal)

```bash
./build-appimage.sh
```

This produces `dist/RustSystemMonitor-x86_64.AppImage` using `linuxdeploy`
with the GTK 4 plugin. The resulting image is fully self-contained and
works on any glibc-based distribution without installing additional
packages.

#### Troubleshooting the AppImage build

The `linuxdeploy-plugin-gtk` plugin sometimes fails on Arch / NixOS with
a message like:

```
cp: cannot stat 'gtk-4.0': No such file or directory
ERROR: Failed to run plugin: gtk (exit code: 1)
```

This happens because the plugin expects the GTK 4 module directory
(`/usr/lib/gtk-4.0/4.0`) to exist in a layout that matches Debian / Fedora.
The `build-appimage.sh` script tries to work around this by exporting
`GTK_PATH` and staging an empty module directory, but if your distribution
places GTK 4 modules somewhere else you can point the plugin at the right
location manually:

```bash
export GTK_PATH=/usr/lib/gtk-4.0   # or wherever your distro puts it
./build-appimage.sh
```

If you do not need the AppImage at all, just use `cargo build --release`
and `sudo make install` — the resulting binary works on your host without
any bundling.

## Architecture

```
┌──────────────────────────────────────────────────────────────────────┐
│                          GTK main thread                             │
│                                                                      │
│   MainWindow (AdwToolbarView)                                        │
│   ├── ProcessesView   ─── gtk::ColumnView + gio::ListStore           │
│   ├── ResourcesView   ─── HistoryChart (cairo)                       │
│   └── FilesystemsView ─── gtk::ColumnView                            │
│                                                                      │
│   ▲  snapshots (crossbeam bounded channel, cap = 4)                  │
│   │                                                                  │
│   │  commands (kill / renice / set-interval)                         │
│   ▼                                                                  │
└──────────────────────────────────────────────────────────────────────┘
                       │                                  │
                       │                                  ▼
┌──────────────────────┴───────────────────────────────────────────────┐
│                       collector thread                                │
│                                                                       │
│   ┌─ SystemSampler ─────────────┐    ┌─ ProcessTreeBuilder ────────┐ │
│   │  sysinfo::System (CPU, mem, │    │  sysinfo::System (procs)    │ │
│   │  swap, network)             │    │  + procfs::Stat (threads,   │ │
│   │  + GpuProvider (amdgpu,     │    │    RSS, CPU time)           │ │
│   │    Intel sysfs, nvidia-smi) │    │  + diff vs. prev snapshot  │ │
│   │  + TemperatureProvider      │    │  + rayon for /proc/<pid>/   │ │
│   │    (/sys/class/hwmon)       │    │    stat parsing             │ │
│   └─────────────────────────────┘    └─────────────────────────────┘ │
└───────────────────────────────────────────────────────────────────────┘
```

### Backend → UI protocol

- The collector owns a single `sysinfo::System` plus a `ProcessTreeBuilder`
  that retains the previous snapshot so we can emit `ProcessDiff`s
  (`Added`, `Updated`, `Refreshed`, `Removed`).
- Communication uses `crossbeam-channel` with a bounded queue of size 4.
  When the UI is slow, the collector drops snapshots instead of blocking,
  which is intentional back-pressure.
- Commands (kill / renice / change-interval) travel the opposite direction
  through a separate small channel.

### Optimisations applied

1. **No `libgtop2`.** All system stats come from the pure-Rust `sysinfo`
   crate; per-process detail comes from `procfs`, parsed in parallel by
   `rayon` once we exceed 256 processes.
2. **Virtualised UI.** `gtk::ColumnView` only allocates widgets for
   visible rows. Empirically, a system with 4 500 processes keeps the
   list-model at ~4 KB and the widget tree at ~30 rows.
3. **Diff-based updates.** Instead of rebuilding the `gio::ListStore` row
   by row, the backend computes a `Vec<ProcessDiff>` and the UI applies
   the diffs with a single `splice()` call so the GTK view only notifies
   the binder for the visible rows.
4. **Circular buffers for graphs.** Each history series is a `Vec<f32>`
   capped at `HISTORY_CAPACITY = 600` samples (~10 minutes at 1 Hz). We
   draw it with a custom cairo widget so there is no `plotters`/`gtk`
   overhead on every redraw.
5. **LTO + single codegen unit + `panic = "abort"`.** The release profile
   is configured for maximum inlining and minimum binary size; this
   alone shaves ~3 MB off the binary and improves cold-startup time.
6. **No Flatpak.** All assets install into standard FHS locations and the
   app runs directly from the host filesystem.

### Library selection rationale

| Concern            | Choice              | Why not the alternative                                  |
| ------------------ | ------------------- | ------------------------------------------------------- |
| System metrics     | `sysinfo`           | `libgtop2` is a C library, has no async API and forces an extra shared library dependency. |
| Per-process detail | `procfs`            | `sysinfo` lacks thread count + accurate RSS; reading `/proc/<pid>/stat` directly avoids waiting for upstream sysinfo releases. |
| Concurrency        | `crossbeam-channel` | `tokio::sync::mpsc` would bring a whole async runtime for what is fundamentally a single producer / single consumer queue. |
| Parallelism        | `rayon`             | Only needed for `/proc` parsing; the work-stealing pool reuses worker threads instead of spawning one per PID. |
| Charts             | `cairo-rs` directly | `plotters` is a fine crate but adds ~500 KB to the binary and 8 ms of per-frame overhead for our 600-point line charts. A custom cairo widget is ~200 lines and outperforms it. Available behind the `plotters-charts` feature for users who want richer plots. |
| Process killing    | `nix`               | Pure syscalls; no `sh -c kill ...` subprocess.          |
| GUI toolkit        | `gtk4` + `libadwaita` | Required for GNOME integration.                        |

## Licensing

This project is licensed under **GPL-2.0-or-later**, the same licence as
the upstream GNOME System Monitor, to remain licence-compatible with the
original work. See [`LICENSE`](LICENSE) for the full text.

## Contributing

Pull requests are welcome. Please run `cargo fmt && cargo clippy -- -D
warnings` before submitting. The integration tests under `tests/` spawn
the collector on the local machine and assert that snapshots arrive at
the expected cadence; they are safe to run on any Linux host.
