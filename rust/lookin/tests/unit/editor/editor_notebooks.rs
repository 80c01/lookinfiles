//! editor_notebooks in a window made by hand: the explorer box, the preview
//! box and the editor panel in a GtkPaned, a terminal box; editor tabs (a
//! box with a text view and a tab label) and movable pages; the editor's
//! current tab and switch-page handler are real. The page data; the
//! notebook tree; new notebooks (their setup, the hook, the tab drop); the
//! target notebook; splits on each side; the cleanup of an empty notebook
//! (in a box, in a paned in a box or a paned, the focus kept); the panel's
//! visibility (the explorer brought back, the workspace flags, the events);
//! the page-reordered handler; the Git tab left; moves of tabs (to a
//! notebook, to the panel and back, in each direction: a neighbour, the
//! preview, a split, nothing) and of pages (the same, from the terminal
//! panel never); pages added, moved out, removed; the drops of tabs and
//! pages dragged with the module's own drag (LOOKIN_INTERNAL_TAB_DRAG=1):
//! into a notebook, on the tab bar, near an edge (a split), the notebook
//! left empty removed after the drop.

use lookin::core::app_types::app_static;
use lookin::core::app_types::App;
use crate::support::app::{gstr, spin};
use crate::support::display::{no_display, window};
use crate::support::{borrowed, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::{GtkNotebook, GtkWidget};
use lookin::core::app_events::{app_events_subscribe, app_layout_held, app_layout_release, APP_EVENT_CHROME_CHANGED,
                               APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use lookin::core::app_types::{AppData, EditorTab};
use gtk4::prelude::*;
use lookin::editor::editor_defs::{EditorMoveDirection, EDITOR_MOVE_DOWN, EDITOR_MOVE_LEFT, EDITOR_MOVE_RIGHT, EDITOR_MOVE_UP};
use lookin::editor::editor_notebooks::*;
use lookin::git::git_tab::{git_tab_init, git_tab_page};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_void};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "editor_notebooks",
    display: true,
    cases: &[
        ("page_data", page_data),
        ("notebooks", notebooks),
        ("target", target),
        ("split", split),
        ("cleanup", cleanup),
        ("visibility", visibility),
        ("reordered", reordered),
        ("git_page", git_page),
        ("move_tab", move_tab),
        ("dedicated", dedicated),
        ("directions", directions),
        ("pages", pages),
        ("other_pages", other_pages),
        ("page_directions", page_directions),
        ("drops", drops),
    ],
    init: Some(init),
    ..Suite::BASE
};

// PaneZone (widgets/pane_geometry.rs)
use lookin::widgets::pane_geometry::{PANE_ZONE_BOTTOM, PANE_ZONE_CENTER, PANE_ZONE_LEFT, PANE_ZONE_RIGHT,
                                     PANE_ZONE_TOP};

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static HOOKED: Cell<isize> = const { Cell::new(0) };
    /// a page put into this notebook right at the drop
    static REFILL: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    setenv("LOOKIN_INTERNAL_TAB_DRAG", "1");
}

/// An empty notebook shown (until the cleanup after a drop) makes GTK warn
/// about its tab bar under Xvfb (GtkGizmo min height -3): warnings not
/// fatal, criticals still (the C set it after g_test_init(), which init()
/// runs before: set at each world)
fn warnings_not_fatal() {
    // SAFETY: plain GLib call
    unsafe {
        glib::ffi::g_log_set_always_fatal(glib::ffi::G_LOG_FATAL_MASK as glib::ffi::GLogLevelFlags | glib::ffi::G_LOG_LEVEL_CRITICAL);
    }
}

fn log_push(s: &str) {
    LOG.with(|l| l.borrow_mut().push_str(s));
}

fn log_clear() {
    LOG.with(|l| l.borrow_mut().clear());
}

fn log_now() -> String {
    LOG.with(|l| l.borrow().clone())
}

fn on_chrome(_app: App) {
    log_push("chrome;");
}

fn on_layout(_app: App) {
    log_push("layout;");
}

fn on_rebuilt(_app: App) {
    log_push("rebuilt;");
}

unsafe fn hook(_app: App, nb: *mut GtkNotebook) {
    HOOKED.set(HOOKED.get() + 1);
    // SAFETY: a notebook
    unsafe { glib::gobject_ffi::g_object_set_data(nb.cast(), c"hooked".as_ptr(), HOOKED.get() as *mut c_void) };
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
    term_nb: *mut GtkWidget,
}

fn label_new(text: &str) -> *mut GtkWidget {
    let c = crate::support::cstr(text);
    // SAFETY: GTK started
    unsafe { g::gtk_label_new(c.as_ptr()) }
}

fn world_new() -> World {
    warnings_not_fatal();
    // SAFETY: GTK started; a zeroed AppData (valid zeroed)
    unsafe {
        let app = crate::support::app::app_new();
        (*app).num_workspaces.set(2);
        (*app).current_ws.set(0);
        app_events_subscribe(app_static(app), APP_EVENT_CHROME_CHANGED, Some(on_chrome));
        app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
        app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_REBUILT, Some(on_rebuilt));
        let root = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        (*app).left_vbox.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        (*app).tree_view.set_ptr(g::gtk_button_new_with_label(c"tree".as_ptr()));
        g::gtk_box_append((*app).left_vbox.ptr().cast(), (*app).tree_view.ptr());
        g::gtk_box_append(root.cast(), (*app).left_vbox.ptr());
        (*app).editor_paned.set_ptr(g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL));
        g::gtk_widget_set_hexpand((*app).editor_paned.ptr(), 1);
        g::gtk_box_append(root.cast(), (*app).editor_paned.ptr());
        (*app).viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        crate::support::app::with_notebook(app);
        g::gtk_widget_set_vexpand((*app).notebook.ptr(), 1);
        g::gtk_widget_set_size_request((*app).notebook.ptr(), 300, 300);
        g::gtk_notebook_set_group_name((*app).notebook.ptr().cast(), c"editor-tabs".as_ptr());
        let first = label_new("preview");
        g::gtk_widget_set_name(first, c"preview".as_ptr());
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), first, null_mut());
        g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
        (*app).editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_widget_set_hexpand((*app).editor_box.ptr(), 1);
        g::gtk_widget_set_size_request((*app).editor_box.ptr(), 400, 300);
        g::gtk_paned_set_start_child((*app).editor_paned.ptr().cast(), (*app).viewer_box.ptr());
        g::gtk_paned_set_end_child((*app).editor_paned.ptr().cast(), (*app).editor_box.ptr());
        (*app).term_scroll.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        let term_nb = g::gtk_notebook_new();
        g::gtk_notebook_set_group_name(term_nb.cast(), c"editor-tabs".as_ptr());
        g::gtk_box_append((*app).term_scroll.ptr().cast(), term_nb);
        g::gtk_box_append(root.cast(), (*app).term_scroll.ptr());
        let overlay = g::gtk_overlay_new();
        g::gtk_overlay_set_child(overlay.cast(), root);
        let win = window(overlay);
        g::gtk_window_set_default_size(win.cast(), 1100, 500);
        (*app).window.set_ptr(win.cast());
        editor_notebook_enable_tab_drop(app_static(app), (*app).notebook.ptr());
        editor_notebook_enable_tab_drop(app_static(app), term_nb); // as the terminal panel's
        log_clear();
        spin(50);
        World { app, win, term_nb }
    }
}

fn world_free(w: &World) {
    // SAFETY: the world's app and window
    unsafe {
        (*w.app).editors.borrow_mut().clear();
        (*w.app).editors.borrow_mut().clear();
        (*w.app).set_last_focused(None);
        g::gtk_window_destroy(w.win.cast());
    }
    spin(20);
    // app and tabs leak: an idle may still hold them
}

/// An editor tab named name in nb (NULL: none), in app->editors
fn tab_new(app: *mut AppData, name: &str, nb: *mut GtkWidget) -> *mut EditorTab {
    let c = crate::support::cstr(name);
    // SAFETY: GTK started; a zeroed EditorTab (valid zeroed)
    unsafe {
        let t = crate::support::editor::tab_new(app, None);
        (*t).name.set(lookin::glib::take(gstr(name)).as_deref());
        (*t).container.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_widget_set_name((*t).container.ptr(), c.as_ptr());
        (*t).view.set_ptr(g::gtk_text_view_new());
        g::gtk_box_append((*t).container.ptr().cast(), (*t).view.ptr());
        glib::gobject_ffi::g_object_ref_sink((*t).container.ptr().cast());
        (*t).tab_label.set_ptr(glib::gobject_ffi::g_object_ref_sink(label_new(name).cast()).cast());
        if !nb.is_null() {
            g::gtk_notebook_append_page(nb.cast(), (*t).container.ptr(), (*t).tab_label.ptr());
            editor_page_set_draggable(nb.cast(), (*t).container.ptr());
        }
        (*t).nb.set_ptr(nb);
        crate::support::editor::list_push(&(*app).editors, t);
        t
    }
}

