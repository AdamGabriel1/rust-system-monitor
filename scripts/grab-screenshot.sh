#!/usr/bin/env bash
# grab-screenshot.sh — capture a screenshot of the running app for the
# appdata file. Requires `gnome-screenshot` (or `scrot` as fallback).
set -euo pipefail
OUT="data/screenshots"
mkdir -p "$OUT"

APP_CLASS="rust-system-monitor"
WINDOW_ID=$(wmctrl -l | awk -v app="$APP_CLASS" '$0 ~ app {print $1}' | head -n1)

if [[ -z "$WINDOW_ID" ]]; then
  echo "[screenshot] no rust-system-monitor window found; start the app first" >&2
  exit 1
fi

if command -v gnome-screenshot >/dev/null; then
  gnome-screenshot --window --file="$OUT/processes.png"
elif command -v scrot >/dev/null; then
  scrot -u "$OUT/processes.png"
else
  echo "[screenshot] neither gnome-screenshot nor scrot is installed" >&2
  exit 1
fi

echo "[screenshot] wrote $OUT/processes.png"
