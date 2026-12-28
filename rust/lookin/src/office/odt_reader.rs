//! OpenDocument text drawn page by page (office/odt_reader.rs): the
//! element tree and the styles of odp_styles written with
//! doc_writer.

#![forbid(unsafe_code)]

use crate::formats::metafile;
use crate::formats::zip_reader::ZipReader;
use crate::formats::zip_xml::xml_resolve;
use crate::gettext::tr;
use crate::glib;
use crate::office::doc_pages::doc_pages_preview;
use crate::office::doc_writer::{DocBuilder, DocModel, DocPageSetup, DocPara, DocRun};
use crate::office::odp_styles::{
    odp_color, odp_first_family, odp_length, odp_node_parse, odp_node_text, OdpCascade, OdpList, OdpNode, OdpStyles,
    LIST_LEVELS,
};
use crate::preview::preview_doc::Align;
use crate::preview::preview_doc::OwnedDoc;

const MAX_PART: usize = 64 * 1024 * 1024;
const MAX_IMAGE: usize = 16 * 1024 * 1024; // one picture
const MAX_IMAGES_TOTAL: usize = 48 * 1024 * 1024; // all the pictures
const MAX_STORY_TEXT: usize = 4096; // header, footer
const MAX_REPEAT: i32 = 64; // repeated cells
const DEFAULT_SIZE: f64 = 12.0;
const DEFAULT_LABEL_WIDTH: f64 = 18.0; // list labels without a width
const LINE_BREAK: &[u8] = "\u{2028}".as_bytes();
const COLOR_NONE: u32 = 0xFFFF_FFFF;
// PreviewAlign

/// A text document read
pub struct OdtDocument {
    pub body: DocModel,
    pub header: Option<DocModel>, // of the master page
    pub footer: Option<DocModel>,
    pub page: DocPageSetup,
    pub title: Option<Vec<u8>>, // meta.xml
    pub author: Option<Vec<u8>>,
    pub truncated: bool, // stopped after max_text characters
}

struct Ctx<'a, 't> {
    zip: &'a ZipReader,
    styles: &'a OdpStyles<'t>,
    w: DocBuilder,
    max_text: usize,
    truncated: bool,
    image_bytes: usize,
    default_size: f64,
    last_space: bool, // collapse white space: a space written last
}

#[derive(Clone, Copy)]
struct ListState<'a> {
    list: Option<&'a OdpList>,
    level: i32,     // 1-based, 0: not in a list
    labelled: bool, // first paragraph of a list item
    counters: [i32; LIST_LEVELS],
}

const NO_LIST: ListState = ListState { list: None, level: 0, labelled: false, counters: [0; LIST_LEVELS] };

// ---- Runs ----

impl Ctx<'_, '_> {
    /// Run properties from a cascade
    fn style_run(&self, c: &OdpCascade, link: bool) -> DocRun {
        let get = |key: &[u8]| c.get(key);
        let mut r = DocRun::plain();
        let (font, is_family) = c.get_either(b"style:font-name", b"fo:font-family");
        r.font = if is_family { odp_first_family(font) } else { self.styles.font(font).map(<[u8]>::to_vec) };
        r.size = c.font_size(self.default_size);
        r.bold = get(b"fo:font-weight").is_some_and(|w| w == b"bold" || glib::atoi(w) >= 600);
        r.italic = get(b"fo:font-style").is_some_and(|s| s == b"italic" || s == b"oblique");
        r.underline = get(b"style:text-underline-style").is_some_and(|u| u != b"none");
        r.strike = get(b"style:text-line-through-style").is_some_and(|s| s != b"none");
        r.caps = get(b"fo:text-transform") == Some(b"uppercase") || get(b"fo:font-variant") == Some(b"small-caps");
        if let Some(pos) = get(b"style:text-position") {
            let v = glib::ascii_strtod(pos).0;
            if pos.starts_with(b"super") || v > 0.0 {
                r.vert = 1;
            } else if pos.starts_with(b"sub") || v < 0.0 {
                r.vert = -1;
            }
        }
        let (color, automatic) = c.get_either(b"fo:color", b"style:use-window-font-color");
        if color.is_some() && !automatic {
            r.color = odp_color(color, COLOR_NONE);
        }
        let bg = get(b"fo:background-color");
        if bg.is_some_and(|b| b != b"transparent") {
            r.highlight = odp_color(bg, COLOR_NONE);
        }
        r.link = link;
        r
    }

