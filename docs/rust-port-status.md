# Rust port: status and handoff

Where the port of [docs/rust.md](rust.md) stands, how to go on with it, and
how the work is checked. Written for the next agent (human or AI) that takes
it over; read docs/rust.md first, then this page. Update the **Log** at the
end with every module you port, in the commit of the port.

## State (2026-12-04)

- Branch `rust-port`; the handoff was written on top of `c199d84a`
  (Port parquet_view). Nothing is pushed: pushing waits for the owner.
- The packaging and CI changes for Rust (commits `964a05e5`, `9cd878da`, the
  `+` before the cargo commands of the Makefile for the jobserver) have not
  run on GitHub yet.
- 169 modules are ported (`ls rust/lookin/src/*/*.rs`, `canvas_doc_export.rs`
  being part of `canvas_doc`, `dunnet_world.rs` and `dunnet_consoles.rs` of
  `dunnet`, `preview_formats_docs.rs` of `preview_formats`,
  `archive_listing_libarchive.rs` of `archive_listing`,
  `lsp_protocol_parse.rs` of `lsp_protocol`), 74,777 lines of
  Rust; 311 C modules are left (147,342 lines).

### Stages

1. **Stage 1, in progress**: the modules with a unit test (`tests/test_<module>.c`)
   that use no GTK, GDK or `AppData`. 14 are left (7,390 lines), listed below.
2. Stage 2: the modules without a unit test and without widgets.
3. Stage 3: the widgets and the window (gtk4-rs and the other crates are
   allowed for the port since 2026-12-04, vendored with `cargo vendor` so the
   build stays offline; docs/rust.md must change with the first crate).

## How to port one module

One module per commit, subject `Port <module> to Rust`, no body but the
`Co-Authored-By:` trailer (AGENTS.md). The commit holds the `.rs`, the line
in `rust/lookin/src/lib.rs` (alphabetical inside its `pub mod <dir>`), the
deletion of the `.c` (`git rm`), the differential test
`tools/rust_diff/diff_<module>.c` and the line of the Log below.

1. Read the `.c`, its `.h`, its unit test and its callers
   (`grep -rn '<function>' src`).
2. Write `rust/lookin/src/<dir>/<module>.rs` (docs/rust.md, "Porting a module").
   Reuse `rust/lookin/src/glib.rs` (`cstr`, `strdup`, `take`, `cstring`,
   `strip`, `printf_u`, `printf_s`, `KeyFile`, `Regex`, `array_from`,
   `ptr_array_from`...), `capi.rs` (C modules not ported: `preview_doc`...)
   and the ported modules (`text_outline`, `data_tree`, `html_text`...).
3. Build into a folder of your own, all CPUs:
   `make -j"$(nproc)" BUILD_DIR=<dir> TARGET=<dir>/lookinfiles check`.
   It must end with `All tests passed.` and `Layering OK.`, no warning.
4. `tools/rust_msrv_check.sh` (with `BUILD_DIR`): 0 warnings with the
   latest stable Rust and with 1.77, the minimum version.
5. Differential test: write `tools/rust_diff/diff_<module>.c` (copy a
   close one: `diff_toml_view.c` for a text format, `diff_elf_info.c` /
   `diff_parquet_view.c` for binary files, `diff_card_view.c` for a
   `PreviewDoc`), run it with `tools/rust_difftest.sh` against `HEAD`
   (the `.c` is still there) on at least 20,000 random inputs or every real
   file at hand plus damaged copies, two seeds: **0 differences**.
   Damaged means random bytes replaced, inserted or removed (invalid
   UTF-8, NUL, control and syntax characters), not only cut files: the
   `damage()` function of `diff_xml_view.c` does it. Cuts alone never
   reach the invalid-UTF-8 paths.
6. Translatable strings: the msgids of the C (`_()`, `N_()`, `ngettext()`,
   `C_()`) and of the Rust (`tr`, `ntr`, `tr_static`, `ctr_static`) must be
   the same set:

   ```sh
   diff <(git show HEAD:src/<dir>/<m>.c | tr '\n' ' ' | sed -E 's/" +"//g' \
          | grep -oE '(N?_|ngettext|C_)\("[^"]*"(, *"[^"]*")?' \
          | sed -E 's/^(N?_|ngettext|C_)//; s/, +"/, "/' | sort -u) \
        <(tr '\n' ' ' < rust/lookin/src/<dir>/<m>.rs \
          | grep -oE '\b(tr|ntr|tr_static|ctr_static)\("[^"]*"(, *"[^"]*")?' \
          | sed -E 's/^(tr|ntr|tr_static|ctr_static)//; s/, +"/, "/' | sort -u)
   ```

   A `_()` of a variable in C (`_(label)` with the strings marked `N_()`)
   becomes a `match` of literal `tr("...")` calls; a string C passed to
   `_()` without marking it (`"URL"` in card_view) goes through `tr(variable)`
   so that it is not extracted.
7. `git rm src/<dir>/<module>.c`, `git add` the files above **by name**,
   check `git status --short` before committing (a staged deletion goes into
   whatever commit comes next), commit.

### The differential test

`tools/rust_difftest.sh <src/dir/module.c> <old> <test.c> [args]` compiles
the old C with every function of the header renamed `c_<name>`
(`-Dname=c_name`), links it with `liblookin.a` (the Rust code) and runs the
test, which calls both and prints the first differences. `<old>` is a commit
that still has the `.c`, or a patched copy of it when the C has a bug the
port fixes (`tools/rust_diff/pyc_info_old.c`: the same cut-off as the port,
so that the rest is still compared). Compare everything the caller can see:
return values, every field of the structures, the text **and** the spans,
fold points and paths of a `PreviewDoc`, the domain, code **and** message of
a `GError` (a wrong error code went unseen until a unit test caught it, see
the Log).

When the C has undefined behaviour (reads out of bounds, loops for ever,
allocates gigabytes), fix it in the port, say so in a comment and in the
Log, and exclude only those inputs from the test, or test against a patched
old C.

### Pitfalls met so far

- Copy the values of GLib/GIO enums from the headers
  (`/usr/include/glib-2.0/gio/gioenums.h`): `G_IO_ERROR_INVALID_DATA` is
  **35** (13 is `INVALID_ARGUMENT`). Values that differ between systems
  (`GSocketFamily`) are read at run time (cert_view).
- `g_ascii_isspace()` / `g_strstrip()` have no `\v`: `glib::is_space`;
  `isspace()`, `atoi()`, `strtoull()` have it: `glib::c_isspace`.
- C reads strings up to a NUL: a value C built with `g_strndup()`, `%s`,
  `%.*s` or `g_strdup()` stops at the first NUL; cut the Rust bytes there too.
- GRegex does not check its subject: PCRE2 reads past the end of invalid
  UTF-8 (the C read bytes after a line, or crashed). Validate first: a RAW
  regex (text_search), cleaned lines (task_parse) or invalid bytes replaced
  by 0x1A, which keeps the offsets (code_scan).
- `g_utf8_*` walk invalid UTF-8 by the lead byte (`g_utf8_next_char`); write
  the same walk instead of `str` methods, and keep invalid bytes.
- `g_array_sort()` / `g_ptr_array_sort()`: for equal keys call
  `g_array_sort` through FFI (fold_ranges, card_view) unless the keys can
  never be equal.
- Formats with `%g`, positional arguments (`%1$s`) or the locale: call
  `g_strdup_printf()` through FFI (`glib::printf_u`, `printf_s`).
- An empty Rust slice has a dangling pointer: pass `c"".as_ptr()` to C.
- `Option::then_some(x)` builds x even when false: use `then(|| x)` when
  building has an effect (a `Drop`).
- `tr()` takes literals only (see step 6); `make check` rejects colour
  literals even in Rust tests.
- Rust `#[test]` cannot call C functions (cargo test does not link
  `liblookin_c.a`): test pure Rust helpers there, the rest in the C test and
  the differential test.
- The `HAVE_*` options of the build (VTE, libarchive, sqlite, WebP...) are
  cfgs in Rust (`#[cfg(have_sqlite)]`, rust/lookin/build.rs): port both
  branches of an `#ifdef`; `tools/rust_msrv_check.sh` checks the code with
  no option and with all of them.
