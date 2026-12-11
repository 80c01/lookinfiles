//! The tab menus of the editor (src/editor/editor_private.h, editor.h): the
//! menu of an editor tab (moves, mode, view toggles, splits, file and
//! compare items, Close Tab), the clicks of its label, and the menu of a
//! movable page (moves, Close Tab, an item of the page).

use crate::capi::diff_tab::{diff_tab_open_files, diff_tab_open_head, diff_tab_open_texts, diff_tab_select_for_compare,
                            diff_tab_selected_for_compare};
use crate::capi::editor::{editor_close_tab, editor_move_page_direction, editor_move_tab_direction,
                          editor_neighbor_notebook, editor_notebook_of_page, editor_preview_paused,
                          editor_set_preview_paused, editor_set_tab_mode, editor_split_tab, editor_tab_notebook,
                          editor_tab_updates_preview, editor_toggle_line_numbers, EditorPageCloseFunc};
use crate::capi::editor_modes::{editor_mode_get_wrap, editor_mode_toggle_wrap};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::path_copy::{path_copy, path_copy_has_relative};
use crate::core::vfs::vfs_is_remote;
use crate::editor::editor_defs::*;
use crate::editor::editor_modes_private::connect;
use crate::editor::editor_remote::editor_remote_get_contents;
use crate::editor::editor_swap::editor_swap_preview_side;
use crate::editor::editor_tagbar::{editor_tagbar_available, editor_tagbar_shown, editor_tagbar_toggle};
use crate::editor::editor_watch::editor_watch_reload_interactive;
use crate::gettext::{ctr_static, tr, tr_static};
use crate::git::git_state::git_state_covers;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::theme::icons::icon_image_new;
use crate::widgets::diff_gutter::diff_gutter_get_line_numbers;
use crate::widgets::minimap::{minimap_view_enabled, minimap_view_set_enabled};
use gtk4::ffi as gtk;
use gtk4::ffi::{GtkNotebook, GtkWidget};
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_double, c_int, c_void, CStr};
use std::ptr::null_mut;

/// PATH_COPY_* (path_copy.h)
const PATH_COPY_NAME: c_int = 0;
const PATH_COPY_RELATIVE: c_int = 1;
const PATH_COPY_ABSOLUTE: c_int = 2;
const G_CONNECT_SWAPPED: u32 = 2;

struct TabMenuData {
    app: *mut AppData,
    tab: *mut EditorTab,
    popover: *mut GtkWidget,
}

unsafe extern "C" fn tab_menu_data_free(p: *mut c_void) {
    drop(Box::from_raw(p as *mut TabMenuData));
}

/// The text of the buffer (hidden text too)
unsafe fn buffer_text(buffer: *mut gtk::GtkTextBuffer) -> *mut c_char {
    let (mut s, mut e) = (std::mem::zeroed(), std::mem::zeroed());
    gtk::gtk_text_buffer_get_bounds(buffer, &mut s, &mut e);
    gtk::gtk_text_buffer_get_text(buffer, &s, &e, TRUE)
}

/// format (translated) with its one %s replaced by arg
unsafe fn format1(format: &str, arg: *const c_char) -> *mut c_char {
    let f = tr(format);
    let f = f.to_bytes();
    let mut out = Vec::with_capacity(f.len() + 16);
    match f.windows(2).position(|w| w == b"%s") {
        Some(i) => {
            out.extend_from_slice(&f[..i]);
            out.extend_from_slice(CStr::from_ptr(arg).to_bytes());
            out.extend_from_slice(&f[i + 2..]);
        }
        None => out.extend_from_slice(f),
    }
    glib::g_strndup(out.as_ptr().cast(), out.len())
}

