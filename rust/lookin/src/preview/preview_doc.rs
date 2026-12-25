//! Styled preview documents built in worker threads (preview/preview_doc.rs):
//! text with styled spans, pictures, fold points and value paths, filled
//! through a DocWriter (preview_doc_writer.rs) and shown by
//! preview_doc_view.rs.

#![forbid(unsafe_code)]

use crate::glib;
use std::collections::BTreeMap;
use std::collections::HashSet;
use std::ffi::{c_int, c_uint};

/// How the text of a document is shown
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DocFormat {
    Text,
    Html,
    Markdown,
}

/// Largest image_zoom (memory: the textures of the zoomed slides)
pub const PREVIEW_DOC_IMAGE_ZOOM_MAX: f64 = 3.0;

/// PreviewFold.level: everything open unless the document is too long
pub const PREVIEW_FOLD_AUTO: c_int = 0;

/// How a span of a preview document looks
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PreviewStyle {
    #[default]
    /// No style (never stored as a span)
    Plain,
    /// The title of a card: larger, bold
    Title,
    /// Secondary text, the labels of fields
    Dim,
    /// The title of a section
    Section,
    Bold,
    Italic,
    Underline,
    Strike,
    /// The header row of a table
    Header,
    /// Every other row of a table: the background of whole lines
    RowAlt,
    /// The rules and separators of a table
    Grid,
    /// The keys of JSON, the names of fields
    Key,
    String,
    Number,
    Keyword,
    Comment,
    /// A line added by a diff (the background of whole lines)
    Added,
    /// A line removed by a diff
    Removed,
    /// The header of a hunk of a diff
    Hunk,
    /// The names of the files of a diff
    File,
    Error,
    Warning,
    Info,
    Success,
    Link,
    Heading1,
    Heading2,
    Heading3,
    /// A block of code: monospace, the background of whole lines
    Code,
    /// A monospace run in proportional text
    Mono,
    /// A paragraph indented by one level (its wrapped lines too)
    Indent,
    Indent2,
    Indent3,
    /// arg: a Pango font description
    Font,
    Superscript,
    Subscript,
    /// Monospace lines that never wrap
    Table,
    /// arg: the font family of a document
    Family,
    /// arg: the scale of the font ("1.500"), 1 for the size of the view
    Scale,
    /// arg: a text colour ("#rrggbb"), made readable on the view
    Color,
    /// arg: the background colour of a run ("#rrggbb")
    Highlight,
    /// arg: a paragraph layout (add_paragraph_span())
    Paragraph,
    /// A heading listed in the outline
    Outline1,
    Outline2,
    Outline3,
    Outline4,
    Outline5,
    Outline6,
}

impl PreviewStyle {
    pub const ALL: [PreviewStyle; 48] = [
        PreviewStyle::Plain,
        PreviewStyle::Title,
        PreviewStyle::Dim,
        PreviewStyle::Section,
        PreviewStyle::Bold,
        PreviewStyle::Italic,
        PreviewStyle::Underline,
        PreviewStyle::Strike,
        PreviewStyle::Header,
        PreviewStyle::RowAlt,
        PreviewStyle::Grid,
        PreviewStyle::Key,
        PreviewStyle::String,
        PreviewStyle::Number,
        PreviewStyle::Keyword,
        PreviewStyle::Comment,
        PreviewStyle::Added,
        PreviewStyle::Removed,
        PreviewStyle::Hunk,
        PreviewStyle::File,
        PreviewStyle::Error,
        PreviewStyle::Warning,
        PreviewStyle::Info,
        PreviewStyle::Success,
        PreviewStyle::Link,
        PreviewStyle::Heading1,
        PreviewStyle::Heading2,
        PreviewStyle::Heading3,
        PreviewStyle::Code,
        PreviewStyle::Mono,
        PreviewStyle::Indent,
        PreviewStyle::Indent2,
        PreviewStyle::Indent3,
        PreviewStyle::Font,
        PreviewStyle::Superscript,
        PreviewStyle::Subscript,
        PreviewStyle::Table,
        PreviewStyle::Family,
        PreviewStyle::Scale,
        PreviewStyle::Color,
        PreviewStyle::Highlight,
        PreviewStyle::Paragraph,
        PreviewStyle::Outline1,
        PreviewStyle::Outline2,
        PreviewStyle::Outline3,
        PreviewStyle::Outline4,
        PreviewStyle::Outline5,
        PreviewStyle::Outline6,
    ];

