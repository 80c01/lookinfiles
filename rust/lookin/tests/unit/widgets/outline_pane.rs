//! outline_pane (outline_pane.rs and outline_keys.rs): symbols grouped by
//! kind and in file order (s), the headings, the rows collapsed (c) and
//! kept collapsed across a refresh, the cursor followed (the entry gone to
//! when several share a line), the keys of a mode (Vim moves, Escape, q),
//! the search bar of each mode (the match, the wrap, the failure, Escape
//! back to where it started), the bar moved to a host, a detached pane.
//! Keys go to the key controllers as GTK would send them. Needs a display:
//! skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{all_of, capture_key, first, label_text, next, parent, to, visible, window};
use crate::support::Suite;
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::code::code_outline_tree::*;
use lookin::widgets::outline_pane::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint};
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "outline_pane",
    display: true,
    cases: &[
        ("grouped_and_sorted", grouped_and_sorted),
        ("collapse", collapse),
        ("follow_and_go", follow_and_go),
        ("keys", keys),
        ("search", search),
        ("search_host", search_host),
    ],
    ..Suite::BASE
};

// NavStyle (nav_keys.rs)
use lookin::explorer::nav_keys::{NAV_STYLE_EMACS, NAV_STYLE_NOTEPAD, NAV_STYLE_VIM};
// CodeSymbolKind (code_symbol.rs)
const CODE_SYM_FUNCTION: c_int = 0;
const CODE_SYM_METHOD: c_int = 1;
const CODE_SYM_TYPE: c_int = 3;

/// What the callbacks see and record
struct Shared {
    width: Cell<c_int>,
    cursor: Cell<c_int>,
    style: Cell<c_int>,
    calls: RefCell<String>,
}

struct World {
    win: gtk4::Window,
    host: gtk4::Box,
    pane: OutlinePane,
    shared: Rc<Shared>,
    entries: Rc<Vec<CodeOutlineEntry>>,
}

impl std::ops::Deref for World {
    type Target = Shared;
    fn deref(&self) -> &Shared {
        &self.shared
    }
}

fn callbacks(sh: &Rc<Shared>) -> OutlinePaneCallbacks {
    let (a, b, c, d, e, f, g) = (sh.clone(), sh.clone(), sh.clone(), sh.clone(), sh.clone(), sh.clone(), sh.clone());
    OutlinePaneCallbacks {
        go_to: Some(Box::new(move |en| a.calls.borrow_mut().push_str(&format!("go_to {};", en.name)))),
        cursor_line: Some(Box::new(move || b.cursor.get())),
        escape: Some(Box::new(move || c.calls.borrow_mut().push_str("escape;"))),
        close: Some(Box::new(move || d.calls.borrow_mut().push_str("close;"))),
        nav_style: Some(Box::new(move || e.style.get())),
        panel_action: Some(Box::new(move |action| f.calls.borrow_mut().push_str(&format!("panel {action};")))),
        sort_changed: Some(Box::new(move || g.calls.borrow_mut().push_str("sort;"))),
    }
}

fn entry_new(
    name: &str,
    detail: Option<&str>,
    container: Option<&str>,
    kind: c_int,
    line: c_int,
    column: c_int,
) -> CodeOutlineEntry {
    CodeOutlineEntry::new(name, detail, container, kind, line, column)
}

fn add(a: &mut Vec<CodeOutlineEntry>, e: CodeOutlineEntry) {
    a.push(e);
}

/// parse (function, 0), Parser (type, 2), read (method of Parser, 4),
/// main (function, 8), draw (function, 8, column 10)
fn symbols() -> Rc<Vec<CodeOutlineEntry>> {
    let mut a = Vec::new();
    let a = &mut a;
    add(a, entry_new("parse", Some("int (void)"), None, CODE_SYM_FUNCTION, 0, 0));
    add(a, entry_new("Parser", None, None, CODE_SYM_TYPE, 2, 0));
    add(a, entry_new("read", None, Some("Parser"), CODE_SYM_METHOD, 4, 0));
    add(a, entry_new("main", None, None, CODE_SYM_FUNCTION, 8, 0));
    add(a, entry_new("draw", None, None, CODE_SYM_FUNCTION, 8, 10));
    code_outline_sort(a);
    Rc::new(std::mem::take(a))
}

