//! What the files of the Jupyter notebook tab share (jupyter/ipynb_tab_private.rs):
//! the tab's structure, the run states, and the functions of the files still
//! in C. The Rust files of the tab call each other directly.

use crate::core::app_types::AppData;
use crate::glib::Gboolean;
use gtk4::ffi::GtkWidget;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::translate::ToGlibPtr;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::ffi::{c_char, c_uint, c_ulong, c_void, CStr};
use std::ptr::null_mut;

/// IpynbRunState
pub type IpynbRunState = std::ffi::c_int;
pub const IPYNB_RUN_NONE: IpynbRunState = 0;
pub const IPYNB_RUN_WAITING: IpynbRunState = 1;
pub const IPYNB_RUN_RUNNING: IpynbRunState = 2;
pub const IPYNB_RUN_OK: IpynbRunState = 3;
pub const IPYNB_RUN_ERROR: IpynbRunState = 4;

pub use crate::jupyter::ipynb_doc::{IPYNB_CELL_CODE, IPYNB_CELL_MARKDOWN, IPYNB_CELL_RAW};

pub use crate::jupyter::ipynb_doc::{IPYNB_FLAG_HEADING_COLLAPSED, IPYNB_FLAG_OUTPUTS_HIDDEN,
                                    IPYNB_FLAG_SOURCE_HIDDEN};

/// Of the name in the tab label
pub const IPYNB_TAB_MAX_CHARS: c_uint = 24;

/// The state of a notebook tab, owned by its page (IpynbPage): an Rc the
/// page keeps until it is finalized; its handlers hold a Weak
pub struct IpynbTab {
    pub app: Cell<*mut AppData>,
    /// The page (IpynbPage), gone once it is disposed
    pub root: Root,
    me: std::cell::OnceCell<std::rc::Weak<IpynbTab>>,
    pub tab_label: W<gtk4::Box>,
    pub label_text: W<gtk4::Label>,
    pub cells_box: W<gtk4::Box>,
    pub scroll: W<gtk4::ScrolledWindow>,
    pub info: W<gtk4::Label>,
    pub status: W<gtk4::Label>,
    pub undo_button: W<gtk4::Button>,
    pub views: Views,
    pub running: KeySet,
    pub editing: KeySet,
    pub doc: DocCell,
    pub path: Str,
    pub name: Str,
    pub dir: Str,
    pub deleted: std::cell::RefCell<Vec<crate::jupyter::ipynb_doc::IpynbCell>>,
    pub deleted_at: Cell<c_uint>,
    pub deleted_merged: Cell<c_uint>,
    pub current: Cell<c_uint>,
    pub anchor: Cell<c_uint>,
    pub extending: Cell<Gboolean>,
    pub save_source: Source,
    pub rebuild_source: Source,
    pub focus_after: Cell<c_uint>,
    pub scroll_keep: Cell<f64>,
    pub scroll_clock: std::cell::RefCell<Option<(gtk4::gdk::FrameClock, gtk4::glib::SignalHandlerId)>>,
    pub scroll_layouts: Cell<c_uint>,
    pub scroll_upper: Cell<f64>,
    pub dirty: Cell<Gboolean>,
    pub building: Cell<Gboolean>,
    pub closed: Cell<Gboolean>,
    pub kernel: std::cell::RefCell<Option<Rc<crate::jupyter::ipynb_kernel::IpynbKernel>>>,
    pub kernel_host: Str,
    pub kernel_python: Str,
    pub kernel_env: Str,
    pub kernel_error: Str,
    pub kernel_details: Str,
    pub kernel_button: W<gtk4::MenuButton>,
    pub kernel_state: W<gtk4::Label>,
    pub kernel_menu: W<gtk4::Box>,
    /// The listing of the kernels for the menu, while it runs
    pub list_cancel: std::cell::RefCell<Option<gtk4::gio::Cancellable>>,
    pub interrupt_button: W<gtk4::Button>,
    pub restart_button: W<gtk4::Button>,
    pub input_row: W<gtk4::Box>,
    pub input_prompt: W<gtk4::Label>,
    pub input_entry: W<gtk4::Entry>,
    pub input_password: W<gtk4::PasswordEntry>,
    pub clear_wait: Cell<c_uint>,
    pub stale: KeySet,
    pub refresh_source: Source,
    pub timings: std::cell::RefCell<std::collections::BTreeMap<c_uint, IpynbTiming>>,
    pub timing_source: Source,
    /// The completion state, owned here but known only to ipynb_complete
    pub complete: std::cell::RefCell<Option<Rc<dyn std::any::Any>>>,
    /// The tagbar, owned by its widget and known only to ipynb_tagbar
    pub tagbar: std::cell::RefCell<Option<std::rc::Weak<dyn std::any::Any>>>,
    pub chord_k: Cell<Gboolean>,
}

