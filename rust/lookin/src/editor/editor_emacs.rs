//! Emacs editor mode (editor/editor_modes_private.rs), a visual clone:
//! modeline, minibuffer, prefix keys and commands.

use crate::core::app_types::app_static;
use std::rc::{Rc, Weak};
use crate::editor::editor::{editor_close, editor_close_other_views, editor_save_current_force, editor_set_mode, editor_split_tab, editor_toggle_line_numbers};
use crate::editor::editor_modes::{bar_clip, editor_mode_align_text,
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
use crate::core::app_types::Tab;
use crate::editor::editor_defs::{tab_share, app_mut, tab_app, tab_buffer, tab_ref, tab_name, tab_path, tab_scroll, tab_view, EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE, EDITOR_MOVE_DOWN, EDITOR_MOVE_RIGHT};
use crate::editor::editor_info::editor_info_clear_diag_classes;
use crate::editor::editor_modes_private::{with_state, EditorModeState, EmacsIsearchStep, EmacsMiniMode, EmacsPromptFunc,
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
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::search::quick_open::quick_open_show;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::translate::IntoGlib;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint, CStr};

// Case conversion modes (editor_modes.rs)
use crate::editor::editor_modes::{CASE_CAPITALIZE, CASE_LOWER, CASE_UPPER};

const ISEARCH_TAG: &CStr = c"emacs_isearch";
const ISEARCH_LAZY_TAG: &CStr = c"emacs_isearch_lazy";
const ISEARCH_MAX_LAZY: c_int = 10000;
const ISEARCH_QUERY_KEY: &str = "isearch-query";

fn key(k: c_int) -> c_uint {
    k as c_uint
}

fn message_fn() -> CodeNavMessageFunc {
    Some(crate::editor::editor_modes::mode_message)
}

/// A value of the mode state of tab (the default without one)
fn get<T: Default>(tab: &Tab, f: impl FnOnce(&mut EditorModeState) -> T) -> T {
    with_state(EditorTab::as_raw(tab), f).unwrap_or_default()
}

/// Change the mode state of tab (nothing without one)
fn set(tab: &Tab, f: impl FnOnce(&mut EditorModeState)) {
    with_state(EditorTab::as_raw(tab), f);
}

fn mb_entry(tab: &Tab) -> Option<gtk4::Entry> {
    get(tab, |s| s.emacs_mb_entry.clone())
}

fn mb_prompt(tab: &Tab) -> Option<gtk4::Label> {
    get(tab, |s| s.emacs_mb_prompt.clone())
}

fn mb_echo(tab: &Tab) -> Option<gtk4::Label> {
    get(tab, |s| s.emacs_mb_echo.clone())
}

/// Set the mark of C-SPC at it (made on first use, left gravity)
fn set_mark(tab: &Tab, it: &gtk4::TextIter) {
    let Some(b) = tab_buffer(EditorTab::as_raw(tab)) else { return };
    match get(tab, |s| s.emacs_mark.clone()) {
        Some(m) => b.move_mark(&m, it),
        None => {
            let m = b.create_mark(Some("emacs_mark"), it, true);
            set(tab, |s| s.emacs_mark = Some(m));
        }
    }
}

/// The file name of a tab as shown (its name, else its path)
fn name_or_path(tab: &Tab) -> String {
    tab_name(EditorTab::as_raw(tab)).or_else(|| tab_path(EditorTab::as_raw(tab)))
        .map(|n| String::from_utf8_lossy(&n).into_owned()).unwrap_or_default()
}

/// Show msg in the echo area (tab NULL or an editor tab)
pub fn emacs_echo(tab: *mut EditorTab, msg: &str) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    let Some(echo) = with_state(EditorTab::as_raw(tab), |s| {
        s.diag_shown = FALSE;
        s.emacs_mb_echo.clone()
    }) else {
        return;
    };
    if let Some(echo) = echo {
        editor_info_clear_diag_classes(echo.upcast_ref());
        crate::test_hooks::label_set_text(&echo, msg);
    }
}

// ---------------------------------------------------------------------------
// Incremental search (C-s / C-r), as in Emacs
// ---------------------------------------------------------------------------

fn is_isearch(tab: &Tab) -> bool {
    matches!(get(tab, |s| s.emacs_mini_mode), EMACS_MINI_ISEARCH_FWD | EMACS_MINI_ISEARCH_BWD)
}

/// Case-insensitive unless the query has an upper-case letter
fn isearch_flags(q: &str) -> gtk4::TextSearchFlags {
    // SAFETY: a pure GLib function of a character
    if q.chars().any(|c| unsafe { glib::g_unichar_isupper(c as u32) } != FALSE) {
        gtk4::TextSearchFlags::TEXT_ONLY
    } else {
        gtk4::TextSearchFlags::TEXT_ONLY | gtk4::TextSearchFlags::CASE_INSENSITIVE
    }
}

/// The search state of the mode state
#[derive(Default, Clone, Copy)]
struct Is {
    origin: c_int,
    ms: c_int,
    me: c_int,
    has: bool,
    failing: bool,
    wrapped: bool,
    forward: bool,
}

fn is_get(tab: &Tab) -> Is {
    get(tab, |s| Is {
        origin: s.emacs_is_origin,
        ms: s.emacs_is_ms,
        me: s.emacs_is_me,
        has: s.emacs_is_has != FALSE,
        failing: s.emacs_is_failing != FALSE,
        wrapped: s.emacs_is_wrapped != FALSE,
        forward: s.emacs_is_forward != FALSE,
    })
}

fn is_set(tab: &Tab, is: Is) {
    set(tab, |s| {
        s.emacs_is_origin = is.origin;
        s.emacs_is_ms = is.ms;
        s.emacs_is_me = is.me;
        s.emacs_is_has = is.has as Gboolean;
        s.emacs_is_failing = is.failing as Gboolean;
        s.emacs_is_wrapped = is.wrapped as Gboolean;
        s.emacs_is_forward = is.forward as Gboolean;
    });
}

fn isearch_query(tab: &Tab) -> String {
    mb_entry(tab).map(|e| e.text().to_string()).unwrap_or_default()
}

/// Search q from offset from; forward finds a match starting at or after
/// it, backward one ending at or before it
fn isearch_find(buffer: &gtk4::TextBuffer, q: &str, from: c_int, forward: bool) -> Option<(c_int, c_int)> {
    let it = buffer.iter_at_offset(from);
    let found = if forward {
        it.forward_search(q, isearch_flags(q), None)
    } else {
        it.backward_search(q, isearch_flags(q), None)
    };
    found.map(|(s, e)| (s.offset(), e.offset()))
}

/// bg: a palette role ("@editor_match")
fn isearch_tag(b: &gtk4::TextBuffer, name: &CStr, bg: &CStr) -> gtk4::TextTag {
    let t = crate::theme::text_tags::text_tag_create(b, Some(name), true,
                                                      &[(c"background", crate::theme::text_tags::TagVal::S(bg))]);
    // Above the syntax highlighting and the selection-like tags
    t.set_priority(b.tag_table().size() - 1);
    t
}

fn isearch_clear_highlight(buffer: &gtk4::TextBuffer) {
    let (s, e) = buffer.bounds();
    for name in [ISEARCH_TAG, ISEARCH_LAZY_TAG] {
        if let Some(t) = buffer.tag_table().lookup(name.to_str().unwrap_or_default()) {
            buffer.remove_tag(&t, &s, &e);
        }
    }
}

