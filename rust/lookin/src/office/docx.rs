//! Word documents (.docx) shown like Word (office/docx.rs): the parts are
//! parsed into a doc_writer; docx_styles.rs reads the styles and numbering.

#![forbid(unsafe_code)]

use crate::formats::metafile;
use crate::formats::zip_reader::ZipReader;
use crate::formats::zip_xml::{xml_dirname, xml_resolve};
use crate::gettext::tr;
use crate::glib::{self, MarkupFlow, MarkupHandler, StrHashOrder};
use crate::office::chart_svg::chart_read;
use crate::office::doc_pages::doc_pages_or_text;
use crate::office::doc_writer::{DocBuilder, DocModel, DocPageSetup};
use crate::office::docx_styles::{
    docx_numbering_read, docx_run_property, docx_styles_read, DocxNumbering, DocxParaProps, DocxRunProps, DocxStyles,
    ParaSet,
};
use crate::office::pptx_build::PptxTheme;
use crate::office::pptx_theme::pptx_theme_read;
use crate::preview::preview_doc::{symbol_text, OwnedDoc};

const MAX_XML: usize = 64 * 1024 * 1024; // DOCX_MAX_XML
const MAX_PART: usize = 16 * 1024 * 1024; // relationships, headers, properties
const MAX_IMAGE: usize = 16 * 1024 * 1024; // one embedded image
const MAX_IMAGES_TOTAL: usize = 48 * 1024 * 1024; // all embedded images
const MAX_HEADER_TEXT: usize = 4096;
const EMU_PER_PT: f64 = 12700.0;
const LINE_BREAK: &str = "\u{2028}"; // a new line in the same paragraph

/// The attributes of an element, by full name ("w:val")
type Attrs<'a> = &'a [(&'a [u8], &'a [u8])];

/// Attribute key of an element (exact name, prefix included)
fn attr<'a>(attrs: Attrs<'a>, key: &[u8]) -> Option<&'a [u8]> {
    attrs.iter().find(|(n, _)| *n == key).map(|&(_, v)| v)
}

fn attr_on(attrs: Attrs) -> bool {
    attr(attrs, b"w:val").is_none_or(|v| !(v == b"0" || v == b"false" || v == b"off"))
}

// ---- Relationships (_rels/<part>.rels) ----

struct Rel {
    kind: Option<Vec<u8>>,
    target: Vec<u8>,
    external: bool,
}

/// The relationships of a part by Id, in the order of the GHashTable the
/// C kept them in (the first of a type is the first in that order)
struct Rels {
    list: Vec<Rel>,
    order: StrHashOrder,
}

impl MarkupHandler for Rels {
    fn start(&mut self, name: &[u8], attrs: Attrs) -> MarkupFlow {
        if name != b"Relationship" {
            return MarkupFlow::Go;
        }
        let (Some(id), Some(target)) = (attr(attrs, b"Id"), attr(attrs, b"Target")) else {
            return MarkupFlow::Go;
        };
        let rel = Rel {
            kind: attr(attrs, b"Type").map(|t| t.to_vec()),
            target: target.to_vec(),
            external: attr(attrs, b"TargetMode") == Some(b"External"),
        };
        match self.order.get(id) {
            Some(i) => self.list[i] = rel,
            None => {
                self.order.insert(id, self.list.len());
                self.list.push(rel);
            }
        }
        MarkupFlow::Go
    }
}

impl Rels {
    fn read(zip: &ZipReader, rels_name: &[u8]) -> Rels {
        let mut rels = Rels { list: Vec::new(), order: StrHashOrder::new() };
        let _ = zip.read_xml(rels_name, MAX_PART, true, &mut rels);
        rels
    }

    /// Relationships of a part (none if it has none)
    fn of_part(zip: &ZipReader, part: &[u8]) -> Rels {
        let dir = xml_dirname(part);
        let base = glib::basename(part);
        let name = if dir.is_empty() {
            [&b"_rels/"[..], base, b".rels"].concat()
        } else {
            [dir, b"/_rels/", base, b".rels"].concat()
        };
        Rels::read(zip, &name)
    }

