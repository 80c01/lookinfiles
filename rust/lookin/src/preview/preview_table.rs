//! Order and filter of the tables of the preview (preview/preview_table.rs;
//! PreviewDoc.columns: CSV): a click on a column's header sorts by it
//! (ascending, descending, then the file's order again), and a bar above
//! the preview holds the filter, the column sorted by and its direction.
//! The state is kept per file for the session; each change builds the
//! preview again in its worker (APP_EVENT_PREVIEW_STALE, PreviewInput.table)
//! and shows it from its first row, at the same place sideways.

#![forbid(unsafe_code)]

use crate::core::app_events::{app_emit, APP_EVENT_PREVIEW_STALE};
use crate::core::app_types::App;
use crate::gettext::tr;
use crate::preview::preview_doc::{PreviewColumn, PreviewDoc, TableSort, TableView};
use crate::theme::icons::{icon_button, icon_button_content};
use gtk4::glib::translate::IntoGlib;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_int, c_uint};
use std::rc::Rc;

/// Bytes of a local file read to sort or filter all of it
pub const PREVIEW_TABLE_MAX_BYTES: usize = 50 * 1024 * 1024;

/// Wait after the last key typed in the filter
const FILTER_DELAY_MS: u32 = 250;

struct Bar {
    bar: gtk4::Box,
    filter: gtk4::SearchEntry,
    /// "File order", then the columns
    order: gtk4::DropDown,
    names: gtk4::StringList,
    direction: gtk4::Button,
}

#[derive(Default)]
struct PreviewTables {
    /// The states changed by hand, by path
    files: RefCell<HashMap<Vec<u8>, TableView>>,
    /// File whose table is on screen
    shown_path: RefCell<Option<Vec<u8>>>,
    columns: RefCell<Vec<PreviewColumn>>,
    /// File of the change being built, and where the view was sideways
    pending: RefCell<Option<(Vec<u8>, f64)>>,
    bar: RefCell<Option<Rc<Bar>>>,
    /// The bar is being filled: its signals are not the user's
    filling: Cell<bool>,
}

fn tables_of(app: App) -> Rc<PreviewTables> {
    app.ext.get_or_init()
}

fn tr_text(msgid: &str) -> String {
    crate::gettext::tr(msgid).to_string_lossy().into_owned()
}

fn text_view(app: App) -> Option<gtk4::TextView> {
    app.text_view.get().and_downcast()
}

impl PreviewTables {
    fn shown_view(&self) -> TableView {
        let path = self.shown_path.borrow();
        path.as_ref().and_then(|p| self.files.borrow().get(p).cloned()).unwrap_or_default()
    }

    fn bar(&self) -> Option<Rc<Bar>> {
        self.bar.borrow().clone()
    }

    /// Put the state of the file shown in the bar
    fn fill_bar(&self) {
        let Some(b) = self.bar() else { return };
        let view = self.shown_view();
        self.filling.set(true);
        let names: Vec<String> = std::iter::once(tr_text("File order"))
            .chain(self.columns.borrow().iter().map(|c| String::from_utf8_lossy(&c.name).into_owned()))
            .collect();
        let same = names.len() == b.names.n_items() as usize
            && names.iter().enumerate().all(|(i, n)| b.names.string(i as u32).is_some_and(|s| s == n.as_str()));
        if !same {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            b.names.splice(0, b.names.n_items(), &names);
        }
        b.order.set_selected(view.sort.map_or(0, |s| s.column + 1));
        // (the text being typed may be ahead of the one built)
        if !b.filter.has_focus() && !b.filter.focus_child().is_some_and(|c| c.has_focus()) && b.filter.text() != view.filter {
            b.filter.set_text(&view.filter);
        }
        b.direction.set_sensitive(view.sort.is_some());
        let descending = view.sort.is_some_and(|s| s.descending);
        icon_button_content(&b.direction, if descending { c"pan-down" } else { c"pan-up" }, None);
        self.filling.set(false);
    }
}

/// Change the state of the table on screen and build it again
fn change(app: App, edit: impl FnOnce(&mut TableView)) {
    let t = tables_of(app);
    let Some(path) = t.shown_path.borrow().clone() else { return };
    let before = t.shown_view();
    let mut view = before.clone();
    edit(&mut view);
    if view == before {
        return;
    }
    let across = text_view(app).and_then(|v| v.hadjustment()).map_or(0.0, |a| a.value());
    t.pending.replace(Some((path.clone(), across)));
    if view.is_plain() {
        t.files.borrow_mut().remove(&path);
    } else {
        t.files.borrow_mut().insert(path, view);
    }
    t.fill_bar();
    app_emit(app, APP_EVENT_PREVIEW_STALE);
}

