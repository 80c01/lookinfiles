//! The breakdown of the Disk Usage tab (src/diskuse/disk_usage_list.h): a
//! GtkColumnView of the folders and files of one folder (name, share with a
//! bar, size, files, last change), largest first, sorted by a click on a
//! column header. The largest files of the folder are listed, the others
//! summed up in one row. While the scan runs it shows the folders of the
//! root done so far. Read only.
//!
//! Written on the C API of GTK, as the C was; its rows are a GObject type
//! of glib-rs (DuRow).

use crate::capi::path_copy::{path_copy, PATH_COPY_ABSOLUTE};
use crate::core::app_types::AppData;
use crate::core::disk_scan::{disk_node_other_files_count, disk_node_other_files_size, disk_node_path, DiskFile,
                             DiskNode, DiskScanSnapshot};
use crate::core::disk_stats::{disk_format_percent, disk_percent};
use crate::explorer::nav_keys::nav_keys_lookup;
use crate::gettext::{ntr, tr};
use crate::glib::{array_items, ptr_array_items};
use crate::theme::icons::{file_type_image_new, file_type_image_set};
use crate::widgets::focus_route::focus_route_attach_list;
use crate::widgets::panels::app_nav_style;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib, IntoGlibPtr};
use gtk4::pango::ffi as pango;
use std::cell::UnsafeCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;

const LIST_KEY: &CStr = c"lookin-disk-usage-list";
const COLUMN_KEY: &CStr = c"lookin-disk-usage-column";
const ITEM_KEY: &CStr = c"lookin-disk-usage-item";

// DuColumn
const COL_NAME: c_int = 0;
const COL_SHARE: c_int = 1;
const COL_SIZE: c_int = 2;
const COL_FILES: c_int = 3;
const COL_DATE: c_int = 4;

// NavPrefix, NavAction
const NAV_PREFIX_NONE: c_int = 0;
const NAV_FORWARD: c_int = 5;
const NAV_BACKWARD: c_int = 6;

#[derive(Clone, Copy, PartialEq, Default)]
enum RowKind {
    #[default]
    Dir,
    File,
    /// the files not listed, summed up
    Other,
}

/// One row, as shown
pub struct RowData {
    kind: RowKind,
    /// shown name
    name: *mut c_char,
    /// full path, NULL for RowKind::Other
    path: *mut c_char,
    size: u64,
    /// size of the folder shown: the share
    total: u64,
    /// files inside (folders), counted (RowKind::Other), 0 (files)
    files: u64,
    mtime: i64,
    /// folder, borrowed; NULL while the scan runs
    node: *mut DiskNode,
    unreadable: bool,
}

impl Default for RowData {
    fn default() -> Self {
        RowData { kind: RowKind::Dir, name: null_mut(), path: null_mut(), size: 0, total: 0, files: 0, mtime: 0,
                  node: null_mut(), unreadable: false }
    }
}

