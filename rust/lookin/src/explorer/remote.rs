//! The Machines view (src/explorer/remote.h): the local machine, the folders
//! and the remote machines (remote_store) as explorer rows, their expansion
//! remembered; the machine and folder dialogs; connecting a machine (its
//! files then browsed in the explorer) and disconnecting it. The keys, the
//! activation and the right-click menu are in remote_menu.rs.
//!
//! Written on the C API of GTK, as the C was. The C used the machine or
//! folder it had before a dialog once the dialog was answered (its main
//! loop runs the interface meanwhile): here it is found again by its id.

use crate::terminal::terminal::terminal_open_remote;
use crate::core::app_events::{app_emit, APP_EVENT_CHROME_CHANGED};
use crate::core::app_types::AppData;
use crate::explorer::explorer_row::{
    explorer_row_append, explorer_row_append_container, explorer_row_child, explorer_row_find, explorer_row_is,
    explorer_row_n_children, explorer_row_set_badge, explorer_row_set_glyph, ExplorerRow,
};
use crate::explorer::explorer_tree::{explorer_tree_clear, explorer_tree_get_root, explorer_tree_set_expanded};
use crate::explorer::file_list_nav::reload_directory;
use crate::explorer::local_machine::{
    local_machine_any_expanded, local_machine_append_row, local_machine_owns_selected, local_machine_restore_expanded,
    local_machine_row_toggled, local_machine_set_expanded,
};
use crate::explorer::machine_containers::{
    machine_containers_append, machine_containers_forget, machine_containers_restore_expanded,
    machine_containers_row_toggled, machine_containers_selected_machine_row, machine_containers_set_expanded,
};
use crate::explorer::machine_disks::{
    machine_disks_any_expanded, machine_disks_append, machine_disks_forget, machine_disks_is_expanded,
    machine_disks_restore_expanded, machine_disks_row_toggled, machine_disks_selected_machine, machine_disks_set_expanded,
};
use crate::explorer::machine_wsl::{
    machine_wsl_append, machine_wsl_forget, machine_wsl_owns_selected, machine_wsl_restore_expanded,
    machine_wsl_row_toggled, machine_wsl_set_expanded,
};
use crate::explorer::remote_mounts::{remote_mounts_dir, remote_mounts_unmount};
use crate::explorer::remote_session::{
    remote_session_close, remote_session_connect, remote_session_files_open, remote_session_open_master,
};
use crate::explorer::remote_store::{
    remote_find_by_id, remote_folder_add, remote_folder_count, remote_folder_find, remote_folder_list,
    remote_folder_remove, remote_machine_add, remote_machine_clear_disk_mounts, remote_machine_delete,
    remote_machine_folder, remote_machine_list, remote_machine_set_folder, remote_reload_ssh_config, remote_save,
    RemoteFolder, RemoteMachine,
};
use crate::explorer::tree_nav::{
    explorer_set_view, reveal_row, select_first_row, tree_nav_block_selection_handler, tree_nav_selected,
    tree_nav_unblock_selection_handler,
};
use crate::gettext::{ntr, tr_static};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::notes::notebook_icons::NOTEBOOK_ICONS;
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE, PAL_SUCCESS};
use crate::widgets::dialog::{
    app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area, app_dialog_new_empty, app_dialog_present,
    app_dialog_set_default_response,
};
use crate::widgets::icon_picker::{icon_picker_get_icon, icon_picker_new};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};

type Row = *mut ExplorerRow;

pub(crate) const REMOTE_ROW: &CStr = c"remote";
pub(crate) const REMOTE_FOLDER_ROW: &CStr = c"remote_folder";
/// LOCAL_MACHINE_ROW (local_machine.h)
const LOCAL_MACHINE_ROW: &CStr = c"local_machine";
/// BOOKMARK_FOLDER_ICON_DEFAULT (notebook_icons.h)
const BOOKMARK_FOLDER_ICON_DEFAULT: &CStr = c"folder";
/// SIDEBAR_VIEW_* (app_types.h)
const SIDEBAR_VIEW_FILES: c_int = 0;
pub(crate) const SIDEBAR_VIEW_REMOTE: c_int = 3;
/// APP_RESPONSE_* (dialog.h)
const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;
const APP_RESPONSE_APPLY: c_int = -10;
/// GTK_INVALID_LIST_POSITION
const INVALID_LIST_POSITION: c_uint = c_uint::MAX;

pub(crate) unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

fn same(a: *const c_char, b: *const c_char) -> bool {
    unsafe { gffi::g_strcmp0(a, b) == 0 }
}

unsafe fn is(row: Row, type_: &CStr) -> bool {
    explorer_row_is(row, type_.as_ptr()) != FALSE
}

/// Non-NULL and not empty
unsafe fn filled(text: *const c_char) -> bool {
    !text.is_null() && *text != 0
}

