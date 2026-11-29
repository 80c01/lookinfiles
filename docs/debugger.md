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
   preview notebook; prompts are `AppDialog`s.

## Adapters

| Language | Adapter | Needs |
|---|---|---|
| C, C++, Rust, Zig, Go (compiled) | `lldb-dap` (or `lldb-vscode`), else `gdb -i dap` | LLVM's lldb-dap, or GDB 14 or later |
| Python | `python3 -m debugpy.adapter` | `pip install debugpy` |

## Modules

| Layer | Modules |
|---|---|
| 1 (foundation) | `dap_protocol` (messages, arguments, bodies of the responses and events), `dap_client` (one adapter process: requests by seq, events, standard error, reverse requests refused) |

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
