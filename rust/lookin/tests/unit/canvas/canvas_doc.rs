//! canvas_doc: canvas note pages (page.xml), styled runs, media files and
//! the Markdown export. Headless.

use crate::support::{set_contents, tmp_dir, Suite};
use lookin::canvas::canvas_doc::BlockKind;
use lookin::canvas::canvas_doc::ShapeFill;
use lookin::canvas::canvas_doc::ShapeKind;
use lookin::canvas::canvas_doc::*;
use std::path::{Path, PathBuf};

pub const SUITE: Suite = Suite {
    name: "canvas_doc",
    display: false,
    cases: &[
        ("runs_merge", runs_merge),
        ("xml_round_trip", xml_round_trip),
        ("parse_errors", parse_errors),
        ("shape_round_trip", shape_round_trip),
        ("ids_and_bindings", ids_and_bindings),
        ("shape_label", shape_label),
        ("table_round_trip", table_round_trip),
        ("image_crop_round_trip", image_crop_round_trip),
        ("decimal_comma", decimal_comma),
        ("raise_remove", raise_remove),
        ("files", files),
        ("create_delete", create_delete),
        ("markdown", markdown),
        ("export_markdown", export_markdown),
    ],
    ..Suite::BASE
};

type Doc = CanvasDoc;

fn parse(xml: &str) -> Result<Doc, ()> {
    CanvasDoc::parse(xml.as_bytes()).map_err(|_| ())
}

fn load(dir: &Path) -> Result<Doc, ()> {
    CanvasDoc::load(dir).map_err(|_| ())
}

fn save(doc: &Doc, dir: &Path) -> bool {
    doc.save(dir).is_ok()
}

fn create(dir: &Path, title: Option<&str>) -> bool {
    canvas_doc_create(dir, title).is_ok()
}

fn delete(dir: &Path) -> bool {
    canvas_doc_delete(dir)
}

fn run_at(b: &CanvasBlock, i: usize) -> CanvasRun {
    assert!(i < b.runs.len());
    b.runs[i]
}

fn approx(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() <= eps, "{a} != {b}");
}

fn runs_merge() {
    let mut doc = Doc::new();
    let b = doc.add_text(0, 0, 0, "héllo world");
    assert!(b.w > 0);
    b.add_run(0, 5, CanvasStyles::BOLD);
    b.add_run(3, 8, CanvasStyles::ITALIC);
    b.add_run(20, 30, CanvasStyles::BOLD); // out of the text: ignored
    b.add_run(2, 2, CanvasStyles::BOLD); // empty: ignored
    assert_eq!(b.runs.len(), 3);
    assert_eq!(run_at(b, 0).start, 0);
    assert_eq!(run_at(b, 0).end, 3);
    assert_eq!(run_at(b, 0).styles, CanvasStyles::BOLD);
    assert_eq!(run_at(b, 1).styles, CanvasStyles::BOLD | CanvasStyles::ITALIC);
    assert_eq!(run_at(b, 2).start, 5);
    assert_eq!(run_at(b, 2).end, 8);
}

fn xml_round_trip() {
    let mut doc = Doc::new();
    let t = doc.add_text(40, 60, 320, "Agenda <today> & é\nline 2");
    t.add_run(0, 6, CanvasStyles::HEADING | CanvasStyles::BOLD);
    t.add_run(17, 18, CanvasStyles::CODE);
    t.centered = true;
    doc.add_image(400, 60, 480, 300, "media/0001.png");

    let xml = doc.to_xml();
    assert!(xml.contains("<span s=\"b h\">Agenda</span>"));
    assert!(xml.contains("&lt;today&gt; &amp; "));
    assert!(xml.contains("src=\"media/0001.png\""));
    assert!(xml.contains(" align=\"center\">"));

    let back = parse(&xml).expect("no error");
    assert_eq!(back.blocks.len(), 2);
    let bt = &back.blocks[0];
    assert_eq!(bt.kind, BlockKind::Text);
    assert_eq!(Some(bt.text.as_str()), Some(doc.blocks[0].text.as_str()));
    assert_eq!(bt.x, 40);
    assert_eq!(bt.w, 320);
    assert_eq!(bt.h, 0);
    assert!(bt.centered);
    assert_eq!(bt.runs.len(), 2);
    assert_eq!(run_at(bt, 1).start, 17);
    assert_eq!(run_at(bt, 1).styles, CanvasStyles::CODE);
    let bi = &back.blocks[1];
    assert_eq!(bi.kind, BlockKind::Image);
    assert_eq!(bi.h, 300);
    assert_eq!(Some(bi.src.as_str()), Some("media/0001.png"));

    // Same output again
    assert_eq!(xml, back.to_xml());
}