impl Drop for RowData {
    fn drop(&mut self) {
        // SAFETY: strings of g_strdup() / g_build_filename(), owned
        unsafe {
            gffi::g_free(self.name.cast());
            gffi::g_free(self.path.cast());
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct DuRow {
        pub(super) d: UnsafeCell<RowData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DuRow {
        const NAME: &'static str = "DuRow";
        type Type = super::DuRow;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for DuRow {}
}

glib::wrapper! {
    pub struct DuRow(ObjectSubclass<imp::DuRow>);
}

/// A DuRow as a pointer
type Row = *mut gobject::GObject;

/// The data of a row (alive as long as it)
unsafe fn row_of<'a>(r: Row) -> &'a mut RowData {
    let obj: Borrowed<DuRow> = from_glib_borrow(r as *mut <DuRow as glib::object::ObjectType>::GlibType);
    &mut *obj.imp().d.get()
}

fn row_type() -> gffi::GType {
    use glib::prelude::StaticType;
    DuRow::static_type().into_glib()
}

/// DiskUsageListHandlers
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DiskUsageListHandlers {
    pub activate: Option<unsafe extern "C" fn(data: *mut c_void, folder: *mut DiskNode, path: *const c_char)>,
    pub up: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub reveal: Option<unsafe extern "C" fn(data: *mut c_void, path: *const c_char)>,
    pub exclude: Option<unsafe extern "C" fn(data: *mut c_void, path: *const c_char)>,
    pub selected: Option<unsafe extern "C" fn(data: *mut c_void, name: *const c_char)>,
    pub data: *mut c_void,
}

struct DuList {
    app: *mut AppData,
    handlers: DiskUsageListHandlers,
    store: *mut gio::GListStore,
    selection: *mut gtk::GtkSingleSelection,
    view: *mut Widget,
    /// folders of the root shown while the scan runs
    shown_top: c_uint,
    /// the row of the root's files shown while it runs
    shown_files: bool,
}

/// An extern "C" callback of any signature as the GCallback g_signal_connect_data() takes
macro_rules! callback {
    ($f:expr, $t:ty) => {
        Some(std::mem::transmute::<$t, unsafe extern "C" fn()>($f))
    };
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

fn cell_chars(col: c_int) -> c_int {
    match col {
        COL_NAME => 24,
        COL_SHARE => 7,
        COL_SIZE => 10,
        COL_FILES => 8,
        COL_DATE => 10,
        _ => 8,
    }
}

unsafe fn date_text(mtime: i64) -> *mut c_char {
    if mtime <= 0 {
        return gffi::g_strdup(c"".as_ptr());
    }
    let dt = gffi::g_date_time_new_from_unix_local(mtime);
    if dt.is_null() {
        return gffi::g_strdup(c"".as_ptr());
    }
    let text = gffi::g_date_time_format(dt, c"%Y-%m-%d".as_ptr());
    gffi::g_date_time_unref(dt);
    text
}

/// Text of a cell (not the name or the share)
unsafe fn cell_text(r: &RowData, col: c_int) -> *mut c_char {
    match col {
        COL_SIZE => {
            if r.unreadable {
                gffi::g_strdup(c"?".as_ptr())
            } else {
                gffi::g_format_size(r.size)
            }
        }
        COL_FILES => {
            if r.kind == RowKind::File {
                gffi::g_strdup(c"".as_ptr())
            } else if r.unreadable {
                gffi::g_strdup(c"?".as_ptr())
            } else {
                gffi::g_strdup_printf(c"%lu".as_ptr(), r.files as std::ffi::c_ulong)
            }
        }
        COL_DATE => date_text(r.mtime),
        _ => gffi::g_strdup(c"".as_ptr()),
    }
}

type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);
type PressedHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);

unsafe extern "C" fn on_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, data: *mut c_void) {
    let col = data as isize as c_int;
    let child;
    if col == COL_NAME {
        child = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
        gtk::gtk_box_append(child.cast(), file_type_image_new());
        let label = gtk::gtk_label_new(null());
        gtk::gtk_label_set_xalign(label.cast(), 0.0);
        gtk::gtk_label_set_ellipsize(label.cast(), pango::PANGO_ELLIPSIZE_MIDDLE);
        gtk::gtk_label_set_width_chars(label.cast(), cell_chars(col));
        gtk::gtk_widget_set_hexpand(label, 1);
        gtk::gtk_box_append(child.cast(), label);
    } else if col == COL_SHARE {
        child = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
        let bar = gtk::gtk_level_bar_new_for_interval(0.0, 1.0);
        gtk::gtk_level_bar_remove_offset_value(bar.cast(), c"low".as_ptr());
        gtk::gtk_level_bar_remove_offset_value(bar.cast(), c"high".as_ptr());
        gtk::gtk_level_bar_remove_offset_value(bar.cast(), c"full".as_ptr());
        gtk::gtk_widget_set_valign(bar, gtk::GTK_ALIGN_CENTER);
        gtk::gtk_widget_set_size_request(bar, 90, -1);
        gtk::gtk_widget_set_hexpand(bar, 1);
        gtk::gtk_box_append(child.cast(), bar);
        let label = gtk::gtk_label_new(null());
        gtk::gtk_label_set_xalign(label.cast(), 1.0);
        gtk::gtk_label_set_width_chars(label.cast(), cell_chars(col));
        gtk::gtk_widget_add_css_class(label, c"du-num".as_ptr());
        gtk::gtk_box_append(child.cast(), label);
    } else {
        child = gtk::gtk_label_new(null());
        gtk::gtk_label_set_xalign(child.cast(), if col == COL_DATE { 0.0 } else { 1.0 });
        gtk::gtk_label_set_width_chars(child.cast(), cell_chars(col));
        gtk::gtk_widget_add_css_class(child, c"du-num".as_ptr());
    }
    gobject::g_object_set_data(child.cast(), COLUMN_KEY.as_ptr(), data);
    gobject::g_object_set_data(child.cast(), ITEM_KEY.as_ptr(), item.cast());
    let menu = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(menu.cast(), gdk::GDK_BUTTON_SECONDARY as c_uint);
    connect(menu.cast(), c"pressed", callback!(on_cell_menu, PressedHandler).unwrap(), null_mut());
    gtk::gtk_widget_add_controller(child, menu.cast());
    gtk::gtk_list_item_set_child(item, child);
}

unsafe extern "C" fn on_bind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, data: *mut c_void) {
    let col = data as isize as c_int;
    let r = row_of(gtk::gtk_list_item_get_item(item).cast());
    let child = gtk::gtk_list_item_get_child(item);
    if col == COL_NAME {
        let image = gtk::gtk_widget_get_first_child(child);
        let label = gtk::gtk_widget_get_next_sibling(image);
        file_type_image_set(image, if r.kind == RowKind::Other { c"".as_ptr() } else { r.name },
                            (r.kind == RowKind::Dir) as c_int);
        if r.unreadable {
            // TRANSLATORS: a folder that could not be read
            let format = tr("%s (unreadable)");
            let text = gffi::g_strdup_printf(format.as_ptr(), r.name);
            gtk::gtk_label_set_text(label.cast(), text);
            gffi::g_free(text.cast());
        } else {
            gtk::gtk_label_set_text(label.cast(), r.name);
        }
        gtk::gtk_widget_set_tooltip_text(label, r.path);
        if r.kind == RowKind::Other || r.unreadable {
            gtk::gtk_widget_add_css_class(label, c"cell-muted".as_ptr());
        } else {
            gtk::gtk_widget_remove_css_class(label, c"cell-muted".as_ptr());
        }
    } else if col == COL_SHARE {
        let bar = gtk::gtk_widget_get_first_child(child);
        let label = gtk::gtk_widget_get_next_sibling(bar);
        gtk::gtk_level_bar_set_value(bar.cast(), (disk_percent(r.size, r.total) / 100.0).clamp(0.0, 1.0));
        let text = disk_format_percent(r.size, r.total);
        gtk::gtk_label_set_text(label.cast(), text);
        gffi::g_free(text.cast());
    } else {
        let text = cell_text(r, col);
        gtk::gtk_label_set_text(child.cast(), text);
        gffi::g_free(text.cast());
    }
}

fn cmp_u64(a: u64, b: u64) -> c_int {
    (a > b) as c_int - (a < b) as c_int
}

unsafe fn compare_column(a: &RowData, b: &RowData, col: c_int) -> c_int {
    match col {
        COL_NAME => gffi::g_utf8_collate(a.name, b.name),
        COL_SHARE | COL_SIZE => cmp_u64(a.size, b.size),
        COL_FILES => cmp_u64(a.files, b.files),
        COL_DATE => (a.mtime > b.mtime) as c_int - (a.mtime < b.mtime) as c_int,
        _ => 0,
    }
}

/// Ties by name: a stable order
unsafe extern "C" fn compare(a: gffi::gconstpointer, b: gffi::gconstpointer, data: *mut c_void) -> c_int {
    let (a, b) = (row_of(a as Row), row_of(b as Row));
    let c = compare_column(a, b, data as isize as c_int);
    if c != 0 {
        c
    } else {
        gffi::g_utf8_collate(a.name, b.name)
    }
}

unsafe fn add_column(view: *mut Widget, title: &CStr, col: c_int, expand: bool) -> *mut gtk::GtkColumnViewColumn {
    let factory = gtk::gtk_signal_list_item_factory_new();
    let data = col as isize as *mut c_void;
    connect(factory.cast(), c"setup", callback!(on_setup, FactoryHandler).unwrap(), data);
    connect(factory.cast(), c"bind", callback!(on_bind, FactoryHandler).unwrap(), data);
    let c = gtk::gtk_column_view_column_new(title.as_ptr(), factory);
    gtk::gtk_column_view_column_set_expand(c, expand as Gboolean);
    gtk::gtk_column_view_column_set_resizable(c, 1);
    let sorter = gtk::gtk_custom_sorter_new(Some(compare), data, None);
    gtk::gtk_column_view_column_set_sorter(c, sorter.cast());
    gobject::g_object_unref(sorter.cast());
    gtk::gtk_column_view_append_column(view.cast(), c);
    gobject::g_object_unref(c.cast());
    c
}

unsafe fn list_state(list: *mut Widget) -> *mut DuList {
    if list.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(list.cast(), LIST_KEY.as_ptr()) as *mut DuList
    }
}

