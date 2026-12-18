//! External file change detection and safe reload for open editor tabs
//! (editor/editor_watch.rs): a GFileMonitor per buffer (a remote
//! machine's file is polled over SFTP), a debounced check of every tab,
//! reload in place of clean buffers when the mode wants it, a conflict
//! banner in Notepad mode and messages in Vim and Emacs, a confirmation
//! before saving over a file changed on disk.

use crate::preview::diff_tab::diff_tab_open_texts;
use crate::core::app_events::{app_emit, app_notice, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::file_types::file_content_is_text;
use crate::core::text_encoding;
use crate::core::vfs::vfs_is_remote;
use crate::core::vfs_watch::{vfs_watch_forget, vfs_watch_new, VfsWatch};
use crate::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use crate::editor::editor_remote::editor_remote_get_contents;
use crate::editor::editor_stamp::{editor_stamp_changed, editor_stamp_equal, editor_stamp_read, EditorStamp};
use crate::gettext::tr_static;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::widgets::diff_gutter::diff_gutter_set_file;
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_get_widget_for_response, app_dialog_new_empty, app_dialog_run,
                             app_dialog_set_default_response};
use gtk4::ffi as gtk;
use gtk4::ffi::GtkTextBuffer;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

use crate::editor::editor_defs::EDIT_MAX_BYTES;
const WATCH_DEBOUNCE_MS: c_uint = 150;
const BUFFER_WATCH_KEY: &CStr = c"editor-buffer-watch";
const BANNER_KEY: &CStr = c"editor-watch-banner";
use crate::core::file_types::FILE_SNIFF_BYTES;
use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
const RESP_OVERWRITE: c_int = 1;
const RESP_RELOAD: c_int = 2;

/// EditorWatchSaveAction
pub const EDITOR_WATCH_SAVE_OK: c_int = 0;
pub const EDITOR_WATCH_SAVE_RELOADED: c_int = 1;
pub const EDITOR_WATCH_SAVE_CANCEL: c_int = 2;

/// App-wide debounce state (app->editor_watch)
#[repr(C)]
struct EditorWatch {
    check_source: c_uint, // pending debounced check timeout, 0 = idle
    checking: Gboolean,   // re-entrancy guard
}

/// Per-buffer watch state (attached to the GtkTextBuffer)
struct BufferWatch {
    app: *mut AppData,
    stamp: EditorStamp,          // last synced disk metadata
    notified_stamp: EditorStamp, // last disk metadata already reported to Vim/Emacs
    monitored_path: *mut c_char, // path currently monitored by monitor
    monitor: *mut gio::GFileMonitor,
    remote: Option<VfsWatch>, // a remote machine's file: polled over SFTP instead
    conflict: bool,        // disk differs from stamp
    removed: bool,         // file missing on disk
    reloading: bool,       // TRUE during programmatic reload
    prompt_open: bool,     // re-entrancy guard for save confirmation dialog
}

type B = *mut BufferWatch;

/// EditorWatchHooks
#[repr(C)]
#[derive(Clone, Copy)]
pub struct EditorWatchHooks {
    pub auto_reload: Option<unsafe extern "C" fn(tab: *mut EditorTab) -> Gboolean>,
    pub notify: Option<unsafe extern "C" fn(tab: *mut EditorTab, msg: *const c_char, is_error: Gboolean)>,
}

static WATCH_HOOKS: std::sync::Mutex<EditorWatchHooks> = std::sync::Mutex::new(EditorWatchHooks { auto_reload: None, notify: None });

