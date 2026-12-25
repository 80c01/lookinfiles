//! editor_expand: growing with the built-in ranges (word, brackets, line,
//! whole text) and shrinking back to the cursor, counts, an edit or another
//! selection starting afresh, Org-mode and NULL refused; a ready language
//! server (a fake one, support::fake_lsp, asked by the real code_intel):
//! the params asked, the answer's ranges then the whole text, growths and
//! shrinks while it answers, a stale, older or dropped answer ignored,
//! positions clamped, asked at a byte index, a failed answer falling back
//! to the built-in ranges, a server without selection ranges; the buffer
//! let go with the view; the keys of Notepad and Emacs and their messages
//! (the texts the real message_str() puts in the mode's message
//! label, test_hooks::LABEL_SET_TEXT logging them); Vim selecting in Visual
//! mode, each step back to the cursor (leaving Visual mode), the engine
//! left alone in another mode (and holding the buffer's selection in Visual
//! mode).

use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::editor::{list_set, tab_new};
use crate::support::gui::window;
use crate::support::mode_state::{message_label, Planted};
use crate::support::{fake_lsp, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gd;
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextView, Window};
use lookin::code::code_intel::code_intel_shutdown;
use lookin::core::app_types::{App, Tab};
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use lookin::editor::editor_expand::{editor_expand_claims_key, editor_expand_handle_key, editor_expand_run};
use lookin::editor::editor_modes_private::mode_state_take;
use lookin::test_hooks;
use lookin::vim::vim_engine::{
    cursor as vim_cursor, feed as vim_feed, mode as vim_mode, VimEngine, MODE_NORMAL, MODE_VISUAL,
};
use lookin::vim::vim_engine_visual::selection as vim_selection;
use lookin::vim::vim_keys::KEY_ESC;
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "editor_expand",
    display: true,
    cases: &[("builtin", builtin), ("server", server), ("keys", keys), ("vim", vim)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    static PROJECT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    /// the requests of the server answered, as bits
    static ANSWERED: Cell<u32> = const { Cell::new(0) };
}

const SELECTION: &str = "textDocument/selectionRange";
const CAPS_SELECTION: &str = "{\"positionEncoding\":\"utf-8\",\"selectionRangeProvider\":true}";

fn init() {
    setenv("LANGUAGE", "C");
    test_hooks::LABEL_SET_TEXT.set(Some(wrap_label_set_text));
    fake_lsp::init(Some("clangd"), Some("c"));
    PROJECT.set(tmp_dir("expand-test-XXXXXX"));
}

fn fini() {
    fake_lsp::cleanup();
    let _ = std::fs::remove_dir(PROJECT.with_borrow(PathBuf::clone));
}