unsafe fn selected_row(dl: *const DuList) -> Row {
    if dl.is_null() {
        null_mut()
    } else {
        gtk::gtk_single_selection_get_selected_item((*dl).selection).cast()
    }
}

unsafe fn activate_row(dl: *const DuList, r: Row) {
    if r.is_null() {
        return;
    }
    let d = row_of(r);
    let h = (*dl).handlers;
    let Some(activate) = h.activate else { return };
    if d.kind == RowKind::Other {
        return;
    }
    activate(h.data, if d.kind == RowKind::Dir { d.node } else { null_mut() }, d.path);
}

unsafe extern "C" fn on_activate(_view: *mut gtk::GtkColumnView, position: c_uint, data: *mut c_void) {
    let dl = data as *const DuList;
    let r = gio::g_list_model_get_item((*dl).selection.cast(), position) as Row;
    activate_row(dl, r);
    if !r.is_null() {
        gobject::g_object_unref(r);
    }
}

unsafe fn go_up(dl: *const DuList) {
    let h = (*dl).handlers;
    if let Some(up) = h.up {
        up(h.data);
    }
}

/// After the list's navigation keys (focus_route_attach_list()), which leave
/// Left / Right and Enter: into the folder, back to its parent
unsafe extern "C" fn on_key(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                            state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let dl = data as *const DuList;
    let mods = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK);
    if keyval == gdk::GDK_KEY_BackSpace as c_uint && mods == 0 {
        go_up(dl);
        return 1;
    }
    if (keyval == gdk::GDK_KEY_Up as c_uint || keyval == gdk::GDK_KEY_KP_Up as c_uint) && mods == gdk::GDK_ALT_MASK {
        go_up(dl);
        return 1;
    }
    let mut next = NAV_PREFIX_NONE;
    match nav_keys_lookup(app_nav_style((*dl).app), NAV_PREFIX_NONE, keyval, state, &mut next) {
        NAV_FORWARD => {
            let r = selected_row(dl);
            if !r.is_null() && row_of(r).kind == RowKind::Dir {
                activate_row(dl, r);
            }
            1
        }
        NAV_BACKWARD => {
            go_up(dl);
            1
        }
        _ => 0,
    }
}

