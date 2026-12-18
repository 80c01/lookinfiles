//! The tasks a project defines itself, in <project>/.lookinfiles/tasks.toml
//! (tasks/task_config.rs)

use crate::gettext::tr;
use crate::glib::{self, cstr, cstring};
use crate::tasks::task_def::TaskDef;
use std::ffi::{c_char, c_int, c_void, CString};
use std::ptr::null_mut;

extern "C" {
    fn g_regex_new(pattern: *const c_char, compile: c_int, matching: c_int, error: *mut *mut c_void) -> *mut c_void;
    fn g_regex_get_string_number(regex: *const c_void, name: *const c_char) -> c_int;
    fn g_regex_unref(regex: *mut c_void);
}

/// The head of a GError
#[repr(C)]
struct GErrorHead {
    domain: u32,
    code: c_int,
    message: *mut c_char,
}

/// Ok(the pattern has the groups file and line), Err(why it is no regular
/// expression); g_regex_new() itself, as the pattern may be any bytes
fn regex_groups(pattern: &[u8]) -> Result<bool, Vec<u8>> {
    let p = cstring(pattern);
    let mut err: *mut c_void = null_mut();
    // SAFETY: a C string; the regex and the error are GLib's, freed here
    unsafe {
        let re = g_regex_new(p.as_ptr(), 0, 0, &mut err);
        if re.is_null() {
            let why = if err.is_null() { Vec::new() } else { cstr((*(err as *mut GErrorHead)).message).unwrap_or_default().to_vec() };
            if !err.is_null() {
                glib::g_error_free(err);
            }
            return Err(why);
        }
        let groups = g_regex_get_string_number(re, c"file".as_ptr()) >= 0 && g_regex_get_string_number(re, c"line".as_ptr()) >= 0;
        g_regex_unref(re);
        Ok(groups)
    }
}

enum Value {
    Str(Vec<u8>),
    Bool(bool),
    /// Strings
    Array(Vec<Vec<u8>>),
    /// "name=value"
    Table(Vec<Vec<u8>>),
}

struct Parser<'a> {
    t: &'a [u8],
    p: usize,
    line: c_int,
    /// The first error: its line and what is wrong
    error: Option<(c_int, CString)>,
}

/// A printf of C with string arguments
fn format(fmt: &CString, args: &[&[u8]]) -> CString {
    cstring(&glib::printf_strs(fmt, args))
}

/// g_string_append_unichar() of a code point below 0x10000
fn push_unichar(s: &mut Vec<u8>, c: u32) {
    if c < 0x80 {
        s.push(c as u8);
    } else if c < 0x800 {
        s.extend([0xc0 | (c >> 6) as u8, 0x80 | (c & 0x3f) as u8]);
    } else {
        s.extend([0xe0 | (c >> 12) as u8, 0x80 | ((c >> 6) & 0x3f) as u8, 0x80 | (c & 0x3f) as u8]);
    }
}

