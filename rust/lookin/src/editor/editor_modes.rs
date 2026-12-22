//! The editor modes' common part (editor/editor_modes.rs,
//! editor_modes_private.rs): the bars' CSS, a tab's mode state set up and
//! freed, the mode applied, the status bars of the three modes, the
//! operations they share (align, fill, case, indent, find, replace, go to
//! line, wrap), save as, the text written to the file, the file watch's
//! hooks and the keys dispatched to the mode of the tab.

use std::rc::Rc;
use crate::core::app_types::Tab;
use crate::editor::editor_defs::tab_share;
use crate::core::app_types::tab_ptrs;
use crate::code::code_intel::{code_intel_attach, code_intel_detach};
use crate::code::code_complete::{code_complete_attach, code_complete_handle_key};
use crate::code::code_help::{code_help_attach, code_help_on_key};
use crate::code::code_nav::{code_nav_goto_definition, code_nav_is_code};
use crate::core::app_events::{app_emit, app_notice, APP_EVENT_FILES_CHANGED, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{App, EditorMode, EditorTab};
use crate::core::remote_path::{remote_path_display, remote_path_parse};
use crate::core::text_encoding;
use crate::debug::debug_session::debug_handle_key;
use crate::editor::editor_block_cursor::{emacs_block_cursor_free, emacs_block_cursor_set};
use crate::editor::editor_defs::{tab_ref, EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use crate::editor::editor_emacs::{emacs_build_ui, emacs_close_minibuffer, emacs_echo, emacs_handle_key};
use crate::editor::editor_expand::{editor_expand_claims_key, editor_expand_handle_key};
use crate::editor::editor_fold::{editor_fold_claims_key, editor_fold_handle_key};
use crate::editor::editor_info::{editor_info_clear_diag_classes, editor_info_forget, editor_info_get, editor_info_update_line_diag,
                                 EditorInfo};
use crate::editor::editor_latex::{editor_latex_attach, editor_latex_detach, editor_latex_handle_key};
use crate::editor::editor_modes_private::{with_state, mode_state, mode_state_new, mode_state_put, mode_state_take, obj_ref, tab_keep_handler, WidgetPtr, EditorModeState, EMACS_MINI_NONE, EMACS_PREFIX_NONE,
                                          ORG_PREFIX_NONE};
use crate::editor::editor_notepad::{notepad_build_ui, notepad_handle_key, notepad_reset};
use crate::editor::editor_org::{orgmode_editor_claims_key, orgmode_editor_handle_key, orgmode_editor_init,
                                orgmode_editor_is_org};
use crate::editor::editor_vim::{vim_activate, vim_autoread_enabled, vim_build_ui, vim_cancel_pending, vim_claims_key,
                                vim_cursor_get, vim_deactivate, vim_echo, vim_echo_error, vim_fixeol_enabled, vim_free,
                                vim_handle_key, vim_is_inserting};
use crate::editor::editor_defs::{app_tabs, tab_buffer, tab_view};
use crate::editor::editor_watch::{editor_watch_retarget, editor_watch_set_hooks, editor_watch_sync_view,
                                  EditorWatchHooks};
use crate::editor::file_save::file_save_text;
use crate::explorer::nav_keys::{nav_keys_lookup, NOTEPAD, PREFIX_NONE, TAB_NEXT, TAB_PREV, VIM};
use crate::gettext::{ntr, tr};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::theme::fonts::fonts_zoom_percent;
use crate::theme::icons::file_type_image_set;
use crate::theme::text_style::{apply_buffer_language, set_view_monospace};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::diff_gutter::diff_gutter_set_file;
use crate::widgets::focus_route::focus_route_step_tab;
use crate::gtk_glue::to_c;
use gtk4::ffi as gtk;
use gtk4::ffi::GtkWidget;
use gtk4::glib::translate::{from_glib, ToGlibPtrMut};
use gtk4::prelude::*;
use gtk4::{Justification, TextBuffer, TextIter, WrapMode};
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::pango::ffi::PangoEllipsizeMode;
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::ptr::{null, null_mut};

// Case changes (editor_modes.rs)
pub use crate::editor::editor_defs::{CASE_CAPITALIZE, CASE_LOWER, CASE_TOGGLE, CASE_UPPER};

unsafe fn state_of(tab: &Tab) -> *mut EditorModeState {
    mode_state(EditorTab::as_raw(tab))
}

fn is_emacs_like(mode: EditorMode) -> bool {
    mode == EDITOR_MODE_EMACS || mode == EDITOR_MODE_ORGMODE
}

/// The bytes of a C string
unsafe fn bytes<'a>(s: *const c_char) -> &'a [u8] {
    if s.is_null() {
        b""
    } else {
        CStr::from_ptr(s).to_bytes()
    }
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

/// Let a label shrink with an ellipsis (END for messages, MIDDLE for file names)
///
/// # Safety
/// `label` a GtkLabel.
pub unsafe extern "C" fn editor_bar_label_shrinkable(label: *mut GtkWidget, mode: PangoEllipsizeMode) {
    if let Some(l) = obj_ref::<gtk4::Label>(label.cast()) {
        l.set_ellipsize(from_glib(mode));
    }
}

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

/// # Safety
/// `child` a widget without a parent.
pub unsafe extern "C" fn editor_bar_clip(child: *mut GtkWidget) -> *mut GtkWidget {
    match obj_ref::<gtk4::Widget>(child.cast()) {
        Some(c) => to_c(bar_clip(&c)),
        None => null_mut(),
    }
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
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if tab.view_passive.get() && !tab.view_insert.ptr().is_null() {
            // Another view of the split file has the buffer's cursor
            if let Some(mark) = obj_ref::<gtk4::TextMark>(tab.view_insert.ptr().cast()) {
                return buffer.iter_at_mark(&mark);
            }
        }
        let mut it = buffer.iter_at_mark(&buffer.get_insert());
        if tab.mode.get() == EDITOR_MODE_VIM && !mode_state(EditorTab::as_raw(tab)).is_null() {
            vim_cursor_get(EditorTab::as_raw(tab), it.to_glib_none_mut().0); // not the selection end in visual mode
        }
        it
    }
}

/// (line, column, percent, total lines) of the cursor
fn get_cursor_position(tab: &Tab) -> (c_int, c_int, c_int, c_int) {
    {
        let Some(buffer) = tab_buffer(EditorTab::as_raw(tab)) else { return (1, 1, 0, 1) };
        let it = cursor_iter(tab, &buffer);
        let line = it.line() + 1;
        let col = it.line_offset() + 1;
        let total_lines = buffer.line_count().max(1);
        let percent = ((line * 100) / total_lines).min(100);
        (line, col, percent, total_lines)
    }
}

/// A letter, a digit or '_' (GLib's classes)
fn is_word_char(c: char) -> bool {
    // SAFETY: a pure GLib function
    c == '_' || unsafe { glib::g_unichar_isalnum(c as u32) } != FALSE
}

/// The identifier under the cursor
fn cursor_word(tab: &Tab) -> Option<String> {
    {
        let buffer = tab_buffer(EditorTab::as_raw(tab))?;
        let mut start = cursor_iter(tab, &buffer);
        let mut end = start.clone();
        while !start.starts_line() {
            let mut prev = start.clone();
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
}

// ---------------------------------------------------------------------------
// Save As & File Writing

/// # Safety
/// `app` NULL or the application, `tab` NULL or a tab, `new_path` NULL or a
/// string.
pub unsafe fn editor_save_tab_as(app: App, tab: *mut EditorTab, new_path: *const c_char)
                                            -> Gboolean {
    if tab.is_null() || new_path.is_null() || *new_path == 0 {
        return FALSE;
    }

    let mut full_path: *mut c_char = null_mut();
    if remote_path_parse(app, new_path, &mut full_path) != FALSE {
        if full_path.is_null() {
            // "server:/etc/x" outside the mounted folder
            editor_mode_message(tab, tr("Only the folder opened on the remote machine can be used.").as_ptr());
            return FALSE;
        }
    } else if glib::g_path_is_absolute(new_path) != FALSE {
        full_path = glib::g_strdup(new_path);
    } else {
        let app_base = app.base_dir.cstring();
        let tab_path = (*tab).path.cstring();
        let base_dir: *const c_char = if (*tab).path.with(|p| p.is_some_and(|p| !p.is_empty())) {
            tab_path.as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr)
        } else {
            app_base.as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr)
        };
        let parent = glib::g_path_get_dirname(base_dir);
        full_path = glib::g_build_filename(parent, new_path, null::<c_char>());
        glib::g_free(parent.cast());
    }

    let text = editor_tab_file_text(tab);
    let saved = crate::glib::cstr(full_path).zip(crate::glib::cstr(text)).map(|(p, t)| file_save_text(p, t));
    let failed = match &saved {
        Some(Ok(())) => None,
        Some(Err(e)) => Some(e.message().to_string()),
        None => Some("error".to_string()),
    };
    if let Some(reason) = failed {
        let shown = remote_path_display(app, full_path);
        let reason = crate::glib::cstring(reason.as_bytes());
        let msg = crate::glib::g_strdup_printf(c"Cannot save to %s: %s".as_ptr(), shown, reason.as_ptr());
        glib::g_free(shown.cast());
        if (*tab).mode.get() == EDITOR_MODE_EMACS {
            emacs_echo(tab, &String::from_utf8_lossy(crate::glib::cstr(msg).unwrap_or_default()));
        } else if (*tab).mode.get() == EDITOR_MODE_VIM {
            vim_echo(tab, &String::from_utf8_lossy(crate::glib::cstr(msg).unwrap_or_default()));
        }
        glib::g_free(msg.cast());
        glib::g_free(text.cast());
        glib::g_free(full_path.cast());
        return FALSE;
    }

    glib::g_free(text.cast());
    (*tab).path.set(crate::glib::cstr(full_path));
    (*tab).name.set(crate::glib::take(glib::g_path_get_basename(full_path)).as_deref());
    glib::g_free(full_path.cast());
    diff_gutter_set_file((*tab).view.ptr(), (*tab).path.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr));
    gtk::gtk_text_buffer_set_modified((*tab).buffer.ptr(), FALSE);
    editor_watch_retarget(tab);

    editor_tab_label_update(tab);
    app_emit(app, APP_EVENT_FILES_CHANGED);
    app_emit(app, APP_EVENT_STATUS_CHANGED);

    let (line_count, char_count) = tab_buffer(tab).map_or((0, 0), |b| (b.line_count(), b.end_iter().offset()));

    editor_modes_update_status(tab);
    if is_emacs_like((*tab).mode.get()) {
        let shown = remote_path_display(app, (*tab).path.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr));
        let msg = crate::glib::g_strdup_printf(c"Wrote %s".as_ptr(), shown);
        glib::g_free(shown.cast());
        emacs_echo(tab, &String::from_utf8_lossy(crate::glib::cstr(msg).unwrap_or_default()));
        glib::g_free(msg.cast());
    } else if (*tab).mode.get() == EDITOR_MODE_VIM {
        let msg = crate::glib::g_strdup_printf(c"\"%s\" %dL, %dB written".as_ptr(), (*tab).name.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr), line_count,
                                               char_count);
        vim_echo(tab, &String::from_utf8_lossy(crate::glib::cstr(msg).unwrap_or_default()));
        glib::g_free(msg.cast());
    } else {
        let msg = crate::glib::g_strdup_printf(tr("Saved to %s").as_ptr(), (*tab).name.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr));
        editor_mode_message(tab, msg);
        glib::g_free(msg.cast());
    }
    TRUE
}

