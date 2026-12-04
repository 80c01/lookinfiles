//! Word documents (.docx) shown like Word (src/office/docx.h): the parts are
//! parsed into a doc_writer; docx_styles.c (styles, numbering) stays in C.

use crate::capi::preview_doc::PreviewDoc;
use crate::formats::zip_reader::{zip_reader_free, zip_reader_get_size, zip_reader_has, zip_reader_open, zip_reader_read, ZipReader};
use crate::formats::zip_xml::{zip_xml_dirname, zip_xml_parse, zip_xml_resolve, zip_xml_stop};
use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, GHashTable, GMarkupParser, Gboolean};
use crate::office::doc_writer::{
    doc_model_free, doc_page_setup_init, doc_writer_cell_end, doc_writer_cell_start, doc_writer_end_paragraph, doc_writer_finish_model, doc_writer_free, doc_writer_image, doc_writer_length, doc_writer_new, doc_writer_page_break, doc_writer_row_end, doc_writer_row_start, doc_writer_table_end, doc_writer_table_start, doc_writer_text, DocModel, DocPageSetup, DocPara, DocRun, DocWriter,
};
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::ptr::{null, null_mut};

const MAX_XML: usize = 64 * 1024 * 1024; // DOCX_MAX_XML
const MAX_PART: usize = 16 * 1024 * 1024; // relationships, headers, properties
const MAX_IMAGE: usize = 16 * 1024 * 1024; // one embedded image
const MAX_IMAGES_TOTAL: usize = 48 * 1024 * 1024; // all embedded images
const MAX_HEADER_TEXT: usize = 4096;
const EMU_PER_PT: f64 = 12700.0;
const LINE_BREAK: &str = "\u{2028}"; // a new line in the same paragraph
const IO_ERROR_INVALID_DATA: c_int = 35;
// DocxParaProps.set
const PP_NUM: c_uint = 1 << 6;
const PP_LEVEL: c_uint = 1 << 7;

/// DocxRunProps (docx_styles.h)
#[repr(C)]
struct DocxRunProps {
    set: c_uint,
    bold: Gboolean,
    italic: Gboolean,
    underline: Gboolean,
    strike: Gboolean,
    caps: Gboolean,
    hidden: Gboolean,
    vert: c_int,
    size: f64,
    color: u32,
    highlight: u32,
    font: *mut c_char,
}

/// DocxParaProps (docx_styles.h)
#[repr(C)]
struct DocxParaProps {
    set: c_uint,
    align: c_int,
    left: f64,
    right: f64,
    first: f64,
    before: f64,
    after: f64,
    num_id: c_int,
    ilvl: c_int,
    page_break_before: Gboolean,
    outline: c_int,
}

/// A zeroed C struct (memset 0)
fn zeroed<T>() -> T {
    // SAFETY: only used for the plain C structs above and DocRun / DocPara
    // (integers, doubles and pointers: all zero is valid)
    unsafe { std::mem::zeroed() }
}

type Names = *mut *const c_char;

extern "C" {
    fn docx_run_props_clear(p: *mut DocxRunProps);
    fn docx_run_props_merge(dst: *mut DocxRunProps, src: *const DocxRunProps);
    fn docx_para_props_merge(dst: *mut DocxParaProps, src: *const DocxParaProps);
    fn docx_run_props_to_run(p: *const DocxRunProps, run: *mut DocRun);
    fn docx_para_props_to_para(p: *const DocxParaProps, para: *mut DocPara);
    fn docx_styles_read(zip: *mut c_void, styles_part: *const c_char, theme_part: *const c_char) -> *mut c_void;
    fn docx_styles_free(styles: *mut c_void);
    fn docx_run_property(styles: *const c_void, p: *mut DocxRunProps, name: *const c_char, names: Names, values: Names) -> Gboolean;
    fn docx_para_property(p: *mut DocxParaProps, name: *const c_char, names: Names, values: Names) -> Gboolean;
    fn docx_styles_para(styles: *const c_void, para_style: *const c_char, out: *mut DocxParaProps);
    fn docx_styles_run(styles: *const c_void, para_style: *const c_char, run_style: *const c_char, out: *mut DocxRunProps);
    fn docx_numbering_read(zip: *mut c_void, part: *const c_char, styles: *const c_void) -> *mut c_void;
    fn docx_numbering_free(num: *mut c_void);
    fn docx_numbering_label(num: *mut c_void, num_id: c_int, ilvl: c_int, para: *mut DocxParaProps, label_run: *mut DocxRunProps) -> *mut c_char;
    fn doc_pages_or_text(pages: Gboolean, title: *const c_char, subtitle: *const c_char, setup: *const DocPageSetup, header: *const DocModel, body: *const DocModel, footer: *const DocModel, note: *const c_char, zoom: f64) -> *mut PreviewDoc;
    fn preview_symbol_text(text: *const c_char, font: *const c_char) -> *mut c_char;
    fn g_unichar_to_utf8(c: u32, out: *mut c_char) -> c_int;
    fn g_bytes_get_size(bytes: *mut c_void) -> usize;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_propagate_error(dest: *mut *mut c_void, src: *mut c_void);
}

