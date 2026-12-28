//! Rich Text Format (.rtf) read into pages, as a Word document
//! (office/rtf_reader.rs): fonts, colours, paragraphs, lists, tables,
//! pictures, the header and the footer. rtf.rs makes the HTML of the mails.

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::formats::metafile;
use crate::gettext::tr;
use crate::glib;
use crate::office::doc_pages::doc_pages_or_text;
use crate::office::doc_writer::{DocBlock, DocBuilder, DocModel, DocPageSetup, DocPara, DocRun};
use crate::preview::preview_doc::{symbol_text, Align, OwnedDoc};
use std::collections::HashMap;

/// A line break inside a paragraph
const LINE_BREAK: &str = "\u{2028}";
const MAX_IMAGE: usize = 16 * 1024 * 1024;
const MAX_IMAGES_TOTAL: usize = 48 * 1024 * 1024;
const MAX_DEPTH: usize = 10_000;
/// Points of the text without \fs
const DEFAULT_SIZE: f64 = 12.0;
const SYMBOL_CHARSET: i64 = 2;
/// Twips between two ends of cells that are the same column
const SAME_COLUMN: i64 = 30;

/// Where the text of a group goes
#[derive(Clone, Copy, Debug, PartialEq)]
enum Dest {
    /// The body, the header or the footer
    Text,
    Skip,
    Fonts,
    Colors,
    Styles,
    Title,
    Author,
    Picture,
    /// The number or the bullet of a list item
    Label,
    /// What a field is: a link
    Field,
}

/// The format in force; a group restores it at its end
#[derive(Clone, Copy, PartialEq)]
struct State {
    dest: Dest,
    /// Which of Rtf.stories is written
    story: usize,
    font: i64,
    size: f64,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    caps: bool,
    hidden: bool,
    link: bool,
    vert: i32,
    color: usize,
    highlight: usize,
    para: DocPara,
    in_table: bool,
    /// Characters after \uN that stand for it
    fallback: i64,
}

impl State {
    /// \plain: the character format of a document that says nothing
    fn plain(&mut self, font: i64) {
        *self = State { dest: self.dest, story: self.story, link: self.link, ..State::new(font) }.with_para(self);
    }

    fn with_para(self, from: &State) -> State {
        State { para: from.para, in_table: from.in_table, fallback: from.fallback, ..self }
    }

    fn new(font: i64) -> State {
        State {
            dest: Dest::Text,
            story: 0,
            font,
            size: DEFAULT_SIZE,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            caps: false,
            hidden: false,
            link: false,
            vert: 0,
            color: 0,
            highlight: 0,
            para: DocPara::plain(),
            in_table: false,
            fallback: 1,
        }
    }
}

#[derive(Default)]
struct Font {
    name: Vec<u8>,
    charset: i64,
}

#[derive(Default)]
struct Picture {
    /// Its bytes, and the first half of the next one
    data: Vec<u8>,
    half: Option<u8>,
    known: bool,
    /// Twips, and a percentage
    width: i64,
    scale: i64,
}

/// A table being written in a story
#[derive(Default)]
struct Table {
    open: bool,
    row_open: bool,
    cell_open: bool,
    header: bool,
    /// Of each cell of the row: where it ends (twips), and whether it goes
    /// on the one before
    cells: Vec<(i64, bool)>,
    next_merged: bool,
    /// Where the cells of the rows written end
    ends: Vec<Vec<i64>>,
    /// The number of the next cell
    cell: usize,
}

struct Story {
    w: DocBuilder,
    table: Table,
    /// Table.ends of the tables before
    tables: Vec<Vec<Vec<i64>>>,
}

impl Story {
    fn new() -> Story {
        Story { w: DocBuilder::new(None, DEFAULT_SIZE), table: Table::default(), tables: Vec::new() }
    }