/// The GList items as a Vec of their data
unsafe fn list_items<T>(mut l: *mut gffi::GList) -> Vec<*mut T> {
    let mut out = Vec::new();
    while !l.is_null() {
        out.push((*l).data.cast());
        l = (*l).next;
    }
    out
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_get_selected(app: *mut AppData) -> *mut RemoteMachine {
    let row = if app.is_null() { null_mut() } else { tree_nav_selected(app) };
    if is(row, REMOTE_ROW) {
        remote_find_by_id(app, (*row).path)
    } else {
        null_mut()
    }
}

/// Folder row selected in the remote view, NULL otherwise
pub(crate) unsafe fn remote_get_selected_folder(app: *mut AppData) -> *mut RemoteFolder {
    let row = if app.is_null() { null_mut() } else { tree_nav_selected(app) };
    if is(row, REMOTE_FOLDER_ROW) {
        remote_folder_find(app, (*row).path)
    } else {
        null_mut()
    }
}

/// Folder where a new machine goes: the selected folder, or the selected machine's
unsafe fn remote_context_folder(app: *mut AppData) -> *mut RemoteFolder {
    let folder = remote_get_selected_folder(app);
    if folder.is_null() {
        remote_machine_folder(app, remote_get_selected(app))
    } else {
        folder
    }
}

// ---- Rows ---------------------------------------------------------------

unsafe fn remote_append_machine_row(parent: Row, app: *mut AppData, rm: *mut RemoteMachine) {
    let target = if filled((*rm).user) {
        gffi::g_strdup_printf(c"%s@%s".as_ptr(), (*rm).user, (*rm).host)
    } else {
        gffi::g_strdup((*rm).host)
    };
    let status_markup = if (*rm).is_connected != FALSE {
        gffi::g_markup_printf_escaped(
            c"<span foreground=\"%s\" weight=\"bold\">\u{25cf} %s</span>  <span foreground=\"%s\">(%s:%d)</span>".as_ptr(),
            palette_color(PAL_SUCCESS as c_int),
            tr_static("Connected"),
            palette_color(PAL_FG_SUBTLE as c_int),
            target,
            (*rm).port,
        )
    } else {
        gffi::g_markup_printf_escaped(c"<span foreground=\"%s\">%s:%d</span>".as_ptr(),
                                      palette_color(PAL_FG_SUBTLE as c_int), target, (*rm).port)
    };
    // The row path holds the machine id (see remote_get_selected())
    let name = if (*rm).name.is_null() { (*rm).host } else { (*rm).name };
    let row = explorer_row_append_container(parent, REMOTE_ROW.as_ptr(), name, name, (*rm).id);
    explorer_row_set_glyph(row, if (*rm).is_connected != FALSE { c"remote-connected" } else { c"remote" }.as_ptr());
    explorer_row_set_badge(row, status_markup);
    machine_disks_append(row, app, rm);
    machine_containers_append(row, app, rm, machine_disks_is_expanded((*rm).id));
    gffi::g_free(target.cast());
    gffi::g_free(status_markup.cast());
}

/// The local machine, then the folders (their machines inside), then the
/// remote machines of the top level
///
/// # Safety
/// `root` NULL or a row, `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_append_rows(root: Row, app: *mut AppData) {
    if root.is_null() || app.is_null() {
        return;
    }
    let local = local_machine_append_row(root, app);
    machine_wsl_append(local, app);
    machine_containers_append(local, app, null_mut(), local_machine_any_expanded());
    if remote_machine_list(app).is_null() && remote_folder_list(app).is_null() {
        explorer_row_append(root, c"-".as_ptr(), c"".as_ptr(), tr_static("No remote machines yet — press a to add one"),
                            c"".as_ptr());
        return;
    }
    for folder in list_items::<RemoteFolder>(remote_folder_list(app)) {
        // The row path holds the folder id (see remote_get_selected_folder())
        let row = explorer_row_append_container(root, REMOTE_FOLDER_ROW.as_ptr(), (*folder).name, (*folder).name,
                                                (*folder).id);
        explorer_row_set_glyph(row, (*folder).icon);
        let n = remote_folder_count(app, folder);
        if n > 0 {
            let badge = gffi::g_strdup_printf(c"<span foreground=\"%s\">%u</span>".as_ptr(),
                                              palette_color(PAL_FG_FAINT as c_int), n);
            explorer_row_set_badge(row, badge);
            gffi::g_free(badge.cast());
        }
        for rm in list_items::<RemoteMachine>(remote_machine_list(app)) {
            if !rm.is_null() && remote_machine_folder(app, rm) == folder {
                remote_append_machine_row(row, app, rm);
            }
        }
        if n == 0 {
            explorer_row_append(row, c"-".as_ptr(), c"".as_ptr(), tr_static("  (empty)"), c"".as_ptr());
        }
    }
    for rm in list_items::<RemoteMachine>(remote_machine_list(app)) {
        if !rm.is_null() && remote_machine_folder(app, rm).is_null() {
            remote_append_machine_row(root, app, rm);
        }
    }
}

