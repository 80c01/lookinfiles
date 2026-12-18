//! disk_usage_list: the column view in its scrolled window (columns,
//! sorted by size, the largest first); a folder's rows (folders, files,
//! the other files summed up, the row to select), their cells (an
//! unreadable folder, a file's empty count, the shares); a row activated (a
//! folder with its node, a file, not the other files); the keys
//! (Backspace, Alt+Up, Left up; Right into a folder only); the context menu
//! (its items, reveal, copy, exclude); the progress of a scan (the folders
//! done so far and the root's files, nothing new kept as it is, the row
//! selected kept); the list cleared; calls on NULL and on another widget.
//! Needs a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, owned, setenv, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_events::app_notice_get;
use lookin::core::app_types::AppData;
use lookin::core::disk_scan::{DiskFile, DiskNode, DiskScanSnapshot};
use lookin::diskuse::disk_usage_list::*;
use lookin::editor::editor_defs::{EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "disk_usage_list",
    display: true,
    cases: &[("rows", rows), ("menu", menu_case), ("progress", progress)],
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

fn clear_calls() {
    CALLS.with(|c| c.borrow_mut().clear());
}

fn push(s: &str) {
    CALLS.with(|c| c.borrow_mut().push_str(s));
}

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a C string living while the case reads it
    unsafe { borrowed(p) }
}

unsafe extern "C" fn on_activate(_data: *mut c_void, folder: *mut DiskNode, path: *const c_char) {
    // SAFETY: NULL or the folder's node
    let name = if folder.is_null() { "-" } else { text(unsafe { (*folder).name }).unwrap() };
    push(&format!("[activate {name} {}]", text(path).unwrap()));
}

unsafe extern "C" fn on_up(_data: *mut c_void) {
    push("[up]");
}

unsafe extern "C" fn on_reveal(_data: *mut c_void, path: *const c_char) {
    push(&format!("[reveal {}]", text(path).unwrap()));
}

unsafe extern "C" fn on_exclude(_data: *mut c_void, path: *const c_char) {
    push(&format!("[exclude {}]", text(path).unwrap()));
}

unsafe extern "C" fn on_selected(_data: *mut c_void, name: *const c_char) {
    push(&format!("[selected {}]", text(name).unwrap_or("(null)")));
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        // SAFETY: GTK initialized
        if unsafe { gffi::g_main_context_iteration(null_mut(), 0) } == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn is_a(w: *mut c_void, t: glib::ffi::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn last_controller(w: *mut GtkWidget, t: glib::ffi::GType, button: c_int) -> *mut c_void {
    let mut found = null_mut();
    // SAFETY: the widget's controllers (kept by it)
    unsafe {
        let list = g::gtk_widget_observe_controllers(w);
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i);
            if is_a(c.cast(), t) && (button < 0 || g::gtk_gesture_single_get_button(c.cast()) as c_int == button) {
                found = c.cast();
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
    }
    found
}

/// A key through the view's key controllers in order (the focus route's,
/// then the list's), as the capture phase goes
fn key(view: *mut GtkWidget, keyval: c_int, mods: c_uint) -> bool {
    let mut handled: gffi::gboolean = 0;
    // SAFETY: the view's controllers (kept by it); key-pressed (guint,
    // guint, GdkModifierType) returns a gboolean
    unsafe {
        let list = g::gtk_widget_observe_controllers(view);
        let mut i = 0;
        while i < gio::g_list_model_get_n_items(list) && handled == 0 {
            let c = gio::g_list_model_get_item(list, i);
            if is_a(c.cast(), g::gtk_event_controller_key_get_type()) {
                gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, mods, &mut handled as *mut gffi::gboolean);
            }
            gobject::g_object_unref(c.cast());
            i += 1;
        }
        gobject::g_object_unref(list.cast());
    }
    handled != 0
}

fn model_of(view: *mut GtkWidget) -> *mut gio::GListModel {
    // SAFETY: a column view
    unsafe { g::gtk_column_view_get_model(view.cast()).cast() }
}

fn n_items(view: *mut GtkWidget) -> c_uint {
    // SAFETY: the view's model
    unsafe { gio::g_list_model_get_n_items(model_of(view)) }
}

fn children(w: *mut GtkWidget) -> Vec<*mut GtkWidget> {
    let mut out = Vec::new();
    // SAFETY: the children of a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            out.push(c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    out
}

fn label_text(w: *mut GtkWidget) -> &'static str {
    // SAFETY: a live label
    text(unsafe { g::gtk_label_get_text(w.cast()) }).unwrap()
}

