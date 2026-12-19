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
use crate::code::code_index::{code_index_find, code_index_project_files, code_index_project_root, CodeMatch, CodeQuery};
use crate::code::code_scan::{code_scan_doc_comment, code_scan_local_definition, code_scan_preferred};
use crate::code::code_symbol::{code_lang_detect, code_lang_family, code_lang_from_name, code_symbol_kind_name,
                               code_word_at};
use crate::code::code_tags::{code_tags_program, CodeTagsIndex};
use crate::code::jump_list::{JumpList, JumpLocation};
use crate::code::lsp_protocol::LspLocation;
use crate::core::app_types::{AppData, EditorTab};
use crate::core::vfs::vfs_file_get_contents;
use crate::gettext::tr_static;
use crate::glib as g;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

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
    cancellable: *mut gio::GCancellable,      // lookup in progress
    serial: c_uint,                           // of the latest lookup: older answers are dropped
    find_cancellable: *mut gio::GCancellable, // code_nav_find() in progress
    find_serial: c_uint,
    tags_lock: std::sync::Mutex<()>,          // guards tags (workers create indexes)
    tags: *mut gffi::GHashTable,              // project root -> CodeTagsIndex*
}

/// One lookup, from the request to the answer
struct Lookup {
    app: *mut AppData,
    nav: *mut CodeNav,
    serial: c_uint,
    tab: *mut EditorTab,  // origin tab (checked again on the answer)
    origin: *mut c_char,  // canonical path of the origin file
    name: *mut c_char,
    lang: c_int,
    declaration: Gboolean,
    at_cursor: bool,      // the name is the word under the cursor
    line: c_int,          // cursor: line and byte index of the word start
    column: c_int,
    text: *mut c_char,    // origin buffer
    texts: *mut gffi::GHashTable, // path -> text of modified open buffers, origin included
    message: CodeNavMessageFunc,
    found: CodeNavFoundFunc, // code_nav_find(): report instead of jumping
    found_data: *mut c_void,
    // Answer
    root: *mut c_char,
    matches: *mut gffi::GPtrArray,
    truncated: bool,
    local_found: bool,
    local_line: c_int,
    local_column: c_int,
    doc: *mut c_char, // code_nav_find(): documentation of the best match
}

unsafe extern "C" fn tags_index_free(p: *mut c_void) {
    drop(Box::from_raw(p.cast::<CodeTagsIndex>()));
}

unsafe fn nav_of(app: *mut AppData) -> *mut CodeNav {
    if (*app).code_nav.is_null() {
        let nav = Box::new(CodeNav {
            jumps: JumpList::new(CODE_NAV_HISTORY),
            cancellable: null_mut(),
            serial: 0,
            find_cancellable: null_mut(),
            find_serial: 0,
            tags_lock: std::sync::Mutex::new(()),
            tags: gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free),
                                              Some(tags_index_free)),
        });
        (*app).code_nav = Box::into_raw(nav).cast();
    }
    (*app).code_nav.cast()
}

unsafe extern "C" fn lookup_free(p: *mut c_void) {
    let lk = Box::from_raw(p as *mut Lookup);
    gffi::g_free(lk.origin.cast());
    gffi::g_free(lk.name.cast());
    gffi::g_free(lk.text.cast());
    if !lk.texts.is_null() {
        gffi::g_hash_table_destroy(lk.texts);
    }
    gffi::g_free(lk.root.cast());
    gffi::g_free(lk.doc.cast());
    if !lk.matches.is_null() {
        gffi::g_ptr_array_unref(lk.matches);
    }
}

unsafe fn say(message: CodeNavMessageFunc, tab: *mut EditorTab, text: *const c_char) {
    if let Some(m) = message {
        if !tab.is_null() {
            m(tab, text);
        }
    }
}

unsafe fn tab_alive(app: *mut AppData, tab: *mut EditorTab) -> bool {
    !tab.is_null() && !gffi::g_list_find((*app).editors, tab.cast()).is_null()
}

unsafe fn buffer_text(buffer: *mut gtk::GtkTextBuffer) -> *mut c_char {
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    let mut e: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds(buffer, &mut s, &mut e);
    gtk::gtk_text_buffer_get_text(buffer, &s, &e, TRUE)
}

