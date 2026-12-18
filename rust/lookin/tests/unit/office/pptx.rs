//! pptx and pptx_shapes: presentations as slides.

use crate::support::garray::items;
use crate::support::preview_doc::Doc;
use crate::support::slide::{
    opt_text, Slide, SlideCell, SlideDeck, SlideParagraph, SlideRun, SlideShape, SLIDE_ALIGN_CENTER, SLIDE_ALIGN_JUSTIFY,
    SLIDE_ANCHOR_BOTTOM, SLIDE_ANCHOR_MIDDLE, SLIDE_GEOM_ELLIPSE, SLIDE_GEOM_PATH, SLIDE_GEOM_PENTAGON, SLIDE_PATH_CLOSE, SLIDE_PATH_CURVE,
};
use crate::support::zip_builder::ZipBuilder;
use crate::support::Suite;
use glib::ffi::g_bytes_get_data;
use lookin::formats::zip_reader::ZipReader;
use lookin::office::pptx::{pptx_file_preview, pptx_read_deck};
use lookin::office::pptx_build::{PShape, PptxTheme, PptxTree, C_ACCENT1, C_DK1, MAX_LEVELS};
use lookin::office::pptx_shapes::pptx_tree_read;
use lookin::office::pptx_theme::{pptx_theme_font, pptx_theme_read, pptx_tint, LS_LINE};
use lookin::preview::preview_doc::PreviewImage;
use std::ffi::{c_int, c_uint};

pub const SUITE: Suite = Suite {
    name: "pptx",
    display: false,
    cases: &[
        ("minimal", minimal),
        ("inheritance", inheritance),
        ("preview", preview),
        ("not_a_presentation", not_a_presentation),
        ("theme", theme),
        ("tree_shapes", tree_shapes),
        ("tree_text_tables", tree_text_tables),
    ],
    ..Suite::BASE
};

/// PPTX_MAX_DRAWN of office/pptx.rs
const PPTX_MAX_DRAWN: c_uint = 20;
/// PREVIEW_DOC_IMAGE_CHAR of preview/preview_doc.rs
const PREVIEW_DOC_IMAGE_CHAR: &str = "\u{FFFC}";

// Scheme colours of office/pptx_build.rs
const C_DK2: usize = 2;
const C_ACCENT2: usize = 5;

fn s(p: Option<&[u8]>) -> Option<&str> {
    p.map(|b| std::str::from_utf8(b).expect("UTF-8"))
}

/// The deck of a file (None: unreadable)
struct Deck(Option<SlideDeck>);

impl Deck {
    fn get(&self) -> &SlideDeck {
        self.0.as_ref().expect("a deck")
    }
    fn slide(&self, i: usize) -> &Slide {
        &self.get().slides[i]
    }
}

fn read_deck(path: &str) -> Deck {
    Deck(pptx_read_deck(path.as_bytes()).ok())
}

fn shapes(slide: &Slide) -> impl Iterator<Item = &SlideShape> {
    slide.shapes.iter()
}

fn shape_text(sh: &SlideShape) -> String {
    crate::support::slide::shape_text(sh)
}

/// First shape of a slide whose text starts with prefix (None if none)
fn shape_with_text<'a>(slide: &'a Slide, prefix: &str) -> Option<&'a SlideShape> {
    shapes(slide).find(|sh| shape_text(sh).starts_with(prefix))
}

fn para(sh: &SlideShape, i: usize) -> &SlideParagraph {
    &sh.paragraphs[i]
}

fn run(p: &SlideParagraph, i: usize) -> &SlideRun {
    &p.runs[i]
}

fn first_run(sh: &SlideShape, p: usize) -> &SlideRun {
    run(para(sh, p), 0)
}

