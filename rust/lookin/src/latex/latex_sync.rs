//! The PDF preview follows the cursor of a LaTeX source (src/latex/latex_sync.h)
//!
//! Written on the C API of GTK and GIO, as the C was.

use crate::editor::editor::editor_open_at;
use crate::preview::pdf::{pdf_preview_page_at, pdf_preview_point_align, pdf_preview_show_point};
use crate::preview::preview_state::{preview_state_path, preview_state_raw};
use crate::core::app_types::{AppData, EditorTab};
use crate::latex::latex_synctex::{latex_synctex_edit_arg, latex_synctex_file, latex_synctex_parse_edit,
                                  latex_synctex_parse_view};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Gboolean = gffi::gboolean;

/// Pause after a cursor move before asking SyncTeX
const SYNC_DELAY_MS: c_uint = 120;
/// The place is shown again this long after the pages change (the view
/// estimates the height of the pages not laid out yet)
const SETTLE_MS: c_uint = 100;
const SETTLE_TIMES: c_int = 3;
/// After a compilation, the new pages are followed this long
const BUILD_FOLLOW_US: i64 = 4 * 1_000_000;

#[repr(C)]
struct LatexSync {
    app: *mut AppData,
    window: *mut gtk::GtkWindow,      // window whose focus is watched, NULL once destroyed
    focus_handler: std::ffi::c_ulong,
    tracked: *mut gtk::GtkTextBuffer, // buffer of the .tex tab followed (weak), or NULL
    delay_id: c_uint,                 // SyncTeX asked after a pause
    running: *mut gio::GCancellable,  // "synctex view" running, or NULL
    editing: *mut gio::GCancellable,  // "synctex edit" running (Ctrl+Click), or NULL
    again: bool,                      // the cursor moved meanwhile
    last_key: *mut c_char,            // PDF, source and line last asked for
    // The place found, shown again while the preview settles
    place_pdf: *mut c_char,
    place_page: c_int,
    place_y: f64,
    keep_align: f64, // its height in the preview kept after a compilation, or -1
    settle_id: c_uint,
    settle_left: c_int,
    follow_until: i64,                 // pages followed after a compilation until then
    buffer_handler: std::ffi::c_ulong, // "changed" of the preview buffer while followed
}

unsafe fn is_tex(path: *const c_char) -> bool {
    !path.is_null() && CStr::from_ptr(path).to_bytes().ends_with(b".tex")
}

unsafe fn str_eq(a: *const c_char, b: *const c_char) -> bool {
    gffi::g_strcmp0(a, b) == 0
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) -> std::ffi::c_ulong {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0)
}

