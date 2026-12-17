//! LaTeX keys of the editor tabs of .tex, .ltx, .sty and .cls files
//! (src/editor/editor_modes_private.h, docs/keyboard.md "LaTeX"): commands
//! and environments inserted around the selection, Enter closing an open
//! \begin, moves between \begin and \end, and the linked names of a
//! \begin{name} and its \end{name}.

use crate::editor::editor_modes::editor_mode_message;
use crate::editor::editor_emacs::emacs_prompt;
use crate::editor::editor_vim::vim_is_inserting;
use crate::code::code_symbol::{code_lang_from_name, LANG_LATEX};
use crate::core::app_types::EditorTab;
use crate::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM};
use crate::editor::editor_fold::editor_fold_emacs_prefix;
use crate::editor::editor_modes_private::{connect, EditorModeState, EMACS_MINI_NONE, EMACS_PREFIX_NONE};
use crate::gettext::tr_static;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::latex::latex_edit::{latex_edit_enclosing, latex_edit_env_to_close, latex_edit_partner,
                               latex_edit_token_at, latex_edit_valid_name, LatexEnvToken};
use crate::vim::vim_engine::vim_engine_undoing;
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_new_empty, app_dialog_run, app_dialog_set_default_response,
                             app_dialog_set_width};
use gtk4::ffi as gtk;
use gtk4::ffi::{GtkTextBuffer, GtkTextIter, GtkTextMark, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{addr_of_mut, null_mut};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

const VIEW_KEY: &CStr = c"editor-latex";
/// One level of indentation inside a new environment (as Tab indents)
const INDENT_UNIT: &str = "    ";

/// APP_RESPONSE_OK, APP_RESPONSE_CANCEL (dialog.h)
const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;

/// LatexPrefix
const PREFIX_NONE: c_int = 0;
const PREFIX_C_C: c_int = 1; // Emacs C-c
const PREFIX_C_C_C_F: c_int = 2; // Emacs C-c C-f (font commands)

/// State of one editor view
struct LatexView {
    tab: *mut EditorTab,
    buffer: *mut GtkTextBuffer, // referenced
    // The name being typed in a \begin / \end, and its partner's
    own_start: *mut GtkTextMark,
    own_end: *mut GtkTextMark,
    other_start: *mut GtkTextMark,
    other_end: *mut GtkTextMark,
    linked: bool,
    prefix: c_int,
}

type LV = *mut LatexView;

/// The partner is being renamed (the views of a file share its buffer)
static MIRRORING: AtomicBool = AtomicBool::new(false);
/// An undo or a redo replays edits: their partners' edits come with them
static REPLAYING: AtomicI32 = AtomicI32::new(0);
/// Names offered next by the prompts
static mut LAST_ENV: *mut c_char = null_mut();
static mut LAST_COMMAND: *mut c_char = null_mut();

unsafe fn is_latex(tab: *mut EditorTab) -> bool {
    if tab.is_null() || (*tab).path.is_null() || code_lang_from_name((*tab).path) != LANG_LATEX {
        return false;
    }
    let dot = libc::strrchr((*tab).path, b'.' as c_int);
    dot.is_null() || glib::g_ascii_strcasecmp(dot, c".bib".as_ptr()) != 0
}

unsafe fn view_of(tab: *mut EditorTab) -> LV {
    if !tab.is_null() && !(*tab).view.is_null() {
        gobject::g_object_get_data((*tab).view.cast(), VIEW_KEY.as_ptr()) as LV
    } else {
        null_mut()
    }
}

unsafe fn iter() -> GtkTextIter {
    std::mem::zeroed()
}

unsafe fn bytes<'a>(s: *const c_char) -> &'a [u8] {
    CStr::from_ptr(s).to_bytes()
}

// ---------------------------------------------------------------------------
// Text and places
// ---------------------------------------------------------------------------

/// The whole text, pictures kept (U+FFFC) so that offsets match the iters
unsafe fn buffer_text(buffer: *mut GtkTextBuffer, len: &mut usize) -> *mut c_char {
    let (mut s, mut e) = (iter(), iter());
    gtk::gtk_text_buffer_get_bounds(buffer, &mut s, &mut e);
    let text = gtk::gtk_text_buffer_get_slice(buffer, &s, &e, TRUE);
    *len = libc::strlen(text);
    text
}

unsafe fn byte_of(text: *const c_char, it: *const GtkTextIter) -> usize {
    glib::g_utf8_offset_to_pointer(text, gtk::gtk_text_iter_get_offset(it) as std::ffi::c_long).offset_from(text) as usize
}

unsafe fn iter_at_byte(buffer: *mut GtkTextBuffer, text: *const c_char, byte: usize, it: *mut GtkTextIter) {
    gtk::gtk_text_buffer_get_iter_at_offset(buffer, it, glib::g_utf8_pointer_to_offset(text, text.add(byte)) as c_int);
}

unsafe fn cursor_iter(buffer: *mut GtkTextBuffer, it: *mut GtkTextIter) {
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, it, gtk::gtk_text_buffer_get_insert(buffer));
}

