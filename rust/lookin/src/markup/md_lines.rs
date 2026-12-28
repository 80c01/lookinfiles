//! Markdown being written by the readers of the other light markups (rst.rs,
//! asciidoc.rs): its lines with those of the source, its inline markup
//! (markup/md_lines.rs)

#![forbid(unsafe_code)]

/// Blocks inside one another at most: deeper ones are left out
pub const MAX_DEPTH: u32 = 16;
/// Bytes that the names standing for a text add to a document at most: a
/// text that names itself, or ten others that do the same, has no end
pub const MAX_EXPANDED: usize = 1 << 20;
/// Cells of a table at most: each row has as many as the longest one
const MAX_CELLS: usize = 1 << 20;

/// A line of Markdown and the source line it comes from
#[derive(Clone, Debug, PartialEq)]
pub struct MdLine {
    pub source: usize,
    pub text: String,
    /// Code or a table: neither indented nor quoted
    pub raw: bool,
}

/// Markdown being written
#[derive(Debug, Default)]
pub struct MdLines(pub Vec<MdLine>);

impl MdLines {
    pub fn text(&mut self, source: usize, text: impl Into<String>) {
        // (a line of its own: no break inside)
        let text = text.into().replace(['\n', '\r'], " ");
        self.0.push(MdLine { source, text, raw: false });
    }

    fn raw(&mut self, source: usize, text: impl Into<String>) {
        self.0.push(MdLine { source, text: text.into(), raw: true });
    }

    /// A blank line, once
    pub fn gap(&mut self, source: usize) {
        if self.0.last().is_some_and(|l| l.raw || !l.text.is_empty()) {
            self.text(source, "");
        }
    }

    /// A block of its own: between blank lines
    pub fn block(&mut self, source: usize, text: impl Into<String>) {
        self.gap(source);
        self.text(source, text);
        self.gap(source);
    }

    /// Code in a fence longer than those it holds; its first line is at source
    pub fn code(&mut self, source: usize, language: &str, lines: &[&str]) {
        let longest = lines.iter().map(|l| l.trim_start().bytes().take_while(|&b| b == b'`').count()).max();
        let fence = "`".repeat(longest.unwrap_or(0).max(2) + 1);
        let language: String = language.chars().filter(|c| !c.is_whitespace() && *c != '`').collect();
        self.gap(source);
        self.raw(source, format!("{fence}{language}"));
        for (i, line) in lines.iter().enumerate() {
            self.raw(source + i, *line);
        }
        self.raw(source + lines.len(), fence);
        self.gap(source + lines.len());
    }

    /// A table: the first row is its header
    pub fn table(&mut self, source: usize, rows: &[Vec<String>]) {
        let Some(n) = rows.iter().map(Vec::len).max().filter(|&n| n > 0) else { return };
        let n = n.min(MAX_CELLS / rows.len()).max(1);
        self.gap(source);
        for (i, row) in rows.iter().enumerate() {
            let cells = (0..n).map(|c| row.get(c).map_or(String::new(), |t| t.replace('|', "\\|").replace('\n', " ")));
            // (a space at least: a row ends at an empty last cell)
            self.raw(source + i, format!("| {} |", cells.collect::<Vec<_>>().join(" | ")));
            if i == 0 {
                self.raw(source, format!("|{}", "---|".repeat(n)));
            }
        }
        self.gap(source + rows.len());
    }

    /// The lines of an item after its marker, its next lines under it
    pub fn item(&mut self, source: usize, marker: &str, body: MdLines) {
        let mut body = body.0.into_iter().peekable();
        let first = body.next_if(|l| !l.raw && !is_item(&l.text)).map_or(String::new(), |l| l.text);
        self.text(source, format!("{marker} {first}"));
        self.under(body);
    }

