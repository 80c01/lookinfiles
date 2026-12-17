//! Dropping notebook tabs dragged with the mouse (src/widgets/tab_drop.h):
//! GtkNotebook tab DnD between notebooks of one group, onto a notebook: on
//! its tab bar (insert there), on its page (move into it) or near a page
//! edge (split that side). A translucent highlight on the nearest
//! GtkOverlay ancestor shows the target while dragging. On Windows, where
//! GTK's tab drag crashes, the notebooks follow the drag of their tabs
//! themselves (no GDK drag and drop); LOOKIN_INTERNAL_TAB_DRAG=1 turns that
//! on elsewhere, to test it.
//!
//! Written on the C API of GTK, as the C was: the handler of a notebook is
//! its object data "tab-drop", which the drag of another notebook reads.

use crate::glib::return_if_fail_warning;
use crate::widgets::pane_geometry::{pane_drop_zone, pane_zone_rect, PaneRect};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::graphene::ffi as graphene;
use std::cell::Cell;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Notebook = gtk::GtkNotebook;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

/// Set by GtkNotebook on the GdkDrag of a tab drag (documented in
/// gtk_notebook_set_tab_detachable())
const DRAG_ORIGIN_KEY: &CStr = c"gtk-notebook-drag-origin";
const INDICATOR_KEY: &CStr = c"tab-drop-indicator";
const PENDING_KEY: &CStr = c"tab-drop-pending";
const TAB_DROP_KEY: &CStr = c"tab-drop";
const INTERNAL_DRAG_KEY: &CStr = c"tab-drop-internal-drag";
const INSERT_BAR_WIDTH: f64 = 3.0;

/// PaneZone
const PANE_ZONE_CENTER: c_int = 0;

pub type TabDropFunc = Option<unsafe extern "C" fn(*mut Notebook, *mut Widget, c_int, c_int, *mut c_void)>;
pub type TabDragDoneFunc = Option<unsafe extern "C" fn(*mut Notebook, *mut c_void)>;
pub type TabAcceptFunc = Option<unsafe extern "C" fn(*mut Notebook, *mut Notebook, *mut Widget, *mut c_void) -> Gboolean>;
pub type TabSwapFunc = Option<unsafe extern "C" fn(*mut Notebook, *mut Widget, Gboolean, *mut c_void) -> Gboolean>;

struct TabDrop {
    nb: *mut Notebook,
    can_split: bool,
    on_drop: TabDropFunc,
    on_done: TabDragDoneFunc,
    accept: TabAcceptFunc,
    swap: TabSwapFunc,
    data: *mut c_void,
    pages_untargetable: bool,     // while a tab drag is over nb
    dest: *mut gtk::GtkDropTarget, // while a tab drag is over nb
    x: f64,                       // last pointer position over nb
    y: f64,
    poll: c_uint, // refreshes the highlight when Shift changes
    shift: bool,  // Shift state at the last refresh
}

type Td = *mut TabDrop;

/// Where a drop at the pointer would land
struct DropTarget {
    zone: c_int,
    index: c_int,    // insertion index on the tab bar, -1 to append
    swap: bool,      // Shift: exchange places with the shown page
    shown: PaneRect, // highlight, in notebook coordinates
}

/// Tab drag seen by a notebook of ours, until it ends
struct PendingDrag {
    source: *mut Notebook, // ref held until the drag ends
    on_done: TabDragDoneFunc,
    data: *mut c_void,
}

thread_local! {
    static ACTIVE_HOVER: Cell<Td> = const { Cell::new(null_mut()) };
    static INTERNAL_ENABLED: Cell<c_int> = const { Cell::new(-1) };
}

fn active_hover() -> Td {
    ACTIVE_HOVER.with(|c| c.get())
}

fn set_active_hover(td: Td) {
    ACTIVE_HOVER.with(|c| c.set(td));
}

unsafe fn is_a(o: *mut c_void, t: glib::GType) -> bool {
    !o.is_null() && gobject::g_type_check_instance_is_a(o.cast(), t) != 0
}

unsafe fn data(o: *mut c_void, key: &CStr) -> *mut c_void {
    gobject::g_object_get_data(o.cast(), key.as_ptr())
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), d: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), d, None, 0);
}

/// An extern "C" callback of any signature as the GCallback g_signal_connect_data() takes
macro_rules! callback {
    ($f:expr, $t:ty) => {
        std::mem::transmute::<$t, unsafe extern "C" fn()>($f)
    };
}

fn point(x: f64, y: f64) -> graphene::graphene_point_t {
    graphene::graphene_point_t { x: x as f32, y: y as f32 }
}

// --- Highlight -------------------------------------------------------------