    fn lookup(&self, id: Option<&[u8]>) -> Option<&Rel> {
        self.order.get(id?).map(|i| &self.list[i])
    }

    /// Target part of the first internal relationship of this type ("/styles")
    fn part(&self, dir: &[u8], type_suffix: &[u8]) -> Option<Vec<u8>> {
        for i in self.order.values() {
            let r = &self.list[i];
            if !r.external && r.kind.as_ref().is_some_and(|k| k.ends_with(type_suffix)) {
                return Some(xml_resolve(dir, &r.target));
            }
        }
        None
    }
}

/// Main document part named by the package relationships
fn main_part_name(zip: &ZipReader) -> Option<Vec<u8>> {
    let rels = Rels::read(zip, b"_rels/.rels");
    match rels.part(b"", b"/officeDocument") {
        Some(m) if zip.has(&m) => Some(m),
        _ => zip.has(b"word/document.xml").then(|| b"word/document.xml".to_vec()),
    }
}

/// Whether an archive is a Word document
pub fn docx_is_document(zip: &ZipReader) -> bool {
    main_part_name(zip).is_some()
}

// ---- Document, headers and footers ----

struct DocParse<'a> {
    zip: &'a ZipReader,
    part_dir: Vec<u8>, // directory of the part ("word")
    rels: Rels,        // of the part
    styles: &'a DocxStyles,
    num: &'a mut DocxNumbering,
    w: DocBuilder,
    max_text: usize,
    truncated: bool,
    image_bytes: usize, // of all the stories

    skip_depth: i32,    // > 0 inside an ignored element
    drawing_depth: i32, // > 0 inside a picture
    img_rid: Option<Vec<u8>>,
    img_name: Option<Vec<u8>>,
    img_width: f64, // points
    img_height: f64,
    chart_rid: Option<Vec<u8>>,
    theme: Option<PptxTheme>, // read for the first chart

    // Paragraph
    in_p: bool,
    in_ppr: bool,
    ppr_skip: i32, // > 0 inside the paragraph mark's rPr or a section
    p_style: Option<Vec<u8>>,
    p_direct: DocxParaProps,

    // Run
    in_run: bool,
    in_rpr: bool,
    r_style: Option<Vec<u8>>,
    r_direct: DocxRunProps,
    r_eff: DocxRunProps,
    r_eff_valid: bool,
    in_text: bool,
    in_math_text: bool,
    math_vert: i32,
    link: bool,

    // Tables
    tbl_depth: i32,
    row_started: bool,
    row_header: bool,
    cell_pending: bool, // w:tc seen, cell not started (its span may follow)
    grid_span: u32,

    // Section: first header and footer
    in_sect: bool,
    header_rid: Option<Vec<u8>>,
    header_default: bool,
    footer_rid: Option<Vec<u8>>,
    footer_default: bool,
    sections: u32,      // w:sectPr seen
    page: DocPageSetup, // of the first section
}

