//! docx and docx_styles: Word documents as styled previews.

use crate::support::garray::items;
use crate::support::preview_doc::Doc;
use crate::support::zip_builder::ZipBuilder;
use crate::support::{borrowed, cstr, owned, CStrv, Suite};
use glib::ffi::{g_bytes_get_size, g_bytes_unref, g_error_free, GError};
use lookin::formats::zip_reader::{zip_reader_free, zip_reader_new_from_bytes, ZipReader};
use lookin::office::docx::{docx_file_preview, docx_is_document, docx_to_preview};
use lookin::office::docx_styles::{
    docx_numbering_free, docx_numbering_label, docx_numbering_read, docx_para_property, docx_run_property, docx_run_props_clear,
    docx_styles_free, docx_styles_para, docx_styles_read, docx_styles_run,
};
use lookin::preview::preview_doc::{preview_paragraph_parse, PreviewImage, PreviewParagraph, PreviewSpan};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "docx",
    display: false,
    cases: &[
        ("paragraphs_and_escaping", paragraphs_and_escaping),
        ("title_header_footer", title_header_footer),
        ("headings", headings),
        ("fonts_colours_layout", fonts_colours_layout),
        ("run_formatting", run_formatting),
        ("paragraph_mark_properties_ignored", paragraph_mark_properties_ignored),
        ("lists", lists),
        ("numbered_lists", numbered_lists),
        ("hyperlink", hyperlink),
        ("table", table),
        ("images", images),
        ("alternate_content_and_revisions", alternate_content_and_revisions),
        ("math", math),
        ("minimal_package", minimal_package),
        ("truncation", truncation),
        ("not_a_document", not_a_document),
        ("malformed_xml", malformed_xml),
        ("pages", pages),
        ("styles_api", styles_api),
        ("numbering_api", numbering_api),
    ],
    ..Suite::BASE
};

// PreviewStyle and PreviewAlign of src/preview/preview_doc.h
const PREVIEW_STYLE_DIM: c_int = 2;
const PREVIEW_STYLE_BOLD: c_int = 4;
const PREVIEW_STYLE_ITALIC: c_int = 5;
const PREVIEW_STYLE_UNDERLINE: c_int = 6;
const PREVIEW_STYLE_STRIKE: c_int = 7;
const PREVIEW_STYLE_LINK: c_int = 24;
const PREVIEW_STYLE_SUPERSCRIPT: c_int = 34;
const PREVIEW_STYLE_FAMILY: c_int = 37;
const PREVIEW_STYLE_SCALE: c_int = 38;
const PREVIEW_STYLE_COLOR: c_int = 39;
const PREVIEW_STYLE_HIGHLIGHT: c_int = 40;
const PREVIEW_STYLE_PARAGRAPH: c_int = 41;
const PREVIEW_STYLE_OUTLINE1: c_int = 42;
const PREVIEW_STYLE_OUTLINE2: c_int = 43;
const PREVIEW_STYLE_OUTLINE3: c_int = 44;
const PREVIEW_STYLE_OUTLINE6: c_int = 47;
const PREVIEW_ALIGN_LEFT: c_int = 0;
const PREVIEW_ALIGN_CENTER: c_int = 1;
const PREVIEW_ALIGN_RIGHT: c_int = 2;
const PREVIEW_ALIGN_JUSTIFY: c_int = 3;
/// PREVIEW_DOC_IMAGE_CHAR of src/preview/preview_doc.h
const PREVIEW_DOC_IMAGE_CHAR: &str = "\u{FFFC}";
// DocxRunSet of src/office/docx_styles.h
const DOCX_RP_BOLD: c_uint = 1 << 0;
const DOCX_RP_SIZE: c_uint = 1 << 7;

/// DocxRunProps of src/office/docx_styles.h (the Rust keeps its fields private)
#[repr(C)]
struct DocxRunProps {
    set: c_uint,
    bold: c_int,
    italic: c_int,
    underline: c_int,
    strike: c_int,
    caps: c_int,
    hidden: c_int,
    vert: c_int,
    size: f64,
    color: u32,
    highlight: u32,
    font: *mut c_char,
}

/// DocxParaProps of src/office/docx_styles.h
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
    page_break_before: c_int,
    outline: c_int,
}

fn run_props() -> DocxRunProps {
    // SAFETY: a plain struct, all zeros ({ 0 } in the C)
    unsafe { std::mem::zeroed() }
}

fn para_props() -> DocxParaProps {
    // SAFETY: as above
    unsafe { std::mem::zeroed() }
}

fn run_clear(r: &mut DocxRunProps) {
    // SAFETY: a DocxRunProps of the header's layout, its font NULL or owned
    unsafe { docx_run_props_clear((r as *mut DocxRunProps).cast()) };
}

macro_rules! w_ns {
    () => {
        "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
         xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" \
         xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
         xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
         xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\""
    };
}

const PACKAGE_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
    <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
    <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
    </Relationships>";

const DOC_RELS: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
    <Relationship Id=\"rIdStyles\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\
    <Relationship Id=\"rIdNum\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering\" Target=\"numbering.xml\"/>\
    <Relationship Id=\"rIdLink\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"https://example.com/a?b=1&amp;c=&quot;2&quot;\" TargetMode=\"External\"/>\
    <Relationship Id=\"rIdPng\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/image1.png\"/>\
    <Relationship Id=\"rIdEmf\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"/word/media/image2.emf\"/>\
    <Relationship Id=\"rIdTheme\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"theme/theme1.xml\"/>\
    <Relationship Id=\"rIdHead\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/header\" Target=\"header1.xml\"/>\
    <Relationship Id=\"rIdFirst\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/header\" Target=\"header2.xml\"/>\
    <Relationship Id=\"rIdFoot\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer\" Target=\"footer1.xml\"/>\
    </Relationships>";

