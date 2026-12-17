//! Panel helpers shared by features and window chrome (src/widgets/panels.h):
//! the navigation style of the global mode, fullscreen, the focused-panel
//! highlight, the workspace width, the split handles' size badge while
//! dragging and the split fractions recorded into the current workspace,
//! the hooks of the split handle menu (split_menu) and the explorer's
//! natural and default widths.

use crate::widgets::split_menu::{
    split_menu_attach, split_menu_free, split_menu_hide, split_menu_new, split_menu_reset, split_menu_set_overlay,
    SplitMenu, SplitMenuHooks,
};
use crate::cmacros::clamp;
use crate::core::app_events::{app_emit, app_layout_held, APP_EVENT_LAYOUT_CHANGED};
use crate::core::app_types::{AppData, EditorTab, VirtualLayout};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::gtk_glue::{adopt, borrow_c};
use crate::widgets::split_ratio::{
    split_ratio_fit, SHARES_EVEN, SHARES_SIDE, SIDE_DEFAULT_WIDTH, SIDE_END, SIDE_MAX_SHARE, SIDE_START,
};
use gtk4::ffi::{GtkOverlay, GtkWidget, GtkWindow};
use gtk4::glib::translate::{from_glib_borrow, Borrowed, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::null_mut;

// NavStyle (nav_keys.h)
const NAV_STYLE_NOTEPAD: c_int = 0;
const NAV_STYLE_VIM: c_int = 1;
const NAV_STYLE_EMACS: c_int = 2;
// EditorMode (app_types.h)
const EDITOR_MODE_VIM: c_int = 1;
const EDITOR_MODE_EMACS: c_int = 2;
const EDITOR_MODE_ORGMODE: c_int = 3;
// GtkOrientation
const HORIZONTAL: c_int = 0;
const VERTICAL: c_int = 1;

/// Focused panel and split-handle drag (app->panels), made on first use.
/// Reached through a raw pointer, field by field: the handlers run again
/// inside one another (a position set while recording a fraction).
struct Panels {
    /// The panel holding the keyboard focus ("panel-focused"), or NULL
    focused: *mut GtkWidget,
    /// The notebook of that panel holding the focus ("notebook-focused")
    notebook: glib::WeakRef<gtk4::Widget>,
    /// The size badge over the workspace, shown while dragging; NULL before
    /// panels_size_popup_attach()
    popup: *mut GtkWidget,
    /// "w × h  |  w × h" of the two sides
    label: *mut GtkWidget,
    /// The paned whose handle is being dragged, or NULL
    paned: *mut GtkWidget,
    /// A split handle is being dragged
    active: bool,
    /// The right pane follows a main pane drag: not a drag of its own
    following_main: bool,
    /// The tick callback refreshing the size badge at the next frame, or 0
    dims_tick: c_uint,
    /// The bar shown on a resting pointer over a split handle
    menu: *mut SplitMenu,
}

unsafe fn panels_get(app: *mut AppData) -> *mut Panels {
    if (*app).panels.is_null() {
        let hooks = SplitMenuHooks {
            sides: Some(split_menu_sides),
            apply: Some(split_menu_apply),
            shares: Some(split_menu_shares),
            default_pos: Some(split_menu_default),
            fit: Some(split_menu_fit),
            data: app.cast(),
        };
        let p = Box::new(Panels {
            focused: null_mut(),
            notebook: glib::WeakRef::new(),
            popup: null_mut(),
            label: null_mut(),
            paned: null_mut(),
            active: false,
            following_main: false,
            dims_tick: 0,
            menu: null_mut(),
        });
        (*app).panels = Box::into_raw(p).cast();
        (*panels_of(app)).menu = split_menu_new(&hooks);
    }
    panels_of(app)
}

/// app->panels, NULL before panels_get()
unsafe fn panels_of(app: *const AppData) -> *mut Panels {
    (*app).panels.cast()
}

unsafe fn widget(w: *mut GtkWidget) -> Borrowed<gtk4::Widget> {
    borrow_c(w)
}

/// The workspace shown, or None outside the range
/// (a raw pointer: the calls made while it is used read AppData again)
unsafe fn current_layout(app: *mut AppData) -> Option<*mut VirtualLayout> {
    let (ws, n) = ((*app).current_ws, (*app).num_workspaces);
    if ws < 0 || ws >= n {
        return None;
    }
    Some(std::ptr::addr_of_mut!((*app).workspaces[ws as usize]))
}

/// NavStyle of the global mode
///
/// # Safety
/// `app` is NULL or an AppData.
#[no_mangle]
pub unsafe extern "C" fn app_nav_style(app: *mut AppData) -> c_int {
    if app.is_null() {
        return NAV_STYLE_NOTEPAD;
    }
    match (*app).default_editor_mode {
        EDITOR_MODE_VIM => NAV_STYLE_VIM,
        EDITOR_MODE_EMACS | EDITOR_MODE_ORGMODE => NAV_STYLE_EMACS,
        _ => NAV_STYLE_NOTEPAD,
    }
}

/// # Safety
/// `win` is a GtkWindow.
#[no_mangle]
pub unsafe extern "C" fn window_is_fullscreen(win: *mut GtkWindow) -> Gboolean {
    adopt();
    let win: Borrowed<gtk4::Window> = from_glib_borrow(win);
    win.is_fullscreen() as Gboolean
}

/// # Safety
/// `window` is a GtkWindow.
#[no_mangle]
pub unsafe extern "C" fn toggle_fullscreen(window: *mut GtkWindow) {
    adopt();
    let fullscreen = window_is_fullscreen(window) != 0;
    let win: Borrowed<gtk4::Window> = from_glib_borrow(window);
    if fullscreen {
        win.unfullscreen();
    } else {
        win.fullscreen();
    }
}

/// Usable width of the workspace area: the workspace box, else the window,
/// else the main paned and the help panel beside it
///
/// # Safety
/// `app` is NULL or an AppData.
#[no_mangle]
pub unsafe extern "C" fn get_workspace_total_width(app: *mut AppData) -> c_int {
    if app.is_null() {
        return 0;
    }
    adopt();
    let a = &*app;
    if !a.workspace_hbox.is_null() {
        let w = widget(a.workspace_hbox).width();
        if w > 60 {
            return w;
        }
    }
    if !a.window.is_null() {
        let w = widget(a.window.cast()).width();
        if w > 60 {
            return w;
        }
    }
    if !a.main_paned.is_null() {
        let mw = widget(a.main_paned).width();
        let help_vis = !a.help_window.is_null() && widget(a.help_window).is_visible();
        let mut help_w = if help_vis { widget(a.help_window).width() } else { 0 };
        if help_vis && help_w <= 0 {
            help_w = 400;
        }
        return mw + help_w;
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

/// The notebook of panel whose current tab shows the focus: the innermost
/// one holding focus, else the one of the editor focused last, else the
/// first one
unsafe fn focused_notebook(app: *mut AppData, panel: Option<&gtk4::Widget>, focus: Option<gtk4::Widget>) -> Option<gtk4::Widget> {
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
    let last: *mut EditorTab = (*app).last_focused_editor;
    let last_nb = if !last.is_null()
        && !glib::ffi::g_list_find((*app).editors, last.cast()).is_null()
        && !(*last).container.is_null()
    {
        widget((*last).container).ancestor(gtk4::Notebook::static_type())
    } else {
        None
    };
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
#[no_mangle]
pub unsafe extern "C" fn update_active_panel_highlight(app: *mut AppData) -> Gboolean {
    if app.is_null() || (*app).window.is_null() {
        return FALSE;
    }
    adopt();
    let a = &*app;
    let window: Borrowed<gtk4::Window> = from_glib_borrow(a.window);
    let focused = gtk4::prelude::GtkWindowExt::focus(&*window);
    let panels = [a.left_vbox, a.viewer_box, a.editor_box, a.term_scroll, a.help_window];
    let mut target: *mut GtkWidget = null_mut();
    let mut w = focused.clone();
    'up: while let Some(cur) = w {
        let ptr: *mut GtkWidget = cur.to_glib_none().0;
        for p in panels {
            if !p.is_null() && ptr == p {
                target = p;
                break 'up;
            }
        }
        w = cur.parent();
    }

    let p = panels_get(app);
    // Split views: only the notebook holding the focus shows it on its tab
    let target_w = if target.is_null() { None } else { Some(widget(target).clone()) };
    let nb = focused_notebook(app, target_w.as_ref(), focused);
    let old = (*p).notebook.upgrade();
    if old != nb {
        if let Some(old) = &old {
            old.remove_css_class("notebook-focused");
        }
        (*p).notebook.set(nb.as_ref());
        if let Some(nb) = &nb {
            nb.add_css_class("notebook-focused");
        }
    }
    if (*p).focused == target {
        return FALSE;
    }
    if !(*p).focused.is_null() {
        widget((*p).focused).remove_css_class("panel-focused");
    }
    (*p).focused = target;
    if !target.is_null() {
        widget(target).add_css_class("panel-focused");
    }
    TRUE
}

/// The two sides of a paned when both are there and visible
fn visible_sides(paned: &gtk4::Paned) -> Option<(gtk4::Widget, gtk4::Widget)> {
    let c1 = paned.start_child()?;
    let c2 = paned.end_child()?;
    (c1.is_visible() && c2.is_visible()).then_some((c1, c2))
}

/// Show or refresh the badge listing w × h of the two sides
unsafe fn update_pane_dims(paned: *mut GtkWidget, app: *mut AppData) {
    let d = panels_of(app);
    let Ok(paned) = widget(paned).clone().downcast::<gtk4::Paned>() else { return };
    let Some((c1, c2)) = visible_sides(&paned) else {
        return; // nothing to drag on that side (panel hidden)
    };
    let (w1, h1, w2, h2) = (c1.width(), c1.height(), c2.width(), c2.height());
    if w1 <= 0 || w2 <= 0 {
        return; // not laid out yet
    }
    let label: Borrowed<gtk4::Label> = from_glib_borrow((*d).label.cast());
    label.set_text(&format!("{w1} \u{d7} {h1}  |  {w2} \u{d7} {h2}"));
    widget((*d).popup).set_visible(true);
}

/// At the next frame, once the sides have their new sizes. Not an idle: the
/// text views' background layout, at a higher priority, kept it from
/// running during the whole drag (the badge showed the sizes of the press)
unsafe extern "C" fn pane_dims_tick(_widget: *mut GtkWidget, _clock: *mut gdk::ffi::GdkFrameClock, data: *mut c_void) -> Gboolean {
    let app: *mut AppData = data.cast();
    let d = panels_of(app);
    if !d.is_null() {
        (*d).dims_tick = 0;
        if (*d).active && !(*d).paned.is_null() {
            update_pane_dims((*d).paned, app);
        }
    }
    FALSE
}

fn is_separator(w: &gtk4::Widget) -> bool {
    w.css_name() == "separator"
}

unsafe fn on_paned_pressed(gesture: &gtk4::GestureClick, n_press: c_int, x: f64, y: f64, app: *mut AppData) {
    let d = panels_of(app);
    if d.is_null() || (*d).popup.is_null() {
        return;
    }
    let w = gesture.widget();
    let Some(w) = w else { return };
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
    let ptr: *mut GtkWidget = w.to_glib_none().0;
    split_menu_hide((*d).menu);
    if n_press == 2 && on_own_sep {
        split_menu_reset((*d).menu, ptr); // double click: the explorer's default width, or a half
        return;
    }
    (*d).active = true;
    (*d).paned = ptr;
    update_pane_dims(ptr, app);
}

/// The width (height of a vertical paned) and the handle position of paned
fn length_and_position(paned: &gtk4::Paned, vertical: bool) -> (c_int, c_int) {
    (if vertical { paned.height() } else { paned.width() }, paned.position())
}

/// Record the share of a layout split in the workspace. A drag keeps each
/// side at 5 % at least; exact (the split handle menu) records a collapsed
/// side as it is.
unsafe fn record_paned_fraction(app: *mut AppData, w: *mut GtkWidget, exact: bool) {
    let (lo, hi) = if exact { (0.0, 1.0) } else { (0.05, 0.95) };
    if app.is_null() || w.is_null() {
        return;
    }
    let Ok(paned) = widget(w).clone().downcast::<gtk4::Paned>() else { return };
    let p = panels_of(app);
    if (*app).switching_ws != 0 || app_layout_held(app) != 0 || (!p.is_null() && (*p).following_main) {
        return;
    }
    let Some(ws) = current_layout(app) else { return };
    let (main_paned, editor_paned, right_paned) = ((*app).main_paned, (*app).editor_paned, (*app).right_paned);

    if w == main_paned {
        if (*ws).files_vis != 0 && ((*ws).preview_vis != 0 || (*ws).editor_dedicated != 0 || (*ws).term_vis != 0) {
            let mw = paned.width();
            let pos = paned.position();
            let mut total_w = get_workspace_total_width(app);
            if total_w <= 0 {
                total_w = mw;
            }
            if total_w > 60 && (exact || (pos > 0 && pos < total_w)) {
                (*ws).main_frac = clamp(pos as f64 / total_w as f64, lo, hi);
                if !right_paned.is_null()
                    && ((*ws).preview_vis != 0 || (*ws).editor_dedicated != 0)
                    && (*ws).term_vis != 0
                    && (*ws).right_orient == HORIZONTAL
                {
                    let rw = mw - pos;
                    if rw > 40 {
                        let frac = (*ws).right_frac;
                        (*panels_get(app)).following_main = true;
                        let right: Borrowed<gtk4::Paned> = from_glib_borrow(right_paned.cast());
                        right.set_position((frac * rw as f64 + 0.5) as c_int);
                        (*panels_get(app)).following_main = false;
                    }
                }
            }
        }
    } else if w == editor_paned {
        if (*ws).preview_vis != 0 && (*ws).editor_dedicated != 0 {
            let (len, pos) = length_and_position(&paned, false);
            if len > 40 && (exact || (pos > 0 && pos < len)) {
                let start = pos as f64 / len as f64;
                // The preview's share, whichever side it is on (editor_swap.h)
                (*ws).editor_frac = clamp(if (*ws).editor_first != 0 { 1.0 - start } else { start }, lo, hi);
            }
        }
    } else if w == right_paned {
        if ((*ws).preview_vis != 0 || (*ws).editor_dedicated != 0) && (*ws).term_vis != 0 {
            let (len, pos) = length_and_position(&paned, (*ws).right_orient == VERTICAL);
            if len > 40 && (exact || (pos > 0 && pos < len)) {
                (*ws).right_frac = clamp(pos as f64 / len as f64, lo, hi);
            }
        }
    } else if let (Some(c1), Some(c2)) = (paned.start_child(), paned.end_child()) {
        if exact || (c1.width() > 0 && c2.width() > 0) {
            let (len, pos) = length_and_position(&paned, paned.orientation() == gtk4::Orientation::Vertical);
            if len > 40 && (exact || (pos > 0 && pos < len)) {
                let frac: *mut f64 = glib::ffi::g_malloc(std::mem::size_of::<f64>()).cast();
                *frac = clamp(pos as f64 / len as f64, lo, hi);
                glib::gobject_ffi::g_object_set_data_full(
                    w.cast(),
                    c"term-paned-frac".as_ptr(),
                    frac.cast(),
                    Some(glib::ffi::g_free),
                );
            }
        }
    }
}

/// The split handle menu: every side collapses, but the panels with their
/// own toggle in the top bar (the preview, the explorer, the terminal
/// panel): the preview / editor split collapses the editor only, the
/// explorer split the right side only, the terminal split the top (or
/// left) side only
unsafe extern "C" fn split_menu_sides(paned: *mut GtkWidget, data: *mut c_void) -> c_int {
    let app: *mut AppData = data.cast();
    if panels_is_resizing(app) != 0 {
        return -1;
    }
    if paned == (*app).editor_paned {
        let editor_first = current_layout(app).is_some_and(|ws| (*ws).editor_first != 0);
        return if editor_first { SIDE_START } else { SIDE_END };
    }
    if paned == (*app).main_paned {
        return SIDE_END; // the explorer is the start side
    }
    if paned == (*app).right_paned {
        return SIDE_START; // the terminal panel is the end side
    }
    SIDE_START | SIDE_END
}

/// The explorer is a side panel: an absolute default width, fitted, or a half
unsafe extern "C" fn split_menu_shares(paned: *mut GtkWidget, data: *mut c_void) -> c_int {
    let app: *mut AppData = data.cast();
    if paned == (*app).main_paned {
        SHARES_SIDE
    } else {
        SHARES_EVEN
    }
}

/// The explorer fits its widest visible row, at most as wide as the Auto
/// layout lets it be
unsafe extern "C" fn split_menu_fit(paned: *mut GtkWidget, data: *mut c_void) -> c_int {
    let app: *mut AppData = data.cast();
    if paned != (*app).main_paned {
        return -1;
    }
    split_ratio_fit(panels_explorer_natural_width(app), get_workspace_total_width(app), SIDE_MAX_SHARE)
}

/// The explorer's default width (SPLIT_SIDE_DEFAULT_WIDTH)
unsafe extern "C" fn split_menu_default(paned: *mut GtkWidget, data: *mut c_void) -> c_int {
    let app: *mut AppData = data.cast();
    if paned != (*app).main_paned {
        return -1;
    }
    panels_explorer_default_width(app)
}

unsafe extern "C" fn split_menu_apply(paned: *mut GtkWidget, pos: c_int, data: *mut c_void) {
    let app: *mut AppData = data.cast();
    adopt();
    let p: Borrowed<gtk4::Paned> = from_glib_borrow(paned.cast());
    p.set_position(pos);
    record_paned_fraction(app, paned, true);
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
}

/// Default width of the explorer in pixels (0 without an explorer)
///
/// # Safety
/// `app` is NULL or an AppData.
#[no_mangle]
pub unsafe extern "C" fn panels_explorer_default_width(app: *mut AppData) -> c_int {
    if !app.is_null() && !(*app).left_vbox.is_null() {
        SIDE_DEFAULT_WIDTH
    } else {
        0
    }
}

/// Width the explorer needs for its widest visible row and its bars (0 when
/// hidden or not laid out yet)
///
/// # Safety
/// `app` is NULL or an AppData.
#[no_mangle]
pub unsafe extern "C" fn panels_explorer_natural_width(app: *mut AppData) -> c_int {
    if app.is_null() || (*app).left_vbox.is_null() {
        return 0;
    }
    adopt();
    let left = widget((*app).left_vbox);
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
unsafe fn drag_end(app: *mut AppData, d: *mut Panels) {
    (*d).active = false;
    (*d).paned = null_mut();
    (*d).dims_tick = 0; // a pending one only clears it again
    // As in C: a GTK critical when no badge is attached
    gtk4::ffi::gtk_widget_set_visible((*d).popup, FALSE);
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
}

unsafe fn on_paned_legacy_event(event: &gdk::Event, app: *mut AppData) {
    let d = panels_of(app);
    if !d.is_null() && (*d).active && event.event_type() == gdk::EventType::ButtonRelease {
        if !(*d).paned.is_null() {
            record_paned_fraction(app, (*d).paned, false);
        }
        drag_end(app, d);
    }
}

unsafe fn on_paned_notify_position(w: &gtk4::Widget, app: *mut AppData) {
    let d = if app.is_null() { null_mut() } else { panels_of(app) };
    if d.is_null() || (*app).switching_ws != 0 || app_layout_held(app) != 0 || (*d).following_main || !(*d).active {
        return;
    }
    let ptr: *mut GtkWidget = w.to_glib_none().0;
    if (*d).paned.is_null() || (*d).paned == ptr {
        (*d).paned = ptr;
        record_paned_fraction(app, ptr, false);
        if (*d).dims_tick == 0 {
            (*d).dims_tick = gtk4::ffi::gtk_widget_add_tick_callback(ptr, Some(pane_dims_tick), app.cast(), None);
        }
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
}

unsafe fn on_paned_released(app: *mut AppData) {
    let d = panels_of(app);
    if d.is_null() {
        return;
    }
    if (*d).active && !(*d).paned.is_null() {
        record_paned_fraction(app, (*d).paned, false);
    }
    drag_end(app, d);
}

/// A non-wide GtkPaned handle grabs the pointer ~15 px on each side of its
/// 1 px line, over the panel contents, which prevents selecting text near
/// the edge. A wide handle only reacts to its own box: the theme gives it a
/// 1 px visible line inside 2 px transparent borders (5 px grab zone).
///
/// # Safety
/// `paned` is NULL or a GtkWidget.
#[no_mangle]
pub unsafe extern "C" fn paned_use_thin_handle(paned: *mut GtkWidget) {
    if paned.is_null() {
        return;
    }
    adopt();
    if let Some(p) = widget(paned).downcast_ref::<gtk4::Paned>() {
        p.set_wide_handle(true);
    }
}

/// The size badge while a handle is dragged, the fractions recorded, the
/// split handle menu
///
/// # Safety
/// `paned` is a GtkWidget (a GtkPaned), `app` an AppData that outlives it.
#[no_mangle]
pub unsafe extern "C" fn wire_paned_controllers(paned: *mut GtkWidget, app: *mut AppData) {
    adopt();
    paned_use_thin_handle(paned);
    split_menu_attach((*panels_get(app)).menu, paned);
    let w = widget(paned);
    let click = gtk4::GestureClick::new();
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    click.connect_pressed(move |g, n, x, y| on_paned_pressed(g, n, x, y, app));
    click.connect_released(move |_, _, _, _| on_paned_released(app));
    w.add_controller(click);

    let legacy = gtk4::EventControllerLegacy::new();
    legacy.set_propagation_phase(gtk4::PropagationPhase::Capture);
    legacy.connect_event(move |_, event| {
        on_paned_legacy_event(event, app);
        glib::Propagation::Proceed
    });
    w.add_controller(legacy);

    w.connect_notify_local(Some("position"), move |w, _| on_paned_notify_position(w, app));
}

/// The size badge over overlay, shown while a split handle is dragged
///
/// # Safety
/// `app` is an AppData, `overlay` a GtkOverlay.
#[no_mangle]
pub unsafe extern "C" fn panels_size_popup_attach(app: *mut AppData, overlay: *mut GtkOverlay) {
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

    let d = panels_get(app);
    (*d).popup = popup.upcast_ref::<gtk4::Widget>().as_ptr();
    (*d).label = label.upcast_ref::<gtk4::Widget>().as_ptr();
    split_menu_set_overlay((*d).menu, overlay);
}

/// TRUE while the user is dragging a split handle
///
/// # Safety
/// `app` is NULL or an AppData.
#[no_mangle]
pub unsafe extern "C" fn panels_is_resizing(app: *const AppData) -> Gboolean {
    let d = if app.is_null() { null_mut() } else { panels_of(app) };
    if !d.is_null() && (*d).active {
        TRUE
    } else {
        FALSE
    }
}

/// Free the focused-panel and split-handle drag state (at exit)
///
/// # Safety
/// `app` is NULL or an AppData.
#[no_mangle]
pub unsafe extern "C" fn panels_free(app: *mut AppData) {
    if app.is_null() || (*app).panels.is_null() {
        return;
    }
    split_menu_free((*panels_of(app)).menu);
    drop(Box::from_raw(panels_of(app)));
    (*app).panels = null_mut();
}
