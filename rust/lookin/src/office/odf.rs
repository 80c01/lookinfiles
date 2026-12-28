//! OpenDocument text documents (.odt) converted to simple HTML
//! (office/odf.rs)

#![forbid(unsafe_code)]

use crate::formats::metafile;
use crate::formats::zip_reader::ZipReader;
use crate::formats::zip_xml::{xml_attr, xml_resolve};
use crate::gettext::tr;
use crate::glib::{self, MarkupFlow, MarkupHandler};
use std::collections::{HashMap, HashSet};

const MAX_PART: usize = 64 * 1024 * 1024;
const MAX_IMAGE: usize = 4 * 1024 * 1024;

const STYLE_BOLD: u32 = 1 << 0;
const STYLE_ITALIC: u32 = 1 << 1;
const STYLE_UNDERLINE: u32 = 1 << 2;
const STYLE_STRIKE: u32 = 1 << 3;
/// The style sets the weight (normal overrides a parent)
const STYLE_BOLD_SET: u32 = 1 << 4;
const STYLE_ITALIC_SET: u32 = 1 << 5;

/// atoi() of glibc: (int)strtol(s, NULL, 10)
fn atoi(s: &[u8]) -> i32 {
    let s = &s[s.iter().take_while(|&&c| glib::c_isspace(c)).count()..];
    let (neg, digits) = match s.first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let mut v: i64 = 0;
    for &c in digits.iter().take_while(|c| c.is_ascii_digit()) {
        let d = (c - b'0') as i64;
        v = if neg { v.saturating_mul(10).saturating_sub(d) } else { v.saturating_mul(10).saturating_add(d) };
    }
    v as i32
}

// --- Styles ---

struct OdfStyle {
    flags: u32,
    parent: Option<Vec<u8>>,
    /// Outline level of a paragraph style, 0 if none
    heading: i32,
}

#[derive(Default)]
struct StylesParse {
    styles: HashMap<Vec<u8>, OdfStyle>,
    /// List style names whose first level is numbered
    numbered: HashSet<Vec<u8>>,
    current: Option<Vec<u8>>,
    current_list: Option<Vec<u8>>,
}

impl MarkupHandler for StylesParse {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        self.start_element(name, attrs);
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        match name {
            b"style:style" => self.current = None,
            b"text:list-style" => self.current_list = None,
            _ => {}
        }
        MarkupFlow::Go
    }
}

impl StylesParse {
    fn start_element(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) {
        let p = self;
        match name {
            b"style:style" => {
                let Some(sname) = xml_attr(attrs, b"name") else { return };
                let mut heading = xml_attr(attrs, b"default-outline-level").map_or(0, atoi);
                // Built-in names: "Title", "Subtitle", "Heading_20_1"
                if sname == b"Title" {
                    heading = 1;
                } else if sname == b"Subtitle" {
                    heading = 2;
                }
                let s =
                    OdfStyle { flags: 0, parent: xml_attr(attrs, b"parent-style-name").map(<[u8]>::to_vec), heading };
                p.styles.insert(sname.to_vec(), s);
                p.current = Some(sname.to_vec());
            }
            b"style:text-properties" => {
                let Some(cur) = p.current.as_ref().and_then(|c| p.styles.get_mut(c)) else { return };
                if let Some(weight) = xml_attr(attrs, b"font-weight") {
                    cur.flags |= STYLE_BOLD_SET;
                    if weight == b"bold" || atoi(weight) >= 600 {
                        cur.flags |= STYLE_BOLD;
                    }
                }
                if let Some(style) = xml_attr(attrs, b"font-style") {
                    cur.flags |= STYLE_ITALIC_SET;
                    if style == b"italic" || style == b"oblique" {
                        cur.flags |= STYLE_ITALIC;
                    }
                }
                if xml_attr(attrs, b"text-underline-style").is_some_and(|u| u != b"none") {
                    cur.flags |= STYLE_UNDERLINE;
                }
                if xml_attr(attrs, b"text-line-through-style").is_some_and(|s| s != b"none") {
                    cur.flags |= STYLE_STRIKE;
                }
            }
            b"text:list-style" => p.current_list = xml_attr(attrs, b"name").map(<[u8]>::to_vec),
            b"text:list-level-style-number" => {
                if let Some(list) = &p.current_list {
                    let level = xml_attr(attrs, b"level");
                    if level.is_none_or(|l| l == b"1") {
                        p.numbered.insert(list.clone());
                    }
                }
            }
            _ => {}
        }
    }
}

