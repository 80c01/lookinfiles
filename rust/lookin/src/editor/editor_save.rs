//! Saving the current tab without waiting for a busy disk
//! (editor/editor_save.rs): the text is written by a worker thread. A disk
//! that answers at once saves as a plain call would; else the editor stays
//! usable, and the tab is marked saved once the file is really written.

#![forbid(unsafe_code)]

use crate::core::app_events::{app_emit, notice, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::{App, Tab};
use crate::core::remote_path;
use crate::core::vfs::vfs_is_remote;
use crate::editor::editor::{editor_current, preview_path, tab_file_bytes, tab_write, update_preview_after_save};
use crate::editor::editor_defs::{app_base_dir, app_tabs, tab_alive, tab_buffer, tab_name, tab_path, tab_unsaved,
                                 tab_view};
use crate::editor::editor_modes::editor_tab_label_update;
use crate::editor::editor_watch::{editor_watch_before_save, editor_watch_is_saving, editor_watch_record,
                                  editor_watch_save_again, editor_watch_saving_begin, editor_watch_saving_end,
                                  EDITOR_WATCH_SAVE_OK, EDITOR_WATCH_SAVE_RELOADED};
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
    let name = tab_name(tab).unwrap_or_else(|| b"(null)".to_vec());
    notice(app, Some(&crate::glib::printf_strs(&tr("Cannot save %s: %s"), &[&name, e.message().as_bytes()])), false);
}

/// The file of tab was written, or not: edited, the text changed since
fn written(app: App, tab: &Tab, edited: bool, result: Result<(), gtk4::glib::Error>) -> bool {
    if let Err(e) = result {
        not_written(app, tab, &e);
        return false;
    }
    if let Some(b) = tab_buffer(tab).filter(|_| !edited) {
        b.set_modified(false);
    }
    editor_tab_label_update(tab);
    app_emit(app, APP_EVENT_FILES_CHANGED);
    update_preview_after_save(app, tab);
    true
}

fn focus(tab: &Tab) {
    if let Some(v) = tab_view(tab) {
        v.grab_focus();
    }
}

/// Save the current tab, its file checked on the disk first (check_disk):
/// whether a tab with a file was there. done learns whether it was
/// written, possibly later (editor_watch_is_saving() meanwhile); it is not
/// called when the user cancels or the tab closes before.
pub fn editor_save_soon(app: App, check_disk: bool, done: impl FnOnce(&Tab, bool) + 'static) -> bool {
    let Some(tab) = editor_current(app) else { return false };
    let Some(path) = tab_path(&tab) else { return false };
    if !editor_watch_is_saving(&tab) && check_disk {
        let act = editor_watch_before_save(app, &tab);
        if act != EDITOR_WATCH_SAVE_OK {
            focus(&tab);
            return act == EDITOR_WATCH_SAVE_RELOADED;
        }
        if !tab_alive(app, &tab) {
            return false; // closed while the dialog was up
        }
    }
    save_tab(app, &tab, path, Box::new(done));
    true
}

fn save_tab(app: App, tab: &Tab, path: Vec<u8>, done: Box<dyn FnOnce(&Tab, bool)>) {
    let Some(buffer) = tab_buffer(tab) else { return };
    if editor_watch_is_saving(tab) {
        // Once the write under way ends: the text of then
        let held = Rc::downgrade(tab);
        editor_watch_save_again(tab, Box::new(move || {
            if let Some((tab, path)) = held.upgrade().and_then(|t| tab_path(&t).map(|p| (t, p))) {
                if tab_alive(app, &tab) {
                    save_tab(app, &tab, path, done);
                }
            }
        }));
        return;
    }
    if vfs_is_remote(&path) {
        let result = tab_write(tab, &path);
        let ok = written(app, tab, false, result);
        focus(tab);
        done(tab, ok);
        return;
    }
    let text = tab_file_bytes(tab);
    let edited = Rc::new(Cell::new(false));
    let seen = edited.clone();
    let handler = buffer.connect_changed(move |_| seen.set(true));
    editor_watch_saving_begin(tab);
    let at_once = Rc::new(Cell::new(true));
    let (held, now) = (tab.clone(), at_once.clone());
    file_save_text_soon(path.clone(), text, PATIENCE, move |result| {
        let tab = &held;
        buffer.disconnect(handler);
        let again = editor_watch_saving_end(tab);
        if tab_alive(app, tab) {
            if result.is_ok() && tab_path(tab).as_deref() == Some(&path[..]) {
                editor_watch_record(tab);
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
    for tab in app_tabs(app) {
        // A question may have closed or reloaded it; the views of a file
        // share its buffer: saved once
        if !tab_alive(app, &tab) || !tab_unsaved(&tab) || !want(&tab) {
            continue;
        }
        let Some(path) = tab_path(&tab) else { continue };
        if editor_watch_is_saving(&tab) {
            save_tab(app, &tab, path, Box::new(|_, _| ())); // after the write under way
            continue;
        }
        if editor_watch_before_save(app, &tab) != EDITOR_WATCH_SAVE_OK || !tab_alive(app, &tab) {
            continue;
        }
        if let Err(e) = tab_write(&tab, &path) {
            not_written(app, &tab, &e);
            continue;
        }
        if let Some(b) = tab_buffer(&tab) {
            b.set_modified(false);
        }
        editor_tab_label_update(&tab);
        if preview_path(app).as_ref() == Some(&path) {
            update_preview_after_save(app, &tab);
        }
        saved += 1;
    }
    if saved > 0 {
        app_emit(app, APP_EVENT_FILES_CHANGED);
    }
    saved
}

/// Save All: every changed file of the workspace; a tab without a file yet
/// is named in the status bar (Save As gives it one)
pub fn editor_save_all(app: App) {
    if let Some(tab) = app_tabs(app).iter().find(|t| tab_unsaved(t) && !t.path.is_set()) {
        let name = tab_name(tab).unwrap_or_default();
        notice(app, Some(&crate::glib::printf_strs(&tr("%s has no file yet: use Save As"), &[&name])), false);
    }
    editor_save_files(app, |_| true);
}

/// The file a name typed in tab means: from the folder of the tab's file
/// (else the current folder), "~/" the home folder, "machine:/path" a remote
/// one. None: outside the folder opened on the remote machine
pub fn editor_named_path(app: App, tab: &Tab, name: &[u8]) -> Option<Vec<u8>> {
    if let Some(found) = remote_path::parse(app, name) {
        return found;
    }
    let path = match name.strip_prefix(b"~/") {
        Some(rest) => glib::home_dir().join(path_from_bytes(rest)),
        None => path_from_bytes(name),
    };
    if path.has_root() {
        return Some(path_bytes(&path).into_owned());
    }
    let dir = tab_path(tab).map(|p| dirname(&p)).or_else(|| app_base_dir(app)).unwrap_or_default();
    Some(path_bytes(&path_from_bytes(&dir).join(path)).into_owned())
}
