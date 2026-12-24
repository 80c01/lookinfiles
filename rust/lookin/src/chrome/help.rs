//! Floating key-binding cheat sheet ('?' / top bar Help button)
//! (chrome/help.rs). Keep KEY_HELP in sync with README.md.

use crate::chrome::user_guide_search::user_guide_matches_all;
use crate::core::app_events::{app_emit, app_layout_hold, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_CHANGED,
                              APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::App;
use crate::explorer::nav_keys::{nav_keys_lookup, nav_style_name, SEARCH, SEARCH_BACKWARD};
use crate::games::games::games_check_help_key;
use crate::gettext::{ctr, nc, tr, tr_found, N_};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::icons::{icon_button, icon_label};
use crate::widgets::panels::{nav_style, workspace_width};
use gtk4 as gtk;
use gtk4::ffi::GtkWidget;
use gtk4::gdk;
use gtk4::glib::{self, translate::from_glib_borrow, translate::IntoGlib, SignalHandlerId};
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint, CStr};
use std::rc::Rc;

use crate::explorer::nav_keys::NAV_PREFIX_NONE;

/// _() of a string marked with N_()
fn gettext_of(s: &CStr) -> String {
    tr_found(s.to_bytes()).as_deref().unwrap_or(s).to_string_lossy().into_owned()
}

// Modes in which an entry is shown (global mode, nav_keys.rs); 0 = every mode
const NP: c_uint = 1 << 0; // NAV_STYLE_NOTEPAD
const VI: c_uint = 1 << 1; // NAV_STYLE_VIM
const EM: c_uint = 1 << 2; // NAV_STYLE_EMACS

/// Cheat sheet entry: section header, key column, description, modes.
/// Sections and descriptions are translated; keys only when they hold words
/// (mouse actions: nc("key", ...)), key names stay as written.
struct KeyHelpEntry {
    section: &'static CStr,
    key: &'static CStr,
    description: &'static CStr,
    modes: c_uint,
}

const fn e(section: &'static CStr, key: &'static CStr, description: &'static CStr, modes: c_uint) -> KeyHelpEntry {
    KeyHelpEntry { section, key, description, modes }
}