unsafe fn hooks() -> EditorWatchHooks {
    *WATCH_HOOKS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Register mode hooks (called once at startup)
///
/// # Safety
/// `hooks` is NULL or EditorWatchHooks; main thread.
pub unsafe extern "C" fn editor_watch_set_hooks(h: *const EditorWatchHooks) {
    *WATCH_HOOKS.lock().unwrap_or_else(|e| e.into_inner()) = if h.is_null() { EditorWatchHooks { auto_reload: None, notify: None } } else { *h };
}

unsafe fn watch_state(app: *mut AppData) -> *mut EditorWatch {
    if app.is_null() {
        return null_mut();
    }
    if (*app).editor_watch.is_null() {
        (*app).editor_watch = glib::g_malloc0(std::mem::size_of::<EditorWatch>());
    }
    (*app).editor_watch.cast()
}

unsafe fn cancel_monitor(bw: B) {
    (*bw).remote = None;
    if !(*bw).monitor.is_null() {
        gio::g_file_monitor_cancel((*bw).monitor);
        gobject::g_object_unref((*bw).monitor.cast());
        (*bw).monitor = null_mut();
    }
    glib::g_free((*bw).monitored_path.cast());
    (*bw).monitored_path = null_mut();
}

thread_local! {
    // Every live buffer watch, so that editor_watch_free also detaches the
    // buffers no tab list holds any more (closed tabs, a buffer kept alive)
    static LIVE_WATCHES: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

unsafe extern "C" fn buffer_watch_free(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    LIVE_WATCHES.with(|w| w.borrow_mut().retain(|&p| p != data as usize));
    cancel_monitor(data as B);
    drop(Box::from_raw(data as B));
}

unsafe fn buffer_watch_get(buffer: *mut GtkTextBuffer) -> B {
    if buffer.is_null() {
        return null_mut();
    }
    gobject::g_object_get_data(buffer.cast(), BUFFER_WATCH_KEY.as_ptr()) as B
}

unsafe fn buffer_watch_ensure(app: *mut AppData, buffer: *mut GtkTextBuffer) -> B {
    if buffer.is_null() {
        return null_mut();
    }
    let mut bw = buffer_watch_get(buffer);
    if bw.is_null() {
        bw = Box::into_raw(Box::new(BufferWatch {
            app,
            stamp: EditorStamp::default(),
            notified_stamp: EditorStamp::default(),
            monitored_path: null_mut(),
            monitor: null_mut(),
            remote: None,
            conflict: false,
            removed: false,
            reloading: false,
            prompt_open: false,
        }));
        LIVE_WATCHES.with(|w| w.borrow_mut().push(bw as usize));
        gobject::g_object_set_data_full(buffer.cast(), BUFFER_WATCH_KEY.as_ptr(), bw.cast(), Some(buffer_watch_free));
    } else if !app.is_null() {
        (*bw).app = app;
    }
    bw
}

unsafe extern "C" fn debounced_check_cb(data: *mut c_void) -> Gboolean {
    let app = data as *mut AppData;
    let ew = watch_state(app);
    if !ew.is_null() {
        (*ew).check_source = 0;
    }
    editor_watch_check_all(app);
    glib::G_SOURCE_REMOVE
}

unsafe fn schedule_check(app: *mut AppData) {
    let ew = watch_state(app);
    if ew.is_null() {
        return;
    }
    if (*ew).check_source == 0 {
        (*ew).check_source = glib::g_timeout_add(WATCH_DEBOUNCE_MS, Some(debounced_check_cb), app.cast());
    }
}

unsafe extern "C" fn on_file_monitor_changed(_monitor: *mut gio::GFileMonitor, _file: *mut gio::GFile,
                                             _other: *mut gio::GFile, event_type: c_int, data: *mut c_void) {
    let bw = data as B;
    if bw.is_null() || (*bw).app.is_null() {
        return;
    }
    match event_type {
        gio::G_FILE_MONITOR_EVENT_CHANGED
        | gio::G_FILE_MONITOR_EVENT_CHANGES_DONE_HINT
        | gio::G_FILE_MONITOR_EVENT_CREATED
        | gio::G_FILE_MONITOR_EVENT_DELETED
        | gio::G_FILE_MONITOR_EVENT_MOVED_IN
        | gio::G_FILE_MONITOR_EVENT_MOVED_OUT
        | gio::G_FILE_MONITOR_EVENT_RENAMED
        | gio::G_FILE_MONITOR_EVENT_MOVED => schedule_check((*bw).app),
        _ => {}
    }
}

unsafe fn rearm_monitor(bw: B, path: *const c_char) {
    cancel_monitor(bw);
    if path.is_null() || *path == 0 {
        return;
    }
    if vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) {
        // no file monitor sees a remote change
        (*bw).remote = Some(vfs_watch_new(
            crate::glib::cstr(path).unwrap_or_default(),
            // SAFETY: the buffer's watch, which owns this one
            Box::new(move || unsafe {
                if !(*bw).app.is_null() {
                    schedule_check((*bw).app);
                }
            }),
        ));
        (*bw).monitored_path = glib::g_strdup(path);
        return;
    }
    let file = gio::g_file_new_for_path(path);
    let mon = gio::g_file_monitor_file(file, gio::G_FILE_MONITOR_NONE, null_mut(), null_mut());
    gobject::g_object_unref(file.cast());
    if !mon.is_null() {
        connect(mon.cast(), c"changed", on_file_monitor_changed as *const (), bw.cast());
        (*bw).monitor = mon;
        (*bw).monitored_path = glib::g_strdup(path);
    }
}

/// g_signal_connect()
unsafe fn connect(obj: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    gobject::g_signal_connect_data(obj.cast(), signal.as_ptr(), Some(std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler)),
                                   data, None, 0);
}

// --- Notepad conflict banner ---

#[repr(C)]
struct WatchBanner {
    bar: *mut gtk::GtkWidget,
    label: *mut gtk::GtkWidget,
    compare_btn: *mut gtk::GtkWidget,
    reload_btn: *mut gtk::GtkWidget,
    keep_btn: *mut gtk::GtkWidget,
    tab: *mut EditorTab,
}

unsafe fn name_of(tab: *mut EditorTab) -> *const c_char {
    if (*tab).name.is_null() {
        (*tab).path
    } else {
        (*tab).name
    }
}

unsafe fn dismiss_conflict(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    let bw = buffer_watch_get((*tab).buffer);
    if bw.is_null() {
        return;
    }
    let cur = editor_stamp_read(crate::glib::cstr((*tab).path).unwrap_or_default());
    (*bw).stamp = cur;
    (*bw).notified_stamp = EditorStamp::default();
    (*bw).conflict = false;
    (*bw).removed = false;
    rearm_monitor(bw, (*tab).path);
    sync_banners_for_buffer((*tab).app, (*tab).buffer);
    if !(*tab).view.is_null() {
        gtk::gtk_widget_grab_focus((*tab).view);
    }
}

