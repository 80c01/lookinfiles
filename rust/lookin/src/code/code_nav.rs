//! Code navigation in editor tabs (code/code_nav.rs, docs/code-nav.md):
//! go to the definition or declaration of the identifier under the cursor,
//! or of a name, and walk back / forward through the jumps across files.
//! The same functions serve the three editor modes; each maps its own keys
//! to them.
//!
//! Lookups use the built-in index (code_index) in a worker thread: a new
//! request replaces the previous one, and an answer for a tab closed or
//! changed meanwhile is dropped. Messages go through the caller's message
//! function (editor_mode_message()), to the tab of the result.

use crate::code::code_intel::{code_intel_definition, code_intel_server_label};
use crate::editor::editor::{editor_goto, editor_tab_of_path};
use crate::editor::editor_defs::{app_ref, app_tabs, tab_buffer, tab_path, tab_path_or_name, tab_ref};
use crate::preview::preview_state::{preview_state_kind, preview_state_path};
use crate::code::code_index::{code_index_find, code_index_project_files, code_index_project_root, CodeMatch, CodeQuery,
                              CodeTexts};
use crate::code::code_scan::{code_scan_doc_comment, code_scan_local_definition, code_scan_preferred};
use crate::code::code_symbol::{code_lang_detect, code_lang_family, code_lang_from_name, code_symbol_kind_name,
                               code_word_at};
use crate::code::code_tags::{code_tags_program, CodeTagsIndex};
use crate::code::jump_list::{JumpList, JumpLocation};
use crate::code::lsp_protocol::LspLocation;
use crate::core::app_types::{App, app_static, AppData, EditorTab};
use crate::core::vfs::vfs_file_contents;
use crate::gettext::tr;
use crate::glib as g;
use crate::glib::Arg;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::collections::HashMap;
use std::ffi::{c_int, c_uint, CStr, CString};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};

const CODE_NAV_HISTORY: c_uint = 100;
/// CODE_LANG_NONE
const LANG_NONE: c_int = 0;
use crate::core::app_types::EDITOR_MODE_ORGMODE;
use crate::core::file_types::FILE_KIND_TEXT;

/// CodeNavMessageFunc
pub type CodeNavMessageFunc = Option<fn(tab: *mut EditorTab, message: &CStr)>;
/// CodeNavFoundFunc: answer of code_nav_find(): the best symbol named so
/// (NULL when none), its documentation comment (or NULL) and the project
/// root
pub type CodeNavFoundFunc = Box<dyn FnOnce(*mut AppData, *mut EditorTab, Option<&CodeMatch>, Option<&CStr>, Option<&CStr>)>;

struct CodeNav {
    jumps: JumpList,
    cancellable: Option<gio::Cancellable>,      // lookup in progress
    serial: c_uint,                             // of the latest lookup: older answers are dropped
    find_cancellable: Option<gio::Cancellable>, // code_nav_find() in progress
    find_serial: c_uint,
    tags: TagsIndexes,                          // shared with the workers
}

/// The ctags indexes of the projects: root -> index
type TagsIndexes = Arc<Mutex<HashMap<Vec<u8>, Arc<CodeTagsIndex>>>>;

/// A lookup in the index: what the worker reads
struct Lookup {
    origin: Vec<u8>, // canonical path of the origin file
    name: Vec<u8>,
    lang: c_int,
    declaration: bool,
    at_cursor: bool, // the name is the word under the cursor
    line: c_int,     // cursor: line and byte index of the word start
    column: c_int,
    text: Vec<u8>,   // origin buffer
    texts: CodeTexts, // path -> text of modified open buffers, origin included
    want_doc: bool,  // code_nav_find(): the documentation of the best match
    tags: TagsIndexes,
}

/// What it finds
struct Answer {
    root: Option<CString>,
    matches: Vec<CodeMatch>,
    truncated: bool,
    local: Option<(c_int, c_int)>,
    doc: Option<CString>, // code_nav_find(): documentation of the best match
}

impl Default for CodeNav {
    fn default() -> Self {
        CodeNav {
            jumps: JumpList::new(CODE_NAV_HISTORY),
            cancellable: None,
            serial: 0,
            find_cancellable: None,
            find_serial: 0,
            tags: TagsIndexes::default(),
        }
    }
}

