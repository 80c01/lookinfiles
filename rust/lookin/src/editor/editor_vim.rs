//! Vim editor mode (editor/editor_modes_private.rs): status line,
//! command line and the host side of the Vim engine (vim_engine.rs), which
//! does the editing itself.

use crate::editor::editor::{editor_close_other_views, editor_close_tab, editor_open_file, editor_save_current_force, editor_split_tab, editor_toggle_line_numbers};
use crate::editor::editor_modes::editor_modes_update_status;
use crate::editor::editor_modes::{editor_bar_label_shrinkable, editor_modes_step_tab, editor_save_tab_as};
use crate::code::code_complete::{code_complete_hide, code_complete_trigger};
use crate::code::code_goto::code_goto_implementation;
use crate::code::code_help::code_help_show;
use crate::code::code_nav::{code_nav_back, code_nav_forward, code_nav_goto_definition, code_nav_goto_symbol,
                            code_nav_is_code, CodeNavMessageFunc};
use crate::code::code_problems::{code_problems_show, code_problems_step};
use crate::code::code_refs_find::code_refs_find;
use crate::core::app_events::{app_emit, APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_FOCUS_PREV_PANEL};
use crate::core::app_types::EditorTab;
use crate::editor::editor_block_cursor::emacs_block_cursor_set;
use crate::editor::editor_defs::{EditorMoveDirection, EDITOR_MOVE_DOWN, EDITOR_MOVE_RIGHT};
use crate::editor::editor_expand::editor_expand_run;
use crate::editor::editor_fold::{editor_fold_run, EDITOR_FOLD_CLOSE, EDITOR_FOLD_CLOSE_ALL_LEVELS,
                                 EDITOR_FOLD_CLOSE_EVERYTHING, EDITOR_FOLD_NEXT, EDITOR_FOLD_OPEN,
                                 EDITOR_FOLD_OPEN_ALL_LEVELS, EDITOR_FOLD_OPEN_EVERYTHING, EDITOR_FOLD_PREVIOUS,
                                 EDITOR_FOLD_TOGGLE, EDITOR_FOLD_TOGGLE_ALL_LEVELS};
use crate::editor::editor_info::editor_info_clear_diag_classes;
use crate::editor::editor_latex::{editor_latex_env_command, editor_latex_match_pair};
use crate::editor::editor_modes_private::{obj_ref, EditorModeState, VimEngine};
use crate::editor::editor_mx::editor_mx_run_ex;
use crate::editor::editor_tagbar::editor_tagbar_set_vim;
use crate::editor::editor_view::editor_view_twin;
use crate::editor::editor_watch::{editor_watch_check_tab, editor_watch_disk_changed, editor_watch_reload_tab};
use crate::explorer::nav_keys;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::theme::palette::{palette_color, PAL_HIGHLIGHT, PAL_HIGHLIGHT_FG};
use crate::vim::vim_engine::{self as engine, VimHost};
use crate::vim::vim_engine_ex::{cmdline_cancel, cmdline_changed, cmdline_history, cmdline_matches, cmdline_submit};
use crate::vim::vim_engine_state::{clipboard_changed, register};
use crate::vim::vim_keys::{ctrl, vim_key_from_gdk};
use crate::widgets::color_column::{color_column_get, color_column_set};
use crate::widgets::diff_gutter::diff_gutter_get_line_numbers;
use crate::widgets::filler_lines::filler_lines_set;
use gtk4::ffi as gtk;
use gtk4::ffi::{GtkTextIter, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use gtk4::glib::translate::{IntoGlib, ToGlibPtr, ToGlibPtrMut};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

// VimMode (vim_engine.rs)
use crate::vim::vim_engine::{VIM_MODE_CMDLINE, VIM_MODE_INSERT, VIM_MODE_NORMAL, VIM_MODE_OPERATOR_PENDING,
                             VIM_MODE_REPLACE, VIM_MODE_VISUAL, VIM_MODE_VISUAL_BLOCK, VIM_MODE_VISUAL_LINE};

// VimScroll (vim_engine.rs)
use crate::vim::vim_engine::{VIM_SCROLL_CURSOR_BOTTOM, VIM_SCROLL_CURSOR_CENTER, VIM_SCROLL_CURSOR_TOP,
                             VIM_SCROLL_LINES};

/// The views of a split file share one engine (one undo history,
/// registers, mode, like Vim's windows on a buffer): kept on the buffer
/// with its users, the focused view hosts it
const SHARED_ENGINE_KEY: &CStr = c"vim-shared-engine";

fn key(k: c_int) -> c_uint {
    k as c_uint
}

fn message_fn() -> CodeNavMessageFunc {
    Some(crate::editor::editor_modes::mode_message)
}

unsafe fn iter() -> GtkTextIter {
    std::mem::zeroed()
}

/// C string s equal to lit
unsafe fn eq(s: *const c_char, lit: &CStr) -> bool {
    !s.is_null() && CStr::from_ptr(s) == lit
}

unsafe fn eq_any(s: *const c_char, lits: &[&CStr]) -> bool {
    lits.iter().any(|l| eq(s, l))
}

unsafe fn state_of(tab: *mut EditorTab) -> *mut EditorModeState {
    (*tab).mode_state.cast()
}

/// The engine of a mode state (a clone: the host may release it while it
/// runs)
unsafe fn engine_of(st: *mut EditorModeState) -> Option<Rc<VimEngine>> {
    if st.is_null() {
        None
    } else {
        (*st).vim.clone()
    }
}

/// The engine of a tab, if it has one
unsafe fn tab_engine(tab: *mut EditorTab) -> Option<Rc<VimEngine>> {
    if tab.is_null() || (*tab).mode_state.is_null() {
        None
    } else {
        engine_of(state_of(tab))
    }
}

unsafe fn set_echo(tab: *mut EditorTab, msg: *const c_char, error: bool) {
    if tab.is_null() || (*tab).mode_state.is_null() {
        return;
    }
    let st = state_of(tab);
    (*st).diag_shown = FALSE;
    if (*st).vim_cl_echo.is_null() {
        return;
    }
    if !(*st).vim_cl_echo.is_null() {
        editor_info_clear_diag_classes(&crate::gtk_glue::borrow_c((*st).vim_cl_echo));
    }
    crate::test_hooks::gtk_label_set_text((*st).vim_cl_echo.cast(), if msg.is_null() { c"".as_ptr() } else { msg });
    if error {
        gtk::gtk_widget_add_css_class((*st).vim_cl_echo, c"vim-message-error".as_ptr());
    } else {
        gtk::gtk_widget_remove_css_class((*st).vim_cl_echo, c"vim-message-error".as_ptr());
    }
    (*st).vim_echo_sticky = (!msg.is_null() && !libc::strchr(msg, b'\n' as c_int).is_null()) as Gboolean;
}

/// # Safety
/// `tab` is NULL or an editor tab; `msg` NULL or a C string.
pub unsafe extern "C" fn vim_echo(tab: *mut EditorTab, msg: *const c_char) {
    set_echo(tab, msg, false);
}

/// # Safety
/// `tab` is NULL or an editor tab; `msg` NULL or a C string.
pub unsafe extern "C" fn vim_echo_error(tab: *mut EditorTab, msg: *const c_char) {
    set_echo(tab, msg, true);
}

/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn vim_autoread_enabled(tab: *mut EditorTab) -> Gboolean {
    tab_engine(tab).is_none_or(|e| e.opt.get().autoread != FALSE) as Gboolean
}

/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn vim_fixeol_enabled(tab: *mut EditorTab) -> Gboolean {
    tab_engine(tab).is_some_and(|e| e.opt.get().fixendofline != FALSE) as Gboolean
}

/// # Safety
/// `tab` is an editor tab, `it` an iterator to set.
pub unsafe extern "C" fn vim_cursor_get(tab: *mut EditorTab, it: *mut GtkTextIter) {
    if let Some(e) = engine_of(state_of(tab)) {
        *it = *engine::cursor(&e).0.to_glib_none().0;
    } else {
        gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, it, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    }
}

/// # Safety
/// `tab` is an editor tab.
pub unsafe extern "C" fn vim_is_inserting(tab: *mut EditorTab) -> Gboolean {
    let Some(e) = engine_of(state_of(tab)) else { return FALSE };
    let m = engine::mode(&e);
    (m == VIM_MODE_INSERT || m == VIM_MODE_REPLACE) as Gboolean
}

// ---------------------------------------------------------------------------
// Status line
// ---------------------------------------------------------------------------

fn badge_text(m: c_int, label: &str) -> &'static CStr {
    let insert_label = label.contains("(insert)");
    match m {
        VIM_MODE_INSERT => {
            if insert_label {
                c"(INSERT)"
            } else {
                c"INSERT"
            }
        }
        VIM_MODE_REPLACE => c"REPLACE",
        VIM_MODE_VISUAL => c"VISUAL",
        VIM_MODE_VISUAL_LINE => c"V-LINE",
        VIM_MODE_VISUAL_BLOCK => c"V-BLOCK",
        VIM_MODE_CMDLINE => c"COMMAND",
        VIM_MODE_OPERATOR_PENDING => c"O-PENDING",
        _ => {
            if insert_label {
                c"(INSERT)"
            } else {
                c"NORMAL"
            }
        }
    }
}