/// F5 / refresh button: re-read ~/.ssh/config, then redraw the list
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_rescan(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    remote_reload_ssh_config(app);
    machine_disks_forget(null());
    machine_wsl_forget();
    machine_containers_forget(null());
    remote_refresh(app);
}

struct RemoteRowKey {
    type_: *const c_char,
    path: *const c_char,
}

unsafe extern "C" fn remote_match_row(row: Row, data: *mut c_void) -> Gboolean {
    let key = &*(data as *const RemoteRowKey);
    (explorer_row_is(row, key.type_) != FALSE && same((*row).path, key.path)) as Gboolean
}

/// Rebuild the list, expand the folders left expanded and select the row of
/// the given type ("remote" or "remote_folder") and id, else the first row
pub(crate) unsafe fn remote_refresh_select(app: *mut AppData, type_: *const c_char, id: *const c_char) {
    if app.is_null() || (*app).tree.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_REMOTE {
        return;
    }
    // A pending directory scan would overwrite the remote listing
    if !(*app).dir_cancellable.is_null() {
        gtk4::gio::ffi::g_cancellable_cancel((*app).dir_cancellable);
        gobject::g_object_unref((*app).dir_cancellable.cast());
        (*app).dir_cancellable = null_mut();
    }
    (*app).dir_scan_pending = FALSE;

    tree_nav_block_selection_handler(app);
    explorer_tree_clear((*app).tree);
    let root = explorer_tree_get_root((*app).tree);
    remote_append_rows(root, app);
    let mut i = 0;
    while i < explorer_row_n_children(root) {
        let child = explorer_row_child(root, i);
        let folder = if is(child, REMOTE_FOLDER_ROW) { remote_folder_find(app, (*child).path) } else { null_mut() };
        if !folder.is_null() && (*folder).expanded != FALSE {
            explorer_tree_set_expanded((*app).tree, child, TRUE);
        }
        i += 1;
    }
    local_machine_restore_expanded(app, root);
    machine_wsl_restore_expanded(app, root);
    machine_disks_restore_expanded(app, root);
    machine_containers_restore_expanded(app, root);
    tree_nav_unblock_selection_handler(app);

    let mut row = null_mut();
    if !type_.is_null() && !id.is_null() {
        let mut key = RemoteRowKey { type_, path: id };
        row = explorer_row_find(root, remote_match_row, (&mut key as *mut RemoteRowKey).cast());
    }
    if row.is_null() || reveal_row(app, row) == FALSE {
        select_first_row(app);
    }
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_refresh(app: *mut AppData) {
    if app.is_null() || (*app).tree.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_REMOTE {
        return;
    }
    let sel = tree_nav_selected(app);
    let (type_, id) = if sel.is_null() {
        (null_mut(), null_mut())
    } else {
        (gffi::g_strdup((*sel).type_), gffi::g_strdup((*sel).path))
    };
    remote_refresh_select(app, type_, id);
    gffi::g_free(type_.cast());
    gffi::g_free(id.cast());
}

/// Expand / collapse of a folder row (remembered); FALSE for other rows
///
/// # Safety
/// `app` NULL or the application, `row` NULL or a row.
#[no_mangle]
pub unsafe extern "C" fn remote_handle_row_toggled(app: *mut AppData, row: Row, expanded: Gboolean) -> Gboolean {
    if machine_containers_row_toggled(app, row, expanded) != FALSE
        || local_machine_row_toggled(row, expanded) != FALSE
        || machine_wsl_row_toggled(row, expanded) != FALSE
        || machine_disks_row_toggled(app, row, expanded) != FALSE
    {
        return TRUE;
    }
    if app.is_null() || !is(row, REMOTE_FOLDER_ROW) {
        return FALSE;
    }
    let folder = remote_folder_find(app, (*row).path);
    if !folder.is_null() && (*folder).expanded != expanded {
        (*folder).expanded = expanded;
        remote_save(app);
    }
    TRUE
}

/// TRUE when a folder is expanded: the collapse / expand toggle collapses
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_any_expanded(app: *mut AppData) -> Gboolean {
    if local_machine_any_expanded() != FALSE || machine_disks_any_expanded() != FALSE {
        return TRUE;
    }
    list_items::<RemoteFolder>(remote_folder_list(app)).iter().any(|&f| (*f).expanded != FALSE) as Gboolean
}

/// Collapse every folder if one is expanded, else expand them all
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_toggle_collapse_expand(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let expand = remote_any_expanded(app) == FALSE;
    let e = expand as Gboolean;
    local_machine_set_expanded(e);
    machine_wsl_set_expanded(e);
    machine_containers_set_expanded(e);
    machine_disks_set_expanded(app, e);
    for f in list_items::<RemoteFolder>(remote_folder_list(app)) {
        (*f).expanded = e;
    }
    remote_save(app);

    // Keep a visible row selected when collapsing
    let rm = remote_get_selected(app);
    let parent = remote_machine_folder(app, rm);
    let disk_machine = machine_disks_selected_machine(app);
    let ctr_machine = machine_containers_selected_machine_row(app);
    if !expand && !ctr_machine.is_null() {
        let type_ = gffi::g_strdup((*ctr_machine).type_);
        let id = gffi::g_strdup((*ctr_machine).path);
        remote_refresh_select(app, type_, id);
        gffi::g_free(type_.cast());
        gffi::g_free(id.cast());
        return;
    }
    if !expand && (local_machine_owns_selected(app) != FALSE || machine_wsl_owns_selected(app) != FALSE) {
        remote_refresh_select(app, LOCAL_MACHINE_ROW.as_ptr(), c"".as_ptr());
    } else if !expand && !disk_machine.is_null() {
        let id = gffi::g_strdup(disk_machine);
        remote_refresh_select(app, REMOTE_ROW.as_ptr(), id);
        gffi::g_free(id.cast());
    } else if !expand && !parent.is_null() {
        remote_refresh_select(app, REMOTE_FOLDER_ROW.as_ptr(), (*parent).id);
    } else {
        remote_refresh(app);
    }
}

// ---- Modal dialogs ------------------------------------------------------

struct RemoteDialogHelper {
    main_loop: *mut gffi::GMainLoop,
    response: c_int,
}

unsafe extern "C" fn on_remote_dlg_response(_dlg: *mut c_void, response_id: c_int, user_data: *mut c_void) {
    let d = &mut *(user_data as *mut RemoteDialogHelper);
    d.response = response_id;
    if !d.main_loop.is_null() && gffi::g_main_loop_is_running(d.main_loop) != FALSE {
        gffi::g_main_loop_quit(d.main_loop);
    }
}

/// Present the dialog and wait for its answer (`initial` when none). The
/// helper lives on the heap and stays connected, as in the C: a response
/// after the wait finds a helper without main loop.
unsafe fn remote_run_modal(dlg: *mut gtk::GtkWidget, initial: c_int, focus: *mut gtk::GtkWidget) -> c_int {
    let d = Box::into_raw(Box::new(RemoteDialogHelper { main_loop: gffi::g_main_loop_new(null_mut(), FALSE), response: initial }));
    gobject::g_object_set_data_full(dlg.cast(), c"remote-dialog-helper".as_ptr(), d.cast(), Some(free_helper));
    connect(dlg.cast(), c"response", on_remote_dlg_response as *const (), d.cast());
    app_dialog_present(dlg.cast());
    if !focus.is_null() {
        gtk::gtk_widget_grab_focus(focus);
    }
    gffi::g_main_loop_run((*d).main_loop);
    gffi::g_main_loop_unref((*d).main_loop);
    (*d).main_loop = null_mut();
    (*d).response
}

unsafe extern "C" fn free_helper(data: gffi::gpointer) {
    drop(Box::from_raw(data.cast::<RemoteDialogHelper>()));
}

/// app_dialog_new(): the title and the buttons (label, response)
unsafe fn dialog_new(app: *mut AppData, title: *const c_char, buttons: &[(*const c_char, c_int)]) -> *mut gtk::GtkWidget {
    let dlg = app_dialog_new_empty(title, (*app).window);
    for &(label, response) in buttons {
        app_dialog_add_button(dlg.cast(), label, response);
    }
    dlg
}

unsafe fn remote_dialog_body(dlg: *mut gtk::GtkWidget) -> *mut gtk::GtkWidget {
    let content = app_dialog_get_content_area(dlg.cast());
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 10);
    gtk::gtk_widget_set_margin_top(bx, 14);
    gtk::gtk_widget_set_margin_bottom(bx, 14);
    gtk::gtk_widget_set_margin_start(bx, 16);
    gtk::gtk_widget_set_margin_end(bx, 16);
    gtk::gtk_box_append(content.cast(), bx);
    bx
}

