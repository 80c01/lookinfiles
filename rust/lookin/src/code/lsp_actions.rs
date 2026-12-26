//! The LSP messages of formatting and code actions (code/lsp_actions.rs)
#![forbid(unsafe_code)]

use crate::code::lsp_protocol::{
    self, lsp_parse_workspace_edit, lsp_path_to_uri, LspDiagnostic, LspTextEdit, LspWorkspaceEdit,
};
use crate::formats::json_view::{self as jv, JsonValue};
use crate::glib;

/// A code action of a server: its edit, its command, or both
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LspCodeAction {
    pub title: String,
    pub kind: Option<String>,
    pub preferred: bool,
    /// Why it cannot be applied ("" when the server gave no reason)
    pub disabled: Option<String>,
    pub edit: Option<LspWorkspaceEdit>,
    pub command: Option<String>,
    /// The JSON array of the command's arguments
    pub arguments: Option<String>,
    /// The action as the server sent it (for codeAction/resolve)
    pub json: String,
}

// --- Parameters ---

fn append_document(s: &mut Vec<u8>, path: &[u8]) {
    let uri = lsp_path_to_uri(path).unwrap_or_default();
    s.extend_from_slice(b"\"textDocument\":{\"uri\":");
    lsp_protocol::json_string(s, &uri);
    s.push(b'}');
}

fn append_range(s: &mut Vec<u8>, sl: i32, sc: i32, el: i32, ec: i32) {
    s.extend(
        format!(
            "\"range\":{{\"start\":{{\"line\":{},\"character\":{}}},\"end\":{{\"line\":{},\"character\":{}}}}}",
            sl.max(0),
            sc.max(0),
            el.max(0),
            ec.max(0)
        )
        .bytes(),
    );
}

fn append_options(s: &mut Vec<u8>, tab_size: i32, insert_spaces: bool) {
    let tab = if tab_size > 0 { tab_size } else { 4 };
    let spaces = if insert_spaces { "true" } else { "false" };
    s.extend(format!("\"options\":{{\"tabSize\":{tab},\"insertSpaces\":{spaces},\"trimTrailingWhitespace\":true,\"insertFinalNewline\":true}}").bytes());
}

/// The parameters of textDocument/formatting
pub fn lsp_params_formatting(path: &[u8], tab_size: i32, insert_spaces: bool) -> Vec<u8> {
    let mut s = b"{".to_vec();
    append_document(&mut s, path);
    s.push(b',');
    append_options(&mut s, tab_size, insert_spaces);
    s.push(b'}');
    s
}

/// The parameters of textDocument/rangeFormatting
#[allow(clippy::too_many_arguments)]
pub fn lsp_params_range_formatting(
    path: &[u8],
    start_line: i32,
    start_col: i32,
    end_line: i32,
    end_col: i32,
    tab_size: i32,
    insert_spaces: bool,
) -> Vec<u8> {
    let mut s = b"{".to_vec();
    append_document(&mut s, path);
    s.push(b',');
    append_range(&mut s, start_line, start_col, end_line, end_col);
    s.push(b',');
    append_options(&mut s, tab_size, insert_spaces);
    s.push(b'}');
    s
}

/// The parameters of textDocument/codeAction, with the diagnostics of the
/// range (server columns)
pub fn lsp_params_code_action(
    path: &[u8],
    start_line: i32,
    start_col: i32,
    end_line: i32,
    end_col: i32,
    diagnostics: &[LspDiagnostic],
) -> Vec<u8> {
    let mut s = b"{".to_vec();
    append_document(&mut s, path);
    s.push(b',');
    append_range(&mut s, start_line, start_col, end_line, end_col);
    s.extend_from_slice(b",\"context\":{\"diagnostics\":[");
    for (i, d) in diagnostics.iter().enumerate() {
        if i > 0 {
            s.push(b',');
        }
        s.push(b'{');
        append_range(&mut s, d.line, d.column, d.end_line, d.end_column);
        s.extend(format!(",\"severity\":{},\"message\":", d.severity as i32).bytes());
        lsp_protocol::json_string(&mut s, d.message.as_bytes());
        if let Some(source) = &d.source {
            s.extend_from_slice(b",\"source\":");
            lsp_protocol::json_string(&mut s, source.as_bytes());
        }
        s.push(b'}');
    }
    s.extend_from_slice(b"]}}");
    s
}

/// The parameters of workspace/executeCommand (arguments: a JSON array, or
/// none)
pub fn lsp_params_execute_command(command: &[u8], arguments: Option<&[u8]>) -> Vec<u8> {
    let mut s = b"{\"command\":".to_vec();
    lsp_protocol::json_string(&mut s, glib::until_nul(command));
    if let Some(args) = arguments.map(glib::until_nul).filter(|a| a.first() == Some(&b'[')) {
        s.extend_from_slice(b",\"arguments\":");
        s.extend_from_slice(args);
    }
    s.push(b'}');
    s
}

