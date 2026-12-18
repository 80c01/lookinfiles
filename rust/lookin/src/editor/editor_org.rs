//! Org-mode editing in editor tabs showing an Org file
//! (editor/editor_modes_private.rs): visibility cycling, structure
//! editing, TODO keywords, priorities, tags, lists, checkboxes, tables,
//! timestamps, scheduling, clocking, links and sparse trees, with the Emacs
//! Org-mode keys. The editing logic lives in org_doc / org_list / org_table
//! / org_time; this module maps keys to commands and applies their result
//! to the buffer (one undo step, folds and cursor kept).

use crate::editor::editor::editor_open_file;
use crate::editor::editor_modes::editor_tab_label_update;
use crate::editor::editor_emacs::{emacs_echo, emacs_prompt, emacs_prompt_set_completions};
use crate::editor::editor_vim::{vim_echo, vim_is_inserting};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::file_types::is_org_file;
use crate::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use crate::editor::editor_modes_private::{connect, EditorModeState, EmacsPromptFunc, OrgPrefix, EMACS_PREFIX_NONE,
                                          ORG_PREFIX_C_C, ORG_PREFIX_C_C_C_X, ORG_PREFIX_NONE, ORG_PREFIX_PRIORITY,
                                          ORG_PREFIX_SPARSE};
use crate::glib::{GDateTime, GPtrArray, Gboolean, FALSE, TRUE};
use crate::org::org_doc::{self, OrgHeading, OrgPos, OrgSwap, OrgTodoConfig};
use crate::org::org_list::{self, OrgItem};
use crate::org::org_table;
use crate::org::org_time::{self, OrgTimestamp};
use gtk4::ffi as gtk;
use gtk4::ffi::{GtkTextBuffer, GtkTextIter, GtkTextTag};
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

const FOLD_TAG: &CStr = c"org_folded";
const GLOBAL_STATE_KEY: &CStr = c"org_editor_global_fold";

use crate::org::org_doc::{ORG_FOLD_DRAWER, ORG_FOLD_HEADING, ORG_FOLD_NONE};
use crate::org::org_time::{ORG_TS_FIELD_DAY, ORG_TS_FIELD_MINUTE};

fn key(k: c_int) -> c_uint {
    k as c_uint
}

unsafe fn cbytes<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        b""
    } else {
        CStr::from_ptr(p).to_bytes()
    }
}

/// A C string of bytes, owned by GLib
unsafe fn gstrdup(b: &[u8]) -> *mut c_char {
    let p = glib::g_malloc(b.len() + 1) as *mut u8;
    std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len());
    *p.add(b.len()) = 0;
    p.cast()
}

/// Echo a message built in Rust
unsafe fn echo_bytes(tab: *mut EditorTab, msg: &[u8]) {
    let m = std::ffi::CString::new(msg.to_vec()).unwrap_or_default();
    org_echo(tab, m.as_ptr());
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn orgmode_editor_is_org(tab: *mut EditorTab) -> Gboolean {
    (!tab.is_null()
        && !(*tab).buffer.is_null()
        && ((*tab).mode == EDITOR_MODE_ORGMODE
            || ((*tab).text_mode == FALSE && !(*tab).name.is_null() && is_org_file((*tab).name) != FALSE)))
        as Gboolean
}

unsafe fn state_of(tab: *mut EditorTab) -> *mut EditorModeState {
    (*tab).mode_state.cast()
}

unsafe fn emacs_like(tab: *mut EditorTab) -> bool {
    (*tab).mode == EDITOR_MODE_EMACS || (*tab).mode == EDITOR_MODE_ORGMODE
}

unsafe fn org_echo(tab: *mut EditorTab, msg: *const c_char) {
    let st = state_of(tab);
    if (*tab).mode == EDITOR_MODE_VIM {
        vim_echo(tab, msg);
    } else if (*tab).mode == EDITOR_MODE_NOTEPAD {
        if !st.is_null() && !(*st).np_status_label.is_null() {
            gtk::gtk_label_set_text((*st).np_status_label.cast(), if msg.is_null() { c"".as_ptr() } else { msg });
        }
    } else {
        emacs_echo(tab, msg);
    }
}

unsafe fn buffer_lines(tab: *mut EditorTab) -> *mut GPtrArray {
    let mut s: GtkTextIter = std::mem::zeroed();
    let mut e: GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds((*tab).buffer, &mut s, &mut e);
    let text = gtk::gtk_text_buffer_get_text((*tab).buffer, &s, &e, TRUE);
    let lines = org_doc::org_lines_new(text);
    glib::g_free(text.cast());
    lines
}

unsafe fn cursor_pos(tab: *mut EditorTab) -> OrgPos {
    let mut it: GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    OrgPos { line: gtk::gtk_text_iter_get_line(&it), col: gtk::gtk_text_iter_get_line_offset(&it) }
}

/// The text of a line (owned by GLib)
unsafe fn line_text(tab: *mut EditorTab, line: c_int) -> *mut c_char {
    let mut s: GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_line((*tab).buffer, &mut s, line);
    let mut e = s;
    if gtk::gtk_text_iter_ends_line(&e) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut e);
    }
    gtk::gtk_text_buffer_get_text((*tab).buffer, &s, &e, TRUE)
}

unsafe fn has_selection(tab: *mut EditorTab) -> bool {
    gtk::gtk_text_buffer_get_has_selection((*tab).buffer) != FALSE
}

unsafe fn place_cursor(tab: *mut EditorTab, line: c_int, col: c_int) {
    let mut it: GtkTextIter = std::mem::zeroed();
    let count = gtk::gtk_text_buffer_get_line_count((*tab).buffer);
    let line = if line >= count { count - 1 } else { line };
    gtk::gtk_text_buffer_get_iter_at_line_offset((*tab).buffer, &mut it, line.max(0), col.max(0));
    gtk::gtk_text_buffer_place_cursor((*tab).buffer, &it);
    gtk::gtk_text_view_scroll_mark_onscreen((*tab).view.cast(), gtk::gtk_text_buffer_get_insert((*tab).buffer));
}

fn is_modifier_key(keyval: c_uint) -> bool {
    (keyval >= key(gdk::GDK_KEY_Shift_L) && keyval <= key(gdk::GDK_KEY_Hyper_R))
        || keyval == key(gdk::GDK_KEY_ISO_Level3_Shift)
        || keyval == key(gdk::GDK_KEY_ISO_Level5_Shift)
        || keyval == key(gdk::GDK_KEY_Mode_switch)
        || keyval == key(gdk::GDK_KEY_Num_Lock)
}

// ---------------------------------------------------------------------------
// Folding: an invisible tag on whole lines
// ---------------------------------------------------------------------------

unsafe fn fold_tag(b: *mut GtkTextBuffer) -> *mut GtkTextTag {
    let t = gtk::gtk_text_tag_table_lookup(gtk::gtk_text_buffer_get_tag_table(b), FOLD_TAG.as_ptr());
    if !t.is_null() {
        return t;
    }
    gtk::gtk_text_buffer_create_tag(b, FOLD_TAG.as_ptr(), c"invisible".as_ptr(), TRUE, null::<c_char>())
}

unsafe fn line_start_iter(b: *mut GtkTextBuffer, line: c_int, it: *mut GtkTextIter) {
    if line >= gtk::gtk_text_buffer_get_line_count(b) {
        gtk::gtk_text_buffer_get_end_iter(b, it);
    } else {
        gtk::gtk_text_buffer_get_iter_at_line(b, it, line);
    }
}

/// Hide or show lines [from, to)
unsafe fn set_lines_hidden(tab: *mut EditorTab, from: c_int, to: c_int, hide: bool) {
    if to <= from {
        return;
    }
    let mut s: GtkTextIter = std::mem::zeroed();
    let mut e: GtkTextIter = std::mem::zeroed();
    line_start_iter((*tab).buffer, from, &mut s);
    line_start_iter((*tab).buffer, to, &mut e);
    if hide {
        gtk::gtk_text_buffer_apply_tag((*tab).buffer, fold_tag((*tab).buffer), &s, &e);
    } else {
        gtk::gtk_text_buffer_remove_tag((*tab).buffer, fold_tag((*tab).buffer), &s, &e);
    }
}

unsafe fn line_hidden(tab: *mut EditorTab, line: c_int) -> bool {
    if line < 0 || line >= gtk::gtk_text_buffer_get_line_count((*tab).buffer) {
        return false;
    }
    let mut it: GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_line((*tab).buffer, &mut it, line);
    gtk::gtk_text_iter_has_tag(&it, fold_tag((*tab).buffer)) != FALSE
}

unsafe fn show_all(tab: *mut EditorTab) {
    let mut s: GtkTextIter = std::mem::zeroed();
    let mut e: GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds((*tab).buffer, &mut s, &mut e);
    gtk::gtk_text_buffer_remove_tag((*tab).buffer, fold_tag((*tab).buffer), &s, &e);
}

