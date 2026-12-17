//! The results of language servers (part of lsp_protocol.rs):
//! capabilities, locations, hover, signature help, symbols, diagnostics,
//! completions, rename and workspace edits.

use super::{bytes, dup_member, gstr, lsp_column_to_byte, lsp_uri_to_path};
use crate::formats::json_view::{self as jv, JsonValue};
use crate::glib::{self, c_i64_of, c_int_of, cstr, g_ptr_array_add, g_ptr_array_new_with_free_func, Gboolean, GDestroyNotify, GHashTable, GPtrArray};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

extern "C" {
    fn g_hash_table_add(table: *mut GHashTable, key: *mut c_void) -> Gboolean;
    fn g_hash_table_contains(table: *mut GHashTable, key: *const c_void) -> Gboolean;
    fn g_ptr_array_unref(array: *mut GPtrArray);
}

// CodeSymbolKind
const SYM_FUNCTION: c_int = 0;
const SYM_METHOD: c_int = 1;
const SYM_MACRO: c_int = 2;
const SYM_TYPE: c_int = 3;
const SYM_CLASS: c_int = 4;
const SYM_VARIABLE: c_int = 5;
const SYM_CONSTANT: c_int = 6;
const SYM_FIELD: c_int = 7;
const SYM_MODULE: c_int = 8;

// LspSeverity
const SEVERITY_ERROR: c_int = 1;
const SEVERITY_HINT: c_int = 4;

/// g_malloc0'd T
unsafe fn alloc<T>() -> *mut T {
    glib::g_malloc0(std::mem::size_of::<T>()).cast()
}

unsafe fn kind(v: *const JsonValue) -> c_int {
    jv::json_value_get_type(v)
}

/// The items of an array (none when v is NULL or not an array)
unsafe fn items(v: *const JsonValue) -> impl Iterator<Item = *const JsonValue> {
    let n = if !v.is_null() && kind(v) == jv::ARRAY { jv::json_value_get_length(v) } else { 0 };
    (0..n).map(move |i| jv::json_value_get_item(v, i))
}

/// (gint) of a member's number
unsafe fn int_of(v: *const JsonValue) -> c_int {
    c_int_of(jv::json_value_get_number(v))
}

/// (guint) of a number as x86-64 gcc converts it (through a 64-bit integer)
unsafe fn uint_of(v: *const JsonValue) -> c_uint {
    c_i64_of(jv::json_value_get_number(v)) as c_uint
}

unsafe fn is_null(v: *const JsonValue) -> bool {
    if v.is_null() {
        return true;
    }
    if kind(v) != jv::KEYWORD {
        return false;
    }
    let s = glib::take(jv::json_value_dup_string(v));
    matches!(s.as_deref(), Some(b"null") | Some(b"false"))
}

/// A capability: present and not null / false
unsafe fn provides(caps: *const JsonValue, key: &CStr) -> bool {
    !caps.is_null() && !is_null(jv::json_value_get(caps, key.as_ptr()))
}

/// LspCapabilities
#[repr(C)]
pub struct LspCapabilities {
    pub utf8_positions: Gboolean,
    pub definition: Gboolean,
    pub declaration: Gboolean,
    pub references: Gboolean,
    pub hover: Gboolean,
    pub document_symbol: Gboolean,
    pub workspace_symbol: Gboolean,
    pub signature_help: Gboolean,
    pub completion: Gboolean,
    pub rename: Gboolean,
    pub prepare_rename: Gboolean,
    pub formatting: Gboolean,
    pub range_formatting: Gboolean,
    pub code_action: Gboolean,
    pub code_action_resolve: Gboolean,
    pub execute_command: Gboolean,
    pub signature_triggers: *mut c_char,
    pub completion_triggers: *mut c_char,
    pub server_name: *mut c_char,
    pub providers: *mut GHashTable,
}

/// The strings of an array appended to out (only those not in it yet when
/// dedup; an empty one is always "in it", as strstr() finds it)
unsafe fn append_triggers(out: &mut Vec<u8>, list: *const JsonValue, dedup: bool) {
    for item in items(list) {
        let t = glib::take(jv::json_value_dup_string(item));
        if let Some(t) = t {
            if !dedup || !contains(out, &t) {
                out.extend_from_slice(&t);
            }
        }
    }
}