unsafe fn tab_lang(tab: *mut EditorTab) -> c_int {
    if tab.is_null() || (*tab).buffer.is_null() || (*tab).mode == EDITOR_MODE_ORGMODE {
        return LANG_NONE;
    }
    let name = if (*tab).path.is_null() { (*tab).name } else { (*tab).path };
    let lang = code_lang_from_name(crate::glib::cstr(name).unwrap_or_default());
    if lang != LANG_NONE {
        return lang;
    }
    // Scripts without extension: the #! line
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_start_iter((*tab).buffer, &mut s);
    let mut e = s;
    gtk::gtk_text_iter_forward_to_line_end(&mut e);
    let first = gtk::gtk_text_iter_get_slice(&s, &e);
    let lang = code_lang_detect(crate::glib::cstr(name).unwrap_or_default(), crate::glib::cstr(first));
    gffi::g_free(first.cast());
    lang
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

/// Cursor of a tab: line and byte index
unsafe fn cursor_of(tab: *mut EditorTab) -> (c_int, c_int) {
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut it, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    (gtk::gtk_text_iter_get_line(&it), gtk::gtk_text_iter_get_line_index(&it))
}

/// Path shown in messages: relative to the project root when inside it
unsafe fn shown_path(path: *const c_char, root: *const c_char) -> *const c_char {
    let n = if root.is_null() { 0 } else { libc::strlen(root) };
    if n > 0 && libc::strncmp(path, root, n) == 0 && *path.add(n) == b'/' as c_char {
        return path.add(n + 1);
    }
    path
}

/// Jump from the tab's cursor to path:line:index, remembered in the
/// history; NULL when the file cannot be opened (too large, unreadable)
unsafe fn jump(app: *mut AppData, from: *mut EditorTab, path: *const c_char, line: c_int, index: c_int) -> *mut EditorTab {
    let nav = nav_of(app);
    // A tab without a buffer has no cursor to remember (the C read an
    // uninitialised iterator there)
    let origin = if !from.is_null() && !(*from).path.is_null() && !(*from).buffer.is_null() {
        gffi::g_canonicalize_filename((*from).path, null())
    } else {
        null_mut()
    };
    let (l, c) = if origin.is_null() { (0, 0) } else { cursor_of(from) };
    let dest = editor_open_at(app, path, line, index);
    if !dest.is_null() && !origin.is_null() {
        (*nav).jumps.push(g::cstr(origin).unwrap_or_default(), l, c);
    }
    gffi::g_free(origin.cast());
    dest
}

/// The ctags index of a project (created on first use), or NULL without
/// ctags. Called from workers.
unsafe fn tags_for(nav: *mut CodeNav, root: *const c_char) -> *mut CodeTagsIndex {
    let program = code_tags_program();
    if program.is_none() || root.is_null() {
        return null_mut();
    }
    let _guard = (*nav).tags_lock.lock().unwrap_or_else(|e| e.into_inner());
    let mut index = gffi::g_hash_table_lookup((*nav).tags, root.cast()) as *mut CodeTagsIndex;
    if index.is_null() {
        let sum = gffi::g_compute_checksum_for_string(gffi::G_CHECKSUM_SHA1, root, -1);
        let name = gffi::g_strdup_printf(c"%s.tags".as_ptr(), sum);
        let cache_dir = crate::glib::strdup(&crate::glib::path_bytes(&crate::core::app_paths::app_cache_path()));
        let cache = gffi::g_build_filename(cache_dir, c"tags".as_ptr(), name, null::<c_char>());
        gffi::g_free(cache_dir.cast());
        index = Box::into_raw(Box::new(CodeTagsIndex::new(program, crate::glib::cstr(cache))));
        gffi::g_hash_table_insert((*nav).tags, gffi::g_strdup(root).cast(), index.cast());
        gffi::g_free(cache.cast());
        gffi::g_free(name.cast());
        gffi::g_free(sum.cast());
    }
    index
}

const MESSAGE_KEY: &CStr = c"code-nav-message";

unsafe extern "C" fn on_preview_click(gesture: *mut gtk::GtkGestureClick, n_press: c_int, x: c_double, y: c_double,
                                      data: *mut c_void) {
    let app: *mut AppData = data.cast();
    let mods = gtk::gtk_event_controller_get_current_event_state(gesture.cast());
    if n_press != 1 || mods & gdk::GDK_CONTROL_MASK == 0 || mods & (gdk::GDK_SHIFT_MASK | gdk::GDK_ALT_MASK) != 0 {
        return;
    }
    // Only a source file shown as text (not rendered, not a summary)
    if preview_state_path(app).is_null() || preview_state_kind(app) != FILE_KIND_TEXT
       || code_lang_from_name(crate::glib::cstr(preview_state_path(app)).unwrap_or_default()) == LANG_NONE
    {
        return;
    }
    let view: *mut gtk::GtkTextView = (*app).text_view.cast();
    let (mut bx, mut by) = (0, 0);
    gtk::gtk_text_view_window_to_buffer_coords(view, gtk::GTK_TEXT_WINDOW_WIDGET, x as c_int, y as c_int, &mut bx, &mut by);
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    if gtk::gtk_text_view_get_iter_at_location(view, &mut it, bx, by) == FALSE {
        return;
    }
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let line = gtk::gtk_text_iter_get_line(&it);
    let index = gtk::gtk_text_iter_get_line_index(&it);
    let path = gffi::g_strdup(preview_state_path(app));
    let tab = editor_open_at(app, path, line, index);
    gffi::g_free(path.cast());
    let message = gobject::g_object_get_data(gesture.cast(), MESSAGE_KEY.as_ptr());
    let message = std::mem::transmute::<*mut c_void, CodeNavMessageFunc>(message);
    if !tab.is_null() {
        code_nav_goto_definition(app, tab, FALSE, message);
    }
}

type GestureHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);

