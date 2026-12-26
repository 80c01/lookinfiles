# Testing

Details behind the test rules of [AGENTS.md](../AGENTS.md).

## Build, test & run

```bash
make              # incremental build into build/ (gcc -Wall -Wextra, pkg-config gtk4)
make test         # unit tests (headless, no display needed)
make test T="a b" # only the unit test suites a and b
make unit         # only the unit test binary (not the #[cfg(test)] tests), T="..." too
make check        # zero-warning build + unit tests + module layering rules
make ui-test      # fast headless UI smoke test, about a second (needs xvfb xdotool)
make ui-shots     # full UI scenario with screenshots (needs xvfb xdotool imagemagick)
make asan         # AddressSanitizer + UBSan build in build-asan/ (crash stacks)
make test-asan    # the unit tests with every memory access checked (minutes)
make deny         # vulnerabilities and licences of the crates (rust/deny.toml)
make bench        # performance benchmarks and budgets (docs/performance.md)
make clean        # remove binary, build/ and build-asan/
./lookinfiles   # run (requires a display; shows a warning without one)
```

- A crash (segfault): run `build-asan/lookinfiles` from `make asan` with
  `ASAN_OPTIONS=detect_leaks=0`; the report names the bad access and both
  stacks (where the memory was freed, where it was used).

- **Agents run `make` after a change, and `make test` and `make check` before
  every commit**; the other test targets below run when the user asks.
  `make check` fails on any compiler warning, failing test, or layering violation (`tools/check_layers.sh`, `tools/check_deps.py`), or translation wrapper that `make pot` would miss (`tools/check_tr_keywords.py`, docs/translations.md).
- The build compiles every `src/*/*.c` automatically (no file list to maintain)
  and tracks header dependencies, so editing a header rebuilds its users.