/// A movable page (focusable) named name in nb (NULL: none)
fn page_new(name: &str, nb: *mut GtkWidget) -> *mut GtkWidget {
    let c = crate::support::cstr(name);
    // SAFETY: GTK started
    unsafe {
        let p = g::gtk_button_new_with_label(c.as_ptr());
        g::gtk_widget_set_name(p, c.as_ptr());
        editor_page_set_movable(p);
        if !nb.is_null() {
            g::gtk_notebook_append_page(nb.cast(), p, label_new(name));
            editor_page_set_draggable(nb.cast(), p);
        }
        p
    }
}

/// The pages of nb by name, "*" after the current one
fn pages_of(nb: *mut GtkWidget) -> String {
    let mut s = String::new();
    // SAFETY: a notebook
    unsafe {
        for i in 0..g::gtk_notebook_get_n_pages(nb.cast()) {
            if i > 0 {
                s.push(' ');
            }
            s.push_str(borrowed(g::gtk_widget_get_name(g::gtk_notebook_get_nth_page(nb.cast(), i))).unwrap_or(""));
            if i == g::gtk_notebook_get_current_page(nb.cast()) {
                s.push('*');
            }
        }
    }
    s
}

#[track_caller]
fn assert_pages(nb: *mut GtkWidget, expected: &str) {
    assert_eq!(pages_of(nb), expected);
}

#[track_caller]
fn assert_log(expected: &str) {
    assert_eq!(log_now(), expected);
    log_clear();
}

/// A new editor notebook appended to the editor box
fn panel_notebook(app: *mut AppData) -> *mut GtkWidget {
    // SAFETY: the app's editor box
    unsafe {
        let nb = editor_notebook_new(app_static(app));
        g::gtk_box_append((*app).editor_box.ptr().cast(), nb);
        nb
    }
}

fn n_notebooks(app: *mut AppData) -> u32 {
    // SAFETY: a new array, unreferenced
    unsafe {
        let a = editor_get_all_notebooks(app_static(app));
        let n = (*a).len;
        glib::ffi::g_ptr_array_unref(a.cast());
        n
    }
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn set_visible(w: *mut GtkWidget, on: bool) {
    // SAFETY: a widget
    unsafe { g::gtk_widget_set_visible(w, on as c_int) };
}

fn parent(w: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a widget
    unsafe { g::gtk_widget_get_parent(w) }
}

fn is_paned(w: *mut GtkWidget) -> bool {
    // SAFETY: a widget
    unsafe { glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), g::gtk_paned_get_type()) != 0 }
}

fn start_child(p: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a paned
    unsafe { g::gtk_paned_get_start_child(p.cast()) }
}

fn end_child(p: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a paned
    unsafe { g::gtk_paned_get_end_child(p.cast()) }
}

fn orientation(w: *mut GtkWidget) -> g::GtkOrientation {
    // SAFETY: an orientable
    unsafe { g::gtk_orientable_get_orientation(w.cast()) }
}

fn focus(w: &World) -> *mut GtkWidget {
    // SAFETY: the world's window
    unsafe { g::gtk_root_get_focus(w.win.cast()) }
}

fn nbw<T>(nb: *mut T) -> *mut GtkWidget {
    nb.cast()
}

// The calls of the safe API (gtk4 widgets) with the raw widgets of the
// cases: a plain reference taken, a floating widget left floating

fn w_of<T>(p: *mut T) -> Option<gtk4::Widget> {
    // SAFETY: NULL or a live widget of the case
    (!p.is_null()).then(|| unsafe { glib::translate::from_glib_full(glib::gobject_ffi::g_object_ref(p.cast()) as *mut GtkWidget) })
}

fn nb_of<T>(p: *mut T) -> Option<gtk4::Notebook> {
    w_of(p).and_then(|w| w.downcast().ok())
}

fn raw_nb(nb: Option<gtk4::Notebook>) -> *mut GtkNotebook {
    nb.map_or(null_mut(), |n| n.as_ptr())
}

fn editor_page_set_draggable(nb: *mut GtkNotebook, child: *mut GtkWidget) {
    page_set_draggable(&nb_of(nb).unwrap(), &w_of(child).unwrap());
}

fn editor_notebook_of_page(child: *mut GtkWidget) -> *mut GtkNotebook {
    raw_nb(w_of(child).and_then(|c| notebook_of_page(&c)))
}

fn editor_target_notebook(app: *mut AppData) -> *mut GtkNotebook {
    raw_nb(target_notebook(app_static(app)))
}

fn editor_tab_notebook(app: *mut AppData, tab: *mut EditorTab) -> *mut GtkNotebook {
    raw_nb(tab_notebook(app_static(app), &crate::support::editor::tab_rc(tab)))
}

fn editor_split_notebook(app: *mut AppData, nb: *mut GtkNotebook, side: c_int) -> *mut GtkWidget {
    // SAFETY: the case's app
    nbw(raw_nb(nb_of(nb).and_then(|nb| split_notebook(app_static(app), &nb, side))))
}

fn editor_cleanup_notebook(app: *mut AppData, nb: *mut GtkWidget) {
    if let Some(nb) = w_of(nb) {
        cleanup_notebook(app_static(app), &nb);
    }
}

fn editor_after_current_removed(app: *mut AppData, nb: *mut GtkNotebook, was_current: c_int) {
    after_current_removed(app_static(app), &nb_of(nb).unwrap(), was_current != 0);
}

fn editor_neighbor_notebook(app: *mut AppData, nb: *mut GtkNotebook, dir: EditorMoveDirection) -> *mut GtkWidget {
    nbw(raw_nb(nb_of(nb).and_then(|nb| neighbor_notebook(app_static(app), &nb, dir))))
}

fn current(nb: *mut GtkWidget) -> c_int {
    // SAFETY: a notebook
    unsafe { g::gtk_notebook_get_current_page(nb.cast()) }
}

fn set_current(nb: *mut GtkWidget, i: c_int) {
    // SAFETY: a notebook
    unsafe { g::gtk_notebook_set_current_page(nb.cast(), i) };
}

fn remove_tab(app: *mut AppData, t: *mut EditorTab) {
    // SAFETY: the app's list
    unsafe { crate::support::editor::list_remove(&(*app).editors, t) };
}

// ---------------------------------------------------------------------------

fn page_data() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started; widgets owned here
    unsafe {
        let p: *mut GtkWidget = glib::gobject_ffi::g_object_ref_sink(label_new("p").cast()).cast();
        assert_eq!(editor_page_is_movable(p), 0);
        assert_eq!(editor_page_is_movable(null_mut()), 0);
        editor_page_set_movable(p);
        assert_ne!(editor_page_is_movable(p), 0);
        assert!(editor_page_file(p).is_null());
        assert!(editor_page_file(null_mut()).is_null());
        editor_page_set_file(p, c"/a/b.c".as_ptr());
        assert_eq!(borrowed(editor_page_file(p)), Some("/a/b.c"));
        editor_page_set_file(p, std::ptr::null());
        assert!(editor_page_file(p).is_null());
        assert!(editor_page_layout_key(p).is_null());
        assert!(editor_page_layout_key(null_mut()).is_null());
        static KEY: &std::ffi::CStr = c"problems";
        editor_page_set_layout_key(p, KEY.as_ptr());
        assert!(editor_page_layout_key(p) == KEY.as_ptr()); // kept, not copied
        glib::gobject_ffi::g_object_unref(p.cast());
        #[cfg(have_vte)]
        {
            let term: *mut GtkWidget = glib::gobject_ffi::g_object_ref_sink(crate::support::vte_terminal::terminal_new().cast()).cast();
            assert_ne!(editor_page_is_movable(term), 0); // a terminal always moves
            glib::gobject_ffi::g_object_unref(term.cast());
        }
        // The notebook of a page: not of a widget inside one
        let nb: *mut GtkWidget = glib::gobject_ffi::g_object_ref_sink(g::gtk_notebook_new().cast()).cast();
        let page = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        let inner = label_new("inner");
        g::gtk_box_append(page.cast(), inner);
        g::gtk_notebook_append_page(nb.cast(), page, null_mut());
        assert!(nbw(editor_notebook_of_page(page)) == nb);
        assert!(editor_notebook_of_page(inner).is_null());
        glib::gobject_ffi::g_object_unref(nb.cast());
    }
}

