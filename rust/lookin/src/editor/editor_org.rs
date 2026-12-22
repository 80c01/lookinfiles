//! Org-mode editing in editor tabs showing an Org file
//! (editor/editor_modes_private.rs): visibility cycling, structure
//! editing, TODO keywords, priorities, tags, lists, checkboxes, tables,
//! timestamps, scheduling, clocking, links and sparse trees, with the Emacs
//! Org-mode keys. The editing logic lives in org_doc / org_list / org_table
//! / org_time; this module maps keys to commands and applies their result
//! to the buffer (one undo step, folds and cursor kept).

use std::rc::Rc;
use crate::core::app_types::Tab;
use crate::editor::editor_defs::tab_share;
use crate::editor::editor::editor_open;
use crate::editor::editor_modes::editor_tab_label_update;
use crate::editor::editor_emacs::{emacs_echo, emacs_prompt, emacs_prompt_set_completions};
use crate::editor::editor_vim::{vim_echo, vim_is_inserting};
use crate::core::app_types::{app_static, App, EditorTab};
use crate::core::file_types::is_org_file;
use crate::editor::editor_defs::{tab_buffer, tab_name, tab_ref, tab_view, EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use crate::editor::editor_modes_private::{mode_state, tab_keep_handler, with_state, EditorModeState, EmacsPromptFunc, OrgPrefix, EMACS_PREFIX_NONE,
                                          ORG_PREFIX_C_C, ORG_PREFIX_C_C_C_X, ORG_PREFIX_NONE, ORG_PREFIX_PRIORITY,
                                          ORG_PREFIX_SPARSE};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::org::org_doc::{self, OrgPos, OrgSwap, OrgTodoConfig};
use crate::org::org_list;
use crate::org::org_table;
use crate::org::org_time::{self, Now, OrgTimestamp};
use gtk4::ffi as gtk;
use gtk4::ffi::{GtkTextBuffer, GtkTextIter};
use gtk4::prelude::*;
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

/// Echo a message built in Rust (up to a NUL byte, as C read it)
fn echo_bytes(tab: &Tab, msg: &[u8]) {
    org_echo_str(tab, &String::from_utf8_lossy(crate::glib::until_nul(msg)));
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// The tab edits an Org file in Org-mode (tab NULL or an editor tab)
pub fn orgmode_editor_is_org(tab: *mut EditorTab) -> Gboolean {
    let Some(tab) = tab_share(tab) else { return FALSE };
    let tab = &tab;
    tab_ref(EditorTab::as_raw(tab)).is_some_and(|t| {
        !t.buffer.ptr().is_null()
            && (t.mode.get() == EDITOR_MODE_ORGMODE
                || (!t.text_mode.get() && tab_name(EditorTab::as_raw(tab)).is_some_and(|n| is_org_file(&n))))
    }) as Gboolean
}

unsafe fn state_of(tab: &Tab) -> *mut EditorModeState {
    mode_state(EditorTab::as_raw(tab))
}

fn tab_mode(tab: &Tab) -> c_int {
    tab_ref(EditorTab::as_raw(tab)).map_or(-1, |t| t.mode.get())
}

fn emacs_like(tab: &Tab) -> bool {
    matches!(tab_mode(tab), EDITOR_MODE_EMACS | EDITOR_MODE_ORGMODE)
}

/// Show a message in the bar of the tab's mode
fn org_echo_str(tab: &Tab, msg: &str) {
    match tab_mode(tab) {
        EDITOR_MODE_VIM => vim_echo(EditorTab::as_raw(tab), msg),
        EDITOR_MODE_NOTEPAD => {
            if let Some(Some(l)) = with_state(EditorTab::as_raw(tab), |s| s.np_status_label.clone()) {
                l.set_text(msg);
            }
        }
        _ => emacs_echo(EditorTab::as_raw(tab), msg),
    }
}

unsafe fn org_echo(tab: &Tab, msg: *const c_char) {
    org_echo_str(tab, &String::from_utf8_lossy(crate::glib::cstr(msg).unwrap_or_default()));
}

/// The tab's buffer (an editor tab has one)
fn buf(tab: &Tab) -> gtk4::TextBuffer {
    tab_buffer(EditorTab::as_raw(tab)).expect("an editor tab has its buffer")
}

fn buffer_lines(tab: &Tab) -> org_doc::Lines {
    let b = buf(tab);
    let (s, e) = b.bounds();
    org_doc::org_lines_new(b.text(&s, &e, true).as_bytes())
}

fn cursor_pos(tab: &Tab) -> OrgPos {
    let b = buf(tab);
    let it = b.iter_at_mark(&b.get_insert());
    OrgPos { line: it.line(), col: it.line_offset() }
}

/// The text of a line (owned by GLib)
unsafe fn line_text(tab: &Tab, line: c_int) -> *mut c_char {
    let mut s: GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_line(tab.buffer.ptr(), &mut s, line);
    let mut e = s;
    if gtk::gtk_text_iter_ends_line(&e) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut e);
    }
    gtk::gtk_text_buffer_get_text(tab.buffer.ptr(), &s, &e, TRUE)
}

fn has_selection(tab: &Tab) -> bool {
    buf(tab).has_selection()
}

