# Changelog

## 0.2.0 - 2026-12-25

### Added
- Process tree, filters (all / mine / active), selectable columns, per-process
  disk I/O, application icons and a live details dialog.
- Pause, continue, force quit and priority actions, in a context menu and with
  keyboard shortcuts. Actions on processes of other users ask for the
  administrator password through `pkexec`.
- Graphs for disk throughput, GPU usage and temperature; usage per core.
- Storage page with usage bars and a System page with hardware facts and
  battery health.
- Preferences that are remembered between runs: interval, graph length, style,
  animations, units, sort order, columns, window size.
- Brazilian Portuguese translation, light style, layout for narrow windows.
- CI, tests of the table widget, scripted screenshots.

### Changed
- Data comes from `procfs` alone; `sysinfo` read the same files a second time.
- Processes are only scanned while a view shows them.
- Rows are updated in place instead of rebuilding the list every second.
- `Cargo.lock` is tracked, so that builds are reproducible.

### Fixed
- The network graph showed the totals since boot instead of the throughput.
- Clicking a column header did not sort, and the text columns all used the
  name as their key.
- The selection was lost on every refresh.
- Temperature sensors not numbered from 1 (such as `coretemp` on many
  machines) were missing.
- A signal could reach an unrelated process if the PID had been reused; ending
  a process also always sent SIGKILL after two seconds.
- GPU sensors were only found if they were `hwmon0`.
- The application id did not match the desktop file, so the window had no icon.
- `install.sh` ran cargo as root and ignored `--user`.

### Removed
- The polkit policy for running the whole app as root.
- The `plotters-charts` feature, which did nothing.

## 0.1.0 - 2026-11-16

- Initial prototype.
