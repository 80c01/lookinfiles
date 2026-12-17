//! Minimaps (src/widgets/minimap.h): a scaled drawing of a text view beside
//! it (minimap_render.rs), shown while the text is taller than the view; it
//! is the view's vertical scrollbar then (click, drag, wheel), as in VS
//! Code. The preview has one (app->viewer_minimap), as do the Help tab and
//! editor tabs.
//!
//! Written on the C API of GTK, as the C was.

use super::minimap_render::{cache_clear, cache_mark_resized, cache_mark_stale, draw_content, geometry, MinimapCache,
                            MINIMAP_WIDTH, SETTLE_MS};
use crate::core::app_types::AppData;
use crate::widgets::diff_gutter::diff_gutter_add_companion;
use crate::widgets::minimap_geometry::{minimap_geometry_value_centered, minimap_geometry_value_for_slider,
                                       MinimapGeometry};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

/// A visibility change that may come from a height estimate is checked
/// again one frame later (SETTLE_MS), at most MAX_WAITS times (about
/// 100 ms)
const MAX_WAITS: c_uint = 6;
const MIN_LINE_PX: f64 = 10.0;

/// An extern "C" callback of any signature as the GCallback g_signal_connect_data() takes
macro_rules! callback {
    ($f:expr, $t:ty) => {
        std::mem::transmute::<$t, unsafe extern "C" fn()>($f)
    };
}

// --- The scrollbar ---------------------------------------------------------

/// While the minimap is shown it is the vertical scrollbar (click / drag),
/// as in VS Code: hide GTK's overlay scrollbar, which would be drawn over
/// the end of long lines. Wheel and keyboard scrolling are unchanged.
unsafe fn sync_vertical_scrollbar(view: *mut Widget, minimap_shown: bool) {
    let sw = if view.is_null() { null_mut() } else { gtk::gtk_widget_get_ancestor(view, gtk::gtk_scrolled_window_get_type()) };
    if sw.is_null() {
        return;
    }
    let (mut h, mut v) = (0, 0);
    gtk::gtk_scrolled_window_get_policy(sw.cast(), &mut h, &mut v);
    let want = if minimap_shown { gtk::GTK_POLICY_EXTERNAL } else { gtk::GTK_POLICY_AUTOMATIC };
    if v != want {
        gtk::gtk_scrolled_window_set_policy(sw.cast(), h, want);
    }
}

/// Whether the text has enough lines to fill more than the viewer even
/// with the smallest line height: a short text hides the minimap at once
unsafe fn may_need_bar(view: *mut Widget, page: f64) -> bool {
    let buffer = gtk::gtk_text_view_get_buffer(view.cast());
    !buffer.is_null() && gtk::gtk_text_buffer_get_line_count(buffer) as f64 * MIN_LINE_PX > page
}

/// What the last visibility check saw, kept on the minimap widget
#[derive(Default)]
struct VisState {
    view_w: c_int,
    view_h: c_int,
    upper: f64,
    page: f64,
    waits: c_uint,
}

unsafe extern "C" fn vis_state_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut VisState));
}

/// While a text is laid out or its viewer resized, GtkTextView may report
/// an estimated height for a frame: following it makes the minimap flicker.
/// Such a change is confirmed on the next frame: showing after a resize,
/// and hiding while the size or height is still moving for a text long
/// enough to need the minimap. Everything else applies at once, as does any
/// change while the view is off screen (nothing can be seen flickering).
unsafe fn vis_must_wait(minimap: *mut Widget, view: *mut Widget, useful: bool) -> bool {
    let mut st = gobject::g_object_get_data(minimap.cast(), c"minimap-vis".as_ptr()) as *mut VisState;
    if st.is_null() {
        st = Box::into_raw(Box::default());
        gobject::g_object_set_data_full(minimap.cast(), c"minimap-vis".as_ptr(), st.cast(), Some(vis_state_free));
    }
    let st = &mut *st;
    let adj = gtk::gtk_scrollable_get_vadjustment(view.cast());
    let w = gtk::gtk_widget_get_width(view);
    let h = gtk::gtk_widget_get_height(view);
    let upper = if adj.is_null() { 0.0 } else { gtk::gtk_adjustment_get_upper(adj) };
    let page = if adj.is_null() { 0.0 } else { gtk::gtk_adjustment_get_page_size(adj) };
    let resized = w != st.view_w || h != st.view_h;
    let settled = upper == st.upper && page == st.page;
    st.view_w = w;
    st.view_h = h;
    st.upper = upper;
    st.page = page;

    let shown = gtk::gtk_widget_get_visible(minimap) != FALSE;
    let mut wait = false;
    if shown != useful && gtk::gtk_widget_get_mapped(view) != FALSE {
        wait = if useful { resized } else { (resized || !settled) && may_need_bar(view, page) };
    }
    // Content that keeps moving (panel drag, loading) gets its answer anyway
    if wait {
        st.waits += 1;
        if st.waits > MAX_WAITS {
            wait = false;
        }
    }
    if !wait {
        st.waits = 0;
    }
    wait
}