/// The white space starting the line of it
unsafe fn line_indent(it: *const GtkTextIter) -> *mut c_char {
    let mut s = *it;
    gtk::gtk_text_iter_set_line_offset(&mut s, 0);
    let mut e = s;
    while gtk::gtk_text_iter_ends_line(&e) == FALSE
        && (gtk::gtk_text_iter_get_char(&e) == ' ' as u32 || gtk::gtk_text_iter_get_char(&e) == '\t' as u32)
    {
        gtk::gtk_text_iter_forward_char(&mut e);
    }
    gtk::gtk_text_iter_get_slice(&s, &e)
}

unsafe fn blank_slice(s: *const GtkTextIter, e: *const GtkTextIter) -> bool {
    let slice = gtk::gtk_text_iter_get_slice(s, e);
    let blank = *glib::g_strchomp(glib::g_strchug(slice)) == 0;
    glib::g_free(slice.cast());
    blank
}

/// Only white space from the start of the line of it up to it
unsafe fn blank_before(it: *const GtkTextIter) -> bool {
    let mut s = *it;
    gtk::gtk_text_iter_set_line_offset(&mut s, 0);
    blank_slice(&s, it)
}

unsafe fn blank_after(it: *const GtkTextIter) -> bool {
    let mut e = *it;
    if gtk::gtk_text_iter_ends_line(&e) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut e);
    }
    blank_slice(it, &e)
}

unsafe fn place_cursor(tab: *mut EditorTab, it: *const GtkTextIter) {
    gtk::gtk_text_buffer_place_cursor((*tab).buffer, it);
    gtk::gtk_text_view_scroll_mark_onscreen((*tab).view.cast(), gtk::gtk_text_buffer_get_insert((*tab).buffer));
}