    fn end_table(&mut self) {
        if self.table.open {
            self.end_row();
            self.w.table_end();
            self.tables.push(std::mem::take(&mut self.table).ends);
        }
    }

    fn end_row(&mut self) {
        let t = &mut self.table;
        if t.row_open {
            self.w.row_end();
            let ends = t.cells.iter().enumerate().filter(|(i, _)| !t.cells.get(i + 1).is_some_and(|c| c.1));
            t.ends.push(ends.map(|(_, c)| c.0).collect());
        }
        (t.row_open, t.cell_open) = (false, false);
    }

    /// The document written, its cells as many columns wide as they cover of
    /// the other rows
    fn finish(&mut self) -> DocModel {
        self.end_table();
        let mut model = self.w.finish_model();
        let tables = model.blocks.iter_mut().filter_map(|b| match b {
            DocBlock::Table(t) => Some(t),
            _ => None,
        });
        for (table, ends) in tables.zip(&self.tables) {
            let mut columns: Vec<i64> = ends.iter().flatten().copied().collect();
            columns.sort_unstable();
            columns.dedup_by(|b, a| *b - *a < SAME_COLUMN);
            for (row, ends) in table.rows.iter_mut().zip(ends).filter(|(r, e)| r.cells.len() == e.len()) {
                let mut from = 0;
                for (cell, end) in row.cells.iter_mut().zip(ends) {
                    let to = columns.partition_point(|c| *c <= *end);
                    cell.span = (to.saturating_sub(from)).clamp(1, 32) as u32;
                    from = to.max(from);
                }
            }
        }
        model
    }
}

struct Rtf {
    stories: Vec<Story>,
    stack: Vec<State>,
    st: State,
    default_font: i64,
    /// The code page of \ansicpg
    codepage: i64,
    fonts: HashMap<i64, Font>,
    colors: Vec<Option<u32>>,
    styles: HashMap<i64, State>,
    /// The style being read
    style: i64,
    rgb: Option<u32>,
    /// Bytes of a code page not read as text yet
    bytes: Vec<u8>,
    /// Characters to skip after \uN
    skip: i64,
    surrogate: Option<u32>,
    title: Vec<u8>,
    author: Vec<u8>,
    field: Vec<u8>,
    label: Vec<u8>,
    label_run: DocRun,
    picture: Picture,
    images: usize,
    page: DocPageSetup,
    /// \sbknone: the next section goes on the same page
    same_page: bool,
    first_section: bool,
    max_text: usize,
    truncated: bool,
}

/// The code page of a font's \fcharset
fn charset_codepage(charset: i64) -> Option<i64> {
    Some(match charset {
        0 => 1252,
        77 => 10000,
        128 => 932,
        129 => 949,
        130 => 1361,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        _ => return None,
    })
}

fn decode(bytes: &[u8], codepage: i64) -> Vec<u8> {
    let name = match codepage {
        65001 => "UTF-8".to_owned(),
        10000 => "MACINTOSH".to_owned(),
        n => format!("CP{n}"),
    };
    let text = glib::convert(bytes, "UTF-8", &name).or_else(|| glib::convert(bytes, "UTF-8", "WINDOWS-1252"));
    text.or_else(|| glib::convert(bytes, "UTF-8", "ISO-8859-1")).unwrap_or_default()
}

impl Rtf {
    fn story(&mut self) -> &mut Story {
        let i = self.st.story;
        &mut self.stories[i]
    }

    fn run(&self) -> DocRun {
        let s = &self.st;
        let color = |i: usize| self.colors.get(i).copied().flatten();
        let plain = DocRun::plain();
        DocRun {
            font: self.fonts.get(&s.font).map(|f| f.name.clone()).filter(|n| !n.is_empty()),
            size: s.size,
            bold: s.bold,
            italic: s.italic,
            underline: s.underline,
            strike: s.strike,
            caps: s.caps,
            link: s.link,
            vert: s.vert,
            color: color(s.color).unwrap_or(plain.color),
            highlight: color(s.highlight).filter(|_| s.highlight > 0).unwrap_or(plain.highlight),
        }
    }

