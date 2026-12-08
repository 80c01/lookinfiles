//! A tagbar beside some content (src/widgets/outline_pane.h,
//! docs/code-nav.md): a resizable pane listing an outline
//! (code_outline_tree), symbols grouped by kind or in file order, or
//! headings nested by level. The owner gives the entries and the line of
//! its cursor; the pane builds the tree, keeps the rows the user collapsed,
//! follows the cursor and calls back to go to an entry. The list takes the
//! navigation keys of the owner's mode, and searches the names in a bar
//! (outline_search.rs).
//!
//! Written on the C API of GTK, as the C was; a row's item is a GObject
//! type of its own (OutlineItem), its data read through a raw pointer.

use super::outline_keys::{on_list_focus_enter, on_list_key, on_search_changed, on_search_key, search_close};
use crate::code::code_outline_tree::{code_outline_entry_at_line, code_outline_group_label, code_outline_tree,
                                     CodeOutlineEntry, CodeOutlineNode};
use crate::code::code_symbol::code_symbol_kind_name;
use crate::explorer::nav_keys;
use crate::gettext::{tr, tr_static};
use crate::theme::icons::{icon_button_new, icon_button_set_content};
use crate::widgets::panels::paned_use_thin_handle;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib, IntoGlibPtr};
use gtk4::glib::prelude::*;
use gtk4::glib::subclass::prelude::*;
use std::cell::UnsafeCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const DEFAULT_WIDTH: c_int = 180;
const MIN_WIDTH: c_int = 120;

/// CodeOutlineSort
const BY_KIND: c_int = 0;
const BY_LINE: c_int = 1;

/// CodeSymbolKind
const SYM_FUNCTION: c_int = 0;
const SYM_METHOD: c_int = 1;
const SYM_MACRO: c_int = 2;
const SYM_TYPE: c_int = 3;
const SYM_CLASS: c_int = 4;
const SYM_VARIABLE: c_int = 5;
const SYM_CONSTANT: c_int = 6;
const SYM_FIELD: c_int = 7;
const SYM_MODULE: c_int = 8;
const SYM_TARGET: c_int = 9;
const SYM_LABEL: c_int = 10;
const SYM_REFERENCE: c_int = 11;

// --- One row: a group of symbols or an entry -------------------------------

pub(super) struct ItemData {
    pub name: *mut c_char,
    pub detail: *mut c_char, // or NULL
    pub key: *mut c_char,    // path of names, to keep a row collapsed across refreshes
    pub group: bool,
    pub kind: c_int,  // of the symbol, or of a group's symbols
    pub level: c_int, // heading level, 0 for a symbol
    pub declaration: bool,
    pub entry: c_int,                   // index in the entries, -1 for a group
    pub children: *mut gio::GListStore, // OutlineItem*, or NULL
}

impl Default for ItemData {
    fn default() -> Self {
        ItemData { name: null_mut(), detail: null_mut(), key: null_mut(), group: false, kind: 0, level: 0,
                   declaration: false, entry: -1, children: null_mut() }
    }
}

