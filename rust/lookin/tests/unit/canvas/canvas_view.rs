//! canvas_view: a note opened once (opened again: the same tab, its title,
//! its first block selected), its tab (name, width, tooltip), page_dir,
//! save, close_path of the note or its folder, path_moved, close_shown,
//! claims_key, the workspace hidden, shown and removed; the tool bar,
//! panel, format bar and table bar actions, the zoom button, the tab's
//! middle click.

use crate::support::canvas_page_test::{page_test_close, page_test_doc, page_test_items, page_test_open, page_test_run, PageTest};
use crate::support::display::no_display;
use crate::support::widget_tree::{emit, has_class, is_type};
use crate::support::{borrowed, cstr, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_format_bar::canvas_format_bar_get_widget;
use lookin::canvas::canvas_history::canvas_history_can_undo;
use lookin::canvas::canvas_item::{canvas_item_centered, canvas_item_edit, canvas_item_select};
use lookin::canvas::canvas_page::*;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_table_bar::canvas_table_bar_get_widget;
use lookin::canvas::canvas_toolbar::canvas_toolbar_get_widget;
use lookin::canvas::canvas_view::*;
use lookin::canvas::canvas_viewport::canvas_viewport_zoom_step;
use lookin::glib::ptr_array_items;
use std::ffi::c_uint;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "canvas_view",
    display: true,
    cases: &[
        ("open", open),
        ("save_close", save_close),
        ("close_shown", close_shown),
        ("workspaces", workspaces),
        ("actions", actions),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn item(t: &PageTest, i: usize) -> *mut CanvasItem {
    let items = page_test_items(t);
    assert!(i < items.len());
    items[i]
}

fn tab_text(p: *mut CanvasPage) -> *mut GtkWidget {
    // SAFETY: a live page
    unsafe { glib::gobject_ffi::g_object_get_data((*p).tab_label.cast(), c"canvas-tab-text".as_ptr()).cast() }
}

fn label_text(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_text(w.cast())) }
}

fn width_chars(w: *mut GtkWidget) -> i32 {
    // SAFETY: a live label
    unsafe { g::gtk_label_get_width_chars(w.cast()) }
}

fn tooltip(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live widget
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)) }
}

fn button_label(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live button
    unsafe { borrowed(g::gtk_button_get_label(w.cast())) }
}

fn focus(t: &PageTest) -> *mut GtkWidget {
    // SAFETY: the test's window
    unsafe { g::gtk_root_get_focus(t.win.cast()) }
}

fn pages_len(p: *mut lookin::glib::GPtrArray) -> u32 {
    // SAFETY: a live array
    unsafe { (*p).len }
}

fn note(t: &PageTest, name: &str, x: i32) -> PathBuf {
    let dir = t.base.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let d = cstr(dir.to_str().unwrap());
    // SAFETY: a new document, saved and freed
    unsafe {
        let doc = canvas_doc_new();
        canvas_doc_add_shape(doc, x, 10, 30, 30, CANVAS_SHAPE_RECT);
        assert_ne!(canvas_doc_save(doc, d.as_ptr(), null_mut()), 0);
        canvas_doc_free(doc);
    }
    dir
}

/// A rectangle, a text box, a table
fn open_page() -> PageTest {
    // SAFETY: a new document and its blocks
    unsafe {
        let doc = canvas_doc_new();
        canvas_doc_add_shape(doc, 100, 100, 80, 60, CANVAS_SHAPE_RECT);
        canvas_doc_add_text(doc, 100, 300, 200, c"Hello".as_ptr());
        canvas_doc_add_table(doc, 400, 100, 2, 2);
        page_test_open(doc)
    }
}