fn minimal() {
    // No master, layout, theme or positions: the Office defaults
    let deck = read_deck("tests/fixtures/preview/roadmap.pptx");
    assert_eq!(deck.get().slides.len(), 2);
    let s1 = deck.slide(0);
    assert_eq!(opt_text(s1.title.as_ref()).as_deref(), Some("Lookin roadmap"));
    let title = shape_with_text(s1, "Lookin roadmap").unwrap();
    assert_eq!(first_run(title, 0).size, 54.0);
    assert_eq!(para(title, 0).align, SLIDE_ALIGN_CENTER);
    let sub = shape_with_text(s1, "Autumn 2026").unwrap();
    assert!(para(sub, 0).bullet.is_none());

    let s2 = deck.slide(1);
    assert_eq!(opt_text(s2.notes.as_ref()).as_deref(), Some("Secret speaker notes"));
    let body = shape_with_text(s2, "Archives").unwrap();
    assert_eq!(opt_text(para(body, 0).bullet.as_ref()).as_deref(), Some("\u{2022}"));
    assert!(first_run(body, 0).bold);
    assert!(first_run(body, 1).size < first_run(body, 0).size);
    // The table and picture, unpositioned, share the body's area
    let table = shape_with_text(s2, "Format").unwrap();
    assert_eq!(table.table.as_ref().expect("a table").rows, 2);
    assert!(table.x > body.x + body.w);
    let picture = shapes(s2).any(|sh| sh.picture.is_some());
    assert!(picture);
}

fn cell(sh: &SlideShape, row: u32, col: u32) -> &SlideCell {
    sh.table.as_ref().and_then(|t| t.cell_at(row, col)).expect("a cell")
}

fn inheritance() {
    let deck = read_deck("tests/fixtures/preview/deck.pptx");
    assert_eq!(deck.get().width, 960.0);
    assert_eq!(deck.get().height, 540.0);
    assert_eq!(opt_text(deck.get().font.as_ref()).as_deref(), Some("DejaVu Sans"));
    assert_eq!(deck.get().slides.len(), 3);

    // Title slide: the layout's gradient, no master shapes, its placeholders
    let s1 = deck.slide(0);
    assert_eq!(s1.background, 0x1F2A44);
    assert_eq!(s1.background_end, 0x2E6BD6);
    assert_eq!(s1.shapes.len(), 2);
    let title = shape_with_text(s1, "Previews that look right").unwrap();
    assert_eq!(title.x, 72.0);
    assert_eq!(title.w, 816.0);
    assert_eq!(title.anchor, SLIDE_ANCHOR_BOTTOM);
    let r = first_run(title, 0);
    assert_eq!(r.size, 54.0);
    assert!(r.bold); // master title style
    assert_eq!(opt_text(r.font.as_ref()).as_deref(), Some("DejaVu Serif")); // +mj-lt
    assert_eq!(r.color, 0xFFFFFF); // layout list style: bg1
    let sub = shape_with_text(s1, "Autumn").unwrap();
    assert_eq!(first_run(sub, 0).color, 0xD9D9D9); // bg1, lumMod 85%

    // Content slide: master band, layout footer, master background
    let s2 = deck.slide(1);
    assert_eq!(s2.background, 0xEEF1F6);
    assert_eq!(opt_text(s2.notes.as_ref()).as_deref(), Some("Mention the colour fixes."));
    let band = shapes(s2).next().unwrap();
    assert_eq!(band.fill, 0x2E6BD6);
    assert!(shape_with_text(s2, "Lookin · preview deck").is_some());
    let body = shape_with_text(s2, "Word documents").unwrap();
    assert_eq!(body.w, 420.0); // layout placeholder
    assert_eq!(body.font_scale, 0.925);
    let p0 = para(body, 0);
    assert_eq!(opt_text(p0.bullet.as_ref()).as_deref(), Some("\u{2022}"));
    assert_eq!(p0.bullet_color, 0xE8833A);
    assert_eq!(p0.left, 18.0);
    assert_eq!(p0.indent, -18.0);
    assert_eq!(first_run(body, 0).color, 0x404040); // tx1 lumMod 75% lumOff 25%
    let red = run(p0, 1);
    assert!(red.italic);
    assert_eq!(red.color, 0xC0392B);
    let p1 = para(body, 1);
    assert_eq!(opt_text(p1.bullet.as_ref()).as_deref(), Some("\u{2013}"));
    assert_eq!(first_run(body, 1).size, 20.0);
    assert_eq!(opt_text(para(body, 3).bullet.as_ref()).as_deref(), Some("1."));
    assert_eq!(opt_text(para(body, 4).bullet.as_ref()).as_deref(), Some("2."));
    // Group: child coordinates scaled into the group's box; style references
    let circle = shape_with_text(s2, "3\u{d7}").unwrap();
    assert_eq!(circle.x, 500.0);
    assert_eq!(circle.w, 90.0);
    assert_eq!(circle.geometry, SLIDE_GEOM_ELLIPSE);
    assert_eq!(circle.fill, 0x4FB0A5);
    assert_eq!(circle.line, 0x285853); // accent5, shade 50%
    assert_eq!(first_run(circle, 0).color, 0xFFFFFF);
    let mut star = false;
    for sh in shapes(s2) {
        if sh.geometry == SLIDE_GEOM_PATH {
            star = true;
            assert_eq!(sh.rotation, 15.0);
            assert_eq!(sh.path.as_ref().map(Vec::len), Some(11));
            assert_eq!(sh.line, 0xE8833A);
            assert_eq!(sh.line_width, 1.5);
        }
    }
    assert!(star);

    // Table style: header row, banded rows
    let s3 = deck.slide(2);
    let table = shape_with_text(s3, "Format").unwrap();
    let t = table.table.as_ref().expect("a table");
    assert_eq!(t.cols, 3);
    assert_eq!(t.col_widths[0], 400.0);
    let head = cell(table, 0, 0);
    assert_eq!(head.fill, 0x2E6BD6);
    let hr = run(&head.paragraphs[0], 0);
    assert!(hr.bold);
    assert_eq!(hr.color, 0xFFFFFF);
    assert_ne!(cell(table, 1, 0).fill, cell(table, 2, 0).fill);
}