    fn write_text(&mut self, c: &OdpCascade, text: &[u8], collapse: bool, link: bool) {
        if self.truncated {
            return;
        }
        let mut s = Vec::with_capacity(text.len());
        for &b in text {
            let space = b == b' ' || b == b'\t' || b == b'\n' || b == b'\r';
            if collapse && space {
                if !self.last_space {
                    s.push(b' ');
                }
                self.last_space = true;
            } else {
                s.push(b);
                self.last_space = false;
            }
        }
        if !s.is_empty() {
            let run = self.style_run(c, link);
            self.w.text(&s, &run);
            if self.w.length() >= self.max_text {
                self.truncated = true;
            }
        }
    }
}

fn find(s: &[u8], needle: &[u8]) -> Option<usize> {
    s.windows(needle.len()).position(|w| w == needle)
}

impl Ctx<'_, '_> {
    fn write_picture(&mut self, frame: &OdpNode) {
        let Some(href) = frame.child(b"draw:image").and_then(|i| i.attr(b"xlink:href")) else {
            return;
        };
        let width = odp_length(frame.attr(b"svg:width"), 0.0);
        let mut image = None;
        if find(href, b"://").is_none() {
            let part = xml_resolve(b"", href);
            let size = self.zip.size(&part).map_or(-1, |s| s as i64);
            if size > 0 && self.image_bytes + size as usize <= MAX_IMAGES_TOTAL {
                image = self.zip.read(&part, MAX_IMAGE).ok().and_then(|d| metafile::decodable(&part, d));
                self.image_bytes += image.as_ref().map_or(0, Vec::len);
            }
        }
        let name = &href[href.iter().rposition(|&c| c == b'/').map_or(0, |s| s + 1)..];
        let image = image.map(::glib::Bytes::from_owned);
        self.w.image(image.as_ref(), width, Some(name));
        self.last_space = false;
    }
}

/// A cascade of a style (and its parents) followed by c
fn cascade_over<'s>(ctx: &Ctx<'s, '_>, family: &[u8], name: Option<&[u8]>, c: &OdpCascade<'s>) -> OdpCascade<'s> {
    let mut inner = OdpCascade::new();
    inner.add(ctx.styles, family, name);
    inner.append(c);
    inner
}

fn write_inline<'s>(ctx: &mut Ctx<'s, '_>, node: &OdpNode, c: &OdpCascade<'s>, link: bool) {
    for n in &node.children {
        if ctx.truncated {
            break;
        }
        if n.name.is_none() {
            ctx.write_text(c, n.text.as_deref().unwrap_or_default(), true, link);
        } else if n.is(b"text:span") {
            let span = cascade_over(ctx, b"text", n.attr(b"text:style-name"), c);
            write_inline(ctx, n, &span, link);
        } else if n.is(b"text:a") {
            write_inline(ctx, n, c, true);
        } else if n.is(b"text:s") {
            let k = n.attr(b"text:c").map_or(1, glib::atoi).clamp(1, 100);
            ctx.write_text(c, &vec![b' '; k as usize], false, link);
        } else if n.is(b"text:tab") {
            ctx.write_text(c, b"\t", false, link);
        } else if n.is(b"text:line-break") {
            ctx.write_text(c, LINE_BREAK, false, link);
            ctx.last_space = true;
        } else if n.is(b"draw:frame") {
            if n.child(b"draw:image").is_some() {
                ctx.write_picture(n);
            } else {
                write_inline(ctx, n, c, link); // text boxes: their text in the line
            }
        } else if n.is(b"text:p") || n.is(b"text:h") {
            // A paragraph of a text box
            if !ctx.last_space {
                ctx.write_text(c, b" ", false, link);
                ctx.last_space = true;
            }
            let inner = cascade_over(ctx, b"paragraph", n.attr(b"text:style-name"), c);
            write_inline(ctx, n, &inner, link);
        } else if n.is(b"text:note")
            || n.is(b"office:annotation")
            || n.is(b"office:annotation-end")
            || n.is(b"text:soft-page-break")
            || n.is(b"draw:custom-shape")
            || n.is(b"text:tracked-changes")
        {
            continue;
        } else {
            write_inline(ctx, n, c, link); // fields, bookmarks, text:sequence...
        }
    }
}

// ---- Paragraphs and lists ----

fn parse_align(a: Option<&[u8]>) -> Align {
    match a {
        Some(b"center") => Align::Center,
        Some(b"end" | b"right") => Align::Right,
        Some(b"justify") => Align::Justify,
        _ => Align::Left,
    }
}

