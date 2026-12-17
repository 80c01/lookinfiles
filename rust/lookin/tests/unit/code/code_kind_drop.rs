//! code_kind_drop: the rows (every kind, then the kinds in tagbar order),
//! the mask of the row chosen, the remembered row (kept, and ignored past
//! the last row), the counts shown in the rows without moving the choice
//! or calling back, Alt+K / Alt+Shift+K stepping over the kinds without
//! matches, and the keys it leaves alone.

use crate::support::display::no_display;
use crate::support::{borrowed, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::code::code_kind_drop::*;
use std::ffi::{c_uint, c_void};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "code_kind_drop",
    display: true,
    cases: &[("rows", rows), ("counts", counts), ("keys", keys)],
    init: Some(init),
    ..Suite::BASE
};

// CodeSymbolKind (src/code/code_symbol.h)
const CODE_SYM_FUNCTION: usize = 0;
const CODE_SYM_METHOD: usize = 1;
const CODE_SYM_MACRO: usize = 2;
const CODE_SYM_FIELD: usize = 7;
const CODE_SYM_REFERENCE: usize = 11;
const CODE_SYM_N_KINDS: usize = CODE_SYM_REFERENCE + 1;
const CODE_SYM_KINDS_ALL: c_uint = 0;

const fn kind_bit(kind: usize) -> c_uint {
    1 << kind
}

fn init() {
    setenv("LANGUAGE", "C");
}

#[derive(Default)]
struct Calls {
    changed: i32,
}

unsafe extern "C" fn on_changed(data: *mut c_void) {
    // SAFETY: data is the case's Calls
    unsafe { (*(data as *mut Calls)).changed += 1 };
}

fn new(remembered: Option<&mut c_uint>, calls: Option<&mut Calls>) -> *mut CodeKindDrop {
    let r = remembered.map_or(null_mut(), |r| r as *mut c_uint);
    let (cb, data): (CodeKindDropChanged, *mut c_void) =
        calls.map_or((None, null_mut()), |c| (Some(on_changed), (c as *mut Calls).cast()));
    // SAFETY: remembered and calls outlive the widget (each case unrefs it first)
    unsafe { code_kind_drop_new(r, cb, data) }
}

fn widget(kd: *mut CodeKindDrop) -> *mut GtkWidget {
    // SAFETY: a live drop-down
    unsafe { code_kind_drop_widget(kd).cast() }
}

/// The widget, its floating reference sunk (drop it with unref())
fn sink(kd: *mut CodeKindDrop) -> *mut GtkWidget {
    // SAFETY: a new widget
    unsafe { glib::gobject_ffi::g_object_ref_sink(widget(kd).cast()).cast() }
}

fn unref(w: *mut GtkWidget) {
    // SAFETY: the reference sink() took; the drop-down goes with it
    unsafe { glib::gobject_ffi::g_object_unref(w.cast()) };
}

fn row_text(kd: *mut CodeKindDrop, row: u32) -> String {
    // SAFETY: the model is a GtkStringList
    unsafe {
        let m = g::gtk_drop_down_get_model(widget(kd).cast());
        borrowed(g::gtk_string_list_get_string(m.cast(), row)).unwrap().to_string()
    }
}

fn selected(kd: *mut CodeKindDrop) -> u32 {
    // SAFETY: a live drop-down
    unsafe { g::gtk_drop_down_get_selected(widget(kd).cast()) }
}

fn select(w: *mut GtkWidget, row: u32) {
    // SAFETY: w is the GtkDropDown
    unsafe { g::gtk_drop_down_set_selected(w.cast(), row) };
}

fn kinds(kd: *mut CodeKindDrop) -> c_uint {
    // SAFETY: a live drop-down
    unsafe { code_kind_drop_kinds(kd) }
}

fn key(kd: *mut CodeKindDrop, keyval: u32, state: gdk::GdkModifierType) -> bool {
    // SAFETY: a live drop-down
    unsafe { code_kind_drop_key(kd, keyval, state) != 0 }
}

fn set_counts(kd: *mut CodeKindDrop, counts: &[c_uint; CODE_SYM_N_KINDS]) {
    // SAFETY: CODE_SYM_N_KINDS counts
    unsafe { code_kind_drop_set_counts(kd, counts.as_ptr()) };
}