thread_local! {
    static DEBUG: Cell<i8> = const { Cell::new(-1) };
}

/// LOOKIN_DEBUG_MINIMAP=1: print each show / hide (and each wait) with its
/// time, to spot flicker that lasts too little to be seen on a screenshot
fn debug_minimap() -> bool {
    DEBUG.with(|d| {
        if d.get() < 0 {
            // SAFETY: a C string
            d.set(unsafe { !glib::g_getenv(c"LOOKIN_DEBUG_MINIMAP".as_ptr()).is_null() } as i8);
        }
        d.get() != 0
    })
}

unsafe fn debug_minimap_log(who: *const c_char, what: &CStr, view: *mut Widget) {
    let adj = gtk::gtk_scrollable_get_vadjustment(view.cast());
    glib::g_printerr(c"minimap %s %s: %.1f ms (view %dx%d, upper %.0f, page %.0f)\n".as_ptr(), who, what.as_ptr(),
                     glib::g_get_monotonic_time() as f64 / 1000.0, gtk::gtk_widget_get_width(view),
                     gtk::gtk_widget_get_height(view),
                     if adj.is_null() { 0.0 } else { gtk::gtk_adjustment_get_upper(adj) },
                     if adj.is_null() { 0.0 } else { gtk::gtk_adjustment_get_page_size(adj) });
}

// --- Minimap of a text view (the preview, the Help tab, editor tabs) -------

/// MinimapShownIf: extra condition to show a minimap
pub type ShownIf = Option<unsafe extern "C" fn(*mut c_void) -> Gboolean>;

struct ViewMinimap {
    minimap: *mut Widget,
    view: *mut Widget,
    cache: MinimapCache,
    dragging: bool,
    grab: f64,
    vis_source: c_uint,
    shown_if: ShownIf, // extra condition to show it, or NULL
    enabled: bool,     // FALSE: hidden by its tab (minimap_view_set_enabled())
    shown_data: *mut c_void,
    who: *const c_char, // its name in the LOOKIN_DEBUG_MINIMAP log
}

type Vm = *mut ViewMinimap;

thread_local! {
    /// Preferences → Editor → minimap (settings.ini: minimap): the choice
    /// of the minimaps made next
    static ENABLED: Cell<bool> = const { Cell::new(true) };
    /// Every minimap made by minimap_new_for_view(), newest first, to apply
    /// a change of it at once
    static ALL: RefCell<Vec<Vm>> = const { RefCell::new(Vec::new()) };
}

/// Show or hide the minimap now, or check again next frame
unsafe fn vis_update(vm: Vm, useful: bool) {
    let v = &mut *vm;
    if vis_must_wait(v.minimap, v.view, useful) {
        if debug_minimap() {
            debug_minimap_log(v.who, if useful { c"wait-show" } else { c"wait-hide" }, v.view);
        }
        v.vis_source = glib::g_timeout_add(SETTLE_MS, Some(view_minimap_vis_idle), vm.cast());
        return;
    }
    if (gtk::gtk_widget_get_visible(v.minimap) != FALSE) != useful {
        if !useful {
            cache_clear(&mut v.cache);
        }
        gtk::gtk_widget_set_visible(v.minimap, useful as Gboolean);
        if debug_minimap() {
            debug_minimap_log(v.who, if useful { c"show" } else { c"hide" }, v.view);
        }
    }
    sync_vertical_scrollbar(v.view, useful);
}

unsafe extern "C" fn view_minimap_free(data: *mut c_void) {
    let vm = data as Vm;
    ALL.with(|a| a.borrow_mut().retain(|x| *x != vm));
    if (*vm).vis_source != 0 {
        glib::g_source_remove((*vm).vis_source);
    }
    cache_clear(&mut (*vm).cache);
    drop(Box::from_raw(vm));
}

