//! Dialogs of the bookmarks view (explorer/bookmark_dialog.rs) and the
//! target helpers they share with it.

use crate::core::app_types::AppData;
use crate::core::remote_path::remote_path_display;
use crate::explorer::bookmark_icons::bookmark_target_is_uri;
use crate::explorer::folder_suggest::folder_suggest_attach;
use crate::gettext::tr_static;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::notes::notebook_icons::NOTEBOOK_ICONS;
use crate::search::deep_search_store::deep_search_target_id;
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area, app_dialog_new_empty,
                             app_dialog_present, app_dialog_set_default_response, app_dialog_set_width};
use crate::widgets::icon_picker::{icon_picker_get_icon, icon_picker_new};
use crate::workspace::session_store::session_target_id;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK, APP_RESPONSE_REJECT};

/// BookmarkDialogSpec (bookmark_dialog.rs)
#[repr(C)]
pub struct BookmarkDialogSpec {
    pub title: *const c_char,
    pub ok_label: *const c_char,
    pub is_folder: Gboolean,
    pub allow_remove: Gboolean,
    pub name: *const c_char,
    pub target: *const c_char,
    pub icon: *const c_char,
    pub folders: *const *const c_char,
    pub folder: c_uint,
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

/// g_strstrip() (a macro) of a copy
unsafe fn stripped_copy(text: *const c_char) -> *mut c_char {
    gffi::g_strchomp(gffi::g_strchug(gffi::g_strdup(text)))
}

/// "~/..." for paths under the home directory, unchanged otherwise
///
/// # Safety
/// `target` NULL or a C string.
pub unsafe extern "C" fn bookmark_display_location(target: *const c_char) -> *mut c_char {
    if target.is_null() {
        return gffi::g_strdup(c"".as_ptr());
    }
    if crate::glib::cstr(target).and_then(session_target_id).is_some() {
        return gffi::g_strdup(tr_static("Saved workspace"));
    }
    if crate::glib::cstr(target).and_then(deep_search_target_id).is_some() {
        return gffi::g_strdup(tr_static("Saved search"));
    }
    if bookmark_target_is_uri(crate::glib::cstr(target).unwrap_or_default()) {
        return gffi::g_strdup(target);
    }
    let home = gffi::g_get_home_dir();
    let home_len = if home.is_null() { 0 } else { libc::strlen(home) };
    if home_len > 1 && gffi::g_str_has_prefix(target, home) != FALSE {
        let next = *target.add(home_len) as u8;
        if next == 0 || next == b'/' || next == b'\\' {
            return gffi::g_strconcat(c"~".as_ptr(), target.add(home_len), null::<c_char>());
        }
    }
    gffi::g_strdup(target)
}

/// User input as a canonical absolute path (relative to base_dir), a URI
/// kept as is, or NULL when blank
///
/// # Safety
/// `text` and `base_dir` NULL or C strings.
pub unsafe extern "C" fn bookmark_normalize_target(text: *const c_char, base_dir: *const c_char) -> *mut c_char {
    let mut t = stripped_copy(if text.is_null() { c"".as_ptr() } else { text });
    if *t == 0 {
        gffi::g_free(t.cast());
        return null_mut();
    }
    if bookmark_target_is_uri(crate::glib::cstr(t).unwrap_or_default()) {
        if gffi::g_ascii_strcasecmp(gffi::g_uri_peek_scheme(t), c"file".as_ptr()) != 0 {
            return t;
        }
        let local = gffi::g_filename_from_uri(t, null_mut(), null_mut());
        if local.is_null() {
            return t;
        }
        gffi::g_free(t.cast());
        t = local;
    }
    let abs = if *t as u8 == b'~' && (*t.add(1) == 0 || *t.add(1) as u8 == b'/') {
        gffi::g_build_filename(gffi::g_get_home_dir(), t.add(1), null::<c_char>())
    } else {
        gffi::g_strdup(t)
    };
    let rel = if !base_dir.is_null() && gffi::g_path_is_absolute(base_dir) != FALSE { base_dir } else { null() };
    let canon = gffi::g_canonicalize_filename(abs, rel);
    gffi::g_free(abs.cast());
    gffi::g_free(t.cast());
    canon
}

/// Name of a new bookmark: the file name, or the host of a URL
///
/// # Safety
/// `target` NULL or a C string.
pub unsafe extern "C" fn bookmark_default_name(target: *const c_char) -> *mut c_char {
    if target.is_null() || *target == 0 {
        return gffi::g_strdup(c"".as_ptr());
    }
    if bookmark_target_is_uri(crate::glib::cstr(target).unwrap_or_default()) {
        let uri = gffi::g_uri_parse(target, gffi::G_URI_FLAGS_NONE, null_mut());
        let mut name = null_mut();
        if !uri.is_null() {
            let host = gffi::g_uri_get_host(uri);
            if !host.is_null() && *host != 0 {
                name = gffi::g_strdup(host);
            }
            gffi::g_uri_unref(uri);
        }
        return if name.is_null() { gffi::g_strdup(target) } else { name };
    }
    gffi::g_path_get_basename(target)
}

#[repr(C)]
struct BmDialog {
    loop_: *mut gffi::GMainLoop,
    response: c_int,
    /// required when validating a folder
    name_entry: *mut gtk::GtkWidget,
    /// required when validating a link
    target_entry: *mut gtk::GtkWidget,
}

unsafe fn entry_is_blank(entry: *mut gtk::GtkWidget) -> bool {
    let text = gtk::gtk_editable_get_text(entry.cast());
    text.is_null() || CStr::from_ptr(text).to_bytes().iter().all(|c| c.is_ascii_whitespace())
}

unsafe extern "C" fn on_dialog_response(_dlg: *mut c_void, response_id: c_int, user_data: *mut c_void) {
    let d = &mut *(user_data as *mut BmDialog);
    if response_id == APP_RESPONSE_OK {
        let required = if d.target_entry.is_null() { d.name_entry } else { d.target_entry };
        if !required.is_null() && entry_is_blank(required) {
            gtk::gtk_widget_add_css_class(required, c"error".as_ptr());
            gtk::gtk_widget_grab_focus(required);
            return; // keep the dialog open
        }
    }
    d.response = response_id;
    if gffi::g_main_loop_is_running(d.loop_) != FALSE {
        gffi::g_main_loop_quit(d.loop_);
    }
}

unsafe fn run_modal(dlg: *mut gtk::GtkWidget, d: &mut BmDialog, focus: *mut gtk::GtkWidget) -> c_int {
    d.loop_ = gffi::g_main_loop_new(null_mut(), FALSE);
    d.response = APP_RESPONSE_CANCEL;
    connect(dlg.cast(), c"response", on_dialog_response as *const (), (d as *mut BmDialog).cast());
    app_dialog_present(dlg.cast());
    if !focus.is_null() {
        gtk::gtk_widget_grab_focus(focus);
    }
    gffi::g_main_loop_run(d.loop_);
    gffi::g_main_loop_unref(d.loop_);
    d.response
}

unsafe fn dialog_body(dlg: *mut gtk::GtkWidget) -> *mut gtk::GtkWidget {
    let content = app_dialog_get_content_area(dlg.cast());
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);
    gtk::gtk_widget_set_margin_top(bx, 14);
    gtk::gtk_widget_set_margin_bottom(bx, 14);
    gtk::gtk_widget_set_margin_start(bx, 16);
    gtk::gtk_widget_set_margin_end(bx, 16);
    gtk::gtk_box_append(content.cast(), bx);
    bx
}