fn place_cursor(tab: &Tab, line: c_int, col: c_int) {
    let b = buf(tab);
    let count = b.line_count();
    let line = if line >= count { count - 1 } else { line };
    if let Some(it) = b.iter_at_line_offset(line.max(0), col.max(0)) {
        b.place_cursor(&it);
    }
    if let Some(v) = tab_view(EditorTab::as_raw(tab)) {
        v.scroll_mark_onscreen(&b.get_insert());
    }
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

fn fold_tag(b: &gtk4::TextBuffer) -> gtk4::TextTag {
    let name = FOLD_TAG.to_str().unwrap_or_default();
    b.tag_table().lookup(name).unwrap_or_else(|| {
        let t = gtk4::TextTag::builder().name(name).invisible(true).build();
        b.tag_table().add(&t);
        t
    })
}

fn line_start_iter(b: &gtk4::TextBuffer, line: c_int) -> gtk4::TextIter {
    if line >= b.line_count() {
        b.end_iter()
    } else {
        b.iter_at_line(line).unwrap_or_else(|| b.end_iter())
    }
}

/// Hide or show lines [from, to)
fn set_lines_hidden(tab: &Tab, from: c_int, to: c_int, hide: bool) {
    if to <= from {
        return;
    }
    let b = buf(tab);
    let (s, e) = (line_start_iter(&b, from), line_start_iter(&b, to));
    if hide {
        b.apply_tag(&fold_tag(&b), &s, &e);
    } else {
        b.remove_tag(&fold_tag(&b), &s, &e);
    }
}

fn line_hidden(tab: &Tab, line: c_int) -> bool {
    let b = buf(tab);
    if line < 0 || line >= b.line_count() {
        return false;
    }
    b.iter_at_line(line).is_some_and(|it| it.has_tag(&fold_tag(&b)))
}

fn show_all(tab: &Tab) {
    let b = buf(tab);
    let (s, e) = b.bounds();
    b.remove_tag(&fold_tag(&b), &s, &e);
}

/// Set the "revealing" flag of the tab's mode state (no state: nothing)
fn set_revealing(tab: &Tab, on: bool) {
    with_state(EditorTab::as_raw(tab), |s| s.org_revealing = on as Gboolean);
}

/// Folding hid the cursor: move it to the visible line above
fn fix_cursor(tab: &Tab) {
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
fn reveal_cursor(tab: &Tab) {
    let pos = cursor_pos(tab);
    if !line_hidden(tab, pos.line) {
        return;
    }
    let lines = buffer_lines(tab);
    let h = org_doc::org_heading_at(&lines, pos.line);
    if h < 0 {
        set_lines_hidden(tab, pos.line, pos.line + 1, false);
    } else {
        set_lines_hidden(tab, h, org_doc::org_entry_end(&lines, h).max(pos.line + 1), false);
        let mut p = org_doc::org_heading_parent(&lines, h);
        while p >= 0 {
            set_lines_hidden(tab, p, p + 1, false);
            p = org_doc::org_heading_parent(&lines, p);
        }
    }
}

/// The cursor moved into a folded heading: reveal it (the tab of the
/// buffer's handler, disconnected when the tab is released)
fn on_org_cursor_moved(tab: &Tab, buffer: &gtk4::TextBuffer) {
    if with_state(EditorTab::as_raw(tab), |s| s.org_revealing != FALSE).unwrap_or(true)
        || orgmode_editor_is_org(EditorTab::as_raw(tab)) == FALSE {
        return;
    }
    let Some(t) = buffer.tag_table().lookup(FOLD_TAG.to_str().unwrap_or_default()) else { return };
    if !buffer.iter_at_mark(&buffer.get_insert()).has_tag(&t) {
        return;
    }
    set_revealing(tab, true);
    reveal_cursor(tab);
    set_revealing(tab, false);
}

/// Watch the cursor of tab (an editor tab with a buffer)
pub fn orgmode_editor_init(tab: *mut EditorTab) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if let Some(buffer) = tab_buffer(EditorTab::as_raw(tab)) {
        let held = Rc::downgrade(tab);
        let id = buffer.connect_notify_local(Some("cursor-position"), move |b, _| {
            if let Some(tab) = held.upgrade() {
                on_org_cursor_moved(&tab, b);
            }
        });
        tab_keep_handler(EditorTab::as_raw(tab), &buffer, id);
    }
    orgmode_editor_reset_visibility(EditorTab::as_raw(tab));
}

/// Fold the file as it opens (tab: an editor tab with a buffer)
pub fn orgmode_editor_reset_visibility(tab: *mut EditorTab) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if orgmode_editor_is_org(EditorTab::as_raw(tab)) == FALSE {
        show_all(tab); // text-mode: nothing stays hidden
        return;
    }
    // Like Emacs: the file opens folded unless #+STARTUP says otherwise
    let lines = buffer_lines(tab);
    set_global_visibility(tab, &lines, org_doc::org_startup_visibility(&lines));
    fix_cursor(tab);
}

/// TAB on a heading (FOLDED -> CHILDREN -> SUBTREE), a drawer or a block
fn cycle_at(tab: &Tab, lines: &[Vec<u8>], line: c_int) -> bool {
    {
        let mut last = line;
        let kind = org_doc::org_fold_kind(lines, line, &mut last);
        if kind == ORG_FOLD_NONE {
            return false;
        }
        if last <= line {
            org_echo_str(tab, "EMPTY ENTRY");
            return true;
        }
        let end = last + 1;
        if kind != ORG_FOLD_HEADING {
            let folded = line_hidden(tab, line + 1);
            set_lines_hidden(tab, line + 1, end, !folded);
            org_echo_str(tab, if folded { "Shown" } else { "Folded" });
        } else if line_hidden(tab, line + 1) {
            set_lines_hidden(tab, line + 1, end, false);
            let mut children = false;
            for j in line + 1..end {
                let mut dl: c_int = 0;
                if j < org_doc::org_entry_end(lines, line) && org_doc::org_fold_kind(lines, j, &mut dl) == ORG_FOLD_DRAWER {
                    set_lines_hidden(tab, j + 1, dl + 1, true);
                }
                if org_doc::heading_level(org_doc::org_line(lines, j)) == 0 || org_doc::org_heading_parent(lines, j) != line {
                    continue;
                }
                children = true;
                set_lines_hidden(tab, j + 1, org_doc::org_subtree_end(lines, j), true);
            }
            org_echo_str(tab, if children { "CHILDREN" } else { "SUBTREE (NO CHILDREN)" });
        } else {
            let mut any_hidden = false;
            let mut j = line + 2;
            while j < end && !any_hidden {
                any_hidden = line_hidden(tab, j);
                j += 1;
            }
            set_lines_hidden(tab, line + 1, end, !any_hidden);
            org_echo_str(tab, if any_hidden { "SUBTREE" } else { "FOLDED" });
        }
        fix_cursor(tab);
        true
    }
}