impl IpynbTab {
    /// A tab with every field empty, in no page yet
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        IpynbTab {
            app: Cell::new(null_mut()),
            root: Root::default(),
            me: std::cell::OnceCell::new(),
            tab_label: W::default(),
            label_text: W::default(),
            cells_box: W::default(),
            scroll: W::default(),
            info: W::default(),
            status: W::default(),
            undo_button: W::default(),
            views: Views::default(),
            running: KeySet::default(),
            editing: KeySet::default(),
            doc: DocCell::default(),
            path: Str::default(),
            name: Str::default(),
            dir: Str::default(),
            deleted: Default::default(),
            deleted_at: Cell::new(0),
            deleted_merged: Cell::new(0),
            current: Cell::new(0),
            anchor: Cell::new(0),
            extending: Cell::new(0),
            save_source: Source::default(),
            rebuild_source: Default::default(),
            focus_after: Cell::new(0),
            scroll_keep: Cell::new(0.0),
            scroll_clock: Default::default(),
            scroll_layouts: Cell::new(0),
            scroll_upper: Cell::new(0.0),
            dirty: Cell::new(0),
            building: Cell::new(0),
            closed: Cell::new(0),
            kernel: Default::default(),
            kernel_host: Str::default(),
            kernel_python: Str::default(),
            kernel_env: Str::default(),
            kernel_error: Str::default(),
            kernel_details: Str::default(),
            kernel_button: W::default(),
            kernel_state: W::default(),
            kernel_menu: W::default(),
            list_cancel: Default::default(),
            interrupt_button: W::default(),
            restart_button: W::default(),
            input_row: W::default(),
            input_prompt: W::default(),
            input_entry: W::default(),
            input_password: W::default(),
            clear_wait: Cell::new(0),
            stale: KeySet::default(),
            refresh_source: Default::default(),
            timings: Default::default(),
            timing_source: Default::default(),
            complete: Default::default(),
            tagbar: Default::default(),
            chord_k: Cell::new(0),
        }
    }
}

/// A widget of the tab, set when the tab is built and held until the tab
/// goes (or another one takes its place)
pub struct W<T>(std::cell::RefCell<Option<T>>);

impl<T> Default for W<T> {
    fn default() -> Self {
        W(std::cell::RefCell::new(None))
    }
}

impl<T: IsA<gtk4::Widget>> W<T> {
    /// The widget (the tab is built)
    pub fn w(&self) -> T {
        self.opt().expect("widget of the tab not built")
    }

    /// The widget, None before it is built
    pub fn opt(&self) -> Option<T> {
        self.0.borrow().clone()
    }

    pub fn put(&self, w: &T) {
        self.0.replace(Some(w.clone()));
    }

    /// The widget for the callers still on raw widgets (NULL before it is
    /// built), held by the tab
    pub fn get(&self) -> *mut GtkWidget {
        self.0.borrow().as_ref().map_or(null_mut(), |w| w.upcast_ref::<gtk4::Widget>().to_glib_none().0)
    }