/// Put the bar above content (the preview's text area); returns the box to
/// put in its place
pub fn preview_table_wrap(app: App, content: &gtk4::Widget) -> gtk4::Widget {
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    bar.add_css_class("notepad-bar");
    bar.set_visible(false);

    let filter = gtk4::SearchEntry::new();
    filter.set_placeholder_text(Some(&tr_text("Filter the rows")));
    filter.set_tooltip_text(Some(&tr_text("Only the rows with a cell that holds this text (Tab from the table, Esc back to it)")));
    filter.set_search_delay(FILTER_DELAY_MS);
    filter.set_hexpand(true);
    filter.set_width_chars(8);
    bar.append(&filter);

    let names = gtk4::StringList::new(&[]);
    let order = gtk4::DropDown::new(Some(names.clone()), None::<gtk4::Expression>);
    order.set_tooltip_text(Some(&tr_text("Sort by a Column (or click its header)")));
    bar.append(&order);
    let direction = icon_button(c"pan-up", Some(tr("Reverse the Order").as_c_str()));
    bar.append(&direction);

    filter.connect_search_changed(move |f| {
        if !tables_of(app).filling.get() {
            change(app, |v| v.filter = f.text().trim().to_string());
        }
    });
    let to_table = move || {
        if let Some(view) = text_view(app) {
            view.grab_focus();
        }
    };
    filter.connect_stop_search(move |_| to_table());
    filter.connect_activate(move |_| to_table());
    order.connect_selected_notify(move |o| {
        if tables_of(app).filling.get() {
            return;
        }
        let column = o.selected().checked_sub(1).filter(|_| o.selected() != gtk4::INVALID_LIST_POSITION);
        change(app, |v| v.sort = column.map(|column| TableSort { column, descending: false }));
    });
    direction.connect_clicked(move |_| {
        change(app, |v| {
            if let Some(s) = &mut v.sort {
                s.descending = !s.descending;
            }
        });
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
    tables_of(app).bar.replace(Some(Rc::new(Bar { bar, filter, order, names, direction })));
    bx.upcast()
}

/// A copy of the state of the file at path for the preview worker, None
/// when its table is shown as the file has it
pub fn preview_table_state(app: App, path: &[u8]) -> Option<TableView> {
    tables_of(app).files.borrow().get(path).cloned()
}

/// A change of the table of the file at path is being built: the view goes
/// to its first row, not back to the line it was on
pub fn preview_table_changing(app: App, path: Option<&[u8]>) -> bool {
    tables_of(app).pending.borrow().as_ref().is_some_and(|(p, _)| Some(p.as_slice()) == path)
}

/// The preview now shows doc, the preview of the file at path (None:
/// something without a table that sorts)
pub fn preview_table_shown(app: App, doc: Option<&PreviewDoc>, path: &[u8]) {
    let t = tables_of(app);
    let columns = doc.map(|d| d.columns.clone()).unwrap_or_default();
    let shown = !columns.is_empty();
    let same = t.shown_path.borrow().as_deref() == Some(path);
    t.shown_path.replace(shown.then(|| path.to_vec()));
    t.columns.replace(columns);
    let Some(b) = t.bar() else { return };
    if !shown {
        leave_bar(app, &b);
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
    if preview_table_changing(app, Some(path)) {
        let across = t.pending.take().map_or(0.0, |(_, x)| x);
        if let Some(adj) = text_view(app).and_then(|v| v.hadjustment()) {
            adj.set_value(across);
        }
    }
}

/// Hide the bar; the focus it had goes to the preview
fn leave_bar(app: App, b: &Bar) {
    if b.bar.focus_child().is_some() {
        if let Some(view) = text_view(app) {
            view.grab_focus();
        }
    }
    b.bar.set_visible(false);
}

/// Another entry is previewed: hide the bar of the table of another file
pub fn preview_table_reset(app: App, path: Option<&[u8]>) {
    let t = tables_of(app);
    if t.shown_path.borrow().is_none() || t.shown_path.borrow().as_deref() == path {
        return;
    }
    t.shown_path.replace(None);
    t.columns.replace(Vec::new());
    t.pending.replace(None);
    if let Some(b) = t.bar() {
        leave_bar(app, &b);
    }
}

/// Click at (x, y) in the preview (widget coordinates): on the header of a
/// column, sorts by it; true when handled
pub fn preview_table_click(app: App, x: f64, y: f64) -> bool {
    let t = tables_of(app);
    if t.shown_path.borrow().is_none() {
        return false;
    }
    let Some(view) = text_view(app) else { return false };
    let (bx, by) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as c_int, y as c_int);
    let Some(iter) = view.iter_at_location(bx, by) else { return false };
    let offset = iter.offset();
    let column = t.columns.borrow().iter().position(|c| offset >= c.start && offset < c.end);
    let Some(column) = column else { return false };
    change(app, |v| v.cycle(column as u32));
    true
}

/// Tab in the preview of a table: to its filter; true when handled
pub fn preview_table_key(app: App, keyval: c_uint, state: gdk::ModifierType) -> bool {
    let tab = keyval == gdk::Key::Tab.into_glib() || keyval == gdk::Key::KP_Tab.into_glib();
    let mods = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK;
    let t = tables_of(app);
    if !tab || state.intersects(mods) || t.shown_path.borrow().is_none() {
        return false;
    }
    t.bar().is_some_and(|b| b.filter.grab_focus())
}

pub fn preview_table_free(app: App) {
    drop(app.ext.take::<PreviewTables>());
}