/// Show the search state: prompt, highlighted matches, match count, cursor
fn isearch_update(tab: &Tab) {
    let Some(buffer) = tab_buffer(EditorTab::as_raw(tab)) else { return };
    let q = isearch_query(tab);
    let is = is_get(tab);
    // "Failing wrapped I-search backward: "
    let failing = is.failing && !q.is_empty();
    let wrapped = match (is.wrapped, failing) {
        (true, true) => "wrapped ",
        (true, false) => "Wrapped ",
        _ => "",
    };
    let prompt = format!("{}{wrapped}I-search{}: ", if failing { "Failing " } else { "" },
                         if is.forward { "" } else { " backward" });
    if let Some(l) = mb_prompt(tab) {
        l.set_text(&prompt);
    }
    // The query this state belongs to: a typed character pushes it (DEL)
    if let Some(e) = mb_entry(tab) {
        set_rust_data(&e, ISEARCH_QUERY_KEY, std::rc::Rc::new(q.clone()));
    }

    isearch_clear_highlight(&buffer);
    let (mut total, mut index) = (0, 0);
    if !q.is_empty() {
        let lazy = isearch_tag(&buffer, ISEARCH_LAZY_TAG, c"@editor_match");
        let mut it = buffer.start_iter();
        while total < ISEARCH_MAX_LAZY {
            let Some((s, mut e)) = it.forward_search(&q, isearch_flags(&q), None) else { break };
            total += 1;
            if is.has && s.offset() <= is.ms {
                index = total;
            }
            buffer.apply_tag(&lazy, &s, &e);
            if s == e && !e.forward_char() {
                break;
            }
            it = e;
        }
    }
    let mut cur = if is.has {
        let s = buffer.iter_at_offset(is.ms);
        let e = buffer.iter_at_offset(is.me);
        buffer.apply_tag(&isearch_tag(&buffer, ISEARCH_TAG, c"@editor_match_current"), &s, &e);
        if is.forward {
            e
        } else {
            s
        }
    } else {
        buffer.iter_at_offset(is.origin)
    };
    buffer.place_cursor(&cur);
    if let Some(v) = tab_view(EditorTab::as_raw(tab)) {
        v.scroll_to_iter(&mut cur, 0.15, false, 0.0, 0.0);
    }

    let plus = if total >= ISEARCH_MAX_LAZY { "+" } else { "" };
    let hint = if q.is_empty() {
        String::new()
    } else if is.failing {
        format!("[?/{total}{plus}]")
    } else {
        format!("[{index}/{total}{plus}]")
    };
    if let Some(l) = mb_echo(tab) {
        l.set_text(&hint);
        l.set_visible(!hint.is_empty());
    }
}

fn steps_push(tab: &Tab, query: String) {
    let is = is_get(tab);
    let step = EmacsIsearchStep {
        query,
        ms: is.ms,
        me: is.me,
        has: is.has as Gboolean,
        failing: is.failing as Gboolean,
        wrapped: is.wrapped as Gboolean,
        forward: is.forward as Gboolean,
    };
    set(tab, |s| s.emacs_is_steps.get_or_insert_with(Vec::new).push(step));
}

/// Remember the current state, for DEL
fn isearch_push(tab: &Tab) {
    steps_push(tab, isearch_query(tab));
}

fn steps_len(tab: &Tab) -> usize {
    get(tab, |s| s.emacs_is_steps.as_ref().map_or(0, Vec::len))
}

fn isearch_set_query(tab: &Tab, q: &str) {
    set(tab, |s| s.emacs_is_setting = TRUE);
    if let Some(e) = mb_entry(tab) {
        e.set_text(q);
        e.set_position(-1);
    }
    set(tab, |s| s.emacs_is_setting = FALSE);
}

/// The query changed (typing, C-w): extend the match in place, or fail
fn isearch_query_changed(tab: &Tab) {
    let q = isearch_query(tab);
    let mut is = is_get(tab);
    if q.is_empty() {
        is.has = false;
        is.failing = false;
        is.wrapped = false;
    } else if !is.failing {
        let Some(buffer) = tab_buffer(EditorTab::as_raw(tab)) else { return };
        let from = if is.forward {
            if is.has {
                is.ms
            } else {
                is.origin
            }
        } else {
            let end = buffer.char_count();
            if is.has {
                (is.ms + q.chars().count() as c_int).min(end)
            } else {
                is.origin
            }
        };
        match isearch_find(&buffer, &q, from, is.forward) {
            Some((ms, me)) => {
                is.ms = ms;
                is.me = me;
                is.has = true;
            }
            None => is.failing = true,
        }
    }
    is_set(tab, is);
    isearch_update(tab);
}

/// C-s / C-r while searching: next match, change direction, wrap, or reuse
/// the last search when the query is empty
fn isearch_repeat(tab: &Tab, forward: bool) {
    let q = isearch_query(tab);
    isearch_push(tab);
    let mut is = is_get(tab);
    if q.is_empty() {
        let last = get(tab, |s| s.emacs_last_search.clone()).unwrap_or_default();
        if last.is_empty() {
            set(tab, |s| {
                if let Some(v) = s.emacs_is_steps.as_mut() {
                    v.pop();
                }
            });
            return;
        }
        is.forward = forward;
        is_set(tab, is);
        isearch_set_query(tab, &last);
        isearch_query_changed(tab);
        return;
    }
    if forward != is.forward {
        // Reversing keeps the match: the cursor goes to its other end
        is.forward = forward;
        is_set(tab, is);
        isearch_update(tab);
        return;
    }
    let Some(buffer) = tab_buffer(EditorTab::as_raw(tab)) else { return };
    let from = if is.failing {
        is.wrapped = true;
        if forward {
            0
        } else {
            buffer.char_count()
        }
    } else if is.has {
        let mut from = if forward { is.me } else { is.ms };
        if is.ms == is.me {
            from += if forward { 1 } else { -1 };
        }
        from
    } else {
        is.origin
    };
    match isearch_find(&buffer, &q, from, forward) {
        Some((ms, me)) => {
            is.ms = ms;
            is.me = me;
            is.has = true;
            is.failing = false;
        }
        None => is.failing = true,
    }
    is_set(tab, is);
    isearch_update(tab);
}

/// DEL: undo the last search step (a typed character or a C-s / C-r)
fn isearch_backspace(tab: &Tab) {
    let Some(step) = get(tab, |s| s.emacs_is_steps.as_mut().and_then(Vec::pop)) else { return };
    isearch_set_query(tab, &step.query);
    let origin = is_get(tab).origin;
    is_set(tab, Is {
        origin,
        ms: step.ms,
        me: step.me,
        has: step.has != FALSE,
        failing: step.failing != FALSE,
        wrapped: step.wrapped != FALSE,
        forward: step.forward != FALSE,
    });
    isearch_update(tab);
}

/// C-w: add the rest of the word after the cursor to the query
fn isearch_yank_word(tab: &Tab) {
    let Some(buffer) = tab_buffer(EditorTab::as_raw(tab)) else { return };
    let is = is_get(tab);
    let from = if is.has { is.me } else { is.origin };
    let s = buffer.iter_at_offset(from);
    let mut e = s;
    if !e.forward_word_end() {
        e = buffer.end_iter();
    }
    let word = buffer.text(&s, &e, false);
    if !word.is_empty() {
        isearch_push(tab);
        let q = format!("{}{word}", isearch_query(tab));
        isearch_set_query(tab, &q);
        isearch_query_changed(tab);
    }
}

fn isearch_start(tab: &Tab, forward: bool) {
    let Some(b) = tab_buffer(EditorTab::as_raw(tab)) else { return };
    let it = b.iter_at_mark(&b.get_insert());
    b.place_cursor(&it); // drop the selection
    set(tab, |s| {
        s.emacs_mark_active = FALSE;
        s.emacs_is_steps.get_or_insert_with(Vec::new).clear();
    });
    is_set(tab, Is { origin: it.offset(), forward, ..is_get(tab) });
    set(tab, |s| {
        s.emacs_is_has = FALSE;
        s.emacs_is_failing = FALSE;
        s.emacs_is_wrapped = FALSE;
    });
    isearch_update(tab);
}

fn isearch_end(tab: &Tab) {
    if let Some(b) = tab_buffer(EditorTab::as_raw(tab)) {
        isearch_clear_highlight(&b);
    }
    set(tab, |s| {
        if let Some(v) = s.emacs_is_steps.as_mut() {
            v.clear();
        }
    });
}

/// Close the minibuffer (tab: an editor tab whose Emacs widgets are built)
pub fn emacs_close_minibuffer(tab: *mut EditorTab) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if is_isearch(tab) {
        isearch_end(tab);
    }
    set(tab, |s| {
        s.emacs_mini_mode = EMACS_MINI_NONE;
        s.emacs_prefix = EMACS_PREFIX_NONE;
        s.emacs_prompt_cb = None;
        s.emacs_prompt_data = None;
        s.emacs_completions = None;
    });
    if let Some(w) = mb_prompt(tab) {
        w.set_visible(false);
    }
    if let Some(w) = mb_entry(tab) {
        w.set_visible(false);
    }
    if let Some(w) = mb_echo(tab) {
        w.set_visible(true);
    }
    if let Some(v) = tab_view(EditorTab::as_raw(tab)) {
        v.grab_focus();
    }
}