fn world() -> World {
    let shared = Rc::new(Shared {
        width: Cell::new(0),
        cursor: Cell::new(-1),
        style: Cell::new(NAV_STYLE_VIM),
        calls: RefCell::new(String::new()),
    });
    let (s1, s2) = (shared.clone(), shared.clone());
    let outer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    outer.set_size_request(600, 400);
    let (pane, paned) = OutlinePane::new(
        &gtk4::TextView::new(),
        move || s1.width.get(),
        move |w| s2.width.set(w),
        "Loading",
        callbacks(&shared),
    );
    outer.append(&paned);
    let host = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    outer.append(&host);
    let entries = symbols();
    pane.set_shown(true);
    pane.set_entries(entries.clone(), false, Some("ctags"));
    let win = window(&outer);
    spin(50);
    World { win, host, pane, shared, entries }
}

fn world_free(w: World) {
    w.win.destroy();
    spin(20);
}

fn selection(w: &World) -> gtk4::SingleSelection {
    w.pane.list().model().and_downcast().unwrap()
}

fn n_rows(w: &World) -> c_uint {
    selection(w).n_items()
}

fn selected(w: &World) -> c_uint {
    selection(w).selected()
}

/// "depth:expandable" of row i
fn row_name(w: &World, i: c_uint) -> String {
    let row: gtk4::TreeListRow = selection(w).item(i).and_downcast().unwrap();
    format!("{}:{}", row.depth(), row.is_expandable() as i32)
}

/// The text of the selected row's name label, through the widget bound to it
fn selected_name(w: &World) -> String {
    let Some(sel) = selection(w).selected_item() else { return "-".to_owned() };
    let expanders = all_of::<gtk4::TreeExpander>(w.pane.list());
    let bound = expanders.iter().find(|e| e.list_row().is_some_and(|r| r.upcast_ref::<glib::Object>() == &sel));
    bound.map_or("?".to_owned(), |e| label_text(first(e.child().unwrap())))
}

/// A key sent before the widget's own, then what it changed shown
fn press(w: impl AsRef<Widget>, keyval: c_int, state: c_uint) -> bool {
    let handled = capture_key(w, keyval, state);
    spin(20);
    handled
}

fn list_key(w: &World, keyval: c_int, state: c_uint) -> bool {
    press(w.pane.list(), keyval, state)
}

/// The pane's search bar (held by the pane)
fn bar(w: &World) -> Widget {
    w.pane.search_bar().upcast()
}

fn bar_entry(w: &World) -> Widget {
    next(first(first(bar(w))))
}

fn bar_prompt(w: &World) -> String {
    label_text(first(first(bar(w))))
}

fn bar_echo(w: &World) -> String {
    let echo = next(first(bar(w)));
    if echo.get_visible() {
        label_text(echo)
    } else {
        String::new()
    }
}

fn type_in_bar(w: &World, text: &str) {
    to::<gtk4::Entry>(bar_entry(w)).set_text(text);
    spin(20);
}

fn focus(w: &World) {
    w.pane.focus();
}

fn follow(w: &World) {
    w.pane.follow_cursor();
}

fn set_entries(w: &World, entries: &Rc<Vec<CodeOutlineEntry>>, headings: bool, source: Option<&str>) {
    w.pane.set_entries(entries.clone(), headings, source);
}

fn grouped(w: &World) -> bool {
    w.pane.grouped()
}

fn heading(text: &str, level: c_int, line: c_int) -> CodeOutlineEntry {
    CodeOutlineEntry::heading(text.as_bytes(), level, line).unwrap()
}

fn grouped_and_sorted() {
    if no_display() {
        return;
    }
    let w = world();
    assert!(w.pane.has_entries());
    assert!(grouped(&w));
    // Types (Parser (read)), Functions (parse, main, draw)
    assert_eq!(n_rows(&w), 7);
    assert_eq!(row_name(&w, 0), "0:1");
    focus(&w);
    assert!(list_key(&w, gdk::GDK_KEY_s, 0));
    assert_eq!(*w.calls.borrow(), "sort;");
    assert!(!grouped(&w));
    // File order: parse, Parser (read), main, draw
    assert_eq!(n_rows(&w), 5);
    assert_eq!(row_name(&w, 0), "0:0");
    // Back by kind, twice: every group still open
    for rows in [7, 5, 7] {
        assert!(list_key(&w, gdk::GDK_KEY_s, 0));
        spin(20);
        assert_eq!(n_rows(&w), rows);
    }
    // Headings: no sort, never grouped, s does nothing
    let mut h = Vec::new();
    add(&mut h, heading("Intro", 1, 0));
    add(&mut h, heading("Detail", 2, 3));
    add(&mut h, heading("Next", 1, 6));
    set_entries(&w, &Rc::new(h), true, None);
    spin(20);
    assert!(!grouped(&w));
    assert_eq!(n_rows(&w), 3);
    w.calls.borrow_mut().clear();
    list_key(&w, gdk::GDK_KEY_s, 0);
    assert_eq!(*w.calls.borrow(), "");
    // No entries: the empty page
    set_entries(&w, &Rc::new(Vec::new()), false, None);
    assert_eq!(n_rows(&w), 0);
    world_free(w);
}

