//! AsciiDoc turned into Markdown (markup/asciidoc.rs): the blocks and the
//! inline markup of Asciidoctor, without its extensions. Included files are
//! named, not read.

#![forbid(unsafe_code)]

use crate::markup::md_lines::{
    char_at, code_span, emphasis, escape, image, is_number, link, paragraph, url_end, window, MdLines, MAX_DEPTH,
    MAX_EXPANDED,
};
use std::cell::Cell;
use std::collections::HashMap;

type Line<'a> = (usize, &'a str);

/// What the lines before a block say of it: [source,rust], .Title
#[derive(Default)]
struct BlockInfo {
    /// The first word: source, NOTE, quote, verse...
    style: String,
    /// The words between the commas
    parts: Vec<String>,
    title: String,
}

impl BlockInfo {
    /// The value of name=value
    fn named(&self, name: &str) -> Option<&str> {
        self.parts.iter().filter_map(|p| p.split_once('=')).find(|p| p.0.trim() == name).map(|p| p.1.trim_matches('"'))
    }

    fn has_option(&self, name: &str) -> bool {
        let short = format!("%{name}");
        self.parts.iter().any(|p| p.contains(&short))
            || self.named("options").or(self.named("opts")).is_some_and(|o| o.contains(name))
    }
}

struct Adoc {
    attributes: HashMap<String, String>,
    /// The bytes they added
    expanded: Cell<usize>,
}

/// The attributes known without being set
const BUILT_IN: [(&str, &str); 14] = [
    ("nbsp", "\u{a0}"),
    ("zwsp", "\u{200b}"),
    ("apos", "'"),
    ("quot", "\""),
    ("lsquo", "‘"),
    ("rsquo", "’"),
    ("ldquo", "“"),
    ("rdquo", "”"),
    ("amp", "&"),
    ("lt", "<"),
    ("gt", ">"),
    ("plus", "+"),
    ("empty", ""),
    ("sp", " "),
];

fn alert_of(name: &str) -> Option<&'static str> {
    ["NOTE", "TIP", "IMPORTANT", "WARNING", "CAUTION"].into_iter().find(|a| *a == name)
}

/// ":name: value": the name and the value (a name with "!" is unset)
fn attribute(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.strip_prefix(':')?.split_once(':')?;
    let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '!');
    let ends = value.is_empty() || value.starts_with(' ');
    (!name.is_empty() && name.chars().all(valid) && ends).then_some((name, value.trim()))
}

/// The delimiter of a block: a line of four times the same character or
/// more (two for "--", three for "```" and "|===")
fn delimiter(line: &str) -> Option<char> {
    if line == "--" {
        return Some('o');
    }
    if line.starts_with("```") {
        return Some('`');
    }
    if let Some(rest) = line.strip_prefix(['|', ',', ':', '!']) {
        return (rest.len() >= 3 && rest.bytes().all(|b| b == b'=')).then_some('|');
    }
    let first = line.chars().next().filter(|c| "-.=*_+/".contains(*c))?;
    (line.len() >= 4 && line.chars().all(|c| c == first)).then_some(first)
}

/// "== Title": its level (1 for "=") and its text
fn title(line: &str) -> Option<(usize, &str)> {
    let mark = line.chars().next().filter(|c| matches!(c, '=' | '#'))?;
    let level = line.chars().take_while(|&c| c == mark).count();
    let text = line[level..].strip_prefix(' ')?.trim();
    (level <= 6 && !text.is_empty()).then_some((level, text))
}

/// "name::target[attributes]" alone on its line
fn block_macro(line: &str) -> Option<(&str, &str, &str)> {
    let (name, rest) = line.split_once("::")?;
    let (target, attributes) = rest.strip_suffix(']')?.split_once('[')?;
    let valid = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric());
    (valid && !target.starts_with(' ')).then_some((name, target, attributes))
}

