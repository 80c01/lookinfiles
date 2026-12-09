//! The tagbar of a Jupyter notebook tab (see ipynb_tab_private.h): the
//! headings of its Markdown cells (ipynb_outline.h) beside the cells, in the
//! widget of the editor tagbar (outline_pane.h) and with its width. It
//! follows the current cell, is read again after a pause in the changes, and
//! a click or Enter scrolls to the heading's cell and focuses it.
//!
//! Written on the C API of GTK, as the C was.

use crate::code::code_outline_tree::CodeOutlineEntry;
use crate::gettext::tr_static;
use crate::glib::{GPtrArray, Gboolean};
use crate::jupyter::ipynb_doc::{ipynb_doc_cell_key, ipynb_doc_find_cell};
use crate::jupyter::ipynb_outline::{ipynb_outline_headings, ipynb_outline_same};
use crate::jupyter::ipynb_tab_private::*;
use crate::widgets::focus_route::focus_route_panel_action;
use crate::widgets::outline_pane::*;
use crate::widgets::panels::app_nav_style;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use std::ffi::{c_int, c_uint, c_void};
use std::mem::MaybeUninit;
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;

const REFRESH_DELAY_MS: c_uint = 600; // pause in the changes before the headings are read again
const CURSOR_DELAY_MS: c_uint = 80; // moves to another cell are followed after this pause

const NAV_STYLE_NOTEPAD: c_int = 0;

/// struct IpynbTagbar
pub struct IpynbTagbar {
    tab: *mut IpynbTab, // NULL once released
    pane: *mut Pane,
    entries: *mut GPtrArray, // the headings shown, or NULL
    refresh_source: c_uint,
    cursor_source: c_uint,
    scroll_source: c_uint,
    scroll_key: c_uint, // ipynb_doc_cell_key() of the cell scrolled to
    stale: bool,        // the notebook changed while the tagbar was hidden
}

type Tb = *mut IpynbTagbar;

unsafe fn tagbar_of(t: *mut IpynbTab) -> Tb {
    (*t).tagbar as Tb
}

unsafe fn clear_source(id: &mut c_uint) {
    if *id != 0 {
        gl::g_source_remove(*id);
        *id = 0;
    }
}

unsafe fn clear_entries(tb: Tb) {
    if !(*tb).entries.is_null() {
        gl::g_ptr_array_unref((*tb).entries.cast());
        (*tb).entries = null_mut();
    }
}

unsafe extern "C" fn tagbar_free(data: *mut c_void) {
    let tb = data as Tb;
    clear_source(&mut (*tb).refresh_source);
    clear_source(&mut (*tb).cursor_source);
    clear_source(&mut (*tb).scroll_source);
    clear_entries(tb);
    // Gone before the tab let it go (its root destroyed after its children):
    // nothing left to release
    if !(*tb).tab.is_null() && (*(*tb).tab).tagbar == tb.cast() {
        (*(*tb).tab).tagbar = null_mut();
    }
    drop(Box::from_raw(tb));
}

// --- Pane callbacks ---

/// The cell gone to at the top of the view, once laid out: the viewport
/// has scrolled it into view when it got the focus (only just in view, and
/// maybe still animating), which setting the value ends
unsafe extern "C" fn on_scroll_idle(data: *mut c_void) -> Gboolean {
    let tb = data as Tb;
    (*tb).scroll_source = 0;
    let t = (*tb).tab;
    let index = if !t.is_null() { ipynb_doc_find_cell((*t).doc.cast(), (*tb).scroll_key) } else { -1 };
    if index < 0 || index as c_uint >= n_views(t) {
        return gl::G_SOURCE_REMOVE;
    }
    let cell = gtk::gtk_widget_get_parent(view_index(t, index as c_uint));
    let origin = gtk4::graphene::ffi::graphene_point_t { x: 0.0, y: 0.0 };
    let mut top = MaybeUninit::<gtk4::graphene::ffi::graphene_point_t>::zeroed();
    if !cell.is_null() && gtk::gtk_widget_compute_point(cell, (*t).cells_box, &origin, top.as_mut_ptr()) != 0 {
        let adj = gtk::gtk_scrolled_window_get_vadjustment((*t).scroll.cast());
        gtk::gtk_adjustment_set_value(adj, top.assume_init().y as f64);
    }
    gl::G_SOURCE_REMOVE
}

