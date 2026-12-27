#!/usr/bin/env bash
#
# Build a Debian package (.deb) for LookinFiles.
# Usage: ./packaging/debian/build_deb.sh [output_directory]
#
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/../.." && pwd)"
OUTPUT_DIR="${1:-${ROOT_DIR}/build}"

VERSION=$(sh "${ROOT_DIR}/tools/version.sh")
ARCH=$(dpkg --print-architecture 2>/dev/null || uname -m)
case "${ARCH}" in
    x86_64) ARCH="amd64" ;;
    aarch64) ARCH="arm64" ;;
esac

echo "==> Building LookinFiles v${VERSION} (${ARCH})..."
cd "${ROOT_DIR}"
make -j"$(nproc 2>/dev/null || echo 2)" PREFIX=/usr VERSION="${VERSION}"

PKG_DIR="${ROOT_DIR}/build/pkg-deb"
rm -rf "${PKG_DIR}"
mkdir -p "${PKG_DIR}"

make install DESTDIR="${PKG_DIR}" PREFIX=/usr VERSION="${VERSION}"

mkdir -p "${PKG_DIR}/DEBIAN"
mkdir -p "${PKG_DIR}/usr/share/doc/lookinfiles"

install -Dm644 "${ROOT_DIR}/LICENSE" "${PKG_DIR}/usr/share/doc/lookinfiles/copyright"
install -Dm644 "${SCRIPT_DIR}/changelog" "${PKG_DIR}/usr/share/doc/lookinfiles/changelog.Debian"
gzip -9 -n "${PKG_DIR}/usr/share/doc/lookinfiles/changelog.Debian"

mkdir -p "${OUTPUT_DIR}"
OUTPUT_DIR="$(cd "${OUTPUT_DIR}" && pwd)"
PROGRAM="${PKG_DIR}/usr/bin/lookinfiles"
MODULES=()
for module in "${PKG_DIR}"/usr/lib/lookinfiles/*.so; do
    [ -f "${module}" ] && MODULES+=("${module}")
done
"${ROOT_DIR}/packaging/split_debug.sh" "${OUTPUT_DIR}/lookinfiles_${VERSION}-1_${ARCH}.debug.tar.gz" \
    "${PROGRAM}" "${MODULES[@]}"

# The packages of the libraries the program is linked to, without which it
# does not start; those of the modules it opens when needed (the web engine)
# are only recommended. dpkg-shlibdeps wants a debian/control beside it
SHLIBS_DIR="${ROOT_DIR}/build/shlibdeps"
rm -rf "${SHLIBS_DIR}"
mkdir -p "${SHLIBS_DIR}/debian"
printf 'Source: lookinfiles\n\nPackage: lookinfiles\nArchitecture: any\n' > "${SHLIBS_DIR}/debian/control"
MODULE_ARGS=()
[ ${#MODULES[@]} -gt 0 ] && MODULE_ARGS=(-dRecommends "${MODULES[@]}")
SHLIBS=$(cd "${SHLIBS_DIR}" && dpkg-shlibdeps -O "${PROGRAM}" "${MODULE_ARGS[@]}")
DEPENDS=$(printf '%s\n' "${SHLIBS}" | sed -n 's/^shlibs:Depends=//p')
RECOMMENDS=$(printf '%s\n' "${SHLIBS}" | sed -n 's/^shlibs:Recommends=//p')
[ -n "${DEPENDS}" ] || { echo "Error: dpkg-shlibdeps found no dependency" >&2; exit 1; }

INSTALLED_SIZE=$(du -ks "${PKG_DIR}" | cut -f1)

cat <<EOF > "${PKG_DIR}/DEBIAN/control"
Package: lookinfiles
Version: ${VERSION}-1
Section: utils
Priority: optional
Architecture: ${ARCH}
Installed-Size: ${INSTALLED_SIZE}
Maintainer: 80c01 <noreply@github.com>
Depends: ${DEPENDS}
Recommends: openssh-client, gstreamer1.0-plugins-base${RECOMMENDS:+, ${RECOMMENDS}}
Description: Fast, keyboard-driven GTK 4 file explorer
 LookinFiles ("look in your files") is a keyboard-driven file explorer with
 GTK 4, featuring a rich preview panel, text editors in Notepad, Emacs or Vim mode,
 embedded terminal panes, search in files, Git status, and workspaces.
EOF

DEB_FILE="${OUTPUT_DIR}/lookinfiles_${VERSION}-1_${ARCH}.deb"

echo "==> Packaging .deb with dpkg-deb..."
dpkg-deb --build --root-owner-group "${PKG_DIR}" "${DEB_FILE}"

echo "==> Package successfully created: ${DEB_FILE}"
