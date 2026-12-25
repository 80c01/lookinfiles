//! The editor modes' common part (editor/editor_modes.rs,
//! editor_modes_private.rs): the bars' CSS, a tab's mode state set up and
//! freed, the mode applied, the status bars of the three modes, the
//! operations they share (align, fill, case, indent, find, replace, go to
//! line, wrap), save as, the text written to the file, the file watch's
//! hooks and the keys dispatched to the mode of the tab.

#![forbid(unsafe_code)]

use crate::code::code_complete::{code_complete_attach, code_complete_handle_key};
use crate::code::code_help::{code_help_attach, code_help_on_key};
use crate::code::code_intel::{code_intel_attach, code_intel_detach};
use crate::code::code_nav::{code_nav_goto_definition, code_nav_is_code};
use crate::core::app_events::{app_emit, notice, APP_EVENT_FILES_CHANGED, APP_EVENT_STATUS_CHANGED};
use crate::core::app_paths::app_is_note;
use crate::core::app_types::Tab;
use crate::core::app_types::{App, EditorMode};
use crate::core::remote_path;
use crate::core::text_encoding;
use crate::debug::debug_session::debug_handle_key;
use crate::editor::editor_block_cursor::{emacs_block_cursor_free, emacs_block_cursor_set};
use crate::editor::editor_defs::{
    app_base_dir, app_tabs, app_window, tab_buffer, tab_container, tab_name, tab_path, tab_unsaved, tab_view,
};
use crate::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use crate::editor::editor_emacs::{
    emacs_build_ui, emacs_claims_key, emacs_close_minibuffer, emacs_echo, emacs_handle_key,
};
use crate::editor::editor_emacs_base::{argument_end, argument_goes_on, argument_start};
use crate::editor::editor_emacs_macro::macro_record;
use crate::editor::editor_expand::{editor_expand_claims_key, editor_expand_handle_key};
use crate::editor::editor_fold::{editor_fold_claims_key, editor_fold_handle_key};
use crate::editor::editor_info::{
    editor_info_clear_diag_classes, editor_info_forget, editor_info_get, editor_info_update_line_diag, EditorInfo,
};
use crate::editor::editor_latex::{editor_latex_attach, editor_latex_detach, editor_latex_handle_key};
use crate::editor::editor_modes_private::{
    mode_state, mode_state_new, mode_state_put, mode_state_take, tab_keep_handler, with_state, EditorModeState,
    EMACS_MINI_NONE, EMACS_PREFIX_NONE, ORG_PREFIX_NONE,
};
use crate::editor::editor_notepad::{notepad_build_ui, notepad_handle_key, notepad_reset};
use crate::editor::editor_org::{
    orgmode_editor_claims_key, orgmode_editor_handle_key, orgmode_editor_init, orgmode_editor_is_org,
};
use crate::editor::editor_vim::{
    vim_activate, vim_autoread_enabled, vim_build_ui, vim_cancel_pending, vim_claims_key, vim_cursor, vim_deactivate,
    vim_echo, vim_echo_error, vim_fixeol_enabled, vim_free, vim_handle_key, vim_is_inserting,
};
use crate::editor::editor_watch::{
    editor_watch_retarget, editor_watch_set_hooks, editor_watch_sync_view, EditorWatchHooks,
};
use crate::editor::file_save::file_save_text;
use crate::explorer::nav_keys::{nav_keys_lookup, NOTEPAD, PREFIX_NONE, TAB_NEXT, TAB_PREV, VIM};
use crate::gettext::{ntr, tr};
use crate::glib::{
    basename, build_filename, dirname, path_is_absolute, printf, printf_strs, printf_u, unichar_isalnum,
    unichar_isalpha, unichar_islower, unichar_isupper, unichar_tolower, unichar_toupper, until_nul, Arg, Gboolean,
    FALSE, TRUE,
};
use crate::theme::fonts::fonts_zoom_percent;
use crate::theme::icons::file_type_image_update;
use crate::theme::text_style::{buffer_language, view_monospace};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::diff_gutter;
use crate::widgets::focus_route;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{Justification, Label, TextBuffer, TextIter, WrapMode};
use std::ffi::{c_int, c_uint, CStr};
use std::rc::Rc;

// Case changes (editor_modes.rs)
pub use crate::editor::editor_defs::{CASE_CAPITALIZE, CASE_LOWER, CASE_TOGGLE, CASE_UPPER};

fn is_emacs_like(mode: EditorMode) -> bool {
    mode == EDITOR_MODE_EMACS || mode == EDITOR_MODE_ORGMODE
}

/// A C string of bytes (without NUL in them)
fn cstring(b: Vec<u8>) -> std::ffi::CString {
    std::ffi::CString::new(b).unwrap_or_default()
}

static CSS_LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// CSS for visual clones (GTK initialized)
pub fn editor_modes_load_css() {
    if CSS_LOADED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }

    // The three modes share one bar look (the app's status bar colours and
    // sizes); each keeps its own content: monospace Emacs mode line and Vim
    // status line with a mode badge, Notepad status bar in the UI font.
    const CSS_DATA: &CStr = c".emacs-modeline, .vim-statusline, .notepad-statusbar {
  background: @bg_bar;
  color: @fg;
  border-top: 1px solid @border;
  font-size: @size_bar;
  padding: 2px 8px;
  min-height: 22px;
}
.emacs-modeline, .vim-statusline, .emacs-minibuffer, .vim-commandline {
  font-family: @font_code;
}
.emacs-minibuffer, .vim-commandline {
  background: @bg_view;
  color: @fg_text;
  font-size: @size_code;
  padding: 2px 8px;
  min-height: 24px;
}
.emacs-modeline-status {
  color: @accent_fg;
  font-weight: bold;
}
.emacs-modeline-bufname {
  font-weight: bold;
  color: @fg_strong;
}
.emacs-modeline-mode {
  color: @syn_variable;
}
.emacs-modeline-pos {
  color: @fg;
}
.emacs-minibuffer-prompt {
  font-weight: bold;
  color: @accent_fg;
}
.emacs-minibuffer-entry, .vim-commandline-entry {
  color: @fg_text;
}
.emacs-minibuffer-echo {
  color: @fg;
}
.vim-mode-badge, .vim-ruler-badge {
  font-weight: bold;
  padding: 1px 6px;
  border-radius: 3px;
  color: @badge_fg;
}
.vim-mode-badge { margin-right: 6px; }
.vim-ruler-badge { margin-left: 6px; }
.vim-mode-normal { background: @badge_blue; }
.vim-mode-insert { background: @badge_green; }
.vim-mode-visual { background: @badge_orange; }
.vim-mode-command { background: @accent; }
.vim-mode-replace { background: @badge_red; }
.vim-statusline-inactive .vim-mode-badge, .vim-statusline-inactive .vim-ruler-badge {
  background: @fg_faint;
}
.vim-showcmd {
  color: @fg_muted;
  margin-right: 12px;
}
.vim-message-error {
  color: @error;
}
.editor-diag-error { color: @error; }
.editor-diag-warning { color: @warning; }
.editor-diag-info { color: @link; }
.vim-commandline-prompt {
  font-weight: bold;
  color: @fg_strong;
}
.notepad-statusbar {
  color: @fg_muted;
  font-family: @font_ui;
  padding: 3px 12px;
}
.notepad-bar {
  background: @bg_bar;
  color: @fg;
  border-top: 1px solid @border;
  border-bottom: 1px solid @border;
  padding: 4px 8px;
}
";
    // (The C's section comments, "--- Emacs ---" and the others, were C
    // comments between the literals: not in the CSS)
    theme_add_css_str(CSS_DATA);
}

