//! Unit tests of deep_search_preview (rust/lookin/src/search/deep_search_preview.rs),
//! with the results list of deep_search_list: deep_search_page_notebook();
//! the preview panel shown; Space (asked) previews at once through
//! APP_EVENT_PREVIEW_PATH and, in the preview notebook, brings the Preview
//! page in front; a result moved to is previewed after a frame only beside
//! the preview with the focus in the results, the latest of several;
//! cancel; the page moved beside the preview previews the result selected.
//! Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, setenv, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_CHROME_CHANGED};
use lookin::core::app_types::AppData;
use lookin::search::deep_search::DeepHit;
use lookin::search::deep_search_list::{deep_search_list_add, deep_search_list_new, deep_search_list_reset,
                                       deep_search_list_view, Handlers};
use lookin::search::deep_search_preview::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "deep_search_preview",
    display: true,
    cases: &[
        ("notebook", notebook),
        ("asked", asked),
        ("moved_to", moved_to),
        ("in_preview_notebook", in_preview_notebook),
        ("moved_beside", moved_beside),
    ],
    init: Some(init),
    ..Suite::BASE
};

/// APP_EVENT_PREVIEW_PATH of app_events.h (private in the Rust)
const APP_EVENT_PREVIEW_PATH: c_int = 18;

fn init() {
    setenv("LANGUAGE", "C");
}

type W = *mut g::GtkWidget;

thread_local! {
    static SEEN: RefCell<String> = const { RefCell::new(String::new()) };
}

fn seen() -> String {
    SEEN.with_borrow(String::clone)
}

fn seen_clear() {
    SEEN.with_borrow_mut(String::clear);
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

unsafe extern "C" fn on_preview_path(app: *mut AppData) {
    let p = borrowed((*app).preview_request_path).unwrap_or("(null)");
    let line = (*app).preview_request_line;
    SEEN.with_borrow_mut(|s| s.push_str(&format!("[{p} {line}]")));
}

unsafe extern "C" fn on_chrome(_app: *mut AppData) {
    SEEN.with_borrow_mut(|s| s.push_str("[chrome]"));
}

struct World {
    app: *mut AppData,
    win: W,
    editor: W, // a notebook beside the preview
    page: W,
    list: W,
    dp: *mut DeepSearchPreview,
}

unsafe extern "C" fn on_list_preview(data: *mut c_void, path: *const c_char, line: c_int, asked: glib::gboolean) {
    let w = &*(data as *const World);
    deep_search_preview_result(w.dp, path, line, asked);
}

fn hit(path: &str) -> *mut DeepHit {
    let p = cstr(path);
    // SAFETY: a zeroed DeepHit is what g_new0() gave; the list takes it
    unsafe {
        let h = glib::g_malloc0(std::mem::size_of::<DeepHit>()) as *mut DeepHit;
        (*h).path = glib::g_strdup(p.as_ptr());
        (*h).size = 10;
        (*h).mtime = 1700000000;
        h
    }
}

/// Boxed: the list's preview handler keeps a pointer to it
fn world_new() -> Box<World> {
    seen_clear();
    let mut w = Box::new(World {
        app: null_mut(),
        win: null_mut(),
        editor: null_mut(),
        page: null_mut(),
        list: null_mut(),
        dp: null_mut(),
    });
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave (kept, as the C test did); the world
    // box outlives the list
    unsafe {
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        w.app = app;
        let hbox = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        w.editor = g::gtk_notebook_new();
        g::gtk_widget_set_hexpand(w.editor, 1);
        g::gtk_notebook_append_page(w.editor.cast(), g::gtk_label_new(c"editor".as_ptr()), g::gtk_label_new(c"Editor".as_ptr()));
        (*app).viewer_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_widget_set_hexpand((*app).viewer_box, 1);
        (*app).notebook = g::gtk_notebook_new();
        g::gtk_widget_set_vexpand((*app).notebook, 1);
        g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_button_new_with_label(c"preview".as_ptr()),
                                    g::gtk_label_new(c"Preview".as_ptr()));
        g::gtk_box_append((*app).viewer_box.cast(), (*app).notebook);
        g::gtk_box_append(hbox.cast(), w.editor);
        g::gtk_box_append(hbox.cast(), (*app).viewer_box);
        w.win = window(hbox);
        g::gtk_window_set_default_size(w.win.cast(), 1000, 600);
        (*app).window = w.win.cast();
        app_events_subscribe(app, APP_EVENT_PREVIEW_PATH, Some(on_preview_path));
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
        let handlers = Handlers { reveal: None, open: None, preview: Some(on_list_preview),
                                  data: (&mut *w as *mut World).cast() };
        w.page = gobject::g_object_ref_sink(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0).cast()).cast();
        w.list = deep_search_list_new(app, &handlers);
        g::gtk_widget_set_vexpand(w.list, 1);
        g::gtk_box_append(w.page.cast(), w.list);
        w.dp = deep_search_preview_new(app, w.page, w.list);
    }
    w
}

