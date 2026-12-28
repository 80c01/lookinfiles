#!/usr/bin/env bash
#
# Build an AppImage for LookinFiles using linuxdeploy and linuxdeploy-plugin-gtk.
# Usage: ./packaging/appimage/build_appimage.sh [output_directory]
#
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/../.." && pwd)"

# Resolve output directory to an absolute path so relative inputs (e.g. artifacts/) work
OUTPUT_ARG="${1:-${ROOT_DIR}/build}"
mkdir -p "${OUTPUT_ARG}"
OUTPUT_DIR="$(cd "${OUTPUT_ARG}" && pwd)"

APP_DIR="${ROOT_DIR}/build/AppDir"
APP_ID="io.github._80c01.LookinFiles"
VERSION=$(sh "${ROOT_DIR}/tools/version.sh")

# Allow AppImages to run in CI / containers without FUSE
export APPIMAGE_EXTRACT_AND_RUN=1

# No browser tabs: WebKitGTK starts programs of its own from the folder of the
# system it was built on, and they must be of the very same version, or the
# page stays empty (without them, WebKitGTK ends the program)
OPTIONS=(PREFIX=/usr HAVE_WEBKIT=no VERSION="${VERSION}")

echo "==> Building LookinFiles v${VERSION}..."
cd "${ROOT_DIR}"
make -j"$(nproc 2>/dev/null || echo 2)" "${OPTIONS[@]}"

echo "==> Installing into AppDir: ${APP_DIR}..."
rm -rf "${APP_DIR}"
mkdir -p "${APP_DIR}"
make install DESTDIR="${APP_DIR}" "${OPTIONS[@]}"

"${ROOT_DIR}/packaging/split_debug.sh" "${OUTPUT_DIR}/LookinFiles-${VERSION}-x86_64.debug.tar.gz" \
    "${APP_DIR}/usr/bin/lookinfiles"

# The languages and colour schemes of GtkSourceView, which linuxdeploy does
# not know (found through XDG_DATA_DIRS, set by its GTK plugin)
SOURCEVIEW_DATA="$(pkg-config --variable=prefix gtksourceview-5 2>/dev/null || true)/share/gtksourceview-5"
if [ -d "${SOURCEVIEW_DATA}" ]; then
    cp -r "${SOURCEVIEW_DATA}" "${APP_DIR}/usr/share/"
fi

# Ensure 256x256 PNG icon exists and place it at AppDir root (.DirIcon + AppID.png)
ICON_PNG="${APP_DIR}/usr/share/icons/hicolor/256x256/apps/${APP_ID}.png"
if [ ! -f "${ICON_PNG}" ]; then
    mkdir -p "$(dirname "${ICON_PNG}")"
    if command -v gdk-pixbuf-thumbnailer >/dev/null 2>&1; then
        gdk-pixbuf-thumbnailer -s 256 "${ROOT_DIR}/data/icons/hicolor/scalable/apps/${APP_ID}.svg" "${ICON_PNG}"
    elif command -v rsvg-convert >/dev/null 2>&1; then
        rsvg-convert -w 256 -h 256 "${ROOT_DIR}/data/icons/hicolor/scalable/apps/${APP_ID}.svg" -o "${ICON_PNG}"
    fi
fi

if [ -f "${ICON_PNG}" ]; then
    cp "${ICON_PNG}" "${APP_DIR}/${APP_ID}.png"
    cp "${ICON_PNG}" "${APP_DIR}/.DirIcon"
fi

# Compatibility symlink for appimagetool's legacy AppStream expectation
META_DIR="${APP_DIR}/usr/share/metainfo"
if [ -f "${META_DIR}/${APP_ID}.metainfo.xml" ]; then
    ln -sf "${APP_ID}.metainfo.xml" "${META_DIR}/${APP_ID}.appdata.xml"
fi

TOOLS_DIR="${ROOT_DIR}/build/tools"
mkdir -p "${TOOLS_DIR}"

LINUXDEPLOY="${TOOLS_DIR}/linuxdeploy-x86_64.AppImage"
GTK_PLUGIN="${TOOLS_DIR}/linuxdeploy-plugin-gtk.sh"
RUNTIME_FILE="${TOOLS_DIR}/runtime-x86_64"