unsafe fn insert(b: *mut GtkTextBuffer, it: *mut GtkTextIter, text: &[u8]) {
    gtk::gtk_text_buffer_insert(b, it, text.as_ptr().cast(), text.len() as c_int);
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// \name{selection}, or \name{} with the cursor between the braces
unsafe fn wrap_command(tab: *mut EditorTab, name: &[u8]) {
    let b = (*tab).buffer;
    let (mut s, mut e) = (iter(), iter());
    gtk::gtk_text_buffer_begin_user_action(b);
    if gtk::gtk_text_buffer_get_selection_bounds(b, &mut s, &mut e) != FALSE {
        let sel = gtk::gtk_text_iter_get_slice(&s, &e);
        let mut text = b"\\".to_vec();
        text.extend_from_slice(name);
        text.push(b'{');
        text.extend_from_slice(bytes(sel));
        text.push(b'}');
        gtk::gtk_text_buffer_delete(b, &mut s, &mut e);
        insert(b, &mut s, &text);
        place_cursor(tab, &s);
        glib::g_free(sel.cast());
    } else {
        cursor_iter(b, &mut s);
        let mut text = b"\\".to_vec();
        text.extend_from_slice(name);
        text.extend_from_slice(b"{}");
        insert(b, &mut s, &text);
        gtk::gtk_text_iter_backward_char(&mut s);
        place_cursor(tab, &s);
    }
    gtk::gtk_text_buffer_end_user_action(b);
}

/// The lines of the selection inside \begin{name} ... \end{name}, indented;
/// without a selection, an empty environment at the cursor
unsafe fn insert_env(tab: *mut EditorTab, name: &[u8]) {
    let b = (*tab).buffer;
    let (mut s, mut e) = (iter(), iter());
    gtk::gtk_text_buffer_begin_user_action(b);
    if gtk::gtk_text_buffer_get_selection_bounds(b, &mut s, &mut e) != FALSE {
        gtk::gtk_text_iter_set_line_offset(&mut s, 0);
        if gtk::gtk_text_iter_starts_line(&e) != FALSE && gtk::gtk_text_iter_compare(&e, &s) > 0 {
            gtk::gtk_text_iter_backward_char(&mut e);
        }
        if gtk::gtk_text_iter_ends_line(&e) == FALSE {
            gtk::gtk_text_iter_forward_to_line_end(&mut e);
        }
        let indent = line_indent(&s);
        let ind = bytes(indent);
        let body = gtk::gtk_text_iter_get_slice(&s, &e);
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(ind);
        out.extend_from_slice(b"\\begin{");
        out.extend_from_slice(name);
        out.extend_from_slice(b"}\n");
        for l in bytes(body).split(|&c| c == b'\n') {
            if !l.is_empty() {
                out.extend_from_slice(INDENT_UNIT.as_bytes());
            }
            out.extend_from_slice(l);
            out.push(b'\n');
        }
        out.extend_from_slice(ind);
        out.extend_from_slice(b"\\end{");
        out.extend_from_slice(name);
        out.push(b'}');
        gtk::gtk_text_buffer_delete(b, &mut s, &mut e);
        let at = gtk::gtk_text_buffer_create_mark(b, null_mut(), &s, TRUE);
        insert(b, &mut s, &out);
        gtk::gtk_text_buffer_get_iter_at_mark(b, &mut s, at);
        gtk::gtk_text_buffer_delete_mark(b, at);
        if gtk::gtk_text_iter_ends_line(&s) == FALSE {
            gtk::gtk_text_iter_forward_to_line_end(&mut s);
        }
        place_cursor(tab, &s);
        glib::g_free(body.cast());
        glib::g_free(indent.cast());
    } else {
        cursor_iter(b, &mut s);
        let indent = line_indent(&s);
        let ind = bytes(indent);
        let break_before = !blank_before(&s);
        let break_after = !blank_after(&s);
        let mut out: Vec<u8> = Vec::new();
        if break_before {
            out.push(b'\n');
            out.extend_from_slice(ind);
        }
        out.extend_from_slice(b"\\begin{");
        out.extend_from_slice(name);
        out.extend_from_slice(b"}\n");
        out.extend_from_slice(ind);
        out.extend_from_slice(INDENT_UNIT.as_bytes());
        let inner = out.len();
        out.push(b'\n');
        out.extend_from_slice(ind);
        out.extend_from_slice(b"\\end{");
        out.extend_from_slice(name);
        out.push(b'}');
        if break_after {
            out.push(b'\n');
            out.extend_from_slice(ind);
        }
        let chars = glib::g_utf8_strlen(out.as_ptr().cast(), inner as isize) as c_int;
        let offset = gtk::gtk_text_iter_get_offset(&s) + chars;
        insert(b, &mut s, &out);
        gtk::gtk_text_buffer_get_iter_at_offset(b, &mut s, offset);
        place_cursor(tab, &s);
        glib::g_free(indent.cast());
    }
    gtk::gtk_text_buffer_end_user_action(b);
}

/// Enter after an open \begin{name}: the new line, then \end{name}
unsafe fn close_on_enter(tab: *mut EditorTab) -> bool {
    let b = (*tab).buffer;
    if gtk::gtk_text_buffer_get_has_selection(b) != FALSE {
        return false;
    }
    let mut cur = iter();
    cursor_iter(b, &mut cur);
    let mut len = 0usize;
    let text = buffer_text(b, &mut len);
    let name = latex_edit_env_to_close(text, len, byte_of(text, &cur));
    glib::g_free(text.cast());
    if name.is_null() {
        return false;
    }
    let indent = line_indent(&cur);
    let ind = bytes(indent);
    let mut inner = b"\n".to_vec();
    inner.extend_from_slice(ind);
    inner.extend_from_slice(if ind.contains(&b'\t') { b"\t" } else { INDENT_UNIT.as_bytes() });
    let mut end = b"\n".to_vec();
    end.extend_from_slice(ind);
    end.extend_from_slice(b"\\end{");
    end.extend_from_slice(bytes(name));
    end.push(b'}');
    gtk::gtk_text_buffer_begin_user_action(b);
    insert(b, &mut cur, &inner);
    let at = gtk::gtk_text_buffer_create_mark(b, null_mut(), &cur, TRUE);
    insert(b, &mut cur, &end);
    gtk::gtk_text_buffer_get_iter_at_mark(b, &mut cur, at);
    gtk::gtk_text_buffer_delete_mark(b, at);
    place_cursor(tab, &cur);
    gtk::gtk_text_buffer_end_user_action(b);
    glib::g_free(indent.cast());
    glib::g_free(name.cast());
    true
}

fn no_token() -> LatexEnvToken {
    LatexEnvToken { begin: FALSE, start: 0, end: 0, name_start: 0, name_end: 0 }
}

/// Emacs C-c ]: \end{name} of the environment left open around the cursor
unsafe fn close_env(tab: *mut EditorTab) {
    let b = (*tab).buffer;
    let mut cur = iter();
    cursor_iter(b, &mut cur);
    let mut len = 0usize;
    let text = buffer_text(b, &mut len);
    let (mut begin, mut end) = (no_token(), no_token());
    let mut closed: Gboolean = TRUE;
    if latex_edit_enclosing(text, len, byte_of(text, &cur), &mut begin, &mut end, &mut closed) == FALSE
        || closed != FALSE
    {
        editor_mode_message(tab, c"No open environment here".as_ptr());
        glib::g_free(text.cast());
        return;
    }
    let mut bi = iter();
    iter_at_byte(b, text, begin.start, &mut bi);
    let indent = line_indent(&bi);
    let all = std::slice::from_raw_parts(text as *const u8, len);
    gtk::gtk_text_buffer_begin_user_action(b);
    if blank_before(&cur) {
        let mut ls = cur;
        gtk::gtk_text_iter_set_line_offset(&mut ls, 0);
        gtk::gtk_text_buffer_delete(b, &mut ls, &mut cur);
    } else {
        insert(b, &mut cur, b"\n");
    }
    let mut out = bytes(indent).to_vec();
    out.extend_from_slice(b"\\end{");
    out.extend_from_slice(&all[begin.name_start..begin.name_end]);
    out.push(b'}');
    insert(b, &mut cur, &out);
    place_cursor(tab, &cur);
    gtk::gtk_text_buffer_end_user_action(b);
    glib::g_free(indent.cast());
    glib::g_free(text.cast());
}

#[derive(PartialEq, Clone, Copy)]
enum GoTo {
    Match, // the partner of the \begin / \end at the cursor, else the \begin around it
    Begin, // the \begin around the cursor (again: the one around that)
    End,   // after the \end around the cursor (again: the one around that)
}

unsafe fn go_to(tab: *mut EditorTab, wher: GoTo) {
    let b = (*tab).buffer;
    let mut cur = iter();
    cursor_iter(b, &mut cur);
    let mut len = 0usize;
    let text = buffer_text(b, &mut len);
    let at = byte_of(text, &cur);
    let (mut tok, mut other, mut begin, mut end) = (no_token(), no_token(), no_token(), no_token());
    let mut closed: Gboolean = FALSE;
    let mut found = false;
    let mut dest = 0usize;
    if wher == GoTo::Match && latex_edit_token_at(text, len, at, FALSE, &mut tok) != FALSE {
        found = latex_edit_partner(text, len, &tok, &mut other) != FALSE;
        dest = other.start;
    } else if latex_edit_enclosing(text, len, at, &mut begin, &mut end, &mut closed) != FALSE {
        if wher != GoTo::End {
            found = true;
            dest = begin.start;
        } else if closed != FALSE && end.end == at {
            // Already there: the end of the environment around this one
            let from = begin.start;
            found = latex_edit_enclosing(text, len, from, &mut begin, &mut end, &mut closed) != FALSE && closed != FALSE;
            dest = end.end;
        } else {
            found = closed != FALSE;
            dest = end.end;
        }
    }
    if found {
        let mut it = iter();
        iter_at_byte(b, text, dest, &mut it);
        place_cursor(tab, &it);
    } else {
        let msg = if wher == GoTo::End { c"No closed environment here" } else { c"No environment here" };
        editor_mode_message(tab, msg.as_ptr());
    }
    glib::g_free(text.cast());
}

// ---------------------------------------------------------------------------
// Prompts
// ---------------------------------------------------------------------------

unsafe fn default_env() -> *const c_char {
    let last = *addr_of_mut!(LAST_ENV);
    if last.is_null() { c"itemize".as_ptr() } else { last }
}

unsafe fn default_command() -> *const c_char {
    let last = *addr_of_mut!(LAST_COMMAND);
    if last.is_null() { c"emph".as_ptr() } else { last }
}

/// Use the name answered (the default when empty): TRUE when valid
unsafe fn take_answer(tab: *mut EditorTab, answer: *const c_char, env: bool) -> bool {
    let mut name = glib::g_strchomp(glib::g_strchug(glib::g_strdup(if answer.is_null() { c"".as_ptr() } else { answer })));
    if *name == b'\\' as c_char && !env {
        libc::memmove(name.cast(), name.add(1).cast(), libc::strlen(name));
    }
    if *name == 0 {
        glib::g_free(name.cast());
        name = glib::g_strdup(if env { default_env() } else { default_command() });
    }
    if latex_edit_valid_name(name, -1) == FALSE {
        let msg = if env { c"Not an environment name" } else { c"Not a command name" };
        editor_mode_message(tab, msg.as_ptr());
        glib::g_free(name.cast());
        return false;
    }
    if env {
        insert_env(tab, bytes(name));
        glib::g_free((*addr_of_mut!(LAST_ENV)).cast());
        *addr_of_mut!(LAST_ENV) = name;
    } else {
        wrap_command(tab, bytes(name));
        glib::g_free((*addr_of_mut!(LAST_COMMAND)).cast());
        *addr_of_mut!(LAST_COMMAND) = name;
    }
    true
}

unsafe extern "C" fn on_emacs_answer(tab: *mut EditorTab, text: *const c_char, data: *mut c_char) {
    take_answer(tab, text, glib::g_strcmp0(data, c"env".as_ptr()) == 0);
}

unsafe fn emacs_ask(tab: *mut EditorTab, env: bool) {
    let mut text: Vec<u8> = if env { b"Environment type (default ".to_vec() } else { b"Macro (default ".to_vec() };
    text.extend_from_slice(bytes(if env { default_env() } else { default_command() }));
    text.extend_from_slice(b"): ");
    let prompt = glib::g_strndup(text.as_ptr().cast(), text.len());
    emacs_prompt(tab, prompt, c"".as_ptr(), Some(on_emacs_answer),
                 glib::g_strdup(if env { c"env".as_ptr() } else { c"command".as_ptr() }));
    glib::g_free(prompt.cast());
}

/// Notepad: the name in an AppDialog
unsafe fn dialog_ask(tab: *mut EditorTab, env: bool) {
    let app = (*tab).app;
    let title = if env { tr_static("Insert Environment") } else { tr_static("Wrap in Command") };
    let dlg = app_dialog_new_empty(title, (*app).window);
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    let ok = app_dialog_add_button(dlg.cast(), if env { tr_static("_Insert") } else { tr_static("_Wrap") },
                                   APP_RESPONSE_OK);
    gtk::gtk_widget_add_css_class(ok, c"suggested-action".as_ptr());
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    app_dialog_set_width(dlg.cast(), 380);
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 6);
    gtk::gtk_widget_set_margin_top(bx, 14);
    gtk::gtk_widget_set_margin_bottom(bx, 14);
    gtk::gtk_widget_set_margin_start(bx, 16);
    gtk::gtk_widget_set_margin_end(bx, 16);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), bx);
    let label = gtk::gtk_label_new(if env {
        tr_static("Environment name (itemize, figure, align*...)")
    } else {
        tr_static("Command name, without the backslash (emph, textbf, underline...)")
    });
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_wrap(label.cast(), TRUE);
    gtk::gtk_box_append(bx.cast(), label);
    let entry = gtk::gtk_entry_new();
    gtk::gtk_editable_set_text(entry.cast(), if env { default_env() } else { default_command() });
    gtk::gtk_entry_set_activates_default(entry.cast(), TRUE);
    gtk::gtk_box_append(bx.cast(), entry);
    let mut answer: *mut c_char = null_mut();
    if app_dialog_run(dlg.cast(), entry) == APP_RESPONSE_OK {
        answer = glib::g_strdup(gtk::gtk_editable_get_text(entry.cast()));
    }
    app_dialog_destroy(dlg.cast());
    if !answer.is_null() {
        take_answer(tab, answer, env);
    }
    glib::g_free(answer.cast());
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

