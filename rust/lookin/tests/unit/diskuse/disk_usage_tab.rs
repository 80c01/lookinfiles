//! disk_usage_tab, on a folder written here: the page inserted after the
//! result pages and shown (the preview panel shown when hidden), its
//! header, its paneds placed, the reading and its summary; a folder opened
//! from the breakdown and the way up (button and its sensitivity); F5,
//! Escape, v; an entry excluded (the summary, the include button and its
//! tooltip) and included again; a group of the statistics searched with the
//! excluded entries as patterns; the page closed (Ctrl+W only when current,
//! its close button, a middle click on its tab); the workspaces' pages put
//! aside, back and removed; calls on NULL. Needs a display: skipped without
//! one.

use lookin::core::app_types::app_static;
use lookin::core::app_types::App;
use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkNotebook, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_events::*;
use lookin::core::app_types::{AppData, VirtualLayout};
use lookin::diskuse::disk_usage_list::disk_usage_list_selected_name;
use lookin::diskuse::disk_usage_tab::*;
use lookin::search::deep_search_request::DeepSearchRequest;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use lookin::core::app_events::APP_EVENT_RUN_DEEP_SEARCH;

pub const SUITE: Suite = Suite {
    name: "disk_usage_tab",
    display: true,
    cases: &[("tab", tab), ("workspaces", workspaces)],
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

fn on_chrome(_app: App) {
    CALLS.with(|c| c.borrow_mut().push_str("[chrome]"));
}

fn on_rebuilt(app: App) {
    CALLS.with(|c| c.borrow_mut().push_str("[rebuilt]"));
    app_layout_release(app);
}

fn on_search(app: App) {
    // SAFETY: the request of the event
    let s = unsafe {
        let r = &*(app.deep_search_request as *const DeepSearchRequest);
        format!("[search {} exclude {}]", borrowed(r.folder).unwrap(), borrowed(r.exclude).unwrap_or("-"))
    };
    CALLS.with(|c| c.borrow_mut().push_str(&s));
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

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
    viewer: *mut GtkWidget,
    root: PathBuf,
}

fn write_file(dir: &Path, name: &str, size: usize) {
    assert!(std::fs::write(dir.join(name), vec![0u8; size]).is_ok());
}

/// root: a.c (3000), sub/x.png (20000), sub/y.c (10), "a,b"/z (5)
fn world_new(viewer_hidden: bool) -> World {
    clear_calls();
    // SAFETY: a zeroed AppData (as g_new0), set up as the C test does
    let (app, win, viewer) = unsafe {
        let app = crate::support::app::app_new();
        app_events_subscribe(app_static(app), APP_EVENT_CHROME_CHANGED, Some(on_chrome));
        app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_REBUILT, Some(on_rebuilt));
        app_events_subscribe(app_static(app), APP_EVENT_RUN_DEEP_SEARCH, Some(on_search));
        let win = g::gtk_window_new();
        (*app).window.set_ptr(win.cast());
        g::gtk_window_set_default_size(win.cast(), 1000, 700);
        let viewer = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        (*app).viewer_box.set_ptr(viewer);
        crate::support::app::with_notebook(app);
        g::gtk_widget_set_vexpand((*app).notebook.ptr(), 1);
        g::gtk_box_append(viewer.cast(), (*app).notebook.ptr());
        // page 0, help (1), page 2
        for i in 0..3 {
            let p = g::gtk_label_new(c"page".as_ptr());
            g::gtk_notebook_append_page((*app).notebook.ptr().cast(), p, g::gtk_label_new(c"page".as_ptr()));
            if i == 1 {
                (*app).help_page.set_ptr(p);
            }
        }
        g::gtk_widget_set_visible(viewer, (!viewer_hidden) as gffi::gboolean);
        g::gtk_window_set_child(win.cast(), viewer);
        g::gtk_window_present(win.cast());
        (*app).num_workspaces.set(2);
        (app, win, viewer)
    };
    let root = tmp_dir("test_du_tab_XXXXXX");
    write_file(&root, "a.c", 3000);
    let sub = root.join("sub");
    let _ = std::fs::create_dir(&sub);
    write_file(&sub, "x.png", 20000);
    write_file(&sub, "y.c", 10);
    let ab = root.join("a,b");
    let _ = std::fs::create_dir(&ab);
    write_file(&ab, "z", 5);
    spin(50);
    World { app, win, viewer, root }
}

