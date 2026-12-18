//! The LSP messages of formatting and code actions (code/lsp_actions.rs)

use crate::code::lsp_protocol::lsp_parse_workspace_edit;
use crate::formats::json_view::{self as jv, JsonValue};
use crate::glib::{self, cstr, strdup, Gboolean, GPtrArray};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;
use crate::code::lsp_protocol::{lsp_json_append_string, lsp_path_to_uri, lsp_text_edit_free, lsp_workspace_edit_free};

/// LspCodeAction
#[repr(C)]
pub struct LspCodeAction {
    pub(crate) title: *mut c_char,
    pub(crate) kind: *mut c_char,
    pub(crate) preferred: Gboolean,
    pub(crate) disabled: *mut c_char,
    pub(crate) edit: *mut c_void,
    pub(crate) command: *mut c_char,
    pub(crate) arguments: *mut c_char,
    pub(crate) json: *mut c_char,
}

/// LspDiagnostic (code/lsp_protocol.rs)
#[repr(C)]
struct LspDiagnostic {
    line: c_int,
    column: c_int,
    end_line: c_int,
    end_column: c_int,
    severity: c_int,
    message: *mut c_char,
    source: *mut c_char,
}

/// LspTextEdit (code/lsp_protocol.rs)
#[repr(C)]
struct LspTextEdit {
    start_line: c_int,
    start_col: c_int,
    end_line: c_int,
    end_col: c_int,
    new_text: *mut c_char,
}

/// s as a JSON string (lsp_json_append_string())
fn json_string(s: *const c_char) -> Vec<u8> {
    // SAFETY: a new GString, s a C string
    unsafe {
        let g = glib::g_string_new(c"".as_ptr());
        lsp_json_append_string(g, s);
        glib::take(glib::g_string_free(g, 0)).unwrap_or_default()
    }
}

/// # Safety
/// `action` is NULL or an action of this module.
pub unsafe extern "C" fn lsp_code_action_free(action: *mut LspCodeAction) {
    let Some(a) = action.as_ref() else { return };
    for p in [a.title, a.kind, a.disabled] {
        glib::g_free(p.cast());
    }
    lsp_workspace_edit_free(a.edit.cast());
    for p in [a.command, a.arguments, a.json] {
        glib::g_free(p.cast());
    }
    glib::g_free(action.cast());
}

// --- Parameters ---

unsafe fn append_document(s: &mut Vec<u8>, path: *const c_char) {
    let uri = lsp_path_to_uri(path);
    s.extend_from_slice(b"\"textDocument\":{\"uri\":");
    s.extend(json_string(if uri.is_null() { c"".as_ptr() } else { uri }));
    s.push(b'}');
    glib::g_free(uri.cast());
}

fn append_range(s: &mut Vec<u8>, sl: c_int, sc: c_int, el: c_int, ec: c_int) {
    s.extend(format!("\"range\":{{\"start\":{{\"line\":{},\"character\":{}}},\"end\":{{\"line\":{},\"character\":{}}}}}", sl.max(0), sc.max(0), el.max(0), ec.max(0)).bytes());
}

fn append_options(s: &mut Vec<u8>, tab_size: c_int, insert_spaces: Gboolean) {
    let tab = if tab_size > 0 { tab_size } else { 4 };
    let spaces = if insert_spaces != 0 { "true" } else { "false" };
    s.extend(format!("\"options\":{{\"tabSize\":{tab},\"insertSpaces\":{spaces},\"trimTrailingWhitespace\":true,\"insertFinalNewline\":true}}").bytes());
}

/// # Safety
/// `path` is a C string.
pub unsafe extern "C" fn lsp_params_formatting(path: *const c_char, tab_size: c_int, insert_spaces: Gboolean) -> *mut c_char {
    let mut s = b"{".to_vec();
    append_document(&mut s, path);
    s.push(b',');
    append_options(&mut s, tab_size, insert_spaces);
    s.push(b'}');
    strdup(&s)
}

