//! Unit tests of search (rust/lookin/src/search/search.rs): case-insensitive
//! matching by characters (utf8_ci_find_from), the explorer bar in Notepad
//! mode (typing selects the first matching row, the selected row kept while
//! it matches, Enter and F3 / Shift+F3 move, a failing text says so,
//! Escape closes and gives the focus back, Find Next clicked), the viewer
//! bar in Emacs mode (matches tagged, the current one apart, [n/total]
//! count, Wrapped prompt, C-g back where it started, the match selected
//! when the bar closes), Vim mode (/ and ? prompts, E486, the wrap
//! message), one bar at a time, the mode changed closing the bar, the
//! explorer search cleared, the viewer match forgotten. Needs a display:
//! skipped without one.

use crate::support::app::{app_new, spin, with_tree};
use crate::support::display::no_display;
use crate::support::gui::{capture_key, click, first, focus_in, has_class, is, label_text, next, nth, visible, window};
use crate::support::{setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_types::App;
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM};
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::tree_nav::{tree_nav_select, tree_nav_selected_row, tree_nav_tree};
use lookin::search::search::*;
use std::ffi::{c_int, c_uint};

pub const SUITE: Suite = Suite {
    name: "search",
    display: true,
    cases: &[
        ("find_from", find_from),
        ("explorer_notepad", explorer_notepad),
        ("explorer_emacs", explorer_emacs),
        ("viewer_emacs", viewer_emacs),
        ("viewer_vim", viewer_vim),
    ],
    ..Suite::BASE
};

struct Fixture {
    app: App,
    win: gtk4::Window,
    bars: [gtk4::Box; 2], // explorer, viewer
    rows: [RowObj; 5],
    view: gtk4::TextView,
    buffer: gtk4::TextBuffer,
}

/// Rows alpha, Beta, gamma, ALPHABET, delta; the text of the viewer
fn setup(mode: c_int, text: &str) -> Fixture {
    setenv("LANGUAGE", "C");
    let app = app_new();
    app.default_editor_mode.set(mode);
    with_tree(app);
    let root = tree_nav_tree(app).expect("a tree").root();
    let rows = ["alpha", "Beta", "gamma", "ALPHABET", "delta"]
        .map(|name| root.append("file", name, name, format!("/{name}")).expect("a container"));
    let buffer = gtk4::TextBuffer::new(None);
    buffer.set_text(text);
    app.buffer.set(Some(&buffer));
    let view = gtk4::TextView::with_buffer(&buffer);
    app.text_view.set(Some(view.upcast_ref()));
    search_init(app);
    let hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    let bars = [app.tree_view.get().unwrap(), view.clone().upcast()].map(|content| {
        let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let scroll = gtk4::ScrolledWindow::new();
        scroll.set_size_request(200, 120);
        scroll.set_child(Some(&content));
        bx.append(&scroll);
        let bar = search_bar_new(app, content == view);
        bx.append(&bar);
        hbox.append(&bx);
        bar
    });
    let win = window(&hbox);
    spin(50);
    Fixture { app, win, bars, rows, view, buffer }
}

fn teardown(f: Fixture) {
    f.win.destroy();
    spin(20);
    search_free(f.app);
    assert!(!search_exists(f.app));
}

fn entry(f: &Fixture, k: usize) -> gtk4::Entry {
    nth(&f.bars[k], 0)
}

fn button(f: &Fixture, k: usize, n: usize) -> gtk4::Button {
    nth(&f.bars[k], n)
}

fn prompt(f: &Fixture, k: usize) -> String {
    label_text(nth::<gtk4::Label>(&f.bars[k], 0))
}

/// The message after the entry or below the buttons: None when hidden
fn echo(f: &Fixture, k: usize) -> Option<String> {
    let after = entry(f, k).next_sibling().filter(|w| is::<gtk4::Label>(w));
    let e = after.unwrap_or_else(|| next(first(&f.bars[k])));
    assert!(is::<gtk4::Label>(&e));
    visible(&e).then(|| label_text(&e))
}

fn key(f: &Fixture, k: usize, keyval: c_int, state: c_uint) -> bool {
    capture_key(entry(f, k), keyval, state)
}

