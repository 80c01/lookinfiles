//! Saving the Jupyter notebook tabs (see ipynb_tab.rs): written to their file
//! shortly after each change; a notebook made in memory (no file yet) is
//! written once a file name is chosen (Ctrl+S, or when it is closed)

use crate::core::app_events::{app_emit, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::AppData;
use crate::core::remote_path::{remote_path_display, remote_path_parse};
use crate::core::vfs::vfs_file_test;
use crate::editor::editor_notebooks::editor_page_set_file;
use crate::editor::file_save::file_save_text;
use crate::gettext::tr_static_cstr;
use crate::glib::Gboolean;
use crate::jupyter::ipynb_doc::ipynb_doc_to_json;
use crate::jupyter::ipynb_tab_private::*;
use crate::jupyter::ipynb_tagbar::ipynb_tagbar_changed;
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_get_widget_for_response, app_dialog_new_empty, app_dialog_run,
                             app_dialog_set_default_response};
use gtk4::glib;
use gtk4::glib::translate::{from_glib_borrow, from_glib_none, Borrowed, ToGlibPtr};
use gtk4::prelude::*;
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;
use std::time::Duration;

type RawWidget = gtk4::ffi::GtkWidget;

const SAVE_DELAY_MS: u64 = 1000;

// AppResponse (dialog.h)
use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_NO, APP_RESPONSE_OK};

fn tr_s(msgid: &'static str) -> String {
    tr_static_cstr(msgid).to_string_lossy().into_owned()
}

/// The translated format with its one %s replaced by s
fn printf_s(msgid: &'static str, s: &str) -> String {
    String::from_utf8_lossy(&crate::glib::printf_s(tr_static_cstr(msgid), s.as_bytes())).into_owned()
}

/// A string of GLib (NULL: empty), freed
///
/// # Safety
/// `s` is NULL or a string of g_malloc().
unsafe fn take_string(s: *mut c_char) -> String {
    let text = String::from_utf8_lossy(crate::glib::cstr(s).unwrap_or_default()).into_owned();
    glib::ffi::g_free(s.cast());
    text
}

/// The notebook as JSON
fn doc_json(t: &IpynbTab) -> Vec<u8> {
    // SAFETY: the tab's notebook, alive as long as the tab; the JSON freed
    unsafe {
        let json = ipynb_doc_to_json(t.doc.get().cast());
        let bytes = crate::glib::cstr(json).unwrap_or_default().to_vec();
        glib::ffi::g_free(json.cast());
        bytes
    }
}

/// A path as shown to the user (a remote one as "<machine>:<path>")
pub(crate) fn path_display(app: *mut AppData, path: &str) -> String {
    let c = crate::glib::cstring(path.as_bytes());
    // SAFETY: app is the application (or NULL), c a C string; the copy freed
    unsafe { take_string(remote_path_display(app, c.as_ptr())) }
}

/// Write the changes now (a notebook without a file: only says so)
pub fn ipynb_tab_save_now(t: &IpynbTab) {
    t.save_source.remove();
    if t.dirty.get() == 0 {
        return;
    }
    let Some(path) = t.path.string() else {
        if t.closed.get() == 0 {
            t.set_status(&tr_s("Not saved yet (Ctrl+S to choose a file)"), false);
        }
        return;
    };
    match file_save_text(path.as_bytes(), &doc_json(t)) {
        Err(e) => {
            let msg = printf_s("Not saved: %s", e.message());
            if t.closed.get() == 0 {
                t.set_status(&msg, true);
            }
            glib::g_log!(glib::LogLevel::Warning, "{}: {}", path, msg);
        }
        Ok(()) => {
            t.dirty.set(0);
            if t.closed.get() == 0 {
                t.set_status(&tr_s("Saved"), false);
            }
        }
    }
}

