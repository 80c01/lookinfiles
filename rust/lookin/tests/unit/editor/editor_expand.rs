//! editor_expand: growing with the built-in ranges (word, brackets, line,
//! whole text) and shrinking back to the cursor, counts, an edit or another
//! selection starting afresh, Org-mode and NULL refused; a ready language
//! server (a fake one, support::fake_lsp, asked by the real code_intel):
//! the params asked, the answer's ranges then the whole text, growths and
//! shrinks while it answers, a stale, older or dropped answer ignored,
//! positions clamped, asked at a byte index, a failed answer falling back
//! to the built-in ranges, a server without selection ranges; the buffer
//! let go with the view; the keys of Notepad and Emacs and their messages
//! (the texts the real editor_mode_message() puts in the mode's message
//! label, test_hooks::LABEL_SET_TEXT logging them); Vim selecting in Visual
//! mode, each step back to the cursor (leaving Visual mode), the engine
//! left alone in another mode (and holding the buffer's selection in Visual
//! mode).

use crate::support::display::{no_display, window};
use crate::support::text::{iter, set_text};
use crate::support::widget_tree::unref;
use crate::support::{fake_lsp, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::editor::editor_defs::widget_of;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use lookin::editor::editor_expand::{editor_expand_claims_key, editor_expand_handle_key, editor_expand_run};
use lookin::editor::editor_modes_private::mode_state_set;
use lookin::editor::editor_modes_private::EditorModeState;
use lookin::test_hooks;
use gtk4::glib::translate::ToGlibPtr;
use lookin::vim::vim_engine::{cursor as vim_cursor, feed as vim_feed, mode as vim_mode, VimEngine, MODE_NORMAL, MODE_VISUAL};
use lookin::vim::vim_engine_visual::selection as vim_selection;
use lookin::vim::vim_keys::KEY_ESC;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;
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
    /// The message label of the modes (Notepad's status, Emacs' echo,
    /// Vim's command line): each text put there logged
    static MSG_LABEL: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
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

unsafe fn wrap_label_set_text(label: *mut c_void, text: *const c_char) {
    // SAFETY: as gtk_label_set_text()
    unsafe { g::gtk_label_set_text(label.cast(), text) };
    let ml = MSG_LABEL.get();
    if !ml.is_null() && label == ml.cast() {
        // SAFETY: a C string
        let t = unsafe { crate::support::borrowed(text) }.unwrap_or("");
        CALLS.with_borrow_mut(|c| c.push_str(&format!("[message {t}]")));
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
        // SAFETY: the default main context
        if unsafe { glib::ffi::g_main_context_iteration(null_mut(), 0) } == 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    ANSWERED.set(ANSWERED.get() | 1u32 << index);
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

#[repr(C)]
struct World {
    app: AppData,
    tab: lookin::core::app_types::Tab,
    st: EditorModeState,
    win: *mut GtkWidget,
}

fn view_window(w: &mut World) -> *mut GtkWidget {
    // SAFETY: the world's buffer; GTK started
    unsafe {
        w.tab.view.set_ptr(g::gtk_text_view_new_with_buffer(w.tab.buffer.ptr()));
        window(w.tab.view.ptr())
    }
}

/// The engine of the world's Vim tab
fn engine(w: &World) -> &VimEngine {
    w.st.vim.as_ref().expect("a Vim engine")
}

fn world_init(mode: c_int, path: &str, text: &str) -> Box<World> {
    // SAFETY: zeroed as the C test made it (memset); GTK started
    unsafe {
        let mut w = Box::new(World { app: AppData::default(), tab: EditorTab::new_tab(), st: EditorModeState::default(),
                                     win: std::ptr::null_mut() });
        std::rc::Rc::get_mut(&mut w.tab).unwrap().app = &mut w.app;
        // "/p/": the project
        w.tab.path.set(lookin::glib::take(crate::support::app::gstr(PROJECT.with_borrow(|p| p.join(&path[3..])).to_str().unwrap())).as_deref());
        crate::support::editor::list_set(&w.app.editors, &[EditorTab::as_raw(&w.tab)]);
        w.tab.buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        set_text(w.tab.buffer.ptr(), text);
        w.tab.mode.set(mode);
        mode_state_set(&w.tab, (&mut w.st as *mut EditorModeState).cast());
        w.st.tab = EditorTab::as_raw(&w.tab);
        if MSG_LABEL.get().is_null() {
            MSG_LABEL.set(glib::gobject_ffi::g_object_ref_sink(g::gtk_label_new(std::ptr::null()).cast()).cast());
        }
        let ml = MSG_LABEL.get();
        w.st.np_status_label = widget_of(ml);
        w.st.emacs_mb_echo = widget_of(ml);
        w.st.vim_cl_echo = widget_of(ml);
        if mode == EDITOR_MODE_VIM {
            // SAFETY: (from_glib_none) the world's buffer, a GObject
            w.st.vim = Some(lookin::vim::vim_engine::VimEngine::new(&gtk4::glib::translate::from_glib_none(w.tab.buffer.ptr()), None));
        }
        w.win = view_window(&mut w);
        fake_lsp::reset();
        ANSWERED.set(0);
        w
    }
}

/// The fake server started for the tab, ready, with caps
fn server_start(w: &mut World, caps: &str) {
    code_intel_shutdown(&mut w.app);
    fake_lsp::reset();
    ANSWERED.set(0);
    fake_lsp::caps(caps);
    fake_lsp::ready(&mut w.app, EditorTab::as_raw(&w.tab));
}

fn drain() {
    // SAFETY: the default main context
    unsafe { while glib::ffi::g_main_context_iteration(null_mut(), 0) != 0 {} }
}

fn world_clear(mut w: Box<World>) {
    // SAFETY: the world's objects, freed once
    unsafe {
        code_intel_shutdown(&mut w.app);
        w.app.editors.borrow_mut().clear();
        w.tab.path.clear();
        w.st.vim = None; // the engine goes
        g::gtk_window_destroy(w.win.cast());
        drain();
        unref(w.tab.buffer.ptr());
    }
    calls_clear();
}

fn place(w: &World, a: i32, b: i32) {
    // SAFETY: the world's buffer
    unsafe {
        let (mut ia, mut ib) = (iter(), iter());
        g::gtk_text_buffer_get_iter_at_offset(w.tab.buffer.ptr(), &mut ia, a);
        g::gtk_text_buffer_get_iter_at_offset(w.tab.buffer.ptr(), &mut ib, b);
        g::gtk_text_buffer_select_range(w.tab.buffer.ptr(), &ib, &ia);
    }
}

/// "start-end" of the selection (Vim: of the Visual range), "@n" a cursor
fn sel(w: &World) -> String {
    let (mut a, mut b) = (iter(), iter());
    // SAFETY: the world's buffer and engine
    unsafe {
        let any;
        if let Some(e) = &w.st.vim {
            let range = vim_selection(e);
            any = range.is_some();
            let (s, t) = range.unwrap_or_else(|| (vim_cursor(e), vim_cursor(e)));
            a = *s.0.to_glib_none().0;
            b = *t.0.to_glib_none().0;
        } else {
            any = g::gtk_text_buffer_get_selection_bounds(w.tab.buffer.ptr(), &mut a, &mut b) != 0;
            if !any {
                g::gtk_text_buffer_get_iter_at_mark(w.tab.buffer.ptr(), &mut a, g::gtk_text_buffer_get_insert(w.tab.buffer.ptr()));
            }
        }
        if !any {
            return format!("@{}", g::gtk_text_iter_get_offset(&a));
        }
        format!("{}-{}", g::gtk_text_iter_get_offset(&a), g::gtk_text_iter_get_offset(&b))
    }
}

#[track_caller]
fn check_sel(w: &World, want: &str) {
    assert_eq!(sel(w), want);
}

fn run(w: &mut World, grow: bool, count: i32) -> bool {
    editor_expand_run(EditorTab::as_raw(&w.tab), grow as c_int, count) != 0
}

fn insert_end(w: &World, text: &std::ffi::CStr) {
    // SAFETY: the world's buffer
    unsafe {
        let mut end = iter();
        g::gtk_text_buffer_get_end_iter(w.tab.buffer.ptr(), &mut end);
        g::gtk_text_buffer_insert(w.tab.buffer.ptr(), &mut end, text.as_ptr(), -1);
    }
}

//                       0123456789012345678
const CODE: &str = "int f(a, (bb + 1));\nx;\n";

fn builtin() {
    if no_display() {
        return;
    }
    let mut w = world_init(EDITOR_MODE_NOTEPAD, "/p/main.c", CODE);
    // NULL refused
    assert_eq!(editor_expand_run(null_mut(), 1, 1), 0);
    // Nothing to shrink back to
    place(&w, 11, 11);
    assert!(!run(&mut w, false, 1));
    // Word, inside the parentheses, the parentheses, ...
    assert!(run(&mut w, true, 1));
    check_sel(&w, "10-12");
    assert!(run(&mut w, true, 0)); // count 0: once
    check_sel(&w, "10-16");
    assert!(run(&mut w, true, 1));
    check_sel(&w, "9-17");
    // The insert at the end
    // SAFETY: the world's buffer
    unsafe {
        let mut ins = iter();
        g::gtk_text_buffer_get_iter_at_mark(w.tab.buffer.ptr(), &mut ins, g::gtk_text_buffer_get_insert(w.tab.buffer.ptr()));
        assert_eq!(g::gtk_text_iter_get_offset(&ins), 17);
    }
    assert!(run(&mut w, true, 2));
    check_sel(&w, "5-18");
    // Grown up to the whole text, then nothing larger
    while run(&mut w, true, 1) {}
    check_sel(&w, "0-23");
    check_calls("");
    // Shrinking goes back, two at once, then to the cursor
    assert!(run(&mut w, false, 2));
    assert!(run(&mut w, false, 1));
    assert!(run(&mut w, false, 9));
    check_sel(&w, "@11");
    assert!(!run(&mut w, false, 1));
    // Another selection starts afresh (around its start)
    assert!(run(&mut w, true, 1));
    place(&w, 20, 20);
    assert!(!run(&mut w, false, 1));
    assert!(run(&mut w, true, 1));
    check_sel(&w, "20-21");
    // An edit too
    insert_end(&w, c"y");
    assert!(!run(&mut w, false, 1));
    check_sel(&w, "20-21");
    // Org-mode: never
    w.tab.mode.set(EDITOR_MODE_ORGMODE);
    assert!(!run(&mut w, true, 1));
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
    server_start(&mut w, CAPS_SELECTION);
    place(&w, 11, 11);
    // Asked; the selection waits for the answer
    assert!(run(&mut w, true, 1));
    check_request(0, "{\"textDocument\":{\"uri\":\"file://@P/main.c\"},\"positions\":[{\"line\":0,\"character\":11}]}");
    check_calls("");
    check_sel(&w, "@11");
    // Two more growths, one shrink while it answers: grown twice
    assert!(run(&mut w, true, 2));
    assert!(run(&mut w, false, 1));
    answer(Some(ANSWER));
    check_sel(&w, "4-18");
    // The empty range skipped, then the whole text
    assert!(run(&mut w, true, 1));
    check_sel(&w, "0-23");
    assert!(!run(&mut w, true, 1));
    check_calls("");
    assert!(run(&mut w, false, 3));
    check_sel(&w, "@11");
    // Shrunk to nothing while it answers: the answer ignored
    place(&w, 12, 12);
    assert!(run(&mut w, true, 1));
    assert!(run(&mut w, false, 3));
    check_request(1, "{\"textDocument\":{\"uri\":\"file://@P/main.c\"},\"positions\":[{\"line\":0,\"character\":12}]}");
    answer(Some(ANSWER));
    check_sel(&w, "@12");
    check_calls("");
    // A stale answer (an edit since) ignored
    place(&w, 1, 1);
    assert!(run(&mut w, true, 1));
    insert_end(&w, c"y");
    place(&w, 1, 1);
    answer(Some(ANSWER));
    check_sel(&w, "@1");
    // An older answer after a newer request (an edit between): ignored,
    // the newer one used
    place(&w, 11, 11);
    assert!(run(&mut w, true, 1));
    insert_end(&w, c"y");
    assert!(run(&mut w, true, 1));
    answer_older(Some(ANSWER));
    check_sel(&w, "@11");
    answer(Some(ANSWER));
    check_sel(&w, "10-12");
    place(&w, 1, 1);
    calls_clear();
    // A failed answer: the built-in ranges
    calls_clear();
    assert!(run(&mut w, true, 1));
    answer(None);
    check_sel(&w, "0-3");
    // Positions past the text: its end; a range past a line end: clamped
    place(&w, 21, 21);
    assert!(run(&mut w, true, 1));
    answer(Some(concat!(
        "[{\"range\":{\"start\":{\"line\":1,\"character\":1},\"end\":{\"line\":1,\"character\":40}},",
        "\"parent\":{\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":9,\"character\":0}}}}]"
    )));
    check_sel(&w, "21-22");
    assert!(run(&mut w, true, 1));
    check_sel(&w, "20-25");
    // The line after the last one: the end
    place(&w, 21, 21);
    assert!(run(&mut w, true, 1));
    answer(Some("[{\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":3,\"character\":2}}}]"));
    check_sel(&w, "20-25");
    // Nothing larger in the answer: the message
    place(&w, 0, 25);
    calls_clear();
    assert!(run(&mut w, true, 1));
    answer(Some(ANSWER));
    assert!(calls().ends_with("[message No larger selection]"));
    calls_clear();
    // The view gone before the answer: ignored
    place(&w, 11, 11);
    assert!(run(&mut w, true, 1));
    // SAFETY: the world's window
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    drain();
    w.win = view_window(&mut w);
    answer(Some(ANSWER));
    check_sel(&w, "@11");
    check_calls("");
    // A server without selection ranges: the built-in ranges at once
    server_start(&mut w, "{\"hoverProvider\":true}");
    assert!(run(&mut w, true, 1));
    check_sel(&w, "10-12");
    assert_eq!(fake_lsp::count(SELECTION), 0);
    assert!(run(&mut w, false, 1));
    check_sel(&w, "@11");
    // The view destroyed: the buffer no longer followed
    // SAFETY: the world's window and buffer
    unsafe {
        g::gtk_window_destroy(w.win.cast());
        drain();
        let changed = glib::gobject_ffi::g_signal_lookup(c"changed".as_ptr(), g::gtk_text_buffer_get_type());
        assert_eq!(glib::gobject_ffi::g_signal_has_handler_pending(w.tab.buffer.ptr().cast(), changed, 0, 0), 0);
    }
    w.win = view_window(&mut w);
    world_clear(w);
    // Asked at a byte index (a wide character before)
    let mut w = world_init(EDITOR_MODE_NOTEPAD, "/p/main.c", "s = \"éé\" + f(ab)\n");
    server_start(&mut w, CAPS_SELECTION);
    place(&w, 13, 13);
    assert!(run(&mut w, true, 1));
    check_request(0, "{\"textDocument\":{\"uri\":\"file://@P/main.c\"},\"positions\":[{\"line\":0,\"character\":15}]}");
    world_clear(w);
}

fn claims(w: &mut World, keyval: u32, state: gdk::GdkModifierType) -> bool {
    editor_expand_claims_key(EditorTab::as_raw(&w.tab), keyval, state) != 0
}

fn handle(w: &mut World, keyval: u32, state: gdk::GdkModifierType) -> bool {
    editor_expand_handle_key(EditorTab::as_raw(&w.tab), keyval, state) != 0
}

fn keys() {
    if no_display() {
        return;
    }
    let mut w = world_init(EDITOR_MODE_NOTEPAD, "/p/main.c", CODE);
    let as_ = gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK;
    let (right, left, up) = (gdk::GDK_KEY_Right as u32, gdk::GDK_KEY_Left as u32, gdk::GDK_KEY_Up as u32);
    let (equal, minus) = (gdk::GDK_KEY_equal as u32, gdk::GDK_KEY_minus as u32);
    assert!(claims(&mut w, right, as_));
    assert!(claims(&mut w, left, as_));
    assert!(!claims(&mut w, left, as_ | gdk::GDK_CONTROL_MASK));
    assert!(!claims(&mut w, left, gdk::GDK_ALT_MASK));
    assert!(!claims(&mut w, up, as_));
    assert!(!claims(&mut w, equal, gdk::GDK_CONTROL_MASK));
    // NULL refused
    assert_eq!(editor_expand_claims_key(null_mut(), right, as_), 0);
    mode_state_set(&w.tab, null_mut());
    assert!(!claims(&mut w, right, as_));
    assert!(!handle(&mut w, right, as_));
    mode_state_set(&w.tab, (&mut w.st as *mut EditorModeState).cast());
    place(&w, 11, 11);
    assert!(!handle(&mut w, up, as_));
    assert!(handle(&mut w, left, as_));
    check_calls("[message No smaller selection]");
    assert!(handle(&mut w, right, as_));
    check_sel(&w, "10-12");
    assert!(handle(&mut w, left, as_));
    check_sel(&w, "@11");
    check_calls("");
    // Emacs: C-= / C--
    w.tab.mode.set(EDITOR_MODE_EMACS);
    assert!(!claims(&mut w, right, as_));
    assert!(!claims(&mut w, equal, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK));
    assert!(!claims(&mut w, equal, gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK));
    assert!(handle(&mut w, equal, gdk::GDK_CONTROL_MASK));
    check_sel(&w, "10-12");
    assert!(handle(&mut w, minus, gdk::GDK_CONTROL_MASK));
    check_sel(&w, "@11");
    place(&w, 0, 24);
    calls_clear();
    assert!(handle(&mut w, equal, gdk::GDK_CONTROL_MASK));
    check_calls("[message No larger selection]");
    // Other modes: no key
    w.tab.mode.set(EDITOR_MODE_VIM);
    assert!(!claims(&mut w, equal, gdk::GDK_CONTROL_MASK));
    assert!(!claims(&mut w, right, as_));
    world_clear(w);
}

fn vim() {
    if no_display() {
        return;
    }
    let mut w = world_init(EDITOR_MODE_VIM, "/p/main.c", CODE);
    let mut it = iter();
    // SAFETY: the world's buffer and engine
    unsafe {
        g::gtk_text_buffer_get_iter_at_offset(w.tab.buffer.ptr(), &mut it, 11);
        g::gtk_text_buffer_place_cursor(w.tab.buffer.ptr(), &it);
        assert!(run(&mut w, true, 2));
        assert_eq!(vim_mode(engine(&w)), MODE_VISUAL);
        check_sel(&w, "10-16");
        assert!(run(&mut w, false, 1));
        check_sel(&w, "10-12");
        assert!(run(&mut w, false, 1));
        assert_eq!(vim_mode(engine(&w)), MODE_NORMAL);
        check_sel(&w, "@11");
        // Up to the whole text and back, each step
        let mut grown = 0;
        while run(&mut w, true, 1) {
            grown += 1;
        }
        assert!(grown >= 4);
        check_sel(&w, "0-23");
        for _ in 0..grown {
            assert!(run(&mut w, false, 1));
        }
        check_sel(&w, "@11");
        assert!(!run(&mut w, false, 1));
        // Another mode, the engine kept: the buffer's selection, Vim untouched
        w.tab.mode.set(EDITOR_MODE_NOTEPAD);
        assert!(run(&mut w, true, 1));
        assert_eq!(vim_mode(engine(&w)), MODE_NORMAL);
        let (mut a, mut b) = (iter(), iter());
        assert_ne!(g::gtk_text_buffer_get_selection_bounds(w.tab.buffer.ptr(), &mut a, &mut b), 0);
        assert_eq!(g::gtk_text_iter_get_offset(&a), 10);
        assert_eq!(g::gtk_text_iter_get_offset(&b), 12);
        // The engine kept in Visual mode: it holds the buffer's selection
        w.tab.mode.set(EDITOR_MODE_VIM);
        g::gtk_text_buffer_place_cursor(w.tab.buffer.ptr(), &it);
        assert!(run(&mut w, true, 1));
        w.tab.mode.set(EDITOR_MODE_NOTEPAD);
        const CURSOR_AFTER: [i32; 4] = [12, 12, 12, 11];
        for (i, &after) in CURSOR_AFTER.iter().enumerate() {
            assert!(run(&mut w, i < 2, 1)); // grow twice, shrink twice
            let (mut x, mut y) = (iter(), iter());
            assert_eq!(g::gtk_text_buffer_get_selection_bounds(w.tab.buffer.ptr(), &mut x, &mut y), 0);
            assert_eq!(g::gtk_text_iter_get_offset(&x), after);
        }
        vim_feed(engine(&w), KEY_ESC);
        w.tab.mode.set(EDITOR_MODE_VIM);
        g::gtk_text_buffer_place_cursor(w.tab.buffer.ptr(), &it);
        // A Vim tab without its engine: the buffer's selection
        let engine = w.st.vim.take();
        assert!(run(&mut w, true, 1));
        check_sel(&w, "10-12");
        w.st.vim = engine;
    }
    world_clear(w);
}