impl Drop for ItemData {
    fn drop(&mut self) {
        // SAFETY: strings of g_strdup(), a reference to the store
        unsafe {
            gffi::g_free(self.name.cast());
            gffi::g_free(self.detail.cast());
            gffi::g_free(self.key.cast());
            if !self.children.is_null() {
                gobject::g_object_unref(self.children.cast());
            }
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct OutlineItem {
        pub(in crate::widgets) d: UnsafeCell<ItemData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for OutlineItem {
        const NAME: &'static str = "OutlineItem";
        type Type = super::OutlineItem;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for OutlineItem {}
}

glib::wrapper! {
    pub struct OutlineItem(ObjectSubclass<imp::OutlineItem>);
}

/// An OutlineItem as a pointer (a reference held by its owner)
pub(super) type Item = *mut gobject::GObject;

/// The data of an item (alive as long as it)
pub(super) unsafe fn item_of(it: Item) -> *mut ItemData {
    let obj: Borrowed<OutlineItem> = from_glib_borrow(it as *mut <OutlineItem as ObjectType>::GlibType);
    obj.imp().d.get()
}

fn item_type() -> gffi::GType {
    OutlineItem::static_type().into_glib()
}

unsafe fn store_of(nodes: *const crate::glib::GPtrArray, entries: *const crate::glib::GPtrArray, parent_key: &CStr)
                   -> *mut gio::GListStore {
    let store = gio::g_list_store_new(item_type());
    for i in 0..(*nodes).len {
        let node = *(*nodes).pdata.add(i as usize) as *const CodeOutlineNode;
        let obj: OutlineItem = glib::Object::new();
        let it: Item = IntoGlibPtr::<*mut <OutlineItem as ObjectType>::GlibType>::into_glib_ptr(obj).cast();
        let d = &mut *item_of(it);
        if (*node).entry < 0 {
            d.group = true;
            d.kind = (*node).group;
            d.name = gffi::g_strdup(code_outline_group_label((*node).group));
        } else {
            let e = *(*entries).pdata.add((*node).entry as usize) as *const CodeOutlineEntry;
            d.name = gffi::g_strdup((*e).name);
            d.detail = gffi::g_strdup((*e).detail);
            d.kind = (*e).kind;
            d.level = (*e).level;
            d.declaration = (*e).declaration != FALSE;
            d.entry = (*node).entry;
        }
        let mut key = parent_key.to_bytes().to_vec();
        key.push(b'/');
        if d.group {
            key.push(b'=');
        }
        if !d.name.is_null() {
            key.extend_from_slice(CStr::from_ptr(d.name).to_bytes());
        } else {
            key.extend_from_slice(b"(null)");
        }
        let key = std::ffi::CString::new(key).unwrap_or_default();
        d.key = gffi::g_strdup(key.as_ptr());
        if (*(*node).children).len > 0 {
            d.children = store_of((*node).children, entries, &key);
        }
        gio::g_list_store_append(store, it.cast());
        gobject::g_object_unref(it.cast());
    }
    store
}

unsafe extern "C" fn create_children(item: *mut gobject::GObject, _data: *mut c_void) -> *mut gio::GListModel {
    let d = &*item_of(item);
    if d.children.is_null() {
        null_mut()
    } else {
        gobject::g_object_ref(d.children.cast()).cast()
    }
}

// --- State -----------------------------------------------------------------

/// OutlinePaneCallbacks
#[repr(C)]
#[derive(Clone, Copy)]
pub struct OutlinePaneCallbacks {
    pub go_to: Option<unsafe extern "C" fn(*mut c_void, *const CodeOutlineEntry)>,
    pub cursor_line: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
    pub escape: Option<unsafe extern "C" fn(*mut c_void)>,
    pub close: Option<unsafe extern "C" fn(*mut c_void)>,
    pub nav_style: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
    pub panel_action: Option<unsafe extern "C" fn(*mut c_void, c_int)>,
    pub sort_changed: Option<unsafe extern "C" fn(*mut c_void)>,
}

pub struct Pane {
    pub(super) cb: OutlinePaneCallbacks,
    pub(super) data: *mut c_void,
    pub(super) detached: bool,
    width: *mut c_int,
    paned: *mut Widget,
    panel: *mut Widget,
    title: *mut Widget,
    pub(super) sort_button: *mut Widget,
    collapse_button: *mut Widget,
    collapse_shown: bool, // the collapse button shows "Collapse All"
    collapse_idle: c_uint, // pending update of the collapse button
    stack: *mut Widget,   // "list" or "empty"
    empty: *mut Widget,
    pub(super) list: *mut Widget,
    pub(super) selection: *mut gtk::GtkSingleSelection,
    pub(super) tree: *mut gtk::GtkTreeListModel,
    pub(super) entries: *mut crate::glib::GPtrArray, // CodeOutlineEntry* of the rows, or NULL before the first outline
    jumped: c_int,                 // entry last gone to
    sort: c_int,
    collapsed: *mut gffi::GHashTable, // keys of the rows the user collapsed
    placing: bool,                    // the paned position is being set by the code
    pub(super) prefix: c_int,                    // Vim g / z / Ctrl+W, Emacs C-x typed in the list
    pub(super) recenter_step: usize,             // Emacs C-l: center, top, bottom in turn
    pub(super) search_bar: *mut Widget, // at the bottom, shown while searching
    pub(super) search_prompt: *mut Widget,
    pub(super) search_entry: *mut Widget,
    pub(super) search_echo: *mut Widget,
    pub(super) search_style: c_int, // of the open search
    pub(super) search_backward: bool,
    pub(super) search_setting: bool,  // the entry text is being set by the code
    pub(super) search_term: *mut c_char, // last text searched, or NULL
    pub(super) search_origin: Item,   // selected when the search started (referenced), or NULL
}

pub(super) type P = *mut Pane;

unsafe extern "C" fn pane_free(data: *mut c_void) {
    let p = data as P;
    if (*p).collapse_idle != 0 {
        gffi::g_source_remove((*p).collapse_idle);
    }
    // The search bar may be in the owner's command line (referenced)
    let bar_parent = gtk::gtk_widget_get_parent((*p).search_bar);
    if !bar_parent.is_null() && bar_parent != (*p).panel {
        gtk::gtk_box_remove(bar_parent.cast(), (*p).search_bar);
    }
    gobject::g_object_unref((*p).search_bar.cast());
    if !(*p).tree.is_null() {
        gobject::g_object_unref((*p).tree.cast());
    }
    if !(*p).entries.is_null() {
        gffi::g_ptr_array_unref(((*p).entries).cast());
    }
    gffi::g_hash_table_unref((*p).collapsed);
    gffi::g_free((*p).search_term.cast());
    if !(*p).search_origin.is_null() {
        gobject::g_object_unref((*p).search_origin.cast());
    }
    drop(Box::from_raw(p));
}

unsafe fn pane_width(p: P) -> c_int {
    if *(*p).width >= MIN_WIDTH {
        *(*p).width
    } else {
        DEFAULT_WIDTH
    }
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

/// An extern "C" callback of any signature as the GCallback g_signal_connect_data() takes
macro_rules! callback {
    ($f:expr, $t:ty) => {
        std::mem::transmute::<$t, unsafe extern "C" fn()>($f)
    };
}

type NotifyHandler = unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void);
type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, c_uint, *mut c_void) -> Gboolean;

// --- Width: kept when the window is resized --------------------------------

/// The panel cannot shrink, so GTK takes its minimum width off
/// max-position: the far end of the paned is max-position + that minimum
unsafe fn paned_end(p: P) -> c_int {
    let mut max: c_int = 0;
    gobject::g_object_get((*p).paned.cast(), c"max-position".as_ptr(), &mut max as *mut c_int, null_mut::<c_char>());
    // G_MAXINT until the paned is allocated
    if max <= 0 || max == c_int::MAX {
        return 0;
    }
    let mut min: c_int = 0;
    gtk::gtk_widget_measure((*p).panel, gtk::GTK_ORIENTATION_HORIZONTAL, -1, &mut min, null_mut(), null_mut(),
                            null_mut());
    max + min
}

unsafe fn place_handle(p: P) {
    if gtk::gtk_widget_get_visible((*p).panel) == FALSE {
        return;
    }
    let end = paned_end(p);
    if end <= 0 {
        return;
    }
    (*p).placing = true;
    gtk::gtk_paned_set_position((*p).paned.cast(), (end - pane_width(p)).max(0));
    (*p).placing = false;
}

unsafe extern "C" fn on_max_position(_obj: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    place_handle(data as P);
}

unsafe extern "C" fn on_position(obj: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    let p = data as P;
    if (*p).placing || gtk::gtk_widget_get_visible((*p).panel) == FALSE || gtk::gtk_widget_get_mapped((*p).paned) == FALSE
    {
        return;
    }
    let mut set: Gboolean = FALSE;
    gobject::g_object_get(obj, c"position-set".as_ptr(), &mut set as *mut Gboolean, null_mut::<c_char>());
    // Before the first place_handle(), GTK picks a position of its own
    if set == FALSE {
        return;
    }
    let end = paned_end(p);
    let width = end - gtk::gtk_paned_get_position(obj.cast());
    if end > 0 && width >= MIN_WIDTH {
        *(*p).width = width;
    }
}

// --- Outline ---------------------------------------------------------------

unsafe fn rows(p: P) -> *mut gio::GListModel {
    (*p).tree.cast()
}

unsafe fn n_rows(p: P) -> c_uint {
    gio::g_list_model_get_n_items(rows(p))
}

pub(super) unsafe fn row_at(p: P, i: c_uint) -> *mut gtk::GtkTreeListRow {
    gio::g_list_model_get_item(rows(p), i).cast()
}

unsafe fn entry_at(p: P, i: c_int) -> *const CodeOutlineEntry {
    *(*(*p).entries).pdata.add(i as usize) as *const CodeOutlineEntry
}

/// Select the row of the entry the owner's cursor is in (none when it is
/// hidden in a collapsed row)
///
/// # Safety
/// `p` is NULL or a live pane.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_follow_cursor(p: P) {
    if p.is_null() || (*p).detached || (*p).tree.is_null() || (*p).entries.is_null() {
        return;
    }
    let line = match (*p).cb.cursor_line {
        Some(f) => f((*p).data),
        None => -1,
    };
    let mut entry = code_outline_entry_at_line((*p).entries, line);
    // Several entries on one line: the one gone to, not the last one
    if entry >= 0 && (*p).jumped >= 0 && ((*p).jumped as c_uint) < (*(*p).entries).len {
        let at = entry_at(p, entry);
        let gone = entry_at(p, (*p).jumped);
        if (*gone).line == (*at).line {
            entry = (*p).jumped;
        }
    }
    let n = n_rows(p);
    let mut found = gtk::GTK_INVALID_LIST_POSITION;
    let mut i = 0;
    while entry >= 0 && i < n && found == gtk::GTK_INVALID_LIST_POSITION {
        let row = row_at(p, i);
        let it = gtk::gtk_tree_list_row_get_item(row) as Item;
        if (*item_of(it)).entry == entry {
            found = i;
        }
        gobject::g_object_unref(it.cast());
        gobject::g_object_unref(row.cast());
        i += 1;
    }
    if found == gtk::gtk_single_selection_get_selected((*p).selection) {
        return;
    }
    gtk::gtk_single_selection_set_selected((*p).selection, found);
    if found != gtk::GTK_INVALID_LIST_POSITION {
        gtk::gtk_list_view_scroll_to((*p).list.cast(), found, gtk::GTK_LIST_SCROLL_NONE, null_mut());
    }
}

// --- Collapse / expand all -------------------------------------------------

/// Whether a row can be expanded; whether one is expanded
unsafe fn scan_expanders(p: P) -> (bool, bool) {
    let (mut expandable, mut expanded) = (false, false);
    if (*p).tree.is_null() {
        return (false, false);
    }
    let n = n_rows(p);
    let mut i = 0;
    while i < n && !expanded {
        let row = row_at(p, i);
        if gtk::gtk_tree_list_row_is_expandable(row) != FALSE {
            expandable = true;
            if gtk::gtk_tree_list_row_get_expanded(row) != FALSE {
                expanded = true;
            }
        }
        gobject::g_object_unref(row.cast());
        i += 1;
    }
    (expandable, expanded)
}

/// The button shows what a click does: pan-up "Collapse All" while a row
/// is expanded, else pan-down "Expand All" (like the explorer toolbars)
unsafe fn update_collapse_button(p: P) {
    let (expandable, expanded) = scan_expanders(p);
    gtk::gtk_widget_set_sensitive((*p).collapse_button, expandable as Gboolean);
    if (*p).collapse_shown == expanded && !gtk::gtk_widget_get_tooltip_text((*p).collapse_button).is_null() {
        return;
    }
    (*p).collapse_shown = expanded;
    icon_button_set_content((*p).collapse_button, if expanded { c"pan-up" } else { c"pan-down" }.as_ptr(),
                            std::ptr::null());
    gtk::gtk_widget_set_tooltip_text((*p).collapse_button,
                                     if expanded { tr_static("Collapse All (c)") } else { tr_static("Expand All (c)") });
}

unsafe extern "C" fn collapse_button_idle(data: *mut c_void) -> Gboolean {
    let p = data as P;
    (*p).collapse_idle = 0;
    update_collapse_button(p);
    gffi::G_SOURCE_REMOVE
}

pub(super) unsafe fn queue_collapse_button(p: P) {
    if (*p).collapse_idle == 0 {
        (*p).collapse_idle = gffi::g_idle_add(Some(collapse_button_idle), p.cast());
    }
}

unsafe fn remember(p: P, it: Item, expanded: bool) {
    let key = (*item_of(it)).key;
    if expanded {
        gffi::g_hash_table_remove((*p).collapsed, key.cast());
    } else {
        gffi::g_hash_table_add((*p).collapsed, gffi::g_strdup(key).cast());
    }
}

/// Expand or collapse a row and remember it (on_row_expanded() only
/// watches the rows shown so far)
pub(super) unsafe fn set_row_expanded(p: P, row: *mut gtk::GtkTreeListRow, expanded: bool) {
    let it = gtk::gtk_tree_list_row_get_item(row) as Item;
    if it.is_null() {
        return;
    }
    remember(p, it, expanded);
    gobject::g_object_unref(it.cast());
    gtk::gtk_tree_list_row_set_expanded(row, expanded as Gboolean);
}

/// Collapse every row if one is expanded, else expand them all. Collapsing
/// runs from the end (a collapsed row only hides the rows after it) and
/// expanding from the start (the new children come next), so every level
/// is reached.
pub(super) unsafe fn toggle_collapse_all(p: P) {
    let (expandable, expanded) = scan_expanders(p);
    if !expandable {
        return;
    }
    if expanded {
        let mut i = n_rows(p);
        while i > 0 {
            let row = row_at(p, i - 1);
            if !row.is_null() {
                if gtk::gtk_tree_list_row_get_expanded(row) != FALSE {
                    set_row_expanded(p, row, false);
                }
                gobject::g_object_unref(row.cast());
            }
            i -= 1;
        }
    } else {
        let mut i = 0;
        while i < n_rows(p) {
            let row = row_at(p, i);
            if gtk::gtk_tree_list_row_is_expandable(row) != FALSE {
                set_row_expanded(p, row, true);
            }
            gobject::g_object_unref(row.cast());
            i += 1;
        }
    }
    update_collapse_button(p);
}

unsafe fn collapse_remembered(p: P) {
    let mut i = 0;
    while i < n_rows(p) {
        let row = row_at(p, i);
        let it = gtk::gtk_tree_list_row_get_item(row) as Item;
        let d = &*item_of(it);
        if !d.children.is_null() && gffi::g_hash_table_contains((*p).collapsed, d.key.cast()) != FALSE {
            gtk::gtk_tree_list_row_set_expanded(row, FALSE);
        }
        gobject::g_object_unref(it.cast());
        gobject::g_object_unref(row.cast());
        i += 1;
    }
}

unsafe fn rebuild(p: P) {
    if (*p).entries.is_null() {
        return;
    }
    let roots = code_outline_tree((*p).entries, (*p).sort);
    let store = store_of(roots, (*p).entries, c"");
    gffi::g_ptr_array_unref((roots).cast());
    if !(*p).tree.is_null() {
        gobject::g_object_unref((*p).tree.cast());
    }
    // The tree takes the store (transfer full)
    (*p).tree = gtk::gtk_tree_list_model_new(store.cast(), FALSE, TRUE, Some(create_children), null_mut(), None);
    collapse_remembered(p);
    gtk::gtk_single_selection_set_model((*p).selection, (*p).tree.cast());
    gtk::gtk_single_selection_set_selected((*p).selection, gtk::GTK_INVALID_LIST_POSITION);
    outline_pane_follow_cursor(p);
    update_collapse_button(p);
}

/// Show the outline: entries (CodeOutlineEntry* sorted by line,
/// referenced) are headings (title "Headings", no sort button) or symbols
/// read by source (the tooltip of the title)
///
/// # Safety
/// `p` is a live pane, `entries` a GPtrArray of CodeOutlineEntry*, `source`
/// NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_set_entries(p: P, entries: *mut crate::glib::GPtrArray, headings: Gboolean,
                                                  source: *const c_char) {
    let headings = headings != FALSE;
    if !(*p).entries.is_null() {
        gffi::g_ptr_array_unref(((*p).entries).cast());
    }
    (*p).entries = gffi::g_ptr_array_ref(entries.cast()).cast();
    (*p).jumped = -1;
    gtk::gtk_label_set_text((*p).title.cast(), if headings { tr_static("Headings") } else { tr_static("Symbols") });
    // The scanner name is a tooltip so the header stays narrow
    gtk::gtk_widget_set_tooltip_text((*p).title, if headings { std::ptr::null() } else { source });
    gtk::gtk_widget_set_visible((*p).sort_button, (!headings) as Gboolean);
    gtk::gtk_label_set_text((*p).empty.cast(),
                            if headings { tr_static("No headings in this file") } else { tr_static("No symbols in this file") });
    gtk::gtk_stack_set_visible_child_name((*p).stack.cast(),
                                          if (*entries).len > 0 { c"list" } else { c"empty" }.as_ptr());
    rebuild(p);
}

/// TRUE once entries were given
///
/// # Safety
/// `p` is a live pane.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_has_entries(p: P) -> Gboolean {
    (!(*p).entries.is_null()) as Gboolean
}

