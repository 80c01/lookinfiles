//! Explorer tree rows (explorer/explorer_row.rs): the GObject type
//! ExplorerRow, registered by glib-rs (`glib::subclass`) with the public
//! instance struct of the header (C reads its fields), its "changed" signal,
//! and the tree functions (children in a GListStore, parent links, lookup).

use crate::glib::{self, Gboolean, GPtrArray};
use gio::ffi as gio_ffi;
use ::glib::gobject_ffi;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// struct _ExplorerRow (explorer_row.rs)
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

/// The "" of every empty field (most badges and glyphs): shared, never freed
fn empty() -> *mut c_char {
    static EMPTY: [c_char; 1] = [0];
    EMPTY.as_ptr().cast_mut()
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
    // The name last: the others may share it
    for f in [&mut (*row).type_, &mut (*row).label, &mut (*row).icon_name, &mut (*row).glyph, &mut (*row).path, &mut (*row).badge] {
        set_string(row, f, std::ptr::null());
    }
    set_string(row, &mut (*row).name, std::ptr::null());
    let rs = RS_FINALIZE.load(Ordering::Relaxed);
    if rs != 0 {
        // SAFETY: the function glib-rs put in the class
        let f: unsafe extern "C" fn(*mut gobject_ffi::GObject) = std::mem::transmute(rs);
        f(object);
    }
}

/// explorer_row_get_type()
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
pub unsafe extern "C" fn explorer_row_new_root() -> Row {
    let root = new_object();
    (*root).is_root = 1;
    (*root).children = new_store();
    root
}

/// Set a string field of row (NULL: ""). A folder of 100 000 files has as many
/// rows, so "" is shared, and so is the name by the fields equal to it (the
/// label and the icon name of a file): it is set once, when the row is made,
/// and freed last.
unsafe fn set_string(row: Row, field: &mut *mut c_char, value: *const c_char) {
    let is_name = std::ptr::from_mut(field) == &raw mut (*row).name;
    let text = if value.is_null() { c"" } else { CStr::from_ptr(value) };
    let new = if text.is_empty() {
        empty()
    } else if !is_name && text == CStr::from_ptr((*row).name) {
        (*row).name
    } else {
        glib::strdup(text.to_bytes())
    };
    let old = std::mem::replace(field, new);
    if old != empty() && (is_name || old != (*row).name) {
        glib::g_free(old.cast());
    }
}