impl Parser<'_> {
    fn at(&self, i: usize) -> u8 {
        self.t.get(self.p + i).copied().unwrap_or(0)
    }

    fn cur(&self) -> u8 {
        self.at(0)
    }

    fn rest(&self) -> &[u8] {
        &self.t[self.p.min(self.t.len())..]
    }

    /// Record the first error (message translated by the caller)
    fn fail(&mut self, message: CString) -> bool {
        if self.error.is_none() {
            self.error = Some((self.line, message));
        }
        false
    }

    /// Spaces and tabs
    fn skip_blank(&mut self) {
        while self.cur() == b' ' || self.cur() == b'\t' {
            self.p += 1;
        }
    }

    fn skip_comment(&mut self) {
        if self.cur() == b'#' {
            while self.cur() != 0 && self.cur() != b'\n' {
                self.p += 1;
            }
        }
    }

    /// Spaces, newlines and comments (inside an array)
    fn skip_space_lines(&mut self) {
        loop {
            self.skip_blank();
            self.skip_comment();
            if self.cur() == b'\r' && self.at(1) == b'\n' {
                self.p += 1;
            }
            if self.cur() != b'\n' {
                return;
            }
            self.p += 1;
            self.line += 1;
        }
    }

    /// The end of a statement: blanks, a comment, then the end of the line
    fn end_of_line(&mut self) -> bool {
        self.skip_blank();
        self.skip_comment();
        if self.cur() == b'\r' {
            self.p += 1;
        }
        if self.cur() == 0 {
            return true;
        }
        if self.cur() != b'\n' {
            return self.fail(tr("unexpected text after the value"));
        }
        self.p += 1;
        self.line += 1;
        true
    }

    /// A string, up to a NUL it may hold (it is used as a C string)
    fn read_string(&mut self) -> Option<Vec<u8>> {
        let quote = self.cur();
        if quote != b'"' && quote != b'\'' {
            self.fail(tr("a string was expected"));
            return None;
        }
        self.p += 1;
        let mut s = Vec::new();
        while self.cur() != quote {
            if self.cur() == 0 || self.cur() == b'\n' {
                self.fail(tr("the string is not closed on its line"));
                return None;
            }
            if quote == b'"' && self.cur() == b'\\' {
                self.p += 1;
                match self.cur() {
                    b'n' => s.push(b'\n'),
                    b't' => s.push(b'\t'),
                    b'r' => s.push(b'\r'),
                    b'"' => s.push(b'"'),
                    b'\\' => s.push(b'\\'),
                    b'u' => {
                        let mut c = 0u32;
                        for i in 1..=4 {
                            let Some(d) = (self.at(i) as char).to_digit(16) else {
                                self.fail(tr("bad \\u escape"));
                                return None;
                            };
                            c = c * 16 + d;
                        }
                        push_unichar(&mut s, c);
                        self.p += 4;
                    }
                    _ => {
                        self.fail(tr("unknown escape in the string"));
                        return None;
                    }
                }
                self.p += 1;
                continue;
            }
            s.push(self.cur());
            self.p += 1;
        }
        self.p += 1;
        Some(glib::until_nul(&s).to_vec())
    }

    fn read_key(&mut self) -> Option<Vec<u8>> {
        if self.cur() == b'"' || self.cur() == b'\'' {
            return self.read_string();
        }
        let start = self.p;
        while self.cur().is_ascii_alphanumeric() || self.cur() == b'_' || self.cur() == b'-' {
            self.p += 1;
        }
        if self.p == start {
            self.fail(tr("a key was expected"));
            return None;
        }
        Some(self.t[start..self.p].to_vec())
    }

    fn read_value(&mut self) -> Option<Value> {
        let c = self.cur();
        if c == b'"' || c == b'\'' {
            return self.read_string().map(Value::Str);
        }
        if self.rest().starts_with(b"true") || self.rest().starts_with(b"false") {
            let b = c == b't';
            self.p += if b { 4 } else { 5 };
            return Some(Value::Bool(b));
        }
        if c == b'[' {
            let mut items = Vec::new();
            self.p += 1;
            self.skip_space_lines();
            while self.cur() != b']' {
                let Some(item) = self.read_string() else {
                    self.fail(tr("an array holds strings only"));
                    return None;
                };
                items.push(item);
                self.skip_space_lines();
                if self.cur() == b',' {
                    self.p += 1;
                    self.skip_space_lines();
                } else if self.cur() != b']' {
                    self.fail(tr("a comma or ] was expected in the array"));
                    return None;
                }
            }
            self.p += 1;
            return Some(Value::Array(items));
        }
        if c == b'{' {
            let mut items = Vec::new();
            self.p += 1;
            self.skip_blank();
            while self.cur() != b'}' {
                let key = self.read_key()?;
                self.skip_blank();
                if self.cur() != b'=' {
                    self.fail(tr("= was expected after the key"));
                    return None;
                }
                self.p += 1;
                self.skip_blank();
                let val = self.read_string()?;
                items.push([&key[..], b"=", &val].concat());
                self.skip_blank();
                if self.cur() == b',' {
                    self.p += 1;
                    self.skip_blank();
                } else if self.cur() != b'}' {
                    self.fail(tr("a comma or } was expected in the table"));
                    return None;
                }
            }
            self.p += 1;
            return Some(Value::Table(items));
        }
        self.fail(tr("a value was expected (a string, true, false, [...] or {...})"));
        None
    }
}