    /// The bytes read since the last text, as text
    fn flush(&mut self) {
        if self.bytes.is_empty() {
            return;
        }
        let bytes = std::mem::take(&mut self.bytes);
        let font = self.fonts.get(&self.st.font).filter(|_| matches!(self.st.dest, Dest::Text | Dest::Label));
        if let Some(font) = font.filter(|f| f.charset == SYMBOL_CHARSET) {
            let name = font.name.clone();
            for b in bytes {
                let c = glib::unichar_to_utf8(if b < 0x20 { b as u32 } else { 0xF000 + b as u32 });
                let text = if b == b' ' { b" ".to_vec() } else { symbol_text(Some(&c), Some(&name)) };
                self.text(&text);
            }
            return;
        }
        let codepage = font.filter(|f| f.charset > 1).and_then(|f| charset_codepage(f.charset));
        let text = decode(&bytes, codepage.unwrap_or(self.codepage));
        self.text(&text);
    }

    /// Text (UTF-8) of the current destination
    fn text(&mut self, text: &[u8]) {
        if text.is_empty() {
            return;
        }
        match self.st.dest {
            Dest::Skip | Dest::Picture | Dest::Colors | Dest::Styles => {}
            Dest::Title => self.title.extend_from_slice(text),
            Dest::Author => self.author.extend_from_slice(text),
            Dest::Field => self.field.extend_from_slice(text),
            Dest::Label => {
                self.label.extend_from_slice(text);
                self.label_run = self.run();
            }
            Dest::Fonts => {
                let font = self.fonts.entry(self.st.font).or_default();
                font.name.extend(text.iter().filter(|c| **c != b';'));
            }
            Dest::Text if self.st.hidden || self.truncated => {}
            Dest::Text => {
                self.open_cell();
                let run = self.run();
                self.story().w.text(text, &run);
                self.truncated = self.stories.iter().map(|s| s.w.length()).sum::<usize>() > self.max_text;
            }
        }
    }

    /// Before something of the text: the table around it opened, or the one
    /// before it closed
    fn open_cell(&mut self) {
        let in_table = self.st.in_table;
        if !in_table {
            return self.story().end_table();
        }
        let Story { w, table: t, .. } = self.story();
        if !t.open {
            w.table_start();
            t.open = true;
        }
        if !t.row_open {
            w.row_start(t.header);
            t.row_open = true;
            t.cell = 0;
        }
        if !t.cell_open {
            w.cell_start(1);
            t.cell_open = true;
        }
    }

    fn end_paragraph(&mut self) {
        if self.st.dest != Dest::Text || self.truncated {
            return;
        }
        self.open_cell();
        let label = std::mem::take(&mut self.label);
        let label = glib::strip(&label).to_vec();
        let run = std::mem::replace(&mut self.label_run, DocRun::plain());
        let para = self.st.para;
        self.story().w.end_paragraph(Some(&para), Some(&label), Some(&run));
    }

    fn end_cell(&mut self) {
        if self.st.dest != Dest::Text || self.truncated {
            return;
        }
        let t = &mut self.story().table;
        if t.row_open && !t.cell_open && t.cells.get(t.cell).is_some_and(|c| c.1) {
            t.cell += 1; // a part of the cell before
            return;
        }
        // (a cell is of a table, whatever the paragraph says)
        let kept = std::mem::replace(&mut self.st.in_table, true);
        self.end_paragraph();
        self.st.in_table = kept;
        let Story { w, table: t, .. } = self.story();
        w.cell_end();
        t.cell_open = false;
        t.cell += 1;
    }

    fn end_row(&mut self) {
        if self.st.dest == Dest::Text {
            self.story().end_row();
        }
    }