unsafe extern "C" fn on_banner_compare_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let wb = data as *mut WatchBanner;
    if wb.is_null() || (*wb).tab.is_null() {
        return;
    }
    let tab = (*wb).tab;
    if (*tab).app.is_null() || (*tab).path.is_null() || (*tab).buffer.is_null() {
        return;
    }
    let mut disk: *mut c_char = null_mut();
    let mut dlen: usize = 0;
    if editor_remote_get_contents((*tab).path, &mut disk, &mut dlen, null_mut()) == 0 {
        return;
    }
    if glib::g_utf8_validate(disk.cast(), dlen as isize, null_mut()) == 0 {
        let utf8 = text_encoding::to_utf8(std::slice::from_raw_parts(disk.cast(), dlen)).0;
        let utf8 = gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(utf8);
        glib::g_free(disk.cast());
        disk = utf8;
    }
    let (mut s, mut e): (gtk::GtkTextIter, gtk::GtkTextIter) = (std::mem::zeroed(), std::mem::zeroed());
    gtk::gtk_text_buffer_get_bounds((*tab).buffer, &mut s, &mut e);
    let buf_txt = gtk::gtk_text_buffer_get_text((*tab).buffer, &s, &e, TRUE);
    let name = name_of(tab);
    let title = glib::g_strdup_printf(tr_static("%s (Disk ↔ Buffer)"), name);
    let llabel = glib::g_strdup_printf(tr_static("%s (On Disk)"), name);
    let rlabel = glib::g_strdup_printf(tr_static("%s (Current Buffer)"), name);
    diff_tab_open_texts((*tab).app, title, llabel, (*tab).path, disk, rlabel, (*tab).path, buf_txt, name);
    for p in [rlabel, llabel, title, buf_txt, disk] {
        glib::g_free(p.cast());
    }
}

unsafe extern "C" fn on_banner_reload_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let wb = data as *mut WatchBanner;
    if wb.is_null() || (*wb).tab.is_null() || (*(*wb).tab).app.is_null() {
        return;
    }
    let tab = (*wb).tab;
    let mut err: *mut c_char = null_mut();
    if editor_watch_reload_tab((*tab).app, tab, TRUE, &mut err) == 0 && !err.is_null() {
        app_notice((*tab).app, err, FALSE);
    }
    glib::g_free(err.cast());
    if !(*tab).view.is_null() {
        gtk::gtk_widget_grab_focus((*tab).view);
    }
}

unsafe extern "C" fn on_banner_keep_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let wb = data as *mut WatchBanner;
    if wb.is_null() || (*wb).tab.is_null() {
        return;
    }
    dismiss_conflict((*wb).tab);
}

unsafe fn banner_button(wb: *mut WatchBanner, label: *const c_char, tip: *const c_char, handler: *const ()) -> *mut gtk::GtkWidget {
    let b = gtk::gtk_button_new_with_label(label);
    gtk::gtk_widget_set_focusable(b, FALSE);
    gtk::gtk_widget_set_tooltip_text(b, tip);
    connect(b.cast(), c"clicked", handler, wb.cast());
    gtk::gtk_box_append((*wb).bar.cast(), b);
    b
}

unsafe fn ensure_banner(tab: *mut EditorTab) -> *mut WatchBanner {
    if tab.is_null() || (*tab).container.is_null() {
        return null_mut();
    }
    let wb = gobject::g_object_get_data((*tab).container.cast(), BANNER_KEY.as_ptr()) as *mut WatchBanner;
    if !wb.is_null() {
        return wb;
    }
    let wb = glib::g_malloc0(std::mem::size_of::<WatchBanner>()) as *mut WatchBanner;
    (*wb).tab = tab;
    (*wb).bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_widget_add_css_class((*wb).bar, c"editor-watch-bar".as_ptr());
    (*wb).label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign((*wb).label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize((*wb).label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand((*wb).label, TRUE);
    gtk::gtk_box_append((*wb).bar.cast(), (*wb).label);
    (*wb).compare_btn = banner_button(wb, tr_static("Compare"), tr_static("Compare File on Disk with Current Buffer"),
                                      on_banner_compare_clicked as *const ());
    (*wb).reload_btn = banner_button(wb, tr_static("Reload"), tr_static("Reload File from Disk"), on_banner_reload_clicked as *const ());
    (*wb).keep_btn = banner_button(wb, tr_static("Keep Mine"), tr_static("Keep Current Buffer and Dismiss"), on_banner_keep_clicked as *const ());
    gtk::gtk_widget_set_visible((*wb).bar, FALSE);
    gtk::gtk_box_prepend((*tab).container.cast(), (*wb).bar);
    gobject::g_object_set_data_full((*tab).container.cast(), BANNER_KEY.as_ptr(), wb.cast(), Some(glib::g_free));
    wb
}

/// Show or hide the conflict banner of tab (Notepad mode only)
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_watch_sync_view(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).container.is_null() || (*tab).buffer.is_null() {
        return;
    }
    let bw = buffer_watch_get((*tab).buffer);
    // Purist per-mode: the top banner is shown only in Notepad mode
    let show = !bw.is_null() && (*bw).conflict && (*tab).mode == EDITOR_MODE_NOTEPAD;
    let wb = gobject::g_object_get_data((*tab).container.cast(), BANNER_KEY.as_ptr()) as *mut WatchBanner;
    if !show {
        if !wb.is_null() {
            gtk::gtk_widget_set_visible((*wb).bar, FALSE);
        }
        return;
    }
    let wb = ensure_banner(tab);
    if wb.is_null() {
        return;
    }
    if (*bw).removed {
        gtk::gtk_label_set_text((*wb).label.cast(), tr_static("This file was removed from disk."));
        gtk::gtk_widget_set_visible((*wb).compare_btn, FALSE);
        gtk::gtk_widget_set_visible((*wb).reload_btn, FALSE);
        gtk::gtk_button_set_label((*wb).keep_btn.cast(), tr_static("Keep"));
    } else {
        gtk::gtk_label_set_text((*wb).label.cast(), tr_static("This file changed on disk."));
        gtk::gtk_widget_set_visible((*wb).compare_btn, TRUE);
        gtk::gtk_widget_set_visible((*wb).reload_btn, TRUE);
        gtk::gtk_button_set_label((*wb).keep_btn.cast(), tr_static("Keep Mine"));
    }
    gtk::gtk_widget_set_visible((*wb).bar, TRUE);
}

unsafe fn sync_banners_for_buffer(app: *mut AppData, buffer: *mut GtkTextBuffer) {
    if app.is_null() || buffer.is_null() {
        return;
    }
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && (*t).buffer == buffer {
            editor_watch_sync_view(t);
        }
        l = (*l).next;
    }
}

