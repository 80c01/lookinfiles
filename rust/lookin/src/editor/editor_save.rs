//! Saving the current tab without waiting for a busy disk
//! (editor/editor_save.rs): the text is written by a worker thread. A disk
//! that answers at once saves as a plain call would; else the editor stays
//! usable, and the tab is marked saved once the file is really written.

#![forbid(unsafe_code)]

use crate::core::app_events::AppEvent;
use crate::core::app_events::{app_emit, notice};
use crate::core::app_types::{App, Tab};
use crate::core::vfs::vfs_is_remote;
use crate::editor::editor::{editor_current, preview_path, update_preview_after_save};
use crate::editor::editor_defs::app_base_dir;
use crate::editor::editor_watch::editor_watch_before_save;
use crate::editor::editor_watch::WatchSave;
use crate::editor::file_save::file_save_text_soon;
use crate::gettext::tr;
use crate::glib::{dirname, path_bytes, path_from_bytes};
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// The longest the UI waits for the disk
const PATIENCE: Duration = Duration::from_millis(100);

fn not_written(app: App, tab: &Tab, e: &gtk4::glib::Error) {
    let name = tab.name().unwrap_or_else(|| b"(null)".to_vec());
    notice(app, Some(&crate::glib::printf_strs(&tr("Cannot save %s: %s"), &[&name, e.message().as_bytes()])), false);
}

/// The file of tab was written, or not: edited, the text changed since
fn written(app: App, tab: &Tab, edited: bool, result: Result<(), gtk4::glib::Error>) -> bool {
    if let Err(e) = result {
        not_written(app, tab, &e);
        return false;
    }
    if let Some(b) = tab.buffer().filter(|_| !edited) {
        b.set_modified(false);
    }
    tab.update_label();
    app_emit(app, AppEvent::FilesChanged);
    update_preview_after_save(app, tab);
    true
}

fn focus(tab: &Tab) {
    if let Some(v) = tab.view() {
        v.grab_focus();
    }
}

/// Save the current tab, its file checked on the disk first (check_disk):
/// whether a tab with a file was there. done learns whether it was
/// written, possibly later (EditorTab::watch_is_saving() meanwhile); it is not
/// called when the user cancels or the tab closes before.
pub fn editor_save_soon(app: App, check_disk: bool, done: impl FnOnce(&Tab, bool) + 'static) -> bool {
    let Some(tab) = editor_current(app) else { return false };
    let Some(path) = tab.path() else { return false };
    if !tab.watch_is_saving() && check_disk {
        let act = editor_watch_before_save(app, &tab);
        if act != WatchSave::Ok {
            focus(&tab);
            return act == WatchSave::Reloaded;
        }
        if !app.editors.tab_alive(&tab) {
            return false; // closed while the dialog was up
        }
    }
    save_tab(app, &tab, path, Box::new(done));
    true
}

fn save_tab(app: App, tab: &Tab, path: Vec<u8>, done: Box<dyn FnOnce(&Tab, bool)>) {
    let Some(buffer) = tab.buffer() else { return };
    if tab.watch_is_saving() {
        // Once the write under way ends: the text of then
        let held = Rc::downgrade(tab);
        tab.watch_save_again(Box::new(move || {
            if let Some((tab, path)) = held.upgrade().and_then(|t| t.path().map(|p| (t, p))) {
                if app.editors.tab_alive(&tab) {
                    save_tab(app, &tab, path, done);
                }
            }
        }));
        return;
    }
    if vfs_is_remote(&path) {
        let result = tab.write_to(&path);
        let ok = written(app, tab, false, result);
        focus(tab);
        done(tab, ok);
        return;
    }
    let text = tab.file_bytes();
    let edited = Rc::new(Cell::new(false));
    let seen = edited.clone();
    let handler = buffer.connect_changed(move |_| seen.set(true));
    tab.watch_saving_begin();
    let at_once = Rc::new(Cell::new(true));
    let (held, now) = (tab.clone(), at_once.clone());
    file_save_text_soon(path.clone(), text, PATIENCE, move |result| {
        let tab = &held;
        buffer.disconnect(handler);
        let again = tab.watch_saving_end();
        if app.editors.tab_alive(tab) {
            if result.is_ok() && tab.path().as_deref() == Some(&path[..]) {
                tab.watch_record();
            }
            let ok = written(app, tab, edited.get(), result);
            if now.get() {
                focus(tab);
            }
            done(tab, ok);
        }
        if let Some(again) = again {
            again();
        }
    });
    at_once.set(false);
}

/// Save the changed files of the workspace's tabs that want takes, as Ctrl+S
/// does (a file changed on disk meanwhile asks first) without moving the
/// focus; how many were written. One that cannot be written stays changed,
/// the status bar says why, and the others are saved.
pub fn editor_save_files(app: App, want: impl Fn(&Tab) -> bool) -> u32 {
    let mut saved = 0;
    for tab in app.editors.open_tabs() {
        // A question may have closed or reloaded it; the views of a file
        // share its buffer: saved once
        if !app.editors.tab_alive(&tab) || !tab.is_unsaved() || !want(&tab) {
            continue;
        }
        let Some(path) = tab.path() else { continue };
        if tab.watch_is_saving() {
            save_tab(app, &tab, path, Box::new(|_, _| ())); // after the write under way
            continue;
        }
        if editor_watch_before_save(app, &tab) != WatchSave::Ok || !app.editors.tab_alive(&tab) {
            continue;
        }
        if let Err(e) = tab.write_to(&path) {
            not_written(app, &tab, &e);
            continue;
        }
        if let Some(b) = tab.buffer() {
            b.set_modified(false);
        }
        tab.update_label();
        if preview_path(app).as_ref() == Some(&path) {
            update_preview_after_save(app, &tab);
        }
        saved += 1;
    }
    if saved > 0 {
        app_emit(app, AppEvent::FilesChanged);
    }
    saved
}

/// Save All: every changed file of the workspace; a tab without a file yet
/// is named in the status bar (Save As gives it one)
pub fn editor_save_all(app: App) {
    if let Some(tab) = app.editors.open_tabs().iter().find(|t| t.is_unsaved() && !t.path.is_set()) {
        let name = tab.name().unwrap_or_default();
        notice(app, Some(&crate::glib::printf_strs(&tr("%s has no file yet: use Save As"), &[&name])), false);
    }
    editor_save_files(app, |_| true);
}

/// The file a name typed in tab means: from the folder of the tab's file
/// (else the current folder), "~/" the home folder, "machine:/path" a remote
/// one. None: outside the folder opened on the remote machine
pub fn editor_named_path(app: App, tab: &Tab, name: &[u8]) -> Option<Vec<u8>> {
    if let Some(found) = app.explorer.parse_path(name) {
        return found;
    }
    let path = match name.strip_prefix(b"~/") {
        Some(rest) => glib::home_dir().join(path_from_bytes(rest)),
        None => path_from_bytes(name),
    };
    if path.has_root() {
        return Some(path_bytes(&path).into_owned());
    }
    let dir = tab.path().map(|p| dirname(&p)).or_else(|| app_base_dir(app)).unwrap_or_default();
    Some(path_bytes(&path_from_bytes(&dir).join(path)).into_owned())
}