fn is_enter(keyval: c_uint, state: c_uint) -> bool {
    (keyval == gdk::GDK_KEY_Return as c_uint || keyval == gdk::GDK_KEY_KP_Enter as c_uint)
        && state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK) == 0
}

fn is_letter(keyval: c_uint, lower: c_int) -> bool {
    // SAFETY: a pure function of the keyval
    unsafe { gdk::gdk_keyval_to_lower(keyval) == lower as c_uint }
}

unsafe fn notepad_key(tab: *mut EditorTab, st: *mut EditorModeState, keyval: c_uint, state: c_uint) -> bool {
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let shift = state & gdk::GDK_SHIFT_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    if (*st).np_chord_k != FALSE {
        // Ctrl+K Ctrl+E: environment; Ctrl+K Ctrl+W: command (other second
        // keys stay the chord's)
        if !ctrl || alt || (!is_letter(keyval, gdk::GDK_KEY_e) && !is_letter(keyval, gdk::GDK_KEY_w)) {
            return false;
        }
        (*st).np_chord_k = FALSE;
        if !(*st).np_status_label.is_null() {
            gtk::gtk_label_set_text((*st).np_status_label.cast(), c"".as_ptr());
        }
        dialog_ask(tab, is_letter(keyval, gdk::GDK_KEY_e));
        return true;
    }
    if is_enter(keyval, state) {
        return close_on_enter(tab);
    }
    if ctrl && !shift && !alt && (is_letter(keyval, gdk::GDK_KEY_b) || is_letter(keyval, gdk::GDK_KEY_i)) {
        wrap_command(tab, if is_letter(keyval, gdk::GDK_KEY_b) { b"textbf" } else { b"textit" });
        return true;
    }
    if ctrl && shift && !alt && (keyval == gdk::GDK_KEY_backslash as c_uint || keyval == gdk::GDK_KEY_bar as c_uint) {
        go_to(tab, GoTo::Match);
        return true;
    }
    false
}