// Mode bars must never impose a minimum width on the editor tab: a label
// wider than the panel makes GTK lay the tab out wider than the visible
// area, which pushes the minimap out of the window.

/// Wrap filler content (e.g. Emacs modeline dashes) so it is clipped
/// instead of requesting its full width
pub fn bar_clip(child: &gtk4::Widget) -> gtk4::ScrolledWindow {
    let clip = gtk4::ScrolledWindow::new();
    clip.set_policy(gtk4::PolicyType::External, gtk4::PolicyType::Never);
    clip.set_propagate_natural_height(true);
    clip.set_hexpand(child.hexpands());
    clip.set_can_target(false);
    clip.set_child(Some(child));
    clip
}

fn init_buffer_tags(buffer: &TextBuffer) {
    if buffer.tag_table().lookup("align-left").is_none() {
        for (name, just) in [
            ("align-left", Justification::Left),
            ("align-center", Justification::Center),
            ("align-right", Justification::Right),
            ("align-fill", Justification::Fill),
        ] {
            buffer.create_tag(Some(name), &[("justification", &just)]);
        }
    }
}

// ---------------------------------------------------------------------------
// Status Reporting & Helpers

/// The cursor of tab (the passive view's, the Vim cursor, else the insert mark)
fn cursor_iter(tab: &Tab, buffer: &TextBuffer) -> TextIter {
    if tab.view_passive.get() {
        // Another view of the split file has the buffer's cursor
        if let Some(mark) = tab.view_insert.get() {
            return buffer.iter_at_mark(&mark);
        }
    }
    if tab.mode.get() == EDITOR_MODE_VIM {
        if let Some(it) = vim_cursor(tab) {
            return it; // not the selection end in visual mode
        }
    }
    buffer.iter_at_mark(&buffer.get_insert())
}

/// (line, column, percent, total lines) of the cursor
fn get_cursor_position(tab: &Tab) -> (c_int, c_int, c_int, c_int) {
    let Some(buffer) = tab_buffer(tab) else { return (1, 1, 0, 1) };
    let it = cursor_iter(tab, &buffer);
    let line = it.line() + 1;
    let col = it.line_offset() + 1;
    let total_lines = buffer.line_count().max(1);
    let percent = ((line * 100) / total_lines).min(100);
    (line, col, percent, total_lines)
}

/// A letter, a digit or '_' (GLib's classes)
fn is_word_char(c: char) -> bool {
    c == '_' || unichar_isalnum(c as u32)
}

/// The identifier under the cursor
fn cursor_word(tab: &Tab) -> Option<String> {
    let buffer = tab_buffer(tab)?;
    let mut start = cursor_iter(tab, &buffer);
    let mut end = start;
    while !start.starts_line() {
        let mut prev = start;
        prev.backward_char();
        if !is_word_char(prev.char()) {
            break;
        }
        start = prev;
    }
    while !end.ends_line() {
        if !is_word_char(end.char()) {
            break;
        }
        end.forward_char();
    }
    (start != end).then(|| buffer.text(&start, &end, false).to_string())
}

// ---------------------------------------------------------------------------
// Save As & File Writing

/// The file a name typed for tab is: a path of the remote machine, an
/// absolute path, else one beside the tab's file (the current folder's for
/// a tab without a file). None: a remote path outside the mounted folder
fn save_target(app: App, tab: &Tab, name: &[u8]) -> Option<Vec<u8>> {
    if let Some(remote) = remote_path::parse(app, name) {
        return remote;
    }
    if path_is_absolute(name) {
        return Some(name.to_vec());
    }
    let base = tab_path(tab).filter(|p| !p.is_empty()).or_else(|| app_base_dir(app)).unwrap_or_default();
    Some(build_filename(&dirname(&base), name))
}

/// Save tab as new_path, the file it edits from now on; the bar of its mode
/// says how it went
pub fn editor_save_tab_as(app: App, tab: &Tab, new_path: &[u8]) -> bool {
    let new_path = until_nul(new_path);
    if new_path.is_empty() {
        return false;
    }
    let Some(full_path) = save_target(app, tab, new_path) else {
        // "server:/etc/x" outside the mounted folder
        mode_message(tab, &tr("Only the folder opened on the remote machine can be used."));
        return false;
    };

    if let Err(e) = file_save_text(&full_path, &editor_tab_file_text(tab)) {
        let shown = remote_path::display(app, &full_path);
        message_bytes(tab, &printf_strs(c"Cannot save to %s: %s", &[&shown, e.message().as_bytes()]));
        return false;
    }

    let name = basename(&full_path);
    tab.path.set(Some(&full_path));
    tab.name.set(Some(name));
    // A note saved elsewhere is one no more
    tab.is_buffer.set(app_is_note(&full_path));
    if let Some(view) = tab_view(tab) {
        diff_gutter::set_file(&view, Some(&full_path));
    }
    let buffer = tab_buffer(tab);
    if let Some(b) = &buffer {
        b.set_modified(false);
    }
    editor_watch_retarget(tab);

    editor_tab_label_update(tab);
    app_emit(app, APP_EVENT_FILES_CHANGED);
    app_emit(app, APP_EVENT_STATUS_CHANGED);

    let (line_count, char_count) = buffer.map_or((0, 0), |b| (b.line_count(), b.end_iter().offset()));

    editor_modes_update_status(tab);
    if is_emacs_like(tab.mode.get()) {
        emacs_echo(tab, &text_of(&[b"Wrote ", remote_path::display(app, &full_path).as_slice()].concat()));
    } else if tab.mode.get() == EDITOR_MODE_VIM {
        vim_echo(tab, &format!("\"{}\" {line_count}L, {char_count}B written", text_of(name)));
    } else {
        message_bytes(tab, &printf_strs(&tr("Saved to %s"), &[name]));
    }
    true
}

