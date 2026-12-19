//! What the bar of an editor tab tells about its file
//! (editor/editor_info.rs): git branch, relative path, language, code
//! navigation backend, diagnostics. Each mode (editor_modes) shows it in
//! its own style.

use crate::code::code_intel::code_intel_server_status;
use crate::code::code_diag::code_diag_line;
use crate::code::code_nav::code_nav_backend_label;
use crate::core::app_types::{AppData, EditorTab};
use crate::core::file_types::file_extension;
use crate::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use crate::gettext::tr_static;
use crate::git::git_utils::{find_git_root, git_read_branch};
use crate::glib::{cstr, strdup, Gboolean, FALSE, TRUE};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

const PLACE_KEY: &CStr = c"editor-info-place";

use crate::code::lsp_protocol::{LSP_SEVERITY_ERROR, LSP_SEVERITY_WARNING};

/// EditorInfo
#[repr(C)]
pub struct EditorInfo {
    pub branch: *mut c_char,
    pub relpath: *mut c_char,
    pub language: *mut c_char,
    pub language_id: *mut c_char,
    pub backend: *mut c_char,
    pub server: Gboolean,
    pub errors: c_uint,
    pub warnings: c_uint,
}

/// Branch and relative path of a file, read once per path
struct FilePlace {
    path: *mut c_char,
    branch: *mut c_char,
    relpath: *mut c_char,
}

unsafe extern "C" fn file_place_free(data: *mut c_void) {
    let p = Box::from_raw(data as *mut FilePlace);
    glib::g_free(p.path.cast());
    glib::g_free(p.branch.cast());
    glib::g_free(p.relpath.cast());
}

/// path below dir ("src/main.c"), NULL when it is not inside dir
unsafe fn path_below(path: *const c_char, dir: *const c_char) -> *mut c_char {
    let Some(d) = cstr(dir) else { return null_mut() };
    let p = CStr::from_ptr(path).to_bytes();
    let mut len = d.len();
    while len > 1 && d[len - 1] == b'/' {
        len -= 1;
    }
    if len == 0 || p.len() < len || p[..len] != d[..len] || p.get(len) != Some(&b'/') {
        return null_mut();
    }
    strdup(&p[len + 1..])
}

unsafe fn file_place_new(app: *mut AppData, tab: *mut EditorTab) -> *mut FilePlace {
    let p = Box::into_raw(Box::new(FilePlace { path: glib::g_strdup((*tab).path), branch: null_mut(), relpath: null_mut() }));
    if (*tab).path.is_null() || (*tab).is_buffer != 0 {
        (*p).relpath = glib::g_strdup(if (*tab).name.is_null() { c"".as_ptr() } else { (*tab).name });
        return p;
    }
    let dir = glib::g_path_get_dirname((*tab).path);
    let root = find_git_root(crate::glib::cstr(dir).unwrap_or_default()).map_or(std::ptr::null_mut(), |r| crate::glib::strdup(&r));
    (*p).branch = git_read_branch(crate::glib::cstr(dir).unwrap_or_default()).map_or(null_mut(), |b| crate::glib::strdup(&b));
    glib::g_free(dir.cast());
    (*p).relpath = path_below((*tab).path, root);
    glib::g_free(root.cast());
    if (*p).relpath.is_null() {
        (*p).relpath = path_below((*tab).path, (*app).base_dir);
    }
    if (*p).relpath.is_null() {
        let home = path_below((*tab).path, glib::g_get_home_dir());
        (*p).relpath = if home.is_null() {
            glib::g_strdup((*tab).path)
        } else {
            glib::g_strconcat(c"~/".as_ptr(), home, null::<c_char>())
        };
        glib::g_free(home.cast());
    }
    p
}

unsafe fn file_place(app: *mut AppData, tab: *mut EditorTab) -> *const FilePlace {
    let mut p = gobject::g_object_get_data((*tab).view.cast(), PLACE_KEY.as_ptr()) as *mut FilePlace;
    if p.is_null() || glib::g_strcmp0((*p).path, (*tab).path) != 0 {
        p = file_place_new(app, tab);
        gobject::g_object_set_data_full((*tab).view.cast(), PLACE_KEY.as_ptr(), p.cast(), Some(file_place_free));
    }
    p
}

/// Read the branch and path of tab again on the next editor_info_get()
/// (the repository changed)
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_info_forget(tab: *mut EditorTab) {
    if !tab.is_null() && !(*tab).view.is_null() {
        gobject::g_object_set_data((*tab).view.cast(), PLACE_KEY.as_ptr(), null_mut());
    }
}

#[cfg(have_gsv)]
extern "C" {
    fn gtk_source_buffer_get_type() -> glib::GType;
    fn gtk_source_buffer_get_language(buffer: *mut c_void) -> *mut c_void;
    fn gtk_source_language_get_name(language: *mut c_void) -> *const c_char;
    fn gtk_source_language_get_id(language: *mut c_void) -> *const c_char;
}

