//! The typed fields of the application's data (AppData, VirtualLayout,
//! EditorTab), shared by the whole program on the GTK thread (docs/rust.md):
//! - `Slot<T>`: a weak reference to a GObject (a field cleared on close);
//! - `Held<T>`: a value owned (parked pages, GObjects of hot paths);
//! - `Bytes`: a string that may be NULL, "" or not UTF-8 (a path);
//! - `PageList<T>`: a list of widgets, each held or weak;
//! - `Ext`: the state of a module, one value of each type, made on demand.
//!
//! No accessor returns a `Ref` or a `RefMut`: getters return clones, lists
//! snapshots, and a borrow never outlives the call. Nothing of a caller (a
//! `Default`, a `Drop`, a closure of `with`) runs while a borrow is held,
//! but for the closures of `Bytes::with` and `Ext::with` / `with_mut`,
//! which must not touch the same slot.

#![forbid(unsafe_code)]

use gtk4::glib::object::ObjectType;
use gtk4::glib::prelude::*;
use gtk4::glib::WeakRef;
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// A weak reference to a GObject: None once the object is gone
pub struct Slot<T: ObjectType>(RefCell<Option<WeakRef<T>>>);

impl<T: ObjectType> Default for Slot<T> {
    fn default() -> Self {
        Slot(RefCell::new(None))
    }
}

impl<T: ObjectType> Slot<T> {
    /// The object, a new strong reference (None: unset or gone)
    pub fn get(&self) -> Option<T> {
        let weak = self.0.borrow().clone();
        weak.and_then(|w| w.upgrade())
    }

    /// Point at obj (None: unset), not keeping it alive
    pub fn set(&self, obj: Option<&T>) {
        let weak = obj.map(|o| o.downgrade());
        drop(self.0.replace(weak));
    }

    /// Unset
    pub fn clear(&self) {
        self.set(None);
    }

    /// Set and its object still alive
    pub fn is_set(&self) -> bool {
        self.get().is_some()
    }

    /// The object as a widget
    pub fn widget(&self) -> Option<gtk4::Widget>
    where
        T: IsA<gtk4::Widget>,
    {
        self.get().map(|w| w.upcast())
    }

    /// Whether the slot points at obj
    pub fn is(&self, obj: &impl ObjectType) -> bool {
        self.get().is_some_and(|o| o.as_object_ref() == obj.as_object_ref())
    }

    /// The object's raw pointer (NULL: unset or gone), for the bodies still
    /// on the C API; alive as long as its owner keeps it
    pub fn ptr(&self) -> *mut T::GlibType {
        self.get().map_or(std::ptr::null_mut(), |o| o.as_ptr())
    }
}

/// A value owned by the slot (None: unset)
pub struct Held<T>(RefCell<Option<T>>);

impl<T> Default for Held<T> {
    fn default() -> Self {
        Held(RefCell::new(None))
    }
}

impl<T> Held<T> {
    /// Exchange the contents with other's (not self)
    pub fn swap(&self, other: &Self) {
        self.0.swap(&other.0);
    }

    /// Hold value (None: unset); the value held before is dropped after
    /// the borrow ends
    pub fn set(&self, value: Option<T>) {
        drop(self.replace(value));
    }

    /// Hold value, giving back the one held before
    pub fn replace(&self, value: Option<T>) -> Option<T> {
        self.0.replace(value)
    }

    /// Give up the value held
    pub fn take(&self) -> Option<T> {
        self.0.take()
    }

    /// Unset (the value dropped after the borrow ends)
    pub fn clear(&self) {
        drop(self.take());
    }

    /// A value is held
    pub fn is_set(&self) -> bool {
        self.0.borrow().is_some()
    }
}

impl<T: Clone> Held<T> {
    /// A clone of the value held (a new reference for a GObject)
    pub fn get(&self) -> Option<T> {
        self.0.borrow().clone()
    }
}

impl<T: ObjectType> Held<T> {
    /// The raw pointer of the object held (NULL: none), for the bodies
    /// still on the C API
    pub fn ptr(&self) -> *mut T::GlibType {
        self.0.borrow().as_ref().map_or(std::ptr::null_mut(), |o| o.as_ptr())
    }
}

/// A string of bytes that may be unset (NULL), empty or not UTF-8
#[derive(Default)]
pub struct Bytes(RefCell<Option<Vec<u8>>>);

impl Bytes {
    /// Exchange the contents with other's (not self)
    pub fn swap(&self, other: &Self) {
        self.0.swap(&other.0);
    }

    /// A copy of the bytes (None: unset)
    pub fn get(&self) -> Option<Vec<u8>> {
        self.0.borrow().clone()
    }

    /// Set to a copy of value (None: unset)
    pub fn set(&self, value: Option<&[u8]>) {
        drop(self.0.replace(value.map(<[u8]>::to_vec)));
    }

    /// Give up the bytes (a one-shot payload)
    pub fn take(&self) -> Option<Vec<u8>> {
        self.0.take()
    }

    /// Unset
    pub fn clear(&self) {
        drop(self.take());
    }

    /// Set (even empty)
    pub fn is_set(&self) -> bool {
        self.0.borrow().is_some()
    }

    /// The bytes as a C string, cut at a NUL byte (None: unset), for the
    /// bodies that still take a `*const c_char`
    pub fn cstring(&self) -> Option<std::ffi::CString> {
        self.with(|b| {
            b.map(|b| {
                let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
                std::ffi::CString::new(&b[..end]).unwrap_or_default()
            })
        })
    }