unsafe extern "C" fn on_overlay_child_position(overlay: *mut gtk::GtkOverlay, widget: *mut Widget,
                                               alloc: *mut gdk::GdkRectangle, _data: *mut c_void) -> Gboolean {
    if widget.cast() != data(overlay.cast(), INDICATOR_KEY) {
        return FALSE;
    }
    let r = data(widget.cast(), c"rect") as *const PaneRect;
    if r.is_null() {
        return FALSE;
    }
    (*alloc).x = (*r).x as c_int;
    (*alloc).y = (*r).y as c_int;
    (*alloc).width = ((*r).width as c_int).max(1);
    (*alloc).height = ((*r).height as c_int).max(1);
    TRUE
}

unsafe fn indicator_for(nb: *mut Widget, overlay_out: &mut *mut Widget) -> *mut Widget {
    let overlay = gtk::gtk_widget_get_ancestor(nb, gtk::gtk_overlay_get_type());
    *overlay_out = overlay;
    if overlay.is_null() {
        return null_mut();
    }
    let mut ind = data(overlay.cast(), INDICATOR_KEY) as *mut Widget;
    if ind.is_null() {
        ind = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
        gtk::gtk_widget_add_css_class(ind, c"tab-drop-indicator".as_ptr());
        gtk::gtk_widget_set_halign(ind, gtk::GTK_ALIGN_FILL);
        let label = gtk::gtk_label_new(c"\u{21C4}  Swap places".as_ptr());
        gtk::gtk_widget_add_css_class(label, c"tab-drop-swap-label".as_ptr());
        gtk::gtk_widget_set_hexpand(label, TRUE);
        gtk::gtk_widget_set_halign(label, gtk::GTK_ALIGN_CENTER);
        gtk::gtk_widget_set_valign(label, gtk::GTK_ALIGN_CENTER);
        gtk::gtk_widget_set_visible(label, FALSE);
        gtk::gtk_box_append(ind.cast(), label);
        gobject::g_object_set_data(ind.cast(), c"swap-label".as_ptr(), label.cast());
        gtk::gtk_widget_set_can_target(ind, FALSE);
        gtk::gtk_widget_set_can_focus(ind, FALSE);
        gtk::gtk_widget_set_visible(ind, FALSE);
        let rect = glib::g_malloc0(std::mem::size_of::<PaneRect>());
        gobject::g_object_set_data_full(ind.cast(), c"rect".as_ptr(), rect, Some(glib::g_free));
        gtk::gtk_overlay_add_overlay(overlay.cast(), ind);
        gobject::g_object_set_data(overlay.cast(), INDICATOR_KEY.as_ptr(), ind.cast());
        type PositionHandler = unsafe extern "C" fn(*mut gtk::GtkOverlay, *mut Widget, *mut gdk::GdkRectangle,
                                                    *mut c_void) -> Gboolean;
        connect(overlay.cast(), c"get-child-position", callback!(on_overlay_child_position, PositionHandler),
                null_mut());
    }
    ind
}

unsafe fn indicator_hide(nb: *mut Widget) {
    let mut overlay = null_mut();
    let ind = indicator_for(nb, &mut overlay);
    if !ind.is_null() {
        gtk::gtk_widget_set_visible(ind, FALSE);
    }
}

unsafe fn indicator_show(nb: *mut Widget, r: &PaneRect, swap: bool) {
    let mut overlay = null_mut();
    let ind = indicator_for(nb, &mut overlay);
    if ind.is_null() {
        return;
    }
    let mut p = point(0.0, 0.0);
    if gtk::gtk_widget_compute_point(nb, overlay, &point(r.x, r.y), &mut p) == FALSE {
        gtk::gtk_widget_set_visible(ind, FALSE);
        return;
    }
    if swap {
        gtk::gtk_widget_add_css_class(ind, c"swap".as_ptr());
    } else {
        gtk::gtk_widget_remove_css_class(ind, c"swap".as_ptr());
    }
    gtk::gtk_widget_set_visible(data(ind.cast(), c"swap-label").cast(), swap as Gboolean);
    let stored = data(ind.cast(), c"rect") as *mut PaneRect;
    *stored = PaneRect { x: p.x as f64, y: p.y as f64, width: r.width, height: r.height };
    gtk::gtk_widget_set_visible(ind, TRUE);
    gtk::gtk_widget_queue_allocate(overlay);
}

// --- Drop position ---------------------------------------------------------

unsafe fn bounds_in(w: *mut Widget, reference: *mut Widget) -> Option<PaneRect> {
    if w.is_null() || gtk::gtk_widget_get_mapped(w) == FALSE {
        return None;
    }
    let mut b: graphene::graphene_rect_t = std::mem::zeroed();
    if gtk::gtk_widget_compute_bounds(w, reference, &mut b) == FALSE {
        return None;
    }
    Some(PaneRect { x: b.origin.x as f64, y: b.origin.y as f64, width: b.size.width as f64,
                    height: b.size.height as f64 })
}

unsafe fn nth_page(nb: *mut Notebook, i: c_int) -> *mut Widget {
    gtk::gtk_notebook_get_nth_page(nb, i)
}