fn parse_errors() {
    assert!(parse("<notes/>").is_err());
    assert!(parse("<canvas><text>").is_err());
    assert!(parse("").is_err());
    // Unknown elements and images without a source are skipped
    let doc = parse("<canvas><unknown/><image x=\"1\"/><text>a</text></canvas>").expect("no error");
    assert_eq!(doc.blocks.len(), 1);
}

fn shape_round_trip() {
    let mut doc = Doc::new();
    let sh = doc.add_shape(50, 60, 120, 80, ShapeKind::Diamond);
    sh.fill_style = ShapeFill::Sketch;
    sh.stroke_color = "accent".to_string();
    sh.stroke_width = 3;
    sh.rough = true;

    let xml = doc.to_xml();
    assert!(xml.contains("type=\"diamond\""));
    assert!(xml.contains("fill=\"sketch\""));
    assert!(xml.contains("stroke=\"accent\""));
    assert!(xml.contains("stroke_width=\"3\""));

    let back = parse(&xml).expect("no error");
    assert_eq!(back.blocks.len(), 1);
    let bs = &back.blocks[0];
    assert_eq!(bs.kind, BlockKind::Shape);
    assert_eq!(bs.shape_type, ShapeKind::Diamond);
    assert_eq!(bs.fill_style, ShapeFill::Sketch);
    assert_eq!(Some(bs.stroke_color.as_str()), Some("accent"));
    assert_eq!(bs.stroke_width, 3);
    assert!(bs.rough);

    assert_eq!(xml, back.to_xml());
}

fn cell(b: &CanvasBlock, r: i32, c: i32) -> Option<&str> {
    Some(b.cell(r, c))
}

fn table_round_trip() {
    let mut doc = Doc::new();
    let t = doc.add_table(10, 20, 2, 2);
    t.set_cell(0, 0, "Header A");
    t.set_cell(0, 1, "Header B");
    t.set_cell(1, 0, "Cell 1");
    t.set_cell(1, 1, "Cell 2");

    assert_eq!(cell(t, 0, 0), Some("Header A"));
    assert_eq!(cell(t, 1, 1), Some("Cell 2"));

    let xml = doc.to_xml();
    assert!(xml.contains("<cell row=\"0\" col=\"0\">Header A</cell>"));

    let back = parse(&xml).expect("no error");
    assert_eq!(back.blocks.len(), 1);
    let mut back = back;
    let bt = &mut back.blocks[0];
    assert_eq!(bt.kind, BlockKind::Table);
    assert_eq!(bt.table_rows, 2);
    assert_eq!(bt.table_cols, 2);
    assert_eq!(cell(bt, 0, 0), Some("Header A"));
    assert_eq!(cell(bt, 1, 1), Some("Cell 2"));

    // Test table manipulation
    {
        bt.insert_row(1);
        assert_eq!(bt.table_rows, 3);
        assert_eq!(cell(bt, 2, 1), Some("Cell 2"));
        bt.delete_row(1);
        assert_eq!(bt.table_rows, 2);
        assert_eq!(cell(bt, 1, 1), Some("Cell 2"));

        bt.insert_col(1);
        assert_eq!(bt.table_cols, 3);
        assert_eq!(cell(bt, 1, 2), Some("Cell 2"));
        bt.delete_col(1);
        assert_eq!(bt.table_cols, 2);
        assert_eq!(cell(bt, 1, 1), Some("Cell 2"));
    }
}

