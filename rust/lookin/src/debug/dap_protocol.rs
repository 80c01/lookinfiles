//! The Debug Adapter Protocol (debug/dap_protocol.rs)
#![forbid(unsafe_code)]

use crate::code::lsp_protocol::json_string;
use crate::formats::json_view::{self as jv, JsonValue};
use crate::glib::{c_i64_of, until_nul};

/// The kind of a message of the adapter
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DapMessageKind {
    Response,
    Event,
    Request,
}

/// A message from the adapter: its fields, and its body or arguments in
/// the parsed JSON it keeps
pub struct DapMessage {
    root: Box<JsonValue>,
    pub kind: DapMessageKind,
    pub seq: i64,
    pub request_seq: i64,
    pub success: bool,
    pub command: Option<String>,
    pub event: Option<String>,
    pub message: Option<String>,
}

impl DapMessage {
    /// The body of a response or event
    pub fn body(&self) -> Option<&JsonValue> {
        if self.kind == DapMessageKind::Request {
            return None;
        }
        self.root.get(b"body")
    }

    /// The arguments of a request
    pub fn arguments(&self) -> Option<&JsonValue> {
        if self.kind != DapMessageKind::Request {
            return None;
        }
        self.root.get(b"arguments")
    }
}

/// DapCapabilities
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DapCapabilities {
    pub configuration_done: bool,
    pub conditional_breakpoints: bool,
    pub terminate: bool,
    pub evaluate_for_hovers: bool,
}

/// DapThread
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DapThread {
    pub id: i64,
    pub name: String,
}

/// DapFrame
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DapFrame {
    pub id: i64,
    pub name: String,
    pub path: Option<String>,
    pub line: i32,
    pub column: i32,
}

/// DapScope
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DapScope {
    pub name: String,
    pub reference: i64,
    pub expensive: bool,
}

/// DapVariable
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DapVariable {
    pub name: String,
    pub value: String,
    pub kind: Option<String>,
    pub reference: i64,
}

/// DapStopped
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DapStopped {
    pub reason: String,
    pub text: Option<String>,
    pub thread_id: i64,
    pub all_threads: bool,
}

/// A breakpoint event: whether it is verified, its line and file
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DapBreakpointEvent {
    pub verified: bool,
    pub line: i32,
    pub path: Option<String>,
}

// --- Outgoing ---

/// s as a JSON string
fn quoted(s: &str) -> String {
    let mut v = Vec::new();
    json_string(&mut v, s.as_bytes());
    String::from_utf8_lossy(&v).into_owned()
}

/// A request; arguments is JSON text
pub fn dap_request(seq: i64, command: &str, arguments: Option<&str>) -> String {
    let mut s = format!("{{\"seq\":{seq},\"type\":\"request\",\"command\":{}", quoted(command));
    if let Some(a) = arguments {
        s.push_str(",\"arguments\":");
        s.push_str(a);
    }
    s.push('}');
    s
}

/// The answer to a request not done here
pub fn dap_response_error(seq: i64, request_seq: i64, command: &str, message: &str) -> String {
    format!(
        "{{\"seq\":{seq},\"type\":\"response\",\"request_seq\":{request_seq},\"success\":false,\"command\":{},\"message\":{}}}",
        quoted(command),
        quoted(message)
    )
}

pub fn dap_args_initialize(adapter_id: &str) -> String {
    format!(
        "{{\"clientID\":\"lookinfiles\",\"clientName\":\"LookinFiles\",\"adapterID\":{},\
         \"locale\":\"en\",\"linesStartAt1\":true,\"columnsStartAt1\":true,\"pathFormat\":\"path\",\
         \"supportsVariableType\":true,\"supportsVariablePaging\":false,\
         \"supportsRunInTerminalRequest\":false,\"supportsProgressReporting\":false}}",
        quoted(adapter_id)
    )
}

/// The last component of path, as g_path_get_basename()
pub fn dap_path_basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    if path.is_empty() {
        "."
    } else if trimmed.is_empty() {
        "/"
    } else {
        trimmed.rsplit('/').next().unwrap_or(trimmed)
    }
}

/// The breakpoints of a file: their lines and conditions (None or "": none)
pub fn dap_args_set_breakpoints(path: &str, lines: &[i32], conditions: &[Option<&str>]) -> String {
    let mut s = format!(
        "{{\"source\":{{\"path\":{},\"name\":{}}},\"breakpoints\":[",
        quoted(path),
        quoted(dap_path_basename(path))
    );
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!("{{\"line\":{line}"));
        if let Some(c) = conditions.get(i).copied().flatten().filter(|c| !c.is_empty()) {
            s.push_str(",\"condition\":");
            s.push_str(&quoted(c));
        }
        s.push('}');
    }
    s.push_str("],\"sourceModified\":false}");
    s
}

