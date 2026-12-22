//! app_slots: the typed fields of the application's data: weak and held
//! objects, byte strings, page lists, module states made on demand; and
//! the AppData / EditorTab constructors and the transition bridges of
//! app_types.

use crate::support::Suite;
use gtk4::glib;
use gtk4::glib::prelude::*;
use gtk4::glib::translate::ToGlibPtr;
use lookin::core::app_slots::{Bytes, Ext, Held, PageList, Slot};
use lookin::core::app_types::{app_static, AppData, EditorTab, VirtualLayout, MAX_VIRTUAL_LAYOUTS};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "app_slots",
    display: false,
    cases: &[
        ("slot", slot),
        ("held", held),
        ("held_drop_outside_borrow", held_drop_outside_borrow),
        ("bytes", bytes),
        ("page_list", page_list),
        ("page_list_insert_take", page_list_insert_take),
        ("ext", ext),
        ("ext_reentrant_default", ext_reentrant_default),
        ("app_data", app_data),
        ("editor_tab", editor_tab),
        ("layout_reset", layout_reset),
        ("layout_swap", layout_swap),
    ],
    ..Suite::BASE
};

fn object() -> glib::Object {
    glib::Object::new::<glib::Object>()
}

/// A weak slot: the object while it lives, None after
fn slot() {
    let s: Slot<glib::Object> = Slot::default();
    assert!(!s.is_set());
    assert!(s.get().is_none());
    assert!(s.ptr().is_null());
    let o = object();
    s.set(Some(&o));
    assert!(s.is_set());
    assert_eq!(s.get().as_ref(), Some(&o));
    assert_eq!(s.ptr(), o.as_ptr());
    assert_eq!(o.ref_count(), 1); // not kept alive by the slot
    s.clear();
    assert!(!s.is_set());
    s.set(Some(&o));
    drop(o);
    assert!(!s.is_set()); // gone with its object
    assert!(s.ptr().is_null());

    // The shim from a raw pointer
    let o = object();
    let p: *mut glib::gobject_ffi::GObject = o.to_glib_none().0;
    // SAFETY: a live object
    unsafe { s.set_ptr(p) };
    assert_eq!(s.get().as_ref(), Some(&o));
    assert_eq!(o.ref_count(), 1);
    // SAFETY: NULL
    unsafe { s.set_ptr(std::ptr::null_mut()) };
    assert!(!s.is_set());
}

/// A held value: owned, cloned out, replaced, taken
fn held() {
    let h: Held<String> = Held::default();
    assert!(!h.is_set());
    assert_eq!(h.get(), None);
    h.set(Some("a".into()));
    assert!(h.is_set());
    assert_eq!(h.get().as_deref(), Some("a"));
    assert_eq!(h.replace(Some("b".into())).as_deref(), Some("a"));
    assert_eq!(h.take().as_deref(), Some("b"));
    assert!(!h.is_set());
    h.set(Some("c".into()));
    h.clear();
    assert_eq!(h.get(), None);

    // An object held stays alive
    let g: Held<glib::Object> = Held::default();
    assert!(g.ptr().is_null());
    let o = object();
    g.set(Some(o.clone()));
    assert_eq!(o.ref_count(), 2);
    assert_eq!(g.ptr(), o.as_ptr());
    let weak = o.downgrade();
    drop(o);
    assert!(weak.upgrade().is_some());
    g.clear();
    assert!(weak.upgrade().is_none());

    // The shim from a raw pointer takes a reference of its own
    let o = object();
    // SAFETY: a live object
    unsafe { g.set_ptr(o.as_ptr()) };
    assert_eq!(o.ref_count(), 2);
    // SAFETY: NULL
    unsafe { g.set_ptr(std::ptr::null_mut()) };
    assert_eq!(o.ref_count(), 1);
}

thread_local! {
    static REENTER: Held<Reenter> = Held::default();
    static SEEN: Cell<i32> = const { Cell::new(-1) };
}

/// A value whose drop reads the slot that held it
struct Reenter;

impl Drop for Reenter {
    fn drop(&mut self) {
        // A borrow still held would panic here
        SEEN.set(REENTER.with(Held::is_set) as i32);
    }
}

/// The value given up is dropped once the slot is no longer borrowed
fn held_drop_outside_borrow() {
    REENTER.with(|h| h.set(Some(Reenter)));
    REENTER.with(|h| h.set(None));
    assert_eq!(SEEN.get(), 0);
    SEEN.set(-1);
    REENTER.with(|h| h.set(Some(Reenter)));
    REENTER.with(Held::clear);
    assert_eq!(SEEN.get(), 0);
}

