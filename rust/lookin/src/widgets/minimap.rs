//! Minimaps (widgets/minimap.rs): a scaled drawing of a text view beside
//! it (minimap_render.rs), shown while the text is taller than the view; it
//! is the view's vertical scrollbar then (click, drag, wheel), as in VS
//! Code. The preview has one (app->viewer_minimap), as do the Help tab and
//! editor tabs.
//!
//! Written on gtk4-rs; the raw minimap_* functions are kept for the callers
//! still written on the C API.

use super::minimap_render::{cache_clear, cache_mark_resized, cache_mark_stale, draw_content, geometry, MinimapCache,
                            MINIMAP_WIDTH, SETTLE_MS};
use crate::core::app_types::AppData;
use crate::gtk_glue::{rust_data, set_rust_data, to_c};
use crate::widgets::diff_gutter::add_companion;
use crate::widgets::minimap_geometry::{minimap_geometry_value_centered, minimap_geometry_value_for_slider};
use gtk4::glib::{self, translate::*, SignalHandlerId, SourceId};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell, UnsafeCell};
use std::ffi::{c_char, c_uint, c_void, CStr};
use std::rc::{Rc, Weak};
use std::time::Duration;

pub use crate::widgets::minimap_render::MINIMAP_TEXTURE_SOURCE;

type Widget = gtk4::ffi::GtkWidget;
type Gboolean = glib::ffi::gboolean;
const FALSE: Gboolean = 0;

/// A visibility change that may come from a height estimate is checked
/// again one frame later (SETTLE_MS), at most MAX_WAITS times (about
/// 100 ms)
const MAX_WAITS: c_uint = 6;
const MIN_LINE_PX: f64 = 10.0;
/// The key of the minimap's state on its widget
const KEY: &str = "view-minimap";

// --- The scrollbar ---------------------------------------------------------

/// While the minimap is shown it is the vertical scrollbar (click / drag),
/// as in VS Code: hide GTK's overlay scrollbar, which would be drawn over
/// the end of long lines. Wheel and keyboard scrolling are unchanged.
fn sync_vertical_scrollbar(view: Option<&gtk4::TextView>, minimap_shown: bool) {
    let Some(sw) = view.and_then(|v| v.ancestor(gtk4::ScrolledWindow::static_type()))
                       .and_then(|w| w.downcast::<gtk4::ScrolledWindow>().ok())
    else {
        return;
    };
    let (h, v) = sw.policy();
    let want = if minimap_shown { gtk4::PolicyType::External } else { gtk4::PolicyType::Automatic };
    if v != want {
        sw.set_policy(h, want);
    }
}

/// Whether the text has enough lines to fill more than the viewer even
/// with the smallest line height: a short text hides the minimap at once
fn may_need_bar(view: &gtk4::TextView, page: f64) -> bool {
    view.buffer().line_count() as f64 * MIN_LINE_PX > page
}

/// What the last visibility check saw
#[derive(Default)]
struct VisState {
    view_w: i32,
    view_h: i32,
    upper: f64,
    page: f64,
    waits: c_uint,
}

thread_local! {
    static DEBUG: Cell<i8> = const { Cell::new(-1) };
}

/// LOOKIN_DEBUG_MINIMAP=1: print each show / hide (and each wait) with its
/// time, to spot flicker that lasts too little to be seen on a screenshot
fn debug_minimap() -> bool {
    DEBUG.with(|d| {
        if d.get() < 0 {
            d.set(glib::getenv("LOOKIN_DEBUG_MINIMAP").is_some() as i8);
        }
        d.get() != 0
    })
}

fn debug_minimap_log(who: &str, what: &str, view: &gtk4::TextView) {
    let adj = view.vadjustment();
    glib::g_printerr!("minimap {} {}: {:.1} ms (view {}x{}, upper {:.0}, page {:.0})\n", who, what,
                      glib::monotonic_time() as f64 / 1000.0, view.width(), view.height(),
                      adj.as_ref().map_or(0.0, |a| a.upper()), adj.as_ref().map_or(0.0, |a| a.page_size()));
}

// --- Minimap of a text view (the preview, the Help tab, editor tabs) -------

/// MinimapShownIf: extra condition to show a minimap
pub type ShownIf = Option<unsafe extern "C" fn(*mut c_void) -> Gboolean>;

/// The extra condition of set_shown_if()
pub type ShownIfFn = Rc<dyn Fn() -> bool>;