unsafe fn tab_bounds(nb: *mut Notebook, page: *mut Widget) -> Option<PaneRect> {
    bounds_in(gtk::gtk_notebook_get_tab_label(nb, page), nb.cast())
}

/// Number of leading pages that cannot be dragged (they stay first)
unsafe fn fixed_page_count(nb: *mut Notebook) -> c_int {
    let n = gtk::gtk_notebook_get_n_pages(nb);
    let mut i = 0;
    while i < n && gtk::gtk_notebook_get_tab_detachable(nb, nth_page(nb, i)) == FALSE {
        i += 1;
    }
    i
}

/// Insertion index on the tab bar of nb at x, and the bar marking it
unsafe fn tab_bar_index(nb: *mut Notebook, child: *mut Widget, x: f64, bar: &mut PaneRect) -> c_int {
    let n = gtk::gtk_notebook_get_n_pages(nb);
    let first = fixed_page_count(nb);
    let mut index = n;
    let mut have_bar = false;
    let mut last: Option<PaneRect> = None;
    for i in 0..n {
        let Some(r) = tab_bounds(nb, nth_page(nb, i)) else {
            continue;
        };
        if i >= first && x < r.x + r.width / 2.0 {
            index = i;
            *bar = PaneRect { x: r.x - 6.0 - INSERT_BAR_WIDTH / 2.0, y: r.y, width: INSERT_BAR_WIDTH, height: r.height };
            have_bar = true;
            break;
        }
        last = Some(r);
    }
    if !have_bar {
        *bar = match last {
            Some(l) => PaneRect { x: l.x + l.width + 6.0 - INSERT_BAR_WIDTH / 2.0, y: l.y, width: INSERT_BAR_WIDTH,
                                  height: l.height },
            None => PaneRect { x: 0.0, y: 0.0, width: INSERT_BAR_WIDTH, height: 24.0 },
        };
    }
    // The dragged page leaves its slot first when it is moved within nb
    let cur = gtk::gtk_notebook_page_num(nb, child);
    if cur >= 0 && cur < index {
        index -= 1;
    }
    index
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
    // SAFETY: GDK calls on the default display (NULL checked)
    unsafe {
        let display = gdk::gdk_display_get_default();
        let seat = if display.is_null() { null_mut() } else { gdk::gdk_display_get_default_seat(display) };
        let keyboard = if seat.is_null() { null_mut() } else { gdk::gdk_seat_get_keyboard(seat) };
        !keyboard.is_null() && (gdk::gdk_device_get_modifier_state(keyboard) & gdk::GDK_SHIFT_MASK) != 0
    }
}

unsafe fn current_drag(dest: *mut gtk::GtkDropTarget) -> *mut gdk::GdkDrag {
    let drop = gtk::gtk_drop_target_get_current_drop(dest);
    if drop.is_null() {
        null_mut()
    } else {
        gdk::gdk_drop_get_drag(drop)
    }
}

unsafe fn drag_source(dest: *mut gtk::GtkDropTarget) -> *mut Notebook {
    let drag = current_drag(dest);
    let src = if drag.is_null() { null_mut() } else { data(drag.cast(), DRAG_ORIGIN_KEY) };
    if is_a(src, gtk::gtk_notebook_get_type()) {
        src.cast()
    } else {
        null_mut()
    }
}

/// Target of a drop at (x, y) on td.nb; None when it would change nothing
unsafe fn find_target(td: Td, source: *mut Notebook, x: f64, y: f64) -> Option<DropTarget> {
    let nb = (*td).nb;
    if source.is_null() {
        return None;
    }
    let cur_page = gtk::gtk_notebook_get_current_page(source);
    let child = if cur_page >= 0 { nth_page(source, cur_page) } else { null_mut() };
    if child.is_null() {
        return None;
    }
    if let Some(accept) = (*td).accept {
        if accept(nb, source, child, (*td).data) == FALSE {
            return None;
        }
    } else {
        let g1 = gtk::gtk_notebook_get_group_name(nb);
        let g2 = gtk::gtk_notebook_get_group_name(source);
        if g1.is_null() || g2.is_null() || CStr::from_ptr(g1) != CStr::from_ptr(g2) {
            return None;
        }
    }

    let shown = gtk::gtk_notebook_get_current_page(nb);
    let shown_child = if shown >= 0 { nth_page(nb, shown) } else { null_mut() };
    let page_area = bounds_in(shown_child, nb.cast()).unwrap_or(PaneRect {
        x: 0.0,
        y: 0.0,
        width: gtk::gtk_widget_get_width(nb.cast()) as f64,
        height: gtk::gtk_widget_get_height(nb.cast()) as f64,
    });

    if let Some(swap) = (*td).swap {
        if source != nb && shift_held() && swap(nb, child, FALSE, (*td).data) != FALSE {
            return Some(DropTarget { zone: PANE_ZONE_CENTER, index: -1, swap: true, shown: page_area });
        }
    }

    if y < page_area.y {
        // Tab bar: insert at the pointer
        let mut bar = PaneRect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
        let index = tab_bar_index(nb, child, x, &mut bar);
        if source == nb && index == gtk::gtk_notebook_page_num(nb, child) {
            return None;
        }
        return Some(DropTarget { zone: PANE_ZONE_CENTER, index, swap: false, shown: bar });
    }

    let zone = if (*td).can_split { pane_drop_zone(&page_area, x, y) } else { PANE_ZONE_CENTER };
    if source == nb && (zone == PANE_ZONE_CENTER || gtk::gtk_notebook_get_n_pages(nb) <= 1) {
        return None;
    }
    Some(DropTarget { zone, index: -1, swap: false, shown: pane_zone_rect(&page_area, zone) })
}

