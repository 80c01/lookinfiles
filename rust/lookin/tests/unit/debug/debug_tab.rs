//! debug_tab: the tab opened in the preview notebook, its state (status,
//! buttons, entry), the console (tags of each kind, invalid UTF-8 made
//! valid, cleared), an expression entered, the call stack set without
//! calling back and chosen by the user, the scopes unfolded when asked
//! (their children read once), the session's tab closed then reopened as
//! it was, another workspace's tab parked and shown again. Needs a display:
//! skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, setenv, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkNotebook, GtkTextBuffer, GtkTextIter, GtkWidget};
use gtk4::gio::ffi as gio;
use lookin::core::app_types::{AppData, VirtualLayout};
use lookin::debug::debug_tab::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint};
use std::mem::MaybeUninit;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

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

unsafe extern "C" fn act(_app: *mut AppData, action: c_int) {
    push(format!("act {action};"));
}

unsafe extern "C" fn select_frame(_app: *mut AppData, index: c_uint) {
    push(format!("frame {index};"));
}

unsafe extern "C" fn fetch(_app: *mut AppData, reference: i64, store: *mut gio::GListStore) {
    push(format!("fetch {reference};"));
    // SAFETY: C strings; the store the tab gave
    unsafe {
        let v = debug_var_new(c"x".as_ptr(), c"42".as_ptr(), c"int".as_ptr(), 0);
        gio::g_list_store_append(store, v.cast());
        gobject::g_object_unref(v.cast());
    }
}

unsafe extern "C" fn evaluate(_app: *mut AppData, expression: *const c_char) {
    // SAFETY: a C string
    push(format!("eval {};", unsafe { borrowed(expression) }.unwrap()));
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The n-th widget of type t under w, depth first
fn find(w: *mut GtkWidget, t: glib::ffi::GType, n: &mut i32) -> *mut GtkWidget {
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(w.cast(), t) != 0 {
            let hit = *n == 0;
            *n -= 1;
            if hit {
                return w;
            }
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find(c, t, n);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn nth(w: *mut GtkWidget, t: glib::ffi::GType, mut n: i32) -> *mut GtkWidget {
    find(w, t, &mut n)
}

fn button(page: *mut GtkWidget, tip: &str) -> *mut GtkWidget {
    let mut i = 0;
    loop {
        // SAFETY: GTK types; a live button
        unsafe {
            let b = nth(page, g::gtk_button_get_type(), i);
            assert!(!b.is_null());
            if borrowed(g::gtk_widget_get_tooltip_text(b)) == Some(tip) {
                return b;
            }
        }
        i += 1;
    }
}

struct Fixture {
    app: *mut AppData,
    win: *mut GtkWidget,
}

fn setup() -> Fixture {
    // SAFETY: a zeroed AppData (as g_new0), set up as the C test does
    unsafe {
        let app = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        (*app).num_workspaces = 2;
        (*app).notebook = g::gtk_notebook_new();
        g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_label_new(c"preview".as_ptr()), null_mut());
        let win = display::window((*app).notebook);
        g::gtk_window_set_default_size(win.cast(), 900, 700);
        (*app).window = win.cast();
        let a = DebugTabActions { act: Some(act), select_frame: Some(select_frame), fetch: Some(fetch), evaluate: Some(evaluate) };
        debug_tab_set_actions(&a);
        CALLS.with(|c| c.borrow_mut().clear());
        Fixture { app, win }
    }
}

fn teardown(f: &Fixture) {
    // SAFETY: the fixture of setup()
    unsafe {
        debug_tab_set_actions(null());
        g::gtk_window_destroy(f.win.cast());
        spin(20);
        if !(*f.app).debug_parked_page.is_null() {
            gobject::g_object_unref((*f.app).debug_parked_page.cast());
            (*f.app).debug_parked_page = null_mut();
        }
        for i in 0..(*f.app).num_workspaces as usize {
            let ws = &mut (&mut (*f.app).workspaces)[i];
            if !ws.debug_page.is_null() {
                gobject::g_object_unref(ws.debug_page.cast());
                ws.debug_page = null_mut();
            }
        }
    }
    // f.app kept: the page freed later may still point to it
}

fn status(page: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: GTK types
    nth(page, unsafe { g::gtk_label_get_type() }, 0)
}

fn label_text(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_text(w.cast())) }
}