/// M-x command names offered by Tab completion
const MX_COMMANDS: [&str; 29] = [
    "auto-revert-mode", "display-line-numbers-mode", "dunnet", "fill-paragraph",
    "flymake-show-buffer-diagnostics", "goto-line",
    "imenu-list", "lsp-execute-code-action", "lsp-find-implementation", "lsp-find-type-definition",
    "lsp-format-buffer", "lsp-format-region", "lsp-rename", "notepad-mode", "org-mode", "query-replace", "redo",
    "revert-buffer", "save-buffer", "set-justification-center", "set-justification-full",
    "set-justification-left", "set-justification-right", "text-mode", "toggle-truncate-lines", "undo",
    "vim-mode", "visual-line-mode", "write-file",
];

/// The candidates Tab completes the minibuffer's text to (of its last word
/// with last_word; tab an editor tab)
pub fn emacs_prompt_set_completions(tab: *mut EditorTab, candidates: Vec<String>, last_word: bool) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    set(tab, |s| {
        s.emacs_completions = Some(candidates);
        s.emacs_complete_word = last_word as Gboolean;
    });
}

fn emacs_open_minibuffer(tab: &Tab, mode: EmacsMiniMode, prompt: &str, default_val: &str) {
    set(tab, |s| {
        s.emacs_mini_mode = mode;
        s.emacs_completions = None;
    });
    if mode == EMACS_MINI_MX {
        let mut names: Vec<String> = MX_COMMANDS.iter().map(|c| c.to_string()).collect();
        // SAFETY: an editor tab
        unsafe { orgmode_editor_add_command_names(EditorTab::as_raw(tab), &mut names) };
        names.sort(); // byte order, as g_strcmp0()
        emacs_prompt_set_completions(EditorTab::as_raw(tab), names, false);
    }
    let (Some(p), Some(entry), Some(echo)) = (mb_prompt(tab), mb_entry(tab), mb_echo(tab)) else { return };
    p.set_text(prompt);
    entry.set_text(default_val);
    p.set_visible(true);
    entry.set_visible(true);
    echo.set_visible(false);
    entry.grab_focus();
}

/// C-x C-w: the file name asked, the buffer's file as the user knows it
/// ("server:~/a.txt" on a mounted machine)
fn emacs_ask_write_file(tab: &Tab) {
    let shown = tab_path(EditorTab::as_raw(tab))
        .map(|p| String::from_utf8_lossy(&crate::core::remote_path::display(app_static(tab_app(EditorTab::as_raw(tab))),
            &p)).into_owned());
    emacs_open_minibuffer(tab, EMACS_MINI_WRITE_FILE, "Write file: ", &shown.unwrap_or_default());
}

/// Ask with prompt in the minibuffer (initial: the text it starts with);
/// cb gets the answer and data (tab: an editor tab whose Emacs widgets are
/// built)
pub fn emacs_prompt(tab: *mut EditorTab, prompt: &str, initial: &str, cb: EmacsPromptFunc, data: Option<String>) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    set(tab, |s| s.emacs_prompt_data = None);
    emacs_open_minibuffer(tab, EMACS_MINI_CALLBACK, prompt, initial);
    set(tab, |s| {
        s.emacs_prompt_cb = cb;
        s.emacs_prompt_data = data;
    });
    if let Some(e) = mb_entry(tab) {
        e.set_position(-1);
    }
}

/// Answered yes: the first character after blanks is y or Y
fn answered_yes(text: Option<&str>) -> bool {
    matches!(text.unwrap_or_default().trim_start_matches([' ', '\t']).chars().next(), Some('y' | 'Y'))
}

/// Save the tab's file (the last focused editor)
fn save_now(tab: &Tab) {
    let app = tab_app(EditorTab::as_raw(tab));
    if let Some(a) = app_mut(app) {
        a.set_last_focused(EditorTab::as_raw(tab));
    }
    editor_save_current_force(app_static(app));
}

fn emacs_confirm_save_cb(tab: *mut EditorTab, text: Option<&str>, _data: Option<&str>) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if answered_yes(text) {
        save_now(tab);
        let path = tab_path(EditorTab::as_raw(tab))
            .map(|p| String::from_utf8_lossy(&p).into_owned()).unwrap_or_default();
        emacs_echo(EditorTab::as_raw(tab), &format!("Wrote {path}"));
    } else {
        emacs_echo(EditorTab::as_raw(tab), "Save cancelled");
    }
}

fn emacs_save_buffer(tab: &Tab) {
    let Some(path) = tab_path(EditorTab::as_raw(tab)) else {
        emacs_open_minibuffer(tab, EMACS_MINI_WRITE_FILE, "Write file: ", "");
        return;
    };
    let mut removed = false;
    if editor_watch_disk_changed(EditorTab::as_raw(tab), Some(&mut removed)) {
        let name = name_or_path(tab);
        let prompt = if removed {
            format!("{name} removed on disk; really save the buffer? (y/n) ")
        } else {
            format!("{name} changed on disk; really save the buffer? (y/n) ")
        };
        emacs_prompt(EditorTab::as_raw(tab), &prompt, "", Some(std::rc::Rc::new(emacs_confirm_save_cb)), None);
        return;
    }
    save_now(tab);
    emacs_echo(EditorTab::as_raw(tab), &format!("Wrote {}", String::from_utf8_lossy(&path)));
}

fn reload(tab: &Tab) {
    if let Err(err) = editor_watch_reload_tab(app_static(tab_app(EditorTab::as_raw(tab))), EditorTab::as_raw(tab), true) {
        emacs_echo(EditorTab::as_raw(tab), &err);
    }
}

fn emacs_confirm_revert_cb(tab: *mut EditorTab, text: Option<&str>, _data: Option<&str>) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if answered_yes(text) {
        reload(tab);
    } else {
        emacs_echo(EditorTab::as_raw(tab), "Revert cancelled");
    }
}

fn emacs_revert_buffer(tab: &Tab) {
    if tab_path(EditorTab::as_raw(tab)).is_none() {
        emacs_echo(EditorTab::as_raw(tab), "Buffer does not seem to be associated with any file");
        return;
    }
    let is_buffer = tab_ref(EditorTab::as_raw(tab)).is_some_and(|t| t.is_buffer.get());
    if tab_buffer(EditorTab::as_raw(tab)).is_some_and(|b| b.is_modified()) && !is_buffer {
        let prompt = format!("Revert buffer from file {}? (y/n) ", name_or_path(tab));
        emacs_prompt(EditorTab::as_raw(tab), &prompt, "", Some(std::rc::Rc::new(emacs_confirm_revert_cb)), None);
        return;
    }
    reload(tab);
}

fn align(tab: &Tab, just: gtk::GtkJustification, msg: &str) {
    editor_mode_align_text(EditorTab::as_raw(tab), just, 80);
    emacs_echo(EditorTab::as_raw(tab), msg);
    emacs_close_minibuffer(EditorTab::as_raw(tab));
}

