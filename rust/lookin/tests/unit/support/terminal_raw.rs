//! The terminal panel as the suites drive it: raw widgets, C strings and
//! arrays (NULL: none) over the safe functions of its modules.

use gtk4::ffi::{GtkNotebook, GtkWidget};
use gtk4::glib::ffi::{g_ptr_array_add, g_ptr_array_set_size, GPtrArray};
use gtk4::glib::translate::{from_glib_none, IntoGlibPtr};
use gtk4::prelude::*;
use lookin::core::app_types::{App, VirtualLayout};
use lookin::glib::{cstr, strdup};
use crate::support::raw_slots::{app_widget, to_c};
use lookin::terminal::term_layout::{self, TermSnapshot};
use lookin::terminal::terminal;
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;

/// The pointer of a widget someone else holds (None: NULL)
fn raw<W: IsA<gtk4::Widget>>(w: Option<W>) -> *mut GtkWidget {
    w.map_or(null_mut(), |w| w.upcast_ref::<gtk4::Widget>().as_ptr())
}

/// The pointer of a widget, its reference given to the caller (None: NULL)
fn given(w: Option<gtk4::Widget>) -> *mut GtkWidget {
    w.map_or(null_mut(), IntoGlibPtr::<*mut GtkWidget>::into_glib_ptr)
}

/// Run f with the terminals of an array owning its references, and put
/// back those left
unsafe fn with_spare(spare: *mut GPtrArray, f: impl FnOnce(Option<&mut Vec<gtk4::Widget>>)) {
    if spare.is_null() {
        f(None);
        return;
    }
    // SAFETY: the caller's array of referenced widgets
    unsafe {
        let items = lookin::glib::ptr_array_items::<GtkWidget>(spare.cast());
        let mut list: Vec<gtk4::Widget> = items.iter().map(|&p| from_glib_none(p)).collect();
        g_ptr_array_set_size(spare, 0);
        f(Some(&mut list));
        for w in list {
            g_ptr_array_add(spare, given(Some(w)).cast());
        }
    }
}

pub fn term_layout_capture(app: App) -> *mut c_char {
    strdup(&term_layout::term_layout_capture(app))
}

pub unsafe fn term_layout_capture_box(term_box: *mut GtkWidget) -> *mut c_char {
    strdup(&term_layout::term_layout_capture_box(app_widget::<gtk4::Box>(term_box).as_ref()))
}

/// # Safety
/// `text` is NULL or a C string.
pub unsafe fn term_layout_apply(app: App, text: *const c_char) {
    // SAFETY: the caller's
    term_layout::term_layout_apply(app, unsafe { cstr(text) }.unwrap_or_default(), None);
}

/// # Safety
/// `text` is NULL or a C string, `spare` NULL or an array of referenced terminals.
pub unsafe fn term_layout_apply_spare(app: App, text: *const c_char, spare: *mut GPtrArray) {
    // SAFETY: the caller's
    unsafe { with_spare(spare, |s| term_layout::term_layout_apply(app, cstr(text).unwrap_or_default(), s)) }
}

pub unsafe fn terminal_detach_tab(vte: *mut GtkWidget) -> *mut GtkWidget {
    given(app_widget::<gtk4::Widget>(vte).and_then(|v| term_layout::terminal_detach_tab(&v)))
}

pub unsafe fn terminal_attach_tab(vte: *mut GtkWidget, nb: *mut GtkNotebook) {
    if let (Some(vte), Some(nb)) = (app_widget::<gtk4::Widget>(vte), app_widget::<gtk4::Notebook>(nb.cast())) {
        term_layout::terminal_attach_tab(&vte, &nb);
    }
}

pub fn term_snapshot_take(app: App) -> *mut TermSnapshot {
    term_layout::term_snapshot_take(app).map_or(null_mut(), Box::into_raw)
}

/// # Safety
/// `snap` is NULL or a snapshot of term_snapshot_take(), not used after.
pub unsafe fn term_snapshot_free(snap: *mut TermSnapshot) {
    if !snap.is_null() {
        // SAFETY: the caller's
        drop(unsafe { Box::from_raw(snap) });
    }
}

/// # Safety
/// `a` and `b` are NULL or snapshots.
pub unsafe fn term_snapshot_same_panes(a: *const TermSnapshot, b: *const TermSnapshot) -> c_int {
    // SAFETY: the caller's
    unsafe { term_layout::term_snapshot_same_panes(a.as_ref(), b.as_ref()) as c_int }
}

/// # Safety
/// `snap` is NULL or a snapshot, `spare` NULL or an array of referenced terminals.
pub unsafe fn term_snapshot_restore(app: App, snap: *const TermSnapshot, spare: *mut GPtrArray) {
    // SAFETY: the caller's
    unsafe { with_spare(spare, |s| term_layout::term_snapshot_restore(app, snap.as_ref(), s)) }
}

pub fn term_current_box(app: App) -> *mut GtkWidget {
    raw(terminal::term_current_box(app))
}

pub unsafe fn term_notebook_of(vte: *mut GtkWidget) -> *mut GtkNotebook {
    raw(app_widget::<gtk4::Widget>(vte).and_then(|v| terminal::notebook_of(&v))).cast()
}

/// A new terminal, floating
///
/// # Safety
/// `cwd` is NULL or a C string.
pub unsafe fn term_new_pane(app: App, cwd: *const c_char) -> *mut GtkWidget {
    // SAFETY: the caller's
    to_c(terminal::term_new_pane(app, unsafe { cstr(cwd) }))
}

pub unsafe fn terminal_add_tab(app: App, nb: *mut GtkNotebook) -> *mut GtkWidget {
    raw(app_widget::<gtk4::Notebook>(nb.cast()).map(|nb| terminal::terminal_add_tab(app, &nb)))
}

pub unsafe fn terminal_move_tab(vte: *mut GtkWidget, nb: *mut GtkNotebook) {
    if let (Some(vte), Some(nb)) = (app_widget::<gtk4::Widget>(vte), app_widget::<gtk4::Notebook>(nb.cast())) {
        terminal::terminal_move_tab(&vte, &nb);
    }
}

pub unsafe fn terminal_init(app: App, panel: *mut GtkWidget) {
    let panel = app_widget::<gtk4::Widget>(panel).and_downcast::<gtk4::ScrolledWindow>();
    terminal::terminal_init(app, panel.as_ref());
}

pub fn terminal_workspace_box(ws: &VirtualLayout) -> *mut GtkWidget {
    raw(terminal::workspace_box(ws))
}

pub fn terminal_last_focused(app: App) -> *mut GtkWidget {
    raw(terminal::terminal_last_focused(app))
}

pub unsafe fn terminal_forget(app: App, vte: *mut GtkWidget) {
    if let Some(vte) = app_widget::<gtk4::Widget>(vte) {
        terminal::terminal_forget(app, &vte);
    }
}