unsafe fn view_minimap_invalidate(vm: Vm) {
    cache_mark_stale(&mut (*vm).cache);
    if gtk::gtk_widget_get_visible((*vm).minimap) != FALSE {
        gtk::gtk_widget_queue_draw((*vm).minimap);
    }
}

unsafe extern "C" fn view_minimap_vis_idle(data: *mut c_void) -> Gboolean {
    let vm = data as Vm;
    let v = &mut *vm;
    v.vis_source = 0;
    if !v.enabled {
        // Turned off: hide now, nothing to confirm on the next frame
        if gtk::gtk_widget_get_visible(v.minimap) != FALSE {
            cache_clear(&mut v.cache);
            gtk::gtk_widget_set_visible(v.minimap, FALSE);
        }
        sync_vertical_scrollbar(v.view, false);
        return glib::G_SOURCE_REMOVE;
    }
    let adj = gtk::gtk_scrollable_get_vadjustment(v.view.cast());
    let useful = !adj.is_null()
                 && gtk::gtk_adjustment_get_upper(adj) > gtk::gtk_adjustment_get_page_size(adj) + 1.5
                 && v.shown_if.map_or(true, |f| f(v.shown_data) != FALSE);
    vis_update(vm, useful);
    glib::G_SOURCE_REMOVE
}

unsafe fn view_minimap_update_visibility(vm: Vm) {
    if (*vm).vis_source == 0 {
        (*vm).vis_source = glib::g_idle_add(Some(view_minimap_vis_idle), vm.cast());
    }
}

unsafe extern "C" fn on_draw(area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int, height: c_int,
                             data: *mut c_void) {
    let vm = &mut *(data as Vm);
    let view = vm.view as *mut gtk::GtkTextView;
    draw_content(area.cast(), cr, width, height, gtk::gtk_text_view_get_buffer(view), view, &mut vm.cache);
}

unsafe fn set_scroll(minimap: *mut Widget, text_view: *mut Widget, value: f64) {
    // Keep horizontal scroll locked to origin so left padding is never scrolled away
    let hadj = gtk::gtk_scrollable_get_hadjustment(text_view.cast());
    if !hadj.is_null() {
        let min_h = gtk::gtk_adjustment_get_lower(hadj);
        if gtk::gtk_adjustment_get_value(hadj) != min_h {
            gtk::gtk_adjustment_set_value(hadj, min_h);
        }
    }
    let vadj = gtk::gtk_scrollable_get_vadjustment(text_view.cast());
    gtk::gtk_adjustment_set_value(vadj, gtk::gtk_adjustment_get_lower(vadj) + value);
    gtk::gtk_widget_queue_draw(minimap);
}

/// Button press at y, as in VS Code: on the slider, start dragging it;
/// elsewhere, center the view on the line under the pointer, then drag from
/// there. grab is the pointer's distance to the slider top, kept while
/// dragging.
unsafe fn press_view(minimap: *mut Widget, text_view: *mut Widget, y: f64, grab: &mut f64) {
    let mut g = MinimapGeometry::default();
    if minimap.is_null() || text_view.is_null() || !geometry(minimap, text_view.cast(), &mut g) {
        return;
    }
    if y < g.slider_top || y > g.slider_top + g.slider_height {
        let vadj = gtk::gtk_scrollable_get_vadjustment(text_view.cast());
        let lower = gtk::gtk_adjustment_get_lower(vadj);
        set_scroll(minimap, text_view,
                   minimap_geometry_value_centered(&g, gtk::gtk_adjustment_get_upper(vadj) - lower,
                                                   gtk::gtk_adjustment_get_page_size(vadj), y));
        geometry(minimap, text_view.cast(), &mut g);
    }
    *grab = y - g.slider_top;
}

/// Pointer moved to y while dragging: move the slider with it
unsafe fn drag_view(minimap: *mut Widget, text_view: *mut Widget, y: f64, grab: f64) {
    let mut g = MinimapGeometry::default();
    if minimap.is_null() || text_view.is_null() || !geometry(minimap, text_view.cast(), &mut g) {
        return;
    }
    let vadj = gtk::gtk_scrollable_get_vadjustment(text_view.cast());
    let lower = gtk::gtk_adjustment_get_lower(vadj);
    set_scroll(minimap, text_view,
               minimap_geometry_value_for_slider(&g, gtk::gtk_adjustment_get_upper(vadj) - lower,
                                                 gtk::gtk_adjustment_get_page_size(vadj),
                                                 gtk::gtk_widget_get_height(minimap) as f64, y - grab));
}