struct ViewMinimap {
    minimap: glib::WeakRef<gtk4::DrawingArea>,
    view: glib::WeakRef<gtk4::TextView>,
    /// The render; minimap_render keeps pointers to it in its sources, so
    /// it stays at this address (in the Rc) until cache_clear() on drop
    cache: UnsafeCell<MinimapCache>,
    dragging: Cell<bool>,
    grab: Cell<f64>,
    vis_source: RefCell<Option<SourceId>>,
    vis: RefCell<VisState>,
    shown_if: RefCell<Option<ShownIfFn>>, // extra condition to show it
    enabled: Cell<bool>,                  // false: hidden by its tab (set_view_enabled())
    who: String,                          // its name in the LOOKIN_DEBUG_MINIMAP log
    /// Handlers on longer-lived objects (buffer, tag table, adjustment),
    /// disconnected with the minimap
    handlers: RefCell<Vec<(glib::WeakRef<glib::Object>, SignalHandlerId)>>,
}

impl ViewMinimap {
    /// The render, for one call into minimap_render
    #[allow(clippy::mut_from_ref)]
    fn cache(&self) -> &mut MinimapCache {
        // SAFETY: main thread only; each use is one call that does not
        // come back here, and the render's own sources (fill, resize)
        // run from the main loop, never during such a call
        unsafe { &mut *self.cache.get() }
    }
}

impl Drop for ViewMinimap {
    fn drop(&mut self) {
        if let Some(id) = self.vis_source.take() {
            id.remove();
        }
        cache_clear(self.cache.get_mut());
        for (object, id) in self.handlers.take() {
            if let Some(object) = object.upgrade() {
                object.disconnect(id);
            }
        }
    }
}

thread_local! {
    /// Preferences → Editor → minimap (settings.ini: minimap): the choice
    /// of the minimaps made next
    static ENABLED: Cell<bool> = const { Cell::new(true) };
    /// Every minimap made by new_for_view(), newest first, to apply a
    /// change of it at once
    static ALL: RefCell<Vec<Weak<ViewMinimap>>> = const { RefCell::new(Vec::new()) };
}