// --- Rows ------------------------------------------------------------------

/// CSS class of a name (colours in theme.c, so they follow theme changes)
fn name_class(d: &ItemData) -> &'static CStr {
    if d.group || d.level > 0 {
        return c"tagbar-strong";
    }
    match d.kind {
        SYM_FUNCTION | SYM_METHOD => c"tagbar-function",
        SYM_TYPE | SYM_CLASS => c"tagbar-type",
        SYM_MACRO | SYM_LABEL | SYM_CONSTANT => c"tagbar-constant",
        SYM_VARIABLE | SYM_FIELD => c"tagbar-variable",
        SYM_MODULE | SYM_REFERENCE | SYM_TARGET => c"tagbar-keyword",
        _ => c"tagbar-plain",
    }
}

/// Enter on a row, or a click: go to the entry, open or close a group
unsafe fn activate_row(p: P, row: *mut gtk::GtkTreeListRow) {
    let it = gtk::gtk_tree_list_row_get_item(row) as Item;
    let d = &*item_of(it);
    if d.group {
        gtk::gtk_tree_list_row_set_expanded(row, (gtk::gtk_tree_list_row_get_expanded(row) == FALSE) as Gboolean);
    } else if !(*p).detached && !(*p).entries.is_null() && d.entry >= 0 && (d.entry as c_uint) < (*(*p).entries).len {
        (*p).jumped = d.entry;
        if let Some(f) = (*p).cb.go_to {
            f((*p).data, entry_at(p, d.entry));
        }
    }
    gobject::g_object_unref(it.cast());
}