fn rows() {
    if no_display() {
        return;
    }
    let mut remembered: c_uint = 3;
    let mut calls = Calls::default();
    let r = &mut remembered as *mut c_uint;
    let kd = new(Some(&mut remembered), Some(&mut calls));
    let w = sink(kd);
    // SAFETY: w is the GtkDropDown; r is alive (remembered)
    unsafe {
        let m = g::gtk_drop_down_get_model(w.cast());
        assert_eq!(gtk4::gio::ffi::g_list_model_get_n_items(m), 13);
        assert_eq!(row_text(kd, 0), "All kinds");
        assert_eq!(row_text(kd, 1), "Functions");
        assert_eq!(row_text(kd, 12), "Bibliography");
        assert_eq!(borrowed(g::gtk_widget_get_tooltip_text(w)), Some("Kind of symbol (Alt+K / Alt+Shift+K)"));
        assert_eq!(g::gtk_widget_get_focus_on_click(w), 0);
        // Row 3: macros
        assert_eq!(selected(kd), 3);
        assert_eq!(kinds(kd), kind_bit(CODE_SYM_MACRO));
        select(w, 0);
        assert_eq!(kinds(kd), CODE_SYM_KINDS_ALL);
        assert_eq!(*r, 0);
        assert_eq!(calls.changed, 1);
        select(w, 12);
        assert_eq!(kinds(kd), kind_bit(CODE_SYM_REFERENCE));
        assert_eq!(*r, 12);
    }
    unref(w);

    // Past the last row: every kind; no remembered row, no callback
    remembered = 13;
    let kd = new(Some(&mut remembered), None);
    let w = sink(kd);
    assert_eq!(selected(kd), 0);
    unref(w);
    let kd = new(None, None);
    let w = sink(kd);
    select(w, 2);
    assert_eq!(kinds(kd), kind_bit(CODE_SYM_METHOD));
    unref(w);

    // SAFETY: a new label
    unsafe {
        let hint: *mut GtkWidget = glib::gobject_ffi::g_object_ref_sink(code_kind_drop_hint_new().cast()).cast();
        assert_eq!(borrowed(g::gtk_label_get_text(hint.cast())), Some("Alt+K / Alt+Shift+K: next / previous kind"));
        assert!(g::gtk_widget_has_css_class(hint, c"dim-label".as_ptr()) != 0);
        assert_eq!(g::gtk_label_get_xalign(hint.cast()), 1.0f32);
        unref(hint);
    }
}

fn counts() {
    if no_display() {
        return;
    }
    let mut remembered: c_uint = 2;
    let mut calls = Calls::default();
    let (r, c) = (&mut remembered as *mut c_uint, &mut calls as *mut Calls);
    let kd = new(Some(&mut remembered), Some(&mut calls));
    let w = sink(kd);
    let mut counts = [0; CODE_SYM_N_KINDS];
    counts[CODE_SYM_FUNCTION] = 12;
    counts[CODE_SYM_MACRO] = 3;
    counts[CODE_SYM_FIELD] = 1;
    set_counts(kd, &counts);
    assert_eq!(row_text(kd, 0), "All kinds (16)");
    assert_eq!(row_text(kd, 1), "Functions (12)");
    assert_eq!(row_text(kd, 2), "Methods (0)");
    assert_eq!(row_text(kd, 8), "Fields (1)");
    // The choice kept, nobody told
    assert_eq!(selected(kd), 2);
    // SAFETY: remembered and calls are alive
    unsafe {
        assert_eq!(*r, 2);
        assert_eq!((*c).changed, 0);
    }
    unref(w);
}

fn keys() {
    if no_display() {
        return;
    }
    use gdk::{GDK_ALT_MASK as ALT, GDK_CONTROL_MASK as CONTROL, GDK_SHIFT_MASK as SHIFT};
    use gtk4::gdk::ffi::{GDK_KEY_j, GDK_KEY_k, GDK_KEY_K};
    let (k, big_k, j) = (GDK_KEY_k as u32, GDK_KEY_K as u32, GDK_KEY_j as u32);
    let mut remembered: c_uint = 0;
    let mut calls = Calls::default();
    let (r, c) = (&mut remembered as *mut c_uint, &mut calls as *mut Calls);
    let kd = new(Some(&mut remembered), Some(&mut calls));
    let w = sink(kd);
    // Before any count, every row is a stop
    assert!(key(kd, k, ALT));
    assert_eq!(selected(kd), 1);
    assert!(key(kd, big_k, ALT | SHIFT));
    assert_eq!(selected(kd), 0);
    assert!(key(kd, big_k, ALT | SHIFT));
    assert_eq!(selected(kd), 12);
    // SAFETY: calls is alive
    assert_eq!(unsafe { (*c).changed }, 3);
    // Counted: past the kinds without matches
    let mut counts = [0; CODE_SYM_N_KINDS];
    counts[CODE_SYM_MACRO] = 2;
    counts[CODE_SYM_FIELD] = 5;
    set_counts(kd, &counts);
    assert!(key(kd, k, ALT));
    assert_eq!(selected(kd), 0);
    assert!(key(kd, k, ALT));
    assert_eq!(selected(kd), 3);
    assert!(key(kd, k, ALT));
    assert_eq!(selected(kd), 8);
    assert!(key(kd, k, ALT));
    assert_eq!(selected(kd), 0);
    assert!(key(kd, big_k, ALT | SHIFT));
    assert_eq!(selected(kd), 8);
    // SAFETY: remembered is alive
    assert_eq!(unsafe { *r }, 8);
    // Not ours: without Alt, with Control, another letter
    assert!(!key(kd, k, 0));
    assert!(!key(kd, k, ALT | CONTROL));
    assert!(!key(kd, j, ALT));
    assert_eq!(selected(kd), 8);
    unref(w);
}
