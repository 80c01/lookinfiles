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
use crate::editor::editor::{editor_find_tab, editor_open_at};
use crate::preview::preview_state::{preview_state_kind, preview_state_path};
use crate::code::code_index::{code_index_find, code_index_project_files, code_index_project_root, CodeMatch, CodeQuery,
                              CodeTexts};
use crate::code::code_scan::{code_scan_doc_comment, code_scan_local_definition, code_scan_preferred};
use crate::code::code_symbol::{code_lang_detect, code_lang_family, code_lang_from_name, code_symbol_kind_name,
                               code_word_at};
use crate::code::code_tags::{code_tags_program, CodeTagsIndex};
use crate::code::jump_list::{JumpList, JumpLocation};
use crate::code::lsp_protocol::LspLocation;
use crate::core::app_types::{AppData, EditorTab};
use crate::core::vfs::vfs_file_get_contents;
use crate::gettext::{tr, tr_static};
use crate::glib as g;
use crate::glib::Arg;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};

type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const CODE_NAV_HISTORY: c_uint = 100;
/// CODE_LANG_NONE
const LANG_NONE: c_int = 0;
use crate::core::app_types::EDITOR_MODE_ORGMODE;
use crate::core::file_types::FILE_KIND_TEXT;

/// CodeNavMessageFunc
pub type CodeNavMessageFunc = Option<unsafe extern "C" fn(tab: *mut EditorTab, message: *const c_char)>;
/// CodeNavFoundFunc: answer of code_nav_find(): the best symbol named so
/// (NULL when none), its documentation comment (or NULL) and the project
/// root
pub type CodeNavFoundFunc = Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, m: *const CodeMatch,
                                                        doc: *const c_char, root: *const c_char, data: *mut c_void)>;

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

/// The navigation state of app, made on first use
///
/// # Safety
/// `app` is the application's data.
unsafe fn nav_of<'a>(app: *mut AppData) -> &'a mut CodeNav {
    if (*app).code_nav.is_null() {
        let nav = Box::new(CodeNav {
            jumps: JumpList::new(CODE_NAV_HISTORY),
            cancellable: None,
            serial: 0,
            find_cancellable: None,
            find_serial: 0,
            tags: TagsIndexes::default(),
        });
        (*app).code_nav = Box::into_raw(nav).cast();
    }
    &mut *(*app).code_nav.cast::<CodeNav>()
}

/// Say text to tab through message
///
/// # Safety
/// `tab` is NULL or a tab, as message wants it.
unsafe fn say(message: CodeNavMessageFunc, tab: *mut EditorTab, text: *const c_char) {
    if let Some(m) = message {
        if !tab.is_null() {
            m(tab, text);
        }
    }
}

/// Whether tab is still open
///
/// # Safety
/// `app` is the application's data.
unsafe fn tab_alive(app: *mut AppData, tab: *mut EditorTab) -> bool {
    !tab.is_null() && !gffi::g_list_find((*app).editors, tab.cast()).is_null()
}

/// The buffer of a tab
///
/// # Safety
/// `tab` is a tab with a buffer.
unsafe fn tab_buffer(tab: *mut EditorTab) -> gtk4::TextBuffer {
    from_glib_none((*tab).buffer)
}

fn buffer_text(buffer: &gtk4::TextBuffer) -> Vec<u8> {
    let (s, e) = buffer.bounds();
    buffer.text(&s, &e, true).as_bytes().to_vec()
}

/// The language of a tab's text (CODE_LANG_NONE: not code)
///
/// # Safety
/// `tab` is NULL or an editor tab.
unsafe fn tab_lang(tab: *mut EditorTab) -> c_int {
    if tab.is_null() || (*tab).buffer.is_null() || (*tab).mode == EDITOR_MODE_ORGMODE {
        return LANG_NONE;
    }
    let name = g::cstr(if (*tab).path.is_null() { (*tab).name } else { (*tab).path }).unwrap_or_default();
    let lang = code_lang_from_name(name);
    if lang != LANG_NONE {
        return lang;
    }
    // Scripts without extension: the #! line
    let buffer = tab_buffer(tab);
    let s = buffer.start_iter();
    let mut e = s;
    e.forward_to_line_end();
    code_lang_detect(name, Some(s.slice(&e).as_bytes()))
}