/// Attribute key of an element (exact name, prefix included)
unsafe fn attr<'a>(names: Names, values: Names, key: &[u8]) -> Option<&'a [u8]> {
    let mut i = 0;
    while !(*names.add(i)).is_null() {
        if cstr(*names.add(i)) == Some(key) {
            return cstr(*values.add(i));
        }
        i += 1;
    }
    None
}

unsafe fn attr_on(names: Names, values: Names) -> bool {
    attr(names, values, b"w:val").map_or(true, |v| !(v == b"0" || v == b"false" || v == b"off"))
}

fn take(p: *mut c_char) -> Vec<u8> {
    // SAFETY: a new string or NULL
    unsafe { glib::take(p).unwrap_or_default() }
}

fn resolve(dir: &[u8], target: &[u8]) -> Vec<u8> {
    let (d, t) = (cstring(dir), cstring(target));
    // SAFETY: C strings
    take(unsafe { zip_xml_resolve(d.as_ptr(), t.as_ptr()) })
}

fn dirname(part: &[u8]) -> Vec<u8> {
    let p = cstring(part);
    // SAFETY: a C string
    take(unsafe { zip_xml_dirname(p.as_ptr()) })
}

fn opt_ptr(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(null(), |s| s.as_ptr())
}

// ---- Relationships (_rels/<part>.rels) ----

struct Rel {
    kind: Option<Vec<u8>>,
    target: Vec<u8>,
    external: bool,
}

unsafe extern "C" fn rel_free(data: *mut c_void) {
    drop(Box::from_raw(data.cast::<Rel>()));
}

unsafe extern "C" fn rels_start(_ctx: *mut c_void, name: *const c_char, names: Names, values: Names, data: *mut c_void, _error: *mut *mut c_void) {
    if cstr(name) != Some(b"Relationship") {
        return;
    }
    let (Some(id), Some(target)) = (attr(names, values, b"Id"), attr(names, values, b"Target")) else {
        return;
    };
    let rel = Rel { kind: attr(names, values, b"Type").map(|t| t.to_vec()), target: target.to_vec(), external: attr(names, values, b"TargetMode") == Some(b"External") };
    glib::g_hash_table_replace(data.cast(), glib::strdup(id).cast(), Box::into_raw(Box::new(rel)).cast());
}

static RELS_PARSER: GMarkupParser = GMarkupParser { start_element: Some(rels_start), ..GMarkupParser::NONE };

unsafe fn rels_new() -> *mut GHashTable {
    glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(rel_free))
}

unsafe fn parse_rels(zip: *mut ZipReader, rels_name: &[u8], rels: *mut GHashTable) {
    let n = cstring(rels_name);
    zip_xml_parse(zip.cast(), n.as_ptr(), MAX_PART, 1, &RELS_PARSER, rels.cast(), null_mut());
}

/// Relationships of a part (empty table if it has none)
unsafe fn read_rels(zip: *mut ZipReader, part: &[u8]) -> *mut GHashTable {
    let rels = rels_new();
    let dir = dirname(part);
    let base = glib::basename(part);
    let name = if dir.is_empty() { [&b"_rels/"[..], base, b".rels"].concat() } else { [&dir[..], b"/_rels/", base, b".rels"].concat() };
    parse_rels(zip, &name, rels);
    rels
}

unsafe fn rel_lookup<'a>(rels: *mut GHashTable, id: Option<&[u8]>) -> Option<&'a Rel> {
    let id = cstring(id?);
    glib::g_hash_table_lookup(rels, id.as_ptr().cast()).cast::<Rel>().as_ref()
}