    fn end_picture(&mut self) {
        let p = std::mem::take(&mut self.picture);
        if !p.known || p.data.is_empty() || self.truncated || self.st.hidden {
            return;
        }
        self.images += p.data.len();
        if p.data.len() > MAX_IMAGE || self.images > MAX_IMAGES_TOTAL {
            return;
        }
        let Some(data) = metafile::decodable(b"", p.data) else { return };
        let width = p.width.clamp(0, 1 << 20) as f64 / 20.0 * p.scale.clamp(1, 1000) as f64 / 100.0;
        self.open_cell();
        let data = ::glib::Bytes::from_owned(data);
        self.story().w.image(Some(&data), width, Some(b"picture"));
    }

    fn open_group(&mut self) {
        self.flush();
        self.stack.push(self.st);
        if self.st.dest == Dest::Styles {
            self.st = State { dest: Dest::Styles, ..State::new(self.default_font) };
            self.style = 0;
        }
    }

    fn close_group(&mut self) {
        self.flush();
        self.skip = 0;
        let Some(before) = self.stack.pop() else { return };
        let ended = std::mem::replace(&mut self.st, before);
        if ended.dest == Dest::Styles && self.st.dest == Dest::Styles {
            self.styles.insert(self.style, ended);
        }
        if ended.dest == self.st.dest && ended.story == self.st.story {
            return;
        }
        match ended.dest {
            Dest::Picture => self.end_picture(),
            // The result of the field comes in the same group
            Dest::Field => {
                let field = std::mem::take(&mut self.field);
                self.st.link = glib::strip(&field).to_ascii_uppercase().starts_with(b"HYPERLINK");
            }
            Dest::Text if ended.story != self.st.story => self.stories[ended.story].end_table(),
            _ => {}
        }
    }

    fn unicode(&mut self, param: i64) {
        self.flush();
        let c = (if param < 0 { param + 65536 } else { param }).clamp(0, 0x10ffff) as u32;
        self.skip = self.st.fallback;
        let high = self.surrogate.take();
        let c = match c {
            0xD800..=0xDBFF => {
                self.surrogate = Some(c);
                return;
            }
            0xDC00..=0xDFFF => match high {
                Some(h) => 0x10000 + ((h - 0xD800) << 10) + (c - 0xDC00),
                None => return,
            },
            // A character of a symbol font
            0xF000..=0xF0FF => {
                let name = self.fonts.get(&self.st.font).map(|f| f.name.clone());
                let text = symbol_text(Some(&glib::unichar_to_utf8(c)), name.as_deref());
                return self.text(&text);
            }
            c => c,
        };
        if c > 0 {
            self.text(&glib::unichar_to_utf8(c));
        }
    }

    /// A group goes to a destination, unless it is in one that is skipped
    fn go_to(&mut self, dest: Dest) {
        if matches!(self.st.dest, Dest::Text | Dest::Label) {
            self.st.dest = dest;
        }
    }

    fn go_to_story(&mut self, story: usize) {
        if self.st.dest == Dest::Text && self.st.story == 0 {
            let font = self.default_font;
            self.st = State { story, ..State::new(font) };
            // Of several sections, the first header
            if self.stories[story].w.length() > 0 {
                self.st.dest = Dest::Skip;
            }
        }
    }

    /// The words of the font and colour tables and of the pictures; false
    /// for any other
    fn table_word(&mut self, word: &[u8], param: i64) -> bool {
        let of_color = |c: &mut Option<u32>, shift: u32| {
            *c = Some((c.unwrap_or(0) & !(0xff << shift)) | ((param.clamp(0, 255) as u32) << shift));
        };
        match (self.st.dest, word) {
            (Dest::Colors, b"red") => of_color(&mut self.rgb, 16),
            (Dest::Colors, b"green") => of_color(&mut self.rgb, 8),
            (Dest::Colors, b"blue") => of_color(&mut self.rgb, 0),
            (Dest::Fonts, b"f") => {
                self.st.font = param;
                self.fonts.insert(param, Font { name: Vec::new(), charset: 0 });
            }
            (Dest::Fonts, b"fcharset") => {
                let font = self.st.font;
                self.fonts.entry(font).or_default().charset = param;
            }
            (Dest::Picture, b"pngblip" | b"jpegblip" | b"emfblip" | b"wmetafile") => self.picture.known = true,
            (Dest::Picture, b"picwgoal") => self.picture.width = param,
            (Dest::Picture, b"picscalex") => self.picture.scale = param,
            (Dest::Colors | Dest::Picture, _) => {}
            _ => return false,
        }
        true
    }

