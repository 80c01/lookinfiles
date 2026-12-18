//! OpenDocument text documents (.odt) converted to simple HTML
//! (src/office/odf.h)

use crate::formats::zip_reader::{zip_reader_free, zip_reader_has, zip_reader_open, zip_reader_read, ZipReader};
use crate::formats::zip_xml::{zip_xml_attr, zip_xml_parse, zip_xml_resolve, zip_xml_stop};
use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, strdup, GMarkupParser};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

const MAX_PART: usize = 64 * 1024 * 1024;
const MAX_IMAGE: usize = 4 * 1024 * 1024;
// GIOErrorEnum
use gtk4::gio::ffi::G_IO_ERROR_INVALID_DATA as IO_ERROR_INVALID_DATA;

const STYLE_BOLD: u32 = 1 << 0;
const STYLE_ITALIC: u32 = 1 << 1;
const STYLE_UNDERLINE: u32 = 1 << 2;
const STYLE_STRIKE: u32 = 1 << 3;
/// The style sets the weight (normal overrides a parent)
const STYLE_BOLD_SET: u32 = 1 << 4;
const STYLE_ITALIC_SET: u32 = 1 << 5;

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_markup_escape_text(text: *const c_char, len: isize) -> *mut c_char;
    fn g_markup_parse_context_get_element(ctx: *mut c_void) -> *const c_char;
    fn g_base64_encode(data: *const u8, len: usize) -> *mut c_char;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
}

fn escape(text: &[u8]) -> Vec<u8> {
    // SAFETY: text holds text.len() bytes; GLib returns a new string
    unsafe { glib::take(g_markup_escape_text(text.as_ptr().cast(), text.len() as isize)) }.unwrap_or_default()
}

/// atoi() of glibc: (int)strtol(s, NULL, 10)
fn atoi(s: &[u8]) -> c_int {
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
    v as c_int
}

unsafe fn attr<'a>(names: *mut *const c_char, values: *mut *const c_char, name: &CStr) -> Option<&'a [u8]> {
    cstr(zip_xml_attr(names.cast(), values.cast(), name.as_ptr()))
}

// --- Styles ---

struct OdfStyle {
    flags: u32,
    parent: Option<Vec<u8>>,
    /// Outline level of a paragraph style, 0 if none
    heading: c_int,
}

#[derive(Default)]
struct StylesParse {
    styles: HashMap<Vec<u8>, OdfStyle>,
    /// List style names whose first level is numbered
    numbered: HashSet<Vec<u8>>,
    current: Option<Vec<u8>>,
    current_list: Option<Vec<u8>>,
}

unsafe extern "C" fn styles_start(_ctx: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let p = &mut *(data as *mut StylesParse);
    let name = cstr(name).unwrap_or_default();
    match name {
        b"style:style" => {
            let Some(sname) = attr(names, values, c"name") else { return };
            let mut heading = attr(names, values, c"default-outline-level").map_or(0, atoi);
            // Built-in names: "Title", "Subtitle", "Heading_20_1"
            if sname == b"Title" {
                heading = 1;
            } else if sname == b"Subtitle" {
                heading = 2;
            }
            let s = OdfStyle { flags: 0, parent: attr(names, values, c"parent-style-name").map(<[u8]>::to_vec), heading };
            p.styles.insert(sname.to_vec(), s);
            p.current = Some(sname.to_vec());
        }
        b"style:text-properties" => {
            let Some(cur) = p.current.as_ref().and_then(|c| p.styles.get_mut(c)) else { return };
            if let Some(weight) = attr(names, values, c"font-weight") {
                cur.flags |= STYLE_BOLD_SET;
                if weight == b"bold" || atoi(weight) >= 600 {
                    cur.flags |= STYLE_BOLD;
                }
            }
            if let Some(style) = attr(names, values, c"font-style") {
                cur.flags |= STYLE_ITALIC_SET;
                if style == b"italic" || style == b"oblique" {
                    cur.flags |= STYLE_ITALIC;
                }
            }
            if attr(names, values, c"text-underline-style").is_some_and(|u| u != b"none") {
                cur.flags |= STYLE_UNDERLINE;
            }
            if attr(names, values, c"text-line-through-style").is_some_and(|s| s != b"none") {
                cur.flags |= STYLE_STRIKE;
            }
        }
        b"text:list-style" => p.current_list = attr(names, values, c"name").map(<[u8]>::to_vec),
        b"text:list-level-style-number" => {
            if let Some(list) = &p.current_list {
                let level = attr(names, values, c"level");
                if level.map_or(true, |l| l == b"1") {
                    p.numbered.insert(list.clone());
                }
            }
        }
        _ => {}
    }
}

