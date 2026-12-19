//! The breakdown of the Disk Usage tab (diskuse/disk_usage_list.rs): a
//! GtkColumnView of the folders and files of one folder (name, share with a
//! bar, size, files, last change), largest first, sorted by a click on a
//! column header. The largest files of the folder are listed, the others
//! summed up in one row. While the scan runs it shows the folders of the
//! root done so far. Read only.
//!

use super::disk_usage_map::NameHandler;
use crate::core::app_types::AppData;
use crate::core::disk_scan::{disk_node_other_files_count, disk_node_other_files_size, disk_node_path, DiskFile,
                             DiskNode, DiskScanSnapshot};
use crate::core::disk_stats::{disk_format_percent, disk_percent};
use crate::core::path_copy::{path_copy, PATH_COPY_ABSOLUTE};
use crate::explorer::nav_keys::nav_keys_lookup;
use crate::gettext::{ntr, tr};
use crate::glib::{array_items, ptr_array_items};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::icons::{file_type_image, file_type_image_update};
use crate::widgets::focus_route::attach_list;
use crate::widgets::panels::app_nav_style;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::IntoGlib;
use gtk4::pango::EllipsizeMode;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};

const LIST_KEY: &str = "lookin-disk-usage-list";

// DuColumn
const COL_NAME: c_int = 0;
const COL_SHARE: c_int = 1;
const COL_SIZE: c_int = 2;
const COL_FILES: c_int = 3;
const COL_DATE: c_int = 4;