/// Set the "revealing" flag of the tab's mode state (no state: nothing)
unsafe fn set_revealing(tab: *mut EditorTab, on: bool) {
    let st = state_of(tab);
    if !st.is_null() {
        (*st).org_revealing = on as Gboolean;
    }
}

/// Folding hid the cursor: move it to the visible line above
unsafe fn fix_cursor(tab: *mut EditorTab) {
    let pos = cursor_pos(tab);
    if !line_hidden(tab, pos.line) {
        return;
    }
    let mut line = pos.line;
    while line > 0 && line_hidden(tab, line) {
        line -= 1;
    }
    set_revealing(tab, true);
    place_cursor(tab, line, 0);
    set_revealing(tab, false);
}

/// Show the entry under the cursor and the headings above it (org-reveal)
unsafe fn reveal_cursor(tab: *mut EditorTab) {
    let pos = cursor_pos(tab);
    if !line_hidden(tab, pos.line) {
        return;
    }
    let lines = buffer_lines(tab);
    let h = org_doc::org_heading_at(lines, pos.line);
    if h < 0 {
        set_lines_hidden(tab, pos.line, pos.line + 1, false);
    } else {
        set_lines_hidden(tab, h, org_doc::org_entry_end(lines, h).max(pos.line + 1), false);
        let mut p = org_doc::org_heading_parent(lines, h);
        while p >= 0 {
            set_lines_hidden(tab, p, p + 1, false);
            p = org_doc::org_heading_parent(lines, p);
        }
    }
    crate::glib::g_ptr_array_unref(lines);
}

unsafe extern "C" fn on_org_cursor_moved(_obj: *mut c_void, _pspec: *mut c_void, data: *mut c_void) {
    let tab: *mut EditorTab = data.cast();
    let st = state_of(tab);
    if st.is_null() || (*st).org_revealing != FALSE || orgmode_editor_is_org(tab) == FALSE {
        return;
    }
    let t = gtk::gtk_text_tag_table_lookup(gtk::gtk_text_buffer_get_tag_table((*tab).buffer), FOLD_TAG.as_ptr());
    if t.is_null() {
        return;
    }
    let mut it: GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    if gtk::gtk_text_iter_has_tag(&it, t) == FALSE {
        return;
    }
    (*st).org_revealing = TRUE;
    reveal_cursor(tab);
    (*st).org_revealing = FALSE;
}

/// # Safety
/// `tab` is an editor tab with a buffer.
pub unsafe extern "C" fn orgmode_editor_init(tab: *mut EditorTab) {
    connect((*tab).buffer.cast(), c"notify::cursor-position", on_org_cursor_moved as *const (), tab.cast(), 0);
    orgmode_editor_reset_visibility(tab);
}

/// # Safety
/// `tab` is an editor tab with a buffer.
pub unsafe extern "C" fn orgmode_editor_reset_visibility(tab: *mut EditorTab) {
    if orgmode_editor_is_org(tab) == FALSE {
        show_all(tab); // text-mode: nothing stays hidden
        return;
    }
    // Like Emacs: the file opens folded unless #+STARTUP says otherwise
    let lines = buffer_lines(tab);
    set_global_visibility(tab, lines, org_doc::org_startup_visibility(lines));
    fix_cursor(tab);
    crate::glib::g_ptr_array_unref(lines);
}

/// TAB on a heading (FOLDED -> CHILDREN -> SUBTREE), a drawer or a block
unsafe fn cycle_at(tab: *mut EditorTab, lines: *mut GPtrArray, line: c_int) -> bool {
    let mut last = line;
    let kind = org_doc::org_fold_kind(lines, line, &mut last);
    if kind == ORG_FOLD_NONE {
        return false;
    }
    if last <= line {
        org_echo(tab, c"EMPTY ENTRY".as_ptr());
        return true;
    }
    let end = last + 1;
    if kind != ORG_FOLD_HEADING {
        let folded = line_hidden(tab, line + 1);
        set_lines_hidden(tab, line + 1, end, !folded);
        org_echo(tab, if folded { c"Shown" } else { c"Folded" }.as_ptr());
    } else if line_hidden(tab, line + 1) {
        set_lines_hidden(tab, line + 1, end, false);
        let mut children = false;
        for j in line + 1..end {
            let mut dl: c_int = 0;
            if j < org_doc::org_entry_end(lines, line) && org_doc::org_fold_kind(lines, j, &mut dl) == ORG_FOLD_DRAWER {
                set_lines_hidden(tab, j + 1, dl + 1, true);
            }
            if org_doc::org_heading_level(org_doc::org_line(lines, j)) == 0 || org_doc::org_heading_parent(lines, j) != line {
                continue;
            }
            children = true;
            set_lines_hidden(tab, j + 1, org_doc::org_subtree_end(lines, j), true);
        }
        org_echo(tab, if children { c"CHILDREN" } else { c"SUBTREE (NO CHILDREN)" }.as_ptr());
    } else {
        let mut any_hidden = false;
        let mut j = line + 2;
        while j < end && !any_hidden {
            any_hidden = line_hidden(tab, j);
            j += 1;
        }
        set_lines_hidden(tab, line + 1, end, !any_hidden);
        org_echo(tab, if any_hidden { c"SUBTREE" } else { c"FOLDED" }.as_ptr());
    }
    fix_cursor(tab);
    true
}

/// Global visibility: 0 SHOW ALL, 1 OVERVIEW, 2 CONTENTS (OrgStartupVisibility)
unsafe fn set_global_visibility(tab: *mut EditorTab, lines: *mut GPtrArray, state: c_int) {
    gobject::g_object_set_data((*tab).buffer.cast(), GLOBAL_STATE_KEY.as_ptr(), state as isize as *mut c_void);
    show_all(tab);
    let n = (*lines).len as c_int;
    let mut i = 0;
    while state != 0 && i < n {
        let level = org_doc::org_heading_level(org_doc::org_line(lines, i));
        if level != 0 {
            if state == 1 && level == 1 {
                set_lines_hidden(tab, i + 1, org_doc::org_subtree_end(lines, i), true);
            }
            if state == 2 {
                set_lines_hidden(tab, i + 1, org_doc::org_entry_end(lines, i), true);
            }
        }
        i += 1;
    }
}

unsafe fn global_state(tab: *mut EditorTab) -> c_int {
    gobject::g_object_get_data((*tab).buffer.cast(), GLOBAL_STATE_KEY.as_ptr()) as isize as c_int
}

/// Shift+TAB: OVERVIEW -> CONTENTS -> SHOW ALL
unsafe fn global_cycle(tab: *mut EditorTab) {
    let state = (global_state(tab) + 1) % 3;
    let lines = buffer_lines(tab);
    set_global_visibility(tab, lines, state);
    const NAMES: [&CStr; 3] = [c"SHOW ALL", c"OVERVIEW", c"CONTENTS"];
    org_echo(tab, NAMES[state as usize].as_ptr());
    fix_cursor(tab);
    crate::glib::g_ptr_array_unref(lines);
}

// ---------------------------------------------------------------------------
// Running a command on the buffer lines
// ---------------------------------------------------------------------------

type TableFn = fn(&mut org_doc::Lines, &mut OrgPos) -> bool;
type TableDirFn = fn(&mut org_doc::Lines, &mut OrgPos, c_int, &mut Option<Vec<u8>>) -> bool;

struct OrgArgs {
    cfg: *mut OrgTodoConfig,
    now: *mut GDateTime,
    h: c_int,              // heading at or above the cursor, -1 if none
    arg: c_int,            // direction, flags
    ch: u8,                // priority letter, flag
    text: *const c_char,   // tags, keyword, inserted text
    text2: *const c_char,
    swap: OrgSwap,         // blocks a move swapped
    swapped: bool,
    table_fn: Option<TableFn>,
    table_dir_fn: Option<TableDirFn>,
}

impl OrgArgs {
    fn new() -> OrgArgs {
        OrgArgs {
            cfg: null_mut(),
            now: null_mut(),
            h: 0,
            arg: 0,
            ch: 0,
            text: null(),
            text2: null(),
            swap: OrgSwap { start: 0, mid: 0, end: 0 },
            swapped: false,
            table_fn: None,
            table_dir_fn: None,
        }
    }
}

type OrgCmd = unsafe fn(*mut GPtrArray, *mut OrgPos, &mut OrgArgs, *mut *mut c_char) -> bool;

