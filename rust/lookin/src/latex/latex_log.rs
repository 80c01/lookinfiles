//! Messages of a TeX log (latex/latex_log.rs)

#![forbid(unsafe_code)]

use crate::glib;

/// The kind of a message of a LaTeX log
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LatexMessageKind {
    Error,
    Warning,
    Badbox,
}

/// TeX wraps the lines of its log at max_print_line (79 by default)
const LOG_WRAP: usize = 79;
/// Lines after an error where its "l.12" line is looked for
const CONTEXT_LINES: usize = 12;
/// Lines of box content shown after an overfull / underfull \hbox
const BADBOX_LINES: usize = 12;

/// A message of the log
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub kind: LatexMessageKind,
    pub file: Option<Vec<u8>>,
    pub line: i32,
    pub text: Vec<u8>,
    pub context: Option<Vec<u8>>,
}

/// The lines of the log, those wrapped by TeX joined again (each as C
/// sees it: up to a NUL byte)
fn unwrapped_lines(log: &[u8]) -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    let mut cur: Option<Vec<u8>> = None;
    let mut p = 0;
    while p < log.len() {
        let nl = log[p..].iter().position(|&c| c == b'\n').map(|n| p + n);
        let stop = nl.unwrap_or(log.len());
        let mut l = &log[p..stop];
        if l.last() == Some(&b'\r') {
            l = &l[..l.len() - 1];
        }
        cur.get_or_insert_with(Vec::new).extend_from_slice(l);
        // A full line (bytes for pdfTeX, characters for XeTeX / LuaTeX)
        // continues on the next one
        let wrapped =
            nl.is_some() && (l.len() == LOG_WRAP || (glib::utf8_valid(l) && glib::utf8_strlen(l) == LOG_WRAP));
        if !wrapped {
            lines.push(cur.take().unwrap_or_default());
        }
        p = nl.map_or(log.len(), |n| n + 1);
    }
    if let Some(c) = cur {
        lines.push(c);
    }
    lines.into_iter().map(|l| glib::until_nul(&l).to_vec()).collect()
}

/// Whether s, written after "(" in the log, names a file
fn looks_like_file(s: &[u8]) -> bool {
    const EXTS: [&str; 29] = [
        ".tex",
        ".sty",
        ".cls",
        ".clo",
        ".cfg",
        ".def",
        ".fd",
        ".aux",
        ".toc",
        ".lof",
        ".lot",
        ".bbl",
        ".out",
        ".ltx",
        ".dtx",
        ".ldf",
        ".bib",
        ".nav",
        ".snm",
        ".lua",
        ".mkii",
        ".ind",
        ".gls",
        ".idx",
        ".dict",
        ".tikz",
        ".pgf",
        ".pdf_tex",
        ".code.tex",
    ];
    if s.is_empty() {
        return false;
    }
    if s[0] == b'/' || s[0] == b'~' || (s.len() > 1 && s[0] == b'.' && (s[1] == b'/' || s[1] == b'.')) {
        return true;
    }
    if s.len() > 2 && s[0].is_ascii_alphabetic() && s[1] == b':' && (s[2] == b'/' || s[2] == b'\\') {
        return true;
    }
    EXTS.iter().any(|e| s.len() >= e.len() && s[s.len() - e.len()..].eq_ignore_ascii_case(e.as_bytes()))
}

/// Follow the files opened ("(./file.tex") and closed (")") on a line
fn track_files(stack: &mut Vec<Option<Vec<u8>>>, line: &[u8]) {
    let mut p = 0;
    while p < line.len() {
        if line[p] == b'(' {
            let s = p + 1;
            // A quoted name ("(\"./my file.tex\"") may hold spaces
            if line.get(s) == Some(&b'"') {
                if let Some(q) = line[s + 1..].iter().position(|&c| c == b'"').map(|n| s + 1 + n) {
                    stack.push(Some(line[s + 1..q].to_vec()));
                    p = q + 1;
                    continue;
                }
            }
            let e = s + line[s..].iter().take_while(|&&c| !b" ()[{<".contains(&c)).count();
            stack.push(looks_like_file(&line[s..e]).then(|| line[s..e].to_vec()));
            p = e;
            continue;
        } else if line[p] == b')' {
            stack.pop();
        }
        p += 1;
    }
}