/// Backend used for the tab without a language server: "ctags" or
/// "built-in index"; NULL when the tab is not code
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_nav_backend_label(tab: *mut EditorTab) -> *const c_char {
    if code_nav_is_code(tab) == FALSE {
        return null();
    }
    if code_tags_program().is_some() && !code_scan_preferred(tab_lang(tab)) {
        c"ctags".as_ptr()
    } else {
        tr_static("built-in index")
    }
}

/// TRUE when the tab shows source code of a language the index knows
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_nav_is_code(tab: *mut EditorTab) -> Gboolean {
    (!tab.is_null() && !(*tab).path.is_null() && tab_lang(tab) != LANG_NONE) as Gboolean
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
///
/// # Safety
/// `tab` is a tab with a path.
unsafe fn canonical(tab: *mut EditorTab) -> Vec<u8> {
    g::canonicalize_filename(g::cstr((*tab).path).unwrap_or_default(), None)
}

/// Jump from the tab's cursor to path:line:index, remembered in the
/// history; NULL when the file cannot be opened (too large, unreadable)
///
/// # Safety
/// `app` is the application's data; `from` NULL or a tab.
unsafe fn jump(app: *mut AppData, from: *mut EditorTab, path: *const c_char, line: c_int, index: c_int) -> *mut EditorTab {
    // A tab without a buffer has no cursor to remember (the C read an
    // uninitialised iterator there)
    let origin = (!from.is_null() && !(*from).path.is_null() && !(*from).buffer.is_null())
        .then(|| (canonical(from), cursor_of(&tab_buffer(from))));
    let dest = editor_open_at(app, path, line, index);
    if let Some((origin, (l, c))) = origin.filter(|_| !dest.is_null()) {
        nav_of(app).jumps.push(&origin, l, c);
    }
    dest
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
    let (mut owned, mut len): (*mut c_char, usize) = (null_mut(), 0);
    // SAFETY: a C string; the contents taken back below (len bytes)
    unsafe {
        if vfs_file_get_contents(path.as_ptr(), 64 * 1024 * 1024, &mut owned, &mut len, null_mut()) == FALSE || owned.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(owned.cast::<u8>(), len).to_vec();
        gffi::g_free(owned.cast());
        Some(bytes.into())
    }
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
///
/// # Safety
/// `app` is the application's data.
unsafe fn on_preview_click(app: *mut AppData, gesture: &gtk4::GestureClick, n_press: c_int, x: f64, y: f64,
                           message: CodeNavMessageFunc) {
    let mods = gesture.current_event_state();
    if n_press != 1 || !mods.contains(gdk::ModifierType::CONTROL_MASK)
       || mods.intersects(gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::ALT_MASK)
    {
        return;
    }
    // Only a source file shown as text (not rendered, not a summary)
    let Some(path) = g::cstr(preview_state_path(app)).map(g::cstring) else { return };
    if preview_state_kind(app) != FILE_KIND_TEXT || code_lang_from_name(path.as_bytes()) == LANG_NONE {
        return;
    }
    let view: gtk4::TextView = from_glib_none((*app).text_view.cast::<gtk4::ffi::GtkTextView>());
    let (bx, by) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as c_int, y as c_int);
    let Some(it) = view.iter_at_location(bx, by) else { return };
    gesture.set_state(gtk4::EventSequenceState::Claimed);
    let tab = editor_open_at(app, path.as_ptr(), it.line(), it.line_index());
    if !tab.is_null() {
        code_nav_goto_definition(app, tab, FALSE, message);
    }
}

/// Ctrl+Click in the read-only preview of a source file: open the file in
/// an editor tab at the place clicked, then go to the definition there
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_nav_attach_preview(app: *mut AppData, message: CodeNavMessageFunc) {
    if app.is_null() || (*app).text_view.is_null() {
        return;
    }
    let click = gtk4::GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    // SAFETY: the application outlives its preview
    click.connect_pressed(move |gesture, n_press, x, y| unsafe { on_preview_click(app, gesture, n_press, x, y, message) });
    let view: gtk4::Widget = from_glib_none((*app).text_view);
    view.add_controller(click);
}

/// Jump from the cursor of tab (remembered in the history) to path:line
/// (byte index); the tab of the destination, NULL when it cannot be opened
///
/// # Safety
/// `app` is NULL or the application's data; `from` NULL or a tab; `path`
/// NULL or a C string.
pub unsafe extern "C" fn code_nav_jump(app: *mut AppData, from: *mut EditorTab, path: *const c_char, line: c_int,
                                       index: c_int) -> *mut EditorTab {
    if app.is_null() || path.is_null() {
        return null_mut();
    }
    jump(app, from, path, line, index)
}

/// Remember path:line (byte index) in the history, as the start of a jump
/// made elsewhere
///
/// # Safety
/// `app` is NULL or the application's data; `path` NULL or a C string.
pub unsafe extern "C" fn code_nav_remember(app: *mut AppData, path: *const c_char, line: c_int, index: c_int) {
    let Some(path) = g::cstr(path).filter(|_| !app.is_null()) else { return };
    nav_of(app).jumps.push(&g::canonicalize_filename(path, None), line, index);
}

/// What a lookup's answer goes to
#[derive(Clone, Copy)]
struct Asker {
    app: *mut AppData,
    tab: *mut EditorTab, // origin tab (checked again on the answer)
    serial: c_uint,
    message: CodeNavMessageFunc,
    found: CodeNavFoundFunc, // code_nav_find(): report instead of jumping
    found_data: *mut c_void,
}

/// The answer of a lookup: the jump to the best definition, or a message
///
/// # Safety
/// The asker's application; its tab open.
unsafe fn lookup_done(k: Asker, lk: &LookupInfo, a: &Answer) {
    let app = k.app;
    let root = a.root.as_deref();
    let name = lk.name.as_ptr();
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
        let dest = jump(app, k.tab, target.path.as_ptr(), sym.line, sym.column);
        let decl = sym.declaration;
        let path = shown_path(&target.path, root);
        let path = path.as_ptr();
        let kind = code_symbol_kind_name(sym.kind).as_ptr();
        let line = sym.line + 1;
        let mut msg = if dest.is_null() {
            gffi::g_strdup_printf(if decl {
                                      tr_static("Declaration of %1$s is in %2$s:%3$d, which cannot be opened in an editor tab")
                                  } else {
                                      tr_static("Definition of %1$s is in %2$s:%3$d, which cannot be opened in an editor tab")
                                  },
                                  name, path, line)
        } else if count > 1 {
            gffi::g_strdup_printf(if decl {
                                      tr_static("Declaration of %1$s (%2$s): %3$s:%4$d, 1 of %5$u")
                                  } else {
                                      tr_static("Definition of %1$s (%2$s): %3$s:%4$d, 1 of %5$u")
                                  },
                                  name, kind, path, line, count)
        } else {
            gffi::g_strdup_printf(if decl {
                                      tr_static("Declaration of %1$s (%2$s): %3$s:%4$d")
                                  } else {
                                      tr_static("Definition of %1$s (%2$s): %3$s:%4$d")
                                  },
                                  name, kind, path, line)
        };
        if !dest.is_null() && a.truncated {
            // TRANSLATORS: appended to a "Definition of ..." message
            let full = gffi::g_strconcat(msg, tr_static(" (partial search)"), null::<c_char>());
            gffi::g_free(msg.cast());
            msg = full;
        }
        say(k.message, if dest.is_null() { k.tab } else { dest }, msg);
        gffi::g_free(msg.cast());
        return;
    }
    let format = if on_symbol {
        if lk.declaration {
            "%s is defined here (no other declaration found)"
        } else {
            "%s is defined here (no other definition found)"
        }
    } else if let Some((l, c)) = a.local {
        let origin = g::cstring(&lk.origin);
        let dest = jump(app, k.tab, origin.as_ptr(), l, c);
        let msg = g::cstring(&g::printf(&tr("No definition of %s found: first use in this scope"), &[Arg::S(lk.name.as_bytes())]));
        say(k.message, if dest.is_null() { k.tab } else { dest }, msg.as_ptr());
        return;
    } else if a.truncated {
        "No definition found for %s (partial search: project too large)"
    } else {
        "No definition found for %s"
    };
    let msg = g::cstring(&g::printf(&tr(format), &[Arg::S(lk.name.as_bytes())]));
    say(k.message, k.tab, msg.as_ptr());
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
unsafe fn run_lookup(app: *mut AppData, tab: *mut EditorTab, name: &CStr, declaration: Gboolean, at_cursor: bool,
                     line: c_int, column: c_int, message: CodeNavMessageFunc, found: CodeNavFoundFunc,
                     found_data: *mut c_void) {
    let nav = nav_of(app);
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
    let buffer = tab_buffer(tab);
    let text = buffer_text(&buffer);
    let origin = canonical(tab);
    // Unsaved buffers are searched as edited
    let mut texts = CodeTexts::new();
    texts.insert(origin.clone(), g::until_nul(&text).to_vec());
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if t == tab || (*t).path.is_null() || (*t).buffer.is_null() {
            continue;
        }
        let b = tab_buffer(t);
        if b.is_modified() {
            texts.insert(canonical(t), g::until_nul(&buffer_text(&b)).to_vec());
        }
    }
    let info = LookupInfo { origin: origin.clone(), name: name.to_owned(), declaration: declaration != FALSE, at_cursor,
                            line, column };
    let lk = Lookup { origin, name: name.to_bytes().to_vec(), lang: tab_lang(tab), declaration: declaration != FALSE,
                      at_cursor, line, column, text, texts, want_doc: found.is_some(), tags: nav.tags.clone() };
    let k = Asker { app, tab, serial, message, found, found_data };
    gtk4::glib::MainContext::default().spawn_local(async move {
        let worker_cancel = cancel.clone();
        let answer = gio::spawn_blocking(move || lookup_thread(lk, &worker_cancel)).await;
        let Ok(answer) = answer else { return };
        // SAFETY: the application outlives its main loop; the tab is
        // checked before it is used
        unsafe {
            let app = k.app;
            let nav = nav_of(app);
            // A newer lookup replaced this one, or the tab is gone
            let current = if k.found.is_some() { nav.find_serial } else { nav.serial };
            if k.serial != current || cancel.is_cancelled() || !tab_alive(app, k.tab) {
                return;
            }
            if let Some(found) = k.found {
                nav.find_cancellable = None;
                let best = answer.matches.first().map_or(null(), |m| m as *const CodeMatch);
                found(app, k.tab, best, answer.doc.as_ref().map_or(null(), |d| d.as_ptr()),
                      answer.root.as_ref().map_or(null(), |r| r.as_ptr()), k.found_data);
                return;
            }
            nav.cancellable = None;
            lookup_done(k, &info, &answer);
        }
    });
}