pub fn dap_args_thread(thread_id: i64) -> String {
    format!("{{\"threadId\":{thread_id}}}")
}

pub fn dap_args_stack_trace(thread_id: i64, levels: i32) -> String {
    let levels = if levels > 0 { levels } else { 64 };
    format!("{{\"threadId\":{thread_id},\"startFrame\":0,\"levels\":{levels}}}")
}

pub fn dap_args_scopes(frame_id: i64) -> String {
    format!("{{\"frameId\":{frame_id}}}")
}

pub fn dap_args_variables(reference: i64) -> String {
    format!("{{\"variablesReference\":{reference}}}")
}

/// An evaluation in a frame (frame_id < 0: none); context None is "repl"
pub fn dap_args_evaluate(expression: &str, frame_id: i64, context: Option<&str>) -> String {
    let mut s = format!("{{\"expression\":{}", quoted(expression));
    if frame_id >= 0 {
        s.push_str(&format!(",\"frameId\":{frame_id}"));
    }
    s.push_str(",\"context\":");
    s.push_str(&quoted(context.unwrap_or("repl")));
    s.push('}');
    s
}

pub fn dap_args_disconnect(terminate: bool) -> String {
    format!("{{\"restart\":false,\"terminateDebuggee\":{terminate}}}")
}

// --- Incoming ---

type J<'a> = Option<&'a JsonValue>;

fn is_type(v: J, kind: i32) -> bool {
    v.is_some_and(|v| v.kind() == kind)
}

/// obj.key (None when obj is None or not an object)
fn get<'a>(obj: J<'a>, key: &str) -> J<'a> {
    obj.and_then(|o| o.get(key.as_bytes()))
}

/// The text of a JSON string, up to a NUL as the C strings were
fn text_of(s: Vec<u8>) -> String {
    String::from_utf8_lossy(until_nul(&s)).into_owned()
}

fn dup_string(obj: J, key: &str) -> Option<String> {
    get(obj, key).filter(|v| v.kind() == jv::STRING).and_then(JsonValue::string).map(text_of)
}

/// A string, or the raw text of a number or keyword (a value printed by
/// some adapters as a number)
fn dup_text(obj: J, key: &str) -> Option<String> {
    get(obj, key).filter(|v| v.kind() != jv::OBJECT && v.kind() != jv::ARRAY).and_then(JsonValue::string).map(text_of)
}

fn get_int(obj: J, key: &str, fallback: i64) -> i64 {
    match get(obj, key) {
        Some(v) if v.kind() == jv::NUMBER => c_i64_of(v.number()),
        _ => fallback,
    }
}

fn get_bool(obj: J, key: &str) -> bool {
    let v = get(obj, key);
    is_type(v, jv::KEYWORD) && v.and_then(JsonValue::string).as_deref() == Some(b"true")
}

/// A message of the adapter, None when it is not one
pub fn dap_message_parse(body: &[u8]) -> Option<DapMessage> {
    let root = JsonValue::parse(body).ok().filter(|r| r.kind() == jv::OBJECT)?;
    let r: J = Some(&root);
    let seq = get_int(r, "seq", 0);
    let (mut request_seq, mut success, mut command, mut event, mut message) = (0, false, None, None, None);
    let kind = match dup_string(r, "type").as_deref() {
        Some("response") => {
            request_seq = get_int(r, "request_seq", -1);
            success = get_bool(r, "success");
            command = dup_string(r, "command");
            message = dup_string(r, "message");
            let err = get(get(r, "body"), "error");
            if !success && err.is_some() {
                // A richer message: body.error.format
                if let Some(format) = dup_string(err, "format") {
                    message = Some(format);
                }
            }
            DapMessageKind::Response
        }
        Some("event") => {
            event = dup_string(r, "event");
            DapMessageKind::Event
        }
        Some("request") => {
            command = dup_string(r, "command");
            DapMessageKind::Request
        }
        _ => return None,
    };
    Some(DapMessage { root, kind, seq, request_seq, success, command, event, message })
}

pub fn dap_parse_capabilities(body: Option<&JsonValue>) -> DapCapabilities {
    DapCapabilities {
        configuration_done: get_bool(body, "supportsConfigurationDoneRequest"),
        conditional_breakpoints: get_bool(body, "supportsConditionalBreakpoints"),
        terminate: get_bool(body, "supportsTerminateRequest"),
        evaluate_for_hovers: get_bool(body, "supportsEvaluateForHovers"),
    }
}