/// The marker of an item: its kind (the marker itself), its length with the
/// spaces, whether it is numbered
fn list_marker(line: &str) -> Option<(&str, usize, bool)> {
    let first = line.chars().next()?;
    let n = match first {
        '*' | '.' => line.chars().take_while(|&c| c == first).count(),
        '-' => 1,
        '<' => line.find('>').filter(|&e| is_number(&line[1..e]) || &line[1..e] == ".")? + 1,
        _ if first.is_ascii_digit() => {
            let digits = line.bytes().take_while(u8::is_ascii_digit).count();
            line[digits..].starts_with('.').then_some(digits + 1)?
        }
        _ => return None,
    };
    let rest = &line[n..];
    if !rest.starts_with(' ') || rest.trim().is_empty() || n > 6 && first != '<' {
        return None;
    }
    // (the items "1." and "2.", "<1>" and "<2>" are of one list)
    let kind = match first {
        '<' => "<",
        '*' | '.' | '-' => &line[..n],
        _ => "1",
    };
    Some((kind, n + rest.len() - rest.trim_start().len(), first != '*' && first != '-'))
}

/// "term:: text": the term, the marker, the text
fn term(line: &str) -> Option<(&str, &str, &str)> {
    let at = line.match_indices("::").map(|m| m.0).find(|&at| {
        let after = line[at..].trim_start_matches(':');
        at > 0 && (after.is_empty() || after.starts_with(' '))
    });
    let (at, mark) = match at {
        Some(at) => (at, line[at..].len() - line[at..].trim_start_matches(':').len()),
        None => {
            (line.find(";;").filter(|&a| a > 0 && (line[a + 2..].is_empty() || line[a + 2..].starts_with(' ')))?, 2)
        }
    };
    (mark <= 4).then(|| (line[..at].trim(), &line[at..at + mark], line[at + mark..].trim()))
}

/// The words of "[a,b=\"c, d\"]"
fn split_attributes(text: &str) -> Vec<String> {
    let (mut parts, mut part, mut quoted) = (Vec::new(), String::new(), false);
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                part.push(c);
            }
            ',' if !quoted => parts.push(std::mem::take(&mut part).trim().to_owned()),
            _ => part.push(c),
        }
    }
    parts.push(part.trim().to_owned());
    parts
}

/// The label of a link or a picture: its first word without a name
fn label_of(attributes: &str) -> String {
    if !attributes.contains('=') {
        return attributes.trim().trim_matches('"').trim_end_matches('^').to_owned();
    }
    let parts = split_attributes(attributes);
    let first = parts.first().filter(|p| p.starts_with('"') || !p.contains('='));
    first.map_or(String::new(), |p| p.trim_matches('"').trim_end_matches('^').to_owned())
}

/// The text of a picture: the words before the first comma
fn alt_of(attributes: &str) -> String {
    let first = split_attributes(attributes).swap_remove(0);
    if first.contains('=') && !first.starts_with('"') {
        String::new()
    } else {
        first.trim_matches('"').to_owned()
    }
}

