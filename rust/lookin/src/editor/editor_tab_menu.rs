//! The tab menus of the editor (editor/editor.rs, editor.rs): the
//! menu of an editor tab (moves, mode, view toggles, splits, file and
//! compare items, Close Tab), the clicks of its label, and the menu of a
//! movable page (moves, Close Tab, an item of the page).

#![forbid(unsafe_code)]

use crate::core::app_types::{App, EditorTab, Tab};
use crate::core::path_copy::{copy_path, has_relative};
use crate::core::vfs::vfs_is_remote;
use crate::editor::editor::{
    editor_close, editor_preview_paused, editor_set_mode, editor_set_preview_paused, editor_split_tab,
    editor_tab_updates_preview, editor_toggle_line_numbers,
};
use crate::editor::editor_defs::*;
use crate::editor::editor_modes::{editor_mode_get_wrap, editor_mode_toggle_wrap};
use crate::editor::editor_notebooks::{
    editor_move_tab_direction, move_page_direction, neighbor_notebook, notebook_of_page, tab_notebook,
};
use crate::editor::editor_remote::editor_remote_get_contents;
use crate::editor::editor_swap::editor_swap_preview_side;
use crate::editor::editor_tagbar::{editor_tagbar_available, editor_tagbar_shown, editor_tagbar_toggle};
use crate::editor::editor_watch::editor_watch_reload_interactive;
use crate::gettext::{ctr_static_cstr, tr};
use crate::git::git_state::git_state_in;
use crate::glib::{printf_s, FALSE};
use crate::preview::diff_tab::{
    diff_tab_open_files, diff_tab_open_head, diff_tab_open_two_texts, diff_tab_select_for_compare,
    diff_tab_selected_for_compare,
};
use crate::theme::icons::icon_image;
use crate::widgets::{diff_gutter, minimap};
use gtk4::prelude::*;
use gtk4::{Notebook, Widget};
use std::ffi::c_int;
use std::rc::{Rc, Weak};

use crate::core::path_copy::{PATH_COPY_ABSOLUTE, PATH_COPY_NAME, PATH_COPY_RELATIVE};

/// The close (or extra item) callback of a movable page's tab menu, given
/// the page
pub type EditorPageCloseFunc = Rc<dyn Fn(&Widget)>;

/// The text of the buffer (hidden text too)
fn buffer_text(buffer: &gtk4::TextBuffer) -> gtk4::glib::GString {
    let (s, e) = buffer.bounds();
    buffer.text(&s, &e, true)
}

/// format (translated) with its one %s replaced by arg
fn format1(format: &str, arg: &[u8]) -> String {
    String::from_utf8_lossy(&printf_s(&tr(format), arg)).into_owned()
}