fn world_free(w: Box<World>) {
    // SAFETY: the world's objects
    unsafe {
        deep_search_preview_free(w.dp);
        g::gtk_window_destroy(w.win.cast());
        gobject::g_object_unref(w.page.cast());
    }
    spin(30);
    // SAFETY: the app
    unsafe { app_events_free(w.app) };
    seen_clear();
}

fn add_hits(w: &World) {
    // SAFETY: the world's list; a new array it takes
    unsafe {
        deep_search_list_reset(w.list, c"/r".as_ptr(), 0);
        let hits = glib::g_ptr_array_new();
        for p in ["/r/a.txt", "/r/b.txt", "/r/c.txt"] {
            glib::g_ptr_array_add(hits, hit(p).cast());
        }
        deep_search_list_add(w.list, hits);
    }
}

fn put_in(w: &World, nb: W) {
    // SAFETY: the world's page and notebooks
    unsafe {
        let was = deep_search_page_notebook(w.page);
        if !was.is_null() {
            g::gtk_notebook_remove_page(was, g::gtk_notebook_page_num(was, w.page));
        }
        let at = g::gtk_notebook_append_page(nb.cast(), w.page, g::gtk_label_new(c"Deep Search".as_ptr()));
        g::gtk_notebook_set_current_page(nb.cast(), at);
    }
    spin(30);
}

fn result(dp: *mut DeepSearchPreview, path: Option<&str>, line: c_int, asked: bool) {
    let p = path.map(cstr);
    // SAFETY: NULL or the preview; NULL or a C string
    unsafe { deep_search_preview_result(dp, p.as_ref().map_or(null(), |p| p.as_ptr()), line, asked as c_int) };
}

fn grab(w: W) {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_grab_focus(w) };
}

fn set_visible(w: W, on: bool) {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_set_visible(w, on as c_int) };
}

fn list_view(w: &World) -> W {
    // SAFETY: the world's list
    unsafe { deep_search_list_view(w.list) }
}

fn notebook() {
    if no_display() {
        return;
    }
    let w = world_new();
    // SAFETY: the world's widgets and app throughout
    unsafe {
        let app = w.app;
        assert!(deep_search_page_notebook(null_mut()).is_null());
        assert!(deep_search_page_notebook(w.page).is_null());
        put_in(&w, (*app).notebook);
        assert!(deep_search_page_notebook(w.page) == (*app).notebook.cast());
        put_in(&w, w.editor);
        assert!(deep_search_page_notebook(w.page) == w.editor.cast());
        // In a box that is a page: not a page of the notebook
        g::gtk_notebook_remove_page(w.editor.cast(), g::gtk_notebook_page_num(w.editor.cast(), w.page));
        let holder = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append(holder.cast(), w.page);
        g::gtk_notebook_append_page(w.editor.cast(), holder, g::gtk_label_new(c"Split".as_ptr()));
        assert!(deep_search_page_notebook(w.page).is_null());
        g::gtk_box_remove(holder.cast(), w.page);
        // show_preview_panel
        set_visible((*app).viewer_box, false);
        deep_search_show_preview_panel(app);
        assert!(g::gtk_widget_get_visible((*app).viewer_box) != 0);
        assert_eq!(seen(), "[chrome]");
        deep_search_show_preview_panel(app); // already shown: nothing
        assert_eq!(seen(), "[chrome]");
    }
    world_free(w);
}