/// Ctrl+Click in the read-only preview of a source file: open the file in
/// an editor tab at the place clicked, then go to the definition there
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_nav_attach_preview(app: *mut AppData, message: CodeNavMessageFunc) {
    if app.is_null() || (*app).text_view.is_null() {
        return;
    }
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gdk::GDK_BUTTON_PRIMARY as c_uint);
    gtk::gtk_event_controller_set_propagation_phase(click.cast(), gtk::GTK_PHASE_CAPTURE);
    gobject::g_object_set_data(click.cast(), MESSAGE_KEY.as_ptr(),
                               std::mem::transmute::<CodeNavMessageFunc, *mut c_void>(message));
    let handler = std::mem::transmute::<GestureHandler, unsafe extern "C" fn()>(on_preview_click);
    gobject::g_signal_connect_data(click.cast(), c"pressed".as_ptr(), Some(handler), app.cast(), None, 0);
    gtk::gtk_widget_add_controller((*app).text_view, click.cast());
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
    if app.is_null() || path.is_null() {
        return;
    }
    let canon = gffi::g_canonicalize_filename(path, null());
    (*nav_of(app)).jumps.push(g::cstr(canon).unwrap_or_default(), line, index);
    gffi::g_free(canon.cast());
}

unsafe extern "C" fn lookup_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                   cancellable: *mut gio::GCancellable) {
    let lk = &mut *(data as *mut Lookup);
    lk.root = code_index_project_root(lk.origin);
    let (mut files_truncated, mut find_truncated) = (FALSE, FALSE);
    let files = code_index_project_files(lk.root, code_lang_family(lk.lang), cancellable.cast(), &mut files_truncated);
    let q = CodeQuery { name: lk.name, lang: lk.lang, declaration: lk.declaration, origin_path: lk.origin,
                        texts: lk.texts.cast(),
                        tags: if code_scan_preferred(lk.lang) { null_mut() } else { tags_for(lk.nav, lk.root) } };
    lk.matches = code_index_find(&q, files, cancellable.cast(), &mut find_truncated).cast();
    lk.truncated = files_truncated != FALSE || find_truncated != FALSE;
    if lk.found.is_some() && (*lk.matches).len > 0 {
        // Documentation comment of the best match, from its buffer or file
        let best = &*(*(*lk.matches).pdata as *const CodeMatch);
        let mut text = gffi::g_hash_table_lookup(lk.texts, best.path.cast()) as *const c_char;
        let mut owned: *mut c_char = null_mut();
        let mut len: usize = 0;
        if !text.is_null() {
            len = libc::strlen(text);
        } else if vfs_file_get_contents(best.path, 64 * 1024 * 1024, &mut owned, &mut len, null_mut()) != FALSE {
            text = owned;
        }
        if !text.is_null() {
            let lang = code_lang_from_name(crate::glib::cstr(best.path).unwrap_or_default());
            let doc = code_scan_doc_comment(std::slice::from_raw_parts(text.cast(), len), if lang != LANG_NONE { lang } else { lk.lang },
                                            (*best.symbol).line);
            lk.doc = doc.map_or(null_mut(), |d| crate::glib::strdup(&d));
        }
        gffi::g_free(owned.cast());
    }
    if lk.at_cursor {
        let found = match (crate::glib::cstr(lk.text), crate::glib::cstr(lk.name)) {
            (Some(text), Some(name)) => code_scan_local_definition(text, lk.lang, name, lk.line, lk.column),
            _ => None,
        };
        lk.local_found = found.is_some();
        if let Some((l, c)) = found {
            lk.local_line = l;
            lk.local_column = c;
        }
    }
    gffi::g_ptr_array_unref(files.cast());
    gio::g_task_return_boolean(task, TRUE);
}