unsafe extern "C" fn on_tab_menu_action(widget: *mut GtkWidget, data: *mut c_void) {
    let action = data as isize as c_int;
    let md = gobject::g_object_get_data(widget.cast(), c"tab-menu-data".as_ptr()) as *mut TabMenuData;
    if md.is_null() || (*md).app.is_null() || (*md).tab.is_null() {
        return;
    }
    let app = (*md).app;
    let tab = (*md).tab;
    let popover = (*md).popover;
    if !popover.is_null() {
        gtk::gtk_popover_popdown(popover.cast());
    }
    match action {
        TAB_ACTION_MOVE_RIGHT => editor_move_tab_direction(app, tab, EDITOR_MOVE_RIGHT),
        TAB_ACTION_MOVE_LEFT => editor_move_tab_direction(app, tab, EDITOR_MOVE_LEFT),
        TAB_ACTION_MOVE_UP => editor_move_tab_direction(app, tab, EDITOR_MOVE_UP),
        TAB_ACTION_MOVE_DOWN => editor_move_tab_direction(app, tab, EDITOR_MOVE_DOWN),
        TAB_ACTION_SPLIT_RIGHT => editor_split_tab(app, tab, EDITOR_MOVE_RIGHT),
        TAB_ACTION_SPLIT_DOWN => editor_split_tab(app, tab, EDITOR_MOVE_DOWN),
        TAB_ACTION_LINE_NUMBERS => editor_toggle_line_numbers(app, tab),
        TAB_ACTION_WRAP => {
            editor_mode_toggle_wrap(tab);
        }
        TAB_ACTION_TAGBAR => editor_tagbar_toggle(app, tab, None),
        TAB_ACTION_MINIMAP => {
            // This tab only; Preferences → Editor sets every tab
            minimap_view_set_enabled((*tab).minimap, (minimap_view_enabled((*tab).minimap) == FALSE) as Gboolean);
        }
        TAB_ACTION_CLOSE => editor_close_tab(app, tab),
        TAB_ACTION_COPY_NAME => path_copy(app, (*tab).path, PATH_COPY_NAME),
        TAB_ACTION_COPY_RELATIVE => path_copy(app, (*tab).path, PATH_COPY_RELATIVE),
        TAB_ACTION_COPY_PATH => path_copy(app, (*tab).path, PATH_COPY_ABSOLUTE),
        TAB_ACTION_PREVIEW_UPDATES => {
            editor_set_preview_paused(app, tab, (editor_preview_paused(app, (*tab).path) == FALSE) as Gboolean);
        }
        TAB_ACTION_RELOAD => editor_watch_reload_interactive(app, tab),
        TAB_ACTION_COMPARE_SAVED => {
            if !(*tab).path.is_null() && !(*tab).buffer.is_null() {
                let mut disk: *mut c_char = null_mut();
                let mut dlen = 0usize;
                // over SFTP when remote
                if editor_remote_get_contents((*tab).path, &mut disk, &mut dlen, null_mut()) != FALSE {
                    let buf_txt = buffer_text((*tab).buffer);
                    let name = if (*tab).name.is_null() { (*tab).path } else { (*tab).name };
                    let title = format1("%s (Saved ↔ Buffer)", name);
                    let llabel = format1("%s (Saved)", name);
                    let rlabel = format1("%s (Buffer)", name);
                    diff_tab_open_texts(app, title, llabel, (*tab).path, disk, rlabel, (*tab).path, buf_txt, name);
                    for p in [rlabel, llabel, title, buf_txt, disk] {
                        glib::g_free(p.cast());
                    }
                }
            }
        }
        TAB_ACTION_COMPARE_HEAD => {
            if !(*tab).path.is_null() && !(*tab).buffer.is_null() {
                let buf_txt = if gtk::gtk_text_buffer_get_modified((*tab).buffer) != FALSE {
                    buffer_text((*tab).buffer)
                } else {
                    null_mut()
                };
                diff_tab_open_head(app, (*tab).path, buf_txt);
                glib::g_free(buf_txt.cast());
            }
        }
        TAB_ACTION_COMPARE_SELECT => {
            if !(*tab).path.is_null() {
                diff_tab_select_for_compare(app, (*tab).path);
            }
        }
        TAB_ACTION_COMPARE_WITH => {
            let sel = diff_tab_selected_for_compare(app);
            if !sel.is_null() && !(*tab).path.is_null() {
                diff_tab_open_files(app, sel, (*tab).path);
            }
        }
        TAB_ACTION_MODE_NOTEPAD => editor_set_tab_mode(app, tab, EDITOR_MODE_NOTEPAD),
        TAB_ACTION_MODE_EMACS => editor_set_tab_mode(app, tab, EDITOR_MODE_EMACS),
        TAB_ACTION_MODE_VIM => editor_set_tab_mode(app, tab, EDITOR_MODE_VIM),
        _ => {}
    }
}