# GitHub downloads fail now and then (502/504): retry before giving up, and
# write to a temporary file so a failed download never leaves a partial tool.
# Fixed versions, checked: these programs run here and end up in the package.
# To update one, change its version and its sum (sha256sum).
LINUXDEPLOY_VERSION=1-alpha-20251107-1
LINUXDEPLOY_SHA256=c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d
GTK_PLUGIN_COMMIT=87d45fbe85bfcb31d885c4c66baba34b26443997
GTK_PLUGIN_SHA256=2e5ca25dd35816e963f37f4e98479c928eea841dc75aed1314cb6cccee136207
RUNTIME_VERSION=20251108
RUNTIME_SHA256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

is_sound() { # file, sum
    [ -f "$1" ] && echo "$2  $1" | sha256sum -c --status -
}
fetch() { # file, sum, address
    curl -fsSL --retry 5 --retry-delay 10 --retry-all-errors -o "$1.part" "$3"
    if ! is_sound "$1.part" "$2"; then
        echo "error: $3 does not have the expected SHA-256" >&2
        rm -f "$1.part"
        exit 1
    fi
    mv "$1.part" "$1"
}

if ! is_sound "${LINUXDEPLOY}" "${LINUXDEPLOY_SHA256}"; then
    echo "==> Fetching linuxdeploy..."
    fetch "${LINUXDEPLOY}" "${LINUXDEPLOY_SHA256}" \
        "https://github.com/linuxdeploy/linuxdeploy/releases/download/${LINUXDEPLOY_VERSION}/linuxdeploy-x86_64.AppImage"
    chmod +x "${LINUXDEPLOY}"
fi

if ! is_sound "${GTK_PLUGIN}" "${GTK_PLUGIN_SHA256}"; then
    echo "==> Fetching linuxdeploy-plugin-gtk..."
    fetch "${GTK_PLUGIN}" "${GTK_PLUGIN_SHA256}" \
        "https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gtk/${GTK_PLUGIN_COMMIT}/linuxdeploy-plugin-gtk.sh"
    chmod +x "${GTK_PLUGIN}"
fi

# appimagetool downloads its runtime without retrying, so fetch it here.
if ! is_sound "${RUNTIME_FILE}" "${RUNTIME_SHA256}"; then
    echo "==> Fetching AppImage runtime..."
    fetch "${RUNTIME_FILE}" "${RUNTIME_SHA256}" \
        "https://github.com/AppImage/type2-runtime/releases/download/${RUNTIME_VERSION}/runtime-x86_64"
fi

echo "==> Packaging AppImage with linuxdeploy..."
cd "${OUTPUT_DIR}"

# Export required environment variables for linuxdeploy-plugin-gtk
export DEPLOY_GTK_VERSION="4"
export LDAI_OUTPUT="${OUTPUT_DIR}/LookinFiles-${VERSION}-x86_64.AppImage"
export LDAI_RUNTIME_FILE="${RUNTIME_FILE}"

# appimagetool's own AppStream check fetches every URL in the metainfo, so a
# slow or failing github.com breaks the build. Validate offline instead.
export LDAI_NO_APPSTREAM=1
if command -v appstreamcli >/dev/null 2>&1; then
    echo "==> Validating AppStream metadata (offline)..."
    appstreamcli validate --no-net "${META_DIR}/${APP_ID}.metainfo.xml"
fi

# Run linuxdeploy with GTK plugin
ICON_ARG=()
if [ -f "${APP_DIR}/${APP_ID}.png" ]; then
    ICON_ARG=(--icon-file "${APP_DIR}/${APP_ID}.png")
else
    ICON_ARG=(--icon-file "${APP_DIR}/usr/share/icons/hicolor/scalable/apps/${APP_ID}.svg")
fi

PATH="${TOOLS_DIR}:${PATH}" "${LINUXDEPLOY}" \
    --appdir "${APP_DIR}" \
    --desktop-file "${APP_DIR}/usr/share/applications/${APP_ID}.desktop" \
    "${ICON_ARG[@]}" \
    --plugin gtk \
    --output appimage

echo "==> AppImage created successfully: ${LDAI_OUTPUT}"