impl<'a> DocParse<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        zip: &'a ZipReader,
        part: &[u8],
        styles: &'a DocxStyles,
        num: &'a mut DocxNumbering,
        w: DocBuilder,
        max_text: usize,
        image_bytes: usize,
    ) -> DocParse<'a> {
        DocParse {
            zip,
            part_dir: xml_dirname(part).to_vec(),
            rels: Rels::of_part(zip, part),
            styles,
            num,
            w,
            max_text: max_text.max(1),
            truncated: false,
            image_bytes,
            skip_depth: 0,
            drawing_depth: 0,
            img_rid: None,
            img_name: None,
            img_width: 0.0,
            img_height: 0.0,
            chart_rid: None,
            theme: None,
            in_p: false,
            in_ppr: false,
            ppr_skip: 0,
            p_style: None,
            p_direct: DocxParaProps::default(),
            in_run: false,
            in_rpr: false,
            r_style: None,
            r_direct: DocxRunProps::default(),
            r_eff: DocxRunProps::default(),
            r_eff_valid: false,
            in_text: false,
            in_math_text: false,
            math_vert: 0,
            link: false,
            tbl_depth: 0,
            row_started: false,
            row_header: false,
            cell_pending: false,
            grid_span: 0,
            in_sect: false,
            header_rid: None,
            header_default: false,
            footer_rid: None,
            footer_default: false,
            sections: 0,
            page: DocPageSetup::default(),
        }
    }

    fn start_pending_cell(&mut self) {
        if self.tbl_depth != 1 || !self.cell_pending {
            return;
        }
        if !self.row_started {
            self.w.row_start(self.row_header);
            self.row_started = true;
        }
        self.w.cell_start(self.grid_span);
        self.cell_pending = false;
    }

    /// Paragraph properties are known: a page break before it
    fn end_paragraph_properties(&mut self) {
        let mut eff = self.styles.para_props(self.p_style.as_deref());
        eff.merge(&self.p_direct);
        if eff.page_break_before {
            self.w.page_break();
        }
    }

    fn end_paragraph(&mut self) {
        self.in_p = false;
        let mut eff = self.styles.para_props(self.p_style.as_deref());
        let num_id = if self.p_direct.set.contains(ParaSet::NUM) { self.p_direct.num_id } else { eff.num_id };
        let ilvl = if self.p_direct.set.contains(ParaSet::LEVEL) { self.p_direct.ilvl } else { eff.ilvl };
        let mut label_props = self.styles.run_props(self.p_style.as_deref(), None);
        let label = if num_id > 0 { self.num.label(num_id, ilvl, &mut eff, &mut label_props) } else { None };
        eff.merge(&self.p_direct);
        let para = eff.to_para();
        let mut label_run = label_props.to_run();
        label_run.underline = false;
        label_run.strike = false;
        self.w.end_paragraph(Some(&para), label.as_deref(), Some(&label_run));
        self.p_style = None;
        self.p_direct = DocxParaProps::default();
    }

    /// Picture: formats the preview cannot decode or too large
    /// ones are named instead
    fn emit_image(&mut self) {
        if self.chart_rid.is_some() {
            self.emit_chart();
            return;
        }
        let Some(rel) = self.rels.lookup(self.img_rid.as_deref()).filter(|r| !r.external) else {
            return;
        };
        let part = xml_resolve(&self.part_dir, &rel.target);
        let name = match &self.img_name {
            Some(n) if !n.is_empty() => n.clone(),
            _ => glib::basename(&part).to_vec(),
        };
        let size = self.zip.size(&part).map_or(-1, |s| s as i64);
        let mut image = None;
        if is_shown_image(&part)
            && size > 0
            && size as u64 <= MAX_IMAGE as u64
            && self.image_bytes + size as usize <= MAX_IMAGES_TOTAL
        {
            image = self.zip.read(&part, MAX_IMAGE).ok().and_then(|d| metafile::decodable(&part, d));
        }
        if let Some(data) = &image {
            self.image_bytes += data.len();
        }
        self.start_pending_cell();
        let image = image.map(::glib::Bytes::from_owned);
        self.w.image(image.as_ref(), self.img_width, Some(&name));
    }

    /// Chart: drawn from its values, or named
    fn emit_chart(&mut self) {
        let rid = self.chart_rid.take();
        let Some(rel) = self.rels.lookup(rid.as_deref()).filter(|r| !r.external) else { return };
        let part = xml_resolve(&self.part_dir, &rel.target);
        let zip = self.zip;
        let theme = self.theme.get_or_insert_with(|| {
            let main = main_part_name(zip).unwrap_or_default();
            let part = Rels::of_part(zip, &main).part(xml_dirname(&main), b"/theme");
            pptx_theme_read(zip, part.as_deref())
        });
        let width = if self.img_width > 0.0 { self.img_width } else { 432.0 };
        let height = if self.img_height > 0.0 { self.img_height } else { width * 0.6 };
        let image = chart_read(zip, &part, theme).map(|c| c.to_svg(theme, width, height, 2.0));
        self.image_bytes += image.as_ref().map_or(0, Vec::len);
        let name = self.img_name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| b"Chart".to_vec());
        self.start_pending_cell();
        self.w.image(image.map(::glib::Bytes::from_owned).as_ref(), width, Some(&name));
    }

    fn start_picture_element(&mut self, name: &[u8], attrs: Attrs) {
        match name {
            b"a:blip" if attr(attrs, b"r:embed").is_some() => {
                self.img_rid = attr(attrs, b"r:embed").map(|v| v.to_vec())
            }
            b"v:imagedata" if attr(attrs, b"r:id").is_some() => self.img_rid = attr(attrs, b"r:id").map(|v| v.to_vec()),
            b"v:shape" if self.img_width <= 0.0 => self.img_width = vml_width(attr(attrs, b"style")),
            b"wp:extent" if attr(attrs, b"cx").is_some() => {
                self.img_width = glib::ascii_strtod(attr(attrs, b"cx").unwrap_or_default()).0 / EMU_PER_PT;
                self.img_height = glib::ascii_strtod(attr(attrs, b"cy").unwrap_or_default()).0 / EMU_PER_PT;
            }
            b"c:chart" => self.chart_rid = attr(attrs, b"r:id").map(|v| v.to_vec()),
            b"wp:docPr" => {
                let non_empty = |k: &[u8]| attr(attrs, k).filter(|v| !v.is_empty());
                self.img_name = non_empty(b"descr")
                    .or_else(|| non_empty(b"title"))
                    .or_else(|| attr(attrs, b"name"))
                    .map(|v| v.to_vec());
            }
            _ => {}
        }
    }

    /// Section properties: the page of the first section, the first default
    /// header and footer
    fn start_section_element(&mut self, name: &[u8], attrs: Attrs) {
        let p = &mut self.page;
        if self.sections == 1 && name == b"w:pgSz" {
            p.width = twips_attr(attrs, b"w:w", p.width);
            p.height = twips_attr(attrs, b"w:h", p.height);
            return;
        }
        if self.sections == 1 && name == b"w:pgMar" {
            p.top = twips_attr(attrs, b"w:top", p.top);
            p.bottom = twips_attr(attrs, b"w:bottom", p.bottom);
            p.left = twips_attr(attrs, b"w:left", p.left);
            p.right = twips_attr(attrs, b"w:right", p.right);
            p.header = twips_attr(attrs, b"w:header", p.header);
            p.footer = twips_attr(attrs, b"w:footer", p.footer);
            return;
        }
        let header = name == b"w:headerReference";
        if !header && name != b"w:footerReference" {
            return;
        }
        let rid = attr(attrs, b"r:id");
        let is_default = attr(attrs, b"w:type") == Some(b"default");
        let (slot, slot_default) = if header {
            (&mut self.header_rid, &mut self.header_default)
        } else {
            (&mut self.footer_rid, &mut self.footer_default)
        };
        if let Some(rid) = rid {
            if slot.is_none() || (is_default && !*slot_default) {
                *slot = Some(rid.to_vec());
                *slot_default = is_default;
            }
        }
    }

    /// Properties of the current run, with the styles
    fn run_props(&mut self) -> &DocxRunProps {
        if !self.r_eff_valid {
            self.r_eff = self.styles.run_props(self.p_style.as_deref(), self.r_style.as_deref());
            self.r_eff.merge(&self.r_direct);
            self.r_eff_valid = true;
        }
        &self.r_eff
    }

    /// Writes text in the run's format: Stop once the text is long enough
    fn write_text(&mut self, text: &[u8], math: bool) -> MarkupFlow {
        let p = self.run_props();
        if p.hidden {
            return MarkupFlow::Go;
        }
        let mut run = p.to_run();
        self.start_pending_cell();
        run.link = self.link;
        if math {
            run.italic = true;
            run.vert = self.math_vert;
        }
        self.w.text(text, &run);
        if self.w.length() >= self.max_text {
            self.truncated = true;
            return MarkupFlow::Stop;
        }
        MarkupFlow::Go
    }

    fn start_run(&mut self) {
        self.in_run = true;
        self.r_style = None;
        self.r_direct = DocxRunProps::default();
        self.r_eff_valid = false;
    }
}