unsafe extern "C" fn on_activate(_view: *mut gtk::GtkListView, position: c_uint, data: *mut c_void) {
    let p = data as P;
    if (*p).tree.is_null() {
        return;
    }
    let row = row_at(p, position);
    if row.is_null() {
        return;
    }
    activate_row(p, row);
    gobject::g_object_unref(row.cast());
}

unsafe extern "C" fn on_row_click(gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: f64, _y: f64, data: *mut c_void) {
    let p = data as P;
    let bx = gtk::gtk_event_controller_get_widget(gesture.cast());
    let row = gobject::g_object_get_data(bx.cast(), c"outline-row".as_ptr()) as *mut gtk::GtkTreeListRow;
    if !row.is_null() {
        activate_row(p, row);
    }
}

unsafe extern "C" fn on_row_expanded(obj: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    let p = data as P;
    let row = obj as *mut gtk::GtkTreeListRow;
    let it = gtk::gtk_tree_list_row_get_item(row) as Item;
    if it.is_null() {
        return;
    }
    remember(p, it, gtk::gtk_tree_list_row_get_expanded(row) != FALSE);
    gobject::g_object_unref(it.cast());
    queue_collapse_button(p);
}

type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);

unsafe fn ellipsized_label() -> *mut Widget {
    let l = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_label_set_xalign(l.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(l.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    l
}

unsafe extern "C" fn on_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, data: *mut c_void) {
    let expander = gtk::gtk_tree_expander_new();
    gtk::gtk_tree_expander_set_indent_for_icon(expander.cast(), TRUE);
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    let name = ellipsized_label();
    gtk::gtk_box_append(bx.cast(), name);
    let detail = ellipsized_label();
    gtk::gtk_widget_set_hexpand(detail, TRUE);
    gtk::gtk_widget_add_css_class(detail, c"tagbar-detail".as_ptr());
    gtk::gtk_box_append(bx.cast(), detail);
    gobject::g_object_set_data(bx.cast(), c"name".as_ptr(), name.cast());
    gobject::g_object_set_data(bx.cast(), c"detail".as_ptr(), detail.cast());
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gdk::GDK_BUTTON_PRIMARY as c_uint);
    type ReleasedHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);
    connect(click.cast(), c"released", callback!(on_row_click, ReleasedHandler), data);
    gtk::gtk_widget_add_controller(bx, click.cast());
    gtk::gtk_tree_expander_set_child(expander.cast(), bx);
    gtk::gtk_list_item_set_child(item, expander);
}