/// Mouse wheel over the minimap scrolls the text view: one notch moves a
/// tenth of a page (at least 3 lines' worth), touchpads by pixels
unsafe extern "C" fn on_wheel(ctrl: *mut gtk::GtkEventControllerScroll, _dx: f64, dy: f64, data: *mut c_void)
                              -> Gboolean {
    let vadj = gtk::gtk_scrollable_get_vadjustment(data.cast());
    if vadj.is_null() || dy == 0.0 {
        return FALSE;
    }
    let page = gtk::gtk_adjustment_get_page_size(vadj);
    let mut step = dy;
    if gtk::gtk_event_controller_scroll_get_unit(ctrl) == gdk::GDK_SCROLL_UNIT_WHEEL {
        step = dy * (page / 10.0).max(48.0);
    }
    let min_v = gtk::gtk_adjustment_get_lower(vadj);
    let max_v = min_v.max(gtk::gtk_adjustment_get_upper(vadj) - page);
    let v = gtk::gtk_adjustment_get_value(vadj) + step;
    // CLAMP(v, min_v, max_v)
    gtk::gtk_adjustment_set_value(vadj, if v > max_v { max_v } else if v < min_v { min_v } else { v });
    TRUE
}

unsafe extern "C" fn on_pressed(_g: *mut gtk::GtkGestureClick, _n: c_int, _x: f64, y: f64, data: *mut c_void) {
    let vm = &mut *(data as Vm);
    vm.dragging = true;
    press_view(vm.minimap, vm.view, y, &mut vm.grab);
}

unsafe extern "C" fn on_motion(_c: *mut gtk::GtkEventControllerMotion, _x: f64, y: f64, data: *mut c_void) {
    let vm = &mut *(data as Vm);
    if vm.dragging {
        drag_view(vm.minimap, vm.view, y, vm.grab);
    }
}

unsafe extern "C" fn on_released(_g: *mut gtk::GtkGestureClick, _n: c_int, _x: f64, _y: f64, data: *mut c_void) {
    (*(data as Vm)).dragging = false;
}

unsafe fn vm_of(minimap: *mut Widget) -> Vm {
    if minimap.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(minimap.cast(), c"view-minimap".as_ptr()) as Vm
    }
}

/// Text, layout or tag colours (theme) changed: redraw from scratch
unsafe extern "C" fn on_stale(data: *mut c_void) {
    let vm = vm_of(data.cast());
    if !vm.is_null() {
        view_minimap_invalidate(vm);
        view_minimap_update_visibility(vm);
    }
}

/// Size of the view or of the minimap changed
unsafe extern "C" fn on_geometry(data: *mut c_void) {
    let vm = vm_of(data.cast());
    if !vm.is_null() {
        cache_mark_resized((*vm).minimap, &mut (*vm).cache);
        if gtk::gtk_widget_get_visible((*vm).minimap) != FALSE {
            gtk::gtk_widget_queue_draw((*vm).minimap);
        }
        view_minimap_update_visibility(vm);
    }
}

unsafe extern "C" fn on_scroll(_adjustment: *mut gtk::GtkAdjustment, data: *mut c_void) {
    if gtk::gtk_widget_get_visible(data.cast()) != FALSE {
        gtk::gtk_widget_queue_draw(data.cast());
    }
}

unsafe extern "C" fn on_realize(_widget: *mut Widget, data: *mut c_void) {
    view_minimap_update_visibility(data as Vm);
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type ClickHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);
type DataHandler = unsafe extern "C" fn(*mut c_void);