/// The navigation state of app (made on first use, kept as long as the
/// application), None for a NULL app. Never borrowed across a call out of
/// the module.
fn nav(app: *mut AppData) -> Option<Rc<RefCell<CodeNav>>> {
    if app.is_null() {
        return None;
    }
    Some(app_static(app).ext.get_or_init())
}

/// Say text to tab through message
fn say(message: CodeNavMessageFunc, tab: *mut EditorTab, text: &CStr) {
    if let Some(m) = message {
        if !tab.is_null() {
            m(tab, text);
        }
    }
}

/// Whether tab is still open
fn tab_alive(app: App, tab: *mut EditorTab) -> bool {
    !tab.is_null() && app_tabs(app).contains(&tab)
}

fn buffer_text(buffer: &gtk4::TextBuffer) -> Vec<u8> {
    let (s, e) = buffer.bounds();
    buffer.text(&s, &e, true).as_bytes().to_vec()
}

/// The language of a tab's text (CODE_LANG_NONE: not code)
fn tab_lang(tab: *mut EditorTab) -> c_int {
    let Some(buffer) = tab_buffer(tab).filter(|_| tab_ref(tab).is_some_and(|t| t.mode.get() != EDITOR_MODE_ORGMODE)) else {
        return LANG_NONE;
    };
    let name = tab_path_or_name(tab).unwrap_or_default();
    let lang = code_lang_from_name(&name);
    if lang != LANG_NONE {
        return lang;
    }
    // Scripts without extension: the #! line
    let s = buffer.start_iter();
    let mut e = s;
    e.forward_to_line_end();
    code_lang_detect(&name, Some(s.slice(&e).as_bytes()))
}

/// Backend used for the tab without a language server: "ctags" or
/// "built-in index"; None when the tab is not code
pub fn code_nav_backend_label(tab: *mut EditorTab) -> Option<Vec<u8>> {
    if !code_nav_is_code(tab) {
        return None;
    }
    Some(if code_tags_program().is_some() && !code_scan_preferred(tab_lang(tab)) {
        b"ctags".to_vec()
    } else {
        tr("built-in index").into_bytes()
    })
}

/// Whether the tab shows source code of a language the index knows
pub fn code_nav_is_code(tab: *mut EditorTab) -> bool {
    tab_path(tab).is_some() && tab_lang(tab) != LANG_NONE
}

/// Cursor of a buffer: line and byte index
fn cursor_of(buffer: &gtk4::TextBuffer) -> (c_int, c_int) {
    let it = buffer.iter_at_mark(&buffer.get_insert());
    (it.line(), it.line_index())
}

/// Path shown in messages: relative to the project root when inside it
fn shown_path<'a>(path: &'a CStr, root: Option<&CStr>) -> CString {
    let (p, r) = (path.to_bytes(), root.map_or(&[][..], CStr::to_bytes));
    let n = r.len();
    g::cstring(if n > 0 && p.starts_with(r) && p.get(n) == Some(&b'/') { &p[n + 1..] } else { p })
}

/// The canonical path of a tab's file
fn canonical(tab: *mut EditorTab) -> Vec<u8> {
    g::canonicalize_filename(&tab_path(tab).unwrap_or_default(), None)
}

/// Jump from the tab's cursor to path:line:index, remembered in the
/// history; NULL when the file cannot be opened (too large, unreadable)
fn jump(app: App, from: *mut EditorTab, path: &[u8], line: c_int, index: c_int) -> *mut EditorTab {
    // A tab without a buffer has no cursor to remember (the C read an
    // uninitialised iterator there)
    let origin = tab_buffer(from).filter(|_| tab_path(from).is_some()).map(|b| (canonical(from), cursor_of(&b)));
    let dest = editor_goto(app.as_raw(), path, line, index);
    if let Some((origin, (l, c))) = origin.filter(|_| !dest.is_null()) {
        if let Some(nav) = nav(app.as_raw()) {
            nav.borrow_mut().jumps.push(&origin, l, c);
        }
    }
    dest
}

/// A message of five arguments: the name, a word, the path, the line and
/// a count (printf() takes four)
fn printf5(format: &CStr, name: &CStr, word: &CStr, path: &CStr, line: c_int, count: c_uint) -> Vec<u8> {
    // SAFETY: the format takes three strings, an int and an unsigned int;
    // the result is ours
    unsafe {
        g::take(gtk4::glib::ffi::g_strdup_printf(format.as_ptr(), name.as_ptr(), word.as_ptr(), path.as_ptr(), line, count))
            .unwrap_or_default()
    }
}