fn is_shown_image(path: &[u8]) -> bool {
    const SHOWN: [&[u8]; 11] =
        [b".png", b".jpg", b".jpeg", b".gif", b".bmp", b".tif", b".tiff", b".webp", b".svg", b".emf", b".wmf"];
    path.iter().rposition(|&c| c == b'.').is_some_and(|dot| SHOWN.iter().any(|s| path[dot..].eq_ignore_ascii_case(s)))
}

fn is_skipped_element(name: &[u8]) -> bool {
    const SKIPPED: [&[u8]; 16] = [
        b"mc:Fallback",
        b"w:del",
        b"w:moveFrom",
        b"w:pPrChange",
        b"w:rPrChange",
        b"w:sectPrChange",
        b"w:tblPrChange",
        b"w:trPrChange",
        b"w:tcPrChange",
        b"w:numberingChange",
        b"w:sdtPr",
        b"w:fldData",
        b"w:instrText",
        b"w:footnoteReference",
        b"w:endnoteReference",
        b"w:commentReference",
    ];
    SKIPPED.contains(&name)
}

fn find(s: &[u8], needle: &[u8]) -> Option<usize> {
    s.windows(needle.len()).position(|w| w == needle)
}

/// "width:120pt;height:40pt" of a VML shape
fn vml_width(style: Option<&[u8]>) -> f64 {
    let Some(at) = style.and_then(|s| find(s, b"width:").map(|i| &s[i + 6..])) else {
        return 0.0;
    };
    let (v, read) = glib::ascii_strtod(at);
    let end = &at[read..];
    if end.starts_with(b"in") {
        v * 72.0
    } else if end.starts_with(b"px") {
        v * 0.75
    } else {
        v
    }
}