fn notebooks() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        assert_eq!(n_notebooks(app), 0);
        // A new notebook: its setup, the hook, the tab drop
        editor_set_notebook_hook(Some(hook));
        HOOKED.set(0);
        let nb = panel_notebook(app);
        assert_eq!(borrowed(g::gtk_widget_get_name(nb)), Some("editor-notebook"));
        assert!(g::gtk_widget_get_hexpand(nb) != 0 && g::gtk_widget_get_vexpand(nb) != 0);
        assert_ne!(g::gtk_notebook_get_scrollable(nb.cast()), 0);
        assert_eq!(borrowed(g::gtk_notebook_get_group_name(nb.cast())), Some("editor-tabs"));
        assert_eq!(glib::gobject_ffi::g_object_get_data(nb.cast(), c"hooked".as_ptr()) as isize, 1);
        assert!(!glib::gobject_ffi::g_object_get_data(nb.cast(), c"tab-drop".as_ptr()).is_null());
        assert!(!glib::gobject_ffi::g_object_get_data((*app).notebook.ptr().cast(), c"tab-drop".as_ptr()).is_null());
        editor_set_notebook_hook(None);
        let nb2 = editor_notebook_new(app_static(app));
        glib::gobject_ffi::g_object_ref_sink(nb2.cast());
        assert_eq!(HOOKED.get(), 1);
        glib::gobject_ffi::g_object_unref(nb2.cast());
        // The switch-page handler connected (the real one: the tab shown is the
        // last focused one)
        page_new("x", nb);
        let ty = tab_new(app, "y", nb);
        (*app).set_last_focused(None);
        log_clear();
        set_current(nb, 1);
        assert!(crate::support::editor::raw((*app).last_focused()) == ty);
        assert_log("");
        g::gtk_notebook_remove_page(nb.cast(), 1);
        remove_tab(app, ty);
        (*app).set_last_focused(None);
        page_new("y", nb);
        // The tree: boxes and paneds walked, in order
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        let paned = g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL);
        let a = g::gtk_notebook_new();
        let b = g::gtk_notebook_new();
        g::gtk_paned_set_start_child(paned.cast(), a);
        g::gtk_paned_set_end_child(paned.cast(), b);
        g::gtk_box_append(bx.cast(), label_new("not one"));
        g::gtk_box_append(bx.cast(), paned);
        g::gtk_box_append((*app).editor_box.ptr().cast(), bx);
        let all = editor_get_all_notebooks(app_static(app));
        assert_eq!((*all).len, 3);
        let items = lookin::glib::ptr_array_items::<GtkWidget>(all.cast());
        assert!(items[0] == nb);
        assert!(items[1] == a);
        assert!(items[2] == b);
        glib::ffi::g_ptr_array_unref(all.cast());
        // Pages inside a notebook's page are not walked
        g::gtk_notebook_append_page(a.cast(), g::gtk_notebook_new(), null_mut());
        assert_eq!(n_notebooks(app), 3);
        // notebook_of_page
        let x = g::gtk_notebook_get_nth_page(nb.cast(), 0);
        assert!(nbw(editor_notebook_of_page(x)) == nb);
        assert!(editor_notebook_of_page((*app).tree_view.ptr()).is_null());
        assert!(editor_notebook_of_page((*app).left_vbox.ptr()).is_null()); // no notebook above
        let loose: *mut GtkWidget = glib::gobject_ffi::g_object_ref_sink(label_new("loose").cast()).cast();
        assert!(editor_notebook_of_page(loose).is_null());
        glib::gobject_ffi::g_object_unref(loose.cast());
    }
    world_free(&w);
}

fn target() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        assert!(nbw(editor_target_notebook(app)) == (*app).notebook.ptr());
        let a = panel_notebook(app);
        let b = panel_notebook(app);
        assert!(nbw(editor_target_notebook(app)) == a); // the first
        (*app).editor_notebook.set_ptr(b);
        assert!(nbw(editor_target_notebook(app)) == b);
        set_visible((*app).editor_box.ptr(), false); // hidden: the preview
        assert!(nbw(editor_target_notebook(app)) == (*app).notebook.ptr());
        set_visible((*app).editor_box.ptr(), true);
        // The tab last focused, while open
        let t = tab_new(app, "t", a);
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(t)));
        assert!(nbw(editor_target_notebook(app)) == a);
        assert!(nbw(editor_tab_notebook(app, t)) == a);
        (*t).nb.clear(); // no notebook: not it, kept
        assert!(nbw(editor_target_notebook(app)) == b);
        assert!(crate::support::editor::raw((*app).last_focused()) == t);
        assert!(nbw(editor_tab_notebook(app, t)) == b);
        (*t).nb.set_ptr(a);
        remove_tab(app, t); // closed: forgotten
        assert!(nbw(editor_target_notebook(app)) == b);
        assert!(crate::support::editor::raw((*app).last_focused()).is_null());
        (*app).editor_notebook.clear();
        assert!(nbw(editor_target_notebook(app)) == a);
        let preview = (*app).notebook.ptr();
        g::gtk_box_remove((*app).editor_box.ptr().cast(), a);
        g::gtk_box_remove((*app).editor_box.ptr().cast(), b);
        (*app).notebook.clear();
        assert!(editor_target_notebook(app).is_null());
        (*app).notebook.set_ptr(preview);
    }
    world_free(&w);
}

fn split() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let nb = panel_notebook(app);
    let sides: [(c_int, g::GtkOrientation, bool); 5] = [
        (PANE_ZONE_RIGHT, g::GTK_ORIENTATION_HORIZONTAL, false),
        (PANE_ZONE_LEFT, g::GTK_ORIENTATION_HORIZONTAL, true),
        (PANE_ZONE_BOTTOM, g::GTK_ORIENTATION_VERTICAL, false),
        (PANE_ZONE_TOP, g::GTK_ORIENTATION_VERTICAL, true),
        (PANE_ZONE_CENTER, g::GTK_ORIENTATION_VERTICAL, true),
    ];
    // SAFETY: the world's app and widgets
    unsafe {
        for (i, (side, orient, new_first)) in sides.into_iter().enumerate() {
            let par = parent(nb);
            let was_start = is_paned(par) && start_child(par) == nb;
            let made = editor_split_notebook(app, nb.cast(), side);
            assert!(!made.is_null());
            assert_eq!(borrowed(g::gtk_widget_get_name(made)), Some("editor-notebook"));
            let paned = parent(nb);
            assert!(is_paned(paned));
            assert!(parent(made) == paned);
            assert!(g::gtk_widget_get_hexpand(paned) != 0 && g::gtk_widget_get_vexpand(paned) != 0);
            assert_eq!(orientation(paned), orient);
            let p: *mut g::GtkPaned = paned.cast();
            assert!(g::gtk_paned_get_start_child(p) == if new_first { made } else { nb });
            assert!(g::gtk_paned_get_end_child(p) == if new_first { nb } else { made });
            assert!(g::gtk_paned_get_resize_start_child(p) != 0 && g::gtk_paned_get_resize_end_child(p) != 0);
            assert!(g::gtk_paned_get_shrink_start_child(p) != 0 && g::gtk_paned_get_shrink_end_child(p) != 0);
            // the paned took nb's place
            if i == 0 {
                assert!(parent(paned) == (*app).editor_box.ptr());
            } else if was_start {
                assert!(start_child(par) == paned);
            } else {
                assert!(end_child(par) == paned);
            }
        }
        assert_eq!(n_notebooks(app), 6);
        assert!(!editor_notebook_split(app_static(app), nb.cast(), 1).is_null());
        assert_eq!(orientation(parent(nb)), g::GTK_ORIENTATION_VERTICAL);
        assert!(start_child(parent(nb)) == nb);
        assert!(!editor_notebook_split(app_static(app), nb.cast(), 0).is_null());
        assert_eq!(orientation(parent(nb)), g::GTK_ORIENTATION_HORIZONTAL);
        // In no parent: nothing
        let loose: *mut GtkWidget = glib::gobject_ffi::g_object_ref_sink(g::gtk_notebook_new().cast()).cast();
        assert!(editor_split_notebook(app, loose.cast(), PANE_ZONE_RIGHT).is_null());
        glib::gobject_ffi::g_object_unref(loose.cast());
    }
    world_free(&w);
}