/// strstr(hay, needle) != NULL
fn contains(hay: &[u8], needle: &[u8]) -> bool {
    needle.is_empty() || hay.windows(needle.len()).any(|w| w == needle)
}

/// # Safety
/// `result` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn lsp_parse_capabilities(result: *const JsonValue) -> *mut LspCapabilities {
    let c = alloc::<LspCapabilities>();
    let caps = jv::member(result, c"capabilities");
    let enc = glib::take(dup_member(caps, c"positionEncoding"));
    (*c).utf8_positions = (enc.as_deref() == Some(b"utf-8")) as Gboolean;
    (*c).definition = provides(caps, c"definitionProvider") as Gboolean;
    (*c).declaration = provides(caps, c"declarationProvider") as Gboolean;
    (*c).references = provides(caps, c"referencesProvider") as Gboolean;
    (*c).hover = provides(caps, c"hoverProvider") as Gboolean;
    (*c).document_symbol = provides(caps, c"documentSymbolProvider") as Gboolean;
    (*c).workspace_symbol = provides(caps, c"workspaceSymbolProvider") as Gboolean;
    (*c).signature_help = provides(caps, c"signatureHelpProvider") as Gboolean;
    (*c).completion = provides(caps, c"completionProvider") as Gboolean;
    (*c).rename = provides(caps, c"renameProvider") as Gboolean;
    (*c).formatting = provides(caps, c"documentFormattingProvider") as Gboolean;
    (*c).range_formatting = provides(caps, c"documentRangeFormattingProvider") as Gboolean;
    (*c).code_action = provides(caps, c"codeActionProvider") as Gboolean;
    let ca = jv::member(caps, c"codeActionProvider");
    if !ca.is_null() && kind(ca) == jv::OBJECT {
        (*c).code_action_resolve = provides(ca, c"resolveProvider") as Gboolean;
    }
    (*c).execute_command = provides(caps, c"executeCommandProvider") as Gboolean;
    let ren = jv::member(caps, c"renameProvider");
    if !ren.is_null() && kind(ren) == jv::OBJECT {
        (*c).prepare_rename = provides(ren, c"prepareProvider") as Gboolean;
    }
    let mut triggers = Vec::new();
    let sig = jv::member(caps, c"signatureHelpProvider");
    append_triggers(&mut triggers, jv::member(sig, c"triggerCharacters"), false);
    append_triggers(&mut triggers, jv::member(sig, c"retriggerCharacters"), true);
    (*c).signature_triggers = gstr(&triggers);

    let mut comp_tr = Vec::new();
    let comp = jv::member(caps, c"completionProvider");
    append_triggers(&mut comp_tr, jv::member(comp, c"triggerCharacters"), true);
    (*c).completion_triggers = gstr(&comp_tr);

    let info = jv::member(result, c"serverInfo");
    (*c).server_name = dup_member(info, c"name");

    (*c).providers = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), None);
    let n = if !caps.is_null() && kind(caps) == jv::OBJECT { jv::json_value_get_length(caps) } else { 0 };
    for i in 0..n {
        let member = jv::json_value_get_item(caps, i);
        let key = jv::json_value_dup_key(member);
        if !key.is_null() && bytes(key).ends_with(b"Provider") && !is_null(member) {
            g_hash_table_add((*c).providers, key.cast());
        } else {
            glib::g_free(key.cast());
        }
    }
    c
}

/// # Safety
/// `caps` is NULL or capabilities, `provider` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn lsp_capabilities_provides(caps: *const LspCapabilities, provider: *const c_char) -> Gboolean {
    (!caps.is_null() && !(*caps).providers.is_null() && !provider.is_null() && g_hash_table_contains((*caps).providers, provider.cast()) != 0)
        as Gboolean
}

/// # Safety
/// `caps` is NULL or capabilities, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn lsp_capabilities_free(caps: *mut LspCapabilities) {
    if caps.is_null() {
        return;
    }
    glib::g_free((*caps).signature_triggers.cast());
    glib::g_free((*caps).completion_triggers.cast());
    glib::g_free((*caps).server_name.cast());
    if !(*caps).providers.is_null() {
        glib::g_hash_table_destroy((*caps).providers);
    }
    glib::g_free(caps.cast());
}