impl Adoc {
    /// The text with the {attributes} replaced
    fn expand(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find('{') {
            let (before, open) = rest.split_at(at);
            out.push_str(before);
            let name = open[1..]
                .split_once('}')
                .map(|n| n.0)
                .filter(|n| n.len() <= 80 && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')));
            let value = name.and_then(|n| {
                let set = self.attributes.get(&n.to_ascii_lowercase()).map(String::as_str);
                Some((n, set.or_else(|| BUILT_IN.iter().find(|b| b.0 == n).map(|b| b.1))?))
            });
            match value.filter(|_| !before.ends_with('\\') && self.expanded.get() < MAX_EXPANDED) {
                Some((name, value)) => {
                    self.expanded.set(self.expanded.get() + value.len() + 1);
                    out.push_str(value);
                    rest = &open[name.len() + 2..];
                }
                None => {
                    out.push('{');
                    rest = &open[1..];
                }
            }
        }
        out.push_str(rest);
        out
    }

    fn inline(&self, text: &str) -> String {
        self.format(&self.expand(text), 0)
    }

    /// The inline markup of a paragraph, its attributes replaced
    fn format(&self, s: &str, depth: u32) -> String {
        let mut out = String::with_capacity(s.len() + 16);
        let mut plain = 0;
        let mut i = 0;
        while let Some(c) = char_at(s, i) {
            let opens = s[..i].chars().next_back().is_none_or(|b| !b.is_alphanumeric() && b != '\\');
            let found = if depth < MAX_DEPTH { self.format_at(s, i, c, opens, depth) } else { None };
            if let Some((end, text)) = found {
                out.push_str(&escape(&s[plain..i]));
                out.push_str(&text);
                i = end.max(i + c.len_utf8());
                plain = i;
            } else if c.is_alphanumeric() {
                i += s[i..].find(|c: char| !c.is_alphanumeric()).unwrap_or(s.len() - i);
            } else {
                i += c.len_utf8();
            }
        }
        out.push_str(&escape(&s[plain..]));
        out
    }

    /// The markup at i: where it ends and its Markdown
    fn format_at(&self, s: &str, i: usize, c: char, opens: bool, depth: u32) -> Option<(usize, String)> {
        let s = window(s, i);
        let rest = &s[i..];
        let next = char_at(rest, c.len_utf8());
        match c {
            // An escaped markup is text
            '\\' => {
                let next = next.filter(|n| "*_`#^~<{[+\\".contains(*n) || n.is_ascii_lowercase())?;
                let marked = next.is_ascii_lowercase() && !(url_end(&rest[1..]).is_some() || rest[1..].contains(":"));
                if marked {
                    return None;
                }
                let end = if next.is_ascii_lowercase() {
                    rest.find(char::is_whitespace).unwrap_or(rest.len())
                } else {
                    1 + next.len_utf8()
                };
                Some((i + end, escape(&rest[1..end])))
            }
            '*' | '_' | '`' | '#' | '+' => {
                let double = next == Some(c);
                let n = if double { 2 } else { 1 };
                if !double && !opens {
                    return None;
                }
                let mark = &rest[..n];
                let inner_at = i + n;
                if !double && char_at(s, inner_at)?.is_whitespace() {
                    return None;
                }
                let mut at = inner_at;
                let end = loop {
                    at += s.get(at..)?.find(mark)?;
                    let after = char_at(s, at + n);
                    let closes = double
                        || (after.is_none_or(|a| !a.is_alphanumeric() && a != c)
                            && !s[..at].ends_with(char::is_whitespace));
                    if at > inner_at && closes {
                        break at;
                    }
                    at += n;
                };
                let inner = &s[inner_at..end];
                let text = match c {
                    '*' => emphasis(&self.format(inner, depth + 1), "**"),
                    '_' => emphasis(&self.format(inner, depth + 1), "*"),
                    // `+literal+`
                    '`' => code_span(inner.strip_prefix('+').and_then(|t| t.strip_suffix('+')).unwrap_or(inner)),
                    '#' => self.format(inner, depth + 1),
                    _ => escape(inner),
                };
                Some((end + n, text))
            }
            // Superscript and subscript: as text
            '^' | '~' => {
                let end = rest[1..].find(c).filter(|&e| e > 0 && !rest[1..=e].contains(char::is_whitespace))? + 1;
                Some((i + end + 1, self.format(&rest[1..end], depth + 1)))
            }
            // A role before a marked text: [.lead]#text#
            '[' if rest.starts_with("[.") || rest.starts_with("[[") => {
                let anchor = rest.starts_with("[[");
                let end = rest.find(if anchor { "]]" } else { "]" })? + if anchor { 2 } else { 1 };
                (anchor || rest[end..].starts_with(['#', '*', '_', '`'])).then(|| (i + end, String::new()))
            }
            '<' if rest.starts_with("<<") => {
                let end = rest.find(">>")?;
                let (id, label) = rest[2..end].split_once(',').unwrap_or((&rest[2..end], ""));
                let shown = if label.trim().is_empty() { id.trim_start_matches('#') } else { label.trim() };
                Some((i + end + 2, self.format(shown, depth + 1)))
            }
            // <https://...>
            '<' => {
                let n = url_end(&rest[1..])?;
                rest[1 + n..].starts_with('>').then(|| (i + n + 2, link("", &rest[1..=n])))
            }
            '"' | '\'' if next == Some('`') => {
                let end = rest[2..].find(&format!("`{c}"))? + 2;
                let (open, close) = if c == '"' { ('“', '”') } else { ('‘', '’') };
                Some((i + end + 2, format!("{open}{}{close}", self.format(&rest[2..end], depth + 1))))
            }
            '(' => {
                let sign =
                    [("(C)", "©"), ("(R)", "®"), ("(TM)", "™")].into_iter().find(|(t, _)| rest.starts_with(t))?;
                Some((i + sign.0.len(), sign.1.to_owned()))
            }
            '-' if rest.starts_with("--") && !rest.starts_with("---") => {
                let spaced = s[..i].ends_with(' ') && rest[2..].starts_with(' ');
                let inside = s[..i].ends_with(char::is_alphanumeric) && rest[2..].starts_with(char::is_alphanumeric);
                (spaced || inside).then(|| (i + 2, "—".to_owned()))
            }
            '-' if rest.starts_with("->") => Some((i + 2, "→".to_owned())),
            '=' if rest.starts_with("=>") => Some((i + 2, "⇒".to_owned())),
            '.' if rest.starts_with("...") => Some((i + 3, "…".to_owned())),
            _ if c.is_ascii_lowercase() && opens => self.macro_at(s, i, depth),
            _ => None,
        }
    }

    /// An address or an inline macro ("name:target[text]") at i
    fn macro_at(&self, s: &str, i: usize, depth: u32) -> Option<(usize, String)> {
        let rest = &s[i..];
        // The text in brackets at the start of a string; "\]" does not end it
        let bracket = |t: &str| -> Option<usize> {
            let mut at = 1;
            loop {
                at += t.get(at..)?.find(']')?;
                if !t[..at].ends_with('\\') {
                    return t.starts_with('[').then_some(at);
                }
                at += 1;
            }
        };
        if let Some(n) = url_end(rest) {
            let whole =
                rest.find(|c: char| c.is_whitespace() || matches!(c, '[' | '<' | '>' | '"')).unwrap_or(rest.len());
            if let Some(close) = bracket(&rest[whole..]) {
                let label = self.format(&label_of(&rest[whole + 1..whole + close]), depth + 1);
                let shown = if label.is_empty() { escape(&rest[..whole]) } else { label };
                return Some((i + whole + close + 1, link(&shown, &rest[..whole])));
            }
            return Some((i + n, link(&escape(&rest[..n]), &rest[..n])));
        }
        let name = &rest[..rest.find(|c: char| !c.is_ascii_lowercase())?];
        let known = matches!(
            name,
            "link"
                | "xref"
                | "image"
                | "icon"
                | "kbd"
                | "btn"
                | "menu"
                | "footnote"
                | "stem"
                | "latexmath"
                | "asciimath"
                | "pass"
                | "anchor"
                | "indexterm"
        );
        let after = rest[name.len()..].strip_prefix(':').filter(|_| known)?;
        let open = after.find(|c: char| c == '[' || c.is_whitespace())?;
        let close = bracket(&after[open..])?;
        let (target, inner) = (&after[..open], &after[open + 1..open + close]);
        let end = i + name.len() + 1 + open + close + 1;
        let text = match name {
            "link" => link(&self.format(&label_of(inner), depth + 1), target),
            "xref" => {
                let shown = if inner.is_empty() { target.trim_start_matches('#') } else { inner };
                self.format(shown, depth + 1)
            }
            "image" => image(&alt_of(inner), &self.picture(target)),
            "kbd" | "btn" => code_span(inner),
            "menu" => code_span(&if inner.is_empty() { target.to_owned() } else { format!("{target} > {inner}") }),
            "footnote" => format!("({})", self.format(inner, depth + 1)),
            "stem" | "latexmath" => format!("${}$", inner.trim()),
            "asciimath" => code_span(inner),
            "pass" => escape(inner),
            _ => String::new(),
        };
        Some((end, text))
    }

    /// The path of a picture, in the folder that :imagesdir: gives
    fn picture(&self, target: &str) -> String {
        match self.attributes.get("imagesdir").filter(|d| !d.is_empty() && url_end(target).is_none()) {
            Some(dir) if !target.starts_with(['/', '{']) && self.expanded.get() < MAX_EXPANDED => {
                self.expanded.set(self.expanded.get() + dir.len());
                format!("{}/{target}", dir.trim_end_matches('/'))
            }
            _ => target.to_owned(),
        }
    }

    fn write_title(&self, source: usize, info: &BlockInfo, out: &mut MdLines) {
        if !info.title.is_empty() {
            out.block(source, emphasis(&self.inline(&info.title), "**"));
        }
    }

    /// The title of the document: its authors, its revision, its attributes
    fn header(&mut self, lines: &[Line], mut i: usize, out: &mut MdLines) -> usize {
        while let Some((source, line)) = lines.get(i).filter(|l| !l.1.is_empty()) {
            if let Some((name, value)) = attribute(line) {
                self.set(name, value);
            } else if !line.starts_with("//") {
                out.text(*source, format!("{}\\", emphasis(&self.inline(line), "*")));
            }
            i += 1;
        }
        i
    }

    fn set(&mut self, name: &str, value: &str) {
        let key = name.trim_matches('!').to_ascii_lowercase();
        if name.contains('!') {
            self.attributes.remove(&key);
        } else {
            let value = self.expand(value);
            self.attributes.insert(key, value);
        }
    }

    /// The block between delimiters whose first line is at i: where it ends
    fn delimited(
        &mut self,
        lines: &[Line],
        i: usize,
        kind: char,
        info: &BlockInfo,
        out: &mut MdLines,
        depth: u32,
    ) -> usize {
        let (source, open) = lines[i];
        let mark = if kind == '`' { "```" } else { open };
        let end = lines[i + 1..].iter().position(|l| l.1 == mark).map_or(lines.len(), |n| i + 1 + n);
        let body = &lines[i + 1..end];
        let after = (end + 1).min(lines.len());
        let first = body.first().map_or(source, |l| l.0);
        let texts = || body.iter().map(|l| l.1).collect::<Vec<_>>();
        let style = info.style.as_str();
        if kind == '/' {
            return after;
        }
        self.write_title(source, info, out);
        let mut inner = MdLines::default();
        match kind {
            '-' | '.' | '`' => {
                let fence = open.trim_start_matches('`');
                let language = match style {
                    "source" | "" if kind != '`' => info
                        .named("language")
                        .or_else(|| info.parts.get(1).map(String::as_str).filter(|p| !p.contains(['=', '%']))),
                    "" => Some(fence),
                    _ => Some(style).filter(|s| matches!(*s, "mermaid" | "plantuml" | "graphviz" | "dot")),
                };
                let default =
                    if style == "source" { self.attributes.get("source-language").map(String::as_str) } else { None };
                out.code(first, language.or(default).unwrap_or(""), &texts());
            }
            '+' if matches!(style, "stem" | "latexmath") => out.code(first, "math", &texts()),
            '+' => out.code(first, "html", &texts()),
            '|' => self.table(body, open, info, out),
            '_' => {
                if style == "verse" {
                    body.iter().for_each(|l| inner.text(l.0, self.inline(l.1)));
                } else {
                    self.blocks(body, &mut inner, depth + 1);
                }
                self.quote(source, info, inner, out);
            }
            _ => {
                let alert = alert_of(style);
                self.blocks(body, &mut inner, depth + 1);
                if alert.is_some() || kind != 'o' {
                    out.quote(source, alert, inner);
                } else {
                    out.0.append(&mut inner.0);
                }
            }
        }
        after
    }

    /// A quotation, then who said it
    fn quote(&self, source: usize, info: &BlockInfo, mut inner: MdLines, out: &mut MdLines) {
        let by = info.parts.iter().skip(1).filter(|p| !p.is_empty() && !p.contains('=')).map(|p| p.trim_matches('"'));
        let by = by.collect::<Vec<_>>().join(", ");
        if !by.is_empty() {
            inner.text(source, format!("— {}", self.inline(&by)));
        }
        out.quote(source, None, inner);
    }

    /// The table of the lines between two "|==="
    fn table(&self, body: &[Line], open: &str, info: &BlockInfo, out: &mut MdLines) {
        let Some(first) = body.iter().position(|l| !l.1.is_empty()) else { return };
        let source = body[first].0;
        let format = info.named("format").unwrap_or(if open.starts_with(',') { "csv" } else { "" });
        let mark = match info.named("separator").and_then(|s| s.chars().next()) {
            Some(c) => c,
            None if matches!(format, "csv") => ',',
            None if format == "dsv" || open.starts_with(':') => ':',
            None => open.chars().next().unwrap_or('|'),
        };
        let mut rows: Vec<Vec<String>> = Vec::new();
        if mark == '|' || mark == '!' {
            let mut cells: Vec<String> = Vec::new();
            // Columns: said, or the cells of the first line
            let mut columns = info.named("cols").map(|cols| {
                let one = |c: &str| c.split_once('*').and_then(|(n, _)| n.trim().parse::<usize>().ok()).unwrap_or(1);
                cols.split([',', ';']).map(one).sum::<usize>().clamp(1, 200)
            });
            for (_, line) in body {
                let mut parts = line.split(mark);
                let mut before = parts.next().unwrap_or("").to_owned();
                let mut span = 1;
                for part in parts {
                    // "\|" is text; "2+", "a", ".>" before a mark say its cell
                    if before.ends_with('\\') {
                        before.pop();
                        before.push(mark);
                        before.push_str(part);
                        continue;
                    }
                    let (text, count) = cell_spec(&before);
                    self.add_cell_text(&mut cells, text);
                    (0..span.min(200)).skip(1).for_each(|_| cells.push(String::new()));
                    span = count;
                    cells.push(String::new());
                    before = part.to_owned();
                }
                self.add_cell_text(&mut cells, &before);
                (0..span.min(200)).skip(1).for_each(|_| cells.push(String::new()));
                if columns.is_none() && !cells.is_empty() {
                    columns = Some(cells.len());
                }
            }
            rows = cells.chunks(columns.unwrap_or(1).max(1)).map(<[String]>::to_vec).collect();
        } else {
            rows.extend(body.iter().filter(|l| !l.1.is_empty()).map(|l| {
                split_attributes(&l.1.replace(mark, ",")).iter().map(|c| c.trim_matches('"').to_owned()).collect()
            }));
        }
        let rows: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(|c| self.inline(c.trim())).collect()).collect();
        out.table(source, &rows);
    }

