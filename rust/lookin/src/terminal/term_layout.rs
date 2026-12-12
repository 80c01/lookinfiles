//! Terminal panes of saved layouts and the exact arrangement put back after
//! a layout preview (src/terminal/terminal.h; shares terminal_private.h
//! with terminal)
//!
//! Written on the C API of GTK, as the C was.

use crate::capi::terminal_private::{term_all_panes, term_current_box, term_notebook_add, term_notebook_new,
                                    term_notebook_of, term_new_pane, terminal_forget};
use crate::core::app_types::AppData;
use crate::widgets::panels::wire_paned_controllers;
use crate::workspace::layout_store::{term_layout_free, term_layout_parse, TermLayoutNode};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
type CPtrArray = gffi::GPtrArray;

/// TERM_LAYOUT_MAX_TABS (layout_store.h)
const TERM_LAYOUT_MAX_TABS: c_int = 32;

// ---------------------------------------------------------------------------
// Pane tree of saved layouts (layout_store.h)
// ---------------------------------------------------------------------------

const PANED_FRAC_KEY: &CStr = c"term-paned-frac"; // also set by panels

unsafe fn is_a(w: *mut Widget, t: gffi::GType) -> bool {
    !w.is_null() && gobject::g_type_check_instance_is_a(w.cast(), t) != 0
}

unsafe fn is_notebook(w: *mut Widget) -> bool {
    is_a(w, gtk::gtk_notebook_get_type())
}

unsafe fn is_paned(w: *mut Widget) -> bool {
    is_a(w, gtk::gtk_paned_get_type())
}

unsafe extern "C" fn unref(p: *mut c_void) {
    gobject::g_object_unref(p.cast());
}

unsafe fn index(a: *mut CPtrArray, i: c_uint) -> *mut Widget {
    *(*a).pdata.add(i as usize) as *mut Widget
}

/// The fraction of a split: from its position once laid out, else the one
/// it was built with, else a half
unsafe fn paned_frac(w: *mut Widget, vertical: bool) -> f64 {
    let saved = gobject::g_object_get_data(w.cast(), PANED_FRAC_KEY.as_ptr()) as *const f64;
    let len = if vertical { gtk::gtk_widget_get_height(w) } else { gtk::gtk_widget_get_width(w) };
    if len > 40 {
        gtk::gtk_paned_get_position(w.cast()) as f64 / len as f64
    } else if !saved.is_null() {
        *saved
    } else {
        0.5
    }
}

unsafe fn describe_pane(w: *mut Widget, out: &mut Vec<u8>) {
    if is_notebook(w) {
        let n = gtk::gtk_notebook_get_n_pages(w.cast());
        out.push(b'T');
        if n > 1 {
            out.extend_from_slice(n.min(TERM_LAYOUT_MAX_TABS).to_string().as_bytes());
        }
        return;
    }
    if !is_paned(w) {
        return;
    }
    let a = gtk::gtk_paned_get_start_child(w.cast());
    let b = gtk::gtk_paned_get_end_child(w.cast());
    if a.is_null() || b.is_null() {
        describe_pane(if !a.is_null() { a } else { b }, out);
        return;
    }
    let vertical = gtk::gtk_orientable_get_orientation(w.cast()) == gtk::GTK_ORIENTATION_VERTICAL;
    let frac = paned_frac(w, vertical);
    let num = crate::glib::ascii_formatd(c"%.3f", crate::cmacros::clamp(frac, 0.05, 0.95));
    out.push(if vertical { b'V' } else { b'H' });
    out.push(b':');
    out.extend_from_slice(num.as_bytes());
    out.push(b'(');
    describe_pane(a, out);
    out.push(b',');
    describe_pane(b, out);
    out.push(b')');
}

/// Pane tree of the current workspace's terminals, as text; "" without
/// terminals. Caller frees.
#[no_mangle]
pub unsafe extern "C" fn term_layout_capture(app: *mut AppData) -> *mut c_char {
    term_layout_capture_box(term_current_box(app))
}