// ---------------------------------------------------------------------------
// Operations: Alignment, Formatting, Case, Indent, Search/Replace

/// The selection, else the cursor (both bounds there); true with a selection
fn selection_or_cursor(buffer: &TextBuffer) -> (TextIter, TextIter, bool) {
    match buffer.selection_bounds() {
        Some((a, b)) => (a, b, true),
        None => {
            let it = buffer.iter_at_mark(&buffer.get_insert());
            (it, it, false)
        }
    }
}

/// g_strstrip(): without the ASCII white space at both ends
fn stripped(s: &str) -> &str {
    s.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r'))
}

/// The iterator at the start of line (the end past the last line)
fn line_iter(buffer: &TextBuffer, line: c_int) -> TextIter {
    buffer.iter_at_line(line).unwrap_or_else(|| buffer.end_iter())
}

pub fn editor_mode_align_text(tab: &Tab, just: gtk::GtkJustification, target_width: c_int) {
    let Some(buffer) = tab_buffer(tab) else { return };
    init_buffer_tags(&buffer);

    let (mut start, mut end, has_sel) = selection_or_cursor(&buffer);
    start.set_line_offset(0);
    if !has_sel {
        end = start;
        end.forward_to_line_end();
    } else if !end.ends_line() {
        end.forward_to_line_end();
    }

    // Remove previous alignment tags
    for name in ["align-left", "align-center", "align-right", "align-fill"] {
        buffer.remove_tag_by_name(name, &start, &end);
    }

    let tag_name = if just == gtk::GTK_JUSTIFY_CENTER {
        "align-center"
    } else if just == gtk::GTK_JUSTIFY_RIGHT {
        "align-right"
    } else if just == gtk::GTK_JUSTIFY_FILL {
        "align-fill"
    } else {
        "align-left"
    };
    buffer.apply_tag_by_name(tag_name, &start, &end);

    // Text-level formatting for center & right alignment
    if target_width > 0
        && (just == gtk::GTK_JUSTIFY_CENTER || just == gtk::GTK_JUSTIFY_RIGHT || just == gtk::GTK_JUSTIFY_LEFT)
    {
        buffer.begin_user_action();
        for l in start.line()..=end.line() {
            let mut l_start = line_iter(&buffer, l);
            let mut l_end = l_start;
            l_end.forward_to_line_end();

            let raw = buffer.text(&l_start, &l_end, false);
            let text = stripped(&raw);
            let len = text.chars().count() as c_int;
            if len > 0 {
                let pad = if just == gtk::GTK_JUSTIFY_CENTER {
                    if target_width > len {
                        (target_width - len) / 2
                    } else {
                        0
                    }
                } else if just == gtk::GTK_JUSTIFY_RIGHT {
                    if target_width > len {
                        target_width - len
                    } else {
                        0
                    }
                } else {
                    0
                };
                let line_buf = format!("{}{text}", " ".repeat(pad as usize));
                buffer.delete(&mut l_start, &mut l_end);
                buffer.insert(&mut l_start, &line_buf);
            }
        }
        buffer.end_user_action();
    }
}

/// A character through one of GLib's case functions
fn g_case(c: char, f: fn(u32) -> u32) -> char {
    char::from_u32(f(c as u32)).unwrap_or(c)
}

pub fn editor_mode_change_case(tab: &Tab, mode: c_int) {
    let Some(buffer) = tab_buffer(tab) else { return };

    let (mut start, mut end, has_sel) = selection_or_cursor(&buffer);
    if !has_sel {
        end.forward_word_end();
    }

    let text = buffer.text(&start, &end, true);
    if text.is_empty() {
        return;
    }

    let mut out = String::new();
    let mut first_word = true;
    for c in text.chars() {
        let mut c = c;
        if mode == CASE_LOWER {
            c = g_case(c, unichar_tolower);
        } else if mode == CASE_UPPER {
            c = g_case(c, unichar_toupper);
        } else if mode == CASE_TOGGLE {
            if unichar_islower(c as u32) {
                c = g_case(c, unichar_toupper);
            } else if unichar_isupper(c as u32) {
                c = g_case(c, unichar_tolower);
            }
        } else if mode == CASE_CAPITALIZE {
            if unichar_isalpha(c as u32) {
                c = if first_word { g_case(c, unichar_toupper) } else { g_case(c, unichar_tolower) };
                first_word = false;
            } else {
                first_word = true;
            }
        }
        out.push(c);
    }

    buffer.begin_user_action();
    buffer.delete(&mut start, &mut end);
    buffer.insert(&mut start, &out);
    buffer.end_user_action();
}

pub fn editor_mode_indent_selection(tab: &Tab, unindent: Gboolean) {
    let Some(buffer) = tab_buffer(tab) else { return };

    let (start, end, _) = selection_or_cursor(&buffer);
    let mut s_line = start.line();
    let mut e_line = end.line();
    if e_line < s_line {
        std::mem::swap(&mut s_line, &mut e_line);
    }

    buffer.begin_user_action();
    for l in s_line..=e_line {
        let mut it = line_iter(&buffer, l);
        if unindent != FALSE {
            let mut cut_end = it;
            let mut count = 0;
            while count < 4 && !cut_end.ends_line() {
                let c = cut_end.char();
                if c == ' ' {
                    cut_end.forward_char();
                    count += 1;
                } else if c == '\t' {
                    cut_end.forward_char();
                    break;
                } else {
                    break;
                }
            }
            if count > 0 || it != cut_end {
                buffer.delete(&mut it, &mut cut_end);
            }
        } else {
            buffer.insert(&mut it, "    ");
        }
    }
    buffer.end_user_action();
}

/// Select the match and scroll to it
fn show_match(tab: &Tab, buffer: &TextBuffer, ms: &TextIter, me: &TextIter) {
    buffer.select_range(ms, me);
    if let Some(view) = tab_view(tab) {
        let mut at = *ms;
        view.scroll_to_iter(&mut at, 0.1, true, 0.0, 0.5);
    }
}

