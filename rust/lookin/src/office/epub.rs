//! EPUB e-books (2 and 3) converted to HTML (office/epub.rs)

#![forbid(unsafe_code)]

use crate::formats::zip_reader::ZipReader;
use crate::formats::zip_xml::{xml_attr, xml_dirname, xml_local, xml_resolve, zip_xml_read};
use crate::gettext::tr;
use crate::glib::{self, MarkupFlow, MarkupHandler, StrHashOrder};
use std::collections::HashMap;
use std::ffi::{c_int, c_uint};

const MAX_PART: usize = 16 * 1024 * 1024;
const MAX_IMAGES: usize = 12 * 1024 * 1024;
const MAX_TOC: usize = 60;

/// What the package document says of the book
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EpubInfo {
    pub title: Option<Vec<u8>>,
    pub author: Option<Vec<u8>>,
    /// Spine items
    pub n_chapters: c_uint,
}

/// g_markup_escape_text() of the text up to a NUL
fn escape(text: &[u8]) -> Vec<u8> {
    glib::markup_escape(glib::until_nul(text))
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// A part name as the C string it was (up to a NUL)
fn part_name(part: &[u8]) -> &[u8] {
    glib::until_nul(part)
}

// --- container.xml ---

struct Container {
    opf: Option<Vec<u8>>,
}

impl MarkupHandler for Container {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        if self.opf.is_none() && xml_local(name) == b"rootfile" {
            self.opf = xml_attr(attrs, b"full-path").map(<[u8]>::to_vec);
        }
        MarkupFlow::Go
    }
}

// --- Package (OPF) ---

struct Item {
    /// Resolved part
    href: Vec<u8>,
    media_type: Option<Vec<u8>>,
    properties: Option<Vec<u8>>,
}

struct Opf {
    dir: Vec<u8>,
    /// Items, found by id through a table whose order picks the cover
    /// and nav items
    items: Vec<Item>,
    ids: StrHashOrder,
    /// Item ids
    spine: Vec<Vec<u8>>,
    /// EPUB 2 NCX (spine toc attribute)
    toc_id: Option<Vec<u8>>,
    /// EPUB 2 <meta name="cover">
    cover_id: Option<Vec<u8>>,
    /// "title", "creator"... -> text (first)
    meta: HashMap<Vec<u8>, Vec<u8>>,
    text: Vec<u8>,
    /// Metadata element being read
    current: Option<Vec<u8>>,
}

impl Opf {
    /// The index of an item
    fn item(&self, id: &[u8]) -> Option<usize> {
        self.ids.get(glib::until_nul(id))
    }
}

impl MarkupHandler for Opf {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        let o = self;
        let n = xml_local(name);
        let attr = |want: &[u8]| xml_attr(attrs, want);
        if n == b"item" {
            if let (Some(id), Some(href)) = (attr(b"id"), attr(b"href")) {
                let resolved = xml_resolve(part_name(&o.dir), href);
                o.items.push(Item {
                    href: resolved,
                    media_type: attr(b"media-type").map(<[u8]>::to_vec),
                    properties: attr(b"properties").map(<[u8]>::to_vec),
                });
                o.ids.insert(id, o.items.len() - 1);
            }
        } else if n == b"itemref" {
            let linear = attr(b"linear");
            if let Some(idref) = attr(b"idref") {
                if linear != Some(b"no") {
                    o.spine.push(idref.to_vec());
                }
            }
        } else if n == b"spine" {
            o.toc_id = attr(b"toc").map(<[u8]>::to_vec);
        } else if n == b"meta" && attr(b"name") == Some(b"cover") {
            o.cover_id = attr(b"content").map(<[u8]>::to_vec);
        } else if name.starts_with(b"dc:") {
            o.current = Some(n.to_vec());
            o.text.clear();
        }
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        let o = self;
        if o.current.is_some() && name.starts_with(b"dc:") {
            let current = o.current.take().unwrap_or_default();
            let value = glib::strip(glib::until_nul(&o.text)).to_vec();
            if !value.is_empty() {
                o.meta.entry(current).or_insert(value);
            }
        }
        MarkupFlow::Go
    }

    fn text(&mut self, text: &[u8], _element: &[u8]) -> MarkupFlow {
        if self.current.is_some() {
            self.text.extend_from_slice(text);
        }
        MarkupFlow::Go
    }
}

// --- Table of contents ---

#[derive(Default)]
struct Toc {
    /// "<li>..</li>" contents
    entries: Vec<Vec<u8>>,
    /// <ol> / navPoint depth
    depth: c_int,
    /// EPUB 3: inside <nav epub:type="toc">
    in_toc_nav: bool,
    in_label: bool,
    label: Vec<u8>,
    nav_depth: c_int,
}

impl Toc {
    fn add(&mut self) {
        let label = glib::strip(glib::until_nul(&self.label)).to_vec();
        if !label.is_empty() && self.entries.len() < MAX_TOC {
            let mut line = Vec::new();
            for _ in 1..self.depth {
                line.extend_from_slice(b"&#160;&#160;&#160;&#160;");
            }
            line.extend(escape(&label));
            self.entries.push(line);
        }
        self.label.clear();
    }
}

