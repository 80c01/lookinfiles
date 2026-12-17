//! Path of the value at the cursor of a data preview (src/preview/preview_location.h):
//! PreviewDoc.paths ("$.servers[2].host" in JSON), followed as the cursor
//! moves: the preview bar shows it (APP_EVENT_PREVIEW_LOCATION when it
//! changes), y and Copy Path in the right-click menu copy it.

use crate::preview::preview_state::preview_state_path;
use crate::core::app_events::{app_emit, app_notice};
use crate::core::app_types::AppData;
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::preview::preview_doc::{preview_doc_add_path, preview_doc_free, preview_doc_new, preview_doc_path_at,
                                  PreviewDoc, PreviewPathPoint};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

/// APP_EVENT_PREVIEW_LOCATION (app_events.h)
const APP_EVENT_PREVIEW_LOCATION: c_int = 17;
/// GDK_KEY_y and the modifiers
const KEY_Y: c_uint = 0x079;
const GDK_SHIFT_MASK: c_uint = 1 << 0;
const GDK_CONTROL_MASK: c_uint = 1 << 2;
const GDK_ALT_MASK: c_uint = 1 << 3;

struct PreviewLocation {
    /// File whose paths are in shown
    shown_path: *mut c_char,
    /// Path points of the preview on screen (no text)
    shown: *mut PreviewDoc,
    /// Path at the cursor, or NULL
    current: *mut c_char,
    /// Buffer whose cursor is followed
    tracked: *mut gtk::GtkTextBuffer,
}

unsafe fn location_get(app: *mut AppData) -> *mut PreviewLocation {
    if (*app).preview_location.is_null() {
        (*app).preview_location = Box::into_raw(Box::new(PreviewLocation {
            shown_path: null_mut(),
            shown: null_mut(),
            current: null_mut(),
            tracked: null_mut(),
        }))
        .cast();
    }
    (*app).preview_location.cast()
}

/// Set the path at the cursor; the preview bar follows
unsafe fn set_current(app: *mut AppData, l: *mut PreviewLocation, path: *const c_char) {
    if glib::g_strcmp0(path, (*l).current) == 0 {
        return;
    }
    glib::g_free((*l).current.cast());
    (*l).current = glib::g_strdup(path);
    app_emit(app, APP_EVENT_PREVIEW_LOCATION);
}

unsafe fn update_current(app: *mut AppData) {
    let l = (*app).preview_location as *mut PreviewLocation;
    if l.is_null() || (*l).shown.is_null() {
        return;
    }
    let mut iter: gtk::GtkTextIter = std::mem::zeroed();
    let buffer = (*app).buffer as *mut gtk::GtkTextBuffer;
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut iter, gtk::gtk_text_buffer_get_insert(buffer));
    set_current(app, l, preview_doc_path_at((*l).shown, gtk::gtk_text_iter_get_offset(&iter)));
}

unsafe extern "C" fn on_cursor_moved(_buffer: *mut c_void, _pspec: *mut c_void, data: *mut c_void) {
    update_current(data as *mut AppData);
}

unsafe fn untrack(l: *mut PreviewLocation, app: *mut AppData) {
    let handler = on_cursor_moved as unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) as *mut c_void;
    gobject::g_signal_handlers_disconnect_matched((*l).tracked.cast(),
                                                  gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA, 0, 0,
                                                  null_mut(), handler, app.cast());
    gobject::g_object_remove_weak_pointer((*l).tracked.cast(),
                                          (&mut (*l).tracked as *mut *mut gtk::GtkTextBuffer).cast());
}

/// The preview now shows doc, the preview of the file at path (NULL:
/// something without paths)
///
/// # Safety
/// `app` the application's data; doc NULL or a PreviewDoc; path NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn preview_location_shown(app: *mut AppData, doc: *const PreviewDoc, path: *const c_char) {
    let l = location_get(app);
    preview_doc_free((*l).shown);
    (*l).shown = null_mut();
    glib::g_free((*l).shown_path.cast());
    (*l).shown_path = null_mut();
    if doc.is_null() || (*((*doc).paths as *mut glib::GArray)).len == 0 || path.is_null() {
        set_current(app, l, std::ptr::null());
        return;
    }
    (*l).shown_path = glib::g_strdup(path);
    (*l).shown = preview_doc_new();
    let paths = (*doc).paths as *mut glib::GArray;
    let points = std::slice::from_raw_parts((*paths).data as *const PreviewPathPoint, (*paths).len as usize);
    for point in points {
        preview_doc_add_path((*l).shown, point.start, point.path);
    }
    let buffer = (*app).buffer as *mut gtk::GtkTextBuffer;
    if (*l).tracked != buffer {
        if !(*l).tracked.is_null() {
            untrack(l, app);
        }
        (*l).tracked = buffer;
        gobject::g_object_add_weak_pointer((*l).tracked.cast(),
                                           (&mut (*l).tracked as *mut *mut gtk::GtkTextBuffer).cast());
        let handler = std::mem::transmute::<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void), unsafe extern "C" fn()>(
            on_cursor_moved,
        );
        gobject::g_signal_connect_data(buffer.cast(), c"notify::cursor-position".as_ptr(), Some(handler), app.cast(), None, 0);
    }
    update_current(app);
}

/// Path at the cursor of the file previewed now, or NULL
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn preview_location_current(app: *mut AppData) -> *const c_char {
    let l = if app.is_null() { null_mut() } else { (*app).preview_location as *mut PreviewLocation };
    if l.is_null() || (*l).shown.is_null() || glib::g_strcmp0((*l).shown_path, preview_state_path(app)) != 0 {
        return std::ptr::null();
    }
    (*l).current
}

/// Copy the path at the cursor to the clipboard (with a notice); FALSE if
/// there is none
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn preview_location_copy(app: *mut AppData) -> Gboolean {
    let path = preview_location_current(app);
    if path.is_null() {
        return FALSE;
    }
    gtk4::gdk::ffi::gdk_clipboard_set_text(gtk::gtk_widget_get_clipboard((*app).text_view.cast()), path);
    // TRANSLATORS: %s is the path of a JSON value ("$.servers[2].host")
    let format = tr("Copied %s");
    let notice = glib::g_strdup_printf(format.as_ptr(), path);
    app_notice(app, notice, FALSE);
    glib::g_free(notice.cast());
    TRUE
}

/// y in the preview; TRUE when handled (a path was copied)
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn preview_location_key(app: *mut AppData, keyval: c_uint, state: c_uint) -> Gboolean {
    if keyval != KEY_Y || (state & (GDK_CONTROL_MASK | GDK_ALT_MASK | GDK_SHIFT_MASK)) != 0 {
        return FALSE;
    }
    preview_location_copy(app)
}

/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn preview_location_free(app: *mut AppData) {
    let l = if app.is_null() { null_mut() } else { (*app).preview_location as *mut PreviewLocation };
    if l.is_null() {
        return;
    }
    if !(*l).tracked.is_null() {
        untrack(l, app);
    }
    preview_doc_free((*l).shown);
    glib::g_free((*l).shown_path.cast());
    glib::g_free((*l).current.cast());
    drop(Box::from_raw(l));
    (*app).preview_location = null_mut();
}