fn file_preview(path: &str, name: &str, size: Option<&str>) -> Result<(Doc, c_uint), glib::Error> {
    let (doc, n) = pptx_file_preview(path.as_bytes(), name.as_bytes(), size.map(str::as_bytes), 1.0, PPTX_MAX_DRAWN)?;
    Ok((Doc::from_raw(doc.into_raw()), n))
}

fn preview() {
    let (doc, n) = file_preview("tests/fixtures/preview/deck.pptx", "deck.pptx", Some("8 kB")).expect("a preview");
    assert_eq!(n, 3);
    assert!(doc.text().starts_with("deck.pptx\nPowerPoint presentation · 3 slides · 8 kB\n"));
    assert!(doc.text().contains(&format!("Slide 2 · What changed\n{PREVIEW_DOC_IMAGE_CHAR}\nMention the colour fixes.")));
    // SAFETY: the GArray of PreviewImage the document keeps
    let images: &[PreviewImage] = unsafe { items(doc.get().images.cast()) };
    assert_eq!(images.len(), 3);
    // Slides come as pixels, opaque, the size of the drawn width
    let image = &images[0];
    assert_eq!(image.width, image.max_width);
    assert!(image.height > 0);
    assert!(image.stride >= image.width * 4);
    let mut len = 0usize;
    // SAFETY: the picture's GBytes, at least one pixel
    let px = unsafe { g_bytes_get_data(image.data.cast(), &mut len) } as *const u32;
    assert!(len >= image.stride as usize * image.height as usize);
    // SAFETY: as above
    assert_eq!(unsafe { *px } >> 24, 0xFF);
}

