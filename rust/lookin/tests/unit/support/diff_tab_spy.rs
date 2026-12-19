//! The real Diff tabs for the suites of modules that open them.
//! take(window, out) finds the Diff tabs open in a window, waits for each
//! comparison to end (polled, up to 10 s), appends
//! "[diff <tab title>|<left header>|<right header>|<stats>|<left text>|<right text>]"
//! per tab to out, then closes them. The app needs a notebook and an
//! editor box (a hidden one: the tabs go to the preview notebook) for the
//! tabs to open. (The old tests/diff_tab_spy.h)

use super::borrowed;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

fn collect(w: *mut GtkWidget, out: &mut Vec<*mut GtkWidget>) {
    // SAFETY: a widget tree
    unsafe {
        if lookin::preview::diff_tab::diff_tab_is_page(&glib::translate::from_glib_borrow(w)) {
            out.push(w);
            return;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            collect(c, out);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

/// The first widget of type t in w (w included), or NULL
pub fn find(w: *mut GtkWidget, t: glib::ffi::GType) -> *mut GtkWidget {
    // SAFETY: a widget tree
    unsafe {
        if glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), t) != 0 {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find(c, t);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// The text of a text view
pub fn text(view: *mut GtkWidget) -> String {
    // SAFETY: a text view
    unsafe {
        let b = g::gtk_text_view_get_buffer(view.cast());
        let (mut s, mut e) = (std::mem::zeroed::<g::GtkTextIter>(), std::mem::zeroed::<g::GtkTextIter>());
        g::gtk_text_buffer_get_bounds(b, &mut s, &mut e);
        super::owned(g::gtk_text_buffer_get_text(b, &s, &e, 1)).unwrap_or_default()
    }
}

/// The parts of a Diff tab (its root box): the stats label, the left and
/// right boxes of the split view (header, scrolled view)
pub fn stats(page: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a Diff tab
    unsafe { g::gtk_widget_get_first_child(g::gtk_widget_get_first_child(page)) }
}

pub fn side(page: *mut GtkWidget, right: bool) -> *mut GtkWidget {
    // SAFETY: a Diff tab
    unsafe {
        let stack = g::gtk_widget_get_last_child(page);
        let paned = g::gtk_stack_get_child_by_name(stack.cast(), c"split".as_ptr());
        if right {
            g::gtk_paned_get_end_child(paned.cast())
        } else {
            g::gtk_paned_get_start_child(paned.cast())
        }
    }
}

/// The text of a label ("" for none)
pub fn label(w: *mut GtkWidget) -> String {
    // SAFETY: a label
    unsafe { borrowed(g::gtk_label_get_text(w.cast())).unwrap_or("").to_string() }
}

/// The comparison of page done (its stats no longer "Comparing…"), polled up to 10 s
pub fn wait(page: *mut GtkWidget) -> bool {
    let st = stats(page);
    let end = Instant::now() + Duration::from_secs(10);
    while label(st) == "Comparing…" {
        if Instant::now() > end {
            return false;
        }
        if !super::iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    true
}

fn describe(page: *mut GtkWidget, out: &mut String) {
    assert!(wait(page));
    // SAFETY: a Diff tab and its widgets
    unsafe {
        let nb = g::gtk_widget_get_ancestor(page, g::gtk_notebook_get_type());
        let tab = if nb.is_null() { null_mut() } else { g::gtk_notebook_get_tab_label(nb.cast(), page) };
        let title = if tab.is_null() { None } else { borrowed(g::gtk_widget_get_tooltip_text(tab)) };
        let l = side(page, false);
        let r = side(page, true);
        let lt = text(find(l, g::gtk_text_view_get_type()));
        let rt = text(find(r, g::gtk_text_view_get_type()));
        out.push_str(&format!("[diff {}|{}|{}|{}|{lt}|{rt}]", title.unwrap_or("(no tab)"),
                              label(g::gtk_widget_get_first_child(l)), label(g::gtk_widget_get_first_child(r)),
                              label(stats(page))));
    }
}

/// Describe then close the Diff tabs of window; false when there is none
pub fn take(window: *mut GtkWidget, out: &mut String) -> bool {
    let mut pages = Vec::new();
    collect(window, &mut pages);
    for &page in &pages {
        describe(page, out);
        // SAFETY: a Diff tab, its notebook
        unsafe {
            let nb = g::gtk_widget_get_ancestor(page, g::gtk_notebook_get_type());
            if !nb.is_null() {
                g::gtk_notebook_remove_page(nb.cast(), g::gtk_notebook_page_num(nb.cast(), page));
            }
        }
    }
    !pages.is_empty()
}
