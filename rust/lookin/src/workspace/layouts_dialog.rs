//! The Edit Layouts dialog and the list rows of layouts.h (apply, save,
//! delete, reset the default). Part of layouts.rs.

use super::*;
use crate::gettext::{ctr_static, tr, tr_static};
use crate::glib::GPtrArray;
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_get_widget_for_response, app_dialog_new_empty, app_dialog_response,
                             app_dialog_run, app_dialog_set_default_response, app_dialog_set_width};
use crate::workspace::layout_store::{layout_store_builtin_default, layout_store_default_path, layout_store_find,
                                     layout_store_is_customized, layout_store_load, layout_store_load_default,
                                     layout_store_presets, layout_store_put, layout_store_remove, layout_store_save,
                                     saved_layout_copy, saved_layout_summary};
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_int, CStr};

const RESPONSE_SAVE: c_int = 1;
const RESPONSE_DELETE: c_int = 2;
const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;
const APP_RESPONSE_CLOSE: c_int = -7;

unsafe fn margins(w: *mut GtkWidget) {
    gtk::gtk_widget_set_margin_top(w, 14);
    gtk::gtk_widget_set_margin_bottom(w, 14);
    gtk::gtk_widget_set_margin_start(w, 16);
    gtk::gtk_widget_set_margin_end(w, 16);
}

unsafe fn confirm(app: *mut AppData, title: *const c_char, message: *const c_char, ok_label: *const c_char) -> bool {
    let dlg = app_dialog_new_empty(title, (*app).window);
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    app_dialog_add_button(dlg.cast(), ok_label, APP_RESPONSE_OK);
    let label = gtk::gtk_label_new(message);
    gtk::gtk_label_set_wrap(label.cast(), TRUE);
    gtk::gtk_label_set_max_width_chars(label.cast(), 50);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    margins(label);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), label);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_CANCEL);
    let resp = app_dialog_run(dlg.cast(), app_dialog_get_widget_for_response(dlg.cast(), APP_RESPONSE_CANCEL));
    app_dialog_destroy(dlg.cast());
    resp == APP_RESPONSE_OK
}

unsafe fn notice(app: *mut AppData, title: *const c_char, message: *const c_char) {
    let dlg = app_dialog_new_empty(title, (*app).window);
    app_dialog_add_button(dlg.cast(), tr_static("_Close"), APP_RESPONSE_CLOSE);
    let label = gtk::gtk_label_new(message);
    gtk::gtk_label_set_wrap(label.cast(), TRUE);
    margins(label);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), label);
    app_dialog_run(dlg.cast(), null_mut());
    app_dialog_destroy(dlg.cast());
}

/// Layouts shown in the dialog: the default layout first, then the named ones
struct LayoutsDialog {
    app: *mut AppData,
    def: *mut SavedLayout,      // default layout of new workspaces
    layouts: *mut GPtrArray,    // named layouts
    presets: *mut GPtrArray,    // built-in presets not replaced by a named layout
    list: *mut gtk::GtkListBox,
    dialog: *mut GtkWidget,
}

unsafe fn layouts_at(a: *mut GPtrArray, i: u32) -> *mut SavedLayout {
    *(*a).pdata.add(i as usize) as *mut SavedLayout
}

unsafe fn save_store(d: &mut LayoutsDialog) {
    let path = layout_store_default_path();
    let mut err: *mut gl::GError = null_mut();
    if layout_store_save(path, d.layouts, d.def, (&mut err as *mut *mut gl::GError).cast()) == FALSE {
        let msg = gl::g_strdup_printf(tr("Could not save %1$s:\n%2$s").as_ptr(), path,
                                      if err.is_null() { c"".as_ptr() } else { (*err).message as *const c_char });
        notice(d.app, tr_static("Layouts Not Saved"), msg);
        gl::g_free(msg.cast());
        gl::g_clear_error(&mut err);
    }
    gl::g_free(path.cast());
}

/// Name of the default layout in layouts.ini; the user may also type its translation
const DEFAULT_NAME: &CStr = c"Default";

fn default_name_shown() -> *const c_char {
    ctr_static("layout name", "Default")
}