fn cleanup() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        // Ignored: the preview, NULL, no parent
        editor_cleanup_notebook(app, (*app).notebook.ptr());
        editor_cleanup_notebook(app, null_mut());
        assert!(parent((*app).notebook.ptr()) == (*app).viewer_box.ptr());
        let loose: *mut GtkWidget = glib::gobject_ffi::g_object_ref_sink(g::gtk_notebook_new().cast()).cast();
        editor_cleanup_notebook(app, loose);
        glib::gobject_ffi::g_object_unref(loose.cast());
        // In the box: removed, editor_notebook cleared
        let a = panel_notebook(app);
        (*app).editor_notebook.set_ptr(a);
        editor_cleanup_notebook(app, a);
        assert!(g::gtk_widget_get_first_child((*app).editor_box.ptr()).is_null());
        assert!((*app).editor_notebook.ptr().is_null());
        // In a paned in the box: the sibling takes the paned's place; the
        // focus kept; editor_notebook the first one left
        let a = panel_notebook(app);
        let t = tab_new(app, "t", a);
        let b = editor_split_notebook(app, a.cast(), PANE_ZONE_RIGHT);
        let c = editor_split_notebook(app, b.cast(), PANE_ZONE_BOTTOM);
        spin(30);
        g::gtk_widget_grab_focus((*t).view.ptr());
        (*app).editor_notebook.set_ptr(b);
        editor_cleanup_notebook(app, b); // in a paned in a paned
        let top = g::gtk_widget_get_first_child((*app).editor_box.ptr());
        assert!(is_paned(top));
        assert!(start_child(top) == a);
        assert!(end_child(top) == c);
        assert!((*app).editor_notebook.ptr() == a);
        assert!(focus(&w) == (*t).view.ptr());
        // the start child going, as the end child: the other kept
        let d = editor_split_notebook(app, c.cast(), PANE_ZONE_TOP);
        editor_cleanup_notebook(app, d);
        assert!(end_child(top) == c);
        (*app).editor_notebook.set_ptr(c);
        editor_cleanup_notebook(app, a);
        assert!(g::gtk_widget_get_first_child((*app).editor_box.ptr()) == c);
        assert!(g::gtk_widget_get_next_sibling(c).is_null());
        assert!((*app).editor_notebook.ptr() == c); // not the one removed
        // The focus in the notebook removed: none after
        let x = tab_new(app, "x", c);
        spin(20);
        g::gtk_widget_grab_focus((*x).view.ptr());
        assert!(focus(&w) == (*x).view.ptr());
        let _e = editor_split_notebook(app, c.cast(), PANE_ZONE_RIGHT);
        editor_cleanup_notebook(app, c);
        assert!(focus(&w).is_null());
    }
    world_free(&w);
}

fn visibility() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        // Nothing in the panel: hidden
        editor_update_panel_visibilities(app_static(app));
        assert!(!visible((*app).editor_box.ptr()));
        assert!(!(*app).editor_dedicated.get());
        assert!(!(&(*app).workspaces)[0].editor_dedicated.get());
        assert!(visible((*app).editor_paned.ptr())); // the preview shows
        assert_log("chrome;rebuilt;");
        // A tab there: shown
        let nb = panel_notebook(app);
        let t = tab_new(app, "t", nb);
        editor_update_panel_visibilities(app_static(app));
        assert!(visible((*app).editor_box.ptr()));
        assert!((*app).editor_dedicated.get());
        assert!((&(*app).workspaces)[0].editor_dedicated.get());
        assert!(!(&(*app).workspaces)[1].editor_dedicated.get());
        // a tab of the preview does not count
        (*t).nb.set_ptr((*app).notebook.ptr());
        editor_update_panel_visibilities(app_static(app));
        assert!(visible((*app).editor_box.ptr())); // its page is still there
        g::gtk_notebook_remove_page(nb.cast(), 0);
        (*t).nb.clear();
        editor_update_panel_visibilities(app_static(app));
        assert!(!visible((*app).editor_box.ptr()));
        // A page other than a tab keeps it
        page_new("term", nb);
        editor_update_panel_visibilities(app_static(app));
        assert!(visible((*app).editor_box.ptr()));
        g::gtk_notebook_remove_page(nb.cast(), 0);
        // A tab in a notebook outside the box counts
        (*t).nb.set_ptr(w.term_nb);
        (&mut (*app).workspaces)[0].editor_dedicated.set(false);
        (*app).current_ws.set(2); // no such workspace (two): its flags untouched
        editor_update_panel_visibilities(app_static(app));
        assert!((*app).editor_dedicated.get());
        assert!(!(&(*app).workspaces)[0].editor_dedicated.get());
        assert!(!(&(*app).workspaces)[2].editor_dedicated.get());
        (*t).nb.clear();
        (*app).current_ws.set(-1);
        editor_update_panel_visibilities(app_static(app));
        assert!(!(*app).editor_dedicated.get());
        (*app).current_ws.set(0);
        // The panel was all that showed: the explorer back, focused
        set_visible((*app).left_vbox.ptr(), false);
        set_visible((*app).viewer_box.ptr(), false);
        set_visible((*app).term_scroll.ptr(), false);
        log_clear();
        g::gtk_root_set_focus(w.win.cast(), null_mut());
        editor_update_panel_visibilities(app_static(app));
        assert!(visible((*app).left_vbox.ptr()));
        assert!((&(*app).workspaces)[0].files_vis.get());
        assert!(!(&(*app).workspaces)[1].files_vis.get());
        assert_ne!(app_layout_held(app_static(app)), 0);
        assert!(focus(&w) == (*app).tree_view.ptr());
        app_layout_release(app_static(app));
        spin(20);
        assert!(!visible((*app).editor_paned.ptr())); // neither preview nor panel
        assert_log("chrome;rebuilt;");
        // Not while a workspace switches; not when another panel shows
        let keep: [(bool, bool, bool, bool); 4] =
            [(true, false, false, false), (false, true, false, false), (false, false, true, false),
             (false, false, false, true)];
        for (switching, viewer, terms, left) in keep {
            set_visible((*app).left_vbox.ptr(), left);
            (&mut (*app).workspaces)[0].files_vis.set(false);
            (*app).switching_ws.set(switching);
            set_visible((*app).viewer_box.ptr(), viewer);
            set_visible((*app).term_scroll.ptr(), terms);
            editor_update_panel_visibilities(app_static(app));
            assert_eq!(visible((*app).left_vbox.ptr()), left);
            assert!(!(&(*app).workspaces)[0].files_vis.get());
            assert_eq!(app_layout_held(app_static(app)), 0);
            assert_eq!(visible((*app).editor_paned.ptr()), viewer);
        }
        (*app).switching_ws.set(false);
        // Without the boxes: no crash; the explorer box alone
        let viewer = (*app).viewer_box.ptr();
        let terms = (*app).term_scroll.ptr();
        let tree = (*app).tree_view.ptr();
        (*app).viewer_box.clear();
        (*app).term_scroll.clear();
        (*app).tree_view.clear();
        editor_update_panel_visibilities(app_static(app));
        assert!(visible((*app).left_vbox.ptr()));
        (*app).viewer_box.set_ptr(viewer);
        (*app).term_scroll.set_ptr(terms);
        (*app).tree_view.set_ptr(tree);
    }
    world_free(&w);
}

fn reordered() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        let nb = panel_notebook(app);
        let a = tab_new(app, "a", nb);
        let b = tab_new(app, "b", nb);
        (*a).nb.clear();
        (*b).nb.set_ptr((*app).notebook.ptr());
        g::gtk_notebook_reorder_child(nb.cast(), (*a).container.ptr(), 1);
        assert!((*a).nb.ptr() == nb);
        assert!((*b).nb.ptr() == nb);
        // NULL app or notebook, no tabs: nothing
        (*a).nb.clear();
        on_notebook_page_reordered(nb.cast(), (*a).container.ptr(), 0, null_mut());
        on_notebook_page_reordered(null_mut(), (*a).container.ptr(), 0, app.cast());
        assert!((*a).nb.ptr().is_null());
        let editors = std::mem::take(&mut *(*app).editors.borrow_mut());
        on_notebook_page_reordered(nb.cast(), (*a).container.ptr(), 0, app.cast());
        assert!((*a).nb.ptr().is_null());
        *(*app).editors.borrow_mut() = editors;
    }
    world_free(&w);
}