/// M-x: the command typed (lower case, stripped)
fn run_mx(tab: &Tab, text: &str) {
    let lower = text.to_ascii_lowercase();
    let cmd = lower.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')); // g_strstrip()
    let has = |part: &str| cmd.contains(part);
    let app = tab_app(EditorTab::as_raw(tab));
    if cmd == "dunnet" {
        emacs_close_minibuffer(EditorTab::as_raw(tab));
        // SAFETY: the application of a live tab
        unsafe { editor_dunnet_open(app_static(app)) };
    } else if cmd == "org-mode" || cmd == "text-mode" {
        // Major modes: Org-mode, or plain Emacs editing even for a .org file
        let org = cmd.starts_with('o');
        if let Some(t) = tab_ref(EditorTab::as_raw(tab)) {
            t.text_mode.set(!org);
        }
        editor_set_mode(app_static(app), EditorTab::as_raw(tab), if org { EDITOR_MODE_ORGMODE } else { EDITOR_MODE_EMACS });
        orgmode_editor_reset_visibility(EditorTab::as_raw(tab));
        emacs_echo(EditorTab::as_raw(tab), if org { "Org-mode enabled" } else { "Text mode enabled" });
    } else if editor_mx_is_code(cmd.as_bytes()) {
        emacs_close_minibuffer(EditorTab::as_raw(tab));
        editor_mx_run_code(EditorTab::as_raw(tab), cmd.as_bytes());
    } else if has("goto-line") {
        emacs_open_minibuffer(tab, EMACS_MINI_GOTO_LINE, "Goto line: ", "");
    } else if has("query-replace") {
        emacs_open_minibuffer(tab, EMACS_MINI_QUERY_REPLACE_FIND, "Query replace: ", "");
    } else if has("fill-paragraph") {
        editor_mode_format_paragraph(EditorTab::as_raw(tab), 72);
        emacs_echo(EditorTab::as_raw(tab), "Filled paragraph");
        emacs_close_minibuffer(EditorTab::as_raw(tab));
    } else if has("save-buffer") {
        emacs_close_minibuffer(EditorTab::as_raw(tab));
        emacs_save_buffer(tab);
    } else if cmd == "revert-buffer" {
        emacs_close_minibuffer(EditorTab::as_raw(tab));
        emacs_revert_buffer(tab);
    } else if cmd == "auto-revert-mode" {
        let on = get(tab, |s| {
            s.emacs_auto_revert = (s.emacs_auto_revert == FALSE) as Gboolean;
            s.emacs_auto_revert != FALSE
        });
        emacs_close_minibuffer(EditorTab::as_raw(tab));
        emacs_echo(EditorTab::as_raw(tab), if on {
                       "Auto-Revert mode enabled in current buffer"
                   } else {
                       "Auto-Revert mode disabled in current buffer"
                   });
        if on {
            editor_watch_check_tab(app_static(app), EditorTab::as_raw(tab), false);
        }
    } else if has("write-file") {
        emacs_ask_write_file(tab);
    } else if has("set-justification-center") {
        align(tab, gtk::GTK_JUSTIFY_CENTER, "Center justified");
    } else if has("set-justification-left") {
        align(tab, gtk::GTK_JUSTIFY_LEFT, "Left justified");
    } else if has("set-justification-right") {
        align(tab, gtk::GTK_JUSTIFY_RIGHT, "Right justified");
    } else if has("set-justification-full") {
        align(tab, gtk::GTK_JUSTIFY_FILL, "Full justified");
    } else if cmd.starts_with("org-") && orgmode_editor_is_org(EditorTab::as_raw(tab)) != FALSE {
        emacs_close_minibuffer(EditorTab::as_raw(tab));
        let name = crate::glib::cstring(cmd.as_bytes());
        // SAFETY: a live tab, a C string
        if unsafe { orgmode_editor_command(EditorTab::as_raw(tab), name.as_ptr()) } == FALSE {
            emacs_echo(EditorTab::as_raw(tab), &format!("[Undefined command: {cmd}]"));
        }
    } else if has("visual-line-mode") || has("toggle-truncate-lines") {
        let wrap = editor_mode_toggle_wrap(EditorTab::as_raw(tab)) != FALSE;
        emacs_echo(EditorTab::as_raw(tab), if wrap { "Visual-Line mode enabled" } else { "Visual-Line mode disabled" });
        emacs_close_minibuffer(EditorTab::as_raw(tab));
    } else if has("line-numbers") {
        // display-line-numbers-mode
        editor_toggle_line_numbers(app_static(app), EditorTab::as_raw(tab));
        emacs_close_minibuffer(EditorTab::as_raw(tab));
    } else if has("undo") {
        if let Some(b) = tab_buffer(EditorTab::as_raw(tab)) {
            b.undo();
        }
        emacs_echo(EditorTab::as_raw(tab), "Undo!");
        emacs_close_minibuffer(EditorTab::as_raw(tab));
    } else if has("redo") {
        if let Some(b) = tab_buffer(EditorTab::as_raw(tab)) {
            b.redo();
        }
        emacs_echo(EditorTab::as_raw(tab), "Redo!");
        emacs_close_minibuffer(EditorTab::as_raw(tab));
    } else {
        emacs_echo(EditorTab::as_raw(tab), &format!("[Undefined command: {text}]"));
        emacs_close_minibuffer(EditorTab::as_raw(tab));
    }
}

fn on_emacs_mb_entry_activate(tab: &Tab) {
    let text = isearch_query(tab);
    match get(tab, |s| s.emacs_mini_mode) {
        EMACS_MINI_CALLBACK => {
            // Take the callback before closing: it may open another prompt
            let (cb, data) = get(tab, |s| (s.emacs_prompt_cb.take(), s.emacs_prompt_data.take()));
            emacs_close_minibuffer(EditorTab::as_raw(tab));
            if let Some(cb) = cb {
                cb(EditorTab::as_raw(tab), Some(&text), data.as_deref());
            }
        }
        EMACS_MINI_ISEARCH_FWD | EMACS_MINI_ISEARCH_BWD => emacs_isearch_exit(EditorTab::as_raw(tab), TRUE),
        EMACS_MINI_WRITE_FILE => {
            if !text.is_empty() {
                let path = crate::glib::cstring(text.as_bytes());
                // SAFETY: a live tab of the application, a C string
                unsafe { editor_save_tab_as(app_static(tab_app(EditorTab::as_raw(tab))), EditorTab::as_raw(tab), path.as_ptr()) };
            }
            emacs_close_minibuffer(EditorTab::as_raw(tab));
        }
        EMACS_MINI_GOTO_LINE => {
            editor_mode_goto_line(EditorTab::as_raw(tab), crate::glib::atoi(text.as_bytes()));
            emacs_close_minibuffer(EditorTab::as_raw(tab));
        }
        EMACS_MINI_QUERY_REPLACE_FIND => {
            set(tab, |s| s.emacs_qr_find = Some(text.clone()));
            emacs_open_minibuffer(tab, EMACS_MINI_QUERY_REPLACE_REP, "Query replace with: ", "");
        }
        EMACS_MINI_QUERY_REPLACE_REP => {
            let find = get(tab, |s| {
                s.emacs_qr_rep = Some(text.clone());
                s.emacs_qr_find.clone()
            });
            let find = crate::glib::cstring(find.unwrap_or_default().as_bytes());
            let rep = crate::glib::cstring(text.as_bytes());
            // SAFETY: a live tab, C strings
            let count = unsafe { editor_mode_replace(EditorTab::as_raw(tab), find.as_ptr(), rep.as_ptr(), TRUE) };
            emacs_echo(EditorTab::as_raw(tab), &format!("Replaced {count} occurrence(s)"));
            emacs_close_minibuffer(EditorTab::as_raw(tab));
        }
        EMACS_MINI_MX => run_mx(tab, &text),
        _ => emacs_close_minibuffer(EditorTab::as_raw(tab)),
    }
}

fn on_emacs_mb_entry_changed(tab: &Tab) {
    if is_isearch(tab) {
        // A typed character: one search step
        if get(tab, |s| s.emacs_is_setting == FALSE && s.emacs_is_steps.is_some()) {
            let prev = mb_entry(tab).and_then(|e| rust_data::<_, String>(&e, ISEARCH_QUERY_KEY));
            steps_push(tab, prev.map(|p| p.to_string()).unwrap_or_default());
            isearch_query_changed(tab);
        }
        return;
    }
    if get(tab, |s| s.emacs_mini_mode) != EMACS_MINI_NONE {
        if let Some(echo) = mb_echo(tab) {
            echo.set_visible(false); // typing hides the completion list
        }
    }
}

/// Show a hint (completions, "[No match]") beside the minibuffer entry
fn emacs_minibuffer_hint(tab: &Tab, hint: &str) {
    if let Some(echo) = mb_echo(tab) {
        echo.set_text(hint);
        echo.set_visible(true);
    }
}