// NavPrefix, NavAction
use crate::explorer::nav_keys::{NAV_BACKWARD, NAV_FORWARD, NAV_PREFIX_NONE};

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
    name: CString,
    /// full path, None for RowKind::Other
    path: Option<CString>,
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
        RowData { kind: RowKind::Dir, name: CString::default(), path: None, size: 0, total: 0, files: 0, mtime: 0,
                  node: null_mut(), unreadable: false }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct DuRow {
        pub(super) d: RefCell<RowData>,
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

impl DuRow {
    fn data(&self) -> std::cell::Ref<'_, RowData> {
        self.imp().d.borrow()
    }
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

/// What the rows ask, as closures
#[derive(Default)]
pub struct DiskUsageListFns {
    /// Enter or a double click: the folder (NULL for a file, or while the
    /// tree is read) and the full path
    pub activate: Option<Box<dyn Fn(*mut DiskNode, Option<&CStr>)>>,
    /// Backspace, Alt+Up, Left: the parent folder
    pub up: Option<Box<dyn Fn()>>,
    /// Show in Explorer
    pub reveal: Option<Box<dyn Fn(Option<&CStr>)>>,
    /// Exclude from the Calculation (None: not in the menu)
    pub exclude: Option<Box<dyn Fn(Option<&CStr>)>>,
    /// The selection changed: the name of the row, None for none
    pub selected: Option<Box<dyn Fn(Option<&CStr>)>>,
}

type Handlers = DiskUsageListFns;

fn opt_ptr(s: Option<&CStr>) -> *const c_char {
    s.map_or(std::ptr::null(), CStr::as_ptr)
}

/// The handlers of C-shaped functions taking data
///
/// # Safety
/// The functions take data, alive as long as the list.
unsafe fn handlers_of(h: &DiskUsageListHandlers) -> Handlers {
    let data = h.data;
    type Path = Box<dyn Fn(Option<&CStr>)>;
    // SAFETY: the caller's functions take data (the closures inside call them)
    unsafe {
        let path = |f: NameHandler| {
            Box::new(move |p: Option<&CStr>| f(data, opt_ptr(p))) as Path
        };
        Handlers {
            activate: h.activate.map(|f| {
                Box::new(move |n: *mut DiskNode, p: Option<&CStr>| f(data, n, opt_ptr(p)))
                    as Box<dyn Fn(*mut DiskNode, Option<&CStr>)>
            }),
            up: h.up.map(|f| Box::new(move || f(data)) as Box<dyn Fn()>),
            reveal: h.reveal.map(path),
            exclude: h.exclude.map(path),
            selected: h.selected.map(path),
        }
    }
}

struct DuList {
    app: *mut AppData,
    handlers: Handlers,
    store: gio::ListStore,
    selection: gtk4::SingleSelection,
    view: gtk4::ColumnView,
    /// folders of the root shown while the scan runs
    shown_top: Cell<c_uint>,
    /// the row of the root's files shown while it runs
    shown_files: Cell<bool>,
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

fn date_text(mtime: i64) -> String {
    if mtime <= 0 {
        return String::new();
    }
    glib::DateTime::from_unix_local(mtime).ok().and_then(|dt| dt.format("%Y-%m-%d").ok())
        .map_or_else(String::new, |s| s.to_string())
}

/// Text of a cell (not the name or the share)
fn cell_text(r: &RowData, col: c_int) -> String {
    match col {
        COL_SIZE if r.unreadable => "?".to_string(),
        COL_SIZE => glib::format_size(r.size).to_string(),
        COL_FILES if r.kind == RowKind::File => String::new(),
        COL_FILES if r.unreadable => "?".to_string(),
        COL_FILES => r.files.to_string(),
        COL_DATE => date_text(r.mtime),
        _ => String::new(),
    }
}

/// A translated text
fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

fn lossy(s: &CStr) -> String {
    s.to_string_lossy().into_owned()
}

fn setup(dl: &Weak<DuList>, item: &gtk4::ListItem, col: c_int) {
    let child: gtk4::Widget = if col == COL_NAME {
        let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        bx.append(&file_type_image());
        let label = gtk4::Label::new(None);
        label.set_xalign(0.0);
        label.set_ellipsize(EllipsizeMode::Middle);
        label.set_width_chars(cell_chars(col));
        label.set_hexpand(true);
        bx.append(&label);
        bx.upcast()
    } else if col == COL_SHARE {
        let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let bar = gtk4::LevelBar::for_interval(0.0, 1.0);
        bar.remove_offset_value(Some("low"));
        bar.remove_offset_value(Some("high"));
        bar.remove_offset_value(Some("full"));
        bar.set_valign(gtk4::Align::Center);
        bar.set_size_request(90, -1);
        bar.set_hexpand(true);
        bx.append(&bar);
        let label = gtk4::Label::new(None);
        label.set_xalign(1.0);
        label.set_width_chars(cell_chars(col));
        label.add_css_class("du-num");
        bx.append(&label);
        bx.upcast()
    } else {
        let label = gtk4::Label::new(None);
        label.set_xalign(if col == COL_DATE { 0.0 } else { 1.0 });
        label.set_width_chars(cell_chars(col));
        label.add_css_class("du-num");
        label.upcast()
    };
    let menu = gtk4::GestureClick::new();
    menu.set_button(gdk::BUTTON_SECONDARY);
    let (dl, item_ref) = (dl.clone(), item.downgrade());
    menu.connect_pressed(move |gesture, _, x, y| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        if let (Some(dl), Some(item)) = (dl.upgrade(), item_ref.upgrade()) {
            cell_menu(&dl, &item, gesture, x, y);
        }
    });
    child.add_controller(menu);
    item.set_child(Some(&child));
}

fn bind(item: &gtk4::ListItem, col: c_int) {
    let (Some(row), Some(child)) = (item.item().and_downcast::<DuRow>(), item.child()) else { return };
    let r = row.data();
    if col == COL_NAME {
        let (Some(image), Some(label)) = (child.first_child().and_downcast::<gtk4::Image>(),
                                          child.last_child().and_downcast::<gtk4::Label>()) else { return };
        file_type_image_update(&image, if r.kind == RowKind::Other { c"" } else { &r.name }, r.kind == RowKind::Dir);
        if r.unreadable {
            // TRANSLATORS: a folder that could not be read
            label.set_text(&tr("%s (unreadable)").to_string_lossy().replacen("%s", &lossy(&r.name), 1));
        } else {
            label.set_text(&lossy(&r.name));
        }
        label.set_tooltip_text(r.path.as_deref().map(lossy).as_deref());
        if r.kind == RowKind::Other || r.unreadable {
            label.add_css_class("cell-muted");
        } else {
            label.remove_css_class("cell-muted");
        }
    } else if col == COL_SHARE {
        let (Some(bar), Some(label)) = (child.first_child().and_downcast::<gtk4::LevelBar>(),
                                        child.last_child().and_downcast::<gtk4::Label>()) else { return };
        bar.set_value((disk_percent(r.size, r.total) / 100.0).clamp(0.0, 1.0));
        // SAFETY: a new string, taken here
        let text = unsafe { crate::glib::take(disk_format_percent(r.size, r.total)) }.unwrap_or_default();
        label.set_text(&String::from_utf8_lossy(&text));
    } else if let Some(label) = child.downcast_ref::<gtk4::Label>() {
        label.set_text(&cell_text(&r, col));
    }
}

/// The names in the order of g_utf8_collate()
fn collate(a: &CStr, b: &CStr) -> Ordering {
    glib::GString::from(a.to_string_lossy().as_ref()).as_gstr().collate(b.to_string_lossy().as_ref())
}

fn compare_column(a: &RowData, b: &RowData, col: c_int) -> Ordering {
    match col {
        COL_NAME => collate(&a.name, &b.name),
        COL_SHARE | COL_SIZE => a.size.cmp(&b.size),
        COL_FILES => a.files.cmp(&b.files),
        COL_DATE => a.mtime.cmp(&b.mtime),
        _ => Ordering::Equal,
    }
}

/// Ties by name: a stable order
fn compare(a: &glib::Object, b: &glib::Object, col: c_int) -> Ordering {
    let (Some(a), Some(b)) = (a.downcast_ref::<DuRow>(), b.downcast_ref::<DuRow>()) else { return Ordering::Equal };
    let (a, b) = (a.data(), b.data());
    compare_column(&a, &b, col).then_with(|| collate(&a.name, &b.name))
}

fn add_column(dl: &Weak<DuList>, view: &gtk4::ColumnView, title: &str, col: c_int, expand: bool)
              -> gtk4::ColumnViewColumn {
    let factory = gtk4::SignalListItemFactory::new();
    let weak = dl.clone();
    factory.connect_setup(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk4::ListItem>() {
            setup(&weak, item, col);
        }
    });
    factory.connect_bind(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk4::ListItem>() {
            bind(item, col);
        }
    });
    let c = gtk4::ColumnViewColumn::new(Some(title), Some(factory));
    c.set_expand(expand);
    c.set_resizable(true);
    let sorter = gtk4::CustomSorter::new(move |a, b| compare(a, b, col).into());
    c.set_sorter(Some(&sorter));
    view.append_column(&c);
    c
}