const THEME: &str = "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:themeElements><a:fontScheme>\
    <a:majorFont><a:latin typeface=\"Caladea\"/></a:majorFont><a:minorFont><a:latin typeface=\"Carlito\"/></a:minorFont>\
    </a:fontScheme></a:themeElements></a:theme>";

const HEADER: &str = concat!(
    "<w:hdr ",
    w_ns!(),
    "><w:p><w:pPr><w:jc w:val=\"right\"/></w:pPr><w:r><w:t>Confidential</w:t></w:r></w:p></w:hdr>"
);
const FIRST_HEADER: &str = concat!("<w:hdr ", w_ns!(), "><w:p><w:r><w:t>First page only</w:t></w:r></w:p></w:hdr>");
const FOOTER: &str = concat!(
    "<w:ftr ",
    w_ns!(),
    "><w:p><w:r><w:t xml:space=\"preserve\">Page </w:t></w:r><w:fldSimple w:instr=\"PAGE\">\
     <w:r><w:t>1</w:t></w:r></w:fldSimple></w:p></w:ftr>"
);

/// French Word: style ids are translated, names are not
const STYLES: &str = concat!(
    "<w:styles ",
    w_ns!(),
    ">\
     <w:style w:type=\"paragraph\" w:styleId=\"Titre1\"><w:name w:val=\"heading 1\"/></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"MonTitre\"><w:name w:val=\"My Heading\"/><w:basedOn w:val=\"Titre1\"/></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Plan\"><w:name w:val=\"Outline\"/><w:pPr><w:outlineLvl w:val=\"2\"/></w:pPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Puces\"><w:name w:val=\"List Bullet\"/><w:pPr><w:numPr><w:numId w:val=\"1\"/></w:numPr></w:pPr></w:style>\
     <w:style w:type=\"character\" w:styleId=\"Fort\"><w:name w:val=\"Strong\"/><w:rPr><w:b/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/>\
     <w:pPr><w:spacing w:after=\"160\"/></w:pPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Accent\"><w:name w:val=\"Accent\"/><w:basedOn w:val=\"Normal\"/>\
     <w:pPr><w:jc w:val=\"center\"/><w:spacing w:before=\"240\" w:after=\"0\"/></w:pPr>\
     <w:rPr><w:rFonts w:asciiTheme=\"majorHAnsi\"/><w:color w:val=\"1F3864\"/><w:sz w:val=\"44\"/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/><w:basedOn w:val=\"Accent\"/>\
     <w:pPr><w:jc w:val=\"left\"/></w:pPr><w:rPr><w:i/></w:rPr></w:style>\
     <w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme=\"minorHAnsi\"/><w:sz w:val=\"22\"/></w:rPr></w:rPrDefault>\
     <w:pPrDefault><w:pPr><w:spacing w:after=\"100\"/></w:pPr></w:pPrDefault></w:docDefaults>\
     </w:styles>"
);

const NUMBERING: &str = concat!(
    "<w:numbering ",
    w_ns!(),
    ">\
     <w:abstractNum w:abstractNumId=\"0\">\
     <w:lvl w:ilvl=\"0\"><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"\u{F0B7}\"/>\
     <w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr><w:rPr><w:rFonts w:ascii=\"Symbol\"/></w:rPr></w:lvl>\
     <w:lvl w:ilvl=\"1\"><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"o\"/><w:rPr><w:rFonts w:ascii=\"Courier New\"/></w:rPr></w:lvl>\
     </w:abstractNum>\
     <w:abstractNum w:abstractNumId=\"1\">\
     <w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/></w:lvl>\
     <w:lvl w:ilvl=\"1\"><w:start w:val=\"1\"/><w:numFmt w:val=\"lowerLetter\"/></w:lvl>\
     </w:abstractNum>\
     <w:abstractNum w:abstractNumId=\"2\">\
     <w:lvl w:ilvl=\"0\"><w:start w:val=\"3\"/><w:numFmt w:val=\"upperRoman\"/><w:lvlText w:val=\"%1)\"/></w:lvl>\
     <w:lvl w:ilvl=\"1\"><w:numFmt w:val=\"decimal\"/><w:lvlText w:val=\"%1.%2.\"/></w:lvl>\
     </w:abstractNum>\
     <w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>\
     <w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num>\
     <w:num w:numId=\"3\"><w:abstractNumId w:val=\"2\"/></w:num>\
     <w:num w:numId=\"4\"><w:abstractNumId w:val=\"2\"/><w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"10\"/></w:lvlOverride></w:num>\
     </w:numbering>"
);

const CORE: &str = "<cp:coreProperties xmlns:cp=\"x\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
    <dc:title>Caf\u{e9} report</dc:title><dc:creator>Ada &lt;\"Countess\"&gt; Lovelace</dc:creator>\
    </cp:coreProperties>";

/// 1x1 PNG
const PNG: [u8; 70] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
    0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf,
    0xc0, 0xf0, 0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60,
    0x82,
];

fn make_docx(body: &str, with_parts: bool) -> *mut glib::ffi::GBytes {
    let doc = format!(
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <w:document ",
            w_ns!(),
            "><w:body>{}<w:sectPr>\
             <w:headerReference w:type=\"first\" r:id=\"rIdFirst\"/>\
             <w:headerReference w:type=\"default\" r:id=\"rIdHead\"/>\
             <w:footerReference w:type=\"default\" r:id=\"rIdFoot\"/>\
             <w:pgSz w:w=\"11906\"/></w:sectPr></w:body></w:document>"
        ),
        body
    );
    let mut zb = ZipBuilder::new(false);
    zb.add("[Content_Types].xml", "<Types/>", true);
    zb.add("_rels/.rels", PACKAGE_RELS, true);
    zb.add("word/document.xml", &doc, true);
    if with_parts {
        zb.add("word/_rels/document.xml.rels", DOC_RELS, true);
        zb.add("word/styles.xml", STYLES, true);
        zb.add("word/numbering.xml", NUMBERING, true);
        zb.add("word/theme/theme1.xml", THEME, true);
        zb.add("word/header1.xml", HEADER, true);
        zb.add("word/header2.xml", FIRST_HEADER, true);
        zb.add("word/footer1.xml", FOOTER, true);
        zb.add("docProps/core.xml", CORE, true);
        zb.add_full("word/media/image1.png", &PNG, false, 0);
        zb.add("word/media/image2.emf", "EMF data", false);
    }
    zb.finish()
}

