//! Emacs *dungeon* buffer integration for Dunnet (M-x dunnet), of
//! games/editor_dunnet.rs: the buffer tab running the game, its prompt
//! protected from editing keys, RET running the command line and a command
//! history (M-p / M-n, Up / Down on the prompt line).

use crate::core::app_types::Tab;
use crate::editor::editor_defs::tab_share;
use crate::core::app_types::EDITOR_MODE_EMACS;
use crate::core::app_types::{AppData, EditorTab};
use crate::editor::editor::{editor_open_buffer, editor_set_tab_mode};
use crate::editor::editor_modes::{editor_mode_message, editor_modes_update_status};
use crate::games::dunnet::DunnetState;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::widgets::{color_column, diff_gutter};
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib::translate::{from_glib, from_glib_none};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_uint, CStr};
use std::ptr::null_mut;
use std::rc::Rc;

type Gboolean = gtk4::glib::ffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const DUNNET_BUF_KEY: &str = "dunnet-buffer-state";
const DUNNET_BUFFER_NAME: &CStr = c"*dungeon*";

struct DunnetBuffer {
    game: DunnetState,
    prompt_mark: Option<gtk::TextMark>, // left-gravity mark right after the active prompt
    history: Vec<Vec<u8>>,              // command history
    hist_pos: i32,
}

/// The text buffer of tab
fn buffer_of(tab: &Tab) -> Option<gtk::TextBuffer> {
    // SAFETY: the tab's buffer, not NULL
    (!tab.buffer.ptr().is_null()).then(|| unsafe { from_glib_none(tab.buffer.ptr()) })
}

/// The text view of tab
fn view_of(tab: &Tab) -> Option<gtk::TextView> {
    // SAFETY: the tab's view, a text view, not NULL
    (!tab.view.ptr().is_null()).then(|| unsafe { from_glib_none(tab.view.ptr().cast::<gtk::ffi::GtkTextView>()) })
}

fn dunnet_buffer_get(tab: &Tab) -> Option<Rc<RefCell<DunnetBuffer>>> {
    buffer_of(tab).and_then(|b| rust_data::<_, RefCell<DunnetBuffer>>(&b, DUNNET_BUF_KEY))
}

fn scroll_to_insert(tab: &Tab, buf: &gtk::TextBuffer) {
    if let Some(view) = view_of(tab) {
        view.scroll_to_mark(&buf.get_insert(), 0.0, false, 0.0, 1.0);
    }
}

fn text(b: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(b)
}

fn dunnet_buffer_start(tab: &Tab, buf: &gtk::TextBuffer, db: &mut DunnetBuffer) {
    db.game.reset();
    let mut initial = db.game.opening_text();
    initial.push(b'\n');
    initial.extend_from_slice(db.game.prompt().to_bytes());
    buf.set_text(&text(crate::glib::until_nul(&initial)));

    let end = buf.end_iter();
    match &db.prompt_mark {
        None => db.prompt_mark = Some(buf.create_mark(Some("dunnet_prompt"), &end, true)),
        Some(mark) => buf.move_mark(mark, &end),
    }
    buf.place_cursor(&end);
    buf.set_modified(false);
    scroll_to_insert(tab, buf);
}

/// Open (or focus / restart) the Emacs *dungeon* buffer tab running Dunnet.
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn editor_dunnet_open(app: *mut AppData) -> *mut EditorTab {
    if app.is_null() {
        return null_mut();
    }
    let raw = editor_open_buffer(app, DUNNET_BUFFER_NAME.as_ptr(), EDITOR_MODE_EMACS);
    let Some(tab) = tab_share(raw) else { return null_mut() };
    let tab = &tab;
    let Some(buf) = buffer_of(tab) else { return null_mut() };

    if let Some(view) = view_of(tab) {
        diff_gutter::set_line_numbers(&view, -1);
        color_column::set(&view, 0);
        view.set_wrap_mode(gtk::WrapMode::WordChar);
    }
    if tab.mode.get() != EDITOR_MODE_EMACS {
        editor_set_tab_mode(app, raw, EDITOR_MODE_EMACS);
    }

    match dunnet_buffer_get(tab) {
        None => {
            let db = Rc::new(RefCell::new(DunnetBuffer { game: DunnetState::default(), prompt_mark: None, history: Vec::new(),
                                                         hist_pos: 0 }));
            set_rust_data(&buf, DUNNET_BUF_KEY, db.clone());
            dunnet_buffer_start(tab, &buf, &mut db.borrow_mut());
        }
        Some(db) => {
            let over = db.borrow().game.is_over();
            if over {
                dunnet_buffer_start(tab, &buf, &mut db.borrow_mut());
            }
        }
    }

    editor_modes_update_status(raw);
    editor_mode_message(raw, c"Dunnet by Ron Schnell (type 'help' for commands)".as_ptr());
    if let Some(view) = view_of(tab) {
        view.grab_focus();
    }
    raw
}

/// TRUE when tab is a *dungeon* buffer with an active Dunnet session.
pub extern "C" fn editor_dunnet_is_dungeon(tab: *const EditorTab) -> Gboolean {
    tab_share(tab.cast_mut()).is_some_and(|tab| dunnet_buffer_get(&tab).is_some()) as Gboolean
}

/// The text from the prompt to the end replaced by text
fn replace_input(buf: &gtk::TextBuffer, mark: &gtk::TextMark, input: &[u8]) {
    buf.delete(&mut buf.iter_at_mark(mark), &mut buf.end_iter());
    buf.insert(&mut buf.end_iter(), &text(input));
    buf.place_cursor(&buf.end_iter());
    buf.set_modified(false);
}

