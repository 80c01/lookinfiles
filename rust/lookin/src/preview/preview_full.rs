//! "Load Whole File" bar of the preview (src/preview/preview_full.h): shown
//! above a preview that stops before the end of the file (large text files
//! show their first PREVIEW_BYTES, PDF documents their first pages,
//! presentations draw their first slides); its button previews the file
//! again, read to the end (after a confirmation above 64 MB or 100 pages or
//! slides). The request holds for that file until another one is selected.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_events::app_emit;
use crate::core::app_types::AppData;
use crate::gettext::{ntr, tr_static};
use crate::preview::preview_doc::PreviewDoc;
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_get_widget_for_response, app_dialog_new_empty, app_dialog_run,
                             app_dialog_set_default_response};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_long, c_ulong, c_void};
use std::ptr::null_mut;

/// Above this size, ask first: showing the text can freeze the window a while
const PREVIEW_FULL_CONFIRM_BYTES: i64 = 64 * 1024 * 1024;
/// Above this count of pages or slides, ask first: their pictures take memory
const PREVIEW_FULL_CONFIRM_PICTURES: i64 = 100;

/// PreviewFullUnit of the header
pub const PREVIEW_FULL_BYTES: c_int = 0;
pub const PREVIEW_FULL_PAGES: c_int = 1;
pub const PREVIEW_FULL_SLIDES: c_int = 2;

/// APP_EVENT_PREVIEW_STALE (app_events.h)
const APP_EVENT_PREVIEW_STALE: c_int = 6;

/// APP_RESPONSE_* (dialog.h)
const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;

struct PreviewFull {
    app: *mut AppData,
    bar: *mut gtk::GtkWidget,
    label: *mut gtk::GtkWidget,
    button: *mut gtk::GtkWidget,
    /// File of the partial preview the bar is about
    shown_path: *mut c_char,
    /// Its size, or its pages or slides
    total: i64,
    unit: c_int,
    /// File to read to the end, or NULL
    wanted_path: *mut c_char,
}

extern "C" {
    fn g_format_size(size: u64) -> *mut c_char;
}

unsafe extern "C" fn preview_full_free(data: *mut c_void) {
    let pf = Box::from_raw(data as *mut PreviewFull);
    // The C left app->preview_full pointing at the freed bar: later calls
    // read freed memory
    if !pf.app.is_null() && (*pf.app).preview_full == data {
        (*pf.app).preview_full = null_mut();
    }
    glib::g_free(pf.shown_path.cast());
    glib::g_free(pf.wanted_path.cast());
}

/// TRUE if the user still wants a file of this size in the preview
unsafe fn confirm_large(pf: *mut PreviewFull) -> bool {
    let dlg = app_dialog_new_empty(tr_static("Load Whole File"), (*(*pf).app).window);
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    app_dialog_add_button(dlg.cast(), tr_static("_Load"), APP_RESPONSE_OK);
    let size = g_format_size((*pf).total as u64);
    let message = if (*pf).unit == PREVIEW_FULL_BYTES {
        glib::g_strdup_printf(tr_static("This file is %s. Showing all of it may make the window \
                                         unresponsive for a while. Load it anyway?"),
                              size)
    } else {
        let n = (*pf).total as c_ulong;
        let format = if (*pf).unit == PREVIEW_FULL_PAGES {
            ntr("This document has %lu page. Drawing all of them takes a lot of memory and may make the window \
                 unresponsive for a while. Load them anyway?",
                "This document has %lu pages. Drawing all of them takes a lot of memory and may make the window \
                 unresponsive for a while. Load them anyway?",
                n as u64)
        } else {
            ntr("This presentation has %lu slide. Drawing all of them takes a lot of memory and may make the \
                 window unresponsive for a while. Load them anyway?",
                "This presentation has %lu slides. Drawing all of them takes a lot of memory and may make the \
                 window unresponsive for a while. Load them anyway?",
                n as u64)
        };
        glib::g_strdup_printf(format.as_ptr(), n)
    };
    let label = gtk::gtk_label_new(message);
    glib::g_free(message.cast());
    glib::g_free(size.cast());
    gtk::gtk_label_set_wrap(label.cast(), 1);
    gtk::gtk_label_set_max_width_chars(label.cast(), 60);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_set_margin_top(label, 14);
    gtk::gtk_widget_set_margin_bottom(label, 14);
    gtk::gtk_widget_set_margin_start(label, 16);
    gtk::gtk_widget_set_margin_end(label, 16);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), label);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_CANCEL);
    let response = app_dialog_run(dlg.cast(), app_dialog_get_widget_for_response(dlg.cast(), APP_RESPONSE_CANCEL));
    app_dialog_destroy(dlg.cast());
    response == APP_RESPONSE_OK
}

