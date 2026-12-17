//! Emacs *dungeon* buffer integration for Dunnet (M-x dunnet), of
//! src/games/editor_dunnet.h: the buffer tab running the game, its prompt
//! protected from editing keys, RET running the command line and a command
//! history (M-p / M-n, Up / Down on the prompt line).
//!
//! Written on the C API of GTK, as the C was.

use crate::editor::editor::{editor_open_buffer, editor_set_tab_mode};
use crate::editor::editor_modes::{editor_mode_message, editor_modes_update_status};
use crate::core::app_types::{AppData, EditorTab};
use crate::games::dunnet::{dunnet_command, dunnet_free, dunnet_is_over, dunnet_is_password_prompt, dunnet_new,
                           dunnet_opening_text, dunnet_prompt, dunnet_reset, DunnetState};
use crate::widgets::color_column::color_column_set;
use crate::widgets::diff_gutter::diff_gutter_set_line_numbers;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const DUNNET_BUF_KEY: &CStr = c"dunnet-buffer-state";
const DUNNET_BUFFER_NAME: &CStr = c"*dungeon*";
const EDITOR_MODE_EMACS: c_int = 2;

struct DunnetBuffer {
    game: *mut DunnetState,
    prompt_mark: *mut gtk::GtkTextMark, // left-gravity mark right after the active prompt
    history: Vec<Vec<u8>>,              // command history
    hist_pos: c_int,
}

unsafe extern "C" fn dunnet_buffer_free(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let db = Box::from_raw(data as *mut DunnetBuffer);
    dunnet_free(db.game);
}

unsafe fn dunnet_buffer_get(tab: *const EditorTab) -> *mut DunnetBuffer {
    if tab.is_null() || (*tab).buffer.is_null() {
        return null_mut();
    }
    gobject::g_object_get_data((*tab).buffer.cast(), DUNNET_BUF_KEY.as_ptr()) as *mut DunnetBuffer
}

unsafe fn end_iter(buf: *mut gtk::GtkTextBuffer) -> gtk::GtkTextIter {
    let mut end = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_end_iter(buf, &mut end);
    end
}

unsafe fn mark_iter(buf: *mut gtk::GtkTextBuffer, mark: *mut gtk::GtkTextMark) -> gtk::GtkTextIter {
    let mut it = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut it, mark);
    it
}

unsafe fn scroll_to_insert(tab: *mut EditorTab, buf: *mut gtk::GtkTextBuffer) {
    if !(*tab).view.is_null() {
        gtk::gtk_text_view_scroll_to_mark((*tab).view.cast(), gtk::gtk_text_buffer_get_insert(buf), 0.0, FALSE, 0.0, 1.0);
    }
}

unsafe fn dunnet_buffer_start(tab: *mut EditorTab, db: &mut DunnetBuffer) {
    let buf = (*tab).buffer;
    dunnet_reset(db.game);
    let opening = dunnet_opening_text(db.game);
    let prompt = dunnet_prompt(db.game);
    let initial = glib::g_strdup_printf(c"%s\n%s".as_ptr(), opening, prompt);
    gtk::gtk_text_buffer_set_text(buf, initial, -1);
    glib::g_free(initial.cast());
    glib::g_free(opening.cast());

    let end = end_iter(buf);
    if db.prompt_mark.is_null() {
        db.prompt_mark = gtk::gtk_text_buffer_create_mark(buf, c"dunnet_prompt".as_ptr(), &end, TRUE);
    } else {
        gtk::gtk_text_buffer_move_mark(buf, db.prompt_mark, &end);
    }
    gtk::gtk_text_buffer_place_cursor(buf, &end);
    gtk::gtk_text_buffer_set_modified(buf, FALSE);
    scroll_to_insert(tab, buf);
}