- Do not export a long `TMPDIR` during `make check`: the control socket path
  of `test_ssh_session` must stay under 100 characters.
- New `rustc` versions add lints (1.93: `dangerous_implicit_autorefs`): bind
  `let r = &*ptr;` instead of `(*ptr).field.method()`.

## What is left in stage 1

The modules behind build options are done (port both branches of each
`#ifdef HAVE_*`, as cfgs). Left (processes, sockets, asynchronous GIO; the
differential test needs fake servers or recorded sessions; one at a time,
the owner agreed on 2026-12-05):
ssh_channel (1163), ssh_link (1199), ssh_relay (1178),
ssh_session (743), sftp_client (1072). Read docs/remote-libssh.md before
any `ssh_*`.

Blocked (a prerequisite first):

| Module | Why |
|---|---|
| sysstat, sysstat_host, disk_remote | `statvfs`, `getpwuid`, `struct stat` and Windows APIs: needs the `libc` crate (vendored) |
| ssh_watch | a custom `GSource` and Windows `WSAPoll` |
| explorer_row | defines a GObject type |
| i18n | locale set-up, Windows code |
| ui_probe, file_type_icons, office97 | skipped earlier: look again before porting |
| profile | exports C-variadic functions (not stable Rust) |

## How the work is checked

The owner has the previous agent check what was done. For every commit
`Port <module> to Rust`, the checker:

1. Checks the commit: one module; `.rs`, `lib.rs`, the deleted `.c`, the
   differential test and its Log line; nothing else; the message format.
2. Rebuilds the commit in a clean `BUILD_DIR`: `make check` with no
   warning, `tools/rust_msrv_check.sh` with no warning.
3. Replays the differential test against `<commit>~1` with the seeds of the
   Log **and new ones**: 0 differences.
4. Reads the test: it calls both versions on the same inputs, compares
   every output (step "The differential test"), and its inputs reach the
   branches of the code (errors, limits, empty and huge inputs, damaged
   data). A test that compares little, or whose inputs never succeed, fails
   the review even with 0 differences.
5. Compares the msgids (step 6).
6. Reads the Rust: no panic on any input C can give (slicing, `unwrap`,
   arithmetic overflow in debug builds), `unsafe` blocks with a `SAFETY`
   comment, memory handed to C from `g_malloc()`, enum values from the
   headers, C bugs fixed and recorded.
7. Runs the unit test of every C caller of the module (`make test`).

## Replaying the differential tests

Build first (`make -j"$(nproc)" BUILD_DIR=$B`), then
`BUILD_DIR=$B tools/rust_difftest.sh <args>`. The first two numbers of each
test are the iterations and the seed.

