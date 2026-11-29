# Debugging

LookinFiles debugs programs with the debuggers VS Code uses, through the
Debug Adapter Protocol: **lldb-dap** (or GDB 14 and later, `gdb -i dap`)
for compiled languages (C, C++, Rust, Zig, Go...) and **debugpy** for
Python. They are programs of their own: install one, LookinFiles starts it
when needed (the [Diagnostics](diagnostics.md) tab does not check them yet).

## The keys

The same in the three editor modes, and in the **Debug** and **Build** tabs:

| Action | Keys |
|---|---|
| Start debugging (build first), continue | `F5` |
| Choose the program again and start | `Ctrl+F5` |
| Stop | `Shift+F5` |
| Restart | `Ctrl+Shift+F5` |
| Pause | `F6` |
| Breakpoint on the cursor's line (set or remove) | `F9`, or a click left of the line numbers |
| Step over, into, out | `F10`, `F11`, `Shift+F11` |

The command palette (`Ctrl+Shift+P`) has them too.

## Starting

`F5` in an editor tab starts the program of its file:

- a **Python** file is run itself (saved first when it was changed), by
  the Python of its project: the one chosen for its folder (as for
  notebooks), else the one of its virtual environment (`.venv`, `venv` or
  `env`, up to the top of the repository), else `python3`. debugpy is
  needed in that Python, or for `python3`: then `python3` runs the debugger
  and the virtual environment's Python runs the program;
- for a **compiled** language, the project is built first with its task,
  as `F7` does (`make`, `cargo build`...: see the Build tab); a failed build
  stops there, a project without a build file is debugged as it is. The
  first time, a dialog then asks for the program, built with debugging
  information (`-g`), and its arguments: it offers the newest program of
  the project (in its folder, `build/`, `target/debug/`, `bin/`...). The
  choice is kept for the project, even after a restart: the next `F5`
  builds and debugs it at once. `Ctrl+F5` asks again.

The program runs in its project's folder. Its output, and what the
debugger says, go to the console of the **Debug** tab.

## Configuration

Unfold **Configuration** at the top of the **Debug** tab to see and change
how the project of the current file is debugged. A change is kept for the
project at once; the next `F5` uses it.

| Field | What | Empty |
|---|---|---|
| **Program** / **Script** | the program to debug, relative to the project's folder or absolute; for Python, a script other than the file of the tab (`main.py`) | asked at the first `F5`; Python: the file of the tab |
| **Module** (Python) | run `python -m module` in place of the script | the script |
| **Arguments** | as a shell splits them: `-v "a b"` | none |
| **Folder** | the folder the program runs in | the project's folder |
| **Environment** | variables for the program: `LOG=debug PORT=8080` | none |
| **Python** (Python) | the Python that runs it: a path, a virtual environment's folder (`.venv`) or a name (`python3.12`); the fields suggest the ones found | the automatic one, shown in the field |

**Stop at Entry** pauses at the start of the program, **Build First**
(compiled) runs the project's task before debugging, **Just My Code**
(Python) does not step into the libraries.

## Breakpoints

A breakpoint is a red dot left of the line numbers; it stays on its line
while you edit the file above it. It is hollow while the debugger has not
taken it yet (GDB takes them once the program's code is loaded), or when no
code is on that line.

## When the program stops

At a breakpoint, after a step, or on `F6`, the editor shows the line where
the program is (highlighted, an arrow beside it), and the **Debug** tab:

- the **Call Stack**: a click on a function shows where it called the next
  one, and its variables;
- the **Variables** of that function, in groups (arguments, locals;
  registers stay folded): unfold a structure, an array or an object to see
  what it holds;
- the **Console**: type an expression and `Enter` to see its value in the
  selected function (`x + 1`, `p->next`, `len(items)`).

The buttons at the top of the tab do what the keys do. Closing the tab
(its cross, `Ctrl+W`, a middle click on its title or **Close Tab** in its
right-click menu) keeps the session: `F5` brings the tab back as it was
(console and call stack), and so does the program stopping again.

Each workspace has its own **Debug** tab. The session writes to the tab of
the workspace it was started from, even while you are in another one;
starting it from another workspace moves it to that workspace's tab. The
tab moves like an editor tab: drag it to an editor or terminal pane, or
use **Move Right / Left / Down / Up** in its right-click menu. Saved
layouts remember where it is.

Not yet: debugging on a remote machine, conditional breakpoints, several
configurations per project, attaching to a running process.