unsafe fn field_label(text: *const c_char) -> *mut gtk::GtkWidget {
    let lbl = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(lbl.cast(), 0.0);
    gtk::gtk_widget_add_css_class(lbl, c"field-label".as_ptr());
    lbl
}

unsafe fn create_labeled_entry(bx: *mut gtk::GtkWidget, label_text: *const c_char, initial_value: *const c_char,
                               placeholder: *const c_char) -> *mut gtk::GtkWidget {
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 4);
    let lbl = field_label(label_text);
    let entry = gtk::gtk_entry_new();
    if !initial_value.is_null() {
        gtk::gtk_editable_set_text(entry.cast(), initial_value);
    }
    if !placeholder.is_null() {
        gtk::gtk_entry_set_placeholder_text(entry.cast(), placeholder);
    }
    gtk::gtk_box_append(row.cast(), lbl);
    gtk::gtk_box_append(row.cast(), entry);
    gtk::gtk_box_append(bx.cast(), row);
    entry
}

/// "Folder" drop-down of the machine dialogs: the top level, then every folder
unsafe fn create_folder_dropdown(bx: *mut gtk::GtkWidget, app: *mut AppData, current: *mut RemoteFolder)
                                 -> *mut gtk::GtkWidget {
    let mut labels: Vec<*const c_char> = vec![tr_static("Remote machines (top level)")];
    let mut selected = 0;
    for folder in list_items::<RemoteFolder>(remote_folder_list(app)) {
        if folder == current {
            selected = labels.len() as c_uint;
        }
        labels.push((*folder).name);
    }
    labels.push(null());
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 4);
    let lbl = field_label(tr_static("Folder:"));
    let dd = gtk::gtk_drop_down_new_from_strings(labels.as_ptr());
    gtk::gtk_drop_down_set_selected(dd.cast(), selected);
    gtk::gtk_box_append(row.cast(), lbl);
    gtk::gtk_box_append(row.cast(), dd);
    gtk::gtk_box_append(bx.cast(), row);
    dd
}