/// Global visibility: 0 SHOW ALL, 1 OVERVIEW, 2 CONTENTS (OrgStartupVisibility)
fn set_global_visibility(tab: &Tab, lines: &[Vec<u8>], state: c_int) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        gobject::g_object_set_data(tab.buffer.ptr().cast(), GLOBAL_STATE_KEY.as_ptr(), state as isize as *mut c_void);
        show_all(tab);
        let n = lines.len() as c_int;
        let mut i = 0;
        while state != 0 && i < n {
            let level = org_doc::heading_level(org_doc::org_line(lines, i));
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
}

fn global_state(tab: &Tab) -> c_int {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        gobject::g_object_get_data(tab.buffer.ptr().cast(), GLOBAL_STATE_KEY.as_ptr()) as isize as c_int
    }
}

/// Shift+TAB: OVERVIEW -> CONTENTS -> SHOW ALL
fn global_cycle(tab: &Tab) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let state = (global_state(tab) + 1) % 3;
        let lines = buffer_lines(tab);
        set_global_visibility(tab, &lines, state);
        const NAMES: [&CStr; 3] = [c"SHOW ALL", c"OVERVIEW", c"CONTENTS"];
        org_echo(tab, NAMES[state as usize].as_ptr());
        fix_cursor(tab);
    }
}

// ---------------------------------------------------------------------------
// Running a command on the buffer lines
// ---------------------------------------------------------------------------

type TableFn = fn(&mut org_doc::Lines, &mut OrgPos) -> bool;
type TableDirFn = fn(&mut org_doc::Lines, &mut OrgPos, c_int, &mut Option<Vec<u8>>) -> bool;

struct OrgArgs {
    cfg: OrgTodoConfig,
    now: Option<Now>,
    h: c_int,              // heading at or above the cursor, -1 if none
    arg: c_int,            // direction, flags
    ch: u8,                // priority letter, flag
    text: Option<Vec<u8>>, // tags, keyword, inserted text
    text2: Option<Vec<u8>>,
    swap: OrgSwap,         // blocks a move swapped
    swapped: bool,
    table_fn: Option<TableFn>,
    table_dir_fn: Option<TableDirFn>,
}

impl OrgArgs {
    fn new() -> OrgArgs {
        OrgArgs {
            cfg: OrgTodoConfig::default(),
            now: None,
            h: 0,
            arg: 0,
            ch: 0,
            text: None,
            text2: None,
            swap: OrgSwap { start: 0, mid: 0, end: 0 },
            swapped: false,
            table_fn: None,
            table_dir_fn: None,
        }
    }
}

type OrgCmd = fn(&mut org_doc::Lines, &mut OrgPos, &mut OrgArgs, &mut Option<Vec<u8>>) -> bool;

/// Replace the bytes that differ between a and c, a starting at char offset base
unsafe fn replace_diff(b: *mut GtkTextBuffer, base: c_int, a: &[u8], c: &[u8]) {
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
    // g_utf8_pointer_to_offset(): the characters before a byte offset
    let chars = |n: usize| a[..n].iter().filter(|&&b| b & 0xC0 != 0x80).count() as c_int;
    gtk::gtk_text_buffer_get_iter_at_offset(b, &mut is, base + chars(p));
    gtk::gtk_text_buffer_get_iter_at_offset(b, &mut ie, base + chars(la - s));
    if gtk::gtk_text_iter_equal(&is, &ie) == FALSE {
        gtk::gtk_text_buffer_delete(b, &mut is, &mut ie);
    }
    if lc - s > p {
        gtk::gtk_text_buffer_insert(b, &mut is, c[p..].as_ptr().cast(), (lc - s - p) as c_int);
    }
}

/// Write the new lines over the old ones, touching only what changed, so
/// that folds and marks elsewhere stay
fn apply_lines(tab: &Tab, old: &[Vec<u8>], nw: &[Vec<u8>]) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let b = tab.buffer.ptr();
        if old.len() == nw.len() {
            for i in (0..old.len()).rev() {
                if old[i] != nw[i] {
                    let mut it: GtkTextIter = std::mem::zeroed();
                    gtk::gtk_text_buffer_get_iter_at_line(b, &mut it, i as c_int);
                    replace_diff(b, gtk::gtk_text_iter_get_offset(&it), &old[i], &nw[i]);
                }
            }
            return;
        }
        replace_diff(b, 0, &org_doc::org_lines_join(old), &org_doc::org_lines_join(nw));
    }
}

/// The current time (test_hooks: a fixed one in the tests)
fn now_local() -> Option<Now> {
    // SAFETY: a new GDateTime or NULL, handed over
    unsafe { gtk4::glib::translate::from_glib_full(crate::test_hooks::g_date_time_new_now_local().cast::<glib::GDateTime>()) }
}

/// Run cmd on the buffer. remap: the command may swap blocks of lines
/// (moves): their folds travel with them.
fn org_run(tab: &Tab, cmd: OrgCmd, args: Option<OrgArgs>, remap: bool) -> bool {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let mut lines = buffer_lines(tab);
        let orig = lines.clone();
        let mut pos = cursor_pos(tab);
        let mut local = args.unwrap_or_else(OrgArgs::new);
        local.cfg = org_doc::org_todo_config_new(&lines);
        local.now = now_local();
        local.h = org_doc::org_heading_at(&lines, pos.line);

        let hidden: Vec<bool> = if remap { (0..lines.len() as c_int).map(|i| line_hidden(tab, i)).collect() } else { Vec::new() };

        let mut msg = None;
        let ok = cmd(&mut lines, &mut pos, &mut local, &mut msg);
        if ok {
            set_revealing(tab, true);
            gtk::gtk_text_buffer_begin_user_action(tab.buffer.ptr());
            apply_lines(tab, &orig, &lines);
            gtk::gtk_text_buffer_end_user_action(tab.buffer.ptr());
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
            editor_tab_label_update(EditorTab::as_raw(tab));
        }
        if let Some(msg) = msg {
            echo_bytes(tab, &msg);
        }
        ok
    }
}

// ---- Commands (OrgCmd) ----

fn need_heading(a: &OrgArgs, msg: &mut Option<Vec<u8>>) -> bool {
    if a.h >= 0 {
        return true;
    }
    *msg = Some(b"Before first heading".to_vec());
    false
}