unsafe extern "C" fn on_bind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, data: *mut c_void) {
    let p = data as P;
    let row = gtk::gtk_list_item_get_item(item) as *mut gtk::GtkTreeListRow;
    let expander = gtk::gtk_list_item_get_child(item);
    gtk::gtk_tree_expander_set_list_row(expander.cast(), row);
    let bx = gtk::gtk_tree_expander_get_child(expander.cast());
    gobject::g_object_set_data(bx.cast(), c"outline-row".as_ptr(), row.cast());
    if gobject::g_object_get_data(row.cast(), c"outline-watched".as_ptr()).is_null() {
        gobject::g_object_set_data(row.cast(), c"outline-watched".as_ptr(), 1usize as *mut c_void);
        connect(row.cast(), c"notify::expanded", callback!(on_row_expanded, NotifyHandler), p.cast());
    }
    let it = gtk::gtk_tree_list_row_get_item(row) as Item;
    let d = &*item_of(it);
    let strong = d.group || (d.level > 0 && d.level <= 2);
    let name = gobject::g_object_get_data(bx.cast(), c"name".as_ptr()) as *mut Widget;
    let classes: [*const c_char; 4] = [c"tagbar-name".as_ptr(), name_class(d).as_ptr(),
                                       if strong { c"tagbar-bold".as_ptr() } else { std::ptr::null() },
                                       std::ptr::null()];
    gtk::gtk_widget_set_css_classes(name, classes.as_ptr() as *mut *const c_char);
    gtk::gtk_label_set_text(name.cast(), d.name);
    let detail: Option<Vec<u8>> = if d.group {
        let n = if d.children.is_null() { 0 } else { gio::g_list_model_get_n_items(d.children.cast()) };
        Some(n.to_string().into_bytes())
    } else if d.level > 0 {
        None
    } else {
        let kind = if (*p).sort == BY_LINE { code_symbol_kind_name(d.kind) } else { std::ptr::null() };
        let extra = if d.declaration { tr_static("declaration") } else { d.detail as *const c_char };
        let text = |s: *const c_char| CStr::from_ptr(s).to_bytes().to_vec();
        match (kind.is_null(), extra.is_null()) {
            (false, false) => {
                let mut v = text(kind);
                v.extend_from_slice(" · ".as_bytes());
                v.extend_from_slice(&text(extra));
                Some(v)
            }
            (false, true) => Some(text(kind)),
            (true, false) => Some(text(extra)),
            (true, true) => None,
        }
    };
    let detail_label = gobject::g_object_get_data(bx.cast(), c"detail".as_ptr()) as *mut Widget;
    let detail = std::ffi::CString::new(detail.unwrap_or_default()).unwrap_or_default();
    gtk::gtk_label_set_text(detail_label.cast(), detail.as_ptr());
    let tip = if d.group {
        std::ptr::null()
    } else if !d.detail.is_null() {
        d.detail as *const c_char
    } else {
        d.name as *const c_char
    };
    gtk::gtk_widget_set_tooltip_text(bx, tip);
    gobject::g_object_unref(it.cast());
}

