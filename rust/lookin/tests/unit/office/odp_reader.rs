//! odp_reader, odp_styles, odp_geometry and odp_text: OpenDocument
//! presentations as slides.

use crate::support::garray::{items, ptr_item, ptr_len};
use crate::support::preview_doc::Doc;
use crate::support::slide::{
    Slide, SlideCell, SlideDeck, SlideParagraph, SlidePathStep, SlideRun, SlideShape, SLIDE_ALIGN_CENTER, SLIDE_ANCHOR_MIDDLE, SLIDE_GEOM_ELLIPSE,
    SLIDE_GEOM_PATH, SLIDE_NO_COLOR, SLIDE_PATH_CLOSE, SLIDE_PATH_CURVE,
};
use crate::support::zip_builder::ZipBuilder;
use crate::support::{borrowed, cstr, owned, Suite};
use glib::ffi::{g_array_free, g_bytes_get_size, g_bytes_unref, g_error_free, g_hash_table_lookup, GArray, GError, GHashTable, GPtrArray};
use lookin::office::odp_geometry::{odp_geometry_enhanced, odp_geometry_formula, odp_geometry_points, odp_geometry_svg_path, odp_geometry_viewbox};
use lookin::office::odp_reader::{odp_file_preview, odp_read_deck};
use lookin::office::odp_styles::{
    odp_cascade_add, odp_cascade_add_default, odp_cascade_append, odp_cascade_font_size, odp_cascade_get, odp_cascade_get_either,
    odp_cascade_get_explicit, odp_color, odp_first_family, odp_length, odp_list_label, odp_node_attr, odp_node_child, odp_node_find, odp_node_free,
    odp_node_is, odp_node_parse_text, odp_node_text, odp_percent, odp_styles_add, odp_styles_font, odp_styles_free, odp_styles_list, odp_styles_new,
    odp_styles_page_margins, odp_styles_page_size, odp_styles_style_list, odp_styles_template_part,
};
use lookin::office::slide_render::{slide_deck_free, slide_render_png, slide_shape_text, slide_table_cell};
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "odp",
    display: false,
    cases: &[
        ("values", values),
        ("styles", styles),
        ("tree_edges", tree_edges),
        ("values_edges", values_edges),
        ("styles_edges", styles_edges),
        ("svg_path", svg_path),
        ("enhanced", enhanced),
        ("svg_path_edges", svg_path_edges),
        ("enhanced_edges", enhanced_edges),
        ("fixture", fixture),
        ("deck", deck),
        ("preview", preview),
        ("errors", errors),
    ],
    ..Suite::BASE
};

// src/office/slide_render.h
const SLIDE_GEOM_LINE: c_int = 3;
const SLIDE_PATH_MOVE: c_int = 0;
const SLIDE_PATH_LINE: c_int = 1;
/// ODP_MAX_DRAWN of src/office/odp_reader.h
const ODP_MAX_DRAWN: c_uint = 20;
// src/office/odp_styles.h
const ODP_LIST_LEVELS: usize = 10;
const ODP_CASCADE_MAX: usize = 48;

/// OdpNode of src/office/odp_styles.h (the Rust keeps its fields private)
#[repr(C)]
struct OdpNode {
    name: *mut c_char,
    attr_names: *mut *mut c_char,
    attr_values: *mut *mut c_char,
    text: *mut c_char,
    children: *mut GPtrArray,
}

/// OdpListLevel of src/office/odp_styles.h
#[repr(C)]
struct OdpListLevel {
    set: c_int,
    numbered: c_int,
    bullet: *mut c_char,
    num_format: *mut c_char,
    num_prefix: *mut c_char,
    num_suffix: *mut c_char,
    start: c_int,
    space_before: f64,
    min_label_width: f64,
    label_alignment: c_int,
    margin_left: f64,
    text_indent: f64,
    font: *mut c_char,
    size_percent: f64,
    color: u32,
}

/// OdpList of src/office/odp_styles.h
#[repr(C)]
struct OdpList {
    levels: [OdpListLevel; ODP_LIST_LEVELS],
}

/// OdpGradient of src/office/odp_styles.h
#[repr(C)]
struct OdpGradient {
    start: u32,
    end: u32,
    angle: f64,
    axial: c_int,
    radial: c_int,
}

/// OdpStyles of src/office/odp_styles.h
#[repr(C)]
struct OdpStyles {
    styles: *mut GHashTable,
    defaults: *mut GHashTable,
    lists: *mut GHashTable,
    fonts: *mut GHashTable,
    gradients: *mut GHashTable,
    images: *mut GHashTable,
    layouts: *mut GHashTable,
    masters: *mut GHashTable,
    templates: *mut GHashTable,
    first_master: *mut c_char,
}

/// OdpCascade of src/office/odp_styles.h
#[repr(C)]
struct OdpCascade {
    chain: [*const c_void; ODP_CASCADE_MAX],
    n: c_uint,
}

impl OdpCascade {
    fn new() -> OdpCascade {
        OdpCascade { chain: [null(); ODP_CASCADE_MAX], n: 0 }
    }
}

/// OdpEnhanced of src/office/odp_geometry.h
#[repr(C)]
struct OdpEnhanced {
    path: *const c_char,
    modifiers: *const c_char,
    eq_names: *const *const c_char,
    eq_formulas: *const *const c_char,
    n_equations: c_uint,
    box_: [f64; 4],
    width: f64,
    height: f64,
}

macro_rules! ns {
    () => {
        "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
         xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
         xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
         xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" \
         xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" \
         xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" \
         xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" \
         xmlns:presentation=\"urn:oasis:names:tc:opendocument:xmlns:presentation:1.0\""
    };
}

/// A 1x1 PNG
const PNG: [u8; 70] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
    0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf,
    0xc0, 0xf0, 0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60,
    0x82,
];

const STYLES: &str = concat!(
    "<office:document-styles ",
    ns!(),
    ">\
     <office:font-face-decls><style:font-face style:name=\"Body1\" svg:font-family=\"'DejaVu Sans', Arial\"/>\
     </office:font-face-decls>\
     <office:styles>\
     <style:default-style style:family=\"graphic\"><style:graphic-properties draw:fill-color=\"#729fcf\"/>\
     <style:text-properties style:font-name=\"Body1\" fo:font-size=\"24pt\" style:use-window-font-color=\"true\"/>\
     </style:default-style>\
     <style:style style:name=\"standard\" style:family=\"graphic\"><style:graphic-properties draw:stroke=\"solid\" \
     svg:stroke-color=\"#3465a4\" draw:fill=\"solid\" draw:fill-color=\"#729fcf\"/></style:style>\
     <draw:fill-image draw:name=\"Dots\" xlink:href=\"Pictures/dot.png\"/>\
     <table:table-template table:name=\"blue\"><table:first-row table:style-name=\"head\"/>\
     <table:body table:style-name=\"cell\"/></table:table-template>\
     <style:style style:name=\"head\" style:family=\"table-cell\"><style:graphic-properties draw:fill=\"solid\" \
     draw:fill-color=\"#5983b0\"/><style:paragraph-properties fo:border=\"0.03cm solid #ffffff\"/>\
     <style:text-properties fo:color=\"#ffffff\"/></style:style>\
     <style:style style:name=\"cell\" style:family=\"table-cell\"><style:graphic-properties draw:fill=\"solid\" \
     draw:fill-color=\"#dee6ef\"/></style:style>\
     </office:styles>\
     <office:automatic-styles>\
     <style:page-layout style:name=\"PM1\"><style:page-layout-properties fo:page-width=\"25.4cm\" \
     fo:page-height=\"19.05cm\"/></style:page-layout>\
     <style:style style:name=\"Mdp1\" style:family=\"drawing-page\"><style:drawing-page-properties draw:fill=\"solid\" \
     draw:fill-color=\"#102030\" presentation:display-footer=\"true\" presentation:display-page-number=\"true\"/>\
     </style:style>\
     <style:style style:name=\"Mgr1\" style:family=\"graphic\" style:parent-style-name=\"standard\">\
     <style:graphic-properties draw:stroke=\"none\" draw:fill-color=\"#ff0000\" draw:opacity=\"20%\"/></style:style>\
     <style:style style:name=\"Mgr2\" style:family=\"graphic\" style:parent-style-name=\"standard\">\
     <style:graphic-properties draw:stroke=\"none\" draw:fill=\"bitmap\" draw:fill-image-name=\"Dots\" \
     style:repeat=\"repeat\" draw:fill-image-width=\"0.254cm\" draw:fill-image-height=\"0.254cm\" \
     draw:shadow=\"visible\" draw:shadow-opacity=\"50%\"/></style:style>\
     </office:automatic-styles>\
     <office:master-styles><style:master-page style:name=\"Deep\" style:page-layout-name=\"PM1\" \
     draw:style-name=\"Mdp1\">\
     <draw:rect draw:style-name=\"Mgr1\" svg:x=\"0cm\" svg:y=\"0cm\" svg:width=\"2.54cm\" svg:height=\"2.54cm\"/>\
     <draw:custom-shape draw:style-name=\"Mgr2\" svg:x=\"2.54cm\" svg:y=\"0cm\" svg:width=\"2.54cm\" \
     svg:height=\"2.54cm\"><draw:enhanced-geometry svg:viewBox=\"0 0 21600 21600\" draw:type=\"ellipse\" \
     draw:enhanced-path=\"U 10800 10800 10800 10800 0 360 Z N\"/></draw:custom-shape>\
     <draw:frame presentation:style-name=\"Deep-title\" svg:x=\"1cm\" svg:y=\"1cm\" svg:width=\"20cm\" \
     svg:height=\"3cm\" presentation:class=\"title\" presentation:placeholder=\"true\"><draw:text-box/></draw:frame>\
     <draw:frame presentation:style-name=\"Deep-outline1\" svg:x=\"2cm\" svg:y=\"5cm\" svg:width=\"21cm\" \
     svg:height=\"12cm\" presentation:class=\"outline\" presentation:placeholder=\"true\"><draw:text-box/>\
     </draw:frame>\
     <draw:frame presentation:style-name=\"Deep-title\" svg:x=\"1cm\" svg:y=\"18cm\" svg:width=\"10cm\" \
     svg:height=\"1cm\" presentation:class=\"footer\"><draw:text-box><text:p><presentation:footer/></text:p>\
     </draw:text-box></draw:frame>\
     <draw:frame presentation:style-name=\"Deep-title\" svg:x=\"20cm\" svg:y=\"18cm\" svg:width=\"4cm\" \
     svg:height=\"1cm\" presentation:class=\"page-number\"><draw:text-box><text:p><text:page-number>&lt;number&gt;\
     </text:page-number></text:p></draw:text-box></draw:frame>\
     </style:master-page></office:master-styles>\
     </office:document-styles>"
);

