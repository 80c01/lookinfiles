//! Go to the implementations or the type definition of the identifier at
//! the cursor (code/code_goto.rs, docs/code-nav.md):
//! textDocument/implementation and textDocument/typeDefinition, language
//! servers only. One answer is jumped to (remembered in the history, like
//! a definition); several implementations are listed in the References
//! tab.

use crate::code::code_index::code_index_project_root;
use crate::code::code_intel::{code_intel_byte_index, code_intel_provides, code_intel_request_with, code_intel_server_column,
                              code_intel_server_label, CODE_INTEL_START};
use crate::code::code_nav::{code_nav_is_code, code_nav_jump, CodeNavMessageFunc};
use crate::code::code_refs_find::code_refs_show_implementations;
use crate::code::code_symbol::{code_lang_from_name, code_word_at};
use crate::code::lsp_protocol::{lsp_params_position, lsp_parse_locations, LspLocation};
use crate::core::app_types::{AppData, EditorTab};
use crate::formats::json_view::JsonValue;
use crate::gettext::{tr, tr_static};
use crate::glib::{cstring, printf, Arg};
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use gtk4::glib;
use std::cell::Cell;
use std::ffi::{c_int, c_uint, CStr, CString};

type Gboolean = glib::ffi::gboolean;
const FALSE: Gboolean = 0;
const TRUE: Gboolean = 1;

struct Goto {
    serial: c_uint,
    type_: bool, // typeDefinition, else implementation
    name: CString,
    line: c_int, // the word under the cursor (byte indexes)
    start: c_int,
    end: c_int,
    origin: Vec<u8>, // canonical path of the tab
    message: CodeNavMessageFunc,
}

thread_local! {
    static GOTO_SERIAL: Cell<c_uint> = const { Cell::new(0) };
}

/// message(tab, text), when there is one
unsafe fn tell(message: CodeNavMessageFunc, tab: *mut EditorTab, text: &CStr) {
    if let Some(f) = message {
        f(tab, text.as_ptr());
    }
}

/// path for messages: relative to the project root when inside it
fn shown_path<'a>(path: &'a [u8], root: Option<&[u8]>) -> &'a [u8] {
    match root {
        Some(root) if !root.is_empty() && path.starts_with(root) && path.get(root.len()) == Some(&b'/') => {
            &path[root.len() + 1..]
        }
        _ => path,
    }
}

unsafe fn on_locations(app: *mut AppData, mut tab: *mut EditorTab, result: Option<&JsonValue>, utf8: bool, g: Goto) {
    if g.serial != GOTO_SERIAL.with(Cell::get) {
        return;
    }
    let Some(mut locs) = result.map(|r| lsp_parse_locations(Some(r))) else {
        tell(g.message, tab, &tr("The language server did not answer"));
        return;
    };
    // Byte columns; the word under the cursor is not a destination
    locs.retain_mut(|loc: &mut LspLocation| {
        loc.column = code_intel_byte_index(app, loc.path.as_ptr(), loc.line, loc.column, utf8 as Gboolean);
        !(crate::glib::canonicalize_filename(loc.path.to_bytes(), None) == g.origin && loc.line == g.line && loc.column >= g.start && loc.column <= g.end)
    });
    let name = g.name.to_bytes();
    let msg: Option<Vec<u8>> = if locs.is_empty() {
        let format = if g.type_ { tr("No type definition found for %s") } else { tr("No implementation of %s found") };
        Some(printf(&format, &[Arg::S(name)]))
    } else if locs.len() > 1 && !g.type_ {
        code_refs_show_implementations(app, tab, g.message, g.name.as_ptr(), &locs);
        None
    } else {
        let loc = &locs[0];
        let dest = code_nav_jump(app, tab, loc.path.as_ptr(), loc.line, loc.column);
        let origin = cstring(&g.origin);
        let root = code_index_project_root(origin.as_ptr());
        let server = code_intel_server_label(app, tab);
        let path = shown_path(loc.path.to_bytes(), crate::glib::cstr(root)).to_vec();
        let text = if dest.is_null() {
            printf(&tr("%1$s:%2$d cannot be opened in an editor tab"), &[Arg::S(&path), Arg::D(loc.line + 1)])
        } else {
            // TRANSLATORS: the last %s is the language server, e.g. clangd
            let format = if g.type_ {
                tr_static("Type of %1$s: %2$s:%3$d (%4$s)")
            } else {
                tr_static("Implementation of %1$s: %2$s:%3$d (%4$s)")
            };
            let path = cstring(&path);
            let label = if server.is_null() { tr_static("language server") } else { server.cast_const() };
            let text = glib::ffi::g_strdup_printf(format, g.name.as_ptr(), path.as_ptr(), loc.line + 1, label);
            tab = dest;
            crate::glib::take(text).unwrap_or_default()
        };
        glib::ffi::g_free(server.cast());
        glib::ffi::g_free(root.cast());
        Some(text)
    };
    if let Some(msg) = msg {
        tell(g.message, tab, &cstring(&msg));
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
        tell(message, tab, &tr("No code navigation for this file type"));
        return FALSE;
    }
    let buffer: gtk4::TextBuffer = from_glib_none((*tab).buffer);
    let it = buffer.iter_at_mark(&buffer.get_insert());
    let mut s = it;
    s.set_line_offset(0);
    let mut e = s;
    if !e.ends_line() {
        e.forward_to_line_end();
    }
    let line = s.slice(&e);
    let lang = code_lang_from_name(crate::glib::cstr((*tab).path).unwrap_or_default());
    let Some((ws, we)) = code_word_at(line.as_bytes(), it.line_index(), lang) else {
        tell(message, tab, &tr("No identifier under the cursor"));
        return TRUE;
    };
    let type_ = type_definition != FALSE;
    let provider: &CStr = if type_ { c"typeDefinitionProvider" } else { c"implementationProvider" };
    if code_intel_provides(app, tab, CODE_INTEL_START, provider.as_ptr()) == FALSE {
        tell(message, tab, &if type_ {
                 tr("No language server gives type definitions for this file")
             } else {
                 tr("No language server gives implementations for this file")
             });
        return TRUE;
    }
    let serial = GOTO_SERIAL.with(|c| {
        c.set(c.get().wrapping_add(1));
        c.get()
    });
    let g = Goto {
        serial,
        type_,
        name: cstring(&line.as_bytes()[ws as usize..we as usize]),
        line: it.line(),
        start: ws,
        end: we,
        origin: crate::glib::canonicalize_filename(crate::glib::cstr((*tab).path).unwrap_or_default(), None),
        message,
    };
    let (word_line, word_start) = (g.line, g.start);
    let method: &CStr = if type_ { c"textDocument/typeDefinition" } else { c"textDocument/implementation" };
    let params = |path: &CStr, utf8: bool| {
        let column = code_intel_server_column(app, path.as_ptr(), word_line, word_start, utf8 as Gboolean);
        Some(lsp_params_position(path.to_bytes(), word_line, column, -1))
    };
    // SAFETY: on_locations() gets the app and an open tab from code_intel
    let func = Box::new(move |app, tab, result: Option<&JsonValue>, utf8| unsafe { on_locations(app, tab, result, utf8, g) });
    let id = code_intel_request_with(app, tab, CODE_INTEL_START, Some(provider), method, params, func);
    if id == 0 {
        tell(message, tab, &tr("The language server did not answer"));
    }
    TRUE
}
