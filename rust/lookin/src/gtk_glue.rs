//! The seams between the gtk4-rs code of the ported widget modules and the
//! C modules that call them (stage 3, docs/rust-port-status.md):
//!
//! - a widget made for C is handed over as C's `gtk_*_new()` does, a
//!   floating reference: the C container that takes it sinks it;
//! - a new widget from a C constructor (floating) is taken with
//!   `take_c()`, which sinks it: the Rust value holds that reference;
//! - a widget C passes in (owned by C, maybe still floating) is borrowed
//!   with `borrow_c()`, which takes no reference: sinking a floating one
//!   and dropping that reference would destroy it;
//! - GTK is initialized by C (gtk_init() in main.c, the tests): gtk4-rs
//!   checks its own flag, set by `adopt()` at the entry of each function
//!   that makes widgets;
//! - object data read by C (`g_object_get_data()`) is set with the raw
//!   GObject calls, not with gtk4-rs `set_data()`, which stores a Box of
//!   its own under the key.

use gtk4::glib::translate::{from_glib_borrow, from_glib_full, from_glib_none, Borrowed, IntoGlibPtr, ToGlibPtr};
use crate::core::app_slots::PageList;
use gtk4::prelude::*;
use std::ffi::{c_void, CStr};

pub use gtk4::ffi::GtkWidget;

/// Tell gtk4-rs that GTK is initialized (by C, on this thread, the main
/// one): call it at the entry of each exported function that makes or
/// changes widgets. Nothing when GTK is not initialized yet (gtk4-rs then
/// panics as it would on its own).
pub fn adopt() {
    if !gtk4::is_initialized_main_thread() {
        // SAFETY: GTK was initialized by C on this thread (checked), the
        // only one making widgets
        unsafe {
            if gtk4::ffi::gtk_is_initialized() != 0 {
                gtk4::set_initialized();
            }
        }
    }
}

/// The widget handed to C as a floating reference, as gtk_*_new() returns
/// it (the Rust value's reference becomes the floating one)
pub fn to_c<W: IsA<gtk4::Widget>>(widget: W) -> *mut GtkWidget {
    let ptr: *mut GtkWidget = widget.upcast::<gtk4::Widget>().into_glib_ptr();
    // SAFETY: ptr holds the one reference the Rust value had
    unsafe { gtk4::glib::gobject_ffi::g_object_force_floating(ptr.cast()) };
    ptr
}

/// A new widget of a C constructor (floating): sunk, held by the value
///
/// # Safety
/// `ptr` is a GtkWidget, not NULL.
pub unsafe fn take_c(ptr: *mut GtkWidget) -> gtk4::Widget {
    from_glib_none(ptr)
}

/// A widget C passes in, borrowed for the call: no reference taken
///
/// # Safety
/// `ptr` is a GtkWidget, not NULL, alive while the value is used.
pub unsafe fn borrow_c(ptr: *mut GtkWidget) -> Borrowed<gtk4::Widget> {
    from_glib_borrow(ptr)
}

/// g_object_set_data(): a raw pointer C reads with g_object_get_data()
pub fn set_data_ptr<O: IsA<gtk4::glib::Object>>(object: &O, key: &CStr, data: *mut c_void) {
    // SAFETY: a live object, a C string key
    unsafe { gtk4::glib::gobject_ffi::g_object_set_data(object.as_ref().to_glib_none().0, key.as_ptr(), data) }
}

/// g_object_set_data_full(): the same, freed by destroy with the object
pub fn set_data_full<O: IsA<gtk4::glib::Object>>(
    object: &O,
    key: &CStr,
    data: *mut c_void,
    destroy: Option<unsafe extern "C" fn(*mut c_void)>,
) {
    // SAFETY: a live object, a C string key; destroy takes data
    unsafe { gtk4::glib::gobject_ffi::g_object_set_data_full(object.as_ref().to_glib_none().0, key.as_ptr(), data, destroy) }
}

/// Disconnect the handlers of object whose data is data: those GTK connects
/// for a widget on the object it shows (a text view on its buffer)
pub fn disconnect_handlers_of(object: &impl IsA<gtk4::glib::Object>, data: &impl IsA<gtk4::glib::Object>) {
    use gtk4::glib::gobject_ffi as gobject;
    let data: *mut gobject::GObject = data.as_ref().to_glib_none().0;
    // SAFETY: a live object; data is only compared with the handlers' own
    unsafe {
        gobject::g_signal_handlers_disconnect_matched(object.as_ref().to_glib_none().0, gobject::G_SIGNAL_MATCH_DATA, 0, 0,
                                                      std::ptr::null_mut(), std::ptr::null_mut(), data.cast());
    }
}

/// g_object_get_data()
pub fn get_data_ptr<O: IsA<gtk4::glib::Object>>(object: &O, key: &CStr) -> *mut c_void {
    // SAFETY: a live object, a C string key
    unsafe { gtk4::glib::gobject_ffi::g_object_get_data(object.as_ref().to_glib_none().0, key.as_ptr()) }
}