fn git_page() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        let nb = (*app).notebook.ptr();
        editor_after_current_removed(app, nb.cast(), 1); // no Git tab
        git_tab_init(app_static(app));
        let git: *mut GtkWidget = git_tab_page(app_static(app)).cast();
        assert!(!git.is_null());
        set_visible(git, true); // (hidden without a repository)
        page_new("x", (*app).notebook.ptr());
        let gp = g::gtk_notebook_page_num(nb.cast(), git);
        set_current(nb, gp);
        editor_after_current_removed(app, nb.cast(), 0);
        assert_eq!(current(nb), gp);
        let other = panel_notebook(app);
        editor_after_current_removed(app, other.cast(), 1);
        assert_eq!(current(nb), gp);
        editor_after_current_removed(app, nb.cast(), 1); // the Git tab came in front: the first page
        assert_eq!(current(nb), 0);
        set_current(nb, 2);
        editor_after_current_removed(app, nb.cast(), 1);
        assert_eq!(current(nb), 2);
        // Removing the current page in front of the Git tab
        let x = g::gtk_notebook_get_nth_page(nb.cast(), 2);
        set_current(nb, 2);
        editor_remove_page(app_static(app), x);
        assert_eq!(current(nb), 0);
        // Moving the current tab away from in front of it: the same
        let t = tab_new(app, "t", (*app).notebook.ptr());
        set_current(nb, g::gtk_notebook_page_num(nb.cast(), (*t).container.ptr()));
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(t), panel_notebook(app).cast(), -1, 1);
        assert_eq!(current(nb), 0);
    }
    world_free(&w);
}

fn move_tab() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        let a = panel_notebook(app);
        let b = panel_notebook(app);
        let t = tab_new(app, "t", a);
        let u = tab_new(app, "u", a);
        let v = tab_new(app, "v", b);
        spin(30);
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(t), null_mut(), -1, 1);
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(t), a.cast(), -1, 1);
        assert_pages(a, "t* u");
        log_clear();
        // Into b at 0: current there, focused, last focused; draggable
        set_current(a, 0);
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(t), b.cast(), 0, 1);
        assert_pages(a, "u*");
        assert_pages(b, "t* v");
        assert!((*t).nb.ptr() == b);
        assert!(crate::support::editor::raw((*app).last_focused()) == t);
        assert!(g::gtk_notebook_get_tab_label(b.cast(), (*t).container.ptr()) == (*t).tab_label.ptr());
        assert_ne!(g::gtk_notebook_get_tab_reorderable(b.cast(), (*t).container.ptr()), 0);
        assert_ne!(g::gtk_notebook_get_tab_detachable(b.cast(), (*t).container.ptr()), 0);
        spin(20);
        assert!(focus(&w) == (*t).view.ptr());
        assert!(log_now().ends_with("chrome;rebuilt;"));
        // Appended; the notebook left empty goes (cleanup)
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(u), b.cast(), -1, 1);
        assert_pages(b, "t v u*");
        assert_eq!(n_notebooks(app), 1);
        // Left empty without cleanup: kept
        let c = panel_notebook(app);
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(v), c.cast(), -1, 0);
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(t), c.cast(), -1, 0);
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(u), c.cast(), -1, 0);
        assert_eq!(n_notebooks(app), 2);
        assert_pages(b, "");
        assert_pages(c, "v t u*");
        // The preview left empty of tabs is never removed
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(t), (*app).notebook.ptr().cast(), -1, 1);
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(t), c.cast(), 1, 1);
        assert!(parent((*app).notebook.ptr()) == (*app).viewer_box.ptr());
        assert_pages(c, "v t* u");
        // Its notebook wrong: found in the preview
        set_current(c, 0);
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(v), (*app).notebook.ptr().cast(), -1, 1);
        (*v).nb.set_ptr(c);
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(v), b.cast(), -1, 1);
        assert_pages(b, "v*");
        assert_eq!(g::gtk_notebook_page_num((*app).notebook.ptr().cast(), (*v).container.ptr()), -1);
        // Not in its notebook nor the preview: nothing
        (*v).nb.set_ptr(c);
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(v), (*app).notebook.ptr().cast(), -1, 1);
        assert_pages(b, "v*");
        (*v).nb.set_ptr(b);
        // A tab not detachable is removed the same
        g::gtk_notebook_set_tab_detachable(b.cast(), (*v).container.ptr(), 0);
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(v), c.cast(), -1, 1);
        assert_pages(c, "t u v*");
        assert_eq!(n_notebooks(app), 1);
    }
    world_free(&w);
}

fn dedicated() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        let t = tab_new(app, "t", (*app).notebook.ptr());
        let u = tab_new(app, "u", (*app).notebook.ptr());
        let editors = std::mem::take(&mut *(*app).editors.borrow_mut());
        editor_move_tab_dedicated(app_static(app), None); // no current tab (no tab at all)
        *(*app).editors.borrow_mut() = editors;
        assert_eq!(n_notebooks(app), 0);
        // To the panel: its notebook made, the preview back on its first page;
        // the current tab (the real editor_current_tab(): the last focused)
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(t)));
        editor_move_tab_dedicated(app_static(app), None);
        assert!(!(*app).editor_notebook.ptr().is_null());
        assert!(parent((*app).editor_notebook.ptr()) == (*app).editor_box.ptr());
        assert_pages((*app).editor_notebook.ptr(), "t*");
        assert_pages((*app).notebook.ptr(), "preview* u");
        assert!(visible((*app).editor_box.ptr()));
        // The panel's first notebook when editor_notebook is unset
        let first = (*app).editor_notebook.ptr();
        (*app).editor_notebook.clear();
        editor_move_tab_dedicated(app_static(app), Some(&crate::support::editor::tab_rc(u)));
        assert_pages(first, "t u*");
        assert!((*app).editor_notebook.ptr().is_null());
        (*app).editor_notebook.set_ptr(first);
        // Back to the preview; the empty notebook goes
        editor_move_tab_dedicated(app_static(app), Some(&crate::support::editor::tab_rc(u)));
        editor_move_tab_dedicated(app_static(app), Some(&crate::support::editor::tab_rc(t)));
        assert_pages((*app).notebook.ptr(), "preview u t*");
        assert_eq!(n_notebooks(app), 0);
        assert!(!visible((*app).editor_box.ptr()));
        // No notebook at all: nothing
        (*t).nb.clear();
        let preview = (*app).notebook.ptr();
        (*app).notebook.clear();
        editor_move_tab_dedicated(app_static(app), Some(&crate::support::editor::tab_rc(t)));
        (*app).notebook.set_ptr(preview);
    }
    world_free(&w);
}

