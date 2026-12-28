//! Bibliographies (BibTeX .bib) as a table of their references, sorted and
//! filtered like a spreadsheet (formats/bibtex_view.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::formats::table_order::{matches_text, FirstRows, RowOrder, SHOWN_ROWS};
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::{count_text, DocTable, DocWriter, PreviewStyle, TableView};

/// A reference: its type ("article"), its key and its fields, names in lower
/// case
#[derive(Debug, Default, PartialEq, Eq)]
pub struct BibEntry {
    pub kind: String,
    pub key: String,
    pub fields: Vec<(String, String)>,
}

impl BibEntry {
    /// The first of the fields that is there
    fn field(&self, names: &[&str]) -> &str {
        let find = |name: &&str| self.fields.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
        names.iter().find_map(find).unwrap_or_default()
    }
}

struct Parser<'a> {
    text: &'a str,
    pos: usize,
    /// The names of @string
    strings: Vec<(String, String)>,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn eat(&mut self, c: char) -> bool {
        self.skip_space();
        let found = self.peek() == Some(c);
        if found {
            self.pos += c.len_utf8();
        }
        found
    }

    fn skip_space(&mut self) {
        self.pos += self.rest().len() - self.rest().trim_start().len();
    }

    /// The text up to one of the characters of ends
    fn until(&mut self, ends: &[char]) -> &'a str {
        let rest = self.rest();
        let end = rest.find(ends).unwrap_or(rest.len());
        self.pos += end;
        rest[..end].trim()
    }

    /// The text between the braces or quotes at the cursor, braces inside
    /// balanced; what is left when nothing closes it
    fn quoted(&mut self, close: char) -> &'a str {
        self.pos += 1;
        let rest = self.rest();
        let mut depth = 0;
        let mut escaped = false;
        for (i, c) in rest.char_indices() {
            if depth == 0 && c == close && !escaped {
                self.pos += i + 1;
                return &rest[..i];
            }
            match c {
                '{' if !escaped => depth += 1,
                '}' if !escaped => depth -= 1,
                _ => {}
            }
            escaped = c == '\\' && !escaped;
        }
        self.pos = self.text.len();
        rest
    }

    /// Braces, quotes, numbers and names, joined by "#"
    fn value(&mut self) -> String {
        let mut out = String::new();
        loop {
            self.skip_space();
            match self.peek() {
                Some('{') => out.push_str(self.quoted('}')),
                Some('"') => out.push_str(self.quoted('"')),
                _ => {
                    let word = self.until(&[',', '#', '}', ')', '\n']);
                    let known = self.strings.iter().find(|(n, _)| n.eq_ignore_ascii_case(word));
                    out.push_str(known.map_or(word, |(_, v)| v));
                }
            }
            if !self.eat('#') {
                return out;
            }
        }
    }

    /// "name = value", more after commas, up to the brace that closes
    fn fields(&mut self) -> Vec<(String, String)> {
        let mut fields = Vec::new();
        loop {
            while self.eat(',') {}
            if self.eat('}') || self.eat(')') || self.peek().is_none() {
                return fields;
            }
            let start = self.pos;
            let name = self.until(&['=', ',', '}', ')', '@']).to_lowercase();
            if self.eat('=') {
                let value = self.value();
                fields.push((name, value));
            } else if self.peek() == Some('@') || self.pos == start {
                return fields; // the entry was not closed: the next one
            }
        }
    }
}

/// The references of a bibliography, as written
pub fn bibtex_parse(text: &str) -> Vec<BibEntry> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let strings = MONTHS.iter().enumerate().map(|(i, m)| ((*m).to_owned(), (i + 1).to_string())).collect();
    let mut p = Parser { text, pos: 0, strings };
    let mut entries = Vec::new();
    while let Some(at) = p.rest().find('@') {
        p.pos += at + 1;
        let kind = p.until(&['{', '(', '@', '\n']).to_lowercase();
        if !(p.eat('{') || p.eat('(')) || !kind.chars().all(char::is_alphanumeric) {
            continue; // text between the entries, such as an address
        }
        match kind.as_str() {
            "comment" | "preamble" => {
                p.pos -= 1;
                p.quoted('}');
            }
            "string" => {
                let fields = p.fields();
                p.strings.extend(fields);
            }
            _ => {
                let key = p.until(&[',', '}', ')', '\n']).to_owned();
                let fields = p.fields();
                entries.push(BibEntry { kind, key, fields });
            }
        }
    }
    entries
}

