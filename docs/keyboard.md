# Keyboard reference

Every shortcut of LookinFiles, by panel and editor mode. The same list is
available inside the application with `?` (it shows the keys of the current
global mode); `F1` opens the [user guide](user-guide/README.md).

**Global mode.** The mode shown and picked in the top bar (or set with
`-e` / `--editor`) is the mode of new editor tabs and of the navigation keys
of the explorer, the viewer and their search bars. The top bar always
shows the global mode, never the mode of an editor tab. The explorer and the
preview each have their own search bar, at the bottom of the panel, drawn like
the search of an editor tab in the global mode: a Notepad find bar (`Find:`,
Find Next / Find Prev, "Cannot find" message), an Emacs I-search minibuffer
(`I-search:`, `Failing` / `Wrapped` prompts, `[n/total]` match count), or a
Vim `/` command line (`E486: Pattern not found`, `search hit BOTTOM`). The
bindings are strict: only the keys of the mode navigate (the Vim letters `j`
/ `k`, `gg` / `G`, `/`, `n` / `N`... only in Vim mode). The arrows, `Home` /
`End` and `Page Up` / `Page Down` work in every mode, and so do the view
actions (`a`, `d`, `r`, `o`, `i`, `m`, `?`...):

| Action | Notepad | Vim | Emacs |
|---|---|---|---|
| Next / previous entry, line | `Down` / `Up` | `j` / `k` | `C-n` / `C-p` |
| Expand / collapse (explorer) | `Right` / `Left` | `l` / `h` | `C-f` / `C-b` |
| First / last | `Ctrl+Home` / `Ctrl+End` | `gg` / `G` | `M-<` / `M->` |
| Page down / up | `Page Down` / `Page Up` | `Ctrl+F` / `Ctrl+B` | `C-v` / `M-v` |
| Scroll the selection to center / top / bottom | | `zz` / `zt` / `zb` | `C-l` (in turn) |
| Search | `Ctrl+F` (`Enter` / `F3`: next, `Shift+Enter` / `Shift+F3`: previous, `Esc`: close) | `/` (`n` / `N`: next / previous) | `C-s` / `C-r` (again: next / previous, `RET`: stop, `C-g`: back to the start) |
| Edit the file in the dedicated editor panel | | `t` (focus in the editor) | `C-o` (focus stays) |
| Next / previous panel | `F6` / `Shift+F6` | `Ctrl+W w` / `Ctrl+W W` (also `h` / `l`) | `C-x o` |
| Next / previous tab | `Ctrl+Tab` / `Ctrl+Shift+Tab`, `Ctrl+PgDn` / `Ctrl+PgUp` | `gt` / `gT`, `Ctrl+PgDn` / `Ctrl+PgUp` | `C-x <right>` / `C-x <left>` |
| Close the tab | `Ctrl+W` | `Ctrl+W c` | |

The panel and tab keys also work from editor tabs of the same mode (Vim:
also `:tabnext` / `:tabprevious`, `:bnext` / `:bprevious`); `Alt+Left` /
`Alt+Right` work everywhere. The tab keys switch the tabs of the notebook
that has the focus and put the focus in the new tab; from the explorer they
switch the tabs of the preview panel and the explorer keeps the focus.
Clicking a tab also puts the focus in it; a middle click on an editor,
**References**, **Search**, **Problems** or **Build** tab closes it, and so
does `Ctrl+W` (Notepad) / `Ctrl+W c` (Vim) on these four tabs when they have
the focus or are in front in the preview panel. They move to another pane
like an editor tab: drag the tab, or right-click it. In the **Git**,
**References** and **Search** tabs, the navigation keys of the global mode move in the list
(`Enter` opens). A key sequence left unfinished (`g`, `C-x`, `Ctrl+W`, a
count) is dropped when the focus moves to another panel or tab.

## Global

