//! Emacs editor mode (src/editor/editor_modes_private.h), a visual clone:
//! modeline, minibuffer, prefix keys and commands.

use crate::editor::editor::{editor_close_other_views, editor_close_tab, editor_save_current_force, editor_set_tab_mode, editor_split_tab, editor_toggle_line_numbers};
use crate::editor::editor_modes::editor_mode_message;
use crate::editor::editor_modes::{editor_bar_clip, editor_bar_label_shrinkable, editor_mode_align_text,
                                editor_mode_change_case, editor_mode_format_paragraph, editor_mode_goto_line,
                                editor_mode_replace, editor_mode_toggle_wrap, editor_modes_step_tab,
                                editor_save_tab_as};
use crate::code::code_complete::code_complete_trigger;
use crate::code::code_help::code_help_show;
use crate::code::code_nav::{code_nav_back, code_nav_forward, code_nav_goto_definition, CodeNavMessageFunc};
use crate::code::code_problems::{code_problems_show, code_problems_step};
use crate::code::code_refs_find::code_refs_find;
use crate::code::code_symbols::code_symbols_show;
use crate::code::code_workspace_symbols::code_workspace_symbols_show;
use crate::core::app_events::{app_emit, APP_EVENT_FOCUS_NEXT_PANEL};
use crate::core::app_types::EditorTab;
use crate::core::remote_path::remote_path_display;
use crate::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE, EDITOR_MOVE_DOWN, EDITOR_MOVE_RIGHT};
use crate::editor::editor_info::editor_info_clear_diag_classes;
use crate::editor::editor_modes_private::{connect, tag_strings, EditorModeState, EmacsMiniMode, EmacsPromptFunc,
                                          EMACS_MINI_CALLBACK, EMACS_MINI_GOTO_LINE, EMACS_MINI_ISEARCH_BWD,
                                          EMACS_MINI_ISEARCH_FWD, EMACS_MINI_MX, EMACS_MINI_NONE,
                                          EMACS_MINI_QUERY_REPLACE_FIND, EMACS_MINI_QUERY_REPLACE_REP,
                                          EMACS_MINI_WRITE_FILE, EMACS_PREFIX_CTRL_H, EMACS_PREFIX_CTRL_X,
                                          EMACS_PREFIX_META_G, EMACS_PREFIX_NONE};
use crate::editor::editor_mx::{editor_mx_is_code, editor_mx_run_code};
use crate::editor::editor_org::{orgmode_editor_add_command_names, orgmode_editor_command, orgmode_editor_is_org,
                                orgmode_editor_reset_visibility};
use crate::editor::editor_watch::{editor_watch_check_tab, editor_watch_disk_changed, editor_watch_reload_tab};
use crate::explorer::nav_keys;
use crate::games::editor_dunnet::{editor_dunnet_handle_key, editor_dunnet_is_dungeon, editor_dunnet_open};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::search::quick_open::quick_open_show;
use gtk4::ffi as gtk;
use gtk4::ffi::{GtkTextIter, GtkTextTag, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

// Case conversion modes (editor_modes.h)
const CASE_LOWER: c_int = 0;
const CASE_UPPER: c_int = 1;
const CASE_CAPITALIZE: c_int = 3;

const ISEARCH_TAG: &CStr = c"emacs_isearch";
const ISEARCH_LAZY_TAG: &CStr = c"emacs_isearch_lazy";
const ISEARCH_MAX_LAZY: c_int = 10000;
const ISEARCH_QUERY_KEY: &CStr = c"isearch-query";

fn key(k: c_int) -> c_uint {
    k as c_uint
}

fn message_fn() -> CodeNavMessageFunc {
    Some(editor_mode_message)
}

unsafe fn iter() -> GtkTextIter {
    std::mem::zeroed()
}

unsafe fn state_of(tab: *mut EditorTab) -> *mut EditorModeState {
    (*tab).mode_state.cast()
}

unsafe fn insert_iter(tab: *mut EditorTab) -> GtkTextIter {
    let mut it = iter();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    it
}

unsafe fn offset_iter(tab: *mut EditorTab, offset: c_int) -> GtkTextIter {
    let mut it = iter();
    gtk::gtk_text_buffer_get_iter_at_offset((*tab).buffer, &mut it, offset);
    it
}

unsafe fn echo_owned(tab: *mut EditorTab, msg: *mut c_char) {
    emacs_echo(tab, msg);
    glib::g_free(msg.cast());
}

/// # Safety
/// `tab` is NULL or an editor tab; `msg` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn emacs_echo(tab: *mut EditorTab, msg: *const c_char) {
    if tab.is_null() || (*tab).mode_state.is_null() {
        return;
    }
    let st = state_of(tab);
    (*st).diag_shown = FALSE;
    if !(*st).emacs_mb_echo.is_null() {
        editor_info_clear_diag_classes((*st).emacs_mb_echo);
        crate::test_hooks::gtk_label_set_text((*st).emacs_mb_echo.cast(), if msg.is_null() { c"".as_ptr() } else { msg });
    }
}

// ---------------------------------------------------------------------------
// Incremental search (C-s / C-r), as in Emacs
// ---------------------------------------------------------------------------

/// One step of the search, for DEL (emacs_is_steps; freed by editor_modes.c)
#[repr(C)]
struct EmacsIsearchStep {
    query: *mut c_char,
    ms: c_int,
    me: c_int,
    has: Gboolean,
    failing: Gboolean,
    wrapped: Gboolean,
    forward: Gboolean,
}

unsafe fn is_isearch(st: *mut EditorModeState) -> bool {
    (*st).emacs_mini_mode == EMACS_MINI_ISEARCH_FWD || (*st).emacs_mini_mode == EMACS_MINI_ISEARCH_BWD
}

unsafe extern "C" fn isearch_step_clear(data: *mut c_void) {
    glib::g_free((*(data as *mut EmacsIsearchStep)).query.cast());
}

/// Case-insensitive unless the query has an upper-case letter
unsafe fn isearch_flags(q: *const c_char) -> gtk::GtkTextSearchFlags {
    let mut p = q;
    while *p != 0 {
        if glib::g_unichar_isupper(glib::g_utf8_get_char(p)) != FALSE {
            return gtk::GTK_TEXT_SEARCH_TEXT_ONLY;
        }
        p = glib::g_utf8_offset_to_pointer(p, 1);
    }
    gtk::GTK_TEXT_SEARCH_TEXT_ONLY | gtk::GTK_TEXT_SEARCH_CASE_INSENSITIVE
}

unsafe fn isearch_query(st: *mut EditorModeState) -> *const c_char {
    gtk::gtk_editable_get_text((*st).emacs_mb_entry.cast())
}

/// Search q from offset from; forward finds a match starting at or after
/// it, backward one ending at or before it
unsafe fn isearch_find(tab: *mut EditorTab, q: *const c_char, from: c_int, forward: bool) -> Option<(c_int, c_int)> {
    let it = offset_iter(tab, from);
    let (mut s, mut e) = (iter(), iter());
    let found = if forward {
        gtk::gtk_text_iter_forward_search(&it, q, isearch_flags(q), &mut s, &mut e, null())
    } else {
        gtk::gtk_text_iter_backward_search(&it, q, isearch_flags(q), &mut s, &mut e, null())
    };
    if found == FALSE {
        return None;
    }
    Some((gtk::gtk_text_iter_get_offset(&s), gtk::gtk_text_iter_get_offset(&e)))
}

/// bg: a palette role ("@editor_match")
unsafe fn isearch_tag(b: *mut gtk::GtkTextBuffer, name: &CStr, bg: &CStr) -> *mut GtkTextTag {
    let table = gtk::gtk_text_buffer_get_tag_table(b);
    let t = tag_strings(b, name, true, &[(c"background", bg)]);
    // Above the syntax highlighting and the selection-like tags
    gtk::gtk_text_tag_set_priority(t, gtk::gtk_text_tag_table_get_size(table) - 1);
    t
}

unsafe fn isearch_clear_highlight(tab: *mut EditorTab) {
    let (mut s, mut e) = (iter(), iter());
    gtk::gtk_text_buffer_get_bounds((*tab).buffer, &mut s, &mut e);
    let table = gtk::gtk_text_buffer_get_tag_table((*tab).buffer);
    for name in [ISEARCH_TAG, ISEARCH_LAZY_TAG] {
        let t = gtk::gtk_text_tag_table_lookup(table, name.as_ptr());
        if !t.is_null() {
            gtk::gtk_text_buffer_remove_tag((*tab).buffer, t, &s, &e);
        }
    }
}