fn symbol_font(font: Option<&[u8]>) -> bool {
    font.is_some_and(|f| f.eq_ignore_ascii_case(b"StarSymbol") || f.eq_ignore_ascii_case(b"OpenSymbol"))
}

impl ListState<'_> {
    /// Label of the list item the paragraph starts (None: none), its indents
    /// set on para; and the label's font
    fn list_label(&mut self, para: &mut DocPara, margin: f64) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
        if self.level == 0 || !self.labelled {
            return (None, None);
        }
        let lv = (self.level.min(LIST_LEVELS as i32) - 1) as usize;
        let l = self.list.map(|list| &list.levels[lv]).filter(|l| l.set);
        let mut label = None;
        let mut label_font = None;
        match l {
            Some(l) if l.numbered => {
                self.counters[lv] = if self.counters[lv] == 0 {
                    if l.start > 0 {
                        l.start
                    } else {
                        1
                    }
                } else {
                    self.counters[lv].wrapping_add(1)
                };
                label = Some(l.label(self.counters[lv]));
            }
            None => label = Some("\u{2022}".as_bytes().to_vec()),
            Some(l) if l.bullet.is_some() => {
                label = l.bullet.clone();
                if !symbol_font(l.font.as_deref()) {
                    label_font = l.font.as_deref().map(|f| glib::until_nul(f).to_vec());
                }
            }
            _ => {}
        }
        match l {
            Some(l) if l.label_alignment => {
                para.left = l.margin_left;
                para.first = l.text_indent;
            }
            _ => {
                let width = match l {
                    Some(l) if l.min_label_width > 0.0 => l.min_label_width,
                    _ => DEFAULT_LABEL_WIDTH,
                };
                para.left = margin + l.map_or(0.0, |l| l.space_before) + width;
                para.first = -width;
            }
        }
        // Deeper levels restart their numbering
        for k in lv + 1..LIST_LEVELS {
            self.counters[k] = 0;
        }
        (label, label_font)
    }
}

impl OdpCascade<'_> {
    fn length(&self, key: &[u8]) -> f64 {
        odp_length(self.get(key), 0.0)
    }
}

impl Ctx<'_, '_> {
    fn write_paragraph(&mut self, node: &OdpNode, ls: &mut ListState, body: bool) {
        let mut pc = OdpCascade::new();
        pc.add(self.styles, b"paragraph", node.attr(b"text:style-name"));
        pc.add_default(self.styles, b"paragraph");
        let explicit = |key: &[u8]| pc.get_explicit(key);
        if body && explicit(b"fo:break-before") == Some(b"page") {
            self.w.page_break();
        }
        let mut para = DocPara::plain();
        para.align = parse_align(pc.get(b"fo:text-align"));
        let margin = pc.length(b"fo:margin-left");
        para.left = margin;
        para.right = pc.length(b"fo:margin-right");
        para.first = pc.length(b"fo:text-indent");
        para.before = pc.length(b"fo:margin-top");
        para.after = pc.length(b"fo:margin-bottom");
        if node.is(b"text:h") {
            para.outline = node.attr(b"text:outline-level").map_or(1, glib::atoi).clamp(1, 9);
        }
        let (label, label_font) = ls.list_label(&mut para, margin);
        self.last_space = true;
        write_inline(self, node, &pc, false);
        let mut label_run = self.style_run(&pc, false);
        if let Some(f) = label_font {
            label_run.font = Some(f);
        }
        self.w.end_paragraph(Some(&para), label.as_deref(), Some(&label_run));
        if body && explicit(b"fo:break-after") == Some(b"page") {
            self.w.page_break();
        }
    }
}

fn write_list<'s>(ctx: &mut Ctx<'s, '_>, n: &OdpNode, ls: &mut ListState<'s>, body: bool) {
    let mut inner = *ls;
    if let Some(explicit) = ctx.styles.list_style(n.attr(b"text:style-name")) {
        inner.list = Some(explicit);
    }
    inner.level = ls.level + 1;
    let top = (inner.level.min(LIST_LEVELS as i32) - 1) as usize;
    // A new list numbers from its start unless it continues
    if n.attr(b"text:continue-numbering") != Some(b"true") && n.attr(b"text:continue-list").is_none() {
        for k in top..LIST_LEVELS {
            inner.counters[k] = 0;
        }
    }
    for item in &n.children {
        if ctx.truncated {
            break;
        }
        let header = item.is(b"text:list-header");
        if !header && !item.is(b"text:list-item") {
            continue;
        }
        if let Some(start) = item.attr(b"text:start-value") {
            inner.counters[top] = glib::atoi(start).wrapping_sub(1);
        }
        inner.labelled = !header;
        write_blocks(ctx, Some(item), &mut inner, body);
    }
    ls.counters = inner.counters;
}

