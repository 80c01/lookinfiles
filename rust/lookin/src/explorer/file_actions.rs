//! Explorer file actions on the files view (explorer/file_actions.rs):
//! new file / new folder (a / Shift+A), rename (F2 / r) and move to trash
//! (d / Delete), with their dialogs. Each runs its dialog and the
//! filesystem change, then returns the path to select (or NULL).
//!
//! Written on the C API of GTK, as the C was.

use crate::editor::editor::editor_open_file;
use crate::core::app_types::AppData;
use crate::core::remote_path::{remote_path_display, remote_path_parse};
use crate::core::vfs::{vfs_file_test, vfs_is_remote, vfs_mkdir_with_parents, vfs_write};
use crate::explorer::explorer_row::explorer_row_is;
use crate::explorer::explorer_tree::explorer_tree_get_selected;
use crate::explorer::file_moves::{file_moves_delete_remote, file_moves_exists, file_moves_rename, file_moves_trash};
use crate::gettext::{tr, tr_static};
use crate::glib::{self as g, cstr, FALSE, TRUE};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_get_widget_for_response, app_dialog_new_empty, app_dialog_present,
                             app_dialog_set_default_response, app_dialog_set_width};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;

use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_CLOSE, APP_RESPONSE_OK};
use crate::core::app_types::SIDEBAR_VIEW_FILES;
const G_FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;

/// An extern "C" callback of any signature as the GCallback g_signal_connect_data() takes
macro_rules! callback {
    ($f:expr, $t:ty) => {
        Some(std::mem::transmute::<$t, unsafe extern "C" fn()>($f))
    };
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: Option<unsafe extern "C" fn()>, data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), handler, data, None, 0);
}

type ResponseHandler = unsafe extern "C" fn(*mut c_void, c_int, *mut c_void);

/// The text of an entry, stripped (g_strstrip)
unsafe fn stripped(entry: *mut Widget) -> Vec<u8> {
    g::strip(cstr(gtk::gtk_editable_get_text(entry.cast())).unwrap_or_default()).to_vec()
}

struct DialogRun {
    looper: *mut gffi::GMainLoop,
    response: c_int,
    result: Option<Vec<u8>>,
    entry: *mut Widget,
}

unsafe extern "C" fn on_dialog_response(_dlg: *mut c_void, response_id: c_int, user_data: *mut c_void) {
    let run = &mut *(user_data as *mut DialogRun);
    run.response = response_id;
    if response_id == APP_RESPONSE_OK && !run.entry.is_null() {
        let trimmed = stripped(run.entry);
        if !trimmed.is_empty() {
            run.result = Some(trimmed);
        }
    }
    if gffi::g_main_loop_is_running(run.looper) != FALSE {
        gffi::g_main_loop_quit(run.looper);
    }
}

unsafe fn box_with_margins() -> *mut Widget {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);
    gtk::gtk_widget_set_margin_top(bx, 14);
    gtk::gtk_widget_set_margin_bottom(bx, 14);
    gtk::gtk_widget_set_margin_start(bx, 16);
    gtk::gtk_widget_set_margin_end(bx, 16);
    bx
}