    /// f on the bytes (None: unset), without a copy; f must not touch this
    /// slot
    pub fn with<R>(&self, f: impl FnOnce(Option<&[u8]>) -> R) -> R {
        f(self.0.borrow().as_deref())
    }
}

/// A page of a PageList: kept alive by the list or not
enum Page<T: ObjectType> {
    Held(T),
    Weak(WeakRef<T>),
}

impl<T: ObjectType> Page<T> {
    fn get(&self) -> Option<T> {
        match self {
            Page::Held(o) => Some(o.clone()),
            Page::Weak(w) => w.upgrade(),
        }
    }
}

/// A list of widgets (pages of a notebook), each held or weak, in order
pub struct PageList<T: ObjectType>(RefCell<Vec<Page<T>>>);

impl<T: ObjectType> Default for PageList<T> {
    fn default() -> Self {
        PageList(RefCell::new(Vec::new()))
    }
}

impl<T: ObjectType> PageList<T> {
    /// Exchange the contents with other's (not self)
    pub fn swap(&self, other: &Self) {
        self.0.swap(&other.0);
    }

    /// Append obj, kept alive by the list
    pub fn push_held(&self, obj: &T) {
        self.0.borrow_mut().push(Page::Held(obj.clone()));
    }

    /// Insert obj at index (the end when past it), kept alive by the list
    pub fn insert_held(&self, index: usize, obj: &T) {
        let mut v = self.0.borrow_mut();
        let at = index.min(v.len());
        v.insert(at, Page::Held(obj.clone()));
    }

    /// Append obj, not kept alive
    pub fn push_weak(&self, obj: &T) {
        self.0.borrow_mut().push(Page::Weak(obj.downgrade()));
    }

    /// Remove obj (the first time it comes); false: not in the list. A
    /// held reference is dropped after the borrow ends
    pub fn remove(&self, obj: &T) -> bool {
        let page = {
            let mut v = self.0.borrow_mut();
            let at = v.iter().position(|p| p.get().is_some_and(|o| o == *obj));
            at.map(|i| v.remove(i))
        };
        page.is_some()
    }

    /// obj is in the list
    pub fn contains(&self, obj: &T) -> bool {
        self.0.borrow().iter().any(|p| p.get().is_some_and(|o| o == *obj))
    }

    /// The pages alive, in order (new strong references)
    pub fn snapshot(&self) -> Vec<T> {
        self.0.borrow().iter().filter_map(Page::get).collect()
    }

    /// The number of pages alive
    pub fn len(&self) -> usize {
        self.0.borrow().iter().filter(|p| p.get().is_some()).count()
    }

    /// No page alive
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Empty the list, giving back the pages alive (the references of the
    /// held ones move to the result)
    pub fn take(&self) -> Vec<T> {
        let pages = self.0.take();
        pages.iter().filter_map(Page::get).collect()
    }

    /// Empty the list (the references dropped after the borrow ends)
    pub fn clear(&self) {
        drop(self.0.take());
    }
}

/// The states of modules: at most one value of each type, shared (`Rc`),
/// made on demand; each module's `*_free` takes its own back (the exit
/// order stays the modules')
#[derive(Default)]
pub struct Ext(RefCell<HashMap<TypeId, Rc<dyn Any>>>);

impl Ext {
    /// Exchange the contents with other's (not self)
    pub fn swap(&self, other: &Self) {
        self.0.swap(&other.0);
    }

    /// The value of type T (None: none yet)
    pub fn get<T: Any>(&self) -> Option<Rc<T>> {
        let any = self.0.borrow().get(&TypeId::of::<T>()).cloned();
        any.and_then(|a| a.downcast::<T>().ok())
    }

    /// The value of type T, made by T::default() when there is none (the
    /// map is not borrowed while it runs: a default that makes another
    /// state is fine; one made meanwhile for T wins)
    pub fn get_or_init<T: Any + Default>(&self) -> Rc<T> {
        if let Some(v) = self.get::<T>() {
            return v;
        }
        let made: Rc<dyn Any> = Rc::new(T::default());
        let any = self.0.borrow_mut().entry(TypeId::of::<T>()).or_insert(made).clone();
        any.downcast::<T>().unwrap_or_else(|_| unreachable!("Ext: keyed by its type"))
    }

    /// Give up the value of type T (None: none); the caller drops it
    pub fn take<T: Any>(&self) -> Option<Rc<T>> {
        let any = self.0.borrow_mut().remove(&TypeId::of::<T>());
        any.and_then(|a| a.downcast::<T>().ok())
    }

    /// A value of type T is there
    pub fn has<T: Any>(&self) -> bool {
        self.0.borrow().contains_key(&TypeId::of::<T>())
    }

    /// f on the value of type RefCell<T> (made by default when there is
    /// none), borrowed; f must not call GTK, emit an event or touch another
    /// module
    pub fn with<T: Any + Default, R>(&self, f: impl FnOnce(&T) -> R) -> R {
        let cell = self.get_or_init::<RefCell<T>>();
        let r = f(&cell.borrow());
        r
    }

    /// f on the value of type RefCell<T> (made by default when there is
    /// none), borrowed mutably; same rules as with()
    pub fn with_mut<T: Any + Default, R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let cell = self.get_or_init::<RefCell<T>>();
        let r = f(&mut cell.borrow_mut());
        r
    }
}
