//! For the suites of feature modules that need an AppData: a new one (every
//! field NULL, 0 or FALSE, as the C tests' g_new0), the widgets the cases
//! give it (with_notebook(), with_viewer()...), GLib strings put in its
//! fields, the notice shown, the main loop spun for a while.

use crate::support::raw_slots::SetPtr;
use lookin::core::app_events;
use lookin::core::app_types::App;
use super::{cstr, iterate};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::glib::object::{Cast, ObjectType};
use gtk4::prelude::{BoxExt, TextViewExt, WidgetExt};
use lookin::core::app_types::AppData;
use lookin::explorer::explorer_tree::ExplorerTreeObj;
use lookin::workspace::workspace::workspaces_init;
use std::ffi::c_char;
use std::time::{Duration, Instant};

/// A new AppData (`AppData::new()`: as `g_new0(AppData, 1)`), never freed,
/// as the App the modules take
pub fn app_new() -> App {
    AppData::new()
}

/// app->notebook: a new preview notebook (floating, as gtk_notebook_new()
/// gives: the case packs it or not)
pub fn with_notebook(app: App) -> *mut GtkWidget {
    // SAFETY: GTK started; app a live AppData
    unsafe {
        (*app).notebook.set_ptr(g::gtk_notebook_new());
        (*app).notebook.ptr()
    }
}

/// app.notebook: a new preview notebook, held by the case (the Slot is weak)
pub fn new_notebook(app: App) -> gtk4::Notebook {
    let nb = gtk4::Notebook::new();
    app.notebook.set(Some(nb.upcast_ref()));
    nb
}

/// The preview notebook of the application
#[track_caller]
pub fn notebook(app: App) -> gtk4::Notebook {
    crate::support::gui::to(app.notebook.get().expect("app.notebook"))
}

/// The preview panel (app.viewer_box, app.notebook), held by the case: the
/// notebook in its box
pub fn viewer_box(app: App) -> gtk4::Box {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    app.viewer_box.set(Some(bx.upcast_ref()));
    let nb = new_notebook(app);
    nb.set_vexpand(true);
    bx.append(&nb);
    bx
}

/// A page of nb showing a label, its tab named title
pub fn label_page(nb: &gtk4::Notebook, text: &str, title: &str) -> gtk4::Label {
    let page = gtk4::Label::new(Some(text));
    nb.append_page(&page, Some(&gtk4::Label::new(Some(title))));
    page
}

/// A new window as app.window, not shown
pub fn new_window(app: App) -> gtk4::Window {
    let win = gtk4::Window::new();
    app.window.set(Some(&win));
    win
}

/// The editor area: app->editor_paned (horizontal) whose end child is
/// app->editor_box (vertical), holding app->editor_notebook (floating, as
/// GTK gives them)
pub fn with_editor_area(app: App) {
    // SAFETY: GTK started; app a live AppData
    unsafe {
        (*app).editor_paned.set_ptr(g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL));
        (*app).editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        (*app).editor_notebook.set_ptr(g::gtk_notebook_new());
        g::gtk_box_append((*app).editor_box.ptr().cast(), (*app).editor_notebook.ptr());
        g::gtk_paned_set_end_child((*app).editor_paned.ptr().cast(), (*app).editor_box.ptr());
    }
}

/// A new text view as app.text_view, its buffer app.buffer: hold it until it
/// has a parent
pub fn text_view(app: App) -> gtk4::TextView {
    let view = gtk4::TextView::new();
    app.text_view.set(Some(view.upcast_ref()));
    app.buffer.set(Some(&view.buffer()));
    view
}

/// The preview's text: app->text_view (floating), its buffer app->buffer
/// (not referenced: the view's), and app->viewer_box (vertical, floating,
/// empty)
pub fn with_viewer(app: App) {
    // SAFETY: GTK started; app a live AppData
    unsafe {
        (*app).text_view.set_ptr(g::gtk_text_view_new());
        (*app).buffer.set_ptr(g::gtk_text_view_get_buffer((*app).text_view.ptr().cast()));
        (*app).viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
    }
}

/// A new explorer tree as app->tree, holding one reference never dropped (a
/// Slot of AppData is weak)
pub fn new_tree(app: App) -> ExplorerTreeObj {
    let tree = keep(ExplorerTreeObj::new());
    app.tree.set(Some(tree.upcast_ref()));
    tree
}

/// The explorer: app->tree, its widget app->tree_view
pub fn with_tree(app: App) {
    let tree = new_tree(app);
    app.tree_view.set(Some(&tree.widget()));
}

/// The workspaces of an application without its window (app->base_dir set
/// first): an explorer, the expanded folders, the panels
/// workspace_save_current() reads (boxes; the terminal hidden), then
/// workspaces_init()
pub fn with_workspaces(app: App) {
    with_tree(app);
    keep(app.tree_view.get().unwrap());
    let vbox = || keep(gtk4::Box::new(gtk4::Orientation::Vertical, 0));
    app.left_vbox.set(Some(vbox().upcast_ref()));
    app.viewer_box.set(Some(vbox().upcast_ref()));
    let term = vbox();
    term.set_visible(false);
    app.term_scroll.set(Some(term.upcast_ref()));
    workspaces_init(app);
}

/// obj kept alive to the end of the suite (a Slot of AppData is weak: what
/// the case puts there must be held by someone)
pub fn keep<T: ObjectType>(obj: T) -> T {
    std::mem::forget(obj.clone());
    obj
}

/// A g_malloc'd copy of s (`g_strdup`), for a field of a struct of C
pub fn gstr(s: &str) -> *mut c_char {
    let c = cstr(s);
    // SAFETY: a C string
    unsafe { glib::ffi::g_strdup(c.as_ptr()) }
}

/// What run does while tick is called every ms milliseconds: for a call that
/// runs its own loop (a dialog)
pub fn while_ticking<R>(ms: u64, mut tick: impl FnMut() + 'static, run: impl FnOnce() -> R) -> R {
    let id = glib::timeout_add_local(Duration::from_millis(ms), move || {
        tick();
        glib::ControlFlow::Continue
    });
    let result = run();
    id.remove();
    result
}

/// The notice shown
pub fn notice(app: App) -> Option<String> {
    app_events::notice_get(app).0.map(|t| String::from_utf8(t).expect("UTF-8"))
}

/// The number of the notice shown
pub fn notice_serial(app: App) -> u32 {
    app_events::notice_get(app).2
}

/// No notice
pub fn notice_clear(app: App) {
    app_events::notice(app, None, false);
}

/// Spin the main loop for ms milliseconds
pub fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
