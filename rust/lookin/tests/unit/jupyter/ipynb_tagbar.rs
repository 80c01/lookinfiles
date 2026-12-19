//! ipynb_tagbar: the tagbar of a notebook tab made by hand
//! (support/ipynb_test_tab.rs), its cells beside it (the effects of the
//! tab's functions logged): hidden at first, shown with the headings read at
//! once, toggled (the focus in the list, then back in the current cell),
//! read again after a pause once changed, a row activated focusing its
//! cell, released (then every call does nothing). Needs a display.

use crate::support::display::no_display;
use crate::support::ipynb_test_tab::{build_cells, spin, tab, take_calls, IPYNB_TEST_DOC};
use crate::support::{setenv, Suite};
use glib::gobject_ffi as go;
use gtk4::ffi as g;
use lookin::jupyter::ipynb_doc::{ipynb_doc_insert_cell, ipynb_doc_remove_cell, ipynb_doc_set_source};
use lookin::jupyter::ipynb_tab_private::IpynbTab;
use lookin::jupyter::ipynb_tagbar::{ipynb_tagbar_timers, 
    ipynb_tagbar_changed, ipynb_tagbar_cursor_moved, ipynb_tagbar_has_focus, ipynb_tagbar_list, ipynb_tagbar_release, ipynb_tagbar_set_shown,
    ipynb_tagbar_shown, ipynb_tagbar_toggle, ipynb_tagbar_wrap,
};
use std::ffi::c_uint;

pub const SUITE: Suite = Suite {
    name: "ipynb_tagbar",
    display: true,
    init: Some(init),
    cases: &[("shown", shown), ("changed", changed), ("go_to", go_to), ("release", release)],
    ..Suite::BASE
};

// IPYNB_CELL_MARKDOWN of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::IPYNB_CELL_MARKDOWN;

fn init() {
    setenv("LANGUAGE", "C");
}

fn assert_calls(expected: &str) {
    assert_eq!(take_calls(), expected);
}

/// The tab with its cells beside the tagbar
unsafe fn tagbar_tab() -> (*mut IpynbTab, *mut g::GtkWidget) {
    unsafe {
        let (t, win) = tab(Some(IPYNB_TEST_DOC));
        go::g_object_ref((*t).scroll.get().cast());
        g::gtk_box_remove((*t).root.get().cast(), (*t).scroll.get());
        let scroll: gtk4::Widget = gtk4::glib::translate::from_glib_none((*t).scroll.get());
        let paned = ipynb_tagbar_wrap(&*t, &scroll);
        let paned: *mut g::GtkWidget = gtk4::glib::translate::ToGlibPtr::to_glib_none(&paned).0; // held by its parent below
        go::g_object_unref((*t).scroll.get().cast());
        assert!(go::g_type_check_instance_is_a(paned.cast(), g::gtk_paned_get_type()) != 0);
        g::gtk_widget_set_vexpand(paned, 1);
        g::gtk_box_prepend((*t).root.get().cast(), paned);
        assert!((*t).tagbar.borrow().is_some());
        (t, win)
    }
}

unsafe fn rows(t: *mut IpynbTab) -> c_uint {
    unsafe {
        let list = ipynb_tagbar_list(&*t);
        assert!(!list.is_null());
        gtk4::gio::ffi::g_list_model_get_n_items(g::gtk_list_view_get_model(list.cast()).cast())
    }
}

fn destroy(win: *mut g::GtkWidget) {
    // SAFETY: the case's window
    unsafe { g::gtk_window_destroy(win.cast()) };
}

fn shown() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; the tab of the case, live until its window goes
    unsafe {
        let (t, win) = tagbar_tab();
        spin(50);
        assert_eq!(ipynb_tagbar_shown(&*t), 0);
        assert!(ipynb_tagbar_list(&*t).is_null());
        assert_eq!(ipynb_tagbar_has_focus(&*t), 0);
        // Changes while hidden: nothing read yet
        ipynb_tagbar_changed(&*t);
        ipynb_tagbar_cursor_moved(&*t);
        spin(50);
        // Shown: the headings at once (# Title, ## Part under it)
        ipynb_tagbar_set_shown(&*t, 1);
        assert!(ipynb_tagbar_shown(&*t) != 0);
        assert_eq!(rows(t), 2);
        assert_eq!(ipynb_tagbar_has_focus(&*t), 0);
        assert_calls("");
        // Toggled: hidden, the focus back in the current cell; shown, the focus in the list
        (*t).current.set(3);
        ipynb_tagbar_toggle(&*t);
        assert_eq!(ipynb_tagbar_shown(&*t), 0);
        assert_calls("focus(3,0)");
        ipynb_tagbar_toggle(&*t);
        spin(50);
        assert!(ipynb_tagbar_shown(&*t) != 0);
        assert!(ipynb_tagbar_has_focus(&*t) != 0);
        assert_calls("");
        assert_eq!(rows(t), 2);
        ipynb_tagbar_release(&*t);
        destroy(win);
    }
}