fn cmd_promote(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, msg: &mut Option<Vec<u8>>) -> bool {
    org_doc::org_promote(l, p, a.arg, a.ch != 0, msg)
}
fn cmd_move_subtree(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, msg: &mut Option<Vec<u8>>) -> bool {
    a.swapped = org_doc::org_move_subtree(l, p, a.arg, &mut a.swap, msg);
    a.swapped
}
fn cmd_insert_heading(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, _msg: &mut Option<Vec<u8>>) -> bool {
    org_doc::org_insert_heading(l, p, Some(&a.cfg), a.arg & 1 != 0, a.arg & 2 != 0)
}
fn cmd_toggle_heading(l: &mut org_doc::Lines, p: &mut OrgPos, _a: &mut OrgArgs, _msg: &mut Option<Vec<u8>>) -> bool {
    org_doc::org_toggle_heading(l, p)
}
fn cmd_todo(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, msg: &mut Option<Vec<u8>>) -> bool {
    need_heading(a, msg) && org_doc::org_todo_cycle(l, p, a.h, &a.cfg, a.arg, a.now.as_ref(), msg)
}
fn cmd_priority(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, msg: &mut Option<Vec<u8>>) -> bool {
    need_heading(a, msg) && org_doc::org_priority(l, p, a.h, Some(&a.cfg), a.arg, a.ch)
}
fn cmd_tags(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, msg: &mut Option<Vec<u8>>) -> bool {
    need_heading(a, msg) && org_doc::org_set_tags(l, p, a.h, Some(&a.cfg), a.text.as_deref().unwrap_or_default())
}
fn cmd_planning(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, msg: &mut Option<Vec<u8>>) -> bool {
    need_heading(a, msg)
        && org_doc::org_set_planning(l, p, a.h, a.text.as_deref().unwrap_or_default(), a.text2.as_deref())
}
fn cmd_clock_in(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, msg: &mut Option<Vec<u8>>) -> bool {
    let Some(now) = a.now.clone() else { return false };
    need_heading(a, msg) && org_doc::org_clock_in(l, p, a.h, &now, msg)
}
fn cmd_clock_out(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, msg: &mut Option<Vec<u8>>) -> bool {
    let Some(now) = a.now.as_ref() else { return false };
    org_doc::org_clock_out(l, p, now, msg)
}
fn cmd_stats(l: &mut org_doc::Lines, _p: &mut OrgPos, a: &mut OrgArgs, msg: &mut Option<Vec<u8>>) -> bool {
    let changed = org_list::org_update_statistics(l, Some(&a.cfg));
    *msg = Some(if changed { &b"Statistics cookies updated"[..] } else { b"Statistics cookies are up to date" }.to_vec());
    changed
}
fn cmd_insert_item(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, _msg: &mut Option<Vec<u8>>) -> bool {
    org_list::org_insert_item(l, p, a.arg != 0)
}
fn cmd_indent_item(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, msg: &mut Option<Vec<u8>>) -> bool {
    keep_msg(msg, |m| org_list::org_indent_item(l, p, a.arg, m))
}
fn cmd_move_item(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, msg: &mut Option<Vec<u8>>) -> bool {
    let (arg, swap) = (a.arg, &mut a.swap);
    a.swapped = keep_msg(msg, |m| org_list::org_move_item(l, p, arg, Some(swap), m));
    a.swapped
}
fn cmd_bullet(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, _msg: &mut Option<Vec<u8>>) -> bool {
    org_list::org_cycle_bullet(l, p, a.arg)
}
fn cmd_ctrl_c_minus(l: &mut org_doc::Lines, p: &mut OrgPos, _a: &mut OrgArgs, _msg: &mut Option<Vec<u8>>) -> bool {
    if org_table::org_table_is_line(org_doc::org_line(l, p.line)) {
        return org_table::org_table_insert_hline(l, p);
    }
    org_list::org_ctrl_c_minus(l, p)
}
fn cmd_checkbox(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, msg: &mut Option<Vec<u8>>) -> bool {
    if !keep_msg(msg, |m| org_list::org_toggle_checkbox(l, p, m)) {
        return false;
    }
    org_list::org_update_statistics(l, Some(&a.cfg));
    true
}
fn cmd_template(l: &mut org_doc::Lines, p: &mut OrgPos, _a: &mut OrgArgs, _msg: &mut Option<Vec<u8>>) -> bool {
    org_doc::org_expand_template(l, p)
}
fn cmd_table(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, _msg: &mut Option<Vec<u8>>) -> bool {
    a.table_fn.is_some_and(|f| f(l, p))
}
fn cmd_table_dir(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, msg: &mut Option<Vec<u8>>) -> bool {
    match a.table_dir_fn {
        Some(f) => keep_msg(msg, |m| f(l, p, a.arg, m)),
        None => false,
    }
}

/// f with a message of its own, given to msg only when it sets one (a
/// message already there stays otherwise)
fn keep_msg(msg: &mut Option<Vec<u8>>, f: impl FnOnce(&mut Option<Vec<u8>>) -> bool) -> bool {
    let mut m = None;
    let r = f(&mut m);
    if m.is_some() {
        *msg = m;
    }
    r
}

fn run_table(tab: &Tab, f: TableFn) -> bool {
    {
        let mut a = OrgArgs::new();
        a.table_fn = Some(f);
        org_run(tab, cmd_table, Some(a), false)
    }
}

fn run_table_dir(tab: &Tab, f: TableDirFn, dir: c_int) -> bool {
    {
        let mut a = OrgArgs::new();
        a.table_dir_fn = Some(f);
        a.arg = dir;
        org_run(tab, cmd_table_dir, Some(a), false)
    }
}

/// Shift the timestamp under the cursor: ch 'd' moves the day, else the
/// field under the cursor
fn cmd_timestamp_shift(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, _msg: &mut Option<Vec<u8>>) -> bool {
    let line = org_doc::org_line(l, p.line);
    let b = org_doc::col_to_byte(line, p.col) as c_int;
    let Some((s, e, mut ts)) = org_time::org_timestamp_find(line, b) else {
        return false;
    };
    let f = if a.ch == b'd' { ORG_TS_FIELD_DAY } else { org_time::org_timestamp_field_at(&ts, b - s) };
    org_time::org_timestamp_add(&mut ts, f, if f == ORG_TS_FIELD_MINUTE { 5 * a.arg } else { a.arg });
    let t = org_time::org_timestamp_format(&ts);
    let nl = [&line[..s as usize], &t, &line[e as usize..]].concat();
    l[p.line as usize] = nl;
    true
}

