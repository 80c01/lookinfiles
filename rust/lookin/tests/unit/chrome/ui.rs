//! ui on an application of its own (a window with the explorer, the
//! preview notebook and the terminal box; no terminal, no editor): the pane
//! pair built (viewer and terminal, the viewer shrinking only beside, the
//! event), its orientation set again and toggled (the workspace's
//! orientation, the events), the idle that restores the shares, the focus
//! cycle (explorer, preview, back; a hidden explorer skipped), keys
//! (Ctrl+Shift+L toggles, an unknown key not taken, Ctrl+Q quits only a
//! running loop and confirms first), close_shown_tab() with nothing to
//! close, ui_confirm_quit() without unsaved changes saving the session.
//! Needs a display: skipped without.

use lookin::core::app_types::App;
use crate::support::display::{self, no_display};
use crate::support::{setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::chrome::ui::*;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::support::dialog::app_dialog_window_overlay_new;
use lookin::widgets::dialog;
use gtk4::prelude::*;
use lookin::workspace::session_store::session_default_path;
use lookin::workspace::workspace::workspace_remove;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "ui",
    display: true,
    cases: &[("layout", layout), ("focus", focus), ("quit", quit), ("unsaved", unsaved)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static APP: Cell<Option<App>> = const { Cell::new(None) };
    static WIN: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static REBUILT: Cell<i32> = const { Cell::new(0) };
    static CHANGED: Cell<i32> = const { Cell::new(0) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let dir = tmp_dir("test_ui-XXXXXX");
    setenv("XDG_CONFIG_HOME", dir.join("config").to_str().unwrap());
    setenv("XDG_DATA_HOME", dir.join("data").to_str().unwrap());
    DIR.with(|d| *d.borrow_mut() = Some(dir));
}

fn fini() {
    if let Some(dir) = DIR.with(|d| d.borrow_mut().take()) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn on_rebuilt(a: App) {
    assert!(std::ptr::eq(a, APP.get().expect("the application")));
    REBUILT.set(REBUILT.get() + 1);
}

fn on_changed(a: App) {
    assert!(std::ptr::eq(a, APP.get().expect("the application")));
    CHANGED.set(CHANGED.get() + 1);
}

fn spin(ms: u64) {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

fn setup() -> App {
    let dir = DIR.with(|d| d.borrow().clone()).unwrap();
    let dir = crate::support::cstr(dir.to_str().unwrap());
    // SAFETY: a zeroed AppData (as g_new0) with the widgets ui uses; GTK
    // initialized
    unsafe {
        let app = crate::support::app::app_new();
        APP.set(Some(app));
        let a = app;
        a.base_dir.set(lookin::glib::cstr(dir.as_ptr()));
        a.num_workspaces.set(1);
        let ws = &a.workspaces[0];
        ws.files_vis.set(true);
        ws.preview_vis.set(true);
        ws.base_dir.set(lookin::glib::cstr(dir.as_ptr()));
        a.tree_view.set_ptr(g::gtk_entry_new());
        a.left_vbox.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_box_append(a.left_vbox.ptr().cast(), a.tree_view.ptr());
        a.text_view.set_ptr(g::gtk_text_view_new());
        a.buffer.set_ptr(gobject::g_object_ref(g::gtk_text_view_get_buffer(a.text_view.ptr().cast()).cast()).cast());
        a.notebook.set_ptr(g::gtk_notebook_new());
        g::gtk_notebook_append_page(a.notebook.ptr().cast(), a.text_view.ptr(), g::gtk_label_new(c"Preview".as_ptr()));
        a.viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_box_append(a.viewer_box.ptr().cast(), a.notebook.ptr());
        a.term_scroll.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_widget_set_visible(a.term_scroll.ptr(), 0);
        a.main_paned.set_ptr(g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL));
        g::gtk_paned_set_start_child(a.main_paned.ptr().cast(), a.left_vbox.ptr());
        g::gtk_paned_set_position(a.main_paned.ptr().cast(), 200);
        let win = display::window(app_dialog_window_overlay_new(a.main_paned.ptr()));
        WIN.set(win);
        g::gtk_window_set_default_size(win.cast(), 800, 500);
        a.window.set_ptr(win.cast());
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, Some(on_rebuilt));
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_changed));
        REBUILT.set(0);
        CHANGED.set(0);
        app
    }
}

fn teardown() {
    let app = APP.get().expect("the application");
    // SAFETY: the window and AppData of setup()
    unsafe {
        g::gtk_window_destroy(WIN.get().cast());
        app_events_free(app);
        gobject::g_object_unref((*app).buffer.ptr().cast());
    }
}

