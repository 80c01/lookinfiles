//! Explorer tree rows (src/explorer/explorer_row.h): the GObject type
//! ExplorerRow, registered by glib-rs (`glib::subclass`) with the public
//! instance struct of the header (C reads its fields), its "changed" signal,
//! and the tree functions (children in a GListStore, parent links, lookup).

use crate::glib::{self, Gboolean, GPtrArray};
use gio::ffi as gio_ffi;
use ::glib::gobject_ffi;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// struct _ExplorerRow (explorer_row.h)
#[repr(C)]
pub struct ExplorerRow {
    parent_instance: gobject_ffi::GObject,
    pub type_: *mut c_char,
    pub name: *mut c_char,
    pub label: *mut c_char,
    pub icon_name: *mut c_char,
    pub glyph: *mut c_char,
    pub path: *mut c_char,
    pub badge: *mut c_char,
    pub loaded: Gboolean,
    pub bm_id: c_uint,
    pub parent: *mut ExplorerRow,
    pub is_root: Gboolean,
    pub index_hint: c_uint,
    pub children: *mut gio_ffi::GListStore,
}

type Row = *mut ExplorerRow;

extern "C" {
    // GLib 2.64: not in gio-sys without its v2_64 feature
    fn g_list_store_find(store: *mut gio_ffi::GListStore, item: *mut c_void, position: *mut c_uint) -> Gboolean;
}

/// The type, its "changed" signal and the finalize chained to glib-rs's
mod gobj {
    use super::{finalize_fields, ExplorerRow};
    use glib::subclass::prelude::*;
    use glib::subclass::Signal;
    use glib::translate::IntoGlib;
    use std::sync::OnceLock;

    #[derive(Default)]
    pub struct Imp;

    unsafe impl InstanceStruct for ExplorerRow {
        type Type = Imp;

        fn instance_init(&mut self) {
            // The parent (GObject) has no instance init to chain to
            super::init_fields(self);
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Imp {
        const NAME: &'static str = "ExplorerRow";
        type Type = RowObj;
        type ParentType = glib::Object;
        type Instance = ExplorerRow;

        fn class_init(klass: &mut Self::Class) {
            // glib-rs set its finalize (dropping Imp, chaining up) before
            // this: ours frees the fields first, then calls it
            let k = (klass as *mut Self::Class).cast::<glib::gobject_ffi::GObjectClass>();
            unsafe {
                super::RS_FINALIZE.store((*k).finalize.map_or(0, |f| f as usize), std::sync::atomic::Ordering::Relaxed);
                (*k).finalize = Some(finalize_fields);
            }
        }
    }

    impl ObjectImpl for Imp {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("changed").run_last().build()])
        }
    }

    glib::wrapper! {
        pub struct RowObj(ObjectSubclass<Imp>);
    }

    pub fn row_type() -> usize {
        Imp::type_().into_glib()
    }

    /// The id of "changed" (the class made)
    pub fn changed_id() -> u32 {
        Imp::signals()[0].signal_id().into_glib()
    }
}

static RS_FINALIZE: AtomicUsize = AtomicUsize::new(0);
static CHANGED: AtomicU32 = AtomicU32::new(0);

fn empty() -> *mut c_char {
    glib::strdup(b"")
}

fn init_fields(row: &mut ExplorerRow) {
    row.type_ = empty();
    row.name = empty();
    row.label = empty();
    row.icon_name = empty();
    row.glyph = empty();
    row.path = empty();
    row.badge = empty();
    row.loaded = 1;
    row.bm_id = 0;
    row.parent = null_mut();
    row.is_root = 0;
    row.index_hint = 0;
    row.children = null_mut();
}

/// Children outliving their parent (held by a view) must not point to it
unsafe fn detach_children(row: Row) {
    if (*row).children.is_null() {
        return;
    }
    let model = (*row).children.cast::<gio_ffi::GListModel>();
    let n = gio_ffi::g_list_model_get_n_items(model);
    for i in 0..n {
        let child = gio_ffi::g_list_model_get_item(model, i).cast::<ExplorerRow>();
        (*child).parent = null_mut();
        gobject_ffi::g_object_unref(child.cast());
    }
}