// The context menu

#[derive(Clone, Copy)]
enum MenuAction {
    Open = 0,
    Reveal = 1,
    CopyPath = 2,
    Exclude = 3,
}

struct MenuRun {
    dl: *const DuList,
    action: c_int,
    /// owned ref
    row: Row,
}

unsafe extern "C" fn run_menu_action(data: *mut c_void) -> Gboolean {
    let m = Box::from_raw(data as *mut MenuRun);
    let dl = m.dl;
    let h = (*dl).handlers;
    let d = row_of(m.row);
    match m.action {
        0 => activate_row(dl, m.row),
        1 => {
            if let Some(reveal) = h.reveal {
                reveal(h.data, d.path);
            }
        }
        2 => path_copy((*dl).app, d.path, PATH_COPY_ABSOLUTE),
        3 => {
            if let Some(exclude) = h.exclude {
                exclude(h.data, d.path);
            }
        }
        _ => {}
    }
    gobject::g_object_unref(m.row);
    gffi::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_menu_item(button: *mut gtk::GtkButton, data: *mut c_void) {
    let popover = data as *mut Widget;
    let m = MenuRun {
        dl: gobject::g_object_get_data(popover.cast(), LIST_KEY.as_ptr()) as *const DuList,
        row: gobject::g_object_ref(gobject::g_object_get_data(popover.cast(), ITEM_KEY.as_ptr()).cast()).cast(),
        action: gobject::g_object_get_data(button.cast(), COLUMN_KEY.as_ptr()) as isize as c_int,
    };
    gtk::gtk_popover_popdown(popover.cast());
    gffi::g_idle_add(Some(run_menu_action), Box::into_raw(Box::new(m)).cast());
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

unsafe fn menu_item(bx: *mut Widget, popover: *mut Widget, text: &CStr, hint: Option<&CStr>, action: MenuAction) {
    let btn = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(btn.cast(), 0);
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 24);
    let label = gtk::gtk_label_new(text.as_ptr());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(label, 1);
    gtk::gtk_box_append(row.cast(), label);
    if let Some(hint) = hint {
        let key = gtk::gtk_label_new(hint.as_ptr());
        gtk::gtk_widget_add_css_class(key, c"dim-label".as_ptr());
        gtk::gtk_box_append(row.cast(), key);
    }
    gtk::gtk_button_set_child(btn.cast(), row);
    gobject::g_object_set_data(btn.cast(), COLUMN_KEY.as_ptr(), action as isize as *mut c_void);
    connect(btn.cast(), c"clicked", callback!(on_menu_item, ClickedHandler).unwrap(), popover.cast());
    gtk::gtk_box_append(bx.cast(), btn);
}

unsafe extern "C" fn unparent_idle(data: *mut c_void) -> Gboolean {
    gtk::gtk_widget_unparent(data.cast());
    gobject::g_object_unref(data.cast());
    gffi::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_popover_closed(popover: *mut gtk::GtkPopover, _data: *mut c_void) {
    gffi::g_idle_add(Some(unparent_idle), gobject::g_object_ref(popover.cast()).cast());
}

unsafe extern "C" fn unref(data: *mut c_void) {
    gobject::g_object_unref(data.cast());
}

type ClosedHandler = unsafe extern "C" fn(*mut gtk::GtkPopover, *mut c_void);

unsafe extern "C" fn on_cell_menu(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, x: f64, y: f64,
                                  _data: *mut c_void) {
    let cell = gtk::gtk_event_controller_get_widget(gesture.cast());
    let item = gobject::g_object_get_data(cell.cast(), ITEM_KEY.as_ptr()) as *mut gtk::GtkListItem;
    let r: Row = if item.is_null() { null_mut() } else { gtk::gtk_list_item_get_item(item).cast() };
    let view = gtk::gtk_widget_get_ancestor(cell, gtk::gtk_column_view_get_type());
    let dl = if view.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(view.cast(), LIST_KEY.as_ptr()) as *mut DuList
    };
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    if r.is_null() || dl.is_null() || row_of(r).kind == RowKind::Other {
        return;
    }
    let d = row_of(r);
    gtk::gtk_single_selection_set_selected((*dl).selection, gtk::gtk_list_item_get_position(item));
    gtk::gtk_widget_grab_focus(view);

    let point = gtk4::graphene::ffi::graphene_point_t { x: x as f32, y: y as f32 };
    let mut at = gtk4::graphene::ffi::graphene_point_t { x: 0.0, y: 0.0 };
    if gtk::gtk_widget_compute_point(cell, view, &point, &mut at) == 0 {
        at = gtk4::graphene::ffi::graphene_point_t { x: 0.0, y: 0.0 };
    }
    let popover = gtk::gtk_popover_new();
    gtk::gtk_widget_set_parent(popover, view);
    gtk::gtk_popover_set_has_arrow(popover.cast(), 0);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    let rect = gdk::GdkRectangle { x: at.x as c_int, y: at.y as c_int, width: 1, height: 1 };
    gtk::gtk_popover_set_pointing_to(popover.cast(), &rect);
    gtk::gtk_widget_set_halign(popover, gtk::GTK_ALIGN_START);
    gobject::g_object_set_data(popover.cast(), LIST_KEY.as_ptr(), dl.cast());
    gobject::g_object_set_data_full(popover.cast(), ITEM_KEY.as_ptr(), gobject::g_object_ref(r.cast()).cast(),
                                    Some(unref));

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    if d.kind == RowKind::Dir && !d.node.is_null() {
        menu_item(bx, popover, &tr("Open Folder"), Some(c"Enter"), MenuAction::Open);
    }
    menu_item(bx, popover, &tr("Show in Explorer"), (d.kind == RowKind::File).then_some(c"Enter"), MenuAction::Reveal);
    menu_item(bx, popover, &tr("Copy Path"), None, MenuAction::CopyPath);
    if (*dl).handlers.exclude.is_some() {
        gtk::gtk_box_append(bx.cast(), gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL));
        menu_item(bx, popover, &tr("Exclude from the Calculation"), None, MenuAction::Exclude);
    }
    gtk::gtk_popover_set_child(popover.cast(), bx);
    connect(popover.cast(), c"closed", callback!(on_popover_closed, ClosedHandler).unwrap(), null_mut());
    gtk::gtk_popover_popup(popover.cast());
}