fn world_free(w: &World) {
    // SAFETY: the world's window
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(50);
    let status = std::process::Command::new("/bin/sh").arg("-c").arg(format!("rm -rf '{}'", w.root.display())).status();
    assert!(status.is_ok_and(|s| s.success()));
}

fn is_a(w: *mut GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: a live widget
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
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

/// The header's buttons: up, read again, include, stop, close
fn header_button(page: *mut GtkWidget, k: usize) -> *mut GtkWidget {
    // SAFETY: the page's header; GTK types
    let bar = unsafe { g::gtk_widget_get_first_child(page) };
    children(bar).into_iter().filter(|c| is_a(*c, unsafe { g::gtk_button_get_type() })).nth(k).unwrap_or(null_mut())
}

fn title_of(page: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: the page's header
    unsafe { g::gtk_widget_get_next_sibling(g::gtk_widget_get_first_child(g::gtk_widget_get_first_child(page))) }
}

fn progress_of(page: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: the page's children
    unsafe { g::gtk_widget_get_next_sibling(g::gtk_widget_get_first_child(page)) }
}

fn label_text(w: *mut GtkWidget) -> String {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_text(w.cast())) }.unwrap().to_owned()
}

fn status_of(page: *mut GtkWidget) -> String {
    // SAFETY: the page's children
    label_text(unsafe { g::gtk_widget_get_next_sibling(progress_of(page)) })
}

fn current_of(page: *mut GtkWidget) -> String {
    // SAFETY: the page's children
    label_text(unsafe { g::gtk_widget_get_next_sibling(g::gtk_widget_get_next_sibling(progress_of(page))) })
}

fn find(w: *mut GtkWidget, t: glib::ffi::GType) -> *mut GtkWidget {
    if is_a(w, t) {
        return w;
    }
    for c in children(w) {
        let found = find(c, t);
        if !found.is_null() {
            return found;
        }
    }
    null_mut()
}

fn find_label(w: *mut GtkWidget, text: &str) -> *mut GtkWidget {
    // SAFETY: GTK types
    if is_a(w, unsafe { g::gtk_label_get_type() }) && label_text(w) == text {
        return w;
    }
    for c in children(w) {
        let found = find_label(c, text);
        if !found.is_null() {
            return found;
        }
    }
    null_mut()
}

fn nth_paned(w: *mut GtkWidget, k: &mut i32) -> *mut GtkWidget {
    // SAFETY: GTK types
    if is_a(w, unsafe { g::gtk_paned_get_type() }) {
        let hit = *k == 0;
        *k -= 1;
        if hit {
            return w;
        }
    }
    for c in children(w) {
        let found = nth_paned(c, k);
        if !found.is_null() {
            return found;
        }
    }
    null_mut()
}

/// The paneds of the page: the breakdown and the statistics (0), the list
/// and the views (1)
fn paned_of(page: *mut GtkWidget, mut k: i32) -> *mut GtkWidget {
    nth_paned(page, &mut k)
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn sensitive(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_sensitive(w) != 0 }
}

fn tooltip(w: *mut GtkWidget) -> Option<String> {
    // SAFETY: a live widget
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)) }.map(str::to_owned)
}

fn reading(page: *mut GtkWidget) -> bool {
    visible(header_button(page, 3))
}

