//! The tab menus of the editor (editor/editor.rs, editor.rs): the
//! menu of an editor tab (moves, mode, view toggles, splits, file and
//! compare items, Close Tab), the clicks of its label, and the menu of a
//! movable page (moves, Close Tab, an item of the page).

use crate::preview::diff_tab::{diff_tab_open_files, diff_tab_open_head, diff_tab_open_texts, diff_tab_select_for_compare,
                            diff_tab_selected_for_compare};
use crate::editor::editor::{editor_close, editor_preview_paused, editor_set_preview_paused, editor_set_mode, editor_split_tab, editor_tab_updates_preview, editor_toggle_line_numbers, EditorPageCloseFunc};
use crate::editor::editor_notebooks::{editor_move_page_direction, editor_move_tab_direction, nbk, neighbor_notebook, notebook_of_page, tab_notebook, wid};
use crate::editor::editor_modes::{editor_mode_get_wrap, editor_mode_toggle_wrap};
use crate::core::app_types::{app_static, App, AppData, EditorTab, Tab};
use crate::editor::editor_defs::tab_share;
use std::rc::{Rc, Weak};
use crate::core::path_copy::{path_copy, path_copy_has_relative};
use crate::core::vfs::vfs_is_remote;
use crate::editor::editor_defs::*;
use crate::editor::editor_remote::editor_remote_get_contents;
use crate::editor::editor_swap::editor_swap_preview_side;
use crate::editor::editor_tagbar::{editor_tagbar_available, editor_tagbar_shown, editor_tagbar_toggle};
use crate::editor::editor_watch::editor_watch_reload_interactive;
use crate::gettext::{ctr_static_cstr, tr};
use crate::git::git_state::{git_state_covers, git_state_in};
use crate::glib::{cstr, cstring, Gboolean, FALSE};
use crate::gtk_glue::borrow_c;
use crate::theme::icons::icon_image;
use crate::widgets::diff_gutter::diff_gutter_get_line_numbers;
use crate::widgets::minimap::{minimap_view_enabled, minimap_view_set_enabled};
use gtk4::ffi::{GtkNotebook, GtkWidget};
use gtk4::glib::translate::FromGlibPtrNone;
use gtk4::prelude::*;
use gtk4::Widget;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

use crate::core::path_copy::{PATH_COPY_ABSOLUTE, PATH_COPY_NAME, PATH_COPY_RELATIVE};

/// The text of the buffer (hidden text too)
fn buffer_text(buffer: &gtk4::TextBuffer) -> std::ffi::CString {
    let (s, e) = buffer.bounds();
    cstring(buffer.text(&s, &e, true).as_bytes())
}

/// format (translated) with its one %s replaced by arg
fn format1(format: &str, arg: &[u8]) -> std::ffi::CString {
    let f = tr(format);
    let f = f.to_bytes();
    let mut out = Vec::with_capacity(f.len() + 16);
    match f.windows(2).position(|w| w == b"%s") {
        Some(i) => {
            out.extend_from_slice(&f[..i]);
            out.extend_from_slice(arg);
            out.extend_from_slice(&f[i + 2..]);
        }
        None => out.extend_from_slice(f),
    }
    cstring(&out)
}

/// The buffer of tab (NULL: None)
fn tab_buffer(tab: &Tab) -> Option<gtk4::TextBuffer> {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        (!tab.buffer.ptr().is_null()).then(|| gtk4::TextBuffer::from_glib_none(tab.buffer.ptr()))
    }
}

