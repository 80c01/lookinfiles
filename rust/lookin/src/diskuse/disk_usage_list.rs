//! The breakdown of the Disk Usage tab (diskuse/disk_usage_list.rs): a
//! GtkColumnView of the folders and files of one folder (name, share with a
//! bar, size, files, last change), largest first, sorted by a click on a
//! column header. The largest files of the folder are listed, the others
//! summed up in one row. While the scan runs it shows the folders of the
//! root done so far. Read only.

use crate::core::app_types::App;
use crate::core::disk_scan::{DiskFolder, DiskNode, DiskScanSnapshot};
use crate::core::disk_stats::{disk_format_percent, disk_percent};
use crate::core::nav_keys::NavAction;
use crate::core::nav_keys::NavPrefix;
use crate::core::path_copy::copy_path;
use crate::core::path_copy::PathCopy;
use crate::gettext::{ntr, tr};
use crate::glib::build_filename;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::icons::{file_type_image, file_type_image_update};
use crate::widgets::focus_route::attach_list;
use crate::widgets::panels::app_nav_style;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::subclass::prelude::*;
use gtk4::pango::EllipsizeMode;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::rc::{Rc, Weak};

const LIST_KEY: &str = "lookin-disk-usage-list";

// DuColumn
/// A column of the list
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Column {
    Name,
    Share,
    Size,
    Files,
    Date,
}

// NavPrefix, NavAction

#[derive(Clone, Copy, PartialEq, Default)]
enum RowKind {
    #[default]
    Dir,
    File,
    /// the files not listed, summed up
    Other,
}

/// One row, as shown
#[derive(Default)]
pub struct RowData {
    kind: RowKind,
    /// shown name
    name: Vec<u8>,
    /// full path, None for RowKind::Other
    path: Option<Vec<u8>>,
    size: u64,
    /// size of the folder shown: the share
    total: u64,
    /// files inside (folders), counted (RowKind::Other), 0 (files)
    files: u64,
    mtime: i64,
    /// folder, None while the scan runs
    folder: Option<DiskFolder>,
    unreadable: bool,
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

/// What the rows ask
#[derive(Default)]
pub struct DiskUsageListFns {
    /// Enter or a double click: the folder (None for a file, or while the
    /// tree is read) and the full path
    pub activate: Option<Box<dyn Fn(Option<&DiskFolder>, Option<&[u8]>)>>,
    /// Backspace, Alt+Up, Left: the parent folder
    pub up: Option<Box<dyn Fn()>>,
    /// Show in Explorer
    pub reveal: Option<Box<dyn Fn(Option<&[u8]>)>>,
    /// Exclude from the Calculation (None: not in the menu)
    pub exclude: Option<Box<dyn Fn(Option<&[u8]>)>>,
    /// The selection changed: the name of the row, None for none
    pub selected: Option<Box<dyn Fn(Option<&[u8]>)>>,
}

struct DuList {
    app: App,
    handlers: DiskUsageListFns,
    store: gio::ListStore,
    selection: gtk4::SingleSelection,
    view: gtk4::ColumnView,
    /// folders of the root shown while the scan runs
    shown_top: Cell<usize>,
    /// the row of the root's files shown while it runs
    shown_files: Cell<bool>,
}

impl Column {
    fn cell_chars(self) -> i32 {
        match self {
            Column::Name => 24,
            Column::Share => 7,
            Column::Size => 10,
            Column::Files => 8,
            Column::Date => 10,
        }
    }
}

fn date_text(mtime: i64) -> String {
    if mtime <= 0 {
        return String::new();
    }
    glib::DateTime::from_unix_local(mtime)
        .ok()
        .and_then(|dt| dt.format("%Y-%m-%d").ok())
        .map_or_else(String::new, |s| s.to_string())
}

impl RowData {
    /// Text of a cell (not the name or the share)
    fn cell_text(&self, col: Column) -> String {
        match col {
            Column::Size if self.unreadable => "?".to_string(),
            Column::Size => glib::format_size(self.size).to_string(),
            Column::Files if self.kind == RowKind::File => String::new(),
            Column::Files if self.unreadable => "?".to_string(),
            Column::Files => self.files.to_string(),
            Column::Date => date_text(self.mtime),
            _ => String::new(),
        }
    }
}

fn lossy(s: &[u8]) -> String {
    String::from_utf8_lossy(s).into_owned()
}

fn setup(dl: &Weak<DuList>, item: &gtk4::ListItem, col: Column) {
    let child: gtk4::Widget = if col == Column::Name {
        let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        bx.append(&file_type_image());
        let label = gtk4::Label::new(None);
        label.set_xalign(0.0);
        label.set_ellipsize(EllipsizeMode::Middle);
        label.set_width_chars(col.cell_chars());
        label.set_hexpand(true);
        bx.append(&label);
        bx.upcast()
    } else if col == Column::Share {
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
        label.set_width_chars(col.cell_chars());
        label.add_css_class("du-num");
        bx.append(&label);
        bx.upcast()
    } else {
        let label = gtk4::Label::new(None);
        label.set_xalign(if col == Column::Date { 0.0 } else { 1.0 });
        label.set_width_chars(col.cell_chars());
        label.add_css_class("du-num");
        label.upcast()
    };
    let menu = gtk4::GestureClick::new();
    menu.set_button(gdk::BUTTON_SECONDARY);
    let (dl, item_ref) = (dl.clone(), item.downgrade());
    menu.connect_pressed(move |gesture, _, x, y| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        if let (Some(dl), Some(item)) = (dl.upgrade(), item_ref.upgrade()) {
            dl.cell_menu(&item, gesture, x, y);
        }
    });
    child.add_controller(menu);
    item.set_child(Some(&child));
}