/// LspLocation
#[repr(C)]
pub struct LspLocation {
    pub path: *mut c_char,
    pub line: c_int,
    pub column: c_int,
}

/// # Safety
/// `loc` is NULL or a location, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn lsp_location_free(loc: *mut LspLocation) {
    if loc.is_null() {
        return;
    }
    glib::g_free((*loc).path.cast());
    glib::g_free(loc.cast());
}

unsafe fn read_position(range: *const JsonValue, line: &mut c_int, column: &mut c_int) -> bool {
    let start = jv::member(range, c"start");
    if start.is_null() {
        return false;
    }
    let l = jv::json_value_get(start, c"line".as_ptr());
    let c = jv::json_value_get(start, c"character".as_ptr());
    if l.is_null() || c.is_null() {
        return false;
    }
    *line = int_of(l);
    *column = int_of(c);
    true
}

unsafe fn add_location(out: *mut GPtrArray, item: *const JsonValue) {
    if item.is_null() || kind(item) != jv::OBJECT {
        return;
    }
    let link = !jv::json_value_get(item, c"targetUri".as_ptr()).is_null();
    let uri = dup_member(item, if link { c"targetUri" } else { c"uri" });
    let mut range = jv::json_value_get(item, if link { c"targetSelectionRange" } else { c"range" }.as_ptr());
    if range.is_null() && link {
        range = jv::json_value_get(item, c"targetRange".as_ptr());
    }
    let (mut line, mut col) = (0, 0);
    let path = lsp_uri_to_path(uri);
    if !path.is_null() && read_position(range, &mut line, &mut col) {
        let loc = alloc::<LspLocation>();
        (*loc).path = path;
        (*loc).line = line;
        (*loc).column = col;
        g_ptr_array_add(out, loc.cast());
    } else {
        glib::g_free(path.cast());
    }
    glib::g_free(uri.cast());
}

unsafe fn ptr_array(free: unsafe extern "C" fn(*mut c_void)) -> *mut GPtrArray {
    g_ptr_array_new_with_free_func(Some(free as GDestroyNotify))
}

unsafe extern "C" fn location_free(p: *mut c_void) {
    lsp_location_free(p.cast());
}

/// # Safety
/// `result` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn lsp_parse_locations(result: *const JsonValue) -> *mut GPtrArray {
    let out = ptr_array(location_free);
    if result.is_null() {
        return out;
    }
    if kind(result) == jv::ARRAY {
        for item in items(result) {
            add_location(out, item);
        }
    } else {
        add_location(out, result);
    }
    out
}

/// One MarkedString / MarkupContent as Markdown
unsafe fn marked_string(v: *const JsonValue) -> *mut c_char {
    if v.is_null() {
        return null_mut();
    }
    if kind(v) == jv::STRING {
        return jv::json_value_dup_string(v);
    }
    if kind(v) != jv::OBJECT {
        return null_mut();
    }
    let value = dup_member(v, c"value");
    let language = glib::take(dup_member(v, c"language"));
    match (language, value.is_null()) {
        (Some(language), false) => {
            let mut s = b"```".to_vec();
            s.extend_from_slice(&language);
            s.push(b'\n');
            s.extend_from_slice(bytes(value));
            s.extend_from_slice(b"\n```");
            glib::g_free(value.cast());
            gstr(&s)
        }
        _ => value,
    }
}

/// g_strstrip()'s blanks (g_ascii_isspace: no \v)
fn is_blank(c: u8) -> bool {
    glib::is_space(c)
}

/// # Safety
/// `result` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn lsp_parse_hover(result: *const JsonValue) -> *mut c_char {
    if is_null(result) {
        return null_mut();
    }
    let contents = jv::json_value_get(result, c"contents".as_ptr());
    if contents.is_null() {
        return null_mut();
    }
    let out: Option<Vec<u8>> = if kind(contents) == jv::ARRAY {
        let mut s = Vec::new();
        for item in items(contents) {
            if let Some(part) = glib::take(marked_string(item)).filter(|p| !p.is_empty()) {
                if !s.is_empty() {
                    s.extend_from_slice(b"\n\n");
                }
                s.extend_from_slice(&part);
            }
        }
        Some(s)
    } else {
        glib::take(marked_string(contents))
    };
    match out {
        Some(s) => {
            // g_strstrip() in place: the result is the stripped text
            let start = s.iter().position(|&c| !is_blank(c)).unwrap_or(s.len());
            let end = s.iter().rposition(|&c| !is_blank(c)).map_or(start, |e| e + 1);
            if start >= end {
                null_mut()
            } else {
                gstr(&s[start..end])
            }
        }
        None => null_mut(),
    }
}

