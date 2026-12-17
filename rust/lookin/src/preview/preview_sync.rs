//! The preview kept on the line being edited (src/preview/preview_sync.h).
//! A file shown again (saved, changed on disk, re-rendered after a fold or
//! m) keeps the line at the top of the view instead of going back to the
//! start; the preview of a file open in an editor follows the editor's
//! cursor, its line shown at the height of the cursor in the editor.
//! Rendered documents map their source lines (MdOut.sources), text
//! previews are shown line by line, other previews keep their offset.
//!
//! Written on the C API of GTK, as the C was.

use crate::preview::preview_state::{preview_state_page, preview_state_path};
use crate::core::app_types::{AppData, EditorTab};
use crate::markup::md_out::{md_source_line, md_source_offset, MdOut};
use crate::preview::preview_folding::preview_folding_restoring;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use std::ptr::null_mut;

type Gboolean = glib::gboolean;

const SYNC_MARK: &std::ffi::CStr = c"preview-sync";
/// Frames the view is kept on the line while the new preview is laid out
const SETTLE_FRAMES: c_int = 60;
/// Height in the view of a line asked for (preview_sync_goto_line())
const GOTO_ALIGN: f64 = 0.3;

struct PreviewSync {
    /// File in the preview
    path: *mut c_char,
    /// Its page (mailbox messages)
    page: c_uint,
    /// MdSource of a rendered document, or NULL
    sources: *mut glib::GArray,
    /// Text shown line by line from this buffer line, or -1
    first_line: c_int,
    /// The view goes back to a line once shown
    keep: bool,
    /// The place below is kept for the next preview of path
    restore: bool,
    /// Source line at the top of the view, or -1
    restore_line: c_int,
    /// Else the offset at the top
    restore_offset: c_int,
    /// Pixels from the top of that line to the top of the view
    restore_delta: c_int,
    /// Scroll once the new preview is in the buffer
    idle_id: c_uint,
    /// Or at the next frame, if it comes first
    shown_tick_id: c_uint,
    /// Tick callback keeping the view on the line
    settle_id: c_uint,
    /// And its "layout" handler, placing it before paint
    settle_clock: *mut gdk::GdkFrameClock,
    settle_layout: c_ulong,
    /// Height of the line in the view
    settle_align: f64,
    /// Or pixels of it above the top of the view (-1: align)
    settle_delta: c_int,
    /// Document height at the last frame
    settle_upper: f64,
    /// Frames left, and frames with the height unchanged
    settle_frames: c_int,
    settle_stable: c_int,
    /// Offset last scrolled to for the editor's cursor
    synced_offset: c_int,
    /// Editor buffer of path whose cursor is followed (a weak pointer)
    tracked: *mut gtk::GtkTextBuffer,
    /// Window whose focus is watched (a weak pointer)
    window: *mut gtk::GtkWindow,
    focus_handler: c_ulong,
    /// The next load of this file opens on goto_line
    goto_path: *mut c_char,
    /// Source line, -1: none
    goto_line: c_int,
    /// The load under way opens on goto_line
    goto_load: bool,
    /// Scroll there once the preview is in the buffer
    goto_scroll: bool,
}

unsafe fn sync_get(app: *mut AppData) -> *mut PreviewSync {
    if (*app).preview_sync.is_null() {
        (*app).preview_sync = Box::into_raw(Box::new(PreviewSync {
            path: null_mut(),
            page: 0,
            sources: null_mut(),
            first_line: -1,
            keep: false,
            restore: false,
            restore_line: 0,
            restore_offset: 0,
            restore_delta: 0,
            idle_id: 0,
            shown_tick_id: 0,
            settle_id: 0,
            settle_clock: null_mut(),
            settle_layout: 0,
            settle_align: 0.0,
            settle_delta: 0,
            settle_upper: 0.0,
            settle_frames: 0,
            settle_stable: 0,
            synced_offset: -1,
            tracked: null_mut(),
            window: null_mut(),
            focus_handler: 0,
            goto_path: null_mut(),
            goto_line: -1,
            goto_load: false,
            goto_scroll: false,
        }))
        .cast();
    }
    (*app).preview_sync.cast()
}

unsafe fn text_view(app: *mut AppData) -> *mut gtk::GtkTextView {
    (*app).text_view.cast()
}

