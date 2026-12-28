//! Output of the rich text parsers (markup/md_out.rs): the text, its tag
//! ranges, links, objects and source lines, shown by md_show

#![forbid(unsafe_code)]

use crate::glib;
use std::collections::HashMap;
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
    pub offset: i32,
    /// Glyph: its icon name; code: the fence info; math: Some for a
    /// display formula
    pub name: Option<Vec<u8>>,
    /// Code, or the TeX of a formula
    pub text: Option<Vec<u8>>,
    pub image: Option<gtk4::glib::Object>,
    /// Table: the cells of its rows, the alignment of its columns
    pub rows: Vec<Vec<Vec<u8>>>,
    pub aligns: Vec<Vec<u8>>,
    pub cols: u32,
}

/// The text from start to end (character offsets) has tag
pub struct MdSpan {
    pub start: i32,
    pub end: i32,
    /// Interned: one address per name
    pub tag: &'static str,
}

/// The text from start to end is a link to url
pub struct MdLinkSpan {
    pub start: i32,
    pub end: i32,
    pub url: Vec<u8>,
}

/// Source line shown from the character offset on
#[derive(Clone, Copy)]
pub struct MdSource {
    pub offset: i32,
    pub line: i32,
}

/// The text and what goes with it
#[derive(Default)]
pub struct MdOut {
    pub text: Vec<u8>,
    pub n_chars: i32,
    pub n_lines: i32,
    pub spans: Vec<MdSpan>,
    pub links: Vec<MdLinkSpan>,
    pub objects: Vec<MdObject>,
    pub sources: Vec<MdSource>,
    /// The time taken to draw its diagrams
    pub drawing: std::time::Duration,
}

/// The tag name (up to a NUL byte), one address per name, as
/// g_intern_string() gives
fn intern(tag: &[u8]) -> &'static str {
    static TAGS: Mutex<Option<HashMap<Vec<u8>, &'static str>>> = Mutex::new(None);
    let tag = glib::until_nul(tag);
    let mut tags = TAGS.lock().unwrap_or_else(|e| e.into_inner());
    let tags = tags.get_or_insert_with(HashMap::new);
    if let Some(t) = tags.get(tag) {
        return t;
    }
    let t: &'static str = Box::leak(glib::lossy(tag).into_boxed_str());
    tags.insert(tag.to_vec(), t);
    t
}

pub fn md_out_new() -> Box<MdOut> {
    Box::default()
}

impl MdOut {
    pub fn offset(&self) -> i32 {
        self.n_chars
    }

    pub fn line(&self) -> i32 {
        self.n_lines
    }

    /// Append text (all its bytes)
    pub fn append(&mut self, text: &[u8]) {
        self.text.extend_from_slice(text);
        self.n_chars += glib::utf8_strlen(text) as i32;
        self.n_lines += text.iter().filter(|&&c| c == b'\n').count() as i32;
    }

    /// Append text (up to a NUL byte) with tag (None: none)
    pub fn append_tagged(&mut self, text: &[u8], tag: Option<&[u8]>) {
        let start = self.n_chars;
        self.append(glib::until_nul(text));
        self.tag_from(start, tag);
    }

    /// Tag the text from start to here (nothing if empty, or no tag)
    pub fn tag_from(&mut self, start: i32, tag: Option<&[u8]>) {
        let Some(tag) = tag else { return };
        if start >= self.n_chars {
            return;
        }
        self.spans.push(MdSpan { start, end: self.n_chars, tag: intern(tag) });
    }

    /// A link to url (up to a NUL byte) on the text from start to here
    pub fn link_from(&mut self, start: i32, url: &[u8]) {
        if start >= self.n_chars {
            return;
        }
        self.links.push(MdLinkSpan { start, end: self.n_chars, url: glib::until_nul(url).to_vec() });
    }

    /// Adds an object here, then its character when it takes room in the text
    fn add_object(&mut self, object: MdObject, in_text: bool) {
        self.objects.push(object);
        if in_text {
            self.append(OBJECT_CHAR);
        }
    }
}

/// The bytes up to a NUL, as g_strdup() copies them
fn dup(s: Option<&[u8]>) -> Option<Vec<u8>> {
    s.map(|s| glib::until_nul(s).to_vec())
}

impl MdOut {
    pub fn add_image(&mut self, image: &gtk4::glib::Object) {
        let offset = self.n_chars;
        self.add_object(
            MdObject { kind: MdObjectKind::Image, offset, image: Some(image.clone()), ..Default::default() },
            true,
        );
    }

    /// The glyph (icon name) and a space, both with tag
    pub fn add_glyph(&mut self, glyph: Option<&[u8]>, tag: Option<&[u8]>) {
        let start = self.n_chars;
        self.add_object(
            MdObject { kind: MdObjectKind::Glyph, offset: start, name: dup(glyph), ..Default::default() },
            true,
        );
        self.append(b" ");
        self.tag_from(start, tag);
    }

    /// A table on a line of its own
    pub fn add_table(&mut self, rows: Vec<Vec<Vec<u8>>>, aligns: Vec<Vec<u8>>, cols: u32) {
        let offset = self.n_chars;
        self.add_object(MdObject { kind: MdObjectKind::Table, offset, rows, aligns, cols, ..Default::default() }, true);
        self.append(b"\n");
    }

    pub fn add_math(&mut self, tex: Option<&[u8]>, display: bool) {
        let name = display.then(|| b"display".to_vec());
        let offset = self.n_chars;
        self.add_object(
            MdObject { kind: MdObjectKind::Math, offset, text: dup(tex), name, ..Default::default() },
            true,
        );
    }

    /// A display formula on a line of its own
    pub fn add_display_math(&mut self, tex: Option<&[u8]>) {
        if self.text.last().is_some_and(|&c| c != b'\n') {
            self.append(b"\n");
        }
        let start = self.n_chars;
        self.add_math(tex, true);
        self.append(b"\n");
        self.tag_from(start, Some(b"md_math_display"));
    }

    /// Code from start, highlighted by its language (info)
    pub fn add_code(&mut self, start: i32, code: Option<&[u8]>, info: Option<&[u8]>) {
        self.add_object(
            MdObject {
                kind: MdObjectKind::Code,
                offset: start,
                name: dup(info),
                text: dup(code),
                ..Default::default()
            },
            false,
        );
    }

    /// Source line line is shown from here
    pub fn mark_source(&mut self, line: i32) {
        if let Some(last) = self.sources.last() {
            // Same offset: the lines since the last point printed nothing
            if line <= last.line || last.offset == self.n_chars {
                return;
            }
        }
        self.sources.push(MdSource { offset: self.n_chars, line });
    }
}

/// The last point whose key is at or before value (the first one if none)
fn last_at_or_before(sources: &[MdSource], key: impl Fn(&MdSource) -> i32, value: i32) -> Option<MdSource> {
    let after = sources.partition_point(|s| key(s) <= value);
    sources.get(after.saturating_sub(1)).copied()
}

/// The offset where source line line is shown, if any
pub fn md_source_offset(sources: &[MdSource], line: i32) -> Option<i32> {
    last_at_or_before(sources, |s| s.line, line).map(|s| s.offset)
}

/// The source line shown at offset, if any
pub fn md_source_line(sources: &[MdSource], offset: i32) -> Option<i32> {
    last_at_or_before(sources, |s| s.offset, offset).map(|s| s.line)
}
