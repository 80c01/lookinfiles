//! reStructuredText turned into Markdown (markup/rst.rs): the blocks and
//! roles of docutils, and those of Sphinx that have something to show.

#![forbid(unsafe_code)]

use crate::markup::md_lines::{
    char_at, code_span, emphasis, escape, image, is_item, is_number, link, paragraph, url_end, window, MdLines,
    MAX_DEPTH, MAX_EXPANDED,
};
use std::collections::{HashMap, VecDeque};

/// A source line: its number, its text without the end spaces
type Line = (usize, String);

/// What a substitution (|name|) stands for
enum Substitution {
    Text(String),
    Image(String),
}

#[derive(Default)]
struct Rst {
    /// The underlines of the titles, by level
    levels: Vec<(char, bool)>,
    /// The addresses of the targets, by their name in lower case
    targets: HashMap<String, String>,
    /// Those of the anonymous targets, in order
    anonymous: VecDeque<String>,
    substitutions: HashMap<String, Substitution>,
    /// The bytes they added
    expanded: usize,
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// Names compare without case nor the number of spaces
fn normalize(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// The character of a line of punctuation (a title's, a transition)
fn rule_char(line: &str) -> Option<char> {
    let first = line.chars().next().filter(char::is_ascii_punctuation)?;
    line.chars().all(|c| c == first).then_some(first)
}

/// The end of the block indented by at least indent from i on, its last
/// blank lines left out
fn block_end(lines: &[Line], mut i: usize, indent: usize) -> usize {
    let mut end = i;
    while i < lines.len() {
        let line = &lines[i].1;
        if !line.is_empty() {
            if indent_of(line) < indent {
                break;
            }
            end = i + 1;
        }
        i += 1;
    }
    end
}

/// The lines without their common indentation (the first one at indent
/// already when it is given)
fn dedent(lines: &[Line]) -> Vec<Line> {
    let indent = lines.iter().filter(|l| !l.1.is_empty()).map(|l| indent_of(&l.1)).min().unwrap_or(0);
    lines.iter().map(|(n, l)| (*n, l.get(indent..).unwrap_or("").to_owned())).collect()
}

fn trim_blank(mut lines: &[Line]) -> &[Line] {
    while let Some((_, rest)) = lines.split_first().filter(|(l, _)| l.1.is_empty()) {
        lines = rest;
    }
    while let Some((_, rest)) = lines.split_last().filter(|(l, _)| l.1.is_empty()) {
        lines = rest;
    }
    lines
}

fn joined(lines: &[Line]) -> String {
    lines.iter().map(|l| l.1.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}

/// ".. name:: arguments": the name and the arguments
fn directive(line: &str) -> Option<(&str, &str)> {
    let (name, args) = line.trim_start().strip_prefix(".. ")?.trim_start().split_once("::")?;
    let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '+' | '.');
    let ends = args.is_empty() || args.starts_with(' ');
    (!name.is_empty() && name.chars().all(valid) && ends).then_some((name, args.trim()))
}

/// ":name: text": the name and the text
fn field(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix(':')?;
    let end = rest.find(": ").or_else(|| rest.strip_suffix(':').map(str::len))?;
    let name = &rest[..end];
    let role = name.contains('`') || name.starts_with(' ') || name.is_empty();
    (!role).then(|| (name, rest[end + 1..].trim()))
}

/// The marker of an item of a list, spaces after it included: its length,
/// and its number (None: a bullet)
fn list_marker(line: &str) -> Option<(usize, Option<u32>)> {
    let mut chars = line.chars();
    let first = chars.next()?;
    let rest = chars.as_str();
    let after = |n: usize| n + indent_of(&line[n..]);
    if matches!(first, '*' | '-' | '+' | '•') {
        let n = first.len_utf8();
        return (rest.is_empty() || rest.starts_with(' ')).then(|| (after(n), None));
    }
    let inner = line.strip_prefix('(').unwrap_or(line);
    let open = line.len() - inner.len();
    let end = inner.find(|c: char| !c.is_ascii_alphanumeric() && c != '#')?;
    let (name, close) = (&inner[..end], inner[end..].chars().next()?);
    let closes = if open == 1 { close == ')' } else { matches!(close, '.' | ')') };
    if !closes || !(inner.len() == end + 1 || inner[end + 1..].starts_with(' ')) {
        return None;
    }
    let number = if name == "#" {
        0
    } else if is_number(name) {
        name.parse().ok()?
    } else if name.len() == 1 {
        u32::from(name.as_bytes()[0].to_ascii_lowercase().checked_sub(b'a')?) + 1
    } else {
        return None;
    };
    Some((after(open + end + 1), Some(number)))
}

/// An option of a command ("-a", "--file=X", "/V") at the start of a line:
/// where its description starts
fn option_end(line: &str) -> Option<usize> {
    let second = line.chars().nth(1)?;
    let starts = line.starts_with('-') && (second == '-' || second.is_ascii_alphanumeric())
        || line.starts_with('/') && second.is_ascii_uppercase();
    if !starts || line.starts_with("---") || line == "--" || line.starts_with("-- ") {
        return None;
    }
    match line.find("  ") {
        Some(gap) => Some(gap),
        // (alone on its line: its description is below)
        None => (line.split_whitespace().count() <= 2).then_some(line.len()),
    }
}

/// Roles whose text is code
fn is_code_role(role: &str) -> bool {
    let domain = role.trim_start_matches(':').split(':').next().unwrap_or("");
    let name = role.rsplit(':').next().unwrap_or(role);
    let sphinx = matches!(domain, "py" | "c" | "cpp" | "js" | "rst" | "rust" | "http");
    (role.contains(':') && sphinx)
        || matches!(
            name,
            "code"
                | "literal"
                | "func"
                | "class"
                | "meth"
                | "mod"
                | "attr"
                | "data"
                | "exc"
                | "obj"
                | "const"
                | "file"
                | "command"
                | "option"
                | "program"
                | "envvar"
                | "samp"
                | "kbd"
                | "makevar"
                | "regexp"
                | "token"
                | "keyword"
                | "cmdoption"
                | "manpage"
                | "guilabel"
                | "menuselection"
        )
}

/// "text <target>": the text and the target
fn split_target(text: &str) -> (&str, Option<&str>) {
    match text.trim_end().strip_suffix('>').and_then(|t| t.rsplit_once('<')) {
        Some((label, target)) if label.is_empty() || label.ends_with(char::is_whitespace) => {
            (label.trim(), Some(target.trim()))
        }
        _ => (text, None),
    }
}

impl Rst {
    /// Read the targets and the substitutions, wherever they are
    fn collect(&mut self, lines: &[Line]) {
        let mut waiting: Vec<String> = Vec::new();
        for (i, (_, line)) in lines.iter().enumerate() {
            let text = line.trim_start();
            let Some(rest) = text.strip_prefix(".. ").or_else(|| text.strip_prefix("__ ").map(|_| text)) else {
                if !text.is_empty() {
                    waiting.clear();
                }
                continue;
            };
            // An address on several lines
            let end = block_end(lines, i + 1, indent_of(line) + 1);
            let below = || lines[i + 1..end].iter().map(|l| l.1.trim()).collect::<String>();
            if let Some(url) = rest.strip_prefix("__ ").or_else(|| rest.strip_prefix("__:")) {
                self.anonymous.push_back(format!("{}{}", url.trim(), below()));
            } else if let Some(target) = rest.strip_prefix('_') {
                let quoted = target.strip_prefix('`').and_then(|t| t.split_once("`:"));
                let Some((name, url)) = quoted.or_else(|| {
                    let at = target.find(": ").or_else(|| target.strip_suffix(':').map(str::len))?;
                    Some((&target[..at], &target[at + 1..]))
                }) else {
                    continue;
                };
                let url = format!("{}{}", url.trim(), below());
                waiting.push(normalize(name));
                if !url.is_empty() {
                    // Names one after the other share the address
                    for name in waiting.drain(..) {
                        self.targets.insert(name, url.clone());
                    }
                }
            } else if let Some((name, value)) = rest.strip_prefix('|').and_then(|r| r.split_once("| ")) {
                let Some((kind, value)) = value.split_once("::") else { continue };
                let value = value.trim().to_owned();
                let value = match kind.trim() {
                    "image" => Substitution::Image(value),
                    "unicode" => Substitution::Text(unicode_text(&value)),
                    "replace" => Substitution::Text(value),
                    _ => continue,
                };
                self.substitutions.insert(normalize(name), value);
            }
        }
    }

    /// The address of a target, through the names that stand for another
    fn target(&self, name: &str) -> Option<&str> {
        let mut url = self.targets.get(&normalize(name))?;
        for _ in 0..8 {
            let Some(next) = url.strip_suffix('_').and_then(|n| self.targets.get(&normalize(n.trim_matches('`'))))
            else {
                break;
            };
            url = next;
        }
        Some(url)
    }

    /// `text`_ and text_: a link when its address is known
    fn reference(&mut self, text: &str, label: &str) -> String {
        match self.target(text).map(str::len) {
            Some(len) if self.expanded <= MAX_EXPANDED => {
                self.expanded += len;
                link(label, self.target(text).unwrap_or_default())
            }
            _ => label.to_owned(),
        }
    }

    fn role(&mut self, role: &str, text: &str) -> String {
        let (label, target) = split_target(text);
        let name = role.rsplit(':').next().unwrap_or(role);
        if is_code_role(role) {
            // "~module.name" shows its last part
            let shown = match label.strip_prefix('~') {
                Some(path) => path.rsplit('.').next().unwrap_or(path),
                None => label.trim_start_matches('!'),
            };
            return code_span(shown);
        }
        match name {
            "math" => format!("${}$", text.trim()),
            "strong" => emphasis(&escape(text), "**"),
            "emphasis" | "dfn" | "title-reference" | "title" | "t" => emphasis(&escape(text), "*"),
            "pep" if is_number(label) => {
                link(&format!("PEP {label}"), &format!("https://peps.python.org/pep-{label:0>4}/"))
            }
            "rfc" if is_number(label) => {
                link(&format!("RFC {label}"), &format!("https://www.rfc-editor.org/rfc/rfc{label}"))
            }
            _ => match target {
                Some(url) if url_end(url).is_some() => link(&escape(label), url),
                _ => escape(if label.is_empty() { text } else { label }),
            },
        }
    }

    /// The inline markup of a paragraph
    fn inline(&mut self, s: &str, depth: u32) -> String {
        let mut out = String::with_capacity(s.len() + 16);
        let mut plain = 0; // from here on, text not written yet
        let mut i = 0;
        while let Some(c) = char_at(s, i) {
            let before = s[..i].chars().next_back();
            let opens = before.is_none_or(|b| b.is_whitespace() || "'\"([{<-/:«“‘–—".contains(b));
            if let Some((end, text)) = self.inline_at(s, i, c, opens, depth) {
                out.push_str(&escape(&s[plain..i]));
                out.push_str(&text);
                i = end.max(i + c.len_utf8());
                plain = i;
            } else if c.is_alphanumeric() && opens {
                // A word at once
                i += s[i..].find(|c: char| !c.is_alphanumeric()).unwrap_or(s.len() - i);
            } else {
                i += c.len_utf8();
            }
        }
        out.push_str(&escape(&s[plain..]));
        out
    }

    /// The markup at i: where it ends and its Markdown
    fn inline_at(&mut self, s: &str, i: usize, c: char, opens: bool, depth: u32) -> Option<(usize, String)> {
        let s = window(s, i);
        // The end of a markup from from on, closed by close: not after a
        // space, before a space or some punctuation
        let close = |from: usize, close: &str| -> Option<usize> {
            if char_at(s, from)?.is_whitespace() {
                return None;
            }
            let mut at = from;
            loop {
                at += s.get(at..)?.find(close)?;
                let ends = char_at(s, at + close.len()).is_none_or(|n| !n.is_alphanumeric());
                let full = at > from && !s[..at].ends_with(|b: char| b.is_whitespace() || (b == '\\' && close != "``"));
                if ends && full {
                    return Some(at);
                }
                at += close.len();
            }
        };
        let rest = &s[i..];
        match c {
            '\\' => {
                // An escaped character is text; an escaped space is nothing
                let next = char_at(s, i + 1)?;
                let text = if next.is_whitespace() { String::new() } else { escape(next.encode_utf8(&mut [0; 4])) };
                Some((i + 1 + next.len_utf8(), text))
            }
            _ if !opens => None,
            '`' if rest.starts_with("``") => {
                let end = close(i + 2, "``")?;
                Some((end + 2, code_span(&s[i + 2..end])))
            }
            '`' => {
                let end = close(i + 1, "`")?;
                let (text, after) = (&s[i + 1..end], &s[end + 1..]);
                if after.starts_with("__") || after.starts_with('_') {
                    let anonymous = after.starts_with("__");
                    let stop = end + if anonymous { 3 } else { 2 };
                    let (label, target) = split_target(text);
                    let shown = escape(if label.is_empty() { text.trim_matches(['<', '>']) } else { label });
                    return Some((
                        stop,
                        match target {
                            Some(name) if name.ends_with('_') && url_end(name).is_none() => {
                                self.reference(name[..name.len() - 1].trim_matches('`'), &shown)
                            }
                            Some(url) => {
                                self.targets.insert(normalize(label), url.to_owned());
                                link(&shown, url)
                            }
                            None if anonymous => match self.anonymous.pop_front() {
                                Some(url) => link(&shown, &url),
                                None => shown,
                            },
                            None => self.reference(text, &shown),
                        },
                    ));
                }
                // `text`:role:
                if let Some(role) = after.strip_prefix(':').and_then(|r| r.split_once(':')).map(|r| r.0) {
                    if !role.is_empty() && role.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                        return Some((end + 3 + role.len(), self.role(role, text)));
                    }
                }
                Some((end + 1, emphasis(&escape(text), "*")))
            }
            ':' => {
                let name_end = rest.find(":`")?;
                let role = &rest[1..name_end.max(1)];
                let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_' | '.' | '+');
                if role.is_empty() || !role.chars().all(valid) {
                    return None;
                }
                let start = i + name_end + 2;
                let end = close(start, "`")?;
                Some((end + 1, self.role(role, &s[start..end])))
            }
            '*' => {
                let mark = if rest.starts_with("**") { "**" } else { "*" };
                let end = close(i + mark.len(), mark)?;
                Some((end + mark.len(), emphasis(&escape(&s[i + mark.len()..end]), mark)))
            }
            '|' => {
                let end = close(i + 1, "|")?;
                let stop = end + 1 + s[end + 1..].bytes().take(2).take_while(|&b| b == b'_').count();
                let name = &s[i + 1..end];
                let text = match self.substitutions.get(&normalize(name))? {
                    _ if self.expanded > MAX_EXPANDED => return None,
                    Substitution::Image(url) => {
                        self.expanded += url.len();
                        image(name, url)
                    }
                    Substitution::Text(_) if depth >= MAX_DEPTH => return None,
                    Substitution::Text(text) => {
                        let text = text.clone();
                        self.expanded += text.len() + 1;
                        self.inline(&text, depth + 4)
                    }
                };
                Some((stop, if stop > end + 1 { self.reference(name, &text) } else { text }))
            }
            '_' if rest.starts_with("_`") => {
                let end = close(i + 2, "`")?;
                Some((end + 1, escape(&s[i + 2..end])))
            }
            '[' => {
                // A note or a citation: [1]_, [#name]_, [CIT2002]_
                let end = rest.find("]_")?;
                let label = &rest[1..end];
                let valid = |c: char| c.is_alphanumeric() || matches!(c, '#' | '*' | '-' | '_' | '.');
                let ends = char_at(rest, end + 2).is_none_or(|c| !c.is_alphanumeric());
                (ends && !label.is_empty() && label.chars().all(valid))
                    .then(|| (i + end + 2, format!("[{}]", escape(label))))
            }
            _ if c.is_alphanumeric() => {
                if let Some(end) = url_end(rest) {
                    return Some((i + end, link(&escape(&rest[..end]), &rest[..end])));
                }
                // word_ and word__
                let word =
                    rest.find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '.' | '_'))).unwrap_or(rest.len());
                let word = rest[..word].trim_end_matches(['.', '-']);
                let name = word.trim_end_matches('_');
                let ends = char_at(rest, word.len()).is_none_or(|c| !c.is_alphanumeric());
                match word.len() - name.len() {
                    1 if ends => {
                        self.target(name)?;
                        Some((i + word.len(), self.reference(name, &escape(name))))
                    }
                    2 if ends => {
                        let url = self.anonymous.pop_front()?;
                        Some((i + word.len(), link(&escape(name), &url)))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The level of a title by its underline: in their order in the text
    fn level(&mut self, mark: (char, bool)) -> usize {
        let at = self.levels.iter().position(|&l| l == mark).unwrap_or_else(|| {
            self.levels.push(mark);
            self.levels.len() - 1
        });
        (at + 1).min(6)
    }

    /// The title at i: the lines it takes
    fn title(&mut self, lines: &[Line], i: usize, out: &mut MdLines) -> Option<usize> {
        let (source, line) = &lines[i];
        let next = lines.get(i + 1).map(|l| l.1.as_str()).unwrap_or("");
        let fits = |rule: &str, title: &str| rule.len() >= 4 || rule.len() >= title.trim().chars().count();
        let (title, mark, used) = if let Some(over) = rule_char(line) {
            let under = &lines.get(i + 2)?.1;
            if next.is_empty() || rule_char(under) != Some(over) || !fits(under, next) || rule_char(next).is_some() {
                return None;
            }
            (next, (over, true), 3)
        } else {
            let under = rule_char(next)?;
            if line.starts_with(' ') || !fits(next, line) {
                return None;
            }
            (line.as_str(), (under, false), 2)
        };
        let level = self.level(mark);
        let text = self.inline(title.trim(), 0);
        out.block(*source, format!("{} {text}", "#".repeat(level)));
        Some(used)
    }

    /// A table drawn with +, - and |: the lines it takes
    fn grid_table(&mut self, lines: &[Line], i: usize, out: &mut MdLines) -> Option<usize> {
        let indent = indent_of(&lines[i].1);
        let top: Vec<char> = lines[i].1.trim_start().chars().collect();
        if top.len() < 3 || !top.iter().all(|c| matches!(c, '+' | '-')) || top[0] != '+' || top[top.len() - 1] != '+' {
            return None;
        }
        let n = lines[i..].iter().take_while(|l| l.1.trim_start().starts_with(['+', '|'])).count();
        // Every column, those that the first line spans too
        let mut edges: Vec<usize> = Vec::new();
        for (_, line) in &lines[i..i + n] {
            let border = line.trim_start().starts_with('+');
            edges.extend(line.chars().skip(indent).enumerate().filter(|&(_, c)| border && c == '+').map(|(at, _)| at));
        }
        edges.sort_unstable();
        edges.dedup();
        if edges.len() < 2 || edges.len() > 200 {
            return None;
        }
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut row = vec![String::new(); edges.len() - 1];
        for (_, line) in &lines[i + 1..i + n] {
            let chars: Vec<char> = line.chars().skip(indent).collect();
            let part = |c: usize| chars.get(edges[c] + 1..edges[c + 1].min(chars.len())).unwrap_or(&[]);
            let is_rule = |c: usize| {
                let p = part(c);
                !p.is_empty() && p.iter().all(|&c| c == '-' || c == '=') && chars.get(edges[c]) == Some(&'+')
            };
            let ends = (0..row.len()).any(is_rule);
            let mut into = 0; // a cell over several columns: in its first
            for c in 0..row.len() {
                if matches!(chars.get(edges[c]), Some('|' | '+')) || c == 0 {
                    into = c;
                } else if let Some(edge) = chars.get(edges[c]) {
                    row[into].push(*edge);
                }
                if !is_rule(c) {
                    row[into].extend(part(c));
                }
            }
            row.iter_mut().for_each(|cell| cell.push(' '));
            if ends {
                rows.push(std::mem::replace(&mut row, vec![String::new(); edges.len() - 1]));
            }
        }
        self.write_table(lines[i].0, rows, out);
        Some(n)
    }

    /// A table between lines of "=": the lines it takes
    fn simple_table(&mut self, lines: &[Line], i: usize, out: &mut MdLines) -> Option<usize> {
        let is_rule = |l: &str| l.trim().contains("= =") || l.trim().contains("=  ") && l.contains("==");
        let border = |l: &str| !l.is_empty() && l.chars().all(|c| c == '=' || c == ' ');
        let top = &lines[i].1;
        if !border(top) || !is_rule(top) {
            return None;
        }
        // To the last border before a blank line
        let mut borders = Vec::new();
        for (n, (_, line)) in lines.iter().enumerate().skip(i + 1) {
            if border(line) {
                borders.push(n);
                if borders.len() == 2 || lines.get(n + 1).is_none_or(|l| l.1.is_empty()) {
                    break;
                }
            }
        }
        let end = *borders.last()?;
        let mut starts = Vec::new();
        let mut before = ' ';
        for (at, c) in top.chars().enumerate() {
            if c == '=' && before == ' ' {
                starts.push(at);
            }
            before = c;
        }
        let mut rows: Vec<Vec<String>> = Vec::new();
        for (_, line) in &lines[i + 1..end] {
            if line.is_empty() || border(line) || line.trim().chars().all(|c| c == '-' || c == ' ') {
                continue;
            }
            let chars: Vec<char> = line.chars().collect();
            let cells = starts.iter().enumerate().map(|(c, &from)| {
                let to = starts.get(c + 1).copied().unwrap_or(chars.len()).min(chars.len());
                chars.get(from..to).unwrap_or(&[]).iter().collect::<String>().trim().to_owned()
            });
            let cells: Vec<String> = cells.collect();
            // Nothing in the first column: the row above goes on
            match rows.last_mut().filter(|_| cells[0].is_empty()) {
                Some(last) => last.iter_mut().zip(cells).for_each(|(a, b)| {
                    a.push(' ');
                    a.push_str(&b);
                }),
                None => rows.push(cells.iter().map(|c| if c == "\\" { String::new() } else { c.clone() }).collect()),
            }
        }
        self.write_table(lines[i].0, rows, out);
        Some(end + 1 - i)
    }

    fn write_table(&mut self, source: usize, rows: Vec<Vec<String>>, out: &mut MdLines) {
        let mut inline = |c: &String| self.inline(&c.split_whitespace().collect::<Vec<_>>().join(" "), 0);
        let rows: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(&mut inline).collect()).collect();
        out.table(source, &rows);
    }

    /// The items of a list-table: a list of rows, each a list of cells
    fn list_table(&mut self, source: usize, body: &[Line], out: &mut MdLines) {
        let mut rows: Vec<Vec<String>> = Vec::new();
        for (_, line) in body {
            let mut text = line.trim_start();
            if let Some(rest) = text.strip_prefix("* ").filter(|_| indent_of(line) == 0) {
                rows.push(Vec::new());
                text = rest.trim_start();
            }
            let Some(row) = rows.last_mut() else { continue };
            if let Some(cell) = text.strip_prefix('-').filter(|c| c.is_empty() || c.starts_with(' ')) {
                row.push(cell.trim().to_owned());
            } else if let Some(cell) = row.last_mut() {
                cell.push(' ');
                cell.push_str(text);
            }
        }
        self.write_table(source, rows, out);
    }

    /// A directive: its name, arguments and the lines indented below it
    fn directive(&mut self, source: usize, name: &str, args: &str, body: &[Line], out: &mut MdLines, depth: u32) {
        let name = name.to_ascii_lowercase();
        let body = dedent(body);
        // The arguments may go on, then the options, then the content
        let n_args = body.iter().take_while(|l| !l.1.is_empty() && field(&l.1).is_none()).count();
        let options_at = if body.get(n_args).is_some_and(|l| field(&l.1).is_some()) { n_args } else { 0 };
        let n_options = body[options_at..].iter().take_while(|l| !l.1.is_empty()).count();
        let has_options = body.get(options_at).is_some_and(|l| field(&l.1).is_some());
        let (options, content) = if has_options { body[options_at..].split_at(n_options) } else { body.split_at(0) };
        let option = |name: &str| options.iter().filter_map(|l| field(&l.1)).find(|f| f.0 == name).map(|f| f.1);
        let args = if has_options {
            format!("{args} {}", joined(&body[..options_at])).trim().to_owned()
        } else {
            args.to_owned()
        };
        let content = trim_blank(content);
        let code: Vec<&str> = content.iter().map(|l| l.1.as_str()).collect();
        let first = content.first().map_or(source, |l| l.0);
        let alert = match name.as_str() {
            "note" | "seealso" | "versionadded" | "versionchanged" | "admonition" | "todo" => Some("NOTE"),
            "tip" | "hint" => Some("TIP"),
            "important" => Some("IMPORTANT"),
            "warning" | "attention" | "deprecated" | "versionremoved" => Some("WARNING"),
            "caution" | "danger" | "error" => Some("CAUTION"),
            _ => None,
        };
        if let Some(alert) = alert {
            let mut inner = MdLines::default();
            // Its text may start on the first line of the directive
            let own = matches!(
                name.as_str(),
                "admonition" | "versionadded" | "versionchanged" | "deprecated" | "versionremoved"
            );
            if own {
                let title = self.inline(&args, 0);
                let label = match name.as_str() {
                    "versionadded" => "New in version ",
                    "versionchanged" => "Changed in version ",
                    "deprecated" => "Deprecated since version ",
                    "versionremoved" => "Removed in version ",
                    _ => "",
                };
                inner.text(source, emphasis(&format!("{label}{title}"), "**"));
                self.blocks(content, &mut inner, depth + 1);
            } else if args.is_empty() {
                self.blocks(content, &mut inner, depth + 1);
            } else {
                let mut whole = vec![(source, args)];
                whole.extend_from_slice(if has_options { content } else { &body });
                self.blocks(&whole, &mut inner, depth + 1);
            }
            return out.quote(source, Some(alert), inner);
        }
        match name.as_str() {
            "code" | "code-block" | "sourcecode" | "parsed-literal" | "highlight" | "testcode" | "doctest"
            | "graphviz" | "digraph" | "mermaid" | "uml" | "productionlist" | "prompt" => {
                if let Some(caption) = option("caption") {
                    let caption = self.inline(caption, 0);
                    out.block(source, emphasis(&caption, "**"));
                }
                let language = match name.as_str() {
                    "graphviz" | "digraph" => "dot",
                    "mermaid" => "mermaid",
                    "uml" => "plantuml",
                    "doctest" => "python",
                    _ => args.split_whitespace().next().unwrap_or(""),
                };
                if !code.is_empty() {
                    out.code(first, language, &code);
                }
            }
            "math" => {
                let mut lines = vec![args.as_str()];
                lines.extend(code);
                lines.retain(|l| !l.is_empty());
                out.code(first, "math", &lines);
            }
            "image" | "figure" | "thumbnail" => {
                let mut text = image(option("alt").unwrap_or(""), &args);
                if let Some(url) = option("target").filter(|t| url_end(t).is_some()) {
                    text = link(&text, url);
                }
                out.block(source, text);
                self.blocks(content, out, depth + 1);
            }
            "list-table" | "csv-table" | "table" => {
                if !args.is_empty() {
                    let title = self.inline(&args, 0);
                    out.block(source, emphasis(&title, "**"));
                }
                match name.as_str() {
                    "list-table" => self.list_table(first, content, out),
                    "csv-table" => {
                        let header = option("header").map(str::to_owned);
                        let rows =
                            header.iter().map(String::as_str).chain(code).filter(|l| !l.is_empty()).map(csv_cells);
                        let rows = rows.collect();
                        self.write_table(first, rows, out);
                    }
                    _ => self.blocks(content, out, depth + 1),
                }
            }
            "epigraph" | "highlights" | "pull-quote" => {
                let mut inner = MdLines::default();
                self.blocks(if has_options { content } else { &body }, &mut inner, depth + 1);
                out.quote(source, None, inner);
            }
            "toctree" => {
                out.gap(source);
                for (n, line) in content {
                    let (label, target) = split_target(line);
                    let text = if label.is_empty() { target.unwrap_or("") } else { label };
                    if !text.is_empty() {
                        out.text(*n, format!("- {}", escape(text)));
                    }
                }
                out.gap(source);
            }
            // Nothing to show: made by docutils or Sphinx, or settings
            "contents" | "sectnum" | "raw" | "meta" | "index" | "default-role" | "role" | "header" | "footer"
            | "currentmodule" | "module" | "py:module" | "py:currentmodule" | "highlightlang" | "tabularcolumns"
            | "title" | "target-notes" => {}
            "container" | "only" | "ifconfig" | "tabs" | "compound" | "class" | "line-block" | "hlist" | "centered" => {
                let content = if has_options { content } else { &body };
                self.blocks(content, out, depth + 1);
            }
            "rubric" | "topic" | "sidebar" | "tab" | "group-tab" | "dropdown" | "glossary" => {
                if !args.is_empty() {
                    let title = self.inline(&args, 0);
                    out.block(source, emphasis(&title, "**"));
                }
                self.blocks(content, out, depth + 1);
            }
            // A function, a class, an included file...: its line, then its text
            _ => {
                let label = if name.contains("include") || name.starts_with("auto") {
                    format!("{name}: ")
                } else {
                    String::new()
                };
                if !args.is_empty() {
                    out.block(source, code_span(&format!("{label}{args}")));
                }
                self.blocks(if has_options || args.is_empty() { content } else { &body }, out, depth + 1);
            }
        }
    }

    /// The block after ".. " at i that is no directive: the lines it takes
    fn explicit(&mut self, lines: &[Line], i: usize, out: &mut MdLines, depth: u32) -> usize {
        let (source, line) = &lines[i];
        let end = block_end(lines, i + 1, indent_of(line) + 1);
        let rest = line.trim_start().trim_start_matches("..").trim_start();
        // A note or a citation: its text; a target or a comment: nothing
        if let Some((label, text)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let mut body = vec![(*source, text.trim().to_owned())];
            body.extend(dedent(&lines[i + 1..end]));
            let mut inner = MdLines::default();
            self.blocks(&body, &mut inner, depth + 1);
            out.gap(*source);
            out.item(*source, &format!("- [{}]", escape(label)), inner);
        }
        end - i
    }

    /// The list whose first item is at i: the lines it takes
    fn list(&mut self, lines: &[Line], i: usize, out: &mut MdLines, depth: u32) -> usize {
        let ordered = |l: &str| list_marker(l).map(|m| m.1.is_some());
        let kind = ordered(&lines[i].1);
        let mut at = i;
        let mut number = 0;
        out.gap(lines[i].0);
        while at < lines.len() && ordered(&lines[at].1) == kind {
            let (source, line) = &lines[at];
            let Some((width, n)) = list_marker(line) else { break };
            // The text of the item: under its marker
            let end = block_end(lines, at + 1, 1);
            let mut body = vec![(*source, line[width.min(line.len())..].to_owned())];
            body.extend(dedent(&lines[at + 1..end]));
            let mut inner = MdLines::default();
            self.blocks(&body, &mut inner, depth + 1);
            number = n.filter(|&n| n > 0).unwrap_or(number + 1);
            let marker = if n.is_some() { format!("{number}.") } else { "-".to_owned() };
            while inner.0.last().is_some_and(|l| !l.raw && l.text.is_empty()) {
                inner.0.pop();
            }
            out.item(*source, &marker, inner);
            let next = lines[end..].iter().take_while(|l| l.1.is_empty()).count() + end;
            if next > end && next < lines.len() && ordered(&lines[next].1) == kind {
                out.gap(*source);
            }
            at = if next < lines.len() && ordered(&lines[next].1) == kind { next } else { end };
            if at == end && (at >= lines.len() || ordered(&lines[at].1) != kind) {
                break;
            }
        }
        out.gap(lines[at - 1].0);
        at - i
    }

    /// A name and the lines below it: a term, a field, an option
    fn entry(&mut self, source: usize, name: String, first: &str, below: &[Line], out: &mut MdLines, depth: u32) {
        let mut body = Vec::new();
        if !first.is_empty() {
            body.push((source, first.to_owned()));
        }
        body.extend(dedent(below));
        let mut inner = MdLines::default();
        self.blocks(&body, &mut inner, depth + 1);
        while inner.0.last().is_some_and(|l| !l.raw && l.text.is_empty()) {
            inner.0.pop();
        }
        if first.is_empty() {
            out.text(source, format!("- {name}"));
            // (a paragraph of its own under the name)
            out.gap(source);
            out.under(inner.0);
        } else {
            out.item(source, &format!("- {name}"), inner);
        }
    }

    /// The blocks of lines, all at the same indentation
    fn blocks(&mut self, lines: &[Line], out: &mut MdLines, depth: u32) {
        if depth > MAX_DEPTH {
            return;
        }
        let mut i = 0;
        while i < lines.len() {
            let (source, line) = (lines[i].0, lines[i].1.as_str());
            let next = lines.get(i + 1).map_or("", |l| l.1.as_str());
            if line.is_empty() {
                out.gap(source);
                i += 1;
            } else if line.starts_with(' ') {
                // Indented without reason: a quotation
                let end = block_end(lines, i, 1).max(i + 1);
                let mut inner = MdLines::default();
                self.blocks(&dedent(&lines[i..end]), &mut inner, depth + 1);
                // (often a list set back from its paragraph: no quotation)
                if inner.0.iter().any(|l| !l.raw && is_item(&l.text)) {
                    out.gap(source);
                    out.0.append(&mut inner.0);
                } else {
                    out.quote(source, None, inner);
                }
                i = end;
            } else if let Some((name, args)) = directive(line) {
                let end = block_end(lines, i + 1, 1);
                self.directive(source, name, args, &lines[i + 1..end], out, depth);
                i = end;
            } else if line == ".." || line.starts_with(".. ") {
                i += self.explicit(lines, i, out, depth).max(1);
            } else if line.starts_with("__ ") {
                i += 1; // the address of an anonymous target
            } else if let Some(used) = self.title(lines, i, out) {
                i += used;
            } else if let Some(used) = self.grid_table(lines, i, out).or_else(|| self.simple_table(lines, i, out)) {
                i += used;
            } else if rule_char(line).is_some() && line.len() >= 4 && next.is_empty() {
                out.block(source, "---");
                i += 1;
            } else if line == "|" || line.starts_with("| ") {
                let n = lines[i..].iter().take_while(|l| l.1.starts_with(['|', ' '])).count();
                out.gap(source);
                for (k, (at, l)) in lines[i..i + n].iter().enumerate() {
                    let text = l.strip_prefix('|').unwrap_or(l);
                    let depth = indent_of(text).saturating_sub(1).min(40);
                    let text = format!("{}{}", "\u{a0}".repeat(depth), paragraph(&self.inline(text.trim(), 0)));
                    out.text(*at, format!("{text}{}", if k + 1 < n { "\\" } else { "" }));
                }
                out.gap(source);
                i += n;
            } else if line.starts_with(">>> ") {
                let n = lines[i..].iter().take_while(|l| !l.1.is_empty()).count();
                let code: Vec<&str> = lines[i..i + n].iter().map(|l| l.1.as_str()).collect();
                out.code(source, "python", &code);
                i += n;
            } else if list_marker(line).is_some()
                && (next.is_empty() || next.starts_with(' ') || list_marker(next).is_some())
            {
                i += self.list(lines, i, out, depth).max(1);
            } else if let Some((name, text)) = field(line) {
                let end = block_end(lines, i + 1, 1);
                let name = emphasis(&self.inline(name, 0), "**");
                self.entry(source, format!("{name}:"), text, &lines[i + 1..end], out, depth);
                i = end;
            } else if let Some(at) = option_end(line).filter(|&at| at < line.len() || next.starts_with(' ')) {
                let end = block_end(lines, i + 1, 1);
                self.entry(source, code_span(&line[..at]), line[at..].trim(), &lines[i + 1..end], out, depth);
                i = end;
            } else if next.starts_with(' ') && !line.ends_with("::") {
                // A term and its definition
                let end = block_end(lines, i + 1, 1);
                let (term, class) = line.split_once(" : ").unwrap_or((line, ""));
                let mut name = emphasis(&self.inline(term, 0), "**");
                if !class.is_empty() {
                    name = format!("{name} : {}", emphasis(&self.inline(class, 0), "*"));
                }
                self.entry(source, name, "", &lines[i + 1..end], out, depth);
                i = end;
            } else {
                i = self.paragraph(lines, i, out);
            }
        }
    }

    /// The paragraph at i, and the code after its "::": where they end
    fn paragraph(&mut self, lines: &[Line], i: usize, out: &mut MdLines) -> usize {
        let n = lines[i..].iter().take_while(|l| !l.1.is_empty() && !l.1.starts_with(' ')).count();
        let mut text = joined(&lines[i..i + n]);
        let mut end = i + n;
        let literal = text.ends_with("::");
        if literal {
            text.truncate(text.len() - 2);
            // "Text::" keeps a colon, "Text ::" none
            if !text.is_empty() && !text.ends_with(' ') {
                text.push(':');
            }
        }
        if !text.trim().is_empty() {
            let text = self.inline(text.trim(), 0);
            out.text(lines[i].0, paragraph(&text));
        }
        if literal {
            let start = end + lines[end..].iter().take_while(|l| l.1.is_empty()).count();
            let stop = block_end(lines, start, 1);
            if stop > start {
                let code = dedent(&lines[start..stop]);
                out.code(lines[start].0, "", &code.iter().map(|l| l.1.as_str()).collect::<Vec<_>>());
                end = stop;
            }
        }
        end
    }
}

/// The cells of a line of CSV
fn csv_cells(line: &str) -> Vec<String> {
    let (mut cells, mut cell, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = line.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => cells.push(std::mem::take(&mut cell).trim().to_owned()),
            _ => cell.push(c),
        }
    }
    cells.push(cell.trim().to_owned());
    cells
}

/// The characters of ".. |c| unicode:: 0xA9 U+2014 text"
fn unicode_text(value: &str) -> String {
    let value = value.split(" ..").next().unwrap_or("");
    let one = |word: &str| {
        let code = ["0x", "U+", "u+", "\\u", "x"].iter().find_map(|p| word.strip_prefix(p));
        let c = code.and_then(|c| u32::from_str_radix(c, 16).ok()).and_then(char::from_u32);
        c.map_or_else(|| word.to_owned(), String::from)
    };
    value.split_whitespace().map(one).collect()
}

/// The Markdown of a reStructuredText document
pub fn rst_to_markdown(text: &str) -> MdLines {
    let clean = |l: &str| l.replace('\t', "        ").trim_end().to_owned();
    let lines: Vec<Line> = text.lines().map(clean).enumerate().collect();
    let mut rst = Rst::default();
    rst.collect(&lines);
    let mut out = MdLines::default();
    rst.blocks(&lines, &mut out, 0);
    out
}