/// Insert text at the cursor; ch 't': replace the timestamp under the cursor
fn cmd_insert_text(l: &mut org_doc::Lines, p: &mut OrgPos, a: &mut OrgArgs, _msg: &mut Option<Vec<u8>>) -> bool {
    let line = org_doc::org_line(l, p.line);
    let b = org_doc::col_to_byte(line, p.col) as c_int;
    let (mut s, mut e) = (b, b);
    if a.ch == b't' {
        if let Some((ts_s, ts_e, _)) = org_time::org_timestamp_find(line, b) {
            (s, e) = (ts_s, ts_e);
        }
    }
    let text = a.text.as_deref().unwrap_or_default();
    let nl = [&line[..s as usize], text, &line[e as usize..]].concat();
    p.col = org_doc::byte_to_col(&nl, s + text.len() as c_int);
    l[p.line as usize] = nl;
    true
}

// ---------------------------------------------------------------------------
// Prompts (Emacs minibuffer)
// ---------------------------------------------------------------------------

fn can_prompt(tab: &Tab) -> bool {
    if emacs_like(tab) {
        return true;
    }
    org_echo_str(tab, "This Org command asks a question: use the Emacs or Org-mode editor mode");
    false
}

/// A minibuffer answer handler of bytes (text, data: None for none)
fn prompt_cb(f: fn(&Tab, Option<&[u8]>, Option<&[u8]>)) -> EmacsPromptFunc {
    Some(std::rc::Rc::new(move |tab, text, data| {
        if let Some(tab) = tab_share(tab) {
            f(&tab, text.map(str::as_bytes), data.map(str::as_bytes));
        }
    }))
}

/// data: "SCHEDULED", "DEADLINE", "<" (active timestamp) or "[" (inactive)
fn on_date_answer(tab: &Tab, text: Option<&[u8]>, data: Option<&[u8]>) {
    let text = text.unwrap_or_default();
    let mut data = data.unwrap_or_default();
    // A leading '@' asks for the time of day too (C-u C-c . / C-u C-c !)
    let with_time = data.first() == Some(&b'@');
    if with_time {
        data = &data[1..];
    }
    let planning = !matches!(data.first(), Some(b'<' | b'['));
    let mut a = OrgArgs::new();
    if planning && (text.eq_ignore_ascii_case(b"none") || text.eq_ignore_ascii_case(b"remove")) {
        a.text = Some(data.to_vec());
        a.text2 = None;
        // SAFETY: the tab of the minibuffer, open while it asks
        if org_run(tab, cmd_planning, Some(a), false) {
            echo_bytes(tab, &[data, b" removed"].concat());
        }
        return;
    }
    let mut ts = OrgTimestamp::default();
    ts.active = (data.first() != Some(&b'[')) as Gboolean;
    let Some(now) = now_local() else { return };
    let ok = org_time::org_timestamp_read(Some(text), &now, &mut ts);
    if ok && with_time && ts.has_time == FALSE {
        ts.has_time = TRUE;
        ts.hour = now.hour();
        ts.minute = now.minute();
    }
    if !ok {
        echo_bytes(tab, &[b"Cannot read the date \"", text, b"\""].concat());
        return;
    }
    let t = org_time::org_timestamp_format(&ts);
    if planning {
        a.text = Some(data.to_vec());
        a.text2 = Some(t.clone());
        // SAFETY: the tab of the minibuffer, open while it asks
        if org_run(tab, cmd_planning, Some(a), false) {
            echo_bytes(tab, &[data, b" ", &t].concat());
        }
    } else {
        a.text = Some(t);
        a.ch = b't';
        org_run(tab, cmd_insert_text, Some(a), false);
    }
}

fn prompt_date(tab: &Tab, what: &CStr) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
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
        let data = String::from_utf8_lossy(&[if with_time { &b"@"[..] } else { &b""[..] }, w].concat()).into_owned();
        emacs_prompt(EditorTab::as_raw(tab), &String::from_utf8_lossy(&prompt), "", prompt_cb(on_date_answer), Some(data));
    }
}

fn on_tags_answer(tab: &Tab, text: Option<&[u8]>, _data: Option<&[u8]>) {
    let mut a = OrgArgs::new();
    a.text = text.map(<[u8]>::to_vec);
    org_run(tab, cmd_tags, Some(a), false);
}

fn prompt_tags(tab: &Tab) {
    {
        if !can_prompt(tab) {
            return;
        }
        let lines = buffer_lines(tab);
        let h = org_doc::org_heading_at(&lines, cursor_pos(tab).line);
        if h < 0 {
            org_echo_str(tab, "Before first heading");
            return;
        }
        let cfg = org_doc::org_todo_config_new(&lines);
        let tags = org_doc::org_get_tags(&lines, h, Some(&cfg)).unwrap_or_default();
        let initial = String::from_utf8_lossy(if tags.len() >= 2 { &tags[1..tags.len() - 1] } else { b"" }).into_owned();
        emacs_prompt(EditorTab::as_raw(tab), "Tags (a:b or a b): ", &initial, prompt_cb(on_tags_answer), None);
        let tag_names = org_doc::org_collect_tags(&lines, Some(&cfg)).iter().map(|t| String::from_utf8_lossy(t).into_owned()).collect();
        emacs_prompt_set_completions(EditorTab::as_raw(tab), tag_names, true);
    }
}

fn on_link_desc_answer(tab: &Tab, text: Option<&[u8]>, target: Option<&[u8]>) {
    let link = org_doc::org_link_format(target.unwrap_or_default(), text);
    let mut a = OrgArgs::new();
    a.text = Some(link);
    org_run(tab, cmd_insert_text, Some(a), false);
}

