//! Dropping notebook tabs dragged with the mouse (widgets/tab_drop.rs):
//! GtkNotebook tab DnD between notebooks of one group, onto a notebook: on
//! its tab bar (insert there), on its page (move into it) or near a page
//! edge (split that side). A translucent highlight on the nearest
//! GtkOverlay ancestor shows the target while dragging. On Windows, where
//! GTK's tab drag crashes, the notebooks follow the drag of their tabs
//! themselves (no GDK drag and drop); LOOKIN_INTERNAL_TAB_DRAG=1 turns that
//! on elsewhere, to test it.
//!
//! Written on gtk4-rs: the handler of a notebook is its Rust data
//! "tab-drop", which the drag of another notebook reads. The raw tab_drop_*
//! functions are kept for C-shaped callers.

use crate::glib::return_if_fail_warning;
use crate::gtk_glue::{get_data_ptr, rust_data, set_data_ptr, set_rust_data};
use crate::widgets::pane_geometry::{pane_drop_zone, pane_zone_rect, PaneRect, PANE_ZONE_CENTER};
use gtk4::glib::{self, translate::*, SourceId};
use gtk4::prelude::*;
use gtk4::{gdk, graphene, Notebook, Widget};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_void, CStr};
use std::rc::{Rc, Weak};
use std::time::Duration;

type Gboolean = glib::ffi::gboolean;
const FALSE: Gboolean = 0;

/// Set by GtkNotebook on the GdkDrag of a tab drag (documented in
/// gtk_notebook_set_tab_detachable())
const DRAG_ORIGIN_KEY: &CStr = c"gtk-notebook-drag-origin";
/// The indicator of an overlay: its widget as raw object data (read by the
/// tests), its state as Rust data
const INDICATOR_KEY: &CStr = c"tab-drop-indicator";
const INDICATOR: &str = "tab-drop-indicator";
const PENDING: &str = "tab-drop-pending";
const TAB_DROP: &str = "tab-drop";
const TAB_DROP_KEY: &CStr = c"tab-drop";
const INSERT_BAR_WIDTH: f64 = 3.0;
/// Period of the Shift check while a tab is dragged over a notebook
const SHIFT_POLL: Duration = Duration::from_millis(50);

/// A tab dropped on a notebook: target, page, zone, insertion index
pub type DropFn = Rc<dyn Fn(&Notebook, &Widget, c_int, c_int)>;
/// The drag of a tab out of a notebook has ended
pub type DoneFn = Rc<dyn Fn(&Notebook)>;
/// Whether target takes the page dragged from source
pub type AcceptFn = Rc<dyn Fn(&Notebook, &Notebook, &Widget) -> bool>;
/// Shift: exchange the page with the one target shows (do it, or only
/// tell whether it would)
pub type SwapFn = Rc<dyn Fn(&Notebook, &Widget, bool) -> bool>;

pub type TabDropFunc =
    Option<unsafe extern "C" fn(*mut gtk4::ffi::GtkNotebook, *mut gtk4::ffi::GtkWidget, c_int, c_int, *mut c_void)>;
pub type TabDragDoneFunc = Option<unsafe extern "C" fn(*mut gtk4::ffi::GtkNotebook, *mut c_void)>;
pub type TabAcceptFunc = Option<
    unsafe extern "C" fn(*mut gtk4::ffi::GtkNotebook, *mut gtk4::ffi::GtkNotebook, *mut gtk4::ffi::GtkWidget,
                         *mut c_void) -> Gboolean,
>;
pub type TabSwapFunc =
    Option<unsafe extern "C" fn(*mut gtk4::ffi::GtkNotebook, *mut gtk4::ffi::GtkWidget, Gboolean, *mut c_void) -> Gboolean>;

struct TabDrop {
    nb: glib::WeakRef<Notebook>,
    can_split: bool,
    on_drop: DropFn,
    on_done: Option<DoneFn>,
    accept: RefCell<Option<AcceptFn>>,
    swap: RefCell<Option<SwapFn>>,
    pages_untargetable: Cell<bool>,                // while a tab drag is over nb
    dest: RefCell<Option<glib::WeakRef<gtk4::DropTarget>>>, // while a tab drag is over nb
    x: Cell<f64>,                                  // last pointer position over nb
    y: Cell<f64>,
    poll: RefCell<Option<SourceId>>, // refreshes the highlight when Shift changes
    shift: Cell<bool>,               // Shift state at the last refresh
}

impl Drop for TabDrop {
    fn drop(&mut self) {
        if let Some(id) = self.poll.take() {
            id.remove();
        }
    }
}

