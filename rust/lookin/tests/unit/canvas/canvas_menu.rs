//! canvas_menu: the right click on the page (claimed) opens a menu on the
//! page root at that place with Paste (sensitive when there is something to
//! paste); Paste pastes there (zoomed too); the menu goes once closed;
//! nothing pasted on a page closed at the click; no menu on a closed page
//! or one with no note.

use crate::support::canvas_page_test::{page_test_close, page_test_doc, page_test_has_monitor, page_test_open, page_test_run, PageTest};
use crate::support::display::no_display;
use crate::support::widget_tree::{emit, has_class, is_type};
use crate::support::{borrowed, setenv, skip, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::graphene::ffi::graphene_point_t;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_viewport::canvas_viewport_zoom_step;
use lookin::glib::ptr_array_items;
use lookin::test_hooks;
use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "canvas_menu",
    display: true,
    cases: &[("menu", menu)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
    test_hooks::GESTURE_SET_STATE.set(Some(wrap_gesture_set_state));
}

// The states set on gestures (the hook of gtk_gesture_set_state()): a
// press made by hand has no sequence to set
thread_local! {
    static STATE_GESTURE: Cell<*mut c_void> = const { Cell::new(null_mut()) };
    static STATE_SET: Cell<i32> = const { Cell::new(-1) };
}

unsafe fn wrap_gesture_set_state(gesture: *mut c_void, state: i32) -> i32 {
    STATE_GESTURE.set(gesture);
    STATE_SET.set(state);
    // SAFETY: the gesture and state given to the hook
    unsafe { g::gtk_gesture_set_state(gesture.cast(), state) }
}

fn surface(t: &PageTest) -> *mut GtkWidget {
    // SAFETY: the test's page
    unsafe { (*t.page).surface }
}

fn root(t: &PageTest) -> *mut GtkWidget {
    // SAFETY: the test's page
    unsafe { (*t.page).root }
}

/// The right click gesture of the surface
fn right_click(t: &PageTest) -> *mut g::GtkGesture {
    let mut found: *mut g::GtkGesture = null_mut();
    // SAFETY: the surface's controllers
    unsafe {
        let list = g::gtk_widget_observe_controllers(surface(t));
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(list) {
            let c = gtk4::gio::ffi::g_list_model_get_item(list, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0
                && g::gtk_gesture_single_get_button(c.cast()) == gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as u32
            {
                assert!(found.is_null());
                found = c.cast();
            }
            glib::gobject_ffi::g_object_unref(c.cast());
        }
        glib::gobject_ffi::g_object_unref(list.cast());
    }
    assert!(!found.is_null());
    found
}

fn popovers(t: &PageTest) -> Vec<*mut GtkWidget> {
    let mut out = Vec::new();
    // SAFETY: the page root's children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(root(t));
        while !c.is_null() {
            if is_type(c, g::gtk_popover_get_type()) {
                out.push(c);
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    out
}

fn n_popovers(t: &PageTest) -> usize {
    popovers(t).len()
}

fn popover(t: &PageTest) -> *mut GtkWidget {
    popovers(t).first().copied().unwrap_or(null_mut())
}

fn find_type(w: *mut GtkWidget, ty: glib::ffi::GType) -> *mut GtkWidget {
    if is_type(w, ty) {
        return w;
    }
    // SAFETY: a live widget tree
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find_type(c, ty);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn press(t: &PageTest, x: f64, y: f64) {
    // SAFETY: the test's window and gesture; "pressed" takes an int and two
    // doubles
    unsafe {
        // A window with no focus at all makes GTK's popover warn when shown
        if g::gtk_root_get_focus(t.win.cast()).is_null() {
            g::gtk_widget_grab_focus(surface(t));
        }
        assert!(!g::gtk_root_get_focus(t.win.cast()).is_null());
        STATE_GESTURE.set(null_mut());
        STATE_SET.set(-1);
        glib::gobject_ffi::g_signal_emit_by_name(right_click(t).cast(), c"pressed".as_ptr(), 1i32, x, y);
    }
    page_test_run(50);
}

fn close_menu(t: &PageTest) {
    let pop = popover(t);
    if !pop.is_null() {
        // SAFETY: a live popover
        unsafe { g::gtk_popover_popdown(pop.cast()) };
    }
    page_test_run(100);
    assert_eq!(n_popovers(t), 0);
}

fn button_of(pop: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a type getter
    find_type(pop, unsafe { g::gtk_button_get_type() })
}

/// The place (x, y) of the surface on the page root, and where pop points
fn pointing(t: &PageTest, pop: *mut GtkWidget, x: f32, y: f32) -> (graphene_point_t, gtk4::gdk::ffi::GdkRectangle) {
    let at = graphene_point_t { x, y };
    let mut on_root = graphene_point_t { x: 0.0, y: 0.0 };
    let mut r = gtk4::gdk::ffi::GdkRectangle { x: 0, y: 0, width: 0, height: 0 };
    // SAFETY: the page's widgets, a live popover
    unsafe {
        assert_ne!(g::gtk_widget_compute_point(surface(t), root(t), &at, &mut on_root), 0);
        assert_ne!(g::gtk_popover_get_pointing_to(pop.cast(), &mut r), 0);
    }
    (on_root, r)
}

fn doc_blocks(t: &PageTest) -> (usize, Vec<(i32, i32, i32, Option<String>)>) {
    let doc = page_test_doc(t);
    // SAFETY: a document handed over, freed here
    unsafe {
        let b: Vec<_> = ptr_array_items::<CanvasBlock>((*doc).blocks)
            .iter()
            .map(|&b| ((*b).kind, (*b).x, (*b).y, borrowed((*b).text).map(str::to_string)))
            .collect();
        canvas_doc_free(doc);
        (b.len(), b)
    }
}

fn menu() {
    if no_display() {
        return;
    }
    let doc = canvas_doc_new();
    // SAFETY: a new document
    unsafe { canvas_doc_add_shape(doc, 100, 100, 50, 50, CANVAS_SHAPE_RECT) };
    let t = page_test_open(doc);
    // GTK 4.14 under Xvfb (GitHub CI) lays this popover out on no monitor
    // and fails a GDK assertion; 4.18 does not
    // SAFETY: GTK started
    if !page_test_has_monitor(&t) || unsafe { g::gtk_get_minor_version() } < 18 {
        skip("GTK older than 4.18, or the window is on no monitor");
        page_test_close(t);
        return;
    }
    let p = t.page;
    // SAFETY: the test's page and its widgets
    unsafe {
        let clip = g::gtk_widget_get_clipboard((*p).root);
        gtk4::gdk::ffi::gdk_clipboard_set_content(clip, null_mut());
        assert_eq!(n_popovers(&t), 0);
        // Nothing to paste: Paste greyed
        press(&t, 200.6, 150.4);
        assert_eq!(n_popovers(&t), 1);
        let pop = popover(&t);
        assert_ne!(g::gtk_widget_get_visible(pop), 0);
        assert_eq!(g::gtk_popover_get_has_arrow(pop.cast()), 0);
        assert_eq!(g::gtk_popover_get_position(pop.cast()), g::GTK_POS_BOTTOM);
        assert_eq!(g::gtk_widget_get_halign(pop), g::GTK_ALIGN_START);
        // The press claimed
        assert_eq!(STATE_GESTURE.get(), right_click(&t).cast());
        assert_eq!(STATE_SET.get(), g::GTK_EVENT_SEQUENCE_CLAIMED);
        // A column of items
        let column = g::gtk_popover_get_child(pop.cast());
        assert!(is_type(column, g::gtk_box_get_type()));
        assert_eq!(g::gtk_orientable_get_orientation(column.cast()), g::GTK_ORIENTATION_VERTICAL);
        assert_eq!(g::gtk_box_get_spacing(column.cast()), 0);
        // Pointing at the place, on the page root
        let (on_root, r) = pointing(&t, pop, 200.6, 150.4);
        assert_eq!(r.x, on_root.x as i32);
        assert_eq!(r.y, on_root.y as i32);
        assert_eq!(r.width, 1);
        assert_eq!(r.height, 1);
        let btn = button_of(pop);
        assert!(!btn.is_null());
        assert_eq!(g::gtk_widget_get_sensitive(btn), 0);
        assert_eq!(g::gtk_button_get_has_frame(btn.cast()), 0);
        let label = find_type(btn, g::gtk_label_get_type());
        assert_eq!(borrowed(g::gtk_label_get_text(label.cast())), Some("Paste"));
        assert_ne!(g::gtk_widget_get_hexpand(label), 0);
        assert_eq!(g::gtk_label_get_xalign(label.cast()), 0.0);
        assert_eq!(g::gtk_box_get_spacing(g::gtk_widget_get_parent(label).cast()), 24);
        let key = g::gtk_widget_get_next_sibling(label);
        assert_eq!(borrowed(g::gtk_label_get_text(key.cast())), Some("Ctrl+V"));
        assert!(has_class(key, "dim-label"));
        // Closed: taken off the page
        close_menu(&t);
        // Text to paste: Paste makes a text box at the place
        gtk4::gdk::ffi::gdk_clipboard_set_text(clip, c"from the menu".as_ptr());
        press(&t, 300.9, 220.2);
        let btn = button_of(popover(&t));
        assert_ne!(g::gtk_widget_get_sensitive(btn), 0);
        emit(btn, "clicked");
        page_test_run(300);
        assert_eq!(n_popovers(&t), 0);
        let (n, b) = doc_blocks(&t);
        assert_eq!(n, 2);
        assert_eq!(b[1], (CANVAS_BLOCK_TEXT, 300, 220, Some("from the menu".to_string())));
        // Zoomed: the place on the root follows the scale
        canvas_viewport_zoom_step((*p).viewport, 2);
        page_test_run(100);
        press(&t, 100.0, 80.0);
        let pop = popover(&t);
        let (on_root, r) = pointing(&t, pop, 100.0, 80.0);
        assert_eq!(r.x, on_root.x as i32);
        assert_eq!(r.y, on_root.y as i32);
        // Paste there: at the place on the page, not on the root
        emit(button_of(pop), "clicked");
        page_test_run(300);
        let (n, b) = doc_blocks(&t);
        assert_eq!(n, 3);
        assert_eq!(b[2].1, 100);
        assert_eq!(b[2].2, 80);
        press(&t, 100.0, 80.0);
        let pop = popover(&t);
        // Paste on a page closed at the click (open again before the read):
        // nothing
        let btn = button_of(pop);
        (*p).closed = 1;
        emit(btn, "clicked");
        (*p).closed = 0;
        page_test_run(300);
        assert_eq!(n_popovers(&t), 0);
        assert_eq!(doc_blocks(&t).0, 3);
        // A closed page, or one with no note: no menu
        (*p).closed = 1;
        press(&t, 100.0, 100.0);
        (*p).closed = 0;
        assert_eq!(n_popovers(&t), 0);
        assert_eq!(STATE_SET.get(), -1);
        let dir = (*p).dir;
        (*p).dir = null_mut();
        press(&t, 100.0, 100.0);
        (*p).dir = dir;
        assert_eq!(n_popovers(&t), 0);
    }
    page_test_close(t);
}