/// LspSignature
#[repr(C)]
pub struct LspSignature {
    pub label: *mut c_char,
    pub documentation: *mut c_char,
    pub param_start: c_int,
    pub param_end: c_int,
    pub count: c_uint,
}

/// # Safety
/// `sig` is NULL or a signature, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn lsp_signature_free(sig: *mut LspSignature) {
    if sig.is_null() {
        return;
    }
    glib::g_free((*sig).label.cast());
    glib::g_free((*sig).documentation.cast());
    glib::g_free(sig.cast());
}

/// # Safety
/// `result` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn lsp_parse_signature_help(result: *const JsonValue) -> *mut LspSignature {
    if is_null(result) {
        return null_mut();
    }
    let sigs = jv::json_value_get(result, c"signatures".as_ptr());
    if sigs.is_null() || kind(sigs) != jv::ARRAY || jv::json_value_get_length(sigs) == 0 {
        return null_mut();
    }
    let n = jv::json_value_get_length(sigs);
    let av = jv::json_value_get(result, c"activeSignature".as_ptr());
    let mut active = if av.is_null() { 0 } else { uint_of(av) };
    if active >= n {
        active = 0;
    }
    let s = jv::json_value_get_item(sigs, active);
    let sig = alloc::<LspSignature>();
    (*sig).label = dup_member(s, c"label");
    if (*sig).label.is_null() {
        (*sig).label = gstr(b"");
    }
    (*sig).documentation = marked_string(jv::member(s, c"documentation"));
    (*sig).count = n;
    (*sig).param_start = -1;
    (*sig).param_end = -1;
    let mut ap = jv::member(s, c"activeParameter");
    if ap.is_null() || is_null(ap) {
        ap = jv::json_value_get(result, c"activeParameter".as_ptr());
    }
    let params = jv::member(s, c"parameters");
    if !ap.is_null() && !params.is_null() && kind(params) == jv::ARRAY {
        let index = uint_of(ap);
        if index < jv::json_value_get_length(params) {
            let label = jv::member(jv::json_value_get_item(params, index), c"label");
            let text = (*sig).label;
            if !label.is_null() && kind(label) == jv::ARRAY && jv::json_value_get_length(label) == 2 {
                // UTF-16 offsets
                (*sig).param_start = lsp_column_to_byte(text, -1, int_of(jv::json_value_get_item(label, 0)), 0);
                (*sig).param_end = lsp_column_to_byte(text, -1, int_of(jv::json_value_get_item(label, 1)), 0);
            } else if !label.is_null() && kind(label) == jv::STRING {
                let name = glib::take(jv::json_value_dup_string(label)).unwrap_or_default();
                let l = bytes(text);
                // Search after the opening parenthesis (the name may contain it)
                let from = l.iter().position(|&c| c == b'(').unwrap_or(0);
                if !name.is_empty() {
                    if let Some(hit) = l[from..].windows(name.len()).position(|w| w == &name[..]) {
                        (*sig).param_start = (from + hit) as c_int;
                        (*sig).param_end = (*sig).param_start + name.len() as c_int;
                    }
                }
            }
        }
    }
    sig
}

#[no_mangle]
pub extern "C" fn lsp_symbol_kind(kind: c_int) -> c_int {
    match kind {
        2..=4 => SYM_MODULE,               // module, namespace, package
        5 | 11 => SYM_CLASS,               // class, interface
        6 | 9 => SYM_METHOD,               // method, constructor
        7 | 8 => SYM_FIELD,                // property, field
        10 | 23 | 26 => SYM_TYPE,          // enum, struct, type parameter
        12 => SYM_FUNCTION,                // function
        14 | 22 => SYM_CONSTANT,           // constant, enum member
        _ => SYM_VARIABLE,                 // variable and the rest
    }
}