/// The same for a workspace's terminal box
#[no_mangle]
pub unsafe extern "C" fn term_layout_capture_box(term_box: *mut Widget) -> *mut c_char {
    let mut out = Vec::new();
    let root = if term_box.is_null() { null_mut() } else { gtk::gtk_widget_get_first_child(term_box) };
    if !root.is_null() {
        describe_pane(root, &mut out);
    }
    crate::glib::strdup(&out)
}

/// Terminals of the current workspace (every tab of every pane)
#[no_mangle]
pub unsafe extern "C" fn term_pane_count(app: *mut AppData) -> c_uint {
    let panes = term_all_panes(app);
    let n = (*panes).len;
    gffi::g_ptr_array_unref(panes);
    n
}

/// A new split of fraction frac (wired as every pane split), its children
/// set by split_set()
unsafe fn split_new(app: *mut AppData, vertical: bool, frac: f64) -> *mut Widget {
    let paned = gtk::gtk_paned_new(if vertical { gtk::GTK_ORIENTATION_VERTICAL } else { gtk::GTK_ORIENTATION_HORIZONTAL });
    gtk::gtk_widget_set_hexpand(paned, gffi::GTRUE);
    gtk::gtk_widget_set_vexpand(paned, gffi::GTRUE);
    wire_paned_controllers(paned, app);
    let saved = gffi::g_malloc(std::mem::size_of::<f64>()) as *mut f64;
    *saved = frac;
    gobject::g_object_set_data_full(paned.cast(), PANED_FRAC_KEY.as_ptr(), saved.cast(), Some(gffi::g_free));
    paned
}

unsafe fn split_set(paned: *mut Widget, first: *mut Widget, second: *mut Widget) {
    gtk::gtk_paned_set_start_child(paned.cast(), first);
    gtk::gtk_paned_set_end_child(paned.cast(), second);
    gtk::gtk_paned_set_resize_start_child(paned.cast(), gffi::GTRUE);
    gtk::gtk_paned_set_shrink_start_child(paned.cast(), gffi::GTRUE);
    gtk::gtk_paned_set_resize_end_child(paned.cast(), gffi::GTRUE);
    gtk::gtk_paned_set_shrink_end_child(paned.cast(), gffi::GTRUE);
}

unsafe fn build_panes(app: *mut AppData, node: *const TermLayoutNode, existing: *mut CPtrArray, next: &mut c_uint) -> *mut Widget {
    if (*node).is_terminal != 0 {
        let nb = term_notebook_new(app);
        for _ in 0..(*node).tabs.max(1) {
            let vte = if *next < (*existing).len {
                *next += 1;
                index(existing, *next - 1)
            } else {
                term_new_pane(app, null())
            };
            term_notebook_add(nb.cast(), vte, null_mut(), -1);
        }
        gtk::gtk_notebook_set_current_page(nb.cast(), 0);
        return nb;
    }
    let paned = split_new(app, (*node).vertical != 0, (*node).frac);
    // In order: the first child takes the first terminals
    let first = build_panes(app, (*node).first, existing, next);
    let second = build_panes(app, (*node).second, existing, next);
    split_set(paned, first, second);
    paned
}

unsafe fn empty_box(app: *mut AppData) {
    let mut c = gtk::gtk_widget_get_first_child(term_current_box(app));
    while !c.is_null() {
        gtk::gtk_box_remove(term_current_box(app).cast(), c);
        c = gtk::gtk_widget_get_first_child(term_current_box(app));
    }
}

/// Take every terminal of the panel out of its notebook (referenced, in
/// order) and empty the panel
unsafe fn take_all_out(app: *mut AppData) -> *mut CPtrArray {
    let taken = gffi::g_ptr_array_new_with_free_func(Some(unref));
    let panes = term_all_panes(app);
    for i in 0..(*panes).len {
        let vte = terminal_detach_tab(index(panes, i));
        if !vte.is_null() {
            gffi::g_ptr_array_add(taken, vte.cast());
        }
    }
    gffi::g_ptr_array_unref(panes);
    empty_box(app);
    taken
}