impl OdpNode {
    fn attr_count(&self, attr: &[u8]) -> u32 {
        self.attr(attr).map_or(1, |v| glib::atoi(v).clamp(1, MAX_REPEAT) as u32)
    }
}

impl Ctx<'_, '_> {
    fn write_rows(&mut self, group: &OdpNode, header: bool) {
        for row in &group.children {
            if self.truncated {
                break;
            }
            if row.is(b"table:table-header-rows") {
                self.write_rows(row, true);
                continue;
            }
            if row.is(b"table:table-rows") || row.is(b"table:table-row-group") {
                self.write_rows(row, header);
                continue;
            }
            if !row.is(b"table:table-row") {
                continue;
            }
            self.w.row_start(header);
            for cell in &row.children {
                if !cell.is(b"table:table-cell") {
                    continue; // table:covered-table-cell: part of a spanned cell
                }
                for _ in 0..cell.attr_count(b"table:number-columns-repeated") {
                    self.w.cell_start(cell.attr_count(b"table:number-columns-spanned"));
                    let mut none = NO_LIST;
                    write_blocks(self, Some(cell), &mut none, false);
                    self.w.cell_end();
                }
            }
            self.w.row_end();
        }
    }
}

fn write_blocks<'s>(ctx: &mut Ctx<'s, '_>, container: Option<&OdpNode>, ls: &mut ListState<'s>, body: bool) {
    let Some(container) = container else { return };
    let mut first = true;
    for n in &container.children {
        if ctx.truncated {
            break;
        }
        if n.name.is_none() {
            continue;
        }
        if n.is(b"text:p") || n.is(b"text:h") {
            let mut para = *ls;
            para.labelled = ls.labelled && first;
            ctx.write_paragraph(n, &mut para, body);
            ls.counters = para.counters;
            first = false;
        } else if n.is(b"text:list") {
            write_list(ctx, n, ls, body);
            first = false;
        } else if n.is(b"table:table") {
            ctx.w.table_start();
            ctx.write_rows(n, false);
            ctx.w.table_end();
            first = false;
        } else if [
            &b"text:section"[..],
            b"text:index-body",
            b"text:table-of-content",
            b"text:alphabetical-index",
            b"text:illustration-index",
            b"text:table-index",
            b"text:user-index",
            b"text:bibliography",
            b"text:object-index",
        ]
        .iter()
        .any(|name| n.is(name))
        {
            write_blocks(ctx, Some(n), ls, body);
        }
        // Index sources, sequence declarations, forms: nothing shown
    }
}

// ---- Document ----

fn meta_text(meta: Option<&OdpNode>, name: &[u8]) -> Option<Vec<u8>> {
    let text = meta.and_then(|m| m.find(name)).map(|n| odp_node_text(Some(n)));
    match text.as_deref().map(glib::strip) {
        Some(t) if !t.is_empty() => Some(glib::until_nul(t).to_vec()),
        _ => None,
    }
}

impl OdpStyles<'_> {
    /// The master page of the text: "Standard", else the first one
    fn master_name(&self) -> Option<&[u8]> {
        if self.masters.contains_key(&b"Standard"[..]) {
            return Some(b"Standard");
        }
        self.first_master.as_deref()
    }
}

impl Ctx<'_, '_> {
    /// Header or footer of the master page
    fn read_story(&mut self, master: Option<&OdpNode>, element: &[u8], font: Option<&[u8]>) -> Option<DocModel> {
        let story = master.and_then(|m| m.child(element))?;
        if story.attr(b"style:display") == Some(b"false") {
            return None;
        }
        let mut ctx = Ctx {
            zip: self.zip,
            styles: self.styles,
            w: DocBuilder::new(font, self.default_size),
            max_text: MAX_STORY_TEXT,
            truncated: false,
            image_bytes: self.image_bytes,
            default_size: self.default_size,
            last_space: self.last_space,
        };
        let mut none = NO_LIST;
        write_blocks(&mut ctx, Some(story), &mut none, false);
        self.image_bytes = ctx.image_bytes;
        Some(ctx.w.finish_model())
    }
}

