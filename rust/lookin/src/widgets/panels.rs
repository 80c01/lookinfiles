//! Panel helpers shared by features and window chrome (widgets/panels.rs):
//! the navigation style of the global mode, fullscreen, the focused-panel
//! highlight, the workspace width, the split handles' size badge while
//! dragging and the split fractions recorded into the current workspace,
//! the hooks of the split handle menu (split_menu) and the explorer's
//! natural and default widths.
//!
//! Rust API: `nav_style()`, `use_thin_handle()`, `wire_paned()`; the
//! others take the application state (`AppData`, raw until step 6), read
//! in the few `app_*` helpers below.

use crate::cmacros::clamp;
use crate::core::app_events::{app_emit, app_layout_held, APP_EVENT_LAYOUT_CHANGED};
use crate::core::app_types::{app_static, AppData, EditorTab, VirtualLayout, App};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::gtk_glue::{adopt, set_data_full};
use crate::widgets::split_menu::{SplitMenu, SplitMenuHooks};
use crate::widgets::split_ratio::{
    split_ratio_fit, SHARES_EVEN, SHARES_SIDE, SIDE_DEFAULT_WIDTH, SIDE_END, SIDE_MAX_SHARE, SIDE_START,
};
use gtk4::ffi::{GtkOverlay, GtkWidget, GtkWindow};
use gtk4::glib::translate::{from_glib_borrow, Borrowed};
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::rc::Rc;