fn selected_row(dl: &DuList) -> Option<DuRow> {
    dl.selection.selected_item().and_downcast::<DuRow>()
}

fn activate_row(dl: &DuList, r: &DuRow) {
    let Some(activate) = &dl.handlers.activate else { return };
    let (kind, node, path) = {
        let d = r.data();
        (d.kind, d.node, d.path.clone())
    };
    if kind == RowKind::Other {
        return;
    }
    activate(if kind == RowKind::Dir { node } else { null_mut() }, path.as_deref());
}

fn go_up(dl: &DuList) {
    if let Some(up) = &dl.handlers.up {
        up();
    }
}

/// After the list's navigation keys (attach_list()), which leave Left /
/// Right and Enter: into the folder, back to its parent
fn on_key(dl: &DuList, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    let mods = state & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK);
    if keyval == gdk::Key::BackSpace && mods.is_empty() {
        go_up(dl);
        return glib::Propagation::Stop;
    }
    if (keyval == gdk::Key::Up || keyval == gdk::Key::KP_Up) && mods == gdk::ModifierType::ALT_MASK {
        go_up(dl);
        return glib::Propagation::Stop;
    }
    let mut next = NAV_PREFIX_NONE;
    // SAFETY: the application's data, alive as long as the list
    let style = unsafe { app_nav_style(dl.app) };
    match nav_keys_lookup(style, NAV_PREFIX_NONE, keyval.into_glib(), state.bits(), Some(&mut next)) {
        NAV_FORWARD => {
            if let Some(r) = selected_row(dl).filter(|r| r.data().kind == RowKind::Dir) {
                activate_row(dl, &r);
            }
            glib::Propagation::Stop
        }
        NAV_BACKWARD => {
            go_up(dl);
            glib::Propagation::Stop
        }
        _ => glib::Propagation::Proceed,
    }
}

// The context menu

#[derive(Clone, Copy)]
enum MenuAction {
    Open,
    Reveal,
    CopyPath,
    Exclude,
}

