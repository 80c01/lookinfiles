//! Walking and poking a widget tree in the suites of widget modules: the
//! n-th child, the n-th widget of a type (depth first), its tooltip, a
//! signal emitted, references.

use super::{borrowed, cstr};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use std::ptr::null_mut;

/// The n-th child of w (NULL past the last)
pub fn nth_child(w: *mut GtkWidget, n: usize) -> *mut GtkWidget {
    // SAFETY: w is a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        for _ in 0..n {
            if c.is_null() {
                break;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
        c
    }
}

/// The children of w, in order
pub fn children(w: *mut GtkWidget) -> Vec<*mut GtkWidget> {
    let mut out = Vec::new();
    // SAFETY: w is a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            out.push(c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    out
}

/// w is a non-NULL instance of t
pub fn is_type(w: *mut GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: w is NULL or a GObject
    !w.is_null() && unsafe { glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), t) } != 0
}

fn nth(w: *mut GtkWidget, t: glib::ffi::GType, n: &mut i32) -> *mut GtkWidget {
    if is_type(w, t) {
        if *n == 0 {
            return w;
        }
        *n -= 1;
    }
    for c in children(w) {
        let f = nth(c, t, n);
        if !f.is_null() {
            return f;
        }
    }
    null_mut()
}

/// The n-th widget of type t in w and below, w first, depth first (NULL
/// when there are fewer)
pub fn find(w: *mut GtkWidget, t: glib::ffi::GType, n: i32) -> *mut GtkWidget {
    let mut n = n;
    if w.is_null() {
        return null_mut();
    }
    nth(w, t, &mut n)
}

/// The tooltip of w
pub fn tooltip(w: *mut GtkWidget) -> Option<String> {
    // SAFETY: w is a live widget; the text is its own
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)).map(str::to_string) }
}

/// Emit a signal without arguments nor return value (`"clicked"`,
/// `"activate"`...)
pub fn emit(w: *mut GtkWidget, signal: &str) {
    let s = cstr(signal);
    // SAFETY: w is a live object having the signal
    unsafe { glib::gobject_ffi::g_signal_emit_by_name(w.cast(), s.as_ptr()) };
}

/// Take a reference (sinking a floating one): `g_object_ref_sink`
pub fn sink<T>(w: *mut T) -> *mut T {
    // SAFETY: w is a live GObject
    unsafe { glib::gobject_ffi::g_object_ref_sink(w.cast()).cast() }
}

/// `g_object_unref`
pub fn unref<T>(w: *mut T) {
    // SAFETY: w holds a reference the caller owns
    unsafe { glib::gobject_ffi::g_object_unref(w.cast()) };
}

/// w has the CSS class
pub fn has_class(w: *mut GtkWidget, class: &str) -> bool {
    let c = cstr(class);
    // SAFETY: a live widget, a C string
    unsafe { g::gtk_widget_has_css_class(w, c.as_ptr()) != 0 }
}
