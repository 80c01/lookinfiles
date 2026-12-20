//! tab_drop, through its own tab drag (the Windows one,
//! LOOKIN_INTERNAL_TAB_DRAG=1 here): the drag gesture of a notebook called
//! as GTK would. A tab dropped on another notebook's page, on its tab bar
//! (the index, after fixed tabs), near an edge (a split), back on its own
//! page (nothing), refused by the accept function or by the groups; the
//! highlight while dragging, the window's cursor, the done function; a
//! fixed tab never dragged; the calls the module refuses. Needs a display:
//! skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, setenv, Suite};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkGesture, GtkNotebook, GtkWidget};
use gtk4::gio::ffi as gio;
use gtk4::graphene::ffi::graphene_point_t;
use lookin::widgets::tab_drop::*;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::rc::Rc;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "tab_drop",
    display: true,
    cases: &[
        ("drop_on_page", drop_on_page),
        ("tab_bar", tab_bar),
        ("split", split),
        ("refused", refused),
        ("refused_calls", refused_calls),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LOOKIN_INTERNAL_TAB_DRAG", "1");
}

struct World {
    win: *mut GtkWidget,
    overlay: *mut GtkWidget,
    nb: [*mut GtkWidget; 2],
    calls: Rc<RefCell<String>>,
    accept: Rc<Cell<bool>>,
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn nb_index(nbs: [*mut GtkWidget; 2], nb: &gtk4::Notebook) -> i32 {
    let nb: *mut GtkWidget = nb.upcast_ref::<gtk4::Widget>().as_ptr();
    if nb == nbs[0] {
        0
    } else if nb == nbs[1] {
        1
    } else {
        -1
    }
}

/// The accept function of the world: its accept flag
fn on_accept(w: &World) -> AcceptFn {
    let accept = w.accept.clone();
    Rc::new(move |_, _, _| accept.get())
}

fn add_page(nb: *mut GtkWidget, name: &str, fixed: bool) {
    let n = cstr(name);
    // SAFETY: a notebook, a C string
    unsafe {
        let page = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_widget_set_name(page, n.as_ptr());
        let label = g::gtk_label_new(n.as_ptr());
        g::gtk_widget_set_size_request(label, 60, -1);
        g::gtk_notebook_append_page(nb.cast(), page, label);
        g::gtk_notebook_set_tab_detachable(nb.cast(), page, (!fixed) as c_int);
    }
}

fn world(can_split: bool, group1: &str) -> Box<World> {
    let mut w = Box::new(World { win: null_mut(), overlay: null_mut(), nb: [null_mut(); 2], calls: Rc::default(), accept: Rc::new(Cell::new(true)) });
    let group1 = cstr(group1);
    // SAFETY: GTK initialized; the World boxed (its address the drop data)
    unsafe {
        let row = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        for i in 0..2 {
            w.nb[i] = g::gtk_notebook_new();
            g::gtk_widget_set_size_request(w.nb[i], 400, 300);
            g::gtk_notebook_set_group_name(w.nb[i].cast(), if i == 0 { c"g".as_ptr() } else { group1.as_ptr() });
            g::gtk_box_append(row.cast(), w.nb[i]);
        }
        add_page(w.nb[0], "a", false);
        add_page(w.nb[0], "b", false);
        add_page(w.nb[1], "fixed", true);
        add_page(w.nb[1], "c", false);
        add_page(w.nb[1], "d", false);
        let nbs = w.nb;
        for i in 0..2 {
            let calls = w.calls.clone();
            let on_drop: DropFn = Rc::new(move |target, child, zone, index| {
                let s = format!("drop {} {} zone {zone} index {index};", nb_index(nbs, target), child.widget_name());
                calls.borrow_mut().push_str(&s);
            });
            let calls = w.calls.clone();
            let on_done: DoneFn = Rc::new(move |source| calls.borrow_mut().push_str(&format!("done {};", nb_index(nbs, source))));
            let nb: gtk4::Notebook = glib::translate::from_glib_none(w.nb[i].cast::<GtkNotebook>());
            attach(&nb, can_split, on_drop, Some(on_done));
        }
        w.overlay = g::gtk_overlay_new();
        g::gtk_overlay_set_child(w.overlay.cast(), row);
        w.win = display::window(w.overlay);
    }
    spin(50);
    w
}

fn world_free(w: Box<World>) {
    // SAFETY: the world's window
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(20);
}

fn drag_gesture(nb: *mut GtkWidget) -> *mut GtkGesture {
    let mut found: *mut GtkGesture = null_mut();
    // SAFETY: the controllers of a live notebook (kept by it)
    unsafe {
        let ctrls = g::gtk_widget_observe_controllers(nb);
        let mut i = 0;
        while i < gio::g_list_model_get_n_items(ctrls) && found.is_null() {
            let c = gio::g_list_model_get_item(ctrls, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_drag_get_type()) != 0 {
                found = c.cast();
            }
            gobject::g_object_unref(c.cast());
            i += 1;
        }
        gobject::g_object_unref(ctrls.cast());
    }
    found
}

fn tab_of(nb: *mut GtkWidget, i: c_int) -> *mut GtkWidget {
    // SAFETY: a notebook with page i
    unsafe { g::gtk_notebook_get_tab_label(nb.cast(), g::gtk_notebook_get_nth_page(nb.cast(), i)) }
}

fn compute(from: *mut GtkWidget, to: *mut GtkWidget, x: f32, y: f32) -> graphene_point_t {
    let p = graphene_point_t { x, y };
    let mut out = graphene_point_t { x: 0.0, y: 0.0 };
    // SAFETY: two widgets of the same window
    assert!(unsafe { g::gtk_widget_compute_point(from, to, &p, &mut out) } != 0);
    out
}

/// The center of widget in nb's coordinates
fn center_in(widget: *mut GtkWidget, nb: *mut GtkWidget) -> graphene_point_t {
    // SAFETY: a live widget
    let (w, h) = unsafe { (g::gtk_widget_get_width(widget), g::gtk_widget_get_height(widget)) };
    compute(widget, nb, w as f32 / 2.0, h as f32 / 2.0)
}

fn emit2(g: *mut GtkGesture, signal: &std::ffi::CStr, x: f64, y: f64) {
    // SAFETY: a drag gesture; its drag signals take two doubles
    unsafe { gobject::g_signal_emit_by_name(g.cast(), signal.as_ptr(), x, y) };
}

/// Tab i of nb[from] pressed, dragged to (x, y) of nb[to]; whether the
/// highlight was seen there before the release
fn drag(w: &World, from: usize, i: c_int, to: usize, x: f64, y: f64) -> bool {
    let g = drag_gesture(w.nb[from]);
    let start = center_in(tab_of(w.nb[from], i), w.nb[from]);
    let at = compute(w.nb[to], w.nb[from], x as f32, y as f32);
    emit2(g, c"drag-begin", start.x as f64, start.y as f64);
    emit2(g, c"drag-update", 0.0, 2.0); // still on the tab bar: nothing yet
    emit2(g, c"drag-update", (at.x - start.x) as f64, (at.y - start.y) as f64);
    spin(20);
    // SAFETY: the overlay; the indicator NULL or a widget
    let shown = unsafe {
        let ind = gobject::g_object_get_data(w.overlay.cast(), c"tab-drop-indicator".as_ptr()) as *mut GtkWidget;
        !ind.is_null() && g::gtk_widget_get_visible(ind) != 0
    };
    emit2(g, c"drag-end", (at.x - start.x) as f64, (at.y - start.y) as f64);
    spin(20);
    shown
}

fn take(w: &mut World) -> String {
    std::mem::take(&mut *w.calls.borrow_mut())
}

fn drop_on_page() {
    if no_display() {
        return;
    }
    let mut w = world(false, "g");
    let shown = drag(&w, 0, 1, 1, 200.0, 200.0);
    assert!(shown);
    assert_eq!(take(&mut w), "drop 1 b zone 0 index -1;done 0;");
    // Near an edge without splits: into the notebook all the same
    drag(&w, 0, 0, 1, 6.0, 200.0);
    assert_eq!(*w.calls.borrow(), "drop 1 a zone 0 index -1;done 0;");
    // The cursor given back, the highlight hidden
    // SAFETY: the world's window and overlay
    unsafe {
        assert!(g::gtk_widget_get_cursor(w.win).is_null());
        let ind = gobject::g_object_get_data(w.overlay.cast(), c"tab-drop-indicator".as_ptr()) as *mut GtkWidget;
        assert!(g::gtk_widget_get_visible(ind) == 0);
    }
    world_free(w);
}

fn tab_bar() {
    if no_display() {
        return;
    }
    let mut w = world(true, "g");
    // Before the fixed tab: after it
    let fixed = center_in(tab_of(w.nb[1], 0), w.nb[1]);
    drag(&w, 0, 0, 1, fixed.x as f64 - 20.0, fixed.y as f64);
    assert_eq!(take(&mut w), "drop 1 a zone 0 index 1;done 0;");
    // Past the last tab: at the end
    let last = center_in(tab_of(w.nb[1], 2), w.nb[1]);
    drag(&w, 0, 0, 1, last.x as f64 + 25.0, last.y as f64);
    assert_eq!(take(&mut w), "drop 1 a zone 0 index 3;done 0;");
    // Along its own tab bar: never away from it, no drag of ours
    // (GtkNotebook's own reordering)
    let c = center_in(tab_of(w.nb[1], 2), w.nb[1]);
    drag(&w, 1, 1, 1, c.x as f64 + 25.0, c.y as f64);
    assert_eq!(*w.calls.borrow(), "");
    // From its page area back onto its own tab bar, after the next tab:
    // one less (its slot left first)
    let g = drag_gesture(w.nb[1]);
    let start = center_in(tab_of(w.nb[1], 1), w.nb[1]);
    emit2(g, c"drag-begin", start.x as f64, start.y as f64);
    emit2(g, c"drag-update", 0.0, 150.0); // away: the drag starts
    emit2(g, c"drag-update", (c.x + 25.0 - start.x) as f64, 0.0);
    // SAFETY: the world's window, its cursor set while dragging
    assert_eq!(unsafe { borrowed(gtk4::gdk::ffi::gdk_cursor_get_name(g::gtk_widget_get_cursor(w.win))) }, Some("grabbing"));
    emit2(g, c"drag-end", (c.x + 25.0 - start.x) as f64, 0.0);
    assert_eq!(take(&mut w), "drop 1 c zone 0 index 2;done 1;");
    // Back on the left half of its own tab: where it was, nothing
    // SAFETY: the second notebook
    let at = unsafe { g::gtk_notebook_page_num(w.nb[1].cast(), g::gtk_notebook_get_nth_page(w.nb[1].cast(), 2)) };
    let own = center_in(tab_of(w.nb[1], at), w.nb[1]);
    emit2(g, c"drag-begin", own.x as f64, own.y as f64);
    emit2(g, c"drag-update", 0.0, 150.0);
    emit2(g, c"drag-update", -10.0, 0.0);
    emit2(g, c"drag-end", -10.0, 0.0);
    assert_eq!(*w.calls.borrow(), "done 1;");
    world_free(w);
}

fn split() {
    if no_display() {
        return;
    }
    let mut w = world(true, "g");
    let shown = drag(&w, 0, 0, 1, 6.0, 200.0); // the left edge of the page
    assert!(shown);
    assert_eq!(take(&mut w), "drop 1 a zone 1 index -1;done 0;");
    // Back on its own page, in the middle: nothing moves
    let shown = drag(&w, 0, 0, 0, 200.0, 200.0);
    assert!(!shown);
    assert_eq!(take(&mut w), "done 0;");
    // Near its own edge: a split of its notebook (two pages there)
    drag(&w, 0, 0, 0, 394.0, 200.0);
    assert_eq!(*w.calls.borrow(), "drop 0 a zone 2 index -1;done 0;");
    world_free(w);
}

fn refused() {
    if no_display() {
        return;
    }
    let mut w = world(false, "other");
    let shown = drag(&w, 0, 0, 1, 200.0, 200.0); // another group
    assert!(!shown);
    assert_eq!(take(&mut w), "done 0;");
    // An accept function takes it, then refuses it
    // SAFETY: the second notebook, attached
    let nb1: gtk4::Notebook = unsafe { glib::translate::from_glib_none(w.nb[1].cast::<GtkNotebook>()) };
    assert!(set_accept(&nb1, Some(on_accept(&w))));
    drag(&w, 0, 0, 1, 200.0, 200.0);
    assert_eq!(take(&mut w), "drop 1 a zone 0 index -1;done 0;");
    w.accept.set(false);
    drag(&w, 0, 0, 1, 200.0, 200.0);
    assert_eq!(take(&mut w), "done 0;");
    // A fixed tab is never dragged
    drag(&w, 1, 0, 0, 200.0, 200.0);
    assert_eq!(*w.calls.borrow(), "");
    world_free(w);
}

/// A notebook never attached: no accept nor swap function set
fn refused_calls() {
    if no_display() {
        return;
    }
    let nb = gtk4::Notebook::new();
    let accept: AcceptFn = Rc::new(|_, _, _| true);
    assert!(!set_accept(&nb, Some(accept)));
    assert!(!set_swap(&nb, None));
    assert!(!set_accept(&gtk4::Label::new(None), None));
}