/// A text document of an archive, up to max_text characters
pub fn odt_reader_read(zip: &ZipReader, max_text: usize) -> Result<OdtDocument, ::glib::Error> {
    if !zip.has(b"content.xml") {
        return Err(glib::io_error(
            ::gio::IOErrorEnum::InvalidData,
            tr("not an OpenDocument file (no content.xml)").as_bytes(),
        ));
    }
    let content = odp_node_parse(zip, b"content.xml", MAX_PART, false)?.expect("a part that is not optional");
    let styles_root = odp_node_parse(zip, b"styles.xml", MAX_PART, true).ok().flatten();
    let meta = odp_node_parse(zip, b"meta.xml", 1024 * 1024, true).ok().flatten();
    let mut styles = OdpStyles::new();
    styles.add(styles_root.as_ref());
    styles.add(Some(&content));

    // Normal text: the default paragraph style
    let mut normal = OdpCascade::new();
    normal.add(&styles, b"paragraph", Some(b"Standard"));
    normal.add_default(&styles, b"paragraph");
    let (face, is_family) = normal.get_either(b"style:font-name", b"fo:font-family");
    let font = if is_family { odp_first_family(face) } else { styles.font(face).map(<[u8]>::to_vec) };
    let size = normal.font_size(DEFAULT_SIZE);
    let mut ctx = Ctx {
        zip,
        styles: &styles,
        w: DocBuilder::new(font.as_deref(), size),
        max_text: max_text.max(1),
        truncated: false,
        image_bytes: 0,
        default_size: size,
        last_space: true,
    };

    let mut page = DocPageSetup::default();
    let master = styles.master_name();
    if let Some((w, h)) = styles.page_size(master) {
        page.width = w;
        page.height = h;
    }
    if let Some(margins) = styles.page_margins(master) {
        // The header and footer are inside the margins
        page.top = margins[0];
        page.header = margins[0];
        page.bottom = margins[1];
        page.footer = margins[1];
        page.left = margins[2];
        page.right = margins[3];
    }
    let master_node = styles.master(master);
    let header = ctx.read_story(master_node, b"style:header", font.as_deref());
    let footer = ctx.read_story(master_node, b"style:footer", font.as_deref());

    let mut none = NO_LIST;
    write_blocks(&mut ctx, content.find(b"office:text"), &mut none, true);
    let author = meta_text(meta.as_ref(), b"dc:creator").or_else(|| meta_text(meta.as_ref(), b"meta:initial-creator"));
    Ok(OdtDocument {
        body: ctx.w.finish_model(),
        header,
        footer,
        page,
        title: meta_text(meta.as_ref(), b"dc:title"),
        author,
        truncated: ctx.truncated,
    })
}

/// The pages of a text document of an archive (size_text: the file's
/// size, in the subtitle)
pub fn odt_reader_pages(
    zip: &ZipReader,
    name: &[u8],
    size_text: Option<&[u8]>,
    max_text: usize,
    zoom: f64,
) -> Result<OwnedDoc, ::glib::Error> {
    let o = odt_reader_read(zip, max_text)?;
    let mut subtitle = tr("OpenDocument text").into_bytes();
    if let Some(a) = &o.author {
        subtitle.extend_from_slice(" · ".as_bytes());
        subtitle.extend_from_slice(a);
    }
    if let Some(s) = size_text {
        subtitle.extend_from_slice(" · ".as_bytes());
        subtitle.extend_from_slice(s);
    }
    let title = o.title.as_deref().unwrap_or(name);
    let note = o.truncated.then(|| tr("Document truncated: only the beginning is shown."));
    Ok(doc_pages_preview(
        title,
        Some(&subtitle),
        &o.page,
        o.header.as_ref(),
        &o.body,
        o.footer.as_ref(),
        note.as_ref().map(|n| n.as_bytes()),
        zoom,
    ))
}

/// The pages of a text document file (see odt_reader_pages())
pub fn odt_file_pages(
    path: &[u8],
    name: &[u8],
    size_text: Option<&[u8]>,
    max_text: usize,
    zoom: f64,
) -> Result<OwnedDoc, ::glib::Error> {
    let zip = ZipReader::open(path)?;
    odt_reader_pages(&zip, name, size_text, max_text, zoom)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns() {
        assert_eq!(parse_align(Some(b"end")), Align::Right);
        assert_eq!(parse_align(Some(b"start")), Align::Left);
        assert_eq!(parse_align(None), Align::Left);
        assert!(symbol_font(Some(b"opensymbol")));
        assert!(!symbol_font(None));
    }
}