/// Focus the heading's cell, then scroll it to the top of the view
unsafe extern "C" fn go_to(data: *mut c_void, entry: *const CodeOutlineEntry) {
    let tb = data as Tb;
    let t = (*tb).tab;
    if t.is_null() || (*entry).line < 0 || (*entry).line as c_uint >= n_views(t) {
        return;
    }
    ipynb_tab_focus_cell(t, (*entry).line as c_uint);
    (*tb).scroll_key = ipynb_doc_cell_key((*t).doc.cast(), (*entry).line as c_uint);
    clear_source(&mut (*tb).scroll_source);
    (*tb).scroll_source = gl::g_idle_add(Some(on_scroll_idle), tb.cast());
}

unsafe extern "C" fn cursor_line(data: *mut c_void) -> c_int {
    let tb = data as Tb;
    if !(*tb).tab.is_null() { (*(*tb).tab).current as c_int } else { -1 }
}

unsafe extern "C" fn escape(data: *mut c_void) {
    let tb = data as Tb;
    if !(*tb).tab.is_null() {
        ipynb_tab_focus_cell((*tb).tab, (*(*tb).tab).current);
    }
}

unsafe extern "C" fn close_tagbar(data: *mut c_void) {
    let tb = data as Tb;
    if !(*tb).tab.is_null() {
        ipynb_tagbar_toggle((*tb).tab);
    }
}

/// The cells have no editing mode: the keys of the global mode
unsafe extern "C" fn nav_style(data: *mut c_void) -> c_int {
    let tb = data as Tb;
    if !(*tb).tab.is_null() { app_nav_style((*(*tb).tab).app) } else { NAV_STYLE_NOTEPAD }
}

