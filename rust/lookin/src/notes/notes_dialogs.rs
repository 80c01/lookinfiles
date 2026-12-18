//! Notes view dialogs (notes/notes.rs): new or edited note and
//! notebook (title, type, icon), confirmations and notices.

use crate::core::app_types::AppData;
use crate::gettext::tr_static;
use crate::notes::note_types::{note_type_ext, note_type_name};
use crate::notes::notebook_icons::{notebook_icon_normalize, NOTEBOOK_ICONS};
use crate::notes::notes_store::NotebookItem;
use crate::theme::icons::{glyph_image_new, glyph_image_set};
use crate::theme::palette::{palette_color, PAL_FG_SUBTLE};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area, app_dialog_new_empty,
                             app_dialog_present, app_dialog_set_default_response};
use crate::widgets::icon_picker::icon_picker_new;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

pub(crate) use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
use crate::widgets::dialog::APP_RESPONSE_CLOSE;

pub(crate) use crate::notes::note_types::{NOTE_TYPE_CANVAS, NOTE_TYPE_COUNT, NOTE_TYPE_MARKDOWN,
                                          NOTE_TYPE_ORG, NOTE_TYPE_TEXT};

pub(crate) unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

/// g_strstrip() (a macro) of a copy
unsafe fn stripped_copy(text: *const c_char) -> *mut c_char {
    gffi::g_strchomp(gffi::g_strchug(gffi::g_strdup(text)))
}

unsafe fn has_char(s: *const c_char, c: u8) -> bool {
    !libc::strchr(s, c as c_int).is_null()
}

/// The dialog with Cancel and OK (ok_btn_text, or "_OK")
unsafe fn dialog_new(title: *const c_char, parent: *mut gtk::GtkWindow, ok_btn_text: *const c_char) -> *mut gtk::GtkWidget {
    let dlg = app_dialog_new_empty(title, parent);
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    app_dialog_add_button(dlg.cast(), if ok_btn_text.is_null() { tr_static("_OK") } else { ok_btn_text }, APP_RESPONSE_OK);
    dlg
}

/* ------------------------------------------------------------------------- */
/* Modal Dialog Helpers                                                      */
/* ------------------------------------------------------------------------- */

#[repr(C)]
struct SimpleDialogData {
    loop_: *mut gffi::GMainLoop,
    response: c_int,
}

unsafe extern "C" fn on_simple_dlg_response(_dlg: *mut c_void, response_id: c_int, user_data: *mut c_void) {
    let d = user_data as *mut SimpleDialogData;
    (*d).response = response_id;
    if gffi::g_main_loop_is_running((*d).loop_) != 0 {
        gffi::g_main_loop_quit((*d).loop_);
    }
}

unsafe fn notes_dialog_body(dlg: *mut gtk::GtkWidget) -> *mut gtk::GtkWidget {
    let content = app_dialog_get_content_area(dlg.cast());
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 10);
    gtk::gtk_widget_set_margin_top(bx, 14);
    gtk::gtk_widget_set_margin_bottom(bx, 14);
    gtk::gtk_widget_set_margin_start(bx, 16);
    gtk::gtk_widget_set_margin_end(bx, 16);
    gtk::gtk_box_append(content.cast(), bx);
    bx
}

struct NoteDialogData {
    loop_: *mut gffi::GMainLoop,
    response: c_int,
    entry: *mut gtk::GtkWidget,
    rb: [*mut gtk::GtkWidget; NOTE_TYPE_COUNT], // format radio buttons, by type
    preview_label: *mut gtk::GtkWidget,
}

/// Format choices of the note dialog, in display order
const NOTE_FORMATS: [c_int; 4] = [NOTE_TYPE_MARKDOWN, NOTE_TYPE_ORG, NOTE_TYPE_TEXT, NOTE_TYPE_CANVAS];

/// The label of a format choice
fn note_format_label(t: c_int) -> *const c_char {
    match t {
        NOTE_TYPE_MARKDOWN => tr_static("Markdown (.md - headings, lists, tables, images)"),
        NOTE_TYPE_ORG => tr_static("Org-mode (.org - Emacs tasks, TODOs, checkboxes, folding)"),
        NOTE_TYPE_TEXT => tr_static("Plain Text (.txt - unformatted plain text)"),
        _ => tr_static("Canvas (text boxes and pasted pictures placed freely)"),
    }
}

unsafe fn note_dialog_type(d: *const NoteDialogData) -> c_int {
    for t in 0..NOTE_TYPE_COUNT {
        let rb = (*d).rb[t];
        if !rb.is_null() && gtk::gtk_check_button_get_active(rb.cast()) != 0 {
            return t as c_int;
        }
    }
    NOTE_TYPE_MARKDOWN
}