/// Tab in the minibuffer: complete to the longest common prefix of the
/// candidates and list them when several remain
fn emacs_complete(tab: &Tab) {
    let (all, word) = get(tab, |s| (s.emacs_completions.clone().unwrap_or_default(), s.emacs_complete_word != FALSE));
    if all.is_empty() {
        emacs_minibuffer_hint(tab, "[No completions]");
        return;
    }
    let Some(entry) = mb_entry(tab) else { return };
    let text = entry.text();
    let bytes = text.as_bytes();
    let mut start = 0;
    if word {
        for (i, &c) in bytes.iter().enumerate() {
            if c == b':' || c == b' ' {
                start = i + 1;
            }
        }
    }
    let prefix = &bytes[start..];
    let matches: Vec<&[u8]> = all.iter().map(|c| c.as_bytes()).filter(|c| c.starts_with(prefix)).collect();
    if matches.is_empty() {
        emacs_minibuffer_hint(tab, "[No match]");
        return;
    }
    // Longest common prefix of the matches
    let first = matches[0];
    let mut common = first.len();
    for c in &matches[1..] {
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
        entry.set_text(&String::from_utf8_lossy(&completed));
        entry.set_position(-1);
    }
    if matches.len() == 1 {
        emacs_minibuffer_hint(tab, "[Sole completion]");
    } else {
        let mut list = b"{".to_vec();
        for (i, m) in matches.iter().enumerate().take(30) {
            if i > 0 {
                list.extend_from_slice(b" | ");
            }
            list.extend_from_slice(m);
        }
        if matches.len() > 30 {
            list.extend_from_slice(b" | ...");
        }
        list.push(b'}');
        emacs_minibuffer_hint(tab, &String::from_utf8_lossy(&list));
    }
}

/// End the incremental search: accept leaves the cursor at the match, else
/// back where it started (tab: an editor tab whose Emacs widgets are built)
pub fn emacs_isearch_exit(tab: *mut EditorTab, accept: Gboolean) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if !is_isearch(tab) {
        return;
    }
    let Some(b) = tab_buffer(EditorTab::as_raw(tab)) else { return };
    let q = isearch_query(tab);
    let origin = b.iter_at_offset(is_get(tab).origin);
    if accept != FALSE {
        if !q.is_empty() {
            set(tab, |s| s.emacs_last_search = Some(q.clone()));
        }
        // The mark stays where the search started (C-x C-x / C-u C-SPC)
        let moved = origin != b.iter_at_mark(&b.get_insert());
        if moved {
            set_mark(tab, &origin);
        }
        emacs_close_minibuffer(EditorTab::as_raw(tab));
        emacs_echo(EditorTab::as_raw(tab), if moved { "Mark saved where search started" } else { "" });
    } else {
        b.place_cursor(&origin);
        emacs_close_minibuffer(EditorTab::as_raw(tab));
        if let Some(v) = tab_view(EditorTab::as_raw(tab)) {
            v.scroll_mark_onscreen(&b.get_insert());
        }
        emacs_echo(EditorTab::as_raw(tab), "Quit");
    }
}

fn is_modifier(keyval: c_uint) -> bool {
    (keyval >= key(gdk::GDK_KEY_Shift_L) && keyval <= key(gdk::GDK_KEY_Hyper_R))
    || keyval == key(gdk::GDK_KEY_ISO_Level3_Shift)
}

/// Keys while searching. Editing keys of the entry stay; C-s / C-r repeat,
/// DEL undoes a step, C-w adds a word, RET accepts, C-g cancels, and any
/// other command key ends the search and runs.
fn isearch_key(tab: &Tab, keyval: c_uint, state: c_uint) -> Gboolean {
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    // SAFETY: any key value
    let k = unsafe { gdk::gdk_keyval_to_lower(keyval) };
    if is_modifier(keyval) {
        return FALSE;
    }
    if ctrl && k == key(gdk::GDK_KEY_s) {
        isearch_repeat(tab, true);
        return TRUE;
    }
    if ctrl && k == key(gdk::GDK_KEY_r) {
        isearch_repeat(tab, false);
        return TRUE;
    }
    if ctrl && k == key(gdk::GDK_KEY_w) {
        isearch_yank_word(tab);
        return TRUE;
    }
    if (ctrl && k == key(gdk::GDK_KEY_g)) || keyval == key(gdk::GDK_KEY_Escape) {
        // C-g first drops the part that fails, then cancels
        if is_get(tab).failing && !isearch_query(tab).is_empty() {
            while steps_len(tab) > 0 && is_get(tab).failing {
                isearch_backspace(tab);
            }
            if !is_get(tab).failing {
                return TRUE;
            }
        }
        emacs_isearch_exit(EditorTab::as_raw(tab), FALSE);
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_BackSpace) && !ctrl && !alt {
        isearch_backspace(tab);
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_Return) || keyval == key(gdk::GDK_KEY_KP_Enter) {
        emacs_isearch_exit(EditorTab::as_raw(tab), TRUE);
        return TRUE;
    }
    const MOVES: [(c_int, gtk4::MovementStep, c_int); 8] = [
        (gdk::GDK_KEY_Left, gtk4::MovementStep::VisualPositions, -1),
        (gdk::GDK_KEY_Right, gtk4::MovementStep::VisualPositions, 1),
        (gdk::GDK_KEY_Up, gtk4::MovementStep::DisplayLines, -1),
        (gdk::GDK_KEY_Down, gtk4::MovementStep::DisplayLines, 1),
        (gdk::GDK_KEY_Home, gtk4::MovementStep::DisplayLineEnds, -1),
        (gdk::GDK_KEY_End, gtk4::MovementStep::DisplayLineEnds, 1),
        (gdk::GDK_KEY_Page_Up, gtk4::MovementStep::Pages, -1),
        (gdk::GDK_KEY_Page_Down, gtk4::MovementStep::Pages, 1),
    ];
    let motion = MOVES.iter().any(|m| key(m.0) == keyval)
                 || keyval == key(gdk::GDK_KEY_Tab)
                 || keyval == key(gdk::GDK_KEY_ISO_Left_Tab);
    if ctrl || alt || motion {
        // Leave the search at the match, then run the key in the buffer
        emacs_isearch_exit(EditorTab::as_raw(tab), TRUE);
        if emacs_handle_key(EditorTab::as_raw(tab), keyval, state) == FALSE && motion {
            for (k, step, count) in MOVES {
                if key(k) == keyval {
                    if let Some(v) = tab_view(EditorTab::as_raw(tab)) {
                        v.emit_move_cursor(step, count, false);
                    }
                }
            }
        }
        return TRUE;
    }
    FALSE // a character: the entry inserts it (one search step)
}

/// Keys of the minibuffer entry: Tab completes (GTK would move the focus
/// away), C-g / Escape quit
fn on_emacs_mb_key_press(tab: &Tab, keyval: c_uint, state: c_uint) -> Gboolean {
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    if is_isearch(tab) {
        return isearch_key(tab, keyval, state);
    }
    if keyval == key(gdk::GDK_KEY_Escape) || (ctrl && (keyval == key(gdk::GDK_KEY_g) || keyval == key(gdk::GDK_KEY_G))) {
        emacs_close_minibuffer(EditorTab::as_raw(tab));
        emacs_echo(EditorTab::as_raw(tab), "Quit");
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_Tab) || keyval == key(gdk::GDK_KEY_ISO_Left_Tab) || keyval == key(gdk::GDK_KEY_KP_Tab) {
        if !ctrl && state & gdk::GDK_ALT_MASK == 0 {
            emacs_complete(tab);
        }
        return TRUE;
    }
    FALSE
}

// ---------------------------------------------------------------------------
// The bars
// ---------------------------------------------------------------------------

fn label_with_class(text: &str, class: &str) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    l.add_css_class(class);
    l
}