fn selected(f: &Fixture) -> Option<String> {
    tree_nav_selected_row(f.app).map(|row| row.name())
}

fn has_focus(f: &Fixture, w: &impl AsRef<Widget>) -> bool {
    focus_in(&f.win, w)
}

/// "a-b c-d" ranges of the tag named name
fn ranges(f: &Fixture, name: &str) -> String {
    let Some(tag) = f.buffer.tag_table().lookup(name) else { return String::new() };
    let mut out = Vec::new();
    let mut it = f.buffer.start_iter();
    while it.starts_tag(Some(&tag)) || it.forward_to_tag_toggle(Some(&tag)) {
        let a = it.offset();
        it.forward_to_tag_toggle(Some(&tag));
        out.push(format!("{a}-{}", it.offset()));
    }
    out.join(" ")
}

fn selection(f: &Fixture) -> Option<(c_int, c_int)> {
    f.buffer.selection_bounds().map(|(a, b)| (a.offset(), b.offset()))
}

fn assert_selection(f: &Fixture, from: c_int, to: c_int) {
    let cursor = f.buffer.iter_at_mark(&f.buffer.get_insert()).offset();
    assert_eq!(selection(f).unwrap_or((cursor, cursor)), (from, to));
}

fn ci_find(hay: &str, needle: &str, start: c_int) -> c_int {
    utf8_ci_find_from(hay.as_bytes(), needle.as_bytes(), start)
}

fn show(f: &Fixture, from_viewer: bool, backward: bool) {
    show_search(f.app, from_viewer, backward);
}

fn set_mode(f: &Fixture, mode: c_int) {
    f.app.default_editor_mode.set(mode);
    search_mode_changed(f.app);
}

fn find_from() {
    assert_eq!(ci_find("Hello World", "WORLD", 0), 6);
    assert_eq!(ci_find("Hello World", "o", 5), 7);
    assert_eq!(ci_find("Hello World", "o", 8), -1);
    assert_eq!(ci_find("Café CAFÉ", "café", 1), 5); // offsets in characters
    assert_eq!(ci_find("abc", "", 0), -1);
    assert_eq!(ci_find("", "a", 0), -1);
    assert_eq!(ci_find("abc", "abcd", 0), -1);
    assert_eq!(ci_find("abc", "c", -1), -1);
    assert_eq!(ci_find("abc", "c", 2), 2);
    assert_eq!(ci_find("aab", "ab", 0), 1);
    assert_eq!(ci_find("STRASSE", "straße", 0), -1); // by characters, not casefold
}

fn explorer_notepad() {
    if no_display() {
        return;
    }
    let f = setup(EDITOR_MODE_NOTEPAD, "");
    show(&f, false, false);
    assert!(visible(&f.bars[0]));
    assert!(!visible(&f.bars[1]));
    assert!(has_focus(&f, &f.bars[0]));
    assert_eq!(prompt(&f, 0), "Find:");
    assert!(has_class(&f.bars[0], "notepad-bar"));
    assert!(button(&f, 0, 0).is_visible());
    entry(&f, 0).set_text("alp");
    assert_eq!(selected(&f).as_deref(), Some("alpha"));
    assert_eq!(echo(&f, 0), None);
    // Longer text still matching: the row stays
    entry(&f, 0).set_text("alpha");
    assert_eq!(selected(&f).as_deref(), Some("alpha"));
    assert!(key(&f, 0, gdk::GDK_KEY_Return, 0));
    assert_eq!(selected(&f).as_deref(), Some("ALPHABET"));
    assert!(key(&f, 0, gdk::GDK_KEY_F3, 0)); // wraps
    assert_eq!(selected(&f).as_deref(), Some("alpha"));
    assert!(key(&f, 0, gdk::GDK_KEY_F3, gdk::GDK_SHIFT_MASK));
    assert_eq!(selected(&f).as_deref(), Some("ALPHABET"));
    assert!(!key(&f, 0, gdk::GDK_KEY_a, 0));
    // Find Next clicked
    click(button(&f, 0, 0));
    assert_eq!(selected(&f).as_deref(), Some("alpha"));
    assert!(has_focus(&f, &f.bars[0]));
    // No match: said so, the selection stays
    entry(&f, 0).set_text("zz");
    assert_eq!(echo(&f, 0).as_deref(), Some("Cannot find \"zz\""));
    assert_eq!(selected(&f).as_deref(), Some("alpha"));
    // The message on a row of its own below the buttons
    assert!(is::<gtk4::Box>(next(entry(&f, 0))));
    assert!(is::<gtk4::Label>(next(first(&f.bars[0]))));
    entry(&f, 0).set_text("");
    assert_eq!(echo(&f, 0), None);
    // Escape closes, the tree has the focus again
    entry(&f, 0).set_text("gam");
    assert_eq!(selected(&f).as_deref(), Some("gamma"));
    assert!(key(&f, 0, gdk::GDK_KEY_Escape, 0));
    assert!(!visible(&f.bars[0]));
    assert!(has_focus(&f, &f.app.tree_view.get().unwrap()));
    // n / N (do_search) after the bar closed
    do_search(f.app, 1);
    assert_eq!(selected(&f).as_deref(), Some("gamma"));
    tree_nav_select(f.app, &f.rows[0]);
    do_search(f.app, -1);
    assert_eq!(selected(&f).as_deref(), Some("gamma"));
    // The listing changed: the search is forgotten
    search_clear_explorer(f.app);
    assert_eq!(entry(&f, 0).text(), "");
    tree_nav_select(f.app, &f.rows[0]);
    search_again(f.app, 1);
    assert_eq!(selected(&f).as_deref(), Some("alpha"));
    teardown(f);
}