/// Twips (1/20 point) of an attribute, unsigned; fallback when missing
fn twips_attr(attrs: Attrs, key: &[u8], fallback: f64) -> f64 {
    attr(attrs, key).map_or(fallback, |v| glib::ascii_strtod(v).0.abs() / 20.0)
}

fn val(v: Option<&[u8]>) -> Option<Vec<u8>> {
    v.map(<[u8]>::to_vec)
}

impl MarkupHandler for DocParse<'_> {
    fn start(&mut self, name: &[u8], attrs: Attrs) -> MarkupFlow {
        let d = self;
        if d.skip_depth > 0 {
            d.skip_depth += 1;
            return MarkupFlow::Go;
        }
        if d.drawing_depth > 0 {
            d.drawing_depth += 1;
            d.start_picture_element(name, attrs);
            return MarkupFlow::Go;
        }
        if d.in_sect {
            d.start_section_element(name, attrs);
            return MarkupFlow::Go;
        }
        if is_skipped_element(name) {
            d.skip_depth = 1;
            return MarkupFlow::Go;
        }
        if name == b"w:drawing" || name == b"w:pict" || name == b"w:object" {
            d.drawing_depth = 1;
            d.img_rid = None;
            d.img_name = None;
            d.img_width = 0.0;
            d.img_height = 0.0;
            d.chart_rid = None;
            return MarkupFlow::Go;
        }
        if name == b"w:sectPr" {
            d.in_sect = true;
            d.sections += 1;
            return MarkupFlow::Go;
        }
        if d.in_ppr && d.ppr_skip > 0 {
            d.ppr_skip += 1;
            return MarkupFlow::Go;
        }

        if name == b"w:p" {
            d.start_pending_cell();
            d.p_style = None;
            d.p_direct = DocxParaProps::default();
            d.in_p = true;
            d.link = false;
        } else if d.in_p && !d.in_run && name == b"w:pPr" {
            d.in_ppr = true;
        } else if d.in_ppr {
            if name == b"w:pStyle" {
                d.p_style = val(attr(attrs, b"w:val"));
            } else if name == b"w:rPr" {
                d.ppr_skip = 1; // the paragraph mark
            } else {
                d.p_direct.set_property(name, attrs);
            }
        } else if name == b"w:r" {
            d.start_run();
        } else if d.in_run && name == b"w:rPr" {
            d.in_rpr = true;
        } else if d.in_rpr {
            if name == b"w:rStyle" {
                d.r_style = val(attr(attrs, b"w:val"));
            } else {
                docx_run_property(Some(d.styles), &mut d.r_direct, name, attrs);
            }
            d.r_eff_valid = false;
        } else if name == b"w:t" {
            d.in_text = true;
        } else if name == b"m:t" {
            d.in_math_text = true;
        } else if d.in_p && name == b"m:sup" {
            d.math_vert = 1;
        } else if d.in_p && name == b"m:sub" {
            d.math_vert = -1;
        } else if d.in_p && name == b"m:den" {
            return d.write_text(b"/", true);
        } else if d.in_p && (name == b"w:tab" || name == b"w:ptab") {
            return d.write_text(b"\t", false);
        } else if d.in_p && (name == b"w:br" || name == b"w:cr") {
            match attr(attrs, b"w:type") {
                Some(b"page") => d.w.page_break(),
                None | Some(b"textWrapping") => return d.write_text(LINE_BREAK.as_bytes(), false),
                _ => {}
            }
        } else if d.in_p && name == b"w:noBreakHyphen" {
            return d.write_text(b"-", false);
        } else if d.in_p && name == b"w:sym" {
            if let Some(code) = attr(attrs, b"w:char") {
                let utf8 = glib::unichar_to_utf8(u32::try_from(glib::ascii_strtoull(code, 16).0).unwrap_or(0));
                let text = symbol_text(Some(glib::until_nul(&utf8)), attr(attrs, b"w:font"));
                return d.write_text(glib::until_nul(&text), false);
            }
        } else if d.in_p && name == b"w:hyperlink" {
            d.link = d.rels.lookup(attr(attrs, b"r:id")).is_some_and(|r| r.external);
        } else if name == b"w:tbl" {
            d.start_pending_cell(); // a table nested at the start of a cell
            d.tbl_depth += 1;
            d.w.table_start();
        } else if d.tbl_depth == 1 && name == b"w:tr" {
            d.row_started = false;
            d.row_header = false;
        } else if d.tbl_depth == 1 && name == b"w:tblHeader" {
            d.row_header = attr_on(attrs);
        } else if d.tbl_depth == 1 && name == b"w:tc" {
            d.cell_pending = true;
            d.grid_span = 1;
        } else if d.tbl_depth == 1 && name == b"w:gridSpan" {
            d.grid_span = attr(attrs, b"w:val").map_or(1, |v| glib::ascii_strtoll(v).0.clamp(1, 64) as u32);
        }
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        let d = self;
        if d.skip_depth > 0 {
            d.skip_depth -= 1;
            return MarkupFlow::Go;
        }
        if d.drawing_depth > 0 {
            d.drawing_depth -= 1;
            if d.drawing_depth == 0 && d.in_p {
                d.emit_image();
            }
            return MarkupFlow::Go;
        }
        if d.in_sect {
            d.in_sect = name != b"w:sectPr";
            return MarkupFlow::Go;
        }
        if d.in_ppr && d.ppr_skip > 0 {
            d.ppr_skip -= 1;
            return MarkupFlow::Go;
        }

        match name {
            b"w:p" => {
                if d.in_p {
                    d.end_paragraph();
                }
            }
            b"w:pPr" if d.in_ppr => {
                d.in_ppr = false;
                d.end_paragraph_properties();
            }
            b"w:r" => {
                d.in_run = false;
                d.in_rpr = false;
            }
            b"w:rPr" => d.in_rpr = false,
            b"w:t" => d.in_text = false,
            b"m:t" => d.in_math_text = false,
            b"m:sup" | b"m:sub" => d.math_vert = 0,
            b"w:hyperlink" => d.link = false,
            b"w:tc" if d.tbl_depth == 1 => {
                d.start_pending_cell();
                d.w.cell_end();
            }
            b"w:tr" if d.tbl_depth == 1 => {
                d.w.row_end();
                d.row_started = false;
            }
            b"w:tbl" if d.tbl_depth > 0 => {
                d.w.table_end();
                d.tbl_depth -= 1;
            }
            _ => {}
        }
        MarkupFlow::Go
    }

    fn text(&mut self, text: &[u8], _element: &[u8]) -> MarkupFlow {
        let d = self;
        if d.skip_depth > 0 || d.drawing_depth > 0 || !d.in_p || text.is_empty() {
            return MarkupFlow::Go;
        }
        if d.in_text {
            d.write_text(text, false)
        } else if d.in_math_text {
            d.write_text(text, true)
        } else {
            MarkupFlow::Go
        }
    }
}

