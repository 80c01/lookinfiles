//! Saved Deep Search bookmarks (search/deep_search_bookmark.rs): save
//! the current Deep Search criteria under a name in the bookmarks tree
//! (lookinfiles-search://<id>, stored in app_config_path()/searches/<id>.ini),
//! and run a saved search when opened.

use crate::explorer::bookmarks::{bookmarks_add_fixed_at, bookmarks_folder_names, bookmarks_loaded};
use crate::search::deep_search_tab::{deep_search_tab_read_saved, deep_search_tab_run_saved};
use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::explorer::bookmark_dialog::{bookmark_display_location, bookmark_message};
use crate::gettext::{tr, tr_static};
use crate::glib::{cstr, cstring, printf_s};
use crate::search::deep_search_store::{deep_search_store_load, deep_search_store_new_id, deep_search_store_path,
                                       deep_search_store_save, deep_search_target_id, deep_search_target_make,
                                       saved_deep_search_default_name};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_new_empty, app_dialog_run, app_dialog_set_default_response,
                             app_dialog_set_width};
use gtk4::ffi as gtk;
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use std::ffi::{c_uint, CStr};
use std::ptr::null_mut;

// AppResponse of dialog.h
use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};

fn tr_cstr(msgid: &'static str) -> &'static CStr {
    // SAFETY: tr_static() gives a C string kept for the program's life
    unsafe { CStr::from_ptr(tr_static(msgid)) }
}

/// The hint under the check button: the folder searched
fn update_hint(hint: &gtk4::Label, current: bool, shown_folder: Option<&[u8]>) {
    match shown_folder.filter(|_| !current) {
        None => hint.set_text(&tr("Searches the explorer's current folder. Only the criteria are saved; \
                                   opening the bookmark runs the search.").to_string_lossy()),
        Some(folder) => {
            // TRANSLATORS: %s is a folder path
            let text = printf_s(tr_cstr("Searches %s. Only the criteria are saved; \
                                         opening the bookmark runs the search."), folder);
            hint.set_text(&String::from_utf8_lossy(&text));
        }
    }
}

fn field_label(text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(&tr(text).to_string_lossy()));
    label.set_xalign(0.0);
    label.add_css_class("dim-label");
    label
}