/// Terminals not placed again: kept in spare, else closed with their widget
unsafe fn set_aside(app: *mut AppData, left: *mut CPtrArray, spare: *mut CPtrArray) {
    for i in 0..(*left).len {
        let vte = index(left, i);
        terminal_forget(app, vte);
        if !spare.is_null() {
            gffi::g_ptr_array_add(spare, gobject::g_object_ref(vte.cast()).cast());
        }
    }
}

/// Running terminals the arrangement has no place for become the last tabs
/// of the last pane (a new pane if there is none): nothing closes
unsafe fn stack_left(app: *mut AppData, left: *mut CPtrArray) {
    if (*left).len == 0 {
        return;
    }
    let panes = term_all_panes(app);
    let mut nb = if (*panes).len > 0 { term_notebook_of(index(panes, (*panes).len - 1)) } else { null_mut() };
    gffi::g_ptr_array_unref(panes);
    if nb.is_null() {
        nb = term_notebook_new(app).cast();
        gtk::gtk_box_append(term_current_box(app).cast(), nb.cast());
    }
    let current = gtk::gtk_notebook_get_current_page(nb);
    for i in 0..(*left).len {
        term_notebook_add(nb, index(left, i), null_mut(), -1);
    }
    if current >= 0 {
        gtk::gtk_notebook_set_current_page(nb, current); // the arranged tab stays in front
    }
    gffi::g_ptr_array_set_size(left, 0);
}

/// Rebuild the panes as described, for layout previews: the terminals of
/// spare (out of any notebook, referenced) fill the panes after the running
/// ones, before new shells; those of spare beyond the tree go back to spare
#[no_mangle]
pub unsafe extern "C" fn term_layout_apply_spare(app: *mut AppData, text: *const c_char, spare: *mut CPtrArray) {
    let tree = term_layout_parse(text);
    if tree.is_null() || term_current_box(app).is_null() {
        term_layout_free(tree);
        return;
    }
    // The running terminals in order, then those set aside before
    let existing = take_all_out(app);
    let running = (*existing).len;
    while !spare.is_null() && (*spare).len > 0 {
        gffi::g_ptr_array_add(existing, gffi::g_ptr_array_steal_index(spare, 0));
    }
    let mut next: c_uint = 0;
    gtk::gtk_box_append(term_current_box(app).cast(), build_panes(app, tree, existing, &mut next));
    // Running terminals beyond the tree are stacked, those of spare go back
    let left = gffi::g_ptr_array_new_with_free_func(Some(unref));
    for i in next..running {
        gffi::g_ptr_array_add(left, gobject::g_object_ref(index(existing, i).cast()).cast());
    }
    stack_left(app, left);
    gffi::g_ptr_array_unref(left);
    gffi::g_ptr_array_remove_range(existing, 0, next.max(running));
    set_aside(app, existing, spare);
    gffi::g_ptr_array_unref(existing);
    term_layout_free(tree);
}

/// Rebuild the panes as described: running terminals are kept, in order;
/// missing panes get a new shell; running terminals beyond the tree become
/// the last tabs of the last pane (nothing closes)
#[no_mangle]
pub unsafe extern "C" fn term_layout_apply(app: *mut AppData, text: *const c_char) {
    term_layout_apply_spare(app, text, null_mut());
}

/// Take vte out of its notebook; returns a reference the caller owns, NULL
/// if in no notebook
#[no_mangle]
pub unsafe extern "C" fn terminal_detach_tab(vte: *mut Widget) -> *mut Widget {
    let nb = if vte.is_null() { null_mut() } else { term_notebook_of(vte) };
    if nb.is_null() {
        return null_mut();
    }
    gobject::g_object_ref(vte.cast());
    if gtk::gtk_notebook_get_tab_detachable(nb, vte) != 0 {
        gtk::gtk_notebook_detach_tab(nb, vte);
    } else {
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, vte));
    }
    vte
}

/// Add a detached terminal as the last tab of nb (a new tab label)
#[no_mangle]
pub unsafe extern "C" fn terminal_attach_tab(vte: *mut Widget, nb: *mut gtk::GtkNotebook) {
    term_notebook_add(nb, vte, null_mut(), -1);
}

// ---------------------------------------------------------------------------
// Exact arrangement of the panel, put back after a layout preview or undo
// ---------------------------------------------------------------------------