// ---------------------------------------------------------------------------
// Operations: Alignment, Formatting, Case, Indent, Search/Replace

/// The selection, else the cursor (both bounds there); true with a selection
fn selection_or_cursor(buffer: &TextBuffer) -> (TextIter, TextIter, bool) {
    match buffer.selection_bounds() {
        Some((a, b)) => (a, b, true),
        None => {
            let it = buffer.iter_at_mark(&buffer.get_insert());
            (it.clone(), it, false)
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

pub fn editor_mode_align_text(tab: *mut EditorTab, just: gtk::GtkJustification, target_width: c_int) {
    let Some(buffer) = tab_buffer(tab) else { return };
    init_buffer_tags(&buffer);

    let (mut start, mut end, has_sel) = selection_or_cursor(&buffer);
    start.set_line_offset(0);
    if !has_sel {
        end = start.clone();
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
            let mut l_end = l_start.clone();
            l_end.forward_to_line_end();

            let raw = buffer.text(&l_start, &l_end, false);
            let text = stripped(&raw);
            let len = text.chars().count() as c_int;
            if len > 0 {
                let pad = if just == gtk::GTK_JUSTIFY_CENTER {
                    if target_width > len { (target_width - len) / 2 } else { 0 }
                } else if just == gtk::GTK_JUSTIFY_RIGHT {
                    if target_width > len { target_width - len } else { 0 }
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

/// true when the text from a to b is only white space
fn blank_between(buffer: &TextBuffer, a: &TextIter, b: &TextIter) -> bool {
    stripped(&buffer.text(a, b, false)).is_empty()
}

pub fn editor_mode_format_paragraph(tab: *mut EditorTab, target_width: c_int) {
    let Some(buffer) = tab_buffer(tab) else { return };
    let target_width = if target_width <= 20 { 72 } else { target_width };

    let (mut start, mut end, has_sel) = selection_or_cursor(&buffer);
    if !has_sel {
        // Find paragraph bounds
        while !start.is_start() {
            let prev = start.clone();
            start.backward_line();
            if blank_between(&buffer, &start, &prev) {
                start = prev;
                break;
            }
        }
        end = start.clone();
        while !end.is_end() {
            let mut next = end.clone();
            next.forward_line();
            if blank_between(&buffer, &end, &next) {
                break;
            }
            end = next;
        }
    }

    let text = buffer.text(&start, &end, true);
    let mut result = String::new();
    let mut cur_line_len: c_int = 0;
    for w in text.split([' ', '\t', '\r', '\n']).filter(|w| !w.is_empty()) {
        let wlen = w.chars().count() as c_int;
        if cur_line_len == 0 {
            result.push_str(w);
            cur_line_len = wlen;
        } else if cur_line_len + 1 + wlen <= target_width {
            result.push(' ');
            result.push_str(w);
            cur_line_len += 1 + wlen;
        } else {
            result.push('\n');
            result.push_str(w);
            cur_line_len = wlen;
        }
    }

    buffer.begin_user_action();
    buffer.delete(&mut start, &mut end);
    buffer.insert(&mut start, &result);
    buffer.end_user_action();
}

/// A character through one of GLib's case functions
fn g_case(c: char, f: unsafe extern "C" fn(u32) -> u32) -> char {
    // SAFETY: a pure GLib function of a character
    char::from_u32(unsafe { f(c as u32) }).unwrap_or(c)
}

/// A test of GLib's character classes
fn g_class(c: char, f: unsafe extern "C" fn(u32) -> glib::gboolean) -> bool {
    // SAFETY: a pure GLib function of a character
    unsafe { f(c as u32) != FALSE }
}

pub fn editor_mode_change_case(tab: *mut EditorTab, mode: c_int) {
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
            c = g_case(c, glib::g_unichar_tolower);
        } else if mode == CASE_UPPER {
            c = g_case(c, glib::g_unichar_toupper);
        } else if mode == CASE_TOGGLE {
            if g_class(c, glib::g_unichar_islower) {
                c = g_case(c, glib::g_unichar_toupper);
            } else if g_class(c, glib::g_unichar_isupper) {
                c = g_case(c, glib::g_unichar_tolower);
            }
        } else if mode == CASE_CAPITALIZE {
            if g_class(c, glib::g_unichar_isalpha) {
                c = if first_word { g_case(c, glib::g_unichar_toupper) } else { g_case(c, glib::g_unichar_tolower) };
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

pub fn editor_mode_indent_selection(tab: *mut EditorTab, unindent: Gboolean) {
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
            let mut cut_end = it.clone();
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
    if let Some(view) = tab_view(EditorTab::as_raw(tab)) {
        let mut at = ms.clone();
        view.scroll_to_iter(&mut at, 0.1, true, 0.0, 0.5);
    }
}

/// Find query from the cursor (forward or backward), wrapping around when
/// wrap; the match selected
pub fn mode_find_next(tab: *mut EditorTab, query: &str, forward: bool, wrap: bool) -> bool {
    let Some(buffer) = tab_buffer(tab) else { return false };
    if query.is_empty() {
        return false;
    }
    let sel = buffer.selection_bounds();
    let flags = gtk4::TextSearchFlags::TEXT_ONLY;
    let insert = || buffer.iter_at_mark(&buffer.get_insert());

    let found = if forward {
        let cursor = sel.as_ref().map_or_else(insert, |(_, e)| e.clone());
        cursor.forward_search(query, flags, None).or_else(|| {
            if wrap { buffer.start_iter().forward_search(query, flags, Some(&cursor)) } else { None }
        })
    } else {
        let cursor = sel.as_ref().map_or_else(insert, |(s, _)| s.clone());
        cursor.backward_search(query, flags, None).or_else(|| {
            if wrap { buffer.end_iter().backward_search(query, flags, Some(&cursor)) } else { None }
        })
    };
    match found {
        Some((ms, me)) => {
            if let Some(tab) = tab_share(tab) {
                show_match(&tab, &buffer, &ms, &me);
            }
            true
        }
        None => false,
    }
}

/// # Safety
/// `tab` NULL or a tab, `query` NULL or a string.
pub unsafe extern "C" fn editor_mode_find_next(tab: *mut EditorTab, query: *const c_char, forward: Gboolean,
                                               wrap: Gboolean) -> Gboolean {
    let Some(query) = crate::glib::cstr(query).map(String::from_utf8_lossy) else { return FALSE };
    mode_find_next(tab, &query, forward != FALSE, wrap != FALSE) as Gboolean
}

/// Replace the text from a to b with replacement, as one user action
fn replace_range(buffer: &TextBuffer, a: &mut TextIter, b: &mut TextIter, replacement: &str) {
    buffer.begin_user_action();
    buffer.delete(a, b);
    buffer.insert(a, replacement);
    buffer.end_user_action();
}

/// # Safety
/// `tab` NULL or a tab, `query` and `replacement` NULL or strings.
pub unsafe extern "C" fn editor_mode_replace(tab: *mut EditorTab, query: *const c_char, replacement: *const c_char,
                                             replace_all: Gboolean) -> c_int {
    let Some(buffer) = tab_buffer(tab) else { return 0 };
    let Some(query) = crate::glib::cstr(query).map(String::from_utf8_lossy).filter(|q| !q.is_empty()) else { return 0 };
    let query = query.as_ref();
    let replacement = crate::glib::cstr(replacement).map(String::from_utf8_lossy).unwrap_or_default();
    let replacement = replacement.as_ref();

    if replace_all == FALSE {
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

pub fn editor_mode_goto_line(tab: *mut EditorTab, line: c_int) {
    let Some(buffer) = tab_buffer(tab) else { return };
    let total = buffer.line_count();
    let line = line.max(1).min(total);
    let mut it = line_iter(&buffer, line - 1);
    buffer.place_cursor(&it);
    if let Some(view) = tab_view(tab) {
        view.scroll_to_iter(&mut it, 0.2, true, 0.0, 0.5);
    }
    // SAFETY: a live tab (tab_buffer() found its buffer)
    unsafe { editor_modes_update_status(tab) };
}

pub fn editor_mode_get_wrap(tab: *mut EditorTab) -> Gboolean {
    tab_view(tab).is_some_and(|v| v.wrap_mode() != WrapMode::None) as Gboolean
}

pub fn editor_mode_toggle_wrap(tab: *mut EditorTab) -> Gboolean {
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
    {
        const NAMES: [[&str; 3]; 3] = [["Unix (LF)", "Windows (CRLF)", "Mac (CR)"], [":", "\\", "/"], ["unix", "dos", "mac"]];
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
}

unsafe fn set_text(label: *mut GtkWidget, text: &[u8]) {
    let c = cstring(text.to_vec());
    gtk::gtk_label_set_text(label.cast(), c.as_ptr());
}

/// Notepad: "⎇ main   src/main.c •" on the left, "Ln 3, Col 7 | 100% | C |
/// Unix (LF) | UTF-8 | clangd: 1 error" on the right
unsafe fn notepad_update_status(tab: &Tab, st: *mut EditorModeState, info: &EditorInfo, line: c_int,
                                col: c_int, modified: bool) {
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
    set_text((*st).np_file_label.p(), &file);

    // TRANSLATORS: Notepad status bar: line, column, zoom, language, line ending
    let eol = eol_label(tab, EOL_NOTEPAD);
    // "%s" of a NULL: "(null)", as GLib's printf
    let language = crate::glib::cstring(info.language.as_deref().unwrap_or(b"(null)"));
    let head = crate::glib::g_strdup_printf(tr("Ln %1$d, Col %2$d   |   %3$d%%   |   %4$s   |   %5$s   |   UTF-8").as_ptr(),
                                            line, col, fonts_zoom_percent(), language.as_ptr(),
                                            eol.as_ptr());
    let mut text: Vec<u8> = bytes(head).to_vec();
    glib::g_free(head.cast());
    if let Some(backend) = &info.backend {
        text.extend_from_slice(b"   |   ");
        text.extend_from_slice(backend);
        if info.errors > 0 || info.warnings > 0 {
            let errors = crate::glib::g_strdup_printf(ntr("%u error", "%u errors", info.errors as u64).as_ptr(),
                                                      info.errors);
            let warnings = crate::glib::g_strdup_printf(ntr("%u warning", "%u warnings", info.warnings as u64).as_ptr(),
                                                        info.warnings);
            // TRANSLATORS: after the language server name: "1 error, 2 warnings"
            let both = crate::glib::g_strdup_printf(tr(": %1$s, %2$s").as_ptr(), errors, warnings);
            text.extend_from_slice(bytes(both));
            glib::g_free(both.cast());
            glib::g_free(errors.cast());
            glib::g_free(warnings.cast());
        }
    }
    set_text((*st).np_info_label.p(), &text);
}

/// Emacs: "-U:**-  src/main.c   Top (0%)  L3 C7  Git-main  (C clangd Flymake[1 0])"
unsafe fn emacs_update_status(tab: &Tab, st: *mut EditorModeState, info: &EditorInfo, line: c_int,
                              col: c_int, percent: c_int, modified: bool) {
    let mut flag = b"-U".to_vec();
    flag.extend_from_slice(eol_label(tab, EOL_EMACS).as_bytes());
    flag.extend_from_slice(if modified { b"**" } else { b"--" });
    flag.extend_from_slice(b"- ");
    set_text((*st).emacs_ml_status.p(), &flag);

    let name = tab.name.get().unwrap_or_else(|| b"*scratch*".to_vec());
    let bufname = match &info.relpath {
        Some(relpath) => relpath.as_slice(),
        None => name.as_slice(),
    };
    set_text((*st).emacs_ml_bufname.p(), bufname);

    let pos_str = if percent <= 0 {
        "Top"
    } else if percent >= 100 {
        "Bot"
    } else {
        "All"
    };
    set_text((*st).emacs_ml_pos.p(), format!("{pos_str} ({percent}%)").as_bytes());
    set_text((*st).emacs_ml_linecol.p(), format!("L{line} C{col}").as_bytes());

    let mut vc: Vec<u8> = Vec::new();
    if let Some(branch) = &info.branch {
        vc.extend_from_slice(b"Git-");
        vc.extend_from_slice(branch);
    }
    set_text((*st).emacs_ml_vc.p(), &vc);
    gtk::gtk_widget_set_visible((*st).emacs_ml_vc.p(), info.branch.is_some() as Gboolean);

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
    set_text((*st).emacs_ml_modes.p(), &modes);
}

/// Vim, as an airline statusline: "NORMAL  ᚠ main  src/main.c [+]" on the
/// left, "word  c  utf-8[unix]    42% ☰   42/100 ㏑ :  7" on the right
unsafe fn vim_update_status(tab: &Tab, st: *mut EditorModeState, info: &EditorInfo, line: c_int, col: c_int,
                            percent: c_int, total: c_int, modified: bool) {
    let mut file: Vec<u8> = Vec::new();
    if let Some(branch) = &info.branch {
        file.extend_from_slice(" ᚠ ".as_bytes());
        file.extend_from_slice(branch);
        file.extend_from_slice(b"  ");
    }
    if let Some(relpath) = &info.relpath {
        file.extend_from_slice(relpath);
    } else if tab.name.is_set() {
        file.extend_from_slice(bytes(tab.name.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr)));
    } else {
        file.extend_from_slice(b"[No Name]");
    }
    if modified {
        file.extend_from_slice(b" [+]");
    }
    set_text((*st).vim_sl_file.p(), &file);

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
    set_text((*st).vim_sl_info.p(), &text);

    set_text((*st).vim_sl_ruler.p(), format!("{percent:3}% ☰ {line:4}/{total} ㏑ :{col:3}").as_bytes());
}

unsafe fn update_line_diagnostic(tab: &Tab, st: *mut EditorModeState, line_zero: c_int) {
    if is_emacs_like(tab.mode.get()) {
        if (*st).emacs_mini_mode == EMACS_MINI_NONE
           && (*st).emacs_prefix == EMACS_PREFIX_NONE
           && (*st).org_prefix == ORG_PREFIX_NONE
        {
            if let Some(app) = (*st).app {
                editor_info_update_line_diag(app, EditorTab::as_raw(tab),
                    borrow_label((*st).emacs_mb_echo.p()).as_deref(), "", line_zero,
                                             Some(&mut (*st).diag_shown));
            }
        }
    } else if tab.mode.get() == EDITOR_MODE_VIM {
        if !(!(*st).vim_cl_entry.is_none() && gtk::gtk_widget_get_visible((*st).vim_cl_entry.p()) != FALSE)
           && (*st).vim_echo_sticky == FALSE
           && (*st).vim_ctrl_w == FALSE
        {
            if let Some(app) = (*st).app {
                editor_info_update_line_diag(app, EditorTab::as_raw(tab),
                    borrow_label((*st).vim_cl_echo.p()).as_deref(), "", line_zero,
                                             Some(&mut (*st).diag_shown));
            }
        }
    } else if (*st).np_chord_k == FALSE {
        if let Some(app) = (*st).app {
            editor_info_update_line_diag(app, EditorTab::as_raw(tab),
                borrow_label((*st).np_status_label.p()).as_deref(),
                                         &tr("Ready").to_string_lossy(), line_zero, Some(&mut (*st).diag_shown));
        }
    }
}

/// The label p (NULL: None), borrowed
unsafe fn borrow_label(p: *mut gtk::GtkWidget) -> Option<gtk4::glib::translate::Borrowed<gtk4::Label>> {
    (!p.is_null()).then(|| gtk4::glib::translate::from_glib_borrow(p.cast::<gtk::GtkLabel>()))
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_modes_update_status(tab: *mut EditorTab) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if mode_state(EditorTab::as_raw(tab)).is_null() {
        return;
    }
    let st = state_of(tab);
    let (line, col, percent, total) = get_cursor_position(tab);
    let modified = gtk::gtk_text_buffer_get_modified(tab.buffer.ptr()) != FALSE;
    let Some(app) = (*st).app else { return };
    let info: EditorInfo = editor_info_get(app, EditorTab::as_raw(tab));

    if !(*st).np_info_label.is_none() {
        notepad_update_status(tab, st, &info, line, col, modified);
    }
    if !(*st).emacs_modeline.is_none() {
        emacs_update_status(tab, st, &info, line, col, percent, modified);
    }
    if !(*st).vim_statusline.is_none() {
        vim_update_status(tab, st, &info, line, col, percent, total, modified);
    }
    update_line_diagnostic(tab, st, line - 1);
}

/// Refresh the bars of every tab (also an application event handler)
pub fn editor_modes_refresh_bars(app: App) {
    for t in app_tabs(app) {
        // SAFETY: one of the application's live tabs
        unsafe { editor_modes_update_status(t) };
    }
}

/// The Git facts of every tab forgotten, the bars refreshed (also an
/// application event handler)
pub fn editor_modes_refresh_git(app: App) {
    for t in app_tabs(app) {
        editor_info_forget(t);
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
       || !code_nav_is_code(EditorTab::as_raw(tab))
    {
        return;
    }
    let (Some(view), Some(buffer)) = (tab_view(EditorTab::as_raw(tab)),
        tab_buffer(EditorTab::as_raw(tab))) else { return };
    let (bx, by) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as c_int, y as c_int);
    let Some(it) = view.iter_at_location(bx, by) else { return };
    // The text view must not start a selection
    gesture.set_state(gtk4::EventSequenceState::Claimed);
    buffer.place_cursor(&it);
    view.grab_focus();
    if let Some(app) = tab.app {
        code_nav_goto_definition(app, EditorTab::as_raw(tab), false, Some(crate::editor::editor_modes::mode_message));
    }
}

fn can_auto_complete(tab: *mut EditorTab) -> bool {
    match tab_ref(tab).map(|t| t.mode.get()) {
        None | Some(EDITOR_MODE_ORGMODE) => false,
        Some(EDITOR_MODE_VIM) => (vim_is_inserting(tab)) != FALSE,
        Some(_) => true,
    }
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or a tab with its view,
/// buffer and container.
pub unsafe fn editor_modes_init_tab(app: App, tab: *mut EditorTab) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    editor_modes_load_css();

    mode_state_put(&*tab, mode_state_new(EditorTab::as_raw(tab), app));
    let st = state_of(tab);

    if let Some(buffer) = tab_buffer(EditorTab::as_raw(tab)) {
        init_buffer_tags(&buffer);
    }

    notepad_build_ui(EditorTab::as_raw(tab), st);
    emacs_build_ui(EditorTab::as_raw(tab), &mut *st);
    vim_build_ui(EditorTab::as_raw(tab), st);
    // Add all 3 boxes to tab container
    gtk::gtk_box_append(tab.container.ptr().cast(), (*st).np_box.p());
    gtk::gtk_box_append(tab.container.ptr().cast(), (*st).emacs_box.p());
    gtk::gtk_box_append(tab.container.ptr().cast(), (*st).vim_box.p());

    // Hide the old static status line if present
    if !tab.status_bar.ptr().is_null() {
        gtk::gtk_widget_set_visible(tab.status_bar.ptr(), FALSE);
    }

    // Connect text buffer changes for live status update (disconnected when
    // the tab is released: editor_view_release())
    if let Some(buffer) = tab_buffer(EditorTab::as_raw(tab)) {
        let held = Rc::downgrade(tab);
        let update = move || {
            if let Some(tab) = held.upgrade() {
                // SAFETY: a tab and its widgets
                unsafe { editor_modes_update_status(EditorTab::as_raw(&tab)) };
            }
        };
        let changed = update.clone();
        let id = buffer.connect_changed(move |_| changed());
        tab_keep_handler(EditorTab::as_raw(tab), &buffer, id);
        let moved = update.clone();
        let id = buffer.connect_notify_local(Some("cursor-position"), move |_, _| moved());
        tab_keep_handler(EditorTab::as_raw(tab), &buffer, id);
        let id = buffer.connect_modified_changed(move |_| update());
        tab_keep_handler(EditorTab::as_raw(tab), &buffer, id);
    }
    orgmode_editor_init(EditorTab::as_raw(tab));

    let ctrl_click = gtk4::GestureClick::new();
    ctrl_click.set_button(gtk4::gdk::BUTTON_PRIMARY);
    ctrl_click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let held = Rc::downgrade(tab);
    ctrl_click.connect_pressed(move |g, n, x, y| {
        if let Some(tab) = held.upgrade() {
            on_view_ctrl_click(&tab, g, n, x, y);
        }
    });
    if let Some(view) = tab_view(EditorTab::as_raw(tab)) {
        view.add_controller(ctrl_click);
    }
    code_help_attach(app, EditorTab::as_raw(tab), Some(crate::editor::editor_modes::mode_message));
    code_complete_attach(app, EditorTab::as_raw(tab), Some(can_auto_complete));
    editor_latex_attach(EditorTab::as_raw(tab));
    code_intel_attach(app, EditorTab::as_raw(tab));

    // Apply initial mode
    editor_modes_apply_mode(app, EditorTab::as_raw(tab), tab.mode.get());
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_modes_free_tab(tab: *mut EditorTab) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if mode_state(EditorTab::as_raw(tab)).is_null() {
        return;
    }
    let st = state_of(tab);
    if let Some(app) = (*st).app {
        code_intel_detach(app, EditorTab::as_raw(tab));
    }
    editor_latex_detach(EditorTab::as_raw(tab));
    emacs_block_cursor_free(EditorTab::as_raw(tab));
    vim_free(EditorTab::as_raw(tab));
    drop(mode_state_take(&*tab));
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or a tab.
pub unsafe fn editor_modes_apply_mode(app: App, tab: *mut EditorTab, mode: EditorMode) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if mode_state(EditorTab::as_raw(tab)).is_null() {
        return;
    }
    let st = state_of(tab);
    tab.mode.set(mode);
    if mode == EDITOR_MODE_ORGMODE {
        tab.text_mode.set(false);
    }

    // Hide all mode boxes initially
    notepad_reset(EditorTab::as_raw(tab));
    gtk::gtk_widget_set_visible((*st).np_box.p(), FALSE);
    gtk::gtk_widget_set_visible((*st).emacs_box.p(), FALSE);
    gtk::gtk_widget_set_visible((*st).vim_box.p(), FALSE);
    if mode != EDITOR_MODE_VIM {
        vim_deactivate(EditorTab::as_raw(tab));
    }

    emacs_block_cursor_set(EditorTab::as_raw(tab), is_emacs_like(mode) as Gboolean);
    // Org highlighting follows Org editing (M-x org-mode / text-mode)
    let lang_name =
        if tab.path.is_set() { glib::g_path_get_basename(tab.path.cstring().as_deref()
            .map_or(std::ptr::null(), std::ffi::CStr::as_ptr)) } else { glib::g_strdup(tab.name.cstring().as_deref()
                .map_or(std::ptr::null(), std::ffi::CStr::as_ptr)) };
    apply_buffer_language(tab.buffer.ptr(), lang_name, orgmode_editor_is_org(EditorTab::as_raw(tab)));
    glib::g_free(lang_name.cast());
    if is_emacs_like(mode) {
        gtk::gtk_widget_set_visible((*st).emacs_box.p(), TRUE);
        emacs_close_minibuffer(EditorTab::as_raw(tab));
        set_view_monospace(tab.view.ptr(), TRUE);
        gtk::gtk_text_view_set_overwrite(tab.view.ptr().cast(), FALSE);
    } else if mode == EDITOR_MODE_VIM {
        gtk::gtk_widget_set_visible((*st).vim_box.p(), TRUE);
        set_view_monospace(tab.view.ptr(), TRUE);
        vim_activate(EditorTab::as_raw(tab));
    } else {
        gtk::gtk_widget_set_visible((*st).np_box.p(), TRUE);
        gtk::gtk_text_view_set_overwrite(tab.view.ptr().cast(), FALSE);
    }

    editor_modes_update_status(EditorTab::as_raw(tab));
    editor_watch_sync_view(EditorTab::as_raw(tab));
    app_emit(app, APP_EVENT_STATUS_CHANGED);
}

/// The text written to tab's file (a Vim tab with 'fixeol' ends its last
/// line with a break the file did not have), g_malloc'd
///
/// # Safety
/// `tab` a tab.
pub unsafe extern "C" fn editor_tab_file_text(tab: *mut EditorTab) -> *mut c_char {
    let Some(tab) = tab_share(tab) else { return crate::glib::strdup(b"") };
    let tab = &tab;
    let lines = tab_buffer(EditorTab::as_raw(tab)).map(|b| {
        let (start, end) = b.bounds();
        crate::glib::strdup(b.text(&start, &end, true).as_bytes())
    }).unwrap_or_else(|| crate::glib::strdup(b""));
    let mut fb: &'static std::ffi::CStr = tab.final_break.get().unwrap_or(c"");
    if fb.is_empty() && *lines != 0 && tab.mode.get() == EDITOR_MODE_VIM
        && vim_fixeol_enabled(EditorTab::as_raw(tab)) != FALSE {
        // From now on the file ends with a break, for every view of it
        fb = text_encoding::line_break(tab.line_ending.get().map(std::ffi::CStr::to_bytes));
        tab.final_break.set(Some(fb));
        if let Some(app) = tab.app {
            for t in tab_ptrs(&app.editors) {
                if !t.is_null() && (*t).buffer.ptr() == tab.buffer.ptr() {
                    (*t).final_break.set(Some(fb));
                }
            }
        }
    }
    let text = glib::g_strconcat(lines, fb.as_ptr(), null::<c_char>());
    glib::g_free(lines.cast());
    text
}

fn watch_hook_auto_reload(tab: *mut EditorTab) -> bool {
    // SAFETY: NULL or a live editor tab of the watch
    unsafe {
        if tab.is_null() {
            return false;
        }
        if (*tab).mode.get() == EDITOR_MODE_VIM {
            return vim_autoread_enabled(tab) != FALSE;
        }
        if is_emacs_like((*tab).mode.get()) {
            return !mode_state(tab).is_null() && (*mode_state(tab)).emacs_auto_revert != FALSE;
        }
    }
    true
}

fn watch_hook_notify(tab: *mut EditorTab, msg: &str, is_error: bool) {
    let msg = crate::glib::cstring(msg.as_bytes());
    let msg = msg.as_ptr();
    // SAFETY: NULL or a live editor tab of the watch; msg a C string
    unsafe {
        if tab.is_null() {
            return;
        }
        if (*tab).mode.get() == EDITOR_MODE_VIM {
            if is_error {
                vim_echo_error(tab, &String::from_utf8_lossy(crate::glib::cstr(msg).unwrap_or_default()));
            } else {
                vim_echo(tab, &String::from_utf8_lossy(crate::glib::cstr(msg).unwrap_or_default()));
            }
        } else if is_emacs_like((*tab).mode.get()) {
            emacs_echo(tab, &String::from_utf8_lossy(crate::glib::cstr(msg).unwrap_or_default()));
        } else if let Some(app) = (*tab).app {
            app_notice(app, msg, FALSE);
        }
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

unsafe fn dispatch_key(app: App, tab: &Tab, st: *mut EditorModeState, keyval: c_uint,
                       state: gdk::GdkModifierType) -> Gboolean {
    let ctrl = (state & gdk::GDK_CONTROL_MASK) != 0;
    // Any other command restarts the C-l cycle (modifier presses do not count)
    if !is_modifier_key(keyval) && !(ctrl && is_key(keyval, gdk::GDK_KEY_l, gdk::GDK_KEY_L)) {
        (*st).emacs_recenter_step = 0;
    }
    // Likewise, C-SPC C-SPC only toggles the mark when pressed in a row
    if !is_modifier_key(keyval) && !(ctrl && is_key(keyval, gdk::GDK_KEY_space, gdk::GDK_KEY_at)) {
        (*st).emacs_last_set_mark = FALSE;
    }

    // C-u (universal-argument) in Emacs-like modes; vim keeps C-u for scrolling
    if is_emacs_like(tab.mode.get())
       && (*st).emacs_prefix == EMACS_PREFIX_NONE
       && (*st).org_prefix == ORG_PREFIX_NONE
       && ctrl
       && (state & gdk::GDK_ALT_MASK) == 0
       && is_key(keyval, gdk::GDK_KEY_u, gdk::GDK_KEY_U)
    {
        (*st).emacs_universal_arg = TRUE;
        emacs_echo(EditorTab::as_raw(tab), "C-u-");
        return TRUE;
    }

    // The debugger's keys (F5, F9, F10, F11...), the same in every mode
    if debug_handle_key(app, EditorTab::as_raw(tab), keyval, state) {
        return TRUE;
    }

    // Next / previous tab keys of the tab's mode that take no prefix (Vim and
    // Notepad Ctrl+PgDn / Ctrl+PgUp, Notepad Ctrl+Tab); gt and C-x <right>
    // go through the Vim engine and the Emacs C-x prefix
    if tab.mode.get() == EDITOR_MODE_VIM || tab.mode.get() == EDITOR_MODE_NOTEPAD {
        let style = if tab.mode.get() == EDITOR_MODE_VIM { VIM } else { NOTEPAD };
        let action = nav_keys_lookup(style, PREFIX_NONE, keyval, state, None);
        if action == TAB_NEXT || action == TAB_PREV {
            editor_modes_step_tab(EditorTab::as_raw(tab), if action == TAB_NEXT { 1 } else { -1 });
            return TRUE;
        }
    }

    if orgmode_editor_is_org(EditorTab::as_raw(tab)) != FALSE {
        if orgmode_editor_handle_key(app, EditorTab::as_raw(tab), keyval, state) != FALSE {
            return TRUE;
        }
        if tab.mode.get() == EDITOR_MODE_VIM {
            return vim_handle_key(EditorTab::as_raw(tab), keyval, state);
        }
        return emacs_handle_key(EditorTab::as_raw(tab), keyval, state);
    }

    if tab.mode.get() == EDITOR_MODE_EMACS {
        return emacs_handle_key(EditorTab::as_raw(tab), keyval, state);
    }
    if tab.mode.get() == EDITOR_MODE_VIM {
        return vim_handle_key(EditorTab::as_raw(tab), keyval, state);
    }
    notepad_handle_key(EditorTab::as_raw(tab), st, keyval, state)
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or a tab.
pub unsafe fn editor_modes_handle_key(app: App, tab: *mut EditorTab, keyval: c_uint,
                                                 _keycode: c_uint, state: gdk::GdkModifierType) -> Gboolean {
    let Some(tab) = tab_share(tab) else { return FALSE };
    let tab = &tab;
    if mode_state(EditorTab::as_raw(tab)).is_null() {
        return FALSE;
    }
    let st = state_of(tab);
    if code_complete_handle_key(EditorTab::as_raw(tab), keyval, state)
       || editor_fold_handle_key(EditorTab::as_raw(tab), keyval, state) != FALSE
       || editor_expand_handle_key(EditorTab::as_raw(tab), keyval, state) != FALSE
       || editor_latex_handle_key(EditorTab::as_raw(tab), keyval, state) != FALSE
    {
        return TRUE;
    }
    code_help_on_key(EditorTab::as_raw(tab), keyval);
    let was_c_u = (*st).emacs_universal_arg != FALSE;
    let handled = dispatch_key(app, tab, st, keyval, state);
    // The prefix argument lasts until a complete command (C-c . is two keys)
    if was_c_u
       && !is_modifier_key(keyval)
       && (*st).emacs_prefix == EMACS_PREFIX_NONE
       && (*st).org_prefix == ORG_PREFIX_NONE
    {
        (*st).emacs_universal_arg = FALSE;
    }
    handled
}

pub fn editor_modes_claims_key(app: App, keyval: c_uint, state: gdk::GdkModifierType)
                                                 -> Gboolean {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if app.window.ptr().is_null() || app.last_focused().is_null() {
            return FALSE;
        }
        let focus = gtk::gtk_window_get_focus(app.window.ptr().cast());
        let tab = app.last_focused();
        // Only the tab whose view has the focus (the pointer may be stale otherwise)
        if focus.is_null() || focus != (*tab).view.ptr() || mode_state(tab).is_null() {
            return FALSE;
        }
        (((*tab).mode.get() == EDITOR_MODE_VIM && vim_claims_key(tab, keyval, state) != FALSE)
         || editor_fold_claims_key(tab, keyval, state) != FALSE
         || editor_expand_claims_key(tab, keyval, state) != FALSE
         || orgmode_editor_claims_key(tab, keyval, state) != FALSE) as Gboolean
    }
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_modes_step_tab(tab: *mut EditorTab, step: c_int) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if tab.container.ptr().is_null() {
        return;
    }
    // The notebook holding the page now (a dragged tab changed notebook)
    let mut nb = gtk::gtk_widget_get_ancestor(tab.container.ptr(), gtk::gtk_notebook_get_type());
    if nb.is_null() {
        nb = tab.nb.ptr();
    }
    if let Some(app) = tab.app.filter(|_| !nb.is_null()) {
        focus_route_step_tab(app, nb.cast(), step, TRUE);
    }
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_modes_cancel_pending(tab: *mut EditorTab) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if mode_state(EditorTab::as_raw(tab)).is_null() {
        return;
    }
    let st = state_of(tab);
    let mut had = (*st).emacs_prefix != EMACS_PREFIX_NONE
                  || (*st).org_prefix != ORG_PREFIX_NONE
                  || (*st).emacs_universal_arg != FALSE;
    (*st).emacs_prefix = EMACS_PREFIX_NONE;
    (*st).org_prefix = ORG_PREFIX_NONE;
    (*st).emacs_universal_arg = FALSE;
    if tab.mode.get() == EDITOR_MODE_VIM && vim_cancel_pending(EditorTab::as_raw(tab)) != FALSE {
        had = false; // the Vim command line is cleared
    }
    if had {
        editor_mode_message(EditorTab::as_raw(tab), c"".as_ptr()); // "C-x-", "C-c-", "C-u-" go away
    }
}

/// Show msg in the bar of the tab's mode
///
/// # Safety
/// `tab` NULL or a tab, `msg` NULL or a string.
pub unsafe extern "C" fn editor_mode_message(tab: *mut EditorTab, msg: *const c_char) {
    message_str(tab, &String::from_utf8_lossy(crate::glib::cstr(msg).unwrap_or_default()));
}

/// editor_mode_message() of a Rust string (tab NULL or an editor tab)
pub fn message_str(tab: *mut EditorTab, msg: &str) {
    let Some(label) = with_state(tab, |s| {
        s.diag_shown = FALSE;
        s.np_status_label.clone()
    }) else {
        return;
    };
    let mode = tab_ref(tab).map_or(-1, |t| t.mode.get());
    if is_emacs_like(mode) {
        emacs_echo(tab, msg);
    } else if mode == EDITOR_MODE_VIM {
        vim_echo(tab, msg);
    } else if let Some(label) = label {
        editor_info_clear_diag_classes(label.upcast_ref());
        crate::test_hooks::label_set_text(&label, msg);
    }
}

/// editor_mode_message() of a C string literal (tab NULL or an editor tab)
pub fn mode_message(tab: *mut EditorTab, msg: &CStr) {
    message_str(tab, &msg.to_string_lossy());
}

/// The tab title is file_type_label_new(): the file-type icon, then the name
///
/// # Safety
/// `tab` a tab with its tab label.
pub unsafe extern "C" fn editor_tab_label_update(tab: *mut EditorTab) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    let image = gtk::gtk_widget_get_first_child(tab.tab_label.ptr());
    let label = gtk::gtk_widget_get_last_child(tab.tab_label.ptr());
    file_type_image_set(image, tab.name.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr), FALSE);
    let title = if !tab.is_buffer.get() && gtk::gtk_text_buffer_get_modified(tab.buffer.ptr()) != FALSE {
        crate::glib::g_strdup_printf(c"%s  \xe2\x80\xa2".as_ptr(), tab.name.cstring().as_deref()
            .map_or(std::ptr::null(), std::ffi::CStr::as_ptr))
    } else {
        glib::g_strdup(tab.name.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr))
    };
    gtk::gtk_label_set_text(label.cast(), title);
    glib::g_free(title.cast());
}