fn zip_of(bytes: *mut glib::ffi::GBytes, error: Option<&mut *mut GError>) -> *mut ZipReader {
    // SAFETY: a GBytes of ours (the reader keeps its own reference); NULL or
    // an error slot of ours
    unsafe { zip_reader_new_from_bytes(bytes.cast(), error.map_or(null_mut(), |e| (e as *mut *mut GError).cast())) }
}

fn to_preview(zip: *mut ZipReader, name: &str, size: Option<&str>, max_text: usize, pages: bool, zoom: f64, err: &mut *mut GError) -> Option<Doc> {
    let n = cstr(name);
    let s = size.map(cstr);
    // SAFETY: a live reader; C strings or NULL; an error slot of ours; the
    // document handed over
    let d = unsafe {
        docx_to_preview(zip, n.as_ptr(), s.as_ref().map_or(null(), |s| s.as_ptr()), max_text, pages.into(), zoom, (err as *mut *mut GError).cast())
    };
    (!d.is_null()).then(|| Doc::from_raw(d))
}

fn convert_full(body: &str, with_parts: bool, max_text: usize) -> Doc {
    let bytes = make_docx(body, with_parts);
    let mut err = null_mut();
    let zip = zip_of(bytes, Some(&mut err));
    assert!(err.is_null());
    // SAFETY: a live reader
    assert!(unsafe { docx_is_document(zip) } != 0);
    let doc = to_preview(zip, "test.docx", Some("4 kB"), max_text, false, 0.0, &mut err);
    assert!(err.is_null());
    let doc = doc.unwrap();
    // SAFETY: the reader and bytes of ours
    unsafe {
        zip_reader_free(zip);
        g_bytes_unref(bytes);
    }
    doc
}

/// Offset (in bytes here, in characters in the C) of the body: after the
/// title, the subtitle, the blank line, and the header with its rule
fn body_start(doc: &Doc) -> usize {
    let t = doc.text();
    let mut p = t.find("\n\n").unwrap() + 2;
    if t[p..].starts_with("Confidential\n") {
        let after = p + "Confidential\n".len();
        p = after + t[after..].find('\n').unwrap() + 1;
    }
    p
}

/// The body text: without the title, header and footer
fn body_text(doc: &Doc) -> String {
    let start = &doc.text()[body_start(doc)..];
    match start.find("────────────────────────\nPage 1") {
        Some(foot) => start[..foot].to_string(),
        None => start.to_string(),
    }
}

/// First span of a style covering the text "what" (None if none), searched
/// from the body on, unless it is only in the title or header
fn span_on<'a>(doc: &'a Doc, style: c_int, what: &str) -> Option<&'a PreviewSpan> {
    let t = doc.text();
    let from = body_start(doc);
    let at = t[from..].find(what).map(|i| i + from).or_else(|| t.find(what)).expect("text in the document");
    let start = t[..at].chars().count() as c_int;
    let end = start + what.chars().count() as c_int;
    doc.spans().iter().find(|s| s.style == style && s.start <= start && s.end >= end)
}

fn span_arg<'a>(doc: &'a Doc, style: c_int, what: &str) -> Option<&'a str> {
    // SAFETY: the argument the document keeps
    span_on(doc, style, what).and_then(|s| unsafe { borrowed(s.arg) })
}

fn layout(doc: &Doc, what: &str) -> PreviewParagraph {
    let arg = cstr(span_arg(doc, PREVIEW_STYLE_PARAGRAPH, what).expect("a paragraph span"));
    let mut layout = PreviewParagraph { align: 0, left: 0, right: 0, indent: 0, above: 0, below: 0 };
    // SAFETY: a C string; a layout of ours
    assert!(unsafe { preview_paragraph_parse(arg.as_ptr(), &mut layout) } != 0);
    layout
}

fn assert_body(body: &str, expected: &str) {
    let doc = convert_full(body, true, 1 << 20);
    assert_eq!(body_text(&doc), expected);
}

fn p(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

fn styled(style: &str, text: &str) -> String {
    format!("<w:p><w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
}

fn item(num: i32, lvl: i32, text: &str) -> String {
    format!(
        "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"{lvl}\"/><w:numId w:val=\"{num}\"/></w:numPr></w:pPr>\
         <w:r><w:t>{text}</w:t></w:r></w:p>"
    )
}

const GAP: &str = "\u{2002}";

fn paragraphs_and_escaping() {
    assert_body(
        &format!("{}<w:p/><w:p><w:r><w:t xml:space=\"preserve\">a &lt;b&gt; &amp; c </w:t></w:r></w:p>", p("Hello")),
        "Hello\n\na <b> & c \n",
    );
}

fn title_header_footer() {
    let doc = convert_full(&p("Body"), true, 1 << 20);
    // The document's title and author; the default header, not the first-page one
    assert!(doc.text().starts_with("Café report\nWord document · Ada <\"Countess\"> Lovelace · 4 kB\n\nConfidential\n────"));
    assert!(!doc.text().contains("First page only"));
    assert!(doc.text().ends_with("Body\n────────────────────────\nPage 1\n"));
    assert!(span_on(&doc, PREVIEW_STYLE_DIM, "Confidential").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_DIM, "Page 1").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_DIM, "Body").is_none());
    assert_eq!(layout(&doc, "Confidential").align, PREVIEW_ALIGN_RIGHT);
}