unsafe fn update_note_dialog_preview(d: *mut NoteDialogData) {
    if (*d).preview_label.is_null() || (*d).entry.is_null() {
        return;
    }
    let text = gtk::gtk_editable_get_text((*d).entry.cast());
    let title = if text.is_null() { null_mut() } else { stripped_copy(text) };
    let disp_title = if !title.is_null() && *title != 0 { title as *const c_char } else { tr_static("Untitled") };

    let t = note_dialog_type(d);
    let ext = note_type_ext(t).as_ptr();

    let markup = gffi::g_markup_printf_escaped(c"%s <b>%s%s</b>  <span foreground=\"%s\">(%s)</span>".as_ptr(),
                                              tr_static("File Preview:"), disp_title, ext,
                                              palette_color(PAL_FG_SUBTLE as c_int).as_ptr(), note_type_name(t).as_ptr());
    gtk::gtk_label_set_markup((*d).preview_label.cast(), markup);
    gffi::g_free(markup.cast());
    gffi::g_free(title.cast());
}

unsafe extern "C" fn on_note_dlg_field_changed(_widget: *mut gtk::GtkWidget, user_data: *mut c_void) {
    update_note_dialog_preview(user_data.cast());
}

unsafe extern "C" fn on_note_dlg_response(_dlg: *mut c_void, response_id: c_int, user_data: *mut c_void) {
    let d = user_data as *mut NoteDialogData;
    (*d).response = response_id;
    if gffi::g_main_loop_is_running((*d).loop_) != 0 {
        gffi::g_main_loop_quit((*d).loop_);
    }
}

