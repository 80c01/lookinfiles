//! FictionBook e-books (.fb2, .fb2.zip) converted to HTML (office/fb2.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::core::text_encoding;
use crate::formats::zip_reader::ZipReader;
use crate::formats::zip_xml::{xml_attr, xml_local};
use crate::gettext::tr;
use crate::glib::{self, MarkupFlow, MarkupHandler};
use std::collections::HashMap;

/// Elements inside one another at most: the names of all of them are looked at
const MAX_DEPTH: usize = 256;
const MAX_BOOK: usize = 64 * 1024 * 1024;
/// Bytes of pictures shown at most, as they are in the file
const MAX_IMAGES: usize = 16 * 1024 * 1024;

/// The pictures of the book: they are at its end, the text before
#[derive(Default)]
struct Pictures {
    current: Option<(String, String)>,
    text: Vec<u8>,
    total: usize,
    all: HashMap<String, String>,
}

impl MarkupHandler for Pictures {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        if xml_local(name) == b"binary" {
            let get = |n: &[u8]| xml_attr(attrs, n).map(glib::lossy).unwrap_or_default();
            self.current = Some((get(b"id"), get(b"content-type")));
            self.text.clear();
        }
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        if xml_local(name) == b"binary" {
            if let Some((id, mime)) = self.current.take() {
                let data: String = self.text.iter().filter(|b| !b.is_ascii_whitespace()).map(|&b| b as char).collect();
                self.total += data.len();
                let mime = if mime.starts_with("image/") { mime } else { "image/jpeg".to_owned() };
                if self.total <= MAX_IMAGES && !mime.contains(['"', '<']) {
                    self.all.insert(id, format!("data:{mime};base64,{data}"));
                }
            }
        }
        MarkupFlow::Go
    }

    fn text(&mut self, text: &[u8], _element: &[u8]) -> MarkupFlow {
        if self.current.is_some() && self.text.len() <= MAX_IMAGES {
            self.text.extend_from_slice(text);
        }
        MarkupFlow::Go
    }
}

/// What the start and the end of an element become
fn tags(name: &[u8]) -> Option<(&'static str, &'static str)> {
    Some(match name {
        b"p" => ("<p>", "</p>\n"),
        b"emphasis" => ("<em>", "</em>"),
        b"strong" => ("<strong>", "</strong>"),
        b"strikethrough" => ("<s>", "</s>"),
        b"sub" => ("<sub>", "</sub>"),
        b"sup" => ("<sup>", "</sup>"),
        b"code" => ("<code>", "</code>"),
        b"subtitle" => ("<p><strong>", "</strong></p>\n"),
        b"epigraph" | b"cite" | b"annotation" | b"poem" => ("<blockquote>", "</blockquote>\n"),
        b"text-author" => ("<p><em>— ", "</em></p>\n"),
        b"stanza" => ("<p>", "</p>\n"),
        b"v" => ("", "<br>"),
        b"empty-line" => ("<br>", ""),
        b"table" => ("<table>", "</table>\n"),
        b"tr" => ("<tr>", "</tr>"),
        b"th" => ("<th>", "</th>"),
        b"td" => ("<td>", "</td>"),
        _ => return None,
    })
}

#[derive(Default)]
struct Book {
    pictures: HashMap<String, String>,
    html: String,
    max_text: usize,
    open: Vec<Vec<u8>>,
    /// Sections around the text
    level: usize,
    /// Inside a title: its paragraphs are lines of it
    title: bool,
    /// The parts of the names of the authors
    author: Vec<String>,
    authors: Vec<String>,
    name: String,
    text: String,
    cover: String,
}

impl Book {
    fn within(&self, name: &[u8]) -> bool {
        self.open.iter().any(|n| n == name)
    }