fn key(app: App, keyval: c_int, state: c_uint) -> bool {
    // SAFETY: the AppData of setup()
    unsafe { on_window_key_press(app, keyval as c_uint, state) != 0 }
}

fn layout() {
    if no_display() {
        return;
    }
    let app = setup();
    // SAFETY (the calls of the case): the AppData of setup() and its widgets
    unsafe {
        layout_build(app, g::GTK_ORIENTATION_HORIZONTAL);
        let rp = (*app).right_paned.ptr();
        assert!(gobject::g_type_check_instance_is_a(rp.cast(), g::gtk_paned_get_type()) != 0);
        assert!(g::gtk_paned_get_end_child((*app).main_paned.ptr().cast()) == rp);
        assert!(g::gtk_paned_get_start_child(rp.cast()) == (*app).viewer_box.ptr());
        assert!(g::gtk_paned_get_end_child(rp.cast()) == (*app).term_scroll.ptr());
        assert!(g::gtk_paned_get_resize_start_child(rp.cast()) == 0);
        assert!(g::gtk_paned_get_resize_end_child(rp.cast()) != 0);
        assert!(g::gtk_paned_get_shrink_start_child(rp.cast()) != 0); // beside: the viewer shrinks
        assert!(g::gtk_paned_get_shrink_end_child(rp.cast()) != 0);
        let (mut w, mut h) = (0, 0);
        g::gtk_widget_get_size_request((*app).term_scroll.ptr(), &mut w, &mut h);
        assert_eq!(w, 120);
        assert_eq!(h, 80);
        assert_eq!(REBUILT.get(), 1);
        // Built again: the same pair, stacked; the viewer no longer shrinks
        layout_build(app, g::GTK_ORIENTATION_VERTICAL);
        assert!((*app).right_paned.ptr() == rp);
        assert_eq!(g::gtk_orientable_get_orientation(rp.cast()), g::GTK_ORIENTATION_VERTICAL);
        assert!(g::gtk_paned_get_shrink_start_child(rp.cast()) == 0);
        assert_eq!(REBUILT.get(), 2);
        // Toggled: beside again, the workspace records it
        layout_toggle(app);
        assert_eq!(g::gtk_orientable_get_orientation(rp.cast()), g::GTK_ORIENTATION_HORIZONTAL);
        assert_eq!((*app).workspaces[0].right_orient.get(), g::GTK_ORIENTATION_HORIZONTAL);
        assert!(g::gtk_paned_get_shrink_start_child(rp.cast()) != 0);
        assert_eq!(CHANGED.get(), 1);
        assert_eq!(REBUILT.get(), 3);
        // Ctrl+Shift+L toggles too; a plain key is not the window's
        assert!(key(app, gdk::GDK_KEY_L, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK));
        assert_eq!((*app).workspaces[0].right_orient.get(), g::GTK_ORIENTATION_VERTICAL);
        assert_eq!(CHANGED.get(), 2);
        assert!(!key(app, gdk::GDK_KEY_a, 0));
        assert!(!key(app, gdk::GDK_KEY_L, gdk::GDK_SHIFT_MASK));
        assert!(!key(app, gdk::GDK_KEY_l, gdk::GDK_CONTROL_MASK));
        assert_eq!(CHANGED.get(), 2);
        // The idle restoring the shares: once
        assert!(layout_position_idle(app) == 0);
        assert_eq!(REBUILT.get(), 5);
    }
    teardown();
}

fn focus_of() -> *mut GtkWidget {
    // SAFETY: the window of setup()
    unsafe { g::gtk_window_get_focus(WIN.get().cast()) }
}

fn in_tree(app: App, f: *mut GtkWidget) -> bool {
    // SAFETY: the AppData of setup(); f NULL or a widget
    unsafe { f == (*app).tree_view.ptr() || (!f.is_null() && g::gtk_widget_is_ancestor(f, (*app).tree_view.ptr()) != 0) }
}

fn focus() {
    if no_display() {
        return;
    }
    let app = setup();
    // SAFETY (the calls of the case): the AppData of setup() and its widgets
    unsafe {
        layout_build(app, g::GTK_ORIENTATION_HORIZONTAL);
        spin(100);
        g::gtk_widget_grab_focus((*app).tree_view.ptr());
        focus_next_panel(app);
        spin(30);
        assert!(focus_of() == (*app).text_view.ptr());
        focus_next_panel(app); // two panels: back to the explorer
        spin(30);
        assert!(in_tree(app, focus_of()));
        focus_prev_panel(app);
        spin(30);
        assert!(focus_of() == (*app).text_view.ptr());
        // Alt+Left / Alt+Right: the same cycle
        assert!(key(app, gdk::GDK_KEY_Left, gdk::GDK_ALT_MASK));
        spin(30);
        assert!(in_tree(app, focus_of()));
        // The explorer hidden: only the preview
        g::gtk_widget_set_visible((*app).left_vbox.ptr(), 0);
        focus_adjacent_panel(1, app);
        spin(30);
        assert!(focus_of() == (*app).text_view.ptr());
        focus_adjacent_panel(-1, app);
        spin(30);
        assert!(focus_of() == (*app).text_view.ptr());
        // Nothing to close
        close_shown_tab(app);
        assert_eq!(g::gtk_notebook_get_n_pages((*app).notebook.ptr().cast()), 1);
    }
    teardown();
}