/// Find query from the cursor (forward or backward), wrapping around when
/// wrap; the match selected
pub fn mode_find_next(tab: &Tab, query: &str, forward: bool, wrap: bool) -> bool {
    let Some(buffer) = tab_buffer(tab) else { return false };
    if query.is_empty() {
        return false;
    }
    let sel = buffer.selection_bounds();
    let flags = gtk4::TextSearchFlags::TEXT_ONLY;
    let insert = || buffer.iter_at_mark(&buffer.get_insert());

    let found = if forward {
        let cursor = sel.as_ref().map_or_else(insert, |(_, e)| *e);
        cursor.forward_search(query, flags, None).or_else(|| {
            if wrap {
                buffer.start_iter().forward_search(query, flags, Some(&cursor))
            } else {
                None
            }
        })
    } else {
        let cursor = sel.as_ref().map_or_else(insert, |(s, _)| *s);
        cursor.backward_search(query, flags, None).or_else(|| {
            if wrap {
                buffer.end_iter().backward_search(query, flags, Some(&cursor))
            } else {
                None
            }
        })
    };
    match found {
        Some((ms, me)) => {
            show_match(tab, &buffer, &ms, &me);
            true
        }
        None => false,
    }
}

/// Replace the text from a to b with replacement, as one user action
fn replace_range(buffer: &TextBuffer, a: &mut TextIter, b: &mut TextIter, replacement: &str) {
    buffer.begin_user_action();
    buffer.delete(a, b);
    buffer.insert(a, replacement);
    buffer.end_user_action();
}

/// Replace the match selected (else the next one) and select the one after,
/// or every match; how many were replaced
pub fn editor_mode_replace(tab: &Tab, query: &str, replacement: &str, replace_all: bool) -> c_int {
    let Some(buffer) = tab_buffer(tab).filter(|_| !query.is_empty()) else { return 0 };

    if !replace_all {
        if let Some((mut a, mut b)) = buffer.selection_bounds() {
            if buffer.text(&a, &b, false) == query {
                replace_range(&buffer, &mut a, &mut b, replacement);
                mode_find_next(tab, query, true, true);
                return 1;
            }
        }
        if mode_find_next(tab, query, true, true) {
            if let Some((mut a, mut b)) = buffer.selection_bounds() {
                replace_range(&buffer, &mut a, &mut b, replacement);
                mode_find_next(tab, query, true, true);
                return 1;
            }
        }
        return 0;
    }

    // Replace all occurrences
    let mut count = 0;
    buffer.begin_user_action();
    let mut it = buffer.start_iter();
    while let Some((mut m_start, mut m_end)) = it.forward_search(query, gtk4::TextSearchFlags::TEXT_ONLY, None) {
        buffer.delete(&mut m_start, &mut m_end);
        buffer.insert(&mut m_start, replacement);
        count += 1;
        it = m_start;
        if it.is_end() {
            break;
        }
    }
    buffer.end_user_action();
    count
}

pub fn editor_mode_goto_line(tab: &Tab, line: c_int) {
    let Some(buffer) = tab_buffer(tab) else { return };
    let total = buffer.line_count();
    let line = line.max(1).min(total);
    let mut it = line_iter(&buffer, line - 1);
    buffer.place_cursor(&it);
    if let Some(view) = tab_view(tab) {
        view.scroll_to_iter(&mut it, 0.2, true, 0.0, 0.5);
    }
    editor_modes_update_status(tab);
}

pub fn editor_mode_get_wrap(tab: &Tab) -> Gboolean {
    tab_view(tab).is_some_and(|v| v.wrap_mode() != WrapMode::None) as Gboolean
}

pub fn editor_mode_toggle_wrap(tab: &Tab) -> Gboolean {
    let Some(view) = tab_view(tab) else { return FALSE };
    let wrap = view.wrap_mode() == WrapMode::None;
    view.set_wrap_mode(if wrap { WrapMode::WordChar } else { WrapMode::None });
    wrap as Gboolean
}

// ---------------------------------------------------------------------------
// The status bars

// Line ending in each mode's words: Notepad's, Emacs' mnemonic, Vim's 'fileformat'
const EOL_NOTEPAD: usize = 0;
const EOL_EMACS: usize = 1;
const EOL_VIM: usize = 2;

/// The line ending's name in style's words (a static or translated string)
fn eol_label(tab: &Tab, style: usize) -> std::ffi::CString {
    const NAMES: [[&str; 3]; 3] =
        [["Unix (LF)", "Windows (CRLF)", "Mac (CR)"], [":", "\\", "/"], ["unix", "dos", "mac"]];
    let le = tab.line_ending.get();
    let kind = if le == Some(c"Windows (CRLF)") {
        1
    } else if le == Some(c"Mac (CR)") {
        2
    } else {
        0
    };
    if style == EOL_NOTEPAD {
        match kind {
            1 => tr("Windows (CRLF)"),
            2 => tr("Mac (CR)"),
            _ => tr("Unix (LF)"),
        }
    } else {
        cstring(NAMES[style][kind].as_bytes().to_vec())
    }
}

/// Text of bytes (a file name may not be UTF-8)
fn text_of(b: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(b)
}

fn set_text(label: &Option<Label>, text: &[u8]) {
    if let Some(label) = label {
        label.set_text(&text_of(text));
    }
}

/// Notepad: "⎇ main   src/main.c •" on the left, "Ln 3, Col 7 | 100% | C |
/// Unix (LF) | UTF-8 | clangd: 1 error" on the right
fn notepad_update_status(tab: &Tab, info: &EditorInfo, line: c_int, col: c_int, modified: bool) {
    let Some((file_label, info_label)) =
        with_state(tab, |s| (s.np_file_label.clone(), s.np_info_label.clone())).filter(|l| l.1.is_some())
    else {
        return;
    };
    let mut file: Vec<u8> = Vec::new();
    if let Some(branch) = &info.branch {
        file.extend_from_slice("⎇ ".as_bytes());
        file.extend_from_slice(branch);
        file.extend_from_slice(b"   ");
    }
    file.extend_from_slice(info.relpath.as_deref().unwrap_or_default());
    if modified {
        file.extend_from_slice(" •".as_bytes());
    }
    set_text(&file_label, &file);

    // "%s" of a NULL: "(null)", as GLib's printf
    let language = info.language.as_deref().unwrap_or(b"(null)");
    // TRANSLATORS: Notepad status bar: line, column, zoom, language, line ending
    let format = tr("Ln %1$d, Col %2$d   |   %3$d%%   |   %4$s   |   %5$s   |   UTF-8");
    let mut text = printf(
        &format,
        &[
            Arg::D(line),
            Arg::D(col),
            Arg::D(fonts_zoom_percent()),
            Arg::S(language),
            Arg::S(eol_label(tab, EOL_NOTEPAD).to_bytes()),
        ],
    );
    if let Some(backend) = &info.backend {
        text.extend_from_slice(b"   |   ");
        text.extend_from_slice(backend);
        if info.errors > 0 || info.warnings > 0 {
            let errors = printf_u(&ntr("%u error", "%u errors", info.errors as u64), &[info.errors]);
            let warnings = printf_u(&ntr("%u warning", "%u warnings", info.warnings as u64), &[info.warnings]);
            // TRANSLATORS: after the language server name: "1 error, 2 warnings"
            text.extend_from_slice(&printf_strs(&tr(": %1$s, %2$s"), &[&errors, &warnings]));
        }
    }
    set_text(&info_label, &text);
}