/// Replace the bytes that differ between a and c, a starting at char offset base
unsafe fn replace_diff(b: *mut GtkTextBuffer, base: c_int, ap: *const c_char, cp: *const c_char) {
    let a = cbytes(ap);
    let c = cbytes(cp);
    let (la, lc) = (a.len(), c.len());
    let at = |s: &[u8], i: usize| -> u8 { s.get(i).copied().unwrap_or(0) };
    let mut p = 0usize;
    while p < la && p < lc && a[p] == c[p] {
        p += 1;
    }
    while p > 0 && ((at(a, p) & 0xC0) == 0x80 || (at(c, p) & 0xC0) == 0x80) {
        p -= 1;
    }
    let mut s = 0usize;
    while s < la - p && s < lc - p && a[la - 1 - s] == c[lc - 1 - s] {
        s += 1;
    }
    while s > 0 && ((s < la && (a[la - s] & 0xC0) == 0x80) || (s < lc && (c[lc - s] & 0xC0) == 0x80)) {
        s -= 1;
    }
    let mut is: GtkTextIter = std::mem::zeroed();
    let mut ie: GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_offset(b, &mut is, base + glib::g_utf8_pointer_to_offset(ap, ap.add(p)) as c_int);
    gtk::gtk_text_buffer_get_iter_at_offset(b, &mut ie,
                                            base + glib::g_utf8_pointer_to_offset(ap, ap.add(la - s)) as c_int);
    if gtk::gtk_text_iter_equal(&is, &ie) == FALSE {
        gtk::gtk_text_buffer_delete(b, &mut is, &mut ie);
    }
    if lc - s > p {
        gtk::gtk_text_buffer_insert(b, &mut is, cp.add(p), (lc - s - p) as c_int);
    }
}

/// Write the new lines over the old ones, touching only what changed, so
/// that folds and marks elsewhere stay
unsafe fn apply_lines(tab: *mut EditorTab, old: *mut GPtrArray, nw: *mut GPtrArray) {
    let b = (*tab).buffer;
    if (*old).len == (*nw).len {
        let mut i = (*old).len as c_int - 1;
        while i >= 0 {
            let a = org_doc::org_line(old, i);
            let c = org_doc::org_line(nw, i);
            if cbytes(a) != cbytes(c) {
                let mut it: GtkTextIter = std::mem::zeroed();
                gtk::gtk_text_buffer_get_iter_at_line(b, &mut it, i);
                replace_diff(b, gtk::gtk_text_iter_get_offset(&it), a, c);
            }
            i -= 1;
        }
        return;
    }
    let ta = org_doc::org_lines_join(old);
    let tc = org_doc::org_lines_join(nw);
    replace_diff(b, 0, ta, tc);
    glib::g_free(ta.cast());
    glib::g_free(tc.cast());
}

unsafe fn lines_copy(lines: *mut GPtrArray) -> *mut GPtrArray {
    let c = crate::glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
    for i in 0..(*lines).len as usize {
        crate::glib::g_ptr_array_add(c, glib::g_strdup(*(*lines).pdata.add(i) as *const c_char).cast());
    }
    c
}

/// Run cmd on the buffer. remap: the command may swap blocks of lines
/// (moves): their folds travel with them.
unsafe fn org_run(tab: *mut EditorTab, cmd: OrgCmd, args: Option<OrgArgs>, remap: bool) -> bool {
    let lines = buffer_lines(tab);
    let orig = lines_copy(lines);
    let mut pos = cursor_pos(tab);
    let mut local = args.unwrap_or_else(OrgArgs::new);
    local.cfg = org_doc::org_todo_config_new(lines);
    local.now = crate::test_hooks::g_date_time_new_now_local().cast();
    local.h = org_doc::org_heading_at(lines, pos.line);

    let hidden: Vec<bool> = if remap { (0..(*lines).len as c_int).map(|i| line_hidden(tab, i)).collect() } else { Vec::new() };

    let mut msg: *mut c_char = null_mut();
    let ok = cmd(lines, &mut pos, &mut local, &mut msg);
    if ok {
        set_revealing(tab, true);
        gtk::gtk_text_buffer_begin_user_action((*tab).buffer);
        apply_lines(tab, orig, lines);
        gtk::gtk_text_buffer_end_user_action((*tab).buffer);
        if remap && local.swapped {
            let sw = &local.swap;
            let first = sw.end - sw.mid;
            for j in sw.start..sw.end {
                let src = if j < sw.start + first { sw.mid + (j - sw.start) } else { sw.start + (j - sw.start - first) };
                set_lines_hidden(tab, j, j + 1, hidden.get(src as usize).copied().unwrap_or(false));
            }
        }
        place_cursor(tab, pos.line, pos.col);
        set_revealing(tab, false);
        reveal_cursor(tab);
        editor_tab_label_update(tab);
    }
    if !msg.is_null() {
        org_echo(tab, msg);
    }
    glib::g_free(msg.cast());
    org_doc::org_todo_config_free(local.cfg);
    crate::glib::g_date_time_unref(local.now);
    crate::glib::g_ptr_array_unref(orig);
    crate::glib::g_ptr_array_unref(lines);
    ok
}

// ---- Commands (OrgCmd) ----

unsafe fn need_heading(a: &OrgArgs, msg: *mut *mut c_char) -> bool {
    if a.h >= 0 {
        return true;
    }
    *msg = glib::g_strdup(c"Before first heading".as_ptr());
    false
}

/// The lines of a lines array, for the safe Org modules
unsafe fn lines_of(l: *mut GPtrArray) -> org_doc::Lines {
    (0..(*l).len as usize).map(|i| cbytes(*(*l).pdata.add(i) as *const c_char).to_vec()).collect()
}

/// lines written back into l (only the lines that changed are replaced)
unsafe fn lines_store(l: *mut GPtrArray, lines: &org_doc::Lines) {
    let n = (*l).len as usize;
    for (i, line) in lines.iter().enumerate() {
        if i >= n {
            crate::glib::g_ptr_array_add(l, gstrdup(line).cast());
        } else if cbytes(*(*l).pdata.add(i) as *const c_char) != line.as_slice() {
            replace_line(l, i as c_int, line);
        }
    }
    if lines.len() < n {
        // the array frees the lines removed
        glib::g_ptr_array_set_size(l.cast(), lines.len() as c_int);
    }
}

/// A safe Org command run on the lines of l
unsafe fn on_lines<R>(l: *mut GPtrArray, f: impl FnOnce(&mut org_doc::Lines) -> R) -> R {
    let mut lines = lines_of(l);
    let r = f(&mut lines);
    lines_store(l, &lines);
    r
}

/// A message of a safe Org command into msg (NULL: dropped)
unsafe fn give_msg(msg: *mut *mut c_char, m: Option<Vec<u8>>) {
    if let Some(m) = m {
        if !msg.is_null() {
            *msg = gstrdup(&m);
        }
    }
}

fn list_pos(p: *mut OrgPos) -> *mut org_list::OrgPos {
    p.cast()
}

unsafe fn cmd_promote(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, msg: *mut *mut c_char) -> bool {
    org_doc::org_promote(l, p, a.arg, (a.ch != 0) as Gboolean, msg) != FALSE
}
unsafe fn cmd_move_subtree(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, msg: *mut *mut c_char) -> bool {
    a.swapped = org_doc::org_move_subtree(l, p, a.arg, &mut a.swap, msg) != FALSE;
    a.swapped
}
unsafe fn cmd_insert_heading(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, _msg: *mut *mut c_char) -> bool {
    org_doc::org_insert_heading(l, p, a.cfg, (a.arg & 1 != 0) as Gboolean, (a.arg & 2 != 0) as Gboolean) != FALSE
}
unsafe fn cmd_toggle_heading(l: *mut GPtrArray, p: *mut OrgPos, _a: &mut OrgArgs, _msg: *mut *mut c_char) -> bool {
    org_doc::org_toggle_heading(l, p) != FALSE
}
unsafe fn cmd_todo(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, msg: *mut *mut c_char) -> bool {
    need_heading(a, msg) && org_doc::org_todo_cycle(l, p, a.h, a.cfg, a.arg, a.now, msg) != FALSE
}
unsafe fn cmd_priority(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, msg: *mut *mut c_char) -> bool {
    need_heading(a, msg) && org_doc::org_priority(l, p, a.h, a.cfg, a.arg, a.ch as c_char) != FALSE
}
unsafe fn cmd_tags(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, msg: *mut *mut c_char) -> bool {
    need_heading(a, msg) && org_doc::org_set_tags(l, p, a.h, a.cfg, a.text) != FALSE
}
unsafe fn cmd_planning(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, msg: *mut *mut c_char) -> bool {
    need_heading(a, msg) && org_doc::org_set_planning(l, p, a.h, a.text, a.text2) != FALSE
}
unsafe fn cmd_clock_in(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, msg: *mut *mut c_char) -> bool {
    need_heading(a, msg) && org_doc::org_clock_in(l, p, a.h, a.now, msg) != FALSE
}
unsafe fn cmd_clock_out(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, msg: *mut *mut c_char) -> bool {
    org_doc::org_clock_out(l, p, a.now, msg) != FALSE
}
unsafe fn cmd_stats(l: *mut GPtrArray, _p: *mut OrgPos, a: &mut OrgArgs, msg: *mut *mut c_char) -> bool {
    let changed = org_list::org_update_statistics(l, a.cfg.cast()) != FALSE;
    *msg = glib::g_strdup(if changed { c"Statistics cookies updated" } else { c"Statistics cookies are up to date" }
        .as_ptr());
    changed
}
unsafe fn cmd_insert_item(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, _msg: *mut *mut c_char) -> bool {
    org_list::org_insert_item(l, list_pos(p), (a.arg != 0) as Gboolean) != FALSE
}
unsafe fn cmd_indent_item(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, msg: *mut *mut c_char) -> bool {
    org_list::org_indent_item(l, list_pos(p), a.arg, msg) != FALSE
}
unsafe fn cmd_move_item(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, msg: *mut *mut c_char) -> bool {
    a.swapped = org_list::org_move_item(l, list_pos(p), a.arg, (&mut a.swap as *mut OrgSwap).cast(), msg) != FALSE;
    a.swapped
}
unsafe fn cmd_bullet(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, _msg: *mut *mut c_char) -> bool {
    org_list::org_cycle_bullet(l, list_pos(p), a.arg) != FALSE
}
unsafe fn cmd_ctrl_c_minus(l: *mut GPtrArray, p: *mut OrgPos, _a: &mut OrgArgs, _msg: *mut *mut c_char) -> bool {
    if org_table::org_table_is_line(cbytes(org_doc::org_line(l, (*p).line))) {
        return on_lines(l, |lines| org_table::org_table_insert_hline(lines, &mut *p));
    }
    org_list::org_ctrl_c_minus(l, list_pos(p)) != FALSE
}
unsafe fn cmd_checkbox(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, msg: *mut *mut c_char) -> bool {
    if org_list::org_toggle_checkbox(l, list_pos(p), msg) == FALSE {
        return false;
    }
    org_list::org_update_statistics(l, a.cfg.cast());
    true
}
unsafe fn cmd_template(l: *mut GPtrArray, p: *mut OrgPos, _a: &mut OrgArgs, _msg: *mut *mut c_char) -> bool {
    org_doc::org_expand_template(l, p) != FALSE
}
unsafe fn cmd_table(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, _msg: *mut *mut c_char) -> bool {
    match a.table_fn {
        Some(f) => on_lines(l, |lines| f(lines, &mut *p)),
        None => false,
    }
}
unsafe fn cmd_table_dir(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, msg: *mut *mut c_char) -> bool {
    match a.table_dir_fn {
        Some(f) => {
            let mut m = None;
            let r = on_lines(l, |lines| f(lines, &mut *p, a.arg, &mut m));
            give_msg(msg, m);
            r
        }
        None => false,
    }
}

