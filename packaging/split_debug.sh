#!/usr/bin/env bash
#
# Move the debug information of programs out of a package: each FILE loses it
# (its symbol names stay: a backtrace still names the functions), and ARCHIVE
# (.tar.gz) holds one FILE.debug for each, which gdb finds next to the
# program or with "symbol-file".
# Usage: ./packaging/split_debug.sh ARCHIVE FILE...
#
set -euo pipefail

ARCHIVE="$1"
shift
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "${WORK_DIR}"' EXIT

NAMES=()
for file in "$@"; do
    name="$(basename "${file}").debug"
    objcopy --only-keep-debug "${file}" "${WORK_DIR}/${name}"
    objcopy --strip-debug --add-gnu-debuglink="${WORK_DIR}/${name}" "${file}"
    NAMES+=("${name}")
done
tar -czf - -C "${WORK_DIR}" "${NAMES[@]}" > "${ARCHIVE}"
echo "==> Debug information: ${ARCHIVE}"