/// Emacs: "-U:**-  src/main.c   Top (0%)  L3 C7  Git-main  (C clangd Flymake[1 0])"
fn emacs_update_status(tab: &Tab, info: &EditorInfo, line: c_int, col: c_int, percent: c_int, modified: bool) {
    let Some([status, bufname_label, pos, linecol, vc_label, modes_label]) = with_state(tab, |s| {
        s.emacs_modeline.is_some().then(|| {
            [
                &s.emacs_ml_status,
                &s.emacs_ml_bufname,
                &s.emacs_ml_pos,
                &s.emacs_ml_linecol,
                &s.emacs_ml_vc,
                &s.emacs_ml_modes,
            ]
            .map(Clone::clone)
        })
    })
    .flatten() else {
        return;
    };
    let mut flag = b"-U".to_vec();
    flag.extend_from_slice(eol_label(tab, EOL_EMACS).as_bytes());
    flag.extend_from_slice(if modified { b"**" } else { b"--" });
    flag.extend_from_slice(b"- ");
    set_text(&status, &flag);

    let name = tab.name.get().unwrap_or_else(|| b"*scratch*".to_vec());
    let bufname = match &info.relpath {
        Some(relpath) => relpath.as_slice(),
        None => name.as_slice(),
    };
    set_text(&bufname_label, bufname);

    let pos_str = if percent <= 0 {
        "Top"
    } else if percent >= 100 {
        "Bot"
    } else {
        "All"
    };
    set_text(&pos, format!("{pos_str} ({percent}%)").as_bytes());
    set_text(&linecol, format!("L{line} C{col}").as_bytes());

    let mut vc: Vec<u8> = Vec::new();
    if let Some(branch) = &info.branch {
        vc.extend_from_slice(b"Git-");
        vc.extend_from_slice(branch);
    }
    set_text(&vc_label, &vc);
    if let Some(l) = &vc_label {
        l.set_visible(info.branch.is_some());
    }

    let mut modes = b"  (".to_vec();
    modes.extend_from_slice(info.language.as_deref().unwrap_or_default());
    if let Some(backend) = &info.backend {
        modes.push(b' ');
        modes.extend_from_slice(backend);
    }
    if info.server {
        modes.extend_from_slice(format!(" Flymake[{} {}]", info.errors, info.warnings).as_bytes());
    }
    modes.extend_from_slice(b")  ");
    set_text(&modes_label, &modes);
}

/// Vim, as an airline statusline: "NORMAL  ᚠ main  src/main.c [+]" on the
/// left, "word  c  utf-8[unix]    42% ☰   42/100 ㏑ :  7" on the right
fn vim_update_status(
    tab: &Tab,
    info: &EditorInfo,
    line: c_int,
    col: c_int,
    percent: c_int,
    total: c_int,
    modified: bool,
) {
    let Some([file_label, info_label, ruler]) = with_state(tab, |s| {
        s.vim_statusline.is_some().then(|| [&s.vim_sl_file, &s.vim_sl_info, &s.vim_sl_ruler].map(Clone::clone))
    })
    .flatten() else {
        return;
    };
    let mut file: Vec<u8> = Vec::new();
    if let Some(branch) = &info.branch {
        file.extend_from_slice(" ᚠ ".as_bytes());
        file.extend_from_slice(branch);
        file.extend_from_slice(b"  ");
    }
    match info.relpath.clone().or_else(|| tab.name.get()) {
        Some(name) => file.extend_from_slice(&name),
        None => file.extend_from_slice(b"[No Name]"),
    }
    if modified {
        file.extend_from_slice(b" [+]");
    }
    set_text(&file_label, &file);

    let mut text: Vec<u8> = Vec::new();
    if let (true, Some(backend)) = (info.server, &info.backend) {
        text.extend_from_slice(backend);
        text.extend_from_slice(b"  ");
    }
    if info.errors > 0 || info.warnings > 0 {
        text.extend_from_slice(format!("E:{} W:{}  ", info.errors, info.warnings).as_bytes());
    }
    if let Some(word) = cursor_word(tab) {
        text.extend_from_slice(word.as_bytes());
        text.extend_from_slice(b"  ");
    }
    // "%s" of a NULL: "(null)", as GLib's printf
    text.extend_from_slice(match info.language_id.as_deref() {
        Some(b"python3") => b"python",
        Some(id) => id,
        None => b"(null)",
    });
    text.extend_from_slice(b"  utf-8[");
    text.extend_from_slice(eol_label(tab, EOL_VIM).as_bytes());
    text.push(b']');
    set_text(&info_label, &text);

    set_text(&ruler, format!("{percent:3}% ☰ {line:4}/{total} ㏑ :{col:3}").as_bytes());
}

/// The message label of the tab's mode says the diagnostic of the cursor's
/// line, unless it holds something else (a command being typed)
fn update_line_diagnostic(tab: &Tab, app: App, line_zero: c_int) {
    let mode = tab.mode.get();
    let Some((label, entry, mut shown)) = with_state(tab, |s| {
        let (free, label, entry) = if is_emacs_like(mode) {
            (nothing_pending(s) && s.emacs_mini_mode == EMACS_MINI_NONE, &s.emacs_mb_echo, None)
        } else if mode == EDITOR_MODE_VIM {
            (s.vim_echo_sticky == FALSE && s.vim_ctrl_w == FALSE, &s.vim_cl_echo, s.vim_cl_entry.clone())
        } else {
            (s.np_chord_k == FALSE, &s.np_status_label, None)
        };
        free.then(|| (label.clone(), entry, s.diag_shown))
    })
    .flatten() else {
        return;
    };
    if entry.is_some_and(|e| e.get_visible()) {
        return; // the Vim command line
    }
    let notepad = !is_emacs_like(mode) && mode != EDITOR_MODE_VIM;
    let clear = if notepad { tr("Ready").to_string_lossy().into_owned() } else { String::new() };
    editor_info_update_line_diag(app, tab, label.as_ref(), &clear, line_zero, Some(&mut shown));
    with_state(tab, |s| s.diag_shown = shown);
}