/// The editor tab of buffer that has its cursor (a split view shares it)
unsafe fn buffer_tab(app: *mut AppData, buffer: *mut gtk::GtkTextBuffer) -> *mut EditorTab {
    let mut found: *mut EditorTab = null_mut();
    let mut l = (*app).editors;
    while !buffer.is_null() && !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && (*t).buffer == buffer && !(*t).view.is_null() && is_tex((*t).path) {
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

/// The PDF shown in the preview when it has SyncTeX data, or NULL
unsafe fn synced_pdf(app: *mut AppData) -> *const c_char {
    let pdf = preview_state_path(app);
    if pdf.is_null() || !CStr::from_ptr(pdf).to_bytes().ends_with(b".pdf") || preview_state_raw(app) != 0 {
        return null();
    }
    let synctex = latex_synctex_file(pdf);
    if synctex.is_null() {
        return null();
    }
    gffi::g_free(synctex.cast());
    pdf
}

/// Height of the cursor in its editor view (0: top, 1: bottom)
unsafe fn cursor_align(tab: *mut EditorTab) -> f64 {
    if tab.is_null() || (*tab).view.is_null() {
        return 0.3;
    }
    let mut cursor: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut cursor, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    let mut visible: gdk::GdkRectangle = std::mem::zeroed();
    let mut line: gdk::GdkRectangle = std::mem::zeroed();
    let view = (*tab).view as *mut gtk::GtkTextView;
    gtk::gtk_text_view_get_visible_rect(view, &mut visible);
    gtk::gtk_text_view_get_iter_location(view, &cursor, &mut line);
    if visible.height > 0 {
        crate::cmacros::clamp((line.y - visible.y) as f64 / visible.height as f64, 0.0, 1.0)
    } else {
        0.3
    }
}

/// Scroll the preview to the place found; FALSE when its page is not shown
unsafe fn show_place(st: *mut LatexSync) -> bool {
    let app = (*st).app;
    if (*st).place_pdf.is_null() || !str_eq(preview_state_path(app), (*st).place_pdf) {
        return false;
    }
    let align = if (*st).keep_align >= 0.0 { (*st).keep_align } else { cursor_align(buffer_tab(app, (*st).tracked)) };
    pdf_preview_show_point(app, (*st).place_page, (*st).place_y, align) != 0
}

unsafe extern "C" fn settle_cb(data: *mut c_void) -> Gboolean {
    let st = data as *mut LatexSync;
    show_place(st);
    (*st).settle_left -= 1;
    if (*st).settle_left > 0 {
        return gffi::GTRUE;
    }
    (*st).settle_id = 0;
    gffi::GFALSE
}

/// Show the place now, then again a few times while the pages are laid out
unsafe fn show_settled(st: *mut LatexSync) {
    show_place(st);
    (*st).settle_left = SETTLE_TIMES;
    if (*st).settle_id == 0 {
        (*st).settle_id = gffi::g_timeout_add(SETTLE_MS, Some(settle_cb), st.cast());
    }
}

unsafe fn stop_following(st: *mut LatexSync) {
    if (*st).buffer_handler != 0 && !(*(*st).app).buffer.is_null() {
        gobject::g_signal_handler_disconnect((*(*st).app).buffer.cast(), (*st).buffer_handler);
    }
    (*st).buffer_handler = 0;
    (*st).follow_until = 0;
}

/// The preview buffer changed after a compilation (the new PDF, its next pages)
unsafe extern "C" fn on_preview_changed(_buffer: *mut gtk::GtkTextBuffer, data: *mut c_void) {
    let st = data as *mut LatexSync;
    if gffi::g_get_monotonic_time() > (*st).follow_until {
        stop_following(st);
        return;
    }
    show_settled(st);
}

unsafe fn cancelled(error: *mut gffi::GError) -> bool {
    gffi::g_error_matches(error, gio::g_io_error_quark(), gio::G_IO_ERROR_CANCELLED) != 0
}

unsafe extern "C" fn on_view_done(source: *mut gobject::GObject, result: *mut gio::GAsyncResult, data: *mut c_void) {
    let mut out: *mut c_char = null_mut();
    let mut error: *mut gffi::GError = null_mut();
    gio::g_subprocess_communicate_utf8_finish(source.cast(), result, &mut out, null_mut(), &mut error);
    if cancelled(error) {
        // At exit: st is gone
        gffi::g_error_free(error);
        gffi::g_free(out.cast());
        return;
    }
    if !error.is_null() {
        gffi::g_error_free(error);
    }
    let st = data as *mut LatexSync;
    if !(*st).running.is_null() {
        gobject::g_object_unref((*st).running.cast());
        (*st).running = null_mut();
    }
    let mut page: c_int = 0;
    let mut y: f64 = 0.0;
    let mut pdf = gobject::g_object_steal_data(source, c"latex-sync-pdf".as_ptr()) as *mut c_char;
    if latex_synctex_parse_view(out, &mut page, &mut y) != 0 {
        gffi::g_free((*st).place_pdf.cast());
        (*st).place_pdf = pdf;
        pdf = null_mut();
        (*st).place_page = page;
        (*st).place_y = y;
        show_settled(st);
    }
    gffi::g_free(pdf.cast());
    gffi::g_free(out.cast());
    if (*st).again {
        (*st).again = false;
        query(st, false);
    }
}

unsafe fn launcher_in(pdf: *const c_char) -> *mut gio::GSubprocessLauncher {
    let launcher = gio::g_subprocess_launcher_new(gio::G_SUBPROCESS_FLAGS_STDOUT_PIPE | gio::G_SUBPROCESS_FLAGS_STDERR_SILENCE);
    let dir = gffi::g_path_get_dirname(pdf);
    gio::g_subprocess_launcher_set_cwd(launcher, dir);
    gffi::g_free(dir.cast());
    launcher
}

/// Ask SyncTeX where the cursor's line is in the PDF shown (force: even
/// when it is the line asked for last)
unsafe fn query(st: *mut LatexSync, force: bool) {
    let app = (*st).app;
    let tab = buffer_tab(app, (*st).tracked);
    let pdf = synced_pdf(app);
    if tab.is_null() || pdf.is_null() {
        return;
    }
    let mut cursor: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut cursor, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    let line = gtk::gtk_text_iter_get_line(&cursor) + 1;
    let key = gffi::g_strdup_printf(c"%s\n%s\n%d".as_ptr(), pdf, (*tab).path, line);
    if !force && str_eq(key, (*st).last_key) {
        gffi::g_free(key.cast());
        show_place(st); // same line: the view may have moved
        return;
    }
    if !(*st).running.is_null() {
        (*st).again = true;
        gffi::g_free(key.cast());
        return;
    }
    gffi::g_free((*st).last_key.cast());
    (*st).last_key = key;

    let input = gffi::g_strdup_printf(c"%d:0:%s".as_ptr(), line, (*tab).path);
    let argv: [*const c_char; 7] =
        [c"synctex".as_ptr(), c"view".as_ptr(), c"-i".as_ptr(), input, c"-o".as_ptr(), pdf, null()];
    let launcher = launcher_in(pdf);
    let proc_ = gio::g_subprocess_launcher_spawnv(launcher, argv.as_ptr(), null_mut());
    gobject::g_object_unref(launcher.cast());
    gffi::g_free(input.cast());
    if proc_.is_null() {
        return; // synctex is not installed
    }
    gobject::g_object_set_data_full(proc_.cast(), c"latex-sync-pdf".as_ptr(), gffi::g_strdup(pdf).cast(),
                                    Some(gffi::g_free));
    (*st).running = gio::g_cancellable_new();
    gio::g_subprocess_communicate_utf8_async(proc_, null(), (*st).running, Some(on_view_done), st.cast());
    gobject::g_object_unref(proc_.cast());
}

unsafe extern "C" fn delay_cb(data: *mut c_void) -> Gboolean {
    let st = data as *mut LatexSync;
    (*st).delay_id = 0;
    query(st, false);
    gffi::GFALSE
}

unsafe extern "C" fn on_cursor_moved(buffer: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    let st = data as *mut LatexSync;
    let tab = buffer_tab((*st).app, buffer.cast());
    // The user moves in the editor (not a reload of the tab)
    if tab.is_null() || gtk::gtk_widget_has_focus((*tab).view) == 0 || synced_pdf((*st).app).is_null() {
        return;
    }
    (*st).keep_align = -1.0;
    if (*st).delay_id != 0 {
        gffi::g_source_remove((*st).delay_id);
    }
    (*st).delay_id = gffi::g_timeout_add(SYNC_DELAY_MS, Some(delay_cb), st.cast());
}

unsafe fn untrack(st: *mut LatexSync) {
    if !(*st).tracked.is_null() {
        gobject::g_signal_handlers_disconnect_matched(
            (*st).tracked.cast(),
            gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA,
            0,
            0,
            null_mut(),
            on_cursor_moved as *mut c_void,
            st.cast(),
        );
        gobject::g_object_remove_weak_pointer((*st).tracked.cast(), std::ptr::addr_of_mut!((*st).tracked).cast());
        (*st).tracked = null_mut();
    }
}

unsafe fn track(st: *mut LatexSync, buffer: *mut gtk::GtkTextBuffer) {
    if buffer.is_null() || buffer == (*st).tracked {
        return;
    }
    untrack(st);
    (*st).tracked = buffer;
    gobject::g_object_add_weak_pointer(buffer.cast(), std::ptr::addr_of_mut!((*st).tracked).cast());
    connect(buffer.cast(), c"notify::cursor-position", on_cursor_moved as *const (), st.cast());
}

/// The focus went into a .tex editor tab: follow its cursor
unsafe extern "C" fn on_focus_changed(window: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    let st = data as *mut LatexSync;
    let focus = gtk::gtk_window_get_focus(window.cast());
    let mut l = (*(*st).app).editors;
    while !focus.is_null() && !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && (*t).view == focus && is_tex((*t).path) {
            track(st, (*t).buffer);
            return;
        }
        l = (*l).next;
    }
}

// ---------------------------------------------------------------------------
// Back from the PDF: Ctrl+Click opens the source at the place (synctex edit)
// ---------------------------------------------------------------------------

struct EditClick {
    pdf: *mut c_char,
    page: c_int,
    y: f64,
    align: f64, // height of the click in the preview
}

unsafe extern "C" fn edit_click_free(data: *mut c_void) {
    let c = Box::from_raw(data as *mut EditClick);
    gffi::g_free(c.pdf.cast());
}

unsafe extern "C" fn on_edit_done(source: *mut gobject::GObject, result: *mut gio::GAsyncResult, data: *mut c_void) {
    let mut out: *mut c_char = null_mut();
    let mut error: *mut gffi::GError = null_mut();
    gio::g_subprocess_communicate_utf8_finish(source.cast(), result, &mut out, null_mut(), &mut error);
    if cancelled(error) {
        gffi::g_error_free(error); // at exit, or a newer click: st may be gone
        gffi::g_free(out.cast());
        return;
    }
    if !error.is_null() {
        gffi::g_error_free(error);
    }
    let st = data as *mut LatexSync;
    if !(*st).editing.is_null() {
        gobject::g_object_unref((*st).editing.cast());
        (*st).editing = null_mut();
    }
    let c = gobject::g_object_get_data(source, c"latex-sync-click".as_ptr()) as *mut EditClick;
    let dir = gffi::g_path_get_dirname((*c).pdf);
    let mut input: *mut c_char = null_mut();
    let mut line: c_int = 0;
    if latex_synctex_parse_edit(out, dir, &mut input, &mut line) != 0
        && gffi::g_file_test(input, gffi::G_FILE_TEST_IS_REGULAR) != 0
    {
        // The PDF stays where it is: the place clicked is the cursor's
        gffi::g_free((*st).place_pdf.cast());
        (*st).place_pdf = gffi::g_strdup((*c).pdf);
        (*st).place_page = (*c).page;
        (*st).place_y = (*c).y;
        (*st).keep_align = (*c).align;
        gffi::g_free((*st).last_key.cast());
        (*st).last_key = gffi::g_strdup_printf(c"%s\n%s\n%d".as_ptr(), (*c).pdf, input, line + 1);
        let tab = editor_open_at((*st).app, input, line, 0);
        if !tab.is_null() {
            track(st, (*tab).buffer);
        }
    }
    gffi::g_free(input.cast());
    gffi::g_free(dir.cast());
    gffi::g_free(out.cast());
}

unsafe extern "C" fn on_preview_click(gesture: *mut gtk::GtkGestureClick, n_press: c_int, x: f64, y: f64, data: *mut c_void) {
    let st = data as *mut LatexSync;
    let app = (*st).app;
    let mods = crate::test_hooks::gtk_event_controller_get_current_event_state(gesture.cast());
    if n_press != 1 || (mods & gdk::GDK_CONTROL_MASK) == 0 || (mods & (gdk::GDK_SHIFT_MASK | gdk::GDK_ALT_MASK)) != 0 {
        return;
    }
    let pdf = synced_pdf(app);
    if pdf.is_null() {
        return;
    }
    let (mut bx, mut by): (c_int, c_int) = (0, 0);
    gtk::gtk_text_view_window_to_buffer_coords((*app).text_view.cast(), gtk::GTK_TEXT_WINDOW_WIDGET, x as c_int,
                                               y as c_int, &mut bx, &mut by);
    let mut page: c_int = 0;
    let (mut px, mut py) = (0.0f64, 0.0f64);
    if pdf_preview_page_at(app, bx, by, &mut page, &mut px, &mut py) == 0 {
        return;
    }
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);

    let arg = latex_synctex_edit_arg(page, px, py, pdf);
    let argv: [*const c_char; 5] = [c"synctex".as_ptr(), c"edit".as_ptr(), c"-o".as_ptr(), arg, null()];
    let launcher = launcher_in(pdf);
    let proc_ = gio::g_subprocess_launcher_spawnv(launcher, argv.as_ptr(), null_mut());
    gobject::g_object_unref(launcher.cast());
    gffi::g_free(arg.cast());
    if proc_.is_null() {
        return; // synctex is not installed
    }
    let c = Box::into_raw(Box::new(EditClick {
        pdf: gffi::g_strdup(pdf),
        page,
        y: py,
        align: pdf_preview_point_align(app, page, py),
    }));
    gobject::g_object_set_data_full(proc_.cast(), c"latex-sync-click".as_ptr(), c.cast(), Some(edit_click_free));
    if !(*st).editing.is_null() {
        gio::g_cancellable_cancel((*st).editing); // the newer click wins
        gobject::g_object_unref((*st).editing.cast());
    }
    (*st).editing = gio::g_cancellable_new();
    gio::g_subprocess_communicate_utf8_async(proc_, null(), (*st).editing, Some(on_edit_done), st.cast());
    gobject::g_object_unref(proc_.cast());
}

