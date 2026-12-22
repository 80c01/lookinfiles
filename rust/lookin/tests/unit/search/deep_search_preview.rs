//! Unit tests of deep_search_preview (rust/lookin/src/search/deep_search_preview.rs),
//! with the results list of deep_search_list: deep_search_page_notebook();
//! the preview panel shown; Space (asked) previews at once through
//! APP_EVENT_PREVIEW_PATH and, in the preview notebook, brings the Preview
//! page in front; a result moved to is previewed after a frame only beside
//! the preview with the focus in the results, the latest of several;
//! cancel; the page moved beside the preview previews the result selected.
//! Needs a display: skipped without one.

use lookin::core::app_types::app_static;
use lookin::core::app_types::App;
use crate::support::display::{no_display, window};
use crate::support::{cstr, iterate, setenv, Suite};
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_CHROME_CHANGED};
use lookin::core::app_types::AppData;
use lookin::search::deep_search::DeepHit;
use lookin::search::deep_search_list::{deep_search_list_new, DeepSearchList, Handlers};
use gtk4::glib::translate::{from_glib_borrow, from_glib_none, Borrowed, ToGlibPtr};
use std::rc::Rc;
use lookin::search::deep_search_preview::*;
use std::cell::RefCell;
use std::ffi::c_int;
use std::ptr::null_mut;
use gtk4::prelude::*;
use std::time::{Duration, Instant};
use lookin::core::app_events::APP_EVENT_PREVIEW_PATH;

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

fn on_preview_path(app: App) {
    let p = crate::support::text(&app.preview_request_path);
        let p = p.as_deref().unwrap_or("(null)");
    let line = app.preview_request_line.get();
    SEEN.with_borrow_mut(|s| s.push_str(&format!("[{p} {line}]")));
}

fn on_chrome(_app: App) {
    SEEN.with_borrow_mut(|s| s.push_str("[chrome]"));
}

struct World {
    app: *mut AppData,
    win: W,
    editor: W, // a notebook beside the preview
    page: W,
    list: DeepSearchList,
    dp: DeepSearchPreview,
}

fn hit(path: &str) -> DeepHit {
    DeepHit { path: cstr(path), size: 10, mtime: 1700000000, ..DeepHit::default() }
}

fn world_new() -> World {
    seen_clear();
    let shared: Rc<RefCell<Option<DeepSearchPreview>>> = Rc::default();
    let for_list = shared.clone();
    let handlers = Handlers {
        reveal: Box::new(|_| {}),
        open: Box::new(|_, _, _| {}),
        preview: Box::new(move |path, line, asked| {
            let dp = for_list.borrow().clone();
            if let Some(dp) = dp {
                dp.result(path, line, asked);
            }
        }),
    };
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave (kept, as the C test did)
    unsafe {
        let app: *mut AppData = crate::support::app::app_new();
        let hbox = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        let editor = g::gtk_notebook_new();
        g::gtk_widget_set_hexpand(editor, 1);
        g::gtk_notebook_append_page(editor.cast(), g::gtk_label_new(c"editor".as_ptr()), g::gtk_label_new(c"Editor".as_ptr()));
        (*app).viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_widget_set_hexpand((*app).viewer_box.ptr(), 1);
        crate::support::app::with_notebook(app);
        g::gtk_widget_set_vexpand((*app).notebook.ptr(), 1);
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), g::gtk_button_new_with_label(c"preview".as_ptr()),
                                    g::gtk_label_new(c"Preview".as_ptr()));
        g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
        g::gtk_box_append(hbox.cast(), editor);
        g::gtk_box_append(hbox.cast(), (*app).viewer_box.ptr());
        let win = window(hbox);
        g::gtk_window_set_default_size(win.cast(), 1000, 600);
        (*app).window.set_ptr(win.cast());
        app_events_subscribe(app_static(app), APP_EVENT_PREVIEW_PATH, Some(on_preview_path));
        app_events_subscribe(app_static(app), APP_EVENT_CHROME_CHANGED, Some(on_chrome));
        let page: W = gobject::g_object_ref_sink(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0).cast()).cast();
        let list = deep_search_list_new(app_static(app), handlers);
        let list_w = list.widget();
        list_w.set_vexpand(true);
        g::gtk_box_append(page.cast(), list_w.to_glib_none().0);
        let page_w: gtk4::Widget = from_glib_none(page);
        let dp = DeepSearchPreview::new(app_static(app), &page_w, &list);
        *shared.borrow_mut() = Some(dp.clone());
        World { app, win, editor, page, list, dp }
    }
}

fn world_free(w: World) {
    w.dp.free();
    // SAFETY: the world's objects
    unsafe {
        g::gtk_window_destroy(w.win.cast());
        gobject::g_object_unref(w.page.cast());
    }
    spin(30);
    app_events_free(app_static(w.app));
    seen_clear();
}

