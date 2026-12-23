//! The Vim engine against the real Vim: the keys of
//! tests/fixtures/vim/cases.txt, with what Vim gave (written by
//! tools/vim_expected.py, which also makes random cases: VIM_CASES=<file>).

use crate::support::Suite;
use gtk4::prelude::*;
use lookin::vim::vim_engine::{self as engine, VimEngine, VIM_MODE_INSERT, VIM_MODE_REPLACE};
use lookin::vim::vim_engine_state::{reg_get, reg_store};
use lookin::vim::vim_keys::{from_notation, KEY_BS, KEY_DEL, KEY_TAB};

pub const SUITE: Suite = Suite { name: "vim_compare", display: false, cases: &[("cases", cases)], ..Suite::BASE };

/// "\n", "\t" and "\\" of a field; the place of its "\c", in characters
fn unescape(s: &str) -> (String, usize) {
    let (mut out, mut at) = (String::new(), 0);
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match if c == '\\' { it.next() } else { out.push(c); continue } {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('c') => at = out.chars().count(),
            Some(c) => out.push(c),
            None => {}
        }
    }
    (out, at)
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n")
}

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

/// The text, cursor, mode and unnamed register the engine gives, as the file
fn play(start: &str, keys: &str) -> String {
    let (text, at) = unescape(start);
    let buf = gtk4::TextBuffer::default(); // new() wants GTK initialized
    buf.set_text(&text);
    buf.place_cursor(&buf.iter_at_offset(at as i32));
    let e = VimEngine::new(&buf, None);
    reg_store(&e, b'"' as u32, Some(b""), 0); // as the tool sets it
    for key in String::from_utf8_lossy(&from_notation(unescape(keys).0.as_bytes())).chars().map(u32::from) {
        if !engine::feed(&e, key) {
            view_key(&buf, key);
        }
    }
    engine::cancel_pending(&e);
    if matches!(engine::mode(&e), VIM_MODE_INSERT | VIM_MODE_REPLACE) {
        engine::reset(&e);
    }
    let mode = ["n", "i", "R", "v", "V", "^V", "c", "no"][engine::mode(&e) as usize];
    let cur = engine::cursor(&e).0;
    let (reg, ty) = reg_get(&e, 0).unwrap_or_default();
    let text = buf.text(&buf.start_iter(), &buf.end_iter(), true);
    format!("{}\t{},{}\t{mode}\t{}\t{}", escape(&text), cur.line() + 1, cur.line_offset() + 1, ["v", "V", "b"][ty as usize],
            escape(&String::from_utf8_lossy(&reg)))
}

fn cases() {
    let random = std::env::var("VIM_CASES").ok();
    let file = std::fs::read_to_string(random.as_deref().unwrap_or("tests/fixtures/vim/cases.txt")).expect("the cases");
    let (mut played, mut wrong) = (0, 0);
    for line in file.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let mut fields = line.splitn(3, '\t');
        let (Some(start), Some(keys), Some(expected)) = (fields.next(), fields.next(), fields.next()) else { panic!("bad case: {line}") };
        let got = play(start, keys);
        played += 1;
        if got != expected {
            wrong += 1;
            println!("DIFF {start}\n  keys   {keys}\n  Vim    {expected}\n  engine {got}");
        }
    }
    assert!(played > 0 && wrong == 0, "{wrong} of {played} cases differ from Vim");
}