/// A value as it is read: accents of TeX as letters, braces and commands
/// dropped, on one line
pub fn bibtex_plain(value: &str) -> String {
    const ACCENTS: [(char, char); 11] = [
        ('\'', '\u{301}'),
        ('`', '\u{300}'),
        ('^', '\u{302}'),
        ('"', '\u{308}'),
        ('~', '\u{303}'),
        ('=', '\u{304}'),
        ('.', '\u{307}'),
        ('c', '\u{327}'),
        ('v', '\u{30c}'),
        ('u', '\u{306}'),
        ('H', '\u{30b}'),
    ];
    const LETTERS: [(&str, &str); 14] = [
        ("ss", "ß"),
        ("ae", "æ"),
        ("AE", "Æ"),
        ("oe", "œ"),
        ("OE", "Œ"),
        ("o", "ø"),
        ("O", "Ø"),
        ("aa", "å"),
        ("AA", "Å"),
        ("l", "ł"),
        ("L", "Ł"),
        ("i", "i"),
        ("j", "j"),
        ("textendash", "–"),
    ];
    let mut out = String::with_capacity(value.len());
    let chars: Vec<char> = value.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            '{' | '}' => {}
            '~' => out.push(' '),
            '-' if chars.get(i) == Some(&'-') => {
                out.push('–');
                while chars.get(i) == Some(&'-') {
                    i += 1;
                }
            }
            '\\' => {
                let Some(&command) = chars.get(i) else { break };
                let word: String = chars[i..].iter().take_while(|c| c.is_ascii_alphabetic()).collect();
                let accent = ACCENTS.iter().find(|(a, _)| *a == command).filter(|_| word.len() <= 1);
                if let Some((_, mark)) = accent {
                    // The letter after it, itself maybe written \i or {e}
                    i += 1;
                    while chars.get(i).is_some_and(|c| matches!(c, '{' | ' ' | '\\')) {
                        i += 1;
                    }
                    if let Some(letter) = chars.get(i).filter(|c| c.is_alphabetic()) {
                        out.push(*letter);
                        out.push(*mark);
                        i += 1;
                    }
                } else if word.is_empty() {
                    out.push(command); // \&, \%
                    i += 1;
                } else {
                    i += word.len();
                    if let Some((_, letter)) = LETTERS.iter().find(|(name, _)| *name == word) {
                        out.push_str(letter);
                    }
                    if chars.get(i) == Some(&' ') {
                        i += 1; // the space that ends the command
                    }
                }
            }
            _ => out.push(c),
        }
    }
    let composed = gtk4::glib::normalize(&out, gtk4::glib::NormalizeMode::DefaultCompose);
    composed.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "Knuth, Donald and Lamport, Leslie": the family names, two at most
fn authors_text(value: &str) -> String {
    let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let families: Vec<String> = value
        .split(" and ")
        .map(|name| match name.split_once(',') {
            Some((family, _)) => bibtex_plain(family),
            // A name in braces is that of an organisation
            None if name.starts_with('{') => bibtex_plain(name),
            None => bibtex_plain(name).split(' ').next_back().unwrap_or_default().to_owned(),
        })
        .collect();
    match families.as_slice() {
        [one] => one.clone(),
        [one, two] => format!("{one}, {two}"),
        _ => format!("{} et al.", families[0]),
    }
}

/// The table of the references, or why there is none; note: the text is cut
pub fn bibtex_view_append(
    doc: &mut DocWriter,
    text: &[u8],
    view: Option<&TableView>,
    note: Option<&[u8]>,
) -> Result<(), ParseError> {
    let entries = bibtex_parse(&glib::lossy(text));
    if entries.is_empty() {
        return Err(tr("no reference found").into());
    }
    let n = entries.len() as u64;
    doc.set_layout(true, false);
    doc.append_styled(
        PreviewStyle::Dim,
        &glib::printf_s(&ntr("Bibliography · %s reference", "Bibliography · %s references", n), &count_text(n)),
    );
    doc.append(b"\n");
    if let Some(note) = note {
        doc.note(note);
    }
    let view = view.filter(|v| !v.is_plain());
    let plain = TableView::default();
    let order = RowOrder::new(view.unwrap_or(&plain), 0, b',');
    let mut rows = FirstRows::new(&order, SHOWN_ROWS);
    for (i, e) in entries.iter().enumerate() {
        let people = authors_text(e.field(&["author", "editor", "organization"]));
        let year = e.field(&["year", "date"]).chars().filter(|c| !matches!(c, '{' | '}')).take(4).collect();
        let place =
            bibtex_plain(e.field(&["journal", "journaltitle", "booktitle", "publisher", "school", "institution"]));
        let title = bibtex_plain(e.field(&["title"]));
        let cells = [e.key.clone(), e.kind.clone(), people, year, title, place].map(String::into_bytes).to_vec();
        if let Some(key) = order.key(&cells, None) {
            rows.add(key, || (i as u32 + 1, cells));
        }
    }
    let matched = rows.seen;
    if view.is_some_and(|v| !v.filter.trim().is_empty()) {
        doc.note(&matches_text(matched));
    }
    doc.append(b"\n");
    let mut table = DocTable::new(6);
    table.set_row_numbers(true);
    table.set_max_cell_width(80);
    table.set_sortable(0, view.and_then(|v| v.sort(0)));
    table.set_header(&[tr("Key"), tr("Type"), tr("Authors"), tr("Year"), tr("Title"), tr("Published in")]);
    for (number, cells) in rows.finish() {
        table.add_numbered_row(number, &cells);
    }
    doc.add_table(&table);
    if matched > SHOWN_ROWS as u64 {
        doc.note(&glib::printf_s(&tr("\nShowing the first %s rows."), &count_text(SHOWN_ROWS as u64)));
    }
    Ok(())
}