/// APP_EVENT_SAVE_SEARCH_BOOKMARK: ask for a name, bookmark folder and
/// whether to use the explorer's current folder, save the criteria and add
/// the bookmark.
///
/// # Safety
/// `app` is the application's data.
pub unsafe extern "C" fn deep_search_bookmark_save(app: *mut AppData) {
    if bookmarks_loaded(app) == 0 {
        return;
    }
    let Some(mut saved) = deep_search_tab_read_saved(app) else {
        return;
    };
    let saved = &mut saved;

    let initial = saved_deep_search_default_name(Some(saved));
    let mut def_folder: c_uint = 0;
    let folders_v = bookmarks_folder_names(app, &mut def_folder);
    let folders: Vec<String> =
        crate::glib::strv_items(folders_v).iter().map(|f| String::from_utf8_lossy(f).into_owned()).collect();
    gtk4::glib::ffi::g_strfreev(folders_v);

    let dlg = app_dialog_new_empty(tr_static("Save Search as Bookmark"), (*app).window);
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    let ok: gtk4::Widget = from_glib_none(app_dialog_add_button(dlg.cast(), tr_static("_Save"), APP_RESPONSE_OK));
    ok.add_css_class("suggested-action");
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    app_dialog_set_width(dlg.cast(), 480);

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    let content: gtk4::Box = from_glib_none(app_dialog_get_content_area(dlg.cast()).cast::<gtk::GtkBox>());
    content.append(&bx);

    bx.append(&field_label("Name"));
    let entry = gtk4::Entry::new();
    entry.set_text(&String::from_utf8_lossy(&initial));
    entry.set_activates_default(true);
    bx.append(&entry);

    bx.append(&field_label("Folder"));
    let folder_refs: Vec<&str> = folders.iter().map(String::as_str).collect();
    let folder_dd = gtk4::DropDown::from_strings(&folder_refs);
    folder_dd.set_selected(def_folder);
    bx.append(&folder_dd);

    let cur_check = gtk4::CheckButton::with_label(&tr("Search the explorer's current folder when opened").to_string_lossy());
    cur_check.set_active(saved.use_current_folder);
    if saved.folder.is_none() {
        cur_check.set_sensitive(false);
    }
    bx.append(&cur_check);

    let hint = gtk4::Label::new(None);
    hint.set_wrap(true);
    hint.set_max_width_chars(60);
    hint.set_xalign(0.0);
    hint.add_css_class("dim-label");
    bx.append(&hint);

    // bookmark_display_location() of saved folder, or None
    let shown_folder = saved.folder.as_ref().and_then(|f| crate::glib::take(bookmark_display_location(f.as_ptr())));
    update_hint(&hint, cur_check.is_active(), shown_folder.as_deref());
    cur_check.connect_toggled(gtk4::glib::clone!(#[weak] hint, move |check| {
        update_hint(&hint, check.is_active(), shown_folder.as_deref());
    }));

    let mut name: Option<Vec<u8>> = None;
    let mut folder_idx = def_folder;
    let mut use_current = saved.use_current_folder;
    let focus: *mut gtk::GtkWidget = entry.upcast_ref::<gtk4::Widget>().to_glib_none().0;
    if app_dialog_run(dlg.cast(), focus) == APP_RESPONSE_OK {
        let typed = crate::glib::strip(entry.text().as_bytes()).to_vec();
        name = Some(if typed.is_empty() { initial.clone() } else { typed });
        folder_idx = folder_dd.selected();
        use_current = cur_check.is_active();
    }
    app_dialog_destroy(dlg.cast());

    if let Some(name) = name {
        saved.use_current_folder = use_current;
        if use_current {
            saved.folder = None;
        }
        let id = deep_search_store_new_id();
        let path = deep_search_store_path(id.as_bytes());
        let target = deep_search_target_make(id.as_bytes()).map(|t| cstring(&t));
        let saved_ok = match (&path, &target) {
            (Some(path), Some(_)) => deep_search_store_save(saved, path),
            _ => Err(None),
        };
        if let (Ok(()), Some(target)) = (&saved_ok, &target) {
            bookmarks_add_fixed_at(app, cstring(&name).as_ptr(), target.as_ptr(), folder_idx);
            // TRANSLATORS: %s is the bookmark name
            let notice = cstring(&printf_s(tr_cstr("Saved search “%s” to bookmarks"), &name));
            app_notice(app, notice.as_ptr(), 0);
        } else {
            let reason = match &saved_ok {
                Err(Some(err)) => err.message().as_bytes().to_vec(),
                _ => tr_cstr("unknown error").to_bytes().to_vec(),
            };
            let msg = cstring(&printf_s(tr_cstr("Could not save the search:\n%s"), &reason));
            bookmark_message(app, tr_static("Save Search"), msg.as_ptr(), tr_static("_Close"), std::ptr::null());
        }
    }
}

/// APP_EVENT_OPEN_SEARCH_BOOKMARK: load app->deep_search_open_target
/// (taken), fill the Deep Search tab and start the search.
pub unsafe extern "C" fn deep_search_bookmark_open(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let target = std::mem::replace(&mut (*app).deep_search_open_target, null_mut());
    let saved = cstr(target)
        .and_then(deep_search_target_id)
        .and_then(deep_search_store_path)
        .and_then(|path| deep_search_store_load(&path));
    match saved {
        None => {
            bookmark_message(app, tr_static("Open Search"), tr_static("Could not open this saved search."),
                             tr_static("_Close"), std::ptr::null());
        }
        Some(saved) => deep_search_tab_run_saved(app, &saved),
    }
    drop(crate::glib::take(target));
}