unsafe extern "C" fn weak_ref_free(data: *mut c_void) {
    if !data.is_null() {
        gobject::g_weak_ref_clear(data.cast());
        drop(Box::from_raw(data as *mut gobject::GWeakRef));
    }
}

unsafe fn weak_ref_new(obj: *mut c_void) -> *mut gobject::GWeakRef {
    let r: *mut gobject::GWeakRef = Box::into_raw(Box::new(std::mem::zeroed()));
    gobject::g_weak_ref_init(r, obj.cast());
    r
}

/// TermSnapshot: a pane (its terminals) or a split of two
pub struct TermSnapshot {
    is_pane: bool,
    terms: *mut CPtrArray, // pane: GWeakRef* to its terminals in tab order
    current: c_int,        // pane: current tab
    vertical: bool,
    frac: f64,
    first: *mut TermSnapshot,
    second: *mut TermSnapshot,
}

fn snapshot_new() -> TermSnapshot {
    TermSnapshot {
        is_pane: false,
        terms: null_mut(),
        current: 0,
        vertical: false,
        frac: 0.0,
        first: null_mut(),
        second: null_mut(),
    }
}

unsafe fn snapshot_of(w: *mut Widget) -> *mut TermSnapshot {
    if is_notebook(w) {
        let nb = w as *mut gtk::GtkNotebook;
        let n = gtk::gtk_notebook_get_n_pages(nb);
        if n == 0 {
            return null_mut();
        }
        let mut snap = snapshot_new();
        snap.is_pane = true;
        snap.terms = gffi::g_ptr_array_new_with_free_func(Some(weak_ref_free));
        for p in 0..n {
            gffi::g_ptr_array_add(snap.terms, weak_ref_new(gtk::gtk_notebook_get_nth_page(nb, p).cast()).cast());
        }
        snap.current = gtk::gtk_notebook_get_current_page(nb);
        return Box::into_raw(Box::new(snap));
    }
    if !is_paned(w) {
        return null_mut();
    }
    let a = snapshot_of(gtk::gtk_paned_get_start_child(w.cast()));
    let b = snapshot_of(gtk::gtk_paned_get_end_child(w.cast()));
    if a.is_null() || b.is_null() {
        return if !a.is_null() { a } else { b };
    }
    let mut snap = snapshot_new();
    snap.vertical = gtk::gtk_orientable_get_orientation(w.cast()) == gtk::GTK_ORIENTATION_VERTICAL;
    snap.frac = paned_frac(w, snap.vertical);
    snap.first = a;
    snap.second = b;
    Box::into_raw(Box::new(snap))
}

/// Exact arrangement of the terminal panel; NULL without terminals
#[no_mangle]
pub unsafe extern "C" fn term_snapshot_take(app: *mut AppData) -> *mut TermSnapshot {
    let b = term_current_box(app);
    let root = if b.is_null() { null_mut() } else { gtk::gtk_widget_get_first_child(b) };
    if root.is_null() {
        null_mut()
    } else {
        snapshot_of(root)
    }
}

#[no_mangle]
pub unsafe extern "C" fn term_snapshot_free(snap: *mut TermSnapshot) {
    if snap.is_null() {
        return;
    }
    let s = Box::from_raw(snap);
    if !s.terms.is_null() {
        gffi::g_ptr_array_unref(s.terms);
    }
    term_snapshot_free(s.first);
    term_snapshot_free(s.second);
}

/// The terminals of snap's panes still alive, with their pane's number
/// (from 1, in tree order); a terminal in two panes keeps the last
unsafe fn map_term_leaves(snap: *const TermSnapshot, map: &mut Vec<(*mut c_void, c_int)>, next_pane: &mut c_int) {
    if snap.is_null() {
        return;
    }
    if (*snap).is_pane {
        let pane = *next_pane;
        *next_pane += 1;
        for i in 0..(*(*snap).terms).len {
            let vte = gobject::g_weak_ref_get(index((*snap).terms, i).cast());
            if !vte.is_null() {
                match map.iter_mut().find(|(k, _)| *k == vte.cast()) {
                    Some(e) => e.1 = pane + 1,
                    None => map.push((vte.cast(), pane + 1)),
                }
                gobject::g_object_unref(vte);
            }
        }
        return;
    }
    map_term_leaves((*snap).first, map, next_pane);
    map_term_leaves((*snap).second, map, next_pane);
}