    fn add_cell_text(&self, cells: &mut [String], text: &str) {
        if let Some(cell) = cells.last_mut() {
            cell.push(' ');
            cell.push_str(text.trim());
        }
    }

    /// The items at i, those inside included: where they end
    fn list(&mut self, lines: &[Line], i: usize, parents: &[String], out: &mut MdLines, depth: u32) -> usize {
        let Some((kind, _, _)) = list_marker(lines[i].1.trim_start()) else { return i + 1 };
        let kind = kind.to_owned();
        let mut open = parents.to_vec();
        open.push(kind.clone());
        let mut at = i;
        let mut number = 0;
        while let Some((source, line)) = lines.get(at).copied() {
            let line = line.trim_start();
            let Some((_, width, ordered)) = list_marker(line).filter(|m| m.0 == kind) else { break };
            number += 1;
            let mut text = line[width..].to_owned();
            at += 1;
            at = self.gather(lines, at, &mut text);
            let marker = if ordered { format!("{number}.") } else { "-".to_owned() };
            // A box to tick stays as Markdown has it
            let boxed = ["[x] ", "[*] ", "[ ] "].iter().find(|b| !ordered && text.starts_with(**b));
            let shown = match boxed {
                Some(b) => format!("{}{}", if *b == "[ ] " { "[ ] " } else { "[x] " }, self.inline(&text[4..])),
                None => self.inline(&text),
            };
            out.text(source, format!("{marker} {shown}"));
            at = self.attached(lines, at, &open, out, depth);
        }
        at
    }