fn on_link_answer(tab: &Tab, text: Option<&[u8]>, _data: Option<&[u8]>) {
    let text = String::from_utf8_lossy(text.unwrap_or_default()).into_owned();
    let target = text.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')); // g_strstrip()
    if target.is_empty() {
        org_echo_str(tab, "No link inserted");
        return;
    }
    emacs_prompt(EditorTab::as_raw(tab), "Description: ", "", prompt_cb(on_link_desc_answer), Some(target.to_string()));
}

fn prompt_link(tab: &Tab) {
    {
        if !can_prompt(tab) {
            return;
        }
        emacs_prompt(EditorTab::as_raw(tab), "Link (URL, file:path, *Heading): ", "", prompt_cb(on_link_answer), None);
        // Tab completes internal links to the headings of the file
        let lines = buffer_lines(tab);
        let cfg = org_doc::org_todo_config_new(&lines);
        let mut targets: Vec<String> = Vec::new();
        for l in &lines {
            let Some(h) = org_doc::org_heading_parse(l, Some(&cfg)) else { continue };
            if let Some(title) = h.title.filter(|t| !t.is_empty()) {
                targets.push(format!("*{}", String::from_utf8_lossy(&title)));
            }
        }
        emacs_prompt_set_completions(EditorTab::as_raw(tab), targets, false);
    }
}

// ---------------------------------------------------------------------------
// Links, navigation, sparse trees
// ---------------------------------------------------------------------------

fn goto_line(tab: &Tab, line: c_int) {
    place_cursor(tab, line, 0); // the cursor handler reveals it
}

unsafe fn launch_uri(app: App, uri: *const c_char) {
    let launcher = gtk::gtk_uri_launcher_new(uri);
    crate::test_hooks::gtk_uri_launcher_launch(launcher.cast(), app.window.ptr().cast(), null_mut(), null_mut(), null_mut());
    gobject::g_object_unref(launcher.cast());
}

fn open_link(tab: &Tab) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let pos = cursor_pos(tab);
        let l = line_text(tab, pos.line);
        let found = org_doc::org_link_at(cbytes(l), org_doc::col_to_byte(cbytes(l), pos.col) as c_int);
        glib::g_free(l.cast());
        let Some(found) = found else {
            org_echo_str(tab, "No link under the cursor");
            return;
        };
        let target_c = crate::glib::cstring(&found);
        let target = target_c.as_ptr();
        let app = tab.app;
        let tb = cbytes(target);
        if !glib::g_strstr_len(target, -1, c"://".as_ptr()).is_null() || tb.starts_with(b"mailto:") {
            launch_uri(app_static(app), target);
            org_echo(tab, target);
            return;
        }
        let is_file = tb.starts_with(b"file:")
            || tb.first() == Some(&b'/')
            || tb.starts_with(b"./")
            || tb.starts_with(b"../")
            || tb.starts_with(b"~/");
        if !is_file {
            let lines = buffer_lines(tab);
            let cfg = org_doc::org_todo_config_new(&lines);
            let line = org_doc::org_link_find_internal(&lines, Some(&cfg), tb);
            if line >= 0 {
                goto_line(tab, line);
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
        } else if glib::g_path_is_absolute(path) == FALSE && tab.path.is_set() {
            let dir = glib::g_path_get_dirname(tab.path.cstring().as_deref()
                .map_or(std::ptr::null(), std::ffi::CStr::as_ptr));
            let p = glib::g_build_filename(dir, path, null::<c_char>());
            glib::g_free(dir.cast());
            glib::g_free(path.cast());
            path = p;
        }
        if glib::g_file_test(path, glib::G_FILE_TEST_IS_REGULAR) != FALSE {
            let ctype = gtk4::gio::ffi::g_content_type_guess(path, null(), 0, null_mut());
            let text = gtk4::gio::ffi::g_content_type_is_a(ctype, c"text/plain".as_ptr()) != FALSE
                || is_org_file(crate::glib::cstr(path).unwrap_or_default());
            glib::g_free(ctype.cast());
            if text {
                let path = crate::glib::cstr(path).unwrap_or_default();
                editor_open(app_static(app), crate::glib::basename(path), path);
            } else {
                let uri = glib::g_filename_to_uri(path, null(), null_mut());
                launch_uri(app_static(app), uri);
                glib::g_free(uri.cast());
            }
        } else if glib::g_file_test(path, glib::G_FILE_TEST_IS_DIR) != FALSE {
            let uri = glib::g_filename_to_uri(path, null(), null_mut());
            launch_uri(app_static(app), uri);
            glib::g_free(uri.cast());
        } else {
            echo_bytes(tab, &[b"No match for link \"", cbytes(target), b"\""].concat());
        }
        glib::g_free(path.cast());
    }
}

#[derive(Clone, Copy, PartialEq)]
enum OrgNav {
    Next,
    Prev,
    Forward,
    Backward,
    Up,
}

fn navigate(tab: &Tab, nav: OrgNav) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let lines = buffer_lines(tab);
        let line = cursor_pos(tab).line;
        let target = match nav {
            OrgNav::Next | OrgNav::Prev => {
                let dir = if nav == OrgNav::Next { 1 } else { -1 };
                let mut t = org_doc::org_heading_next(&lines, line, dir, false);
                while t >= 0 && line_hidden(tab, t) {
                    t = org_doc::org_heading_next(&lines, t, dir, false);
                }
                t
            }
            OrgNav::Forward => org_doc::org_heading_next(&lines, line, 1, true),
            OrgNav::Backward => org_doc::org_heading_next(&lines, line, -1, true),
            OrgNav::Up => {
                let h = org_doc::org_heading_at(&lines, line);
                if h >= 0 {
                    org_doc::org_heading_parent(&lines, h)
                } else {
                    -1
                }
            }
        };
        if target < 0 {
            org_echo(tab, if nav == OrgNav::Up { c"Already at top level of the outline" } else { c"No more headings" }.as_ptr());
            return;
        }
        goto_line(tab, target);
    }
}