/// A minimap beside text_view (already in its GtkScrolledWindow), shown
/// while the text is taller than the view; it frees its state with the
/// widget. who names it in the LOOKIN_DEBUG_MINIMAP log ("preview",
/// "help", "editor").
///
/// # Safety
/// `text_view` is a GtkTextView, `who` a static C string.
#[no_mangle]
pub unsafe extern "C" fn minimap_new_for_view(text_view: *mut Widget, who: *const c_char) -> *mut Widget {
    let minimap = gtk::gtk_drawing_area_new();
    let vm = Box::into_raw(Box::new(ViewMinimap {
        minimap,
        view: text_view,
        cache: MinimapCache::default(),
        dragging: false,
        grab: 0.0,
        vis_source: 0,
        shown_if: None,
        enabled: ENABLED.with(Cell::get),
        shown_data: null_mut(),
        who,
    }));
    gtk::gtk_drawing_area_set_content_width(minimap.cast(), MINIMAP_WIDTH);
    gtk::gtk_widget_set_size_request(minimap, MINIMAP_WIDTH, -1);
    gtk::gtk_widget_set_vexpand(minimap, TRUE);
    gtk::gtk_widget_set_visible(minimap, FALSE);
    gobject::g_object_set_data_full(minimap.cast(), c"view-minimap".as_ptr(), vm.cast(), Some(view_minimap_free));
    ALL.with(|a| a.borrow_mut().insert(0, vm));
    gtk::gtk_drawing_area_set_draw_func(minimap.cast(), Some(on_draw), vm.cast(), None);

    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gdk::GDK_BUTTON_PRIMARY as c_uint);
    connect(click.cast(), c"pressed", callback!(on_pressed, ClickHandler), vm.cast());
    connect(click.cast(), c"released", callback!(on_released, ClickHandler), vm.cast());
    gtk::gtk_widget_add_controller(minimap, click.cast());
    let motion = gtk::gtk_event_controller_motion_new();
    type MotionHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerMotion, f64, f64, *mut c_void);
    connect(motion.cast(), c"motion", callback!(on_motion, MotionHandler), vm.cast());
    gtk::gtk_widget_add_controller(minimap, motion);
    // Mouse wheel over the minimap scrolls text_view
    let scroll = gtk::gtk_event_controller_scroll_new(gtk::GTK_EVENT_CONTROLLER_SCROLL_VERTICAL);
    type WheelHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerScroll, f64, f64, *mut c_void) -> Gboolean;
    connect(scroll.cast(), c"scroll", callback!(on_wheel, WheelHandler), text_view.cast());
    gtk::gtk_widget_add_controller(minimap, scroll);
    type RealizeHandler = unsafe extern "C" fn(*mut Widget, *mut c_void);
    connect(minimap.cast(), c"realize", callback!(on_realize, RealizeHandler), vm.cast());
    gobject::g_signal_connect_data(minimap.cast(), c"resize".as_ptr(), Some(callback!(on_geometry, DataHandler)),
                                   minimap.cast(), None, gobject::G_CONNECT_SWAPPED);

    // Signals of longer-lived objects: disconnected with the minimap
    let buffer = gtk::gtk_text_view_get_buffer(text_view.cast());
    gobject::g_signal_connect_object(buffer.cast(), c"changed".as_ptr(), Some(callback!(on_stale, DataHandler)),
                                     minimap.cast(), gobject::G_CONNECT_SWAPPED);
    gobject::g_signal_connect_object(gtk::gtk_text_buffer_get_tag_table(buffer).cast(), c"tag-changed".as_ptr(),
                                     Some(callback!(on_stale, DataHandler)), minimap.cast(), gobject::G_CONNECT_SWAPPED);
    let vadj = gtk::gtk_scrollable_get_vadjustment(text_view.cast());
    if !vadj.is_null() {
        type ScrollHandler = unsafe extern "C" fn(*mut gtk::GtkAdjustment, *mut c_void);
        gobject::g_signal_connect_object(vadj.cast(), c"value-changed".as_ptr(),
                                         Some(callback!(on_scroll, ScrollHandler)), minimap.cast(), 0);
        gobject::g_signal_connect_object(vadj.cast(), c"changed".as_ptr(), Some(callback!(on_geometry, DataHandler)),
                                         minimap.cast(), gobject::G_CONNECT_SWAPPED);
    }
    minimap
}

/// Extra condition to show a minimap_new_for_view() (checked with the text
/// height)
///
/// # Safety
/// `minimap` is NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn minimap_view_set_shown_if(minimap: *mut Widget, shown_if: ShownIf, data: *mut c_void) {
    let vm = vm_of(minimap);
    if !vm.is_null() {
        (*vm).shown_if = shown_if;
        (*vm).shown_data = data;
    }
}

unsafe fn minimap_view_invalidate(minimap: *mut Widget) {
    let vm = vm_of(minimap);
    if !vm.is_null() {
        view_minimap_invalidate(vm);
    }
}

/// Check whether to show a minimap_new_for_view()
///
/// # Safety
/// `minimap` is NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn minimap_view_update_visibility(minimap: *mut Widget) {
    let vm = vm_of(minimap);
    if !vm.is_null() {
        view_minimap_update_visibility(vm);
    }
}