    /// The lines of a paragraph from at on, added to text: where they end
    fn gather(&self, lines: &[Line], mut at: usize, text: &mut String) -> usize {
        while let Some((_, line)) = lines.get(at) {
            let line = line.trim();
            let stops = line.is_empty() || line == "+" || list_marker(line).is_some() || term(line).is_some();
            if stops
                || delimiter(line).is_some()
                || line.starts_with("//")
                || (line.starts_with('[') && line.ends_with(']'))
            {
                break;
            }
            text.push(' ');
            text.push_str(line);
            at += 1;
        }
        at
    }

    /// What goes with an item: the blocks after "+", the lists inside it
    fn attached(&mut self, lines: &[Line], mut at: usize, open: &[String], out: &mut MdLines, depth: u32) -> usize {
        loop {
            let next = at + lines[at..].iter().take_while(|l| l.1.is_empty()).count();
            let Some((source, line)) = lines.get(next).copied() else { return next };
            let mut inner = MdLines::default();
            if line == "+" && next == at && depth < MAX_DEPTH {
                inner.gap(source);
                at = self.block(lines, at + 1, &mut inner, depth + 1);
            } else if list_marker(line.trim_start()).is_some_and(|m| !open.iter().any(|o| o == m.0 || o == "<"))
                && depth < MAX_DEPTH
            {
                at = self.list(lines, next, open, &mut inner, depth + 1);
            } else {
                // (a list goes on after blank lines)
                return if list_marker(line.trim_start()).is_some() { next } else { at };
            }
            out.under(inner.0);
        }
    }