fn badge_class(m: c_int) -> &'static CStr {
    match m {
        VIM_MODE_INSERT => c"vim-mode-insert",
        VIM_MODE_REPLACE => c"vim-mode-replace",
        VIM_MODE_VISUAL | VIM_MODE_VISUAL_LINE | VIM_MODE_VISUAL_BLOCK => c"vim-mode-visual",
        VIM_MODE_CMDLINE => c"vim-mode-command",
        _ => c"vim-mode-normal",
    }
}

// ---------------------------------------------------------------------------
// Wildmenu: Tab completion of the Ex command line
// ---------------------------------------------------------------------------

unsafe fn wild_free(st: *mut EditorModeState) {
    if !(*st).vim_wild.is_null() {
        glib::g_strfreev((*st).vim_wild);
        (*st).vim_wild = null_mut();
    }
    if !(*st).vim_wild_orig.is_null() {
        glib::g_free((*st).vim_wild_orig.cast());
        (*st).vim_wild_orig = null_mut();
    }
}

/// Hide the completion list and show the statusline again
unsafe fn wild_clear(st: *mut EditorModeState) {
    if (*st).vim_wild.is_null() {
        return;
    }
    wild_free(st);
    let mut c = gtk::gtk_widget_get_first_child((*st).vim_statusline);
    while !c.is_null() {
        gtk::gtk_widget_set_visible(c, (c != (*st).vim_wild_label) as Gboolean);
        c = gtk::gtk_widget_get_next_sibling(c);
    }
}

unsafe fn text_width(w: *mut GtkWidget, text: *const c_char) -> c_int {
    let layout = gtk::gtk_widget_create_pango_layout(w, text);
    let mut width: c_int = 0;
    pango::pango_layout_get_pixel_size(layout, &mut width, null_mut());
    gobject::g_object_unref(layout.cast());
    width
}

/// The completions that fit in the statusline, around the current one
/// ("<" / ">" mark more on either side), the current one highlighted
unsafe fn wild_render(st: *mut EditorModeState) {
    let label = (*st).vim_wild_label;
    let n = glib::g_strv_length((*st).vim_wild) as c_int;
    let cur = (*st).vim_wild_index.max(0);
    let wild = (*st).vim_wild;
    let item = |i: c_int| *wild.add(i as usize);
    let widths: Vec<c_int> = (0..n).map(|i| text_width(label, item(i))).collect();
    let sep = text_width(label, c"  ".as_ptr());
    let arrow = text_width(label, c"< ".as_ptr());
    let mut avail = gtk::gtk_widget_get_width((*st).vim_statusline) - 24;
    if avail <= 0 {
        avail = c_int::MAX / 2; // not allocated yet: show everything
    }

    if cur < (*st).vim_wild_first {
        (*st).vim_wild_first = cur;
    }
    let mut first = (*st).vim_wild_first;
    loop {
        let mut w = if first > 0 { arrow } else { 0 };
        for i in first..=cur {
            w += (&widths)[i as usize] + if i > first { sep } else { 0 };
        }
        if cur < n - 1 {
            w += arrow;
        }
        if w <= avail || first == cur {
            break;
        }
        first += 1;
    }
    (*st).vim_wild_first = first;
    let mut used = if first > 0 { arrow } else { 0 };
    let mut last = first;
    for i in first..n {
        let more = if i < n - 1 { arrow } else { 0 };
        let w = used + (&widths)[i as usize] + if i > first { sep } else { 0 };
        if i > cur && w + more > avail {
            break;
        }
        used = w;
        last = i;
    }

    let markup = glib::g_string_new(if first > 0 { c"&lt; ".as_ptr() } else { c"".as_ptr() });
    for i in first..=last {
        if i > first {
            glib::g_string_append(markup, c"  ".as_ptr());
        }
        let shown = if i == (*st).vim_wild_index {
            glib::g_markup_printf_escaped(c"<span background=\"%s\" foreground=\"%s\">%s</span>".as_ptr(),
                                          palette_color(PAL_HIGHLIGHT as c_int).as_ptr(),
                                          palette_color(PAL_HIGHLIGHT_FG as c_int).as_ptr(), item(i))
        } else {
            glib::g_markup_escape_text(item(i), -1)
        };
        glib::g_string_append(markup, shown);
        glib::g_free(shown.cast());
    }
    if last < n - 1 {
        glib::g_string_append(markup, c" &gt;".as_ptr());
    }
    gtk::gtk_label_set_markup(label.cast(), (*markup).str);
    glib::g_string_free(markup, TRUE);
}

unsafe fn hide_cmdline(st: *mut EditorModeState) {
    wild_clear(st);
    gtk::gtk_widget_set_visible((*st).vim_cl_prompt, FALSE);
    gtk::gtk_widget_set_visible((*st).vim_cl_entry, FALSE);
    gtk::gtk_widget_set_visible((*st).vim_cl_echo, TRUE);
}

fn on_state_changed(data: *mut c_void) {
    // SAFETY: data is the hosting tab (TabHost), open while it hosts
    unsafe {
        let tab: *mut EditorTab = data.cast();
        let st = state_of(tab);
        let Some(e) = engine_of(st) else { return };
        let m = engine::mode(&e);
        let label = engine::mode_label(&e);
        const CLASSES: [&CStr; 5] =
            [c"vim-mode-normal", c"vim-mode-insert", c"vim-mode-replace", c"vim-mode-visual", c"vim-mode-command"];
        for c in CLASSES {
            gtk::gtk_widget_remove_css_class((*st).vim_sl_mode, c.as_ptr());
            gtk::gtk_widget_remove_css_class((*st).vim_sl_ruler, c.as_ptr());
        }
        gtk::gtk_widget_add_css_class((*st).vim_sl_mode, badge_class(m).as_ptr());
        gtk::gtk_widget_add_css_class((*st).vim_sl_ruler, badge_class(m).as_ptr());
        gtk::gtk_label_set_text((*st).vim_sl_mode.cast(), badge_text(m, label).as_ptr());

        let pending = engine::pending_keys(&e);
        let rec = e.rec_reg.get();
        let showcmd = if rec != 0 {
            crate::vim_cat!(b"recording @", [rec as u8], b"  ", pending)
        } else {
            pending
        };
        let showcmd = crate::glib::cstring(&showcmd);
        gtk::gtk_label_set_text((*st).vim_sl_showcmd.cast(), showcmd.as_ptr());

        if m != VIM_MODE_CMDLINE && gtk::gtk_widget_get_visible((*st).vim_cl_entry) != FALSE {
            hide_cmdline(st);
            if !(*tab).view.is_null() {
                gtk::gtk_widget_grab_focus((*tab).view);
            }
        }
        let inserting = m == VIM_MODE_INSERT || m == VIM_MODE_REPLACE;
        if ((*st).emacs_block_on != FALSE) == inserting {
            emacs_block_cursor_set(tab, (!inserting) as Gboolean);
        }
        gtk::gtk_text_view_set_overwrite((*tab).view.cast(), (m == VIM_MODE_REPLACE) as Gboolean);
        // After zt, zz or zb the cursor is on screen; their scroll may still wait
        // for the text to be measured, and this one would replace it
        let placed = (*st).vim_cursor_placed != FALSE;
        (*st).vim_cursor_placed = FALSE;
        if m != VIM_MODE_CMDLINE && !placed {
            gtk::gtk_text_view_scroll_mark_onscreen((*tab).view.cast(), gtk::gtk_text_buffer_get_insert((*tab).buffer));
        }
        editor_modes_update_status(tab);
    }
}

// ---------------------------------------------------------------------------
// Host callbacks
// ---------------------------------------------------------------------------

fn on_cmdline_open(data: *mut c_void, prompt: u32, text: *const c_char) {
    // SAFETY: data is the hosting tab (TabHost), open while it hosts
    unsafe {
        let tab: *mut EditorTab = data.cast();
        let st = state_of(tab);
        let mut p = [0 as c_char; 8];
        glib::g_unichar_to_utf8(prompt, p.as_mut_ptr());
        gtk::gtk_label_set_text((*st).vim_cl_prompt.cast(), p.as_ptr());
        (*st).vim_cl_setting = TRUE;
        gtk::gtk_editable_set_text((*st).vim_cl_entry.cast(), if text.is_null() { c"".as_ptr() } else { text });
        (*st).vim_cl_setting = FALSE;
        glib::g_free((*st).vim_hist_prefix.cast());
        (*st).vim_hist_prefix = null_mut();
        wild_clear(st);
        gtk::gtk_widget_set_visible((*st).vim_cl_echo, FALSE);
        gtk::gtk_widget_set_visible((*st).vim_cl_prompt, TRUE);
        gtk::gtk_widget_set_visible((*st).vim_cl_entry, TRUE);
        gtk::gtk_widget_grab_focus((*st).vim_cl_entry);
        gtk::gtk_editable_set_position((*st).vim_cl_entry.cast(), -1);
    }
}