#[rustfmt::skip]
static KEY_HELP: &[KeyHelpEntry] = &[
    // Explorer panel
    e(N_(c"Explorer panel"), c"Down / Up", N_(c"Move down / up"), 0),
    e(N_(c"Explorer panel"), c"j / k", N_(c"Move down / up"), VI),
    e(N_(c"Explorer panel"), c"C-n / C-p", N_(c"Move down / up"), EM),
    e(N_(c"Explorer panel"), c"Home / End", N_(c"First / last entry"), 0),
    e(N_(c"Explorer panel"), c"gg / G", N_(c"First / last entry"), VI),
    e(N_(c"Explorer panel"), c"Ctrl+Home / Ctrl+End", N_(c"First / last entry"), NP),
    e(N_(c"Explorer panel"), c"M-< / M->", N_(c"First / last entry"), EM),
    e(N_(c"Explorer panel"), c"Page Down / Page Up", N_(c"Page down / up"), 0),
    e(N_(c"Explorer panel"), c"Ctrl+F / Ctrl+B", N_(c"Page down / up"), VI),
    e(N_(c"Explorer panel"), c"C-v / M-v", N_(c"Page down / up"), EM),
    e(N_(c"Explorer panel"), c"zz", N_(c"Center selected entry in the panel"), VI),
    e(N_(c"Explorer panel"), c"zt / zb", N_(c"Scroll selected entry to top / bottom of the panel"), VI),
    e(N_(c"Explorer panel"), c"C-l", N_(c"Scroll selected entry to the center, top, bottom in turn"), EM),
    e(N_(c"Explorer panel"), c"Space", N_(c"Expand / collapse directory"), 0),
    e(N_(c"Explorer panel"), c"Right", N_(c"Expand directory or archive (or step into first child)"), 0),
    e(N_(c"Explorer panel"), c"l", N_(c"Expand directory (or step into first child)"), VI),
    e(N_(c"Explorer panel"), c"Left", N_(c"Collapse directory or jump to parent"), 0),
    e(N_(c"Explorer panel"), c"h", N_(c"Collapse directory or jump to parent"), VI),
    e(N_(c"Explorer panel"), c"C-f / C-b", N_(c"Expand directory (or step into first child) / collapse it or jump to parent"), EM),
    e(N_(c"Explorer panel"), c"/", N_(c"Search by substring (n / N: next / previous match)"), VI),
    e(N_(c"Explorer panel"), c"Ctrl+F", N_(c"Search by substring (Enter / F3: next match, Shift+Enter / Shift+F3: previous, Esc: close)"), NP),
    e(N_(c"Explorer panel"), c"F3 / Shift+F3", N_(c"Next / previous match of the last search"), NP),
    e(N_(c"Explorer panel"), c"C-s / C-r", N_(c"Search forward / backward as you type (again: next / previous match, RET: stop, C-g: back to the start)"), EM),
    e(N_(c"Explorer panel"), c"t", N_(c"Open the selected file in the dedicated editor panel (focus in the editor)"), VI),
    e(N_(c"Explorer panel"), c"C-o", N_(c"Show the selected file in the dedicated editor panel (focus stays in the explorer)"), EM),
    e(N_(c"Explorer panel"), nc("key", c"Enter / Double-click"), N_(c"Expand/collapse directory, open file in editor (a video in a Video tab, a Jupyter notebook in a notebook tab), or open bookmark (Ctrl+Enter to enter directory)"), 0),
    e(N_(c"Explorer panel"), c"Backspace / Alt+Up", N_(c"Go to the parent directory (or return to files view from bookmarks)"), 0),
    e(N_(c"Explorer panel"), c"Ctrl+D", N_(c"Bookmark selected entry or current directory (edit / remove if already bookmarked)"), 0),
    e(N_(c"Explorer panel"), c"Ctrl+A", N_(c"Switch between files and bookmarks views in Explorer"), 0),
    e(N_(c"Bookmarks view"), c"Enter / Right", N_(c"Open bookmark (directory, file or URL) / expand folder"), 0),
    e(N_(c"Bookmarks view"), c"l", N_(c"Open bookmark / expand folder"), VI),
    e(N_(c"Bookmarks view"), c"C-f", N_(c"Open bookmark / expand folder"), EM),
    e(N_(c"Bookmarks view"), c"a / Shift+A", N_(c"Add bookmark / new folder (in selected folder)"), 0),
    e(N_(c"Bookmarks view"), c"F2 / r", N_(c"Edit selected: name, location and folder (folder: name, icon and parent)"), 0),
    e(N_(c"Bookmarks view"), c"d / Delete", N_(c"Delete selected bookmark or folder"), 0),
    e(N_(c"Bookmarks view"), c"Shift+K / Shift+J", N_(c"Move selected item up / down"), 0),
    e(N_(c"Bookmarks view"), c"o", N_(c"Cycle sort: A-Z / Z-A"), 0),
    e(N_(c"Bookmarks view"), nc("key", c"Right-click"), N_(c"Bookmark context menu"), 0),
    e(N_(c"Notes view"), c"a / Shift+A", N_(c"Create new note (Markdown, Org-mode, Plain Text, Canvas) / new notebook"), 0),
    e(N_(c"Notes view"), c"Enter", N_(c"Edit the note (editor tab, or the Canvas tab for a Canvas note)"), 0),
    e(N_(c"Notes view"), c"F2 / r", N_(c"Edit note (title, format and notebook) or notebook (name and icon)"), 0),
    e(N_(c"Notes view"), c"m", N_(c"Move note to another notebook (edit dialog, on its notebook)"), 0),
    e(N_(c"Notes view"), c"d / Delete", N_(c"Delete note (to Trash) or notebook"), 0),
    e(N_(c"Notes view"), c"Shift+R", N_(c"Restore note from Trash to original notebook"), 0),
    e(N_(c"Notes view"), c"Shift+K / Shift+J", N_(c"Move selected note or notebook up / down"), 0),
    e(N_(c"Notes view"), c"o", N_(c"Cycle sort: manual / A-Z / Z-A"), 0),
    e(N_(c"Notes view"), nc("key", c"Right-click"), N_(c"Context menu: 1-click format conversion (Text, Markdown, Org), Canvas export to Markdown, rename, move"), 0),
    e(N_(c"Canvas tab"), c"V / R / D / O / A / L", N_(c"Tool: select, rectangle, diamond, ellipse, arrow, line (not while typing)"), 0),
    e(N_(c"Canvas tab"), c"P / T / B / E", N_(c"Tool: pencil, text box, table, eraser; Esc: back to select"), 0),
    e(N_(c"Canvas tab"), nc("key", c"Drag with a shape tool"), N_(c"Draw the shape (Shift: square, circle, 45-degree line); arrow ends on a block follow it"), 0),
    e(N_(c"Canvas tab"), nc("key", c"Double-click / Ctrl+Enter"), N_(c"New text box (at the click, or below the selected block)"), 0),
    e(N_(c"Canvas tab"), nc("key", c"Double-click a shape"), N_(c"Type text inside it (also Enter on a selected shape; Esc when done)"), 0),
    e(N_(c"Canvas tab"), c"Ctrl+V", N_(c"Paste copied blocks, or a picture as a new block (text outside a text box: new text box)"), 0),
    e(N_(c"Canvas tab"), nc("key", c"Right-click"), N_(c"Context menu: Paste blocks, a picture or text at the click"), 0),
    e(N_(c"Canvas tab"), c"Ctrl+A", N_(c"Select every block (not the locked ones; while typing: the text)"), 0),
    e(N_(c"Canvas tab"), c"Ctrl+C / Ctrl+X / Ctrl+D", N_(c"Copy / cut / duplicate the selected blocks"), 0),
    e(N_(c"Canvas tab"), c"Ctrl+] / Ctrl+[", N_(c"Bring forward / send backward (Shift: to the front / back)"), 0),
    e(N_(c"Canvas tab"), c"Ctrl+G / Ctrl+Shift+G", N_(c"Group the selected blocks (selected and moved together) / ungroup them"), 0),
    e(N_(c"Canvas tab"), c"Ctrl+Shift+K", N_(c"Lock / unlock the selected blocks (kept in place)"), 0),
    e(N_(c"Canvas tab"), nc("key", c"Drag bar / corner"), N_(c"Move / resize a block (a picture or shape moves from anywhere on it; a shape resizes by any corner or side; Shift: shape keeps its proportions)"), 0),
    e(N_(c"Canvas tab"), nc("key", c"Drag round handle"), N_(c"Rotate the selected shape around its centre (Shift: 15-degree steps)"), 0),
    e(N_(c"Canvas tab"), nc("key", c"Drag line point / middle"), N_(c"Move a point of the selected arrow or line / add one there (a curve)"), 0),
    e(N_(c"Canvas tab"), nc("key", c"Double-click point / Delete"), N_(c"Remove the point of the selected line (clicked last; not an end)"), 0),
    e(N_(c"Canvas tab"), nc("key", c"Drag on the page / Shift+click"), N_(c"Select the blocks in the box / add or remove a block (Shift+drag: add)"), 0),
    e(N_(c"Canvas tab"), c"Ctrl+B / Ctrl+I / Ctrl+U", N_(c"Bold / italic / underline (selection, or the text typed next)"), 0),
    e(N_(c"Canvas tab"), c"Ctrl+Shift+S / Ctrl+E / Ctrl+Alt+1", N_(c"Strikethrough / code / heading"), 0),
    e(N_(c"Canvas tab"), c"Ctrl+Space / Ctrl+Shift+C", N_(c"Toggle checkbox under cursor (- [ ] / - [X])"), 0),
    e(N_(c"Canvas tab"), c"Esc", N_(c"In a text box: select the block; on a block: deselect"), 0),
    e(N_(c"Canvas tab"), c"Tab / Shift+Tab", N_(c"Next / previous block"), 0),
    e(N_(c"Canvas tab"), nc("key", c"Arrows / Shift+Arrows"), N_(c"Move the selected blocks"), 0),
    e(N_(c"Canvas tab"), c"Enter / Delete", N_(c"Edit the selected block / delete the selected blocks"), 0),
    e(N_(c"Canvas tab"), nc("key", c"Ctrl+Wheel / Ctrl+= / Ctrl+-"), N_(c"Zoom the page in / out (10% to 400%)"), 0),
    e(N_(c"Canvas tab"), c"Ctrl+0", N_(c"Zoom back to 100% (instead of the font sizes)"), 0),
    e(N_(c"Canvas tab"), nc("key", c"Middle drag / Space+drag"), N_(c"Move the view (Space when not typing)"), 0),
    e(N_(c"Canvas tab"), c"Ctrl+Z / Ctrl+Shift+Z", N_(c"Undo / redo on the page (also Ctrl+Y); while typing: the text"), 0),
    e(N_(c"Canvas tab"), c"Ctrl+W", N_(c"Close the Canvas tab (saved automatically)"), 0),
    e(N_(c"Canvas tab"), nc("key", c"Ctrl+Alt+Arrow / right-click tab"), N_(c"Move the Canvas tab to another pane, as an editor tab"), 0),
    e(N_(c"Video tab"), c"Space / k", N_(c"Play / pause"), 0),
    e(N_(c"Video tab"), c"Left / Right", N_(c"Seek 5 seconds back / forward"), 0),
    e(N_(c"Video tab"), c"Home", N_(c"Back to the start"), 0),
    e(N_(c"Video tab"), c"a", N_(c"Next audio track (language)"), 0),
    e(N_(c"Video tab"), c"s", N_(c"Next subtitles (then off)"), 0),
    e(N_(c"Video tab"), c"Ctrl+W", N_(c"Close the Video tab"), 0),
    e(N_(c"Video tab"), nc("key", c"Ctrl+Alt+Arrow / right-click tab"), N_(c"Move the Video tab to another pane, as an editor tab"), 0),
    e(N_(c"Jupyter notebook tab"), c"Shift+Enter", N_(c"Run the cell and go to the next one"), 0),
    e(N_(c"Jupyter notebook tab"), c"Ctrl+Enter", N_(c"Run the cell (in the notebook's Jupyter kernel; a Markdown cell is rendered)"), 0),
    e(N_(c"Jupyter notebook tab"), nc("key", c"Enter / Double-click"), N_(c"Edit a rendered Markdown cell"), 0),
    e(N_(c"Jupyter notebook tab"), c"Ctrl+Up / Ctrl+Down", N_(c"Previous / next cell"), 0),
    e(N_(c"Jupyter notebook tab"), c"Ctrl+Shift+Up / Ctrl+Shift+Down", N_(c"Select the cells up / down (also Shift+click on a cell's head; moving, deleting, running and the type take them all; Esc drops the selection)"), 0),
    e(N_(c"Jupyter notebook tab"), c"Tab / Shift+Tab", N_(c"On a rendered Markdown cell with headings: fold or unfold its section / fold every section, or unfold them all"), 0),
    e(N_(c"Jupyter notebook tab"), c"Tab / Ctrl+Space", N_(c"In a code cell, after a word: complete it by the running kernel (a list filtered as you type: Up / Down, Enter or Tab puts it in, Esc hides it)"), 0),
    e(N_(c"Jupyter notebook tab"), c"Ctrl+K Ctrl+O", N_(c"Show / hide the tagbar: headings of the Markdown cells beside the cells (Enter goes, c collapses / expands all, Esc back, q hides)"), 0),
    e(N_(c"Jupyter notebook tab"), c"Alt+Up / Alt+Down", N_(c"Move the cell up / down"), 0),
    e(N_(c"Jupyter notebook tab"), c"Alt+Enter / Alt+Shift+Enter", N_(c"Insert a code cell below / above"), 0),
    e(N_(c"Jupyter notebook tab"), c"Alt+Delete", N_(c"Delete the cell or the selected cells (Undo in the bar puts them back)"), 0),
    e(N_(c"Jupyter notebook tab"), c"Ctrl+Shift+C / Ctrl+Shift+X / Ctrl+Shift+V", N_(c"Copy / cut the cell or the selected cells / paste the cells copied below"), 0),
    e(N_(c"Jupyter notebook tab"), c"Ctrl+Shift+M", N_(c"Merge the selected cells, or the cell with the next one (Undo in the bar splits them again)"), 0),
    e(N_(c"Jupyter notebook tab"), c"Ctrl+S", N_(c"Save now (also saved by itself after each change)"), 0),
    e(N_(c"Jupyter notebook tab"), c"Ctrl+W", N_(c"Close the notebook tab (saved first)"), 0),
    e(N_(c"Jupyter notebook tab"), nc("key", c"Ctrl+Alt+Arrow / right-click tab"), N_(c"Move the notebook tab to another pane, as an editor tab"), 0),
    e(N_(c"Help tab"), c"F1", N_(c"Open the user guide (also a click on the top bar's Help button)"), 0),
    e(N_(c"Help tab"), c"Tab / Shift+Tab", N_(c"Select the next / previous link"), 0),
    e(N_(c"Help tab"), nc("key", c"Enter / Click"), N_(c"Follow the selected / clicked link"), 0),
    e(N_(c"Help tab"), c"Shift+H / Shift+L", N_(c"Back / forward in the pages visited (also the mouse's back / forward buttons)"), 0),
    e(N_(c"Help tab"), c"Ctrl+W", N_(c"Close the Help tab"), NP),
    e(N_(c"Help tab"), c"Ctrl+W c", N_(c"Close the Help tab"), VI),
    e(N_(c"System Monitor tab"), nc("key", c"Click the top bar's CPU chart"), N_(c"Open the System Monitor (click again: close it)"), 0),
    e(N_(c"System Monitor tab"), nc("key", c"Click a column header"), N_(c"Sort the processes by that column (again: reverse)"), 0),
    e(N_(c"System Monitor tab"), c"Ctrl+F", N_(c"Filter the processes: only those whose name, user or PID hold every word and that meet every condition such as cpu>10 or mem>100M (Enter / Down: back to the list, Esc: empty the field, again: back to the list)"), NP),
    e(N_(c"System Monitor tab"), c"/", N_(c"Filter the processes: only those whose name, user or PID hold every word and that meet every condition such as cpu>10 or mem>100M (Enter / Down: back to the list, Esc: empty the field, again: back to the list)"), VI),
    e(N_(c"System Monitor tab"), c"C-s", N_(c"Filter the processes: only those whose name, user or PID hold every word and that meet every condition such as cpu>10 or mem>100M (RET / Down: back to the list, Esc or C-g: empty the field, again: back to the list)"), EM),
    e(N_(c"System Monitor tab"), c"Ctrl+W", N_(c"Close the System Monitor tab"), NP),
    e(N_(c"System Monitor tab"), c"Ctrl+W c", N_(c"Close the System Monitor tab"), VI),
    e(N_(c"Diagnostics tab"), nc("key", c"+ menu of the tab bars"), N_(c"Open the Diagnostics tab: what this computer is missing and how to install it"), 0),
    e(N_(c"Diagnostics tab"), c"Ctrl+W", N_(c"Close the Diagnostics tab"), NP),
    e(N_(c"Diagnostics tab"), c"Ctrl+W c", N_(c"Close the Diagnostics tab"), VI),
    e(N_(c"Git tab"), c"v", N_(c"Next view: Changes (uncommitted files and their patch), History (the commits), Statistics, Repository (identity, remotes, branches, configuration), Stashes & Tags"), 0),
    e(N_(c"Git tab"), c"Enter", N_(c"Changes: preview the selected file, fold or unfold the selected group (also a click)"), 0),
    e(N_(c"Git tab"), c"Left / Right", N_(c"Changes, Stashes & Tags: fold / unfold the group (Left on an entry: its group)"), NP),
    e(N_(c"Git tab"), c"h / l", N_(c"Changes, Stashes & Tags: fold / unfold the group (h on an entry: its group)"), VI),
    e(N_(c"Git tab"), c"C-b / C-f", N_(c"Changes, Stashes & Tags: fold / unfold the group (C-b on an entry: its group)"), EM),
    e(N_(c"Git tab"), c"s", N_(c"Changes: stage the selected file or group"), 0),
    e(N_(c"Git tab"), c"u", N_(c"Changes: unstage the selected file or group"), 0),
    e(N_(c"Git tab"), c"d / Delete", N_(c"Changes: discard the changes that are not staged (after a confirmation)"), 0),
    e(N_(c"Git tab"), c"c", N_(c"Changes: go to the commit message (right click: stage, unstage, discard)"), 0),
    e(N_(c"Git tab"), c"Ctrl+Enter", N_(c"Commit message: commit what is staged (Amend: replace the last commit; Esc: back to the list)"), 0),
    e(N_(c"Git tab"), c"Ctrl+F", N_(c"Filter the commits: only those whose message, author or hash hold every word, in the whole history (Enter / Down: back to the list, Esc: empty the field, again: back to the list)"), NP),
    e(N_(c"Git tab"), c"/", N_(c"Filter the commits: only those whose message, author or hash hold every word, in the whole history (Enter / Down: back to the list, Esc: empty the field, again: back to the list)"), VI),
    e(N_(c"Git tab"), c"C-s", N_(c"Filter the commits: only those whose message, author or hash hold every word, in the whole history (RET / Down: back to the list, Esc or C-g: empty the field, again: back to the list)"), EM),
    e(N_(c"Git tab"), c"a", N_(c"History: the commits of every branch and tag, or of the current branch only (the All Branches button)"), 0),
    e(N_(c"Git tab"), c"Ctrl+C", N_(c"Copy the hash of the selected commit (right click: hash, short hash or message)"), NP),
    e(N_(c"Git tab"), c"y", N_(c"Copy the hash of the selected commit (right click: hash, short hash or message)"), VI),
    e(N_(c"Git tab"), c"M-w", N_(c"Copy the hash of the selected commit (right click: hash, short hash or message)"), EM),
    e(N_(c"Git tab"), c"Ctrl+C", N_(c"Stashes & Tags: copy the name of the selected stash or tag (right click: name, hash or message)"), NP),
    e(N_(c"Git tab"), c"y", N_(c"Stashes & Tags: copy the name of the selected stash or tag (right click: name, hash or message)"), VI),
    e(N_(c"Git tab"), c"M-w", N_(c"Stashes & Tags: copy the name of the selected stash or tag (right click: name, hash or message)"), EM),
    e(N_(c"Debugger"), c"F5 / Shift+F5 / Ctrl+Shift+F5", N_(c"Start debugging the program of the tab's file (compiled: built first), or continue / stop / restart"), 0),
    e(N_(c"Debugger"), c"Ctrl+F5", N_(c"Choose the program to debug again, then start"), 0),
    e(N_(c"Debugger"), c"F9", N_(c"Set or remove a breakpoint on the cursor's line (also a click left of the line numbers)"), 0),
    e(N_(c"Debugger"), c"F6 / F10 / F11 / Shift+F11", N_(c"Pause / step over / step into / step out"), 0),
    e(N_(c"References, Search, Problems and Build tabs"), c"Ctrl+W", N_(c"Close the tab (also its cross or a middle click)"), NP),
    e(N_(c"References, Search, Problems and Build tabs"), c"Ctrl+W c", N_(c"Close the tab (also its cross or a middle click)"), VI),
    e(N_(c"References, Search, Problems and Build tabs"), c"Ctrl+Alt+-", N_(c"References: back to where the lookup started (also from the reference opened)"), NP),
    e(N_(c"References, Search, Problems and Build tabs"), c"Ctrl+O", N_(c"References: back to where the lookup started (also from the reference opened)"), VI),
    e(N_(c"References, Search, Problems and Build tabs"), c"M-,", N_(c"References: back to where the lookup started (also from the reference opened)"), EM),
    e(N_(c"References, Search, Problems and Build tabs"), nc("key", c"Drag / right-click tab"), N_(c"Move the tab to another pane, as an editor tab"), 0),
    e(N_(c"Disk Usage tab"), c"Shift+S", N_(c"Disk usage of the selected folder (from the explorer; also its context menu)"), 0),
    e(N_(c"Disk Usage tab"), c"Enter / Right", N_(c"Open the selected folder; on a file, show it in the explorer"), 0),
    e(N_(c"Disk Usage tab"), c"l", N_(c"Open the selected folder"), VI),
    e(N_(c"Disk Usage tab"), c"C-f", N_(c"Open the selected folder"), EM),
    e(N_(c"Disk Usage tab"), c"Backspace / Alt+Up / Left", N_(c"Back to the parent folder"), 0),
    e(N_(c"Disk Usage tab"), c"h", N_(c"Back to the parent folder"), VI),
    e(N_(c"Disk Usage tab"), c"C-b", N_(c"Back to the parent folder"), EM),
    e(N_(c"Disk Usage tab"), c"F5", N_(c"Read the folder again"), 0),
    e(N_(c"Disk Usage tab"), c"v", N_(c"Next view under the list: treemap, wheel, histograms"), 0),
    e(N_(c"Disk Usage tab"), c"Escape", N_(c"Stop the reading (what was read stays)"), 0),
    e(N_(c"Disk Usage tab"), c"Ctrl+W", N_(c"Close the Disk Usage tab"), NP),
    e(N_(c"Disk Usage tab"), c"Ctrl+W c", N_(c"Close the Disk Usage tab"), VI),
    e(N_(c"Deep Search tab"), c"Shift+F", N_(c"Search the selected folder by name, extensions, type, size, date and content (from the explorer; also its context menu)"), 0),
    e(N_(c"Deep Search tab"), c"Enter", N_(c"In a field: search; on a result: show it in the explorer"), 0),
    e(N_(c"Deep Search tab"), c"Ctrl+Enter", N_(c"Open the selected file in an editor tab, at its first match"), 0),
    e(N_(c"Deep Search tab"), c"Space", N_(c"Preview the selected result, at its first match (Escape in the preview: back to the results)"), 0),
    e(N_(c"Deep Search tab"), nc("key", c"Ctrl+Alt+Arrow / right-click tab"), N_(c"Move the Deep Search tab to another pane, as an editor tab (beside the preview, the result moved to is previewed)"), 0),
    e(N_(c"Deep Search tab"), c"F5", N_(c"Search again"), 0),
    e(N_(c"Deep Search tab"), c"Escape", N_(c"Stop the search (what was found stays)"), 0),
    e(N_(c"Deep Search tab"), c"Alt+M / Alt+W / Alt+R / Alt+L", N_(c"Content: match case / whole word / regular expression / letters in order"), 0),
    e(N_(c"Deep Search tab"), c"Down", N_(c"From a field: to the results"), 0),
    e(N_(c"Deep Search tab"), c"Ctrl+Space", N_(c"In the folder: suggest folders (also as you type; Tab completes, Enter takes one)"), 0),
    e(N_(c"Deep Search tab"), c"Left / Right, Home / End", N_(c"In a chart: previous / next bar, first / last bar"), 0),
    e(N_(c"Deep Search tab"), c"Enter / Space", N_(c"On a bar of a chart: list only its files (again: every result)"), 0),
    e(N_(c"Deep Search tab"), c"Ctrl+W", N_(c"Close the Deep Search tab"), NP),
    e(N_(c"Deep Search tab"), c"Ctrl+W c", N_(c"Close the Deep Search tab"), VI),
    e(N_(c"Browser tab"), c"Ctrl+Shift+B", N_(c"Open an empty browser tab (also Help links, web bookmarks, right click on an HTML file)"), 0),
    e(N_(c"Browser tab"), c"Ctrl+L", N_(c"Go to the address bar: an address, a file path or words to search, then Enter"), 0),
    e(N_(c"Browser tab"), c"Esc", N_(c"Address bar: back to the page; page: stop loading"), 0),
    e(N_(c"Browser tab"), c"F5", N_(c"Reload the page"), 0),
    e(N_(c"Browser tab"), nc("key", c"Mouse back / forward"), N_(c"Back / forward in the pages visited (also the arrows of the tab)"), 0),
    e(N_(c"Browser tab"), c"Ctrl+Tab / Ctrl+Shift+Tab, Ctrl+PgDn / Ctrl+PgUp", N_(c"Next / previous tab of its pane"), 0),
    e(N_(c"Browser tab"), c"F6 / Shift+F6", N_(c"Focus the next / previous panel"), 0),
    e(N_(c"Browser tab"), c"Ctrl+W", N_(c"Close the tab (also its cross, or a middle click on the tab)"), 0),
    e(N_(c"Browser tab"), nc("key", c"Ctrl+Alt+Arrow / right-click tab"), N_(c"Move the browser tab to another pane, as an editor tab"), 0),
    e(N_(c"Applications tab"), c"Up / Down", N_(c"Previous / next application"), 0),
    e(N_(c"Applications tab"), c"PgUp / PgDn", N_(c"Five applications up / down"), 0),
    e(N_(c"Applications tab"), nc("key", c"Enter / Click"), N_(c"Open the application in place of the Applications tab"), 0),
    e(N_(c"Applications tab"), c"Esc", N_(c"Close the Applications tab"), 0),
    e(N_(c"Applications tab"), c"Ctrl+W", N_(c"Close the Applications tab (also a middle click on the tab)"), NP),
    e(N_(c"Applications tab"), c"Ctrl+W c", N_(c"Close the Applications tab (also a middle click on the tab)"), VI),
    e(N_(c"Diff tab"), c"Alt+Down / Alt+Up", N_(c"Next / previous change hunk (also ]c / [c in Vim, M-n / M-p in Emacs)"), 0),
    e(N_(c"Diff tab"), nc("key", c"Enter / Double-click"), N_(c"Open the compared file in an editor tab at the current line"), 0),
    e(N_(c"Diff tab"), c"F5", N_(c"Refresh the comparison from disk / HEAD"), 0),
    e(N_(c"Diff tab"), c"Ctrl+W", N_(c"Close the Diff tab (also a middle click on the tab)"), NP),
    e(N_(c"Diff tab"), c"Ctrl+W c", N_(c"Close the Diff tab (also a middle click on the tab)"), VI),
    e(N_(c"Diff tab"), nc("key", c"Ctrl+Alt+Arrow / right-click tab"), N_(c"Move the Diff tab to another pane, as an editor tab"), 0),
    e(N_(c"Machines view"), c"Enter", N_(c"Connect selected machine and browse it in Explorer (this computer: back to its files)"), 0),
    e(N_(c"Machines view"), c"c", N_(c"Connect selected machine without leaving this view, or disconnect it when it is connected (this computer: back to its files)"), 0),
    e(N_(c"Machines view"), c"t", N_(c"Open SSH terminal to selected machine (this computer: a local terminal; a disk: a terminal in it)"), 0),
    e(N_(c"Machines view"), c"Enter / t, c", N_(c"On a container: open a terminal in it / start it, or stop it when it runs"), 0),
    e(N_(c"Machines view"), c"Enter / c / t", N_(c"On a WSL distribution (Windows): browse its files / open a terminal in it"), 0),
    e(N_(c"Machines view"), c"Enter / c", N_(c"On a disk: browse it (mounted first if needed) / mount, unmount or eject it (a remote machine's disk: browse it)"), 0),
    e(N_(c"Machines view"), c"a / Shift+A", N_(c"Add remote machine (inside the selected folder) / new folder"), 0),
    e(N_(c"Machines view"), c"F2 / r", N_(c"Edit selected machine (also its folder) or folder (name and icon)"), 0),
    e(N_(c"Machines view"), c"d / Delete", N_(c"Delete selected machine, or folder (its machines move to the top level)"), 0),
    e(N_(c"Machines view"), c"F5", N_(c"Re-scan ~/.ssh/config"), 0),
    e(N_(c"Explorer panel"), c"Ctrl+U", N_(c"Switch between files and notes view in Explorer"), 0),
    e(N_(c"Explorer panel"), c"a / Shift+A", N_(c"New file / new folder in the selected directory"), 0),
    e(N_(c"Explorer panel"), c"F2 / r", N_(c"Rename selected file or folder"), 0),
    e(N_(c"Explorer panel"), c"e", N_(c"Open the selected text file in the editor (as Enter does)"), 0),
    e(N_(c"Explorer panel"), c"d / Delete", N_(c"Move selected file or folder to the trash (asks first)"), 0),
    e(N_(c"Explorer panel"), c"Shift+H / Shift+L", N_(c"Back / forward in the folders shown in this workspace (also the mouse's back / forward buttons and the top bar arrows; right-click an arrow: the list)"), 0),
    e(N_(c"Explorer panel"), nc("key", c"Right-click"), N_(c"Context menu: open, side panel, default app, terminal here, disk usage, rename, trash, copy name or path, bookmark"), 0),
    e(N_(c"Explorer panel"), c"u", N_(c"Undo the last move to the trash or rename (also Undo in the explorer bar)"), 0),
    e(N_(c"Explorer panel"), c"i / I", N_(c"Toggle hidden files"), 0),
    e(N_(c"Explorer panel"), c"o", N_(c"Cycle sort: name, date, size, extension"), 0),
    e(N_(c"Explorer panel"), c"Shift+S", N_(c"Disk usage of the selected folder, in the Disk Usage tab"), 0),
    e(N_(c"Explorer panel"), c"Shift+F", N_(c"Deep search in the selected folder, in the Deep Search tab"), 0),
    e(N_(c"Explorer panel"), c"+ / - / 0", N_(c"Zoom the previewed image, PDF or slides in / out / to the fitted size"), 0),
    e(N_(c"Explorer panel"), c"?", N_(c"Show / hide this help panel"), 0),
    // Preview panel
    e(N_(c"Preview panel"), c"Down / Up", N_(c"Scroll a line down / up"), 0),
    e(N_(c"Preview panel"), c"j / k", N_(c"Scroll a line down / up"), VI),
    e(N_(c"Preview panel"), c"C-n / C-p", N_(c"Scroll a line down / up"), EM),
    e(N_(c"Preview panel"), c"Ctrl+F / Ctrl+B", N_(c"Scroll a page down / up"), VI),
    e(N_(c"Preview panel"), c"C-v / M-v", N_(c"Scroll a page down / up"), EM),
    e(N_(c"Preview panel"), c"Home / End", N_(c"Jump to the start / end of the file"), 0),
    e(N_(c"Preview panel"), c"gg / G", N_(c"Jump to the start / end of the file"), VI),
    e(N_(c"Preview panel"), c"Ctrl+Home / Ctrl+End", N_(c"Jump to the start / end of the file"), NP),
    e(N_(c"Preview panel"), c"M-< / M->", N_(c"Jump to the start / end of the file"), EM),
    e(N_(c"Preview panel"), c"/", N_(c"Search in the file (n / N: next / previous match)"), VI),
    e(N_(c"Preview panel"), c"Ctrl+F", N_(c"Search in the file (Enter / F3: next match, Shift+Enter / Shift+F3: previous, Esc: close)"), NP),
    e(N_(c"Preview panel"), c"F3 / Shift+F3", N_(c"Next / previous match of the last search"), NP),
    e(N_(c"Preview panel"), c"C-s / C-r", N_(c"Search forward / backward as you type (again: next / previous match, RET: stop, C-g: back to the start)"), EM),
    e(N_(c"Preview panel"), c"t", N_(c"Open the previewed file in the dedicated editor panel"), VI),
    e(N_(c"Preview panel"), c"C-o", N_(c"Show the previewed file in the dedicated editor panel (focus stays in the viewer)"), EM),
    e(N_(c"Preview panel"), c"e", N_(c"Open the current file in the editor (text files only)"), 0),
    e(N_(c"Preview panel"), c"m", N_(c"Toggle rendered preview / raw view (documents, tables, data tree / text, diffs, logs, archives, certificates, images, PDF, video, audio)"), 0),
    e(N_(c"Preview panel"), c"o / Ctrl+K Ctrl+O", N_(c"Show / hide the tagbar: headings of a Markdown, HTML, Org, Word, OpenDocument or EPUB preview, the bookmarks of a PDF, or the symbols of source code, beside the text (Enter goes, s sorts symbols, c collapses / expands all, Esc back, q hides; in it, the moving and search keys of the mode)"), 0),
    e(N_(c"Preview panel"), c"+ / - / 0", N_(c"Zoom image, PDF or slides in / out / to the fitted size (also Ctrl+wheel)"), 0),
    e(N_(c"Preview panel"), nc("key", c"Right-click"), N_(c"On an image: Copy Image to the clipboard"), 0),
    e(N_(c"Preview panel"), c"PgDn / PgUp", N_(c"PDF: next / previous page; mailbox: next / previous message"), 0),
    e(N_(c"Preview panel"), c"Ctrl+G", N_(c"PDF: go to a page by its number"), VI | NP),
    e(N_(c"Preview panel"), c"M-g g", N_(c"PDF: go to a page by its number"), EM),
    e(N_(c"Preview panel"), c"Ctrl+C / y", N_(c"PDF: copy the text selected with the mouse (double click: a word, triple click: a line, Shift+click: up to there)"), 0),
    e(N_(c"Preview panel"), nc("key", c"Ctrl+Click"), N_(c"PDF of a LaTeX document: open the source at the line of that place (SyncTeX)"), 0),
    e(N_(c"Preview panel"), c"Space / p", N_(c"Play / pause active video or audio preview"), 0),
    e(N_(c"Preview panel"), c"Left / Right", N_(c"Video: seek 5 seconds back / forward (also in the explorer)"), 0),
    e(N_(c"Org-mode"), c"Tab / Shift+Tab", N_(c"In Org view: Fold/unfold heading or cycle global visibility (Overview -> Contents -> Show All)"), 0),
    e(N_(c"Preview panel"), c"Tab / Shift+Tab", N_(c"JSON, XML, TOML, YAML: fold or open the block at the cursor / cycle the level (outer members, two levels, all open)"), 0),
    e(N_(c"Preview panel"), c"Tab", N_(c"CSV, spreadsheets, SQLite: go to the filter and the sort order above the table (Esc: back to the table)"), 0),
    e(N_(c"Preview panel"), nc("key", c"Click a column header"), N_(c"CSV, spreadsheets, SQLite: sort by the column (ascending, descending, order of the file)"), 0),
    e(N_(c"Preview panel"), nc("key", c"Click a ▾ / ▸ twisty"), N_(c"Data tree (JSON, XML...): fold or open the block"), 0),
    e(N_(c"Preview panel"), c"y", N_(c"JSON, XML, TOML, YAML: copy the path of the value at the cursor (shown in the preview bar)"), 0),
    e(N_(c"Org-mode"), c"t / Space / Return", N_(c"In Org view: Cycle TODO keyword (#+TODO, default TODO -> DONE) / toggle checkbox"), 0),
    e(N_(c"Org-mode"), nc("key", c"Click heading/todo/box"), N_(c"Interactive click: toggle fold, cycle TODO, toggle checkbox, open link"), 0),
    e(N_(c"Editor tabs"), c"Ctrl+S", N_(c"Save the file open in the current editor tab"), 0),
    e(N_(c"Editor tabs"), c"Ctrl+W", N_(c"Close the current editor tab (asks when unsaved; a bullet marks changed tabs)"), 0),
    e(N_(c"Editor tabs"), c"Ctrl+Alt+Arrows / HJKL", N_(c"Move active editor tab right / left / down / up (Right from the main panel: dedicated panel; Left from it: dock back; the other way round when the panels are swapped)"), 0),
    e(N_(c"Editor tabs"), nc("key", c"Drag tab header"), N_(c"Drop on a tab bar to move the tab there, near an editor edge to split that side"), 0),
    e(N_(c"Editor tabs"), nc("key", c"Shift+drag tab header"), N_(c"Drop on another editor to swap places with the tab shown there"), 0),
    e(N_(c"Editor tabs"), nc("key", c"Right-click tab header"), N_(c"Context menu to change mode, show line numbers, wrap lines, move, split, or close the editor tab"), 0),
    e(N_(c"Editor tabs"), nc("key", c"Middle-click tab header"), N_(c"Close the tab (editor, References and Search tabs; asks first when there are unsaved changes)"), 0),
    e(N_(c"Editor tabs"), c"Ctrl+R / F2", N_(c"Rename current text buffer (F2 only in Emacs / Org-mode tabs)"), 0),
    e(N_(c"Editor tabs"), c"Ctrl+Alt+N", N_(c"Show or hide line numbers in the current editor tab (:set number / M-x display-line-numbers-mode)"), 0),
    e(N_(c"Org editor"), c"Tab / Shift+Tab", N_(c"Cycle heading / drawer / block folding, next table cell, <s block; global visibility"), 0),
    e(N_(c"Org editor"), c"Alt+Enter / Alt+Shift+Enter", N_(c"New heading or list item (TODO heading / checkbox item)"), 0),
    e(N_(c"Org editor"), c"Ctrl+Enter / Ctrl+Shift+Enter", N_(c"New heading (TODO heading) after the current subtree"), 0),
    e(N_(c"Org editor"), c"Alt+Left / Right (+Shift)", N_(c"Promote / demote heading (subtree), indent list item, move (insert / delete) table column"), 0),
    e(N_(c"Org editor"), c"Alt+Up / Down (+Shift)", N_(c"Move subtree, list item or table row (delete / insert table row)"), 0),
    e(N_(c"Org editor"), c"Shift+Left / Right", N_(c"Cycle TODO keyword or list bullet; previous / next day on a timestamp"), 0),
    e(N_(c"Org editor"), c"Shift+Up / Down", N_(c"Raise / lower priority; change the timestamp field under the cursor"), 0),
    e(N_(c"Org editor"), c"Enter / Ctrl+Space", N_(c"Next table row / toggle the checkbox"), 0),
    e(N_(c"Org editor"), c"C-c C-c / C-c C-t / C-c ,", N_(c"Context action (checkbox, table, tags) / cycle TODO / set priority"), 0),
    e(N_(c"Org editor"), c"C-c C-s / C-c C-d", N_(c"Schedule / deadline (today, +3, +2w, mon, 2026-11-02 10:00, none)"), 0),
    e(N_(c"Org editor"), c"C-c . / C-c ! / C-c q", N_(c"Insert active / inactive timestamp, set tags"), 0),
    e(N_(c"Org editor"), c"C-u C-c . / C-u C-c !", N_(c"Insert a timestamp with the time of day"), 0),
    e(N_(c"Org editor"), c"C-c C-x C-i / C-c C-x C-o", N_(c"Clock in / clock out (LOGBOOK drawer)"), 0),
    e(N_(c"Org editor"), c"C-c C-l / C-c C-o", N_(c"Insert link / open link (URL, file:, *Heading, #id)"), 0),
    e(N_(c"Org editor"), c"C-c C-n / p / f / b / u", N_(c"Next / previous visible heading, same level, parent"), 0),
    e(N_(c"Org editor"), c"C-c - / C-c * / C-c #", N_(c"List item or table rule / toggle heading / update cookies"), 0),
    e(N_(c"Org editor"), c"C-c / t / C-c / /", N_(c"Sparse tree of open TODO entries / of a regexp"), 0),
    // Editor Modes
    e(N_(c"Editor: Mode switching"), nc("key", c"Right-click on the tab"), N_(c"Switch the tab between Notepad, Emacs, and Vim modes (the menu shows the current one)"), 0),
    e(N_(c"Editor: Mode switching"), c"M-x org-mode / text-mode", N_(c"In Emacs minibuffer: turn Org-mode editing on / off (also for .org files)"), 0),
    // Editor: Notepad Mode
    e(N_(c"Editor: Notepad mode"), c"Ctrl+X / Ctrl+C / Ctrl+V", N_(c"Cut, copy, and paste text to system clipboard"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+F / Ctrl+H", N_(c"Find / Replace, case ignored (Enter / F3: next, Shift+Enter / Shift+F3: previous, Esc: close)"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+L / E / R / J", N_(c"Align paragraph: Left, Center, Right, Justify"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+/", N_(c"Comment or uncomment the lines (the comment of the file's language)"), 0),
    e(N_(c"Editor: Notepad mode"), c"Alt+Up / Alt+Down", N_(c"Move the lines up / down"), 0),
    e(N_(c"Editor: Notepad mode"), c"Shift+Alt+Up / Shift+Alt+Down", N_(c"Copy the lines up / down"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+Shift+K", N_(c"Delete the lines"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+Z / Ctrl+Y", N_(c"Undo / Redo text changes (also Ctrl+Shift+Z)"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+S / Ctrl+Shift+S", N_(c"Save file / Save As with chosen file name prompt"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+G", N_(c"Go to line number in document"), 0),
    e(N_(c"Editor: Notepad mode"), c"F12 / Ctrl+F12 / Ctrl+Click", N_(c"Go to the definition / declaration of the identifier (code files)"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+Alt+- / Ctrl+Shift+-", N_(c"Back / forward through the definition jumps"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+K Ctrl+I / Ctrl+Shift+Space", N_(c"Help card of the identifier / signature of the call (code files)"), 0),
    e(N_(c"Editor: Notepad mode"), c"Shift+F12 / Ctrl+Shift+O / Ctrl+Alt+O", N_(c"References (References tab) / symbols of the file / symbols of the project"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+Shift+M / F8 / Shift+F8", N_(c"Problems panel (LSP diagnostics) / next / previous diagnostic in the file (F8: the Build tab's messages while it is open)"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+Space / Shift+F2 / Ctrl+K Ctrl+R", N_(c"Autocompletion popover (LSP or buffer words) / rename symbol across files (LSP)"), 0),
    e(N_(c"Editor: Notepad mode"), c"Shift+Alt+F / Ctrl+K Ctrl+F", N_(c"Format the selection, else the file / the selection (LSP)"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+.", N_(c"Code actions at the cursor: quick fixes, refactorings (LSP; Enter or 1-9 applies one)"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+K Ctrl+O", N_(c"Show / hide the tagbar: symbols or Markdown headings beside the text (Enter goes, s sorts, c collapses / expands all, Esc back, q hides; in it, the moving and search keys of the mode)"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+Shift+F12", N_(c"Go to the implementations (several: References tab) / the type definition (LSP)"), 0),
    e(N_(c"Editor: Notepad mode"), c"Shift+Alt+Right / Shift+Alt+Left", N_(c"Expand / shrink the selection to the next syntax node (language server, else word, string, brackets, line, text)"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+Shift+[ / Ctrl+Shift+] / Ctrl+K Ctrl+L", N_(c"Fold / unfold / toggle the block at the cursor (the arrows of the gutter show the folds; a click toggles one)"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+K Ctrl+[ / Ctrl+K Ctrl+]", N_(c"Fold / unfold every level at the cursor"), 0),
    e(N_(c"Editor: Notepad mode"), c"Ctrl+K Ctrl+0 / Ctrl+K Ctrl+J", N_(c"Fold / unfold everything"), 0),
    // Editor: Emacs Mode (Visual Clone)
    e(N_(c"Editor: Emacs mode"), c"C-x C-s / C-x C-w", N_(c"Save buffer / Write file (Save As with chosen file name in minibuffer)"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-x 2 / C-x 3", N_(c"Split view: the file in a second window below / to the right (own point, shared text and undo)"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-x 0 / C-x 1", N_(c"Delete this window / delete the other windows of the file (the other windows keep the changes)"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-w / M-w / C-y / M-y", N_(c"Kill region (cut), kill ring save (copy), yank (paste), then the kill before instead"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-d / M-d / C-k", N_(c"Delete char, kill word forward, kill line"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-z x / M-k / C-S-DEL", N_(c"Kill up to the character x / to the end of the sentence / the whole line"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-t / M-t / C-x C-t", N_(c"Exchange two characters / words / lines"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-^ / M-\\ / M-SPC / C-x C-o", N_(c"Join the line to the one above / delete the blanks / leave one / delete empty lines"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-; / C-o / C-j / C-x TAB", N_(c"Comment lines / open a line / new line indented / shift the region (C-u 2: columns)"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-SPC / C-@", N_(c"Set mark (select text region; twice or C-g cancels)"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-x C-x / C-u C-SPC", N_(c"Exchange point and mark / go back to the mark, then to the older ones"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-h / C-M-SPC / C-x h", N_(c"Mark the paragraph / the next expression / everything"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-s / C-r", N_(c"Incremental search: again for next / previous (wraps), DEL undo step, C-w add word, RET stop, C-g back"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-%", N_(c"Query replace from point or in the region: y / n each match, ! all the rest, . this one and stop, ^ back, q stop"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-M-s / C-M-r / C-M-%", N_(c"The same with a regular expression, in the Emacs syntax; \\1 and \\& in the replacement: a group, the match"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-q", N_(c"Fill the paragraph, or each one of the region, to 72 columns (C-u 80 C-x f sets another width); comment marks and list bullets kept"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-u / M-l / M-c", N_(c"Uppercase, lowercase, capitalize word"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-x C-u / C-x C-l", N_(c"Uppercase / lowercase the region"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-u 5 / C-u", N_(c"Before a command: do it 5 times / 4 times (C-u - 5 backward; C-u 40 - types 40 dashes)"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-x k / C-x i / C-x =", N_(c"Close the tab / insert a file / describe the character at point"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-x ( / C-x ) / C-x e / F3 / F4", N_(c"Record a keyboard macro / end it / play it (e again; C-u 0: until the text ends or a search fails); F3 records, F4 ends then plays"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-x SPC", N_(c"Select a rectangle: the keys that move follow the columns, past the end of the lines too; C-w, M-w, DEL, C-o, C-t work on it, C-x C-x goes round its corners"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-x r k / y / d / c / o / t / N / M-w", N_(c"Rectangle between mark and point: kill, yank, delete, clear, open, replace by a text, number the lines, copy"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-x r s x / r x / i x / SPC x / j x", N_(c"Register x: copy the region / the rectangle to it, insert it; keep point in it, go back there"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-! / M-|", N_(c"Run a shell command / give it the region; the output is shown, after C-u put into the text"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-/ / M-_", N_(c"Undo / redo text changes (also C-_ and C-x u / C-?)"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-f / C-b / C-n / C-p", N_(c"Move cursor forward / backward / next line / previous line"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-f / M-b / C-a / C-e", N_(c"Move forward / backward word, line start / line end"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-a / M-e / M-{ / M-} / M-m", N_(c"Sentence, paragraph backward / forward, first character of the line"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-M-f / C-M-b / C-M-u / C-M-d", N_(c"Over the next / previous expression (word, string, brackets), out of the brackets, into them"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-g g / M-g M-g", N_(c"Goto line prompt in minibuffer"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-. / C-u M-. / M-, / C-M-,", N_(c"Go to the definition / declaration (code files), back, forward"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-h .", N_(c"Help card of the identifier at point (signatures go to the echo area)"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-? / M-g i / M-g s", N_(c"References (References tab) / symbols of the buffer (imenu) / symbols of the project"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-g n / M-g p / C-M-i / M-/", N_(c"Next / previous diagnostic in the buffer / autocompletion at point"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-x imenu-list", N_(c"Show / hide the tagbar: symbols or Markdown headings beside the text (RET goes, s sorts, c collapses / expands all, Esc back, q hides; in it, the moving and search keys of the mode)"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-x lsp-find-implementation / lsp-find-type-definition", N_(c"Go to the implementations (several: References tab) / the type definition (LSP)"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-= / C--", N_(c"Expand / shrink the selection to the next syntax node (language server, else word, string, brackets, line, text)"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-c @ C-h / C-c @ C-s / C-c @ C-c", N_(c"Fold / unfold / toggle the block at point (hideshow)"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-c @ C-M-h / C-c @ C-M-s", N_(c"Fold / unfold everything"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-x", N_(c"Execute command (e.g. flymake-show-buffer-diagnostics, lsp-rename, lsp-format-buffer, lsp-execute-code-action, revert-buffer, auto-revert-mode)"), 0),
    e(N_(c"Editor: Emacs mode"), c"Tab / C-g (minibuffer)", N_(c"Complete the command, tag or *Heading link (lists candidates) / quit the prompt"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-p / M-n (minibuffer)", N_(c"The answers given before to this prompt (also Up / Down; in C-s: the searches)"), 0),
    // Editor: Vim Mode
    e(N_(c"Editor: Vim mode"), c"[\"x][count] op motion", N_(c"Operators d c y > < = g~ gu gU g? gq gc with any motion or text object (dd, cc, yy... on lines)"), 0),
    e(N_(c"Editor: Vim mode"), c"gcc / gc motion", N_(c"Comment / uncomment lines (also on a Visual selection)"), 0),
    e(N_(c"Editor: Vim mode"), c"ysiw) / yss\" / cs'\" / ds( / gS (Visual)", N_(c"Surround: add, change or remove quotes, brackets or a tag around a text"), 0),
    e(N_(c"Editor: Vim mode"), c"h j k l w b e ge W B E", N_(c"Character, line and word motions (counts everywhere)"), 0),
    e(N_(c"Editor: Vim mode"), c"0 ^ $ g_ | f t F T ; ,", N_(c"Line positions and character finds (; , repeat)"), 0),
    e(N_(c"Editor: Vim mode"), c"gg G % { } ( ) H M L", N_(c"Document, bracket, paragraph, sentence and screen motions"), 0),
    e(N_(c"Editor: Vim mode"), c"iw aw ip ap i( a\" it ...", N_(c"Text objects: words, sentences, paragraphs, brackets ( [ { <, quotes, tags"), 0),
    e(N_(c"Editor: Vim mode"), c"i a I A o O s S C R", N_(c"Insert / Replace mode; Esc back to Normal ([count] repeats the text)"), 0),
    e(N_(c"Editor: Vim mode"), c"Insert: Ctrl+W / U / T / D", N_(c"Delete word / to line start, indent / unindent the line"), 0),
    e(N_(c"Editor: Vim mode"), c"Insert: Ctrl+R x / N / P / O", N_(c"Insert register x, complete a word, run one Normal command"), 0),
    e(N_(c"Editor: Vim mode"), c"Insert: Ctrl+R = / Ctrl+X Ctrl+O", N_(c"Insert the value of an expression (6*7, strftime('%F'), line('.')) / completion list (LSP or buffer words)"), 0),
    e(N_(c"Editor: Vim mode"), c"x X D Y J gJ r ~ Ctrl+A/X", N_(c"Delete chars, delete / yank to line end, join, replace, case, add to number"), 0),
    e(N_(c"Editor: Vim mode"), c"p P gp gP / \"ap \"+p", N_(c"Put after / before; named registers a-z (A-Z append), 0-9, -, +, _"), 0),
    e(N_(c"Editor: Vim mode"), c"v V Ctrl+V gv o", N_(c"Visual char / line / block, reselect, other end; block I / A / c / $"), 0),
    e(N_(c"Editor: Vim mode"), c"u / Ctrl+R / .", N_(c"Undo / redo a whole command / repeat the last change"), 0),
    e(N_(c"Editor: Vim mode"), c"qx ... q / @x / @@", N_(c"Record a macro into register x / run it / run it again"), 0),
    e(N_(c"Editor: Vim mode"), c"ma / `a / 'a / Ctrl+O", N_(c"Set mark / jump to it (line) / back in the jump list (Tab: forward)"), 0),
    e(N_(c"Editor: Vim mode"), c"g; / g,", N_(c"Go to the last places changed, older / newer"), 0),
    e(N_(c"Editor: Vim mode"), c"gf / gF / Ctrl+^", N_(c"Open the file named under the cursor (gF: at the line after it, name:12) / go back to the file edited before"), 0),
    e(N_(c"Editor: Vim mode"), c"/ ? n N * # gd", N_(c"Search (Vim regex, incremental, highlighted; :noh hides), word under cursor"), 0),
    e(N_(c"Editor: Vim mode"), c"gn / gN / cgn", N_(c"Select the next / previous match, change it (. does the next one)"), 0),
    e(N_(c"Editor: Vim mode"), c"gd Ctrl+] / gD / :tag[!] x", N_(c"Code files: go to the definition / declaration; Ctrl+O / Tab go on across files"), 0),
    e(N_(c"Editor: Vim mode"), c"K", N_(c"Code files: help card of the identifier under the cursor"), 0),
    e(N_(c"Editor: Vim mode"), c"gr / :References / :Symbols / :WSymbols", N_(c"Code files: references (References tab) / symbols of the file / symbols of the project"), 0),
    e(N_(c"Editor: Vim mode"), c":Problems / ]d / [d / :Rename", N_(c"Code files: Problems panel / next / previous diagnostic / rename symbol across files (LSP)"), 0),
    e(N_(c"Editor: Vim mode"), c":Format / :CodeAction", N_(c"Code files: format the file / code actions at the cursor: quick fixes, refactorings (LSP)"), 0),
    e(N_(c"Editor: Vim mode"), c"Insert: Ctrl+Space", N_(c"Autocompletion popover (LSP or buffer words)"), 0),
    e(N_(c"Editor: Vim mode"), c":TagbarToggle / :Tagbar", N_(c"Show / hide the tagbar: symbols or Markdown headings beside the text (Enter goes, s sorts, c collapses / expands all, Esc back, q hides; in it, the moving and search keys of the mode)"), 0),
    e(N_(c"Editor: Vim mode"), c"gi / gy / :Implementation / :TypeDefinition", N_(c"Go to the implementations (several: References tab) / the type definition (LSP)"), 0),
    e(N_(c"Editor: Vim mode"), c"an / in (Visual)", N_(c"Expand / shrink the selection to the next syntax node (language server, else word, string, brackets, line, text)"), 0),
    e(N_(c"Editor: Vim mode"), c"zc / zo / za / zC / zO / zA", N_(c"Fold / unfold / toggle the block at the cursor (capital: every level)"), 0),
    e(N_(c"Editor: Vim mode"), c"zM / zR / zj / zk", N_(c"Fold / unfold everything / start of the next fold / end of the previous one"), 0),
    e(N_(c"Editor: Vim mode"), c":[range]s/pat/rep/gic", N_(c"Substitute (c: ask first, & \\1 \\u \\U \\r); :g/pat/cmd, :v, :&& , & repeat"), 0),
    e(N_(c"Editor: Vim mode"), c":d :y :pu :r! :m :t :j :> :normal", N_(c"Line commands on ranges (%, 'a, '<,'>, /pat/, .+1, $)"), 0),
    e(N_(c"Editor: Vim mode"), c":sort :retab :center :reg", N_(c"Sort lines (n i u !), retab, align, list registers / :marks"), 0),
    e(N_(c"Editor: Vim mode"), c"!motion / :[range]!cmd / :!cmd", N_(c"Filter lines through a shell command (!! the line, . repeats) / run a command and show its output"), 0),
    e(N_(c"Editor: Vim mode"), c":set sw=2 sts=2 et ic hls nu ar", N_(c"Options (shiftwidth, softtabstop, expandtab, ignorecase, hlsearch, number, relativenumber, scrolloff, wrap, autoread, colorcolumn...)"), 0),
    e(N_(c"Editor: Vim mode"), c": Tab / Shift+Tab", N_(c"Complete a command or :set option, list the matches and cycle through them"), 0),
    e(N_(c"Editor: Vim mode"), c":w[!] / :e[!] / :checktime / :q!", N_(c"Save (:w! overwrites external changes, :saveas), reload (:e!), check disk, close discarding changes"), 0),
    e(N_(c"Editor: Vim mode"), c"Ctrl+W s / Ctrl+W v / :sp / :vs", N_(c"Split view: the file in a second view below / to the right (own cursor, shared text and undo)"), 0),
    e(N_(c"Editor: Vim mode"), c"Ctrl+W o / :only / Ctrl+W q / :clo", N_(c"Close the other views of the file / close this view (the other views keep the changes)"), 0),
    e(N_(c"Editor: Vim mode"), c"zz zt zb Ctrl+E/Y/D/U/F/B", N_(c"Scroll the view (cursor line centered, top, bottom; lines, half pages, pages)"), 0),
    // LaTeX (editor_latex.c)
    e(N_(c"Editor: LaTeX"), c"Enter", N_(c"At the end of a line with an open \\begin{name}: add the line inside and \\end{name}"), 0),
    e(N_(c"Editor: LaTeX"), nc("key", c"Type in a name"), N_(c"Typing in the name of a \\begin or an \\end renames the other one too"), 0),
    e(N_(c"Editor: LaTeX"), c"Ctrl+Shift+\\ / C-M-a, C-M-e / %", N_(c"Go to the matching \\begin / \\end (Notepad / Emacs / Vim)"), 0),
    e(N_(c"Editor: LaTeX"), c"Ctrl+K Ctrl+E / C-c C-e / :Env", N_(c"Environment around the selected lines, or a new one (asks its name)"), 0),
    e(N_(c"Editor: LaTeX"), c"Ctrl+B / Ctrl+I", N_(c"Notepad: \\textbf{} / \\textit{} around the selection, or with the cursor inside"), 0),
    e(N_(c"Editor: LaTeX"), c"C-c C-f C-b / C-i / C-e / C-t", N_(c"Emacs: \\textbf / \\textit / \\emph / \\texttt around the region"), 0),
    e(N_(c"Editor: LaTeX"), c"Ctrl+K Ctrl+W / C-c C-m", N_(c"Any command around the selection (asks its name)"), 0),
    e(N_(c"Editor: LaTeX"), c"C-c ]", N_(c"Emacs: close the environment left open around the cursor"), 0),
    // Global
    e(N_(c"Global"), c"Alt+1 .. Alt+8", N_(c"Switch between virtual workspaces (or click/scroll top-bar minimap)"), 0),
    e(N_(c"Global"), c"Alt++ / Alt+-", N_(c"Add a virtual workspace with the default layout (+) or close the current workspace (-)"), 0),
    e(N_(c"Global"), c"Alt+R", N_(c"Recent folders and files: Enter opens a folder or shows a file (Ctrl+Enter edits it)"), 0),
    e(N_(c"Global"), c"Alt+L", N_(c"Workspace layouts: preview while moving (Alt+L: next), Enter applies, Escape restores; Edit Layouts… saves (not in Emacs editor tabs)"), 0),
    e(N_(c"Global"), c"Alt+Shift+Left / Alt+Shift+Right", N_(c"Previous / next layout in this workspace's layout history (also the arrows around the top-bar layouts button)"), 0),
    e(N_(c"Global"), nc("key", c"Double-click a split border"), N_(c"Split it in half (the explorer's border: its default width, 260 pixels); pointing at it shows a bar to collapse either side or put it at 1/3, 1/2, 2/3 (the explorer: default width, fit to the names, 1/5, 1/2)"), 0),
    e(N_(c"Global"), nc("key", c"Click a collapsed split border"), N_(c"Expand the collapsed panel back (its border shows as a coloured strip)"), 0),
    e(N_(c"Global"), c"Ctrl+,", N_(c"Preferences: appearance, editor (mode, line numbers, wrap of new tabs, column line), window size, Auto layout panels, language servers"), 0),
    e(N_(c"Global"), c"Alt+T", N_(c"Preferences on Appearance: pick a theme (applied as you select it), set your fonts, save, edit or delete your themes"), 0),
    e(N_(c"Global"), c"Ctrl+= / Ctrl+- / Ctrl+0", N_(c"Larger / smaller fonts (interface and code), or back to the theme's sizes"), 0),
    e(N_(c"Global"), c"Ctrl+Shift+P", N_(c"Command palette: the commands of the editor tab and of the window, with their keys (type part of a name, Enter runs it)"), 0),
    e(N_(c"Global"), c"Ctrl+P", N_(c"Go to a file of the project: type part of its name (Enter shows it, Ctrl+Enter edits it; not in Vim editor tabs)"), VI),
    e(N_(c"Global"), c"C-x C-f", N_(c"Go to a file of the project: type part of its name (Enter shows it, Ctrl+Enter edits it)"), EM),
    e(N_(c"Global"), c"Ctrl+P", N_(c"Go to a file of the project: type part of its name (Enter shows it, Ctrl+Enter edits it)"), NP),
    e(N_(c"Global"), c"Ctrl+Alt+O", N_(c"Symbols of the project of the current folder, every language (Alt+K / Alt+Shift+K: next / previous kind; Enter opens the file at the symbol; editor tabs: the project of their file)"), 0),
    e(N_(c"Global"), c"Alt+K / Alt+Shift+K", N_(c"(In the symbols of the file or of the project) Next / previous kind that has matches (functions, macros, types...)"), 0),
    e(N_(c"Global"), c"M-g s", N_(c"Symbols of the project of the current folder (Enter opens the file at the symbol)"), EM),
    e(N_(c"Global"), c"Ctrl+Shift+F", N_(c"Search the text in every file of the project, on the Notes page in the notes (results in the Search tab, Enter opens; not in Emacs editor tabs)"), 0),
    e(N_(c"Global"), c"Alt+M / Alt+W / Alt+R / Alt+L", N_(c"In Search in Files: match case / whole word / regular expression / letters in order"), 0),
    e(N_(c"Global"), c"Alt+N / Alt+X / Alt+I", N_(c"In Search in Files: files to include / to exclude (*.c, src/) / include the files git ignores"), 0),
    e(N_(c"Global"), c"F7", N_(c"Run the project's task chosen last (at first make, cargo build, npm run build...): output and messages in the Build tab (Enter opens one)"), 0),
    e(N_(c"Global"), c"Shift+F7", N_(c"Choose the task to run among the project's (Makefile, Cargo.toml, package.json, go.mod...)"), 0),
    e(N_(c"Global"), c"Ctrl+F7", N_(c"Stop the running task"), 0),
    e(N_(c"Global"), c"F8 / Shift+F8", N_(c"While the Build tab is open: next / previous error or warning of the task, opened in an editor tab"), 0),
    e(N_(c"Global"), c"Ctrl+T", N_(c"Open a terminal in a new tab (exit the shell to close it; drag tabs to move or split; not in Vim Insert)"), 0),
    e(N_(c"Global"), c"Ctrl+Shift+T", N_(c"Open a terminal in a new pane below the focused one"), 0),
    e(N_(c"Global"), c"Ctrl+PgDn / Ctrl+PgUp", N_(c"In a terminal: next / previous tab of its pane"), 0),
    e(N_(c"Global"), c"Ctrl+Shift+C / Ctrl+Shift+V", N_(c"In a terminal: copy the selected text / paste the clipboard"), 0),
    e(N_(c"Global"), c"Alt+Left / Alt+Right", N_(c"Cycle the keyboard focus between panels (a tagbar on screen comes after its text)"), 0),
    e(N_(c"Global"), c"Ctrl+W w / Ctrl+W W", N_(c"Focus the next / previous panel (also h / l; from Vim editor tabs too)"), VI),
    e(N_(c"Global"), c"Ctrl+W c", N_(c"Close the focused editor tab, or the current one on screen (from Vim editor tabs too; asks when unsaved)"), VI),
    e(N_(c"Global"), c"C-x o", N_(c"Focus the next panel (from Emacs and Org-mode editor tabs too)"), EM),
    e(N_(c"Global"), c"F6 / Shift+F6", N_(c"Focus the next / previous panel (from Notepad editor tabs too)"), NP),
    e(N_(c"Global"), c"gt / gT, Ctrl+PgDn / Ctrl+PgUp", N_(c"Next / previous tab of the focused notebook (from the explorer: the preview panel, the focus stays)"), VI),
    e(N_(c"Global"), c"C-x <right> / C-x <left>", N_(c"Next / previous tab of the focused notebook (from the explorer: the preview panel, the focus stays)"), EM),
    e(N_(c"Global"), c"Ctrl+Tab / Ctrl+Shift+Tab, Ctrl+PgDn / Ctrl+PgUp", N_(c"Next / previous tab of the focused notebook (from the explorer: the preview panel, the focus stays)"), NP),
    e(N_(c"Global"), nc("key", c"Git / References / Search"), N_(c"The navigation keys of the global mode move in the list (Enter opens)"), 0),
    e(N_(c"Global"), nc("key", c"Top bar mode"), N_(c"Global mode: only the Notepad, Vim or Emacs navigation keys in the explorer, viewer and their search bars (arrows, Home / End, PgUp / PgDn in all); mode of new editor tabs"), 0),
    e(N_(c"Global"), c"f", N_(c"Toggle fullscreen"), 0),
    e(N_(c"Global"), c"Ctrl+Shift+B", N_(c"Open an empty browser tab in the preview panel (needs WebKitGTK 6.0, or WebView2 on Windows; not in Emacs editor tabs)"), 0),
    e(N_(c"Global"), c"Ctrl+Shift+L", N_(c"Stack the terminal pane under the viewer, or put it back beside it (the explorer panel stays fixed)"), 0),
    e(N_(c"Global"), c"Ctrl+Shift+R", N_(c"Toggle Remote (SSH) machines view in sidebar"), 0),
    e(N_(c"Global"), c"F1", N_(c"User guide in a Help tab (also a click on the top bar's Help button; right click: this cheat sheet)"), 0),
    e(N_(c"Help tab"), c"Ctrl+F", N_(c"Search every page of the guide (Enter: the sections that hold every word, Esc: back to the page)"), NP),
    e(N_(c"Help tab"), c"/", N_(c"Search every page of the guide (Enter: the sections that hold every word, Esc: back to the page)"), VI),
    e(N_(c"Help tab"), c"C-s / C-r", N_(c"Search every page of the guide (RET: the sections that hold every word, Esc: back to the page)"), EM),
    e(N_(c"Help tab"), c"F3 / Shift+F3", N_(c"Next / previous searched word in the page"), NP),
    e(N_(c"Help tab"), c"n / N", N_(c"Next / previous searched word in the page"), VI),
    e(N_(c"Help panel"), c"Ctrl+F", N_(c"Filter the shortcuts: only those that hold every word (Enter / Esc: back to the list)"), NP),
    e(N_(c"Help panel"), c"/", N_(c"Filter the shortcuts: only those that hold every word (Enter / Esc: back to the list)"), VI),
    e(N_(c"Help panel"), c"C-s", N_(c"Filter the shortcuts: only those that hold every word (RET / Esc: back to the list)"), EM),
    e(N_(c"Help panel"), c"Up Up Down Down Left Right Left Right A B Enter", N_(c"Unlock Game Mode in this workspace"), 0),
    e(N_(c"Global"), c"Ctrl+Q", N_(c"Quit"), 0),
];

const PANEL_KEY: &str = "help-panel";

/// The widgets of the panel (held by it)
struct HelpPanel {
    scroll: gtk::ScrolledWindow,
    title: gtk::Label,
    filter: gtk::SearchEntry,
    filter_changed: std::cell::RefCell<Option<SignalHandlerId>>,
}

/// A widget of AppData, or None
fn widget_of(w: *mut GtkWidget) -> Option<gtk::Widget> {
    // SAFETY: NULL or a live widget of the application, in the window
    (!w.is_null()).then(|| (*unsafe { from_glib_borrow::<_, gtk::Widget>(w) }).clone())
}

/// The help panel and its widgets, once made
fn help_panel(app: App) -> Option<(gtk::Widget, Rc<HelpPanel>)> {
    let panel = widget_of(app.help_window.ptr())?;
    let st = rust_data::<_, HelpPanel>(&panel, PANEL_KEY)?;
    Some((panel, st))
}

/// Fill the cheat sheet with the keys of the global mode that match the
/// filter field (every word in the section, key or description)
fn fill_help_panel(app: App, st: &HelpPanel) {
    let query = st.filter.text();
    let style = nav_style(app);
    // TRANSLATORS: %s is Notepad, Vim or Emacs
    let mode = tr("(%s mode)").to_string_lossy().replacen("%s", &nav_style_name(style).to_string_lossy(), 1);
    let title = format!("<b>{}</b> {}", glib::markup_escape_text(&tr("Keyboard Shortcuts").to_string_lossy()),
                        glib::markup_escape_text(&mode));
    st.title.set_markup(&title);

    let grid = gtk::Grid::new();
    grid.set_row_spacing(6);
    grid.set_column_spacing(14);
    grid.set_margin_top(12);
    grid.set_margin_bottom(14);
    grid.set_margin_start(14);
    grid.set_margin_end(14);

    let mut current_section: Option<&CStr> = None;
    let mut row: c_int = 0;
    for entry in KEY_HELP.iter() {
        if entry.modes != 0 && (entry.modes & (1u32 << style)) == 0 {
            continue;
        }
        let key = ctr("key", &entry.key.to_string_lossy()).to_string_lossy().into_owned();
        let section = gettext_of(entry.section);
        let description = gettext_of(entry.description);
        let text = format!("{section} {key} {description}");
        if !user_guide_matches_all(text.as_bytes(), query.as_bytes()) {
            continue;
        }
        if current_section != Some(entry.section) {
            current_section = Some(entry.section);
            // Colours and fonts from the theme (.help-section, .help-key)
            let section_label = gtk::Label::new(Some(&section));
            section_label.add_css_class("help-section");
            section_label.set_halign(gtk::Align::Start);
            if row > 0 {
                section_label.set_margin_top(10);
            }
            grid.attach(&section_label, 0, row, 2, 1);
            row += 1;
        }
        let key_label = gtk::Label::new(Some(&key));
        key_label.add_css_class("help-key");
        // A long key sequence wraps instead of squeezing the descriptions
        key_label.set_wrap(true);
        key_label.set_max_width_chars(18);
        key_label.set_xalign(0.0);
        key_label.set_halign(gtk::Align::Start);
        key_label.set_valign(gtk::Align::Start);

        let desc_label = gtk::Label::new(Some(&description));
        desc_label.set_wrap(true);
        desc_label.set_xalign(0.0);
        desc_label.set_hexpand(true);
        desc_label.set_halign(gtk::Align::Fill);
        desc_label.set_valign(gtk::Align::Start);

        grid.attach(&key_label, 0, row, 1, 1);
        grid.attach(&desc_label, 1, row, 1, 1);
        row += 1;
    }
    if row == 0 {
        let none = gtk::Label::new(Some(&tr("No shortcut holds every word of the filter").to_string_lossy()));
        none.set_wrap(true);
        none.add_css_class("dim-label");
        none.set_halign(gtk::Align::Start);
        grid.attach(&none, 0, 0, 2, 1);
    }

    st.scroll.set_child(Some(&grid));
}

pub fn toggle_help_panel(app: App) {
    let Some((panel, st)) = help_panel(app) else { return };
    let a = app;
    if let Some(paned) = widget_of(a.main_paned.ptr()).and_downcast::<gtk::Paned>() {
        if a.current_ws.get() >= 0 && a.current_ws.get() < a.num_workspaces.get() {
            let cur_pos = paned.position();
            let total_w = workspace_width(app);
            if total_w > 60 && cur_pos > 0 && cur_pos < total_w {
                let ws = &app.workspaces[app.current_ws.get() as usize];
                ws.main_frac.set((cur_pos as f64 / total_w as f64).clamp(0.05, 0.95));
            }
        }
    }
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    let vis = panel.get_visible();
    if !vis {
        let handler = st.filter_changed.borrow();
        if let Some(id) = handler.as_ref() {
            st.filter.block_signal(id);
        }
        st.filter.set_text(""); // every key again
        if let Some(id) = handler.as_ref() {
            st.filter.unblock_signal(id);
        }
        drop(handler);
        fill_help_panel(app, &st); // the global mode may have changed
    }
    app_layout_hold(app);
    panel.set_visible(!vis);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    if vis {
        if widget_of(app.left_vbox.ptr()).is_none_or(|l| l.get_visible()) {
            if let Some(tree) = widget_of(app.tree_view.ptr()) {
                tree.grab_focus();
            }
        } else if widget_of(app.viewer_box.ptr()).is_some_and(|v| v.get_visible()) {
            if let Some(text) = widget_of(app.text_view.ptr()) {
                text.grab_focus();
            }
        }
    } else {
        panel.grab_focus();
    }
}

/// The filter field holds the keyboard focus
fn filter_focused(panel: &gtk::Widget, st: &HelpPanel) -> bool {
    let focus = panel.root().and_then(|r| r.focus());
    focus.is_some_and(|f| &f == st.filter.upcast_ref::<gtk::Widget>() || f.is_ancestor(&st.filter))
}

/// In the help panel, ? or Escape closes it and gives keyboard focus back to
/// the explorer panel; the search key of the global mode goes to the filter
/// field, where Escape or Enter goes back to the panel
fn on_help_key_press(app: App, keyval: gdk::Key, state: gdk::ModifierType) -> bool {
    let Some((panel, st)) = help_panel(app) else { return false };
    if filter_focused(&panel, &st) {
        if keyval == gdk::Key::Escape || keyval == gdk::Key::Return || keyval == gdk::Key::KP_Enter {
            panel.grab_focus();
            return true;
        }
        return false; // typed into the field
    }
    let action = nav_keys_lookup(nav_style(app), NAV_PREFIX_NONE, keyval.into_glib(), state.bits(), None);
    if action == SEARCH || action == SEARCH_BACKWARD {
        st.filter.grab_focus();
        st.filter.select_region(0, -1);
        return true;
    }
    if keyval == gdk::Key::question || keyval == gdk::Key::Escape {
        toggle_help_panel(app);
        return true;
    }
    games_check_help_key(app, keyval, state)
}

/// Build internal help panel toggled by '?' or the '? Help' top bar button
///
/// # Safety
/// `app` the application.
pub unsafe fn create_help_panel(_parent: *mut gtk::ffi::GtkWindow, app: App) {
    crate::gtk_glue::adopt();
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
    panel.set_widget_name("help-panel");
    panel.set_focusable(true);
    panel.set_vexpand(true);
    panel.set_hexpand(false);
    panel.set_size_request(400, -1);
    panel.set_visible(false);

    let header_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    header_box.set_widget_name("help-header");
    let title_label = gtk::Label::new(None);
    title_label.set_halign(gtk::Align::Start);
    title_label.set_hexpand(true);

    let close_btn = icon_button(c"window-close", None);
    close_btn.set_has_frame(false);
    close_btn.set_focusable(false);
    close_btn.add_css_class("help-close-btn");
    close_btn.set_tooltip_text(Some(&tr("Close Help Panel (?)").to_string_lossy()));
    // SAFETY: the application outlives its widgets
    close_btn.connect_clicked(move |_| toggle_help_panel(app));

    let title_icon = icon_label(c"input-keyboard", None);
    title_icon.set_margin_end(6);
    header_box.append(&title_icon);
    header_box.append(&title_label);
    header_box.append(&close_btn);
    panel.append(&header_box);

    let scroll = gtk::ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_hexpand(true);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);

    // Filter: only the keys whose section, key or description hold every word
    let filter = gtk::SearchEntry::new();
    filter.set_placeholder_text(Some(&tr("Filter shortcuts").to_string_lossy()));
    filter.set_tooltip_text(Some(&tr("Show only the shortcuts that hold every word (the search key of your mode: Ctrl+F, / or C-s)").to_string_lossy()));
    filter.set_margin_top(8);
    filter.set_margin_start(14);
    filter.set_margin_end(14);
    panel.append(&filter);

    let st = Rc::new(HelpPanel { scroll: scroll.clone(), title: title_label, filter: filter.clone(),
                                 filter_changed: std::cell::RefCell::new(None) });
    let weak = Rc::downgrade(&st);
    let id = filter.connect_search_changed(move |_| {
        if let Some(st) = weak.upgrade() {
            fill_help_panel(app, &st);
        }
    });
    st.filter_changed.replace(Some(id));
    set_rust_data(&panel, PANEL_KEY, st.clone());
    fill_help_panel(app, &st);
    panel.append(&scroll);

    let key_ctrl = gtk::EventControllerKey::new();
    key_ctrl.set_propagation_phase(gtk::PropagationPhase::Capture);
    key_ctrl.connect_key_pressed(move |_, keyval, _, state| {
        if on_help_key_press(app, keyval, state) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    panel.add_controller(key_ctrl);

    // The window holds the panel once it is packed (main_window.rs)
    app.help_window.set_ptr(crate::gtk_glue::to_c(panel));
}