    fn control_word(&mut self, word: &[u8], param: Option<i64>) {
        if word != b"u" {
            self.surrogate = None;
        }
        if word == b"u" {
            return self.unicode(param.unwrap_or(0));
        }
        self.flush();
        if self.st.dest == Dest::Skip || self.table_word(word, param.unwrap_or(0)) {
            return;
        }
        let on = param != Some(0);
        let n = param.unwrap_or(0);
        let twips = n.clamp(-32_000, 32_000) as f64 / 20.0;
        let page_twips = n.clamp(0, 100_000) as f64 / 20.0;
        match word {
            // Characters
            b"tab" => self.text(b"\t"),
            b"line" | b"lbr" => self.text(LINE_BREAK.as_bytes()),
            b"emdash" => self.text("—".as_bytes()),
            b"endash" => self.text("–".as_bytes()),
            b"emspace" => self.text("\u{2003}".as_bytes()),
            b"enspace" => self.text("\u{2002}".as_bytes()),
            b"bullet" => self.text("•".as_bytes()),
            b"lquote" => self.text("‘".as_bytes()),
            b"rquote" => self.text("’".as_bytes()),
            b"ldblquote" => self.text("“".as_bytes()),
            b"rdblquote" => self.text("”".as_bytes()),
            b"nestcell" => self.text(b"\t"),
            // Their format
            b"plain" => {
                let font = self.default_font;
                self.st.plain(font);
            }
            b"f" => self.st.font = n,
            b"fs" => self.st.size = if n > 0 { n.min(800) as f64 / 2.0 } else { DEFAULT_SIZE },
            b"b" => self.st.bold = on,
            b"i" => self.st.italic = on,
            b"ulnone" => self.st.underline = false,
            b"ul" | b"uld" | b"uldb" | b"ulw" | b"uldash" | b"ulth" | b"ulwave" => self.st.underline = on,
            b"strike" | b"striked" => self.st.strike = on,
            b"caps" | b"scaps" => self.st.caps = on,
            b"v" | b"deleted" => self.st.hidden = on,
            b"super" => self.st.vert = on as i32,
            b"sub" => self.st.vert = -(on as i32),
            b"up" => self.st.vert = (param.unwrap_or(6) > 0) as i32,
            b"dn" => self.st.vert = -((param.unwrap_or(6) > 0) as i32),
            b"nosupersub" => self.st.vert = 0,
            b"cf" => self.st.color = usize::try_from(n).unwrap_or(0),
            b"highlight" | b"cb" | b"chcbpat" => self.st.highlight = usize::try_from(n).unwrap_or(0),
            b"uc" => self.st.fallback = n.clamp(0, 16),
            // Paragraphs
            b"s" if self.st.dest == Dest::Styles => self.style = n,
            // (written before the format of the style by LibreOffice, which
            // tells the differences only, after it by Word, which tells all)
            b"sbasedon" if self.st == (State { dest: Dest::Styles, ..State::new(self.default_font) }) => {
                if let Some(base) = self.styles.get(&n) {
                    self.st = *base;
                }
            }
            b"s" => {
                if let Some(style) = self.styles.get(&n) {
                    let st = &self.st;
                    let (hidden, link) = (st.hidden, st.link);
                    let kept = State { dest: st.dest, story: st.story, hidden, link, ..*style };
                    self.st = State { in_table: st.in_table, fallback: st.fallback, ..kept };
                }
            }
            b"pagebb" if on && self.st.dest == Dest::Text && self.st.story == 0 && !self.st.in_table => {
                self.open_cell();
                self.story().w.page_break();
            }
            b"par" | b"nestrow" => self.end_paragraph(),
            b"pard" => (self.st.para, self.st.in_table) = (DocPara::plain(), false),
            b"ql" => self.st.para.align = Align::Left,
            b"qc" => self.st.para.align = Align::Center,
            b"qr" => self.st.para.align = Align::Right,
            b"qj" => self.st.para.align = Align::Justify,
            b"li" | b"lin" => self.st.para.left = twips,
            b"ri" | b"rin" => self.st.para.right = twips,
            b"fi" => self.st.para.first = twips,
            b"sb" => self.st.para.before = twips.max(0.0),
            b"sa" => self.st.para.after = twips.max(0.0),
            b"outlinelevel" => self.st.para.outline = if (0..9).contains(&n) { n as i32 + 1 } else { 0 },
            b"page" | b"sect" if self.st.dest == Dest::Text && self.st.story == 0 && !self.truncated => {
                self.first_section &= word == b"page";
                if word == b"page" || !self.same_page {
                    self.story().w.page_break();
                }
            }
            b"sbknone" => self.same_page = true,
            b"sbkpage" | b"sbkodd" | b"sbkeven" | b"sectd" => self.same_page = false,
            // Tables
            b"intbl" => self.st.in_table = true,
            b"trowd" => {
                let t = &mut self.story().table;
                t.cells.clear();
                (t.header, t.next_merged) = (false, false);
            }
            b"trhdr" => self.story().table.header = true,
            b"clmrg" => self.story().table.next_merged = true,
            b"cellx" => {
                let t = &mut self.story().table;
                let merged = std::mem::take(&mut t.next_merged);
                if t.cells.len() < 1000 {
                    t.cells.push((n, merged));
                }
            }
            b"cell" => self.end_cell(),
            b"row" => self.end_row(),
            // The document
            b"ansicpg" => self.codepage = n,
            b"mac" => self.codepage = 10000,
            b"deff" => (self.default_font, self.st.font) = (n, n),
            b"paperw" => self.page.width = page_twips,
            b"paperh" => self.page.height = page_twips,
            b"margl" => self.page.left = page_twips,
            b"margr" => self.page.right = page_twips,
            b"margt" => self.page.top = twips.abs(),
            b"margb" => self.page.bottom = twips.abs(),
            b"pgwsxn" if self.first_section => self.page.width = page_twips,
            b"pghsxn" if self.first_section => self.page.height = page_twips,
            b"marglsxn" if self.first_section => self.page.left = page_twips,
            b"margrsxn" if self.first_section => self.page.right = page_twips,
            b"margtsxn" if self.first_section => self.page.top = twips.abs(),
            b"margbsxn" if self.first_section => self.page.bottom = twips.abs(),
            b"headery" => self.page.header = page_twips,
            b"footery" => self.page.footer = page_twips,
            // Groups
            b"fonttbl" => self.go_to(Dest::Fonts),
            b"colortbl" => self.go_to(Dest::Colors),
            b"title" => self.go_to(Dest::Title),
            b"author" => self.go_to(Dest::Author),
            b"fldinst" => self.go_to(Dest::Field),
            b"listtext" | b"pntext" => {
                self.go_to(Dest::Label);
                self.label.clear();
            }
            b"pict" => {
                self.go_to(Dest::Picture);
                self.picture = Picture { scale: 100, ..Default::default() };
            }
            b"header" | b"headerr" => self.go_to_story(1),
            b"footer" | b"footerr" => self.go_to_story(2),
            b"stylesheet" => self.go_to(Dest::Styles),
            b"headerl"
            | b"headerf"
            | b"footerl"
            | b"footerf"
            | b"footnote"
            | b"annotation"
            | b"listtable"
            | b"listoverridetable"
            | b"revtbl"
            | b"rsidtbl"
            | b"generator"
            | b"xmlnstbl"
            | b"themedata"
            | b"colorschememapping"
            | b"datastore"
            | b"latentstyles"
            | b"pgdsctbl"
            | b"operator"
            | b"company"
            | b"manager"
            | b"category"
            | b"subject"
            | b"keywords"
            | b"comment"
            | b"doccomm"
            | b"creatim"
            | b"revtim"
            | b"printim"
            | b"buptim"
            | b"hlinkbase"
            | b"nonshppict"
            | b"objdata"
            | b"nonesttables"
            | b"falt"
            | b"panose"
            | b"fontemb"
            | b"filetbl"
            | b"xe"
            | b"tc"
            | b"bkmkstart"
            | b"bkmkend"
            | b"template"
            | b"private"
            | b"ftnsep"
            | b"ftnsepc"
            | b"aftnsep"
            | b"aftnsepc"
            | b"shp"
            | b"do" => self.st.dest = Dest::Skip,
            _ => {}
        }
    }