/// The share of a split's first child kept on a GtkPaned under
/// "term-paned-frac" (a g_malloc'ed double, as the panels, the terminal and
/// editor layouts and the workspaces read and write it)
pub fn paned_frac_data<O: IsA<gtk4::glib::Object>>(paned: &O) -> Option<f64> {
    let p = get_data_ptr(paned, c"term-paned-frac") as *const f64;
    // SAFETY: NULL or the double of set_paned_frac_data() (or of a module
    // writing the same block)
    unsafe { p.as_ref().copied() }
}

/// Keep frac on paned for paned_frac_data()
pub fn set_paned_frac_data<O: IsA<gtk4::glib::Object>>(paned: &O, frac: f64) {
    // SAFETY: a new block of a double, freed by g_free() with the object
    let data = unsafe {
        let p: *mut f64 = gtk4::glib::ffi::g_malloc(std::mem::size_of::<f64>()).cast();
        *p = frac;
        p
    };
    set_data_full(paned, c"term-paned-frac", data.cast(), Some(gtk4::glib::ffi::g_free));
}

/// Disconnect a handler that may be gone already (its object disposed)
pub fn disconnect_if_connected<O: IsA<gtk4::glib::Object>>(object: &O, handler: gtk4::glib::SignalHandlerId) {
    let object: &gtk4::glib::Object = object.as_ref();
    // SAFETY: a live object; the id is only looked up
    let connected = unsafe {
        gtk4::glib::gobject_ffi::g_signal_handler_is_connected(object.to_glib_none().0, handler.as_raw()) != 0
    };
    if connected {
        object.disconnect(handler);
    }
}

/// pango_cairo_show_layout(): the layout drawn at the current point
pub fn pango_cairo_show_layout(cr: &gtk4::cairo::Context, layout: &gtk4::pango::Layout) {
    extern "C" {
        // (untyped, as the other modules declare it)
        fn pango_cairo_show_layout(cr: *mut c_void, layout: *mut c_void);
    }
    let layout: *mut gtk4::pango::ffi::PangoLayout = layout.to_glib_none().0;
    // SAFETY: a live cairo context and layout
    unsafe { pango_cairo_show_layout(cr.to_raw_none().cast(), layout.cast()) }
}

/// A new Pango context of the default PangoCairo font map
pub fn pango_cairo_context() -> gtk4::pango::Context {
    extern "C" {
        // (untyped, as the other modules declare it)
        fn pango_cairo_font_map_get_default() -> *mut c_void;
    }
    // SAFETY: the default font map, owned by Pango; the context is new
    unsafe { from_glib_full(gtk4::pango::ffi::pango_font_map_create_context(pango_cairo_font_map_get_default().cast())) }
}

/// The key of Rust data of type T: never read back as another type
fn typed_key<T: 'static>(key: &str) -> String {
    format!("{key}:{:?}", std::any::TypeId::of::<T>())
}

/// Rust data shared with the object (dropped with it or when replaced)
pub fn set_rust_data<O: IsA<gtk4::glib::Object>, T: 'static>(object: &O, key: &str, value: std::rc::Rc<T>) {
    let key = typed_key::<T>(key);
    // SAFETY: the key names T: rust_data() reads it back as an Rc<T> only
    unsafe { object.as_ref().set_data(&key, value) }
}

/// The Rust data of set_rust_data(), or None
pub fn rust_data<O: IsA<gtk4::glib::Object>, T: 'static>(object: &O, key: &str) -> Option<std::rc::Rc<T>> {
    let key = typed_key::<T>(key);
    // SAFETY: data under this key is an Rc<T> (set_rust_data()), alive
    // while the object holds it: cloned before anything can replace it
    unsafe { object.as_ref().data::<std::rc::Rc<T>>(&key).map(|p| p.as_ref().clone()) }
}

/// Drop the Rust data of set_rust_data() now (nothing when absent)
pub fn clear_rust_data<O: IsA<gtk4::glib::Object>, T: 'static>(object: &O, key: &str) {
    let key = typed_key::<T>(key);
    // SAFETY: data under this key is an Rc<T> (set_rust_data())
    drop(unsafe { object.as_ref().steal_data::<std::rc::Rc<T>>(&key) });
}

/// Take the Rust data of set_rust_data() out of the object (None when absent)
pub fn take_rust_data<O: IsA<gtk4::glib::Object>, T: 'static>(object: &O, key: &str) -> Option<std::rc::Rc<T>> {
    let key = typed_key::<T>(key);
    // SAFETY: data under this key is an Rc<T> (set_rust_data())
    unsafe { object.as_ref().steal_data::<std::rc::Rc<T>>(&key) }
}

// The page lists of AppData and its workspaces (video, Canvas and notebook
// pages): a "held" list keeps a reference on each widget, the others do not.

/// The widgets of a page list alive, in order, each with a reference of its
/// own
pub fn widget_array(a: &PageList<gtk4::Widget>) -> Vec<gtk4::Widget> {
    a.snapshot()
}

