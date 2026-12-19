//! Saving the Jupyter notebook tabs (see ipynb_tab.rs): written to their file
//! shortly after each change; a notebook made in memory (no file yet) is
//! written once a file name is chosen (Ctrl+S, or when it is closed)
//!
//! Written on the C API of GTK, as the C was.

use crate::editor::editor_notebooks::editor_page_set_file;
use crate::core::remote_path::{remote_path_display, remote_path_parse};
use crate::core::app_events::{app_emit, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::AppData;
use crate::core::vfs::vfs_file_test;
use crate::editor::file_save::file_save_text;
use crate::gettext::tr_static;
use crate::glib::Gboolean;
use crate::jupyter::ipynb_doc::{ipynb_doc_to_json, IpynbDoc};
use crate::jupyter::ipynb_tab_private::*;
use crate::jupyter::ipynb_tagbar::ipynb_tagbar_changed;
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_get_widget_for_response, app_dialog_new_empty, app_dialog_run,
                             app_dialog_set_default_response};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;

const SAVE_DELAY_MS: c_uint = 1000;
const LOG_LEVEL_WARNING: c_int = gtk4::glib::ffi::G_LOG_LEVEL_WARNING as c_int;

extern "C" {
    fn g_log(domain: *const c_char, level: c_int, format: *const c_char, ...);
}

// AppResponse (dialog.h)
use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_NO, APP_RESPONSE_OK};

unsafe fn doc(t: *mut IpynbTab) -> *mut IpynbDoc {
    (*t).doc.get().cast()
}

/// g_strdup_printf(format, s) with one string
unsafe fn printf_s(format: *const c_char, s: *const c_char) -> *mut c_char {
    crate::glib::g_strdup_printf(format, s)
}

/// file_save_text() of a C path and text; the error's message
unsafe fn save_json(path: *const c_char, json: *const c_char) -> Result<(), CString> {
    match crate::glib::cstr(path).zip(crate::glib::cstr(json)) {
        Some((p, t)) => file_save_text(p, t).map_err(|e| crate::glib::cstring(e.message().as_bytes())),
        None => Err(CString::default()),
    }
}

/// Write the changes now (a notebook without a file: only says so)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe extern "C" fn ipynb_tab_save_now(t: *mut IpynbTab) {
    if (*t).save_source.get() != 0 {
        gl::g_source_remove((*t).save_source.get());
        (*t).save_source.set(0);
    }
    if (*t).dirty.get() == 0 {
        return;
    }
    if (*t).path.get().is_null() {
        if (*t).closed.get() == 0 {
            ipynb_tab_set_status(t, tr_static("Not saved yet (Ctrl+S to choose a file)"), 0);
        }
        return;
    }
    let json = ipynb_doc_to_json(doc(t));
    let saved = save_json((*t).path.get(), json);
    if let Err(message) = &saved {
        let msg = printf_s(tr_static("Not saved: %s"), message.as_ptr());
        if (*t).closed.get() == 0 {
            ipynb_tab_set_status(t, msg, 1);
        }
        g_log(null(), LOG_LEVEL_WARNING, c"%s: %s".as_ptr(), (*t).path.get(), msg);
        gl::g_free(msg.cast());
    } else {
        (*t).dirty.set(0);
        if (*t).closed.get() == 0 {
            ipynb_tab_set_status(t, tr_static("Saved"), 0);
        }
    }
    gl::g_free(json.cast());
}

unsafe extern "C" fn on_save_timeout(data: *mut c_void) -> Gboolean {
    let t = data as *mut IpynbTab;
    (*t).save_source.set(0);
    ipynb_tab_save_now(t);
    gl::G_SOURCE_REMOVE
}

/// The notebook changed: saved shortly
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe extern "C" fn ipynb_tab_mark_changed(t: *mut IpynbTab) {
    (*t).dirty.set(1);
    ipynb_tab_set_status(t, tr_static("Modified"), 0);
    if (*t).save_source.get() != 0 {
        gl::g_source_remove((*t).save_source.get());
    }
    (*t).save_source.set(gl::g_timeout_add(SAVE_DELAY_MS, Some(on_save_timeout), t.cast()));
    ipynb_tagbar_changed(t);
}

// --- A notebook without a file ---

/// A wrapped label added to box
///
/// # Safety
/// `bx` is a GtkBox, `text` a C string.
pub unsafe extern "C" fn ipynb_dialog_label(bx: *mut Widget, text: *const c_char) -> *mut Widget {
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_wrap(label.cast(), 1);
    gtk::gtk_label_set_max_width_chars(label.cast(), 60);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_box_append(bx.cast(), label);
    label
}

/// The margined box of an AppDialog's content area, for its widgets
///
/// # Safety
/// `dlg` is an AppDialog.
pub unsafe extern "C" fn ipynb_dialog_body(dlg: *mut Widget) -> *mut Widget {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 6);
    gtk::gtk_widget_set_margin_top(bx, 14);
    gtk::gtk_widget_set_margin_bottom(bx, 14);
    gtk::gtk_widget_set_margin_start(bx, 16);
    gtk::gtk_widget_set_margin_end(bx, 16);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), bx);
    bx
}

