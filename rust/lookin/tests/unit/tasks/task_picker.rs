//! task_picker: the dialog (title, field, rows, note), the task chosen
//! selected first, the filter (label and command, case ignored), the keys
//! of the field (arrows, pages, their ends, Escape), Enter and a row
//! activated running the task (a copy, with the project), Cancel; not shown
//! without a window nor over another dialog. Needs a display: skipped
//! without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, Suite};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_types::AppData;
use lookin::glib::GPtrArray;
use lookin::tasks::task_def::{task_def_free, task_def_new, TaskDef};
use lookin::tasks::task_picker::task_picker_show;
use lookin::theme::palette::{palette_color, PAL_FG_SUBTLE};
use lookin::widgets::dialog::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "task_picker",
    display: true,
    cases: &[("show", show)],
    init: Some(init),
    ..Suite::BASE
};

/// APP_RESPONSE_CANCEL (dialog.h)
const APP_RESPONSE_CANCEL: c_int = -6;

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn calls() -> String {
    CALLS.with(|c| c.borrow().clone())
}

unsafe extern "C" fn on_run(app: *mut AppData, def: *const TaskDef, project: *const c_char) {
    // SAFETY: a live task, a C string
    let (label, dir, project) = unsafe { (borrowed((*def).label), borrowed((*def).dir), borrowed(project)) };
    let s = format!("[run {} {} {} {}]", !app.is_null() as i32, label.unwrap(), dir.unwrap(), project.unwrap());
    CALLS.with(|c| c.borrow_mut().push_str(&s));
}

