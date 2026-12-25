# Debugger

LookinFiles debugs programs through the Debug Adapter Protocol (DAP), the
protocol of VS Code's debuggers: an adapter program runs the debugger and
speaks JSON messages over its standard input and output. The modules are
described in [architecture.md](architecture.md).

## Rules

1. **No new dependency.** Adapters are external programs run with
   `GSubprocess` when installed; nothing is linked.
2. **Never block the UI thread.** Every request is asynchronous; an answer
   for a session that ended is dropped.
3. **Testable without a display.** The protocol (`dap_protocol`) and the
   client (`dap_client`, against `tests/fixtures/fake_dap.py`) are layer 1
   modules with unit tests.
4. **Everything stays in the window.** The Debug tab is a page of the
   preview notebook (one per workspace, `app->debug_page`; the session
   writes to `app->debug_session_page`, the tab of the workspace it was
   started from); it moves like an editor tab, layout key `debug`;
   prompts are `AppDialog`s.

## Adapters

| Language | Adapter | Needs |
|---|---|---|
| C, C++, Rust, Zig, Go (compiled) | `lldb-dap` (or `lldb-vscode`), else `gdb -i dap` | LLVM's lldb-dap, or GDB 14 or later |
| Python | `<python> -m debugpy.adapter`: the Python of the project's configuration, else the one chosen for the folder (as for notebooks), else the project's virtual environment's (`.venv`, `venv`, `env`, up to the repository's top), else `python3` of the PATH; when that virtual environment has no debugpy, `python3` runs the adapter and the launch's `python` runs the program (its virtual environment active) | `pip install debugpy` (in the virtual environment or for `python3`) |

## Modules

| Layer | Modules |
|---|---|
| 1 (foundation) | `dap_protocol` (messages, arguments, bodies of the responses and events), `dap_client` (one adapter process: requests by seq, events, standard error, reverse requests refused), `debug_launch` (kind of a file, adapter, launch arguments, the executables of a project, the Python of a program), `debug_config` (the configuration of each project, `debug.ini`) |
| 3 (feature) | `debug_session` (the session, breakpoints, current line, keys), `debug_tab` (the Debug tab), `debug_config_view` (its Configuration section) |

## Session

The order of the messages, as the protocol asks:

1. `initialize`, its answer gives the adapter's capabilities;
2. `launch` with the program, its arguments and folder;
3. on the `initialized` event: `setBreakpoints` for each file that has some,
   then `configurationDone` (when supported);
4. on `stopped`: `threads`, `stackTrace` of the thread, `scopes` and
   `variables` of the frame selected;
5. `continue`, `next`, `stepIn`, `stepOut`, `pause`; `evaluate` in the
   console; `disconnect` (terminating the program) to stop.

## Adapters' ways

- **GDB** (`gdb -i dap`, GDB 14+): breakpoints are pending until the
  program's symbols load, then a `breakpoint` event verifies them; frames
  are numbered from 0; an `evaluate` in the `repl` context runs a GDB
  command, so expressions go in the `watch` context.
- **lldb-dap**: `stopOnEntry`, the launch `type` is `lldb-dap`; Debian
  and Ubuntu install it as `lldb-dap-19` (versioned names are looked for);
  ASLR is left on (`settings set target.disable-aslr false` in
  `initCommands`: turning it off is refused in containers, and lldb-dap 19
  ignores `disableASLR`); console expressions use the `watch` context (in
  `repl` a word is tried as an lldb command first). Checked with
  lldb-dap 19 and debugpy 1.8.
- **debugpy**: the adapter waits for `configurationDone` before it answers
  `launch`; the program's output comes as `output` events
  (`redirectOutput`).

## Keys

| Action | Keys |
|---|---|
| Start (a compiled program: built first, `task_run_build_then()`), continue | `F5` |
| Choose the program again, start | `Ctrl+F5` |
| Stop, restart | `Shift+F5`, `Ctrl+Shift+F5` |
| Pause | `F6` |
| Breakpoint | `F9`, a click in the mark column |
| Step over, into, out | `F10`, `F11`, `Shift+F11` |

They work in editor tabs (every mode) and in the Debug and Build tabs; the other tabs
keep their own `F5` (reload, search again...).

In the Debug tab, the call stack and the variables take the navigation keys
of the global mode (`focus_route::attach_list()`: `j` / `k`, `gt` / `gT`,
`Ctrl+W w`...); the rest of the page (console, buttons) takes the panel and
tab keys. Starting a session focuses the tab (the console, the call stack
once it has frames).

## Configuration

Each project (its root, as code navigation finds it) has a configuration,
shown and changed in the **Configuration** section of the Debug tab (the
project of the current editor tab, the fields of its file's kind; a
change is kept at once, written shortly after) and kept in `debug.ini` of
the configuration folder (one group per root; the
keys of the earlier versions, `program` and `args`, are read as they were):

| Key | What | Empty |
|---|---|---|
| `program` | compiled: the executable; Python: the script, relative to the project or absolute | compiled: asked on the first `F5`; Python: the file of the tab |
| `args` | the program's arguments, as a shell splits them | none |
| `cwd` | the program's folder | the project's folder |
| `env` | `NAME=value` pairs set for the program, as a shell splits them | none |
| `python` | Python: the interpreter (a path, `~/...`, a virtual environment's folder, a name in the PATH) | found (Adapters) |
| `module` | Python: run as `python -m module` instead of the script | the script |
| `stop-on-entry` | stop at the program's start | `false` |
| `build-first` | compiled: the project's task (`F7`) runs first | `true` |
| `just-my-code` | Python: the libraries are not stepped into | `true` |

GDB's launch replaces the whole environment: it gets the window's with the
pairs set over it; lldb-dap takes them as a list, debugpy as an object.