    /// A byte of text
    fn byte(&mut self, b: u8, escaped: bool) {
        if self.st.dest == Dest::Picture {
            let Some(digit) = (b as char).to_digit(16).filter(|_| !escaped) else { return };
            match self.picture.half.take() {
                Some(high) => self.picture.data.push((high << 4) | digit as u8),
                None => self.picture.half = Some(digit as u8),
            }
            return;
        }
        if self.st.dest == Dest::Colors {
            if b == b';' {
                self.colors.push(self.rgb.take());
            }
            return;
        }
        if self.skip > 0 {
            self.skip -= 1;
            return;
        }
        if self.st.dest != Dest::Skip {
            self.bytes.push(b);
        }
    }

    fn read(&mut self, rtf: &[u8]) {
        let at = |i: usize| rtf.get(i).copied().unwrap_or(0);
        let mut i = 0;
        while i < rtf.len() && !self.truncated {
            let c = rtf[i];
            i += 1;
            match c {
                b'{' => {
                    if self.stack.len() >= MAX_DEPTH {
                        return;
                    }
                    self.open_group();
                    // {\*\destination}: skipped unless known
                    if at(i) == b'\\' && at(i + 1) == b'*' {
                        i += 2;
                        while at(i).is_ascii_whitespace() {
                            i += 1;
                        }
                        let word = rtf.get(i + 1..).unwrap_or_default();
                        if ![&b"shppict"[..], b"fldinst"].iter().any(|w| word.starts_with(w)) {
                            self.st.dest = Dest::Skip;
                        }
                    }
                }
                b'}' => {
                    self.close_group();
                    if self.stack.is_empty() {
                        return; // what follows is not of the document
                    }
                }
                b'\r' | b'\n' | 0 => {}
                b'\\' => i = self.control(rtf, i),
                c => self.byte(c, false),
            }
        }
    }