/// Offset in the preview of source line line, -1 if the preview has no lines
unsafe fn line_offset(app: *mut AppData, s: *mut PreviewSync, line: c_int) -> c_int {
    if !(*s).sources.is_null() {
        return md_source_offset((*s).sources.cast(), line);
    }
    if (*s).first_line < 0 {
        return -1;
    }
    let mut iter = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_iter_at_line((*app).buffer, &mut iter, (*s).first_line.wrapping_add(line));
    gtk::gtk_text_iter_get_offset(&iter)
}

/// Source line at offset of the preview, -1 if the preview has no lines
unsafe fn offset_line(app: *mut AppData, s: *mut PreviewSync, offset: c_int) -> c_int {
    if !(*s).sources.is_null() {
        return md_source_line((*s).sources.cast(), offset);
    }
    if (*s).first_line < 0 {
        return -1;
    }
    let mut iter = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_iter_at_offset((*app).buffer, &mut iter, offset);
    (gtk::gtk_text_iter_get_line(&iter) - (*s).first_line).max(0)
}

fn rect() -> gdk::GdkRectangle {
    gdk::GdkRectangle { x: 0, y: 0, width: 0, height: 0 }
}

/// Scroll the view to the mark at once, with the heights of the lines known
/// now: at height align, or the top of its line delta pixels above the top
/// of the view when delta >= 0
unsafe fn place_view(view: *mut gtk::GtkTextView, mark: *mut gtk::GtkTextMark, align: f64, delta: c_int) {
    let vadj = gtk::gtk_scrollable_get_vadjustment(view.cast());
    if vadj.is_null() {
        return;
    }
    let mut iter = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_iter_at_mark(gtk::gtk_text_view_get_buffer(view), &mut iter, mark);
    let mut visible = rect();
    let mut line = rect();
    gtk::gtk_text_view_get_visible_rect(view, &mut visible);
    let top = if delta >= 0 {
        let (mut y, mut height) = (0, 0);
        gtk::gtk_text_view_get_line_yrange(view, &iter, &mut y, &mut height);
        f64::from(y) + f64::from(delta)
    } else {
        // As gtk_text_view_scroll_to_mark()
        gtk::gtk_text_view_get_iter_location(view, &iter, &mut line);
        f64::from(line.y) - align * f64::from(visible.height - line.height)
    };
    let lower = gtk::gtk_adjustment_get_lower(vadj);
    let max = (gtk::gtk_adjustment_get_upper(vadj) - gtk::gtk_adjustment_get_page_size(vadj)).max(lower);
    let current = gtk::gtk_adjustment_get_value(vadj);
    // CLAMP: max first, then min, as the macro does
    let mut value = current + (top - f64::from(visible.y));
    value = if value > max { max } else if value < lower { lower } else { value };
    if (value - current).abs() >= 1.0 {
        gtk::gtk_adjustment_set_value(vadj, value);
    }
}

/// Scroll the view to the mark (see place_view()). Not with
/// gtk_text_view_scroll_to_mark() for a place kept: done later, once the
/// lines are laid out, it would put the text of the line at the top, not
/// its margin above.
unsafe fn scroll_to_sync_mark(view: *mut gtk::GtkTextView, mark: *mut gtk::GtkTextMark, align: f64, delta: c_int) {
    if delta >= 0 {
        place_view(view, mark, align, delta);
    } else {
        gtk::gtk_text_view_scroll_to_mark(view, mark, 0.0, 1, 0.0, align);
    }
}

/// Show offset of the preview at height align of the view (0: top, 1:
/// bottom), or delta pixels of its line above the top of the view when
/// delta >= 0
unsafe fn scroll_to(app: *mut AppData, offset: c_int, align: f64, delta: c_int) {
    let mut iter = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_iter_at_offset((*app).buffer, &mut iter, offset);
    let mut mark = gtk::gtk_text_buffer_get_mark((*app).buffer, SYNC_MARK.as_ptr());
    if mark.is_null() {
        mark = gtk::gtk_text_buffer_create_mark((*app).buffer, SYNC_MARK.as_ptr(), &iter, 1);
    } else {
        gtk::gtk_text_buffer_move_mark((*app).buffer, mark, &iter);
    }
    scroll_to_sync_mark(text_view(app), mark, align, delta);
}