/// As Vim counts them: the file's lines and bytes, final line break included
unsafe fn report_written(tab: *mut EditorTab) {
    let (mut s, mut t) = (iter(), iter());
    gtk::gtk_text_buffer_get_bounds((*tab).buffer, &mut s, &mut t);
    let text = gtk::gtk_text_buffer_get_text((*tab).buffer, &s, &t, TRUE);
    let bytes = libc::strlen(text) + if (*tab).final_break.is_null() { 0 } else { libc::strlen((*tab).final_break) };
    let lines = if bytes > 0 { gtk::gtk_text_buffer_get_line_count((*tab).buffer) } else { 0 };
    glib::g_free(text.cast());
    let msg = glib::g_strdup_printf(c"\"%s\" %dL, %luB written".as_ptr(), (*tab).name, lines, bytes as libc::c_ulong);
    vim_echo(tab, msg);
    glib::g_free(msg.cast());
}

unsafe fn set_error(error: *mut *mut c_char, msg: *mut c_char) {
    if error.is_null() {
        glib::g_free(msg.cast());
    } else {
        *error = msg;
    }
}

unsafe fn save_tab(tab: *mut EditorTab, path: *const c_char, force: bool, error: *mut *mut c_char) -> bool {
    let app = (*tab).app;
    if !path.is_null() && *path != 0 {
        return editor_save_tab_as(app, tab, path) != FALSE;
    }
    if (*tab).path.is_null() {
        set_error(error, glib::g_strdup(c"E32: No file name".as_ptr()));
        return false;
    }
    if !force && editor_watch_disk_changed(tab, None) {
        set_error(error,
                  glib::g_strdup(c"WARNING: The file has been changed since reading it!!! (use :w! to override)".as_ptr()));
        return false;
    }
    (*app).last_focused_editor = tab;
    editor_save_current_force(app);
    if gtk::gtk_text_buffer_get_modified((*tab).buffer) != FALSE {
        set_error(error, glib::g_strdup_printf(c"E212: Cannot open file for writing: %s".as_ptr(), (*tab).path));
        return false;
    }
    report_written(tab);
    true
}

/// Closing the tab frees the engine, which is still running the command:
/// it waits for the main loop
struct Deferred {
    app: *mut crate::core::app_types::AppData,
    tab: *mut EditorTab,
    dir: EditorMoveDirection,
}

unsafe fn still_open(d: &Deferred) -> bool {
    !glib::g_list_find((*d.app).editors, d.tab.cast()).is_null()
}

unsafe fn defer_close(tab: *mut EditorTab) {
    let d = Deferred { app: (*tab).app, tab, dir: 0 };
    gtk4::glib::idle_add_local_once(move || {
        // SAFETY: the application outlives its main loop; the tab is used
        // only while still open
        unsafe {
            if still_open(&d) {
                editor_close_tab(d.app, d.tab);
            }
        }
    });
}

unsafe fn close_tab(tab: *mut EditorTab, force: bool, error: *mut *mut c_char) -> bool {
    // A view of a split file closes: the other views keep the changes
    let twin = !editor_view_twin((*tab).app, tab).is_null();
    if !twin && !force && gtk::gtk_text_buffer_get_modified((*tab).buffer) != FALSE && (*tab).is_buffer == FALSE {
        set_error(error, glib::g_strdup(c"E37: No write since last change (add ! to override)".as_ptr()));
        return false;
    }
    if force && !twin {
        gtk::gtk_text_buffer_set_modified((*tab).buffer, FALSE);
    }
    defer_close(tab);
    true
}

/// Splitting builds a view whose engine is this one, still running the
/// command: it waits for the main loop too
unsafe fn defer_split(tab: *mut EditorTab, dir: EditorMoveDirection) {
    let d = Deferred { app: (*tab).app, tab, dir };
    gtk4::glib::idle_add_local_once(move || {
        // SAFETY: the application outlives its main loop; the tab is used
        // only while still open
        unsafe {
            if still_open(&d) {
                editor_split_tab(d.app, d.tab, d.dir);
            }
        }
    });
}

/// :only, Ctrl+W o: the other views of the file close
unsafe fn only_view(tab: *mut EditorTab) {
    if editor_close_other_views((*tab).app, tab) == 0 {
        set_echo(tab, c"Already only one window".as_ptr(), false);
    }
}

unsafe fn set_view_option(tab: *mut EditorTab, arg: *const c_char) -> Gboolean {
    let app = (*tab).app;
    let shown = diff_gutter_get_line_numbers((*tab).view) != FALSE;
    if eq_any(arg, &[c"number", c"nu"]) {
        if !shown {
            editor_toggle_line_numbers(app, tab);
        }
        return TRUE;
    }
    if eq_any(arg, &[c"nonumber", c"nonu"]) {
        if shown {
            editor_toggle_line_numbers(app, tab);
        }
        return TRUE;
    }
    if eq_any(arg, &[c"number!", c"nu!", c"invnumber", c"invnu"]) {
        editor_toggle_line_numbers(app, tab);
        return TRUE;
    }
    if eq_any(arg, &[c"number?", c"nu?"]) {
        vim_echo(tab, if shown { c"  number".as_ptr() } else { c"  nonumber".as_ptr() });
        return TRUE;
    }
    // colorcolumn / cc: the column line of this view (one column)
    let eqp = libc::strchr(arg, b'=' as c_int);
    let mut name_len = if eqp.is_null() { libc::strlen(arg) } else { eqp.offset_from(arg) as usize };
    if name_len > 0 && *arg.add(name_len - 1) == b'?' as c_char {
        name_len -= 1;
    }
    if (name_len == 11 && libc::strncmp(arg, c"colorcolumn".as_ptr(), 11) == 0)
       || (name_len == 2 && libc::strncmp(arg, c"cc".as_ptr(), 2) == 0)
    {
        if eqp.is_null() {
            let col = color_column_get((*tab).view);
            let text = if col > 0 {
                glib::g_strdup_printf(c"  colorcolumn=%d".as_ptr(), col)
            } else {
                glib::g_strdup(c"  colorcolumn=".as_ptr())
            };
            vim_echo(tab, text);
            glib::g_free(text.cast());
            return TRUE;
        }
        let mut end: *mut c_char = null_mut();
        let col = glib::g_ascii_strtoll(eqp.add(1), &mut end, 10);
        if *eqp.add(1) != 0 && (end.is_null() || *end != 0 || col <= 0 || col > 1000) {
            set_echo(tab, c"E474: Invalid argument: colorcolumn (one column, 1 to 1000)".as_ptr(), true);
            return TRUE;
        }
        color_column_set((*tab).view, if *eqp.add(1) == 0 { 0 } else { col as c_int });
        return TRUE;
    }
    let v: *mut gtk::GtkTextView = (*tab).view.cast();
    if eq(arg, c"wrap") {
        gtk::gtk_text_view_set_wrap_mode(v, gtk::GTK_WRAP_WORD_CHAR);
        return TRUE;
    }
    if eq(arg, c"nowrap") {
        gtk::gtk_text_view_set_wrap_mode(v, gtk::GTK_WRAP_NONE);
        return TRUE;
    }
    if eq_any(arg, &[c"wrap!", c"invwrap"]) {
        gtk::gtk_text_view_set_wrap_mode(v, if gtk::gtk_text_view_get_wrap_mode(v) == gtk::GTK_WRAP_NONE {
                                             gtk::GTK_WRAP_WORD_CHAR
                                         } else {
                                             gtk::GTK_WRAP_NONE
                                         });
        return TRUE;
    }
    // Engine options are only notified: nothing to do in the view
    FALSE
}