fn not_a_presentation() {
    assert!(file_preview("tests/fixtures/preview/budget.xlsx", "x", None).is_err());
    assert!(pptx_read_deck(b"/nonexistent.pptx").is_err());
}

// ---- pptx_shapes: themes and shape trees read from parts ----

const PNS: &str = "xmlns:p=\"p\" xmlns:a=\"a\" xmlns:r=\"r\" xmlns:mc=\"mc\"";

fn parts_zip(theme: Option<&str>, slide: &str) -> ZipReader {
    let mut zb = ZipBuilder::new(false);
    if let Some(t) = theme {
        zb.add("ppt/theme/theme1.xml", t, false);
    }
    zb.add("ppt/slides/slide1.xml", slide, false);
    ZipReader::from_bytes(&glib::Bytes::from_owned(zb.finish_vec())).expect("a ZIP archive")
}

fn theme() {
    let zip = parts_zip(
        Some(&format!(
            "<a:theme {PNS}><a:clrScheme><a:dk2><a:srgbClr val=\"102030\"/></a:dk2>\
             <a:accent1><a:sysClr val=\"x\" lastClr=\"0A0B0C\"/></a:accent1>\
             <a:accent2><a:srgbClr val=\"bad\"/></a:accent2></a:clrScheme>\
             <a:srgbClr val=\"FFFFFF\"/>\
             <a:majorFont><a:latin typeface=\"\"/><a:latin typeface=\"Georgia\"/>\
             <a:latin typeface=\"Second\"/></a:majorFont><a:latin typeface=\"Outside\"/></a:theme>"
        )),
        &format!("<p:sld {PNS}/>"),
    );
    let t = pptx_theme_read(&zip, Some(b"ppt/theme/theme1.xml"));
    assert_eq!(t.colors[C_DK2], 0x102030);
    assert_eq!(t.colors[C_ACCENT1], 0x0A0B0C);
    assert_eq!(t.colors[C_ACCENT2], 0xED7D31); // the Office colour stays
    assert_eq!(t.colors[C_DK1], 0x000000);
    assert_eq!(s(Some(&t.major)), Some("Georgia"));
    assert_eq!(s(pptx_theme_font(Some(&t))), Some("Calibri"));
    let t = pptx_theme_read(&zip, None);
    assert_eq!(s(Some(&t.major)), Some("Calibri Light"));
    assert!(pptx_theme_font(None).is_none());

    assert_eq!(pptx_tint(0x000000, 0.5), 0x808080);
    assert_eq!(pptx_tint(0x4472C4, 1.0), 0x4472C4);
    assert_eq!(pptx_tint(0x4472C4, 0.0), 0xFFFFFF);
    assert_eq!(pptx_tint(0x123456, f64::NAN), 0);
}

/// The tree of a slide part
struct Tree {
    tree: PptxTree,
    _theme: PptxTheme,
}

impl Tree {
    fn get(&self) -> &PptxTree {
        &self.tree
    }
    fn shape(&self, i: usize) -> &PShape {
        &self.tree.shapes[i]
    }
}

fn read_tree(slide: &str) -> Tree {
    let zip = parts_zip(None, slide);
    let theme = pptx_theme_read(&zip, None);
    let tree = pptx_tree_read(&zip, b"ppt/slides/slide1.xml", &theme, None);
    Tree { tree, _theme: theme }
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-9, "{a} != {b}");
}