| Module | Arguments |
|---|---|
| card_view | `src/formats/card_view.c e9c7a343~1 tools/rust_diff/diff_card_view.c 20000 7` (run with `TZ=Europe/Paris`, `America/New_York`, `UTC`) |
| cert_view | `src/formats/cert_view.c 3b5def10~1 tools/rust_diff/diff_cert_view.c 80 2 /etc/ssl/certs/ca-certificates.crt $C/*.pem $C/*.key $C/*.csr $C/rsa.der` with `C` made by `tools/rust_diff/make_certs.sh $C` |
| dap_protocol | `src/debug/dap_protocol.c 6f3cd610~1 tools/rust_diff/diff_dap_protocol.c 20000 1` |
| debug_launch | `src/debug/debug_launch.c 9cc874ed~1 tools/rust_diff/diff_debug_launch.c 2000 1` |
| elf_info | `src/formats/elf_info.c b658f24b~1 tools/rust_diff/diff_elf_info.c 40 2 $(ls /usr/bin/* \| head -60) $(ls /usr/lib/x86_64-linux-gnu/*.so* \| head -40) $B/*.o` |
| exif | `src/media/exif.c c7ee7d91~1 tools/rust_diff/diff_exif.c 20000 1` (third argument: a locale, e.g. `fr_FR.UTF-8`) |
| fold_ranges | `src/code/fold_ranges.c 32c6e13e~1 tools/rust_diff/diff_fold_ranges.c 30000 1` |
| html_grid | `src/markup/html_grid.c ec6af463~1 tools/rust_diff/diff_html_grid.c 30000 1` |
| image_theme | `src/theme/image_theme.c 0fb7a74f~1 tools/rust_diff/diff_image_theme.c 3000 1` |
| lsp_actions | `src/code/lsp_actions.c 43e158d4~1 tools/rust_diff/diff_lsp_actions.c 20000 1` |
| man_view | `src/formats/man_view.c 4f78758e~1 tools/rust_diff/diff_man_view.c 20000 1` |
| parquet_view | `src/formats/parquet_view.c c199d84a~1 tools/rust_diff/diff_parquet_view.c 1500 1 tests/fixtures/parquet/*.parquet tests/fixtures/preview/trips.parquet` |
| pyc_info | `src/formats/pyc_info.c tools/rust_diff/pyc_info_old.c tools/rust_diff/diff_pyc_info.c 20000 1` |
| task_detect | `src/tasks/task_detect.c 8d37b4ff~1 tools/rust_diff/diff_task_detect.c 3000 1` |
| task_parse | `src/tasks/task_parse.c 1d5f83bf~1 tools/rust_diff/diff_task_parse.c 3000 1` |
| tex_math | `src/markup/tex_math.c tools/rust_diff/tex_math_old.c tools/rust_diff/diff_tex_math.c 30000 1` |
| text_search | `src/search/text_search.c 9956b78b~1 tools/rust_diff/diff_text_search.c 2000 1` |
| toml_view | `src/formats/toml_view.c 8dcafe5a~1 tools/rust_diff/diff_toml_view.c 10000 4` |
| media_tags | `src/media/media_tags.c tools/rust_diff/media_tags_old.c tools/rust_diff/diff_media_tags.c 3000 1` + media files of the system (`find / -xdev -name '*.mp3' -o -name '*.ogg' ... -size -3M`); set `TMPDIR` |
| code_scan | `src/code/code_scan.c tools/rust_diff/code_scan_old.c tools/rust_diff/diff_code_scan.c 6000 1` + source files of the repository (`git ls-files '*.py' '*.sh' '*.rs' 'Makefile*'` and some `src/*.c`) |
| code_tags | `src/code/code_tags.c 4dbdbdf2 tools/rust_diff/diff_code_tags.c 6000 1` (no ctags needed: the test writes a fake one); set `TMPDIR` |
| code_index | `src/code/code_index.c <port>~1 tools/rust_diff/diff_code_index.c 300 1` (needs git; writes a fake ctags); set `TMPDIR` |
| org_doc | `src/org/org_doc.c <port>~1 tools/rust_diff/diff_org_doc.c 3000 1` |
| doc_writer | `src/office/doc_writer.c <port>~1 tools/rust_diff/diff_doc_writer.c 5000 1` |
| docx | `src/office/docx.c <port>~1 tools/rust_diff/diff_docx.c <dir> 1`, after `python3 -I tools/rust_diff/gen_docx.py <dir> 1500 1` |
| odt_reader | `src/office/odt_reader.c <port>~1 tools/rust_diff/diff_odt_reader.c <dir> 1`, after `python3 -I tools/rust_diff/gen_odt.py <dir> 1500 1` |
| odp_reader | `src/office/odp_reader.c <port>~1 tools/rust_diff/diff_odp_reader.c <dir> 1`, after `python3 -I tools/rust_diff/gen_odp.py <dir> 1500 1` |
| spreadsheet | `src/office/spreadsheet.c <port>~1 tools/rust_diff/diff_spreadsheet.c <dir> 1`, after `python3 -I tools/rust_diff/gen_sheets.py <dir> 3000 1` |
| theme_store | `src/theme/theme_store.c <port>~1 tools/rust_diff/diff_theme_store.c <empty dir> 1` with `EXTRA_OBJS=$B/theme_resources.o` |
| layout_store | `src/workspace/layout_store.c <port>~1 tools/rust_diff/diff_layout_store.c <empty dir> 1` |
| canvas_doc | `src/canvas/canvas_doc.c <port>~1 tools/rust_diff/diff_canvas_doc.c <empty dir> 1` |
| preview_summary | `src/preview/preview_summary.c <port>~1 tools/rust_diff/diff_preview_summary.c <empty dir> 1` |
| ipynb_doc | `src/jupyter/ipynb_doc.c <port>~1 tools/rust_diff/diff_ipynb_doc.c 6000 1 tests/fixtures/preview/analysis.ipynb tests/fixtures/jupyter/roundtrip.ipynb` |
| vt_screen | `src/terminal/vt_screen.c <port>~1 tools/rust_diff/diff_vt_screen.c 3000 1` |
| dunnet | `src/games/dunnet.c <port>~1 tools/rust_diff/diff_dunnet.c 3000 1` |
| preview_formats | `src/preview/preview_formats.c tools/rust_diff/preview_formats_old.c tools/rust_diff/diff_preview_formats.c <empty dir> 1 tests/fixtures <corpus>`, the corpus made of `python3 -I tools/rust_diff/gen_docx.py <corpus>/office 15 1` (and `gen_odt.py` 10, `gen_odp.py` 10, `gen_sheets.py` 15), `tools/rust_diff/make_certs.sh <corpus>/certs`, and a few system files (a TrueType font, an ELF program and library, a gzipped man page, a .mo catalog) |
| sqlite_view | `src/formats/sqlite_view.c <port>~1 tools/rust_diff/diff_sqlite_view.c <dir> 1`, the databases made by `python3 -I tools/rust_diff/gen_sqlite.py <dir> 300 1` (needs a build with SQLite) |
| webp_decoder | `src/media/webp_decoder.c <port>~1 tools/rust_diff/diff_webp_decoder.c 3000 1 <dir>/*.webp`, the files made with ImageMagick: `magick -size 7x5 xc:red still_lossy.webp`, `magick -size 9x4 plasma:fractal -define webp:lossless=true still_lossless.webp`, `magick -size 6x6 xc:none -fill '#0f08' -draw 'rectangle 1,1 4,4' -define webp:lossless=true alpha.webp`, `magick -delay 8 -size 5x4 xc:red -delay 12 xc:blue -delay 0 xc:green -delay 3 xc:yellow -loop 3 anim_loop3.webp`, `magick -delay 25 -size 16x12 plasma: plasma: plasma: -loop 0 -define webp:lossless=true anim_plasma.webp`, `magick -size 300x200 gradient:red-blue -quality 40 big.webp`, and docs/demo.webp (needs a build with WebP) |
| archive_extract | `src/formats/archive_extract.c <port>~1 tools/rust_diff/diff_archive_extract.c <dir> 1 <empty work dir>`, the archives made by `python3 -I -W ignore tools/rust_diff/gen_archives.py <dir> 600 1` (needs a build with libarchive) |
| archive_listing | `src/formats/archive_listing.c tools/rust_diff/archive_listing_old.c tools/rust_diff/diff_archive_listing.c 10 1 <empty work dir> <dir1> <dir2>`, `<dir1>` made by `python3 -I tools/rust_diff/gen_listing.py <dir1> 400 1`, `<dir2>` by `python3 -I -W ignore tools/rust_diff/gen_archives.py <dir2> 600 1` (the old C patched for its two bugs; needs a build with libarchive) |
| diagnostics | `src/core/diagnostics.c <port>~1 tools/rust_diff/diff_diagnostics.c 5000 1 <empty dir>` |
| dap_client | `src/debug/dap_client.c <port>~1 tools/rust_diff/diff_dap_client.c 300 1 <empty dir>` (runs `python3 tools/rust_diff/fake_dap_random.py`) |
| lsp_protocol | `src/code/lsp_protocol.c <port>~1 tools/rust_diff/diff_lsp_protocol.c 3000 1` |
| lsp_client | `src/code/lsp_client.c <port>~1 tools/rust_diff/diff_lsp_client.c 300 1 <empty dir>` (runs `python3 tools/rust_diff/fake_lsp_random.py`) |
| ipynb_kernel | `src/jupyter/ipynb_kernel.c <port>~1 tools/rust_diff/diff_ipynb_kernel.c 300 1 <empty dir>` (runs `python3 tools/rust_diff/fake_ipynb_bridge.py`) |
| vt_pty | `src/terminal/vt_pty.c <port>~1 tools/rust_diff/diff_vt_pty.c 300 1 <empty dir>` |
| deep_search | `src/search/deep_search.c <port>~1 tools/rust_diff/diff_deep_search.c 300 1 <empty dir>` with `EXTRA_LDFLAGS="-Wl,--wrap=vfs_is_remote,--wrap=vfs_spawn,--wrap=vfs_exec"` |
| git_mirror | `src/git/git_mirror.c <port>~1 tools/rust_diff/diff_git_mirror.c 300 1 <empty dir>` with `EXTRA_LDFLAGS="-Wl,--wrap=vfs_spawn,--wrap=vfs_exec"` |
| vfs | `src/core/vfs.c <port>~1 tools/rust_diff/diff_vfs.c 300 1 <empty dir>` |
| ssh_askpass | `src/core/ssh_askpass.c <port>~1 tools/rust_diff/diff_ssh_askpass.c 300 1` with `EXTRA_LDFLAGS="-Wl,--wrap=ssh_session_set_env"` |
| notebook | `src/formats/notebook.c 006c5b1c~1 tools/rust_diff/diff_notebook.c 20000 1 tests/fixtures/preview/analysis.ipynb tests/fixtures/jupyter/roundtrip.ipynb` |
| xml_view | `src/formats/xml_view.c 3d3b0e8f~1 tools/rust_diff/diff_xml_view.c 20000 1 $(ls /usr/share/mime/packages/*.xml /usr/share/glib-2.0/schemas/*.xml \| head -30)` |
| yaml_view | `src/formats/yaml_view.c 653923d2~1 tools/rust_diff/diff_yaml_view.c 20000 1` + YAML files of the system (`find / -xdev -name '*.yml' -size -200k`) |
| json_view | `src/formats/json_view.c $(git log --format=%h -1 --diff-filter=D -- src/formats/json_view.c)~1 tools/rust_diff/diff_json_view.c 20000 1 tests/fixtures/preview/sample.json tests/fixtures/preview/events.jsonl` + JSON files of the system (`find / -xdev -name '*.json' -size -300k`) |
| user_guide_search | `src/chrome/user_guide_search.c a6106f6b~1 tools/rust_diff/diff_user_guide_search.c 20000 1` with `EXTRA_OBJS=$B/guide_resources.o` |

The 95 modules ported before these were checked by their unit tests and by
differential tests that were not kept; writing them again is useful work
for a checker, starting with the formats that return a `GError`.

## Log

One line per module, newest last: module, commit, differential test run
(iterations or files, seeds), result, C bugs and what the port does about
them.

