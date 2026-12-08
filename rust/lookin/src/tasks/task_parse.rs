//! The messages in the output of a build or test command
//! (src/tasks/task_parse.h)

use crate::glib::{self, cstr, cstring, strdup, Gboolean, GPtrArray, Regex, RegexMatch, REGEX_OPTIMIZE};
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::null_mut;

// TaskMsgKind
pub const MSG_ERROR: c_int = 0;
pub const MSG_WARNING: c_int = 1;
pub const MSG_NOTE: c_int = 2;

/// TaskMessage
#[repr(C)]
pub struct TaskMessage {
    pub kind: c_int,
    pub file: *mut c_char,
    pub line: c_int,
    pub column: c_int,
    pub text: *mut c_char,
    pub output_line: u32,
}

extern "C" {
    fn g_path_is_absolute(file_name: *const c_char) -> Gboolean;
}

/// A rust panic waiting for its text on the next line
struct Panic {
    file: Vec<u8>,
    line: c_int,
    column: c_int,
    output_line: u32,
}

/// TaskParser (opaque to C)
pub struct TaskParser {
    /// The command's directory
    base: Vec<u8>,
    /// Directories entered (make, ninja), innermost last
    dirs: Vec<Vec<u8>>,
    /// TaskMessage*, handed to C by task_parser_messages()
    messages: *mut GPtrArray,
    /// Keys of the messages kept
    seen: HashSet<Vec<u8>>,
    /// Lines read
    line_no: u32,
    counts: [u32; 3],
    /// rustc: the head of a message waiting for its "-->" location
    rust_kind: c_int,
    rust_text: Option<Vec<u8>>,
    panic: Option<Panic>,
    /// eslint: the file of the rows that follow
    eslint_file: Option<Vec<u8>>,
    /// Python traceback: the last frame, and the last one in the project
    in_traceback: bool,
    frame_file: Option<Vec<u8>>,
    frame_line: c_int,
    project_frame_file: Option<Vec<u8>>,
    project_frame_line: c_int,
    re_dir: Regex,
    re_place: Regex,
    re_linker: Regex,
    re_rust: Regex,
    re_arrow: Regex,
    re_panic: Regex,
    re_tsc: Regex,
    re_tsc2: Regex,
    re_eslint: Regex,
    re_frame: Regex,
    matchers: Vec<Regex>,
}

unsafe extern "C" fn message_free(m: *mut c_void) {
    let msg = m as *mut TaskMessage;
    glib::g_free((*msg).file.cast());
    glib::g_free((*msg).text.cast());
    glib::g_free(m);
}

fn regex(pattern: &[u8]) -> Regex {
    Regex::new(pattern, REGEX_OPTIMIZE).expect("built-in pattern")
}

fn canonicalize(file: &[u8], relative_to: Option<&[u8]>) -> Vec<u8> {
    let f = cstring(file);
    let r = relative_to.map(cstring);
    // SAFETY: C strings; GLib returns a new string
    unsafe { glib::take(glib::g_canonicalize_filename(f.as_ptr(), r.as_ref().map_or(std::ptr::null(), |r| r.as_ptr()))).unwrap_or_default() }
}

/// # Safety
/// `dir` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn task_parser_new(dir: *const c_char) -> *mut TaskParser {
    let p = TaskParser {
        base: canonicalize(cstr(dir).unwrap_or(b"."), None),
        dirs: Vec::new(),
        messages: glib::g_ptr_array_new_with_free_func(Some(message_free)),
        seen: HashSet::new(),
        line_no: 0,
        counts: [0; 3],
        rust_kind: MSG_ERROR,
        rust_text: None,
        panic: None,
        eslint_file: None,
        in_traceback: false,
        frame_file: None,
        frame_line: 0,
        project_frame_file: None,
        project_frame_line: 0,
        re_dir: regex(b"^(?:\\S*?make(?:\\.exe)?(?:\\[\\d+\\])?|ninja): (Entering|Leaving) directory [`'\xe2\x80\x98\"](.*)['\xe2\x80\x99\"]$"),
        re_place: regex(b"^\\s*((?:[A-Za-z]:)?[^\\s:\"'()<>|*?]+):(\\d+):(?:(\\d+):)?\\s*(?:(fatal error|error|warning|note|remark)\\s*:\\s*)?(.*)$"),
        re_linker: regex(b"^(?:\\S*[/\\\\])?(?:ld|ld\\.\\w+|collect2|lld)(?:\\.exe)?: (.*)$"),
        re_rust: regex(b"^(error|warning)(?:\\[\\w+\\])?: (.+)$"),
        re_arrow: regex(b"^\\s*--> (.+?):(\\d+):(\\d+)$"),
        re_panic: regex(b"panicked at (?:'(.*)', )?(.+?):(\\d+):(\\d+):?$"),
        re_tsc: regex(b"^(.+?)\\((\\d+),(\\d+)\\): (error|warning) (.+)$"),
        re_tsc2: regex(b"^(.+?):(\\d+):(\\d+) - (error|warning) (.+)$"),
        re_eslint: regex(b"^\\s+(\\d+):(\\d+)\\s+(error|warning)\\s+(.+?)\\s*$"),
        re_frame: regex(b"^\\s+File \"(.+)\", line (\\d+)"),
        matchers: Vec::new(),
    };
    Box::into_raw(Box::new(p))
}

