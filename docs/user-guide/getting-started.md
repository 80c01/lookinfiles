# Getting started

## Installing

LookinFiles needs GTK 4.12 or newer, a C compiler, Rust 1.77 or newer
(`cargo`), `make` and `pkg-config`. On Debian or Ubuntu (Ubuntu 24.04 has
Rust 1.75: install a newer one with [rustup](https://rustup.rs)):

```bash
sudo apt install build-essential pkg-config libgtk-4-dev cargo
make
./lookinfiles .
```

The other libraries are optional: the terminal (VTE), syntax highlighting
(GtkSourceView), PDF pages (poppler), SQLite databases and extra archive
formats (libarchive). `make` uses whatever is installed; a feature whose
library is missing shows a notice instead; see
[Troubleshooting](troubleshooting.md#a-feature-is-missing) for the packages.

## Launching

```bash
lookinfiles                     # reopen the workspaces of the last session
lookinfiles .                   # show the current directory
lookinfiles ~/projects/site     # show a directory
lookinfiles notes.txt           # edit a file
lookinfiles -n Work/Ideas       # open (or create) a note
```

| Option | Effect |
|---|---|
| `-e`, `--editor notepad\|emacs\|vim` | Global mode (see below); `.org` files always open in Org-mode |
| `-n`, `--note` | The argument is a note: `Title` or `Notebook/Title`; a `.md`, `.org` or `.txt` extension sets the format of a new note |
| `-f`, `--fullscreen` | Start in fullscreen |
| `-s`, `--size WIDTHxHEIGHT` | Window size, for example `1920x1080` |
| `-h`, `--help` | Show the options and exit |
| `-V`, `--version` | Show the version and exit |

Without an argument, LookinFiles reopens the workspaces you had when you
last quit: their folders, expanded folders, selection, sort and open files.
A folder that no longer exists is skipped. A file given on the command line
opens in the dedicated editor panel, with the explorer and the preview
hidden.

The first launch opens the **Welcome** tab in the preview panel. It does
nothing itself: beside a picture of each button to click, it tells where
to choose the editor keys (Notepad, Vim or Emacs, see
[the global mode](#the-global-mode-notepad-emacs-or-vim)), the theme and
the other Preferences, this guide and the
[Diagnostics tab](lookinfiles:diagnostics), and it lists the essential
shortcuts of the global mode. Preferences → **Window** → **Show the
Welcome tab at startup** opens it at every launch.
[Open the Welcome tab](lookinfiles:welcome) again; `Ctrl+W` closes it.

## The window

```
┌──────────────────────────────────────────────────────────────────────┐
│ ~ › projects › site      [1][2][+]  Layouts Themes │ Explorer Preview │
│                                                    │ Terminal  Help   │  ← top bar
├───────────────┬──────────────────────────────────────────────────────┤
│ Explorer      │ Preview │ main.c ● │ Git                             │
│ [▢][▢][▢][▢]  │                                                      │
│ ▸ src         │   rendered file, editor tabs,                        │
│ ▾ docs        │   commit history, search results                     │
│   README.md   │                                                      │
│               ├──────────────────────────────────────────────────────┤
│               │ terminal panes                                       │
├───────────────┴──────────────────────────────────────────────────────┤
│ ⎇ main  README.md  Moved to trash [Undo]   2.1 kB Markdown UTF-8 Vim │  ← status bar
└──────────────────────────────────────────────────────────────────────┘
```

- **Top bar.** The current folder as breadcrumbs (click a part to go
  there), the workspace map, the **Layouts** and **Themes** buttons, then
  buttons that show or hide the **Explorer**, **Preview** and **Terminal**
  panels (**Preview** reads **Main** while editor tabs share the preview
  panel), and **Help**: a click opens this guide, a right click the
  keyboard cheat sheet. Before the CPU chart, the **clock** (the date in
  its tooltip; Preferences, **Clock**, picks 24-hour or 12-hour time, the
  seconds, or hides it: an icon then opens the timers while none runs) and
  up to three **timers**. Timer 1 starts at launch (60 minutes and
  **Restart**; change both in Preferences, **Clock**, 0 for none); timers 2 and 3
  start off (Preferences, **Clock**, **Show the timers** off: no timer at
  all, and the clock opens nothing). A timer's last minute is shown in reverse colours and its last
  ten seconds blink. A click on a timer, or on the clock, opens the timers
  menu, a tab per timer: its state, preset durations (5, 15, 25, 60 min) and
  a free one that start it at once, a time of day (`14:30`, `14h30`,
  `2:30 pm`) and **Until**, which counts down to that time today or
  tomorrow (no pause then, and **Restart** means the same time the next
  day), what it does when it expires
  (**Restart** at once, **Stop** at 0:00 in reverse colours, or **Count
  On** below 0:00, -0:01, -0:02…, in reverse colours),
  **Pause** / **Resume**, **Reset** and **Off** (choices last until the next
  launch); a right click on a timer pauses or resumes it.
- **Explorer panel** (left). Four views, picked with the buttons at its
  top: files, bookmarks, notes and remote machines. Below them, a small
  toolbar with the actions of the view.
- **Preview panel** (right). The **Preview** tab shows the selected file.
  Editor tabs open next to it, and so do the **Git**, **Search**,
  **References** and **Help** tabs.
- **Terminal** (below or beside the preview). Shell panes, opened with
  `Ctrl+T`.
- **Explorer bar** (bottom of the explorer). The git branch and short
  messages (with an **Undo** button after a move to the trash or a rename;
  in the top bar while the explorer is hidden).
- **Preview bar** (bottom of the preview page). The name, size, modification
  date (how long ago; the exact date in its tooltip), type and text encoding
  of the previewed entry.
- Each **editor tab** has its own bar, in the style of its mode: the file's
  git branch and path, unsaved mark, language, line ending, code navigation
  source and diagnostics (see [Editor](editor.md)).

Every border between panels can be dragged. The panel that has the
keyboard focus is outlined; `Alt+Left` and `Alt+Right` move the focus from
panel to panel (a tagbar on screen comes right after its text).

## The global mode: Notepad, Emacs or Vim

LookinFiles speaks three keyboard dialects. The **global mode**, shown in
the top bar, decides:

- the navigation keys of the explorer and the preview (`j` / `k` in Vim,
  `C-n` / `C-p` in Emacs, the arrows everywhere);
- the look of their search bar (a Notepad find bar, an Emacs I-search
  minibuffer or a Vim `/` command line);
- the mode of new editor tabs.

Click the mode in the top bar to change it, or start with `-e vim` /
`-e emacs`. An editor tab can then be switched to another mode on its own
(right click on its title). The keys that act on a selection (`a`, `d`,
`r`, `m`, `o`, `i`, `?`...) are the same in every mode.

## First steps

1. Move in the tree with the arrows (or the keys of your mode) and watch
   the preview follow the selection.
2. Press `Right` to open a folder, `Left` to close it, `Backspace` to go to
   the parent folder.
3. Press `Enter` on a text file to edit it in a tab; `Ctrl+S` saves it.
4. Press `m` on a Markdown file to switch between the rendered page and its
   source.
5. Press `Ctrl+P` and type part of a file name to jump to it.
6. Press `Ctrl+T` for a terminal.
7. Press `?` for the cheat sheet of the current mode (`Ctrl+F`, `/` in Vim
   or `C-s` in Emacs filters it), `F1` for this guide, `Ctrl+Q` to quit.
