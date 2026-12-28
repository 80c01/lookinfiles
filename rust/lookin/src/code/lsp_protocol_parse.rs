//! The results of language servers (part of lsp_protocol.rs):
//! capabilities, locations, hover, signature help, symbols, diagnostics,
//! completions, rename and workspace edits.
#![forbid(unsafe_code)]

use super::{lsp_column_to_byte, lsp_uri_to_path, member_string};
use crate::code::code_symbol::SymbolKind;
use crate::code::lsp_protocol::Severity;
use crate::formats::json_view::{self as jv, JsonValue};
use crate::glib::{self, c_i64_of, c_int_of};
use std::collections::HashSet;

// LspSeverity

/// A value of the message, or none
type J<'a> = Option<&'a JsonValue>;

/// "No such value"
trait Absent {
    fn is_null(&self) -> bool;
}

impl Absent for J<'_> {
    fn is_null(&self) -> bool {
        self.is_none()
    }
}

/// The kind of a value (KEYWORD for none)
fn kind(v: J) -> i32 {
    v.map_or(jv::KEYWORD, JsonValue::kind)
}

/// The member key of v (none for none or not an object)
fn member<'a>(v: J<'a>, key: &str) -> J<'a> {
    v.and_then(|v| v.get(key.as_bytes()))
}

/// Members of an object, items of an array (0 for none or a scalar)
fn len(v: J) -> u32 {
    v.map_or(0, |v| v.len() as u32)
}