unsafe fn run_table(tab: *mut EditorTab, f: TableFn) -> bool {
    let mut a = OrgArgs::new();
    a.table_fn = Some(f);
    org_run(tab, cmd_table, Some(a), false)
}

unsafe fn run_table_dir(tab: *mut EditorTab, f: TableDirFn, dir: c_int) -> bool {
    let mut a = OrgArgs::new();
    a.table_dir_fn = Some(f);
    a.arg = dir;
    org_run(tab, cmd_table_dir, Some(a), false)
}

/// Line i of lines replaced by text (bytes)
unsafe fn replace_line(l: *mut GPtrArray, i: c_int, text: &[u8]) {
    let slot = (*l).pdata.add(i as usize);
    glib::g_free(*slot);
    *slot = gstrdup(text).cast();
}

/// Shift the timestamp under the cursor: ch 'd' moves the day, else the
/// field under the cursor
unsafe fn cmd_timestamp_shift(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, _msg: *mut *mut c_char) -> bool {
    let line = org_doc::org_line(l, (*p).line);
    let b = org_doc::org_col_to_byte(line, (*p).col);
    let Some((s, e, mut ts)) = org_time::org_timestamp_find(cbytes(line), b) else {
        return false;
    };
    let f = if a.ch == b'd' { ORG_TS_FIELD_DAY } else { org_time::org_timestamp_field_at(&ts, b - s) };
    org_time::org_timestamp_add(&mut ts, f, if f == ORG_TS_FIELD_MINUTE { 5 * a.arg } else { a.arg });
    let t = org_time::org_timestamp_format(&ts);
    let lb = cbytes(line);
    let nl = [&lb[..s as usize], &t, &lb[e as usize..]].concat();
    replace_line(l, (*p).line, &nl);
    true
}

/// Insert text at the cursor; ch 't': replace the timestamp under the cursor
unsafe fn cmd_insert_text(l: *mut GPtrArray, p: *mut OrgPos, a: &mut OrgArgs, _msg: *mut *mut c_char) -> bool {
    let line = org_doc::org_line(l, (*p).line);
    let b = org_doc::org_col_to_byte(line, (*p).col);
    let (mut s, mut e) = (b, b);
    if a.ch == b't' {
        if let Some((ts_s, ts_e, _)) = org_time::org_timestamp_find(cbytes(line), b) {
            (s, e) = (ts_s, ts_e);
        }
    }
    let lb = cbytes(line);
    let text = cbytes(a.text);
    let nl = [&lb[..s as usize], text, &lb[e as usize..]].concat();
    let nlp = gstrdup(&nl);
    (*p).col = org_doc::org_byte_to_col(nlp, s + text.len() as c_int);
    let slot = (*l).pdata.add((*p).line as usize);
    glib::g_free(*slot);
    *slot = nlp.cast();
    true
}

// ---------------------------------------------------------------------------
// Prompts (Emacs minibuffer)
// ---------------------------------------------------------------------------

unsafe fn can_prompt(tab: *mut EditorTab) -> bool {
    if emacs_like(tab) {
        return true;
    }
    org_echo(tab, c"This Org command asks a question: use the Emacs or Org-mode editor mode".as_ptr());
    false
}

fn prompt_cb(f: unsafe extern "C" fn(*mut EditorTab, *const c_char, *mut c_char)) -> EmacsPromptFunc {
    Some(f)
}

/// data: "SCHEDULED", "DEADLINE", "<" (active timestamp) or "[" (inactive)
unsafe extern "C" fn on_date_answer(tab: *mut EditorTab, text: *const c_char, data: *mut c_char) {
    // A leading '@' asks for the time of day too (C-u C-c . / C-u C-c !)
    let mut data = data;
    let with_time = *data == b'@' as c_char;
    if with_time {
        data = data.add(1);
    }
    let planning = *data != b'<' as c_char && *data != b'[' as c_char;
    let mut a = OrgArgs::new();
    if planning
        && (glib::g_ascii_strcasecmp(text, c"none".as_ptr()) == 0 || glib::g_ascii_strcasecmp(text, c"remove".as_ptr()) == 0)
    {
        a.text = data;
        a.text2 = null();
        if org_run(tab, cmd_planning, Some(a), false) {
            echo_bytes(tab, &[cbytes(data), b" removed"].concat());
        }
        return;
    }
    let mut ts = OrgTimestamp::default();
    ts.active = (*data != b'[' as c_char) as Gboolean;
    let now: *mut glib::GDateTime = crate::test_hooks::g_date_time_new_now_local().cast();
    let ok = org_time::org_timestamp_read(Some(cbytes(text)),
                                          &gtk4::glib::translate::from_glib_none(now.cast::<gtk4::glib::ffi::GDateTime>()),
                                          &mut ts);
    if ok && with_time && ts.has_time == FALSE {
        ts.has_time = TRUE;
        ts.hour = glib::g_date_time_get_hour(now);
        ts.minute = glib::g_date_time_get_minute(now);
    }
    glib::g_date_time_unref(now);
    if !ok {
        echo_bytes(tab, &[b"Cannot read the date \"", cbytes(text), b"\""].concat());
        return;
    }
    let t = crate::glib::cstring(&org_time::org_timestamp_format(&ts));
    if planning {
        a.text = data;
        a.text2 = t.as_ptr();
        if org_run(tab, cmd_planning, Some(a), false) {
            echo_bytes(tab, &[cbytes(data), b" ", t.as_bytes()].concat());
        }
    } else {
        a.text = t.as_ptr();
        a.ch = b't';
        org_run(tab, cmd_insert_text, Some(a), false);
    }
}

unsafe fn prompt_date(tab: *mut EditorTab, what: &CStr) {
    if !can_prompt(tab) {
        return;
    }
    let w = what.to_bytes();
    let mut with_time = false;
    let prompt: Vec<u8> = if w[0] == b'<' || w[0] == b'[' {
        let st = state_of(tab);
        with_time = !st.is_null() && (*st).emacs_universal_arg != FALSE;
        if with_time {
            b"Date and time (now, +3, +2w, mon, 2026-11-02 10:00): ".to_vec()
        } else {
            b"Date (today, +3, +2w, mon, 2026-11-02 10:00): ".to_vec()
        }
    } else {
        let mut low = w.to_ascii_lowercase();
        low[0] = low[0].to_ascii_uppercase();
        [&low[..], b" (today, +3, +2w, mon, 2026-11-02 10:00, none): "].concat()
    };
    let prompt = std::ffi::CString::new(prompt).unwrap_or_default();
    let data = gstrdup(&[if with_time { &b"@"[..] } else { &b""[..] }, w].concat());
    emacs_prompt(tab, prompt.as_ptr(), c"".as_ptr(), prompt_cb(on_date_answer), data);
}

