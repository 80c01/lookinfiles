//! Saved Deep Search bookmarks (src/search/deep_search_bookmark.h): save
//! the current Deep Search criteria under a name in the bookmarks tree
//! (lookinfiles-search://<id>, stored in app_config_dir()/searches/<id>.ini),
//! and run a saved search when opened.
//!
//! Written on the C API of GTK, as the C was.

use crate::explorer::bookmarks::{bookmarks_add_fixed_at, bookmarks_folder_names, bookmarks_loaded};
use crate::search::deep_search_tab::{deep_search_tab_read_saved, deep_search_tab_run_saved};
use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::explorer::bookmark_dialog::{bookmark_display_location, bookmark_message};
use crate::gettext::tr_static;
use crate::glib::{cstr, printf_s, strdup};
use crate::search::deep_search_store::{deep_search_store_load, deep_search_store_new_id, deep_search_store_path,
                                       deep_search_store_save, deep_search_target_id, deep_search_target_make,
                                       saved_deep_search_clear, saved_deep_search_default_name,
                                       saved_deep_search_free, SavedDeepSearch};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_new_empty, app_dialog_run, app_dialog_set_default_response,
                             app_dialog_set_width};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_uint, c_void, CStr};
use std::mem::MaybeUninit;
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;

// AppResponse of dialog.h
const APP_RESPONSE_OK: i32 = -5;
const APP_RESPONSE_CANCEL: i32 = -6;

struct SaveHint {
    hint: *mut Widget,
    shown_folder: *mut c_char, // bookmark_display_location() of saved folder, or NULL
}

unsafe extern "C" fn update_hint(check: *mut gtk::GtkCheckButton, data: *mut c_void) {
    let h = &*(data as *const SaveHint);
    if gtk::gtk_check_button_get_active(check) != 0 || h.shown_folder.is_null() {
        gtk::gtk_label_set_text(h.hint.cast(),
                                tr_static("Searches the explorer's current folder. Only the criteria are saved; \
                                           opening the bookmark runs the search."));
    } else {
        // TRANSLATORS: %s is a folder path
        let text = printf_s(CStr::from_ptr(tr_static("Searches %s. Only the criteria are saved; \
                                                      opening the bookmark runs the search.")),
                            cstr(h.shown_folder).unwrap_or_default());
        let text = strdup(&text);
        gtk::gtk_label_set_text(h.hint.cast(), text);
        glib::g_free(text.cast());
    }
}

unsafe fn field_label(text: *const c_char) -> *mut Widget {
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_add_css_class(label, c"dim-label".as_ptr());
    label
}

type ToggleHandler = unsafe extern "C" fn(*mut gtk::GtkCheckButton, *mut c_void);

