//! The results of the Deep Search tab (src/search/deep_search_list.h): a
//! sorted GtkColumnView of the entries found (name, folder below the one
//! searched, size, last change; with a content, the matches and the first
//! matching line), filled while the search runs. Enter or a double click
//! shows the entry in the explorer, Ctrl+Enter opens a file in an editor
//! tab at its first match, Space previews it; the right-click menu does
//! both and copies the path. A range (deep_search_list_set_range(), the
//! bars of deep_search_charts) shows only the files in it.
//!
//! Written on the C API of GTK, as the C was; the row is a glib-rs
//! subclass (DsRow).

use crate::core::path_copy::{path_copy, PATH_COPY_ABSOLUTE};
use crate::core::app_types::AppData;
use crate::core::date_bins::date_bins_day_of;
use crate::gettext::tr_static;
use crate::glib::cstr;
use crate::search::deep_search::{deep_hit_free, DeepHit};
use crate::search::deep_search_charts::DeepSearchRange;
use crate::theme::icons::{file_type_image_new, file_type_image_set};
use crate::widgets::focus_route::focus_route_attach_list;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::prelude::*;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib};
use std::cell::UnsafeCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const LIST_KEY: &CStr = c"lookin-deep-search-list";
const COLUMN_KEY: &CStr = c"lookin-deep-search-column";
const ITEM_KEY: &CStr = c"lookin-deep-search-item";

// DsColumn
const COL_NAME: c_int = 0;
const COL_FOLDER: c_int = 1;
const COL_SIZE: c_int = 2;
const COL_DATE: c_int = 3;
const COL_MATCHES: c_int = 4;
const COL_LINE: c_int = 5;

/// One row: a hit and its name (offsets in hit->path)
pub(crate) struct RowData {
    hit: *mut DeepHit,
    name: usize,   // offset of the name
    folder: usize, // offset of the folder below the folder searched ("" for it)
    folder_len: usize,
    day: c_int, // day of the last change (YYYYMMDD), 0 until needed
}

impl Default for RowData {
    fn default() -> Self {
        RowData { hit: null_mut(), name: 0, folder: 0, folder_len: 0, day: 0 }
    }
}

