//! Explorer file actions on the files view (explorer/file_actions.rs):
//! new file / new folder (a / Shift+A), rename (F2 / r) and move to trash
//! (d / Delete), with their dialogs. Each runs its dialog and the
//! filesystem change, then returns the path to select (or None).
//!
//! AppData stays a raw pointer until step 6: the functions taking `app`
//! want NULL or the application.

use crate::core::app_types::{AppData, SIDEBAR_VIEW_FILES};
use crate::core::remote_path::{remote_path_display, remote_path_parse};
use crate::core::vfs::{vfs_file_test, vfs_is_remote, vfs_mkdir_with_parents, vfs_write};
use crate::editor::editor::editor_open_file;
use crate::explorer::file_moves::{expand_folder, file_moves_delete_remote, file_moves_exists, file_moves_rename,
                                  file_moves_trash};
use crate::explorer::tree_nav::{explorer_view, tree_nav_selected_row};
use crate::gettext::tr;
use crate::glib::{self as g, basename, build_filename, dirname, path_bytes, path_from_bytes, strip};
use crate::widgets::dialog::{AppDialog, APP_RESPONSE_CANCEL, APP_RESPONSE_CLOSE, APP_RESPONSE_OK};
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::ptr::null_mut;
use std::rc::Rc;

const G_FILE_TEST_IS_DIR: c_int = glib::ffi::G_FILE_TEST_IS_DIR as c_int;

/// The text of a translated message
fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// Text of bytes (lossy UTF-8)
fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// The main window of the application
fn app_window(app: *mut AppData) -> Option<gtk4::Window> {
    // SAFETY: the application (step 6); its window NULL or a live window
    let w: Option<gtk4::Widget> = unsafe { glib::translate::from_glib_none((*app).window.cast::<gtk4::ffi::GtkWidget>()) };
    w.and_then(|w| w.downcast().ok())
}

/// The folder files are listed from
fn base_dir(app: *mut AppData) -> Option<Vec<u8>> {
    // SAFETY: the application (step 6); base_dir NULL or a C string
    unsafe { g::cstr((*app).base_dir).map(<[u8]>::to_vec) }
}

fn home_dir() -> Vec<u8> {
    path_bytes(&glib::home_dir()).into_owned()
}

/// The text of an entry, stripped (g_strstrip)
fn stripped(entry: &gtk4::Entry) -> Vec<u8> {
    strip(entry.text().as_bytes()).to_vec()
}

fn box_with_margins() -> gtk4::Box {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    bx
}

/// Present dlg, run focus_in (focus and selection), then wait in a nested
/// main loop until a response that accept takes (true) is chosen; the
/// response, the dialog destroyed
fn run_until(dlg: &AppDialog, focus_in: impl FnOnce(), accept: impl Fn(c_int) -> bool + 'static) -> c_int {
    let main_loop = glib::MainLoop::new(None, false);
    let response = Rc::new(Cell::new(APP_RESPONSE_CANCEL));
    let id = dlg.connect_response(glib::clone!(#[strong] main_loop, #[strong] response, move |_, r| {
        if !accept(r) {
            return; // keep the dialog open
        }
        response.set(r);
        if main_loop.is_running() {
            main_loop.quit();
        }
    }));
    dlg.present();
    focus_in();
    main_loop.run();
    dlg.disconnect(id);
    dlg.destroy();
    response.get()
}

/// Modal dialog with a message and, when entry_text is Some, a text entry.
/// Returns the response and the trimmed entry text on OK.
fn run_dialog(parent: Option<&gtk4::Window>, title: &str, message: &str, entry_text: Option<&str>, select_stem: bool,
              ok_label: &str) -> (c_int, Option<Vec<u8>>) {
    let dlg = AppDialog::new(Some(title), parent);
    dlg.add_button(&tr_text("_Cancel"), APP_RESPONSE_CANCEL);
    dlg.add_button(ok_label, APP_RESPONSE_OK);
    // Confirmations (no entry) default to Cancel, like the other delete dialogs
    dlg.set_default_response(if entry_text.is_none() { APP_RESPONSE_CANCEL } else { APP_RESPONSE_OK });
    let bx = box_with_margins();

    let label = gtk4::Label::new(Some(message));
    label.set_halign(gtk4::Align::Start);
    label.set_wrap(true);
    bx.append(&label);

    let entry = entry_text.map(|t| {
        let entry = gtk4::Entry::new();
        entry.set_text(t);
        entry.set_activates_default(true);
        bx.append(&entry);
        entry
    });
    dlg.content_area().append(&bx);

    let response = run_until(
        &dlg,
        || match (&entry, entry_text) {
            (Some(entry), Some(t)) => {
                entry.grab_focus();
                // Select the name without its extension, like file managers do
                let end = t.rfind('.').filter(|&i| select_stem && i > 0).map_or(-1, |i| t[..i].chars().count() as c_int);
                entry.select_region(0, end);
            }
            _ => {
                if let Some(cancel) = dlg.widget_for_response(APP_RESPONSE_CANCEL) {
                    cancel.grab_focus();
                }
            }
        },
        |_| true,
    );
    let result = entry.filter(|_| response == APP_RESPONSE_OK).map(|e| stripped(&e)).filter(|t| !t.is_empty());
    (response, result)
}