/// LspSymbol
#[repr(C)]
pub struct LspSymbol {
    pub name: *mut c_char,
    pub detail: *mut c_char,
    pub container: *mut c_char,
    pub path: *mut c_char,
    pub kind: c_int,
    pub line: c_int,
    pub column: c_int,
}

/// # Safety
/// `sym` is NULL or a symbol, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn lsp_symbol_free(sym: *mut LspSymbol) {
    if sym.is_null() {
        return;
    }
    glib::g_free((*sym).name.cast());
    glib::g_free((*sym).detail.cast());
    glib::g_free((*sym).container.cast());
    glib::g_free((*sym).path.cast());
    glib::g_free(sym.cast());
}

unsafe extern "C" fn symbol_free(p: *mut c_void) {
    lsp_symbol_free(p.cast());
}

unsafe fn add_symbols(out: *mut GPtrArray, list: *const JsonValue, container: *const c_char) {
    for item in items(list) {
        let sym = alloc::<LspSymbol>();
        (*sym).name = dup_member(item, c"name");
        (*sym).detail = dup_member(item, c"detail");
        let k = jv::member(item, c"kind");
        (*sym).kind = lsp_symbol_kind(if k.is_null() { 0 } else { int_of(k) });
        let location = jv::member(item, c"location");
        let ok;
        if !location.is_null() {
            // SymbolInformation
            let uri = dup_member(location, c"uri");
            (*sym).path = lsp_uri_to_path(uri);
            glib::g_free(uri.cast());
            ok = read_position(jv::json_value_get(location, c"range".as_ptr()), &mut (*sym).line, &mut (*sym).column);
            (*sym).container = dup_member(item, c"containerName");
        } else {
            let mut range = jv::member(item, c"selectionRange");
            if range.is_null() {
                range = jv::member(item, c"range");
            }
            ok = read_position(range, &mut (*sym).line, &mut (*sym).column);
            (*sym).container = cstr(container).map_or(null_mut(), gstr);
        }
        if !ok || (*sym).name.is_null() {
            lsp_symbol_free(sym);
            continue;
        }
        g_ptr_array_add(out, sym.cast());
        add_symbols(out, jv::member(item, c"children"), (*sym).name);
    }
}

/// # Safety
/// `result` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn lsp_parse_symbols(result: *const JsonValue) -> *mut GPtrArray {
    let out = ptr_array(symbol_free);
    add_symbols(out, result, std::ptr::null());
    out
}

/// LspDiagnostic
#[repr(C)]
pub struct LspDiagnostic {
    pub line: c_int,
    pub column: c_int,
    pub end_line: c_int,
    pub end_column: c_int,
    pub severity: c_int,
    pub message: *mut c_char,
    pub source: *mut c_char,
}

/// # Safety
/// `diag` is NULL or a diagnostic, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn lsp_diagnostic_free(diag: *mut LspDiagnostic) {
    if diag.is_null() {
        return;
    }
    glib::g_free((*diag).message.cast());
    glib::g_free((*diag).source.cast());
    glib::g_free(diag.cast());
}

unsafe extern "C" fn diagnostic_free(p: *mut c_void) {
    lsp_diagnostic_free(p.cast());
}

/// # Safety
/// `params` is NULL or a JsonValue, `path` writable.
#[no_mangle]
pub unsafe extern "C" fn lsp_parse_diagnostics(params: *const JsonValue, path: *mut *mut c_char) -> *mut GPtrArray {
    *path = null_mut();
    if params.is_null() {
        return null_mut();
    }
    let uri = dup_member(params, c"uri");
    *path = lsp_uri_to_path(uri);
    glib::g_free(uri.cast());
    if (*path).is_null() {
        return null_mut();
    }
    let out = ptr_array(diagnostic_free);
    for d in items(jv::json_value_get(params, c"diagnostics".as_ptr())) {
        let range = jv::member(d, c"range");
        let diag = alloc::<LspDiagnostic>();
        if !read_position(range, &mut (*diag).line, &mut (*diag).column) {
            lsp_diagnostic_free(diag);
            continue;
        }
        let end = jv::member(range, c"end");
        let el = jv::member(end, c"line");
        let ec = jv::member(end, c"character");
        (*diag).end_line = if el.is_null() { (*diag).line } else { int_of(el) };
        (*diag).end_column = if ec.is_null() { (*diag).column } else { int_of(ec) };
        let sev = jv::member(d, c"severity");
        (*diag).severity = if sev.is_null() { SEVERITY_ERROR } else { int_of(sev) };
        if (*diag).severity < SEVERITY_ERROR || (*diag).severity > SEVERITY_HINT {
            (*diag).severity = SEVERITY_ERROR;
        }
        (*diag).message = dup_member(d, c"message");
        if (*diag).message.is_null() {
            (*diag).message = gstr(b"");
        }
        (*diag).source = dup_member(d, c"source");
        g_ptr_array_add(out, diag.cast());
    }
    out
}

