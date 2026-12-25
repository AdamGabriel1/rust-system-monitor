#!/usr/bin/env bash
# install.sh - build rust-system-monitor and install it.
#   ./install.sh           system-wide into /usr/local (asks for sudo)
#   ./install.sh --user    only for you, into ~/.local
# SPDX-License-Identifier: GPL-2.0-or-later
set -euo pipefail
cd "$(dirname "$0")"

PREFIX="${PREFIX:-/usr/local}"
SUDO=(sudo)
case "${1:-}" in
  --user) PREFIX="${HOME}/.local"; SUDO=() ;;
  "") [[ "$(id -u)" -eq 0 ]] && SUDO=() ;;
  *) echo "usage: $0 [--user]" >&2; exit 2 ;;
esac

# Build as the calling user: root often has no Rust toolchain and would
# leave root-owned files in target/.
cargo build --release --locked
${SUDO[@]+"${SUDO[@]}"} make install PREFIX="${PREFIX}"
echo "Installed to ${PREFIX}"