impl MarkupHandler for Toc {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        let t = self;
        let n = xml_local(name);
        if n == b"nav" {
            if xml_attr(attrs, b"type").is_some_and(|ty| find(ty, b"toc").is_some()) {
                t.in_toc_nav = true;
                t.nav_depth = 0;
            }
            if t.in_toc_nav {
                t.nav_depth += 1;
            }
        } else if t.in_toc_nav && n == b"ol" {
            t.depth += 1;
        } else if t.in_toc_nav && n == b"a" {
            t.in_label = true;
            t.label.clear();
        } else if n == b"navPoint" {
            t.depth += 1;
        } else if n == b"text" && t.depth > 0 {
            t.in_label = true;
            t.label.clear();
        }
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        let t = self;
        let n = xml_local(name);
        if n == b"nav" && t.in_toc_nav {
            t.nav_depth -= 1;
            if t.nav_depth == 0 {
                t.in_toc_nav = false;
            }
        } else if t.in_toc_nav && n == b"ol" {
            t.depth -= 1;
        } else if t.in_label && (n == b"a" || n == b"text") {
            t.in_label = false;
            t.add();
        } else if n == b"navPoint" {
            t.depth -= 1;
        }
        MarkupFlow::Go
    }

    fn text(&mut self, text: &[u8], _element: &[u8]) -> MarkupFlow {
        if self.in_label {
            self.label.extend_from_slice(text);
        }
        MarkupFlow::Go
    }
}

// --- Chapters ---

fn mime_of(part: &[u8]) -> &'static str {
    let Some(dot) = part.iter().rposition(|&c| c == b'.') else { return "image/png" };
    let ext = part[dot..].to_ascii_lowercase();
    match &ext[..] {
        b".jpg" | b".jpeg" => "image/jpeg",
        b".gif" => "image/gif",
        b".svg" => "image/svg+xml",
        _ => "image/png",
    }
}

/// data: URI of an image part, None if missing or over the image budget
fn image_uri(zip: &ZipReader, part: &[u8], budget: &mut usize) -> Option<Vec<u8>> {
    let part = part_name(part);
    let size = zip.size(part).map_or(-1, |s| s as i64);
    if size <= 0 || size as u64 > *budget as u64 {
        return None;
    }
    let data = zip.read(part, *budget).ok()?;
    *budget -= data.len();
    let b64 = glib::base64_encode(&data);
    Some([format!("data:{};base64,", mime_of(part)).as_bytes(), &b64].concat())
}

/// Inner HTML of <body>, with image sources ("src", "xlink:href") turned
/// into data: URIs
fn chapter_body(zip: &ZipReader, part: &[u8], image_budget: &mut usize) -> Option<Vec<u8>> {
    let part = part_name(part);
    let data = zip.read(part, MAX_PART).ok()?;
    // g_utf8_make_valid(): a NUL becomes U+FFFD, so the text has none
    let html = glib::make_valid(&data);
    let mut start = 0;
    if let Some(body) = find(&html, b"<body") {
        start = html[body..].iter().position(|&c| c == b'>').map_or(body, |gt| body + gt + 1);
    }
    let rest = &html[start..];
    let inner = match rest.windows(7).rposition(|w| w == b"</body>") {
        Some(end) => &rest[..end],
        None => rest,
    };
    let dir = xml_dirname(part);
    let mut out = Vec::with_capacity(inner.len());
    let mut p = inner;
    while !p.is_empty() {
        let a = find(p, b"src=\"");
        let b = find(p, b"xlink:href=\"");
        let (src, attr_len) = match (a, b) {
            (Some(a), b) if b.is_none_or(|b| a < b) => (a, 5),
            (_, Some(b)) => (b, 12),
            _ => {
                out.extend_from_slice(p);
                break;
            }
        };
        let value = &p[src + attr_len..];
        let Some(close) = value.iter().position(|&c| c == b'"') else {
            out.extend_from_slice(p);
            break;
        };
        out.extend_from_slice(&p[..src]);
        let target = &value[..close];
        let mut uri = None;
        if !target.starts_with(b"data:") && find(target, b"://").is_none() {
            let image_part = xml_resolve(dir, part_name(target));
            uri = image_uri(zip, &image_part, image_budget);
        }
        out.extend_from_slice(b"src=\"");
        out.extend_from_slice(uri.as_deref().unwrap_or(target));
        out.push(b'"');
        p = &value[close + 1..];
    }
    Some(out)
}

