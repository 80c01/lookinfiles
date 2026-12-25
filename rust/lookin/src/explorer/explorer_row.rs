//! Explorer tree rows (explorer/explorer_row.rs): the GObject type
//! ExplorerRow, its "changed" signal, and the tree it makes (children in a
//! GListStore, parent links, lookup).
#![forbid(unsafe_code)]

use ::glib::subclass::prelude::*;
use gio::prelude::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::{c_uint, CStr};
use std::rc::Rc;

/// A text of a row, None for "". A folder of 100 000 files has as many
/// rows, so "" takes no memory, and the name is shared by the texts equal
/// to it (the label and the icon name of a file).
type Text = Option<Rc<[u8]>>;

#[derive(Default)]
struct Texts {
    name: Text, // set once, when the row is made
    label: Text,
    icon_name: Text,
    path: Text,
    marks: Option<Box<Marks>>, // None for most files: less memory
}

/// The texts few rows have
#[derive(Default)]
struct Marks {
    glyph: Text,
    badge: Text,
}

impl Texts {
    /// value as a text of this row
    fn text(&self, value: &[u8]) -> Text {
        if value.is_empty() {
            None
        } else if self.name.as_deref() == Some(value) {
            self.name.clone()
        } else {
            Some(value.into())
        }
    }
}

/// The container its children point to: one weak reference for all of them
/// (GLib keeps those of an object in a list), so a parent gone, its
/// children held by a view, is no parent any more
type Owner = Rc<::glib::WeakRef<RowObj>>;

struct Children {
    store: gio::ListStore,
    owner: Owner,
}

mod imp {
    use super::*;
    use ::glib::subclass::Signal;
    use std::sync::OnceLock;

    pub struct Row {
        pub(super) type_: Cell<&'static str>,
        pub(super) texts: RefCell<Texts>,
        pub(super) loaded: Cell<bool>,
        pub(super) is_root: Cell<bool>,
        pub(super) bm_id: Cell<c_uint>,
        /// The last known position among the parent's children
        pub(super) index_hint: Cell<c_uint>,
        pub(super) parent: RefCell<Option<Owner>>,
        pub(super) children: OnceCell<Children>,
    }

    impl Default for Row {
        fn default() -> Self {
            Row {
                type_: Cell::new(""),
                texts: RefCell::default(),
                loaded: Cell::new(true),
                is_root: Cell::new(false),
                bm_id: Cell::new(0),
                index_hint: Cell::new(0),
                parent: RefCell::new(None),
                children: OnceCell::new(),
            }
        }
    }

    #[::glib::object_subclass]
    impl ObjectSubclass for Row {
        const NAME: &'static str = "ExplorerRow";
        type Type = RowObj;
    }

    impl ObjectImpl for Row {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("changed").run_last().build()])
        }
    }
}

::glib::wrapper! {
    /// A row of the explorer
    pub struct RowObj(ObjectSubclass<imp::Row>);
}

/// g_return_val_if_fail(): false after the critical warning
fn check(ok: bool, function: &CStr, expression: &CStr) -> bool {
    if !ok {
        crate::glib::return_if_fail_warning(function, expression);
    }
    ok
}

fn bytes(t: &Text) -> &[u8] {
    t.as_deref().unwrap_or_default()
}

fn text(t: &Text) -> String {
    String::from_utf8_lossy(bytes(t)).into_owned()
}

impl RowObj {
    /// A new root (a container with no parent)
    pub fn new_root() -> RowObj {
        let root: RowObj = ::glib::Object::new();
        root.imp().is_root.set(true);
        root.make_container();
        root
    }

    fn make_container(&self) {
        let owner = Rc::new(self.downgrade());
        self.imp().children.get_or_init(|| Children { store: gio::ListStore::new::<RowObj>(), owner });
    }

    fn store(&self) -> Option<&gio::ListStore> {
        self.imp().children.get().map(|c| &c.store)
    }