/// Show the search state: prompt, highlighted matches, match count, cursor
unsafe fn isearch_update(tab: *mut EditorTab, st: *mut EditorModeState) {
    let q = isearch_query(st);
    // "Failing wrapped I-search backward: "
    let failing = (*st).emacs_is_failing != FALSE && *q != 0;
    let wrapped = if (*st).emacs_is_wrapped != FALSE {
        if failing {
            c"wrapped "
        } else {
            c"Wrapped "
        }
    } else {
        c""
    };
    let prompt = glib::g_strdup_printf(c"%s%s%s%s: ".as_ptr(),
                                       if failing { c"Failing ".as_ptr() } else { c"".as_ptr() },
                                       wrapped.as_ptr(),
                                       c"I-search".as_ptr(),
                                       if (*st).emacs_is_forward != FALSE { c"".as_ptr() } else { c" backward".as_ptr() });
    gtk::gtk_label_set_text((*st).emacs_mb_prompt.cast(), prompt);
    glib::g_free(prompt.cast());
    // The query this state belongs to: a typed character pushes it (DEL)
    gobject::g_object_set_data_full((*st).emacs_mb_entry.cast(), ISEARCH_QUERY_KEY.as_ptr(), glib::g_strdup(q).cast(),
                                    Some(glib::g_free));

    isearch_clear_highlight(tab);
    let (mut total, mut index) = (0, 0);
    if *q != 0 {
        let lazy = isearch_tag((*tab).buffer, ISEARCH_LAZY_TAG, c"@editor_match");
        let (mut it, mut s, mut e) = (iter(), iter(), iter());
        gtk::gtk_text_buffer_get_start_iter((*tab).buffer, &mut it);
        while total < ISEARCH_MAX_LAZY
              && gtk::gtk_text_iter_forward_search(&it, q, isearch_flags(q), &mut s, &mut e, null()) != FALSE
        {
            total += 1;
            if (*st).emacs_is_has != FALSE && gtk::gtk_text_iter_get_offset(&s) <= (*st).emacs_is_ms {
                index = total;
            }
            gtk::gtk_text_buffer_apply_tag((*tab).buffer, lazy, &s, &e);
            if gtk::gtk_text_iter_equal(&s, &e) != FALSE && gtk::gtk_text_iter_forward_char(&mut e) == FALSE {
                break;
            }
            it = e;
        }
    }
    let cur = if (*st).emacs_is_has != FALSE {
        let s = offset_iter(tab, (*st).emacs_is_ms);
        let e = offset_iter(tab, (*st).emacs_is_me);
        gtk::gtk_text_buffer_apply_tag((*tab).buffer, isearch_tag((*tab).buffer, ISEARCH_TAG, c"@editor_match_current"),
                                       &s, &e);
        if (*st).emacs_is_forward != FALSE {
            e
        } else {
            s
        }
    } else {
        offset_iter(tab, (*st).emacs_is_origin)
    };
    gtk::gtk_text_buffer_place_cursor((*tab).buffer, &cur);
    let mut cur = cur;
    gtk::gtk_text_view_scroll_to_iter((*tab).view.cast(), &mut cur, 0.15, FALSE, 0.0, 0.0);

    let plus = if total >= ISEARCH_MAX_LAZY { c"+".as_ptr() } else { c"".as_ptr() };
    let hint = if *q == 0 {
        glib::g_strdup(c"".as_ptr())
    } else if (*st).emacs_is_failing != FALSE {
        glib::g_strdup_printf(c"[?/%d%s]".as_ptr(), total, plus)
    } else {
        glib::g_strdup_printf(c"[%d/%d%s]".as_ptr(), index, total, plus)
    };
    gtk::gtk_label_set_text((*st).emacs_mb_echo.cast(), hint);
    gtk::gtk_widget_set_visible((*st).emacs_mb_echo, (*hint != 0) as Gboolean);
    glib::g_free(hint.cast());
}

unsafe fn steps_push(st: *mut EditorModeState, query: *const c_char) {
    let step = EmacsIsearchStep {
        query: glib::g_strdup(query),
        ms: (*st).emacs_is_ms,
        me: (*st).emacs_is_me,
        has: (*st).emacs_is_has,
        failing: (*st).emacs_is_failing,
        wrapped: (*st).emacs_is_wrapped,
        forward: (*st).emacs_is_forward,
    };
    glib::g_array_append_vals((*st).emacs_is_steps, (&step as *const EmacsIsearchStep).cast(), 1);
}

/// Remember the current state, for DEL
unsafe fn isearch_push(st: *mut EditorModeState) {
    steps_push(st, isearch_query(st));
}

unsafe fn steps_len(st: *mut EditorModeState) -> c_uint {
    (*(*st).emacs_is_steps).len
}

unsafe fn isearch_set_query(st: *mut EditorModeState, q: *const c_char) {
    (*st).emacs_is_setting = TRUE;
    gtk::gtk_editable_set_text((*st).emacs_mb_entry.cast(), q);
    gtk::gtk_editable_set_position((*st).emacs_mb_entry.cast(), -1);
    (*st).emacs_is_setting = FALSE;
}

/// The query changed (typing, C-w): extend the match in place, or fail
unsafe fn isearch_query_changed(tab: *mut EditorTab, st: *mut EditorModeState) {
    let q = isearch_query(st);
    if *q == 0 {
        (*st).emacs_is_has = FALSE;
        (*st).emacs_is_failing = FALSE;
        (*st).emacs_is_wrapped = FALSE;
    } else if (*st).emacs_is_failing == FALSE {
        let from = if (*st).emacs_is_forward != FALSE {
            if (*st).emacs_is_has != FALSE {
                (*st).emacs_is_ms
            } else {
                (*st).emacs_is_origin
            }
        } else {
            let end = gtk::gtk_text_buffer_get_char_count((*tab).buffer);
            if (*st).emacs_is_has != FALSE {
                ((*st).emacs_is_ms + glib::g_utf8_strlen(q, -1) as c_int).min(end)
            } else {
                (*st).emacs_is_origin
            }
        };
        match isearch_find(tab, q, from, (*st).emacs_is_forward != FALSE) {
            Some((ms, me)) => {
                (*st).emacs_is_ms = ms;
                (*st).emacs_is_me = me;
                (*st).emacs_is_has = TRUE;
            }
            None => (*st).emacs_is_failing = TRUE,
        }
    }
    isearch_update(tab, st);
}

/// C-s / C-r while searching: next match, change direction, wrap, or reuse
/// the last search when the query is empty
unsafe fn isearch_repeat(tab: *mut EditorTab, st: *mut EditorModeState, forward: bool) {
    let q = isearch_query(st);
    isearch_push(st);
    if *q == 0 {
        if (*st).emacs_last_search.is_null() || *(*st).emacs_last_search == 0 {
            glib::g_array_set_size((*st).emacs_is_steps, steps_len(st) - 1);
            return;
        }
        (*st).emacs_is_forward = forward as Gboolean;
        isearch_set_query(st, (*st).emacs_last_search);
        isearch_query_changed(tab, st);
        return;
    }
    if forward != ((*st).emacs_is_forward != FALSE) {
        // Reversing keeps the match: the cursor goes to its other end
        (*st).emacs_is_forward = forward as Gboolean;
        isearch_update(tab, st);
        return;
    }
    let from = if (*st).emacs_is_failing != FALSE {
        (*st).emacs_is_wrapped = TRUE;
        if forward {
            0
        } else {
            gtk::gtk_text_buffer_get_char_count((*tab).buffer)
        }
    } else if (*st).emacs_is_has != FALSE {
        let mut from = if forward { (*st).emacs_is_me } else { (*st).emacs_is_ms };
        if (*st).emacs_is_ms == (*st).emacs_is_me {
            from += if forward { 1 } else { -1 };
        }
        from
    } else {
        (*st).emacs_is_origin
    };
    match isearch_find(tab, q, from, forward) {
        Some((ms, me)) => {
            (*st).emacs_is_ms = ms;
            (*st).emacs_is_me = me;
            (*st).emacs_is_has = TRUE;
            (*st).emacs_is_failing = FALSE;
        }
        None => (*st).emacs_is_failing = TRUE,
    }
    isearch_update(tab, st);
}

/// DEL: undo the last search step (a typed character or a C-s / C-r)
unsafe fn isearch_backspace(tab: *mut EditorTab, st: *mut EditorModeState) {
    if steps_len(st) == 0 {
        return;
    }
    let steps = (*(*st).emacs_is_steps).data as *mut EmacsIsearchStep;
    let step = steps.add(steps_len(st) as usize - 1);
    isearch_set_query(st, (*step).query);
    (*st).emacs_is_ms = (*step).ms;
    (*st).emacs_is_me = (*step).me;
    (*st).emacs_is_has = (*step).has;
    (*st).emacs_is_failing = (*step).failing;
    (*st).emacs_is_wrapped = (*step).wrapped;
    (*st).emacs_is_forward = (*step).forward;
    glib::g_array_set_size((*st).emacs_is_steps, steps_len(st) - 1);
    isearch_update(tab, st);
}

/// C-w: add the rest of the word after the cursor to the query
unsafe fn isearch_yank_word(tab: *mut EditorTab, st: *mut EditorModeState) {
    let from = if (*st).emacs_is_has != FALSE { (*st).emacs_is_me } else { (*st).emacs_is_origin };
    let s = offset_iter(tab, from);
    let mut e = s;
    if gtk::gtk_text_iter_forward_word_end(&mut e) == FALSE {
        gtk::gtk_text_buffer_get_end_iter((*tab).buffer, &mut e);
    }
    let word = gtk::gtk_text_buffer_get_text((*tab).buffer, &s, &e, FALSE);
    if *word != 0 {
        isearch_push(st);
        let q = glib::g_strconcat(isearch_query(st), word, null::<c_char>());
        isearch_set_query(st, q);
        glib::g_free(q.cast());
        isearch_query_changed(tab, st);
    }
    glib::g_free(word.cast());
}

unsafe fn isearch_start(tab: *mut EditorTab, st: *mut EditorModeState, forward: bool) {
    let it = insert_iter(tab);
    gtk::gtk_text_buffer_place_cursor((*tab).buffer, &it); // drop the selection
    (*st).emacs_mark_active = FALSE;
    (*st).emacs_is_origin = gtk::gtk_text_iter_get_offset(&it);
    (*st).emacs_is_has = FALSE;
    (*st).emacs_is_failing = FALSE;
    (*st).emacs_is_wrapped = FALSE;
    (*st).emacs_is_forward = forward as Gboolean;
    if (*st).emacs_is_steps.is_null() {
        (*st).emacs_is_steps =
            glib::g_array_new(FALSE, TRUE, std::mem::size_of::<EmacsIsearchStep>() as c_uint);
        glib::g_array_set_clear_func((*st).emacs_is_steps, Some(isearch_step_clear));
    }
    glib::g_array_set_size((*st).emacs_is_steps, 0);
    isearch_update(tab, st);
}