/// The note dialog (title, type); true on OK with *out_title (caller
/// frees) and *out_type. notebooks: when non-NULL, a "Notebook" drop-down
/// lists them, starts on *io_nb and returns the choice there (moving the
/// note); focus_notebook gives it the focus instead of the title
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn notes_prompt_note(parent_win: *mut gtk::GtkWindow, title: *const c_char, ok_btn_text: *const c_char,
                                       init_title: *const c_char, init_type: c_int, existing: bool,
                                       notebooks: *mut crate::notes::notes_store::GList, io_nb: *mut *mut NotebookItem, focus_notebook: bool,
                                       out_title: &mut *mut c_char, out_type: &mut c_int) -> bool {
    *out_title = null_mut();
    *out_type = init_type;

    let dlg = dialog_new(title, parent_win, ok_btn_text);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    let bx = notes_dialog_body(dlg);

    let lbl = gtk::gtk_label_new(tr_static("Note Title:"));
    gtk::gtk_widget_set_halign(lbl, gtk::GTK_ALIGN_START);
    gtk::gtk_box_append(bx.cast(), lbl);

    let entry = gtk::gtk_entry_new();
    if !init_title.is_null() {
        gtk::gtk_editable_set_text(entry.cast(), init_title);
    }
    gtk::gtk_entry_set_activates_default(entry.cast(), 1);
    gtk::gtk_box_append(bx.cast(), entry);

    let mut nb_dd: *mut gtk::GtkWidget = null_mut();
    let mut nb_items: Vec<*mut NotebookItem> = Vec::new();
    if !notebooks.is_null() && !io_nb.is_null() {
        let nb_lbl = gtk::gtk_label_new(tr_static("Notebook:"));
        gtk::gtk_widget_set_halign(nb_lbl, gtk::GTK_ALIGN_START);
        gtk::gtk_widget_set_margin_top(nb_lbl, 6);
        gtk::gtk_box_append(bx.cast(), nb_lbl);

        let mut labels: Vec<*const c_char> = Vec::new();
        let mut init_idx: c_uint = 0;
        let mut l = notebooks;
        while !l.is_null() {
            let nb = (*l).data as *mut NotebookItem;
            if nb == *io_nb {
                init_idx = nb_items.len() as c_uint;
            }
            nb_items.push(nb);
            labels.push((*nb).name);
            l = (*l).next;
        }
        labels.push(std::ptr::null());
        nb_dd = gtk::gtk_drop_down_new_from_strings(labels.as_ptr());
        gtk::gtk_drop_down_set_selected(nb_dd.cast(), init_idx);
        gtk::gtk_widget_set_tooltip_text(nb_dd, tr_static("Notebook the note belongs to: pick another one to move the note"));
        gtk::gtk_widget_set_sensitive(nb_dd, (nb_items.len() > 1) as c_int);
        gtk::gtk_box_append(bx.cast(), nb_dd);
    }

    let sep = gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL);
    gtk::gtk_widget_set_margin_top(sep, 6);
    gtk::gtk_widget_set_margin_bottom(sep, 6);
    gtk::gtk_box_append(bx.cast(), sep);

    let tlabel = gtk::gtk_label_new(tr_static("Select Note Format & Type:"));
    gtk::gtk_widget_set_halign(tlabel, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_add_css_class(tlabel, c"dim-label".as_ptr());
    gtk::gtk_box_append(bx.cast(), tlabel);

    let type_vbox = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 6);
    gtk::gtk_widget_set_margin_start(type_vbox, 8);

    let mut rb: [*mut gtk::GtkWidget; NOTE_TYPE_COUNT] = [null_mut(); NOTE_TYPE_COUNT];
    let mut group: *mut gtk::GtkWidget = null_mut();
    for t in NOTE_FORMATS {
        let b = gtk::gtk_check_button_new_with_label(note_format_label(t));
        rb[t as usize] = b;
        if !group.is_null() {
            gtk::gtk_check_button_set_group(b.cast(), group.cast());
        }
        group = b;
        // An existing note keeps the Canvas format, or never takes it: the
        // contents differ (a Canvas exports to Markdown from its menu)
        if existing && (t == NOTE_TYPE_CANVAS) != (init_type == NOTE_TYPE_CANVAS) {
            gtk::gtk_widget_set_sensitive(b, 0);
        }
        gtk::gtk_box_append(type_vbox.cast(), b);
    }
    let init = if (0..NOTE_TYPE_COUNT as c_int).contains(&init_type) { init_type } else { NOTE_TYPE_MARKDOWN };
    gtk::gtk_check_button_set_active(rb[init as usize].cast(), 1);
    gtk::gtk_box_append(bx.cast(), type_vbox);

    let sep2 = gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL);
    gtk::gtk_widget_set_margin_top(sep2, 6);
    gtk::gtk_widget_set_margin_bottom(sep2, 6);
    gtk::gtk_box_append(bx.cast(), sep2);

    let preview_label = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_widget_set_halign(preview_label, gtk::GTK_ALIGN_START);
    gtk::gtk_box_append(bx.cast(), preview_label);

    let mut d = NoteDialogData {
        loop_: gffi::g_main_loop_new(null_mut(), 0),
        response: APP_RESPONSE_CANCEL,
        entry,
        rb,
        preview_label,
    };
    let dp: *mut NoteDialogData = &mut d;

    update_note_dialog_preview(dp);

    connect(entry.cast(), c"changed", on_note_dlg_field_changed as *const (), dp.cast());
    for b in rb {
        connect(b.cast(), c"toggled", on_note_dlg_field_changed as *const (), dp.cast());
    }
    connect(dlg.cast(), c"response", on_note_dlg_response as *const (), dp.cast());

    app_dialog_present(dlg.cast());
    if focus_notebook && !nb_dd.is_null() && gtk::gtk_widget_get_sensitive(nb_dd) != 0 {
        gtk::gtk_widget_grab_focus(nb_dd);
    } else {
        gtk::gtk_widget_grab_focus(entry);
        if !init_title.is_null() {
            gtk::gtk_editable_select_region(entry.cast(), 0, -1);
        }
    }

    gffi::g_main_loop_run((*dp).loop_);
    gffi::g_main_loop_unref((*dp).loop_);

    let mut ok = false;
    if (*dp).response == APP_RESPONSE_OK {
        let raw = gtk::gtk_editable_get_text(entry.cast());
        if !raw.is_null() {
            let trimmed = stripped_copy(raw);
            if *trimmed != 0 && !has_char(trimmed, b'/') && !has_char(trimmed, b'\\') {
                *out_title = trimmed;
                *out_type = note_dialog_type(dp);
                if !nb_dd.is_null() {
                    let idx = gtk::gtk_drop_down_get_selected(nb_dd.cast()) as usize;
                    if idx < nb_items.len() {
                        *io_nb = nb_items[idx];
                    }
                }
                ok = true;
            } else {
                gffi::g_free(trimmed.cast());
            }
        }
    }

    app_dialog_destroy(dlg.cast());
    ok
}

struct NotebookDialogData {
    loop_: *mut gffi::GMainLoop,
    response: c_int,
    name_entry: *mut gtk::GtkWidget,
    icon: *const c_char, // selected NOTEBOOK_ICONS entry
    preview_icon: *mut gtk::GtkWidget,
    preview_label: *mut gtk::GtkWidget,
}

