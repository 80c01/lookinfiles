//! The LSP messages of formatting and code actions (src/code/lsp_actions.h)

use crate::capi::json_value::{self as jv, JsonValue};
use crate::glib::{self, cstr, strdup, Gboolean, GPtrArray, GString};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

/// LspCodeAction
#[repr(C)]
pub struct LspCodeAction {
    title: *mut c_char,
    kind: *mut c_char,
    preferred: Gboolean,
    disabled: *mut c_char,
    edit: *mut c_void,
    command: *mut c_char,
    arguments: *mut c_char,
    json: *mut c_char,
}

/// LspDiagnostic (src/code/lsp_protocol.h)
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

/// LspTextEdit (src/code/lsp_protocol.h)
#[repr(C)]
struct LspTextEdit {
    start_line: c_int,
    start_col: c_int,
    end_line: c_int,
    end_col: c_int,
    new_text: *mut c_char,
}

extern "C" {
    fn lsp_json_append_string(out: *mut GString, s: *const c_char);
    fn lsp_path_to_uri(path: *const c_char) -> *mut c_char;
    fn lsp_text_edit_free(edit: *mut c_void);
    fn lsp_workspace_edit_free(edit: *mut c_void);
    fn lsp_parse_workspace_edit(result: *const JsonValue) -> *mut c_void;
    fn json_value_to_json(value: *const JsonValue) -> *mut c_char;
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
#[no_mangle]
pub unsafe extern "C" fn lsp_code_action_free(action: *mut LspCodeAction) {
    let Some(a) = action.as_ref() else { return };
    for p in [a.title, a.kind, a.disabled] {
        glib::g_free(p.cast());
    }
    lsp_workspace_edit_free(a.edit);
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
#[no_mangle]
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
#[no_mangle]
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
#[no_mangle]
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
#[no_mangle]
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

unsafe fn is_type(v: *const JsonValue, ty: c_int) -> bool {
    !v.is_null() && jv::json_value_get_type(v) == ty
}

/// The string member key of obj (newly allocated), or NULL
unsafe fn dup_string(obj: *const JsonValue, key: &CStr) -> *mut c_char {
    let v = jv::member(obj, key);
    if is_type(v, jv::STRING) {
        jv::json_value_dup_string(v)
    } else {
        null_mut()
    }
}

unsafe fn is_true(v: *const JsonValue) -> bool {
    is_type(v, jv::KEYWORD) && glib::take(jv::json_value_dup_string(v)).as_deref() == Some(b"true")
}

/// (gint)d as x86-64 converts it: INT_MIN when out of range or NaN
fn c_int_of(d: f64) -> c_int {
    if d > -2147483649.0 && d < 2147483648.0 {
        d as c_int
    } else {
        c_int::MIN
    }
}

unsafe fn read_position(pos: *const JsonValue) -> Option<(c_int, c_int)> {
    let (l, c) = (jv::member(pos, c"line"), jv::member(pos, c"character"));
    if !is_type(l, jv::NUMBER) || !is_type(c, jv::NUMBER) {
        return None;
    }
    Some((c_int_of(jv::json_value_get_number(l)), c_int_of(jv::json_value_get_number(c))))
}

/// # Safety
/// `result` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn lsp_parse_text_edits(result: *const JsonValue) -> *mut GPtrArray {
    if !is_type(result, jv::ARRAY) {
        return null_mut();
    }
    let out = glib::g_ptr_array_new_with_free_func(Some(lsp_text_edit_free));
    for i in 0..jv::json_value_get_length(result) {
        let item = jv::json_value_get_item(result, i);
        let range = if is_type(item, jv::OBJECT) { jv::json_value_get(item, c"range".as_ptr()) } else { std::ptr::null() };
        if range.is_null() {
            continue;
        }
        let (Some((sl, sc)), Some((el, ec))) = (read_position(jv::json_value_get(range, c"start".as_ptr())), read_position(jv::json_value_get(range, c"end".as_ptr()))) else { continue };
        let mut text = dup_string(item, c"newText");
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
unsafe fn read_command(a: &mut LspCodeAction, cmd: *const JsonValue) {
    let name = dup_string(cmd, c"command");
    if name.is_null() {
        return;
    }
    glib::g_free(a.command.cast());
    a.command = name;
    let args = jv::json_value_get(cmd, c"arguments".as_ptr());
    glib::g_free(a.arguments.cast());
    a.arguments = if is_type(args, jv::ARRAY) { json_value_to_json(args) } else { null_mut() };
}

/// # Safety
/// `item` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn lsp_parse_code_action(item: *const JsonValue) -> *mut LspCodeAction {
    if !is_type(item, jv::OBJECT) {
        return null_mut();
    }
    let title = dup_string(item, c"title");
    if title.is_null() {
        return null_mut();
    }
    let ap = glib::g_malloc0(std::mem::size_of::<LspCodeAction>()) as *mut LspCodeAction;
    let a = &mut *ap;
    a.title = title;
    a.json = json_value_to_json(item);
    let command = jv::json_value_get(item, c"command".as_ptr());
    if is_type(command, jv::STRING) {
        // A bare Command
        read_command(a, item);
        return ap;
    }
    a.kind = dup_string(item, c"kind");
    a.preferred = is_true(jv::json_value_get(item, c"isPreferred".as_ptr())) as Gboolean;
    let disabled = jv::json_value_get(item, c"disabled".as_ptr());
    if is_type(disabled, jv::OBJECT) {
        a.disabled = dup_string(disabled, c"reason");
        if a.disabled.is_null() {
            a.disabled = strdup(b"");
        }
    }
    a.edit = lsp_parse_workspace_edit(jv::json_value_get(item, c"edit".as_ptr()));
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
#[no_mangle]
pub unsafe extern "C" fn lsp_parse_code_actions(result: *const JsonValue) -> *mut GPtrArray {
    if !is_type(result, jv::ARRAY) {
        return null_mut();
    }
    let mut groups: [Vec<*mut LspCodeAction>; 4] = Default::default();
    for i in 0..jv::json_value_get_length(result) {
        let a = lsp_parse_code_action(jv::json_value_get_item(result, i));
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
#[no_mangle]
pub unsafe extern "C" fn lsp_parse_apply_edit(params: *const JsonValue) -> *mut c_void {
    if is_type(params, jv::OBJECT) {
        lsp_parse_workspace_edit(jv::json_value_get(params, c"edit".as_ptr()))
    } else {
        null_mut()
    }
}