    /// The style of a heading of the outline (level: 1 to 6, clamped)
    pub fn outline(level: c_int) -> PreviewStyle {
        Self::ALL[PreviewStyle::Outline1 as usize + level.clamp(1, 6) as usize - 1]
    }
}

/// PREVIEW_DOC_LABEL_WIDTH
const LABEL_WIDTH: c_int = 14;
/// PREVIEW_DOC_IMAGE_CHAR
const IMAGE_CHAR: &[u8] = "\u{fffc}".as_bytes();
/// PREVIEW_FOLD_AUTO, PREVIEW_FOLD_OPEN
pub const FOLD_AUTO: c_int = 0;
pub const FOLD_OPEN: c_int = c_int::MAX;

/// PREVIEW_FOLD_MARK_OPEN, PREVIEW_FOLD_MARK_CLOSED
pub const FOLD_MARK_OPEN: &str = "\u{25be}";
pub const FOLD_MARK_CLOSED: &str = "\u{25b8}";

/// The alignment of a paragraph
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

impl Align {
    pub const ALL: [Align; 4] = [Align::Left, Align::Center, Align::Right, Align::Justify];

    /// The alignment written as i, None when there is none
    fn from_index(i: c_int) -> Option<Align> {
        usize::try_from(i).ok().and_then(|i| Self::ALL.get(i)).copied()
    }
}

/// A style on the characters start..end; arg: its argument (a font, a
/// colour, a paragraph layout) for the styles that take one
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewSpan {
    pub start: c_int,
    pub end: c_int,
    pub style: PreviewStyle,
    pub arg: Option<Vec<u8>>,
}

/// A picture in place of the character at offset: encoded (a PNG, a
/// JPEG...: width 0) or pixels (premultiplied ARGB32, stride bytes a row)
#[derive(Clone, Debug)]
pub struct PreviewImage {
    pub offset: c_int,
    pub data: gtk4::glib::Bytes,
    pub max_width: c_int,
    pub width: c_int,
    pub height: c_int,
    pub stride: c_int,
}

/// A block that folds: the characters start..end, its id
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewFoldPoint {
    pub start: c_int,
    pub end: c_int,
    pub id: Option<Vec<u8>>,
    pub folded: bool,
}

/// The path of the value from a character on ("$.servers[2].host")
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewPathPoint {
    pub start: c_int,
    pub path: Vec<u8>,
}

/// A paragraph layout (alignment, margins and spacing in pixels)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PreviewParagraph {
    pub align: Align,
    pub left: c_int,
    pub right: c_int,
    pub indent: c_int,
    pub above: c_int,
    pub below: c_int,
}

/// The blocks folded at a level, those toggled by hand (by id) the other
/// way
#[derive(Clone, Debug, Default)]
pub struct PreviewFold {
    pub level: c_int,
    toggled: HashSet<Vec<u8>>,
}

/// The header cell of a column of a table that sorts: the characters
/// start..end, its name
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewColumn {
    pub start: c_int,
    pub end: c_int,
    pub name: Vec<u8>,
    /// Its cell in the row that names the columns, below a header of letters
    pub label: Option<(c_int, c_int)>,
    /// The table it is in (a sheet), and its index there
    pub sheet: u32,
    pub column: u32,
}

impl PreviewColumn {
    /// Whether the character at offset is in its header or its name
    pub fn holds(&self, offset: c_int) -> bool {
        (self.start..self.end).contains(&offset) || self.label.is_some_and(|(a, b)| (a..b).contains(&offset))
    }
}

/// The column a table is sorted by (from 0)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TableSort {
    pub column: u32,
    pub descending: bool,
}

/// How the rows of the tables of a file are shown: the one shown (a sheet;
/// None: all of them, one below the other), the order of each one sorted (by
/// index, 0 when the file has one table), the text the rows hold ("": every
/// row)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableView {
    pub sheet: Option<u32>,
    pub sorts: BTreeMap<u32, TableSort>,
    pub filter: String,
}

