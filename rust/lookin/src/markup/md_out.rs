//! Output of the rich text parsers (markup/md_out.rs): the text, its tag
//! ranges, links, objects and source lines, shown by md_show

#![forbid(unsafe_code)]

use crate::glib;
use std::collections::HashMap;
use std::ffi::{c_int, c_uint, CStr, CString};
use std::sync::Mutex;

/// Character standing for an object (MD_OUT_OBJECT_CHAR)
const OBJECT_CHAR: &[u8] = "\u{fffc}".as_bytes();

/// What stands in place of a character
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MdObjectKind {
    #[default]
    Image,
    Glyph,
    Table,
    Code,
    Math,
}

/// An object of the text (a picture, a glyph, a table, code, a formula)
#[derive(Default)]
pub struct MdObject {
    /// OBJECT_*
    pub kind: MdObjectKind,
    /// Its character offset in the text
    pub offset: c_int,
    /// Glyph: its icon name; code: the fence info; math: Some for a
    /// display formula
    pub name: Option<Vec<u8>>,
    /// Code, or the TeX of a formula
    pub text: Option<Vec<u8>>,
    pub image: Option<gtk4::glib::Object>,
    /// Table: the cells of its rows, the alignment of its columns
    pub rows: Vec<Vec<Vec<u8>>>,
    pub aligns: Vec<Vec<u8>>,
    pub cols: c_uint,
}

/// The text from start to end (character offsets) has tag
pub struct MdSpan {
    pub start: c_int,
    pub end: c_int,
    /// Interned: one address per name
    pub tag: &'static CStr,
}

/// The text from start to end is a link to url
pub struct MdLinkSpan {
    pub start: c_int,
    pub end: c_int,
    pub url: Vec<u8>,
}

/// Source line shown from the character offset on
#[derive(Clone, Copy)]
pub struct MdSource {
    pub offset: c_int,
    pub line: c_int,
}

/// The text and what goes with it
#[derive(Default)]
pub struct MdOut {
    pub text: Vec<u8>,
    pub n_chars: c_int,
    pub n_lines: c_int,
    pub spans: Vec<MdSpan>,
    pub links: Vec<MdLinkSpan>,
    pub objects: Vec<MdObject>,
    pub sources: Vec<MdSource>,
}

/// The tag name (up to a NUL byte), one address per name, as
/// g_intern_string() gives
fn intern(tag: &[u8]) -> &'static CStr {
    static TAGS: Mutex<Option<HashMap<Vec<u8>, &'static CStr>>> = Mutex::new(None);
    let tag = glib::until_nul(tag);
    let mut tags = TAGS.lock().unwrap_or_else(|e| e.into_inner());
    let tags = tags.get_or_insert_with(HashMap::new);
    if let Some(t) = tags.get(tag) {
        return t;
    }
    let t: &'static CStr = Box::leak(CString::new(tag).unwrap_or_default().into_boxed_c_str());
    tags.insert(tag.to_vec(), t);
    t
}

pub fn md_out_new() -> Box<MdOut> {
    Box::default()
}

pub fn md_out_offset(out: &MdOut) -> c_int {
    out.n_chars
}

pub fn md_out_line(out: &MdOut) -> c_int {
    out.n_lines
}

/// Append text (all its bytes)
pub fn md_out_append(out: &mut MdOut, text: &[u8]) {
    out.text.extend_from_slice(text);
    out.n_chars += glib::utf8_strlen(text) as c_int;
    out.n_lines += text.iter().filter(|&&c| c == b'\n').count() as c_int;
}

/// Append text (up to a NUL byte) with tag (None: none)
pub fn md_out_append_tagged(out: &mut MdOut, text: &[u8], tag: Option<&[u8]>) {
    let start = out.n_chars;
    md_out_append(out, glib::until_nul(text));
    md_out_tag_from(out, start, tag);
}

/// Tag the text from start to here (nothing if empty, or no tag)
pub fn md_out_tag_from(out: &mut MdOut, start: c_int, tag: Option<&[u8]>) {
    let Some(tag) = tag else { return };
    if start >= out.n_chars {
        return;
    }
    out.spans.push(MdSpan { start, end: out.n_chars, tag: intern(tag) });
}

