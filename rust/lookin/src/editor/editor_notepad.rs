//! Notepad editor mode (src/editor/editor_modes_private.h, editor_modes.h):
//! the find / replace, go to line and save-as bars below the view, the
//! status bar, and the Windows-style keys (with the VS Code keys of code
//! navigation and whole lines).

use crate::editor::editor::editor_save_current;
use crate::editor::editor_modes::editor_mode_message;
use crate::editor::editor_modes::{editor_bar_label_shrinkable, editor_mode_align_text, editor_mode_goto_line,
                                editor_save_tab_as};
use crate::code::code_actions::{code_actions_format, code_actions_show};
use crate::code::code_complete::code_complete_trigger;
use crate::code::code_goto::code_goto_implementation;
use crate::code::code_help::{code_help_show, code_help_signature};
use crate::code::code_nav::{code_nav_back, code_nav_forward, code_nav_goto_definition, CodeNavMessageFunc};
use crate::code::code_problems::{code_problems_show, code_problems_step};
use crate::code::code_refs_find::code_refs_find;
use crate::code::code_rename::code_rename_start;
use crate::code::code_symbols::code_symbols_show;
use crate::code::code_workspace_symbols::code_workspace_symbols_show;
use crate::core::app_events::{app_emit, APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_FOCUS_PREV_PANEL};
use crate::core::app_types::EditorTab;
use crate::editor::editor_info::editor_info_clear_diag_classes;
use crate::editor::editor_lines::{editor_lines_delete, editor_lines_duplicate, editor_lines_move,
                                  editor_lines_toggle_comment};