fn collapse() {
    if no_display() {
        return;
    }
    let w = world();
    focus(&w);
    assert!(list_key(&w, gdk::GDK_KEY_c, 0));
    spin(20);
    // Every row collapsed: the two groups
    assert_eq!(n_rows(&w), 2);
    // Kept collapsed when the outline comes again
    set_entries(&w, &w.entries, false, Some("ctags"));
    spin(20);
    assert_eq!(n_rows(&w), 2);
    // c again: everything open, every level
    list_key(&w, gdk::GDK_KEY_c, 0);
    spin(20);
    assert_eq!(n_rows(&w), 7);
    // Vim h on a child goes to its parent, h on it closes it
    w.cursor.set(4); // read, in Types > Parser
    follow(&w);
    assert_eq!(selected_name(&w), "read");
    list_key(&w, gdk::GDK_KEY_h, 0);
    assert_eq!(selected_name(&w), "Parser");
    list_key(&w, gdk::GDK_KEY_h, 0);
    assert_eq!(n_rows(&w), 6);
    assert_eq!(selected_name(&w), "Parser");
    // h on it closed: to its parent
    list_key(&w, gdk::GDK_KEY_h, 0);
    assert_eq!(selected_name(&w), "Types");
    list_key(&w, gdk::GDK_KEY_j, 0);
    // l opens it again
    list_key(&w, gdk::GDK_KEY_l, 0);
    assert_eq!(n_rows(&w), 7);
    world_free(w);
}

fn follow_and_go() {
    if no_display() {
        return;
    }
    let w = world();
    w.cursor.set(1);
    follow(&w);
    assert_eq!(selected_name(&w), "parse");
    w.cursor.set(9); // main and draw on line 8: the last one
    follow(&w);
    assert_eq!(selected_name(&w), "draw");
    // main gone to: followed on its line, not draw
    focus(&w);
    list_key(&w, gdk::GDK_KEY_k, 0);
    assert_eq!(selected_name(&w), "main");
    w.pane.list().emit_by_name::<()>("activate", &[&selected(&w)]);
    assert_eq!(*w.calls.borrow(), "go_to main;");
    selection(&w).set_selected(gtk4::INVALID_LIST_POSITION);
    follow(&w);
    assert_eq!(selected_name(&w), "main");
    // Before every entry: nothing selected
    w.cursor.set(-1);
    follow(&w);
    assert_eq!(selected_name(&w), "-");
    world_free(w);
}

fn keys() {
    if no_display() {
        return;
    }
    let w = world();
    focus(&w);
    list_key(&w, gdk::GDK_KEY_j, 0);
    assert_eq!(selected(&w), 0);
    list_key(&w, gdk::GDK_KEY_G, gdk::GDK_SHIFT_MASK);
    assert_eq!(selected(&w), 6);
    list_key(&w, gdk::GDK_KEY_k, 0);
    assert_eq!(selected(&w), 5);
    list_key(&w, gdk::GDK_KEY_g, 0);
    list_key(&w, gdk::GDK_KEY_g, 0);
    assert_eq!(selected(&w), 0);
    assert!(list_key(&w, gdk::GDK_KEY_Escape, 0));
    assert!(list_key(&w, gdk::GDK_KEY_q, 0));
    assert_eq!(*w.calls.borrow(), "escape;close;");
    // Detached: no more calls
    w.pane.detach();
    w.calls.borrow_mut().clear();
    assert!(!list_key(&w, gdk::GDK_KEY_Escape, 0));
    assert_eq!(*w.calls.borrow(), "");
    world_free(w);
}