fn image_crop_round_trip() {
    let mut doc = Doc::new();
    let img = doc.add_image(0, 0, 100, 100, "media/0001.png");
    img.crop_x = 0.1;
    img.crop_y = 0.2;
    img.crop_w = 0.5;
    img.crop_h = 0.4;

    let xml = doc.to_xml();
    assert!(xml.contains("crop=\"0.1000,0.2000,0.5000,0.4000\""));

    let back = parse(&xml).expect("no error");
    let b = &back.blocks[0];
    approx(b.crop_x, 0.1, 0.001);
    approx(b.crop_y, 0.2, 0.001);
    approx(b.crop_w, 0.5, 0.001);
    approx(b.crop_h, 0.4, 0.001);
}

fn raise_remove() {
    let mut doc = Doc::new();
    doc.add_text(0, 0, 10, "a");
    doc.add_text(0, 0, 10, "b");
    doc.raise(0);
    assert_eq!(doc.blocks[1].text, "a");
    assert!(doc.remove(0));
    assert!(!doc.remove(1));
    assert_eq!(doc.blocks.len(), 1);
}

fn write_file(dir: &Path, name: &str) {
    set_contents(dir.join(name), "x");
}

fn media_path(dir: &Path, ext: Option<&str>) -> Option<String> {
    Some(canvas_doc_new_media_path(dir, ext.unwrap_or("")))
}

fn media_dir() -> &'static str {
    CANVAS_MEDIA_DIR
}

fn files() {
    let tmp = tmp_dir("canvas-XXXXXX");
    let dir = tmp.join("Note.canvas");

    // Missing directory: error; empty directory: empty page
    assert!(load(&dir).is_err());
    let media = dir.join(media_dir());
    std::fs::create_dir_all(&media).unwrap();
    let empty = load(&dir).expect("no error");
    assert_eq!(empty.blocks.len(), 0);

    assert_eq!(media_path(&dir, Some(".png")).as_deref(), Some("media/0001.png"));
    write_file(&media, "0001.png");
    write_file(&media, "0007.jpg");
    assert_eq!(media_path(&dir, None).as_deref(), Some("media/0008.png"));

    let mut doc = Doc::new();
    doc.add_image(0, 0, 10, 10, "media/0007.jpg");
    assert!(save(&doc, &dir));
    assert_eq!(doc.prune_media(&dir), 1);
    let kept = media.join("0007.jpg");
    let gone = media.join("0001.png");
    assert!(kept.exists());
    assert!(!gone.exists());

    let loaded = load(&dir).expect("no error");
    assert_eq!(loaded.blocks.len(), 1);

    let page = dir.join(CANVAS_PAGE_FILE);
    let _ = std::fs::remove_file(&kept);
    let _ = std::fs::remove_file(&page);
    let _ = std::fs::remove_dir(&media);
    let _ = std::fs::remove_dir(&dir);
    let _ = std::fs::remove_dir(&tmp);
}

fn create_delete() {
    let tmp = tmp_dir("canvas-XXXXXX");
    let dir = tmp.join("Plan.canvas");
    assert!(create(&dir, Some("Plan")));
    let doc = load(&dir).unwrap();
    assert_eq!(doc.blocks.len(), 1);
    let b = &doc.blocks[0];
    assert_eq!(Some(b.text.as_str()), Some("Plan"));
    assert_eq!(run_at(b, 0).styles, CanvasStyles::HEADING);

    let media = dir.join(media_dir());
    std::fs::create_dir_all(&media).unwrap();
    write_file(&media, "0001.png");
    assert!(delete(&dir));
    assert!(!dir.exists());

    // A file it does not know is kept, with the directory
    assert!(create(&dir, None));
    write_file(&dir, "other.txt");
    assert!(!delete(&dir));
    let other = dir.join("other.txt");
    assert!(other.exists());
    let _ = std::fs::remove_file(&other);
    let _ = std::fs::remove_dir(&dir);
    let _ = std::fs::remove_dir(&tmp);
}