unsafe fn update_notebook_preview(d: *mut NotebookDialogData) {
    if (*d).preview_label.is_null() || (*d).name_entry.is_null() {
        return;
    }
    let name_text = gtk::gtk_editable_get_text((*d).name_entry.cast());
    let name_trimmed = if name_text.is_null() { null_mut() } else { stripped_copy(name_text) };
    let display_name =
        if !name_trimmed.is_null() && *name_trimmed != 0 { name_trimmed as *const c_char } else { tr_static("Notebook") };
    glyph_image_set((*d).preview_icon, (*d).icon);
    let markup = gffi::g_markup_printf_escaped(c"<b>%s</b>".as_ptr(), display_name);
    gtk::gtk_label_set_markup((*d).preview_label.cast(), markup);
    gffi::g_free(markup.cast());
    gffi::g_free(name_trimmed.cast());
}

unsafe extern "C" fn on_notebook_field_changed(_editable: *mut c_void, user_data: *mut c_void) {
    update_notebook_preview(user_data.cast());
}

unsafe extern "C" fn on_notebook_icon_changed(icon: *const c_char, user_data: *mut c_void) {
    let d = user_data as *mut NotebookDialogData;
    (*d).icon = icon;
    update_notebook_preview(d);
}

unsafe extern "C" fn on_notebook_dlg_response(_dlg: *mut c_void, response_id: c_int, user_data: *mut c_void) {
    let d = user_data as *mut NotebookDialogData;
    (*d).response = response_id;
    if gffi::g_main_loop_is_running((*d).loop_) != 0 {
        gffi::g_main_loop_quit((*d).loop_);
    }
}