/// While a text is laid out or its viewer resized, GtkTextView may report
/// an estimated height for a frame: following it makes the minimap flicker.
/// Such a change is confirmed on the next frame: showing after a resize,
/// and hiding while the size or height is still moving for a text long
/// enough to need the minimap. Everything else applies at once, as does any
/// change while the view is off screen (nothing can be seen flickering).
fn vis_must_wait(vm: &ViewMinimap, minimap: &gtk4::DrawingArea, view: &gtk4::TextView, useful: bool) -> bool {
    let mut st = vm.vis.borrow_mut();
    let adj = view.vadjustment();
    let w = view.width();
    let h = view.height();
    let upper = adj.as_ref().map_or(0.0, |a| a.upper());
    let page = adj.as_ref().map_or(0.0, |a| a.page_size());
    let resized = w != st.view_w || h != st.view_h;
    let settled = upper == st.upper && page == st.page;
    st.view_w = w;
    st.view_h = h;
    st.upper = upper;
    st.page = page;

    let mut wait = false;
    if minimap.is_visible() != useful && view.is_mapped() {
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

/// Show or hide the minimap now, or check again next frame
fn vis_update(vm: &Rc<ViewMinimap>, useful: bool) {
    let (Some(minimap), Some(view)) = (vm.minimap.upgrade(), vm.view.upgrade()) else { return };
    if vis_must_wait(vm, &minimap, &view, useful) {
        if debug_minimap() {
            debug_minimap_log(&vm.who, if useful { "wait-show" } else { "wait-hide" }, &view);
        }
        let weak = Rc::downgrade(vm);
        let id = glib::timeout_add_local_once(Duration::from_millis(SETTLE_MS as u64), move || {
            if let Some(vm) = weak.upgrade() {
                vis_idle(&vm);
            }
        });
        vm.vis_source.replace(Some(id));
        return;
    }
    if minimap.is_visible() != useful {
        if !useful {
            cache_clear(vm.cache());
        }
        minimap.set_visible(useful);
        if debug_minimap() {
            debug_minimap_log(&vm.who, if useful { "show" } else { "hide" }, &view);
        }
    }
    sync_vertical_scrollbar(Some(&view), useful);
}

fn invalidate_vm(vm: &ViewMinimap) {
    cache_mark_stale(vm.cache());
    if let Some(m) = vm.minimap.upgrade().filter(|m| m.is_visible()) {
        m.queue_draw();
    }
}

/// The idle or timeout check of the visibility (its source is done)
fn vis_idle(vm: &Rc<ViewMinimap>) {
    vm.vis_source.replace(None);
    let view = vm.view.upgrade();
    if !vm.enabled.get() {
        // Turned off: hide now, nothing to confirm on the next frame
        if let Some(m) = vm.minimap.upgrade().filter(|m| m.is_visible()) {
            cache_clear(vm.cache());
            m.set_visible(false);
        }
        sync_vertical_scrollbar(view.as_ref(), false);
        return;
    }
    let adj = view.as_ref().and_then(|v| v.vadjustment());
    let shown_if = vm.shown_if.borrow().clone();
    let useful = adj.is_some_and(|a| a.upper() > a.page_size() + 1.5) && shown_if.is_none_or(|f| f());
    vis_update(vm, useful);
}

fn update_visibility_vm(vm: &Rc<ViewMinimap>) {
    if vm.vis_source.borrow().is_some() {
        return;
    }
    let weak = Rc::downgrade(vm);
    let id = glib::idle_add_local_once(move || {
        if let Some(vm) = weak.upgrade() {
            vis_idle(&vm);
        }
    });
    vm.vis_source.replace(Some(id));
}

fn set_scroll(minimap: &gtk4::DrawingArea, view: &gtk4::TextView, value: f64) {
    // Keep horizontal scroll locked to origin so left padding is never scrolled away
    if let Some(hadj) = view.hadjustment() {
        if hadj.value() != hadj.lower() {
            hadj.set_value(hadj.lower());
        }
    }
    if let Some(vadj) = view.vadjustment() {
        vadj.set_value(vadj.lower() + value);
    }
    minimap.queue_draw();
}

/// Button press at y, as in VS Code: on the slider, start dragging it;
/// elsewhere, center the view on the line under the pointer, then drag from
/// there. Returns the pointer's distance to the slider top, kept while
/// dragging.
fn press_view(minimap: &gtk4::DrawingArea, view: &gtk4::TextView, y: f64) -> Option<f64> {
    let (ok, mut g) = geometry(minimap.upcast_ref(), view);
    if !ok {
        return None;
    }
    if y < g.slider_top || y > g.slider_top + g.slider_height {
        let vadj = view.vadjustment()?;
        let lower = vadj.lower();
        set_scroll(minimap, view, minimap_geometry_value_centered(&g, vadj.upper() - lower, vadj.page_size(), y));
        g = geometry(minimap.upcast_ref(), view).1;
    }
    Some(y - g.slider_top)
}

/// Pointer moved to y while dragging: move the slider with it
fn drag_view(minimap: &gtk4::DrawingArea, view: &gtk4::TextView, y: f64, grab: f64) {
    let (ok, g) = geometry(minimap.upcast_ref(), view);
    let Some(vadj) = view.vadjustment().filter(|_| ok) else { return };
    let lower = vadj.lower();
    set_scroll(minimap, view,
               minimap_geometry_value_for_slider(&g, vadj.upper() - lower, vadj.page_size(), minimap.height() as f64,
                                                 y - grab));
}

/// Mouse wheel over the minimap scrolls the text view: one notch moves a
/// tenth of a page (at least 3 lines' worth), touchpads by pixels
fn on_wheel(ctrl: &gtk4::EventControllerScroll, dy: f64, view: &gtk4::TextView) -> glib::Propagation {
    let Some(vadj) = view.vadjustment().filter(|_| dy != 0.0) else { return glib::Propagation::Proceed };
    let page = vadj.page_size();
    let mut step = dy;
    if ctrl.unit() == gtk4::gdk::ScrollUnit::Wheel {
        step = dy * (page / 10.0).max(48.0);
    }
    let min_v = vadj.lower();
    let max_v = min_v.max(vadj.upper() - page);
    let v = vadj.value() + step;
    // CLAMP(v, min_v, max_v)
    vadj.set_value(if v > max_v { max_v } else if v < min_v { min_v } else { v });
    glib::Propagation::Stop
}

fn vm_of(minimap: &impl IsA<gtk4::Widget>) -> Option<Rc<ViewMinimap>> {
    rust_data(minimap.upcast_ref::<gtk4::Widget>(), KEY)
}

/// Text, layout or tag colours (theme) changed: redraw from scratch
fn on_stale(vm: &Rc<ViewMinimap>) {
    invalidate_vm(vm);
    update_visibility_vm(vm);
}

/// Size of the view or of the minimap changed
fn on_geometry(vm: &Rc<ViewMinimap>) {
    let Some(minimap) = vm.minimap.upgrade() else { return };
    // SAFETY: the render stays in the Rc until cache_clear() on drop
    unsafe { cache_mark_resized(minimap.upcast_ref::<gtk4::Widget>().as_ptr(), vm.cache()) };
    if minimap.is_visible() {
        minimap.queue_draw();
    }
    update_visibility_vm(vm);
}

/// A handler of vm on the minimap (weak: the state lives on the widget)
fn with_vm(weak: &Weak<ViewMinimap>, f: impl FnOnce(&Rc<ViewMinimap>)) {
    if let Some(vm) = weak.upgrade() {
        f(&vm);
    }
}

/// A minimap beside text_view (already in its GtkScrolledWindow), shown
/// while the text is taller than the view; it drops its state with the
/// widget. who names it in the LOOKIN_DEBUG_MINIMAP log ("preview",
/// "help", "editor").
pub fn new_for_view(text_view: &gtk4::TextView, who: &str) -> gtk4::DrawingArea {
    let minimap = gtk4::DrawingArea::new();
    let vm = Rc::new(ViewMinimap {
        minimap: minimap.downgrade(),
        view: text_view.downgrade(),
        cache: UnsafeCell::new(MinimapCache::default()),
        dragging: Cell::new(false),
        grab: Cell::new(0.0),
        vis_source: RefCell::new(None),
        vis: RefCell::new(VisState::default()),
        shown_if: RefCell::new(None),
        enabled: Cell::new(ENABLED.with(Cell::get)),
        who: who.to_owned(),
        handlers: RefCell::new(Vec::new()),
    });
    minimap.set_content_width(MINIMAP_WIDTH);
    minimap.set_size_request(MINIMAP_WIDTH, -1);
    minimap.set_vexpand(true);
    minimap.set_visible(false);
    set_rust_data(&minimap, KEY, vm.clone());
    ALL.with(|a| a.borrow_mut().insert(0, Rc::downgrade(&vm)));
    let weak = Rc::downgrade(&vm);
    minimap.set_draw_func(move |area, cr, width, height| {
        with_vm(&weak, |vm| {
            let Some(view) = vm.view.upgrade() else { return };
            let buffer = view.buffer();
            // SAFETY: live widgets and context; the render stays in the Rc
            // until cache_clear() on drop
            unsafe {
                draw_content(area.upcast_ref::<gtk4::Widget>().as_ptr(), cr.to_raw_none(), width, height,
                             buffer.as_ptr(), view.as_ptr(), vm.cache())
            }
        })
    });

    let click = gtk4::GestureClick::new();
    click.set_button(gtk4::gdk::BUTTON_PRIMARY);
    let weak = Rc::downgrade(&vm);
    click.connect_pressed(move |_, _, _, y| {
        with_vm(&weak, |vm| {
            vm.dragging.set(true);
            if let (Some(m), Some(v)) = (vm.minimap.upgrade(), vm.view.upgrade()) {
                if let Some(grab) = press_view(&m, &v, y) {
                    vm.grab.set(grab);
                }
            }
        })
    });
    let weak = Rc::downgrade(&vm);
    click.connect_released(move |_, _, _, _| with_vm(&weak, |vm| vm.dragging.set(false)));
    minimap.add_controller(click);
    let motion = gtk4::EventControllerMotion::new();
    let weak = Rc::downgrade(&vm);
    motion.connect_motion(move |_, _, y| {
        with_vm(&weak, |vm| {
            if vm.dragging.get() {
                if let (Some(m), Some(v)) = (vm.minimap.upgrade(), vm.view.upgrade()) {
                    drag_view(&m, &v, y, vm.grab.get());
                }
            }
        })
    });
    minimap.add_controller(motion);
    // Mouse wheel over the minimap scrolls text_view
    let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
    let view_weak = text_view.downgrade();
    scroll.connect_scroll(move |ctrl, _dx, dy| match view_weak.upgrade() {
        Some(view) => on_wheel(ctrl, dy, &view),
        None => glib::Propagation::Proceed,
    });
    minimap.add_controller(scroll);
    let weak = Rc::downgrade(&vm);
    minimap.connect_realize(move |_| with_vm(&weak, update_visibility_vm));
    let weak = Rc::downgrade(&vm);
    minimap.connect_resize(move |_, _, _| with_vm(&weak, on_geometry));

    // Signals of longer-lived objects: disconnected with the minimap
    let buffer = text_view.buffer();
    let mut handlers = Vec::new();
    let weak = Rc::downgrade(&vm);
    handlers.push((buffer.upcast_ref::<glib::Object>().downgrade(),
                   buffer.connect_changed(move |_| with_vm(&weak, on_stale))));
    let tags = buffer.tag_table();
    let weak = Rc::downgrade(&vm);
    handlers.push((tags.upcast_ref::<glib::Object>().downgrade(),
                   tags.connect_tag_changed(move |_, _, _| with_vm(&weak, on_stale))));
    if let Some(vadj) = text_view.vadjustment() {
        let mm = minimap.downgrade();
        handlers.push((vadj.upcast_ref::<glib::Object>().downgrade(),
                       vadj.connect_value_changed(move |_| {
                           if let Some(m) = mm.upgrade().filter(|m| m.is_visible()) {
                               m.queue_draw();
                           }
                       })));
        let weak = Rc::downgrade(&vm);
        handlers.push((vadj.upcast_ref::<glib::Object>().downgrade(),
                       vadj.connect_changed(move |_| with_vm(&weak, on_geometry))));
    }
    vm.handlers.replace(handlers);
    minimap
}

/// Extra condition to show a new_for_view() (checked with the text height)
pub fn set_shown_if(minimap: &impl IsA<gtk4::Widget>, shown_if: Option<ShownIfFn>) {
    if let Some(vm) = vm_of(minimap) {
        vm.shown_if.replace(shown_if);
    }
}

/// Redraw a new_for_view() from scratch
pub fn invalidate(minimap: &impl IsA<gtk4::Widget>) {
    if let Some(vm) = vm_of(minimap) {
        invalidate_vm(&vm);
    }
}

/// Check whether to show a new_for_view()
pub fn update_visibility(minimap: &impl IsA<gtk4::Widget>) {
    if let Some(vm) = vm_of(minimap) {
        update_visibility_vm(&vm);
    }
}

/// Show (true, the default) or hide every minimap, the ones already made
/// too, and the ones made next (settings.ini: minimap); a hidden minimap
/// gives back the scrollbar
pub fn set_all_enabled(enabled: bool) {
    ENABLED.with(|e| e.set(enabled));
    let all: Vec<Rc<ViewMinimap>> = ALL.with(|a| {
        let mut a = a.borrow_mut();
        a.retain(|w| w.strong_count() > 0);
        a.iter().filter_map(Weak::upgrade).collect()
    });
    for vm in all {
        vm.enabled.set(enabled);
        update_visibility_vm(&vm);
    }
}

/// Show or hide one new_for_view() (an editor tab's own choice)
pub fn set_view_enabled(minimap: &impl IsA<gtk4::Widget>, enabled: bool) {
    if let Some(vm) = vm_of(minimap).filter(|vm| vm.enabled.get() != enabled) {
        vm.enabled.set(enabled);
        update_visibility_vm(&vm);
    }
}

/// Whether a new_for_view() is enabled (false for another widget)
pub fn view_enabled(minimap: &impl IsA<gtk4::Widget>) -> bool {
    vm_of(minimap).is_some_and(|vm| vm.enabled.get())
}

/// Drop the render of a new_for_view()
pub fn view_cache_clear(minimap: &impl IsA<gtk4::Widget>) {
    if let Some(vm) = vm_of(minimap) {
        cache_clear(vm.cache());
    }
}

// --- The raw API (callers on the C API of GTK) -----------------------------

/// The widget C passes in, borrowed then held; None for NULL
unsafe fn widget(w: *mut Widget) -> Option<gtk4::Widget> {
    (!w.is_null()).then(|| from_glib_borrow::<_, gtk4::Widget>(w).clone())
}

/// new_for_view(), returned floating
///
/// # Safety
/// `text_view` is a GtkTextView, `who` a C string.
pub unsafe fn minimap_new_for_view(text_view: *mut Widget, who: *const c_char) -> *mut Widget {
    crate::gtk_glue::adopt();
    let view = from_glib_borrow::<_, gtk4::Widget>(text_view).clone().unsafe_cast::<gtk4::TextView>();
    to_c(new_for_view(&view, &CStr::from_ptr(who).to_string_lossy()))
}

/// set_shown_if() of a C callback
///
/// # Safety
/// `minimap` is NULL or a widget; shown_if takes data, alive while the
/// minimap is.
pub unsafe fn minimap_view_set_shown_if(minimap: *mut Widget, shown_if: ShownIf, data: *mut c_void) {
    if let Some(m) = widget(minimap) {
        let f = shown_if.map(|f| -> ShownIfFn {
            // SAFETY: the caller keeps data alive with the minimap
            Rc::new(move || unsafe { f(data) } != FALSE)
        });
        set_shown_if(&m, f);
    }
}

/// update_visibility()
///
/// # Safety
/// `minimap` is NULL or a widget.
pub unsafe fn minimap_view_update_visibility(minimap: *mut Widget) {
    if let Some(m) = widget(minimap) {
        update_visibility(&m);
    }
}

/// set_all_enabled()
pub fn minimap_set_enabled(enabled: Gboolean) {
    set_all_enabled(enabled != FALSE);
}

/// set_view_enabled()
///
/// # Safety
/// `minimap` is NULL or a widget.
pub unsafe fn minimap_view_set_enabled(minimap: *mut Widget, enabled: Gboolean) {
    if let Some(m) = widget(minimap) {
        set_view_enabled(&m, enabled != FALSE);
    }
}

/// view_enabled()
///
/// # Safety
/// `minimap` is NULL or a widget.
pub unsafe fn minimap_view_enabled(minimap: *mut Widget) -> Gboolean {
    widget(minimap).is_some_and(|m| view_enabled(&m)) as Gboolean
}

/// view_cache_clear()
///
/// # Safety
/// `minimap` is NULL or a widget.
pub unsafe fn minimap_view_cache_clear(minimap: *mut Widget) {
    if let Some(m) = widget(minimap) {
        view_cache_clear(&m);
    }
}

// --- The preview's minimap (app->viewer_minimap) ---------------------------

/// The preview's minimap, None before it exists
///
/// # Safety
/// `app` is the application's data.
unsafe fn viewer_minimap(app: *mut AppData) -> Option<gtk4::Widget> {
    widget((*app).viewer_minimap)
}

/// The preview's minimap: a new_for_view() of app->text_view (already in
/// its GtkScrolledWindow) shown only on the Preview page (once, when the
/// window is built); the calls below do nothing before it exists
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn minimap_viewer_new(app: *mut AppData) -> *mut Widget {
    crate::gtk_glue::adopt();
    let text_view = from_glib_borrow::<_, gtk4::Widget>((*app).text_view).clone();
    let minimap = new_for_view(text_view.unsafe_cast_ref::<gtk4::TextView>(), "preview");
    // Only on the Preview page: Git, References or an editor tab may share
    // the notebook, even while editors live in the dedicated panel
    set_shown_if(&minimap, Some(Rc::new(move || {
        // SAFETY: the application outlives its minimap
        let notebook = unsafe { (*app).notebook };
        // SAFETY: the application's notebook, alive with it
        notebook.is_null() || unsafe { gtk4::ffi::gtk_notebook_get_current_page(notebook.cast()) } == 0
    })));
    add_companion(&text_view, Some(minimap.upcast_ref()));
    let minimap = to_c(minimap);
    (*app).viewer_minimap = minimap;
    minimap
}

/// TRUE while the preview's minimap exists, is enabled, but is hidden (it
/// shows once the text is taller than the view)
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn minimap_viewer_is_hidden(app: *mut AppData) -> Gboolean {
    viewer_minimap(app).is_some_and(|m| view_enabled(&m) && !m.is_visible()) as Gboolean
}

/// Show or hide the preview's minimap (its workspace's choice)
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn minimap_viewer_set_enabled(app: *mut AppData, enabled: Gboolean) {
    if let Some(m) = viewer_minimap(app) {
        set_view_enabled(&m, enabled != FALSE);
    }
}

/// # Safety
/// `app` is the application's data.
pub unsafe fn minimap_viewer_enabled(app: *mut AppData) -> Gboolean {
    viewer_minimap(app).is_some_and(|m| view_enabled(&m)) as Gboolean
}

/// Drop the preview minimap's render (theme changed)
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn minimap_viewer_cache_clear(app: *mut AppData) {
    if let Some(m) = viewer_minimap(app) {
        view_cache_clear(&m);
    }
}

/// Redraw the preview's minimap
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn minimap_invalidate(app: *mut AppData) {
    if let Some(m) = viewer_minimap(app) {
        invalidate(&m);
    }
}

/// Hide the minimap when the whole file is visible in the viewer
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn minimap_update_visibility(app: *mut AppData) {
    if let Some(m) = viewer_minimap(app) {
        update_visibility(&m);
    }
}
