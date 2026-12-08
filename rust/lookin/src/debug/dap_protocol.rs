//! The Debug Adapter Protocol (src/debug/dap_protocol.h)

use crate::capi::json_value::{self as jv, JsonValue};
use crate::glib::{self, c_i64_of, cstr, g_array_append_vals, g_array_new, strdup, Gboolean, GArray, GPtrArray, GString};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

// DapMessageType
const MSG_RESPONSE: c_int = 0;
const MSG_EVENT: c_int = 1;
const MSG_REQUEST: c_int = 2;

/// DapMessage
#[repr(C)]
pub struct DapMessage {
    pub(crate) text: *mut c_char,
    pub(crate) root: *mut JsonValue,
    pub(crate) kind: c_int,
    pub(crate) seq: i64,
    pub(crate) request_seq: i64,
    pub(crate) success: Gboolean,
    pub(crate) command: *mut c_char,
    pub(crate) event: *mut c_char,
    pub(crate) message: *mut c_char,
    pub(crate) body: *const JsonValue,
    pub(crate) arguments: *const JsonValue,
}

/// DapCapabilities
#[repr(C)]
pub struct DapCapabilities {
    pub(crate) configuration_done: Gboolean,
    pub(crate) conditional_breakpoints: Gboolean,
    pub(crate) terminate: Gboolean,
    pub(crate) evaluate_for_hovers: Gboolean,
}

/// DapThread
#[repr(C)]
pub struct DapThread {
    pub(crate) id: i64,
    pub(crate) name: *mut c_char,
}

/// DapFrame
#[repr(C)]
pub struct DapFrame {
    pub(crate) id: i64,
    pub(crate) name: *mut c_char,
    pub(crate) path: *mut c_char,
    pub(crate) line: c_int,
    pub(crate) column: c_int,
}

/// DapScope
#[repr(C)]
pub struct DapScope {
    pub(crate) name: *mut c_char,
    pub(crate) reference: i64,
    pub(crate) expensive: Gboolean,
}

/// DapVariable
#[repr(C)]
pub struct DapVariable {
    pub(crate) name: *mut c_char,
    pub(crate) value: *mut c_char,
    pub(crate) kind: *mut c_char,
    pub(crate) reference: i64,
}

/// DapStopped
#[repr(C)]
pub struct DapStopped {
    pub(crate) reason: *mut c_char,
    pub(crate) text: *mut c_char,
    pub(crate) thread_id: i64,
    pub(crate) all_threads: Gboolean,
}

extern "C" {
    fn lsp_json_append_string(out: *mut GString, s: *const c_char);
    fn json_value_parse(text: *const c_char, len: usize, error: *mut *mut c_void) -> *mut JsonValue;
    fn json_value_free(value: *mut JsonValue);
    fn g_path_get_basename(file_name: *const c_char) -> *mut c_char;
}

// --- Outgoing ---

/// s as a JSON string (lsp_json_append_string()), "" for NULL
unsafe fn json_string(s: *const c_char) -> Vec<u8> {
    let g = glib::g_string_new(c"".as_ptr());
    lsp_json_append_string(g, if s.is_null() { c"".as_ptr() } else { s });
    glib::take(glib::g_string_free(g, 0)).unwrap_or_default()
}

/// # Safety
/// `command` and `arguments` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn dap_request(seq: i64, command: *const c_char, arguments: *const c_char) -> *mut c_char {
    let mut s = format!("{{\"seq\":{seq},\"type\":\"request\",\"command\":").into_bytes();
    s.extend(json_string(command));
    if let Some(a) = cstr(arguments) {
        s.extend_from_slice(b",\"arguments\":");
        s.extend_from_slice(a);
    }
    s.push(b'}');
    strdup(&s)
}

/// # Safety
/// `command` and `message` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn dap_response_error(seq: i64, request_seq: i64, command: *const c_char, message: *const c_char) -> *mut c_char {
    let mut s = format!("{{\"seq\":{seq},\"type\":\"response\",\"request_seq\":{request_seq},\"success\":false,\"command\":").into_bytes();
    s.extend(json_string(command));
    s.extend_from_slice(b",\"message\":");
    s.extend(json_string(message));
    s.push(b'}');
    strdup(&s)
}

