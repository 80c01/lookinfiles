//! The editor modes' common part (editor/editor_modes.rs,
//! editor_modes_private.rs): the bars' CSS, a tab's mode state set up and
//! freed, the mode applied, the status bars of the three modes, the
//! operations they share (align, fill, case, indent, find, replace, go to
//! line, wrap), save as, the text written to the file, the file watch's
//! hooks and the keys dispatched to the mode of the tab.

use crate::code::code_intel::{code_intel_attach, code_intel_detach};
use crate::code::code_complete::{code_complete_attach, code_complete_handle_key};
use crate::code::code_help::{code_help_attach, code_help_on_key};
use crate::code::code_nav::{code_nav_goto_definition, code_nav_is_code};
use crate::core::app_events::{app_emit, app_notice, APP_EVENT_FILES_CHANGED, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{AppData, EditorMode, EditorTab};
use crate::core::remote_path::{remote_path_display, remote_path_parse};
use crate::core::text_encoding;
use crate::debug::debug_session::debug_handle_key;
use crate::editor::editor_block_cursor::{emacs_block_cursor_free, emacs_block_cursor_set};
use crate::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use crate::editor::editor_emacs::{emacs_build_ui, emacs_close_minibuffer, emacs_echo, emacs_handle_key};
use crate::editor::editor_expand::{editor_expand_claims_key, editor_expand_handle_key};
use crate::editor::editor_fold::{editor_fold_claims_key, editor_fold_handle_key};
use crate::editor::editor_info::{editor_info_clear_diag_classes, editor_info_forget, editor_info_get, editor_info_update_line_diag,
                                 EditorInfo};
use crate::editor::editor_latex::{editor_latex_attach, editor_latex_detach, editor_latex_handle_key};
use crate::editor::editor_modes_private::{connect, EditorModeState, EMACS_MINI_NONE, EMACS_PREFIX_NONE,
                                          ORG_PREFIX_NONE};
use crate::editor::editor_notepad::{notepad_build_ui, notepad_handle_key, notepad_reset};
use crate::editor::editor_org::{orgmode_editor_claims_key, orgmode_editor_handle_key, orgmode_editor_init,
                                orgmode_editor_is_org};
use crate::editor::editor_vim::{vim_activate, vim_autoread_enabled, vim_build_ui, vim_cancel_pending, vim_claims_key,
                                vim_cursor_get, vim_deactivate, vim_echo, vim_echo_error, vim_fixeol_enabled, vim_free,
                                vim_handle_key, vim_is_inserting};
use crate::editor::editor_watch::{editor_watch_retarget, editor_watch_set_hooks, editor_watch_sync_view,
                                  EditorWatchHooks};
use crate::editor::file_save::file_save_text;
use crate::explorer::nav_keys::{nav_keys_lookup, NOTEPAD, PREFIX_NONE, TAB_NEXT, TAB_PREV, VIM};
use crate::gettext::{ntr, tr};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::theme::fonts::fonts_zoom_percent;
use crate::theme::icons::file_type_image_set;
use crate::theme::text_style::{apply_buffer_language, set_view_monospace};
use crate::theme::theme::theme_add_css;
use crate::widgets::diff_gutter::diff_gutter_set_file;
use crate::widgets::focus_route::focus_route_step_tab;
use gtk4::ffi as gtk;
use gtk4::ffi::{GtkTextIter, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::pango::ffi::PangoEllipsizeMode;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

// Case changes (editor_modes.rs)
pub use crate::editor::editor_defs::{CASE_CAPITALIZE, CASE_LOWER, CASE_TOGGLE, CASE_UPPER};

unsafe fn iter() -> GtkTextIter {
    std::mem::zeroed()
}

unsafe fn state_of(tab: *mut EditorTab) -> *mut EditorModeState {
    (*tab).mode_state.cast()
}

fn is_emacs_like(mode: EditorMode) -> bool {
    mode == EDITOR_MODE_EMACS || mode == EDITOR_MODE_ORGMODE
}

/// g_strstrip() on a copy of s, freed with g_free
unsafe fn stripped_copy(s: *const c_char) -> *mut c_char {
    glib::g_strchomp(glib::g_strchug(glib::g_strdup(s)))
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

/// CSS for visual clones
///
/// # Safety
/// GTK initialized.
pub unsafe extern "C" fn editor_modes_load_css() {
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
    theme_add_css(CSS_DATA.as_ptr());
}

// Mode bars must never impose a minimum width on the editor tab: a label
// wider than the panel makes GTK lay the tab out wider than the visible
// area, which pushes the minimap out of the window.

/// Let a label shrink with an ellipsis (END for messages, MIDDLE for file names)
///
/// # Safety
/// `label` a GtkLabel.
pub unsafe extern "C" fn editor_bar_label_shrinkable(label: *mut GtkWidget, mode: PangoEllipsizeMode) {
    gtk::gtk_label_set_ellipsize(label.cast(), mode);
}

/// Wrap filler content (e.g. Emacs modeline dashes) so it is clipped
/// instead of requesting its full width
///
/// # Safety
/// `child` a widget without a parent.
pub unsafe extern "C" fn editor_bar_clip(child: *mut GtkWidget) -> *mut GtkWidget {
    let clip = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(clip.cast(), gtk::GTK_POLICY_EXTERNAL, gtk::GTK_POLICY_NEVER);
    gtk::gtk_scrolled_window_set_propagate_natural_height(clip.cast(), TRUE);
    gtk::gtk_widget_set_hexpand(clip, gtk::gtk_widget_get_hexpand(child));
    gtk::gtk_widget_set_can_target(clip, FALSE);
    gtk::gtk_scrolled_window_set_child(clip.cast(), child);
    clip
}

unsafe fn init_buffer_tags(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    let buffer = (*tab).buffer;
    let table = gtk::gtk_text_buffer_get_tag_table(buffer);
    if gtk::gtk_text_tag_table_lookup(table, c"align-left".as_ptr()).is_null() {
        for (name, just) in [
            (c"align-left", gtk::GTK_JUSTIFY_LEFT),
            (c"align-center", gtk::GTK_JUSTIFY_CENTER),
            (c"align-right", gtk::GTK_JUSTIFY_RIGHT),
            (c"align-fill", gtk::GTK_JUSTIFY_FILL),
        ] {
            gtk::gtk_text_buffer_create_tag(buffer, name.as_ptr(), c"justification".as_ptr(), just as c_int,
                                            null::<c_char>());
        }
    }
}

// ---------------------------------------------------------------------------
// Status Reporting & Helpers

/// The cursor of tab (the passive view's, the Vim cursor, else the insert mark)
unsafe fn cursor_iter(tab: *mut EditorTab) -> GtkTextIter {
    let mut it = iter();
    if (*tab).view_passive != FALSE && !(*tab).view_insert.is_null() {
        // Another view of the split file has the buffer's cursor
        gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, (*tab).view_insert);
    } else if (*tab).mode == EDITOR_MODE_VIM && !(*tab).mode_state.is_null() {
        vim_cursor_get(tab, &mut it); // not the selection end in visual mode
    } else {
        gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    }
    it
}

/// (line, column, percent, total lines) of the cursor
unsafe fn get_cursor_position(tab: *mut EditorTab) -> (c_int, c_int, c_int, c_int) {
    if tab.is_null() || (*tab).buffer.is_null() {
        return (1, 1, 0, 1);
    }
    let it = cursor_iter(tab);
    let line = gtk::gtk_text_iter_get_line(&it) + 1;
    let col = gtk::gtk_text_iter_get_line_offset(&it) + 1;
    let mut total_lines = gtk::gtk_text_buffer_get_line_count((*tab).buffer);
    if total_lines <= 1 {
        total_lines = 1;
    }
    let percent = ((line * 100) / total_lines).min(100);
    (line, col, percent, total_lines)
}

fn is_word_char(c: u32) -> bool {
    // SAFETY: a pure GLib function
    c == '_' as u32 || unsafe { glib::g_unichar_isalnum(c) } != FALSE
}

/// The identifier under the cursor, or NULL (free with g_free)
unsafe fn cursor_word(tab: *mut EditorTab) -> *mut c_char {
    if tab.is_null() || (*tab).buffer.is_null() {
        return null_mut();
    }
    let mut start = cursor_iter(tab);
    let mut end = start;
    while gtk::gtk_text_iter_starts_line(&start) == FALSE {
        let mut prev = start;
        gtk::gtk_text_iter_backward_char(&mut prev);
        if !is_word_char(gtk::gtk_text_iter_get_char(&prev)) {
            break;
        }
        start = prev;
    }
    while gtk::gtk_text_iter_ends_line(&end) == FALSE {
        if !is_word_char(gtk::gtk_text_iter_get_char(&end)) {
            break;
        }
        gtk::gtk_text_iter_forward_char(&mut end);
    }
    if gtk::gtk_text_iter_equal(&start, &end) != FALSE {
        return null_mut();
    }
    gtk::gtk_text_buffer_get_text((*tab).buffer, &start, &end, FALSE)
}

// ---------------------------------------------------------------------------
// Save As & File Writing

/// # Safety
/// `app` NULL or the application, `tab` NULL or a tab, `new_path` NULL or a
/// string.
pub unsafe extern "C" fn editor_save_tab_as(app: *mut AppData, tab: *mut EditorTab, new_path: *const c_char)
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
        let base_dir: *const c_char = if !(*tab).path.is_null() && *(*tab).path != 0 {
            (*tab).path
        } else if !app.is_null() {
            (*app).base_dir
        } else {
            c".".as_ptr()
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
        if (*tab).mode == EDITOR_MODE_EMACS {
            emacs_echo(tab, msg);
        } else if (*tab).mode == EDITOR_MODE_VIM {
            vim_echo(tab, msg);
        }
        glib::g_free(msg.cast());
        glib::g_free(text.cast());
        glib::g_free(full_path.cast());
        return FALSE;
    }

    glib::g_free(text.cast());
    glib::g_free((*tab).path.cast());
    glib::g_free((*tab).name.cast());

    (*tab).path = full_path;
    (*tab).name = glib::g_path_get_basename(full_path);
    diff_gutter_set_file((*tab).view, (*tab).path);
    gtk::gtk_text_buffer_set_modified((*tab).buffer, FALSE);
    editor_watch_retarget(tab);

    editor_tab_label_update(tab);
    if !app.is_null() {
        app_emit(app, APP_EVENT_FILES_CHANGED);
        app_emit(app, APP_EVENT_STATUS_CHANGED);
    }

    let line_count = gtk::gtk_text_buffer_get_line_count((*tab).buffer);
    let (mut b_start, mut b_end) = (iter(), iter());
    gtk::gtk_text_buffer_get_bounds((*tab).buffer, &mut b_start, &mut b_end);
    let char_count = gtk::gtk_text_iter_get_offset(&b_end);

    editor_modes_update_status(tab);
    if is_emacs_like((*tab).mode) {
        let shown = remote_path_display(app, (*tab).path);
        let msg = crate::glib::g_strdup_printf(c"Wrote %s".as_ptr(), shown);
        glib::g_free(shown.cast());
        emacs_echo(tab, msg);
        glib::g_free(msg.cast());
    } else if (*tab).mode == EDITOR_MODE_VIM {
        let msg = crate::glib::g_strdup_printf(c"\"%s\" %dL, %dB written".as_ptr(), (*tab).name, line_count,
                                               char_count);
        vim_echo(tab, msg);
        glib::g_free(msg.cast());
    } else {
        let msg = crate::glib::g_strdup_printf(tr("Saved to %s").as_ptr(), (*tab).name);
        editor_mode_message(tab, msg);
        glib::g_free(msg.cast());
    }
    TRUE
}

// ---------------------------------------------------------------------------
// Operations: Alignment, Formatting, Case, Indent, Search/Replace

/// The selection, else the cursor (both bounds there); TRUE with a selection
unsafe fn selection_or_cursor(tab: *mut EditorTab, start: &mut GtkTextIter, end: &mut GtkTextIter) -> bool {
    let has_sel = gtk::gtk_text_buffer_get_selection_bounds((*tab).buffer, start, end) != FALSE;
    if !has_sel {
        gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, start, gtk::gtk_text_buffer_get_insert((*tab).buffer));
        *end = *start;
    }
    has_sel
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_mode_align_text(tab: *mut EditorTab, just: gtk::GtkJustification, target_width: c_int) {
    if tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    init_buffer_tags(tab);
    let buffer = (*tab).buffer;

    let (mut start, mut end) = (iter(), iter());
    let has_sel = selection_or_cursor(tab, &mut start, &mut end);
    gtk::gtk_text_iter_set_line_offset(&mut start, 0);
    if !has_sel {
        end = start;
        gtk::gtk_text_iter_forward_to_line_end(&mut end);
    } else if gtk::gtk_text_iter_ends_line(&end) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut end);
    }

    // Remove previous alignment tags
    for name in [c"align-left", c"align-center", c"align-right", c"align-fill"] {
        gtk::gtk_text_buffer_remove_tag_by_name(buffer, name.as_ptr(), &start, &end);
    }

    let tag_name = if just == gtk::GTK_JUSTIFY_CENTER {
        c"align-center"
    } else if just == gtk::GTK_JUSTIFY_RIGHT {
        c"align-right"
    } else if just == gtk::GTK_JUSTIFY_FILL {
        c"align-fill"
    } else {
        c"align-left"
    };
    gtk::gtk_text_buffer_apply_tag_by_name(buffer, tag_name.as_ptr(), &start, &end);

    // Text-level formatting for center & right alignment
    if target_width > 0
       && (just == gtk::GTK_JUSTIFY_CENTER || just == gtk::GTK_JUSTIFY_RIGHT || just == gtk::GTK_JUSTIFY_LEFT)
    {
        gtk::gtk_text_buffer_begin_user_action(buffer);
        let start_line = gtk::gtk_text_iter_get_line(&start);
        let end_line = gtk::gtk_text_iter_get_line(&end);
        for l in start_line..=end_line {
            let mut l_start = iter();
            gtk::gtk_text_buffer_get_iter_at_line(buffer, &mut l_start, l);
            let mut l_end = l_start;
            gtk::gtk_text_iter_forward_to_line_end(&mut l_end);

            let raw = gtk::gtk_text_buffer_get_text(buffer, &l_start, &l_end, FALSE);
            let stripped = stripped_copy(raw);
            glib::g_free(raw.cast());

            let len = glib::g_utf8_strlen(stripped, -1) as c_int;
            if len > 0 {
                let pad = if just == gtk::GTK_JUSTIFY_CENTER {
                    if target_width > len { (target_width - len) / 2 } else { 0 }
                } else if just == gtk::GTK_JUSTIFY_RIGHT {
                    if target_width > len { target_width - len } else { 0 }
                } else {
                    0
                };
                let mut line_buf = vec![b' '; pad as usize];
                line_buf.extend_from_slice(bytes(stripped));
                gtk::gtk_text_buffer_delete(buffer, &mut l_start, &mut l_end);
                gtk::gtk_text_buffer_insert(buffer, &mut l_start, line_buf.as_ptr().cast(), line_buf.len() as c_int);
            }
            glib::g_free(stripped.cast());
        }
        gtk::gtk_text_buffer_end_user_action(buffer);
    }
}