use crate::editor::editor_modes_private::{connect, tag_strings, EditorModeState};
use crate::editor::editor_tagbar::editor_tagbar_toggle;
use crate::gettext::{ntr, tr};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::theme::icons::icon_button_new;
use gtk4::ffi as gtk;
use gtk4::ffi::{GtkTextIter, GtkTextTag, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

// While the find bar is open, matches are tagged (palette roles
// editor_match and editor_match_current) rather than selected: the
// selection of an unfocused view is too faint to see. Closing the bar
// selects the match.
const NP_MATCH_TAG: &CStr = c"np-search-match";
const NP_CURRENT_TAG: &CStr = c"np-search-current";
const NP_MAX_TAGGED: c_int = 10000;
const NP_FLAGS: gtk::GtkTextSearchFlags = gtk::GTK_TEXT_SEARCH_TEXT_ONLY | gtk::GTK_TEXT_SEARCH_CASE_INSENSITIVE;
const G_CONNECT_SWAPPED: c_uint = 2;

fn key(k: c_int) -> c_uint {
    k as c_uint
}

fn message_fn() -> CodeNavMessageFunc {
    Some(editor_mode_message)
}

unsafe fn iter() -> GtkTextIter {
    std::mem::zeroed()
}

unsafe fn np_state(tab: *mut EditorTab) -> *mut EditorModeState {
    if tab.is_null() {
        null_mut()
    } else {
        (*tab).mode_state.cast()
    }
}

unsafe fn np_find_open(st: *mut EditorModeState) -> bool {
    !(*st).np_find_bar.is_null() && gtk::gtk_widget_get_visible((*st).np_find_bar) != FALSE
}

unsafe fn np_query(st: *mut EditorModeState) -> *const c_char {
    gtk::gtk_editable_get_text((*st).np_find_entry.cast())
}

unsafe fn query_empty(st: *mut EditorModeState) -> bool {
    *np_query(st) == 0
}

unsafe fn np_status(st: *mut EditorModeState, msg: *const c_char) {
    if st.is_null() || (*st).np_status_label.is_null() {
        return;
    }
    (*st).diag_shown = FALSE;
    editor_info_clear_diag_classes((*st).np_status_label);
    gtk::gtk_label_set_text((*st).np_status_label.cast(), if msg.is_null() { c"".as_ptr() } else { msg });
}

unsafe fn np_not_found(st: *mut EditorModeState) {
    let fmt = tr("Cannot find \"%s\"");
    let msg = glib::g_strdup_printf(fmt.as_ptr(), np_query(st));
    np_status(st, msg);
    glib::g_free(msg.cast());
}

unsafe fn np_tag(b: *mut gtk::GtkTextBuffer, name: &CStr, bg: &CStr) -> *mut GtkTextTag {
    let table = gtk::gtk_text_buffer_get_tag_table(b);
    let t = tag_strings(b, name, true, &[(c"background", bg)]);
    // Above the syntax highlighting
    gtk::gtk_text_tag_set_priority(t, gtk::gtk_text_tag_table_get_size(table) - 1);
    t
}

unsafe fn np_clear_tags(tab: *mut EditorTab) {
    let table = gtk::gtk_text_buffer_get_tag_table((*tab).buffer);
    let (mut s, mut e) = (iter(), iter());
    gtk::gtk_text_buffer_get_bounds((*tab).buffer, &mut s, &mut e);
    for name in [NP_MATCH_TAG, NP_CURRENT_TAG] {
        let t = gtk::gtk_text_tag_table_lookup(table, name.as_ptr());
        if !t.is_null() {
            gtk::gtk_text_buffer_remove_tag((*tab).buffer, t, &s, &e);
        }
    }
}

/// Tag every match of the query and the current one
unsafe fn np_highlight(tab: *mut EditorTab, st: *mut EditorModeState) {
    np_clear_tags(tab);
    let q = np_query(st);
    if *q == 0 {
        return;
    }
    let all = np_tag((*tab).buffer, NP_MATCH_TAG, c"@editor_match");
    let (mut it, mut s, mut e) = (iter(), iter(), iter());
    gtk::gtk_text_buffer_get_start_iter((*tab).buffer, &mut it);
    let mut n = 0;
    while n < NP_MAX_TAGGED && gtk::gtk_text_iter_forward_search(&it, q, NP_FLAGS, &mut s, &mut e, null_mut()) != FALSE {
        gtk::gtk_text_buffer_apply_tag((*tab).buffer, all, &s, &e);
        it = e;
        n += 1;
    }
    if (*st).np_ms >= 0 {
        gtk::gtk_text_buffer_get_iter_at_offset((*tab).buffer, &mut s, (*st).np_ms);
        gtk::gtk_text_buffer_get_iter_at_offset((*tab).buffer, &mut e, (*st).np_me);
        gtk::gtk_text_buffer_apply_tag((*tab).buffer, np_tag((*tab).buffer, NP_CURRENT_TAG, c"@editor_match_current"),
                                       &s, &e);
    }
}

/// Show the match found: tagged while the bar is open (the cursor at its
/// start), selected otherwise
unsafe fn np_show_match(tab: *mut EditorTab, st: *mut EditorModeState, s: *mut GtkTextIter, e: *mut GtkTextIter) {
    if np_find_open(st) {
        (*st).np_ms = gtk::gtk_text_iter_get_offset(s);
        (*st).np_me = gtk::gtk_text_iter_get_offset(e);
        gtk::gtk_text_buffer_place_cursor((*tab).buffer, s);
        np_highlight(tab, st);
    } else {
        gtk::gtk_text_buffer_select_range((*tab).buffer, e, s);
    }
    gtk::gtk_text_view_scroll_to_iter((*tab).view.cast(), s, 0.1, FALSE, 0.0, 0.0);
}

/// Search the query from `from` (a match may start there going forward, end
/// there going backward), around the end of the text
unsafe fn np_search_from(tab: *mut EditorTab, st: *mut EditorModeState, from: *const GtkTextIter, forward: bool) -> bool {
    let q = np_query(st);
    if *q == 0 {
        return false;
    }
    let (mut s, mut e, mut edge) = (iter(), iter(), iter());
    let mut found;
    if forward {
        found = gtk::gtk_text_iter_forward_search(from, q, NP_FLAGS, &mut s, &mut e, null_mut()) != FALSE;
        if !found {
            gtk::gtk_text_buffer_get_start_iter((*tab).buffer, &mut edge);
            found = gtk::gtk_text_iter_forward_search(&edge, q, NP_FLAGS, &mut s, &mut e, null_mut()) != FALSE;
        }
    } else {
        found = gtk::gtk_text_iter_backward_search(from, q, NP_FLAGS, &mut s, &mut e, null_mut()) != FALSE;
        if !found {
            gtk::gtk_text_buffer_get_end_iter((*tab).buffer, &mut edge);
            found = gtk::gtk_text_iter_backward_search(&edge, q, NP_FLAGS, &mut s, &mut e, null_mut()) != FALSE;
        }
    }
    if !found {
        (*st).np_ms = -1;
        (*st).np_me = -1;
        if np_find_open(st) {
            np_highlight(tab, st);
        }
        np_not_found(st);
        return false;
    }
    np_show_match(tab, st, &mut s, &mut e);
    np_status(st, c"".as_ptr());
    true
}

/// Find Next / Find Previous (F3 / Shift+F3): from the cursor, past the
/// current match or selection
unsafe fn np_find_again(tab: *mut EditorTab, st: *mut EditorModeState, forward: bool) -> bool {
    let (mut s, mut e) = (iter(), iter());
    let has_sel = gtk::gtk_text_buffer_get_selection_bounds((*tab).buffer, &mut s, &mut e) != FALSE;
    let mut from = if forward { e } else { s };
    if forward && !has_sel && (*st).np_ms >= 0 && gtk::gtk_text_iter_get_offset(&from) == (*st).np_ms {
        gtk::gtk_text_iter_forward_char(&mut from);
    }
    np_search_from(tab, st, &from, forward)
}

/// Typing in the find entry: first match from where the search started
unsafe extern "C" fn on_np_find_changed(_entry: *mut c_void, user_data: *mut c_void) {
    let tab: *mut EditorTab = user_data.cast();
    let st = np_state(tab);
    if st.is_null() || (*st).np_setting != FALSE || !np_find_open(st) {
        return;
    }
    let mut origin = iter();
    gtk::gtk_text_buffer_get_iter_at_offset((*tab).buffer, &mut origin, (*st).np_origin);
    if query_empty(st) {
        (*st).np_ms = -1;
        (*st).np_me = -1;
        np_clear_tags(tab);
        gtk::gtk_text_buffer_place_cursor((*tab).buffer, &origin);
        np_status(st, c"".as_ptr());
        return;
    }
    if !np_search_from(tab, st, &origin, true) {
        gtk::gtk_text_buffer_place_cursor((*tab).buffer, &origin);
    }
}

/// The text changed under the bar (typing in the view): tags again
unsafe extern "C" fn on_np_buffer_changed(_buffer: *mut c_void, user_data: *mut c_void) {
    let tab: *mut EditorTab = user_data.cast();
    let st = np_state(tab);
    if st.is_null() || (*st).np_replacing != FALSE || !np_find_open(st) {
        return;
    }
    (*st).np_ms = -1;
    (*st).np_me = -1;
    np_highlight(tab, st);
}

unsafe extern "C" fn on_np_find_next_clicked(_btn: *mut c_void, user_data: *mut c_void) {
    let tab: *mut EditorTab = user_data.cast();
    np_find_again(tab, np_state(tab), true);
}

unsafe extern "C" fn on_np_find_prev_clicked(_btn: *mut c_void, user_data: *mut c_void) {
    let tab: *mut EditorTab = user_data.cast();
    np_find_again(tab, np_state(tab), false);
}

/// The match to replace: the current one, else a selection equal to the query
unsafe fn np_replace_target(tab: *mut EditorTab, st: *mut EditorModeState, s: *mut GtkTextIter, e: *mut GtkTextIter)
                            -> bool {
    if (*st).np_ms >= 0 {
        gtk::gtk_text_buffer_get_iter_at_offset((*tab).buffer, s, (*st).np_ms);
        gtk::gtk_text_buffer_get_iter_at_offset((*tab).buffer, e, (*st).np_me);
    } else if gtk::gtk_text_buffer_get_selection_bounds((*tab).buffer, s, e) == FALSE {
        return false;
    }
    let (mut ms, mut me) = (iter(), iter());
    gtk::gtk_text_iter_forward_search(s, np_query(st), NP_FLAGS, &mut ms, &mut me, e) != FALSE
        && gtk::gtk_text_iter_equal(&ms, s) != FALSE
        && gtk::gtk_text_iter_equal(&me, e) != FALSE
}

unsafe extern "C" fn on_np_replace_clicked(_btn: *mut c_void, user_data: *mut c_void) {
    let tab: *mut EditorTab = user_data.cast();
    let st = np_state(tab);
    if query_empty(st) {
        return;
    }
    let (mut s, mut e) = (iter(), iter());
    if !np_replace_target(tab, st, &mut s, &mut e) {
        // Nothing to replace yet: find it first, as Notepad does
        np_find_again(tab, st, true);
        return;
    }
    let r = gtk::gtk_editable_get_text((*st).np_replace_entry.cast());
    (*st).np_replacing = TRUE;
    gtk::gtk_text_buffer_begin_user_action((*tab).buffer);
    gtk::gtk_text_buffer_delete((*tab).buffer, &mut s, &mut e);
    gtk::gtk_text_buffer_insert((*tab).buffer, &mut s, r, -1);
    gtk::gtk_text_buffer_end_user_action((*tab).buffer);
    (*st).np_replacing = FALSE;
    (*st).np_ms = -1;
    (*st).np_me = -1;
    gtk::gtk_text_buffer_place_cursor((*tab).buffer, &s);
    if np_search_from(tab, st, &s, true) {
        np_status(st, tr("Occurrence replaced").as_ptr());
    }
}

unsafe extern "C" fn on_np_replace_all_clicked(_btn: *mut c_void, user_data: *mut c_void) {
    let tab: *mut EditorTab = user_data.cast();
    let st = np_state(tab);
    let q = np_query(st);
    if *q == 0 {
        return;
    }
    let r = gtk::gtk_editable_get_text((*st).np_replace_entry.cast());
    let mut count: c_int = 0;
    let (mut it, mut s, mut e) = (iter(), iter(), iter());
    (*st).np_replacing = TRUE;
    gtk::gtk_text_buffer_begin_user_action((*tab).buffer);
    gtk::gtk_text_buffer_get_start_iter((*tab).buffer, &mut it);
    while gtk::gtk_text_iter_forward_search(&it, q, NP_FLAGS, &mut s, &mut e, null_mut()) != FALSE {
        gtk::gtk_text_buffer_delete((*tab).buffer, &mut s, &mut e);
        gtk::gtk_text_buffer_insert((*tab).buffer, &mut s, r, -1); // s moves past the new text
        it = s;
        count += 1;
    }
    gtk::gtk_text_buffer_end_user_action((*tab).buffer);
    (*st).np_replacing = FALSE;
    (*st).np_ms = -1;
    (*st).np_me = -1;
    np_highlight(tab, st);
    if count == 0 {
        np_not_found(st);
    } else {
        let fmt = ntr("Replaced %d occurrence", "Replaced %d occurrences", count as u64);
        let msg = glib::g_strdup_printf(fmt.as_ptr(), count);
        np_status(st, msg);
        glib::g_free(msg.cast());
    }
}

unsafe extern "C" fn on_np_align_btn_clicked(btn: *mut c_void, user_data: *mut c_void) {
    let tab: *mut EditorTab = user_data.cast();
    let tag = gobject::g_object_get_data(btn.cast(), c"align-type".as_ptr()) as *const c_char;
    let t = if tag.is_null() { &b""[..] } else { CStr::from_ptr(tag).to_bytes() };
    let just = match t {
        b"center" => gtk::GTK_JUSTIFY_CENTER,
        b"right" => gtk::GTK_JUSTIFY_RIGHT,
        b"fill" => gtk::GTK_JUSTIFY_FILL,
        _ => gtk::GTK_JUSTIFY_LEFT,
    };
    editor_mode_align_text(tab, just, 80);
}

/// # Safety
/// `tab` is NULL or an editor tab whose Notepad bars are built.
#[no_mangle]
pub unsafe extern "C" fn notepad_show_find(tab: *mut EditorTab, is_replace: Gboolean) {
    let st = np_state(tab);
    if st.is_null() {
        return;
    }
    let (mut s, mut e) = (iter(), iter());
    let has_sel = gtk::gtk_text_buffer_get_selection_bounds((*tab).buffer, &mut s, &mut e) != FALSE;
    (*st).np_origin = gtk::gtk_text_iter_get_offset(&s);
    (*st).np_ms = -1;
    (*st).np_me = -1;
    // A selection on one line becomes the text to find
    if has_sel
        && gtk::gtk_text_iter_get_line(&s) == gtk::gtk_text_iter_get_line(&e)
        && gtk::gtk_text_iter_get_offset(&e) - gtk::gtk_text_iter_get_offset(&s) <= 200
    {
        let sel = gtk::gtk_text_buffer_get_text((*tab).buffer, &s, &e, FALSE);
        (*st).np_setting = TRUE;
        gtk::gtk_editable_set_text((*st).np_find_entry.cast(), sel);
        (*st).np_setting = FALSE;
        glib::g_free(sel.cast());
    }
    gtk::gtk_widget_set_visible((*st).np_goto_bar, FALSE);
    gtk::gtk_widget_set_visible((*st).np_find_bar, TRUE);
    gtk::gtk_widget_set_visible((*st).np_replace_box, is_replace);
    np_highlight(tab, st);
    np_status(st, c"".as_ptr());
    // The focus goes to the text to find, selected: typing replaces it
    gtk::gtk_widget_grab_focus((*st).np_find_entry);
    gtk::gtk_editable_select_region((*st).np_find_entry.cast(), 0, -1);
}

/// Close the find bar; the current match becomes the selection
unsafe fn np_close_find(tab: *mut EditorTab, st: *mut EditorModeState) {
    if !np_find_open(st) {
        return;
    }
    gtk::gtk_widget_set_visible((*st).np_find_bar, FALSE);
    np_clear_tags(tab);
    if (*st).np_ms >= 0 {
        let (mut s, mut e) = (iter(), iter());
        gtk::gtk_text_buffer_get_iter_at_offset((*tab).buffer, &mut s, (*st).np_ms);
        gtk::gtk_text_buffer_get_iter_at_offset((*tab).buffer, &mut e, (*st).np_me);
        gtk::gtk_text_buffer_select_range((*tab).buffer, &e, &s);
    }
    (*st).np_ms = -1;
    (*st).np_me = -1;
}

/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn notepad_hide_find(tab: *mut EditorTab) {
    let st = np_state(tab);
    if st.is_null() {
        return;
    }
    np_close_find(tab, st);
    if !(*tab).view.is_null() {
        gtk::gtk_widget_grab_focus((*tab).view);
    }
}

/// Keys of the find and replace entries: Enter (Shift: previous), F3 /
/// Shift+F3, Escape
unsafe extern "C" fn on_np_entry_key(ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                     state: c_uint, user_data: *mut c_void) -> Gboolean {
    let tab: *mut EditorTab = user_data.cast();
    let st = np_state(tab);
    let entry = gtk::gtk_event_controller_get_widget(ctrl.cast());
    let shift = state & gdk::GDK_SHIFT_MASK != 0;
    let mods = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK) != 0;
    let enter = keyval == key(gdk::GDK_KEY_Return)
        || keyval == key(gdk::GDK_KEY_KP_Enter)
        || keyval == key(gdk::GDK_KEY_ISO_Enter);
    if mods {
        return FALSE;
    }
    if keyval == key(gdk::GDK_KEY_Escape) {
        notepad_hide_find(tab);
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F3) || (enter && (shift || entry == (*st).np_find_entry)) {
        np_find_again(tab, st, !shift);
        return TRUE;
    }
    if enter {
        // the replace entry
        on_np_replace_clicked(null_mut(), tab.cast());
        return TRUE;
    }
    FALSE
}