pub fn editor_modes_update_status(tab: &Tab) {
    let Some(app) = with_state(tab, |s| s.app).flatten() else { return };
    let (line, col, percent, total) = get_cursor_position(tab);
    let modified = tab_buffer(tab).is_some_and(|b| b.is_modified());
    let info: EditorInfo = editor_info_get(app, tab);

    notepad_update_status(tab, &info, line, col, modified);
    emacs_update_status(tab, &info, line, col, percent, modified);
    vim_update_status(tab, &info, line, col, percent, total, modified);
    update_line_diagnostic(tab, app, line - 1);
}

/// Refresh the bars of every tab (also an application event handler)
pub fn editor_modes_refresh_bars(app: App) {
    for t in app_tabs(app) {
        editor_modes_update_status(&t);
    }
}

/// The Git facts of every tab forgotten, the bars refreshed (also an
/// application event handler)
pub fn editor_modes_refresh_git(app: App) {
    for t in app_tabs(app) {
        editor_info_forget(&t);
    }
    editor_modes_refresh_bars(app);
}

// ---------------------------------------------------------------------------
// Tab Initialization & Mode Setup

/// Ctrl+Click: go to the definition of the identifier clicked (all modes)
fn on_view_ctrl_click(tab: &Tab, gesture: &gtk4::GestureClick, n_press: c_int, x: f64, y: f64) {
    let mods = gesture.current_event_state();
    if n_press != 1
        || !mods.contains(gtk4::gdk::ModifierType::CONTROL_MASK)
        || mods.intersects(gtk4::gdk::ModifierType::SHIFT_MASK | gtk4::gdk::ModifierType::ALT_MASK)
        || !code_nav_is_code(tab)
    {
        return;
    }
    let (Some(view), Some(buffer)) = (tab_view(tab), tab_buffer(tab)) else { return };
    let (bx, by) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as c_int, y as c_int);
    let Some(it) = view.iter_at_location(bx, by) else { return };
    // The text view must not start a selection
    gesture.set_state(gtk4::EventSequenceState::Claimed);
    buffer.place_cursor(&it);
    view.grab_focus();
    if let Some(app) = tab.app.get() {
        code_nav_goto_definition(app, tab, false, Some(crate::editor::editor_modes::mode_message));
    }
}

fn can_auto_complete(tab: &Tab) -> bool {
    match tab.mode.get() {
        EDITOR_MODE_ORGMODE => false,
        EDITOR_MODE_VIM => (vim_is_inserting(tab)) != FALSE,
        _ => true,
    }
}

pub fn editor_modes_init_tab(app: App, tab: &Tab) {
    editor_modes_load_css();

    let state = mode_state_new(tab, app);
    if let Some(buffer) = tab_buffer(tab) {
        init_buffer_tags(&buffer);
    }

    let boxes = {
        let mut st = state.borrow_mut();
        notepad_build_ui(tab, &mut st);
        emacs_build_ui(tab, &mut st);
        vim_build_ui(tab, &mut st);
        [st.np_box.clone(), st.emacs_box.clone(), st.vim_box.clone()]
    };
    mode_state_put(tab, state);
    // Add all 3 boxes to tab container
    if let Some(container) = tab_container(tab).and_downcast::<gtk4::Box>() {
        for b in boxes.iter().flatten() {
            container.append(b);
        }
    }

    // Hide the old static status line if present
    if let Some(bar) = tab.status_bar.get() {
        bar.set_visible(false);
    }

    // Connect text buffer changes for live status update (disconnected when
    // the tab is released: editor_view_release())
    if let Some(buffer) = tab_buffer(tab) {
        let held = Rc::downgrade(tab);
        let update = move || {
            if let Some(tab) = held.upgrade() {
                editor_modes_update_status(&tab);
            }
        };
        let changed = update.clone();
        let id = buffer.connect_changed(move |_| changed());
        tab_keep_handler(tab, &buffer, id);
        let moved = update.clone();
        let id = buffer.connect_notify_local(Some("cursor-position"), move |_, _| moved());
        tab_keep_handler(tab, &buffer, id);
        let id = buffer.connect_modified_changed(move |_| update());
        tab_keep_handler(tab, &buffer, id);
    }
    orgmode_editor_init(tab);

    let ctrl_click = gtk4::GestureClick::new();
    ctrl_click.set_button(gtk4::gdk::BUTTON_PRIMARY);
    ctrl_click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let held = Rc::downgrade(tab);
    ctrl_click.connect_pressed(move |g, n, x, y| {
        if let Some(tab) = held.upgrade() {
            on_view_ctrl_click(&tab, g, n, x, y);
        }
    });
    if let Some(view) = tab_view(tab) {
        view.add_controller(ctrl_click);
    }
    code_help_attach(app, tab, Some(crate::editor::editor_modes::mode_message));
    code_complete_attach(app, tab, Some(can_auto_complete));
    editor_latex_attach(tab);
    code_intel_attach(app, tab);

    // Apply initial mode
    editor_modes_apply_mode(app, tab, tab.mode.get());
}

pub fn editor_modes_free_tab(tab: &Tab) {
    let Some(app) = with_state(tab, |s| s.app) else { return };
    if let Some(app) = app {
        code_intel_detach(app, tab);
    }
    editor_latex_detach(tab);
    emacs_block_cursor_free(tab);
    vim_free(tab);
    drop(mode_state_take(tab));
}

/// Show or hide a bar of the modes
fn show_box(bar: &Option<gtk4::Box>, show: bool) {
    if let Some(b) = bar {
        b.set_visible(show);
    }
}