// --- Drop target lifecycle and tracking ------------------------------------

unsafe fn poll_stop(td: Td) {
    (*td).dest = null_mut();
    if (*td).poll != 0 {
        glib::g_source_remove((*td).poll);
        (*td).poll = 0;
    }
}

/// While a tab is dragged over nb, its pages ignore the pointer: a text
/// view would otherwise scroll when the drag nears its edges
unsafe fn set_pages_targetable(td: Td, targetable: bool) {
    if (*td).pages_untargetable == !targetable {
        return;
    }
    (*td).pages_untargetable = !targetable;
    let n = gtk::gtk_notebook_get_n_pages((*td).nb);
    for i in 0..n {
        gtk::gtk_widget_set_can_target(nth_page((*td).nb, i), targetable as Gboolean);
    }
}

unsafe fn tab_drop_reset(td: Td) {
    if td.is_null() {
        return;
    }
    poll_stop(td);
    set_pages_targetable(td, true);
    if !(*td).nb.is_null() && is_a((*td).nb.cast(), gtk::gtk_widget_get_type()) {
        indicator_hide((*td).nb.cast());
    }
}

unsafe extern "C" fn tab_drop_free(p: *mut c_void) {
    let td = p as Td;
    if td.is_null() {
        return;
    }
    if active_hover() == td {
        set_active_hover(null_mut());
    }
    tab_drop_reset(td);
    drop(Box::from_raw(td));
}

/// Apply a drop accepted on td.nb
unsafe fn apply_drop(td: Td, child: *mut Widget, t: &DropTarget) {
    if t.swap {
        if let Some(swap) = (*td).swap {
            if swap((*td).nb, child, TRUE, (*td).data) != FALSE {
                return;
            }
        }
    }
    if let Some(f) = (*td).on_drop {
        f((*td).nb, child, t.zone, t.index, (*td).data);
    }
}

unsafe fn pending_finish(pd: *mut PendingDrag) {
    if (*pd).source.is_null() {
        return;
    }
    let source = (*pd).source;
    (*pd).source = null_mut();
    if let Some(f) = (*pd).on_done {
        f(source, (*pd).data);
    }
    gobject::g_object_unref(source.cast());
}

unsafe extern "C" fn pending_free(p: *mut c_void) {
    pending_finish(p.cast());
    drop(Box::from_raw(p as *mut PendingDrag));
}

unsafe fn drag_over(drag: *mut gdk::GdkDrag) {
    let td = active_hover();
    if !td.is_null() {
        tab_drop_reset(td);
        set_active_hover(null_mut());
    }
    let pd = data(drag.cast(), PENDING_KEY) as *mut PendingDrag;
    if !pd.is_null() {
        pending_finish(pd);
    }
}

unsafe extern "C" fn on_drag_ended(drag: *mut gdk::GdkDrag, _data: *mut c_void) {
    drag_over(drag);
}

/// A cancelled drag must not emit dnd-finished: GtkNotebook and GDK drag
/// state machines treat cancel and finish as mutually exclusive. Clean up
/// pending drag tracking without forcing a finish event.
unsafe extern "C" fn on_drag_cancelled(drag: *mut gdk::GdkDrag, _reason: gdk::GdkDragCancelReason,
                                       _data: *mut c_void) {
    drag_over(drag);
}

