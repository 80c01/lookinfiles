//! Unified diffs and patches for the preview (formats/diff_view.rs)

#![forbid(unsafe_code)]

use crate::gettext::ntr;
use crate::glib;
use crate::preview::preview_doc::PreviewStyle;
use crate::preview::preview_doc::{text_width, DocWriter};

#[derive(Clone, Copy, PartialEq)]
enum Line {
    Text,
    File,
    Meta,
    Hunk,
    Context,
    Added,
    Removed,
    NoNewline,
    Binary,
}

#[derive(Default)]
struct State {
    old_left: i32,
    new_left: i32,
    in_file: bool,
}

/// A file of the summary
#[derive(Debug, Default, PartialEq)]
pub struct DiffFileStat {
    pub path: Vec<u8>,
    pub added: u32,
    pub removed: u32,
    pub binary: bool,
}

/// The summary of a diff
#[derive(Debug, Default, PartialEq)]
pub struct DiffSummary {
    pub files: Vec<DiffFileStat>,
    pub subject: Option<Vec<u8>>,
    pub added: u32,
    pub removed: u32,
}

/// "@@ -a,b +c,d @@": the old and new line counts (1 when omitted)
fn parse_hunk(line: &[u8]) -> Option<(i32, i32)> {
    let p = line.strip_prefix(b"@@ -")?;
    let count = |s: &[u8]| -> (i32, usize) {
        let (_, n) = glib::strtol(s);
        if s.get(n) == Some(&b',') {
            let (v, m) = glib::strtol(&s[n + 1..]);
            (v as i32, if m == 0 { n } else { n + 1 + m })
        } else {
            (1, n)
        }
    };
    let (old, end) = count(p);
    let rest = &p[end..];
    let plus = rest.windows(2).position(|w| w == b" +")?;
    let (new, _) = count(&rest[plus + 2..]);
    Some((old, new))
}

impl State {
    fn classify(&mut self, line: &[u8]) -> Line {
        let first = line.first().copied().unwrap_or(0);
        if self.old_left > 0 || self.new_left > 0 {
            match first {
                b'+' => {
                    self.new_left -= 1;
                    return Line::Added;
                }
                b'-' => {
                    self.old_left -= 1;
                    return Line::Removed;
                }
                b' ' | 0 => {
                    self.old_left -= 1;
                    self.new_left -= 1;
                    return Line::Context;
                }
                b'\\' => return Line::NoNewline,
                _ => {
                    // hunk shorter than announced
                    self.old_left = 0;
                    self.new_left = 0;
                }
            }
        }
        if let Some((old, new)) = parse_hunk(line) {
            self.old_left = old;
            self.new_left = new;
            self.in_file = true;
            return Line::Hunk;
        }
        if first == b'\\' {
            return Line::NoNewline;
        }
        let has = |p: &str| line.starts_with(p.as_bytes());
        if has("diff ") || has("Index: ") {
            self.in_file = true;
            return Line::File;
        }
        if has("--- ") || has("+++ ") {
            self.in_file = true;
            return Line::Meta;
        }
        if has("Binary files ") || has("GIT binary patch") {
            return Line::Binary;
        }
        const META: [&str; 10] = [
            "index ",
            "new file mode",
            "deleted file mode",
            "old mode",
            "new mode",
            "similarity index",
            "dissimilarity index",
            "rename ",
            "copy ",
            "====",
        ];
        if self.in_file && META.iter().any(|p| has(p)) {
            return Line::Meta;
        }
        if has("From ") || has("-- ") {
            self.in_file = false; // next patch of a series, or the signature
        }
        Line::Text
    }
}

/// Path of a "--- a/x" / "+++ b/x" line: prefix stripped, date after a tab dropped
fn header_path(line: &[u8]) -> Vec<u8> {
    let p = &line[4..];
    let p = &p[..p.iter().position(|&c| c == b'\t').unwrap_or(p.len())];
    let p = &p[..p.iter().rposition(|&c| !glib::is_space(c)).map_or(0, |e| e + 1)];
    match p {
        [b'a' | b'b', b'/', rest @ ..] => rest.to_vec(),
        _ => p.to_vec(),
    }
}

/// Path of "diff --git a/x b/y" (y) or "Index: x"
fn file_line_path(line: &[u8]) -> Vec<u8> {
    if let Some(rest) = line.strip_prefix(b"Index: ") {
        return glib::strip(rest).to_vec();
    }
    let b = line.windows(3).position(|w| w == b" b/");
    if let (true, Some(b)) = (line.starts_with(b"diff --git "), b) {
        return line[b + 3..].to_vec();
    }
    line.iter().rposition(|&c| c == b' ').map_or(line.to_vec(), |l| line[l + 1..].to_vec())
}

/// The lines of text, a final '\r' of each dropped
fn lines(text: &[u8]) -> Vec<&[u8]> {
    text.split(|&c| c == b'\n').map(|l| l.strip_suffix(b"\r").unwrap_or(l)).collect()
}