impl Drop for RowData {
    fn drop(&mut self) {
        // SAFETY: the hit the row took
        unsafe { deep_hit_free(self.hit.cast()) };
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct DsRow {
        pub(crate) d: UnsafeCell<RowData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DsRow {
        const NAME: &'static str = "DsRow";
        type Type = super::DsRow;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for DsRow {}
}

glib::wrapper! {
    pub struct DsRow(ObjectSubclass<imp::DsRow>);
}

/// The data of a row (alive as long as it)
unsafe fn row_of<'a>(p: *mut c_void) -> &'a mut RowData {
    let obj: Borrowed<DsRow> = from_glib_borrow(p as *mut <DsRow as ObjectType>::GlibType);
    &mut *obj.imp().d.get()
}

fn row_type() -> gffi::GType {
    DsRow::static_type().into_glib()
}

struct DsList {
    app: *mut AppData,
    handlers: Handlers,
    store: *mut gio::GListStore,
    filtered: *mut gtk::GtkFilterListModel, // the store through the range
    filter: *mut gtk::GtkCustomFilter,
    ranged: bool, // range applies
    range: DeepSearchRange,
    selection: *mut gtk::GtkSingleSelection,
    view: *mut Widget,
    matches: *mut gtk::GtkColumnViewColumn,
    line: *mut gtk::GtkColumnViewColumn,
    root: *mut c_char,
}

/// DeepSearchListHandlers of deep_search_list.h
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Handlers {
    pub reveal: Option<unsafe extern "C" fn(data: *mut c_void, path: *const c_char)>,
    pub open: Option<unsafe extern "C" fn(data: *mut c_void, path: *const c_char, line: c_int, column: c_int)>,
    pub preview: Option<unsafe extern "C" fn(data: *mut c_void, path: *const c_char, line: c_int, asked: Gboolean)>,
    pub data: *mut c_void,
}

unsafe fn path_bytes<'a>(r: &RowData) -> &'a [u8] {
    cstr((*r.hit).path).unwrap_or_default()
}

unsafe fn row_new(hit: *mut DeepHit, root: *const c_char) -> *mut c_void {
    let obj = gobject::g_object_new(row_type(), std::ptr::null());
    let r = row_of(obj.cast());
    r.hit = hit;
    let path = cstr((*hit).path).unwrap_or_default();
    r.name = match path.iter().rposition(|&c| c == b'/') {
        Some(i) if i + 1 < path.len() => i + 1,
        _ => 0,
    };
    let root = cstr(root).unwrap_or_default();
    let mut folder = 0;
    if !root.is_empty() && path.starts_with(root) {
        folder = root.len();
        while folder < path.len() && path[folder] == b'/' {
            folder += 1;
        }
    }
    r.folder = folder;
    r.folder_len = if r.name > folder { r.name - folder - 1 } else { 0 };
    obj.cast()
}

unsafe fn folder_text(r: &RowData) -> *mut c_char {
    if r.folder_len > 0 {
        gffi::g_strndup((*r.hit).path.add(r.folder), r.folder_len)
    } else {
        gffi::g_strdup(c".".as_ptr())
    }
}

unsafe fn date_text(mtime: i64) -> *mut c_char {
    let dt = if mtime > 0 { gffi::g_date_time_new_from_unix_local(mtime) } else { null_mut() };
    if dt.is_null() {
        return gffi::g_strdup(c"".as_ptr());
    }
    let text = gffi::g_date_time_format(dt, c"%Y-%m-%d %H:%M".as_ptr());
    gffi::g_date_time_unref(dt);
    text
}

unsafe fn cell_text(r: &RowData, col: c_int) -> *mut c_char {
    let h = &*r.hit;
    match col {
        COL_FOLDER => folder_text(r),
        COL_SIZE => {
            if h.is_dir != 0 {
                gffi::g_strdup(c"".as_ptr())
            } else {
                gffi::g_format_size(h.size)
            }
        }
        COL_DATE => date_text(h.mtime),
        COL_MATCHES => {
            if h.matches == 0 {
                gffi::g_strdup(c"".as_ptr())
            } else if h.more != 0 {
                gffi::g_strdup_printf(c"%u+".as_ptr(), h.matches)
            } else {
                gffi::g_strdup_printf(c"%u".as_ptr(), h.matches)
            }
        }
        COL_LINE => {
            if h.text.is_null() {
                return gffi::g_strdup(c"".as_ptr());
            }
            let mut t = h.text as *const c_char;
            while *t == b' ' as c_char {
                t = t.add(1); // the indentation
            }
            gffi::g_strdup_printf(c"%d: %s".as_ptr(), h.line.wrapping_add(1), t)
        }
        _ => gffi::g_strdup(c"".as_ptr()),
    }
}

fn cell_chars(col: c_int) -> c_int {
    match col {
        COL_NAME => 22,
        COL_FOLDER => 18,
        COL_SIZE => 9,
        COL_DATE => 16,
        COL_MATCHES => 5,
        COL_LINE => 30,
        _ => 8,
    }
}

type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);
type PressHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);
type ButtonHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type PopoverHandler = unsafe extern "C" fn(*mut gtk::GtkPopover, *mut c_void);

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe extern "C" fn on_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, data: *mut c_void) {
    let col = data as isize as c_int;
    let label = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_label_set_width_chars(label.cast(), cell_chars(col));
    let child;
    if col == COL_NAME {
        child = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
        gtk::gtk_box_append(child.cast(), file_type_image_new());
        gtk::gtk_label_set_xalign(label.cast(), 0.0);
        gtk::gtk_label_set_ellipsize(label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_MIDDLE);
        gtk::gtk_widget_set_hexpand(label, TRUE);
        gtk::gtk_box_append(child.cast(), label);
    } else {
        child = label;
        let right = col == COL_SIZE || col == COL_MATCHES;
        gtk::gtk_label_set_xalign(label.cast(), if right { 1.0 } else { 0.0 });
        gtk::gtk_label_set_ellipsize(label.cast(), if col == COL_LINE {
            gtk4::pango::ffi::PANGO_ELLIPSIZE_END
        } else {
            gtk4::pango::ffi::PANGO_ELLIPSIZE_MIDDLE
        });
        if right || col == COL_DATE {
            gtk::gtk_widget_add_css_class(label, c"ds-num".as_ptr());
        }
        if col == COL_FOLDER {
            gtk::gtk_widget_add_css_class(label, c"cell-muted".as_ptr());
        }
        if col == COL_LINE {
            gtk::gtk_widget_add_css_class(label, c"ds-code".as_ptr());
        }
    }
    gobject::g_object_set_data(child.cast(), ITEM_KEY.as_ptr(), item.cast());
    let menu = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(menu.cast(), gdk::GDK_BUTTON_SECONDARY as c_uint);
    connect(menu.cast(), c"pressed", std::mem::transmute::<PressHandler, unsafe extern "C" fn()>(on_cell_menu),
            null_mut());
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
        let name = (*r.hit).path.add(r.name);
        file_type_image_set(image, name, (*r.hit).is_dir);
        gtk::gtk_label_set_text(label.cast(), name);
        gtk::gtk_widget_set_tooltip_text(label, (*r.hit).path);
    } else {
        let text = cell_text(r, col);
        gtk::gtk_label_set_text(child.cast(), text);
        gtk::gtk_widget_set_tooltip_text(child, if col == COL_LINE || col == COL_FOLDER { text } else { std::ptr::null() });
        gffi::g_free(text.cast());
    }
}