fn on_ex_command(data: *mut c_void, name: *const c_char, bang: Gboolean, args: *const c_char,
                                   error: *mut *mut c_char) -> Gboolean {
    // SAFETY: data is the hosting tab (TabHost), open while it hosts
    unsafe {
        let tab: *mut EditorTab = data.cast();
        let app = (*tab).app;
        let bang = bang != FALSE;
        if eq(name, c"set") {
            return set_view_option(tab, args);
        }
        if editor_mx_run_ex(tab, crate::glib::cstr(name).unwrap_or_default()) {
            return TRUE; // :Symbols, :References, :Format...
        }
        if eq(name, c"Env") {
            return editor_latex_env_command(tab, args, error);
        }
        if eq(name, c"tag") {
            // :tag {name}: its definition; :tag! {name}: its declaration
            code_nav_goto_symbol(app, tab, crate::glib::cstr(args).unwrap_or_default(), bang, message_fn());
            return TRUE;
        }
        if eq_any(name, &[c"write", c"update", c"wall"]) {
            if *name == b'u' as c_char && gtk::gtk_text_buffer_get_modified((*tab).buffer) == FALSE {
                return TRUE;
            }
            save_tab(tab, args, bang, error);
            return TRUE;
        }
        if eq(name, c"saveas") {
            if *args == 0 {
                set_error(error, glib::g_strdup(c"E471: Argument required".as_ptr()));
            } else {
                editor_save_tab_as(app, tab, args);
            }
            return TRUE;
        }
        if eq_any(name, &[c"wq", c"wqall", c"xit", c"xall"]) {
            let needed = *name == b'w' as c_char || gtk::gtk_text_buffer_get_modified((*tab).buffer) != FALSE;
            if needed && !save_tab(tab, args, bang, error) {
                return TRUE;
            }
            close_tab(tab, true, error);
            return TRUE;
        }
        if eq_any(name, &[c"split", c"vsplit"]) {
            if *args != 0 {
                set_error(error, glib::g_strdup(c"E488: Trailing characters (the split view shows this file)".as_ptr()));
                return TRUE;
            }
            defer_split(tab, if *name == b'v' as c_char { EDITOR_MOVE_RIGHT } else { EDITOR_MOVE_DOWN });
            return TRUE;
        }
        if eq(name, c"only") {
            only_view(tab);
            return TRUE;
        }
        if eq_any(name, &[c"quit", c"qall", c"close"]) {
            close_tab(tab, bang, error);
            return TRUE;
        }
        if eq(name, c"checktime") {
            editor_watch_check_tab(app, tab, true);
            return TRUE;
        }
        if eq(name, c"edit") {
            if *args == 0 {
                if !bang && gtk::gtk_text_buffer_get_modified((*tab).buffer) != FALSE {
                    set_error(error, glib::g_strdup(c"E37: No write since last change (add ! to override)".as_ptr()));
                    return TRUE;
                }
                let reloaded = editor_watch_reload_tab(app, tab, false);
                if let Err(e) = &reloaded {
                    set_error(error, crate::glib::strdup(e.as_bytes()));
                }
                if reloaded.is_ok() {
                    let msg = glib::g_strdup_printf(c"\"%s\" reloaded".as_ptr(),
                                                    if (*tab).name.is_null() { c"".as_ptr() } else { (*tab).name });
                    vim_echo(tab, msg);
                    glib::g_free(msg.cast());
                }
                return TRUE;
            }
            let full = if glib::g_path_is_absolute(args) != FALSE {
                glib::g_strdup(args)
            } else {
                let dir = if (*tab).path.is_null() { glib::g_strdup((*app).base_dir) } else { glib::g_path_get_dirname((*tab).path) };
                let f = glib::g_build_filename(dir, args, null::<c_char>());
                glib::g_free(dir.cast());
                f
            };
            let base = glib::g_path_get_basename(full);
            editor_open_file(app, base, full);
            glib::g_free(base.cast());
            glib::g_free(full.cast());
            return TRUE;
        }
        if eq_any(name, &[c"tabnext", c"tabprevious"]) {
            editor_modes_step_tab(tab, if *name.add(3) == b'n' as c_char { 1 } else { -1 });
            return TRUE;
        }
        FALSE
    }
}

/// gd, gD, Ctrl-]: the code navigation lookup in code files
fn on_goto_definition(data: *mut c_void, declaration: Gboolean) -> Gboolean {
    // SAFETY: data is the hosting tab (TabHost), open while it hosts
    unsafe {
        // code_nav reads the identifier at the cursor itself
        let tab: *mut EditorTab = data.cast();
        if !code_nav_is_code(tab) {
            return FALSE;
        }
        code_nav_goto_definition((*tab).app, tab, declaration != 0, message_fn()) as Gboolean
    }
}

/// gi / gy: the implementations / the type definition in code files
fn on_goto_implementation(data: *mut c_void, type_definition: Gboolean) -> Gboolean {
    // SAFETY: data is the hosting tab (TabHost), open while it hosts
    unsafe {
        let tab: *mut EditorTab = data.cast();
        (code_nav_is_code(tab)
         && code_goto_implementation((*tab).app, tab, type_definition != FALSE, message_fn())) as Gboolean
    }
}

/// K: the help card of the identifier under the cursor
fn on_keyword_help(data: *mut c_void) -> Gboolean {
    // SAFETY: data is the hosting tab (TabHost), open while it hosts
    unsafe {
        let tab: *mut EditorTab = data.cast();
        if !code_nav_is_code(tab) {
            return FALSE;
        }
        code_help_show((*tab).app, tab);
        TRUE
    }
}

/// gr: the References tab
fn on_references(data: *mut c_void) -> Gboolean {
    // SAFETY: data is the hosting tab (TabHost), open while it hosts
    unsafe {
        let tab: *mut EditorTab = data.cast();
        code_refs_find((*tab).app, tab, message_fn()) as Gboolean
    }
}

/// ]d / [d: next / previous diagnostic in the file
fn on_diagnostic_step(data: *mut c_void, forward: Gboolean) -> Gboolean {
    // SAFETY: data is the hosting tab (TabHost), open while it hosts
    unsafe {
        let tab: *mut EditorTab = data.cast();
        code_problems_step((*tab).app, tab, forward != FALSE, message_fn()) as Gboolean
    }
}

/// za zc zo zA zC zO zM zR zj zk: the tab's folds
fn on_fold(data: *mut c_void, command: u32) -> Gboolean {
    // SAFETY: data is the hosting tab (TabHost), open while it hosts
    unsafe {
        const KEYS: [(u8, c_int); 10] = [(b'a', EDITOR_FOLD_TOGGLE),
                                         (b'c', EDITOR_FOLD_CLOSE),
                                         (b'o', EDITOR_FOLD_OPEN),
                                         (b'A', EDITOR_FOLD_TOGGLE_ALL_LEVELS),
                                         (b'C', EDITOR_FOLD_CLOSE_ALL_LEVELS),
                                         (b'O', EDITOR_FOLD_OPEN_ALL_LEVELS),
                                         (b'M', EDITOR_FOLD_CLOSE_EVERYTHING),
                                         (b'R', EDITOR_FOLD_OPEN_EVERYTHING),
                                         (b'j', EDITOR_FOLD_NEXT),
                                         (b'k', EDITOR_FOLD_PREVIOUS)];
        for (k, action) in KEYS {
            if k as u32 == command {
                return editor_fold_run(data.cast(), action);
            }
        }
        FALSE
    }
}

/// Ctrl-O / Tab past the buffer's jump list: the history across files
fn on_jump_history(data: *mut c_void, older: Gboolean) -> Gboolean {
    // SAFETY: data is the hosting tab (TabHost), open while it hosts
    unsafe {
        let tab: *mut EditorTab = data.cast();
        let app = (*tab).app;
        if older != FALSE {
            code_nav_back(app, tab, message_fn()) as Gboolean
        } else {
            code_nav_forward(app, tab, message_fn()) as Gboolean
        }
    }
}

unsafe fn line_height(tab: *mut EditorTab) -> c_int {
    let mut it = iter();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    let (mut y, mut h) = (0, 0);
    gtk::gtk_text_view_get_line_yrange((*tab).view.cast(), &it, &mut y, &mut h);
    if h > 0 {
        h
    } else {
        16
    }
}

fn on_scroll(data: *mut c_void, how: c_int, lines: c_int) {
    // SAFETY: data is the hosting tab (TabHost), open while it hosts
    unsafe {
        let tab: *mut EditorTab = data.cast();
        let v: *mut gtk::GtkTextView = (*tab).view.cast();
        let ins = gtk::gtk_text_buffer_get_insert((*tab).buffer);
        let st = state_of(tab);
        if !st.is_null() {
            (*st).vim_cursor_placed = (how != VIM_SCROLL_LINES) as Gboolean;
        }
        match how {
            VIM_SCROLL_CURSOR_CENTER => gtk::gtk_text_view_scroll_to_mark(v, ins, 0.0, TRUE, 0.0, 0.5),
            VIM_SCROLL_CURSOR_TOP => gtk::gtk_text_view_scroll_to_mark(v, ins, 0.0, TRUE, 0.0, 0.0),
            VIM_SCROLL_CURSOR_BOTTOM => gtk::gtk_text_view_scroll_to_mark(v, ins, 0.0, TRUE, 0.0, 1.0),
            VIM_SCROLL_LINES => {
                let adj = gtk::gtk_scrolled_window_get_vadjustment((*tab).scroll.cast());
                if adj.is_null() {
                    return;
                }
                let value = gtk::gtk_adjustment_get_value(adj) + lines as f64 * line_height(tab) as f64;
                let max = gtk::gtk_adjustment_get_upper(adj) - gtk::gtk_adjustment_get_page_size(adj);
                gtk::gtk_adjustment_set_value(adj, value.clamp(0.0, max.max(0.0)));
            }
            _ => {}
        }
    }
}

