#!/bin/sh
# Differential test of a ported module (docs/rust-port-status.md): builds the
# old C of the module with the functions of its header renamed c_<name>,
# links it with the Rust library and runs a test comparing both.
#
# usage: tools/rust_difftest.sh <src/dir/module.c> <old> <test.c> [test args...]
#   <old>      a commit that still has src/dir/module.c (the port's parent:
#              <port commit>~1), or the path of a patched copy of the old C
#              (tools/rust_diff/<module>_old.c: C bugs cut off as the port does)
#   <test.c>   tools/rust_diff/diff_<module>.c
#
# Build first with the same BUILD_DIR: make -j"$(nproc)" BUILD_DIR=...
# Environment: BUILD_DIR (default build), EXTRA_OBJS (objects the test also
# needs, e.g. $BUILD_DIR/guide_resources.o for user_guide_search),
# EXTRA_LDFLAGS (e.g. -Wl,--wrap=vfs_spawn: the test's __wrap_vfs_spawn()
# replaces a function of a module both sides call), EXTRA_CFLAGS (for the
# old C only, e.g. -DSshChannel=CSshChannel: names its header does not
# declare as functions, such as GObject types).
set -e
[ $# -ge 3 ] || { sed -n '2,15p' "$0"; exit 2; }
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BUILD_DIR=${BUILD_DIR:-build}
case $BUILD_DIR in /*) ;; *) BUILD_DIR=$ROOT/$BUILD_DIR ;; esac
mod=$1; old=$2; test=$3; shift 3
case $test in /*) ;; *) test=$PWD/$test ;; esac
name=$(basename "$mod" .c)
hdr=$ROOT/${mod%.c}.h
out=$BUILD_DIR/difftest/$name
mkdir -p "$out"
if [ -f "$old" ]; then cp "$old" "$out/old.c"; else git -C "$ROOT" show "$old:$mod" > "$out/old.c"; fi
[ -f "$BUILD_DIR/cargo/release/liblookin.a" ] || { echo "build first: make BUILD_DIR=$BUILD_DIR"; exit 1; }
# A stale build would compare the old C with itself: the C library must not
# hold the module any more, and the Rust library must be newer than its sources
if ar t "$BUILD_DIR/liblookin_c.a" | grep -qx "$name.o" ||
   [ -n "$(find "$ROOT/rust/lookin/src" -name '*.rs' -newer "$BUILD_DIR/cargo/release/liblookin.a" | head -1)" ]; then
    echo "stale build: make BUILD_DIR=$BUILD_DIR first"; exit 1
fi
# The functions of the header: an identifier followed by ( in a declaration
defs=$(grep -vE '^\s*(\*|/\*|#|typedef)' "$hdr" | grep -oE '\b[a-z_][a-z0-9_]*\s*\(' | sed 's/\s*($//' | sort -u |
       grep -vE '^(if|for|while|return|sizeof|void|G_DEFINE_AUTOPTR_CLEANUP_FUNC)$' | sed 's/.*/-D&=c_&/' | tr '\n' ' ')
cd "$ROOT"
mk() { make -s --no-print-directory BUILD_DIR="$BUILD_DIR" --eval "print-$1: ; @echo \$($2)" "print-$1"; }
CF="$(mk flags ALL_CFLAGS) -I$BUILD_DIR -w"
LIBS="$(mk libs LIBS) $(mk syslibs RUST_SYSLIBS)"
gcc $CF $defs $EXTRA_CFLAGS -c "$out/old.c" -o "$out/old.o"
gcc $CF -c "$test" -o "$out/test.o"
gcc -o "$out/run" "$out/test.o" "$out/old.o" $EXTRA_OBJS $EXTRA_LDFLAGS \
    -Wl,--start-group "$BUILD_DIR/cargo/release/liblookin.a" "$BUILD_DIR/liblookin_c.a" -Wl,--end-group $LIBS
"$out/run" "$@"