unsafe extern "C" fn on_unbind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    let expander = gtk::gtk_list_item_get_child(item);
    let bx = gtk::gtk_tree_expander_get_child(expander.cast());
    gobject::g_object_set_data(bx.cast(), c"outline-row".as_ptr(), null_mut());
    gtk::gtk_tree_expander_set_list_row(expander.cast(), null_mut());
}

// --- Header and keys -------------------------------------------------------

unsafe fn update_sort_button(p: P) {
    let by_kind = (*p).sort == BY_KIND;
    icon_button_set_content((*p).sort_button,
                            if by_kind { c"view-list-ordered" } else { c"view-list-bullet" }.as_ptr(),
                            std::ptr::null());
    gtk::gtk_widget_set_tooltip_text((*p).sort_button,
                                     if by_kind { tr_static("Sort By Line (s)") } else { tr_static("Group By Kind (s)") });
}

pub(super) unsafe fn toggle_sort(p: P) {
    (*p).sort = if (*p).sort == BY_KIND { BY_LINE } else { BY_KIND };
    update_sort_button(p);
    rebuild(p);
    if !(*p).detached {
        if let Some(f) = (*p).cb.sort_changed {
            f((*p).data);
        }
    }
}

unsafe extern "C" fn on_sort_clicked(_b: *mut gtk::GtkButton, data: *mut c_void) {
    toggle_sort(data as P);
}

unsafe extern "C" fn on_collapse_clicked(_b: *mut gtk::GtkButton, data: *mut c_void) {
    toggle_collapse_all(data as P);
}

pub(super) unsafe fn call_close(p: P) {
    if let Some(f) = (*p).cb.close {
        f((*p).data);
    }
}

unsafe extern "C" fn on_close_clicked(_b: *mut gtk::GtkButton, data: *mut c_void) {
    let p = data as P;
    if !(*p).detached {
        call_close(p);
    }
}

// --- Moving: the navigation keys of the mode -------------------------------

/// Select the row at pos and scroll to it; with focus, the keyboard focus
/// goes to it too (not while typing in the search bar)
pub(super) unsafe fn select_pos(p: P, pos: c_uint, focus: bool) {
    gtk::gtk_single_selection_set_selected((*p).selection, pos);
    if pos == gtk::GTK_INVALID_LIST_POSITION {
        return;
    }
    gtk::gtk_list_view_scroll_to((*p).list.cast(), pos,
                                 if focus { gtk::GTK_LIST_SCROLL_FOCUS } else { gtk::GTK_LIST_SCROLL_NONE }, null_mut());
}

/// The item of the selected row (referenced), or NULL
pub(super) unsafe fn selected_item(p: P) -> Item {
    let row = gtk::gtk_single_selection_get_selected_item((*p).selection) as *mut gtk::GtkTreeListRow;
    if row.is_null() {
        null_mut()
    } else {
        gtk::gtk_tree_list_row_get_item(row) as Item
    }
}

/// Position of the row showing item, or GTK_INVALID_LIST_POSITION
pub(super) unsafe fn row_of(p: P, item: Item) -> c_uint {
    if (*p).tree.is_null() || item.is_null() {
        return gtk::GTK_INVALID_LIST_POSITION;
    }
    let n = n_rows(p);
    for i in 0..n {
        let row = row_at(p, i);
        let it = gtk::gtk_tree_list_row_get_item(row) as Item;
        gobject::g_object_unref(row.cast());
        if !it.is_null() {
            gobject::g_object_unref(it.cast());
        }
        if it == item {
            return i;
        }
    }
    gtk::GTK_INVALID_LIST_POSITION
}

// --- Public ----------------------------------------------------------------

unsafe fn add_keys(widget: *mut Widget, handler: KeyHandler, data: *mut c_void) {
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", callback!(handler, KeyHandler), data);
    gtk::gtk_widget_add_controller(widget, keys);
}