/// app_dialog_new() with its buttons
unsafe fn dialog_new(title: *const c_char, parent: *mut gtk::GtkWindow, buttons: &[(*const c_char, c_int)]) -> *mut Widget {
    let dlg = app_dialog_new_empty(title, parent);
    for &(label, response) in buttons {
        app_dialog_add_button(dlg.cast(), label, response);
    }
    dlg
}

/// The file typed for the notebook: ~ and a relative name from its
/// directory, "<machine>:<path>" on a connected machine, .ipynb added when
/// missing; NULL when empty or (*outside TRUE) out of a machine's mounted folder
unsafe fn typed_path(t: *mut IpynbTab, text: *const c_char, outside: &mut bool) -> *mut c_char {
    *outside = false;
    let name = gl::g_strchomp(gl::g_strchug(gl::g_strdup(text)));
    if *name == 0 {
        gl::g_free(name.cast());
        return null_mut();
    }
    let mut full: *mut c_char = null_mut();
    if remote_path_parse((*t).app.get(), name, &mut full) != 0 {
        gl::g_free(name.cast());
        if full.is_null() {
            *outside = true;
            return null_mut();
        }
    } else {
        let bytes = CStr::from_ptr(name).to_bytes();
        full = if bytes[0] == b'~' && (bytes.len() == 1 || bytes[1] == b'/') {
            gl::g_build_filename(gl::g_get_home_dir(), name.add(1), null::<c_char>())
        } else if gl::g_path_is_absolute(name) != 0 {
            gl::g_strdup(name)
        } else {
            gl::g_build_filename((*t).dir.get(), name, null::<c_char>())
        };
        gl::g_free(name.cast());
    }
    let lower = gl::g_ascii_strdown(full, -1);
    if gl::g_str_has_suffix(lower, c".ipynb".as_ptr()) == 0 {
        let with_ext = gl::g_strconcat(full, c".ipynb".as_ptr(), null::<c_char>());
        gl::g_free(full.cast());
        full = with_ext;
    }
    gl::g_free(lower.cast());
    full
}

/// Replace the file at path? (Enter: no)
unsafe fn confirm_replace(t: *mut IpynbTab, path: *const c_char) -> bool {
    let dlg = dialog_new(tr_static("Replace File"), (*(*t).app.get()).window,
                         &[(tr_static("_Cancel"), APP_RESPONSE_CANCEL), (tr_static("_Replace"), APP_RESPONSE_OK)]);
    let shown = remote_path_display((*t).app.get(), path);
    let message = printf_s(tr_static("%s already exists. Replace it?"), shown);
    gl::g_free(shown.cast());
    ipynb_dialog_label(ipynb_dialog_body(dlg), message);
    gl::g_free(message.cast());
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_CANCEL);
    let response = app_dialog_run(dlg.cast(), app_dialog_get_widget_for_response(dlg.cast(), APP_RESPONSE_CANCEL));
    app_dialog_destroy(dlg.cast());
    response == APP_RESPONSE_OK
}

/// The tab edits the file at path from now on
unsafe fn set_path(t: *mut IpynbTab, path: *const c_char) {
    gl::g_free((*t).path.get().cast());
    (*t).path.set(gl::g_strdup(path));
    gl::g_free((*t).name.get().cast());
    (*t).name.set(gl::g_path_get_basename(path));
    gl::g_free((*t).dir.get().cast());
    (*t).dir.set(gl::g_path_get_dirname(path));
    gtk::gtk_label_set_text((*t).label_text.get().cast(), (*t).name.get());
    let chars = gl::g_utf8_strlen((*t).name.get(), -1).min(IPYNB_TAB_MAX_CHARS as std::ffi::c_long);
    gtk::gtk_label_set_width_chars((*t).label_text.get().cast(), chars as c_int);
    let shown = remote_path_display((*t).app.get(), (*t).path.get());
    gtk::gtk_widget_set_tooltip_text((*t).tab_label.get(), shown);
    gl::g_free(shown.cast());
    editor_page_set_file((*t).root.get(), (*t).path.get());
}