pub fn editor_modes_apply_mode(app: App, tab: &Tab, mode: EditorMode) {
    let Some((np_box, emacs_box, vim_box)) =
        with_state(tab, |s| (s.np_box.clone(), s.emacs_box.clone(), s.vim_box.clone()))
    else {
        return;
    };
    tab.mode.set(mode);
    if mode == EDITOR_MODE_ORGMODE {
        tab.text_mode.set(false);
    }

    // Hide all mode boxes initially
    notepad_reset(tab);
    show_box(&np_box, false);
    show_box(&emacs_box, false);
    show_box(&vim_box, false);
    if mode != EDITOR_MODE_VIM {
        vim_deactivate(tab);
    }

    emacs_block_cursor_set(tab, is_emacs_like(mode) as Gboolean);
    // Org highlighting follows Org editing (M-x org-mode / text-mode)
    if let Some(buffer) = tab_buffer(tab) {
        let name = tab_path(tab).map(|p| basename(&p).to_vec()).or_else(|| tab_name(tab));
        buffer_language(&buffer, name.as_deref(), orgmode_editor_is_org(tab) != FALSE);
    }
    let view = tab_view(tab);
    if is_emacs_like(mode) {
        show_box(&emacs_box, true);
        emacs_close_minibuffer(tab);
        if let Some(v) = &view {
            view_monospace(v, true);
            v.set_overwrite(false);
        }
    } else if mode == EDITOR_MODE_VIM {
        show_box(&vim_box, true);
        if let Some(v) = &view {
            view_monospace(v, true);
        }
        vim_activate(tab);
    } else {
        show_box(&np_box, true);
        if let Some(v) = &view {
            v.set_overwrite(false);
        }
    }

    editor_modes_update_status(tab);
    editor_watch_sync_view(tab);
    app_emit(app, APP_EVENT_STATUS_CHANGED);
}

/// The text written to tab's file (a Vim tab with 'fixeol' ends its last
/// line with a break the file did not have)
pub fn editor_tab_file_text(tab: &Tab) -> Vec<u8> {
    let buffer = tab_buffer(tab);
    let mut text = buffer.as_ref().map_or(Vec::new(), |b| {
        let (start, end) = b.bounds();
        until_nul(b.text(&start, &end, true).as_bytes()).to_vec()
    });
    let mut fb: &'static CStr = tab.final_break.get().unwrap_or(c"");
    if fb.is_empty() && !text.is_empty() && tab.mode.get() == EDITOR_MODE_VIM && vim_fixeol_enabled(tab) != FALSE {
        // From now on the file ends with a break, for every view of it
        fb = text_encoding::line_break(tab.line_ending.get().map(CStr::to_bytes));
        tab.final_break.set(Some(fb));
        if let Some(app) = tab.app.get() {
            for t in app_tabs(app) {
                if tab_buffer(&t) == buffer {
                    t.final_break.set(Some(fb));
                }
            }
        }
    }
    text.extend_from_slice(fb.to_bytes());
    text
}

fn watch_hook_auto_reload(tab: &Tab) -> bool {
    if tab.mode.get() == EDITOR_MODE_VIM {
        return vim_autoread_enabled(tab) != FALSE;
    }
    if is_emacs_like(tab.mode.get()) {
        return with_state(tab, |s| s.emacs_auto_revert != FALSE).unwrap_or(false);
    }
    true
}

fn watch_hook_notify(tab: &Tab, msg: &str, is_error: bool) {
    if tab.mode.get() == EDITOR_MODE_VIM {
        if is_error {
            vim_echo_error(tab, msg);
        } else {
            vim_echo(tab, msg);
        }
    } else if is_emacs_like(tab.mode.get()) {
        emacs_echo(tab, msg);
    } else if let Some(app) = tab.app.get() {
        notice(app, Some(msg.as_bytes()), false);
    }
}

static HOOKS: EditorWatchHooks =
    EditorWatchHooks { auto_reload: Some(watch_hook_auto_reload), notify: Some(watch_hook_notify) };

/// Give editor_watch the hooks of the modes (on the GTK thread)
pub fn editor_modes_init_watch_hooks() {
    editor_watch_set_hooks(Some(&HOOKS));
}

// ---------------------------------------------------------------------------
// Key Handlers for Each Mode

fn is_modifier_key(keyval: c_uint) -> bool {
    [
        gdk::GDK_KEY_Control_L,
        gdk::GDK_KEY_Control_R,
        gdk::GDK_KEY_Shift_L,
        gdk::GDK_KEY_Shift_R,
        gdk::GDK_KEY_Alt_L,
        gdk::GDK_KEY_Alt_R,
        gdk::GDK_KEY_Meta_L,
        gdk::GDK_KEY_Meta_R,
        gdk::GDK_KEY_Super_L,
        gdk::GDK_KEY_Super_R,
        gdk::GDK_KEY_ISO_Level3_Shift,
        gdk::GDK_KEY_Caps_Lock,
    ]
    .iter()
    .any(|&k| k as c_uint == keyval)
}

fn is_key(keyval: c_uint, a: c_int, b: c_int) -> bool {
    keyval == a as c_uint || keyval == b as c_uint
}

/// No Emacs prefix (C-x, C-c...) waits for its next key
fn nothing_pending(s: &EditorModeState) -> bool {
    s.emacs_prefix == EMACS_PREFIX_NONE && s.org_prefix == ORG_PREFIX_NONE
}