// --- Helpers ---

unsafe fn mode_auto_reload(tab: *mut EditorTab) -> bool {
    if tab.is_null() {
        return false;
    }
    if let Some(f) = hooks().auto_reload {
        return f(tab) != 0;
    }
    (*tab).mode == EDITOR_MODE_NOTEPAD
}

unsafe fn mode_notify(tab: *mut EditorTab, msg: *const c_char, is_error: bool) {
    if tab.is_null() || msg.is_null() {
        return;
    }
    if let Some(f) = hooks().notify {
        f(tab, msg, is_error as Gboolean);
        return;
    }
    if !(*tab).app.is_null() {
        app_notice((*tab).app, msg, FALSE);
    }
}

unsafe fn is_path_set(tab: *mut EditorTab) -> bool {
    !(*tab).path.is_null() && *(*tab).path != 0
}

/// TRUE when the raw bytes on disk equal the current buffer text +
/// final_break (e.g. after `touch` or an identical rewrite)
unsafe fn disk_matches_buffer(tab: *mut EditorTab, cur: &EditorStamp) -> bool {
    if tab.is_null() || (*tab).path.is_null() || (*tab).buffer.is_null() || !cur.exists {
        return false;
    }
    if cur.file.size > EDIT_MAX_BYTES {
        return false;
    }
    let mut disk: *mut c_char = null_mut();
    let mut disk_len: usize = 0;
    if editor_remote_get_contents((*tab).path, &mut disk, &mut disk_len, null_mut()) == 0 {
        return false;
    }
    let (mut s, mut e): (gtk::GtkTextIter, gtk::GtkTextIter) = (std::mem::zeroed(), std::mem::zeroed());
    gtk::gtk_text_buffer_get_bounds((*tab).buffer, &mut s, &mut e);
    let lines = gtk::gtk_text_buffer_get_text((*tab).buffer, &s, &e, TRUE);
    let fb: &[u8] = if (*tab).final_break.is_null() { b"" } else { CStr::from_ptr((*tab).final_break).to_bytes() };
    let l = CStr::from_ptr(lines).to_bytes();
    let d = std::slice::from_raw_parts(disk as *const u8, disk_len);
    let same = disk_len == l.len() + fb.len() && &d[..l.len()] == l && &d[l.len()..] == fb;
    glib::g_free(lines.cast());
    glib::g_free(disk.cast());
    same
}

// --- Recording, reloading and checking ---

/// Record the current disk stamp of tab->path and arm its monitor; clears
/// any pending conflict state and hides the banners of tab->buffer's views
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_watch_record(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).buffer.is_null() || !is_path_set(tab) {
        return;
    }
    let bw = buffer_watch_ensure((*tab).app, (*tab).buffer);
    vfs_watch_forget(crate::glib::cstr((*tab).path).unwrap_or_default()); // a remote file: read now, not the reading before a save
    let cur = editor_stamp_read(crate::glib::cstr((*tab).path).unwrap_or_default());
    let need_rearm = ((*bw).monitor.is_null() && (*bw).remote.is_none())
        || glib::g_strcmp0((*bw).monitored_path, (*tab).path) != 0
        || cur.file.inode != (*bw).stamp.file.inode;
    (*bw).stamp = cur;
    (*bw).notified_stamp = EditorStamp::default();
    (*bw).conflict = false;
    (*bw).removed = false;
    if need_rearm {
        rearm_monitor(bw, (*tab).path);
    }
    sync_banners_for_buffer((*tab).app, (*tab).buffer);
}