/// Flags of a style with its parents' (a child's explicit setting wins)
fn resolve_flags(styles: &HashMap<Vec<u8>, OdfStyle>, name: Option<&[u8]>, mut heading: Option<&mut i32>) -> u32 {
    let (mut flags, mut set) = (0, 0);
    let mut name = name;
    for _ in 0..16 {
        let Some(s) = name.and_then(|n| styles.get(n)) else { break };
        if let Some(h) = heading.as_deref_mut() {
            if *h == 0 && s.heading > 0 {
                *h = s.heading;
            }
        }
        if set & STYLE_BOLD_SET == 0 && s.flags & STYLE_BOLD_SET != 0 {
            set |= STYLE_BOLD_SET;
            flags |= s.flags & STYLE_BOLD;
        }
        if set & STYLE_ITALIC_SET == 0 && s.flags & STYLE_ITALIC_SET != 0 {
            set |= STYLE_ITALIC_SET;
            flags |= s.flags & STYLE_ITALIC;
        }
        flags |= s.flags & (STYLE_UNDERLINE | STYLE_STRIKE);
        name = s.parent.as_deref();
    }
    flags
}

// --- Body ---

struct BodyParse<'a> {
    zip: &'a ZipReader,
    styles: &'a StylesParse,
    out: Vec<u8>,
    max_text: usize,
    text_len: usize,
    truncated: bool,
    /// Depth inside skipped elements (notes, comments)
    skip: i32,
    /// Closing tags of open elements, in order
    closers: Vec<Vec<u8>>,
    list_depth: i32,
    /// "</ul>" / "</ol>" of open lists
    list_closers: Vec<&'static str>,
    in_header_rows: bool,
    /// Inside table cells: paragraphs without <p>
    cell_depth: i32,
}

impl BodyParse<'_> {
    fn push(&mut self, closer: &[u8]) {
        self.closers.push(closer.to_vec());
    }

    fn pop(&mut self) {
        if let Some(closer) = self.closers.pop() {
            self.out.extend_from_slice(&closer);
        }
    }

    /// Opening tags for style flags; returns the matching closing tags
    fn open_flags(&mut self, flags: u32) -> Vec<u8> {
        let mut close: Vec<u8> = Vec::new();
        for (bit, open, end) in [
            (STYLE_BOLD, "<b>", "</b>"),
            (STYLE_ITALIC, "<i>", "</i>"),
            (STYLE_UNDERLINE, "<u>", "</u>"),
            (STYLE_STRIKE, "<s>", "</s>"),
        ] {
            if flags & bit != 0 {
                self.out.extend_from_slice(open.as_bytes());
                close.splice(0..0, end.bytes());
            }
        }
        close
    }

    fn heading(&mut self, n: i32) {
        let n = n.clamp(1, 6);
        self.out.extend(format!("<h{n}>").bytes());
        self.push(format!("</h{n}>\n").as_bytes());
    }

    fn append_image(&mut self, href: Option<&[u8]>) {
        let Some(href) = href else { return };
        if href.windows(3).any(|w| w == b"://") {
            return;
        }
        let part = xml_resolve(b"", glib::until_nul(href));
        let Ok(data) = self.zip.read(glib::until_nul(&part), MAX_IMAGE) else {
            return;
        };
        let mime = if metafile::is_metafile(&data) { "image/svg+xml" } else { image_mime(&part) };
        let Some(data) = metafile::decodable(&part, data) else { return };
        let b64 = glib::base64_encode(&data);
        self.out.extend(format!("<img src=\"data:{mime};base64,").bytes());
        self.out.extend_from_slice(&b64);
        self.out.extend_from_slice(b"\">");
    }
}

fn image_mime(path: &[u8]) -> &'static str {
    let Some(dot) = path.iter().rposition(|&c| c == b'.') else { return "image/png" };
    match &path[dot..].to_ascii_lowercase()[..] {
        b".jpg" | b".jpeg" => "image/jpeg",
        b".gif" => "image/gif",
        b".svg" => "image/svg+xml",
        b".bmp" => "image/bmp",
        _ => "image/png",
    }
}