/// Ask for a file name and write the notebook there; the tab edits that file
/// from then on. FALSE when cancelled.
///
/// # Safety
/// `t` is NULL or a notebook tab.
pub unsafe extern "C" fn ipynb_save_as(t: *mut IpynbTab) -> Gboolean {
    if t.is_null() || (*t).closed.get() != 0 {
        return 0;
    }
    let local = gl::g_build_filename((*t).dir.get(), (*t).name.get(), null::<c_char>());
    let mut text = remote_path_display((*t).app.get(), local);
    gl::g_free(local.cast());
    let mut problem: *mut c_char = null_mut();
    let mut saved = false;
    loop {
        let dlg = dialog_new(tr_static("Save Notebook"), (*(*t).app.get()).window,
                             &[(tr_static("_Cancel"), APP_RESPONSE_CANCEL), (tr_static("_Save"), APP_RESPONSE_OK)]);
        app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
        let bx = ipynb_dialog_body(dlg);
        ipynb_dialog_label(bx, tr_static("File name (from the notebook's folder):"));
        let entry = gtk::gtk_entry_new();
        gtk::gtk_editable_set_text(entry.cast(), text);
        gtk::gtk_entry_set_activates_default(entry.cast(), 1);
        gtk::gtk_widget_set_size_request(entry, 360, -1);
        gtk::gtk_box_append(bx.cast(), entry);
        if !problem.is_null() {
            gtk::gtk_widget_add_css_class(ipynb_dialog_label(bx, problem), c"error".as_ptr());
        }
        let response = app_dialog_run(dlg.cast(), entry);
        gl::g_free(text.cast());
        text = gl::g_strdup(gtk::gtk_editable_get_text(entry.cast()));
        app_dialog_destroy(dlg.cast());
        gl::g_free(problem.cast());
        problem = null_mut();
        if response != APP_RESPONSE_OK || (*t).closed.get() != 0 {
            break;
        }

        let mut outside = false;
        let path = typed_path(t, text, &mut outside);
        let shown = if !path.is_null() { remote_path_display((*t).app.get(), path) } else { null_mut() };
        let open = if !path.is_null() { ipynb_tab_find((*t).app.get(), path) } else { null_mut() };
        if outside {
            problem = gl::g_strdup(tr_static("Only the folder opened on the remote machine can be used."));
        } else if path.is_null() {
            problem = gl::g_strdup(tr_static("Type a file name."));
        } else if !open.is_null() && open != t {
            problem = printf_s(tr_static("%s is open in another tab."), shown);
        } else if vfs_file_test(crate::glib::cstr(path).unwrap_or_default(), gl::G_FILE_TEST_IS_DIR as c_int) {
            problem = printf_s(tr_static("%s is a folder."), shown);
        } else if !vfs_file_test(crate::glib::cstr(path).unwrap_or_default(), gl::G_FILE_TEST_EXISTS as c_int) || confirm_replace(t, path) {
            let json = ipynb_doc_to_json(doc(t));
            match save_json(path, json) {
                Ok(()) => {
                    set_path(t, path);
                    (*t).dirty.set(0);
                    ipynb_tab_set_status(t, tr_static("Saved"), 0);
                    app_emit((*t).app.get(), APP_EVENT_FILES_CHANGED);
                    saved = true;
                }
                Err(message) => problem = printf_s(tr_static("Not saved: %s"), message.as_ptr()),
            }
            gl::g_free(json.cast());
        }
        gl::g_free(shown.cast());
        gl::g_free(path.cast());
        if saved {
            break;
        }
        // problem NULL: not replaced, asked again
    }
    gl::g_free(text.cast());
    gl::g_free(problem.cast());
    saved as Gboolean
}

/// Before closing: a notebook without a file and with changes asks to save
/// them (Save As), drop them, or stay open (FALSE)
///
/// # Safety
/// `t` is NULL or a notebook tab.
pub unsafe extern "C" fn ipynb_save_may_close(t: *mut IpynbTab) -> Gboolean {
    if t.is_null() || (*t).closed.get() != 0 || !(*t).path.get().is_null() || (*t).dirty.get() == 0 {
        return 1;
    }
    let dlg = dialog_new(tr_static("Unsaved Notebook"), (*(*t).app.get()).window,
                         &[(tr_static("_Cancel"), APP_RESPONSE_CANCEL),
                           (tr_static("Close _Without Saving"), APP_RESPONSE_NO),
                           (tr_static("_Save…"), APP_RESPONSE_OK)]);
    let message = printf_s(tr_static("%s has never been saved. Save it before closing?"), (*t).name.get());
    ipynb_dialog_label(ipynb_dialog_body(dlg), message);
    gl::g_free(message.cast());
    // Destructive choice: Enter keeps the notebook
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_CANCEL);
    let response = app_dialog_run(dlg.cast(), app_dialog_get_widget_for_response(dlg.cast(), APP_RESPONSE_CANCEL));
    app_dialog_destroy(dlg.cast());
    if response == APP_RESPONSE_OK {
        return ipynb_save_as(t);
    }
    if response != APP_RESPONSE_NO {
        return 0;
    }
    (*t).dirty.set(0); // given up
    1
}

/// Whether the app may quit: every notebook without a file asked first
///
/// # Safety
/// `app` is NULL or the AppData.
pub unsafe extern "C" fn ipynb_tab_confirm_quit(app: *mut AppData) -> Gboolean {
    let mut i = 0;
    while !app.is_null() && !(*app).ipynb_pages.is_null() && i < (*(*app).ipynb_pages).len {
        let page = *(*(*app).ipynb_pages).pdata.add(i as usize) as *mut Widget;
        if ipynb_save_may_close(ipynb_tab_of(page)) == 0 {
            return 0;
        }
        i += 1;
    }
    1
}