unsafe extern "C" fn finalize_fields(object: *mut gobject_ffi::GObject) {
    let row = object.cast::<ExplorerRow>();
    detach_children(row);
    if !(*row).children.is_null() {
        gobject_ffi::g_object_unref(std::mem::replace(&mut (*row).children, null_mut::<gio_ffi::GListStore>()).cast());
    }
    for f in [&mut (*row).type_, &mut (*row).name, &mut (*row).label, &mut (*row).icon_name, &mut (*row).glyph, &mut (*row).path, &mut (*row).badge] {
        glib::g_free(std::mem::replace(f, null_mut::<c_char>()).cast());
    }
    let rs = RS_FINALIZE.load(Ordering::Relaxed);
    if rs != 0 {
        // SAFETY: the function glib-rs put in the class
        let f: unsafe extern "C" fn(*mut gobject_ffi::GObject) = std::mem::transmute(rs);
        f(object);
    }
}

/// explorer_row_get_type()
#[no_mangle]
pub extern "C" fn explorer_row_get_type() -> usize {
    gobj::row_type()
}

fn row_type() -> usize {
    explorer_row_get_type()
}

/// EXPLORER_IS_ROW()
unsafe fn is_row(p: Row) -> bool {
    !p.is_null() && gobject_ffi::g_type_check_instance_is_a(p.cast(), row_type()) != 0
}

/// g_return_val_if_fail(): false after the critical warning
fn check(ok: bool, function: &CStr, expression: &CStr) -> bool {
    if !ok {
        glib::return_if_fail_warning(function, expression);
    }
    ok
}

unsafe fn new_object() -> Row {
    gobject_ffi::g_object_new(row_type(), std::ptr::null()).cast()
}

unsafe fn new_store() -> *mut gio_ffi::GListStore {
    gio_ffi::g_list_store_new(row_type())
}

/// # Safety
/// GLib's type system.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_new_root() -> Row {
    let root = new_object();
    (*root).is_root = 1;
    (*root).children = new_store();
    root
}

unsafe fn set_string(field: &mut *mut c_char, value: *const c_char) {
    glib::g_free((*field).cast());
    *field = if value.is_null() { empty() } else { glib::strdup(CStr::from_ptr(value).to_bytes()) };
}

/// # Safety
/// `parent` a row, the strings NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_new_child(parent: Row, container: Gboolean, type_: *const c_char, name: *const c_char, label: *const c_char, path: *const c_char) -> Row {
    if !check(is_row(parent), c"explorer_row_new_child", c"EXPLORER_IS_ROW(parent)") {
        return null_mut();
    }
    // parent must be a container
    if !check(!(*parent).children.is_null(), c"explorer_row_new_child", c"parent->children != NULL") {
        return null_mut();
    }
    let row = new_object();
    set_string(&mut (*row).type_, type_);
    set_string(&mut (*row).name, name);
    set_string(&mut (*row).label, label);
    set_string(&mut (*row).path, path);
    (*row).parent = parent;
    if container != 0 {
        // Before insertion: the view checks once whether a new row can expand
        (*row).children = new_store();
    }
    row
}

unsafe fn n_items(store: *mut gio_ffi::GListStore) -> c_uint {
    gio_ffi::g_list_model_get_n_items(store.cast())
}

/// # Safety
/// `parent` a row, `rows` NULL or rows made for it.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_insert_rows(parent: Row, position: c_uint, rows: *mut GPtrArray) {
    const F: &CStr = c"explorer_row_insert_rows";
    if !check(is_row(parent), F, c"EXPLORER_IS_ROW(parent)") || !check(!(*parent).children.is_null(), F, c"parent->children != NULL") {
        return;
    }
    if rows.is_null() || (*rows).len == 0 {
        return;
    }
    let items = std::slice::from_raw_parts((*rows).pdata.cast::<Row>(), (*rows).len as usize);
    for &r in items {
        if !check((*r).parent == parent, F, c"((ExplorerRow*)g_ptr_array_index(rows, i))->parent == parent") {
            return;
        }
    }
    let at = position.min(n_items((*parent).children));
    for (i, &r) in items.iter().enumerate() {
        (*r).index_hint = at + i as c_uint;
    }
    gio_ffi::g_list_store_splice((*parent).children, at, 0, (*rows).pdata.cast(), (*rows).len);
}

unsafe fn insert_row(parent: Row, position: c_uint, container: Gboolean, type_: *const c_char, name: *const c_char, label: *const c_char, path: *const c_char) -> Row {
    let row = explorer_row_new_child(parent, container, type_, name, label, path);
    if !check(!row.is_null(), c"insert_row", c"row != NULL") {
        return null_mut();
    }
    (*row).index_hint = position.min(n_items((*parent).children));
    gio_ffi::g_list_store_insert((*parent).children, (*row).index_hint, row.cast());
    gobject_ffi::g_object_unref(row.cast()); // owned by parent->children
    row
}