/// The ctags index of a project (created on first use), or None without
/// ctags. Called from workers.
fn tags_for(tags: &TagsIndexes, root: Option<&[u8]>) -> Option<Arc<CodeTagsIndex>> {
    let program = code_tags_program()?;
    let root = root?;
    let mut indexes = tags.lock().unwrap_or_else(|e| e.into_inner());
    let index = indexes.entry(root.to_vec()).or_insert_with(|| {
        let sum = gtk4::glib::Checksum::new(gtk4::glib::ChecksumType::Sha1).and_then(|mut c| {
            c.update(root);
            c.string()
        });
        let name = format!("{}.tags", sum.as_deref().unwrap_or("(null)"));
        let cache_dir = g::path_bytes(&crate::core::app_paths::app_cache_path()).into_owned();
        let cache = g::build_filename(&g::build_filename(&cache_dir, b"tags"), name.as_bytes());
        Arc::new(CodeTagsIndex::new(Some(program), Some(&cache)))
    });
    Some(index.clone())
}

/// The text of a file: its open buffer, else read (over SFTP for a remote
/// file)
fn file_text<'a>(texts: &'a CodeTexts, path: &CStr) -> Option<std::borrow::Cow<'a, [u8]>> {
    if let Some(t) = texts.get(path.to_bytes()) {
        return Some(g::until_nul(t).into());
    }
    vfs_file_contents(path.to_bytes(), 64 * 1024 * 1024).ok().map(Into::into)
}

/// The worker of a lookup
fn lookup_thread(lk: Lookup, cancel: &gio::Cancellable) -> Answer {
    let root = code_index_project_root(&lk.origin);
    let (files, files_truncated) = code_index_project_files(root.as_deref(), code_lang_family(lk.lang), Some(cancel));
    let tags = if code_scan_preferred(lk.lang) { None } else { tags_for(&lk.tags, root.as_deref()) };
    let q = CodeQuery { name: &lk.name, lang: lk.lang, declaration: lk.declaration, origin_path: Some(&lk.origin),
                        texts: Some(&lk.texts), tags: tags.as_deref() };
    let (matches, find_truncated) = code_index_find(&q, Some(&files), Some(cancel));
    let mut doc = None;
    if lk.want_doc {
        if let Some(best) = matches.first() {
            // Documentation comment of the best match, from its buffer or file
            if let Some(text) = file_text(&lk.texts, &best.path) {
                let lang = code_lang_from_name(best.path.as_bytes());
                doc = code_scan_doc_comment(&text, if lang != LANG_NONE { lang } else { lk.lang }, best.symbol.line)
                    .map(|d| g::cstring(&d));
            }
        }
    }
    let local = if lk.at_cursor {
        code_scan_local_definition(g::until_nul(&lk.text), lk.lang, &lk.name, lk.line, lk.column)
    } else {
        None
    };
    Answer { root: root.map(|r| g::cstring(&r)), matches, truncated: files_truncated || find_truncated, local, doc }
}

/// Ctrl+Click in the preview: the file opened at the place, then its
/// definition
fn on_preview_click(app: App, view: &gtk4::TextView, gesture: &gtk4::GestureClick, n_press: c_int, x: f64,
                    y: f64, message: CodeNavMessageFunc) {
    let mods = gesture.current_event_state();
    if n_press != 1 || !mods.contains(gdk::ModifierType::CONTROL_MASK)
       || mods.intersects(gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::ALT_MASK)
    {
        return;
    }
    // Only a source file shown as text (not rendered, not a summary)
    // SAFETY: the application; its preview's path NULL or a C string, read
    // at once
    let (path, kind) = unsafe { (g::cstr(preview_state_path(app)).map(<[u8]>::to_vec), preview_state_kind(app)) };
    let Some(path) = path else { return };
    if kind != FILE_KIND_TEXT || code_lang_from_name(&path) == LANG_NONE {
        return;
    }
    let (bx, by) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as c_int, y as c_int);
    let Some(it) = view.iter_at_location(bx, by) else { return };
    gesture.set_state(gtk4::EventSequenceState::Claimed);
    let tab = editor_goto(app.as_raw(), &path, it.line(), it.line_index());
    if !tab.is_null() {
        code_nav_goto_definition(app.as_raw(), tab, false, message);
    }
}