    /// The terms and their definitions at i: where they end
    fn terms(&mut self, lines: &[Line], i: usize, out: &mut MdLines, depth: u32) -> usize {
        let mut at = i;
        while let Some((source, line)) = lines.get(at).copied() {
            let Some((name, mark, text)) = term(line.trim()) else { break };
            let level = mark.len().saturating_sub(2);
            let name = emphasis(&self.inline(name), "**");
            out.text(source, format!("{}- {name}", "  ".repeat(level)));
            at += 1;
            let mut text = text.to_owned();
            if text.is_empty() {
                at += lines[at..].iter().take_while(|l| l.1.is_empty()).count();
            }
            at = self.gather(lines, at, &mut text);
            let mut inner = MdLines::default();
            if !text.trim().is_empty() {
                inner.gap(source);
                inner.text(source, "");
                inner.text(source, paragraph(&self.inline(text.trim())));
            }
            at = self.attached(lines, at, &[], &mut inner, depth + 1);
            (0..level).for_each(|_| {
                let lines = std::mem::take(&mut inner.0);
                inner.under(lines);
            });
            out.under(inner.0);
            let next = at + lines[at..].iter().take_while(|l| l.1.is_empty()).count();
            if lines.get(next).is_some_and(|l| term(l.1.trim()).is_some()) {
                at = next;
            }
        }
        at
    }