    /// The type ("dir", "file", "bookmark"...)
    pub fn type_name(&self) -> String {
        self.imp().type_.get().to_string()
    }
    pub fn name(&self) -> String {
        text(&self.imp().texts.borrow().name)
    }
    pub fn name_bytes(&self) -> Vec<u8> {
        bytes(&self.imp().texts.borrow().name).to_vec()
    }
    pub fn label(&self) -> String {
        text(&self.imp().texts.borrow().label)
    }
    pub fn path(&self) -> String {
        text(&self.imp().texts.borrow().path)
    }
    /// The path's bytes (a file name need not be UTF-8)
    pub fn path_bytes(&self) -> Vec<u8> {
        bytes(&self.imp().texts.borrow().path).to_vec()
    }
    pub fn icon_name(&self) -> String {
        text(&self.imp().texts.borrow().icon_name)
    }
    /// The icon name's bytes (a file name need not be UTF-8)
    pub fn icon_name_bytes(&self) -> Vec<u8> {
        bytes(&self.imp().texts.borrow().icon_name).to_vec()
    }
    pub fn glyph(&self) -> String {
        self.imp().texts.borrow().marks.as_ref().map_or_else(String::new, |m| text(&m.glyph))
    }
    pub fn badge(&self) -> String {
        self.imp().texts.borrow().marks.as_ref().map_or_else(String::new, |m| text(&m.badge))
    }
    pub fn loaded(&self) -> bool {
        self.imp().loaded.get()
    }
    pub fn bm_id(&self) -> c_uint {
        self.imp().bm_id.get()
    }
    pub fn is_root(&self) -> bool {
        self.imp().is_root.get()
    }
    /// Has a children store (expandable)
    pub fn is_container(&self) -> bool {
        self.store().is_some()
    }

    /// Of type `type_`
    pub fn is(&self, type_: &str) -> bool {
        self.imp().type_.get() == type_
    }
    /// Its path is `path`
    pub fn path_is(&self, path: impl AsRef<[u8]>) -> bool {
        bytes(&self.imp().texts.borrow().path) == path.as_ref()
    }

    /// Set the text `field` picks; "changed" when it changed
    fn set_text(&self, field: fn(&mut Texts) -> &mut Text, value: &[u8]) {
        {
            let mut texts = self.imp().texts.borrow_mut();
            if bytes(field(&mut texts)) == value {
                return;
            }
            let new = texts.text(value);
            *field(&mut texts) = new;
        }
        self.emit_by_name::<()>("changed", &[]);
    }
    /// set_text() of a text of the marks, made for the first one set
    fn set_mark(&self, field: fn(&mut Marks) -> &mut Text, value: &[u8]) {
        {
            let mut texts = self.imp().texts.borrow_mut();
            if texts.marks.as_mut().map_or(value.is_empty(), |m| bytes(field(m)) == value) {
                return;
            }
            let new = texts.text(value);
            *field(texts.marks.get_or_insert_with(Box::default)) = new;
        }
        self.emit_by_name::<()>("changed", &[]);
    }
    pub fn set_label(&self, v: impl AsRef<[u8]>) {
        self.set_text(|t| &mut t.label, v.as_ref());
    }
    pub fn set_badge(&self, v: impl AsRef<[u8]>) {
        self.set_mark(|m| &mut m.badge, v.as_ref());
    }
    pub fn set_icon_name(&self, v: impl AsRef<[u8]>) {
        self.set_text(|t| &mut t.icon_name, v.as_ref());
    }
    pub fn set_glyph(&self, v: impl AsRef<[u8]>) {
        self.set_mark(|m| &mut m.glyph, v.as_ref());
    }
    pub fn set_loaded(&self, loaded: bool) {
        self.imp().loaded.set(loaded);
    }
    pub fn set_bm_id(&self, id: c_uint) {
        self.imp().bm_id.set(id);
    }

    pub fn n_children(&self) -> c_uint {
        self.store().map_or(0, |s| s.n_items())
    }
    /// The child at `i` (None past the end)
    pub fn child(&self, i: c_uint) -> Option<RowObj> {
        let child = self.store()?.item(i).and_downcast::<RowObj>()?;
        child.imp().index_hint.set(i); // a loop over the children keeps the hints true
        Some(child)
    }
    /// The children, in order
    pub fn children(&self) -> Vec<RowObj> {
        (0..self.n_children()).filter_map(|i| self.child(i)).collect()
    }
    /// The children's store (None for a leaf)
    pub fn children_model(&self) -> Option<gio::ListStore> {
        self.store().cloned()
    }
    /// The parent, None at the top level (the root is not a parent)
    pub fn parent(&self) -> Option<RowObj> {
        self.parent_or_root().filter(|p| !p.is_root())
    }
    /// The parent, the root included
    pub fn parent_or_root(&self) -> Option<RowObj> {
        self.imp().parent.borrow().as_ref()?.upgrade()
    }
    fn detach(&self) {
        self.imp().parent.replace(None);
    }
    /// Its position among its parent's children
    pub fn index(&self) -> Option<c_uint> {
        let parent = self.parent_or_root()?;
        let store = parent.store()?;
        // The last known position first (a lookup), the linear search only
        // when rows were inserted or removed before it since
        let hint = self.imp().index_hint.get();
        if store.item(hint).is_some_and(|o| o == *self.upcast_ref::<::glib::Object>()) {
            return Some(hint);
        }
        let position = store.find(self)?;
        self.imp().index_hint.set(position);
        Some(position)
    }
    pub fn depth(&self) -> c_uint {
        let mut depth = 0;
        let mut row = Some(self.clone());
        while let Some(r) = row.filter(|r| !r.is_root()) {
            depth += 1;
            row = r.parent_or_root();
        }
        depth
    }
    /// `self` is `ancestor` or below it
    pub fn is_descendant(&self, ancestor: &RowObj) -> bool {
        let mut row = Some(self.clone());
        while let Some(r) = row {
            if r == *ancestor {
                return true;
            }
            row = r.parent_or_root();
        }
        false
    }