/// Follow the editor tabs focused in the window
#[no_mangle]
pub unsafe extern "C" fn latex_sync_init(app: *mut AppData) {
    if !(*app).latex_sync.is_null() || (*app).window.is_null() {
        return;
    }
    let st = Box::into_raw(Box::new(LatexSync {
        app,
        window: (*app).window.cast(),
        focus_handler: 0,
        tracked: null_mut(),
        delay_id: 0,
        running: null_mut(),
        editing: null_mut(),
        again: false,
        last_key: null_mut(),
        place_pdf: null_mut(),
        place_page: 0,
        place_y: 0.0,
        keep_align: -1.0,
        settle_id: 0,
        settle_left: 0,
        follow_until: 0,
        buffer_handler: 0,
    }));
    gobject::g_object_add_weak_pointer((*st).window.cast(), std::ptr::addr_of_mut!((*st).window).cast());
    (*st).focus_handler = connect((*st).window.cast(), c"notify::focus-widget", on_focus_changed as *const (), st.cast());
    (*app).latex_sync = st.cast();
}

/// Follow the Ctrl+Clicks on the preview (app->text_view, once set)
#[no_mangle]
pub unsafe extern "C" fn latex_sync_attach_preview(app: *mut AppData) {
    let st = if app.is_null() { null_mut() } else { (*app).latex_sync as *mut LatexSync };
    if st.is_null() || (*app).text_view.is_null() {
        return;
    }
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gdk::GDK_BUTTON_PRIMARY as c_uint);
    gtk::gtk_event_controller_set_propagation_phase(click.cast(), gtk::GTK_PHASE_CAPTURE);
    connect(click.cast(), c"pressed", on_preview_click as *const (), st.cast());
    gtk::gtk_widget_add_controller((*app).text_view, click.cast());
}