/// A styled document
#[derive(Clone, Debug)]
pub struct PreviewDoc {
    /// DocFormat::Text, DocFormat::Html (text is its source), DocFormat::Markdown
    pub format: DocFormat,
    /// Valid UTF-8
    pub text: String,
    /// Characters in text (offsets of spans, images, folds, paths)
    pub n_chars: c_int,
    pub spans: Vec<PreviewSpan>,
    pub images: Vec<PreviewImage>,
    pub monospace: bool,
    pub wrap: bool,
    /// Width of the labels of its fields
    pub label_width: c_int,
    /// Shown from its end (logs)
    pub scroll_to_end: bool,
    /// Font files the viewer loads to show its samples
    pub font_files: Vec<Vec<u8>>,
    /// Pages it has (PgUp / PgDn), 0 for none
    pub pages: c_uint,
    /// A document of pages (slides), each its own picture
    pub paged: bool,
    /// Pages drawn of parts
    pub parts_drawn: c_uint,
    pub parts: c_uint,
    /// The zoom the pictures were drawn at
    pub image_zoom: f64,
    pub folds: Vec<PreviewFoldPoint>,
    pub paths: Vec<PreviewPathPoint>,
    /// The columns of its table, when it sorts and filters (TableView)
    pub columns: Vec<PreviewColumn>,
    /// The names of the tables of its file that it can show alone (sheets),
    /// and the one shown (None: all of them)
    pub sheets: Vec<Vec<u8>>,
    pub sheet: Option<u32>,
    /// How the choice of all of them is called ("All Sheets")
    pub all_sheets: Vec<u8>,
}

impl Default for PreviewDoc {
    fn default() -> Self {
        Self::new()
    }
}

impl PreviewDoc {
    pub fn new() -> Self {
        PreviewDoc {
            format: DocFormat::Text,
            text: String::new(),
            n_chars: 0,
            spans: Vec::new(),
            images: Vec::new(),
            monospace: false,
            wrap: true,
            label_width: LABEL_WIDTH,
            scroll_to_end: false,
            font_files: Vec::new(),
            pages: 0,
            paged: false,
            parts_drawn: 0,
            parts: 0,
            image_zoom: 1.0,
            folds: Vec::new(),
            paths: Vec::new(),
            columns: Vec::new(),
            sheets: Vec::new(),
            sheet: None,
            all_sheets: Vec::new(),
        }
    }

    /// A document of a format given by its source (DocFormat::Html...),
    /// up to a NUL byte
    pub fn new_source(format: DocFormat, source: &[u8]) -> Self {
        let mut doc = PreviewDoc::new();
        doc.format = format;
        doc.text = String::from_utf8_lossy(glib::until_nul(source)).into_owned();
        doc.n_chars = doc.text.chars().count() as c_int;
        doc
    }

    /// Its text
    pub fn text(&self) -> &[u8] {
        self.text.as_bytes()
    }

    /// Its spans
    pub fn spans(&self) -> &[PreviewSpan] {
        &self.spans
    }

    /// Its length in characters: where the next text starts
    pub fn offset(&self) -> c_int {
        self.n_chars
    }

    /// Appends bytes (made valid UTF-8; a NUL byte ends invalid ones)
    pub fn append(&mut self, text: &[u8]) {
        if text.is_empty() {
            return;
        }
        let valid = match std::str::from_utf8(text) {
            Ok(s) if !text.contains(&0) => std::borrow::Cow::Borrowed(s),
            _ => {
                let made = glib::make_valid(text);
                std::borrow::Cow::Owned(String::from_utf8_lossy(glib::until_nul(&made)).into_owned())
            }
        };
        self.text.push_str(&valid);
        self.n_chars = self.n_chars.wrapping_add(valid.chars().count() as c_int);
    }

    /// Appends bytes in a style
    pub fn append_styled(&mut self, style: PreviewStyle, text: &[u8]) {
        let start = self.n_chars;
        self.append(text);
        self.add_span(start, self.n_chars, style);
    }

    /// A style on the characters start..end (nothing for PreviewStyle::Plain)
    pub fn add_span(&mut self, start: c_int, end: c_int, style: PreviewStyle) {
        if style == PreviewStyle::Plain || end <= start {
            return;
        }
        self.spans.push(PreviewSpan { start, end, style, arg: None });
    }

