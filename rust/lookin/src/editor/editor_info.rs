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
use crate::gettext::tr;
use crate::git::git_utils::{find_git_root, git_read_branch};
use crate::glib::{cstr, Gboolean, FALSE, TRUE};
use crate::gtk_glue::{borrow_c, rust_data, set_rust_data};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint};
use std::rc::Rc;

const PLACE_KEY: &str = "editor-info-place";

use crate::code::lsp_protocol::{LSP_SEVERITY_ERROR, LSP_SEVERITY_WARNING};

/// What the bar of an editor tab tells about its file (None: unknown)
#[derive(Default)]
pub struct EditorInfo {
    pub branch: Option<Vec<u8>>,
    pub relpath: Option<Vec<u8>>,
    pub language: Option<Vec<u8>>,
    pub language_id: Option<Vec<u8>>,
    pub backend: Option<Vec<u8>>,
    pub server: bool,
    pub errors: c_uint,
    pub warnings: c_uint,
}

/// Branch and relative path of a file, read once per path
struct FilePlace {
    path: Option<Vec<u8>>,
    branch: Option<Vec<u8>>,
    relpath: Option<Vec<u8>>,
}

/// The place of a view's file, until forgotten
type PlaceCell = RefCell<Option<Rc<FilePlace>>>;

/// path below dir ("src/main.c"), None when it is not inside dir
fn path_below(path: &[u8], dir: Option<&[u8]>) -> Option<Vec<u8>> {
    let d = dir?;
    let mut len = d.len();
    while len > 1 && d[len - 1] == b'/' {
        len -= 1;
    }
    if len == 0 || path.len() < len || path[..len] != d[..len] || path.get(len) != Some(&b'/') {
        return None;
    }
    Some(path[len + 1..].to_vec())
}

unsafe fn file_place_new(app: *mut AppData, tab: *mut EditorTab) -> FilePlace {
    let path = cstr((*tab).path).map(<[u8]>::to_vec);
    let Some(p) = path.clone().filter(|_| (*tab).is_buffer == 0) else {
        return FilePlace { path, branch: None, relpath: Some(cstr((*tab).name).unwrap_or_default().to_vec()) };
    };
    let dir = crate::glib::dirname(&p);
    let root = find_git_root(&dir);
    let branch = git_read_branch(&dir);
    let mut relpath = path_below(&p, root.as_deref());
    if relpath.is_none() {
        relpath = path_below(&p, cstr((*app).base_dir));
    }
    if relpath.is_none() {
        let home = crate::glib::path_bytes(&gtk4::glib::home_dir()).into_owned();
        relpath = Some(match path_below(&p, Some(&home)) {
            Some(below) => [b"~/".as_slice(), &below].concat(),
            None => p.clone(),
        });
    }
    FilePlace { path, branch, relpath }
}

unsafe fn file_place(app: *mut AppData, tab: *mut EditorTab) -> Rc<FilePlace> {
    let view = borrow_c((*tab).view);
    let cell = rust_data::<_, PlaceCell>(&*view, PLACE_KEY).unwrap_or_else(|| {
        let cell = Rc::new(RefCell::new(None));
        set_rust_data(&*view, PLACE_KEY, cell.clone());
        cell
    });
    let known = cell.borrow().clone();
    match known {
        Some(p) if p.path.as_deref() == cstr((*tab).path) => p,
        _ => {
            let p = Rc::new(file_place_new(app, tab));
            *cell.borrow_mut() = Some(p.clone());
            p
        }
    }
}

/// Read the branch and path of tab again on the next editor_info_get()
/// (the repository changed)
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn editor_info_forget(tab: *mut EditorTab) {
    if !tab.is_null() && !(*tab).view.is_null() {
        if let Some(cell) = rust_data::<_, PlaceCell>(&*borrow_c((*tab).view), PLACE_KEY) {
            *cell.borrow_mut() = None;
        }
    }
}

