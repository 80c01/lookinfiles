//! Unit tests of preview_tagbar (rust/lookin/src/preview/preview_tagbar.rs):
//! the headings of the buffer's heading tags listed (one per line of a
//! range, in order) after the refresh delay, with the entries handed over
//! while their owner is not cancelled, the keys (o, Ctrl+K Ctrl+O, a
//! modifier alone keeping the chord) saving the preference, toggle and
//! set_shown / set_wanted, a row activated moving the cursor and the focus,
//! no tagbar: every call a no-op. Waits poll, up to a few seconds. Needs a
//! display: skipped without one.

use crate::support::display::no_display;
use crate::support::{cstr, iterate, owned, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::code::code_outline_tree::{code_outline_entries_new, code_outline_heading_new};
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_LAYOUT_CHANGED};
use lookin::core::app_types::AppData;
use lookin::core::settings_store::{settings_store_load, settings_store_path, Settings};
use lookin::preview::preview_tagbar::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "preview_tagbar",
    display: true,
    cases: &[("headings", headings), ("keys", keys), ("none", none)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static LAYOUTS: Cell<i32> = const { Cell::new(0) };
    static DIR: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

/// Before any GLib call caches the user directories
fn init() {
    setenv("LANGUAGE", "C");
    let dir = tmp_dir("preview-tagbar-XXXXXX");
    setenv("XDG_CONFIG_HOME", dir.to_str().unwrap());
    DIR.set(dir);
}

fn fini() {
    let _ = std::fs::remove_dir_all(DIR.with_borrow(PathBuf::clone));
}

unsafe extern "C" fn on_layout(_app: *mut AppData) {
    LAYOUTS.set(LAYOUTS.get() + 1);
}

fn wait_for(mut cond: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while !cond() && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    cond()
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

type W = *mut g::GtkWidget;

struct Fixture {
    app: *mut AppData,
    win: W,
    view: W,
    paned: W,
    buffer: *mut g::GtkTextBuffer,
}

fn is_a(w: W, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn setup(pref: bool) -> Fixture {
    LAYOUTS.set(0);
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    unsafe {
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
        (*app).settings.preview_tagbar = pref as c_int;
        (*app).preview_cancellable = gio::g_cancellable_new();
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 800, 400);
        let view = g::gtk_text_view_new();
        let sw = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(sw.cast(), view);
        let paned = preview_tagbar_wrap(app, sw, view);
        assert!(is_a(paned, g::gtk_paned_get_type()));
        g::gtk_window_set_child(win.cast(), paned);
        let buffer = g::gtk_text_view_get_buffer(view.cast());
        for t in [c"md_h1", c"md_h2", c"bold"] {
            g::gtk_text_buffer_create_tag(buffer, t.as_ptr(), null::<c_char>());
        }
        g::gtk_window_present(win.cast());
        Fixture { app, win, view, paned, buffer }
    }
}

fn teardown(f: Fixture) {
    // SAFETY: the fixture's window
    unsafe { g::gtk_window_destroy(f.win.cast()) };
    spin(20);
    // SAFETY: the fixture's app
    unsafe {
        assert!((*f.app).preview_tagbar_state.is_null());
        gobject::g_object_unref((*f.app).preview_cancellable.cast());
        app_events_free(f.app);
        drop(Box::from_raw(f.app));
    }
}

fn insert(f: &Fixture, text: &str, tag: Option<&str>) {
    let t = cstr(text);
    let tg = tag.map(cstr);
    // SAFETY: the fixture's buffer; C strings
    unsafe {
        let mut end: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_end_iter(f.buffer, &mut end);
        g::gtk_text_buffer_insert_with_tags_by_name(f.buffer, &mut end, t.as_ptr(), -1,
                                                    tg.as_ref().map_or(null(), |t| t.as_ptr()), null::<c_char>());
    }
}

fn set_empty(f: &Fixture) {
    // SAFETY: the fixture's buffer
    unsafe { g::gtk_text_buffer_set_text(f.buffer, c"".as_ptr(), 0) };
}

fn fill(f: &Fixture) {
    set_empty(f);
    insert(f, "Title\n", Some("md_h1"));
    for _ in 0..40 {
        insert(f, "body line\n", None);
    }
    insert(f, "Part\nTwo lines\n", Some("md_h2"));
    insert(f, "bold, not a heading\n", Some("bold"));
    for _ in 0..40 {
        insert(f, "more body\n", None);
    }
}

/// The list view under w
fn find_list(w: W) -> W {
    // SAFETY: a plain GType getter
    if is_a(w, unsafe { g::gtk_list_view_get_type() }) {
        return w;
    }
    // SAFETY: a live widget and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let found = find_list(c);
            if !found.is_null() {
                return found;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// The focus of the window in w (or w itself)
fn focus_in(f: &Fixture, w: W) -> bool {
    // SAFETY: the fixture's window
    unsafe {
        let focus = g::gtk_root_get_focus(f.win.cast());
        !focus.is_null() && (focus == w || g::gtk_widget_is_ancestor(focus, w) != 0)
    }
}

fn n_items(list: W) -> c_uint {
    // SAFETY: a live list view
    unsafe { gio::g_list_model_get_n_items(g::gtk_list_view_get_model(list.cast()).cast()) }
}

fn rows(app: *mut AppData) -> c_uint {
    // SAFETY: the app
    let list = unsafe { preview_tagbar_list(app) };
    if list.is_null() {
        0
    } else {
        n_items(list)
    }
}

fn shown(app: *mut AppData) -> bool {
    // SAFETY: the app
    unsafe { preview_tagbar_shown(app) != 0 }
}

fn wanted(app: *mut AppData) -> bool {
    // SAFETY: NULL or the app
    unsafe { preview_tagbar_wanted(app) != 0 }
}

fn available(app: *mut AppData) -> bool {
    // SAFETY: the app
    unsafe { preview_tagbar_available(app) != 0 }
}

fn key(app: *mut AppData, keyval: c_int, mask: c_uint) -> bool {
    // SAFETY: NULL or the app
    unsafe { preview_tagbar_key(app, keyval as c_uint, mask) != 0 }
}

fn cursor_line(f: &Fixture) -> c_int {
    // SAFETY: the fixture's buffer
    unsafe {
        let mut at: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_iter_at_mark(f.buffer, &mut at, g::gtk_text_buffer_get_insert(f.buffer));
        g::gtk_text_iter_get_line(&at)
    }
}

fn activate(list: W, i: c_uint) {
    // SAFETY: a live list view
    unsafe { gobject::g_signal_emit_by_name(list.cast(), c"activate".as_ptr(), i) };
}

/// The preference saved in settings.ini, -1 without the file
fn saved_pref() -> c_int {
    // SAFETY: the path is ours; a zeroed Settings filled by the load
    unsafe {
        let path = settings_store_path();
        let mut out = -1;
        if glib::g_file_test(path, glib::G_FILE_TEST_EXISTS) != 0 {
            let mut st: Settings = std::mem::zeroed();
            settings_store_load(path, &mut st);
            out = st.preview_tagbar;
        }
        glib::g_free(path.cast());
        out
    }
}

fn settings_path() -> String {
    // SAFETY: a new string
    unsafe { owned(settings_store_path()).unwrap() }
}

fn pref(app: *mut AppData) -> c_int {
    // SAFETY: the app
    unsafe { (*app).settings.preview_tagbar }
}

fn headings() {
    if no_display() {
        return;
    }
    let f = setup(true);
    let app = f.app;
    assert!(!available(app));
    assert!(!shown(app));
    assert!(wanted(app));
    fill(&f);
    // Not at once: after the refresh delay
    assert!(!shown(app));
    assert!(available(app));
    assert!(wait_for(|| shown(app)));
    // "Title", then the two lines of "Part"
    assert_eq!(rows(app), 3);

    // Entries handed over, listed while their owner is not cancelled
    // SAFETY: the app; new entries handed over
    unsafe {
        let e = code_outline_entries_new();
        glib::g_ptr_array_add(e.cast(), code_outline_heading_new(c"Bookmark".as_ptr(), 3, 20).cast());
        preview_tagbar_set_outline(app, (*app).preview_cancellable, e.cast());
        glib::g_ptr_array_unref(e.cast());
    }
    assert!(wait_for(|| rows(app) == 4));
    // In the order of the lines: Title, Bookmark, Part, Two lines
    for (i, line) in [0, 20, 41, 42].into_iter().enumerate() {
        // SAFETY: the app
        activate(unsafe { preview_tagbar_list(app) }, i as c_uint);
        assert_eq!(cursor_line(&f), line);
    }
    // SAFETY: the app's cancellable
    unsafe { gio::g_cancellable_cancel((*app).preview_cancellable) };
    fill(&f);
    // Listed again without it (the pane keeps "Title" collapsed: expanded here)
    assert!(wait_for(|| rows(app) == 1));
    // SAFETY: the list's model and its first row
    unsafe {
        let model = g::gtk_list_view_get_model(preview_tagbar_list(app).cast());
        let title = gio::g_list_model_get_item(model.cast(), 0);
        g::gtk_tree_list_row_set_expanded(title.cast(), 1);
        gobject::g_object_unref(title.cast());
    }
    assert!(wait_for(|| rows(app) == 3));

    // A row activated: the cursor on its line, the focus in the text
    // SAFETY: the app; its list
    let list = unsafe { preview_tagbar_list(app) };
    // SAFETY: a live widget
    unsafe { g::gtk_widget_grab_focus(list) };
    activate(list, 1);
    assert_eq!(cursor_line(&f), 41);
    assert!(focus_in(&f, f.view));

    // Toggle: hidden, the focus in the text; not saved
    let path = settings_path();
    let _ = std::fs::remove_file(&path);
    // SAFETY: the app
    unsafe { preview_tagbar_toggle(app) };
    assert!(!shown(app));
    assert!(!wanted(app));
    assert_eq!(pref(app), 1);
    assert_eq!(LAYOUTS.get(), 1);
    assert!(!std::path::Path::new(&path).exists());
    // Off: the buffer is not followed (the hidden list keeps its rows),
    // read again when turned on
    let hidden_list = find_list(f.paned);
    assert!(!hidden_list.is_null());
    let before = n_items(hidden_list);
    assert!(before > 0);
    set_empty(&f);
    spin(200);
    assert_eq!(n_items(hidden_list), before);
    // SAFETY: the app
    unsafe { preview_tagbar_toggle(app) };
    assert!(!shown(app)); // no headings
    assert!(wanted(app));
    assert!(!available(app));
    // SAFETY: the app
    assert!(unsafe { preview_tagbar_list(app) }.is_null());
    teardown(f);
}

fn keys() {
    if no_display() {
        return;
    }
    let f = setup(false);
    let app = f.app;
    fill(&f);
    spin(200);
    assert!(!shown(app));
    let path = settings_path();
    let _ = std::fs::remove_file(&path);
    // o: shown, the focus in the list, saved
    assert!(key(app, gdk::GDK_KEY_o, 0));
    assert!(shown(app));
    // SAFETY: the app
    assert!(focus_in(&f, unsafe { preview_tagbar_list(app) }));
    assert_eq!(pref(app), 1);
    assert_eq!(saved_pref(), 1);
    assert_eq!(LAYOUTS.get(), 1);
    // Not with a modifier, not in a nav prefix
    assert!(!key(app, gdk::GDK_KEY_o, gdk::GDK_ALT_MASK));
    // SAFETY: the app
    unsafe { (*app).nav_prefix = 1 };
    assert!(!key(app, gdk::GDK_KEY_o, 0));
    // SAFETY: the app
    unsafe { (*app).nav_prefix = 0 };
    assert!(!key(app, gdk::GDK_KEY_x, 0));
    // Ctrl+K, Shift alone, Ctrl+O: hidden, saved
    assert!(key(app, gdk::GDK_KEY_k, gdk::GDK_CONTROL_MASK));
    assert!(!key(app, gdk::GDK_KEY_Shift_L, gdk::GDK_CONTROL_MASK));
    assert!(!key(app, gdk::GDK_KEY_Control_R, gdk::GDK_CONTROL_MASK));
    assert!(!key(app, gdk::GDK_KEY_Hyper_R, gdk::GDK_CONTROL_MASK));
    // SAFETY: the app
    assert_eq!(unsafe { preview_tagbar_key(app, gdk::GDK_KEY_O as c_uint, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK) }, 1);
    // Ctrl+Shift+O is not Ctrl+O: the chord ends without a toggle
    assert!(shown(app));
    assert!(key(app, gdk::GDK_KEY_K, gdk::GDK_CONTROL_MASK));
    assert!(key(app, gdk::GDK_KEY_o, gdk::GDK_CONTROL_MASK));
    assert!(wait_for(|| !shown(app)));
    assert_eq!(pref(app), 0);
    assert!(focus_in(&f, f.view));
    assert_eq!(saved_pref(), 0);
    // Ctrl+K then another key: taken, nothing
    assert!(key(app, gdk::GDK_KEY_k, gdk::GDK_CONTROL_MASK));
    assert!(key(app, gdk::GDK_KEY_x, 0));
    assert!(!shown(app));

    // set_shown: the preference too, not saved; set_wanted: not it
    // SAFETY: the app throughout
    unsafe {
        preview_tagbar_set_shown(app, 1);
        assert!(shown(app));
        assert_eq!(pref(app), 1);
        assert_eq!(saved_pref(), 0);
        preview_tagbar_set_wanted(app, 0);
        assert!(!shown(app));
        assert_eq!(pref(app), 1);
        preview_tagbar_place(app);
    }
    let _ = std::fs::remove_file(&path);
    teardown(f);
}

fn none() {
    if no_display() {
        return;
    }
    // SAFETY: a zeroed AppData is what g_new0() gave
    let app: *mut AppData = Box::into_raw(Box::new(unsafe { std::mem::zeroed() }));
    assert!(!key(app, gdk::GDK_KEY_o, 0));
    // SAFETY: the app; NULL owner and entries
    unsafe {
        preview_tagbar_set_outline(app, null_mut(), null_mut());
        preview_tagbar_toggle(app);
    }
    assert!(!available(app));
    assert!(!shown(app));
    assert!(!wanted(app));
    // SAFETY: the app
    unsafe { (*app).settings.preview_tagbar = 1 };
    assert!(wanted(app));
    // SAFETY: the app
    unsafe {
        preview_tagbar_set_wanted(app, 0);
        preview_tagbar_set_shown(app, 0);
        assert_eq!((*app).settings.preview_tagbar, 0);
        preview_tagbar_place(app);
        assert!(preview_tagbar_list(app).is_null());
    }
    assert!(!wanted(null_mut()));
    assert!(!key(null_mut(), gdk::GDK_KEY_o, 0));
    // SAFETY: the app
    unsafe { drop(Box::from_raw(app)) };
}