const CONTENT: &str = concat!(
    "<office:document-content ",
    ns!(),
    ">\
     <office:automatic-styles>\
     <style:style style:name=\"Deep-title\" style:family=\"presentation\"><style:graphic-properties \
     draw:stroke=\"none\" draw:fill=\"none\" draw:textarea-vertical-align=\"middle\" style:shrink-to-fit=\"true\"/>\
     <style:paragraph-properties fo:text-align=\"center\"/><style:text-properties fo:font-size=\"40pt\" \
     fo:font-weight=\"bold\"/></style:style>\
     <style:style style:name=\"Deep-outline1\" style:family=\"presentation\"><style:graphic-properties \
     draw:stroke=\"none\" draw:fill=\"none\"><text:list-style style:name=\"Deep-outline1\">\
     <text:list-level-style-bullet text:level=\"1\" text:bullet-char=\"\u{25cf}\"><style:list-level-properties \
     text:space-before=\"0.3cm\" text:min-label-width=\"0.9cm\"/><style:text-properties fo:font-size=\"45%\"/>\
     </text:list-level-style-bullet><text:list-level-style-bullet text:level=\"2\" text:bullet-char=\"\u{2013}\">\
     <style:list-level-properties text:space-before=\"1.5cm\" text:min-label-width=\"0.9cm\"/>\
     </text:list-level-style-bullet></text:list-style></style:graphic-properties>\
     <style:paragraph-properties fo:margin-top=\"0.5cm\"/><style:text-properties fo:font-size=\"32pt\" \
     fo:color=\"#eeeeee\"/></style:style>\
     <style:style style:name=\"Deep-outline2\" style:family=\"presentation\" style:parent-style-name=\"Deep-outline1\">\
     <style:text-properties fo:font-size=\"80%\"/></style:style>\
     <style:style style:name=\"pr1\" style:family=\"presentation\" style:parent-style-name=\"Deep-title\"/>\
     <style:style style:name=\"pr2\" style:family=\"presentation\" style:parent-style-name=\"Deep-outline1\"/>\
     <style:style style:name=\"T1\" style:family=\"text\"><style:text-properties fo:font-style=\"italic\" \
     fo:color=\"#ffcc00\" style:text-position=\"super 58%\"/></style:style>\
     <style:style style:name=\"gr1\" style:family=\"graphic\" style:parent-style-name=\"standard\">\
     <style:graphic-properties draw:fill-color=\"#000080\" draw:stroke=\"dash\" svg:stroke-width=\"0.1cm\"/>\
     </style:style>\
     <style:style style:name=\"gr2\" style:family=\"graphic\" style:parent-style-name=\"standard\"/>\
     <style:style style:name=\"gr3\" style:family=\"graphic\"><style:graphic-properties draw:stroke=\"none\" \
     draw:fill=\"none\"/></style:style>\
     <text:list-style style:name=\"N1\"><text:list-level-style-number text:level=\"1\" style:num-format=\"i\" \
     style:num-suffix=\".\" text:start-value=\"3\"><style:list-level-properties text:min-label-width=\"1cm\"/>\
     </text:list-level-style-number></text:list-style>\
     </office:automatic-styles>\
     <office:body><office:presentation>\
     <presentation:footer-decl presentation:name=\"ftr1\">Lookin talks</presentation:footer-decl>\
     <draw:page draw:name=\"one\" draw:master-page-name=\"Deep\" presentation:use-footer-name=\"ftr1\">\
     <draw:frame presentation:style-name=\"pr1\" svg:x=\"1cm\" svg:y=\"1cm\" svg:width=\"20cm\" svg:height=\"3cm\" \
     presentation:class=\"title\"><draw:text-box><text:p>Deep <text:span text:style-name=\"T1\">dive</text:span>\
     </text:p></draw:text-box></draw:frame>\
     <draw:frame presentation:style-name=\"pr2\" svg:x=\"2cm\" svg:y=\"5cm\" svg:width=\"21cm\" svg:height=\"12cm\" \
     presentation:class=\"outline\"><draw:text-box><text:list><text:list-item><text:p>First   point</text:p>\
     <text:list><text:list-item><text:p>Detail<text:s text:c=\"2\"/>here</text:p></text:list-item></text:list>\
     </text:list-item></text:list><text:list text:style-name=\"N1\"><text:list-item><text:p>Third</text:p>\
     </text:list-item><text:list-item><text:p>Fourth</text:p></text:list-item></text:list>\
     <text:list text:style-name=\"N1\" text:continue-numbering=\"true\"><text:list-item><text:p>Fifth</text:p>\
     </text:list-item></text:list><text:list text:style-name=\"N1\"><text:list-item><text:p>Again</text:p>\
     </text:list-item></text:list></draw:text-box>\
     </draw:frame>\
     <draw:custom-shape draw:style-name=\"gr1\" svg:width=\"4cm\" svg:height=\"2cm\" \
     draw:transform=\"rotate (-1.5707963267949) translate (10cm 2cm)\"><text:p>Turned</text:p>\
     <draw:enhanced-geometry svg:viewBox=\"0 0 21600 21600\" draw:type=\"isosceles-triangle\" \
     draw:modifiers=\"5400\" draw:enhanced-path=\"M ?f0 0 L 21600 21600 0 21600 Z N\">\
     <draw:equation draw:name=\"f0\" draw:formula=\"$0 \"/></draw:enhanced-geometry></draw:custom-shape>\
     <draw:path draw:style-name=\"gr2\" svg:x=\"1cm\" svg:y=\"15cm\" svg:width=\"3cm\" svg:height=\"1cm\" \
     svg:viewBox=\"0 0 3000 1000\" svg:d=\"M0 1000c1000-1000 2000-1000 3000 0\"/>\
     <draw:line draw:style-name=\"gr2\" svg:x1=\"5cm\" svg:y1=\"16cm\" svg:x2=\"3cm\" svg:y2=\"15cm\"/>\
     <draw:frame draw:style-name=\"gr2\" svg:x=\"12cm\" svg:y=\"10cm\" svg:width=\"8cm\" svg:height=\"2cm\">\
     <table:table table:template-name=\"blue\" table:use-first-row-styles=\"true\">\
     <table:table-column table:number-columns-repeated=\"2\"/>\
     <table:table-row><table:table-cell table:number-columns-spanned=\"2\"><text:p>Head</text:p></table:table-cell>\
     <table:covered-table-cell/></table:table-row>\
     <table:table-row><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell><text:p>b</text:p>\
     </table:table-cell></table:table-row></table:table></draw:frame>\
     <draw:frame draw:style-name=\"gr3\" svg:x=\"20cm\" svg:y=\"14cm\" svg:width=\"2cm\" svg:height=\"2cm\">\
     <draw:image xlink:href=\"Pictures/chart.svm\"/><draw:image xlink:href=\"Pictures/dot.png\"/></draw:frame>\
     <presentation:notes><draw:page-thumbnail/><draw:frame presentation:class=\"notes\"><draw:text-box>\
     <text:p>Say hello</text:p></draw:text-box></draw:frame></presentation:notes>\
     </draw:page>\
     </office:presentation></office:body></office:document-content>"
);