/// tab->path changed (Save As): watch the new path
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_watch_retarget(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    let bw = buffer_watch_get((*tab).buffer);
    if !bw.is_null() {
        cancel_monitor(bw);
    }
    editor_watch_record(tab);
}

/// Whether the file on disk differs from the recorded stamp (and the text)
///
/// # Safety
/// `tab` is NULL or an editor tab; `removed_out` NULL or writable.
pub unsafe extern "C" fn editor_watch_disk_changed(tab: *mut EditorTab, removed_out: *mut Gboolean) -> Gboolean {
    if !removed_out.is_null() {
        *removed_out = FALSE;
    }
    if tab.is_null() || (*tab).buffer.is_null() || !is_path_set(tab) {
        return FALSE;
    }
    let bw = buffer_watch_get((*tab).buffer);
    if bw.is_null() || !(*bw).stamp.valid {
        return FALSE;
    }
    let (changed, cur) = editor_stamp_changed(crate::glib::cstr((*tab).path).unwrap_or_default(), &(*bw).stamp);
    if !changed {
        return FALSE;
    }
    if !cur.exists {
        if !removed_out.is_null() {
            *removed_out = TRUE;
        }
        return TRUE;
    }
    if disk_matches_buffer(tab, &cur) {
        (*bw).stamp = cur;
        (*bw).conflict = false;
        (*bw).removed = false;
        rearm_monitor(bw, (*tab).path);
        sync_banners_for_buffer((*tab).app, (*tab).buffer);
        return FALSE;
    }
    TRUE
}

/// TRUE while the buffer is being reloaded from disk
///
/// # Safety
/// `buffer` is NULL or a GtkTextBuffer.
pub unsafe extern "C" fn editor_watch_is_reloading(buffer: *mut GtkTextBuffer) -> Gboolean {
    let bw = buffer_watch_get(buffer);
    (!bw.is_null() && (*bw).reloading) as Gboolean
}