fn submit_line(tab: &Tab, buf: &gtk::TextBuffer, db: &mut DunnetBuffer, mark: &gtk::TextMark) {
    let mut p_it = buf.iter_at_mark(mark);
    let mut end_it = buf.end_iter();
    let cmd = buf.text(&p_it, &end_it, false);
    let line = cmd.as_bytes();

    if db.game.is_password_prompt() {
        // Do not leave passwords visible in the buffer transcript
        buf.delete(&mut p_it, &mut end_it);
    } else if !line.is_empty() {
        if db.history.last().is_none_or(|last| last.as_slice() != line) {
            db.history.push(line.to_vec());
        }
        db.hist_pos = db.history.len() as i32;
    }

    let reply = db.game.command(line);
    buf.insert(&mut buf.end_iter(), "\n");
    let reply = crate::glib::until_nul(&reply);
    if !reply.is_empty() {
        buf.insert(&mut buf.end_iter(), &text(reply));
        buf.insert(&mut buf.end_iter(), "\n");
    }
    buf.insert(&mut buf.end_iter(), &text(db.game.prompt().to_bytes()));

    let end_it = buf.end_iter();
    buf.move_mark(mark, &end_it);
    buf.place_cursor(&end_it);
    buf.set_modified(false);

    scroll_to_insert(tab, buf);
}

fn key(k: gdk::Key) -> c_uint {
    use gtk4::glib::translate::IntoGlib;
    k.into_glib()
}

/// Handle a key pressed in a *dungeon* buffer tab; TRUE when consumed.
pub extern "C" fn editor_dunnet_handle_key(tab: *mut EditorTab, keyval: c_uint, state: gdk::ffi::GdkModifierType) -> Gboolean {
    let Some(tab) = tab_share(tab) else { return FALSE };
    let tab = &tab;
    let (Some(db), Some(buf)) = (dunnet_buffer_get(tab), buffer_of(tab)) else { return FALSE };
    let mut db = db.borrow_mut();
    let Some(mark) = db.prompt_mark.clone() else { return FALSE };

    let ctrl = state & gdk::ffi::GDK_CONTROL_MASK != 0;
    let alt = state & gdk::ffi::GDK_ALT_MASK != 0;
    // SAFETY: any keyval is a gdk::Key
    let gkey: gdk::Key = unsafe { from_glib(keyval) };
    let k = key(gkey.to_lower());

    // RET executes the command on the prompt line
    if !ctrl && !alt && [gdk::Key::Return, gdk::Key::KP_Enter, gdk::Key::ISO_Enter].map(key).contains(&keyval) {
        submit_line(tab, &buf, &mut db, &mark);
        return TRUE;
    }

    let p_it = buf.iter_at_mark(&mark);
    let ins_it = buf.iter_at_mark(&buf.get_insert());
    let sel = buf.selection_bounds();
    let has_sel = sel.is_some();
    let prompt_off = p_it.offset();
    let ins_off = ins_it.offset();
    let on_prompt_line = ins_it.line() == p_it.line();
    let sel_before = sel.is_some_and(|(s, _)| s.offset() < prompt_off);

    // C-a / Home on the prompt line stops right after the prompt
    if (ctrl && !alt && k == key(gdk::Key::a)) || (!ctrl && !alt && keyval == key(gdk::Key::Home)) {
        if on_prompt_line {
            buf.place_cursor(&p_it);
            return TRUE;
        }
        return FALSE;
    }

    // Command history: M-p / M-n, or Up / Down when on the prompt line
    if (alt && !ctrl && (k == key(gdk::Key::p) || k == key(gdk::Key::n)))
        || (!ctrl && !alt && !has_sel && on_prompt_line && (keyval == key(gdk::Key::Up) || keyval == key(gdk::Key::Down)))
    {
        let prev = k == key(gdk::Key::p) || keyval == key(gdk::Key::Up);
        let len = db.history.len() as i32;
        if prev {
            if len > 0 && db.hist_pos > 0 {
                db.hist_pos -= 1;
                let entry = db.history[db.hist_pos as usize].clone();
                replace_input(&buf, &mark, &entry);
            }
        } else if db.hist_pos < len - 1 {
            db.hist_pos += 1;
            let entry = db.history[db.hist_pos as usize].clone();
            replace_input(&buf, &mark, &entry);
        } else if db.hist_pos == len - 1 {
            db.hist_pos += 1;
            replace_input(&buf, &mark, b"");
        }
        return TRUE;
    }

    // Protect the prompt and earlier output from Backspace / Delete / Kill
    if keyval == key(gdk::Key::BackSpace) {
        return (sel_before || (!has_sel && ins_off <= prompt_off)) as Gboolean;
    }
    if keyval == key(gdk::Key::Delete) || (ctrl && !alt && k == key(gdk::Key::d)) {
        return (sel_before || (!has_sel && ins_off < prompt_off)) as Gboolean;
    }
    if (ctrl && !alt && (k == key(gdk::Key::k) || k == key(gdk::Key::w))) || (alt && !ctrl && k == key(gdk::Key::d)) {
        return (sel_before || (!has_sel && ins_off < prompt_off)) as Gboolean;
    }

    // Yank (C-y) or printable typing while point is in the transcript jumps to the prompt
    let ch = gkey.to_unicode().map_or(0, u32::from);
    if ((ctrl && !alt && k == key(gdk::Key::y)) || (!ctrl && !alt && ch >= 0x20 && ch != 0x7f))
        && (ins_off < prompt_off || sel_before)
    {
        buf.place_cursor(&buf.end_iter());
    }

    FALSE
}