/// Modal dialog with a message and, when entry_text is not NULL, a text
/// entry. Returns the response and the trimmed entry text on OK.
unsafe fn run_dialog(parent: *mut gtk::GtkWindow, title: *const c_char, message: *const c_char,
                     entry_text: *const c_char, select_stem: bool, ok_label: *const c_char)
                     -> (c_int, Option<Vec<u8>>) {
    let dlg = app_dialog_new_empty(title, parent);
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    app_dialog_add_button(dlg.cast(), ok_label, APP_RESPONSE_OK);
    // Confirmations (no entry) default to Cancel, like the other delete dialogs
    app_dialog_set_default_response(dlg.cast(), if entry_text.is_null() { APP_RESPONSE_CANCEL } else { APP_RESPONSE_OK });
    let bx = box_with_margins();

    let label = gtk::gtk_label_new(message);
    gtk::gtk_widget_set_halign(label, gtk::GTK_ALIGN_START);
    gtk::gtk_label_set_wrap(label.cast(), TRUE);
    gtk::gtk_box_append(bx.cast(), label);

    let mut entry = null_mut();
    if !entry_text.is_null() {
        entry = gtk::gtk_entry_new();
        gtk::gtk_editable_set_text(entry.cast(), entry_text);
        gtk::gtk_entry_set_activates_default(entry.cast(), TRUE);
        gtk::gtk_box_append(bx.cast(), entry);
    }
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), bx);

    let mut run = DialogRun { looper: gffi::g_main_loop_new(null_mut(), FALSE), response: APP_RESPONSE_CANCEL, result: None,
                              entry };
    connect(dlg.cast(), c"response", callback!(on_dialog_response, ResponseHandler), (&mut run as *mut DialogRun).cast());
    app_dialog_present(dlg.cast());
    if !entry.is_null() {
        gtk::gtk_widget_grab_focus(entry);
        // Select the name without its extension, like file managers do
        let dot = if select_stem { libc::strrchr(entry_text, b'.' as c_int) } else { null_mut() };
        let end = if !dot.is_null() && dot as *const c_char != entry_text {
            gffi::g_utf8_pointer_to_offset(entry_text, dot) as c_int
        } else {
            -1
        };
        gtk::gtk_editable_select_region(entry.cast(), 0, end);
    } else {
        gtk::gtk_widget_grab_focus(app_dialog_get_widget_for_response(dlg.cast(), APP_RESPONSE_CANCEL));
    }
    gffi::g_main_loop_run(run.looper);
    gffi::g_main_loop_unref(run.looper);
    app_dialog_destroy(dlg.cast());
    (run.response, run.result)
}

unsafe extern "C" fn destroy_dialog(dlg: *mut c_void, _response: c_int, _data: *mut c_void) {
    app_dialog_destroy(dlg);
}

unsafe fn show_error(parent: *mut gtk::GtkWindow, title: *const c_char, message: *const c_char) {
    let dlg = app_dialog_new_empty(title, parent);
    app_dialog_add_button(dlg.cast(), tr_static("_Close"), APP_RESPONSE_CLOSE);
    let label = gtk::gtk_label_new(message);
    gtk::gtk_label_set_wrap(label.cast(), TRUE);
    gtk::gtk_widget_set_margin_top(label, 14);
    gtk::gtk_widget_set_margin_bottom(label, 14);
    gtk::gtk_widget_set_margin_start(label, 16);
    gtk::gtk_widget_set_margin_end(label, 16);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), label);
    connect(dlg.cast(), c"response", callback!(destroy_dialog, ResponseHandler), null_mut());
    app_dialog_present(dlg.cast());
}

/// A plain name: no path separator, not "." or ".."
fn is_valid_name(name: &[u8]) -> bool {
    !name.is_empty() && !name.contains(&b'/') && !name.contains(&b'\\') && name != b"." && name != b".."
}

/// Selected file or directory row of the files view (not the base
/// directory); returns its path, or NULL.
unsafe fn selected_entry_path(app: *mut AppData) -> *mut c_char {
    if app.is_null() || (*app).tree.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_FILES {
        return null_mut();
    }
    let row = explorer_tree_get_selected((*app).tree);
    let ok = (explorer_row_is(row, c"dir".as_ptr()) != FALSE || explorer_row_is(row, c"file".as_ptr()) != FALSE)
        && *(*row).path != 0
        && gffi::g_strcmp0((*row).path, (*app).base_dir) != 0;
    if ok {
        gffi::g_strdup((*row).path)
    } else {
        null_mut()
    }
}