/// The notebook changed: saved shortly
pub fn ipynb_tab_mark_changed(t: &IpynbTab) {
    t.dirty.set(1);
    t.set_status(&tr_s("Modified"), false);
    let weak = t.weak();
    t.save_source.set(glib::timeout_add_local_once(Duration::from_millis(SAVE_DELAY_MS), move || {
        if let Some(t) = weak.upgrade() {
            t.save_source.forget();
            ipynb_tab_save_now(&t);
        }
    }));
    // SAFETY: the tab, alive (borrowed)
    unsafe { ipynb_tagbar_changed(&*(std::ptr::from_ref(t).cast_mut())) };
}

// --- A notebook without a file ---

/// A wrapped label added to bx
pub fn dialog_label(bx: &gtk4::Box, text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_wrap(true);
    label.set_max_width_chars(60);
    label.set_xalign(0.0);
    bx.append(&label);
    label
}

/// The margined box of an AppDialog's content area, for its widgets
pub fn dialog_body(dlg: &crate::widgets::dialog::AppDialog) -> gtk4::Box {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    dlg.content_area().append(&bx);
    bx
}

/// A wrapped label added to box (the callers still on raw widgets)
///
/// # Safety
/// `bx` is a GtkBox, `text` a C string.
pub unsafe extern "C" fn ipynb_dialog_label(bx: *mut RawWidget, text: *const c_char) -> *mut RawWidget {
    let bx: Borrowed<gtk4::Box> = from_glib_borrow(bx.cast::<gtk4::ffi::GtkBox>());
    let text = String::from_utf8_lossy(crate::glib::cstr(text).unwrap_or_default()).into_owned();
    dialog_label(&bx, &text).upcast_ref::<gtk4::Widget>().to_glib_none().0
}

/// The margined box of an AppDialog's content area, for its widgets
///
/// # Safety
/// `dlg` is an AppDialog.
pub unsafe extern "C" fn ipynb_dialog_body(dlg: *mut RawWidget) -> *mut RawWidget {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    let area: Borrowed<gtk4::Box> = from_glib_borrow(app_dialog_get_content_area(dlg.cast()).cast::<gtk4::ffi::GtkBox>());
    area.append(&bx);
    bx.upcast_ref::<gtk4::Widget>().to_glib_none().0
}

/// An AppDialog of the tab's window, with its buttons and the response to
/// Enter: shown by run(), destroyed when dropped
struct Dialog(*mut RawWidget);

impl Dialog {
    fn new(t: &IpynbTab, title: &str, buttons: &[(&str, c_int)], default: c_int) -> Dialog {
        let title = crate::glib::cstring(title.as_bytes());
        // SAFETY: the application's window; C strings
        unsafe {
            let dlg = app_dialog_new_empty(title.as_ptr(), (*t.app()).window);
            for &(label, response) in buttons {
                let label = crate::glib::cstring(label.as_bytes());
                app_dialog_add_button(dlg.cast(), label.as_ptr(), response);
            }
            app_dialog_set_default_response(dlg.cast(), default);
            Dialog(dlg)
        }
    }

    /// The box for its widgets
    fn body(&self) -> gtk4::Box {
        // SAFETY: a live AppDialog; the box held by it
        unsafe { from_glib_none(ipynb_dialog_body(self.0).cast::<gtk4::ffi::GtkBox>()) }
    }

    /// Shown until a response, focus (else the button of response) focused
    fn run(&self, focus: Option<&gtk4::Widget>, button: c_int) -> c_int {
        // SAFETY: a live AppDialog; a widget of it
        unsafe {
            let focus = match focus {
                Some(w) => w.to_glib_none().0,
                None => app_dialog_get_widget_for_response(self.0.cast(), button),
            };
            app_dialog_run(self.0.cast(), focus)
        }
    }
}

impl Drop for Dialog {
    fn drop(&mut self) {
        // SAFETY: the AppDialog made by new(), destroyed once
        unsafe { app_dialog_destroy(self.0.cast()) }
    }
}