// --- Completion ---

/// A Range's four numbers
unsafe fn read_range(range: *const JsonValue) -> Option<[c_int; 4]> {
    if range.is_null() || kind(range) != jv::OBJECT {
        return None;
    }
    let start = jv::json_value_get(range, c"start".as_ptr());
    let end = jv::json_value_get(range, c"end".as_ptr());
    if start.is_null() || end.is_null() {
        return None;
    }
    let v = [
        jv::json_value_get(start, c"line".as_ptr()),
        jv::json_value_get(start, c"character".as_ptr()),
        jv::json_value_get(end, c"line".as_ptr()),
        jv::json_value_get(end, c"character".as_ptr()),
    ];
    if v.iter().any(|p| p.is_null()) {
        return None;
    }
    Some(v.map(|p| int_of(p)))
}

/// CodeSymbolKind of an LSP CompletionItemKind
fn completion_kind(k: c_int) -> c_int {
    match k {
        2 | 4 => SYM_METHOD,                // Method, Constructor
        3 => SYM_FUNCTION,                  // Function
        5 | 10 => SYM_FIELD,                // Field, Property
        6 => SYM_VARIABLE,                  // Variable
        7 => SYM_CLASS,                     // Class
        8 | 13 | 22 | 25 => SYM_TYPE,       // Interface, Enum, Struct, TypeParameter
        9 => SYM_MODULE,                    // Module
        20 | 21 => SYM_CONSTANT,            // EnumMember, Constant
        14 | 15 => SYM_MACRO,               // Keyword, Snippet
        _ => SYM_VARIABLE,
    }
}

/// LspCompletionItem
#[repr(C)]
pub struct LspCompletionItem {
    pub label: *mut c_char,
    pub detail: *mut c_char,
    pub documentation: *mut c_char,
    pub insert_text: *mut c_char,
    pub filter_text: *mut c_char,
    pub sort_text: *mut c_char,
    pub kind: c_int,
    pub has_edit: Gboolean,
    pub edit_start_line: c_int,
    pub edit_start_col: c_int,
    pub edit_end_line: c_int,
    pub edit_end_col: c_int,
    pub edit_text: *mut c_char,
}

/// LspCompletionList
#[repr(C)]
pub struct LspCompletionList {
    pub items: *mut GPtrArray,
    pub incomplete: Gboolean,
}

/// # Safety
/// `item` is NULL or an item, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn lsp_completion_item_free(item: *mut LspCompletionItem) {
    if item.is_null() {
        return;
    }
    let i = &*item;
    for p in [i.label, i.detail, i.documentation, i.insert_text, i.filter_text, i.sort_text, i.edit_text] {
        glib::g_free(p.cast());
    }
    glib::g_free(item.cast());
}

unsafe extern "C" fn completion_item_free(p: *mut c_void) {
    lsp_completion_item_free(p.cast());
}

/// # Safety
/// `list` is NULL or a list, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn lsp_completion_list_free(list: *mut LspCompletionList) {
    if list.is_null() {
        return;
    }
    if !(*list).items.is_null() {
        g_ptr_array_unref((*list).items);
    }
    glib::g_free(list.cast());
}