fn in_list(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { !g::gtk_widget_get_ancestor(w, g::gtk_list_view_get_type()).is_null() }
}

/// The labels of the rows shown, "|" between
fn labels_rec(w: *mut GtkWidget, out: &mut String) {
    // SAFETY: GTK types
    if is_a(w.cast(), unsafe { g::gtk_label_get_type() }) && in_list(w) {
        out.push_str(&format!("{}|", label_text(w)));
    }
    // SAFETY: GTK types
    if is_a(w.cast(), unsafe { g::gtk_popover_get_type() }) {
        return;
    }
    for c in children(w) {
        labels_rec(c, out);
    }
}

fn cells(view: *mut GtkWidget) -> String {
    // SAFETY: a widget of a window
    drop(unsafe { display::render(view) });
    let mut out = String::new();
    labels_rec(view, &mut out);
    out
}

/// The label of a cell holding t
fn cell_label(w: *mut GtkWidget, t: &str) -> *mut GtkWidget {
    // SAFETY: GTK types
    if is_a(w.cast(), unsafe { g::gtk_label_get_type() }) && label_text(w) == t && in_list(w) {
        return w;
    }
    for c in children(w) {
        let found = cell_label(c, t);
        if !found.is_null() {
            return found;
        }
    }
    null_mut()
}

fn selected_name(list: *mut GtkWidget) -> Option<String> {
    // SAFETY: NULL or a list; the name owned
    unsafe { owned(disk_usage_list_selected_name(list)) }
}

fn position_of(view: *mut GtkWidget, name: &str) -> c_uint {
    let m = model_of(view);
    // SAFETY: the view's model and its list
    unsafe {
        for i in 0..gio::g_list_model_get_n_items(m) {
            g::gtk_single_selection_set_selected(m.cast(), i);
            if selected_name(g::gtk_widget_get_parent(view)).as_deref() == Some(name) {
                return i;
            }
        }
    }
    unreachable!();
}

fn dup(s: &str) -> *mut c_char {
    let c = cstr(s);
    // SAFETY: a C string
    unsafe { gffi::g_strdup(c.as_ptr()) }
}

fn file_add(n: *mut DiskNode, name: &str, size: u64) {
    // SAFETY: a node of the test; an array of DiskFile
    unsafe {
        if (*n).files.is_null() {
            (*n).files = gffi::g_array_new(0, 1, std::mem::size_of::<DiskFile>() as c_uint).cast();
        }
        let f = DiskFile { name: dup(name), size, disk: size, mtime: 1700000000 };
        gffi::g_array_append_vals((*n).files.cast(), (&f as *const DiskFile).cast(), 1);
        (*n).files_count += 1;
        (*n).files_size += size;
    }
}

fn dir_new(parent: *mut DiskNode, name: &str, size: u64) -> *mut DiskNode {
    // SAFETY: a zeroed node (as g_new0); NULL or the parent node
    unsafe {
        let n = gffi::g_malloc0(std::mem::size_of::<DiskNode>()) as *mut DiskNode;
        (*n).name = dup(name);
        (*n).parent = parent;
        (*n).size = size;
        if !parent.is_null() {
            if (*parent).children.is_null() {
                (*parent).children = gffi::g_ptr_array_new().cast();
            }
            gffi::g_ptr_array_add((*parent).children.cast(), n.cast());
        }
        n
    }
}

/// /r: a (300 bytes, 4 files), b (100, unreadable), f.c (200), 2 more
/// files (50 bytes)
fn tree_new() -> *mut DiskNode {
    let root = dir_new(null_mut(), "/r", 650);
    let a = dir_new(root, "a", 300);
    let b = dir_new(root, "b", 100);
    file_add(root, "f.c", 200);
    // SAFETY: nodes of the test
    unsafe {
        (*a).n_files = 4;
        (*b).unreadable = 1;
        (*root).files_count = 3;
        (*root).files_size = 250;
    }
    root
}

fn child(n: *mut DiskNode, i: usize) -> *mut DiskNode {
    // SAFETY: an index of the node's children
    unsafe { *(*(*n).children).pdata.add(i) as *mut DiskNode }
}