unsafe fn isearch_end(tab: *mut EditorTab, st: *mut EditorModeState) {
    isearch_clear_highlight(tab);
    if !(*st).emacs_is_steps.is_null() {
        glib::g_array_set_size((*st).emacs_is_steps, 0);
    }
}

/// # Safety
/// `tab` is an editor tab whose Emacs widgets are built.
#[no_mangle]
pub unsafe extern "C" fn emacs_close_minibuffer(tab: *mut EditorTab) {
    let st = state_of(tab);
    if is_isearch(st) {
        isearch_end(tab, st);
    }
    (*st).emacs_mini_mode = EMACS_MINI_NONE;
    (*st).emacs_prefix = EMACS_PREFIX_NONE;
    (*st).emacs_prompt_cb = None;
    glib::g_free((*st).emacs_prompt_data.cast());
    (*st).emacs_prompt_data = null_mut();
    if !(*st).emacs_completions.is_null() {
        glib::g_ptr_array_unref((*st).emacs_completions);
        (*st).emacs_completions = null_mut();
    }
    gtk::gtk_widget_set_visible((*st).emacs_mb_prompt, FALSE);
    gtk::gtk_widget_set_visible((*st).emacs_mb_entry, FALSE);
    gtk::gtk_widget_set_visible((*st).emacs_mb_echo, TRUE);
    if !(*tab).view.is_null() {
        gtk::gtk_widget_grab_focus((*tab).view);
    }
}

/// M-x command names offered by Tab completion
const MX_COMMANDS: [&CStr; 29] = [
    c"auto-revert-mode", c"display-line-numbers-mode", c"dunnet", c"fill-paragraph",
    c"flymake-show-buffer-diagnostics", c"goto-line",
    c"imenu-list", c"lsp-execute-code-action", c"lsp-find-implementation", c"lsp-find-type-definition",
    c"lsp-format-buffer", c"lsp-format-region", c"lsp-rename", c"notepad-mode", c"org-mode", c"query-replace", c"redo",
    c"revert-buffer", c"save-buffer", c"set-justification-center", c"set-justification-full",
    c"set-justification-left", c"set-justification-right", c"text-mode", c"toggle-truncate-lines", c"undo",
    c"vim-mode", c"visual-line-mode", c"write-file",
];

unsafe extern "C" fn compare_names(a: *const c_void, b: *const c_void) -> c_int {
    glib::g_strcmp0(*(a as *const *const c_char), *(b as *const *const c_char))
}

/// # Safety
/// `tab` is an editor tab; `candidates` NULL or an array of strings, owned
/// from now on.
#[no_mangle]
pub unsafe extern "C" fn emacs_prompt_set_completions(tab: *mut EditorTab, candidates: *mut glib::GPtrArray,
                                                      last_word: Gboolean) {
    let st = state_of(tab);
    if !(*st).emacs_completions.is_null() {
        glib::g_ptr_array_unref((*st).emacs_completions);
    }
    (*st).emacs_completions = candidates;
    (*st).emacs_complete_word = last_word;
}

unsafe fn emacs_open_minibuffer(tab: *mut EditorTab, mode: EmacsMiniMode, prompt: *const c_char,
                                default_val: *const c_char) {
    let st = state_of(tab);
    (*st).emacs_mini_mode = mode;
    if !(*st).emacs_completions.is_null() {
        glib::g_ptr_array_unref((*st).emacs_completions);
        (*st).emacs_completions = null_mut();
    }
    if mode == EMACS_MINI_MX {
        let names = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
        for c in MX_COMMANDS {
            glib::g_ptr_array_add(names, glib::g_strdup(c.as_ptr()).cast());
        }
        orgmode_editor_add_command_names(tab, names.cast());
        glib::g_ptr_array_sort(names, Some(compare_names));
        emacs_prompt_set_completions(tab, names, FALSE);
    }
    gtk::gtk_label_set_text((*st).emacs_mb_prompt.cast(), prompt);
    gtk::gtk_editable_set_text((*st).emacs_mb_entry.cast(), if default_val.is_null() { c"".as_ptr() } else { default_val });
    gtk::gtk_widget_set_visible((*st).emacs_mb_prompt, TRUE);
    gtk::gtk_widget_set_visible((*st).emacs_mb_entry, TRUE);
    gtk::gtk_widget_set_visible((*st).emacs_mb_echo, FALSE);
    gtk::gtk_widget_grab_focus((*st).emacs_mb_entry);
}

/// C-x C-w: the file name asked, the buffer's file as the user knows it
/// ("server:~/a.txt" on a mounted machine)
unsafe fn emacs_ask_write_file(tab: *mut EditorTab) {
    let shown = if (*tab).path.is_null() {
        glib::g_strdup(c"".as_ptr())
    } else {
        remote_path_display((*tab).app, (*tab).path)
    };
    emacs_open_minibuffer(tab, EMACS_MINI_WRITE_FILE, c"Write file: ".as_ptr(), shown);
    glib::g_free(shown.cast());
}

/// # Safety
/// `tab` is an editor tab whose Emacs widgets are built; `data` NULL or a
/// string owned from now on.
#[no_mangle]
pub unsafe extern "C" fn emacs_prompt(tab: *mut EditorTab, prompt: *const c_char, initial: *const c_char,
                                      cb: EmacsPromptFunc, data: *mut c_char) {
    let st = state_of(tab);
    glib::g_free((*st).emacs_prompt_data.cast());
    emacs_open_minibuffer(tab, EMACS_MINI_CALLBACK, prompt, initial);
    (*st).emacs_prompt_cb = cb;
    (*st).emacs_prompt_data = data;
    gtk::gtk_editable_set_position((*st).emacs_mb_entry.cast(), -1);
}

/// Answered yes: the first character after blanks is y or Y
unsafe fn answered_yes(text: *const c_char) -> bool {
    let mut p = if text.is_null() { c"".as_ptr() } else { text };
    while *p == b' ' as c_char || *p == b'\t' as c_char {
        p = p.add(1);
    }
    *p == b'y' as c_char || *p == b'Y' as c_char
}

unsafe extern "C" fn emacs_confirm_save_cb(tab: *mut EditorTab, text: *const c_char, _data: *mut c_char) {
    if answered_yes(text) {
        (*(*tab).app).last_focused_editor = tab;
        editor_save_current_force((*tab).app);
        echo_owned(tab, glib::g_strdup_printf(c"Wrote %s".as_ptr(),
                                              if (*tab).path.is_null() { c"".as_ptr() } else { (*tab).path }));
    } else {
        emacs_echo(tab, c"Save cancelled".as_ptr());
    }
}

unsafe fn emacs_save_buffer(tab: *mut EditorTab) {
    if tab.is_null() {
        return;
    }
    if (*tab).path.is_null() {
        emacs_open_minibuffer(tab, EMACS_MINI_WRITE_FILE, c"Write file: ".as_ptr(), c"".as_ptr());
        return;
    }
    let mut removed: Gboolean = FALSE;
    if editor_watch_disk_changed(tab, &mut removed) != FALSE {
        let name = if (*tab).name.is_null() { (*tab).path } else { (*tab).name };
        let prompt = if removed != FALSE {
            glib::g_strdup_printf(c"%s removed on disk; really save the buffer? (y/n) ".as_ptr(), name)
        } else {
            glib::g_strdup_printf(c"%s changed on disk; really save the buffer? (y/n) ".as_ptr(), name)
        };
        emacs_prompt(tab, prompt, c"".as_ptr(), Some(emacs_confirm_save_cb), null_mut());
        glib::g_free(prompt.cast());
        return;
    }
    (*(*tab).app).last_focused_editor = tab;
    editor_save_current_force((*tab).app);
    echo_owned(tab, glib::g_strdup_printf(c"Wrote %s".as_ptr(), (*tab).path));
}

unsafe fn reload(tab: *mut EditorTab) {
    let mut err: *mut c_char = null_mut();
    if editor_watch_reload_tab((*tab).app, tab, TRUE, &mut err) == FALSE && !err.is_null() {
        emacs_echo(tab, err);
    }
    glib::g_free(err.cast());
}

unsafe extern "C" fn emacs_confirm_revert_cb(tab: *mut EditorTab, text: *const c_char, _data: *mut c_char) {
    if answered_yes(text) {
        reload(tab);
    } else {
        emacs_echo(tab, c"Revert cancelled".as_ptr());
    }
}

unsafe fn emacs_revert_buffer(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).path.is_null() {
        emacs_echo(tab, c"Buffer does not seem to be associated with any file".as_ptr());
        return;
    }
    if gtk::gtk_text_buffer_get_modified((*tab).buffer) != FALSE && (*tab).is_buffer == FALSE {
        let name = if (*tab).name.is_null() { (*tab).path } else { (*tab).name };
        let prompt = glib::g_strdup_printf(c"Revert buffer from file %s? (y/n) ".as_ptr(), name);
        emacs_prompt(tab, prompt, c"".as_ptr(), Some(emacs_confirm_revert_cb), null_mut());
        glib::g_free(prompt.cast());
        return;
    }
    reload(tab);
}

