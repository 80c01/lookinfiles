//! Kind drop-down of the symbol pickers (src/code/code_kind_drop.h,
//! docs/code-nav.md): every kind, or one kind (functions, macros,
//! types...), each row with how many symbols of it match; Alt+K /
//! Alt+Shift+K step through the kinds that have some.
//!
//! Written on the C API of GTK, as the C was.

use crate::code::code_outline_tree::code_outline_group_label;
use crate::gettext::{ctr_static, tr_static};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_uint, c_ulong, c_void};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

// CodeSymbolKind (code_symbol.h)
const SYM_FUNCTION: usize = 0;
const SYM_METHOD: usize = 1;
const SYM_MACRO: usize = 2;
const SYM_TYPE: usize = 3;
const SYM_CLASS: usize = 4;
const SYM_VARIABLE: usize = 5;
const SYM_CONSTANT: usize = 6;
const SYM_FIELD: usize = 7;
const SYM_MODULE: usize = 8;
const SYM_TARGET: usize = 9;
const SYM_LABEL: usize = 10;
const SYM_REFERENCE: usize = 11;
/// CODE_SYM_N_KINDS
const N_KINDS: usize = SYM_REFERENCE + 1;
/// CODE_SYM_KINDS_ALL
const KINDS_ALL: c_uint = 0;

/// Kinds offered, in the order of the tagbar groups; row 0 is every kind
const KIND_CHOICES: [usize; 12] = [SYM_FUNCTION, SYM_METHOD, SYM_MACRO, SYM_TYPE, SYM_CLASS, SYM_VARIABLE, SYM_CONSTANT,
                                   SYM_FIELD, SYM_MODULE, SYM_TARGET, SYM_LABEL, SYM_REFERENCE];
const N_ROWS: c_uint = KIND_CHOICES.len() as c_uint + 1;

/// Called when the kind chosen changes (by the user or code_kind_drop_key())
pub type CodeKindDropChanged = Option<unsafe extern "C" fn(data: *mut c_void)>;

/// CodeKindDrop (opaque in C)
pub struct CodeKindDrop {
    drop: *mut Widget,
    rows: *mut gtk::GtkStringList,
    counts: [c_uint; N_KINDS], // matches of each kind, last shown
    counted: bool,             // counts known
    remembered: *mut c_uint,
    changed: CodeKindDropChanged,
    data: *mut c_void,
    handler: c_ulong,
}

/// Label of a row: the kind, and how many symbols of it match once known
unsafe fn row_label(kd: &CodeKindDrop, row: c_uint) -> *mut c_char {
    let name = if row == 0 { tr_static("All kinds") } else { code_outline_group_label(KIND_CHOICES[row as usize - 1] as i32) };
    if !kd.counted {
        return glib::g_strdup(name);
    }
    let n: c_uint = if row == 0 {
        kd.counts.iter().fold(0u32, |a, &c| a.wrapping_add(c))
    } else {
        kd.counts[KIND_CHOICES[row as usize - 1]]
    };
    // TRANSLATORS: a kind of symbol and how many match, "Functions (12)"
    glib::g_strdup_printf(ctr_static("symbol kind count", "%1$s (%2$u)"), name, n)
}

unsafe extern "C" fn on_selected(_drop: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    let kd = &mut *(data as *mut CodeKindDrop);
    if !kd.remembered.is_null() {
        *kd.remembered = gtk::gtk_drop_down_get_selected(kd.drop.cast());
    }
    if let Some(changed) = kd.changed {
        changed(kd.data);
    }
}

unsafe extern "C" fn kind_drop_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut CodeKindDrop));
}

/// A new drop-down on the row *remembered (kept there for the next picker,
/// may be NULL); it lives as long as its widget
///
/// # Safety
/// `remembered` is NULL or outlives the widget; `changed` takes `data`.
#[no_mangle]
pub unsafe extern "C" fn code_kind_drop_new(remembered: *mut c_uint, changed: CodeKindDropChanged, data: *mut c_void)
                                            -> *mut CodeKindDrop {
    let kd = Box::into_raw(Box::new(CodeKindDrop { drop: null_mut(),
                                                   rows: null_mut(),
                                                   counts: [0; N_KINDS],
                                                   counted: false,
                                                   remembered,
                                                   changed,
                                                   data,
                                                   handler: 0 }));
    let k = &mut *kd;
    k.rows = gtk::gtk_string_list_new(std::ptr::null());
    for i in 0..N_ROWS {
        let label = row_label(k, i);
        gtk::gtk_string_list_append(k.rows, label);
        glib::g_free(label.cast());
    }
    // The drop-down takes the list
    k.drop = gtk::gtk_drop_down_new(k.rows.cast(), null_mut());
    let row = if !remembered.is_null() && *remembered < N_ROWS { *remembered } else { 0 };
    gtk::gtk_drop_down_set_selected(k.drop.cast(), row);
    gtk::gtk_widget_set_tooltip_text(k.drop, tr_static("Kind of symbol (Alt+K / Alt+Shift+K)"));
    gtk::gtk_widget_set_focus_on_click(k.drop, FALSE);
    let handler = std::mem::transmute::<unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void),
                                        unsafe extern "C" fn()>(on_selected);
    k.handler = gobject::g_signal_connect_data(k.drop.cast(), c"notify::selected".as_ptr(), Some(handler), kd.cast(),
                                               None, 0);
    gobject::g_object_set_data_full(k.drop.cast(), c"code-kind-drop".as_ptr(), kd.cast(), Some(kind_drop_free));
    kd
}