/// Reload tab's buffer from disk (every view of it), keeping the cursor
/// and scroll; FALSE with *error_out set (caller frees) when it cannot
///
/// # Safety
/// `app` NULL or the application, `tab` NULL or an editor tab,
/// `error_out` NULL or writable.
pub unsafe extern "C" fn editor_watch_reload_tab(app: *mut AppData, tab: *mut EditorTab, show_notice: Gboolean,
                                                 error_out: *mut *mut c_char) -> Gboolean {
    if tab.is_null() || (*tab).buffer.is_null() || !is_path_set(tab) {
        if !error_out.is_null() {
            *error_out = glib::g_strdup(tr_static("No file to reload"));
        }
        return FALSE;
    }
    let name = name_of(tab);
    let cur = editor_stamp_read(crate::glib::cstr((*tab).path).unwrap_or_default());
    if !cur.exists {
        if !error_out.is_null() {
            *error_out = glib::g_strdup_printf(tr_static("Cannot read %s: file does not exist"), name);
        }
        return FALSE;
    }
    if cur.file.size > EDIT_MAX_BYTES {
        if !error_out.is_null() {
            *error_out = glib::g_strdup_printf(tr_static("%s is too large to reload"), name);
        }
        return FALSE;
    }
    let mut contents: *mut c_char = null_mut();
    let mut len: usize = 0;
    let mut gerr: *mut glib::GError = null_mut();
    if editor_remote_get_contents((*tab).path, &mut contents, &mut len, &mut gerr) == 0 {
        if !error_out.is_null() {
            let why = if gerr.is_null() { tr_static("error") } else { (*gerr).message as *const c_char };
            *error_out = glib::g_strdup_printf(tr_static("Cannot read %s: %s"), name, why);
        }
        if !gerr.is_null() {
            glib::g_error_free(gerr);
        }
        return FALSE;
    }
    if glib::g_utf8_validate(contents.cast(), len as isize, null_mut()) == 0 {
        if !file_content_is_text(std::slice::from_raw_parts(contents as *const u8, len.min(FILE_SNIFF_BYTES))) {
            glib::g_free(contents.cast());
            if !error_out.is_null() {
                *error_out = glib::g_strdup_printf(tr_static("%s is now a binary file: not reloaded"), name);
            }
            return FALSE;
        }
        let utf8 = text_encoding::to_utf8(std::slice::from_raw_parts(contents.cast(), len)).0;
        let utf8 = gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(utf8);
        glib::g_free(contents.cast());
        contents = utf8;
        len = libc::strlen(contents);
    }

    let text = std::slice::from_raw_parts(contents.cast(), len);
    let line_ending = text_encoding::line_ending_detect(text).as_ptr();
    let final_break = text_encoding::final_break(text).as_ptr();
    *contents.add(len - libc::strlen(final_break)) = 0;

    let buf = (*tab).buffer;
    // Remember cursor (line, char offset) and vertical scroll per view
    let mut cur_it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut cur_it, gtk::gtk_text_buffer_get_insert(buf));
    let saved_line = gtk::gtk_text_iter_get_line(&cur_it);
    let saved_col = gtk::gtk_text_iter_get_line_offset(&cur_it);

    let mut views: Vec<(*mut EditorTab, f64)> = Vec::new();
    if !app.is_null() {
        let mut l = (*app).editors;
        while !l.is_null() {
            let t = (*l).data as *mut EditorTab;
            if !t.is_null() && (*t).buffer == buf {
                (*t).line_ending = line_ending;
                (*t).final_break = final_break;
                let mut v = 0.0;
                if !(*t).scroll.is_null() {
                    let adj = gtk::gtk_scrolled_window_get_vadjustment((*t).scroll.cast());
                    if !adj.is_null() {
                        v = gtk::gtk_adjustment_get_value(adj);
                    }
                }
                views.push((t, v));
            }
            l = (*l).next;
        }
    } else {
        (*tab).line_ending = line_ending;
        (*tab).final_break = final_break;
    }

    let bw = buffer_watch_ensure(app, buf);
    (*bw).reloading = true;
    // Delete and insert, not gtk_text_buffer_set_text(): that one is an
    // irreversible action (no undo, and a GTK warning inside a user action)
    let (mut start, mut end): (gtk::GtkTextIter, gtk::GtkTextIter) = (std::mem::zeroed(), std::mem::zeroed());
    gtk::gtk_text_buffer_get_bounds(buf, &mut start, &mut end);
    gtk::gtk_text_buffer_begin_user_action(buf);
    gtk::gtk_text_buffer_delete(buf, &mut start, &mut end);
    gtk::gtk_text_buffer_insert(buf, &mut start, contents, -1);
    gtk::gtk_text_buffer_end_user_action(buf);
    gtk::gtk_text_buffer_set_modified(buf, FALSE);
    (*bw).reloading = false;
    glib::g_free(contents.cast());

    // Restore cursor clamped to the new buffer dimensions
    let n_lines = gtk::gtk_text_buffer_get_line_count(buf);
    let hi = (n_lines - 1).max(0);
    let line = if saved_line > hi { hi } else if saved_line < 0 { 0 } else { saved_line };
    let mut dest: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_line(buf, &mut dest, line);
    let max_col = gtk::gtk_text_iter_get_chars_in_line(&dest);
    if max_col > 0 && gtk::gtk_text_iter_ends_line(&dest) == 0 {
        let target_col = saved_col.min(max_col);
        // Avoid stepping past a trailing newline character on the line
        gtk::gtk_text_iter_set_line_offset(&mut dest, target_col);
        if gtk::gtk_text_iter_get_line(&dest) != line {
            gtk::gtk_text_buffer_get_iter_at_line(buf, &mut dest, line);
            if gtk::gtk_text_iter_ends_line(&dest) == 0 {
                gtk::gtk_text_iter_forward_to_line_end(&mut dest);
            }
        }
    }
    gtk::gtk_text_buffer_place_cursor(buf, &dest);

    // Restore scroll and refresh diff gutters across all split views
    for &(t, v) in &views {
        if !(*t).scroll.is_null() {
            let adj = gtk::gtk_scrolled_window_get_vadjustment((*t).scroll.cast());
            if !adj.is_null() {
                let lower = gtk::gtk_adjustment_get_lower(adj);
                let max_v = lower.max(gtk::gtk_adjustment_get_upper(adj) - gtk::gtk_adjustment_get_page_size(adj));
                let value = if v > max_v { max_v } else if v < lower { lower } else { v };
                gtk::gtk_adjustment_set_value(adj, value);
            }
        }
        if !(*t).view.is_null() && !(*t).path.is_null() {
            diff_gutter_set_file((*t).view, (*t).path);
        }
    }

    // Update stamp, re-arm monitor and hide any conflict banner
    (*bw).stamp = cur;
    (*bw).notified_stamp = EditorStamp::default();
    (*bw).conflict = false;
    (*bw).removed = false;
    rearm_monitor(bw, (*tab).path);
    sync_banners_for_buffer(app, buf);

    if !app.is_null() {
        app_emit(app, APP_EVENT_STATUS_CHANGED);
    }
    if show_notice != 0 {
        let msg = if (*tab).mode == EDITOR_MODE_VIM {
            glib::g_strdup_printf(tr_static("\"%s\" reloaded (changed on disk)"), name)
        } else if (*tab).mode == EDITOR_MODE_EMACS || (*tab).mode == EDITOR_MODE_ORGMODE {
            glib::g_strdup_printf(tr_static("Reverted buffer '%s'"), name)
        } else {
            glib::g_strdup_printf(tr_static("Reloaded %s (changed on disk)"), name)
        };
        mode_notify(tab, msg, false);
        glib::g_free(msg.cast());
    }
    TRUE
}

