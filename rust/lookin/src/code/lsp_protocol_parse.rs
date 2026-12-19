//! The results of language servers (part of lsp_protocol.rs):
//! capabilities, locations, hover, signature help, symbols, diagnostics,
//! completions, rename and workspace edits.
#![forbid(unsafe_code)]

use super::{lsp_column_to_byte, lsp_uri_to_path, member_string};
use crate::formats::json_view::{self as jv, JsonValue};
use crate::glib::{self, c_i64_of, c_int_of};
use std::collections::HashSet;
use std::ffi::{c_int, c_uint, CStr, CString};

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

/// A value of the message, or none
type J<'a> = Option<&'a JsonValue>;

/// "No such value", as the NULL of the C-shaped readers was
trait Absent {
    fn is_null(&self) -> bool;
}

impl Absent for J<'_> {
    fn is_null(&self) -> bool {
        self.is_none()
    }
}

/// The kind of a value (KEYWORD for none)
fn kind(v: J) -> c_int {
    v.map_or(jv::KEYWORD, JsonValue::kind)
}

/// The member key of v (none for none or not an object)
fn member<'a>(v: J<'a>, key: &CStr) -> J<'a> {
    v.and_then(|v| v.get(key.to_bytes()))
}

/// Members of an object, items of an array (0 for none or a scalar)
fn len(v: J) -> c_uint {
    v.map_or(0, |v| v.len() as c_uint)
}

fn item(v: J, i: c_uint) -> J {
    v.and_then(|v| v.item(i as usize))
}

/// A scalar as a string, up to a NUL (None for none)
fn dup_string(v: J) -> Option<Vec<u8>> {
    v.and_then(JsonValue::string).map(|s| glib::until_nul(&s).to_vec())
}

/// The name of a member, up to a NUL (None for none)
fn dup_key(v: J) -> Option<Vec<u8>> {
    v.and_then(JsonValue::key_text).map(|s| glib::until_nul(&s).to_vec())
}

/// A member of obj as a string (None for objects, arrays and null)
fn dup_member(obj: J, key: &CStr) -> Option<Vec<u8>> {
    member_string(obj, key.to_bytes())
}

/// A member of obj as a C string (None for objects, arrays and null)
fn member_c(obj: J, key: &CStr) -> Option<CString> {
    dup_member(obj, key).map(|s| glib::cstring(&s))
}

/// The path of a file: URI
fn uri_path(uri: Option<Vec<u8>>) -> Option<Vec<u8>> {
    uri.and_then(|u| lsp_uri_to_path(&u))
}

fn number(v: J) -> f64 {
    v.map_or(0.0, JsonValue::number)
}

/// The items of an array (none when v is none or not an array)
fn items(v: J) -> impl Iterator<Item = J> {
    let n = if kind(v) == jv::ARRAY { len(v) } else { 0 };
    (0..n).map(move |i| item(v, i))
}

/// (gint) of a member's number
fn int_of(v: J) -> c_int {
    c_int_of(number(v))
}

/// (guint) of a number as x86-64 gcc converts it (through a 64-bit integer)
fn uint_of(v: J) -> c_uint {
    c_i64_of(number(v)) as c_uint
}

fn is_null(v: J) -> bool {
    let Some(x) = v else { return true };
    if x.kind() != jv::KEYWORD {
        return false;
    }
    matches!(x.string().as_deref(), Some(b"null") | Some(b"false"))
}

/// A capability: present and not null / false
fn provides(caps: J, key: &CStr) -> bool {
    !caps.is_null() && !is_null(member(caps, key))
}