// NavStyle (nav_keys.rs)
pub use crate::explorer::nav_keys::{NAV_PREFIX_NONE, NAV_STYLE_EMACS, NAV_STYLE_NOTEPAD, NAV_STYLE_VIM};
// EditorMode (app_types.rs)
use crate::core::app_types::{EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
// GtkOrientation
const HORIZONTAL: c_int = 0;
const VERTICAL: c_int = 1;

/// Focused panel and split-handle drag (in the application's Ext, see
/// PanelsSlot), made on first use.
/// Every field is a cell: the handlers run again inside one another (a
/// position set while recording a fraction).
struct Panels {
    /// The panel holding the keyboard focus ("panel-focused")
    focused: glib::WeakRef<gtk4::Widget>,
    /// The notebook of that panel holding the focus ("notebook-focused")
    notebook: glib::WeakRef<gtk4::Widget>,
    /// The size badge over the workspace, shown while dragging; None
    /// before panels_size_popup_attach()
    popup: RefCell<Option<gtk4::Widget>>,
    /// "w × h  |  w × h" of the two sides
    label: RefCell<Option<gtk4::Label>>,
    /// The paned whose handle is being dragged
    paned: glib::WeakRef<gtk4::Paned>,
    /// A split handle is being dragged
    active: Cell<bool>,
    /// The right pane follows a main pane drag: not a drag of its own
    following_main: Cell<bool>,
    /// A tick callback refreshes the size badge at the next frame
    dims_tick: Cell<bool>,
    /// The bar shown on a resting pointer over a split handle
    menu: SplitMenu,
}

// --- The application state

/// The panels' state of the application (None: not made yet)
#[derive(Default)]
struct PanelsSlot(RefCell<Option<Rc<Panels>>>);

/// The panels' state, None before panels_get() (or for a NULL app)
fn panels_of(app: *const AppData) -> Option<Rc<Panels>> {
    if app.is_null() {
        return None;
    }
    app_static(app.cast_mut()).ext.get::<PanelsSlot>().and_then(|slot| slot.0.borrow().clone())
}

/// The panels' state, made on first use (app not NULL)
fn panels_get(app: App) -> Rc<Panels> {
    if let Some(p) = panels_of(app) {
        return p;
    }
    // Each hook: app outlives its window, its paneds and the menu
    let hooks = SplitMenuHooks {
        sides: Some(Box::new(move |p| split_menu_sides(p, app))),
        apply: Some(Box::new(move |p, pos| split_menu_apply(p, pos, app))),
        shares: Some(Box::new(move |p| split_menu_shares(p, app))),
        default_pos: Some(Box::new(move |p| split_menu_default(p, app))),
        fit: Some(Box::new(move |p| split_menu_fit(p, app))),
    };
    let p = Rc::new(Panels {
        focused: glib::WeakRef::new(),
        notebook: glib::WeakRef::new(),
        popup: RefCell::new(None),
        label: RefCell::new(None),
        paned: glib::WeakRef::new(),
        active: Cell::new(false),
        following_main: Cell::new(false),
        dims_tick: Cell::new(false),
        menu: SplitMenu::new(hooks),
    });
    let old = app.ext.get_or_init::<PanelsSlot>().0.replace(Some(p.clone()));
    drop(old);
    p
}

/// The panels' state is made (for the tests: made on first use, gone after
/// panels_free())
pub fn panels_has_state(app: *mut AppData) -> bool {
    panels_of(app).is_some()
}

/// A widget field of AppData (borrowed then cloned: a floating widget
/// stays floating), None for NULL
fn app_widget(app: *const AppData, get: fn(&AppData) -> *mut GtkWidget) -> Option<gtk4::Widget> {
    if app.is_null() {
        return None;
    }
    // SAFETY: app is the application's state; the field is NULL or one of
    // its widgets, alive while the window is
    let ptr = get(unsafe { &*app });
    (!ptr.is_null()).then(|| unsafe { from_glib_borrow::<_, gtk4::Widget>(ptr) }.clone())
}

/// The paned is the one of that AppData field
fn is_app_paned(app: *const AppData, paned: &gtk4::Paned, get: fn(&AppData) -> *mut GtkWidget) -> bool {
    // SAFETY: app is the application's state, not NULL
    let ptr = get(unsafe { &*app });
    !ptr.is_null() && paned.upcast_ref::<gtk4::Widget>().as_ptr() == ptr
}

/// A workspace switch or a held layout: the paneds move on their own
fn layout_busy(app: App) -> bool {
    app.switching_ws.get() || app_layout_held(app.as_raw()) != 0
}

fn emit_layout_changed(app: App) {
    app_emit(app.as_raw(), APP_EVENT_LAYOUT_CHANGED)
}

/// The workspace shown, or None outside the range
/// (a raw pointer: the calls made while it is used read AppData again)
fn current_layout(app: App) -> Option<*mut VirtualLayout> {
    // SAFETY: the application's state, not NULL
    unsafe {
        let (ws, n) = (app.current_ws.get(), app.num_workspaces.get());
        if ws < 0 || ws >= n {
            return None;
        }
        Some(std::ptr::addr_of_mut!((*app.as_raw()).workspaces[ws as usize]))
    }
}

/// NavStyle of the global mode (app NULL or the application's state)
pub fn nav_style(app: *const AppData) -> c_int {
    if app.is_null() {
        return NAV_STYLE_NOTEPAD;
    }
    // SAFETY: the application's state
    match unsafe { (*app).default_editor_mode.get() } {
        EDITOR_MODE_VIM => NAV_STYLE_VIM,
        EDITOR_MODE_EMACS | EDITOR_MODE_ORGMODE => NAV_STYLE_EMACS,
        _ => NAV_STYLE_NOTEPAD,
    }
}

/// NavStyle of the global mode: nav_style()
///
/// # Safety
/// `app` is NULL or an AppData.
pub unsafe fn app_nav_style(app: *mut AppData) -> c_int {
    nav_style(app)
}

/// # Safety
/// `window` is a GtkWindow.
pub unsafe fn toggle_fullscreen(window: *mut GtkWindow) {
    if crate::test_hooks::gtk_window_is_fullscreen(window.cast()) != 0 {
        crate::test_hooks::gtk_window_unfullscreen(window.cast());
    } else {
        crate::test_hooks::gtk_window_fullscreen(window.cast());
    }
}

/// Usable width of the workspace area: the workspace box, else the window,
/// else the main paned and the help panel beside it (app NULL or the
/// AppData)
pub fn workspace_width(app: *mut AppData) -> c_int {
    if app.is_null() {
        return 0;
    }
    let app = app_static(app);
    adopt();
    if let Some(w) = app_widget(app, |a| a.workspace_hbox.ptr()).map(|w| w.width()).filter(|&w| w > 60) {
        return w;
    }
    if let Some(w) = app_widget(app, |a| a.window.ptr().cast()).map(|w| w.width()).filter(|&w| w > 60) {
        return w;
    }
    if let Some(main) = app_widget(app, |a| a.main_paned.ptr()) {
        let help = app_widget(app, |a| a.help_window.ptr()).filter(|h| h.get_visible());
        let mut help_w = help.as_ref().map_or(0, |h| h.width());
        if help.is_some() && help_w <= 0 {
            help_w = 400;
        }
        return main.width() + help_w;
    }
    0
}

/// The first notebook under w, depth first
fn first_notebook(w: &gtk4::Widget) -> Option<gtk4::Widget> {
    if w.is::<gtk4::Notebook>() {
        return Some(w.clone());
    }
    let mut c = w.first_child();
    while let Some(child) = c {
        if let Some(nb) = first_notebook(&child) {
            return Some(nb);
        }
        c = child.next_sibling();
    }
    None
}

/// The container of the editor focused last, when that tab is still open
fn last_editor_container(app: App) -> Option<gtk4::Widget> {
    // SAFETY: the application's state; its editor list holds EditorTabs
    unsafe {
        let last: *mut EditorTab = app.last_focused();
        if last.is_null() || !app.editors.borrow().iter().any(|t| std::ptr::eq(std::rc::Rc::as_ptr(t), last.cast_const())) || (*last).container.ptr().is_null() {
            return None;
        }
        Some(from_glib_borrow::<_, gtk4::Widget>((*last).container.ptr()).clone())
    }
}

/// The notebook of panel whose current tab shows the focus: the innermost
/// one holding focus, else the one of the editor focused last, else the
/// first one
fn focused_notebook(app: App, panel: Option<&gtk4::Widget>, focus: Option<gtk4::Widget>) -> Option<gtk4::Widget> {
    let panel = panel?;
    let mut w = focus;
    while let Some(cur) = w {
        if &cur == panel {
            break;
        }
        if cur.is::<gtk4::Notebook>() {
            return Some(cur);
        }
        w = cur.parent();
    }
    // The notebook holding the tab now, not last->nb, which can still name
    // a notebook destroyed since
    let last_nb = last_editor_container(app).and_then(|c| c.ancestor(gtk4::Notebook::static_type()));
    if let Some(nb) = last_nb {
        if nb.is_ancestor(panel) {
            return Some(nb);
        }
    }
    first_notebook(panel)
}

/// Move the "panel-focused" CSS highlight to the panel owning keyboard
/// focus (and "notebook-focused" to its notebook); TRUE when the panel
/// changed
///
/// # Safety
/// `app` is NULL or an AppData.
pub unsafe fn update_active_panel_highlight(app: *mut AppData) -> Gboolean {
    let Some(window) = app_widget(app, |a| a.window.ptr().cast()).and_then(|w| w.downcast::<gtk4::Window>().ok()) else {
        return FALSE;
    };
    adopt();
    let focused = GtkWindowExt::focus(&window);
    let panels: [fn(&AppData) -> *mut GtkWidget; 5] =
        [|a| a.left_vbox.ptr(), |a| a.viewer_box.ptr(), |a| a.editor_box.ptr(), |a| a.term_scroll.ptr(), |a| a.help_window.ptr()];
    let panels: Vec<gtk4::Widget> = panels.iter().filter_map(|get| app_widget(app, *get)).collect();
    let mut target = None;
    let mut w = focused.clone();
    while let Some(cur) = w {
        if panels.contains(&cur) {
            target = Some(cur);
            break;
        }
        w = cur.parent();
    }

    if app.is_null() {
        return FALSE;
    }
    let p = panels_get(app_static(app));
    // Split views: only the notebook holding the focus shows it on its tab
    let nb = focused_notebook(app_static(app), target.as_ref(), focused);
    let old = p.notebook.upgrade();
    if old != nb {
        if let Some(old) = &old {
            old.remove_css_class("notebook-focused");
        }
        p.notebook.set(nb.as_ref());
        if let Some(nb) = &nb {
            nb.add_css_class("notebook-focused");
        }
    }
    let old = p.focused.upgrade();
    if old == target {
        return FALSE;
    }
    if let Some(old) = &old {
        old.remove_css_class("panel-focused");
    }
    p.focused.set(target.as_ref());
    if let Some(t) = &target {
        t.add_css_class("panel-focused");
    }
    TRUE
}

/// The two sides of a paned when both are there and visible
fn visible_sides(paned: &gtk4::Paned) -> Option<(gtk4::Widget, gtk4::Widget)> {
    let c1 = paned.start_child()?;
    let c2 = paned.end_child()?;
    (c1.get_visible() && c2.get_visible()).then_some((c1, c2))
}

/// Show or refresh the badge listing w × h of the two sides
fn update_pane_dims(paned: &gtk4::Paned, d: &Panels) {
    let Some((c1, c2)) = visible_sides(paned) else {
        return; // nothing to drag on that side (panel hidden)
    };
    let (w1, h1, w2, h2) = (c1.width(), c1.height(), c2.width(), c2.height());
    if w1 <= 0 || w2 <= 0 {
        return; // not laid out yet
    }
    let label = d.label.borrow().clone();
    let popup = d.popup.borrow().clone();
    if let Some(label) = label {
        label.set_text(&format!("{w1} \u{d7} {h1}  |  {w2} \u{d7} {h2}"));
    }
    if let Some(popup) = popup {
        popup.set_visible(true);
    }
}

fn is_separator(w: &gtk4::Widget) -> bool {
    w.css_name() == "separator"
}

fn on_paned_pressed(gesture: &gtk4::GestureClick, n_press: c_int, x: f64, y: f64, app: App) {
    let Some(d) = panels_of(app).filter(|d| d.popup.borrow().is_some()) else {
        return;
    };
    let Some(w) = gesture.widget() else { return };
    let Some(paned) = w.downcast_ref::<gtk4::Paned>() else { return };
    if visible_sides(paned).is_none() {
        return;
    }
    let picked = w.pick(x, y, gtk4::PickFlags::DEFAULT);
    let on_own_sep = picked.as_ref().is_some_and(|p| is_separator(p) && p.parent().as_ref() == Some(&w));
    if !on_own_sep {
        // Also check the grab tolerance around this paned's divider, unless
        // the click landed on a nested child paned's separator
        if picked.as_ref().is_some_and(|p| is_separator(p) && p.parent().as_ref() != Some(&w)) {
            return;
        }
        let coord = if paned.orientation() == gtk4::Orientation::Vertical { y } else { x };
        let sep_pos = paned.position();
        if sep_pos <= 0 || ((coord as c_int) - sep_pos).abs() > 16 {
            return;
        }
    }
    d.menu.hide();
    if n_press == 2 && on_own_sep {
        d.menu.reset(&w); // double click: the explorer's default width, or a half
        return;
    }
    d.active.set(true);
    d.paned.set(Some(paned));
    update_pane_dims(paned, &d);
}

/// The width (height of a vertical paned) and the handle position of paned
fn length_and_position(paned: &gtk4::Paned, vertical: bool) -> (c_int, c_int) {
    (if vertical { paned.height() } else { paned.width() }, paned.position())
}

/// The share of a split of the terminal panel or the editor area, as the
/// layout code reads it back (a g_malloc'd double under "term-paned-frac")
fn set_term_paned_frac(paned: &gtk4::Paned, frac: f64) {
    // SAFETY: a new block of a double, freed by g_free() with the paned
    let data = unsafe {
        let p: *mut f64 = glib::ffi::g_malloc(std::mem::size_of::<f64>()).cast();
        *p = frac;
        p
    };
    set_data_full(paned, c"term-paned-frac", data.cast(), Some(glib::ffi::g_free));
}

/// Record the share of a layout split in the workspace. A drag keeps each
/// side at 5 % at least; exact (the split handle menu) records a collapsed
/// side as it is.
fn record_paned_fraction(app: *mut AppData, paned: &gtk4::Paned, exact: bool) {
    let (lo, hi) = if exact { (0.0, 1.0) } else { (0.05, 0.95) };
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    if layout_busy(app) || panels_of(app).is_some_and(|p| p.following_main.get()) {
        return;
    }
    let Some(ws) = current_layout(app) else { return };

    if is_app_paned(app, paned, |a| a.main_paned.ptr()) {
        // SAFETY: ws is the shown workspace of app (read again after each call out)
        let (files, preview, dedicated, term) =
            unsafe { ((*ws).files_vis.get(), (*ws).preview_vis.get(), (*ws).editor_dedicated.get(), (*ws).term_vis.get()) };
        if files && (preview || dedicated || term) {
            let mw = paned.width();
            let pos = paned.position();
            let mut total_w = workspace_width(app.as_raw());
            if total_w <= 0 {
                total_w = mw;
            }
            if total_w > 60 && (exact || (pos > 0 && pos < total_w)) {
                // SAFETY: as above
                let (horizontal, frac) = unsafe {
                    (*ws).main_frac.set(clamp(pos as f64 / total_w as f64, lo, hi));
                    ((*ws).right_orient.get() == HORIZONTAL, (*ws).right_frac.get())
                };
                let right = app_widget(app, |a| a.right_paned.ptr()).and_then(|w| w.downcast::<gtk4::Paned>().ok());
                if let Some(right) = right.filter(|_| (preview || dedicated) && term && horizontal) {
                    let rw = mw - pos;
                    if rw > 40 {
                        let p = panels_get(app);
                        p.following_main.set(true);
                        right.set_position((frac * rw as f64 + 0.5) as c_int);
                        p.following_main.set(false);
                    }
                }
            }
        }
    } else if is_app_paned(app, paned, |a| a.editor_paned.ptr()) {
        // SAFETY: as above
        if unsafe { (*ws).preview_vis.get() && (*ws).editor_dedicated.get() } {
            let (len, pos) = length_and_position(paned, false);
            if len > 40 && (exact || (pos > 0 && pos < len)) {
                let start = pos as f64 / len as f64;
                // The preview's share, whichever side it is on (editor_swap.rs)
                // SAFETY: as above
                unsafe { (*ws).editor_frac.set(clamp(if (*ws).editor_first.get() { 1.0 - start } else { start }, lo, hi)) };
            }
        }
    } else if is_app_paned(app, paned, |a| a.right_paned.ptr()) {
        // SAFETY: as above
        let (shown, vertical) = unsafe {
            (((*ws).preview_vis.get() || (*ws).editor_dedicated.get()) && (*ws).term_vis.get(), (*ws).right_orient.get() == VERTICAL)
        };
        if shown {
            let (len, pos) = length_and_position(paned, vertical);
            if len > 40 && (exact || (pos > 0 && pos < len)) {
                // SAFETY: as above
                unsafe { (*ws).right_frac.set(clamp(pos as f64 / len as f64, lo, hi)) };
            }
        }
    } else if let (Some(c1), Some(c2)) = (paned.start_child(), paned.end_child()) {
        if exact || (c1.width() > 0 && c2.width() > 0) {
            let (len, pos) = length_and_position(paned, paned.orientation() == gtk4::Orientation::Vertical);
            if len > 40 && (exact || (pos > 0 && pos < len)) {
                set_term_paned_frac(paned, clamp(pos as f64 / len as f64, lo, hi));
            }
        }
    }
}

/// The split handle menu: every side collapses, but the panels with their
/// own toggle in the top bar (the preview, the explorer, the terminal
/// panel): the preview / editor split collapses the editor only, the
/// explorer split the right side only, the terminal split the top (or
/// left) side only
fn split_menu_sides(paned: &gtk4::Paned, app: App) -> c_int {
    if panels_resizing(app) {
        return -1;
    }
    if is_app_paned(app, paned, |a| a.editor_paned.ptr()) {
        // SAFETY: the shown workspace of app
        let editor_first = current_layout(app).is_some_and(|ws| unsafe { (*ws).editor_first.get() });
        return if editor_first { SIDE_START } else { SIDE_END };
    }
    if is_app_paned(app, paned, |a| a.main_paned.ptr()) {
        return SIDE_END; // the explorer is the start side
    }
    if is_app_paned(app, paned, |a| a.right_paned.ptr()) {
        return SIDE_START; // the terminal panel is the end side
    }
    SIDE_START | SIDE_END
}

/// The explorer is a side panel: an absolute default width, fitted, or a half
fn split_menu_shares(paned: &gtk4::Paned, app: App) -> c_int {
    if is_app_paned(app, paned, |a| a.main_paned.ptr()) {
        SHARES_SIDE
    } else {
        SHARES_EVEN
    }
}

/// The explorer fits its widest visible row, at most as wide as the Auto
/// layout lets it be
fn split_menu_fit(paned: &gtk4::Paned, app: App) -> c_int {
    if !is_app_paned(app, paned, |a| a.main_paned.ptr()) {
        return -1;
    }
    split_ratio_fit(explorer_natural_width(app.as_raw()), workspace_width(app.as_raw()), SIDE_MAX_SHARE)
}

/// The explorer's default width (SPLIT_SIDE_DEFAULT_WIDTH)
fn split_menu_default(paned: &gtk4::Paned, app: App) -> c_int {
    if !is_app_paned(app, paned, |a| a.main_paned.ptr()) {
        return -1;
    }
    explorer_default_width(app.as_raw())
}

fn split_menu_apply(paned: &gtk4::Paned, pos: c_int, app: App) {
    paned.set_position(pos);
    record_paned_fraction(app.as_raw(), paned, true);
    emit_layout_changed(app);
}

/// Default width of the explorer in pixels (0 without an explorer; app
/// NULL or the AppData)
pub fn explorer_default_width(app: *mut AppData) -> c_int {
    if app_widget(app, |a| a.left_vbox.ptr()).is_some() {
        SIDE_DEFAULT_WIDTH
    } else {
        0
    }
}

/// Width the explorer needs for its widest visible row and its bars (0 when
/// hidden or not laid out yet; app NULL or the AppData)
pub fn explorer_natural_width(app: *mut AppData) -> c_int {
    let Some(left) = app_widget(app, |a| a.left_vbox.ptr()) else {
        return 0;
    };
    adopt();
    if !left.is_mapped() {
        return 0;
    }
    // The scrolled window of the explorer's rows
    let mut scroll = None;
    let mut c = left.first_child();
    while let Some(child) = c {
        if let Ok(s) = child.clone().downcast::<gtk4::ScrolledWindow>() {
            scroll = Some(s);
            break;
        }
        c = child.next_sibling();
    }
    // The scrolled window reports its child's natural width only when asked
    let propagate = scroll.as_ref().is_some_and(|s| s.propagates_natural_width());
    if let Some(s) = &scroll {
        s.set_propagate_natural_width(true);
    }
    let (_, natural, _, _) = left.measure(gtk4::Orientation::Horizontal, -1);
    if let Some(s) = &scroll {
        s.set_propagate_natural_width(propagate);
    }
    natural.max(0)
}

/// The end of a drag: the fraction recorded, the badge hidden
fn drag_end(app: App, d: &Panels) {
    d.active.set(false);
    d.paned.set(None);
    d.dims_tick.set(false); // a pending one only clears it again
    let popup = d.popup.borrow().clone();
    if let Some(popup) = popup {
        popup.set_visible(false);
    }
    emit_layout_changed(app);
}

fn on_paned_legacy_event(event: &gdk::Event, app: App) {
    let Some(d) = panels_of(app) else { return };
    if d.active.get() && event.event_type() == gdk::EventType::ButtonRelease {
        if let Some(paned) = d.paned.upgrade() {
            record_paned_fraction(app.as_raw(), &paned, false);
        }
        drag_end(app, &d);
    }
}

fn on_paned_notify_position(paned: &gtk4::Paned, app: App) {
    let Some(d) = panels_of(app) else { return };
    if layout_busy(app) || d.following_main.get() || !d.active.get() {
        return;
    }
    let dragged = d.paned.upgrade();
    if dragged.is_none() || dragged.as_ref() == Some(paned) {
        d.paned.set(Some(paned));
        record_paned_fraction(app.as_raw(), paned, false);
        if !d.dims_tick.get() {
            d.dims_tick.set(true);
            // At the next frame, once the sides have their new sizes. Not an
            // idle: the text views' background layout, at a higher priority,
            // kept it from running during the whole drag (the badge showed
            // the sizes of the press)
            paned.add_tick_callback(move |_, _| {
                if let Some(d) = panels_of(app) {
                    d.dims_tick.set(false);
                    if let Some(paned) = d.paned.upgrade().filter(|_| d.active.get()) {
                        update_pane_dims(&paned, &d);
                    }
                }
                glib::ControlFlow::Break
            });
        }
        emit_layout_changed(app);
    }
}

fn on_paned_released(app: App) {
    let Some(d) = panels_of(app) else { return };
    if d.active.get() {
        if let Some(paned) = d.paned.upgrade() {
            record_paned_fraction(app.as_raw(), &paned, false);
        }
    }
    drag_end(app, &d);
}

/// A non-wide GtkPaned handle grabs the pointer ~15 px on each side of its
/// 1 px line, over the panel contents, which prevents selecting text near
/// the edge. A wide handle only reacts to its own box: the theme gives it a
/// 1 px visible line inside 2 px transparent borders (5 px grab zone).
pub fn paned_use_thin_handle(paned: &gtk4::Paned) {
    paned.set_wide_handle(true);
}

/// paned_use_thin_handle()
pub fn use_thin_handle(paned: &gtk4::Paned) {
    paned_use_thin_handle(paned);
}

/// The size badge while a handle of paned is dragged, the fractions
/// recorded, the split handle menu (app not NULL, alive as long as paned)
pub fn wire_paned(paned: &gtk4::Paned, app: *mut AppData) {
    use_thin_handle(paned);
    panels_get(app_static(app)).menu.attach(paned.upcast_ref());
    let click = gtk4::GestureClick::new();
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    click.connect_pressed(move |g, n, x, y| on_paned_pressed(g, n, x, y, app_static(app)));
    click.connect_released(move |_, _, _, _| on_paned_released(app_static(app)));
    paned.add_controller(click);

    let legacy = gtk4::EventControllerLegacy::new();
    legacy.set_propagation_phase(gtk4::PropagationPhase::Capture);
    legacy.connect_event(move |_, event| {
        on_paned_legacy_event(event, app_static(app));
        glib::Propagation::Proceed
    });
    paned.add_controller(legacy);

    paned.connect_position_notify(move |p| on_paned_notify_position(p, app_static(app)));
}

/// wire_paned() (the name of the rule of AGENTS.md)
pub fn wire_paned_controllers(paned: &gtk4::Paned, app: *mut AppData) {
    wire_paned(paned, app);
}

/// The size badge over overlay, shown while a split handle is dragged
///
/// # Safety
/// `app` is an AppData, `overlay` a GtkOverlay.
pub unsafe fn panels_size_popup_attach(app: *mut AppData, overlay: *mut GtkOverlay) {
    adopt();
    let popup = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    popup.set_widget_name("dim-window");
    popup.set_halign(gtk4::Align::Center);
    popup.set_valign(gtk4::Align::Center);
    popup.set_visible(false);
    let label = gtk4::Label::new(Some(""));
    popup.append(&label);
    let o: Borrowed<gtk4::Overlay> = from_glib_borrow(overlay);
    o.add_overlay(&popup);

    let d = panels_get(app_static(app));
    *d.popup.borrow_mut() = Some(popup.upcast());
    *d.label.borrow_mut() = Some(label);
    d.menu.set_overlay(&o);
}

/// True while the user is dragging a split handle (app NULL or the AppData)
pub fn panels_resizing(app: *const AppData) -> bool {
    panels_of(app).is_some_and(|d| d.active.get())
}

/// Free the focused-panel and split-handle drag state (at exit)
///
/// # Safety
/// `app` is NULL or an AppData.
pub unsafe fn panels_free(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    drop(app.ext.take::<PanelsSlot>());
}