/// Message / confirmation dialog (cancel_label may be NULL); TRUE when
/// ok_label was chosen
///
/// # Safety
/// `app` the application, the strings C strings (cancel_label may be NULL).
pub unsafe extern "C" fn bookmark_message(app: *mut AppData, title: *const c_char, message: *const c_char,
                                          ok_label: *const c_char, cancel_label: *const c_char) -> Gboolean {
    let dlg = app_dialog_new_empty(title, (*app).window);
    if !cancel_label.is_null() {
        app_dialog_add_button(dlg.cast(), cancel_label, APP_RESPONSE_CANCEL);
    }
    app_dialog_add_button(dlg.cast(), ok_label, APP_RESPONSE_OK);
    app_dialog_set_default_response(dlg.cast(), if cancel_label.is_null() { APP_RESPONSE_OK } else { APP_RESPONSE_CANCEL });
    let bx = dialog_body(dlg);
    let label = gtk::gtk_label_new(message);
    gtk::gtk_label_set_wrap(label.cast(), TRUE);
    gtk::gtk_label_set_max_width_chars(label.cast(), 60);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_box_append(bx.cast(), label);
    let mut d = BmDialog { loop_: null_mut(), response: APP_RESPONSE_CANCEL, name_entry: null_mut(), target_entry: null_mut() };
    let resp = run_modal(dlg, &mut d, null_mut());
    app_dialog_destroy(dlg.cast());
    (resp == APP_RESPONSE_OK) as Gboolean
}