fn on_tab_menu_action(app: App, tab: &Tab, action: c_int) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        match action {
            TAB_ACTION_MOVE_RIGHT => editor_move_tab_direction(app, EditorTab::as_raw(tab), EDITOR_MOVE_RIGHT),
            TAB_ACTION_MOVE_LEFT => editor_move_tab_direction(app, EditorTab::as_raw(tab), EDITOR_MOVE_LEFT),
            TAB_ACTION_MOVE_UP => editor_move_tab_direction(app, EditorTab::as_raw(tab), EDITOR_MOVE_UP),
            TAB_ACTION_MOVE_DOWN => editor_move_tab_direction(app, EditorTab::as_raw(tab), EDITOR_MOVE_DOWN),
            TAB_ACTION_SPLIT_RIGHT => editor_split_tab(app, EditorTab::as_raw(tab), EDITOR_MOVE_RIGHT),
            TAB_ACTION_SPLIT_DOWN => editor_split_tab(app, EditorTab::as_raw(tab), EDITOR_MOVE_DOWN),
            TAB_ACTION_LINE_NUMBERS => editor_toggle_line_numbers(app, EditorTab::as_raw(tab)),
            TAB_ACTION_WRAP => {
                editor_mode_toggle_wrap(EditorTab::as_raw(tab));
            }
            TAB_ACTION_TAGBAR => editor_tagbar_toggle(app, EditorTab::as_raw(tab), None),
            TAB_ACTION_MINIMAP => {
                // This tab only; Preferences → Editor sets every tab
                minimap_view_set_enabled(tab.minimap.ptr(), (minimap_view_enabled(tab.minimap.ptr()) == FALSE) as Gboolean);
            }
            TAB_ACTION_CLOSE => editor_close(app, EditorTab::as_raw(tab)),
            TAB_ACTION_COPY_NAME => path_copy(app, tab.path.cstring().as_deref()
                .map_or(std::ptr::null(), std::ffi::CStr::as_ptr), PATH_COPY_NAME),
            TAB_ACTION_COPY_RELATIVE => path_copy(app, tab.path.cstring().as_deref()
                .map_or(std::ptr::null(), std::ffi::CStr::as_ptr), PATH_COPY_RELATIVE),
            TAB_ACTION_COPY_PATH => path_copy(app, tab.path.cstring().as_deref()
                .map_or(std::ptr::null(), std::ffi::CStr::as_ptr), PATH_COPY_ABSOLUTE),
            TAB_ACTION_PREVIEW_UPDATES => {
                editor_set_preview_paused(app, EditorTab::as_raw(tab), !editor_preview_paused(app,
                    tab_path(EditorTab::as_raw(tab)).as_deref()));
            }
            TAB_ACTION_RELOAD => editor_watch_reload_interactive(app, EditorTab::as_raw(tab)),
            TAB_ACTION_COMPARE_SAVED => {
                let (Some(path), Some(buffer)) = (tab.path.get(), tab_buffer(tab)) else { return };
        let path = path.as_slice();
                // over SFTP when remote
                if let Ok(disk) = editor_remote_get_contents(path) {
                    let disk = cstring(&disk);
                    let buf_txt = buffer_text(&buffer);
                    let name = tab.name.get();
        let name = name.as_deref().unwrap_or(path);
                    let title = format1("%s (Saved ↔ Buffer)", name);
                    let llabel = format1("%s (Saved)", name);
                    let rlabel = format1("%s (Buffer)", name);
                    let name = cstring(name);
                    let path_c = tab.path.cstring();
                    let path = path_c.as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr);
                    diff_tab_open_texts(app, title.as_ptr(), llabel.as_ptr(), path, disk.as_ptr(), rlabel.as_ptr(),
                                        path, buf_txt.as_ptr(), name.as_ptr());
                }
            }
            TAB_ACTION_COMPARE_HEAD => {
                let Some(buffer) = tab_buffer(tab).filter(|_| tab.path.is_set()) else { return };
                let buf_txt = buffer.is_modified().then(|| buffer_text(&buffer));
                diff_tab_open_head(app, tab.path.cstring().as_deref()
                    .map_or(std::ptr::null(), std::ffi::CStr::as_ptr), buf_txt.as_ref()
                        .map_or(std::ptr::null(), |t| t.as_ptr()));
            }
            TAB_ACTION_COMPARE_SELECT => {
                if tab.path.is_set() {
                    diff_tab_select_for_compare(app, tab.path.cstring().as_deref()
                        .map_or(std::ptr::null(), std::ffi::CStr::as_ptr));
                }
            }
            TAB_ACTION_COMPARE_WITH => {
                let sel = diff_tab_selected_for_compare(app);
                if !sel.is_null() && tab.path.is_set() {
                    diff_tab_open_files(app, sel, tab.path.cstring().as_deref()
                        .map_or(std::ptr::null(), std::ffi::CStr::as_ptr));
                }
            }
            TAB_ACTION_MODE_NOTEPAD => editor_set_mode(app, EditorTab::as_raw(tab), EDITOR_MODE_NOTEPAD),
            TAB_ACTION_MODE_EMACS => editor_set_mode(app, EditorTab::as_raw(tab), EDITOR_MODE_EMACS),
            TAB_ACTION_MODE_VIM => editor_set_mode(app, EditorTab::as_raw(tab), EDITOR_MODE_VIM),
            _ => {}
        }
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

