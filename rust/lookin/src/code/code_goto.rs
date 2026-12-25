//! Go to the implementations or the type definition of the identifier at
//! the cursor (code/code_goto.rs, docs/code-nav.md):
//! textDocument/implementation and textDocument/typeDefinition, language
//! servers only. One answer is jumped to (remembered in the history, like
//! a definition); several implementations are listed in the References
//! tab.

#![forbid(unsafe_code)]

use crate::code::code_index::code_index_project_root;
use crate::code::code_intel::IntelState;
use crate::code::code_intel::{
    code_intel_byte_index, code_intel_provides, code_intel_request_with, code_intel_server_column,
    code_intel_server_label,
};
use crate::code::code_nav::{code_nav_is_code, code_nav_jump, CodeNavMessageFunc};
use crate::code::code_refs_find::code_refs_show_implementations;
use crate::code::code_symbol::{code_lang_from_name, code_word_at};
use crate::code::lsp_protocol::{lsp_params_position, lsp_parse_locations, LspLocation};
use crate::core::app_types::App;
use crate::core::app_types::Tab;
use crate::editor::editor_defs::{tab_buffer, tab_path};
use crate::formats::json_view::JsonValue;
use crate::gettext::tr;
use crate::glib::{cstring, printf, Arg};
use gtk4::prelude::*;
use std::cell::Cell;
use std::ffi::{c_int, c_uint, CStr, CString};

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
fn tell(message: CodeNavMessageFunc, tab: &Tab, text: &CStr) {
    if let Some(f) = message {
        f(tab, text);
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

fn on_locations(app: App, tab: &Tab, result: Option<&JsonValue>, utf8: bool, g: Goto) {
    if g.serial != GOTO_SERIAL.with(Cell::get) {
        return;
    }
    let Some(mut locs) = result.map(|r| lsp_parse_locations(Some(r))) else {
        tell(g.message, tab, &tr("The language server did not answer"));
        return;
    };
    // Byte columns; the word under the cursor is not a destination
    locs.retain_mut(|loc: &mut LspLocation| {
        loc.column = code_intel_byte_index(app, loc.path.to_bytes(), loc.line, loc.column, utf8);
        !(crate::glib::canonicalize_filename(loc.path.to_bytes(), None) == g.origin
            && loc.line == g.line
            && loc.column >= g.start
            && loc.column <= g.end)
    });
    let name = g.name.to_bytes();
    let mut told = tab.clone();
    let msg: Option<Vec<u8>> = if locs.is_empty() {
        let format = if g.type_ { tr("No type definition found for %s") } else { tr("No implementation of %s found") };
        Some(printf(&format, &[Arg::S(name)]))
    } else if locs.len() > 1 && !g.type_ {
        code_refs_show_implementations(app, tab, g.message, &g.name, &locs);
        None
    } else {
        let loc = &locs[0];
        let dest = code_nav_jump(app, Some(tab), loc.path.to_bytes(), loc.line, loc.column);
        let root = code_index_project_root(&g.origin);
        let server = code_intel_server_label(app, tab).map(|s| cstring(s.as_bytes()));
        let path = shown_path(loc.path.to_bytes(), root.as_deref()).to_vec();
        let text = if let Some(dest) = dest {
            // TRANSLATORS: the last %s is the language server, e.g. clangd
            let format = if g.type_ {
                tr("Type of %1$s: %2$s:%3$d (%4$s)")
            } else {
                tr("Implementation of %1$s: %2$s:%3$d (%4$s)")
            };
            let label = server.unwrap_or_else(|| tr("language server"));
            let text = printf(
                &format,
                &[Arg::S(g.name.to_bytes()), Arg::S(&path), Arg::D(loc.line + 1), Arg::S(label.to_bytes())],
            );
            told = dest;
            text
        } else {
            printf(&tr("%1$s:%2$d cannot be opened in an editor tab"), &[Arg::S(&path), Arg::D(loc.line + 1)])
        };
        Some(text)
    };
    if let Some(msg) = msg {
        tell(g.message, &told, &cstring(&msg));
    }
}

/// The implementations (type_definition: the type's definition) of the
/// identifier at the cursor of tab. False (and a message) when the tab is
/// not code; true otherwise, with a message when there is no identifier or
/// no server to ask.
pub fn code_goto_implementation(app: App, tab: &Tab, type_definition: bool, message: CodeNavMessageFunc) -> bool {
    let Some(buffer) = tab_buffer(tab) else { return false };
    if !code_nav_is_code(tab) {
        tell(message, tab, &tr("No code navigation for this file type"));
        return false;
    }
    let it = buffer.iter_at_mark(&buffer.get_insert());
    let mut s = it;
    s.set_line_offset(0);
    let mut e = s;
    if !e.ends_line() {
        e.forward_to_line_end();
    }
    let line = s.slice(&e);
    let lang = code_lang_from_name(&tab_path(tab).unwrap_or_default());
    let Some((ws, we)) = code_word_at(line.as_bytes(), it.line_index(), lang) else {
        tell(message, tab, &tr("No identifier under the cursor"));
        return true;
    };
    let type_ = type_definition;
    let provider: &CStr = if type_ { c"typeDefinitionProvider" } else { c"implementationProvider" };
    if !code_intel_provides(app, tab, IntelState::Start, Some(provider)) {
        tell(
            message,
            tab,
            &if type_ {
                tr("No language server gives type definitions for this file")
            } else {
                tr("No language server gives implementations for this file")
            },
        );
        return true;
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
        origin: crate::glib::canonicalize_filename(&tab_path(tab).unwrap_or_default(), None),
        message,
    };
    let (word_line, word_start) = (g.line, g.start);
    let method: &CStr = if type_ { c"textDocument/typeDefinition" } else { c"textDocument/implementation" };
    let params = |path: &CStr, utf8: bool| {
        let column = code_intel_server_column(app, path.to_bytes(), word_line, word_start, utf8);
        Some(lsp_params_position(path.to_bytes(), word_line, column, -1))
    };
    let func =
        Box::new(move |app, tab: &Tab, result: Option<&JsonValue>, utf8| on_locations(app, tab, result, utf8, g));
    let id = code_intel_request_with(app, tab, IntelState::Start, Some(provider), method, params, func);
    if id == 0 {
        tell(message, tab, &tr("The language server did not answer"));
    }
    true
}