unsafe fn emacs_key(tab: *mut EditorTab, st: *mut EditorModeState, lv: LV, keyval: c_uint, state: c_uint) -> bool {
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    if (*st).emacs_prefix != EMACS_PREFIX_NONE || (*st).emacs_mini_mode != EMACS_MINI_NONE {
        return false;
    }
    let prefix = if lv.is_null() { PREFIX_NONE } else { (*lv).prefix };
    if !lv.is_null() {
        (*lv).prefix = PREFIX_NONE;
    }
    if prefix == PREFIX_C_C {
        if ctrl && is_letter(keyval, gdk::GDK_KEY_e) {
            emacs_ask(tab, true);
        } else if ctrl && is_letter(keyval, gdk::GDK_KEY_m) {
            emacs_ask(tab, false);
        } else if ctrl && is_letter(keyval, gdk::GDK_KEY_f) {
            (*lv).prefix = PREFIX_C_C_C_F;
            editor_mode_message(tab, c"C-c C-f-".as_ptr());
        } else if !ctrl && !alt && keyval == gdk::GDK_KEY_bracketright as c_uint {
            close_env(tab);
        } else if !ctrl && !alt && keyval == gdk::GDK_KEY_at as c_uint {
            editor_fold_emacs_prefix(tab); // C-c @: hideshow
        } else if ctrl && is_letter(keyval, gdk::GDK_KEY_g) {
            editor_mode_message(tab, c"Quit".as_ptr());
        } else {
            editor_mode_message(tab, c"C-c: this key is not a LaTeX command".as_ptr());
        }
        return true;
    }
    if prefix == PREFIX_C_C_C_F {
        let name: Option<&[u8]> = if !ctrl {
            None
        } else if is_letter(keyval, gdk::GDK_KEY_b) {
            Some(b"textbf")
        } else if is_letter(keyval, gdk::GDK_KEY_i) {
            Some(b"textit")
        } else if is_letter(keyval, gdk::GDK_KEY_e) {
            Some(b"emph")
        } else if is_letter(keyval, gdk::GDK_KEY_t) {
            Some(b"texttt")
        } else {
            None
        };
        match name {
            Some(name) => wrap_command(tab, name),
            None => {
                let msg = if ctrl && is_letter(keyval, gdk::GDK_KEY_g) {
                    c"Quit"
                } else {
                    c"C-c C-f: C-b, C-i, C-e or C-t"
                };
                editor_mode_message(tab, msg.as_ptr());
            }
        }
        return true;
    }
    if is_enter(keyval, state) {
        return close_on_enter(tab);
    }
    if ctrl && !alt && is_letter(keyval, gdk::GDK_KEY_c) && !lv.is_null() {
        (*lv).prefix = PREFIX_C_C;
        editor_mode_message(tab, c"C-c-".as_ptr());
        return true;
    }
    if ctrl && alt && (is_letter(keyval, gdk::GDK_KEY_a) || is_letter(keyval, gdk::GDK_KEY_e)) {
        go_to(tab, if is_letter(keyval, gdk::GDK_KEY_a) { GoTo::Begin } else { GoTo::End });
        return true;
    }
    false
}