    /// Set from a raw widget, floating or not (held from now on)
    ///
    /// # Safety
    /// `w` is a widget of type T.
    pub unsafe fn set(&self, w: *mut GtkWidget) {
        let widget: gtk4::Widget = gtk4::glib::translate::from_glib_none(w);
        self.put(&widget.downcast::<T>().expect("widget of the tab of another type"));
    }
}

/// The page of the tab, not held (it holds the tab)
#[derive(Default)]
pub struct Root(gtk4::glib::WeakRef<gtk4::Widget>);

impl Root {
    pub fn widget(&self) -> Option<gtk4::Widget> {
        self.0.upgrade()
    }

    /// The page for the callers still on raw widgets (NULL once disposed),
    /// alive as long as the tab is used from it
    pub fn get(&self) -> *mut GtkWidget {
        self.0.upgrade().map_or(null_mut(), |w| w.to_glib_none().0)
    }
}

/// A main loop source of the tab (a timeout, an idle), or none
#[derive(Default)]
pub struct Source(std::cell::RefCell<Option<gtk4::glib::SourceId>>);

impl Source {
    /// Its id, 0 for none
    pub fn get(&self) -> c_uint {
        self.0.borrow().as_ref().map_or(0, |id| id.as_raw())
    }

    pub fn is_set(&self) -> bool {
        self.0.borrow().is_some()
    }

    /// The source to remove when it is replaced or the tab goes
    pub fn set(&self, id: gtk4::glib::SourceId) {
        self.remove();
        self.0.replace(Some(id));
    }

    /// Removed from the main loop
    pub fn remove(&self) {
        let id = self.0.take();
        if let Some(id) = id {
            id.remove();
        }
    }

    /// Forgotten: the source is ending (its callback returns Break)
    pub fn forget(&self) {
        self.0.take();
    }
}

impl IpynbTab {
    /// The status bar's message, as an error or not
    pub fn set_status(&self, text: &str, error: bool) {
        let Some(status) = self.status.opt() else { return };
        status.set_text(text);
        if error {
            status.add_css_class("ipynb-error");
        } else {
            status.remove_css_class("ipynb-error");
        }
    }

    /// The application (step 6: still a raw AppData)
    pub fn app(&self) -> *mut AppData {
        self.app.get()
    }

    /// The application's window (for its dialogs)
    pub fn window(&self) -> Option<gtk4::Window> {
        app_window(self.app.get())
    }

    /// The tab for the handlers, which must not keep it alive
    pub fn weak(&self) -> std::rc::Weak<IpynbTab> {
        self.me.get().cloned().unwrap_or_default()
    }
}

/// The window of the application app (NULL: none)
pub fn app_window(app: *mut AppData) -> Option<gtk4::Window> {
    if app.is_null() {
        return None;
    }
    // SAFETY: the application outlives its tabs; its window is NULL or a
    // live GtkWindow (step 6: AppData still raw)
    unsafe { crate::widgets::dialog::window_of((*app).window).map(|w| (*w).clone()) }
}

/// The notebook of the tab, owned by it
#[derive(Default)]
pub struct DocCell(std::cell::RefCell<Option<Box<crate::jupyter::ipynb_doc::IpynbDoc>>>);

impl DocCell {
    /// The notebook for the callers still on the C API of ipynb_doc (NULL
    /// before it is set); not used while borrowed
    pub fn get(&self) -> *mut c_void {
        // SAFETY: only a pointer to the boxed notebook is made, no reference
        unsafe { (*self.0.as_ptr()).as_deref_mut().map_or(null_mut(), |d| std::ptr::from_mut(d).cast()) }
    }

    /// Set to the notebook d (taken; NULL: none)
    ///
    /// # Safety
    /// `d` is NULL or an IpynbDoc of ipynb_doc_parse() or ipynb_doc_new().
    pub unsafe fn set(&self, d: *mut c_void) {
        let doc = if d.is_null() { None } else { Some(Box::from_raw(d.cast())) };
        drop(self.0.replace(doc));
    }