/// The lines of a new preview get their real height over a few frames (the
/// view estimates the lines not laid out yet): scroll to the line again at
/// each frame until the height of the document stops changing
unsafe extern "C" fn settle_tick(widget: *mut gtk::GtkWidget, _clock: *mut gdk::GdkFrameClock, data: *mut c_void) -> Gboolean {
    let app: *mut AppData = data.cast();
    let s: *mut PreviewSync = (*app).preview_sync.cast();
    let vadj = gtk::gtk_scrollable_get_vadjustment(widget.cast());
    let upper = if vadj.is_null() { 0.0 } else { gtk::gtk_adjustment_get_upper(vadj) };
    (*s).settle_stable = if upper == (*s).settle_upper { (*s).settle_stable + 1 } else { 0 };
    (*s).settle_upper = upper;
    let mark = gtk::gtk_text_buffer_get_mark((*app).buffer, SYNC_MARK.as_ptr());
    if !mark.is_null() {
        scroll_to_sync_mark(widget.cast(), mark, (*s).settle_align, (*s).settle_delta);
    }
    if mark.is_null() || (*s).settle_stable >= 3 || {
        (*s).settle_frames -= 1;
        (*s).settle_frames <= 0
    } {
        (*s).settle_id = 0; // removed by returning
        settle_stop(app, s);
        return glib::GFALSE;
    }
    glib::GTRUE
}

/// After the view laid out the lines on screen, before the frame is
/// painted: the scroll of the tick was made with heights still estimated
unsafe extern "C" fn on_settle_layout(_clock: *mut gdk::GdkFrameClock, data: *mut c_void) {
    let app: *mut AppData = data.cast();
    let s: *mut PreviewSync = (*app).preview_sync.cast();
    let mark = gtk::gtk_text_buffer_get_mark((*app).buffer, SYNC_MARK.as_ptr());
    if !mark.is_null() {
        place_view(text_view(app), mark, (*s).settle_align, (*s).settle_delta);
    }
}

unsafe fn settle_stop(app: *mut AppData, s: *mut PreviewSync) {
    if (*s).settle_id != 0 {
        gtk::gtk_widget_remove_tick_callback((*app).text_view, (*s).settle_id);
        (*s).settle_id = 0;
    }
    if !(*s).settle_clock.is_null() {
        gobject::g_signal_handler_disconnect((*s).settle_clock.cast(), (*s).settle_layout);
        gobject::g_object_unref((*s).settle_clock.cast());
        (*s).settle_clock = null_mut();
    }
}

/// scroll_to() on a preview just put in the buffer
unsafe fn scroll_settled(app: *mut AppData, s: *mut PreviewSync, offset: c_int, align: f64, delta: c_int) {
    scroll_to(app, offset, align, delta);
    (*s).settle_align = align;
    (*s).settle_delta = delta;
    (*s).settle_upper = -1.0;
    (*s).settle_stable = 0;
    (*s).settle_frames = SETTLE_FRAMES;
    if (*s).settle_id == 0 {
        (*s).settle_id = gtk::gtk_widget_add_tick_callback((*app).text_view, Some(settle_tick), app.cast(), None);
    }
    let clock = gtk::gtk_widget_get_frame_clock((*app).text_view);
    if (*s).settle_clock.is_null() && !clock.is_null() {
        (*s).settle_clock = gobject::g_object_ref(clock.cast()).cast();
        let handler = std::mem::transmute::<unsafe extern "C" fn(*mut gdk::GdkFrameClock, *mut c_void), unsafe extern "C" fn()>(
            on_settle_layout,
        );
        (*s).settle_layout = gobject::g_signal_connect_data(clock.cast(), c"layout".as_ptr(), Some(handler), app.cast(),
                                                            None, gobject::G_CONNECT_AFTER);
    }
}

/// The editor tab of buffer that has its cursor (a split view shares it)
unsafe fn cursor_tab(app: *mut AppData, buffer: *mut gtk::GtkTextBuffer) -> *mut EditorTab {
    let mut found: *mut EditorTab = null_mut();
    let mut l = (*app).editors;
    while !buffer.is_null() && !l.is_null() {
        let t: *mut EditorTab = (*l).data.cast();
        if !t.is_null() && (*t).buffer == buffer && !(*t).view.is_null() {
            if (*t).view_passive == 0 {
                return t;
            }
            if found.is_null() {
                found = t;
            }
        }
        l = (*l).next;
    }
    found
}