/// Ctrl+Click in the read-only preview of a source file: open the file in
/// an editor tab at the place clicked, then go to the definition there
pub fn code_nav_attach_preview(app: *mut AppData, message: CodeNavMessageFunc) {
    if app.is_null() {
        return;
    }
    let Some(text_view) = app_ref(app).map(|a| a.text_view.ptr()).filter(|v| !v.is_null()) else { return };
    // SAFETY: the preview's text view, alive with the application
    let view: gtk4::TextView = unsafe { from_glib_none(text_view.cast::<gtk4::ffi::GtkTextView>()) };
    let click = gtk4::GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = view.downgrade();
    click.connect_pressed(move |gesture, n_press, x, y| {
        if let Some(view) = weak.upgrade() {
            on_preview_click(app_static(app), &view, gesture, n_press, x, y, message);
        }
    });
    view.add_controller(click);
}

/// Jump from the cursor of tab (remembered in the history) to path:line
/// (byte index); the tab of the destination, NULL when it cannot be opened
pub fn code_nav_jump(app: *mut AppData, from: *mut EditorTab, path: &[u8], line: c_int, index: c_int) -> *mut EditorTab {
    if app.is_null() {
        return null_mut();
    }
    jump(app_static(app), from, path, line, index)
}

/// Remember path:line (byte index) in the history, as the start of a jump
/// made elsewhere
pub fn code_nav_remember(app: *mut AppData, path: &[u8], line: c_int, index: c_int) {
    if let Some(nav) = nav(app) {
        nav.borrow_mut().jumps.push(&g::canonicalize_filename(path, None), line, index);
    }
}

/// What a lookup's answer goes to
struct Asker {
    app: *mut AppData,
    tab: *mut EditorTab, // origin tab (checked again on the answer)
    serial: c_uint,
    message: CodeNavMessageFunc,
    found: Option<CodeNavFoundFunc>, // code_nav_find(): report instead of jumping
}

/// The answer of a lookup: the jump to the best definition, or a message
fn lookup_done(k: &Asker, lk: &LookupInfo, a: &Answer) {
    let app = k.app;
    let root = a.root.as_deref();
    let name = &lk.name;
    // The symbol under the cursor itself is not a destination
    let mut target: Option<&CodeMatch> = None;
    let mut count: c_uint = 0;
    let mut on_symbol = false;
    for m in &a.matches {
        if lk.at_cursor && m.path.as_bytes() == &lk.origin[..] && m.symbol.line == lk.line && m.symbol.column == lk.column {
            on_symbol = true;
            continue;
        }
        if target.is_none() {
            target = Some(m);
        }
        count += 1;
    }

    if let Some(target) = target {
        let sym = &target.symbol;
        let dest = jump(app_static(app), k.tab, target.path.as_bytes(), sym.line, sym.column);
        let decl = sym.declaration;
        let path = shown_path(&target.path, root);
        let kind = code_symbol_kind_name(sym.kind);
        let line = sym.line + 1;
        let mut msg = if dest.is_null() {
            let format = if decl {
                tr("Declaration of %1$s is in %2$s:%3$d, which cannot be opened in an editor tab")
            } else {
                tr("Definition of %1$s is in %2$s:%3$d, which cannot be opened in an editor tab")
            };
            g::printf(&format, &[Arg::S(name.to_bytes()), Arg::S(path.to_bytes()), Arg::D(line)])
        } else if count > 1 {
            let format = if decl {
                tr("Declaration of %1$s (%2$s): %3$s:%4$d, 1 of %5$u")
            } else {
                tr("Definition of %1$s (%2$s): %3$s:%4$d, 1 of %5$u")
            };
            printf5(&format, name, kind, &path, line, count)
        } else {
            let format = if decl {
                tr("Declaration of %1$s (%2$s): %3$s:%4$d")
            } else {
                tr("Definition of %1$s (%2$s): %3$s:%4$d")
            };
            g::printf(&format, &[Arg::S(name.to_bytes()), Arg::S(kind.to_bytes()), Arg::S(path.to_bytes()), Arg::D(line)])
        };
        if !dest.is_null() && a.truncated {
            // TRANSLATORS: appended to a "Definition of ..." message
            msg.extend_from_slice(tr(" (partial search)").as_bytes());
        }
        say(k.message, if dest.is_null() { k.tab } else { dest }, &g::cstring(&msg));
        return;
    }
    let format = if on_symbol {
        if lk.declaration {
            tr("%s is defined here (no other declaration found)")
        } else {
            tr("%s is defined here (no other definition found)")
        }
    } else if let Some((l, c)) = a.local {
        let dest = jump(app_static(app), k.tab, &lk.origin, l, c);
        let msg = g::cstring(&g::printf(&tr("No definition of %s found: first use in this scope"), &[Arg::S(lk.name.as_bytes())]));
        say(k.message, if dest.is_null() { k.tab } else { dest }, &msg);
        return;
    } else if a.truncated {
        tr("No definition found for %s (partial search: project too large)")
    } else {
        tr("No definition found for %s")
    };
    let msg = g::cstring(&g::printf(&format, &[Arg::S(lk.name.as_bytes())]));
    say(k.message, k.tab, &msg);
}