fn app_new() -> (*mut AppData, *mut GtkWidget) {
    // SAFETY: a zeroed AppData (as g_new0)
    unsafe {
        let app = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        let win = g::gtk_window_new();
        (*app).window = win.cast();
        g::gtk_window_set_default_size(win.cast(), 700, 400);
        (app, win)
    }
}

fn show_window(win: *mut GtkWidget, list: *mut GtkWidget) {
    // SAFETY: the window and its child
    unsafe {
        g::gtk_window_set_child(win.cast(), list);
        g::gtk_window_present(win.cast());
        let end = Instant::now() + Duration::from_secs(2);
        while g::gtk_widget_get_mapped(list) == 0 && Instant::now() < end {
            gffi::g_main_context_iteration(null_mut(), 0);
        }
    }
}

fn handlers(selected: bool, up_reveal: bool, exclude: bool) -> DiskUsageListHandlers {
    DiskUsageListHandlers {
        activate: Some(on_activate),
        up: if up_reveal { Some(on_up) } else { None },
        reveal: if up_reveal { Some(on_reveal) } else { None },
        exclude: if exclude { Some(on_exclude) } else { None },
        selected: if selected { Some(on_selected) } else { None },
        data: null_mut(),
    }
}

fn show_node(list: *mut GtkWidget, node: *mut DiskNode, select: Option<&str>) {
    let s = select.map(cstr);
    // SAFETY: NULL or a list, a node, NULL or a C string
    unsafe { disk_usage_list_show_node(list, node, s.as_ref().map_or(null(), |s| s.as_ptr())) };
}

fn select(list: *mut GtkWidget, name: Option<&str>) {
    let s = name.map(cstr);
    // SAFETY: NULL or a list, NULL or a C string
    unsafe { disk_usage_list_select(list, s.as_ref().map_or(null(), |s| s.as_ptr())) };
}

fn show_progress(list: *mut GtkWidget, snap: Option<&DiskScanSnapshot>) {
    // SAFETY: a list, a C string, NULL or a snapshot
    unsafe { disk_usage_list_show_progress(list, c"/r".as_ptr(), snap.map_or(null(), |s| s as *const DiskScanSnapshot)) };
}

fn has_class(w: *mut GtkWidget, c: &std::ffi::CStr) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_css_class(w, c.as_ptr()) != 0 }
}

fn activate(view: *mut GtkWidget, pos: c_uint) {
    // SAFETY: a column view; activate takes a guint
    unsafe { gobject::g_signal_emit_by_name(view.cast(), c"activate".as_ptr(), pos) };
}