| Key | Action |
|---|---|
| `Ctrl+Q` | Quit |
| `F1` | User guide, in a **Help** tab of the preview panel (also a click on the top bar's **Help** button, which closes the tab when shown; a right click on it shows the cheat sheet) |
| `?` | Show / hide the shortcut cheat sheet |
| `Ctrl+F` (Notepad), `/` (Vim), `C-s` (Emacs) | (In help panel) Filter the shortcuts: only those whose section, key or description hold every word typed (case and accents ignored); `Enter` / `Esc` go back to the list, `Esc` again closes it |
| `Up Up Down Down Left Right Left Right A B Enter` | (In help panel) Unlock Game Mode in this workspace |
| `f` | Toggle fullscreen |
| Pointer on a split border, double click on it | A bar beside the middle of the border (for a second once the pointer leaves it) collapses the panel on either side (or expands it back), or puts the border at 1/3, 1/2 or 2/3 (on the explorer's border: its default width of 260 pixels, fitted to its widest visible name, at most 40% of the window, 1/5 or 1/2); a double click splits it in half (gives the explorer its default width on its border); the border of a collapsed panel is a coloured strip, a click on it expands the panel (the preview, the explorer and the terminal panel do not collapse from a border: they have their top-bar buttons) |
| `Alt+Left` / `Alt+Right` | Move the focus between the open panels (a tagbar on screen comes right after its text) |
| `Ctrl+W w` / `Ctrl+W W` (Vim), `C-x o` (Emacs), `F6` / `Shift+F6` (Notepad) | Focus the next / previous panel (global mode, or the mode of the focused editor tab) |
| `Ctrl+W c` (Vim), `Ctrl+W` (Notepad) | Close the focused editor tab, or the current one if it is on screen (global mode, or the mode of the focused editor tab; asks first when there are unsaved changes); in a terminal, `Ctrl+W` goes to the shell |
| `gt` / `gT` (Vim), `C-x <right>` / `C-x <left>` (Emacs), `Ctrl+Tab` / `Ctrl+Shift+Tab` (Notepad), `Ctrl+PgDn` / `Ctrl+PgUp` (Vim, Notepad) | Next / previous tab of the focused notebook (from the explorer: of the preview panel) |
| `Alt+1` … `Alt+8` | Switch virtual workspace (or click the top-bar workspace map) |
| `Alt++` / `Alt+-` | Add a workspace with the default layout / close the current one |
| `Alt+R` | Recent folders and files, most recent first, filtered as you type: `Enter` on a folder makes it the explorer's folder, on a file shows it (`Ctrl+Enter` edits it) |
| `Alt+L` | Workspace layouts: a list that shows each layout in full as you move through it (`Alt+L` again: the next one); **Auto** puts the open files in a grid made for their number; `Enter` applies it, `Escape` puts everything back as it was; **Edit Layouts…** saves the current panels under a name (`Default` for new workspaces), deletes one or resets the default (Emacs editor tabs keep `M-l`) |
| `Alt+Shift+Left` / `Alt+Shift+Right` | Previous / next layout in this workspace's layout history (also the arrows on either side of the top bar's layouts button; panel toggles, resizes, splits, tab pane moves and applied layouts; Org-mode headings, tables and list items keep `Alt+Shift+Arrows`) |
| `Ctrl+,` | Preferences (also the top bar's gear button), on the section shown last: Appearance (themes and fonts), Editor (mode, line numbers and wrap of new editor tabs, a vertical line at a column in every editor tab and in code previews, saving the project's files before a task), Window (size at startup), Layouts (terminal, its place, preview and editor tagbar of the Auto layout), Code navigation (edit `lsp.ini`); Apply keeps every change, Cancel restores them all |
| `Alt+T` | Preferences on Appearance: pick a theme (applied as you select it), set your interface and code fonts, save the current look as a theme, edit or delete your themes |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | Larger / smaller fonts (interface and code together), or back to the theme's sizes (on the Canvas tab: its zoom) |
| `Ctrl+Shift+P` | The command palette: the commands of the current editor tab (format, code actions, rename, definition, references, symbols, problems, comment and move lines, save...) and of the window (go to file, search in files, tasks, terminal, preferences, quit) with their keys; type part of a name (the letters in order), `Up` / `Down`, `Enter` runs it; the commands run last come first (a terminal keeps `Ctrl+Shift+P`) |
| `Ctrl+P` (Notepad, Vim), `C-x C-f` (Emacs) | Go to a file of the project (its git repository, else the current folder): type part of its name or path, the best matches first; with nothing typed, the recently opened files come first; `Enter` shows it in the explorer, `Ctrl+Enter` opens it in an editor tab (Vim editor tabs and terminals keep `Ctrl+P`) |
| `Ctrl+Alt+O`, `M-g s` (Emacs) | Symbols of the project of the explorer's folder (its git repository, else the folder), in every language: type part of a name, `Up` / `Down`, `Page Up` / `Page Down` move in the list from the field, choose a kind beside it (functions, macros, types..., each with how many symbols match; `Alt+K` / `Alt+Shift+K` next / previous kind that has some, as the dialog's foot says; kept for the next search), `Enter` opens the file at the symbol in an editor tab (a language server, else ctags, else the built-in index; from an editor tab, the project of its file, see [Code navigation](#code-navigation)) |
| `Ctrl+Shift+F` | Search in files: a text in every file of the project, on the Notes page in the text of the notes (every note, not the trash; no file patterns) (any case; the editor selection is filled in), searched in the background; in the dialog `Alt+M` matches the case, `Alt+W` whole words, `Alt+R` a regular expression, `Alt+L` the letters in order, not next to each other; `Alt+N` / `Alt+X` go to the files to include / exclude (patterns such as `*.c, src/`), `Alt+I` includes the files git ignores (all kept for the next search); the results are listed by file in a **Search** tab (`Enter` or a double click opens one, the cross closes the tab). Unsaved changes are not searched (Emacs editor tabs keep `C-S-f`) |
| `F7` | Run the task chosen last in the project of the focused editor tab's file, else of the explorer's folder (at first its first task: `make`, `cargo build`, `npm run build`...); the output and its messages in a **Build** tab; from the Build tab, the task it shows; see [Build and test tasks](user-guide/code-navigation.md#build-and-test-tasks) (terminals keep the function keys) |
| `Shift+F7` | Choose the task to run among the project's (filtered as you type, `Enter` runs it; `F7` then runs it again, also in the next sessions) |
| `Ctrl+F7` | Stop the running task and what it started |
| `F8` / `Shift+F8` | While the Build tab is open: next / previous error or warning of the task, opened in an editor tab (otherwise, in a Notepad editor tab: the next / previous diagnostic of the file) |
| `F5` / `Shift+F5` / `Ctrl+Shift+F5` (editor tabs, Debug and Build tabs) | Debugger: start debugging the program of the tab's file or continue / stop / restart (Python: the file; compiled: built first with the project's task as `F7`, then the program kept for the project, asked the first time); see [Debugging](user-guide/debugging.md) |
| `Ctrl+F5` (editor tabs, Debug and Build tabs) | Debugger: build, choose the program again (and its arguments), start |
| `F9` (editor tabs), a click left of the line numbers | Set or remove a breakpoint on the cursor's line (a red dot; hollow until the debugger takes it) |
| `F6` / `F10` / `F11` / `Shift+F11` (editor tabs, Debug tab) | Debugger: pause / step over / step into / step out |
| `Ctrl+T` | Open a terminal in a new tab of the focused terminal pane (exit the shell to close it); drag a tab to reorder it, onto another pane to move it there (the preview and editor panels too, beside the files), or near a pane edge to split that side (a Vim editor tab in Insert keeps `Ctrl+T`) |
| `Ctrl+Shift+T` | Open a terminal in a new pane below the focused one |
| `Ctrl+PgDn` / `Ctrl+PgUp` | In a terminal: next / previous tab of its pane (in the editor area, editor tabs included) |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | In a terminal: copy the selected text / paste the clipboard (select with the mouse) |
| `Ctrl+Shift+L` | Stack the terminal under the viewer, or put it back beside it |
| `Ctrl+Shift+B` | Open an empty browser tab in the preview panel, the focus in its address bar (needs WebKitGTK 6.0, or WebView2 on Windows; Emacs editor tabs keep `C-S-b`); see [Browser tabs](#browser-tabs) |
| `Ctrl+A` | Switch between the files and bookmarks views |
| `Ctrl+U` | Switch between the files and notes views |
| `Ctrl+Shift+R` | Switch between the files and remote machines views |

## Explorer panel

| Key | Action |
|---|---|
| `Down` / `Up` (Vim: also `j` / `k`; Emacs: `C-n` / `C-p`) | Next / previous visible entry |
| `Home` / `End` (Notepad: also `Ctrl+Home` / `Ctrl+End`; Vim: `gg` / `G`; Emacs: `M-<` / `M->`) | First / last entry |
| `Page Down` / `Page Up` (Vim: also `Ctrl+F` / `Ctrl+B`; Emacs: `C-v` / `M-v`) | One page down / up |
| `zz` / `zt` / `zb` (Vim), `C-l` (Emacs, in turn) | Scroll the selected entry to the center / top / bottom |
| `Space` | Expand / collapse the selected directory |
| `Right` (Vim: also `l`; Emacs: `C-f`) | Expand the selected directory or archive, or step into its first child |
| `Left` (Vim: also `h`; Emacs: `C-b`) | Collapse the selected directory, or jump to its parent |
| `Enter` / double click | Expand a directory, open a file in the editor (a video: in a **Video** tab; a Jupyter notebook: in a notebook tab), open a bookmark |
| `Ctrl+Enter` | Enter the selected directory as the new root |
| `Backspace` / `Alt+Up` | Parent directory (or back to the files view) |
| `Shift+H` / `Shift+L`, mouse back / forward buttons | Back / forward in the folders this workspace showed, the entry selected when it was left selected again (also the arrows of the top bar; a right click on one lists the folders before / after) |
| `/`, then `n` / `N` (Vim) | Search entries by name, next / previous match |
| `Ctrl+F`, `F3` / `Shift+F3` (Notepad) | Search entries by name, next / previous match |
| `C-s` / `C-r` (Emacs) | Search forward / backward as you type; again for the next / previous match, `C-g` back to the start |
| `t` (Vim), `C-o` (Emacs) | Open the selected file in the dedicated editor panel (Vim: the editor gets the focus, like netrw's `t`; Emacs: the explorer keeps it, like dired's `C-o`) |
| `a` / `Shift+A` | New file / new folder in the selected directory |
| `F2` / `r` | Rename the selected file or folder |
| `e` | Open the selected text file in the editor (as `Enter` does; also in the preview panel); nothing on media and binary files |
| `d` / `Delete` | Move the selected file or folder to the trash (asks first) |
| `u` | Undo the last move to the trash or rename (also the Undo button of the explorer bar message) |
| `i` / `I` | Toggle hidden files |
| `o` | Cycle the sort: name, date, size, extension |
| `Shift+S` | Disk usage of the selected folder (of a selected file's folder) in the **Disk Usage** tab |
| `Shift+F` | Deep search in the selected folder (of a selected file's folder) in the **Deep Search** tab |
| `Ctrl+D` | Bookmark the selected entry or the current directory |
| `m` | Toggle the rendered / raw preview of the selected file |
| `+` / `-` / `0` | Zoom the previewed image, PDF or slides in / out / back to the fitted size |
| Right click | Context menu. Files view: open, open in the side panel (text files) or with the default application (other files), in a browser tab (HTML files), open a terminal in a folder, disk usage of a folder, search in a folder, rename, move to the trash, copy the path, its Git history, bookmark, undo; on an empty area: new file, new folder, terminal |

**Bookmarks view**

| Key | Action |
|---|---|
| `Enter` / `Right` (Vim: also `l`; Emacs: `C-f`) | Open the bookmark (directory, file or URL: web pages in a browser tab when built with WebKitGTK, or WebView2 on Windows) / expand the folder |
| `a` / `Shift+A` | Add a bookmark / a folder (inside the selected folder) |
| `F2` / `r` | Edit name, location and folder (a folder: name, icon and parent) |
| `d` / `Delete` | Delete the selected bookmark or folder |
| `Shift+K` / `Shift+J` | Move the selected item up / down |
| `o` | Cycle the sort: A–Z / Z–A |

**Notes view**

| Key | Action |
|---|---|
| `a` / `Shift+A` | New note (Markdown, Org-mode, Plain Text or Canvas) / new notebook |
| `Enter` | Edit the note: an editor tab, or the **Canvas** tab for a Canvas note |
| `F2` / `r` | Edit the note (title, format and notebook) or notebook (name and icon) |
| `m` | Move the note to another notebook (the edit dialog, on its notebook) |
| `d` / `Delete` | Move the note to the trash, or delete the notebook |
| `Shift+R` | Restore the note from the trash to its notebook |
| `Shift+K` / `Shift+J` | Move the selected note or notebook up / down |
| `o` | Cycle the sort: manual / A–Z / Z–A |

**Canvas tab** (a Canvas note: text boxes and pictures placed freely, saved
automatically; opens where a text file would, one tab per canvas, dragged like an
editor tab; it stays in its workspace)

| Key | Action |
|---|---|
| `V` / `R` / `D` / `O` / `A` / `L` | Tool: select, rectangle, diamond, ellipse, arrow, line (when not typing in a block) |
| `P` / `T` / `B` / `E` | Tool: pencil, text box, table, eraser; `Esc` goes back to select |
| Drag on the page with a shape tool or the pencil | Draw it (`Shift`: square, circle, line at a multiple of 45 degrees); an arrow or line end drawn on a block follows that block |
| Double click on the page, `Ctrl+Enter` | New text box (at the click, or below the selected block) |
| Double click on a shape, `Enter` on a selected shape | Type text inside it (centred; `Esc` when done) |
| `Ctrl+V` | Paste copied blocks, or a picture as a new block (at the pointer); text pasted outside a text box makes a text box |
| Right click on the page | Context menu: **Paste** puts at the click the copied blocks, a picture, or text (as a new text box) |
| `Ctrl+A` | Select every block not locked (while typing in a block: its text) |
| `Ctrl+C` / `Ctrl+X` | Copy / cut the selected blocks (other applications get their text) |
| `Ctrl+D` | Duplicate the selected blocks |
| `Ctrl+]` / `Ctrl+[` (`Shift`: to the front / back) | Bring the selected blocks forward / send them backward |
| `Ctrl+G` / `Ctrl+Shift+G` | Group the selected blocks (a click on one then selects the group; groups among them merged) / ungroup them |
| `Ctrl+Shift+K` | Lock the selected blocks in place (not moved, resized or deleted; text still edited), or unlock them |
| Drop image files | Copy them into the note as pictures |
| Drag the bar above a block (a picture or a shape: anywhere on it) / its corner (a shape: any corner or side) | Move / resize it, the opposite corner or side staying in place (pictures keep their proportions, shapes too with Shift); a selected block takes the other selected ones along |
| Drag the round handle above a selected rectangle, diamond or ellipse | Rotate it around its centre (`Shift`: steps of 15 degrees) |
| Drag a point / a segment middle of a selected arrow or line | Move that point (`Shift`: multiple of 45 degrees) / add a point there and bend it into a curve |
| Double click a point of a selected arrow or line, or click it then `Delete` | Remove that point (not an end: `Delete` then removes the whole line) |
| Drag on the empty page (`Shift`: add) | Select the blocks inside the box |
| `Shift+click` on a block | Add it to the selection, or take it out (the panel on the right aligns, distributes, orders, locks the selected blocks) |
| `Ctrl+B` / `Ctrl+I` / `Ctrl+U` / `Ctrl+Shift+S` / `Ctrl+E` / `Ctrl+Alt+1` | Bold, italic, underline, strikethrough, code, heading (the selection, or the text typed next) |
| `Ctrl+Space` / `Ctrl+Shift+C` | Toggle checkbox under cursor (`- [ ]` / `- [X]`) |
| `Esc` | In a text box: select the block; on a block: deselect |
| `Tab` / `Shift+Tab` | Next / previous block |
| Arrows (`Shift`: further) | Move the selected blocks |
| `Enter` | Edit the selected text box, or the text of the selected shape |
| `Delete` / `Backspace` | Delete the selected blocks (an empty text box goes away when left) |
| `Ctrl+wheel`, `Ctrl+=` / `Ctrl+-` | Zoom the page in / out (around the pointer with the wheel; 10 % to 400 %, the scale shown above the page) |
| `Ctrl+0`, click on the scale | Zoom back to 100 % (on the Canvas tab, instead of the font sizes) |
| Middle-button drag, `Space` held and a drag | Move the view (`Space` when not typing in a block) |
| `Ctrl+Z` / `Ctrl+Shift+Z`, `Ctrl+Y` | Undo / redo on the page: add, delete, move, resize, rotate, style, align, crop (while typing: the text of the box or cell) |
| `Ctrl+W`, middle click on the tab | Close the Canvas tab (saved first) |
| `Ctrl+Alt+Arrow` / `Ctrl+Alt+HJKL`, right click on the tab | Move the Canvas tab to the pane beside it, a new split, the editor panel or the preview panel, as an editor tab (the menu also closes it) |

**Video tab** (a video opened with `Enter` in the explorer: it plays in the
editor panel, one tab per file, dragged like an editor tab; it stays in its
workspace and pauses when out of sight. `Space` in the explorer still plays it
in the preview)

| Key | Action |
|---|---|
| `Space` / `k` | Play / pause |
| `Left` / `Right` | Seek 5 seconds back / forward |
| `Home` | Back to the start |
| `a` | Next audio track (language) |
| `s` | Next subtitles (those of the file, then the subtitle files beside it, then off) |
| `Ctrl+W`, middle click on the tab | Close the Video tab |
| `Ctrl+Alt+Arrow` / `Ctrl+Alt+HJKL`, right click on the tab | Move the Video tab to the pane beside it, a new split, the editor panel or the preview panel, as an editor tab (the menu also closes it) |

**Jupyter notebook tab** (a `.ipynb` notebook opened with `Enter` or `e` in
the explorer: its cells are edited one by one in the editor panel, one tab per
file, dragged like an editor tab. Code cells run in the notebook's Jupyter
kernel, started at the first run (needs Python 3 with `jupyter_client` and
the kernel, e.g. `ipykernel`) and stopped with the tab; the kernel's button
in the bar shows the notebook's kernel and chooses another installed kernel
(recorded in the notebook's metadata), the status bar under the cells its
state, the save state and the cell count; a line asked by the
code (`input()`) is typed in a row under the bar. Saved by itself shortly
after each change, when the tab closes and at quit; the bar runs every cell,
interrupts or restarts the kernel, adds cells, clears the outputs, or opens
the file as JSON text. HTML outputs (a pandas DataFrame: a grid of cells)
and Markdown outputs are shown rendered. Markdown cells are shown rendered; running one renders
it again. An nbformat 3 or broken notebook opens as text)

| Key | Action |
|---|---|
| `Shift+Enter` | Run the cell and go to the next one (a new code cell after the last) |
| `Ctrl+Enter` | Run the cell (a Markdown cell: render it) |
| `Enter` / double click | Edit a rendered Markdown cell (its source) |
| `Ctrl+Up` / `Ctrl+Down` | Previous / next cell (the cells of a folded section are skipped) |
| `Ctrl+Shift+Up` / `Ctrl+Shift+Down`, `Shift`+click on a cell's head | Select the cells from the current one up / down (moving, deleting, running and the cell type take them all; `Esc` drops the selection) |
| `Tab` (after a word in a code cell), `Ctrl+Space` | Complete the word by the running kernel, as JupyterLab does: one match is put in at once, several show in a list under the word, filtered as you type (`Up` / `Down`, `Page Up` / `Page Down` choose, `Enter` or `Tab` puts it in, `Esc` hides it); `Tab` at the start of a line or after a space indents, and so does any `Tab` before a cell has started the kernel |
| `Tab` / `Shift+Tab` (on a rendered Markdown cell with headings), click on the arrow of its head | Fold or unfold the section under the cell's headings / fold every section, or unfold them all when all are folded |
| `Ctrl+K Ctrl+O`, the list button of the bar | Show / hide the tagbar: the headings of the Markdown cells, beside the cells (it follows the current cell; `Enter` or a click goes to the heading's cell, `Esc` back, `q` hides; in it, the moving and search keys of the global mode; `Alt+Right` / `Alt+Left` go in and out). A new notebook tab follows Preferences → Editor, as an editor tab |
| `Alt+Up` / `Alt+Down` | Move the cell (the selected cells) up / down |
| `Alt+Enter` / `Alt+Shift+Enter` | Insert a code cell below / above (also the two insert buttons of each cell) |
| `Alt+Delete` | Delete the cell (the selected cells; **Undo** in the bar puts them back) |
| `Ctrl+Shift+C` / `Ctrl+Shift+X` / `Ctrl+Shift+V` | Copy / cut the cell (the selected cells) / paste the cells copied below it (also in the cell menu: right click on a cell's head) |
| `Ctrl+Shift+M` | Merge the selected cells into the first, or the cell with the next one (sources joined by a blank line, outputs dropped; **Undo** in the bar splits them again) |
| `Ctrl+S` | Save now |
| `Ctrl+W`, middle click on the tab | Close the notebook tab (saved first) |
| `Ctrl+Alt+Arrow` / `Ctrl+Alt+HJKL`, right click on the tab | Move the notebook tab to the pane beside it, a new split, the editor panel or the preview panel, as an editor tab (the menu also closes it) |

**Help tab** (the user guide, opened with `F1` or a click on the top bar's
**Help** button; the navigation keys of the global mode scroll it)

| Key | Action |
|---|---|
| `Tab` / `Shift+Tab` | Select the next / previous link |
| `Enter`, click | Follow the selected / clicked link (another page of the guide, or a web page in your browser) |
| `Shift+H` / `Shift+L`, mouse back / forward buttons | Back / forward in the pages visited |
| `Ctrl+F` (Notepad), `/` (Vim), `C-s` / `C-r` (Emacs) | Go to the search field above the page: `Enter` lists the sections of the guide that hold every word (case and accents ignored), `Esc` goes back to the page |
| `F3` / `Shift+F3` (Notepad), `n` / `N` (Vim) | Next / previous searched word in the page (a result opens its page with the words highlighted) |
| `?` | Show / hide the shortcut cheat sheet |
| `Ctrl+F` (Notepad), `/` (Vim), `C-s` (Emacs) | (In help panel) Filter the shortcuts: only those whose section, key or description hold every word typed (case and accents ignored); `Enter` / `Esc` go back to the list, `Esc` again closes it |
| `Up Up Down Down Left Right Left Right A B Enter` | (In help panel) Unlock Game Mode in this workspace |
| `Ctrl+W` (Notepad), `Ctrl+W c` (Vim), middle click on the tab | Close the Help tab |

**System Monitor tab** (CPU, memory, load, network, disks, filesystems and
processes, updated every second; opened by a click on the CPU chart of the top
bar, which closes it when shown; Linux and Windows; the navigation keys of the global
mode move in the process list)

| Key | Action |
|---|---|
| Click on a column header | Sort the processes by that column (again: reverse order) |
| `Ctrl+F` (Notepad), `/` (Vim), `C-s` (Emacs), or a click in the field above the list | Filter the processes: only those whose name, user or PID hold every word typed (any case) and that meet every condition: `cpu>10` (also `cpu>10%`), `mem>100M` (`K`, `M`, `G`, `T`; no unit: MB), `threads>=50`, with `>`, `>=`, `<`, `<=` (a process stays shown for three readings once its values no longer match, and as long as it is selected; the title gives how many match); `Enter` / `Down` go back to the list with the filter kept, `Esc` (Emacs: also `C-g`) empties the field, again goes back to the list |
| `Ctrl+W` (Notepad), `Ctrl+W c` (Vim), middle click on the tab | Close the System Monitor tab (also its cross) |

**Diagnostics tab** (what this computer is missing and how to install it;
opened from the **+** menu of the tab bars)

| Key | Action |
|---|---|
| `Ctrl+W` (Notepad), `Ctrl+W c` (Vim), middle click on the tab | Close the Diagnostics tab (also its cross) |

**Git tab** (the uncommitted changes and the history of the repository of
the current folder; the navigation keys of the global mode move in the lists)

| Key | Action |
|---|---|
| `v` (not in the filter field) | Next view: **Changes** (the uncommitted files: staged, not staged, untracked, and the patch of the selected one), **History** (the commits), **Statistics** (commits by day, hour, month and author, files by language), **Repository** (identity, remotes, branches, configuration), **Stashes & Tags** (the stashes and the tags, and what the selected one holds) |
| `Enter` / double click on a file of **Changes** | Preview it (the Preview tab comes in front) |
| `Enter` / click on a group of **Changes** (Staged, Changes, Untracked) or **Stashes & Tags** (Stashes, Tags) | Fold or unfold it (kept while the app runs) |
| `Left` / `Right` (Vim: `h` / `l`; Emacs: `C-b` / `C-f`) in **Changes** and **Stashes & Tags** | Fold / unfold the selected group; on a file or an entry, `Left` goes to its group |
| `s` in **Changes** | Stage the selected file, or every file of the selected group (a deleted file: its deletion) |
| `u` in **Changes** | Unstage the selected staged file, or the whole Staged group |
| `d` / `Delete` in **Changes** | Discard the changes that are not staged of the selected file or group (after a confirmation: the files go back to what is staged or committed; untracked files are left alone) |
| `c` in **Changes**, right click on a file or a group | Go to the commit message below the list; the right click also offers Stage, Unstage and Discard Changes |
| `Ctrl+Enter` in the commit message | Commit what is staged (the identity of the git configuration); with **Amend** checked, replace the last commit (its message is offered); `Esc` goes back to the list |
| `Ctrl+F` (Notepad), `/` (Vim), `C-s` (Emacs), or a click in the field above the list | Filter the commits: only those whose message, author (name or email) or hash hold every word typed (any case), searched through the whole history (100 at a time, like the list: the end of the list reads the next ones; beside the field, how many are listed); `Enter` / `Down` go back to the list with the filter kept, `Esc` (Emacs: also `C-g`) empties the field, again goes back to the list |
| `a` (not in the filter field) | **History**: the commits of every branch and tag, or of the current branch only again (the **All Branches** button) |
| `Ctrl+C` (Notepad), `y` (Vim), `M-w` (Emacs) | Copy the full hash of the selected commit |
| Right click on a commit | Copy its hash, its short hash or its whole message |
| `Ctrl+C` (Notepad), `y` (Vim), `M-w` (Emacs) in **Stashes & Tags** | Copy the name of the selected stash or tag (`stash@{0}`, `v1.0`) |
| Right click on a stash or a tag | Copy its name, its hash or its message |

**Disk Usage tab** (the room a folder and everything below it take, read in
the background; opened by `Shift+S` or the context menu of the explorer; the
navigation keys of the global mode move in the list)

| Key | Action |
|---|---|
| `Enter` / double click, `Right` (Vim: also `l`; Emacs: `C-f`) | Open the selected folder; on a file, show it in the explorer |
| `Backspace` / `Alt+Up`, `Left` (Vim: also `h`; Emacs: `C-b`) | Back to the parent folder |
| `F5` | Read the folder again |
| `v` | Next view under the list: treemap, wheel, histograms |
| Click in the centre of the wheel | Back to the parent folder |
| `Escape` | Stop the reading (what was read stays) |
| Click on a column header | Sort by that column (again: reverse order) |
| Right click on a row | Open the folder, show in the explorer, copy the path, exclude it from the calculation (out of the sizes at once, then the tree read again without it; the header button with the number excluded puts them back) |
| `Ctrl+W` (Notepad), `Ctrl+W c` (Vim), middle click on the tab | Close the Disk Usage tab (also its cross) |

**Deep Search tab** (the entries below a folder found by name, extensions
or category (images, videos...), type, size, last change and content, with no limit, searched in the
background; opened by `Shift+F`, the context menu of the explorer or the
**Search** button of a folder's preview; the navigation keys of the global
mode move in the list)

| Key | Action |
|---|---|
| `Enter` in a field | Search (a new search replaces the one running) |
| `F5` | Search again |
| `Escape` | Stop the search (what was found stays) |
| `Alt+M` / `Alt+W` / `Alt+R` / `Alt+L` | Content: match case / whole word / regular expression / letters in order |
| `Down` in a field | Go to the results |
| Typing in **Folder**, `Ctrl+Space` there | Suggest folders: the subfolders of the path typed (`~/pro` → `~/projects`), then the recent folders going on from it; any other text matches the recent folders as in `Ctrl+P`. `Down` / `Up` choose one, `Tab` completes with it (or the first) and lists its subfolders, `Enter` takes it, `Escape` hides them (also in the **Location** of a bookmark) |
| `Enter` / double click on a result | Show it in the explorer |
| `Ctrl+Enter` on a result | Open the file in an editor tab, at its first match |
| `Space` on a result | Preview it, at its first match (in the preview panel, the Preview tab comes in front with the focus; `Escape` there goes back to the results) |
| Click on a column header | Sort by that column (again: reverse order) |
| Right click on a result | Show in the explorer, open in an editor tab, copy the path |
| `Ctrl+Alt+Arrow` / `Ctrl+Alt+HJKL`, right click on the tab | Move the Deep Search tab to the pane beside it, a new split, the editor panel or the preview panel, as an editor tab (the menu also closes it); out of the preview panel, the result moved to is previewed beside it |
| `Left` / `Right`, `Home` / `End` in a chart | Move to the previous / next bar, the first / last one |
| `Enter` / `Space` / click on a bar of a chart | List only the files of that bar (again: every result) |
| `Ctrl+W` (Notepad), `Ctrl+W c` (Vim), middle click on the tab | Close the Deep Search tab and stop the search (also its cross) |

**Machines view**

| Key | Action |
|---|---|
| `Enter` | Connect the machine and browse it in the explorer (this computer: back to its files) / expand the folder |
| `c` | Connect the machine without leaving the view, or disconnect it when it is connected (this computer: back to its files) |
| `t` | Open an SSH terminal to the machine, without connecting it (this computer: a local terminal; a disk: a terminal in it) |
| `Enter` / `t`, `c` on a container | Open a terminal in it / start it, or stop it when it runs |
| `Enter` / `c`, `t` on a WSL distribution (Windows) | Browse its files / open a terminal in it |
| `Enter` / `c` on a disk | Browse the disk (mounted first if needed) / mount, unmount or eject it (a remote machine's disk: browse it) |
| `a` / `Shift+A` | Add a machine (inside the selected folder) / a folder |
| `F2` / `r` | Edit the selected machine (also its folder) or folder (name and icon) |
| `d` / `Delete` | Delete the selected machine, or folder (its machines move to the top level) |
| `F5` | Re-scan `~/.ssh/config` |

## Preview panel

| Key | Action |
|---|---|
| `Down` / `Up` (Vim: also `j` / `k`; Emacs: `C-n` / `C-p`) | Scroll one line down / up |
| `Ctrl+F` / `Ctrl+B` (Vim), `C-v` / `M-v` (Emacs) | Scroll one page down / up |
| `Home` / `End` (Notepad: also `Ctrl+Home` / `Ctrl+End`; Vim: `gg` / `G`; Emacs: `M-<` / `M->`) | Start / end of the file |
| `/`, then `n` / `N` (Vim) | Search in the content, next / previous match |
| `Ctrl+F`, `F3` / `Shift+F3` (Notepad) | Search in the content, next / previous match |
| `C-s` / `C-r` (Emacs) | Search forward / backward as you type; again for the next / previous match, `C-g` back to the start |
| `t` (Vim), `C-o` (Emacs) | Open the previewed file in the dedicated editor panel (in an Org-mode preview, `t` cycles the TODO keyword) |
| `e` | Open the file in the editor (text files) |
| `m` | Rendered / raw view: JSON, XML (tree / indented text), TOML, YAML (tree / as written), Markdown, HTML, Org, CSV, diffs, logs, calendars, contacts (rendered / text); fitted / 1:1 (images); pages / text (PDF, Word `.docx` / `.doc`, OpenDocument text); player / file details (video, audio); document, archive listing, certificate, ELF summary / hex dump |
| `o`, `Ctrl+K Ctrl+O` | Tagbar: the headings of a Markdown, HTML, Org, Word, OpenDocument or EPUB preview, the bookmarks of a PDF, or the symbols of source code, beside the text (`Enter` / click scrolls to one, `s` sorts symbols, `c` collapses / expands all, `Esc` back, `q` hides; the moving and search keys of the global mode, see [Code navigation](#code-navigation)) |
| `+` / `-` / `0`, `Ctrl+wheel` | Zoom an image, PDF or the slides of a presentation in / out / back to the fitted size |
| Right click on an image | Context menu: **Copy Image** copies the whole image to the clipboard |
| `PgDn` / `PgUp` | PDF: next / previous page; mailbox: from the list into each message and back |
| `Ctrl+G` (Notepad, Vim), `M-g g` (Emacs) | PDF: go to a page by its number (also **Go to Page…** in the right-click menus of the page and of the Preview tab) |
| Drag, double click, triple click, `Shift+Click` on a PDF page | Select text (over several pages too), a word, a line, up to there |
| `Ctrl+C` / `y` | PDF: copy the selected text |
| `Ctrl+Click` on a PDF page | PDF of a LaTeX document (with its SyncTeX file): open the source at the line of that place (SyncTeX inverse search) |
| `Space` / `p` | Play / pause the video or audio |
| `Left` / `Right` | Video: seek 5 seconds back / forward (also in the explorer, on the video shown; `h` / `l` still navigate) |
| `Tab` / `Shift+Tab` | Org-mode: fold the heading / cycle the global visibility |
| `Tab` | CSV, spreadsheets, SQLite: go to the filter above the table (`Tab` again: the column to sort by, its direction; `Enter` / `Esc`: back to the table) |
| Click on a column header | CSV, spreadsheets, SQLite: sort by the column: ascending, descending, then the order of the file |
| `y` | JSON, XML, TOML, YAML: copy the path of the value at the cursor (`$.servers[2].host`, `/feed/entry[2]/title`, `servers.alpha.ip`, `jobs.build.steps[1].run`, shown in the preview bar; also **Copy Value Path** in the right-click menu of the Preview tab) |
| `Tab` / `Shift+Tab` | JSON, XML, TOML, YAML: fold or open the object, array, element, table, mapping or sequence at the cursor (from a line of values or text: the one around it) / cycle the level: the outer members only, two levels, everything open |
| `t` | Org-mode: cycle the TODO keyword (the file's `#+TODO:` keywords; `TODO` → `DONE` → none by default) |
| `Space` / `Enter` | Org-mode: toggle the checkbox `[ ]` ↔ `[X]` (parents and `[n/m]` cookies follow) |
| Click | Org-mode: fold a heading, cycle a TODO, toggle a checkbox, open a link; JSON, XML, TOML, YAML tree: on a ▾ / ▸ twisty, fold or open the block |
| `Esc` | Close the search bar (at the bottom of the preview) |

### Diff tabs

Side-by-side and unified file comparisons (opened from the explorer or an
editor tab menu with **Select for Compare** / **Compare with…** / **Compare
with HEAD** / **Compare with Saved**, or **Compare** on the disk-change
banner); a Diff tab moves like an editor tab (`Ctrl+Alt+Arrow`, drag, tab
menu).

| Key | Action |
|---|---|
| `Alt+Down` / `Alt+Up` | Next / previous change hunk (Vim: `]c` / `[c`, Emacs: `M-n` / `M-p`) |
| `Enter`, double-click | Open the file in an editor tab at the current line |
| `F5` | Refresh the comparison from disk / `HEAD` |
| `Ctrl+W` (Vim `Ctrl+W c`), middle click on the tab | Close the Diff tab |

### Browser tabs

Web pages shown in tabs of the preview panel (built with WebKitGTK 6.0, or
Microsoft WebView2 on Windows; not in the AppImage);
a tab moves like an editor tab (dragged to another pane or a split,
`Ctrl+Alt+Arrow`, its menu).
`Ctrl+Shift+B` opens an empty one; links of the **Help** tab, web bookmarks
and **Open in Browser Tab** (right click on an HTML file) open one with the
page. A link or popup opened in a new window becomes a new tab next to it;
links the tab cannot show (`mailto:`, downloads) go to the default
application. The page keeps every other key (with WebView2, the page keeps
its editing keys, `Ctrl+C` / `V` / `X` / `A` / `Z` / `Y` / `F`, and the
other `Ctrl` and `Alt` shortcuts go to the application).

| Key | Action |
|---|---|
| `Ctrl+L` | Go to the address bar: type an address (`example.org`), a file path (`~/site/index.html`) or words to search, then `Enter` |
| `Esc` | In the address bar: back to the page's address and into the page; in the page: stop loading |
| `F5` | Reload the page (also the reload button, which stops a page loading) |
| Mouse back / forward buttons | Back / forward in the pages visited (also the arrows of the tab) |
| `Ctrl+Tab` / `Ctrl+Shift+Tab`, `Ctrl+PgDn` / `Ctrl+PgUp` | Next / previous tab of its pane |
| `F6` / `Shift+F6` | Focus the next / previous panel |
| `Ctrl+W` | Close the tab (also its cross, or a middle click on the tab) |
| `Ctrl+Alt+Arrow` / `Ctrl+Alt+HJKL`, right click on the tab | Move the browser tab to the pane beside it, a new split, the editor panel or the preview panel, as an editor tab (the menu also closes it) |

### Applications tab

The **Applications** entry of the **+** button of a tab bar opens it: the
applications a tab can hold (web browser, Jupyter notebook, Canvas,
Org-mode, Markdown, Vim, Emacs, Notepad). The search field keeps the
focus and filters the list as you type (names and descriptions).

| Key | Action |
|---|---|
| `Up` / `Down` | Previous / next application |
| `Page Up` / `Page Down` | Five applications up / down |
| `Enter` / click | Open the application in place of the Applications tab |
| `Esc` | Close the tab |
| `Ctrl+W` (Vim: `Ctrl+W c`) | Close the tab (also a middle click on the tab) |

## Editor tabs

Opening a file (`Enter` or double click in the explorer) adds a tab next to the
**Preview** tab. A bullet in the tab title marks unsaved changes.

| Key | Action |
|---|---|
| `Ctrl+S` | Save the file |
| `Ctrl+W` | Close the focused tab, or the current one if it is on screen (asks first when there are unsaved changes; not in Vim, Emacs and Org-mode tabs: Vim uses `Ctrl+W c`) |
| `Ctrl+Alt+Arrows` / `Ctrl+Alt+H J K L` | Move / split the tab left, down, up or right (right from the main panel opens the dedicated editor panel, left from it docks the tab back; the other way round when the editor panel is left of the preview) |
| `Ctrl+R` / `F2` | Rename the current text buffer (only `F2` in Emacs and Org-mode tabs: `C-r` searches backward) |
| `Ctrl+Alt+N` | Show or hide the line numbers of the tab (also `:set number` / `:set nonumber` in Vim mode, `M-x display-line-numbers-mode` in Emacs mode) |
| Right click on the tab | Change the mode (the current one is marked), show line numbers, wrap long lines (also `:set wrap` in Vim mode, `M-x visual-line-mode` or `toggle-truncate-lines` in Emacs mode), show the tagbar (code and Markdown tabs), show the minimap (this tab only), move, split or close the tab |
| Drag the tab | Onto a tab bar: move it there; near an editor edge: split that side |
| `Shift`+drag the tab onto another editor | Swap places with the tab shown there |

A tab opens in the global mode (top bar, initially the `--editor` one).
Its own mode is changed only from its menu (right click on the tab), which
shows the current one. In Emacs mode, `M-x org-mode` turns on Org-mode
editing and highlighting for any file, and `M-x text-mode` turns them off
(even for a `.org` file, whose folded headings are then shown).

### Code navigation

In source files (C, C++, Java, C#, Python, Shell, JavaScript / TypeScript,
Go, Rust, Lua, Ruby, Makefiles), go to the definition of the identifier under
the cursor (functions, macros, types, fields, enum constants, global
variables...) and come back. The lookup reads the files of the project (its
git repository, else the file's folder) in the background, unsaved tabs as
edited; when nothing is found, it goes to the first use of the name in the
current function. A language server is used first when one is installed
(see [Configuration](configuration.md#language-servers)). When [Universal Ctags](https://ctags.io) is installed, its
index is used (kept in `~/.cache/lookinfiles/tags/`, updated for the files that
changed), which also brings Objective-C, PHP, Perl, Kotlin, Swift, Scala,
Dart, Haskell, Elixir, Erlang, Julia, R and Tcl.

| Action | Notepad | Emacs | Vim |
|---|---|---|---|
| Go to the definition | `F12`, `Ctrl+Click` | `M-.`, `Ctrl+Click` | `gd`, `Ctrl+]`, `Ctrl+Click`, `:tag name` |
| Go to the declaration (prototype, `extern`) | `Ctrl+F12` | `C-u M-.` | `gD`, `:tag! name` |
| Back / forward | `Ctrl+Alt+-` / `Ctrl+Shift+-` | `M-,` / `C-M-,` | `Ctrl+O` / `Tab` (in the file, then across files) |
| Help card (signature, documentation, location) | `Ctrl+K Ctrl+I`, rest the mouse on a name | `C-h .`, mouse | `K`, mouse |
| Signature of the call being typed | automatic after `(` and `,`, `Ctrl+Shift+Space` | automatic, in the echo area | automatic in Insert mode |
| References (References tab) | `Shift+F12` | `M-?` | `gr`, `:References` |
| Implementations (one: jumped to; several: References tab; LSP) | `Ctrl+Shift+F12` | `M-x lsp-find-implementation` | `gi` (in code files; elsewhere Vim's), `:Implementation` |
| Definition of the type of the name (LSP) | command palette | `M-x lsp-find-type-definition` | `gy`, `:TypeDefinition` |
| Symbols of the file (filtered list, `Up` / `Down`, `Page Up` / `Page Down` from the field, a kind with its match count beside it, `Alt+K` / `Alt+Shift+K`; Markdown: headings) | `Ctrl+Shift+O` | `M-g i` | `:Symbols` |
| Symbols of the project (LSP / ctags / index) | `Ctrl+Alt+O` | `M-g s` | `:WSymbols` |
| Problems panel (LSP diagnostics) | `Ctrl+Shift+M` (or click status counts) | `M-x flymake-show-buffer-diagnostics` (or click status) | `:Problems` (or click status) |
| Next / previous diagnostic in the file (`F8`: the Build tab's messages while it is open) | `F8` / `Shift+F8` | `M-g n` / `M-g p` | `]d` / `[d` |
| Autocompletion (LSP or buffer fallback) | `Ctrl+Space` (and automatic on triggers / typing) | `C-M-i`, `M-/` (and automatic) | `Ctrl+Space` in Insert (and automatic) |
| Rename symbol across files (LSP) | `Shift+F2`, `Ctrl+K Ctrl+R` | `M-x lsp-rename` | `:Rename` |
| Format the selection, else the file (LSP; tabs or spaces as the file is indented) | `Shift+Alt+F`, `Ctrl+K Ctrl+F` (the selection) | `M-x lsp-format-buffer`, `M-x lsp-format-region` | `:Format` (the file) |
| Code actions at the cursor or the selection: quick fixes, refactorings (LSP; a list at the cursor, the preferred first; `Enter` or `1`–`9` applies one, `Esc` closes) | `Ctrl+.` | `M-x lsp-execute-code-action` | `:CodeAction` |
| Tagbar: symbols or headings beside the text | `Ctrl+K Ctrl+O` | `M-x imenu-list` | `:TagbarToggle`, `:Tagbar` |
| Fold / unfold the block at the cursor, or toggle it (language server ranges, else braces, indentation, Markdown and LaTeX sections; the arrows of the gutter show the folds, a click toggles one) | `Ctrl+Shift+[` / `Ctrl+Shift+]`, `Ctrl+K Ctrl+L` | `C-c @ C-h` / `C-c @ C-s`, `C-c @ C-c` | `zc` / `zo`, `za` |
| Fold / unfold every level at the cursor | `Ctrl+K Ctrl+[` / `Ctrl+K Ctrl+]` | — | `zC` / `zO`, `zA` |
| Fold / unfold everything | `Ctrl+K Ctrl+0` / `Ctrl+K Ctrl+J` | `C-c @ C-M-h` / `C-c @ C-M-s` | `zM` / `zR` |
| Expand / shrink the selection (the next syntax node: language server, else word, string, brackets, line, whole text) | `Shift+Alt+Right` / `Shift+Alt+Left` | `C-=` / `C--` | `an` / `in` (Visual mode; `van` from Normal) |
| Start of the next fold / end of the previous one | — | — | `zj` / `zk` |

Repeated on a definition, the lookup goes to the next candidate (other
definitions, then the declarations). The message line tells which one is shown
and how many there are.

The references are listed in a **References** tab next to **Git**
(grouped by file, `Enter` or a double click opens one, the cross closes the
tab). Back (`Ctrl+O`, `M-,`, `Ctrl+Alt+-`), in the list or in the reference
opened, returns to where the lookup started. The other occurrences of the identifier under the cursor are
highlighted. `Ctrl+Click` on a name in the preview of a source file opens it
at its definition. With a language server, errors and warnings are underlined
(red, yellow), counted in the bar of the editor tab, and explained when the mouse rests
on them.

The **tagbar** shows the symbols of a code file beside the text, grouped by
kind (Functions, Types...) and nested in their struct or class, or the
headings of a Markdown file. It follows the cursor and is refreshed shortly
after each edit. A click or `Enter` goes to the symbol (back with the usual
key), `s` switches between grouping by kind and file order, `c` (or the arrow
button of its header) collapses every row or expands them all, `Esc` returns to
the text, `q` hides it; `Alt+Right` from the text goes into it, `Alt+Left` comes back (also the panel keys of the tab's mode: `Ctrl+W l` / `Ctrl+W h` in Vim, `C-x o`, `F6` / `Shift+F6`); its header shows an accent line while it has the focus. In it, the keys of the tab's mode move (`j` / `k`, `gg` / `G`, `Ctrl+F` / `Ctrl+B`, `h` / `l` close / open a row in Vim; `C-n` / `C-p`, `M-<` / `M->`, `C-v` / `M-v`, `C-b` / `C-f` in Emacs; the arrows, `Page Up` / `Page Down`, `Ctrl+Home` / `Ctrl+End` in every mode) and search the names, collapsed rows included, in a bar at its bottom (`/` then `n` / `N` in Vim, `C-s` / `C-r` in Emacs, `Ctrl+F` then `F3` / `Shift+F3` in Notepad; `Enter` or `Esc` stays on the match, `C-g` goes back); the preview tagbar takes the keys of the global mode. Each tab shows or hides its own (a new
tab follows the last choice, kept for the next start), and its width is
shared by the tabs.

### LaTeX editing

In `.tex`, `.ltx`, `.sty` and `.cls` files (compiling, SyncTeX and the code
features: see the [user guide](user-guide/editor.md#latex-documents)):

| Action | Notepad | Emacs (AUCTeX keys) | Vim |
|---|---|---|---|
| Close an environment: `Enter` at the end of a line with an open `\begin{name}` (and its arguments) adds the line inside and `\end{name}` | `Enter` | `Enter` | `Enter` (Insert) |
| Rename an environment: typing in the name of a `\begin` or an `\end` renames the other one too (one undo step) | typing | typing | typing, `ciw`... |
| Go to the matching `\begin` / `\end` (Notepad: elsewhere, the `\begin` around the cursor; Emacs: of the environment around the cursor, again: the one around it) | `Ctrl+Shift+\` | `C-M-a` / `C-M-e` | `%` (on a `\begin` / `\end`, also with an operator: `d%`) |
| Environment: around the selected lines (indented), else a new one at the cursor; asks its name (the last one is offered) | `Ctrl+K Ctrl+E` | `C-c C-e` | `:Env {name}` (at the cursor) |
| `\textbf{}` / `\textit{}` around the selection, else with the cursor inside | `Ctrl+B` / `Ctrl+I` | `C-c C-f C-b` / `C-c C-f C-i` | — |
| `\emph{}` / `\texttt{}` | — | `C-c C-f C-e` / `C-c C-f C-t` | — |
| Any command around the selection (asks its name: `underline`, `cite`...) | `Ctrl+K Ctrl+W` | `C-c C-m` | — |
| Close the environment left open around the cursor (`\end{name}`) | — | `C-c ]` | — |

### Org-mode editing

Tabs showing an `.org` file open in the **Org-mode** editor mode (Emacs keys)
and get the Emacs Org-mode commands. The file opens folded to its top-level
headings, unless a `#+STARTUP:` line says `content` (all headings) or
`showall` / `nofold` / `showeverything`. Keys without `C-c` also work in the
Notepad and Vim modes; commands that ask a question (dates, tags, links) use
the Emacs minibuffer (`Tab` completes tags and `*Heading` links). `M-x org-…` runs the commands by their Emacs name
(`org-todo`, `org-schedule`, `org-clock-in`, `org-show-todo-tree`…).
`Alt` is Emacs' Meta (`M-`), `C-c C-t` means `Ctrl+C` then `Ctrl+T`.

| Key | Action |
|---|---|
| `Tab` | On a heading: cycle folded → children → subtree; on a drawer or `#+begin_` block: fold it; in a table: next cell; after `<s`, `<e`, `<q`, `<c`, `<v`, `<x`, `<C`, `<l`, `<h`, `<a`: insert a block; on an empty list item: change its level |
| `Shift+Tab` | Global visibility: overview → contents → show all; in a table: previous cell |
| `Alt+Enter` / `Alt+Shift+Enter` | New heading (TODO heading), or new list item (with a checkbox) in a list |
| `Ctrl+Enter` / `Ctrl+Shift+Enter` | New heading (TODO heading) after the current subtree |
| `Alt+Left` / `Alt+Right` | Promote / demote the heading; outdent / indent the list item; move the table column |
| `Alt+Shift+Left` / `Alt+Shift+Right` | Promote / demote the subtree; delete / insert a table column |
| `Alt+Up` / `Alt+Down` | Move the subtree or list item past its sibling; move the table row |
| `Alt+Shift+Up` / `Alt+Shift+Down` | Delete / insert a table row |
| `Shift+Left` / `Shift+Right` | Cycle the TODO keyword; cycle the list bullet; on a timestamp: previous / next day |
| `Shift+Up` / `Shift+Down` | Raise / lower the priority `[#A]`; on a timestamp: change the year, month, day, hour, minute or repeater under the cursor |
| `Enter` | In a table: next row (added when needed) |
| `Ctrl+Space` | On a checkbox item: toggle it |
| `C-c C-c` | Toggle the checkbox, align the table, update the cookie, or set the heading's tags |
| `C-c C-t` | Cycle the TODO keyword from anywhere in the entry |
| `C-c ,` then `A`–`Z` / `Space` | Set / remove the priority |
| `C-c q` | Set the heading's tags (aligned on column 77) |
| `C-c C-s` / `C-c C-d` | Schedule / set a deadline (`today`, `+3`, `+2w`, `mon`, `2026-11-02 10:00`, `none`) |
| `C-c .` / `C-c !` | Insert (or replace) an active `<…>` / inactive `[…]` timestamp |
| `C-u C-c .` / `C-u C-c !` | Same, with the time of day (the current time unless one is typed) |
| `C-c C-x C-i` / `C-c C-x C-o` | Clock in (into a `:LOGBOOK:` drawer) / clock out |
| `C-c C-l` / `C-c C-o` | Insert a link / open the link under the cursor (URL, `file:`, `*Heading`, `#custom-id`, `<<target>>`) |
| `C-c C-n` / `C-c C-p` | Next / previous visible heading |
| `C-c C-f` / `C-c C-b` / `C-c C-u` | Next / previous heading at the same level / parent heading |
| `C-c -` | Turn the line into a list item, cycle the bullet, or add a table rule |
| `C-c *` | Turn the line into a heading, or a heading into text |
| `C-c #` | Update the `[n/m]` and `[n%]` statistics cookies |
| `C-c / t` / `C-c / /` | Sparse tree: show only open TODO entries / lines matching a regexp |

TODO keywords come from `#+TODO:` lines (`#+TODO: TODO NEXT | DONE CANCELLED`),
`TODO` / `DONE` by default; `#+STARTUP: logdone` adds `CLOSED: [date]` when an
entry is done, and a repeating date (`SCHEDULED: <2026-11-02 Mon +1w>`) moves
on instead. A keyword written `RUNNING(r!)` logs a line such as
`- State "RUNNING"    from "TODO"       [2026-10-29 Thu 19:48]` under the
heading when an entry enters it (`WAIT(w/!)`: when it leaves it);
`#+STARTUP: logdrawer` puts these lines in a `:LOGBOOK:` drawer. `RUNNING`
is shown in yellow. Checking a box updates its parents (`[-]` when partly done) and
the `[n/m]` / `[n%]` cookies, which also count the TODO children of a heading.
Tables realign on `Tab`, `Enter` and `C-c C-c`; a line starting with `|-`
becomes a rule. Folds survive edits, and moving the cursor into folded text
(search, go to line) unfolds it.

<details>
<summary><strong>Notepad mode</strong> (default)</summary>

| Operation | Keys |
|---|---|
| Edit | Typing, `Ctrl+X` / `Ctrl+C` / `Ctrl+V`, `Ctrl+A` |
| Move | Arrows, `Ctrl+Left` / `Ctrl+Right`, `Home` / `End`, `Ctrl+Home` / `Ctrl+End`, `Page Up` / `Page Down`, go to line `Ctrl+G` |
| Find and replace | `Ctrl+F`, `Ctrl+H` (`Enter` / `F3`: next, `Shift+Enter` / `Shift+F3`: previous, `Esc`: close; every match highlighted, case ignored) |
| Format | Align left / center / right / justify `Ctrl+L` / `E` / `R` / `J`, indent `Tab`, unindent `Shift+Tab` |
| Lines | The lines of the selection (not the last when the selection ends at its start), else the cursor's: comment or uncomment `Ctrl+/` (the comment of the file's language), move up / down `Alt+Up` / `Alt+Down`, copy up / down `Shift+Alt+Up` / `Shift+Alt+Down`, delete `Ctrl+Shift+K` |
| Undo and redo | `Ctrl+Z`, `Ctrl+Y` / `Ctrl+Shift+Z` |
| Save | `Ctrl+S`, Save As `Ctrl+Shift+S` (asks before it replaces another file) |
| Code | Definition `F12` / `Ctrl+Click`, declaration `Ctrl+F12`, back / forward `Ctrl+Alt+-` / `Ctrl+Shift+-`, help `Ctrl+K Ctrl+I`, signature `Ctrl+Shift+Space`, references `Shift+F12`, symbols `Ctrl+Shift+O`, format `Shift+Alt+F`, code actions `Ctrl+.` |

</details>

<details>
<summary><strong>Emacs mode</strong></summary>

GNU Emacs mode line and minibuffer (echo area). The keys of the window that
Emacs also uses are the tab's here: `C-t` and `M-t` (`Ctrl+Shift+T` still opens
a terminal).

| Operation | Keys |
|---|---|
| Edit | `C-d` delete char, `M-d` / `M-DEL` kill word, `C-k` kill line (kills in a row make one text), `C-SPC` / `C-@` set mark (twice: deactivate it), `C-x C-x` exchange point and mark, `C-u C-SPC` back to the mark, then to the older ones, `C-g` cancel, `C-w` kill region, `M-w` copy, `C-y` yank, `M-y` right after it: the kill before instead (one kill ring for all the tabs); typing goes to point and leaves the region as it is, `DEL` deletes it; `M-z x` kill up to `x`, `M-k` kill sentence, `C-S-DEL` kill the whole line, `C-t` / `M-t` / `C-x C-t` exchange two characters / words / lines, `M-^` join the line to the one above, `M-\` / `M-SPC` delete the blanks / leave one, `C-x C-o` delete empty lines, `C-o` open a line, `C-j` new line indented, `M-;` comment lines, `C-x TAB` shift the region |
| Argument | `C-u 5` before a command: 5 times (`C-u` alone 4, `C-u C-u` 16, `C-u - 5` backward); `C-u 5 C-k` 5 lines, `C-u 0 C-k` back to the line start, `C-u 40 -` types 40 dashes, `C-u 3 C-d` kills 3 characters. `M-1`...`M-8` and `M--` stay the keys of the workspaces |
| Keyboard macros | `C-x (` / `F3` record, `C-x )` / `F4` end, `C-x e` / `F4` play (then `e` again), `C-u 5` five times, `C-u 0` until the text ends or a search fails; what was played is one undo step |
| Rectangle selection | `C-x SPC` shows the region as columns, from point or the region there is (again: back to the plain region); `C-f` / `C-b` / `C-n` / `C-p` and the arrows follow the columns, past the end of the lines too; `C-w` kill, `M-w` copy (`C-y` puts it back as a rectangle), `DEL` delete, `C-o` open, `C-t` replace by a text on each line, `C-x C-x` the four corners in turn; `C-g`, typing or a click ends it |
| Rectangles | The columns between the mark and point: `C-x r k` kill, `C-x r M-w` copy, `C-x r y` yank, `C-x r d` delete, `C-x r c` clear, `C-x r o` open, `C-x r t` replace by a text on each line, `C-x r N` number the lines |
| Registers | `C-x r s x` copy the region to register `x`, `C-x r r x` the rectangle, `C-x r i x` insert it; `C-x r SPC x` keep point, `C-x r j x` go back there (another file too) |
| Shell | `M-!` runs a command and shows its output (`C-u M-!` inserts it), `M-\|` gives it the region (`C-u M-\|` replaces it; a command that fails leaves it); a command stops after 10 seconds |
| Move | `C-f` / `C-b`, `C-n` / `C-p`, `M-f` / `M-b`, `C-a` / `C-e`, `M-<` / `M->`, `C-v` / `M-v`, `C-l` recenter (middle, top, bottom), `M-g g` go to line (`C-u 12 M-g g`), `M-a` / `M-e` sentence, `M-{` / `M-}` paragraph, `M-m` first character of the line, `C-M-f` / `C-M-b` over an expression (word, string, brackets), `C-M-u` / `C-M-d` out of / into brackets; `M-h`, `C-M-SPC`, `C-x h` mark the paragraph, the expression (again: one more), everything. One blank ends a sentence (Emacs wants two). In a text (`.txt`, `.md`, `.org`, `.tex`...) an apostrophe is part of a word |
| Find and replace | `C-s` / `C-r` incremental search: the match grows as you type (case-insensitive unless the query has a capital), other matches highlighted with a `[n/total]` count; `C-s` / `C-r` again for the next / previous match (on an empty query: the last search), wraps after a failing search; `DEL` undoes a step, `C-w` adds the next word, `RET` stops at the match (the mark stays where the search started), `C-g` drops the failing part then goes back, other command keys stop and run; an active region goes on to the match. `M-%` query replace, from point or in the region (a rectangle too): `y` / `SPC` replace, `n` / `DEL` skip, `!` all the rest, `.` this one then stop, `^` back to the previous one, `u` undo it, `q` / `RET` stop; an empty answer takes the last pair; typed in lower case, the case of each match is kept |
| Regular expressions | `C-M-s` / `C-M-r` (or `C-u C-s`) incremental search, `C-M-%` query replace, with the keys of the plain ones and their own last search. The syntax is that of Emacs: `.` `*` `+` `?` `[...]` `^` `$`, `\(...\)` a group, `\\|` or, `\{2,3\}` how many, `\w` `\W` `\<` `\>` `\b` words, `\s-` a blank, `\1` the group again (a bare `(` or `{` is a character); also `\n` a line break and `\t` a tab. In the replacement `\&` is the match, `\1`...`\9` its groups, `\#` how many were replaced before, `\n` and `\t` |
| Format | `M-q` fill the paragraph or each one of the region (72 columns, `C-u 80 C-x f` another width; comment marks, list bullets and two blanks after a sentence kept), `M-u` / `M-l` / `M-c` case, `C-x C-u` / `C-x C-l` case of the region, `M-x set-justification-left` / `center` / `right` / `full` |
| Undo and redo | `C-/`, `C-_`, `C-x u` / `M-_`, `C-?` |
| Files | `C-x C-s` save, `C-x C-w` write file (Save As; asks before it overwrites another file), `C-x i` insert a file, `C-x k` close the tab |
| Windows (split view) | `C-x 2` / `C-x 3` the file in a second window below / to the right (its own point; text and undo shared), `C-x 0` delete this window, `C-x 1` delete the other windows of the file (the changes stay in the window kept) |
| Code | `M-.` definition (`C-u M-.` declaration), `M-,` back, `C-M-,` forward, `M-?` references, `M-g i` symbols, `M-x imenu-list` tagbar, `C-c @ C-h` / `C-c @ C-s` / `C-c @ C-c` / `C-c @ C-M-h` / `C-c @ C-M-s` fold, unfold, toggle, fold all, unfold all, `C-h .` help, `M-x lsp-format-buffer` / `lsp-format-region` format, `M-x lsp-execute-code-action` code actions, `M-x lsp-find-implementation` / `lsp-find-type-definition`, `C-=` / `C--` expand / shrink the selection; signatures in the echo area |
| Commands | `M-x` (`goto-line`, `query-replace`, `fill-paragraph`, `save-buffer`, `write-file`, `revert-buffer`, `auto-revert-mode`, `undo`, `redo`, `display-line-numbers-mode`, `sort-lines`, `reverse-region`, `delete-duplicate-lines`, `delete-trailing-whitespace`, `count-words`, `quoted-insert`, every command above by its Emacs name, `visual-line-mode` / `toggle-truncate-lines` (wrap long lines), `org-mode`, `text-mode`, `dunnet`, mode switches) |
| Minibuffer | `Tab` completes (`M-x` command names, Org tags, `*Heading` links) and lists the candidates; `M-p` / `M-n` or `Up` / `Down` the answers given before (`M-p` / `M-n` in `C-s`: the searches); `C-g` / `Esc` quits |

</details>

<details>
<summary><strong>Vim mode</strong></summary>

A Vim engine with the real grammar: `["x][count]operator[count]motion`,
text objects, registers, marks, dot repeat, macros, Visual block and Ex
commands on ranges. Status line with mode badge, pending keys, `recording
@x` and ruler; command line (`:`, `/`, `?`) with history (`Up` / `Down`),
`Tab` / `Shift+Tab` completion of commands and `:set` options (all matches
listed over the statusline, Vim's wildmenu) and `Ctrl+R` register insert.

| Operation | Keys |
|---|---|
| Operators | `d` `c` `y` `>` `<` `=` `g~` `gu` `gU` `g?` `gq` `gw` `gc` (comment) + any motion or text object; doubled for lines (`dd`, `cc`, `>>`, `gUU`); `v` / `V` / `Ctrl+V` after the operator force the kind |
| Move | `h` `j` `k` `l`, `w` `b` `e` `ge` (and `W` `B` `E` `gE`), `0` `^` `$` `g_` `\|`, `f` `t` `F` `T` `;` `,`, `gg` `G` `[count]%`, `%`, `{` `}`, `(` `)`, `H` `M` `L`, `+` `-` `_`, `[(` `[{` `])` `]}`, `[[` `]]` |
| Text objects | `iw` `aw` `iW` `aW`, `is` `as`, `ip` `ap`, `i(` `a(` (`b`), `i[` `i{` (`B`) `i<`, `i"` `i'` `` i` ``, `it` `at` (tags), with counts |
| Insert | `i` `a` `I` `A` `o` `O` `gi` `gI`, `s` `S` `C`, `R` Replace; `[count]` repeats the text; in Insert `Ctrl+W` `Ctrl+U` word / line, `Ctrl+T` `Ctrl+D` indent, `Ctrl+R x` register, `Ctrl+R =` value of an expression (`+ - * / %`, `.` joins texts, `sqrt` `pow` `round` `repeat` `strftime('%F')` `line('.')`, `@a`...), `Ctrl+A` last insert, `Ctrl+N` / `Ctrl+P` complete, `Ctrl+X Ctrl+O` completion list (language server), `Ctrl+E` / `Ctrl+Y` copy from below / above, `Ctrl+V` literal, `Ctrl+O` one command |
| Edit | `x` `X` `D` `J` `gJ`, `r<char>` (`r<CR>` splits), `~`, `Ctrl+A` / `Ctrl+X` (decimal, hex, negative), `.` repeat the last change (with a new count) |
| Comment and surround | `gcc` / `gc{motion}` / Visual `gc` comment or uncomment lines; `ys{motion}{pair}` puts a pair around a text (`ysiw)`, `yss"` the line, Visual `gS{pair}`), `cs{old}{new}` changes it, `ds{old}` removes it; pairs: quotes, any punctuation, `(` `[` `{` with inner spaces, `)` `]` `}` without, `t` or `<` a tag ended by `>` or `Enter` |
| Yank and put | `y` `Y`, `p` `P` `gp` `gP`; registers `"a`–`"z` (`"A` appends), `"0` yank, `"1`–`"9` deletes, `"-` small delete, `"_` black hole, `"+` / `"*` system clipboard (also the default), `".` `":` `"/` `"%` |
| Visual | `v` `V` `Ctrl+V`, `o` / `O` other end / corner, `gv` reselect, text objects extend; then any operator, `r`, `J`, `p` (replace), `I` / `A` / `c` / `$A` on every line of a block, `:` for `'<,'>`, `Ctrl+A` / `g Ctrl+A` |
| Undo and redo | `u` / `Ctrl+R`: one whole command per step (an Insert session is one), `:undo`, `:redo` |
| Marks and jumps | `m{a-z}`, `` `a `` / `'a`, ``` `` ``` / `''`, `` `[ `` `` `] `` `` `< `` `` `. ``, `Ctrl+O` / `Tab` jump list, `:marks`, `:jumps`; `g;` / `g,` older / newer place changed |
| Macros | `qa` … `q` record, `@a` run (with a count; stops at the first failure), `@@` again, `@:` repeat the last Ex command |
| Search | `/` `?` (Vim regex: `\<` `\>` `\(` `\)` `\\|` `\{n,m}` `\zs` `\ze` `\v` `\c`), incremental with all matches highlighted and a `[n/total]` count, `n` `N`, `*` `#` `g*` `g#`, `gd` (first occurrence, when the file is not code); `/pat/e` goes to the end of the match, `/pat/s+1` `/pat/b-1` characters from its start, `/pat/+1` lines below (`n` keeps the offset); `gn` / `gN` select the next / previous match, also after an operator (`cgn`, then `.` for each next one); `:noh` |
| Code | `gd` / `Ctrl+]` definition, `gD` declaration, `:tag[!] name`, `K` help, `gr` / `:References`, `gi` / `:Implementation` implementations (code files), `gy` / `:TypeDefinition` type, Visual `an` / `in` expand / shrink the selection, `:Symbols`, `:TagbarToggle`, `:Format`, `:CodeAction`; `Ctrl+O` / `Tab` continue across files; folds `zc` `zo` `za`, `zC` `zO` `zA` (every level), `zM` `zR` (everything), `zj` `zk` |
| Ex commands | Several on a line with `\|` (up to the first that fails); ranges `%` `.` `$` `N` `'a` `'<,'>` `/pat/` `?pat?` `+N` `-N` `;`; `:s/pat/rep/[cgine]` (`c` asks about each match: `y` yes, `n` no, `a` all, `l` this one then stop, `q` / `Esc` stop; `&` `\1` `\u` `\U` `\r` `~`), `:&` `:&&` `&` `g&`, `:g/pat/cmd` `:v`, `:d [x] [N]`, `:y`, `:pu`, `:r[!]`, `:m`, `:t` / `:co`, `:j[!]`, `:>` `:<`, `:normal`, `:sort [n i u] [!]`, `:retab`, `:center` / `:right` / `:left [width]`, `:k`, `:reg`, `:[N]`; shell: `:[range]!cmd`, `!{motion}` or `!!` replace the lines with what the command makes of them (it fails: they stay), `:!cmd` shows its output, `:[range]w !cmd` sends it the lines, `:!!` the last one again; a command stops after 10 seconds |
| Options | `:set` `ignorecase` `smartcase` `hlsearch` `incsearch` `wrapscan` `expandtab` `autoindent` `autoread` `fixendofline` / `fixeol` `shiftwidth` `tabstop` `softtabstop` (default `-1`: same as `shiftwidth`) `textwidth` `clipboard`, `scrolloff` / `so` (lines kept above and below the cursor), `number`, `relativenumber` / `rnu` (with `number`: the cursor's line keeps its own), `wrap` (`no` / `inv` / `!` / `?` / `+=`), `colorcolumn` / `cc` (one column: `:set cc=81`, `:set cc=` hides the line; this tab only, the Preferences set every tab) |
| Scroll | `zz` `zt` `zb` (`z.` `z<CR>` `z-`), `Ctrl+E` / `Ctrl+Y` lines, `Ctrl+D` / `Ctrl+U` half pages, `Ctrl+F` / `Ctrl+B` pages |
| Files and tabs | `:[range]w[!] [file]` (another file: a copy, the tab keeps its own; `!` overwrites it), `:saveas[!]`, `:up`, `:wq` / `:x` / `ZZ`, `:q` / `:q!` / `ZQ`, `:wa` / `:qa[!]` / `:wqa` / `:xa` (every editor tab of the workspace), `:e[!] [file]`, `gf` / `gF` the file named under the cursor (from the folder of the file, the folders above it in the project, then `/usr/include`; `gF`: at the line of `name:12`), `Ctrl+^` / `Ctrl+6` / `:e #` the file edited before, `:checktime`, `gt` / `gT` / `:tabn` / `:tabp`, `Ctrl+G` / `g Ctrl+G` file and word count, `ga` / `g8` character code |
| Windows (split view) | `Ctrl+W s` / `:sp` and `Ctrl+W v` / `:vs` the file in a second window below / to the right (its own cursor; text, undo, registers and mode shared), `Ctrl+W o` / `:only` close the other windows of the file, `Ctrl+W q` / `:clo` close this one (no question while another window shows the file) |

</details>
