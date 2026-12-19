//! The + button of the tab bars and its menu of new tabs
//! (chrome/new_tab_menu.rs).

use crate::chrome::diagnostics_tab::diagnostics_tab_show;
use crate::chrome::launcher_tab::launcher_tab_open;
use crate::core::app_types::AppData;
use crate::editor::editor::editor_open_untitled;
use crate::editor::editor_notebooks::editor_set_notebook_hook;
use crate::gettext::tr;
#[cfg(have_vte)]
use crate::terminal::terminal::terminal_add_tab;
use crate::widgets::add_button;
use gtk4 as gtk;
use gtk4::glib::{self, translate::from_glib_borrow, translate::Borrowed};
use gtk4::prelude::*;
use std::ptr::null;

// NewTabKind
const NEW_TAB_APPLICATION: usize = 0;
const NEW_TAB_EDITOR: usize = 1;
const NEW_TAB_TERMINAL: usize = 2;
const NEW_TAB_DIAGNOSTICS: usize = 3;

fn open_new_tab(app: *mut AppData, nb: &gtk::Notebook, kind: usize) {
    let nb_ptr: *mut gtk::ffi::GtkNotebook = nb.as_ptr();
    // SAFETY: app is the application (alive while its widgets are), nb a
    // live notebook held by the caller
    unsafe {
        match kind {
            NEW_TAB_APPLICATION => launcher_tab_open(app, nb_ptr),
            NEW_TAB_EDITOR => {
                // In the mode of the Preferences; the other modes are in Applications
                editor_open_untitled(app, nb_ptr, (*app).default_editor_mode);
            }
            NEW_TAB_TERMINAL => {
                #[cfg(have_vte)]
                gtk::ffi::gtk_widget_grab_focus(terminal_add_tab(app, nb_ptr.cast()));
            }
            NEW_TAB_DIAGNOSTICS => diagnostics_tab_show(app, null()),
            _ => {}
        }
    }
}

fn menu_item(b: &gtk::Box, app: *mut AppData, nb: &glib::WeakRef<gtk::Notebook>, label: &str, kind: usize,
             available: bool, missing: Option<&str>) {
    let item = gtk::Button::new();
    item.set_widget_name("tab-context-btn");
    item.set_has_frame(false);
    let text = gtk::Label::new(Some(label));
    text.set_xalign(0.0);
    item.set_child(Some(&text));
    let nb = nb.clone();
    item.connect_clicked(move |item| {
        // Held: the notebook may go while the menu is open
        let Some(nb) = nb.upgrade() else { return };
        if let Some(popover) = item.ancestor(gtk::Popover::static_type()).and_downcast::<gtk::Popover>() {
            popover.popdown();
        }
        if nb.root().is_some() {
            open_new_tab(app, &nb, kind);
        }
    });
    if !available {
        item.set_sensitive(false);
        item.set_tooltip_text(missing);
    }
    b.append(&item);
}

fn on_plus_clicked(button: &gtk::Button, app: *mut AppData, nb: &glib::WeakRef<gtk::Notebook>) {
    let has_terminal = cfg!(have_vte);
    let popover = gtk::Popover::new();
    popover.set_parent(button);
    popover.set_has_arrow(true);
    popover.set_position(gtk::PositionType::Bottom);
    let b = gtk::Box::new(gtk::Orientation::Vertical, 2);
    b.set_margin_start(4);
    b.set_margin_end(4);
    menu_item(&b, app, nb, &tr("Applications").to_string_lossy(), NEW_TAB_APPLICATION, true, None);
    menu_item(&b, app, nb, &tr("Editor").to_string_lossy(), NEW_TAB_EDITOR, true, None);
    menu_item(&b, app, nb, &tr("Terminal").to_string_lossy(), NEW_TAB_TERMINAL, has_terminal,
              Some(&tr("Needs VTE for GTK 4").to_string_lossy()));
    menu_item(&b, app, nb, &tr("Diagnostics").to_string_lossy(), NEW_TAB_DIAGNOSTICS, true, None);
    popover.set_child(Some(&b));
    popover.connect_closed(|popover| {
        // At idle: "closed" comes from inside gtk_popover_popdown(), which
        // still uses the popover after it (an item's click pops it down)
        let popover = popover.clone();
        glib::idle_add_local_once(move || {
            if popover.parent().is_some() {
                popover.unparent();
            }
        });
    });
    popover.popup();
}

/// The + button at the end of the tab bar of nb, opening its menu
pub fn attach(app: *mut AppData, nb: &gtk::Notebook) {
    if app.is_null() {
        return;
    }
    // The + of the workspace switcher
    let button = add_button::new(Some(&tr("New Tab").to_string_lossy()));
    button.set_widget_name("tab-new-btn");
    button.set_focusable(false);
    let weak = nb.downgrade();
    button.connect_clicked(move |button| on_plus_clicked(button, app, &weak));
    nb.set_action_widget(&button, gtk::PackType::End);
}

/// attach() for a raw notebook (the editor notebook hook)
///
/// # Safety
/// `app` NULL or the application, `nb` NULL or a notebook.
pub unsafe extern "C" fn new_tab_menu_attach(app: *mut AppData, nb: *mut gtk::ffi::GtkNotebook) {
    if app.is_null() || nb.is_null() {
        return;
    }
    crate::gtk_glue::adopt();
    let nb: Borrowed<gtk::Notebook> = from_glib_borrow(nb);
    attach(app, &nb);
}

/// Every editor notebook made from now on gets the + button
pub fn new_tab_menu_init() {
    // SAFETY: the hook is a function of the right type
    unsafe { editor_set_notebook_hook(Some(new_tab_menu_attach)) };
}
