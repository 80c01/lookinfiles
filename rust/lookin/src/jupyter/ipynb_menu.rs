//! The menus of a Jupyter notebook tab's cells (see ipynb_tab_private.rs):
//! the cell menu, on a right click outside the text being edited (the run,
//! clipboard, insert, move and delete commands of the cell, or of the
//! selected cells it is in), and the extra entry of the source's own text
//! menu (Split Cell, which takes the cursor)

use crate::gettext::{tr, tr_static_cstr};
use crate::jupyter::ipynb_doc::split_source;
use crate::jupyter::ipynb_tab_private::*;
use gtk4::gio;
use gtk4::prelude::*;
use std::ffi::c_uint;
use std::rc::{Rc, Weak};

type CellAction = unsafe fn(&IpynbTab, c_uint);

/// The tab of a cell's menus, held weakly: they hang on the tab's widgets.
/// Some while the tab is alive and open.
type Tab = Weak<IpynbTab>;

fn open_tab(t: &Tab) -> Option<Rc<IpynbTab>> {
    t.upgrade().filter(|t| t.closed.get() == 0)
}

// --- The cell menu ---

unsafe fn run_cells(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    ipynb_run_range(&*t, index);
}

unsafe fn insert_above(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    ipynb_select_clear(&*t);
    ipynb_tab_insert_cell(&*t, index, IPYNB_CELL_CODE);
}

unsafe fn insert_below(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    ipynb_select_clear(&*t);
    ipynb_tab_insert_cell(&*t, index.wrapping_add(1), IPYNB_CELL_CODE);
}

unsafe fn move_up(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    ipynb_select_move(&*t, index, -1);
}

unsafe fn move_down(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    ipynb_select_move(&*t, index, 1);
}

/// An entry: its label, then its keys in a badge, as in the editor tab menu
fn add_item(t: Tab, bx: &gtk4::Box, popover: &gtk4::Popover, index: c_uint, label: &str, keys: Option<&str>,
            run: CellAction) {
    let button = gtk4::Button::new();
    button.set_widget_name("tab-context-btn");
    button.set_has_frame(false);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    let text = gtk4::Label::new(Some(label));
    text.set_xalign(0.0);
    text.set_hexpand(true);
    row.append(&text);
    if let Some(keys) = keys {
        let badge = gtk4::Label::new(Some(keys));
        badge.add_css_class("shortcut-badge");
        row.append(&badge);
    }
    button.set_child(Some(&row));
    let popover = popover.downgrade();
    button.connect_clicked(move |_| {
        if let Some(popover) = popover.upgrade() {
            popover.popdown();
        }
        if let Some(t) = open_tab(&t) {
            // SAFETY: the tab is alive and open
            unsafe { run(&t, index) };
        }
    });
    bx.append(&button);
}

fn add_separator(bx: &gtk4::Box) {
    let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
    sep.set_margin_top(4);
    sep.set_margin_bottom(4);
    bx.append(&sep);
}