/// Where a drop at the pointer would land
struct DropTarget {
    zone: c_int,
    index: c_int,    // insertion index on the tab bar, -1 to append
    swap: bool,      // Shift: exchange places with the shown page
    shown: PaneRect, // highlight, in notebook coordinates
}

/// Tab drag seen by a notebook of ours, until it ends
struct PendingDrag {
    source: RefCell<Option<Notebook>>,
    on_done: Option<DoneFn>,
}

impl PendingDrag {
    fn finish(&self) {
        let Some(source) = self.source.take() else { return };
        if let Some(f) = &self.on_done {
            f(&source);
        }
    }
}

impl Drop for PendingDrag {
    fn drop(&mut self) {
        self.finish();
    }
}

thread_local! {
    static ACTIVE_HOVER: RefCell<Weak<TabDrop>> = const { RefCell::new(Weak::new()) };
    static INTERNAL_ENABLED: Cell<c_int> = const { Cell::new(-1) };
}

fn active_hover() -> Option<Rc<TabDrop>> {
    ACTIVE_HOVER.with(|c| c.borrow().upgrade())
}

fn set_active_hover(td: Option<&Rc<TabDrop>>) {
    ACTIVE_HOVER.with(|c| c.replace(td.map_or_else(Weak::new, Rc::downgrade)));
}

/// Forget the hovered handler if it is td
fn leave_hover(td: &Rc<TabDrop>) {
    if active_hover().is_some_and(|a| Rc::ptr_eq(&a, td)) {
        set_active_hover(None);
    }
}

fn tab_drop_of(nb: &impl IsA<glib::Object>) -> Option<Rc<TabDrop>> {
    rust_data(nb, TAB_DROP)
}

// --- Highlight -------------------------------------------------------------

struct Indicator {
    widget: gtk4::Box,
    label: gtk4::Label,
    rect: Cell<PaneRect>,
}

fn indicator_for(nb: &Widget) -> Option<(gtk4::Overlay, Rc<Indicator>)> {
    let overlay = nb.ancestor(gtk4::Overlay::static_type())?.downcast::<gtk4::Overlay>().ok()?;
    if let Some(ind) = rust_data::<_, Indicator>(&overlay, INDICATOR) {
        return Some((overlay, ind));
    }
    let widget = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    widget.add_css_class("tab-drop-indicator");
    widget.set_halign(gtk4::Align::Fill);
    let label = gtk4::Label::new(Some("\u{21C4}  Swap places"));
    label.add_css_class("tab-drop-swap-label");
    label.set_hexpand(true);
    label.set_halign(gtk4::Align::Center);
    label.set_valign(gtk4::Align::Center);
    label.set_visible(false);
    widget.append(&label);
    widget.set_can_target(false);
    widget.set_can_focus(false);
    widget.set_visible(false);
    overlay.add_overlay(&widget);
    let ind = Rc::new(Indicator { widget, label, rect: Cell::new(PaneRect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 }) });
    set_data_ptr(&overlay, INDICATOR_KEY, ind.widget.as_ptr().cast());
    set_rust_data(&overlay, INDICATOR, ind.clone());
    let weak = Rc::downgrade(&ind);
    overlay.connect_get_child_position(move |_, widget| {
        let ind = weak.upgrade().filter(|ind| widget == ind.widget.upcast_ref::<Widget>())?;
        let r = ind.rect.get();
        Some(gdk::Rectangle::new(r.x as i32, r.y as i32, (r.width as i32).max(1), (r.height as i32).max(1)))
    });
    Some((overlay, ind))
}

fn indicator_hide(nb: &Widget) {
    if let Some((_, ind)) = indicator_for(nb) {
        ind.widget.set_visible(false);
    }
}

fn indicator_show(nb: &Widget, r: &PaneRect, swap: bool) {
    let Some((overlay, ind)) = indicator_for(nb) else { return };
    let Some(p) = nb.compute_point(&overlay, &graphene::Point::new(r.x as f32, r.y as f32)) else {
        ind.widget.set_visible(false);
        return;
    };
    if swap {
        ind.widget.add_css_class("swap");
    } else {
        ind.widget.remove_css_class("swap");
    }
    ind.label.set_visible(swap);
    ind.rect.set(PaneRect { x: p.x() as f64, y: p.y() as f64, width: r.width, height: r.height });
    ind.widget.set_visible(true);
    overlay.queue_allocate();
}

// --- Drop position ---------------------------------------------------------

fn bounds_in(w: Option<&Widget>, reference: &impl IsA<Widget>) -> Option<PaneRect> {
    let w = w.filter(|w| w.is_mapped())?;
    let b = w.compute_bounds(reference)?;
    Some(PaneRect { x: b.x() as f64, y: b.y() as f64, width: b.width() as f64, height: b.height() as f64 })
}