    /// Lines indented by a level of a list
    pub fn under(&mut self, body: impl IntoIterator<Item = MdLine>) {
        for mut line in body {
            if !line.raw && !line.text.is_empty() {
                line.text.insert_str(0, "  ");
            }
            self.0.push(line);
        }
    }

    /// The lines quoted, under a title of GitHub ("NOTE") when there is one
    pub fn quote(&mut self, source: usize, alert: Option<&str>, body: MdLines) {
        self.gap(source);
        if let Some(alert) = alert {
            self.text(source, format!("> [!{alert}]"));
        }
        let mut body = body.0;
        while body.last().is_some_and(|l| !l.raw && l.text.is_empty()) {
            body.pop();
        }
        for mut line in body {
            if !line.raw {
                // (a quotation holds text only: a list keeps its look)
                let item = line.text.trim_start().strip_prefix("- ").map(|t| format!("• {t}"));
                line.text = format!("> {}", item.unwrap_or(line.text));
            }
            self.0.push(line);
        }
        self.gap(source);
    }
}

/// The first line of an item of a list
pub fn is_item(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with("- ") || text.split_once(". ").is_some_and(|(n, _)| is_number(n))
}

pub fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// The character at a byte offset
pub fn char_at(text: &str, at: usize) -> Option<char> {
    text.get(at..)?.chars().next()
}

/// The text up to some way after at: a markup is not looked for further (an
/// unclosed one would be, from each place that opens one)
pub fn window(text: &str, at: usize) -> &str {
    let mut end = (at + 4096).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Plain text, nothing in it read as Markdown
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        // ("\[" and "\(" would be formulas: "](" alone makes a link)
        if matches!(c, '\\' | '*' | '_' | '`' | '$' | '<' | '&' | '~') || (c == '(' && out.ends_with(']')) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A line of text that starts no block of Markdown
pub fn paragraph(text: &str) -> String {
    let text = text.trim();
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let marker = digits > 0 && text[digits..].starts_with(['.', ')']);
    if marker && (text.len() == digits + 1 || text[digits + 1..].starts_with(' ')) {
        return format!("{}\\{}", &text[..digits], &text[digits..]);
    }
    let starts = text.starts_with(['#', '>', '|', '+', '=', '-']);
    format!("{}{text}", if starts { "\\" } else { "" })
}

/// Text in the code font
pub fn code_span(text: &str) -> String {
    match text.trim() {
        "" => String::new(),
        t if t.contains("``") => escape(t),
        t if t.contains('`') => format!("`` {t} ``"),
        t => format!("`{t}`"),
    }
}

/// Text (Markdown already) in italics (mark "*") or bold ("**")
pub fn emphasis(text: &str, mark: &str) -> String {
    let mark = if mark == "*" && text.contains('*') { "_" } else { mark };
    if text.is_empty() {
        String::new()
    } else {
        format!("{mark}{text}{mark}")
    }
}

/// A link; label is Markdown already
pub fn link(label: &str, url: &str) -> String {
    let url = url.trim().replace(' ', "%20").replace('(', "%28").replace(')', "%29");
    let label = if label.trim().is_empty() { escape(&url) } else { label.trim().to_owned() };
    format!("[{label}]({url})")
}

pub fn image(alt: &str, url: &str) -> String {
    let alt = alt.replace(['[', ']', '\n'], " ");
    let url = url.trim().replace(' ', "%20").replace('(', "%28").replace(')', "%29");
    format!("![{}]({url})", alt.trim())
}

/// The end of the web address at the start of text, without the
/// punctuation that ends a sentence; None when there is none
pub fn url_end(text: &str) -> Option<usize> {
    let scheme = ["https://", "http://", "ftp://", "mailto:"].into_iter().find(|s| text.starts_with(s))?;
    let stop = |c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`' | '[' | ']' | '|' | '\\');
    let end = text.find(stop).unwrap_or(text.len());
    let end = text[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', ')', '*', '_']).len();
    (end > scheme.len()).then_some(end)
}