impl MarkupHandler for BodyParse<'_> {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        self.start_element(name, attrs);
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        self.end_element(name);
        MarkupFlow::Go
    }

    fn text(&mut self, text: &[u8], element: &[u8]) -> MarkupFlow {
        let b = self;
        // Text between elements of the body is not content (formatting whitespace)
        if b.skip > 0 || b.truncated || !element.starts_with(b"text:") {
            return MarkupFlow::Go;
        }
        b.out.extend(glib::markup_escape(text));
        b.text_len += text.len();
        if b.text_len > b.max_text {
            b.truncated = true;
            // Close what is open so the HTML stays balanced
            while !b.closers.is_empty() {
                b.pop();
            }
            return MarkupFlow::Stop;
        }
        MarkupFlow::Go
    }
}

impl BodyParse<'_> {
    fn start_element(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) {
        let b = self;
        if b.skip > 0 || b.truncated {
            b.skip += (b.skip > 0) as i32;
            return;
        }
        if matches!(
            name,
            b"text:note"
                | b"office:annotation"
                | b"text:tracked-changes"
                | b"presentation:notes"
                | b"text:sequence-decls"
                | b"office:forms"
        ) {
            b.skip = 1;
            return;
        }
        let style = xml_attr(attrs, b"style-name");
        match name {
            b"text:h" => b.heading(xml_attr(attrs, b"outline-level").map_or(1, atoi)),
            b"text:p" => {
                let mut heading = 0;
                let flags = resolve_flags(&b.styles.styles, style, Some(&mut heading));
                let inline_par = b.list_depth > 0 || b.cell_depth > 0;
                if heading > 0 && !inline_par {
                    b.heading(heading);
                } else {
                    if !inline_par {
                        b.out.extend_from_slice(b"<p>");
                    }
                    let mut closer = b.open_flags(flags);
                    closer.extend_from_slice(if inline_par { b" " } else { b"</p>\n" });
                    b.closers.push(closer);
                }
            }
            b"text:span" => {
                let closer = b.open_flags(resolve_flags(&b.styles.styles, style, None));
                b.closers.push(closer);
            }
            b"text:a" => {
                let href = xml_attr(attrs, b"href").unwrap_or_default();
                b.out.extend_from_slice(b"<a href=\"");
                b.out.extend(glib::markup_escape(href));
                b.out.extend_from_slice(b"\">");
                b.push(b"</a>");
            }
            b"text:list" => {
                let in_numbered = |s: Option<&[u8]>| s.is_some_and(|s| b.styles.numbered.contains(s));
                let mut numbered = in_numbered(style);
                if b.list_depth > 0 {
                    if let Some(last) = b.list_closers.last() {
                        numbered = last.starts_with("</ol") || in_numbered(style);
                    }
                }
                b.out.extend_from_slice(if numbered { b"<ol>\n" } else { b"<ul>\n" });
                b.list_closers.push(if numbered { "</ol>\n" } else { "</ul>\n" });
                b.list_depth += 1;
                b.push(b"");
            }
            b"text:list-item" | b"text:list-header" => {
                b.out.extend_from_slice(b"<li>");
                b.push(b"</li>\n");
            }
            b"table:table" => {
                b.out.extend_from_slice(b"<table>\n");
                b.push(b"</table>\n");
            }
            b"table:table-header-rows" => {
                b.in_header_rows = true;
                b.push(b"");
            }
            b"table:table-row" => {
                b.out.extend_from_slice(b"<tr>");
                b.push(b"</tr>\n");
            }
            b"table:table-cell" => {
                let header = b.in_header_rows;
                b.out.extend_from_slice(if header { b"<th>" } else { b"<td>" });
                b.push(if header { b"</th>" } else { b"</td>" });
                b.cell_depth += 1;
            }
            b"draw:image" => {
                b.append_image(xml_attr(attrs, b"href"));
                b.push(b"");
            }
            b"text:s" => {
                let n = xml_attr(attrs, b"c").map_or(1, |c| atoi(c).min(100));
                for _ in 0..n {
                    b.out.extend_from_slice(b"&#160;");
                }
                b.push(b"");
            }
            b"text:tab" => {
                b.out.extend_from_slice(b"&#160;&#160;&#160;&#160;");
                b.push(b"");
            }
            b"text:line-break" => {
                b.out.extend_from_slice(b"<br>");
                b.push(b"");
            }
            _ => b.push(b""),
        }
    }

    fn end_element(&mut self, name: &[u8]) {
        let b = self;
        if b.skip > 0 {
            b.skip -= 1;
            return;
        }
        if b.truncated {
            return;
        }
        match name {
            b"text:list" if !b.list_closers.is_empty() => {
                if let Some(closer) = b.list_closers.pop() {
                    b.out.extend_from_slice(closer.as_bytes());
                }
                b.list_depth -= 1;
            }
            b"table:table-header-rows" => b.in_header_rows = false,
            b"table:table-cell" => b.cell_depth -= 1,
            _ => {}
        }
        b.pop();
    }
}