fn is_modifier(keyval: c_uint) -> bool {
    [
        gdk::GDK_KEY_Control_L, gdk::GDK_KEY_Control_R, gdk::GDK_KEY_Shift_L, gdk::GDK_KEY_Shift_R,
        gdk::GDK_KEY_Alt_L, gdk::GDK_KEY_Alt_R, gdk::GDK_KEY_Meta_L, gdk::GDK_KEY_Meta_R, gdk::GDK_KEY_Super_L,
        gdk::GDK_KEY_Super_R, gdk::GDK_KEY_ISO_Level3_Shift, gdk::GDK_KEY_Caps_Lock,
    ]
    .iter()
    .any(|&k| k as c_uint == keyval)
}

/// LaTeX keys of the tab (FALSE: not one, left to the mode)
///
/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn editor_latex_handle_key(tab: *mut EditorTab, keyval: c_uint, state: c_uint) -> Gboolean {
    if is_modifier(keyval) || !is_latex(tab) || (*tab).mode_state.is_null() || (*tab).buffer.is_null() {
        return FALSE;
    }
    let st = (*tab).mode_state as *mut EditorModeState;
    let done = match (*tab).mode {
        EDITOR_MODE_NOTEPAD => notepad_key(tab, st, keyval, state),
        EDITOR_MODE_EMACS => emacs_key(tab, st, view_of(tab), keyval, state),
        EDITOR_MODE_VIM => vim_is_inserting(tab) != FALSE && is_enter(keyval, state) && close_on_enter(tab),
        _ => false,
    };
    done as Gboolean
}

/// Vim %: the partner of the \begin / \end at pos, moved there (TRUE)
///
/// # Safety
/// `tab` is NULL or an editor tab, `pos` NULL or an iterator of its buffer.
#[no_mangle]
pub unsafe extern "C" fn editor_latex_match_pair(tab: *mut EditorTab, pos: *mut GtkTextIter) -> Gboolean {
    if !is_latex(tab) || pos.is_null() {
        return FALSE;
    }
    let mut len = 0usize;
    let text = buffer_text((*tab).buffer, &mut len);
    let (mut tok, mut other) = (no_token(), no_token());
    let found = latex_edit_token_at(text, len, byte_of(text, pos), FALSE, &mut tok) != FALSE
        && latex_edit_partner(text, len, &tok, &mut other) != FALSE;
    if found {
        iter_at_byte((*tab).buffer, text, other.start, pos);
    }
    glib::g_free(text.cast());
    found as Gboolean
}

/// Vim :Env [name]
///
/// # Safety
/// `tab` is NULL or an editor tab, `args` NULL or a C string, `error` NULL
/// or a place for an error.
#[no_mangle]
pub unsafe extern "C" fn editor_latex_env_command(tab: *mut EditorTab, args: *const c_char, error: *mut *mut c_char)
                                                  -> Gboolean {
    if !is_latex(tab) {
        if !error.is_null() {
            *error = glib::g_strdup(c":Env works in LaTeX files only".as_ptr());
        }
        return FALSE;
    }
    if !take_answer(tab, args, true) {
        if !error.is_null() {
            *error = glib::g_strdup(c"E474: Invalid argument".as_ptr());
        }
        return FALSE;
    }
    TRUE
}