unsafe fn clear_object(p: &mut *mut gio::GCancellable) {
    if !p.is_null() {
        gobject::g_object_unref((*p).cast());
        *p = null_mut();
    }
}

unsafe extern "C" fn lookup_done(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let task: *mut gio::GTask = res.cast();
    let lk = &*(gio::g_task_get_task_data(task) as *const Lookup);
    let app = lk.app;
    let nav = &mut *nav_of(app);
    if let Some(found) = lk.found {
        if lk.serial != nav.find_serial || gio::g_task_had_error(task) != FALSE || !tab_alive(app, lk.tab) {
            return;
        }
        clear_object(&mut nav.find_cancellable);
        let best = if (*lk.matches).len > 0 { *(*lk.matches).pdata as *const CodeMatch } else { null() };
        found(app, lk.tab, best, lk.doc, lk.root, lk.found_data);
        return;
    }
    // A newer lookup replaced this one, or the tab is gone
    if lk.serial != nav.serial || gio::g_task_had_error(task) != FALSE || !tab_alive(app, lk.tab) {
        return;
    }
    clear_object(&mut nav.cancellable);

    // The symbol under the cursor itself is not a destination
    let mut target: *const CodeMatch = null();
    let mut count: c_uint = 0;
    let mut on_symbol = false;
    for i in 0..(*lk.matches).len as usize {
        let m = *(*lk.matches).pdata.add(i) as *const CodeMatch;
        if lk.at_cursor && libc::strcmp((*m).path, lk.origin) == 0 && (*(*m).symbol).line == lk.line
           && (*(*m).symbol).column == lk.column
        {
            on_symbol = true;
            continue;
        }
        if target.is_null() {
            target = m;
        }
        count += 1;
    }

    if !target.is_null() {
        let target = &*target;
        let sym = &*target.symbol;
        let dest = jump(app, lk.tab, target.path, sym.line, sym.column);
        let decl = sym.declaration;
        let path = shown_path(target.path, lk.root);
        let kind = code_symbol_kind_name(sym.kind).as_ptr();
        let line = sym.line + 1;
        let mut msg = if dest.is_null() {
            gffi::g_strdup_printf(if decl {
                                      tr_static("Declaration of %1$s is in %2$s:%3$d, which cannot be opened in an editor tab")
                                  } else {
                                      tr_static("Definition of %1$s is in %2$s:%3$d, which cannot be opened in an editor tab")
                                  },
                                  lk.name, path, line)
        } else if count > 1 {
            gffi::g_strdup_printf(if decl {
                                      tr_static("Declaration of %1$s (%2$s): %3$s:%4$d, 1 of %5$u")
                                  } else {
                                      tr_static("Definition of %1$s (%2$s): %3$s:%4$d, 1 of %5$u")
                                  },
                                  lk.name, kind, path, line, count)
        } else {
            gffi::g_strdup_printf(if decl {
                                      tr_static("Declaration of %1$s (%2$s): %3$s:%4$d")
                                  } else {
                                      tr_static("Definition of %1$s (%2$s): %3$s:%4$d")
                                  },
                                  lk.name, kind, path, line)
        };
        if !dest.is_null() && lk.truncated {
            // TRANSLATORS: appended to a "Definition of ..." message
            let full = gffi::g_strconcat(msg, tr_static(" (partial search)"), null::<c_char>());
            gffi::g_free(msg.cast());
            msg = full;
        }
        say(lk.message, if dest.is_null() { lk.tab } else { dest }, msg);
        gffi::g_free(msg.cast());
        return;
    }
    if on_symbol {
        let msg = gffi::g_strdup_printf(if lk.declaration != FALSE {
                                            tr_static("%s is defined here (no other declaration found)")
                                        } else {
                                            tr_static("%s is defined here (no other definition found)")
                                        },
                                        lk.name);
        say(lk.message, lk.tab, msg);
        gffi::g_free(msg.cast());
        return;
    }
    if lk.local_found {
        let dest = jump(app, lk.tab, lk.origin, lk.local_line, lk.local_column);
        let msg = gffi::g_strdup_printf(tr_static("No definition of %s found: first use in this scope"), lk.name);
        say(lk.message, if dest.is_null() { lk.tab } else { dest }, msg);
        gffi::g_free(msg.cast());
        return;
    }
    let msg = gffi::g_strdup_printf(if lk.truncated {
                                        tr_static("No definition found for %s (partial search: project too large)")
                                    } else {
                                        tr_static("No definition found for %s")
                                    },
                                    lk.name);
    say(lk.message, lk.tab, msg);
    gffi::g_free(msg.cast());
}