/// A temporary .odp file, deleted with it
struct TmpOdp(std::path::PathBuf);

impl Drop for TmpOdp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_odp(content: &str, styles: Option<&str>) -> TmpOdp {
    let mut zb = ZipBuilder::new(false);
    zb.add("mimetype", "application/vnd.oasis.opendocument.presentation", false);
    zb.add("content.xml", content, true);
    if let Some(s) = styles {
        zb.add("styles.xml", s, true);
    }
    zb.add_full("Pictures/dot.png", &PNG, false, 0);
    let bytes = zb.finish_vec();
    let mut path: *mut c_char = null_mut();
    // SAFETY: a template C string; the path handed over; the descriptor
    // closed
    let fd = unsafe { glib::ffi::g_file_open_tmp(c"odp-XXXXXX.odp".as_ptr(), &mut path, null_mut()) };
    assert!(fd >= 0);
    // SAFETY: as above
    unsafe { libc::close(fd) };
    // SAFETY: the path of g_file_open_tmp(), handed over
    let path = unsafe { owned(path) }.unwrap();
    std::fs::write(&path, bytes).unwrap();
    TmpOdp(path.into())
}

fn s<'a>(p: *const c_char) -> Option<&'a str> {
    // SAFETY: NULL or a string of a live model
    unsafe { borrowed(p) }
}

fn shapes(slide: &Slide) -> impl Iterator<Item = &SlideShape> {
    // SAFETY: the slide's shapes, of the header's layout
    (0..unsafe { ptr_len(slide.shapes) }).map(move |i| unsafe { ptr_item::<SlideShape>(slide.shapes, i) })
}

fn shape_with_text<'a>(slide: &'a Slide, prefix: &str) -> Option<&'a SlideShape> {
    shapes(slide).find(|sh| {
        // SAFETY: a live shape; the text handed over
        let text = unsafe { owned(slide_shape_text((*sh as *const SlideShape).cast())) }.unwrap();
        text.starts_with(prefix)
    })
}

fn para(sh: &SlideShape, i: usize) -> &SlideParagraph {
    // SAFETY: the shape's paragraphs
    unsafe { ptr_item(sh.paragraphs, i) }
}

fn run(sh: &SlideShape, p: usize, r: usize) -> &SlideRun {
    // SAFETY: the paragraph's runs
    unsafe { ptr_item(para(sh, p).runs, r) }
}

fn near(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() <= eps, "{a} != {b}");
}

fn opt_c(v: Option<&str>) -> Option<CString> {
    v.map(cstr)
}

fn optp(v: &Option<CString>) -> *const c_char {
    v.as_ref().map_or(null(), |v| v.as_ptr())
}

fn length(v: Option<&str>, fallback: f64) -> f64 {
    let c = opt_c(v);
    // SAFETY: NULL or a C string
    unsafe { odp_length(optp(&c), fallback) }
}

fn color(v: &str, fallback: u32) -> u32 {
    let c = cstr(v);
    // SAFETY: a C string
    unsafe { odp_color(c.as_ptr(), fallback) }
}

fn percent(v: &str) -> f64 {
    let c = cstr(v);
    // SAFETY: a C string
    unsafe { odp_percent(c.as_ptr()) }
}

fn first_family(v: Option<&str>) -> Option<String> {
    let c = opt_c(v);
    // SAFETY: NULL or a C string; the family handed over
    unsafe { owned(odp_first_family(optp(&c))) }
}

// ---- Values and styles ----

fn values() {
    near(length(Some("2.54cm"), 0.0), 72.0, 1e-9);
    near(length(Some("25.4mm"), 0.0), 72.0, 1e-9);
    near(length(Some("1in"), 0.0), 72.0, 1e-9);
    assert_eq!(length(Some("12pt"), 0.0), 12.0);
    assert_eq!(length(Some("wide"), 5.0), 5.0);
    assert_eq!(length(None, 7.0), 7.0);
    assert_eq!(color("#1a2B3c", 0), 0x1A2B3C);
    assert_eq!(color("red", 9), 9);
    assert_eq!(percent("45%"), 0.45);
    assert_eq!(percent("12pt"), -1.0);
    assert_eq!(first_family(Some("'Noto Sans', Arial")).as_deref(), Some("Noto Sans"));
}

/// A parsed tree, freed with it (g_autoptr(OdpNode))
struct Node(*mut OdpNode);

impl Drop for Node {
    fn drop(&mut self) {
        // SAFETY: a tree of ours, freed once (NULL allowed)
        unsafe { odp_node_free(self.0.cast()) };
    }
}

fn parse(xml: &str, error: &mut *mut GError) -> Node {
    let c = cstr(xml);
    // SAFETY: a C string; an error slot of ours; the tree handed over
    Node(unsafe { odp_node_parse_text(c.as_ptr(), -1, (error as *mut *mut GError).cast()) }.cast())
}

/// Styles, freed with them (g_autoptr(OdpStyles))
struct Styles(*mut OdpStyles);

impl Drop for Styles {
    fn drop(&mut self) {
        // SAFETY: styles of ours, freed once
        unsafe { odp_styles_free(self.0.cast()) };
    }
}

impl Styles {
    fn new() -> Styles {
        // the styles handed over
        Styles(odp_styles_new().cast())
    }
    fn add(&self, root: &Node) {
        // SAFETY: live styles; a live tree (kept while the styles live)
        unsafe { odp_styles_add(self.0.cast(), root.0.cast()) };
    }
    fn get(&self) -> &OdpStyles {
        // SAFETY: live styles of the header's layout
        unsafe { &*self.0 }
    }
    fn font(&self, face: Option<&str>) -> Option<&str> {
        let c = opt_c(face);
        // SAFETY: live styles; NULL or a C string; a family they keep
        s(unsafe { odp_styles_font(self.0.cast(), optp(&c)) })
    }
    fn list(&self, name: &str) -> Option<&OdpList> {
        let c = cstr(name);
        // SAFETY: live styles; a C string; NULL or a list they keep
        unsafe { (odp_styles_list(self.0.cast(), c.as_ptr()) as *const OdpList).as_ref() }
    }
    fn style_list(&self, family: &str, name: &str) -> Option<&OdpList> {
        let (f, n) = (cstr(family), cstr(name));
        // SAFETY: as above
        unsafe { (odp_styles_style_list(self.0.cast(), f.as_ptr(), n.as_ptr()) as *const OdpList).as_ref() }
    }
    fn page_size(&self, master: &str, w: &mut f64, h: &mut f64) -> bool {
        let m = cstr(master);
        // SAFETY: live styles; a C string; outputs of ours
        unsafe { odp_styles_page_size(self.0.cast(), m.as_ptr(), w, h) != 0 }
    }
    fn page_margins(&self, master: Option<&str>, m: &mut [f64; 4]) -> bool {
        let c = opt_c(master);
        // SAFETY: live styles; NULL or a C string; 4 doubles of ours
        unsafe { odp_styles_page_margins(self.0.cast(), optp(&c), m.as_mut_ptr()) != 0 }
    }
    fn gradient(&self, name: &std::ffi::CStr) -> &OdpGradient {
        // SAFETY: the styles' table of OdpGradient
        unsafe { &*(g_hash_table_lookup(self.get().gradients, name.as_ptr().cast()) as *const OdpGradient) }
    }
}

