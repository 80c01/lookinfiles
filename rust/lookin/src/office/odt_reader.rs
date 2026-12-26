//! OpenDocument text drawn page by page (office/odt_reader.rs): the
//! element tree and the styles of odp_styles written with
//! doc_writer.

#![forbid(unsafe_code)]

use crate::formats::zip_reader::ZipReader;
use crate::formats::zip_xml::xml_resolve;
use crate::gettext::tr;
use crate::glib;
use crate::office::doc_pages::doc_pages_preview;
use crate::office::doc_writer::{DocBuilder, DocModel, DocPageSetup, DocPara, DocRun};
use crate::office::odp_styles::{
    odp_cascade_add, odp_cascade_add_default, odp_cascade_append, odp_cascade_font_size, odp_cascade_get,
    odp_cascade_get_either, odp_cascade_get_explicit, odp_color, odp_first_family, odp_length, odp_list_label,
    odp_node_parse, odp_node_text, odp_styles_font, odp_styles_list, odp_styles_page_margins, odp_styles_page_size,
    OdpCascade, OdpList, OdpNode, OdpStyles, LIST_LEVELS,
};
use crate::preview::preview_doc::OwnedDoc;
use std::ffi::{c_int, c_uint};

const MAX_PART: usize = 64 * 1024 * 1024;
const MAX_IMAGE: usize = 16 * 1024 * 1024; // one picture
const MAX_IMAGES_TOTAL: usize = 48 * 1024 * 1024; // all the pictures
const MAX_STORY_TEXT: usize = 4096; // header, footer
const MAX_REPEAT: c_int = 64; // repeated cells
const DEFAULT_SIZE: f64 = 12.0;
const DEFAULT_LABEL_WIDTH: f64 = 18.0; // list labels without a width
const LINE_BREAK: &[u8] = "\u{2028}".as_bytes();
const COLOR_NONE: u32 = 0xFFFF_FFFF;
// PreviewAlign
const ALIGN_LEFT: c_int = 0;
const ALIGN_CENTER: c_int = 1;
const ALIGN_RIGHT: c_int = 2;
const ALIGN_JUSTIFY: c_int = 3;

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
    level: c_int,   // 1-based, 0: not in a list
    labelled: bool, // first paragraph of a list item
    counters: [c_int; LIST_LEVELS],
}

const NO_LIST: ListState = ListState { list: None, level: 0, labelled: false, counters: [0; LIST_LEVELS] };

// ---- Runs ----

/// Run properties from a cascade
fn style_run(ctx: &Ctx, c: &OdpCascade, link: bool) -> DocRun {
    let get = |key: &[u8]| odp_cascade_get(c, key);
    let mut r = DocRun::plain();
    let (font, is_family) = odp_cascade_get_either(c, b"style:font-name", b"fo:font-family");
    r.font = if is_family { odp_first_family(font) } else { odp_styles_font(ctx.styles, font).map(<[u8]>::to_vec) };
    r.size = odp_cascade_font_size(c, ctx.default_size);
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
    let (color, automatic) = odp_cascade_get_either(c, b"fo:color", b"style:use-window-font-color");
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

fn write_text(ctx: &mut Ctx, c: &OdpCascade, text: &[u8], collapse: bool, link: bool) {
    if ctx.truncated {
        return;
    }
    let mut s = Vec::with_capacity(text.len());
    for &b in text {
        let space = b == b' ' || b == b'\t' || b == b'\n' || b == b'\r';
        if collapse && space {
            if !ctx.last_space {
                s.push(b' ');
            }
            ctx.last_space = true;
        } else {
            s.push(b);
            ctx.last_space = false;
        }
    }
    if !s.is_empty() {
        let run = style_run(ctx, c, link);
        ctx.w.text(&s, &run);
        if ctx.w.length() >= ctx.max_text {
            ctx.truncated = true;
        }
    }
}

fn find(s: &[u8], needle: &[u8]) -> Option<usize> {
    s.windows(needle.len()).position(|w| w == needle)
}

fn write_picture(ctx: &mut Ctx, frame: &OdpNode) {
    let Some(href) = frame.child(b"draw:image").and_then(|i| i.attr(b"xlink:href")) else {
        return;
    };
    let width = odp_length(frame.attr(b"svg:width"), 0.0);
    let mut image = None;
    if find(href, b"://").is_none() {
        let part = xml_resolve(b"", href);
        let size = ctx.zip.size(&part).map_or(-1, |s| s as i64);
        if size > 0 && ctx.image_bytes + size as usize <= MAX_IMAGES_TOTAL {
            image = ctx.zip.read(&part, MAX_IMAGE).ok();
            ctx.image_bytes += image.as_ref().map_or(0, Vec::len);
        }
    }
    let name = &href[href.iter().rposition(|&c| c == b'/').map_or(0, |s| s + 1)..];
    let image = image.map(::glib::Bytes::from_owned);
    ctx.w.image(image.as_ref(), width, Some(name));
    ctx.last_space = false;
}

/// A cascade of a style (and its parents) followed by c
fn cascade_over<'s>(ctx: &Ctx<'s, '_>, family: &[u8], name: Option<&[u8]>, c: &OdpCascade<'s>) -> OdpCascade<'s> {
    let mut inner = OdpCascade::new();
    odp_cascade_add(&mut inner, ctx.styles, family, name);
    odp_cascade_append(&mut inner, c);
    inner
}

