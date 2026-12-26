//! The matches the Vim engine highlights: after each change only the lines
//! changed are looked at again, and the result is the same as for the whole
//! text; :g and macros do it once

use crate::support::vim_typing::{buffer, type_keys};
use crate::support::Suite;
use gtk4::prelude::*;
use lookin::vim::vim_engine::{self as engine, VimEngine};
use lookin::vim::vim_engine_ex::{cmdline_changed, highlight_search};
use lookin::vim::vim_host::VimMode;
use std::rc::Rc;
use std::time::Instant;

pub const SUITE: Suite = Suite {
    name: "vim_highlight",
    display: false,
    cases: &[("changes", changes), ("typed_pattern", typed_pattern), ("large", large)],
    ..Suite::BASE
};

/// The ranges highlighted, in characters
fn ranges(e: &VimEngine) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    let mut it = e.buf.start_iter();
    loop {
        if it.starts_tag(Some(&e.tag_search)) {
            let from = it.offset();
            it.forward_to_tag_toggle(Some(&e.tag_search));
            out.push((from, it.offset()));
        } else if !it.forward_to_tag_toggle(Some(&e.tag_search)) {
            return out;
        }
    }
}

#[track_caller]
fn same_as_whole(e: &VimEngine, keys: &str) {
    let got = ranges(e);
    highlight_search(e);
    assert_eq!(got, ranges(e), "{keys}");
}

fn changes() {
    let e = VimEngine::new(&buffer("|one two\nthree one\n\nstone\none one\nend"), None);
    type_keys(&e, "/one<CR>");
    assert_eq!(ranges(&e).len(), 5);
    let all = [
        "ggx",
        "u",
        "<C-r>",
        "u",
        "jJ",
        "u",
        "ccone two one<Esc>",
        "yyP",
        "3p",
        "dd",
        "2G2dd",
        "u",
        "u",
        "Goone<CR>x one<Esc>",
        "ggOnone<Esc>",
        "gg0<C-v>jjIone<Esc>",
        "u",
        ":%s/one/on one/<CR>",
        "ggdG",
        "u",
        "qqA one<Esc>jq3@q",
        "u",
        ":2,3m0<CR>",
        ":g/two/d<CR>",
        "u",
        "ggxGx",
        "ggvGd",
        "ione",
        "<CR>one<Esc>",
        "u",
    ];
    for keys in all {
        type_keys(&e, keys);
        if engine::mode(&e) == VimMode::Normal && !keys.starts_with(":%s") {
            same_as_whole(&e, keys);
        }
        if keys.starts_with(":%s") {
            type_keys(&e, "/one<CR>");
        }
    }
    type_keys(&e, ":noh<CR>ione<Esc>");
    assert_eq!(ranges(&e), []);
}

fn long(lines: usize) -> Rc<VimEngine> {
    VimEngine::new(&buffer(&format!("|{}", "some words of a line, x = 1;\n".repeat(lines))), None)
}

struct Entry;
impl engine::VimHost for Entry {
    fn cmdline_open(&self, _prompt: u32, _text: &[u8]) -> bool {
        true
    }
}

fn typed_pattern() {
    let text = format!("|{}", "a word\n".repeat(2000));
    let e = VimEngine::new(&buffer(&text), Some(Rc::new(Entry)));
    type_keys(&e, "/");
    cmdline_changed(&e, b"wor");
    let n = ranges(&e).len();
    assert!((300..700).contains(&n), "{n}");
    lookin::vim::vim_engine_ex::cmdline_submit(&e, b"wor");
    assert_eq!(ranges(&e).len(), 2000);
}

fn large() {
    let e = long(5000);
    type_keys(&e, "/words<CR>");
    let t = Instant::now();
    for keys in ["ggx", ":g/x/s/line/row/<CR>", "ggqqA!<Esc>jq200@q", ":g/x/normal A.<CR>"] {
        type_keys(&e, keys);
        assert!(t.elapsed().as_secs() < 20, "{keys}: {:?}", t.elapsed()); // minutes when each line highlights all
    }
}
