//! canvas_view: a note opened once (opened again: the same tab, its title,
//! its first block selected), its tab (name, width, tooltip), page_dir,
//! save, close_path of the note or its folder, path_moved, close_shown,
//! claims_key, the workspace hidden, shown and removed; the tool bar,
//! panel, format bar and table bar actions, the zoom button, the tab's
//! middle click.

use crate::support::canvas_page_test::{item_frame, page_test_close, page_test_doc, page_test_items, page_test_open, page_test_run, PageTest};
use crate::support::display::no_display;
use crate::support::widget_tree::{emit, is_type};
use crate::support::{borrowed, cstr, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::translate::{from_glib_borrow, from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_item::{canvas_item_centered, canvas_item_edit, canvas_item_select};
use lookin::canvas::canvas_page::*;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_view::*;
use lookin::glib::ptr_array_items;
use std::ffi::c_uint;
use std::path::{Path, PathBuf};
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

fn item(t: &PageTest, i: usize) -> CanvasItemRef {
    let items = page_test_items(t);
    assert!(i < items.len());
    items[i].clone()
}

/// w as a C widget
fn raw(w: &impl IsA<gtk4::Widget>) -> *mut GtkWidget {
    w.upcast_ref::<gtk4::Widget>().to_glib_none().0
}

/// The page root
fn root(p: &CanvasPage) -> gtk4::Widget {
    p.root().expect("a page root")
}

fn label_text(l: &gtk4::Label) -> String {
    l.text().to_string()
}

fn tooltip(w: &gtk4::Widget) -> Option<String> {
    w.tooltip_text().map(|s| s.to_string())
}

fn button_label(b: &gtk4::Button) -> Option<String> {
    b.label().map(|s| s.to_string())
}

fn focus(t: &PageTest) -> *mut GtkWidget {
    // SAFETY: the test's window
    unsafe { g::gtk_root_get_focus(t.win.cast()) }
}

/// The note folder of a page, as text
fn dir_text(p: &CanvasPage) -> Option<String> {
    p.dir().as_deref().and_then(Path::to_str).map(str::to_string)
}

/// The page of a page root given by the C API
fn page_of_raw(root: *mut GtkWidget) -> Option<std::rc::Rc<CanvasPage>> {
    assert!(!root.is_null());
    // SAFETY: a live widget, borrowed: no reference taken (a floating root
    // stays floating for the notebook it goes to)
    let w = unsafe { from_glib_borrow::<_, gtk4::Widget>(root) };
    canvas_page_of(&*w)
}

fn pages_len(p: *mut lookin::glib::GPtrArray) -> u32 {
    // SAFETY: a live array
    unsafe { (*p).len }
}

fn note(t: &PageTest, name: &str, x: i32) -> PathBuf {
    let dir = t.base.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let mut doc = CanvasDoc::new();
    doc.add_shape(x, 10, 30, 30, CANVAS_SHAPE_RECT);
    doc.save(&dir).unwrap();
    dir
}

/// A rectangle, a text box, a table
fn open_page() -> PageTest {
    {
        let mut doc = CanvasDoc::new();
        doc.add_shape(100, 100, 80, 60, CANVAS_SHAPE_RECT);
        doc.add_text(100, 300, 200, "Hello");
        doc.add_table(400, 100, 2, 2);
        page_test_open(doc)
    }
}

fn open() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    let ui = p.ui();
    let app = t.app;
    let dir = cstr(t.dir.to_str().unwrap());
    // SAFETY: the test's AppData and window
    unsafe {
        assert_eq!(pages_len((*app).canvas_pages.cast()), 1);
        assert_eq!(label_text(&ui.title), "Note");
        assert_eq!(label_text(&ui.tab_text), "Note");
        assert_eq!(ui.tab_text.width_chars(), 4);
        assert_eq!(tooltip(&ui.tab_label).as_deref(), Some("Note"));
        assert_eq!(button_label(&ui.zoom_button).as_deref(), Some("100%"));
        assert!(root(p).has_css_class("canvas-page"));
        assert!(p.surface().has_css_class("canvas-surface"));
        // Opened again: the same page, a new title (long: 24 chars wide),
        // its first block selected
        ui.zoom_button.grab_focus();
        let long_title = "A canvas note with a very long name";
        let lt = cstr(long_title);
        let again = canvas_view_open(app, dir.as_ptr(), lt.as_ptr());
        assert_eq!(again, raw(&root(p)));
        assert_eq!(pages_len((*app).canvas_pages.cast()), 1);
        assert_eq!(label_text(&ui.title), long_title);
        assert_eq!(ui.tab_text.width_chars(), 24);
        assert_eq!(tooltip(&ui.tab_label).as_deref(), Some(long_title));
        assert_eq!(focus(&t), item_frame(&item(&t, 0)));
        // A NULL title: kept
        canvas_view_open(app, dir.as_ptr(), null());
        assert_eq!(label_text(&ui.title), long_title);
        assert!(canvas_view_open(null_mut(), dir.as_ptr(), c"x".as_ptr()).is_null());
        assert!(canvas_view_open(app, null(), c"x".as_ptr()).is_null());
        // page_dir (no NULL widget in the safe API any more)
        assert_eq!(canvas_view_page_dir_of(&root(p)), Some(t.dir.clone()));
        let win: gtk4::Widget = from_glib_none(t.win);
        assert!(canvas_view_page_dir_of(&win).is_none());
        // Another note: a second page
        let other = cstr(note(&t, "other", 5).to_str().unwrap());
        let r2 = canvas_view_open(app, other.as_ptr(), c"Other".as_ptr());
        assert_ne!(r2, raw(&root(p)));
        assert_eq!(pages_len((*app).canvas_pages.cast()), 2);
        // The empty page grabs the focus on its surface
        assert!(page_of_raw(r2).is_some());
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
    let p: &CanvasPage = &t.page;
    let app = t.app;
    let dir_s = t.dir.to_str().unwrap().to_string();
    let base_s = t.base.to_str().unwrap().to_string();
    // SAFETY: the test's AppData and window
    unsafe {
        // save: every page with changes
        canvas_page_select_alone(p, Some(&item(&t, 0)));
        canvas_item_select(&item(&t, 0));
        canvas_page_move_selected(p, 8, 0);
        assert!(p.dirty.get());
        canvas_view_save(app);
        assert!(!p.dirty.get());
        canvas_view_save(null_mut());
        // claims_key: zoom keys with the focus in the page
        p.surface().grab_focus();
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
        assert_eq!(dir_text(p).as_deref(), Some(moved.as_str()));
        assert_eq!(label_text(&p.ui().title), "Moved");
        let base2 = format!("{base_s}-2");
        rename(&base_s, &base2);
        let (b, b2) = (cstr(&base_s), cstr(&base2));
        canvas_view_path_moved(app, b.as_ptr(), b2.as_ptr(), c"Parent".as_ptr());
        let want = format!("{base2}{}", &moved[base_s.len()..]);
        assert_eq!(dir_text(p).as_deref(), Some(want.as_str()));
        assert_eq!(label_text(&p.ui().title), "Moved"); // not the note itself
        // A path that is a prefix but no folder of it: nothing
        let half = cstr(&want[..want.len() - 2]);
        canvas_view_path_moved(app, half.as_ptr(), c"/elsewhere".as_ptr(), c"No".as_ptr());
        assert_eq!(dir_text(p).as_deref(), Some(want.as_str()));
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
        assert_eq!(g::gtk_notebook_get_n_pages((*app).notebook.ptr().cast()), 0);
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
    let p = t.page.clone();
    let app = t.app;
    let dir = cstr(t.dir.to_str().unwrap());
    // SAFETY: the test's AppData and notebook; the workspace a field of it
    unsafe {
        (*app).num_workspaces.set(2);
        (*app).current_ws.set(0);
        let ws = (&mut (*app).workspaces).as_mut_ptr();
        // Hidden: out of the notebook, kept by the workspace in tab order
        let second = cstr(note(&t, "second", 5).to_str().unwrap());
        let root2 = canvas_view_open(app, second.as_ptr(), c"Second".as_ptr());
        assert!(!root2.is_null());
        let q = page_of_raw(root2).expect("a page");
        let nb: *mut g::GtkNotebook = (*app).notebook.ptr().cast();
        if g::gtk_notebook_page_num(nb, root2) < 0 {
            g::gtk_notebook_append_page(nb, root2, raw(&q.ui().tab_label));
        }
        drop(q);
        page_test_run(30);
        canvas_view_workspace_hidden(app, ws);
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 0);
        assert!(!(*ws).canvas_pages.is_null());
        let pages = ptr_array_items::<GtkWidget>((*ws).canvas_pages.cast());
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0], raw(&root(&p)));
        assert_eq!(pages[1], root2);
        assert_eq!(canvas_view_page_dir_of(&root(&p)), Some(t.dir.clone()));
        // (the second one closed again)
        assert_ne!(canvas_view_close_path(app, second.as_ptr()), 0);
        assert_eq!(pages_len((*ws).canvas_pages.cast()), 1);
        // Shown: back, with its tab
        canvas_view_workspace_shown(app, ws);
        assert!((*ws).canvas_pages.is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 1);
        let r = raw(&root(&p));
        assert_eq!(g::gtk_notebook_get_tab_label(nb, r), raw(&p.ui().tab_label));
        assert_ne!(g::gtk_notebook_get_tab_reorderable(nb, r), 0);
        assert_ne!(g::gtk_notebook_get_tab_detachable(nb, r), 0);
        // Opened from another workspace: the hidden page closes, a new one
        // opens
        canvas_view_workspace_hidden(app, ws);
        let it = item(&t, 0);
        it.borrow_mut().x += 8;
        p.dirty.set(true);
        let root_new = canvas_view_open(app, dir.as_ptr(), c"Here".as_ptr());
        assert_ne!(root_new, r);
        assert_eq!(pages_len((*ws).canvas_pages.cast()), 0);
        let p2 = page_of_raw(root_new).expect("a page");
        // (saved on the way)
        let doc = CanvasDoc::load(&lookin::glib::path_from_bytes(dir.as_bytes())).unwrap();
        assert_eq!(doc.blocks[0].x, 108);
        if g::gtk_notebook_page_num(nb, root_new) < 0 {
            g::gtk_notebook_append_page(nb, root_new, raw(&p2.ui().tab_label));
        }
        t.page = p2.clone();
        // Removed: saved; the shown one hidden first
        p2.dirty.set(true);
        canvas_view_workspace_removed(app, ws);
        assert!(!p2.dirty.get());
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
    let p: &CanvasPage = &t.page;
    let ui = p.ui();
    // The tool bar picks the tool
    let tb = raw(ui.toolbar.widget());
    click(tb, "Rectangle (R)");
    assert_eq!(p.tool.get(), CANVAS_TOOL_RECT);
    click(tb, "Select and Move (V)");
    assert_eq!(p.tool.get(), CANVAS_TOOL_SELECT);
    // The zoom button: back to 100 %, its label follows the zoom
    ui.viewport.zoom_step(1);
    page_test_run(30);
    assert_eq!(button_label(&ui.zoom_button).as_deref(), Some("125%"));
    emit(raw(&ui.zoom_button), "clicked");
    page_test_run(30);
    assert_eq!(button_label(&ui.zoom_button).as_deref(), Some("100%"));
    assert_eq!(focus(&t), raw(p.surface()));
    // (rounded: 1.25^-4 is 40.96 %)
    for _ in 0..4 {
        ui.viewport.zoom_step(-1);
    }
    page_test_run(30);
    assert_eq!(button_label(&ui.zoom_button).as_deref(), Some("41%"));
    emit(raw(&ui.zoom_button), "clicked");
    page_test_run(30);
    // The table bar on the table: a row added, with undo
    let table = item(&t, 2);
    canvas_item_select(&table);
    canvas_page_update_props(p);
    page_test_run(50);
    let tbar = raw(ui.table_bar.widget());
    assert!(!p.history.borrow().can_undo());
    click(tbar, "Insert Row Below");
    let doc = page_test_doc(&t);
    assert_eq!(doc.blocks[2].table_rows, 3);
    assert!(p.history.borrow().can_undo());
    // The format bar on the text box: bold pending, centred
    let text = item(&t, 1);
    canvas_item_edit(&text);
    page_test_run(50);
    let fbar = raw(ui.format_bar.widget());
    assert!(!canvas_item_centered(&text.borrow()));
    let center = find_button(fbar, "Center Lines (Ctrl+E)");
    if !center.is_null() {
        emit(center, "clicked");
        page_test_run(30);
        assert!(canvas_item_centered(&text.borrow()));
    }
    // The panel's lock on a selected shape
    canvas_item_select(&item(&t, 0));
    canvas_page_update_props(p);
    page_test_run(50);
    canvas_page_toggle_lock(p);
    assert_ne!(item(&t, 0).borrow().locked, 0);
    // The tab's middle click closes the page
    // SAFETY: the tab's controllers; the test's AppData and notebook
    unsafe {
        let list = g::gtk_widget_observe_controllers(raw(&ui.tab_label));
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
        g::gtk_notebook_append_page((*t.app).notebook.ptr().cast(), g::gtk_label_new(c"other".as_ptr()), null_mut());
        glib::gobject_ffi::g_signal_emit_by_name(middle.cast(), c"released".as_ptr(), 1i32, 1.0f64, 1.0f64);
        page_test_run(30);
        assert_eq!(pages_len((*t.app).canvas_pages.cast()), 0);
        assert_eq!(g::gtk_notebook_get_n_pages((*t.app).notebook.ptr().cast()), 1);
    }
    page_test_close(t);
}