/// Bring the line of the editor's cursor into the preview, at the height of
/// the cursor in the editor; FALSE if the preview has no lines
unsafe fn scroll_to_cursor(app: *mut AppData, s: *mut PreviewSync, tab: *mut EditorTab, settle: bool) -> bool {
    let mut cursor = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut cursor, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    let offset = line_offset(app, s, gtk::gtk_text_iter_get_line(&cursor));
    if offset < 0 {
        return false;
    }
    if offset == (*s).synced_offset {
        return true; // same block (a paragraph is one point)
    }
    (*s).synced_offset = offset;
    let mut visible = rect();
    let mut line = rect();
    gtk::gtk_text_view_get_visible_rect((*tab).view.cast(), &mut visible);
    gtk::gtk_text_view_get_iter_location((*tab).view.cast(), &cursor, &mut line);
    let align = if visible.height > 0 {
        (f64::from(line.y - visible.y) / f64::from(visible.height)).clamp(0.0, 1.0)
    } else {
        0.3
    };
    if settle {
        scroll_settled(app, s, offset, align, -1);
    } else {
        settle_stop(app, s);
        scroll_to(app, offset, align, -1);
    }
    true
}

unsafe extern "C" fn on_editor_cursor_moved(buffer: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    let app: *mut AppData = data.cast();
    let s: *mut PreviewSync = (*app).preview_sync.cast();
    let tab = cursor_tab(app, buffer.cast());
    // The user moves in the editor while the preview is on screen
    if s.is_null()
        || (*s).idle_id != 0
        || !(*s).keep
        || tab.is_null()
        || glib::g_strcmp0((*tab).path, (*s).path) != 0
        || glib::g_strcmp0(preview_state_path(app), (*s).path) != 0
        || gtk::gtk_widget_has_focus((*tab).view) == 0
        || gtk::gtk_widget_get_mapped((*app).text_view) == 0
    {
        return;
    }
    scroll_to_cursor(app, s, tab, false);
}

unsafe fn weak_slot<T>(slot: *mut *mut T) -> *mut glib::gpointer {
    slot.cast()
}

unsafe fn untrack(app: *mut AppData, s: *mut PreviewSync) {
    if !(*s).tracked.is_null() {
        gobject::g_signal_handlers_disconnect_matched(
            (*s).tracked.cast(),
            gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA,
            0,
            0,
            null_mut(),
            on_editor_cursor_moved as *mut c_void,
            app.cast(),
        );
        gobject::g_object_remove_weak_pointer((*s).tracked.cast(), weak_slot(&mut (*s).tracked));
        (*s).tracked = null_mut();
    }
}

/// Follow the cursor of the editor of the file shown, if one is open
unsafe fn track_editor(app: *mut AppData, s: *mut PreviewSync) {
    let mut buffer: *mut gtk::GtkTextBuffer = null_mut();
    let mut l = (*app).editors;
    while !(*s).path.is_null() && !l.is_null() {
        let t: *mut EditorTab = (*l).data.cast();
        if !t.is_null() && !(*t).buffer.is_null() && glib::g_strcmp0((*t).path, (*s).path) == 0 {
            buffer = (*t).buffer;
            break;
        }
        l = (*l).next;
    }
    if buffer == (*s).tracked {
        return;
    }
    untrack(app, s);
    if !buffer.is_null() {
        (*s).tracked = buffer;
        gobject::g_object_add_weak_pointer(buffer.cast(), weak_slot(&mut (*s).tracked));
        let handler = std::mem::transmute::<
            unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void),
            unsafe extern "C" fn(),
        >(on_editor_cursor_moved);
        gobject::g_signal_connect_data(buffer.cast(), c"notify::cursor-position".as_ptr(), Some(handler), app.cast(),
                                       None, 0);
    }
}

unsafe extern "C" fn on_focus_changed(_window: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    let app: *mut AppData = data.cast();
    if !(*app).preview_sync.is_null() {
        track_editor(app, (*app).preview_sync.cast());
    }
}

