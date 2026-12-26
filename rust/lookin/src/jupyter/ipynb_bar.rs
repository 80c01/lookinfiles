//! The bar at the top of a Jupyter notebook tab (see ipynb_tab_private.rs):
//! run buttons, new cells and Undo on the left, cut on the right in
//! a narrow pane; the kernel menu, the headings button and the menu of the
//! rarer actions (Clear Outputs, Edit as JSON) always in sight at the right
//! end.

#![forbid(unsafe_code)]

use crate::editor::editor::open_text_file;
use crate::gettext::tr;
use crate::jupyter::ipynb_tab_private::*;
use crate::theme::icons::{icon_button, icon_button_content, icon_image};
use gtk4::prelude::*;
use std::rc::Weak;

/// The tab the bar's handlers act on (the bar lives inside the tab's root)
type Tab = Weak<IpynbTab>;

impl IpynbTab {
    fn on_clear_outputs(&self) {
        if !self.doc.borrow_mut().clear_outputs(u32::MAX) {
            return;
        }
        self.mark_changed();
        self.rebuild_cells();
    }

    fn on_edit_json(&self) {
        if self.path.is_none() && !self.save_as() {
            return; // a file to open first
        }
        self.save_now();
        open_text_file(self.app(), self.name.bytes().as_deref(), self.path.bytes().as_deref());
    }
}

/// The tab of a handler, while it lives
fn with_tab(t: &Tab, cb: fn(&IpynbTab)) {
    if let Some(t) = t.upgrade() {
        cb(&t);
    }
}

/// An icon button, with a text after the icon unless None
fn bar_button(t: &Tab, icon: &str, text: Option<&str>, tooltip: &str, cb: fn(&IpynbTab)) -> gtk4::Button {
    let b = icon_button(icon, Some(tooltip));
    if text.is_some() {
        icon_button_content(&b, icon, text);
    }
    let t = t.clone();
    b.connect_clicked(move |_| with_tab(&t, cb));
    b
}

// --- The menu of the rarer actions ---

fn add_item(menu: &gtk4::Box, t: &Tab, text: &str, tooltip: &str, cb: fn(&IpynbTab)) {
    let item = gtk4::Button::with_label(text);
    item.add_css_class("flat");
    item.set_tooltip_text(Some(tooltip));
    if let Some(label) = item.child().and_downcast::<gtk4::Label>() {
        label.set_xalign(0.0);
    }
    // Connected before the action: the menu closes first
    item.connect_clicked(|item| {
        if let Some(popover) = item.ancestor(gtk4::Popover::static_type()).and_downcast::<gtk4::Popover>() {
            popover.popdown();
        }
    });
    let t = t.clone();
    item.connect_clicked(move |_| with_tab(&t, cb));
    menu.append(&item);
}

fn more_menu_new(t: &Tab) -> gtk4::MenuButton {
    let button = gtk4::MenuButton::new();
    button.set_child(Some(&icon_image("view-more")));
    button.set_has_frame(false);
    button.set_tooltip_text(Some(&tr("More Actions")));
    let popover = gtk4::Popover::new();
    popover.set_has_arrow(false);
    let menu = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
    add_item(&menu, t, &tr("Clear Outputs"), &tr("Clear the Outputs of Every Cell"), IpynbTab::on_clear_outputs);
    add_item(&menu, t, &tr("Edit as JSON"), &tr("Open the File as Text in an Editor Tab"), IpynbTab::on_edit_json);
    popover.set_child(Some(&menu));
    button.set_popover(Some(&popover));
    button
}

impl IpynbTab {
    /// The bar at the top of the tab: run buttons, new cells, Undo (creates
    /// t->undo_button), kernel menu, headings and a menu of the rarer actions
    pub fn bar_new(&self) -> gtk4::Widget {
        let tab = self.weak();
        let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        let kernel_button = self.run_bar(&actions);
        actions.append(&bar_button(&tab, "cell-code", None, &tr("Insert Code Cell Below (Alt+Enter)"), |t| {
            t.insert_cell(t.current.get().wrapping_add(1), CellKind::Code)
        }));
        actions.append(&bar_button(&tab, "cell-markdown", None, &tr("Insert Markdown Cell Below"), |t| {
            t.insert_cell(t.current.get().wrapping_add(1), CellKind::Markdown)
        }));
        let undo = bar_button(
            &tab,
            "edit-undo",
            Some(&tr("Undo")),
            &tr("Undo the Last Delete, Cut or Merge"),
            IpynbTab::undo_delete,
        );
        undo.set_visible(false);
        actions.append(&undo);
        self.undo_button.put(&undo);
        // In a narrow pane only the actions are cut on the right, instead of
        // widening the tab past the pane: the kernel menu, the headings button
        // and the menu stay in sight at the right end
        let actions_clip = gtk4::ScrolledWindow::new();
        actions_clip.set_policy(gtk4::PolicyType::External, gtk4::PolicyType::Never);
        actions_clip.set_propagate_natural_height(true);
        actions_clip.set_child(Some(&actions));
        actions_clip.set_hexpand(true);
        let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        bar.add_css_class("ipynb-bar");
        bar.append(&actions_clip);
        bar.append(&kernel_button);
        let tagbar = icon_button("view-list-bullet", Some(&tr("Show / Hide the Headings (Ctrl+K Ctrl+O)")));
        let weak = tab.clone();
        tagbar.connect_clicked(move |_| with_tab(&weak, IpynbTab::toggle_tagbar));
        bar.append(&tagbar);
        bar.append(&more_menu_new(&tab));
        bar.upcast()
    }
}