fn cmp_i64(a: i64, b: i64) -> c_int {
    if a < b {
        -1
    } else if a > b {
        1
    } else {
        0
    }
}

fn sign(o: std::cmp::Ordering) -> c_int {
    o as c_int
}

unsafe extern "C" fn compare(pa: *mut c_void, pb: *mut c_void, data: *mut c_void) -> c_int {
    let a = row_of(pa);
    let b = row_of(pb);
    let (ha, hb) = (&*a.hit, &*b.hit);
    let c = match data as isize as c_int {
        COL_NAME => gffi::g_utf8_collate(ha.path.add(a.name), hb.path.add(b.name)),
        COL_FOLDER => {
            let n = a.folder_len.min(b.folder_len);
            let pa = &path_bytes(a)[a.folder..];
            let pb = &path_bytes(b)[b.folder..];
            // strncmp: up to n bytes, stopping at a NUL (none inside a path)
            let c = sign(pa[..n.min(pa.len())].cmp(&pb[..n.min(pb.len())]));
            if c == 0 {
                cmp_i64(a.folder_len as i64, b.folder_len as i64)
            } else {
                c
            }
        }
        COL_SIZE => cmp_i64(ha.size as i64, hb.size as i64),
        COL_DATE => cmp_i64(ha.mtime, hb.mtime),
        COL_MATCHES => cmp_i64(ha.matches as i64, hb.matches as i64),
        COL_LINE => match (cstr(ha.text), cstr(hb.text)) {
            (None, None) => 0,
            (None, Some(_)) => -1,
            (Some(_), None) => 1,
            (Some(x), Some(y)) => sign(x.cmp(y)),
        },
        _ => 0,
    };
    if c != 0 {
        c
    } else {
        sign(path_bytes(a).cmp(path_bytes(b))) // a stable order
    }
}

unsafe fn add_column(view: *mut Widget, title: *const c_char, col: c_int, expand: bool) -> *mut gtk::GtkColumnViewColumn {
    let factory = gtk::gtk_signal_list_item_factory_new();
    let data = col as isize as *mut c_void;
    connect(factory.cast(), c"setup", std::mem::transmute::<FactoryHandler, unsafe extern "C" fn()>(on_setup), data);
    connect(factory.cast(), c"bind", std::mem::transmute::<FactoryHandler, unsafe extern "C" fn()>(on_bind), data);
    let c = gtk::gtk_column_view_column_new(title, factory);
    gtk::gtk_column_view_column_set_expand(c, expand as Gboolean);
    gtk::gtk_column_view_column_set_resizable(c, TRUE);
    let sorter = gtk::gtk_custom_sorter_new(Some(std::mem::transmute::<
        unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> c_int,
        unsafe extern "C" fn(gffi::gconstpointer, gffi::gconstpointer, gffi::gpointer) -> c_int,
    >(compare)), data, None);
    gtk::gtk_column_view_column_set_sorter(c, sorter.cast());
    gobject::g_object_unref(sorter.cast());
    gtk::gtk_column_view_append_column(view.cast(), c);
    gobject::g_object_unref(c.cast());
    c
}