/// Follow the tab drag currently over a notebook of ours until it ends, to
/// report it to on_done once GTK no longer uses the source notebook (the
/// drag still signals it after the drop)
unsafe fn watch_drag(dest: *mut gtk::GtkDropTarget, source: *mut Notebook, td: Td) {
    let drag = current_drag(dest);
    if drag.is_null() || !data(drag.cast(), PENDING_KEY).is_null() {
        return;
    }
    // The source notebook's own handler: it may belong to another group
    let mut src_td = data(source.cast(), TAB_DROP_KEY) as Td;
    if src_td.is_null() {
        src_td = td;
    }
    let pd = Box::into_raw(Box::new(PendingDrag {
        source: gobject::g_object_ref(source.cast()).cast(),
        on_done: (*src_td).on_done,
        data: (*src_td).data,
    }));
    gobject::g_object_set_data_full(drag.cast(), PENDING_KEY.as_ptr(), pd.cast(), Some(pending_free));
    type EndHandler = unsafe extern "C" fn(*mut gdk::GdkDrag, *mut c_void);
    type CancelHandler = unsafe extern "C" fn(*mut gdk::GdkDrag, gdk::GdkDragCancelReason, *mut c_void);
    connect(drag.cast(), c"dnd-finished", callback!(on_drag_ended, EndHandler), null_mut());
    connect(drag.cast(), c"cancel", callback!(on_drag_cancelled, CancelHandler), null_mut());
}

unsafe extern "C" fn on_drop_motion(dest: *mut gtk::GtkDropTarget, x: c_double, y: c_double, d: *mut c_void)
                                    -> gdk::GdkDragAction {
    let td = d as Td;
    (*td).x = x;
    (*td).y = y;
    (*td).shift = shift_held();
    match find_target(td, drag_source(dest), x, y) {
        None => {
            indicator_hide((*td).nb.cast());
            0
        }
        Some(t) => {
            indicator_show((*td).nb.cast(), &t.shown, t.swap);
            gdk::GDK_ACTION_MOVE
        }
    }
}

/// GDK sends no motion when only a modifier changes: follow Shift while the
/// tab is over nb so the highlight shows move or swap at once
unsafe extern "C" fn on_shift_poll(d: *mut c_void) -> Gboolean {
    let td = d as Td;
    if (*td).dest.is_null() {
        (*td).poll = 0;
        return glib::G_SOURCE_REMOVE;
    }
    if shift_held() != (*td).shift {
        on_drop_motion((*td).dest, (*td).x, (*td).y, d);
    }
    glib::G_SOURCE_CONTINUE
}

unsafe extern "C" fn on_drop_enter(dest: *mut gtk::GtkDropTarget, x: c_double, y: c_double, d: *mut c_void)
                                   -> gdk::GdkDragAction {
    let td = d as Td;
    let active = active_hover();
    if !active.is_null() && active != td {
        tab_drop_reset(active);
    }
    set_active_hover(td);
    let source = drag_source(dest);
    if !source.is_null() {
        watch_drag(dest, source, td);
        set_pages_targetable(td, false);
        (*td).dest = dest;
        if (*td).swap.is_some() && (*td).poll == 0 {
            (*td).poll = glib::g_timeout_add(50, Some(on_shift_poll), d);
        }
    }
    on_drop_motion(dest, x, y, d)
}

unsafe extern "C" fn on_drop_leave(_dest: *mut gtk::GtkDropTarget, d: *mut c_void) {
    let td = d as Td;
    if active_hover() == td {
        set_active_hover(null_mut());
    }
    tab_drop_reset(td);
}

unsafe extern "C" fn on_drop(dest: *mut gtk::GtkDropTarget, value: *const gobject::GValue, x: c_double,
                             y: c_double, d: *mut c_void) -> Gboolean {
    let td = d as Td;
    if active_hover() == td {
        set_active_hover(null_mut());
    }
    tab_drop_reset(td);

    if gobject::g_type_check_value_holds(value, gtk::gtk_notebook_page_get_type()) == FALSE {
        return FALSE;
    }
    let page = gobject::g_value_get_object(value) as *mut gtk::GtkNotebookPage;
    let child = if page.is_null() { null_mut() } else { gtk::gtk_notebook_page_get_child(page) };
    if child.is_null() {
        return FALSE;
    }

    let source = drag_source(dest);
    let Some(t) = find_target(td, source, x, y) else {
        // Dropped back onto its own notebook without moving: accept as a no-op
        return (source == (*td).nb) as Gboolean;
    };
    watch_drag(dest, source, td);
    apply_drop(td, child, &t);
    TRUE
}

// --- Tab drag without GDK drag and drop (Windows) --------------------------
//
// On Windows, GTK's drag thread crashes in DoDragDrop when a notebook tab is
// dragged. There each notebook follows the drag of its tabs itself: once
// the pointer leaves the tab bar, a capture gesture claims the press, which
// stops GtkNotebook from starting its own drag, and the drop goes through
// find_target() and apply_drop() as above.

struct InternalDrag {
    td: Td,               // the notebook the tab is dragged from
    child: *mut Widget,   // the pressed page, ref
    start_x: f64,
    start_y: f64,
    last_x: f64,          // pointer, in td.nb coordinates
    last_y: f64,
    dragging: bool,
    over: *mut Notebook,  // notebook under the pointer, ref
    over_x: f64,          // pointer, in `over` coordinates
    over_y: f64,
    shift: bool,          // Shift state at the last refresh
    poll: c_uint,         // refreshes the highlight when Shift changes
    saved_cursor: *mut gdk::GdkCursor, // cursor of the window before the drag, ref
}