fn page_notebook(page: W) -> W {
    if page.is_null() {
        return null_mut();
    }
    // SAFETY: a live widget
    let page: Borrowed<gtk4::Widget> = unsafe { from_glib_borrow(page) };
    deep_search_page_notebook(&page).map_or(null_mut(), |nb| nb.upcast_ref::<gtk4::Widget>().to_glib_none().0)
}

fn add_hits(w: &World) {
    w.list.reset(Some(b"/r"), false);
    w.list.add(["/r/a.txt", "/r/b.txt", "/r/c.txt"].into_iter().map(hit).collect());
}

fn put_in(w: &World, nb: W) {
    // SAFETY: the world's page and notebooks
    unsafe {
        let was: *mut g::GtkNotebook = page_notebook(w.page).cast();
        if !was.is_null() {
            g::gtk_notebook_remove_page(was, g::gtk_notebook_page_num(was, w.page));
        }
        let at = g::gtk_notebook_append_page(nb.cast(), w.page, g::gtk_label_new(c"Deep Search".as_ptr()));
        g::gtk_notebook_set_current_page(nb.cast(), at);
    }
    spin(30);
}

fn result(dp: &DeepSearchPreview, path: &str, line: c_int, asked: bool) {
    dp.result(&cstr(path), line, asked);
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
    w.list.view().to_glib_none().0
}

fn notebook() {
    if no_display() {
        return;
    }
    let w = world_new();
    // SAFETY: the world's widgets and app throughout
    unsafe {
        let app = w.app;
        assert!(page_notebook(null_mut()).is_null());
        assert!(page_notebook(w.page).is_null());
        put_in(&w, (*app).notebook.ptr());
        assert!(page_notebook(w.page) == (*app).notebook.ptr());
        put_in(&w, w.editor);
        assert!(page_notebook(w.page) == w.editor);
        // In a box that is a page: not a page of the notebook
        g::gtk_notebook_remove_page(w.editor.cast(), g::gtk_notebook_page_num(w.editor.cast(), w.page));
        let holder = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append(holder.cast(), w.page);
        g::gtk_notebook_append_page(w.editor.cast(), holder, g::gtk_label_new(c"Split".as_ptr()));
        assert!(page_notebook(w.page).is_null());
        g::gtk_box_remove(holder.cast(), w.page);
        // show_preview_panel
        set_visible((*app).viewer_box.ptr(), false);
        deep_search_show_preview_panel(app_static(app));
        assert!(g::gtk_widget_get_visible((*app).viewer_box.ptr()) != 0);
        assert_eq!(seen(), "[chrome]");
        deep_search_show_preview_panel(app_static(app)); // already shown: nothing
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
    put_in(&w, unsafe { (*app).notebook.ptr() });
    add_hits(&w);
    spin(30);
    // SAFETY: the app
    set_visible(unsafe { (*app).viewer_box.ptr() }, false);
    seen_clear();
    result(&w.dp, "/r/a.txt", 4, true);
    assert_eq!(seen(), "[chrome][/r/a.txt 4]");
    // SAFETY: the app and its widgets
    unsafe {
        assert!(!(*app).preview_request_path.is_set());
        assert!(g::gtk_widget_get_visible((*app).viewer_box.ptr()) != 0);
        // In the preview notebook: the Preview page in front
        assert_eq!(g::gtk_notebook_get_current_page((*app).notebook.ptr().cast()), 0);
    }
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
    result(&w.dp, "/r/a.txt", -1, false);
    result(&w.dp, "/r/b.txt", 2, false);
    assert_eq!(seen(), "");
    spin(150);
    assert_eq!(seen(), "[/r/b.txt 2]");
    // Cancelled: nothing
    seen_clear();
    result(&w.dp, "/r/c.txt", -1, false);
    w.dp.cancel();
    spin(150);
    assert_eq!(seen(), "");
    // The focus elsewhere: nothing
    // SAFETY: the app's notebook
    grab(unsafe { g::gtk_notebook_get_nth_page((*w.app).notebook.ptr().cast(), 0) });
    spin(20);
    result(&w.dp, "/r/c.txt", -1, false);
    spin(150);
    assert_eq!(seen(), "");
    // The preview panel hidden: nothing
    grab(list_view(&w));
    // SAFETY: the app
    set_visible(unsafe { (*w.app).viewer_box.ptr() }, false);
    spin(20);
    result(&w.dp, "/r/c.txt", -1, false);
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
    put_in(&w, unsafe { (*w.app).notebook.ptr() });
    grab(list_view(&w));
    spin(30);
    seen_clear();
    // In the preview notebook a result moved to is not previewed
    result(&w.dp, "/r/a.txt", -1, false);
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
    put_in(&w, unsafe { (*w.app).notebook.ptr() });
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