unsafe extern "C" fn on_tags_answer(tab: *mut EditorTab, text: *const c_char, _data: *mut c_char) {
    let mut a = OrgArgs::new();
    a.text = text;
    org_run(tab, cmd_tags, Some(a), false);
}

unsafe fn prompt_tags(tab: *mut EditorTab) {
    if !can_prompt(tab) {
        return;
    }
    let lines = buffer_lines(tab);
    let h = org_doc::org_heading_at(lines, cursor_pos(tab).line);
    if h < 0 {
        org_echo(tab, c"Before first heading".as_ptr());
        crate::glib::g_ptr_array_unref(lines);
        return;
    }
    let cfg = org_doc::org_todo_config_new(lines);
    let tags = org_doc::org_get_tags(lines, h, cfg);
    let initial = if tags.is_null() {
        glib::g_strdup(c"".as_ptr())
    } else {
        let t = cbytes(tags);
        gstrdup(if t.len() >= 2 { &t[1..t.len() - 1] } else { b"" })
    };
    emacs_prompt(tab, c"Tags (a:b or a b): ".as_ptr(), initial, prompt_cb(on_tags_answer), null_mut());
    emacs_prompt_set_completions(tab, org_doc::org_collect_tags(lines, cfg).cast(), TRUE);
    glib::g_free(initial.cast());
    glib::g_free(tags.cast());
    org_doc::org_todo_config_free(cfg);
    crate::glib::g_ptr_array_unref(lines);
}

unsafe extern "C" fn on_link_desc_answer(tab: *mut EditorTab, text: *const c_char, target: *mut c_char) {
    let link = org_doc::org_link_format(target, text);
    let mut a = OrgArgs::new();
    a.text = link;
    org_run(tab, cmd_insert_text, Some(a), false);
    glib::g_free(link.cast());
}

unsafe extern "C" fn on_link_answer(tab: *mut EditorTab, text: *const c_char, _data: *mut c_char) {
    let target = glib::g_strchomp(glib::g_strchug(glib::g_strdup(text)));
    if *target == 0 {
        glib::g_free(target.cast());
        org_echo(tab, c"No link inserted".as_ptr());
        return;
    }
    emacs_prompt(tab, c"Description: ".as_ptr(), c"".as_ptr(), prompt_cb(on_link_desc_answer), target);
}

unsafe fn prompt_link(tab: *mut EditorTab) {
    if !can_prompt(tab) {
        return;
    }
    emacs_prompt(tab, c"Link (URL, file:path, *Heading): ".as_ptr(), c"".as_ptr(), prompt_cb(on_link_answer), null_mut());
    // Tab completes internal links to the headings of the file
    let lines = buffer_lines(tab);
    let cfg = org_doc::org_todo_config_new(lines);
    let targets = crate::glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
    for i in 0..(*lines).len as c_int {
        let mut h: OrgHeading = std::mem::zeroed();
        if org_doc::org_heading_parse(org_doc::org_line(lines, i), cfg, &mut h) == FALSE {
            continue;
        }
        if !h.title.is_null() && *h.title != 0 {
            crate::glib::g_ptr_array_add(targets, gstrdup(&[b"*", cbytes(h.title)].concat()).cast());
        }
        org_doc::org_heading_clear(&mut h);
    }
    emacs_prompt_set_completions(tab, targets.cast(), FALSE);
    org_doc::org_todo_config_free(cfg);
    crate::glib::g_ptr_array_unref(lines);
}

// ---------------------------------------------------------------------------
// Links, navigation, sparse trees
// ---------------------------------------------------------------------------

unsafe fn goto_line(tab: *mut EditorTab, line: c_int) {
    place_cursor(tab, line, 0); // the cursor handler reveals it
}

unsafe fn launch_uri(app: *mut AppData, uri: *const c_char) {
    let launcher = gtk::gtk_uri_launcher_new(uri);
    crate::test_hooks::gtk_uri_launcher_launch(launcher.cast(), (*app).window.cast(), null_mut(), null_mut(), null_mut());
    gobject::g_object_unref(launcher.cast());
}

unsafe fn open_link(tab: *mut EditorTab) {
    let pos = cursor_pos(tab);
    let l = line_text(tab, pos.line);
    let target = org_doc::org_link_at(l, org_doc::org_col_to_byte(l, pos.col));
    glib::g_free(l.cast());
    if target.is_null() {
        org_echo(tab, c"No link under the cursor".as_ptr());
        return;
    }
    let app = (*tab).app;
    let tb = cbytes(target);
    if !glib::g_strstr_len(target, -1, c"://".as_ptr()).is_null() || tb.starts_with(b"mailto:") {
        launch_uri(app, target);
        org_echo(tab, target);
        glib::g_free(target.cast());
        return;
    }
    let is_file = tb.starts_with(b"file:")
        || tb.first() == Some(&b'/')
        || tb.starts_with(b"./")
        || tb.starts_with(b"../")
        || tb.starts_with(b"~/");
    if !is_file {
        let lines = buffer_lines(tab);
        let cfg = org_doc::org_todo_config_new(lines);
        let line = org_doc::org_link_find_internal(lines, cfg, target);
        org_doc::org_todo_config_free(cfg);
        crate::glib::g_ptr_array_unref(lines);
        if line >= 0 {
            goto_line(tab, line);
            glib::g_free(target.cast());
            return;
        }
    }
    let mut path: Vec<u8> = if tb.starts_with(b"file:") { tb[5..].to_vec() } else { tb.to_vec() };
    if let Some(i) = path.windows(2).position(|w| w == b"::") {
        path.truncate(i);
    }
    let mut path = gstrdup(&path);
    if cbytes(path).starts_with(b"~/") {
        let p = glib::g_build_filename(glib::g_get_home_dir(), path.add(2), null::<c_char>());
        glib::g_free(path.cast());
        path = p;
    } else if glib::g_path_is_absolute(path) == FALSE && !(*tab).path.is_null() {
        let dir = glib::g_path_get_dirname((*tab).path);
        let p = glib::g_build_filename(dir, path, null::<c_char>());
        glib::g_free(dir.cast());
        glib::g_free(path.cast());
        path = p;
    }
    if glib::g_file_test(path, glib::G_FILE_TEST_IS_REGULAR) != FALSE {
        let ctype = gtk4::gio::ffi::g_content_type_guess(path, null(), 0, null_mut());
        let text = gtk4::gio::ffi::g_content_type_is_a(ctype, c"text/plain".as_ptr()) != FALSE
            || is_org_file(path) != FALSE;
        glib::g_free(ctype.cast());
        if text {
            let base = glib::g_path_get_basename(path);
            editor_open_file(app, base, path);
            glib::g_free(base.cast());
        } else {
            let uri = glib::g_filename_to_uri(path, null(), null_mut());
            launch_uri(app, uri);
            glib::g_free(uri.cast());
        }
    } else if glib::g_file_test(path, glib::G_FILE_TEST_IS_DIR) != FALSE {
        let uri = glib::g_filename_to_uri(path, null(), null_mut());
        launch_uri(app, uri);
        glib::g_free(uri.cast());
    } else {
        echo_bytes(tab, &[b"No match for link \"", cbytes(target), b"\""].concat());
    }
    glib::g_free(path.cast());
    glib::g_free(target.cast());
}

#[derive(Clone, Copy, PartialEq)]
enum OrgNav {
    Next,
    Prev,
    Forward,
    Backward,
    Up,
}

unsafe fn navigate(tab: *mut EditorTab, nav: OrgNav) {
    let lines = buffer_lines(tab);
    let line = cursor_pos(tab).line;
    let target = match nav {
        OrgNav::Next | OrgNav::Prev => {
            let dir = if nav == OrgNav::Next { 1 } else { -1 };
            let mut t = org_doc::org_heading_next(lines, line, dir, FALSE);
            while t >= 0 && line_hidden(tab, t) {
                t = org_doc::org_heading_next(lines, t, dir, FALSE);
            }
            t
        }
        OrgNav::Forward => org_doc::org_heading_next(lines, line, 1, TRUE),
        OrgNav::Backward => org_doc::org_heading_next(lines, line, -1, TRUE),
        OrgNav::Up => {
            let h = org_doc::org_heading_at(lines, line);
            if h >= 0 {
                org_doc::org_heading_parent(lines, h)
            } else {
                -1
            }
        }
    };
    crate::glib::g_ptr_array_unref(lines);
    if target < 0 {
        org_echo(tab, if nav == OrgNav::Up { c"Already at top level of the outline" } else { c"No more headings" }.as_ptr());
        return;
    }
    goto_line(tab, target);
}

