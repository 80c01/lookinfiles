//! Floating key-binding cheat sheet ('?' / top bar Help button)
//! (chrome/help.rs). Keep KEY_HELP in sync with README.md.
//!
//! Written on the C API of GTK, as the C was.

use crate::chrome::user_guide_search::user_guide_matches_all;
use crate::core::app_events::{app_emit, app_layout_hold, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_CHANGED,
                              APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::AppData;
use crate::explorer::nav_keys::{nav_keys_lookup, nav_style_name, SEARCH, SEARCH_BACKWARD};
use crate::games::games::games_check_help_key;
use crate::gettext::{nc, tr_static, N_};
use crate::theme::icons::{icon_button_new, icon_label_new};
use crate::widgets::panels::{app_nav_style, get_workspace_total_width};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const DOMAIN: &CStr = c"lookinfiles";
use crate::explorer::nav_keys::NAV_PREFIX_NONE;

extern "C" {
    fn g_dgettext(domain: *const c_char, msgid: *const c_char) -> *const c_char;
    fn g_dpgettext2(domain: *const c_char, context: *const c_char, msgid: *const c_char) -> *const c_char;
}

/// _() of a string marked with N_()
unsafe fn gettext_of(s: &CStr) -> *const c_char {
    g_dgettext(DOMAIN.as_ptr(), s.as_ptr())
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
    e(N_(c"Preview panel"), nc("key", c"Ctrl+Click"), N_(c"PDF of a LaTeX document: open the source at the line of that place (SyncTeX)"), 0),
    e(N_(c"Preview panel"), c"Space / p", N_(c"Play / pause active video or audio preview"), 0),
    e(N_(c"Preview panel"), c"Left / Right", N_(c"Video: seek 5 seconds back / forward (also in the explorer)"), 0),
    e(N_(c"Org-mode"), c"Tab / Shift+Tab", N_(c"In Org view: Fold/unfold heading or cycle global visibility (Overview -> Contents -> Show All)"), 0),
    e(N_(c"Preview panel"), c"Tab / Shift+Tab", N_(c"JSON, XML, TOML, YAML: fold or open the block at the cursor / cycle the level (outer members, two levels, all open)"), 0),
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
    e(N_(c"Editor: Emacs mode"), c"C-w / M-w / C-y", N_(c"Kill region (cut), kill ring save (copy), yank (paste)"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-d / M-d / C-k", N_(c"Delete char, kill word forward, kill line"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-SPC / C-@", N_(c"Set mark (select text region; twice or C-g cancels)"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-s / C-r", N_(c"Incremental search: again for next / previous (wraps), DEL undo step, C-w add word, RET stop, C-g back"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-%", N_(c"Query replace words or phrases in minibuffer"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-q", N_(c"Fill paragraph (format and wrap text to 72 columns)"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-u / M-l / M-c", N_(c"Uppercase, lowercase, capitalize word"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-/ / C-Shift-_", N_(c"Undo / Redo text changes (also C-_ / M-_)"), 0),
    e(N_(c"Editor: Emacs mode"), c"C-f / C-b / C-n / C-p", N_(c"Move cursor forward / backward / next line / previous line"), 0),
    e(N_(c"Editor: Emacs mode"), c"M-f / M-b / C-a / C-e", N_(c"Move forward / backward word, line start / line end"), 0),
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
    // Editor: Vim Mode
    e(N_(c"Editor: Vim mode"), c"[\"x][count] op motion", N_(c"Operators d c y > < = g~ gu gU g? gq with any motion or text object (dd, cc, yy... on lines)"), 0),
    e(N_(c"Editor: Vim mode"), c"h j k l w b e ge W B E", N_(c"Character, line and word motions (counts everywhere)"), 0),
    e(N_(c"Editor: Vim mode"), c"0 ^ $ g_ | f t F T ; ,", N_(c"Line positions and character finds (; , repeat)"), 0),
    e(N_(c"Editor: Vim mode"), c"gg G % { } ( ) H M L", N_(c"Document, bracket, paragraph, sentence and screen motions"), 0),
    e(N_(c"Editor: Vim mode"), c"iw aw ip ap i( a\" it ...", N_(c"Text objects: words, sentences, paragraphs, brackets ( [ { <, quotes, tags"), 0),
    e(N_(c"Editor: Vim mode"), c"i a I A o O s S C R", N_(c"Insert / Replace mode; Esc back to Normal ([count] repeats the text)"), 0),
    e(N_(c"Editor: Vim mode"), c"Insert: Ctrl+W / U / T / D", N_(c"Delete word / to line start, indent / unindent the line"), 0),
    e(N_(c"Editor: Vim mode"), c"Insert: Ctrl+R x / N / P / O", N_(c"Insert register x, complete a word, run one Normal command"), 0),
    e(N_(c"Editor: Vim mode"), c"x X D Y J gJ r ~ Ctrl+A/X", N_(c"Delete chars, delete / yank to line end, join, replace, case, add to number"), 0),
    e(N_(c"Editor: Vim mode"), c"p P gp gP / \"ap \"+p", N_(c"Put after / before; named registers a-z (A-Z append), 0-9, -, +, _"), 0),
    e(N_(c"Editor: Vim mode"), c"v V Ctrl+V gv o", N_(c"Visual char / line / block, reselect, other end; block I / A / c / $"), 0),
    e(N_(c"Editor: Vim mode"), c"u / Ctrl+R / .", N_(c"Undo / redo a whole command / repeat the last change"), 0),
    e(N_(c"Editor: Vim mode"), c"qx ... q / @x / @@", N_(c"Record a macro into register x / run it / run it again"), 0),
    e(N_(c"Editor: Vim mode"), c"ma / `a / 'a / Ctrl+O", N_(c"Set mark / jump to it (line) / back in the jump list (Tab: forward)"), 0),
    e(N_(c"Editor: Vim mode"), c"/ ? n N * # gd", N_(c"Search (Vim regex, incremental, highlighted; :noh hides), word under cursor"), 0),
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
    e(N_(c"Editor: Vim mode"), c":[range]s/pat/rep/gi", N_(c"Substitute (& \\1 \\u \\U \\r); :g/pat/cmd, :v, :&& , & repeat"), 0),
    e(N_(c"Editor: Vim mode"), c":d :y :pu :r! :m :t :j :> :normal", N_(c"Line commands on ranges (%, 'a, '<,'>, /pat/, .+1, $)"), 0),
    e(N_(c"Editor: Vim mode"), c":sort :retab :center :reg", N_(c"Sort lines (n i u !), retab, align, list registers / :marks"), 0),
    e(N_(c"Editor: Vim mode"), c":set sw=2 sts=2 et ic hls nu ar", N_(c"Options (shiftwidth, softtabstop, expandtab, ignorecase, hlsearch, number, wrap, autoread, colorcolumn...)"), 0),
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

unsafe fn data_of(panel: *mut Widget, key: &CStr) -> *mut Widget {
    gobject::g_object_get_data(panel.cast(), key.as_ptr()).cast()
}

/// Fill the cheat sheet with the keys of the global mode that match the
/// filter field (every word in the section, key or description)
unsafe fn fill_help_panel(app: *mut AppData, panel: *mut Widget) {
    let scroll = data_of(panel, c"help-scroll");
    let title_label = data_of(panel, c"help-title");
    let filter = data_of(panel, c"help-filter");
    let query = if !filter.is_null() { gtk::gtk_editable_get_text(filter.cast()) } else { c"".as_ptr() };
    let style = app_nav_style(app);
    // TRANSLATORS: %s is Notepad, Vim or Emacs
    let mode = crate::glib::g_strdup_printf(tr_static("(%s mode)"), nav_style_name(style).as_ptr());
    let title = gffi::g_markup_printf_escaped(c"<b>%s</b> %s".as_ptr(), tr_static("Keyboard Shortcuts"), mode);
    gffi::g_free(mode.cast());
    gtk::gtk_label_set_markup(title_label.cast(), title);
    gffi::g_free(title.cast());

    let grid = gtk::gtk_grid_new();
    let g: *mut gtk::GtkGrid = grid.cast();
    gtk::gtk_grid_set_row_spacing(g, 6);
    gtk::gtk_grid_set_column_spacing(g, 14);
    gtk::gtk_widget_set_margin_top(grid, 12);
    gtk::gtk_widget_set_margin_bottom(grid, 14);
    gtk::gtk_widget_set_margin_start(grid, 14);
    gtk::gtk_widget_set_margin_end(grid, 14);

    let mut current_section: Option<&CStr> = None;
    let mut row: c_int = 0;
    for entry in KEY_HELP.iter() {
        if entry.modes != 0 && (entry.modes & (1u32 << style)) == 0 {
            continue;
        }
        let key = g_dpgettext2(DOMAIN.as_ptr(), c"key".as_ptr(), entry.key.as_ptr());
        let text = gffi::g_strjoin(c" ".as_ptr(), gettext_of(entry.section), key, gettext_of(entry.description),
                                   null::<c_char>());
        let shown = user_guide_matches_all(crate::glib::cstr(text).unwrap_or_default(),
                                           crate::glib::cstr(query).unwrap_or_default());
        gffi::g_free(text.cast());
        if !shown {
            continue;
        }
        if current_section != Some(entry.section) {
            current_section = Some(entry.section);
            // Colours and fonts from the theme (.help-section, .help-key)
            let section_label = gtk::gtk_label_new(gettext_of(entry.section));
            gtk::gtk_widget_add_css_class(section_label, c"help-section".as_ptr());
            gtk::gtk_widget_set_halign(section_label, gtk::GTK_ALIGN_START);
            if row > 0 {
                gtk::gtk_widget_set_margin_top(section_label, 10);
            }
            gtk::gtk_grid_attach(g, section_label, 0, row, 2, 1);
            row += 1;
        }
        let key_label = gtk::gtk_label_new(key);
        gtk::gtk_widget_add_css_class(key_label, c"help-key".as_ptr());
        // A long key sequence wraps instead of squeezing the descriptions
        gtk::gtk_label_set_wrap(key_label.cast(), TRUE);
        gtk::gtk_label_set_max_width_chars(key_label.cast(), 18);
        gtk::gtk_label_set_xalign(key_label.cast(), 0.0);
        gtk::gtk_widget_set_halign(key_label, gtk::GTK_ALIGN_START);
        gtk::gtk_widget_set_valign(key_label, gtk::GTK_ALIGN_START);

        let desc_label = gtk::gtk_label_new(gettext_of(entry.description));
        gtk::gtk_label_set_wrap(desc_label.cast(), TRUE);
        gtk::gtk_label_set_xalign(desc_label.cast(), 0.0);
        gtk::gtk_widget_set_hexpand(desc_label, TRUE);
        gtk::gtk_widget_set_halign(desc_label, gtk::GTK_ALIGN_FILL);
        gtk::gtk_widget_set_valign(desc_label, gtk::GTK_ALIGN_START);

        gtk::gtk_grid_attach(g, key_label, 0, row, 1, 1);
        gtk::gtk_grid_attach(g, desc_label, 1, row, 1, 1);
        row += 1;
    }
    if row == 0 {
        let none = gtk::gtk_label_new(tr_static("No shortcut holds every word of the filter"));
        gtk::gtk_label_set_wrap(none.cast(), TRUE);
        gtk::gtk_widget_add_css_class(none, c"dim-label".as_ptr());
        gtk::gtk_widget_set_halign(none, gtk::GTK_ALIGN_START);
        gtk::gtk_grid_attach(g, none, 0, 0, 2, 1);
    }

    gtk::gtk_scrolled_window_set_child(scroll.cast(), grid);
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn toggle_help_panel(app: *mut AppData) {
    if app.is_null() || (*app).help_window.is_null() {
        return;
    }
    if !(*app).main_paned.is_null() && (*app).current_ws >= 0 && (*app).current_ws < (*app).num_workspaces {
        let cur_pos = gtk::gtk_paned_get_position((*app).main_paned.cast());
        let total_w = get_workspace_total_width(app);
        if total_w > 60 && cur_pos > 0 && cur_pos < total_w {
            let ws = &mut (&mut (*app).workspaces)[(*app).current_ws as usize];
            ws.main_frac = (cur_pos as f64 / total_w as f64).clamp(0.05, 0.95);
        }
    }
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    let vis = gtk::gtk_widget_get_visible((*app).help_window) != 0;
    if !vis {
        let filter = data_of((*app).help_window, c"help-filter");
        if !filter.is_null() {
            gobject::g_signal_handlers_block_matched(filter.cast(), gobject::G_SIGNAL_MATCH_DATA, 0, 0, null_mut(),
                                                     null_mut(), app.cast());
            gtk::gtk_editable_set_text(filter.cast(), c"".as_ptr()); // every key again
            gobject::g_signal_handlers_unblock_matched(filter.cast(), gobject::G_SIGNAL_MATCH_DATA, 0, 0, null_mut(),
                                                       null_mut(), app.cast());
        }
        fill_help_panel(app, (*app).help_window); // the global mode may have changed
    }
    app_layout_hold(app);
    gtk::gtk_widget_set_visible((*app).help_window, (!vis) as Gboolean);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    if vis {
        if (*app).left_vbox.is_null() || gtk::gtk_widget_get_visible((*app).left_vbox) != 0 {
            gtk::gtk_widget_grab_focus((*app).tree_view);
        } else if !(*app).viewer_box.is_null() && gtk::gtk_widget_get_visible((*app).viewer_box) != 0 {
            gtk::gtk_widget_grab_focus((*app).text_view);
        }
    } else {
        gtk::gtk_widget_grab_focus((*app).help_window);
    }
}

unsafe extern "C" fn on_help_close_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    toggle_help_panel(data.cast());
}

/// The filter field holds the keyboard focus
unsafe fn filter_focused(panel: *mut Widget) -> bool {
    let filter = data_of(panel, c"help-filter");
    let root = gtk::gtk_widget_get_root(panel);
    let focus = if !root.is_null() { gtk::gtk_root_get_focus(root) } else { null_mut() };
    !filter.is_null() && !focus.is_null() && (focus == filter || gtk::gtk_widget_is_ancestor(focus, filter) != 0)
}

unsafe extern "C" fn on_filter_changed(_entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    let app = data as *mut AppData;
    fill_help_panel(app, (*app).help_window);
}

/// In the help panel, ? or Escape closes it and gives keyboard focus back to
/// the explorer panel; the search key of the global mode goes to the filter
/// field, where Escape or Enter goes back to the panel
///
/// # Safety
/// `data` the application.
pub unsafe extern "C" fn on_help_key_press(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                           state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let app = data as *mut AppData;
    if filter_focused((*app).help_window) {
        if keyval == gdk::GDK_KEY_Escape as c_uint || keyval == gdk::GDK_KEY_Return as c_uint
            || keyval == gdk::GDK_KEY_KP_Enter as c_uint
        {
            gtk::gtk_widget_grab_focus((*app).help_window);
            return TRUE;
        }
        return FALSE; // typed into the field
    }
    let action = nav_keys_lookup(app_nav_style(app), NAV_PREFIX_NONE, keyval, state, None);
    if action == SEARCH || action == SEARCH_BACKWARD {
        let filter = data_of((*app).help_window, c"help-filter");
        gtk::gtk_widget_grab_focus(filter);
        gtk::gtk_editable_select_region(filter.cast(), 0, -1);
        return TRUE;
    }
    if keyval == gdk::GDK_KEY_question as c_uint || keyval == gdk::GDK_KEY_Escape as c_uint {
        toggle_help_panel(app);
        return TRUE;
    }
    if games_check_help_key(app, keyval, state) != 0 {
        return TRUE;
    }
    FALSE
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type SearchHandler = unsafe extern "C" fn(*mut gtk::GtkSearchEntry, *mut c_void);
type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void) -> Gboolean;

/// Build internal help panel toggled by '?' or the '? Help' top bar button
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn create_help_panel(_parent: *mut gtk::GtkWindow, app: *mut AppData) {
    let panel = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_name(panel, c"help-panel".as_ptr());
    gtk::gtk_widget_set_focusable(panel, TRUE);
    gtk::gtk_widget_set_vexpand(panel, TRUE);
    gtk::gtk_widget_set_hexpand(panel, FALSE);
    gtk::gtk_widget_set_size_request(panel, 400, -1);
    gtk::gtk_widget_set_visible(panel, FALSE);

    let header_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_widget_set_name(header_box, c"help-header".as_ptr());
    let title_label = gtk::gtk_label_new(null());
    gtk::gtk_widget_set_halign(title_label, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_hexpand(title_label, TRUE);

    let close_btn = icon_button_new(c"window-close".as_ptr(), null());
    gtk::gtk_button_set_has_frame(close_btn.cast(), FALSE);
    gtk::gtk_widget_set_focusable(close_btn, FALSE);
    gtk::gtk_widget_add_css_class(close_btn, c"help-close-btn".as_ptr());
    gtk::gtk_widget_set_tooltip_text(close_btn, tr_static("Close Help Panel (?)"));
    connect(close_btn.cast(), c"clicked", on_help_close_clicked as ClickedHandler as *const (), app.cast());

    let title_icon = icon_label_new(c"input-keyboard".as_ptr(), null());
    gtk::gtk_widget_set_margin_end(title_icon, 6);
    gtk::gtk_box_append(header_box.cast(), title_icon);
    gtk::gtk_box_append(header_box.cast(), title_label);
    gtk::gtk_box_append(header_box.cast(), close_btn);
    gtk::gtk_box_append(panel.cast(), header_box);

    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_widget_set_hexpand(scroll, TRUE);
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);

    // Filter: only the keys whose section, key or description hold every word
    let filter = gtk::gtk_search_entry_new();
    gtk::gtk_search_entry_set_placeholder_text(filter.cast(), tr_static("Filter shortcuts"));
    gtk::gtk_widget_set_tooltip_text(filter, tr_static("Show only the shortcuts that hold every word (the search key of your mode: Ctrl+F, / or C-s)"));
    gtk::gtk_widget_set_margin_top(filter, 8);
    gtk::gtk_widget_set_margin_start(filter, 14);
    gtk::gtk_widget_set_margin_end(filter, 14);
    connect(filter.cast(), c"search-changed", on_filter_changed as SearchHandler as *const (), app.cast());
    gtk::gtk_box_append(panel.cast(), filter);

    gobject::g_object_set_data(panel.cast(), c"help-scroll".as_ptr(), scroll.cast());
    gobject::g_object_set_data(panel.cast(), c"help-title".as_ptr(), title_label.cast());
    gobject::g_object_set_data(panel.cast(), c"help-filter".as_ptr(), filter.cast());
    fill_help_panel(app, panel);
    gtk::gtk_box_append(panel.cast(), scroll);

    let key_ctrl = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(key_ctrl, gtk::GTK_PHASE_CAPTURE);
    connect(key_ctrl.cast(), c"key-pressed", on_help_key_press as KeyHandler as *const (), app.cast());
    gtk::gtk_widget_add_controller(panel, key_ctrl);

    (*app).help_window = panel;
}