type NotifyHandler = unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void);

unsafe extern "C" fn on_selection_changed(_selection: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec,
                                          data: *mut c_void) {
    let dl = data as *const DuList;
    let r = selected_row(dl);
    let h = (*dl).handlers;
    if let Some(selected) = h.selected {
        selected(h.data, if r.is_null() { null() } else { row_of(r).name });
    }
}

unsafe extern "C" fn list_free(data: *mut c_void) {
    let dl = Box::from_raw(data as *mut DuList);
    gobject::g_object_unref(dl.selection.cast()); // holds the sorted model, which holds the store
    gobject::g_object_unref(dl.store.cast());
}

type ActivateHandler = unsafe extern "C" fn(*mut gtk::GtkColumnView, c_uint, *mut c_void);
type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType,
                                       *mut c_void) -> Gboolean;

/// The list in its scrolled window; the navigation keys of the global mode
/// move in it (focus_route_attach_list())
///
/// # Safety
/// `app` is the application's data; `handlers` NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_list_new(app: *mut AppData, handlers: *const DiskUsageListHandlers) -> *mut Widget {
    let handlers = handlers.as_ref().copied().unwrap_or(DiskUsageListHandlers { activate: None, up: None,
                                                                                 reveal: None, exclude: None,
                                                                                 selected: None, data: null_mut() });
    let store = gio::g_list_store_new(row_type());
    let view = gtk::gtk_column_view_new(null_mut());
    let dl = Box::into_raw(Box::new(DuList { app, handlers, store, selection: null_mut(), view, shown_top: 0,
                                             shown_files: false }));
    gtk::gtk_widget_set_name(view, c"disk-usage-list".as_ptr());
    gtk::gtk_widget_add_css_class(view, c"data-table".as_ptr());
    gtk::gtk_column_view_set_show_column_separators(view.cast(), 0);
    add_column(view, &tr("Name"), COL_NAME, true);
    add_column(view, &tr("Share"), COL_SHARE, true);
    let size = add_column(view, &tr("Size"), COL_SIZE, false);
    add_column(view, &tr("Files"), COL_FILES, false);
    add_column(view, &tr("Last Change"), COL_DATE, false);

    let sorter = gtk::gtk_column_view_get_sorter(view.cast());
    let sorted = gtk::gtk_sort_list_model_new(gobject::g_object_ref(store.cast()).cast(),
                                              gobject::g_object_ref(sorter.cast()).cast());
    let selection = gtk::gtk_single_selection_new(sorted.cast());
    (*dl).selection = selection;
    gtk::gtk_single_selection_set_autoselect(selection, 1);
    gtk::gtk_column_view_set_model(view.cast(), selection.cast());
    gtk::gtk_column_view_sort_by_column(view.cast(), size, gtk::GTK_SORT_DESCENDING);
    connect(view.cast(), c"activate", callback!(on_activate, ActivateHandler).unwrap(), dl.cast());
    connect(selection.cast(), c"notify::selected", callback!(on_selection_changed, NotifyHandler).unwrap(), dl.cast());
    gobject::g_object_set_data(view.cast(), LIST_KEY.as_ptr(), dl.cast());
    focus_route_attach_list(app, view, selection);
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", callback!(on_key, KeyHandler).unwrap(), dl.cast());
    gtk::gtk_widget_add_controller(view, keys);

    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_hexpand(scroll, 1);
    gtk::gtk_widget_set_vexpand(scroll, 1);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), view);
    gobject::g_object_set_data_full(scroll.cast(), LIST_KEY.as_ptr(), dl.cast(), Some(list_free));
    scroll
}