/// The innermost file open
fn current_file(stack: &[Option<Vec<u8>>]) -> Option<Vec<u8>> {
    stack.iter().rev().find_map(|f| f.clone())
}

/// The message, None when it was found already
fn add_message<'a>(
    msgs: &'a mut Vec<Message>,
    kind: LatexMessageKind,
    file: Option<Vec<u8>>,
    line: i32,
    text: &[u8],
) -> Option<&'a mut Message> {
    let text = glib::strip(text).to_vec();
    if msgs.iter().any(|m| m.kind == kind && m.line == line && m.file == file && m.text == text) {
        return None;
    }
    msgs.push(Message { kind, file, line, text, context: None });
    msgs.last_mut()
}

/// "./file.tex:12: message" (-file-line-error): the length of the file
/// name, its line and the offset of the message; None when not one
fn file_line_error(line: &[u8]) -> Option<(usize, i32, usize)> {
    if line.is_empty() || line[0] == b' ' || line[0] == b'!' {
        return None;
    }
    for c in line.iter().enumerate().filter(|(_, &ch)| ch == b':').map(|(i, _)| i) {
        let mut d = c + 1;
        if !line.get(d).is_some_and(u8::is_ascii_digit) {
            continue;
        }
        while line.get(d).is_some_and(u8::is_ascii_digit) {
            d += 1;
        }
        if line.get(d) != Some(&b':') || line.get(d + 1) != Some(&b' ') {
            continue;
        }
        // The name has an extension (after its last directory)
        let name = &line[..c];
        let dot = name.iter().rposition(|&ch| ch == b'.');
        let slash = name.iter().rposition(|&ch| ch == b'/');
        match (dot, slash) {
            (None, _) => return None,
            (Some(dot), Some(slash)) if dot < slash => return None,
            _ => {}
        }
        return Some((c, glib::atoi(&line[c + 1..]), d + 2));
    }
    None
}

/// After an error at lines[i]: the line and source of its "l.12" line
/// within the next lines, and the index of the last line of the error
fn error_context(lines: &[Vec<u8>], i: usize) -> (usize, i32, Option<Vec<u8>>) {
    let mut j = i + 1;
    while j < lines.len() && j <= i + CONTEXT_LINES {
        let l = &lines[j];
        if l.first() == Some(&b'!') || file_line_error(l).is_some() {
            break;
        }
        if !(l.len() > 2 && l[0] == b'l' && l[1] == b'.' && l[2].is_ascii_digit()) {
            j += 1;
            continue;
        }
        let (n, read) = glib::ascii_strtoll(&l[2..]);
        // TeX breaks the source line at the error: the end is on the next line
        let mut src = glib::strip(&l[2 + read..]).to_vec();
        if j + 1 < lines.len() {
            let tail = glib::strip(&lines[j + 1]);
            if !tail.is_empty() {
                src.push(b' ');
                src.extend_from_slice(tail);
            }
            j += 1;
        }
        return (j, n as i32, Some(src));
    }
    (i, 0, None)
}

/// "Package hyperref Warning: text": the name whose continuation lines
/// start with "(name)", and the offset of the text
fn warning_start(line: &[u8]) -> Option<(Vec<u8>, usize)> {
    const PLAIN: [(&str, &str); 4] = [
        ("LaTeX Warning: ", "LaTeX"),
        ("LaTeX Font Warning: ", "Font"),
        ("LaTeX3 Warning: ", "LaTeX3"),
        ("pdfTeX warning: ", "pdfTeX"),
    ];
    for (prefix, name) in PLAIN {
        if line.starts_with(prefix.as_bytes()) {
            return Some((name.as_bytes().to_vec(), prefix.len()));
        }
    }
    let start = if line.starts_with(b"Package ") {
        8
    } else if line.starts_with(b"Class ") {
        6
    } else {
        return None;
    };
    let rest = &line[start..];
    let sp = rest.iter().position(|&c| c == b' ')?;
    if sp == 0 || !rest[sp..].starts_with(b" Warning: ") {
        return None;
    }
    Some((rest[..sp].to_vec(), start + sp + b" Warning: ".len()))
}

