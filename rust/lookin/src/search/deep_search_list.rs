//! The results of the Deep Search tab (search/deep_search_list.rs): a
//! sorted GtkColumnView of the entries found (name, folder below the one
//! searched, size, last change; with a content, the matches and the first
//! matching line), filled while the search runs. Enter or a double click
//! shows the entry in the explorer, Ctrl+Enter opens a file in an editor
//! tab at its first match, Space previews it; the right-click menu does
//! both and copies the path. A range (DeepSearchList::set_range(), the
//! bars of deep_search_charts) shows only the files in it.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::core::date_bins::date_bins_day_of;
use crate::core::path_copy::copy_path;
use crate::core::path_copy::PathCopy;
use crate::gettext::tr;
use crate::search::deep_search::DeepHit;
use crate::search::deep_search_charts::DeepSearchRange;
use crate::theme::icons::{file_type_image, file_type_image_update};
use crate::widgets::focus_route;
use gtk4::glib::subclass::prelude::*;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

// DsColumn
/// A column of the list
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Column {
    Name,
    Folder,
    Size,
    Date,
    Matches,
    Line,
}

/// One row: a hit and its name (offsets in hit.path)
pub(crate) struct RowData {
    hit: DeepHit,
    name: usize,   // offset of the name
    folder: usize, // offset of the folder below the folder searched ("" for it)
    folder_len: usize,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct DsRow {
        pub(crate) d: OnceCell<RowData>,
        pub(crate) day: Cell<i32>, // day of the last change (YYYYMMDD), 0 until needed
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

impl DsRow {
    fn data(&self) -> &RowData {
        self.imp().d.get().expect("a row has its hit")
    }

    fn hit(&self) -> &DeepHit {
        &self.data().hit
    }

    fn path(&self) -> &[u8] {
        &self.hit().path
    }
}

fn row_of(obj: &glib::Object) -> &DsRow {
    obj.downcast_ref::<DsRow>().expect("a DsRow")
}

/// What the list's owner does with a result
pub struct Handlers {
    /// Show it in the explorer
    pub reveal: Box<dyn Fn(&[u8])>,
    /// Open a file in an editor tab at line and column (0-based)
    pub open: Box<dyn Fn(&[u8], i32, i32)>,
    /// Preview it at line (-1: no line); asked by Space, else selected
    pub preview: Box<dyn Fn(&[u8], i32, bool)>,
}

struct Inner {
    app: App,
    handlers: Handlers,
    store: gio::ListStore,
    filtered: gtk4::FilterListModel, // the store through the range
    filter: gtk4::CustomFilter,
    range: Rc<Cell<Option<DeepSearchRange>>>, // applies when set
    selection: gtk4::SingleSelection,
    view: gtk4::ColumnView,
    scroll: gtk4::ScrolledWindow,
    matches: gtk4::ColumnViewColumn,
    line: gtk4::ColumnViewColumn,
    root: RefCell<Vec<u8>>,
}

/// The results list (a handle: clones share it)
#[derive(Clone)]
pub struct DeepSearchList(Rc<Inner>);

impl DsRow {
    fn new(hit: DeepHit, root: &[u8]) -> DsRow {
        let path = &hit.path;
        let name = match path.iter().rposition(|&c| c == b'/') {
            Some(i) if i + 1 < path.len() => i + 1,
            _ => 0,
        };
        let mut folder = 0;
        if !root.is_empty() && path.starts_with(root) {
            folder = root.len();
            while folder < path.len() && path[folder] == b'/' {
                folder += 1;
            }
        }
        let folder_len = if name > folder { name - folder - 1 } else { 0 };
        let row: DsRow = glib::Object::new();
        let _ = row.imp().d.set(RowData { hit, name, folder, folder_len });
        row
    }
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn date_text(mtime: i64) -> String {
    let dt = if mtime > 0 { glib::DateTime::from_unix_local(mtime).ok() } else { None };
    dt.and_then(|dt| dt.format("%Y-%m-%d %H:%M").ok()).map(String::from).unwrap_or_default()
}

impl RowData {
    fn cell_text(&self, col: Column) -> String {
        let h = &self.hit;
        match col {
            Column::Folder => {
                if self.folder_len > 0 {
                    lossy(&h.path[self.folder..self.folder + self.folder_len])
                } else {
                    ".".into()
                }
            }
            Column::Size if h.is_dir => String::new(),
            Column::Size => glib::format_size(h.size).into(),
            Column::Date => date_text(h.mtime),
            Column::Matches if h.matches == 0 => String::new(),
            Column::Matches if h.more => format!("{}+", h.matches),
            Column::Matches => h.matches.to_string(),
            Column::Line => match &h.text {
                None => String::new(),
                Some(text) => {
                    let t = &text;
                    let start = t.iter().position(|&c| c != b' ').unwrap_or(t.len()); // the indentation
                    format!("{}: {}", h.line.wrapping_add(1), lossy(&t[start..]))
                }
            },
            _ => String::new(),
        }
    }
}

impl Column {
    fn cell_chars(self) -> i32 {
        match self {
            Column::Name => 22,
            Column::Folder => 18,
            Column::Size => 9,
            Column::Date => 16,
            Column::Matches => 5,
            Column::Line => 30,
        }
    }
}

fn compare(a: &DsRow, b: &DsRow, col: Column) -> std::cmp::Ordering {
    use std::cmp::Ordering::Equal;
    let (da, db) = (a.data(), b.data());
    let (ha, hb) = (&da.hit, &db.hit);
    let c = match col {
        Column::Name => crate::glib::utf8_collate(&a.path()[da.name..], &b.path()[db.name..]).cmp(&0),
        Column::Folder => {
            let n = da.folder_len.min(db.folder_len);
            let pa = &a.path()[da.folder..];
            let pb = &b.path()[db.folder..];
            // strncmp: up to n bytes, stopping at a NUL (none inside a path)
            match pa[..n.min(pa.len())].cmp(&pb[..n.min(pb.len())]) {
                Equal => da.folder_len.cmp(&db.folder_len),
                c => c,
            }
        }
        Column::Size => ha.size.cmp(&hb.size),
        Column::Date => ha.mtime.cmp(&hb.mtime),
        Column::Matches => ha.matches.cmp(&hb.matches),
        Column::Line => ha.text.as_deref().cmp(&hb.text.as_deref()),
    };
    c.then_with(|| a.path().cmp(b.path())) // a stable order
}

fn in_range(r: &DsRow, range: Option<DeepSearchRange>) -> bool {
    let Some(g) = range else { return true };
    let h = r.hit();
    if h.is_dir {
        return false;
    }
    if g.min_size >= 0 && h.size < g.min_size as u64 {
        return false;
    }
    if g.max_size >= 0 && h.size > g.max_size as u64 {
        return false;
    }
    if g.first_day > 0 || g.last_day > 0 {
        if r.imp().day.get() == 0 {
            r.imp().day.set(date_bins_day_of(h.mtime));
        }
        let day = r.imp().day.get();
        if g.first_day > 0 && day < g.first_day {
            return false;
        }
        if g.last_day > 0 && day > g.last_day {
            return false;
        }
    }
    true
}

impl Inner {
    fn selected(&self) -> Option<DsRow> {
        self.selection.selected_item().and_downcast::<DsRow>()
    }

    fn reveal_row(&self, r: &DsRow) {
        (self.handlers.reveal)(&r.hit().path);
    }

    /// A file in an editor tab, at its first match; a folder in the explorer
    fn open_row(&self, r: &DsRow) {
        let h = r.hit();
        if h.is_dir {
            self.reveal_row(r);
        } else {
            let text = h.text.is_some();
            (self.handlers.open)(&h.path, if text { h.line } else { 0 }, if text { h.column } else { 0 });
        }
    }

    fn preview_row(&self, r: &DsRow, asked: bool) {
        let h = r.hit();
        (self.handlers.preview)(&h.path, if h.text.is_none() { -1 } else { h.line }, asked);
    }

    fn copy_path(&self, r: &DsRow) {
        copy_path(self.app, &r.hit().path, PathCopy::Absolute);
    }
}

// The context menu

#[derive(Clone, Copy)]
enum MenuAction {
    Reveal,
    Open,
    CopyPath,
}

fn menu_item(
    bx: &gtk4::Box,
    popover: &gtk4::Popover,
    text: &str,
    hint: Option<&str>,
    action: MenuAction,
    dl: &Weak<Inner>,
    row: &DsRow,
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
    let (dl, row) = (dl.clone(), row.clone());
    btn.connect_clicked(glib::clone!(
        #[weak]
        popover,
        move |_| {
            popover.popdown();
            let (dl, row) = (dl.clone(), row.clone());
            glib::idle_add_local_once(move || {
                let Some(dl) = dl.upgrade() else { return };
                match action {
                    MenuAction::Reveal => dl.reveal_row(&row),
                    MenuAction::Open => dl.open_row(&row),
                    MenuAction::CopyPath => dl.copy_path(&row),
                }
            });
        }
    ));
    bx.append(&btn);
}

fn on_cell_menu(gesture: &gtk4::GestureClick, x: f64, y: f64, item: &glib::WeakRef<gtk4::ListItem>, dl: &Weak<Inner>) {
    gesture.set_state(gtk4::EventSequenceState::Claimed);
    let (Some(item), Some(dl)) = (item.upgrade(), dl.upgrade()) else { return };
    let Some(row) = item.item().and_downcast::<DsRow>() else { return };
    let Some(cell) = gesture.widget() else { return };
    let view = dl.view.clone();
    dl.selection.set_selected(item.position());
    view.grab_focus();

    let at = cell
        .compute_point(&view, &gtk4::graphene::Point::new(x as f32, y as f32))
        .unwrap_or_else(|| gtk4::graphene::Point::new(0.0, 0.0));
    let popover = gtk4::Popover::new();
    popover.set_parent(&view);
    popover.set_has_arrow(false);
    popover.set_position(gtk4::PositionType::Bottom);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(at.x() as i32, at.y() as i32, 1, 1)));
    popover.set_halign(gtk4::Align::Start);

    let weak = Rc::downgrade(&dl);
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    menu_item(&bx, &popover, &tr("Show in Explorer"), Some("Enter"), MenuAction::Reveal, &weak, &row);
    if !row.hit().is_dir {
        menu_item(&bx, &popover, &tr("Open in Editor"), Some("Ctrl+Enter"), MenuAction::Open, &weak, &row);
    }
    menu_item(&bx, &popover, &tr("Copy Path"), None, MenuAction::CopyPath, &weak, &row);
    popover.set_child(Some(&bx));
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
}

fn setup_cell(item: &gtk4::ListItem, col: Column, dl: Weak<Inner>) {
    let label = gtk4::Label::new(None);
    label.set_width_chars(col.cell_chars());
    let child: gtk4::Widget = if col == Column::Name {
        let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        bx.append(&file_type_image());
        label.set_xalign(0.0);
        label.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
        label.set_hexpand(true);
        bx.append(&label);
        bx.upcast()
    } else {
        let right = col == Column::Size || col == Column::Matches;
        label.set_xalign(if right { 1.0 } else { 0.0 });
        label.set_ellipsize(if col == Column::Line {
            gtk4::pango::EllipsizeMode::End
        } else {
            gtk4::pango::EllipsizeMode::Middle
        });
        if right || col == Column::Date {
            label.add_css_class("ds-num");
        }
        if col == Column::Folder {
            label.add_css_class("cell-muted");
        }
        if col == Column::Line {
            label.add_css_class("ds-code");
        }
        label.upcast()
    };
    let menu = gtk4::GestureClick::new();
    menu.set_button(gdk::BUTTON_SECONDARY);
    let weak_item = item.downgrade();
    menu.connect_pressed(move |gesture, _n, x, y| on_cell_menu(gesture, x, y, &weak_item, &dl));
    child.add_controller(menu);
    item.set_child(Some(&child));
}

fn bind_cell(item: &gtk4::ListItem, col: Column) {
    let (Some(obj), Some(child)) = (item.item(), item.child()) else { return };
    let d = row_of(&obj).data();
    if col == Column::Name {
        let image = child.first_child().and_downcast::<gtk4::Image>().expect("the name's image");
        let label = image.next_sibling().and_downcast::<gtk4::Label>().expect("the name's label");
        let name = String::from_utf8_lossy(&d.hit.path[d.name..]);
        file_type_image_update(&image, &name, d.hit.is_dir);
        label.set_text(&name);
        label.set_tooltip_text(Some(&String::from_utf8_lossy(&d.hit.path)));
    } else if let Some(label) = child.downcast_ref::<gtk4::Label>() {
        let text = d.cell_text(col);
        label.set_text(&text);
        label.set_tooltip_text(if col == Column::Line || col == Column::Folder { Some(text.as_str()) } else { None });
    }
}

fn add_column(
    view: &gtk4::ColumnView,
    title: &str,
    col: Column,
    expand: bool,
    dl: &Weak<Inner>,
) -> gtk4::ColumnViewColumn {
    let factory = gtk4::SignalListItemFactory::new();
    let weak = dl.clone();
    factory.connect_setup(move |_, obj| {
        if let Some(item) = obj.downcast_ref::<gtk4::ListItem>() {
            setup_cell(item, col, weak.clone());
        }
    });
    factory.connect_bind(move |_, obj| {
        if let Some(item) = obj.downcast_ref::<gtk4::ListItem>() {
            bind_cell(item, col);
        }
    });
    let c = gtk4::ColumnViewColumn::new(Some(title), Some(factory));
    c.set_expand(expand);
    c.set_resizable(true);
    let sorter = gtk4::CustomSorter::new(move |a, b| compare(row_of(a), row_of(b), col).into());
    c.set_sorter(Some(&sorter));
    view.append_column(&c);
    c
}

impl DeepSearchList {
    /// The list in its scrolled window (DeepSearchList::widget())
    pub fn new(app: App, handlers: Handlers) -> DeepSearchList {
        let range: Rc<Cell<Option<DeepSearchRange>>> = Rc::default();
        let inner = Rc::new_cyclic(|weak: &Weak<Inner>| {
            let view = gtk4::ColumnView::new(None::<gtk4::SelectionModel>);
            view.set_widget_name("deep-search-list");
            view.add_css_class("data-table");
            view.set_show_column_separators(false);
            let col = |title: &str, c: Column, expand: bool| add_column(&view, &tr(title), c, expand, weak);
            col("Name", Column::Name, true);
            col("Folder", Column::Folder, true);
            col("Size", Column::Size, false);
            col("Last Change", Column::Date, false);
            let matches = col("Matches", Column::Matches, false);
            let line = col("First Match", Column::Line, true);
            matches.set_visible(false);
            line.set_visible(false);

            // Unsorted: the order of the search, each folder before what is below
            let store = gio::ListStore::new::<DsRow>();
            let r = range.clone();
            let filter = gtk4::CustomFilter::new(move |obj| in_range(row_of(obj), r.get()));
            let filtered = gtk4::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
            let sorted = gtk4::SortListModel::new(Some(filtered.clone()), view.sorter());
            sorted.set_incremental(true);
            let selection = gtk4::SingleSelection::new(Some(sorted));
            selection.set_autoselect(true);
            view.set_model(Some(&selection));

            let scroll = gtk4::ScrolledWindow::new();
            scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
            scroll.set_hexpand(true);
            scroll.set_vexpand(true);
            scroll.set_child(Some(&view));
            Inner {
                app,
                handlers,
                store,
                filtered,
                filter,
                range,
                selection,
                view,
                scroll,
                matches,
                line,
                root: RefCell::default(),
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.view.connect_activate(glib::clone!(
            #[strong]
            weak,
            move |_, position| {
                let Some(dl) = weak.upgrade() else { return };
                if let Some(r) = dl.selection.item(position).and_downcast::<DsRow>() {
                    dl.reveal_row(&r);
                }
            }
        ));
        inner.selection.connect_selected_item_notify(glib::clone!(
            #[strong]
            weak,
            move |_| {
                let Some(dl) = weak.upgrade() else { return };
                if let Some(r) = dl.selected() {
                    dl.preview_row(&r, false);
                }
            }
        ));
        focus_route::attach_list(app, &inner.view, &inner.selection);
        // Ctrl+Enter: open in an editor tab (Enter is the activation); Space: preview
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[strong]
            weak,
            move |_, keyval, _code, state| {
                let Some(dl) = weak.upgrade() else { return glib::Propagation::Proceed };
                let mods = state
                    & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK);
                if (keyval == gdk::Key::Return || keyval == gdk::Key::KP_Enter)
                    && mods == gdk::ModifierType::CONTROL_MASK
                {
                    if let Some(r) = dl.selected() {
                        dl.open_row(&r);
                    }
                    return glib::Propagation::Stop;
                }
                if (keyval == gdk::Key::space || keyval == gdk::Key::KP_Space) && mods.is_empty() {
                    if let Some(r) = dl.selected() {
                        dl.preview_row(&r, true);
                    }
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        inner.view.add_controller(keys);
        DeepSearchList(inner)
    }

    /// The scrolled window holding the list
    pub fn widget(&self) -> gtk4::Widget {
        self.0.scroll.clone().upcast()
    }

    /// Its GtkColumnView (for the focus)
    pub fn view(&self) -> gtk4::Widget {
        self.0.view.clone().upcast()
    }

    /// Preview the result selected, as Space does (no result: nothing)
    pub fn preview_selected(&self) {
        if let Some(r) = self.0.selected() {
            self.0.preview_row(&r, true);
        }
    }

    /// No row, no range; the next ones are found below root, with the
    /// content columns shown when content
    pub fn reset(&self, root: Option<&[u8]>, content: bool) {
        let dl = &self.0;
        dl.store.remove_all();
        if dl.range.take().is_some() {
            dl.filter.changed(gtk4::FilterChange::LessStrict);
        }
        *dl.root.borrow_mut() = root.unwrap_or_default().to_vec();
        dl.matches.set_visible(content);
        dl.line.set_visible(content);
    }

    /// Append hits (taken by the rows)
    pub fn add(&self, hits: Vec<DeepHit>) {
        let dl = &self.0;
        let rows: Vec<DsRow> = {
            let root = dl.root.borrow();
            hits.into_iter().map(|hit| DsRow::new(hit, &root)).collect()
        };
        dl.store.splice(dl.store.n_items(), 0, &rows);
    }

    /// Rows found
    pub fn count(&self) -> u32 {
        self.0.store.n_items()
    }

    /// Show only the files in range; None: every result
    pub fn set_range(&self, range: Option<&DeepSearchRange>) {
        let dl = &self.0;
        if dl.range.get().is_none() && range.is_none() {
            return;
        }
        dl.range.set(range.copied());
        dl.filter.changed(gtk4::FilterChange::Different);
    }

    /// Rows shown (the range applied)
    pub fn shown(&self) -> u32 {
        self.0.filtered.n_items()
    }
}
