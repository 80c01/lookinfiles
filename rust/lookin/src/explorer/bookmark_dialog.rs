//! Dialogs of the bookmarks view (explorer/bookmark_dialog.rs) and the
//! target helpers they share with it.

use crate::core::app_types::AppData;
use crate::core::remote_path::remote_path_display;
use crate::explorer::bookmark_icons::bookmark_target_is_uri;
use crate::explorer::folder_suggest::folder_suggest_attach;
use crate::gettext::tr;
use crate::glib::{basename, canonicalize_filename, path_bytes, path_from_bytes, strip};
use crate::notes::notebook_icons::NOTEBOOK_ICONS;
use crate::search::deep_search_store::deep_search_target_id;
use crate::widgets::dialog::AppDialog;
use crate::widgets::icon_picker;
use crate::workspace::session_store::session_target_id;
use gtk4::glib;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use std::cell::Cell;
use std::ffi::{c_int, c_uint, CStr};
use std::rc::Rc;

use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK, APP_RESPONSE_REJECT};

/// What the add / edit dialog shows
pub struct BookmarkDialogSpec<'a> {
    pub title: &'a str,
    pub ok_label: &'a str,
    pub is_folder: bool,
    pub allow_remove: bool,
    pub name: Option<&'a [u8]>,
    pub target: Option<&'a [u8]>,
    /// folders: the icon selected
    pub icon: Option<&'static CStr>,
    /// The entries of the folder drop-down
    pub folders: &'a [String],
    /// The folder selected in it
    pub folder: c_uint,
}