/// # Safety
/// `path` is a C string.
pub unsafe extern "C" fn lsp_params_range_formatting(path: *const c_char, start_line: c_int, start_col: c_int, end_line: c_int, end_col: c_int, tab_size: c_int, insert_spaces: Gboolean) -> *mut c_char {
    let mut s = b"{".to_vec();
    append_document(&mut s, path);
    s.push(b',');
    append_range(&mut s, start_line, start_col, end_line, end_col);
    s.push(b',');
    append_options(&mut s, tab_size, insert_spaces);
    s.push(b'}');
    strdup(&s)
}

/// # Safety
/// `path` is a C string; `diagnostics` NULL or a GPtrArray of LspDiagnostic.
pub unsafe extern "C" fn lsp_params_code_action(path: *const c_char, start_line: c_int, start_col: c_int, end_line: c_int, end_col: c_int, diagnostics: *const GPtrArray) -> *mut c_char {
    let mut s = b"{".to_vec();
    append_document(&mut s, path);
    s.push(b',');
    append_range(&mut s, start_line, start_col, end_line, end_col);
    s.extend_from_slice(b",\"context\":{\"diagnostics\":[");
    for (i, &d) in glib::ptr_array_items::<LspDiagnostic>(diagnostics).iter().enumerate() {
        let d = &*d;
        if i > 0 {
            s.push(b',');
        }
        s.push(b'{');
        append_range(&mut s, d.line, d.column, d.end_line, d.end_column);
        s.extend(format!(",\"severity\":{},\"message\":", d.severity).bytes());
        s.extend(json_string(if d.message.is_null() { c"".as_ptr() } else { d.message }));
        if !d.source.is_null() {
            s.extend_from_slice(b",\"source\":");
            s.extend(json_string(d.source));
        }
        s.push(b'}');
    }
    s.extend_from_slice(b"]}}");
    strdup(&s)
}

/// # Safety
/// `command` and `arguments` are NULL or C strings.
pub unsafe extern "C" fn lsp_params_execute_command(command: *const c_char, arguments: *const c_char) -> *mut c_char {
    let mut s = b"{\"command\":".to_vec();
    s.extend(json_string(if command.is_null() { c"".as_ptr() } else { command }));
    if let Some(args) = cstr(arguments).filter(|a| a.first() == Some(&b'[')) {
        s.extend_from_slice(b",\"arguments\":");
        s.extend_from_slice(args);
    }
    s.push(b'}');
    strdup(&s)
}

// --- Results ---

type J<'a> = Option<&'a JsonValue>;

fn is_type(v: J, ty: c_int) -> bool {
    v.is_some_and(|v| v.kind() == ty)
}

fn get<'a>(obj: J<'a>, key: &[u8]) -> J<'a> {
    obj.and_then(|o| o.get(key))
}

/// The string member key of obj (newly allocated), or NULL
fn dup_string(obj: J, key: &[u8]) -> *mut c_char {
    match get(obj, key) {
        Some(v) if v.kind() == jv::STRING => v.string().map_or(null_mut(), |s| strdup(&s)),
        _ => null_mut(),
    }
}

fn is_true(v: J) -> bool {
    is_type(v, jv::KEYWORD) && v.and_then(JsonValue::string).as_deref() == Some(b"true")
}

fn read_position(pos: J) -> Option<(c_int, c_int)> {
    let (l, c) = (get(pos, b"line")?, get(pos, b"character")?);
    if l.kind() != jv::NUMBER || c.kind() != jv::NUMBER {
        return None;
    }
    Some((glib::c_int_of(l.number()), glib::c_int_of(c.number())))
}

/// The pointer of a value for the C-shaped parsers (NULL for none)
fn ptr(v: J) -> *const JsonValue {
    v.map_or(std::ptr::null(), |v| v)
}

unsafe extern "C" fn text_edit_free(p: *mut c_void) {
    lsp_text_edit_free(p.cast());
}