fn directions() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        let t = tab_new(app, "t", (*app).notebook.ptr());
        let u = tab_new(app, "u", (*app).notebook.ptr());
        spin(30);
        let editors = std::mem::take(&mut *(*app).editors.borrow_mut());
        editor_move_tab_direction(app_static(app), None, EDITOR_MOVE_RIGHT); // no current tab
        *(*app).editors.borrow_mut() = editors;
        // From the preview: toward it nothing, else the panel
        editor_move_tab_direction(app_static(app), Some(&crate::support::editor::tab_rc(t)), EDITOR_MOVE_LEFT);
        assert!((*t).nb.ptr() == (*app).notebook.ptr());
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(t)));
        editor_move_tab_direction(app_static(app), None, EDITOR_MOVE_UP);
        let a = (*app).editor_notebook.ptr();
        assert!((*t).nb.ptr() == a);
        // A lone tab of a notebook with no neighbour: no split
        editor_move_tab_direction(app_static(app), Some(&crate::support::editor::tab_rc(t)), EDITOR_MOVE_RIGHT);
        editor_move_tab_direction(app_static(app), Some(&crate::support::editor::tab_rc(t)), EDITOR_MOVE_DOWN);
        assert!((*t).nb.ptr() == a);
        assert!(parent(a) == (*app).editor_box.ptr());
        // Two tabs: split right, then the neighbour back left
        editor_move_tab_direction(app_static(app), Some(&crate::support::editor::tab_rc(u)), EDITOR_MOVE_RIGHT);
        assert!((*u).nb.ptr() == a);
        editor_move_tab_direction(app_static(app), Some(&crate::support::editor::tab_rc(t)), EDITOR_MOVE_RIGHT);
        let b = (*t).nb.ptr();
        assert!(b != a);
        let paned = parent(a);
        assert!(end_child(paned) == b);
        assert_eq!(orientation(paned), g::GTK_ORIENTATION_HORIZONTAL);
        spin(50);
        assert!(nbw(editor_neighbor_notebook(app, a.cast(), EDITOR_MOVE_RIGHT)) == b);
        assert!(nbw(editor_neighbor_notebook(app, b.cast(), EDITOR_MOVE_LEFT)) == a);
        assert!(editor_neighbor_notebook(app, a.cast(), EDITOR_MOVE_LEFT).is_null());
        assert!(editor_neighbor_notebook(app, a.cast(), EDITOR_MOVE_UP).is_null());
        assert!(editor_neighbor_notebook(app, a.cast(), EDITOR_MOVE_DOWN).is_null());
        assert!(nbw(editor_neighbor_notebook(app, (*app).notebook.ptr().cast(), EDITOR_MOVE_RIGHT)) == a); // from outside
        // Up and down: splits of b, the neighbours above and below
        let v = tab_new(app, "v", b);
        editor_move_tab_direction(app_static(app), Some(&crate::support::editor::tab_rc(v)), EDITOR_MOVE_UP);
        let c = (*v).nb.ptr();
        let vp = parent(c);
        assert_eq!(orientation(vp), g::GTK_ORIENTATION_VERTICAL);
        assert!(start_child(vp) == c);
        spin(50);
        assert!(nbw(editor_neighbor_notebook(app, b.cast(), EDITOR_MOVE_UP)) == c);
        assert!(nbw(editor_neighbor_notebook(app, c.cast(), EDITOR_MOVE_DOWN)) == b);
        editor_move_tab_direction(app_static(app), Some(&crate::support::editor::tab_rc(v)), EDITOR_MOVE_DOWN); // to the neighbour; c goes
        assert!((*v).nb.ptr() == b);
        assert_eq!(n_notebooks(app), 2);
        editor_move_tab_direction(app_static(app), Some(&crate::support::editor::tab_rc(v)), EDITOR_MOVE_DOWN); // split below
        let d = (*v).nb.ptr();
        assert!(end_child(parent(d)) == d);
        // Left past the last pane: into the preview
        spin(50);
        editor_move_tab_direction(app_static(app), Some(&crate::support::editor::tab_rc(u)), EDITOR_MOVE_LEFT);
        assert!((*u).nb.ptr() == (*app).notebook.ptr());
        // The preview on the right (swapped): right goes to it, left splits
        (&mut (*app).workspaces)[0].editor_first.set(true);
        editor_move_tab_direction(app_static(app), Some(&crate::support::editor::tab_rc(u)), EDITOR_MOVE_RIGHT);
        assert!((*u).nb.ptr() == (*app).notebook.ptr());
        editor_move_tab_direction(app_static(app), Some(&crate::support::editor::tab_rc(u)), EDITOR_MOVE_LEFT);
        assert!((*u).nb.ptr() != (*app).notebook.ptr());
    }
    world_free(&w);
}

fn pages() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        // Added: to a notebook (the preview's without the layout event)
        let p = page_new("p", null_mut());
        editor_add_page_to(app_static(app), null_mut(), p, null_mut());
        editor_add_page_to(app_static(app), (*app).notebook.ptr().cast(), null_mut(), null_mut());
        assert!(parent(p).is_null());
        log_clear();
        editor_add_page_to(app_static(app), (*app).notebook.ptr().cast(), p, label_new("p"));
        assert_pages((*app).notebook.ptr(), "preview p*");
        assert_ne!(g::gtk_notebook_get_tab_detachable((*app).notebook.ptr().cast(), p), 0);
        assert_log("chrome;rebuilt;"); // (no switch handler on this preview)
        let q: *mut GtkWidget = glib::gobject_ffi::g_object_ref_sink(label_new("q").cast()).cast();
        g::gtk_widget_set_name(q, c"q".as_ptr());
        let nb = panel_notebook(app);
        editor_add_page_to(app_static(app), nb.cast(), q, label_new("q"));
        assert_ne!(editor_page_is_movable(q), 0); // made movable
        assert!(log_now().starts_with("layout;"));
        // add_page: the panel's notebook (of the tab last used, else the
        // first, made when there is none)
        let r = page_new("r", null_mut());
        editor_add_page(app_static(app), null_mut(), null_mut());
        assert!(parent(r).is_null());
        editor_add_page(app_static(app), r, label_new("r"));
        assert_pages(nb, "q r*");
        assert!((*app).editor_notebook.ptr() == nb);
        let nb2 = editor_split_notebook(app, nb.cast(), PANE_ZONE_RIGHT);
        let t = tab_new(app, "t", nb2);
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(t)));
        editor_add_page(app_static(app), page_new("s", null_mut()), label_new("s"));
        assert_pages(nb2, "t s*");
        (*t).nb.set_ptr((*app).notebook.ptr()); // in the preview: not that one
        editor_add_page(app_static(app), page_new("s2", null_mut()), label_new("s2"));
        assert_pages(nb, "q r s2*");
        remove_tab(app, t); // closed: not that one
        (*t).nb.set_ptr(nb2);
        (*app).editor_notebook.clear();
        editor_add_page(app_static(app), page_new("s3", null_mut()), label_new("s3"));
        assert_pages(nb, "q r s2 s3*");
        crate::support::editor::list_push(&(*app).editors, t);
        // add_page_like_file: the target notebook; the preview shown
        (*app).set_last_focused(None);
        (*app).editor_notebook.clear();
        let f = page_new("f", null_mut());
        editor_add_page_like_file(app_static(app), f, label_new("f"));
        assert_pages(nb, "q r s2 s3 f*"); // the panel's first
        editor_add_page_like_file(app_static(app), null_mut(), null_mut());
        set_visible((*app).editor_box.ptr(), false);
        set_visible((*app).viewer_box.ptr(), false);
        log_clear();
        let gp = page_new("g", null_mut());
        editor_add_page_like_file(app_static(app), gp, label_new("g"));
        assert_pages((*app).notebook.ptr(), "preview p g*");
        assert!(visible((*app).viewer_box.ptr()));
        assert_ne!(app_layout_held(app_static(app)), 0);
        app_layout_release(app_static(app));
        assert!(log_now().ends_with("layout;chrome;rebuilt;"));
        assert!(visible((*app).editor_box.ptr())); // the panel's pages shown again
        set_visible((*app).editor_box.ptr(), false);
        log_clear();
        editor_add_page_like_file(app_static(app), page_new("h", null_mut()), label_new("h"));
        assert_eq!(log_now(), "chrome;rebuilt;"); // the preview shown already
        // No editor box: nothing
        let bx = (*app).editor_box.ptr();
        (*app).editor_box.clear();
        let none = page_new("none", null_mut());
        editor_add_page(app_static(app), none, null_mut());
        editor_add_page_like_file(app_static(app), none, null_mut());
        assert!(parent(none).is_null());
        (*app).editor_box.set_ptr(bx);
        set_visible((*app).editor_box.ptr(), true);
        // Moved: with its label, current, draggable
        let label = g::gtk_notebook_get_tab_label((*app).notebook.ptr().cast(), gp);
        editor_move_page_to(app_static(app), gp, nb2.cast(), 0);
        assert_pages(nb2, "g* t s");
        assert!(g::gtk_notebook_get_tab_label(nb2.cast(), gp) == label);
        assert_ne!(g::gtk_notebook_get_tab_reorderable(nb2.cast(), gp), 0);
        editor_move_page_to(app_static(app), gp, nb2.cast(), -1); // the same notebook: nothing
        editor_move_page_to(app_static(app), null_mut(), (*app).notebook.ptr().cast(), -1);
        editor_move_page_to(app_static(app), gp, null_mut(), -1);
        editor_move_page_to(app_static(app), none, nb2.cast(), -1); // in no notebook
        assert_pages(nb2, "g* t s");
        g::gtk_notebook_set_tab_detachable(nb2.cast(), gp, 0);
        editor_move_page_to(app_static(app), gp, (*app).notebook.ptr().cast(), -1);
        assert_pages((*app).notebook.ptr(), "preview p h g*");
        // Removed: the notebook left empty goes
        editor_remove_page(app_static(app), null_mut());
        editor_remove_page(app_static(app), none);
        editor_remove_page(app_static(app), gp);
        assert_pages((*app).notebook.ptr(), "preview p h*");
        g::gtk_notebook_set_tab_detachable(nb.cast(), q, 0);
        editor_remove_page(app_static(app), q);
        assert_pages(nb, "r s2 s3 f*");
        let only = page_new("only", null_mut());
        let nb3 = editor_split_notebook(app, nb2.cast(), PANE_ZONE_BOTTOM);
        editor_add_page_to(app_static(app), nb3.cast(), only, label_new("o"));
        assert_eq!(n_notebooks(app), 3);
        editor_remove_page(app_static(app), only);
        assert_eq!(n_notebooks(app), 2);
        g::gtk_notebook_remove_page((*app).notebook.ptr().cast(), 2);
        g::gtk_notebook_remove_page((*app).notebook.ptr().cast(), 1);
        editor_remove_page(app_static(app), g::gtk_notebook_get_nth_page((*app).notebook.ptr().cast(), 0));
        assert!(parent((*app).notebook.ptr()) == (*app).viewer_box.ptr()); // the preview stays
        glib::gobject_ffi::g_object_unref(q.cast());
    }
    world_free(&w);
}