/// # Safety
/// `result` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn lsp_parse_completions(result: *const JsonValue) -> *mut LspCompletionList {
    let out = alloc::<LspCompletionList>();
    (*out).items = ptr_array(completion_item_free);
    if is_null(result) {
        return out;
    }
    let arr = if kind(result) == jv::ARRAY {
        result
    } else if kind(result) == jv::OBJECT {
        (*out).incomplete = provides(result, c"isIncomplete") as Gboolean;
        jv::json_value_get(result, c"items".as_ptr())
    } else {
        std::ptr::null()
    };
    if arr.is_null() || kind(arr) != jv::ARRAY {
        return out;
    }
    for obj in items(arr) {
        if obj.is_null() || kind(obj) != jv::OBJECT {
            continue;
        }
        let label = dup_member(obj, c"label");
        if label.is_null() || *label == 0 {
            glib::g_free(label.cast());
            continue;
        }
        let it = alloc::<LspCompletionItem>();
        (*it).label = label;
        (*it).detail = dup_member(obj, c"detail");
        (*it).documentation = marked_string(jv::json_value_get(obj, c"documentation".as_ptr()));
        (*it).insert_text = dup_member(obj, c"insertText");
        (*it).filter_text = dup_member(obj, c"filterText");
        (*it).sort_text = dup_member(obj, c"sortText");
        let k = jv::json_value_get(obj, c"kind".as_ptr());
        (*it).kind = completion_kind(if k.is_null() { 0 } else { int_of(k) });
        let te = jv::json_value_get(obj, c"textEdit".as_ptr());
        if !te.is_null() && kind(te) == jv::OBJECT {
            let mut rng = jv::json_value_get(te, c"range".as_ptr());
            if rng.is_null() {
                rng = jv::json_value_get(te, c"insert".as_ptr()); // InsertReplaceEdit
            }
            let nt = dup_member(te, c"newText");
            match (nt.is_null(), if nt.is_null() { None } else { read_range(rng) }) {
                (false, Some([sl, sc, el, ec])) => {
                    (*it).edit_start_line = sl;
                    (*it).edit_start_col = sc;
                    (*it).edit_end_line = el;
                    (*it).edit_end_col = ec;
                    (*it).has_edit = 1;
                    (*it).edit_text = nt;
                }
                _ => glib::g_free(nt.cast()),
            }
        }
        g_ptr_array_add((*out).items, it.cast());
    }
    out
}

// --- Rename & WorkspaceEdit ---

/// LspTextEdit
#[repr(C)]
pub struct LspTextEdit {
    pub start_line: c_int,
    pub start_col: c_int,
    pub end_line: c_int,
    pub end_col: c_int,
    pub new_text: *mut c_char,
}

/// LspFileEdits
#[repr(C)]
pub struct LspFileEdits {
    pub path: *mut c_char,
    pub edits: *mut GPtrArray,
}

/// LspWorkspaceEdit
#[repr(C)]
pub struct LspWorkspaceEdit {
    pub files: *mut GPtrArray,
}

/// # Safety
/// `edit` is NULL or an edit, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn lsp_text_edit_free(edit: *mut LspTextEdit) {
    if edit.is_null() {
        return;
    }
    glib::g_free((*edit).new_text.cast());
    glib::g_free(edit.cast());
}

unsafe extern "C" fn text_edit_free(p: *mut c_void) {
    lsp_text_edit_free(p.cast());
}

/// # Safety
/// `fe` is NULL or file edits, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn lsp_file_edits_free(fe: *mut LspFileEdits) {
    if fe.is_null() {
        return;
    }
    glib::g_free((*fe).path.cast());
    if !(*fe).edits.is_null() {
        g_ptr_array_unref((*fe).edits);
    }
    glib::g_free(fe.cast());
}

unsafe extern "C" fn file_edits_free(p: *mut c_void) {
    lsp_file_edits_free(p.cast());
}

/// # Safety
/// `edit` is NULL or a workspace edit, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn lsp_workspace_edit_free(edit: *mut LspWorkspaceEdit) {
    if edit.is_null() {
        return;
    }
    if !(*edit).files.is_null() {
        g_ptr_array_unref((*edit).files);
    }
    glib::g_free(edit.cast());
}