/// A link to url (up to a NUL byte) on the text from start to here
pub fn md_out_link_from(out: &mut MdOut, start: c_int, url: &[u8]) {
    if start >= out.n_chars {
        return;
    }
    out.links.push(MdLinkSpan { start, end: out.n_chars, url: glib::until_nul(url).to_vec() });
}

/// Adds an object here, then its character when it takes room in the text
fn add_object(out: &mut MdOut, object: MdObject, in_text: bool) {
    out.objects.push(object);
    if in_text {
        md_out_append(out, OBJECT_CHAR);
    }
}

/// The bytes up to a NUL, as g_strdup() copies them
fn dup(s: Option<&[u8]>) -> Option<Vec<u8>> {
    s.map(|s| glib::until_nul(s).to_vec())
}

pub fn md_out_add_image(out: &mut MdOut, image: &gtk4::glib::Object) {
    let offset = out.n_chars;
    add_object(
        out,
        MdObject { kind: MdObjectKind::Image, offset, image: Some(image.clone()), ..Default::default() },
        true,
    );
}

/// The glyph (icon name) and a space, both with tag
pub fn md_out_add_glyph(out: &mut MdOut, glyph: Option<&[u8]>, tag: Option<&[u8]>) {
    let start = out.n_chars;
    add_object(
        out,
        MdObject { kind: MdObjectKind::Glyph, offset: start, name: dup(glyph), ..Default::default() },
        true,
    );
    md_out_append(out, b" ");
    md_out_tag_from(out, start, tag);
}

/// A table on a line of its own
pub fn md_out_add_table(out: &mut MdOut, rows: Vec<Vec<Vec<u8>>>, aligns: Vec<Vec<u8>>, cols: c_uint) {
    let offset = out.n_chars;
    add_object(out, MdObject { kind: MdObjectKind::Table, offset, rows, aligns, cols, ..Default::default() }, true);
    md_out_append(out, b"\n");
}

pub fn md_out_add_math(out: &mut MdOut, tex: Option<&[u8]>, display: bool) {
    let name = display.then(|| b"display".to_vec());
    let offset = out.n_chars;
    add_object(out, MdObject { kind: MdObjectKind::Math, offset, text: dup(tex), name, ..Default::default() }, true);
}

/// A display formula on a line of its own
pub fn md_out_add_display_math(out: &mut MdOut, tex: Option<&[u8]>) {
    if out.text.last().is_some_and(|&c| c != b'\n') {
        md_out_append(out, b"\n");
    }
    let start = out.n_chars;
    md_out_add_math(out, tex, true);
    md_out_append(out, b"\n");
    md_out_tag_from(out, start, Some(b"md_math_display"));
}

/// Code from start, highlighted by its language (info)
pub fn md_out_add_code(out: &mut MdOut, start: c_int, code: Option<&[u8]>, info: Option<&[u8]>) {
    add_object(
        out,
        MdObject { kind: MdObjectKind::Code, offset: start, name: dup(info), text: dup(code), ..Default::default() },
        false,
    );
}

/// Source line line is shown from here
pub fn md_out_mark_source(out: &mut MdOut, line: c_int) {
    if let Some(last) = out.sources.last() {
        // Same offset: the lines since the last point printed nothing
        if line <= last.line || last.offset == out.n_chars {
            return;
        }
    }
    out.sources.push(MdSource { offset: out.n_chars, line });
}

/// The last point whose key is at or before value (the first one if none)
fn last_at_or_before(sources: &[MdSource], key: impl Fn(&MdSource) -> c_int, value: c_int) -> Option<MdSource> {
    let after = sources.partition_point(|s| key(s) <= value);
    sources.get(after.saturating_sub(1)).copied()
}

/// The offset where source line line is shown, or -1
pub fn md_source_offset(sources: &[MdSource], line: c_int) -> c_int {
    last_at_or_before(sources, |s| s.line, line).map_or(-1, |s| s.offset)
}

/// The source line shown at offset, or -1
pub fn md_source_line(sources: &[MdSource], offset: c_int) -> c_int {
    last_at_or_before(sources, |s| s.offset, offset).map_or(-1, |s| s.line)
}