/// The new preview is in the buffer: back to the place kept when the file
/// was shown again (saved: the view does not move), else to the editor's
/// cursor when the file is being edited
unsafe fn scroll_when_shown(app: *mut AppData) {
    let s: *mut PreviewSync = (*app).preview_sync.cast();
    if (*s).idle_id != 0 {
        glib::g_source_remove((*s).idle_id);
        (*s).idle_id = 0;
    }
    if (*s).shown_tick_id != 0 {
        gtk::gtk_widget_remove_tick_callback((*app).text_view, (*s).shown_tick_id);
        (*s).shown_tick_id = 0;
    }
    track_editor(app, s);
    if (*s).goto_scroll {
        (*s).goto_scroll = false;
        (*s).restore = false;
        let offset = line_offset(app, s, (*s).goto_line);
        if offset >= 0 {
            scroll_settled(app, s, offset, GOTO_ALIGN, -1);
        }
        return;
    }
    let tab = cursor_tab(app, (*s).tracked);
    let editing = !tab.is_null()
        && gtk::gtk_widget_has_focus((*app).text_view) == 0
        && (gtk::gtk_widget_has_focus((*tab).view) != 0 || tab == (*app).last_focused_editor)
        && gtk::gtk_widget_get_mapped((*tab).view) != 0;
    if (*s).restore {
        let offset = if (*s).restore_line >= 0 { line_offset(app, s, (*s).restore_line) } else { -1 };
        scroll_settled(app, s, if offset >= 0 { offset } else { (*s).restore_offset }, 0.0, (*s).restore_delta);
    } else if editing {
        scroll_to_cursor(app, s, tab, true);
    }
    (*s).restore = false;
}

unsafe extern "C" fn shown_idle(data: *mut c_void) -> Gboolean {
    let app: *mut AppData = data.cast();
    (*(*app).preview_sync.cast::<PreviewSync>()).idle_id = 0; // removed by returning
    scroll_when_shown(app);
    glib::GFALSE
}

/// The frame clock may paint before the idle runs: the view would show the
/// top of the new preview for a frame
unsafe extern "C" fn shown_tick(_widget: *mut gtk::GtkWidget, _clock: *mut gdk::GdkFrameClock, data: *mut c_void) -> Gboolean {
    let app: *mut AppData = data.cast();
    (*(*app).preview_sync.cast::<PreviewSync>()).shown_tick_id = 0;
    scroll_when_shown(app);
    glib::GFALSE
}

/// The next preview of path (the load that follows) opens on its source
/// line line (0-based), a third down the view; line -1: none asked for
///
/// # Safety
/// `app` the application's data; path NULL or a string.
#[no_mangle]
pub unsafe extern "C" fn preview_sync_goto_line(app: *mut AppData, path: *const c_char, line: c_int) {
    let s = sync_get(app);
    glib::g_free((*s).goto_path.cast());
    (*s).goto_path = if !path.is_null() && line >= 0 { glib::g_strdup(path) } else { null_mut() };
    (*s).goto_line = if (*s).goto_path.is_null() { -1 } else { line };
}

/// The preview starts building the file at path (its old content is still
/// on screen): remember where the view is when path is the file shown
///
/// # Safety
/// `app` the application's data with its text view; path NULL or a string.
#[no_mangle]
pub unsafe extern "C" fn preview_sync_loading(app: *mut AppData, path: *const c_char) {
    let s = sync_get(app);
    (*s).restore = false;
    // The line asked for is for the next load of its file only: a reload
    // (saved, m) keeps its place
    (*s).goto_load = !(*s).goto_path.is_null() && glib::g_strcmp0(path, (*s).goto_path) == 0;
    glib::g_free((*s).goto_path.cast());
    (*s).goto_path = null_mut();
    if (*s).goto_load {
        return;
    }
    if path.is_null()
        || glib::g_strcmp0(path, (*s).path) != 0
        || glib::g_strcmp0(path, preview_state_path(app)) != 0
        || preview_state_page(app) != (*s).page
        || preview_folding_restoring(app, path) != 0
        || gtk::gtk_widget_get_mapped((*app).text_view) == 0
    {
        return; // another file or page, or a fold change keeping its own place
    }
    let view = text_view(app);
    let mut visible = rect();
    gtk::gtk_text_view_get_visible_rect(view, &mut visible);
    let mut top = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_view_get_iter_at_location(view, &mut top, visible.x, visible.y);
    (*s).restore_offset = gtk::gtk_text_iter_get_offset(&top);
    (*s).restore_line = offset_line(app, s, (*s).restore_offset);
    // The place within the line kept (a paragraph, a PDF page)
    let anchor = if (*s).restore_line >= 0 { line_offset(app, s, (*s).restore_line) } else { (*s).restore_offset };
    let mut iter = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_iter_at_offset((*app).buffer, &mut iter, if anchor >= 0 { anchor } else { (*s).restore_offset });
    let (mut y, mut height) = (0, 0);
    gtk::gtk_text_view_get_line_yrange(view, &iter, &mut y, &mut height);
    (*s).restore_delta = (visible.y - y).max(0);
    (*s).restore = true;
}