/// Bytes keep NULL, "" and non-UTF-8 apart
fn bytes() {
    let b = Bytes::default();
    assert!(!b.is_set());
    assert_eq!(b.get(), None);
    b.set(Some(b""));
    assert!(b.is_set());
    assert_eq!(b.get(), Some(Vec::new()));
    b.set(Some(b"caf\xe9"));
    assert_eq!(b.get().as_deref(), Some(&b"caf\xe9"[..]));
    assert_eq!(b.with(|v| v.map(<[u8]>::len)), Some(4));
    assert_eq!(b.take().as_deref(), Some(&b"caf\xe9"[..]));
    assert!(!b.is_set());
    assert!(b.with(|v| v.is_none()));
    assert!(b.cstring().is_none());
    b.set(Some(b"a\0b"));
    assert_eq!(b.cstring().as_deref(), Some(c"a")); // cut at the NUL
    b.set(Some(b""));
    assert_eq!(b.cstring().as_deref(), Some(c""));
    b.set(Some(b"x"));
    b.clear();
    assert_eq!(b.get(), None);
}

/// A page list: held pages stay, weak ones go with their object
fn page_list() {
    let l: PageList<glib::Object> = PageList::default();
    assert!(l.is_empty());
    let (a, b, c) = (object(), object(), object());
    l.push_held(&a);
    l.push_weak(&b);
    l.push_held(&c);
    assert_eq!(l.len(), 3);
    assert_eq!(l.snapshot(), vec![a.clone(), b.clone(), c.clone()]);
    assert!(l.contains(&b));
    assert_eq!(a.ref_count(), 2);
    assert_eq!(b.ref_count(), 1);
    drop(b);
    assert_eq!(l.len(), 2);
    assert_eq!(l.snapshot(), vec![a.clone(), c.clone()]);
    assert!(l.remove(&a));
    assert!(!l.remove(&a));
    assert!(!l.contains(&a));
    assert_eq!(a.ref_count(), 1);
    assert_eq!(l.snapshot(), vec![c.clone()]);
    l.clear();
    assert!(l.is_empty());
    assert_eq!(c.ref_count(), 1);
}

/// A page list: insertion at an index, and taking every page out
fn page_list_insert_take() {
    let l: PageList<glib::Object> = PageList::default();
    let (a, b, c) = (object(), object(), object());
    l.insert_held(0, &a);
    l.insert_held(0, &b);
    l.insert_held(9, &c); // past the end: at the end
    assert_eq!(l.snapshot(), vec![b.clone(), a.clone(), c.clone()]);
    assert_eq!(a.ref_count(), 2);
    let all = l.take();
    assert!(l.is_empty());
    assert_eq!(all, vec![b.clone(), a.clone(), c.clone()]);
    assert_eq!(a.ref_count(), 2); // the result holds the reference
    drop(all);
    assert_eq!(a.ref_count(), 1);
}

#[derive(Default)]
struct Counter(Cell<i32>);

#[derive(Default)]
struct Names(Vec<String>);

/// Module states: one per type, made once, taken back
fn ext() {
    let e = Ext::default();
    assert!(e.get::<Counter>().is_none());
    assert!(!e.has::<Counter>());
    let c = e.get_or_init::<Counter>();
    c.0.set(3);
    assert!(e.has::<Counter>());
    assert_eq!(e.get_or_init::<Counter>().0.get(), 3); // the same one
    assert!(Rc::ptr_eq(&c, &e.get::<Counter>().unwrap()));
    assert!(e.get::<Names>().is_none()); // another type: its own value
    e.with_mut::<Names, _>(|n| n.0.push("a".into()));
    e.with_mut::<Names, _>(|n| n.0.push("b".into()));
    assert_eq!(e.with::<Names, _>(|n| n.0.join(",")), "a,b");
    let taken = e.take::<Counter>().unwrap();
    assert!(Rc::ptr_eq(&c, &taken));
    assert!(!e.has::<Counter>());
    assert!(e.take::<Counter>().is_none());
    assert_eq!(e.get_or_init::<Counter>().0.get(), 0); // made again
    assert!(e.has::<RefCell<Names>>());
}

thread_local! {
    static OUTER_EXT: Ext = Ext::default();
}

/// A state whose default makes another state of the same Ext
struct Outer(i32);

impl Default for Outer {
    fn default() -> Self {
        let c = OUTER_EXT.with(|e| e.get_or_init::<Counter>());
        c.0.set(c.0.get() + 1);
        Outer(7)
    }
}