/// Show only the headings that match (TODO entries, or a regexp) and the
/// headings above them
unsafe fn sparse_tree(tab: *mut EditorTab, re: *mut glib::GRegex) {
    let lines = buffer_lines(tab);
    let cfg = org_doc::org_todo_config_new(lines);
    let n = (*lines).len as c_int;
    let mut keep = vec![false; n as usize];
    let mut count = 0;
    let mut before_first = true;
    for i in 0..n {
        let l = org_doc::org_line(lines, i);
        if org_doc::org_heading_level(l) > 0 {
            before_first = false;
        }
        if before_first || (i == n - 1 && *l == 0) {
            keep[i as usize] = true;
            continue;
        }
        if org_doc::org_heading_level(l) == 0 {
            continue;
        }
        let mut matched = false;
        if re.is_null() {
            let mut h: OrgHeading = std::mem::zeroed();
            org_doc::org_heading_parse(l, cfg, &mut h);
            matched = !h.keyword.is_null() && org_doc::org_todo_is_done(cfg, h.keyword) == FALSE;
            org_doc::org_heading_clear(&mut h);
        } else {
            let ee = org_doc::org_entry_end(lines, i);
            for j in i..ee {
                if glib::g_regex_match(re, org_doc::org_line(lines, j), 0, null_mut()) != FALSE {
                    matched = true;
                    keep[j as usize] = true;
                }
            }
        }
        if !matched {
            continue;
        }
        count += 1;
        keep[i as usize] = true;
        let mut p = org_doc::org_heading_parent(lines, i);
        while p >= 0 && !keep[p as usize] {
            keep[p as usize] = true;
            p = org_doc::org_heading_parent(lines, p);
        }
    }
    show_all(tab);
    let mut i = 0;
    while i < n {
        let mut j = i;
        while j < n && keep[j as usize] == keep[i as usize] {
            j += 1;
        }
        if !keep[i as usize] {
            set_lines_hidden(tab, i, j, true);
        }
        i = j;
    }
    fix_cursor(tab);
    let m = if re.is_null() {
        format!("{count} TODO entries found")
    } else {
        format!("{count} match{} found", if count == 1 { "" } else { "es" })
    };
    echo_bytes(tab, m.as_bytes());
    org_doc::org_todo_config_free(cfg);
    crate::glib::g_ptr_array_unref(lines);
}

unsafe extern "C" fn on_regexp_answer(tab: *mut EditorTab, text: *const c_char, _data: *mut c_char) {
    if *text == 0 {
        return;
    }
    let mut err: *mut glib::GError = null_mut();
    let re = glib::g_regex_new(text, glib::G_REGEX_CASELESS, 0, &mut err);
    if re.is_null() {
        org_echo(tab, (*err).message);
        glib::g_error_free(err);
        return;
    }
    sparse_tree(tab, re);
    glib::g_regex_unref(re);
}

// ---------------------------------------------------------------------------
// Actions (keys and M-x names)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Cycle,
    GlobalCycle,
    ShowAll,
    Todo,
    TodoPrev,
    PriorityUp,
    PriorityDown,
    Tags,
    Schedule,
    Deadline,
    Timestamp,
    TimestampInactive,
    InsertHeading,
    InsertHeadingAfter,
    InsertTodoHeading,
    InsertTodoHeadingAfter,
    ToggleHeading,
    Promote,
    Demote,
    PromoteSubtree,
    DemoteSubtree,
    MoveUp,
    MoveDown,
    ToggleCheckbox,
    CtrlCCtrlC,
    CtrlCMinus,
    Statistics,
    ClockIn,
    ClockOut,
    InsertLink,
    OpenLink,
    NextHeading,
    PrevHeading,
    ForwardSame,
    BackwardSame,
    UpHeading,
    TodoTree,
    RegexpTree,
    TableAlign,
}

const COMMANDS: &[(&CStr, Act)] = &[
    (c"org-cycle", Act::Cycle),
    (c"org-global-cycle", Act::GlobalCycle),
    (c"org-shifttab", Act::GlobalCycle),
    (c"org-show-all", Act::ShowAll),
    (c"org-fold-show-all", Act::ShowAll),
    (c"org-todo", Act::Todo),
    (c"org-priority-up", Act::PriorityUp),
    (c"org-priority-down", Act::PriorityDown),
    (c"org-set-tags-command", Act::Tags),
    (c"org-schedule", Act::Schedule),
    (c"org-deadline", Act::Deadline),
    (c"org-time-stamp", Act::Timestamp),
    (c"org-timestamp", Act::Timestamp),
    (c"org-time-stamp-inactive", Act::TimestampInactive),
    (c"org-timestamp-inactive", Act::TimestampInactive),
    (c"org-insert-heading", Act::InsertHeading),
    (c"org-insert-heading-respect-content", Act::InsertHeadingAfter),
    (c"org-insert-todo-heading", Act::InsertTodoHeading),
    (c"org-insert-todo-heading-respect-content", Act::InsertTodoHeadingAfter),
    (c"org-toggle-heading", Act::ToggleHeading),
    (c"org-promote-subtree", Act::PromoteSubtree),
    (c"org-demote-subtree", Act::DemoteSubtree),
    (c"org-do-promote", Act::Promote),
    (c"org-do-demote", Act::Demote),
    (c"org-move-subtree-up", Act::MoveUp),
    (c"org-move-subtree-down", Act::MoveDown),
    (c"org-toggle-checkbox", Act::ToggleCheckbox),
    (c"org-ctrl-c-ctrl-c", Act::CtrlCCtrlC),
    (c"org-ctrl-c-minus", Act::CtrlCMinus),
    (c"org-update-statistics-cookies", Act::Statistics),
    (c"org-clock-in", Act::ClockIn),
    (c"org-clock-out", Act::ClockOut),
    (c"org-insert-link", Act::InsertLink),
    (c"org-open-at-point", Act::OpenLink),
    (c"org-next-visible-heading", Act::NextHeading),
    (c"org-previous-visible-heading", Act::PrevHeading),
    (c"org-forward-heading-same-level", Act::ForwardSame),
    (c"org-backward-heading-same-level", Act::BackwardSame),
    (c"outline-up-heading", Act::UpHeading),
    (c"org-up-heading", Act::UpHeading),
    (c"org-show-todo-tree", Act::TodoTree),
    (c"org-sparse-tree", Act::RegexpTree),
    (c"org-occur", Act::RegexpTree),
    (c"org-table-align", Act::TableAlign),
];

/// Context of the cursor line
struct LineCtx {
    heading: bool,
    table: bool,
    item: bool,
}

unsafe fn line_ctx(tab: *mut EditorTab) -> LineCtx {
    let l = line_text(tab, cursor_pos(tab).line);
    let mut it: OrgItem = std::mem::zeroed();
    let heading = org_doc::org_heading_level(l) > 0;
    let table = org_table::org_table_is_line(cbytes(l));
    let item = !heading && org_list::org_item_parse(l, &mut it) != FALSE;
    glib::g_free(l.cast());
    LineCtx { heading, table, item }
}

unsafe fn run_simple(tab: *mut EditorTab, cmd: OrgCmd, arg: c_int, ch: u8, remap: bool) -> bool {
    let mut a = OrgArgs::new();
    a.arg = arg;
    a.ch = ch;
    org_run(tab, cmd, Some(a), remap)
}

/// The item at line has a checkbox
unsafe fn item_has_checkbox(lines: *mut GPtrArray, item: c_int) -> bool {
    let mut it: OrgItem = std::mem::zeroed();
    item >= 0 && org_list::org_item_parse(org_doc::org_line(lines, item), &mut it) != FALSE && it.checkbox != 0
}

/// C-c C-c: what makes sense on the cursor line
unsafe fn ctrl_c_ctrl_c(tab: *mut EditorTab) {
    let c = line_ctx(tab);
    if c.table {
        run_table(tab, org_table::org_table_align);
        return;
    }
    let lines = buffer_lines(tab);
    let line = cursor_pos(tab).line;
    let item = org_list::org_item_at(lines, line);
    let checkbox = item_has_checkbox(lines, item);
    let l = cbytes(org_doc::org_line(lines, line));
    let has = |n: &[u8]| l.windows(n.len()).any(|w| w == n);
    let cookie = l.contains(&b'[') && (has(b"/]") || has(b"%]"));
    let keyword = l.starts_with(b"#+");
    crate::glib::g_ptr_array_unref(lines);
    if checkbox {
        run_simple(tab, cmd_checkbox, 0, 0, false);
    } else if cookie {
        run_simple(tab, cmd_stats, 0, 0, false);
    } else if c.heading {
        prompt_tags(tab);
    } else if keyword {
        org_echo(tab, c"Local setup has been refreshed".as_ptr());
    } else {
        org_echo(tab, c"C-c C-c can do nothing useful here".as_ptr());
    }
}