type Ig = *mut InternalDrag;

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

/// The detachable page whose tab is at (x, y) of nb, else NULL
unsafe fn tab_page_at(nb: *mut Notebook, x: f64, y: f64) -> *mut Widget {
    let n = gtk::gtk_notebook_get_n_pages(nb);
    for i in 0..n {
        let page = nth_page(nb, i);
        if let Some(r) = tab_bounds(nb, page) {
            if x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height {
                return if gtk::gtk_notebook_get_tab_detachable(nb, page) != FALSE { page } else { null_mut() };
            }
        }
    }
    null_mut()
}

/// Whether (x, y) of nb is far enough from the tabs to start a drag: sooner
/// than GtkNotebook would start its own
unsafe fn away_from_tab_bar(nb: *mut Notebook, x: f64, y: f64) -> bool {
    let mut threshold: c_int = 8;
    gobject::g_object_get(gtk::gtk_widget_get_settings(nb.cast()).cast(), c"gtk-dnd-drag-threshold".as_ptr(),
                          &mut threshold as *mut c_int, null_mut::<c_char>());
    let margin = threshold as f64 * 2.0; // within GtkNotebook's own margin (4x)
    let mut bar: Option<(f64, f64, f64, f64)> = None;
    let n = gtk::gtk_notebook_get_n_pages(nb);
    for i in 0..n {
        let Some(r) = tab_bounds(nb, nth_page(nb, i)) else {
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

unsafe fn internal_set_over(ig: Ig, over: *mut Notebook) {
    if (*ig).over == over {
        return;
    }
    if !(*ig).over.is_null() {
        indicator_hide((*ig).over.cast());
        gobject::g_object_unref((*ig).over.cast());
    }
    (*ig).over = if over.is_null() { null_mut() } else { gobject::g_object_ref(over.cast()).cast() };
}

/// The notebook of ours under (x, y) of the source notebook, and the point
/// in its coordinates
unsafe fn notebook_under(src: *mut Widget, x: f64, y: f64) -> Option<(*mut Notebook, f64, f64)> {
    let root = gtk::gtk_widget_get_root(src) as *mut Widget;
    let mut p = point(0.0, 0.0);
    if root.is_null() || gtk::gtk_widget_compute_point(src, root, &point(x, y), &mut p) == FALSE {
        return None;
    }
    let mut w = gtk::gtk_widget_pick(root, p.x as f64, p.y as f64, gtk::GTK_PICK_DEFAULT);
    while !w.is_null() && !(is_a(w.cast(), gtk::gtk_notebook_get_type()) && !data(w.cast(), TAB_DROP_KEY).is_null()) {
        w = gtk::gtk_widget_get_parent(w);
    }
    let mut q = point(0.0, 0.0);
    if w.is_null() || gtk::gtk_widget_compute_point(root, w, &p, &mut q) == FALSE {
        return None;
    }
    Some((w.cast(), q.x as f64, q.y as f64))
}

/// Follow the pointer at (x, y) of the source notebook: highlight the target
unsafe fn internal_track(ig: Ig, x: f64, y: f64) {
    (*ig).last_x = x;
    (*ig).last_y = y;
    (*ig).shift = shift_held();
    let (over, ox, oy) = notebook_under((*(*ig).td).nb.cast(), x, y).unwrap_or((null_mut(), 0.0, 0.0));
    internal_set_over(ig, over);
    (*ig).over_x = ox;
    (*ig).over_y = oy;
    if over.is_null() {
        return;
    }
    let target = data(over.cast(), TAB_DROP_KEY) as Td;
    match find_target(target, (*(*ig).td).nb, ox, oy) {
        Some(t) => indicator_show(over.cast(), &t.shown, t.swap),
        None => indicator_hide(over.cast()),
    }
}

unsafe extern "C" fn on_internal_shift_poll(d: *mut c_void) -> Gboolean {
    let ig = d as Ig;
    if !(*ig).dragging {
        (*ig).poll = 0;
        return glib::G_SOURCE_REMOVE;
    }
    if shift_held() != (*ig).shift {
        internal_track(ig, (*ig).last_x, (*ig).last_y);
    }
    glib::G_SOURCE_CONTINUE
}

unsafe fn clear_object<T>(slot: &mut *mut T) {
    if !slot.is_null() {
        let o = *slot;
        *slot = null_mut();
        gobject::g_object_unref(o.cast());
    }
}

/// End the drag (dropped or not)
unsafe fn internal_stop(ig: Ig) {
    if (*ig).dragging {
        let root = gtk::gtk_widget_get_root((*(*ig).td).nb.cast()) as *mut Widget;
        if !root.is_null() {
            gtk::gtk_widget_set_cursor(root, (*ig).saved_cursor);
        }
    }
    clear_object(&mut (*ig).saved_cursor);
    (*ig).dragging = false;
    if (*ig).poll != 0 {
        glib::g_source_remove((*ig).poll);
        (*ig).poll = 0;
    }
    internal_set_over(ig, null_mut());
    clear_object(&mut (*ig).child);
}

unsafe extern "C" fn internal_drag_free(d: *mut c_void) {
    internal_stop(d.cast());
    drop(Box::from_raw(d as Ig));
}

unsafe extern "C" fn on_internal_drag_begin(gesture: *mut gtk::GtkGestureDrag, x: c_double, y: c_double,
                                            d: *mut c_void) {
    let ig = d as Ig;
    internal_stop(ig);
    let page = tab_page_at((*(*ig).td).nb, x, y);
    if page.is_null() {
        gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_DENIED);
        return;
    }
    (*ig).child = gobject::g_object_ref(page.cast()).cast();
    (*ig).start_x = x;
    (*ig).start_y = y;
}

unsafe extern "C" fn on_internal_drag_update(gesture: *mut gtk::GtkGestureDrag, dx: c_double, dy: c_double,
                                             d: *mut c_void) {
    let ig = d as Ig;
    let nb = (*(*ig).td).nb;
    let x = (*ig).start_x + dx;
    let y = (*ig).start_y + dy;
    if (*ig).child.is_null() {
        return;
    }
    if !(*ig).dragging {
        let num = gtk::gtk_notebook_page_num(nb, (*ig).child);
        if !away_from_tab_bar(nb, x, y) {
            return;
        }
        if num < 0 {
            gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_DENIED);
            return;
        }
        // Claiming cancels GtkNotebook's press: it starts no drag of its own
        gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
        (*ig).dragging = true;
        gtk::gtk_notebook_set_current_page(nb, num); // find_target() drags the shown page
        let root = gtk::gtk_widget_get_root(nb.cast()) as *mut Widget;
        if !root.is_null() {
            let cursor = gtk::gtk_widget_get_cursor(root);
            (*ig).saved_cursor = if cursor.is_null() { null_mut() } else { gobject::g_object_ref(cursor.cast()).cast() };
            gtk::gtk_widget_set_cursor_from_name(root, c"grabbing".as_ptr());
        }
        (*ig).poll = glib::g_timeout_add(50, Some(on_internal_shift_poll), d);
    }
    internal_track(ig, x, y);
}

unsafe extern "C" fn on_internal_drag_end(_gesture: *mut gtk::GtkGestureDrag, dx: c_double, dy: c_double,
                                          d: *mut c_void) {
    let ig = d as Ig;
    if !(*ig).dragging || (*ig).child.is_null() {
        internal_stop(ig);
        return;
    }
    internal_track(ig, (*ig).start_x + dx, (*ig).start_y + dy);
    let source: *mut Notebook = gobject::g_object_ref((*(*ig).td).nb.cast()).cast();
    let on_done = (*(*ig).td).on_done;
    let done_data = (*(*ig).td).data;
    let child: *mut Widget = gobject::g_object_ref((*ig).child.cast()).cast();
    let over: *mut Notebook =
        if (*ig).over.is_null() { null_mut() } else { gobject::g_object_ref((*ig).over.cast()).cast() };
    let (ox, oy) = ((*ig).over_x, (*ig).over_y);
    internal_stop(ig);

    let target = if over.is_null() { null_mut() } else { data(over.cast(), TAB_DROP_KEY) as Td };
    if !target.is_null() {
        if let Some(t) = find_target(target, source, ox, oy) {
            apply_drop(target, child, &t);
        }
    }
    if let Some(f) = on_done {
        f(source, done_data);
    }
    if !over.is_null() {
        gobject::g_object_unref(over.cast());
    }
    gobject::g_object_unref(child.cast());
    gobject::g_object_unref(source.cast());
}

unsafe extern "C" fn on_internal_drag_cancel(_gesture: *mut gtk::GtkGesture, _sequence: *mut gdk::GdkEventSequence,
                                             d: *mut c_void) {
    internal_stop(d.cast());
}

unsafe fn internal_drag_attach(td: Td) {
    let gesture = gtk::gtk_gesture_drag_new();
    gtk::gtk_gesture_single_set_button(gesture.cast(), gdk::GDK_BUTTON_PRIMARY as c_uint);
    // Capture: sees the press and the motion before GtkNotebook
    gtk::gtk_event_controller_set_propagation_phase(gesture.cast(), gtk::GTK_PHASE_CAPTURE);
    let ig = Box::into_raw(Box::new(InternalDrag {
        td,
        child: null_mut(),
        start_x: 0.0,
        start_y: 0.0,
        last_x: 0.0,
        last_y: 0.0,
        dragging: false,
        over: null_mut(),
        over_x: 0.0,
        over_y: 0.0,
        shift: false,
        poll: 0,
        saved_cursor: null_mut(),
    }));
    gobject::g_object_set_data_full(gesture.cast(), INTERNAL_DRAG_KEY.as_ptr(), ig.cast(), Some(internal_drag_free));
    type PointHandler = unsafe extern "C" fn(*mut gtk::GtkGestureDrag, c_double, c_double, *mut c_void);
    type CancelHandler = unsafe extern "C" fn(*mut gtk::GtkGesture, *mut gdk::GdkEventSequence, *mut c_void);
    connect(gesture.cast(), c"drag-begin", callback!(on_internal_drag_begin, PointHandler), ig.cast());
    connect(gesture.cast(), c"drag-update", callback!(on_internal_drag_update, PointHandler), ig.cast());
    connect(gesture.cast(), c"drag-end", callback!(on_internal_drag_end, PointHandler), ig.cast());
    connect(gesture.cast(), c"cancel", callback!(on_internal_drag_cancel, CancelHandler), ig.cast());
    gtk::gtk_widget_add_controller((*td).nb.cast(), gesture.cast());
}

/// Accept tab drops on nb. Without can_split every drop moves the tab into
/// nb. Leading pages that are not detachable (fixed tabs) stay first.
/// on_done is called for the notebooks tabs are dragged out of.
///
/// # Safety
/// `nb` is NULL or a GObject; the functions take `data`.
#[no_mangle]
pub unsafe extern "C" fn tab_drop_attach(nb: *mut Notebook, can_split: Gboolean, on_drop_func: TabDropFunc,
                                         on_done: TabDragDoneFunc, d: *mut c_void) {
    if !(is_a(nb.cast(), gtk::gtk_notebook_get_type()) && on_drop_func.is_some()) {
        return_if_fail_warning(c"tab_drop_attach", c"GTK_IS_NOTEBOOK(nb) && on_drop_func != NULL");
        return;
    }
    let td = Box::into_raw(Box::new(TabDrop {
        nb,
        can_split: can_split != FALSE,
        on_drop: on_drop_func,
        on_done,
        accept: None,
        swap: None,
        data: d,
        pages_untargetable: false,
        dest: null_mut(),
        x: 0.0,
        y: 0.0,
        poll: 0,
        shift: false,
    }));
    gobject::g_object_set_data_full(nb.cast(), TAB_DROP_KEY.as_ptr(), td.cast(), Some(tab_drop_free));

    let dest = gtk::gtk_drop_target_new(gtk::gtk_notebook_page_get_type(), gdk::GDK_ACTION_MOVE);
    // Capture: handle tab bar drops too, before GtkNotebook's own target
    gtk::gtk_event_controller_set_propagation_phase(dest.cast(), gtk::GTK_PHASE_CAPTURE);
    type PointHandler = unsafe extern "C" fn(*mut gtk::GtkDropTarget, c_double, c_double, *mut c_void)
                                             -> gdk::GdkDragAction;
    type LeaveHandler = unsafe extern "C" fn(*mut gtk::GtkDropTarget, *mut c_void);
    type DropHandler = unsafe extern "C" fn(*mut gtk::GtkDropTarget, *const gobject::GValue, c_double, c_double,
                                            *mut c_void) -> Gboolean;
    connect(dest.cast(), c"enter", callback!(on_drop_enter, PointHandler), td.cast());
    connect(dest.cast(), c"motion", callback!(on_drop_motion, PointHandler), td.cast());
    connect(dest.cast(), c"leave", callback!(on_drop_leave, LeaveHandler), td.cast());
    connect(dest.cast(), c"drop", callback!(on_drop, DropHandler), td.cast());
    gtk::gtk_widget_add_controller(nb.cast(), dest.cast());

    if internal_tab_drag_enabled() {
        internal_drag_attach(td);
    }
}

/// Let accept decide which tabs nb takes (by default: those of notebooks
/// of its group), tabs of other groups included; call after
/// tab_drop_attach()
///
/// # Safety
/// `nb` is NULL or a GObject.
#[no_mangle]
pub unsafe extern "C" fn tab_drop_set_accept(nb: *mut Notebook, accept: TabAcceptFunc) {
    let td = data(nb.cast(), TAB_DROP_KEY) as Td;
    if td.is_null() {
        return_if_fail_warning(c"tab_drop_set_accept", c"td != NULL");
        return;
    }
    (*td).accept = accept;
}

/// Enable the Shift swap on nb; call after tab_drop_attach()
///
/// # Safety
/// `nb` is NULL or a GObject.
#[no_mangle]
pub unsafe extern "C" fn tab_drop_set_swap(nb: *mut Notebook, swap: TabSwapFunc) {
    let td = data(nb.cast(), TAB_DROP_KEY) as Td;
    if td.is_null() {
        return_if_fail_warning(c"tab_drop_set_swap", c"td != NULL");
        return;
    }
    (*td).swap = swap;
}