/// What the answer needs of the request
struct LookupInfo {
    origin: Vec<u8>,
    name: CString,
    declaration: bool,
    at_cursor: bool,
    line: c_int,
    column: c_int,
}

#[allow(clippy::too_many_arguments)]
fn run_lookup(app: *mut AppData, tab: *mut EditorTab, name: &CStr, declaration: bool, at_cursor: bool, line: c_int,
              column: c_int, message: CodeNavMessageFunc, found: Option<CodeNavFoundFunc>) {
    let (Some(nav_cell), Some(buffer)) = (nav(app), tab_buffer(tab)) else { return };
    let (serial, cancel, tags) = {
        let mut nav = nav_cell.borrow_mut();
        let nav = &mut *nav;
        let slot = if found.is_some() { &mut nav.find_cancellable } else { &mut nav.cancellable };
        if let Some(c) = slot.take() {
            c.cancel();
        }
        let cancel = gio::Cancellable::new();
        *slot = Some(cancel.clone());
        let serial = if found.is_some() {
            nav.find_serial = nav.find_serial.wrapping_add(1);
            nav.find_serial
        } else {
            nav.serial = nav.serial.wrapping_add(1);
            nav.serial
        };
        (serial, cancel, nav.tags.clone())
    };
    let text = buffer_text(&buffer);
    let origin = canonical(tab);
    // Unsaved buffers are searched as edited
    let mut texts = CodeTexts::new();
    texts.insert(origin.clone(), g::until_nul(&text).to_vec());
    for t in app_tabs(app) {
        if t == tab || tab_path(t).is_none() {
            continue;
        }
        let Some(b) = tab_buffer(t) else { continue };
        if b.is_modified() {
            texts.insert(canonical(t), g::until_nul(&buffer_text(&b)).to_vec());
        }
    }
    let info = LookupInfo { origin: origin.clone(), name: name.to_owned(), declaration, at_cursor, line, column };
    let lk = Lookup { origin, name: name.to_bytes().to_vec(), lang: tab_lang(tab), declaration, at_cursor, line, column,
                      text, texts, want_doc: found.is_some(), tags };
    let mut k = Asker { app, tab, serial, message, found };
    gtk4::glib::MainContext::default().spawn_local(async move {
        let worker_cancel = cancel.clone();
        let answer = gio::spawn_blocking(move || lookup_thread(lk, &worker_cancel)).await;
        let Ok(answer) = answer else { return };
        let app = k.app;
        let Some(nav_cell) = nav(app) else { return };
        // A newer lookup replaced this one, or the tab is gone
        let current = {
            let nav = nav_cell.borrow();
            if k.found.is_some() { nav.find_serial } else { nav.serial }
        };
        if k.serial != current || cancel.is_cancelled() || !tab_alive(app_static(app), k.tab) {
            return;
        }
        if let Some(found) = k.found.take() {
            nav_cell.borrow_mut().find_cancellable = None;
            found(app, k.tab, answer.matches.first(), answer.doc.as_deref(), answer.root.as_deref());
            return;
        }
        nav_cell.borrow_mut().cancellable = None;
        lookup_done(&k, &info, &answer);
    });
}

#[allow(clippy::too_many_arguments)]
fn start_lookup(app: App, tab: *mut EditorTab, name: &CStr, declaration: bool, at_cursor: bool, line: c_int,
                column: c_int, message: CodeNavMessageFunc) {
    run_lookup(app.as_raw(), tab, name, declaration, at_cursor, line, column, message, None);
}