#[allow(clippy::too_many_arguments)]
unsafe fn run_lookup(app: *mut AppData, tab: *mut EditorTab, name: *const c_char, declaration: Gboolean, at_cursor: bool,
                     line: c_int, column: c_int, message: CodeNavMessageFunc, found: CodeNavFoundFunc,
                     found_data: *mut c_void) {
    let nav = nav_of(app);
    let cancellable = if found.is_some() { &mut (*nav).find_cancellable } else { &mut (*nav).cancellable };
    if !cancellable.is_null() {
        gio::g_cancellable_cancel(*cancellable);
        clear_object(cancellable);
    }
    *cancellable = gio::g_cancellable_new();
    let serial = if found.is_some() {
        (*nav).find_serial = (*nav).find_serial.wrapping_add(1);
        (*nav).find_serial
    } else {
        (*nav).serial = (*nav).serial.wrapping_add(1);
        (*nav).serial
    };
    let text = buffer_text((*tab).buffer);
    let origin = gffi::g_canonicalize_filename((*tab).path, null());
    // Unsaved buffers are searched as edited
    let texts = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free),
                                            Some(gffi::g_free));
    gffi::g_hash_table_insert(texts, gffi::g_strdup(origin).cast(), gffi::g_strdup(text).cast());
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if t == tab || (*t).path.is_null() || (*t).buffer.is_null() || gtk::gtk_text_buffer_get_modified((*t).buffer) == FALSE {
            continue;
        }
        gffi::g_hash_table_insert(texts, gffi::g_canonicalize_filename((*t).path, null()).cast(),
                                  buffer_text((*t).buffer).cast());
    }
    let lk = Box::into_raw(Box::new(Lookup {
        app,
        nav,
        serial,
        tab,
        origin,
        name: gffi::g_strdup(name),
        lang: tab_lang(tab),
        declaration,
        at_cursor,
        line,
        column,
        text,
        texts,
        message,
        found,
        found_data,
        root: null_mut(),
        matches: null_mut(),
        truncated: false,
        local_found: false,
        local_line: 0,
        local_column: 0,
        doc: null_mut(),
    }));
    let task = gio::g_task_new(null_mut(), *cancellable, Some(lookup_done), null_mut());
    gio::g_task_set_task_data(task, lk.cast(), Some(lookup_free));
    gio::g_task_run_in_thread(task, Some(lookup_thread));
    gobject::g_object_unref(task.cast());
}