#[derive(Default)]
struct TaskTable {
    /// Of its [[task]]
    line: c_int,
    name: Option<Vec<u8>>,
    command: Option<Vec<u8>>,
    args: Option<Vec<Vec<u8>>>,
    cwd: Option<Vec<u8>>,
    env: Option<Vec<Vec<u8>>>,
    matcher: Option<Vec<u8>>,
    is_default: bool,
}

const KEYS: [&[u8]; 7] = [b"name", b"command", b"args", b"cwd", b"env", b"matcher", b"default"];

/// Put value v in t under key
fn set_key(ps: &mut Parser, t: &mut TaskTable, key: &[u8], v: Value) -> bool {
    if !KEYS.contains(&key) {
        return ps.fail(format(&tr("unknown key %s (name, command, args, cwd, env, matcher, default)"), &[key]));
    }
    let what = match (key, &v) {
        (b"args", Value::Array(_)) | (b"env", Value::Table(_)) | (b"default", Value::Bool(_)) => None,
        (b"args", _) => Some(tr("an array of strings")),
        (b"env", _) => Some(tr("a table of strings")),
        (b"default", _) => Some(tr("true or false")),
        (_, Value::Str(_)) => None,
        _ => Some(tr("a string")),
    };
    if let Some(what) = what {
        return ps.fail(format(&tr("%1$s must be %2$s"), &[key, what.as_bytes()]));
    }
    let seen = match key {
        b"name" => t.name.is_some(),
        b"command" => t.command.is_some(),
        b"args" => t.args.is_some(),
        b"cwd" => t.cwd.is_some(),
        b"env" => t.env.is_some(),
        b"matcher" => t.matcher.is_some(),
        _ => false,
    };
    if seen {
        return ps.fail(format(&tr("%s is given twice"), &[key]));
    }
    match (key, v) {
        (b"name", Value::Str(s)) => t.name = Some(s),
        (b"command", Value::Str(s)) => t.command = Some(s),
        (b"args", Value::Array(a)) => t.args = Some(a),
        (b"cwd", Value::Str(s)) => t.cwd = Some(s),
        (b"env", Value::Table(a)) => t.env = Some(a),
        (b"matcher", Value::Str(s)) => t.matcher = Some(s),
        (_, Value::Bool(b)) => t.is_default = b,
        _ => {}
    }
    true
}

/// A complete task: a name, one command, a matcher that compiles
fn check_table(ps: &mut Parser, t: &TaskTable) -> bool {
    ps.line = t.line;
    if t.name.as_ref().map_or(true, Vec::is_empty) {
        return ps.fail(tr("the task has no name"));
    }
    let has_args = t.args.as_ref().is_some_and(|a| !a.is_empty());
    if t.command.is_some() == has_args {
        return ps.fail(tr("give the task either command or args"));
    }
    if t.command.as_ref().is_some_and(Vec::is_empty) {
        return ps.fail(tr("the command is empty"));
    }
    if let Some(m) = &t.matcher {
        let groups = match regex_groups(m) {
            Ok(groups) => groups,
            Err(why) => return ps.fail(format(&tr("the matcher is not a valid regular expression: %s"), &[&why])),
        };
        if !groups {
            return ps.fail(tr("the matcher needs the groups (?<file>...) and (?<line>...)"));
        }
    }
    true
}

