//! External file change detection and safe reload for open editor tabs
//! (editor/editor_watch.rs): a GFileMonitor per buffer (a remote
//! machine's file is polled over SFTP), a debounced check of every tab,
//! reload in place of clean buffers when the mode wants it, a conflict
//! banner in Notepad mode and messages in Vim and Emacs, a confirmation
//! before saving over a file changed on disk.

#![forbid(unsafe_code)]

use crate::core::app_events::{emit, notice, APP_EVENT_STATUS_CHANGED};
use crate::editor::editor_defs::tab_share;
use crate::core::app_types::Tab;
use crate::core::app_types::{app_static, App, AppData, EditorTab};
use crate::core::file_types::{file_content_is_text, FILE_SNIFF_BYTES};
use crate::core::text_encoding;
use crate::core::vfs::vfs_is_remote;
use crate::core::vfs_watch::{vfs_watch_forget, vfs_watch_new, VfsWatch};
use crate::editor::editor_defs::{app_ref, app_tabs, app_window, tab_buffer, tab_container, tab_final_break, tab_ref, tab_name, tab_path, tab_scroll, tab_view, EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM, EDIT_MAX_BYTES};
use crate::editor::editor_remote::editor_remote_get_contents;
use crate::editor::editor_stamp::{editor_stamp_changed, editor_stamp_equal, editor_stamp_read, EditorStamp};
use crate::gettext::tr;
use crate::glib::{printf_s, printf_strs};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::preview::diff_tab::diff_tab_open_two_texts;
use crate::widgets::dialog::{AppDialog, APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
use crate::widgets::diff_gutter;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_int;
use std::rc::{Rc, Weak};

const WATCH_DEBOUNCE_MS: u64 = 150;
const BUFFER_WATCH_KEY: &str = "editor-buffer-watch";
const BANNER_KEY: &str = "editor-watch-banner";
const RESP_OVERWRITE: c_int = 1;
const RESP_RELOAD: c_int = 2;

/// EditorWatchSaveAction
pub const EDITOR_WATCH_SAVE_OK: c_int = 0;
pub const EDITOR_WATCH_SAVE_RELOADED: c_int = 1;
pub const EDITOR_WATCH_SAVE_CANCEL: c_int = 2;

/// App-wide debounce state (one per application)
#[derive(Default)]
struct EditorWatch {
    check_source: Option<glib::SourceId>, // pending debounced check
    checking: bool,                       // re-entrancy guard
}

/// Per-buffer watch state (attached to the GtkTextBuffer)
struct BufferWatch {
    app: *mut AppData,
    stamp: EditorStamp,              // last synced disk metadata
    notified_stamp: EditorStamp,     // last disk metadata already reported to Vim/Emacs
    monitored_path: Option<Vec<u8>>, // path currently monitored by monitor
    monitor: Option<gtk4::gio::FileMonitor>,
    remote: Option<VfsWatch>, // a remote machine's file: polled over SFTP instead
    conflict: bool,           // disk differs from stamp
    removed: bool,            // file missing on disk
    reloading: bool,          // true during programmatic reload
    prompt_open: bool,        // re-entrancy guard for save confirmation dialog
}

impl BufferWatch {
    fn cancel_monitor(&mut self) {
        self.remote = None;
        if let Some(m) = self.monitor.take() {
            m.cancel();
        }
        self.monitored_path = None;
    }

    /// In sync with the disk at stamp: no conflict, nothing reported
    fn synced(&mut self, stamp: EditorStamp) {
        self.stamp = stamp;
        self.notified_stamp = EditorStamp::default();
        self.conflict = false;
        self.removed = false;
    }
}

impl Drop for BufferWatch {
    fn drop(&mut self) {
        self.cancel_monitor();
    }
}

type Bw = Rc<RefCell<BufferWatch>>;

/// The mode hooks: whether a clean buffer reloads by itself, how a message
/// is shown (tab, message, is an error)
#[derive(Clone, Copy)]
pub struct EditorWatchHooks {
    pub auto_reload: Option<fn(tab: *mut EditorTab) -> bool>,
    pub notify: Option<fn(tab: *mut EditorTab, msg: &str, is_error: bool)>,
}

thread_local! {
    static WATCH_HOOKS: Cell<Option<EditorWatchHooks>> = const { Cell::new(None) };
    // The debounce state of each application (by its address)
    static APP_WATCH: RefCell<HashMap<usize, EditorWatch>> = RefCell::new(HashMap::new());
    // Every live buffer watch, so that editor_watch_free also detaches the
    // buffers no tab list holds any more (closed tabs, a buffer kept alive)
    static LIVE_WATCHES: RefCell<Vec<Weak<RefCell<BufferWatch>>>> = const { RefCell::new(Vec::new()) };
}

/// Register mode hooks (called once at startup; None: the defaults)
pub fn editor_watch_set_hooks(h: Option<&EditorWatchHooks>) {
    WATCH_HOOKS.with(|c| c.set(h.copied()));
}

fn buffer_watch_get(buffer: &gtk4::TextBuffer) -> Option<Bw> {
    rust_data::<_, RefCell<BufferWatch>>(buffer, BUFFER_WATCH_KEY)
}

fn tab_watch(tab: &Tab) -> Option<Bw> {
    buffer_watch_get(&tab_buffer(EditorTab::as_raw(tab))?)
}

fn buffer_watch_ensure(app: *mut AppData, buffer: &gtk4::TextBuffer) -> Bw {
    if let Some(bw) = buffer_watch_get(buffer) {
        if !app.is_null() {
            bw.borrow_mut().app = app;
        }
        return bw;
    }
    let bw = Rc::new(RefCell::new(BufferWatch {
        app,
        stamp: EditorStamp::default(),
        notified_stamp: EditorStamp::default(),
        monitored_path: None,
        monitor: None,
        remote: None,
        conflict: false,
        removed: false,
        reloading: false,
        prompt_open: false,
    }));
    LIVE_WATCHES.with(|w| {
        let mut w = w.borrow_mut();
        w.retain(|x| x.strong_count() > 0);
        w.push(Rc::downgrade(&bw));
    });
    set_rust_data(buffer, BUFFER_WATCH_KEY, bw.clone());
    bw
}

fn schedule_check(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let key = app as usize;
    APP_WATCH.with(|m| {
        let mut m = m.borrow_mut();
        let ew = m.entry(key).or_default();
        if ew.check_source.is_none() {
            ew.check_source = Some(glib::timeout_add_local_once(
                std::time::Duration::from_millis(WATCH_DEBOUNCE_MS),
                move || {
                    // this source has run: forget it before the check
                    APP_WATCH.with(|m| {
                        if let Some(ew) = m.borrow_mut().get_mut(&key) {
                            ew.check_source = None;
                        }
                    });
                    editor_watch_check_all(app_static(app));
                },
            ));
        }
    });
}

/// The application a buffer watch belongs to (NULL when gone or detached)
fn watch_app(weak: &Weak<RefCell<BufferWatch>>) -> *mut AppData {
    weak.upgrade().map_or(std::ptr::null_mut(), |bw| bw.borrow().app)
}

fn rearm_monitor(bw: &Bw, path: Option<&[u8]>) {
    bw.borrow_mut().cancel_monitor();
    let Some(path) = path.filter(|p| !p.is_empty()) else { return };
    let weak = Rc::downgrade(bw);
    if vfs_is_remote(path) {
        // no file monitor sees a remote change
        let remote = vfs_watch_new(path, Box::new(move || schedule_check(watch_app(&weak))));
        let mut b = bw.borrow_mut();
        b.remote = Some(remote);
        b.monitored_path = Some(path.to_vec());
        return;
    }
    let file = gtk4::gio::File::for_path(crate::glib::path_from_bytes(path));
    if let Ok(mon) = file.monitor_file(gtk4::gio::FileMonitorFlags::NONE, None::<&gtk4::gio::Cancellable>) {
        use gtk4::gio::FileMonitorEvent as E;
        mon.connect_changed(move |_, _, _, event| {
            if matches!(event, E::Changed | E::ChangesDoneHint | E::Created | E::Deleted | E::MovedIn | E::MovedOut
                               | E::Renamed | E::Moved) {
                schedule_check(watch_app(&weak));
            }
        });
        let mut b = bw.borrow_mut();
        b.monitor = Some(mon);
        b.monitored_path = Some(path.to_vec());
    }
}

// --- Notepad conflict banner ---

struct WatchBanner {
    bar: gtk4::Box,
    label: gtk4::Label,
    compare_btn: gtk4::Button,
    reload_btn: gtk4::Button,
    keep_btn: gtk4::Button,
}

/// The name of a tab for messages (its name, else its path)
fn name_of(tab: &Tab) -> Vec<u8> {
    tab_name(EditorTab::as_raw(tab)).or_else(|| tab_path(EditorTab::as_raw(tab))).unwrap_or_default()
}

fn grab_view_focus(tab: &Tab) {
    if let Some(v) = tab_view(EditorTab::as_raw(tab)) {
        v.grab_focus();
    }
}

fn dismiss_conflict(tab: &Tab) {
    let Some(buffer) = tab_buffer(EditorTab::as_raw(tab)) else { return };
    let Some(bw) = buffer_watch_get(&buffer) else { return };
    let path = tab_path(EditorTab::as_raw(tab));
    let cur = editor_stamp_read(path.as_deref().unwrap_or_default());
    bw.borrow_mut().synced(cur);
    rearm_monitor(&bw, path.as_deref());
    sync_banners_for_buffer(tab.app, &buffer);
    grab_view_focus(tab);
}

/// The whole text of a buffer
fn buffer_text(buffer: &gtk4::TextBuffer) -> glib::GString {
    let (s, e) = buffer.bounds();
    buffer.text(&s, &e, true)
}

fn on_banner_compare_clicked(tab: &Tab) {
    let t = tab;
    let (Some(path), Some(buffer)) = (tab_path(EditorTab::as_raw(tab)),
        tab_buffer(EditorTab::as_raw(tab))) else { return };
    if t.app.is_null() {
        return;
    }
    let Ok(mut disk) = editor_remote_get_contents(&path) else { return };
    if std::str::from_utf8(&disk).is_err() {
        disk = text_encoding::to_utf8(&disk).0.as_bytes().to_vec();
    }
    let buf_txt = buffer_text(&buffer);
    let name = name_of(tab);
    let s = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    let title = s(printf_s(&tr("%s (Disk ↔ Buffer)"), &name));
    let llabel = s(printf_s(&tr("%s (On Disk)"), &name));
    let rlabel = s(printf_s(&tr("%s (Current Buffer)"), &name));
    diff_tab_open_two_texts(app_static(t.app), &title, &llabel, &disk, &rlabel, buf_txt.as_bytes(), Some(&path), Some(&name));
}

fn on_banner_reload_clicked(tab: &Tab) {
    let app = tab.app;
    if app.is_null() {
        return;
    }
    if let Err(err) = editor_watch_reload_tab(app, EditorTab::as_raw(tab), true) {
        notice(app_static(app), Some(err.as_bytes()), false);
    }
    grab_view_focus(tab);
}

/// tr() as a Rust string
fn trs(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

fn banner_button(bar: &gtk4::Box, tab: &Tab, label: &str, tip: &str, handler: fn(&Tab))
                 -> gtk4::Button {
    let b = gtk4::Button::with_label(label);
    b.set_focusable(false);
    b.set_tooltip_text(Some(tip));
    // the tab owns its container, hence the banner and its buttons
    let tab = Rc::downgrade(tab);
    b.connect_clicked(move |_| {
        if let Some(tab) = tab.upgrade() {
            handler(&tab);
        }
    });
    bar.append(&b);
    b
}

fn ensure_banner(tab: &Tab) -> Option<Rc<WatchBanner>> {
    let container = tab_container(EditorTab::as_raw(tab))?;
    if let Some(wb) = rust_data::<_, WatchBanner>(&container, BANNER_KEY) {
        return Some(wb);
    }
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    bar.add_css_class("editor-watch-bar");
    let label = gtk4::Label::new(None);
    label.set_xalign(0.0);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label.set_hexpand(true);
    bar.append(&label);
    let compare_btn = banner_button(&bar, tab, &trs("Compare"), &trs("Compare File on Disk with Current Buffer"),
                                    on_banner_compare_clicked);
    let reload_btn = banner_button(&bar, tab, &trs("Reload"), &trs("Reload File from Disk"), on_banner_reload_clicked);
    let keep_btn = banner_button(&bar, tab, &trs("Keep Mine"), &trs("Keep Current Buffer and Dismiss"),
                                 dismiss_conflict);
    bar.set_visible(false);
    container.downcast_ref::<gtk4::Box>()?.prepend(&bar);
    let wb = Rc::new(WatchBanner { bar, label, compare_btn, reload_btn, keep_btn });
    set_rust_data(&container, BANNER_KEY, wb.clone());
    Some(wb)
}

/// Show or hide the conflict banner of tab (Notepad mode only)
pub fn editor_watch_sync_view(tab: *mut EditorTab) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    let t = tab;
    let (Some(container), Some(buffer)) = (tab_container(EditorTab::as_raw(tab)),
        tab_buffer(EditorTab::as_raw(tab))) else { return };
    let state = buffer_watch_get(&buffer).map(|bw| {
        let b = bw.borrow();
        (b.conflict, b.removed)
    });
    // Purist per-mode: the top banner is shown only in Notepad mode
    let Some((true, removed)) = state.filter(|_| t.mode.get() == EDITOR_MODE_NOTEPAD) else {
        if let Some(wb) = rust_data::<_, WatchBanner>(&container, BANNER_KEY) {
            wb.bar.set_visible(false);
        }
        return;
    };
    let Some(wb) = ensure_banner(tab) else { return };
    wb.label.set_text(&if removed { trs("This file was removed from disk.") } else { trs("This file changed on disk.") });
    wb.compare_btn.set_visible(!removed);
    wb.reload_btn.set_visible(!removed);
    wb.keep_btn.set_label(&if removed { trs("Keep") } else { trs("Keep Mine") });
    wb.bar.set_visible(true);
}

fn sync_banners_for_buffer(app: *mut AppData, buffer: &gtk4::TextBuffer) {
    if app.is_null() {
        return;
    }
    for t in app_tabs(app_static(app)) {
        if tab_ref(t).is_some_and(|tv| tv.buffer.ptr() == buffer.as_ptr()) {
            editor_watch_sync_view(t);
        }
    }
}

// --- Helpers ---

fn mode_auto_reload(tab: &Tab) -> bool {
    let t = tab;
    if let Some(f) = WATCH_HOOKS.with(Cell::get).and_then(|h| h.auto_reload) {
        return f(EditorTab::as_raw(tab));
    }
    t.mode.get() == EDITOR_MODE_NOTEPAD
}

fn mode_notify(tab: &Tab, msg: &str, is_error: bool) {
    let t = tab;
    if let Some(f) = WATCH_HOOKS.with(Cell::get).and_then(|h| h.notify) {
        f(EditorTab::as_raw(tab), msg, is_error);
        return;
    }
    notice(app_static(t.app), Some(msg.as_bytes()), false);
}

fn set_path(tab: &Tab) -> Option<Vec<u8>> {
    tab_path(EditorTab::as_raw(tab)).filter(|p| !p.is_empty())
}

/// TRUE when the raw bytes on disk equal the current buffer text +
/// final_break (e.g. after `touch` or an identical rewrite)
fn disk_matches_buffer(tab: &Tab, cur: &EditorStamp) -> bool {
    let (Some(path), Some(buffer)) = (tab_path(EditorTab::as_raw(tab)),
        tab_buffer(EditorTab::as_raw(tab))) else { return false };
    if !cur.exists || cur.file.size > EDIT_MAX_BYTES {
        return false;
    }
    let Ok(d) = editor_remote_get_contents(&path) else { return false };
    let lines = buffer_text(&buffer);
    let l = lines.as_bytes();
    let fb = tab_final_break(EditorTab::as_raw(tab));
    d.len() == l.len() + fb.len() && &d[..l.len()] == l && d[l.len()..] == fb[..]
}

/// A message of a translated format with the tab's name for %s
fn named(format: std::ffi::CString, name: &[u8]) -> String {
    String::from_utf8_lossy(&printf_s(&format, name)).into_owned()
}

// --- Recording, reloading and checking ---

/// Record the current disk stamp of tab->path and arm its monitor; clears
/// any pending conflict state and hides the banners of tab->buffer's views
pub fn editor_watch_record(tab: *mut EditorTab) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    let (Some(buffer), Some(path)) = (tab_buffer(EditorTab::as_raw(tab)), set_path(tab)) else { return };
    let app = tab.app;
    let bw = buffer_watch_ensure(app, &buffer);
    vfs_watch_forget(&path); // a remote file: read now, not the reading before a save
    let cur = editor_stamp_read(&path);
    let need_rearm = {
        let mut b = bw.borrow_mut();
        let need = (b.monitor.is_none() && b.remote.is_none())
            || b.monitored_path.as_deref() != Some(&path[..])
            || cur.file.inode != b.stamp.file.inode;
        b.synced(cur);
        need
    };
    if need_rearm {
        rearm_monitor(&bw, Some(&path));
    }
    sync_banners_for_buffer(app, &buffer);
}