/// The column view inside, to focus
///
/// # Safety
/// `list` is NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_list_view(list: *mut Widget) -> *mut Widget {
    let dl = list_state(list);
    if dl.is_null() {
        null_mut()
    } else {
        (*dl).view
    }
}

unsafe fn row_new(kind: RowKind, name: *const c_char, path: *mut c_char, size: u64, total: u64) -> Row {
    let obj: DuRow = glib::Object::new();
    let r: Row = IntoGlibPtr::<*mut <DuRow as glib::object::ObjectType>::GlibType>::into_glib_ptr(obj).cast();
    let d = row_of(r);
    d.kind = kind;
    d.name = gffi::g_strdup(name);
    d.path = path;
    d.size = size;
    d.total = total;
    r
}

unsafe fn folder_row(n: &DiskNode, parent_path: *const c_char, total: u64) -> Row {
    let r = row_new(RowKind::Dir, n.name, gffi::g_build_filename(parent_path, n.name, null::<c_char>()), n.size, total);
    let d = row_of(r);
    d.files = n.n_files;
    d.mtime = n.mtime;
    d.unreadable = n.unreadable != 0;
    r
}

/// The row of the files not listed: "12 other files" or, when none of them
/// is listed, "12 files"
unsafe fn other_row(count: u64, size: u64, total: u64, all: bool) -> Row {
    let num = gffi::g_strdup_printf(c"%lu".as_ptr(), count as std::ffi::c_ulong);
    // TRANSLATORS: %s is a number of files
    let format = if all { ntr("%s file", "%s files", count) } else { ntr("%s other file", "%s other files", count) };
    let name = gffi::g_strdup_printf(format.as_ptr(), num);
    let r = row_new(RowKind::Other, name, null_mut(), size, total);
    row_of(r).files = count;
    gffi::g_free(name.cast());
    gffi::g_free(num.cast());
    r
}

