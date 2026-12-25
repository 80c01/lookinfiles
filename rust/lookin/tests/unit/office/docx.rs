//! docx and docx_styles: Word documents as styled previews.

use crate::support::preview_doc::Doc;
use crate::support::zip_builder::ZipBuilder;
use crate::support::{cstr, Suite};
use lookin::formats::zip_reader::ZipReader;
use lookin::office::docx::{docx_file_preview, docx_is_document, docx_to_preview};
use lookin::office::docx_styles::{
    docx_numbering_label, docx_numbering_read, docx_para_property, docx_run_property, docx_styles_para,
    docx_styles_read, docx_styles_run, DocxParaProps, DocxRunProps, DocxStyles, RP_BOLD as DOCX_RP_BOLD,
    RP_SIZE as DOCX_RP_SIZE,
};
use lookin::preview::preview_doc::{paragraph_parse, PreviewImage, PreviewParagraph, PreviewSpan};
use std::ffi::c_int;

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

// PreviewStyle and PreviewAlign of preview/preview_doc.rs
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
/// PREVIEW_DOC_IMAGE_CHAR of preview/preview_doc.rs
const PREVIEW_DOC_IMAGE_CHAR: &str = "\u{FFFC}";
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
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49,
    0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d,
    0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn make_docx(body: &str, with_parts: bool) -> Vec<u8> {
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
    zb.finish_vec()
}

fn zip_of(bytes: Vec<u8>) -> Result<ZipReader, glib::Error> {
    ZipReader::from_bytes(&glib::Bytes::from_owned(bytes))
}

fn to_preview(
    zip: &ZipReader,
    name: &str,
    size: Option<&str>,
    max_text: usize,
    pages: bool,
    zoom: f64,
) -> Result<Doc, glib::Error> {
    let doc = docx_to_preview(zip, name.as_bytes(), size.map(str::as_bytes), max_text, pages, zoom)?;
    Ok(Doc::from(doc))
}

fn convert_full(body: &str, with_parts: bool, max_text: usize) -> Doc {
    let zip = zip_of(make_docx(body, with_parts)).expect("a ZIP archive");
    assert!(docx_is_document(&zip));
    to_preview(&zip, "test.docx", Some("4 kB"), max_text, false, 0.0).expect("a preview")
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
    span_on(doc, style, what).and_then(|s| s.arg.as_deref()).map(|a| std::str::from_utf8(a).expect("UTF-8"))
}

fn layout(doc: &Doc, what: &str) -> PreviewParagraph {
    let arg = cstr(span_arg(doc, PREVIEW_STYLE_PARAGRAPH, what).expect("a paragraph span"));
    let layout = paragraph_parse(arg.as_bytes()).expect("a layout");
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
    assert!(doc
        .text()
        .starts_with("Café report\nWord document · Ada <\"Countess\"> Lovelace · 4 kB\n\nConfidential\n────"));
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
        &[
            styled("Titre1", "One"),
            styled("MonTitre", "Inherited"),
            styled("Plan", "Outline"),
            styled("Unknown", "Body"),
        ]
        .concat(),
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
    let doc = convert_full(
        &[item(1, 0, "a"), item(1, 1, "a.1"), item(1, 0, "b"), styled("Puces", "styled"), p("after")].concat(),
        true,
        1 << 20,
    );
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
        &[
            item(2, 0, "one"),
            item(2, 1, "sub"),
            item(2, 0, "two"),
            p("break"),
            item(2, 0, "three"),
            item(2, 1, "restarted"),
        ]
        .concat(),
        &format!("1.{GAP}one\na.{GAP}sub\n2.{GAP}two\nbreak\n3.{GAP}three\na.{GAP}restarted\n"),
    );
    // Level texts with other levels, start values and overrides
    assert_body(
        &[
            item(3, 0, "x"),
            item(3, 1, "y"),
            item(3, 1, "z"),
            item(4, 0, "own"),
            item(1, 0, "bullet"),
            item(0, 0, "numId 0 is no list"),
        ]
        .concat(),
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
    let imgs: &[PreviewImage] = &doc.get().images;
    assert_eq!(imgs.len(), 1);
    assert_eq!(imgs[0].max_width, 100); // 75 pt
    assert_eq!(imgs[0].data.len(), PNG.len());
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

fn not_a_document() {
    let mut zb = ZipBuilder::new(false);
    zb.add("mimetype", "application/vnd.oasis.opendocument.text", false);
    zb.add("content.xml", "<office:document-content/>", true);
    let zip = zip_of(zb.finish_vec()).expect("a ZIP archive");
    assert!(!docx_is_document(&zip));
    let err = to_preview(&zip, "x", None, 1000, false, 0.0).err().expect("an error");
    assert!(err.matches(gio::IOErrorEnum::InvalidData));
    assert!(docx_file_preview(b"/nonexistent.docx", b"x", None, 1000, false, 0.0).is_err());
}

fn malformed_xml() {
    let zip = zip_of(make_docx("<w:p><w:r><w:t>unclosed</w:r></w:p>", false)).expect("a ZIP archive");
    let err = to_preview(&zip, "x", None, 1000, false, 0.0).err().expect("an error");
    assert!(err.matches(glib::MarkupError::Parse));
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
    let zip = zip_of(zb.finish_vec()).expect("a ZIP archive");
    let doc = to_preview(&zip, "a5.docx", None, 100000, true, 1.0).expect("a preview");
    assert!(doc.get().paged);
    assert!(doc.text().contains("Word document · 2 pages"));
    // SAFETY: the GArray of PreviewImage the document keeps
    let imgs: &[PreviewImage] = &doc.get().images;
    assert_eq!(imgs.len(), 2);
    // A5: 419.55 x 595.3 pt at 1.6 pixels per point
    assert_eq!(imgs[0].width, 671);
    assert_eq!(imgs[0].height, 952);
}

// ---- docx_styles directly ----

fn styles_zip(styles: Option<&str>, theme: Option<&str>, numbering: Option<&str>) -> ZipReader {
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
    zip_of(zb.finish_vec()).expect("a ZIP archive")
}

fn styles_run(st: &DocxStyles, para: Option<&str>, run: Option<&str>) -> DocxRunProps {
    docx_styles_run(st, para.map(str::as_bytes), run.map(str::as_bytes))
}

fn styles_para(st: &DocxStyles, para: &str) -> DocxParaProps {
    docx_styles_para(st, Some(para.as_bytes()))
}

fn font(r: &DocxRunProps) -> Option<&str> {
    r.font.as_deref().map(|f| std::str::from_utf8(f).expect("UTF-8"))
}

fn props<'a>(pairs: &'a [(&'a str, &'a str)]) -> Vec<(&'a [u8], &'a [u8])> {
    pairs.iter().map(|(n, v)| (n.as_bytes(), v.as_bytes())).collect()
}