/// tab->path changed (Save As): watch the new path
pub fn editor_watch_retarget(tab: *mut EditorTab) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    let Some(buffer) = tab_buffer(EditorTab::as_raw(tab)) else { return };
    if let Some(bw) = buffer_watch_get(&buffer) {
        bw.borrow_mut().cancel_monitor();
    }
    editor_watch_record(EditorTab::as_raw(tab));
}

/// Whether the file on disk differs from the recorded stamp (and the text);
/// removed (when given) tells whether it went away
pub fn editor_watch_disk_changed(tab: *mut EditorTab, removed: Option<&mut bool>) -> bool {
    let (changed, gone) = tab_share(tab).map_or((false, false), |t| disk_change(&t));
    if let Some(r) = removed {
        *r = gone;
    }
    changed
}

/// (changed, removed) of editor_watch_disk_changed()
fn disk_change(tab: &Tab) -> (bool, bool) {
    let (Some(buffer), Some(path)) = (tab_buffer(EditorTab::as_raw(tab)), set_path(tab)) else { return (false, false) };
    let Some(bw) = buffer_watch_get(&buffer) else { return (false, false) };
    let stamp = bw.borrow().stamp;
    if !stamp.valid {
        return (false, false);
    }
    let (changed, cur) = editor_stamp_changed(&path, &stamp);
    if !changed {
        return (false, false);
    }
    if !cur.exists {
        return (true, true);
    }
    if disk_matches_buffer(tab, &cur) {
        {
            let mut b = bw.borrow_mut();
            b.stamp = cur;
            b.conflict = false;
            b.removed = false;
        }
        rearm_monitor(&bw, Some(&path));
        sync_banners_for_buffer(tab.app, &buffer);
        return (false, false);
    }
    (true, false)
}