fn n_pages(nb: &Notebook) -> c_int {
    nb.n_pages() as c_int
}

fn nth_page(nb: &Notebook, i: c_int) -> Option<Widget> {
    (i >= 0).then(|| nb.nth_page(Some(i as u32))).flatten()
}

fn page_num(nb: &Notebook, child: &Widget) -> c_int {
    nb.page_num(child).map_or(-1, |n| n as c_int)
}

fn current_page(nb: &Notebook) -> c_int {
    nb.current_page().map_or(-1, |n| n as c_int)
}

fn tab_bounds(nb: &Notebook, page: Option<&Widget>) -> Option<PaneRect> {
    bounds_in(page.and_then(|p| nb.tab_label(p)).as_ref(), nb)
}

/// Number of leading pages that cannot be dragged (they stay first)
fn fixed_page_count(nb: &Notebook) -> c_int {
    let n = n_pages(nb);
    let mut i = 0;
    while i < n && !nth_page(nb, i).is_some_and(|p| nb.tab_is_detachable(&p)) {
        i += 1;
    }
    i
}

/// Insertion index on the tab bar of nb at x, and the bar marking it
fn tab_bar_index(nb: &Notebook, child: &Widget, x: f64) -> (c_int, PaneRect) {
    let n = n_pages(nb);
    let first = fixed_page_count(nb);
    let mut index = n;
    let mut bar = None;
    let mut last: Option<PaneRect> = None;
    for i in 0..n {
        let Some(r) = tab_bounds(nb, nth_page(nb, i).as_ref()) else {
            continue;
        };
        if i >= first && x < r.x + r.width / 2.0 {
            index = i;
            bar = Some(PaneRect { x: r.x - 6.0 - INSERT_BAR_WIDTH / 2.0, y: r.y, width: INSERT_BAR_WIDTH,
                                  height: r.height });
            break;
        }
        last = Some(r);
    }
    let bar = bar.unwrap_or(match last {
        Some(l) => PaneRect { x: l.x + l.width + 6.0 - INSERT_BAR_WIDTH / 2.0, y: l.y, width: INSERT_BAR_WIDTH,
                              height: l.height },
        None => PaneRect { x: 0.0, y: 0.0, width: INSERT_BAR_WIDTH, height: 24.0 },
    });
    // The dragged page leaves its slot first when it is moved within nb
    let cur = page_num(nb, child);
    if cur >= 0 && cur < index {
        index -= 1;
    }
    (index, bar)
}

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn GetKeyState(key: c_int) -> i16;
}

#[cfg(windows)]
fn shift_held() -> bool {
    const VK_SHIFT: c_int = 0x10;
    // SAFETY: a Win32 call without pointers
    unsafe { (GetKeyState(VK_SHIFT) as u16 & 0x8000) != 0 }
}

#[cfg(not(windows))]
fn shift_held() -> bool {
    gdk::Display::default()
        .and_then(|d| d.default_seat())
        .and_then(|s| s.keyboard())
        .is_some_and(|k| k.modifier_state().contains(gdk::ModifierType::SHIFT_MASK))
}

fn current_drag(dest: &gtk4::DropTarget) -> Option<gdk::Drag> {
    dest.current_drop().and_then(|d| d.drag())
}

/// The notebook a tab drag comes from (GtkNotebook's data on the drag)
fn drag_source(dest: &gtk4::DropTarget) -> Option<Notebook> {
    let drag = current_drag(dest)?;
    let src = get_data_ptr(&drag, DRAG_ORIGIN_KEY);
    if src.is_null() {
        return None;
    }
    // SAFETY: GtkNotebook sets this data to itself (a GObject, alive with
    // the drag); its type is checked before use
    let src: glib::Object = unsafe { from_glib_none(src as *mut glib::gobject_ffi::GObject) };
    src.downcast::<Notebook>().ok()
}