// ---------------------------------------------------------------------------
// Go to line and Save As bars
// ---------------------------------------------------------------------------

unsafe fn notepad_show_goto(tab: *mut EditorTab) {
    let st = np_state(tab);
    if st.is_null() {
        return;
    }
    let mut it = iter();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    let line = std::ffi::CString::new((gtk::gtk_text_iter_get_line(&it) + 1).to_string()).unwrap_or_default();
    gtk::gtk_editable_set_text((*st).np_goto_entry.cast(), line.as_ptr());
    np_close_find(tab, st);
    gtk::gtk_widget_set_visible((*st).np_goto_bar, TRUE);
    gtk::gtk_widget_grab_focus((*st).np_goto_entry);
    gtk::gtk_editable_select_region((*st).np_goto_entry.cast(), 0, -1);
}

unsafe extern "C" fn notepad_hide_goto(tab: *mut EditorTab) {
    let st = np_state(tab);
    if st.is_null() {
        return;
    }
    gtk::gtk_widget_set_visible((*st).np_goto_bar, FALSE);
    if !(*tab).view.is_null() {
        gtk::gtk_widget_grab_focus((*tab).view);
    }
}

unsafe extern "C" fn on_np_goto_confirm(_w: *mut c_void, user_data: *mut c_void) {
    let tab: *mut EditorTab = user_data.cast();
    let st = np_state(tab);
    let text = gtk::gtk_editable_get_text((*st).np_goto_entry.cast());
    let mut end: *mut c_char = null_mut();
    let line = glib::g_ascii_strtoll(text, &mut end, 10);
    while !end.is_null() && crate::glib::is_space(*end as u8) {
        end = end.add(1);
    }
    if end.cast_const() == text || (!end.is_null() && *end != 0) || line < 1 {
        np_status(st, tr("Type a line number").as_ptr());
        return;
    }
    let total = gtk::gtk_text_buffer_get_line_count((*tab).buffer);
    if line > total as i64 {
        let fmt = ntr("The file has %d line", "The file has %d lines", total as u64);
        let msg = glib::g_strdup_printf(fmt.as_ptr(), total);
        np_status(st, msg);
        glib::g_free(msg.cast());
        return;
    }
    notepad_hide_goto(tab);
    editor_mode_goto_line(tab, line as c_int);
    np_status(st, c"".as_ptr());
}