/// Open (or focus / restart) the Emacs *dungeon* buffer tab running Dunnet.
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn editor_dunnet_open(app: *mut AppData) -> *mut EditorTab {
    if app.is_null() {
        return null_mut();
    }
    let tab = editor_open_buffer(app, DUNNET_BUFFER_NAME.as_ptr(), EDITOR_MODE_EMACS);
    if tab.is_null() || (*tab).buffer.is_null() {
        return null_mut();
    }

    if !(*tab).view.is_null() {
        diff_gutter_set_line_numbers((*tab).view, -1);
        color_column_set((*tab).view, 0);
        gtk::gtk_text_view_set_wrap_mode((*tab).view.cast(), gtk::GTK_WRAP_WORD_CHAR);
    }
    if (*tab).mode != EDITOR_MODE_EMACS {
        editor_set_tab_mode(app, tab, EDITOR_MODE_EMACS);
    }

    let db = dunnet_buffer_get(tab);
    if db.is_null() {
        let db = Box::into_raw(Box::new(DunnetBuffer { game: dunnet_new(), prompt_mark: null_mut(), history: Vec::new(),
                                                        hist_pos: 0 }));
        gobject::g_object_set_data_full((*tab).buffer.cast(), DUNNET_BUF_KEY.as_ptr(), db.cast(), Some(dunnet_buffer_free));
        dunnet_buffer_start(tab, &mut *db);
    } else if dunnet_is_over((*db).game) != FALSE {
        dunnet_buffer_start(tab, &mut *db);
    }

    editor_modes_update_status(tab);
    editor_mode_message(tab, c"Dunnet by Ron Schnell (type 'help' for commands)".as_ptr());
    if !(*tab).view.is_null() {
        gtk::gtk_widget_grab_focus((*tab).view);
    }
    tab
}

/// TRUE when tab is a *dungeon* buffer with an active Dunnet session.
///
/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn editor_dunnet_is_dungeon(tab: *const EditorTab) -> Gboolean {
    (!dunnet_buffer_get(tab).is_null()) as Gboolean
}

/// The text from the prompt to the end replaced by text (NUL-terminated)
unsafe fn replace_input(buf: *mut gtk::GtkTextBuffer, db: &DunnetBuffer, text: *const c_char) {
    let mut p_it = mark_iter(buf, db.prompt_mark);
    let mut end_it = end_iter(buf);
    gtk::gtk_text_buffer_delete(buf, &mut p_it, &mut end_it);
    let mut end_it = end_iter(buf);
    gtk::gtk_text_buffer_insert(buf, &mut end_it, text, -1);
    let end_it = end_iter(buf);
    gtk::gtk_text_buffer_place_cursor(buf, &end_it);
    gtk::gtk_text_buffer_set_modified(buf, FALSE);
}

unsafe fn history_entry(db: &DunnetBuffer, i: c_int) -> std::ffi::CString {
    // The entries come from the buffer's text: no NUL inside
    std::ffi::CString::new(db.history[i as usize].clone()).unwrap_or_default()
}

unsafe fn submit_line(tab: *mut EditorTab, db: &mut DunnetBuffer) {
    let buf = (*tab).buffer;
    let mut p_it = mark_iter(buf, db.prompt_mark);
    let mut end_it = end_iter(buf);
    let cmd = gtk::gtk_text_buffer_get_text(buf, &p_it, &end_it, FALSE);

    if dunnet_is_password_prompt(db.game) != FALSE {
        // Do not leave passwords visible in the buffer transcript
        gtk::gtk_text_buffer_delete(buf, &mut p_it, &mut end_it);
    } else if *cmd != 0 {
        let line = CStr::from_ptr(cmd).to_bytes();
        if db.history.last().map(|last| last.as_slice() != line).unwrap_or(true) {
            db.history.push(line.to_vec());
        }
        db.hist_pos = db.history.len() as c_int;
    }

    let reply = dunnet_command(db.game, cmd);
    let mut end_it = end_iter(buf);
    gtk::gtk_text_buffer_insert(buf, &mut end_it, c"\n".as_ptr(), 1);
    if !reply.is_null() && *reply != 0 {
        let mut end_it = end_iter(buf);
        gtk::gtk_text_buffer_insert(buf, &mut end_it, reply, -1);
        let mut end_it = end_iter(buf);
        gtk::gtk_text_buffer_insert(buf, &mut end_it, c"\n".as_ptr(), 1);
    }
    let prompt = dunnet_prompt(db.game);
    let mut end_it = end_iter(buf);
    gtk::gtk_text_buffer_insert(buf, &mut end_it, prompt, -1);

    let end_it = end_iter(buf);
    gtk::gtk_text_buffer_move_mark(buf, db.prompt_mark, &end_it);
    gtk::gtk_text_buffer_place_cursor(buf, &end_it);
    gtk::gtk_text_buffer_set_modified(buf, FALSE);

    scroll_to_insert(tab, buf);
    glib::g_free(reply.cast());
    glib::g_free(cmd.cast());
}

const fn key(k: c_int) -> c_uint {
    k as c_uint
}

