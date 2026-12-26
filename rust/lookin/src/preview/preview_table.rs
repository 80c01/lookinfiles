//! Order and filter of the tables of the preview (preview/preview_table.rs;
//! PreviewDoc.columns: CSV, spreadsheets, SQLite): a click on a column's
//! header sorts by it (ascending, descending, then the file's order again), and a bar above
//! the preview holds the sheet shown (PreviewDoc.sheets; first "All Sheets",
//! one below the other), the filter of all of them, and for a table shown
//! alone the column sorted by and its direction.
//! The state is kept per file for the session; each change builds the preview
//! again in its worker (AppEvent::PreviewStale, PreviewInput.table) and shows
//! it from its first row, at the same place sideways (a table sorted among
//! others: where the view was).

#![forbid(unsafe_code)]

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_slots::Slot;
use crate::core::app_types::{App, Preview};
use crate::gettext::tr;
use crate::preview::preview_doc::{PreviewColumn, PreviewDoc, TableSort, TableView};
use crate::theme::icons::{icon_button, icon_button_content};
use gtk4::gdk::Key;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Bytes of a local file read to sort or filter all of it
pub const PREVIEW_TABLE_MAX_BYTES: usize = 50 * 1024 * 1024;

/// Wait after the last key typed in the filter
const FILTER_DELAY_MS: u32 = 250;

struct Bar {
    bar: gtk4::Box,
    /// "All Sheets", then each one; hidden when the file has one table
    sheets: gtk4::DropDown,
    sheet_names: gtk4::StringList,
    filter: gtk4::SearchEntry,
    /// "File order", then the columns; hidden with several tables on screen
    order: gtk4::DropDown,
    names: gtk4::StringList,
    direction: gtk4::Button,
}

/// A change being built
struct Pending {
    path: Vec<u8>,
    /// Where the view was sideways
    across: f64,
    /// The view goes to its first row (else it stays on its line)
    to_top: bool,
}

#[derive(Default)]
struct PreviewTables {
    /// The states changed by hand, by path
    files: RefCell<HashMap<Vec<u8>, TableView>>,
    /// File whose table is on screen
    shown_path: RefCell<Option<Vec<u8>>>,
    columns: RefCell<Vec<PreviewColumn>>,
    sheets: RefCell<Vec<Vec<u8>>>,
    all_sheets: RefCell<Vec<u8>>,
    /// The sheet on screen, None: all of them
    sheet: Cell<Option<u32>>,
    pending: RefCell<Option<Pending>>,
    bar: RefCell<Option<Rc<Bar>>>,
    /// The bar is being filled: its signals are not the user's
    filling: Cell<bool>,
}

impl Preview {
    fn tables_of(&self) -> Rc<PreviewTables> {
        self.ext.get_or_init()
    }
}

impl PreviewTables {
    fn shown_view(&self) -> TableView {
        let path = self.shown_path.borrow();
        path.as_ref().and_then(|p| self.files.borrow().get(p).cloned()).unwrap_or_default()
    }

    /// The table alone on screen
    fn single(&self) -> Option<u32> {
        if self.sheets.borrow().len() > 1 {
            self.sheet.get()
        } else {
            Some(0)
        }
    }

    fn bar(&self) -> Option<Rc<Bar>> {
        self.bar.borrow().clone()
    }

    /// Put the state of the file shown in the bar
    fn fill_bar(&self) {
        let Some(b) = self.bar() else { return };
        let view = self.shown_view();
        let single = self.single();
        let sort = single.and_then(|s| view.sort(s));
        self.filling.set(true);
        let names: Vec<String> = std::iter::once(tr("File order"))
            .chain(self.columns.borrow().iter().map(|c| String::from_utf8_lossy(&c.name).into_owned()))
            .collect();
        fill_names(&b.names, &names);
        b.order.set_sensitive(names.len() > 1);
        b.order.set_visible(single.is_some());
        b.direction.set_visible(single.is_some());
        let sheets: Vec<String> = std::iter::once(String::from_utf8_lossy(&self.all_sheets.borrow()).into_owned())
            .chain(self.sheets.borrow().iter().map(|n| String::from_utf8_lossy(n).into_owned()))
            .collect();
        fill_names(&b.sheet_names, &sheets);
        b.sheets.set_visible(sheets.len() > 2);
        b.sheets.set_selected(self.sheet.get().map_or(0, |s| s + 1));
        b.order.set_selected(sort.map_or(0, |s| s.column + 1));
        // (the text being typed may be ahead of the one built)
        if !b.filter.has_focus()
            && !b.filter.focus_child().is_some_and(|c| c.has_focus())
            && b.filter.text() != view.filter
        {
            b.filter.set_text(&view.filter);
        }
        b.direction.set_sensitive(sort.is_some());
        let descending = sort.is_some_and(|s| s.descending);
        icon_button_content(&b.direction, if descending { "pan-down" } else { "pan-up" }, None);
        self.filling.set(false);
    }
}