/// A C string as text (NULL: None)
unsafe fn text(s: *const c_char) -> Option<String> {
    cstr(s).map(|b| String::from_utf8_lossy(b).into_owned())
}

/// The menu being built: its box, popover, application and tab
struct TabMenu {
    bx: gtk4::Box,
    popover: gtk4::Popover,
    app: *mut AppData,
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
            if let Some(tab) = tab.upgrade().filter(|_| !app.is_null()) {
                on_tab_menu_action(app_static(app), &tab, action);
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
/// rules as editor_move_tab_direction() and editor_move_page_direction()
unsafe fn notebook_can_move_tab(app: App, cur_nb: *mut GtkNotebook, dir: EditorMoveDirection) -> bool {
    if cur_nb.is_null() {
        return false;
    }
    let to_preview = editor_swap_preview_side(app);
    if cur_nb.cast::<GtkWidget>() == app.notebook.ptr() {
        return dir != to_preview;
    }
    if dir == to_preview || nbk(cur_nb).and_then(|nb| neighbor_notebook(app, &nb, dir)).is_some() {
        return true;
    }
    // Otherwise the move splits the notebook, which needs another tab to stay
    borrow_c(cur_nb.cast()).downcast_ref::<gtk4::Notebook>().is_some_and(|nb| nb.n_pages() > 1)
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

/// The box set in the popover, shown; unparented once closed
fn popover_show(popover: &gtk4::Popover, bx: &gtk4::Box) {
    popover.set_child(Some(bx));
    popover.connect_closed(|p| p.unparent());
    popover.popup();
}

/// The menu of an editor tab, under target_widget
///
/// # Safety
/// `app`, `tab` and `target_widget` are NULL or what they say.
pub unsafe fn editor_tab_show_context_menu(app: App, tab: *mut EditorTab, target_widget: *mut GtkWidget) {
    if target_widget.is_null() {
        return;
    }
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    let (popover, bx) = popover_new(&borrow_c(target_widget));
    let m = TabMenu { bx, popover, app: app.as_raw(), tab: Rc::downgrade(tab) };

    // Only the moves that would do something
    let cur_nb = tab_notebook(app, EditorTab::as_raw(tab)).map_or(null_mut(), |n| n.as_ptr());
    let mut any_move = false;
    for (i, &(_, key, dir, action)) in TAB_MOVES.iter().enumerate() {
        if !notebook_can_move_tab(app, cur_nb, dir) {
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
    m.mode_item(if org { "Emacs (Org-mode)" } else { "Emacs" }, mode == EDITOR_MODE_EMACS || org, TAB_ACTION_MODE_EMACS);
    m.mode_item("Vim", mode == EDITOR_MODE_VIM, TAB_ACTION_MODE_VIM);
    separator(&m.bx);

    let vim = mode == EDITOR_MODE_VIM;
    let emacs = mode == EDITOR_MODE_EMACS || org;
    m.toggle_item(&trs("Line Numbers"), Some("Ctrl+Alt+N"), diff_gutter_get_line_numbers(tab.view.ptr()) != FALSE,
                  TAB_ACTION_LINE_NUMBERS);
    m.toggle_item(&trs("Wrap Lines"), None, editor_mode_get_wrap(EditorTab::as_raw(tab)) != FALSE, TAB_ACTION_WRAP);
    if editor_tagbar_available(EditorTab::as_raw(tab)) != FALSE {
        let key = if vim {
            ":TagbarToggle"
        } else if emacs {
            "M-x imenu-list"
        } else {
            "Ctrl+K Ctrl+O"
        };
        m.toggle_item(&trs("Tagbar"), Some(key), editor_tagbar_shown(EditorTab::as_raw(tab)) != FALSE,
            TAB_ACTION_TAGBAR);
    }
    if !tab.minimap.ptr().is_null() {
        m.toggle_item(&trs("Minimap"), None, minimap_view_enabled(tab.minimap.ptr()) != FALSE, TAB_ACTION_MINIMAP);
    }
    if editor_tab_updates_preview(EditorTab::as_raw(tab)) != FALSE {
        m.toggle_item(&trs("Update Preview"), None, !editor_preview_paused(app,
            tab_path(EditorTab::as_raw(tab)).as_deref()),
                      TAB_ACTION_PREVIEW_UPDATES);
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
    let path_c = tab.path.cstring();
    let path = path_c.as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr);
    if let Some(path_b) = cstr(path).filter(|_| !tab.is_buffer.get()) {
        separator(&m.bx);
        m.item(&trs("Reload from Disk"), split(":e!", "M-x revert-buffer"), TAB_ACTION_RELOAD);
        if tab_buffer(tab).is_some_and(|b| b.is_modified()) {
            m.item(&trs("Compare with Saved"), None, TAB_ACTION_COMPARE_SAVED);
        }
        // A remote machine's file: in the repository the explorer's git status read there
        if path_copy_has_relative(path) != FALSE
            || (vfs_is_remote(path_b) && git_state_covers(git_state_in(&app.ext), path) != FALSE)
        {
            m.item(&trs("Compare with HEAD"), None, TAB_ACTION_COMPARE_HEAD);
        }
        m.item(&trs("Select for Compare"), None, TAB_ACTION_COMPARE_SELECT);
        if let Some(sel) = cstr(diff_tab_selected_for_compare(app)).filter(|&s| s != path_b) {
            let lbl = format1("Compare with “%s”", crate::glib::basename(sel));
            m.item(&lbl.to_string_lossy(), None, TAB_ACTION_COMPARE_WITH);
        }
        m.item(&trs("Copy Name"), None, TAB_ACTION_COPY_NAME);
        if path_copy_has_relative(path) != FALSE {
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
    if !tab.app.is_null() && !tab.tab_label.ptr().is_null() {
        // SAFETY: the application, the tab and its label
        unsafe { editor_tab_show_context_menu(app_static(tab.app), EditorTab::as_raw(tab), tab.tab_label.ptr()) };
    }
}

fn on_tab_label_left_click(_g: &gtk4::GestureClick, tab: &Tab) {
    if !tab.app.is_null() {
        app_static(tab.app).set_last_focused(EditorTab::as_raw(tab));
        if !tab.view.ptr().is_null() {
            // SAFETY: the tab's view
            unsafe { borrow_c(tab.view.ptr()) }.grab_focus();
        }
    }
}

fn on_tab_label_middle_click(g: &gtk4::GestureClick, tab: &Tab) {
    g.set_state(gtk4::EventSequenceState::Claimed);
    if !tab.app.is_null() {
        editor_close(app_static(tab.app), EditorTab::as_raw(tab));
    }
}

/// Right click: the tab menu; left click: focus the tab; middle click: close it
///
/// # Safety
/// `tab` is an editor tab with its label.
pub unsafe fn editor_tab_label_connect(tab: *mut EditorTab) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    let label = borrow_c(tab.tab_label.ptr());
    click(&label, gtk4::gdk::BUTTON_SECONDARY as i32, false, tab, on_tab_label_right_click);
    click(&label, gtk4::gdk::BUTTON_PRIMARY as i32, false, tab, on_tab_label_left_click);
    click(&label, gtk4::gdk::BUTTON_MIDDLE as i32, true, tab, on_tab_label_middle_click);
}

/// The tab menu of a movable page
#[derive(Clone)]
struct PageMenu {
    app: *mut AppData,
    child: Widget,
    popover: gtk4::glib::WeakRef<gtk4::Popover>,
    on_close: Option<EditorPageCloseFunc>,
    on_extra: Option<EditorPageCloseFunc>,
    data: *mut c_void,
}

unsafe fn on_page_menu_action(pm: &PageMenu, action: c_int) {
    let child = pm.child.clone(); // held through the action
    let c = child.as_ptr();
    if let Some(p) = pm.popover.upgrade() {
        p.popdown();
    }
    match action {
        TAB_ACTION_MOVE_RIGHT => {
            editor_move_page_direction(app_static(pm.app), c, EDITOR_MOVE_RIGHT);
        }
        TAB_ACTION_MOVE_LEFT => {
            editor_move_page_direction(app_static(pm.app), c, EDITOR_MOVE_LEFT);
        }
        TAB_ACTION_MOVE_DOWN => {
            editor_move_page_direction(app_static(pm.app), c, EDITOR_MOVE_DOWN);
        }
        TAB_ACTION_MOVE_UP => {
            editor_move_page_direction(app_static(pm.app), c, EDITOR_MOVE_UP);
        }
        TAB_ACTION_CLOSE => {
            if let Some(f) = pm.on_close {
                f(c, pm.data);
            }
        }
        TAB_ACTION_PAGE_EXTRA => {
            if let Some(f) = pm.on_extra {
                f(c, pm.data);
            }
        }
        _ => {}
    }
}

fn page_menu_item(bx: &gtk4::Box, pm: &PageMenu, label: &str, shortcut: Option<&str>, action: c_int) {
    let (btn, _) = menu_button(label, shortcut);
    let pm = pm.clone();
    // SAFETY: the page's callbacks and data, valid while its menu is shown
    btn.connect_clicked(move |_| unsafe { on_page_menu_action(&pm, action) });
    bx.append(&btn);
}

/// The menu of a movable page: Move Right / Left / Down / Up, and Close Tab
/// (on_close) when on_close is not NULL
///
/// # Safety
/// `app`, `child` and `target_widget` are NULL or what they say.
pub unsafe fn editor_page_show_context_menu(app: App, child: *mut GtkWidget, target_widget: *mut GtkWidget,
                                            on_close: Option<EditorPageCloseFunc>, data: *mut c_void) {
    editor_page_show_context_menu_extra(app, child, target_widget, on_close, data, null_mut(), None);
}

/// The same menu with an item of the page first: extra_label, which calls
/// on_extra(child, data) once the menu is closed
///
/// # Safety
/// As editor_page_show_context_menu(); `extra_label` NULL or a C string.
pub unsafe fn editor_page_show_context_menu_extra(app: App, child: *mut GtkWidget, target_widget: *mut GtkWidget,
                                                  on_close: Option<EditorPageCloseFunc>, data: *mut c_void,
                                                  extra_label: *const c_char, on_extra: Option<EditorPageCloseFunc>) {
    if child.is_null() || target_widget.is_null() {
        return;
    }
    let (popover, bx) = popover_new(&borrow_c(target_widget));
    let pm = PageMenu { app: app.as_raw(), child: borrow_c(child).clone(), popover: popover.downgrade(), on_close, on_extra, data };
    let extra = text(extra_label).filter(|_| on_extra.is_some());
    if let Some(extra) = &extra {
        page_menu_item(&bx, &pm, extra, None, TAB_ACTION_PAGE_EXTRA);
    }

    // Only the moves that would do something (none in the terminal panel)
    let cur_nb = wid(child).and_then(|c| notebook_of_page(&c)).map_or(null_mut(), |n| n.as_ptr());
    let movable = !cur_nb.is_null()
        && (cur_nb.cast::<GtkWidget>() == app.notebook.ptr()
            || (!app.editor_box.ptr().is_null() && borrow_c(cur_nb.cast()).is_ancestor(&*borrow_c(app.editor_box.ptr()))));
    let mut any_move = false;
    for (i, &(_, key, dir, action)) in TAB_MOVES.iter().enumerate() {
        if !movable {
            break;
        }
        if !notebook_can_move_tab(app, cur_nb, dir) {
            continue;
        }
        if extra.is_some() && !any_move {
            separator(&bx);
        }
        page_menu_item(&bx, &pm, &move_name(i), Some(key), action);
        any_move = true;
    }
    if on_close.is_some() {
        if any_move || extra.is_some() {
            separator(&bx);
        }
        page_menu_item(&bx, &pm, &trs("Close Tab"), Some("Ctrl+W"), TAB_ACTION_CLOSE);
    }
    popover_show(&popover, &bx);
}