fn run_menu_action(dl: &DuList, row: &DuRow, action: MenuAction) {
    let path = row.data().path.clone();
    match action {
        MenuAction::Open => activate_row(dl, row),
        MenuAction::Reveal => {
            if let Some(reveal) = &dl.handlers.reveal {
                reveal(path.as_deref());
            }
        }
        // SAFETY: the application's data; NULL or a C string
        MenuAction::CopyPath => unsafe { path_copy(dl.app, opt_ptr(path.as_deref()), PATH_COPY_ABSOLUTE) },
        MenuAction::Exclude => {
            if let Some(exclude) = &dl.handlers.exclude {
                exclude(path.as_deref());
            }
        }
    }
}

fn menu_item(dl: &Rc<DuList>, bx: &gtk4::Box, popover: &gtk4::Popover, row: &DuRow, text: &str, hint: Option<&str>,
             action: MenuAction) {
    let btn = gtk4::Button::new();
    btn.set_has_frame(false);
    let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 24);
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    line.append(&label);
    if let Some(hint) = hint {
        let key = gtk4::Label::new(Some(hint));
        key.add_css_class("dim-label");
        line.append(&key);
    }
    btn.set_child(Some(&line));
    let (weak, popover, row) = (Rc::downgrade(dl), popover.downgrade(), row.clone());
    btn.connect_clicked(move |_| {
        if let Some(p) = popover.upgrade() {
            p.popdown();
        }
        let (weak, row) = (weak.clone(), row.clone());
        glib::idle_add_local_once(move || {
            if let Some(dl) = weak.upgrade() {
                run_menu_action(&dl, &row, action);
            }
        });
    });
    bx.append(&btn);
}

fn cell_menu(dl: &Rc<DuList>, item: &gtk4::ListItem, gesture: &gtk4::GestureClick, x: f64, y: f64) {
    let Some(r) = item.item().and_downcast::<DuRow>() else { return };
    let (kind, node) = {
        let d = r.data();
        (d.kind, d.node)
    };
    if kind == RowKind::Other {
        return;
    }
    let Some(cell) = gesture.widget() else { return };
    let view = &dl.view;
    dl.selection.set_selected(item.position());
    view.grab_focus();

    let at = cell.compute_point(view, &gtk4::graphene::Point::new(x as f32, y as f32))
        .unwrap_or_else(|| gtk4::graphene::Point::new(0.0, 0.0));
    let popover = gtk4::Popover::new();
    popover.set_parent(view);
    popover.set_has_arrow(false);
    popover.set_position(gtk4::PositionType::Bottom);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(at.x() as c_int, at.y() as c_int, 1, 1)));
    popover.set_halign(gtk4::Align::Start);

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    if kind == RowKind::Dir && !node.is_null() {
        menu_item(dl, &bx, &popover, &r, &tr_text("Open Folder"), Some("Enter"), MenuAction::Open);
    }
    menu_item(dl, &bx, &popover, &r, &tr_text("Show in Explorer"), (kind == RowKind::File).then_some("Enter"),
              MenuAction::Reveal);
    menu_item(dl, &bx, &popover, &r, &tr_text("Copy Path"), None, MenuAction::CopyPath);
    if dl.handlers.exclude.is_some() {
        bx.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        menu_item(dl, &bx, &popover, &r, &tr_text("Exclude from the Calculation"), None, MenuAction::Exclude);
    }
    popover.set_child(Some(&bx));
    popover.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    popover.popup();
}

fn state(list: &gtk4::Widget) -> Option<Rc<DuList>> {
    rust_data::<_, DuList>(list, LIST_KEY)
}

/// The list in its scrolled window; the navigation keys of the global mode
/// move in it (attach_list())
///
/// # Safety
/// `app` is the application's data; the functions of `handlers` take its
/// data, alive as long as the list.
pub unsafe fn disk_usage_list_new(app: *mut AppData, handlers: Option<&DiskUsageListHandlers>) -> gtk4::Widget {
    disk_usage_list_new_with(app, handlers.map(|h| handlers_of(h)).unwrap_or_default())
}