    pub fn put(&self, d: Box<crate::jupyter::ipynb_doc::IpynbDoc>) {
        drop(self.0.replace(Some(d)));
    }

    /// The notebook, borrowed for reading (never across a call into GTK)
    pub fn borrow(&self) -> std::cell::Ref<'_, crate::jupyter::ipynb_doc::IpynbDoc> {
        std::cell::Ref::map(self.0.borrow(), |d| &**d.as_ref().expect("the tab has a notebook"))
    }

    /// The notebook, borrowed for a change (never across a call into GTK)
    pub fn borrow_mut(&self) -> std::cell::RefMut<'_, crate::jupyter::ipynb_doc::IpynbDoc> {
        std::cell::RefMut::map(self.0.borrow_mut(), |d| &mut **d.as_mut().expect("the tab has a notebook"))
    }
}

/// A text of the tab (a path, a name...), or none
#[derive(Default)]
pub struct Str(std::cell::RefCell<Option<std::ffi::CString>>);

impl Str {
    /// The text for the callers still on C strings: NULL for none, valid
    /// until the text is set again
    pub fn get(&self) -> *mut c_char {
        self.0.borrow().as_ref().map_or(null_mut(), |s| s.as_ptr().cast_mut())
    }

    pub fn string(&self) -> Option<String> {
        self.0.borrow().as_ref().map(|s| s.to_string_lossy().into_owned())
    }

    /// The text as it is (not made UTF-8)
    pub fn bytes(&self) -> Option<Vec<u8>> {
        self.0.borrow().as_ref().map(|s| s.as_bytes().to_vec())
    }

    pub fn put_bytes(&self, text: Option<&[u8]>) {
        self.0.replace(text.map(crate::glib::cstring));
    }

    pub fn is_none(&self) -> bool {
        self.0.borrow().is_none()
    }

    pub fn put(&self, text: Option<&str>) {
        self.0.replace(text.map(|s| std::ffi::CString::new(s.replace('\0', "")).unwrap_or_default()));
    }

    /// Set to a copy of the C string s (NULL: none)
    ///
    /// # Safety
    /// `s` is NULL or a C string.
    pub unsafe fn set_c(&self, s: *const c_char) {
        self.0.replace(if s.is_null() { None } else { Some(std::ffi::CStr::from_ptr(s).to_owned()) });
    }

    /// Set to the string s of GLib (NULL: none), taken and freed
    ///
    /// # Safety
    /// `s` is NULL or a string of g_malloc().
    pub unsafe fn set(&self, s: *mut c_char) {
        self.set_c(s);
        gl::g_free(s.cast());
    }
}

/// The last run of a cell (t->timings)
#[derive(Clone, Copy, Default)]
pub struct IpynbTiming {
    pub start: i64,    // monotonic, microseconds
    pub took: i64,     // microseconds, or -1 while it runs
    pub failed: bool,  // ended with an error (or the kernel stopped)
}

/// Cells by ipynb_doc_cell_key()
#[derive(Default)]
pub struct KeySet(std::cell::RefCell<std::collections::BTreeSet<c_uint>>);

impl KeySet {
    pub fn contains(&self, key: c_uint) -> bool {
        self.0.borrow().contains(&key)
    }

    pub fn add(&self, key: c_uint) {
        self.0.borrow_mut().insert(key);
    }

    pub fn remove(&self, key: c_uint) {
        self.0.borrow_mut().remove(&key);
    }

    pub fn len(&self) -> usize {
        self.0.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.borrow().is_empty()
    }

    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    /// The keys, emptied (taken)
    pub fn take(&self) -> Vec<c_uint> {
        std::mem::take(&mut *self.0.borrow_mut()).into_iter().collect()
    }