/// Put names in a list, left alone when it has them (its popover may be open)
fn fill_names(list: &gtk4::StringList, names: &[String]) {
    let same = names.len() == list.n_items() as usize
        && names.iter().enumerate().all(|(i, n)| list.string(i as u32).is_some_and(|s| s == n.as_str()));
    if !same {
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        list.splice(0, list.n_items(), &names);
    }
}

/// A list of names in the bar: a long one is cut in the button (the bar must
/// not widen the panel), whole in the popover
fn names_drop_down(names: &gtk4::StringList, tooltip: &str) -> gtk4::DropDown {
    let drop = gtk4::DropDown::new(Some(names.clone()), None::<gtk4::Expression>);
    drop.set_list_factory(drop.factory().as_ref());
    let button = gtk4::SignalListItemFactory::new();
    button.connect_setup(|_, item| {
        let label = gtk4::Label::new(None);
        label.set_xalign(0.0);
        label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        label.set_max_width_chars(20);
        if let Some(item) = item.downcast_ref::<gtk4::ListItem>() {
            item.set_child(Some(&label));
        }
    });
    button.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk4::ListItem>() else { return };
        let name = item.item().and_downcast::<gtk4::StringObject>();
        if let (Some(label), Some(name)) = (item.child().and_downcast::<gtk4::Label>(), name) {
            label.set_text(&name.string());
        }
    });
    drop.set_factory(Some(&button));
    drop.set_tooltip_text(Some(tooltip));
    drop
}

/// Change the order of the table alone on screen
fn change_sort(app: App, edit: impl FnOnce(Option<TableSort>) -> Option<TableSort>) {
    if let Some(sheet) = app.preview.tables_of().single() {
        change(app, true, |v| v.set_sort(sheet, edit(v.sort(sheet))));
    }
}

/// Change the state of the file on screen and build its preview again, shown
/// from its first row or (to_top false) where the view is
fn change(app: App, to_top: bool, edit: impl FnOnce(&mut TableView)) {
    let t = app.preview.tables_of();
    let Some(path) = t.shown_path.borrow().clone() else { return };
    let before = t.shown_view();
    let mut view = before.clone();
    edit(&mut view);
    if view == before {
        return;
    }
    // (another sheet has other columns)
    let same_sheet = view.sheet == before.sheet;
    let across =
        app.preview.text_view.get().filter(|_| same_sheet).and_then(|v| v.hadjustment()).map_or(0.0, |a| a.value());
    t.pending.replace(Some(Pending { path: path.clone(), across, to_top }));
    if view == TableView::default() {
        t.files.borrow_mut().remove(&path);
    } else {
        t.files.borrow_mut().insert(path, view);
    }
    if same_sheet {
        t.fill_bar(); // (else once the sheet is there)
    }
    app_emit(app, AppEvent::PreviewStale);
}

/// Put the bar above content (the preview's text area); returns the box to
/// put in its place
pub fn preview_table_wrap(app: App, content: &gtk4::Widget) -> gtk4::Widget {
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    bar.add_css_class("notepad-bar");
    bar.set_visible(false);

    let sheet_names = gtk4::StringList::new(&[]);
    let sheets = names_drop_down(&sheet_names, &tr("Show All or Only One"));
    bar.append(&sheets);
    let filter = gtk4::SearchEntry::new();
    filter.set_placeholder_text(Some(&tr("Filter the rows")));
    filter.set_tooltip_text(Some(&tr(
        "Only the rows with a cell that holds this text (Tab from the table, Esc back to it)",
    )));
    filter.set_search_delay(FILTER_DELAY_MS);
    filter.set_hexpand(true);
    filter.set_width_chars(8);
    bar.append(&filter);

    let names = gtk4::StringList::new(&[]);
    let order = names_drop_down(&names, &tr("Sort by a Column (or click its header)"));
    bar.append(&order);
    let direction = icon_button("pan-up", Some(tr("Reverse the Order").as_str()));
    bar.append(&direction);

    filter.connect_search_changed(move |f| {
        if !app.preview.tables_of().filling.get() {
            change(app, true, |v| v.filter = f.text().trim().to_string());
        }
    });
    let to_table = move || {
        if let Some(view) = app.preview.text_view.get() {
            view.grab_focus();
        }
    };
    filter.connect_stop_search(move |_| to_table());
    filter.connect_activate(move |_| to_table());
    sheets.connect_selected_notify(move |s| {
        if !app.preview.tables_of().filling.get() && s.selected() != gtk4::INVALID_LIST_POSITION {
            change(app, true, |v| v.sheet = s.selected().checked_sub(1));
        }
    });
    order.connect_selected_notify(move |o| {
        if app.preview.tables_of().filling.get() {
            return;
        }
        let column = o.selected().checked_sub(1).filter(|_| o.selected() != gtk4::INVALID_LIST_POSITION);
        change_sort(app, |_| column.map(|column| TableSort { column, descending: false }));
    });
    direction.connect_clicked(move |_| {
        change_sort(app, |s| s.map(|s| TableSort { descending: !s.descending, ..s }));
    });
    // Esc anywhere in the bar: back to the table
    let keys = gtk4::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            to_table();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    bar.add_controller(keys);

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    bx.set_hexpand(true);
    bx.set_vexpand(true);
    bx.append(&bar);
    bx.append(content);
    app.preview.tables_of().bar.replace(Some(Rc::new(Bar {
        bar,
        sheets,
        sheet_names,
        filter,
        order,
        names,
        direction,
    })));
    bx.upcast()
}