fn wait_read(page: *mut GtkWidget) {
    let end = Instant::now() + Duration::from_secs(10);
    while reading(page) && Instant::now() < end {
        // SAFETY: GTK initialized
        if unsafe { gffi::g_main_context_iteration(null_mut(), 0) } == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    assert!(!reading(page));
    spin(20);
}

/// A paned's first placement and its max position then: the tab places
/// it once, at its first width; on a loaded machine a later layout can
/// change the width after that, and the placement stays
struct Placed {
    pos: Cell<c_int>,
    max: Cell<c_int>,
}

unsafe extern "C" fn on_placed(paned: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: gffi::gpointer) {
    // SAFETY: the Placed given, alive while the case runs; the paned
    unsafe {
        let p = &*(data as *const Placed);
        let mut set: gffi::gboolean = 0;
        gobject::g_object_get(paned, c"position-set".as_ptr(), &mut set as *mut gffi::gboolean, null::<std::ffi::c_char>());
        if p.max.get() >= 0 || set == 0 {
            return; // GTK's own placement before the tab's
        }
        p.pos.set(g::gtk_paned_get_position(paned.cast()));
        let mut max: c_int = 0;
        gobject::g_object_get(paned, c"max-position".as_ptr(), &mut max as *mut c_int, null::<std::ffi::c_char>());
        p.max.set(max);
    }
}

fn watch_placed(paned: *mut GtkWidget, p: &Placed) {
    p.pos.set(-1);
    p.max.set(-1);
    let f: unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, gffi::gpointer) = on_placed;
    // SAFETY: a handler of notify's signature; p outlives the page (the
    // case keeps it to its end, the page goes with the window)
    unsafe {
        gobject::g_signal_connect_data(
            paned.cast(),
            c"notify::position".as_ptr(),
            Some(std::mem::transmute::<*const (), unsafe extern "C" fn()>(f as *const ())),
            p as *const Placed as gffi::gpointer,
            None,
            0,
        );
    }
}

fn wait_placed(p: &Placed) {
    let end = Instant::now() + Duration::from_secs(10);
    while p.max.get() < 0 && Instant::now() < end {
        spin(10);
    }
    assert!(p.max.get() >= 100);
}

fn key(w: *mut GtkWidget, keyval: c_int, mods: c_uint) -> bool {
    let mut handled: gffi::gboolean = 0;
    // SAFETY: the widget's controllers (kept by it); key-pressed (guint,
    // guint, GdkModifierType) returns a gboolean
    unsafe {
        let list = g::gtk_widget_observe_controllers(w);
        let mut i = 0;
        while i < gio::g_list_model_get_n_items(list) && handled == 0 {
            let c = gio::g_list_model_get_item(list, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, mods, &mut handled as *mut gffi::gboolean);
            }
            gobject::g_object_unref(c.cast());
            i += 1;
        }
        gobject::g_object_unref(list.cast());
    }
    handled != 0
}

fn column_view(page: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: GTK types
    find(page, unsafe { g::gtk_column_view_get_type() })
}

fn selected_name(view: *mut GtkWidget) -> Option<String> {
    // SAFETY: the list holding the view
    let list: gtk4::Widget = unsafe { glib::translate::from_glib_none(g::gtk_widget_get_parent(view)) };
    disk_usage_list_selected_name(&list).map(|s| s.into_string().unwrap())
}

/// Select the row named name of the breakdown
fn select_row(page: *mut GtkWidget, name: &str) {
    let view = column_view(page);
    // SAFETY: the view's model
    unsafe {
        let sel: *mut g::GtkSingleSelection = g::gtk_column_view_get_model(view.cast()).cast();
        for i in 0..gio::g_list_model_get_n_items(sel.cast()) {
            g::gtk_single_selection_set_selected(sel, i);
            if selected_name(view).as_deref() == Some(name) {
                return;
            }
        }
    }
    unreachable!();
}

fn clicked(w: *mut GtkWidget) {
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(w.cast(), c"clicked".as_ptr()) };
}