unsafe fn get_target_files_dir(app: *mut AppData) -> *mut c_char {
    let row = if !app.is_null() && !(*app).tree.is_null() { explorer_tree_get_selected((*app).tree) } else { null_mut() };
    if row.is_null() || *(*row).path == 0 {
        return if !app.is_null() && !(*app).base_dir.is_null() {
            gffi::g_strdup((*app).base_dir)
        } else {
            gffi::g_strdup(gffi::g_get_home_dir())
        };
    }
    if explorer_row_is(row, c"dir".as_ptr()) != FALSE && vfs_file_test(crate::glib::cstr((*row).path).unwrap_or_default(), G_FILE_TEST_IS_DIR) {
        return gffi::g_strdup((*row).path);
    }
    gffi::g_path_get_dirname((*row).path)
}

/// "~/..." for paths under the home directory, unchanged otherwise
unsafe fn display_dir(path: *const c_char) -> *mut c_char {
    let home = cstr(gffi::g_get_home_dir()).unwrap_or_default();
    let p = CStr::from_ptr(path).to_bytes();
    let n = home.len();
    if n > 1 && p.starts_with(home) && matches!(p.get(n), None | Some(b'/') | Some(b'\\')) {
        let mut out = b"~".to_vec();
        out.extend_from_slice(&p[n..]);
        return g::strdup(&out);
    }
    gffi::g_strdup(path)
}

/// Parent folder entry text to an absolute canonical path ("~" expanded,
/// relative paths against base_dir), or NULL when blank
unsafe fn parse_dir(text: *const c_char, base_dir: *const c_char) -> *mut c_char {
    let t = g::strip(cstr(text).unwrap_or_default()).to_vec();
    if t.is_empty() {
        return null_mut();
    }
    let abs = if t[0] == b'~' && (t.len() == 1 || t[1] == b'/') {
        let rest = g::cstring(&t[1..]);
        gffi::g_build_filename(gffi::g_get_home_dir(), rest.as_ptr(), null::<c_char>())
    } else {
        g::strdup(&t)
    };
    let rel = if !base_dir.is_null() && gffi::g_path_is_absolute(base_dir) != FALSE { base_dir } else { null() };
    let canon = gffi::g_canonicalize_filename(abs, rel);
    gffi::g_free(abs.cast());
    canon
}

struct CreateRun {
    looper: *mut gffi::GMainLoop,
    response: c_int,
    name_entry: *mut Widget,
    dir_entry: *mut Widget,
    app: *mut AppData,
    base_dir: *const c_char,
    name: *mut c_char, // trimmed name on OK
    dir: *mut c_char,  // canonical parent folder on OK
}

unsafe fn mark_invalid(entry: *mut Widget) {
    gtk::gtk_widget_add_css_class(entry, c"error".as_ptr());
    gtk::gtk_widget_grab_focus(entry);
}

unsafe extern "C" fn on_create_response(_dlg: *mut c_void, response_id: c_int, user_data: *mut c_void) {
    let run = &mut *(user_data as *mut CreateRun);
    if response_id == APP_RESPONSE_OK {
        let name = stripped(run.name_entry);
        let dir_text = gtk::gtk_editable_get_text(run.dir_entry.cast());
        let mut dir: *mut c_char = null_mut();
        if remote_path_parse(run.app, dir_text, &mut dir) == FALSE {
            // "server:~/x": the mounted machine's folder
            dir = parse_dir(dir_text, run.base_dir);
        }
        if !is_valid_name(&name) {
            mark_invalid(run.name_entry);
        } else if dir.is_null() || !vfs_file_test(crate::glib::cstr(dir).unwrap_or_default(), G_FILE_TEST_IS_DIR) {
            mark_invalid(run.dir_entry);
        } else {
            run.name = g::strdup(&name);
            run.dir = dir;
            dir = null_mut();
        }
        gffi::g_free(dir.cast());
        if run.name.is_null() {
            return; // keep the dialog open
        }
    }
    run.response = response_id;
    if gffi::g_main_loop_is_running(run.looper) != FALSE {
        gffi::g_main_loop_quit(run.looper);
    }
}