unsafe extern "C" fn on_np_bar_entry_escape(_ctrl: *mut c_void, keyval: c_uint, _keycode: c_uint, _state: c_uint,
                                            user_data: *mut c_void) -> Gboolean {
    let tab: *mut EditorTab = user_data.cast();
    if keyval != key(gdk::GDK_KEY_Escape) {
        return FALSE;
    }
    notepad_hide_goto(tab);
    notepad_hide_save_as(tab);
    TRUE
}

unsafe extern "C" fn on_np_save_as_confirm(_btn: *mut c_void, user_data: *mut c_void) {
    let tab: *mut EditorTab = user_data.cast();
    let st = np_state(tab);
    let path = gtk::gtk_editable_get_text((*st).np_save_entry.cast());
    if !path.is_null() && *path != 0 {
        editor_save_tab_as((*tab).app, tab, path);
    }
    notepad_hide_save_as(tab);
}

/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn notepad_show_save_as(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).mode_state.is_null() {
        return;
    }
    let st = np_state(tab);
    let name = if (*tab).name.is_null() { c"untitled.txt".as_ptr() } else { (*tab).name.cast_const() };
    gtk::gtk_editable_set_text((*st).np_save_entry.cast(), name);
    gtk::gtk_widget_set_visible((*st).np_save_bar, TRUE);
    gtk::gtk_widget_grab_focus((*st).np_save_entry);
}