fn bind(item: &gtk4::ListItem, col: Column) {
    let (Some(row), Some(child)) = (item.item().and_downcast::<DuRow>(), item.child()) else { return };
    let r = row.data();
    if col == Column::Name {
        let (Some(image), Some(label)) =
            (child.first_child().and_downcast::<gtk4::Image>(), child.last_child().and_downcast::<gtk4::Label>())
        else {
            return;
        };
        let icon_name = if r.kind == RowKind::Other { "".into() } else { String::from_utf8_lossy(&r.name) };
        file_type_image_update(&image, &icon_name, r.kind == RowKind::Dir);
        if r.unreadable {
            // TRANSLATORS: a folder that could not be read
            label.set_text(&tr("%s (unreadable)").replacen("%s", &lossy(&r.name), 1));
        } else {
            label.set_text(&lossy(&r.name));
        }
        label.set_tooltip_text(r.path.as_deref().map(lossy).as_deref());
        if r.kind == RowKind::Other || r.unreadable {
            label.add_css_class("cell-muted");
        } else {
            label.remove_css_class("cell-muted");
        }
    } else if col == Column::Share {
        let (Some(bar), Some(label)) =
            (child.first_child().and_downcast::<gtk4::LevelBar>(), child.last_child().and_downcast::<gtk4::Label>())
        else {
            return;
        };
        bar.set_value((disk_percent(r.size, r.total) / 100.0).clamp(0.0, 1.0));
        label.set_text(&disk_format_percent(r.size, r.total));
    } else if let Some(label) = child.downcast_ref::<gtk4::Label>() {
        label.set_text(&r.cell_text(col));
    }
}

/// The names in the order of g_utf8_collate()
fn collate(a: &[u8], b: &[u8]) -> Ordering {
    glib::GString::from(String::from_utf8_lossy(a).as_ref()).as_gstr().collate(String::from_utf8_lossy(b).as_ref())
}

impl RowData {
    fn compare_by(&self, b: &RowData, col: Column) -> Ordering {
        match col {
            Column::Name => collate(&self.name, &b.name),
            Column::Share | Column::Size => self.size.cmp(&b.size),
            Column::Files => self.files.cmp(&b.files),
            Column::Date => self.mtime.cmp(&b.mtime),
        }
    }
}