unsafe fn folder_from_dropdown(app: *mut AppData, dd: *mut gtk::GtkWidget) -> *mut RemoteFolder {
    let idx = gtk::gtk_drop_down_get_selected(dd.cast());
    if idx == 0 || idx == INVALID_LIST_POSITION {
        return null_mut();
    }
    gffi::g_list_nth_data(remote_folder_list(app), idx - 1).cast()
}

/// The six entries of the machine dialogs
struct MachineEntries {
    name: *mut gtk::GtkWidget,
    host: *mut gtk::GtkWidget,
    user: *mut gtk::GtkWidget,
    port: *mut gtk::GtkWidget,
    path: *mut gtk::GtkWidget,
    key: *mut gtk::GtkWidget,
}

unsafe fn text(entry: *mut gtk::GtkWidget) -> *const c_char {
    gtk::gtk_editable_get_text(entry.cast())
}

/// The fields of rm from the entries (host not empty)
unsafe fn fill_machine(rm: *mut RemoteMachine, e: &MachineEntries) {
    let (host, name, user, port, path, key) = (text(e.host), text(e.name), text(e.user), text(e.port), text(e.path), text(e.key));
    (*rm).name = gffi::g_strdup(if filled(name) { name } else { host });
    (*rm).host = gffi::g_strdup(host);
    (*rm).user = gffi::g_strdup(if filled(user) { user } else { c"".as_ptr() });
    let p = if port.is_null() { 0 } else { libc::atoi(port) };
    (*rm).port = if p > 0 { p } else { 22 };
    (*rm).remote_path = gffi::g_strdup(if filled(path) { path } else { c"~".as_ptr() });
    (*rm).identity_file = gffi::g_strdup(if filled(key) { key } else { c"".as_ptr() });
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_add_dialog(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let dlg = dialog_new(app, tr_static("Add Remote Machine (SSH)"), &[
        (tr_static("_Cancel"), APP_RESPONSE_CANCEL),
        (tr_static("_Save & Connect"), APP_RESPONSE_APPLY),
        (tr_static("_Save"), APP_RESPONSE_OK),
    ]);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    let bx = remote_dialog_body(dlg);
    let e = MachineEntries {
        name: create_labeled_entry(bx, tr_static("Friendly Name:"), tr_static("Dev Server"), tr_static("e.g. AWS Production")),
        host: create_labeled_entry(bx, tr_static("Host / IP Address *:"), c"".as_ptr(),
                                   tr_static("e.g. 192.168.1.100 or dev.example.com")),
        user: create_labeled_entry(bx, tr_static("User:"), gffi::g_get_user_name(), tr_static("e.g. ubuntu, root, dev")),
        port: create_labeled_entry(bx, tr_static("Port:"), c"22".as_ptr(), tr_static("default: 22")),
        path: create_labeled_entry(bx, tr_static("Remote Directory:"), c"~".as_ptr(), tr_static("default: ~ or /var/www")),
        key: create_labeled_entry(bx, tr_static("Identity Key Path (optional):"), c"".as_ptr(),
                                  tr_static("e.g. ~/.ssh/id_ed25519")),
    };
    let folder_dd = create_folder_dropdown(bx, app, remote_context_folder(app));

    let resp = remote_run_modal(dlg, APP_RESPONSE_CANCEL, e.host);
    if (resp == APP_RESPONSE_OK || resp == APP_RESPONSE_APPLY) && filled(text(e.host)) {
        let rm = gffi::g_malloc0(std::mem::size_of::<RemoteMachine>()).cast::<RemoteMachine>();
        (*rm).id = gffi::g_strdup_printf(c"rem_%u_%u".as_ptr(), libc::time(null_mut()) as c_uint, gffi::g_random_int());
        fill_machine(rm, &e);
        (*rm).from_ssh_config = FALSE;
        (*rm).is_connected = FALSE;
        let folder = folder_from_dropdown(app, folder_dd);
        remote_machine_set_folder(rm, folder);
        if !folder.is_null() {
            (*folder).expanded = TRUE;
        }
        remote_machine_add(app, rm);
        remote_save(app);
        remote_refresh_select(app, REMOTE_ROW.as_ptr(), (*rm).id);
        if resp == APP_RESPONSE_APPLY {
            app_dialog_destroy(dlg.cast());
            remote_connect_machine(app, rm);
            return;
        }
    }
    app_dialog_destroy(dlg.cast());
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_edit_dialog(app: *mut AppData) {
    if !remote_get_selected_folder(app).is_null() {
        remote_edit_folder_dialog(app);
        return;
    }
    let rm = remote_get_selected(app);
    if rm.is_null() {
        return;
    }
    let dlg = dialog_new(app, tr_static("Edit Remote Machine"), &[
        (tr_static("_Cancel"), APP_RESPONSE_CANCEL),
        (tr_static("_Save"), APP_RESPONSE_OK),
    ]);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    let bx = remote_dialog_body(dlg);
    let port = CString::new((*rm).port.to_string()).unwrap_or_default();
    let empty = c"".as_ptr();
    let e = MachineEntries {
        name: create_labeled_entry(bx, tr_static("Friendly Name:"), (*rm).name, empty),
        host: create_labeled_entry(bx, tr_static("Host / IP Address *:"), (*rm).host, empty),
        user: create_labeled_entry(bx, tr_static("User:"), (*rm).user, empty),
        port: create_labeled_entry(bx, tr_static("Port:"), port.as_ptr(), empty),
        path: create_labeled_entry(bx, tr_static("Remote Directory:"), (*rm).remote_path, empty),
        key: create_labeled_entry(bx, tr_static("Identity Key Path (optional):"), (*rm).identity_file, empty),
    };
    let folder_dd = create_folder_dropdown(bx, app, remote_machine_folder(app, rm));
    let id = gffi::g_strdup((*rm).id);

    let resp = remote_run_modal(dlg, APP_RESPONSE_CANCEL, e.name);
    let rm = remote_find_by_id(app, id); // the interface ran meanwhile: rm may be gone
    gffi::g_free(id.cast());
    if resp == APP_RESPONSE_OK && !rm.is_null() && filled(text(e.host)) {
        for field in [(*rm).name, (*rm).host, (*rm).user, (*rm).remote_path, (*rm).identity_file] {
            gffi::g_free(field.cast());
        }
        fill_machine(rm, &e);
        (*rm).from_ssh_config = FALSE; // the user explicitly saved this machine
        let folder = folder_from_dropdown(app, folder_dd);
        remote_machine_set_folder(rm, folder);
        if !folder.is_null() {
            (*folder).expanded = TRUE;
        }
        remote_save(app);
        remote_refresh_select(app, REMOTE_ROW.as_ptr(), (*rm).id);
    }
    app_dialog_destroy(dlg.cast());
}

/// A confirmation with Cancel (the default) and Delete; TRUE on Delete
unsafe fn remote_confirm_delete(app: *mut AppData, title: *const c_char, msg: *const c_char) -> bool {
    let dlg = dialog_new(app, title, &[(tr_static("_Cancel"), APP_RESPONSE_CANCEL), (tr_static("_Delete"), APP_RESPONSE_OK)]);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_CANCEL);
    let bx = remote_dialog_body(dlg);
    let lbl = gtk::gtk_label_new(msg);
    gtk::gtk_label_set_wrap(lbl.cast(), TRUE);
    gtk::gtk_label_set_xalign(lbl.cast(), 0.0);
    gtk::gtk_box_append(bx.cast(), lbl);
    let resp = remote_run_modal(dlg, APP_RESPONSE_CANCEL, null_mut());
    app_dialog_destroy(dlg.cast());
    resp == APP_RESPONSE_OK
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_delete_selected(app: *mut AppData) {
    if !remote_get_selected_folder(app).is_null() {
        remote_delete_folder_selected(app);
        return;
    }
    let rm = remote_get_selected(app);
    if rm.is_null() {
        return;
    }
    let msg = gffi::g_strdup_printf(tr_static("Are you sure you want to remove remote machine '%s' (%s)?"),
                                    if (*rm).name.is_null() { (*rm).host } else { (*rm).name }, (*rm).host);
    let id = gffi::g_strdup((*rm).id);
    let ok = remote_confirm_delete(app, tr_static("Remove Remote Machine"), msg);
    gffi::g_free(msg.cast());
    let rm = remote_find_by_id(app, id); // the interface ran meanwhile: rm may be gone
    gffi::g_free(id.cast());
    if ok && !rm.is_null() {
        if (*rm).is_connected != FALSE {
            remote_disconnect_machine(app, rm);
        }
        remote_machine_delete(app, rm);
        remote_save(app);
        remote_refresh(app);
    }
}

/// Name and icon of a folder; Some((name, icon)) on OK with a name
unsafe fn remote_folder_dialog(app: *mut AppData, title: *const c_char, ok_label: *const c_char, init_name: *const c_char,
                               init_icon: *const c_char) -> Option<(*mut c_char, *const c_char)> {
    let dlg = dialog_new(app, title, &[(tr_static("_Cancel"), APP_RESPONSE_CANCEL), (ok_label, APP_RESPONSE_OK)]);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    let bx = remote_dialog_body(dlg);
    let name_ent = create_labeled_entry(bx, tr_static("Name:"), init_name, tr_static("e.g. Production"));
    gtk::gtk_entry_set_activates_default(name_ent.cast(), TRUE);
    gtk::gtk_box_append(bx.cast(), field_label(tr_static("Icon:")));
    let picker = icon_picker_new(NOTEBOOK_ICONS.as_ptr().cast(), init_icon, None, null_mut());
    gtk::gtk_box_append(bx.cast(), picker);

    let resp = remote_run_modal(dlg, APP_RESPONSE_CANCEL, name_ent);
    let mut out = None;
    if resp == APP_RESPONSE_OK {
        let name = gffi::g_strchomp(gffi::g_strchug(gffi::g_strdup(text(name_ent)))); // g_strstrip()
        if *name != 0 {
            let icon = icon_picker_get_icon(picker);
            out = Some((name, if icon.is_null() { init_icon } else { icon }));
        } else {
            gffi::g_free(name.cast());
        }
    }
    app_dialog_destroy(dlg.cast());
    out
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_new_folder_dialog(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    if let Some((name, icon)) = remote_folder_dialog(app, tr_static("New Remote Folder"), tr_static("_Create"), null(),
                                                     BOOKMARK_FOLDER_ICON_DEFAULT.as_ptr())
    {
        let folder = remote_folder_add(app, name, icon);
        remote_save(app);
        remote_refresh_select(app, REMOTE_FOLDER_ROW.as_ptr(), (*folder).id);
        gffi::g_free(name.cast());
    }
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_edit_folder_dialog(app: *mut AppData) {
    let folder = remote_get_selected_folder(app);
    if folder.is_null() {
        return;
    }
    let id = gffi::g_strdup((*folder).id);
    let answer = remote_folder_dialog(app, tr_static("Edit Remote Folder"), tr_static("_Save"), (*folder).name, (*folder).icon);
    let folder = remote_folder_find(app, id); // the interface ran meanwhile: it may be gone
    gffi::g_free(id.cast());
    if let Some((name, icon)) = answer {
        if folder.is_null() {
            gffi::g_free(name.cast());
            return;
        }
        gffi::g_free((*folder).name.cast());
        (*folder).name = name;
        (*folder).icon = icon;
        remote_save(app);
        remote_refresh_select(app, REMOTE_FOLDER_ROW.as_ptr(), (*folder).id);
    }
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_delete_folder_selected(app: *mut AppData) {
    let folder = remote_get_selected_folder(app);
    if folder.is_null() {
        return;
    }
    let n = remote_folder_count(app, folder);
    let msg = if n > 0 {
        let fmt = ntr("Delete the folder “%s”? Its %u machine moves to the top level.",
                      "Delete the folder “%s”? Its %u machines move to the top level.", n as u64);
        gffi::g_strdup_printf(fmt.as_ptr(), (*folder).name, n)
    } else {
        gffi::g_strdup_printf(tr_static("Delete the empty folder “%s”?"), (*folder).name)
    };
    let id = gffi::g_strdup((*folder).id);
    let ok = remote_confirm_delete(app, tr_static("Delete Remote Folder"), msg);
    gffi::g_free(msg.cast());
    let folder = remote_folder_find(app, id); // the interface ran meanwhile: it may be gone
    gffi::g_free(id.cast());
    if ok && !folder.is_null() {
        remote_folder_remove(app, folder);
        remote_save(app);
        remote_refresh_select(app, null(), null());
    }
}

// ---- Connecting and disconnecting ---------------------------------------

/// Message dialog with a Close button
unsafe fn remote_show_message(app: *mut AppData, title: *const c_char, message: *const c_char) {
    let dlg = dialog_new(app, title, &[(tr_static("_Close"), APP_RESPONSE_OK)]);
    let bx = remote_dialog_body(dlg);
    let lbl = gtk::gtk_label_new(message);
    gtk::gtk_label_set_wrap(lbl.cast(), TRUE);
    gtk::gtk_label_set_xalign(lbl.cast(), 0.0);
    gtk::gtk_box_append(bx.cast(), lbl);
    remote_run_modal(dlg, APP_RESPONSE_OK, null_mut());
    app_dialog_destroy(dlg.cast());
}

/// The workspace shown and the application on machine id (NULL: none)
unsafe fn set_current_remote(app: *mut AppData, id: *const c_char) {
    gffi::g_free((*app).current_remote_id.cast());
    (*app).current_remote_id = gffi::g_strdup(id);
    if (*app).current_ws >= 0 && (*app).current_ws < (*app).num_workspaces {
        let cur = &mut (&mut (*app).workspaces)[(*app).current_ws as usize];
        gffi::g_free(cur.remote_id.cast());
        cur.remote_id = gffi::g_strdup(id);
    }
}

/// Connect rm; with open, also browse its files in the explorer
pub(crate) unsafe fn connect_machine(app: *mut AppData, rm: *mut RemoteMachine, open: bool) -> bool {
    if app.is_null() || rm.is_null() {
        return false;
    }
    let mount_dir = remote_mounts_dir((*rm).id);
    if mount_dir.is_null() {
        remote_show_message(app, tr_static("Connection Failed"),
                            tr_static("Could not create a private folder for the machine. Check that $XDG_RUNTIME_DIR (or the temporary folder) is yours and closed to other users."));
        return false;
    }

    // Already connected: simply switch to the files view
    if (*rm).is_connected != FALSE && !(*rm).mount_point.is_null() {
        remote_session_files_open(rm);
        remote_session_open_master(rm); // unless it is open: it may have dropped
        set_current_remote(app, (*rm).id);
        explorer_set_view(app, SIDEBAR_VIEW_FILES);
        reload_directory(app, (*rm).mount_point);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        gffi::g_free(mount_dir.cast());
        return true;
    }

    // The master SSH connection (password asked if needed): its files are
    // then read over SFTP through it (vfs.h), seen at mount_dir
    let id = gffi::g_strdup((*rm).id);
    let mut error_text: *mut c_char = null_mut();
    let connected = remote_session_connect(app, rm, mount_dir, &mut error_text) != FALSE;
    let rm = remote_find_by_id(app, id); // the interface ran meanwhile: rm may be gone
    gffi::g_free(id.cast());
    if !connected || rm.is_null() {
        if !connected && !error_text.is_null() && !rm.is_null() {
            let msg = gffi::g_strdup_printf(tr_static("Could not connect to '%s' (%s):\n\n%s"),
                                            if (*rm).name.is_null() { (*rm).host } else { (*rm).name }, (*rm).host,
                                            error_text);
            remote_show_message(app, tr_static("Connection Failed"), msg);
            gffi::g_free(msg.cast());
        }
        gffi::g_free(error_text.cast());
        gffi::g_free(mount_dir.cast());
        return false;
    }

    (*rm).is_connected = TRUE;
    machine_disks_forget((*rm).id);
    machine_containers_forget((*rm).id);
    gffi::g_free((*rm).mount_point.cast());
    (*rm).mount_point = mount_dir;
    remote_session_files_open(rm);

    if !open {
        // Stay in the Machines view, the machine now shown connected
        remote_refresh(app);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        return true;
    }
    set_current_remote(app, (*rm).id);
    // Switch to the files view, into the machine's folder
    explorer_set_view(app, SIDEBAR_VIEW_FILES);
    reload_directory(app, (*rm).mount_point);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    true
}

/// # Safety
/// `app` NULL or the application, `rm` NULL or one of its machines.
#[no_mangle]
pub unsafe extern "C" fn remote_connect_machine(app: *mut AppData, rm: *mut RemoteMachine) -> Gboolean {
    connect_machine(app, rm, true) as Gboolean
}

/// # Safety
/// `app` NULL or the application, `rm` NULL or one of its machines.
#[no_mangle]
pub unsafe extern "C" fn remote_disconnect_machine(app: *mut AppData, rm: *mut RemoteMachine) -> Gboolean {
    if rm.is_null() {
        return FALSE;
    }
    if !(*rm).mount_point.is_null() {
        remote_mounts_unmount((*rm).mount_point);
    }
    remote_session_close(rm);
    remote_machine_clear_disk_mounts(rm);
    machine_disks_forget((*rm).id);
    machine_containers_forget((*rm).id);
    (*rm).is_connected = FALSE;

    if !app.is_null() && same((*app).current_remote_id, (*rm).id) {
        set_current_remote(app, null());
        // Fall back to home directory
        let home = gffi::g_get_home_dir();
        if !home.is_null() {
            reload_directory(app, home);
        }
    }
    if !app.is_null() {
        remote_refresh(app);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
    }
    TRUE
}

/// A shell on rm in a new terminal tab, connected or not: the workspace
/// stays on its own machine, so its other terminals stay where they were
///
/// # Safety
/// `app` NULL or the application, `rm` NULL or one of its machines.
#[no_mangle]
pub unsafe extern "C" fn remote_open_terminal(app: *mut AppData, rm: *mut RemoteMachine) {
    if app.is_null() || rm.is_null() || (*rm).id.is_null() {
        return;
    }
    terminal_open_remote(app, (*rm).id);
}