/// TRUE while the buffer is being reloaded from disk
pub fn editor_watch_is_reloading(buffer: &impl IsA<gtk4::TextBuffer>) -> bool {
    buffer_watch_get(buffer.upcast_ref()).is_some_and(|bw| bw.borrow().reloading)
}

/// Reload tab's buffer from disk (every view of it), keeping the cursor
/// and scroll; the message of why not when it cannot
pub fn editor_watch_reload_tab(app: *mut AppData, tab: *mut EditorTab, show_notice: bool) -> Result<(), String> {
    let Some(tab) = tab_share(tab) else { return Err(trs("No file to reload")) };
    let tab = &tab;
    let (Some(buf), Some(path)) = (tab_buffer(EditorTab::as_raw(tab)), set_path(tab)) else {
        return Err(trs("No file to reload"));
    };
    let name = name_of(tab);
    let cur = editor_stamp_read(&path);
    if !cur.exists {
        return Err(named(tr("Cannot read %s: file does not exist"), &name));
    }
    if cur.file.size > EDIT_MAX_BYTES {
        return Err(named(tr("%s is too large to reload"), &name));
    }
    let mut data = match editor_remote_get_contents(&path) {
        Ok(d) => d,
        Err(gerr) => {
            let msg = printf_strs(&tr("Cannot read %s: %s"), &[&name, gerr.message().as_bytes()]);
            return Err(String::from_utf8_lossy(&msg).into_owned());
        }
    };
    if std::str::from_utf8(&data).is_err() {
        if !file_content_is_text(&data[..data.len().min(FILE_SNIFF_BYTES)]) {
            return Err(named(tr("%s is now a binary file: not reloaded"), &name));
        }
        // (as a C string: up to a NUL, as the C read it)
        data = crate::glib::until_nul(text_encoding::to_utf8(&data).0.as_bytes()).to_vec();
    }
    let line_ending = text_encoding::line_ending_detect(&data);
    let final_break = text_encoding::final_break(&data);
    // (inserted up to a NUL, as a C string was)
    let body = crate::glib::until_nul(&data[..data.len() - final_break.to_bytes().len()]);
    let contents = String::from_utf8_lossy(body);

    // Remember cursor (line, char offset) and vertical scroll per view
    let cur_it = buf.iter_at_mark(&buf.get_insert());
    let saved_line = cur_it.line();
    let saved_col = cur_it.line_offset();

    let mut views: Vec<(*mut EditorTab, f64)> = Vec::new();
    if !app.is_null() {
        for t in app_tabs(app_static(app)) {
            let Some(tm) = tab_ref(t).filter(|tm| tm.buffer.ptr() == buf.as_ptr()) else { continue };
            tm.line_ending.set(Some(line_ending));
            tm.final_break.set(Some(final_break));
            views.push((t, tab_scroll(t).map_or(0.0, |s| s.vadjustment().value())));
        }
    } else {
        let tm = tab;
        tm.line_ending.set(Some(line_ending));
        tm.final_break.set(Some(final_break));
    }

    let bw = buffer_watch_ensure(app, &buf);
    bw.borrow_mut().reloading = true;
    // Delete and insert, not gtk_text_buffer_set_text(): that one is an
    // irreversible action (no undo, and a GTK warning inside a user action)
    let (mut start, mut end) = buf.bounds();
    buf.begin_user_action();
    buf.delete(&mut start, &mut end);
    buf.insert(&mut start, &contents);
    buf.end_user_action();
    buf.set_modified(false);
    bw.borrow_mut().reloading = false;

    // Restore cursor clamped to the new buffer dimensions
    let hi = (buf.line_count() - 1).max(0);
    let line = saved_line.clamp(0, hi);
    let at_line = |line| buf.iter_at_line(line).unwrap_or_else(|| buf.end_iter());
    let mut dest = at_line(line);
    let max_col = dest.chars_in_line();
    if max_col > 0 && !dest.ends_line() {
        let target_col = saved_col.min(max_col);
        // Avoid stepping past a trailing newline character on the line
        dest.set_line_offset(target_col);
        if dest.line() != line {
            dest = at_line(line);
            if !dest.ends_line() {
                dest.forward_to_line_end();
            }
        }
    }
    buf.place_cursor(&dest);

    // Restore scroll and refresh diff gutters across all split views
    for &(t, v) in &views {
        if let Some(s) = tab_scroll(t) {
            let adj = s.vadjustment();
            let lower = adj.lower();
            let max_v = lower.max(adj.upper() - adj.page_size());
            let value = if v > max_v { max_v } else if v < lower { lower } else { v };
            adj.set_value(value);
        }
        if let (Some(view), Some(p)) = (tab_view(t), tab_path(t)) {
            diff_gutter::set_file(&view, Some(&p));
        }
    }

    // Update stamp, re-arm monitor and hide any conflict banner
    bw.borrow_mut().synced(cur);
    rearm_monitor(&bw, Some(&path));
    sync_banners_for_buffer(app, &buf);

    if !app.is_null() {
        emit(app_static(app), APP_EVENT_STATUS_CHANGED);
    }
    if show_notice {
        let mode = tab.mode.get();
        let msg = if mode == EDITOR_MODE_VIM {
            named(tr("\"%s\" reloaded (changed on disk)"), &name)
        } else if mode == EDITOR_MODE_EMACS || mode == EDITOR_MODE_ORGMODE {
            named(tr("Reverted buffer '%s'"), &name)
        } else {
            named(tr("Reloaded %s (changed on disk)"), &name)
        };
        mode_notify(tab, &msg, false);
    }
    Ok(())
}