    /// A style with an argument on start..end
    pub fn add_arg_span(&mut self, start: c_int, end: c_int, style: PreviewStyle, arg: &[u8]) {
        if end <= start || style == PreviewStyle::Plain {
            return;
        }
        self.spans.push(PreviewSpan { start, end, style, arg: Some(arg.to_vec()) });
    }

    /// A paragraph layout on start..end
    pub fn add_paragraph_span(&mut self, start: c_int, end: c_int, p: &PreviewParagraph) {
        let arg = format!("{} {} {} {} {} {}", p.align as i32, p.left, p.right, p.indent, p.above, p.below);
        self.add_arg_span(start, end, PreviewStyle::Paragraph, arg.as_bytes());
    }

    /// Appends another document: its text, spans, pictures, font files,
    /// fold points and paths
    pub fn append_doc(&mut self, other: &PreviewDoc) {
        let base = self.n_chars;
        self.text.push_str(&other.text);
        self.n_chars = self.n_chars.wrapping_add(other.n_chars);
        for s in &other.spans {
            self.spans.push(PreviewSpan {
                start: s.start.wrapping_add(base),
                end: s.end.wrapping_add(base),
                ..s.clone()
            });
        }
        for i in &other.images {
            self.images.push(PreviewImage { offset: i.offset.wrapping_add(base), ..i.clone() });
        }
        self.font_files.extend(other.font_files.iter().cloned());
        for f in &other.folds {
            self.folds.push(PreviewFoldPoint {
                start: base.wrapping_add(f.start),
                end: base.wrapping_add(f.end),
                ..f.clone()
            });
        }
        for p in &other.paths {
            self.paths.push(PreviewPathPoint { start: base.wrapping_add(p.start), path: p.path.clone() });
        }
    }

    /// A fold point on the characters start..end
    pub fn add_fold(&mut self, start: c_int, end: c_int, id: Option<&[u8]>, folded: bool) {
        self.folds.push(PreviewFoldPoint { start, end, id: id.map(<[u8]>::to_vec), folded });
    }

    /// Its fold points
    pub fn folds(&self) -> &[PreviewFoldPoint] {
        &self.folds
    }

    /// The innermost fold point around a character offset
    pub fn fold_at(&self, offset: c_int) -> Option<&PreviewFoldPoint> {
        let mut best: Option<&PreviewFoldPoint> = None;
        for point in &self.folds {
            if offset >= point.start && offset <= point.end && best.is_none_or(|b| point.start > b.start) {
                best = Some(point);
            }
        }
        best
    }

    /// The fold point of an id
    pub fn fold_find(&self, id: &[u8]) -> Option<&PreviewFoldPoint> {
        self.folds.iter().find(|p| p.id.as_deref() == Some(id))
    }

    /// The path of the value from a character offset on
    pub fn add_path(&mut self, start: c_int, path: &[u8]) {
        self.paths.push(PreviewPathPoint { start, path: path.to_vec() });
    }

    /// The path of the value at a character offset
    pub fn path_at(&self, offset: c_int) -> Option<&[u8]> {
        // Last point with start <= offset
        let n = self.paths.partition_point(|p| p.start <= offset);
        (n > 0).then(|| self.paths[n - 1].path.as_slice())
    }

    /// Whether it shows in a monospace font
    pub fn monospace(&self) -> bool {
        self.monospace
    }

    /// Its format (DocFormat::Text, DocFormat::Html...)
    pub fn format(&self) -> DocFormat {
        self.format
    }

    /// The memory it takes, about (the preview cache)
    pub fn size(&self) -> usize {
        std::mem::size_of::<PreviewDoc>()
            + self.text.len()
            + self.spans.len() * std::mem::size_of::<PreviewSpan>()
            + self.folds.len() * std::mem::size_of::<PreviewFoldPoint>()
            + self.paths.len() * std::mem::size_of::<PreviewPathPoint>()
            + self.columns.len() * std::mem::size_of::<PreviewColumn>()
            + self.images.iter().map(|i| i.data.len()).sum::<usize>()
    }

    /// A font file the viewer loads to show its samples
    pub fn add_font_file(&mut self, path: &[u8]) {
        self.font_files.push(path.to_vec());
    }