/// The cell menu of the cell at index, at x, y of widget. The popover hangs
/// on the tab's root: the cells (and widget) are built again by most of its
/// commands.
fn show_cell_menu(tab: &IpynbTab, index: c_uint, widget: &gtk4::Widget, x: f64, y: f64) {
    let Some(root) = tab.root.widget() else { return };
    let Some(at) = widget.compute_point(&root, &gtk4::graphene::Point::new(x as f32, y as f32)) else { return };
    let many = ipynb_select_count_at(tab, index) > 1;
    let t = tab.weak();
    let popover = gtk4::Popover::new();
    popover.set_parent(&root);
    popover.set_has_arrow(false);
    // Beside the pointer: a menu taller than the room above and below it
    // slides up or down to stay on the screen (above or below, it would
    // not show at all)
    popover.set_position(gtk4::PositionType::Right);
    popover.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(at.x() as i32, at.y() as i32, 1, 1)));
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    bx.set_margin_start(4);
    bx.set_margin_end(4);
    bx.set_margin_top(4);
    bx.set_margin_bottom(4);

    let pick = |one: std::ffi::CString, more: std::ffi::CString| {
        if many { more } else { one }.to_string_lossy().into_owned()
    };
    let item = |label: &str, keys: Option<&str>, run: CellAction| add_item(t.clone(), &bx, &popover, index, label, keys, run);
    item(&pick(tr("Run Cell"), tr("Run Cells")), Some("Ctrl+Enter"), run_cells);
    item(&tr("Run This Cell and the Ones Below").to_string_lossy(), None, ipynb_run_from);
    add_separator(&bx);
    item(&pick(tr("Copy Cell"), tr("Copy Cells")), Some("Ctrl+Shift+C"), ipynb_select_copy);
    item(&pick(tr("Cut Cell"), tr("Cut Cells")), Some("Ctrl+Shift+X"), ipynb_select_cut);
    item(&tr("Paste Cells Below").to_string_lossy(), Some("Ctrl+Shift+V"), ipynb_select_paste);
    item(&pick(tr("Merge with the Next Cell"), tr("Merge Cells")), Some("Ctrl+Shift+M"), ipynb_select_merge);
    add_separator(&bx);
    item(&tr("Insert Code Cell Above").to_string_lossy(), Some("Alt+Shift+Enter"), insert_above);
    item(&tr("Insert Code Cell Below").to_string_lossy(), Some("Alt+Enter"), insert_below);
    item(&pick(tr("Move Cell Up"), tr("Move Cells Up")), Some("Alt+Up"), move_up);
    item(&pick(tr("Move Cell Down"), tr("Move Cells Down")), Some("Alt+Down"), move_down);
    add_separator(&bx);
    item(&pick(tr("Delete Cell"), tr("Delete Cells")), Some("Alt+Delete"), ipynb_select_delete);

    popover.set_child(Some(&bx));
    popover.connect_closed(|popover| popover.unparent());
    popover.popup();
}

/// A right click on widget (of the cell at index) opens the cell menu
pub fn ipynb_menu_attach(t: &IpynbTab, index: c_uint, widget: &impl IsA<gtk4::Widget>) {
    let t = t.weak();
    let click = gtk4::GestureClick::new();
    click.set_button(gtk4::gdk::BUTTON_SECONDARY);
    click.connect_pressed(move |gesture, _n_press, x, y| {
        let Some(t) = open_tab(&t) else { return };
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        if let Some(widget) = gesture.widget() {
            show_cell_menu(&t, index, &widget, x, y);
        }
    });
    widget.add_controller(click);
}

// --- The text menu of the source ---

/// Split Cell: at the cursor, or around the selection, as in JupyterLab
fn on_split_cell(t: &IpynbTab, index: c_uint, view: &gtk4::TextView) {
    let buffer = view.buffer();
    let (from, to) = match buffer.selection_bounds() {
        Some((start, end)) => (start.offset(), end.offset()),
        None => {
            let at = buffer.iter_at_mark(&buffer.get_insert()).offset();
            (at, at)
        }
    };
    let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
    let Some(parts) = split_source(text.as_bytes(), from as i64, to as i64) else {
        t.set_status(&tr_static_cstr("Nothing to split here").to_string_lossy(), false);
        return;
    };
    // Every part shows the same: the split ends the edit of a Markdown cell
    // (the parts inserted above are rendered, the cell kept is the last)
    let key = t.doc.borrow().cell_key(index);
    t.editing.remove(key);
    let index = t.doc.borrow_mut().split_cell(index, &parts);
    ipynb_tab_mark_changed(t);
    // SAFETY: the tab, alive (borrowed)
    unsafe { ipynb_tab_queue_rebuild(t, index) };
}

/// The text menu of the source view of the cell at index gets Split Cell
pub fn ipynb_menu_add_text(t: &IpynbTab, index: c_uint, view: &gtk4::TextView) {
    let t = t.weak();
    let group = gio::SimpleActionGroup::new();
    let split = gio::SimpleAction::new("split", None);
    let weak = view.downgrade();
    split.connect_activate(move |_, _| {
        if let (Some(view), Some(t)) = (weak.upgrade(), open_tab(&t)) {
            on_split_cell(&t, index, &view);
        }
    });
    group.add_action(&split);
    view.insert_action_group("cell", Some(&group));
    // In a section of its own: a separator above it, under the text commands
    let section = gio::Menu::new();
    section.append(Some(&tr("Split Cell").to_string_lossy()), Some("cell.split"));
    let menu = gio::Menu::new();
    menu.append_section(None, &section);
    view.set_extra_menu(Some(&menu));
}