    /// A new last child (a leaf); None when `self` is not a container
    pub fn append(
        &self,
        type_: &'static str,
        name: impl AsRef<[u8]>,
        label: impl AsRef<[u8]>,
        path: impl AsRef<[u8]>,
    ) -> Option<RowObj> {
        self.insert(c_uint::MAX, false, type_, name, label, path)
    }
    /// A new last child that can have children
    pub fn append_container(
        &self,
        type_: &'static str,
        name: impl AsRef<[u8]>,
        label: impl AsRef<[u8]>,
        path: impl AsRef<[u8]>,
    ) -> Option<RowObj> {
        self.insert(c_uint::MAX, true, type_, name, label, path)
    }
    /// A new child at `position` (clamped)
    pub fn insert(
        &self,
        position: c_uint,
        container: bool,
        type_: &'static str,
        name: impl AsRef<[u8]>,
        label: impl AsRef<[u8]>,
        path: impl AsRef<[u8]>,
    ) -> Option<RowObj> {
        let row = self.new_child(container, type_, name, label, path)?;
        let store = self.store()?;
        let at = position.min(store.n_items());
        row.imp().index_hint.set(at);
        store.insert(at, &row);
        Some(row)
    }
    /// A new row made for `self` but not added to it (see insert_rows());
    /// None when `self` is not a container
    pub fn new_child(
        &self,
        container: bool,
        type_: &'static str,
        name: impl AsRef<[u8]>,
        label: impl AsRef<[u8]>,
        path: impl AsRef<[u8]>,
    ) -> Option<RowObj> {
        let owner = self.imp().children.get()?.owner.clone();
        let row: RowObj = ::glib::Object::new();
        let imp = row.imp();
        {
            let mut texts = imp.texts.borrow_mut();
            texts.name = texts.text(name.as_ref()); // first: the others may share it
            texts.label = texts.text(label.as_ref());
            texts.path = texts.text(path.as_ref());
        }
        imp.type_.set(type_);
        imp.parent.replace(Some(owner));
        if container {
            // Before insertion: the view checks once whether a new row can expand
            row.make_container();
        }
        Some(row)
    }
    /// Insert rows made by new_child() at `position` (clamped: c_uint::MAX
    /// appends), in one model change
    pub fn insert_rows(&self, position: c_uint, rows: &[RowObj]) {
        if rows.is_empty() {
            return;
        }
        const F: &CStr = c"explorer_row_insert_rows";
        let Some(children) = self.imp().children.get() else {
            check(false, F, c"parent->children != NULL");
            return;
        };
        let ours = |r: &RowObj| r.imp().parent.borrow().as_ref().is_some_and(|p| Rc::ptr_eq(p, &children.owner));
        if !check(rows.iter().all(ours), F, c"((ExplorerRow*)g_ptr_array_index(rows, i))->parent == parent") {
            return;
        }
        let at = position.min(children.store.n_items());
        for (i, r) in rows.iter().enumerate() {
            r.imp().index_hint.set(at + i as c_uint);
        }
        children.store.splice(at, 0, rows);
    }
    /// Remove the child at `position`
    pub fn remove_at(&self, position: c_uint) {
        if let (Some(store), Some(child)) = (self.store(), self.child(position)) {
            child.detach();
            store.remove(position);
        }
    }
    /// Remove every child
    pub fn remove_children(&self) {
        if let Some(store) = self.store() {
            self.children().iter().for_each(RowObj::detach);
            store.remove_all();
        }
    }
    /// Remove the row from its parent
    pub fn remove(&self) {
        if let (Some(parent), Some(position)) = (self.parent_or_root(), self.index()) {
            parent.remove_at(position);
        }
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
        self.connect_local("changed", false, move |args| {
            if let Ok(row) = args[0].get::<RowObj>() {
                f(&row);
            }
            None
        })
    }
}
