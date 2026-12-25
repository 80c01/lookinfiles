//! Unit tests of deep_search_preview (rust/lookin/src/search/deep_search_preview.rs),
//! with the results list of deep_search_list: deep_search_page_notebook();
//! the preview panel shown; Space (asked) previews at once through
//! APP_EVENT_PREVIEW_PATH and, in the preview notebook, brings the Preview
//! page in front; a result moved to is previewed after a frame only beside
//! the preview with the focus in the results, the latest of several;
//! cancel; the page moved beside the preview previews the result selected.
//! Needs a display: skipped without one.

use crate::support::gui::{focus_in, window};
use gtk4::prelude::*;
use crate::support::app::{self, app_new, label_page, spin, viewer_box};
use lookin::core::app_types::App;
use crate::support::display::no_display;
use crate::support::{cstr, setenv, Suite};
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_CHROME_CHANGED};
use lookin::search::deep_search::DeepHit;
use lookin::search::deep_search_list::{deep_search_list_new, DeepSearchList, Handlers};
use std::rc::Rc;
use lookin::search::deep_search_preview::*;
use std::cell::RefCell;
use std::ffi::c_int;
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

thread_local! {
    static SEEN: RefCell<String> = const { RefCell::new(String::new()) };
}

fn seen() -> String {
    SEEN.with_borrow(String::clone)
}

fn seen_clear() {
    SEEN.with_borrow_mut(String::clear);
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
    app: App,
    win: gtk4::Window,
    editor: gtk4::Notebook, // a notebook beside the preview
    page: gtk4::Widget,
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
    let app = app_new();
    let hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    let editor = gtk4::Notebook::new();
    editor.set_hexpand(true);
    label_page(&editor, "editor", "Editor");
    let bx = viewer_box(app);
    bx.set_hexpand(true);
    app::notebook(app).append_page(&gtk4::Button::with_label("preview"), Some(&gtk4::Label::new(Some("Preview"))));
    hbox.append(&editor);
    hbox.append(&bx);
    let win = window(&hbox);
    win.set_default_size(1000, 600);
    app.window.set(Some(&win));
    app_events_subscribe(app, APP_EVENT_PREVIEW_PATH, Some(on_preview_path));
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let list = deep_search_list_new(app, handlers);
    list.widget().set_vexpand(true);
    page.append(&list.widget());
    let page: gtk4::Widget = page.upcast();
    let dp = DeepSearchPreview::new(app, &page, &list);
    *shared.borrow_mut() = Some(dp.clone());
    World { app, win, editor, page, list, dp }
}

fn world_free(w: World) {
    w.dp.free();
    w.win.destroy();
    spin(30);
    app_events_free(w.app);
    seen_clear();
}

fn page_notebook(w: &World) -> Option<gtk4::Notebook> {
    deep_search_page_notebook(&w.page)
}

fn add_hits(w: &World) {
    w.list.reset(Some(b"/r"), false);
    w.list.add(["/r/a.txt", "/r/b.txt", "/r/c.txt"].into_iter().map(hit).collect());
}

fn put_in(w: &World, nb: &gtk4::Notebook) {
    if let Some(was) = page_notebook(w) {
        was.remove_page(was.page_num(&w.page));
    }
    let at = nb.append_page(&w.page, Some(&gtk4::Label::new(Some("Deep Search"))));
    nb.set_current_page(Some(at));
    spin(30);
}

fn result(dp: &DeepSearchPreview, path: &str, line: c_int, asked: bool) {
    dp.result(&cstr(path), line, asked);
}

fn notebook() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    assert!(page_notebook(&w).is_none());
    put_in(&w, &app::notebook(app));
    assert!(page_notebook(&w) == Some(app::notebook(app)));
    put_in(&w, &w.editor);
    assert!(page_notebook(&w).as_ref() == Some(&w.editor));
    // In a box that is a page: not a page of the notebook
    w.editor.remove_page(w.editor.page_num(&w.page));
    let holder = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    holder.append(&w.page);
    w.editor.append_page(&holder, Some(&gtk4::Label::new(Some("Split"))));
    assert!(page_notebook(&w).is_none());
    holder.remove(&w.page);
    // show_preview_panel
    app.viewer_box.get().unwrap().set_visible(false);
    deep_search_show_preview_panel(app);
    assert!(app.viewer_box.get().unwrap().get_visible());
    assert_eq!(seen(), "[chrome]");
    deep_search_show_preview_panel(app); // already shown: nothing
    assert_eq!(seen(), "[chrome]");
    world_free(w);
}

fn asked() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    put_in(&w, &app::notebook(app));
    add_hits(&w);
    spin(30);
    app.viewer_box.get().unwrap().set_visible(false);
    seen_clear();
    result(&w.dp, "/r/a.txt", 4, true);
    assert_eq!(seen(), "[chrome][/r/a.txt 4]");
    assert!(!app.preview_request_path.is_set());
    assert!(app.viewer_box.get().unwrap().get_visible());
    // In the preview notebook: the Preview page in front
    assert_eq!(app::notebook(app).current_page(), Some(0));
    world_free(w);
}

fn moved_to() {
    if no_display() {
        return;
    }
    let w = world_new();
    add_hits(&w);
    put_in(&w, &w.editor);
    w.list.view().grab_focus();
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
    app::notebook(w.app).nth_page(Some(0)).unwrap().grab_focus();
    spin(20);
    result(&w.dp, "/r/c.txt", -1, false);
    spin(150);
    assert_eq!(seen(), "");
    // The preview panel hidden: nothing
    w.list.view().grab_focus();
    w.app.viewer_box.get().unwrap().set_visible(false);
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
    put_in(&w, &app::notebook(w.app));
    w.list.view().grab_focus();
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
    put_in(&w, &app::notebook(w.app));
    seen_clear();
    // Moved beside the preview: the result selected (the first) previewed, the focus in the results
    put_in(&w, &w.editor);
    spin(50);
    assert!(seen().starts_with("[/r/a.txt -1]"));
    assert!(focus_in(&w.win, w.list.view()));
    // Back to the same notebook (shown again): nothing
    seen_clear();
    w.editor.set_current_page(Some(0));
    spin(20);
    w.editor.set_current_page(Some(1));
    spin(50);
    assert_eq!(seen(), "");
    world_free(w);
}
