//! Vim engine: the expression register (Ctrl+R = in Insert mode)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_expr::{eval, Value};

/// The registers and the functions about the text
fn lookup(e: &VimEngine, name: &str, args: &[Value]) -> Option<Value> {
    if let Some(reg) = name.strip_prefix('@') {
        let (text, _) = reg_get(e, reg.chars().next()? as u32)?;
        return Some(Value::Text(String::from_utf8_lossy(&text).into_owned()));
    }
    let arg = args.first().map(Value::text).unwrap_or_default();
    let cur = cursor(e);
    match (name, arg.as_str()) {
        ("line", ".") => Some(Value::Int(cur.line() as i64 + 1)),
        ("line", "$") => Some(Value::Int(last_line(e) as i64 + 1)),
        ("col", ".") => Some(Value::Int(cur.0.line_index() as i64 + 1)),
        ("expand", "%") => {
            Some(Value::Text(String::from_utf8_lossy(&host_file_name(e).unwrap_or_default()).into_owned()))
        }
        ("strftime", format) => {
            let now = gtk4::glib::DateTime::now_local().ok()?;
            now.format(format).ok().map(|s| Value::Text(s.to_string()))
        }
        _ => None,
    }
}

/// The value of the expression typed goes in the text
pub fn insert_value(e: &VimEngine, expression: &[u8]) {
    let text = String::from_utf8_lossy(expression);
    if text.trim().is_empty() || !is_insert(e.mode.get()) {
        return;
    }
    match eval(&text, &|name, args| lookup(e, name, args)) {
        Ok(v) => {
            let v = v.text();
            insert_at_cursor(e, v.as_bytes());
            record_insert_keys(e, v.as_bytes());
        }
        Err(err) => message(e, true, err.message().as_bytes()),
    }
}