fn report_external_conflict(tab: &Tab, bw: &Bw, cur: &EditorStamp, force_notify: bool) {
    let removed = {
        let mut b = bw.borrow_mut();
        if !force_notify && editor_stamp_equal(&b.notified_stamp, cur) {
            return;
        }
        b.notified_stamp = *cur;
        b.removed
    };
    let name = name_of(tab);
    let mode = tab.mode.get();
    if mode == EDITOR_MODE_VIM {
        let msg = if removed {
            named(tr("W12: Warning: File \"%s\" no longer exists"), &name)
        } else {
            named(tr("W11: Warning: File \"%s\" has changed since editing started (use :e! to reload)"), &name)
        };
        mode_notify(tab, &msg, true);
    } else if mode == EDITOR_MODE_EMACS || mode == EDITOR_MODE_ORGMODE {
        let msg = if removed {
            named(tr("%s no longer exists on disk"), &name)
        } else {
            named(tr("%s changed on disk; type M-x revert-buffer to reload"), &name)
        };
        mode_notify(tab, &msg, false);
    }
}

/// Mark the buffer of bw in conflict with the disk (removed or changed)
fn set_conflict(app: App, bw: &Bw, buffer: &gtk4::TextBuffer, removed: bool) {
    {
        let mut b = bw.borrow_mut();
        b.conflict = true;
        b.removed = removed;
    }
    sync_banners_for_buffer(app.as_raw(), buffer);
}