fn headings() {
    // Heading styles without formatting: Word's default sizes, inherited
    let doc = convert_full(
        &[styled("Titre1", "One"), styled("MonTitre", "Inherited"), styled("Plan", "Outline"), styled("Unknown", "Body")].concat(),
        true,
        1 << 20,
    );
    assert_eq!(span_arg(&doc, PREVIEW_STYLE_SCALE, "One"), Some("1.455")); // 16 pt over 11 pt
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "One").is_some());
    assert_eq!(span_arg(&doc, PREVIEW_STYLE_SCALE, "Inherited"), Some("1.455"));
    assert_eq!(span_arg(&doc, PREVIEW_STYLE_SCALE, "Outline"), Some("1.091"));
    assert!(span_on(&doc, PREVIEW_STYLE_SCALE, "Body").is_none());
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "Body").is_none());
    // Outline levels for the tagbar: from the style, inherited, or w:outlineLvl
    assert!(span_on(&doc, PREVIEW_STYLE_OUTLINE1, "One").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_OUTLINE1, "Inherited").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_OUTLINE3, "Outline").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_OUTLINE1, "Body").is_none());

    // Direct w:outlineLvl: makes a heading, or body text (9) of a heading style
    let doc = convert_full(
        "<w:p><w:pPr><w:outlineLvl w:val=\"1\"/></w:pPr><w:r><w:t>Direct</w:t></w:r></w:p>\
         <w:p><w:pPr><w:pStyle w:val=\"Titre1\"/><w:outlineLvl w:val=\"9\"/></w:pPr>\
         <w:r><w:t>Demoted</w:t></w:r></w:p>",
        true,
        1 << 20,
    );
    assert!(span_on(&doc, PREVIEW_STYLE_OUTLINE2, "Direct").is_some());
    for st in PREVIEW_STYLE_OUTLINE1..=PREVIEW_STYLE_OUTLINE6 {
        assert!(span_on(&doc, st, "Demoted").is_none());
    }
}

fn fonts_colours_layout() {
    let doc = convert_full(
        &[
            styled("Accent", "Accent title"),
            styled("Quote", "A quote"),
            p("Normal text"),
            "<w:p><w:pPr><w:ind w:left=\"1440\" w:hanging=\"720\"/><w:spacing w:before=\"120\"/><w:jc w:val=\"both\"/></w:pPr>\
             <w:r><w:rPr><w:rFonts w:ascii=\"DejaVu Serif\"/><w:color w:val=\"FF0000\"/><w:sz w:val=\"33\"/></w:rPr><w:t>red</w:t></w:r>\
             <w:r><w:rPr><w:highlight w:val=\"yellow\"/><w:caps/></w:rPr><w:t> marked</w:t></w:r>\
             <w:r><w:rPr><w:color w:val=\"auto\"/><w:shd w:fill=\"00B0F0\"/></w:rPr><w:t> shaded</w:t></w:r></w:p>"
                .to_string(),
        ]
        .concat(),
        true,
        1 << 20,
    );
    assert_eq!(body_text(&doc), "Accent title\nA quote\nNormal text\nred MARKED shaded\n");
    // Style: theme major font, colour, size; centred, spacing
    assert_eq!(span_arg(&doc, PREVIEW_STYLE_FAMILY, "Accent title"), Some("Caladea"));
    assert_eq!(span_arg(&doc, PREVIEW_STYLE_COLOR, "Accent title"), Some("#1f3864"));
    assert_eq!(span_arg(&doc, PREVIEW_STYLE_SCALE, "Accent title"), Some("2.000"));
    let l = layout(&doc, "Accent title");
    assert_eq!(l.align, PREVIEW_ALIGN_CENTER);
    assert_eq!(l.above, 16);
    assert_eq!(l.below, 0);
    // Based on it: inherits the colour, overrides the alignment
    assert_eq!(span_arg(&doc, PREVIEW_STYLE_COLOR, "A quote"), Some("#1f3864"));
    assert!(span_on(&doc, PREVIEW_STYLE_ITALIC, "A quote").is_some());
    assert_eq!(layout(&doc, "A quote").align, PREVIEW_ALIGN_LEFT);
    // Default style and document defaults: theme minor font, 8 pt after
    assert_eq!(span_arg(&doc, PREVIEW_STYLE_FAMILY, "Normal text"), Some("Carlito"));
    assert!(span_on(&doc, PREVIEW_STYLE_SCALE, "Normal text").is_none());
    assert_eq!(layout(&doc, "Normal text").below, 11);
    // Direct formatting
    assert_eq!(span_arg(&doc, PREVIEW_STYLE_FAMILY, "red"), Some("DejaVu Serif"));
    assert_eq!(span_arg(&doc, PREVIEW_STYLE_COLOR, "red"), Some("#ff0000"));
    assert_eq!(span_arg(&doc, PREVIEW_STYLE_SCALE, "red"), Some("1.500"));
    assert_eq!(span_arg(&doc, PREVIEW_STYLE_HIGHLIGHT, " MARKED"), Some("#ffff00"));
    assert_eq!(span_arg(&doc, PREVIEW_STYLE_HIGHLIGHT, " shaded"), Some("#00b0f0"));
    assert!(span_on(&doc, PREVIEW_STYLE_COLOR, " shaded").is_none());
    let l = layout(&doc, "red");
    assert_eq!(l.align, PREVIEW_ALIGN_JUSTIFY);
    assert_eq!(l.left, 96);
    assert_eq!(l.indent, -48);
    assert_eq!(l.above, 8);
}