/// # Safety
/// As explorer_row_new_child().
#[no_mangle]
pub unsafe extern "C" fn explorer_row_append(parent: Row, type_: *const c_char, name: *const c_char, label: *const c_char, path: *const c_char) -> Row {
    insert_row(parent, c_uint::MAX, 0, type_, name, label, path)
}

/// # Safety
/// As explorer_row_new_child().
#[no_mangle]
pub unsafe extern "C" fn explorer_row_append_container(parent: Row, type_: *const c_char, name: *const c_char, label: *const c_char, path: *const c_char) -> Row {
    insert_row(parent, c_uint::MAX, 1, type_, name, label, path)
}

/// # Safety
/// As explorer_row_new_child().
#[no_mangle]
pub unsafe extern "C" fn explorer_row_insert(parent: Row, position: c_uint, container: Gboolean, type_: *const c_char, name: *const c_char, label: *const c_char, path: *const c_char) -> Row {
    insert_row(parent, position, container, type_, name, label, path)
}

/// # Safety
/// `parent` a row.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_remove_at(parent: Row, position: c_uint) {
    if !check(is_row(parent), c"explorer_row_remove_at", c"EXPLORER_IS_ROW(parent)") {
        return;
    }
    let child = explorer_row_child(parent, position);
    if !child.is_null() {
        (*child).parent = null_mut();
        gio_ffi::g_list_store_remove((*parent).children, position);
    }
}

/// # Safety
/// `row` a row.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_remove_children(row: Row) {
    if !check(is_row(row), c"explorer_row_remove_children", c"EXPLORER_IS_ROW(row)") {
        return;
    }
    if !(*row).children.is_null() {
        detach_children(row);
        gio_ffi::g_list_store_remove_all((*row).children);
    }
}

/// # Safety
/// `row` a row.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_remove(row: Row) {
    if !check(is_row(row), c"explorer_row_remove", c"EXPLORER_IS_ROW(row)") {
        return;
    }
    let parent = (*row).parent;
    if parent.is_null() || (*parent).children.is_null() {
        return;
    }
    let pos = explorer_row_index(row);
    if pos >= 0 {
        (*row).parent = null_mut();
        gio_ffi::g_list_store_remove((*parent).children, pos as c_uint);
    }
}

/// # Safety
/// `row` a row.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_n_children(row: Row) -> c_uint {
    if !check(is_row(row), c"explorer_row_n_children", c"EXPLORER_IS_ROW(row)") {
        return 0;
    }
    if (*row).children.is_null() {
        0
    } else {
        n_items((*row).children)
    }
}

/// # Safety
/// `row` a row.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_child(row: Row, i: c_uint) -> Row {
    if !check(is_row(row), c"explorer_row_child", c"EXPLORER_IS_ROW(row)") {
        return null_mut();
    }
    if (*row).children.is_null() {
        return null_mut();
    }
    let child = gio_ffi::g_list_model_get_item((*row).children.cast(), i).cast::<ExplorerRow>();
    if !child.is_null() {
        (*child).index_hint = i; // a loop over the children keeps the hints true
        gobject_ffi::g_object_unref(child.cast()); // still owned by row->children
    }
    child
}

/// # Safety
/// `row` a row.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_get_parent(row: Row) -> Row {
    if !check(is_row(row), c"explorer_row_get_parent", c"EXPLORER_IS_ROW(row)") {
        return null_mut();
    }
    let p = (*row).parent;
    if !p.is_null() && (*p).is_root == 0 {
        p
    } else {
        null_mut()
    }
}

/// # Safety
/// `row` a row.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_index(row: Row) -> c_int {
    if !check(is_row(row), c"explorer_row_index", c"EXPLORER_IS_ROW(row)") {
        return -1;
    }
    let parent = (*row).parent;
    if parent.is_null() || (*parent).children.is_null() {
        return -1;
    }
    // The last known position first (a lookup), the linear search only
    // when rows were inserted or removed before it since
    let at_hint = gio_ffi::g_list_model_get_item((*parent).children.cast(), (*row).index_hint);
    if !at_hint.is_null() {
        gobject_ffi::g_object_unref(at_hint.cast());
        if at_hint.cast::<ExplorerRow>() == row {
            return (*row).index_hint as c_int;
        }
    }
    let mut pos: c_uint = 0;
    if g_list_store_find((*parent).children, row.cast(), &mut pos) != 0 {
        (*row).index_hint = pos;
        return pos as c_int;
    }
    -1
}