/// Look name up with the built-in index without jumping (help cards,
/// signature help); a newer code_nav_find() replaces this one. False when
/// the tab is not code.
pub fn code_nav_find(app: *mut AppData, tab: *mut EditorTab, name: &[u8], func: Option<CodeNavFoundFunc>) -> bool {
    let Some(buffer) = tab_buffer(tab) else { return false };
    if app.is_null() || func.is_none() || !code_nav_is_code(tab) {
        return false;
    }
    let (line, col) = cursor_of(&buffer);
    run_lookup(app, tab, &g::cstring(name), false, false, line, col, None, func);
    true
}

/// A definition asked to the language server (the index answers when it
/// cannot)
struct ServerLookup {
    serial: c_uint,
    name: CString,
    declaration: bool,
    line: c_int, // the word under the cursor
    start: c_int,
    end: c_int,
    origin: Vec<u8>,
    message: CodeNavMessageFunc,
}

/// The server's answer: the jump to its first location not under the
/// cursor, else the index looks
fn on_server_definition(app: App, tab: *mut EditorTab, locations: Option<&[LspLocation]>, sl: ServerLookup) {
    if nav(app.as_raw()).is_none_or(|n| n.borrow().serial != sl.serial) {
        return;
    }
    // The word under the cursor is not a destination
    let mut target: Option<&LspLocation> = None;
    let mut count: c_uint = 0;
    for loc in locations.unwrap_or_default() {
        let here = g::canonicalize_filename(loc.path.as_bytes(), None) == sl.origin && loc.line == sl.line
                   && loc.column >= sl.start && loc.column <= sl.end;
        if here {
            continue;
        }
        if target.is_none() {
            target = Some(loc);
        }
        count += 1;
    }
    let Some(target) = target else {
        // Nothing (or only here): the index looks for other candidates
        start_lookup(app, tab, &sl.name, sl.declaration, true, sl.line, sl.start, sl.message);
        return;
    };
    let root = code_index_project_root(&sl.origin).map(|r| g::cstring(&r));
    let by = code_intel_server_label(app.as_raw(), tab).map_or_else(|| tr("language server"), |s| g::cstring(s.as_bytes()));
    let dest = jump(app, tab, target.path.as_bytes(), target.line, target.column);
    let decl = sl.declaration;
    let path = shown_path(&target.path, root.as_deref());
    let name = &sl.name;
    let msg = if dest.is_null() {
        let format = if decl {
            tr("Declaration of %1$s is in %2$s:%3$d, which cannot be opened in an editor tab")
        } else {
            tr("Definition of %1$s is in %2$s:%3$d, which cannot be opened in an editor tab")
        };
        g::printf(&format, &[Arg::S(name.to_bytes()), Arg::S(path.to_bytes()), Arg::D(target.line + 1)])
    } else if count > 1 {
        // TRANSLATORS: the last %s is the language server, e.g. clangd
        let format = if decl {
            tr("Declaration of %1$s: %2$s:%3$d, 1 of %4$u (%5$s)")
        } else {
            tr("Definition of %1$s: %2$s:%3$d, 1 of %4$u (%5$s)")
        };
        printf5_by(&format, name, &path, target.line + 1, count, &by)
    } else {
        // TRANSLATORS: the last %s is the language server, e.g. clangd
        let format = if decl {
            tr("Declaration of %1$s: %2$s:%3$d (%4$s)")
        } else {
            tr("Definition of %1$s: %2$s:%3$d (%4$s)")
        };
        g::printf(&format, &[Arg::S(name.to_bytes()), Arg::S(path.to_bytes()), Arg::D(target.line + 1), Arg::S(by.to_bytes())])
    };
    say(sl.message, if dest.is_null() { tab } else { dest }, &g::cstring(&msg));
}

/// "... 1 of %4$u (%5$s)": the name, the path, the line, the count and the
/// server (printf() takes four arguments)
fn printf5_by(format: &CStr, name: &CStr, path: &CStr, line: c_int, count: c_uint, by: &CStr) -> Vec<u8> {
    // SAFETY: the format takes two strings, an int, an unsigned int and a
    // string; the result is ours
    unsafe {
        g::take(gtk4::glib::ffi::g_strdup_printf(format.as_ptr(), name.as_ptr(), path.as_ptr(), line, count, by.as_ptr()))
            .unwrap_or_default()
    }
}