unsafe extern "C" fn in_range(item: *mut gobject::GObject, data: *mut c_void) -> Gboolean {
    let dl = &*(data as *const DsList);
    if !dl.ranged {
        return TRUE;
    }
    let r = row_of(item.cast());
    let h = &*r.hit;
    let g = &dl.range;
    if h.is_dir != 0 {
        return FALSE;
    }
    if g.min_size >= 0 && h.size < g.min_size as u64 {
        return FALSE;
    }
    if g.max_size >= 0 && h.size > g.max_size as u64 {
        return FALSE;
    }
    if g.first_day > 0 || g.last_day > 0 {
        if r.day == 0 {
            r.day = date_bins_day_of(h.mtime);
        }
        if g.first_day > 0 && r.day < g.first_day {
            return FALSE;
        }
        if g.last_day > 0 && r.day > g.last_day {
            return FALSE;
        }
    }
    TRUE
}

unsafe fn list_state<'a>(list: *mut Widget) -> Option<&'a mut DsList> {
    if list.is_null() {
        return None;
    }
    (gobject::g_object_get_data(list.cast(), LIST_KEY.as_ptr()) as *mut DsList).as_mut()
}

unsafe fn reveal_row(dl: &DsList, r: *mut c_void) {
    if !r.is_null() {
        if let Some(reveal) = dl.handlers.reveal {
            reveal(dl.handlers.data, (*row_of(r).hit).path);
        }
    }
}

/// A file in an editor tab, at its first match; a folder in the explorer
unsafe fn open_row(dl: &DsList, r: *mut c_void) {
    if r.is_null() {
        return;
    }
    let h = &*row_of(r).hit;
    match dl.handlers.open {
        Some(open) if h.is_dir == 0 => {
            let text = !h.text.is_null();
            open(dl.handlers.data, h.path, if text { h.line } else { 0 }, if text { h.column } else { 0 });
        }
        _ => reveal_row(dl, r),
    }
}

unsafe extern "C" fn on_activate(_view: *mut gtk::GtkColumnView, position: c_uint, data: *mut c_void) {
    let dl = &*(data as *const DsList);
    let r = gio::g_list_model_get_item(dl.selection.cast(), position);
    reveal_row(dl, r.cast());
    if !r.is_null() {
        gobject::g_object_unref(r.cast());
    }
}

unsafe fn preview_row(dl: &DsList, r: *mut c_void, asked: bool) {
    let Some(preview) = dl.handlers.preview else { return };
    if r.is_null() {
        return;
    }
    let h = &*row_of(r).hit;
    preview(dl.handlers.data, h.path, if h.text.is_null() { -1 } else { h.line }, asked as Gboolean);
}

unsafe extern "C" fn on_selected(selection: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    preview_row(&*(data as *const DsList), gtk::gtk_single_selection_get_selected_item(selection.cast()).cast(), false);
}

/// Ctrl+Enter: open in an editor tab (Enter is the activation); Space: preview
unsafe extern "C" fn on_key(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                            state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let dl = &*(data as *const DsList);
    let mods = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK);
    let key = keyval as c_int;
    if (key == gdk::GDK_KEY_Return || key == gdk::GDK_KEY_KP_Enter) && mods == gdk::GDK_CONTROL_MASK {
        open_row(dl, gtk::gtk_single_selection_get_selected_item(dl.selection).cast());
        return TRUE;
    }
    if (key == gdk::GDK_KEY_space || key == gdk::GDK_KEY_KP_Space) && mods == 0 {
        preview_row(dl, gtk::gtk_single_selection_get_selected_item(dl.selection).cast(), true);
        return TRUE;
    }
    FALSE
}

// The context menu

// DsMenuAction
const MENU_REVEAL: c_int = 0;
const MENU_OPEN: c_int = 1;
const MENU_COPY_PATH: c_int = 2;

struct MenuRun {
    dl: *mut DsList,
    action: c_int,
    row: *mut c_void, // owned ref
}

unsafe extern "C" fn run_menu_action(data: *mut c_void) -> Gboolean {
    let m = Box::from_raw(data as *mut MenuRun);
    let dl = &*m.dl;
    match m.action {
        MENU_REVEAL => reveal_row(dl, m.row),
        MENU_OPEN => open_row(dl, m.row),
        MENU_COPY_PATH => path_copy(dl.app, (*row_of(m.row).hit).path, PATH_COPY_ABSOLUTE),
        _ => {}
    }
    gobject::g_object_unref(m.row.cast());
    gffi::GFALSE
}