/// g_strstrip (a macro)
unsafe fn strstrip(s: *mut c_char) -> *mut c_char {
    glib::g_strchomp(glib::g_strchug(s))
}

unsafe fn has(s: *const c_char, part: &CStr) -> bool {
    !libc::strstr(s, part.as_ptr()).is_null()
}

unsafe fn is(s: *const c_char, lit: &CStr) -> bool {
    libc::strcmp(s, lit.as_ptr()) == 0
}

unsafe fn align(tab: *mut EditorTab, just: gtk::GtkJustification, msg: &CStr) {
    editor_mode_align_text(tab, just, 80);
    emacs_echo(tab, msg.as_ptr());
    emacs_close_minibuffer(tab);
}

/// M-x: the command typed (lower case, stripped)
unsafe fn run_mx(tab: *mut EditorTab, st: *mut EditorModeState, text: *const c_char) {
    let cmd = strstrip(glib::g_ascii_strdown(text, -1));
    if is(cmd, c"dunnet") {
        let app = (*tab).app;
        emacs_close_minibuffer(tab);
        editor_dunnet_open(app);
    } else if is(cmd, c"org-mode") || is(cmd, c"text-mode") {
        // Major modes: Org-mode, or plain Emacs editing even for a .org file
        let org = *cmd == b'o' as c_char;
        (*tab).text_mode = (!org) as Gboolean;
        editor_set_tab_mode((*tab).app, tab, if org { EDITOR_MODE_ORGMODE } else { EDITOR_MODE_EMACS });
        orgmode_editor_reset_visibility(tab);
        emacs_echo(tab, if org { c"Org-mode enabled".as_ptr() } else { c"Text mode enabled".as_ptr() });
    } else if editor_mx_is_code(cmd) != FALSE {
        emacs_close_minibuffer(tab);
        editor_mx_run_code(tab, cmd);
    } else if has(cmd, c"goto-line") {
        emacs_open_minibuffer(tab, EMACS_MINI_GOTO_LINE, c"Goto line: ".as_ptr(), c"".as_ptr());
    } else if has(cmd, c"query-replace") {
        emacs_open_minibuffer(tab, EMACS_MINI_QUERY_REPLACE_FIND, c"Query replace: ".as_ptr(), c"".as_ptr());
    } else if has(cmd, c"fill-paragraph") {
        editor_mode_format_paragraph(tab, 72);
        emacs_echo(tab, c"Filled paragraph".as_ptr());
        emacs_close_minibuffer(tab);
    } else if has(cmd, c"save-buffer") {
        emacs_close_minibuffer(tab);
        emacs_save_buffer(tab);
    } else if is(cmd, c"revert-buffer") {
        emacs_close_minibuffer(tab);
        emacs_revert_buffer(tab);
    } else if is(cmd, c"auto-revert-mode") {
        (*st).emacs_auto_revert = ((*st).emacs_auto_revert == FALSE) as Gboolean;
        emacs_close_minibuffer(tab);
        emacs_echo(tab, if (*st).emacs_auto_revert != FALSE {
                       c"Auto-Revert mode enabled in current buffer".as_ptr()
                   } else {
                       c"Auto-Revert mode disabled in current buffer".as_ptr()
                   });
        if (*st).emacs_auto_revert != FALSE {
            editor_watch_check_tab((*tab).app, tab, FALSE);
        }
    } else if has(cmd, c"write-file") {
        emacs_ask_write_file(tab);
    } else if has(cmd, c"set-justification-center") {
        align(tab, gtk::GTK_JUSTIFY_CENTER, c"Center justified");
    } else if has(cmd, c"set-justification-left") {
        align(tab, gtk::GTK_JUSTIFY_LEFT, c"Left justified");
    } else if has(cmd, c"set-justification-right") {
        align(tab, gtk::GTK_JUSTIFY_RIGHT, c"Right justified");
    } else if has(cmd, c"set-justification-full") {
        align(tab, gtk::GTK_JUSTIFY_FILL, c"Full justified");
    } else if glib::g_str_has_prefix(cmd, c"org-".as_ptr()) != FALSE && orgmode_editor_is_org(tab) != FALSE {
        let name = strstrip(glib::g_strdup(cmd));
        emacs_close_minibuffer(tab);
        if orgmode_editor_command(tab, name) == FALSE {
            echo_owned(tab, glib::g_strdup_printf(c"[Undefined command: %s]".as_ptr(), name));
        }
        glib::g_free(name.cast());
    } else if has(cmd, c"visual-line-mode") || has(cmd, c"toggle-truncate-lines") {
        let wrap = editor_mode_toggle_wrap(tab) != FALSE;
        emacs_echo(tab, if wrap { c"Visual-Line mode enabled".as_ptr() } else { c"Visual-Line mode disabled".as_ptr() });
        emacs_close_minibuffer(tab);
    } else if has(cmd, c"line-numbers") {
        // display-line-numbers-mode
        editor_toggle_line_numbers((*tab).app, tab);
        emacs_close_minibuffer(tab);
    } else if has(cmd, c"undo") {
        gtk::gtk_text_buffer_undo((*tab).buffer);
        emacs_echo(tab, c"Undo!".as_ptr());
        emacs_close_minibuffer(tab);
    } else if has(cmd, c"redo") {
        gtk::gtk_text_buffer_redo((*tab).buffer);
        emacs_echo(tab, c"Redo!".as_ptr());
        emacs_close_minibuffer(tab);
    } else {
        echo_owned(tab, glib::g_strdup_printf(c"[Undefined command: %s]".as_ptr(), text));
        emacs_close_minibuffer(tab);
    }
    glib::g_free(cmd.cast());
}

unsafe extern "C" fn on_emacs_mb_entry_activate(_entry: *mut c_void, data: *mut c_void) {
    let tab: *mut EditorTab = data.cast();
    let st = state_of(tab);
    let text = gtk::gtk_editable_get_text((*st).emacs_mb_entry.cast());
    match (*st).emacs_mini_mode {
        EMACS_MINI_CALLBACK => {
            // Take the callback before closing: it may open another prompt
            let cb = (*st).emacs_prompt_cb;
            let data = (*st).emacs_prompt_data;
            let answer = glib::g_strdup(text);
            (*st).emacs_prompt_cb = None;
            (*st).emacs_prompt_data = null_mut();
            emacs_close_minibuffer(tab);
            if let Some(cb) = cb {
                cb(tab, answer, data);
            }
            glib::g_free(answer.cast());
            glib::g_free(data.cast());
        }
        EMACS_MINI_ISEARCH_FWD | EMACS_MINI_ISEARCH_BWD => emacs_isearch_exit(tab, TRUE),
        EMACS_MINI_WRITE_FILE => {
            if !text.is_null() && *text != 0 {
                editor_save_tab_as((*tab).app, tab, text);
            }
            emacs_close_minibuffer(tab);
        }
        EMACS_MINI_GOTO_LINE => {
            editor_mode_goto_line(tab, libc::atoi(text));
            emacs_close_minibuffer(tab);
        }
        EMACS_MINI_QUERY_REPLACE_FIND => {
            glib::g_free((*st).emacs_qr_find.cast());
            (*st).emacs_qr_find = glib::g_strdup(text);
            emacs_open_minibuffer(tab, EMACS_MINI_QUERY_REPLACE_REP, c"Query replace with: ".as_ptr(), c"".as_ptr());
        }
        EMACS_MINI_QUERY_REPLACE_REP => {
            glib::g_free((*st).emacs_qr_rep.cast());
            (*st).emacs_qr_rep = glib::g_strdup(text);
            let count = editor_mode_replace(tab, (*st).emacs_qr_find, (*st).emacs_qr_rep, TRUE);
            echo_owned(tab, glib::g_strdup_printf(c"Replaced %d occurrence(s)".as_ptr(), count));
            emacs_close_minibuffer(tab);
        }
        EMACS_MINI_MX => run_mx(tab, st, text),
        _ => emacs_close_minibuffer(tab),
    }
}

unsafe extern "C" fn on_emacs_mb_entry_changed(_editable: *mut c_void, data: *mut c_void) {
    let tab: *mut EditorTab = data.cast();
    let st = state_of(tab);
    if is_isearch(st) {
        // A typed character: one search step
        if (*st).emacs_is_setting == FALSE && !(*st).emacs_is_steps.is_null() {
            let prev = gobject::g_object_get_data((*st).emacs_mb_entry.cast(), ISEARCH_QUERY_KEY.as_ptr()) as *const c_char;
            steps_push(st, if prev.is_null() { c"".as_ptr() } else { prev });
            isearch_query_changed(tab, st);
        }
        return;
    }
    if (*st).emacs_mini_mode != EMACS_MINI_NONE {
        gtk::gtk_widget_set_visible((*st).emacs_mb_echo, FALSE); // typing hides the completion list
    }
}

/// Show a hint (completions, "[No match]") beside the minibuffer entry
unsafe fn emacs_minibuffer_hint(st: *mut EditorModeState, hint: *const c_char) {
    gtk::gtk_label_set_text((*st).emacs_mb_echo.cast(), hint);
    gtk::gtk_widget_set_visible((*st).emacs_mb_echo, TRUE);
}