fn run_formatting() {
    let doc = convert_full(
        "<w:p>\
         <w:r><w:rPr><w:b/><w:i/></w:rPr><w:t>bi</w:t></w:r>\
         <w:r><w:rPr><w:b w:val=\"0\"/><w:u w:val=\"single\"/></w:rPr><w:t>u</w:t></w:r>\
         <w:r><w:rPr><w:u w:val=\"none\"/><w:strike/></w:rPr><w:t>s</w:t></w:r>\
         <w:r><w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr><w:t>2</w:t></w:r>\
         <w:r><w:rPr><w:rStyle w:val=\"Fort\"/></w:rPr><w:t>strong</w:t></w:r>\
         <w:r><w:rPr><w:vanish/></w:rPr><w:t>hidden</w:t></w:r>\
         <w:r><w:t>a</w:t><w:tab/><w:t>b</w:t><w:br/><w:t>c</w:t><w:br w:type=\"page\"/></w:r>\
         <w:r><w:t>next page</w:t></w:r></w:p>\
         <w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>third</w:t></w:r></w:p>",
        true,
        1 << 20,
    );
    assert_eq!(
        body_text(&doc),
        "bius2stronga\tb\u{2028}c\n────────────────────────\nnext page\n────────────────────────\nthird\n"
    );
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "bi").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_ITALIC, "bi").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "us").is_none());
    assert!(span_on(&doc, PREVIEW_STYLE_UNDERLINE, "u").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_STRIKE, "s").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_UNDERLINE, "s2").is_none());
    assert!(span_on(&doc, PREVIEW_STYLE_SUPERSCRIPT, "2").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "strong").is_some());
}

fn paragraph_mark_properties_ignored() {
    // The rPr of pPr formats the paragraph mark, not the text
    let doc = convert_full(
        "<w:p><w:pPr><w:tabs><w:tab w:val=\"left\" w:pos=\"720\"/></w:tabs>\
         <w:rPr><w:b/></w:rPr></w:pPr><w:r><w:t>plain</w:t></w:r></w:p>",
        true,
        1 << 20,
    );
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "plain").is_none());
}

fn lists() {
    let doc = convert_full(&[item(1, 0, "a"), item(1, 1, "a.1"), item(1, 0, "b"), styled("Puces", "styled"), p("after")].concat(), true, 1 << 20);
    // Symbol and Courier New bullets as Unicode
    assert_eq!(body_text(&doc), format!("•{GAP}a\n◦{GAP}a.1\n•{GAP}b\n•{GAP}styled\nafter\n"));
    let l = layout(&doc, &format!("•{GAP}a"));
    assert_eq!(l.left, 48);
    assert_eq!(l.indent, -24);
    // The label is not in the bullet font
    assert_eq!(span_arg(&doc, PREVIEW_STYLE_FAMILY, "◦"), Some("Courier New"));
}

fn numbered_lists() {
    assert_body(
        &[item(2, 0, "one"), item(2, 1, "sub"), item(2, 0, "two"), p("break"), item(2, 0, "three"), item(2, 1, "restarted")].concat(),
        &format!("1.{GAP}one\na.{GAP}sub\n2.{GAP}two\nbreak\n3.{GAP}three\na.{GAP}restarted\n"),
    );
    // Level texts with other levels, start values and overrides
    assert_body(
        &[item(3, 0, "x"), item(3, 1, "y"), item(3, 1, "z"), item(4, 0, "own"), item(1, 0, "bullet"), item(0, 0, "numId 0 is no list")].concat(),
        &format!("III){GAP}x\nIII.1.{GAP}y\nIII.2.{GAP}z\nX){GAP}own\n•{GAP}bullet\nnumId 0 is no list\n"),
    );
}

fn hyperlink() {
    let doc = convert_full(
        "<w:p><w:hyperlink r:id=\"rIdLink\"><w:r><w:rPr><w:b/></w:rPr><w:t>link</w:t></w:r></w:hyperlink>\
         <w:hyperlink w:anchor=\"_Toc1\"><w:r><w:t> internal</w:t></w:r></w:hyperlink></w:p>",
        true,
        1 << 20,
    );
    assert!(span_on(&doc, PREVIEW_STYLE_LINK, "link").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "link").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_LINK, " internal").is_none());
}

fn table() {
    let doc = convert_full(
        &format!(
            "<w:tbl><w:tblPr/>\
             <w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:t>H1</w:t></w:r></w:p></w:tc>\
             <w:tc><w:p><w:r><w:t>H2</w:t></w:r></w:p></w:tc></w:tr>\
             <w:tr><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr>\
             <w:p><w:r><w:t>wide</w:t></w:r></w:p><w:p><w:r><w:t>two paras</w:t></w:r></w:p></w:tc></w:tr>\
             <w:tr><w:tc>{}</w:tc><w:tc>\
             <w:tbl><w:tr><w:tc>{}</w:tc><w:tc>{}</w:tc></w:tr></w:tbl></w:tc></w:tr>\
             </w:tbl>{}",
            item(2, 0, "item"),
            p("n1"),
            p("n2"),
            p("after")
        ),
        true,
        1 << 20,
    );
    assert_eq!(
        body_text(&doc),
        "┌─────────┬────┐\n\
         │ H1      │ H2 │\n\
         ├─────────┼────┤\n\
         │ wide         │\n\
         │ two paras    │\n\
         ├─────────┼────┤\n\
         │ 1. item │ n1 │\n\
         │         │ n2 │\n\
         └─────────┴────┘\n\
         after\n"
    );
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "H1").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_BOLD, "n1").is_none());
}

fn images() {
    let doc = convert_full(
        "<w:p><w:r><w:drawing><wp:inline><wp:extent cx=\"952500\" cy=\"952500\"/>\
         <wp:docPr id=\"1\" name=\"Picture 1\" descr=\"A &quot;red&quot; dot\"/>\
         <a:graphic><a:graphicData><a:blip r:embed=\"rIdPng\"/></a:graphicData></a:graphic>\
         </wp:inline></w:drawing></w:r></w:p>\
         <w:p><w:r><w:drawing><wp:docPr id=\"2\" name=\"Chart 2\"/><a:blip r:embed=\"rIdEmf\"/>\
         <w:txbxContent><w:p><w:r><w:t>text box</w:t></w:r></w:p></w:txbxContent></w:drawing></w:r></w:p>",
        true,
        1 << 20,
    );
    assert_eq!(body_text(&doc), format!("{PREVIEW_DOC_IMAGE_CHAR}\n[Chart 2]\n"));
    // SAFETY: the GArray of PreviewImage the document keeps
    let imgs: &[PreviewImage] = unsafe { items(doc.get().images.cast()) };
    assert_eq!(imgs.len(), 1);
    assert_eq!(imgs[0].max_width, 100); // 75 pt
    // SAFETY: the picture's GBytes
    assert_eq!(unsafe { g_bytes_get_size(imgs[0].data.cast()) }, PNG.len());
}