/// Show only the headings that match (TODO entries, or a regexp) and the
/// headings above them
fn sparse_tree(tab: &Tab, re: Option<&gtk4::glib::Regex>) {
    {
        let lines = buffer_lines(tab);
        let cfg = org_doc::org_todo_config_new(&lines);
        let n = lines.len() as c_int;
        let mut keep = vec![false; n as usize];
        let mut count = 0;
        let mut before_first = true;
        for i in 0..n {
            let l = org_doc::org_line(&lines, i);
            if org_doc::heading_level(l) > 0 {
                before_first = false;
            }
            if before_first || (i == n - 1 && l.is_empty()) {
                keep[i as usize] = true;
                continue;
            }
            if org_doc::heading_level(l) == 0 {
                continue;
            }
            let mut matched = false;
            if let Some(re) = re {
                let ee = org_doc::org_entry_end(&lines, i);
                for j in i..ee {
                    let line = String::from_utf8_lossy(org_doc::org_line(&lines, j)).into_owned();
                    if re.match_(gtk4::glib::GString::from(line).as_gstr(), gtk4::glib::RegexMatchFlags::DEFAULT).is_ok_and(|mi| mi.matches()) {
                        matched = true;
                        keep[j as usize] = true;
                    }
                }
            } else {
                let kw = org_doc::org_heading_parse(l, Some(&cfg)).and_then(|h| h.keyword);
                matched = kw.is_some_and(|k| !org_doc::org_todo_is_done(Some(&cfg), &k));
            }
            if !matched {
                continue;
            }
            count += 1;
            keep[i as usize] = true;
            let mut p = org_doc::org_heading_parent(&lines, i);
            while p >= 0 && !keep[p as usize] {
                keep[p as usize] = true;
                p = org_doc::org_heading_parent(&lines, p);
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
        let m = if re.is_none() {
            format!("{count} TODO entries found")
        } else {
            format!("{count} match{} found", if count == 1 { "" } else { "es" })
        };
        echo_bytes(tab, m.as_bytes());
    }
}

fn on_regexp_answer(tab: &Tab, text: Option<&[u8]>, _data: Option<&[u8]>) {
    let Some(text) = text.filter(|t| !t.is_empty()) else { return };
    let pattern = String::from_utf8_lossy(text).into_owned();
    match gtk4::glib::Regex::new(&pattern, gtk4::glib::RegexCompileFlags::CASELESS, gtk4::glib::RegexMatchFlags::DEFAULT) {
        // SAFETY: the tab of the minibuffer, open while it asks
        Ok(Some(re)) => sparse_tree(tab, Some(&re)),
        Ok(None) => {}
        Err(err) => echo_bytes(tab, err.message().as_bytes()),
    }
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

fn line_ctx(tab: &Tab) -> LineCtx {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let l = line_text(tab, cursor_pos(tab).line);
        let heading = org_doc::heading_level(cbytes(l)) > 0;
        let table = org_table::org_table_is_line(cbytes(l));
        let item = !heading && org_list::org_item_parse(cbytes(l)).is_some();
        glib::g_free(l.cast());
        LineCtx { heading, table, item }
    }
}

fn run_simple(tab: &Tab, cmd: OrgCmd, arg: c_int, ch: u8, remap: bool) -> bool {
    {
        let mut a = OrgArgs::new();
        a.arg = arg;
        a.ch = ch;
        org_run(tab, cmd, Some(a), remap)
    }
}

/// The item at line has a checkbox
fn item_has_checkbox(lines: &[Vec<u8>], item: c_int) -> bool {
    item >= 0 && org_list::org_item_parse(org_doc::org_line(&lines, item)).is_some_and(|it| it.checkbox != 0)
}

/// C-c C-c: what makes sense on the cursor line
fn ctrl_c_ctrl_c(tab: &Tab) {
    {
        let c = line_ctx(tab);
        if c.table {
            run_table(tab, org_table::org_table_align);
            return;
        }
        let lines = buffer_lines(tab);
        let line = cursor_pos(tab).line;
        let item = org_list::org_item_at(&lines, line);
        let checkbox = item_has_checkbox(&lines, item);
        let l = org_doc::org_line(&lines, line);
        let has = |n: &[u8]| l.windows(n.len()).any(|w| w == n);
        let cookie = l.contains(&b'[') && (has(b"/]") || has(b"%]"));
        let keyword = l.starts_with(b"#+");
        if checkbox {
            run_simple(tab, cmd_checkbox, 0, 0, false);
        } else if cookie {
            run_simple(tab, cmd_stats, 0, 0, false);
        } else if c.heading {
            prompt_tags(tab);
        } else if keyword {
            org_echo_str(tab, "Local setup has been refreshed");
        } else {
            org_echo_str(tab, "C-c C-c can do nothing useful here");
        }
    }
}

fn do_action(tab: &Tab, act: Act) -> bool {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        match act {
            Act::Cycle => {
                let lines = buffer_lines(tab);
                let ok = cycle_at(tab, &lines, cursor_pos(tab).line);
                if !ok {
                    org_echo_str(tab, "Nothing to fold here");
                }
                true
            }
            Act::GlobalCycle => {
                global_cycle(tab);
                true
            }
            Act::ShowAll => {
                show_all(tab);
                gobject::g_object_set_data(tab.buffer.ptr().cast(), GLOBAL_STATE_KEY.as_ptr(), null_mut());
                org_echo_str(tab, "SHOW ALL");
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
                sparse_tree(tab, None);
                true
            }
            Act::RegexpTree => {
                if can_prompt(tab) {
                    emacs_prompt(EditorTab::as_raw(tab), "Regexp: ", "", prompt_cb(on_regexp_answer), None);
                }
                true
            }
            Act::TableAlign => {
                if !run_table(tab, org_table::org_table_align) {
                    org_echo_str(tab, "Not in a table");
                }
                true
            }
        }
    }
}

/// Add the Org commands' names to names (M-x completion) in an Org tab
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn orgmode_editor_add_command_names(tab: *mut EditorTab, names: &mut Vec<String>) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if orgmode_editor_is_org(EditorTab::as_raw(tab)) == FALSE {
        return;
    }
    names.extend(COMMANDS.iter().map(|(name, _)| name.to_string_lossy().into_owned()));
}