fn label_markup(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_label(w.cast())) }
}

fn sensitive(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_sensitive(w) != 0 }
}

fn page_of(f: &Fixture) -> *mut GtkWidget {
    // SAFETY: the fixture's AppData
    unsafe { (*f.app).debug_page }
}

fn state() {
    if no_display() {
        return;
    }
    let f = setup();
    // SAFETY (the calls of the case): the fixture's AppData and widgets
    unsafe {
        debug_tab_show(f.app, 1);
        let page = page_of(&f);
        assert!(!page.is_null());
        assert!((*f.app).debug_session_page == page);
        let nb: *mut GtkNotebook = (*f.app).notebook.cast();
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 2);
        assert_eq!(g::gtk_notebook_get_current_page(nb), 1);
        assert!(g::gtk_notebook_get_tab_reorderable(nb, page) != 0);
        assert!(g::gtk_notebook_get_tab_detachable(nb, page) != 0);
        assert!(debug_tab_open(f.app) == page);
        assert_eq!(label_text(status(page)), Some("Not debugging (F5 starts)"));
        let cont = button(page, "Start or Continue (F5)");
        let pause = button(page, "Pause (F6)");
        let over = button(page, "Step Over (F10)");
        let stop = button(page, "Stop (Shift+F5)");
        let entry = nth(page, g::gtk_entry_get_type(), 0);
        assert!(g::gtk_widget_has_css_class(entry, c"debug-eval".as_ptr()) != 0);
        assert!(sensitive(cont));
        assert!(!sensitive(pause));
        assert!(!sensitive(stop));
        assert!(!sensitive(entry));
        debug_tab_set_state(f.app, DEBUG_STATE_RUNNING, c"a <b> & c".as_ptr());
        assert_eq!(label_markup(status(page)), Some("<b>Running</b>  a &lt;b&gt; &amp; c"));
        assert!(!sensitive(cont));
        assert!(sensitive(pause));
        assert!(!sensitive(over));
        assert!(sensitive(stop));
        debug_tab_set_state(f.app, DEBUG_STATE_STOPPED, c"".as_ptr());
        assert_eq!(label_markup(status(page)), Some("<b>Paused</b>"));
        assert!(sensitive(cont));
        assert!(!sensitive(pause));
        assert!(sensitive(over));
        assert!(sensitive(entry));
        debug_tab_set_state(f.app, DEBUG_STATE_STARTING, null());
        assert_eq!(label_text(status(page)), Some("Starting…"));
        // The buttons call the actions
        gobject::g_signal_emit_by_name(stop.cast(), c"clicked".as_ptr());
        assert_eq!(calls(), "act 6;");
    }
    teardown(&f);
}

fn buffer_text(buf: *mut GtkTextBuffer) -> String {
    // SAFETY: a live buffer; the text freed here
    unsafe {
        let mut a = MaybeUninit::<GtkTextIter>::uninit();
        let mut b = MaybeUninit::<GtkTextIter>::uninit();
        g::gtk_text_buffer_get_bounds(buf, a.as_mut_ptr(), b.as_mut_ptr());
        let t = g::gtk_text_buffer_get_text(buf, a.as_ptr(), b.as_ptr(), 0);
        let s = borrowed(t).unwrap().to_owned();
        gffi::g_free(t.cast());
        s
    }
}

fn console_buffer(page: *mut GtkWidget) -> *mut GtkTextBuffer {
    // SAFETY: the page's text view
    unsafe { g::gtk_text_view_get_buffer(nth(page, g::gtk_text_view_get_type(), 0).cast()) }
}