/// TRUE when the text from a to b is only white space
unsafe fn blank_between(buffer: *mut gtk::GtkTextBuffer, a: &GtkTextIter, b: &GtkTextIter) -> bool {
    let line = gtk::gtk_text_buffer_get_text(buffer, a, b, FALSE);
    let s = stripped_copy(line);
    glib::g_free(line.cast());
    let blank = *s == 0;
    glib::g_free(s.cast());
    blank
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_mode_format_paragraph(tab: *mut EditorTab, target_width: c_int) {
    if tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    let buffer = (*tab).buffer;
    let target_width = if target_width <= 20 { 72 } else { target_width };

    let (mut start, mut end) = (iter(), iter());
    if !selection_or_cursor(tab, &mut start, &mut end) {
        // Find paragraph bounds
        while gtk::gtk_text_iter_is_start(&start) == FALSE {
            let prev = start;
            gtk::gtk_text_iter_backward_line(&mut start);
            if blank_between(buffer, &start, &prev) {
                start = prev;
                break;
            }
        }
        end = start;
        while gtk::gtk_text_iter_is_end(&end) == FALSE {
            let mut next = end;
            gtk::gtk_text_iter_forward_line(&mut next);
            if blank_between(buffer, &end, &next) {
                break;
            }
            end = next;
        }
    }

    let text = gtk::gtk_text_buffer_get_text(buffer, &start, &end, TRUE);
    let words = glib::g_strsplit_set(text, c" \t\r\n".as_ptr(), -1);
    glib::g_free(text.cast());

    let mut result: Vec<u8> = Vec::new();
    let mut cur_line_len: c_int = 0;
    let mut i = 0;
    while !(*words.add(i)).is_null() {
        let w = *words.add(i);
        i += 1;
        if *w == 0 {
            continue;
        }
        let wlen = glib::g_utf8_strlen(w, -1) as c_int;
        if cur_line_len == 0 {
            result.extend_from_slice(bytes(w));
            cur_line_len = wlen;
        } else if cur_line_len + 1 + wlen <= target_width {
            result.push(b' ');
            result.extend_from_slice(bytes(w));
            cur_line_len += 1 + wlen;
        } else {
            result.push(b'\n');
            result.extend_from_slice(bytes(w));
            cur_line_len = wlen;
        }
    }
    glib::g_strfreev(words);

    gtk::gtk_text_buffer_begin_user_action(buffer);
    gtk::gtk_text_buffer_delete(buffer, &mut start, &mut end);
    gtk::gtk_text_buffer_insert(buffer, &mut start, result.as_ptr().cast(), result.len() as c_int);
    gtk::gtk_text_buffer_end_user_action(buffer);
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_mode_change_case(tab: *mut EditorTab, mode: c_int) {
    if tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    let buffer = (*tab).buffer;

    let (mut start, mut end) = (iter(), iter());
    if !selection_or_cursor(tab, &mut start, &mut end) {
        gtk::gtk_text_iter_forward_word_end(&mut end);
    }

    let text = gtk::gtk_text_buffer_get_text(buffer, &start, &end, TRUE);
    if text.is_null() || *text == 0 {
        glib::g_free(text.cast());
        return;
    }

    let mut out: Vec<u8> = Vec::new();
    let mut first_word = true;
    let mut p: *const c_char = text;
    while *p != 0 {
        let mut c = glib::g_utf8_get_char(p);
        if mode == CASE_LOWER {
            c = glib::g_unichar_tolower(c);
        } else if mode == CASE_UPPER {
            c = glib::g_unichar_toupper(c);
        } else if mode == CASE_TOGGLE {
            if glib::g_unichar_islower(c) != FALSE {
                c = glib::g_unichar_toupper(c);
            } else if glib::g_unichar_isupper(c) != FALSE {
                c = glib::g_unichar_tolower(c);
            }
        } else if mode == CASE_CAPITALIZE {
            if glib::g_unichar_isalpha(c) != FALSE {
                c = if first_word { glib::g_unichar_toupper(c) } else { glib::g_unichar_tolower(c) };
                first_word = false;
            } else {
                first_word = true;
            }
        }
        let mut buf = [0u8; 6];
        let n = glib::g_unichar_to_utf8(c, buf.as_mut_ptr().cast()) as usize;
        out.extend_from_slice(&buf[..n]);
        p = glib::g_utf8_find_next_char(p, null()); // (valid UTF-8: g_utf8_next_char)
    }

    gtk::gtk_text_buffer_begin_user_action(buffer);
    gtk::gtk_text_buffer_delete(buffer, &mut start, &mut end);
    gtk::gtk_text_buffer_insert(buffer, &mut start, out.as_ptr().cast(), out.len() as c_int);
    gtk::gtk_text_buffer_end_user_action(buffer);
    glib::g_free(text.cast());
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_mode_indent_selection(tab: *mut EditorTab, unindent: Gboolean) {
    if tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    let buffer = (*tab).buffer;

    let (mut start, mut end) = (iter(), iter());
    selection_or_cursor(tab, &mut start, &mut end);
    let mut s_line = gtk::gtk_text_iter_get_line(&start);
    let mut e_line = gtk::gtk_text_iter_get_line(&end);
    if e_line < s_line {
        std::mem::swap(&mut s_line, &mut e_line);
    }

    gtk::gtk_text_buffer_begin_user_action(buffer);
    for l in s_line..=e_line {
        let mut it = iter();
        gtk::gtk_text_buffer_get_iter_at_line(buffer, &mut it, l);
        if unindent != FALSE {
            let mut cut_end = it;
            let mut count = 0;
            while count < 4 && gtk::gtk_text_iter_ends_line(&cut_end) == FALSE {
                let c = gtk::gtk_text_iter_get_char(&cut_end);
                if c == ' ' as u32 {
                    gtk::gtk_text_iter_forward_char(&mut cut_end);
                    count += 1;
                } else if c == '\t' as u32 {
                    gtk::gtk_text_iter_forward_char(&mut cut_end);
                    break;
                } else {
                    break;
                }
            }
            if count > 0 || gtk::gtk_text_iter_equal(&it, &cut_end) == FALSE {
                gtk::gtk_text_buffer_delete(buffer, &mut it, &mut cut_end);
            }
        } else {
            gtk::gtk_text_buffer_insert(buffer, &mut it, c"    ".as_ptr(), 4);
        }
    }
    gtk::gtk_text_buffer_end_user_action(buffer);
}

/// Select the match and scroll to it
unsafe fn show_match(tab: *mut EditorTab, ms: &GtkTextIter, me: &GtkTextIter) {
    gtk::gtk_text_buffer_select_range((*tab).buffer, ms, me);
    let mut at = *ms;
    gtk::gtk_text_view_scroll_to_iter((*tab).view.cast(), &mut at, 0.1, TRUE, 0.0, 0.5);
}

/// # Safety
/// `tab` NULL or a tab, `query` NULL or a string.
pub unsafe extern "C" fn editor_mode_find_next(tab: *mut EditorTab, query: *const c_char, forward: Gboolean,
                                               wrap: Gboolean) -> Gboolean {
    if tab.is_null() || (*tab).buffer.is_null() || query.is_null() || *query == 0 {
        return FALSE;
    }
    let buffer = (*tab).buffer;
    let (mut ms, mut me) = (iter(), iter());
    let (mut sel_start, mut sel_end) = (iter(), iter());
    let has_sel = gtk::gtk_text_buffer_get_selection_bounds(buffer, &mut sel_start, &mut sel_end) != FALSE;
    let flags = gtk::GTK_TEXT_SEARCH_TEXT_ONLY;

    if forward != FALSE {
        let mut cursor = if has_sel { sel_end } else { sel_start };
        if !has_sel {
            gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut cursor, gtk::gtk_text_buffer_get_insert(buffer));
        }
        if gtk::gtk_text_iter_forward_search(&cursor, query, flags, &mut ms, &mut me, null()) != FALSE {
            show_match(tab, &ms, &me);
            return TRUE;
        }
        if wrap != FALSE {
            let mut start = iter();
            gtk::gtk_text_buffer_get_start_iter(buffer, &mut start);
            if gtk::gtk_text_iter_forward_search(&start, query, flags, &mut ms, &mut me, &cursor) != FALSE {
                show_match(tab, &ms, &me);
                return TRUE;
            }
        }
    } else {
        let mut cursor = if has_sel { sel_start } else { sel_end };
        if !has_sel {
            gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut cursor, gtk::gtk_text_buffer_get_insert(buffer));
        }
        if gtk::gtk_text_iter_backward_search(&cursor, query, flags, &mut ms, &mut me, null()) != FALSE {
            show_match(tab, &ms, &me);
            return TRUE;
        }
        if wrap != FALSE {
            let mut end = iter();
            gtk::gtk_text_buffer_get_end_iter(buffer, &mut end);
            if gtk::gtk_text_iter_backward_search(&end, query, flags, &mut ms, &mut me, &cursor) != FALSE {
                show_match(tab, &ms, &me);
                return TRUE;
            }
        }
    }
    FALSE
}

/// Replace the text from a to b with replacement, as one user action
unsafe fn replace_range(tab: *mut EditorTab, a: &mut GtkTextIter, b: &mut GtkTextIter, replacement: *const c_char) {
    let buffer = (*tab).buffer;
    gtk::gtk_text_buffer_begin_user_action(buffer);
    gtk::gtk_text_buffer_delete(buffer, a, b);
    gtk::gtk_text_buffer_insert(buffer, a, replacement, -1);
    gtk::gtk_text_buffer_end_user_action(buffer);
}

/// # Safety
/// `tab` NULL or a tab, `query` and `replacement` NULL or strings.
pub unsafe extern "C" fn editor_mode_replace(tab: *mut EditorTab, query: *const c_char, replacement: *const c_char,
                                             replace_all: Gboolean) -> c_int {
    if tab.is_null() || (*tab).buffer.is_null() || query.is_null() || *query == 0 {
        return 0;
    }
    let replacement = if replacement.is_null() { c"".as_ptr() } else { replacement };
    let buffer = (*tab).buffer;

    if replace_all == FALSE {
        let (mut sel_start, mut sel_end) = (iter(), iter());
        if gtk::gtk_text_buffer_get_selection_bounds(buffer, &mut sel_start, &mut sel_end) != FALSE {
            let sel_text = gtk::gtk_text_buffer_get_text(buffer, &sel_start, &sel_end, FALSE);
            let same = glib::g_strcmp0(sel_text, query) == 0;
            glib::g_free(sel_text.cast());
            if same {
                replace_range(tab, &mut sel_start, &mut sel_end, replacement);
                editor_mode_find_next(tab, query, TRUE, TRUE);
                return 1;
            }
        }
        if editor_mode_find_next(tab, query, TRUE, TRUE) != FALSE
           && gtk::gtk_text_buffer_get_selection_bounds(buffer, &mut sel_start, &mut sel_end) != FALSE
        {
            replace_range(tab, &mut sel_start, &mut sel_end, replacement);
            editor_mode_find_next(tab, query, TRUE, TRUE);
            return 1;
        }
        return 0;
    }

    // Replace all occurrences
    let mut count = 0;
    gtk::gtk_text_buffer_begin_user_action(buffer);
    let mut it = iter();
    gtk::gtk_text_buffer_get_start_iter(buffer, &mut it);
    let (mut m_start, mut m_end) = (iter(), iter());
    while gtk::gtk_text_iter_forward_search(&it, query, gtk::GTK_TEXT_SEARCH_TEXT_ONLY, &mut m_start, &mut m_end,
                                            null())
          != FALSE
    {
        gtk::gtk_text_buffer_delete(buffer, &mut m_start, &mut m_end);
        gtk::gtk_text_buffer_insert(buffer, &mut m_start, replacement, -1);
        count += 1;
        it = m_start;
        if gtk::gtk_text_iter_is_end(&it) != FALSE {
            break;
        }
    }
    gtk::gtk_text_buffer_end_user_action(buffer);
    count
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_mode_goto_line(tab: *mut EditorTab, line: c_int) {
    if tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    let total = gtk::gtk_text_buffer_get_line_count((*tab).buffer);
    let line = line.max(1).min(total);
    let mut it = iter();
    gtk::gtk_text_buffer_get_iter_at_line((*tab).buffer, &mut it, line - 1);
    gtk::gtk_text_buffer_place_cursor((*tab).buffer, &it);
    gtk::gtk_text_view_scroll_to_iter((*tab).view.cast(), &mut it, 0.2, TRUE, 0.0, 0.5);
    editor_modes_update_status(tab);
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_mode_get_wrap(tab: *mut EditorTab) -> Gboolean {
    if tab.is_null() || (*tab).view.is_null() {
        return FALSE;
    }
    (gtk::gtk_text_view_get_wrap_mode((*tab).view.cast()) != gtk::GTK_WRAP_NONE) as Gboolean
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_mode_toggle_wrap(tab: *mut EditorTab) -> Gboolean {
    if tab.is_null() || (*tab).view.is_null() {
        return FALSE;
    }
    let wrap = editor_mode_get_wrap(tab) == FALSE;
    gtk::gtk_text_view_set_wrap_mode((*tab).view.cast(), if wrap { gtk::GTK_WRAP_WORD_CHAR } else { gtk::GTK_WRAP_NONE });
    wrap as Gboolean
}

// ---------------------------------------------------------------------------
// The status bars

// Line ending in each mode's words: Notepad's, Emacs' mnemonic, Vim's 'fileformat'
const EOL_NOTEPAD: usize = 0;
const EOL_EMACS: usize = 1;
const EOL_VIM: usize = 2;

/// The line ending's name in style's words (a static or translated string)
unsafe fn eol_label(tab: *mut EditorTab, style: usize) -> std::ffi::CString {
    const NAMES: [[&str; 3]; 3] = [["Unix (LF)", "Windows (CRLF)", "Mac (CR)"], [":", "\\", "/"], ["unix", "dos", "mac"]];
    let le = (*tab).line_ending;
    let kind = if glib::g_strcmp0(le, c"Windows (CRLF)".as_ptr()) == 0 {
        1
    } else if glib::g_strcmp0(le, c"Mac (CR)".as_ptr()) == 0 {
        2
    } else {
        0
    };
    if style == EOL_NOTEPAD {
        tr(NAMES[style][kind])
    } else {
        cstring(NAMES[style][kind].as_bytes().to_vec())
    }
}

unsafe fn set_text(label: *mut GtkWidget, text: &[u8]) {
    let c = cstring(text.to_vec());
    gtk::gtk_label_set_text(label.cast(), c.as_ptr());
}

/// Notepad: "⎇ main   src/main.c •" on the left, "Ln 3, Col 7 | 100% | C |
/// Unix (LF) | UTF-8 | clangd: 1 error" on the right
unsafe fn notepad_update_status(tab: *mut EditorTab, st: *mut EditorModeState, info: &EditorInfo, line: c_int,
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
    set_text((*st).np_file_label, &file);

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
    set_text((*st).np_info_label, &text);
}

/// Emacs: "-U:**-  src/main.c   Top (0%)  L3 C7  Git-main  (C clangd Flymake[1 0])"
unsafe fn emacs_update_status(tab: *mut EditorTab, st: *mut EditorModeState, info: &EditorInfo, line: c_int,
                              col: c_int, percent: c_int, modified: bool) {
    let mut flag = b"-U".to_vec();
    flag.extend_from_slice(eol_label(tab, EOL_EMACS).as_bytes());
    flag.extend_from_slice(if modified { b"**" } else { b"--" });
    flag.extend_from_slice(b"- ");
    set_text((*st).emacs_ml_status, &flag);

    let bufname = match &info.relpath {
        Some(relpath) => relpath.as_slice(),
        None => crate::glib::cstr((*tab).name).unwrap_or(b"*scratch*"),
    };
    set_text((*st).emacs_ml_bufname, bufname);

    let pos_str = if percent <= 0 {
        "Top"
    } else if percent >= 100 {
        "Bot"
    } else {
        "All"
    };
    set_text((*st).emacs_ml_pos, format!("{pos_str} ({percent}%)").as_bytes());
    set_text((*st).emacs_ml_linecol, format!("L{line} C{col}").as_bytes());

    let mut vc: Vec<u8> = Vec::new();
    if let Some(branch) = &info.branch {
        vc.extend_from_slice(b"Git-");
        vc.extend_from_slice(branch);
    }
    set_text((*st).emacs_ml_vc, &vc);
    gtk::gtk_widget_set_visible((*st).emacs_ml_vc, info.branch.is_some() as Gboolean);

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
    set_text((*st).emacs_ml_modes, &modes);
}

/// Vim, as an airline statusline: "NORMAL  ᚠ main  src/main.c [+]" on the
/// left, "word  c  utf-8[unix]    42% ☰   42/100 ㏑ :  7" on the right
unsafe fn vim_update_status(tab: *mut EditorTab, st: *mut EditorModeState, info: &EditorInfo, line: c_int, col: c_int,
                            percent: c_int, total: c_int, modified: bool) {
    let mut file: Vec<u8> = Vec::new();
    if let Some(branch) = &info.branch {
        file.extend_from_slice(" ᚠ ".as_bytes());
        file.extend_from_slice(branch);
        file.extend_from_slice(b"  ");
    }
    if let Some(relpath) = &info.relpath {
        file.extend_from_slice(relpath);
    } else if !(*tab).name.is_null() {
        file.extend_from_slice(bytes((*tab).name));
    } else {
        file.extend_from_slice(b"[No Name]");
    }
    if modified {
        file.extend_from_slice(b" [+]");
    }
    set_text((*st).vim_sl_file, &file);

    let mut text: Vec<u8> = Vec::new();
    if let (true, Some(backend)) = (info.server, &info.backend) {
        text.extend_from_slice(backend);
        text.extend_from_slice(b"  ");
    }
    if info.errors > 0 || info.warnings > 0 {
        text.extend_from_slice(format!("E:{} W:{}  ", info.errors, info.warnings).as_bytes());
    }
    let word = cursor_word(tab);
    if !word.is_null() {
        text.extend_from_slice(bytes(word));
        text.extend_from_slice(b"  ");
        glib::g_free(word.cast());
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
    set_text((*st).vim_sl_info, &text);

    set_text((*st).vim_sl_ruler, format!("{percent:3}% ☰ {line:4}/{total} ㏑ :{col:3}").as_bytes());
}

unsafe fn update_line_diagnostic(tab: *mut EditorTab, st: *mut EditorModeState, line_zero: c_int) {
    if is_emacs_like((*tab).mode) {
        if (*st).emacs_mini_mode == EMACS_MINI_NONE
           && (*st).emacs_prefix == EMACS_PREFIX_NONE
           && (*st).org_prefix == ORG_PREFIX_NONE
        {
            editor_info_update_line_diag((*st).app, tab, borrow_label((*st).emacs_mb_echo).as_deref(), "", line_zero,
                                         Some(&mut (*st).diag_shown));
        }
    } else if (*tab).mode == EDITOR_MODE_VIM {
        if !(!(*st).vim_cl_entry.is_null() && gtk::gtk_widget_get_visible((*st).vim_cl_entry) != FALSE)
           && (*st).vim_echo_sticky == FALSE
           && (*st).vim_ctrl_w == FALSE
        {
            editor_info_update_line_diag((*st).app, tab, borrow_label((*st).vim_cl_echo).as_deref(), "", line_zero,
                                         Some(&mut (*st).diag_shown));
        }
    } else if (*st).np_chord_k == FALSE {
        editor_info_update_line_diag((*st).app, tab, borrow_label((*st).np_status_label).as_deref(),
                                     &tr("Ready").to_string_lossy(), line_zero, Some(&mut (*st).diag_shown));
    }
}

/// The label p (NULL: None), borrowed
unsafe fn borrow_label(p: *mut gtk::GtkWidget) -> Option<gtk4::glib::translate::Borrowed<gtk4::Label>> {
    (!p.is_null()).then(|| gtk4::glib::translate::from_glib_borrow(p.cast::<gtk::GtkLabel>()))
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_modes_update_status(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).mode_state.is_null() {
        return;
    }
    let st = state_of(tab);
    let (line, col, percent, total) = get_cursor_position(tab);
    let modified = gtk::gtk_text_buffer_get_modified((*tab).buffer) != FALSE;
    let info: EditorInfo = editor_info_get((*st).app, tab);

    if !(*st).np_info_label.is_null() {
        notepad_update_status(tab, st, &info, line, col, modified);
    }
    if !(*st).emacs_modeline.is_null() {
        emacs_update_status(tab, st, &info, line, col, percent, modified);
    }
    if !(*st).vim_statusline.is_null() {
        vim_update_status(tab, st, &info, line, col, percent, total, modified);
    }
    update_line_diagnostic(tab, st, line - 1);
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_modes_refresh_bars(app: *mut AppData) {
    let mut l = if app.is_null() { null_mut() } else { (*app).editors };
    while !l.is_null() {
        editor_modes_update_status((*l).data.cast());
        l = (*l).next;
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_modes_refresh_git(app: *mut AppData) {
    let mut l = if app.is_null() { null_mut() } else { (*app).editors };
    while !l.is_null() {
        editor_info_forget((*l).data.cast());
        l = (*l).next;
    }
    editor_modes_refresh_bars(app);
}

unsafe extern "C" fn on_tab_buffer_changed(_buffer: *mut gtk::GtkTextBuffer, user_data: *mut c_void) {
    editor_modes_update_status(user_data.cast());
}

unsafe extern "C" fn on_tab_cursor_moved(_object: *mut c_void, _pspec: *mut c_void, user_data: *mut c_void) {
    editor_modes_update_status(user_data.cast());
}

// ---------------------------------------------------------------------------
// Tab Initialization & Mode Setup

/// Ctrl+Click: go to the definition of the identifier clicked (all modes)
unsafe extern "C" fn on_view_ctrl_click(gesture: *mut gtk::GtkGestureClick, n_press: c_int, x: f64, y: f64,
                                        data: *mut c_void) {
    let tab: *mut EditorTab = data.cast();
    let mods = gtk::gtk_event_controller_get_current_event_state(gesture.cast());
    if n_press != 1
       || (mods & gdk::GDK_CONTROL_MASK) == 0
       || (mods & (gdk::GDK_SHIFT_MASK | gdk::GDK_ALT_MASK)) != 0
       || code_nav_is_code(tab) == FALSE
    {
        return;
    }
    let view: *mut gtk::GtkTextView = (*tab).view.cast();
    let (mut bx, mut by) = (0, 0);
    gtk::gtk_text_view_window_to_buffer_coords(view, gtk::GTK_TEXT_WINDOW_WIDGET, x as c_int, y as c_int, &mut bx,
                                               &mut by);
    let mut it = iter();
    if gtk::gtk_text_view_get_iter_at_location(view, &mut it, bx, by) == FALSE {
        return;
    }
    // The text view must not start a selection
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    gtk::gtk_text_buffer_place_cursor((*tab).buffer, &it);
    gtk::gtk_widget_grab_focus((*tab).view);
    code_nav_goto_definition((*tab).app, tab, FALSE, Some(editor_mode_message));
}

unsafe extern "C" fn can_auto_complete(tab: *mut EditorTab) -> Gboolean {
    if tab.is_null() || (*tab).mode == EDITOR_MODE_ORGMODE {
        return FALSE;
    }
    if (*tab).mode == EDITOR_MODE_VIM {
        return vim_is_inserting(tab);
    }
    TRUE
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or a tab with its view,
/// buffer and container.
pub unsafe extern "C" fn editor_modes_init_tab(app: *mut AppData, tab: *mut EditorTab) {
    if tab.is_null() {
        return;
    }
    editor_modes_load_css();

    let st: *mut EditorModeState = glib::g_malloc0(std::mem::size_of::<EditorModeState>()).cast();
    (*st).tab = tab;
    (*st).app = app;
    (*tab).mode_state = st.cast();

    init_buffer_tags(tab);

    notepad_build_ui(tab, st);
    emacs_build_ui(tab, st);
    vim_build_ui(tab, st);
    // Add all 3 boxes to tab container
    gtk::gtk_box_append((*tab).container.cast(), (*st).np_box);
    gtk::gtk_box_append((*tab).container.cast(), (*st).emacs_box);
    gtk::gtk_box_append((*tab).container.cast(), (*st).vim_box);

    // Hide the old static status line if present
    if !(*tab).status_bar.is_null() {
        gtk::gtk_widget_set_visible((*tab).status_bar, FALSE);
    }

    // Connect text buffer changes for live status update
    let buffer: *mut c_void = (*tab).buffer.cast();
    connect(buffer, c"changed", on_tab_buffer_changed as *const (), tab.cast(), 0);
    connect(buffer, c"notify::cursor-position", on_tab_cursor_moved as *const (), tab.cast(), 0);
    connect(buffer, c"modified-changed", on_tab_buffer_changed as *const (), tab.cast(), 0);
    orgmode_editor_init(tab);

    let ctrl_click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(ctrl_click.cast(), gdk::GDK_BUTTON_PRIMARY as c_uint);
    gtk::gtk_event_controller_set_propagation_phase(ctrl_click.cast(), gtk::GTK_PHASE_CAPTURE);
    connect(ctrl_click.cast(), c"pressed", on_view_ctrl_click as *const (), tab.cast(), 0);
    gtk::gtk_widget_add_controller((*tab).view, ctrl_click.cast());
    code_help_attach(app, tab, Some(editor_mode_message));
    code_complete_attach(app, tab, Some(can_auto_complete));
    editor_latex_attach(tab);
    code_intel_attach(app, tab);

    // Apply initial mode
    editor_modes_apply_mode(app, tab, (*tab).mode);
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_modes_free_tab(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).mode_state.is_null() {
        return;
    }
    let st = state_of(tab);
    code_intel_detach((*st).app, tab);
    editor_latex_detach(tab);
    emacs_block_cursor_free(tab);
    glib::g_free((*st).emacs_last_search.cast());
    glib::g_free((*st).emacs_qr_find.cast());
    glib::g_free((*st).emacs_qr_rep.cast());
    vim_free(tab);
    glib::g_free((*st).emacs_prompt_data.cast());
    if !(*st).emacs_completions.is_null() {
        glib::g_ptr_array_unref((*st).emacs_completions);
    }
    if !(*st).emacs_is_steps.is_null() {
        glib::g_array_unref((*st).emacs_is_steps);
    }
    glib::g_free(st.cast());
    (*tab).mode_state = null_mut();
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or a tab.
pub unsafe extern "C" fn editor_modes_apply_mode(app: *mut AppData, tab: *mut EditorTab, mode: EditorMode) {
    if tab.is_null() || (*tab).mode_state.is_null() {
        return;
    }
    let st = state_of(tab);
    (*tab).mode = mode;
    if mode == EDITOR_MODE_ORGMODE {
        (*tab).text_mode = FALSE;
    }

    // Hide all mode boxes initially
    notepad_reset(tab);
    gtk::gtk_widget_set_visible((*st).np_box, FALSE);
    gtk::gtk_widget_set_visible((*st).emacs_box, FALSE);
    gtk::gtk_widget_set_visible((*st).vim_box, FALSE);
    if mode != EDITOR_MODE_VIM {
        vim_deactivate(tab);
    }

    emacs_block_cursor_set(tab, is_emacs_like(mode) as Gboolean);
    // Org highlighting follows Org editing (M-x org-mode / text-mode)
    let lang_name =
        if !(*tab).path.is_null() { glib::g_path_get_basename((*tab).path) } else { glib::g_strdup((*tab).name) };
    apply_buffer_language((*tab).buffer, lang_name, orgmode_editor_is_org(tab));
    glib::g_free(lang_name.cast());
    if is_emacs_like(mode) {
        gtk::gtk_widget_set_visible((*st).emacs_box, TRUE);
        emacs_close_minibuffer(tab);
        set_view_monospace((*tab).view, TRUE);
        gtk::gtk_text_view_set_overwrite((*tab).view.cast(), FALSE);
    } else if mode == EDITOR_MODE_VIM {
        gtk::gtk_widget_set_visible((*st).vim_box, TRUE);
        set_view_monospace((*tab).view, TRUE);
        vim_activate(tab);
    } else {
        gtk::gtk_widget_set_visible((*st).np_box, TRUE);
        gtk::gtk_text_view_set_overwrite((*tab).view.cast(), FALSE);
    }

    editor_modes_update_status(tab);
    editor_watch_sync_view(tab);
    if !app.is_null() {
        app_emit(app, APP_EVENT_STATUS_CHANGED);
    }
}

/// A write of tab ends its last line with a break the file did not have
unsafe fn fixes_final_break(tab: *mut EditorTab) -> bool {
    !tab.is_null() && (*tab).mode == EDITOR_MODE_VIM && vim_fixeol_enabled(tab) != FALSE
}

/// # Safety
/// `tab` a tab.
pub unsafe extern "C" fn editor_tab_file_text(tab: *mut EditorTab) -> *mut c_char {
    let (mut start, mut end) = (iter(), iter());
    gtk::gtk_text_buffer_get_bounds((*tab).buffer, &mut start, &mut end);
    let lines = gtk::gtk_text_buffer_get_text((*tab).buffer, &start, &end, TRUE);
    let mut fb: *const c_char = if (*tab).final_break.is_null() { c"".as_ptr() } else { (*tab).final_break };
    if *fb == 0 && *lines != 0 && fixes_final_break(tab) {
        // From now on the file ends with a break, for every view of it
        fb = text_encoding::line_break(crate::glib::cstr((*tab).line_ending)).as_ptr();
        (*tab).final_break = fb;
        if !(*tab).app.is_null() {
            let mut l = (*(*tab).app).editors;
            while !l.is_null() {
                let t: *mut EditorTab = (*l).data.cast();
                if !t.is_null() && (*t).buffer == (*tab).buffer {
                    (*t).final_break = fb;
                }
                l = (*l).next;
            }
        }
    }
    let text = glib::g_strconcat(lines, fb, null::<c_char>());
    glib::g_free(lines.cast());
    text
}

unsafe extern "C" fn watch_hook_auto_reload(tab: *mut EditorTab) -> Gboolean {
    if tab.is_null() {
        return FALSE;
    }
    if (*tab).mode == EDITOR_MODE_VIM {
        return vim_autoread_enabled(tab);
    }
    if is_emacs_like((*tab).mode) {
        return (!(*tab).mode_state.is_null() && (*state_of(tab)).emacs_auto_revert != FALSE) as Gboolean;
    }
    TRUE
}

unsafe extern "C" fn watch_hook_notify(tab: *mut EditorTab, msg: *const c_char, is_error: Gboolean) {
    if tab.is_null() || msg.is_null() {
        return;
    }
    if (*tab).mode == EDITOR_MODE_VIM {
        if is_error != FALSE {
            vim_echo_error(tab, msg);
        } else {
            vim_echo(tab, msg);
        }
    } else if is_emacs_like((*tab).mode) {
        emacs_echo(tab, msg);
    } else if !(*tab).app.is_null() {
        app_notice((*tab).app, msg, FALSE);
    }
}

static HOOKS: EditorWatchHooks =
    EditorWatchHooks { auto_reload: Some(watch_hook_auto_reload), notify: Some(watch_hook_notify) };

/// # Safety
/// Called on the GTK thread.
pub unsafe extern "C" fn editor_modes_init_watch_hooks() {
    editor_watch_set_hooks(&HOOKS);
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

unsafe fn dispatch_key(app: *mut AppData, tab: *mut EditorTab, st: *mut EditorModeState, keyval: c_uint,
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
    if is_emacs_like((*tab).mode)
       && (*st).emacs_prefix == EMACS_PREFIX_NONE
       && (*st).org_prefix == ORG_PREFIX_NONE
       && ctrl
       && (state & gdk::GDK_ALT_MASK) == 0
       && is_key(keyval, gdk::GDK_KEY_u, gdk::GDK_KEY_U)
    {
        (*st).emacs_universal_arg = TRUE;
        emacs_echo(tab, c"C-u-".as_ptr());
        return TRUE;
    }

    // The debugger's keys (F5, F9, F10, F11...), the same in every mode
    if debug_handle_key(app, tab, keyval, state) != FALSE {
        return TRUE;
    }

    // Next / previous tab keys of the tab's mode that take no prefix (Vim and
    // Notepad Ctrl+PgDn / Ctrl+PgUp, Notepad Ctrl+Tab); gt and C-x <right>
    // go through the Vim engine and the Emacs C-x prefix
    if (*tab).mode == EDITOR_MODE_VIM || (*tab).mode == EDITOR_MODE_NOTEPAD {
        let style = if (*tab).mode == EDITOR_MODE_VIM { VIM } else { NOTEPAD };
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
        if (*tab).mode == EDITOR_MODE_VIM {
            return vim_handle_key(tab, st, keyval, state);
        }
        return emacs_handle_key(tab, st, keyval, state);
    }

    if (*tab).mode == EDITOR_MODE_EMACS {
        return emacs_handle_key(tab, st, keyval, state);
    }
    if (*tab).mode == EDITOR_MODE_VIM {
        return vim_handle_key(tab, st, keyval, state);
    }
    notepad_handle_key(tab, st, keyval, state)
}

/// # Safety
/// `app` NULL or the application, `tab` NULL or a tab.
pub unsafe extern "C" fn editor_modes_handle_key(app: *mut AppData, tab: *mut EditorTab, keyval: c_uint,
                                                 _keycode: c_uint, state: gdk::GdkModifierType) -> Gboolean {
    if tab.is_null() || (*tab).mode_state.is_null() {
        return FALSE;
    }
    let st = state_of(tab);
    if code_complete_handle_key(tab, keyval, state) != FALSE
       || editor_fold_handle_key(tab, keyval, state) != FALSE
       || editor_expand_handle_key(tab, keyval, state) != FALSE
       || editor_latex_handle_key(tab, keyval, state) != FALSE
    {
        return TRUE;
    }
    code_help_on_key(tab, keyval);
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

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_modes_claims_key(app: *mut AppData, keyval: c_uint, state: gdk::GdkModifierType)
                                                 -> Gboolean {
    if app.is_null() || (*app).window.is_null() || (*app).last_focused_editor.is_null() {
        return FALSE;
    }
    let focus = gtk::gtk_window_get_focus((*app).window.cast());
    let tab = (*app).last_focused_editor;
    // Only the tab whose view has the focus (the pointer may be stale otherwise)
    if focus.is_null() || focus != (*tab).view || (*tab).mode_state.is_null() {
        return FALSE;
    }
    (((*tab).mode == EDITOR_MODE_VIM && vim_claims_key(tab, keyval, state) != FALSE)
     || editor_fold_claims_key(tab, keyval, state) != FALSE
     || editor_expand_claims_key(tab, keyval, state) != FALSE
     || orgmode_editor_claims_key(tab, keyval, state) != FALSE) as Gboolean
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_modes_step_tab(tab: *mut EditorTab, step: c_int) {
    if tab.is_null() || (*tab).container.is_null() {
        return;
    }
    // The notebook holding the page now (a dragged tab changed notebook)
    let mut nb = gtk::gtk_widget_get_ancestor((*tab).container, gtk::gtk_notebook_get_type());
    if nb.is_null() {
        nb = (*tab).nb;
    }
    if !nb.is_null() {
        focus_route_step_tab((*tab).app, nb.cast(), step, TRUE);
    }
}

/// # Safety
/// `tab` NULL or a tab.
pub unsafe extern "C" fn editor_modes_cancel_pending(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).mode_state.is_null() {
        return;
    }
    let st = state_of(tab);
    let mut had = (*st).emacs_prefix != EMACS_PREFIX_NONE
                  || (*st).org_prefix != ORG_PREFIX_NONE
                  || (*st).emacs_universal_arg != FALSE;
    (*st).emacs_prefix = EMACS_PREFIX_NONE;
    (*st).org_prefix = ORG_PREFIX_NONE;
    (*st).emacs_universal_arg = FALSE;
    if (*tab).mode == EDITOR_MODE_VIM && vim_cancel_pending(tab) != FALSE {
        had = false; // the Vim command line is cleared
    }
    if had {
        editor_mode_message(tab, c"".as_ptr()); // "C-x-", "C-c-", "C-u-" go away
    }
}

/// # Safety
/// `tab` NULL or a tab, `msg` NULL or a string.
pub unsafe extern "C" fn editor_mode_message(tab: *mut EditorTab, msg: *const c_char) {
    if tab.is_null() || (*tab).mode_state.is_null() {
        return;
    }
    let st = state_of(tab);
    (*st).diag_shown = FALSE;
    if is_emacs_like((*tab).mode) {
        emacs_echo(tab, msg);
    } else if (*tab).mode == EDITOR_MODE_VIM {
        vim_echo(tab, msg);
    } else if !(*st).np_status_label.is_null() {
        if !(*st).np_status_label.is_null() {
            editor_info_clear_diag_classes(&crate::gtk_glue::borrow_c((*st).np_status_label));
        }
        crate::test_hooks::gtk_label_set_text((*st).np_status_label.cast(), if msg.is_null() { c"".as_ptr() } else { msg });
    }
}

/// The tab title is file_type_label_new(): the file-type icon, then the name
///
/// # Safety
/// `tab` a tab with its tab label.
pub unsafe extern "C" fn editor_tab_label_update(tab: *mut EditorTab) {
    let image = gtk::gtk_widget_get_first_child((*tab).tab_label);
    let label = gtk::gtk_widget_get_last_child((*tab).tab_label);
    file_type_image_set(image, (*tab).name, FALSE);
    let title = if (*tab).is_buffer == FALSE && gtk::gtk_text_buffer_get_modified((*tab).buffer) != FALSE {
        crate::glib::g_strdup_printf(c"%s  \xe2\x80\xa2".as_ptr(), (*tab).name)
    } else {
        glib::g_strdup((*tab).name)
    };
    gtk::gtk_label_set_text(label.cast(), title);
    glib::g_free(title.cast());
}