/// # Safety
/// `p` is NULL or from task_parser_new().
#[no_mangle]
pub unsafe extern "C" fn task_parser_free(p: *mut TaskParser) {
    if p.is_null() {
        return;
    }
    let p = Box::from_raw(p);
    glib::g_ptr_array_unref(p.messages);
}

/// # Safety
/// `p` is from task_parser_new().
#[no_mangle]
pub unsafe extern "C" fn task_parser_messages(p: *const TaskParser) -> *const GPtrArray {
    (*p).messages
}

/// # Safety
/// `p` is from task_parser_new().
#[no_mangle]
pub unsafe extern "C" fn task_parser_count(p: *const TaskParser, kind: c_int) -> u32 {
    (*p).counts.get(kind as u32 as usize).copied().unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Lines
// ---------------------------------------------------------------------------

fn clean_line(line: &[u8]) -> Vec<u8> {
    let valid = glib::make_valid(line);
    let at = |i: usize| valid.get(i).copied().unwrap_or(0);
    let mut out = Vec::with_capacity(valid.len());
    let mut i = 0;
    while at(i) != 0 {
        let c = at(i);
        if c == 0x1b {
            if at(i + 1) == b'[' {
                // CSI: parameters, then one final byte
                i += 2;
                while at(i) != 0 && !(0x40..=0x7e).contains(&at(i)) {
                    i += 1;
                }
                if at(i) == 0 {
                    break;
                }
            } else if at(i + 1) == b']' {
                // OSC: up to BEL or ESC \
                i += 2;
                while at(i) != 0 && at(i) != 0x07 && !(at(i) == 0x1b && at(i + 1) == b'\\') {
                    i += 1;
                }
                if at(i) == 0 {
                    break;
                }
                if at(i) == 0x1b {
                    i += 1;
                }
            } else if at(i + 1) != 0 {
                i += 1;
            }
        } else if c == b'\r' {
            // A trailing carriage return ends the line; another one starts it again
            if at(i + 1) != 0 {
                out.clear();
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// # Safety
/// `line` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn task_parse_clean_line(line: *const c_char) -> *mut c_char {
    match cstr(line) {
        Some(l) => strdup(&clean_line(l)),
        None => strdup(b""),
    }
}

/// The number of group n ("" or none: 0), as (gint)g_ascii_strtoll()
fn int_of(s: Option<Vec<u8>>) -> c_int {
    match s {
        Some(s) if !s.is_empty() => glib::ascii_strtoll(&s).0 as c_int,
        _ => 0,
    }
}

fn match_int(m: &RegexMatch, group: c_int) -> c_int {
    int_of(m.fetch(group))
}

fn named_int(m: &RegexMatch, name: &CStr) -> c_int {
    int_of(m.fetch_named(name))
}

fn kind_of(word: Option<&[u8]>) -> c_int {
    match word {
        None | Some(b"") => MSG_ERROR,
        Some(w) if w.eq_ignore_ascii_case(b"warning") => MSG_WARNING,
        Some(w) if w.eq_ignore_ascii_case(b"note") || w.eq_ignore_ascii_case(b"remark") => MSG_NOTE,
        Some(_) => MSG_ERROR,
    }
}

/// A file name a tool would write: with a folder or an extension, never a
/// plain word ("Note", "12" of a time of day)
fn looks_like_file(file: &[u8]) -> bool {
    if file.is_empty() {
        return false;
    }
    if file.contains(&b'/') || file.contains(&b'\\') {
        return true;
    }
    let Some(dot) = file.iter().rposition(|&c| c == b'.') else { return false };
    if dot == 0 || dot + 1 == file.len() {
        return false;
    }
    let ext = &file[dot + 1..];
    ext.iter().all(|&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'+' || c == b'-') && ext[0].is_ascii_alphabetic()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

impl TaskParser {
    /// The directory the tool is in
    fn current_dir(&self) -> &[u8] {
        self.dirs.last().unwrap_or(&self.base)
    }

    fn resolve(&self, file: &[u8]) -> Option<Vec<u8>> {
        (!file.is_empty()).then(|| canonicalize(file, Some(self.current_dir())))
    }

    /// Add a message (file as written by the tool); false when it was seen
    /// already
    fn add(&mut self, kind: c_int, file: &[u8], line: c_int, column: c_int, text: &[u8], output_line: u32) -> bool {
        let path = self.resolve(file);
        let stripped = glib::strip(text);
        let mut key = format!("{kind}\x1f").into_bytes();
        key.extend_from_slice(path.as_deref().unwrap_or_default());
        key.extend_from_slice(format!("\x1f{line}\x1f{column}\x1f").as_bytes());
        key.extend_from_slice(stripped);
        if !self.seen.insert(key) {
            return false;
        }
        // SAFETY: a new TaskMessage, its strings from g_malloc()
        unsafe {
            let m = glib::g_malloc0(std::mem::size_of::<TaskMessage>()) as *mut TaskMessage;
            *m = TaskMessage {
                kind,
                file: path.map_or(null_mut(), |p| strdup(&p)),
                line,
                column,
                text: strdup(stripped),
                output_line,
            };
            glib::g_ptr_array_add(self.messages, m.cast());
        }
        self.counts[kind as usize] += 1;
        true
    }

    /// The rustc head waiting for a location is dropped: without one it is
    /// a summary ("could not compile", "aborting due to 2 previous errors")
    fn drop_rust_head(&mut self) {
        self.rust_text = None;
    }

    fn flush_panic(&mut self, text: Option<&[u8]>) -> u32 {
        let Some(m) = self.panic.take() else { return 0 };
        let text = text.filter(|t| !t.is_empty()).unwrap_or(b"panicked");
        self.add(MSG_ERROR, &m.file, m.line, m.column, text, m.output_line) as u32
    }

    fn end_traceback(&mut self, text: Option<&[u8]>, output_line: u32) -> u32 {
        let (file, line) = match &self.project_frame_file {
            Some(f) => (Some(f.clone()), self.project_frame_line),
            None => (self.frame_file.clone(), self.frame_line),
        };
        let mut added = 0;
        if let (Some(file), Some(text)) = (file, text) {
            added = self.add(MSG_ERROR, &file, line, 0, text, output_line) as u32;
        }
        self.in_traceback = false;
        self.frame_file = None;
        self.project_frame_file = None;
        added
    }

    /// A frame of a Python traceback; in the project when under the
    /// command's directory and not in an installed package
    fn add_frame(&mut self, file: &[u8], line: c_int) {
        if file.first() == Some(&b'<') {
            return; // "<frozen importlib._bootstrap>", "<string>"
        }
        self.frame_file = Some(file.to_vec());
        self.frame_line = line;
        let n = self.base.len();
        let in_project = self.resolve(file).is_some_and(|path| {
            path.starts_with(&self.base)
                && matches!(path.get(n), Some(b'/' | b'\\'))
                && !contains(&path, b"site-packages")
                && !contains(&path, b"dist-packages")
        });
        if in_project {
            self.project_frame_file = Some(file.to_vec());
            self.project_frame_line = line;
        }
    }

    /// "file:line[:col]: [kind:] text": true when text is one
    fn feed_place(&mut self, text: &CStr, out_line: u32, added: &mut u32, fallback: c_int) -> bool {
        let Some(m) = self.re_place.find(text) else { return false };
        let file = m.fetch(1).unwrap_or_default();
        if !looks_like_file(&file) {
            return false;
        }
        let word = m.fetch(4);
        let body = m.fetch(5).unwrap_or_default();
        let mut kind = match &word {
            Some(w) if !w.is_empty() => kind_of(Some(w)),
            _ => fallback,
        };
        // Python warnings: "x.py:12: DeprecationWarning: text"
        if word.as_deref().map_or(true, |w| w.is_empty()) {
            let c = body.iter().take_while(|c| c.is_ascii_alphanumeric()).count();
            if c >= 7 && &body[c - 7..c] == b"Warning" && body.get(c) == Some(&b':') {
                kind = MSG_WARNING;
            }
        }
        let (line, column) = (match_int(&m, 2), match_int(&m, 3));
        drop(m);
        if self.add(kind, &file, line, column, &body, out_line) {
            *added += 1;
        }
        true
    }

    /// The matchers of the task: true when one took text
    fn feed_matchers(&mut self, text: &CStr, out_line: u32, added: &mut u32) -> bool {
        let mut found = None;
        for re in &self.matchers {
            let Some(m) = re.find(text) else { continue };
            let file = m.fetch_named(c"file");
            let line = named_int(&m, c"line");
            let Some(file) = file.filter(|f| !f.is_empty() && line > 0) else { continue };
            let lower = m.fetch_named(c"severity").map(|w| w.to_ascii_lowercase());
            let kind = match lower.as_deref() {
                None | Some(b"") => MSG_ERROR,
                Some(w) if w.starts_with(b"warn") => MSG_WARNING,
                Some(w) if w.starts_with(b"note") || w.starts_with(b"info") || w.starts_with(b"hint") || w.starts_with(b"remark") => MSG_NOTE,
                Some(_) => MSG_ERROR,
            };
            let body = m.fetch_named(c"message").filter(|b| !b.is_empty()).unwrap_or_else(|| text.to_bytes().to_vec());
            found = Some((kind, file, line, named_int(&m, c"column"), body));
            break;
        }
        let Some((kind, file, line, column, body)) = found else { return false };
        if self.add(kind, &file, line, column, &body, out_line) {
            *added += 1;
        }
        true
    }

    fn feed(&mut self, raw: &[u8]) -> u32 {
        let text_bytes = clean_line(raw);
        let text_c = CString::new(text_bytes.clone()).unwrap_or_default();
        let text = text_c.as_c_str();
        let out_line = self.line_no;
        self.line_no = self.line_no.wrapping_add(1);
        let mut added = 0;

        // A panic's text is the line after it
        if self.panic.is_some() {
            return self.flush_panic(Some(&text_bytes));
        }

        // The task's own matchers come first
        if self.feed_matchers(text, out_line, &mut added) {
            return added;
        }

        // Python traceback: frames, then the exception unindented
        if text_bytes.starts_with(b"Traceback (most recent call last):") {
            self.in_traceback = true;
            return added;
        }
        if self.in_traceback {
            if let Some(m) = self.re_frame.find(text) {
                let file = m.fetch(1).unwrap_or_default();
                let line = match_int(&m, 2);
                drop(m);
                self.add_frame(&file, line);
            } else if text_bytes.first().is_some_and(|&c| !glib::is_space(c)) {
                added += self.end_traceback(Some(&text_bytes), out_line);
            }
            return added;
        }

        // make / ninja changing directory
        if let Some(m) = self.re_dir.find(text) {
            let verb = m.fetch(1);
            let dir = m.fetch(2).unwrap_or_default();
            drop(m);
            if verb.as_deref() == Some(b"Entering") {
                let d = canonicalize(&dir, Some(self.current_dir()));
                self.dirs.push(d);
            } else {
                self.dirs.pop();
            }
            return added;
        }

        // rustc: the head, then its location
        if let Some(m) = self.re_rust.find(text) {
            self.rust_kind = kind_of(m.fetch(1).as_deref());
            self.rust_text = m.fetch(2);
            return added;
        }
        if let Some(m) = self.re_arrow.find(text) {
            if let Some(head) = self.rust_text.clone() {
                let file = m.fetch(1).unwrap_or_default();
                let (line, column) = (match_int(&m, 2), match_int(&m, 3));
                drop(m);
                if self.add(self.rust_kind, &file, line, column, &head, out_line) {
                    added += 1;
                }
                self.drop_rust_head();
            }
            return added;
        }
        if text_bytes.is_empty() {
            self.drop_rust_head();
            self.eslint_file = None;
            return added;
        }

        // Rust panics: "thread 'main' panicked at src/main.rs:2:5:"
        if let Some(m) = self.re_panic.find(text) {
            let inline = m.fetch(1).unwrap_or_default();
            let file = m.fetch(2).unwrap_or_default();
            let (line, column) = (match_int(&m, 3), match_int(&m, 4));
            drop(m);
            if !inline.is_empty() {
                if self.add(MSG_ERROR, &file, line, column, &inline, out_line) {
                    added += 1;
                }
            } else {
                self.panic = Some(Panic { file, line, column, output_line: out_line });
            }
            return added;
        }

        // tsc
        if let Some(m) = self.re_tsc.find(text).or_else(|| self.re_tsc2.find(text)) {
            let file = m.fetch(1).unwrap_or_default();
            if looks_like_file(&file) && !file.contains(&b' ') {
                let kind = kind_of(m.fetch(4).as_deref());
                let body = m.fetch(5).unwrap_or_default();
                let (line, column) = (match_int(&m, 2), match_int(&m, 3));
                drop(m);
                if self.add(kind, &file, line, column, &body, out_line) {
                    added += 1;
                }
                return added;
            }
        }

        // eslint: the rows under their file
        if let Some(eslint_file) = self.eslint_file.clone() {
            if let Some(m) = self.re_eslint.find(text) {
                let kind = kind_of(m.fetch(3).as_deref());
                let body = m.fetch(4).unwrap_or_default();
                let (line, column) = (match_int(&m, 1), match_int(&m, 2));
                drop(m);
                if self.add(kind, &eslint_file, line, column, &body, out_line) {
                    added += 1;
                }
                return added;
            }
        }
        let drive = text_bytes.first().is_some_and(|c| c.is_ascii_alphabetic()) && text_bytes.get(1) == Some(&b':');
        let first_colon = text_bytes.iter().position(|&c| c == b':');
        // SAFETY: a C string
        if unsafe { g_path_is_absolute(text.as_ptr()) } != 0 && first_colon == drive.then_some(1) {
            self.eslint_file = Some(text_bytes);
            return added;
        }

        // The linker: "/usr/bin/ld: main.c:5: undefined reference to `f'"
        if let Some(m) = self.re_linker.find(text) {
            let rest = CString::new(m.fetch(1).unwrap_or_default()).unwrap_or_default();
            drop(m);
            self.feed_place(&rest, out_line, &mut added, MSG_ERROR);
            return added;
        }

        self.feed_place(text, out_line, &mut added, MSG_ERROR);
        added
    }
}

/// # Safety
/// `p` is from task_parser_new(); `pattern` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn task_parser_add_matcher(p: *mut TaskParser, pattern: *const c_char) -> Gboolean {
    let Some(pattern) = cstr(pattern) else { return 0 };
    let Some(re) = Regex::new(pattern, REGEX_OPTIMIZE) else { return 0 };
    if re.string_number(c"file") < 0 || re.string_number(c"line") < 0 {
        return 0;
    }
    (*p).matchers.push(re);
    1
}

/// # Safety
/// `p` is from task_parser_new(); `line` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn task_parser_feed(p: *mut TaskParser, line: *const c_char) -> u32 {
    (*p).feed(cstr(line).unwrap_or_default())
}

/// # Safety
/// `p` is from task_parser_new().
#[no_mangle]
pub unsafe extern "C" fn task_parser_finish(p: *mut TaskParser) -> u32 {
    let p = &mut *p;
    let mut added = p.flush_panic(None);
    p.drop_rust_head();
    if p.in_traceback {
        added += p.end_traceback(None, p.line_no);
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean() {
        assert_eq!(clean_line(b"\x1b[1;31merror\x1b[0m: x"), b"error: x");
        assert_eq!(clean_line(b"10%\r20%\rdone"), b"done");
        assert_eq!(clean_line(b"text\r"), b"text");
        assert_eq!(clean_line(b"\x1b]8;;http://x\x1b\\link\x1b]8;;\x07"), b"link");
        assert_eq!(clean_line(b"a\x1b"), b"a");
    }

    #[test]
    fn files() {
        assert!(looks_like_file(b"src/a"));
        assert!(looks_like_file(b"a.c"));
        assert!(!looks_like_file(b"Note"));
        assert!(!looks_like_file(b"12.30"));
        assert!(!looks_like_file(b".c"));
    }
}
