//! Go to the implementations or the type definition of the identifier at
//! the cursor (code/code_goto.rs, docs/code-nav.md):
//! textDocument/implementation and textDocument/typeDefinition, language
//! servers only. One answer is jumped to (remembered in the history, like
//! a definition); several implementations are listed in the References
//! tab.

use crate::code::code_intel::{code_intel_byte_index, code_intel_provides, code_intel_request, code_intel_server_column,
                              code_intel_server_label, CODE_INTEL_START};
use crate::code::code_nav::{code_nav_is_code, code_nav_jump, CodeNavMessageFunc};
use crate::code::code_refs_find::code_refs_show_implementations;
use crate::formats::json_view::JsonValue;
use crate::code::code_index::code_index_project_root;
use crate::code::code_symbol::{code_lang_from_name, code_word_at};
use crate::code::lsp_protocol::lsp_params_position;
use crate::code::lsp_protocol::{lsp_parse_locations, LspLocation};
use crate::core::app_types::{AppData, EditorTab};
use crate::gettext::tr_static;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Gboolean = gffi::gboolean;
const FALSE: Gboolean = 0;
const TRUE: Gboolean = 1;

struct Goto {
    serial: c_uint,
    type_: bool,          // typeDefinition, else implementation
    name: *mut c_char,
    line: c_int,          // the word under the cursor (byte indexes)
    start: c_int,
    end: c_int,
    origin: *mut c_char,  // canonical path of the tab
    message: CodeNavMessageFunc,
}

thread_local! {
    static GOTO_SERIAL: Cell<c_uint> = const { Cell::new(0) };
}

unsafe extern "C" fn goto_free(p: *mut c_void) {
    let g = Box::from_raw(p as *mut Goto);
    gffi::g_free(g.name.cast());
    gffi::g_free(g.origin.cast());
}

unsafe fn say(g: &Goto, tab: *mut EditorTab, text: *const c_char) {
    if let Some(f) = g.message {
        f(tab, text);
    }
}

unsafe extern "C" fn goto_params(app: *mut AppData, _tab: *mut EditorTab, path: *const c_char, utf8: Gboolean,
                                 data: *mut c_void) -> *mut c_char {
    let g = &*(data as *const Goto);
    let column = code_intel_server_column(app, path, g.line, g.start, utf8);
    crate::glib::strdup(&lsp_params_position(crate::glib::cstr(path).unwrap_or_default(), g.line, column, -1))
}

/// path for messages: relative to the project root when inside it
unsafe fn shown_path(path: *const c_char, root: *const c_char) -> *const c_char {
    let n = if root.is_null() { 0 } else { libc::strlen(root) };
    if n > 0 && libc::strncmp(path, root, n) == 0 && *path.add(n) == b'/' as c_char {
        return path.add(n + 1);
    }
    path
}

unsafe extern "C" fn on_locations(app: *mut AppData, mut tab: *mut EditorTab, result: *const JsonValue, utf8: Gboolean,
                                  data: *mut c_void) {
    let g = &*(data as *const Goto);
    if g.serial != GOTO_SERIAL.with(Cell::get) {
        return;
    }
    let locs: *mut gffi::GPtrArray = if result.is_null() { null_mut() } else { lsp_parse_locations(result).cast() };
    if locs.is_null() {
        say(g, tab, tr_static("The language server did not answer"));
        return;
    }
    // Byte columns; the word under the cursor is not a destination
    for i in (0..(*locs).len).rev() {
        let loc = &mut *(*(*locs).pdata.add(i as usize) as *mut LspLocation);
        loc.column = code_intel_byte_index(app, loc.path, loc.line, loc.column, utf8);
        let canon = gffi::g_canonicalize_filename(loc.path, null());
        let here = libc::strcmp(canon, g.origin) == 0 && loc.line == g.line && loc.column >= g.start
                   && loc.column <= g.end;
        gffi::g_free(canon.cast());
        if here {
            gffi::g_ptr_array_remove_index(locs, i);
        }
    }
    let mut msg: *mut c_char = null_mut();
    if (*locs).len == 0 {
        msg = gffi::g_strdup_printf(if g.type_ {
                                        tr_static("No type definition found for %s")
                                    } else {
                                        tr_static("No implementation of %s found")
                                    },
                                    g.name);
    } else if (*locs).len > 1 && !g.type_ {
        code_refs_show_implementations(app, tab, g.message, g.name, locs);
    } else {
        let loc = &*(*(*locs).pdata as *const LspLocation);
        let dest = code_nav_jump(app, tab, loc.path, loc.line, loc.column);
        let root = code_index_project_root(g.origin);
        let server = code_intel_server_label(app, tab);
        let path = shown_path(loc.path, root);
        if dest.is_null() {
            msg = gffi::g_strdup_printf(tr_static("%1$s:%2$d cannot be opened in an editor tab"), path, loc.line + 1);
        } else {
            // TRANSLATORS: the last %s is the language server, e.g. clangd
            msg = gffi::g_strdup_printf(if g.type_ {
                                            tr_static("Type of %1$s: %2$s:%3$d (%4$s)")
                                        } else {
                                            tr_static("Implementation of %1$s: %2$s:%3$d (%4$s)")
                                        },
                                        g.name, path, loc.line + 1,
                                        if server.is_null() { tr_static("language server") } else { server });
            tab = dest;
        }
        gffi::g_free(server.cast());
        gffi::g_free(root.cast());
    }
    if !msg.is_null() {
        say(g, tab, msg);
    }
    gffi::g_free(msg.cast());
    gffi::g_ptr_array_unref(locs);
}

