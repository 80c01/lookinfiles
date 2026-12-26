//! debug_tab: the tab opened in the preview notebook, its state (status,
//! buttons, entry), the console (tags of each kind, invalid UTF-8 made
//! valid, cleared), an expression entered, the call stack set without
//! calling back and chosen by the user, the scopes unfolded when asked
//! (their children read once), the session's tab closed then reopened as
//! it was, another workspace's tab parked and shown again. Needs a display:
//! skipped without one.

use crate::support::app::{new_notebook, notebook, spin};
use crate::support::display::no_display;
use crate::support::gui::{all_of, buffer_text, click, emit, label_text, nth, sensitive, tags_at, window};
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_types::App;
use lookin::core::app_types::VirtualLayout;
use lookin::debug::debug_tab::DebugOutput;
use lookin::debug::debug_tab::DebugState;
use lookin::debug::debug_tab::*;
use std::cell::RefCell;

pub const SUITE: Suite = Suite {
    name: "debug_tab",
    display: true,
    cases: &[("state", state), ("console", console), ("frames_scopes", frames_scopes), ("close_reopen", close_reopen)],
    init: Some(init),
    ..Suite::BASE
};

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
}

fn calls() -> String {
    CALLS.with(|c| c.borrow().clone())
}

fn push(s: String) {
    CALLS.with(|c| c.borrow_mut().push_str(&s));
}

fn act(action: DebugAction) {
    push(format!("act {};", action as i32));
}

fn select_frame(index: u32) {
    push(format!("frame {index};"));
}

fn fetch(reference: i64, store: &gtk4::gio::ListStore) {
    push(format!("fetch {reference};"));
    store.append(&DebugVar::new(b"x", Some(b"42"), Some(b"int"), 0));
}

fn evaluate(expression: &str) {
    push(format!("eval {expression};"));
}

fn button(page: &Widget, tip: &str) -> gtk4::Button {
    all_of::<gtk4::Button>(page).into_iter().find(|b| b.tooltip_text().as_deref() == Some(tip)).expect(tip)
}

struct Fixture {
    app: App,
    win: gtk4::Window,
}

fn setup() -> Fixture {
    let app = crate::support::app::app_new();
    app.workspaces.count.set(2);
    let nb = new_notebook(app);
    nb.append_page(&gtk4::Label::new(Some("preview")), None::<&Widget>);
    let win = window(&nb);
    win.set_default_size(900, 700);
    app.frame.window.set(Some(win.upcast_ref()));
    let a = DebugTabActions {
        act: Some(act),
        select_frame: Some(select_frame),
        fetch: Some(fetch),
        evaluate: Some(evaluate),
    };
    debug_tab_set_actions(Some(&a));
    CALLS.with(|c| c.borrow_mut().clear());
    Fixture { app, win }
}

fn teardown(f: &Fixture) {
    debug_tab_set_actions(None);
    f.win.destroy();
    spin(20);
    f.app.pages.debug_parked.clear();
    for i in 0..f.app.workspaces.count.get() as usize {
        let ws = &f.app.workspaces.layouts[i];
        ws.debug_page.clear();
    }
    // f.app kept: the page freed later may still point to it
}

fn status(page: &Widget) -> gtk4::Label {
    nth(page, 0)
}

fn page_of(f: &Fixture) -> Widget {
    f.app.pages.debug.get().expect("the tab")
}