/// # Safety
/// `adapter_id` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn dap_args_initialize(adapter_id: *const c_char) -> *mut c_char {
    let mut s = b"{\"clientID\":\"lookinfiles\",\"clientName\":\"LookinFiles\",\"adapterID\":".to_vec();
    s.extend(json_string(adapter_id));
    s.extend_from_slice(
        b",\"locale\":\"en\",\"linesStartAt1\":true,\"columnsStartAt1\":true,\"pathFormat\":\"path\",\
          \"supportsVariableType\":true,\"supportsVariablePaging\":false,\
          \"supportsRunInTerminalRequest\":false,\"supportsProgressReporting\":false}",
    );
    strdup(&s)
}

/// # Safety
/// `path` is NULL or a C string; `lines` holds n numbers; `conditions` is
/// NULL or holds n strings (each NULL or a C string).
#[no_mangle]
pub unsafe extern "C" fn dap_args_set_breakpoints(path: *const c_char, lines: *const c_int, conditions: *const *const c_char, n: u32) -> *mut c_char {
    let mut s = b"{\"source\":{\"path\":".to_vec();
    s.extend(json_string(path));
    let name = if path.is_null() { strdup(b"") } else { g_path_get_basename(path) };
    s.extend_from_slice(b",\"name\":");
    s.extend(json_string(name));
    glib::g_free(name.cast());
    s.extend_from_slice(b"},\"breakpoints\":[");
    for i in 0..n as usize {
        if i > 0 {
            s.push(b',');
        }
        s.extend_from_slice(format!("{{\"line\":{}", *lines.add(i)).as_bytes());
        if !conditions.is_null() {
            let c = *conditions.add(i);
            if cstr(c).is_some_and(|c| !c.is_empty()) {
                s.extend_from_slice(b",\"condition\":");
                s.extend(json_string(c));
            }
        }
        s.push(b'}');
    }
    s.extend_from_slice(b"],\"sourceModified\":false}");
    strdup(&s)
}

#[no_mangle]
pub extern "C" fn dap_args_thread(thread_id: i64) -> *mut c_char {
    strdup(format!("{{\"threadId\":{thread_id}}}").as_bytes())
}

#[no_mangle]
pub extern "C" fn dap_args_stack_trace(thread_id: i64, levels: c_int) -> *mut c_char {
    let levels = if levels > 0 { levels } else { 64 };
    strdup(format!("{{\"threadId\":{thread_id},\"startFrame\":0,\"levels\":{levels}}}").as_bytes())
}

#[no_mangle]
pub extern "C" fn dap_args_scopes(frame_id: i64) -> *mut c_char {
    strdup(format!("{{\"frameId\":{frame_id}}}").as_bytes())
}

#[no_mangle]
pub extern "C" fn dap_args_variables(reference: i64) -> *mut c_char {
    strdup(format!("{{\"variablesReference\":{reference}}}").as_bytes())
}

/// # Safety
/// `expression` and `context` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn dap_args_evaluate(expression: *const c_char, frame_id: i64, context: *const c_char) -> *mut c_char {
    let mut s = b"{\"expression\":".to_vec();
    s.extend(json_string(expression));
    if frame_id >= 0 {
        s.extend_from_slice(format!(",\"frameId\":{frame_id}").as_bytes());
    }
    s.extend_from_slice(b",\"context\":");
    s.extend(json_string(if context.is_null() { c"repl".as_ptr() } else { context }));
    s.push(b'}');
    strdup(&s)
}

#[no_mangle]
pub extern "C" fn dap_args_disconnect(terminate: Gboolean) -> *mut c_char {
    let t = if terminate != 0 { "true" } else { "false" };
    strdup(format!("{{\"restart\":false,\"terminateDebuggee\":{t}}}").as_bytes())
}

// --- Incoming ---

unsafe fn is_type(v: *const JsonValue, kind: c_int) -> bool {
    !v.is_null() && jv::json_value_get_type(v) == kind
}

/// obj.key (NULL when obj is NULL or not an object)
unsafe fn get(obj: *const JsonValue, key: &CStr) -> *const JsonValue {
    jv::json_value_get(obj, key.as_ptr())
}

unsafe fn dup_string(obj: *const JsonValue, key: &CStr) -> *mut c_char {
    let v = get(obj, key);
    if is_type(v, jv::STRING) {
        jv::json_value_dup_string(v)
    } else {
        null_mut()
    }
}