/// Select the row named select (else the first)
unsafe fn select_name(dl: &DuList, select: *const c_char) {
    let model: *mut gio::GListModel = dl.selection.cast();
    let n = gio::g_list_model_get_n_items(model);
    let mut pos = 0;
    if !select.is_null() {
        for i in 0..n {
            let r = gio::g_list_model_get_item(model, i) as Row;
            let found = gffi::g_strcmp0(row_of(r).name, select) == 0;
            gobject::g_object_unref(r);
            if found {
                pos = i;
                break;
            }
        }
    }
    if n > 0 {
        gtk::gtk_single_selection_set_selected(dl.selection, pos);
        gtk::gtk_column_view_scroll_to(dl.view.cast(), pos, null_mut(),
                                       gtk::GTK_LIST_SCROLL_FOCUS | gtk::GTK_LIST_SCROLL_SELECT, null_mut());
    }
}

/// Put the rows in the list, the one named select selected (else the first)
unsafe fn set_rows(dl: &DuList, rows: &mut Vec<Row>, select: *const c_char) {
    let n = gio::g_list_model_get_n_items(dl.store.cast());
    gio::g_list_store_splice(dl.store, 0, n, rows.as_mut_ptr().cast(), rows.len() as c_uint);
    for &r in rows.iter() {
        gobject::g_object_unref(r);
    }
    rows.clear();
    select_name(dl, select);
}