/// What the add / edit dialog gives on OK
pub struct BookmarkDialogOut {
    pub name: Vec<u8>,
    /// None for a folder
    pub target: Option<Vec<u8>>,
    /// None for a link
    pub icon: Option<&'static CStr>,
    /// The index chosen in the folder drop-down
    pub folder: c_uint,
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

fn home_dir() -> Vec<u8> {
    path_bytes(&glib::home_dir()).into_owned()
}

/// "~/..." for paths under the home directory, unchanged otherwise
pub fn bookmark_display_location(target: Option<&[u8]>) -> Vec<u8> {
    let Some(target) = target else { return Vec::new() };
    if session_target_id(target).is_some() {
        return tr("Saved workspace").into_bytes();
    }
    if deep_search_target_id(target).is_some() {
        return tr("Saved search").into_bytes();
    }
    if bookmark_target_is_uri(target) {
        return target.to_vec();
    }
    let home = home_dir();
    if home.len() > 1 && target.starts_with(&home) {
        let rest = &target[home.len()..];
        if rest.is_empty() || rest[0] == b'/' || rest[0] == b'\\' {
            let mut out = b"~".to_vec();
            out.extend_from_slice(rest);
            return out;
        }
    }
    target.to_vec()
}

/// User input as a canonical absolute path (relative to base_dir), a URI
/// kept as is, or None when blank
pub fn bookmark_normalize_target(text: Option<&[u8]>, base_dir: Option<&[u8]>) -> Option<Vec<u8>> {
    let mut t = strip(text.unwrap_or_default()).to_vec();
    if t.is_empty() {
        return None;
    }
    if bookmark_target_is_uri(&t) {
        let s = String::from_utf8_lossy(&t).into_owned();
        // A URI without a scheme compares equal to "file" in the C
        if glib::Uri::peek_scheme(&s).is_some_and(|scheme| !scheme.eq_ignore_ascii_case("file")) {
            return Some(t);
        }
        match glib::filename_from_uri(&s) {
            Ok((local, _)) => t = path_bytes(&local).into_owned(),
            Err(_) => return Some(t),
        }
    }
    let abs = if t[0] == b'~' && (t.len() == 1 || t[1] == b'/') {
        // g_build_filename(home, rest): one separator between them
        let mut abs = home_dir();
        while abs.len() > 1 && abs.ends_with(b"/") {
            abs.pop();
        }
        let rest = &t[1..];
        let rest = &rest[rest.iter().position(|&c| c != b'/').unwrap_or(rest.len())..];
        if !rest.is_empty() {
            if !abs.ends_with(b"/") {
                abs.push(b'/');
            }
            abs.extend_from_slice(rest);
        }
        abs
    } else {
        t
    };
    // g_path_is_absolute(): a root ("/", "\\", "C:\\")
    let rel = base_dir.filter(|b| path_from_bytes(b).has_root());
    Some(canonicalize_filename(&abs, rel))
}

/// Name of a new bookmark: the file name, or the host of a URL
pub fn bookmark_default_name(target: Option<&[u8]>) -> Vec<u8> {
    let Some(target) = target.filter(|t| !t.is_empty()) else { return Vec::new() };
    if bookmark_target_is_uri(target) {
        let host = std::str::from_utf8(target)
            .ok()
            .and_then(|s| glib::Uri::parse(s, glib::UriFlags::NONE).ok())
            .and_then(|uri| uri.host())
            .filter(|h| !h.is_empty());
        return host.map_or_else(|| target.to_vec(), |h| h.as_bytes().to_vec());
    }
    basename(target).to_vec()
}

/// The main window of the application
fn app_window(app: *mut AppData) -> Option<gtk4::Window> {
    // SAFETY: the application (step 6); NULL or its window
    let w: Option<gtk4::Widget> = unsafe { from_glib_none((*app).window.cast::<gtk4::ffi::GtkWidget>()) };
    w.and_then(|w| w.downcast().ok())
}

/// The folder files are listed from
fn base_dir(app: *mut AppData) -> Option<Vec<u8>> {
    // SAFETY: the application (step 6); its base_dir NULL or a C string
    unsafe { crate::glib::cstr((*app).base_dir).map(<[u8]>::to_vec) }
}

/// remote_path_display() of base_dir
fn base_dir_shown(app: *mut AppData) -> Option<String> {
    // SAFETY: the application (step 6) and its base_dir; a new string back
    unsafe { crate::glib::take(remote_path_display(app, (*app).base_dir)) }.map(|b| text(&b))
}

/// Present the dialog, focus `focus` and wait for a response; OK is refused
/// (error class, focus) while `required` (if any) is blank
fn run_modal(dlg: &AppDialog, required: Option<&gtk4::Entry>, focus: Option<&gtk4::Entry>) -> c_int {
    let main_loop = glib::MainLoop::new(None, false);
    let response = Rc::new(Cell::new(APP_RESPONSE_CANCEL));
    let required = required.map(|e| e.downgrade());
    let id = dlg.connect_response(glib::clone!(#[strong] main_loop, #[strong] response, move |_, r| {
        if r == APP_RESPONSE_OK {
            if let Some(e) = required.as_ref().and_then(|w| w.upgrade()).filter(|e| e.text().bytes().all(|c| c.is_ascii_whitespace())) {
                e.add_css_class("error");
                e.grab_focus();
                return; // keep the dialog open
            }
        }
        response.set(r);
        if main_loop.is_running() {
            main_loop.quit();
        }
    }));
    dlg.present();
    if let Some(f) = focus {
        f.grab_focus();
    }
    main_loop.run();
    dlg.disconnect(id);
    response.get()
}

fn dialog_body(dlg: &AppDialog) -> gtk4::Box {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    dlg.content_area().append(&bx);
    bx
}

/// Message / confirmation dialog (no cancel button when cancel_label is
/// None); true when ok_label was chosen
pub fn bookmark_message(app: *mut AppData, title: &str, message: &str, ok_label: &str, cancel_label: Option<&str>) -> bool {
    let dlg = AppDialog::new(Some(title), app_window(app).as_ref());
    if let Some(cancel) = cancel_label {
        dlg.add_button(cancel, APP_RESPONSE_CANCEL);
    }
    dlg.add_button(ok_label, APP_RESPONSE_OK);
    dlg.set_default_response(if cancel_label.is_none() { APP_RESPONSE_OK } else { APP_RESPONSE_CANCEL });
    let bx = dialog_body(&dlg);
    let label = gtk4::Label::new(Some(message));
    label.set_wrap(true);
    label.set_max_width_chars(60);
    label.set_xalign(0.0);
    bx.append(&label);
    let resp = run_modal(&dlg, None, None);
    dlg.destroy();
    resp == APP_RESPONSE_OK
}

fn field_label(text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(0.0);
    label.add_css_class("dim-label");
    label
}

fn clear_error_on_change(entry: &gtk4::Entry) {
    entry.connect_changed(|e| e.remove_css_class("error"));
}