fn rows() {
    if no_display() {
        return;
    }
    clear_calls();
    let (app, win) = app_new();
    let h = handlers(true, true, true);
    // SAFETY: the AppData, the handlers (copied)
    let list = unsafe { disk_usage_list_new(app, &h) };
    show_window(win, list);
    // SAFETY: GTK types
    assert!(is_a(list.cast(), unsafe { g::gtk_scrolled_window_get_type() }));
    // SAFETY: the list
    let view = unsafe { disk_usage_list_view(list) };
    // SAFETY: GTK types; the view and its columns
    unsafe {
        assert!(is_a(view.cast(), g::gtk_column_view_get_type()));
        assert_eq!(borrowed(g::gtk_widget_get_name(view)), Some("disk-usage-list"));
        assert!(has_class(view, c"data-table"));
        let cols = g::gtk_column_view_get_columns(view.cast());
        assert_eq!(gio::g_list_model_get_n_items(cols), 5);
        let titles = ["Name", "Share", "Size", "Files", "Last Change"];
        for (i, t) in titles.iter().enumerate() {
            let c = gio::g_list_model_get_item(cols, i as c_uint);
            assert_eq!(borrowed(g::gtk_column_view_column_get_title(c.cast())), Some(*t));
            gobject::g_object_unref(c.cast());
        }
    }
    assert!(selected_name(list).is_none());
    let root = tree_new();
    show_node(list, root, None);
    assert_eq!(n_items(view), 4);
    assert_eq!(selected_name(list).as_deref(), Some("a"));
    assert_eq!(calls(), "[selected a]");
    clear_calls();
    let shown = cells(view);
    // SAFETY: a date time, freed here; the text owned
    let date = unsafe {
        let dt = gffi::g_date_time_new_from_unix_local(1700000000);
        let d = owned(gffi::g_date_time_format(dt, c"%Y-%m-%d".as_ptr())).unwrap();
        gffi::g_date_time_unref(dt);
        d
    };
    let want = format!(
        "a|46.2%|300 bytes|4||f.c|30.8%|200 bytes||{date}|\
         b (unreadable)|15.4%|?|?||2 other files|7.7%|50 bytes|2||"
    );
    assert_eq!(shown, want);
    assert!(has_class(cell_label(view, "b (unreadable)"), c"cell-muted"));
    assert!(has_class(cell_label(view, "2 other files"), c"cell-muted"));
    assert!(!has_class(cell_label(view, "a"), c"cell-muted"));
    // SAFETY: a live label
    assert_eq!(unsafe { borrowed(g::gtk_widget_get_tooltip_text(cell_label(view, "f.c"))) }, Some("/r/f.c"));

    // The row to select, and select()
    show_node(list, root, Some("b"));
    assert_eq!(selected_name(list).as_deref(), Some("b"));
    select(list, Some("f.c"));
    assert_eq!(selected_name(list).as_deref(), Some("f.c"));
    select(list, None);
    assert_eq!(selected_name(list).as_deref(), Some("f.c"));
    select(list, Some("gone"));
    assert_eq!(selected_name(list).as_deref(), Some("a"));
    clear_calls();

    // Activated: a folder with its node, a file, not the other files
    let pos_a = position_of(view, "a");
    let pos_f = position_of(view, "f.c");
    let pos_other = position_of(view, "2 other files");
    clear_calls();
    activate(view, pos_a);
    activate(view, pos_f);
    activate(view, pos_other);
    assert_eq!(calls(), "[activate a /r/a][activate - /r/f.c]");
    clear_calls();

    // Keys
    assert!(key(view, gdk::GDK_KEY_BackSpace, 0));
    assert!(key(view, gdk::GDK_KEY_Up, gdk::GDK_ALT_MASK));
    assert!(key(view, gdk::GDK_KEY_Left, 0));
    assert!(!key(view, gdk::GDK_KEY_BackSpace, gdk::GDK_CONTROL_MASK));
    assert!(!key(view, gdk::GDK_KEY_F7, 0));
    assert_eq!(calls(), "[up][up][up]");
    position_of(view, "f.c");
    clear_calls();
    assert!(key(view, gdk::GDK_KEY_Right, 0)); // a file: nothing
    position_of(view, "a");
    assert!(key(view, gdk::GDK_KEY_Right, 0));
    assert_eq!(calls(), "[selected a][activate a /r/a]");
    clear_calls();
    // SAFETY: the AppData
    unsafe { (*app).default_editor_mode = EDITOR_MODE_VIM };
    assert!(key(view, gdk::GDK_KEY_h, 0));
    assert!(key(view, gdk::GDK_KEY_l, 0));
    assert_eq!(calls(), "[up][activate a /r/a]");
    clear_calls();
    // SAFETY: the AppData
    unsafe { (*app).default_editor_mode = EDITOR_MODE_NOTEPAD };

    // Cleared
    // SAFETY: the list
    unsafe { disk_usage_list_clear(list) };
    assert_eq!(n_items(view), 0);
    assert!(selected_name(list).is_none());
    assert_eq!(calls(), "[selected (null)]");

    // Calls on NULL and on another widget
    // SAFETY: NULL, a label released here, the window
    unsafe {
        show_node(null_mut(), root, None);
        disk_usage_list_clear(null_mut());
        select(null_mut(), Some("a"));
        assert!(disk_usage_list_view(null_mut()).is_null());
        assert!(selected_name(null_mut()).is_none());
        let label: *mut GtkWidget = gobject::g_object_ref_sink(g::gtk_label_new(c"x".as_ptr()).cast()).cast();
        show_node(label, root, None);
        disk_usage_list_show_progress(label, c"/r".as_ptr(), null());
        assert!(disk_usage_list_view(label).is_null());
        gobject::g_object_unref(label.cast());
        g::gtk_window_destroy(win.cast());
    }
    clear_calls();
}