/// disk_usage_list_new() with closures
///
/// # Safety
/// `app` is the application's data, alive as long as the list.
pub unsafe fn disk_usage_list_new_with(app: *mut AppData, handlers: DiskUsageListFns) -> gtk4::Widget {
    let store = gio::ListStore::new::<DuRow>();
    let view = gtk4::ColumnView::new(None::<gtk4::SelectionModel>);
    view.set_widget_name("disk-usage-list");
    view.add_css_class("data-table");
    view.set_show_column_separators(false);
    let sorted = gtk4::SortListModel::new(Some(store.clone()), view.sorter());
    let selection = gtk4::SingleSelection::new(Some(sorted));
    let dl = Rc::new(DuList { app, handlers, store, selection: selection.clone(), view: view.clone(),
                              shown_top: Cell::new(0), shown_files: Cell::new(false) });
    let weak = Rc::downgrade(&dl);
    add_column(&weak, &view, &tr_text("Name"), COL_NAME, true);
    add_column(&weak, &view, &tr_text("Share"), COL_SHARE, true);
    let size = add_column(&weak, &view, &tr_text("Size"), COL_SIZE, false);
    add_column(&weak, &view, &tr_text("Files"), COL_FILES, false);
    add_column(&weak, &view, &tr_text("Last Change"), COL_DATE, false);

    selection.set_autoselect(true);
    view.set_model(Some(&selection));
    view.sort_by_column(Some(&size), gtk4::SortType::Descending);
    let w = weak.clone();
    view.connect_activate(move |_, position| {
        let Some(dl) = w.upgrade() else { return };
        if let Some(r) = dl.selection.item(position).and_downcast::<DuRow>() {
            activate_row(&dl, &r);
        }
    });
    let w = weak.clone();
    selection.connect_selected_notify(move |_| {
        let Some(dl) = w.upgrade() else { return };
        let Some(selected) = &dl.handlers.selected else { return };
        let name = selected_row(&dl).map(|r| r.data().name.clone());
        selected(name.as_deref());
    });
    set_rust_data(&view, LIST_KEY, dl.clone());
    attach_list(app, &view, &selection);
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let w = weak.clone();
    keys.connect_key_pressed(move |_, keyval, _, state| {
        w.upgrade().map_or(glib::Propagation::Proceed, |dl| on_key(&dl, keyval, state))
    });
    view.add_controller(keys);

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    scroll.set_hexpand(true);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&view));
    set_rust_data(&scroll, LIST_KEY, dl);
    scroll.upcast()
}

/// The column view inside, to focus
pub fn disk_usage_list_view(list: &gtk4::Widget) -> Option<gtk4::Widget> {
    state(list).map(|dl| dl.view.clone().upcast())
}

fn row_new(kind: RowKind, name: &CStr, path: Option<CString>, size: u64, total: u64) -> DuRow {
    let obj: DuRow = glib::Object::new();
    {
        let mut d = obj.imp().d.borrow_mut();
        d.kind = kind;
        d.name = name.to_owned();
        d.path = path;
        d.size = size;
        d.total = total;
    }
    obj
}

/// parent/name, as g_build_filename()
fn build_path(parent: &[u8], name: &CStr) -> CString {
    let path = std::path::Path::new(&crate::glib::path_from_bytes(parent)).join(crate::glib::path_from_bytes(name.to_bytes()));
    crate::glib::cstring(path.as_os_str().as_encoded_bytes())
}

/// The name of a node or a file of the tree
fn name_of<'a>(p: *const c_char) -> &'a CStr {
    // SAFETY: a name of the tree, alive with it (until the next show)
    if p.is_null() { c"" } else { unsafe { CStr::from_ptr(p) } }
}

fn folder_row(n: &DiskNode, parent_path: &[u8], total: u64) -> DuRow {
    let name = name_of(n.name);
    let r = row_new(RowKind::Dir, name, Some(build_path(parent_path, name)), n.size, total);
    {
        let mut d = r.imp().d.borrow_mut();
        d.files = n.n_files;
        d.mtime = n.mtime;
        d.unreadable = n.unreadable != 0;
    }
    r
}

/// The row of the files not listed: "12 other files" or, when none of them
/// is listed, "12 files"
fn other_row(count: u64, size: u64, total: u64, all: bool) -> DuRow {
    // TRANSLATORS: %s is a number of files
    let format = if all { ntr("%s file", "%s files", count) } else { ntr("%s other file", "%s other files", count) };
    let name = format.to_string_lossy().replacen("%s", &count.to_string(), 1);
    let r = row_new(RowKind::Other, &crate::glib::cstring(name.as_bytes()), None, size, total);
    r.imp().d.borrow_mut().files = count;
    r
}