/// # Safety
/// `result` is NULL or a JsonValue; the outputs NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn lsp_parse_prepare_rename(
    result: *const JsonValue,
    start_line: *mut c_int,
    start_col: *mut c_int,
    end_line: *mut c_int,
    end_col: *mut c_int,
    placeholder: *mut *mut c_char,
) -> Gboolean {
    if !placeholder.is_null() {
        *placeholder = null_mut();
    }
    let set = |v: [c_int; 4]| {
        for (p, x) in [start_line, start_col, end_line, end_col].into_iter().zip(v) {
            if !p.is_null() {
                *p = x;
            }
        }
    };
    set([-1; 4]);
    if is_null(result) || kind(result) != jv::OBJECT {
        return 0;
    }
    let rng = jv::json_value_get(result, c"range".as_ptr());
    if !rng.is_null() {
        let Some(v) = read_range(rng) else { return 0 };
        set(v);
        if !placeholder.is_null() {
            *placeholder = dup_member(result, c"placeholder");
        }
        return 1;
    }
    if let Some(v) = read_range(result) {
        set(v);
        return 1;
    }
    provides(result, c"defaultBehavior") as Gboolean
}

unsafe fn append_edits_for_path(ws: *mut LspWorkspaceEdit, path: &[u8], arr: *const JsonValue) {
    if arr.is_null() || kind(arr) != jv::ARRAY {
        return;
    }
    let n = jv::json_value_get_length(arr);
    if n == 0 {
        return;
    }
    let files = glib::ptr_array_items::<LspFileEdits>((*ws).files);
    let fe = match files.iter().find(|&&f| cstr((*f).path) == Some(path)) {
        Some(&f) => f,
        None => {
            let f = alloc::<LspFileEdits>();
            (*f).path = gstr(path);
            (*f).edits = ptr_array(text_edit_free);
            g_ptr_array_add((*ws).files, f.cast());
            f
        }
    };
    for item in items(arr) {
        if item.is_null() || kind(item) != jv::OBJECT {
            continue;
        }
        let Some([sl, sc, el, ec]) = read_range(jv::json_value_get(item, c"range".as_ptr())) else { continue };
        let mut nt = dup_member(item, c"newText");
        if nt.is_null() {
            nt = gstr(b"");
        }
        let te = alloc::<LspTextEdit>();
        *te = LspTextEdit { start_line: sl, start_col: sc, end_line: el, end_col: ec, new_text: nt };
        g_ptr_array_add((*fe).edits, te.cast());
    }
}

/// The path of a file URI, appended edits from arr
unsafe fn append_uri_edits(ws: *mut LspWorkspaceEdit, uri: *mut c_char, arr: *const JsonValue) {
    let path = glib::take(lsp_uri_to_path(uri));
    glib::g_free(uri.cast());
    if let Some(path) = path {
        append_edits_for_path(ws, &path, arr);
    }
}

/// # Safety
/// `result` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn lsp_parse_workspace_edit(result: *const JsonValue) -> *mut LspWorkspaceEdit {
    if is_null(result) || kind(result) != jv::OBJECT {
        return null_mut();
    }
    let ws = alloc::<LspWorkspaceEdit>();
    (*ws).files = ptr_array(file_edits_free);
    // Prefer documentChanges when present (per LSP spec), else changes
    let doc_changes = jv::json_value_get(result, c"documentChanges".as_ptr());
    if !doc_changes.is_null() && kind(doc_changes) == jv::ARRAY {
        for entry in items(doc_changes) {
            if entry.is_null() || kind(entry) != jv::OBJECT {
                continue;
            }
            let td = jv::json_value_get(entry, c"textDocument".as_ptr());
            let edits = jv::json_value_get(entry, c"edits".as_ptr());
            if td.is_null() || edits.is_null() {
                continue;
            }
            append_uri_edits(ws, dup_member(td, c"uri"), edits);
        }
    } else {
        let changes = jv::json_value_get(result, c"changes".as_ptr());
        if !changes.is_null() && kind(changes) == jv::OBJECT {
            for i in 0..jv::json_value_get_length(changes) {
                let arr = jv::json_value_get_item(changes, i);
                append_uri_edits(ws, jv::json_value_dup_key(arr), arr);
            }
        }
    }
    if glib::ptr_array_items::<c_void>((*ws).files).is_empty() {
        lsp_workspace_edit_free(ws);
        return null_mut();
    }
    ws
}