unsafe extern "C" fn panel_action(data: *mut c_void, action: c_int) {
    let tb = data as Tb;
    if !(*tb).tab.is_null() {
        focus_route_panel_action((*(*tb).tab).app, outline_pane_list((*tb).pane), action);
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
    let entries = ipynb_outline_headings((*(*tb).tab).doc.cast());
    // Outputs coming in change the notebook, not its headings
    if !(*tb).entries.is_null() && ipynb_outline_same(entries, (*tb).entries) != 0 {
        gl::g_ptr_array_unref(entries.cast());
        return;
    }
    clear_entries(tb);
    (*tb).entries = entries;
    outline_pane_set_entries((*tb).pane, entries, 1, std::ptr::null());
}

unsafe extern "C" fn on_refresh_timeout(data: *mut c_void) -> Gboolean {
    let tb = data as Tb;
    (*tb).refresh_source = 0;
    refresh_now(tb);
    gl::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_cursor_timeout(data: *mut c_void) -> Gboolean {
    let tb = data as Tb;
    (*tb).cursor_source = 0;
    if !(*tb).tab.is_null() && outline_pane_has_focus((*tb).pane) == 0 {
        outline_pane_follow_cursor((*tb).pane);
    }
    gl::G_SOURCE_REMOVE
}

/// The notebook changed: the headings are read again after a pause
///
/// # Safety
/// `t` is a notebook tab.
#[no_mangle]
pub unsafe extern "C" fn ipynb_tagbar_changed(t: *mut IpynbTab) {
    let tb = tagbar_of(t);
    if tb.is_null() {
        return;
    }
    if outline_pane_shown((*tb).pane) == 0 {
        (*tb).stale = true;
        return;
    }
    clear_source(&mut (*tb).refresh_source);
    (*tb).refresh_source = gl::g_timeout_add(REFRESH_DELAY_MS, Some(on_refresh_timeout), tb.cast());
}

/// The current cell changed: its heading is selected after a pause
///
/// # Safety
/// `t` is a notebook tab.
#[no_mangle]
pub unsafe extern "C" fn ipynb_tagbar_cursor_moved(t: *mut IpynbTab) {
    let tb = tagbar_of(t);
    if tb.is_null() || outline_pane_shown((*tb).pane) == 0 || (*tb).cursor_source != 0 {
        return;
    }
    (*tb).cursor_source = gl::g_timeout_add(CURSOR_DELAY_MS, Some(on_cursor_timeout), tb.cast());
}

// --- Public ---

/// Put content (the scrolled cells) and the tagbar side by side; returns
/// the GtkPaned to add to the tab
///
/// # Safety
/// `t` is a notebook tab being built, `content` a widget.
#[no_mangle]
pub unsafe extern "C" fn ipynb_tagbar_wrap(t: *mut IpynbTab, content: *mut Widget) -> *mut Widget {
    let tb = Box::into_raw(Box::new(IpynbTagbar {
        tab: t,
        pane: null_mut(),
        entries: null_mut(),
        refresh_source: 0,
        cursor_source: 0,
        scroll_source: 0,
        scroll_key: 0,
        stale: false,
    }));
    (*t).tagbar = tb.cast();
    (*tb).pane = outline_pane_new(content, &mut (*(*t).app).editor_tagbar_width,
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
#[no_mangle]
pub unsafe extern "C" fn ipynb_tagbar_release(t: *mut IpynbTab) {
    let tb = tagbar_of(t);
    if tb.is_null() {
        return;
    }
    clear_source(&mut (*tb).refresh_source);
    clear_source(&mut (*tb).cursor_source);
    clear_source(&mut (*tb).scroll_source);
    outline_pane_detach((*tb).pane);
    (*tb).tab = null_mut();
    (*t).tagbar = null_mut();
}

/// Show or hide the tagbar (focus unchanged)
///
/// # Safety
/// `t` is a notebook tab.
#[no_mangle]
pub unsafe extern "C" fn ipynb_tagbar_set_shown(t: *mut IpynbTab, shown: Gboolean) {
    let tb = tagbar_of(t);
    if tb.is_null() || shown == outline_pane_shown((*tb).pane) {
        return;
    }
    outline_pane_set_shown((*tb).pane, shown);
    if shown != 0 && ((*tb).entries.is_null() || (*tb).stale) {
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
#[no_mangle]
pub unsafe extern "C" fn ipynb_tagbar_shown(t: *mut IpynbTab) -> Gboolean {
    let tb = tagbar_of(t);
    (!tb.is_null() && outline_pane_shown((*tb).pane) != 0) as Gboolean
}

/// Show the tagbar, the focus in it, or hide it, the focus back in the
/// current cell (this tab only, not saved)
///
/// # Safety
/// `t` is a notebook tab.
#[no_mangle]
pub unsafe extern "C" fn ipynb_tagbar_toggle(t: *mut IpynbTab) {
    let tb = tagbar_of(t);
    if tb.is_null() {
        return;
    }
    let show = (outline_pane_shown((*tb).pane) == 0) as Gboolean;
    ipynb_tagbar_set_shown(t, show);
    if show != 0 {
        outline_pane_focus((*tagbar_of(t)).pane);
    } else {
        ipynb_tab_focus_cell(t, (*t).current);
    }
}

/// The tagbar's list while shown, else NULL
///
/// # Safety
/// `t` is a notebook tab.
#[no_mangle]
pub unsafe extern "C" fn ipynb_tagbar_list(t: *mut IpynbTab) -> *mut Widget {
    if ipynb_tagbar_shown(t) != 0 { outline_pane_list((*tagbar_of(t)).pane) } else { null_mut() }
}

/// Whether the focus is in the tagbar (its list or search bar)
///
/// # Safety
/// `t` is a notebook tab.
#[no_mangle]
pub unsafe extern "C" fn ipynb_tagbar_has_focus(t: *mut IpynbTab) -> Gboolean {
    if ipynb_tagbar_shown(t) == 0 {
        return 0;
    }
    let panel = gtk::gtk_paned_get_end_child(outline_pane_widget((*tagbar_of(t)).pane).cast());
    let root = if !panel.is_null() { gtk::gtk_widget_get_root(panel) } else { null_mut() };
    let focus = if !root.is_null() { gtk::gtk_root_get_focus(root) } else { null_mut() };
    (!focus.is_null() && gtk::gtk_widget_is_ancestor(focus, panel) != 0) as Gboolean
}