/// Show (TRUE, the default) or hide every minimap, the ones already made
/// too, and the ones made next (settings.ini: minimap); a hidden minimap
/// gives back the scrollbar
#[no_mangle]
pub extern "C" fn minimap_set_enabled(enabled: Gboolean) {
    ENABLED.with(|e| e.set(enabled != FALSE));
    let all = ALL.with(|a| a.borrow().clone());
    for vm in all {
        // SAFETY: a live minimap's state (removed from the list when freed)
        unsafe {
            (*vm).enabled = enabled != FALSE;
            view_minimap_update_visibility(vm);
        }
    }
}

/// Show or hide one minimap_new_for_view() (an editor tab's own choice)
///
/// # Safety
/// `minimap` is NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn minimap_view_set_enabled(minimap: *mut Widget, enabled: Gboolean) {
    let vm = vm_of(minimap);
    if !vm.is_null() && (*vm).enabled != (enabled != FALSE) {
        (*vm).enabled = enabled != FALSE;
        view_minimap_update_visibility(vm);
    }
}

/// # Safety
/// `minimap` is NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn minimap_view_enabled(minimap: *mut Widget) -> Gboolean {
    let vm = vm_of(minimap);
    (!vm.is_null() && (*vm).enabled) as Gboolean
}

/// Drop the render of a minimap_new_for_view()
///
/// # Safety
/// `minimap` is NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn minimap_view_cache_clear(minimap: *mut Widget) {
    let vm = vm_of(minimap);
    if !vm.is_null() {
        cache_clear(&mut (*vm).cache);
    }
}

// --- The preview's minimap (app->viewer_minimap) ---------------------------

/// Only on the Preview page: Git, References or an editor tab may share
/// the notebook, even while editors live in the dedicated panel
unsafe extern "C" fn preview_page_shown(data: *mut c_void) -> Gboolean {
    let app = data as *const AppData;
    ((*app).notebook.is_null() || gtk::gtk_notebook_get_current_page((*app).notebook.cast()) == 0) as Gboolean
}

/// The preview's minimap: a minimap_new_for_view() of app->text_view
/// (already in its GtkScrolledWindow) shown only on the Preview page (once,
/// when the window is built); the calls below do nothing before it exists
///
/// # Safety
/// `app` is the application's data.
#[no_mangle]
pub unsafe extern "C" fn minimap_viewer_new(app: *mut AppData) -> *mut Widget {
    let minimap = minimap_new_for_view((*app).text_view, c"preview".as_ptr());
    minimap_view_set_shown_if(minimap, Some(preview_page_shown), app.cast());
    diff_gutter_add_companion((*app).text_view, minimap);
    (*app).viewer_minimap = minimap;
    minimap
}

/// TRUE while the preview's minimap exists, is enabled, but is hidden (it
/// shows once the text is taller than the view)
///
/// # Safety
/// `app` is the application's data.
#[no_mangle]
pub unsafe extern "C" fn minimap_viewer_is_hidden(app: *mut AppData) -> Gboolean {
    let m = (*app).viewer_minimap;
    (!m.is_null() && minimap_view_enabled(m) != FALSE && gtk::gtk_widget_get_visible(m) == FALSE) as Gboolean
}

/// Show or hide the preview's minimap (its workspace's choice)
///
/// # Safety
/// `app` is the application's data.
#[no_mangle]
pub unsafe extern "C" fn minimap_viewer_set_enabled(app: *mut AppData, enabled: Gboolean) {
    minimap_view_set_enabled((*app).viewer_minimap, enabled);
}

/// # Safety
/// `app` is the application's data.
#[no_mangle]
pub unsafe extern "C" fn minimap_viewer_enabled(app: *mut AppData) -> Gboolean {
    minimap_view_enabled((*app).viewer_minimap)
}

/// Drop the preview minimap's render (theme changed)
///
/// # Safety
/// `app` is the application's data.
#[no_mangle]
pub unsafe extern "C" fn minimap_viewer_cache_clear(app: *mut AppData) {
    minimap_view_cache_clear((*app).viewer_minimap);
}

/// Redraw the preview's minimap
///
/// # Safety
/// `app` is the application's data.
#[no_mangle]
pub unsafe extern "C" fn minimap_invalidate(app: *mut AppData) {
    minimap_view_invalidate((*app).viewer_minimap);
}

/// Hide the minimap when the whole file is visible in the viewer
///
/// # Safety
/// `app` is the application's data.
#[no_mangle]
pub unsafe extern "C" fn minimap_update_visibility(app: *mut AppData) {
    minimap_view_update_visibility((*app).viewer_minimap);
}

