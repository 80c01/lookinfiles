//! The application's slots and widgets for the suites that hold raw
//! pointers.

use gtk4::ffi::GtkWidget;
use gtk4::glib::object::ObjectType;
use gtk4::glib::translate::{from_glib_borrow, from_glib_full, from_glib_none, Borrowed, FromGlibPtrBorrow, FromGlibPtrFull, FromGlibPtrNone, IntoGlibPtr};
use gtk4::prelude::*;
use lookin::core::app_slots::{Held, Slot};

/// Set a slot from a raw pointer
pub trait SetPtr<P> {
    /// Point at the object of p (NULL: unset): a Slot takes no reference (a
    /// floating object stays floating), a Held a new one
    ///
    /// # Safety
    /// p is NULL or a live object of the slot's type
    unsafe fn set_ptr(&self, p: *mut P);
}

impl<T: ObjectType + FromGlibPtrBorrow<*mut <T as ObjectType>::GlibType>> SetPtr<<T as ObjectType>::GlibType> for Slot<T> {
    unsafe fn set_ptr(&self, p: *mut <T as ObjectType>::GlibType) {
        if p.is_null() {
            self.clear();
        } else {
            let obj: Borrowed<T> = from_glib_borrow(p);
            self.set(Some(&*obj));
        }
    }
}

impl<T: ObjectType + FromGlibPtrNone<*mut <T as ObjectType>::GlibType>> SetPtr<<T as ObjectType>::GlibType> for Held<T> {
    unsafe fn set_ptr(&self, p: *mut <T as ObjectType>::GlibType) {
        self.set((!p.is_null()).then(|| from_glib_none(p)));
    }
}

/// A Held given or giving up its reference as a raw pointer
pub trait MovePtr<P> {
    /// Hold the reference of p (NULL: unset)
    ///
    /// # Safety
    /// p is NULL or a live object of the slot's type, whose reference the
    /// caller owns
    unsafe fn set_ptr_full(&self, p: *mut P);
    /// Give up the object held with its reference (NULL: none)
    fn take_ptr(&self) -> *mut P;
}

impl<T> MovePtr<<T as ObjectType>::GlibType> for Held<T>
where T: ObjectType + FromGlibPtrFull<*mut <T as ObjectType>::GlibType> + IntoGlibPtr<*mut <T as ObjectType>::GlibType> {
    unsafe fn set_ptr_full(&self, p: *mut <T as ObjectType>::GlibType) {
        self.set((!p.is_null()).then(|| from_glib_full(p)));
    }
    fn take_ptr(&self) -> *mut <T as ObjectType>::GlibType {
        self.take().map_or(std::ptr::null_mut(), |o| o.into_glib_ptr())
    }
}

/// The widget as a floating reference, as gtk_*_new() returns it (the Rust
/// value's reference becomes the floating one)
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

/// A widget borrowed for the call: no reference taken
///
/// # Safety
/// `ptr` is a GtkWidget, not NULL, alive while the value is used.
pub unsafe fn borrow_c(ptr: *mut GtkWidget) -> Borrowed<gtk4::Widget> {
    from_glib_borrow(ptr)
}

/// A widget (NULL: None), referenced without sinking it: from_glib_none()
/// would sink a floating one and the drop free it
///
/// # Safety
/// `w` is NULL or a live widget of type T.
pub unsafe fn app_widget<T>(w: *mut GtkWidget) -> Option<T>
where T: ObjectType + FromGlibPtrBorrow<*mut <T as ObjectType>::GlibType> {
    (!w.is_null()).then(|| from_glib_borrow::<_, T>(w.cast::<<T as ObjectType>::GlibType>()).clone())
}