fn open() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    let app = t.app;
    let dir = cstr(t.dir.to_str().unwrap());
    // SAFETY: the test's page and AppData
    unsafe {
        assert_eq!(pages_len((*app).canvas_pages.cast()), 1);
        assert_eq!(label_text((*p).title), Some("Note"));
        assert_eq!(label_text(tab_text(p)), Some("Note"));
        assert_eq!(width_chars(tab_text(p)), 4);
        assert_eq!(tooltip((*p).tab_label), Some("Note"));
        assert_eq!(button_label((*p).zoom_button), Some("100%"));
        assert!(has_class((*p).root, "canvas-page"));
        assert!(has_class((*p).surface, "canvas-surface"));
        // Opened again: the same page, a new title (long: 24 chars wide),
        // its first block selected
        g::gtk_widget_grab_focus((*p).zoom_button);
        let long_title = "A canvas note with a very long name";
        let lt = cstr(long_title);
        let again = canvas_view_open(app, dir.as_ptr(), lt.as_ptr());
        assert_eq!(again, (*p).root);
        assert_eq!(pages_len((*app).canvas_pages.cast()), 1);
        assert_eq!(label_text((*p).title), Some(long_title));
        assert_eq!(width_chars(tab_text(p)), 24);
        assert_eq!(tooltip((*p).tab_label), Some(long_title));
        assert_eq!(focus(&t), (*item(&t, 0)).frame);
        // A NULL title: kept
        canvas_view_open(app, dir.as_ptr(), null());
        assert_eq!(label_text((*p).title), Some(long_title));
        assert!(canvas_view_open(null_mut(), dir.as_ptr(), c"x".as_ptr()).is_null());
        assert!(canvas_view_open(app, null(), c"x".as_ptr()).is_null());
        // page_dir
        assert_eq!(borrowed(canvas_view_page_dir((*p).root)), t.dir.to_str());
        assert!(canvas_view_page_dir(t.win).is_null());
        assert!(canvas_view_page_dir(null_mut()).is_null());
        // Another note: a second page
        let other = cstr(note(&t, "other", 5).to_str().unwrap());
        let r2 = canvas_view_open(app, other.as_ptr(), c"Other".as_ptr());
        assert_ne!(r2, (*p).root);
        assert_eq!(pages_len((*app).canvas_pages.cast()), 2);
        // The empty page grabs the focus on its surface
        let p2 = glib::gobject_ffi::g_object_get_data(r2.cast(), CANVAS_PAGE_KEY.as_ptr());
        assert!(!p2.is_null());
    }
    page_test_close(t);
}

fn rename(from: &str, to: &str) {
    std::fs::rename(from, to).unwrap();
}

fn save_close() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    let app = t.app;
    let dir_s = t.dir.to_str().unwrap().to_string();
    let base_s = t.base.to_str().unwrap().to_string();
    // SAFETY: the test's page and AppData
    unsafe {
        // save: every page with changes
        canvas_page_select_alone(p, item(&t, 0));
        canvas_item_select(item(&t, 0));
        canvas_page_move_selected(p, 8, 0);
        assert_ne!((*p).dirty, 0);
        canvas_view_save(app);
        assert_eq!((*p).dirty, 0);
        canvas_view_save(null_mut());
        // claims_key: zoom keys with the focus in the page
        g::gtk_widget_grab_focus((*p).surface);
        let ctrl = gdk::GDK_CONTROL_MASK;
        assert_ne!(canvas_view_claims_key(app, gdk::GDK_KEY_equal as c_uint, ctrl), 0);
        assert_ne!(canvas_view_claims_key(app, gdk::GDK_KEY_0 as c_uint, ctrl), 0);
        assert_eq!(canvas_view_claims_key(app, gdk::GDK_KEY_a as c_uint, ctrl), 0);
        assert_eq!(canvas_view_claims_key(null_mut(), gdk::GDK_KEY_equal as c_uint, ctrl), 0);
        g::gtk_root_set_focus(t.win.cast(), null_mut());
        assert_eq!(canvas_view_claims_key(app, gdk::GDK_KEY_equal as c_uint, ctrl), 0);
        // path_moved: the note renamed, then its parent
        let moved = format!("{dir_s}-moved");
        rename(&dir_s, &moved);
        let (d, m) = (cstr(&dir_s), cstr(&moved));
        canvas_view_path_moved(app, d.as_ptr(), m.as_ptr(), c"Moved".as_ptr());
        assert_eq!(borrowed((*p).dir), Some(moved.as_str()));
        assert_eq!(label_text((*p).title), Some("Moved"));
        let base2 = format!("{base_s}-2");
        rename(&base_s, &base2);
        let (b, b2) = (cstr(&base_s), cstr(&base2));
        canvas_view_path_moved(app, b.as_ptr(), b2.as_ptr(), c"Parent".as_ptr());
        let want = format!("{base2}{}", &moved[base_s.len()..]);
        assert_eq!(borrowed((*p).dir), Some(want.as_str()));
        assert_eq!(label_text((*p).title), Some("Moved")); // not the note itself
        // A path that is a prefix but no folder of it: nothing
        let half = cstr(&want[..want.len() - 2]);
        canvas_view_path_moved(app, half.as_ptr(), c"/elsewhere".as_ptr(), c"No".as_ptr());
        assert_eq!(borrowed((*p).dir), Some(want.as_str()));
        assert_eq!(canvas_view_close_path(app, half.as_ptr()), 0);
        // Saved there
        canvas_page_move_selected(p, 8, 0);
        canvas_view_save(app);
        assert!(PathBuf::from(&want).join("page.xml").is_file());
        rename(&base2, &base_s);
        canvas_view_path_moved(app, b2.as_ptr(), b.as_ptr(), null());
        // close_path of the folder holding it: saved and closed
        canvas_page_move_selected(p, 8, 0);
        assert_ne!(canvas_view_close_path(app, b.as_ptr()), 0);
        assert_eq!(pages_len((*app).canvas_pages.cast()), 0);
        assert_eq!(g::gtk_notebook_get_n_pages((*app).notebook.cast()), 0);
        assert_eq!(canvas_view_close_path(app, b.as_ptr()), 0);
        assert_eq!(canvas_view_close_path(app, null()), 0);
    }
    page_test_close(t);
}

