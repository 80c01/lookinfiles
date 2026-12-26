//! Emacs *dungeon* buffer integration for Dunnet (M-x dunnet), of
//! games/editor_dunnet.rs: the buffer tab running the game, its prompt
//! protected from editing keys, RET running the command line and a command
//! history (M-p / M-n, Up / Down on the prompt line).

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::core::app_types::EditorTab;
use crate::core::app_types::Tab;
use crate::core::view_modes::EditorMode;
use crate::editor::editor::{editor_set_tab_mode, open_buffer};
use crate::games::dunnet::DunnetState;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::widgets::{color_column, diff_gutter};
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::gdk::{Key, ModifierType};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

const DUNNET_BUF_KEY: &str = "dunnet-buffer-state";
const DUNNET_BUFFER_NAME: &str = "*dungeon*";

struct DunnetBuffer {
    game: DunnetState,
    prompt_mark: Option<gtk::TextMark>, // left-gravity mark right after the active prompt
    history: Vec<Vec<u8>>,              // command history
    hist_pos: i32,
}

/// The text buffer of tab
fn buffer_of(tab: &Tab) -> Option<gtk::TextBuffer> {
    tab.buffer.get()
}

/// The text view of tab
fn view_of(tab: &Tab) -> Option<gtk::TextView> {
    tab.view.get()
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
    initial.extend_from_slice(db.game.prompt().as_bytes());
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
pub fn editor_dunnet_open(app: App) -> Option<Tab> {
    let raw = open_buffer(app, DUNNET_BUFFER_NAME.as_bytes(), EditorMode::Emacs);
    let tab = raw.as_ref()?;
    let buf = buffer_of(tab)?;

    if let Some(view) = view_of(tab) {
        diff_gutter::set_line_numbers(&view, -1);
        color_column::set(&view, 0);
        view.set_wrap_mode(gtk::WrapMode::WordChar);
    }
    if tab.mode.get() != EditorMode::Emacs {
        editor_set_tab_mode(app, tab, EditorMode::Emacs);
    }

    match dunnet_buffer_get(tab) {
        None => {
            let db = Rc::new(RefCell::new(DunnetBuffer {
                game: DunnetState::default(),
                prompt_mark: None,
                history: Vec::new(),
                hist_pos: 0,
            }));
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

    tab.update_mode_status();
    tab.mode_message("Dunnet by Ron Schnell (type 'help' for commands)");
    if let Some(view) = view_of(tab) {
        view.grab_focus();
    }
    raw
}

impl EditorTab {
    /// true when tab is a *dungeon* buffer with an active Dunnet session.
    pub fn dunnet_is_dungeon(self: &Rc<Self>) -> bool {
        dunnet_buffer_get(self).is_some()
    }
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
    buf.insert(&mut buf.end_iter(), &text(db.game.prompt().as_bytes()));

    let end_it = buf.end_iter();
    buf.move_mark(mark, &end_it);
    buf.place_cursor(&end_it);
    buf.set_modified(false);

    scroll_to_insert(tab, buf);
}

impl EditorTab {
    /// Handle a key pressed in a *dungeon* buffer tab; true when consumed.
    pub fn dunnet_handle_key(self: &Rc<Self>, keyval: Key, state: ModifierType) -> bool {
        let (Some(db), Some(buf)) = (dunnet_buffer_get(self), buffer_of(self)) else { return false };
        let mut db = db.borrow_mut();
        let Some(mark) = db.prompt_mark.clone() else { return false };

        let ctrl = state.contains(ModifierType::CONTROL_MASK);
        let alt = state.contains(ModifierType::ALT_MASK);
        let k = keyval.to_lower();

        // RET executes the command on the prompt line
        if !ctrl && !alt && [gdk::Key::Return, gdk::Key::KP_Enter, gdk::Key::ISO_Enter].contains(&keyval) {
            submit_line(self, &buf, &mut db, &mark);
            return true;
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
        if (ctrl && !alt && k == gdk::Key::a) || (!ctrl && !alt && keyval == gdk::Key::Home) {
            if on_prompt_line {
                buf.place_cursor(&p_it);
                return true;
            }
            return false;
        }

        // Command history: M-p / M-n, or Up / Down when on the prompt line
        if (alt && !ctrl && (k == gdk::Key::p || k == gdk::Key::n))
            || (!ctrl && !alt && !has_sel && on_prompt_line && (keyval == gdk::Key::Up || keyval == gdk::Key::Down))
        {
            let prev = k == gdk::Key::p || keyval == gdk::Key::Up;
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
            return true;
        }

        // Protect the prompt and earlier output from Backspace / Delete / Kill
        if keyval == gdk::Key::BackSpace {
            return sel_before || (!has_sel && ins_off <= prompt_off);
        }
        if keyval == gdk::Key::Delete || (ctrl && !alt && k == gdk::Key::d) {
            return sel_before || (!has_sel && ins_off < prompt_off);
        }
        if (ctrl && !alt && (k == gdk::Key::k || k == gdk::Key::w)) || (alt && !ctrl && k == gdk::Key::d) {
            return sel_before || (!has_sel && ins_off < prompt_off);
        }

        // Yank (C-y) or printable typing while point is in the transcript jumps to the prompt
        let printable = keyval.to_unicode().is_some_and(|c| c >= ' ' && c != '\x7f');
        if ((ctrl && !alt && k == gdk::Key::y) || (!ctrl && !alt && printable)) && (ins_off < prompt_off || sel_before)
        {
            buf.place_cursor(&buf.end_iter());
        }

        false
    }
}