fn changed() {
    if no_display() {
        return;
    }
    // SAFETY: as in shown()
    unsafe {
        let (t, win) = tagbar_tab();
        ipynb_tagbar_set_shown(&*t, 1);
        assert_eq!(rows(t), 2);
        // A heading added: read again after a pause, not at once
        ipynb_doc_insert_cell((*t).doc.get().cast(), 4, IPYNB_CELL_MARKDOWN as i32);
        ipynb_doc_set_source((*t).doc.get().cast(), 4, c"# End".as_ptr());
        build_cells(t);
        ipynb_tagbar_changed(&*t);
        spin(100);
        assert_eq!(rows(t), 2);
        let mut i = 0;
        while i < 300 && rows(t) != 3 {
            spin(10);
            i += 1;
        }
        assert_eq!(rows(t), 3);
        // Hidden: marked stale, read when shown again
        ipynb_tagbar_set_shown(&*t, 0);
        ipynb_doc_remove_cell((*t).doc.get().cast(), 4);
        ipynb_doc_remove_cell((*t).doc.get().cast(), 2);
        build_cells(t);
        ipynb_tagbar_changed(&*t);
        ipynb_tagbar_set_shown(&*t, 1);
        assert_eq!(rows(t), 1);
        // The cursor followed after a pause: the heading of the current cell selected
        (*t).current.set(1);
        ipynb_tagbar_cursor_moved(&*t);
        let sel = g::gtk_list_view_get_model(ipynb_tagbar_list(&*t).cast()) as *mut g::GtkSingleSelection;
        g::gtk_single_selection_set_selected(sel, g::GTK_INVALID_LIST_POSITION);
        let mut i = 0;
        while i < 300 && g::gtk_single_selection_get_selected(sel) != 0 {
            spin(10);
            i += 1;
        }
        assert_eq!(g::gtk_single_selection_get_selected(sel), 0);
        assert_calls("");
        ipynb_tagbar_release(&*t);
        destroy(win);
    }
}

fn go_to() {
    if no_display() {
        return;
    }
    // SAFETY: as in shown()
    unsafe {
        let (t, win) = tagbar_tab();
        g::gtk_window_set_default_size(win.cast(), 400, 120);
        ipynb_tagbar_set_shown(&*t, 1);
        spin(100);
        // ## Part (cell 2): focused, then at the top of the view
        go::g_signal_emit_by_name(ipynb_tagbar_list(&*t).cast(), c"activate".as_ptr(), 1 as c_uint);
        assert_calls("focus(2,0)");
        assert_eq!((*t).current.get(), 2);
        spin(100);
        let cell = g::gtk_widget_get_parent((*t).views.raw(2));
        let origin = gtk4::graphene::ffi::graphene_point_t { x: 0.0, y: 0.0 };
        let mut top = gtk4::graphene::ffi::graphene_point_t { x: 0.0, y: 0.0 };
        assert!(g::gtk_widget_compute_point(cell, (*t).cells_box.get(), &origin, &mut top) != 0);
        let adj = g::gtk_scrolled_window_get_vadjustment((*t).scroll.get().cast());
        let want = (top.y as f64).min(g::gtk_adjustment_get_upper(adj) - g::gtk_adjustment_get_page_size(adj));
        assert_eq!(g::gtk_adjustment_get_value(adj), want);
        assert!(want > 0.0);
        ipynb_tagbar_release(&*t);
        destroy(win);
    }
}

fn release() {
    if no_display() {
        return;
    }
    // SAFETY: as in shown()
    unsafe {
        let (t, win) = tagbar_tab();
        ipynb_tagbar_set_shown(&*t, 1);
        ipynb_tagbar_changed(&*t);
        ipynb_tagbar_cursor_moved(&*t);
        let tagbar = (*t).tagbar.borrow().as_ref().and_then(std::rc::Weak::upgrade).unwrap();
        assert!(ipynb_tagbar_timers(&*tagbar));
        ipynb_tagbar_release(&*t);
        // Its timers removed (the tagbar is freed with the widget)
        assert!(!ipynb_tagbar_timers(&*tagbar));
        drop(tagbar);
        assert!((*t).tagbar.borrow().is_none());
        assert_eq!(ipynb_tagbar_shown(&*t), 0);
        assert!(ipynb_tagbar_list(&*t).is_null());
        assert_eq!(ipynb_tagbar_has_focus(&*t), 0);
        ipynb_tagbar_toggle(&*t);
        ipynb_tagbar_set_shown(&*t, 0);
        ipynb_tagbar_changed(&*t);
        ipynb_tagbar_cursor_moved(&*t);
        ipynb_tagbar_release(&*t);
        spin(800); // no timer left on the tagbar
        assert_calls("");
        destroy(win);
    }
}