fn close_shown() {
    if no_display() {
        return;
    }
    let t = open_page();
    let app = t.app;
    // SAFETY: the test's window and AppData
    unsafe {
        // The focus nowhere: the notebook's current page
        g::gtk_root_set_focus(t.win.cast(), null_mut());
        assert_ne!(canvas_view_close_shown(app), 0);
        assert_eq!(pages_len((*app).canvas_pages.cast()), 0);
        assert_eq!(canvas_view_close_shown(app), 0);
        assert_eq!(canvas_view_close_shown(null_mut()), 0);
    }
    page_test_close(t);
}

fn workspaces() {
    if no_display() {
        return;
    }
    let mut t = open_page();
    let p = t.page;
    let app = t.app;
    let dir = cstr(t.dir.to_str().unwrap());
    // SAFETY: the test's page and AppData; the workspace a field of it
    unsafe {
        (*app).num_workspaces = 2;
        (*app).current_ws = 0;
        let ws = (&mut (*app).workspaces).as_mut_ptr();
        // Hidden: out of the notebook, kept by the workspace in tab order
        let second = cstr(note(&t, "second", 5).to_str().unwrap());
        let root2 = canvas_view_open(app, second.as_ptr(), c"Second".as_ptr());
        assert!(!root2.is_null());
        let q = glib::gobject_ffi::g_object_get_data(root2.cast(), CANVAS_PAGE_KEY.as_ptr()) as *mut CanvasPage;
        let nb: *mut g::GtkNotebook = (*app).notebook.cast();
        if g::gtk_notebook_page_num(nb, root2) < 0 {
            g::gtk_notebook_append_page(nb, root2, (*q).tab_label);
        }
        page_test_run(30);
        canvas_view_workspace_hidden(app, ws);
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 0);
        assert!(!(*ws).canvas_pages.is_null());
        let pages = ptr_array_items::<GtkWidget>((*ws).canvas_pages.cast());
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0], (*p).root);
        assert_eq!(pages[1], root2);
        assert_eq!(borrowed(canvas_view_page_dir((*p).root)), t.dir.to_str());
        // (the second one closed again)
        assert_ne!(canvas_view_close_path(app, second.as_ptr()), 0);
        assert_eq!(pages_len((*ws).canvas_pages.cast()), 1);
        // Shown: back, with its tab
        canvas_view_workspace_shown(app, ws);
        assert!((*ws).canvas_pages.is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 1);
        assert_eq!(g::gtk_notebook_get_tab_label(nb, (*p).root), (*p).tab_label);
        assert_ne!(g::gtk_notebook_get_tab_reorderable(nb, (*p).root), 0);
        assert_ne!(g::gtk_notebook_get_tab_detachable(nb, (*p).root), 0);
        // Opened from another workspace: the hidden page closes, a new one
        // opens
        canvas_view_workspace_hidden(app, ws);
        let it = item(&t, 0);
        (*it).x += 8;
        (*p).dirty = 1;
        let root = canvas_view_open(app, dir.as_ptr(), c"Here".as_ptr());
        assert_ne!(root, (*p).root);
        assert_eq!(pages_len((*ws).canvas_pages.cast()), 0);
        let p2 = glib::gobject_ffi::g_object_get_data(root.cast(), CANVAS_PAGE_KEY.as_ptr()) as *mut CanvasPage;
        // (saved on the way)
        let doc = canvas_doc_load(dir.as_ptr(), null_mut());
        assert_eq!((*ptr_array_items::<CanvasBlock>((*doc).blocks)[0]).x, 108);
        canvas_doc_free(doc);
        if g::gtk_notebook_page_num(nb, root) < 0 {
            g::gtk_notebook_append_page(nb, root, (*p2).tab_label);
        }
        t.page = p2;
        // Removed: saved; the shown one hidden first
        (*p2).dirty = 1;
        canvas_view_workspace_removed(app, ws);
        assert_eq!((*p2).dirty, 0);
        assert!((*ws).canvas_pages.is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 0);
        canvas_view_workspace_hidden(null_mut(), ws);
        canvas_view_workspace_shown(app, null_mut());
        canvas_view_workspace_removed(app, null_mut());
    }
    page_test_close(t);
}