unsafe fn do_action(tab: *mut EditorTab, act: Act) -> bool {
    match act {
        Act::Cycle => {
            let lines = buffer_lines(tab);
            let ok = cycle_at(tab, lines, cursor_pos(tab).line);
            crate::glib::g_ptr_array_unref(lines);
            if !ok {
                org_echo(tab, c"Nothing to fold here".as_ptr());
            }
            true
        }
        Act::GlobalCycle => {
            global_cycle(tab);
            true
        }
        Act::ShowAll => {
            show_all(tab);
            gobject::g_object_set_data((*tab).buffer.cast(), GLOBAL_STATE_KEY.as_ptr(), null_mut());
            org_echo(tab, c"SHOW ALL".as_ptr());
            true
        }
        Act::Todo => run_simple(tab, cmd_todo, 1, 0, false),
        Act::TodoPrev => run_simple(tab, cmd_todo, -1, 0, false),
        Act::PriorityUp => run_simple(tab, cmd_priority, 1, 0, false),
        Act::PriorityDown => run_simple(tab, cmd_priority, -1, 0, false),
        Act::Tags => {
            prompt_tags(tab);
            true
        }
        Act::Schedule => {
            prompt_date(tab, c"SCHEDULED");
            true
        }
        Act::Deadline => {
            prompt_date(tab, c"DEADLINE");
            true
        }
        Act::Timestamp => {
            prompt_date(tab, c"<");
            true
        }
        Act::TimestampInactive => {
            prompt_date(tab, c"[");
            true
        }
        Act::InsertHeading => run_simple(tab, cmd_insert_heading, 0, 0, false),
        Act::InsertHeadingAfter => run_simple(tab, cmd_insert_heading, 1, 0, false),
        Act::InsertTodoHeading => run_simple(tab, cmd_insert_heading, 2, 0, false),
        Act::InsertTodoHeadingAfter => run_simple(tab, cmd_insert_heading, 3, 0, false),
        Act::ToggleHeading => run_simple(tab, cmd_toggle_heading, 0, 0, false),
        Act::Promote => run_simple(tab, cmd_promote, -1, 0, false),
        Act::Demote => run_simple(tab, cmd_promote, 1, 0, false),
        Act::PromoteSubtree => run_simple(tab, cmd_promote, -1, 1, false),
        Act::DemoteSubtree => run_simple(tab, cmd_promote, 1, 1, false),
        Act::MoveUp => run_simple(tab, cmd_move_subtree, -1, 0, true),
        Act::MoveDown => run_simple(tab, cmd_move_subtree, 1, 0, true),
        Act::ToggleCheckbox => run_simple(tab, cmd_checkbox, 0, 0, false),
        Act::CtrlCCtrlC => {
            ctrl_c_ctrl_c(tab);
            true
        }
        Act::CtrlCMinus => run_simple(tab, cmd_ctrl_c_minus, 0, 0, false),
        Act::Statistics => {
            run_simple(tab, cmd_stats, 0, 0, false);
            true
        }
        Act::ClockIn => run_simple(tab, cmd_clock_in, 0, 0, false),
        Act::ClockOut => run_simple(tab, cmd_clock_out, 0, 0, false),
        Act::InsertLink => {
            prompt_link(tab);
            true
        }
        Act::OpenLink => {
            open_link(tab);
            true
        }
        Act::NextHeading => {
            navigate(tab, OrgNav::Next);
            true
        }
        Act::PrevHeading => {
            navigate(tab, OrgNav::Prev);
            true
        }
        Act::ForwardSame => {
            navigate(tab, OrgNav::Forward);
            true
        }
        Act::BackwardSame => {
            navigate(tab, OrgNav::Backward);
            true
        }
        Act::UpHeading => {
            navigate(tab, OrgNav::Up);
            true
        }
        Act::TodoTree => {
            sparse_tree(tab, null_mut());
            true
        }
        Act::RegexpTree => {
            if can_prompt(tab) {
                emacs_prompt(tab, c"Regexp: ".as_ptr(), c"".as_ptr(), prompt_cb(on_regexp_answer), null_mut());
            }
            true
        }
        Act::TableAlign => {
            if !run_table(tab, org_table::org_table_align) {
                org_echo(tab, c"Not in a table".as_ptr());
            }
            true
        }
    }
}

/// # Safety
/// `tab` is NULL or an editor tab, `names` an array of strings (g_free).
pub unsafe extern "C" fn orgmode_editor_add_command_names(tab: *mut EditorTab, names: *mut GPtrArray) {
    if orgmode_editor_is_org(tab) == FALSE {
        return;
    }
    for (name, _) in COMMANDS {
        crate::glib::g_ptr_array_add(names, glib::g_strdup(name.as_ptr()).cast());
    }
}