fn cascade_add(c: &mut OdpCascade, st: &Styles, family: &str, name: &str) {
    let (f, n) = (cstr(family), cstr(name));
    // SAFETY: a cascade of the header's layout; live styles; C strings
    unsafe { odp_cascade_add((c as *mut OdpCascade).cast(), st.0.cast(), f.as_ptr(), n.as_ptr()) };
}

fn cascade_add_default(c: &mut OdpCascade, st: &Styles, family: &str) {
    let f = cstr(family);
    // SAFETY: as above
    unsafe { odp_cascade_add_default((c as *mut OdpCascade).cast(), st.0.cast(), f.as_ptr()) };
}

fn cascade_font_size(c: &OdpCascade, fallback: f64) -> f64 {
    // SAFETY: a cascade of the header's layout
    unsafe { odp_cascade_font_size((c as *const OdpCascade).cast(), fallback) }
}

fn cascade_get<'a>(c: &'a OdpCascade, key: &str) -> Option<&'a str> {
    let k = cstr(key);
    // SAFETY: a cascade of the header's layout; a C string; a value of its styles
    s(unsafe { odp_cascade_get((c as *const OdpCascade).cast(), k.as_ptr()) })
}

fn cascade_get_explicit<'a>(c: &'a OdpCascade, key: &str) -> Option<&'a str> {
    let k = cstr(key);
    // SAFETY: as above
    s(unsafe { odp_cascade_get_explicit((c as *const OdpCascade).cast(), k.as_ptr()) })
}

fn cascade_get_either<'a>(c: &'a OdpCascade, key: &str, other: &str, second: &mut c_int) -> Option<&'a str> {
    let (k, o) = (cstr(key), cstr(other));
    // SAFETY: as above; an output of ours
    s(unsafe { odp_cascade_get_either((c as *const OdpCascade).cast(), k.as_ptr(), o.as_ptr(), second) })
}

fn node_text(n: *const OdpNode) -> String {
    // SAFETY: NULL or a live node; the text handed over
    unsafe { owned(odp_node_text(n.cast())) }.unwrap()
}

fn node_find(n: *const OdpNode, name: &str) -> *mut OdpNode {
    let c = cstr(name);
    // SAFETY: a live node; a C string
    unsafe { odp_node_find(n.cast(), c.as_ptr()) }.cast()
}

fn node_child(n: *const OdpNode, name: &str) -> *mut OdpNode {
    let c = cstr(name);
    // SAFETY: a live node; a C string
    unsafe { odp_node_child(n.cast(), c.as_ptr()) }.cast()
}

fn styles() {
    let mut error: *mut GError = null_mut();
    let root = parse(STYLES, &mut error);
    assert!(error.is_null());
    let content = parse(CONTENT, &mut error);
    assert!(error.is_null());
    let st = Styles::new();
    st.add(&root);
    st.add(&content);
    let (mut w, mut h) = (0.0, 0.0);
    assert!(st.page_size("Deep", &mut w, &mut h));
    near(w, 720.0, 1e-9);
    near(h, 540.0, 1e-9);
    assert_eq!(st.font(Some("Body1")), Some("DejaVu Sans"));
    assert_eq!(s(st.get().first_master), Some("Deep"));
    // SAFETY: live styles; C strings; a name they keep
    assert_eq!(s(unsafe { odp_styles_template_part(st.0.cast(), c"blue".as_ptr(), c"first-row".as_ptr()) }), Some("head"));

    // Parents, then the defaults; relative sizes
    let mut c = OdpCascade::new();
    cascade_add(&mut c, &st, "presentation", "Deep-outline2");
    cascade_add_default(&mut c, &st, "graphic");
    near(cascade_font_size(&c, 18.0), 25.6, 1e-9);
    assert_eq!(cascade_get(&c, "fo:color"), Some("#eeeeee"));
    assert_eq!(cascade_get(&c, "style:font-name"), Some("Body1"));
    assert!(cascade_get_explicit(&c, "style:font-name").is_none());
    let list = st.style_list("presentation", "Deep-outline2").unwrap();
    assert_eq!(s(list.levels[1].bullet), Some("\u{2013}"));
    assert_eq!(list.levels[0].size_percent, 0.45);

    assert_eq!(node_text(node_find(content.0, "presentation:notes")), "Say hello");
}

fn take_error(error: &mut *mut GError, domain: glib::ffi::GQuark, code: c_int) {
    assert!(!error.is_null());
    // SAFETY: the error of ours, freed once
    unsafe {
        assert_eq!((**error).domain, domain);
        assert_eq!((**error).code, code);
        g_error_free(*error);
    }
    *error = null_mut();
}

fn clear_error(error: &mut *mut GError) {
    assert!(!error.is_null());
    // SAFETY: the error of ours, freed once
    unsafe { g_error_free(*error) };
    *error = null_mut();
}

fn tree_edges() {
    let mut error: *mut GError = null_mut();
    // Blank runs are kept inside text:* only; adjacent runs join
    let root = parse(
        "<a> <text:p>x<text:s/>y<text:tab/>z<text:line-break/>w &amp; v</text:p>\
         <text:p> </text:p><text:h>T</text:h><b k=\"1\" j=\"2\"> </b></a>",
        &mut error,
    );
    assert!(error.is_null());
    // SAFETY: the tree's nodes, of the header's layout
    unsafe {
        let r = &*root.0;
        assert_eq!(ptr_len(r.children), 4);
        let p: &OdpNode = ptr_item(r.children, 0);
        let last: &OdpNode = ptr_item(p.children, ptr_len(p.children) - 1);
        assert!(last.name.is_null());
        assert_eq!(s(last.text), Some("w & v"));
        assert_eq!(node_text(root.0), "x y\tz\nw & v\n \nT");
        let b = node_child(root.0, "b");
        assert_eq!(ptr_len((*b).children), 0);
        assert_eq!(s(odp_node_attr(b.cast(), c"j".as_ptr())), Some("2"));
        assert!(odp_node_attr(b.cast(), c"x".as_ptr()).is_null());
        assert!(odp_node_attr(null(), c"x".as_ptr()).is_null());
        assert!(odp_node_is(b.cast(), c"b".as_ptr()) != 0);
        assert!(odp_node_is((last as *const OdpNode).cast(), c"b".as_ptr()) == 0);
        assert!(!node_find(root.0, "text:s").is_null());
        assert!(node_child(root.0, "text:s").is_null());
    }
    assert_eq!(node_text(null()), "");

    // 256 levels at most; empty and broken documents fail
    let mut deep = "<d>".repeat(256) + &"</d>".repeat(256);
    let ok = parse(&deep, &mut error);
    assert!(error.is_null());
    drop(ok);
    deep = format!("<d>{deep}</d>");
    assert!(parse(&deep, &mut error).0.is_null());
    // SAFETY: the domain of markup errors
    take_error(&mut error, unsafe { glib::ffi::g_markup_error_quark() }, glib::ffi::G_MARKUP_ERROR_INVALID_CONTENT);
    assert!(parse("  ", &mut error).0.is_null());
    // SAFETY: as above
    take_error(&mut error, unsafe { glib::ffi::g_markup_error_quark() }, glib::ffi::G_MARKUP_ERROR_EMPTY);
    assert!(parse("<a><b></a>", &mut error).0.is_null());
    clear_error(&mut error);
}

fn label(l: &OdpListLevel, n: c_int) -> Option<String> {
    // SAFETY: a level of the header's layout; the label handed over
    unsafe { owned(odp_list_label((l as *const OdpListLevel).cast(), n)) }
}