fn on_tab_menu_action(app: App, tab: &Tab, action: c_int) {
    let path = tab_path(tab);
    let copy = |kind| copy_path(app, path.as_deref().unwrap_or_default(), kind);
    match action {
        TAB_ACTION_MOVE_RIGHT => editor_move_tab_direction(app, Some(tab), EDITOR_MOVE_RIGHT),
        TAB_ACTION_MOVE_LEFT => editor_move_tab_direction(app, Some(tab), EDITOR_MOVE_LEFT),
        TAB_ACTION_MOVE_UP => editor_move_tab_direction(app, Some(tab), EDITOR_MOVE_UP),
        TAB_ACTION_MOVE_DOWN => editor_move_tab_direction(app, Some(tab), EDITOR_MOVE_DOWN),
        TAB_ACTION_SPLIT_RIGHT => editor_split_tab(app, Some(tab), EDITOR_MOVE_RIGHT),
        TAB_ACTION_SPLIT_DOWN => editor_split_tab(app, Some(tab), EDITOR_MOVE_DOWN),
        TAB_ACTION_LINE_NUMBERS => editor_toggle_line_numbers(app, Some(tab)),
        TAB_ACTION_WRAP => {
            editor_mode_toggle_wrap(tab);
        }
        TAB_ACTION_TAGBAR => editor_tagbar_toggle(app, tab, None),
        TAB_ACTION_MINIMAP => {
            // This tab only; Preferences → Editor sets every tab
            if let Some(m) = tab_minimap(tab) {
                minimap::set_view_enabled(&m, !minimap::view_enabled(&m));
            }
        }
        TAB_ACTION_CLOSE => editor_close(app, tab),
        TAB_ACTION_COPY_NAME => copy(PATH_COPY_NAME),
        TAB_ACTION_COPY_RELATIVE => copy(PATH_COPY_RELATIVE),
        TAB_ACTION_COPY_PATH => copy(PATH_COPY_ABSOLUTE),
        TAB_ACTION_PREVIEW_UPDATES => {
            editor_set_preview_paused(app, tab, !editor_preview_paused(app, path.as_deref()));
        }
        TAB_ACTION_RELOAD => editor_watch_reload_interactive(app, tab),
        TAB_ACTION_COMPARE_SAVED => {
            let (Some(path), Some(buffer)) = (path, tab_buffer(tab)) else { return };
            // over SFTP when remote
            if let Ok(disk) = editor_remote_get_contents(&path) {
                let name = tab.name.get();
                let name = name.as_deref().unwrap_or(&path);
                diff_tab_open_two_texts(
                    app,
                    &format1("%s (Saved ↔ Buffer)", name),
                    &format1("%s (Saved)", name),
                    &disk,
                    &format1("%s (Buffer)", name),
                    buffer_text(&buffer).as_bytes(),
                    Some(&path),
                    Some(name),
                );
            }
        }
        TAB_ACTION_COMPARE_HEAD => {
            let (Some(path), Some(buffer)) = (path, tab_buffer(tab)) else { return };
            let text = buffer.is_modified().then(|| buffer_text(&buffer));
            diff_tab_open_head(app, &path, text.as_ref().map(|t| t.as_bytes()));
        }
        TAB_ACTION_COMPARE_SELECT => {
            if path.is_some() {
                diff_tab_select_for_compare(app, path.as_deref());
            }
        }
        TAB_ACTION_COMPARE_WITH => {
            if let (Some(selected), Some(path)) = (diff_tab_selected_for_compare(app), path) {
                diff_tab_open_files(app, &selected, &path);
            }
        }
        TAB_ACTION_MODE_NOTEPAD => editor_set_mode(app, tab, EDITOR_MODE_NOTEPAD),
        TAB_ACTION_MODE_EMACS => editor_set_mode(app, tab, EDITOR_MODE_EMACS),
        TAB_ACTION_MODE_VIM => editor_set_mode(app, tab, EDITOR_MODE_VIM),
        _ => {}
    }
}

/// A button of a menu: the label, and the shortcut's badge; returns its row too
fn menu_button(label: &str, shortcut: Option<&str>) -> (gtk4::Button, gtk4::Box) {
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
    (btn, row)
}

/// The menu being built: its box, popover, application and tab
struct TabMenu {
    bx: gtk4::Box,
    popover: gtk4::Popover,
    app: App,
    tab: Weak<EditorTab>,
}

impl TabMenu {
    /// An item: closes the menu, then does action
    fn item(&self, label: &str, shortcut: Option<&str>, action: c_int) -> (gtk4::Button, gtk4::Box) {
        let (btn, row) = menu_button(label, shortcut);
        let (app, tab, popover) = (self.app, self.tab.clone(), self.popover.downgrade());
        btn.connect_clicked(move |_| {
            if let Some(p) = popover.upgrade() {
                p.popdown();
            }
            if let Some(tab) = tab.upgrade() {
                on_tab_menu_action(app, &tab, action);
            }
        });
        self.bx.append(&btn);
        (btn, row)
    }

