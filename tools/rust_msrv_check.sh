#!/bin/sh
# cargo check of the Rust code, unit tests included, with the latest stable
# Rust and the minimum version of rust/Cargo.toml (rust-version): both must
# give no warning. Needs rustup with both toolchains
# (rustup toolchain install stable 1.77).
# Each one checks the code without any build option and with all of them
# (LOOKIN_HAVE, rust/lookin/build.rs: the cfg branches of both sides).
# Then, when the target is installed (rustup target add --toolchain stable
# x86_64-pc-windows-gnu), the same for Windows with the latest stable Rust
# and all the options: the Windows package builds the Rust code too.
# Environment: BUILD_DIR (default build): the target folders go under it.
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BUILD_DIR=${BUILD_DIR:-build}
case $BUILD_DIR in /*) ;; *) BUILD_DIR=$ROOT/$BUILD_DIR ;; esac
MSRV=$(sed -n 's/^rust-version *= *"\(.*\)"/\1/p' "$ROOT/rust/Cargo.toml")
ALL=$(sed -n 's/^    ("\([A-Z0-9_]*\)", .*/\1/p' "$ROOT/rust/lookin/build.rs" | tr '\n' ' ')
status=0
for v in stable "$MSRV"; do
    for have in "" "$ALL"; do
        # LOOKIN_C_LIB_DIR: build.rs needs one, cargo check links nothing
        out=$(LOOKIN_HAVE="$have" LOOKIN_C_LIB_DIR=/nonexistent cargo +"$v" check --offline --release --workspace --all-targets \
              --manifest-path "$ROOT/rust/Cargo.toml" --target-dir "$BUILD_DIR/msrv-$v" 2>&1)
        n=$(printf '%s\n' "$out" | grep -cE '^(warning|error)')
        echo "rust $v, options [${have% }]: $n warnings/errors"
        if [ "$n" -ne 0 ]; then
            printf '%s\n' "$out" | grep -A8 -E '^(warning|error)' | head -60
            status=1
        fi
    done
done
WIN=x86_64-pc-windows-gnu
if rustup +stable target list --installed 2>/dev/null | grep -qx "$WIN"; then
    out=$(LOOKIN_HAVE="$ALL" LOOKIN_C_LIB_DIR=/nonexistent cargo +stable check --offline --release --workspace --all-targets \
          --target "$WIN" --manifest-path "$ROOT/rust/Cargo.toml" --target-dir "$BUILD_DIR/msrv-windows" 2>&1)
    n=$(printf '%s\n' "$out" | grep -cE '^(warning|error)')
    echo "rust stable, Windows, options [${ALL% }]: $n warnings/errors"
    if [ "$n" -ne 0 ]; then
        printf '%s\n' "$out" | grep -A8 -E '^(warning|error)' | head -60
        status=1
    fi
fi
exit $status