unsafe fn start_lookup(app: *mut AppData, tab: *mut EditorTab, name: &CStr, declaration: Gboolean, at_cursor: bool,
                       line: c_int, column: c_int, message: CodeNavMessageFunc) {
    run_lookup(app, tab, name, declaration, at_cursor, line, column, message, None, null_mut());
}

/// Look name up with the built-in index without jumping (help cards,
/// signature help); a newer code_nav_find() replaces this one. FALSE when
/// the tab is not code.
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and a tab; `name`
/// NULL or a C string.
pub unsafe extern "C" fn code_nav_find(app: *mut AppData, tab: *mut EditorTab, name: *const c_char,
                                       func: CodeNavFoundFunc, data: *mut c_void) -> Gboolean {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() || name.is_null() || func.is_none()
       || code_nav_is_code(tab) == FALSE
    {
        return FALSE;
    }
    let (line, col) = cursor_of(&tab_buffer(tab));
    run_lookup(app, tab, CStr::from_ptr(name), FALSE, false, line, col, None, func, data);
    TRUE
}

/// A definition asked to the language server (the index answers when it
/// cannot)
struct ServerLookup {
    serial: c_uint,
    name: CString,
    declaration: Gboolean,
    line: c_int, // the word under the cursor
    start: c_int,
    end: c_int,
    origin: Vec<u8>,
    message: CodeNavMessageFunc,
}

