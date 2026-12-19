//! The tagbar of a Jupyter notebook tab (see ipynb_tab_private.rs): the
//! headings of its Markdown cells (ipynb_outline.rs) beside the cells, in the
//! widget of the editor tagbar (outline_pane.rs) and with its width. It
//! follows the current cell, is read again after a pause in the changes, and
//! a click or Enter scrolls to the heading's cell and focuses it.

use crate::code::code_outline_tree::CodeOutlineEntry;
use crate::gettext::tr_static;
use crate::glib::Gboolean;
use crate::jupyter::ipynb_outline::{ipynb_outline_headings, ipynb_outline_same};
use crate::jupyter::ipynb_tab_private::*;
use crate::widgets::focus_route::focus_route_panel_action;
use crate::widgets::outline_pane::*;
use crate::widgets::panels::app_nav_style;
use gtk4::glib::translate::from_glib_borrow;
use gtk4::glib::{self, ControlFlow, SourceId};
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::null_mut;
use std::time::Duration;

type Widget = gtk4::ffi::GtkWidget;

const REFRESH_DELAY_MS: u64 = 600; // pause in the changes before the headings are read again
const CURSOR_DELAY_MS: u64 = 80; // moves to another cell are followed after this pause

use crate::widgets::panels::NAV_STYLE_NOTEPAD;

/// struct IpynbTagbar
pub struct IpynbTagbar {
    tab: *mut IpynbTab, // NULL once released
    pane: *mut Pane,
    entries: Option<std::rc::Rc<Vec<CodeOutlineEntry>>>, // the headings shown
    refresh_source: Option<SourceId>,
    cursor_source: Option<SourceId>,
    scroll_source: Option<SourceId>,
    scroll_key: c_uint, // ipynb_doc_cell_key() of the cell scrolled to
    stale: bool,        // the notebook changed while the tagbar was hidden
}

type Tb = *mut IpynbTagbar;

unsafe fn tagbar_of(t: &IpynbTab) -> Tb {
    let t = std::ptr::from_ref(t).cast_mut();
    (*t).tagbar.get() as Tb
}

fn clear_source(id: &mut Option<SourceId>) {
    if let Some(id) = id.take() {
        id.remove();
    }
}

unsafe fn clear_entries(tb: Tb) {
    (*tb).entries = None;
}

unsafe extern "C" fn tagbar_free(data: *mut c_void) {
    let tb = data as Tb;
    clear_source(&mut (*tb).refresh_source);
    clear_source(&mut (*tb).cursor_source);
    clear_source(&mut (*tb).scroll_source);
    clear_entries(tb);
    // Gone before the tab let it go (its root destroyed after its children):
    // nothing left to release
    if !(*tb).tab.is_null() && (*(*tb).tab).tagbar.get() == tb.cast() {
        (*(*tb).tab).tagbar.set(null_mut());
    }
    drop(Box::from_raw(tb));
}

// --- Pane callbacks ---

/// The cell gone to at the top of the view, once laid out: the viewport
/// has scrolled it into view when it got the focus (only just in view, and
/// maybe still animating), which setting the value ends
unsafe fn on_scroll_idle(tb: Tb) {
    (*tb).scroll_source = None;
    let t = (*tb).tab;
    let index = if !t.is_null() { (*t).doc.borrow().find_cell((*tb).scroll_key) } else { -1 };
    if index < 0 || index as c_uint >= n_views(&*t) {
        return;
    }
    // SAFETY: the tab's live widgets
    let view = from_glib_borrow::<_, gtk4::Widget>(view_index(&*t, index as c_uint));
    let cells_box = from_glib_borrow::<_, gtk4::Widget>((*t).cells_box.get());
    let scroll = from_glib_borrow::<_, gtk4::ScrolledWindow>((*t).scroll.get().cast());
    if let Some(top) = view.parent().and_then(|cell| cell.compute_point(&*cells_box, &gtk4::graphene::Point::zero())) {
        scroll.vadjustment().set_value(top.y() as f64);
    }
}

