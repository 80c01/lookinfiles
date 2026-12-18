//! EPUB e-books (2 and 3) converted to HTML (src/office/epub.h)

use crate::formats::zip_reader::{zip_reader_free, zip_reader_get_size, zip_reader_open, zip_reader_read, ZipReader};
use crate::formats::zip_xml::{zip_xml_attr, zip_xml_dirname, zip_xml_local, zip_xml_parse, zip_xml_resolve};
use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, strdup, GHashTable, GMarkupParser};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;

const MAX_PART: usize = 16 * 1024 * 1024;
const MAX_IMAGES: usize = 12 * 1024 * 1024;
const MAX_TOC: usize = 60;
// GIOErrorEnum
use gtk4::gio::ffi::G_IO_ERROR_INVALID_DATA as IO_ERROR_INVALID_DATA;

/// EpubInfo
#[repr(C)]
pub struct EpubInfo {
    title: *mut c_char,
    author: *mut c_char,
    /// Spine items
    n_chapters: c_uint,
}

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_markup_escape_text(text: *const c_char, len: isize) -> *mut c_char;
    fn g_base64_encode(data: *const u8, len: usize) -> *mut c_char;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
}

fn escape(text: &[u8]) -> Vec<u8> {
    let t = cstring(text);
    // SAFETY: a C string; GLib returns a new string
    unsafe { glib::take(g_markup_escape_text(t.as_ptr(), -1)) }.unwrap_or_default()
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The local name of an element
unsafe fn local<'a>(name: *const c_char) -> &'a [u8] {
    cstr(zip_xml_local(name)).unwrap_or_default()
}

/// The value of an attribute by local name
unsafe fn attr<'a>(names: *mut *const c_char, values: *mut *const c_char, name: &CStr) -> Option<&'a [u8]> {
    cstr(zip_xml_attr(names.cast(), values.cast(), name.as_ptr()))
}

// --- container.xml ---

unsafe extern "C" fn container_start(_ctx: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let opf = &mut *(data as *mut Option<Vec<u8>>);
    if opf.is_none() && local(name) == b"rootfile" {
        // g_strdup() of NULL: still none
        *opf = attr(names, values, c"full-path").map(<[u8]>::to_vec);
    }
}

static CONTAINER_PARSER: GMarkupParser = GMarkupParser { start_element: Some(container_start), ..GMarkupParser::NONE };

// --- Package (OPF) ---

struct Item {
    /// Resolved part
    href: CString,
    media_type: Option<Vec<u8>>,
    properties: Option<Vec<u8>>,
}

unsafe extern "C" fn item_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut Item));
}

struct Opf {
    dir: CString,
    /// id -> Item (a GHashTable: its order picks the cover and nav items)
    items: *mut GHashTable,
    /// Item ids
    spine: Vec<CString>,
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
    unsafe fn item(&self, id: &[u8]) -> *const Item {
        glib::g_hash_table_lookup(self.items, cstring(id).as_ptr().cast()) as *const Item
    }
}

unsafe extern "C" fn opf_start(_ctx: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let o = &mut *(data as *mut Opf);
    let n = local(name);
    if n == b"item" {
        let id = zip_xml_attr(names.cast(), values.cast(), c"id".as_ptr());
        let href = zip_xml_attr(names.cast(), values.cast(), c"href".as_ptr());
        if !id.is_null() && !href.is_null() {
            let resolved = glib::take(zip_xml_resolve(o.dir.as_ptr(), href)).unwrap_or_default();
            let it = Box::new(Item {
                href: cstring(&resolved),
                media_type: attr(names, values, c"media-type").map(<[u8]>::to_vec),
                properties: attr(names, values, c"properties").map(<[u8]>::to_vec),
            });
            glib::g_hash_table_replace(o.items, glib::strdup(cstr(id).unwrap_or_default()).cast(), Box::into_raw(it).cast());
        }
    } else if n == b"itemref" {
        let linear = attr(names, values, c"linear");
        if let Some(idref) = attr(names, values, c"idref") {
            if linear != Some(b"no") {
                o.spine.push(cstring(idref));
            }
        }
    } else if n == b"spine" {
        o.toc_id = attr(names, values, c"toc").map(<[u8]>::to_vec);
    } else if n == b"meta" && attr(names, values, c"name") == Some(b"cover") {
        o.cover_id = attr(names, values, c"content").map(<[u8]>::to_vec);
    } else if cstr(name).unwrap_or_default().starts_with(b"dc:") {
        o.current = Some(n.to_vec());
        o.text.clear();
    }
}