/// A button of a menu: the label, and the shortcut's badge
unsafe fn menu_button(label: *const c_char, shortcut: *const c_char) -> *mut GtkWidget {
    let btn = gtk::gtk_button_new();
    gtk::gtk_widget_set_name(btn, c"tab-context-btn".as_ptr());
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    gtk::gtk_widget_set_hexpand(row, TRUE);
    let lbl = gtk::gtk_label_new(label);
    gtk::gtk_label_set_xalign(lbl.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(lbl, TRUE);
    gtk::gtk_box_append(row.cast(), lbl);
    if !shortcut.is_null() {
        let sc = gtk::gtk_label_new(shortcut);
        gtk::gtk_widget_add_css_class(sc, c"shortcut-badge".as_ptr());
        gtk::gtk_box_append(row.cast(), sc);
    }
    gtk::gtk_button_set_child(btn.cast(), row);
    btn
}

unsafe fn tab_menu_item(bx: *mut GtkWidget, popover: *mut GtkWidget, app: *mut AppData, tab: *mut EditorTab,
                        label: *const c_char, shortcut: *const c_char, action: c_int) {
    let btn = menu_button(label, shortcut);
    let md = Box::into_raw(Box::new(TabMenuData { app, tab, popover }));
    gobject::g_object_set_data_full(btn.cast(), c"tab-menu-data".as_ptr(), md.cast(), Some(tab_menu_data_free));
    connect(btn.cast(), c"clicked", on_tab_menu_action as *const (), action as isize as *mut c_void, 0);
    gtk::gtk_box_append(bx.cast(), btn);
}

/// A mode entry of the tab menu: a leading dot marks the tab's mode (the dot
/// of the other entries is transparent so the names stay aligned)
unsafe fn tab_menu_mode_item(bx: *mut GtkWidget, popover: *mut GtkWidget, app: *mut AppData, tab: *mut EditorTab,
                             name: &CStr, current: bool, action: c_int) {
    tab_menu_item(bx, popover, app, tab, name.as_ptr(), null_mut(), action);
    let btn = gtk::gtk_widget_get_last_child(bx);
    let row = gtk::gtk_button_get_child(btn.cast());
    let dot = gtk::gtk_label_new(c"\u{25CF}".as_ptr());
    gtk::gtk_widget_set_opacity(dot, if current { 1.0 } else { 0.0 });
    gtk::gtk_box_prepend(row.cast(), dot);
    gtk::gtk_box_set_spacing(row.cast(), 6);
    if current {
        gtk::gtk_widget_add_css_class(btn, c"menu-item-current".as_ptr());
    }
}

/// A toggle entry of the tab menu: a leading checkmark marks an enabled option
/// (transparent when off so the labels stay aligned)
#[allow(clippy::too_many_arguments)]
unsafe fn tab_menu_toggle_item(bx: *mut GtkWidget, popover: *mut GtkWidget, app: *mut AppData, tab: *mut EditorTab,
                               label: *const c_char, shortcut: *const c_char, active: bool, action: c_int) {
    tab_menu_item(bx, popover, app, tab, label, shortcut, action);
    let btn = gtk::gtk_widget_get_last_child(bx);
    let row = gtk::gtk_button_get_child(btn.cast());
    let check = icon_image_new(c"object-select".as_ptr());
    gtk::gtk_widget_set_opacity(check, if active { 1.0 } else { 0.0 });
    gtk::gtk_box_prepend(row.cast(), check);
    gtk::gtk_box_set_spacing(row.cast(), 6);
    if !shortcut.is_null() {
        gtk::gtk_widget_set_margin_start(gtk::gtk_widget_get_last_child(row), 6);
    }
}

/// Whether moving a tab of cur_nb in direction dir does something: the same
/// rules as editor_move_tab_direction() and editor_move_page_direction()
unsafe fn notebook_can_move_tab(app: *mut AppData, cur_nb: *mut GtkNotebook, dir: EditorMoveDirection) -> bool {
    if cur_nb.is_null() {
        return false;
    }
    let to_preview = editor_swap_preview_side(app);
    if cur_nb.cast::<GtkWidget>() == (*app).notebook {
        return dir != to_preview;
    }
    if dir == to_preview || !editor_neighbor_notebook(app, cur_nb, dir).is_null() {
        return true;
    }
    // Otherwise the move splits the notebook, which needs another tab to stay
    gtk::gtk_notebook_get_n_pages(cur_nb) > 1
}

/// The move items of a tab menu, by direction
const TAB_MOVES: [(&str, &CStr, EditorMoveDirection, c_int); 4] = [
    ("Move Right", c"Ctrl+Alt+Right", EDITOR_MOVE_RIGHT, TAB_ACTION_MOVE_RIGHT),
    ("Move Left", c"Ctrl+Alt+Left", EDITOR_MOVE_LEFT, TAB_ACTION_MOVE_LEFT),
    ("Move Down", c"Ctrl+Alt+Down", EDITOR_MOVE_DOWN, TAB_ACTION_MOVE_DOWN),
    ("Move Up", c"Ctrl+Alt+Up", EDITOR_MOVE_UP, TAB_ACTION_MOVE_UP),
];

/// The name of a move, translated (C_("editor tab", ...))
fn move_name(i: usize) -> *const c_char {
    match i {
        0 => ctr_static("editor tab", "Move Right"),
        1 => ctr_static("editor tab", "Move Left"),
        2 => ctr_static("editor tab", "Move Down"),
        _ => ctr_static("editor tab", "Move Up"),
    }
}

unsafe fn separator(bx: *mut GtkWidget) {
    let sep = gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL);
    gtk::gtk_widget_set_margin_top(sep, 4);
    gtk::gtk_widget_set_margin_bottom(sep, 4);
    gtk::gtk_box_append(bx.cast(), sep);
}