/// # Safety
/// `parent` a row, the strings NULL or C strings.
pub unsafe extern "C" fn explorer_row_new_child(parent: Row, container: Gboolean, type_: *const c_char, name: *const c_char, label: *const c_char, path: *const c_char) -> Row {
    if !check(is_row(parent), c"explorer_row_new_child", c"EXPLORER_IS_ROW(parent)") {
        return null_mut();
    }
    // parent must be a container
    if !check(!(*parent).children.is_null(), c"explorer_row_new_child", c"parent->children != NULL") {
        return null_mut();
    }
    let row = new_object();
    set_string(row, &mut (*row).name, name); // first: the others may share it
    set_string(row, &mut (*row).type_, type_);
    set_string(row, &mut (*row).label, label);
    set_string(row, &mut (*row).path, path);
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
pub unsafe extern "C" fn explorer_row_append(parent: Row, type_: *const c_char, name: *const c_char, label: *const c_char, path: *const c_char) -> Row {
    insert_row(parent, c_uint::MAX, 0, type_, name, label, path)
}

/// # Safety
/// As explorer_row_new_child().
pub unsafe extern "C" fn explorer_row_append_container(parent: Row, type_: *const c_char, name: *const c_char, label: *const c_char, path: *const c_char) -> Row {
    insert_row(parent, c_uint::MAX, 1, type_, name, label, path)
}

/// # Safety
/// As explorer_row_new_child().
pub unsafe extern "C" fn explorer_row_insert(parent: Row, position: c_uint, container: Gboolean, type_: *const c_char, name: *const c_char, label: *const c_char, path: *const c_char) -> Row {
    insert_row(parent, position, container, type_, name, label, path)
}

/// # Safety
/// `parent` a row.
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
        set_string(row, &mut *field, value);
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
pub unsafe extern "C" fn explorer_row_set_label(row: Row, label: *const c_char) {
    set_and_notify(row, if row.is_null() { null_mut() } else { &mut (*row).label }, label, c"explorer_row_set_label");
}

/// # Safety
/// As explorer_row_set_label().
pub unsafe extern "C" fn explorer_row_set_badge(row: Row, badge: *const c_char) {
    set_and_notify(row, if row.is_null() { null_mut() } else { &mut (*row).badge }, badge, c"explorer_row_set_badge");
}

/// # Safety
/// As explorer_row_set_label().
pub unsafe extern "C" fn explorer_row_set_icon_name(row: Row, icon_name: *const c_char) {
    set_and_notify(row, if row.is_null() { null_mut() } else { &mut (*row).icon_name }, icon_name, c"explorer_row_set_icon_name");
}

/// # Safety
/// As explorer_row_set_label().
pub unsafe extern "C" fn explorer_row_set_glyph(row: Row, glyph: *const c_char) {
    set_and_notify(row, if row.is_null() { null_mut() } else { &mut (*row).glyph }, glyph, c"explorer_row_set_glyph");
}

/// # Safety
/// `row` a row.
pub unsafe extern "C" fn explorer_row_set_loaded(row: Row, loaded: Gboolean) {
    if check(is_row(row), c"explorer_row_set_loaded", c"EXPLORER_IS_ROW(row)") {
        (*row).loaded = loaded;
    }
}

/// # Safety
/// `row` a row.
pub unsafe extern "C" fn explorer_row_set_bm_id(row: Row, id: c_uint) {
    if check(is_row(row), c"explorer_row_set_bm_id", c"EXPLORER_IS_ROW(row)") {
        (*row).bm_id = id;
    }
}

pub type ExplorerRowMatch = unsafe extern "C" fn(row: Row, data: *mut c_void) -> Gboolean;

/// # Safety
/// `from` a row, `matcher` a function.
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
pub unsafe extern "C" fn explorer_row_find_by_path(from: Row, path: *const c_char) -> Row {
    if path.is_null() {
        return null_mut();
    }
    explorer_row_find(from, match_path, path.cast_mut().cast())
}

pub use gobj::RowObj;

/// The safe API: a counted reference to a row, its fields as owned values,
/// its tree through the functions above (a live row satisfies their
/// contracts)
impl RowObj {
    /// The row behind a raw pointer (a new reference), None for NULL
    ///
    /// # Safety
    /// `p` NULL or a live row.
    pub unsafe fn from_raw(p: *mut ExplorerRow) -> Option<RowObj> {
        if p.is_null() {
            None
        } else {
            Some(::glib::translate::from_glib_none(p))
        }
    }

    /// The raw pointer, for the functions still taking one (valid while a
    /// reference to the row is held)
    pub fn as_raw(&self) -> *mut ExplorerRow {
        ::glib::translate::ToGlibPtr::to_glib_none(self).0
    }

    /// A new root (a container with no parent)
    pub fn new_root() -> RowObj {
        // SAFETY: a new row, its reference handed over
        unsafe { ::glib::translate::from_glib_full(explorer_row_new_root()) }
    }

    fn data(&self) -> &ExplorerRow {
        // SAFETY: the instance struct of a live row
        unsafe { &*self.as_raw() }
    }

    fn bytes_of(p: *const c_char) -> Vec<u8> {
        // SAFETY: the fields are C strings, never NULL while the row lives
        unsafe { glib::cstr(p) }.unwrap_or_default().to_vec()
    }

    fn text_of(p: *const c_char) -> String {
        String::from_utf8_lossy(&Self::bytes_of(p)).into_owned()
    }

    /// The type ("dir", "file", "bookmark"...)
    pub fn type_name(&self) -> String {
        Self::text_of(self.data().type_)
    }
    pub fn name(&self) -> String {
        Self::text_of(self.data().name)
    }
    pub fn name_bytes(&self) -> Vec<u8> {
        Self::bytes_of(self.data().name)
    }
    pub fn label(&self) -> String {
        Self::text_of(self.data().label)
    }
    pub fn path(&self) -> String {
        Self::text_of(self.data().path)
    }
    /// The path's bytes (a file name need not be UTF-8)
    pub fn path_bytes(&self) -> Vec<u8> {
        Self::bytes_of(self.data().path)
    }
    pub fn icon_name(&self) -> String {
        Self::text_of(self.data().icon_name)
    }
    /// The icon name's bytes (a file name need not be UTF-8)
    pub fn icon_name_bytes(&self) -> Vec<u8> {
        Self::bytes_of(self.data().icon_name)
    }
    pub fn glyph(&self) -> String {
        Self::text_of(self.data().glyph)
    }
    pub fn badge(&self) -> String {
        Self::text_of(self.data().badge)
    }
    pub fn loaded(&self) -> bool {
        self.data().loaded != 0
    }
    pub fn bm_id(&self) -> c_uint {
        self.data().bm_id
    }
    pub fn is_root(&self) -> bool {
        self.data().is_root != 0
    }
    /// Has a children store (expandable)
    pub fn is_container(&self) -> bool {
        !self.data().children.is_null()
    }

    /// Of type `type_`
    pub fn is(&self, type_: &str) -> bool {
        // SAFETY: a C string field of a live row
        unsafe { CStr::from_ptr(self.data().type_) }.to_bytes() == type_.as_bytes()
    }
    /// Its path is `path`
    pub fn path_is(&self, path: impl AsRef<[u8]>) -> bool {
        // SAFETY: a C string field of a live row
        unsafe { CStr::from_ptr(self.data().path) }.to_bytes() == path.as_ref()
    }

    fn set_text(&self, setter: unsafe extern "C" fn(Row, *const c_char), v: &[u8]) {
        let c = glib::cstring(v);
        // SAFETY: a live row, a C string; the setters of this module
        unsafe { setter(self.as_raw(), c.as_ptr()) }
    }
    pub fn set_label(&self, v: impl AsRef<[u8]>) {
        self.set_text(explorer_row_set_label, v.as_ref())
    }
    pub fn set_badge(&self, v: impl AsRef<[u8]>) {
        self.set_text(explorer_row_set_badge, v.as_ref())
    }
    pub fn set_icon_name(&self, v: impl AsRef<[u8]>) {
        self.set_text(explorer_row_set_icon_name, v.as_ref())
    }
    pub fn set_glyph(&self, v: impl AsRef<[u8]>) {
        self.set_text(explorer_row_set_glyph, v.as_ref())
    }
    pub fn set_loaded(&self, loaded: bool) {
        // SAFETY: a live row
        unsafe { explorer_row_set_loaded(self.as_raw(), loaded as Gboolean) }
    }
    pub fn set_bm_id(&self, id: c_uint) {
        // SAFETY: a live row
        unsafe { explorer_row_set_bm_id(self.as_raw(), id) }
    }

    pub fn n_children(&self) -> c_uint {
        // SAFETY: a live row
        unsafe { explorer_row_n_children(self.as_raw()) }
    }
    /// The child at `i` (None past the end)
    pub fn child(&self, i: c_uint) -> Option<RowObj> {
        // SAFETY: a live row; the child is held by its store
        unsafe { Self::from_raw(explorer_row_child(self.as_raw(), i)) }
    }
    /// The children, in order
    pub fn children(&self) -> Vec<RowObj> {
        (0..self.n_children()).filter_map(|i| self.child(i)).collect()
    }
    /// The children's store (None for a leaf)
    pub fn children_model(&self) -> Option<gio::ListStore> {
        let s = self.data().children;
        // SAFETY: the row's store, a new reference
        (!s.is_null()).then(|| unsafe { ::glib::translate::from_glib_none(s) })
    }
    /// The parent, None at the top level (the root is not a parent)
    pub fn parent(&self) -> Option<RowObj> {
        // SAFETY: a live row; its parent outlives it in the tree
        unsafe { Self::from_raw(explorer_row_get_parent(self.as_raw())) }
    }
    /// The parent, the root included
    pub fn parent_or_root(&self) -> Option<RowObj> {
        // SAFETY: the parent link of a live row (cleared when detached)
        unsafe { Self::from_raw(self.data().parent) }
    }
    /// Its position among its parent's children
    pub fn index(&self) -> Option<c_uint> {
        // SAFETY: a live row
        let i = unsafe { explorer_row_index(self.as_raw()) };
        (i >= 0).then_some(i as c_uint)
    }
    pub fn depth(&self) -> c_uint {
        // SAFETY: a live row
        unsafe { explorer_row_depth(self.as_raw()) }
    }
    /// `self` is `ancestor` or below it
    pub fn is_descendant(&self, ancestor: &RowObj) -> bool {
        // SAFETY: live rows
        unsafe { explorer_row_is_descendant(self.as_raw(), ancestor.as_raw()) != 0 }
    }

    fn insert_child(&self, position: c_uint, container: bool, type_: &str, name: &[u8], label: &[u8], path: &[u8]) -> Option<RowObj> {
        if !self.is_container() {
            return None;
        }
        let (t, n, l, p) = (glib::cstring(type_.as_bytes()), glib::cstring(name), glib::cstring(label), glib::cstring(path));
        // SAFETY: a live row, C strings; the new row is held by its store
        unsafe { Self::from_raw(insert_row(self.as_raw(), position, container as Gboolean, t.as_ptr(), n.as_ptr(), l.as_ptr(), p.as_ptr())) }
    }
    /// A new last child (a leaf); None when `self` is not a container
    pub fn append(&self, type_: &str, name: impl AsRef<[u8]>, label: impl AsRef<[u8]>, path: impl AsRef<[u8]>) -> Option<RowObj> {
        self.insert_child(c_uint::MAX, false, type_, name.as_ref(), label.as_ref(), path.as_ref())
    }
    /// A new last child that can have children
    pub fn append_container(&self, type_: &str, name: impl AsRef<[u8]>, label: impl AsRef<[u8]>, path: impl AsRef<[u8]>) -> Option<RowObj> {
        self.insert_child(c_uint::MAX, true, type_, name.as_ref(), label.as_ref(), path.as_ref())
    }
    /// A new child at `position` (clamped)
    pub fn insert(&self, position: c_uint, container: bool, type_: &str, name: impl AsRef<[u8]>, label: impl AsRef<[u8]>, path: impl AsRef<[u8]>) -> Option<RowObj> {
        self.insert_child(position, container, type_, name.as_ref(), label.as_ref(), path.as_ref())
    }
    /// A new row made for `self` but not added to it (see insert_rows());
    /// None when `self` is not a container
    pub fn new_child(&self, container: bool, type_: &str, name: impl AsRef<[u8]>, label: impl AsRef<[u8]>, path: impl AsRef<[u8]>) -> Option<RowObj> {
        if !self.is_container() {
            return None;
        }
        let (t, n, l, p) = (glib::cstring(type_.as_bytes()), glib::cstring(name.as_ref()), glib::cstring(label.as_ref()),
                            glib::cstring(path.as_ref()));
        // SAFETY: a live container row, C strings; the new row's reference
        // is handed over
        unsafe {
            let row = explorer_row_new_child(self.as_raw(), container as Gboolean, t.as_ptr(), n.as_ptr(), l.as_ptr(), p.as_ptr());
            (!row.is_null()).then(|| ::glib::translate::from_glib_full(row))
        }
    }
    /// Insert rows made by new_child() at `position` (clamped: c_uint::MAX
    /// appends), in one model change
    pub fn insert_rows(&self, position: c_uint, rows: &[RowObj]) {
        if rows.is_empty() {
            return;
        }
        use ::gio::prelude::*;
        const F: &CStr = c"explorer_row_insert_rows";
        let Some(store) = self.children_model() else {
            check(false, F, c"parent->children != NULL");
            return;
        };
        let parent = self.as_raw();
        if !check(rows.iter().all(|r| r.data().parent == parent), F,
                  c"((ExplorerRow*)g_ptr_array_index(rows, i))->parent == parent") {
            return;
        }
        let at = position.min(store.n_items());
        for (i, r) in rows.iter().enumerate() {
            // SAFETY: a field of a live row, written on the main thread
            unsafe { (*r.as_raw()).index_hint = at + i as c_uint };
        }
        store.splice(at, 0, rows);
    }
    /// Remove the child at `position`
    pub fn remove_at(&self, position: c_uint) {
        // SAFETY: a live row
        unsafe { explorer_row_remove_at(self.as_raw(), position) }
    }
    /// Remove every child
    pub fn remove_children(&self) {
        // SAFETY: a live row
        unsafe { explorer_row_remove_children(self.as_raw()) }
    }
    /// Remove the row from its parent
    pub fn remove(&self) {
        // SAFETY: a live row
        unsafe { explorer_row_remove(self.as_raw()) }
    }

    /// The first row below `self` (depth first) for which `matcher` holds
    pub fn find(&self, matcher: &mut dyn FnMut(&RowObj) -> bool) -> Option<RowObj> {
        for i in 0..self.n_children() {
            let Some(child) = self.child(i) else { continue };
            if matcher(&child) {
                return Some(child);
            }
            if let Some(found) = child.find(matcher) {
                return Some(found);
            }
        }
        None
    }
    /// The first row below `self` with this path
    pub fn find_by_path(&self, path: impl AsRef<[u8]>) -> Option<RowObj> {
        let path = path.as_ref();
        self.find(&mut |r| r.path_is(path))
    }

    /// Run `f` on "changed"
    pub fn connect_changed<F: Fn(&RowObj) + 'static>(&self, f: F) -> ::glib::SignalHandlerId {
        use ::glib::prelude::*;
        self.connect_local("changed", false, move |args| {
            if let Ok(row) = args[0].get::<RowObj>() {
                f(&row);
            }
            None
        })
    }
}
