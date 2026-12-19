//! Explorer tree view (explorer/explorer_tree.rs): a GtkListView over a
//! GtkTreeListModel of ExplorerRow, its signals "selection-changed",
//! "row-toggled" and "row-activated". Row positions count visible rows
//! only. Returned rows are borrowed: they live as long as they stay in the
//! tree.
//!
//! Written on the C API of GTK, as the C was; the type ExplorerTree is a
//! glib-rs subclass, its data in an UnsafeCell.

use crate::explorer::explorer_row::RowObj;
use crate::explorer::explorer_row::{explorer_row_get_parent, explorer_row_get_type, explorer_row_index,
                                    explorer_row_is, explorer_row_is_descendant, explorer_row_new_root,
                                    explorer_row_remove_children, ExplorerRow};
use crate::theme::icons::{file_type_image_new, file_type_image_set, glyph_image_set};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::prelude::*;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::subclass::Signal;
use gtk4::glib::translate::{from_glib, from_glib_borrow, from_glib_none, Borrowed, IntoGlib};
use std::cell::UnsafeCell;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CStr};
use std::ptr::null_mut;
use std::sync::OnceLock;

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
type Row = *mut ExplorerRow;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const ROW_KEY: &CStr = c"explorer-row";

pub struct TreeData {
    root: Row,
    model: *mut gtk::GtkTreeListModel,       // owned by selection
    selection: *mut gtk::GtkSingleSelection, // referenced (the view has its own reference)
    view: *mut Widget,                       // GtkListView, referenced
    last_selected: Row,                      // referenced: restores the selection on collapse
    toggling: Row,                           // row expanded/collapsed by explorer_tree_set_expanded()
    scroll_clock: *mut gdk::GdkFrameClock,   // referenced while a swapped-in scroll position waits for layout
    scroll_handler: c_ulong,
    pending_scroll: f64,
}

impl Default for TreeData {
    fn default() -> Self {
        TreeData { root: null_mut(), model: null_mut(), selection: null_mut(), view: null_mut(),
                   last_selected: null_mut(), toggling: null_mut(), scroll_clock: null_mut(), scroll_handler: 0,
                   pending_scroll: 0.0 }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct ExplorerTree {
        pub(super) d: UnsafeCell<TreeData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ExplorerTree {
        const NAME: &'static str = "ExplorerTree";
        type Type = super::ExplorerTreeObj;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for ExplorerTree {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                // SAFETY: the type of ExplorerRow, registered
                let row: glib::Type = unsafe { from_glib(explorer_row_get_type()) };
                vec![Signal::builder("selection-changed").run_last().build(),
                     Signal::builder("row-toggled").param_types([row, bool::static_type()]).run_last().build(),
                     Signal::builder("row-activated").param_types([row]).run_last().build()]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            // SAFETY: the instance being made
            unsafe { super::tree_init(self.obj().as_ptr().cast()) };
        }

        fn dispose(&self) {
            // SAFETY: the instance, its data
            unsafe { super::tree_dispose(self.obj().as_ptr().cast()) };
        }
    }
}

glib::wrapper! {
    pub struct ExplorerTreeObj(ObjectSubclass<imp::ExplorerTree>);
}

/// An ExplorerTree as C sees it
pub type Tree = *mut c_void;

/// explorer_tree_get_type()
pub extern "C" fn explorer_tree_get_type() -> gffi::GType {
    ExplorerTreeObj::static_type().into_glib()
}

/// The data of a tree (alive as long as it)
unsafe fn data<'a>(tree: Tree) -> &'a mut TreeData {
    let obj: Borrowed<ExplorerTreeObj> = from_glib_borrow(tree as *mut <ExplorerTreeObj as ObjectType>::GlibType);
    &mut *obj.imp().d.get()
}

/// EXPLORER_IS_TREE()
unsafe fn is_tree(p: Tree) -> bool {
    !p.is_null() && gobject::g_type_check_instance_is_a(p.cast(), explorer_tree_get_type()) != 0
}

/// g_return_val_if_fail (EXPLORER_IS_TREE (tree)): false after the warning
unsafe fn check(tree: Tree, function: &CStr) -> bool {
    let ok = is_tree(tree);
    if !ok {
        crate::glib::return_if_fail_warning(function, c"EXPLORER_IS_TREE(tree)");
    }
    ok
}

const SIGNAL_SELECTION_CHANGED: usize = 0;
const SIGNAL_ROW_TOGGLED: usize = 1;
const SIGNAL_ROW_ACTIVATED: usize = 2;

fn signal_id(which: usize) -> c_uint {
    <imp::ExplorerTree as ObjectImpl>::signals()[which].signal_id().into_glib()
}

/// An extern "C" callback of any signature as the GCallback g_signal_connect_data() takes
macro_rules! callback {
    ($f:expr, $t:ty) => {
        Some(std::mem::transmute::<$t, unsafe extern "C" fn()>($f))
    };
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: Option<unsafe extern "C" fn()>, data: *mut c_void)
                  -> c_ulong {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), handler, data, None, 0)
}