/// # Safety
/// `tab` is NULL or an editor tab, `name` NULL or a C string.
pub unsafe extern "C" fn orgmode_editor_command(tab: *mut EditorTab, name: *const c_char) -> Gboolean {
    if orgmode_editor_is_org(tab) == FALSE {
        return FALSE;
    }
    for &(n, act) in COMMANDS {
        if glib::g_strcmp0(n.as_ptr(), name) == 0 {
            return do_action(tab, act) as Gboolean;
        }
    }
    FALSE
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

unsafe fn undefined_key(tab: *mut EditorTab, prefix: &[u8], keyval: c_uint, ctrl: bool) {
    let name = gdk::gdk_keyval_name(keyval);
    let name = if name.is_null() { &b"?"[..] } else { cbytes(name) };
    echo_bytes(tab, &[prefix, b" ", if ctrl { &b"C-"[..] } else { &b""[..] }, name, b" is undefined"].concat());
}

/// Second key of C-c, C-c C-x, C-c /, C-c ,
unsafe fn handle_prefix(tab: *mut EditorTab, st: *mut EditorModeState, keyval: c_uint, state: c_uint) -> bool {
    let prefix: OrgPrefix = (*st).org_prefix;
    (*st).org_prefix = ORG_PREFIX_NONE;
    org_echo(tab, c"".as_ptr()); // commands below may echo their own message
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let k = gdk::gdk_keyval_to_lower(keyval);
    if (ctrl && k == key(gdk::GDK_KEY_g)) || keyval == key(gdk::GDK_KEY_Escape) {
        org_echo(tab, c"Quit".as_ptr());
        return true;
    }
    if prefix == ORG_PREFIX_PRIORITY {
        if keyval == key(gdk::GDK_KEY_space) {
            run_simple(tab, cmd_priority, 0, b' ', false);
        } else if k >= key(gdk::GDK_KEY_a) && k <= key(gdk::GDK_KEY_z) {
            run_simple(tab, cmd_priority, 0, b'A' + (k - key(gdk::GDK_KEY_a)) as u8, false);
        } else {
            org_echo(tab, c"Priority must be a letter (SPC removes it)".as_ptr());
        }
        return true;
    }
    if prefix == ORG_PREFIX_SPARSE {
        if k == key(gdk::GDK_KEY_t) {
            do_action(tab, Act::TodoTree);
        } else if k == key(gdk::GDK_KEY_slash) || k == key(gdk::GDK_KEY_r) {
            do_action(tab, Act::RegexpTree);
        } else {
            undefined_key(tab, b"C-c /", keyval, ctrl);
        }
        return true;
    }
    if prefix == ORG_PREFIX_C_C_C_X {
        if k == key(gdk::GDK_KEY_i) {
            do_action(tab, Act::ClockIn);
        } else if k == key(gdk::GDK_KEY_o) {
            do_action(tab, Act::ClockOut);
        } else {
            undefined_key(tab, b"C-c C-x", keyval, ctrl);
        }
        return true;
    }
    // C-c <key>
    let act = match k as c_int {
        gdk::GDK_KEY_c => {
            if ctrl {
                do_action(tab, Act::CtrlCCtrlC);
            } else {
                undefined_key(tab, b"C-c", keyval, ctrl);
            }
            return true;
        }
        gdk::GDK_KEY_t => Act::Todo,
        gdk::GDK_KEY_s => Act::Schedule,
        gdk::GDK_KEY_d => Act::Deadline,
        gdk::GDK_KEY_period => Act::Timestamp,
        gdk::GDK_KEY_exclam => Act::TimestampInactive,
        gdk::GDK_KEY_l => Act::InsertLink,
        gdk::GDK_KEY_o => Act::OpenLink,
        gdk::GDK_KEY_n => Act::NextHeading,
        gdk::GDK_KEY_p => Act::PrevHeading,
        gdk::GDK_KEY_f => Act::ForwardSame,
        gdk::GDK_KEY_b => Act::BackwardSame,
        gdk::GDK_KEY_u => Act::UpHeading,
        gdk::GDK_KEY_q => Act::Tags,
        gdk::GDK_KEY_minus => Act::CtrlCMinus,
        gdk::GDK_KEY_asterisk => Act::ToggleHeading,
        gdk::GDK_KEY_numbersign => Act::Statistics,
        gdk::GDK_KEY_comma => {
            (*st).org_prefix = ORG_PREFIX_PRIORITY;
            org_echo(tab, c"Priority A-C (SPC removes it): ".as_ptr());
            return true;
        }
        gdk::GDK_KEY_slash => {
            (*st).org_prefix = ORG_PREFIX_SPARSE;
            org_echo(tab, c"Sparse tree: [t]odo entries, [/] regexp".as_ptr());
            return true;
        }
        gdk::GDK_KEY_x => {
            (*st).org_prefix = ORG_PREFIX_C_C_C_X;
            org_echo(tab, c"C-c C-x-".as_ptr());
            return true;
        }
        _ => {
            undefined_key(tab, b"C-c", keyval, ctrl);
            return true;
        }
    };
    do_action(tab, act);
    true
}

/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn orgmode_editor_claims_key(tab: *mut EditorTab, keyval: c_uint, state: c_uint) -> Gboolean {
    if orgmode_editor_is_org(tab) == FALSE || (*tab).mode_state.is_null() {
        return FALSE;
    }
    if (*state_of(tab)).org_prefix != ORG_PREFIX_NONE {
        return TRUE;
    }
    if state & gdk::GDK_ALT_MASK != 0
        && state & gdk::GDK_CONTROL_MASK == 0
        && (keyval == key(gdk::GDK_KEY_Left) || keyval == key(gdk::GDK_KEY_Right))
    {
        let c = line_ctx(tab);
        if c.heading || c.table || c.item {
            return TRUE;
        }
        let lines = buffer_lines(tab);
        let in_item = org_list::org_item_at(lines, cursor_pos(tab).line) >= 0;
        crate::glib::g_ptr_array_unref(lines);
        return in_item as Gboolean;
    }
    FALSE
}

/// Alt (+Shift) + arrows: structure editing
unsafe fn handle_meta_arrow(tab: *mut EditorTab, keyval: c_uint, shift: bool) -> bool {
    let c = line_ctx(tab);
    let horizontal = keyval == key(gdk::GDK_KEY_Left) || keyval == key(gdk::GDK_KEY_Right);
    let dir = if keyval == key(gdk::GDK_KEY_Right) || keyval == key(gdk::GDK_KEY_Down) { 1 } else { -1 };
    if c.table {
        if horizontal {
            if !shift {
                run_table_dir(tab, org_table::org_table_move_column, dir);
                return true;
            }
            run_table(tab, if dir > 0 { org_table::org_table_insert_column } else { org_table::org_table_delete_column });
            return true;
        }
        if !shift {
            run_table_dir(tab, org_table::org_table_move_row, dir);
            return true;
        }
        run_table(tab, if dir > 0 { org_table::org_table_insert_row } else { org_table::org_table_delete_row });
        return true;
    }
    if c.heading {
        if horizontal {
            do_action(tab, match (dir > 0, shift) {
                (true, true) => Act::DemoteSubtree,
                (true, false) => Act::Demote,
                (false, true) => Act::PromoteSubtree,
                (false, false) => Act::Promote,
            });
            return true;
        }
        if shift {
            return false;
        }
        do_action(tab, if dir > 0 { Act::MoveDown } else { Act::MoveUp });
        return true;
    }
    let lines = buffer_lines(tab);
    let in_item = org_list::org_item_at(lines, cursor_pos(tab).line) >= 0;
    crate::glib::g_ptr_array_unref(lines);
    if in_item {
        if horizontal {
            run_simple(tab, cmd_indent_item, dir, 0, false);
            return true;
        }
        if shift {
            return false;
        }
        run_simple(tab, cmd_move_item, dir, 0, true);
        return true;
    }
    false
}

/// Shift + arrows: timestamps, TODO keywords, priorities, bullets
unsafe fn handle_shift_arrow(tab: *mut EditorTab, keyval: c_uint) -> bool {
    if has_selection(tab) {
        return false;
    }
    let horizontal = keyval == key(gdk::GDK_KEY_Left) || keyval == key(gdk::GDK_KEY_Right);
    let dir = if keyval == key(gdk::GDK_KEY_Right) || keyval == key(gdk::GDK_KEY_Up) { 1 } else { -1 };
    let pos = cursor_pos(tab);
    let l = line_text(tab, pos.line);
    let on_ts = org_time::org_timestamp_find(cbytes(l), org_doc::org_col_to_byte(l, pos.col)).is_some();
    glib::g_free(l.cast());
    if on_ts {
        run_simple(tab, cmd_timestamp_shift, dir, if horizontal { b'd' } else { 0 }, false);
        return true;
    }
    let c = line_ctx(tab);
    if c.heading {
        if horizontal {
            do_action(tab, if dir > 0 { Act::Todo } else { Act::TodoPrev });
        } else {
            do_action(tab, if dir > 0 { Act::PriorityUp } else { Act::PriorityDown });
        }
        return true;
    }
    if c.item && horizontal {
        run_simple(tab, cmd_bullet, dir, 0, false);
        return true;
    }
    false
}

/// TAB without modifiers
unsafe fn handle_tab(tab: *mut EditorTab, can_insert: bool) -> bool {
    let c = line_ctx(tab);
    if c.table {
        run_table(tab, org_table::org_table_next_field);
        return true;
    }
    if can_insert && run_simple(tab, cmd_template, 0, 0, false) {
        return true;
    }
    let lines = buffer_lines(tab);
    let pos = cursor_pos(tab);
    let mut done = cycle_at(tab, lines, pos.line);
    if !done && c.item && can_insert {
        // An empty item: TAB changes its level
        let mut it: OrgItem = std::mem::zeroed();
        let l = org_doc::org_line(lines, pos.line);
        if org_list::org_item_parse(l, &mut it) != FALSE
            && *l.add(it.content as usize) == 0
            && pos.col == org_doc::org_utf8_width(l)
        {
            done = run_simple(tab, cmd_indent_item, 1, 0, false) || run_simple(tab, cmd_indent_item, -1, 0, false);
        }
    }
    crate::glib::g_ptr_array_unref(lines);
    done
}

/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn orgmode_editor_handle_key(_app: *mut AppData, tab: *mut EditorTab, keyval: c_uint,
                                                   state: c_uint) -> Gboolean {
    if orgmode_editor_is_org(tab) == FALSE || (*tab).mode_state.is_null() {
        return FALSE;
    }
    let st = state_of(tab);
    if (*st).emacs_prefix != EMACS_PREFIX_NONE || is_modifier_key(keyval) {
        return FALSE;
    }

    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    let shift = state & gdk::GDK_SHIFT_MASK != 0;
    let can_insert = !((*tab).mode == EDITOR_MODE_VIM && vim_is_inserting(tab) == FALSE);

    if (*st).org_prefix != ORG_PREFIX_NONE {
        return handle_prefix(tab, st, keyval, state) as Gboolean;
    }

    if emacs_like(tab) && ctrl && !alt && !shift && (keyval == key(gdk::GDK_KEY_c) || keyval == key(gdk::GDK_KEY_C)) {
        (*st).org_prefix = ORG_PREFIX_C_C;
        org_echo(tab, c"C-c-".as_ptr());
        return TRUE;
    }

    // Visibility, tables, templates
    if keyval == key(gdk::GDK_KEY_ISO_Left_Tab) || (keyval == key(gdk::GDK_KEY_Tab) && shift && !ctrl && !alt) {
        if line_ctx(tab).table {
            run_table(tab, org_table::org_table_prev_field);
        } else {
            global_cycle(tab);
        }
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_Tab) && !ctrl && !alt && !shift {
        return handle_tab(tab, can_insert) as Gboolean;
    }

    let ret = keyval == key(gdk::GDK_KEY_Return) || keyval == key(gdk::GDK_KEY_KP_Enter);
    if ret && !ctrl && !alt && !shift && can_insert && line_ctx(tab).table {
        run_table(tab, org_table::org_table_next_row);
        return TRUE;
    }

    // M-RET / M-S-RET: new heading or item; C-RET / C-S-RET: after the subtree
    if ret && alt && !ctrl {
        let lines = buffer_lines(tab);
        let in_item = org_list::org_item_at(lines, cursor_pos(tab).line) >= 0 && !line_ctx(tab).heading;
        crate::glib::g_ptr_array_unref(lines);
        if in_item {
            run_simple(tab, cmd_insert_item, if shift { 1 } else { 0 }, 0, false);
        } else {
            do_action(tab, if shift { Act::InsertTodoHeading } else { Act::InsertHeading });
        }
        return TRUE;
    }
    if ret && ctrl && !alt {
        do_action(tab, if shift { Act::InsertTodoHeadingAfter } else { Act::InsertHeadingAfter });
        return TRUE;
    }

    let arrow = keyval == key(gdk::GDK_KEY_Left)
        || keyval == key(gdk::GDK_KEY_Right)
        || keyval == key(gdk::GDK_KEY_Up)
        || keyval == key(gdk::GDK_KEY_Down);
    if arrow && alt && !ctrl {
        return handle_meta_arrow(tab, keyval, shift) as Gboolean;
    }
    if arrow && shift && !alt && !ctrl {
        return handle_shift_arrow(tab, keyval) as Gboolean;
    }

    // Ctrl+Space on a checkbox item: toggle it (elsewhere: set the mark)
    if keyval == key(gdk::GDK_KEY_space) && ctrl && !alt && !shift {
        let lines = buffer_lines(tab);
        let item = org_list::org_item_at(lines, cursor_pos(tab).line);
        let bx = item_has_checkbox(lines, item);
        crate::glib::g_ptr_array_unref(lines);
        if bx {
            run_simple(tab, cmd_checkbox, 0, 0, false);
            return TRUE;
        }
    }
    FALSE
}
