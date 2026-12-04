#!/bin/sh
# cargo check of the Rust code, unit tests included, with the latest stable
# Rust and the minimum version of rust/Cargo.toml (rust-version): both must
# give no warning. Needs rustup with both toolchains
# (rustup toolchain install stable 1.77).
# Environment: BUILD_DIR (default build): the target folders go under it.
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BUILD_DIR=${BUILD_DIR:-build}
case $BUILD_DIR in /*) ;; *) BUILD_DIR=$ROOT/$BUILD_DIR ;; esac
MSRV=$(sed -n 's/^rust-version *= *"\(.*\)"/\1/p' "$ROOT/rust/Cargo.toml")
status=0
for v in stable "$MSRV"; do
    # LOOKIN_C_LIB_DIR: build.rs needs one, cargo check links nothing
    out=$(LOOKIN_C_LIB_DIR=/nonexistent cargo +"$v" check --offline --release --workspace --all-targets \
          --manifest-path "$ROOT/rust/Cargo.toml" --target-dir "$BUILD_DIR/msrv-$v" 2>&1)
    n=$(printf '%s\n' "$out" | grep -cE '^(warning|error)')
    echo "rust $v: $n warnings/errors"
    if [ "$n" -ne 0 ]; then
        printf '%s\n' "$out" | grep -A8 -E '^(warning|error)' | head -60
        status=1
    fi
done
exit $status