/// # Safety
/// `kd` is a CodeKindDrop.
#[no_mangle]
pub unsafe extern "C" fn code_kind_drop_widget(kd: *mut CodeKindDrop) -> *mut Widget {
    (*kd).drop
}

/// A dim label naming the keys, for the foot of the dialog
///
/// # Safety
/// GTK is initialised.
#[no_mangle]
pub unsafe extern "C" fn code_kind_drop_hint_new() -> *mut Widget {
    let hint = gtk::gtk_label_new(tr_static("Alt+K / Alt+Shift+K: next / previous kind"));
    gtk::gtk_widget_add_css_class(hint, c"dim-label".as_ptr());
    gtk::gtk_label_set_xalign(hint.cast(), 1.0);
    hint
}

/// Mask of the kinds chosen (CODE_SYM_KINDS_ALL for every kind)
///
/// # Safety
/// `kd` is a CodeKindDrop.
#[no_mangle]
pub unsafe extern "C" fn code_kind_drop_kinds(kd: *mut CodeKindDrop) -> c_uint {
    let row = gtk::gtk_drop_down_get_selected((*kd).drop.cast());
    if row == 0 || row >= N_ROWS {
        return KINDS_ALL;
    }
    1u32 << KIND_CHOICES[row as usize - 1]
}

/// Shows counts (CODE_SYM_N_KINDS entries) in the rows, the row chosen kept
///
/// # Safety
/// `kd` is a CodeKindDrop, `counts` holds CODE_SYM_N_KINDS values.
#[no_mangle]
pub unsafe extern "C" fn code_kind_drop_set_counts(kd: *mut CodeKindDrop, counts: *const c_uint) {
    let k = &mut *kd;
    k.counts.copy_from_slice(std::slice::from_raw_parts(counts, N_KINDS));
    k.counted = true;
    let owned: Vec<*mut c_char> = (0..N_ROWS).map(|i| row_label(k, i)).collect();
    let mut labels: Vec<*const c_char> = owned.iter().map(|&p| p as *const c_char).collect();
    labels.push(std::ptr::null());
    let sel = gtk::gtk_drop_down_get_selected(k.drop.cast());
    gobject::g_signal_handler_block(k.drop.cast(), k.handler);
    gtk::gtk_string_list_splice(k.rows, 0, N_ROWS, labels.as_ptr());
    gtk::gtk_drop_down_set_selected(k.drop.cast(), sel);
    gobject::g_signal_handler_unblock(k.drop.cast(), k.handler);
    for p in owned {
        glib::g_free(p.cast());
    }
}

/// Alt+K / Alt+Shift+K: TRUE when the key was taken
///
/// # Safety
/// `kd` is a CodeKindDrop.
#[no_mangle]
pub unsafe extern "C" fn code_kind_drop_key(kd: *mut CodeKindDrop, keyval: c_uint, state: gdk::GdkModifierType)
                                            -> Gboolean {
    if (state & (gdk::GDK_ALT_MASK | gdk::GDK_CONTROL_MASK)) != gdk::GDK_ALT_MASK
       || (keyval != gdk::GDK_KEY_k as c_uint && keyval != gdk::GDK_KEY_K as c_uint)
    {
        return FALSE;
    }
    let k = &*kd;
    // Next / previous row, past the kinds no symbol matches (every kind,
    // row 0, is always a stop)
    let step = if (state & gdk::GDK_SHIFT_MASK) != 0 { N_ROWS - 1 } else { 1 };
    let mut row = gtk::gtk_drop_down_get_selected(k.drop.cast());
    if row >= N_ROWS {
        row = 0;
    }
    for _ in 0..N_ROWS {
        row = (row + step) % N_ROWS;
        if row == 0 || !k.counted || k.counts[KIND_CHOICES[row as usize - 1]] > 0 {
            break;
        }
    }
    gtk::gtk_drop_down_set_selected(k.drop.cast(), row);
    TRUE
}