/// Tab in the minibuffer: complete to the longest common prefix of the
/// candidates and list them when several remain
unsafe fn emacs_complete(st: *mut EditorModeState) {
    let all = (*st).emacs_completions;
    if all.is_null() || (*all).len == 0 {
        emacs_minibuffer_hint(st, c"[No completions]".as_ptr());
        return;
    }
    let text = gtk::gtk_editable_get_text((*st).emacs_mb_entry.cast());
    let bytes = CStr::from_ptr(text).to_bytes();
    let mut start = 0;
    if (*st).emacs_complete_word != FALSE {
        for (i, &c) in bytes.iter().enumerate() {
            if c == b':' || c == b' ' {
                start = i + 1;
            }
        }
    }
    let prefix = text.add(start);
    let mut matches: Vec<*const c_char> = Vec::new();
    for i in 0..(*all).len as usize {
        let c = *(*all).pdata.add(i) as *const c_char;
        if glib::g_str_has_prefix(c, prefix) != FALSE {
            matches.push(c);
        }
    }
    if matches.is_empty() {
        emacs_minibuffer_hint(st, c"[No match]".as_ptr());
        return;
    }
    // Longest common prefix of the matches
    let first = CStr::from_ptr(matches[0]).to_bytes();
    let mut common = first.len();
    for &m in &matches[1..] {
        let c = CStr::from_ptr(m).to_bytes();
        let mut k = 0;
        while k < common && k < c.len() && c[k] == first[k] {
            k += 1;
        }
        common = k;
    }
    while common > 0 && common < first.len() && (first[common] & 0xC0) == 0x80 {
        common -= 1;
    }
    let mut completed: Vec<u8> = bytes[..start].to_vec();
    completed.extend_from_slice(&first[..common]);
    if completed.len() > bytes.len() {
        completed.push(0);
        gtk::gtk_editable_set_text((*st).emacs_mb_entry.cast(), completed.as_ptr().cast());
        gtk::gtk_editable_set_position((*st).emacs_mb_entry.cast(), -1);
    }
    if matches.len() == 1 {
        emacs_minibuffer_hint(st, c"[Sole completion]".as_ptr());
    } else {
        let list = glib::g_string_new(c"{".as_ptr());
        for (i, &m) in matches.iter().enumerate().take(30) {
            if i > 0 {
                glib::g_string_append(list, c" | ".as_ptr());
            }
            glib::g_string_append(list, m);
        }
        if matches.len() > 30 {
            glib::g_string_append(list, c" | ...".as_ptr());
        }
        glib::g_string_append_c(list, b'}' as c_char);
        emacs_minibuffer_hint(st, (*list).str);
        glib::g_string_free(list, TRUE);
    }
}

/// # Safety
/// `tab` is an editor tab whose Emacs widgets are built.
#[no_mangle]
pub unsafe extern "C" fn emacs_isearch_exit(tab: *mut EditorTab, accept: Gboolean) {
    let st = state_of(tab);
    if !is_isearch(st) {
        return;
    }
    let q = isearch_query(st);
    if accept != FALSE {
        if *q != 0 {
            glib::g_free((*st).emacs_last_search.cast());
            (*st).emacs_last_search = glib::g_strdup(q);
        }
        // The mark stays where the search started (C-x C-x / C-u C-SPC)
        let origin = offset_iter(tab, (*st).emacs_is_origin);
        let cur = insert_iter(tab);
        let moved = gtk::gtk_text_iter_equal(&origin, &cur) == FALSE;
        if moved {
            if (*st).emacs_mark.is_null() {
                (*st).emacs_mark = gtk::gtk_text_buffer_create_mark((*tab).buffer, c"emacs_mark".as_ptr(), &origin, TRUE);
            } else {
                gtk::gtk_text_buffer_move_mark((*tab).buffer, (*st).emacs_mark, &origin);
            }
        }
        emacs_close_minibuffer(tab);
        emacs_echo(tab, if moved { c"Mark saved where search started".as_ptr() } else { c"".as_ptr() });
    } else {
        let origin = offset_iter(tab, (*st).emacs_is_origin);
        gtk::gtk_text_buffer_place_cursor((*tab).buffer, &origin);
        emacs_close_minibuffer(tab);
        gtk::gtk_text_view_scroll_mark_onscreen((*tab).view.cast(), gtk::gtk_text_buffer_get_insert((*tab).buffer));
        emacs_echo(tab, c"Quit".as_ptr());
    }
}

fn is_modifier(keyval: c_uint) -> bool {
    (keyval >= key(gdk::GDK_KEY_Shift_L) && keyval <= key(gdk::GDK_KEY_Hyper_R))
    || keyval == key(gdk::GDK_KEY_ISO_Level3_Shift)
}

/// Keys while searching. Editing keys of the entry stay; C-s / C-r repeat,
/// DEL undoes a step, C-w adds a word, RET accepts, C-g cancels, and any
/// other command key ends the search and runs.
unsafe fn isearch_key(tab: *mut EditorTab, st: *mut EditorModeState, keyval: c_uint, state: c_uint) -> Gboolean {
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    let k = gdk::gdk_keyval_to_lower(keyval);
    if is_modifier(keyval) {
        return FALSE;
    }
    if ctrl && k == key(gdk::GDK_KEY_s) {
        isearch_repeat(tab, st, true);
        return TRUE;
    }
    if ctrl && k == key(gdk::GDK_KEY_r) {
        isearch_repeat(tab, st, false);
        return TRUE;
    }
    if ctrl && k == key(gdk::GDK_KEY_w) {
        isearch_yank_word(tab, st);
        return TRUE;
    }
    if (ctrl && k == key(gdk::GDK_KEY_g)) || keyval == key(gdk::GDK_KEY_Escape) {
        // C-g first drops the part that fails, then cancels
        if (*st).emacs_is_failing != FALSE && *isearch_query(st) != 0 {
            while steps_len(st) > 0 && (*st).emacs_is_failing != FALSE {
                isearch_backspace(tab, st);
            }
            if (*st).emacs_is_failing == FALSE {
                return TRUE;
            }
        }
        emacs_isearch_exit(tab, FALSE);
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_BackSpace) && !ctrl && !alt {
        isearch_backspace(tab, st);
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_Return) || keyval == key(gdk::GDK_KEY_KP_Enter) {
        emacs_isearch_exit(tab, TRUE);
        return TRUE;
    }
    const MOVES: [(c_int, gtk::GtkMovementStep, c_int); 8] = [
        (gdk::GDK_KEY_Left, gtk::GTK_MOVEMENT_VISUAL_POSITIONS, -1),
        (gdk::GDK_KEY_Right, gtk::GTK_MOVEMENT_VISUAL_POSITIONS, 1),
        (gdk::GDK_KEY_Up, gtk::GTK_MOVEMENT_DISPLAY_LINES, -1),
        (gdk::GDK_KEY_Down, gtk::GTK_MOVEMENT_DISPLAY_LINES, 1),
        (gdk::GDK_KEY_Home, gtk::GTK_MOVEMENT_DISPLAY_LINE_ENDS, -1),
        (gdk::GDK_KEY_End, gtk::GTK_MOVEMENT_DISPLAY_LINE_ENDS, 1),
        (gdk::GDK_KEY_Page_Up, gtk::GTK_MOVEMENT_PAGES, -1),
        (gdk::GDK_KEY_Page_Down, gtk::GTK_MOVEMENT_PAGES, 1),
    ];
    let motion = MOVES.iter().any(|m| key(m.0) == keyval)
                 || keyval == key(gdk::GDK_KEY_Tab)
                 || keyval == key(gdk::GDK_KEY_ISO_Left_Tab);
    if ctrl || alt || motion {
        // Leave the search at the match, then run the key in the buffer
        emacs_isearch_exit(tab, TRUE);
        if emacs_handle_key(tab, st, keyval, state) == FALSE && motion {
            for (k, step, count) in MOVES {
                if key(k) == keyval {
                    gobject::g_signal_emit_by_name((*tab).view.cast(), c"move-cursor".as_ptr(), step, count, FALSE);
                }
            }
        }
        return TRUE;
    }
    FALSE // a character: the entry inserts it (one search step)
}

/// Keys of the minibuffer entry: Tab completes (GTK would move the focus
/// away), C-g / Escape quit
unsafe extern "C" fn on_emacs_mb_key_press(_ctrl: *mut c_void, keyval: c_uint, _keycode: c_uint, state: c_uint,
                                           data: *mut c_void) -> Gboolean {
    let tab: *mut EditorTab = data.cast();
    let st = state_of(tab);
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    if is_isearch(st) {
        return isearch_key(tab, st, keyval, state);
    }
    if keyval == key(gdk::GDK_KEY_Escape) || (ctrl && (keyval == key(gdk::GDK_KEY_g) || keyval == key(gdk::GDK_KEY_G))) {
        emacs_close_minibuffer(tab);
        emacs_echo(tab, c"Quit".as_ptr());
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_Tab) || keyval == key(gdk::GDK_KEY_ISO_Left_Tab) || keyval == key(gdk::GDK_KEY_KP_Tab) {
        if !ctrl && state & gdk::GDK_ALT_MASK == 0 {
            emacs_complete(st);
        }
        return TRUE;
    }
    FALSE
}

// ---------------------------------------------------------------------------
// The bars
// ---------------------------------------------------------------------------

unsafe extern "C" fn on_emacs_modes_clicked(_g: *mut c_void, _n: c_int, _x: f64, _y: f64, data: *mut c_void) {
    let tab: *mut EditorTab = data.cast();
    if !tab.is_null() && !(*tab).app.is_null() {
        code_problems_show((*tab).app, tab);
    }
}

unsafe fn label_with_class(text: *const c_char, class: &CStr) -> *mut GtkWidget {
    let l = gtk::gtk_label_new(text);
    gtk::gtk_widget_add_css_class(l, class.as_ptr());
    l
}