/// A popover under target_widget, and its box
unsafe fn popover_new(target_widget: *mut GtkWidget) -> (*mut GtkWidget, *mut GtkWidget) {
    let popover = gtk::gtk_popover_new();
    // The expanding menu rows must not make the tab expand to the strip width
    gtk::gtk_widget_set_hexpand(popover, FALSE);
    gtk::gtk_widget_set_vexpand(popover, FALSE);
    gtk::gtk_widget_set_parent(popover, target_widget);
    gtk::gtk_popover_set_has_arrow(popover.cast(), TRUE);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    gtk::gtk_widget_set_margin_start(bx, 4);
    gtk::gtk_widget_set_margin_end(bx, 4);
    gtk::gtk_widget_set_margin_top(bx, 4);
    gtk::gtk_widget_set_margin_bottom(bx, 4);
    (popover, bx)
}

/// The box set in the popover, shown; unparented once closed
unsafe fn popover_show(popover: *mut GtkWidget, bx: *mut GtkWidget) {
    gtk::gtk_popover_set_child(popover.cast(), bx);
    connect(popover.cast(), c"closed", gtk::gtk_widget_unparent as *const (), popover.cast(), G_CONNECT_SWAPPED);
    gtk::gtk_popover_popup(popover.cast());
}

/// The menu of an editor tab, under target_widget
///
/// # Safety
/// `app`, `tab` and `target_widget` are NULL or what they say.
#[no_mangle]
pub unsafe extern "C" fn editor_tab_show_context_menu(app: *mut AppData, tab: *mut EditorTab,
                                                      target_widget: *mut GtkWidget) {
    if app.is_null() || tab.is_null() || target_widget.is_null() {
        return;
    }
    let (popover, bx) = popover_new(target_widget);

    // Only the moves that would do something
    let cur_nb = editor_tab_notebook(app, tab);
    let mut any_move = false;
    for (i, &(_, key, dir, action)) in TAB_MOVES.iter().enumerate() {
        if !notebook_can_move_tab(app, cur_nb, dir) {
            continue;
        }
        tab_menu_item(bx, popover, app, tab, move_name(i), key.as_ptr(), action);
        any_move = true;
    }
    if any_move {
        separator(bx);
    }

    // The only place where a tab's mode changes: the current one is marked
    let mode = (*tab).mode;
    let org = mode == EDITOR_MODE_ORGMODE;
    let mode_lbl = gtk::gtk_label_new(tr_static("Tab Mode"));
    gtk::gtk_widget_add_css_class(mode_lbl, c"dim-label".as_ptr());
    gtk::gtk_label_set_xalign(mode_lbl.cast(), 0.0);
    gtk::gtk_widget_set_margin_start(mode_lbl, 8);
    gtk::gtk_widget_set_margin_bottom(mode_lbl, 2);
    gtk::gtk_box_append(bx.cast(), mode_lbl);
    tab_menu_mode_item(bx, popover, app, tab, c"Notepad", mode == EDITOR_MODE_NOTEPAD, TAB_ACTION_MODE_NOTEPAD);
    tab_menu_mode_item(bx, popover, app, tab, if org { c"Emacs (Org-mode)" } else { c"Emacs" },
                       mode == EDITOR_MODE_EMACS || org, TAB_ACTION_MODE_EMACS);
    tab_menu_mode_item(bx, popover, app, tab, c"Vim", mode == EDITOR_MODE_VIM, TAB_ACTION_MODE_VIM);
    separator(bx);

    let vim = mode == EDITOR_MODE_VIM;
    let emacs = mode == EDITOR_MODE_EMACS || org;
    tab_menu_toggle_item(bx, popover, app, tab, tr_static("Line Numbers"), c"Ctrl+Alt+N".as_ptr(),
                         diff_gutter_get_line_numbers((*tab).view) != FALSE, TAB_ACTION_LINE_NUMBERS);
    tab_menu_toggle_item(bx, popover, app, tab, tr_static("Wrap Lines"), null_mut(), editor_mode_get_wrap(tab) != FALSE,
                         TAB_ACTION_WRAP);
    if editor_tagbar_available(tab) != FALSE {
        let key = if vim {
            c":TagbarToggle"
        } else if emacs {
            c"M-x imenu-list"
        } else {
            c"Ctrl+K Ctrl+O"
        };
        tab_menu_toggle_item(bx, popover, app, tab, tr_static("Tagbar"), key.as_ptr(), editor_tagbar_shown(tab) != FALSE,
                             TAB_ACTION_TAGBAR);
    }
    if !(*tab).minimap.is_null() {
        tab_menu_toggle_item(bx, popover, app, tab, tr_static("Minimap"), null_mut(),
                             minimap_view_enabled((*tab).minimap) != FALSE, TAB_ACTION_MINIMAP);
    }
    if editor_tab_updates_preview(tab) != FALSE {
        tab_menu_toggle_item(bx, popover, app, tab, tr_static("Update Preview"), null_mut(),
                             editor_preview_paused(app, (*tab).path) == FALSE, TAB_ACTION_PREVIEW_UPDATES);
    }

    separator(bx);
    // The keys of the tab's mode (Notepad has none for the splits)
    let split = |v: &'static CStr, e: &'static CStr| -> *const c_char {
        if vim {
            v.as_ptr()
        } else if emacs {
            e.as_ptr()
        } else {
            null_mut()
        }
    };
    tab_menu_item(bx, popover, app, tab, tr_static("Split Right"), split(c"Ctrl+W v", c"C-x 3"),
                  TAB_ACTION_SPLIT_RIGHT);
    tab_menu_item(bx, popover, app, tab, tr_static("Split Down"), split(c"Ctrl+W s", c"C-x 2"), TAB_ACTION_SPLIT_DOWN);

    // The file's name and paths (not for a buffer without a file)
    let path = (*tab).path;
    if !path.is_null() && (*tab).is_buffer == FALSE {
        separator(bx);
        tab_menu_item(bx, popover, app, tab, tr_static("Reload from Disk"), split(c":e!", c"M-x revert-buffer"),
                      TAB_ACTION_RELOAD);
        if gtk::gtk_text_buffer_get_modified((*tab).buffer) != FALSE {
            tab_menu_item(bx, popover, app, tab, tr_static("Compare with Saved"), null_mut(), TAB_ACTION_COMPARE_SAVED);
        }
        // A remote machine's file: in the repository the explorer's git status read there
        if path_copy_has_relative(path) != FALSE
            || (vfs_is_remote(path) != FALSE && git_state_covers((*app).git_state.cast(), path) != FALSE)
        {
            tab_menu_item(bx, popover, app, tab, tr_static("Compare with HEAD"), null_mut(), TAB_ACTION_COMPARE_HEAD);
        }
        tab_menu_item(bx, popover, app, tab, tr_static("Select for Compare"), null_mut(), TAB_ACTION_COMPARE_SELECT);
        let sel = diff_tab_selected_for_compare(app);
        if !sel.is_null() && glib::g_strcmp0(sel, path) != 0 {
            let base = glib::g_path_get_basename(sel);
            let lbl = format1("Compare with “%s”", base);
            tab_menu_item(bx, popover, app, tab, lbl, null_mut(), TAB_ACTION_COMPARE_WITH);
            glib::g_free(lbl.cast());
            glib::g_free(base.cast());
        }
        tab_menu_item(bx, popover, app, tab, tr_static("Copy Name"), null_mut(), TAB_ACTION_COPY_NAME);
        if path_copy_has_relative(path) != FALSE {
            tab_menu_item(bx, popover, app, tab, tr_static("Copy Git Relative Path"), null_mut(),
                          TAB_ACTION_COPY_RELATIVE);
        }
        tab_menu_item(bx, popover, app, tab, tr_static("Copy Path"), null_mut(), TAB_ACTION_COPY_PATH);
    }

    separator(bx);
    tab_menu_item(bx, popover, app, tab, tr_static("Close Tab"), c"Ctrl+W".as_ptr(), TAB_ACTION_CLOSE);
    popover_show(popover, bx);
}

