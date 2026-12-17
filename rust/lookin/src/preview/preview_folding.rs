//! Folding of the structured previews that record fold points
//! (src/preview/preview_folding.h; PreviewDoc.folds: JSON objects and
//! arrays...). The fold state is kept per file for the session; Tab folds or
//! opens the block at the cursor (the enclosing one from a line of values),
//! Shift+Tab cycles the level: the outer members only, two levels,
//! everything open. Each change builds the preview again with the new state
//! (APP_EVENT_PREVIEW_STALE) and keeps the cursor on the block, at the same
//! height in the view.
//!
//! Written on the C API of GTK, as the C was.

use crate::preview::preview_state::preview_state_path;
use crate::core::app_events::app_emit;
use crate::core::app_types::AppData;
use crate::markup::html_tags::{tag_make, TagVal::S};
use crate::preview::preview_doc::{
    preview_doc_add_fold, preview_doc_fold_at, preview_doc_fold_find, preview_doc_free, preview_doc_new,
    preview_fold_copy, preview_fold_free, preview_fold_new, preview_fold_toggle, PreviewDoc, PreviewFold,
    PreviewFoldPoint,
};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

type Gboolean = glib::gboolean;

/// APP_EVENT_PREVIEW_STALE (app_events.h)
const APP_EVENT_PREVIEW_STALE: c_int = 6;
/// PREVIEW_FOLD_AUTO, PREVIEW_FOLD_OPEN (preview_doc.h)
const PREVIEW_FOLD_AUTO: c_int = 0;
const PREVIEW_FOLD_OPEN: c_int = c_int::MAX;
/// PREVIEW_FOLD_MARK_OPEN (▾), PREVIEW_FOLD_MARK_CLOSED (▸)
const MARK_OPEN: u32 = 0x25BE;
const MARK_CLOSED: u32 = 0x25B8;

struct PreviewFolding {
    /// path -> PreviewFold* changed by hand
    files: *mut glib::GHashTable,
    /// File whose blocks are in shown
    shown_path: *mut c_char,
    /// Fold points of the preview on screen (no text)
    shown: *mut PreviewDoc,
    /// File of the fold change being built
    focus_path: *mut c_char,
    /// Ids of the blocks at the cursor, innermost first
    focus: *mut glib::GPtrArray,
    /// Height of the cursor line in the view, 0 (top) to 1
    focus_align: f64,
    /// Buffer whose cursor is followed (a weak pointer)
    tracked: *mut gtk::GtkTextBuffer,
    /// The cursor line and its block are highlighted
    marked: bool,
}

unsafe extern "C" fn fold_free(data: *mut c_void) {
    preview_fold_free(data.cast());
}

unsafe fn folding_get(app: *mut AppData) -> *mut PreviewFolding {
    if (*app).preview_folding.is_null() {
        let files = glib::g_hash_table_new_full(Some(glib::g_str_hash), Some(glib::g_str_equal), Some(glib::g_free),
                                                Some(fold_free));
        (*app).preview_folding = Box::into_raw(Box::new(PreviewFolding {
            files,
            shown_path: null_mut(),
            shown: null_mut(),
            focus_path: null_mut(),
            focus: null_mut(),
            focus_align: 0.0,
            tracked: null_mut(),
            marked: false,
        }))
        .cast();
    }
    (*app).preview_folding.cast()
}

unsafe fn folding_of(app: *mut AppData) -> *mut PreviewFolding {
    if app.is_null() {
        null_mut()
    } else {
        (*app).preview_folding.cast()
    }
}

unsafe fn folds(doc: *const PreviewDoc) -> &'static [PreviewFoldPoint] {
    let a = (*doc).folds as *mut glib::GArray;
    if a.is_null() || (*a).len == 0 {
        return &[];
    }
    std::slice::from_raw_parts((*a).data as *const PreviewFoldPoint, (*a).len as usize)
}

/// A copy of the fold state of a file for the preview worker (free with
/// preview_fold_free()), NULL if it was never changed
///
/// # Safety
/// `app` NULL or the application's data; path NULL or a string.
#[no_mangle]
pub unsafe extern "C" fn preview_folding_state(app: *mut AppData, path: *const c_char) -> *mut PreviewFold {
    let f = folding_of(app);
    if f.is_null() || path.is_null() {
        return null_mut();
    }
    preview_fold_copy(glib::g_hash_table_lookup((*f).files, path.cast()).cast())
}