fn table_task(t: &TaskTable, dir: &[u8]) -> TaskDef {
    let mut argv: Vec<Vec<u8>> = Vec::new();
    if let Some(cmd) = &t.command {
        let shell: &[&[u8]] = if cfg!(windows) { &[b"cmd.exe", b"/d", b"/s", b"/c"] } else { &[b"sh", b"-c"] };
        argv.extend(shell.iter().map(|a| a.to_vec()));
        argv.push(cmd.clone());
    } else {
        argv.extend(t.args.iter().flatten().cloned());
    }
    let cwd = match &t.cwd {
        Some(c) => glib::canonicalize_filename(c, Some(dir)),
        None => dir.to_vec(),
    };
    let mut d = TaskDef::new(t.name.as_deref().unwrap_or_default(), &argv, &cwd);
    if let Some(cmd) = &t.command {
        d.detail = Some(cstring(cmd));
        d.shell = true;
    } else {
        d.detail = Some(cstring(&t.args.as_deref().unwrap_or_default().join(&b' ')));
    }
    if let Some(env) = &t.env {
        d.env = env.iter().map(|e| cstring(e)).collect();
    }
    d.matcher = t.matcher.as_deref().map(cstring);
    d
}

/// <dir>/.lookinfiles/tasks.toml
pub fn task_config_path(dir: &[u8]) -> Vec<u8> {
    glib::build_filename(&glib::build_filename(dir, b".lookinfiles"), b"tasks.toml")
}

fn parse(ps: &mut Parser) -> Option<Vec<TaskTable>> {
    let mut tables: Vec<TaskTable> = Vec::new();
    // A byte order mark is not text
    if ps.t.starts_with(b"\xef\xbb\xbf") {
        ps.p += 3;
    }
    while ps.cur() != 0 {
        ps.skip_blank();
        let c = ps.cur();
        if c == b'#' || c == b'\n' || c == b'\r' || c == 0 {
            if !ps.end_of_line() {
                return None;
            }
            continue;
        }
        if c == b'[' {
            if !ps.rest().starts_with(b"[[") {
                ps.fail(tr("only [[task]] tables are known"));
                return None;
            }
            ps.p += 2;
            ps.skip_blank();
            let name = ps.read_key();
            ps.skip_blank();
            let name = name?;
            if name != b"task" || !ps.rest().starts_with(b"]]") {
                ps.fail(tr("only [[task]] tables are known"));
                return None;
            }
            ps.p += 2;
            tables.push(TaskTable { line: ps.line, ..Default::default() });
            if !ps.end_of_line() {
                return None;
            }
            continue;
        }
        let key = ps.read_key()?;
        let Some(t) = tables.last_mut() else {
            ps.fail(tr("a key before the first [[task]]"));
            return None;
        };
        ps.skip_blank();
        if ps.cur() != b'=' {
            ps.fail(tr("= was expected after the key"));
            return None;
        }
        ps.p += 1;
        ps.skip_blank();
        let v = ps.read_value()?;
        if !set_key(ps, t, &key, v) || !ps.end_of_line() {
            return None;
        }
    }
    Some(tables)
}

/// The tasks of the text of a tasks.toml of the folder dir, the default one
/// first; Err: "line <n>: <what is wrong>" (translated)
pub fn task_config_parse(text: &[u8], dir: &[u8]) -> Result<Vec<TaskDef>, Vec<u8>> {
    // the text as a C string: what follows a NUL is not read
    let text = &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())];
    let mut ps = Parser { t: text, p: 0, line: 1, error: None };
    let tables = parse(&mut ps).filter(|tables| tables.iter().all(|t| check_table(&mut ps, t)));
    let Some(tables) = tables else {
        let (line, message) = ps.error.unwrap_or_default();
        // TRANSLATORS: %1$d is a line of .lookinfiles/tasks.toml, %2$s what is wrong there
        return Err(glib::printf(&tr("line %1$d: %2$s"), &[glib::Arg::D(line), glib::Arg::S(message.to_bytes())]));
    };
    let first_default = tables.iter().position(|t| t.is_default);
    let mut tasks: Vec<TaskDef> = first_default.map(|i| table_task(&tables[i], dir)).into_iter().collect();
    for (i, t) in tables.iter().enumerate() {
        if Some(i) != first_default {
            tasks.push(table_task(t, dir));
        }
    }
    Ok(tasks)
}
