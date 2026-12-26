//! The menus of a Jupyter notebook tab's cells (see ipynb_tab_private.rs):
//! the cell menu, on a right click outside the text being edited (the run,
//! clipboard, insert, move and delete commands of the cell, or of the
//! selected cells it is in), and the extra entry of the source's own text
//! menu (Split Cell, which takes the cursor)

#![forbid(unsafe_code)]

use crate::gettext::{tr, tr_static};
use crate::jupyter::ipynb_doc::split_source;
use crate::jupyter::ipynb_tab_private::*;
use gtk4::gio;
use gtk4::prelude::*;
use std::rc::{Rc, Weak};

type CellAction = fn(&IpynbTab, u32);

/// The tab of a cell's menus, held weakly: they hang on the tab's widgets.
/// Some while the tab is alive and open.
type Tab = Weak<IpynbTab>;

fn open_tab(t: &Tab) -> Option<Rc<IpynbTab>> {
    t.upgrade().filter(|t| !t.closed.get())
}

// --- The cell menu ---

impl IpynbTab {
    fn insert_above(&self, index: u32) {
        self.clear_selection();
        self.insert_cell(index, CellKind::Code);
    }

    fn insert_below(&self, index: u32) {
        self.clear_selection();
        self.insert_cell(index.wrapping_add(1), CellKind::Code);
    }

    fn move_up(&self, index: u32) {
        self.move_selected(index, -1);
    }

    fn move_down(&self, index: u32) {
        self.move_selected(index, 1);
    }
}

/// An entry: its label, then its keys in a badge, as in the editor tab menu
fn add_item(
    t: Tab,
    bx: &gtk4::Box,
    popover: &gtk4::Popover,
    index: u32,
    label: &str,
    keys: Option<&str>,
    run: CellAction,
) {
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
            run(&t, index);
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

impl IpynbTab {
    /// The cell menu of the cell at index, at x, y of widget. The popover hangs
    /// on the tab's root: the cells (and widget) are built again by most of its
    /// commands.
    fn show_cell_menu(&self, index: u32, widget: &gtk4::Widget, x: f64, y: f64) {
        let Some(root) = self.root.widget() else { return };
        let Some(at) = widget.compute_point(&root, &gtk4::graphene::Point::new(x as f32, y as f32)) else { return };
        let many = self.selected_count_at(index) > 1;
        let t = self.weak();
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

        let pick = |one: String, more: String| if many { more } else { one }.to_string();
        let item = |label: &str, keys: Option<&str>, run: CellAction| {
            add_item(t.clone(), &bx, &popover, index, label, keys, run)
        };
        item(&pick(tr("Run Cell"), tr("Run Cells")), Some("Ctrl+Enter"), IpynbTab::run_range);
        item(&tr("Run This Cell and the Ones Below"), None, IpynbTab::run_from);
        add_separator(&bx);
        item(&pick(tr("Copy Cell"), tr("Copy Cells")), Some("Ctrl+Shift+C"), IpynbTab::copy_selected);
        item(&pick(tr("Cut Cell"), tr("Cut Cells")), Some("Ctrl+Shift+X"), IpynbTab::cut_selected);
        item(&tr("Paste Cells Below"), Some("Ctrl+Shift+V"), IpynbTab::paste_cells);
        item(&pick(tr("Merge with the Next Cell"), tr("Merge Cells")), Some("Ctrl+Shift+M"), IpynbTab::merge_selected);
        add_separator(&bx);
        item(&tr("Insert Code Cell Above"), Some("Alt+Shift+Enter"), IpynbTab::insert_above);
        item(&tr("Insert Code Cell Below"), Some("Alt+Enter"), IpynbTab::insert_below);
        item(&pick(tr("Move Cell Up"), tr("Move Cells Up")), Some("Alt+Up"), IpynbTab::move_up);
        item(&pick(tr("Move Cell Down"), tr("Move Cells Down")), Some("Alt+Down"), IpynbTab::move_down);
        add_separator(&bx);
        item(&pick(tr("Delete Cell"), tr("Delete Cells")), Some("Alt+Delete"), IpynbTab::delete_selected);

        popover.set_child(Some(&bx));
        popover.connect_closed(|popover| popover.unparent());
        popover.popup();
    }

    /// A right click on widget (of the cell at index) opens the cell menu
    pub fn attach_menu(&self, index: u32, widget: &impl IsA<gtk4::Widget>) {
        let t = self.weak();
        let click = gtk4::GestureClick::new();
        click.set_button(gtk4::gdk::BUTTON_SECONDARY);
        click.connect_pressed(move |gesture, _n_press, x, y| {
            let Some(t) = open_tab(&t) else { return };
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            if let Some(widget) = gesture.widget() {
                t.show_cell_menu(index, &widget, x, y);
            }
        });
        widget.add_controller(click);
    }
}

// --- The text menu of the source ---

impl IpynbTab {
    /// Split Cell: at the cursor, or around the selection, as in JupyterLab
    fn on_split_cell(&self, index: u32, view: &gtk4::TextView) {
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
            self.set_status(tr_static("Nothing to split here"), false);
            return;
        };
        // Every part shows the same: the split ends the edit of a Markdown cell
        // (the parts inserted above are rendered, the cell kept is the last)
        let key = self.doc.borrow().cell_key(index);
        self.editing.remove(key);
        let index = self.doc.borrow_mut().split_cell(index, &parts);
        self.mark_changed();
        self.queue_rebuild(index);
    }

    /// The text menu of the source view of the cell at index gets Split Cell
    pub fn add_text_menu(&self, index: u32, view: &gtk4::TextView) {
        let t = self.weak();
        let group = gio::SimpleActionGroup::new();
        let split = gio::SimpleAction::new("split", None);
        let weak = view.downgrade();
        split.connect_activate(move |_, _| {
            if let (Some(view), Some(t)) = (weak.upgrade(), open_tab(&t)) {
                t.on_split_cell(index, &view);
            }
        });
        group.add_action(&split);
        view.insert_action_group("cell", Some(&group));
        // In a section of its own: a separator above it, under the text commands
        let section = gio::Menu::new();
        section.append(Some(&tr("Split Cell")), Some("cell.split"));
        let menu = gio::Menu::new();
        menu.append_section(None, &section);
        view.set_extra_menu(Some(&menu));
    }
}
