//! Terminal panes of saved layouts and the exact arrangement put back after
//! a layout preview (terminal/terminal.rs; shares terminal.rs
//! with terminal)

use crate::core::app_types::{app_static, App, AppData};
use crate::glib::{cstr, strdup, Gboolean};
use crate::gtk_glue::borrow_c;
use crate::terminal::terminal::{cur_box, forget, new_pane, notebook_add, notebook_new, notebook_of, term_all_panes};
use crate::workspace::layout_store::{term_layout_parse, TermLayoutNode, TERM_LAYOUT_MAX_TABS};
use crate::gtk_glue::{paned_frac_data, set_paned_frac_data};
use gtk4::glib::translate::{from_glib_borrow, from_glib_full, from_glib_none, Borrowed, IntoGlibPtr};
use gtk4::glib::WeakRef;
use gtk4::prelude::*;
use gtk4::{Notebook, Paned, Widget};
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::null_mut;

type CWidget = gtk4::ffi::GtkWidget;
type CPtrArray = gtk4::glib::ffi::GPtrArray;

// ---------------------------------------------------------------------------
// Pane tree of saved layouts (layout_store.rs)
// ---------------------------------------------------------------------------

/// The fraction of a split: from its position once laid out, else the one
/// it was built with, else a half
fn paned_frac(w: &Paned, vertical: bool) -> f64 {
    let len = if vertical { w.height() } else { w.width() };
    if len > 40 {
        w.position() as f64 / len as f64
    } else {
        paned_frac_data(w).unwrap_or(0.5) // as built
    }
}

fn is_vertical(p: &Paned) -> bool {
    p.orientation() == gtk4::Orientation::Vertical
}

fn describe_pane(w: &Widget, out: &mut Vec<u8>) {
    if let Some(nb) = w.downcast_ref::<Notebook>() {
        let n = nb.n_pages();
        out.push(b'T');
        if n > 1 {
            out.extend_from_slice((n as c_int).min(TERM_LAYOUT_MAX_TABS).to_string().as_bytes());
        }
        return;
    }
    let Some(p) = w.downcast_ref::<Paned>() else { return };
    let (a, b) = match (p.start_child(), p.end_child()) {
        (Some(a), Some(b)) => (a, b),
        (Some(c), None) | (None, Some(c)) => return describe_pane(&c, out),
        (None, None) => return,
    };
    let vertical = is_vertical(p);
    let frac = paned_frac(p, vertical);
    let num = crate::glib::ascii_formatd(c"%.3f", crate::cmacros::clamp(frac, 0.05, 0.95));
    out.push(if vertical { b'V' } else { b'H' });
    out.push(b':');
    out.extend_from_slice(num.as_bytes());
    out.push(b'(');
    describe_pane(&a, out);
    out.push(b',');
    describe_pane(&b, out);
    out.push(b')');
}

fn capture(term_box: Option<&Widget>) -> Vec<u8> {
    let mut out = Vec::new();
    if let Some(root) = term_box.and_then(|b| b.first_child()) {
        describe_pane(&root, &mut out);
    }
    out
}

/// Pane tree of the current workspace's terminals, as text; "" without
/// terminals. Caller frees.
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn term_layout_capture(app: *mut AppData) -> *mut c_char {
    strdup(&capture(cur_box(app).as_ref().map(|b| b.upcast_ref())))
}

/// The same for a workspace's terminal box
///
/// # Safety
/// `term_box` is NULL or a widget.
pub unsafe fn term_layout_capture_box(term_box: *mut CWidget) -> *mut c_char {
    let b = (!term_box.is_null()).then(|| borrow_c(term_box));
    strdup(&capture(b.as_deref()))
}

/// Terminals of the current workspace (every tab of every pane)
pub fn term_pane_count(app: *mut AppData) -> c_uint {
    term_all_panes(app).len() as c_uint
}

/// A new split of fraction frac (wired as every pane split), its children
/// set by split_set()
fn split_new(app: App, vertical: bool, frac: f64) -> Paned {
    let paned = Paned::new(if vertical { gtk4::Orientation::Vertical } else { gtk4::Orientation::Horizontal });
    paned.set_hexpand(true);
    paned.set_vexpand(true);
    crate::widgets::panels::wire_paned(&paned, app.as_raw());
    set_paned_frac_data(&paned, frac);
    paned
}