/// The line of "... on input line 12." at the end of text (removed from it)
fn input_line(text: &mut Vec<u8>) -> i32 {
    let marker = b" on input line ";
    let Some(at) = text.windows(marker.len()).rposition(|w| w == marker) else { return 0 };
    let n = glib::atoi(&text[at + marker.len()..]);
    if n > 0 {
        text.truncate(at);
    }
    n
}

/// "Overfull \hbox (12.0pt too wide) in paragraph at lines 3--5": the
/// message without its place, and its first line
fn badbox_text(line: &[u8]) -> (Vec<u8>, i32) {
    const PLACES: [&str; 5] =
        [" in paragraph at lines ", " in alignment at lines ", " detected at line ", " at lines ", " at line "];
    let find = |pat: &[u8]| line.windows(pat.len()).position(|w| w == pat);
    let mut cut: Option<usize> = None;
    let mut lineno = 0;
    for place in PLACES {
        if let Some(at) = find(place.as_bytes()) {
            if cut.is_none_or(|c| at < c) {
                cut = Some(at);
                lineno = glib::atoi(&line[at + place.len()..]);
            }
        }
    }
    let cut = cut.unwrap_or_else(|| find(b" has occurred while").unwrap_or(line.len()));
    (line[..cut].to_vec(), lineno)
}

/// The messages of a log, in its order (up to a NUL byte)
pub fn parse(log: &[u8]) -> Vec<Message> {
    let mut msgs = Vec::new();
    let lines = unwrapped_lines(log);
    let mut stack: Vec<Option<Vec<u8>>> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = &lines[i];
        let fle = file_line_error(line);
        if fle.is_some() || line.first() == Some(&b'!') {
            let file = match fle {
                Some((flen, _, _)) => Some(line[..flen].to_vec()),
                None => current_file(&stack),
            };
            let (last, at, context) = error_context(&lines, i);
            let (lineno, text) = match fle {
                Some((_, n, t)) => (if n == 0 { at } else { n }, &line[t..]),
                None => (at, &line[1..]),
            };
            if let Some(m) = add_message(&mut msgs, LatexMessageKind::Error, file, lineno, text) {
                m.context = context;
            }
            i = last;
        } else if let Some((name, text)) = warning_start(line) {
            // Continuation lines: "(hyperref)   more text"
            let mut all = line[text..].to_vec();
            let prefix = [b"(", name.as_slice(), b")"].concat();
            while i + 1 < lines.len() && lines[i + 1].starts_with(&prefix) {
                let more = &lines[i + 1][prefix.len()..];
                let more = &more[more.iter().take_while(|&&c| c == b' ').count()..];
                all.push(b' ');
                all.extend_from_slice(more);
                i += 1;
            }
            let n = input_line(&mut all);
            add_message(&mut msgs, LatexMessageKind::Warning, current_file(&stack), n, &all);
        } else if line.starts_with(b"Overfull \\") || line.starts_with(b"Underfull \\") {
            let (t, lineno) = badbox_text(line);
            add_message(&mut msgs, LatexMessageKind::Badbox, current_file(&stack), lineno, &t);
            // The box content follows (its parentheses are not files), up to a blank line
            if line.windows(5).any(|w| w == b"\\hbox") {
                let mut j = i + 1;
                while j < lines.len() && j <= i + BADBOX_LINES {
                    if lines[j].is_empty() {
                        i = j;
                        break;
                    }
                    j += 1;
                }
            }
        } else {
            track_files(&mut stack, line);
        }
        i += 1;
    }
    msgs
}

/// The messages of a kind
pub fn count(msgs: &[Message], kind: LatexMessageKind) -> usize {
    msgs.iter().filter(|m| m.kind == kind).count()
}
