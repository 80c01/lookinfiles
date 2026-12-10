#!/bin/sh
# A unit test may not wrap (-Wl,--wrap) a function defined in Rust: a call
# from Rust to Rust goes through the wrap only when the linker sees it,
# which depends on how rustc splits the crate, so such a test passes or
# fails by chance. Test the real function, or wrap a C function it calls.
cd "$(dirname "$0")/.." || exit 1
rust=$(grep -rhoE '#\[no_mangle\]|pub (unsafe )?extern "C" fn [a-z_0-9]+' rust/lookin/src |
       sed -n 's/.*fn //p' | sort -u)
bad=$(awk '/^TEST_WRAP_test_/ { t = $1 } /^TEST_WRAP_test_|^\t-Wl/ { print }' Makefile |
      awk '/^TEST_WRAP_/ { t = $1 } { n = split($0, a, /--wrap=/); for (i = 2; i <= n; i++) { split(a[i], b, /[ ,\\]/); print t, b[1] } }' |
      while read -r t f; do echo "$rust" | grep -qx "$f" && echo "  $t wraps $f"; done)
[ -z "$bad" ] && exit 0
echo "Wraps of functions defined in Rust (they work by chance, see $0):"
echo "$bad"
exit 1