fn search() {
    if no_display() {
        return;
    }
    let w = world();
    let bar = &bar(&w);
    // Notepad: Ctrl+F, the match, F3 to the next one with the wrap
    w.style.set(NAV_STYLE_NOTEPAD);
    focus(&w);
    list_key(&w, gdk::GDK_KEY_f, gdk::GDK_CONTROL_MASK);
    assert!(visible(bar));
    assert_eq!(bar_prompt(&w), "Find:");
    // Rows: Types, Parser, read, Functions, parse, main, draw
    type_in_bar(&w, "PAR");
    assert_eq!(selected_name(&w), "Parser");
    press(bar_entry(&w), gdk::GDK_KEY_F3, 0);
    assert_eq!(selected_name(&w), "parse");
    assert_eq!(bar_echo(&w), "");
    press(bar_entry(&w), gdk::GDK_KEY_F3, 0);
    assert_eq!(selected_name(&w), "Parser");
    type_in_bar(&w, "zz");
    assert_eq!(bar_echo(&w), "Cannot find \"zz\"");
    // The text replaced: emptied first, back where the search started
    assert_eq!(selected_name(&w), "-");
    // Escape: closed where it is
    press(bar_entry(&w), gdk::GDK_KEY_Escape, 0);
    assert!(!visible(bar));
    assert_eq!(selected_name(&w), "-");
    // Vim: / then n, N (the other way); E486 for nothing
    w.style.set(NAV_STYLE_VIM);
    list_key(&w, gdk::GDK_KEY_slash, 0);
    assert_eq!(bar_prompt(&w), "/");
    type_in_bar(&w, "ma");
    assert_eq!(selected_name(&w), "main");
    press(bar_entry(&w), gdk::GDK_KEY_Return, 0);
    assert!(!visible(bar));
    assert_eq!(selected_name(&w), "main");
    list_key(&w, gdk::GDK_KEY_slash, 0);
    type_in_bar(&w, "r");
    assert_eq!(selected_name(&w), "draw");
    press(bar_entry(&w), gdk::GDK_KEY_Return, 0);
    list_key(&w, gdk::GDK_KEY_n, 0);
    assert_eq!(selected_name(&w), "Parser");
    list_key(&w, gdk::GDK_KEY_N, gdk::GDK_SHIFT_MASK);
    assert_eq!(selected_name(&w), "draw");
    list_key(&w, gdk::GDK_KEY_slash, 0);
    type_in_bar(&w, "qq");
    assert_eq!(bar_echo(&w), "E486: Pattern not found: qq");
    press(bar_entry(&w), gdk::GDK_KEY_Escape, 0);
    // Emacs: C-s, the failing and wrapped prompts, C-g back
    w.style.set(NAV_STYLE_EMACS);
    list_key(&w, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK);
    assert_eq!(bar_prompt(&w), "I-search: ");
    type_in_bar(&w, "xyz");
    assert_eq!(bar_prompt(&w), "Failing I-search: ");
    type_in_bar(&w, "parse");
    assert_eq!(selected_name(&w), "Parser");
    assert_eq!(bar_prompt(&w), "Wrapped I-search: ");
    press(bar_entry(&w), gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK);
    assert_eq!(selected_name(&w), "parse");
    assert_eq!(bar_prompt(&w), "I-search: ");
    press(bar_entry(&w), gdk::GDK_KEY_g, gdk::GDK_CONTROL_MASK);
    assert!(!visible(bar));
    assert_eq!(selected_name(&w), "draw");
    // One match: C-s comes back on it, wrapped
    list_key(&w, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK);
    type_in_bar(&w, "main");
    assert_eq!(selected_name(&w), "main");
    assert_eq!(bar_prompt(&w), "Wrapped I-search: ");
    press(bar_entry(&w), gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK);
    assert_eq!(selected_name(&w), "main");
    assert_eq!(bar_prompt(&w), "Wrapped I-search: ");
    press(bar_entry(&w), gdk::GDK_KEY_Return, 0);
    world_free(w);
}

fn search_host() {
    if no_display() {
        return;
    }
    let w = world();
    let bar = &bar(&w);
    let panel = parent(bar);
    w.pane.set_search_host(Some(&w.host));
    assert!(parent(bar) == w.host);
    // A search being typed is closed when the bar moves
    focus(&w);
    list_key(&w, gdk::GDK_KEY_slash, 0);
    assert!(visible(bar));
    w.pane.set_search_host(None);
    assert!(!visible(bar));
    assert!(parent(bar) == panel);
    // Left in the host: the pane gives it back when it goes
    w.pane.set_search_host(Some(&w.host));
    world_free(w);
}