fn spin(ms: u64) {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

fn is_a(w: *mut GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: a live widget
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn find(w: *mut GtkWidget, t: glib::ffi::GType) -> *mut GtkWidget {
    if is_a(w, t) {
        return w;
    }
    // SAFETY: the children of a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let found = find(c, t);
            if !found.is_null() {
                return found;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn has_label(w: *mut GtkWidget, text: &str) -> bool {
    // SAFETY: a live widget and its children
    unsafe {
        if is_a(w, g::gtk_label_get_type()) && borrowed(g::gtk_label_get_label(w.cast())) == Some(text) {
            return true;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            if has_label(c, text) {
                return true;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    false
}

fn key(w: *mut GtkWidget, keyval: c_int) -> bool {
    let mut handled: glib::ffi::gboolean = 0;
    // SAFETY: the controllers of a live widget; key-pressed (guint, guint,
    // GdkModifierType) returns a gboolean
    unsafe {
        let list = g::gtk_widget_observe_controllers(w);
        let mut i = 0;
        while i < gio::g_list_model_get_n_items(list) && handled == 0 {
            let c = gio::g_list_model_get_item(list, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, 0 as c_uint, &mut handled);
            }
            gobject::g_object_unref(c.cast());
            i += 1;
        }
        gobject::g_object_unref(list.cast());
    }
    handled != 0
}

fn task(label: &str, detail: Option<&str>, dir: &str) -> *mut TaskDef {
    let (l, d) = (cstr(label), cstr(dir));
    let argv = [c"make".as_ptr(), l.as_ptr(), null()];
    // SAFETY: C strings, a NULL-ended vector
    unsafe {
        let def = task_def_new(l.as_ptr(), argv.as_ptr(), d.as_ptr());
        (*def).detail = detail.map_or(null_mut(), |s| glib::ffi::g_strdup(cstr(s).as_ptr()));
        def
    }
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
    tasks: *mut GPtrArray,
}

unsafe extern "C" fn free_task(p: glib::ffi::gpointer) {
    // SAFETY: a task of the array
    unsafe { task_def_free(p.cast()) };
}

fn world_new() -> World {
    CALLS.with(|c| c.borrow_mut().clear());
    // SAFETY: GTK initialized; a zeroed AppData (as memset)
    unsafe {
        let app = glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        let win = g::gtk_window_new();
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(g::gtk_label_new(c"x".as_ptr())));
        g::gtk_window_present(win.cast());
        (*app).window = win.cast();
        let tasks = glib::ffi::g_ptr_array_new_with_free_func(Some(free_task));
        glib::ffi::g_ptr_array_add(tasks, task("make", None, "/p/proj").cast());
        glib::ffi::g_ptr_array_add(tasks, task("make test", None, "/p/proj/sub").cast());
        glib::ffi::g_ptr_array_add(tasks, task("Fast <b>", Some("./run --fast"), "/p/proj").cast());
        for i in 0..20 {
            glib::ffi::g_ptr_array_add(tasks, task(&format!("target{i:02}"), None, "/p/proj").cast());
        }
        spin(50);
        World { app, win, tasks: tasks.cast() }
    }
}

fn world_free(w: &World) {
    // SAFETY: the world's window and tasks, not used after
    unsafe {
        g::gtk_window_destroy(w.win.cast());
        spin(30);
        glib::ffi::g_ptr_array_unref(w.tasks.cast());
        glib::ffi::g_free(w.app.cast());
    }
}

fn selection_of(win: *mut GtkWidget) -> *mut g::GtkSingleSelection {
    // SAFETY: the list view of a live window
    unsafe { g::gtk_list_view_get_model(find(win, g::gtk_list_view_get_type()).cast()).cast() }
}

fn n_items(sel: *mut g::GtkSingleSelection) -> c_uint {
    // SAFETY: a live selection model
    unsafe { gio::g_list_model_get_n_items(sel.cast()) }
}

fn selected(sel: *mut g::GtkSingleSelection) -> c_uint {
    // SAFETY: a live selection model
    unsafe { g::gtk_single_selection_get_selected(sel) }
}

fn picker(w: &World, project: &str, chosen: *const TaskDef) {
    let p = cstr(project);
    // SAFETY: the world's AppData, a C string, the world's tasks, NULL or a task
    unsafe { task_picker_show(w.app, p.as_ptr(), w.tasks, chosen, Some(on_run)) };
}

fn is_open(w: &World) -> bool {
    // SAFETY: the world's window
    unsafe { app_dialog_is_open(w.win.cast()) != 0 }
}

fn filter(entry: *mut GtkWidget, text: &str) {
    let t = cstr(text);
    // SAFETY: the dialog's search entry
    unsafe {
        g::gtk_editable_set_text(entry.cast(), t.as_ptr());
        gobject::g_signal_emit_by_name(entry.cast(), c"search-changed".as_ptr());
    }
}

fn emit(w: *mut GtkWidget, signal: &std::ffi::CStr) {
    // SAFETY: a widget with that signal, no argument
    unsafe { gobject::g_signal_emit_by_name(w.cast(), signal.as_ptr()) };
}

fn show() {
    if no_display() {
        return;
    }
    let w = world_new();
    let chosen = task("Fast <b>", Some("./run --fast"), "/p/proj");
    picker(&w, "/p/proj", chosen);
    spin(50);
    assert!(is_open(&w));
    let d = find(w.win, app_dialog_get_type());
    assert!(has_label(d, "Run a Task of proj"));
    assert!(has_label(d, "In /p/proj"));
    assert!(has_label(d, "_Run"));
    assert!(has_label(d, "_Cancel"));
    // SAFETY: a GTK type
    let entry = find(d, unsafe { g::gtk_search_entry_get_type() });
    // SAFETY: the dialog's search entry
    assert_eq!(unsafe { borrowed(g::gtk_search_entry_get_placeholder_text(entry.cast())) }, Some("Filter the tasks"));
    let sel = selection_of(d);
    assert_eq!(n_items(sel), 23);
    assert_eq!(selected(sel), 2); // the one chosen
    // The rows: label in bold, the command, else the folder when not the project's
    spin(100);
    let rows = [("make", ""), ("make test", "/p/proj/sub"), ("Fast &lt;b&gt;", "./run --fast")];
    // SAFETY: the colour is a static string
    let subtle = unsafe { borrowed(palette_color(PAL_FG_SUBTLE as c_int)) }.unwrap();
    for (label, detail) in rows {
        let want = format!("<b>{label}</b>  <span foreground=\"{subtle}\">{detail}</span>");
        assert!(has_label(d, &want));
    }
    // A second picker over it: not shown
    picker(&w, "/p/proj", null());
    // Keys
    assert!(key(entry, gdk::GDK_KEY_Down));
    assert_eq!(selected(sel), 3);
    assert!(key(entry, gdk::GDK_KEY_KP_Up));
    assert!(key(entry, gdk::GDK_KEY_Up));
    assert_eq!(selected(sel), 1);
    assert!(key(entry, gdk::GDK_KEY_Page_Up));
    assert_eq!(selected(sel), 0);
    assert!(key(entry, gdk::GDK_KEY_Page_Down));
    assert!(key(entry, gdk::GDK_KEY_KP_Page_Down));
    assert_eq!(selected(sel), 20);
    assert!(key(entry, gdk::GDK_KEY_KP_Page_Down));
    assert_eq!(selected(sel), 22);
    assert!(key(entry, gdk::GDK_KEY_KP_Down));
    assert_eq!(selected(sel), 22);
    assert!(!key(entry, gdk::GDK_KEY_a));
    // The filter: label or command, case ignored
    filter(entry, "TEST");
    assert_eq!(n_items(sel), 1);
    filter(entry, "--FAST");
    assert_eq!(n_items(sel), 1);
    assert_eq!(selected(sel), 0);
    // A new filter selects its first row (not the one selected before)
    filter(entry, "a");
    assert_eq!(n_items(sel), 23);
    assert_eq!(selected(sel), 0);
    filter(entry, "zz");
    assert_eq!(n_items(sel), 0);
    assert!(key(entry, gdk::GDK_KEY_Down)); // nothing to move
    emit(entry, c"activate"); // nothing to run
    assert!(is_open(&w));
    filter(entry, "make");
    assert_eq!(n_items(sel), 2);
    key(entry, gdk::GDK_KEY_Down);
    assert_eq!(calls(), "");
    emit(entry, c"activate");
    assert_eq!(calls(), "[run 1 make test /p/proj/sub /p/proj]");
    spin(50);
    assert!(!is_open(&w));
    // SAFETY: the task of the case, not used after
    unsafe { task_def_free(chosen) };

    // A row activated; nothing chosen: the first selected
    CALLS.with(|c| c.borrow_mut().clear());
    picker(&w, "/p/proj", null());
    let d = find(w.win, app_dialog_get_type());
    assert_eq!(selected(selection_of(d)), 0);
    // SAFETY: the dialog's list view; activate (guint)
    unsafe { gobject::g_signal_emit_by_name(find(d, g::gtk_list_view_get_type()).cast(), c"activate".as_ptr(), 4 as c_uint) };
    assert_eq!(calls(), "[run 1 target01 /p/proj /p/proj]");
    spin(50);

    // The Run button; Escape; Cancel
    CALLS.with(|c| c.borrow_mut().clear());
    picker(&w, "/p/other/proj", null());
    let d = find(w.win, app_dialog_get_type());
    assert!(has_label(d, "In /p/other/proj"));
    // SAFETY: the dialog
    emit(unsafe { app_dialog_get_widget_for_response(d.cast(), 1) }, c"clicked");
    assert_eq!(calls(), "[run 1 make /p/proj /p/other/proj]");
    spin(50);
    picker(&w, "/p/proj", null());
    let d = find(w.win, app_dialog_get_type());
    // SAFETY: a GTK type
    assert!(key(find(d, unsafe { g::gtk_search_entry_get_type() }), gdk::GDK_KEY_Escape));
    spin(50);
    assert!(!is_open(&w));
    picker(&w, "/p/proj", null());
    let d = find(w.win, app_dialog_get_type());
    // SAFETY: the dialog
    emit(unsafe { app_dialog_get_widget_for_response(d.cast(), APP_RESPONSE_CANCEL) }, c"clicked");
    spin(50);
    assert!(!is_open(&w));
    assert_eq!(calls(), "[run 1 make /p/proj /p/other/proj]");

    // No window: nothing
    // SAFETY: the world's AppData
    unsafe { (*w.app).window = null_mut() };
    picker(&w, "/p/proj", null());
    assert!(!is_open(&w));
    world_free(&w);
}