fn export_path(dir: &Path, out: Option<&str>, ext: &str) -> String {
    canvas_doc_export_path(dir, out.map(Path::new), ext).to_str().unwrap().to_string()
}

fn export_md(dir: &Path) -> PathBuf {
    canvas_doc_export_markdown(dir).unwrap()
}

fn export_markdown() {
    let tmp = tmp_dir("canvas-XXXXXX");
    let dir = tmp.join("My Plan.canvas");
    assert!(create(&dir, Some("Plan")));
    let mut doc = load(&dir).unwrap();
    doc.add_image(0, 300, 10, 10, "media/0001.png");
    assert!(save(&doc, &dir));

    let first = export_md(&dir);
    assert_eq!(first, tmp.join("My Plan.md"));
    let md = std::fs::read_to_string(&first).unwrap();
    assert_eq!(md, "# Plan\n\n![](<My Plan.canvas/media/0001.png>)\n");
    // The name is taken: a numbered one
    let second = export_md(&dir);
    assert!(second.to_str().unwrap().ends_with(&format!("{}My Plan (2).md", std::path::MAIN_SEPARATOR)));
    // Another extension: its own free name
    assert_eq!(export_path(&dir, None, "png"), tmp.join("My Plan.png").to_str().unwrap());
    // Another folder
    assert_eq!(export_path(&dir, Some("/nowhere"), "svg"), "/nowhere/My Plan.svg");

    let _ = std::fs::remove_file(&first);
    let _ = std::fs::remove_file(&second);
    assert!(delete(&dir));
    let _ = std::fs::remove_dir(&tmp);
}

fn markdown() {
    let mut doc = Doc::new();
    doc.add_image(0, 200, 10, 10, "media/0001.png");
    let t = doc.add_text(300, 0, 100, "Title\nsome bold and code");
    t.add_run(0, 5, CanvasStyles::HEADING);
    t.add_run(11, 15, CanvasStyles::BOLD | CanvasStyles::ITALIC);
    t.add_run(20, 24, CanvasStyles::CODE);
    doc.add_text(0, 0, 100, "left");
    doc.add_text(0, 100, 100, ""); // empty box: skipped

    assert_eq!(
        doc.to_markdown("My Note.canvas/"),
        concat!("left\n\n", "# Title\nsome ***bold*** and `code`\n\n", "![](<My Note.canvas/media/0001.png>)\n")
    );
    assert!(doc.to_markdown("").contains("![](media/0001.png)"));
}