fn alternate_content_and_revisions() {
    assert_body(
        "<w:p><mc:AlternateContent><mc:Choice Requires=\"wps\"><w:r><w:t>new</w:t></w:r></mc:Choice>\
         <mc:Fallback><w:r><w:t>old</w:t></w:r></mc:Fallback></mc:AlternateContent>\
         <w:ins><w:r><w:t> inserted</w:t></w:r></w:ins>\
         <w:del><w:r><w:delText> deleted</w:delText></w:r></w:del>\
         <w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r>\
         <w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t> 7</w:t></w:r>\
         <w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p>",
        "new inserted 7\n",
    );
}

fn math() {
    let doc = convert_full(
        "<w:p><m:oMath><m:r><m:t>x</m:t></m:r><m:sSup><m:e><m:r><m:t>y</m:t></m:r></m:e>\
         <m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup>\
         <m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f>\
         </m:oMath></w:p>",
        true,
        1 << 20,
    );
    assert_eq!(body_text(&doc), "xy2a/b\n");
    assert!(span_on(&doc, PREVIEW_STYLE_ITALIC, "xy").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_SUPERSCRIPT, "2").is_some());
    assert!(span_on(&doc, PREVIEW_STYLE_SUPERSCRIPT, "a/b").is_none());
}

fn minimal_package() {
    // No styles, numbering, relationships or properties
    let doc = convert_full(&[styled("Heading1", "t"), item(5, 0, "x")].concat(), false, 1 << 20);
    assert_eq!(doc.text(), "test.docx\nWord document · 4 kB\n\nt\nx\n");
}

fn truncation() {
    let mut body = String::from("<w:tbl><w:tr><w:tc>");
    for _ in 0..200 {
        body.push_str(&p("0123456789"));
    }
    body.push_str("</w:tc></w:tr></w:tbl>");
    let doc = convert_full(&body, true, 100);
    assert!(doc.text().contains("│ 0123456789 │\n│ 0123456789 │"));
    assert!(doc.text().contains("Document truncated"));
    assert!(doc.text().len() < 1200);
}

/// g_assert_error(err, domain, code), then the error cleared
fn take_error(err: &mut *mut GError, domain: glib::ffi::GQuark, code: c_int) {
    assert!(!err.is_null());
    // SAFETY: the error of ours, freed once
    unsafe {
        assert_eq!((**err).domain, domain);
        assert_eq!((**err).code, code);
        g_error_free(*err);
    }
    *err = null_mut();
}

fn not_a_document() {
    let mut zb = ZipBuilder::new(false);
    zb.add("mimetype", "application/vnd.oasis.opendocument.text", false);
    zb.add("content.xml", "<office:document-content/>", true);
    let bytes = zb.finish();
    let zip = zip_of(bytes, None);
    assert!(!zip.is_null());
    // SAFETY: a live reader
    assert!(unsafe { docx_is_document(zip) } == 0);
    let mut err = null_mut();
    assert!(to_preview(zip, "x", None, 1000, false, 0.0, &mut err).is_none());
    // SAFETY: the domain of GIO errors
    take_error(&mut err, unsafe { gio::ffi::g_io_error_quark() }, gio::ffi::G_IO_ERROR_INVALID_DATA);
    // SAFETY: the reader and bytes of ours
    unsafe {
        zip_reader_free(zip);
        g_bytes_unref(bytes);
    }

    // SAFETY: C strings; an error slot of ours
    let d = unsafe { docx_file_preview(c"/nonexistent.docx".as_ptr(), c"x".as_ptr(), null(), 1000, 0, 0.0, (&mut err as *mut *mut GError).cast()) };
    assert!(d.is_null());
    assert!(!err.is_null());
    // SAFETY: the error of ours
    unsafe { g_error_free(err) };
}

fn malformed_xml() {
    let bytes = make_docx("<w:p><w:r><w:t>unclosed</w:r></w:p>", false);
    let zip = zip_of(bytes, None);
    let mut err = null_mut();
    assert!(to_preview(zip, "x", None, 1000, false, 0.0, &mut err).is_none());
    // SAFETY: the domain of markup errors
    take_error(&mut err, unsafe { glib::ffi::g_markup_error_quark() }, glib::ffi::G_MARKUP_ERROR_PARSE);
    // SAFETY: the reader and bytes of ours
    unsafe {
        zip_reader_free(zip);
        g_bytes_unref(bytes);
    }
}

/// Pages: the size and margins of the section, a page break
fn pages() {
    let xml = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <w:document ",
        w_ns!(),
        "><w:body>\
         <w:p><w:r><w:t>First page</w:t></w:r></w:p>\
         <w:p><w:r><w:br w:type=\"page\"/><w:t>Second page</w:t></w:r></w:p>\
         <w:sectPr><w:pgSz w:w=\"8391\" w:h=\"11906\"/>\
         <w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" \
         w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>"
    );
    let mut zb = ZipBuilder::new(false);
    zb.add("[Content_Types].xml", "<Types/>", true);
    zb.add("_rels/.rels", PACKAGE_RELS, true);
    zb.add("word/document.xml", xml, true);
    let bytes = zb.finish();
    let mut err = null_mut();
    let zip = zip_of(bytes, Some(&mut err));
    assert!(err.is_null());
    let doc = to_preview(zip, "a5.docx", None, 100000, true, 1.0, &mut err);
    assert!(err.is_null());
    let doc = doc.unwrap();
    assert!(doc.get().paged != 0);
    assert!(doc.text().contains("Word document · 2 pages"));
    // SAFETY: the GArray of PreviewImage the document keeps
    let imgs: &[PreviewImage] = unsafe { items(doc.get().images.cast()) };
    assert_eq!(imgs.len(), 2);
    // A5: 419.55 x 595.3 pt at 1.6 pixels per point
    assert_eq!(imgs[0].width, 671);
    assert_eq!(imgs[0].height, 952);
    drop(doc);
    // SAFETY: the reader and bytes of ours
    unsafe {
        zip_reader_free(zip);
        g_bytes_unref(bytes);
    }
}

