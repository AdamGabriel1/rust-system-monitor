#!/usr/bin/env bash
# install.sh — convenience installer for rust-system-monitor.
# Builds the release binary and installs all system assets.
# SPDX-License-Identifier: GPL-2.0-or-later
set -euo pipefail

PREFIX="${PREFIX:-/usr/local}"
if [[ "$(id -u)" -ne 0 ]] && [[ "${1:-}" != "--user" ]]; then
  echo "[install] re-running with sudo to install into ${PREFIX}" >&2
  exec sudo PREFIX="${PREFIX}" "$0" "$@"
fi

cd "$(dirname "$0")"

echo "[install] building release binary"
cargo build --release

echo "[install] installing to ${PREFIX}"
exec make install PREFIX="${PREFIX}"