// ---------------------------------------------------------------------------
// Linked names: typing in a \begin{name} or an \end{name} renames the other
// ---------------------------------------------------------------------------

unsafe fn set_mark(b: *mut GtkTextBuffer, mark: &mut *mut GtkTextMark, it: *const GtkTextIter, left: bool) {
    if mark.is_null() {
        *mark = gtk::gtk_text_buffer_create_mark(b, null_mut(), it, left as Gboolean);
    } else {
        gtk::gtk_text_buffer_move_mark(b, *mark, it);
    }
}

unsafe fn range_of(b: *mut GtkTextBuffer, s: *mut GtkTextMark, e: *mut GtkTextMark, si: *mut GtkTextIter,
                   ei: *mut GtkTextIter) {
    gtk::gtk_text_buffer_get_iter_at_mark(b, si, s);
    gtk::gtk_text_buffer_get_iter_at_mark(b, ei, e);
}

/// The range is still the name of an environment: between { and }
unsafe fn between_braces(s: *const GtkTextIter, e: *const GtkTextIter) -> bool {
    let mut before = *s;
    gtk::gtk_text_iter_backward_char(&mut before) != FALSE
        && gtk::gtk_text_iter_get_char(&before) == '{' as u32
        && gtk::gtk_text_iter_get_char(e) == '}' as u32
}

unsafe fn in_name(at: *const GtkTextIter, s: *const GtkTextIter, e: *const GtkTextIter) -> bool {
    gtk::gtk_text_iter_in_range(at, s, e) != FALSE || gtk::gtk_text_iter_equal(at, e) != FALSE
}

unsafe extern "C" fn on_cursor_moved(b: *mut GtkTextBuffer, _pspec: *mut c_void, view: *mut GtkWidget) {
    let lv = gobject::g_object_get_data(view.cast(), VIEW_KEY.as_ptr()) as LV;
    if lv.is_null() || MIRRORING.load(Ordering::Relaxed) {
        return;
    }
    let (mut cur, mut s, mut e) = (iter(), iter(), iter());
    cursor_iter(b, &mut cur);
    if (*lv).linked {
        range_of(b, (*lv).own_start, (*lv).own_end, &mut s, &mut e);
        if in_name(&cur, &s, &e) {
            return;
        }
        (*lv).linked = false;
    }
    if !is_latex((*lv).tab) {
        return;
    }
    // Cheap test first: the line holds a \begin or an \end
    s = cur;
    gtk::gtk_text_iter_set_line_offset(&mut s, 0);
    e = cur;
    if gtk::gtk_text_iter_ends_line(&e) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut e);
    }
    let line = gtk::gtk_text_iter_get_slice(&s, &e);
    let lb = bytes(line);
    let has = |pat: &[u8]| lb.windows(pat.len()).any(|w| w == pat);
    let maybe = has(b"\\begin") || has(b"\\end");
    glib::g_free(line.cast());
    if !maybe {
        return;
    }
    let mut len = 0usize;
    let text = buffer_text(b, &mut len);
    let (mut tok, mut other) = (no_token(), no_token());
    if latex_edit_token_at(text, len, byte_of(text, &cur), TRUE, &mut tok) != FALSE
        && latex_edit_partner(text, len, &tok, &mut other) != FALSE
    {
        let mut it = iter();
        iter_at_byte(b, text, tok.name_start, &mut it);
        set_mark(b, &mut (*lv).own_start, &it, true);
        iter_at_byte(b, text, tok.name_end, &mut it);
        set_mark(b, &mut (*lv).own_end, &it, false);
        iter_at_byte(b, text, other.name_start, &mut it);
        set_mark(b, &mut (*lv).other_start, &it, true);
        iter_at_byte(b, text, other.name_end, &mut it);
        set_mark(b, &mut (*lv).other_end, &it, false);
        (*lv).linked = true;
    }
    glib::g_free(text.cast());
}