    /// The control at i, after its backslash; where it ends
    fn control(&mut self, rtf: &[u8], i: usize) -> usize {
        let at = |i: usize| rtf.get(i).copied().unwrap_or(0);
        let c = at(i);
        if !c.is_ascii_alphabetic() {
            if c == b'\'' {
                let hex = |b: u8| (b as char).to_digit(16);
                if let (Some(high), Some(low)) = (hex(at(i + 1)), hex(at(i + 2))) {
                    self.byte((high * 16 + low) as u8, true);
                    return i + 3;
                }
                return i + 1;
            }
            if matches!(c, b'\\' | b'{' | b'}') {
                self.byte(c, true);
                return i + 1;
            }
            self.flush();
            match c {
                b'~' => self.text("\u{a0}".as_bytes()),
                b'_' => self.text("\u{2011}".as_bytes()),
                b'\n' | b'\r' => self.end_paragraph(),
                _ => {}
            }
            return i + 1;
        }
        let word_end = i + rtf[i..].iter().take(32).take_while(|c| c.is_ascii_alphabetic()).count();
        let mut j = word_end + (at(word_end) == b'-') as usize;
        let digits = rtf[j.min(rtf.len())..].iter().take_while(|c| c.is_ascii_digit()).count();
        let param = (digits > 0).then(|| {
            let value = rtf[j..j + digits].iter().fold(0i64, |v, c| (v * 10 + (c - b'0') as i64).min(1 << 40));
            if j > word_end {
                -value
            } else {
                value
            }
        });
        j = if digits > 0 { j + digits } else { word_end };
        if at(j) == b' ' {
            j += 1;
        }
        let word = &rtf[i..word_end];
        if word == b"bin" {
            // Bytes as they are
            let end = j.saturating_add(param.unwrap_or(0).max(0) as usize).min(rtf.len());
            if self.st.dest == Dest::Picture {
                self.picture.data.extend_from_slice(&rtf[j.min(end)..end]);
            }
            return end;
        }
        self.control_word(word, param);
        j
    }
}