/// A string, or the raw text of a number or keyword (a value printed by
/// some adapters as a number)
unsafe fn dup_text(obj: *const JsonValue, key: &CStr) -> *mut c_char {
    let v = get(obj, key);
    if v.is_null() || is_type(v, jv::OBJECT) || is_type(v, jv::ARRAY) {
        return null_mut();
    }
    jv::json_value_dup_string(v)
}

unsafe fn get_int(obj: *const JsonValue, key: &CStr, fallback: i64) -> i64 {
    let v = get(obj, key);
    if is_type(v, jv::NUMBER) {
        c_i64_of(jv::json_value_get_number(v))
    } else {
        fallback
    }
}

unsafe fn get_bool(obj: *const JsonValue, key: &CStr) -> Gboolean {
    let v = get(obj, key);
    (is_type(v, jv::KEYWORD) && glib::take(jv::json_value_dup_string(v)).as_deref() == Some(b"true")) as Gboolean
}

/// # Safety
/// `body` is NULL or a g_malloc'd buffer of len bytes, taken.
#[no_mangle]
pub unsafe extern "C" fn dap_message_parse(body: *mut c_char, len: usize) -> *mut DapMessage {
    if body.is_null() {
        return null_mut();
    }
    let root = json_value_parse(body, len, null_mut());
    if root.is_null() || !is_type(root, jv::OBJECT) {
        if !root.is_null() {
            json_value_free(root);
        }
        glib::g_free(body.cast());
        return null_mut();
    }
    let kind = glib::take(dup_string(root, c"type"));
    let m = glib::g_malloc0(std::mem::size_of::<DapMessage>()) as *mut DapMessage;
    let msg = &mut *m;
    msg.text = body;
    msg.root = root;
    msg.seq = get_int(root, c"seq", 0);
    match kind.as_deref() {
        Some(b"response") => {
            msg.kind = MSG_RESPONSE;
            msg.request_seq = get_int(root, c"request_seq", -1);
            msg.success = get_bool(root, c"success");
            msg.command = dup_string(root, c"command");
            msg.message = dup_string(root, c"message");
            let err = get(get(root, c"body"), c"error");
            if msg.success == 0 && !err.is_null() {
                // A richer message: body.error.format
                let format = dup_string(err, c"format");
                if !format.is_null() {
                    glib::g_free(msg.message.cast());
                    msg.message = format;
                }
            }
            msg.body = get(root, c"body");
        }
        Some(b"event") => {
            msg.kind = MSG_EVENT;
            msg.event = dup_string(root, c"event");
            msg.body = get(root, c"body");
        }
        Some(b"request") => {
            msg.kind = MSG_REQUEST;
            msg.command = dup_string(root, c"command");
            msg.arguments = get(root, c"arguments");
        }
        _ => {
            dap_message_free(m);
            return null_mut();
        }
    }
    m
}

/// # Safety
/// `msg` is NULL or a message of dap_message_parse().
#[no_mangle]
pub unsafe extern "C" fn dap_message_free(msg: *mut DapMessage) {
    let Some(m) = msg.as_ref() else { return };
    if !m.root.is_null() {
        json_value_free(m.root);
    }
    for p in [m.text, m.command, m.event, m.message] {
        glib::g_free(p.cast());
    }
    glib::g_free(msg.cast());
}

/// # Safety
/// `body` is NULL or a JsonValue; `out` a DapCapabilities.
#[no_mangle]
pub unsafe extern "C" fn dap_parse_capabilities(body: *const JsonValue, out: *mut DapCapabilities) {
    let out = &mut *out;
    out.configuration_done = get_bool(body, c"supportsConfigurationDoneRequest");
    out.conditional_breakpoints = get_bool(body, c"supportsConditionalBreakpoints");
    out.terminate = get_bool(body, c"supportsTerminateRequest");
    out.evaluate_for_hovers = get_bool(body, c"supportsEvaluateForHovers");
}

/// # Safety
/// `t` is NULL or a DapThread of this module.
#[no_mangle]
pub unsafe extern "C" fn dap_thread_free(t: *mut DapThread) {
    let Some(x) = t.as_ref() else { return };
    glib::g_free(x.name.cast());
    glib::g_free(t.cast());
}

/// # Safety
/// `f` is NULL or a DapFrame of this module.
#[no_mangle]
pub unsafe extern "C" fn dap_frame_free(f: *mut DapFrame) {
    let Some(x) = f.as_ref() else { return };
    glib::g_free(x.name.cast());
    glib::g_free(x.path.cast());
    glib::g_free(f.cast());
}