/// Target of a drop at (x, y) on td.nb; None when it would change nothing
fn find_target(td: &TabDrop, source: Option<&Notebook>, x: f64, y: f64) -> Option<DropTarget> {
    let nb = td.nb.upgrade()?;
    let source = source?;
    let child = nth_page(source, current_page(source))?;
    let accept = td.accept.borrow().clone();
    if let Some(accept) = accept {
        if !accept(&nb, source, &child) {
            return None;
        }
    } else {
        let (g1, g2) = (nb.group_name(), source.group_name());
        if g1.is_none() || g1 != g2 {
            return None;
        }
    }

    let shown_child = nth_page(&nb, current_page(&nb));
    let page_area = bounds_in(shown_child.as_ref(), &nb).unwrap_or(PaneRect {
        x: 0.0,
        y: 0.0,
        width: nb.width() as f64,
        height: nb.height() as f64,
    });

    let swap = td.swap.borrow().clone();
    if let Some(swap) = swap {
        if *source != nb && shift_held() && swap(&nb, &child, false) {
            return Some(DropTarget { zone: PANE_ZONE_CENTER, index: -1, swap: true, shown: page_area });
        }
    }

    if y < page_area.y {
        // Tab bar: insert at the pointer
        let (index, bar) = tab_bar_index(&nb, &child, x);
        if *source == nb && index == page_num(&nb, &child) {
            return None;
        }
        return Some(DropTarget { zone: PANE_ZONE_CENTER, index, swap: false, shown: bar });
    }

    let zone = if td.can_split { pane_drop_zone(&page_area, x, y) } else { PANE_ZONE_CENTER };
    if *source == nb && (zone == PANE_ZONE_CENTER || n_pages(&nb) <= 1) {
        return None;
    }
    Some(DropTarget { zone, index: -1, swap: false, shown: pane_zone_rect(&page_area, zone) })
}

// --- Drop target lifecycle and tracking ------------------------------------

fn poll_stop(td: &TabDrop) {
    td.dest.replace(None);
    if let Some(id) = td.poll.take() {
        id.remove();
    }
}

/// While a tab is dragged over nb, its pages ignore the pointer: a text
/// view would otherwise scroll when the drag nears its edges
fn set_pages_targetable(td: &TabDrop, targetable: bool) {
    if td.pages_untargetable.get() == !targetable {
        return;
    }
    td.pages_untargetable.set(!targetable);
    let Some(nb) = td.nb.upgrade() else { return };
    for i in 0..n_pages(&nb) {
        if let Some(p) = nth_page(&nb, i) {
            p.set_can_target(targetable);
        }
    }
}

fn tab_drop_reset(td: &TabDrop) {
    poll_stop(td);
    set_pages_targetable(td, true);
    if let Some(nb) = td.nb.upgrade() {
        indicator_hide(nb.upcast_ref());
    }
}

/// Apply a drop accepted on td.nb
fn apply_drop(td: &TabDrop, child: &Widget, t: &DropTarget) {
    let Some(nb) = td.nb.upgrade() else { return };
    if t.swap {
        let swap = td.swap.borrow().clone();
        if swap.is_some_and(|swap| swap(&nb, child, true)) {
            return;
        }
    }
    (td.on_drop)(&nb, child, t.zone, t.index);
}

fn drag_over(drag: &gdk::Drag) {
    if let Some(td) = active_hover() {
        tab_drop_reset(&td);
        set_active_hover(None);
    }
    if let Some(pd) = rust_data::<_, PendingDrag>(drag, PENDING) {
        pd.finish();
    }
}

/// Follow the tab drag currently over a notebook of ours until it ends, to
/// report it to on_done once GTK no longer uses the source notebook (the
/// drag still signals it after the drop)
fn watch_drag(dest: &gtk4::DropTarget, source: &Notebook, td: &TabDrop) {
    let Some(drag) = current_drag(dest) else { return };
    if rust_data::<_, PendingDrag>(&drag, PENDING).is_some() {
        return;
    }
    // The source notebook's own handler: it may belong to another group
    let on_done = match tab_drop_of(source) {
        Some(src_td) => src_td.on_done.clone(),
        None => td.on_done.clone(),
    };
    set_rust_data(&drag, PENDING, Rc::new(PendingDrag { source: RefCell::new(Some(source.clone())), on_done }));
    drag.connect_dnd_finished(drag_over);
    // A cancelled drag must not emit dnd-finished: GtkNotebook and GDK drag
    // state machines treat cancel and finish as mutually exclusive. Clean
    // up pending drag tracking without forcing a finish event.
    drag.connect_cancel(|drag, _reason| drag_over(drag));
}

fn on_drop_motion(td: &TabDrop, dest: &gtk4::DropTarget, x: f64, y: f64) -> gdk::DragAction {
    td.x.set(x);
    td.y.set(y);
    td.shift.set(shift_held());
    let Some(nb) = td.nb.upgrade() else { return gdk::DragAction::empty() };
    match find_target(td, drag_source(dest).as_ref(), x, y) {
        None => {
            indicator_hide(nb.upcast_ref());
            gdk::DragAction::empty()
        }
        Some(t) => {
            indicator_show(nb.upcast_ref(), &t.shown, t.swap);
            gdk::DragAction::MOVE
        }
    }
}

