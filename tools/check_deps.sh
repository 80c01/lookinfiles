#!/bin/sh
# Lists the libraries LookinFiles builds with (see the README requirements):
# GTK 4, libgit2 and Rust are required, the others enable optional features. Exits 1 when a
# required library is missing. Used by `make deps` and after each build.

PKG_CONFIG=${PKG_CONFIG:-pkg-config}
status=0

# check <pkg-config name> <minimum version or -> <feature> <Debian / Ubuntu package> <required|optional>
check() {
    if [ "$2" != "-" ]; then
        found=$($PKG_CONFIG --atleast-version="$2" "$1" 2>/dev/null && echo yes)
    else
        found=$($PKG_CONFIG --exists "$1" 2>/dev/null && echo yes)
    fi
    if [ "$found" = yes ]; then
        printf '  %-34s yes  (%s %s)\n' "$3" "$1" "$($PKG_CONFIG --modversion "$1")"
    else
        need=""
        [ "$2" != "-" ] && need=" >= $2"
        printf '  %-34s no   -> apt install %s  (%s%s)\n' "$3" "$4" "$1" "$need"
        [ "$5" = required ] && status=1
    fi
}

echo "Required:"
check gtk4            4.12 "GTK 4"                  libgtk-4-dev            required
check libgit2         1.1  "Git (libgit2)"          libgit2-dev             required
# Rust: its minimum version is rust-version of rust/Cargo.toml (docs/rust.md)
rust_min=$(sed -n 's/^rust-version = "\(.*\)"/\1/p' rust/Cargo.toml 2>/dev/null)
rust_ver=$(${RUSTC:-rustc} --version 2>/dev/null | cut -d' ' -f2)
if command -v "${CARGO:-cargo}" >/dev/null 2>&1 && [ -n "$rust_ver" ] &&
   [ "$(printf '%s\n%s\n' "$rust_min" "$rust_ver" | sort -V | head -n1)" = "$rust_min" ]; then
    printf '  %-34s yes  (rustc %s)\n' "Rust" "$rust_ver"
else
    printf '  %-34s no   -> apt install cargo, or https://rustup.rs  (rustc >= %s)\n' "Rust" "$rust_min"
    status=1
fi
echo "Optional features:"
if [ "${OS:-}" = Windows_NT ]; then
    printf '  %-34s yes  (built in, ConPTY)\n' "Embedded terminal"
else
    check vte-2.91-gtk4 - "Embedded terminal"      libvte-2.91-gtk4-dev    optional
fi
check gtksourceview-5 -    "Syntax highlighting"    libgtksourceview-5-dev  optional
check poppler-glib    -    "PDF preview"            libpoppler-glib-dev     optional
check sqlite3         -    "Database preview"       libsqlite3-dev          optional
check libarchive      -    "7z, RAR, xz, zstd, ISO" libarchive-dev          optional
check libzstd         -    "ZSTD Parquet pages"     libzstd-dev             optional
check libjpeg         -    "Fast JPEG photo preview" libjpeg-dev            optional
check libwebpdemux    -    "Animated WebP pictures" libwebp-dev            optional
if [ "${OS:-}" = Windows_NT ]; then
    if [ -f "${WEBVIEW2_DIR:-deps/webview2}/build/native/include/WebView2.h" ]; then
        printf '  %-34s yes  (WebView2 SDK)\n' "Browser tabs"
    else
        printf '  %-34s no   -> sh packaging/windows/fetch_webview2.sh  (WebView2 SDK)\n' "Browser tabs"
    fi
else
    check webkitgtk-6.0 -  "Browser tabs"           libwebkitgtk-6.0-dev    optional
fi
check gstreamer-video-1.0 - "Video audio / subtitle tracks" libgstreamer-plugins-base1.0-dev optional
check libssh          -    "Shared SSH connections" libssh-dev              optional
if command -v msgfmt >/dev/null 2>&1; then
    printf '  %-34s yes  (msgfmt)\n' "Translations"
else
    printf '  %-34s no   -> apt install gettext  (msgfmt)\n' "Translations"
fi
echo "Run time (not needed to build):"
for tool in ssh; do
    if command -v "$tool" >/dev/null 2>&1; then
        printf '  %-34s yes  (remote machines)\n' "$tool"
    else
        printf '  %-34s no   -> apt install openssh-client  (remote machines)\n' "$tool"
    fi
done
[ $status -ne 0 ] && echo "A required library is missing: the build cannot succeed."
exit $status