unsafe extern "C" fn on_load_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let pf = data as *mut PreviewFull;
    if (*pf).shown_path.is_null() {
        return;
    }
    let path = glib::g_strdup((*pf).shown_path);
    let confirm_above =
        if (*pf).unit == PREVIEW_FULL_BYTES { PREVIEW_FULL_CONFIRM_BYTES } else { PREVIEW_FULL_CONFIRM_PICTURES };
    let mut go = (*pf).total <= confirm_above || confirm_large(pf);
    // Still the same preview after the dialog
    go = go && glib::g_strcmp0((*pf).shown_path, path) == 0;
    glib::g_free(path.cast());
    if !go {
        return;
    }
    glib::g_free((*pf).wanted_path.cast());
    (*pf).wanted_path = glib::g_strdup((*pf).shown_path);
    gtk::gtk_label_set_text((*pf).label.cast(), tr_static("Loading the whole file…"));
    gtk::gtk_widget_set_sensitive((*pf).button, 0);
    app_emit((*pf).app, APP_EVENT_PREVIEW_STALE);
}

/// Put the bar above content (the preview's text area); returns the box to
/// put in its place
///
/// # Safety
/// `app` the application's data; content a widget.
#[no_mangle]
pub unsafe extern "C" fn preview_full_wrap(app: *mut AppData, content: *mut gtk::GtkWidget) -> *mut gtk::GtkWidget {
    let pf = Box::into_raw(Box::new(PreviewFull {
        app,
        bar: null_mut(),
        label: null_mut(),
        button: null_mut(),
        shown_path: null_mut(),
        total: 0,
        unit: PREVIEW_FULL_BYTES,
        wanted_path: null_mut(),
    }));
    (*app).preview_full = pf.cast();

    (*pf).bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_widget_add_css_class((*pf).bar, c"preview-full-bar".as_ptr());
    (*pf).label = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_label_set_xalign((*pf).label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize((*pf).label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand((*pf).label, 1);
    gtk::gtk_box_append((*pf).bar.cast(), (*pf).label);
    (*pf).button = gtk::gtk_button_new_with_label(tr_static("Load Whole File"));
    gtk::gtk_widget_set_focusable((*pf).button, 0);
    gtk::gtk_widget_set_tooltip_text((*pf).button, tr_static("Load Whole File into the Preview"));
    let handler = std::mem::transmute::<unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void), unsafe extern "C" fn()>(
        on_load_clicked,
    );
    gobject::g_signal_connect_data((*pf).button.cast(), c"clicked".as_ptr(), Some(handler), pf.cast(), None, 0);
    gtk::gtk_box_append((*pf).bar.cast(), (*pf).button);
    gtk::gtk_widget_set_visible((*pf).bar, 0);

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_hexpand(bx, 1);
    gtk::gtk_widget_set_vexpand(bx, 1);
    gtk::gtk_box_append(bx.cast(), (*pf).bar);
    gtk::gtk_box_append(bx.cast(), content);
    gobject::g_object_set_data_full(bx.cast(), c"preview-full".as_ptr(), pf.cast(), Some(preview_full_free));
    bx
}

/// The preview of path shows shown of its total bytes: the bar is shown
/// while shown < total (shown < 0: hide it)
///
/// # Safety
/// `app` the application's data; path NULL or a string.
#[no_mangle]
pub unsafe extern "C" fn preview_full_update(app: *mut AppData, path: *const c_char, shown: i64, total: i64) {
    preview_full_update_count(app, path, shown, total, PREVIEW_FULL_BYTES);
}

/// The viewer's preview of path: doc (may be NULL) with slides only listed
/// (PreviewDoc.parts_drawn), else text_shown bytes of total (< 0: whole)
///
/// # Safety
/// `app` the application's data; path NULL or a string; doc NULL or a
/// PreviewDoc.
#[no_mangle]
pub unsafe extern "C" fn preview_full_update_shown(app: *mut AppData, path: *const c_char, doc: *const PreviewDoc,
                                                   text_shown: i64, total: i64) {
    if !doc.is_null() && (*doc).parts_drawn < (*doc).parts {
        preview_full_update_count(app, path, (*doc).parts_drawn as i64, (*doc).parts as i64, PREVIEW_FULL_SLIDES);
    } else {
        preview_full_update_count(app, path, text_shown, total, PREVIEW_FULL_BYTES);
    }
}

/// preview_full_update(), counting unit
///
/// # Safety
/// `app` the application's data; path NULL or a string.
#[no_mangle]
pub unsafe extern "C" fn preview_full_update_count(app: *mut AppData, path: *const c_char, shown: i64, total: i64,
                                                   unit: c_int) {
    let pf = (*app).preview_full as *mut PreviewFull;
    if pf.is_null() {
        return;
    }
    if path.is_null() || shown < 0 || shown >= total {
        gtk::gtk_widget_set_visible((*pf).bar, 0);
        glib::g_free((*pf).shown_path.cast());
        (*pf).shown_path = null_mut();
        return;
    }
    if glib::g_strcmp0((*pf).shown_path, path) != 0 {
        glib::g_free((*pf).shown_path.cast());
        (*pf).shown_path = glib::g_strdup(path);
    }
    (*pf).total = total;
    (*pf).unit = unit;
    let text = if unit == PREVIEW_FULL_BYTES {
        let s = g_format_size(shown as u64);
        let t = g_format_size(total as u64);
        let text = glib::g_strdup_printf(tr_static("Partial preview: %1$s of %2$s shown"), s, t);
        glib::g_free(t.cast());
        glib::g_free(s.cast());
        text
    } else if unit == PREVIEW_FULL_PAGES {
        let format = ntr("Partial preview: %1$ld of %2$ld page shown", "Partial preview: %1$ld of %2$ld pages shown",
                         total as c_ulong as u64);
        glib::g_strdup_printf(format.as_ptr(), shown as c_long, total as c_long)
    } else {
        let format = ntr("Partial preview: %1$ld of %2$ld slide drawn", "Partial preview: %1$ld of %2$ld slides drawn",
                         total as c_ulong as u64);
        glib::g_strdup_printf(format.as_ptr(), shown as c_long, total as c_long)
    };
    gtk::gtk_label_set_text((*pf).label.cast(), text);
    glib::g_free(text.cast());
    gtk::gtk_widget_set_sensitive((*pf).button, 1);
    gtk::gtk_widget_set_visible((*pf).bar, 1);
}

/// TRUE if the whole of path was asked for
///
/// # Safety
/// `app` the application's data; path NULL or a string.
#[no_mangle]
pub unsafe extern "C" fn preview_full_wanted(app: *mut AppData, path: *const c_char) -> glib::gboolean {
    let pf = (*app).preview_full as *mut PreviewFull;
    (!pf.is_null() && !path.is_null() && glib::g_strcmp0((*pf).wanted_path, path) == 0) as glib::gboolean
}

/// Another entry is previewed: hide the bar, forget a request for another
/// file
///
/// # Safety
/// `app` the application's data; path NULL or a string.
#[no_mangle]
pub unsafe extern "C" fn preview_full_reset(app: *mut AppData, path: *const c_char) {
    let pf = (*app).preview_full as *mut PreviewFull;
    if pf.is_null() {
        return;
    }
    if glib::g_strcmp0((*pf).wanted_path, path) != 0 {
        glib::g_free((*pf).wanted_path.cast());
        (*pf).wanted_path = null_mut();
    }
    if glib::g_strcmp0((*pf).shown_path, path) != 0 {
        preview_full_update(app, null_mut(), -1, 0);
    }
}