unsafe fn start_lookup(app: *mut AppData, tab: *mut EditorTab, name: *const c_char, declaration: Gboolean, at_cursor: bool,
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
    let (line, col) = cursor_of(tab);
    run_lookup(app, tab, name, FALSE, false, line, col, None, func, data);
    TRUE
}

/// A definition asked to the language server (the index answers when it
/// cannot)
struct ServerLookup {
    serial: c_uint,
    name: *mut c_char,
    declaration: Gboolean,
    line: c_int, // the word under the cursor
    start: c_int,
    end: c_int,
    origin: *mut c_char,
    message: CodeNavMessageFunc,
}

impl Drop for ServerLookup {
    fn drop(&mut self) {
        // SAFETY: strings of g_strdup()
        unsafe {
            gffi::g_free(self.name.cast());
            gffi::g_free(self.origin.cast());
        }
    }
}

unsafe extern "C" fn on_server_definition(app: *mut AppData, tab: *mut EditorTab, locations: *mut gffi::GPtrArray,
                                          data: *mut c_void) {
    let sl = Box::from_raw(data as *mut ServerLookup);
    let nav = nav_of(app);
    if sl.serial != (*nav).serial {
        return;
    }
    // The word under the cursor is not a destination
    let mut target: *const LspLocation = null();
    let mut count: c_uint = 0;
    let n = if locations.is_null() { 0 } else { (*locations).len as usize };
    for i in 0..n {
        let loc = *(*locations).pdata.add(i) as *const LspLocation;
        let canon = gffi::g_canonicalize_filename((*loc).path, null());
        let here = libc::strcmp(canon, sl.origin) == 0 && (*loc).line == sl.line && (*loc).column >= sl.start
                   && (*loc).column <= sl.end;
        gffi::g_free(canon.cast());
        if here {
            continue;
        }
        if target.is_null() {
            target = loc;
        }
        count += 1;
    }
    if target.is_null() {
        // Nothing (or only here): the index looks for other candidates
        start_lookup(app, tab, sl.name, sl.declaration, true, sl.line, sl.start, sl.message);
        return;
    }
    let target = &*target;
    let root = code_index_project_root(sl.origin);
    let server = code_intel_server_label(app, tab);
    let dest = jump(app, tab, target.path, target.line, target.column);
    let decl = sl.declaration != FALSE;
    let path = shown_path(target.path, root);
    let by = if server.is_null() { tr_static("language server") } else { server as *const c_char };
    let msg = if dest.is_null() {
        gffi::g_strdup_printf(if decl {
                                  tr_static("Declaration of %1$s is in %2$s:%3$d, which cannot be opened in an editor tab")
                              } else {
                                  tr_static("Definition of %1$s is in %2$s:%3$d, which cannot be opened in an editor tab")
                              },
                              sl.name, path, target.line + 1)
    } else if count > 1 {
        // TRANSLATORS: the last %s is the language server, e.g. clangd
        gffi::g_strdup_printf(if decl {
                                  tr_static("Declaration of %1$s: %2$s:%3$d, 1 of %4$u (%5$s)")
                              } else {
                                  tr_static("Definition of %1$s: %2$s:%3$d, 1 of %4$u (%5$s)")
                              },
                              sl.name, path, target.line + 1, count, by)
    } else {
        // TRANSLATORS: the last %s is the language server, e.g. clangd
        gffi::g_strdup_printf(if decl {
                                  tr_static("Declaration of %1$s: %2$s:%3$d (%4$s)")
                              } else {
                                  tr_static("Definition of %1$s: %2$s:%3$d (%4$s)")
                              },
                              sl.name, path, target.line + 1, by)
    };
    say(sl.message, if dest.is_null() { tab } else { dest }, msg);
    gffi::g_free(msg.cast());
    gffi::g_free(server.cast());
    gffi::g_free(root.cast());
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
    let buffer = (*tab).buffer;
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut it, gtk::gtk_text_buffer_get_insert(buffer));
    let mut start = it;
    gtk::gtk_text_iter_set_line_offset(&mut start, 0);
    let mut end = start;
    if gtk::gtk_text_iter_ends_line(&end) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut end);
    }
    let text = gtk::gtk_text_iter_get_slice(&start, &end);
    let (mut ws, mut we) = (0, 0);
    if !code_word_at(crate::glib::cstr(text).unwrap_or_default(), gtk::gtk_text_iter_get_line_index(&it), tab_lang(tab)).map(|(s, e)| { ws = s; we = e; }).is_some() {
        gffi::g_free(text.cast());
        say(message, tab, tr_static("No identifier under the cursor"));
        return FALSE;
    }
    let name = gffi::g_strndup(text.add(ws as usize), (we - ws) as usize);
    let line = gtk::gtk_text_iter_get_line(&it);
    // The language server first, when one serves this file
    let nav = &mut *nav_of(app);
    if !nav.cancellable.is_null() {
        gio::g_cancellable_cancel(nav.cancellable);
        clear_object(&mut nav.cancellable);
    }
    nav.serial = nav.serial.wrapping_add(1);
    let sl = Box::into_raw(Box::new(ServerLookup { serial: nav.serial, name: gffi::g_strdup(name), declaration, line,
                                                   start: ws, end: we,
                                                   origin: gffi::g_canonicalize_filename((*tab).path, null()),
                                                   message }));
    if code_intel_definition(app, tab, line, ws, declaration, Some(on_server_definition), sl.cast()) == FALSE {
        drop(Box::from_raw(sl));
        start_lookup(app, tab, name, declaration, true, line, ws, message);
    }
    gffi::g_free(name.cast());
    gffi::g_free(text.cast());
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
    let clean = gffi::g_strchomp(gffi::g_strchug(gffi::g_strdup(if name.is_null() { c"".as_ptr() } else { name })));
    let mut ok = FALSE;
    if *clean == 0 {
        say(message, tab, tr_static("Argument required: the name to look up"));
    } else if code_nav_is_code(tab) == FALSE {
        say(message, tab, tr_static("No code navigation for this file type"));
    } else {
        let (line, col) = cursor_of(tab);
        start_lookup(app, tab, clean, declaration, false, line, col, message);
        ok = TRUE;
    }
    gffi::g_free(clean.cast());
    ok
}