fn tree_shapes() {
    // A group mapping its child space (offset 10 pt, scale 2), a hidden
    // shape, a colour modifier inside a skipped hslClr after it, a curve of
    // five points, a shape past the 96 levels kept
    let mut x = format!(
        "<p:sld {PNS}><p:cSld><p:spTree>\
         <p:grpSp><p:grpSpPr><a:xfrm><a:off x=\"127000\" y=\"0\"/><a:ext cx=\"1270000\" cy=\"1270000\"/>\
         <a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"635000\" cy=\"1270000\"/></a:xfrm></p:grpSpPr>\
         <p:sp><p:spPr><a:xfrm rot=\"5400000\" flipV=\"1\"><a:off x=\"63500\" y=\"12700\"/><a:ext cx=\"127000\" cy=\"127000\"/></a:xfrm>\
         <a:prstGeom prst=\"homePlate\"/><a:solidFill><a:schemeClr val=\"accent1\"><a:lumMod val=\"50000\"/></a:schemeClr></a:solidFill>\
         </p:spPr></p:sp></p:grpSp>\
         <p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"h\" hidden=\"1\"/></p:nvSpPr><p:style><a:fillRef idx=\"1\">\
         <a:srgbClr val=\"FF0000\"/></a:fillRef></p:style></p:sp>\
         <p:cxnSp><p:spPr><a:solidFill><a:hslClr hue=\"0\"><a:lumMod val=\"50000\"/></a:hslClr></a:solidFill>\
         <a:custGeom><a:pathLst><a:path w=\"100\" h=\"50\"><a:moveTo><a:pt x=\"0\" y=\"0\"/></a:moveTo>\
         <a:cubicBezTo><a:pt x=\"1\" y=\"1\"/><a:pt x=\"2\" y=\"2\"/></a:cubicBezTo>\
         <a:cubicBezTo><a:pt x=\"3\" y=\"3\"/><a:pt x=\"4\" y=\"4\"/><a:pt x=\"5\" y=\"5\"/><a:pt x=\"6\" y=\"6\"/></a:cubicBezTo>\
         <a:close/></a:path><a:path w=\"9\" h=\"9\"/></a:pathLst></a:custGeom></p:spPr></p:cxnSp>"
    );
    x.push_str(&"<p:x>".repeat(95));
    x.push_str("<p:sp><p:spPr><a:prstGeom prst=\"ellipse\"/></p:spPr></p:sp>");
    x.push_str(&"</p:x>".repeat(95));
    x.push_str("</p:spTree></p:cSld></p:sld>");
    let tree = read_tree(&x);
    assert_eq!(tree.get().shapes.len(), 2);
    let a = tree.shape(0);
    let sh = &a.shape;
    assert!(a.has_xfrm);
    near(sh.x, 20.0);
    near(sh.y, 1.0);
    near(sh.w, 20.0);
    near(sh.h, 10.0);
    assert_eq!(sh.rotation, 90.0);
    assert!(sh.flip_v && !sh.flip_h);
    assert_eq!(sh.geometry, SLIDE_GEOM_PENTAGON);
    assert_eq!(sh.fill, 0x203864); // accent1 at half its luminance
    assert!(a.fill_set);

    let c = tree.shape(1);
    assert!(!c.fill_set); // hslClr is skipped
    let csh = &c.shape;
    assert_eq!(csh.geometry, SLIDE_GEOM_PATH);
    assert_eq!(csh.path_w, 100.0);
    let path = csh.path.as_deref().expect("a path");
    assert_eq!(path.len(), 4);
    let (c1, c2) = (&path[1], &path[2]);
    assert_eq!(c1.op, SLIDE_PATH_CURVE);
    assert_eq!(c1.x[1], 2.0);
    assert_eq!(c1.x[2], 3.0); // the next curve's first point completes it
    assert_eq!(c2.x[0], 4.0);
    assert_eq!(c2.x[2], 6.0);
    assert_eq!(path[3].op, SLIDE_PATH_CLOSE);
}