/// A right click on the row named name, then the item named item
fn menu_item(page: *mut GtkWidget, name: &str, item: &str) {
    let view = column_view(page);
    // SAFETY: a widget of the window
    drop(unsafe { display::render(view) });
    let label = find_label(view, name);
    assert!(!label.is_null());
    // SAFETY: the cell's controllers (kept by it); pressed (gint, gdouble,
    // gdouble); the view's popover and its button
    unsafe {
        let cell = g::gtk_widget_get_parent(label);
        let list = g::gtk_widget_observe_controllers(cell);
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 {
                gobject::g_signal_emit_by_name(c.cast(), c"pressed".as_ptr(), 1 as c_int, 5.0f64, 5.0f64);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
        let mut pop = null_mut();
        for c in children(view) {
            if is_a(c, g::gtk_popover_get_type()) && visible(c) {
                pop = c;
            }
        }
        assert!(!pop.is_null());
        let l = find_label(pop, item);
        assert!(!l.is_null());
        clicked(g::gtk_widget_get_ancestor(l, g::gtk_button_get_type()));
    }
    spin(100);
}

fn show(app: *mut AppData, path: Option<&str>) {
    let p = path.map(cstr);
    // SAFETY: NULL or the world's AppData, NULL or a C string
    unsafe { disk_usage_tab_show(app, p.as_ref().map_or(null(), |p| p.as_ptr())) };
}

fn close_shown(app: *mut AppData) -> bool {
    // SAFETY: NULL or the world's AppData
    unsafe { disk_usage_tab_close_shown(app) != 0 }
}

fn middle_release(tab: *mut GtkWidget) {
    // SAFETY: the tab's controllers (kept by it); released (gint, gdouble,
    // gdouble)
    unsafe {
        let list = g::gtk_widget_observe_controllers(tab);
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 {
                assert_eq!(g::gtk_gesture_single_get_button(c.cast()), gdk::GDK_BUTTON_MIDDLE as c_uint);
                gobject::g_signal_emit_by_name(c.cast(), c"released".as_ptr(), 1 as c_int, 5.0f64, 5.0f64);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
    }
}

fn format_size(n: u64) -> String {
    // SAFETY: the text owned
    unsafe { owned(gffi::g_format_size(n)) }.unwrap()
}

fn tab() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let app = w.app;
    let root = w.root.to_str().unwrap().to_owned();
    let body = Placed { pos: Cell::new(-1), max: Cell::new(-1) };
    let split = Placed { pos: Cell::new(-1), max: Cell::new(-1) };
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        let nb: *mut GtkNotebook = (*app).notebook.ptr().cast();
        show(app, Some(&root));
        let mut page = (*app).disk_usage_page.ptr();
        assert!(!page.is_null());
        watch_placed(paned_of(page, 0), &body);
        watch_placed(paned_of(page, 1), &split);
        assert!(g::gtk_widget_has_css_class(page, c"disk-usage".as_ptr()) != 0);
        assert_eq!(g::gtk_notebook_page_num(nb, page), 2); // after the help
        assert_eq!(g::gtk_notebook_get_current_page(nb), 2);
        assert!(visible(w.viewer));
        assert_eq!(calls(), "[chrome][chrome][rebuilt]");
        clear_calls();
        assert_eq!(label_text(title_of(page)), root);
        assert_eq!(tooltip(title_of(page)), Some(root.clone()));
        let tab = g::gtk_notebook_get_tab_label(nb, page);
        assert!(!find_label(tab, "Disk Usage").is_null());
        assert_eq!(tooltip(header_button(page, 0)).as_deref(), Some("Parent Folder (Backspace / Left)"));
        assert_eq!(tooltip(header_button(page, 1)).as_deref(), Some("Read Again (F5)"));
        assert_eq!(tooltip(header_button(page, 3)).as_deref(), Some("Stop Reading (Escape)"));
        assert_eq!(tooltip(header_button(page, 4)).as_deref(), Some("Close Disk Usage"));
        assert!(!visible(header_button(page, 2)));
        wait_read(page);
        // Placed once sized: the statistics 380 wide, the list and the views half each
        wait_placed(&body);
        assert_eq!(body.pos.get(), (body.max.get() - 380).max(body.max.get() / 2));
        wait_placed(&split);
        assert_eq!(split.pos.get(), split.max.get() / 2);
        assert!(!visible(progress_of(page)));
        assert!(visible(header_button(page, 1)));
        let prefix = format!("4 files · 2 folders · {} (", format_size(23015));
        assert!(status_of(page).starts_with(&prefix));
        assert!(status_of(page).contains(" on disk) · read in "));
        assert!(status_of(page).ends_with(" s"));
        assert_eq!(current_of(page), root);
        assert!(!sensitive(header_button(page, 0)));

        // Into sub (Right on it), and back up (the button)
        let view = column_view(page);
        select_row(page, "sub");
        assert!(key(view, gdk::GDK_KEY_Right, 0));
        let sub = format!("{root}/sub");
        assert_eq!(current_of(page), sub);
        assert!(sensitive(header_button(page, 0)));
        assert!(!find_label(view, "x.png").is_null());
        clicked(header_button(page, 0));
        assert_eq!(current_of(page), root);
        assert!(!sensitive(header_button(page, 0)));
        assert!(!find_label(view, "sub").is_null());
        assert_eq!(selected_name(view).as_deref(), Some("sub")); // the folder come from
        // The same from the smallest folder (not the first row)
        select_row(page, "a,b");
        assert!(key(view, gdk::GDK_KEY_Right, 0));
        clicked(header_button(page, 0));
        assert_eq!(selected_name(view).as_deref(), Some("a,b"));

        // Keys: v the next view, Escape only while it reads, F5 again
        let stack = find(page, g::gtk_stack_get_type());
        assert_eq!(borrowed(g::gtk_stack_get_visible_child_name(stack.cast())), Some("map"));
        assert!(key(page, gdk::GDK_KEY_v, 0));
        assert_eq!(borrowed(g::gtk_stack_get_visible_child_name(stack.cast())), Some("wheel"));
        assert!(!key(page, gdk::GDK_KEY_v, gdk::GDK_CONTROL_MASK));
        assert!(!key(page, gdk::GDK_KEY_Escape, 0));
        assert!(key(page, gdk::GDK_KEY_F5, 0));
        assert_eq!(status_of(page), "Reading…");
        wait_read(page);
        assert!(status_of(page).starts_with("4 files · 2 folders"));

        // sub excluded: read again without it; the include button
        menu_item(page, "sub", "Exclude from the Calculation");
        wait_read(page);
        assert!(status_of(page).starts_with("2 files · 1 folder · "));
        assert!(status_of(page).contains(" · 1 excluded"));
        let include = header_button(page, 2);
        assert!(visible(include));
        assert!(!find_label(include, "1 excluded").is_null());
        let tip = format!("Include the Excluded Entries Again\n{sub}");
        assert_eq!(tooltip(include), Some(tip));
        // "a,b" too: a name a pattern cannot hold
        menu_item(page, "a,b", "Exclude from the Calculation");
        let end = Instant::now() + Duration::from_secs(10); // the read may start late
        while find_label(include, "2 excluded").is_null() && Instant::now() < end {
            spin(10);
        }
        wait_read(page);
        assert!(!find_label(include, "2 excluded").is_null());
        // A group of the statistics: the excluded entries as patterns
        clear_calls();
        let stats = g::gtk_paned_get_end_child(find(page, g::gtk_paned_get_type()).cast());
        let age = find_label(stats, "Less than a day");
        assert!(!age.is_null());
        clicked(g::gtk_widget_get_ancestor(age, g::gtk_button_get_type()));
        assert_eq!(calls(), format!("[search {root} exclude /sub]"));
        assert!((*app).deep_search_request.is_null());
        // Included again
        clicked(include);
        wait_read(page);
        assert!(!visible(include));
        assert!(status_of(page).starts_with("4 files · 2 folders"));
        assert!(!status_of(page).contains("excluded"));

        // Another folder: from the start
        show(app, Some(&sub));
        wait_read(page);
        assert_eq!(label_text(title_of(page)), sub);
        assert!(status_of(page).starts_with("2 files · 0 folders"));
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 4); // the same page

        // Ctrl+W: only when current in the preview notebook (shown
        // elsewhere: another notebook of the window, as an editor panel's,
        // not closed)
        g::gtk_notebook_set_current_page(nb, 0);
        assert!(!close_shown(app));
        let label: *mut GtkWidget = gobject::g_object_ref(g::gtk_notebook_get_tab_label(nb, page).cast()).cast();
        gobject::g_object_ref(page.cast());
        g::gtk_notebook_remove_page(nb, g::gtk_notebook_page_num(nb, page));
        let other = g::gtk_notebook_new();
        g::gtk_box_append(w.viewer.cast(), other);
        g::gtk_notebook_append_page(other.cast(), page, label);
        spin(50);
        assert!(g::gtk_widget_get_mapped(page) != 0);
        assert!(!close_shown(app));
        g::gtk_notebook_remove_page(other.cast(), 0);
        g::gtk_box_remove(w.viewer.cast(), other);
        g::gtk_notebook_append_page(nb, page, label);
        gobject::g_object_unref(label.cast());
        gobject::g_object_unref(page.cast());
        g::gtk_notebook_set_current_page(nb, g::gtk_notebook_page_num(nb, page));
        spin(50);
        clear_calls();
        assert!(close_shown(app));
        assert!((*app).disk_usage_page.ptr().is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);
        assert_eq!(calls(), "[chrome]");
        assert!(!close_shown(app));

        // The close button, the middle click on the tab
        show(app, Some(&root));
        page = (*app).disk_usage_page.ptr();
        wait_read(page);
        clicked(header_button(page, 4));
        assert!((*app).disk_usage_page.ptr().is_null());
        show(app, Some(&root));
        page = (*app).disk_usage_page.ptr();
        wait_read(page);
        middle_release(g::gtk_notebook_get_tab_label(nb, page));
        assert!((*app).disk_usage_page.ptr().is_null());
    }
    world_free(&w);
    drop((body, split));
}