fn explorer_emacs() {
    if no_display() {
        return;
    }
    let f = setup(EDITOR_MODE_EMACS, "");
    tree_nav_select(f.app, &f.rows[1]);
    show(&f, false, false);
    assert_eq!(prompt(&f, 0), "I-search: ");
    assert!(has_class(&f.bars[0], "emacs-minibuffer"));
    assert!(!button(&f, 0, 0).is_visible());
    assert!(is::<gtk4::Label>(next(entry(&f, 0)))); // the count after the entry
    entry(&f, 0).set_text("a");
    // Beta matches: kept, 2nd of the 5 rows with an a
    assert_eq!(selected(&f).as_deref(), Some("Beta"));
    assert_eq!(echo(&f, 0).as_deref(), Some("[2/5]"));
    entry(&f, 0).set_text("alpha");
    assert_eq!(selected(&f).as_deref(), Some("ALPHABET"));
    assert_eq!(echo(&f, 0).as_deref(), Some("[2/2]"));
    assert!(key(&f, 0, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
    assert_eq!(selected(&f).as_deref(), Some("alpha"));
    assert_eq!(prompt(&f, 0), "Wrapped I-search: ");
    assert_eq!(echo(&f, 0).as_deref(), Some("[1/2]"));
    entry(&f, 0).set_text("alphaz");
    assert_eq!(prompt(&f, 0), "Failing I-search: ");
    assert_eq!(echo(&f, 0).as_deref(), Some("[?/0]"));
    // C-g: back to the row selected when the bar opened
    assert!(key(&f, 0, gdk::GDK_KEY_g, gdk::GDK_CONTROL_MASK));
    assert_eq!(selected(&f).as_deref(), Some("Beta"));
    assert!(!visible(&f.bars[0]));
    // C-r opens it backward
    show(&f, false, true);
    assert_eq!(prompt(&f, 0), "I-search backward: ");
    entry(&f, 0).set_text("lta");
    assert_eq!(selected(&f).as_deref(), Some("delta")); // upward from Beta, wrapped
    assert_eq!(prompt(&f, 0), "Wrapped I-search backward: ");
    // Mode changed: the bar closes
    set_mode(&f, EDITOR_MODE_VIM);
    assert!(!visible(&f.bars[0]));
    teardown(f);
}

fn viewer_emacs() {
    if no_display() {
        return;
    }
    let f = setup(EDITOR_MODE_EMACS, "one Two tWo three two");
    show(&f, false, false);
    show(&f, true, false); // one bar at a time
    assert!(!visible(&f.bars[0]));
    assert!(visible(&f.bars[1]));
    assert!(has_focus(&f, &f.bars[1]));
    entry(&f, 1).set_text("two");
    assert_eq!(ranges(&f, "viewer-search-match"), "4-7 8-11 18-21");
    assert_eq!(ranges(&f, "viewer-search-current"), "4-7");
    assert_selection(&f, 4, 4); // tagged, not selected, while the bar is open
    assert_eq!(echo(&f, 1).as_deref(), Some("[1/3]"));
    assert!(key(&f, 1, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
    assert_eq!(echo(&f, 1).as_deref(), Some("[2/3]"));
    assert!(key(&f, 1, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
    assert!(key(&f, 1, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
    assert_eq!(echo(&f, 1).as_deref(), Some("[1/3]"));
    assert_eq!(prompt(&f, 1), "Wrapped I-search: ");
    assert!(key(&f, 1, gdk::GDK_KEY_r, gdk::GDK_CONTROL_MASK));
    assert_eq!(echo(&f, 1).as_deref(), Some("[3/3]"));
    assert_eq!(ranges(&f, "viewer-search-current"), "18-21");
    // Enter closes: the match selected, the tags gone, the focus back
    assert!(key(&f, 1, gdk::GDK_KEY_Return, 0));
    assert!(!visible(&f.bars[1]));
    assert_selection(&f, 18, 21);
    assert_eq!(ranges(&f, "viewer-search-match"), "");
    assert!(has_focus(&f, &f.view));
    // n from the viewer: the next one, selected
    do_viewer_search(f.app, 1);
    assert_selection(&f, 4, 7);
    // Forgotten: from the top again
    search_forget_viewer_match(f.app);
    do_viewer_search(f.app, -1);
    assert_selection(&f, 18, 21);
    // C-g: no selection, the bar closed
    show(&f, true, false);
    entry(&f, 1).set_text("three");
    assert!(key(&f, 1, gdk::GDK_KEY_g, gdk::GDK_CONTROL_MASK));
    assert!(!visible(&f.bars[1]));
    assert_eq!(selection(&f), None);
    // An empty text: failing
    f.buffer.set_text("");
    show(&f, true, false);
    entry(&f, 1).set_text("x");
    assert_eq!(prompt(&f, 1), "Failing I-search: ");
    hide_search(f.app);
    teardown(f);
}

fn viewer_vim() {
    if no_display() {
        return;
    }
    let f = setup(EDITOR_MODE_VIM, "ab ab ab");
    show(&f, true, false);
    assert_eq!(prompt(&f, 1), "/");
    assert!(has_class(&f.bars[1], "vim-commandline"));
    assert!(has_class(entry(&f, 1), "flat"));
    entry(&f, 1).set_text("xy");
    assert_eq!(echo(&f, 1).as_deref(), Some("E486: Pattern not found: xy"));
    entry(&f, 1).set_text("ab");
    assert_eq!(echo(&f, 1), None);
    search_again(f.app, 1);
    search_again(f.app, 1);
    assert_eq!(echo(&f, 1), None);
    search_again(f.app, 1);
    assert_eq!(echo(&f, 1).as_deref(), Some("search hit BOTTOM, continuing at TOP"));
    assert!(!key(&f, 1, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK)); // Emacs keys do nothing here
    assert!(key(&f, 1, gdk::GDK_KEY_Escape, 0));
    assert!(!visible(&f.bars[1]));
    assert_selection(&f, 0, 2);
    show(&f, true, true);
    assert_eq!(prompt(&f, 1), "?");
    entry(&f, 1).set_text(""); // the same text again would not be a change
    entry(&f, 1).set_text("ab");
    assert_eq!(echo(&f, 1).as_deref(), Some("search hit TOP, continuing at BOTTOM"));
    // Notepad now: the look follows at the next opening
    set_mode(&f, EDITOR_MODE_NOTEPAD);
    show(&f, true, false);
    assert_eq!(prompt(&f, 1), "Find:");
    assert!(!has_class(entry(&f, 1), "flat"));
    assert!(!has_class(&f.bars[1], "vim-commandline"));
    click(button(&f, 1, 2)); // close
    assert!(!visible(&f.bars[1]));
    teardown(f);
}