/// GDK sends no motion when only a modifier changes: follow Shift while the
/// tab is over nb so the highlight shows move or swap at once
fn on_shift_poll(weak: &Weak<TabDrop>) -> glib::ControlFlow {
    let Some(td) = weak.upgrade() else { return glib::ControlFlow::Break };
    let dest = td.dest.borrow().as_ref().and_then(|d| d.upgrade());
    let Some(dest) = dest else {
        // This source ends: forget it without removing it
        drop(td.poll.take());
        return glib::ControlFlow::Break;
    };
    if shift_held() != td.shift.get() {
        on_drop_motion(&td, &dest, td.x.get(), td.y.get());
    }
    glib::ControlFlow::Continue
}

fn on_drop_enter(td: &Rc<TabDrop>, dest: &gtk4::DropTarget, x: f64, y: f64) -> gdk::DragAction {
    if let Some(active) = active_hover().filter(|a| !Rc::ptr_eq(a, td)) {
        tab_drop_reset(&active);
    }
    set_active_hover(Some(td));
    if let Some(source) = drag_source(dest) {
        watch_drag(dest, &source, td);
        set_pages_targetable(td, false);
        td.dest.replace(Some(dest.downgrade()));
        if td.swap.borrow().is_some() && td.poll.borrow().is_none() {
            let weak = Rc::downgrade(td);
            let id = glib::timeout_add_local(SHIFT_POLL, move || on_shift_poll(&weak));
            td.poll.replace(Some(id));
        }
    }
    on_drop_motion(td, dest, x, y)
}

fn on_drop_leave(td: &Rc<TabDrop>) {
    leave_hover(td);
    tab_drop_reset(td);
}

fn on_dropped(td: &Rc<TabDrop>, dest: &gtk4::DropTarget, value: &glib::Value, x: f64, y: f64) -> bool {
    leave_hover(td);
    tab_drop_reset(td);

    let Ok(page) = value.get::<gtk4::NotebookPage>() else { return false };
    let child = page.child();

    let source = drag_source(dest);
    let Some(t) = find_target(td, source.as_ref(), x, y) else {
        // Dropped back onto its own notebook without moving: accept as a no-op
        return source.is_some() && source == td.nb.upgrade();
    };
    if let Some(source) = &source {
        watch_drag(dest, source, td);
    }
    apply_drop(td, &child, &t);
    true
}

// --- Tab drag without GDK drag and drop (Windows) --------------------------
//
// On Windows, GTK's drag thread crashes in DoDragDrop when a notebook tab is
// dragged. There each notebook follows the drag of its tabs itself: once
// the pointer leaves the tab bar, a capture gesture claims the press, which
// stops GtkNotebook from starting its own drag, and the drop goes through
// find_target() and apply_drop() as above.

struct InternalDrag {
    td: Weak<TabDrop>,                 // the notebook the tab is dragged from
    child: RefCell<Option<Widget>>,    // the pressed page
    start_x: Cell<f64>,
    start_y: Cell<f64>,
    last_x: Cell<f64>,                 // pointer, in td.nb coordinates
    last_y: Cell<f64>,
    dragging: Cell<bool>,
    over: RefCell<Option<Notebook>>,   // notebook under the pointer
    over_x: Cell<f64>,                 // pointer, in `over` coordinates
    over_y: Cell<f64>,
    shift: Cell<bool>,                 // Shift state at the last refresh
    poll: RefCell<Option<SourceId>>,   // refreshes the highlight when Shift changes
    saved_cursor: RefCell<Option<gdk::Cursor>>, // cursor of the window before the drag
}

impl InternalDrag {
    fn nb(&self) -> Option<Notebook> {
        self.td.upgrade().and_then(|td| td.nb.upgrade())
    }

    fn set_over(&self, over: Option<&Notebook>) {
        if self.over.borrow().as_ref() == over {
            return;
        }
        let old = self.over.replace(over.cloned());
        if let Some(old) = old {
            indicator_hide(old.upcast_ref());
        }
    }

    /// End the drag (dropped or not)
    fn stop(&self) {
        let saved = self.saved_cursor.take();
        if self.dragging.get() {
            if let Some(root) = self.nb().and_then(|nb| nb.root()) {
                root.set_cursor(saved.as_ref());
            }
        }
        self.dragging.set(false);
        if let Some(id) = self.poll.take() {
            id.remove();
        }
        self.set_over(None);
        self.child.replace(None);
    }
}

