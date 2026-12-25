# Rust System Monitor

A process and resource monitor for Linux in the style of GNOME System Monitor,
written in Rust with GTK 4 and libadwaita.

![Resources page](data/screenshots/resources.png)

| Processes | Storage |
| --- | --- |
| ![Processes page](data/screenshots/processes.png) | ![Storage page](data/screenshots/storage.png) |

## Features

**Processes**
- Sortable table with CPU, memory, disk I/O, threads, priority, command and
  more. Right-click the header to choose the columns.
- Flat list or tree, search by name, command, user or PID, and filters for all,
  your own or active processes.
- End, force quit, pause, continue and change the priority. For processes of
  other users only that single command runs as administrator, through `pkexec`.
- Live details: graphs, open files, proportional memory, systemd unit, paths.

**Resources**
- Animated graphs for CPU (total or per core), memory and swap, network, disk,
  GPU and temperature. Point at a graph to read past values.
- GPU: NVIDIA (through `nvidia-smi`), AMD and Intel (through sysfs).
- Temperatures from every `hwmon` sensor, with their warning limits.

**Storage and System**
- File systems with usage bars; btrfs subvolumes are grouped.
- Hardware and software facts, battery charge and health, and a report to copy
  into bug reports.

It follows the light or dark style of the desktop, adapts to narrow windows,
remembers its settings and is available in English and Brazilian Portuguese.

## Keyboard shortcuts

| Keys | Action |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>F</kbd>, or just type | Search processes |
| <kbd>Delete</kbd> / <kbd>Shift</kbd>+<kbd>Delete</kbd> | End / force quit |
| <kbd>Enter</kbd> | Process details |
| <kbd>Ctrl</kbd>+<kbd>P</kbd> / <kbd>Ctrl</kbd>+<kbd>R</kbd> | Pause updates / refresh now |
| <kbd>Alt</kbd>+<kbd>1</kbd> … <kbd>4</kbd> | Switch page |
| <kbd>Ctrl</kbd>+<kbd>,</kbd> | Preferences |

## Installing

You need Rust 1.82 or newer, GTK 4.12 and libadwaita 1.5 with their
development files:

```bash
sudo pacman -S --needed rust gtk4 libadwaita                    # Arch
sudo dnf install rust cargo gtk4-devel libadwaita-devel         # Fedora
sudo apt install cargo pkg-config libgtk-4-dev libadwaita-1-dev # Debian, Ubuntu
```

Then:

```bash
git clone https://github.com/AdamGabriel1/rust-system-monitor
cd rust-system-monitor
./install.sh          # into /usr/local, asks for sudo
./install.sh --user   # or only for you, into ~/.local
```

`cargo run --release` starts it without installing. Remove it with
`sudo make uninstall`, or `make uninstall PREFIX=~/.local`.

There are also recipes for a Debian package (`make deb`), an RPM (`make rpm`)
and an AppImage (`make appimage`).

## Performance

Measured on a dual-core Celeron N2808 with about 230 processes, one update per
second, on a virtual display. CPU is the share of one core:

| | 0.1.0 | 0.2.0 |
| --- | --- | --- |
| Processes | 63–78% | 15–19% |
| Resources | – | 7–10% |
| Storage | – | 1% |
| Memory (RSS) | 87 MiB | 53–81 MiB |

A real GPU-backed session will differ.

Most of this comes from not doing work: processes are scanned only while a view
shows them, rows are updated in place, and a graph is drawn once per sample and
then moved as a texture. Animations can be turned off in the preferences.

## How it works

```text
 collector thread                                GTK main thread
┌───────────────────────────────┐   Snapshot   ┌──────────────────────────┐
│ SystemSampler   ProcessSampler│ ───────────▶ │ MainWindow               │
│ CPU, memory,    /proc/<pid>   │   (bounded)  │  ├ ProcessesView         │
│ net, disk, GPU,               │              │  ├ ResourcesView         │
│ sensors, power                │ ◀─────────── │  ├ FileSystemsView       │
└───────────────▲───────────────┘   Command    │  └ SystemView            │
                │                              └──────────────────────────┘
   file system thread (statvfs can hang on dead network mounts)
```

- `src/backend` reads `/proc` and `/sys` and knows nothing about GTK.
- `src/ui` holds one module per page plus the `HistoryChart` and `Meter`
  widgets.
- `src/i18n.rs` holds the translations. To add a language, add a catalog there;
  tests report missing entries.

Signals go through a `pidfd` after checking the start time of the process, so a
reused PID can never hit the wrong one.

Limits worth knowing: the kernel shows disk I/O only for your own processes
(others read "—"), and Intel GPU usage is the share of time the GPU was awake,
as the exact counters need administrator rights.

## Development

```bash
cargo test                        # unit and integration tests
cargo test --no-default-features  # backend only, without GTK
xvfb-run make ui-test             # tests of the widgets
make fmt clippy
make screenshots                  # refresh data/screenshots
```

## License

[GPL-2.0-or-later](LICENSE), like GNOME System Monitor.