/// Put the cursor on the first of the focus blocks still shown
unsafe fn restore_focus(app: *mut AppData, f: *mut PreviewFolding) {
    let focus = (*f).focus;
    for i in 0..(*focus).len as usize {
        let point = preview_doc_fold_find((*f).shown, *(*focus).pdata.add(i) as *const c_char);
        if point.is_null() {
            continue;
        }
        let mut iter = std::mem::zeroed::<gtk::GtkTextIter>();
        gtk::gtk_text_buffer_get_iter_at_offset((*app).buffer, &mut iter, (*point).start);
        gtk::gtk_text_buffer_place_cursor((*app).buffer, &iter);
        gtk::gtk_text_view_scroll_to_mark((*app).text_view.cast(), gtk::gtk_text_buffer_get_insert((*app).buffer), 0.0,
                                          1, 0.0, (*f).focus_align);
        return;
    }
}

/// Highlight the line of the cursor and the block Tab acts on from it
unsafe fn update_marks(app: *mut AppData) {
    let f = folding_of(app);
    if f.is_null() || ((*f).shown.is_null() && !(*f).marked) {
        return;
    }
    let buffer = (*app).buffer;
    let scope = tag_make(buffer, c"fold_scope", true, &[(c"paragraph-background", S(c"@bg_block"))]);
    let line = tag_make(buffer, c"fold_cursor_line", true, &[(c"paragraph-background", S(c"@bg_hover"))]);
    let mut start = std::mem::zeroed::<gtk::GtkTextIter>();
    let mut end = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_bounds(buffer, &mut start, &mut end);
    gtk::gtk_text_buffer_remove_tag(buffer, scope, &start, &end);
    gtk::gtk_text_buffer_remove_tag(buffer, line, &start, &end);
    (*f).marked = false;
    if (*f).shown.is_null() {
        return;
    }
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut start, gtk::gtk_text_buffer_get_insert(buffer));
    gtk::gtk_text_iter_set_line_offset(&mut start, 0);
    let point = preview_doc_fold_at((*f).shown, gtk::gtk_text_iter_get_offset(&start));
    if !point.is_null() {
        let mut first = std::mem::zeroed::<gtk::GtkTextIter>();
        let mut last = std::mem::zeroed::<gtk::GtkTextIter>();
        gtk::gtk_text_buffer_get_iter_at_offset(buffer, &mut first, (*point).start);
        gtk::gtk_text_buffer_get_iter_at_offset(buffer, &mut last, (*point).end);
        gtk::gtk_text_buffer_apply_tag(buffer, scope, &first, &last);
    }
    end = start;
    gtk::gtk_text_iter_forward_to_line_end(&mut end);
    gtk::gtk_text_tag_set_priority(line, gtk::gtk_text_tag_table_get_size(gtk::gtk_text_buffer_get_tag_table(buffer)) - 1);
    gtk::gtk_text_buffer_apply_tag(buffer, line, &start, &end);
    (*f).marked = true;
}

unsafe extern "C" fn on_cursor_moved(_buffer: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    update_marks(data.cast());
}

unsafe fn untrack(app: *mut AppData, f: *mut PreviewFolding) {
    if !(*f).tracked.is_null() {
        gobject::g_signal_handlers_disconnect_matched(
            (*f).tracked.cast(),
            gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA,
            0,
            0,
            null_mut(),
            on_cursor_moved as *mut c_void,
            app.cast(),
        );
        gobject::g_object_remove_weak_pointer((*f).tracked.cast(), &mut (*f).tracked as *mut _ as *mut *mut c_void);
        (*f).tracked = null_mut();
    }
}

