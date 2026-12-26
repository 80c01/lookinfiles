#!/bin/sh
# cargo check of the Rust code, unit tests included, with the latest stable
# Rust and the minimum version of rust/Cargo.toml (rust-version): both must
# give no warning. Needs rustup with both toolchains
# (rustup toolchain install stable 1.83).
# Each one checks the code without any build option and with all of them
# (LOOKIN_HAVE, rust/lookin/build.rs: the cfg branches of both sides).
# Then, when the target is installed (rustup target add --toolchain stable
# x86_64-pc-windows-gnu; it needs x86_64-w64-mingw32-gcc for the C code of
# the crates), the same for Windows (the program:
# the tests are for Unix) with the latest stable Rust
# and all its options: the Windows package builds the Rust code too.
# Environment: BUILD_DIR (default build): the target folders go under it.
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BUILD_DIR=${BUILD_DIR:-build}
case $BUILD_DIR in /*) ;; *) BUILD_DIR=$ROOT/$BUILD_DIR ;; esac
MSRV=$(sed -n 's/^rust-version *= *"\(.*\)"/\1/p' "$ROOT/rust/Cargo.toml")
ALL=$(sed -n 's/^    ("\([A-Z0-9_]*\)", .*/\1/p' "$ROOT/rust/lookin/build.rs" | tr '\n' ' ')
status=0
# cargo check links nothing: the GStreamer crates, asked for by the run with
# every option, only need the library names when pkg-config has none (as on
# the CI machine, which does not install GStreamer)
gst=""
if ! pkg-config --exists gstreamer-1.0 2>/dev/null; then
    for dep in GSTREAMER_1_0:gstreamer-1.0 GSTREAMER_BASE_1_0:gstbase-1.0 GSTREAMER_APP_1_0:gstapp-1.0 \
               GSTREAMER_VIDEO_1_0:gstvideo-1.0; do
        gst="$gst SYSTEM_DEPS_${dep%%:*}_NO_PKG_CONFIG=1 SYSTEM_DEPS_${dep%%:*}_LIB=${dep#*:}"
    done
fi
# The features of a list of build options (rust/lookin/Cargo.toml)
feats() { for o in $1; do printf 'lookin/%s ' "$(echo "$o" | tr A-Z a-z)"; done; }
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
# report <label> <log>: the count of warnings and errors, then the first ones
report() {
    n=$(grep -cE '^(warning|error)' "$2")
    echo "$1: $n warnings/errors"
    if [ "$n" -ne 0 ]; then
        grep -A8 -E '^(warning|error)' "$2" | head -60
        status=1
    fi
}
# The checks run at the same time, each version in a target folder of its own
# (its two runs share it: one after the other)
for v in stable "$MSRV"; do
    (
        i=0
        for have in "" "$ALL"; do
            i=$((i + 1))
            # LOOKIN_C_LIB_DIR: build.rs needs one, cargo check links nothing
            env $gst LOOKIN_HAVE="$have" LOOKIN_C_LIB_DIR=/nonexistent cargo +"$v" check --locked --release --workspace --all-targets \
                --features "$(feats "$have")" \
                --manifest-path "$ROOT/rust/Cargo.toml" --target-dir "$BUILD_DIR/msrv-$v" > "$TMP/$v-$i" 2>&1 ||
                echo "error: cargo check failed" >> "$TMP/$v-$i"
        done
    ) &
done
WIN=x86_64-pc-windows-gnu
# WebKitGTK is Unix only; VTE is there the built-in terminal, without the
# crate of the library (as the Makefile does)
WINALL=$(echo "$ALL" | sed "s/\bWEBKIT //")
WINFEATS=$(echo "$WINALL" | sed "s/\bVTE //")
if rustup +stable target list --installed 2>/dev/null | grep -qx "$WIN"; then
    # The -sys crates of glib, gio and gtk4 ask pkg-config for the libraries,
    # which a cross check has none of (and links nothing): name them instead
    sys=""
    for lib in glib gobject gio; do
        n=$(echo "$lib" | tr a-z A-Z)
        sys="$sys SYSTEM_DEPS_${n}_2_0_NO_PKG_CONFIG=1 SYSTEM_DEPS_${n}_2_0_LIB=$lib-2.0"
    done
    # system-deps key:library of the crates of gtk4 (gtk4, gdk4, gsk4,
    # graphene, pango, cairo, gdk-pixbuf)
    for dep in GTK4:gtk-4 GRAPHENE_GOBJECT_1_0:graphene-1.0 PANGO:pango-1.0 CAIRO:cairo \
               CAIRO_GOBJECT:cairo-gobject GDK_PIXBUF_2_0:gdk_pixbuf-2.0; do
        sys="$sys SYSTEM_DEPS_${dep%%:*}_NO_PKG_CONFIG=1 SYSTEM_DEPS_${dep%%:*}_LIB=${dep#*:}"
    done
    # The gtk-rs crates of the other libraries (pangocairo, GtkSourceView,
    # VTE, GStreamer)
    for dep in PANGOCAIRO:pangocairo-1.0 GTKSOURCEVIEW_5:gtksourceview-5 VTE_2_91_GTK4:vte-2.91-gtk4 \
               GSTREAMER_1_0:gstreamer-1.0 GSTREAMER_BASE_1_0:gstbase-1.0 GSTREAMER_APP_1_0:gstapp-1.0 \
               GSTREAMER_VIDEO_1_0:gstvideo-1.0; do
        sys="$sys SYSTEM_DEPS_${dep%%:*}_NO_PKG_CONFIG=1 SYSTEM_DEPS_${dep%%:*}_LIB=${dep#*:}"
    done
    # The -sys crates of the optional libraries: their folder, no pkg-config
    sys="$sys SQLITE3_LIB_DIR=/nonexistent"
    env $sys LOOKIN_HAVE="$WINALL" LOOKIN_C_LIB_DIR=/nonexistent cargo +stable check --locked --release --workspace --lib --bins \
        --features "$(feats "$WINFEATS")" \
        --target "$WIN" --manifest-path "$ROOT/rust/Cargo.toml" --target-dir "$BUILD_DIR/msrv-windows" > "$TMP/windows" 2>&1 ||
        echo "error: cargo check failed" >> "$TMP/windows"
fi
wait
for v in stable "$MSRV"; do
    report "rust $v, options []" "$TMP/$v-1"
    report "rust $v, options [${ALL% }]" "$TMP/$v-2"
done
[ ! -f "$TMP/windows" ] || report "rust stable, Windows, options [${WINALL% }]" "$TMP/windows"
exit $status