    pub fn keys(&self) -> Vec<c_uint> {
        self.0.borrow().iter().copied().collect()
    }
}

/// The source views of the cells (or their rendered views), by index
#[derive(Default)]
pub struct Views(std::cell::RefCell<Vec<(gtk4::Widget, Rc<CellFold>, CellParts)>>);

impl Views {
    pub fn len(&self) -> c_uint {
        self.0.borrow().len() as c_uint
    }

    pub fn is_empty(&self) -> bool {
        self.0.borrow().is_empty()
    }

    /// The view at index, None past the end
    pub fn at(&self, index: usize) -> Option<gtk4::Widget> {
        self.0.borrow().get(index).map(|(v, _, _)| v.clone())
    }

    /// The folding widgets of the cell at index (ipynb_fold.rs)
    pub fn fold(&self, index: c_uint) -> Option<Rc<CellFold>> {
        self.0.borrow().get(index as usize).map(|(_, f, _)| f.clone())
    }

    /// The parts of the cell at index shown again after a run
    /// (ipynb_tab_cells.rs)
    pub fn parts(&self, index: c_uint) -> Option<CellParts> {
        self.0.borrow().get(index as usize).map(|(_, _, p)| p.clone())
    }

    pub fn set_parts(&self, index: c_uint, parts: CellParts) {
        if let Some(entry) = self.0.borrow_mut().get_mut(index as usize) {
            entry.2 = parts;
        }
    }

    /// The view at index for the callers still on raw widgets (held by the
    /// tab), NULL past the end
    pub fn raw(&self, index: usize) -> *mut GtkWidget {
        self.0.borrow().get(index).map_or(null_mut(), |(w, _, _)| w.to_glib_none().0)
    }

    /// The index of view, if it is one
    pub fn index_of(&self, view: &gtk4::Widget) -> Option<usize> {
        self.0.borrow().iter().position(|(v, _, _)| v == view)
    }

    pub fn push(&self, view: &gtk4::Widget) {
        self.0.borrow_mut().push((view.clone(), Rc::default(), CellParts::default()));
    }

    pub fn clear(&self) {
        let old = std::mem::take(&mut *self.0.borrow_mut());
        drop(old); // let go once not borrowed
    }
}

/// The view of the cell at index (t->views), NULL past the end
pub unsafe fn view_index(t: &IpynbTab, index: c_uint) -> *mut GtkWidget {
    let t = std::ptr::from_ref(t);
    (*t).views.raw(index as usize)
}

pub unsafe fn n_views(t: &IpynbTab) -> c_uint {
    let t = std::ptr::from_ref(t);
    (*t).views.len()
}

/// g_signal_connect() of a handler of any signature
pub unsafe fn connect<F: Copy>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) -> c_ulong {
    assert!(std::mem::size_of::<F>() == std::mem::size_of::<unsafe extern "C" fn()>());
    let h = std::mem::transmute_copy::<F, unsafe extern "C" fn()>(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(h), data, None, 0)
}


/// G_TYPE_CHECK_INSTANCE_TYPE()
pub unsafe fn is_a(object: *mut c_void, gtype: gl::GType) -> bool {
    !object.is_null() && gobject::g_type_check_instance_is_a(object.cast(), gtype) != 0
}

pub unsafe fn get_data(object: *mut c_void, key: &CStr) -> *mut c_void {
    gobject::g_object_get_data(object.cast(), key.as_ptr())
}


pub use crate::jupyter::ipynb_fold::ipynb_fold_step;
use crate::jupyter::ipynb_fold::CellFold;
use crate::jupyter::ipynb_tab_cells::CellParts;
pub use crate::jupyter::ipynb_save::{ipynb_save_as, ipynb_tab_mark_changed, ipynb_tab_save_now};
pub use crate::jupyter::ipynb_select::{
    ipynb_select_clear, ipynb_select_copy, ipynb_select_count_at, ipynb_select_cut, ipynb_select_delete,
    ipynb_select_merge, ipynb_select_move, ipynb_select_paste, ipynb_select_undo_delete,
};