unsafe fn fill_language(tab: *mut EditorTab, info: &mut EditorInfo) {
    if (*tab).is_buffer != 0 && cstr((*tab).name) == Some(b"*dungeon*") {
        info.language = Some(b"Dungeon".to_vec());
        info.language_id = Some(b"dungeon".to_vec());
        return;
    }
    #[cfg(have_gsv)]
    if !(*tab).buffer.is_null() {
        use sourceview5::prelude::*;
        let buffer: gtk4::glib::translate::Borrowed<gtk4::TextBuffer> = gtk4::glib::translate::from_glib_borrow((*tab).buffer);
        if let Some(lang) = buffer.downcast_ref::<sourceview5::Buffer>().and_then(|b| b.language()) {
            info.language = Some(lang.name().as_bytes().to_vec());
            info.language_id = Some(lang.id().as_bytes().to_vec());
            return;
        }
    }
    let ext = file_extension(cstr((*tab).name).unwrap_or_default());
    if !ext.is_empty() {
        info.language = Some(ext.to_ascii_uppercase());
        info.language_id = Some(ext.to_ascii_lowercase());
    } else {
        info.language = Some(b"Text".to_vec());
        info.language_id = Some(b"text".to_vec());
    }
}

/// What the bar of tab tells (the branch and path are read once per file,
/// until editor_info_forget())
///
/// # Safety
/// `app` and `tab` are NULL or the application and one of its tabs.
pub unsafe fn editor_info_get(app: *mut AppData, tab: *mut EditorTab) -> EditorInfo {
    let mut info = EditorInfo::default();
    if app.is_null() || tab.is_null() || (*tab).view.is_null() {
        return info;
    }
    let place = file_place(app, tab);
    info.branch = place.branch.clone();
    info.relpath = place.relpath.clone();
    fill_language(tab, &mut info);
    info.backend = crate::glib::take(code_intel_server_status(app, tab, &mut info.errors, &mut info.warnings));
    info.server = info.backend.is_some();
    if info.backend.is_none() {
        info.backend = cstr(code_nav_backend_label(tab)).map(<[u8]>::to_vec);
    }
    info
}

/// Clear diagnostic colour CSS classes from a mode status / echo label
pub fn editor_info_clear_diag_classes(label: &gtk4::Widget) {
    label.remove_css_class("editor-diag-error");
    label.remove_css_class("editor-diag-warning");
    label.remove_css_class("editor-diag-info");
    label.set_tooltip_text(None);
}

/// Show the most severe diagnostic on 0-based line_zero in target (styled
/// per tab->mode), or clear back to clear_text when *shown was TRUE and the
/// line is now clean.
///
/// # Safety
/// `app` is the application, `tab` NULL or one of its tabs.
pub unsafe fn editor_info_update_line_diag(app: *mut AppData, tab: *mut EditorTab, target: Option<&gtk4::Label>, clear_text: &str,
                                           line_zero: c_int, shown: Option<&mut Gboolean>) {
    let (Some(target), Some(shown), false) = (target, shown, tab.is_null()) else { return };
    let mut sev: c_int = LSP_SEVERITY_ERROR;
    let Some(diag) = crate::glib::take(code_diag_line(app, tab, line_zero, &mut sev)) else {
        if *shown != 0 {
            editor_info_clear_diag_classes(target.upcast_ref());
            target.set_text(clear_text);
            *shown = FALSE;
        }
        return;
    };
    let pfx: String = if (*tab).mode == EDITOR_MODE_EMACS || (*tab).mode == EDITOR_MODE_ORGMODE {
        "Flymake: ".into()
    } else if (*tab).mode == EDITOR_MODE_VIM {
        match sev {
            LSP_SEVERITY_ERROR => "E: ",
            LSP_SEVERITY_WARNING => "W: ",
            _ => "I: ",
        }
        .into()
    } else {
        match sev {
            LSP_SEVERITY_ERROR => tr("Error: "),
            LSP_SEVERITY_WARNING => tr("Warning: "),
            _ => tr("Info: "),
        }
        .to_string_lossy()
        .into_owned()
    };
    let full = pfx + &String::from_utf8_lossy(&diag);
    editor_info_clear_diag_classes(target.upcast_ref());
    target.remove_css_class("vim-message-error");
    target.add_css_class(match sev {
        LSP_SEVERITY_ERROR => "editor-diag-error",
        LSP_SEVERITY_WARNING => "editor-diag-warning",
        _ => "editor-diag-info",
    });
    target.set_text(&full);
    target.set_tooltip_text(Some(&full));
    *shown = TRUE;
}
