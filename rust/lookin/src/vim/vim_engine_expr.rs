//! Vim engine: the expression register (Ctrl+R = in Insert mode)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_expr::{eval, Value};

impl VimEngine {
    /// The registers and the functions about the text
    fn lookup(&self, name: &str, args: &[Value]) -> Option<Value> {
        if let Some(reg) = name.strip_prefix('@') {
            let (text, _) = self.reg_get(reg.chars().next()? as u32)?;
            return Some(Value::Text(String::from_utf8_lossy(&text).into_owned()));
        }
        let arg = args.first().map(Value::text).unwrap_or_default();
        let cur = self.cursor();
        match (name, arg.as_str()) {
            ("line", ".") => Some(Value::Int(cur.line() as i64 + 1)),
            ("line", "$") => Some(Value::Int(self.last_line() as i64 + 1)),
            ("col", ".") => Some(Value::Int(cur.0.line_index() as i64 + 1)),
            ("expand", "%") => {
                Some(Value::Text(String::from_utf8_lossy(&self.host_file_name().unwrap_or_default()).into_owned()))
            }
            ("strftime", format) => {
                let now = gtk4::glib::DateTime::now_local().ok()?;
                now.format(format).ok().map(|s| Value::Text(s.to_string()))
            }
            _ => None,
        }
    }

    /// The value of the expression typed goes in the text
    pub fn insert_value(&self, expression: &[u8]) {
        let text = String::from_utf8_lossy(expression);
        if text.trim().is_empty() || !self.mode.get().is_insert() {
            return;
        }
        match eval(&text, &|name, args| self.lookup(name, args)) {
            Ok(v) => {
                let v = v.text();
                self.insert_at_cursor(v.as_bytes());
                self.record_insert_keys(v.as_bytes());
            }
            Err(err) => self.message(true, err.message().as_bytes()),
        }
    }
}