    /// An image (the bytes of a PNG, a JPEG...) shown at most max_width
    /// pixels wide
    pub fn add_image(&mut self, data: &gtk4::glib::Bytes, max_width: c_int) {
        self.images.push(PreviewImage {
            offset: self.n_chars,
            data: data.clone(),
            max_width,
            width: 0,
            height: 0,
            stride: 0,
        });
        self.append(IMAGE_CHAR);
    }

    /// Pixels (premultiplied ARGB32, stride bytes a row) shown at most
    /// max_width pixels wide; nothing when the bytes are too few
    pub fn add_pixels(
        &mut self,
        data: &gtk4::glib::Bytes,
        width: c_int,
        height: c_int,
        stride: c_int,
        max_width: c_int,
    ) {
        if width <= 0
            || height <= 0
            || stride < width.wrapping_mul(4)
            || data.len() < (stride as usize).wrapping_mul(height as usize)
        {
            return;
        }
        self.images.push(PreviewImage { offset: self.n_chars, data: data.clone(), max_width, width, height, stride });
        self.append(IMAGE_CHAR);
    }

    fn ends_with_newline(&self) -> bool {
        self.text.is_empty() || self.text.ends_with('\n')
    }

    /// A title line, its subtitle dimmed below when there is one
    pub fn title(&mut self, title: &[u8], subtitle: Option<&[u8]>) {
        if !self.ends_with_newline() {
            self.append(b"\n");
        }
        self.append_styled(PreviewStyle::Title, title);
        self.append(b"\n");
        if let Some(s) = subtitle.filter(|s| !s.is_empty()) {
            self.append_styled(PreviewStyle::Dim, s);
            self.append(b"\n");
        }
        self.append(b"\n");
    }

    /// A section heading, after a blank line
    pub fn section(&mut self, title: &[u8]) {
        if !self.ends_with_newline() {
            self.append(b"\n");
        }
        let t = self.text.as_bytes();
        let len = t.len();
        if len > 0 && !(len >= 2 && t[len - 2] == b'\n') {
            self.append(b"\n");
        }
        self.append_styled(PreviewStyle::Section, title);
        self.append(b"\n");
    }

    /// A "label  value" line, the value in a style (nothing for an empty
    /// value)
    pub fn field_styled(&mut self, label: &[u8], value: &[u8], value_style: PreviewStyle) {
        if value.is_empty() {
            return;
        }
        let mut padded = label.to_vec();
        let mut i = text_width(label);
        while i < self.label_width as c_uint {
            padded.push(b' ');
            i += 1;
        }
        padded.push(b' ');
        self.append_styled(PreviewStyle::Dim, &padded);
        // Continuation lines of a multi-line value line up with the first one
        for (i, line) in value.split(|&c| c == b'\n').enumerate() {
            if i > 0 {
                self.append(b"\n");
                let mut j = 0;
                while j <= self.label_width {
                    self.append(b" ");
                    j += 1;
                }
            }
            self.append_styled(value_style, line);
        }
        self.append(b"\n");
    }

    /// An indented line
    pub fn item(&mut self, text: &[u8]) {
        self.append(b"  ");
        self.append(text);
        self.append(b"\n");
    }

    /// A dimmed line
    pub fn note(&mut self, text: &[u8]) {
        if !self.ends_with_newline() {
            self.append(b"\n");
        }
        self.append_styled(PreviewStyle::Dim, text);
        self.append(b"\n");
    }
}

/// A paragraph layout written "align left right indent above below"
/// (add_paragraph_span()); None when malformed
pub fn paragraph_parse(arg: &[u8]) -> Option<PreviewParagraph> {
    // sscanf("%d %d %d %d %d %d"): each number after optional white space
    let mut v = [0 as c_int; 6];
    let mut rest = arg;
    for x in v.iter_mut() {
        let (n, used) = glib::strtol(rest);
        if used == 0 {
            return None;
        }
        *x = n as c_int;
        rest = &rest[used..];
    }
    let [align, left, right, indent, above, below] = v;
    Align::from_index(align).map(|align| PreviewParagraph { align, left, right, indent, above, below })
}

// ---------------------------------------------------------------------------
// Folding

impl PreviewFold {
    pub fn new(level: c_int) -> Self {
        PreviewFold { level, toggled: HashSet::new() }
    }