/// The widgets of a GPtrArray of live widget pointers (NULL: none), in
/// order, each with a reference of its own (taken without sinking)
pub fn widget_array_raw(a: *mut gtk4::glib::ffi::GPtrArray) -> Vec<gtk4::Widget> {
    // SAFETY: NULL or a GPtrArray of live widgets used on the GTK thread
    unsafe {
        crate::glib::ptr_array_items::<GtkWidget>(a.cast_const().cast())
            .iter()
            .filter(|w| !w.is_null())
            .map(|&w| from_glib_borrow::<_, gtk4::Widget>(w).clone())
            .collect()
    }
}

/// Add w at the end of the list, not held
pub fn widget_array_add(list: &PageList<gtk4::Widget>, w: &impl IsA<gtk4::Widget>) {
    list.push_weak(w.upcast_ref::<gtk4::Widget>());
}

/// Insert w at index of the list, with a reference of the list's
pub fn widget_array_insert_held(list: &PageList<gtk4::Widget>, index: usize, w: &gtk4::Widget) {
    list.insert_held(index, w);
}

/// Take w out of the list (its first occurrence)
pub fn widget_array_remove(list: &PageList<gtk4::Widget>, w: &impl IsA<gtk4::Widget>) {
    list.remove(w.upcast_ref::<gtk4::Widget>());
}

/// Empty the list (its references dropped)
pub fn widget_array_free(list: &PageList<gtk4::Widget>) {
    list.clear();
}

/// An object of AppData (NULL: None), referenced without sinking it
pub fn app_object<T: gtk4::glib::object::ObjectType>(p: *mut T::GlibType) -> Option<T>
where T: gtk4::glib::translate::FromGlibPtrBorrow<*mut T::GlibType> {
    // SAFETY: NULL or a live object of type T (the caller's contract)
    unsafe { (!p.is_null()).then(|| from_glib_borrow::<_, T>(p).clone()) }
}

/// A widget of AppData (NULL: None), referenced without sinking it: a page
/// not added yet is floating, from_glib_none() would sink it and the drop
/// free it
pub fn app_widget<T: gtk4::glib::object::ObjectType>(w: *mut GtkWidget) -> Option<T>
where T: gtk4::glib::translate::FromGlibPtrBorrow<*mut T::GlibType> {
    app_object::<T>(w.cast())
}

/// What connect_edited_after() runs: the buffer, the place of the edit
type EditedFn = std::rc::Rc<dyn Fn(&gtk4::TextBuffer, &mut gtk4::TextIter)>;

/// Run f after each insertion in buffer and each deletion, until owner goes
/// away. f gets the place of the edit, the iterator of whoever edits: when f
/// edits the buffer itself, it sets it to a valid iterator of buffer
pub fn connect_edited_after(buffer: &gtk4::TextBuffer, owner: &impl IsA<gtk4::glib::Object>,
                            f: impl Fn(&gtk4::TextBuffer, &mut gtk4::TextIter) + 'static) {
    use gtk4::ffi::{GtkTextBuffer, GtkTextIter};
    use gtk4::glib::gobject_ffi::{g_signal_connect_data, GClosure, G_CONNECT_AFTER};
    use gtk4::glib::translate::from_glib;
    use std::ffi::{c_char, c_int};

    unsafe extern "C" fn inserted(b: *mut GtkTextBuffer, at: *mut GtkTextIter, _text: *const c_char, _len: c_int,
                                  f: *mut EditedFn) {
        // SAFETY: the signal's arguments, alive during its emission
        unsafe { (*f)(&from_glib_borrow(b), gtk4::TextIter::from_glib_ptr_borrow_mut(at)) }
    }
    unsafe extern "C" fn deleted(b: *mut GtkTextBuffer, start: *mut GtkTextIter, end: *mut GtkTextIter, f: *mut EditedFn) {
        // SAFETY: as in inserted(); both ends of a range deleted are one place
        unsafe {
            (*f)(&from_glib_borrow(b), gtk4::TextIter::from_glib_ptr_borrow_mut(start));
            *end = *start;
        }
    }
    unsafe extern "C" fn free(f: *mut c_void, _closure: *mut GClosure) {
        // SAFETY: the box given with the handler, freed once
        drop(unsafe { Box::from_raw(f.cast::<EditedFn>()) });
    }

    let f: EditedFn = std::rc::Rc::new(f);
    let handlers = [(c"insert-text", inserted as *const ()), (c"delete-range", deleted as *const ())];
    let ids = handlers.map(|(signal, handler)| {
        let data = Box::into_raw(Box::new(f.clone()));
        // SAFETY: a handler of the signal's signature, its data freed with it
        unsafe {
            let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
            from_glib::<_, gtk4::glib::SignalHandlerId>(g_signal_connect_data(
                gtk4::glib::object::ObjectType::as_ptr(buffer).cast(), signal.as_ptr(), Some(handler), data.cast(), Some(free),
                G_CONNECT_AFTER))
        }
    });
    let buffer = buffer.downgrade();
    owner.as_ref().add_weak_ref_notify_local(move || {
        if let Some(b) = buffer.upgrade() {
            for id in ids {
                b.disconnect(id);
            }
        }
    });
}