// ---- docx_styles directly ----

fn styles_zip(styles: Option<&str>, theme: Option<&str>, numbering: Option<&str>) -> *mut ZipReader {
    let mut zb = ZipBuilder::new(false);
    if let Some(s) = styles {
        zb.add("styles.xml", s, true);
    }
    if let Some(t) = theme {
        zb.add("theme.xml", t, false);
    }
    if let Some(n) = numbering {
        zb.add("numbering.xml", n, false);
    }
    let bytes = zb.finish();
    let zip = zip_of(bytes, None);
    // SAFETY: the bytes of ours (the reader keeps its own reference)
    unsafe { g_bytes_unref(bytes) };
    assert!(!zip.is_null());
    zip
}

fn opt_c(s: Option<&str>) -> Option<std::ffi::CString> {
    s.map(cstr)
}

fn ptr_of(s: &Option<std::ffi::CString>) -> *const c_char {
    s.as_ref().map_or(null(), |s| s.as_ptr())
}

fn styles_run(st: *mut c_void, para: Option<&str>, run: Option<&str>, r: &mut DocxRunProps) {
    let (p, q) = (opt_c(para), opt_c(run));
    // SAFETY: live styles; C strings or NULL; a DocxRunProps of the header's layout
    unsafe { docx_styles_run(st, ptr_of(&p), ptr_of(&q), (r as *mut DocxRunProps).cast()) };
}

fn styles_para(st: *mut c_void, para: &str, p: &mut DocxParaProps) {
    let s = cstr(para);
    // SAFETY: live styles; a C string; a DocxParaProps of the header's layout
    unsafe { docx_styles_para(st, s.as_ptr(), (p as *mut DocxParaProps).cast()) };
}

fn font(r: &DocxRunProps) -> Option<&str> {
    // SAFETY: NULL or the font the props own
    unsafe { borrowed(r.font) }
}

fn para_property(pp: &mut DocxParaProps, name: &CStr, names: &CStrv, values: &CStrv) -> bool {
    // SAFETY: a DocxParaProps of the header's layout; a C string; NULL-ended
    // vectors of C strings
    unsafe { docx_para_property((pp as *mut DocxParaProps).cast(), name.as_ptr(), names.as_ptr().cast_mut(), values.as_ptr().cast_mut()) != 0 }
}

fn run_property(rp: &mut DocxRunProps, name: &CStr, names: &CStrv, values: &CStrv) -> bool {
    // SAFETY: NULL styles; a DocxRunProps of the header's layout; a C
    // string; NULL-ended vectors of C strings
    unsafe { docx_run_property(null(), (rp as *mut DocxRunProps).cast(), name.as_ptr(), names.as_ptr().cast_mut(), values.as_ptr().cast_mut()) != 0 }
}

fn styles_api() {
    let mut xml = String::from(concat!(
        "<w:styles ",
        w_ns!(),
        ">\
         <w:style w:styleId=\"H2\"><w:name w:val=\"Heading 2\"/></w:style>\
         <w:style w:styleId=\"T\"><w:name w:val=\"Title\"/></w:style>\
         <w:style w:styleId=\"O\"><w:pPr><w:outlineLvl w:val=\"3\"/></w:pPr></w:style>\
         <w:style w:styleId=\"A\"><w:basedOn w:val=\"B\"/><w:rPr><w:b/></w:rPr></w:style>\
         <w:style w:styleId=\"B\"><w:basedOn w:val=\"A\"/><w:rPr><w:i/></w:rPr></w:style>\
         <w:style w:styleId=\"M\"><w:rPr><w:rFonts w:asciiTheme=\"majorHAnsi\"/>\
         <w:highlight w:val=\"yellow\"/><w:shd w:fill=\"00FF00\"/></w:rPr>\
         <w:tblPr><w:rPr><w:sz w:val=\"60\"/></w:rPr></w:tblPr></w:style>"
    ));
    // A basedOn chain of 20: only 16 links are followed
    for i in 0..20 {
        xml.push_str(&format!(
            "<w:style w:styleId=\"L{i}\"><w:basedOn w:val=\"L{}\"/><w:rPr>{}</w:rPr></w:style>",
            i + 1,
            if i == 16 { "<w:i/>" } else if i == 15 { "<w:b/>" } else { "" }
        ));
    }
    xml.push_str("</w:styles>");
    let theme = "<a:theme xmlns:a=\"urn:a\"><a:fontScheme><a:majorFont><a:latin typeface=\"Cambria\"/></a:majorFont>\
                 <a:minorFont><a:latin typeface=\"Calibri\"/></a:minorFont></a:fontScheme></a:theme>";
    let zip = styles_zip(Some(&xml), Some(theme), None);
    // SAFETY: a live reader; C strings; the styles handed over
    let st = unsafe { docx_styles_read(zip.cast(), c"styles.xml".as_ptr(), c"theme.xml".as_ptr()) };

    // A heading style without formatting of its own: Word's look
    let mut r = run_props();
    let mut p = para_props();
    styles_run(st, Some("H2"), None, &mut r);
    assert_eq!(r.size, 13.0);
    assert!(r.bold != 0);
    assert_eq!(font(&r), Some("Calibri")); // the theme's minor font by default
    run_clear(&mut r);
    styles_para(st, "H2", &mut p);
    assert_eq!(p.outline, 2);
    // Title: large, not bold, no outline level
    styles_run(st, Some("T"), None, &mut r);
    assert_eq!(r.size, 28.0);
    assert!(r.bold == 0);
    run_clear(&mut r);
    styles_para(st, "T", &mut p);
    assert_eq!(p.outline, 0);
    styles_para(st, "O", &mut p);
    assert_eq!(p.outline, 4);
    // A basedOn cycle ends; the run style comes after the paragraph style
    styles_run(st, Some("A"), None, &mut r);
    assert!(r.bold != 0);
    assert!(r.italic != 0);
    run_clear(&mut r);
    styles_run(st, Some("L0"), None, &mut r);
    assert!(r.bold != 0);
    assert!(r.italic == 0);
    run_clear(&mut r);
    // Theme font by name; shading does not replace a highlight; table
    // properties are skipped
    styles_run(st, None, Some("M"), &mut r);
    assert_eq!(font(&r), Some("Cambria"));
    assert_eq!(r.highlight, 0xFFFF00);
    assert_eq!(r.size, 0.0);
    run_clear(&mut r);
    // SAFETY: the styles and reader of ours
    unsafe {
        docx_styles_free(st);
        zip_reader_free(zip);
    }

    // Properties one by one
    let names = CStrv::new(&["w:val"]);
    let v20 = CStrv::new(&["20"]);
    let v9 = CStrv::new(&["9"]);
    let v0 = CStrv::new(&["0"]);
    let none = CStrv::new(&["none"]);
    let mut pp = para_props();
    assert!(para_property(&mut pp, c"w:ilvl", &names, &v20));
    assert_eq!(pp.ilvl, 8);
    assert!(para_property(&mut pp, c"w:outlineLvl", &names, &v9));
    assert_eq!(pp.outline, 0);
    assert!(!para_property(&mut pp, c"w:keepNext", &names, &v0));
    let ind_names = CStrv::new(&["w:start", "w:hanging", "w:firstLine"]);
    let ind_values = CStrv::new(&["720", "360", "100"]);
    assert!(para_property(&mut pp, c"w:ind", &ind_names, &ind_values));
    assert_eq!(pp.left, 36.0);
    assert_eq!(pp.first, -18.0);
    let mut rp = run_props();
    run_clear(&mut rp);
    assert!(run_property(&mut rp, c"w:u", &names, &none));
    assert!(rp.underline == 0);
    assert!(run_property(&mut rp, c"w:b", &names, &v0));
    assert!(rp.bold == 0);
    assert!(rp.set & DOCX_RP_BOLD != 0);
    assert!(!run_property(&mut rp, c"w:sz", &names, &v0)); // not a size
    assert!(rp.set & DOCX_RP_SIZE == 0);
    run_clear(&mut rp);
}

