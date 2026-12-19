//! The bar at the top of a Jupyter notebook tab (see ipynb_tab_private.rs):
//! run buttons, new cells and Undo on the left, cut on the right in
//! a narrow pane; the kernel menu, the headings button and the menu of the
//! rarer actions (Clear Outputs, Edit as JSON) always in sight at the right
//! end.

use crate::editor::editor::editor_open_text_file;
use crate::gettext::tr;
use crate::jupyter::ipynb_doc::ipynb_doc_clear_outputs;
use crate::jupyter::ipynb_tab_private::*;
use crate::jupyter::ipynb_tagbar::ipynb_tagbar_toggle;
use crate::theme::icons::{icon_button, icon_button_content, icon_image};
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use std::ffi::CStr;

/// The tab the bar's handlers act on: the bar lives inside the tab's root,
/// so the tab is alive whenever one of its buttons is clicked
#[derive(Clone, Copy)]
struct Tab(*mut IpynbTab);

fn on_clear_outputs(t: Tab) {
    // SAFETY: the tab is alive (Tab)
    unsafe {
        if ipynb_doc_clear_outputs((*t.0).doc.get().cast(), u32::MAX) == 0 {
            return;
        }
        ipynb_tab_mark_changed(&*t.0);
        ipynb_tab_rebuild_cells(t.0);
    }
}

fn on_edit_json(t: Tab) {
    let t = t.0;
    // SAFETY: the tab is alive (Tab)
    unsafe {
        if (*t).path.get().is_null() && !ipynb_save_as(&*t) {
            return; // a file to open first
        }
        ipynb_tab_save_now(&*t);
        editor_open_text_file((*t).app.get(), (*t).name.get(), (*t).path.get());
    }
}

/// An icon button, with a text after the icon unless None
fn bar_button(t: Tab, icon: &CStr, text: Option<&CStr>, tooltip: &CStr, cb: fn(Tab)) -> gtk4::Button {
    let b = icon_button(icon, Some(tooltip));
    if text.is_some() {
        icon_button_content(&b, icon, text);
    }
    b.connect_clicked(move |_| cb(t));
    b
}

// --- The menu of the rarer actions ---

fn add_item(menu: &gtk4::Box, t: Tab, text: &str, tooltip: &str, cb: fn(Tab)) {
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
    item.connect_clicked(move |_| cb(t));
    menu.append(&item);
}

fn more_menu_new(t: Tab) -> gtk4::MenuButton {
    let button = gtk4::MenuButton::new();
    button.set_child(Some(&icon_image(c"view-more")));
    button.set_has_frame(false);
    button.set_tooltip_text(Some(&tr("More Actions").to_string_lossy()));
    let popover = gtk4::Popover::new();
    popover.set_has_arrow(false);
    let menu = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
    add_item(&menu, t, &tr("Clear Outputs").to_string_lossy(), &tr("Clear the Outputs of Every Cell").to_string_lossy(), on_clear_outputs);
    add_item(&menu, t, &tr("Edit as JSON").to_string_lossy(), &tr("Open the File as Text in an Editor Tab").to_string_lossy(), on_edit_json);
    popover.set_child(Some(&menu));
    button.set_popover(Some(&popover));
    button
}

/// The bar at the top of the tab: run buttons, new cells, Undo (creates
/// t->undo_button), kernel menu, headings and a menu of the rarer actions
///
/// # Safety
/// `t` is a notebook tab being built; the bar goes into its root.
pub unsafe fn ipynb_bar_new(t: *mut IpynbTab) -> gtk4::Widget {
    let tab = Tab(t);
    let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    // SAFETY: a live box; the kernel button returned floating, sunk here
    let kernel_button: gtk4::Widget = from_glib_none(ipynb_run_bar(t, actions.upcast_ref::<gtk4::Widget>().to_glib_none().0));
    actions.append(&bar_button(tab, c"cell-code", None, &tr("Insert Code Cell Below (Alt+Enter)"),
                               |t| unsafe { ipynb_tab_insert_cell(t.0, (*t.0).current.get().wrapping_add(1), IPYNB_CELL_CODE) }));
    actions.append(&bar_button(tab, c"cell-markdown", None, &tr("Insert Markdown Cell Below"),
                               |t| unsafe { ipynb_tab_insert_cell(t.0, (*t.0).current.get().wrapping_add(1), IPYNB_CELL_MARKDOWN) }));
    let undo = bar_button(tab, c"edit-undo", Some(&tr("Undo")), &tr("Undo the Last Delete, Cut or Merge"),
                          |t| unsafe { ipynb_select_undo_delete(t.0) });
    undo.set_visible(false);
    actions.append(&undo);
    (*t).undo_button.set(undo.upcast_ref::<gtk4::Widget>().to_glib_none().0); // held by actions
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
    let tagbar = icon_button(c"view-list-bullet", Some(&tr("Show / Hide the Headings (Ctrl+K Ctrl+O)")));
    tagbar.connect_clicked(move |_| unsafe { ipynb_tagbar_toggle(tab.0) });
    bar.append(&tagbar);
    bar.append(&more_menu_new(tab));
    bar.upcast()
}