/// Focus the heading's cell, then scroll it to the top of the view
unsafe extern "C" fn go_to(data: *mut c_void, entry: *const CodeOutlineEntry) {
    let tb = data as Tb;
    let t = (*tb).tab;
    if t.is_null() || (*entry).line < 0 || (*entry).line as c_uint >= n_views(&*t) {
        return;
    }
    ipynb_tab_focus_cell(&*t, (*entry).line as c_uint);
    (*tb).scroll_key = (*t).doc.borrow().cell_key((*entry).line as c_uint);
    clear_source(&mut (*tb).scroll_source);
    // SAFETY: the source goes with the tagbar (tagbar_free())
    (*tb).scroll_source = Some(glib::idle_add_local(move || {
        on_scroll_idle(tb);
        ControlFlow::Break
    }));
}

unsafe extern "C" fn cursor_line(data: *mut c_void) -> c_int {
    let tb = data as Tb;
    if !(*tb).tab.is_null() { (*(*tb).tab).current.get() as c_int } else { -1 }
}

unsafe extern "C" fn escape(data: *mut c_void) {
    let tb = data as Tb;
    if !(*tb).tab.is_null() {
        ipynb_tab_focus_cell(&*(*tb).tab, (*(*tb).tab).current.get());
    }
}

unsafe extern "C" fn close_tagbar(data: *mut c_void) {
    let tb = data as Tb;
    if !(*tb).tab.is_null() {
        ipynb_tagbar_toggle(&*(*tb).tab);
    }
}

/// The cells have no editing mode: the keys of the global mode
unsafe extern "C" fn nav_style(data: *mut c_void) -> c_int {
    let tb = data as Tb;
    if !(*tb).tab.is_null() { app_nav_style((*(*tb).tab).app.get()) } else { NAV_STYLE_NOTEPAD }
}

unsafe extern "C" fn panel_action(data: *mut c_void, action: c_int) {
    let tb = data as Tb;
    if !(*tb).tab.is_null() {
        focus_route_panel_action((*(*tb).tab).app.get(), outline_pane_list((*tb).pane), action);
    }
}

static CALLBACKS: OutlinePaneCallbacks = OutlinePaneCallbacks {
    go_to: Some(go_to),
    cursor_line: Some(cursor_line),
    escape: Some(escape),
    close: Some(close_tagbar),
    nav_style: Some(nav_style),
    panel_action: Some(panel_action),
    sort_changed: None,
};

// --- Headings and cursor ---

unsafe fn refresh_now(tb: Tb) {
    clear_source(&mut (*tb).refresh_source);
    if (*tb).tab.is_null() {
        return;
    }
    (*tb).stale = false;
    let entries = ipynb_outline_headings((*(*tb).tab).doc.get().cast::<crate::jupyter::ipynb_doc::IpynbDoc>().as_ref());
    // Outputs coming in change the notebook, not its headings
    if (*tb).entries.as_ref().is_some_and(|old| ipynb_outline_same(&entries, old) != 0) {
        return;
    }
    let entries = std::rc::Rc::new(entries);
    (*tb).entries = Some(entries.clone());
    outline_pane_set_entries((*tb).pane, entries, 1, std::ptr::null());
}

/// The notebook changed: the headings are read again after a pause
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tagbar_changed(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let tb = tagbar_of(&*t);
    if tb.is_null() {
        return;
    }
    if outline_pane_shown((*tb).pane) == 0 {
        (*tb).stale = true;
        return;
    }
    clear_source(&mut (*tb).refresh_source);
    // SAFETY: the source goes with the tagbar (tagbar_free())
    (*tb).refresh_source = Some(glib::timeout_add_local(Duration::from_millis(REFRESH_DELAY_MS), move || {
        (*tb).refresh_source = None;
        refresh_now(tb);
        ControlFlow::Break
    }));
}

/// The current cell changed: its heading is selected after a pause
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tagbar_cursor_moved(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let tb = tagbar_of(&*t);
    if tb.is_null() || outline_pane_shown((*tb).pane) == 0 || (*tb).cursor_source.is_some() {
        return;
    }
    // SAFETY: the source goes with the tagbar (tagbar_free())
    (*tb).cursor_source = Some(glib::timeout_add_local(Duration::from_millis(CURSOR_DELAY_MS), move || {
        (*tb).cursor_source = None;
        if !(*tb).tab.is_null() && outline_pane_has_focus((*tb).pane) == 0 {
            outline_pane_follow_cursor((*tb).pane);
        }
        ControlFlow::Break
    }));
}

// --- Public ---