/// Build the Emacs bars of tab (an editor tab), stored in st, its mode
/// state
pub fn emacs_build_ui(tab: *mut EditorTab, st: &mut EditorModeState) {
    use gtk4::pango::EllipsizeMode;
    crate::gtk_glue::adopt();
    let emacs_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);

    // Modeline
    let modeline = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    modeline.add_css_class("emacs-modeline");

    let status = label_with_class("-U:--- ", "emacs-modeline-status");
    let name = tab_name(tab).map_or("*scratch*".into(), |n| String::from_utf8_lossy(&n).into_owned());
    let bufname = label_with_class(&name, "emacs-modeline-bufname");

    let modes = label_with_class("  (Text Fill)  ", "emacs-modeline-mode");
    modes.set_cursor_from_name(Some("pointer"));
    let ml_click = gtk4::GestureClick::new();
    let weak = tab_share(tab).as_ref().map_or_else(Weak::new, Rc::downgrade);
    let held = weak.clone();
    ml_click.connect_released(move |_, _, _, _| {
        let Some(tab) = held.upgrade() else { return };
        let app = tab.app;
        if !app.is_null() {
            code_problems_show(app_static(app), EditorTab::as_raw(&tab));
        }
    });
    modes.add_controller(ml_click);

    let pos = label_with_class("Top", "emacs-modeline-pos");
    let linecol = label_with_class("L1 C1", "emacs-modeline-pos");
    let vc = label_with_class("", "emacs-modeline-pos");
    vc.set_ellipsize(EllipsizeMode::End);
    modes.set_ellipsize(EllipsizeMode::End);

    let ml_dash = gtk4::Label::new(Some("--------------------------------------------------------------------------------"));
    ml_dash.set_hexpand(true);
    ml_dash.set_xalign(0.0);
    ml_dash.add_css_class("emacs-modeline-pos");

    bufname.set_ellipsize(EllipsizeMode::Middle);
    for l in [&status, &bufname, &pos, &linecol, &vc, &modes] {
        modeline.append(l);
    }
    modeline.append(&bar_clip(ml_dash.upcast_ref()));

    // Minibuffer. No spacing: the typed text follows the prompt as in Emacs
    let minibuffer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    minibuffer.add_css_class("emacs-minibuffer");

    let prompt = label_with_class("", "emacs-minibuffer-prompt");
    prompt.set_visible(false);

    let entry = gtk4::Entry::new();
    entry.add_css_class("emacs-minibuffer-entry");
    entry.add_css_class("flat");
    entry.set_margin_end(8); // before the match count or completions
    entry.set_hexpand(true);
    entry.set_visible(false);

    let echo = gtk4::Label::new(Some("Emacs mode ready"));
    echo.set_ellipsize(EllipsizeMode::End);
    echo.set_xalign(0.0);
    echo.set_hexpand(true);
    echo.add_css_class("emacs-minibuffer-echo");

    let held = weak.clone();
    entry.connect_activate(move |_| {
        if let Some(tab) = held.upgrade() {
            on_emacs_mb_entry_activate(&tab);
        }
    });
    let held = weak.clone();
    entry.connect_changed(move |_| {
        if let Some(tab) = held.upgrade() {
            on_emacs_mb_entry_changed(&tab);
        }
    });
    let mb_keys = gtk4::EventControllerKey::new();
    mb_keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    mb_keys.connect_key_pressed(move |_, keyval, _, state| {
        if weak.upgrade().is_some_and(|tab| on_emacs_mb_key_press(&tab, keyval.into_glib(), state.bits()) != FALSE) {
            gtk4::glib::Propagation::Stop
        } else {
            gtk4::glib::Propagation::Proceed
        }
    });
    entry.add_controller(mb_keys);

    minibuffer.append(&prompt);
    minibuffer.append(&entry);
    minibuffer.append(&echo);
    emacs_box.append(&modeline);
    emacs_box.append(&minibuffer);

    st.emacs_ml_status = Some(status);
    st.emacs_ml_bufname = Some(bufname);
    st.emacs_ml_modes = Some(modes);
    st.emacs_ml_pos = Some(pos);
    st.emacs_ml_linecol = Some(linecol);
    st.emacs_ml_vc = Some(vc);
    st.emacs_modeline = Some(modeline);
    st.emacs_mb_prompt = Some(prompt);
    st.emacs_mb_entry = Some(entry);
    st.emacs_mb_echo = Some(echo);
    st.emacs_minibuffer = Some(minibuffer);
    st.emacs_box = Some(emacs_box);
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

/// Move point; while the mark is active the region between mark and point
/// is the selection, so only the insert mark moves.
fn move_point(tab: &Tab, it: &gtk4::TextIter) {
    let Some(b) = tab_buffer(EditorTab::as_raw(tab)) else { return };
    match get(tab, |s| s.emacs_mark.clone().filter(|_| s.emacs_mark_active != FALSE)) {
        Some(mark) => b.select_range(it, &b.iter_at_mark(&mark)),
        None => b.place_cursor(it),
    }
    if let Some(v) = tab_view(EditorTab::as_raw(tab)) {
        v.scroll_mark_onscreen(&b.get_insert());
    }
}

/// Deactivate the mark and drop the visible region, keeping point.
fn emacs_deactivate_mark(tab: &Tab) {
    set(tab, |s| s.emacs_mark_active = FALSE);
    if let Some(b) = tab_buffer(EditorTab::as_raw(tab)) {
        b.place_cursor(&b.iter_at_mark(&b.get_insert()));
    }
}

/// C-l (recenter-top-bottom): put the cursor line in the middle of the
/// window, then at the top, then at the bottom on repeated presses
fn emacs_recenter(tab: &Tab) {
    let (Some(view), Some(b)) = (tab_view(EditorTab::as_raw(tab)), tab_buffer(EditorTab::as_raw(tab))) else { return };
    let Some(adj) = tab_scroll(EditorTab::as_raw(tab)).map(|s| s.vadjustment()) else { return };
    let (y, h) = view.line_yrange(&b.iter_at_mark(&b.get_insert()));
    let vis = view.visible_rect();
    let top = match get(tab, |s| s.emacs_recenter_step) {
        1 => y,
        2 => y + h - vis.height(),
        _ => y + h / 2 - vis.height() / 2,
    };
    // The adjustment clamps at both ends of the buffer, like Emacs at its start
    adj.set_value(adj.value() + (top - vis.y()) as f64);
    set(tab, |s| s.emacs_recenter_step = (s.emacs_recenter_step + 1) % 3);
}

/// Page down (+1) / up (-1)
fn page(tab: &Tab, dir: f64) {
    if let Some(adj) = tab_scroll(EditorTab::as_raw(tab)).map(|s| s.vadjustment()) {
        adj.set_value(adj.value() + dir * adj.page_size());
    }
}

/// The C-x keys
fn ctrl_x_key(tab: &Tab, keyval: c_uint, state: c_uint, ctrl: bool, alt: bool) -> Gboolean {
    let is_key = |a: c_int, b: c_int| keyval == key(a) || keyval == key(b);
    let app = tab_app(EditorTab::as_raw(tab));
    if ctrl && is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S) && tab_path(EditorTab::as_raw(tab)).is_some() {
        emacs_save_buffer(tab);
        return TRUE;
    } // C-x C-s without a file: asks for one, as C-x C-w
    if ctrl && (is_key(gdk::GDK_KEY_w, gdk::GDK_KEY_W) || is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S)) {
        emacs_ask_write_file(tab);
        return TRUE;
    }
    if is_key(gdk::GDK_KEY_u, gdk::GDK_KEY_U) {
        if let Some(b) = tab_buffer(EditorTab::as_raw(tab)) {
            b.undo();
        }
        emacs_echo(EditorTab::as_raw(tab), "Undo!");
        return TRUE;
    }
    if is_key(gdk::GDK_KEY_h, gdk::GDK_KEY_H) {
        if let Some(b) = tab_buffer(EditorTab::as_raw(tab)) {
            let (s, e) = b.bounds();
            b.select_range(&s, &e);
        }
        emacs_echo(EditorTab::as_raw(tab), "Mark set (buffer)");
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_c, gdk::GDK_KEY_C) {
        editor_close(app_static(app), EditorTab::as_raw(tab));
        return TRUE;
    }
    // Windows: split below / to the right (a second view of the file),
    // delete this one, keep only this one (the other views of the file)
    if !ctrl && !alt && is_key(gdk::GDK_KEY_2, gdk::GDK_KEY_3) {
        emacs_echo(EditorTab::as_raw(tab), "");
        editor_split_tab(app_static(app), EditorTab::as_raw(tab),
            if keyval == key(gdk::GDK_KEY_3) { EDITOR_MOVE_RIGHT } else { EDITOR_MOVE_DOWN });
        return TRUE;
    }
    if !ctrl && !alt && keyval == key(gdk::GDK_KEY_0) {
        editor_close(app_static(app), EditorTab::as_raw(tab));
        return TRUE;
    }
    if !ctrl && !alt && keyval == key(gdk::GDK_KEY_1) {
        emacs_echo(EditorTab::as_raw(tab), "");
        editor_close_other_views(app_static(app), EditorTab::as_raw(tab));
        return TRUE;
    }
    let action = nav_keys::nav_keys_ctrl_x(keyval, state);
    match action {
        nav_keys::PANEL_NEXT => {
            // other-window: the next panel
            app_emit(app_static(app), APP_EVENT_FOCUS_NEXT_PANEL);
            return TRUE;
        }
        nav_keys::TAB_NEXT | nav_keys::TAB_PREV => {
            // next-buffer / previous-buffer: the tabs of the notebook
            emacs_echo(EditorTab::as_raw(tab), "");
            // SAFETY: a live tab
            unsafe { editor_modes_step_tab(EditorTab::as_raw(tab), if action == nav_keys::TAB_NEXT { 1 } else { -1 }) };
            return TRUE;
        }
        nav_keys::QUICK_OPEN => {
            // find-file: a file of the project
            quick_open_show(app_static(app));
            return TRUE;
        }
        _ => {}
    }
    emacs_echo(EditorTab::as_raw(tab), "[C-x command complete]");
    TRUE
}