/// The HTML of the book (the package document parsed into o)
fn book_html(zip: &ZipReader, o: &Opf, max_text: usize) -> Vec<u8> {
    let title = o.meta.get(&b"title"[..]);
    let author = o.meta.get(&b"creator"[..]);
    let mut out = b"<html><head>".to_vec();
    if let Some(t) = title {
        out.extend_from_slice(b"<title>");
        out.extend(escape(t));
        out.extend_from_slice(b"</title>");
    }
    if let Some(a) = author {
        out.extend_from_slice(b"<meta name=\"author\" content=\"");
        out.extend(escape(a));
        out.extend_from_slice(b"\">");
    }
    out.extend_from_slice(b"</head><body>\n");
    // Cover: EPUB 3 "cover-image" property, or EPUB 2 meta
    let mut image_budget = MAX_IMAGES;
    let mut cover = o.cover_id.as_deref().and_then(|id| o.item(id));
    let mut nav: Option<usize> = None;
    for i in o.ids.values() {
        if let Some(props) = &o.items[i].properties {
            if find(props, b"cover-image").is_some() {
                cover = Some(i);
            }
            if find(props, b"nav").is_some() {
                nav = Some(i);
            }
        }
    }
    if let Some(c) = cover.map(|i| &o.items[i]) {
        if c.media_type.as_deref().is_some_and(|m| m.starts_with(b"image/")) {
            if let Some(uri) = image_uri(zip, &c.href, &mut image_budget) {
                out.extend_from_slice(b"<p><img src=\"");
                out.extend(uri);
                out.extend_from_slice(b"\"></p>\n");
            }
        }
    }
    // Other metadata
    for (key, label) in [("publisher", "Publisher"), ("date", "Date"), ("language", "Language")] {
        if let Some(v) = o.meta.get(key.as_bytes()) {
            out.extend(format!("<p><b>{label}:</b> ").bytes());
            out.extend(escape(v));
            out.extend_from_slice(b"</p>\n");
        }
    }
    if let Some(d) = o.meta.get(&b"description"[..]) {
        // Often HTML itself
        out.extend_from_slice(b"<blockquote>");
        out.extend_from_slice(d);
        out.extend_from_slice(b"</blockquote>\n");
    }
    // Table of contents
    let mut toc = Toc::default();
    let ncx = o.toc_id.as_deref().and_then(|id| o.item(id));
    if let Some(n) = nav {
        let _ = zip_xml_read(zip, part_name(&o.items[n].href), MAX_PART, true, &mut toc);
    }
    if toc.entries.is_empty() {
        if let Some(n) = ncx {
            toc.depth = 0;
            let _ = zip_xml_read(zip, part_name(&o.items[n].href), MAX_PART, true, &mut toc);
        }
    }
    if !toc.entries.is_empty() {
        out.extend_from_slice(b"<h2>");
        out.extend_from_slice(tr("Contents").to_bytes());
        out.extend_from_slice(b"</h2>\n<ul>\n");
        for e in &toc.entries {
            out.extend_from_slice(b"<li>");
            out.extend_from_slice(e);
            out.extend_from_slice(b"</li>\n");
        }
        out.extend_from_slice(b"</ul>\n");
    }
    // Chapters in reading order (the navigation document is skipped)
    let mut text = 0;
    let mut cut = false;
    for id in &o.spine {
        let Some(item) = o.item(id) else { continue };
        if Some(item) == nav || Some(item) == cover {
            continue;
        }
        if text > max_text {
            cut = true;
            break;
        }
        if let Some(body) = chapter_body(zip, &o.items[item].href, &mut image_budget) {
            out.extend_from_slice(b"<hr>\n");
            out.extend_from_slice(&body);
            out.push(b'\n');
            text += body.len();
        }
    }
    if cut {
        out.extend_from_slice(b"<hr>\n<p><i>");
        out.extend_from_slice(tr("Only the first chapters are shown.").to_bytes());
        out.extend_from_slice(b"</i></p>\n");
    }
    out.extend_from_slice(b"</body></html>\n");
    out
}

/// The book at path as HTML (chapters while under max_text bytes), with
/// what its package document says of it
pub fn epub_file_to_html(path: &[u8], max_text: usize) -> Result<(Vec<u8>, EpubInfo), ::glib::Error> {
    let zip = ZipReader::open(path)?;
    let mut container = Container { opf: None };
    zip_xml_read(&zip, b"META-INF/container.xml", 1024 * 1024, false, &mut container)?;
    let Some(opf_part) = container.opf else {
        return Err(glib::io_error(
            ::gio::IOErrorEnum::InvalidData,
            tr("not an EPUB (no package document)").as_bytes(),
        ));
    };
    let opf_part = part_name(&opf_part);
    let mut o = Opf {
        dir: xml_dirname(opf_part).to_vec(),
        items: Vec::new(),
        ids: StrHashOrder::new(),
        spine: Vec::new(),
        toc_id: None,
        cover_id: None,
        meta: HashMap::new(),
        text: Vec::new(),
        current: None,
    };
    zip_xml_read(&zip, opf_part, MAX_PART, false, &mut o)?;
    let html = book_html(&zip, &o, max_text);
    let info = EpubInfo {
        title: o.meta.get(&b"title"[..]).map(|v| glib::until_nul(v).to_vec()),
        author: o.meta.get(&b"creator"[..]).map(|v| glib::until_nul(v).to_vec()),
        n_chapters: o.spine.len() as c_uint,
    };
    Ok((glib::until_nul(&html).to_vec(), info))
}