fn other_pages() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        assert_eq!(editor_has_dockable_tabs(app_static(app)), 0);
        let fixed = label_new("fixed");
        g::gtk_widget_set_name(fixed, c"fixed".as_ptr());
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), fixed, null_mut()); // not movable
        assert_eq!(editor_has_dockable_tabs(app_static(app)), 0);
        let t = tab_new(app, "t", (*app).notebook.ptr());
        assert_ne!(editor_has_dockable_tabs(app_static(app)), 0); // a tab
        (*app).editors.borrow_mut().clear();
        assert_eq!(editor_has_dockable_tabs(app_static(app)), 0); // no tabs: its page is not movable
        page_new("a", (*app).notebook.ptr());
        page_new("b", (*app).notebook.ptr());
        assert_ne!(editor_has_dockable_tabs(app_static(app)), 0);
        crate::support::editor::list_set(&(*app).editors, &[t]);
        editor_page_set_movable((*t).container.ptr()); // still a tab: never taken
        // To the panel: the pages but the tabs; the preview on its first page
        set_current((*app).notebook.ptr(), 2);
        editor_move_other_pages(app_static(app), 1);
        let nb = (*app).editor_notebook.ptr();
        assert!(!nb.is_null());
        assert_pages(nb, "a b*");
        assert_pages((*app).notebook.ptr(), "preview* fixed t");
        (*app).editors.borrow_mut().clear();
        assert_ne!(editor_has_dockable_tabs(app_static(app)), 0); // in the panel
        crate::support::editor::list_set(&(*app).editors, &[t]);
        // Back: the panel's notebooks left empty go
        let nb2 = editor_split_notebook(app, nb.cast(), PANE_ZONE_RIGHT);
        page_new("c", nb2);
        let u = tab_new(app, "u", nb2);
        editor_move_other_pages(app_static(app), 0);
        assert_pages((*app).notebook.ptr(), "preview fixed t a b c*");
        assert_eq!(n_notebooks(app), 1);
        assert!((*u).nb.ptr() == nb2);
        // Nothing to move: the preview's page kept
        set_current((*app).notebook.ptr(), 1);
        editor_move_other_pages(app_static(app), 0);
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(u), (*app).notebook.ptr().cast(), -1, 1);
        set_current((*app).notebook.ptr(), 1);
        g::gtk_notebook_remove_page((*app).notebook.ptr().cast(), 5);
        g::gtk_notebook_remove_page((*app).notebook.ptr().cast(), 4);
        g::gtk_notebook_remove_page((*app).notebook.ptr().cast(), 3);
        editor_move_other_pages(app_static(app), 1);
        assert_eq!(current((*app).notebook.ptr()), 1);
        // No editor box: nothing
        page_new("d", (*app).notebook.ptr());
        let bx = (*app).editor_box.ptr();
        (*app).editor_box.clear();
        editor_move_other_pages(app_static(app), 1);
        (*app).editor_box.set_ptr(bx);
        assert_eq!(g::gtk_notebook_get_n_pages((*app).notebook.ptr().cast()), 5);
    }
    world_free(&w);
}

fn page_directions() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        let p = page_new("p", (*app).notebook.ptr());
        let t = tab_new(app, "t", (*app).notebook.ptr());
        let term = page_new("term", w.term_nb);
        let fixed = label_new("fixed");
        g::gtk_widget_set_name(fixed, c"fixed".as_ptr());
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), fixed, null_mut());
        spin(30);
        // Refused: NULL, a tab, not movable, in no notebook, the terminal panel
        assert_eq!(editor_move_page_direction(app_static(app), null_mut(), EDITOR_MOVE_RIGHT), 0);
        assert_eq!(editor_move_page_direction(app_static(app), (*t).container.ptr(), EDITOR_MOVE_RIGHT), 0);
        editor_page_set_movable((*t).container.ptr());
        assert_eq!(editor_move_page_direction(app_static(app), (*t).container.ptr(), EDITOR_MOVE_RIGHT), 0);
        assert_eq!(editor_move_page_direction(app_static(app), fixed, EDITOR_MOVE_RIGHT), 0);
        let loose = page_new("loose", null_mut());
        glib::gobject_ffi::g_object_ref_sink(loose.cast());
        assert_eq!(editor_move_page_direction(app_static(app), loose, EDITOR_MOVE_RIGHT), 0);
        glib::gobject_ffi::g_object_unref(loose.cast());
        assert_eq!(editor_move_page_direction(app_static(app), term, EDITOR_MOVE_RIGHT), 0);
        let bx = (*app).editor_box.ptr();
        (*app).editor_box.clear();
        assert_eq!(editor_move_page_direction(app_static(app), term, EDITOR_MOVE_RIGHT), 0);
        (*app).editor_box.set_ptr(bx);
        log_clear();
        // From the preview: toward it nothing (but handled)
        assert_ne!(editor_move_page_direction(app_static(app), p, EDITOR_MOVE_LEFT), 0);
        assert_pages((*app).notebook.ptr(), "preview* p t fixed");
        assert!(log_now().starts_with("layout;"));
        // Else into the panel, the preview on its first page (not the next)
        set_current((*app).notebook.ptr(), 1);
        assert_ne!(editor_move_page_direction(app_static(app), p, EDITOR_MOVE_UP), 0);
        let a = (*app).editor_notebook.ptr();
        assert_pages(a, "p*");
        assert_pages((*app).notebook.ptr(), "preview* t fixed");
        spin(20);
        assert!(focus(&w) == p);
        // Alone: no split; toward the preview: back into it, its notebook gone
        assert_ne!(editor_move_page_direction(app_static(app), p, EDITOR_MOVE_RIGHT), 0);
        assert_pages(a, "p*");
        assert_ne!(editor_move_page_direction(app_static(app), p, EDITOR_MOVE_LEFT), 0);
        assert_pages((*app).notebook.ptr(), "preview t fixed p*");
        assert_eq!(n_notebooks(app), 0);
        assert!(!visible((*app).editor_box.ptr()));
        // Two pages: splits, then to the neighbours
        assert_ne!(editor_move_page_direction(app_static(app), p, EDITOR_MOVE_DOWN), 0);
        let a = (*app).editor_notebook.ptr();
        let q = page_new("q", a);
        assert_ne!(editor_move_page_direction(app_static(app), q, EDITOR_MOVE_RIGHT), 0);
        let b = nbw(editor_notebook_of_page(q));
        assert!(b != a);
        assert_eq!(orientation(parent(b)), g::GTK_ORIENTATION_HORIZONTAL);
        page_new("r", b);
        assert_ne!(editor_move_page_direction(app_static(app), q, EDITOR_MOVE_UP), 0);
        let c = nbw(editor_notebook_of_page(q));
        assert!(start_child(parent(c)) == c);
        spin(50);
        assert_ne!(editor_move_page_direction(app_static(app), q, EDITOR_MOVE_DOWN), 0); // the neighbour; c goes
        assert!(nbw(editor_notebook_of_page(q)) == b);
        assert_eq!(n_notebooks(app), 2);
        assert_ne!(editor_move_page_direction(app_static(app), q, EDITOR_MOVE_DOWN), 0); // a split below
        let d = nbw(editor_notebook_of_page(q));
        assert!(end_child(parent(d)) == d);
        spin(50);
        assert_ne!(editor_move_page_direction(app_static(app), q, EDITOR_MOVE_LEFT), 0); // the neighbour a
        assert!(nbw(editor_notebook_of_page(q)) == a);
        // No preview notebook: left stays
        let preview = (*app).notebook.ptr();
        (*app).notebook.clear();
        spin(50);
        assert_ne!(editor_move_page_direction(app_static(app), q, EDITOR_MOVE_LEFT), 0);
        assert!(nbw(editor_notebook_of_page(q)) == a);
        (*app).notebook.set_ptr(preview);
    }
    world_free(&w);
}

