//! The tasks a project defines itself, in <project>/.lookinfiles/tasks.toml
//! (tasks/task_config.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::gettext::tr;
use crate::glib::{self};
use crate::tasks::task_def::TaskDef;

/// Ok(the pattern has the groups file and line), Err(why it is no regular
/// expression); g_regex_new() itself, as the pattern may be any bytes
fn regex_groups(pattern: &[u8]) -> Result<bool, gtk4::glib::Error> {
    let re = glib::Regex::compile(pattern, 0)?;
    Ok(re.string_number("file") >= 0 && re.string_number("line") >= 0)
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
    line: i32,
    /// The first error: its line and what is wrong
    error: Option<(i32, String)>,
}

/// A printf of C with string arguments
fn format(fmt: &str, args: &[&[u8]]) -> String {
    crate::glib::lossy(&glib::printf_strs(fmt, args))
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
    fn fail(&mut self, message: String) -> bool {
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
    line: i32,
    name: Option<Vec<u8>>,
    command: Option<Vec<u8>>,
    args: Option<Vec<Vec<u8>>>,
    cwd: Option<Vec<u8>>,
    env: Option<Vec<Vec<u8>>>,
    matcher: Option<Vec<u8>>,
    is_default: bool,
}

const KEYS: [&[u8]; 7] = [b"name", b"command", b"args", b"cwd", b"env", b"matcher", b"default"];

impl Parser<'_> {
    /// Put value v in t under key
    fn set_key(&mut self, t: &mut TaskTable, key: &[u8], v: Value) -> bool {
        if !KEYS.contains(&key) {
            return self.fail(format(&tr("unknown key %s (name, command, args, cwd, env, matcher, default)"), &[key]));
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
            return self.fail(format(&tr("%1$s must be %2$s"), &[key, what.as_bytes()]));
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
            return self.fail(format(&tr("%s is given twice"), &[key]));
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
    fn check_table(&mut self, t: &TaskTable) -> bool {
        self.line = t.line;
        if t.name.as_ref().is_none_or(Vec::is_empty) {
            return self.fail(tr("the task has no name"));
        }
        let has_args = t.args.as_ref().is_some_and(|a| !a.is_empty());
        if t.command.is_some() == has_args {
            return self.fail(tr("give the task either command or args"));
        }
        if t.command.as_ref().is_some_and(Vec::is_empty) {
            return self.fail(tr("the command is empty"));
        }
        if let Some(m) = &t.matcher {
            let groups = match regex_groups(m) {
                Ok(groups) => groups,
                Err(why) => {
                    return self.fail(format(
                        &tr("the matcher is not a valid regular expression: %s"),
                        &[why.message().as_bytes()],
                    ))
                }
            };
            if !groups {
                return self.fail(tr("the matcher needs the groups (?<file>...) and (?<line>...)"));
            }
        }
        true
    }
}

impl TaskTable {
    fn to_task(&self, dir: &[u8]) -> TaskDef {
        let mut argv: Vec<Vec<u8>> = Vec::new();
        if let Some(cmd) = &self.command {
            let shell: &[&[u8]] = if cfg!(windows) { &[b"cmd.exe", b"/d", b"/s", b"/c"] } else { &[b"sh", b"-c"] };
            argv.extend(shell.iter().map(|a| a.to_vec()));
            argv.push(cmd.clone());
        } else {
            argv.extend(self.args.iter().flatten().cloned());
        }
        let cwd = match &self.cwd {
            Some(c) => glib::canonicalize_filename(c, Some(dir)),
            None => dir.to_vec(),
        };
        let mut d = TaskDef::new(self.name.as_deref().unwrap_or_default(), &argv, &cwd);
        if let Some(cmd) = &self.command {
            d.detail = Some(cmd.to_vec());
            d.shell = true;
        } else {
            d.detail = Some(self.args.as_deref().unwrap_or_default().join(&b' '));
        }
        if let Some(env) = &self.env {
            d.env = env.iter().map(|e| e.to_vec()).collect();
        }
        d.matcher = self.matcher.as_deref().map(<[u8]>::to_vec);
        d
    }
}

/// <dir>/.lookinfiles/tasks.toml
pub fn task_config_path(dir: &[u8]) -> Vec<u8> {
    glib::build_filename(&glib::build_filename(dir, b".lookinfiles"), b"tasks.toml")
}

impl Parser<'_> {
    fn parse(&mut self) -> Option<Vec<TaskTable>> {
        let mut tables: Vec<TaskTable> = Vec::new();
        // A byte order mark is not text
        if self.t.starts_with(b"\xef\xbb\xbf") {
            self.p += 3;
        }
        while self.cur() != 0 {
            self.skip_blank();
            let c = self.cur();
            if c == b'#' || c == b'\n' || c == b'\r' || c == 0 {
                if !self.end_of_line() {
                    return None;
                }
                continue;
            }
            if c == b'[' {
                if !self.rest().starts_with(b"[[") {
                    self.fail(tr("only [[task]] tables are known"));
                    return None;
                }
                self.p += 2;
                self.skip_blank();
                let name = self.read_key();
                self.skip_blank();
                let name = name?;
                if name != b"task" || !self.rest().starts_with(b"]]") {
                    self.fail(tr("only [[task]] tables are known"));
                    return None;
                }
                self.p += 2;
                tables.push(TaskTable { line: self.line, ..Default::default() });
                if !self.end_of_line() {
                    return None;
                }
                continue;
            }
            let key = self.read_key()?;
            let Some(t) = tables.last_mut() else {
                self.fail(tr("a key before the first [[task]]"));
                return None;
            };
            self.skip_blank();
            if self.cur() != b'=' {
                self.fail(tr("= was expected after the key"));
                return None;
            }
            self.p += 1;
            self.skip_blank();
            let v = self.read_value()?;
            if !self.set_key(t, &key, v) || !self.end_of_line() {
                return None;
            }
        }
        Some(tables)
    }
}

/// The tasks of the text of a tasks.toml of the folder dir, the default one
/// first; Err: "line <n>: <what is wrong>" (translated)
pub fn task_config_parse(text: &[u8], dir: &[u8]) -> Result<Vec<TaskDef>, ParseError> {
    // the text as a C string: what follows a NUL is not read
    let text = &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())];
    let mut ps = Parser { t: text, p: 0, line: 1, error: None };
    let tables = ps.parse().filter(|tables| tables.iter().all(|t| ps.check_table(t)));
    let Some(tables) = tables else {
        let (line, message) = ps.error.unwrap_or_default();
        // TRANSLATORS: %1$d is a line of .lookinfiles/tasks.toml, %2$s what is wrong there
        return Err(
            glib::printf(&tr("line %1$d: %2$s"), &[glib::Arg::D(line), glib::Arg::S(message.as_bytes())]).into()
        );
    };
    let first_default = tables.iter().position(|t| t.is_default);
    let mut tasks: Vec<TaskDef> = first_default.map(|i| tables[i].to_task(dir)).into_iter().collect();
    for (i, t) in tables.iter().enumerate() {
        if Some(i) != first_default {
            tasks.push(t.to_task(dir));
        }
    }
    Ok(tasks)
}