fn asked() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the app
    put_in(&w, unsafe { (*app).notebook });
    add_hits(&w);
    spin(30);
    // SAFETY: the app
    set_visible(unsafe { (*app).viewer_box }, false);
    seen_clear();
    result(w.dp, Some("/r/a.txt"), 4, true);
    assert_eq!(seen(), "[chrome][/r/a.txt 4]");
    // SAFETY: the app and its widgets
    unsafe {
        assert!((*app).preview_request_path.is_null());
        assert!(g::gtk_widget_get_visible((*app).viewer_box) != 0);
        // In the preview notebook: the Preview page in front
        assert_eq!(g::gtk_notebook_get_current_page((*app).notebook.cast()), 0);
    }
    // NULL path or preview: nothing
    seen_clear();
    result(w.dp, None, 1, true);
    result(null_mut(), Some("/x"), 1, true);
    // SAFETY: NULL is accepted
    unsafe { deep_search_preview_cancel(null_mut()) };
    assert_eq!(seen(), "");
    world_free(w);
}

fn moved_to() {
    if no_display() {
        return;
    }
    let w = world_new();
    add_hits(&w);
    put_in(&w, w.editor);
    grab(list_view(&w));
    spin(30);
    seen_clear();
    // Beside the preview, focus in the results: after a frame, the latest one
    result(w.dp, Some("/r/a.txt"), -1, false);
    result(w.dp, Some("/r/b.txt"), 2, false);
    assert_eq!(seen(), "");
    spin(150);
    assert_eq!(seen(), "[/r/b.txt 2]");
    // Cancelled: nothing
    seen_clear();
    result(w.dp, Some("/r/c.txt"), -1, false);
    // SAFETY: the preview
    unsafe { deep_search_preview_cancel(w.dp) };
    spin(150);
    assert_eq!(seen(), "");
    // The focus elsewhere: nothing
    // SAFETY: the app's notebook
    grab(unsafe { g::gtk_notebook_get_nth_page((*w.app).notebook.cast(), 0) });
    spin(20);
    result(w.dp, Some("/r/c.txt"), -1, false);
    spin(150);
    assert_eq!(seen(), "");
    // The preview panel hidden: nothing
    grab(list_view(&w));
    // SAFETY: the app
    set_visible(unsafe { (*w.app).viewer_box }, false);
    spin(20);
    result(w.dp, Some("/r/c.txt"), -1, false);
    spin(150);
    assert_eq!(seen(), "");
    world_free(w);
}

fn in_preview_notebook() {
    if no_display() {
        return;
    }
    let w = world_new();
    add_hits(&w);
    // SAFETY: the app
    put_in(&w, unsafe { (*w.app).notebook });
    grab(list_view(&w));
    spin(30);
    seen_clear();
    // In the preview notebook a result moved to is not previewed
    result(w.dp, Some("/r/a.txt"), -1, false);
    spin(150);
    assert_eq!(seen(), "");
    world_free(w);
}

fn moved_beside() {
    if no_display() {
        return;
    }
    let w = world_new();
    add_hits(&w);
    // SAFETY: the app
    put_in(&w, unsafe { (*w.app).notebook });
    seen_clear();
    // Moved beside the preview: the result selected (the first) previewed, the focus in the results
    put_in(&w, w.editor);
    spin(50);
    assert!(seen().starts_with("[/r/a.txt -1]"));
    // SAFETY: the world's window
    unsafe {
        let focus = g::gtk_root_get_focus(w.win.cast());
        let view = list_view(&w);
        assert!(focus == view || g::gtk_widget_is_ancestor(focus, view) != 0);
    }
    // Back to the same notebook (shown again): nothing
    seen_clear();
    // SAFETY: the editor notebook
    unsafe { g::gtk_notebook_set_current_page(w.editor.cast(), 0) };
    spin(20);
    // SAFETY: as above
    unsafe { g::gtk_notebook_set_current_page(w.editor.cast(), 1) };
    spin(50);
    assert_eq!(seen(), "");
    world_free(w);
}