/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn notepad_hide_save_as(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).mode_state.is_null() {
        return;
    }
    let st = np_state(tab);
    gtk::gtk_widget_set_visible((*st).np_save_bar, FALSE);
    if !(*tab).view.is_null() {
        gtk::gtk_widget_grab_focus((*tab).view);
    }
}

/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn notepad_reset(tab: *mut EditorTab) {
    let st = np_state(tab);
    if st.is_null() || (*st).np_find_bar.is_null() {
        return;
    }
    np_close_find(tab, st);
    gtk::gtk_widget_set_visible((*st).np_goto_bar, FALSE);
    gtk::gtk_widget_set_visible((*st).np_save_bar, FALSE);
}

// ---------------------------------------------------------------------------
// Bars
// ---------------------------------------------------------------------------

unsafe fn np_add_entry_keys(entry: *mut GtkWidget, cb: *const (), tab: *mut EditorTab) {
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", cb, tab.cast(), 0);
    gtk::gtk_widget_add_controller(entry, keys);
}

unsafe fn np_button(label: &CStr, tooltip: &CStr) -> *mut GtkWidget {
    let btn = gtk::gtk_button_new_with_label(label.as_ptr());
    gtk::gtk_widget_set_tooltip_text(btn, tooltip.as_ptr());
    btn
}

unsafe extern "C" fn on_np_info_clicked(_g: *mut c_void, _n: c_int, _x: f64, _y: f64, data: *mut c_void) {
    let tab: *mut EditorTab = data.cast();
    if !tab.is_null() && !(*tab).app.is_null() {
        code_problems_show((*tab).app, tab);
    }
}

unsafe fn append(bx: *mut GtkWidget, child: *mut GtkWidget) {
    gtk::gtk_box_append(bx.cast(), child);
}

unsafe fn align_button(label: &CStr, tooltip: &CStr, kind: &'static CStr, tab: *mut EditorTab) -> *mut GtkWidget {
    let btn = np_button(label, tooltip);
    gobject::g_object_set_data(btn.cast(), c"align-type".as_ptr(), kind.as_ptr() as *mut c_void);
    connect(btn.cast(), c"clicked", on_np_align_btn_clicked as *const (), tab.cast(), 0);
    btn
}