    /// Opens a folded block or folds an open one, by id
    pub fn toggle(&mut self, id: &[u8]) {
        if !self.toggled.remove(id) {
            self.toggled.insert(id.to_vec());
        }
    }

    /// Folds to level, the blocks toggled by hand forgotten
    pub fn set_level(&mut self, level: c_int) {
        self.level = level;
        self.toggled.clear();
    }

    /// The blocks toggled by hand
    pub fn toggled_count(&self) -> usize {
        self.toggled.len()
    }

    /// Whether the block of an id was toggled by hand
    pub fn is_toggled(&self, id: &[u8]) -> bool {
        self.toggled.contains(id)
    }

    /// A key of the state ("" when nothing is folded or toggled): the
    /// preview cache keeps one preview per state
    pub fn signature(&self) -> String {
        if self.level == FOLD_AUTO && self.toggled.is_empty() {
            return String::new();
        }
        let mut ids: Vec<&Vec<u8>> = self.toggled.iter().collect();
        ids.sort(); // strcmp()
        let mut sum = gtk4::glib::Checksum::new(gtk4::glib::ChecksumType::Sha1).expect("SHA-1");
        for id in ids {
            sum.update(id);
            sum.update(b"\n");
        }
        format!("{}:{}", self.level, sum.string().unwrap_or_default())
    }
}

impl TableView {
    /// The rows as the file has them: no order, no filter
    pub fn is_plain(&self) -> bool {
        self.sorts.is_empty() && self.filter.trim().is_empty()
    }

    /// The order of a table, None: the file's
    pub fn sort(&self, sheet: u32) -> Option<TableSort> {
        self.sorts.get(&sheet).copied()
    }

    pub fn set_sort(&mut self, sheet: u32, sort: Option<TableSort>) {
        match sort {
            Some(s) => self.sorts.insert(sheet, s),
            None => self.sorts.remove(&sheet),
        };
    }

    /// The order after a click on the header of a column of a table:
    /// ascending, descending, then the file's again
    pub fn cycle(&mut self, sheet: u32, column: u32) {
        let sort = match self.sort(sheet) {
            Some(s) if s.column == column && s.descending => None,
            Some(s) if s.column == column => Some(TableSort { column, descending: true }),
            _ => Some(TableSort { column, descending: false }),
        };
        self.set_sort(sheet, sort);
    }

    /// A key of the state ("" for all the tables as the file has them) for
    /// the preview cache
    pub fn signature(&self) -> String {
        if self.is_plain() && self.sheet.is_none() {
            return String::new();
        }
        let sheet = self.sheet.map_or_else(String::new, |s| s.to_string());
        let sorts: String = self
            .sorts
            .iter()
            .map(|(t, s)| format!("{t}:{}{},", s.column, if s.descending { "d" } else { "a" }))
            .collect::<Vec<_>>()
            .concat();
        format!("{sheet}/{sorts}/{}/{}", self.filter.trim().len(), self.filter.trim())
    }
}

/// Whether a block (id up to a NUL) of a depth is folded at a level, its
/// toggle in fold counted
pub fn fold_is_folded(fold: Option<&PreviewFold>, id: Option<&[u8]>, depth: c_int, level: c_int) -> bool {
    let mut folded = depth > 0 && level != FOLD_AUTO && depth >= level;
    if let (Some(fold), Some(id)) = (fold, id) {
        if fold.toggled.contains(glib::until_nul(id)) {
            folded = !folded;
        }
    }
    folded
}

/// "1,234,567"
fn count(n: u64) -> Vec<u8> {
    let digits = n.to_string().into_bytes();
    let len = digits.len();
    let mut out = Vec::with_capacity(len + len / 3);
    for (i, &d) in digits.iter().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(b',');
        }
        out.push(d);
    }
    out
}

/// A count with thousands separators ("12,345")
pub fn count_text(n: u64) -> Vec<u8> {
    count(n)
}

