//! Typing in a Vim engine as a user: what the engine leaves, the text view
//! does

use gtk4::prelude::*;
use lookin::vim::vim_engine::{self as engine, VimEngine};
use lookin::vim::vim_keys::{from_notation, KEY_BS, KEY_DEL, KEY_TAB};

/// What the text view does of a key the engine leaves to it
fn view_key(buf: &gtk4::TextBuffer, key: u32) {
    let mut it = buf.iter_at_mark(&buf.get_insert());
    match key {
        KEY_BS => {
            buf.backspace(&mut it, true, true);
        }
        KEY_DEL => {
            let mut end = it;
            end.forward_char();
            buf.delete_interactive(&mut it, &mut end, true);
        }
        KEY_TAB => {
            buf.insert_interactive_at_cursor("\t", true);
        }
        _ => {
            if let Some(c) = char::from_u32(key).filter(|_| !(0xE000..0xE200).contains(&key)) {
                buf.begin_user_action();
                buf.insert_interactive_at_cursor(&c.to_string(), true);
                buf.end_user_action();
            }
        }
    }
}

/// Type keys in Vim notation (<Esc>, <C-v>...)
pub fn type_keys(e: &VimEngine, keys: &str) {
    for key in String::from_utf8_lossy(&from_notation(keys.as_bytes())).chars().map(u32::from) {
        if !engine::feed(e, key) {
            view_key(&e.buf, key);
        }
    }
}

/// A buffer with the cursor at the '|' of text
pub fn buffer(text: &str) -> gtk4::TextBuffer {
    let buf = gtk4::TextBuffer::default(); // new() wants GTK initialized
    buf.set_text(&text.replacen('|', "", 1));
    let at = text.find('|').map_or(0, |i| text[..i].chars().count());
    buf.place_cursor(&buf.iter_at_offset(at as i32));
    buf
}

/// The text of a buffer with a '|' at the cursor
pub fn shown(e: &VimEngine) -> String {
    let (buf, at) = (&e.buf, engine::cursor(e).0);
    format!("{}|{}", buf.text(&buf.start_iter(), &at, true), buf.text(&at, &buf.end_iter(), true))
}