unsafe fn tell(message: CodeNavMessageFunc, tab: *mut EditorTab, text: *const c_char) {
    if let Some(f) = message {
        f(tab, text);
    }
}

/// The implementations (type_definition: the type's definition) of the
/// identifier at the cursor of tab. FALSE (and a message) when the tab is
/// not code; TRUE otherwise, with a message when there is no identifier or
/// no server to ask.
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and an editor tab.
pub unsafe extern "C" fn code_goto_implementation(app: *mut AppData, tab: *mut EditorTab, type_definition: Gboolean,
                                                  message: CodeNavMessageFunc) -> Gboolean {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() {
        return FALSE;
    }
    if code_nav_is_code(tab) == FALSE {
        tell(message, tab, tr_static("No code navigation for this file type"));
        return FALSE;
    }
    let buffer = (*tab).buffer;
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut it, gtk::gtk_text_buffer_get_insert(buffer));
    let mut s = it;
    gtk::gtk_text_iter_set_line_offset(&mut s, 0);
    let mut e = s;
    if gtk::gtk_text_iter_ends_line(&e) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut e);
    }
    let line = gtk::gtk_text_iter_get_slice(&s, &e);
    let lang = code_lang_from_name(crate::glib::cstr((*tab).path).unwrap_or_default());
    let found = code_word_at(crate::glib::cstr(line).unwrap_or_default(), gtk::gtk_text_iter_get_line_index(&it), lang);
    let Some((ws, we)) = found else {
        gffi::g_free(line.cast());
        tell(message, tab, tr_static("No identifier under the cursor"));
        return TRUE;
    };
    let type_ = type_definition != FALSE;
    let provider: &CStr = if type_ { c"typeDefinitionProvider" } else { c"implementationProvider" };
    if code_intel_provides(app, tab, CODE_INTEL_START, provider.as_ptr()) == FALSE {
        gffi::g_free(line.cast());
        tell(message, tab, if type_ {
                 tr_static("No language server gives type definitions for this file")
             } else {
                 tr_static("No language server gives implementations for this file")
             });
        return TRUE;
    }
    let serial = GOTO_SERIAL.with(|c| {
        c.set(c.get().wrapping_add(1));
        c.get()
    });
    let g = Box::into_raw(Box::new(Goto {
        serial,
        type_,
        name: gffi::g_strndup(line.add(ws as usize), (we - ws) as usize),
        line: gtk::gtk_text_iter_get_line(&it),
        start: ws,
        end: we,
        origin: gffi::g_canonicalize_filename((*tab).path, null()),
        message,
    }));
    gffi::g_free(line.cast());
    let method: &CStr = if type_ { c"textDocument/typeDefinition" } else { c"textDocument/implementation" };
    let id = code_intel_request(app, tab, CODE_INTEL_START, provider.as_ptr(), method.as_ptr(), Some(goto_params),
                                Some(on_locations), g.cast(), Some(goto_free));
    if id == 0 {
        tell(message, tab, tr_static("The language server did not answer"));
    }
    TRUE
}