fn tree_text_tables() {
    let mut x = format!(
        "<p:sld {PNS} showMasterSp=\"false\"><p:cSld><p:spTree>\
         <p:sp><p:nvSpPr><p:nvPr><p:ph type=\"body\" idx=\"x\"/></p:nvPr></p:nvSpPr>\
         <p:txBody><a:bodyPr anchor=\"ctr\" lIns=\"12700\" wrap=\"none\"><a:normAutofit fontScale=\"80000\"/></a:bodyPr>\
         <a:lstStyle><a:lvl2pPr marL=\"254000\"><a:buAutoNum/><a:defRPr sz=\"2000\"/></a:lvl2pPr></a:lstStyle>\
         <a:p><a:pPr lvl=\"12\" algn=\"dist\"><a:spcBef><a:spcPct val=\"50000\"/></a:spcBef>\
         <a:lnSpc><a:spcPts val=\"900\"/></a:lnSpc></a:pPr>\
         <a:r><a:rPr b=\"1\" u=\"none\" baseline=\"-25000\"><a:latin typeface=\"+mj-lt\"/></a:rPr>\
         <a:t>a&amp;b</a:t><a:t>c</a:t></a:r><a:br/><a:fld id=\"f\"><a:t>7</a:t></a:fld></a:p></p:txBody></p:sp>\
         <p:graphicFrame><a:graphic><a:graphicData uri=\"x/chart\"><a:tbl><a:tblPr firstRow=\"1\"/>\
         <a:tblGrid><a:gridCol w=\"127000\"/></a:tblGrid>"
    );
    for r in 0..520 {
        x.push_str(if r == 0 {
            "<a:tr h=\"254000\"><a:tc gridSpan=\"100\" rowSpan=\"0\" hMerge=\"1\">\
             <a:tcPr anchor=\"b\"><a:solidFill><a:srgbClr val=\"00FF00\"/></a:solidFill></a:tcPr></a:tc></a:tr>"
        } else {
            "<a:tr h=\"1\"><a:tc/></a:tr>"
        });
    }
    x.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree></p:cSld></p:sld>");
    let tree = read_tree(&x);
    assert!(!tree.get().show_master_sp);
    assert_eq!(tree.get().shapes.len(), 2);
    let b = tree.shape(0);
    assert!(b.is_ph);
    assert_eq!(s(b.ph_type.as_deref()), Some("body"));
    assert_eq!(b.ph_idx, 0); // "x" reads as 0
    assert_eq!(b.body.anchor, SLIDE_ANCHOR_MIDDLE);
    assert_eq!(b.body.left, 1.0);
    assert!(b.body.no_wrap);
    assert_eq!(b.body.font_scale, 0.8);
    assert_eq!(s(b.lst[1].bullet.as_deref()), Some("#arabicPeriod"));
    assert_eq!(b.lst[1].marl, 20.0);
    assert_eq!(b.lst[1].size, 20.0);
    let p = &b.paras[0];
    assert_eq!(p.lvl, MAX_LEVELS as c_int - 1);
    assert_eq!(p.ppr.align, SLIDE_ALIGN_JUSTIFY);
    assert_eq!(p.ppr.before, -0.5);
    assert!(p.ppr.set & LS_LINE == 0); // points do not set the line spacing
    assert_eq!(p.runs.len(), 3);
    let r = &p.runs[0];
    assert_eq!(s(r.text.as_deref()), Some("a&bc"));
    assert!(r.rpr.bold && !r.rpr.underline);
    assert_eq!(r.rpr.baseline, -1);
    assert_eq!(s(r.rpr.font.as_deref()), Some("Calibri Light"));
    assert!(p.runs[1].text.is_none());
    assert_eq!(s(p.runs[2].text.as_deref()), Some("7"));

    let t = tree.shape(1);
    assert_eq!(s(t.label), Some("Chart"));
    assert!(t.first_row && !t.band_rows);
    let rows = t.rows.as_ref().expect("a table");
    assert_eq!(rows.len(), 512);
    assert_eq!(t.heights.len(), 512);
    assert_eq!(t.heights[0], 20.0);
    let cell = &rows[0][0];
    assert_eq!(cell.col_span, 64);
    assert_eq!(cell.row_span, 1);
    assert!(cell.merged);
    assert_eq!(cell.anchor, SLIDE_ANCHOR_BOTTOM);
    assert_eq!(cell.fill, 0x00FF00);
}