fn split_set(paned: &Paned, first: &Widget, second: &Widget) {
    paned.set_start_child(Some(first));
    paned.set_end_child(Some(second));
    paned.set_resize_start_child(true);
    paned.set_shrink_start_child(true);
    paned.set_resize_end_child(true);
    paned.set_shrink_end_child(true);
}

fn build_panes(app: App, node: &TermLayoutNode, existing: &[Widget], next: &mut usize) -> Widget {
    if node.is_terminal {
        let nb = notebook_new(app.as_raw());
        for _ in 0..node.tabs.max(1) {
            let vte = match existing.get(*next) {
                Some(v) => {
                    *next += 1;
                    v.clone()
                }
                None => new_pane(app.as_raw(), None).upcast(),
            };
            notebook_add(&nb, &vte, None, -1);
        }
        nb.set_current_page(Some(0));
        return nb.upcast();
    }
    let paned = split_new(app, node.vertical, node.frac);
    // In order: the first child takes the first terminals (a split has both)
    let (Some(first), Some(second)) = (&node.first, &node.second) else { return paned.upcast() };
    let first = build_panes(app, first, existing, next);
    let second = build_panes(app, second, existing, next);
    split_set(&paned, &first, &second);
    paned.upcast()
}

fn empty_box(b: &gtk4::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

/// Take vte out of its notebook; None if in no notebook
fn detach(vte: &Widget) -> Option<Widget> {
    let nb = notebook_of(vte)?;
    let vte = vte.clone(); // the reference handed back
    if nb.tab_is_detachable(&vte) {
        nb.detach_tab(&vte);
    } else {
        nb.remove_page(nb.page_num(&vte));
    }
    Some(vte)
}

/// Take every terminal of the panel out of its notebook (in order) and
/// empty the panel
fn take_all_out(app: App, b: &gtk4::Box) -> Vec<Widget> {
    let taken = term_all_panes(app.as_raw()).iter().filter_map(detach).collect();
    empty_box(b);
    taken
}

/// Terminals out of any notebook, each referenced by the array (NULL:
/// none); made only from the spare argument of the functions below
#[derive(Clone, Copy)]
struct Spare(*mut CPtrArray);

impl Spare {
    fn is_null(self) -> bool {
        self.0.is_null()
    }

    /// Its terminals, in order
    fn items(self) -> Vec<Widget> {
        if self.0.is_null() {
            return Vec::new();
        }
        // SAFETY: an array of referenced widgets (Spare)
        unsafe { crate::glib::ptr_array_items::<CWidget>(self.0.cast()).iter().map(|&p| from_glib_none(p)).collect() }
    }

    /// Add a reference of vte
    fn add(self, vte: &Widget) {
        if !self.0.is_null() {
            // SAFETY: the array (Spare) takes a reference of its own
            unsafe { gtk4::glib::ffi::g_ptr_array_add(self.0, IntoGlibPtr::<*mut CWidget>::into_glib_ptr(vte.clone()).cast()) };
        }
    }

    /// Take vte out (its reference with it); None if absent
    fn take(self, vte: &Widget) -> Option<Widget> {
        let mut i: c_uint = 0;
        // SAFETY: the array (Spare); the reference stolen is handed over
        unsafe {
            if self.0.is_null() || gtk4::glib::ffi::g_ptr_array_find(self.0, vte.as_ptr().cast(), &mut i) == 0 {
                return None;
            }
            Some(from_glib_full(gtk4::glib::ffi::g_ptr_array_steal_index(self.0, i) as *mut CWidget))
        }
    }
}

/// Terminals not placed again: kept in spare, else closed with their widget
fn set_aside(app: App, left: &[Widget], spare: Spare) {
    for vte in left {
        forget(app.as_raw(), vte);
        spare.add(vte);
    }
}

/// Running terminals the arrangement has no place for become the last tabs
/// of the last pane (a new pane if there is none): nothing closes
fn stack_left(app: App, b: &gtk4::Box, left: &[Widget]) {
    if left.is_empty() {
        return;
    }
    let nb = match term_all_panes(app.as_raw()).last().and_then(notebook_of) {
        Some(nb) => nb,
        None => {
            let nb = notebook_new(app.as_raw());
            b.append(&nb);
            nb
        }
    };
    let current = nb.current_page();
    for vte in left {
        notebook_add(&nb, vte, None, -1);
    }
    if current.is_some() {
        nb.set_current_page(current); // the arranged tab stays in front
    }
}

/// Rebuild the panes as described, for layout previews: the terminals of
/// spare (out of any notebook, referenced) fill the panes after the running
/// ones, before new shells; those of spare beyond the tree go back to spare
///
/// # Safety
/// `app` is the application's data, `text` NULL or a C string, `spare`
/// NULL or an array of referenced terminals.
pub unsafe fn term_layout_apply_spare(app: *mut AppData, text: *const c_char, spare: *mut CPtrArray) {
    if app.is_null() {
        return;
    }
    layout_apply(app_static(app), cstr(text).unwrap_or_default(), Spare(spare));
}

fn layout_apply(app: App, text: &[u8], spare: Spare) {
    let tree = term_layout_parse(text);
    let (Some(tree), Some(b)) = (tree, cur_box(app.as_raw())) else { return };
    // The running terminals in order, then those set aside before
    let mut existing = take_all_out(app, &b);
    let running = existing.len();
    for p in spare.items() {
        if let Some(v) = spare.take(&p) {
            existing.push(v);
        }
    }
    let mut next = 0;
    b.append(&build_panes(app, &tree, &existing, &mut next));
    // Running terminals beyond the tree are stacked, those of spare go back
    stack_left(app, &b, existing.get(next..running).unwrap_or_default());
    set_aside(app, &existing[next.max(running)..], spare);
}

/// Rebuild the panes as described: running terminals are kept, in order;
/// missing panes get a new shell; running terminals beyond the tree become
/// the last tabs of the last pane (nothing closes)
///
/// # Safety
/// `app` is the application's data, `text` NULL or a C string.
pub unsafe fn term_layout_apply(app: *mut AppData, text: *const c_char) {
    if app.is_null() {
        return;
    }
    layout_apply(app_static(app), cstr(text).unwrap_or_default(), Spare(null_mut()));
}

/// Take vte out of its notebook; returns a reference the caller owns, NULL
/// if in no notebook
///
/// # Safety
/// `vte` is NULL or a widget.
pub unsafe fn terminal_detach_tab(vte: *mut CWidget) -> *mut CWidget {
    if vte.is_null() {
        return null_mut();
    }
    detach(&borrow_c(vte)).map_or(null_mut(), IntoGlibPtr::<*mut CWidget>::into_glib_ptr)
}

/// Add a detached terminal as the last tab of nb (a new tab label)
///
/// # Safety
/// `vte` a widget, `nb` a notebook.
pub unsafe fn terminal_attach_tab(vte: *mut CWidget, nb: *mut gtk4::ffi::GtkNotebook) {
    let nb: Borrowed<Notebook> = from_glib_borrow(nb);
    notebook_add(&nb, &borrow_c(vte), None, -1);
}

// ---------------------------------------------------------------------------
// Exact arrangement of the panel, put back after a layout preview or undo
// ---------------------------------------------------------------------------

/// TermSnapshot: a pane (its terminals) or a split of two
pub enum TermSnapshot {
    /// its terminals in tab order, its current tab
    Pane { terms: Vec<WeakRef<Widget>>, current: c_int },
    Split { vertical: bool, frac: f64, first: Box<TermSnapshot>, second: Box<TermSnapshot> },
}

fn snapshot_of(w: &Widget) -> Option<Box<TermSnapshot>> {
    if let Some(nb) = w.downcast_ref::<Notebook>() {
        if nb.n_pages() == 0 {
            return None;
        }
        let terms = (0..nb.n_pages()).filter_map(|p| nb.nth_page(Some(p))).map(|t| t.downgrade()).collect();
        let current = nb.current_page().map_or(-1, |c| c as c_int);
        return Some(Box::new(TermSnapshot::Pane { terms, current }));
    }
    let p = w.downcast_ref::<Paned>()?;
    let a = p.start_child().and_then(|c| snapshot_of(&c));
    let b = p.end_child().and_then(|c| snapshot_of(&c));
    let (first, second) = match (a, b) {
        (Some(a), Some(b)) => (a, b),
        (a, b) => return a.or(b),
    };
    let vertical = is_vertical(p);
    Some(Box::new(TermSnapshot::Split { vertical, frac: paned_frac(p, vertical), first, second }))
}

/// Exact arrangement of the terminal panel; NULL without terminals
pub fn term_snapshot_take(app: *mut AppData) -> *mut TermSnapshot {
    cur_box(app).and_then(|b| b.first_child()).and_then(|r| snapshot_of(&r)).map_or(null_mut(), Box::into_raw)
}

/// # Safety
/// `snap` is NULL or a snapshot of term_snapshot_take(), not used after.
pub unsafe fn term_snapshot_free(snap: *mut TermSnapshot) {
    if !snap.is_null() {
        drop(Box::from_raw(snap));
    }
}

/// The terminals of snap's panes still alive, with their pane's number
/// (from 1, in tree order); a terminal in two panes keeps the last
fn map_term_leaves(snap: &TermSnapshot, map: &mut Vec<(Widget, c_int)>, next_pane: &mut c_int) {
    match snap {
        TermSnapshot::Pane { terms, .. } => {
            let pane = *next_pane;
            *next_pane += 1;
            for vte in terms.iter().filter_map(WeakRef::upgrade) {
                match map.iter_mut().find(|(k, _)| *k == vte) {
                    Some(e) => e.1 = pane + 1,
                    None => map.push((vte, pane + 1)),
                }
            }
        }
        TermSnapshot::Split { first, second, .. } => {
            map_term_leaves(first, map, next_pane);
            map_term_leaves(second, map, next_pane);
        }
    }
}

/// TRUE when every still-live terminal present in both snapshots is in the
/// same pane
///
/// # Safety
/// `a` and `b` are NULL or snapshots.
pub unsafe fn term_snapshot_same_panes(a: *const TermSnapshot, b: *const TermSnapshot) -> Gboolean {
    if a == b {
        return 1;
    }
    let (Some(a), Some(b)) = (a.as_ref(), b.as_ref()) else { return 0 };
    let (mut ma, mut mb) = (Vec::new(), Vec::new());
    let (mut pa, mut pb) = (0, 0);
    map_term_leaves(a, &mut ma, &mut pa);
    map_term_leaves(b, &mut mb, &mut pb);
    let same = ma.iter().all(|(k, va)| mb.iter().find(|(kb, _)| kb == k).is_none_or(|(_, vb)| vb == va));
    same as Gboolean
}

/// Take vte from pool (the terminals out of their notebooks); false if absent
fn take_from(pool: &mut Vec<Widget>, vte: &Widget) -> bool {
    match pool.iter().position(|v| v == vte) {
        Some(i) => {
            pool.remove(i);
            true
        }
        None => false,
    }
}

fn rebuild_snapshot(app: App, snap: &TermSnapshot, taken: &mut Vec<Widget>, spare: Spare) -> Option<Widget> {
    match snap {
        TermSnapshot::Pane { terms, current } => {
            let nb = notebook_new(app.as_raw());
            for vte in terms.iter().filter_map(WeakRef::upgrade) {
                if take_from(taken, &vte) || spare.take(&vte).is_some() {
                    notebook_add(&nb, &vte, None, -1);
                } else if spare.is_null() && notebook_of(&vte).is_some() {
                    // Moved into an editor or preview notebook since the snapshot: bring it back
                    if let Some(detached) = detach(&vte) {
                        notebook_add(&nb, &detached, None, -1);
                    }
                }
            }
            let n = nb.n_pages() as c_int;
            if n == 0 {
                return None; // its shells exited meanwhile
            }
            nb.set_current_page(Some((*current).min(n - 1) as u32));
            Some(nb.upcast())
        }
        TermSnapshot::Split { vertical, frac, first, second } => {
            let a = rebuild_snapshot(app, first, taken, spare);
            let b = rebuild_snapshot(app, second, taken, spare);
            let (a, b) = match (a, b) {
                (Some(a), Some(b)) => (a, b),
                (a, b) => return a.or(b),
            };
            let paned = split_new(app, *vertical, *frac);
            split_set(&paned, &a, &b);
            Some(paned.upcast())
        }
    }
}

/// Put the panel back as taken, with the terminals of the panel or of
/// spare; the other terminals of the panel go to spare, or without spare
/// become the last tabs of the last pane
///
/// # Safety
/// `app` is the application's data, `snap` NULL or a snapshot, `spare`
/// NULL or an array of referenced terminals.
pub unsafe fn term_snapshot_restore(app: *mut AppData, snap: *const TermSnapshot, spare: *mut CPtrArray) {
    if app.is_null() {
        return;
    }
    let spare = Spare(spare);
    let Some(b) = cur_box(app) else { return };
    let mut taken = take_all_out(app_static(app), &b);
    if let Some(root) = snap.as_ref().and_then(|s| rebuild_snapshot(app_static(app), s, &mut taken, spare)) {
        b.append(&root);
    }
    if !spare.is_null() {
        set_aside(app_static(app), &taken, spare);
    } else {
        stack_left(app_static(app), &b, &taken); // terminals opened since the snapshot
    }
}