fn on_visible_lines(data: *mut c_void, first: *mut c_int, last: *mut c_int) -> Gboolean {
    // SAFETY: data is the hosting tab (TabHost), open while it hosts
    unsafe {
        let tab: *mut EditorTab = data.cast();
        let v: *mut gtk::GtkTextView = (*tab).view.cast();
        let mut r: gdk::GdkRectangle = std::mem::zeroed();
        gtk::gtk_text_view_get_visible_rect(v, &mut r);
        if r.height <= 0 {
            return FALSE;
        }
        let (mut a, mut b) = (iter(), iter());
        let (mut top, mut h) = (0, 0);
        gtk::gtk_text_view_get_line_at_y(v, &mut a, r.y, &mut top);
        let mut f = gtk::gtk_text_iter_get_line(&a);
        if top < r.y {
            f += 1; // only partly visible
        }
        gtk::gtk_text_view_get_line_at_y(v, &mut b, r.y + r.height - 1, &mut top);
        let mut l = gtk::gtk_text_iter_get_line(&b);
        gtk::gtk_text_view_get_line_yrange(v, &b, &mut top, &mut h);
        if top + h > r.y + r.height && l > f {
            l -= 1;
        }
        *first = f.min(l);
        *last = l;
        TRUE
    }
}

fn on_clipboard_set(data: *mut c_void, text: *const c_char) {
    // SAFETY: data is the hosting tab (TabHost), open while it hosts
    unsafe {
        let tab: *mut EditorTab = data.cast();
        gdk::gdk_clipboard_set_text(gtk::gtk_widget_get_clipboard((*tab).view), text);
    }
}

fn on_file_name(data: *mut c_void) -> *const c_char {
    // SAFETY: data is the hosting tab (TabHost), open while it hosts
    unsafe {
        let tab: *mut EditorTab = data.cast();
        if (*tab).path.is_null() {
            (*tab).name
        } else {
            (*tab).path
        }
    }
}

/// Text copied in another application becomes the "+ register of every
/// Vim tab. One watcher reads the clipboard for all of them, one read at a
/// time: concurrent reads of the same X11 selection crash GDK (its text
/// converter runs on freed memory in worker threads). The read is never
/// cancelled and holds no tab: its result goes to the tabs watching when
/// it ends.
struct ClipWatch {
    clipboard: Option<gtk4::gdk::Clipboard>,
    handler: Option<gtk4::glib::SignalHandlerId>,
    tabs: Vec<*mut EditorTab>, // Vim tabs watching, newest first
    reading: bool,             // a read is in flight
    again: bool,               // the clipboard changed during that read
}

thread_local! {
    static CLIP_WATCH: RefCell<ClipWatch> = const {
        RefCell::new(ClipWatch { clipboard: None, handler: None, tabs: Vec::new(), reading: false, again: false })
    };
}

/// The clipboard's text read: to the "+ register of the tabs watching
fn on_clipboard_read(text: Option<gtk4::glib::GString>) {
    let tabs = CLIP_WATCH.with(|w| {
        let mut w = w.borrow_mut();
        w.reading = false;
        w.tabs.clone()
    });
    if let Some(text) = text {
        for tab in tabs {
            // SAFETY: the tabs watching are open (clip_watch_remove() on
            // their end), their engine NULL or alive
            unsafe {
                if let Some(e) = tab_engine(tab) {
                    clipboard_changed(&e, text.as_bytes());
                }
            }
        }
    }
    if CLIP_WATCH.with(|w| w.borrow().again) {
        read_clipboard();
    }
}

fn read_clipboard() {
    let clipboard = CLIP_WATCH.with(|w| {
        let mut w = w.borrow_mut();
        w.again = false;
        if w.clipboard.is_none() || w.tabs.is_empty() {
            return None;
        }
        if w.reading {
            w.again = true;
            return None;
        }
        w.clipboard.clone()
    });
    let Some(clipboard) = clipboard.filter(|c| !c.is_local()) else { return };
    CLIP_WATCH.with(|w| w.borrow_mut().reading = true);
    clipboard.read_text_async(gtk4::gio::Cancellable::NONE, |res| on_clipboard_read(res.ok().flatten()));
}

unsafe fn clip_watch_add(tab: *mut EditorTab) {
    let added = CLIP_WATCH.with(|w| {
        let mut w = w.borrow_mut();
        if w.tabs.contains(&tab) {
            return false;
        }
        w.tabs.insert(0, tab);
        true
    });
    if !added {
        return;
    }
    if CLIP_WATCH.with(|w| w.borrow().clipboard.is_none()) {
        if let Some(view) = obj_ref::<gtk4::Widget>((*tab).view.cast()) {
            let clipboard = view.clipboard();
            let handler = clipboard.connect_changed(|_| read_clipboard());
            CLIP_WATCH.with(|w| {
                let mut w = w.borrow_mut();
                w.clipboard = Some(clipboard);
                w.handler = Some(handler);
            });
        }
    }
    read_clipboard();
}

unsafe fn clip_watch_remove(tab: *mut EditorTab) {
    let gone = CLIP_WATCH.with(|w| {
        let mut w = w.borrow_mut();
        if let Some(i) = w.tabs.iter().position(|t| *t == tab) {
            w.tabs.remove(i);
        }
        if w.tabs.is_empty() && w.clipboard.is_some() {
            w.again = false;
            w.clipboard.take().zip(w.handler.take())
        } else {
            None
        }
    });
    if let Some((clipboard, handler)) = gone {
        clipboard.disconnect(handler);
    }
}

// ---------------------------------------------------------------------------
// Command line entry
// ---------------------------------------------------------------------------

unsafe fn cmdline_done(tab: *mut EditorTab, submit: bool) {
    let st = state_of(tab);
    let Some(e) = engine_of(st) else { return };
    if engine::mode(&e) != VIM_MODE_CMDLINE {
        return;
    }
    let text = crate::glib::cstr(gtk::gtk_editable_get_text((*st).vim_cl_entry.cast())).unwrap_or_default().to_vec();
    hide_cmdline(st);
    set_echo(tab, c"".as_ptr(), false);
    gtk::gtk_widget_grab_focus((*tab).view);
    if submit {
        cmdline_submit(&e, &text);
    } else {
        cmdline_cancel(&e);
    }
}

fn on_cl_activate(tab: *mut EditorTab) {
    // SAFETY: the tab of the command line (vim_build_ui()), which it outlives
    unsafe {
        cmdline_done(tab, true);
    }
}

fn on_cl_changed(tab: *mut EditorTab) {
    // SAFETY: the tab of the command line (vim_build_ui()), which it outlives
    unsafe {
        let st = state_of(tab);
        if (*st).vim_cl_setting != FALSE {
            return;
        }
        let Some(e) = engine_of(st) else { return };
        glib::g_free((*st).vim_hist_prefix.cast());
        (*st).vim_hist_prefix = null_mut();
        wild_clear(st);
        let text = crate::glib::cstr(gtk::gtk_editable_get_text((*st).vim_cl_entry.cast())).unwrap_or_default().to_vec();
        cmdline_changed(&e, &text);
    }
}

unsafe fn set_entry_text(st: *mut EditorModeState, text: *const c_char) {
    (*st).vim_cl_setting = TRUE;
    gtk::gtk_editable_set_text((*st).vim_cl_entry.cast(), text);
    gtk::gtk_editable_set_position((*st).vim_cl_entry.cast(), -1);
    (*st).vim_cl_setting = FALSE;
}

/// Tab: complete with the first match and list them all (Vim's wildmenu);
/// the next Tabs / Shift+Tabs cycle through them, then back to the text typed
unsafe fn wild_complete(st: *mut EditorModeState, text: *const c_char, back: bool) {
    if (*st).vim_wild.is_null() {
        let Some((m, at)) = cmdline_matches(crate::glib::cstr(text).unwrap_or_default()) else { return };
        let refs: Vec<&[u8]> = m.iter().map(Vec::as_slice).collect();
        let matches = crate::glib::strv(&refs);
        if (*matches.add(1)).is_null() {
            let line = glib::g_strdup_printf(c"%.*s%s".as_ptr(), at as c_int, text, *matches);
            set_entry_text(st, line);
            glib::g_free(line.cast());
            glib::g_strfreev(matches);
            return;
        }
        (*st).vim_wild = matches;
        (*st).vim_wild_orig = glib::g_strdup(text);
        (*st).vim_wild_at = at;
        (*st).vim_wild_index = -1;
        (*st).vim_wild_first = 0;
        let mut c = gtk::gtk_widget_get_first_child((*st).vim_statusline);
        while !c.is_null() {
            gtk::gtk_widget_set_visible(c, (c == (*st).vim_wild_label) as Gboolean);
            c = gtk::gtk_widget_get_next_sibling(c);
        }
    }
    let n = glib::g_strv_length((*st).vim_wild) as c_int;
    let mut i = (*st).vim_wild_index + if back { -1 } else { 1 };
    if i >= n {
        i = -1;
    } else if i < -1 {
        i = n - 1;
    }
    (*st).vim_wild_index = i;
    let line = if i < 0 {
        glib::g_strdup((*st).vim_wild_orig)
    } else {
        glib::g_strdup_printf(c"%.*s%s".as_ptr(), (*st).vim_wild_at as c_int, (*st).vim_wild_orig,
                              *(*st).vim_wild.add(i as usize))
    };
    set_entry_text(st, line);
    glib::g_free(line.cast());
    wild_render(st);
}