fn ids_and_bindings() {
    let mut doc = Doc::new();
    doc.add_text(10, 10, 200, "Start");
    doc.add_shape(300, 10, 100, 60, ShapeKind::Rect);
    doc.add_shape(200, 20, 100, 30, ShapeKind::Arrow);
    let [t, r, a] = &mut doc.blocks[..] else { panic!("three blocks") };
    assert_eq!(t.id, 1);
    assert_eq!(r.id, 2);
    assert_eq!(a.id, 3);
    a.start_id = t.id;
    a.end_id = r.id;
    r.locked = true;
    r.angle = 30.0;
    r.group = 4;
    a.group = 4;

    let xml = doc.to_xml();
    assert!(xml.contains("<text id=\"1\" x="));
    assert!(xml.contains("<shape id=\"3\" start=\"1\" end=\"2\" group=\"4\" type=\"arrow\""));
    let back = parse(&xml).expect("no error");
    let ba = &back.blocks[2];
    assert_eq!(ba.id, 3);
    assert_eq!(ba.start_id, 1);
    assert_eq!(ba.end_id, 2);
    assert!(back.blocks[1].locked);
    assert!(!ba.locked);
    assert_eq!(ba.group, 4);
    assert_eq!(back.blocks[0].group, 0);
    assert!(xml.contains("<shape id=\"2\" locked=\"1\" group=\"4\" angle=\"30.0\" type=\"rect\""));
    approx(back.blocks[1].angle, 30.0, 1e-9);
    approx(ba.angle, 0.0, 1e-9);
    approx(canvas_doc_angle(-90.0), 270.0, 1e-9);
    approx(canvas_doc_angle(359.99), 0.0, 1e-9);
    assert_eq!(xml, back.to_xml());

    // Ids kept out of order; a missing or repeated id gets a new one
    let page = concat!(
        "<canvas version=\"1\">",
        "<shape id=\"7\" type=\"rect\" x=\"0\" y=\"0\" w=\"20\" h=\"20\"/>",
        "<shape type=\"rect\" x=\"0\" y=\"0\" w=\"20\" h=\"20\"/>",
        "<shape id=\"7\" type=\"rect\" x=\"0\" y=\"0\" w=\"20\" h=\"20\"/>",
        "</canvas>"
    );
    let odd = parse(page).expect("no error");
    let (i0, i1, i2) = (odd.blocks[0].id, odd.blocks[1].id, odd.blocks[2].id);
    assert_eq!(i0, 7);
    assert!(i1 > 0);
    assert!(i2 > 0);
    assert_ne!(i1, i0);
    assert_ne!(i2, i0);
    assert_ne!(i2, i1);
}

fn shape_label() {
    let mut doc = Doc::new();
    let sh = doc.add_shape(10, 10, 120, 80, ShapeKind::Ellipse);
    sh.text = "Plan & build\n<v2>".to_string();
    doc.add_shape(200, 10, 120, 80, ShapeKind::Rect);

    let xml = doc.to_xml();
    assert!(xml.contains("label=\"Plan &amp; build&#10;&lt;v2&gt;\"/>"));
    let back = parse(&xml).expect("no error");
    assert_eq!(Some(back.blocks[0].text.as_str()), Some("Plan & build\n<v2>"));
    assert!(back.blocks[1].text.is_empty());
    assert_eq!(xml, back.to_xml());

    // Markdown: the label; a shape without one is left out
    assert_eq!(doc.to_markdown(""), "Plan & build\n<v2>\n");
}

/// Points and crops are written with a '.' decimal point; notes saved with
/// a ',' one (French locale: "16,3,17,0") still load
fn decimal_comma() {
    let mut doc = Doc::new();
    let b = doc.add_shape(0, 0, 40, 40, ShapeKind::Line);
    let pt = CanvasPoint { x: 16.5, y: 17.75 };
    b.points.push(pt);
    assert!(doc.to_xml().contains("points=\"16.5,17.8\""));

    let old = concat!(
        "<canvas version=\"1\">",
        "<shape type=\"arrow\" x=\"0\" y=\"0\" w=\"40\" h=\"40\" points=\"16,3,17,0 17,2,94,0\"/>",
        "<image x=\"0\" y=\"0\" w=\"10\" h=\"10\" src=\"media/a.png\" crop=\"0,1000,0,2000,0,5000,0,6000\"/>",
        "</canvas>"
    );
    let back = parse(old).expect("no error");
    let line = &back.blocks[0];
    let p = &line.points;
    assert_eq!(p.len(), 2);
    approx(p[0].x, 16.3, 1e-9);
    approx(p[0].y, 17.0, 1e-9);
    approx(p[1].x, 17.2, 1e-9);
    approx(p[1].y, 94.0, 1e-9);
    let img = &back.blocks[1];
    approx(img.crop_x, 0.1, 1e-9);
    approx(img.crop_h, 0.6, 1e-9);
}
