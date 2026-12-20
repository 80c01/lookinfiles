//! For the suites of feature modules that need an AppData: a new one (every
//! field NULL, 0 or FALSE, as the C tests' g_new0), the widgets the cases
//! give it (with_notebook(), with_viewer()...), GLib strings put in its
//! fields, the notice shown, the main loop spun for a while.

use super::{borrowed, cstr, iterate};
use lookin::core::app_events::{app_notice, app_notice_get};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::glib::object::ObjectType;
use lookin::core::app_types::AppData;
use lookin::explorer::explorer_tree::{explorer_tree_get_widget, explorer_tree_new};
use lookin::workspace::workspace::workspaces_init;
use std::ffi::c_char;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

/// A new AppData (`AppData::new()`: as `g_new0(AppData, 1)`), never freed,
/// as the raw pointer the modules still take
pub fn app_new() -> *mut AppData {
    AppData::new_raw()
}

/// app->notebook: a new preview notebook (floating, as gtk_notebook_new()
/// gives: the case packs it or not)
pub fn with_notebook(app: *mut AppData) -> *mut GtkWidget {
    // SAFETY: GTK started; app a live AppData
    unsafe {
        (*app).notebook = g::gtk_notebook_new();
        (*app).notebook
    }
}

/// The editor area: app->editor_paned (horizontal) whose end child is
/// app->editor_box (vertical), holding app->editor_notebook (floating, as
/// GTK gives them)
pub fn with_editor_area(app: *mut AppData) {
    // SAFETY: GTK started; app a live AppData
    unsafe {
        (*app).editor_paned = g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL);
        (*app).editor_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        (*app).editor_notebook = g::gtk_notebook_new();
        g::gtk_box_append((*app).editor_box.cast(), (*app).editor_notebook);
        g::gtk_paned_set_end_child((*app).editor_paned.cast(), (*app).editor_box);
    }
}

/// The preview's text: app->text_view (floating), its buffer app->buffer
/// (not referenced: the view's), and app->viewer_box (vertical, floating,
/// empty)
pub fn with_viewer(app: *mut AppData) {
    // SAFETY: GTK started; app a live AppData
    unsafe {
        (*app).text_view = g::gtk_text_view_new();
        (*app).buffer = g::gtk_text_view_get_buffer((*app).text_view.cast());
        (*app).viewer_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
    }
}

/// The explorer: app->tree, its widget app->tree_view (floating)
pub fn with_tree(app: *mut AppData) {
    // SAFETY: GTK started; app a live AppData
    unsafe {
        (*app).tree = explorer_tree_new();
        (*app).tree_view = explorer_tree_get_widget((*app).tree).cast();
    }
}

/// A new vertical box, its floating reference sunk (kept by the AppData)
fn sunk_box() -> *mut GtkWidget {
    // SAFETY: GTK started
    unsafe { gobject::g_object_ref_sink(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0).cast()).cast() }
}

/// The workspaces of an application without its window (app->base_dir set
/// first): an explorer (its widget sunk), the expanded folders, the panels
/// workspace_save_current() reads (sunk boxes; the terminal hidden), then
/// workspaces_init()
pub fn with_workspaces(app: *mut AppData) {
    // SAFETY: GTK started; app a live AppData
    unsafe {
        let tree = explorer_tree_new();
        (*app).tree = tree;
        (*app).tree_view = explorer_tree_get_widget(tree).cast();
        gobject::g_object_ref_sink((*app).tree_view.cast());
        (*app).expanded_paths = glib::ffi::g_hash_table_new_full(Some(glib::ffi::g_str_hash), Some(glib::ffi::g_str_equal),
                                                                 Some(glib::ffi::g_free), None);
        (*app).left_vbox = sunk_box();
        (*app).viewer_box = sunk_box();
        (*app).term_scroll = sunk_box();
        g::gtk_widget_set_visible((*app).term_scroll, 0);
        workspaces_init(app);
    }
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

/// Replace a string field (NULL or g_malloc'd) by a copy of value
pub fn set_str(field: &mut *mut c_char, value: Option<&str>) {
    // SAFETY: the field holds NULL or a g_malloc'd string
    unsafe { glib::ffi::g_free((*field).cast()) };
    *field = value.map_or(null_mut(), gstr);
}

/// The notice shown (`app_notice_get(app, NULL, NULL)`)
pub fn notice(app: *mut AppData) -> Option<String> {
    // SAFETY: a live AppData; the notice is kept by app_events
    unsafe { borrowed(app_notice_get(app, null_mut(), null_mut())).map(str::to_string) }
}

/// No notice (`app_notice(app, NULL, FALSE)`)
pub fn notice_clear(app: *mut AppData) {
    // SAFETY: a live AppData
    unsafe { app_notice(app, null(), 0) };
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