/// Select the row named name (scrolled to)
///
/// # Safety
/// `list` is NULL or a widget, `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_list_select(list: *mut Widget, name: *const c_char) {
    let dl = list_state(list);
    if !dl.is_null() && !name.is_null() {
        select_name(&*dl, name);
    }
}

/// Show the folders and files of node (the whole tree is read; the nodes
/// are borrowed until the next call); select is the name of the row to
/// select, NULL for the first
///
/// # Safety
/// `list` is NULL or a widget; `node` NULL or a node; `select` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_list_show_node(list: *mut Widget, node: *mut DiskNode, select: *const c_char) {
    let dl = list_state(list);
    if dl.is_null() {
        return;
    }
    let dl = &mut *dl;
    dl.shown_top = 0;
    dl.shown_files = false;
    let mut rows: Vec<Row> = Vec::new();
    if let Some(n) = node.as_ref() {
        let path = disk_node_path(node);
        for &c in ptr_array_items::<DiskNode>(n.children) {
            let r = folder_row(&*c, path, n.size);
            row_of(r).node = c;
            rows.push(r);
        }
        for f in array_items::<DiskFile>(n.files) {
            let r = row_new(RowKind::File, f.name, gffi::g_build_filename(path, f.name, null::<c_char>()), f.size,
                            n.size);
            row_of(r).mtime = f.mtime;
            rows.push(r);
        }
        let other = disk_node_other_files_count(node);
        if other > 0 {
            rows.push(other_row(other, disk_node_other_files_size(node), n.size, false));
        }
        gffi::g_free(path.cast());
    }
    set_rows(dl, &mut rows, select);
}

/// While the scan runs: the folders of the root done so far and its files
///
/// # Safety
/// `list` is NULL or a widget; `root` a C string; `snap` NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_list_show_progress(list: *mut Widget, root: *const c_char,
                                                       snap: *const DiskScanSnapshot) {
    let dl = list_state(list);
    if dl.is_null() || snap.is_null() || (*snap).top.is_null() {
        return;
    }
    let dl = &mut *dl;
    let snap = &*snap;
    let files = snap.top_total > 0 || snap.root_files_count > 0;
    let top = ptr_array_items::<DiskNode>(snap.top);
    if top.len() as c_uint == dl.shown_top && files == dl.shown_files {
        return; // nothing new
    }
    let selected = disk_usage_list_selected_name(list);
    let mut rows: Vec<Row> = Vec::new();
    for &c in top {
        rows.push(folder_row(&*c, root, snap.size));
    }
    if snap.root_files_count > 0 {
        rows.push(other_row(snap.root_files_count, snap.root_files_size, snap.size, true));
    }
    set_rows(dl, &mut rows, selected);
    gffi::g_free(selected.cast());
    dl.shown_top = top.len() as c_uint;
    dl.shown_files = files;
}

/// No rows
///
/// # Safety
/// `list` is NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_list_clear(list: *mut Widget) {
    let dl = list_state(list);
    if dl.is_null() {
        return;
    }
    gio::g_list_store_remove_all((*dl).store);
    (*dl).shown_top = 0;
    (*dl).shown_files = false;
}

/// Name of the selected row, NULL if none (owned)
///
/// # Safety
/// `list` is NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_list_selected_name(list: *mut Widget) -> *mut c_char {
    let r = selected_row(list_state(list));
    if r.is_null() {
        null_mut()
    } else {
        gffi::g_strdup(row_of(r).name)
    }
}