/// The preview of an RTF document: its pages, or its text (pages false);
/// size_text, the file's size, goes in the subtitle
pub fn rtf_to_preview(
    rtf: &[u8],
    name: &[u8],
    size_text: Option<&[u8]>,
    max_text: usize,
    pages: bool,
    zoom: f64,
) -> Result<OwnedDoc, ParseError> {
    if !rtf.starts_with(b"{\\rtf") {
        return Err(tr("not an RTF document").into());
    }
    let mut r = Rtf {
        stories: vec![Story::new(), Story::new(), Story::new()],
        stack: Vec::new(),
        st: State::new(0),
        default_font: 0,
        codepage: 1252,
        fonts: HashMap::new(),
        colors: Vec::new(),
        styles: HashMap::new(),
        style: 0,
        rgb: None,
        bytes: Vec::new(),
        skip: 0,
        surrogate: None,
        title: Vec::new(),
        author: Vec::new(),
        field: Vec::new(),
        label: Vec::new(),
        label_run: DocRun::plain(),
        picture: Picture::default(),
        images: 0,
        // What the format says of a document that does not: US Letter
        page: DocPageSetup {
            width: 612.0,
            height: 792.0,
            left: 90.0,
            right: 90.0,
            top: 72.0,
            bottom: 72.0,
            header: 36.0,
            footer: 36.0,
        },
        same_page: false,
        first_section: true,
        max_text,
        truncated: false,
    };
    r.read(rtf);
    r.flush();
    let mut models: Vec<Option<DocModel>> =
        r.stories.iter_mut().map(|s| (s.w.length() > 0).then(|| s.finish())).collect();
    let (footer, header) = (models.pop().flatten(), models.pop().flatten());
    let body = models.pop().flatten().unwrap_or_else(|| r.stories[0].finish());

    let mut subtitle = tr("Rich Text document").into_bytes();
    let author = glib::strip(glib::until_nul(&r.author));
    for part in [author, size_text.unwrap_or_default()].into_iter().filter(|p| !p.is_empty()) {
        subtitle.extend_from_slice(" · ".as_bytes());
        subtitle.extend_from_slice(part);
    }
    let title = Some(glib::strip(glib::until_nul(&r.title))).filter(|t| !t.is_empty()).unwrap_or(name);
    let note = r.truncated.then(|| tr("Document truncated: only the beginning is shown."));
    Ok(doc_pages_or_text(
        pages,
        title,
        Some(&subtitle),
        &r.page,
        header.as_ref(),
        &body,
        footer.as_ref(),
        note.as_ref().map(|n| n.as_bytes()),
        zoom,
    ))
}