/// Build the Emacs bars (stored in st) below the editor view
///
/// # Safety
/// `tab` is an editor tab, `st` its mode state.
#[no_mangle]
pub unsafe extern "C" fn emacs_build_ui(tab: *mut EditorTab, st: *mut EditorModeState) {
    let data: *mut c_void = tab.cast();
    let emacs_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);

    // Modeline
    let modeline = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_add_css_class(modeline, c"emacs-modeline".as_ptr());

    (*st).emacs_ml_status = label_with_class(c"-U:--- ".as_ptr(), c"emacs-modeline-status");
    (*st).emacs_ml_bufname = label_with_class(if (*tab).name.is_null() { c"*scratch*".as_ptr() } else { (*tab).name },
                                              c"emacs-modeline-bufname");

    (*st).emacs_ml_modes = label_with_class(c"  (Text Fill)  ".as_ptr(), c"emacs-modeline-mode");
    gtk::gtk_widget_set_cursor_from_name((*st).emacs_ml_modes, c"pointer".as_ptr());
    let ml_click = gtk::gtk_gesture_click_new();
    connect(ml_click.cast(), c"released", on_emacs_modes_clicked as *const (), data, 0);
    gtk::gtk_widget_add_controller((*st).emacs_ml_modes, ml_click.cast());

    (*st).emacs_ml_pos = label_with_class(c"Top".as_ptr(), c"emacs-modeline-pos");
    (*st).emacs_ml_linecol = label_with_class(c"L1 C1".as_ptr(), c"emacs-modeline-pos");
    (*st).emacs_ml_vc = label_with_class(c"".as_ptr(), c"emacs-modeline-pos");
    editor_bar_label_shrinkable((*st).emacs_ml_vc, pango::PANGO_ELLIPSIZE_END);
    editor_bar_label_shrinkable((*st).emacs_ml_modes, pango::PANGO_ELLIPSIZE_END);

    let ml_dash = gtk::gtk_label_new(
        c"--------------------------------------------------------------------------------".as_ptr(),
    );
    gtk::gtk_widget_set_hexpand(ml_dash, TRUE);
    gtk::gtk_label_set_xalign(ml_dash.cast(), 0.0);
    gtk::gtk_widget_add_css_class(ml_dash, c"emacs-modeline-pos".as_ptr());

    editor_bar_label_shrinkable((*st).emacs_ml_bufname, pango::PANGO_ELLIPSIZE_MIDDLE);
    let ml: *mut gtk::GtkBox = modeline.cast();
    gtk::gtk_box_append(ml, (*st).emacs_ml_status);
    gtk::gtk_box_append(ml, (*st).emacs_ml_bufname);
    gtk::gtk_box_append(ml, (*st).emacs_ml_pos);
    gtk::gtk_box_append(ml, (*st).emacs_ml_linecol);
    gtk::gtk_box_append(ml, (*st).emacs_ml_vc);
    gtk::gtk_box_append(ml, (*st).emacs_ml_modes);
    gtk::gtk_box_append(ml, editor_bar_clip(ml_dash));
    (*st).emacs_modeline = modeline;

    // Minibuffer. No spacing: the typed text follows the prompt as in Emacs
    let minibuffer = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_add_css_class(minibuffer, c"emacs-minibuffer".as_ptr());

    (*st).emacs_mb_prompt = label_with_class(c"".as_ptr(), c"emacs-minibuffer-prompt");
    gtk::gtk_widget_set_visible((*st).emacs_mb_prompt, FALSE);

    (*st).emacs_mb_entry = gtk::gtk_entry_new();
    gtk::gtk_widget_add_css_class((*st).emacs_mb_entry, c"emacs-minibuffer-entry".as_ptr());
    gtk::gtk_widget_add_css_class((*st).emacs_mb_entry, c"flat".as_ptr());
    gtk::gtk_widget_set_margin_end((*st).emacs_mb_entry, 8); // before the match count or completions
    gtk::gtk_widget_set_hexpand((*st).emacs_mb_entry, TRUE);
    gtk::gtk_widget_set_visible((*st).emacs_mb_entry, FALSE);

    (*st).emacs_mb_echo = gtk::gtk_label_new(c"Emacs mode ready".as_ptr());
    editor_bar_label_shrinkable((*st).emacs_mb_echo, pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_xalign((*st).emacs_mb_echo.cast(), 0.0);
    gtk::gtk_widget_set_hexpand((*st).emacs_mb_echo, TRUE);
    gtk::gtk_widget_add_css_class((*st).emacs_mb_echo, c"emacs-minibuffer-echo".as_ptr());

    connect((*st).emacs_mb_entry.cast(), c"activate", on_emacs_mb_entry_activate as *const (), data, 0);
    connect((*st).emacs_mb_entry.cast(), c"changed", on_emacs_mb_entry_changed as *const (), data, 0);
    let mb_keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(mb_keys, gtk::GTK_PHASE_CAPTURE);
    connect(mb_keys.cast(), c"key-pressed", on_emacs_mb_key_press as *const (), data, 0);
    gtk::gtk_widget_add_controller((*st).emacs_mb_entry, mb_keys);

    let mb: *mut gtk::GtkBox = minibuffer.cast();
    gtk::gtk_box_append(mb, (*st).emacs_mb_prompt);
    gtk::gtk_box_append(mb, (*st).emacs_mb_entry);
    gtk::gtk_box_append(mb, (*st).emacs_mb_echo);
    (*st).emacs_minibuffer = minibuffer;

    gtk::gtk_box_append(emacs_box.cast(), (*st).emacs_modeline);
    gtk::gtk_box_append(emacs_box.cast(), (*st).emacs_minibuffer);
    (*st).emacs_box = emacs_box;
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

/// Move point; while the mark is active the region between mark and point
/// is the selection, so only the insert mark moves.
unsafe fn emacs_move_point(tab: *mut EditorTab, st: *mut EditorModeState, it: &GtkTextIter) {
    if (*st).emacs_mark_active != FALSE && !(*st).emacs_mark.is_null() {
        let mut mark = iter();
        gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut mark, (*st).emacs_mark);
        gtk::gtk_text_buffer_select_range((*tab).buffer, it, &mark);
    } else {
        gtk::gtk_text_buffer_place_cursor((*tab).buffer, it);
    }
    gtk::gtk_text_view_scroll_mark_onscreen((*tab).view.cast(), gtk::gtk_text_buffer_get_insert((*tab).buffer));
}

/// Deactivate the mark and drop the visible region, keeping point.
unsafe fn emacs_deactivate_mark(tab: *mut EditorTab, st: *mut EditorModeState) {
    (*st).emacs_mark_active = FALSE;
    let it = insert_iter(tab);
    gtk::gtk_text_buffer_place_cursor((*tab).buffer, &it);
}

/// C-l (recenter-top-bottom): put the cursor line in the middle of the
/// window, then at the top, then at the bottom on repeated presses
unsafe fn emacs_recenter(tab: *mut EditorTab, st: *mut EditorModeState) {
    let view: *mut gtk::GtkTextView = (*tab).view.cast();
    let adj = gtk::gtk_scrolled_window_get_vadjustment((*tab).scroll.cast());
    if adj.is_null() {
        return;
    }
    let it = insert_iter(tab);
    let (mut y, mut h) = (0, 0);
    gtk::gtk_text_view_get_line_yrange(view, &it, &mut y, &mut h);
    let mut vis: gdk::GdkRectangle = std::mem::zeroed();
    gtk::gtk_text_view_get_visible_rect(view, &mut vis);
    let top = match (*st).emacs_recenter_step {
        1 => y,
        2 => y + h - vis.height,
        _ => y + h / 2 - vis.height / 2,
    };
    // The adjustment clamps at both ends of the buffer, like Emacs at its start
    gtk::gtk_adjustment_set_value(adj, gtk::gtk_adjustment_get_value(adj) + (top - vis.y) as f64);
    (*st).emacs_recenter_step = ((*st).emacs_recenter_step + 1) % 3;
}

/// Page down (+1) / up (-1)
unsafe fn page(tab: *mut EditorTab, dir: f64) {
    let adj = gtk::gtk_scrolled_window_get_vadjustment((*tab).scroll.cast());
    if !adj.is_null() {
        gtk::gtk_adjustment_set_value(adj, gtk::gtk_adjustment_get_value(adj) + dir * gtk::gtk_adjustment_get_page_size(adj));
    }
}