    /// The block at i, after the lines that describe it: where it ends
    fn block(&mut self, lines: &[Line], mut i: usize, out: &mut MdLines, depth: u32) -> usize {
        let mut info = BlockInfo::default();
        while let Some((source, line)) = lines.get(i).copied() {
            if line.is_empty() {
                out.gap(source);
                return i + 1;
            }
            if let Some((name, value)) = attribute(line) {
                // (a value goes on after " \")
                let mut value = value.to_owned();
                while let Some(start) = value.strip_suffix(" \\") {
                    i += 1;
                    value = format!("{start} {}", lines.get(i).map_or("", |l| l.1.trim()));
                }
                self.set(name, &value);
                i += 1;
            } else if line.starts_with("//") && !line.starts_with("////") {
                i += 1;
            } else if let Some(text) = line.strip_prefix('.').filter(|t| !t.starts_with(['.', ' ']) && !t.is_empty()) {
                info.title = text.to_owned();
                i += 1;
            } else if let Some(inner) =
                line.strip_prefix('[').and_then(|l| l.strip_suffix(']')).filter(|t| !t.contains("]("))
            {
                if !inner.starts_with('[') {
                    let mut parts = split_attributes(inner);
                    let style = parts[0].split(['.', '#', '%']).next().unwrap_or("").to_owned();
                    if style.is_empty() || style.contains('=') {
                        info.parts.append(&mut parts);
                    } else {
                        info.style = style;
                        info.parts = parts;
                    }
                }
                i += 1;
            } else {
                return self.content(lines, i, &info, out, depth);
            }
        }
        i
    }