fn write_inline<'s>(ctx: &mut Ctx<'s, '_>, node: &OdpNode, c: &OdpCascade<'s>, link: bool) {
    for n in &node.children {
        if ctx.truncated {
            break;
        }
        if n.name.is_none() {
            write_text(ctx, c, n.text.as_deref().unwrap_or_default(), true, link);
        } else if n.is(b"text:span") {
            let span = cascade_over(ctx, b"text", n.attr(b"text:style-name"), c);
            write_inline(ctx, n, &span, link);
        } else if n.is(b"text:a") {
            write_inline(ctx, n, c, true);
        } else if n.is(b"text:s") {
            let k = n.attr(b"text:c").map_or(1, glib::atoi).clamp(1, 100);
            write_text(ctx, c, &vec![b' '; k as usize], false, link);
        } else if n.is(b"text:tab") {
            write_text(ctx, c, b"\t", false, link);
        } else if n.is(b"text:line-break") {
            write_text(ctx, c, LINE_BREAK, false, link);
            ctx.last_space = true;
        } else if n.is(b"draw:frame") {
            if n.child(b"draw:image").is_some() {
                write_picture(ctx, n);
            } else {
                write_inline(ctx, n, c, link); // text boxes: their text in the line
            }
        } else if n.is(b"text:p") || n.is(b"text:h") {
            // A paragraph of a text box
            if !ctx.last_space {
                write_text(ctx, c, b" ", false, link);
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

fn parse_align(a: Option<&[u8]>) -> c_int {
    match a {
        Some(b"center") => ALIGN_CENTER,
        Some(b"end" | b"right") => ALIGN_RIGHT,
        Some(b"justify") => ALIGN_JUSTIFY,
        _ => ALIGN_LEFT,
    }
}

fn symbol_font(font: Option<&[u8]>) -> bool {
    font.is_some_and(|f| f.eq_ignore_ascii_case(b"StarSymbol") || f.eq_ignore_ascii_case(b"OpenSymbol"))
}

/// Label of the list item the paragraph starts (None: none), its indents
/// set on para; and the label's font
fn list_label(ls: &mut ListState, para: &mut DocPara, margin: f64) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    if ls.level == 0 || !ls.labelled {
        return (None, None);
    }
    let lv = (ls.level.min(LIST_LEVELS as c_int) - 1) as usize;
    let l = ls.list.map(|list| &list.levels[lv]).filter(|l| l.set);
    let mut label = None;
    let mut label_font = None;
    match l {
        Some(l) if l.numbered => {
            ls.counters[lv] = if ls.counters[lv] == 0 {
                if l.start > 0 {
                    l.start
                } else {
                    1
                }
            } else {
                ls.counters[lv].wrapping_add(1)
            };
            label = Some(odp_list_label(l, ls.counters[lv]));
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
        ls.counters[k] = 0;
    }
    (label, label_font)
}

fn length(c: &OdpCascade, key: &[u8]) -> f64 {
    odp_length(odp_cascade_get(c, key), 0.0)
}

fn write_paragraph(ctx: &mut Ctx, node: &OdpNode, ls: &mut ListState, body: bool) {
    let mut pc = OdpCascade::new();
    odp_cascade_add(&mut pc, ctx.styles, b"paragraph", node.attr(b"text:style-name"));
    odp_cascade_add_default(&mut pc, ctx.styles, b"paragraph");
    let explicit = |key: &[u8]| odp_cascade_get_explicit(&pc, key);
    if body && explicit(b"fo:break-before") == Some(b"page") {
        ctx.w.page_break();
    }
    let mut para = DocPara::plain();
    para.align = parse_align(odp_cascade_get(&pc, b"fo:text-align"));
    let margin = length(&pc, b"fo:margin-left");
    para.left = margin;
    para.right = length(&pc, b"fo:margin-right");
    para.first = length(&pc, b"fo:text-indent");
    para.before = length(&pc, b"fo:margin-top");
    para.after = length(&pc, b"fo:margin-bottom");
    if node.is(b"text:h") {
        para.outline = node.attr(b"text:outline-level").map_or(1, glib::atoi).clamp(1, 9);
    }
    let (label, label_font) = list_label(ls, &mut para, margin);
    ctx.last_space = true;
    write_inline(ctx, node, &pc, false);
    let mut label_run = style_run(ctx, &pc, false);
    if let Some(f) = label_font {
        label_run.font = Some(f);
    }
    ctx.w.end_paragraph(Some(&para), label.as_deref(), Some(&label_run));
    if body && explicit(b"fo:break-after") == Some(b"page") {
        ctx.w.page_break();
    }
}

fn write_list<'s>(ctx: &mut Ctx<'s, '_>, n: &OdpNode, ls: &mut ListState<'s>, body: bool) {
    let mut inner = *ls;
    if let Some(explicit) = odp_styles_list(ctx.styles, n.attr(b"text:style-name")) {
        inner.list = Some(explicit);
    }
    inner.level = ls.level + 1;
    let top = (inner.level.min(LIST_LEVELS as c_int) - 1) as usize;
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

fn attr_count(n: &OdpNode, attr: &[u8]) -> c_uint {
    n.attr(attr).map_or(1, |v| glib::atoi(v).clamp(1, MAX_REPEAT) as c_uint)
}

fn write_rows(ctx: &mut Ctx, group: &OdpNode, header: bool) {
    for row in &group.children {
        if ctx.truncated {
            break;
        }
        if row.is(b"table:table-header-rows") {
            write_rows(ctx, row, true);
            continue;
        }
        if row.is(b"table:table-rows") || row.is(b"table:table-row-group") {
            write_rows(ctx, row, header);
            continue;
        }
        if !row.is(b"table:table-row") {
            continue;
        }
        ctx.w.row_start(header);
        for cell in &row.children {
            if !cell.is(b"table:table-cell") {
                continue; // table:covered-table-cell: part of a spanned cell
            }
            for _ in 0..attr_count(cell, b"table:number-columns-repeated") {
                ctx.w.cell_start(attr_count(cell, b"table:number-columns-spanned"));
                let mut none = NO_LIST;
                write_blocks(ctx, Some(cell), &mut none, false);
                ctx.w.cell_end();
            }
        }
        ctx.w.row_end();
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
            write_paragraph(ctx, n, &mut para, body);
            ls.counters = para.counters;
            first = false;
        } else if n.is(b"text:list") {
            write_list(ctx, n, ls, body);
            first = false;
        } else if n.is(b"table:table") {
            ctx.w.table_start();
            write_rows(ctx, n, false);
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

/// The master page of the text: "Standard", else the first one
fn master_name<'a>(styles: &'a OdpStyles) -> Option<&'a [u8]> {
    if styles.masters.contains_key(&b"Standard"[..]) {
        return Some(b"Standard");
    }
    styles.first_master.as_deref()
}

/// Header or footer of the master page
fn read_story(base: &mut Ctx, master: Option<&OdpNode>, element: &[u8], font: Option<&[u8]>) -> Option<DocModel> {
    let story = master.and_then(|m| m.child(element))?;
    if story.attr(b"style:display") == Some(b"false") {
        return None;
    }
    let mut ctx = Ctx {
        zip: base.zip,
        styles: base.styles,
        w: DocBuilder::new(font, base.default_size),
        max_text: MAX_STORY_TEXT,
        truncated: false,
        image_bytes: base.image_bytes,
        default_size: base.default_size,
        last_space: base.last_space,
    };
    let mut none = NO_LIST;
    write_blocks(&mut ctx, Some(story), &mut none, false);
    base.image_bytes = ctx.image_bytes;
    Some(ctx.w.finish_model())
}

/// A text document of an archive, up to max_text characters
pub fn odt_reader_read(zip: &ZipReader, max_text: usize) -> Result<OdtDocument, ::glib::Error> {
    if !zip.has(b"content.xml") {
        return Err(glib::io_error(
            ::gio::IOErrorEnum::InvalidData,
            tr("not an OpenDocument file (no content.xml)").to_bytes(),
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
    odp_cascade_add(&mut normal, &styles, b"paragraph", Some(b"Standard"));
    odp_cascade_add_default(&mut normal, &styles, b"paragraph");
    let (face, is_family) = odp_cascade_get_either(&normal, b"style:font-name", b"fo:font-family");
    let font = if is_family { odp_first_family(face) } else { odp_styles_font(&styles, face).map(<[u8]>::to_vec) };
    let size = odp_cascade_font_size(&normal, DEFAULT_SIZE);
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
    let master = master_name(&styles);
    if let Some((w, h)) = odp_styles_page_size(&styles, master) {
        page.width = w;
        page.height = h;
    }
    if let Some(margins) = odp_styles_page_margins(&styles, master) {
        // The header and footer are inside the margins
        page.top = margins[0];
        page.header = margins[0];
        page.bottom = margins[1];
        page.footer = margins[1];
        page.left = margins[2];
        page.right = margins[3];
    }
    let master_node = styles.master(master);
    let header = read_story(&mut ctx, master_node, b"style:header", font.as_deref());
    let footer = read_story(&mut ctx, master_node, b"style:footer", font.as_deref());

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
        note.as_ref().map(|n| n.to_bytes()),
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
        assert_eq!(parse_align(Some(b"end")), ALIGN_RIGHT);
        assert_eq!(parse_align(Some(b"start")), ALIGN_LEFT);
        assert_eq!(parse_align(None), ALIGN_LEFT);
        assert!(symbol_font(Some(b"opensymbol")));
        assert!(!symbol_font(None));
    }
}