fn item(v: J, i: u32) -> J {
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
fn dup_member(obj: J, key: &str) -> Option<Vec<u8>> {
    member_string(obj, key.as_bytes())
}

/// A member of obj as a C string (None for objects, arrays and null)
fn member_c(obj: J, key: &str) -> Option<String> {
    dup_member(obj, key).map(|s| glib::lossy(&s))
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
fn int_of(v: J) -> i32 {
    c_int_of(number(v))
}

/// (guint) of a number as x86-64 gcc converts it (through a 64-bit integer)
fn uint_of(v: J) -> u32 {
    c_i64_of(number(v)) as u32
}

fn is_null(v: J) -> bool {
    let Some(x) = v else { return true };
    if x.kind() != jv::KEYWORD {
        return false;
    }
    matches!(x.string().as_deref(), Some(b"null") | Some(b"false"))
}

/// A capability: present and not null / false
fn provides(caps: J, key: &str) -> bool {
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
    pub signature_triggers: String,
    pub completion_triggers: String,
    pub server_name: Option<String>,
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
    let caps = member(result, "capabilities");
    c.utf8_positions = dup_member(caps, "positionEncoding").as_deref() == Some(b"utf-8");
    c.definition = provides(caps, "definitionProvider");
    c.declaration = provides(caps, "declarationProvider");
    c.references = provides(caps, "referencesProvider");
    c.hover = provides(caps, "hoverProvider");
    c.document_symbol = provides(caps, "documentSymbolProvider");
    c.workspace_symbol = provides(caps, "workspaceSymbolProvider");
    c.signature_help = provides(caps, "signatureHelpProvider");
    c.completion = provides(caps, "completionProvider");
    c.rename = provides(caps, "renameProvider");
    c.formatting = provides(caps, "documentFormattingProvider");
    c.range_formatting = provides(caps, "documentRangeFormattingProvider");
    c.code_action = provides(caps, "codeActionProvider");
    let ca = member(caps, "codeActionProvider");
    if !ca.is_null() && kind(ca) == jv::OBJECT {
        c.code_action_resolve = provides(ca, "resolveProvider");
    }
    c.execute_command = provides(caps, "executeCommandProvider");
    let ren = member(caps, "renameProvider");
    if !ren.is_null() && kind(ren) == jv::OBJECT {
        c.prepare_rename = provides(ren, "prepareProvider");
    }
    let mut triggers = Vec::new();
    let sig = member(caps, "signatureHelpProvider");
    append_triggers(&mut triggers, member(sig, "triggerCharacters"), false);
    append_triggers(&mut triggers, member(sig, "retriggerCharacters"), true);
    c.signature_triggers = glib::lossy(&triggers);

    let mut comp_tr = Vec::new();
    let comp = member(caps, "completionProvider");
    append_triggers(&mut comp_tr, member(comp, "triggerCharacters"), true);
    c.completion_triggers = glib::lossy(&comp_tr);

    let info = member(result, "serverInfo");
    c.server_name = member_c(info, "name");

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
    pub path: Vec<u8>,
    pub line: i32,
    pub column: i32,
}

fn read_position(range: J) -> Option<(i32, i32)> {
    let start = member(range, "start");
    if start.is_null() {
        return None;
    }
    let l = member(start, "line");
    let c = member(start, "character");
    if l.is_null() || c.is_null() {
        return None;
    }
    Some((int_of(l), int_of(c)))
}

fn add_location(out: &mut Vec<LspLocation>, item: J) {
    if item.is_null() || kind(item) != jv::OBJECT {
        return;
    }
    let link = !member(item, "targetUri").is_null();
    let uri = dup_member(item, if link { "targetUri" } else { "uri" });
    let mut range = member(item, if link { "targetSelectionRange" } else { "range" });
    if range.is_null() && link {
        range = member(item, "targetRange");
    }
    if let (Some(path), Some((line, column))) = (uri_path(uri), read_position(range)) {
        out.push(LspLocation { path: path.clone(), line, column });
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
    let value = dup_member(v, "value");
    match (dup_member(v, "language"), value) {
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
pub fn lsp_parse_hover(result: J) -> Option<String> {
    if is_null(result) {
        return None;
    }
    let contents = member(result, "contents");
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
    (start < end).then(|| glib::lossy(&s[start..end]))
}

/// The active signature of a signatureHelp answer
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspSignature {
    pub label: String,
    pub documentation: Option<String>,
    /// The byte range of the active parameter in label, -1 when unknown
    pub param_start: i32,
    pub param_end: i32,
    /// How many signatures there are
    pub count: u32,
}

/// The active signature of a signatureHelp answer, None for none
pub fn lsp_parse_signature_help(result: J) -> Option<LspSignature> {
    if is_null(result) {
        return None;
    }
    let sigs = member(result, "signatures");
    if sigs.is_null() || kind(sigs) != jv::ARRAY || len(sigs) == 0 {
        return None;
    }
    let n = len(sigs);
    let av = member(result, "activeSignature");
    let mut active = if av.is_null() { 0 } else { uint_of(av) };
    if active >= n {
        active = 0;
    }
    let s = item(sigs, active);
    let mut sig = LspSignature {
        label: member_c(s, "label").unwrap_or_default(),
        documentation: marked_string(member(s, "documentation")).map(|d| glib::lossy(&d)),
        param_start: -1,
        param_end: -1,
        count: n,
    };
    let mut ap = member(s, "activeParameter");
    if ap.is_null() || is_null(ap) {
        ap = member(result, "activeParameter");
    }
    let params = member(s, "parameters");
    if !ap.is_null() && !params.is_null() && kind(params) == jv::ARRAY {
        let index = uint_of(ap);
        if index < len(params) {
            let label = member(item(params, index), "label");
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
                        sig.param_start = (from + hit) as i32;
                        sig.param_end = sig.param_start + name.len() as i32;
                    }
                }
            }
        }
    }
    Some(sig)
}

/// The SymbolKind of an LSP SymbolKind
pub fn lsp_symbol_kind(kind: i32) -> SymbolKind {
    match kind {
        2..=4 => SymbolKind::Module,      // module, namespace, package
        5 | 11 => SymbolKind::Class,      // class, interface
        6 | 9 => SymbolKind::Method,      // method, constructor
        7 | 8 => SymbolKind::Field,       // property, field
        10 | 23 | 26 => SymbolKind::Type, // enum, struct, type parameter
        12 => SymbolKind::Function,       // function
        14 | 22 => SymbolKind::Constant,  // constant, enum member
        _ => SymbolKind::Variable,        // variable and the rest
    }
}

/// A symbol of a document or of the workspace
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspSymbol {
    pub name: String,
    pub detail: Option<String>,
    pub container: Option<String>,
    /// Of a workspace symbol (SymbolInformation)
    pub path: Option<Vec<u8>>,
    pub kind: SymbolKind,
    pub line: i32,
    pub column: i32,
}

fn add_symbols(out: &mut Vec<LspSymbol>, list: J, container: Option<&String>) {
    for item in items(list) {
        let name = member_c(item, "name");
        let k = member(item, "kind");
        let kind = lsp_symbol_kind(if k.is_null() { 0 } else { int_of(k) });
        let detail = member_c(item, "detail");
        let location = member(item, "location");
        let (path, position, container) = if !location.is_null() {
            // SymbolInformation
            let path = uri_path(dup_member(location, "uri"));
            (path, read_position(member(location, "range")), member_c(item, "containerName"))
        } else {
            let mut range = member(item, "selectionRange");
            if range.is_null() {
                range = member(item, "range");
            }
            (None, read_position(range), container.cloned())
        };
        let (Some(name), Some((line, column))) = (name, position) else { continue };
        out.push(LspSymbol { name: name.clone(), detail, container, path, kind, line, column });
        add_symbols(out, member(item, "children"), Some(&name));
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
    pub line: i32,
    pub column: i32,
    pub end_line: i32,
    pub end_column: i32,
    pub severity: Severity,
    pub message: String,
    pub source: Option<String>,
}

/// The file and the diagnostics of a publishDiagnostics notification (None
/// without a file: URI)
pub fn lsp_parse_diagnostics(params: J) -> Option<(Vec<u8>, Vec<LspDiagnostic>)> {
    if params.is_null() {
        return None;
    }
    let path = uri_path(dup_member(params, "uri"))?;
    let mut out = Vec::new();
    for d in items(member(params, "diagnostics")) {
        let range = member(d, "range");
        let Some((line, column)) = read_position(range) else { continue };
        let end = member(range, "end");
        let el = member(end, "line");
        let ec = member(end, "character");
        let sev = member(d, "severity");
        let severity = match int_of(sev) {
            2 => Severity::Warning,
            3 => Severity::Info,
            4 => Severity::Hint,
            _ => Severity::Error,
        };
        out.push(LspDiagnostic {
            line,
            column,
            end_line: if el.is_null() { line } else { int_of(el) },
            end_column: if ec.is_null() { column } else { int_of(ec) },
            severity,
            message: member_c(d, "message").unwrap_or_default(),
            source: member_c(d, "source"),
        });
    }
    Some((path, out))
}

// --- Completion ---

/// A Range's four numbers
fn read_range(range: J) -> Option<[i32; 4]> {
    if range.is_null() || kind(range) != jv::OBJECT {
        return None;
    }
    let start = member(range, "start");
    let end = member(range, "end");
    if start.is_null() || end.is_null() {
        return None;
    }
    let v = [member(start, "line"), member(start, "character"), member(end, "line"), member(end, "character")];
    if v.iter().any(|p| p.is_null()) {
        return None;
    }
    Some(v.map(|p| int_of(p)))
}

/// SymbolKind of an LSP CompletionItemKind
fn completion_kind(k: i32) -> SymbolKind {
    match k {
        2 | 4 => SymbolKind::Method,          // Method, Constructor
        3 => SymbolKind::Function,            // Function
        5 | 10 => SymbolKind::Field,          // Field, Property
        6 => SymbolKind::Variable,            // Variable
        7 => SymbolKind::Class,               // Class
        8 | 13 | 22 | 25 => SymbolKind::Type, // Interface, Enum, Struct, TypeParameter
        9 => SymbolKind::Module,              // Module
        20 | 21 => SymbolKind::Constant,      // EnumMember, Constant
        14 | 15 => SymbolKind::Macro,         // Keyword, Snippet
        _ => SymbolKind::Variable,
    }
}

/// A completion
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspCompletionItem {
    pub label: String,
    pub detail: Option<String>,
    pub documentation: Option<String>,
    pub insert_text: Option<String>,
    pub filter_text: Option<String>,
    pub sort_text: Option<String>,
    pub kind: SymbolKind,
    pub has_edit: bool,
    pub edit_start_line: i32,
    pub edit_start_col: i32,
    pub edit_end_line: i32,
    pub edit_end_col: i32,
    pub edit_text: Option<String>,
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
        out.incomplete = provides(result, "isIncomplete");
        member(result, "items")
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
        let Some(label) = member_c(obj, "label").filter(|l| !l.is_empty()) else { continue };
        let k = member(obj, "kind");
        let mut it = LspCompletionItem {
            label,
            detail: member_c(obj, "detail"),
            documentation: marked_string(member(obj, "documentation")).map(|d| glib::lossy(&d)),
            insert_text: member_c(obj, "insertText"),
            filter_text: member_c(obj, "filterText"),
            sort_text: member_c(obj, "sortText"),
            kind: completion_kind(if k.is_null() { 0 } else { int_of(k) }),
            ..LspCompletionItem::default()
        };
        let te = member(obj, "textEdit");
        if !te.is_null() && kind(te) == jv::OBJECT {
            let mut rng = member(te, "range");
            if rng.is_null() {
                rng = member(te, "insert"); // InsertReplaceEdit
            }
            if let Some(nt) = member_c(te, "newText") {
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
    pub start_line: i32,
    pub start_col: i32,
    pub end_line: i32,
    pub end_col: i32,
    pub new_text: String,
}

/// The edits of one file
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspFileEdits {
    pub path: Vec<u8>,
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
    pub start_line: i32,
    pub start_col: i32,
    pub end_line: i32,
    pub end_col: i32,
    pub placeholder: Option<String>,
}

/// The answer of prepareRename
pub fn lsp_parse_prepare_rename(result: J) -> LspPrepareRename {
    let with = |ok: bool, v: [i32; 4], placeholder: Option<String>| LspPrepareRename {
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
    let rng = member(result, "range");
    if !rng.is_null() {
        return match read_range(rng) {
            Some(v) => with(true, v, member_c(result, "placeholder")),
            None => with(false, [-1; 4], None),
        };
    }
    if let Some(v) = read_range(result) {
        return with(true, v, None);
    }
    with(provides(result, "defaultBehavior"), [-1; 4], None)
}

impl LspWorkspaceEdit {
    /// Every file is below dir, its ".." resolved
    pub fn inside(&self, dir: &[u8]) -> bool {
        let dir = glib::path_from_bytes(&glib::canonicalize_filename(dir, None));
        self.files.iter().all(|f| {
            let path = glib::path_from_bytes(&glib::canonicalize_filename(&f.path, None));
            path != dir && path.starts_with(&dir)
        })
    }

    fn append_edits_for_path(&mut self, path: &[u8], arr: J) {
        if arr.is_null() || kind(arr) != jv::ARRAY {
            return;
        }
        if len(arr) == 0 {
            return;
        }
        let path = path.to_vec();
        let index = match self.files.iter().position(|f| f.path == path) {
            Some(i) => i,
            None => {
                self.files.push(LspFileEdits { path, edits: Vec::new() });
                self.files.len() - 1
            }
        };
        let fe = &mut self.files[index];
        for item in items(arr) {
            if item.is_null() || kind(item) != jv::OBJECT {
                continue;
            }
            let Some([sl, sc, el, ec]) = read_range(member(item, "range")) else { continue };
            let new_text = member_c(item, "newText").unwrap_or_default();
            fe.edits.push(LspTextEdit { start_line: sl, start_col: sc, end_line: el, end_col: ec, new_text });
        }
    }

    /// The path of a file URI, appended edits from arr
    fn append_uri_edits(&mut self, uri: Option<Vec<u8>>, arr: J) {
        if let Some(path) = uri_path(uri) {
            self.append_edits_for_path(&path, arr);
        }
    }
}

/// The edits of a WorkspaceEdit, None when it has none
pub fn lsp_parse_workspace_edit(result: J) -> Option<LspWorkspaceEdit> {
    if is_null(result) || kind(result) != jv::OBJECT {
        return None;
    }
    let mut ws = LspWorkspaceEdit::default();
    // Prefer documentChanges when present (per LSP spec), else changes
    let doc_changes = member(result, "documentChanges");
    if !doc_changes.is_null() && kind(doc_changes) == jv::ARRAY {
        for entry in items(doc_changes) {
            if entry.is_null() || kind(entry) != jv::OBJECT {
                continue;
            }
            let td = member(entry, "textDocument");
            let edits = member(entry, "edits");
            if td.is_null() || edits.is_null() {
                continue;
            }
            ws.append_uri_edits(dup_member(td, "uri"), edits);
        }
    } else {
        let changes = member(result, "changes");
        if !changes.is_null() && kind(changes) == jv::OBJECT {
            for i in 0..len(changes) {
                let arr = item(changes, i);
                ws.append_uri_edits(dup_key(arr), arr);
            }
        }
    }
    (!ws.files.is_empty()).then_some(ws)
}
