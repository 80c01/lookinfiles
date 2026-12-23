//! The Vim commands that write files and close tabs (`:w`, `:saveas`, `:q`),
//! for the host of the Vim engine (editor_vim.rs)

use crate::code::code_index::code_index_project_root;
use crate::code::code_nav::{code_nav_jump, code_nav_remember};
use crate::core::app_events::{app_emit, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::{App, Tab};
use crate::core::{remote_path, text_encoding, vfs};
use crate::editor::editor::{editor_close, editor_open, editor_save_current_force, tab_write};
use crate::editor::editor_defs::{app_base_dir, tab_alive, tab_buffer, tab_final_break, tab_name, tab_path};
use crate::editor::editor_modes::{editor_save_tab_as, editor_tab_label_update};
use crate::editor::editor_view::editor_view_twin;
use crate::editor::editor_watch::editor_watch_disk_changed;
use crate::editor::file_save::file_save_text;
use crate::glib::{basename, dirname, path_bytes, path_from_bytes, FALSE};
use gtk4::prelude::*;
use std::ffi::c_int;
use std::rc::Rc;

/// An ex command's error message (E32...); empty: the failure was shown
pub type ExError = Vec<u8>;

/// What to say of a file written (empty: already said)
type Written = Result<String, ExError>;

pub fn tab_is_modified(tab: &Tab) -> bool {
    tab_buffer(tab).is_some_and(|b| b.is_modified())
}

/// As Vim counts them: the lines and the bytes written, final line break
/// included
fn report(name: &[u8], lines: c_int, bytes: usize) -> String {
    format!("\"{}\" {}L, {bytes}B written", String::from_utf8_lossy(name), if bytes > 0 { lines } else { 0 })
}

/// The file a command names, from the folder of the tab's file (else the
/// current folder); "machine:/path" for a remote one
fn named_path(app: App, tab: &Tab, name: &[u8]) -> Result<Vec<u8>, ExError> {
    if let Some(found) = remote_path::parse(app, name) {
        return found.ok_or_else(|| b"E212: Cannot open file for writing: outside the folder opened on the remote machine".to_vec());
    }
    let path = path_from_bytes(name);
    if path.has_root() {
        return Ok(name.to_vec());
    }
    let dir = tab_path(tab).map(|p| dirname(&p)).or_else(|| app_base_dir(app)).unwrap_or_default();
    Ok(path_bytes(&path_from_bytes(&dir).join(path)).into_owned())
}

/// The file a text names: from the folder of the tab's file, the folders
/// above it in the project, the current folder, then /usr/include
fn find_named(app: App, tab: &Tab, name: &[u8]) -> Option<Vec<u8>> {
    let is_file = |p: &[u8]| vfs::vfs_file_test(p, glib::ffi::G_FILE_TEST_EXISTS as c_int) && !vfs::vfs_file_test(p, glib::ffi::G_FILE_TEST_IS_DIR as c_int);
    if let Some(found) = remote_path::parse(app, name) {
        return found.filter(|p| is_file(p));
    }
    let home = name.strip_prefix(b"~/").map(|rest| path_bytes(&glib::home_dir().join(path_from_bytes(rest))).into_owned());
    let name = home.as_deref().unwrap_or(name);
    if path_from_bytes(name).has_root() {
        return Some(name.to_vec()).filter(|p| is_file(p));
    }
    let file = tab_path(tab);
    let root = file.as_deref().and_then(code_index_project_root);
    let mut dirs = Vec::new();
    if let Some(file) = file {
        let mut dir = dirname(&file);
        loop {
            dirs.push(dir.clone());
            let up = dirname(&dir);
            // Only inside the project
            if Some(&dir) == root.as_ref() || !root.as_ref().is_some_and(|r| up.starts_with(r)) {
                break;
            }
            dir = up;
        }
    }
    dirs.extend(app_base_dir(app));
    dirs.push(b"/usr/include".to_vec());
    let join = |d: &Vec<u8>| path_bytes(&path_from_bytes(d).join(path_from_bytes(name))).into_owned();
    dirs.iter().map(join).find(|p| is_file(p))
}

/// Open the file a text names, at a line (from 1) or where its tab is;
/// Ctrl+O comes back. false: there is none
pub fn open_named(tab: &Tab, name: &[u8], line: Option<c_int>) -> bool {
    let Some(app) = tab.app.get() else { return false };
    let Some(path) = find_named(app, tab, name) else { return false };
    // The engine still runs its command: the other tab waits
    let from = Rc::downgrade(tab);
    gtk4::glib::idle_add_local_once(move || {
        let Some(tab) = from.upgrade().filter(|t| tab_alive(app, t)) else { return };
        if let Some(line) = line {
            code_nav_jump(app, Some(&tab), &path, (line - 1).max(0), 0);
            return;
        }
        if let (Some(file), Some(b)) = (tab_path(&tab), tab_buffer(&tab)) {
            let it = b.iter_at_mark(&b.get_insert());
            code_nav_remember(app, &file, it.line(), it.line_index());
        }
        editor_open(app, basename(&path), &path);
    });
    true
}

/// E13 when path is another file than the tab's and exists
fn check_new(tab: &Tab, path: &[u8], force: bool) -> Result<(), ExError> {
    let exists = || vfs::vfs_file_test(path, glib::ffi::G_FILE_TEST_EXISTS as c_int);
    if !force && tab_path(tab).as_deref() != Some(path) && exists() {
        return Err(b"E13: File exists (add ! to override)".to_vec());
    }
    Ok(())
}

/// :saveas: the tab now edits the file name
pub fn save_as(tab: &Tab, name: &[u8], force: bool) -> Result<(), ExError> {
    let Some(app) = tab.app.get() else { return Err(Vec::new()) };
    let path = named_path(app, tab, name)?;
    check_new(tab, &path, force)?;
    let path = crate::glib::cstring(&path);
    // SAFETY: the application of a live tab, the tab, a C string
    if unsafe { editor_save_tab_as(app, tab, path.as_ptr()) } == FALSE {
        return Err(Vec::new()); // it said why
    }
    Ok(())
}

/// The tab's own file
fn save_own(app: App, tab: &Tab, force: bool) -> Written {
    let Some(file) = tab_path(tab) else { return Err(b"E32: No file name".to_vec()) };
    if !force && editor_watch_disk_changed(tab, None) {
        return Err(b"WARNING: The file has been changed since reading it!!! (use :w! to override)".to_vec());
    }
    app.set_last_focused(Some(tab));
    editor_save_current_force(app);
    if tab_is_modified(tab) {
        return Err([b"E212: Cannot open file for writing: ".as_slice(), &file].concat());
    }
    let Some(b) = tab_buffer(tab) else { return Ok(String::new()) };
    let (s, t) = b.bounds();
    let bytes = b.text(&s, &t, true).len() + tab_final_break(tab).len();
    Ok(report(&tab_name(tab).unwrap_or_else(|| b"(null)".to_vec()), b.line_count(), bytes))
}

/// The lines l1 to l2 as the file has them; fixeol: the last one of the
/// text gets a line break
fn lines_text(tab: &Tab, l1: c_int, l2: c_int, fixeol: bool) -> Vec<u8> {
    let Some(b) = tab_buffer(tab) else { return Vec::new() };
    let start = b.iter_at_line(l1).unwrap_or_else(|| b.start_iter());
    let next = b.iter_at_line(l2 + 1).filter(|_| l2 + 1 < b.line_count());
    let mut text = b.text(&start, &next.unwrap_or_else(|| b.end_iter()), true).as_bytes().to_vec();
    if next.is_none() {
        let fb = tab_final_break(tab);
        if fb.is_empty() && fixeol && b.char_count() > 0 {
            text.extend_from_slice(text_encoding::line_break(tab.line_ending.get().map(std::ffi::CStr::to_bytes)).to_bytes());
        }
        text.extend_from_slice(&fb);
    }
    text
}

/// :w: the lines (None: all) into the file name (empty: the tab's own). The
/// tab keeps its file and its unsaved state when another one is written.
pub fn write(tab: &Tab, lines: Option<(c_int, c_int)>, name: &[u8], force: bool, fixeol: bool) -> Written {
    let Some(app) = tab.app.get() else { return Err(Vec::new()) };
    if name.starts_with(b"!") || name.starts_with(b">>") {
        return Err(b"E492: :wq !command and :w >>file are not supported".to_vec());
    }
    let path = if name.is_empty() { tab_path(tab) } else { Some(named_path(app, tab, name)?) };
    let own = name.is_empty() || path == tab_path(tab);
    if own {
        if lines.is_some() {
            // The file would lose the other lines, still in the tab
            return Err(b"E140: Part of the text: name another file to write it to".to_vec());
        }
        return save_own(app, tab, force);
    }
    let path = path.unwrap_or_default();
    if lines.is_none() && tab_path(tab).is_none() {
        return save_as(tab, name, force).map(|()| String::new()); // the text gets its file
    }
    check_new(tab, &path, force)?;
    let last = tab_buffer(tab).map_or(0, |b| b.line_count() - 1);
    let (l1, l2) = lines.unwrap_or((0, last));
    let text = lines_text(tab, l1, l2, fixeol);
    if let Err(e) = file_save_text(&path, &text) {
        return Err([b"E212: Cannot open file for writing: ".as_slice(), &path, b": ", e.message().as_bytes()].concat());
    }
    app_emit(app, APP_EVENT_FILES_CHANGED);
    Ok(report(basename(&path), l2 - l1 + 1, text.len()))
}

/// Closing the tab frees the engine, which is still running the command:
/// it waits for the main loop (the tab used only while still open)
pub fn defer_close(tab: &Tab) {
    let Some(app) = tab.app.get() else { return };
    let held = Rc::downgrade(tab);
    gtk4::glib::idle_add_local_once(move || {
        let Some(tab) = held.upgrade() else { return };
        if tab_alive(app, &tab) {
            editor_close(app, &tab);
        }
    });
}

pub fn close_tab(tab: &Tab, force: bool) -> Result<(), ExError> {
    // A view of a split file closes: the other views keep the changes
    let Some(app) = tab.app.get() else { return Err(Vec::new()) };
    let twin = editor_view_twin(app, tab).is_some();
    let is_buffer = tab.is_buffer.get();
    if !twin && !force && tab_is_modified(tab) && !is_buffer {
        return Err(b"E37: No write since last change (add ! to override)".to_vec());
    }
    if force && !twin {
        if let Some(b) = tab_buffer(tab) {
            b.set_modified(false);
        }
    }
    defer_close(tab);
    Ok(())
}

/// The tabs of the workspace with unsaved changes (a split file: each view)
fn unsaved(app: App) -> Vec<Tab> {
    let open = app.editors.borrow().clone();
    open.into_iter().filter(|t| tab_is_modified(t) && !t.is_buffer.get()).collect()
}

fn shown_name(tab: &Tab) -> Vec<u8> {
    tab_name(tab).unwrap_or_else(|| b"[No Name]".to_vec())
}

/// The file of a tab that is not the current one: neither the focus nor the
/// preview moves to it
fn save_other(tab: &Tab, force: bool) -> Result<(), ExError> {
    let Some(file) = tab_path(tab) else {
        return Err([b"E141: No file name for buffer ".as_slice(), &shown_name(tab)].concat());
    };
    if !force && editor_watch_disk_changed(tab, None) {
        return Err([b"WARNING: ".as_slice(), &file, b" has been changed since reading it!!! (use :wa! to override)"].concat());
    }
    if let Err(e) = tab_write(tab, &file) {
        return Err([b"E212: Cannot open file for writing: ".as_slice(), &file, b": ", e.message().as_bytes()].concat());
    }
    if let Some(b) = tab_buffer(tab) {
        b.set_modified(false);
    }
    editor_tab_label_update(tab);
    Ok(())
}

/// :wall: every changed file of the workspace's tabs; one that cannot be
/// written does not stop the others (the first error)
pub fn write_all(tab: &Tab, force: bool) -> Written {
    let Some(app) = tab.app.get() else { return Err(Vec::new()) };
    let mut error = None;
    let mut written = 0;
    let own = tab_is_modified(tab) && !tab.is_buffer.get();
    if own {
        // The current one as :w does
        match save_own(app, tab, force) {
            Ok(_) => written += 1,
            Err(e) => error = Some(e),
        }
    }
    let mut others = 0;
    for other in unsaved(app) {
        // The views of a file share its buffer: saved once
        if !tab_is_modified(&other) || other.buffer.ptr() == tab.buffer.ptr() {
            continue;
        }
        match save_other(&other, force) {
            Ok(()) => others += 1,
            Err(e) => error = error.or(Some(e)),
        }
    }
    if others > 0 {
        app_emit(app, APP_EVENT_FILES_CHANGED);
    }
    written += others;
    match error {
        Some(e) => Err(e),
        None => Ok(format!("{written} file{} written", if written == 1 { "" } else { "s" })),
    }
}

/// :qall: every editor tab of the workspace closes, or none when one has
/// unsaved changes (force: they are dropped)
pub fn close_all(tab: &Tab, force: bool) -> Result<(), ExError> {
    let Some(app) = tab.app.get() else { return Err(Vec::new()) };
    if let Some(t) = unsaved(app).first().filter(|_| !force) {
        return Err([b"E162: No write since last change for buffer \"".as_slice(), &shown_name(t), b"\" (add ! to override)"].concat());
    }
    let open = app.editors.borrow().clone();
    for t in &open {
        if let Some(b) = tab_buffer(t).filter(|_| force) {
            b.set_modified(false);
        }
        defer_close(t);
    }
    Ok(())
}