/// The context menu of the row named name: its items' texts
fn menu(view: *mut GtkWidget, name: &str, items: &mut String) -> *mut GtkWidget {
    // SAFETY: a widget of a window
    drop(unsafe { display::render(view) });
    let l = cell_label(view, name);
    assert!(!l.is_null());
    // SAFETY: the cell's box and its gesture; pressed (gint, gdouble,
    // gdouble); the view's popover and its buttons
    unsafe {
        let bx = g::gtk_widget_get_parent(l);
        let c = last_controller(bx, g::gtk_gesture_click_get_type(), gdk::GDK_BUTTON_SECONDARY);
        gobject::g_signal_emit_by_name(c.cast(), c"pressed".as_ptr(), 1 as c_int, 5.0f64, 5.0f64);
        let mut pop = null_mut();
        for c in children(view) {
            if is_a(c.cast(), g::gtk_popover_get_type()) && g::gtk_widget_get_visible(c) != 0 {
                pop = c;
            }
        }
        if pop.is_null() {
            return null_mut();
        }
        let bx = g::gtk_popover_get_child(pop.cast());
        for b in children(bx) {
            if !is_a(b.cast(), g::gtk_button_get_type()) {
                items.push_str("-|");
                continue;
            }
            let row = g::gtk_button_get_child(b.cast());
            for t in children(row) {
                items.push_str(&format!("{} ", label_text(t)));
            }
            items.push('|');
        }
        pop
    }
}

/// The menus left (a popover never shown is never closed) unparented
fn menus_drop(view: *mut GtkWidget) {
    spin(50);
    for c in children(view) {
        // SAFETY: GTK types; a popover child of the view
        unsafe {
            if is_a(c.cast(), g::gtk_popover_get_type()) {
                g::gtk_widget_unparent(c);
            }
        }
    }
}

/// Click item k of the menu, then let its action run
fn menu_click(pop: *mut GtkWidget, k: usize) {
    // SAFETY: the popover's buttons
    unsafe {
        let b = children(g::gtk_popover_get_child(pop.cast()))[k];
        gobject::g_signal_emit_by_name(b.cast(), c"clicked".as_ptr());
    }
    spin(100);
}

fn zeroed_snapshot() -> DiskScanSnapshot {
    // SAFETY: integers and pointers: all zero is valid ({0})
    unsafe { std::mem::MaybeUninit::<DiskScanSnapshot>::zeroed().assume_init() }
}

fn menu_case() {
    if no_display() {
        return;
    }
    clear_calls();
    let (app, win) = app_new();
    let h = handlers(false, true, true);
    // SAFETY: the AppData, the handlers (copied)
    let list = unsafe { disk_usage_list_new(app, &h) };
    show_window(win, list);
    // SAFETY: the list
    let view = unsafe { disk_usage_list_view(list) };
    let root = tree_new();
    show_node(list, root, None);
    let mut items = String::new();
    let pop = menu(view, "f.c", &mut items);
    assert!(!pop.is_null());
    assert_eq!(items, "Show in Explorer Enter |Copy Path |-|Exclude from the Calculation |");
    assert_eq!(selected_name(list).as_deref(), Some("f.c"));
    menu_click(pop, 0);
    assert_eq!(calls(), "[reveal /r/f.c]");
    clear_calls();
    items.clear();
    let pop = menu(view, "a", &mut items);
    assert_eq!(items, "Open Folder Enter |Show in Explorer |Copy Path |-|Exclude from the Calculation |");
    menu_click(pop, 4);
    items.clear();
    let pop = menu(view, "a", &mut items);
    menu_click(pop, 0);
    assert_eq!(calls(), "[exclude /r/a][activate a /r/a]");
    clear_calls();
    items.clear();
    let pop = menu(view, "a", &mut items);
    menu_click(pop, 2);
    // SAFETY: the AppData
    assert_eq!(unsafe { borrowed(app_notice_get(app, null_mut(), null_mut())) }, Some("Copied “/r/a”"));
    // The other files: no menu
    items.clear();
    assert!(menu(view, "2 other files", &mut items).is_null());
    assert_eq!(calls(), "");
    menus_drop(view);
    // SAFETY: the window
    unsafe { g::gtk_window_destroy(win.cast()) };

    // No exclude handler: no such item; a folder without its node (while
    // the scan runs): no Open Folder
    let (app, win) = app_new();
    let h2 = handlers(false, true, false);
    // SAFETY: the AppData, the handlers (copied)
    let list = unsafe { disk_usage_list_new(app, &h2) };
    show_window(win, list);
    // SAFETY: the list
    let view = unsafe { disk_usage_list_view(list) };
    let mut snap = zeroed_snapshot();
    // SAFETY: an array of nodes, released here
    unsafe {
        snap.top = gffi::g_ptr_array_new().cast();
        gffi::g_ptr_array_add(snap.top.cast(), child(root, 0).cast());
    }
    snap.size = 650;
    show_progress(list, Some(&snap));
    items.clear();
    let pop = menu(view, "a", &mut items);
    assert_eq!(items, "Show in Explorer |Copy Path |");
    // SAFETY: the popover, the array, the window
    unsafe {
        g::gtk_popover_popdown(pop.cast());
        menus_drop(view);
        gffi::g_ptr_array_unref(snap.top.cast());
        g::gtk_window_destroy(win.cast());
    }
    spin(50);
    clear_calls();
}