/// A compilation showed its PDF: bring the cursor's line into it once its
/// pages are in the preview
#[no_mangle]
pub unsafe extern "C" fn latex_sync_after_build(app: *mut AppData) {
    let st = (*app).latex_sync as *mut LatexSync;
    if st.is_null() {
        return;
    }
    if buffer_tab(app, (*st).tracked).is_null()
        && !(*app).last_focused_editor.is_null()
        && is_tex((*(*app).last_focused_editor).path)
    {
        track(st, (*(*app).last_focused_editor).buffer);
    }
    // The place of the cursor stays where it is in the preview (the old PDF
    // is still shown): saving does not scroll it
    (*st).keep_align = -1.0;
    if !(*st).place_pdf.is_null() && str_eq(preview_state_path(app), (*st).place_pdf) {
        (*st).keep_align = pdf_preview_point_align(app, (*st).place_page, (*st).place_y);
    }
    // The new PDF and its pages come in over the next moments
    (*st).follow_until = gffi::g_get_monotonic_time() + BUILD_FOLLOW_US;
    if (*st).buffer_handler == 0 && !(*app).buffer.is_null() {
        (*st).buffer_handler = connect((*app).buffer.cast(), c"changed", on_preview_changed as *const (), st.cast());
    }
    query(st, true);
}

#[no_mangle]
pub unsafe extern "C" fn latex_sync_free(app: *mut AppData) {
    let st = if app.is_null() { null_mut() } else { (*app).latex_sync as *mut LatexSync };
    if st.is_null() {
        return;
    }
    if !(*st).running.is_null() {
        gio::g_cancellable_cancel((*st).running);
        gobject::g_object_unref((*st).running.cast());
    }
    if !(*st).editing.is_null() {
        gio::g_cancellable_cancel((*st).editing);
        gobject::g_object_unref((*st).editing.cast());
    }
    if (*st).delay_id != 0 {
        gffi::g_source_remove((*st).delay_id);
    }
    if (*st).settle_id != 0 {
        gffi::g_source_remove((*st).settle_id);
    }
    stop_following(st);
    if !(*st).window.is_null() {
        gobject::g_signal_handler_disconnect((*st).window.cast(), (*st).focus_handler);
        gobject::g_object_remove_weak_pointer((*st).window.cast(), std::ptr::addr_of_mut!((*st).window).cast());
    }
    untrack(st);
    gffi::g_free((*st).last_key.cast());
    gffi::g_free((*st).place_pdf.cast());
    drop(Box::from_raw(st));
    (*app).latex_sync = null_mut();
}