/// Target part of the first internal relationship of this type ("/styles")
unsafe fn rel_part(rels: *mut GHashTable, dir: &[u8], type_suffix: &[u8]) -> Option<Vec<u8>> {
    for (_, v) in glib::hash_table_pairs(rels) {
        let r = &*v.cast::<Rel>();
        if !r.external && r.kind.as_ref().is_some_and(|k| k.ends_with(type_suffix)) {
            return Some(resolve(dir, &r.target));
        }
    }
    None
}

unsafe fn has(zip: *mut ZipReader, name: &[u8]) -> bool {
    let n = cstring(name);
    zip_reader_has(zip, n.as_ptr()) != 0
}

/// Main document part named by the package relationships
unsafe fn main_part_name(zip: *mut ZipReader) -> Option<Vec<u8>> {
    let rels = rels_new();
    parse_rels(zip, b"_rels/.rels", rels);
    let main = rel_part(rels, b"", b"/officeDocument");
    glib::g_hash_table_destroy(rels);
    match main {
        Some(m) if has(zip, &m) => Some(m),
        _ => has(zip, b"word/document.xml").then(|| b"word/document.xml".to_vec()),
    }
}

/// # Safety
/// `zip` is a ZipReader.
#[no_mangle]
pub unsafe extern "C" fn docx_is_document(zip: *mut ZipReader) -> Gboolean {
    main_part_name(zip).is_some() as Gboolean
}

// ---- Document, headers and footers ----

struct DocParse {
    zip: *mut ZipReader,
    part_dir: Vec<u8>,     // directory of the part ("word")
    rels: *mut GHashTable, // of the part
    styles: *mut c_void,
    num: *mut c_void,
    w: *mut DocWriter,
    max_text: usize,
    truncated: bool,
    image_bytes: *mut usize,

    skip_depth: c_int,    // > 0 inside an ignored element
    drawing_depth: c_int, // > 0 inside a picture
    img_rid: Option<Vec<u8>>,
    img_name: Option<Vec<u8>>,
    img_width: f64, // points

    // Paragraph
    in_p: bool,
    in_ppr: bool,
    ppr_skip: c_int, // > 0 inside the paragraph mark's rPr or a section
    p_style: Option<CString>,
    p_direct: DocxParaProps,

    // Run
    in_run: bool,
    in_rpr: bool,
    r_style: Option<CString>,
    r_direct: DocxRunProps,
    r_eff: DocxRunProps,
    r_eff_valid: bool,
    in_text: bool,
    in_math_text: bool,
    math_vert: c_int,
    link: bool,

    // Tables
    tbl_depth: c_int,
    row_started: bool,
    row_header: bool,
    cell_pending: bool, // w:tc seen, cell not started (its span may follow)
    grid_span: c_uint,

    // Section: first header and footer
    in_sect: bool,
    header_rid: Option<Vec<u8>>,
    header_default: bool,
    footer_rid: Option<Vec<u8>>,
    footer_default: bool,
    sections: c_uint, // w:sectPr seen
    page: DocPageSetup, // of the first section
}

impl DocParse {
    unsafe fn new(zip: *mut ZipReader, part: &[u8], styles: *mut c_void, num: *mut c_void, w: *mut DocWriter, max_text: usize, image_bytes: *mut usize) -> DocParse {
        let mut page: DocPageSetup = zeroed();
        doc_page_setup_init(&mut page);
        DocParse {
            zip,
            part_dir: dirname(part),
            rels: read_rels(zip, part),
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
            in_p: false,
            in_ppr: false,
            ppr_skip: 0,
            p_style: None,
            p_direct: zeroed(),
            in_run: false,
            in_rpr: false,
            r_style: None,
            r_direct: zeroed(),
            r_eff: zeroed(),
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
            page,
        }
    }
}

impl Drop for DocParse {
    fn drop(&mut self) {
        // SAFETY: the table and the props are ours
        unsafe {
            glib::g_hash_table_destroy(self.rels);
            docx_run_props_clear(&mut self.r_direct);
            docx_run_props_clear(&mut self.r_eff);
        }
    }
}