fn wrap_label_set_text(label: &gtk4::Label, text: &str) {
    label.set_text(text);
    if *label == message_label() {
        CALLS.with_borrow_mut(|c| c.push_str(&format!("[message {text}]")));
    }
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn calls_clear() {
    CALLS.with_borrow_mut(String::clear);
}

/// The newest request not answered yet, waited for (older: the one
/// before it), answered with json (None: an error), read by the client
fn reply(older: bool, json: Option<&str>) {
    let mut index: i32 = -1;
    let end = Instant::now() + Duration::from_secs(10);
    while index < 0 {
        let mut skip = if older { 1 } else { 0 };
        let answered = ANSWERED.get();
        let mut i = fake_lsp::count(SELECTION) as i32 - 1;
        while i >= 0 && index < 0 {
            if answered & (1u32 << i) == 0 {
                if skip == 0 {
                    index = i;
                }
                skip -= 1;
            }
            i -= 1;
        }
        if index >= 0 {
            break;
        }
        assert!(Instant::now() < end);
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    ANSWERED.set(ANSWERED.get() | (1u32 << index));
    fake_lsp::reply(fake_lsp::find(SELECTION, index as u32).unwrap().0, json);
    fake_lsp::barrier();
}

fn answer(json: Option<&str>) {
    reply(false, json);
}

fn answer_older(json: Option<&str>) {
    reply(true, json);
}

/// The parameters of the nth request, which must be want (with "@P" the
/// project)
#[track_caller]
fn check_request(nth: u32, want: &str) {
    let (_, params) = fake_lsp::wait(SELECTION, nth);
    assert_eq!(params, want.replace("@P", PROJECT.with_borrow(|p| p.to_str().unwrap().to_string()).as_str()));
}

#[track_caller]
fn check_calls(want: &str) {
    assert_eq!(calls(), want);
    calls_clear();
}

struct World {
    app: App,
    tab: Tab,
    buffer: TextBuffer,
    st: Planted,
    win: Option<Window>,
}

/// A window with a new view of the tab
fn view_window(tab: &Tab, buffer: &TextBuffer) -> Option<Window> {
    let view = TextView::with_buffer(buffer);
    tab.view.set(Some(view.upcast_ref()));
    Some(window(&view))
}

/// The window closed, its view gone with it (none held here)
fn view_close(w: &mut World) {
    w.win.take().expect("a window").destroy();
    drain();
}

/// The engine of the world's Vim tab
fn engine(w: &World) -> &VimEngine {
    w.st.vim.as_ref().expect("a Vim engine")
}

fn world_init(mode: c_int, path: &str, text: &str) -> World {
    let app = app_new();
    // "/p/": the project
    let path = PROJECT.with_borrow(|p| p.join(&path[3..]));
    let (tab, st) = (tab_new(app, path.to_str()), Planted::new());
    list_set(&app.editors, std::slice::from_ref(&tab));
    let buffer = TextBuffer::new(None);
    buffer.set_text(text);
    tab.buffer.set(Some(&buffer));
    tab.mode.set(mode);
    st.reset(&tab);
    st.plant(&tab);
    if mode == EDITOR_MODE_VIM {
        st.edit(|s| s.vim = Some(VimEngine::new(&buffer, None)));
    }
    let win = view_window(&tab, &buffer);
    fake_lsp::reset();
    ANSWERED.set(0);
    World { app, tab, buffer, st, win }
}

/// The fake server started for the tab, ready, with caps
fn server_start(w: &World, caps: &str) {
    code_intel_shutdown(w.app);
    fake_lsp::reset();
    ANSWERED.set(0);
    fake_lsp::caps(caps);
    fake_lsp::ready(w.app, &w.tab.clone());
}

fn drain() {
    while crate::support::iterate(false) {}
}

fn world_clear(mut w: World) {
    code_intel_shutdown(w.app);
    w.app.editors.borrow_mut().clear();
    w.tab.path.clear();
    drop(vim_take(&w)); // the engine goes
    view_close(&mut w);
    calls_clear();
}

fn vim_take(w: &World) -> Option<std::rc::Rc<VimEngine>> {
    let mut engine = None;
    w.st.edit(|s| engine = s.vim.take());
    engine
}

fn place(w: &World, a: i32, b: i32) {
    w.buffer.select_range(&w.buffer.iter_at_offset(b), &w.buffer.iter_at_offset(a));
}

fn sel(w: &World) -> String {
    let b = &w.buffer;
    let (range, cursor) = match &w.st.vim {
        Some(e) => (vim_selection(e).map(|(s, t)| (s.0, t.0)), vim_cursor(e).0),
        None => (b.selection_bounds(), b.iter_at_mark(&b.get_insert())),
    };
    match range {
        Some((s, t)) => format!("{}-{}", s.offset(), t.offset()),
        None => format!("@{}", cursor.offset()),
    }
}

#[track_caller]
fn check_sel(w: &World, want: &str) {
    assert_eq!(sel(w), want);
}

fn run(w: &World, grow: bool, count: i32) -> bool {
    editor_expand_run(&w.tab, grow as c_int, count) != 0
}

fn insert_end(w: &World, text: &str) {
    w.buffer.insert(&mut w.buffer.end_iter(), text);
}

//                       0123456789012345678
const CODE: &str = "int f(a, (bb + 1));\nx;\n";

fn builtin() {
    if no_display() {
        return;
    }
    let w = world_init(EDITOR_MODE_NOTEPAD, "/p/main.c", CODE);
    // NULL refused
    // Nothing to shrink back to
    place(&w, 11, 11);
    assert!(!run(&w, false, 1));
    // Word, inside the parentheses, the parentheses, ...
    assert!(run(&w, true, 1));
    check_sel(&w, "10-12");
    assert!(run(&w, true, 0)); // count 0: once
    check_sel(&w, "10-16");
    assert!(run(&w, true, 1));
    check_sel(&w, "9-17");
    // The insert at the end
    assert_eq!(w.buffer.iter_at_mark(&w.buffer.get_insert()).offset(), 17);
    assert!(run(&w, true, 2));
    check_sel(&w, "5-18");
    // Grown up to the whole text, then nothing larger
    while run(&w, true, 1) {}
    check_sel(&w, "0-23");
    check_calls("");
    // Shrinking goes back, two at once, then to the cursor
    assert!(run(&w, false, 2));
    assert!(run(&w, false, 1));
    assert!(run(&w, false, 9));
    check_sel(&w, "@11");
    assert!(!run(&w, false, 1));
    // Another selection starts afresh (around its start)
    assert!(run(&w, true, 1));
    place(&w, 20, 20);
    assert!(!run(&w, false, 1));
    assert!(run(&w, true, 1));
    check_sel(&w, "20-21");
    // An edit too
    insert_end(&w, "y");
    assert!(!run(&w, false, 1));
    check_sel(&w, "20-21");
    // Org-mode: never
    w.tab.mode.set(EDITOR_MODE_ORGMODE);
    assert!(!run(&w, true, 1));
    check_sel(&w, "20-21");
    world_clear(w);
}

const ANSWER: &str = concat!(
    "[{\"range\":{\"start\":{\"line\":0,\"character\":10},\"end\":{\"line\":0,\"character\":12}},",
    "\"parent\":{\"range\":{\"start\":{\"line\":0,\"character\":4},\"end\":{\"line\":0,",
    "\"character\":18}},\"parent\":{\"range\":{\"start\":{\"line\":0,\"character\":4},",
    "\"end\":{\"line\":0,\"character\":4}}}}}]"
);

fn server() {
    if no_display() {
        return;
    }
    let mut w = world_init(EDITOR_MODE_NOTEPAD, "/p/main.c", CODE);
    server_start(&w, CAPS_SELECTION);
    place(&w, 11, 11);
    // Asked; the selection waits for the answer
    assert!(run(&w, true, 1));
    check_request(0, "{\"textDocument\":{\"uri\":\"file://@P/main.c\"},\"positions\":[{\"line\":0,\"character\":11}]}");
    check_calls("");
    check_sel(&w, "@11");
    // Two more growths, one shrink while it answers: grown twice
    assert!(run(&w, true, 2));
    assert!(run(&w, false, 1));
    answer(Some(ANSWER));
    check_sel(&w, "4-18");
    // The empty range skipped, then the whole text
    assert!(run(&w, true, 1));
    check_sel(&w, "0-23");
    assert!(!run(&w, true, 1));
    check_calls("");
    assert!(run(&w, false, 3));
    check_sel(&w, "@11");
    // Shrunk to nothing while it answers: the answer ignored
    place(&w, 12, 12);
    assert!(run(&w, true, 1));
    assert!(run(&w, false, 3));
    check_request(1, "{\"textDocument\":{\"uri\":\"file://@P/main.c\"},\"positions\":[{\"line\":0,\"character\":12}]}");
    answer(Some(ANSWER));
    check_sel(&w, "@12");
    check_calls("");
    // A stale answer (an edit since) ignored
    place(&w, 1, 1);
    assert!(run(&w, true, 1));
    insert_end(&w, "y");
    place(&w, 1, 1);
    answer(Some(ANSWER));
    check_sel(&w, "@1");
    // An older answer after a newer request (an edit between): ignored,
    // the newer one used
    place(&w, 11, 11);
    assert!(run(&w, true, 1));
    insert_end(&w, "y");
    assert!(run(&w, true, 1));
    answer_older(Some(ANSWER));
    check_sel(&w, "@11");
    answer(Some(ANSWER));
    check_sel(&w, "10-12");
    place(&w, 1, 1);
    calls_clear();
    // A failed answer: the built-in ranges
    calls_clear();
    assert!(run(&w, true, 1));
    answer(None);
    check_sel(&w, "0-3");
    // Positions past the text: its end; a range past a line end: clamped
    place(&w, 21, 21);
    assert!(run(&w, true, 1));
    answer(Some(concat!(
        "[{\"range\":{\"start\":{\"line\":1,\"character\":1},\"end\":{\"line\":1,\"character\":40}},",
        "\"parent\":{\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":9,\"character\":0}}}}]"
    )));
    check_sel(&w, "21-22");
    assert!(run(&w, true, 1));
    check_sel(&w, "20-25");
    // The line after the last one: the end
    place(&w, 21, 21);
    assert!(run(&w, true, 1));
    answer(Some("[{\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":3,\"character\":2}}}]"));
    check_sel(&w, "20-25");
    // Nothing larger in the answer: the message
    place(&w, 0, 25);
    calls_clear();
    assert!(run(&w, true, 1));
    answer(Some(ANSWER));
    assert!(calls().ends_with("[message No larger selection]"));
    calls_clear();
    // The view gone before the answer: ignored
    place(&w, 11, 11);
    assert!(run(&w, true, 1));
    view_close(&mut w);
    w.win = view_window(&w.tab, &w.buffer);
    answer(Some(ANSWER));
    check_sel(&w, "@11");
    check_calls("");
    // A server without selection ranges: the built-in ranges at once
    server_start(&w, "{\"hoverProvider\":true}");
    assert!(run(&w, true, 1));
    check_sel(&w, "10-12");
    assert_eq!(fake_lsp::count(SELECTION), 0);
    assert!(run(&w, false, 1));
    check_sel(&w, "@11");
    // The view destroyed: the buffer no longer followed
    view_close(&mut w);
    let changed = gtk4::glib::subclass::signal::SignalId::lookup("changed", TextBuffer::static_type()).unwrap();
    assert!(!gtk4::glib::signal::signal_has_handler_pending(&w.buffer, changed, None, false));
    w.win = view_window(&w.tab, &w.buffer);
    world_clear(w);
    // Asked at a byte index (a wide character before)
    let w = world_init(EDITOR_MODE_NOTEPAD, "/p/main.c", "s = \"éé\" + f(ab)\n");
    server_start(&w, CAPS_SELECTION);
    place(&w, 13, 13);
    assert!(run(&w, true, 1));
    check_request(0, "{\"textDocument\":{\"uri\":\"file://@P/main.c\"},\"positions\":[{\"line\":0,\"character\":15}]}");
    world_clear(w);
}

fn claims(w: &World, keyval: u32, state: gd::GdkModifierType) -> bool {
    editor_expand_claims_key(&w.tab, keyval, state) != 0
}

fn handle(w: &World, keyval: u32, state: gd::GdkModifierType) -> bool {
    editor_expand_handle_key(&w.tab, keyval, state) != 0
}

fn keys() {
    if no_display() {
        return;
    }
    let w = world_init(EDITOR_MODE_NOTEPAD, "/p/main.c", CODE);
    let as_ = gd::GDK_ALT_MASK | gd::GDK_SHIFT_MASK;
    let (right, left, up) = (gd::GDK_KEY_Right as u32, gd::GDK_KEY_Left as u32, gd::GDK_KEY_Up as u32);
    let (equal, minus) = (gd::GDK_KEY_equal as u32, gd::GDK_KEY_minus as u32);
    assert!(claims(&w, right, as_));
    assert!(claims(&w, left, as_));
    assert!(!claims(&w, left, as_ | gd::GDK_CONTROL_MASK));
    assert!(!claims(&w, left, gd::GDK_ALT_MASK));
    assert!(!claims(&w, up, as_));
    assert!(!claims(&w, equal, gd::GDK_CONTROL_MASK));
    // NULL refused
    mode_state_take(&w.tab);
    assert!(!claims(&w, right, as_));
    assert!(!handle(&w, right, as_));
    w.st.plant(&w.tab);
    place(&w, 11, 11);
    assert!(!handle(&w, up, as_));
    assert!(handle(&w, left, as_));
    check_calls("[message No smaller selection]");
    assert!(handle(&w, right, as_));
    check_sel(&w, "10-12");
    assert!(handle(&w, left, as_));
    check_sel(&w, "@11");
    check_calls("");
    // Emacs: C-= / C--
    w.tab.mode.set(EDITOR_MODE_EMACS);
    assert!(!claims(&w, right, as_));
    assert!(!claims(&w, equal, gd::GDK_CONTROL_MASK | gd::GDK_SHIFT_MASK));
    assert!(!claims(&w, equal, gd::GDK_CONTROL_MASK | gd::GDK_ALT_MASK));
    assert!(handle(&w, equal, gd::GDK_CONTROL_MASK));
    check_sel(&w, "10-12");
    assert!(handle(&w, minus, gd::GDK_CONTROL_MASK));
    check_sel(&w, "@11");
    place(&w, 0, 24);
    calls_clear();
    assert!(handle(&w, equal, gd::GDK_CONTROL_MASK));
    check_calls("[message No larger selection]");
    // Other modes: no key
    w.tab.mode.set(EDITOR_MODE_VIM);
    assert!(!claims(&w, equal, gd::GDK_CONTROL_MASK));
    assert!(!claims(&w, right, as_));
    world_clear(w);
}

fn vim() {
    if no_display() {
        return;
    }
    let w = world_init(EDITOR_MODE_VIM, "/p/main.c", CODE);
    place(&w, 11, 11);
    assert!(run(&w, true, 2));
    assert_eq!(vim_mode(engine(&w)), MODE_VISUAL);
    check_sel(&w, "10-16");
    assert!(run(&w, false, 1));
    check_sel(&w, "10-12");
    assert!(run(&w, false, 1));
    assert_eq!(vim_mode(engine(&w)), MODE_NORMAL);
    check_sel(&w, "@11");
    // Up to the whole text and back, each step
    let mut grown = 0;
    while run(&w, true, 1) {
        grown += 1;
    }
    assert!(grown >= 4);
    check_sel(&w, "0-23");
    for _ in 0..grown {
        assert!(run(&w, false, 1));
    }
    check_sel(&w, "@11");
    assert!(!run(&w, false, 1));
    // Another mode, the engine kept: the buffer's selection, Vim untouched
    w.tab.mode.set(EDITOR_MODE_NOTEPAD);
    assert!(run(&w, true, 1));
    assert_eq!(vim_mode(engine(&w)), MODE_NORMAL);
    let (a, b) = w.buffer.selection_bounds().expect("a selection");
    assert_eq!((a.offset(), b.offset()), (10, 12));
    // The engine kept in Visual mode: it holds the buffer's selection
    w.tab.mode.set(EDITOR_MODE_VIM);
    place(&w, 11, 11);
    assert!(run(&w, true, 1));
    w.tab.mode.set(EDITOR_MODE_NOTEPAD);
    const CURSOR_AFTER: [i32; 4] = [12, 12, 12, 11];
    for (i, &after) in CURSOR_AFTER.iter().enumerate() {
        assert!(run(&w, i < 2, 1)); // grow twice, shrink twice
        assert!(w.buffer.selection_bounds().is_none());
        assert_eq!(w.buffer.iter_at_mark(&w.buffer.get_insert()).offset(), after);
    }
    vim_feed(engine(&w), KEY_ESC);
    w.tab.mode.set(EDITOR_MODE_VIM);
    place(&w, 11, 11);
    // A Vim tab without its engine: the buffer's selection
    let engine = vim_take(&w);
    assert!(run(&w, true, 1));
    check_sel(&w, "10-12");
    w.st.edit(|s| s.vim = engine);
    world_clear(w);
}