unsafe extern "C" fn on_tab_label_right_click(_gesture: *mut c_void, _n_press: c_int, _x: c_double, _y: c_double,
                                              user_data: *mut c_void) {
    let tab = user_data as *mut EditorTab;
    if !tab.is_null() && !(*tab).app.is_null() && !(*tab).tab_label.is_null() {
        editor_tab_show_context_menu((*tab).app, tab, (*tab).tab_label);
    }
}

unsafe extern "C" fn on_tab_label_left_click(_gesture: *mut c_void, _n_press: c_int, _x: c_double, _y: c_double,
                                             user_data: *mut c_void) {
    let tab = user_data as *mut EditorTab;
    if !tab.is_null() && !(*tab).app.is_null() {
        (*(*tab).app).last_focused_editor = tab;
        if !(*tab).view.is_null() {
            gtk::gtk_widget_grab_focus((*tab).view);
        }
    }
}

unsafe extern "C" fn on_tab_label_middle_click(gesture: *mut gtk::GtkGesture, _n_press: c_int, _x: c_double,
                                               _y: c_double, user_data: *mut c_void) {
    let tab = user_data as *mut EditorTab;
    gtk::gtk_gesture_set_state(gesture, gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    if !tab.is_null() && !(*tab).app.is_null() {
        editor_close_tab((*tab).app, tab);
    }
}

unsafe fn click(label: *mut GtkWidget, button: u32, signal: &CStr, handler: *const (), tab: *mut EditorTab) {
    let g = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(g.cast(), button);
    connect(g.cast(), signal, handler, tab.cast(), 0);
    gtk::gtk_widget_add_controller(label, g.cast());
}

/// Right click: the tab menu; left click: focus the tab; middle click: close it
///
/// # Safety
/// `tab` is an editor tab with its label.
#[no_mangle]
pub unsafe extern "C" fn editor_tab_label_connect(tab: *mut EditorTab) {
    let label = (*tab).tab_label;
    click(label, gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as u32, c"pressed", on_tab_label_right_click as *const (), tab);
    click(label, gtk4::gdk::ffi::GDK_BUTTON_PRIMARY as u32, c"pressed", on_tab_label_left_click as *const (), tab);
    click(label, gtk4::gdk::ffi::GDK_BUTTON_MIDDLE as u32, c"released", on_tab_label_middle_click as *const (), tab);
}

/// The tab menu of a movable page
struct PageMenu {
    app: *mut AppData,
    child: *mut GtkWidget,
    popover: *mut GtkWidget,
    on_close: Option<EditorPageCloseFunc>,
    on_extra: Option<EditorPageCloseFunc>,
    data: *mut c_void,
}

unsafe extern "C" fn page_menu_free(data: *mut c_void) {
    let pm = Box::from_raw(data as *mut PageMenu);
    gobject::g_object_unref(pm.child.cast());
}

unsafe extern "C" fn on_page_menu_action(button: *mut GtkWidget, data: *mut c_void) {
    let action = data as isize as c_int;
    let pm = gobject::g_object_get_data(gtk::gtk_widget_get_parent(button).cast(), c"page-menu".as_ptr()) as *mut PageMenu;
    if pm.is_null() {
        return;
    }
    let app = (*pm).app;
    let child = gobject::g_object_ref((*pm).child.cast()) as *mut GtkWidget;
    let on_close = (*pm).on_close;
    let on_extra = (*pm).on_extra;
    let close_data = (*pm).data;
    gtk::gtk_popover_popdown((*pm).popover.cast());
    match action {
        TAB_ACTION_MOVE_RIGHT => {
            editor_move_page_direction(app, child, EDITOR_MOVE_RIGHT);
        }
        TAB_ACTION_MOVE_LEFT => {
            editor_move_page_direction(app, child, EDITOR_MOVE_LEFT);
        }
        TAB_ACTION_MOVE_DOWN => {
            editor_move_page_direction(app, child, EDITOR_MOVE_DOWN);
        }
        TAB_ACTION_MOVE_UP => {
            editor_move_page_direction(app, child, EDITOR_MOVE_UP);
        }
        TAB_ACTION_CLOSE => {
            if let Some(f) = on_close {
                f(child, close_data);
            }
        }
        TAB_ACTION_PAGE_EXTRA => {
            if let Some(f) = on_extra {
                f(child, close_data);
            }
        }
        _ => {}
    }
    gobject::g_object_unref(child.cast());
}

unsafe fn page_menu_item(bx: *mut GtkWidget, label: *const c_char, shortcut: *const c_char, action: c_int) {
    let btn = menu_button(label, shortcut);
    connect(btn.cast(), c"clicked", on_page_menu_action as *const (), action as isize as *mut c_void, 0);
    gtk::gtk_box_append(bx.cast(), btn);
}

/// The menu of a movable page: Move Right / Left / Down / Up, and Close Tab
/// (on_close) when on_close is not NULL
///
/// # Safety
/// `app`, `child` and `target_widget` are NULL or what they say.
#[no_mangle]
pub unsafe extern "C" fn editor_page_show_context_menu(app: *mut AppData, child: *mut GtkWidget,
                                                       target_widget: *mut GtkWidget,
                                                       on_close: Option<EditorPageCloseFunc>, data: *mut c_void) {
    editor_page_show_context_menu_extra(app, child, target_widget, on_close, data, null_mut(), None);
}

/// The same menu with an item of the page first: extra_label, which calls
/// on_extra(child, data) once the menu is closed
///
/// # Safety
/// As editor_page_show_context_menu(); `extra_label` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn editor_page_show_context_menu_extra(app: *mut AppData, child: *mut GtkWidget,
                                                             target_widget: *mut GtkWidget,
                                                             on_close: Option<EditorPageCloseFunc>, data: *mut c_void,
                                                             extra_label: *const c_char,
                                                             on_extra: Option<EditorPageCloseFunc>) {
    if app.is_null() || child.is_null() || target_widget.is_null() {
        return;
    }
    let (popover, bx) = popover_new(target_widget);
    let pm = Box::into_raw(Box::new(PageMenu {
        app,
        child: gobject::g_object_ref(child.cast()).cast(),
        popover,
        on_close,
        on_extra,
        data,
    }));
    gobject::g_object_set_data_full(bx.cast(), c"page-menu".as_ptr(), pm.cast(), Some(page_menu_free));
    let has_extra = !extra_label.is_null() && on_extra.is_some();
    if has_extra {
        page_menu_item(bx, extra_label, null_mut(), TAB_ACTION_PAGE_EXTRA);
    }

    // Only the moves that would do something (none in the terminal panel)
    let cur_nb = editor_notebook_of_page(child);
    let movable = !cur_nb.is_null()
        && (cur_nb.cast::<GtkWidget>() == (*app).notebook
            || (!(*app).editor_box.is_null() && gtk::gtk_widget_is_ancestor(cur_nb.cast(), (*app).editor_box) != FALSE));
    let mut any_move = false;
    for (i, &(_, key, dir, action)) in TAB_MOVES.iter().enumerate() {
        if !movable {
            break;
        }
        if !notebook_can_move_tab(app, cur_nb, dir) {
            continue;
        }
        if has_extra && !any_move {
            separator(bx);
        }
        page_menu_item(bx, move_name(i), key.as_ptr(), action);
        any_move = true;
    }
    if on_close.is_some() {
        if any_move || has_extra {
            separator(bx);
        }
        page_menu_item(bx, tr_static("Close Tab"), c"Ctrl+W".as_ptr(), TAB_ACTION_CLOSE);
    }
    popover_show(popover, bx);
}