/// Put content (the scrolled cells) and the tagbar side by side; returns
/// the GtkPaned to add to the tab
///
/// # Safety
/// `t` is a notebook tab being built, `content` a widget.
pub unsafe fn ipynb_tagbar_wrap(t: &IpynbTab, content: *mut Widget) -> *mut Widget {
    let t = std::ptr::from_ref(t).cast_mut();
    let tb = Box::into_raw(Box::new(IpynbTagbar {
        tab: t,
        pane: null_mut(),
        entries: None,
        refresh_source: None,
        cursor_source: None,
        scroll_source: None,
        scroll_key: 0,
        stale: false,
    }));
    (*t).tagbar.set(tb.cast());
    (*tb).pane = outline_pane_new(content, &mut (*(*t).app.get()).editor_tagbar_width,
                                  tr_static("Reading the headings…"), &CALLBACKS, tb.cast());
    let paned = outline_pane_widget((*tb).pane);
    gtk4::glib::gobject_ffi::g_object_set_data_full(paned.cast(), c"ipynb-tagbar".as_ptr(), tb.cast(),
                                                    Some(tagbar_free));
    (*tb).stale = true;
    paned
}

/// Stop following the tab (it is closing)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tagbar_release(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let tb = tagbar_of(&*t);
    if tb.is_null() {
        return;
    }
    clear_source(&mut (*tb).refresh_source);
    clear_source(&mut (*tb).cursor_source);
    clear_source(&mut (*tb).scroll_source);
    outline_pane_detach((*tb).pane);
    (*tb).tab = null_mut();
    (*t).tagbar.set(null_mut());
}

/// Show or hide the tagbar (focus unchanged)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tagbar_set_shown(t: &IpynbTab, shown: Gboolean) {
    let t = std::ptr::from_ref(t).cast_mut();
    let tb = tagbar_of(&*t);
    if tb.is_null() || shown == outline_pane_shown((*tb).pane) {
        return;
    }
    outline_pane_set_shown((*tb).pane, shown);
    if shown != 0 && ((*tb).entries.is_none() || (*tb).stale) {
        refresh_now(tb);
    }
    if shown != 0 {
        outline_pane_follow_cursor((*tb).pane);
    }
}

/// Whether the tagbar is shown
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tagbar_shown(t: &IpynbTab) -> Gboolean {
    let t = std::ptr::from_ref(t).cast_mut();
    let tb = tagbar_of(&*t);
    (!tb.is_null() && outline_pane_shown((*tb).pane) != 0) as Gboolean
}

/// Show the tagbar, the focus in it, or hide it, the focus back in the
/// current cell (this tab only, not saved)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tagbar_toggle(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let tb = tagbar_of(&*t);
    if tb.is_null() {
        return;
    }
    let show = (outline_pane_shown((*tb).pane) == 0) as Gboolean;
    ipynb_tagbar_set_shown(&*t, show);
    if show != 0 {
        outline_pane_focus((*tagbar_of(&*t)).pane);
    } else {
        ipynb_tab_focus_cell(&*t, (*t).current.get());
    }
}

/// The tagbar's list while shown, else NULL
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tagbar_list(t: &IpynbTab) -> *mut Widget {
    let t = std::ptr::from_ref(t).cast_mut();
    if ipynb_tagbar_shown(&*t) != 0 { outline_pane_list((*tagbar_of(&*t)).pane) } else { null_mut() }
}

/// Whether the focus is in the tagbar (its list or search bar)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_tagbar_has_focus(t: &IpynbTab) -> Gboolean {
    let t = std::ptr::from_ref(t).cast_mut();
    if ipynb_tagbar_shown(&*t) == 0 {
        return 0;
    }
    // SAFETY: the pane's live GtkPaned
    let paned = from_glib_borrow::<_, gtk4::Paned>(outline_pane_widget((*tagbar_of(&*t)).pane).cast());
    let Some(panel) = paned.end_child() else { return 0 };
    let focus = panel.root().and_then(|root| root.focus());
    focus.is_some_and(|f| f.is_ancestor(&panel)) as Gboolean
}

/// Whether a timer of the tagbar (t->tagbar) is pending (tests)
///
/// # Safety
/// `tagbar` is the IpynbTagbar of a tab, still alive.
pub unsafe fn ipynb_tagbar_timers(tagbar: *const c_void) -> bool {
    let tb = tagbar as *const IpynbTagbar;
    (*tb).refresh_source.is_some() || (*tb).cursor_source.is_some() || (*tb).scroll_source.is_some()
}
