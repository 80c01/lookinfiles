# AGENTS.md

Guidelines for AI coding agents working in this repository.

`LookinFiles` ("look in your files") is a file explorer in Rust with GTK 4
(4.12+, no deprecated API), ported from C in December 2026 (tag `c-final`:
the last C version). The program is the Rust binary of `rust/lookinfiles`, its
modules are in `rust/lookin`; four files stay in C, in `src/` with the few
headers they include: `ssh_relay_main.c`, `jpeg_decode.c` and the two web
engines ([docs/rust.md](docs/rust.md)). Optional deps: VTE for GTK 4, GtkSourceView 5,
poppler-glib. Left = explorer panel (`GtkListView` over a `GtkTreeListModel`
of `ExplorerRow`); right = preview notebook and terminal panes; all inside
resizable `GtkPaned`s.

More detail, read when the task touches it:
- [docs/architecture.md](docs/architecture.md): every module by layer, the
  event bus, accepted cycles.
- [docs/ui-conventions.md](docs/ui-conventions.md): keys, tooltips, menus,
  dialogs, empty states, icons (and how to add one), colours, fonts.
- [docs/testing.md](docs/testing.md): UI test scenario, screenshot baselines.
- [docs/manual-tests.md](docs/manual-tests.md): what is still to be tested by
  hand (Windows, real servers); add a line when a change ships untested.
- [docs/performance.md](docs/performance.md): `LOOKIN_PROFILE`, `make bench`,
  the performance budgets.
- [docs/previews.md](docs/previews.md): preview rules, which tab is in
  front on a selection, coverage, adding a format.
- [docs/code-nav.md](docs/code-nav.md): code navigation (backends, keys).
- [docs/debugger.md](docs/debugger.md): the debugger (Debug Adapter
  Protocol: adapters, session, modules).
- [docs/keyboard.md](docs/keyboard.md): every shortcut (kept in sync with
  `help.rs`).
- [docs/configuration.md](docs/configuration.md): config files, language
  servers, theme format.
- [docs/translations.md](docs/translations.md): marking strings, adding a
  language.
- [docs/remote-todo.md](docs/remote-todo.md): what remote machines do not
  do yet (LaTeX, Open With Default App) and their known limits.
- [docs/remote-libssh.md](docs/remote-libssh.md): the libssh transport (one
  connection per machine, default on Windows): its modules, the relay, the
  Windows lessons and the open risks. Read it before touching `core/ssh_*`.

## Build and test

```bash
make            # build into build/ (then lists the libraries found)
make deps       # list required / optional libraries and what to install
make test       # unit tests (headless; T="suite ..." for some suites)
make unit       # the Rust unit test suites only (T="suite ..." too)
make check      # zero warnings + unit tests + layering rules + unsafe ratchet
make deny       # vulnerabilities and licences of the crates (after a Cargo.lock change)
make test-asan  # unit tests under AddressSanitizer (after a change to unsafe code)
make unsafe-baseline  # lock in less unsafe code (docs/rust.md)
make ui-test    # fast headless UI smoke test under Xvfb (about a second)
make ui-shots   # full UI scenario under Xvfb, screenshots in build/ui/shots/
./lookinfiles   # needs a display ("cannot open display" is expected in the sandbox)
```

- **`make fmt`** formats the Rust code: run it before a commit (`make check`
  verifies the format and runs clippy).
- **After a modification, only run `make`** and fix every warning and error.
- **Build with every available CPU**: `make -j"$(nproc)"` (same for any other
  `make` target you run).
- **Run `make test` and `make check` before every commit** and fix everything
  they report.
- **Run `make ui-test` or `make ui-shots` only when the user asks.**
  Not after an edit, not before a commit. The `make ui-test` / `make ui-shots`
  items in the docs checklists also wait for the user.
- A new shortcut gets a step in `tests/ui/run_ui_test.sh` (`key ...; shot <name>`).
- `lookinfiles` and `build/` are generated: never edit them.

## Architecture