/// The preview of path goes into the buffer: the view starts at the top,
/// then goes back to the line kept or to the editor's cursor. md: the
/// rendered document, or NULL; keep FALSE: the preview opens at its own
/// place
///
/// # Safety
/// `app` the application's data with its text view; path NULL or a
/// string; md NULL or a rendered document.
#[no_mangle]
pub unsafe extern "C" fn preview_sync_showing(app: *mut AppData, path: *const c_char, md: *const MdOut, keep: Gboolean) {
    let s = sync_get(app);
    let keep = keep != 0;
    settle_stop(app, s);
    let hadj = gtk::gtk_scrollable_get_hadjustment((*app).text_view.cast());
    if !hadj.is_null() {
        gtk::gtk_adjustment_set_value(hadj, gtk::gtk_adjustment_get_lower(hadj));
    }
    let vadj = gtk::gtk_scrollable_get_vadjustment((*app).text_view.cast());
    if !vadj.is_null() {
        gtk::gtk_adjustment_set_value(vadj, gtk::gtk_adjustment_get_lower(vadj));
    }
    (*s).restore = (*s).restore && keep && glib::g_strcmp0(path, (*s).path) == 0;
    (*s).goto_scroll = (*s).goto_load && keep;
    if glib::g_strcmp0(path, (*s).path) != 0 {
        glib::g_free((*s).path.cast());
        (*s).path = glib::g_strdup(path);
    }
    (*s).page = preview_state_page(app);
    if !(*s).sources.is_null() {
        glib::g_array_unref((*s).sources);
        (*s).sources = null_mut();
    }
    if !md.is_null() && !(*md).sources.is_null() && (*(*md).sources).len > 0 {
        (*s).sources = glib::g_array_copy((*md).sources.cast());
    }
    (*s).first_line = -1;
    (*s).synced_offset = -1;
    (*s).keep = keep;
    if (*s).focus_handler == 0 && !(*app).window.is_null() {
        (*s).window = (*app).window;
        gobject::g_object_add_weak_pointer((*s).window.cast(), weak_slot(&mut (*s).window));
        let handler = std::mem::transmute::<
            unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void),
            unsafe extern "C" fn(),
        >(on_focus_changed);
        (*s).focus_handler = gobject::g_signal_connect_data((*s).window.cast(), c"notify::focus-widget".as_ptr(),
                                                            Some(handler), app.cast(), None, 0);
    }
    if keep && (*s).idle_id == 0 {
        // Before the frame: the view is not drawn at the top first
        (*s).idle_id = glib::g_idle_add_full(glib::G_PRIORITY_HIGH_IDLE, Some(shown_idle), app.cast(), None);
        (*s).shown_tick_id = gtk::gtk_widget_add_tick_callback((*app).text_view, Some(shown_tick), app.cast(), None);
    }
}

/// The preview shows the file as text, line by line from buffer line
/// first_line
///
/// # Safety
/// `app` the application's data.
#[no_mangle]
pub unsafe extern "C" fn preview_sync_text_lines(app: *mut AppData, first_line: c_int) {
    (*sync_get(app)).first_line = first_line;
}

/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn preview_sync_free(app: *mut AppData) {
    let s: *mut PreviewSync = if app.is_null() { null_mut() } else { (*app).preview_sync.cast() };
    if s.is_null() {
        return;
    }
    if (*s).idle_id != 0 {
        glib::g_source_remove((*s).idle_id);
    }
    if (*s).shown_tick_id != 0 {
        gtk::gtk_widget_remove_tick_callback((*app).text_view, (*s).shown_tick_id);
    }
    settle_stop(app, s);
    if !(*s).window.is_null() {
        gobject::g_signal_handler_disconnect((*s).window.cast(), (*s).focus_handler);
        gobject::g_object_remove_weak_pointer((*s).window.cast(), weak_slot(&mut (*s).window));
    }
    untrack(app, s);
    if !(*s).sources.is_null() {
        glib::g_array_unref((*s).sources);
    }
    glib::g_free((*s).path.cast());
    glib::g_free((*s).goto_path.cast());
    drop(Box::from_raw(s));
    (*app).preview_sync = null_mut();
}