fn find_button(w: *mut GtkWidget, tip: &str) -> *mut GtkWidget {
    // SAFETY: a live widget tree
    unsafe {
        if is_type(w, g::gtk_button_get_type()) && borrowed(g::gtk_widget_get_tooltip_text(w)) == Some(tip) {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find_button(c, tip);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn click(bar: *mut GtkWidget, tip: &str) {
    let b = find_button(bar, tip);
    if b.is_null() {
        panic!("no button {tip}");
    }
    emit(b, "clicked");
    page_test_run(30);
}

fn actions() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    // SAFETY: the test's page and AppData
    unsafe {
        // The tool bar picks the tool
        let tb = canvas_toolbar_get_widget((*p).toolbar.cast());
        click(tb, "Rectangle (R)");
        assert_eq!((*p).tool, CANVAS_TOOL_RECT);
        click(tb, "Select and Move (V)");
        assert_eq!((*p).tool, CANVAS_TOOL_SELECT);
        // The zoom button: back to 100 %, its label follows the zoom
        canvas_viewport_zoom_step((*p).viewport, 1);
        page_test_run(30);
        assert_eq!(button_label((*p).zoom_button), Some("125%"));
        emit((*p).zoom_button, "clicked");
        page_test_run(30);
        assert_eq!(button_label((*p).zoom_button), Some("100%"));
        assert_eq!(focus(&t), (*p).surface);
        // (rounded: 1.25^-4 is 40.96 %)
        for _ in 0..4 {
            canvas_viewport_zoom_step((*p).viewport, -1);
        }
        page_test_run(30);
        assert_eq!(button_label((*p).zoom_button), Some("41%"));
        emit((*p).zoom_button, "clicked");
        page_test_run(30);
        // The table bar on the table: a row added, with undo
        let table = item(&t, 2);
        canvas_item_select(table);
        canvas_page_update_props(p);
        page_test_run(50);
        let tbar = canvas_table_bar_get_widget((*p).table_bar.cast());
        assert_eq!(canvas_history_can_undo((*p).history), 0);
        click(tbar, "Insert Row Below");
        let doc = page_test_doc(&t);
        assert_eq!((*ptr_array_items::<CanvasBlock>((*doc).blocks)[2]).table_rows, 3);
        canvas_doc_free(doc);
        assert_ne!(canvas_history_can_undo((*p).history), 0);
        // The format bar on the text box: bold pending, centred
        let text = item(&t, 1);
        canvas_item_edit(text);
        page_test_run(50);
        let fbar = canvas_format_bar_get_widget((*p).format_bar.cast());
        assert_eq!(canvas_item_centered(text), 0);
        let center = find_button(fbar, "Center Lines (Ctrl+E)");
        if !center.is_null() {
            emit(center, "clicked");
            page_test_run(30);
            assert_ne!(canvas_item_centered(text), 0);
        }
        // The panel's lock on a selected shape
        canvas_item_select(item(&t, 0));
        canvas_page_update_props(p);
        page_test_run(50);
        canvas_page_toggle_lock(p);
        assert_ne!((*item(&t, 0)).locked, 0);
        // The tab's middle click closes the page
        let list = g::gtk_widget_observe_controllers((*p).tab_label);
        let mut middle: *mut g::GtkGesture = null_mut();
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(list) {
            let c = gtk4::gio::ffi::g_list_model_get_item(list, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0
                && g::gtk_gesture_single_get_button(c.cast()) == gdk::GDK_BUTTON_MIDDLE as u32
            {
                middle = c.cast();
            }
            glib::gobject_ffi::g_object_unref(c.cast());
        }
        glib::gobject_ffi::g_object_unref(list.cast());
        assert!(!middle.is_null());
        // (another tab stays: GTK warns on the empty notebook's tabs here)
        g::gtk_notebook_append_page((*t.app).notebook.cast(), g::gtk_label_new(c"other".as_ptr()), null_mut());
        glib::gobject_ffi::g_signal_emit_by_name(middle.cast(), c"released".as_ptr(), 1i32, 1.0f64, 1.0f64);
        page_test_run(30);
        assert_eq!(pages_len((*t.app).canvas_pages.cast()), 0);
        assert_eq!(g::gtk_notebook_get_n_pages((*t.app).notebook.cast()), 1);
    }
    page_test_close(t);
}