unsafe extern "C" fn on_create_entry_changed(editable: *mut c_void, _data: *mut c_void) {
    gtk::gtk_widget_remove_css_class(editable.cast(), c"error".as_ptr());
}

type ChangedHandler = unsafe extern "C" fn(*mut c_void, *mut c_void);

unsafe fn field_label(text: *const c_char) -> *mut Widget {
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_add_css_class(label, c"dim-label".as_ptr());
    label
}

unsafe fn field_entry(text: *const c_char, placeholder: *const c_char, run: *mut CreateRun) -> *mut Widget {
    let entry = gtk::gtk_entry_new();
    gtk::gtk_entry_set_placeholder_text(entry.cast(), placeholder);
    gtk::gtk_editable_set_text(entry.cast(), text);
    gtk::gtk_entry_set_activates_default(entry.cast(), TRUE);
    connect(entry.cast(), c"changed", callback!(on_create_entry_changed, ChangedHandler), run.cast());
    entry
}

/// New file / folder dialog: name and parent folder (both editable, like
/// the new bookmark folder dialog). Some((name, dir)) on OK.
unsafe fn run_create_dialog(app: *mut AppData, is_folder: bool, init_dir: *const c_char)
                            -> Option<(*mut c_char, *mut c_char)> {
    let title = if is_folder { tr_static("New Folder") } else { tr_static("New File") };
    let dlg = app_dialog_new_empty(title, (*app).window);
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    let ok = app_dialog_add_button(dlg.cast(), tr_static("_Create"), APP_RESPONSE_OK);
    gtk::gtk_widget_add_css_class(ok, c"suggested-action".as_ptr());
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    app_dialog_set_width(dlg.cast(), 480);

    let bx = box_with_margins();
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), bx);

    let mut run = CreateRun { looper: gffi::g_main_loop_new(null_mut(), FALSE), response: APP_RESPONSE_CANCEL,
                              name_entry: null_mut(), dir_entry: null_mut(), app, base_dir: (*app).base_dir,
                              name: null_mut(), dir: null_mut() };
    let rp: *mut CreateRun = &mut run;

    gtk::gtk_box_append(bx.cast(), field_label(tr_static("Name")));
    (*rp).name_entry = field_entry(if is_folder { c"folder".as_ptr() } else { c"".as_ptr() },
                                   if is_folder { tr_static("Folder name") } else { tr_static("File name") }, rp);
    gtk::gtk_box_append(bx.cast(), (*rp).name_entry);

    gtk::gtk_box_append(bx.cast(), field_label(tr_static("Parent folder")));
    let remote = remote_path_display(app, init_dir);
    let shown = if gffi::g_strcmp0(remote, init_dir) != 0 { gffi::g_strdup(remote) } else { display_dir(init_dir) };
    gffi::g_free(remote.cast());
    (*rp).dir_entry = field_entry(shown, tr_static("~/projects or /tmp"), rp);
    gffi::g_free(shown.cast());
    gtk::gtk_box_append(bx.cast(), (*rp).dir_entry);

    connect(dlg.cast(), c"response", callback!(on_create_response, ResponseHandler), rp.cast());
    app_dialog_present(dlg.cast());
    gtk::gtk_widget_grab_focus((*rp).name_entry);
    gtk::gtk_editable_select_region((*rp).name_entry.cast(), 0, -1);
    gffi::g_main_loop_run((*rp).looper);
    gffi::g_main_loop_unref((*rp).looper);
    app_dialog_destroy(dlg.cast());

    if (*rp).response != APP_RESPONSE_OK {
        gffi::g_free((*rp).name.cast());
        gffi::g_free((*rp).dir.cast());
        return None;
    }
    Some(((*rp).name, (*rp).dir))
}