/// Handle a key pressed in a *dungeon* buffer tab; TRUE when consumed.
///
/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn editor_dunnet_handle_key(tab: *mut EditorTab, keyval: c_uint, state: gdk::GdkModifierType) -> Gboolean {
    let db = dunnet_buffer_get(tab);
    if db.is_null() || (*db).prompt_mark.is_null() {
        return FALSE;
    }
    let db = &mut *db;

    let buf = (*tab).buffer;
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    let k = gdk::gdk_keyval_to_lower(keyval);

    // RET executes the command on the prompt line
    if !ctrl
        && !alt
        && (keyval == key(gdk::GDK_KEY_Return) || keyval == key(gdk::GDK_KEY_KP_Enter) || keyval == key(gdk::GDK_KEY_ISO_Enter))
    {
        submit_line(tab, db);
        return TRUE;
    }

    let p_it = mark_iter(buf, db.prompt_mark);
    let ins_it = mark_iter(buf, gtk::gtk_text_buffer_get_insert(buf));
    let mut sel_s = std::mem::zeroed::<gtk::GtkTextIter>();
    let mut sel_e = std::mem::zeroed::<gtk::GtkTextIter>();
    let has_sel = gtk::gtk_text_buffer_get_selection_bounds(buf, &mut sel_s, &mut sel_e) != FALSE;
    let prompt_off = gtk::gtk_text_iter_get_offset(&p_it);
    let ins_off = gtk::gtk_text_iter_get_offset(&ins_it);
    let on_prompt_line = gtk::gtk_text_iter_get_line(&ins_it) == gtk::gtk_text_iter_get_line(&p_it);
    let sel_before = |sel_s: &gtk::GtkTextIter| has_sel && gtk::gtk_text_iter_get_offset(sel_s) < prompt_off;

    // C-a / Home on the prompt line stops right after the prompt
    if (ctrl && !alt && k == key(gdk::GDK_KEY_a)) || (!ctrl && !alt && keyval == key(gdk::GDK_KEY_Home)) {
        if on_prompt_line {
            gtk::gtk_text_buffer_place_cursor(buf, &p_it);
            return TRUE;
        }
        return FALSE;
    }

    // Command history: M-p / M-n, or Up / Down when on the prompt line
    if (alt && !ctrl && (k == key(gdk::GDK_KEY_p) || k == key(gdk::GDK_KEY_n)))
        || (!ctrl
            && !alt
            && !has_sel
            && on_prompt_line
            && (keyval == key(gdk::GDK_KEY_Up) || keyval == key(gdk::GDK_KEY_Down)))
    {
        let prev = k == key(gdk::GDK_KEY_p) || keyval == key(gdk::GDK_KEY_Up);
        let len = db.history.len() as c_int;
        if prev {
            if len > 0 && db.hist_pos > 0 {
                db.hist_pos -= 1;
                let entry = history_entry(db, db.hist_pos);
                replace_input(buf, db, entry.as_ptr());
            }
        } else if db.hist_pos < len - 1 {
            db.hist_pos += 1;
            let entry = history_entry(db, db.hist_pos);
            replace_input(buf, db, entry.as_ptr());
        } else if db.hist_pos == len - 1 {
            db.hist_pos += 1;
            replace_input(buf, db, c"".as_ptr());
        }
        return TRUE;
    }

    // Protect the prompt and earlier output from Backspace / Delete / Kill
    if keyval == key(gdk::GDK_KEY_BackSpace) {
        if sel_before(&sel_s) || (!has_sel && ins_off <= prompt_off) {
            return TRUE;
        }
        return FALSE;
    }
    if keyval == key(gdk::GDK_KEY_Delete) || (ctrl && !alt && k == key(gdk::GDK_KEY_d)) {
        if sel_before(&sel_s) || (!has_sel && ins_off < prompt_off) {
            return TRUE;
        }
        return FALSE;
    }
    if (ctrl && !alt && (k == key(gdk::GDK_KEY_k) || k == key(gdk::GDK_KEY_w))) || (alt && !ctrl && k == key(gdk::GDK_KEY_d)) {
        if sel_before(&sel_s) || (!has_sel && ins_off < prompt_off) {
            return TRUE;
        }
        return FALSE;
    }

    // Yank (C-y) or printable typing while point is in the transcript jumps to the prompt
    let ch = gdk::gdk_keyval_to_unicode(keyval);
    if ((ctrl && !alt && k == key(gdk::GDK_KEY_y)) || (!ctrl && !alt && ch >= 0x20 && ch != 0x7f))
        && (ins_off < prompt_off || sel_before(&sel_s))
    {
        let end_it = end_iter(buf);
        gtk::gtk_text_buffer_place_cursor(buf, &end_it);
    }

    FALSE
}