unsafe fn start_pending_cell(d: &mut DocParse) {
    if d.tbl_depth != 1 || !d.cell_pending {
        return;
    }
    if !d.row_started {
        doc_writer_row_start(d.w, d.row_header as Gboolean);
        d.row_started = true;
    }
    doc_writer_cell_start(d.w, d.grid_span);
    d.cell_pending = false;
}

/// Paragraph properties are known: a page break before it
unsafe fn end_paragraph_properties(d: &mut DocParse) {
    let mut eff: DocxParaProps = zeroed();
    docx_styles_para(d.styles, opt_ptr(&d.p_style), &mut eff);
    docx_para_props_merge(&mut eff, &d.p_direct);
    if eff.page_break_before != 0 {
        doc_writer_page_break(d.w);
    }
}

unsafe fn end_paragraph(d: &mut DocParse) {
    d.in_p = false;
    let mut eff: DocxParaProps = zeroed();
    docx_styles_para(d.styles, opt_ptr(&d.p_style), &mut eff);
    let num_id = if d.p_direct.set & PP_NUM != 0 { d.p_direct.num_id } else { eff.num_id };
    let ilvl = if d.p_direct.set & PP_LEVEL != 0 { d.p_direct.ilvl } else { eff.ilvl };
    let mut label_props: DocxRunProps = zeroed();
    docx_styles_run(d.styles, opt_ptr(&d.p_style), null(), &mut label_props);
    let label = if num_id > 0 { docx_numbering_label(d.num, num_id, ilvl, &mut eff, &mut label_props) } else { null_mut() };
    docx_para_props_merge(&mut eff, &d.p_direct);
    let mut para: DocPara = zeroed();
    docx_para_props_to_para(&eff, &mut para);
    let mut label_run: DocRun = zeroed();
    docx_run_props_to_run(&label_props, &mut label_run);
    label_run.underline = 0;
    label_run.strike = 0;
    doc_writer_end_paragraph(d.w, &para, label, &label_run);
    glib::g_free(label.cast());
    docx_run_props_clear(&mut label_props);
    d.p_style = None;
    d.p_direct = zeroed();
}

fn is_shown_image(path: &[u8]) -> bool {
    const SHOWN: [&[u8]; 9] = [b".png", b".jpg", b".jpeg", b".gif", b".bmp", b".tif", b".tiff", b".webp", b".svg"];
    path.iter().rposition(|&c| c == b'.').is_some_and(|dot| SHOWN.iter().any(|s| path[dot..].eq_ignore_ascii_case(s)))
}