fn para_property(pp: &mut DocxParaProps, name: &str, attrs: &[(&str, &str)]) -> bool {
    docx_para_property(pp, name.as_bytes(), &props(attrs))
}

fn run_property(rp: &mut DocxRunProps, name: &str, attrs: &[(&str, &str)]) -> bool {
    docx_run_property(None, rp, name.as_bytes(), &props(attrs))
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
            if i == 16 {
                "<w:i/>"
            } else if i == 15 {
                "<w:b/>"
            } else {
                ""
            }
        ));
    }
    xml.push_str("</w:styles>");
    let theme = "<a:theme xmlns:a=\"urn:a\"><a:fontScheme><a:majorFont><a:latin typeface=\"Cambria\"/></a:majorFont>\
                 <a:minorFont><a:latin typeface=\"Calibri\"/></a:minorFont></a:fontScheme></a:theme>";
    let zip = styles_zip(Some(&xml), Some(theme), None);
    let st = docx_styles_read(&zip, Some(b"styles.xml"), Some(b"theme.xml"));

    // A heading style without formatting of its own: Word's look
    let r = styles_run(&st, Some("H2"), None);
    assert_eq!(r.size, 13.0);
    assert!(r.bold);
    assert_eq!(font(&r), Some("Calibri")); // the theme's minor font by default
    let p = styles_para(&st, "H2");
    assert_eq!(p.outline, 2);
    // Title: large, not bold, no outline level
    let r = styles_run(&st, Some("T"), None);
    assert_eq!(r.size, 28.0);
    assert!(!r.bold);
    let p = styles_para(&st, "T");
    assert_eq!(p.outline, 0);
    let p = styles_para(&st, "O");
    assert_eq!(p.outline, 4);
    // A basedOn cycle ends; the run style comes after the paragraph style
    let r = styles_run(&st, Some("A"), None);
    assert!(r.bold);
    assert!(r.italic);
    let r = styles_run(&st, Some("L0"), None);
    assert!(r.bold);
    assert!(!r.italic);
    // Theme font by name; shading does not replace a highlight; table
    // properties are skipped
    let r = styles_run(&st, None, Some("M"));
    assert_eq!(font(&r), Some("Cambria"));
    assert_eq!(r.highlight, 0xFFFF00);
    assert_eq!(r.size, 0.0);

    // Properties one by one
    let mut pp = DocxParaProps::default();
    assert!(para_property(&mut pp, "w:ilvl", &[("w:val", "20")]));
    assert_eq!(pp.ilvl, 8);
    assert!(para_property(&mut pp, "w:outlineLvl", &[("w:val", "9")]));
    assert_eq!(pp.outline, 0);
    assert!(!para_property(&mut pp, "w:keepNext", &[("w:val", "0")]));
    assert!(para_property(&mut pp, "w:ind", &[("w:start", "720"), ("w:hanging", "360"), ("w:firstLine", "100")]));
    assert_eq!(pp.left, 36.0);
    assert_eq!(pp.first, -18.0);
    let mut rp = DocxRunProps::default();
    assert!(run_property(&mut rp, "w:u", &[("w:val", "none")]));
    assert!(!rp.underline);
    assert!(run_property(&mut rp, "w:b", &[("w:val", "0")]));
    assert!(!rp.bold);
    assert!(rp.set & DOCX_RP_BOLD != 0);
    assert!(!run_property(&mut rp, "w:sz", &[("w:val", "0")])); // not a size
    assert!(rp.set & DOCX_RP_SIZE == 0);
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
    let mut num = docx_numbering_read(&zip, Some(b"numbering.xml"), None);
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
        let mut p = DocxParaProps::default();
        let mut r = DocxRunProps::default();
        let got = docx_numbering_label(&mut num, id, lvl, &mut p, &mut r).map(|l| String::from_utf8(l).expect("UTF-8"));
        assert_eq!(got.as_deref(), label, "item {i}");
        if i == 0 {
            assert_eq!(p.left, 36.0);
            assert_eq!(p.first, -18.0);
            assert_eq!(font(&r), Some("Arial"));
        }
    }
}