fn console() {
    if no_display() {
        return;
    }
    let f = setup();
    // SAFETY (the calls of the case): the fixture's AppData and widgets
    unsafe {
        debug_tab_show(f.app, 0);
        let page = page_of(&f);
        let buf = console_buffer(page);
        debug_tab_append(f.app, c"out\n".as_ptr(), DEBUG_OUT_PROGRAM);
        debug_tab_append(f.app, c"err\xff\n".as_ptr(), DEBUG_OUT_ERROR);
        debug_tab_append(f.app, c"info\n".as_ptr(), DEBUG_OUT_INFO);
        debug_tab_append(f.app, c"res\n".as_ptr(), DEBUG_OUT_RESULT);
        debug_tab_append(f.app, null(), DEBUG_OUT_INFO);
        assert_eq!(buffer_text(buf), "out\nerr\u{fffd}\ninfo\nres\n");
        const TAGS: [Option<&str>; 4] = [None, Some("debug-error"), Some("debug-info"), Some("debug-result")];
        for (line, want) in TAGS.iter().enumerate() {
            let mut a = MaybeUninit::<GtkTextIter>::uninit();
            g::gtk_text_buffer_get_iter_at_line(buf, a.as_mut_ptr(), line as c_int);
            let tags = g::gtk_text_iter_get_tags(a.as_ptr());
            match want {
                None => assert!(tags.is_null()),
                Some(want) => {
                    assert_eq!(gffi::g_slist_length(tags), 1);
                    let mut name: *mut c_char = null_mut();
                    gobject::g_object_get((*tags).data.cast(), c"name".as_ptr(), &mut name as *mut *mut c_char, null::<c_char>());
                    assert_eq!(borrowed(name), Some(*want));
                    gffi::g_free(name.cast());
                }
            }
            gffi::g_slist_free(tags);
        }
        // An expression: echoed, evaluated, the entry emptied; none when empty
        debug_tab_set_state(f.app, DEBUG_STATE_STOPPED, null());
        let entry = nth(page, g::gtk_entry_get_type(), 0);
        g::gtk_editable_set_text(entry.cast(), c"x + 1".as_ptr());
        gobject::g_signal_emit_by_name(entry.cast(), c"activate".as_ptr());
        assert_eq!(calls(), "eval x + 1;");
        assert_eq!(borrowed(g::gtk_editable_get_text(entry.cast())), Some(""));
        gobject::g_signal_emit_by_name(entry.cast(), c"activate".as_ptr());
        assert_eq!(calls(), "eval x + 1;");
        assert!(buffer_text(buf).ends_with("res\n> x + 1\n"));
        debug_tab_clear(f.app);
        assert_eq!(g::gtk_text_buffer_get_char_count(buf), 0);
        // Past 2 M characters, the first half (1 M) goes before the next text
        // (the tab not in front: no layout of it all)
        let len = 800000usize;
        let mut big = vec![b'a'; len];
        big.push(0);
        for _ in 0..3 {
            debug_tab_append(f.app, big.as_ptr().cast(), DEBUG_OUT_PROGRAM);
        }
        assert_eq!(g::gtk_text_buffer_get_char_count(buf), 2400000);
        big[0] = b'z';
        debug_tab_append(f.app, big.as_ptr().cast(), DEBUG_OUT_PROGRAM);
        assert_eq!(g::gtk_text_buffer_get_char_count(buf), 3200000 - 1024 * 1024);
    }
    teardown(&f);
}