/// Picture: formats the preview cannot decode (EMF, WMF...) or too large
/// ones are named instead
unsafe fn emit_image(d: &mut DocParse) {
    let Some(rel) = rel_lookup(d.rels, d.img_rid.as_deref()).filter(|r| !r.external) else {
        return;
    };
    let part = resolve(&d.part_dir, &rel.target);
    let name = match &d.img_name {
        Some(n) if !n.is_empty() => n.clone(),
        _ => glib::basename(&part).to_vec(),
    };
    let cpart = cstring(&part);
    let size = zip_reader_get_size(d.zip, cpart.as_ptr());
    let mut bytes = null_mut();
    if is_shown_image(&part) && size > 0 && size as u64 <= MAX_IMAGE as u64 && *d.image_bytes + size as usize <= MAX_IMAGES_TOTAL {
        bytes = zip_reader_read(d.zip, cpart.as_ptr(), MAX_IMAGE, null_mut());
    }
    if !bytes.is_null() {
        *d.image_bytes += g_bytes_get_size(bytes);
    }
    start_pending_cell(d);
    let cname = cstring(&name);
    doc_writer_image(d.w, bytes, d.img_width, cname.as_ptr());
    if !bytes.is_null() {
        g_bytes_unref(bytes);
    }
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

unsafe fn start_picture_element(d: &mut DocParse, name: &[u8], names: Names, values: Names) {
    match name {
        b"a:blip" if attr(names, values, b"r:embed").is_some() => d.img_rid = attr(names, values, b"r:embed").map(|v| v.to_vec()),
        b"v:imagedata" if attr(names, values, b"r:id").is_some() => d.img_rid = attr(names, values, b"r:id").map(|v| v.to_vec()),
        b"v:shape" if d.img_width <= 0.0 => d.img_width = vml_width(attr(names, values, b"style")),
        b"wp:extent" if attr(names, values, b"cx").is_some() => d.img_width = glib::ascii_strtod(attr(names, values, b"cx").unwrap_or_default()).0 / EMU_PER_PT,
        b"wp:docPr" => {
            let non_empty = |k: &[u8]| attr(names, values, k).filter(|v| !v.is_empty());
            d.img_name = non_empty(b"descr").or_else(|| non_empty(b"title")).or_else(|| attr(names, values, b"name")).map(|v| v.to_vec());
        }
        _ => {}
    }
}

/// Twips (1/20 point) of an attribute, unsigned; fallback when missing
unsafe fn twips_attr(names: Names, values: Names, key: &[u8], fallback: f64) -> f64 {
    attr(names, values, key).map_or(fallback, |v| glib::ascii_strtod(v).0.abs() / 20.0)
}

/// Section properties: the page of the first section, the first default
/// header and footer
unsafe fn start_section_element(d: &mut DocParse, name: &[u8], names: Names, values: Names) {
    let p = &mut d.page;
    if d.sections == 1 && name == b"w:pgSz" {
        p.width = twips_attr(names, values, b"w:w", p.width);
        p.height = twips_attr(names, values, b"w:h", p.height);
        return;
    }
    if d.sections == 1 && name == b"w:pgMar" {
        p.top = twips_attr(names, values, b"w:top", p.top);
        p.bottom = twips_attr(names, values, b"w:bottom", p.bottom);
        p.left = twips_attr(names, values, b"w:left", p.left);
        p.right = twips_attr(names, values, b"w:right", p.right);
        p.header = twips_attr(names, values, b"w:header", p.header);
        p.footer = twips_attr(names, values, b"w:footer", p.footer);
        return;
    }
    let header = name == b"w:headerReference";
    if !header && name != b"w:footerReference" {
        return;
    }
    let rid = attr(names, values, b"r:id");
    let is_default = attr(names, values, b"w:type") == Some(b"default");
    let (slot, slot_default) = if header { (&mut d.header_rid, &mut d.header_default) } else { (&mut d.footer_rid, &mut d.footer_default) };
    if let Some(rid) = rid {
        if slot.is_none() || (is_default && !*slot_default) {
            *slot = Some(rid.to_vec());
            *slot_default = is_default;
        }
    }
}

/// Properties of the current run, with the styles
unsafe fn run_props(d: &mut DocParse) -> *const DocxRunProps {
    if !d.r_eff_valid {
        docx_run_props_clear(&mut d.r_eff);
        docx_styles_run(d.styles, opt_ptr(&d.p_style), opt_ptr(&d.r_style), &mut d.r_eff);
        docx_run_props_merge(&mut d.r_eff, &d.r_direct);
        d.r_eff_valid = true;
    }
    &d.r_eff
}

unsafe fn write_text(d: &mut DocParse, text: *const c_char, len: isize, math: bool, error: *mut *mut c_void) {
    let p = run_props(d);
    if (*p).hidden != 0 {
        return;
    }
    start_pending_cell(d);
    let mut run: DocRun = zeroed();
    docx_run_props_to_run(p, &mut run);
    run.link = d.link as Gboolean;
    if math {
        run.italic = 1;
        run.vert = d.math_vert;
    }
    doc_writer_text(d.w, text, len, &run);
    if doc_writer_length(d.w) >= d.max_text {
        d.truncated = true;
        zip_xml_stop(error);
    }
}

unsafe fn write_str(d: &mut DocParse, text: &str, error: *mut *mut c_void) {
    write_text(d, text.as_ptr().cast(), text.len() as isize, false, error);
}

unsafe fn start_run(d: &mut DocParse) {
    d.in_run = true;
    d.r_style = None;
    docx_run_props_clear(&mut d.r_direct);
    d.r_eff_valid = false;
}

fn val(v: Option<&[u8]>) -> Option<CString> {
    v.map(cstring)
}

unsafe extern "C" fn doc_start(_ctx: *mut c_void, cname: *const c_char, names: Names, values: Names, data: *mut c_void, error: *mut *mut c_void) {
    let d = &mut *data.cast::<DocParse>();
    let name = cstr(cname).unwrap_or_default();
    if d.skip_depth > 0 {
        d.skip_depth += 1;
        return;
    }
    if d.drawing_depth > 0 {
        d.drawing_depth += 1;
        start_picture_element(d, name, names, values);
        return;
    }
    if d.in_sect {
        start_section_element(d, name, names, values);
        return;
    }
    if is_skipped_element(name) {
        d.skip_depth = 1;
        return;
    }
    if name == b"w:drawing" || name == b"w:pict" || name == b"w:object" {
        d.drawing_depth = 1;
        d.img_rid = None;
        d.img_name = None;
        d.img_width = 0.0;
        return;
    }
    if name == b"w:sectPr" {
        d.in_sect = true;
        d.sections += 1;
        return;
    }
    if d.in_ppr && d.ppr_skip > 0 {
        d.ppr_skip += 1;
        return;
    }

    if name == b"w:p" {
        start_pending_cell(d);
        d.p_style = None;
        d.p_direct = zeroed();
        d.in_p = true;
        d.link = false;
    } else if d.in_p && !d.in_run && name == b"w:pPr" {
        d.in_ppr = true;
    } else if d.in_ppr {
        if name == b"w:pStyle" {
            d.p_style = val(attr(names, values, b"w:val"));
        } else if name == b"w:rPr" {
            d.ppr_skip = 1; // the paragraph mark
        } else {
            docx_para_property(&mut d.p_direct, cname, names, values);
        }
    } else if name == b"w:r" {
        start_run(d);
    } else if d.in_run && name == b"w:rPr" {
        d.in_rpr = true;
    } else if d.in_rpr {
        if name == b"w:rStyle" {
            d.r_style = val(attr(names, values, b"w:val"));
        } else {
            docx_run_property(d.styles, &mut d.r_direct, cname, names, values);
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
        write_text(d, c"/".as_ptr(), 1, true, error);
    } else if d.in_p && (name == b"w:tab" || name == b"w:ptab") {
        write_str(d, "\t", error);
    } else if d.in_p && (name == b"w:br" || name == b"w:cr") {
        match attr(names, values, b"w:type") {
            Some(b"page") => doc_writer_page_break(d.w),
            None | Some(b"textWrapping") => write_str(d, LINE_BREAK, error),
            _ => {}
        }
    } else if d.in_p && name == b"w:noBreakHyphen" {
        write_str(d, "-", error);
    } else if d.in_p && name == b"w:sym" {
        if let Some(code) = attr(names, values, b"w:char") {
            let mut utf8 = [0 as c_char; 8];
            g_unichar_to_utf8(glib::ascii_strtoull(code, 16).0 as u32, utf8.as_mut_ptr());
            let font = val(attr(names, values, b"w:font"));
            let text = preview_symbol_text(utf8.as_ptr(), opt_ptr(&font));
            write_text(d, text, -1, false, error);
            glib::g_free(text.cast());
        }
    } else if d.in_p && name == b"w:hyperlink" {
        d.link = rel_lookup(d.rels, attr(names, values, b"r:id")).is_some_and(|r| r.external);
    } else if name == b"w:tbl" {
        start_pending_cell(d); // a table nested at the start of a cell
        d.tbl_depth += 1;
        doc_writer_table_start(d.w);
    } else if d.tbl_depth == 1 && name == b"w:tr" {
        d.row_started = false;
        d.row_header = false;
    } else if d.tbl_depth == 1 && name == b"w:tblHeader" {
        d.row_header = attr_on(names, values);
    } else if d.tbl_depth == 1 && name == b"w:tc" {
        d.cell_pending = true;
        d.grid_span = 1;
    } else if d.tbl_depth == 1 && name == b"w:gridSpan" {
        d.grid_span = attr(names, values, b"w:val").map_or(1, |v| glib::ascii_strtoll(v).0.clamp(1, 64) as c_uint);
    }
}

unsafe extern "C" fn doc_end(_ctx: *mut c_void, cname: *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let d = &mut *data.cast::<DocParse>();
    let name = cstr(cname).unwrap_or_default();
    if d.skip_depth > 0 {
        d.skip_depth -= 1;
        return;
    }
    if d.drawing_depth > 0 {
        d.drawing_depth -= 1;
        if d.drawing_depth == 0 && d.in_p {
            emit_image(d);
        }
        return;
    }
    if d.in_sect {
        d.in_sect = name != b"w:sectPr";
        return;
    }
    if d.in_ppr && d.ppr_skip > 0 {
        d.ppr_skip -= 1;
        return;
    }

    match name {
        b"w:p" => {
            if d.in_p {
                end_paragraph(d);
            }
        }
        b"w:pPr" if d.in_ppr => {
            d.in_ppr = false;
            end_paragraph_properties(d);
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
            start_pending_cell(d);
            doc_writer_cell_end(d.w);
        }
        b"w:tr" if d.tbl_depth == 1 => {
            doc_writer_row_end(d.w);
            d.row_started = false;
        }
        b"w:tbl" if d.tbl_depth > 0 => {
            doc_writer_table_end(d.w);
            d.tbl_depth -= 1;
        }
        _ => {}
    }
}

unsafe extern "C" fn doc_text(_ctx: *mut c_void, text: *const c_char, len: usize, data: *mut c_void, error: *mut *mut c_void) {
    let d = &mut *data.cast::<DocParse>();
    if d.skip_depth > 0 || d.drawing_depth > 0 || !d.in_p || len == 0 {
        return;
    }
    if d.in_text {
        write_text(d, text, len as isize, false, error);
    } else if d.in_math_text {
        write_text(d, text, len as isize, true, error);
    }
}

static DOC_PARSER: GMarkupParser = GMarkupParser { start_element: Some(doc_start), end_element: Some(doc_end), text: Some(doc_text), ..GMarkupParser::NONE };

/// Parse a part into the writer; FALSE with error on malformed XML
unsafe fn parse_story(d: &mut DocParse, part: &[u8], max_size: usize, optional: bool, error: *mut *mut c_void) -> bool {
    let p = cstring(part);
    zip_xml_parse(d.zip.cast(), p.as_ptr(), max_size, optional as Gboolean, &DOC_PARSER, (d as *mut DocParse).cast(), error) != 0
}

/// The text of a header or footer part
unsafe fn read_story(zip: *mut ZipReader, part: &[u8], styles: *mut c_void, num: *mut c_void, size: f64, font: *const c_char, image_bytes: *mut usize) -> *mut DocModel {
    let w = doc_writer_new(font, size);
    let mut d = DocParse::new(zip, part, styles, num, w, MAX_HEADER_TEXT, image_bytes);
    parse_story(&mut d, part, MAX_PART, true, null_mut());
    drop(d);
    doc_writer_finish_model(w)
}

// ---- Document properties (docProps/core.xml) ----

#[derive(Default)]
struct CoreParse {
    field: Option<bool>, // Some(true): dc:title, Some(false): dc:creator
    title: Vec<u8>,
    creator: Vec<u8>,
}

unsafe extern "C" fn core_start(_ctx: *mut c_void, name: *const c_char, _names: Names, _values: Names, data: *mut c_void, _error: *mut *mut c_void) {
    let cp = &mut *data.cast::<CoreParse>();
    cp.field = match cstr(name) {
        Some(b"dc:creator") => Some(false),
        Some(b"dc:title") => Some(true),
        _ => None,
    };
}

unsafe extern "C" fn core_end(_ctx: *mut c_void, _name: *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    (*data.cast::<CoreParse>()).field = None;
}

unsafe extern "C" fn core_text(_ctx: *mut c_void, text: *const c_char, len: usize, data: *mut c_void, _error: *mut *mut c_void) {
    let cp = &mut *data.cast::<CoreParse>();
    let t = std::slice::from_raw_parts(text.cast::<u8>(), len);
    match cp.field {
        Some(true) => cp.title.extend_from_slice(t),
        Some(false) => cp.creator.extend_from_slice(t),
        None => {}
    }
}

static CORE_PARSER: GMarkupParser = GMarkupParser { start_element: Some(core_start), end_element: Some(core_end), text: Some(core_text), ..GMarkupParser::NONE };

fn stripped_or_null(s: &[u8]) -> Option<Vec<u8>> {
    let s = &s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())];
    Some(glib::strip(s).to_vec()).filter(|t| !t.is_empty())
}

