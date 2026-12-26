//! tab_drop, through its own tab drag (the Windows one,
//! LOOKIN_INTERNAL_TAB_DRAG=1 here): the drag gesture of a notebook called
//! as GTK would. A tab dropped on another notebook's page, on its tab bar
//! (the index, after fixed tabs), near an edge (a split), back on its own
//! page (nothing), refused by the accept function or by the groups; the
//! highlight while dragging, the window's cursor, the done function; a
//! fixed tab never dragged; the calls the module refuses. Needs a display:
//! skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{children, controller, has_class, visible, window};
use crate::support::{setenv, Suite};
use gtk4::graphene::Point;
use gtk4::prelude::*;
use lookin::widgets::tab_drop::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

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
    win: gtk4::Window,
    overlay: gtk4::Overlay,
    nb: [gtk4::Notebook; 2],
    calls: Rc<RefCell<String>>,
    accept: Rc<Cell<bool>>,
}

fn nb_index(nbs: &[glib::WeakRef<gtk4::Notebook>; 2], nb: &gtk4::Notebook) -> i32 {
    nbs.iter().position(|n| n.upgrade().as_ref() == Some(nb)).map_or(-1, |i| i as i32)
}

/// The accept function of the world: its accept flag
fn on_accept(w: &World) -> AcceptFn {
    let accept = w.accept.clone();
    Rc::new(move |_, _, _| accept.get())
}

fn add_page(nb: &gtk4::Notebook, name: &str, fixed: bool) {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    page.set_widget_name(name);
    let label = gtk4::Label::new(Some(name));
    label.set_size_request(60, -1);
    nb.append_page(&page, Some(&label));
    nb.set_tab_detachable(&page, !fixed);
}

fn world(can_split: bool, group1: &str) -> World {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    let nb = ["g", group1].map(|group| {
        let nb = gtk4::Notebook::new();
        nb.set_size_request(400, 300);
        nb.set_group_name(Some(group));
        row.append(&nb);
        nb
    });
    add_page(&nb[0], "a", false);
    add_page(&nb[0], "b", false);
    add_page(&nb[1], "fixed", true);
    add_page(&nb[1], "c", false);
    add_page(&nb[1], "d", false);
    let calls: Rc<RefCell<String>> = Rc::default();
    for n in &nb {
        let (seen, nbs) = (calls.clone(), nb.each_ref().map(|n| n.downgrade()));
        let on_drop: DropFn = Rc::new(move |target, child, zone, index| {
            let s =
                format!("drop {} {} zone {} index {index};", nb_index(&nbs, target), child.widget_name(), zone as i32);
            seen.borrow_mut().push_str(&s);
        });
        let (seen, nbs) = (calls.clone(), nb.each_ref().map(|n| n.downgrade()));
        let on_done: DoneFn =
            Rc::new(move |source| seen.borrow_mut().push_str(&format!("done {};", nb_index(&nbs, source))));
        attach(n, can_split, on_drop, Some(on_done));
    }
    let overlay = gtk4::Overlay::new();
    overlay.set_child(Some(&row));
    let win = window(&overlay);
    spin(50);
    World { win, overlay, nb, calls, accept: Rc::new(Cell::new(true)) }
}

fn world_free(w: World) {
    w.win.destroy();
    spin(20);
}

fn tab_of(nb: &gtk4::Notebook, i: u32) -> gtk4::Widget {
    nb.tab_label(&nb.nth_page(Some(i)).unwrap()).unwrap()
}

fn compute(from: &impl IsA<gtk4::Widget>, to: &gtk4::Notebook, x: f32, y: f32) -> Point {
    from.compute_point(to, &Point::new(x, y)).unwrap()
}

/// The center of widget in nb's coordinates
fn center_in(widget: &gtk4::Widget, nb: &gtk4::Notebook) -> Point {
    compute(widget, nb, widget.width() as f32 / 2.0, widget.height() as f32 / 2.0)
}

fn emit2(g: &gtk4::GestureDrag, signal: &str, x: f64, y: f64) {
    g.emit_by_name::<()>(signal, &[&x, &y]);
}

/// The highlight of the place a tab would go to
fn highlight(w: &World) -> bool {
    children(&w.overlay).iter().any(|c| has_class(c, "tab-drop-indicator") && visible(c))
}

/// Tab i of nb[from] pressed, dragged to (x, y) of nb[to]; whether the
/// highlight was seen there before the release
fn drag(w: &World, from: usize, i: u32, to: usize, x: f64, y: f64) -> bool {
    let g = &controller::<gtk4::GestureDrag>(&w.nb[from]);
    let start = center_in(&tab_of(&w.nb[from], i), &w.nb[from]);
    let at = compute(&w.nb[to], &w.nb[from], x as f32, y as f32);
    emit2(g, "drag-begin", start.x() as f64, start.y() as f64);
    emit2(g, "drag-update", 0.0, 2.0); // still on the tab bar: nothing yet
    emit2(g, "drag-update", (at.x() - start.x()) as f64, (at.y() - start.y()) as f64);
    spin(20);
    let shown = highlight(w);
    emit2(g, "drag-end", (at.x() - start.x()) as f64, (at.y() - start.y()) as f64);
    spin(20);
    shown
}