fn dispatch_key(app: App, tab: &Tab, keyval: c_uint, state: gdk::GdkModifierType) -> Gboolean {
    let ctrl = (state & gdk::GDK_CONTROL_MASK) != 0;
    with_state(tab, |s| {
        // Any other command restarts the C-l cycle (modifier presses do not count)
        if !is_modifier_key(keyval) && !(ctrl && is_key(keyval, gdk::GDK_KEY_l, gdk::GDK_KEY_L)) {
            s.emacs_recenter_step = 0;
        }
        // Likewise, C-SPC C-SPC only toggles the mark when pressed in a row
        if !is_modifier_key(keyval) && !(ctrl && is_key(keyval, gdk::GDK_KEY_space, gdk::GDK_KEY_at)) {
            s.emacs_last_set_mark = FALSE;
        }
    });

    // C-u (universal-argument) in Emacs-like modes; vim keeps C-u for scrolling
    if is_emacs_like(tab.mode.get())
        && ctrl
        && (state & gdk::GDK_ALT_MASK) == 0
        && is_key(keyval, gdk::GDK_KEY_u, gdk::GDK_KEY_U)
        && with_state(tab, |s| nothing_pending(s)) == Some(true)
    {
        with_state(tab, |s| s.emacs_universal_arg = TRUE);
        argument_start(tab);
        return TRUE;
    }

    // The debugger's keys (F5, F9, F10, F11...), the same in every mode
    if debug_handle_key(app, Some(tab), keyval, state) {
        return TRUE;
    }

    // Next / previous tab keys of the tab's mode that take no prefix (Vim and
    // Notepad Ctrl+PgDn / Ctrl+PgUp, Notepad Ctrl+Tab); gt and C-x <right>
    // go through the Vim engine and the Emacs C-x prefix
    if tab.mode.get() == EDITOR_MODE_VIM || tab.mode.get() == EDITOR_MODE_NOTEPAD {
        let style = if tab.mode.get() == EDITOR_MODE_VIM { VIM } else { NOTEPAD };
        let action = nav_keys_lookup(style, PREFIX_NONE, keyval, state, None);
        if action == TAB_NEXT || action == TAB_PREV {
            editor_modes_step_tab(tab, if action == TAB_NEXT { 1 } else { -1 });
            return TRUE;
        }
    }

    if orgmode_editor_is_org(tab) != FALSE {
        if orgmode_editor_handle_key(app, tab, keyval, state) != FALSE {
            return TRUE;
        }
        if tab.mode.get() == EDITOR_MODE_VIM {
            return vim_handle_key(tab, keyval, state);
        }
        return emacs_handle_key(tab, keyval, state);
    }

    if tab.mode.get() == EDITOR_MODE_EMACS {
        return emacs_handle_key(tab, keyval, state);
    }
    if tab.mode.get() == EDITOR_MODE_VIM {
        return vim_handle_key(tab, keyval, state);
    }
    notepad_handle_key(tab, keyval, state)
}

pub fn editor_modes_handle_key(
    app: App,
    tab: &Tab,
    keyval: c_uint,
    _keycode: c_uint,
    state: gdk::GdkModifierType,
) -> Gboolean {
    if mode_state(tab).is_none() {
        return FALSE;
    }
    if is_emacs_like(tab.mode.get()) {
        macro_record(keyval, state);
    }
    if code_complete_handle_key(tab, keyval, state)
        || editor_fold_handle_key(tab, keyval, state) != FALSE
        || editor_expand_handle_key(tab, keyval, state) != FALSE
        || editor_latex_handle_key(tab, keyval, state) != FALSE
    {
        return TRUE;
    }
    code_help_on_key(tab, keyval);
    let was_c_u = with_state(tab, |s| s.emacs_universal_arg != FALSE).unwrap_or(false);
    if !is_modifier_key(keyval) {
        argument_goes_on(tab); // the one of the key before
    }
    let handled = dispatch_key(app, tab, keyval, state);
    // The prefix argument lasts until a complete command (C-c . is two keys)
    if was_c_u
        && !is_modifier_key(keyval)
        && with_state(tab, |s| nothing_pending(s)) == Some(true)
        && !argument_goes_on(tab)
    {
        with_state(tab, |s| s.emacs_universal_arg = FALSE);
        argument_end(tab);
    }
    handled
}

pub fn editor_modes_claims_key(app: App, keyval: c_uint, state: gdk::GdkModifierType) -> Gboolean {
    let Some(window) = app_window(app) else { return FALSE };
    let Some(tab) = &app.last_focused() else { return FALSE };
    // Only the tab whose view has the focus
    let focus = GtkWindowExt::focus(&window);
    if focus.is_none() || focus != tab.view.get() || mode_state(tab).is_none() {
        return FALSE;
    }
    ((tab.mode.get() == EDITOR_MODE_VIM && vim_claims_key(tab, keyval, state) != FALSE)
        || (is_emacs_like(tab.mode.get()) && emacs_claims_key(tab, keyval, state))
        || editor_fold_claims_key(tab, keyval, state) != FALSE
        || editor_expand_claims_key(tab, keyval, state) != FALSE
        || orgmode_editor_claims_key(tab, keyval, state) != FALSE) as Gboolean
}

pub fn editor_modes_step_tab(tab: &Tab, step: c_int) {
    let Some(container) = tab_container(tab) else { return };
    // The notebook holding the page now (a dragged tab changed notebook)
    let nb =
        container.ancestor(gtk4::Notebook::static_type()).or_else(|| tab.nb.get()).and_downcast::<gtk4::Notebook>();
    if let (Some(app), Some(nb)) = (tab.app.get(), nb) {
        focus_route::step_tab(app, &nb, step, true);
    }
}

pub fn editor_modes_cancel_pending(tab: &Tab) {
    let Some(mut had) = with_state(tab, |s| {
        let had = !nothing_pending(s) || s.emacs_universal_arg != FALSE;
        s.emacs_prefix = EMACS_PREFIX_NONE;
        s.org_prefix = ORG_PREFIX_NONE;
        s.emacs_universal_arg = FALSE;
        had
    }) else {
        return;
    };
    argument_end(tab);
    if tab.mode.get() == EDITOR_MODE_VIM && vim_cancel_pending(tab) != FALSE {
        had = false; // the Vim command line is cleared
    }
    if had {
        message_str(tab, ""); // "C-x-", "C-c-", "C-u-" go away
    }
}

/// Show msg in the bar of the tab's mode
pub fn message_str(tab: &Tab, msg: &str) {
    let Some(label) = with_state(tab, |s| {
        s.diag_shown = FALSE;
        s.np_status_label.clone()
    }) else {
        return;
    };
    let mode = tab.mode.get();
    if is_emacs_like(mode) {
        emacs_echo(tab, msg);
    } else if mode == EDITOR_MODE_VIM {
        vim_echo(tab, msg);
    } else if let Some(label) = label {
        editor_info_clear_diag_classes(label.upcast_ref());
        crate::test_hooks::label_set_text(&label, msg);
    }
}

/// message_str() of a C string
pub fn mode_message(tab: &Tab, msg: &CStr) {
    message_str(tab, &msg.to_string_lossy());
}

/// message_str() of text built from bytes
fn message_bytes(tab: &Tab, msg: &[u8]) {
    message_str(tab, &text_of(msg));
}

/// The tab title is file_type_label_new(): the file-type icon, then the name
pub fn editor_tab_label_update(tab: &Tab) {
    let Some(title) = tab.tab_label.get() else { return };
    if let Some(image) = title.first_child().and_downcast::<gtk4::Image>() {
        file_type_image_update(&image, &tab.name.cstring().unwrap_or_default(), false);
    }
    if let Some(label) = title.last_child().and_downcast::<Label>() {
        let name = tab_name(tab).unwrap_or_default();
        label.set_text(&format!("{}{}", text_of(&name), if tab_unsaved(tab) { "  •" } else { "" }));
    }
}