/// Look up the definition (or declaration) of the identifier at the cursor
/// and jump to it. False (and a message) when the tab is not code or the
/// cursor is not on an identifier.
pub fn code_nav_goto_definition(app: *mut AppData, tab: *mut EditorTab, declaration: bool, message: CodeNavMessageFunc)
                                -> bool {
    let Some(buffer) = tab_buffer(tab).filter(|_| !app.is_null()) else { return false };
    if !code_nav_is_code(tab) {
        say(message, tab, &tr("No code navigation for this file type"));
        return false;
    }
    let it = buffer.iter_at_mark(&buffer.get_insert());
    let mut start = it;
    start.set_line_offset(0);
    let mut end = start;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    let text = start.slice(&end);
    let Some((ws, we)) = code_word_at(text.as_bytes(), it.line_index(), tab_lang(tab)) else {
        say(message, tab, &tr("No identifier under the cursor"));
        return false;
    };
    let name = g::cstring(&text.as_bytes()[ws as usize..we as usize]);
    let line = it.line();
    // The language server first, when one serves this file
    let Some(nav_cell) = nav(app) else { return false };
    let serial = {
        let mut nav = nav_cell.borrow_mut();
        if let Some(c) = nav.cancellable.take() {
            c.cancel();
        }
        nav.serial = nav.serial.wrapping_add(1);
        nav.serial
    };
    let sl = ServerLookup { serial, name: name.clone(), declaration, line, start: ws, end: we, origin: canonical(tab),
                            message };
    let answer = Box::new(move |a, t, locations: Option<&[LspLocation]>| on_server_definition(app_static(a), t, locations, sl));
    if !code_intel_definition(app, tab, line, ws, declaration, answer) {
        start_lookup(app_static(app), tab, &name, declaration, true, line, ws, message);
    }
    true
}

/// Same for a name typed by the user (Vim :tag)
pub fn code_nav_goto_symbol(app: *mut AppData, tab: *mut EditorTab, name: &[u8], declaration: bool,
                            message: CodeNavMessageFunc) -> bool {
    let Some(buffer) = tab_buffer(tab).filter(|_| !app.is_null()) else { return false };
    let clean = g::cstring(g::strip(name));
    if clean.is_empty() {
        say(message, tab, &tr("Argument required: the name to look up"));
        return false;
    }
    if !code_nav_is_code(tab) {
        say(message, tab, &tr("No code navigation for this file type"));
        return false;
    }
    let (line, col) = cursor_of(&buffer);
    start_lookup(app_static(app), tab, &clean, declaration, false, line, col, message);
    true
}

fn walk_history(app: App, tab: *mut EditorTab, back: bool, message: CodeNavMessageFunc) -> bool {
    let Some(nav_cell) = nav(app.as_raw()) else { return false };
    let mut path: Option<Vec<u8>> = None;
    let (mut line, mut col) = (0, 0);
    if let Some(buffer) = tab_buffer(tab).filter(|_| tab_path(tab).is_some()) {
        path = Some(canonical(tab));
        (line, col) = cursor_of(&buffer);
    }
    loop {
        let loc: Option<JumpLocation> = {
            let mut nav = nav_cell.borrow_mut();
            if back { nav.jumps.back(path.as_deref(), line, col) } else { nav.jumps.forward() }.cloned()
        };
        let Some(loc) = loc else {
            say(message, tab, &if back { tr("No previous location") } else { tr("No next location") });
            return false;
        };
        // Show the location; false when its file cannot be opened
        if !editor_goto(app.as_raw(), &loc.path, loc.line, loc.column).is_null() {
            let dest = editor_tab_of_path(app.as_raw(), &loc.path);
            let base = g::basename(&loc.path);
            let format = if back { tr("Back to %1$s:%2$d") } else { tr("Forward to %1$s:%2$d") };
            let msg = g::cstring(&g::printf(&format, &[Arg::S(base), Arg::D(loc.line + 1)]));
            say(message, dest, &msg);
            return true;
        }
        // The file is gone: forget it and try the next location
        nav_cell.borrow_mut().jumps.forget_file(&loc.path);
    }
}

/// Back to where the last jump started. tab: where the cursor is now
/// (NULL: none). False (and a message) at the end of the history.
pub fn code_nav_back(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) -> bool {
    if app.is_null() {
        return false;
    }
    walk_history(app_static(app), tab, true, message)
}

/// Forward again; false (and a message) at the end of the history
pub fn code_nav_forward(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) -> bool {
    if app.is_null() {
        return false;
    }
    walk_history(app_static(app), tab, false, message)
}