    /// The block at i, described by info: where it ends
    fn content(&mut self, lines: &[Line], i: usize, info: &BlockInfo, out: &mut MdLines, depth: u32) -> usize {
        let (source, line) = lines[i];
        if let Some((level, text)) = title(line) {
            out.block(source, format!("{} {}", "#".repeat(level), self.inline(text)));
            return if level == 1 && lines[..i].iter().all(|l| !title(l.1).is_some()) {
                self.header(lines, i + 1, out)
            } else {
                i + 1
            };
        }
        if let Some(kind) = delimiter(line) {
            return self.delimited(lines, i, kind, info, out, depth);
        }
        if line == "'''" || line == "---" || line == "***" {
            out.block(source, "---");
            return i + 1;
        }
        if line == "<<<" || line == "+" {
            return i + 1;
        }
        if let Some((name, target, attributes)) = block_macro(line) {
            let target = self.expand(target);
            match name {
                "image" => {
                    let mut text = image(&alt_of(attributes), &self.picture(&target));
                    let parts = split_attributes(attributes);
                    if let Some(url) =
                        parts.iter().filter_map(|p| p.strip_prefix("link=")).map(|u| u.trim_matches('"')).next()
                    {
                        text = link(&text, url);
                    }
                    out.block(source, text);
                    if !info.title.is_empty() {
                        out.block(source, emphasis(&self.inline(&info.title), "*"));
                    }
                }
                "toc" | "ifdef" | "ifndef" | "ifeval" | "endif" => {}
                _ => out.block(source, code_span(&format!("{name}: {target}"))),
            }
            return i + 1;
        }
        if list_marker(line.trim_start()).is_some() && !matches!(info.style.as_str(), "source" | "listing" | "literal")
        {
            self.write_title(source, info, out);
            out.gap(source);
            let end = self.list(lines, i, &[], out, depth);
            out.gap(source);
            return end;
        }
        if term(line.trim()).is_some() {
            self.write_title(source, info, out);
            out.gap(source);
            let end = self.terms(lines, i, out, depth);
            out.gap(source);
            return end;
        }
        self.write_title(source, info, out);
        // A paragraph: up to a blank line or a delimiter
        let n =
            lines[i..].iter().skip(1).take_while(|l| !l.1.is_empty() && delimiter(l.1).is_none() && l.1 != "+").count()
                + 1;
        let body = &lines[i..i + n];
        let style = info.style.as_str();
        if line.starts_with(' ') || matches!(style, "source" | "listing" | "literal") {
            let indent = body.iter().map(|l| l.1.len() - l.1.trim_start_matches([' ', '\t']).len()).min().unwrap_or(0);
            let code: Vec<&str> = body.iter().map(|l| &l.1[indent..]).collect();
            let language = info.parts.get(1).map_or("", String::as_str);
            out.code(source, if style == "source" { language } else { "" }, &code);
            return i + n;
        }
        let (alert, first) = match line.split_once(": ").and_then(|(name, text)| Some((alert_of(name)?, text))) {
            Some((alert, text)) => (Some(alert), text),
            None => (alert_of(style), line),
        };
        let mut inner = MdLines::default();
        // " +" at the end of a line breaks it
        let mut text = String::new();
        let mut from = source;
        for (k, (at, l)) in body.iter().enumerate() {
            let l = if k == 0 { first } else { l.trim() };
            if l.starts_with("//") {
                continue;
            }
            text.push_str(if text.is_empty() { "" } else { " " });
            let hard = l.strip_suffix(" +");
            text.push_str(hard.unwrap_or(l));
            if hard.is_some() || style == "verse" || info.has_option("hardbreaks") {
                let end = if k + 1 < n && alert.is_none() && style != "quote" && style != "verse" { "\\" } else { "" };
                inner.text(from, format!("{}{end}", paragraph(&self.inline(&text))));
                text.clear();
                from = at + 1;
            }
        }
        if !text.is_empty() {
            inner.text(from, paragraph(&self.inline(&text)));
        }
        match alert {
            Some(_) => out.quote(source, alert, inner),
            None if matches!(style, "quote" | "verse") => self.quote(source, info, inner, out),
            None => out.0.append(&mut inner.0),
        }
        i + n
    }

    fn blocks(&mut self, lines: &[Line], out: &mut MdLines, depth: u32) {
        let mut i = 0;
        while i < lines.len() && depth <= MAX_DEPTH {
            i = self.block(lines, i, out, depth).max(i + 1);
        }
    }
}

/// The text before a mark of a cell, without what it says of the cell
/// ("2+", ".3+^", "a"), and the columns that one takes
fn cell_spec(before: &str) -> (&str, usize) {
    let at = before.rfind(' ').map_or(0, |s| s + 1);
    let spec = &before[at..];
    let valid = |c: char| c.is_ascii_digit() || "+*.<>^adehlmsv".contains(c);
    let marked = spec.contains(['+', '*', '<', '>', '^']) || spec.len() == 1;
    if spec.is_empty() || !spec.chars().all(valid) || !marked || (spec.len() == 1 && !"adehlmsv<>^".contains(spec)) {
        return (before, 1);
    }
    let span = spec.split_once('+').and_then(|(n, _)| n.split('.').next()?.parse().ok()).unwrap_or(1);
    (&before[..at], span)
}

/// The Markdown of an AsciiDoc document
pub fn asciidoc_to_markdown(text: &str) -> MdLines {
    let lines: Vec<Line> = text.lines().map(str::trim_end).enumerate().collect();
    let mut out = MdLines::default();
    Adoc { attributes: HashMap::new(), expanded: Cell::new(0) }.blocks(&lines, &mut out, 0);
    out
}