unsafe extern "C" fn opf_end(_ctx: *mut c_void, name: *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let o = &mut *(data as *mut Opf);
    if o.current.is_some() && cstr(name).unwrap_or_default().starts_with(b"dc:") {
        let current = o.current.take().unwrap_or_default();
        let value = glib::strip(glib::until_nul(&o.text)).to_vec();
        if !value.is_empty() {
            o.meta.entry(current).or_insert(value);
        }
    }
}

unsafe extern "C" fn opf_text(_ctx: *mut c_void, text: *const c_char, len: usize, data: *mut c_void, _error: *mut *mut c_void) {
    let o = &mut *(data as *mut Opf);
    if o.current.is_some() {
        o.text.extend_from_slice(std::slice::from_raw_parts(text.cast(), len));
    }
}

static OPF_PARSER: GMarkupParser = GMarkupParser { start_element: Some(opf_start), end_element: Some(opf_end), text: Some(opf_text), ..GMarkupParser::NONE };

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

unsafe extern "C" fn nav_start(_ctx: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let t = &mut *(data as *mut Toc);
    let n = local(name);
    if n == b"nav" {
        if attr(names, values, c"type").is_some_and(|ty| find(ty, b"toc").is_some()) {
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
}

unsafe extern "C" fn nav_end(_ctx: *mut c_void, name: *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let t = &mut *(data as *mut Toc);
    let n = local(name);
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
}

unsafe extern "C" fn nav_text(_ctx: *mut c_void, text: *const c_char, len: usize, data: *mut c_void, _error: *mut *mut c_void) {
    let t = &mut *(data as *mut Toc);
    if t.in_label {
        t.label.extend_from_slice(std::slice::from_raw_parts(text.cast(), len));
    }
}

static NAV_PARSER: GMarkupParser = GMarkupParser { start_element: Some(nav_start), end_element: Some(nav_end), text: Some(nav_text), ..GMarkupParser::NONE };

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

/// The content of an entry (with the NUL zip_reader_read() puts after it)
unsafe fn read_entry(zip: *mut ZipReader, part: &CStr, max: usize) -> Option<Vec<u8>> {
    let bytes = zip_reader_read(zip, part.as_ptr(), max, null_mut());
    if bytes.is_null() {
        return None;
    }
    let mut len = 0;
    let data = g_bytes_get_data(bytes, &mut len) as *const u8;
    let out = if len == 0 { Vec::new() } else { std::slice::from_raw_parts(data, len).to_vec() };
    g_bytes_unref(bytes);
    Some(out)
}

/// data: URI of an image part, None if missing or over the image budget
unsafe fn image_uri(zip: *mut ZipReader, part: &CStr, budget: &mut usize) -> Option<Vec<u8>> {
    let size = zip_reader_get_size(zip, part.as_ptr());
    if size <= 0 || size as u64 > *budget as u64 {
        return None;
    }
    let data = read_entry(zip, part, *budget)?;
    *budget -= data.len();
    let b64 = glib::take(g_base64_encode(data.as_ptr(), data.len())).unwrap_or_default();
    Some([format!("data:{};base64,", mime_of(part.to_bytes())).as_bytes(), &b64].concat())
}

/// Inner HTML of <body>, with image sources ("src", "xlink:href") turned
/// into data: URIs
unsafe fn chapter_body(zip: *mut ZipReader, part: &CStr, image_budget: &mut usize) -> Option<Vec<u8>> {
    let data = read_entry(zip, part, MAX_PART)?;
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
    let dir = cstring(&glib::take(zip_xml_dirname(part.as_ptr())).unwrap_or_default());
    let mut out = Vec::with_capacity(inner.len());
    let mut p = inner;
    while !p.is_empty() {
        let a = find(p, b"src=\"");
        let b = find(p, b"xlink:href=\"");
        let (src, attr_len) = match (a, b) {
            (Some(a), b) if b.map_or(true, |b| a < b) => (a, 5),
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
            let image_part = glib::take(zip_xml_resolve(dir.as_ptr(), cstring(target).as_ptr())).unwrap_or_default();
            uri = image_uri(zip, &cstring(&image_part), image_budget);
        }
        out.extend_from_slice(b"src=\"");
        out.extend_from_slice(uri.as_deref().unwrap_or(target));
        out.push(b'"');
        p = &value[close + 1..];
    }
    Some(out)
}

/// The HTML of the book (the package document parsed into o)
unsafe fn book_html(zip: *mut ZipReader, o: &Opf, max_text: usize) -> Vec<u8> {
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
    let mut cover = o.cover_id.as_deref().map_or(std::ptr::null(), |id| o.item(id));
    let mut nav: *const Item = std::ptr::null();
    for (_, value) in glib::hash_table_pairs(o.items) {
        let item = &*(value as *const Item);
        if let Some(props) = &item.properties {
            if find(props, b"cover-image").is_some() {
                cover = item;
            }
            if find(props, b"nav").is_some() {
                nav = item;
            }
        }
    }
    if let Some(c) = cover.as_ref() {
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
    let ncx = o.toc_id.as_deref().map_or(std::ptr::null(), |id| o.item(id));
    if let Some(n) = nav.as_ref() {
        zip_xml_parse(zip.cast(), n.href.as_ptr(), MAX_PART, 1, &NAV_PARSER, (&mut toc as *mut Toc).cast(), null_mut());
    }
    if toc.entries.is_empty() {
        if let Some(n) = ncx.as_ref() {
            toc.depth = 0;
            zip_xml_parse(zip.cast(), n.href.as_ptr(), MAX_PART, 1, &NAV_PARSER, (&mut toc as *mut Toc).cast(), null_mut());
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
        let item = o.item(id.as_bytes());
        if item.is_null() || item == nav || item == cover {
            continue;
        }
        if text > max_text {
            cut = true;
            break;
        }
        if let Some(body) = chapter_body(zip, &(*item).href, &mut image_budget) {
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

/// # Safety
/// `path` is a C string; `info` NULL or an EpubInfo; `error` NULL or a
/// GError location.
pub unsafe extern "C" fn epub_file_to_html(path: *const c_char, max_text: usize, info: *mut EpubInfo, error: *mut *mut c_void) -> *mut c_char {
    let zip = zip_reader_open(path, error);
    if zip.is_null() {
        return null_mut();
    }
    let mut opf_part: Option<Vec<u8>> = None;
    let parsed = zip_xml_parse(zip.cast(), c"META-INF/container.xml".as_ptr(), 1024 * 1024, 0, &CONTAINER_PARSER, (&mut opf_part as *mut Option<Vec<u8>>).cast(), error) != 0;
    let Some(opf_part) = opf_part.filter(|_| parsed) else {
        if !error.is_null() && (*error).is_null() {
            g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, tr("not an EPUB (no package document)").as_ptr());
        }
        zip_reader_free(zip);
        return null_mut();
    };
    let opf_part = cstring(&opf_part);
    let dir = glib::take(zip_xml_dirname(opf_part.as_ptr())).unwrap_or_default();
    let mut o = Opf {
        dir: cstring(&dir),
        items: glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(item_free)),
        spine: Vec::new(),
        toc_id: None,
        cover_id: None,
        meta: HashMap::new(),
        text: Vec::new(),
        current: None,
    };
    let mut html = null_mut();
    if zip_xml_parse(zip.cast(), opf_part.as_ptr(), MAX_PART, 0, &OPF_PARSER, (&mut o as *mut Opf).cast(), error) != 0 {
        html = strdup(&book_html(zip, &o, max_text));
        if let Some(info) = info.as_mut() {
            let dup = |key: &[u8]| o.meta.get(key).map_or(null_mut(), |v| strdup(v));
            info.title = dup(b"title");
            info.author = dup(b"creator");
            info.n_chapters = o.spine.len() as c_uint;
        }
    }
    glib::g_hash_table_destroy(o.items);
    zip_reader_free(zip);
    html
}

/// # Safety
/// `info` is an EpubInfo.
pub unsafe extern "C" fn epub_info_clear(info: *mut EpubInfo) {
    let info = &mut *info;
    glib::g_free(info.title.cast());
    info.title = null_mut();
    glib::g_free(info.author.cast());
    info.author = null_mut();
}
