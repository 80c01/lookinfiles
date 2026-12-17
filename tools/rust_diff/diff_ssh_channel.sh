#!/bin/sh
# Differential test of ssh_channel (docs/rust-port-status.md): the old C
# channel needs a link of its own, so ssh_link.c of <old> is built a second
# time with its functions and the channel's renamed c_*: that link drives
# the old C channel, the program's ssh_link the Rust one
# (tools/rust_diff/diff_ssh_channel.c runs both against two test servers).
#
# usage: tools/rust_diff/diff_ssh_channel.sh <old> <rounds> <seed>
#   <old>  the port's parent commit (<port commit>~1)
# Build first with the same BUILD_DIR (HAVE_LIBSSH): make -j"$(nproc)" BUILD_DIR=...
set -e
[ $# -eq 3 ] || { sed -n '2,10p' "$0"; exit 2; }
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
BUILD_DIR=${BUILD_DIR:-build}
case $BUILD_DIR in /*) ;; *) BUILD_DIR=$ROOT/$BUILD_DIR ;; esac
old=$1
out=$BUILD_DIR/difftest/ssh_channel
mkdir -p "$out"
cd "$ROOT"
git show "$old:src/core/ssh_link.c" > "$out/link_old.c"
# The old channel's get_type, and its GObject type names registered as
# "CSshChannel"... (diff_c_intern() of the test: G_DEFINE_TYPE names them
# through g_intern_static_string())
TYPES="-Dssh_channel_get_type=c_ssh_channel_get_type -Dg_intern_static_string=diff_c_intern"
# Every function of ssh_link.h and ssh_channel.h
names=$(cat src/core/ssh_link.h src/core/ssh_channel.h | grep -vE '^\s*(\*|/\*|#|typedef)' |
        grep -oE '\bssh_(link|channel)_[a-z0-9_]*\s*\(' | sed 's/\s*($//' | sort -u)
defs=$(for n in $names; do printf ' -D%s=c_%s' "$n" "$n"; done)
CF="$(make -s --no-print-directory BUILD_DIR="$BUILD_DIR" --eval 'print-flags: ; @echo $(ALL_CFLAGS)' print-flags) -I$BUILD_DIR -w"
gcc $CF $defs $TYPES -c "$out/link_old.c" -o "$out/c_link.o"
EXTRA_OBJS="$out/c_link.o" EXTRA_CFLAGS="$TYPES" \
    sh tools/rust_difftest.sh src/core/ssh_channel.c "$old" tools/rust_diff/diff_ssh_channel.c "$2" "$3"