unsafe extern "C" fn on_menu_item(button: *mut gtk::GtkButton, data: *mut c_void) {
    let popover = data as *mut gobject::GObject;
    let m = Box::new(MenuRun {
        dl: gobject::g_object_get_data(popover, LIST_KEY.as_ptr()).cast(),
        row: gobject::g_object_ref(gobject::g_object_get_data(popover, ITEM_KEY.as_ptr()).cast()).cast(),
        action: gobject::g_object_get_data(button.cast(), COLUMN_KEY.as_ptr()) as isize as c_int,
    });
    gtk::gtk_popover_popdown(popover.cast());
    gffi::g_idle_add(Some(run_menu_action), Box::into_raw(m).cast());
}

unsafe fn menu_item(bx: *mut Widget, popover: *mut Widget, text: *const c_char, hint: *const c_char, action: c_int) {
    let btn = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 24);
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    gtk::gtk_box_append(row.cast(), label);
    if !hint.is_null() {
        let key = gtk::gtk_label_new(hint);
        gtk::gtk_widget_add_css_class(key, c"dim-label".as_ptr());
        gtk::gtk_box_append(row.cast(), key);
    }
    gtk::gtk_button_set_child(btn.cast(), row);
    gobject::g_object_set_data(btn.cast(), COLUMN_KEY.as_ptr(), action as isize as *mut c_void);
    connect(btn.cast(), c"clicked", std::mem::transmute::<ButtonHandler, unsafe extern "C" fn()>(on_menu_item),
            popover.cast());
    gtk::gtk_box_append(bx.cast(), btn);
}

unsafe extern "C" fn unparent_idle(data: *mut c_void) -> Gboolean {
    gtk::gtk_widget_unparent(data.cast());
    gobject::g_object_unref(data.cast());
    gffi::GFALSE
}

unsafe extern "C" fn on_popover_closed(popover: *mut gtk::GtkPopover, _data: *mut c_void) {
    gffi::g_idle_add(Some(unparent_idle), gobject::g_object_ref(popover.cast()).cast());
}

unsafe extern "C" fn on_cell_menu(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, x: f64, y: f64,
                                  _data: *mut c_void) {
    let cell = gtk::gtk_event_controller_get_widget(gesture.cast());
    let item = gobject::g_object_get_data(cell.cast(), ITEM_KEY.as_ptr()) as *mut gtk::GtkListItem;
    let r = if item.is_null() { null_mut() } else { gtk::gtk_list_item_get_item(item) as *mut c_void };
    let view = gtk::gtk_widget_get_ancestor(cell, gtk::gtk_column_view_get_type());
    let dl = if view.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(view.cast(), LIST_KEY.as_ptr()) as *mut DsList
    };
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    if r.is_null() || dl.is_null() {
        return;
    }
    gtk::gtk_single_selection_set_selected((*dl).selection, gtk::gtk_list_item_get_position(item));
    gtk::gtk_widget_grab_focus(view);

    let from = gtk4::graphene::ffi::graphene_point_t { x: x as f32, y: y as f32 };
    let mut at = gtk4::graphene::ffi::graphene_point_t { x: 0.0, y: 0.0 };
    if gtk::gtk_widget_compute_point(cell, view, &from, &mut at) == 0 {
        at = gtk4::graphene::ffi::graphene_point_t { x: 0.0, y: 0.0 };
    }
    let popover = gtk::gtk_popover_new();
    gtk::gtk_widget_set_parent(popover, view);
    gtk::gtk_popover_set_has_arrow(popover.cast(), FALSE);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    let rect = gdk::GdkRectangle { x: at.x as c_int, y: at.y as c_int, width: 1, height: 1 };
    gtk::gtk_popover_set_pointing_to(popover.cast(), &rect);
    gtk::gtk_widget_set_halign(popover, gtk::GTK_ALIGN_START);
    gobject::g_object_set_data(popover.cast(), LIST_KEY.as_ptr(), dl.cast());
    gobject::g_object_set_data_full(popover.cast(), ITEM_KEY.as_ptr(), gobject::g_object_ref(r.cast()).cast(),
                                    Some(std::mem::transmute::<
                                        unsafe extern "C" fn(*mut gobject::GObject),
                                        unsafe extern "C" fn(gffi::gpointer),
                                    >(gobject::g_object_unref)));

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    menu_item(bx, popover, tr_static("Show in Explorer"), c"Enter".as_ptr(), MENU_REVEAL);
    if (*row_of(r).hit).is_dir == 0 {
        menu_item(bx, popover, tr_static("Open in Editor"), c"Ctrl+Enter".as_ptr(), MENU_OPEN);
    }
    menu_item(bx, popover, tr_static("Copy Path"), std::ptr::null(), MENU_COPY_PATH);
    gtk::gtk_popover_set_child(popover.cast(), bx);
    connect(popover.cast(), c"closed",
            std::mem::transmute::<PopoverHandler, unsafe extern "C" fn()>(on_popover_closed), null_mut());
    gtk::gtk_popover_popup(popover.cast());
}

