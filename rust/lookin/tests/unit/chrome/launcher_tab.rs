//! launcher_tab, on the real editor: the Applications tab opens in the
//! notebook given, lists the applications (the web browser greyed out with
//! why when missing), filters them by label, description or id (case
//! ignored), moves the selection with the keys of the search field
//! (clamped), opens the selected application in its place (Enter, a click)
//! and closes on Escape or a middle click; workspaces hidden, shown and
//! removed; close_shown. Needs a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkNotebook, GtkSingleSelection, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::chrome::launcher_tab::*;
use lookin::core::app_types::{AppData, EditorTab, VirtualLayout};
use lookin::editor::editor_defs::{EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM};
use lookin::editor::editor_notebooks::editor_notebook_new;
use lookin::preview::browser::browser_available;
use crate::support::dialog::app_dialog_window_overlay_new;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "launcher_tab",
    display: true,
    cases: &[("list", list), ("open", open), ("workspaces", workspaces)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn init() {
    let dir = tmp_dir("test-launcher-tab-XXXXXX");
    setenv("XDG_DATA_HOME", dir.join("data").to_str().unwrap());
    setenv("XDG_CONFIG_HOME", dir.join("config").to_str().unwrap());
    setenv("LANGUAGE", "C");
    DIR.with(|d| *d.borrow_mut() = Some(dir));
}

fn fini() {
    if let Some(dir) = DIR.with(|d| d.borrow_mut().take()) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
}

fn find_type(root: *mut GtkWidget, t: glib::ffi::GType) -> *mut GtkWidget {
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(root.cast(), t) != 0 {
            return root;
        }
        let mut c = g::gtk_widget_get_first_child(root);
        while !c.is_null() {
            let f = find_type(c, t);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn settle() {
    let end = Instant::now() + Duration::from_millis(100);
    while Instant::now() < end {
        crate::support::iterate(false);
    }
}

fn world_new() -> World {
    // SAFETY: a zeroed AppData (as g_new0), set up as the C test does
    unsafe {
        let app = crate::support::app::app_new();
        (*app).num_workspaces.set(2);
        (*app).current_ws.set(0);
        (*app).default_editor_mode.set(EDITOR_MODE_NOTEPAD);
        (*app).settings_update(|s| s.update_preview = 1);
        (*app).text_view.set_ptr(g::gtk_text_view_new());
        (*app).buffer.set_ptr(gobject::g_object_ref(g::gtk_text_view_get_buffer((*app).text_view.ptr().cast()).cast()).cast());
        crate::support::app::with_notebook(app);
        let nb: *mut GtkNotebook = (*app).notebook.ptr().cast();
        g::gtk_notebook_append_page(nb, g::gtk_label_new(c"preview".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
        g::gtk_notebook_append_page(nb, g::gtk_label_new(c"other".as_ptr()), g::gtk_label_new(c"Other".as_ptr()));
        (*app).viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
        g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).text_view.ptr());
        (*app).editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(bx.cast(), (*app).viewer_box.ptr());
        g::gtk_box_append(bx.cast(), (*app).editor_box.ptr());
        let win = display::window(app_dialog_window_overlay_new(bx));
        g::gtk_window_set_default_size(win.cast(), 900, 700);
        (*app).window.set_ptr(win.cast());
        settle();
        World { app, win }
    }
}

fn world_free(w: &World) {
    // SAFETY: the world's AppData and window
    unsafe {
        for k in 0..(*w.app).num_workspaces.get() as usize {
            let ws = &mut (&mut (*w.app).workspaces)[k];
            if !ws.launcher_pages.is_null() {
                gffi::g_ptr_array_unref(ws.launcher_pages.cast());
                ws.launcher_pages = null_mut();
            }
        }
        g::gtk_window_destroy(w.win.cast());
    }
    settle();
    // app and its editor tabs leak: their views may still be bound
}

fn nb_of(app: *mut AppData) -> *mut GtkNotebook {
    // SAFETY: the world's AppData
    unsafe { (*app).notebook.ptr().cast() }
}

fn launcher_at(app: *mut AppData, i: c_int) -> *mut GtkWidget {
    // SAFETY: the world's notebook
    unsafe {
        let p = g::gtk_notebook_get_nth_page(nb_of(app), i);
        if !p.is_null() && g::gtk_widget_has_css_class(p, c"launcher".as_ptr()) != 0 { p } else { null_mut() }
    }
}

fn sel_of(page: *mut GtkWidget) -> *mut GtkSingleSelection {
    // SAFETY: the page's list view
    unsafe { g::gtk_list_view_get_model(find_type(page, g::gtk_list_view_get_type()).cast()).cast() }
}

fn n_items(sel: *mut GtkSingleSelection) -> c_uint {
    // SAFETY: a list model
    unsafe { gio::g_list_model_get_n_items(sel.cast()) }
}

fn selected(sel: *mut GtkSingleSelection) -> c_uint {
    // SAFETY: a single selection
    unsafe { g::gtk_single_selection_get_selected(sel) }
}

fn search_entry(page: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: GTK types
    find_type(page, unsafe { g::gtk_search_entry_get_type() })
}

fn type_in(page: *mut GtkWidget, text: &str) {
    let e = search_entry(page);
    let t = cstr(text);
    // SAFETY: the page's search entry, a C string
    unsafe {
        g::gtk_editable_set_text(e.cast(), t.as_ptr());
        gobject::g_signal_emit_by_name(e.cast(), c"search-changed".as_ptr());
    }
    settle();
}

fn press(page: *mut GtkWidget, key: c_uint, mods: c_uint) -> bool {
    let e = search_entry(page);
    let mut handled: gffi::gboolean = 0;
    // SAFETY: the entry's controllers; the key controller held during the
    // emission
    unsafe {
        let ctls = g::gtk_widget_observe_controllers(e);
        let mut found: *mut gobject::GObject = null_mut();
        let mut k = 0;
        while k < gio::g_list_model_get_n_items(ctls) && found.is_null() {
            let c = gio::g_list_model_get_item(ctls, k) as *mut gobject::GObject;
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                found = c;
            }
            gobject::g_object_unref(c);
            k += 1;
        }
        gobject::g_object_unref(ctls.cast());
        assert!(!found.is_null());
        gobject::g_object_ref(found);
        gobject::g_signal_emit_by_name(found, c"key-pressed".as_ptr(), key, 0 as c_uint, mods, &mut handled as *mut gffi::gboolean);
        gobject::g_object_unref(found);
    }
    settle();
    handled != 0
}

/// The title of the row at pos of the filtered list (the app's id)
fn id_at(page: *mut GtkWidget, pos: c_uint) -> String {
    // SAFETY: a model of string objects with more than pos items
    unsafe {
        let item = gio::g_list_model_get_item(sel_of(page).cast(), pos);
        let id = borrowed(g::gtk_string_object_get_string(item.cast())).unwrap().to_owned();
        gobject::g_object_unref(item.cast());
        id
    }
}

fn open_in(app: *mut AppData, nb: *mut GtkNotebook) {
    // SAFETY: NULL or the world's AppData, NULL or a notebook
    unsafe { launcher_tab_open(app, nb) };
}

fn n_pages(nb: *mut GtkNotebook) -> c_int {
    // SAFETY: a notebook
    unsafe { g::gtk_notebook_get_n_pages(nb) }
}

fn current(nb: *mut GtkNotebook) -> c_int {
    // SAFETY: a notebook
    unsafe { g::gtk_notebook_get_current_page(nb) }
}

fn list() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    open_in(app, nb_of(app));
    settle();
    let nb = nb_of(app);
    assert_eq!(n_pages(nb), 3);
    assert_eq!(current(nb), 2);
    let page = launcher_at(app, 2);
    assert!(!page.is_null());
    // SAFETY: the notebook and its page
    assert!(unsafe { g::gtk_notebook_get_tab_reorderable(nb, page) } != 0);
    let sel = sel_of(page);
    assert_eq!(n_items(sel), 8);
    assert_eq!(id_at(page, 0), "web");
    assert_eq!(selected(sel), 0);
    // The keys: clamped at both ends; with Ctrl: not the tab's
    assert!(press(page, gdk::GDK_KEY_Up as c_uint, 0));
    assert_eq!(selected(sel), 0);
    assert!(press(page, gdk::GDK_KEY_Page_Down as c_uint, 0));
    assert_eq!(selected(sel), 5);
    assert!(press(page, gdk::GDK_KEY_KP_Page_Down as c_uint, 0));
    assert_eq!(selected(sel), 7);
    assert!(press(page, gdk::GDK_KEY_KP_Up as c_uint, 0));
    assert_eq!(selected(sel), 6);
    assert!(!press(page, gdk::GDK_KEY_Down as c_uint, gdk::GDK_CONTROL_MASK));
    assert!(!press(page, gdk::GDK_KEY_a as c_uint, 0));
    assert_eq!(selected(sel), 6);
    // The filter: label, description, id; case and blanks ignored
    type_in(page, "  EMACS ");
    assert_eq!(n_items(sel), 1);
    assert_eq!(id_at(page, 0), "emacs");
    type_in(page, "empty");
    assert_eq!(n_items(sel), 5);
    assert_eq!(selected(sel), 0);
    type_in(page, "ipynb");
    assert_eq!(n_items(sel), 0);
    // SAFETY: the page's last child, a label
    unsafe {
        let empty = g::gtk_widget_get_last_child(page);
        assert!(g::gtk_widget_get_visible(empty) != 0);
        assert_eq!(borrowed(g::gtk_label_get_text(empty.cast())), Some("No application matches"));
        assert!(press(page, gdk::GDK_KEY_Down as c_uint, 0));
        type_in(page, "jupyter");
        assert!(g::gtk_widget_get_visible(empty) == 0);
    }
    assert_eq!(id_at(page, 0), "jupyter");
    // Escape closes it
    assert!(press(page, gdk::GDK_KEY_Escape as c_uint, 0));
    assert_eq!(n_pages(nb), 2);
    world_free(&w);
}

fn open() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let nb = nb_of(app);
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        g::gtk_notebook_set_current_page(nb, 0);
        launcher_tab_open(app, nb);
        settle();
        g::gtk_notebook_reorder_child(nb, launcher_at(app, 2), 1);
        // Enter on Vim: an editor tab in Vim mode takes the tab's place
        let page = launcher_at(app, 1);
        type_in(page, "vim");
        gobject::g_signal_emit_by_name(search_entry(page).cast(), c"activate".as_ptr());
        settle();
        assert_eq!(n_pages(nb), 3);
        assert!(launcher_at(app, 1).is_null());
        assert_eq!(gffi::g_list_length((*app).editors.cast()), 1);
        let tab = (*(*app).editors).data as *mut EditorTab;
        assert_eq!((*tab).mode.get(), EDITOR_MODE_VIM);
        assert_eq!(g::gtk_notebook_page_num(nb, (*tab).container.ptr()), 1);
        assert_eq!(current(nb), 1);
        // A click on Notepad, and on the web browser (left as it is without
        // a browser)
        launcher_tab_open(app, nb);
        settle();
        let page = launcher_at(app, 3);
        let list = find_type(page, g::gtk_list_view_get_type());
        gobject::g_signal_emit_by_name(list.cast(), c"activate".as_ptr(), 0 as c_uint);
        settle();
        assert!(launcher_at(app, 3) == page || browser_available() != 0);
        if browser_available() == 0 {
            gobject::g_signal_emit_by_name(list.cast(), c"activate".as_ptr(), 7 as c_uint);
            settle();
            assert_eq!(gffi::g_list_length((*app).editors.cast()), 2);
            assert!(launcher_at(app, 3).is_null());
            assert_eq!(current(nb), 3);
        }
        // An editor notebook: the tab goes there
        let enb = editor_notebook_new(app);
        g::gtk_box_append((*app).editor_box.ptr().cast(), enb);
        settle();
        launcher_tab_open(app, enb.cast());
        settle();
        assert_eq!(n_pages(enb.cast()), 1);
        assert!(g::gtk_widget_has_css_class(g::gtk_notebook_get_nth_page(enb.cast(), 0), c"launcher".as_ptr()) != 0);
        launcher_tab_open(null_mut(), nb);
        launcher_tab_open(app, null_mut());
    }
    world_free(&w);
}