/// Compare tab's file with its stamp: reload a clean buffer when the mode
/// wants it, else show the conflict (banner or message; force_notify:
/// report it again)
pub fn editor_watch_check_tab(app: *mut AppData, tab: *mut EditorTab, force_notify: bool) {
    if app.is_null() {
        return;
    }
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    let (Some(buffer), Some(path)) = (tab_buffer(EditorTab::as_raw(tab)), set_path(tab)) else { return };
    let Some(bw) = buffer_watch_get(&buffer).filter(|bw| bw.borrow().stamp.valid) else {
        editor_watch_record(EditorTab::as_raw(tab));
        return;
    };
    let (stamp, busy, conflict) = {
        let b = bw.borrow();
        (b.stamp, b.reloading || b.prompt_open, b.conflict)
    };
    if busy {
        return;
    }

    let (changed, cur) = editor_stamp_changed(&path, &stamp);
    if !changed {
        if conflict {
            {
                let mut b = bw.borrow_mut();
                b.conflict = false;
                b.removed = false;
                b.notified_stamp = EditorStamp::default();
            }
            sync_banners_for_buffer(app, &buffer);
        }
        return;
    }

    if !cur.exists {
        set_conflict(app_static(app), &bw, &buffer, true);
        report_external_conflict(tab, &bw, &cur, force_notify);
        return;
    }

    if cur.file.inode != stamp.file.inode {
        rearm_monitor(&bw, Some(&path));
    }

    // Ignore no-op mtime bumps (e.g. touch) when bytes on disk match the buffer
    if disk_matches_buffer(tab, &cur) {
        bw.borrow_mut().synced(cur);
        sync_banners_for_buffer(app, &buffer);
        return;
    }

    // Clean buffer + auto-reload enabled for this mode: reload silently in place
    if !buffer.is_modified() && mode_auto_reload(tab) {
        if let Err(err) = editor_watch_reload_tab(app, EditorTab::as_raw(tab), true) {
            set_conflict(app_static(app), &bw, &buffer, false);
            mode_notify(tab, &err, true);
        }
        return;
    }

    set_conflict(app_static(app), &bw, &buffer, false);
    report_external_conflict(tab, &bw, &cur, force_notify);
}