unsafe extern "C" fn list_free(data: *mut c_void) {
    let dl = Box::from_raw(data as *mut DsList);
    gobject::g_signal_handlers_disconnect_matched(dl.selection.cast(), gobject::G_SIGNAL_MATCH_DATA, 0, 0,
                                                  null_mut(), null_mut(), data);
    // holds the sorted model, which holds the filtered one, then the store
    gobject::g_object_unref(dl.selection.cast());
    gobject::g_object_unref(dl.store.cast());
    gffi::g_free(dl.root.cast());
}

type ActivateHandler = unsafe extern "C" fn(*mut gtk::GtkColumnView, c_uint, *mut c_void);
type NotifyHandler = unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void);
type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType,
                                       *mut c_void) -> Gboolean;

/// The list in its scrolled window
#[no_mangle]
pub unsafe extern "C" fn deep_search_list_new(app: *mut AppData, handlers: *const Handlers) -> *mut Widget {
    let dlp = Box::into_raw(Box::new(DsList {
        app,
        handlers: if handlers.is_null() {
            Handlers { reveal: None, open: None, preview: None, data: null_mut() }
        } else {
            *handlers
        },
        store: gio::g_list_store_new(row_type()),
        filtered: null_mut(),
        filter: null_mut(),
        ranged: false,
        range: DeepSearchRange { min_size: 0, max_size: 0, first_day: 0, last_day: 0 },
        selection: null_mut(),
        view: null_mut(),
        matches: null_mut(),
        line: null_mut(),
        root: null_mut(),
    }));
    let dl = &mut *dlp;

    dl.view = gtk::gtk_column_view_new(null_mut());
    let view = dl.view;
    gtk::gtk_widget_set_name(view, c"deep-search-list".as_ptr());
    gtk::gtk_widget_add_css_class(view, c"data-table".as_ptr());
    gtk::gtk_column_view_set_show_column_separators(view.cast(), FALSE);
    add_column(view, tr_static("Name"), COL_NAME, true);
    add_column(view, tr_static("Folder"), COL_FOLDER, true);
    add_column(view, tr_static("Size"), COL_SIZE, false);
    add_column(view, tr_static("Last Change"), COL_DATE, false);
    dl.matches = add_column(view, tr_static("Matches"), COL_MATCHES, false);
    dl.line = add_column(view, tr_static("First Match"), COL_LINE, true);
    gtk::gtk_column_view_column_set_visible(dl.matches, FALSE);
    gtk::gtk_column_view_column_set_visible(dl.line, FALSE);

    // Unsorted: the order of the search, each folder before what is below
    let sorter = gtk::gtk_column_view_get_sorter(view.cast());
    dl.filter = gtk::gtk_custom_filter_new(Some(in_range), dlp.cast(), None);
    dl.filtered = gtk::gtk_filter_list_model_new(gobject::g_object_ref(dl.store.cast()).cast(), dl.filter.cast());
    let sorted = gtk::gtk_sort_list_model_new(dl.filtered.cast(), gobject::g_object_ref(sorter.cast()).cast());
    gtk::gtk_sort_list_model_set_incremental(sorted, TRUE);
    dl.selection = gtk::gtk_single_selection_new(sorted.cast());
    gtk::gtk_single_selection_set_autoselect(dl.selection, TRUE);
    gtk::gtk_column_view_set_model(view.cast(), dl.selection.cast());
    connect(view.cast(), c"activate", std::mem::transmute::<ActivateHandler, unsafe extern "C" fn()>(on_activate),
            dlp.cast());
    connect(dl.selection.cast(), c"notify::selected-item",
            std::mem::transmute::<NotifyHandler, unsafe extern "C" fn()>(on_selected), dlp.cast());
    gobject::g_object_set_data(view.cast(), LIST_KEY.as_ptr(), dlp.cast());
    focus_route_attach_list(app, view, dl.selection.cast());
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(on_key), dlp.cast());
    gtk::gtk_widget_add_controller(view, keys);

    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_hexpand(scroll, TRUE);
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), view);
    gobject::g_object_set_data_full(scroll.cast(), LIST_KEY.as_ptr(), dlp.cast(), Some(list_free));
    scroll
}