/// The preview now shows doc, the preview of the file at path (NULL:
/// something without fold points): its blocks are what Tab acts on; after
/// a fold change, the cursor goes back to the block it was on
///
/// # Safety
/// `app` the application's data; doc NULL or a document; path NULL or a
/// string.
#[no_mangle]
pub unsafe extern "C" fn preview_folding_shown(app: *mut AppData, doc: *const PreviewDoc, path: *const c_char) {
    let f = folding_get(app);
    if !(*f).shown.is_null() {
        preview_doc_free((*f).shown);
        (*f).shown = null_mut();
    }
    glib::g_free((*f).shown_path.cast());
    (*f).shown_path = null_mut();
    if doc.is_null() || folds(doc).is_empty() || path.is_null() {
        if !(*app).buffer.is_null() {
            update_marks(app);
        }
        return;
    }
    (*f).shown_path = glib::g_strdup(path);
    (*f).shown = preview_doc_new();
    for point in folds(doc) {
        preview_doc_add_fold((*f).shown, point.start, point.end, point.id, point.folded);
    }
    if !(*f).focus.is_null() && glib::g_strcmp0((*f).focus_path, (*f).shown_path) == 0 {
        restore_focus(app, f);
    }
    if !(*f).focus.is_null() {
        glib::g_ptr_array_unref((*f).focus);
        (*f).focus = null_mut();
    }
    glib::g_free((*f).focus_path.cast());
    (*f).focus_path = null_mut();
    if (*f).tracked != (*app).buffer {
        untrack(app, f);
        (*f).tracked = (*app).buffer;
        gobject::g_object_add_weak_pointer((*f).tracked.cast(), &mut (*f).tracked as *mut _ as *mut *mut c_void);
        let handler = std::mem::transmute::<
            unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void),
            unsafe extern "C" fn(),
        >(on_cursor_moved);
        gobject::g_signal_connect_data((*app).buffer.cast(), c"notify::cursor-position".as_ptr(), Some(handler),
                                       app.cast(), None, 0);
    }
    update_marks(app);
}

/// A fold change of the file at path is being built: the cursor will go
/// back to its block
///
/// # Safety
/// `app` NULL or the application's data; path NULL or a string.
#[no_mangle]
pub unsafe extern "C" fn preview_folding_restoring(app: *mut AppData, path: *const c_char) -> Gboolean {
    let f = folding_of(app);
    (!f.is_null() && !(*f).focus.is_null() && glib::g_strcmp0((*f).focus_path, path) == 0) as Gboolean
}