/// Put content and a hidden tagbar side by side. width holds the tagbar
/// width (shared by every pane using it; kept when the window is resized,
/// updated when the user drags the handle); loading is the text shown
/// before the first outline. The pane lives as long as its widget.
///
/// # Safety
/// `content` a widget, `width` an int alive as long as the pane, `loading`
/// NULL or a C string, `callbacks` a OutlinePaneCallbacks.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_new(content: *mut Widget, width: *mut c_int, loading: *const c_char,
                                          callbacks: *const OutlinePaneCallbacks, data: *mut c_void) -> P {
    let p = Box::into_raw(Box::new(Pane {
        cb: *callbacks,
        data,
        detached: false,
        width,
        paned: null_mut(),
        panel: null_mut(),
        title: null_mut(),
        sort_button: null_mut(),
        collapse_button: null_mut(),
        collapse_shown: false,
        collapse_idle: 0,
        stack: null_mut(),
        empty: null_mut(),
        list: null_mut(),
        selection: null_mut(),
        tree: null_mut(),
        entries: null_mut(),
        jumped: -1,
        sort: BY_KIND,
        collapsed: gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), None),
        placing: false,
        prefix: nav_keys::PREFIX_NONE,
        recenter_step: 0,
        search_bar: null_mut(),
        search_prompt: null_mut(),
        search_entry: null_mut(),
        search_echo: null_mut(),
        search_style: nav_keys::NOTEPAD,
        search_backward: false,
        search_setting: false,
        search_term: null_mut(),
        search_origin: null_mut(),
    }));
    let q = &mut *p;

    q.panel = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(q.panel, c"tagbar".as_ptr());
    gtk::gtk_widget_set_size_request(q.panel, MIN_WIDTH, -1);
    let header = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 2);
    gtk::gtk_widget_add_css_class(header, c"tagbar-header".as_ptr());
    q.title = gtk::gtk_label_new(tr_static("Symbols"));
    gtk::gtk_widget_add_css_class(q.title, c"tagbar-title".as_ptr());
    gtk::gtk_label_set_xalign(q.title.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(q.title.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(q.title, TRUE);
    gtk::gtk_box_append(header.cast(), q.title);
    q.sort_button = icon_button_new(c"view-list-ordered".as_ptr(), std::ptr::null());
    update_sort_button(p);
    connect(q.sort_button.cast(), c"clicked", callback!(on_sort_clicked, ClickedHandler), p.cast());
    gtk::gtk_box_append(header.cast(), q.sort_button);
    q.collapse_button = icon_button_new(c"pan-up".as_ptr(), std::ptr::null());
    update_collapse_button(p);
    connect(q.collapse_button.cast(), c"clicked", callback!(on_collapse_clicked, ClickedHandler), p.cast());
    gtk::gtk_box_append(header.cast(), q.collapse_button);
    let close = icon_button_new(c"window-close".as_ptr(), tr("Hide Tagbar (q)").as_ptr());
    connect(close.cast(), c"clicked", callback!(on_close_clicked, ClickedHandler), p.cast());
    gtk::gtk_box_append(header.cast(), close);
    gtk::gtk_box_append(q.panel.cast(), header);

    q.selection = gtk::gtk_single_selection_new(null_mut());
    gtk::gtk_single_selection_set_autoselect(q.selection, FALSE);
    gtk::gtk_single_selection_set_can_unselect(q.selection, TRUE);
    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", callback!(on_setup, FactoryHandler), p.cast());
    connect(factory.cast(), c"bind", callback!(on_bind, FactoryHandler), p.cast());
    connect(factory.cast(), c"unbind", callback!(on_unbind, FactoryHandler), p.cast());
    q.list = gtk::gtk_list_view_new(q.selection.cast(), factory);
    type ActivateHandler = unsafe extern "C" fn(*mut gtk::GtkListView, c_uint, *mut c_void);
    connect(q.list.cast(), c"activate", callback!(on_activate, ActivateHandler), p.cast());
    // Before the list's own keys: the mode decides what the arrows do
    add_keys(q.list, on_list_key, p.cast());
    let focus = gtk::gtk_event_controller_focus_new();
    type FocusHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerFocus, *mut c_void);
    connect(focus.cast(), c"enter", callback!(on_list_focus_enter, FocusHandler), p.cast());
    gtk::gtk_widget_add_controller(q.list, focus);
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), q.list);
    q.empty = gtk::gtk_label_new(loading);
    gtk::gtk_widget_add_css_class(q.empty, c"dim-label".as_ptr());
    gtk::gtk_label_set_wrap(q.empty.cast(), TRUE);
    gtk::gtk_widget_set_valign(q.empty, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_margin_top(q.empty, 12);
    q.stack = gtk::gtk_stack_new();
    gtk::gtk_widget_set_vexpand(q.stack, TRUE);
    gtk::gtk_stack_add_named(q.stack.cast(), scroll, c"list".as_ptr());
    gtk::gtk_stack_add_named(q.stack.cast(), q.empty, c"empty".as_ptr());
    gtk::gtk_stack_set_visible_child_name(q.stack.cast(), c"empty".as_ptr());
    gtk::gtk_box_append(q.panel.cast(), q.stack);

    // Search bar: prompt and text, the message below
    q.search_bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    let search_row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    q.search_prompt = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_box_append(search_row.cast(), q.search_prompt);
    q.search_entry = gtk::gtk_entry_new();
    gtk::gtk_widget_set_hexpand(q.search_entry, TRUE);
    type ChangedHandler = unsafe extern "C" fn(*mut gtk::GtkEditable, *mut c_void);
    connect(q.search_entry.cast(), c"changed", callback!(on_search_changed, ChangedHandler), p.cast());
    add_keys(q.search_entry, on_search_key, p.cast());
    gtk::gtk_box_append(search_row.cast(), q.search_entry);
    gtk::gtk_box_append(q.search_bar.cast(), search_row);
    q.search_echo = ellipsized_label();
    gtk::gtk_widget_set_visible(q.search_echo, FALSE);
    gtk::gtk_box_append(q.search_bar.cast(), q.search_echo);
    gtk::gtk_widget_set_visible(q.search_bar, FALSE);
    gobject::g_object_ref(q.search_bar.cast()); // lives as long as the pane, wherever it is
    gtk::gtk_box_append(q.panel.cast(), q.search_bar);
    gtk::gtk_widget_set_visible(q.panel, FALSE);

    q.paned = gtk::gtk_paned_new(gtk::GTK_ORIENTATION_HORIZONTAL);
    gtk::gtk_widget_set_hexpand(q.paned, TRUE);
    gtk::gtk_widget_set_vexpand(q.paned, TRUE);
    paned_use_thin_handle(q.paned);
    gtk::gtk_paned_set_start_child(q.paned.cast(), content);
    gtk::gtk_paned_set_resize_start_child(q.paned.cast(), TRUE);
    gtk::gtk_paned_set_shrink_start_child(q.paned.cast(), FALSE);
    gtk::gtk_paned_set_end_child(q.paned.cast(), q.panel);
    gtk::gtk_paned_set_resize_end_child(q.paned.cast(), FALSE);
    gtk::gtk_paned_set_shrink_end_child(q.paned.cast(), FALSE);
    connect(q.paned.cast(), c"notify::max-position", callback!(on_max_position, NotifyHandler), p.cast());
    connect(q.paned.cast(), c"notify::position", callback!(on_position, NotifyHandler), p.cast());
    gobject::g_object_set_data_full(q.paned.cast(), c"outline-pane".as_ptr(), p.cast(), Some(pane_free));
    p
}