unsafe extern "C" fn styles_end(_ctx: *mut c_void, name: *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let p = &mut *(data as *mut StylesParse);
    match cstr(name).unwrap_or_default() {
        b"style:style" => p.current = None,
        b"text:list-style" => p.current_list = None,
        _ => {}
    }
}

static STYLES_PARSER: GMarkupParser = GMarkupParser { start_element: Some(styles_start), end_element: Some(styles_end), ..GMarkupParser::NONE };

/// Flags of a style with its parents' (a child's explicit setting wins)
fn resolve_flags(styles: &HashMap<Vec<u8>, OdfStyle>, name: Option<&[u8]>, mut heading: Option<&mut c_int>) -> u32 {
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
    zip: *mut ZipReader,
    styles: &'a StylesParse,
    out: Vec<u8>,
    max_text: usize,
    text_len: usize,
    truncated: bool,
    /// Depth inside skipped elements (notes, comments)
    skip: c_int,
    /// Closing tags of open elements, in order
    closers: Vec<Vec<u8>>,
    list_depth: c_int,
    /// "</ul>" / "</ol>" of open lists
    list_closers: Vec<&'static str>,
    in_header_rows: bool,
    /// Inside table cells: paragraphs without <p>
    cell_depth: c_int,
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
        for (bit, open, end) in [(STYLE_BOLD, "<b>", "</b>"), (STYLE_ITALIC, "<i>", "</i>"), (STYLE_UNDERLINE, "<u>", "</u>"), (STYLE_STRIKE, "<s>", "</s>")] {
            if flags & bit != 0 {
                self.out.extend_from_slice(open.as_bytes());
                close.splice(0..0, end.bytes());
            }
        }
        close
    }

    fn heading(&mut self, n: c_int) {
        let n = n.clamp(1, 6);
        self.out.extend(format!("<h{n}>").bytes());
        self.push(format!("</h{n}>\n").as_bytes());
    }

    unsafe fn append_image(&mut self, href: Option<&[u8]>) {
        let Some(href) = href else { return };
        if href.windows(3).any(|w| w == b"://") {
            return;
        }
        let part = glib::take(zip_xml_resolve(c"".as_ptr(), cstring(href).as_ptr())).unwrap_or_default();
        let bytes = zip_reader_read(self.zip, cstring(&part).as_ptr(), MAX_IMAGE, null_mut());
        if bytes.is_null() {
            return;
        }
        let mut len = 0;
        let data = g_bytes_get_data(bytes, &mut len) as *const u8;
        let b64 = glib::take(g_base64_encode(data, len)).unwrap_or_default();
        g_bytes_unref(bytes);
        self.out.extend(format!("<img src=\"data:{};base64,", image_mime(&part)).bytes());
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

unsafe extern "C" fn body_start(_ctx: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let b = &mut *(data as *mut BodyParse);
    if b.skip > 0 || b.truncated {
        b.skip += (b.skip > 0) as c_int;
        return;
    }
    let name = cstr(name).unwrap_or_default();
    if matches!(name, b"text:note" | b"office:annotation" | b"text:tracked-changes" | b"presentation:notes" | b"text:sequence-decls" | b"office:forms") {
        b.skip = 1;
        return;
    }
    let style = attr(names, values, c"style-name");
    match name {
        b"text:h" => b.heading(attr(names, values, c"outline-level").map_or(1, atoi)),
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
            let href = attr(names, values, c"href").unwrap_or_default();
            b.out.extend_from_slice(b"<a href=\"");
            b.out.extend(escape(href));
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
            b.append_image(attr(names, values, c"href"));
            b.push(b"");
        }
        b"text:s" => {
            let n = attr(names, values, c"c").map_or(1, |c| atoi(c).min(100));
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

unsafe extern "C" fn body_end(_ctx: *mut c_void, name: *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let b = &mut *(data as *mut BodyParse);
    if b.skip > 0 {
        b.skip -= 1;
        return;
    }
    if b.truncated {
        return;
    }
    match cstr(name).unwrap_or_default() {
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

unsafe extern "C" fn body_text(ctx: *mut c_void, text: *const c_char, len: usize, data: *mut c_void, error: *mut *mut c_void) {
    let b = &mut *(data as *mut BodyParse);
    if b.skip > 0 || b.truncated {
        return;
    }
    // Text between elements of the body is not content (formatting whitespace)
    if !cstr(g_markup_parse_context_get_element(ctx)).is_some_and(|e| e.starts_with(b"text:")) {
        return;
    }
    b.out.extend(escape(std::slice::from_raw_parts(text.cast(), len)));
    b.text_len += len;
    if b.text_len > b.max_text {
        b.truncated = true;
        // Close what is open so the HTML stays balanced
        while !b.closers.is_empty() {
            b.pop();
        }
        zip_xml_stop(error);
    }
}

static BODY_PARSER: GMarkupParser = GMarkupParser { start_element: Some(body_start), end_element: Some(body_end), text: Some(body_text), ..GMarkupParser::NONE };

// --- Metadata ---

#[derive(Default)]
struct MetaParse {
    title: Vec<u8>,
    creator: Vec<u8>,
    /// 1: title, 2: creator
    current: u8,
}

unsafe extern "C" fn meta_start(_ctx: *mut c_void, name: *const c_char, _names: *mut *const c_char, _values: *mut *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let m = &mut *(data as *mut MetaParse);
    let name = cstr(name).unwrap_or_default();
    if name == b"dc:title" {
        m.current = 1;
    } else if name == b"dc:creator" || (name == b"meta:initial-creator" && m.creator.is_empty()) {
        m.creator.clear();
        m.current = 2;
    }
}

unsafe extern "C" fn meta_end(_ctx: *mut c_void, _name: *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    (*(data as *mut MetaParse)).current = 0;
}

unsafe extern "C" fn meta_text(_ctx: *mut c_void, text: *const c_char, len: usize, data: *mut c_void, _error: *mut *mut c_void) {
    let m = &mut *(data as *mut MetaParse);
    let text = std::slice::from_raw_parts(text.cast(), len);
    match m.current {
        1 => m.title.extend_from_slice(text),
        2 => m.creator.extend_from_slice(text),
        _ => {}
    }
}

static META_PARSER: GMarkupParser = GMarkupParser { start_element: Some(meta_start), end_element: Some(meta_end), text: Some(meta_text), ..GMarkupParser::NONE };

/// # Safety
/// `path` is a C string; `error` NULL or a GError location.
pub unsafe extern "C" fn odf_file_to_html(path: *const c_char, max_text: usize, error: *mut *mut c_void) -> *mut c_char {
    let zip = zip_reader_open(path, error);
    if zip.is_null() {
        return null_mut();
    }
    if zip_reader_has(zip, c"content.xml".as_ptr()) == 0 {
        zip_reader_free(zip);
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, tr("not an OpenDocument file (no content.xml)").as_ptr());
        return null_mut();
    }
    let mut sp = StylesParse::default();
    let spp = (&mut sp as *mut StylesParse).cast();
    zip_xml_parse(zip.cast(), c"styles.xml".as_ptr(), MAX_PART, 1, &STYLES_PARSER, spp, null_mut());
    // Automatic styles of content.xml override the named ones
    zip_xml_parse(zip.cast(), c"content.xml".as_ptr(), MAX_PART, 0, &STYLES_PARSER, spp, null_mut());
    let mut b = BodyParse { zip, styles: &sp, out: Vec::new(), max_text, text_len: 0, truncated: false, skip: 0, closers: Vec::new(), list_depth: 0, list_closers: Vec::new(), in_header_rows: false, cell_depth: 0 };
    let mut html = null_mut();
    if zip_xml_parse(zip.cast(), c"content.xml".as_ptr(), MAX_PART, 0, &BODY_PARSER, (&mut b as *mut BodyParse).cast(), error) != 0 {
        let mut m = MetaParse::default();
        zip_xml_parse(zip.cast(), c"meta.xml".as_ptr(), 1024 * 1024, 1, &META_PARSER, (&mut m as *mut MetaParse).cast(), null_mut());
        let mut doc = b"<html><head>".to_vec();
        let title = glib::strip(glib::until_nul(&m.title));
        let creator = glib::strip(glib::until_nul(&m.creator));
        if !title.is_empty() {
            doc.extend_from_slice(b"<title>");
            doc.extend(escape(title));
            doc.extend_from_slice(b"</title>");
        }
        if !creator.is_empty() {
            doc.extend_from_slice(b"<meta name=\"author\" content=\"");
            doc.extend(escape(creator));
            doc.extend_from_slice(b"\">");
        }
        doc.extend_from_slice(b"</head><body>\n");
        doc.extend_from_slice(&b.out);
        if b.truncated {
            doc.extend_from_slice(b"<hr>\n<p><i>");
            doc.extend_from_slice(tr("Document truncated: only the beginning is shown.").to_bytes());
            doc.extend_from_slice(b"</i></p>\n");
        }
        doc.extend_from_slice(b"</body></html>\n");
        html = strdup(&doc);
    }
    zip_reader_free(zip);
    html
}