/// The C-x keys
unsafe fn ctrl_x_key(tab: *mut EditorTab, keyval: c_uint, state: c_uint, ctrl: bool, alt: bool) -> Gboolean {
    let is_key = |a: c_int, b: c_int| keyval == key(a) || keyval == key(b);
    if ctrl && is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S) && !(*tab).path.is_null() {
        emacs_save_buffer(tab);
        return TRUE;
    } // C-x C-s without a file: asks for one, as C-x C-w
    if ctrl && (is_key(gdk::GDK_KEY_w, gdk::GDK_KEY_W) || is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S)) {
        emacs_ask_write_file(tab);
        return TRUE;
    }
    if is_key(gdk::GDK_KEY_u, gdk::GDK_KEY_U) {
        gtk::gtk_text_buffer_undo((*tab).buffer);
        emacs_echo(tab, c"Undo!".as_ptr());
        return TRUE;
    }
    if is_key(gdk::GDK_KEY_h, gdk::GDK_KEY_H) {
        let (mut s, mut e) = (iter(), iter());
        gtk::gtk_text_buffer_get_bounds((*tab).buffer, &mut s, &mut e);
        gtk::gtk_text_buffer_select_range((*tab).buffer, &s, &e);
        emacs_echo(tab, c"Mark set (buffer)".as_ptr());
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_c, gdk::GDK_KEY_C) {
        editor_close_tab((*tab).app, tab);
        return TRUE;
    }
    // Windows: split below / to the right (a second view of the file),
    // delete this one, keep only this one (the other views of the file)
    if !ctrl && !alt && is_key(gdk::GDK_KEY_2, gdk::GDK_KEY_3) {
        emacs_echo(tab, c"".as_ptr());
        editor_split_tab((*tab).app, tab,
                         if keyval == key(gdk::GDK_KEY_3) { EDITOR_MOVE_RIGHT } else { EDITOR_MOVE_DOWN });
        return TRUE;
    }
    if !ctrl && !alt && keyval == key(gdk::GDK_KEY_0) {
        editor_close_tab((*tab).app, tab);
        return TRUE;
    }
    if !ctrl && !alt && keyval == key(gdk::GDK_KEY_1) {
        emacs_echo(tab, c"".as_ptr());
        editor_close_other_views((*tab).app, tab);
        return TRUE;
    }
    let action = nav_keys::nav_keys_ctrl_x(keyval, state);
    match action {
        nav_keys::PANEL_NEXT => {
            // other-window: the next panel
            app_emit((*tab).app, APP_EVENT_FOCUS_NEXT_PANEL);
            return TRUE;
        }
        nav_keys::TAB_NEXT | nav_keys::TAB_PREV => {
            // next-buffer / previous-buffer: the tabs of the notebook
            emacs_echo(tab, c"".as_ptr());
            editor_modes_step_tab(tab, if action == nav_keys::TAB_NEXT { 1 } else { -1 });
            return TRUE;
        }
        nav_keys::QUICK_OPEN => {
            // find-file: a file of the project
            quick_open_show((*tab).app);
            return TRUE;
        }
        _ => {}
    }
    emacs_echo(tab, c"[C-x command complete]".as_ptr());
    TRUE
}

/// The M-g keys
unsafe fn meta_g_key(tab: *mut EditorTab, keyval: c_uint) -> Gboolean {
    let is_key = |a: c_int, b: c_int| keyval == key(a) || keyval == key(b);
    let app = (*tab).app;
    if is_key(gdk::GDK_KEY_g, gdk::GDK_KEY_G) {
        emacs_open_minibuffer(tab, EMACS_MINI_GOTO_LINE, c"Goto line: ".as_ptr(), c"".as_ptr());
    } else if is_key(gdk::GDK_KEY_i, gdk::GDK_KEY_I) {
        // imenu: the symbols of the buffer
        code_symbols_show(app, tab, message_fn());
    } else if is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S) {
        code_workspace_symbols_show(app, tab, message_fn());
    } else if is_key(gdk::GDK_KEY_n, gdk::GDK_KEY_N) {
        code_problems_step(app, tab, TRUE, message_fn());
    } else if is_key(gdk::GDK_KEY_p, gdk::GDK_KEY_P) {
        code_problems_step(app, tab, FALSE, message_fn());
    }
    TRUE
}