// --- Results ---

type J<'a> = Option<&'a JsonValue>;

fn is_type(v: J, ty: i32) -> bool {
    v.is_some_and(|v| v.kind() == ty)
}

fn get<'a>(obj: J<'a>, key: &[u8]) -> J<'a> {
    obj.and_then(|o| o.get(key))
}

/// The string member key of obj (up to a NUL), or None
fn dup_string(obj: J, key: &[u8]) -> Option<String> {
    match get(obj, key) {
        Some(v) if v.kind() == jv::STRING => v.string().map(|s| glib::lossy(&s)),
        _ => None,
    }
}

fn is_true(v: J) -> bool {
    is_type(v, jv::KEYWORD) && v.and_then(JsonValue::string).as_deref() == Some(b"true")
}

fn read_position(pos: J) -> Option<(i32, i32)> {
    let (l, c) = (get(pos, b"line")?, get(pos, b"character")?);
    if l.kind() != jv::NUMBER || c.kind() != jv::NUMBER {
        return None;
    }
    Some((glib::c_int_of(l.number()), glib::c_int_of(c.number())))
}

/// The edits of a formatting answer, None when it is no array
pub fn lsp_parse_text_edits(result: Option<&JsonValue>) -> Option<Vec<LspTextEdit>> {
    let result = result.filter(|r| r.kind() == jv::ARRAY)?;
    let mut out = Vec::new();
    for i in 0..result.len() {
        let item = result.item(i);
        let Some(range) = get(item, b"range") else { continue };
        let (Some((sl, sc)), Some((el, ec))) = (read_position(range.get(b"start")), read_position(range.get(b"end")))
        else {
            continue;
        };
        let new_text = dup_string(item, b"newText").unwrap_or_default();
        out.push(LspTextEdit { start_line: sl, start_col: sc, end_line: el, end_col: ec, new_text });
    }
    Some(out)
}

impl LspCodeAction {
    /// A Command ({title, command, arguments}) into action
    fn read_command(&mut self, cmd: J) {
        let Some(name) = dup_string(cmd, b"command") else { return };
        self.command = Some(name);
        let args = get(cmd, b"arguments").filter(|v| v.kind() == jv::ARRAY);
        self.arguments = args.map(|v| glib::lossy(&v.to_json()));
    }
}

/// A code action (or a bare Command), None without a title
pub fn lsp_parse_code_action(item: Option<&JsonValue>) -> Option<LspCodeAction> {
    let obj = item.filter(|i| i.kind() == jv::OBJECT)?;
    let item = Some(obj);
    let title = dup_string(item, b"title")?;
    let mut a = LspCodeAction { title, json: glib::lossy(&obj.to_json()), ..LspCodeAction::default() };
    let command = get(item, b"command");
    if is_type(command, jv::STRING) {
        // A bare Command
        a.read_command(item);
        return Some(a);
    }
    a.kind = dup_string(item, b"kind");
    a.preferred = is_true(get(item, b"isPreferred"));
    let disabled = get(item, b"disabled");
    if is_type(disabled, jv::OBJECT) {
        a.disabled = Some(dup_string(disabled, b"reason").unwrap_or_default());
    }
    a.edit = lsp_parse_workspace_edit(get(item, b"edit"));
    if is_type(command, jv::OBJECT) {
        a.read_command(command);
    }
    Some(a)
}

impl LspCodeAction {
    /// The group of an action in the list: preferred, quick fix, other, disabled
    fn rank(&self) -> usize {
        if self.disabled.is_some() {
            return 3;
        }
        if self.preferred {
            return 0;
        }
        match self.kind.as_ref().map(|k| k.as_bytes()) {
            Some(k) if k == b"quickfix" || k.starts_with(b"quickfix.") => 1,
            _ => 2,
        }
    }
}

/// The code actions of an answer, sorted (preferred, quick fixes, the
/// rest, disabled last); None for none
pub fn lsp_parse_code_actions(result: Option<&JsonValue>) -> Option<Vec<LspCodeAction>> {
    let result = result.filter(|r| r.kind() == jv::ARRAY)?;
    let mut groups: [Vec<LspCodeAction>; 4] = Default::default();
    for i in 0..result.len() {
        if let Some(a) = lsp_parse_code_action(result.item(i)) {
            groups[a.rank()].push(a);
        }
    }
    let all: Vec<LspCodeAction> = groups.concat();
    (!all.is_empty()).then_some(all)
}

/// The edit of a workspace/applyEdit request
pub fn lsp_parse_apply_edit(params: Option<&JsonValue>) -> Option<LspWorkspaceEdit> {
    if is_type(params, jv::OBJECT) {
        lsp_parse_workspace_edit(get(params, b"edit"))
    } else {
        None
    }
}