// --- Metadata ---

#[derive(Default)]
struct MetaParse {
    title: Vec<u8>,
    creator: Vec<u8>,
    /// 1: title, 2: creator
    current: u8,
}

impl MarkupHandler for MetaParse {
    fn start(&mut self, name: &[u8], _attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        if name == b"dc:title" {
            self.current = 1;
        } else if name == b"dc:creator" || (name == b"meta:initial-creator" && self.creator.is_empty()) {
            self.creator.clear();
            self.current = 2;
        }
        MarkupFlow::Go
    }

    fn end(&mut self, _name: &[u8]) -> MarkupFlow {
        self.current = 0;
        MarkupFlow::Go
    }

    fn text(&mut self, text: &[u8], _element: &[u8]) -> MarkupFlow {
        match self.current {
            1 => self.title.extend_from_slice(text),
            2 => self.creator.extend_from_slice(text),
            _ => {}
        }
        MarkupFlow::Go
    }
}

/// The document at path as HTML: its text up to max_text bytes
pub fn odf_file_to_html(path: &[u8], max_text: usize) -> Result<Vec<u8>, ::glib::Error> {
    let zip = ZipReader::open(path)?;
    if !zip.has(b"content.xml") {
        return Err(glib::io_error(
            ::gio::IOErrorEnum::InvalidData,
            tr("not an OpenDocument file (no content.xml)").as_bytes(),
        ));
    }
    let mut sp = StylesParse::default();
    let _ = zip.read_xml(b"styles.xml", MAX_PART, true, &mut sp);
    // Automatic styles of content.xml override the named ones
    let _ = zip.read_xml(b"content.xml", MAX_PART, false, &mut sp);
    let mut b = BodyParse {
        zip: &zip,
        styles: &sp,
        out: Vec::new(),
        max_text,
        text_len: 0,
        truncated: false,
        skip: 0,
        closers: Vec::new(),
        list_depth: 0,
        list_closers: Vec::new(),
        in_header_rows: false,
        cell_depth: 0,
    };
    zip.read_xml(b"content.xml", MAX_PART, false, &mut b)?;
    let mut m = MetaParse::default();
    let _ = zip.read_xml(b"meta.xml", 1024 * 1024, true, &mut m);
    let mut doc = b"<html><head>".to_vec();
    let title = glib::strip(glib::until_nul(&m.title));
    let creator = glib::strip(glib::until_nul(&m.creator));
    if !title.is_empty() {
        doc.extend_from_slice(b"<title>");
        doc.extend(glib::markup_escape(title));
        doc.extend_from_slice(b"</title>");
    }
    if !creator.is_empty() {
        doc.extend_from_slice(b"<meta name=\"author\" content=\"");
        doc.extend(glib::markup_escape(creator));
        doc.extend_from_slice(b"\">");
    }
    doc.extend_from_slice(b"</head><body>\n");
    doc.extend_from_slice(glib::until_nul(&b.out));
    if b.truncated {
        doc.extend_from_slice(b"<hr>\n<p><i>");
        doc.extend_from_slice(tr("Document truncated: only the beginning is shown.").as_bytes());
        doc.extend_from_slice(b"</i></p>\n");
    }
    doc.extend_from_slice(b"</body></html>\n");
    Ok(glib::until_nul(&doc).to_vec())
}