/// The server's answer: the jump to its first location not under the
/// cursor, else the index looks
///
/// # Safety
/// The answering application and tab.
unsafe fn on_server_definition(app: *mut AppData, tab: *mut EditorTab, locations: Option<&[LspLocation]>, sl: ServerLookup) {
    if sl.serial != nav_of(app).serial {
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
    let server = g::take(code_intel_server_label(app, tab)).map(|s| g::cstring(&s));
    let dest = jump(app, tab, target.path.as_ptr(), target.line, target.column);
    let decl = sl.declaration != FALSE;
    let path = shown_path(&target.path, root.as_deref());
    let path = path.as_ptr();
    let name = sl.name.as_ptr();
    let by = server.as_ref().map_or(tr_static("language server"), |s| s.as_ptr());
    let msg = if dest.is_null() {
        gffi::g_strdup_printf(if decl {
                                  tr_static("Declaration of %1$s is in %2$s:%3$d, which cannot be opened in an editor tab")
                              } else {
                                  tr_static("Definition of %1$s is in %2$s:%3$d, which cannot be opened in an editor tab")
                              },
                              name, path, target.line + 1)
    } else if count > 1 {
        // TRANSLATORS: the last %s is the language server, e.g. clangd
        gffi::g_strdup_printf(if decl {
                                  tr_static("Declaration of %1$s: %2$s:%3$d, 1 of %4$u (%5$s)")
                              } else {
                                  tr_static("Definition of %1$s: %2$s:%3$d, 1 of %4$u (%5$s)")
                              },
                              name, path, target.line + 1, count, by)
    } else {
        // TRANSLATORS: the last %s is the language server, e.g. clangd
        gffi::g_strdup_printf(if decl {
                                  tr_static("Declaration of %1$s: %2$s:%3$d (%4$s)")
                              } else {
                                  tr_static("Definition of %1$s: %2$s:%3$d (%4$s)")
                              },
                              name, path, target.line + 1, by)
    };
    say(sl.message, if dest.is_null() { tab } else { dest }, msg);
    gffi::g_free(msg.cast());
}

/// Look up the definition (or declaration) of the identifier at the cursor
/// and jump to it. FALSE (and a message) when the tab is not code or the
/// cursor is not on an identifier.
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and a tab.
pub unsafe extern "C" fn code_nav_goto_definition(app: *mut AppData, tab: *mut EditorTab, declaration: Gboolean,
                                                  message: CodeNavMessageFunc) -> Gboolean {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() {
        return FALSE;
    }
    if code_nav_is_code(tab) == FALSE {
        say(message, tab, tr_static("No code navigation for this file type"));
        return FALSE;
    }
    let buffer = tab_buffer(tab);
    let it = buffer.iter_at_mark(&buffer.get_insert());
    let mut start = it;
    start.set_line_offset(0);
    let mut end = start;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    let text = start.slice(&end);
    let Some((ws, we)) = code_word_at(text.as_bytes(), it.line_index(), tab_lang(tab)) else {
        say(message, tab, tr_static("No identifier under the cursor"));
        return FALSE;
    };
    let name = g::cstring(&text.as_bytes()[ws as usize..we as usize]);
    let line = it.line();
    // The language server first, when one serves this file
    let nav = nav_of(app);
    if let Some(c) = nav.cancellable.take() {
        c.cancel();
    }
    nav.serial = nav.serial.wrapping_add(1);
    let sl = ServerLookup { serial: nav.serial, name: name.clone(), declaration, line, start: ws, end: we,
                            origin: canonical(tab), message };
    // SAFETY: code_intel answers for an open tab of the application
    let answer = Box::new(move |a, t, locations: Option<&[LspLocation]>| unsafe { on_server_definition(a, t, locations, sl) });
    if code_intel_definition(app, tab, line, ws, declaration, answer) == FALSE {
        start_lookup(app, tab, &name, declaration, true, line, ws, message);
    }
    TRUE
}

/// Same for a name typed by the user (Vim :tag)
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and a tab; `name`
/// NULL or a C string.
pub unsafe extern "C" fn code_nav_goto_symbol(app: *mut AppData, tab: *mut EditorTab, name: *const c_char,
                                              declaration: Gboolean, message: CodeNavMessageFunc) -> Gboolean {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() {
        return FALSE;
    }
    let clean = g::cstring(g::strip(g::cstr(name).unwrap_or_default()));
    if clean.is_empty() {
        say(message, tab, tr_static("Argument required: the name to look up"));
        return FALSE;
    }
    if code_nav_is_code(tab) == FALSE {
        say(message, tab, tr_static("No code navigation for this file type"));
        return FALSE;
    }
    let (line, col) = cursor_of(&tab_buffer(tab));
    start_lookup(app, tab, &clean, declaration, false, line, col, message);
    TRUE
}

unsafe fn walk_history(app: *mut AppData, tab: *mut EditorTab, back: bool, message: CodeNavMessageFunc) -> Gboolean {
    let mut path: Option<Vec<u8>> = None;
    let (mut line, mut col) = (0, 0);
    if !tab.is_null() && !(*tab).path.is_null() && !(*tab).buffer.is_null() {
        path = Some(canonical(tab));
        (line, col) = cursor_of(&tab_buffer(tab));
    }
    loop {
        let jumps = &mut nav_of(app).jumps;
        let loc: Option<JumpLocation> = if back { jumps.back(path.as_deref(), line, col) } else { jumps.forward() }.cloned();
        let Some(loc) = loc else {
            say(message, tab, if back { tr_static("No previous location") } else { tr_static("No next location") });
            return FALSE;
        };
        let where_ = g::cstring(&loc.path);
        // Show the location; FALSE when its file cannot be opened
        if !editor_open_at(app, where_.as_ptr(), loc.line, loc.column).is_null() {
            let dest = editor_find_tab(app, where_.as_ptr());
            let base = g::basename(&loc.path);
            let format = tr(if back { "Back to %1$s:%2$d" } else { "Forward to %1$s:%2$d" });
            let msg = g::cstring(&g::printf(&format, &[Arg::S(base), Arg::D(loc.line + 1)]));
            say(message, dest, msg.as_ptr());
            return TRUE;
        }
        // The file is gone: forget it and try the next location
        nav_of(app).jumps.forget_file(&loc.path);
    }
}

/// Back to where the last jump started. tab: where the cursor is now
/// (NULL: none). FALSE (and a message) at the end of the history.
///
/// # Safety
/// `app` is NULL or the application's data; `tab` NULL or a tab.
pub unsafe extern "C" fn code_nav_back(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) -> Gboolean {
    if app.is_null() {
        return FALSE;
    }
    walk_history(app, tab, true, message)
}

/// Forward again; FALSE (and a message) at the end of the history
///
/// # Safety
/// `app` is NULL or the application's data; `tab` NULL or a tab.
pub unsafe extern "C" fn code_nav_forward(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc)
                                          -> Gboolean {
    if app.is_null() {
        return FALSE;
    }
    walk_history(app, tab, false, message)
}