/// Check every open tab (once per buffer, the active view preferred; also
/// an application event handler)
pub fn editor_watch_check_all(app: App) {
    let tabs = app_tabs(app);
    if tabs.is_empty() {
        return;
    }
    let key = std::ptr::from_ref(app) as usize;
    let started = APP_WATCH.with(|m| {
        let mut m = m.borrow_mut();
        let ew = m.entry(key).or_default();
        !std::mem::replace(&mut ew.checking, true)
    });
    if !started {
        return;
    }
    // One representative tab per distinct buffer (prefer the active view),
    // in the order the buffers come in the list
    let mut by_buf: Vec<(*mut gtk4::ffi::GtkTextBuffer, *mut EditorTab)> = Vec::new();
    for t in tabs {
        let Some(tv) = tab_ref(t) else { continue };
        if tv.buffer.ptr().is_null() || tab_share(t).and_then(|t| set_path(&t)).is_none() {
            continue;
        }
        match by_buf.iter_mut().find(|(b, _)| *b == tv.buffer.ptr()) {
            Some(e) => {
                if !tv.view_passive.get() {
                    e.1 = t;
                }
            }
            None => by_buf.push((tv.buffer.ptr(), t)),
        }
    }
    for (_, t) in by_buf {
        editor_watch_check_tab(app.as_raw(), t, false);
    }
    APP_WATCH.with(|m| {
        if let Some(ew) = m.borrow_mut().get_mut(&key) {
            ew.checking = false;
        }
    });
}