unsafe fn report_external_conflict(tab: *mut EditorTab, bw: B, cur: &EditorStamp, force_notify: bool) {
    if !force_notify && editor_stamp_equal(&(*bw).notified_stamp, cur) {
        return;
    }
    (*bw).notified_stamp = *cur;
    let name = name_of(tab);
    if (*tab).mode == EDITOR_MODE_VIM {
        let msg = if (*bw).removed {
            glib::g_strdup_printf(tr_static("W12: Warning: File \"%s\" no longer exists"), name)
        } else {
            glib::g_strdup_printf(
                tr_static("W11: Warning: File \"%s\" has changed since editing started (use :e! to reload)"), name)
        };
        mode_notify(tab, msg, true);
        glib::g_free(msg.cast());
    } else if (*tab).mode == EDITOR_MODE_EMACS || (*tab).mode == EDITOR_MODE_ORGMODE {
        let msg = if (*bw).removed {
            glib::g_strdup_printf(tr_static("%s no longer exists on disk"), name)
        } else {
            glib::g_strdup_printf(tr_static("%s changed on disk; type M-x revert-buffer to reload"), name)
        };
        mode_notify(tab, msg, false);
        glib::g_free(msg.cast());
    }
}

/// Compare tab's file with its stamp: reload a clean buffer when the mode
/// wants it, else show the conflict (banner or message; force_notify:
/// report it again)
///
/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs.
pub unsafe extern "C" fn editor_watch_check_tab(app: *mut AppData, tab: *mut EditorTab, force_notify: Gboolean) {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() || !is_path_set(tab) {
        return;
    }
    let bw = buffer_watch_get((*tab).buffer);
    if bw.is_null() || !(*bw).stamp.valid {
        editor_watch_record(tab);
        return;
    }
    if (*bw).reloading || (*bw).prompt_open {
        return;
    }

    let (changed, cur) = editor_stamp_changed(crate::glib::cstr((*tab).path).unwrap_or_default(), &(*bw).stamp);
    if !changed {
        if (*bw).conflict {
            (*bw).conflict = false;
            (*bw).removed = false;
            (*bw).notified_stamp = EditorStamp::default();
            sync_banners_for_buffer(app, (*tab).buffer);
        }
        return;
    }

    if !cur.exists {
        (*bw).conflict = true;
        (*bw).removed = true;
        sync_banners_for_buffer(app, (*tab).buffer);
        report_external_conflict(tab, bw, &cur, force_notify != 0);
        return;
    }

    if cur.file.inode != (*bw).stamp.file.inode {
        rearm_monitor(bw, (*tab).path);
    }

    // Ignore no-op mtime bumps (e.g. touch) when bytes on disk match the buffer
    if disk_matches_buffer(tab, &cur) {
        (*bw).stamp = cur;
        (*bw).conflict = false;
        (*bw).removed = false;
        (*bw).notified_stamp = EditorStamp::default();
        sync_banners_for_buffer(app, (*tab).buffer);
        return;
    }

    // Clean buffer + auto-reload enabled for this mode: reload silently in place
    if gtk::gtk_text_buffer_get_modified((*tab).buffer) == 0 && mode_auto_reload(tab) {
        let mut err: *mut c_char = null_mut();
        if editor_watch_reload_tab(app, tab, TRUE, &mut err) == 0 {
            (*bw).conflict = true;
            (*bw).removed = false;
            sync_banners_for_buffer(app, (*tab).buffer);
            if !err.is_null() {
                mode_notify(tab, err, true);
                glib::g_free(err.cast());
            }
        }
        return;
    }

    (*bw).conflict = true;
    (*bw).removed = false;
    sync_banners_for_buffer(app, (*tab).buffer);
    report_external_conflict(tab, bw, &cur, force_notify != 0);
}

/// Check every open tab (once per buffer, the active view preferred)
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_watch_check_all(app: *mut AppData) {
    let ew = watch_state(app);
    if ew.is_null() || (*ew).checking != 0 || (*app).editors.is_null() {
        return;
    }
    (*ew).checking = TRUE;
    // One representative tab per distinct buffer (prefer the active view),
    // visited in the hash table's order as before
    let by_buf = glib::g_hash_table_new(Some(glib::g_direct_hash), Some(glib::g_direct_equal));
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if t.is_null() || (*t).buffer.is_null() || !is_path_set(t) {
            continue;
        }
        let prev = glib::g_hash_table_lookup(by_buf, (*t).buffer.cast());
        if prev.is_null() || (*t).view_passive == 0 {
            glib::g_hash_table_insert(by_buf, (*t).buffer.cast(), t.cast());
        }
    }
    let mut iter: glib::GHashTableIter = std::mem::zeroed();
    let (mut key, mut val): (*mut c_void, *mut c_void) = (null_mut(), null_mut());
    glib::g_hash_table_iter_init(&mut iter, by_buf);
    while glib::g_hash_table_iter_next(&mut iter, &mut key, &mut val) != 0 {
        editor_watch_check_tab(app, val.cast(), FALSE);
    }
    glib::g_hash_table_destroy(by_buf);
    (*ew).checking = FALSE;
}

// --- Notepad dialogs: overwrite confirmation & manual reload ---

unsafe fn message_label(dlg: *mut gtk::GtkWidget, msg: *mut c_char) {
    let lbl = gtk::gtk_label_new(msg);
    glib::g_free(msg.cast());
    gtk::gtk_label_set_wrap(lbl.cast(), TRUE);
    gtk::gtk_label_set_max_width_chars(lbl.cast(), 58);
    gtk::gtk_label_set_xalign(lbl.cast(), 0.0);
    gtk::gtk_widget_set_margin_top(lbl, 14);
    gtk::gtk_widget_set_margin_bottom(lbl, 14);
    gtk::gtk_widget_set_margin_start(lbl, 16);
    gtk::gtk_widget_set_margin_end(lbl, 16);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), lbl);
}