/// Its GtkColumnView (for the focus)
#[no_mangle]
pub unsafe extern "C" fn deep_search_list_view(list: *mut Widget) -> *mut Widget {
    list_state(list).map_or(null_mut(), |dl| dl.view)
}

/// Preview the result selected, as Space does (no result: nothing)
#[no_mangle]
pub unsafe extern "C" fn deep_search_list_preview_selected(list: *mut Widget) {
    if let Some(dl) = list_state(list) {
        preview_row(dl, gtk::gtk_single_selection_get_selected_item(dl.selection).cast(), true);
    }
}

/// No row, no range; the next ones are found below root, with the content
/// columns shown when content
#[no_mangle]
pub unsafe extern "C" fn deep_search_list_reset(list: *mut Widget, root: *const c_char, content: Gboolean) {
    let Some(dl) = list_state(list) else { return };
    gio::g_list_store_remove_all(dl.store);
    if dl.ranged {
        dl.ranged = false;
        gtk::gtk_filter_changed(dl.filter.cast(), gtk::GTK_FILTER_CHANGE_LESS_STRICT);
    }
    gffi::g_free(dl.root.cast());
    dl.root = gffi::g_strdup(root);
    gtk::gtk_column_view_column_set_visible(dl.matches, content);
    gtk::gtk_column_view_column_set_visible(dl.line, content);
}

/// Append hits (DeepHit*, taken from the array, which is freed)
#[no_mangle]
pub unsafe extern "C" fn deep_search_list_add(list: *mut Widget, hits: *mut gffi::GPtrArray) {
    if hits.is_null() {
        return;
    }
    let Some(dl) = list_state(list) else {
        gffi::g_ptr_array_unref(hits);
        return;
    };
    gffi::g_ptr_array_set_free_func(hits, None); // the rows take the hits
    let n = (*hits).len as usize;
    let mut rows: Vec<*mut c_void> = Vec::with_capacity(n);
    for i in 0..n {
        rows.push(row_new(*(*hits).pdata.add(i) as *mut DeepHit, dl.root));
    }
    gffi::g_ptr_array_unref(hits);
    let at = gio::g_list_model_get_n_items(dl.store.cast());
    gio::g_list_store_splice(dl.store, at, 0, rows.as_mut_ptr().cast(), n as c_uint);
    for r in rows {
        gobject::g_object_unref(r.cast());
    }
}

#[no_mangle]
pub unsafe extern "C" fn deep_search_list_count(list: *mut Widget) -> c_uint {
    list_state(list).map_or(0, |dl| gio::g_list_model_get_n_items(dl.store.cast()))
}

/// Show only the files in range (copied); NULL: every result
#[no_mangle]
pub unsafe extern "C" fn deep_search_list_set_range(list: *mut Widget, range: *const DeepSearchRange) {
    let Some(dl) = list_state(list) else { return };
    if !dl.ranged && range.is_null() {
        return;
    }
    dl.ranged = !range.is_null();
    if !range.is_null() {
        dl.range = *range;
    }
    gtk::gtk_filter_changed(dl.filter.cast(), gtk::GTK_FILTER_CHANGE_DIFFERENT);
}

/// Rows shown (the range applied)
#[no_mangle]
pub unsafe extern "C" fn deep_search_list_shown(list: *mut Widget) -> c_uint {
    list_state(list).map_or(0, |dl| gio::g_list_model_get_n_items(dl.filtered.cast()))
}