/// New file (opened in the editor) in the selected directory
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn file_action_new_file(app: *mut AppData) -> *mut c_char {
    if app.is_null() {
        return null_mut();
    }
    let init_dir = get_target_files_dir(app);
    let made = run_create_dialog(app, false, init_dir);
    gffi::g_free(init_dir.cast());
    let Some((filename, target_dir)) = made else { return null_mut() };
    let full_path = gffi::g_build_filename(target_dir, filename, null::<c_char>());
    if file_moves_exists(full_path) == FALSE {
        let none = gffi::g_bytes_new(null(), 0);
        if vfs_is_remote(crate::glib::cstr(full_path).unwrap_or_default()) {
            vfs_write(full_path, none.cast(), 0o644, null_mut()); // over SFTP
        } else {
            gffi::g_file_set_contents(full_path, c"".as_ptr().cast(), 0, null_mut());
        }
        gffi::g_bytes_unref(none);
    }

    if !(*app).expanded_paths.is_null() && gffi::g_strcmp0(target_dir, (*app).base_dir) != 0 {
        gffi::g_hash_table_add((*app).expanded_paths.cast(), gffi::g_strdup(target_dir).cast());
    }

    editor_open_file(app, filename, full_path);

    gffi::g_free(filename.cast());
    gffi::g_free(target_dir.cast());
    full_path
}

/// New folder in the selected directory
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn file_action_new_folder(app: *mut AppData) -> *mut c_char {
    if app.is_null() {
        return null_mut();
    }
    let init_dir = get_target_files_dir(app);
    let made = run_create_dialog(app, true, init_dir);
    gffi::g_free(init_dir.cast());
    let Some((folder_name, target_dir)) = made else { return null_mut() };
    let new_path = gffi::g_build_filename(target_dir, folder_name, null::<c_char>());
    if vfs_is_remote(crate::glib::cstr(new_path).unwrap_or_default()) {
        vfs_mkdir_with_parents(new_path, 0o755, null_mut()); // over SFTP
    } else {
        gffi::g_mkdir_with_parents(new_path, 0o755);
    }

    if !(*app).expanded_paths.is_null() {
        if gffi::g_strcmp0(target_dir, (*app).base_dir) != 0 {
            gffi::g_hash_table_add((*app).expanded_paths.cast(), gffi::g_strdup(target_dir).cast());
        }
        gffi::g_hash_table_add((*app).expanded_paths.cast(), gffi::g_strdup(new_path).cast());
    }

    gffi::g_free(folder_name.cast());
    gffi::g_free(target_dir.cast());
    new_path
}

unsafe fn error_message(err: *mut gffi::GError) -> CStrOwned {
    if err.is_null() {
        CStrOwned::Tr(tr("unknown error"))
    } else {
        CStrOwned::Ptr((*err).message)
    }
}

enum CStrOwned {
    Tr(std::ffi::CString),
    Ptr(*const c_char),
}

impl CStrOwned {
    fn as_ptr(&self) -> *const c_char {
        match self {
            CStrOwned::Tr(s) => s.as_ptr(),
            CStrOwned::Ptr(p) => *p,
        }
    }
}