    /// A mode entry: a leading dot marks the tab's mode (the dot of the
    /// other entries is transparent so the names stay aligned)
    fn mode_item(&self, name: &str, current: bool, action: c_int) {
        let (btn, row) = self.item(name, None, action);
        let dot = gtk4::Label::new(Some("\u{25CF}"));
        dot.set_opacity(if current { 1.0 } else { 0.0 });
        row.prepend(&dot);
        row.set_spacing(6);
        if current {
            btn.add_css_class("menu-item-current");
        }
    }

    /// A toggle entry: a leading checkmark marks an enabled option
    /// (transparent when off so the labels stay aligned)
    fn toggle_item(&self, label: &str, shortcut: Option<&str>, active: bool, action: c_int) {
        let (_, row) = self.item(label, shortcut, action);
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
}

/// Whether moving a tab of cur_nb in direction dir does something: the same
/// rules as editor_move_tab_direction() and move_page_direction()
fn notebook_can_move_tab(app: App, cur_nb: &Notebook, dir: EditorMoveDirection) -> bool {
    let to_preview = editor_swap_preview_side(app);
    if is_preview(app, cur_nb) {
        return dir != to_preview;
    }
    // Otherwise the move splits the notebook, which needs another tab to stay
    dir == to_preview || neighbor_notebook(app, cur_nb, dir).is_some() || cur_nb.n_pages() > 1
}

/// Whether nb is the preview notebook
fn is_preview(app: App, nb: &Notebook) -> bool {
    app.notebook.get().as_ref() == Some(nb.upcast_ref())
}

/// The move items of a tab menu, by direction
const TAB_MOVES: [(&str, &str, EditorMoveDirection, c_int); 4] = [
    ("Move Right", "Ctrl+Alt+Right", EDITOR_MOVE_RIGHT, TAB_ACTION_MOVE_RIGHT),
    ("Move Left", "Ctrl+Alt+Left", EDITOR_MOVE_LEFT, TAB_ACTION_MOVE_LEFT),
    ("Move Down", "Ctrl+Alt+Down", EDITOR_MOVE_DOWN, TAB_ACTION_MOVE_DOWN),
    ("Move Up", "Ctrl+Alt+Up", EDITOR_MOVE_UP, TAB_ACTION_MOVE_UP),
];

/// The name of a move, translated (C_("editor tab", ...))
fn move_name(i: usize) -> String {
    let name = match i {
        0 => ctr_static_cstr("editor tab", "Move Right"),
        1 => ctr_static_cstr("editor tab", "Move Left"),
        2 => ctr_static_cstr("editor tab", "Move Down"),
        _ => ctr_static_cstr("editor tab", "Move Up"),
    };
    name.to_string_lossy().into_owned()
}

/// tr() as a Rust string
fn trs(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

fn separator(bx: &gtk4::Box) {
    let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
    sep.set_margin_top(4);
    sep.set_margin_bottom(4);
    bx.append(&sep);
}

/// The arrow, borders and shadow of a popover, and a menu's least height
const POPOVER_EDGES: i32 = 48;
const POPOVER_MIN_HEIGHT: i32 = 160;

/// A popover under target_widget, and its box
fn popover_new(target_widget: &Widget) -> (gtk4::Popover, gtk4::Box) {
    let popover = gtk4::Popover::new();
    // The expanding menu rows must not make the tab expand to the strip width
    popover.set_hexpand(false);
    popover.set_vexpand(false);
    popover.set_parent(target_widget);
    popover.set_has_arrow(true);
    popover.set_position(gtk4::PositionType::Bottom);
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    bx.set_margin_start(4);
    bx.set_margin_end(4);
    bx.set_margin_top(4);
    bx.set_margin_bottom(4);
    (popover, bx)
}

/// The height the window leaves to a popover, below or above its widget
fn popover_room(popover: &gtk4::Popover) -> Option<i32> {
    let target = popover.parent()?;
    let root = target.root()?;
    let place = target.compute_bounds(&root)?;
    let below = root.height() - (place.y() + place.height()) as i32;
    Some((below.max(place.y() as i32) - POPOVER_EDGES).max(POPOVER_MIN_HEIGHT))
}

/// The box set in the popover, shown; unparented once closed. It scrolls
/// when the window is not high enough: GTK does not show a popover at all
/// when it does not fit on the screen.
fn popover_show(popover: &gtk4::Popover, bx: &gtk4::Box) {
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_propagate_natural_height(true);
    if let Some(room) = popover_room(popover) {
        scroll.set_max_content_height(room);
    }
    scroll.set_child(Some(bx));
    popover.set_child(Some(&scroll));
    popover.connect_closed(|p| p.unparent());
    popover.popup();
}

/// The menu of an editor tab, under target_widget
pub fn editor_tab_show_context_menu(app: App, tab: &Tab, target_widget: &Widget) {
    let (popover, bx) = popover_new(target_widget);
    let m = TabMenu { bx, popover, app, tab: Rc::downgrade(tab) };

    // Only the moves that would do something
    let cur_nb = tab_notebook(app, tab);
    let mut any_move = false;
    for (i, &(_, key, dir, action)) in TAB_MOVES.iter().enumerate() {
        if !cur_nb.as_ref().is_some_and(|nb| notebook_can_move_tab(app, nb, dir)) {
            continue;
        }
        m.item(&move_name(i), Some(key), action);
        any_move = true;
    }
    if any_move {
        separator(&m.bx);
    }

    // The only place where a tab's mode changes: the current one is marked
    let mode = tab.mode.get();
    let org = mode == EDITOR_MODE_ORGMODE;
    let mode_lbl = gtk4::Label::new(Some(&trs("Tab Mode")));
    mode_lbl.add_css_class("dim-label");
    mode_lbl.set_xalign(0.0);
    mode_lbl.set_margin_start(8);
    mode_lbl.set_margin_bottom(2);
    m.bx.append(&mode_lbl);
    m.mode_item("Notepad", mode == EDITOR_MODE_NOTEPAD, TAB_ACTION_MODE_NOTEPAD);
    m.mode_item(
        if org { "Emacs (Org-mode)" } else { "Emacs" },
        mode == EDITOR_MODE_EMACS || org,
        TAB_ACTION_MODE_EMACS,
    );
    m.mode_item("Vim", mode == EDITOR_MODE_VIM, TAB_ACTION_MODE_VIM);
    separator(&m.bx);

    let vim = mode == EDITOR_MODE_VIM;
    let emacs = mode == EDITOR_MODE_EMACS || org;
    m.toggle_item(
        &trs("Line Numbers"),
        Some("Ctrl+Alt+N"),
        tab_view(tab).is_some_and(|v| diff_gutter::line_numbers(&v)),
        TAB_ACTION_LINE_NUMBERS,
    );
    m.toggle_item(&trs("Wrap Lines"), None, editor_mode_get_wrap(tab) != FALSE, TAB_ACTION_WRAP);
    if editor_tagbar_available(tab) != FALSE {
        let key = if vim {
            ":TagbarToggle"
        } else if emacs {
            "M-x imenu-list"
        } else {
            "Ctrl+K Ctrl+O"
        };
        m.toggle_item(&trs("Tagbar"), Some(key), editor_tagbar_shown(tab) != FALSE, TAB_ACTION_TAGBAR);
    }
    if let Some(map) = tab_minimap(tab) {
        m.toggle_item(&trs("Minimap"), None, minimap::view_enabled(&map), TAB_ACTION_MINIMAP);
    }
    if editor_tab_updates_preview(tab) != FALSE {
        m.toggle_item(
            &trs("Update Preview"),
            None,
            !editor_preview_paused(app, tab_path(tab).as_deref()),
            TAB_ACTION_PREVIEW_UPDATES,
        );
    }

    separator(&m.bx);
    // The keys of the tab's mode (Notepad has none for the splits)
    let split = |v: &'static str, e: &'static str| -> Option<&'static str> {
        if vim {
            Some(v)
        } else if emacs {
            Some(e)
        } else {
            None
        }
    };
    m.item(&trs("Split Right"), split("Ctrl+W v", "C-x 3"), TAB_ACTION_SPLIT_RIGHT);
    m.item(&trs("Split Down"), split("Ctrl+W s", "C-x 2"), TAB_ACTION_SPLIT_DOWN);

    // The file's name and paths (not for a buffer without a file)
    if let Some(path) = tab_path(tab).filter(|_| !tab.is_buffer.get()) {
        let in_repo = has_relative(&path);
        separator(&m.bx);
        m.item(&trs("Reload from Disk"), split(":e!", "M-x revert-buffer"), TAB_ACTION_RELOAD);
        if tab_buffer(tab).is_some_and(|b| b.is_modified()) {
            m.item(&trs("Compare with Saved"), None, TAB_ACTION_COMPARE_SAVED);
        }
        // A remote machine's file: in the repository the explorer's git status read there
        if in_repo || (vfs_is_remote(&path) && git_state_in(&app.ext).is_some_and(|g| g.covers(&path))) {
            m.item(&trs("Compare with HEAD"), None, TAB_ACTION_COMPARE_HEAD);
        }
        m.item(&trs("Select for Compare"), None, TAB_ACTION_COMPARE_SELECT);
        if let Some(sel) = diff_tab_selected_for_compare(app).filter(|s| *s != path) {
            let lbl = format1("Compare with “%s”", crate::glib::basename(&sel));
            m.item(&lbl, None, TAB_ACTION_COMPARE_WITH);
        }
        m.item(&trs("Copy Name"), None, TAB_ACTION_COPY_NAME);
        if in_repo {
            m.item(&trs("Copy Git Relative Path"), None, TAB_ACTION_COPY_RELATIVE);
        }
        m.item(&trs("Copy Path"), None, TAB_ACTION_COPY_PATH);
    }

    separator(&m.bx);
    m.item(&trs("Close Tab"), Some("Ctrl+W"), TAB_ACTION_CLOSE);
    popover_show(&m.popover, &m.bx);
}

/// A click gesture of button on label, calling handler with the tab
fn click(label: &Widget, button: i32, released: bool, tab: &Tab, handler: fn(&gtk4::GestureClick, &Tab)) {
    let g = gtk4::GestureClick::new();
    g.set_button(button as u32);
    let tab = Rc::downgrade(tab);
    let call = move |g: &gtk4::GestureClick| {
        if let Some(tab) = tab.upgrade() {
            handler(g, &tab);
        }
    };
    if released {
        g.connect_released(move |g, _, _, _| call(g));
    } else {
        g.connect_pressed(move |g, _, _, _| call(g));
    }
    label.add_controller(g);
}

fn on_tab_label_right_click(_g: &gtk4::GestureClick, tab: &Tab) {
    if let (Some(app), Some(label)) = (tab.app.get(), tab.tab_label.get()) {
        editor_tab_show_context_menu(app, tab, &label);
    }
}

fn on_tab_label_left_click(_g: &gtk4::GestureClick, tab: &Tab) {
    if let Some(app) = tab.app.get() {
        app.set_last_focused(Some(tab));
        if let Some(view) = tab.view.get() {
            view.grab_focus();
        }
    }
}

fn on_tab_label_middle_click(g: &gtk4::GestureClick, tab: &Tab) {
    g.set_state(gtk4::EventSequenceState::Claimed);
    if let Some(app) = tab.app.get() {
        editor_close(app, tab);
    }
}

/// Right click: the tab menu; left click: focus the tab; middle click: close it
pub fn editor_tab_label_connect(tab: &Tab) {
    let Some(label) = tab.tab_label.get() else { return };
    click(&label, gtk4::gdk::BUTTON_SECONDARY as i32, false, tab, on_tab_label_right_click);
    click(&label, gtk4::gdk::BUTTON_PRIMARY as i32, false, tab, on_tab_label_left_click);
    click(&label, gtk4::gdk::BUTTON_MIDDLE as i32, true, tab, on_tab_label_middle_click);
}

/// The tab menu of a movable page
#[derive(Clone)]
struct PageMenu {
    app: App,
    child: Widget,
    popover: gtk4::glib::WeakRef<gtk4::Popover>,
    on_close: Option<EditorPageCloseFunc>,
    on_extra: Option<EditorPageCloseFunc>,
}

fn on_page_menu_action(pm: &PageMenu, action: c_int) {
    let child = pm.child.clone(); // held through the action
    if let Some(p) = pm.popover.upgrade() {
        p.popdown();
    }
    let move_to = |dir| {
        move_page_direction(pm.app, &child, dir);
    };
    let call = |f: &Option<EditorPageCloseFunc>| {
        if let Some(f) = f {
            f(&child);
        }
    };
    match action {
        TAB_ACTION_MOVE_RIGHT => move_to(EDITOR_MOVE_RIGHT),
        TAB_ACTION_MOVE_LEFT => move_to(EDITOR_MOVE_LEFT),
        TAB_ACTION_MOVE_DOWN => move_to(EDITOR_MOVE_DOWN),
        TAB_ACTION_MOVE_UP => move_to(EDITOR_MOVE_UP),
        TAB_ACTION_CLOSE => call(&pm.on_close),
        TAB_ACTION_PAGE_EXTRA => call(&pm.on_extra),
        _ => {}
    }
}

fn page_menu_item(bx: &gtk4::Box, pm: &PageMenu, label: &str, shortcut: Option<&str>, action: c_int) {
    let (btn, _) = menu_button(label, shortcut);
    let pm = pm.clone();
    btn.connect_clicked(move |_| on_page_menu_action(&pm, action));
    bx.append(&btn);
}

/// The menu of a movable page: Move Right / Left / Down / Up, and Close Tab
/// (on_close, when given)
pub fn editor_page_show_context_menu(
    app: App,
    child: &Widget,
    target_widget: &Widget,
    on_close: Option<EditorPageCloseFunc>,
) {
    page_show_menu(app, child, target_widget, on_close, None);
}

/// The same menu with an item of the page first: extra_label, which calls
/// on_extra(child) once the menu is closed
pub fn editor_page_show_context_menu_extra(
    app: App,
    child: &Widget,
    target_widget: &Widget,
    on_close: Option<EditorPageCloseFunc>,
    extra_label: &str,
    on_extra: EditorPageCloseFunc,
) {
    page_show_menu(app, child, target_widget, on_close, Some((extra_label, on_extra)));
}

fn page_show_menu(
    app: App,
    child: &Widget,
    target_widget: &Widget,
    on_close: Option<EditorPageCloseFunc>,
    extra: Option<(&str, EditorPageCloseFunc)>,
) {
    let (popover, bx) = popover_new(target_widget);
    let has_close = on_close.is_some();
    let (extra, on_extra) = extra.unzip();
    let pm = PageMenu { app, child: child.clone(), popover: popover.downgrade(), on_close, on_extra };
    if let Some(extra) = extra {
        page_menu_item(&bx, &pm, extra, None, TAB_ACTION_PAGE_EXTRA);
    }

    // Only the moves that would do something (none in the terminal panel)
    let cur_nb = notebook_of_page(child)
        .filter(|nb| is_preview(app, nb) || app.editor_box.get().is_some_and(|b| nb.is_ancestor(&b)));
    let mut any_move = false;
    for (i, &(_, key, dir, action)) in TAB_MOVES.iter().enumerate() {
        if !cur_nb.as_ref().is_some_and(|nb| notebook_can_move_tab(app, nb, dir)) {
            continue;
        }
        if extra.is_some() && !any_move {
            separator(&bx);
        }
        page_menu_item(&bx, &pm, &move_name(i), Some(key), action);
        any_move = true;
    }
    if has_close {
        if any_move || extra.is_some() {
            separator(&bx);
        }
        page_menu_item(&bx, &pm, &trs("Close Tab"), Some("Ctrl+W"), TAB_ACTION_CLOSE);
    }
    popover_show(&popover, &bx);
}