/// g_signal_handlers_disconnect_by_func()
unsafe fn disconnect_by_func(instance: *mut c_void, func: *const c_void, data: *mut c_void) {
    let mask = gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA;
    gobject::g_signal_handlers_disconnect_matched(instance.cast(), mask, 0, 0, null_mut(), func as *mut c_void, data);
}

unsafe fn get_data(object: *mut c_void, key: &CStr) -> *mut c_void {
    gobject::g_object_get_data(object.cast(), key.as_ptr())
}

unsafe fn set_data(object: *mut c_void, key: &CStr, value: *mut c_void) {
    gobject::g_object_set_data(object.cast(), key.as_ptr(), value);
}

unsafe fn clear_object<T>(p: &mut *mut T) {
    let old = std::mem::replace(p, null_mut());
    if !old.is_null() {
        gobject::g_object_unref(old.cast());
    }
}

unsafe fn is(row: Row, type_: &CStr) -> bool {
    explorer_row_is(row, type_.as_ptr()) != FALSE
}

// --- Row widgets -----------------------------------------------------------

/// CSS class colouring the name for a git status badge (theme.c), NULL for
/// the default colour. A class, not markup, so selected rows can turn white.
const GIT_CLASSES: [&CStr; 5] = [c"git-modified", c"git-added", c"git-deleted", c"git-conflict", c"git-renamed"];

fn git_status_class(badge: &[u8]) -> Option<&'static CStr> {
    if badge.is_empty() {
        return None;
    }
    let has = |n: &[u8]| badge.windows(n.len()).any(|w| w == n);
    if has(b">M<") {
        return Some(c"git-modified");
    }
    if has(b">U<") {
        return Some(c"git-added"); // untracked
    }
    if has(b">A<") {
        return Some(c"git-added");
    }
    if has(b">D<") {
        return Some(c"git-deleted");
    }
    if has(b">!<") {
        return Some(c"git-conflict");
    }
    if has(b">R<") {
        return Some(c"git-renamed");
    }
    None
}

unsafe fn bytes<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        b""
    } else {
        CStr::from_ptr(p).to_bytes()
    }
}

/// Name (coloured by git status) and badge. Bookmarks and remote machines show
/// their target / address right after the name in the same label, so the name
/// keeps priority and the target uses all the remaining width; other badges
/// (git status, counts, note type) are short and drawn at the right.
unsafe fn render_row(expander: *mut Widget, row: Row) {
    let icon = get_data(expander.cast(), c"type-icon") as *mut Widget;
    let name = get_data(expander.cast(), c"name-label") as *mut Widget;
    let badge = get_data(expander.cast(), c"badge-label") as *mut Widget;
    let r = &*row;
    let has_badge = *r.badge != 0;
    let inline_badge = is(row, c"bookmark") || is(row, c"remote") || is(row, c"local_machine") || is(row, c"disk")
        || is(row, c"remote_disk") || is(row, c"wsl_distro") || is(row, c"container");

    // Files, notes and links to files show their VS Code file-type icon,
    // other rows a glyph in the same style (folder, trash, server...)
    let has_icon = *r.icon_name != 0 || *r.glyph != 0;
    gtk::gtk_widget_set_visible(icon, has_icon as Gboolean);
    if *r.icon_name != 0 {
        file_type_image_set(icon, r.icon_name, FALSE);
    } else if has_icon {
        glyph_image_set(icon, r.glyph);
    }

    let name_esc = gffi::g_markup_escape_text(r.label, -1);
    if inline_badge && has_badge {
        // badge is markup
        let markup = gffi::g_strdup_printf(c"%s  %s".as_ptr(), name_esc, r.badge);
        gtk::gtk_label_set_markup(name.cast(), markup);
        gffi::g_free(markup.cast());
    } else {
        gtk::gtk_label_set_markup(name.cast(), name_esc);
    }
    gffi::g_free(name_esc.cast());

    let git_class = if inline_badge { None } else { git_status_class(bytes(r.badge)) };
    for c in GIT_CLASSES {
        if Some(c) != git_class {
            gtk::gtk_widget_remove_css_class(name, c.as_ptr());
        }
    }
    if let Some(c) = git_class {
        gtk::gtk_widget_add_css_class(name, c.as_ptr());
    }

    let show_badge = has_badge && !inline_badge;
    gtk::gtk_label_set_markup(badge.cast(), if show_badge { r.badge } else { c"".as_ptr() });
    gtk::gtk_widget_set_visible(badge, show_badge as Gboolean);
}