/// The text of a header or footer part
#[allow(clippy::too_many_arguments)]
fn read_story(
    zip: &ZipReader,
    part: &[u8],
    styles: &DocxStyles,
    num: &mut DocxNumbering,
    size: f64,
    font: Option<&[u8]>,
    image_bytes: &mut usize,
) -> DocModel {
    let w = DocBuilder::new(font, size);
    let mut d = DocParse::new(zip, part, styles, num, w, MAX_HEADER_TEXT, *image_bytes);
    let _ = zip.read_xml(part, MAX_PART, true, &mut d);
    *image_bytes = d.image_bytes;
    d.w.finish_model()
}

// ---- Document properties (docProps/core.xml) ----

#[derive(Default)]
struct CoreParse {
    field: Option<bool>, // Some(true): dc:title, Some(false): dc:creator
    title: Vec<u8>,
    creator: Vec<u8>,
}

impl MarkupHandler for CoreParse {
    fn start(&mut self, name: &[u8], _attrs: Attrs) -> MarkupFlow {
        self.field = match name {
            b"dc:creator" => Some(false),
            b"dc:title" => Some(true),
            _ => None,
        };
        MarkupFlow::Go
    }

    fn end(&mut self, _name: &[u8]) -> MarkupFlow {
        self.field = None;
        MarkupFlow::Go
    }