impl Preview {
    /// A copy of the state of the file at path for the preview worker, None
    /// when its table is shown as the file has it
    pub fn table_state(&self, path: &[u8]) -> Option<TableView> {
        self.tables_of().files.borrow().get(path).cloned()
    }

    /// A change of the table of the file at path is being built: the view goes
    /// to its first row, not back to the line it was on
    pub fn table_changing(&self, path: Option<&[u8]>) -> bool {
        self.tables_of().pending.borrow().as_ref().is_some_and(|p| p.to_top && Some(p.path.as_slice()) == path)
    }

    /// The preview now shows doc, the preview of the file at path (None:
    /// something without a table that sorts)
    pub fn table_shown(&self, doc: Option<&PreviewDoc>, path: &[u8]) {
        let t = self.tables_of();
        let columns = doc.map(|d| d.columns.clone()).unwrap_or_default();
        let sheets = doc.map(|d| d.sheets.clone()).unwrap_or_default();
        let sheet = doc.and_then(|d| d.sheet);
        // (an empty sheet: the bar stays, to choose another one)
        let shown = !columns.is_empty() || sheets.len() > 1;
        let same = t.shown_path.borrow().as_deref() == Some(path);
        t.shown_path.replace(shown.then(|| path.to_vec()));
        t.columns.replace(columns);
        t.sheets.replace(sheets);
        t.all_sheets.replace(doc.map(|d| d.all_sheets.clone()).unwrap_or_default());
        t.sheet.set(sheet);
        let Some(b) = t.bar() else { return };
        if !shown {
            leave_bar(&self.text_view, &b);
            return;
        }
        if !same {
            // Another file: its own filter, whatever has the focus
            t.filling.set(true);
            b.filter.set_text(&t.shown_view().filter);
            t.filling.set(false);
        }
        t.fill_bar();
        b.bar.set_visible(true);
        if t.pending.borrow().as_ref().is_some_and(|p| p.path == path) {
            let across = t.pending.take().map_or(0.0, |p| p.across);
            if let Some(adj) = self.text_view.get().and_then(|v| v.hadjustment()) {
                adj.set_value(across);
            }
        }
    }
}

/// Hide the bar; the focus it had goes to the preview
fn leave_bar(text_view: &Slot<gtk4::TextView>, b: &Bar) {
    if b.bar.focus_child().is_some() {
        if let Some(view) = text_view.get() {
            view.grab_focus();
        }
    }
    b.bar.set_visible(false);
}

impl Preview {
    /// Another entry is previewed: hide the bar of the table of another file
    pub fn table_reset(&self, path: Option<&[u8]>) {
        let t = self.tables_of();
        if t.shown_path.borrow().is_none() || t.shown_path.borrow().as_deref() == path {
            return;
        }
        t.shown_path.replace(None);
        t.columns.replace(Vec::new());
        t.pending.replace(None);
        if let Some(b) = t.bar() {
            leave_bar(&self.text_view, &b);
        }
    }
}

/// Click at (x, y) in the preview (widget coordinates): on the header of a
/// column, sorts by it; true when handled
pub fn preview_table_click(app: App, x: f64, y: f64) -> bool {
    let t = app.preview.tables_of();
    if t.shown_path.borrow().is_none() {
        return false;
    }
    let Some(view) = app.preview.text_view.get() else { return false };
    let (bx, by) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
    let Some(iter) = view.iter_at_location(bx, by) else { return false };
    let offset = iter.offset();
    let column = t.columns.borrow().iter().find(|c| c.holds(offset)).map(|c| (c.sheet, c.column));
    let Some((sheet, column)) = column else { return false };
    change(app, t.single().is_some(), |v| v.cycle(sheet, column));
    true
}

impl Preview {
    /// Tab in the preview of a table: to its filter; true when handled
    pub fn table_key(&self, keyval: Key, state: gdk::ModifierType) -> bool {
        let tab = keyval == gdk::Key::Tab || keyval == gdk::Key::KP_Tab;
        let mods = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK;
        let t = self.tables_of();
        if !tab || state.intersects(mods) || t.shown_path.borrow().is_none() {
            return false;
        }
        t.bar().is_some_and(|b| b.filter.grab_focus())
    }

    pub fn table_free(&self) {
        drop(self.ext.take::<PreviewTables>());
    }
}