const BASE_DIR_KEY: &CStr = c"base-dir";

unsafe extern "C" fn on_use_current_dir(btn: *mut gtk::GtkButton, data: *mut c_void) {
    let dir = gobject::g_object_get_data(btn.cast(), BASE_DIR_KEY.as_ptr()) as *const c_char;
    if !dir.is_null() {
        let shown = bookmark_display_location(dir);
        gtk::gtk_editable_set_text(data.cast(), shown);
        gffi::g_free(shown.cast());
    }
}

unsafe extern "C" fn on_entry_changed(editable: *mut gtk::GtkEditable, _data: *mut c_void) {
    gtk::gtk_widget_remove_css_class(editable.cast(), c"error".as_ptr());
}

unsafe fn field_label(text: *const c_char) -> *mut gtk::GtkWidget {
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_add_css_class(label, c"dim-label".as_ptr());
    label
}

/// Add / edit dialog for a bookmark or a folder. Returns APP_RESPONSE_OK
/// (outputs filled: out_target NULL for a folder, out_icon NULL for a
/// link), APP_RESPONSE_REJECT (remove requested) or another response for
/// cancel.
///
/// # Safety
/// `app` the application, `spec` a spec, the outputs writable.
pub unsafe extern "C" fn bookmark_item_dialog(app: *mut AppData, spec: *const BookmarkDialogSpec,
                                              out_name: *mut *mut c_char, out_target: *mut *mut c_char,
                                              out_icon: *mut *const c_char, out_folder: *mut c_uint) -> c_int {
    let spec = &*spec;
    let is_folder = spec.is_folder != FALSE;
    let dlg = app_dialog_new_empty(spec.title, (*app).window);
    if spec.allow_remove != FALSE {
        let rm = app_dialog_add_button(dlg.cast(), tr_static("_Remove Bookmark"), APP_RESPONSE_REJECT);
        gtk::gtk_widget_add_css_class(rm, c"destructive-action".as_ptr());
    }
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    let ok = app_dialog_add_button(dlg.cast(), spec.ok_label, APP_RESPONSE_OK);
    gtk::gtk_widget_add_css_class(ok, c"suggested-action".as_ptr());
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    app_dialog_set_width(dlg.cast(), 480);

    let bx = dialog_body(dlg);

    // Name
    gtk::gtk_box_append(bx.cast(), field_label(tr_static("Name")));
    let name_entry = gtk::gtk_entry_new();
    gtk::gtk_entry_set_placeholder_text(name_entry.cast(),
                                        if is_folder { tr_static("Folder name") } else { tr_static("Defaults to the location's name") });
    if !spec.name.is_null() {
        gtk::gtk_editable_set_text(name_entry.cast(), spec.name);
    }
    gtk::gtk_entry_set_activates_default(name_entry.cast(), TRUE);
    connect(name_entry.cast(), c"changed", on_entry_changed as *const (), null_mut());
    gtk::gtk_box_append(bx.cast(), name_entry);

    // Icon (folders) or location (links)
    let mut target_entry = null_mut();
    let mut picker = null_mut();
    // A saved workspace or search keeps its target: only its name and folder change
    let fixed_target = !is_folder && (crate::glib::cstr(spec.target).and_then(session_target_id).is_some() || crate::glib::cstr(spec.target).and_then(deep_search_target_id).is_some());
    if is_folder {
        gtk::gtk_box_append(bx.cast(), field_label(tr_static("Icon")));
        picker = icon_picker_new(NOTEBOOK_ICONS.iter().map(|i| i.as_ptr()).chain([std::ptr::null()]).collect::<Vec<_>>().as_ptr(), spec.icon, None, null_mut());
        gtk::gtk_box_append(bx.cast(), picker);
    } else {
        gtk::gtk_box_append(bx.cast(), field_label(tr_static("Location")));
        let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
        target_entry = gtk::gtk_entry_new();
        gtk::gtk_widget_set_hexpand(target_entry, TRUE);
        gtk::gtk_entry_set_placeholder_text(target_entry.cast(), tr_static("~/projects, /etc/hosts or https://…"));
        if !spec.target.is_null() {
            let shown = bookmark_display_location(spec.target);
            gtk::gtk_editable_set_text(target_entry.cast(), shown);
            gffi::g_free(shown.cast());
        }
        gtk::gtk_entry_set_activates_default(target_entry.cast(), TRUE);
        folder_suggest_attach(&gtk4::glib::translate::from_glib_borrow::<_, gtk4::Widget>(target_entry), app);
        connect(target_entry.cast(), c"changed", on_entry_changed as *const (), null_mut());
        gtk::gtk_box_append(row.cast(), target_entry);

        if fixed_target {
            gtk::gtk_editable_set_editable(target_entry.cast(), FALSE);
        } else {
            let cur_btn = gtk::gtk_button_new_with_label(tr_static("Current Directory"));
            let shown = remote_path_display(app, (*app).base_dir);
            gtk::gtk_widget_set_tooltip_text(cur_btn, shown);
            gffi::g_free(shown.cast());
            gobject::g_object_set_data_full(cur_btn.cast(), BASE_DIR_KEY.as_ptr(), gffi::g_strdup((*app).base_dir).cast(),
                                            Some(gffi::g_free));
            connect(cur_btn.cast(), c"clicked", on_use_current_dir as *const (), target_entry.cast());
            gtk::gtk_box_append(row.cast(), cur_btn);
        }
        gtk::gtk_box_append(bx.cast(), row);
    }

    // Parent folder
    gtk::gtk_box_append(bx.cast(), field_label(if is_folder { tr_static("Parent folder") } else { tr_static("Folder") }));
    let folder_dd = gtk::gtk_drop_down_new_from_strings(spec.folders);
    gtk::gtk_drop_down_set_selected(folder_dd.cast(), spec.folder);
    gtk::gtk_box_append(bx.cast(), folder_dd);

    let mut d = BmDialog {
        loop_: null_mut(),
        response: APP_RESPONSE_CANCEL,
        name_entry: if is_folder { name_entry } else { null_mut() },
        target_entry,
    };
    let focus = if !is_folder && spec.target.is_null() { target_entry } else { name_entry };
    let resp = run_modal(dlg, &mut d, focus);

    if resp == APP_RESPONSE_OK {
        *out_folder = gtk::gtk_drop_down_get_selected(folder_dd.cast());
        *out_target = if fixed_target {
            gffi::g_strdup(spec.target)
        } else if !target_entry.is_null() {
            bookmark_normalize_target(gtk::gtk_editable_get_text(target_entry.cast()), (*app).base_dir)
        } else {
            null_mut()
        };
        let mut name = stripped_copy(gtk::gtk_editable_get_text(name_entry.cast()));
        if *name == 0 {
            gffi::g_free(name.cast());
            name = bookmark_default_name(*out_target);
        }
        *out_name = name;
        *out_icon = if picker.is_null() { null() } else { icon_picker_get_icon(picker) };
    }

    app_dialog_destroy(dlg.cast());
    resp
}