/// # Safety
/// `tab` is an editor tab whose Emacs widgets are built, `st` its mode
/// state.
#[no_mangle]
pub unsafe extern "C" fn emacs_handle_key(tab: *mut EditorTab, st: *mut EditorModeState, keyval: c_uint, state: c_uint)
                                          -> Gboolean {
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    let shift = state & gdk::GDK_SHIFT_MASK != 0;
    let is_key = |a: c_int, b: c_int| keyval == key(a) || keyval == key(b);
    let app = (*tab).app;

    // Ctrl / Alt / Shift pressed alone: a prefix (C-x, M-g) waits for the
    // real key (C-x, release Ctrl, then C-s)
    if is_modifier(keyval) {
        return FALSE;
    }

    // Handle Emacs minibuffer cancel / quit
    if ctrl && is_key(gdk::GDK_KEY_g, gdk::GDK_KEY_G) {
        (*st).emacs_prefix = EMACS_PREFIX_NONE;
        if (*st).emacs_mark_active != FALSE {
            emacs_deactivate_mark(tab, st);
        }
        emacs_echo(tab, c"Quit".as_ptr());
        emacs_close_minibuffer(tab);
        return TRUE;
    }

    // 1. Emacs Prefix C-x
    if ctrl && is_key(gdk::GDK_KEY_x, gdk::GDK_KEY_X) {
        (*st).emacs_prefix = EMACS_PREFIX_CTRL_X;
        emacs_echo(tab, c"C-x-".as_ptr());
        return TRUE;
    }

    // 2. Emacs Prefix M-g
    if alt && is_key(gdk::GDK_KEY_g, gdk::GDK_KEY_G) {
        (*st).emacs_prefix = EMACS_PREFIX_META_G;
        emacs_echo(tab, c"M-g-".as_ptr());
        return TRUE;
    }

    // 2b. Emacs Prefix C-h (help)
    if ctrl && !alt && is_key(gdk::GDK_KEY_h, gdk::GDK_KEY_H) && (*st).emacs_prefix == EMACS_PREFIX_NONE {
        (*st).emacs_prefix = EMACS_PREFIX_CTRL_H;
        emacs_echo(tab, c"C-h-".as_ptr());
        return TRUE;
    }
    if (*st).emacs_prefix == EMACS_PREFIX_CTRL_H {
        (*st).emacs_prefix = EMACS_PREFIX_NONE;
        if keyval == key(gdk::GDK_KEY_period) {
            // display-local-help: what the identifier at point is
            code_help_show(app, tab);
        } else {
            emacs_echo(tab, c"C-h: no help command for this key (C-h . describes the symbol at point)".as_ptr());
        }
        return TRUE;
    }

    // Resolve C-x combinations
    if (*st).emacs_prefix == EMACS_PREFIX_CTRL_X {
        (*st).emacs_prefix = EMACS_PREFIX_NONE;
        return ctrl_x_key(tab, keyval, state, ctrl, alt);
    }

    // Resolve M-g combinations
    if (*st).emacs_prefix == EMACS_PREFIX_META_G {
        (*st).emacs_prefix = EMACS_PREFIX_NONE;
        return meta_g_key(tab, keyval);
    }

    // 2c. *dungeon* buffer (M-x dunnet): RET runs the prompt line, C-a
    // stops after the prompt, Backspace/Delete cannot erase earlier output
    if (!alt || !is_key(gdk::GDK_KEY_x, gdk::GDK_KEY_X))
       && editor_dunnet_is_dungeon(tab) != FALSE
       && editor_dunnet_handle_key(tab, keyval, state) != FALSE
    {
        return TRUE;
    }

    // 3. Navigation. Plain arrows/Home/End extend the region while the mark
    // is active (GtkTextView would otherwise drop the selection).
    if (*st).emacs_mark_active != FALSE
       && !ctrl
       && !alt
       && !shift
       && [gdk::GDK_KEY_Left, gdk::GDK_KEY_Right, gdk::GDK_KEY_Up, gdk::GDK_KEY_Down, gdk::GDK_KEY_Home, gdk::GDK_KEY_End]
           .iter()
           .any(|&k| keyval == key(k))
    {
        let mut it = insert_iter(tab);
        match keyval as c_int {
            gdk::GDK_KEY_Left => {
                gtk::gtk_text_iter_backward_cursor_position(&mut it);
            }
            gdk::GDK_KEY_Right => {
                gtk::gtk_text_iter_forward_cursor_position(&mut it);
            }
            gdk::GDK_KEY_Up => {
                gtk::gtk_text_iter_backward_line(&mut it);
            }
            gdk::GDK_KEY_Down => {
                gtk::gtk_text_iter_forward_line(&mut it);
            }
            gdk::GDK_KEY_Home => gtk::gtk_text_iter_set_line_offset(&mut it, 0),
            _ => {
                if gtk::gtk_text_iter_ends_line(&it) == FALSE {
                    gtk::gtk_text_iter_forward_to_line_end(&mut it);
                }
            }
        }
        emacs_move_point(tab, st, &it);
        return TRUE;
    }
    // Moves of point: C-f C-b C-n C-p M-f M-b C-a C-e
    let mv: Option<unsafe fn(&mut GtkTextIter)> = if ctrl && is_key(gdk::GDK_KEY_f, gdk::GDK_KEY_F) {
        Some(|it| {
            gtk::gtk_text_iter_forward_cursor_position(it);
        })
    } else if ctrl && is_key(gdk::GDK_KEY_b, gdk::GDK_KEY_B) {
        Some(|it| {
            gtk::gtk_text_iter_backward_cursor_position(it);
        })
    } else if ctrl && is_key(gdk::GDK_KEY_n, gdk::GDK_KEY_N) {
        Some(|it| {
            gtk::gtk_text_iter_forward_line(it);
        })
    } else if ctrl && is_key(gdk::GDK_KEY_p, gdk::GDK_KEY_P) {
        Some(|it| {
            gtk::gtk_text_iter_backward_line(it);
        })
    } else if alt && is_key(gdk::GDK_KEY_f, gdk::GDK_KEY_F) {
        Some(|it| {
            gtk::gtk_text_iter_forward_word_end(it);
        })
    } else if alt && is_key(gdk::GDK_KEY_b, gdk::GDK_KEY_B) {
        Some(|it| {
            gtk::gtk_text_iter_backward_word_start(it);
        })
    } else if ctrl && is_key(gdk::GDK_KEY_a, gdk::GDK_KEY_A) {
        Some(|it| gtk::gtk_text_iter_set_line_offset(it, 0))
    } else if ctrl && is_key(gdk::GDK_KEY_e, gdk::GDK_KEY_E) {
        Some(|it| {
            if gtk::gtk_text_iter_ends_line(it) == FALSE {
                gtk::gtk_text_iter_forward_to_line_end(it);
            }
        })
    } else {
        None
    };
    if let Some(mv) = mv {
        let mut it = insert_iter(tab);
        mv(&mut it);
        emacs_move_point(tab, st, &it);
        return TRUE;
    }
    // xref: M-. definition (C-u M-. declaration), M-, back, C-M-, forward
    if alt && keyval == key(gdk::GDK_KEY_period) {
        code_nav_goto_definition(app, tab, (*st).emacs_universal_arg, message_fn());
        return TRUE;
    }
    if alt && keyval == key(gdk::GDK_KEY_question) {
        // xref-find-references
        code_refs_find(app, tab, message_fn());
        return TRUE;
    }
    if (alt && !ctrl && keyval == key(gdk::GDK_KEY_slash)) || (alt && ctrl && is_key(gdk::GDK_KEY_i, gdk::GDK_KEY_I)) {
        // completion-at-point (C-M-i) / dabbrev-expand (M-/)
        code_complete_trigger(app, tab);
        return TRUE;
    }
    if alt && keyval == key(gdk::GDK_KEY_comma) {
        if ctrl {
            code_nav_forward(app, tab, message_fn());
        } else {
            code_nav_back(app, tab, message_fn());
        }
        return TRUE;
    }
    if alt && keyval == key(gdk::GDK_KEY_less) {
        let mut it = iter();
        gtk::gtk_text_buffer_get_start_iter((*tab).buffer, &mut it);
        emacs_move_point(tab, st, &it);
        return TRUE;
    }
    if alt && keyval == key(gdk::GDK_KEY_greater) {
        let mut it = iter();
        gtk::gtk_text_buffer_get_end_iter((*tab).buffer, &mut it);
        emacs_move_point(tab, st, &it);
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_v, gdk::GDK_KEY_V) {
        page(tab, 1.0);
        return TRUE;
    }
    if alt && is_key(gdk::GDK_KEY_v, gdk::GDK_KEY_V) {
        page(tab, -1.0);
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_l, gdk::GDK_KEY_L) {
        emacs_recenter(tab, st);
        return TRUE;
    }

    // 4. Edit & Selection: Mark, Cut, Copy, Paste, Delete
    if ctrl && is_key(gdk::GDK_KEY_space, gdk::GDK_KEY_at) {
        // C-SPC right after C-SPC toggles the mark without moving it
        if (*st).emacs_last_set_mark != FALSE && !(*st).emacs_mark.is_null() {
            if (*st).emacs_mark_active != FALSE {
                emacs_deactivate_mark(tab, st);
                emacs_echo(tab, c"Mark deactivated".as_ptr());
            } else {
                let it = insert_iter(tab);
                (*st).emacs_mark_active = TRUE;
                emacs_move_point(tab, st, &it);
                emacs_echo(tab, c"Mark activated".as_ptr());
            }
            return TRUE;
        }
        (*st).emacs_last_set_mark = TRUE;
        let it = insert_iter(tab);
        if (*st).emacs_mark.is_null() {
            (*st).emacs_mark = gtk::gtk_text_buffer_create_mark((*tab).buffer, c"emacs_mark".as_ptr(), &it, TRUE);
        } else {
            gtk::gtk_text_buffer_move_mark((*tab).buffer, (*st).emacs_mark, &it);
        }
        (*st).emacs_mark_active = TRUE;
        emacs_move_point(tab, st, &it);
        emacs_echo(tab, c"Mark set".as_ptr());
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_w, gdk::GDK_KEY_W) {
        // Cut (Kill-region)
        gtk::gtk_text_buffer_cut_clipboard((*tab).buffer, gtk::gtk_widget_get_clipboard((*tab).view), TRUE);
        (*st).emacs_mark_active = FALSE;
        emacs_echo(tab, c"Kill region".as_ptr());
        return TRUE;
    }
    if alt && is_key(gdk::GDK_KEY_w, gdk::GDK_KEY_W) {
        // Copy (Kill-ring-save)
        gtk::gtk_text_buffer_copy_clipboard((*tab).buffer, gtk::gtk_widget_get_clipboard((*tab).view));
        emacs_deactivate_mark(tab, st);
        emacs_echo(tab, c"Kill ring save".as_ptr());
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_y, gdk::GDK_KEY_Y) {
        // Paste (Yank) at point, not over the region
        if (*st).emacs_mark_active != FALSE {
            emacs_deactivate_mark(tab, st);
        }
        gtk::gtk_text_buffer_paste_clipboard((*tab).buffer, gtk::gtk_widget_get_clipboard((*tab).view), null_mut(), TRUE);
        emacs_echo(tab, c"Yank".as_ptr());
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_k, gdk::GDK_KEY_K) {
        // Kill line
        let start = insert_iter(tab);
        let mut end = start;
        if gtk::gtk_text_iter_ends_line(&end) != FALSE {
            gtk::gtk_text_iter_forward_char(&mut end);
        } else {
            gtk::gtk_text_iter_forward_to_line_end(&mut end);
        }
        let text = gtk::gtk_text_buffer_get_text((*tab).buffer, &start, &end, TRUE);
        gdk::gdk_clipboard_set_text(gtk::gtk_widget_get_clipboard((*tab).view), text);
        glib::g_free(text.cast());
        let (mut start, mut end) = (start, end);
        gtk::gtk_text_buffer_delete((*tab).buffer, &mut start, &mut end);
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_d, gdk::GDK_KEY_D) {
        // Delete char
        let mut start = insert_iter(tab);
        let mut end = start;
        if gtk::gtk_text_iter_is_end(&end) == FALSE {
            gtk::gtk_text_iter_forward_cursor_position(&mut end);
            gtk::gtk_text_buffer_delete((*tab).buffer, &mut start, &mut end);
        }
        return TRUE;
    }
    if alt && is_key(gdk::GDK_KEY_d, gdk::GDK_KEY_D) {
        // Kill word forward
        let mut start = insert_iter(tab);
        let mut end = start;
        gtk::gtk_text_iter_forward_word_end(&mut end);
        gtk::gtk_text_buffer_delete((*tab).buffer, &mut start, &mut end);
        return TRUE;
    }
    if alt && is_key(gdk::GDK_KEY_BackSpace, gdk::GDK_KEY_Delete) {
        // Backward kill word
        let mut end = insert_iter(tab);
        let mut start = end;
        gtk::gtk_text_iter_backward_word_start(&mut start);
        gtk::gtk_text_buffer_delete((*tab).buffer, &mut start, &mut end);
        return TRUE;
    }

    // 5. Undo & Redo
    if ctrl && is_key(gdk::GDK_KEY_slash, gdk::GDK_KEY_underscore) {
        gtk::gtk_text_buffer_undo((*tab).buffer);
        emacs_echo(tab, c"Undo!".as_ptr());
        return TRUE;
    }
    if (ctrl && shift && keyval == key(gdk::GDK_KEY_underscore)) || (alt && keyval == key(gdk::GDK_KEY_underscore)) {
        gtk::gtk_text_buffer_redo((*tab).buffer);
        emacs_echo(tab, c"Redo!".as_ptr());
        return TRUE;
    }

    // 6. Find & Replace (I-search / Query Replace)
    if ctrl && (is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S) || is_key(gdk::GDK_KEY_r, gdk::GDK_KEY_R)) {
        let fwd = is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S);
        emacs_open_minibuffer(tab,
                              if fwd { EMACS_MINI_ISEARCH_FWD } else { EMACS_MINI_ISEARCH_BWD },
                              if fwd { c"I-search: ".as_ptr() } else { c"I-search backward: ".as_ptr() },
                              c"".as_ptr());
        isearch_start(tab, st, fwd);
        return TRUE;
    }
    if alt && (keyval == key(gdk::GDK_KEY_percent) || (shift && keyval == key(gdk::GDK_KEY_5))) {
        emacs_open_minibuffer(tab, EMACS_MINI_QUERY_REPLACE_FIND, c"Query replace: ".as_ptr(), c"".as_ptr());
        return TRUE;
    }

    // 7. Format Text
    if alt && is_key(gdk::GDK_KEY_q, gdk::GDK_KEY_Q) {
        editor_mode_format_paragraph(tab, 72);
        emacs_echo(tab, c"fill-paragraph (72 cols)".as_ptr());
        return TRUE;
    }
    if alt && is_key(gdk::GDK_KEY_u, gdk::GDK_KEY_U) {
        editor_mode_change_case(tab, CASE_UPPER);
        return TRUE;
    }
    if alt && is_key(gdk::GDK_KEY_l, gdk::GDK_KEY_L) {
        editor_mode_change_case(tab, CASE_LOWER);
        return TRUE;
    }
    if alt && is_key(gdk::GDK_KEY_c, gdk::GDK_KEY_C) {
        editor_mode_change_case(tab, CASE_CAPITALIZE);
        return TRUE;
    }

    // 8. M-x Command Prompt
    if alt && is_key(gdk::GDK_KEY_x, gdk::GDK_KEY_X) {
        emacs_open_minibuffer(tab, EMACS_MINI_MX, c"M-x ".as_ptr(), c"".as_ptr());
        return TRUE;
    }

    FALSE
}