// --- Notepad dialogs: overwrite confirmation & manual reload ---

fn message_label(dlg: &AppDialog, msg: &str) {
    let lbl = gtk4::Label::new(Some(msg));
    lbl.set_wrap(true);
    lbl.set_max_width_chars(58);
    lbl.set_xalign(0.0);
    lbl.set_margin_top(14);
    lbl.set_margin_bottom(14);
    lbl.set_margin_start(16);
    lbl.set_margin_end(16);
    dlg.content_area().append(&lbl);
}

/// A new dialog for the application's window with a Cancel button
fn new_dialog(app: App, title: std::ffi::CString) -> AppDialog {
    let window = app_window(app);
    let dlg = AppDialog::new(Some(&title.to_string_lossy()), window.as_ref());
    dlg.add_button(&trs("_Cancel"), APP_RESPONSE_CANCEL);
    dlg
}

fn run_dialog(dlg: AppDialog) -> c_int {
    dlg.set_default_response(APP_RESPONSE_CANCEL);
    let resp = dlg.run(dlg.widget_for_response(APP_RESPONSE_CANCEL).as_ref());
    dlg.destroy();
    resp
}

/// Before saving tab: asks when the file changed or went away on disk
/// (Overwrite / Reload / Cancel)
pub fn editor_watch_before_save(app: *mut AppData, tab: *mut EditorTab) -> c_int {
    let Some(tab) = tab_share(tab) else { return EDITOR_WATCH_SAVE_OK };
    let tab = &tab;
    if app.is_null() || tab_path(EditorTab::as_raw(tab)).is_none() {
        return EDITOR_WATCH_SAVE_OK;
    }
    let Some(buffer) = tab_buffer(EditorTab::as_raw(tab)) else { return EDITOR_WATCH_SAVE_OK };
    let mut removed = false;
    if !editor_watch_disk_changed(EditorTab::as_raw(tab), Some(&mut removed)) {
        return EDITOR_WATCH_SAVE_OK;
    }
    let bw = buffer_watch_get(&buffer);
    if let Some(bw) = &bw {
        if std::mem::replace(&mut bw.borrow_mut().prompt_open, true) {
            return EDITOR_WATCH_SAVE_CANCEL;
        }
    }
    let name = name_of(tab);
    let dlg;
    if removed {
        dlg = new_dialog(app_static(app), tr("File Removed on Disk"));
        dlg.add_button(&trs("_Save"), RESP_OVERWRITE);
        message_label(&dlg, &named(tr("“%s” was removed from disk. Save the current buffer anyway?"), &name));
    } else {
        dlg = new_dialog(app_static(app), tr("File Changed on Disk"));
        dlg.add_button(&trs("_Reload"), RESP_RELOAD);
        dlg.add_button(&trs("_Overwrite"), RESP_OVERWRITE);
        message_label(&dlg, &named(tr("“%s” has changed on disk since it was opened. Overwrite it with your changes, or reload from disk?"), &name));
    }
    let resp = run_dialog(dlg);
    if let Some(bw) = &bw {
        bw.borrow_mut().prompt_open = false;
    }
    if resp == RESP_OVERWRITE {
        return EDITOR_WATCH_SAVE_OK;
    }
    if resp == RESP_RELOAD {
        if let Err(err) = editor_watch_reload_tab(app, EditorTab::as_raw(tab), true) {
            notice(app_static(app), Some(err.as_bytes()), false);
        }
        return EDITOR_WATCH_SAVE_RELOADED;
    }
    EDITOR_WATCH_SAVE_CANCEL
}