unsafe fn fill_language(tab: *mut EditorTab, info: &mut EditorInfo) {
    if (*tab).is_buffer != 0 && cstr((*tab).name) == Some(b"*dungeon*") {
        info.language = strdup(b"Dungeon");
        info.language_id = strdup(b"dungeon");
        return;
    }
    #[cfg(have_gsv)]
    if gobject::g_type_check_instance_is_a((*tab).buffer.cast(), gtk_source_buffer_get_type()) != 0 {
        let lang = gtk_source_buffer_get_language((*tab).buffer.cast());
        if !lang.is_null() {
            info.language = glib::g_strdup(gtk_source_language_get_name(lang));
            info.language_id = glib::g_strdup(gtk_source_language_get_id(lang));
            return;
        }
    }
    let ext = file_extension(cstr((*tab).name).unwrap_or_default());
    if !ext.is_empty() {
        info.language = strdup(&ext.to_ascii_uppercase());
        info.language_id = strdup(&ext.to_ascii_lowercase());
    } else {
        info.language = strdup(b"Text");
        info.language_id = strdup(b"text");
    }
}

/// Fill info for tab (the branch and path are read once per file, until
/// editor_info_forget()); free with editor_info_clear()
///
/// # Safety
/// `app` and `tab` are NULL or the application and one of its tabs; `info`
/// is writable.
pub unsafe extern "C" fn editor_info_get(app: *mut AppData, tab: *mut EditorTab, info: *mut EditorInfo) {
    std::ptr::write_bytes(info, 0, 1);
    if app.is_null() || tab.is_null() || (*tab).view.is_null() {
        return;
    }
    let info = &mut *info;
    let place = file_place(app, tab);
    info.branch = glib::g_strdup((*place).branch);
    info.relpath = glib::g_strdup((*place).relpath);
    fill_language(tab, info);
    info.backend = code_intel_server_status(app, tab, &mut info.errors, &mut info.warnings);
    info.server = (!info.backend.is_null()) as Gboolean;
    if info.backend.is_null() {
        info.backend = glib::g_strdup(code_nav_backend_label(tab));
    }
}

/// # Safety
/// `info` is filled by editor_info_get() or zeroed.
pub unsafe extern "C" fn editor_info_clear(info: *mut EditorInfo) {
    let i = &mut *info;
    glib::g_free(i.branch.cast());
    glib::g_free(i.relpath.cast());
    glib::g_free(i.language.cast());
    glib::g_free(i.language_id.cast());
    glib::g_free(i.backend.cast());
    std::ptr::write_bytes(info, 0, 1);
}

/// Clear diagnostic colour CSS classes from a mode status / echo label
///
/// # Safety
/// `label` is NULL or a widget.
pub unsafe extern "C" fn editor_info_clear_diag_classes(label: *mut gtk::GtkWidget) {
    if label.is_null() {
        return;
    }
    gtk::gtk_widget_remove_css_class(label, c"editor-diag-error".as_ptr());
    gtk::gtk_widget_remove_css_class(label, c"editor-diag-warning".as_ptr());
    gtk::gtk_widget_remove_css_class(label, c"editor-diag-info".as_ptr());
    gtk::gtk_widget_set_tooltip_text(label, null());
}

/// Show the most severe diagnostic on 0-based line_zero in target (styled
/// per tab->mode), or clear back to clear_text when *shown was TRUE and the
/// line is now clean.
///
/// # Safety
/// `app` is the application, `tab` NULL or one of its tabs, `target` NULL
/// or a label, `clear_text` NULL or a C string, `shown` NULL or writable.
pub unsafe extern "C" fn editor_info_update_line_diag(app: *mut AppData, tab: *mut EditorTab, target: *mut gtk::GtkWidget,
                                                      clear_text: *const c_char, line_zero: c_int, shown: *mut Gboolean) {
    if target.is_null() || tab.is_null() || shown.is_null() {
        return;
    }
    let mut sev: c_int = LSP_SEVERITY_ERROR;
    let diag = code_diag_line(app, tab, line_zero, &mut sev);
    if diag.is_null() {
        if *shown != 0 {
            editor_info_clear_diag_classes(target);
            gtk::gtk_label_set_text(target.cast(), if clear_text.is_null() { c"".as_ptr() } else { clear_text });
            *shown = FALSE;
        }
        return;
    }
    let pfx: *const c_char = if (*tab).mode == EDITOR_MODE_EMACS || (*tab).mode == EDITOR_MODE_ORGMODE {
        c"Flymake: ".as_ptr()
    } else if (*tab).mode == EDITOR_MODE_VIM {
        match sev {
            LSP_SEVERITY_ERROR => c"E: ".as_ptr(),
            LSP_SEVERITY_WARNING => c"W: ".as_ptr(),
            _ => c"I: ".as_ptr(),
        }
    } else {
        match sev {
            LSP_SEVERITY_ERROR => tr_static("Error: "),
            LSP_SEVERITY_WARNING => tr_static("Warning: "),
            _ => tr_static("Info: "),
        }
    };
    let full = glib::g_strconcat(pfx, diag, null::<c_char>());
    editor_info_clear_diag_classes(target);
    gtk::gtk_widget_remove_css_class(target, c"vim-message-error".as_ptr());
    gtk::gtk_widget_add_css_class(target, match sev {
        LSP_SEVERITY_ERROR => c"editor-diag-error".as_ptr(),
        LSP_SEVERITY_WARNING => c"editor-diag-warning".as_ptr(),
        _ => c"editor-diag-info".as_ptr(),
    });
    gtk::gtk_label_set_text(target.cast(), full);
    gtk::gtk_widget_set_tooltip_text(target, full);
    *shown = TRUE;
    glib::g_free(full.cast());
    glib::g_free(diag.cast());
}