| Module | Commit | Differential test | C bugs |
|---|---|---|---|
| lsp_actions | 43e158d4 | 20,000 × 1 seed: 0 | |
| task_detect | 8d37b4ff | 3,000 × 2: 0 | |
| debug_launch | 9cc874ed | 2,000 × 2: 0 | |
| dap_protocol | 6f3cd610 | 20,000 × 2: 0 | |
| task_parse | 1d5f83bf | 3,000 × 2: 0 | |
| text_search | 9956b78b | 2,000 × 2: 0 | |
| exif | c7ee7d91 | 20,000 × 2, C and fr_FR locales: 0 | |
| fold_ranges | 32c6e13e | 30,000 × 2: 0 | |
| html_grid | ec6af463 | 30,000 × 2: 0 | infinite loop on a trailing `<table` without `>`: fixed, input excluded |
| image_theme | 0fb7a74f | 3,000 × 2: 0 | |
| man_view | 4f78758e | 20,000 × 2: 0 | read past the string after a trailing `\f` or `\f(B`: fixed, input excluded |
| pyc_info | c4f5835c | 20,000 × 2 against `pyc_info_old.c`: 0 | a tuple's announced size was allocated (32 GB for 6 bytes): the port stops at the end of the data |
| user_guide_search | a6106f6b | 20,000 × 3 + the real guide: 0 | |
| card_view | e9c7a343 | 20,000 × 2 × 3 time zones + 600 long files: 0 | |
| toml_view | 8dcafe5a | 10,000 × 6 seeds × 3 views: 0 | read one byte past a cut string ending in `\`: clamped, input excluded |
| elf_info | b658f24b | 240 real files + ~8,000 damaged copies (32-bit and big-endian forced): 0 | |
| cert_view | 3b5def10 | CA bundle (140), generated keys and requests + ~15,000 damaged copies: 0 | |
| (fix) | 440a9456 | | pyc_info, toml_view and cert_view returned `G_IO_ERROR_INVALID_ARGUMENT` (13) instead of `INVALID_DATA` (35); their tests compared messages only |
| parquet_view | c199d84a | 6 files + 18,000 damaged copies × 2 seeds, error codes compared: 0 | |
| notebook | 006c5b1c | 20,000 × 2 seeds + 2 fixtures (40 damaged/cut each): 0 | |
| xml_view | 3d3b0e8f | 20,000 × 2 seeds × 3 views + 32 files (10 cut each): 0 | |
| yaml_view | 653923d2 | 20,000 × 2 seeds × 3 views + 8 files (10 cut each): 0 | infinite loop on a NUL byte inside `[...]` / `{...}` (`strchr` matches `'\0'`): fixed |
| (review) | 767683ea | notebook, xml_view, yaml_view checked; their tests now also damage bytes (300 copies per file): 0 with 31 XML and 40 YAML system files × 2 seeds | `preview_text_width()` (C, preview_doc.c) trusted the length of an invalid UTF-8 lead byte and read past the NUL ("@m\xE2x"): tree columns of damaged keys came out wrong; fixed, one column per invalid byte |
| json_view | 2290af61 | 20,000 × 2 seeds × 4 views + the whole JsonValue API on every node; 62 JSON files (2 fixtures + 60 of the system) cut and damaged (300 copies each): 0 | |
| tex_math | 988cc899 | 30,000 random formulas × 2 seeds against `tex_math_old.c` (every command and environment, damaged bytes): 0, ~350,000 nodes compared | `g_utf8_next_char()` after `\`, in a raw group and in a delimiter, and `g_utf8_strlen()` in `tex_math_to_text()`, stepped past the NUL after an invalid first byte (`\\\xF0` at the end) and read past the string: the port stops at the NUL, `tex_math_old.c` is patched the same way (the unpatched C differs on those inputs only) |
| media_tags | 8ed47563 | 3,000 + 6,000 synthetic files (ID3v2.2–2.4 + MPEG + Xing, ID3v1, FLAC, Ogg Opus / Vorbis / Theora, MP4, WAVE; a third damaged) and 40 media files of the system × 41 (whole and damaged), 2 seeds, against `media_tags_old.c`: 0 | `parse_flac(d + tag, len - tag)` with a tag longer than the data read gigabytes past the buffer: an empty FLAC part; an MP4 box size past 2^63 moved the position back (endless loop): the read stops; a version 1 `mvhd` shorter than 24 bytes read uninitialised moov bytes: zeros (`media_tags_old.c` patched the same way) |
| code_scan | 4dbdbdf2 | 6,000 + 12,000 random sources of every scanned language (comments, docstrings, Go and Rust blocks, Makefile targets; a quarter damaged, NULs included) in a random language, and 215 files of the repository (Rust, shell, Python, C) in each line-scanned language, 2 seeds: all symbols, symbols of one name, local definition, doc comments (random lines and every symbol), calls, parameter ranges; about 40,000 symbols, 0 differences | GRegex matched lines that are not valid UTF-8 (undefined in PCRE2): a name could end past the line (bytes of the next lines in the symbol) or the scan crashed; found by the code_index test, fixed in the commit after code_tags: invalid bytes become 0x1A for the match, `code_scan_old.c` patched the same way and the test replayed (2 × 12,000 + the lines that crashed), 0 differences |
| code_tags | 37f95f2e | 6,000 tag lines × 2 seeds (generated, a quarter damaged) through `code_tags_parse_line()`, then two indexes (C and Rust) through 600 rounds of updates of a folder (files changed, removed, twice, a folder, ctags failing) served by a fake ctags script: stats, lookups, searches with kinds and limits, counts with skipped paths, the cache files byte for byte, reloaded (also damaged); `code_tags_program()` with the fake in PATH; about 4,400 index hits, 0 differences | none (the files, names and stat tables stay GHashTables changed by the same calls, so their iteration order, which a search limit and the cache file show, is the same) |
| code_index | 271602d7 | 300 generated projects × 2 seeds (sources of several languages from random tokens, hidden, build and nested folders, a symbolic link, a git repository half of the time with a .gitignore and untracked files): project root, listings (families, all, some with a keep function and limits), definition lookups (origin, open buffers, a ctags index from a fake ctags, ctags failing), references, symbol searches with kinds, limits and kind counts, a cancelled GCancellable sometimes; about 9,000 files, symbols and references, 0 differences | none (the walk of a root longer than a built path no longer steps past its end); the test found the invalid UTF-8 bug of code_scan, fixed just before |
| org_doc | 565e2a9a | 3,000 + 8,000 random Org documents (headings with keywords, priorities and tags, planning lines with repeaters, drawers, clocks, lists, links, blocks, #+TODO / #+STARTUP / #+TAGS) × 2 seeds: about 71,000 random commands on a C and a Rust copy (every line, cursor, result, message and swap after each) and the queries (structure, folds, tags, links, columns, configuration); 2.5 million comparisons, 0 differences | none on what the editor passes (a cursor on a line); the C wrote outside the array for a cursor past the last line, which the test no longer gives. org_list.c stays C (both sides share it) |
| doc_writer | d77ed01c | 5,000 + 15,000 random writers × 2 seeds: the same calls (runs with random formatting, control characters, invalid UTF-8 and capitals; pictures; paragraphs with labels and layouts; page breaks; tables with nested tables, spans, header rows and wrapped wide text) on a C and a Rust writer; models, lengths, contents and text views compared, each model also drawn by the other side (about 19,800 views with tables); doc_writer_page() and doc_page_setup_fix() on random values (NaN, infinities); 850,000 comparisons, 0 differences | none. The model keeps its C layout and GLib allocations (doc_pages.c and the readers read it) |
| docx | 13c0c2d4 | 1,500 + 4,000 random .docx files (tools/rust_diff/gen_docx.py: several relationships of one type, external and missing targets, styles with basedOn chains, numbering, direct properties, text, tabs, breaks, symbols, math, hyperlinks, PNG / EMF / VML pictures, tracked deletions, field codes, nested tables with spans and header rows, sections with page setup, headers and footers, core properties, broken XML, missing parts) × 2 seeds, previewed by both with random text limits, names and page or text views: the documents (text, spans, images with a hash of their pixels) or errors, and docx_is_document(); about 16,500 comparisons (3,400 page views, 13,700 images), 0 differences; a mutation of the Rust (another hyphen) gives 1,722 | none. docx_styles.c stays C. The relationships stay a GHashTable: its order picks the first one of a type |
| odt_reader | 07371733 | 1,500 + 4,000 random .odt files (tools/rust_diff/gen_odt.py: paragraph and text styles with parents and defaults, font faces, sizes, weights, positions, colours, alignment, margins, page breaks, headings, spans, links, spaces, tabs, line breaks, pictures, text boxes, notes, lists with bullets, numbers, label alignment, start values and continued numbering, tables with header rows, groups, repeated, spanned and covered cells, sections, master pages with layouts, headers and footers, meta.xml, broken parts) × 2 seeds: the page views and the models of odt_reader_read() (text views of body, header and footer, page setup, title, author, truncation) or errors; about 12,800 comparisons (3,300 page views), 0 differences; a mutation of the Rust (list label width) gives 500 | none. odp_styles.c stays C |
| odp_reader | 8ee7ea86 | 1,500 + 3,500 random .odp files (tools/rust_diff/gen_odp.py: master pages with layouts, backgrounds and field frames, pages with backgrounds, display flags and declarations, frames with text, pictures, tables or nothing, rectangles, ellipses, lines, connectors, polygons, paths, custom shapes with equations and mirrors, groups, draw:transform with every operation and garbage, graphic, presentation and drawing-page styles with fills, gradients, bitmaps, strokes, shadows, padding, notes, titles, broken parts) × 2 seeds: the whole slide model (16,400 slides, 79,500 shapes, 5,600 paths, every field, paragraphs, runs, tables, pictures by hash) or errors, and the previews with random slides drawn; 6,200 comparisons, 0 differences (NaN printed without its sign: which NaN an operation passes on is the compiler's choice); a mutation of the Rust (default line colour) gives 636 | none. odp_styles, odp_geometry, odp_text and slide_render stay C; the Rust shares the struct definitions of pptx.rs (Slide, SlideDeck) and odt_reader.rs (OdpNode, OdpStyles, OdpCascade, OdpList) |
| spreadsheet | d1a0b183 | 3,000 + 5,000 random workbooks (tools/rust_diff/gen_sheets.py: .xlsx with sheets with or without r:id, relationships present, missing or wrong, shared strings with rich and phonetic runs, custom and builtin number formats, cell types, references, skipped rows, columns past the limit; .ods with nested tables, repeated rows and cells, covered cells, spaces, tabs, line breaks; broken parts) × 2 seeds with random sheet and row limits: every sheet and cell (6.9 million cells) or errors, the previews (and each side's preview of the other's workbook, as xls_reader builds them), a workbook built as xls_reader does; 800,000 number formats on random values (NaN, infinities, subnormals, dates) with builtin ids and listed or random codes; 40,000 column names and indexes; 903,000 comparisons, 0 differences; a mutation of the Rust (thousands every 4 digits) gives 30,199 | none. Sheet and Workbook stay repr(C) GLib allocations: xls_reader.c fills them |
| theme_store | 5c852b48 | 60,000 random INI texts parsed (groups, keys, colours, fonts and sizes valid or not, comments, garbage lines; themes or errors); 800 directories of random theme files (names colliding with the built-in and bundled themes, parse errors, a directory named .ini) listed with their errors; 12,800 random names applied from the same palette and fonts (result, error, dark, every palette colour, fonts, icon set, the current theme as INI), 66 of them through a user parent; themes saved under random names (slugs, a file in the way); 6,000 theme.ini files with random choices and fonts read and written; 200,000 icon set names; 298,000 comparisons, 0 differences; a mutation of the Rust (inheritance chain applied from the theme instead of its root) gives 33 | none. Theme and FontChoice stay repr(C) GLib allocations (themes.c reads them); the built-in themes keep their colour literals, so tools/check_layers.sh allows them in theme_store.rs as in theme_store.c |
| layout_store | 438d9d6c | × 2 seeds: 120,000 random terminal pane trees (nested, broken, odd fractions and tab counts; 24,300 valid) parsed, printed and counted; 120,000 tool tab texts normalized, added to and searched; 120,000 editor grids (huge sizes and file counts too); 80,000 random layouts (NaN and out-of-range shares) summarized, tested for customization, sized, made Auto with random rules, copied, written to and read back from key files; 8,000 random layouts.ini files read by group, loaded, loaded as default, with presets, edited (put, remove, find) and saved; 1.24 million comparisons, 0 differences; a mutation of the Rust (Auto share of the editor panel 0.41) gives 24,241 | none. SavedLayout and TermLayoutNode stay repr(C) GLib allocations (session.c, workspace.c, layouts.c use them); layout_history_stack.rs and session_store.rs now use the Rust definitions instead of declaring them |
| canvas_doc | 9c3d57b4 | × 2 seeds: 40,000 random page.xml texts (nested and unknown spans, styles, ',' decimal points, repeated and missing ids, bad crops and points, tables with odd sizes and stray cells, truncated and cut by length; 32,000 valid, 800,000 blocks) parsed with every field compared, edited at random (blocks added, cells, rows, columns and widths, runs, removal, raising, fields set directly), written to XML and read back by both, exported to Markdown; 20,000 documents built from empty; 200,000 angles; 1,500 notes created, saved, loaded, exported twice, pruned and deleted in twin directories; 511,000 comparisons, 0 differences; mutations of the Rust (straight-angle threshold 359.9: 49; runs split every 3 characters: 50,366) | none. CanvasBlock and CanvasDoc stay repr(C) GLib allocations (the canvas views use their fields); the Markdown export is the child module canvas_doc_export.rs, to keep canvas_doc.rs under 1,200 lines |
| preview_summary | 3f86e179 | × 2 seeds: 3,000 random remote machines, local machines, disks, remote disks, WSL distributions, containers and saved searches (NULL, empty and odd fields); 3,000 random explorer row trees (notebooks, bookmark folders, trash, machine lists, placeholders, Pango badges, bookmarks to saved searches present, broken or missing) summarized row by row; 43 Canvas notes (every block kind, empty, broken, too large, a file, missing); every line (kind, text, detail, glyph, file icon), the item widths at every index and the plain text: 720,000 lines, 92,000 comparisons, 0 differences; mutations of the Rust (a trash shortcut key: 2,262; folder item counts: 178; shape count shown from 2: 2,530); xgettext finds the same strings, contexts and translator comments as in the C | none. ExplorerRow is read through a repr(C) copy of its first fields (after the GObject header) and the explorer_row_* functions; RemoteMachine is a repr(C) copy of remote_store.h. build.rs now links pango-1.0 (pango_parse_markup; the unit-test binary would not link through gtk-4) |
| ipynb_doc | 28ed8c23 | × 2 seeds: 6,000 random notebooks (nbformat 4.0-4.5 and wrong ones, cut by length; cells of every type, odd and non-object ones; streams, errors, rich outputs with HTML (static and scripted), Markdown, PNG/JPEG/GIF/SVG, formulas, text; attachments, folding metadata, unknown members, escapes) and the two fixture notebooks × 200, each edited by up to 30 random operations of every kind (sources, types, outputs cleared and appended, flags, cells inserted, removed, taken, put, copied, pasted, merged, moved, split, counts, kernel info), GLib's random generator seeded alike for the cell ids; after every 4 steps the JSON, kernel fields and every cell (type, source, Markdown, count, flags, key, outputs at several line limits, images by checksum): 94,000 steps, 102,000 comparisons, 0 differences; mutations of the Rust (an empty attachments object not merged: 19; \\u escapes in capitals: 7,522; streams merged across names: 186); xgettext finds the same strings | none. The notebook is a Rust tree (IpynbDoc and IpynbCell are opaque to C); ipynb_doc_kernel_name() returns a copy kept for the program (the C pointed into the tree) |
| vt_screen | 7bd57c35 | × 2 seeds: 3,000 terminal sessions (sizes from 0 × 0 up, scrollback capacities from none to 30 lines) fed random output in random chunks, each feed cut at a random byte (text in several scripts, wide and zero-width characters, broken and overlong UTF-8, C0 and C1 controls, CSI with every final byte, empty, huge and too many parameters, private and intermediate bytes, SGR 256 and RGB colours, OSC titles ended by BEL or ST, long and with NUL, DCS/APC/PM/SOS strings, charsets and line drawing, CAN/SUB), resized at random between feeds; after every half feed the changes, size, scrollback, scrolled count, cursor, modes, title, reply, every cell of the screen and scrollback and four texts: 75,000 feeds, 44 million cells, 155,000 comparisons, 0 differences; mutations of the Rust (a wide character cut by an erase kept: 145; colours clamped to 254: 3; no scrollback taken back when growing: 16,774) | none. The screen, the alternate screen and the scrollback ring are Rust vectors (VtScreen is opaque to C); vt_screen_line() points into the line's cells, valid until the next feed or resize, as in C |
| dunnet | 23c37afd | × 2 seeds: 3,000 games each replaying the walkthrough of tests/test_dunnet.c with random detours (commands from a vocabulary reaching every branch; at a console prompt mostly the words of that console: login, the VAX shell, FTP, rlogin, the DOS prompt; random verb + object + target phrases, random bytes, odd case and spacing, NULL lines, probes of the room, skipped steps, resets, NULL states); after every command the response, prompt, password and game-over flags and score: 479,000 commands, 1.45 million comparisons, 40-45 games won with 100 points, 0 differences; mutations of the Rust (moves counted twice: 45; a maze exit changed: 282; FTP keeping binary mode: 262; `/` listed as `/usr`: 2; the sauna dial read at level 2: 7 over 3,000 games; ',' no longer splitting object words: 21 over 3,000 games) | none. DunnetState is a Rust struct (opaque to C); g_strstrip() is matched without `\v`, as g_ascii_isspace() |
| preview_formats | 3b9fd52a | × 2 seeds: 215 files (the fixtures, 50 random office documents, 15 certificates and keys, system fonts, ELF files, a man page and a catalog, and 90 files the test writes: CSV and TSV of up to 1,300 rows and 120 columns, logs up to 400 kB, diffs, JSON / XML / TOML / YAML, calendars, contacts, desktop entries, man pages, catalogs, notebooks, RTF, gzipped files with and without their name, mailboxes up to 1,100 messages, Thunderbird indexes, binaries behind the magic of each binary format, empty files), each read twice by preview_format_build_file() (random text limits, raw views, names) and four times by preview_format_build() (kind detected or any kind, names, sizes, heads and texts cut or absent, pages, raw, zoom, whole, fold levels), every field of the documents (text, spans, images, folds, paths, layout, pages, font files) or the errors (domain, code, message); 3,000 hex dumps, sizes and the registry of every kind: 7,500 documents, 1,000 errors, 1.35 million spans, 0 differences; mutations of the Rust (CSV rows shown 999: 1; directories as symlinks: 9; logs not scrolled to the end: 25; the hex ASCII column moved: 2,965; no text read past the sniffed bytes: 3; notebooks not read from the file: 13; ELF labels 13 wide: 16; mailbox rows 499: 2; a font sample size: 7; mork names cut at 5: 5; DER as PEM: 8; the notebook kernel separator: 13; the sheet names separator: 58); translations identical (99 strings and their TRANSLATORS comments) | a CSV whose first row (its header) is shorter than its widest row: preview_table_set_header() read the header's n_cols cells past the end of the row (crash); the port passes the missing cells as empty, `preview_formats_old.c` does the same. A mork test read 17 bytes of a 16-byte file (a NUL of the mapping): the port needs 17 bytes. Workbook and Sheet fields read here are `pub(crate)` in spreadsheet.rs |
| sqlite_view | ca1c7cd6 | × 2 seeds: 300 random databases each (0 to 7 tables and views with odd names: quotes, spaces, tabs, non-ASCII, `sqlite_` look-alikes; every column type, NULLs, blobs up to 3 kB, long text, newlines, invalid UTF-8 stored as text, empty tables, 49 to 120 rows, WITHOUT ROWID, CREATE statements with tabs, CR LF and over 160 characters, a recursive view too slow to count; WAL, UTF-16, user versions and application ids; a sixth cut or damaged; file names with spaces, `?`, `#`, `%`), each read with its 4 kB head and a cut one, plus a missing file, a NULL head and 20,000 random headers behind the magic: the header fields, the preview (text, spans) and the errors (domain, code, message): 1,204 previews, 21,204 comparisons, 0 differences; mutations of the Rust (SQL cut at 159: 2; 2 tables shown: 265; `"` not doubled in names: 240; the blob label: 406; UTF-16 byte order: 93; WAL from one byte: 1,439; "many" for slow counts: 74; CR not flattened: 216; the open error code: 1; page size 1 not 65536: 396); translations identical | none. First module behind a build option: `#[cfg(have_sqlite)]`, sqlite3 linked by build.rs (OPTIONS) |
| webp_decoder | 89a601db | × 2 seeds: 8 WebP files (still lossy, lossless, alpha, animations with short, zero and long delays, loop counts, disposal, a 300 × 200 picture, docs/demo.webp) and 3,000 random copies of each small one (cut, random bytes, VP8X canvas sizes up to past WEBP_MAX_PIXELS, ANIM loop counts, ANMF durations, offsets and sizes, RIFF sizes), with and without a delay pointer: detection, decoder made or not, size, frame and play counts, every frame (made or not, delay, SHA-1 of the RGBA canvas); 20,000 random heads (a third one byte off the magic): 6,500 decoders, 10,000 frames, 62,000 comparisons, 0 differences; mutations of the Rust (short delays from 10 instead of 11: 9; 90 ms instead of 100: 706; delays from the start: 475; a pixel limit of 600: 704; play count as frame count: 686; the magic read on 3 bytes: 70); two mutations are equivalent (libwebp gives no zero canvas once WebPGetInfo accepts the file; WebPAnimDecoderGetNext fails past the last frame without WebPAnimDecoderHasMoreFrames); no translated strings | none. WebpDecoder is a Rust Box (opaque to C); WebPAnimDecoderNew is inline in webp/demux.h: the port calls WebPAnimDecoderNewInternal with ABI 0x0107 (the library checks the major version only); the getters give 0 for NULL (the C crashed); build.rs links webpdemux and webp |
| archive_extract | d9cfea98 | × 2 seeds: 600 random archives each (ZIP stored and deflated, empty, behind a script so that libarchive reads them, written as a stream, with uncompressed sizes smaller than their data; tar plain, gzip, bzip2, xz in GNU, PAX and ustar; files of 0 to 300 kB, directories, symbolic and hard links, FIFOs, names with "./", "..", backslashes, colons, non-ASCII and invalid UTF-8, duplicates; a sixth cut or damaged; files that are not archives) and every name of each plus absent ones, extracted with random size limits, cancelled or NULL cancellables, NULL errors, destinations under a file, on a directory or nested: result, error (domain, code, message), the file written; can_browse, clean_path and cache_path on the names, every suffix of both lists (alone, named, in capitals, cut) and 30,000 random paths; a missing archive and a directory: 1,900 extractions, 13,700 errors, 250,000 comparisons, 0 differences; mutations of the Rust (suffix equal to the name: 1,436; `.tar.lz4` or `.whl` dropped: 2 each; ".." kept: 2,024; the cache key: 31,911; no cancellation: 253; any file type: 374; size limits off by one: 168, 134, 92; `PK\5\6` not ZIP: 8; directories made 0500: 129; no "no such entry": 3,309); not reached: "cannot read the entry" (libarchive stops an entry at its announced size and gives an error string with every failed read: only a cancellation in the middle of a read shows it); translations identical | none. GStatBuf replaced by std::fs::metadata (size and seconds of mtime, as g_stat()); build.rs links libarchive |
| archive_listing | f3c25fb8 | × 2 seeds: 1,000 files each (400 from gen_listing.py: ar archives GNU and BSD with long name tables, symbol tables, odd and huge sizes; tar built header by header: ustar, V7, GNU L/K, pax x/g with bad lengths, base-256 numbers, every type flag, bad checksums, missing end blocks, single zero blocks, octal numbers led by NULs or blanks, names and pax headers of several kB; gzip with FNAME/FEXTRA/FCOMMENT, bzip2, xz, LZMA, JAR manifests; plus the 600 archives of gen_archives.py), listed with 10 random entry limits each: 5,200 listings, 13,000 to 15,500 entries, 5,800 errors, 80,000 comparisons, 0 differences; mutations of the Rust caught (checksum blanks: 71; `g` flag: 7; pax newline: 30; type flags: 76; ustar magic: 7; FEXTRA: 8; gzip size endianness: 61; manifest continuation: 4; symbol tables: 38; GNU name end: 1; size accounting: 66; ar padding: 120; packed total: 287; entry limit: 783; bzip2 name: 250; hard links: 39; mtime unset: 15; single file: 62); not caught: the `0x7F` base-256 mask (equivalent: the first byte of a 12-byte field leaves a u64), and, not run again after the generator gained the matching inputs, NUL-led octal numbers, one zero block, the 1 MiB long-name limit; also not caught: `PK\5\6` (an empty ZIP has no entry either way), the untranslated format label (the test runs untranslated), the cpio label and `n.len() > 2` on ar names (no such input); translations identical | the C aborts on a BSD ar name `#1/99999999999` (allocates 100 GB) and reads past a pax record whose length overruns the header (fixed in the Rust and in archive_listing_old.c) |
| diagnostics | 6c6adc66 | × 2 seeds: the local and remote items, then 5,000 rounds each: random language servers (quoted, unbalanced, empty and duplicate command lines) and informational items (NULL id, feature, detail), find on every id, random ones and NULL, the remote command, a random remote output (sections in any order, repeated, missing, blank, with CR; path lines with blank paths; version lines with empty paths; GNU and BSD find; jupyter), the install command of every item on every family, random os-release texts (family, pretty name: quotes, blanks, ID_LIKE lists, case, keys with spaces), random version lines (parentheses, stray ")", go1.x, v1.x, trailing punctuation) and file names; every 50 rounds the local check with a fake PATH (programs printing their version on stdout, on stderr, after blank lines, nothing, or failing; python3 with and without the kernel modules; a directory and a non-executable file in place of programs), then with an empty, missing and the real PATH: 165,000 comparisons, 0 differences; mutations of the Rust caught (")" at depth 0: 148; go prefix: 92; no dot needed: 167; trailing ")": 99; dot files: 85; stderr version: 25; duplicate programs: 355; GNU find: 281; single quotes: 237; key followed by "=": 187; NAME when PRETTY_NAME is empty: 313; empty version paths: 271; connection items: 192); not caught, equivalent: a word led by "(" (it fails the digit test anyway) and the opensuse prefix length (an 8-byte id is in the table); translations identical | none. std::fs::read in place of g_file_get_contents for the local os-release; built_in uses cfg!(have_*) |
| dap_client | 5fa75f0b | × 2 seeds: 300 rounds each, every round a session of the C client and one of the Rust client against tools/rust_diff/fake_dap_random.py with the same seed (its answers depend only on the seed and the message's rank): 0 to 11 random requests (commands with quotes and non-ASCII, arguments NULL, objects, 70 and 200 kB), with and without a response function and a destroy function, more sent from the callbacks; answers ok or failed, missing, twice, for a wrong request_seq, bodies up to 200 kB; events; reverse requests (runInTerminal, startDebugging: answered as failed); invalid JSON and messages without a type; odd headers; frames written in pieces; standard error with invalid UTF-8; the adapter closing stdout first (pending answers called with NULL in the GHashTable's order, kept as a GHashTable for that; requests refused afterwards); "zz_sync" requests until nothing more was sent, then the client freed (pending destroy functions); no command, a missing program, a bad and a real working directory, NULL clients: 4,600 callbacks, 90 adapters gone first, 900 comparisons (callbacks in order, destroy calls, seqs, what the adapter received, its standard error), 0 differences; mutations of the Rust caught (no gone callback: 36 and 12 timeouts; first seq 2: 168; reverse answer's request_seq: 35; refused requests accepted: 12; alive after gone: 12; events dropped: 84; NULL answers not called: 12; destroy not called: 12; answers after the third request, no error text: sessions hang); not caught, equivalent with GLib: partial writes (GUnixOutputStream writes a pipe at once) and handling messages after gone (none come after the end of stdout); translations: none | none. The fake adapter writes from a thread: a 200 kB request written at once by GIO and a 200 kB answer deadlock otherwise, in the C client as in the Rust one. lsp_frame and lsp_reader_* through capi::lsp_protocol until lsp_protocol is ported |
| lsp_protocol | 8be7ec73 | × 2 seeds: 3,000 rounds each: framed streams fed in random pieces (lower-case and extra headers, broken headers, negative and 20-digit lengths, \v before the number, LF-only lines, NULs in headers and bodies, cut messages), JSON strings with every control byte and invalid UTF-8, paths and URIs (spaces, '%', non-ASCII, relative, "file:" without "//", hosts), path mapping in messages (prefixes going on with '/', '"', '\\' or not, NULs), language ids of every extension, requests, notifications, replies (NULL id) and every parameter builder, messages (ids of every type: numbers out of range, strings with quotes, objects, arrays, keywords; cut JSON), and LSP-shaped JSON with members missing, null, of any type, numbers huge, negative and 2^32, for capabilities, locations and links, hover, signature help (UTF-16 label offsets, names before the parenthesis), symbols (nested and flat), diagnostics, completions (InsertReplaceEdit), prepareRename (outputs NULL) and workspace edits; columns and bytes of lines with surrogates, U+10000, overlong and 5-byte forms: 6,800 framed messages, 8,300 parsed items, 108,000 comparisons, 0 differences; mutations of the Rust caught (header case: 201; \f: 817; escape after a prefix: 76; NUL stops the search: 83; .bib case: 41; id cast: 97; newline ends a line: 170; U+10000: 41; (guint) cast: 5; trigger dedup: 8; container: 43; severity clamp: 38; InsertReplaceEdit: 25; targetRange: 11; g_strstrip blanks: 79; '(' search: 2); not caught, equivalent: a body copied past its NUL (C reads it as a string); translations: none | none. Found while testing: an id that is an object or an array gives id_json NULL (g_strdup(NULL)), kept. dap_client now imports it directly |
| lsp_client | a3cd3b67 | × 2 seeds: 300 rounds each, every round a session of the C client and one of the Rust client against tools/rust_diff/fake_lsp_random.py with the same seed: initialize answered with random capabilities and names, refused, or stdout closed; half the clients mapped (/home/u/proj here, /srv/p there: paths and URIs in both directions); requests before initialize (queued) and after, with and without response and destroy functions, cancelled ones; notifications; documents opened, changed, resynchronized unchanged, closed, closed twice; answers with results, errors (NULL to the function), twice, wrong ids; notifications and server requests (workspace/configuration of 0 to 3 items answered by the client, others by the request function or null; numeric and string ids); invalid JSON; frames in pieces; the server closing stdout first; "zz_sync" requests then the free (shutdown and exit when ready); no command, a missing program, NULL clients: 1,600 callbacks, 100 clients failed, 300 comparisons of whole sessions (every callback, destroy calls, ids, state, name, root, capabilities, documents in GHashTable order, everything the server received to the end of its stdin), 0 differences; mutations of the Rust caught (no queue before initialize: 57; error answers passed on: 5; configuration items: 3; pid: 32; cwd for a mapped root: aborts; unchanged documents resent: 21; versions: 4; no didChangeConfiguration: 47; cancel of an unknown id: 12; mapping back: 11; no shutdown: 42; server name: 24); not caught, equivalent: negative ids (pending ids start at 1); translations: none | none, but a C race kept: a free while an answer to a server request is still being written writes neither shutdown nor exit and leaves stdin open (GIO refuses both while an operation is pending): the server is killed after 2 s. The test frees 20 ms after the last answer |
| ipynb_kernel | 295c7c0d | × 2 seeds: 300 rounds each, every round a session of the C kernel and one of the Rust kernel against tools/rust_diff/fake_ipynb_bridge.py with the same seed: callbacks set or not, an environment or not, kernel names and folders with quotes and control characters; commands before the start (dropped), before the first event and from the callbacks (execute, input, complete with negative cursors, interrupt, restart); events: status (known and unknown states), started (members missing or not strings), errors (with and without code, "command"), execute_input (counts not numbers, out of range), outputs, clear_output, done, complete (items not strings, kinds shorter or longer, start and end out of range), input_request, lines not JSON or not objects, CRLF; stderr (long, invalid UTF-8), the bridge exiting busy ("exited" with the end of its stderr), off (nothing said), closing stdout 0.7 s before stderr, a line of invalid UTF-8; the kernel list (kernels, errors with and without code, nothing, stderr), a missing program, cancelled, both; kernelspec JSON of 200 random specs: 6,000 callbacks, 165 bridges exited, 800 comparisons (every callback with its arguments, the state, the commands the bridge read), 0 differences; mutations of the Rust caught (control characters: 118; "command" errors: 3; default code: 10; counts not numbers: 7; kinds of their own length: crash; stderr from a whole line: 4; error events without code: 7; display name: 11; the read error as message: 3; cursor: 7; a cancelled failed list: 8; exiting while off: 1); not caught, equivalent: member_int from 0 (0 either way), keeping 4 KiB of stderr (2 KiB used); translations: none | none. Found, kept as in the C: freeing the kernel does not end the bridge's stdin (the GSubprocess keeps its pipe until the child exits), so the bridge runs until the application quits |
| vt_pty | 3c64ea67 | × 2 seeds: 300 rounds each, a random case run with the C pty then the Rust pty (POSIX side), compared: everything written to the terminal (callbacks joined), the exit code or signal, the errors: output with UTF-8 and escapes, exit codes; terminal sizes out of range (0, negative, 70000) before and after a resize; TERM and COLORTERM over a given environment or this one; folders given, missing, none; the terminal is stdin and the controlling one; canonical input (echoed, a NUL); up to 300 KB typed in raw mode in pieces (more than the pty takes: written when writable again) checked by cksum; the program looked up in PATH or not, with a slash, missing; freed while running (hung up: signal 1); no pid; NULL ptys: 600 cases, 0 differences; mutations of the Rust caught (rows and columns swapped: 13; size 0 kept: 9; a slash looked up: 1; TERM not forced: 18; no chdir: 9; partial writes: 23; EAGAIN, no write source, writes cut: hang; error code: 4); not caught, equivalent on Linux: TIOCSCTTY (opening the slave after setsid() makes it the controlling terminal), the SIGHUP of the free (closing the master hangs up too), removing the read source (a use after free only), one read per wake-up; translations: the same 6 msgids | Windows side (ConPTY) ported, type-checked only (tools/rust_msrv_check.sh now checks x86_64-pc-windows-gnu when installed: the Windows package builds the Rust code; eb28e833 fixed that build): not run. Fixed there: the C made the environment block with one g_utf8_to_utf16() of the whole block, which stops at the first NUL, so CreateProcessW() got the first variable without the final NUL; the Rust converts each variable |
| deep_search | fc7b914b | × 2 seeds: 300 rounds each, a random tree per round (nested folders, hidden names, names not UTF-8, text with matches on several lines, binary files, links to files, folders, loops and nothing, unreadable folders and files, fixed times) and 6 random searches run by both (names, patterns, extensions, categories, exclusions, content with case, whole word, regex, fuzzy, invalid regex; kinds, sizes, dates, hidden, one filesystem, depths; roots with trailing separators, short, "", missing, relative, a file, "/" at depth 1 and 2; cancelled), half of them remote: the test's __wrap_vfs_is_remote/vfs_spawn/vfs_exec (EXTRA_LDFLAGS, new in tools/rust_difftest.sh) run the find and grep of the search here, in the folder (also a folder that cannot be entered, a spawn and a grep that fail): 3,600 searches, 87,000 hits compared with every field, the state and every counter, 0 differences; mutations of the Rust caught (trailing separator: 8; hidden: 48; names not sorted: 40; content of non-files: 6; depth: 36; /proc entered: 2; subfolder order: 12; binary counter: 7; entries: 200; remote non-files grepped: 4; no root record: 181; failed grep counted: 4; line text: 14; remote links: 7); not caught, equivalent: the empty-set shortcut of the excluded folders; not tested: DEEP_SEARCH_FULL (a million hits); translations: none | none |
| git_mirror | d800cb5a | × 2 seeds: 300 rounds each: 4 random listings parsed (records cut short, without spaces, empty paths, a path twice); the mirror root of random paths; 6 ustar archives made by the test (GNU long names, one with a NUL inside, the prefix field up to its 155th byte, "./", "..", absolute paths, folders, links and other types, sizes with odd digits, a file where a folder must go, cut short in a header or in data, no end blocks, a cancelled read) extracted by both into their own folders; every third round a real repository (git with fixed dates) mirrored by both from an empty cache through the test's __wrap_vfs_spawn/vfs_exec, which run the commands here: a first sync, a file of the copy removed, the repository changed (commits, packed refs, gc, files gone, a lock file), a listing failing (status 1), a sync with nothing new, a tar that cannot start, not a repository, HEAD blobs: 3,600 archives and 200 sync sequences, 6,800 comparisons (results, counts, errors, whole trees with contents and the manifest), 0 differences; port bug found by them: G_CHECKSUM_SHA1 is 1 (the SHA-256 was used); mutations of the Rust caught (records without a path: 151; absolute paths: 43; type NUL: 105; folder sizes: 73; padding: 234; damaged copy not fetched: 10; files gone kept: 15; listing status: 5; the long name's NUL: 93; prefix length: 46; id length: 90); not caught, equivalent: a space in a size (not an octal digit either), "./" removed once (the same file), the prefix check of head_blob (the top is always one); translations: the same 3 msgids | the close of each written file is not checked (std's File closes on drop; the C's fclose() result failed the file) |
| vfs | 0702c3d0 | × 2 seeds: 300 rounds each: a random tree (files of random bytes and modes, folders, links to a folder, to a file, dangling) copied for each side, both mounted at the same local paths (sometimes a nested mount, a machine without master, mounts and unmounts with other roots, users, ports, trailing slashes, "~/", relative and absolute roots); random calls on existing and missing paths, the mount itself, paths of no mount, NULL: list, stat, peek, read and read_range (offsets past the end, max 0 and G_MAXUINT64), file_get_contents (remote and local), write (NULL contents), mkdir, mkdir_with_parents, remove, delete_tree, rename (same machine, other mount, not remote), file_test (every flag mix), exec (input, NULs, status, stderr), remote_absolute, command_argv, spawn (its output read), mount_of, is_remote, remote_path, error_is_connection; the test is the ssh both run (its SFTP server, sh for commands): 5,600 calls, 11,366 comparisons (results, errors, the trees after each call), 0 differences; mutations of the Rust caught: trailing slash strip (4), mount prefix boundary (56), "~/" root (799), "/" root (3), link targets not stated (1), link size (1), stat not cached for peek (12), mkdir_with_parents over a file (8), deleting the mount (45), rename across mounts (8), file_test IS_REGULAR (3), remount with another root kept (99); not caught, equivalent: the size test of file_get_contents (max + 1 bytes were asked, so n > max already says it), a link to a folder recursed into by delete_tree (it is removed as a file first), the '/' check of remote_absolute (pwd -P always prints one); translations: the same 10 msgids | file_get_contents(path, G_MAXUINT64) asks for max + 1 = 0 bytes (kept: no caller passes it) |
| ssh_askpass | — | × 2 seeds: 300 rounds each: both serve (with and without an ask function, with and without DISPLAY) and get the same raw message over loopback TCP: the right token, one longer, shorter, one digit wrong, a CR, no prompt line, no last newline, nothing, an extra line; kinds 0, 1, 2, 3, "", "1x", " 1"; prompts g_strescape()d or not, with bytes not UTF-8; answers given at once, cancelled, given later from the main loop, read back or not; sometimes no longer serving when it comes; then the helper's request against a fake instance of the test (addresses NULL, without a colon, port 0, 70000, not a number, with spaces, "+", nobody listening; replies OK, NO, OK without a space, garbage, no newline, nothing) and every third round the helper program (this test run again) with SSH_ASKPASS_PROMPT modes and LOOKINFILES_ASKPASS shapes, ssh_askpass_is_helper() with 0 to 2 arguments: 600 serves, 600 requests, 200 helper runs, 1,400 comparisons (answers read back, what the ask function saw, the variables given to ssh through the test's __wrap_ssh_session_set_env, results, errors, exit status, stdout, stderr, the bytes sent), 0 differences; mutations of the Rust caught: token length (20), kind 1 (2), kind 2 (1), line count (31), the notice's answer (1), the answer not escaped (5), DISPLAY test (100), SSH_ASKPASS_REQUIRE kept at stop (100), port limit (6), "OK " prefix (4), "no answer" error (6), a cancel printed by the helper (caught in 300 rounds), is_helper's argc (5), the helper's prompt argument (1): all caught; translations: none in both | none |
