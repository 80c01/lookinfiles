//! For the suites of feature modules that need an AppData: a new one (every
//! field empty, 0 or false), the widgets the cases give it (new_notebook(),
//! text_view()...), the notice shown, the main loop spun for a while.

use super::iterate;
use gtk4::glib::object::{Cast, ObjectType};
use gtk4::prelude::{BoxExt, TextViewExt, WidgetExt};
use lookin::core::app_events;
use lookin::core::app_types::App;
use lookin::core::app_types::AppData;
use lookin::explorer::explorer_tree::ExplorerTreeObj;
use lookin::workspace::workspace::workspaces_init;
use std::time::{Duration, Instant};

/// A new AppData (`AppData::new()`: as `g_new0(AppData, 1)`), never freed,
/// as the App the modules take
pub fn app_new() -> App {
    AppData::new()
}

/// app.frame.notebook: a new preview notebook, held by the case (the Slot is weak)
pub fn new_notebook(app: App) -> gtk4::Notebook {
    let nb = gtk4::Notebook::new();
    app.frame.notebook.set(Some(&nb));
    nb
}

/// The preview notebook of the application
#[track_caller]
pub fn notebook(app: App) -> gtk4::Notebook {
    crate::support::gui::to(app.frame.notebook.get().expect("app.notebook"))
}

/// The preview panel (app.preview.panel, app.frame.notebook), held by the case: the
/// notebook in its box
pub fn viewer_box(app: App) -> gtk4::Box {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    app.preview.panel.set(Some(bx.upcast_ref()));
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

/// A new window as app.frame.window, not shown
pub fn new_window(app: App) -> gtk4::Window {
    let win = gtk4::Window::new();
    app.frame.window.set(Some(&win));
    win
}

/// A new text view as app.preview.text_view, its buffer app.preview.buffer: hold it until it
/// has a parent
pub fn text_view(app: App) -> gtk4::TextView {
    let view = gtk4::TextView::new();
    app.preview.text_view.set(Some(&view));
    app.preview.buffer.set(Some(&view.buffer()));
    view
}

/// A new explorer tree as app.explorer.tree, holding one reference never dropped (a
/// Slot of AppData is weak)
pub fn new_tree(app: App) -> ExplorerTreeObj {
    let tree = keep(ExplorerTreeObj::new());
    app.explorer.tree.set(Some(tree.upcast_ref()));
    tree
}

/// The explorer: app.explorer.tree, its widget app.explorer.tree_view
pub fn with_tree(app: App) {
    let tree = new_tree(app);
    app.explorer.tree_view.set(Some(&tree.widget()));
}

/// The workspaces of an application without its window (app.explorer.base_dir set
/// first): an explorer, the expanded folders, the panels
/// workspace_save_current() reads (boxes; the terminal hidden), then
/// workspaces_init()
pub fn with_workspaces(app: App) {
    with_tree(app);
    keep(app.explorer.tree_view.get().unwrap());
    let vbox = || keep(gtk4::Box::new(gtk4::Orientation::Vertical, 0));
    app.explorer.panel.set(Some(vbox().upcast_ref()));
    app.preview.panel.set(Some(vbox().upcast_ref()));
    let term = vbox();
    term.set_visible(false);
    app.frame.terminal.set(Some(term.upcast_ref()));
    workspaces_init(app);
}

/// obj kept alive to the end of the suite (a Slot of AppData is weak: what
/// the case puts there must be held by someone)
pub fn keep<T: ObjectType>(obj: T) -> T {
    std::mem::forget(obj.clone());
    obj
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