fn numbering_api() {
    let numbering = concat!(
        "<w:numbering ",
        w_ns!(),
        ">\
         <w:abstractNum w:abstractNumId=\"0\">\
         <w:lvl w:ilvl=\"0\"><w:start w:val=\"4\"/><w:numFmt w:val=\"upperRoman\"/><w:lvlText w:val=\"%1.\"/>\
         <w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr><w:rPr><w:rFonts w:ascii=\"Arial\"/></w:rPr></w:lvl>\
         <w:lvl w:ilvl=\"1\"><w:numFmt w:val=\"lowerLetter\"/><w:lvlText w:val=\"%1.%2)\"/></w:lvl>\
         <w:lvl w:ilvl=\"2\"><w:numFmt w:val=\"decimalZero\"/></w:lvl>\
         <w:lvl w:ilvl=\"3\"><w:numFmt w:val=\"none\"/><w:lvlText w:val=\"%4\"/></w:lvl>\
         </w:abstractNum>\
         <w:abstractNum w:abstractNumId=\"1\"><w:lvl w:ilvl=\"0\"><w:start w:val=\"27\"/>\
         <w:numFmt w:val=\"upperLetter\"/><w:lvlText w:val=\"%1\"/></w:lvl></w:abstractNum>\
         <w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>\
         <w:num w:numId=\"2\"><w:abstractNumId w:val=\"0\"/>\
         <w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"10\"/></w:lvlOverride></w:num>\
         <w:num w:numId=\"3\"><w:abstractNumId w:val=\"1\"/></w:num>\
         <w:num w:numId=\"4\"><w:abstractNumId w:val=\"7\"/></w:num>\
         </w:numbering>"
    );
    let zip = styles_zip(None, None, Some(numbering));
    // SAFETY: a live reader; a C string; NULL styles; the numbering handed over
    let num = unsafe { docx_numbering_read(zip.cast(), c"numbering.xml".as_ptr(), null()) };
    // Each call takes the next item; a level restarts after a higher one
    let items: [(c_int, c_int, Option<&str>); 12] = [
        (1, 0, Some("IV.")),
        (1, 1, Some("IV.a)")),
        (1, 1, Some("IV.b)")),
        (1, 0, Some("V.")),
        (1, 1, Some("V.a)")),
        (1, 2, Some("01.")),
        (1, 5, Some("1.")),
        (2, 0, Some("X.")),
        (3, 0, Some("AA")),
        (1, 3, None),
        (4, 0, None),
        (9, 0, None),
    ];
    for (i, &(id, lvl, label)) in items.iter().enumerate() {
        let mut p = para_props();
        let mut r = run_props();
        run_clear(&mut r);
        // SAFETY: live numbering; props of the header's layout; the label
        // handed over
        let got = unsafe { owned(docx_numbering_label(num, id, lvl, (&mut p as *mut DocxParaProps).cast(), (&mut r as *mut DocxRunProps).cast())) };
        assert_eq!(got.as_deref(), label, "item {i}");
        if i == 0 {
            assert_eq!(p.left, 36.0);
            assert_eq!(p.first, -18.0);
            assert_eq!(font(&r), Some("Arial"));
        }
        run_clear(&mut r);
    }
    // SAFETY: the numbering and reader of ours
    unsafe {
        docx_numbering_free(num);
        zip_reader_free(zip);
    }
}