/// Add / edit dialog for a bookmark or a folder. Returns APP_RESPONSE_OK
/// with the outputs, APP_RESPONSE_REJECT (remove requested) or another
/// response for cancel, without outputs.
pub fn bookmark_item_dialog(app: *mut AppData, spec: &BookmarkDialogSpec) -> (c_int, Option<BookmarkDialogOut>) {
    let is_folder = spec.is_folder;
    let dlg = AppDialog::new(Some(spec.title), app_window(app).as_ref());
    if spec.allow_remove {
        let rm = dlg.add_button(&tr_text("_Remove Bookmark"), APP_RESPONSE_REJECT);
        rm.add_css_class("destructive-action");
    }
    dlg.add_button(&tr_text("_Cancel"), APP_RESPONSE_CANCEL);
    let ok = dlg.add_button(spec.ok_label, APP_RESPONSE_OK);
    ok.add_css_class("suggested-action");
    dlg.set_default_response(APP_RESPONSE_OK);
    dlg.set_width(480);

    let bx = dialog_body(&dlg);

    // Name
    bx.append(&field_label(&tr_text("Name")));
    let name_entry = gtk4::Entry::new();
    name_entry.set_placeholder_text(Some(&if is_folder {
        tr_text("Folder name")
    } else {
        tr_text("Defaults to the location's name")
    }));
    if let Some(name) = spec.name {
        name_entry.set_text(&text(name));
    }
    name_entry.set_activates_default(true);
    clear_error_on_change(&name_entry);
    bx.append(&name_entry);

    // Icon (folders) or location (links)
    let mut target_entry = None;
    let mut picker = None;
    // A saved workspace or search keeps its target: only its name and folder change
    let fixed_target = !is_folder
        && spec.target.is_some_and(|t| session_target_id(t).is_some() || deep_search_target_id(t).is_some());
    if is_folder {
        bx.append(&field_label(&tr_text("Icon")));
        let p = icon_picker::new(&NOTEBOOK_ICONS, spec.icon, None);
        bx.append(&p);
        picker = Some(p);
    } else {
        bx.append(&field_label(&tr_text("Location")));
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let entry = gtk4::Entry::new();
        entry.set_hexpand(true);
        entry.set_placeholder_text(Some(&tr_text("~/projects, /etc/hosts or https://…")));
        if let Some(t) = spec.target {
            entry.set_text(&text(&bookmark_display_location(Some(t))));
        }
        entry.set_activates_default(true);
        folder_suggest_attach(entry.upcast_ref(), app);
        clear_error_on_change(&entry);
        row.append(&entry);

        if fixed_target {
            entry.set_editable(false);
        } else {
            let cur_btn = gtk4::Button::with_label(&tr_text("Current Directory"));
            cur_btn.set_tooltip_text(base_dir_shown(app).as_deref());
            let dir = base_dir(app);
            cur_btn.connect_clicked(glib::clone!(#[weak] entry, move |_| {
                if let Some(dir) = &dir {
                    entry.set_text(&text(&bookmark_display_location(Some(dir))));
                }
            }));
            row.append(&cur_btn);
        }
        bx.append(&row);
        target_entry = Some(entry);
    }

    // Parent folder
    bx.append(&field_label(&if is_folder { tr_text("Parent folder") } else { tr_text("Folder") }));
    let folders: Vec<&str> = spec.folders.iter().map(String::as_str).collect();
    let folder_dd = gtk4::DropDown::from_strings(&folders);
    folder_dd.set_selected(spec.folder);
    bx.append(&folder_dd);

    let required = if is_folder { Some(&name_entry) } else { target_entry.as_ref() };
    let focus = if !is_folder && spec.target.is_none() { target_entry.as_ref() } else { Some(&name_entry) };
    let resp = run_modal(&dlg, required, focus);

    let mut out = None;
    if resp == APP_RESPONSE_OK {
        let target = if fixed_target {
            spec.target.map(<[u8]>::to_vec)
        } else {
            target_entry
                .as_ref()
                .and_then(|e| bookmark_normalize_target(Some(e.text().as_bytes()), base_dir(app).as_deref()))
        };
        let mut name = strip(name_entry.text().as_bytes()).to_vec();
        if name.is_empty() {
            name = bookmark_default_name(target.as_deref());
        }
        out = Some(BookmarkDialogOut {
            name,
            target,
            icon: picker.as_ref().and_then(icon_picker::icon),
            folder: folder_dd.selected(),
        });
    }

    dlg.destroy();
    (resp, out)
}
