# The editor

LookinFiles edits text files in tabs. Each tab has its own keyboard mode:
**Notepad** (the usual desktop keys), **Emacs** or **Vim** (see
[Vim mode](vim.md)). `.org` files open in **Org-mode**, which uses the
Emacs keys (see [Org-mode](org-mode.md)).

## Opening a file

- `Enter` or a double click on a file in the explorer opens it in a tab
  next to the **Preview** tab.
- `e` in the preview opens the file shown there.
- `t` (Vim) or `C-o` (Emacs) in the explorer or the preview opens it in the
  **dedicated editor panel** (below).
- `Ctrl+Enter` in `Ctrl+P` or `Alt+R` opens the chosen file in a tab (see
  [search](search.md)).
- `lookinfiles path/to/file` opens the file in the dedicated editor panel.

A file already open is not opened twice: its tab is shown.

### New tabs

The **+** button at the right end of a tab bar (the preview panel's and
each editor group's) opens a new tab in that group:

- **Applications**: a tab that lists what a tab can hold. Type to filter the list, move with `Up` / `Down` (`Page Up` /
  `Page Down` by five), and press `Enter` or click an application: it opens
  in place of the Applications tab. `Esc`, `Ctrl+W` or a middle click on
  the tab closes it. Each workspace keeps its own; it is not kept with the
  session.
- **Editor**: an empty editor tab "Untitled-N" in the global mode (see
  [Choosing the mode of a tab](#choosing-the-mode-of-a-tab)).
- **Terminal**: a shell in a new tab (needs VTE).

The applications:

- **Web Browser**: an empty browser tab, the address bar focused (needs
  WebKitGTK 6.0, or WebView2 on Windows, like `Ctrl+Shift+B`).
- **Jupyter Notebook**: a notebook with one empty code cell, kept in memory
  until you save it: `Ctrl+S` asks for a file name (from the explorer's
  folder, `.ipynb` added). Closing it or quitting with changes asks to save
  them first; its kernel starts in the explorer's folder.
- **Canvas**: a new Canvas note "Untitled-N" in the notebook selected in the
  Notes view, else the first one (see [notes](notes.md)).
- **Org-mode**, **Vim**, **Emacs**, **Notepad**: an empty editor tab
  "Untitled-N" in that mode. Save it with the mode's Save As (Notepad
  `Ctrl+S`, Emacs and Org-mode `C-x C-s` or `C-x C-w`, Vim `:w name`);
  closing it with changes asks first. An empty editor tab from **Editor**
  is saved the same way.
- **Markdown**: an empty editor tab "Untitled-N.md" in the global mode,
  highlighted as Markdown, its headings in the tagbar; saved the same way.

A bullet (●) in the tab title marks unsaved changes. Closing a tab or
quitting with unsaved changes asks first. Only the [notes](notes.md) save
themselves.

### Jupyter notebooks

A Jupyter notebook (`.ipynb`) opens in a **notebook tab** instead: one box
per cell, with its type (**Code**, **Markdown** or **Raw**, changed in its
menu), its source highlighted in the kernel's language or as Markdown, and
under a code cell its outputs (text, errors, images, formulas, Markdown and
HTML). HTML outputs are shown as JupyterLab shows them when they need no
browser: a pandas DataFrame (or a Styler, an HTML table) as a grid of cells,
its column names and index in bold, rows striped, a wide table scrolling
sideways (`Shift`+wheel), at most 200 rows (the others counted under it);
the text around a table (the shape `5 rows × 3 columns`) rendered. An
interactive output that runs scripts (Plotly, Bokeh, widgets) shows its
plain text instead. Markdown cells
are shown rendered (headings, lists, tables, images, code, TeX formulas in
`$...$` and `$$...$$`): `Enter` or a double
click edits the source, and running the cell (`Ctrl+Enter`, `Shift+Enter`,
**Run All**) renders it again. A new or empty Markdown cell stays as source.

- `Shift+Enter` runs the cell and goes to the next one, `Ctrl+Enter` runs
  it; the button after a code cell's run button runs it and every cell
  below. The cells run in the notebook's Jupyter kernel, started at the first
  run in the notebook's folder and stopped with the tab: Python 3 with
  `jupyter_client` and the kernel (`ipykernel` for Python) must be
  installed (the [Diagnostics tab](lookinfiles:diagnostics#jupyter) checks
  them). A virtual environment of the notebook's project is used
  without activating it: the first `.venv`, `venv` or `env` folder found
  from the notebook's folder up to the top of its Git repository (or your
  home folder) runs the kernel when Jupyter is installed in it
  (`pip install ipykernel` there), as if activated, so `!pip` and the
  commands of the cells are those of the environment too. You are asked once
  per environment, as its Python is a program of the project; without it, the
  Python of the system runs the cells. A notebook of a
  connected remote machine runs on that machine
  (over SSH, in its folder there; the status bar says `on <machine>`): its
  virtual environment there is used the same way; without one, Python
  and Jupyter must be installed there, in the `PATH` of a
  non-interactive SSH command. The menu lists the kernels of the Python
  used; its last entry, **Python Interpreter…**, sets the Python of the
  notebooks of the folder and of its subfolders (a conda or pyenv one, a
  virtual environment kept elsewhere; a path on the machine for a remote
  notebook, `~/` for its home folder), kept in `jupyter.ini`; leave it
  empty to find it again as above. For a local notebook, suggestions
  appear under the field as you type (or with `Ctrl+Space`): the folders
  and programs of the path typed, the Pythons first, then the Pythons
  found (the project's virtual environment, pyenv, conda, uv, the
  `PATH`); `Down` / `Up` choose one, `Tab` completes with it (a folder:
  lists its contents), `Enter` takes it, `Escape` hides them. The status bar names the Python of
  the running kernel after its state, `Kernel idle (project/.venv)` (its
  environment, else its path; the full path in the tooltip).
  The kernel's button in the bar shows the notebook's kernel,
  the status bar under the cells its state; its menu lists
  the installed kernels: choosing one stops the kernel running, records it
  in the notebook and starts it. **Run All**, the stop and restart buttons
  of the bar run every cell, interrupt and restart the kernel; when the
  code asks for a line (`input()`), type it in the row under the bar.
  The head of a code cell shows how its last run since the tab opened went,
  in its prompt's colour and the time after it: *waiting* (grey) while
  another cell runs first, `● 3.2s` (amber) counting while it runs,
  `✓ 1.4s` (green) once done, `✗ 0.3s` (red) after an error, an interrupt
  or a stopped kernel. A cell skipped after an error shows no time.
- `Tab` after a word in a code cell (or `Ctrl+Space`) completes it by the
  running kernel, as in JupyterLab: names, attributes (`df.gro` →
  `df.groupby`), keywords, paths. One match is put in at once; several show
  in a list under the word, with their kind (`fn`, `cls`, `mod`, `var`...),
  filtered as you type: `Up` / `Down` choose, `Enter` or `Tab` puts it in,
  `Esc` hides it. `Tab` at the start of a line or after a space indents.
  The kernel must be running (run a cell first); while it runs a cell, the
  list comes once the cell is done.
- `Ctrl+Up` / `Ctrl+Down` go to the previous / next cell, `Alt+Up` /
  `Alt+Down` move the cell, `Alt+Enter` / `Alt+Shift+Enter` insert a code cell below / above,
  `Alt+Delete` deletes the cell (**Undo** in the bar puts it back).
  The buttons of each cell do the same.
- `Ctrl+Shift+Up` / `Ctrl+Shift+Down`, or `Shift`+click on a cell's head,
  select several cells in a row (their heads highlighted, their count in
  the status bar); moving, deleting, running and the cell type then take
  them all, from the keys or from the buttons of a selected cell. `Esc`,
  `Ctrl+Up` / `Ctrl+Down` or going to another cell drop the selection. A
  click on a cell's head goes to that cell. **Split Cell** in the right-click
  menu of a cell's source splits it at the cursor (or before and after the
  selection), as in JupyterLab: the outputs stay with the last part.
- `Ctrl+Shift+C` / `Ctrl+Shift+X` copy / cut the cell (the selected
  cells), `Ctrl+Shift+V` pastes the cells copied below it (from any
  notebook tab, outputs included; the pasted cells are selected).
  `Ctrl+Shift+M` merges the selected cells into the first, or the cell
  with the next one, as in JupyterLab: their sources joined by a blank
  line, the first one's type, the outputs dropped. **Undo** in the bar
  puts back the cells deleted, cut or merged last.
- A right click on a cell's head, its `Out` head or its folded code opens
  the **cell menu**: run, copy, cut, paste, merge, insert, move and delete
  (the selected cells when the cell is one of them). A right click in the
  text of a cell opens the text menu (cut, copy and paste text), with
  **Split Cell**.
- A Markdown cell with headings opens a **section**: the cells after it up
  to the next heading of the same level or higher. The arrow at the left of
  its head (the explorer's), or `Tab` on the rendered cell, folds it: its
  cells are hidden and a note says how many, a click on the note unfolds
  it. `Shift+Tab` folds every section, or unfolds them all when all are
  folded. The outputs of a code cell come under an `Out [n]:` head (`n`:
  the run that gave them); a click on it hides them, the head then says
  how many are hidden. The arrow first in a code cell's head folds its
  code: only its first line stays, with how many lines follow; a click on
  it (or `Enter`) unfolds it. All three are kept in the notebook as JupyterLab
  keeps them, so a
  notebook folded here opens folded in JupyterLab. Folded cells still run
  with **Run All**; `Ctrl+Up` / `Ctrl+Down` and `Shift+Enter` skip them,
  and going to a hidden cell (from the tagbar, or a new cell inserted in a
  folded section) unfolds its section.
- `Ctrl+K Ctrl+O` (or the list button after the kernel's) shows the
  **tagbar** beside the cells: the headings of the Markdown cells, nested by
  level. It follows the current cell; `Enter` or a click goes to the
  heading's cell, `Esc` comes back to the cells, `q` or `Ctrl+K Ctrl+O`
  hides it. A new notebook tab shows it when Preferences → Editor shows the
  tagbar of new editor tabs.
- The bar adds a code cell (`<>` button) or a Markdown cell (M↓ button)
  below the current one. Its **⋯** menu, at the right end, clears every
  output (**Clear Outputs**) and opens the file as JSON text in an editor
  tab (**Edit as JSON**). In a narrow pane the buttons on the left are cut
  first: the kernel's button, the list button and the menu stay in sight.
- The notebook saves itself shortly after each change, when the tab closes
  and at quit (`Ctrl+S` saves at once; a new notebook made with the **+**
  button asks for a file name first). It is written as Jupyter writes it,
  so an unchanged cell gives no difference in git.

An nbformat 3 or damaged notebook opens as text.

## Tabs and panels

| Key | Action |
|---|---|
| `Ctrl+S` | Save (Emacs `C-x C-s`, Vim `:w`) |
| `Ctrl+Shift+S` | Save As (Emacs `C-x C-w`, Vim `:saveas`) |
| `Ctrl+W` | Close the tab (Vim `Ctrl+W c`; Emacs and Org-mode tabs keep `C-w` for "kill region") |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous tab (Vim `gt` / `gT`, Emacs `C-x <right>` / `C-x <left>`) |
| `Ctrl+R` / `F2` | Rename the file of the tab (only `F2` in Emacs and Org-mode tabs) |
| `Ctrl+Alt+N` | Show or hide line numbers |
| Middle click on the title | Close the tab |
| Right click on the title | Change the mode, line numbers, show the tagbar (code and Markdown), show the minimap (this tab only), reload from disk, compare with saved / HEAD / another file, move, split or close the tab |

### Files changed on disk

Open tabs watch their file on disk and follow the conventions of their mode:

- **Notepad**: an unmodified buffer reloads in place, keeping the cursor and
  scroll position. When you have unsaved edits (or the file was removed), a
  banner at the top of the tab offers **Compare** (side-by-side diff against
  disk), **Reload** and **Keep Mine**, and saving (`Ctrl+S`) asks before
  overwriting external changes.
- **Vim**: with `:set autoread` (on by default; `:set noautoread` turns it
  off), an unmodified buffer reloads automatically. Otherwise Vim warns in the
  command line (`W11` / `W12`); `:e!` reloads, `:checktime` checks the file
  now, and `:w` refuses to overwrite until you use `:w!`.
- **Emacs** and **Org-mode**: automatic reload is off by default (`M-x
  auto-revert-mode` toggles it for the tab). Changes are reported in the echo
  area; `M-x revert-buffer` reloads from disk, and `C-x C-s` asks `y/n` in the
  minibuffer before overwriting.

### The dedicated editor panel

By default editor tabs share the preview panel. The button at the start of
the tab bar (**Split Preview Tab from Main Panel**, shown once a tab is
open) moves them to a panel of their own, beside the preview, so you can
read one file while editing another. Canvas, notebook, terminal and video tabs
move with them. The same button (**Merge Tabs into Main Panel**) docks them all back.
While the panel is shown, the button next to it (**Swap Preview and Editor
Panels**) puts the editor panel on the other side of the preview, and back;
each workspace keeps its side, and saved layouts remember it.

### Splitting

`Ctrl+Alt+Arrows` (or `Ctrl+Alt+H` / `J` / `K` / `L`) moves the current tab
to a new group on that side, splitting the panel. From the main panel,
**right** opens the dedicated editor panel; from it, **left** docks the tab
back (the other way round when the editor panel is left of the preview).

You can also drag a tab: drop it on another tab bar to move it there, or
near the edge of an editor to split that side.

To see two places of one file at once, right-click its tab title and pick
**Split Right** or **Split Down** (Emacs `C-x 3` / `C-x 2`, Vim `Ctrl+W v` /
`Ctrl+W s`, `:vs` / `:sp`): a second tab shows the same file beside or
below. Both show the same text as you type and share the undo history; each
keeps its own cursor and selection. Closing one (Emacs `C-x 0`, Vim
`Ctrl+W q` / `:clo`) keeps the other open, and the unsaved changes with it;
Emacs `C-x 1`, Vim `Ctrl+W o` / `:only` close the other views of the file.
In Vim mode the views share one Vim: mode, registers and undo history.

The right-click menu of a tab title also copies the file's name (**Copy
Name**), its path from the root of its git repository (**Copy Git Relative
Path**, only inside a repository) or its absolute path (**Copy Path**).

Saving a file whose preview is rendered from its text (Markdown, Org, HTML,
JSON, the PDF of a LaTeX document...) updates the preview, and shows the
file there even when the preview showed another file; selecting the tab
of such a file, or coming back to it from the explorer, shows it there too (as last saved; a LaTeX document: its
PDF, when it was built); coming back to the explorer shows its selection
again. To keep the
preview as it is while you work, turn off **Update Preview** in the
right-click menu of the tab; turning it back on brings the preview up to
date and lets the saves update it again.

## Choosing the mode of a tab

A new tab takes the **global mode** shown in the top bar. To change the
mode of one tab, right-click its title and pick **Notepad**, **Emacs** or
**Vim**; the current mode is marked. The top bar keeps showing the
global mode.

The **Editor** section of the Preferences (`Ctrl+,`) sets the global mode
kept for the next launches, whether new tabs show line numbers and wrap
long lines (`-e` on the command line wins for one launch), and whether the
code and Markdown tabs show the tagbar (the open tabs too), and whether the
editor tabs (the open tabs too), the preview and Help show the minimap.
**Update the preview from the editor** turned off starts every tab, the
open tabs too, with **Update Preview** off.

In Emacs mode, `M-x org-mode` turns on Org-mode editing for any file, and
`M-x text-mode` turns it off.

The bar at the bottom of a tab tells about its file in the style of its
mode: the git branch, the path from the repository root (or the current
folder), a mark when there are unsaved changes, the language, the line
ending and encoding, the code navigation source and, with a language
server, the number of errors and warnings.

- Notepad: `⎇ main   src/main.c •` on the left, then
  `Ln 3, Col 7 | 100% | C | Unix (LF) | UTF-8 | clangd: 1 error, 0 warnings`.
- Emacs: `-U:**-  src/main.c  Top (0%)  L3 C7  Git-main  (C clangd Flymake[1 0])`.
- Vim (airline style): `NORMAL  ᚠ main  src/main.c [+]` on the left, then
  `word  c  utf-8[unix]    42% ☰   42/100 ㏑ :  7` on the right (the word under
  the cursor, filetype, encoding and format, percent, line/total, column);
  the mode and the percent, line and column are in the mode's colour.

## Notepad mode

The keys of a usual desktop editor:

| Action | Keys |
|---|---|
| Cut, copy, paste, select all | `Ctrl+X`, `Ctrl+C`, `Ctrl+V`, `Ctrl+A` |
| Undo, redo | `Ctrl+Z`, `Ctrl+Y` or `Ctrl+Shift+Z` |
| Find, replace | `Ctrl+F`, `Ctrl+H` (`F3` / `Shift+F3`: next / previous, `Esc`: close) |
| Go to line | `Ctrl+G` |
| Indent, unindent | `Tab`, `Shift+Tab` |
| Align left, center, right, justify | `Ctrl+L`, `Ctrl+E`, `Ctrl+R`, `Ctrl+J` |
| Comment or uncomment the lines | `Ctrl+/` |
| Move the lines up, down | `Alt+Up`, `Alt+Down` |
| Copy the lines up, down | `Shift+Alt+Up`, `Shift+Alt+Down` |
| Delete the lines | `Ctrl+Shift+K` |
| Format, code actions (language server) | `Shift+Alt+F`, `Ctrl+.` |

Every match of a search is highlighted; the case is ignored. The line keys
take the lines of the selection (not the last one when the selection ends
at its start), else the line of the cursor, as VS Code does. `Ctrl+/` uses
the comment of the file's language (`//`, `#`, `--`, `<!-- -->`...):
when every line is commented already, it uncomments them.

`Ctrl+Shift+P`, from anywhere, lists the commands: those of the editor
tab (format, rename, go to definition, move lines...) and of the window
(go to file, search in files, tasks, terminal, preferences), with their
keys. Type part of a name, then `Enter`; the commands run last come
first.

## Emacs mode

A GNU Emacs look: a mode line and a minibuffer (echo area) at the bottom of
the tab.

| Action | Keys |
|---|---|
| Move | `C-f` `C-b` `C-n` `C-p`, `M-f` `M-b`, `C-a` `C-e`, `M-<` `M->`, `C-v` `M-v`; `M-a` `M-e` sentence, `M-{` `M-}` paragraph, `C-M-f` `C-M-b` expression |
| Several times | `C-u 5` before a command (`C-u - 5` backward) |
| Mark, kill, copy, yank | `C-SPC`, `C-w`, `M-w`, `C-y`; `C-k` kill line, `M-d` / `M-DEL` kill word; kills in a row make one text |
| Older kills | `M-y` right after `C-y` (one kill ring for all the tabs) |
| Back to the mark | `C-x C-x` exchanges it with point, `C-u C-SPC` goes to it, then to the older ones |
| Incremental search | `C-s` / `C-r` (`RET` stops, `C-g` goes back) |
| Query replace | `M-%`, from point or in the region: `y` / `n` for each match, `!` all the rest, `^` back, `q` stop |
| Undo, redo | `C-/` or `C-_`, `M-_` |
| Exchange characters, words, lines | `C-t`, `M-t`, `C-x C-t` |
| Join lines, blanks | `M-^`, `M-SPC` one blank, `C-x C-o` empty lines |
| Comment lines | `M-;` |
| Fill paragraph, case | `M-q` (`C-u 80 C-x f` sets the width), `M-u` / `M-l` / `M-c` |
| Go to line | `M-g g` |
| Keyboard macro | `F3` records, `F4` ends then plays (`C-u 0 F4`: until the end of the text) |
| Rectangle, register | select `C-x SPC` (then `C-w`, `M-w`, `C-t`), `C-x r k`, `C-x r y`, `C-x r t`; `C-x r s x`, `C-x r i x`, `C-x r SPC x`, `C-x r j x` |
| Regular expression | search `C-M-s` / `C-M-r`, replace `C-M-%` (`\(...\)` a group, `\1` in the replacement) |
| Shell command | `M-!`, with the region `M-\|` (`C-u` before: its output goes into the text) |
| Commands by name | `M-x` (`Tab` completes, `M-p` the ones before) |

`C-g` or `Esc` cancels a command in the minibuffer.

## LaTeX documents

`F7` in a `.tex` file compiles its document (a build task, see
[Build and test tasks](code-navigation.md#build-and-test-tasks)) and shows
the PDF in the preview; saving it (`Ctrl+S`, `:w`, `C-x C-s`) does the same
in the background, as Overleaf does, unless **Preferences → Editor →
Compile LaTeX documents when saved** is off. The
PDF then follows the cursor: moving in the `.tex` file scrolls the preview
to the place of the line (SyncTeX, through the `synctex` command of TeX
Live), at the height of the cursor in the editor. After a compilation, the
place stays where it was in the preview. And back: `Ctrl+Click` on a page
of the PDF opens the source at the line of that place (`synctex edit`), the
chapter file too.

- The command is `latexmk` when it is installed, else Tectonic, else
  `pdflatex`, `xelatex` or `lualatex` run once. The engine comes from a
  `% !TEX program = xelatex` line, else from the packages (`fontspec`,
  `unicode-math` and `polyglossia` need XeLaTeX; `luacode` LuaLaTeX). A
  `latexmkrc` in the folder of the document chooses it instead: as it can run
  any program, you are asked once per folder whether to use it. The
  [Diagnostics tab](lookinfiles:diagnostics#latex) says which one is found.
- A chapter is compiled through its main document: the file named by a
  `% !TEX root = ../main.tex` line, else the document of its folder (or of
  the folder above) that includes it with `\input` or `\include`, else
  `main.tex`.
- Errors, warnings and bad boxes go to the **Build** tab, read from the
  document's `.log`, with the source line of each error. `Enter` or a
  double click opens the place in an editor tab, `F8` / `Shift+F8` go from
  one to the next, and they are underlined in the editor and listed in
  Problems. When there is no PDF, the Build tab comes in front to say why.
- `Shift+F7` also offers `latexmk -C` (remove the files of the
  compilation), the other tasks of the project (a `Makefile` above...), and
  makes one of them what `F7` runs there; a save always compiles the
  document. `Ctrl+F7` stops a compilation.
- The files of the compilation (`.aux`, `.log`, `.synctex.gz`...) are
  written next to the document. A save during a compilation starts it
  again; it never stops another task (a running `make test`).
- On a remote machine, the document is compiled there (`latexmk` must be
  installed on the machine).
- With [texlab](https://github.com/latex-lsp/texlab) installed (the
  language server of LaTeX, see the
  [Diagnostics tab](lookinfiles:diagnostics#lsp-latex)), the code features
  work in `.tex` and `.bib` files: completion of commands, environments,
  `\ref` and `\cite` keys (from the `.bib` files), go to the `\label` or
  the bibliography entry (`F12`), the references of a label
  (`Shift+F12`), renaming a label in every file (`Shift+F2`).
- Writing, in every mode: `Enter` after `\begin{itemize}` adds the line
  inside and `\end{itemize}`; typing in the name of a `\begin` renames its
  `\end` too (and the other way round); `Ctrl+Shift+\` (Emacs `C-M-a` /
  `C-M-e`, Vim `%`) goes to the matching `\begin` / `\end`. `Ctrl+B` /
  `Ctrl+I` put `\textbf{}` / `\textit{}` around the selection,
  `Ctrl+K Ctrl+E` an environment around the selected lines (or a new one)
  and `Ctrl+K Ctrl+W` any command; Emacs has the AUCTeX keys (`C-c C-e`,
  `C-c C-f C-b`, `C-c ]`...), Vim `:Env {name}`. See
  [the keys](../keyboard.md#latex-editing).

## Code features

In source files every mode can go to a definition, list references and show
help cards. See [code navigation](code-navigation.md).

Lines changed since the last commit get a coloured bar in the margin
(green: added, blue: modified, red: deleted), updated as you type. See
[Git](git.md).

The full key lists of each mode are in the
[keyboard reference](../keyboard.md#editor-tabs).