fn frames_scopes() {
    if no_display() {
        return;
    }
    let f = setup();
    // SAFETY (the calls of the case): the fixture's AppData and widgets
    unsafe {
        debug_tab_show(f.app, 1);
        let page = page_of(&f);
        spin(30);
        let frames = [c"main  main.c:3".as_ptr(), c"start".as_ptr(), null()];
        debug_tab_set_frames(f.app, frames.as_ptr(), 1);
        let fsel = g::gtk_list_view_get_model(nth(page, g::gtk_list_view_get_type(), 0).cast());
        assert_eq!(gio::g_list_model_get_n_items(fsel.cast()), 2);
        assert_eq!(g::gtk_single_selection_get_selected(fsel.cast()), 1);
        assert_eq!(calls(), ""); // set, not chosen
        g::gtk_single_selection_set_selected(fsel.cast(), 0);
        assert_eq!(calls(), "frame 0;");
        CALLS.with(|c| c.borrow_mut().clear());
        // The scopes: the ones to unfold unfolded at once; the children of a
        // variable with a reference read once (the model asks them to know
        // whether a row unfolds), none for a leaf
        let scopes = gio::g_list_store_new(debug_var_get_type());
        let locals = debug_var_new(c"Locals".as_ptr(), null(), null(), 10);
        debug_var_set_unfold(locals.cast(), 1);
        let regs = debug_var_new(c"Registers".as_ptr(), null(), c"".as_ptr(), 20);
        let leaf = debug_var_new(c"n".as_ptr(), c"1".as_ptr(), c"".as_ptr(), 0);
        gio::g_list_store_append(scopes, locals.cast());
        gio::g_list_store_append(scopes, regs.cast());
        gio::g_list_store_append(scopes, leaf.cast());
        gobject::g_object_unref(locals.cast());
        gobject::g_object_unref(regs.cast());
        gobject::g_object_unref(leaf.cast());
        debug_tab_set_scopes(f.app, scopes);
        let rows: *mut gio::GListModel = g::gtk_list_view_get_model(nth(page, g::gtk_list_view_get_type(), 1).cast()).cast();
        assert!(calls().contains("fetch 10;"));
        assert_eq!(gio::g_list_model_get_n_items(rows), 4); // Locals, x, Registers, n
        let row: *mut g::GtkTreeListRow = gio::g_list_model_get_item(rows, 2).cast();
        assert!(g::gtk_tree_list_row_is_expandable(row) != 0);
        assert!(g::gtk_tree_list_row_get_expanded(row) == 0);
        g::gtk_tree_list_row_set_expanded(row, 1);
        g::gtk_tree_list_row_set_expanded(row, 0);
        g::gtk_tree_list_row_set_expanded(row, 1); // read once
        assert_eq!(gio::g_list_model_get_n_items(rows), 5); // Locals, x, Registers, x, n
        assert_eq!(calls(), "fetch 10;fetch 20;");
        gobject::g_object_unref(row.cast());
        let row: *mut g::GtkTreeListRow = gio::g_list_model_get_item(rows, 4).cast();
        assert!(g::gtk_tree_list_row_is_expandable(row) == 0); // no reference: a leaf
        gobject::g_object_unref(row.cast());
        debug_tab_set_scopes(f.app, null_mut());
        assert_eq!(gio::g_list_model_get_n_items(rows), 0);
        debug_tab_set_frames(f.app, null(), 0);
        assert_eq!(gio::g_list_model_get_n_items(fsel.cast()), 0);
    }
    teardown(&f);
}

fn ws(app: *mut AppData, i: usize) -> *mut VirtualLayout {
    // SAFETY: the fixture's AppData
    unsafe { &mut (&mut (*app).workspaces)[i] }
}

fn close_reopen() {
    if no_display() {
        return;
    }
    let f = setup();
    let app = f.app;
    // SAFETY (the calls of the case): the fixture's AppData and widgets
    unsafe {
        debug_tab_show(app, 1);
        let page = (*app).debug_page;
        debug_tab_append(app, c"kept\n".as_ptr(), DEBUG_OUT_INFO);
        spin(30);
        assert!(debug_tab_close_shown(app) != 0);
        assert!((*app).debug_page.is_null());
        assert!((*app).debug_parked_page == page);
        assert_eq!(g::gtk_notebook_get_n_pages((*app).notebook.cast()), 1);
        assert!(debug_tab_close_shown(app) == 0);
        debug_tab_append(app, c"more\n".as_ptr(), DEBUG_OUT_INFO); // still written to
        debug_tab_reopen_closed(app);
        assert!((*app).debug_page == page);
        assert!((*app).debug_parked_page.is_null());
        assert_eq!(buffer_text(console_buffer(page)), "kept\nmore\n");
        // Another workspace: the page parked with the one left, back with it
        debug_tab_workspace_hidden(app, ws(app, 0));
        assert!((*app).debug_page.is_null());
        assert!((*ws(app, 0)).debug_page == page);
        assert_eq!(g::gtk_notebook_get_n_pages((*app).notebook.cast()), 1);
        (*app).current_ws = 1;
        debug_tab_show(app, 0); // a tab of its own takes the session
        let other = (*app).debug_page;
        assert!(!other.is_null() && other != page);
        assert!((*app).debug_session_page == other);
        debug_tab_workspace_hidden(app, ws(app, 1));
        (*app).current_ws = 0;
        debug_tab_workspace_shown(app, ws(app, 0));
        assert!((*app).debug_page == page);
        assert!((*ws(app, 0)).debug_page.is_null());
        debug_tab_workspace_removed(app, ws(app, 1));
        assert!((*ws(app, 1)).debug_page.is_null());
        debug_tab_close(app);
        assert!((*app).debug_page.is_null());
        assert!((*app).debug_parked_page.is_null()); // not the session's: gone
    }
    teardown(&f);
}