fn show_error(parent: Option<&gtk4::Window>, title: &str, message: &str) {
    let dlg = AppDialog::new(Some(title), parent);
    dlg.add_button(&tr_text("_Close"), APP_RESPONSE_CLOSE);
    let label = gtk4::Label::new(Some(message));
    label.set_wrap(true);
    label.set_margin_top(14);
    label.set_margin_bottom(14);
    label.set_margin_start(16);
    label.set_margin_end(16);
    dlg.content_area().append(&label);
    dlg.connect_response(|d, _| d.destroy());
    dlg.present();
}

/// A plain name: no path separator, not "." or ".."
fn is_valid_name(name: &[u8]) -> bool {
    !name.is_empty() && !name.contains(&b'/') && !name.contains(&b'\\') && name != b"." && name != b".."
}

/// Selected file or directory row of the files view (not the base
/// directory); returns its path
fn selected_entry_path(app: *mut AppData) -> Option<Vec<u8>> {
    if explorer_view(app) != Some(SIDEBAR_VIEW_FILES) {
        return None;
    }
    let row = tree_nav_selected_row(app)?;
    let path = row.path_bytes();
    let ok = (row.is("dir") || row.is("file")) && !path.is_empty() && base_dir(app).as_deref() != Some(&path[..]);
    ok.then_some(path)
}

fn get_target_files_dir(app: *mut AppData) -> Vec<u8> {
    let Some(row) = tree_nav_selected_row(app).filter(|r| !r.path_bytes().is_empty()) else {
        return base_dir(app).unwrap_or_else(home_dir);
    };
    let path = row.path_bytes();
    if row.is("dir") && vfs_file_test(&path, G_FILE_TEST_IS_DIR) {
        return path;
    }
    dirname(&path)
}

/// "~/..." for paths under the home directory, unchanged otherwise
fn display_dir(p: &[u8]) -> Vec<u8> {
    let home = home_dir();
    let n = home.len();
    if n > 1 && p.starts_with(&home) && matches!(p.get(n), None | Some(b'/') | Some(b'\\')) {
        return [b"~", &p[n..]].concat();
    }
    p.to_vec()
}

/// Parent folder entry text to an absolute canonical path ("~" expanded,
/// relative paths against base_dir), or None when blank
fn parse_dir(text: &[u8], base_dir: Option<&[u8]>) -> Option<Vec<u8>> {
    let t = strip(text);
    if t.is_empty() {
        return None;
    }
    let abs = if t[0] == b'~' && (t.len() == 1 || t[1] == b'/') { build_filename(&home_dir(), &t[1..]) } else { t.to_vec() };
    let rel = base_dir.filter(|b| g::path_is_absolute(b));
    Some(g::canonicalize_filename(&abs, rel))
}

/// remote_path_parse() of text: Some(local) for a connected machine's path
/// (local None outside its mounted folders), None when it names none
fn parse_remote(app: *mut AppData, text: &[u8]) -> Option<Option<Vec<u8>>> {
    let t = g::cstring(text);
    let mut out = null_mut();
    // SAFETY: the application (step 6), a C string; out gets NULL or a new string
    unsafe { (remote_path_parse(app, t.as_ptr(), &mut out) != 0).then(|| g::take(out)) }
}

/// remote_path_display() of path
fn remote_display(app: *mut AppData, path: &[u8]) -> Vec<u8> {
    let p = g::cstring(path);
    // SAFETY: the application (step 6), a C string; a new string back
    unsafe { g::take(remote_path_display(app, p.as_ptr())) }.unwrap_or_default()
}