- **The unit tests** are one binary, `rust/lookin/tests/unit/` (its own
  runner, `harness = false`; it replaced the C tests `tests/test_*.c` in
  December 2026). A suite is a file
  `rust/lookin/tests/unit/<dir>/<module>.rs` (the `<dir>` of its module)
  defining `pub const SUITE: Suite` (name, `display`, cases, optional
  `init` / `fini` run before / after the cases); build.rs finds the files.
  Each suite runs in a process of its own, from the root of the repository
  (`tests/fixtures/...` paths work), through GLib's test framework
  (`g_test_init()`: warnings and criticals fatal; `g_test_skip()`,
  `g_test_expect_message()`, `g_test_trap_subprocess()` work), its cases
  in order on the main thread; the suites run in parallel. A failing
  assertion (a panic) ends the suite's process: `FAILED: <message and
  place>`. What the suites share is in `support/` (C string helpers, the
  main loop, `display`, the fakes and spies of the C tests' old `tests/*.h`).
- **The Vim engine is compared with the real Vim**: the suite `vim_compare`
  plays the keys of `tests/fixtures/vim/cases.txt` and wants the text, cursor,
  mode and register Vim gave. Vim is only needed to write them: add a line
  (text, keys), run `tools/vim_expected.py`. To look for new differences:
  `tools/vim_expected.py --random 2000 --seed 7 > /tmp/r.txt`, then
  `VIM_CASES=/tmp/r.txt make unit T=vim_compare` (about 2 % still differ, on
  unusual sequences).
- **The Emacs mode is compared with GNU Emacs** the same way: the case
  `compare` of the suite `editor_emacs` plays `tests/fixtures/emacs/cases.txt`,
  written by `tools/emacs_expected.py` (`emacs-nox` is enough). Random
  sequences: `--random 2000 --seed 7 > /tmp/r.txt`, each command alone:
  `--each 30`, then `EMACS_CASES=/tmp/r.txt make unit T=editor_emacs` (in
  December 2026 about 1.5 % still differ, a good part of them on purpose: one
  blank ends a sentence, `C-M-r` takes the whole match). Keyboard macros are
  not compared.
- A library function a test replaces goes through `lookin::test_hooks`
  (a `Hook` the suite sets), never `-Wl,--wrap`: in one binary a wrap would
  change the function for every suite.
- Mutants: `tools/rust_hand_mutants.py --build <dir> <suite> < mutants.py`
  runs each mutant (one text replacement) against a suite, puts the file
  back after each, and says whether the suite caught it.
- The unit tests of widget modules need a display: the `display: true`
  suites. They run under `xvfb-run` whenever it is installed, even with a
  display (one X server per parallel slot, its number claimed by a file in
  /tmp so that two runs at once never share one): suites in parallel on one
  display would take each other's focus and active window. Without
  `xvfb-run` they use the display, and skip without one (`no_display()` of
  `support::display`).
- There is no real display in the sandbox (`Gtk-WARNING: cannot open display`
  is expected when running the binary directly). Logic that can be tested
  without widgets belongs in a foundation module with unit tests.
- `make ui-test` (`tests/ui/smoke.sh`) is the quick check, about a second:
  it starts the app under Xvfb, drives a few steps without screenshots and
  fails on a missing window, a GTK warning or critical, a dirty `Ctrl+Q` exit,
  or a minimap shown / hidden more often than once per change (from the
  `LOOKIN_DEBUG_MINIMAP` log: catches a flicker no screenshot would show).
- `make ui-shots` (`tests/ui/run_ui_test.sh`) checks UI changes in depth
  (about 3 minutes). Each screenshot is taken as soon as the application is
  idle (`LOOKIN_UI_PROBE`, see `ui_probe`) and the screen still, not after a
  fixed delay. It runs the app under Xvfb, drives a keyboard/mouse scenario with xdotool and
  saves one screenshot per step in `build/ui/shots/` — open the relevant ones
  to check the result. It fails on a missing window, any GTK warning or
  critical in the log (e.g. invalid Pango markup), a text it looks for and
  does not find, or a dirty `Ctrl+Q` exit.
- A step clicks on a text, not on a place that moves with the next change of
  layout: `click Vim page`, `point_at answer "*printf*" editor` (a word of a
  line). `expect NORMAL` checks that the step before did what it should: put one
  after each change of mode. `UI_LABELS=1` keeps the texts and places of each
  step beside its screenshot (`NN_<step>.txt`).
- To prove a refactoring changes nothing visible: run `make ui-shots` on the
  reference commit (e.g. in a `git worktree`), copy `build/ui/shots` aside,
  then run `UI_BASELINE=<that copy> make ui-shots` on your branch. The terminal
  step is not compared (shell prompt timing varies). The fixture files all
  date from 2000-01-01, so the date sort does not depend on timing. A few
  steps can still differ between two runs because of things on a timer:
  status-bar notices that expire, "just now" / "1 min ago" on files the
  scenario edits and hover popups (scrollbars are fixed, not overlay:
  `gtk-overlay-scrolling=false` in the test's `settings.ini`). Check such a
  difference by eye before taking it for a regression.
- When adding a feature with a shortcut, add a step to the scenario in
  `tests/ui/run_ui_test.sh` (`key ...; shot <name>`).

## Checking the memory accesses

`make test-asan` runs the unit tests with the Rust code built for
AddressSanitizer, in `build/cargo-asan`: a read or a write out of bounds or
after the memory was freed ends the suite with both stacks. Run it after a
change to unsafe code. It needs the latest stable Rust (1.85 leaves dead code
that does not link): with an older default,
`make test-asan CARGO='cargo +stable'`. Miri cannot stand in for it: nearly every suite calls
GLib or GTK.

The "Weekly checks" workflow runs it with 20 minutes of fuzzing, every Monday
or by hand (Actions > Weekly checks > Run workflow); a push runs `make deny`
and one minute of fuzzing beside `make check`.

## Fuzzing the file readers

`make fuzz` alters the fixtures at random (the parts of an Office file or an
EPUB inside its archive too) and gives them to the preview builders and to the
mail, media, code and text parsers, in a build with the overflow checks:
60 seconds on every CPU, or `FUZZ_SECONDS`, `FUZZ_JOBS`, `FUZZ_SEED`. A reader
that panics, or takes over 10 seconds, fails the run, and its input is kept in
`build/fuzz.out` with what it said. `fuzz_tool read FILE` (in
`build/cargo/debug/examples/`) reads it again. A panic ends the whole program
(`panic = "abort"`): run it after a change to a reader, and give each input
found a case in the suite of its module. A new format is fuzzed as soon as it
has a file in `tests/fixtures/preview`.