// ---- Entry points ----

/// # Safety
/// `zip` is a ZipReader; `name` and `size_text` NULL or C strings; `error`
/// NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn docx_to_preview(zip: *mut ZipReader, name: *const c_char, size_text: *const c_char, max_text: usize, pages: Gboolean, zoom: f64, error: *mut *mut c_void) -> *mut PreviewDoc {
    if zip.is_null() {
        glib::return_if_fail_warning(c"docx_to_preview", c"zip != NULL");
        return null_mut();
    }
    let Some(main) = main_part_name(zip) else {
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, tr("Not a Word document").as_ptr());
        return null_mut();
    };
    let dir = dirname(&main);
    let rels = read_rels(zip, &main);
    let styles_part = rel_part(rels, &dir, b"/styles").unwrap_or_else(|| resolve(&dir, b"styles.xml"));
    let numbering_part = rel_part(rels, &dir, b"/numbering").unwrap_or_else(|| resolve(&dir, b"numbering.xml"));
    let theme_part = rel_part(rels, &dir, b"/theme").map(|t| cstring(&t));
    let sp = cstring(&styles_part);
    let styles = docx_styles_read(zip.cast(), sp.as_ptr(), opt_ptr(&theme_part));
    let np = cstring(&numbering_part);
    let num = docx_numbering_read(zip.cast(), np.as_ptr(), styles);

    // The size and font of normal text: the preview's own size
    let mut normal: DocxRunProps = zeroed();
    docx_styles_run(styles, null(), null(), &mut normal);
    let size = if normal.size > 0.0 { normal.size } else { 10.0 };

    let mut image_bytes: usize = 0;
    let mut w = doc_writer_new(normal.font, size);
    let image_bytes: *mut usize = &mut image_bytes;
    let mut d = DocParse::new(zip, &main, styles, num, w, max_text, image_bytes);
    let mut doc = null_mut();
    let mut err: *mut c_void = null_mut();
    if parse_story(&mut d, &main, MAX_XML, false, &mut err) {
        let body = doc_writer_finish_model(w);
        w = null_mut();
        let story = |rid: &Option<Vec<u8>>| match rel_lookup(d.rels, rid.as_deref()).filter(|r| !r.external) {
            Some(r) => read_story(zip, &resolve(&dir, &r.target), styles, num, size, normal.font, image_bytes),
            None => null_mut(),
        };
        let header = story(&d.header_rid);
        let footer = story(&d.footer_rid);

        let mut cp = CoreParse::default();
        zip_xml_parse(zip.cast(), c"docProps/core.xml".as_ptr(), MAX_PART, 1, &CORE_PARSER, (&mut cp as *mut CoreParse).cast(), null_mut());
        let title = stripped_or_null(&cp.title);
        let author = stripped_or_null(&cp.creator);
        let mut subtitle = tr("Word document").into_bytes();
        if let Some(a) = &author {
            subtitle.extend_from_slice(" · ".as_bytes());
            subtitle.extend_from_slice(a);
        }
        if let Some(s) = cstr(size_text) {
            subtitle.extend_from_slice(" · ".as_bytes());
            subtitle.extend_from_slice(s);
        }
        let title = cstring(title.as_deref().or(cstr(name)).unwrap_or_default());
        let subtitle = cstring(&subtitle);
        let note = d.truncated.then(|| tr("Document truncated: only the beginning is shown."));
        doc = doc_pages_or_text(pages, title.as_ptr(), subtitle.as_ptr(), &d.page, header, body, footer, opt_ptr(&note), zoom);
        doc_model_free(body);
        doc_model_free(header);
        doc_model_free(footer);
    } else {
        g_propagate_error(error, err);
    }
    if !w.is_null() {
        doc_writer_free(w);
    }
    drop(d);
    docx_run_props_clear(&mut normal);
    docx_numbering_free(num);
    docx_styles_free(styles);
    glib::g_hash_table_destroy(rels);
    doc
}

/// # Safety
/// `path` is a C string; the rest as docx_to_preview().
#[no_mangle]
pub unsafe extern "C" fn docx_file_preview(path: *const c_char, name: *const c_char, size_text: *const c_char, max_text: usize, pages: Gboolean, zoom: f64, error: *mut *mut c_void) -> *mut PreviewDoc {
    let zip = zip_reader_open(path, error.cast());
    if zip.is_null() {
        return null_mut();
    }
    let doc = docx_to_preview(zip, name, size_text, max_text, pages, zoom, error);
    zip_reader_free(zip);
    doc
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
        assert!(!is_shown_image(b"word/media/a.emf"));
        assert!(!is_shown_image(b"word/media/png"));
    }
}
