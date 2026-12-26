# LookinFiles in Rust

LookinFiles is written in Rust since December 2026. It was ported from C one
module at a time, the application working at every commit; the tag `c-final`
is the last C version. The program is a Rust binary. Four files stay in C,
by choice: `src/core/ssh_relay_main.c` (the `main` of the Windows relay),
`src/media/jpeg_decode.c` (libjpeg's `longjmp` error handling and
version-dependent structures) and the two web engines
`src/preview/web_engine_webkit.c` and `web_engine_win.c` (WebKitGTK and
WebView2, which cannot be checked here). They keep the few headers they
include in `src/`, and call the Rust functions those headers declare (kept
`#[no_mangle] pub extern "C"` for them).

## Layout

| Path | What |
|---|---|
| `rust/Cargo.toml` | The workspace; its crates are pinned by `Cargo.lock` (see Crates below) |
| `rust/lookinfiles/` | The program: `main()` hands its arguments to `lookin_main()` (`rust/lookin/src/app/main_app.rs`); `build.rs` links `build/liblookin_c.a` and the libraries of pkg-config |
| `rust/lookin/` | The modules, `src/<dir>/<module>.rs`; a Rust library for the program, its unit tests (`tests/unit/`, docs/testing.md) and the benchmark tools (`examples/`, `src/tools/`), and a static library (`liblookin.a`) for the C files left (the WebKit module, the Windows relay) |
| `rust/lookin/src/glib.rs` | The GLib functions the modules call (memory handed to C comes from `g_malloc()`) |
| `rust/lookin/src/capi.rs` | The bindings of the C files left that Rust calls (`jpeg_decode`, the WebView2 engine) |