unsafe fn is_default_name(name: *const c_char) -> bool {
    gl::g_ascii_strcasecmp(name, DEFAULT_NAME.as_ptr()) == 0 || gl::g_utf8_collate(name, default_name_shown()) == 0
}

/// Ask a name and save the current layout under it ("Default" replaces the
/// default layout). Returns the list index saved to (0 = default), or -1.
unsafe fn save_current(d: &mut LayoutsDialog, suggestion: *const c_char) -> c_int {
    let app = d.app;
    let dlg = app_dialog_new_empty(tr_static("Save Layout"), (*app).window);
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    app_dialog_add_button(dlg.cast(), tr_static("_Save"), APP_RESPONSE_OK);
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);
    margins(bx);
    // TRANSLATORS: %s is the name of the default layout ("Default")
    let prompt = gl::g_strdup_printf(tr("Save the panels of this workspace as (“%s” for new workspaces):").as_ptr(),
                                     default_name_shown());
    let label = gtk::gtk_label_new(prompt);
    gl::g_free(prompt.cast());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_wrap(label.cast(), TRUE);
    gtk::gtk_box_append(bx.cast(), label);
    let entry = gtk::gtk_entry_new();
    gtk::gtk_editable_set_text(entry.cast(), suggestion);
    gtk::gtk_entry_set_activates_default(entry.cast(), TRUE);
    gtk::gtk_box_append(bx.cast(), entry);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), bx);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    app_dialog_set_width(dlg.cast(), 380);

    let mut name: *mut c_char = null_mut();
    while app_dialog_run(dlg.cast(), entry) == APP_RESPONSE_OK {
        name = gl::g_strchomp(gl::g_strchug(gl::g_strdup(gtk::gtk_editable_get_text(entry.cast()))));
        let is_default = is_default_name(name);
        let msg: *mut c_char = if *name == 0 {
            gl::g_free(name.cast());
            name = null_mut();
            continue;
        } else if is_default {
            gl::g_strdup(tr_static("Make the panels of this workspace the default layout of new workspaces?"))
        } else if !layout_store_find(d.layouts, name).is_null() {
            gl::g_strdup_printf(tr("A layout named “%s” already exists. Replace it?").as_ptr(), name)
        } else if !layout_store_find(d.presets, name).is_null() {
            gl::g_strdup_printf(tr("Replace the built-in layout “%s” with the panels of this workspace? \
                                    Deleting yours brings it back.").as_ptr(), name)
        } else {
            null_mut()
        };
        if !msg.is_null() {
            let ok = confirm(app,
                             if is_default { tr_static("Replace Default Layout") } else { tr_static("Replace Layout") },
                             msg, tr_static("_Replace"));
            gl::g_free(msg.cast());
            if !ok {
                gl::g_free(name.cast());
                name = null_mut();
                continue;
            }
        }
        break;
    }
    app_dialog_destroy(dlg.cast());
    if name.is_null() {
        return -1;
    }
    let mut index = 0;
    if is_default_name(name) {
        saved_layout_free(d.def.cast());
        d.def = layouts_capture(app, DEFAULT_NAME.as_ptr());
    } else {
        layout_store_put(d.layouts, layouts_capture(app, name));
        for i in 0..(*d.layouts).len {
            if gl::g_strcmp0((*layouts_at(d.layouts, i)).name, name) == 0 {
                index = i as c_int + 1;
            }
        }
    }
    gl::g_free(name.cast());
    save_store(d);
    index
}