fn state() {
    if no_display() {
        return;
    }
    let f = setup();
    debug_tab_show(f.app, true);
    let page = &page_of(&f);
    assert!(f.app.pages.debug_session.get().as_ref() == Some(page));
    let nb = &notebook(f.app);
    assert_eq!(nb.n_pages(), 2);
    assert_eq!(nb.current_page(), Some(1));
    assert!(nb.tab_is_reorderable(page));
    assert!(nb.tab_is_detachable(page));
    assert!(debug_tab_open(f.app).as_ref() == Some(page));
    assert_eq!(label_text(status(page)), "Not debugging (F5 starts)");
    let cont = &button(page, "Start or Continue (F5)");
    let pause = &button(page, "Pause (F6)");
    let over = &button(page, "Step Over (F10)");
    let stop = &button(page, "Stop (Shift+F5)");
    let entry = &nth::<gtk4::Entry>(page, 0);
    assert!(entry.has_css_class("debug-eval"));
    assert!(sensitive(cont));
    assert!(!sensitive(pause));
    assert!(!sensitive(stop));
    assert!(!sensitive(entry));
    debug_tab_set_state(f.app, DebugState::Running, Some(b"a <b> & c"));
    assert_eq!(status(page).label(), "<b>Running</b>  a &lt;b&gt; &amp; c");
    assert!(!sensitive(cont));
    assert!(sensitive(pause));
    assert!(!sensitive(over));
    assert!(sensitive(stop));
    debug_tab_set_state(f.app, DebugState::Stopped, Some(b""));
    assert_eq!(status(page).label(), "<b>Paused</b>");
    assert!(sensitive(cont));
    assert!(!sensitive(pause));
    assert!(sensitive(over));
    assert!(sensitive(entry));
    debug_tab_set_state(f.app, DebugState::Starting, None);
    assert_eq!(label_text(status(page)), "Starting…");
    // The buttons call the actions
    click(stop);
    assert_eq!(calls(), "act 6;");
    teardown(&f);
}

fn console_buffer(page: &Widget) -> gtk4::TextBuffer {
    nth::<gtk4::TextView>(page, 0).buffer()
}

fn console() {
    if no_display() {
        return;
    }
    let f = setup();
    debug_tab_show(f.app, false);
    let page = &page_of(&f);
    let buf = &console_buffer(page);
    debug_tab_append(f.app, b"out\n", DebugOutput::Program);
    debug_tab_append(f.app, b"err\xff\n", DebugOutput::Error);
    debug_tab_append(f.app, b"info\n", DebugOutput::Info);
    debug_tab_append(f.app, b"res\n", DebugOutput::Result);
    assert_eq!(buffer_text(buf, false), "out\nerr\u{fffd}\ninfo\nres\n");
    const TAGS: [Option<&str>; 4] = [None, Some("debug-error"), Some("debug-info"), Some("debug-result")];
    for (line, want) in TAGS.iter().enumerate() {
        let at = buf.iter_at_line(line as i32).unwrap().offset();
        assert_eq!(tags_at(buf, at), want.map(str::to_string).into_iter().collect::<Vec<_>>());
    }
    // An expression: echoed, evaluated, the entry emptied; none when empty
    debug_tab_set_state(f.app, DebugState::Stopped, None);
    let entry = &nth::<gtk4::Entry>(page, 0);
    entry.set_text("x + 1");
    emit(entry, "activate");
    assert_eq!(calls(), "eval x + 1;");
    assert_eq!(entry.text(), "");
    emit(entry, "activate");
    assert_eq!(calls(), "eval x + 1;");
    assert!(buffer_text(buf, false).ends_with("res\n> x + 1\n"));
    debug_tab_clear(f.app);
    assert_eq!(buf.char_count(), 0);
    // Past 2 M characters, the first half (1 M) goes before the next text
    // (the tab not in front: no layout of it all)
    let len = 800000usize;
    let mut big = vec![b'a'; len];
    for _ in 0..3 {
        debug_tab_append(f.app, &big, DebugOutput::Program);
    }
    assert_eq!(buf.char_count(), 2400000);
    big[0] = b'z';
    debug_tab_append(f.app, &big, DebugOutput::Program);
    assert_eq!(buf.char_count(), 3200000 - 1024 * 1024);
    teardown(&f);
}