fn values_edges() {
    assert_eq!(length(Some(" 4 pt"), 0.0), 4.0);
    assert_eq!(length(Some("2pc"), 0.0), 24.0);
    assert_eq!(length(Some("16px"), 0.0), 12.0);
    assert_eq!(length(Some("3"), 0.0), 3.0);
    assert_eq!(length(Some("5em"), -2.0), -2.0);
    assert_eq!(length(Some("1e400cm"), -2.0), -2.0);
    assert_eq!(length(Some(""), -2.0), -2.0);
    assert_eq!(color("#12345", 9), 9);
    assert_eq!(color("#1234567", 9), 9);
    assert_eq!(color("#gggggg", 9), 9);
    assert_eq!(percent("%"), -1.0);
    assert_eq!(percent("-20%"), -0.2);
    assert!(first_family(Some(" , y")).is_none());
    assert!(first_family(Some("\"\"")).is_none());
    assert!(first_family(None).is_none());
    assert_eq!(first_family(Some("'")).as_deref(), Some("'"));
    assert_eq!(first_family(Some(" \"Q\" ")).as_deref(), Some("Q"));

    // Labels: letters past z, roman numerals clamped to 1..3999
    // SAFETY: a plain struct, all zeros ({ 0 } in the C)
    let mut l: OdpListLevel = unsafe { std::mem::zeroed() };
    let cases: [(Option<&str>, c_int, &str); 12] = [
        (Some("a"), 26, "z"),
        (Some("a"), 27, "aa"),
        (Some("A"), 52, "AZ"),
        (Some("a"), 703, "aaa"),
        (Some("a"), 0, ""),
        (Some("i"), 4, "iv"),
        (Some("I"), 1994, "MCMXCIV"),
        (Some("i"), 0, "i"),
        (Some("I"), 5000, "MMMCMXCIX"),
        (Some(""), 3, ""),
        (None, 12, "12"),
        (Some("x"), -3, "-3"),
    ];
    for (format, n, want) in cases {
        let f = opt_c(format);
        l.num_format = optp(&f).cast_mut();
        assert_eq!(label(&l, n).as_deref(), Some(want), "{format:?} {n}");
    }
    let (one, open, close) = (cstr("1"), cstr("("), cstr(")"));
    l.num_format = one.as_ptr().cast_mut();
    l.num_prefix = open.as_ptr().cast_mut();
    l.num_suffix = close.as_ptr().cast_mut();
    assert_eq!(label(&l, 7).as_deref(), Some("(7)"));
}

fn styles_edges() {
    let mut x = String::from(concat!(
        "<office:document-styles ",
        ns!(),
        "><office:font-face-decls>\
         <style:font-face style:name=\"F0\" svg:font-family=\"'Open Sans', Arial\"/>\
         <style:font-face style:name=\"F1\" svg:font-family=\"\"/></office:font-face-decls>\
         <office:styles>\
         <text:list-style style:name=\"L\">\
         <text:list-level-style-number text:level=\"2\" style:num-format=\"A\" text:start-value=\"3\" \
         style:num-suffix=\".\"><style:list-level-properties text:space-before=\"1in\" \
         text:list-level-position-and-space-mode=\"label-alignment\">\
         <style:list-level-label-alignment fo:margin-left=\"2pt\" fo:text-indent=\"-1pt\"/>\
         </style:list-level-properties><style:text-properties style:font-name=\"F0\" \
         fo:font-size=\"50%\" fo:color=\"#102030\"/></text:list-level-style-number>\
         <text:list-level-style-image text:level=\"3\"><style:text-properties \
         style:use-window-font-color=\"true\" fo:color=\"#102030\"/></text:list-level-style-image>\
         <text:list-level-style-bullet text:level=\"11\" text:bullet-char=\"-\"/>\
         <text:list-level-style-bullet text:level=\"10\" text:bullet-char=\"\"/>\
         </text:list-style>\
         <draw:gradient draw:name=\"g1\" draw:angle=\"450\" draw:style=\"axial\"/>\
         <draw:gradient draw:name=\"g2\" draw:angle=\"50grad\" draw:style=\"ellipsoid\" \
         draw:start-color=\"#ff0000\" draw:end-color=\"bad\"/>\
         <draw:gradient draw:name=\"g3\" draw:angle=\"30deg\" draw:style=\"linear\"/>\
         <style:default-style style:family=\"text\"><style:text-properties fo:color=\"#000000\" \
         fo:font-size=\"10pt\"/></style:default-style>\
         <style:style style:family=\"text\" style:name=\"A\" style:parent-style-name=\"A\">\
         <style:text-properties fo:font-size=\"200%\"/><style:paragraph-properties>\
         <text:list-style style:name=\"In\"><text:list-level-style-bullet text:bullet-char=\"*\"/>\
         </text:list-style></style:paragraph-properties></style:style>"
    ));
    // A chain of 20 parents: only 16 are followed
    for i in 0..20 {
        x.push_str(&format!(
            "<style:style style:family=\"text\" style:name=\"S{i}\" style:parent-style-name=\"S{}\">\
             <style:text-properties fo:font-size=\"{}\" fo:margin-left=\"{i}\"/></style:style>",
            i + 1,
            if i == 16 { "20pt" } else { "100%" }
        ));
    }
    x.push_str(
        "</office:styles><office:automatic-styles><style:page-layout style:name=\"P\">\
         <style:page-layout-properties fo:page-width=\"10in\" fo:page-height=\"5in\" \
         fo:margin-top=\"1cm\"/></style:page-layout>\
         <style:page-layout style:name=\"Bad\"><style:page-layout-properties fo:page-width=\"0\" \
         fo:page-height=\"5in\"/></style:page-layout></office:automatic-styles>\
         <office:master-styles><style:master-page style:name=\"M\" style:page-layout-name=\"P\"/>\
         <style:master-page style:name=\"N\" style:page-layout-name=\"Bad\"/>\
         </office:master-styles></office:document-styles>",
    );
    let mut error: *mut GError = null_mut();
    let root = parse(&x, &mut error);
    assert!(error.is_null());
    let st = Styles::new();
    st.add(&root);
    assert_eq!(st.font(Some("F0")), Some("Open Sans"));
    assert!(st.font(Some("F1")).is_none());
    assert!(st.font(None).is_none());

    let l = st.list("L").unwrap();
    let v = &l.levels[1];
    assert!(v.set != 0 && v.numbered != 0);
    assert_eq!(v.start, 3);
    assert_eq!(v.space_before, 72.0);
    assert!(v.label_alignment != 0);
    assert_eq!(v.margin_left, 2.0);
    assert_eq!(v.text_indent, -1.0);
    assert_eq!(s(v.font), Some("Open Sans"));
    assert_eq!(v.size_percent, 0.5);
    assert_eq!(v.color, 0x102030);
    assert_eq!(label(v, 28).as_deref(), Some("AB."));
    assert_eq!(s(l.levels[2].bullet), Some("\u{2022}"));
    assert_eq!(l.levels[2].color, 0xFFFFFFFF);
    assert!(l.levels[9].set != 0);
    assert!(l.levels[9].bullet.is_null());
    assert!(l.levels[0].set == 0);
    // A list inside properties, found through the style (even a cycle)
    let inner = st.style_list("text", "A").unwrap();
    assert!(std::ptr::eq(inner, st.list("In").unwrap()));
    assert_eq!(s(inner.levels[0].bullet), Some("*"));
    assert!(st.style_list("text", "S0").is_none());
    assert!(st.style_list("paragraph", "A").is_none());

    let g1 = st.gradient(c"g1");
    let g2 = st.gradient(c"g2");
    let g3 = st.gradient(c"g3");
    assert_eq!(g1.angle, 45.0);
    assert!(g1.axial != 0 && g1.radial == 0);
    assert_eq!(g2.angle, 45.0);
    assert!(g2.axial == 0 && g2.radial != 0);
    assert_eq!(g2.start, 0xFF0000);
    assert_eq!(g2.end, 0xFFFFFF);
    assert_eq!(g3.angle, 30.0);
    assert!(g3.radial == 0);

    let (mut w, mut h) = (0.0, 0.0);
    let mut m = [0.0f64; 4];
    assert!(st.page_size("M", &mut w, &mut h));
    assert_eq!(w, 720.0);
    assert_eq!(h, 360.0);
    assert!(st.page_margins(Some("M"), &mut m));
    near(m[0], 72.0 / 2.54, 1e-9);
    assert_eq!(m[1], 56.7);
    assert!(!st.page_size("N", &mut w, &mut h));
    assert!(!st.page_margins(None, &mut m));
    assert_eq!(s(st.get().first_master), Some("M"));

    // Parents: 16 at most, so S16's 20pt is out of reach
    let mut c = OdpCascade::new();
    cascade_add(&mut c, &st, "text", "S0");
    assert_eq!(c.n, 16);
    assert_eq!(cascade_font_size(&c, 12.0), 12.0);
    cascade_add_default(&mut c, &st, "text");
    assert_eq!(cascade_font_size(&c, 12.0), 10.0);
    assert_eq!(cascade_get(&c, "fo:color"), Some("#000000"));
    assert!(cascade_get_explicit(&c, "fo:color").is_none());
    let mut second: c_int = 1;
    assert_eq!(cascade_get_either(&c, "fo:color", "fo:margin-left", &mut second), Some("0"));
    assert!(second != 0);
    assert_eq!(cascade_get_either(&c, "fo:margin-left", "fo:color", &mut second), Some("0"));
    assert!(second == 0);
    assert!(cascade_get_either(&c, "none", "nada", &mut second).is_none());
    assert!(second == 0);
    // Relative sizes multiply; a cycle stops at 16
    let mut a = OdpCascade::new();
    cascade_add(&mut a, &st, "text", "A");
    assert_eq!(a.n, 16);
    cascade_add_default(&mut a, &st, "text");
    assert_eq!(cascade_font_size(&a, 1.0), 10.0 * 65536.0);
    // 48 entries at most
    // SAFETY: cascades of the header's layout
    unsafe {
        odp_cascade_append((&mut c as *mut OdpCascade).cast(), (&a as *const OdpCascade).cast());
        odp_cascade_append((&mut c as *mut OdpCascade).cast(), (&a as *const OdpCascade).cast());
    }
    assert_eq!(c.n as usize, ODP_CASCADE_MAX);
}

