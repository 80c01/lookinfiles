# LookinFiles in Rust

LookinFiles is written in Rust since December 2026. It was ported from C one
module at a time, the application working at every commit; the tag `c-final`
is the last C version. The program is a Rust binary; each module keeps the C
interface of its header, so the C unit tests and tools call it unchanged.
Four files stay in C, by choice: `src/core/ssh_relay_main.c` (the `main` of
the Windows relay), `src/media/jpeg_decode.c` (libjpeg's `longjmp` error
handling and version-dependent structures) and the two web engines
`src/preview/web_engine_webkit.c` and `web_engine_win.c` (WebKitGTK and
WebView2, which cannot be checked here).

## Layout

| Path | What |
|---|---|
| `rust/Cargo.toml` | The workspace; its crates are pinned by `Cargo.lock` (see Crates below) |
| `rust/lookinfiles/` | The program: `main()` hands its arguments to `lookin_main()` (`rust/lookin/src/app/main_app.rs`); `build.rs` links `build/liblookin_c.a` and the libraries of pkg-config |
| `rust/lookin/` | The ported modules, `src/<dir>/<module>.rs` as in `src/`; a static library (`liblookin.a`) for the C unit tests and tools, and a Rust library for the program |
| `rust/lookin/src/glib.rs` | The GLib functions the ported modules call (memory handed to C comes from `g_malloc()`) |

`make` builds the C objects into `build/liblookin_c.a`, then runs
`cargo build --locked --release` (target folder `build/cargo/`) and copies
the program to `./lookinfiles`. `make test` links each C unit test with
`liblookin.a`. Rust 1.83 or later is required to build (the glib and gio
crates 0.21; 0.22 needs 1.92): the `cargo` package of the distribution when
it is that recent (Debian 13 has 1.85, Fedora, Arch; Ubuntu 24.04 has
1.75), else rustup (https://rustup.rs). `rust-version` in `rust/Cargo.toml` says the same, and
the CI builds the code with that version: raise both together.

## Porting a module

How each module was ported (kept for the C files left, should one of them be
ported one day).

1. Write `rust/lookin/src/<dir>/<module>.rs` with the functions of
   `src/<dir>/<module>.h`, `#[no_mangle] pub extern "C"`, same names and
   types (`#[repr(C)]` for the structures of the header). Declare it in the
   `mod <dir>` of `rust/lookin/src/lib.rs`.
2. Delete `src/<dir>/<module>.c`; keep the header, which C still includes.
   The Makefile finds the Rust modules by their file name
   (`RUST_MODULES`): the test and tool rules drop their C object, and the
   build stops if a module is both in C and in Rust.
3. `make`, `make test`, `make check`: the C unit test of the module
   (`tests/test_<module>.c`) now tests the Rust code. Add Rust tests
   (`#[cfg(test)]`) for what the C test does not cover.
4. A panic aborts (`panic = "abort"`): a function called from C must not
   panic on any input C can give (NULL pointers, invalid UTF-8, negative
   sizes); check them as the C code did.

Memory: a string or block C frees with `g_free()` is allocated with
`glib::strdup()` / `g_malloc()`; never hand C a `Box` or a `CString`.

Calls into the C files left go through their bindings in
`rust/lookin/src/capi.rs` (a file at the top of `src/` is never taken for a
ported module). User-visible strings are translated with
`gettext::tr("...")`, the `_("...")` of C: `make pot` reads the Rust files
as C with the keywords `tr` and `ntr` (`ngettext()`: `ntr("%u key", "%u keys",
n)`), `tr_static` for a `const gchar*` returned to C and not freed, `ctr_static("context", "...")` for the same with a context (`C_()`), so write plain `"..."` literals on the line of the call, never
`tr(label)` of a variable (a helper takes the translated `&CStr`). A translated
format with numbers goes through `glib::printf_u()` (`g_strdup_printf()`, which
keeps the positional `%1$u` of the translations).

A build option of the C (`#ifdef HAVE_SQLITE`) is a cfg in Rust
(`#[cfg(have_sqlite)]`): the Makefile passes the options it found in
`LOOKIN_HAVE` and `rust/lookin/build.rs` turns each into a cfg and links the
library the Rust code calls (its `OPTIONS` table: add the library there when
a module starts calling one). Without `LOOKIN_HAVE` (cargo run by hand) no
option is on.

Behave as the C did, byte for byte. White space is the trap:
`g_ascii_isspace()`, `g_strstrip()` and `g_strchomp()` do not take the
vertical tab (`glib::is_space()`), while `isspace()` of `<ctype.h>`, `atoi()`
and the leading blanks of `g_ascii_strtoull()` do (`glib::c_isspace()`).
Copy the value of a GLib or GIO enum or flag from its header
(`/usr/include/glib-2.0/gio/gioenums.h`), never from memory: a wrong
`GSubprocessFlags` bit silences a pipe without any error. Before deleting
the C file, compare it with the port on random inputs: build
the old `.c` with its functions renamed (`-Dfoo=c_foo`), link it with
`liblookin.a` and check that both give the same results.

## Crates

The crates of crates.io are allowed (since 2026-12-04). In use: `glib` and
`gio` (GObject types and GIO streams written in Rust: `glib::subclass`,
`gio::subclass`, instead of copying the GLib class structures by hand),
`libc` (`statvfs`, `getpwuid`, `struct stat`...) and `gtk4` (0.10, the one
of glib 0.21, feature `v4_12`: the widgets of stage 3; it brings gdk4,
gsk4, pango, cairo-rs, gdk-pixbuf and graphene).

They are not in git: `rust/Cargo.lock` pins each version and checksum, the
build passes `--locked`, and cargo downloads them once into `~/.cargo`. The
source archive of `make dist` holds them (`rust/vendor`, `cargo vendor`, and
a `.cargo/config.toml` taking them from there), so the packages build from
it with no network; the Flatpak gets them from
`packaging/flatpak/cargo-sources.json`.

To add or update one:

1. Add it to `[dependencies]` of `rust/lookin/Cargo.toml`.
2. Resolve with versions that keep the minimum Rust version
   (`rust-version`): `cargo update`, run with `[resolver]
   incompatible-rust-versions = "fallback"` in your `$CARGO_HOME/config.toml`
   (cargo 1.84 or later; it picks the newest versions that support it).
3. `python3 tools/flatpak_cargo_sources.py`, and commit `rust/Cargo.lock`
   with `packaging/flatpak/cargo-sources.json`.
4. `tools/rust_msrv_check.sh`: the Windows check names the libraries of the
   `-sys` crates itself (`SYSTEM_DEPS_*`, no pkg-config for a cross check).

## Order

Foundation modules first (layer 1, pure helpers with unit tests), then the
shared types and helpers, then the features, the window chrome and the
entry point last (docs/architecture.md). A module is ported once the
modules it calls are, or calls the C ones through their header.

## Progress

The port is finished (2026-12-14). How it went, module by module, the
differential tests, how a port was checked and the points left open:
[docs/rust-port-status.md](rust-port-status.md). The port's tooling
(`tools/rust_diff/`, `rust_difftest.sh`, the mutant and seed scripts) was
removed once the port was done; it stays in the git history (`ed2c5141`,
the merge of the port).