/// The notebook dialog (name, icon); true on OK with *out_name and
/// *out_icon (caller frees)
pub(crate) unsafe fn notes_prompt_notebook(parent_win: *mut gtk::GtkWindow, title: *const c_char,
                                           ok_btn_text: *const c_char, init_name: *const c_char,
                                           init_icon: *const c_char, out_name: &mut *mut c_char,
                                           out_icon: &mut *mut c_char) -> bool {
    *out_name = null_mut();
    *out_icon = null_mut();

    let dlg = dialog_new(title, parent_win, ok_btn_text);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    let bx = notes_dialog_body(dlg);

    let mut d = NotebookDialogData {
        loop_: gffi::g_main_loop_new(null_mut(), 0),
        response: APP_RESPONSE_CANCEL,
        name_entry: null_mut(),
        icon: std::ptr::null(),
        preview_icon: null_mut(),
        preview_label: null_mut(),
    };
    let dp: *mut NotebookDialogData = &mut d;

    // 1. Notebook Name
    let name_lbl = gtk::gtk_label_new(tr_static("Notebook Name:"));
    gtk::gtk_widget_set_halign(name_lbl, gtk::GTK_ALIGN_START);
    gtk::gtk_box_append(bx.cast(), name_lbl);

    let name_entry = gtk::gtk_entry_new();
    if !init_name.is_null() {
        gtk::gtk_editable_set_text(name_entry.cast(), init_name);
    }
    gtk::gtk_entry_set_activates_default(name_entry.cast(), 1);
    gtk::gtk_box_append(bx.cast(), name_entry);
    (*dp).name_entry = name_entry;

    // 2. Icon: one toggle button per theme icon, 11 per row
    let icon_lbl = gtk::gtk_label_new(tr_static("Notebook Icon:"));
    gtk::gtk_widget_set_halign(icon_lbl, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_margin_top(icon_lbl, 6);
    gtk::gtk_box_append(bx.cast(), icon_lbl);

    (*dp).icon = notebook_icon_normalize(crate::glib::cstr(init_icon)).as_ptr();
    // icon_picker_new() keeps the strings, static, not the array
    let grid = icon_picker_new(NOTEBOOK_ICONS.iter().map(|i| i.as_ptr()).chain([std::ptr::null()]).collect::<Vec<_>>().as_ptr(), (*dp).icon, Some(on_notebook_icon_changed), dp.cast());
    gtk::gtk_box_append(bx.cast(), grid);

    // Live Preview: the row as the explorer will show it
    let prev_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_set_margin_top(prev_box, 8);
    gtk::gtk_widget_set_margin_bottom(prev_box, 4);
    gtk::gtk_box_append(prev_box.cast(), gtk::gtk_label_new(tr_static("Preview:")));
    (*dp).preview_icon = glyph_image_new((*dp).icon);
    gtk::gtk_box_append(prev_box.cast(), (*dp).preview_icon);
    let prev_lbl = gtk::gtk_label_new(c"".as_ptr());
    gtk::gtk_widget_set_halign(prev_lbl, gtk::GTK_ALIGN_START);
    gtk::gtk_box_append(prev_box.cast(), prev_lbl);
    gtk::gtk_box_append(bx.cast(), prev_box);
    (*dp).preview_label = prev_lbl;

    connect(name_entry.cast(), c"changed", on_notebook_field_changed as *const (), dp.cast());
    connect(dlg.cast(), c"response", on_notebook_dlg_response as *const (), dp.cast());

    update_notebook_preview(dp);

    app_dialog_present(dlg.cast());
    gtk::gtk_widget_grab_focus(name_entry);
    if !init_name.is_null() {
        gtk::gtk_editable_select_region(name_entry.cast(), 0, -1);
    }

    gffi::g_main_loop_run((*dp).loop_);
    gffi::g_main_loop_unref((*dp).loop_);

    let mut success = false;
    if (*dp).response == APP_RESPONSE_OK {
        let raw_name = gtk::gtk_editable_get_text(name_entry.cast());
        let trimmed = if raw_name.is_null() { null_mut() } else { stripped_copy(raw_name) };
        if !trimmed.is_null()
            && *trimmed != 0
            && !has_char(trimmed, b'/')
            && !has_char(trimmed, b'\\')
            && libc::strcmp(trimmed, c".".as_ptr()) != 0
            && libc::strcmp(trimmed, c"..".as_ptr()) != 0
        {
            *out_name = trimmed;
            *out_icon = gffi::g_strdup((*dp).icon);
            success = true;
        } else {
            gffi::g_free(trimmed.cast());
        }
    }

    app_dialog_destroy(dlg.cast());
    success
}

/// Ask before an action; true on OK (destructive: a red OK button)
pub(crate) unsafe fn notes_confirm(app: *mut AppData, title: *const c_char, message: *const c_char,
                                   ok_label: *const c_char, destructive: bool) -> bool {
    let dlg = app_dialog_new_empty(title, if app.is_null() { null_mut() } else { (*app).window });
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    let ok_btn = app_dialog_add_button(dlg.cast(), ok_label, APP_RESPONSE_OK);
    gtk::gtk_widget_add_css_class(ok_btn,
                                  if destructive { c"destructive-action".as_ptr() } else { c"suggested-action".as_ptr() });
    app_dialog_set_default_response(dlg.cast(), if destructive { APP_RESPONSE_CANCEL } else { APP_RESPONSE_OK });

    let bx = notes_dialog_body(dlg);
    let lbl = gtk::gtk_label_new(message);
    gtk::gtk_label_set_wrap(lbl.cast(), 1);
    gtk::gtk_label_set_max_width_chars(lbl.cast(), 55);
    gtk::gtk_widget_set_halign(lbl, gtk::GTK_ALIGN_START);
    gtk::gtk_box_append(bx.cast(), lbl);

    let mut d = SimpleDialogData { loop_: gffi::g_main_loop_new(null_mut(), 0), response: APP_RESPONSE_CANCEL };
    let dp: *mut SimpleDialogData = &mut d;
    connect(dlg.cast(), c"response", on_simple_dlg_response as *const (), dp.cast());

    app_dialog_present(dlg.cast());
    gffi::g_main_loop_run((*dp).loop_);
    gffi::g_main_loop_unref((*dp).loop_);
    app_dialog_destroy(dlg.cast());

    (*dp).response == APP_RESPONSE_OK
}

unsafe extern "C" fn on_notice_response(dlg: *mut c_void, _response_id: c_int, _data: *mut c_void) {
    app_dialog_destroy(dlg);
}

/// Information message with a single Close button
pub(crate) unsafe fn notes_notice(app: *mut AppData, title: *const c_char, message: *const c_char) {
    let dlg = app_dialog_new_empty(title, if app.is_null() { null_mut() } else { (*app).window });
    app_dialog_add_button(dlg.cast(), tr_static("_Close"), APP_RESPONSE_CLOSE);
    let bx = notes_dialog_body(dlg);
    let lbl = gtk::gtk_label_new(message);
    gtk::gtk_label_set_wrap(lbl.cast(), 1);
    gtk::gtk_label_set_xalign(lbl.cast(), 0.0);
    gtk::gtk_box_append(bx.cast(), lbl);
    connect(dlg.cast(), c"response", on_notice_response as *const (), null_mut());
    app_dialog_present(dlg.cast());
}