fn quit() {
    if no_display() {
        return;
    }
    let app = setup();
    // SAFETY (the calls of the case): the AppData of setup(), its loop
    unsafe {
        layout_build(app, g::GTK_ORIENTATION_HORIZONTAL);
        let session = session_default_path().into_string().unwrap();
        let session = Path::new(&session);
        let _ = std::fs::remove_file(session);
        // No unsaved change: confirmed, the session saved
        assert!(ui_confirm_quit(app) != 0);
        assert!(session.exists());
        // Ctrl+Q: taken; a loop that does not run is left alone
        (*app).main_loop.set(gffi::g_main_loop_new(null_mut(), 0).cast());
        let _ = std::fs::remove_file(session);
        assert!(key(app, gdk::GDK_KEY_q, gdk::GDK_CONTROL_MASK));
        assert!(session.exists()); // confirmed first
        assert!(gffi::g_main_loop_is_running((*app).main_loop.get().cast()) == 0);
        // A running loop: left
        glib::idle_add_local_once(move || ui_quit(app));
        gffi::g_main_loop_run((*app).main_loop.get().cast()); // returns once ui_quit() leaves it
        assert!(gffi::g_main_loop_is_running((*app).main_loop.get().cast()) == 0);
        gffi::g_main_loop_unref((*app).main_loop.get().cast());
        (*app).main_loop.set(null_mut());
        ui_quit(app); // no loop: nothing
    }
    teardown();
}

/// Run f with every question answered Cancel: its result and how many there were
fn cancelling<R>(app: App, f: impl FnOnce() -> R) -> (R, i32) {
    let window: gtk4::Window = app.window.get().and_downcast().expect("the window");
    let asked = std::rc::Rc::new(Cell::new(0));
    let count = asked.clone();
    let answer = glib::timeout_add_local(std::time::Duration::from_millis(5), move || {
        if dialog::is_open(&window) {
            count.set(count.get() + 1);
            dialog::dismiss_top(&window);
        }
        glib::ControlFlow::Continue
    });
    let r = f();
    answer.remove();
    (r, asked.get())
}

/// Unsaved changes are asked about in the workspace shown (its tabs are in
/// AppData.editors) as in the others (parked in their own list)
fn unsaved() {
    if no_display() {
        return;
    }
    let app = setup();
    layout_build(app, g::GTK_ORIENTATION_HORIZONTAL);
    app.num_workspaces.set(2);
    let buffer = gtk4::TextBuffer::new(None);
    let tab = crate::support::editor::tab_new(app, Some("/nowhere/a.txt"));
    tab.name.set(Some(b"a.txt"));
    tab.buffer.set(Some(&buffer));
    app.editors.borrow_mut().push(tab.clone());
    assert_eq!(app.workspace_tabs(0).len(), 1);
    assert!(app.workspace_tabs(1).is_empty());

    // Saved: no question
    buffer.set_modified(false);
    assert_eq!(cancelling(app, || ui_confirm_quit(app) != 0), (true, 0));
    // Modified, in the workspace shown: Cancel keeps the application and the workspace
    buffer.set_modified(true);
    assert_eq!(cancelling(app, || ui_confirm_quit(app) != 0), (false, 1));
    assert_eq!(cancelling(app, || workspace_remove(app, 0)).1, 1);
    assert_eq!(app.num_workspaces.get(), 2);
    // The same in a workspace not shown
    app.editors.borrow_mut().clear();
    app.workspaces[1].editors.borrow_mut().push(tab.clone());
    assert_eq!(app.workspace_tabs(1).len(), 1);
    assert_eq!(cancelling(app, || ui_confirm_quit(app) != 0), (false, 1));
    assert_eq!(cancelling(app, || workspace_remove(app, 1)).1, 1);
    assert_eq!(app.num_workspaces.get(), 2);

    app.workspaces[1].editors.borrow_mut().clear();
    app.num_workspaces.set(1);
    teardown();
}