// ---- Geometry ----

/// A GArray of SlidePathStep, freed with it (None: NULL)
struct Steps(*mut GArray);

impl Drop for Steps {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: an array of ours, freed once
            unsafe { g_array_free(self.0, 1) };
        }
    }
}

impl Steps {
    fn all(&self) -> &[SlidePathStep] {
        assert!(!self.0.is_null());
        // SAFETY: a live GArray of SlidePathStep
        unsafe { items(self.0) }
    }
    fn len(&self) -> usize {
        self.all().len()
    }
    /// step(): the C's bound check, then the step
    fn step(&self, i: usize) -> &SlidePathStep {
        assert!(i < self.len());
        &self.all()[i]
    }
}

fn svg(d: &str, x: f64, y: f64) -> Steps {
    let c = cstr(d);
    // SAFETY: a C string; the array handed over
    Steps(unsafe { odp_geometry_svg_path(c.as_ptr(), x, y).cast() })
}

fn points(p: &str, x: f64, y: f64, close: bool) -> Steps {
    let c = cstr(p);
    // SAFETY: a C string; the array handed over
    Steps(unsafe { odp_geometry_points(c.as_ptr(), x, y, close.into()).cast() })
}

fn viewbox(v: Option<&str>, b: &mut [f64; 4]) -> bool {
    let c = opt_c(v);
    // SAFETY: NULL or a C string; 4 doubles of ours
    unsafe { odp_geometry_viewbox(optp(&c), b.as_mut_ptr()) != 0 }
}

fn svg_path() {
    let steps = svg("M10 20 h30 v10 l-5 5 c1 1 2 2 3 3 z", 10.0, 20.0);
    assert!(!steps.0.is_null());
    assert_eq!(steps.len(), 6);
    let st = &steps.all()[2];
    assert_eq!(st.op, SLIDE_PATH_LINE);
    assert_eq!(st.x[0], 30.0);
    assert_eq!(st.y[0], 10.0);
    let st = &steps.all()[4];
    assert_eq!(st.op, SLIDE_PATH_CURVE);
    assert_eq!(st.x[2], 28.0);
    assert_eq!(steps.all()[5].op, SLIDE_PATH_CLOSE);
    drop(steps);

    // An arc ends where it says, numbers without separators
    let steps = svg("M0 0A50 50 0 0 1 100 0", 0.0, 0.0);
    let last = steps.all().last().unwrap();
    near(last.x[2], 100.0, 1e-6);
    near(last.y[2], 0.0, 1e-6);
    drop(steps);
    let steps = svg("M0 2094c2342 0 2287-2094 2287-2094", 0.0, 0.0);
    assert_eq!(steps.all()[1].y[1], -2094.0 + 2094.0);
    drop(steps);
    assert!(svg("M5 5", 0.0, 0.0).0.is_null());

    let steps = points("0,5726 5646,0 11373,5648", 0.0, 0.0, true);
    assert_eq!(steps.len(), 4);
    drop(steps);
    assert!(points("1,1", 0.0, 0.0, true).0.is_null());

    let mut b = [0.0f64; 4];
    assert!(viewbox(Some("0 0 21600 21600"), &mut b));
    assert!(!viewbox(Some("0 0 0 10"), &mut b));
}

fn svg_path_edges() {
    // Relative move: the pairs after it are relative lines
    let steps = svg("m10 10 20 0 0 20z", 0.0, 0.0);
    assert_eq!(steps.len(), 4);
    assert_eq!(steps.step(2).op, SLIDE_PATH_LINE);
    assert_eq!(steps.step(2).x[0], 30.0);
    assert_eq!(steps.step(2).y[0], 30.0);
    drop(steps);
    // S reflects the last control point only after C or S
    let steps = svg("M0 0 C10 0 20 10 30 10 S50 20 60 20", 0.0, 0.0);
    assert_eq!(steps.step(2).x[0], 40.0);
    assert_eq!(steps.step(2).y[0], 10.0);
    drop(steps);
    let steps = svg("M0 0 L30 10 S50 20 60 20", 0.0, 0.0);
    assert_eq!(steps.step(2).x[0], 30.0);
    drop(steps);
    // Q becomes a cubic curve; T reflects its control point
    let steps = svg("M0 0 Q30 30 60 0 T120 0", 0.0, 0.0);
    near(steps.step(1).x[0], 20.0, 1e-9);
    near(steps.step(1).x[1], 40.0, 1e-9);
    near(steps.step(1).y[1], 20.0, 1e-9);
    near(steps.step(2).x[0], 80.0, 1e-9);
    near(steps.step(2).y[0], -20.0, 1e-9);
    drop(steps);
    // A zero radius arc is a line; glued arc flags ("11")
    let steps = svg("M0 0 A0 5 0 0 1 10 0", 0.0, 0.0);
    assert_eq!(steps.len(), 2);
    assert_eq!(steps.step(1).op, SLIDE_PATH_LINE);
    drop(steps);
    let steps = svg("M0 0a5 5 0 1110 0", 0.0, 0.0);
    assert_eq!(steps.len(), 3);
    near(steps.step(2).x[2], 10.0, 1e-9);
    near(steps.step(2).y[2], 0.0, 1e-9);
    drop(steps);
    // Junk ends the path; the origin is moved
    let steps = svg("M5 5 L15 5 # L20 20", 5.0, 5.0);
    assert_eq!(steps.len(), 2);
    assert_eq!(steps.step(1).x[0], 10.0);
    assert_eq!(steps.step(1).y[0], 0.0);
    drop(steps);
    // An open point list
    let steps = points("1,2 3,4 5,6 x", 1.0, 2.0, false);
    assert_eq!(steps.len(), 3);
    assert_eq!(steps.step(2).x[0], 4.0);
    drop(steps);
    let mut b = [0.0f64; 4];
    assert!(viewbox(Some("0,0, 100 , 50"), &mut b));
    assert_eq!(b[2], 100.0);
    assert_eq!(b[3], 50.0);
    assert!(!viewbox(Some("10 20 abc"), &mut b));
    assert_eq!(b[0], 10.0);
    assert!(!viewbox(None, &mut b));
}

/// An OdpEnhanced over C strings it keeps
struct Enhanced {
    g: OdpEnhanced,
    _keep: Vec<CString>,
    _names: Vec<*const c_char>,
    _formulas: Vec<*const c_char>,
}

fn enhanced_of(path: Option<&str>, modifiers: Option<&str>, eq: &[(&str, &str)], box_: [f64; 4], width: f64, height: f64) -> Enhanced {
    let mut keep = Vec::new();
    let mut ptr = |v: Option<&str>| -> *const c_char {
        match v {
            Some(v) => {
                let c = cstr(v);
                let p = c.as_ptr();
                keep.push(c);
                p
            }
            None => null(),
        }
    };
    let path = ptr(path);
    let modifiers = ptr(modifiers);
    let names: Vec<*const c_char> = eq.iter().map(|e| ptr(Some(e.0))).collect();
    let formulas: Vec<*const c_char> = eq.iter().map(|e| ptr(Some(e.1))).collect();
    let g = OdpEnhanced {
        path,
        modifiers,
        eq_names: if eq.is_empty() { null() } else { names.as_ptr() },
        eq_formulas: if eq.is_empty() { null() } else { formulas.as_ptr() },
        n_equations: eq.len() as c_uint,
        box_,
        width,
        height,
    };
    Enhanced { g, _keep: keep, _names: names, _formulas: formulas }
}