fn ws(app: *mut AppData, i: usize) -> *mut VirtualLayout {
    // SAFETY: the world's AppData
    unsafe { &mut (&mut (*app).workspaces)[i] }
}

fn no_pages(app: *mut AppData) -> bool {
    // SAFETY: the world's AppData
    unsafe {
        let p = (*ws(app, 0)).launcher_pages;
        p.is_null() || (*p).len == 0
    }
}

fn close_shown(app: *mut AppData) -> bool {
    // SAFETY: NULL or the world's AppData
    unsafe { launcher_tab_close_shown(app) != 0 }
}

fn workspaces() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let nb = nb_of(app);
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        launcher_tab_open(app, nb);
        launcher_tab_open(app, nb);
        settle();
        assert_eq!(n_pages(nb), 4);
        // close_shown: the current one only, when the focus is in it or not
        g::gtk_widget_grab_focus((*app).text_view.ptr());
        g::gtk_notebook_set_current_page(nb, 0);
        settle();
        assert!(!close_shown(app));
        g::gtk_notebook_set_current_page(nb, 3);
        settle();
        assert!(close_shown(app));
        assert_eq!(n_pages(nb), 3);
        launcher_tab_open(app, nb);
        settle();
        // Hidden: both go aside; shown: back at their places
        launcher_tab_workspace_hidden(app, ws(app, 0));
        settle();
        assert_eq!(n_pages(nb), 2);
        assert_eq!((*(*ws(app, 0)).launcher_pages).len, 2);
        launcher_tab_workspace_shown(app, ws(app, 0));
        settle();
        assert_eq!(n_pages(nb), 4);
        assert!(!launcher_at(app, 2).is_null());
        assert!(!launcher_at(app, 3).is_null());
        assert!(no_pages(app));
        // Removed: another workspace's tabs only; the current workspace's tabs go
        launcher_tab_workspace_removed(app, ws(app, 1));
        assert_eq!(n_pages(nb), 4);
        launcher_tab_workspace_hidden(app, ws(app, 0));
        launcher_tab_workspace_removed(app, ws(app, 0));
        assert!(no_pages(app));
        launcher_tab_workspace_shown(app, ws(app, 0));
        settle();
        assert_eq!(n_pages(nb), 2);
        // A middle click on the label closes it
        launcher_tab_open(app, nb);
        settle();
        let label = g::gtk_notebook_get_tab_label(nb, launcher_at(app, 2));
        let ctls = g::gtk_widget_observe_controllers(label);
        for k in 0..gio::g_list_model_get_n_items(ctls) {
            let c = gio::g_list_model_get_item(ctls, k);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 {
                gobject::g_signal_emit_by_name(c.cast(), c"released".as_ptr(), 1 as c_int, 2.0f64, 2.0f64);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(ctls.cast());
        settle();
        assert_eq!(n_pages(nb), 2);
        assert!(!close_shown(null_mut()));
        launcher_tab_workspace_hidden(app, null_mut());
    }
    world_free(&w);
}