pub use crate::jupyter::ipynb_tab::{ipynb_tab_find_path, ipynb_tab_set_status, ipynb_tab_update_info};
pub use crate::jupyter::ipynb_tab_cells::{
    ipynb_tab_focus_cell, ipynb_tab_insert_cell, ipynb_tab_queue_rebuild, ipynb_tab_rebuild_cells, ipynb_tab_refresh_cell,
    ipynb_tab_refresh_time, ipynb_tab_render_cell, ipynb_tab_track_focus,
};

pub use crate::jupyter::ipynb_run::{ipynb_run_bar, ipynb_run_from, ipynb_run_range};

mod imp {
    use super::IpynbTab;
    use gtk4::glib;
    use gtk4::subclass::prelude::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// The page of a notebook tab: a vertical box holding its tab's state
    #[derive(Default)]
    pub struct IpynbPage {
        pub tab: RefCell<Option<Rc<IpynbTab>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for IpynbPage {
        const NAME: &'static str = "LookinIpynbPage";
        type Type = super::IpynbPage;
        type ParentType = gtk4::Box;
    }

    impl ObjectImpl for IpynbPage {}
    impl WidgetImpl for IpynbPage {}
    impl BoxImpl for IpynbPage {}
}

gtk4::glib::wrapper! {
    /// The root of a notebook tab (a vertical GtkBox), owner of its IpynbTab
    pub struct IpynbPage(ObjectSubclass<imp::IpynbPage>)
        @extends gtk4::Box, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget, gtk4::Orientable;
}

impl IpynbPage {
    /// A new page owning tab (t->root set to it)
    pub fn new(tab: Rc<IpynbTab>) -> Self {
        let page: IpynbPage = gtk4::glib::Object::builder().property("orientation", gtk4::Orientation::Vertical).build();
        tab.root.0.set(Some(page.upcast_ref::<gtk4::Widget>()));
        let _ = tab.me.set(Rc::downgrade(&tab));
        page.imp().tab.replace(Some(tab));
        page
    }

    /// The tab of the page (None once finalizing)
    pub fn tab(&self) -> Option<Rc<IpynbTab>> {
        self.imp().tab.borrow().clone()
    }
}

/// The tab of a notebook page, or None
pub fn tab_of_widget(page: &gtk4::Widget) -> Option<Rc<IpynbTab>> {
    page.downcast_ref::<IpynbPage>().and_then(IpynbPage::tab)
}

/// A new page owning tab, floating as gtk_box_new() returns it (for the
/// callers still on raw widgets: its first parent sinks it)
pub fn ipynb_page_new_floating(tab: Rc<IpynbTab>) -> *mut GtkWidget {
    let page = IpynbPage::new(tab);
    let ptr: *mut gobject::GObject = gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(page.upcast::<gtk4::glib::Object>());
    // SAFETY: the reference just taken from the page, given to its first
    // parent (as the floating reference of gtk_box_new())
    unsafe { gobject::g_object_force_floating(ptr) };
    ptr.cast()
}

/// The tab of a notebook page, or NULL (raw callers)
///
/// # Safety
/// `root` is NULL or a GObject.
pub unsafe fn tab_of_raw(root: *mut GtkWidget) -> *mut IpynbTab {
    if root.is_null() {
        return null_mut();
    }
    let w: gtk4::glib::translate::Borrowed<gtk4::Widget> = gtk4::glib::translate::from_glib_borrow(root);
    match tab_of_widget(&w) {
        // Owned by the page, alive while it is
        Some(t) => Rc::as_ptr(&t) as *mut IpynbTab,
        None => null_mut(),
    }
}

impl Drop for IpynbTab {
    fn drop(&mut self) {
        crate::jupyter::ipynb_tab::tab_free(self)
    }
}
