#!/bin/sh
# The differential tests of tools/rust_diff may not wrap (-Wl,--wrap) a
# function defined in Rust either: a call from Rust to Rust reaches the wrap
# only when rustc puts caller and callee in different codegen units, so such
# a replay passes or fails by chance (see tools/check_rust_wraps.sh for the
# unit tests). Record a real effect of the function instead, or wrap a C
# function it calls.
#
# The wraps of a harness: its __wrap_ functions and --wrap= flags (in the
# harness, the headers of tools/rust_diff it includes, and its replay
# command in docs/rust-port-status.md: the row starting with a backquote,
# not the log row, whose text tells the harness's history). Many harnesses
# were written while the functions they wrap were still C: their replay at
# the port's commit is sound, at HEAD it is not. So this script reports
# them and fails only with STRICT=1 (make check runs it without).
cd "$(dirname "$0")/.." || exit 1
rust=$(grep -rhoE 'pub (unsafe )?extern "C" fn [a-z_0-9]+' rust/lookin/src | sed -n 's/.*fn //p' | sort -u)
headers() { # the headers of tools/rust_diff a file includes, two levels down
    for h in $(sed -n 's/^#include "\([a-z_0-9]*\.h\)".*/\1/p' "$1"); do
        [ -f "tools/rust_diff/$h" ] || continue
        echo "tools/rust_diff/$h"
        for h2 in $(sed -n 's/^#include "\([a-z_0-9]*\.h\)".*/\1/p' "tools/rust_diff/$h"); do
            [ -f "tools/rust_diff/$h2" ] && echo "tools/rust_diff/$h2"
        done
    done | sort -u
}
report=
n=0
for f in tools/rust_diff/diff_*.c; do
    m=$(basename "$f" .c)
    m=${m#diff_}
    names=$({ cat "$f" $(headers "$f"); grep "^| $m | \`" docs/rust-port-status.md; } |
            grep -oE '__wrap_[a-z_0-9]+|--wrap=[a-z_0-9]+' | sed 's/^__wrap_//; s/^--wrap=//' | sort -u)
    hits=
    for w in $names; do
        echo "$rust" | grep -qx "$w" && hits="$hits $w"
    done
    [ -n "$hits" ] || continue
    n=$((n + 1))
    report="$report
  diff_$m.c:$hits"
done
[ -z "$report" ] && exit 0
echo "Differential tests wrapping functions now defined in Rust ($n; their replay at HEAD works by chance, see $0):$report"
[ "$STRICT" = 1 ] && exit 1
exit 0