/// # Safety
/// `tab` is NULL or an editor tab, `name` NULL or a C string.
pub unsafe extern "C" fn orgmode_editor_command(tab: *mut EditorTab, name: *const c_char) -> Gboolean {
    let Some(tab) = tab_share(tab) else { return FALSE };
    let tab = &tab;
    if orgmode_editor_is_org(EditorTab::as_raw(tab)) == FALSE {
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

fn undefined_key(tab: &Tab, prefix: &[u8], keyval: c_uint, ctrl: bool) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let name = gdk::gdk_keyval_name(keyval);
        let name = if name.is_null() { &b"?"[..] } else { cbytes(name) };
        echo_bytes(tab, &[prefix, b" ", if ctrl { &b"C-"[..] } else { &b""[..] }, name, b" is undefined"].concat());
    }
}

/// Second key of C-c, C-c C-x, C-c /, C-c ,
unsafe fn handle_prefix(tab: &Tab, st: *mut EditorModeState, keyval: c_uint, state: c_uint) -> bool {
    let prefix: OrgPrefix = (*st).org_prefix;
    (*st).org_prefix = ORG_PREFIX_NONE;
    org_echo_str(tab, ""); // commands below may echo their own message
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let k = gdk::gdk_keyval_to_lower(keyval);
    if (ctrl && k == key(gdk::GDK_KEY_g)) || keyval == key(gdk::GDK_KEY_Escape) {
        org_echo_str(tab, "Quit");
        return true;
    }
    if prefix == ORG_PREFIX_PRIORITY {
        if keyval == key(gdk::GDK_KEY_space) {
            run_simple(tab, cmd_priority, 0, b' ', false);
        } else if k >= key(gdk::GDK_KEY_a) && k <= key(gdk::GDK_KEY_z) {
            run_simple(tab, cmd_priority, 0, b'A' + (k - key(gdk::GDK_KEY_a)) as u8, false);
        } else {
            org_echo_str(tab, "Priority must be a letter (SPC removes it)");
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
            org_echo_str(tab, "Priority A-C (SPC removes it): ");
            return true;
        }
        gdk::GDK_KEY_slash => {
            (*st).org_prefix = ORG_PREFIX_SPARSE;
            org_echo_str(tab, "Sparse tree: [t]odo entries, [/] regexp");
            return true;
        }
        gdk::GDK_KEY_x => {
            (*st).org_prefix = ORG_PREFIX_C_C_C_X;
            org_echo_str(tab, "C-c C-x-");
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
    let Some(tab) = tab_share(tab) else { return FALSE };
    let tab = &tab;
    if orgmode_editor_is_org(EditorTab::as_raw(tab)) == FALSE || mode_state(EditorTab::as_raw(tab)).is_null() {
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
        let in_item = org_list::org_item_at(&lines, cursor_pos(tab).line) >= 0;
        return in_item as Gboolean;
    }
    FALSE
}

/// Alt (+Shift) + arrows: structure editing
fn handle_meta_arrow(tab: &Tab, keyval: c_uint, shift: bool) -> bool {
    {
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
        let in_item = org_list::org_item_at(&lines, cursor_pos(tab).line) >= 0;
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
}

/// Shift + arrows: timestamps, TODO keywords, priorities, bullets
fn handle_shift_arrow(tab: &Tab, keyval: c_uint) -> bool {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if has_selection(tab) {
            return false;
        }
        let horizontal = keyval == key(gdk::GDK_KEY_Left) || keyval == key(gdk::GDK_KEY_Right);
        let dir = if keyval == key(gdk::GDK_KEY_Right) || keyval == key(gdk::GDK_KEY_Up) { 1 } else { -1 };
        let pos = cursor_pos(tab);
        let l = line_text(tab, pos.line);
        let on_ts = org_time::org_timestamp_find(cbytes(l), org_doc::col_to_byte(cbytes(l), pos.col) as c_int).is_some();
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
}

/// TAB without modifiers
fn handle_tab(tab: &Tab, can_insert: bool) -> bool {
    {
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
        let mut done = cycle_at(tab, &lines, pos.line);
        if !done && c.item && can_insert {
            // An empty item: TAB changes its level
            let l = org_doc::org_line(&lines, pos.line);
            if org_list::org_item_parse(l).is_some_and(|it| l.get(it.content as usize).is_none())
                && pos.col == org_doc::width(l)
            {
                done = run_simple(tab, cmd_indent_item, 1, 0, false) || run_simple(tab, cmd_indent_item, -1, 0, false);
            }
        }
        done
    }
}

/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn orgmode_editor_handle_key(_app: App, tab: *mut EditorTab, keyval: c_uint,
                                                   state: c_uint) -> Gboolean {
    let Some(tab) = tab_share(tab) else { return FALSE };
    let tab = &tab;
    if orgmode_editor_is_org(EditorTab::as_raw(tab)) == FALSE || mode_state(EditorTab::as_raw(tab)).is_null() {
        return FALSE;
    }
    let st = state_of(tab);
    if (*st).emacs_prefix != EMACS_PREFIX_NONE || is_modifier_key(keyval) {
        return FALSE;
    }

    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    let shift = state & gdk::GDK_SHIFT_MASK != 0;
    let can_insert = !(tab.mode.get() == EDITOR_MODE_VIM && vim_is_inserting(EditorTab::as_raw(tab)) == FALSE);

    if (*st).org_prefix != ORG_PREFIX_NONE {
        return handle_prefix(tab, st, keyval, state) as Gboolean;
    }

    if emacs_like(tab) && ctrl && !alt && !shift && (keyval == key(gdk::GDK_KEY_c) || keyval == key(gdk::GDK_KEY_C)) {
        (*st).org_prefix = ORG_PREFIX_C_C;
        org_echo_str(tab, "C-c-");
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
        let in_item = org_list::org_item_at(&lines, cursor_pos(tab).line) >= 0 && !line_ctx(tab).heading;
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
        let item = org_list::org_item_at(&lines, cursor_pos(tab).line);
        let bx = item_has_checkbox(&lines, item);
        if bx {
            run_simple(tab, cmd_checkbox, 0, 0, false);
            return TRUE;
        }
    }
    FALSE
}