impl Enhanced {
    fn formula(&self, f: Option<&str>) -> f64 {
        let c = opt_c(f);
        // SAFETY: an OdpEnhanced of the header's layout over live strings;
        // NULL or a C string
        unsafe { odp_geometry_formula((&self.g as *const OdpEnhanced).cast(), optp(&c)) }
    }
    fn steps(&self) -> Steps {
        // SAFETY: as above; the array handed over
        Steps(unsafe { odp_geometry_enhanced((&self.g as *const OdpEnhanced).cast()).cast() })
    }
    fn set_path(&mut self, path: &str) {
        let c = cstr(path);
        self.g.path = c.as_ptr();
        self._keep.push(c);
    }
}

fn enhanced_edges() {
    let g = enhanced_of(None, Some("1 2"), &[], [10.0, 20.0, 100.0, 50.0], 72.0, 72.0);
    // Out of range modifiers, divisions by zero, unknown functions: 0
    assert_eq!(g.formula(Some("$9")), 0.0);
    assert_eq!(g.formula(Some("$1")), 2.0);
    assert_eq!(g.formula(Some("1/0")), 0.0);
    assert_eq!(g.formula(Some("foo(1)")), 0.0);
    assert_eq!(g.formula(Some("right+bottom")), 180.0);
    assert_eq!(g.formula(Some("hasfill*3 + if(0, 1, 2) + min(2, 1)")), 6.0);
    assert_eq!(g.formula(Some("--3 + - -2*3")), 9.0);
    near(g.formula(Some("atan2(1, 1)*4")), std::f64::consts::PI, 1e-12);
    assert_eq!(g.formula(None), 0.0);
    // Nesting past the depth limit counts as 0
    for depth in [20usize, 40] {
        let f = "(".repeat(depth) + "1" + &")".repeat(depth);
        assert_eq!(g.formula(Some(&f)), if depth == 20 { 1.0 } else { 0.0 });
    }

    // G: radii, start and sweep from the current point
    let mut e = enhanced_of(Some("M 10 0 G 10 10 0 90"), None, &[], [0.0, 0.0, 20.0, 20.0], 1.0, 1.0);
    let steps = e.steps();
    assert_eq!(steps.len(), 3);
    near(steps.step(2).x[2], 0.0, 1e-9);
    near(steps.step(2).y[2], 10.0, 1e-9);
    drop(steps);
    // A counter-clockwise from its start ray; B moves there first
    e.set_path("A 0 0 20 20 20 10 10 0");
    let steps = e.steps();
    assert_eq!(steps.len(), 2);
    near(steps.step(0).x[0], 20.0, 1e-9);
    near(steps.step(1).x[2], 10.0, 1e-9);
    near(steps.step(1).y[2], 0.0, 1e-9);
    drop(steps);
    e.set_path("M 0 0 B 0 0 20 20 20 10 10 0");
    let steps = e.steps();
    assert_eq!(steps.len(), 3);
    assert_eq!(steps.step(1).op, SLIDE_PATH_MOVE);
    drop(steps);
    // N starts a new subpath; F and S are ignored; an unknown command ends
    e.set_path("M 0 0 L 5 5 N F L 9 9 1 1 S");
    let steps = e.steps();
    assert_eq!(steps.len(), 4);
    assert_eq!(steps.step(2).op, SLIDE_PATH_MOVE);
    assert_eq!(steps.step(3).x[0], 1.0);
    drop(steps);
    e.set_path("M 0 0 L 1 1 K 5 5 L 2 2");
    let steps = e.steps();
    assert_eq!(steps.len(), 2);
    drop(steps);
    e.set_path("M 3 3 N");
    assert!(e.steps().0.is_null());
}

fn enhanced() {
    let g = enhanced_of(
        Some("M ?f1 0 L 21600 21600 0 21600 Z N"),
        Some("100 7"),
        &[("f0", "$0 *2"), ("f1", "?f0 +if(-1, 1, 10)"), ("f2", "max(abs(-3), sqrt(16))+?f2")],
        [0.0, 0.0, 21600.0, 21600.0],
        72.0,
        36.0,
    );
    assert_eq!(g.formula(Some("?f1")), 210.0);
    assert_eq!(g.formula(Some("$1 *(2+3)-right/21600")), 34.0);
    assert_eq!(g.formula(Some("?f2")), 4.0); // a cycle counts as 0
    near(g.formula(Some("logwidth")), 2540.0, 1e-9);
    let steps = g.steps();
    assert_eq!(steps.len(), 4);
    assert_eq!(steps.all()[0].x[0], 210.0);
    drop(steps);

    // A full ellipse: four quarter curves back to the start
    let e = enhanced_of(Some("U 10800 10800 10800 10800 0 360 Z N"), None, &[], [0.0, 0.0, 21600.0, 21600.0], 72.0, 72.0);
    let steps = e.steps();
    assert_eq!(steps.len(), 6);
    near(steps.all()[0].x[0], 21600.0, 1e-6);
    near(steps.all()[4].x[2], 21600.0, 1e-6);
    near(steps.all()[1].y[2], 0.0, 1e-6); // counter-clockwise
    drop(steps);

    // Arcs and quadrants
    let a = enhanced_of(Some("M 0 10 X 10 0 Y 20 10 W 0 0 20 20 20 10 0 10"), None, &[], [0.0, 0.0, 20.0, 20.0], 1.0, 1.0);
    let steps = a.steps();
    // X leaves horizontally and arrives vertically
    assert_eq!(steps.all()[1].y[0], 10.0);
    assert_eq!(steps.all()[1].x[1], 10.0);
    let end = steps.all().last().unwrap();
    near(end.x[2], 0.0, 1e-6);
    near(end.y[2], 10.0, 1e-6);
}

// ---- Decks ----

/// A deck, freed with it (g_autoptr(SlideDeck))
struct Deck(*mut SlideDeck);

impl Drop for Deck {
    fn drop(&mut self) {
        // SAFETY: a deck of ours, freed once (NULL allowed)
        unsafe { slide_deck_free(self.0.cast()) };
    }
}

impl Deck {
    fn get(&self) -> &SlideDeck {
        // SAFETY: a live deck of the header's layout
        unsafe { &*self.0 }
    }
    fn slide(&self, i: usize) -> &Slide {
        // SAFETY: the deck's slides
        unsafe { ptr_item(self.get().slides, i) }
    }
}

fn read_deck(path: &str, error: &mut *mut GError) -> Deck {
    let p = cstr(path);
    // SAFETY: a C string; an error slot of ours; the deck handed over
    Deck(unsafe { odp_read_deck(p.as_ptr(), (error as *mut *mut GError).cast()) }.cast())
}

fn fixture() {
    // No styles, no positions: Impress' layout and sizes
    let mut error: *mut GError = null_mut();
    let deck = read_deck("tests/fixtures/preview/roadmap.odp", &mut error);
    assert!(error.is_null());
    // SAFETY: the deck's slides
    assert_eq!(unsafe { ptr_len(deck.get().slides) }, 2);
    let s1 = deck.slide(0);
    assert_eq!(s(s1.title), Some("Lookin roadmap"));
    let title = shape_with_text(s1, "Lookin roadmap").unwrap();
    assert_eq!(run(title, 0, 0).size, 44.0);
    assert!(title.w > deck.get().width / 2.0);
    let s2 = deck.slide(1);
    assert_eq!(s(s2.notes), Some("Speaker notes are hidden"));
    let body = shape_with_text(s2, "Archives").unwrap();
    // SAFETY: the shape's paragraphs
    assert_eq!(unsafe { ptr_len(body.paragraphs) }, 2);
    assert_eq!(s(para(body, 0).bullet), Some("\u{2022}"));
    assert!(body.y > title.y);
}

fn cell(sh: &SlideShape, row: u32, col: u32) -> &SlideCell {
    // SAFETY: the shape's table; a cell in range, of the header's layout
    unsafe { &*(slide_table_cell(sh.table.cast(), row, col) as *const SlideCell) }
}