/// # Safety
/// `row` a row.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_depth(row: Row) -> c_uint {
    if !check(is_row(row), c"explorer_row_depth", c"EXPLORER_IS_ROW(row)") {
        return 0;
    }
    let mut depth = 0;
    let mut p = row;
    while !p.is_null() && (*p).is_root == 0 {
        depth += 1;
        p = (*p).parent;
    }
    depth
}

/// # Safety
/// `row` NULL or a row.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_is_descendant(row: Row, ancestor: Row) -> Gboolean {
    let mut p = row;
    while !p.is_null() {
        if p == ancestor {
            return 1;
        }
        p = (*p).parent;
    }
    0
}

/// # Safety
/// `row` NULL or a row, `type_` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_is(row: Row, type_: *const c_char) -> Gboolean {
    (!row.is_null() && !type_.is_null() && CStr::from_ptr((*row).type_) == CStr::from_ptr(type_)) as Gboolean
}

/// Set a string field; "changed" when it changed
unsafe fn set_and_notify(row: Row, field: *mut *mut c_char, value: *const c_char, function: &CStr) {
    if !check(is_row(row), function, c"EXPLORER_IS_ROW(row)") {
        return;
    }
    let new: &[u8] = if value.is_null() { b"" } else { CStr::from_ptr(value).to_bytes() };
    if CStr::from_ptr(*field).to_bytes() != new {
        set_string(&mut *field, value);
        let mut id = CHANGED.load(Ordering::Relaxed);
        if id == 0 {
            id = gobj::changed_id();
            CHANGED.store(id, Ordering::Relaxed);
        }
        gobject_ffi::g_signal_emit(row.cast(), id, 0);
    }
}

/// # Safety
/// `row` a row, `label` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_set_label(row: Row, label: *const c_char) {
    set_and_notify(row, if row.is_null() { null_mut() } else { &mut (*row).label }, label, c"explorer_row_set_label");
}

/// # Safety
/// As explorer_row_set_label().
#[no_mangle]
pub unsafe extern "C" fn explorer_row_set_badge(row: Row, badge: *const c_char) {
    set_and_notify(row, if row.is_null() { null_mut() } else { &mut (*row).badge }, badge, c"explorer_row_set_badge");
}

/// # Safety
/// As explorer_row_set_label().
#[no_mangle]
pub unsafe extern "C" fn explorer_row_set_icon_name(row: Row, icon_name: *const c_char) {
    set_and_notify(row, if row.is_null() { null_mut() } else { &mut (*row).icon_name }, icon_name, c"explorer_row_set_icon_name");
}

/// # Safety
/// As explorer_row_set_label().
#[no_mangle]
pub unsafe extern "C" fn explorer_row_set_glyph(row: Row, glyph: *const c_char) {
    set_and_notify(row, if row.is_null() { null_mut() } else { &mut (*row).glyph }, glyph, c"explorer_row_set_glyph");
}

/// # Safety
/// `row` a row.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_set_loaded(row: Row, loaded: Gboolean) {
    if check(is_row(row), c"explorer_row_set_loaded", c"EXPLORER_IS_ROW(row)") {
        (*row).loaded = loaded;
    }
}

/// # Safety
/// `row` a row.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_set_bm_id(row: Row, id: c_uint) {
    if check(is_row(row), c"explorer_row_set_bm_id", c"EXPLORER_IS_ROW(row)") {
        (*row).bm_id = id;
    }
}

pub type ExplorerRowMatch = unsafe extern "C" fn(row: Row, data: *mut c_void) -> Gboolean;

/// # Safety
/// `from` a row, `matcher` a function.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_find(from: Row, matcher: ExplorerRowMatch, data: *mut c_void) -> Row {
    if !check(is_row(from), c"explorer_row_find", c"EXPLORER_IS_ROW(from)") {
        return null_mut();
    }
    let n = explorer_row_n_children(from);
    for i in 0..n {
        let child = explorer_row_child(from, i);
        if matcher(child, data) != 0 {
            return child;
        }
        let found = explorer_row_find(child, matcher, data);
        if !found.is_null() {
            return found;
        }
    }
    null_mut()
}

unsafe extern "C" fn match_path(row: Row, data: *mut c_void) -> Gboolean {
    (CStr::from_ptr((*row).path) == CStr::from_ptr(data.cast())) as Gboolean
}

/// # Safety
/// `from` a row, `path` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn explorer_row_find_by_path(from: Row, path: *const c_char) -> Row {
    if path.is_null() {
        return null_mut();
    }
    explorer_row_find(from, match_path, path.cast_mut().cast())
}