fn frames_scopes() {
    if no_display() {
        return;
    }
    let f = setup();
    debug_tab_show(f.app, true);
    let page = &page_of(&f);
    spin(30);
    debug_tab_set_frames(f.app, &["main  main.c:3", "start"], 1);
    let fsel: gtk4::SingleSelection = nth::<gtk4::ListView>(page, 0).model().and_downcast().unwrap();
    assert_eq!(fsel.n_items(), 2);
    assert_eq!(fsel.selected(), 1);
    assert_eq!(calls(), ""); // set, not chosen
    fsel.set_selected(0);
    assert_eq!(calls(), "frame 0;");
    CALLS.with(|c| c.borrow_mut().clear());
    // The scopes: the ones to unfold unfolded at once; the children of a
    // variable with a reference read once (the model asks them to know
    // whether a row unfolds), none for a leaf
    let scopes = gtk4::gio::ListStore::new::<DebugVar>();
    let locals = DebugVar::new(b"Locals", None, None, 10);
    locals.set_unfold(true);
    scopes.append(&locals);
    scopes.append(&DebugVar::new(b"Registers", None, Some(b""), 20));
    scopes.append(&DebugVar::new(b"n", Some(b"1"), Some(b""), 0));
    debug_tab_set_scopes(f.app, Some(&scopes));
    let rows = nth::<gtk4::ListView>(page, 1).model().unwrap();
    assert!(calls().contains("fetch 10;"));
    assert_eq!(rows.n_items(), 4); // Locals, x, Registers, n
    let row: gtk4::TreeListRow = rows.item(2).and_downcast().unwrap();
    assert!(row.is_expandable());
    assert!(!row.is_expanded());
    row.set_expanded(true);
    row.set_expanded(false);
    row.set_expanded(true); // read once
    assert_eq!(rows.n_items(), 5); // Locals, x, Registers, x, n
    assert_eq!(calls(), "fetch 10;fetch 20;");
    let row: gtk4::TreeListRow = rows.item(4).and_downcast().unwrap();
    assert!(!row.is_expandable()); // no reference: a leaf
    debug_tab_set_scopes(f.app, None);
    assert_eq!(rows.n_items(), 0);
    debug_tab_set_frames(f.app, &[], 0);
    assert_eq!(fsel.n_items(), 0);
    teardown(&f);
}

fn ws(app: App, i: usize) -> &'static VirtualLayout {
    &app.workspaces.layouts[i]
}

fn close_reopen() {
    if no_display() {
        return;
    }
    let f = setup();
    let app = f.app;
    debug_tab_show(app, true);
    let page = &app.pages.debug.get().unwrap();
    debug_tab_append(app, b"kept\n", DebugOutput::Info);
    spin(30);
    assert!(debug_tab_close_shown(app));
    assert!(!app.pages.debug.is_set());
    assert!(app.pages.debug_parked.get().as_ref() == Some(page));
    assert_eq!(notebook(app).n_pages(), 1);
    assert!(!debug_tab_close_shown(app));
    debug_tab_append(app, b"more\n", DebugOutput::Info); // still written to
    debug_tab_reopen_closed(app);
    assert!(app.pages.debug.get().as_ref() == Some(page));
    assert!(!app.pages.debug_parked.is_set());
    assert_eq!(buffer_text(&console_buffer(page), false), "kept\nmore\n");
    // Another workspace: the page parked with the one left, back with it
    debug_tab_workspace_hidden(app, ws(app, 0));
    assert!(!app.pages.debug.is_set());
    assert!(ws(app, 0).debug_page.get().as_ref() == Some(page));
    assert_eq!(notebook(app).n_pages(), 1);
    app.workspaces.current.set(1);
    debug_tab_show(app, false); // a tab of its own takes the session
    let other = &app.pages.debug.get().unwrap();
    assert!(other != page);
    assert!(app.pages.debug_session.get().as_ref() == Some(other));
    debug_tab_workspace_hidden(app, ws(app, 1));
    app.workspaces.current.set(0);
    debug_tab_workspace_shown(app, ws(app, 0));
    assert!(app.pages.debug.get().as_ref() == Some(page));
    assert!(!ws(app, 0).debug_page.is_set());
    debug_tab_workspace_removed(app, ws(app, 1));
    assert!(!ws(app, 1).debug_page.is_set());
    debug_tab_close(app);
    assert!(!app.pages.debug.is_set());
    assert!(!app.pages.debug_parked.is_set()); // not the session's: gone
    teardown(&f);
}