unsafe fn insert_in_entry(st: *mut EditorModeState, text: *const c_char) {
    let mut pos = gtk::gtk_editable_get_position((*st).vim_cl_entry.cast());
    gtk::gtk_editable_insert_text((*st).vim_cl_entry.cast(), text, -1, &mut pos);
    gtk::gtk_editable_set_position((*st).vim_cl_entry.cast(), pos);
}

fn on_cl_key(tab: *mut EditorTab, keyval: c_uint, state: c_uint) -> Gboolean {
    // SAFETY: the tab of the command line (vim_build_ui()), which it outlives
    unsafe {
        let st = state_of(tab);
        let Some(e) = engine_of(st) else { return FALSE };
        let ctrl_down = state & gdk::GDK_CONTROL_MASK != 0;
        let text = gtk::gtk_editable_get_text((*st).vim_cl_entry.cast());
        if (*st).vim_cl_ctrl_r != FALSE {
            // Ctrl-R {register}: insert the register text
            (*st).vim_cl_ctrl_r = FALSE;
            let k = vim_key_from_gdk(keyval, state);
            if k == 0 {
                return TRUE;
            }
            if k == ctrl(b'w') {
                let mut ws = *engine::cursor(&e).0.to_glib_none().0;
                let mut we = ws;
                if gtk::gtk_text_iter_starts_word(&ws) == FALSE {
                    gtk::gtk_text_iter_backward_word_start(&mut ws);
                }
                gtk::gtk_text_iter_forward_word_end(&mut we);
                let word = gtk::gtk_text_iter_get_slice(&ws, &we);
                insert_in_entry(st, word);
                glib::g_free(word.cast());
                return TRUE;
            }
            if let Some((text, _)) = register(&e, k) {
                let one = crate::glib::cstring(&text);
                glib::g_strchomp(one.as_ptr().cast_mut());
                insert_in_entry(st, one.as_ptr());
            }
            return TRUE;
        }
        if keyval == key(gdk::GDK_KEY_Escape)
           || (ctrl_down && (keyval == key(gdk::GDK_KEY_c) || keyval == key(gdk::GDK_KEY_bracketleft)))
        {
            cmdline_done(tab, false);
            return TRUE;
        }
        if keyval == key(gdk::GDK_KEY_BackSpace) && *text == 0 {
            cmdline_done(tab, false);
            return TRUE;
        }
        if ctrl_down && keyval == key(gdk::GDK_KEY_r) {
            (*st).vim_cl_ctrl_r = TRUE;
            return TRUE;
        }
        if ctrl_down && keyval == key(gdk::GDK_KEY_u) {
            wild_clear(st);
            set_entry_text(st, c"".as_ptr());
            cmdline_changed(&e, b"");
            return TRUE;
        }
        if keyval == key(gdk::GDK_KEY_Up)
           || keyval == key(gdk::GDK_KEY_Down)
           || (ctrl_down && (keyval == key(gdk::GDK_KEY_p) || keyval == key(gdk::GDK_KEY_n)))
        {
            wild_clear(st);
            if (*st).vim_hist_prefix.is_null() {
                (*st).vim_hist_prefix = glib::g_strdup(text);
            }
            let older = keyval == key(gdk::GDK_KEY_Up) || keyval == key(gdk::GDK_KEY_p);
            let prefix = crate::glib::cstr((*st).vim_hist_prefix).unwrap_or_default();
            if let Some(h) = cmdline_history(&e, if older { -1 } else { 1 }, prefix) {
                set_entry_text(st, crate::glib::cstring(&h).as_ptr());
            }
            return TRUE;
        }
        if keyval == key(gdk::GDK_KEY_Tab) || keyval == key(gdk::GDK_KEY_ISO_Left_Tab) {
            let prompt = gtk::gtk_label_get_text((*st).vim_cl_prompt.cast());
            if eq(prompt, c":") {
                wild_complete(st, text,
                              keyval == key(gdk::GDK_KEY_ISO_Left_Tab) || state & gdk::GDK_SHIFT_MASK != 0);
            }
            return TRUE;
        }
        FALSE
    }
}

fn on_cl_focus_leave(tab: *mut EditorTab) {
    // SAFETY: the tab of the command line (vim_build_ui()), which it outlives
    unsafe {
        let st = state_of(tab);
        if st.is_null() || (*st).vim.is_none() || gtk::gtk_widget_get_visible((*st).vim_cl_entry) == FALSE {
            return;
        }
        cmdline_done(tab, false);
    }
}

// ---------------------------------------------------------------------------
// Mode lifecycle
// ---------------------------------------------------------------------------

fn on_vim_info_clicked(tab: *mut EditorTab) {
    // SAFETY: the tab of the status line (vim_build_ui()), which it outlives
    unsafe {
        if !tab.is_null() && !(*tab).app.is_null() {
            code_problems_show((*tab).app, tab);
        }
    }
}

unsafe fn label(text: &CStr) -> *mut GtkWidget {
    gtk::gtk_label_new(text.as_ptr())
}