fn deck() {
    let path = write_odp(CONTENT, Some(STYLES));
    let mut error: *mut GError = null_mut();
    let deck = read_deck(path.0.to_str().unwrap(), &mut error);
    assert!(error.is_null());
    near(deck.get().width, 720.0, 1e-9);
    near(deck.get().height, 540.0, 1e-9);
    assert_eq!(s(deck.get().font), Some("DejaVu Sans"));
    let sl = deck.slide(0);
    assert_eq!(s(sl.title), Some("Deep dive"));
    assert_eq!(s(sl.notes), Some("Say hello"));
    assert_eq!(sl.background, 0x102030); // the master's

    let shape = |i: usize| -> &SlideShape {
        // SAFETY: the slide's shapes
        unsafe { ptr_item(sl.shapes, i) }
    };
    // The master's shapes first, without its placeholders
    let square = shape(0);
    assert_eq!(square.fill, 0xFF0000);
    assert_eq!(square.fill_opacity, 0.2);
    assert_eq!(square.line, SLIDE_NO_COLOR);
    near(square.w, 72.0, 1e-9);
    let dots = shape(1);
    assert_eq!(dots.geometry, SLIDE_GEOM_ELLIPSE);
    assert!(!dots.picture.is_null());
    near(dots.picture_tile_w, 7.2, 1e-9);
    assert_eq!(dots.shadow, 0x808080);
    assert_eq!(dots.shadow_opacity, 0.5);
    // Fields: the footer text and the page number
    assert!(shape_with_text(sl, "Lookin talks").is_some());
    assert!(shape_with_text(sl, "1").is_some());

    // Title: presentation style, span, automatic colour on the dark page
    let title = shape_with_text(sl, "Deep").unwrap();
    assert_eq!(title.anchor, SLIDE_ANCHOR_MIDDLE);
    assert!(title.shrink_to_fit != 0);
    assert_eq!(para(title, 0).align, SLIDE_ALIGN_CENTER);
    assert_eq!(s(run(title, 0, 0).text), Some("Deep "));
    assert_eq!(run(title, 0, 0).size, 40.0);
    assert!(run(title, 0, 0).bold != 0);
    assert_eq!(s(run(title, 0, 0).font), Some("DejaVu Sans"));
    assert_eq!(run(title, 0, 0).color, 0xFFFFFF);
    assert!(run(title, 0, 1).italic != 0);
    assert_eq!(run(title, 0, 1).color, 0xFFCC00);
    assert_eq!(run(title, 0, 1).baseline, 1);

    // Outline: list levels from the presentation styles, numbers
    let body = shape_with_text(sl, "First").unwrap();
    // SAFETY: the shape's paragraphs
    assert_eq!(unsafe { ptr_len(body.paragraphs) }, 6);
    assert_eq!(s(run(body, 0, 0).text), Some("First point"));
    assert_eq!(s(para(body, 0).bullet), Some("\u{25cf}"));
    assert_eq!(para(body, 0).bullet_scale, 0.45);
    near(para(body, 0).left, 1.2 * 72.0 / 2.54, 1e-9);
    near(para(body, 0).indent, -0.9 * 72.0 / 2.54, 1e-9);
    assert_eq!(run(body, 0, 0).size, 32.0);
    assert_eq!(run(body, 0, 0).color, 0xEEEEEE);
    assert_eq!(s(para(body, 1).bullet), Some("\u{2013}"));
    near(run(body, 1, 0).size, 25.6, 1e-9);
    assert_eq!(s(run(body, 1, 1).text), Some("  "));
    assert_eq!(s(para(body, 2).bullet), Some("iii."));
    assert_eq!(s(para(body, 3).bullet), Some("iv."));
    assert_eq!(s(para(body, 4).bullet), Some("v.")); // continued
    assert_eq!(s(para(body, 5).bullet), Some("iii.")); // restarted

    // A custom shape turned a quarter clockwise, its path evaluated
    let turned = shape_with_text(sl, "Turned").unwrap();
    near(turned.rotation, 90.0, 1e-6);
    near(turned.x + turned.w / 2.0, 9.0 * 72.0 / 2.54, 1e-6);
    assert_eq!(turned.geometry, SLIDE_GEOM_PATH);
    // SAFETY: the shape's GArray of SlidePathStep
    assert_eq!(unsafe { items::<SlidePathStep>(turned.path) }[0].x[0], 5400.0);
    assert_eq!(turned.fill, 0x000080);
    assert!(turned.line_dashed != 0);
    near(turned.line_width, 0.1 * 72.0 / 2.54, 1e-9);

    // Open path and line: not filled; the line keeps its direction
    let curve = shape(7);
    assert_eq!(curve.geometry, SLIDE_GEOM_PATH);
    assert_eq!(curve.fill, SLIDE_NO_COLOR);
    assert_eq!(curve.line, 0x3465A4);
    let line = shape(8);
    assert_eq!(line.geometry, SLIDE_GEOM_LINE);
    assert!(line.flip_h != 0 && line.flip_v != 0);
    assert_eq!(line.fill, SLIDE_NO_COLOR);

    // Table: the template's styles, spans, no frame fill
    let table = shape_with_text(sl, "Head").unwrap();
    assert!(!table.table.is_null());
    assert_eq!(table.fill, SLIDE_NO_COLOR);
    // SAFETY: the shape's table
    let t = unsafe { &*table.table };
    assert_eq!(t.rows, 2);
    assert_eq!(t.cols, 2);
    let head = cell(table, 0, 0);
    assert_eq!(head.col_span, 2);
    assert!(cell(table, 0, 1).merged != 0);
    assert_eq!(head.fill, 0x5983B0);
    assert_eq!(t.border, 0xFFFFFF);
    // SAFETY: the cells' paragraphs and runs
    unsafe {
        let hp: &SlideParagraph = ptr_item(head.paragraphs, 0);
        assert_eq!(ptr_item::<SlideRun>(hp.runs, 0).color, 0xFFFFFF);
        let body_cell = cell(table, 1, 0);
        assert_eq!(body_cell.fill, 0xDEE6EF);
        let hp: &SlideParagraph = ptr_item(body_cell.paragraphs, 0);
        assert_eq!(ptr_item::<SlideRun>(hp.runs, 0).color, 0x000000);
        near(*t.col_widths, 4.0 * 72.0 / 2.54, 1e-9);
    }

    // Picture: the PNG, not the metafile
    // SAFETY: the slide's shapes
    let pic = shape(unsafe { ptr_len(sl.shapes) } - 1);
    assert!(!pic.picture.is_null());
    // SAFETY: the picture's GBytes
    assert_eq!(unsafe { g_bytes_get_size(pic.picture) }, PNG.len());

    // Every slide can be drawn
    // SAFETY: a live deck and slide; the PNG handed over, unreffed
    unsafe {
        let png = slide_render_png(deck.0.cast(), (sl as *const Slide).cast(), 320);
        assert!(!png.is_null());
        g_bytes_unref(png.cast());
    }
}

fn preview() {
    let mut n: c_uint = 0;
    let mut error: *mut GError = null_mut();
    // SAFETY: C strings; outputs of ours; the document handed over
    let d = unsafe {
        odp_file_preview(
            c"tests/fixtures/preview/roadmap.odp".as_ptr(),
            c"roadmap.odp".as_ptr(),
            c"3 kB".as_ptr(),
            &mut n,
            1.0,
            ODP_MAX_DRAWN,
            (&mut error as *mut *mut GError).cast(),
        )
    };
    assert!(error.is_null());
    let doc = Doc::from_raw(d);
    assert_eq!(n, 2);
    assert!(doc.text().starts_with("roadmap.odp\nOpenDocument presentation · 2 slides · 3 kB"));
    // SAFETY: the document's images
    assert_eq!(unsafe { (*doc.get().images).len }, 2);
    assert!(doc.text().contains("Slide 2 · Previews"));
}

fn errors() {
    let mut error: *mut GError = null_mut();
    assert!(read_deck("tests/fixtures/preview/sample.zip", &mut error).0.is_null());
    clear_error(&mut error);
    let path = write_odp(concat!("<office:document-content ", ns!(), "><office:body><office:text/></office:body></office:document-content>"), None);
    assert!(read_deck(path.0.to_str().unwrap(), &mut error).0.is_null());
    clear_error(&mut error);
    drop(path);
    let path = write_odp("<office:document-content", None);
    assert!(read_deck(path.0.to_str().unwrap(), &mut error).0.is_null());
    clear_error(&mut error);
}