/// APP_EVENT_SAVE_SEARCH_BOOKMARK: ask for a name, bookmark folder and
/// whether to use the explorer's current folder, save the criteria and add
/// the bookmark.
#[no_mangle]
pub unsafe extern "C" fn deep_search_bookmark_save(app: *mut AppData) {
    if bookmarks_loaded(app) == 0 {
        return;
    }
    let mut saved = MaybeUninit::<SavedDeepSearch>::zeroed();
    if deep_search_tab_read_saved(app, saved.as_mut_ptr()) == 0 {
        return;
    }
    let saved = saved.assume_init_mut();

    let initial = saved_deep_search_default_name(saved);
    let mut def_folder: c_uint = 0;
    let folders = bookmarks_folder_names(app, &mut def_folder);

    let dlg = app_dialog_new_empty(tr_static("Save Search as Bookmark"), (*app).window);
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    let ok = app_dialog_add_button(dlg.cast(), tr_static("_Save"), APP_RESPONSE_OK);
    gtk::gtk_widget_add_css_class(ok, c"suggested-action".as_ptr());
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    app_dialog_set_width(dlg.cast(), 480);

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);
    gtk::gtk_widget_set_margin_top(bx, 14);
    gtk::gtk_widget_set_margin_bottom(bx, 14);
    gtk::gtk_widget_set_margin_start(bx, 16);
    gtk::gtk_widget_set_margin_end(bx, 16);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), bx);

    gtk::gtk_box_append(bx.cast(), field_label(tr_static("Name")));
    let entry = gtk::gtk_entry_new();
    gtk::gtk_editable_set_text(entry.cast(), initial);
    gtk::gtk_entry_set_activates_default(entry.cast(), 1);
    gtk::gtk_box_append(bx.cast(), entry);

    gtk::gtk_box_append(bx.cast(), field_label(tr_static("Folder")));
    let folder_dd = gtk::gtk_drop_down_new_from_strings(folders as *const *const c_char);
    gtk::gtk_drop_down_set_selected(folder_dd.cast(), def_folder);
    gtk::gtk_box_append(bx.cast(), folder_dd);

    let cur_check = gtk::gtk_check_button_new_with_label(tr_static("Search the explorer's current folder when opened"));
    gtk::gtk_check_button_set_active(cur_check.cast(), saved.use_current_folder);
    if saved.folder.is_null() {
        gtk::gtk_widget_set_sensitive(cur_check, 0);
    }
    gtk::gtk_box_append(bx.cast(), cur_check);

    let hint = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_label_set_wrap(hint.cast(), 1);
    gtk::gtk_label_set_max_width_chars(hint.cast(), 60);
    gtk::gtk_label_set_xalign(hint.cast(), 0.0);
    gtk::gtk_widget_add_css_class(hint, c"dim-label".as_ptr());
    gtk::gtk_box_append(bx.cast(), hint);

    let mut sh = SaveHint {
        hint,
        shown_folder: if saved.folder.is_null() { null_mut() } else { bookmark_display_location(saved.folder) },
    };
    let sh_ptr: *mut SaveHint = &mut sh;
    update_hint(cur_check.cast(), sh_ptr.cast());
    gobject::g_signal_connect_data(cur_check.cast(), c"toggled".as_ptr(),
                                   Some(std::mem::transmute::<ToggleHandler, unsafe extern "C" fn()>(update_hint)),
                                   sh_ptr.cast(), None, 0);

    let mut name: *mut c_char = null_mut();
    let mut folder_idx = def_folder;
    let mut use_current = saved.use_current_folder;
    if app_dialog_run(dlg.cast(), entry) == APP_RESPONSE_OK {
        name = glib::g_strchomp(glib::g_strchug(glib::g_strdup(gtk::gtk_editable_get_text(entry.cast()))));
        if *name == 0 {
            glib::g_free(name.cast());
            name = glib::g_strdup(initial);
        }
        folder_idx = gtk::gtk_drop_down_get_selected(folder_dd.cast());
        use_current = gtk::gtk_check_button_get_active(cur_check.cast());
    }
    app_dialog_destroy(dlg.cast());
    glib::g_free((*sh_ptr).shown_folder.cast());
    glib::g_strfreev(folders);
    glib::g_free(initial.cast());

    if !name.is_null() {
        saved.use_current_folder = use_current;
        if use_current != 0 {
            glib::g_free(saved.folder.cast());
            saved.folder = null_mut();
        }
        let id = deep_search_store_new_id();
        let path = deep_search_store_path(id);
        let target = deep_search_target_make(id);
        let mut err: *mut glib::GError = null_mut();
        if !path.is_null() && !target.is_null() && deep_search_store_save(saved, path, (&mut err as *mut *mut glib::GError).cast()) != 0 {
            bookmarks_add_fixed_at(app, name, target, folder_idx);
            // TRANSLATORS: %s is the bookmark name
            let notice = printf_s(CStr::from_ptr(tr_static("Saved search “%s” to bookmarks")),
                                  cstr(name).unwrap_or_default());
            let notice = strdup(&notice);
            app_notice(app, notice, 0);
            glib::g_free(notice.cast());
        } else {
            let reason = if err.is_null() { tr_static("unknown error") } else { (*err).message as *const c_char };
            let msg = strdup(&printf_s(CStr::from_ptr(tr_static("Could not save the search:\n%s")),
                                       cstr(reason).unwrap_or_default()));
            bookmark_message(app, tr_static("Save Search"), msg, tr_static("_Close"), std::ptr::null());
            glib::g_free(msg.cast());
        }
        if !err.is_null() {
            glib::g_error_free(err);
        }
        glib::g_free(target.cast());
        glib::g_free(path.cast());
        glib::g_free(id.cast());
        glib::g_free(name.cast());
    }
    saved_deep_search_clear(saved);
}

/// APP_EVENT_OPEN_SEARCH_BOOKMARK: load app->deep_search_open_target
/// (taken), fill the Deep Search tab and start the search.
#[no_mangle]
pub unsafe extern "C" fn deep_search_bookmark_open(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let target = std::mem::replace(&mut (*app).deep_search_open_target, null_mut());
    let path = deep_search_store_path(deep_search_target_id(target));
    let saved = deep_search_store_load(path);
    if saved.is_null() {
        bookmark_message(app, tr_static("Open Search"), tr_static("Could not open this saved search."),
                         tr_static("_Close"), std::ptr::null());
    } else {
        deep_search_tab_run_saved(app, saved);
        saved_deep_search_free(saved);
    }
    glib::g_free(path.cast());
    glib::g_free(target.cast());
}