/// # Safety
/// `tab` is an editor tab with its view (and window box), `st` its mode
/// state.
pub unsafe extern "C" fn vim_build_ui(tab: *mut EditorTab, st: *mut EditorModeState) {
    let vim_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    // The focused view of a split file hosts the shared engine
    let view_focus = gtk4::EventControllerFocus::new();
    view_focus.connect_enter(move |_| on_view_focus_enter(tab));
    if let Some(view) = obj_ref::<gtk4::Widget>((*tab).view.cast()) {
        view.add_controller(view_focus);
    }

    let statusline = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_add_css_class(statusline, c"vim-statusline".as_ptr());

    (*st).vim_sl_mode = label(c"NORMAL");
    gtk::gtk_widget_add_css_class((*st).vim_sl_mode, c"vim-mode-badge".as_ptr());
    gtk::gtk_widget_add_css_class((*st).vim_sl_mode, c"vim-mode-normal".as_ptr());
    // Wide enough for the longest badge ("O-PENDING") so switching modes
    // (NORMAL -> COMMAND) never changes the statusline's requested width
    gtk::gtk_label_set_width_chars((*st).vim_sl_mode.cast(), 9);

    (*st).vim_sl_file = gtk::gtk_label_new(if (*tab).name.is_null() { c"[No Name]".as_ptr() } else { (*tab).name });
    editor_bar_label_shrinkable((*st).vim_sl_file, pango::PANGO_ELLIPSIZE_MIDDLE);
    gtk::gtk_label_set_xalign((*st).vim_sl_file.cast(), 0.0);
    gtk::gtk_widget_set_hexpand((*st).vim_sl_file, TRUE);

    (*st).vim_sl_showcmd = label(c"");
    editor_bar_label_shrinkable((*st).vim_sl_showcmd, pango::PANGO_ELLIPSIZE_START);
    gtk::gtk_widget_add_css_class((*st).vim_sl_showcmd, c"vim-showcmd".as_ptr());
    // Fixed width (like Vim's showcmd column) so typing a pending key such
    // as "g" never changes the statusline's requested width
    gtk::gtk_label_set_width_chars((*st).vim_sl_showcmd.cast(), 10);
    gtk::gtk_label_set_max_width_chars((*st).vim_sl_showcmd.cast(), 10);

    (*st).vim_sl_info = label(c"");
    editor_bar_label_shrinkable((*st).vim_sl_info, pango::PANGO_ELLIPSIZE_START);
    gtk::gtk_widget_set_cursor_from_name((*st).vim_sl_info, c"pointer".as_ptr());
    let vim_info_click = gtk4::GestureClick::new();
    vim_info_click.connect_released(move |_, _, _, _| on_vim_info_clicked(tab));
    if let Some(info) = obj_ref::<gtk4::Widget>((*st).vim_sl_info.cast()) {
        info.add_controller(vim_info_click);
    }

    // The ruler in the mode's colour, as Vim airline's last section: a
    // badge as wide as its text, at the right end of a fixed-width slot
    // (the line/column text changes on every focus or cursor move and must
    // not change the statusline's requested width)
    let ruler_width = gtk::gtk_label_new(null());
    editor_bar_label_shrinkable(ruler_width, pango::PANGO_ELLIPSIZE_START);
    gtk::gtk_label_set_width_chars(ruler_width.cast(), 30);
    gtk::gtk_label_set_max_width_chars(ruler_width.cast(), 30);
    let ruler_slot = gtk::gtk_overlay_new();
    gtk::gtk_overlay_set_child(ruler_slot.cast(), ruler_width);
    (*st).vim_sl_ruler = label(c"  0% \u{2630}    1/1 \u{33d1} :  1");
    editor_bar_label_shrinkable((*st).vim_sl_ruler, pango::PANGO_ELLIPSIZE_START);
    gtk::gtk_widget_set_halign((*st).vim_sl_ruler, gtk::GTK_ALIGN_END);
    gtk::gtk_widget_add_css_class((*st).vim_sl_ruler, c"vim-ruler-badge".as_ptr());
    gtk::gtk_widget_add_css_class((*st).vim_sl_ruler, c"vim-mode-normal".as_ptr());
    gtk::gtk_overlay_add_overlay(ruler_slot.cast(), (*st).vim_sl_ruler);

    let bx: *mut gtk::GtkBox = statusline.cast();
    gtk::gtk_box_append(bx, (*st).vim_sl_mode);
    gtk::gtk_box_append(bx, (*st).vim_sl_file);
    gtk::gtk_box_append(bx, (*st).vim_sl_showcmd);
    gtk::gtk_box_append(bx, (*st).vim_sl_info);
    gtk::gtk_box_append(bx, ruler_slot);
    (*st).vim_wild_label = label(c"");
    editor_bar_label_shrinkable((*st).vim_wild_label, pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_xalign((*st).vim_wild_label.cast(), 0.0);
    gtk::gtk_widget_set_hexpand((*st).vim_wild_label, TRUE);
    gtk::gtk_widget_set_visible((*st).vim_wild_label, FALSE);
    gtk::gtk_box_append(bx, (*st).vim_wild_label);
    (*st).vim_statusline = statusline;

    // No spacing: the typed text follows the prompt as in Vim
    let commandline = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_add_css_class(commandline, c"vim-commandline".as_ptr());

    (*st).vim_cl_prompt = label(c":");
    gtk::gtk_widget_add_css_class((*st).vim_cl_prompt, c"vim-commandline-prompt".as_ptr());
    gtk::gtk_widget_set_visible((*st).vim_cl_prompt, FALSE);

    (*st).vim_cl_entry = gtk::gtk_entry_new();
    gtk::gtk_widget_add_css_class((*st).vim_cl_entry, c"vim-commandline-entry".as_ptr());
    gtk::gtk_widget_add_css_class((*st).vim_cl_entry, c"flat".as_ptr());
    gtk::gtk_widget_set_hexpand((*st).vim_cl_entry, TRUE);
    gtk::gtk_widget_set_visible((*st).vim_cl_entry, FALSE);

    (*st).vim_cl_echo = label(c"");
    editor_bar_label_shrinkable((*st).vim_cl_echo, pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_xalign((*st).vim_cl_echo.cast(), 0.0);
    gtk::gtk_widget_set_hexpand((*st).vim_cl_echo, TRUE);

    if let Some(entry) = obj_ref::<gtk4::Entry>((*st).vim_cl_entry.cast()) {
        entry.connect_activate(move |_| on_cl_activate(tab));
        entry.connect_changed(move |_| on_cl_changed(tab));
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, keyval, _, state| {
            if on_cl_key(tab, keyval.into_glib(), state.bits()) != FALSE {
                gtk4::glib::Propagation::Stop
            } else {
                gtk4::glib::Propagation::Proceed
            }
        });
        entry.add_controller(keys);
        let focus = gtk4::EventControllerFocus::new();
        focus.connect_leave(move |_| on_cl_focus_leave(tab));
        entry.add_controller(focus);
    }

    let cb: *mut gtk::GtkBox = commandline.cast();
    gtk::gtk_box_append(cb, (*st).vim_cl_prompt);
    gtk::gtk_box_append(cb, (*st).vim_cl_entry);
    gtk::gtk_box_append(cb, (*st).vim_cl_echo);
    (*st).vim_commandline = commandline;

    // Each window has its status line (the tagbar has its own); the
    // command line is under them all
    gtk::gtk_widget_set_visible((*st).vim_statusline, FALSE);
    let holder = if (*tab).window.is_null() { vim_box } else { (*tab).window };
    gtk::gtk_box_append(holder.cast(), (*st).vim_statusline);
    gtk::gtk_box_append(vim_box.cast(), (*st).vim_commandline);
    (*st).vim_box = vim_box;
}

struct SharedEngine {
    engine: Rc<VimEngine>,
    host: Rc<TabHost>,
    tabs: Vec<*mut EditorTab>, // the tabs using it, newest first
}

/// The host side of an engine: the tab whose view has the focus (a split
/// file's views share one engine)
struct TabHost {
    tab: Cell<*mut EditorTab>,
}

impl TabHost {
    fn data(&self) -> *mut c_void {
        self.tab.get().cast()
    }
}

// The hosting tab is open while it hosts the engine (release_engine()
// hands the engine to another tab or drops it)
impl VimHost for TabHost {
    fn message(&self, text: &[u8], error: bool) {
        let t = crate::glib::cstring(text);
        // SAFETY: the hosting tab; a C string
        unsafe { set_echo(self.tab.get(), t.as_ptr(), error) }
    }
    fn state_changed(&self) {
        on_state_changed(self.data())
    }
    fn cmdline_open(&self, prompt: u32, text: &[u8]) -> bool {
        let t = crate::glib::cstring(text);
        on_cmdline_open(self.data(), prompt, t.as_ptr());
        true
    }
    fn ex_command(&self, name: &[u8], bang: bool, args: &[u8], want_err: bool) -> Option<(bool, Option<Vec<u8>>)> {
        let (n, a) = (crate::glib::cstring(name), crate::glib::cstring(args));
        let mut err: *mut c_char = null_mut();
        let handled =
            on_ex_command(self.data(), n.as_ptr(), bang as Gboolean, a.as_ptr(), if want_err { &mut err } else { null_mut() })
            != FALSE;
        // SAFETY: err is NULL or a message allocated for us
        Some((handled, unsafe { crate::glib::take(err) }))
    }
    fn scroll(&self, how: c_int, lines: c_int) {
        on_scroll(self.data(), how, lines)
    }
    fn visible_lines(&self) -> Option<(c_int, c_int)> {
        let (mut f, mut l) = (0, 0);
        (on_visible_lines(self.data(), &mut f, &mut l) != FALSE).then_some((f, l))
    }
    fn clipboard_set(&self, text: &[u8]) {
        let t = crate::glib::cstring(text);
        on_clipboard_set(self.data(), t.as_ptr())
    }
    fn file_name(&self) -> Option<Vec<u8>> {
        // SAFETY: NULL or the tab's name or path
        unsafe { crate::glib::cstr(on_file_name(self.data())) }.map(<[u8]>::to_vec)
    }
    fn goto_definition(&self, _word: &[u8], declaration: bool) -> bool {
        on_goto_definition(self.data(), declaration as Gboolean) != FALSE
    }
    fn jump_history(&self, older: bool) -> bool {
        on_jump_history(self.data(), older as Gboolean) != FALSE
    }
    fn keyword_help(&self, _word: &[u8]) -> bool {
        on_keyword_help(self.data()) != FALSE
    }
    fn references(&self) -> bool {
        on_references(self.data()) != FALSE
    }
    fn diagnostic_step(&self, next: bool) -> bool {
        on_diagnostic_step(self.data(), next as Gboolean) != FALSE
    }
    /// %: the \begin / \end of a LaTeX environment
    fn match_pair(&self, it: &mut gtk4::TextIter) -> bool {
        // SAFETY: the hosting tab; an iterator of its buffer
        unsafe { editor_latex_match_pair(self.tab.get(), it.to_glib_none_mut().0) != FALSE }
    }
    /// Visual an / in: expand / shrink the selection
    fn select_node(&self, grow: bool, count: c_int) -> bool {
        editor_expand_run(self.tab.get(), grow as Gboolean, count) != FALSE
    }
    fn goto_implementation(&self, type_definition: bool) -> bool {
        on_goto_implementation(self.data(), type_definition as Gboolean) != FALSE
    }
    fn fold(&self, command: u32) -> bool {
        on_fold(self.data(), command) != FALSE
    }
}

/// The tab hosting tab's engine (NULL: none)
///
/// # Safety
/// `tab` is an editor tab.
pub unsafe fn vim_host_tab(tab: *mut EditorTab) -> *mut EditorTab {
    let shared = shared_of(tab);
    if shared.is_null() {
        null_mut()
    } else {
        (*shared).host.tab.get()
    }
}

unsafe fn shared_of(tab: *mut EditorTab) -> *mut SharedEngine {
    gobject::g_object_get_data((*tab).buffer.cast(), SHARED_ENGINE_KEY.as_ptr()).cast()
}

fn on_view_focus_enter(tab: *mut EditorTab) {
    // SAFETY: the tab of the view (vim_build_ui()), which it outlives
    unsafe {
        let st = state_of(tab);
        let shared = shared_of(tab);
        if st.is_null() || (*st).vim.is_none() || shared.is_null() || (*shared).host.tab.get() == tab {
            return;
        }
        (*shared).host.tab.set(tab);
        on_state_changed(tab.cast());
    }
}

/// # Safety
/// `tab` is an editor tab whose Vim widgets are built.
pub unsafe extern "C" fn vim_activate(tab: *mut EditorTab) {
    let st = state_of(tab);
    let shared = if (*st).vim.is_none() { shared_of(tab) } else { null_mut() };
    if !shared.is_null() {
        (*st).vim = Some((*shared).engine.clone());
        (*shared).tabs.insert(0, tab);
        (*shared).host.tab.set(tab);
    }
    if (*st).vim.is_none() {
        let host = Rc::new(TabHost { tab: Cell::new(tab) });
        let Some(buffer) = obj_ref::<gtk4::TextBuffer>((*tab).buffer.cast()) else { return };
        let e = VimEngine::new(&buffer, Some(host.clone()));
        (*st).vim = Some(e.clone());
        let shared = Box::into_raw(Box::new(SharedEngine { engine: e, host, tabs: vec![tab] }));
        gobject::g_object_set_data((*tab).buffer.cast(), SHARED_ENGINE_KEY.as_ptr(), shared.cast());
    }
    clip_watch_add(tab);
    hide_cmdline(st);
    gtk::gtk_text_view_set_overwrite((*tab).view.cast(), FALSE);
    filler_lines_set((*tab).view, TRUE);
    gtk::gtk_widget_set_visible((*st).vim_statusline, TRUE);
    editor_tagbar_set_vim(tab, (*st).vim_statusline, (*st).vim_commandline);
    if let Some(e) = engine_of(st) {
        engine::reset(&e);
    }
    on_state_changed(tab.cast());
    gtk::gtk_widget_grab_focus((*tab).view); // also after picking Vim in a menu
}

unsafe fn release_engine(st: *mut EditorModeState) {
    let tab = (*st).tab;
    clip_watch_remove(tab);
    let shared = shared_of(tab);
    if !shared.is_null() && (*st).vim.as_ref().is_some_and(|e| Rc::ptr_eq(e, &(*shared).engine)) {
        if let Some(i) = (*shared).tabs.iter().position(|t| *t == tab) {
            (*shared).tabs.remove(i);
        }
        if let Some(&next) = (*shared).tabs.first() {
            // Another view keeps the engine: it hosts it from now on
            if (*shared).host.tab.get() == tab {
                (*shared).host.tab.set(next);
            }
            (*st).vim = None;
            return;
        }
        gobject::g_object_set_data((*tab).buffer.cast(), SHARED_ENGINE_KEY.as_ptr(), null_mut());
        drop(Box::from_raw(shared));
    }
    (*st).vim = None; // the engine goes with its last reference
}

/// # Safety
/// `tab` is an editor tab.
pub unsafe extern "C" fn vim_deactivate(tab: *mut EditorTab) {
    let st = state_of(tab);
    if st.is_null() {
        return;
    }
    gtk::gtk_widget_set_visible((*st).vim_statusline, FALSE);
    editor_tagbar_set_vim(tab, null_mut(), null_mut());
    if (*st).vim.is_none() {
        return;
    }
    release_engine(st);
    hide_cmdline(st);
    gtk::gtk_text_view_set_overwrite((*tab).view.cast(), FALSE);
    filler_lines_set((*tab).view, FALSE);
}

/// The tab is being destroyed: its widgets may already be gone
///
/// # Safety
/// `tab` is an editor tab.
pub unsafe extern "C" fn vim_free(tab: *mut EditorTab) {
    let st = state_of(tab);
    if st.is_null() {
        return;
    }
    if (*st).vim.is_some() {
        release_engine(st);
    }
    wild_free(st);
    glib::g_free((*st).vim_hist_prefix.cast());
    (*st).vim_hist_prefix = null_mut();
}

/// # Safety
/// `tab` is an editor tab.
pub unsafe extern "C" fn vim_claims_key(tab: *mut EditorTab, keyval: c_uint, state: c_uint) -> Gboolean {
    let st = state_of(tab);
    if st.is_null() || (*st).vim.is_none() {
        return FALSE;
    }
    if state & gdk::GDK_CONTROL_MASK == 0 || state & (gdk::GDK_SHIFT_MASK | gdk::GDK_ALT_MASK) != 0 {
        return FALSE;
    }
    let k = gdk::gdk_keyval_to_lower(keyval);
    // Ctrl-R redoes, Ctrl-T indents in Insert (the window binds them otherwise)
    (k == key(gdk::GDK_KEY_r) || (k == key(gdk::GDK_KEY_t) && vim_is_inserting(tab) != FALSE)) as Gboolean
}

/// Ctrl+W w / W / h / l...: focus another panel; Ctrl+W c: close the tab,
/// asking first when it has unsaved changes (nav_keys.rs)
unsafe fn handle_window_command(tab: *mut EditorTab, st: *mut EditorModeState, keyval: c_uint, state: c_uint)
                                -> Gboolean {
    // Split view keys (Ctrl held or not): s / S split below, v to the
    // right, o keeps only this view, q quits it (like :q)
    if state & gdk::GDK_ALT_MASK == 0 {
        let k = gdk::gdk_keyval_to_lower(keyval);
        if k == key(gdk::GDK_KEY_s) || k == key(gdk::GDK_KEY_v) || k == key(gdk::GDK_KEY_o) || k == key(gdk::GDK_KEY_q) {
            (*st).vim_ctrl_w = FALSE;
            set_echo(tab, c"".as_ptr(), false);
            if k == key(gdk::GDK_KEY_o) {
                only_view(tab);
            } else if k == key(gdk::GDK_KEY_q) {
                let mut err: *mut c_char = null_mut();
                if !close_tab(tab, false, &mut err) {
                    set_echo(tab, err, true);
                }
                glib::g_free(err.cast());
            } else {
                defer_split(tab, if k == key(gdk::GDK_KEY_v) { EDITOR_MOVE_RIGHT } else { EDITOR_MOVE_DOWN });
            }
            return TRUE;
        }
    }
    let mut next: c_int = nav_keys::PREFIX_NONE;
    let action = nav_keys::nav_keys_lookup(nav_keys::VIM, nav_keys::PREFIX_CTRL_W, keyval, state, Some(&mut next));
    if action == nav_keys::PENDING {
        return TRUE; // a modifier pressed alone
    }
    (*st).vim_ctrl_w = FALSE;
    set_echo(tab, c"".as_ptr(), false);
    if action == nav_keys::PANEL_NEXT {
        app_emit((*tab).app, APP_EVENT_FOCUS_NEXT_PANEL);
    } else if action == nav_keys::PANEL_PREV {
        app_emit((*tab).app, APP_EVENT_FOCUS_PREV_PANEL);
    } else if action == nav_keys::TAB_CLOSE {
        defer_close(tab);
    }
    TRUE
}

/// # Safety
/// `tab` is an editor tab.
pub unsafe extern "C" fn vim_cancel_pending(tab: *mut EditorTab) -> Gboolean {
    let st = state_of(tab);
    if st.is_null() {
        return FALSE;
    }
    let mut had = (*st).vim_ctrl_w != FALSE;
    (*st).vim_ctrl_w = FALSE;
    if engine_of(st).is_some_and(|e| engine::cancel_pending(&e)) {
        had = true;
    }
    if had {
        set_echo(tab, c"".as_ptr(), false);
    }
    had as Gboolean
}

/// Normal mode, no command being typed
fn engine_idle(e: &VimEngine) -> bool {
    engine::mode(e) == VIM_MODE_NORMAL && engine::pending_keys(e).is_empty()
}

/// # Safety
/// `tab` is an editor tab, `st` its mode state.
pub unsafe extern "C" fn vim_handle_key(tab: *mut EditorTab, st: *mut EditorModeState, keyval: c_uint, state: c_uint)
                                        -> Gboolean {
    let Some(e) = engine_of(st) else { return FALSE };
    if (*st).vim_ctrl_w != FALSE {
        return handle_window_command(tab, st, keyval, state);
    }
    if vim_is_inserting(tab) != FALSE
       && state & gdk::GDK_CONTROL_MASK != 0
       && state & (gdk::GDK_SHIFT_MASK | gdk::GDK_ALT_MASK) == 0
       && keyval == key(gdk::GDK_KEY_space)
    {
        code_complete_trigger((*tab).app, tab);
        return TRUE;
    }
    let k = vim_key_from_gdk(keyval, state);
    if k == 0 {
        return FALSE;
    }
    if k == ctrl(b'w') && engine_idle(&e) {
        (*st).vim_ctrl_w = TRUE;
        set_echo(tab, c"^W".as_ptr(), false);
        return TRUE;
    }
    if (*st).vim_echo_sticky != FALSE {
        set_echo(tab, c"".as_ptr(), false); // a listing (:reg) goes away
    }
    let handled = engine::feed(&e, k);
    if vim_is_inserting(tab) == FALSE {
        code_complete_hide(tab);
    }
    handled as Gboolean
}