/// The items of body.key, an array (empty when none), or None when there
/// is no such array
fn list_of<'a>(body: J<'a>, key: &str) -> Option<Vec<J<'a>>> {
    let v = get(body, key).filter(|v| v.kind() == jv::ARRAY)?;
    Some((0..v.len()).map(|i| v.item(i)).collect())
}

pub fn dap_parse_threads(body: Option<&JsonValue>) -> Option<Vec<DapThread>> {
    let list = list_of(body, "threads")?;
    Some(
        list.into_iter()
            .map(|t| {
                let id = get_int(t, "id", 0);
                DapThread { id, name: dup_text(t, "name").unwrap_or_else(|| id.to_string()) }
            })
            .collect(),
    )
}

pub fn dap_parse_stack(body: Option<&JsonValue>) -> Option<Vec<DapFrame>> {
    let list = list_of(body, "stackFrames")?;
    Some(
        list.into_iter()
            .map(|f| DapFrame {
                id: get_int(f, "id", 0),
                name: dup_text(f, "name").unwrap_or_else(|| "?".into()),
                path: dup_string(get(f, "source"), "path"),
                line: get_int(f, "line", 0) as i32,
                column: get_int(f, "column", 0) as i32,
            })
            .collect(),
    )
}

pub fn dap_parse_scopes(body: Option<&JsonValue>) -> Option<Vec<DapScope>> {
    let list = list_of(body, "scopes")?;
    Some(
        list.into_iter()
            .map(|sc| DapScope {
                name: dup_text(sc, "name").unwrap_or_else(|| "?".into()),
                reference: get_int(sc, "variablesReference", 0),
                expensive: get_bool(sc, "expensive"),
            })
            .collect(),
    )
}

pub fn dap_parse_variables(body: Option<&JsonValue>) -> Option<Vec<DapVariable>> {
    let list = list_of(body, "variables")?;
    Some(
        list.into_iter()
            .map(|va| DapVariable {
                name: dup_text(va, "name").unwrap_or_else(|| "?".into()),
                value: dup_text(va, "value").unwrap_or_default(),
                kind: dup_text(va, "type"),
                reference: get_int(va, "variablesReference", 0),
            })
            .collect(),
    )
}

/// The breakpoints of a setBreakpoints answer: (verified, line) each
pub fn dap_parse_breakpoints(body: Option<&JsonValue>) -> Vec<(bool, i32)> {
    let list = list_of(body, "breakpoints").unwrap_or_default();
    list.into_iter().map(|b| (get_bool(b, "verified"), get_int(b, "line", 0) as i32)).collect()
}

/// The result of an evaluation and its variables reference
pub fn dap_parse_evaluate(body: Option<&JsonValue>) -> (Option<String>, i64) {
    (dup_text(body, "result"), get_int(body, "variablesReference", 0))
}

/// A stopped event, None when its body is no object
pub fn dap_parse_stopped(body: Option<&JsonValue>) -> Option<DapStopped> {
    if !is_type(body, jv::OBJECT) {
        return None;
    }
    Some(DapStopped {
        reason: dup_string(body, "reason").unwrap_or_else(|| "pause".into()),
        text: dup_string(body, "text").or_else(|| dup_string(body, "description")),
        thread_id: get_int(body, "threadId", 0),
        all_threads: get_bool(body, "allThreadsStopped"),
    })
}

/// An output event: its text and category
pub fn dap_parse_output(body: Option<&JsonValue>) -> (Option<String>, Option<String>) {
    (dup_string(body, "output"), dup_string(body, "category"))
}

pub fn dap_parse_exited(body: Option<&JsonValue>) -> i32 {
    get_int(body, "exitCode", -1) as i32
}

/// A breakpoint event, None without its breakpoint
pub fn dap_parse_breakpoint_event(body: Option<&JsonValue>) -> Option<DapBreakpointEvent> {
    let bp = get(body, "breakpoint");
    if !is_type(bp, jv::OBJECT) {
        return None;
    }
    Some(DapBreakpointEvent {
        verified: get_bool(bp, "verified"),
        line: get_int(bp, "line", 0) as i32,
        path: dup_string(get(bp, "source"), "path"),
    })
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

    #[test]
    fn basenames() {
        assert_eq!(dap_path_basename("/p/a b.c"), "a b.c");
        assert_eq!(dap_path_basename("x/"), "x");
        assert_eq!(dap_path_basename("//"), "/");
        assert_eq!(dap_path_basename(""), ".");
    }
}