    fn image(&self, attrs: &[(&[u8], &[u8])]) -> String {
        let id = xml_attr(attrs, b"href").map(glib::lossy).unwrap_or_default();
        let picture = self.pictures.get(id.trim_start_matches('#'));
        picture.map_or(String::new(), |data| format!("<img src=\"{data}\">"))
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

impl MarkupHandler for Book {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        let name = xml_local(name);
        if self.open.len() >= MAX_DEPTH {
            return MarkupFlow::Stop;
        }
        let body = self.within(b"body");
        self.open.push(name.to_vec());
        if self.within(b"title-info") {
            self.text.clear();
            if name == b"image" && self.cover.is_empty() {
                self.cover = self.image(attrs);
            }
            if name == b"p" {
                self.html.push_str("<p>");
            }
            return MarkupFlow::Go;
        }
        if name == b"body" {
            // The notes have a body of their own
            self.html.push_str("<hr>\n");
        }
        if !body {
            return MarkupFlow::Go;
        }
        if self.html.len() > self.max_text {
            return MarkupFlow::Stop;
        }
        match name {
            b"section" => self.level += 1,
            b"title" => {
                self.title = true;
                self.html.push_str(&format!("<h{}>", (self.level + 1).clamp(2, 6)));
            }
            b"p" if self.title => {
                if !self.html.ends_with('>') {
                    self.html.push_str("<br>");
                }
            }
            b"image" => {
                let image = self.image(attrs);
                self.html.push_str(&image);
            }
            _ => {
                if let Some((open, _)) = tags(name) {
                    self.html.push_str(open);
                }
            }
        }
        MarkupFlow::Go
    }

    fn end(&mut self, _name: &[u8]) -> MarkupFlow {
        let name = self.open.pop().unwrap_or_default();
        if self.within(b"title-info") {
            let text = std::mem::take(&mut self.text).trim().to_owned();
            match name.as_slice() {
                b"book-title" => self.name = text,
                b"first-name" | b"middle-name" | b"last-name" | b"nickname" if !text.is_empty() => {
                    self.author.push(text)
                }
                b"author" => self.authors.push(std::mem::take(&mut self.author).join(" ")),
                b"translator" => self.author.clear(),
                b"p" => self.html.push_str(&format!("{}</p>\n", escape(&text))),
                _ => {}
            }
            return MarkupFlow::Go;
        }
        if !self.within(b"body") {
            return MarkupFlow::Go;
        }
        match name.as_slice() {
            b"section" => self.level = self.level.saturating_sub(1),
            b"title" => {
                self.title = false;
                self.html.push_str(&format!("</h{}>\n", (self.level + 1).clamp(2, 6)));
            }
            b"p" if self.title => {}
            _ => {
                if let Some((_, close)) = tags(&name) {
                    self.html.push_str(close);
                }
            }
        }
        MarkupFlow::Go
    }

    fn text(&mut self, text: &[u8], _element: &[u8]) -> MarkupFlow {
        let text = glib::lossy(text);
        if self.within(b"title-info") {
            self.text.push_str(&text);
        } else if self.within(b"body") && !(text.trim().is_empty() && text.contains('\n')) {
            self.html.push_str(&escape(&text));
        }
        MarkupFlow::Go
    }
}

/// The text of the file in UTF-8: its XML declaration says its encoding
fn decode(data: &[u8]) -> Vec<u8> {
    let start = String::from_utf8_lossy(&data[..data.len().min(200)]).into_owned();
    let declared = start.split_once("encoding=").and_then(|(_, rest)| {
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        rest[1..].split(quote).next().map(str::to_owned)
    });
    let converted = declared
        .filter(|e| !e.eq_ignore_ascii_case("utf-8") && e.bytes().all(|b| b.is_ascii_graphic()))
        .and_then(|e| glib::convert(data, "UTF-8", &e));
    converted.unwrap_or_else(|| text_encoding::to_utf8(data).0.as_bytes().to_vec())
}

/// The HTML of the book data (its XML), its text up to max_text bytes
pub fn fb2_to_html(data: &[u8], max_text: usize) -> Result<Vec<u8>, ParseError> {
    let xml = decode(data);
    let xml = xml.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&xml);
    let mut pictures = Pictures::default();
    // (a book cut or damaged shows what it has)
    let _ = glib::markup_parse(xml, 0, &mut pictures);
    let mut book = Book { pictures: pictures.all, max_text, ..Default::default() };
    let parsed = glib::markup_parse(xml, 0, &mut book);
    if book.name.is_empty() && book.html.is_empty() {
        let why = parsed.err().map_or(tr("Not a FictionBook e-book"), |e| e.message().to_owned());
        return Err(why.into());
    }
    let mut out = format!("<h1>{}</h1>\n", escape(&book.name));
    book.authors.retain(|a| !a.is_empty());
    if !book.authors.is_empty() {
        out.push_str(&format!("<p><em>{}</em></p>\n", escape(&book.authors.join(", "))));
    }
    if !book.cover.is_empty() {
        out.push_str(&format!("<p>{}</p>\n", book.cover));
    }
    Ok((out + &book.html).into_bytes())
}

/// The HTML of the book at path, in a ZIP archive or not
pub fn fb2_file_to_html(path: &[u8], max_text: usize) -> Result<Vec<u8>, gtk4::glib::Error> {
    if let Ok(zip) = ZipReader::open(path) {
        let mut names = (0..zip.n_entries()).filter_map(|i| zip.name(i));
        let entry = names.find(|n| n.to_ascii_lowercase().ends_with(b".fb2"));
        let entry = entry.ok_or_else(|| ParseError::from(tr("Not a FictionBook e-book")))?;
        return Ok(fb2_to_html(&zip.read(entry, MAX_BOOK)?, max_text)?);
    }
    let data = gtk4::glib::file_get_contents(glib::path_from_bytes(path))?;
    Ok(fb2_to_html(&data[..data.len().min(MAX_BOOK)], max_text)?)
}