`make` builds the C files into `build/liblookin_c.a`, then runs
`cargo build --locked --release` (target folder `build/cargo/`) and copies
the program to `./lookinfiles`. Rust 1.83 or later is required to build (the
glib and gio crates 0.21; 0.22 needs 1.92): the `cargo` package of the
distribution when it is that recent (Debian 13 has 1.85, Fedora, Arch;
Ubuntu 24.04 has 1.75), else rustup (https://rustup.rs). `rust-version` in
`rust/Cargo.toml` says the same, and the CI builds the code with that
version: raise both together.

## Writing a module

Write idiomatic Rust: slices, `Option`, `Result` and enums in the signatures,
raw pointers only in the few functions that call a C library.

- A panic aborts (`panic = "abort"`): check the inputs (invalid UTF-8,
  negative sizes, an index past the end) rather than `unwrap()`; an
  `expect()` says why it cannot fail.
- Text is `&str` / `String`. A path, a file name or the content of a file is
  bytes, `&[u8]` / `Vec<u8>`: a name may not be UTF-8, and it may be the one
  of a file on a remote machine, which `std::path::Path` cannot hold on
  Windows. `glib::path_from_bytes()` gives the `Path` where a local file is
  opened, `glib::lossy()` the text to show.
- `CString` / `CStr` stay at the call of the C function, made there with
  `glib::cstring()` (it cuts at a NUL). A secret of ssh is the exception.
- An index, a date or a match that may be missing is an `Option`, never -1;
  a choice is an enum, never a number. A set of flags is a type of
  `bitflags!`; a key is a `gdk::Key`, its modifiers a `gdk::ModifierType`.
- What acts on a type is a method of it (`page.save_now()`, `item.bounds()`),
  written in the module of its feature; a module prefix (`canvas_page_...`)
  is only for functions of no type, those that take the `App` first and the
  constructors of a widget.
- What fails returns a `Result` with an error that says why:
  `glib::Error` for a file or GIO, `ParseError` (`core/parse_error.rs`) for a
  reader of a format, `BuildError` for a preview, `VimError`,
  `WorkspaceError`, `CheckoutError`. A new domain gets its own type, with
  `Display` and `std::error::Error`; never an `Option` of an error.
- The state of the application is split by domain (`core/app_types.rs`):
  `app.explorer`, `app.preview`, `app.editors`, `app.workspaces`,
  `app.frame` (the window), `app.pages`, `app.requests` (what an event asks
  for). A function that needs one domain is a method of it
  (`app.explorer.selected_row()`); the others take what they use (a `&Tab`),
  and the whole `App` only to emit an event or to act on several domains.
- Memory given to C and freed there with `g_free()` is allocated with
  `glib::strdup()` / `g_malloc()`; never hand it a `Box` or a `CString`.
- User-visible strings are translated with `gettext::tr("...")`
  (docs/translations.md). A translated format with numbers goes through
  `glib::printf_u()` (`g_strdup_printf()`, which keeps the positional `%1$u`
  of the translations).
- A build option (`HAVE_SQLITE` of the Makefile) is a cfg (`#[cfg(have_sqlite)]`):
  the Makefile passes the options it found in `LOOKIN_HAVE` and
  `rust/lookin/build.rs` turns each into a cfg and links the library the Rust
  code calls (its `OPTIONS` table: add the library there when a module starts
  calling one). Without `LOOKIN_HAVE` (cargo run by hand) no option is on.
- White space is the trap: `g_ascii_isspace()`, `g_strstrip()` and
  `g_strchomp()` do not take the vertical tab (`glib::is_space()`), while
  `isspace()` of `<ctype.h>`, `atoi()` and the leading blanks of
  `g_ascii_strtoull()` do (`glib::c_isspace()`).
- Copy the value of a GLib or GIO enum or flag from its header
  (`/usr/include/glib-2.0/gio/gioenums.h`), never from memory: a wrong
  `GSubprocessFlags` bit silences a pipe without any error. A constant of
  the project is defined once, in its module, and used from there.

## Lints and checks

- `make fmt` formats the code with rustfmt (`rust/rustfmt.toml`: 120 columns);
  `make check` fails on code it would change. A `// TRANSLATORS:` comment
  stays on the line just above its string, or xgettext does not see it.
  `git config blame.ignoreRevsFile .git-blame-ignore-revs` keeps the commits
  that only format out of `git blame`.
- `make check` runs `make clippy`: every default lint of clippy is an error,
  except the few listed in `rust/Cargo.toml` (`[workspace.lints.clippy]`),
  each with its reason. Fix the code rather than add an `#[allow]`; one that
  is needed says why.
- `tools/rust_msrv_check.sh` checks the code (about 20 seconds once warm)
  with the latest stable Rust, the minimum version, no build option, all of
  them, and the program for Windows. Run it after a change under
  `#[cfg(...)]` or to a C type: `c_long` and `c_ulong` have 32 bits there.
  It needs `rustup toolchain install stable 1.83`, `rustup target add
  --toolchain stable x86_64-pc-windows-gnu` and `x86_64-w64-mingw32-gcc`.

## Shared state: ownership and borrows

The whole application runs on the GTK thread and shares these values
(`core/app_types.rs`, their fields in `core/app_slots.rs`):

- `App` is `&'static AppData`. `main_window.rs` makes the only one with
  `AppData::new()`, which leaks it: it is copied into closures freely and is
  never freed (`main_app.rs` releases its members at exit). There is no raw
  pointer to it and no NULL: a place that may have none holds an
  `Option<App>`.
- `Tab` is `Rc<EditorTab>`. The lists of tabs own it; a function is lent a
  `&Tab`. A closure or object data holds a `Weak<EditorTab>`, never a `Tab`:
  a widget of the tab holding it strongly would be a cycle, and a closed tab
  would never be freed. Two tabs are the same one by `Rc::ptr_eq`.
- Fields change through shared references: `Cell`, `Slot` (a weak GObject),
  `Held` (a value owned), `Bytes`, `PageList`, `Ext`. Their getters return
  clones, so no borrow escapes. `ptr()` and `set_ptr()` are only for bodies
  that still call the C API of GTK; new code uses `get()`, `set()` and
  `is_set()`.
- A `RefCell` borrow (of a list of tabs as of any other) never lasts across a
  call out of the module. `for t in app.editors.tabs.borrow().clone()` keeps the
  borrow for the whole loop, as do the heads of `match`, `if let` and
  `while let`: take the snapshot with `let` first, or use `app.editors.open_tabs()`.
- A GTK handler is a closure capturing the `App` (and a `Weak` for a tab).

## Unsafe code

What is left of `unsafe` is mostly the boundary with the C libraries
(libssh, the terminal, the web engines). `make check` keeps it from growing:
`tools/unsafe_ratchet.py` counts, in each `.rs` file, the `unsafe` keywords,
raw pointer types, `extern "C" fn`, `static mut`, statics in a
`MainThreadCell` (removed: a global state is a `Mutex`, or a `thread_local!`
when only the main thread uses it) and `transmute`, and compares them with
`tools/unsafe_baseline.tsv`.

- A count above its line fails: write the new code without it (a closure of
  gtk4-rs rather than an `extern "C" fn`, `&str` / `String` rather than
  `*const c_char`, `thread_local!` with a `Cell` / `RefCell` rather than a
  `static mut`). Never hold a `RefCell` borrow across a call out of the
  module (GTK, a signal, `app_emit()`): the call may come back and borrow
  again, a panic that aborts the program.
- A count below its line fails too, so the gain is kept: run
  `make unsafe-baseline` and commit `tools/unsafe_baseline.tsv` with the
  change.
- `python3 tools/unsafe_ratchet.py summary` gives the totals by directory.
- A module that calls a C library (libgit2, libssh, GIO without a binding
  in gtk4-rs...) keeps those calls in a few private functions, each with its
  `// SAFETY:` comment; its public API takes and returns Rust types (slices,
  `String`, `Vec`, `Result`), never a raw pointer. A module with nothing of
  the kind starts with `#![forbid(unsafe_code)]`.
- The progress of the reduction (whole code, `MainThreadCell` statics, file
  parsers, layer 1, the layers above) is in [unsafe-progress.md](unsafe-progress.md), rewritten by
  `make unsafe-baseline`.


The crates of crates.io are allowed (since 2026-12-04). In use: `glib` and
`gio` (GObject types and GIO streams written in Rust: `glib::subclass`,
`gio::subclass`, instead of copying the GLib class structures by hand),
`libc` (`statvfs`, `getpwuid`, `struct stat`...) and `gtk4` (0.10, the one
of glib 0.21, feature `v4_12`: the widgets of stage 3; it brings gdk4,
gsk4, pango, cairo-rs, gdk-pixbuf and graphene).
`bitflags` (2, the one glib brings): sets of flags as types.
`git2` (0.20, without its default features, with `vendored-libgit2`):
libgit2 is built into the program, so every package gets the same version
(each `git2` takes one libgit2 version, and the distributions ship 1.7 to
1.9) and none needs the system's; it is built without HTTPS or SSH, unused
(fetch and push run the git command). Every libgit2 call goes through
`git2`: write no `extern "C"` block of `git_*` functions.

The crates of an optional library are optional too: each build option of
`rust/lookin/build.rs` (`OPTIONS`) has a feature of the same name in
lower case in `rust/lookin/Cargo.toml`, which brings its crates
(`sqlite` brings `rusqlite`). The Makefile passes the features of the
options found (`LOOKIN_HAVE`), and `build.rs` stops when the two disagree.
These crates link the system's library (pkg-config), never a copy of
their own: `rusqlite` (0.37, without default features, with `hooks`).
`pangocairo` (0.21, always: Pango text on cairo), `cairo-rs` (gtk4's own, taken for its `svg` and `png` features: the Canvas export, in the system's libcairo), and with their build
option `sourceview5` (0.10, `gsv`), `vte4` (0.9, `vte`), `gstreamer`,
`gstreamer-app` and `gstreamer-video` (0.24, `gstreamer`): the gtk-rs
bindings of the same glib 0.21, never two versions of glib.
`nix` (0.30, Unix only, the features named in Cargo.toml): the Unix system
calls (pty, fork, signals, poll, termios, users, file systems) without
`libc`'s raw pointers.

Not taken: `zstd-sys` (it links libzstd statically whenever `libzstd.a`
is installed: a copy of its own; parquet_codec keeps its two calls in a
small wrapper) and `pcre2` (another engine than GRegex: the regular
expressions stay GRegex, through the safe `glib::Regex` of the glib
crate).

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
5. `make deny` (`cargo install --locked cargo-deny`): no known vulnerability,
   an allowed licence. An advisory that does not reach the program goes in
   `ignore` of `rust/deny.toml` with the reason, and what keeps it true: a
   test, or the function refused by `rust/clippy.toml`.

## Progress

The port is finished (2026-12-14). How it went, module by module, the
differential tests, how a port was checked and the points left open:
[docs/rust-port-status.md](rust-port-status.md). The port's tooling
(`tools/rust_diff/`, `rust_difftest.sh`, the mutant and seed scripts) was
removed once the port was done; it stays in the git history (`ed2c5141`,
the merge of the port).
On 2026-12-18 the C unit tests became the suites of `rust/lookin/tests/unit/`
and the C tools Rust programs, and the headers of the ported modules were
removed (the last C version of each is at `c-final`).