    fn text(&mut self, t: &[u8], _element: &[u8]) -> MarkupFlow {
        match self.field {
            Some(true) => self.title.extend_from_slice(t),
            Some(false) => self.creator.extend_from_slice(t),
            None => {}
        }
        MarkupFlow::Go
    }
}

fn stripped_or_null(s: &[u8]) -> Option<Vec<u8>> {
    let s = &s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())];
    Some(glib::strip(s).to_vec()).filter(|t| !t.is_empty())
}

// ---- Entry points ----

/// The preview of a Word document in an archive: its pages, or its text
/// (pages false); size_text, the file's size, goes in the subtitle
pub fn docx_to_preview(
    zip: &ZipReader,
    name: &[u8],
    size_text: Option<&[u8]>,
    max_text: usize,
    pages: bool,
    zoom: f64,
) -> Result<OwnedDoc, ::glib::Error> {
    let Some(main) = main_part_name(zip) else {
        return Err(glib::io_error(::gio::IOErrorEnum::InvalidData, tr("Not a Word document").as_bytes()));
    };
    let dir = xml_dirname(&main).to_vec();
    let rels = Rels::of_part(zip, &main);
    let styles_part = rels.part(&dir, b"/styles").unwrap_or_else(|| xml_resolve(&dir, b"styles.xml"));
    let numbering_part = rels.part(&dir, b"/numbering").unwrap_or_else(|| xml_resolve(&dir, b"numbering.xml"));
    let theme_part = rels.part(&dir, b"/theme");
    let styles = docx_styles_read(zip, Some(&styles_part), theme_part.as_deref());
    let mut num = docx_numbering_read(zip, Some(&numbering_part), Some(&styles));

    // The size and font of normal text: the preview's own size
    let normal = styles.run_props(None, None);
    let size = if normal.size > 0.0 { normal.size } else { 10.0 };

    let w = DocBuilder::new(normal.font.as_deref(), size);
    let mut d = DocParse::new(zip, &main, &styles, &mut num, w, max_text, 0);
    zip.read_xml(&main, MAX_XML, false, &mut d)?;
    let body = d.w.finish_model();
    let (doc_rels, header_rid, footer_rid, page, truncated) = (
        std::mem::replace(&mut d.rels, Rels { list: Vec::new(), order: StrHashOrder::new() }),
        d.header_rid.take(),
        d.footer_rid.take(),
        d.page,
        d.truncated,
    );
    let mut image_bytes = d.image_bytes;
    drop(d);
    let mut story = |rid: &Option<Vec<u8>>| match doc_rels.lookup(rid.as_deref()).filter(|r| !r.external) {
        Some(r) => Some(read_story(
            zip,
            &xml_resolve(&dir, &r.target),
            &styles,
            &mut num,
            size,
            normal.font.as_deref(),
            &mut image_bytes,
        )),
        None => None,
    };
    let header = story(&header_rid);
    let footer = story(&footer_rid);

    let mut cp = CoreParse::default();
    let _ = zip.read_xml(b"docProps/core.xml", MAX_PART, true, &mut cp);
    let title = stripped_or_null(&cp.title);
    let author = stripped_or_null(&cp.creator);
    let mut subtitle = tr("Word document").into_bytes();
    if let Some(a) = &author {
        subtitle.extend_from_slice(" · ".as_bytes());
        subtitle.extend_from_slice(a);
    }
    if let Some(s) = size_text {
        subtitle.extend_from_slice(" · ".as_bytes());
        subtitle.extend_from_slice(s);
    }
    let title = title.as_deref().unwrap_or(name);
    let note = truncated.then(|| tr("Document truncated: only the beginning is shown."));
    Ok(doc_pages_or_text(
        pages,
        title,
        Some(&subtitle),
        &page,
        header.as_ref(),
        &body,
        footer.as_ref(),
        note.as_ref().map(|n| n.as_bytes()),
        zoom,
    ))
}

/// The preview of a Word document file (see docx_to_preview())
pub fn docx_file_preview(
    path: &[u8],
    name: &[u8],
    size_text: Option<&[u8]>,
    max_text: usize,
    pages: bool,
    zoom: f64,
) -> Result<OwnedDoc, ::glib::Error> {
    let zip = ZipReader::open(path)?;
    docx_to_preview(&zip, name, size_text, max_text, pages, zoom)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vml_widths() {
        assert_eq!(vml_width(Some(b"width:120pt;height:4pt")), 120.0);
        assert_eq!(vml_width(Some(b"position:absolute;width:2in")), 144.0);
        assert_eq!(vml_width(Some(b"width:100px")), 75.0);
        assert_eq!(vml_width(None), 0.0);
    }

    #[test]
    fn shown_images() {
        assert!(is_shown_image(b"word/media/a.PNG"));
        assert!(is_shown_image(b"word/media/a.emf"));
        assert!(!is_shown_image(b"word/media/a.pdf"));
        assert!(!is_shown_image(b"word/media/png"));
    }
}