unsafe fn walk_history(app: *mut AppData, tab: *mut EditorTab, back: bool, message: CodeNavMessageFunc) -> Gboolean {
    let nav = nav_of(app);
    let mut path: *mut c_char = null_mut();
    let (mut line, mut col) = (0, 0);
    if !tab.is_null() && !(*tab).path.is_null() && !(*tab).buffer.is_null() {
        path = gffi::g_canonicalize_filename((*tab).path, null());
        (line, col) = cursor_of(tab);
    }
    loop {
        let jumps = &mut (*nav).jumps;
        let loc: Option<JumpLocation> = if back { jumps.back(g::cstr(path), line, col) } else { jumps.forward() }.cloned();
        let Some(loc) = loc else {
            say(message, tab, if back { tr_static("No previous location") } else { tr_static("No next location") });
            gffi::g_free(path.cast());
            return FALSE;
        };
        let where_ = g::strdup(&loc.path);
        let where_line = loc.line;
        // Show the location; FALSE when its file cannot be opened
        if !editor_open_at(app, where_, loc.line, loc.column).is_null() {
            let dest = editor_find_tab(app, where_);
            let base = gffi::g_path_get_basename(where_);
            let msg = gffi::g_strdup_printf(if back { tr_static("Back to %1$s:%2$d") } else { tr_static("Forward to %1$s:%2$d") },
                                            base, where_line + 1);
            say(message, dest, msg);
            gffi::g_free(msg.cast());
            gffi::g_free(base.cast());
            gffi::g_free(where_.cast());
            gffi::g_free(path.cast());
            return TRUE;
        }
        // The file is gone: forget it and try the next location
        (*nav).jumps.forget_file(&loc.path);
        gffi::g_free(where_.cast());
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