fn take(w: &World) -> String {
    std::mem::take(&mut *w.calls.borrow_mut())
}

fn drop_on_page() {
    if no_display() {
        return;
    }
    let w = world(false, "g");
    let shown = drag(&w, 0, 1, 1, 200.0, 200.0);
    assert!(shown);
    assert_eq!(take(&w), "drop 1 b zone 0 index -1;done 0;");
    // Near an edge without splits: into the notebook all the same
    drag(&w, 0, 0, 1, 6.0, 200.0);
    assert_eq!(*w.calls.borrow(), "drop 1 a zone 0 index -1;done 0;");
    // The cursor given back, the highlight hidden
    assert!(w.win.cursor().is_none());
    assert!(!highlight(&w));
    world_free(w);
}

fn tab_bar() {
    if no_display() {
        return;
    }
    let w = world(true, "g");
    // Before the fixed tab: after it
    let fixed = center_in(&tab_of(&w.nb[1], 0), &w.nb[1]);
    drag(&w, 0, 0, 1, fixed.x() as f64 - 20.0, fixed.y() as f64);
    assert_eq!(take(&w), "drop 1 a zone 0 index 1;done 0;");
    // Past the last tab: at the end
    let last = center_in(&tab_of(&w.nb[1], 2), &w.nb[1]);
    drag(&w, 0, 0, 1, last.x() as f64 + 25.0, last.y() as f64);
    assert_eq!(take(&w), "drop 1 a zone 0 index 3;done 0;");
    // Along its own tab bar: never away from it, no drag of ours
    // (GtkNotebook's own reordering)
    let c = center_in(&tab_of(&w.nb[1], 2), &w.nb[1]);
    drag(&w, 1, 1, 1, c.x() as f64 + 25.0, c.y() as f64);
    assert_eq!(*w.calls.borrow(), "");
    // From its page area back onto its own tab bar, after the next tab:
    // one less (its slot left first)
    let g = &controller::<gtk4::GestureDrag>(&w.nb[1]);
    let start = center_in(&tab_of(&w.nb[1], 1), &w.nb[1]);
    emit2(g, "drag-begin", start.x() as f64, start.y() as f64);
    emit2(g, "drag-update", 0.0, 150.0); // away: the drag starts
    emit2(g, "drag-update", (c.x() + 25.0 - start.x()) as f64, 0.0);
    assert_eq!(w.win.cursor().unwrap().name().as_deref(), Some("grabbing"));
    emit2(g, "drag-end", (c.x() + 25.0 - start.x()) as f64, 0.0);
    assert_eq!(take(&w), "drop 1 c zone 0 index 2;done 1;");
    // Back on the left half of its own tab: where it was, nothing
    let at = 2;
    let own = center_in(&tab_of(&w.nb[1], at), &w.nb[1]);
    emit2(g, "drag-begin", own.x() as f64, own.y() as f64);
    emit2(g, "drag-update", 0.0, 150.0);
    emit2(g, "drag-update", -10.0, 0.0);
    emit2(g, "drag-end", -10.0, 0.0);
    assert_eq!(*w.calls.borrow(), "done 1;");
    world_free(w);
}

fn split() {
    if no_display() {
        return;
    }
    let w = world(true, "g");
    let shown = drag(&w, 0, 0, 1, 6.0, 200.0); // the left edge of the page
    assert!(shown);
    assert_eq!(take(&w), "drop 1 a zone 1 index -1;done 0;");
    // Back on its own page, in the middle: nothing moves
    let shown = drag(&w, 0, 0, 0, 200.0, 200.0);
    assert!(!shown);
    assert_eq!(take(&w), "done 0;");
    // Near its own edge: a split of its notebook (two pages there)
    drag(&w, 0, 0, 0, 394.0, 200.0);
    assert_eq!(*w.calls.borrow(), "drop 0 a zone 2 index -1;done 0;");
    world_free(w);
}

fn refused() {
    if no_display() {
        return;
    }
    let w = world(false, "other");
    let shown = drag(&w, 0, 0, 1, 200.0, 200.0); // another group
    assert!(!shown);
    assert_eq!(take(&w), "done 0;");
    // An accept function takes it, then refuses it
    assert!(set_accept(&w.nb[1], Some(on_accept(&w))));
    drag(&w, 0, 0, 1, 200.0, 200.0);
    assert_eq!(take(&w), "drop 1 a zone 0 index -1;done 0;");
    w.accept.set(false);
    drag(&w, 0, 0, 1, 200.0, 200.0);
    assert_eq!(take(&w), "done 0;");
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