/// Reload from Disk (tab context menu): asks before discarding unsaved edits
pub fn editor_watch_reload_interactive(app: *mut AppData, tab: *mut EditorTab) {
    let Some(tab) = tab_share(tab) else { return };
    let tab = &tab;
    if app.is_null() || tab_path(EditorTab::as_raw(tab)).is_none() {
        return;
    }
    let Some(buffer) = tab_buffer(EditorTab::as_raw(tab)) else { return };
    if buffer.is_modified() && tab_ref(EditorTab::as_raw(tab)).is_some_and(|t| !t.is_buffer.get()) {
        let dlg = new_dialog(app_static(app), tr("Reload from Disk"));
        dlg.add_button(&trs("_Reload"), APP_RESPONSE_OK);
        message_label(&dlg, &named(tr("Discard unsaved changes in “%s” and reload from disk?"), &name_of(tab)));
        if run_dialog(dlg) != APP_RESPONSE_OK {
            return;
        }
    }
    if let Err(err) = editor_watch_reload_tab(app, EditorTab::as_raw(tab), true) {
        mode_notify(tab, &err, true);
    }
}

fn detach(bw: &Bw) {
    let mut b = bw.borrow_mut();
    b.app = std::ptr::null_mut();
    b.cancel_monitor();
}

/// The application closes: stop every monitor and the pending check
pub fn editor_watch_free(app: *mut AppData) {
    let Some(a) = app_ref(app) else { return };
    let mut tabs = app_tabs(app_static(app));
    for i in 0..a.num_workspaces.get().max(0) as usize {
        tabs.extend(crate::core::app_types::tab_ptrs(&a.workspaces[i].editors));
    }
    for t in tabs {
        if let Some(bw) = tab_share(t).and_then(|t| tab_watch(&t)) {
            detach(&bw);
        }
    }
    let live: Vec<Bw> = LIVE_WATCHES.with(|w| w.borrow().iter().filter_map(Weak::upgrade).collect());
    for bw in live {
        if bw.borrow().app == app {
            detach(&bw);
        }
    }
    if let Some(ew) = APP_WATCH.with(|m| m.borrow_mut().remove(&(app as usize))) {
        if let Some(id) = ew.check_source {
            id.remove();
        }
    }
}