/// Remember the blocks at the cursor and its height, for after the rebuild
unsafe fn keep_focus(app: *mut AppData, f: *mut PreviewFolding, offset: c_int) {
    if !(*f).focus.is_null() {
        glib::g_ptr_array_unref((*f).focus);
    }
    (*f).focus = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
    let mut point = preview_doc_fold_at((*f).shown, offset);
    while !point.is_null() {
        glib::g_ptr_array_add((*f).focus, glib::g_strdup((*point).id).cast());
        // The next enclosing block starts before this one
        let mut outer: *const PreviewFoldPoint = std::ptr::null();
        for p in folds((*f).shown) {
            if p.start < (*point).start && p.end >= (*point).end && (outer.is_null() || p.start > (*outer).start) {
                outer = p;
            }
        }
        point = outer;
    }
    glib::g_free((*f).focus_path.cast());
    (*f).focus_path = glib::g_strdup((*f).shown_path);

    let view = (*app).text_view as *mut gtk::GtkTextView;
    let mut iter = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_iter_at_offset((*app).buffer, &mut iter, offset);
    let mut visible = std::mem::zeroed::<gdk::GdkRectangle>();
    let mut line = std::mem::zeroed::<gdk::GdkRectangle>();
    gtk::gtk_text_view_get_visible_rect(view, &mut visible);
    gtk::gtk_text_view_get_iter_location(view, &iter, &mut line);
    (*f).focus_align = if visible.height > 0 {
        ((line.y - visible.y) as f64 / visible.height as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
}

/// Shift+Tab: outer members only, two levels, everything open
fn next_level(level: c_int) -> c_int {
    match level {
        1 => 2,
        2 => PREVIEW_FOLD_OPEN,
        _ => 1,
    }
}

/// The fold state of the file shown, created on the first change
unsafe fn shown_fold(f: *mut PreviewFolding) -> *mut PreviewFold {
    let mut fold = glib::g_hash_table_lookup((*f).files, (*f).shown_path.cast()) as *mut PreviewFold;
    if fold.is_null() {
        fold = preview_fold_new(PREVIEW_FOLD_AUTO);
        glib::g_hash_table_insert((*f).files, glib::g_strdup((*f).shown_path).cast(), fold.cast());
    }
    fold
}

/// The fold points of the preview on screen, or NULL
unsafe fn shown_folding(app: *mut AppData) -> *mut PreviewFolding {
    let f = folding_of(app);
    if f.is_null() || (*f).shown.is_null() || glib::g_strcmp0((*f).shown_path, preview_state_path(app)) != 0 {
        return null_mut();
    }
    f
}

/// Fold or open point, keeping the cursor on it
unsafe fn toggle_point(app: *mut AppData, f: *mut PreviewFolding, point: *const PreviewFoldPoint) {
    let start = (*point).start;
    preview_fold_toggle(shown_fold(f), (*point).id);
    keep_focus(app, f, start);
    app_emit(app, APP_EVENT_PREVIEW_STALE);
}

/// Click at (x, y) in the preview (widget coordinates): on the twisty of a
/// block (PREVIEW_FOLD_MARK_*), folds or opens it; TRUE when handled
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn preview_folding_click(app: *mut AppData, x: f64, y: f64) -> Gboolean {
    let f = shown_folding(app);
    if f.is_null() {
        return 0;
    }
    let view = (*app).text_view as *mut gtk::GtkTextView;
    let mut bx = 0;
    let mut by = 0;
    gtk::gtk_text_view_window_to_buffer_coords(view, gtk::GTK_TEXT_WINDOW_WIDGET, x as c_int, y as c_int, &mut bx,
                                               &mut by);
    let mut iter = std::mem::zeroed::<gtk::GtkTextIter>();
    if gtk::gtk_text_view_get_iter_at_location(view, &mut iter, bx, by) == 0 {
        return 0;
    }
    let c = gtk::gtk_text_iter_get_char(&iter);
    if c != MARK_OPEN && c != MARK_CLOSED {
        return 0;
    }
    gtk::gtk_text_iter_set_line_offset(&mut iter, 0);
    let offset = gtk::gtk_text_iter_get_offset(&iter);
    let point = preview_doc_fold_at((*f).shown, offset);
    if point.is_null() || (*point).start != offset {
        return 0; // a twisty in the text, not on the first line of a block
    }
    toggle_point(app, f, point);
    1
}

/// Tab / Shift+Tab in the preview; TRUE when handled (the preview shows fold
/// points)
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn preview_folding_key(app: *mut AppData, keyval: c_uint, state: gdk::GdkModifierType)
                                             -> Gboolean {
    let f = shown_folding(app);
    if f.is_null() || (state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK)) != 0 {
        return 0;
    }
    let tab = keyval == gdk::GDK_KEY_Tab as c_uint || keyval == gdk::GDK_KEY_KP_Tab as c_uint;
    let back = keyval == gdk::GDK_KEY_ISO_Left_Tab as c_uint || (tab && (state & gdk::GDK_SHIFT_MASK) != 0);
    if !back && !tab {
        return 0;
    }
    let buffer = (*app).buffer;
    let mut iter = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut iter, gtk::gtk_text_buffer_get_insert(buffer));
    gtk::gtk_text_iter_set_line_offset(&mut iter, 0); // blocks start at the start of their line
    let offset = gtk::gtk_text_iter_get_offset(&iter);
    let point = preview_doc_fold_at((*f).shown, offset);
    if !back && point.is_null() {
        return 1; // not in a block (the header line)
    }
    if !back {
        toggle_point(app, f, point);
        return 1;
    }
    let fold = shown_fold(f);
    (*fold).level = next_level((*fold).level);
    glib::g_hash_table_remove_all((*fold).toggled.cast());
    keep_focus(app, f, offset);
    app_emit(app, APP_EVENT_PREVIEW_STALE);
    1
}

/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn preview_folding_free(app: *mut AppData) {
    let f = folding_of(app);
    if f.is_null() {
        return;
    }
    untrack(app, f);
    glib::g_hash_table_destroy((*f).files);
    if !(*f).shown.is_null() {
        preview_doc_free((*f).shown);
    }
    glib::g_free((*f).shown_path.cast());
    glib::g_free((*f).focus_path.cast());
    if !(*f).focus.is_null() {
        glib::g_ptr_array_unref((*f).focus);
    }
    drop(Box::from_raw(f));
    (*app).preview_folding = null_mut();
}
