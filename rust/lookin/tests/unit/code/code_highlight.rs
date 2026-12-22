//! code_highlight, with the real code_intel and a fake language server
//! (support::fake_lsp): without a server the whole words equal to the one at
//! the cursor are marked after the delay (not inside other words); a
//! selection or a text file marks nothing; the server's ranges are marked
//! when it answers, its failure falls back to whole words, a stale answer is
//! ignored; an edit clears the marks; a passive view moving the cursor does
//! nothing; detach stops it.

use lookin::core::app_types::app_static;
use crate::support::app::{app_new, gstr};
use crate::support::display::{no_display, window};
use crate::support::text::{insert_at_end, place_cursor, select_range, set_text, tag_ranges};
use crate::support::widget_tree::{sink, unref};
use crate::support::{fake_lsp, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::code::code_highlight::{code_highlight_attach, code_highlight_detach};
use lookin::code::code_intel::code_intel_shutdown;
use lookin::core::app_types::{AppData, EditorTab};
use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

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
    app: *mut AppData,
    tab: *mut EditorTab,
    win: *mut GtkWidget,
}

impl World {
    fn new(name: &str, text: &str) -> World {
        let app = app_new();
        let path = PROJECT.with_borrow(|p| p.join(name));
        // SAFETY: a zeroed AppData and EditorTab, GTK started
        unsafe {
            let tab = crate::support::editor::tab_new(std::ptr::null_mut(), None);
            (*tab).name.set(lookin::glib::take(gstr(name)).as_deref());
            (*tab).path.set(lookin::glib::take(gstr(path.to_str().unwrap())).as_deref());
            (*tab).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
            set_text((*tab).buffer.ptr(), text);
            (*tab).view.set_ptr(sink(g::gtk_text_view_new_with_buffer((*tab).buffer.ptr())));
            crate::support::editor::list_set(&(*app).editors, &[tab]);
            let win = window((*tab).view.ptr());
            fake_lsp::reset();
            fake_lsp::caps("{\"positionEncoding\":\"utf-8\",\"documentHighlightProvider\":true}");
            code_highlight_attach(app_static(app), &crate::support::editor::tab_rc(tab));
            World { app, tab, win }
        }
    }

    fn buffer(&self) -> *mut g::GtkTextBuffer {
        // SAFETY: the world's tab
        unsafe { (*self.tab).buffer.ptr() }
    }

    fn cursor_at(&self, offset: i32) {
        place_cursor(self.buffer(), offset);
    }

    /// The occurrence ranges as "[s e]..." in character offsets
    fn marks(&self) -> String {
        tag_ranges(self.buffer(), "code-occurrence")
    }

    fn free(self) {
        // SAFETY: the world's objects, freed once
        unsafe {
            code_highlight_detach(&crate::support::editor::tab_rc(self.tab));
            code_intel_shutdown(app_static(self.app));
            g::gtk_window_destroy(self.win.cast());
            (*self.app).editors.borrow_mut().clear();
            unref((*self.tab).view.ptr());
            unref((*self.tab).buffer.ptr());
            (*self.tab).path.clear();
            (*self.tab).name.clear();
            crate::support::editor::tab_free(self.tab);
        }
    }
}

fn wait_ms(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        crate::support::iterate(false);
    }
}

const CODE: &str = "int count = 0;\ncount++;\nint counter = count;\nrecount\n";

fn words() {
    if no_display() {
        return;
    }
    let w = World::new("main.c", CODE);
    w.cursor_at(6); // in "count"
    wait_ms(100);
    assert_eq!(w.marks(), ""); // the delay
    wait_ms(300);
    assert_eq!(w.marks(), "[4 9][15 20][38 43]"); // not "counter" nor "recount"
    assert_eq!(fake_lsp::count("initialize"), 0); // no server started
    // An edit clears them, then they come back
    insert_at_end(w.buffer(), "count\n");
    assert_eq!(w.marks(), "");
    w.cursor_at(6);
    wait_ms(400);
    assert_eq!(w.marks(), "[4 9][15 20][38 43][53 58]");
    // Off a word: cleared
    w.cursor_at(11);
    wait_ms(400);
    assert_eq!(w.marks(), "");
    // A selection marks nothing
    select_range(w.buffer(), 4, 7);
    wait_ms(400);
    assert_eq!(w.marks(), "");
    // A passive view moving the cursor does nothing
    // SAFETY: the world's tab
    unsafe { (*w.tab).view_passive.set(true) };
    w.cursor_at(16);
    // SAFETY: the world's tab
    unsafe { (*w.tab).view_passive.set(false) };
    wait_ms(400);
    assert_eq!(w.marks(), "");
    // Detached: nothing more
    // SAFETY: the world's tab
    code_highlight_detach(&crate::support::editor::tab_rc(w.tab));
    w.cursor_at(17);
    wait_ms(400);
    assert_eq!(w.marks(), "");
    w.free();

    let w = World::new("notes.txt", "word word\n");
    w.cursor_at(1);
    wait_ms(400);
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
    fake_lsp::ready(w.app, w.tab);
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