/// A list row: the title above the layout's summary
///
/// # Safety
/// `title` a string, `l` a layout.
#[no_mangle]
pub unsafe extern "C" fn layouts_row_new(title: *const c_char, l: *const SavedLayout) -> *mut GtkWidget {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    gtk::gtk_widget_add_css_class(bx, c"layout-row".as_ptr());
    let name = gtk::gtk_label_new(title);
    gtk::gtk_widget_add_css_class(name, c"layout-name".as_ptr());
    gtk::gtk_label_set_xalign(name.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(name.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    let summary_text = saved_layout_summary(l);
    let summary = gtk::gtk_label_new(summary_text);
    gl::g_free(summary_text.cast());
    gtk::gtk_widget_add_css_class(summary, c"dim-label".as_ptr());
    gtk::gtk_widget_add_css_class(summary, c"layout-summary".as_ptr());
    gtk::gtk_label_set_xalign(summary.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(summary.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_box_append(bx.cast(), name);
    gtk::gtk_box_append(bx.cast(), summary);
    bx
}

unsafe extern "C" fn separator_header(row: *mut gtk::GtkListBoxRow, before: *mut gtk::GtkListBoxRow,
                                      data: *mut c_void) {
    let wanted = !before.is_null() && gtk::gtk_list_box_row_get_index(row) == data as isize as c_int;
    if !wanted {
        gtk::gtk_list_box_row_set_header(row, null_mut());
    } else if gtk::gtk_list_box_row_get_header(row).is_null() {
        gtk::gtk_list_box_row_set_header(row, gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL));
    }
}

/// Draw a separator above row index of list; a negative index removes it
///
/// # Safety
/// `list` a list box.
#[no_mangle]
pub unsafe extern "C" fn layouts_list_separate_at(list: *mut gtk::GtkListBox, index: c_int) {
    if index < 0 {
        gtk::gtk_list_box_set_header_func(list, None, null_mut(), None);
    } else {
        gtk::gtk_list_box_set_header_func(list, Some(separator_header), index as isize as *mut c_void, None);
    }
}

/// Title of a built-in preset's row, e.g. "Code (built-in)". Caller frees.
///
/// # Safety
/// `preset` a layout.
#[no_mangle]
pub unsafe extern "C" fn layouts_preset_title(preset: *const SavedLayout) -> *mut c_char {
    // TRANSLATORS: %s is the name of a layout that comes with the application
    gl::g_strdup_printf(tr("%s (built-in)").as_ptr(), (*preset).name)
}

/// Title of the default layout's row. Caller frees.
///
/// # Safety
/// `def` a layout.
#[no_mangle]
pub unsafe extern "C" fn layouts_default_title(def: *const SavedLayout) -> *mut c_char {
    gl::g_strdup(if layout_store_is_customized(def) != FALSE {
        tr_static("Default — new workspaces")
    } else {
        tr_static("Default — new workspaces (built-in)")
    })
}

unsafe fn fill_list(d: &mut LayoutsDialog, select_index: c_int) {
    // Remove the rows only: gtk_list_box_remove_all() also drops the placeholder
    let mut row = gtk::gtk_list_box_get_row_at_index(d.list, 0);
    while !row.is_null() {
        gtk::gtk_list_box_remove(d.list, row.cast());
        row = gtk::gtk_list_box_get_row_at_index(d.list, 0);
    }
    let title = layouts_default_title(d.def);
    gtk::gtk_list_box_append(d.list, layouts_row_new(title, d.def));
    gl::g_free(title.cast());
    for i in 0..(*d.layouts).len {
        let l = layouts_at(d.layouts, i);
        gtk::gtk_list_box_append(d.list, layouts_row_new((*l).name, l));
    }
    if !d.presets.is_null() {
        gl::g_ptr_array_unref(d.presets.cast());
    }
    d.presets = layout_store_presets(d.layouts);
    for i in 0..(*d.presets).len {
        let l = layouts_at(d.presets, i);
        let preset_title = layouts_preset_title(l);
        gtk::gtk_list_box_append(d.list, layouts_row_new(preset_title, l));
        gl::g_free(preset_title.cast());
    }
    layouts_list_separate_at(d.list, if (*d.presets).len > 0 { (*d.layouts).len as c_int + 1 } else { -1 });
    let n = ((*d.layouts).len + (*d.presets).len) as c_int + 1;
    gtk::gtk_list_box_select_row(d.list, gtk::gtk_list_box_get_row_at_index(d.list, select_index.clamp(0, n - 1)));
}

/// Index of the selected row (0 = default layout), -1 if none
unsafe fn selected_index(d: &LayoutsDialog) -> c_int {
    let row = gtk::gtk_list_box_get_selected_row(d.list);
    if !row.is_null() {
        gtk::gtk_list_box_row_get_index(row)
    } else {
        -1
    }
}

/// Row index: 0 the default, then the named layouts, then the presets
unsafe fn layout_at(d: &LayoutsDialog, index: c_int) -> *mut SavedLayout {
    if index == 0 {
        return d.def;
    }
    if index < 0 {
        return null_mut();
    }
    let mut i = index as u32 - 1;
    if i < (*d.layouts).len {
        return layouts_at(d.layouts, i);
    }
    i -= (*d.layouts).len;
    if !d.presets.is_null() && i < (*d.presets).len {
        layouts_at(d.presets, i)
    } else {
        null_mut()
    }
}

unsafe fn is_preset_index(d: &LayoutsDialog, index: c_int) -> bool {
    index > (*d.layouts).len as c_int
}

/// Delete removes a named layout; on the default layout it becomes Reset
unsafe extern "C" fn update_buttons(_list: *mut gtk::GtkListBox, row: *mut gtk::GtkListBoxRow, data: *mut c_void) {
    let d = &*(data as *const LayoutsDialog);
    let index = if !row.is_null() { gtk::gtk_list_box_row_get_index(row) } else { -1 };
    let del = app_dialog_get_widget_for_response(d.dialog.cast(), RESPONSE_DELETE);
    gtk::gtk_button_set_label(del.cast(), if index == 0 { tr_static("_Reset Default") } else { tr_static("_Delete") });
    gtk::gtk_widget_set_sensitive(del, ((index > 0 && !is_preset_index(d, index))
                                        || (index == 0 && layout_store_is_customized(d.def) != FALSE))
                                       as Gboolean);
    gtk::gtk_widget_set_sensitive(app_dialog_get_widget_for_response(d.dialog.cast(), APP_RESPONSE_OK),
                                  (index >= 0) as Gboolean);
}

/// Double click or Enter on a row applies it; a single click only selects it
unsafe extern "C" fn on_row_activated(_list: *mut gtk::GtkListBox, _row: *mut gtk::GtkListBoxRow, data: *mut c_void) {
    app_dialog_response(data, APP_RESPONSE_OK);
}

/// The Edit Layouts dialog: apply, save, delete, reset the default
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn layouts_show_dialog(app: *mut AppData) {
    if app.is_null() || (*app).current_ws < 0 || (*app).current_ws >= (*app).num_workspaces {
        return;
    }
    let path = layout_store_default_path();
    let mut d = LayoutsDialog { app, def: layout_store_load_default(path), layouts: layout_store_load(path),
                                presets: null_mut(), list: null_mut(), dialog: null_mut() };
    gl::g_free(path.cast());

    let dlg = app_dialog_new_empty(tr_static("Workspace Layouts"), (*app).window);
    app_dialog_add_button(dlg.cast(), tr_static("_Delete"), RESPONSE_DELETE);
    app_dialog_add_button(dlg.cast(), tr_static("_Save Current…"), RESPONSE_SAVE);
    app_dialog_add_button(dlg.cast(), tr_static("_Close"), APP_RESPONSE_CLOSE);
    app_dialog_add_button(dlg.cast(), tr_static("_Apply"), APP_RESPONSE_OK);
    d.dialog = dlg;
    gtk::gtk_widget_add_css_class(app_dialog_get_widget_for_response(dlg.cast(), RESPONSE_DELETE),
                                  c"destructive-action".as_ptr());
    gtk::gtk_widget_add_css_class(app_dialog_get_widget_for_response(dlg.cast(), APP_RESPONSE_OK),
                                  c"suggested-action".as_ptr());
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    app_dialog_set_width(dlg.cast(), 480);

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);
    margins(bx);
    let hint = gtk::gtk_label_new(tr_static("Select a layout, then Apply it to this workspace (or \
                                             double-click it). Save Current… replaces the selected \
                                             layout or adds a new one; the default layout is the one \
                                             new workspaces open with. Saving under the name of a \
                                             built-in layout replaces it."));
    gtk::gtk_widget_add_css_class(hint, c"dim-label".as_ptr());
    gtk::gtk_label_set_wrap(hint.cast(), TRUE);
    gtk::gtk_label_set_max_width_chars(hint.cast(), 58);
    gtk::gtk_label_set_xalign(hint.cast(), 0.0);
    gtk::gtk_box_append(bx.cast(), hint);

    let list = gtk::gtk_list_box_new();
    d.list = list.cast();
    gtk::gtk_widget_set_name(list, c"layout-list".as_ptr());
    gtk::gtk_list_box_set_selection_mode(d.list, gtk::GTK_SELECTION_SINGLE);
    gtk::gtk_list_box_set_activate_on_single_click(d.list, FALSE);
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_min_content_height(scroll.cast(), 180);
    gtk::gtk_scrolled_window_set_max_content_height(scroll.cast(), 360);
    gtk::gtk_scrolled_window_set_propagate_natural_height(scroll.cast(), TRUE);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), list);
    gtk::gtk_box_append(bx.cast(), scroll);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), bx);

    type RowHandler = unsafe extern "C" fn(*mut gtk::GtkListBox, *mut gtk::GtkListBoxRow, *mut c_void);
    let d_ptr: *mut LayoutsDialog = &mut d;
    let selected_id = gobject::g_signal_connect_data(
        list.cast(), c"row-selected".as_ptr(),
        Some(std::mem::transmute::<RowHandler, unsafe extern "C" fn()>(update_buttons)), d_ptr.cast(), None, 0);
    gobject::g_signal_connect_data(list.cast(), c"row-activated".as_ptr(),
                                   Some(std::mem::transmute::<RowHandler, unsafe extern "C" fn()>(on_row_activated)),
                                   dlg.cast(), None, 0);
    let d = &mut *d_ptr;
    fill_list(d, 0);

    let mut to_apply: *mut SavedLayout = null_mut();
    loop {
        let sel = gtk::gtk_list_box_get_selected_row(d.list);
        let resp = app_dialog_run(dlg.cast(), if !sel.is_null() { sel.cast() } else { list });
        let index = selected_index(d);
        let l = layout_at(d, index);
        if resp == RESPONSE_SAVE {
            let suggestion = if index == 0 {
                gl::g_strdup(default_name_shown())
            } else if !l.is_null() {
                gl::g_strdup((*l).name)
            } else {
                gl::g_strdup_printf(tr("Layout %u").as_ptr(), (*d.layouts).len + 1)
            };
            let saved = save_current(d, suggestion);
            gl::g_free(suggestion.cast());
            if saved >= 0 {
                fill_list(d, saved);
            }
        } else if resp == RESPONSE_DELETE && index == 0 {
            if confirm(app, tr_static("Reset Default Layout"),
                       tr_static("Reset the default layout of new workspaces to the built-in one \
                                  (explorer and preview, no terminal)?"),
                       tr_static("_Reset"))
            {
                saved_layout_free(d.def.cast());
                d.def = layout_store_builtin_default();
                save_store(d);
                fill_list(d, 0);
            }
        } else if resp == RESPONSE_DELETE && !l.is_null() && !is_preset_index(d, index) {
            let msg = gl::g_strdup_printf(tr("Delete the layout “%s”?").as_ptr(), (*l).name);
            if confirm(app, tr_static("Delete Layout"), msg, tr_static("_Delete")) {
                layout_store_remove(d.layouts, (*l).name);
                save_store(d);
                fill_list(d, index - 1);
            }
            gl::g_free(msg.cast());
        } else if resp == APP_RESPONSE_OK && !l.is_null() {
            to_apply = saved_layout_copy(l);
            break;
        } else if resp != APP_RESPONSE_OK {
            break;
        }
    }
    gobject::g_signal_handler_disconnect(list.cast(), selected_id);
    app_dialog_destroy(dlg.cast());
    gl::g_ptr_array_unref(d.layouts.cast());
    gl::g_ptr_array_unref(d.presets.cast());
    saved_layout_free(d.def.cast());
    if !to_apply.is_null() {
        layouts_apply(app, to_apply);
        saved_layout_free(to_apply.cast());
    }
}