/// Select the row named select (else the first)
fn select_name(dl: &DuList, select: Option<&CStr>) {
    let n = dl.selection.n_items();
    let mut pos = 0;
    if let Some(select) = select {
        if let Some(i) = (0..n).find(|&i| {
            dl.selection.item(i).and_downcast::<DuRow>().is_some_and(|r| r.data().name.as_c_str() == select)
        }) {
            pos = i;
        }
    }
    if n > 0 {
        dl.selection.set_selected(pos);
        dl.view.scroll_to(pos, None, gtk4::ListScrollFlags::FOCUS | gtk4::ListScrollFlags::SELECT, None);
    }
}

/// Put the rows in the list, the one named select selected (else the first)
fn set_rows(dl: &DuList, rows: Vec<DuRow>, select: Option<&CStr>) {
    dl.store.splice(0, dl.store.n_items(), &rows);
    select_name(dl, select);
}

/// Select the row named name (scrolled to)
pub fn disk_usage_list_select(list: &gtk4::Widget, name: Option<&CStr>) {
    if let (Some(dl), Some(name)) = (state(list), name) {
        select_name(&dl, Some(name));
    }
}

/// Show the folders and files of node (the whole tree is read; the nodes
/// are borrowed until the next call); select is the name of the row to
/// select, None for the first
///
/// # Safety
/// `node` NULL or a node alive until the next call.
pub unsafe fn disk_usage_list_show_node(list: &gtk4::Widget, node: *mut DiskNode, select: Option<&CStr>) {
    let Some(dl) = state(list) else { return };
    dl.shown_top.set(0);
    dl.shown_files.set(false);
    let mut rows: Vec<DuRow> = Vec::new();
    if let Some(n) = node.as_ref() {
        let path = crate::glib::take(disk_node_path(node)).unwrap_or_default();
        for &c in ptr_array_items::<DiskNode>(n.children) {
            let r = folder_row(&*c, &path, n.size);
            r.imp().d.borrow_mut().node = c;
            rows.push(r);
        }
        for f in array_items::<DiskFile>(n.files) {
            let name = name_of(f.name);
            let r = row_new(RowKind::File, name, Some(build_path(&path, name)), f.size, n.size);
            r.imp().d.borrow_mut().mtime = f.mtime;
            rows.push(r);
        }
        let other = disk_node_other_files_count(node);
        if other > 0 {
            rows.push(other_row(other, disk_node_other_files_size(node), n.size, false));
        }
    }
    set_rows(&dl, rows, select);
}

/// While the scan runs: the folders of the root done so far and its files
///
/// # Safety
/// `snap` NULL or valid.
pub unsafe fn disk_usage_list_show_progress(list: &gtk4::Widget, root: &CStr, snap: *const DiskScanSnapshot) {
    let Some(dl) = state(list) else { return };
    let Some(snap) = snap.as_ref().filter(|s| !s.top.is_null()) else { return };
    let files = snap.top_total > 0 || snap.root_files_count > 0;
    let top = ptr_array_items::<DiskNode>(snap.top);
    if top.len() as c_uint == dl.shown_top.get() && files == dl.shown_files.get() {
        return; // nothing new
    }
    let selected = selected_row(&dl).map(|r| r.data().name.clone());
    let mut rows: Vec<DuRow> = Vec::new();
    for &c in top {
        rows.push(folder_row(&*c, root.to_bytes(), snap.size));
    }
    if snap.root_files_count > 0 {
        rows.push(other_row(snap.root_files_count, snap.root_files_size, snap.size, true));
    }
    set_rows(&dl, rows, selected.as_deref());
    dl.shown_top.set(top.len() as c_uint);
    dl.shown_files.set(files);
}

/// No rows
pub fn disk_usage_list_clear(list: &gtk4::Widget) {
    let Some(dl) = state(list) else { return };
    dl.store.remove_all();
    dl.shown_top.set(0);
    dl.shown_files.set(false);
}

/// Name of the selected row, None if none
pub fn disk_usage_list_selected_name(list: &gtk4::Widget) -> Option<CString> {
    state(list).and_then(|dl| selected_row(&dl)).map(|r| r.data().name.clone())
}