Modules are `rust/lookin/src/<dir>/<module>.rs`, declared in
`rust/lookin/src/lib.rs` and grouped by feature (`canvas/`, `editor/`,
`preview/`...; list in docs/architecture.md). Module names are unique. A
module may depend only on its own layer or below (`tools/check_deps.py`
enforces it):

1. **Foundation**: pure helpers, no `AppData`, no widgets, unit-tested.
2. **Shared types and helpers**: `app_types`, events, leaf widgets; layer 1 only.
3. **Features**: explorer views, viewer, editor, terminal, search...
4. **Window chrome**: top bar, status bar, sidebar, help, workspaces, themes, `ui`.
5. **Entry point**: `app/main_app.rs`, `app/main_window.rs`.

- Lower layers never call the chrome: they `app_emit()` an event of
  `app_events.rs` (subscribers wired in `main_window.rs`). To re-render the preview, emit
  `AppEvent::PreviewStale`; to select a row, use `app.explorer.select()`.
- Logic without widgets goes in a layer 1–2 module with a unit test suite
  `rust/lookin/tests/unit/<dir>/<module>.rs` (found by build.rs: nothing to
  register; see docs/testing.md) and an entry in `RULES` of
  `tools/check_deps.py`.
- A new feature gets its own module; do not grow files over 1200 lines
  (`notes.rs`, `html.rs`, `orgmode.rs`, `viewer.rs`).
- Call another module through its Rust path (`crate::<dir>::<module>`);
  never declare its function in an `extern "C"` block, nor copy one of its
  constants: use it from its module. Keep private what one file uses.
- No new cycles between modules (`make check` fails on them).
- Never add a format-specific branch to the viewer: formats go through
  `preview_formats` (see docs/previews.md).

## Hard rules

1. **English only**: strings, comments, commits, docs. User-visible strings
   are written in English and marked for translation with `tr()` (`gettext.rs`,
   see docs/translations.md); translations live only in `po/<lang>.po` and,
   for the user guide, `docs/l10n/<lang>/` (change a translated page with its
   English page).
2. **No deprecated GTK API**: lists are `GListStore` + `GtkListView` /
   `GtkColumnView`; dialogs are `AppDialog` (`dialog.rs`); URIs open with
   `GtkUriLauncher`; CSS providers go on the display.
3. **No external windows**: prompts are `AppDialog`s, menus `GtkPopover`s
   (`make check` rejects top-level windows outside `main_window.rs`).
4. `GtkScrolledWindow` has one child. `GtkTextBuffer` takes valid UTF-8 only
   (`g_utf8_validate()` / `g_utf8_make_valid()`).
5. Escape text put into Pango markup with `g_markup_printf_escaped()`.
6. **Colours from the palette** (`palette_color(PAL_...)`, `@role` in CSS),
   **fonts from the font roles** (`fonts.rs`, `@font_*` / `@size_*`); text tags
   via `text_tag_create()` / `text_tag_ensure()` with role values. `make check`
   rejects colour literals, font families and pixel sizes elsewhere.
7. Every new `GtkPaned` goes through `wire_paned_controllers()` or
   `paned_use_thin_handle()`. Keep the `GtkPaned` layout (resizability is
   required).
8. **Performance**: preview reads only `PREVIEW_BYTES`; no recursive scans
   or blocking git calls on the UI thread.
9. The top bar (`update_path_label()`) is the single source of truth for
   directory, sort and hidden state.
10. `Ctrl+Q` must keep quitting: never swallow it in a key handler.
11. Shortcut changes: keep `docs/keyboard.md` and `help.rs` (`KEY_HELP`) in sync, and
    use the same key for the same action in every explorer view.
12. No warning: `make check` fails on any warning of the build or the tests.

## Git

- **Always commit**: once a change builds with `make` and passes `make test` and
  `make check`, commit it right away, without waiting to be asked.
- One accepted change = one commit; short imperative subject, no body
  other than a `Co-Authored-By:` trailer identifying the AI assistant model
  (e.g. `Co-Authored-By: Gemini 3.8 Flash <noreply@google.com>`).
- `git add` only files you changed on purpose. Amend only your own
  immediately-prior commit.