unsafe fn run_dialog(dlg: *mut gtk::GtkWidget) -> c_int {
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_CANCEL);
    let resp = app_dialog_run(dlg.cast(), app_dialog_get_widget_for_response(dlg.cast(), APP_RESPONSE_CANCEL));
    app_dialog_destroy(dlg.cast());
    resp
}

/// Before saving tab: asks when the file changed or went away on disk
/// (Overwrite / Reload / Cancel)
///
/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs.
pub unsafe extern "C" fn editor_watch_before_save(app: *mut AppData, tab: *mut EditorTab) -> c_int {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() || (*tab).path.is_null() {
        return EDITOR_WATCH_SAVE_OK;
    }
    let mut removed: Gboolean = FALSE;
    if editor_watch_disk_changed(tab, &mut removed) == 0 {
        return EDITOR_WATCH_SAVE_OK;
    }
    let bw = buffer_watch_get((*tab).buffer);
    if !bw.is_null() && (*bw).prompt_open {
        return EDITOR_WATCH_SAVE_CANCEL;
    }
    if !bw.is_null() {
        (*bw).prompt_open = true;
    }
    let name = name_of(tab);
    let (dlg, msg);
    if removed != 0 {
        dlg = app_dialog_new_empty(tr_static("File Removed on Disk"), (*app).window);
        app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
        app_dialog_add_button(dlg.cast(), tr_static("_Save"), RESP_OVERWRITE);
        msg = glib::g_strdup_printf(tr_static("“%s” was removed from disk. Save the current buffer anyway?"), name);
    } else {
        dlg = app_dialog_new_empty(tr_static("File Changed on Disk"), (*app).window);
        app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
        app_dialog_add_button(dlg.cast(), tr_static("_Reload"), RESP_RELOAD);
        app_dialog_add_button(dlg.cast(), tr_static("_Overwrite"), RESP_OVERWRITE);
        msg = glib::g_strdup_printf(
            tr_static("“%s” has changed on disk since it was opened. Overwrite it with your changes, or reload from disk?"),
            name);
    }
    message_label(dlg, msg);
    let resp = run_dialog(dlg);
    if !bw.is_null() {
        (*bw).prompt_open = false;
    }
    if resp == RESP_OVERWRITE {
        return EDITOR_WATCH_SAVE_OK;
    }
    if resp == RESP_RELOAD {
        let mut err: *mut c_char = null_mut();
        if editor_watch_reload_tab(app, tab, TRUE, &mut err) == 0 && !err.is_null() {
            app_notice(app, err, FALSE);
        }
        glib::g_free(err.cast());
        return EDITOR_WATCH_SAVE_RELOADED;
    }
    EDITOR_WATCH_SAVE_CANCEL
}

/// Reload from Disk (tab context menu): asks before discarding unsaved edits
///
/// # Safety
/// `app` NULL or the application, `tab` NULL or one of its tabs.
pub unsafe extern "C" fn editor_watch_reload_interactive(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() || (*tab).path.is_null() {
        return;
    }
    if gtk::gtk_text_buffer_get_modified((*tab).buffer) != 0 && (*tab).is_buffer == 0 {
        let name = name_of(tab);
        let dlg = app_dialog_new_empty(tr_static("Reload from Disk"), (*app).window);
        app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
        app_dialog_add_button(dlg.cast(), tr_static("_Reload"), APP_RESPONSE_OK);
        let msg = glib::g_strdup_printf(tr_static("Discard unsaved changes in “%s” and reload from disk?"), name);
        message_label(dlg, msg);
        if run_dialog(dlg) != APP_RESPONSE_OK {
            return;
        }
    }
    let mut err: *mut c_char = null_mut();
    if editor_watch_reload_tab(app, tab, TRUE, &mut err) == 0 && !err.is_null() {
        mode_notify(tab, err, true);
    }
    glib::g_free(err.cast());
}

unsafe fn detach_editors_list(editors: *mut glib::GList) {
    let mut l = editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if t.is_null() || (*t).buffer.is_null() {
            continue;
        }
        let bw = buffer_watch_get((*t).buffer);
        if !bw.is_null() {
            (*bw).app = null_mut();
            cancel_monitor(bw);
        }
    }
}

/// The application closes: stop every monitor and the pending check
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn editor_watch_free(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    detach_editors_list((*app).editors);
    for i in 0..(*app).num_workspaces.max(0) as usize {
        detach_editors_list((*app).workspaces[i].editors);
    }
    let live: Vec<usize> = LIVE_WATCHES.with(|w| w.borrow().clone());
    for p in live {
        let bw = p as B;
        if (*bw).app == app {
            (*bw).app = null_mut();
            cancel_monitor(bw);
        }
    }
    let ew = (*app).editor_watch as *mut EditorWatch;
    if !ew.is_null() {
        if (*ew).check_source != 0 {
            glib::g_source_remove((*ew).check_source);
            (*ew).check_source = 0;
        }
        glib::g_free(ew.cast());
        (*app).editor_watch = null_mut();
    }
}