fn field_label(text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(0.0);
    label.add_css_class("dim-label");
    label
}

fn field_entry(text: &str, placeholder: &str) -> gtk4::Entry {
    let entry = gtk4::Entry::new();
    entry.set_placeholder_text(Some(placeholder));
    entry.set_text(text);
    entry.set_activates_default(true);
    entry.connect_changed(|e| e.remove_css_class("error"));
    entry
}

fn mark_invalid(entry: &gtk4::Entry) {
    entry.add_css_class("error");
    entry.grab_focus();
}

/// New file / folder dialog: name and parent folder (both editable, like
/// the new bookmark folder dialog). Some((name, dir)) on OK.
fn run_create_dialog(app: *mut AppData, is_folder: bool, init_dir: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let title = if is_folder { tr_text("New Folder") } else { tr_text("New File") };
    let dlg = AppDialog::new(Some(&title), app_window(app).as_ref());
    dlg.add_button(&tr_text("_Cancel"), APP_RESPONSE_CANCEL);
    let ok = dlg.add_button(&tr_text("_Create"), APP_RESPONSE_OK);
    ok.add_css_class("suggested-action");
    dlg.set_default_response(APP_RESPONSE_OK);
    dlg.set_width(480);

    let bx = box_with_margins();
    dlg.content_area().append(&bx);

    bx.append(&field_label(&tr_text("Name")));
    let placeholder = if is_folder { tr_text("Folder name") } else { tr_text("File name") };
    let name_entry = field_entry(if is_folder { "folder" } else { "" }, &placeholder);
    bx.append(&name_entry);

    bx.append(&field_label(&tr_text("Parent folder")));
    let remote = remote_display(app, init_dir);
    let shown = if remote != init_dir { remote } else { display_dir(init_dir) };
    let dir_entry = field_entry(&text(&shown), &tr_text("~/projects or /tmp"));
    bx.append(&dir_entry);

    let made: Rc<RefCell<Option<(Vec<u8>, Vec<u8>)>>> = Rc::default();
    let base = base_dir(app);
    let accept = glib::clone!(#[weak] name_entry, #[weak] dir_entry, #[strong] made, #[upgrade_or] true, move |r: c_int| {
        if r != APP_RESPONSE_OK {
            return true;
        }
        let name = stripped(&name_entry);
        let dir_text = dir_entry.text();
        // "server:~/x": the mounted machine's folder
        let dir = parse_remote(app, dir_text.as_bytes()).unwrap_or_else(|| parse_dir(dir_text.as_bytes(), base.as_deref()));
        if !is_valid_name(&name) {
            mark_invalid(&name_entry);
            return false;
        }
        match dir.filter(|d| vfs_file_test(d, G_FILE_TEST_IS_DIR)) {
            Some(dir) => {
                made.replace(Some((name, dir)));
                true
            }
            None => {
                mark_invalid(&dir_entry);
                false
            }
        }
    });
    let response = run_until(
        &dlg,
        || {
            name_entry.grab_focus();
            name_entry.select_region(0, -1);
        },
        accept,
    );
    let made = made.take();
    if response != APP_RESPONSE_OK {
        return None;
    }
    made
}

/// editor_open_file() of name at full
fn open_in_editor(app: *mut AppData, name: &[u8], full: &[u8]) {
    let (n, f) = (g::cstring(name), g::cstring(full));
    // SAFETY: the application (step 6), C strings
    unsafe { editor_open_file(app, n.as_ptr(), f.as_ptr()) };
}

/// New file (opened in the editor) in the selected directory
/// (`app` NULL or the application)
pub fn file_action_new_file(app: *mut AppData) -> Option<Vec<u8>> {
    if app.is_null() {
        return None;
    }
    let init_dir = get_target_files_dir(app);
    let (filename, target_dir) = run_create_dialog(app, false, &init_dir)?;
    let full_path = build_filename(&target_dir, &filename);
    if !file_moves_exists(&full_path) {
        if vfs_is_remote(&full_path) {
            let p = g::cstring(&full_path);
            // SAFETY: a C string, NULL contents (empty), no error wanted (over SFTP)
            unsafe { vfs_write(p.as_ptr(), null_mut(), 0o644, null_mut()) };
        } else {
            let _ = std::fs::write(path_from_bytes(&full_path), b"");
        }
    }
    if base_dir(app).as_deref() != Some(&target_dir[..]) {
        expand_folder(app, &target_dir);
    }
    open_in_editor(app, &filename, &full_path);
    Some(full_path)
}

