//! code_highlight, with the real code_intel and a fake language server
//! (support::fake_lsp): without a server the whole words equal to the one at
//! the cursor are marked after the delay (not inside other words); a
//! selection or a text file marks nothing; the server's ranges are marked
//! when it answers, its failure falls back to whole words, a stale answer is
//! ignored; an edit clears the marks; a passive view moving the cursor does
//! nothing; detach stops it.

use crate::support::app::{app_new, spin};
use crate::support::display::no_display;
use crate::support::editor::{buffer, cursor_at, list_set, tag_ranges, text_tab, view};
use crate::support::gui::window;
use crate::support::{fake_lsp, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::Window;
use lookin::code::code_highlight::{code_highlight_attach, code_highlight_detach};
use lookin::code::code_intel::code_intel_shutdown;
use lookin::core::app_types::{App, Tab};
use std::cell::RefCell;
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "code_highlight",
    display: true,
    cases: &[("words", words), ("server", server)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static PROJECT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

fn init() {
    fake_lsp::init(Some("clangd"), Some("c"));
    PROJECT.set(tmp_dir("highlight-test-XXXXXX"));
}

fn fini() {
    fake_lsp::cleanup();
    let _ = std::fs::remove_dir(PROJECT.with_borrow(PathBuf::clone));
}

struct World {
    app: App,
    tab: Tab,
    win: Window,
}

impl World {
    fn new(name: &str, text: &str) -> World {
        let app = app_new();
        let path = PROJECT.with_borrow(|p| p.join(name));
        let tab = text_tab(None, path.to_str().unwrap(), text);
        list_set(&app.editors, std::slice::from_ref(&tab));
        let win = window(view(&tab));
        fake_lsp::reset();
        fake_lsp::caps("{\"positionEncoding\":\"utf-8\",\"documentHighlightProvider\":true}");
        code_highlight_attach(app, &tab);
        World { app, tab, win }
    }

    fn cursor_at(&self, offset: i32) {
        cursor_at(&self.tab, offset);
    }

    /// The occurrence ranges as "[s e]..." in character offsets
    fn marks(&self) -> String {
        tag_ranges(&buffer(&self.tab), "code-occurrence")
    }

    fn free(self) {
        code_highlight_detach(&self.tab);
        code_intel_shutdown(self.app);
        self.win.destroy();
        self.app.editors.borrow_mut().clear();
    }
}

const CODE: &str = "int count = 0;\ncount++;\nint counter = count;\nrecount\n";

fn words() {
    if no_display() {
        return;
    }
    let w = World::new("main.c", CODE);
    w.cursor_at(6); // in "count"
    spin(100);
    assert_eq!(w.marks(), ""); // the delay
    spin(300);
    assert_eq!(w.marks(), "[4 9][15 20][38 43]"); // not "counter" nor "recount"
    assert_eq!(fake_lsp::count("initialize"), 0); // no server started
                                                  // An edit clears them, then they come back
    let b = buffer(&w.tab);
    b.insert(&mut b.end_iter(), "count\n");
    assert_eq!(w.marks(), "");
    w.cursor_at(6);
    spin(400);
    assert_eq!(w.marks(), "[4 9][15 20][38 43][53 58]");
    // Off a word: cleared
    w.cursor_at(11);
    spin(400);
    assert_eq!(w.marks(), "");
    // A selection marks nothing
    b.select_range(&b.iter_at_offset(4), &b.iter_at_offset(7));
    spin(400);
    assert_eq!(w.marks(), "");
    // A passive view moving the cursor does nothing
    w.tab.view_passive.set(true);
    w.cursor_at(16);
    w.tab.view_passive.set(false);
    spin(400);
    assert_eq!(w.marks(), "");
    // Detached: nothing more
    code_highlight_detach(&w.tab);
    w.cursor_at(17);
    spin(400);
    assert_eq!(w.marks(), "");
    w.free();

    let w = World::new("notes.txt", "word word\n");
    w.cursor_at(1);
    spin(400);
    assert_eq!(w.marks(), "");
    w.free();
}

const HIGHLIGHT: &str = "textDocument/documentHighlight";

/// The answer to the nth highlight request, read by the client
fn answer(nth: u32, json: &str) {
    fake_lsp::reply(fake_lsp::wait_id(HIGHLIGHT, nth), Some(json));
    fake_lsp::barrier();
}

fn server() {
    if no_display() {
        return;
    }
    let w = World::new("main.c", CODE);
    fake_lsp::ready(w.app, &w.tab);
    w.cursor_at(16); // "count" of line 1
    let (_, params) = fake_lsp::wait(HIGHLIGHT, 0);
    assert!(params.contains("\"line\":1"));
    assert!(params.contains("\"character\":0")); // the word's start
    assert_eq!(w.marks(), ""); // until it answers
    answer(
        0,
        concat!(
            "[{\"range\":{\"start\":{\"line\":0,\"character\":4},\"end\":{\"line\":0,\"character\":9}}},",
            "{\"range\":{\"start\":{\"line\":2,\"character\":4},\"end\":{\"line\":2,\"character\":4}}},",
            "{\"range\":{\"start\":{\"line\":9,\"character\":0},\"end\":{\"line\":9,\"character\":3}}},",
            "{\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":1,\"character\":50}}}]"
        ),
    );
    assert_eq!(w.marks(), "[4 9][15 23]"); // the empty and past-the-end ranges left out, the long one clamped

    // A failure: whole words
    w.cursor_at(38);
    fake_lsp::wait(HIGHLIGHT, 1);
    assert_eq!(fake_lsp::count("$/cancelRequest"), 0); // the last one was answered
    answer(1, "{\"bad\":1}");
    assert_eq!(w.marks(), "[4 9][15 20][38 43]");

    // A stale answer (the cursor moved on): ignored
    w.cursor_at(30); // "counter"
    fake_lsp::wait(HIGHLIGHT, 2);
    w.cursor_at(2); // "int"
    fake_lsp::wait(HIGHLIGHT, 3);
    answer(2, "[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":3}}}]");
    assert_eq!(w.marks(), "");
    answer(3, "[{\"range\":{\"start\":{\"line\":2,\"character\":0},\"end\":{\"line\":2,\"character\":3}}}]");
    assert_eq!(w.marks(), "[24 27]");
    w.free();
}