/// The character a list bullet shows: text in a symbol font (None: none)
/// mapped to its Unicode look, "•" for none
pub fn symbol_text(text: Option<&[u8]>, font: Option<&[u8]>) -> Vec<u8> {
    const BULLET: &[u8] = "•".as_bytes();
    let Some(text) = text.map(glib::until_nul).filter(|t| !t.is_empty()) else {
        return BULLET.to_vec();
    };
    let Some(first) = text.utf8_chunks().next().and_then(|c| c.valid().chars().next()) else {
        return BULLET.to_vec();
    };
    let mut c = first as u32;
    let font = font.map(glib::until_nul);
    let font_is =
        |name: &[u8]| font.is_some_and(|f| f.len() >= name.len() && f[..name.len()].eq_ignore_ascii_case(name));
    let mut symbol = font_is(b"Symbol") || font_is(b"Wingdings");
    if (0xF000..=0xF0FF).contains(&c) {
        c -= 0xF000;
        symbol = true;
    }
    if symbol {
        const SYMBOLS: [(u32, &str); 10] = [
            (0xB7, "•"),
            (0xA7, "▪"),
            (0x6E, "■"),
            (0x71, "❑"),
            (0x76, "❖"),
            (0xD8, "➢"),
            (0xFC, "✓"),
            (0xA8, "◆"),
            (0x6C, "●"),
            (0x77, "◆"),
        ];
        return SYMBOLS.iter().find(|s| s.0 == c).map_or(BULLET, |s| s.1.as_bytes()).to_vec();
    }
    if c == u32::from(b'o') && font_is(b"Courier") {
        return "◦".as_bytes().to_vec();
    }
    text.to_vec()
}

// ---------------------------------------------------------------------------
// Document colours

/// "#rrggbb" of 0xRRGGBB
pub fn color_format(rgb: u32) -> String {
    format!("#{:02x}{:02x}{:02x}", (rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF)
}

fn channel_linear(c: u32) -> f64 {
    let v = (c & 0xFF) as f64 / 255.0;
    if v <= 0.03928 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(rgb: u32) -> f64 {
    0.2126 * channel_linear(rgb >> 16) + 0.7152 * channel_linear(rgb >> 8) + 0.0722 * channel_linear(rgb)
}

/// The contrast ratio of two colours (WCAG), 1 to 21
pub fn color_contrast(a: u32, b: u32) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    // MAX() and MIN() of C: the second one on ties and NaN
    let hi = if la > lb { la } else { lb };
    let lo = if la < lb { la } else { lb };
    (hi + 0.05) / (lo + 0.05)
}

/// Mix of a and b: t = 0 gives a, t = 1 gives b
fn mix(a: u32, b: u32, t: f64) -> u32 {
    let mut out = 0u32;
    for shift in [16, 8, 0] {
        let ca = ((a >> shift) & 0xFF) as f64;
        let cb = ((b >> shift) & 0xFF) as f64;
        let x = ca + (cb - ca) * t + 0.5;
        // CLAMP(x, 0, 255)
        let x = if x > 255.0 {
            255.0
        } else if x < 0.0 {
            0.0
        } else {
            x
        };
        out |= (x as u32) << shift;
    }
    out
}

const READABLE_CONTRAST: f64 = 4.5;

/// A document colour readable on background: itself, or moved towards
/// white or black, or the text colour for a grey
pub fn color_readable(color: u32, background: u32, text: u32) -> u32 {
    if color_contrast(color, background) >= READABLE_CONTRAST {
        return color;
    }
    let (r, g, b) = ((color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF);
    let hi = r.max(g.max(b));
    let lo = r.min(g.min(b));
    if hi - lo < 40 {
        return text; // black on a dark theme, white on a light one
    }
    // Towards white on a dark background, towards black on a light one
    let target = if luminance(background) < 0.4 { 0xFFFFFF } else { 0x000000 };
    for step in 1..=10 {
        let c = mix(color, target, step as f64 / 10.0);
        if color_contrast(c, background) >= READABLE_CONTRAST {
            return c;
        }
    }
    text
}

/// A colour written "RRGGBB" or "#RRGGBB"
pub fn color_parse(text: &[u8]) -> Option<u32> {
    let t = glib::until_nul(text);
    let t = t.strip_prefix(b"#").unwrap_or(t);
    let mut v: u32 = 0;
    for i in 0..6 {
        let d = t.get(i).and_then(|&c| (c as char).to_digit(16))?;
        v = (v << 4) | d;
    }
    (t.len() == 6).then_some(v)
}

#[path = "preview_doc_table.rs"]
mod table;
pub use table::*;

#[path = "preview_doc_writer.rs"]
mod writer;
pub use writer::*;