/// The file typed for the notebook: ~ and a relative name from its
/// directory, "<machine>:<path>" on a connected machine, .ipynb added when
/// missing; None when empty, Err when out of a machine's mounted folder
fn typed_path(t: &IpynbTab, text: &str) -> Result<Option<String>, ()> {
    let name = text.trim_matches(|c: char| c.is_ascii_whitespace());
    if name.is_empty() {
        return Ok(None);
    }
    let c = crate::glib::cstring(name.as_bytes());
    // SAFETY: the application, a C string, a string location; the string
    // of GLib taken
    let remote = unsafe {
        let mut full: *mut c_char = null_mut();
        if remote_path_parse(t.app(), c.as_ptr(), &mut full) == 0 {
            None
        } else if full.is_null() {
            Some(None)
        } else {
            Some(Some(take_string(full)))
        }
    };
    let mut full = if let Some(remote) = remote {
        remote.ok_or(())?
    } else if name == "~" || name.starts_with("~/") {
        let home = glib::home_dir();
        let rest = name[1..].trim_start_matches('/');
        if rest.is_empty() { home } else { home.join(rest) }.to_string_lossy().into_owned()
    } else if std::path::Path::new(name).is_absolute() {
        name.to_string()
    } else {
        std::path::Path::new(&t.dir.string().unwrap_or_default()).join(name).to_string_lossy().into_owned()
    };
    if !full.to_ascii_lowercase().ends_with(".ipynb") {
        full.push_str(".ipynb");
    }
    Ok(Some(full))
}

/// Replace the file at path? (Enter: no)
fn confirm_replace(t: &IpynbTab, path: &str) -> bool {
    let dlg = Dialog::new(t, &tr_s("Replace File"),
                          &[(&tr_s("_Cancel"), APP_RESPONSE_CANCEL), (&tr_s("_Replace"), APP_RESPONSE_OK)], APP_RESPONSE_CANCEL);
    dialog_label(&dlg.body(), &printf_s("%s already exists. Replace it?", &path_display(t.app(), path)));
    dlg.run(None, APP_RESPONSE_CANCEL) == APP_RESPONSE_OK
}

/// The tab edits the file at path from now on
fn set_path(t: &IpynbTab, path: &str) {
    let p = std::path::Path::new(path);
    // As g_path_get_basename() and g_path_get_dirname()
    let name = p.file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
    let dir = match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_string_lossy().into_owned(),
        _ if path.starts_with('/') => "/".to_string(),
        _ => ".".to_string(),
    };
    t.name.put(Some(&name));
    t.dir.put(Some(&dir));
    t.path.put(Some(path));
    if let Some(label) = t.label_text.opt() {
        label.set_text(&name);
        label.set_width_chars(name.chars().count().min(IPYNB_TAB_MAX_CHARS as usize) as i32);
    }
    if let Some(tab_label) = t.tab_label.opt() {
        tab_label.set_tooltip_text(Some(&path_display(t.app(), path)));
    }
    let c = crate::glib::cstring(path.as_bytes());
    // SAFETY: the page (live while the tab saves), a C string
    unsafe { editor_page_set_file(t.root.get(), c.as_ptr()) };
}