/// mkdir -p of a local path, mode 0755
fn mkdir_local(path: &[u8]) {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o755);
    let _ = builder.create(path_from_bytes(path));
}

/// New folder in the selected directory (`app` NULL or the application)
pub fn file_action_new_folder(app: *mut AppData) -> Option<Vec<u8>> {
    if app.is_null() {
        return None;
    }
    let init_dir = get_target_files_dir(app);
    let (folder_name, target_dir) = run_create_dialog(app, true, &init_dir)?;
    let new_path = build_filename(&target_dir, &folder_name);
    if vfs_is_remote(&new_path) {
        let p = g::cstring(&new_path);
        // SAFETY: a C string, no error wanted (over SFTP)
        unsafe { vfs_mkdir_with_parents(p.as_ptr(), 0o755, null_mut()) };
    } else {
        mkdir_local(&new_path);
    }
    if base_dir(app).as_deref() != Some(&target_dir[..]) {
        expand_folder(app, &target_dir);
    }
    expand_folder(app, &new_path);
    Some(new_path)
}

/// Rename the selected file or folder (open editor tabs follow)
/// (`app` NULL or the application)
pub fn file_action_rename_selected(app: *mut AppData) -> Option<Vec<u8>> {
    if app.is_null() {
        return None;
    }
    let path = selected_entry_path(app)?;
    let window = app_window(app);
    let old_name = basename(&path).to_vec();
    let message = text(&g::printf_strs(&tr("Rename “%s” to:"), &[&old_name]));
    let is_dir = vfs_file_test(&path, G_FILE_TEST_IS_DIR);
    let title = if is_dir { tr_text("Rename Folder") } else { tr_text("Rename File") };
    let (response, new_name) =
        run_dialog(window.as_ref(), &title, &message, Some(&text(&old_name)), !is_dir, &tr_text("_Rename"));
    let new_name = new_name.filter(|n| response == APP_RESPONSE_OK && *n != old_name)?;
    let new_path = build_filename(&dirname(&path), &new_name);
    let cannot = tr_text("Cannot Rename");
    if !is_valid_name(&new_name) {
        show_error(window.as_ref(), &cannot, &tr_text("A name cannot contain “/” or be “.” or “..”."));
        return None;
    }
    if file_moves_exists(&new_path) {
        let msg = g::printf_strs(&tr("“%s” already exists in this folder."), &[&new_name]);
        show_error(window.as_ref(), &cannot, &text(&msg));
        return None;
    }
    match file_moves_rename(app, &path, &new_path) {
        Ok(()) => Some(new_path),
        Err(e) => {
            let msg = g::printf_strs(&tr("Could not rename “%s”: %s"), &[&old_name, e.message().as_bytes()]);
            show_error(window.as_ref(), &cannot, &text(&msg));
            None
        }
    }
}

/// Move the selected file or folder to the trash, after confirmation
/// (`app` NULL or the application)
pub fn file_action_trash_selected(app: *mut AppData) -> Option<Vec<u8>> {
    if app.is_null() {
        return None;
    }
    let path = selected_entry_path(app)?;
    let window = app_window(app);
    let name = basename(&path).to_vec();
    let is_dir = vfs_file_test(&path, G_FILE_TEST_IS_DIR);
    let remote = vfs_is_remote(&path); // no trash there: deleted for good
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
    let message = text(&g::printf_strs(&format, &[&name]));
    let title = if is_dir { tr_text("Delete Folder") } else { tr_text("Delete File") };
    let ok_label = if remote { tr_text("_Delete") } else { tr_text("_Move to Trash") };
    let (response, _) = run_dialog(window.as_ref(), &title, &message, None, false, &ok_label);
    if response != APP_RESPONSE_OK {
        return None;
    }
    let (result, format) = if remote {
        (file_moves_delete_remote(app, &path), tr("Could not delete “%s”: %s"))
    } else {
        (file_moves_trash(app, &path), tr("Could not move “%s” to the trash: %s"))
    };
    match result {
        Ok(()) => Some(dirname(&path)),
        Err(e) => {
            let msg = g::printf_strs(&format, &[&name, e.message().as_bytes()]);
            show_error(window.as_ref(), &tr_text("Cannot Delete"), &text(&msg));
            None
        }
    }
}