/// The map is not borrowed while a default runs
fn ext_reentrant_default() {
    let o = OUTER_EXT.with(|e| e.get_or_init::<Outer>());
    assert_eq!(o.0, 7);
    assert_eq!(OUTER_EXT.with(|e| e.get::<Counter>().unwrap().0.get()), 1);
    let again = OUTER_EXT.with(|e| e.get_or_init::<Outer>());
    assert!(Rc::ptr_eq(&o, &again));
    assert_eq!(OUTER_EXT.with(|e| e.get::<Counter>().unwrap().0.get()), 1); // made once
}

/// AppData::new(): every field NULL, 0 or FALSE (as g_malloc0 gave)
fn app_data() {
    let app = AppData::new();
    assert!(app.buffer.ptr().is_null() && !app.base_dir.is_set() && app.window.ptr().is_null());
    assert!(app.editors.borrow().is_empty() && crate::support::editor::raw(app.last_focused()).is_null());
    assert!(!app.show_hidden.get());
    assert_eq!(app.num_workspaces.get(), 0);
    assert_eq!(app.current_ws.get(), 0);
    assert_eq!(app.settings.get().color_column, 0); // not Settings::default()
    assert_eq!(app.settings.get().minimap, 0);
    assert_eq!(app.settings.get().width, 0);
    for ws in &app.workspaces[..MAX_VIRTUAL_LAYOUTS] {
        assert!(!ws.base_dir.is_set() && ws.editors.borrow().is_empty());
        assert!(!ws.files_vis.get());
        assert_eq!(ws.main_frac.get(), 0.0);
    }
    assert!(!app.ext.has::<Counter>());
    // The bridges of the transition
    let raw = app.as_raw();
    assert!(std::ptr::eq(app_static(raw), app));
    let raw2 = AppData::new_raw();
    assert!(!raw2.is_null() && raw2 != raw);
    let app2 = app_static(raw2);
    assert!(app2.text_view.ptr().is_null());
    assert!(std::ptr::eq(app2.as_raw(), raw2));
}

/// EditorTab::new_tab(): every field NULL, 0 or FALSE; freed with its last Tab
fn editor_tab() {
    let t = EditorTab::new_tab();
    let tab = &*t;
    assert!(!tab.path.is_set() && tab.app.is_none() && tab.buffer.ptr().is_null());
    assert!(tab.line_ending.get().is_none());
    assert_eq!(tab.mode.get(), 0);
    assert!(!tab.is_buffer.get());
    tab.ext.get_or_init::<Counter>().0.set(1);
    let weak = Rc::downgrade(&tab.ext.get::<Counter>().unwrap());
    drop(t);
    assert!(weak.upgrade().is_none()); // its states freed with it
}

/// A module state that says when it is dropped
#[derive(Default)]
struct Dropped(Cell<Option<Rc<Cell<u32>>>>);

impl Drop for Dropped {
    fn drop(&mut self) {
        if let Some(count) = self.0.take() {
            count.set(count.get() + 1);
        }
    }
}

fn filled_layout() -> (VirtualLayout, Rc<Cell<u32>>) {
    let ws = VirtualLayout::default();
    let count = Rc::new(Cell::new(0));
    ws.files_vis.set(true);
    ws.main_frac.set(0.25);
    ws.base_dir.set(Some(b"/base"));
    ws.expanded_paths.borrow_mut().insert(b"/base/a".to_vec());
    ws.sort_mode.set(2);
    ws.games_unlocked.set(true);
    ws.ext.get_or_init::<Dropped>().0.set(Some(count.clone()));
    (ws, count)
}

/// reset(): every field back to its default through a shared reference, the
/// module states dropped
fn layout_reset() {
    let (ws, count) = filled_layout();
    ws.reset();
    assert!(!ws.files_vis.get());
    assert_eq!(ws.main_frac.get(), 0.0);
    assert!(!ws.base_dir.is_set());
    assert!(ws.expanded_paths.borrow().is_empty());
    assert_eq!(ws.sort_mode.get(), 0);
    assert!(!ws.games_unlocked.get());
    assert!(!ws.ext.has::<Dropped>());
    assert_eq!(count.get(), 1);
}

/// swap(): the contents change places, nothing is dropped
fn layout_swap() {
    let (a, count) = filled_layout();
    let b = VirtualLayout::default();
    a.swap(&b);
    assert!(!a.files_vis.get() && !a.base_dir.is_set() && !a.ext.has::<Dropped>());
    assert!(b.files_vis.get() && b.ext.has::<Dropped>());
    assert_eq!(b.base_dir.get().as_deref(), Some(&b"/base"[..]));
    assert!(b.expanded_paths.borrow().contains(&b"/base/a"[..]));
    assert_eq!(count.get(), 0);
    drop(b);
    assert_eq!(count.get(), 1);
}