fn progress() {
    if no_display() {
        return;
    }
    clear_calls();
    let (app, win) = app_new();
    let h = DiskUsageListHandlers {
        activate: Some(on_activate),
        up: None,
        reveal: None,
        exclude: None,
        selected: Some(on_selected),
        data: null_mut(),
    };
    // SAFETY: the AppData, the handlers (copied)
    let list = unsafe { disk_usage_list_new(app, &h) };
    show_window(win, list);
    // SAFETY: the list
    let view = unsafe { disk_usage_list_view(list) };
    let root = tree_new();
    let a = child(root, 0);
    let b = child(root, 1);
    let mut snap = zeroed_snapshot();
    // SAFETY: an array of nodes, released at the end
    snap.top = unsafe { gffi::g_ptr_array_new() }.cast();
    snap.size = 1000;
    let add = |n: *mut DiskNode, snap: &DiskScanSnapshot| {
        // SAFETY: the snapshot's array
        unsafe { gffi::g_ptr_array_add(snap.top.cast(), n.cast()) };
    };
    // Nothing yet: no row
    show_progress(list, Some(&snap));
    assert_eq!(n_items(view), 0);
    add(b, &snap);
    show_progress(list, Some(&snap));
    assert_eq!(n_items(view), 1);
    assert_eq!(calls(), "[selected b]");
    clear_calls();
    // A folder more, the root's files: the row selected kept
    add(a, &snap);
    snap.top_total = 2;
    snap.root_files_count = 3;
    snap.root_files_size = 250;
    show_progress(list, Some(&snap));
    assert_eq!(n_items(view), 3);
    assert_eq!(selected_name(list).as_deref(), Some("b"));
    assert!(cells(view).starts_with("a|30.0%|300 bytes|4||3 files|25.0%|250 bytes|3||b (unreadable)|"));
    // While it runs a folder has no node
    clear_calls();
    activate(view, 0);
    assert_eq!(calls(), "[activate - /r/a]");
    clear_calls();
    // Cleared: shown again; then nothing new (the same folders, the files
    // still there): kept as it is
    // SAFETY: the list
    unsafe { disk_usage_list_clear(list) };
    clear_calls();
    show_progress(list, Some(&snap));
    assert_eq!(n_items(view), 3);
    select(list, Some("a"));
    snap.root_files_size = 1;
    show_progress(list, Some(&snap));
    assert_eq!(selected_name(list).as_deref(), Some("a"));
    assert!(cells(view).contains("|3 files|25.0%|250 bytes|")); // nothing new: as it was
    // Without the root's files: cleared, all shown again
    snap.top_total = 0;
    snap.root_files_count = 0;
    snap.root_files_size = 0;
    show_progress(list, Some(&snap));
    assert_eq!(n_items(view), 2);
    // SAFETY: the list
    unsafe { disk_usage_list_clear(list) };
    assert_eq!(n_items(view), 0);
    show_progress(list, Some(&snap));
    assert_eq!(n_items(view), 2);
    snap.top_total = 2;
    snap.root_files_count = 3;
    snap.root_files_size = 250;
    // A folder shown afterwards: the progress starts again
    show_node(list, root, None);
    show_progress(list, Some(&snap));
    assert_eq!(n_items(view), 3);
    assert!(cells(view).contains("|3 files|"));
    // No top: nothing
    let top = snap.top;
    snap.top = null_mut();
    show_progress(list, Some(&snap));
    show_progress(list, None);
    assert_eq!(n_items(view), 3);
    // SAFETY: the array, the window
    unsafe {
        gffi::g_ptr_array_unref(top.cast());
        g::gtk_window_destroy(win.cast());
    }
    clear_calls();
}