/// After an edit at the place at (the inserted text's end, the deletion
/// point): the partner gets the name typed. at is the caller's iterator: it
/// is made valid again after the partner changed.
unsafe fn mirror(b: *mut GtkTextBuffer, view: *mut GtkWidget, at: *mut GtkTextIter) {
    let lv = gobject::g_object_get_data(view.cast(), VIEW_KEY.as_ptr()) as LV;
    if lv.is_null() || !(*lv).linked || MIRRORING.load(Ordering::Relaxed) {
        return;
    }
    let st = (*(*lv).tab).mode_state as *mut EditorModeState;
    if REPLAYING.load(Ordering::Relaxed) > 0 || (!st.is_null() && vim_engine_undoing((*st).vim) != FALSE) {
        (*lv).linked = false;
        return;
    }
    let (mut os, mut oe, mut ps, mut pe) = (iter(), iter(), iter(), iter());
    range_of(b, (*lv).own_start, (*lv).own_end, &mut os, &mut oe);
    range_of(b, (*lv).other_start, (*lv).other_end, &mut ps, &mut pe);
    // An edit elsewhere, or one that broke either name, ends the link
    if !in_name(at, &os, &oe)
        || !between_braces(&os, &oe)
        || !between_braces(&ps, &pe)
        || (gtk::gtk_text_iter_compare(&oe, &ps) > 0 && gtk::gtk_text_iter_compare(&pe, &os) > 0)
    {
        (*lv).linked = false;
        return;
    }
    let own = gtk::gtk_text_iter_get_slice(&os, &oe);
    let other = gtk::gtk_text_iter_get_slice(&ps, &pe);
    if libc::strcmp(own, other) != 0 {
        if *own == 0 || latex_edit_valid_name(own, -1) != FALSE {
            MIRRORING.store(true, Ordering::Relaxed);
            let keep = gtk::gtk_text_buffer_create_mark(b, null_mut(), at, FALSE);
            gtk::gtk_text_buffer_delete(b, &mut ps, &mut pe);
            gtk::gtk_text_buffer_get_iter_at_mark(b, &mut ps, (*lv).other_start);
            gtk::gtk_text_buffer_insert(b, &mut ps, own, -1);
            gtk::gtk_text_buffer_get_iter_at_mark(b, at, keep);
            gtk::gtk_text_buffer_delete_mark(b, keep);
            MIRRORING.store(false, Ordering::Relaxed);
        } else {
            (*lv).linked = false;
        }
    }
    glib::g_free(other.cast());
    glib::g_free(own.cast());
}

unsafe extern "C" fn on_inserted(b: *mut GtkTextBuffer, location: *mut GtkTextIter, _text: *const c_char,
                                 _len: c_int, view: *mut GtkWidget) {
    mirror(b, view, location);
}

unsafe extern "C" fn on_deleted(b: *mut GtkTextBuffer, start: *mut GtkTextIter, end: *mut GtkTextIter,
                                view: *mut GtkWidget) {
    mirror(b, view, start);
    *end = *start;
}

unsafe extern "C" fn on_replay(_b: *mut GtkTextBuffer, data: *mut c_void) {
    REPLAYING.fetch_add(data as isize as i32, Ordering::Relaxed);
}

unsafe extern "C" fn latex_view_free(data: *mut c_void) {
    let lv = Box::from_raw(data as LV);
    for mark in [lv.own_start, lv.own_end, lv.other_start, lv.other_end] {
        if !mark.is_null() && gtk::gtk_text_mark_get_deleted(mark) == FALSE {
            gtk::gtk_text_buffer_delete_mark(lv.buffer, mark);
        }
    }
    gobject::g_object_unref(lv.buffer.cast());
}

/// The LaTeX state of the tab's view (once per view)
///
/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn editor_latex_attach(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).view.is_null() || (*tab).buffer.is_null() || !view_of(tab).is_null() {
        return;
    }
    let lv = Box::into_raw(Box::new(LatexView {
        tab,
        buffer: gobject::g_object_ref((*tab).buffer.cast()).cast(),
        own_start: null_mut(),
        own_end: null_mut(),
        other_start: null_mut(),
        other_end: null_mut(),
        linked: false,
        prefix: PREFIX_NONE,
    }));
    gobject::g_object_set_data_full((*tab).view.cast(), VIEW_KEY.as_ptr(), lv.cast(), Some(latex_view_free));
    let buffer = (*tab).buffer.cast::<gobject::GObject>();
    let view = (*tab).view.cast::<gobject::GObject>();
    let object = |signal: &CStr, handler: *const (), flags: gobject::GConnectFlags| {
        let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
        gobject::g_signal_connect_object(buffer.cast(), signal.as_ptr(), Some(handler), view, flags);
    };
    object(c"notify::cursor-position", on_cursor_moved as *const (), 0);
    // After the edit (the caller's iterators are made valid again), inside
    // its user action: one undo step for both names
    object(c"insert-text", on_inserted as *const (), gobject::G_CONNECT_AFTER);
    object(c"delete-range", on_deleted as *const (), gobject::G_CONNECT_AFTER);
    if gobject::g_object_get_data(buffer, VIEW_KEY.as_ptr()).is_null() {
        // Once per buffer: around GTK's undo and redo (Notepad, Emacs)
        gobject::g_object_set_data(buffer, VIEW_KEY.as_ptr(), 1 as *mut c_void);
        let b = buffer.cast::<c_void>();
        let up = 1isize as *mut c_void;
        let down = -1isize as *mut c_void;
        connect(b, c"undo", on_replay as *const (), up, 0);
        connect(b, c"undo", on_replay as *const (), down, gobject::G_CONNECT_AFTER);
        connect(b, c"redo", on_replay as *const (), up, 0);
        connect(b, c"redo", on_replay as *const (), down, gobject::G_CONNECT_AFTER);
    }
}