/// # Safety
/// `s` is NULL or a DapScope of this module.
#[no_mangle]
pub unsafe extern "C" fn dap_scope_free(s: *mut DapScope) {
    let Some(x) = s.as_ref() else { return };
    glib::g_free(x.name.cast());
    glib::g_free(s.cast());
}

/// # Safety
/// `v` is NULL or a DapVariable of this module.
#[no_mangle]
pub unsafe extern "C" fn dap_variable_free(v: *mut DapVariable) {
    let Some(x) = v.as_ref() else { return };
    for p in [x.name, x.value, x.kind] {
        glib::g_free(p.cast());
    }
    glib::g_free(v.cast());
}

/// # Safety
/// `s` is a DapStopped.
#[no_mangle]
pub unsafe extern "C" fn dap_stopped_clear(s: *mut DapStopped) {
    let s = &mut *s;
    glib::g_free(s.reason.cast());
    s.reason = null_mut();
    glib::g_free(s.text.cast());
    s.text = null_mut();
}

/// The items of body.key, an array (empty when none), or None when there
/// is no such array
unsafe fn list_of(body: *const JsonValue, key: &CStr) -> Option<Vec<*const JsonValue>> {
    let v = get(body, key);
    if !is_type(v, jv::ARRAY) {
        return None;
    }
    Some((0..jv::json_value_get_length(v)).map(|i| jv::json_value_get_item(v, i)).collect())
}

/// A zeroed T from g_malloc0()
unsafe fn new0<T>() -> *mut T {
    glib::g_malloc0(std::mem::size_of::<T>()) as *mut T
}

/// The string p, else a new copy of fallback
unsafe fn or(p: *mut c_char, fallback: &[u8]) -> *mut c_char {
    if p.is_null() {
        strdup(fallback)
    } else {
        p
    }
}

unsafe extern "C" fn thread_free_notify(p: *mut c_void) {
    dap_thread_free(p.cast());
}
unsafe extern "C" fn frame_free_notify(p: *mut c_void) {
    dap_frame_free(p.cast());
}
unsafe extern "C" fn scope_free_notify(p: *mut c_void) {
    dap_scope_free(p.cast());
}
unsafe extern "C" fn variable_free_notify(p: *mut c_void) {
    dap_variable_free(p.cast());
}

/// # Safety
/// `body` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn dap_parse_threads(body: *const JsonValue) -> *mut GPtrArray {
    let Some(list) = list_of(body, c"threads") else { return null_mut() };
    let items: Vec<*mut DapThread> = list
        .into_iter()
        .map(|t| {
            let th = new0::<DapThread>();
            (*th).id = get_int(t, c"id", 0);
            (*th).name = dup_text(t, c"name");
            if (*th).name.is_null() {
                (*th).name = strdup((*th).id.to_string().as_bytes());
            }
            th
        })
        .collect();
    glib::ptr_array_from(&items, thread_free_notify)
}

/// # Safety
/// `body` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn dap_parse_stack(body: *const JsonValue) -> *mut GPtrArray {
    let Some(list) = list_of(body, c"stackFrames") else { return null_mut() };
    let items: Vec<*mut DapFrame> = list
        .into_iter()
        .map(|f| {
            let fr = new0::<DapFrame>();
            (*fr).id = get_int(f, c"id", 0);
            (*fr).name = or(dup_text(f, c"name"), b"?");
            (*fr).path = dup_string(get(f, c"source"), c"path");
            (*fr).line = get_int(f, c"line", 0) as c_int;
            (*fr).column = get_int(f, c"column", 0) as c_int;
            fr
        })
        .collect();
    glib::ptr_array_from(&items, frame_free_notify)
}

/// # Safety
/// `body` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn dap_parse_scopes(body: *const JsonValue) -> *mut GPtrArray {
    let Some(list) = list_of(body, c"scopes") else { return null_mut() };
    let items: Vec<*mut DapScope> = list
        .into_iter()
        .map(|sc| {
            let s = new0::<DapScope>();
            (*s).name = or(dup_text(sc, c"name"), b"?");
            (*s).reference = get_int(sc, c"variablesReference", 0);
            (*s).expensive = get_bool(sc, c"expensive");
            s
        })
        .collect();
    glib::ptr_array_from(&items, scope_free_notify)
}