/// The M-g keys
fn meta_g_key(tab: &Tab, keyval: c_uint) -> Gboolean {
    let is_key = |a: c_int, b: c_int| keyval == key(a) || keyval == key(b);
    let app = tab_app(EditorTab::as_raw(tab));
    if is_key(gdk::GDK_KEY_g, gdk::GDK_KEY_G) {
        emacs_open_minibuffer(tab, EMACS_MINI_GOTO_LINE, "Goto line: ", "");
    } else if is_key(gdk::GDK_KEY_i, gdk::GDK_KEY_I) {
        // imenu: the symbols of the buffer
        code_symbols_show(app_static(app), EditorTab::as_raw(tab), message_fn());
    } else if is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S) {
        code_workspace_symbols_show(app_static(app), EditorTab::as_raw(tab), message_fn());
    } else if is_key(gdk::GDK_KEY_n, gdk::GDK_KEY_N) {
        code_problems_step(app_static(app), EditorTab::as_raw(tab), true, message_fn());
    } else if is_key(gdk::GDK_KEY_p, gdk::GDK_KEY_P) {
        code_problems_step(app_static(app), EditorTab::as_raw(tab), false, message_fn());
    }
    TRUE
}

/// The Emacs keys of the view: TRUE when used (tab: an editor tab whose
/// Emacs widgets are built)
pub fn emacs_handle_key(tab: *mut EditorTab, keyval: c_uint, state: c_uint) -> Gboolean {
    let Some(tab) = tab_share(tab) else { return FALSE };
    let tab = &tab;
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    let shift = state & gdk::GDK_SHIFT_MASK != 0;
    let is_key = |a: c_int, b: c_int| keyval == key(a) || keyval == key(b);
    let app = tab_app(EditorTab::as_raw(tab));
    let (Some(b), Some(view)) = (tab_buffer(EditorTab::as_raw(tab)),
        tab_view(EditorTab::as_raw(tab))) else { return FALSE };
    let insert = || b.iter_at_mark(&b.get_insert());

    // Ctrl / Alt / Shift pressed alone: a prefix (C-x, M-g) waits for the
    // real key (C-x, release Ctrl, then C-s)
    if is_modifier(keyval) {
        return FALSE;
    }

    // Handle Emacs minibuffer cancel / quit
    if ctrl && is_key(gdk::GDK_KEY_g, gdk::GDK_KEY_G) {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_NONE);
        if get(tab, |s| s.emacs_mark_active != FALSE) {
            emacs_deactivate_mark(tab);
        }
        emacs_echo(EditorTab::as_raw(tab), "Quit");
        emacs_close_minibuffer(EditorTab::as_raw(tab));
        return TRUE;
    }

    // 1. Emacs Prefix C-x
    if ctrl && is_key(gdk::GDK_KEY_x, gdk::GDK_KEY_X) {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_CTRL_X);
        emacs_echo(EditorTab::as_raw(tab), "C-x-");
        return TRUE;
    }

    // 2. Emacs Prefix M-g
    if alt && is_key(gdk::GDK_KEY_g, gdk::GDK_KEY_G) {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_META_G);
        emacs_echo(EditorTab::as_raw(tab), "M-g-");
        return TRUE;
    }

    // 2b. Emacs Prefix C-h (help)
    if ctrl && !alt && is_key(gdk::GDK_KEY_h, gdk::GDK_KEY_H) && get(tab, |s| s.emacs_prefix) == EMACS_PREFIX_NONE {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_CTRL_H);
        emacs_echo(EditorTab::as_raw(tab), "C-h-");
        return TRUE;
    }
    if get(tab, |s| s.emacs_prefix) == EMACS_PREFIX_CTRL_H {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_NONE);
        if keyval == key(gdk::GDK_KEY_period) {
            // display-local-help: what the identifier at point is
            code_help_show(app_static(app), EditorTab::as_raw(tab));
        } else {
            emacs_echo(EditorTab::as_raw(tab),
                "C-h: no help command for this key (C-h . describes the symbol at point)");
        }
        return TRUE;
    }

    // Resolve C-x combinations
    if get(tab, |s| s.emacs_prefix) == EMACS_PREFIX_CTRL_X {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_NONE);
        return ctrl_x_key(tab, keyval, state, ctrl, alt);
    }

    // Resolve M-g combinations
    if get(tab, |s| s.emacs_prefix) == EMACS_PREFIX_META_G {
        set(tab, |s| s.emacs_prefix = EMACS_PREFIX_NONE);
        return meta_g_key(tab, keyval);
    }

    // 2c. *dungeon* buffer (M-x dunnet): RET runs the prompt line, C-a
    // stops after the prompt, Backspace/Delete cannot erase earlier output
    if (!alt || !is_key(gdk::GDK_KEY_x, gdk::GDK_KEY_X))
       && editor_dunnet_is_dungeon(EditorTab::as_raw(tab)) != FALSE
       && editor_dunnet_handle_key(EditorTab::as_raw(tab), keyval, state) != FALSE
    {
        return TRUE;
    }

    // 3. Navigation. Plain arrows/Home/End extend the region while the mark
    // is active (GtkTextView would otherwise drop the selection).
    if get(tab, |s| s.emacs_mark_active != FALSE)
       && !ctrl
       && !alt
       && !shift
       && [gdk::GDK_KEY_Left, gdk::GDK_KEY_Right, gdk::GDK_KEY_Up, gdk::GDK_KEY_Down, gdk::GDK_KEY_Home, gdk::GDK_KEY_End]
           .iter()
           .any(|&k| keyval == key(k))
    {
        let mut it = insert();
        match keyval as c_int {
            gdk::GDK_KEY_Left => {
                it.backward_cursor_position();
            }
            gdk::GDK_KEY_Right => {
                it.forward_cursor_position();
            }
            gdk::GDK_KEY_Up => {
                it.backward_line();
            }
            gdk::GDK_KEY_Down => {
                it.forward_line();
            }
            gdk::GDK_KEY_Home => it.set_line_offset(0),
            _ => {
                if !it.ends_line() {
                    it.forward_to_line_end();
                }
            }
        }
        move_point(tab, &it);
        return TRUE;
    }
    // Moves of point: C-f C-b C-n C-p M-f M-b C-a C-e
    let mv: Option<fn(&mut gtk4::TextIter)> = if ctrl && is_key(gdk::GDK_KEY_f, gdk::GDK_KEY_F) {
        Some(|it| {
            it.forward_cursor_position();
        })
    } else if ctrl && is_key(gdk::GDK_KEY_b, gdk::GDK_KEY_B) {
        Some(|it| {
            it.backward_cursor_position();
        })
    } else if ctrl && is_key(gdk::GDK_KEY_n, gdk::GDK_KEY_N) {
        Some(|it| {
            it.forward_line();
        })
    } else if ctrl && is_key(gdk::GDK_KEY_p, gdk::GDK_KEY_P) {
        Some(|it| {
            it.backward_line();
        })
    } else if alt && is_key(gdk::GDK_KEY_f, gdk::GDK_KEY_F) {
        Some(|it| {
            it.forward_word_end();
        })
    } else if alt && is_key(gdk::GDK_KEY_b, gdk::GDK_KEY_B) {
        Some(|it| {
            it.backward_word_start();
        })
    } else if ctrl && is_key(gdk::GDK_KEY_a, gdk::GDK_KEY_A) {
        Some(|it| it.set_line_offset(0))
    } else if ctrl && is_key(gdk::GDK_KEY_e, gdk::GDK_KEY_E) {
        Some(|it| {
            if !it.ends_line() {
                it.forward_to_line_end();
            }
        })
    } else {
        None
    };
    if let Some(mv) = mv {
        let mut it = insert();
        mv(&mut it);
        move_point(tab, &it);
        return TRUE;
    }
    // xref: M-. definition (C-u M-. declaration), M-, back, C-M-, forward
    if alt && keyval == key(gdk::GDK_KEY_period) {
        code_nav_goto_definition(app_static(app), EditorTab::as_raw(tab), get(tab, |s| s.emacs_universal_arg != 0), message_fn());
        return TRUE;
    }
    if alt && keyval == key(gdk::GDK_KEY_question) {
        // xref-find-references
        code_refs_find(app_static(app), EditorTab::as_raw(tab), message_fn());
        return TRUE;
    }
    if (alt && !ctrl && keyval == key(gdk::GDK_KEY_slash)) || (alt && ctrl && is_key(gdk::GDK_KEY_i, gdk::GDK_KEY_I)) {
        // completion-at-point (C-M-i) / dabbrev-expand (M-/)
        code_complete_trigger(app_static(app), EditorTab::as_raw(tab));
        return TRUE;
    }
    if alt && keyval == key(gdk::GDK_KEY_comma) {
        if ctrl {
            code_nav_forward(app_static(app), EditorTab::as_raw(tab), message_fn());
        } else {
            code_nav_back(app_static(app), EditorTab::as_raw(tab), message_fn());
        }
        return TRUE;
    }
    if alt && keyval == key(gdk::GDK_KEY_less) {
        move_point(tab, &b.start_iter());
        return TRUE;
    }
    if alt && keyval == key(gdk::GDK_KEY_greater) {
        move_point(tab, &b.end_iter());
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
        emacs_recenter(tab);
        return TRUE;
    }

    // 4. Edit & Selection: Mark, Cut, Copy, Paste, Delete
    if ctrl && is_key(gdk::GDK_KEY_space, gdk::GDK_KEY_at) {
        // C-SPC right after C-SPC toggles the mark without moving it
        if get(tab, |s| s.emacs_last_set_mark != FALSE && s.emacs_mark.is_some()) {
            if get(tab, |s| s.emacs_mark_active != FALSE) {
                emacs_deactivate_mark(tab);
                emacs_echo(EditorTab::as_raw(tab), "Mark deactivated");
            } else {
                set(tab, |s| s.emacs_mark_active = TRUE);
                move_point(tab, &insert());
                emacs_echo(EditorTab::as_raw(tab), "Mark activated");
            }
            return TRUE;
        }
        set(tab, |s| s.emacs_last_set_mark = TRUE);
        let it = insert();
        set_mark(tab, &it);
        set(tab, |s| s.emacs_mark_active = TRUE);
        move_point(tab, &it);
        emacs_echo(EditorTab::as_raw(tab), "Mark set");
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_w, gdk::GDK_KEY_W) {
        // Cut (Kill-region)
        b.cut_clipboard(&view.clipboard(), true);
        set(tab, |s| s.emacs_mark_active = FALSE);
        emacs_echo(EditorTab::as_raw(tab), "Kill region");
        return TRUE;
    }
    if alt && is_key(gdk::GDK_KEY_w, gdk::GDK_KEY_W) {
        // Copy (Kill-ring-save)
        b.copy_clipboard(&view.clipboard());
        emacs_deactivate_mark(tab);
        emacs_echo(EditorTab::as_raw(tab), "Kill ring save");
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_y, gdk::GDK_KEY_Y) {
        // Paste (Yank) at point, not over the region
        if get(tab, |s| s.emacs_mark_active != FALSE) {
            emacs_deactivate_mark(tab);
        }
        b.paste_clipboard(&view.clipboard(), None, true);
        emacs_echo(EditorTab::as_raw(tab), "Yank");
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_k, gdk::GDK_KEY_K) {
        // Kill line
        let mut start = insert();
        let mut end = start;
        if end.ends_line() {
            end.forward_char();
        } else {
            end.forward_to_line_end();
        }
        view.clipboard().set_text(&b.text(&start, &end, true));
        b.delete(&mut start, &mut end);
        return TRUE;
    }
    if ctrl && is_key(gdk::GDK_KEY_d, gdk::GDK_KEY_D) {
        // Delete char
        let mut start = insert();
        let mut end = start;
        if !end.is_end() {
            end.forward_cursor_position();
            b.delete(&mut start, &mut end);
        }
        return TRUE;
    }
    if alt && is_key(gdk::GDK_KEY_d, gdk::GDK_KEY_D) {
        // Kill word forward
        let mut start = insert();
        let mut end = start;
        end.forward_word_end();
        b.delete(&mut start, &mut end);
        return TRUE;
    }
    if alt && is_key(gdk::GDK_KEY_BackSpace, gdk::GDK_KEY_Delete) {
        // Backward kill word
        let mut end = insert();
        let mut start = end;
        start.backward_word_start();
        b.delete(&mut start, &mut end);
        return TRUE;
    }

    // 5. Undo & Redo
    if ctrl && is_key(gdk::GDK_KEY_slash, gdk::GDK_KEY_underscore) {
        b.undo();
        emacs_echo(EditorTab::as_raw(tab), "Undo!");
        return TRUE;
    }
    if (ctrl && shift && keyval == key(gdk::GDK_KEY_underscore)) || (alt && keyval == key(gdk::GDK_KEY_underscore)) {
        b.redo();
        emacs_echo(EditorTab::as_raw(tab), "Redo!");
        return TRUE;
    }

    // 6. Find & Replace (I-search / Query Replace)
    if ctrl && (is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S) || is_key(gdk::GDK_KEY_r, gdk::GDK_KEY_R)) {
        let fwd = is_key(gdk::GDK_KEY_s, gdk::GDK_KEY_S);
        emacs_open_minibuffer(tab,
                              if fwd { EMACS_MINI_ISEARCH_FWD } else { EMACS_MINI_ISEARCH_BWD },
                              if fwd { "I-search: " } else { "I-search backward: " }, "");
        isearch_start(tab, fwd);
        return TRUE;
    }
    if alt && (keyval == key(gdk::GDK_KEY_percent) || (shift && keyval == key(gdk::GDK_KEY_5))) {
        emacs_open_minibuffer(tab, EMACS_MINI_QUERY_REPLACE_FIND, "Query replace: ", "");
        return TRUE;
    }

    // 7. Format Text
    if alt && is_key(gdk::GDK_KEY_q, gdk::GDK_KEY_Q) {
        editor_mode_format_paragraph(EditorTab::as_raw(tab), 72);
        emacs_echo(EditorTab::as_raw(tab), "fill-paragraph (72 cols)");
        return TRUE;
    }
    if alt && is_key(gdk::GDK_KEY_u, gdk::GDK_KEY_U) {
        editor_mode_change_case(EditorTab::as_raw(tab), CASE_UPPER);
        return TRUE;
    }
    if alt && is_key(gdk::GDK_KEY_l, gdk::GDK_KEY_L) {
        editor_mode_change_case(EditorTab::as_raw(tab), CASE_LOWER);
        return TRUE;
    }
    if alt && is_key(gdk::GDK_KEY_c, gdk::GDK_KEY_C) {
        editor_mode_change_case(EditorTab::as_raw(tab), CASE_CAPITALIZE);
        return TRUE;
    }

    // 8. M-x Command Prompt
    if alt && is_key(gdk::GDK_KEY_x, gdk::GDK_KEY_X) {
        emacs_open_minibuffer(tab, EMACS_MINI_MX, "M-x ", "");
        return TRUE;
    }

    FALSE
}