/// Rename the selected file or folder (open editor tabs follow)
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn file_action_rename_selected(app: *mut AppData) -> *mut c_char {
    let path = selected_entry_path(app);
    if path.is_null() {
        return null_mut();
    }
    let mut select_path = null_mut();
    let old_name = gffi::g_path_get_basename(path);
    let format = tr("Rename “%s” to:");
    let message = gffi::g_strdup_printf(format.as_ptr(), old_name);
    let is_dir = vfs_file_test(crate::glib::cstr(path).unwrap_or_default(), G_FILE_TEST_IS_DIR);
    let title = if is_dir { tr_static("Rename Folder") } else { tr_static("Rename File") };
    let (response, new_name) = run_dialog((*app).window, title, message, old_name, !is_dir, tr_static("_Rename"));
    gffi::g_free(message.cast());

    if let Some(new_name) = new_name.filter(|n| response == APP_RESPONSE_OK && &n[..] != CStr::from_ptr(old_name).to_bytes()) {
        let dir = gffi::g_path_get_dirname(path);
        let nn = g::cstring(&new_name);
        let new_path = gffi::g_build_filename(dir, nn.as_ptr(), null::<c_char>());
        if !is_valid_name(&new_name) {
            show_error((*app).window, tr_static("Cannot Rename"), tr_static("A name cannot contain “/” or be “.” or “..”."));
        } else if file_moves_exists(new_path) != FALSE {
            let format = tr("“%s” already exists in this folder.");
            let msg = gffi::g_strdup_printf(format.as_ptr(), nn.as_ptr());
            show_error((*app).window, tr_static("Cannot Rename"), msg);
            gffi::g_free(msg.cast());
        } else {
            let mut err: *mut gffi::GError = null_mut();
            if file_moves_rename(app, path, new_path, &mut err) != FALSE {
                select_path = gffi::g_strdup(new_path);
            } else {
                let reason = error_message(err);
                let format = tr("Could not rename “%s”: %s");
                let msg = gffi::g_strdup_printf(format.as_ptr(), old_name, reason.as_ptr());
                show_error((*app).window, tr_static("Cannot Rename"), msg);
                gffi::g_free(msg.cast());
                if !err.is_null() {
                    gffi::g_error_free(err);
                }
            }
        }
        gffi::g_free(new_path.cast());
        gffi::g_free(dir.cast());
    }
    gffi::g_free(old_name.cast());
    gffi::g_free(path.cast());
    select_path
}

/// Move the selected file or folder to the trash, after confirmation
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn file_action_trash_selected(app: *mut AppData) -> *mut c_char {
    let path = selected_entry_path(app);
    if path.is_null() {
        return null_mut();
    }
    let mut select_path = null_mut();
    let name = gffi::g_path_get_basename(path);
    let is_dir = vfs_file_test(crate::glib::cstr(path).unwrap_or_default(), G_FILE_TEST_IS_DIR);
    let remote = vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()); // no trash there: deleted for good
    let format = if remote {
        if is_dir {
            tr("Delete the folder “%s” and everything in it for good? A remote machine has no trash: this cannot be undone.")
        } else {
            tr("Delete the file “%s” for good? A remote machine has no trash: this cannot be undone.")
        }
    } else if is_dir {
        tr("Move the folder “%s” to the trash?")
    } else {
        tr("Move the file “%s” to the trash?")
    };
    let message = gffi::g_strdup_printf(format.as_ptr(), name);
    let title = if is_dir { tr_static("Delete Folder") } else { tr_static("Delete File") };
    let ok_label = if remote { tr_static("_Delete") } else { tr_static("_Move to Trash") };
    let (response, _) = run_dialog((*app).window, title, message, null(), false, ok_label);
    gffi::g_free(message.cast());

    if response == APP_RESPONSE_OK && remote {
        let mut err: *mut gffi::GError = null_mut();
        if file_moves_delete_remote(app, path, &mut err) == FALSE {
            let reason = error_message(err);
            let format = tr("Could not delete “%s”: %s");
            let msg = gffi::g_strdup_printf(format.as_ptr(), name, reason.as_ptr());
            show_error((*app).window, tr_static("Cannot Delete"), msg);
            gffi::g_free(msg.cast());
            if !err.is_null() {
                gffi::g_error_free(err);
            }
        } else {
            select_path = gffi::g_path_get_dirname(path);
        }
    } else if response == APP_RESPONSE_OK {
        let mut err: *mut gffi::GError = null_mut();
        if file_moves_trash(app, path, &mut err) == FALSE {
            let reason = error_message(err);
            let format = tr("Could not move “%s” to the trash: %s");
            let msg = gffi::g_strdup_printf(format.as_ptr(), name, reason.as_ptr());
            show_error((*app).window, tr_static("Cannot Delete"), msg);
            gffi::g_free(msg.cast());
            if !err.is_null() {
                gffi::g_error_free(err);
            }
        } else {
            select_path = gffi::g_path_get_dirname(path);
        }
    }
    gffi::g_free(name.cast());
    gffi::g_free(path.cast());
    select_path
}

