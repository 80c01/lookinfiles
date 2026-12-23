//! The right-click menu of the Preview tab title (preview/preview_menu.rs):
//! Copy Name, Copy Relative Path and Copy Path of the previewed file
//! (path_copy), Copy Value Path (the value path at the cursor, when there is
//! one), Tagbar (only when the preview has headings or symbols) and Minimap
//! toggles, for the current workspace only (not saved: Preferences → Editor
//! sets every workspace).

use crate::core::app_types::App;
use crate::core::path_copy::{path_copy, path_copy_has_relative, PATH_COPY_ABSOLUTE, PATH_COPY_NAME, PATH_COPY_RELATIVE};
use crate::gettext::tr;
use crate::explorer::nav_keys::NAV_STYLE_EMACS;
use crate::preview::pdf::{pdf_preview_goto, pdf_preview_shown};
use crate::preview::preview_location::{preview_location_copy, preview_location_current};
use crate::preview::preview_state::preview_state_path;
use crate::preview::preview_tagbar::{preview_tagbar_available, preview_tagbar_shown, preview_tagbar_toggle};
use crate::theme::icons::icon_image;
use crate::widgets::minimap::{minimap_viewer_enabled, minimap_viewer_set_enabled};
use crate::widgets::panels::nav_style;
use gtk4::prelude::*;

/// What a row of the menu does
#[derive(Clone, Copy)]
enum Action {
    CopyValuePath,
    CopyName,
    CopyRelative,
    CopyPath,
    GoToPage,
    Tagbar,
    Minimap,
}

/// tr() as a Rust string
fn trs(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// Does action
fn run(app: App, action: Action) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        match action {
            Action::CopyValuePath => {
                preview_location_copy(app);
            }
            Action::CopyName => path_copy(app, preview_state_path(app), PATH_COPY_NAME),
            Action::CopyRelative => path_copy(app, preview_state_path(app), PATH_COPY_RELATIVE),
            Action::CopyPath => path_copy(app, preview_state_path(app), PATH_COPY_ABSOLUTE),
            Action::GoToPage => pdf_preview_goto(app),
            Action::Tagbar => preview_tagbar_toggle(app),
            Action::Minimap => minimap_viewer_set_enabled(app, (minimap_viewer_enabled(app) == 0).into()),
        }
    }
}

/// The menu being built: its box, popover and application
struct Menu {
    bx: gtk4::Box,
    popover: gtk4::Popover,
    app: App,
}

impl Menu {
    /// A row of the menu, as in the editor tab menu: the label, then the
    /// key; clicked, it closes the menu then does action
    fn item(&self, label: &str, shortcut: Option<&str>, action: Action) -> gtk4::Box {
        let btn = gtk4::Button::new();
        btn.set_widget_name("tab-context-btn");
        btn.set_has_frame(false);
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        row.set_hexpand(true);
        let lbl = gtk4::Label::new(Some(label));
        lbl.set_xalign(0.0);
        lbl.set_hexpand(true);
        row.append(&lbl);
        if let Some(shortcut) = shortcut {
            let sc = gtk4::Label::new(Some(shortcut));
            sc.add_css_class("shortcut-badge");
            row.append(&sc);
        }
        btn.set_child(Some(&row));
        let (app, popover) = (self.app, self.popover.downgrade());
        btn.connect_clicked(move |_| {
            if let Some(p) = popover.upgrade() {
                p.popdown();
            }
            run(app, action);
        });
        self.bx.append(&btn);
        row
    }

    /// A toggle row of the menu: a leading checkmark marks an enabled option
    /// (transparent when off so the labels stay aligned)
    fn toggle_item(&self, label: &str, shortcut: Option<&str>, active: bool, action: Action) {
        let row = self.item(label, shortcut, action);
        let check = icon_image(c"object-select");
        check.set_opacity(if active { 1.0 } else { 0.0 });
        row.prepend(&check);
        row.set_spacing(6);
        if shortcut.is_some() {
            if let Some(last) = row.last_child() {
                last.set_margin_start(6);
            }
        }
    }

    /// A line between two groups of items, when the box already has some
    fn separator(&self) {
        if self.bx.first_child().is_none() {
            return;
        }
        let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
        sep.set_margin_top(4);
        sep.set_margin_bottom(4);
        self.bx.append(&sep);
    }
}

/// Right click on the tab title: only the items that apply, toggles marked
/// when enabled
fn on_tab_right_click(app: App, gesture: &gtk4::GestureClick) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let Some(label) = gesture.widget() else { return };
        let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        bx.set_margin_start(4);
        bx.set_margin_end(4);
        bx.set_margin_top(4);
        bx.set_margin_bottom(4);
        let menu = Menu { bx, popover: gtk4::Popover::new(), app };
        let file = preview_state_path(app);
        if !file.is_null() {
            menu.item(&trs("Copy Name"), None, Action::CopyName);
            if path_copy_has_relative(file) != 0 {
                menu.item(&trs("Copy Git Relative Path"), None, Action::CopyRelative);
            }
            menu.item(&trs("Copy Path"), None, Action::CopyPath);
        }
        if !preview_location_current(app).is_null() {
            menu.item(&trs("Copy Value Path"), Some("y"), Action::CopyValuePath);
        }
        if pdf_preview_shown(app) {
            menu.separator();
            let key = if nav_style(app) == NAV_STYLE_EMACS { "M-g g" } else { "Ctrl+G" };
            menu.item(&trs("Go to Page…"), Some(key), Action::GoToPage);
        }
        let tagbar = preview_tagbar_available(app) != 0;
        let minimap = app.viewer_minimap.is_set();
        if tagbar || minimap {
            menu.separator();
        }
        if tagbar {
            menu.toggle_item(&trs("Tagbar"), Some("o"), preview_tagbar_shown(app) != 0, Action::Tagbar);
        }
        if minimap {
            menu.toggle_item(&trs("Minimap"), None, minimap_viewer_enabled(app) != 0, Action::Minimap);
        }
        if menu.bx.first_child().is_none() {
            return;
        }
        gesture.set_state(gtk4::EventSequenceState::Claimed);

        let popover = &menu.popover;
        // The expanding menu rows must not make the tab expand to the strip width
        popover.set_hexpand(false);
        popover.set_vexpand(false);
        popover.set_parent(&label);
        popover.set_has_arrow(true);
        popover.set_position(gtk4::PositionType::Bottom);
        popover.set_child(Some(&menu.bx));
        popover.connect_closed(|p| p.unparent());
        popover.popup();
    }
}

/// Connect the menu to the title of the Preview tab (page 0 of app->notebook)
pub fn preview_menu_attach(app: App) {
    {
        let nb: gtk4::Notebook = app.notebook.get().and_downcast().expect("the preview notebook");
        let Some(label) = nb.nth_page(Some(0)).and_then(|page| nb.tab_label(&page)) else { return };
        let click = gtk4::GestureClick::new();
        click.set_button(gtk4::gdk::BUTTON_SECONDARY);
        click.connect_pressed(move |gesture, _, _, _| {
            on_tab_right_click(app, gesture);
        });
        label.add_controller(click);
    }
}