/// Ask for a file name and write the notebook there; the tab edits that file
/// from then on. False when cancelled.
pub fn ipynb_save_as(t: &IpynbTab) -> bool {
    if t.closed.get() != 0 {
        return false;
    }
    let local = std::path::Path::new(&t.dir.string().unwrap_or_default())
        .join(t.name.string().unwrap_or_default())
        .to_string_lossy()
        .into_owned();
    let mut text = path_display(t.app(), &local);
    let mut problem: Option<String> = None;
    loop {
        let dlg = Dialog::new(t, &tr_s("Save Notebook"),
                              &[(&tr_s("_Cancel"), APP_RESPONSE_CANCEL), (&tr_s("_Save"), APP_RESPONSE_OK)], APP_RESPONSE_OK);
        let bx = dlg.body();
        dialog_label(&bx, &tr_s("File name (from the notebook's folder):"));
        let entry = gtk4::Entry::new();
        entry.set_text(&text);
        entry.set_activates_default(true);
        entry.set_size_request(360, -1);
        bx.append(&entry);
        if let Some(p) = problem.take() {
            dialog_label(&bx, &p).add_css_class("error");
        }
        let response = dlg.run(Some(entry.upcast_ref()), APP_RESPONSE_OK);
        text = entry.text().to_string();
        drop(dlg);
        if response != APP_RESPONSE_OK || t.closed.get() != 0 {
            return false;
        }

        let typed = typed_path(t, &text);
        let Ok(path) = typed else {
            problem = Some(tr_s("Only the folder opened on the remote machine can be used."));
            continue;
        };
        let Some(path) = path else {
            problem = Some(tr_s("Type a file name."));
            continue;
        };
        let shown = path_display(t.app(), &path);
        let c = crate::glib::cstring(path.as_bytes());
        // SAFETY: the application, a C string
        let open = unsafe { ipynb_tab_find(t.app(), c.as_ptr()) };
        if !open.is_null() && !std::ptr::eq(open, t) {
            problem = Some(printf_s("%s is open in another tab.", &shown));
        } else if vfs_file_test(path.as_bytes(), glib::ffi::G_FILE_TEST_IS_DIR as c_int) {
            problem = Some(printf_s("%s is a folder.", &shown));
        } else if !vfs_file_test(path.as_bytes(), glib::ffi::G_FILE_TEST_EXISTS as c_int) || confirm_replace(t, &path) {
            match file_save_text(path.as_bytes(), &doc_json(t)) {
                Ok(()) => {
                    set_path(t, &path);
                    t.dirty.set(0);
                    t.set_status(&tr_s("Saved"), false);
                    // SAFETY: the application
                    unsafe { app_emit(t.app(), APP_EVENT_FILES_CHANGED) };
                    return true;
                }
                Err(e) => problem = Some(printf_s("Not saved: %s", e.message())),
            }
        }
        // problem None: not replaced, asked again
    }
}

/// Before closing: a notebook without a file and with changes asks to save
/// them (Save As), drop them, or stay open (false)
pub fn ipynb_save_may_close(t: &IpynbTab) -> bool {
    if t.closed.get() != 0 || !t.path.is_none() || t.dirty.get() == 0 {
        return true;
    }
    let dlg = Dialog::new(t, &tr_s("Unsaved Notebook"),
                          &[(&tr_s("_Cancel"), APP_RESPONSE_CANCEL),
                            (&tr_s("Close _Without Saving"), APP_RESPONSE_NO),
                            (&tr_s("_Save…"), APP_RESPONSE_OK)],
                          // Destructive choice: Enter keeps the notebook
                          APP_RESPONSE_CANCEL);
    dialog_label(&dlg.body(), &printf_s("%s has never been saved. Save it before closing?", &t.name.string().unwrap_or_default()));
    let response = dlg.run(None, APP_RESPONSE_CANCEL);
    drop(dlg);
    if response == APP_RESPONSE_OK {
        return ipynb_save_as(t);
    }
    if response != APP_RESPONSE_NO {
        return false;
    }
    t.dirty.set(0); // given up
    true
}

/// Whether the app may quit: every notebook without a file asked first
///
/// # Safety
/// `app` is NULL or the AppData.
pub unsafe extern "C" fn ipynb_tab_confirm_quit(app: *mut AppData) -> Gboolean {
    let mut i = 0;
    while !app.is_null() && !(*app).ipynb_pages.is_null() && i < (*(*app).ipynb_pages).len {
        let page: Borrowed<gtk4::Widget> = from_glib_borrow(*(*(*app).ipynb_pages).pdata.add(i as usize) as *mut RawWidget);
        if let Some(t) = tab_of_widget(&page) {
            if !ipynb_save_may_close(&t) {
                return 0;
            }
        }
        i += 1;
    }
    1
}