unsafe extern "C" fn on_row_changed(row: Row, data: *mut c_void) {
    render_row(data.cast(), row);
}

type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);

unsafe extern "C" fn on_factory_setup(_factory: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                      _data: *mut c_void) {
    let expander = gtk::gtk_tree_expander_new();
    // Leaves keep the room of the expander arrow: names line up at each level
    gtk::gtk_tree_expander_set_indent_for_icon(expander.cast(), TRUE);
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);

    let icon = file_type_image_new();
    gtk::gtk_box_append(bx.cast(), icon);

    let name = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_widget_add_css_class(name, c"row-name".as_ptr());
    gtk::gtk_label_set_xalign(name.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(name.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(name, TRUE); // the name takes the free width
    gtk::gtk_box_append(bx.cast(), name);

    // Short secondary text only (git badge, count, note type): capped and
    // ellipsized so it never squeezes the name
    let badge = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_widget_add_css_class(badge, c"row-badge".as_ptr());
    gtk::gtk_label_set_xalign(badge.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(badge.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_max_width_chars(badge.cast(), 8);
    gtk::gtk_box_append(bx.cast(), badge);

    gtk::gtk_tree_expander_set_child(expander.cast(), bx);
    set_data(expander.cast(), c"type-icon", icon.cast());
    set_data(expander.cast(), c"name-label", name.cast());
    set_data(expander.cast(), c"badge-label", badge.cast());
    gtk::gtk_list_item_set_child(item, expander);
}

/// The user clicked an expander. GTK also notifies "expanded" when it drops
/// rows (tree cleared, parent collapsed): those rows are no longer shown and
/// are ignored, they were not collapsed by the user.
unsafe extern "C" fn on_list_row_expanded(list_row: *mut gtk::GtkTreeListRow, _pspec: *mut gobject::GParamSpec,
                                          tree: *mut c_void) {
    let row = gtk::gtk_tree_list_row_get_item(list_row) as Row;
    if !row.is_null() && row != data(tree).toggling {
        let shown = list_row_for(tree, row);
        if shown == list_row {
            after_toggle(tree, row, gtk::gtk_tree_list_row_get_expanded(list_row) != FALSE);
        }
        if !shown.is_null() {
            gobject::g_object_unref(shown.cast());
        }
    }
    if !row.is_null() {
        gobject::g_object_unref(row.cast());
    }
}

type NotifyHandler = unsafe extern "C" fn(*mut gtk::GtkTreeListRow, *mut gobject::GParamSpec, *mut c_void);
type RowHandler = unsafe extern "C" fn(Row, *mut c_void);

unsafe extern "C" fn on_factory_bind(_factory: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                     tree: *mut c_void) {
    let list_row = gtk::gtk_list_item_get_item(item) as *mut gtk::GtkTreeListRow;
    let expander = gtk::gtk_list_item_get_child(item);
    let row = gtk::gtk_tree_list_row_get_item(list_row) as Row;
    gtk::gtk_tree_expander_set_list_row(expander.cast(), list_row);
    set_data(expander.cast(), ROW_KEY, row.cast());
    render_row(expander, row);
    connect(row.cast(), c"changed", callback!(on_row_changed, RowHandler), expander.cast());
    connect(list_row.cast(), c"notify::expanded", callback!(on_list_row_expanded, NotifyHandler), tree);
    gobject::g_object_unref(row.cast()); // kept alive by list_row
}

unsafe extern "C" fn on_factory_unbind(_factory: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                       tree: *mut c_void) {
    let list_row = gtk::gtk_list_item_get_item(item);
    let expander = gtk::gtk_list_item_get_child(item);
    let row = get_data(expander.cast(), ROW_KEY);
    if !row.is_null() {
        disconnect_by_func(row, on_row_changed as *const c_void, expander.cast());
    }
    if !list_row.is_null() {
        disconnect_by_func(list_row.cast(), on_list_row_expanded as *const c_void, tree);
    }
    set_data(expander.cast(), ROW_KEY, null_mut());
    gtk::gtk_tree_expander_set_list_row(expander.cast(), null_mut());
}

// --- Model -----------------------------------------------------------------

unsafe extern "C" fn create_children(item: *mut gobject::GObject, _data: *mut c_void) -> *mut gio::GListModel {
    let row = item as Row;
    if (*row).children.is_null() {
        null_mut()
    } else {
        gobject::g_object_ref((*row).children.cast()).cast()
    }
}

/// GtkTreeListRow of a row, NULL when it is hidden (new reference)
unsafe fn list_row_for(tree: Tree, row: Row) -> *mut gtk::GtkTreeListRow {
    if row.is_null() || (*row).is_root != FALSE || (*row).parent.is_null() {
        return null_mut();
    }
    let index = explorer_row_index(row);
    if index < 0 {
        return null_mut();
    }
    let d = data(tree);
    if (*row).parent == d.root {
        return gtk::gtk_tree_list_model_get_child_row(d.model, index as c_uint);
    }
    let parent = list_row_for(tree, (*row).parent);
    if parent.is_null() {
        return null_mut();
    }
    let list_row = gtk::gtk_tree_list_row_get_child_row(parent, index as c_uint);
    gobject::g_object_unref(parent.cast());
    list_row
}

unsafe fn emit(tree: Tree, which: usize) {
    gobject::g_signal_emit(tree.cast(), signal_id(which), 0);
}

unsafe extern "C" fn on_selected_item_changed(_selection: *mut c_void, _pspec: *mut c_void, tree: *mut c_void) {
    let row = explorer_tree_get_selected(tree);
    if !row.is_null() {
        let d = data(tree);
        if d.last_selected != row {
            gobject::g_object_ref(row.cast());
            clear_object(&mut d.last_selected);
            d.last_selected = row;
        }
    }
    emit(tree, SIGNAL_SELECTION_CHANGED);
}

type SelHandler = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);

struct PendingActivate {
    tree: Tree,
    row: Row,
}

unsafe extern "C" fn pending_activate_free(p: *mut c_void) {
    let p = Box::from_raw(p as *mut PendingActivate);
    gobject::g_object_unref(p.tree.cast());
    gobject::g_object_unref(p.row.cast());
}

unsafe extern "C" fn emit_pending_activate(p: *mut c_void) -> Gboolean {
    let p = &*(p as *const PendingActivate);
    if !data(p.tree).view.is_null() {
        gobject::g_signal_emit(p.tree.cast(), signal_id(SIGNAL_ROW_ACTIVATED), 0, p.row);
    }
    gffi::G_SOURCE_REMOVE
}

/// GtkListView emits "activate" from the row's click gesture, then the row
/// grabs the focus: emit once the click is done, so a handler that focuses
/// another widget (the editor) keeps it
unsafe extern "C" fn on_activate(_view: *mut c_void, position: c_uint, tree: *mut c_void) {
    let row = explorer_tree_visible_row(tree, position);
    if !row.is_null() {
        let p = Box::new(PendingActivate { tree: gobject::g_object_ref(tree.cast()).cast(),
                                           row: gobject::g_object_ref(row.cast()).cast() });
        gffi::g_idle_add_full(gffi::G_PRIORITY_DEFAULT_IDLE, Some(emit_pending_activate), Box::into_raw(p).cast(),
                              Some(pending_activate_free));
    }
}

type ActivateHandler = unsafe extern "C" fn(*mut c_void, c_uint, *mut c_void);

/// Collapsing a row drops its descendants from the list: if the selection was
/// one of them, select the collapsed row instead (like GtkTreeView did)
unsafe fn after_toggle(tree: Tree, row: Row, expanded: bool) {
    let last = data(tree).last_selected;
    if !expanded && explorer_tree_get_selected(tree).is_null() && !last.is_null() && last != row
        && explorer_row_is_descendant(last, row) != FALSE
    {
        explorer_tree_select(tree, row);
    }
    gobject::g_signal_emit(tree.cast(), signal_id(SIGNAL_ROW_TOGGLED), 0, row, expanded as Gboolean);
}

unsafe fn cancel_scroll_restore(tree: Tree) {
    let d = data(tree);
    if !d.scroll_clock.is_null() {
        gobject::g_signal_handler_disconnect(d.scroll_clock.cast(), d.scroll_handler);
        d.scroll_handler = 0;
        clear_object(&mut d.scroll_clock);
    }
}

/// First layout after a swap: the rows of the new model are measured, so the
/// saved scroll offset now maps to the same rows; setting it queues another
/// layout pass, which GDK runs before painting this frame
unsafe extern "C" fn on_layout_restore_scroll(_clock: *mut c_void, tree: *mut c_void) {
    cancel_scroll_restore(tree);
    let d = data(tree);
    let vadj = gtk::gtk_scrollable_get_vadjustment(d.view.cast());
    if !vadj.is_null() {
        gtk::gtk_adjustment_set_value(vadj, d.pending_scroll);
    }
}

type ClockHandler = unsafe extern "C" fn(*mut c_void, *mut c_void);

unsafe fn tree_dispose(tree: Tree) {
    cancel_scroll_restore(tree);
    let d = data(tree);
    clear_object(&mut d.last_selected);
    clear_object(&mut d.view);
    if !d.selection.is_null() {
        disconnect_by_func(d.selection.cast(), on_selected_item_changed as *const c_void, tree);
        clear_object(&mut d.selection);
    }
    clear_object(&mut d.root);
}

/// Empty rows, model and selection (the content a state holds)
unsafe fn content_init(tree: Tree) {
    let d = data(tree);
    d.root = explorer_row_new_root();
    d.model = gtk::gtk_tree_list_model_new(gobject::g_object_ref((*d.root).children.cast()).cast(), FALSE, FALSE,
                                           Some(create_children), null_mut(), None);
    d.selection = gtk::gtk_single_selection_new(d.model.cast());
    gtk::gtk_single_selection_set_autoselect(d.selection, FALSE);
    gtk::gtk_single_selection_set_can_unselect(d.selection, TRUE);
    gtk::gtk_single_selection_set_selected(d.selection, gtk::GTK_INVALID_LIST_POSITION);
    d.last_selected = null_mut();
}

unsafe fn tree_init(tree: Tree) {
    content_init(tree);
    let d = data(tree);
    connect(d.selection.cast(), c"notify::selected-item", callback!(on_selected_item_changed, SelHandler), tree);

    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", callback!(on_factory_setup, FactoryHandler), tree);
    connect(factory.cast(), c"bind", callback!(on_factory_bind, FactoryHandler), tree);
    connect(factory.cast(), c"unbind", callback!(on_factory_unbind, FactoryHandler), tree);

    let view = gtk::gtk_list_view_new(gobject::g_object_ref(d.selection.cast()).cast(), factory);
    d.view = gobject::g_object_ref_sink(view.cast()).cast();
    connect(d.view.cast(), c"activate", callback!(on_activate, ActivateHandler), tree);
}

// --- Public API ------------------------------------------------------------

/// # Safety
/// GTK initialised.
pub unsafe extern "C" fn explorer_tree_new() -> Tree {
    gobject::g_object_new(explorer_tree_get_type(), std::ptr::null()).cast()
}

/// The GtkListView, to pack in a scrolled window
///
/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_get_widget(tree: Tree) -> *mut Widget {
    if !check(tree, c"explorer_tree_get_widget") {
        return null_mut();
    }
    data(tree).view
}

/// Rows, expansion, selection and scroll position of the tree, kept aside
#[repr(C)]
pub struct ExplorerTreeState {
    root: Row,
    model: *mut gtk::GtkTreeListModel,
    selection: *mut gtk::GtkSingleSelection,
    last_selected: Row,
    scroll: f64,
}

/// Show state's content in the tree (a new empty one if state is NULL;
/// takes ownership of state) and return the content shown until now
///
/// # Safety
/// `tree` a tree, `state` NULL or a state of explorer_tree_swap_state().
pub unsafe extern "C" fn explorer_tree_swap_state(tree: Tree, state: *mut ExplorerTreeState) -> *mut ExplorerTreeState {
    if !check(tree, c"explorer_tree_swap_state") {
        return null_mut();
    }
    let d = data(tree);
    let vadj = gtk::gtk_scrollable_get_vadjustment(d.view.cast());

    let out = gffi::g_malloc0(std::mem::size_of::<ExplorerTreeState>()) as *mut ExplorerTreeState;
    (*out).root = d.root;
    (*out).model = d.model;
    (*out).selection = d.selection;
    (*out).last_selected = d.last_selected;
    (*out).scroll = if vadj.is_null() { 0.0 } else { gtk::gtk_adjustment_get_value(vadj) };
    disconnect_by_func(d.selection.cast(), on_selected_item_changed as *const c_void, tree);

    if !state.is_null() {
        d.root = (*state).root;
        d.model = (*state).model;
        d.selection = (*state).selection;
        d.last_selected = (*state).last_selected;
    } else {
        content_init(tree);
    }
    let d = data(tree);
    connect(d.selection.cast(), c"notify::selected-item", callback!(on_selected_item_changed, SelHandler), tree);
    gtk::gtk_list_view_set_model(d.view.cast(), d.selection.cast());

    cancel_scroll_restore(tree);
    let d = data(tree);
    d.pending_scroll = if state.is_null() { 0.0 } else { (*state).scroll };
    let clock = gtk::gtk_widget_get_frame_clock(d.view);
    if !clock.is_null() {
        // Connected after the window's own layout handler: runs once the
        // rows are allocated
        d.scroll_clock = gobject::g_object_ref(clock.cast()).cast();
        d.scroll_handler = connect(clock.cast(), c"layout", callback!(on_layout_restore_scroll, ClockHandler), tree);
    } else if !vadj.is_null() {
        gtk::gtk_adjustment_set_value(vadj, d.pending_scroll);
    }
    gffi::g_free(state.cast());
    out
}

/// # Safety
/// `state` NULL or a state of explorer_tree_swap_state().
pub unsafe extern "C" fn explorer_tree_state_free(state: *mut ExplorerTreeState) {
    if state.is_null() {
        return;
    }
    clear_object(&mut (*state).last_selected);
    clear_object(&mut (*state).selection); // owns the model
    clear_object(&mut (*state).root);
    gffi::g_free(state.cast());
}

/// Invisible root row: append top-level rows to it
///
/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_get_root(tree: Tree) -> Row {
    if !check(tree, c"explorer_tree_get_root") {
        return null_mut();
    }
    data(tree).root
}

/// Remove every row
///
/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_clear(tree: Tree) {
    if !check(tree, c"explorer_tree_clear") {
        return;
    }
    let d = data(tree);
    clear_object(&mut d.last_selected);
    explorer_row_remove_children(d.root);
}

/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_get_selected(tree: Tree) -> Row {
    if !check(tree, c"explorer_tree_get_selected") {
        return null_mut();
    }
    let list_row = gtk::gtk_single_selection_get_selected_item(data(tree).selection);
    if list_row.is_null() {
        return null_mut();
    }
    let row = gtk::gtk_tree_list_row_get_item(list_row.cast()) as Row;
    if !row.is_null() {
        gobject::g_object_unref(row.cast()); // kept alive by the tree
    }
    row
}

/// Select a visible row and scroll it into view. Selecting the selected row
/// again emits "selection-changed" too. FALSE if the row is not visible.
///
/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_select(tree: Tree, row: Row) -> Gboolean {
    if !check(tree, c"explorer_tree_select") {
        return FALSE;
    }
    let pos = explorer_tree_position(tree, row);
    if pos < 0 {
        return FALSE;
    }
    let d = data(tree);
    if gtk::gtk_single_selection_get_selected(d.selection) == pos as c_uint {
        // Selecting the same row again changes nothing: notify listeners (the
        // preview) explicitly so the action still refreshes them
        emit(tree, SIGNAL_SELECTION_CHANGED);
    } else {
        gtk::gtk_single_selection_set_selected(d.selection, pos as c_uint);
    }
    // Move the keyboard focus row along when the list has the focus
    let d = data(tree);
    let focused = (gtk::gtk_widget_get_state_flags(d.view) & gtk::GTK_STATE_FLAG_FOCUS_WITHIN) != 0;
    gtk::gtk_list_view_scroll_to(d.view.cast(), pos as c_uint,
                                 if focused { gtk::GTK_LIST_SCROLL_FOCUS } else { gtk::GTK_LIST_SCROLL_NONE },
                                 null_mut());
    TRUE
}

/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_unselect_all(tree: Tree) {
    if !check(tree, c"explorer_tree_unselect_all") {
        return;
    }
    gtk::gtk_single_selection_set_selected(data(tree).selection, gtk::GTK_INVALID_LIST_POSITION);
}

/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_is_expanded(tree: Tree, row: Row) -> Gboolean {
    if !check(tree, c"explorer_tree_is_expanded") {
        return FALSE;
    }
    let list_row = list_row_for(tree, row);
    let expanded = !list_row.is_null() && gtk::gtk_tree_list_row_get_expanded(list_row) != FALSE;
    if !list_row.is_null() {
        gobject::g_object_unref(list_row.cast());
    }
    expanded as Gboolean
}

/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_set_expanded(tree: Tree, row: Row, expanded: Gboolean) {
    if !check(tree, c"explorer_tree_set_expanded") {
        return;
    }
    if row.is_null() || (*row).children.is_null() {
        return;
    }
    let list_row = list_row_for(tree, row);
    if list_row.is_null() || gtk::gtk_tree_list_row_get_expanded(list_row) == expanded {
        if !list_row.is_null() {
            gobject::g_object_unref(list_row.cast());
        }
        return;
    }
    let outer = data(tree).toggling;
    data(tree).toggling = row;
    gtk::gtk_tree_list_row_set_expanded(list_row, expanded);
    data(tree).toggling = outer;
    gobject::g_object_unref(list_row.cast());
    after_toggle(tree, row, expanded != FALSE);
}

/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_toggle_expanded(tree: Tree, row: Row) {
    explorer_tree_set_expanded(tree, row, (explorer_tree_is_expanded(tree, row) == FALSE) as Gboolean);
}

/// Expanding a row may rebuild rows (bookmarks, notes): each ancestor is
/// referenced while its own ancestors expand, and skipped once detached
///
/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_expand_to(tree: Tree, row: Row) {
    if !check(tree, c"explorer_tree_expand_to") {
        return;
    }
    let parent = if row.is_null() { null_mut() } else { explorer_row_get_parent(row) };
    if !parent.is_null() {
        gobject::g_object_ref(parent.cast());
        explorer_tree_expand_to(tree, parent);
        if explorer_tree_contains(tree, parent) != FALSE {
            explorer_tree_set_expanded(tree, parent, TRUE);
        }
        gobject::g_object_unref(parent.cast());
    }
}

/// The row is in the tree (not removed by a rebuild)
///
/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_contains(tree: Tree, row: Row) -> Gboolean {
    if !check(tree, c"explorer_tree_contains") {
        return FALSE;
    }
    let mut row = row;
    while !row.is_null() && (*row).is_root == FALSE {
        row = (*row).parent;
    }
    (!row.is_null() && row == data(tree).root) as Gboolean
}

/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_collapse_all(tree: Tree) {
    if !check(tree, c"explorer_tree_collapse_all") {
        return;
    }
    let mut i = 0;
    while i < crate::explorer::explorer_row::explorer_row_n_children(data(tree).root) {
        explorer_tree_set_expanded(tree, crate::explorer::explorer_row::explorer_row_child(data(tree).root, i), FALSE);
        i += 1;
    }
}

/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_n_visible(tree: Tree) -> c_uint {
    if !check(tree, c"explorer_tree_n_visible") {
        return 0;
    }
    gio::g_list_model_get_n_items(data(tree).model.cast())
}

/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_visible_row(tree: Tree, position: c_uint) -> Row {
    if !check(tree, c"explorer_tree_visible_row") {
        return null_mut();
    }
    let list_row = gtk::gtk_tree_list_model_get_row(data(tree).model, position);
    if list_row.is_null() {
        return null_mut();
    }
    let row = gtk::gtk_tree_list_row_get_item(list_row) as Row;
    gobject::g_object_unref(list_row.cast());
    if !row.is_null() {
        gobject::g_object_unref(row.cast()); // kept alive by the tree
    }
    row
}

/// Position among visible rows, -1 if the row is hidden
///
/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_position(tree: Tree, row: Row) -> c_int {
    if !check(tree, c"explorer_tree_position") {
        return -1;
    }
    let list_row = list_row_for(tree, row);
    if list_row.is_null() {
        return -1;
    }
    let pos = gtk::gtk_tree_list_row_get_position(list_row) as c_int;
    gobject::g_object_unref(list_row.cast());
    pos
}

/// Height of one row: rows all have the same height, so the list height
/// divided by the row count
unsafe fn row_height(tree: Tree, vadj: *mut gtk::GtkAdjustment) -> f64 {
    let n = explorer_tree_n_visible(tree);
    let upper = gtk::gtk_adjustment_get_upper(vadj);
    if n > 0 && upper > 0.0 {
        upper / n as f64
    } else {
        0.0
    }
}

/// Scroll so the row sits at `align` of the page (0 top, 0.5 center, 1 bottom)
///
/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_scroll_to(tree: Tree, row: Row, align: f64) {
    if !check(tree, c"explorer_tree_scroll_to") {
        return;
    }
    let pos = explorer_tree_position(tree, row);
    let vadj = gtk::gtk_scrollable_get_vadjustment(data(tree).view.cast());
    let h = if vadj.is_null() { 0.0 } else { row_height(tree, vadj) };
    if pos < 0 || h <= 0.0 {
        return;
    }
    let page = gtk::gtk_adjustment_get_page_size(vadj);
    let value = pos as f64 * h - align * (page - h);
    let max = gtk::gtk_adjustment_get_upper(vadj) - page;
    let max = if max > 0.0 { max } else { 0.0 };
    gtk::gtk_adjustment_set_value(vadj, if value > max { max } else if value < 0.0 { 0.0 } else { value });
}

/// Number of rows fitting in the visible page (at least 1)
///
/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_page_rows(tree: Tree) -> c_int {
    if !check(tree, c"explorer_tree_page_rows") {
        return 1;
    }
    let vadj = gtk::gtk_scrollable_get_vadjustment(data(tree).view.cast());
    let h = if vadj.is_null() { 0.0 } else { row_height(tree, vadj) };
    if h <= 0.0 {
        return 10;
    }
    let n = (gtk::gtk_adjustment_get_page_size(vadj) / h) as c_int;
    if n > 1 {
        n
    } else {
        1
    }
}

/// Row under widget coordinates (x, y) of the list view, NULL if none
///
/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_row_at(tree: Tree, x: f64, y: f64) -> Row {
    if !check(tree, c"explorer_tree_row_at") {
        return null_mut();
    }
    let view = data(tree).view;
    let mut w = gtk::gtk_widget_pick(view, x, y, gtk::GTK_PICK_DEFAULT);
    while !w.is_null() && w != view {
        let row = get_data(w.cast(), ROW_KEY) as Row;
        if !row.is_null() {
            return row;
        }
        // The row widget around the expander: look at its child
        let child = gtk::gtk_widget_get_first_child(w);
        if !child.is_null() && !get_data(child.cast(), ROW_KEY).is_null() && gtk::gtk_widget_get_parent(w) == view {
            return get_data(child.cast(), ROW_KEY) as Row;
        }
        w = gtk::gtk_widget_get_parent(w);
    }
    null_mut()
}

/// The safe API: a live tree satisfies the contracts of the functions
/// above; rows cross as counted `RowObj` references
impl ExplorerTreeObj {
    /// The tree behind a raw pointer (a new reference), None for NULL
    ///
    /// # Safety
    /// `tree` NULL or a live tree.
    pub unsafe fn from_raw(tree: Tree) -> Option<ExplorerTreeObj> {
        if tree.is_null() {
            None
        } else {
            Some(glib::translate::from_glib_none(tree as *mut <ExplorerTreeObj as ObjectType>::GlibType))
        }
    }

    fn raw(&self) -> Tree {
        self.as_ptr().cast()
    }

    fn row(r: Row) -> Option<RowObj> {
        // SAFETY: a row of the tree, alive while it stays in it
        unsafe { RowObj::from_raw(r) }
    }

    /// The list view
    pub fn widget(&self) -> gtk4::Widget {
        // SAFETY: the tree's view, made with it
        unsafe { from_glib_none(explorer_tree_get_widget(self.raw())) }
    }
    /// The invisible root: top-level rows are its children
    pub fn root(&self) -> RowObj {
        // SAFETY: a live tree; its root lives as long as it
        Self::row(unsafe { explorer_tree_get_root(self.raw()) }).expect("the tree's root")
    }
    pub fn clear(&self) {
        // SAFETY: a live tree
        unsafe { explorer_tree_clear(self.raw()) }
    }
    pub fn selected(&self) -> Option<RowObj> {
        // SAFETY: a live tree
        Self::row(unsafe { explorer_tree_get_selected(self.raw()) })
    }
    /// Select a visible row (false when it is not visible)
    pub fn select(&self, row: &RowObj) -> bool {
        // SAFETY: a live tree and row
        unsafe { explorer_tree_select(self.raw(), row.as_raw()) != FALSE }
    }
    pub fn unselect_all(&self) {
        // SAFETY: a live tree
        unsafe { explorer_tree_unselect_all(self.raw()) }
    }
    pub fn is_expanded(&self, row: &RowObj) -> bool {
        // SAFETY: a live tree and row
        unsafe { explorer_tree_is_expanded(self.raw(), row.as_raw()) != FALSE }
    }
    pub fn set_expanded(&self, row: &RowObj, expanded: bool) {
        // SAFETY: a live tree and row
        unsafe { explorer_tree_set_expanded(self.raw(), row.as_raw(), expanded as Gboolean) }
    }
    pub fn toggle_expanded(&self, row: &RowObj) {
        // SAFETY: a live tree and row
        unsafe { explorer_tree_toggle_expanded(self.raw(), row.as_raw()) }
    }
    /// Expand the rows above `row`
    pub fn expand_to(&self, row: &RowObj) {
        // SAFETY: a live tree and row
        unsafe { explorer_tree_expand_to(self.raw(), row.as_raw()) }
    }
    /// The row is in the tree (not removed by a rebuild)
    pub fn contains(&self, row: &RowObj) -> bool {
        // SAFETY: a live tree and row
        unsafe { explorer_tree_contains(self.raw(), row.as_raw()) != FALSE }
    }
    pub fn collapse_all(&self) {
        // SAFETY: a live tree
        unsafe { explorer_tree_collapse_all(self.raw()) }
    }
    pub fn n_visible(&self) -> c_uint {
        // SAFETY: a live tree
        unsafe { explorer_tree_n_visible(self.raw()) }
    }
    pub fn visible_row(&self, position: c_uint) -> Option<RowObj> {
        // SAFETY: a live tree
        Self::row(unsafe { explorer_tree_visible_row(self.raw(), position) })
    }
    /// Position among the visible rows, None when hidden
    pub fn position(&self, row: &RowObj) -> Option<c_uint> {
        // SAFETY: a live tree and row
        let p = unsafe { explorer_tree_position(self.raw(), row.as_raw()) };
        (p >= 0).then_some(p as c_uint)
    }
    /// Scroll so the row sits at `align` of the page (0 top, 1 bottom)
    pub fn scroll_to(&self, row: Option<&RowObj>, align: f64) {
        // SAFETY: a live tree, NULL or a live row
        unsafe { explorer_tree_scroll_to(self.raw(), row.map_or(null_mut(), |r| r.as_raw()), align) }
    }
    pub fn page_rows(&self) -> c_int {
        // SAFETY: a live tree
        unsafe { explorer_tree_page_rows(self.raw()) }
    }
    /// The row under (x, y) of the list view
    pub fn row_at(&self, x: f64, y: f64) -> Option<RowObj> {
        // SAFETY: a live tree
        Self::row(unsafe { explorer_tree_row_at(self.raw(), x, y) })
    }
}