/// # Safety
/// `body` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn dap_parse_variables(body: *const JsonValue) -> *mut GPtrArray {
    let Some(list) = list_of(body, c"variables") else { return null_mut() };
    let items: Vec<*mut DapVariable> = list
        .into_iter()
        .map(|va| {
            let v = new0::<DapVariable>();
            (*v).name = or(dup_text(va, c"name"), b"?");
            (*v).value = or(dup_text(va, c"value"), b"");
            (*v).kind = dup_text(va, c"type");
            (*v).reference = get_int(va, c"variablesReference", 0);
            v
        })
        .collect();
    glib::ptr_array_from(&items, variable_free_notify)
}

/// # Safety
/// `body` is NULL or a JsonValue; `lines` NULL or a GArray location.
#[no_mangle]
pub unsafe extern "C" fn dap_parse_breakpoints(body: *const JsonValue, lines: *mut *mut GArray) -> *mut GArray {
    let list = list_of(body, c"breakpoints").unwrap_or_default();
    if !lines.is_null() {
        *lines = g_array_new(0, 1, std::mem::size_of::<c_int>() as u32);
    }
    let out = g_array_new(0, 1, std::mem::size_of::<Gboolean>() as u32);
    for b in list {
        let verified = get_bool(b, c"verified");
        g_array_append_vals(out, (&verified as *const Gboolean).cast(), 1);
        if !lines.is_null() {
            let line = get_int(b, c"line", 0) as c_int;
            g_array_append_vals(*lines, (&line as *const c_int).cast(), 1);
        }
    }
    out
}

/// # Safety
/// `body` is NULL or a JsonValue; `reference` NULL or a number location.
#[no_mangle]
pub unsafe extern "C" fn dap_parse_evaluate(body: *const JsonValue, reference: *mut i64) -> *mut c_char {
    if !reference.is_null() {
        *reference = get_int(body, c"variablesReference", 0);
    }
    dup_text(body, c"result")
}

/// # Safety
/// `body` is NULL or a JsonValue; `out` a DapStopped.
#[no_mangle]
pub unsafe extern "C" fn dap_parse_stopped(body: *const JsonValue, out: *mut DapStopped) -> Gboolean {
    let out = &mut *out;
    *out = DapStopped { reason: null_mut(), text: null_mut(), thread_id: 0, all_threads: 0 };
    if !is_type(body, jv::OBJECT) {
        return 0;
    }
    out.reason = or(dup_string(body, c"reason"), b"pause");
    out.text = dup_string(body, c"text");
    if out.text.is_null() {
        out.text = dup_string(body, c"description");
    }
    out.thread_id = get_int(body, c"threadId", 0);
    out.all_threads = get_bool(body, c"allThreadsStopped");
    1
}

/// # Safety
/// `body` is NULL or a JsonValue; `category` NULL or a string location.
#[no_mangle]
pub unsafe extern "C" fn dap_parse_output(body: *const JsonValue, category: *mut *mut c_char) -> *mut c_char {
    if !category.is_null() {
        *category = dup_string(body, c"category");
    }
    dup_string(body, c"output")
}

/// # Safety
/// `body` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn dap_parse_exited(body: *const JsonValue) -> c_int {
    get_int(body, c"exitCode", -1) as c_int
}

/// # Safety
/// `body` is NULL or a JsonValue; the others are locations.
#[no_mangle]
pub unsafe extern "C" fn dap_parse_breakpoint_event(body: *const JsonValue, verified: *mut Gboolean, line: *mut c_int, path: *mut *mut c_char) -> Gboolean {
    let bp = if body.is_null() { null() } else { get(body, c"breakpoint") };
    if !is_type(bp, jv::OBJECT) {
        return 0;
    }
    *verified = get_bool(bp, c"verified");
    *line = get_int(bp, c"line", 0) as c_int;
    *path = dup_string(get(bp, c"source"), c"path");
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_c_converts_them() {
        assert_eq!(c_i64_of(1e300), i64::MIN);
        assert_eq!(c_i64_of(-1e300), i64::MIN);
        assert_eq!(c_i64_of(f64::NAN), i64::MIN);
        assert_eq!(c_i64_of(-3.9), -3);
        assert_eq!(c_i64_of(9223372036854775807.0), i64::MIN);
    }
}