// ---------------------------------------------------------------------------
// Drops (the module's own tab drag)
// ---------------------------------------------------------------------------

fn drag_gesture(nb: *mut GtkWidget) -> *mut c_void {
    let mut found: *mut c_void = null_mut();
    // SAFETY: the notebook's controllers (the gesture stays referenced by it)
    unsafe {
        let ctrls = g::gtk_widget_observe_controllers(nb);
        let mut i = 0;
        while i < gtk4::gio::ffi::g_list_model_get_n_items(ctrls) && found.is_null() {
            let c = gtk4::gio::ffi::g_list_model_get_item(ctrls, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_drag_get_type()) != 0 {
                found = c.cast();
            }
            glib::gobject_ffi::g_object_unref(c.cast());
            i += 1;
        }
        glib::gobject_ffi::g_object_unref(ctrls.cast());
    }
    found
}

fn point(x: f32, y: f32) -> gtk4::graphene::ffi::graphene_point_t {
    gtk4::graphene::ffi::graphene_point_t { x, y }
}

/// The tab of child in from pressed, dragged to (fx, fy) of to (fractions
/// of its size; fy < 0: its tab bar), released
fn drag(from: *mut GtkWidget, child: *mut GtkWidget, to: *mut GtkWidget, fx: f64, fy: f64) {
    let gst = drag_gesture(from);
    assert!(!gst.is_null());
    // SAFETY: the notebooks and their widgets; the drag signals take gdoubles
    unsafe {
        let tab = g::gtk_notebook_get_tab_label(from.cast(), child);
        // A page just added or moved: wait for its tab's layout (slow under load)
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while (g::gtk_widget_get_width(tab) == 0 || g::gtk_widget_get_height(to) == 0
            || g::gtk_widget_get_mapped(tab) == 0)
            && std::time::Instant::now() < end
        {
            spin(20);
        }
        let mut start = point(0.0, 0.0);
        let mut at = point(0.0, 0.0);
        let p = point(g::gtk_widget_get_width(tab) as f32 / 2.0, g::gtk_widget_get_height(tab) as f32 / 2.0);
        assert_ne!(g::gtk_widget_compute_point(tab, from, &p, &mut start), 0);
        let x = (fx * g::gtk_widget_get_width(to) as f64) as f32;
        let y = if fy < 0.0 { 10.0f32 } else { (fy * g::gtk_widget_get_height(to) as f64) as f32 };
        assert_ne!(g::gtk_widget_compute_point(to, from, &point(x, y), &mut at), 0);
        let emit = |sig: &std::ffi::CStr, a: f64, b: f64| {
            glib::gobject_ffi::g_signal_emit_by_name(gst.cast(), sig.as_ptr(), a, b);
        };
        emit(c"drag-begin", start.x as f64, start.y as f64);
        emit(c"drag-update", 0.0, 2.0);
        emit(c"drag-update", 0.0, 150.0); // away from the tab bar: the drag starts
        emit(c"drag-update", (at.x - start.x) as f64, (at.y - start.y) as f64);
        spin(20);
        emit(c"drag-end", (at.x - start.x) as f64, (at.y - start.y) as f64);
    }
    let refill = REFILL.get();
    if !refill.is_null() {
        page_new("refill", refill);
    }
    REFILL.set(null_mut());
    spin(20);
}

fn drops() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        let t = tab_new(app, "t", (*app).notebook.ptr());
        tab_new(app, "u", (*app).notebook.ptr());
        let a = panel_notebook(app);
        let v = tab_new(app, "v", a);
        spin(80);
        // A tab onto a notebook's page: moved into it
        drag((*app).notebook.ptr(), (*t).container.ptr(), a, 0.5, 0.5);
        assert_pages(a, "v t*");
        assert!((*t).nb.ptr() == a);
        // Onto the tab bar of its own notebook: reordered there
        drag(a, (*t).container.ptr(), a, 0.02, -1.0);
        assert_pages(a, "t* v");
        // Near an edge of the panel's notebook: a split, the tab in it
        drag(a, (*v).container.ptr(), a, 0.97, 0.5);
        let b = (*v).nb.ptr();
        assert!(b != a);
        assert!(end_child(parent(a)) == b);
        spin(50);
        // The last tab of a notebook dropped elsewhere: that notebook goes
        // after the drop
        drag(b, (*v).container.ptr(), a, 0.5, 0.5);
        assert_pages(a, "t v*");
        spin(50);
        assert_eq!(n_notebooks(app), 1);
        assert!(parent(a) == (*app).editor_box.ptr());
        // Its only tab near its own edge: nothing
        let c = editor_split_notebook(app, a.cast(), PANE_ZONE_BOTTOM);
        editor_move_tab_to(app_static(app), &crate::support::editor::tab_rc(v), c.cast(), -1, 1);
        spin(50);
        drag(c, (*v).container.ptr(), c, 0.97, 0.5);
        assert!((*v).nb.ptr() == c);
        assert_eq!(n_notebooks(app), 2);
        // Onto the preview: into it (no splits there)
        drag(c, (*v).container.ptr(), (*app).notebook.ptr(), 0.97, 0.5);
        assert!((*v).nb.ptr() == (*app).notebook.ptr());
        spin(50);
        assert_eq!(n_notebooks(app), 1);
        // A movable page: into a notebook, near an edge (a split), back on its
        // own tab bar; the source left empty goes
        let p = page_new("p", w.term_nb); // the terminal panel's: accepted
        spin(30);
        drag(w.term_nb, p, a, 0.5, 0.5);
        assert_pages(a, "t p*");
        assert!(focus(&w) == p);
        drag(a, p, a, 0.5, 0.97);
        let d = nbw(editor_notebook_of_page(p));
        assert!(d != a);
        assert!(end_child(parent(d)) == d);
        spin(50);
        drag(d, p, d, 0.5, 0.97); // alone: nothing
        assert!(nbw(editor_notebook_of_page(p)) == d);
        page_new("q", d);
        spin(30);
        drag(d, p, d, 0.9, -1.0); // the tab bar of its own: reordered
        assert_pages(d, "q p*");
        drag(d, p, (*app).notebook.ptr(), 0.5, 0.5);
        assert_pages((*app).notebook.ptr(), "preview u v p*");
        let q = g::gtk_notebook_get_nth_page(d.cast(), 0);
        REFILL.set(d); // not empty any more when its cleanup comes: kept
        drag(d, q, (*app).notebook.ptr(), 0.5, 0.5);
        spin(50);
        assert_eq!(n_notebooks(app), 2);
        let r = g::gtk_notebook_get_nth_page(d.cast(), 0);
        drag(d, r, (*app).notebook.ptr(), 0.5, 0.5);
        spin(50);
        assert_eq!(n_notebooks(app), 1);
        // A page neither a tab nor movable: not taken by another group, stays
        let fixed = label_new("fixed");
        g::gtk_widget_set_name(fixed, c"fixed".as_ptr());
        let other = g::gtk_notebook_new();
        g::gtk_notebook_set_group_name(other.cast(), c"other".as_ptr());
        g::gtk_box_append((*app).term_scroll.ptr().cast(), other);
        g::gtk_notebook_append_page(other.cast(), fixed, label_new("fixed"));
        g::gtk_notebook_append_page(other.cast(), label_new("second"), label_new("2"));
        g::gtk_notebook_set_tab_detachable(other.cast(), fixed, 1);
        editor_notebook_enable_tab_drop(app_static(app), other);
        spin(50);
        drag(other, fixed, a, 0.5, 0.5);
        assert!(nbw(editor_notebook_of_page(fixed)) == other);
    }
    world_free(&w);
}