/// The GtkPaned to add to the owner's container
///
/// # Safety
/// `p` is a live pane.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_widget(p: P) -> *mut Widget {
    (*p).paned
}

/// Stop calling back (the owner is gone; the widget may live a little longer)
///
/// # Safety
/// `p` is NULL or a live pane.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_detach(p: P) {
    if p.is_null() {
        return;
    }
    (*p).detached = true;
    (*p).data = null_mut();
}

/// # Safety
/// `p` is a live pane.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_set_shown(p: P, shown: Gboolean) {
    if (shown != FALSE) == (gtk::gtk_widget_get_visible((*p).panel) != FALSE) {
        return;
    }
    gtk::gtk_widget_set_visible((*p).panel, shown);
    if shown != FALSE {
        place_handle(p);
    }
}

/// Move the handle to the shared width (after it changed elsewhere)
///
/// # Safety
/// `p` is NULL or a live pane.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_place(p: P) {
    if !p.is_null() && !(*p).detached {
        place_handle(p);
    }
}

/// # Safety
/// `p` is a live pane.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_shown(p: P) -> Gboolean {
    gtk::gtk_widget_get_visible((*p).panel)
}

/// Focus the list
///
/// # Safety
/// `p` is a live pane.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_focus(p: P) {
    gtk::gtk_widget_grab_focus((*p).list);
}

/// The list (the widget focused by outline_pane_focus())
///
/// # Safety
/// `p` is a live pane.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_list(p: P) -> *mut Widget {
    (*p).list
}

/// Whether the list has the focus
///
/// # Safety
/// `p` is a live pane.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_has_focus(p: P) -> Gboolean {
    let root = gtk::gtk_widget_get_root((*p).list);
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    (!focus.is_null() && (focus == (*p).list || gtk::gtk_widget_is_ancestor(focus, (*p).list) != FALSE)) as Gboolean
}

/// TRUE when the symbols are grouped by kind, FALSE in file order (and for
/// headings)
///
/// # Safety
/// `p` is a live pane.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_grouped(p: P) -> Gboolean {
    ((*p).sort == BY_KIND && gtk::gtk_widget_get_visible((*p).sort_button) != FALSE) as Gboolean
}

/// Put footer at the bottom of the tagbar, under the list (a status line)
///
/// # Safety
/// `p` is a live pane, `footer` a widget without a parent.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_set_footer(p: P, footer: *mut Widget) {
    gtk::gtk_box_append((*p).panel.cast(), footer);
}

/// The search bar (shown while searching)
///
/// # Safety
/// `p` is a live pane.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_search_bar(p: P) -> *mut Widget {
    (*p).search_bar
}

/// The box the search bar is in: host (a GtkBox of the owner, its command
/// line area) or, for NULL, the bottom of the tagbar. A search being typed
/// is closed.
///
/// # Safety
/// `p` is a live pane, `host` NULL or a GtkBox.
#[no_mangle]
pub unsafe extern "C" fn outline_pane_set_search_host(p: P, host: *mut Widget) {
    let target = if host.is_null() { (*p).panel } else { host };
    let parent = gtk::gtk_widget_get_parent((*p).search_bar);
    if parent == target {
        return;
    }
    search_close(p, true);
    if !parent.is_null() {
        gtk::gtk_box_remove(parent.cast(), (*p).search_bar);
    }
    if !host.is_null() {
        gtk::gtk_box_append(host.cast(), (*p).search_bar);
    } else {
        gtk::gtk_box_insert_child_after((*p).panel.cast(), (*p).search_bar, (*p).stack);
    }
}