/// TRUE when every still-live terminal present in both snapshots is in the
/// same pane
#[no_mangle]
pub unsafe extern "C" fn term_snapshot_same_panes(a: *const TermSnapshot, b: *const TermSnapshot) -> Gboolean {
    if a == b {
        return gffi::GTRUE;
    }
    if a.is_null() || b.is_null() {
        return gffi::GFALSE;
    }
    let (mut ma, mut mb) = (Vec::new(), Vec::new());
    let (mut pa, mut pb) = (0, 0);
    map_term_leaves(a, &mut ma, &mut pa);
    map_term_leaves(b, &mut mb, &mut pb);
    let same = ma.iter().all(|(k, va)| mb.iter().find(|(kb, _)| kb == k).is_none_or(|(_, vb)| vb == va));
    same as Gboolean
}

/// Take vte from pool (the terminals out of their notebooks); FALSE if absent
unsafe fn take_from(pool: *mut CPtrArray, vte: *mut Widget) -> bool {
    let mut i: c_uint = 0;
    if pool.is_null() || gffi::g_ptr_array_find(pool, vte.cast(), &mut i) == 0 {
        return false;
    }
    gobject::g_object_unref(gffi::g_ptr_array_steal_index(pool, i).cast()); // the notebook holds it now
    true
}

unsafe fn rebuild_snapshot(app: *mut AppData, snap: *const TermSnapshot, taken: *mut CPtrArray, spare: *mut CPtrArray) -> *mut Widget {
    if (*snap).is_pane {
        let nb = term_notebook_new(app);
        for i in 0..(*(*snap).terms).len {
            let vte = gobject::g_weak_ref_get(index((*snap).terms, i).cast()) as *mut Widget;
            if vte.is_null() {
                continue;
            }
            if take_from(taken, vte) || take_from(spare, vte) {
                term_notebook_add(nb.cast(), vte, null_mut(), -1);
            } else if spare.is_null() && !term_notebook_of(vte).is_null() {
                // Moved into an editor or preview notebook since the snapshot: bring it back
                let detached = terminal_detach_tab(vte);
                if !detached.is_null() {
                    term_notebook_add(nb.cast(), detached, null_mut(), -1);
                    gobject::g_object_unref(detached.cast());
                }
            }
            gobject::g_object_unref(vte.cast());
        }
        let n = gtk::gtk_notebook_get_n_pages(nb.cast());
        if n == 0 {
            gobject::g_object_ref_sink(nb.cast());
            gobject::g_object_unref(nb.cast());
            return null_mut(); // its shells exited meanwhile
        }
        gtk::gtk_notebook_set_current_page(nb.cast(), (*snap).current.min(n - 1));
        return nb;
    }
    let a = rebuild_snapshot(app, (*snap).first, taken, spare);
    let b = rebuild_snapshot(app, (*snap).second, taken, spare);
    if a.is_null() || b.is_null() {
        return if !a.is_null() { a } else { b };
    }
    let paned = split_new(app, (*snap).vertical, (*snap).frac);
    split_set(paned, a, b);
    paned
}

/// Put the panel back as taken, with the terminals of the panel or of
/// spare; the other terminals of the panel go to spare, or without spare
/// become the last tabs of the last pane
#[no_mangle]
pub unsafe extern "C" fn term_snapshot_restore(app: *mut AppData, snap: *const TermSnapshot, spare: *mut CPtrArray) {
    if term_current_box(app).is_null() {
        return;
    }
    let taken = take_all_out(app);
    let root = if snap.is_null() { null_mut() } else { rebuild_snapshot(app, snap, taken, spare) };
    if !root.is_null() {
        gtk::gtk_box_append(term_current_box(app).cast(), root);
    }
    if !spare.is_null() {
        set_aside(app, taken, spare);
    } else {
        stack_left(app, taken); // terminals opened since the snapshot
    }
    gffi::g_ptr_array_unref(taken);
}