/// Ties by name: a stable order
fn compare(a: &glib::Object, b: &glib::Object, col: Column) -> Ordering {
    let (Some(a), Some(b)) = (a.downcast_ref::<DuRow>(), b.downcast_ref::<DuRow>()) else { return Ordering::Equal };
    let (a, b) = (a.data(), b.data());
    a.compare_by(&b, col).then_with(|| collate(&a.name, &b.name))
}

fn add_column(
    dl: &Weak<DuList>,
    view: &gtk4::ColumnView,
    title: &str,
    col: Column,
    expand: bool,
) -> gtk4::ColumnViewColumn {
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

impl DuList {
    fn selected_row(&self) -> Option<DuRow> {
        self.selection.selected_item().and_downcast::<DuRow>()
    }

    fn activate_row(&self, r: &DuRow) {
        let Some(activate) = &self.handlers.activate else { return };
        let (kind, folder, path) = {
            let d = r.data();
            (d.kind, d.folder.clone(), d.path.clone())
        };
        if kind == RowKind::Other {
            return;
        }
        activate(folder.as_ref(), path.as_deref());
    }

    fn go_up(&self) {
        if let Some(up) = &self.handlers.up {
            up();
        }
    }

    /// After the list's navigation keys (attach_list()), which leave Left /
    /// Right and Enter: into the folder, back to its parent
    fn on_key(&self, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        let mods =
            state & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK);
        if keyval == gdk::Key::BackSpace && mods.is_empty() {
            self.go_up();
            return glib::Propagation::Stop;
        }
        if (keyval == gdk::Key::Up || keyval == gdk::Key::KP_Up) && mods == gdk::ModifierType::ALT_MASK {
            self.go_up();
            return glib::Propagation::Stop;
        }
        let mut next = NavPrefix::None;
        let style = app_nav_style(self.app);
        match style.lookup(NavPrefix::None, keyval, state, Some(&mut next)) {
            NavAction::Forward => {
                if let Some(r) = self.selected_row().filter(|r| r.data().kind == RowKind::Dir) {
                    self.activate_row(&r);
                }
                glib::Propagation::Stop
            }
            NavAction::Backward => {
                self.go_up();
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        }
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

impl DuList {
    fn run_menu_action(&self, row: &DuRow, action: MenuAction) {
        let path = row.data().path.clone();
        match action {
            MenuAction::Open => self.activate_row(row),
            MenuAction::Reveal => {
                if let Some(reveal) = &self.handlers.reveal {
                    reveal(path.as_deref());
                }
            }
            MenuAction::CopyPath => copy_path(self.app, path.as_deref().map_or(&[][..], |p| p), PathCopy::Absolute),
            MenuAction::Exclude => {
                if let Some(exclude) = &self.handlers.exclude {
                    exclude(path.as_deref());
                }
            }
        }
    }

    fn menu_item(
        self: &Rc<Self>,
        bx: &gtk4::Box,
        popover: &gtk4::Popover,
        row: &DuRow,
        text: &str,
        hint: Option<&str>,
        action: MenuAction,
    ) {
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
        let (weak, popover, row) = (Rc::downgrade(self), popover.downgrade(), row.clone());
        btn.connect_clicked(move |_| {
            if let Some(p) = popover.upgrade() {
                p.popdown();
            }
            let (weak, row) = (weak.clone(), row.clone());
            glib::idle_add_local_once(move || {
                if let Some(dl) = weak.upgrade() {
                    dl.run_menu_action(&row, action);
                }
            });
        });
        bx.append(&btn);
    }

    fn cell_menu(self: &Rc<Self>, item: &gtk4::ListItem, gesture: &gtk4::GestureClick, x: f64, y: f64) {
        let Some(r) = item.item().and_downcast::<DuRow>() else { return };
        let (kind, open) = {
            let d = r.data();
            (d.kind, d.folder.is_some())
        };
        if kind == RowKind::Other {
            return;
        }
        let Some(cell) = gesture.widget() else { return };
        let view = &self.view;
        self.selection.set_selected(item.position());
        view.grab_focus();

        let at = cell
            .compute_point(view, &gtk4::graphene::Point::new(x as f32, y as f32))
            .unwrap_or_else(|| gtk4::graphene::Point::new(0.0, 0.0));
        let popover = gtk4::Popover::new();
        popover.set_parent(view);
        popover.set_has_arrow(false);
        popover.set_position(gtk4::PositionType::Bottom);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(at.x() as i32, at.y() as i32, 1, 1)));
        popover.set_halign(gtk4::Align::Start);

        let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        if open {
            self.menu_item(&bx, &popover, &r, &tr("Open Folder"), Some("Enter"), MenuAction::Open);
        }
        self.menu_item(
            &bx,
            &popover,
            &r,
            &tr("Show in Explorer"),
            (kind == RowKind::File).then_some("Enter"),
            MenuAction::Reveal,
        );
        self.menu_item(&bx, &popover, &r, &tr("Copy Path"), None, MenuAction::CopyPath);
        if self.handlers.exclude.is_some() {
            bx.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
            self.menu_item(&bx, &popover, &r, &tr("Exclude from the Calculation"), None, MenuAction::Exclude);
        }
        popover.set_child(Some(&bx));
        popover.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        popover.popup();
    }
}

fn state(list: &gtk4::Widget) -> Option<Rc<DuList>> {
    rust_data::<_, DuList>(list, LIST_KEY)
}

/// The list in its scrolled window; the navigation keys of the global mode
/// move in it (attach_list())
pub fn disk_usage_list_new(app: App, handlers: DiskUsageListFns) -> gtk4::Widget {
    let store = gio::ListStore::new::<DuRow>();
    let view = gtk4::ColumnView::new(None::<gtk4::SelectionModel>);
    view.set_widget_name("disk-usage-list");
    view.add_css_class("data-table");
    view.set_show_column_separators(false);
    let sorted = gtk4::SortListModel::new(Some(store.clone()), view.sorter());
    let selection = gtk4::SingleSelection::new(Some(sorted));
    let dl = Rc::new(DuList {
        app,
        handlers,
        store,
        selection: selection.clone(),
        view: view.clone(),
        shown_top: Cell::new(0),
        shown_files: Cell::new(false),
    });
    let weak = Rc::downgrade(&dl);
    add_column(&weak, &view, &tr("Name"), Column::Name, true);
    add_column(&weak, &view, &tr("Share"), Column::Share, true);
    let size = add_column(&weak, &view, &tr("Size"), Column::Size, false);
    add_column(&weak, &view, &tr("Files"), Column::Files, false);
    add_column(&weak, &view, &tr("Last Change"), Column::Date, false);

    selection.set_autoselect(true);
    view.set_model(Some(&selection));
    view.sort_by_column(Some(&size), gtk4::SortType::Descending);
    let w = weak.clone();
    view.connect_activate(move |_, position| {
        let Some(dl) = w.upgrade() else { return };
        if let Some(r) = dl.selection.item(position).and_downcast::<DuRow>() {
            dl.activate_row(&r);
        }
    });
    let w = weak.clone();
    selection.connect_selected_notify(move |_| {
        let Some(dl) = w.upgrade() else { return };
        let Some(selected) = &dl.handlers.selected else { return };
        let name = dl.selected_row().map(|r| r.data().name.clone());
        selected(name.as_deref());
    });
    set_rust_data(&view, LIST_KEY, dl.clone());
    attach_list(app, &view, &selection);
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let w = weak.clone();
    keys.connect_key_pressed(move |_, keyval, _, state| {
        w.upgrade().map_or(glib::Propagation::Proceed, |dl| dl.on_key(keyval, state))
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

impl DuRow {
    fn new(data: RowData) -> DuRow {
        let obj: DuRow = glib::Object::new();
        obj.imp().d.replace(data);
        obj
    }
}

fn folder_row(n: &DiskNode, folder: Option<DiskFolder>, parent_path: &[u8], total: u64) -> DuRow {
    DuRow::new(RowData {
        kind: RowKind::Dir,
        name: n.name.clone(),
        path: Some(build_filename(parent_path, &n.name)),
        size: n.size,
        total,
        files: n.n_files,
        mtime: n.mtime,
        folder,
        unreadable: n.unreadable,
    })
}

/// The row of the files not listed: "12 other files" or, when none of them
/// is listed, "12 files"
fn other_row(count: u64, size: u64, total: u64, all: bool) -> DuRow {
    // TRANSLATORS: %s is a number of files
    let format = if all { ntr("%s file", "%s files", count) } else { ntr("%s other file", "%s other files", count) };
    let name = format.as_str().replacen("%s", &count.to_string(), 1);
    DuRow::new(RowData {
        kind: RowKind::Other,
        name: name.as_bytes().to_vec(),
        size,
        total,
        files: count,
        ..RowData::default()
    })
}

impl DuList {
    /// Select the row named select (else the first)
    fn select_name(&self, select: Option<&[u8]>) {
        let n = self.selection.n_items();
        let mut pos = 0;
        if let Some(select) = select {
            if let Some(i) = (0..n)
                .find(|&i| self.selection.item(i).and_downcast::<DuRow>().is_some_and(|r| r.data().name == select))
            {
                pos = i;
            }
        }
        if n > 0 {
            self.selection.set_selected(pos);
            self.view.scroll_to(pos, None, gtk4::ListScrollFlags::FOCUS | gtk4::ListScrollFlags::SELECT, None);
        }
    }

    /// Put the rows in the list, the one named select selected (else the first)
    fn set_rows(&self, rows: Vec<DuRow>, select: Option<&[u8]>) {
        self.store.splice(0, self.store.n_items(), &rows);
        self.select_name(select);
    }
}

/// Select the row named name (scrolled to)
pub fn disk_usage_list_select(list: &gtk4::Widget, name: Option<&[u8]>) {
    if let (Some(dl), Some(name)) = (state(list), name) {
        dl.select_name(Some(name));
    }
}

/// Show the folders and files of folder (the whole tree is read); select is
/// the name of the row to select, None for the first
pub fn disk_usage_list_show_folder(list: &gtk4::Widget, folder: &DiskFolder, select: Option<&[u8]>) {
    let Some(dl) = state(list) else { return };
    dl.shown_top.set(0);
    dl.shown_files.set(false);
    let path = folder.path();
    let rows = folder.read(|tree, n| {
        let folders = tree.children(folder.id()).map(|(id, c)| folder_row(c, Some(folder.at(id)), &path, n.size));
        let files = n.files.iter().map(|f| {
            DuRow::new(RowData {
                kind: RowKind::File,
                name: f.name.clone(),
                path: Some(build_filename(&path, &f.name)),
                size: f.size,
                total: n.size,
                mtime: f.mtime,
                ..RowData::default()
            })
        });
        let other = n.other_files_count();
        let others = (other > 0).then(|| other_row(other, n.other_files_size(), n.size, false));
        folders.chain(files).chain(others).collect()
    });
    dl.set_rows(rows, select);
}

/// While the scan runs: the folders of the root done so far and its files
pub fn disk_usage_list_show_progress(list: &gtk4::Widget, root: &[u8], snap: &DiskScanSnapshot) {
    let Some(dl) = state(list) else { return };
    let files = snap.top_total > 0 || snap.root_files_count > 0;
    if snap.top.len() == dl.shown_top.get() && files == dl.shown_files.get() {
        return; // nothing new
    }
    let selected = dl.selected_row().map(|r| r.data().name.clone());
    let mut rows: Vec<DuRow> = snap.top.iter().map(|n| folder_row(n, None, root, snap.size)).collect();
    if snap.root_files_count > 0 {
        rows.push(other_row(snap.root_files_count, snap.root_files_size, snap.size, true));
    }
    dl.set_rows(rows, selected.as_deref());
    dl.shown_top.set(snap.top.len());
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
pub fn disk_usage_list_selected_name(list: &gtk4::Widget) -> Option<Vec<u8>> {
    state(list).and_then(|dl| dl.selected_row()).map(|r| r.data().name.clone())
}