impl Drop for InternalDrag {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
fn internal_tab_drag_enabled() -> bool {
    true
}

#[cfg(not(windows))]
fn internal_tab_drag_enabled() -> bool {
    INTERNAL_ENABLED.with(|e| {
        if e.get() < 0 {
            e.set((std::env::var_os("LOOKIN_INTERNAL_TAB_DRAG").is_some_and(|v| v == "1")) as c_int);
        }
        e.get() != 0
    })
}

/// The detachable page whose tab is at (x, y) of nb, else None
fn tab_page_at(nb: &Notebook, x: f64, y: f64) -> Option<Widget> {
    for i in 0..n_pages(nb) {
        let page = nth_page(nb, i);
        if let Some(r) = tab_bounds(nb, page.as_ref()) {
            if x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height {
                return page.filter(|p| nb.tab_is_detachable(p));
            }
        }
    }
    None
}

/// Whether (x, y) of nb is far enough from the tabs to start a drag: sooner
/// than GtkNotebook would start its own
fn away_from_tab_bar(nb: &Notebook, x: f64, y: f64) -> bool {
    let threshold: i32 = nb.settings().property("gtk-dnd-drag-threshold");
    let margin = threshold as f64 * 2.0; // within GtkNotebook's own margin (4x)
    let mut bar: Option<(f64, f64, f64, f64)> = None;
    for i in 0..n_pages(nb) {
        let Some(r) = tab_bounds(nb, nth_page(nb, i).as_ref()) else {
            continue;
        };
        bar = Some(match bar {
            None => (r.x, r.x + r.width, r.y, r.y + r.height),
            Some((l, rt, t, b)) => (l.min(r.x), rt.max(r.x + r.width), t.min(r.y), b.max(r.y + r.height)),
        });
    }
    let Some((left, right, top, bottom)) = bar else {
        return false;
    };
    y < top - margin || y > bottom + margin || x < left - margin || x > right + margin
}

/// The notebook of ours under (x, y) of the source notebook, and the point
/// in its coordinates
fn notebook_under(src: &Notebook, x: f64, y: f64) -> Option<(Notebook, f64, f64)> {
    let root = src.root()?;
    let p = src.compute_point(&root, &graphene::Point::new(x as f32, y as f32))?;
    let mut w = root.pick(p.x() as f64, p.y() as f64, gtk4::PickFlags::DEFAULT);
    while let Some(cur) = &w {
        if cur.is::<Notebook>() && tab_drop_of(cur).is_some() {
            break;
        }
        w = cur.parent();
    }
    let w = w?;
    let q = root.compute_point(&w, &p)?;
    Some((w.downcast::<Notebook>().ok()?, q.x() as f64, q.y() as f64))
}

/// Follow the pointer at (x, y) of the source notebook: highlight the target
fn internal_track(ig: &InternalDrag, x: f64, y: f64) {
    ig.last_x.set(x);
    ig.last_y.set(y);
    ig.shift.set(shift_held());
    let Some(nb) = ig.nb() else { return };
    let under = notebook_under(&nb, x, y);
    ig.set_over(under.as_ref().map(|u| &u.0));
    let Some((over, ox, oy)) = under else {
        ig.over_x.set(0.0);
        ig.over_y.set(0.0);
        return;
    };
    ig.over_x.set(ox);
    ig.over_y.set(oy);
    let target = tab_drop_of(&over);
    match target.and_then(|target| find_target(&target, Some(&nb), ox, oy)) {
        Some(t) => indicator_show(over.upcast_ref(), &t.shown, t.swap),
        None => indicator_hide(over.upcast_ref()),
    }
}

fn on_internal_shift_poll(weak: &Weak<InternalDrag>) -> glib::ControlFlow {
    let Some(ig) = weak.upgrade() else { return glib::ControlFlow::Break };
    if !ig.dragging.get() {
        // This source ends: forget it without removing it
        drop(ig.poll.take());
        return glib::ControlFlow::Break;
    }
    if shift_held() != ig.shift.get() {
        internal_track(&ig, ig.last_x.get(), ig.last_y.get());
    }
    glib::ControlFlow::Continue
}

fn on_internal_drag_begin(ig: &InternalDrag, gesture: &gtk4::GestureDrag, x: f64, y: f64) {
    ig.stop();
    let Some(page) = ig.nb().and_then(|nb| tab_page_at(&nb, x, y)) else {
        gesture.set_state(gtk4::EventSequenceState::Denied);
        return;
    };
    ig.child.replace(Some(page));
    ig.start_x.set(x);
    ig.start_y.set(y);
}

fn on_internal_drag_update(ig: &Rc<InternalDrag>, gesture: &gtk4::GestureDrag, dx: f64, dy: f64) {
    let Some(nb) = ig.nb() else { return };
    let x = ig.start_x.get() + dx;
    let y = ig.start_y.get() + dy;
    let Some(child) = ig.child.borrow().clone() else { return };
    if !ig.dragging.get() {
        let num = page_num(&nb, &child);
        if !away_from_tab_bar(&nb, x, y) {
            return;
        }
        if num < 0 {
            gesture.set_state(gtk4::EventSequenceState::Denied);
            return;
        }
        // Claiming cancels GtkNotebook's press: it starts no drag of its own
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        ig.dragging.set(true);
        nb.set_current_page(Some(num as u32)); // find_target() drags the shown page
        if let Some(root) = nb.root() {
            ig.saved_cursor.replace(root.cursor());
            root.set_cursor_from_name(Some("grabbing"));
        }
        let weak = Rc::downgrade(ig);
        let id = glib::timeout_add_local(SHIFT_POLL, move || on_internal_shift_poll(&weak));
        ig.poll.replace(Some(id));
    }
    internal_track(ig, x, y);
}

fn on_internal_drag_end(ig: &InternalDrag, dx: f64, dy: f64) {
    let child = ig.child.borrow().clone();
    let (Some(child), Some(td), true) = (child, ig.td.upgrade(), ig.dragging.get()) else {
        ig.stop();
        return;
    };
    internal_track(ig, ig.start_x.get() + dx, ig.start_y.get() + dy);
    let Some(source) = td.nb.upgrade() else {
        ig.stop();
        return;
    };
    let on_done = td.on_done.clone();
    let over = ig.over.borrow().clone();
    let (ox, oy) = (ig.over_x.get(), ig.over_y.get());
    ig.stop();

    if let Some(target) = over.as_ref().and_then(tab_drop_of) {
        if let Some(t) = find_target(&target, Some(&source), ox, oy) {
            apply_drop(&target, &child, &t);
        }
    }
    if let Some(f) = on_done {
        f(&source);
    }
}

fn internal_drag_attach(td: &Rc<TabDrop>, nb: &Notebook) {
    let gesture = gtk4::GestureDrag::new();
    gesture.set_button(gdk::BUTTON_PRIMARY);
    // Capture: sees the press and the motion before GtkNotebook
    gesture.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let ig = Rc::new(InternalDrag {
        td: Rc::downgrade(td),
        child: RefCell::new(None),
        start_x: Cell::new(0.0),
        start_y: Cell::new(0.0),
        last_x: Cell::new(0.0),
        last_y: Cell::new(0.0),
        dragging: Cell::new(false),
        over: RefCell::new(None),
        over_x: Cell::new(0.0),
        over_y: Cell::new(0.0),
        shift: Cell::new(false),
        poll: RefCell::new(None),
        saved_cursor: RefCell::new(None),
    });
    // The state lives with the gesture: its handlers hold it
    let i = ig.clone();
    gesture.connect_drag_begin(move |g, x, y| on_internal_drag_begin(&i, g, x, y));
    let i = ig.clone();
    gesture.connect_drag_update(move |g, dx, dy| on_internal_drag_update(&i, g, dx, dy));
    let i = ig.clone();
    gesture.connect_drag_end(move |_, dx, dy| on_internal_drag_end(&i, dx, dy));
    gesture.connect_cancel(move |_, _| ig.stop());
    nb.add_controller(gesture);
}

/// Accept tab drops on nb. Without can_split every drop moves the tab into
/// nb. Leading pages that are not detachable (fixed tabs) stay first.
/// on_done is called for the notebooks tabs are dragged out of.
pub fn attach(nb: &Notebook, can_split: bool, on_drop: DropFn, on_done: Option<DoneFn>) {
    let td = Rc::new(TabDrop {
        nb: nb.downgrade(),
        can_split,
        on_drop,
        on_done,
        accept: RefCell::new(None),
        swap: RefCell::new(None),
        pages_untargetable: Cell::new(false),
        dest: RefCell::new(None),
        x: Cell::new(0.0),
        y: Cell::new(0.0),
        poll: RefCell::new(None),
        shift: Cell::new(false),
    });
    set_rust_data(nb, TAB_DROP, td.clone());
    // The mark of a handled notebook for C-shaped code and the tests (not
    // owned: the Rust data holds the handler)
    set_data_ptr(nb, TAB_DROP_KEY, Rc::as_ptr(&td) as *mut c_void);

    let dest = gtk4::DropTarget::new(gtk4::NotebookPage::static_type(), gdk::DragAction::MOVE);
    // Capture: handle tab bar drops too, before GtkNotebook's own target
    dest.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = Rc::downgrade(&td);
    dest.connect_enter(move |dest, x, y| match weak.upgrade() {
        Some(td) => on_drop_enter(&td, dest, x, y),
        None => gdk::DragAction::empty(),
    });
    let weak = Rc::downgrade(&td);
    dest.connect_motion(move |dest, x, y| match weak.upgrade() {
        Some(td) => on_drop_motion(&td, dest, x, y),
        None => gdk::DragAction::empty(),
    });
    let weak = Rc::downgrade(&td);
    dest.connect_leave(move |_| {
        if let Some(td) = weak.upgrade() {
            on_drop_leave(&td);
        }
    });
    let weak = Rc::downgrade(&td);
    dest.connect_drop(move |dest, value, x, y| weak.upgrade().is_some_and(|td| on_dropped(&td, dest, value, x, y)));
    nb.add_controller(dest);

    if internal_tab_drag_enabled() {
        internal_drag_attach(&td, nb);
    }
}

/// Let accept decide which tabs nb takes (by default: those of notebooks
/// of its group), tabs of other groups included; call after attach().
/// False when nb has no attach().
pub fn set_accept(nb: &impl IsA<glib::Object>, accept: Option<AcceptFn>) -> bool {
    let Some(td) = tab_drop_of(nb) else { return false };
    td.accept.replace(accept);
    true
}

/// Enable the Shift swap on nb; call after attach(). False when nb has no
/// attach().
pub fn set_swap(nb: &impl IsA<glib::Object>, swap: Option<SwapFn>) -> bool {
    let Some(td) = tab_drop_of(nb) else { return false };
    td.swap.replace(swap);
    true
}

// --- The raw API (C-shaped callers) ----------------------------------------

/// The object C passes in, held for the call; None for NULL
///
/// # Safety
/// `nb` is NULL or a GObject.
unsafe fn object(nb: *mut gtk4::ffi::GtkNotebook) -> Option<glib::Object> {
    (!nb.is_null()).then(|| from_glib_none(nb as *mut glib::gobject_ffi::GObject))
}

/// The data of tab_drop_attach(), for the functions set after it
struct RawData(*mut c_void);
const RAW_DATA: &str = "tab-drop-data";

/// # Safety
/// `nb` is NULL or a GObject.
unsafe fn data_of(nb: *mut gtk4::ffi::GtkNotebook) -> *mut c_void {
    object(nb).and_then(|o| rust_data::<_, RawData>(&o, RAW_DATA)).map_or(std::ptr::null_mut(), |d| d.0)
}

/// attach() of C functions
///
/// # Safety
/// `nb` is NULL or a GObject; the functions take `data`.
pub unsafe fn tab_drop_attach(nb: *mut gtk4::ffi::GtkNotebook, can_split: Gboolean, on_drop_func: TabDropFunc,
                              on_done: TabDragDoneFunc, d: *mut c_void) {
    let notebook = object(nb).and_then(|o| o.downcast::<Notebook>().ok());
    let (Some(notebook), Some(on_drop_func)) = (notebook, on_drop_func) else {
        return_if_fail_warning(c"tab_drop_attach", c"GTK_IS_NOTEBOOK(nb) && on_drop_func != NULL");
        return;
    };
    // SAFETY (each call): the caller's functions take d
    let on_drop: DropFn =
        Rc::new(move |nb, child, zone, index| unsafe { on_drop_func(nb.as_ptr(), child.as_ptr(), zone, index, d) });
    let on_done = on_done.map(|f| -> DoneFn { Rc::new(move |nb| unsafe { f(nb.as_ptr(), d) }) });
    set_rust_data(&notebook, RAW_DATA, Rc::new(RawData(d)));
    attach(&notebook, can_split != FALSE, on_drop, on_done);
}

/// set_accept() of a C function
///
/// # Safety
/// `nb` is NULL or a GObject; accept takes the data of tab_drop_attach().
pub unsafe fn tab_drop_set_accept(nb: *mut gtk4::ffi::GtkNotebook, accept: TabAcceptFunc) {
    let data = data_of(nb);
    // SAFETY (each call): the caller's function takes its data
    let f = accept.map(|f| -> AcceptFn {
        Rc::new(move |t, s, c| unsafe { f(t.as_ptr(), s.as_ptr(), c.as_ptr(), data) } != FALSE)
    });
    if !object(nb).is_some_and(|o| set_accept(&o, f)) {
        return_if_fail_warning(c"tab_drop_set_accept", c"td != NULL");
    }
}

/// set_swap() of a C function
///
/// # Safety
/// `nb` is NULL or a GObject; swap takes the data of tab_drop_attach().
pub unsafe fn tab_drop_set_swap(nb: *mut gtk4::ffi::GtkNotebook, swap: TabSwapFunc) {
    let data = data_of(nb);
    // SAFETY (each call): the caller's function takes its data
    let f = swap.map(|f| -> SwapFn {
        Rc::new(move |t, c, do_it| unsafe { f(t.as_ptr(), c.as_ptr(), do_it as Gboolean, data) } != FALSE)
    });
    if !object(nb).is_some_and(|o| set_swap(&o, f)) {
        return_if_fail_warning(c"tab_drop_set_swap", c"td != NULL");
    }
}