/// What a server can do (its initialize answer)
#[derive(Clone, Debug, Default)]
pub struct LspCapabilities {
    pub utf8_positions: bool,
    pub definition: bool,
    pub declaration: bool,
    pub references: bool,
    pub hover: bool,
    pub document_symbol: bool,
    pub workspace_symbol: bool,
    pub signature_help: bool,
    pub completion: bool,
    pub rename: bool,
    pub prepare_rename: bool,
    pub formatting: bool,
    pub range_formatting: bool,
    pub code_action: bool,
    pub code_action_resolve: bool,
    pub execute_command: bool,
    pub signature_triggers: CString,
    pub completion_triggers: CString,
    pub server_name: Option<CString>,
    /// The members of capabilities named ...Provider, not null nor false
    providers: HashSet<Vec<u8>>,
}

impl LspCapabilities {
    /// Whether the server gives provider ("foldingRangeProvider"...)
    pub fn provides(&self, provider: &[u8]) -> bool {
        self.providers.contains(provider)
    }
}

/// The strings of an array appended to out (only those not in it yet when
/// dedup; an empty one is always "in it", as strstr() finds it)
fn append_triggers(out: &mut Vec<u8>, list: J, dedup: bool) {
    for item in items(list) {
        if let Some(t) = dup_string(item) {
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

/// The capabilities of an initialize result
pub fn lsp_parse_capabilities(result: J) -> LspCapabilities {
    let mut c = LspCapabilities::default();
    let caps = member(result, c"capabilities");
    c.utf8_positions = dup_member(caps, c"positionEncoding").as_deref() == Some(b"utf-8");
    c.definition = provides(caps, c"definitionProvider");
    c.declaration = provides(caps, c"declarationProvider");
    c.references = provides(caps, c"referencesProvider");
    c.hover = provides(caps, c"hoverProvider");
    c.document_symbol = provides(caps, c"documentSymbolProvider");
    c.workspace_symbol = provides(caps, c"workspaceSymbolProvider");
    c.signature_help = provides(caps, c"signatureHelpProvider");
    c.completion = provides(caps, c"completionProvider");
    c.rename = provides(caps, c"renameProvider");
    c.formatting = provides(caps, c"documentFormattingProvider");
    c.range_formatting = provides(caps, c"documentRangeFormattingProvider");
    c.code_action = provides(caps, c"codeActionProvider");
    let ca = member(caps, c"codeActionProvider");
    if !ca.is_null() && kind(ca) == jv::OBJECT {
        c.code_action_resolve = provides(ca, c"resolveProvider");
    }
    c.execute_command = provides(caps, c"executeCommandProvider");
    let ren = member(caps, c"renameProvider");
    if !ren.is_null() && kind(ren) == jv::OBJECT {
        c.prepare_rename = provides(ren, c"prepareProvider");
    }
    let mut triggers = Vec::new();
    let sig = member(caps, c"signatureHelpProvider");
    append_triggers(&mut triggers, member(sig, c"triggerCharacters"), false);
    append_triggers(&mut triggers, member(sig, c"retriggerCharacters"), true);
    c.signature_triggers = glib::cstring(&triggers);

    let mut comp_tr = Vec::new();
    let comp = member(caps, c"completionProvider");
    append_triggers(&mut comp_tr, member(comp, c"triggerCharacters"), true);
    c.completion_triggers = glib::cstring(&comp_tr);

    let info = member(result, c"serverInfo");
    c.server_name = member_c(info, c"name");

    let n = if !caps.is_null() && kind(caps) == jv::OBJECT { len(caps) } else { 0 };
    for i in 0..n {
        let member = item(caps, i);
        if let Some(key) = dup_key(member) {
            if key.ends_with(b"Provider") && !is_null(member) {
                c.providers.insert(key);
            }
        }
    }
    c
}

/// A place in a file
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspLocation {
    pub path: CString,
    pub line: c_int,
    pub column: c_int,
}

fn read_position(range: J) -> Option<(c_int, c_int)> {
    let start = member(range, c"start");
    if start.is_null() {
        return None;
    }
    let l = member(start, c"line");
    let c = member(start, c"character");
    if l.is_null() || c.is_null() {
        return None;
    }
    Some((int_of(l), int_of(c)))
}

fn add_location(out: &mut Vec<LspLocation>, item: J) {
    if item.is_null() || kind(item) != jv::OBJECT {
        return;
    }
    let link = !member(item, c"targetUri").is_null();
    let uri = dup_member(item, if link { c"targetUri" } else { c"uri" });
    let mut range = member(item, if link { c"targetSelectionRange" } else { c"range" });
    if range.is_null() && link {
        range = member(item, c"targetRange");
    }
    if let (Some(path), Some((line, column))) = (uri_path(uri), read_position(range)) {
        out.push(LspLocation { path: glib::cstring(&path), line, column });
    }
}

/// The locations of a definition, references... answer
pub fn lsp_parse_locations(result: J) -> Vec<LspLocation> {
    let mut out = Vec::new();
    if result.is_null() {
        return out;
    }
    if kind(result) == jv::ARRAY {
        for item in items(result) {
            add_location(&mut out, item);
        }
    } else {
        add_location(&mut out, result);
    }
    out
}

/// One MarkedString / MarkupContent as Markdown
fn marked_string(v: J) -> Option<Vec<u8>> {
    if v.is_null() {
        return None;
    }
    if kind(v) == jv::STRING {
        return dup_string(v);
    }
    if kind(v) != jv::OBJECT {
        return None;
    }
    let value = dup_member(v, c"value");
    match (dup_member(v, c"language"), value) {
        (Some(language), Some(value)) => {
            let mut s = b"```".to_vec();
            s.extend_from_slice(&language);
            s.push(b'\n');
            s.extend_from_slice(&value);
            s.extend_from_slice(b"\n```");
            Some(s)
        }
        (_, value) => value,
    }
}

/// g_strstrip()'s blanks (g_ascii_isspace: no \v)
fn is_blank(c: u8) -> bool {
    glib::is_space(c)
}

/// The Markdown of a hover answer, trimmed (None when empty)
pub fn lsp_parse_hover(result: J) -> Option<CString> {
    if is_null(result) {
        return None;
    }
    let contents = member(result, c"contents");
    if contents.is_null() {
        return None;
    }
    let s = if kind(contents) == jv::ARRAY {
        let mut s = Vec::new();
        for item in items(contents) {
            if let Some(part) = marked_string(item).filter(|p| !p.is_empty()) {
                if !s.is_empty() {
                    s.extend_from_slice(b"\n\n");
                }
                s.extend_from_slice(&part);
            }
        }
        s
    } else {
        marked_string(contents)?
    };
    // g_strstrip() in place: the result is the stripped text
    let start = s.iter().position(|&c| !is_blank(c)).unwrap_or(s.len());
    let end = s.iter().rposition(|&c| !is_blank(c)).map_or(start, |e| e + 1);
    (start < end).then(|| glib::cstring(&s[start..end]))
}

/// The active signature of a signatureHelp answer
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspSignature {
    pub label: CString,
    pub documentation: Option<CString>,
    /// The byte range of the active parameter in label, -1 when unknown
    pub param_start: c_int,
    pub param_end: c_int,
    /// How many signatures there are
    pub count: c_uint,
}

/// The active signature of a signatureHelp answer, None for none
pub fn lsp_parse_signature_help(result: J) -> Option<LspSignature> {
    if is_null(result) {
        return None;
    }
    let sigs = member(result, c"signatures");
    if sigs.is_null() || kind(sigs) != jv::ARRAY || len(sigs) == 0 {
        return None;
    }
    let n = len(sigs);
    let av = member(result, c"activeSignature");
    let mut active = if av.is_null() { 0 } else { uint_of(av) };
    if active >= n {
        active = 0;
    }
    let s = item(sigs, active);
    let mut sig = LspSignature {
        label: member_c(s, c"label").unwrap_or_default(),
        documentation: marked_string(member(s, c"documentation")).map(|d| glib::cstring(&d)),
        param_start: -1,
        param_end: -1,
        count: n,
    };
    let mut ap = member(s, c"activeParameter");
    if ap.is_null() || is_null(ap) {
        ap = member(result, c"activeParameter");
    }
    let params = member(s, c"parameters");
    if !ap.is_null() && !params.is_null() && kind(params) == jv::ARRAY {
        let index = uint_of(ap);
        if index < len(params) {
            let label = member(item(params, index), c"label");
            let text = sig.label.as_bytes();
            if !label.is_null() && kind(label) == jv::ARRAY && len(label) == 2 {
                // UTF-16 offsets
                sig.param_start = lsp_column_to_byte(text, int_of(item(label, 0)), false);
                sig.param_end = lsp_column_to_byte(text, int_of(item(label, 1)), false);
            } else if !label.is_null() && kind(label) == jv::STRING {
                let name = dup_string(label).unwrap_or_default();
                // Search after the opening parenthesis (the name may contain it)
                let from = text.iter().position(|&c| c == b'(').unwrap_or(0);
                if !name.is_empty() {
                    if let Some(hit) = text[from..].windows(name.len()).position(|w| w == &name[..]) {
                        sig.param_start = (from + hit) as c_int;
                        sig.param_end = sig.param_start + name.len() as c_int;
                    }
                }
            }
        }
    }
    Some(sig)
}

/// The CodeSymbolKind of an LSP SymbolKind
pub fn lsp_symbol_kind(kind: c_int) -> c_int {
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

/// A symbol of a document or of the workspace
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspSymbol {
    pub name: CString,
    pub detail: Option<CString>,
    pub container: Option<CString>,
    /// Of a workspace symbol (SymbolInformation)
    pub path: Option<CString>,
    pub kind: c_int,
    pub line: c_int,
    pub column: c_int,
}

fn add_symbols(out: &mut Vec<LspSymbol>, list: J, container: Option<&CString>) {
    for item in items(list) {
        let name = member_c(item, c"name");
        let k = member(item, c"kind");
        let kind = lsp_symbol_kind(if k.is_null() { 0 } else { int_of(k) });
        let detail = member_c(item, c"detail");
        let location = member(item, c"location");
        let (path, position, container) = if !location.is_null() {
            // SymbolInformation
            let path = uri_path(dup_member(location, c"uri")).map(|p| glib::cstring(&p));
            (path, read_position(member(location, c"range")), member_c(item, c"containerName"))
        } else {
            let mut range = member(item, c"selectionRange");
            if range.is_null() {
                range = member(item, c"range");
            }
            (None, read_position(range), container.cloned())
        };
        let (Some(name), Some((line, column))) = (name, position) else { continue };
        out.push(LspSymbol { name: name.clone(), detail, container, path, kind, line, column });
        add_symbols(out, member(item, c"children"), Some(&name));
    }
}

/// The symbols of a documentSymbol or workspace/symbol answer (children
/// after their parent, their container)
pub fn lsp_parse_symbols(result: J) -> Vec<LspSymbol> {
    let mut out = Vec::new();
    add_symbols(&mut out, result, None);
    out
}

/// A problem a server or checker reports
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspDiagnostic {
    pub line: c_int,
    pub column: c_int,
    pub end_line: c_int,
    pub end_column: c_int,
    pub severity: c_int,
    pub message: CString,
    pub source: Option<CString>,
}

/// The file and the diagnostics of a publishDiagnostics notification (None
/// without a file: URI)
pub fn lsp_parse_diagnostics(params: J) -> Option<(CString, Vec<LspDiagnostic>)> {
    if params.is_null() {
        return None;
    }
    let path = uri_path(dup_member(params, c"uri"))?;
    let mut out = Vec::new();
    for d in items(member(params, c"diagnostics")) {
        let range = member(d, c"range");
        let Some((line, column)) = read_position(range) else { continue };
        let end = member(range, c"end");
        let el = member(end, c"line");
        let ec = member(end, c"character");
        let sev = member(d, c"severity");
        let mut severity = if sev.is_null() { SEVERITY_ERROR } else { int_of(sev) };
        if !(SEVERITY_ERROR..=SEVERITY_HINT).contains(&severity) {
            severity = SEVERITY_ERROR;
        }
        out.push(LspDiagnostic {
            line,
            column,
            end_line: if el.is_null() { line } else { int_of(el) },
            end_column: if ec.is_null() { column } else { int_of(ec) },
            severity,
            message: member_c(d, c"message").unwrap_or_default(),
            source: member_c(d, c"source"),
        });
    }
    Some((glib::cstring(&path), out))
}

// --- Completion ---

/// A Range's four numbers
fn read_range(range: J) -> Option<[c_int; 4]> {
    if range.is_null() || kind(range) != jv::OBJECT {
        return None;
    }
    let start = member(range, c"start");
    let end = member(range, c"end");
    if start.is_null() || end.is_null() {
        return None;
    }
    let v = [
        member(start, c"line"),
        member(start, c"character"),
        member(end, c"line"),
        member(end, c"character"),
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

/// A completion
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspCompletionItem {
    pub label: CString,
    pub detail: Option<CString>,
    pub documentation: Option<CString>,
    pub insert_text: Option<CString>,
    pub filter_text: Option<CString>,
    pub sort_text: Option<CString>,
    pub kind: c_int,
    pub has_edit: bool,
    pub edit_start_line: c_int,
    pub edit_start_col: c_int,
    pub edit_end_line: c_int,
    pub edit_end_col: c_int,
    pub edit_text: Option<CString>,
}

/// The completions of an answer
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspCompletionList {
    pub items: Vec<LspCompletionItem>,
    pub incomplete: bool,
}

/// The completions of a completion answer
pub fn lsp_parse_completions(result: J) -> LspCompletionList {
    let mut out = LspCompletionList::default();
    if is_null(result) {
        return out;
    }
    let arr = if kind(result) == jv::ARRAY {
        result
    } else if kind(result) == jv::OBJECT {
        out.incomplete = provides(result, c"isIncomplete");
        member(result, c"items")
    } else {
        None
    };
    if arr.is_null() || kind(arr) != jv::ARRAY {
        return out;
    }
    for obj in items(arr) {
        if obj.is_null() || kind(obj) != jv::OBJECT {
            continue;
        }
        let Some(label) = member_c(obj, c"label").filter(|l| !l.is_empty()) else { continue };
        let k = member(obj, c"kind");
        let mut it = LspCompletionItem {
            label,
            detail: member_c(obj, c"detail"),
            documentation: marked_string(member(obj, c"documentation")).map(|d| glib::cstring(&d)),
            insert_text: member_c(obj, c"insertText"),
            filter_text: member_c(obj, c"filterText"),
            sort_text: member_c(obj, c"sortText"),
            kind: completion_kind(if k.is_null() { 0 } else { int_of(k) }),
            ..LspCompletionItem::default()
        };
        let te = member(obj, c"textEdit");
        if !te.is_null() && kind(te) == jv::OBJECT {
            let mut rng = member(te, c"range");
            if rng.is_null() {
                rng = member(te, c"insert"); // InsertReplaceEdit
            }
            if let Some(nt) = member_c(te, c"newText") {
                if let Some([sl, sc, el, ec]) = read_range(rng) {
                    it.edit_start_line = sl;
                    it.edit_start_col = sc;
                    it.edit_end_line = el;
                    it.edit_end_col = ec;
                    it.has_edit = true;
                    it.edit_text = Some(nt);
                }
            }
        }
        out.items.push(it);
    }
    out
}

// --- Rename & WorkspaceEdit ---

/// A replacement of a range of a text
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspTextEdit {
    pub start_line: c_int,
    pub start_col: c_int,
    pub end_line: c_int,
    pub end_col: c_int,
    pub new_text: CString,
}

/// The edits of one file
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspFileEdits {
    pub path: CString,
    pub edits: Vec<LspTextEdit>,
}

/// The edits of a rename or a code action, file by file
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspWorkspaceEdit {
    pub files: Vec<LspFileEdits>,
}

/// The answer of prepareRename: whether the rename can go on, the range of
/// the name (-1 when the server did not give it) and its placeholder
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspPrepareRename {
    pub ok: bool,
    pub start_line: c_int,
    pub start_col: c_int,
    pub end_line: c_int,
    pub end_col: c_int,
    pub placeholder: Option<CString>,
}

/// The answer of prepareRename
pub fn lsp_parse_prepare_rename(result: J) -> LspPrepareRename {
    let with = |ok: bool, v: [c_int; 4], placeholder: Option<CString>| LspPrepareRename {
        ok,
        start_line: v[0],
        start_col: v[1],
        end_line: v[2],
        end_col: v[3],
        placeholder,
    };
    if is_null(result) || kind(result) != jv::OBJECT {
        return with(false, [-1; 4], None);
    }
    let rng = member(result, c"range");
    if !rng.is_null() {
        return match read_range(rng) {
            Some(v) => with(true, v, member_c(result, c"placeholder")),
            None => with(false, [-1; 4], None),
        };
    }
    if let Some(v) = read_range(result) {
        return with(true, v, None);
    }
    with(provides(result, c"defaultBehavior"), [-1; 4], None)
}

fn append_edits_for_path(ws: &mut LspWorkspaceEdit, path: &[u8], arr: J) {
    if arr.is_null() || kind(arr) != jv::ARRAY {
        return;
    }
    if len(arr) == 0 {
        return;
    }
    let path = glib::cstring(path);
    let index = match ws.files.iter().position(|f| f.path == path) {
        Some(i) => i,
        None => {
            ws.files.push(LspFileEdits { path, edits: Vec::new() });
            ws.files.len() - 1
        }
    };
    let fe = &mut ws.files[index];
    for item in items(arr) {
        if item.is_null() || kind(item) != jv::OBJECT {
            continue;
        }
        let Some([sl, sc, el, ec]) = read_range(member(item, c"range")) else { continue };
        let new_text = member_c(item, c"newText").unwrap_or_default();
        fe.edits.push(LspTextEdit { start_line: sl, start_col: sc, end_line: el, end_col: ec, new_text });
    }
}

/// The path of a file URI, appended edits from arr
fn append_uri_edits(ws: &mut LspWorkspaceEdit, uri: Option<Vec<u8>>, arr: J) {
    if let Some(path) = uri_path(uri) {
        append_edits_for_path(ws, &path, arr);
    }
}

/// The edits of a WorkspaceEdit, None when it has none
pub fn lsp_parse_workspace_edit(result: J) -> Option<LspWorkspaceEdit> {
    if is_null(result) || kind(result) != jv::OBJECT {
        return None;
    }
    let mut ws = LspWorkspaceEdit::default();
    // Prefer documentChanges when present (per LSP spec), else changes
    let doc_changes = member(result, c"documentChanges");
    if !doc_changes.is_null() && kind(doc_changes) == jv::ARRAY {
        for entry in items(doc_changes) {
            if entry.is_null() || kind(entry) != jv::OBJECT {
                continue;
            }
            let td = member(entry, c"textDocument");
            let edits = member(entry, c"edits");
            if td.is_null() || edits.is_null() {
                continue;
            }
            append_uri_edits(&mut ws, dup_member(td, c"uri"), edits);
        }
    } else {
        let changes = member(result, c"changes");
        if !changes.is_null() && kind(changes) == jv::OBJECT {
            for i in 0..len(changes) {
                let arr = item(changes, i);
                append_uri_edits(&mut ws, dup_key(arr), arr);
            }
        }
    }
    (!ws.files.is_empty()).then_some(ws)
}