/// Build the notepad bars (stored in st) below the editor view
///
/// # Safety
/// `tab` is an editor tab with its buffer, `st` its mode state.
#[no_mangle]
pub unsafe extern "C" fn notepad_build_ui(tab: *mut EditorTab, st: *mut EditorModeState) {
    (*st).np_ms = -1;
    (*st).np_me = -1;
    let np_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    let data: *mut c_void = tab.cast();

    // Notepad Find & Replace bar
    let find_bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 4);
    gtk::gtk_widget_add_css_class(find_bar, c"notepad-bar".as_ptr());
    gtk::gtk_widget_set_visible(find_bar, FALSE);

    // Row 1: Find
    let row1 = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    let lbl_f = gtk::gtk_label_new(tr("Find:").as_ptr());
    (*st).np_find_entry = gtk::gtk_entry_new();
    gtk::gtk_widget_set_hexpand((*st).np_find_entry, TRUE);
    let btn_fn = np_button(&tr("Find Next"), &tr("Find Next (Enter / F3)"));
    let btn_fp = np_button(&tr("Find Prev"), &tr("Find Previous (Shift+Enter / Shift+F3)"));
    let btn_fc = icon_button_new(c"window-close".as_ptr(), tr("Close Find Bar (Esc)").as_ptr());

    connect(btn_fn.cast(), c"clicked", on_np_find_next_clicked as *const (), data, 0);
    connect(btn_fp.cast(), c"clicked", on_np_find_prev_clicked as *const (), data, 0);
    connect(btn_fc.cast(), c"clicked", notepad_hide_find as *const (), data, G_CONNECT_SWAPPED);
    connect((*st).np_find_entry.cast(), c"changed", on_np_find_changed as *const (), data, 0);
    np_add_entry_keys((*st).np_find_entry, on_np_entry_key as *const (), tab);

    append(row1, lbl_f);
    append(row1, (*st).np_find_entry);
    append(row1, btn_fn);
    append(row1, btn_fp);
    append(row1, btn_fc);
    append(find_bar, row1);

    // Row 2: Replace
    let row2 = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    let lbl_r = gtk::gtk_label_new(tr("Replace:").as_ptr());
    (*st).np_replace_entry = gtk::gtk_entry_new();
    gtk::gtk_widget_set_hexpand((*st).np_replace_entry, TRUE);
    let btn_rep = np_button(&tr("Replace"), &tr("Replace the match and find the next one (Enter)"));
    let btn_rep_all = np_button(&tr("Replace All"), &tr("Replace every match"));

    connect(btn_rep.cast(), c"clicked", on_np_replace_clicked as *const (), data, 0);
    connect(btn_rep_all.cast(), c"clicked", on_np_replace_all_clicked as *const (), data, 0);
    np_add_entry_keys((*st).np_replace_entry, on_np_entry_key as *const (), tab);

    append(row2, lbl_r);
    append(row2, (*st).np_replace_entry);
    append(row2, btn_rep);
    append(row2, btn_rep_all);

    // Formatting quick buttons in notepad bar
    let btn_al = align_button(&tr("Left"), &tr("Align left (Ctrl+L)"), c"left", tab);
    let btn_ac = align_button(&tr("Center"), &tr("Center (Ctrl+E)"), c"center", tab);
    let btn_ar = align_button(&tr("Right"), &tr("Align right (Ctrl+R)"), c"right", tab);
    append(row2, btn_al);
    append(row2, btn_ac);
    append(row2, btn_ar);

    (*st).np_replace_box = row2;
    append(find_bar, row2);
    (*st).np_find_bar = find_bar;
    connect((*tab).buffer.cast(), c"changed", on_np_buffer_changed as *const (), data, 0);

    // Go to line bar
    let goto_bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_add_css_class(goto_bar, c"notepad-bar".as_ptr());
    gtk::gtk_widget_set_visible(goto_bar, FALSE);
    let lbl_g = gtk::gtk_label_new(tr("Go to line:").as_ptr());
    (*st).np_goto_entry = gtk::gtk_entry_new();
    gtk::gtk_editable_set_width_chars((*st).np_goto_entry.cast(), 8);
    gtk::gtk_entry_set_input_purpose((*st).np_goto_entry.cast(), gtk::GTK_INPUT_PURPOSE_DIGITS);
    let btn_go = np_button(&tr("Go To"), &tr("Go to the line (Enter)"));
    let btn_gc = icon_button_new(c"window-close".as_ptr(), tr("Close (Esc)").as_ptr());
    connect(btn_go.cast(), c"clicked", on_np_goto_confirm as *const (), data, 0);
    connect(btn_gc.cast(), c"clicked", notepad_hide_goto as *const (), data, G_CONNECT_SWAPPED);
    connect((*st).np_goto_entry.cast(), c"activate", on_np_goto_confirm as *const (), data, 0);
    np_add_entry_keys((*st).np_goto_entry, on_np_bar_entry_escape as *const (), tab);
    append(goto_bar, lbl_g);
    append(goto_bar, (*st).np_goto_entry);
    append(goto_bar, btn_go);
    append(goto_bar, btn_gc);
    (*st).np_goto_bar = goto_bar;

    // Save As Bar
    let save_bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_add_css_class(save_bar, c"notepad-bar".as_ptr());
    gtk::gtk_widget_set_visible(save_bar, FALSE);
    let lbl_sa = gtk::gtk_label_new(tr("Save As:").as_ptr());
    (*st).np_save_entry = gtk::gtk_entry_new();
    gtk::gtk_widget_set_hexpand((*st).np_save_entry, TRUE);
    let btn_sa_save = gtk::gtk_button_new_with_label(tr("Save").as_ptr());
    let btn_sa_canc = gtk::gtk_button_new_with_label(tr("Cancel").as_ptr());

    connect(btn_sa_save.cast(), c"clicked", on_np_save_as_confirm as *const (), data, 0);
    connect(btn_sa_canc.cast(), c"clicked", notepad_hide_save_as as *const (), data, G_CONNECT_SWAPPED);
    connect((*st).np_save_entry.cast(), c"activate", on_np_save_as_confirm as *const (), data, 0);
    np_add_entry_keys((*st).np_save_entry, on_np_bar_entry_escape as *const (), tab);

    append(save_bar, lbl_sa);
    append(save_bar, (*st).np_save_entry);
    append(save_bar, btn_sa_save);
    append(save_bar, btn_sa_canc);
    (*st).np_save_bar = save_bar;

    // Notepad Status Bar
    let np_status_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_widget_add_css_class(np_status_box, c"notepad-statusbar".as_ptr());
    (*st).np_file_label = gtk::gtk_label_new(c"".as_ptr());
    editor_bar_label_shrinkable((*st).np_file_label, gtk4::pango::ffi::PANGO_ELLIPSIZE_START);
    gtk::gtk_label_set_xalign((*st).np_file_label.cast(), 0.0);
    (*st).np_status_label = gtk::gtk_label_new(tr("Ready").as_ptr());
    editor_bar_label_shrinkable((*st).np_status_label, gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_xalign((*st).np_status_label.cast(), 0.0);
    gtk::gtk_widget_set_hexpand((*st).np_status_label, TRUE);

    (*st).np_info_label = gtk::gtk_label_new(c"Ln 1, Col 1   |   100%   |   Unix (LF)   |   UTF-8".as_ptr());
    editor_bar_label_shrinkable((*st).np_info_label, gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_xalign((*st).np_info_label.cast(), 1.0);
    gtk::gtk_widget_set_cursor_from_name((*st).np_info_label, c"pointer".as_ptr());
    gtk::gtk_widget_set_tooltip_text((*st).np_info_label, tr("Click to open Problems panel (Ctrl+Shift+M)").as_ptr());
    let info_click = gtk::gtk_gesture_click_new();
    connect(info_click.cast(), c"released", on_np_info_clicked as *const (), data, 0);
    gtk::gtk_widget_add_controller((*st).np_info_label, info_click.cast());

    append(np_status_box, (*st).np_file_label);
    append(np_status_box, (*st).np_status_label);
    append(np_status_box, (*st).np_info_label);

    append(np_box, (*st).np_find_bar);
    append(np_box, (*st).np_goto_bar);
    append(np_box, (*st).np_save_bar);
    append(np_box, np_status_box);
    (*st).np_box = np_box;
}

fn is_modifier_keyval(keyval: c_uint) -> bool {
    [gdk::GDK_KEY_Control_L, gdk::GDK_KEY_Control_R, gdk::GDK_KEY_Shift_L, gdk::GDK_KEY_Shift_R, gdk::GDK_KEY_Alt_L,
     gdk::GDK_KEY_Alt_R, gdk::GDK_KEY_Super_L, gdk::GDK_KEY_Super_R, gdk::GDK_KEY_ISO_Level3_Shift]
        .iter()
        .any(|&k| keyval == key(k))
}

/// keyval is one of the two letters (lower and upper case)
fn letter(keyval: c_uint, lower: c_int, upper: c_int) -> bool {
    keyval == key(lower) || keyval == key(upper)
}

/// # Safety
/// `tab` is an editor tab with its Notepad bars, `st` its mode state.
#[no_mangle]
pub unsafe extern "C" fn notepad_handle_key(tab: *mut EditorTab, st: *mut EditorModeState, keyval: c_uint,
                                            state: c_uint) -> Gboolean {
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let shift = state & gdk::GDK_SHIFT_MASK != 0;
    let app = (*tab).app;

    if (*st).np_chord_k != FALSE && !is_modifier_keyval(keyval) {
        // Ctrl+K Ctrl+I: help card; Ctrl+K Ctrl+O: tagbar
        (*st).np_chord_k = FALSE;
        np_status(st, c"".as_ptr());
        if ctrl && letter(keyval, gdk::GDK_KEY_i, gdk::GDK_KEY_I) {
            code_help_show(app, tab);
        } else if ctrl && letter(keyval, gdk::GDK_KEY_o, gdk::GDK_KEY_O) {
            editor_tagbar_toggle(app, tab, message_fn());
        } else if ctrl && letter(keyval, gdk::GDK_KEY_r, gdk::GDK_KEY_R) {
            code_rename_start(app, tab, message_fn());
        } else if ctrl && letter(keyval, gdk::GDK_KEY_f, gdk::GDK_KEY_F) {
            code_actions_format(app, tab, FALSE, message_fn()); // the selection
        } else {
            np_status(st, c"Ctrl+K: no command for this key".as_ptr());
        }
        return TRUE;
    }
    if ctrl && !shift && letter(keyval, gdk::GDK_KEY_f, gdk::GDK_KEY_F) {
        notepad_show_find(tab, FALSE);
        return TRUE;
    }
    if ctrl && !shift && letter(keyval, gdk::GDK_KEY_h, gdk::GDK_KEY_H) {
        notepad_show_find(tab, TRUE);
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F6) && !ctrl {
        // F6 / Shift+F6: next / previous panel
        app_emit(app, if shift { APP_EVENT_FOCUS_PREV_PANEL } else { APP_EVENT_FOCUS_NEXT_PANEL });
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F3) && !ctrl {
        // F3 / Shift+F3: next / previous match; nothing to find yet opens the bar
        if query_empty(st) {
            notepad_show_find(tab, FALSE);
        } else {
            np_find_again(tab, st, !shift);
        }
        return TRUE;
    }
    if ctrl && !shift && letter(keyval, gdk::GDK_KEY_s, gdk::GDK_KEY_S) {
        if !(*tab).path.is_null() && *(*tab).path != 0 {
            editor_save_current(app);
        } else {
            notepad_show_save_as(tab);
        }
        return TRUE;
    }
    if ctrl && shift && letter(keyval, gdk::GDK_KEY_s, gdk::GDK_KEY_S) {
        notepad_show_save_as(tab);
        return TRUE;
    }
    if ctrl && !shift && letter(keyval, gdk::GDK_KEY_g, gdk::GDK_KEY_G) {
        notepad_show_goto(tab);
        return TRUE;
    }
    if ctrl && !shift && letter(keyval, gdk::GDK_KEY_z, gdk::GDK_KEY_Z) {
        gtk::gtk_text_buffer_undo((*tab).buffer);
        return TRUE;
    }
    if (ctrl && !shift && letter(keyval, gdk::GDK_KEY_y, gdk::GDK_KEY_Y))
        || (ctrl && shift && letter(keyval, gdk::GDK_KEY_z, gdk::GDK_KEY_Z))
    {
        gtk::gtk_text_buffer_redo((*tab).buffer);
        return TRUE;
    }
    let aligns = [
        (gdk::GDK_KEY_l, gdk::GDK_KEY_L, gtk::GTK_JUSTIFY_LEFT),
        (gdk::GDK_KEY_e, gdk::GDK_KEY_E, gtk::GTK_JUSTIFY_CENTER),
        (gdk::GDK_KEY_r, gdk::GDK_KEY_R, gtk::GTK_JUSTIFY_RIGHT),
        (gdk::GDK_KEY_j, gdk::GDK_KEY_J, gtk::GTK_JUSTIFY_FILL),
    ];
    for (lower, upper, just) in aligns {
        if ctrl && !shift && letter(keyval, lower, upper) {
            editor_mode_align_text(tab, just, 80);
            return TRUE;
        }
    }
    // Code navigation (VS Code keys)
    let alt = state & gdk::GDK_ALT_MASK != 0;
    if ctrl && !shift && !alt && letter(keyval, gdk::GDK_KEY_k, gdk::GDK_KEY_K) {
        (*st).np_chord_k = TRUE;
        np_status(st, c"Ctrl+K was pressed: waiting for the second key".as_ptr());
        return TRUE;
    }
    if ctrl && shift && !alt && letter(keyval, gdk::GDK_KEY_o, gdk::GDK_KEY_O) {
        code_symbols_show(app, tab, message_fn());
        return TRUE;
    }
    if ctrl && alt && !shift && letter(keyval, gdk::GDK_KEY_o, gdk::GDK_KEY_O) {
        code_workspace_symbols_show(app, tab, message_fn());
        return TRUE;
    }
    if ctrl && shift && !alt && letter(keyval, gdk::GDK_KEY_m, gdk::GDK_KEY_M) {
        code_problems_show(app, tab);
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F8) && !ctrl && !alt {
        code_problems_step(app, tab, (!shift) as Gboolean, message_fn());
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F2) && shift && !ctrl && !alt {
        code_rename_start(app, tab, message_fn());
        return TRUE;
    }
    if shift && alt && !ctrl && letter(keyval, gdk::GDK_KEY_f, gdk::GDK_KEY_F) {
        code_actions_format(app, tab, FALSE, message_fn()); // the selection, else the file
        return TRUE;
    }
    if ctrl && !shift && !alt && keyval == key(gdk::GDK_KEY_period) {
        code_actions_show(app, tab, message_fn());
        return TRUE;
    }
    // Whole lines, as in VS Code: Ctrl+/ comment, Alt+Up / Down move,
    // Shift+Alt+Up / Down copy, Ctrl+Shift+K delete
    if ctrl && !alt && (keyval == key(gdk::GDK_KEY_slash) || keyval == key(gdk::GDK_KEY_KP_Divide)) {
        if editor_lines_toggle_comment(tab) == FALSE {
            editor_mode_message(tab, tr("No comments known for this file type").as_ptr());
        }
        return TRUE;
    }
    if alt
        && !ctrl
        && (keyval == key(gdk::GDK_KEY_Up)
            || keyval == key(gdk::GDK_KEY_Down)
            || keyval == key(gdk::GDK_KEY_KP_Up)
            || keyval == key(gdk::GDK_KEY_KP_Down))
    {
        let dir = if keyval == key(gdk::GDK_KEY_Up) || keyval == key(gdk::GDK_KEY_KP_Up) { -1 } else { 1 };
        if shift {
            editor_lines_duplicate(tab, dir);
        } else {
            editor_lines_move(tab, dir);
        }
        return TRUE;
    }
    if ctrl && shift && !alt && letter(keyval, gdk::GDK_KEY_k, gdk::GDK_KEY_K) {
        editor_lines_delete(tab);
        return TRUE;
    }
    if ctrl && shift && !alt && keyval == key(gdk::GDK_KEY_space) {
        code_help_signature(app, tab);
        return TRUE;
    }
    if ctrl && !shift && !alt && keyval == key(gdk::GDK_KEY_space) {
        code_complete_trigger(app, tab);
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F12) && shift && !ctrl && !alt {
        code_refs_find(app, tab, message_fn());
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F12) && !shift && !alt {
        code_nav_goto_definition(app, tab, ctrl as Gboolean, message_fn());
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F12) && shift && ctrl && !alt {
        code_goto_implementation(app, tab, FALSE, message_fn());
        return TRUE;
    }
    if ctrl && alt && !shift && (keyval == key(gdk::GDK_KEY_minus) || keyval == key(gdk::GDK_KEY_KP_Subtract)) {
        code_nav_back(app, tab, message_fn());
        return TRUE;
    }
    if ctrl && shift && !alt && (keyval == key(gdk::GDK_KEY_underscore) || keyval == key(gdk::GDK_KEY_minus)) {
        code_nav_forward(app, tab, message_fn());
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_Escape) {
        notepad_hide_find(tab);
        notepad_hide_goto(tab);
        notepad_hide_save_as(tab);
        return TRUE;
    }
    FALSE
}
