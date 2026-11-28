#!/usr/bin/env bash
# build-appimage.sh — produce a self-contained AppImage using linuxdeploy
# with the GTK 4 plugin. No Flatpak involved.
# SPDX-License-Identifier: GPL-2.0-or-later
set -euo pipefail

APP_NAME="RustSystemMonitor"
APP_ID="com.github.rust-system-monitor"
BIN_NAME="rust-system-monitor"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
WORK_DIR="${SCRIPT_DIR}/build-appimage-work"
DIST_DIR="${SCRIPT_DIR}/dist"

# Required: linuxdeploy + GTK plugin. Download on first run.
LINUXDEPLOY="${WORK_DIR}/linuxdeploy-x86_64.AppImage"
LINUXDEPLOY_GTK="${WORK_DIR}/linuxdeploy-plugin-gtk.sh"

echo "[appimage] building release binary"
( cd "${SCRIPT_DIR}" && cargo build --release )

echo "[appimage] preparing AppDir"
rm -rf "${WORK_DIR}" "${DIST_DIR}"
mkdir -p "${WORK_DIR}" "${DIST_DIR}" "${WORK_DIR}/AppDir/usr/bin" \
         "${WORK_DIR}/AppDir/usr/share/applications" \
         "${WORK_DIR}/AppDir/usr/share/icons/hicolor/scalable/apps" \
         "${WORK_DIR}/AppDir/usr/share/icons/hicolor/symbolic/apps" \
         "${WORK_DIR}/AppDir/usr/share/metainfo"

install -m 0755 "${SCRIPT_DIR}/target/release/${BIN_NAME}" \
        "${WORK_DIR}/AppDir/usr/bin/${BIN_NAME}"
install -m 0644 "${SCRIPT_DIR}/data/${APP_ID}.desktop" \
        "${WORK_DIR}/AppDir/usr/share/applications/${APP_ID}.desktop"
install -m 0644 "${SCRIPT_DIR}/data/${APP_ID}.appdata.xml" \
        "${WORK_DIR}/AppDir/usr/share/metainfo/${APP_ID}.appdata.xml"
install -m 0644 "${SCRIPT_DIR}/data/icons/scalable/${APP_ID}.svg" \
        "${WORK_DIR}/AppDir/usr/share/icons/hicolor/scalable/apps/${APP_ID}.svg"
install -m 0644 "${SCRIPT_DIR}/data/icons/symbolic/${APP_ID}-symbolic.svg" \
        "${WORK_DIR}/AppDir/usr/share/icons/hicolor/symbolic/apps/${APP_ID}-symbolic.svg"

# linuxdeploy needs a top-level .desktop + icon as well.
install -m 0644 "${SCRIPT_DIR}/data/${APP_ID}.desktop" \
        "${WORK_DIR}/AppDir/${APP_ID}.desktop"
install -m 0644 "${SCRIPT_DIR}/data/icons/scalable/${APP_ID}.svg" \
        "${WORK_DIR}/AppDir/${APP_ID}.svg"

# AppRun: a tiny shell launcher that sets GDK_GL and GTK_PATH before exec.
cat > "${WORK_DIR}/AppDir/AppRun" <<'EOF'
#!/usr/bin/env bash
SELF="$(readlink -f "$0")"
HERE="$(dirname "$SELF")"
export GDK_BACKEND=${GDK_BACKEND:-x11}
export GTK_PATH="${HERE}/usr/lib/gtk-4.0:${GTK_PATH:-}"
exec "${HERE}/usr/bin/rust-system-monitor" "$@"
EOF
chmod +x "${WORK_DIR}/AppDir/AppRun"

if [[ ! -x "${LINUXDEPLOY}" ]]; then
  echo "[appimage] downloading linuxdeploy"
  curl -fsSL \
    https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-x86_64.AppImage \
    -o "${LINUXDEPLOY}"
  chmod +x "${LINUXDEPLOY}"
fi
if [[ ! -x "${LINUXDEPLOY_GTK}" ]]; then
  echo "[appimage] downloading linuxdeploy-plugin-gtk"
  curl -fsSL \
    https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gtk/master/linuxdeploy-plugin-gtk.sh \
    -o "${LINUXDEPLOY_GTK}"
  chmod +x "${LINUXDEPLOY_GTK}"
fi

# The linuxdeploy-plugin-gtk expects the GTK 4 module directory to be
# present at /usr/lib/gtk-4.0/4.0/ on the host (that is where GTK 4
# installs its `printbackends`, `immodules` and `4.0` schema dir on
# Debian/Fedora). On Arch and other distributions the layout may differ
# (e.g. /usr/lib/gtk-4.0/4.0 may be a symlink or absent entirely), in
# which case the plugin aborts with "cp: cannot stat 'gtk-4.0'".
#
# We work around this by creating an empty staging directory the plugin
# can copy from. This is enough to ship the app; missing print backends
# only affect printing, which we do not use.
GTK_MODULES_STAGING="${WORK_DIR}/gtk-modules-staging/gtk-4.0/4.0"
mkdir -p "${GTK_MODULES_STAGING}"
# Tell the plugin where to find GTK modules on the host by exporting
# the variables it consults.
export GTK_PATH="${GTK_PATH:-/usr/lib/gtk-4.0}"
export GDK_PIXBUF_MODULEDIR="${GDK_PIXBUF_MODULEDIR:-/usr/lib/gdk-pixbuf-2.0/2.10.0/loaders}"

export APPIMAGE_EXTRACT_AND_RUN=1
export LINUXDEPLOY_OUTPUT_VERSION="$(grep -m1 '^version' "${SCRIPT_DIR}/Cargo.toml" | awk -F'"' '{print $2}')"
export OUTPUT="${DIST_DIR}/${APP_NAME}-x86_64.AppImage"
export UPDATE_INFORMATION="zsync|https://github.com/AdamGabriel1/rust-system-monitor/releases/latest/download/${APP_NAME}-x86_64.AppImage.zsync"

"${LINUXDEPLOY}" \
  --appdir "${WORK_DIR}/AppDir" \
  --plugin gtk \
  --output appimage \
  --desktop-file "${WORK_DIR}/AppDir/${APP_ID}.desktop" \
  --icon-file "${WORK_DIR}/AppDir/${APP_ID}.svg"

echo "[appimage] produced ${OUTPUT}"
