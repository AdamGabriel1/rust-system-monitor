#!/usr/bin/env bash
# grab-screenshot.sh - refresh the pictures in data/screenshots.
#
# The app takes them itself, so this works on X11 and every Wayland
# compositor. Check them before publishing: they show your processes.
# SPDX-License-Identifier: GPL-2.0-or-later
set -euo pipefail
cd "$(dirname "$0")/.."

BIN="${BIN:-target/release/rust-system-monitor}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Default preferences instead of the personal ones.
XDG_CONFIG_HOME="$work/config" RSM_SCREENSHOT_DIR="$work" \
  RSM_SCREENSHOT_DELAY="${DELAY:-65}" "$BIN"
mkdir -p data/screenshots
for page in resources processes storage; do
  cp "$work/$page.png" data/screenshots/
done