/// # Safety
/// `result` is NULL or a JsonValue.
pub unsafe extern "C" fn lsp_parse_text_edits(result: *const JsonValue) -> *mut GPtrArray {
    let Some(result) = result.as_ref().filter(|r| r.kind() == jv::ARRAY) else { return null_mut() };
    let out = glib::g_ptr_array_new_with_free_func(Some(text_edit_free));
    for i in 0..result.len() {
        let item = result.item(i);
        let Some(range) = get(item, b"range") else { continue };
        let (Some((sl, sc)), Some((el, ec))) = (read_position(range.get(b"start")), read_position(range.get(b"end"))) else { continue };
        let mut text = dup_string(item, b"newText");
        if text.is_null() {
            text = strdup(b"");
        }
        let e = glib::g_malloc0(std::mem::size_of::<LspTextEdit>()) as *mut LspTextEdit;
        *e = LspTextEdit { start_line: sl, start_col: sc, end_line: el, end_col: ec, new_text: text };
        glib::g_ptr_array_add(out, e.cast());
    }
    out
}

/// A Command ({title, command, arguments}) into action
unsafe fn read_command(a: &mut LspCodeAction, cmd: J) {
    let name = dup_string(cmd, b"command");
    if name.is_null() {
        return;
    }
    glib::g_free(a.command.cast());
    a.command = name;
    let args = get(cmd, b"arguments").filter(|v| v.kind() == jv::ARRAY);
    glib::g_free(a.arguments.cast());
    a.arguments = args.map_or(null_mut(), |v| strdup(&v.to_json()));
}

/// # Safety
/// `item` is NULL or a JsonValue.
pub unsafe extern "C" fn lsp_parse_code_action(item: *const JsonValue) -> *mut LspCodeAction {
    let Some(obj) = item.as_ref().filter(|i| i.kind() == jv::OBJECT) else { return null_mut() };
    let item = Some(obj);
    let title = dup_string(item, b"title");
    if title.is_null() {
        return null_mut();
    }
    let ap = glib::g_malloc0(std::mem::size_of::<LspCodeAction>()) as *mut LspCodeAction;
    let a = &mut *ap;
    a.title = title;
    a.json = strdup(&obj.to_json());
    let command = get(item, b"command");
    if is_type(command, jv::STRING) {
        // A bare Command
        read_command(a, item);
        return ap;
    }
    a.kind = dup_string(item, b"kind");
    a.preferred = is_true(get(item, b"isPreferred")) as Gboolean;
    let disabled = get(item, b"disabled");
    if is_type(disabled, jv::OBJECT) {
        a.disabled = dup_string(disabled, b"reason");
        if a.disabled.is_null() {
            a.disabled = strdup(b"");
        }
    }
    a.edit = lsp_parse_workspace_edit(ptr(get(item, b"edit"))).cast();
    if is_type(command, jv::OBJECT) {
        read_command(a, command);
    }
    ap
}

/// The group of an action in the list: preferred, quick fix, other, disabled
unsafe fn rank(a: &LspCodeAction) -> usize {
    if !a.disabled.is_null() {
        return 3;
    }
    if a.preferred != 0 {
        return 0;
    }
    match cstr(a.kind) {
        Some(k) if k == b"quickfix" || k.starts_with(b"quickfix.") => 1,
        _ => 2,
    }
}

unsafe extern "C" fn free_action(p: *mut c_void) {
    lsp_code_action_free(p.cast());
}

/// # Safety
/// `result` is NULL or a JsonValue.
pub unsafe extern "C" fn lsp_parse_code_actions(result: *const JsonValue) -> *mut GPtrArray {
    let Some(result) = result.as_ref().filter(|r| r.kind() == jv::ARRAY) else { return null_mut() };
    let mut groups: [Vec<*mut LspCodeAction>; 4] = Default::default();
    for i in 0..result.len() {
        let a = lsp_parse_code_action(ptr(result.item(i)));
        if !a.is_null() {
            groups[rank(&*a)].push(a);
        }
    }
    let all: Vec<*mut LspCodeAction> = groups.concat();
    if all.is_empty() {
        return null_mut();
    }
    glib::ptr_array_from(&all, free_action)
}

/// # Safety
/// `params` is NULL or a JsonValue.
pub unsafe extern "C" fn lsp_parse_apply_edit(params: *const JsonValue) -> *mut c_void {
    let params = params.as_ref();
    if is_type(params, jv::OBJECT) {
        lsp_parse_workspace_edit(ptr(get(params, b"edit"))).cast()
    } else {
        null_mut()
    }
}