fn ws(app: *mut AppData, i: usize) -> *mut VirtualLayout {
    // SAFETY: the world's AppData
    unsafe { &mut (&mut (*app).workspaces)[i] }
}

fn workspaces() {
    if no_display() {
        return;
    }
    let w = world_new(false);
    let app = w.app;
    let root = w.root.to_str().unwrap().to_owned();
    // SAFETY (the calls of the case): the world's AppData, NULL
    unsafe {
        let nb: *mut GtkNotebook = (*app).notebook.ptr().cast();
        show(app, Some(&root));
        assert_eq!(calls(), "[chrome]"); // the panel was shown
        let mut page = (*app).disk_usage_page.ptr();
        wait_read(page);
        // Put aside with workspace 0, back
        disk_usage_tab_workspace_hidden(app, ws(app, 0));
        assert!((*app).disk_usage_page.ptr().is_null());
        assert!((*ws(app, 0)).disk_usage_page.ptr() == page);
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);
        disk_usage_tab_workspace_shown(app, ws(app, 1)); // none there
        assert!((*app).disk_usage_page.ptr().is_null());
        disk_usage_tab_workspace_shown(app, ws(app, 0));
        assert!((*app).disk_usage_page.ptr() == page);
        assert!((*ws(app, 0)).disk_usage_page.ptr().is_null());
        assert_eq!(g::gtk_notebook_page_num(nb, page), 2);
        assert!(!find_label(g::gtk_notebook_get_tab_label(nb, page), "Disk Usage").is_null());
        // Removed: the workspace shown takes its page away, another its own
        (*app).current_ws.set(1);
        disk_usage_tab_workspace_removed(app, ws(app, 0));
        assert!((*app).disk_usage_page.ptr() == page);
        disk_usage_tab_workspace_removed(app, ws(app, 1));
        assert!((*app).disk_usage_page.ptr().is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);
        show(app, Some(&root));
        page = (*app).disk_usage_page.ptr();
        let _ = page;
        disk_usage_tab_workspace_hidden(app, ws(app, 0));
        disk_usage_tab_workspace_removed(app, ws(app, 0));
        assert!((*ws(app, 0)).disk_usage_page.ptr().is_null());
        assert!((*app).disk_usage_page.ptr().is_null());
        spin(300); // the reading stopped ends
        // Calls on NULL
        show(null_mut(), Some(&root));
        show(app, None);
        assert!((*app).disk_usage_page.ptr().is_null());
        assert!(!close_shown(null_mut()));
        disk_usage_tab_workspace_hidden(null_mut(), ws(app, 0));
        disk_usage_tab_workspace_hidden(app, null_mut());
        disk_usage_tab_workspace_shown(app, null_mut());
        disk_usage_tab_workspace_removed(null_mut(), null_mut());
        // No notebook: no page
        let notebook = (*app).notebook.ptr();
        (*app).notebook.clear();
        show(app, Some(&root));
        assert!((*app).disk_usage_page.ptr().is_null());
        (*app).notebook.set_ptr(notebook);
    }
    world_free(&w);
}