/// The files a diff changes and its counts (the text up to a NUL, as C read
/// it); None when it changes no file
pub fn diff_summarize(text: &[u8]) -> Option<DiffSummary> {
    let text = glib::until_nul(text);
    let mut s = DiffSummary::default();
    let mut st = State::default();
    let (mut hunks, mut file_from_header) = (false, false); // current file came from diff/Index:
    for line in lines(text) {
        let ty = st.classify(line);
        match ty {
            Line::File => {
                s.files.push(DiffFileStat { path: file_line_path(line), ..Default::default() });
                file_from_header = true;
            }
            Line::Meta => {
                if line.starts_with(b"--- ") && !file_from_header {
                    s.files.push(DiffFileStat { path: header_path(line), ..Default::default() });
                } else if line.starts_with(b"+++ ") {
                    if let Some(f) = s.files.last_mut() {
                        let path = header_path(line);
                        if path != b"/dev/null" {
                            f.path = path;
                        }
                        file_from_header = false;
                    }
                }
            }
            Line::Hunk => {
                hunks = true;
                file_from_header = false;
            }
            Line::Added => {
                if let Some(f) = s.files.last_mut() {
                    f.added = f.added.wrapping_add(1);
                }
                s.added = s.added.wrapping_add(1);
            }
            Line::Removed => {
                if let Some(f) = s.files.last_mut() {
                    f.removed = f.removed.wrapping_add(1);
                }
                s.removed = s.removed.wrapping_add(1);
            }
            Line::Binary => {
                if let Some(f) = s.files.last_mut() {
                    f.binary = true;
                }
            }
            Line::Text => {
                if s.subject.is_none() {
                    s.subject = line.strip_prefix(b"Subject: ").map(<[u8]>::to_vec);
                }
            }
            _ => {}
        }
    }
    let binary = s.files.iter().any(|f| f.binary);
    (!s.files.is_empty() && (hunks || binary)).then_some(s)
}

fn append(doc: &mut DocWriter, style: PreviewStyle, text: &[u8]) {
    doc.append_styled(style, glib::until_nul(text));
}

fn append_counts(doc: &mut DocWriter, added: u32, removed: u32) {
    append(doc, PreviewStyle::Success, format!("+{added}").as_bytes());
    append(doc, PreviewStyle::Plain, b" ");
    append(doc, PreviewStyle::Error, format!("−{removed}").as_bytes());
}

fn append_summary(doc: &mut DocWriter, s: &DiffSummary) {
    if let Some(subject) = &s.subject {
        append(doc, PreviewStyle::Title, subject);
        doc.append(b"\n");
    }
    let start = doc.offset();
    let n = s.files.len() as u32;
    append(doc, PreviewStyle::Plain, &glib::printf_u(&ntr("%u file changed, ", "%u files changed, ", n as u64), &[n]));
    append_counts(doc, s.added, s.removed);
    doc.append(b"\n");
    let end = doc.offset();
    doc.add_span(start, end, PreviewStyle::Bold);
    let width = s.files.iter().map(|f| text_width(&f.path)).max().unwrap_or(0).min(60);
    for f in &s.files {
        append(doc, PreviewStyle::Plain, b"  ");
        append(doc, PreviewStyle::File, &f.path);
        for _ in text_width(&f.path)..width + 2 {
            doc.append(b" ");
        }
        if f.binary {
            append(doc, PreviewStyle::Dim, b"binary");
        } else {
            append_counts(doc, f.added, f.removed);
        }
        doc.append(b"\n");
    }
    doc.append(b"\n");
}

/// Writes a diff, its summary first; false (nothing written) when it
/// changes no file
pub fn diff_view_append(doc: &mut DocWriter, text: &[u8]) -> bool {
    let all = glib::until_nul(text);
    let Some(summary) = diff_summarize(all) else { return false };
    append_summary(doc, &summary);
    let mut st = State::default();
    let mut ls = lines(all);
    if all.is_empty() || all.ends_with(b"\n") {
        ls.pop(); // text ends with a line break
    }
    for (i, &line) in ls.iter().enumerate() {
        let style = match st.classify(line) {
            Line::File => {
                if i > 0 && !ls[i - 1].is_empty() {
                    doc.append(b"\n");
                }
                PreviewStyle::File
            }
            Line::Meta | Line::NoNewline | Line::Binary => PreviewStyle::Dim,
            Line::Hunk => PreviewStyle::Hunk,
            Line::Added => PreviewStyle::Added,
            Line::Removed => PreviewStyle::Removed,
            Line::Text if line.starts_with(b"Subject: ") => PreviewStyle::Bold,
            Line::Text if line.starts_with(b"From ") || line.starts_with(b"From: ") || line.starts_with(b"Date: ") => {
                PreviewStyle::Dim
            }
            _ => PreviewStyle::Plain,
        };
        // Whole-line backgrounds cover the line break too
        let start = doc.offset();
        doc.append(line);
        doc.append(b"\n");
        let end = doc.offset();
        doc.add_span(start, end, style);
    }
    true
}
