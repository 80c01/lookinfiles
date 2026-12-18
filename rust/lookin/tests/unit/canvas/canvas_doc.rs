//! canvas_doc: canvas note pages (page.xml), styled runs, media files and
//! the Markdown export. Headless.

use crate::support::app::gstr;
use crate::support::{borrowed, cstr, owned, set_contents, tmp_dir, Suite};
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_doc::{canvas_doc_export_markdown, canvas_doc_export_path, canvas_doc_to_markdown};
use lookin::canvas::canvas_page_private::*;
use lookin::glib::{array_items, ptr_array_items};
use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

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

/// A document freed when dropped (g_autoptr(CanvasDoc))
struct Doc(*mut CanvasDoc);

impl Drop for Doc {
    fn drop(&mut self) {
        // SAFETY: a document owned here, freed once
        unsafe { canvas_doc_free(self.0) };
    }
}

impl Doc {
    fn new() -> Doc {
        Doc(canvas_doc_new())
    }

    fn blocks(&self) -> Vec<*mut CanvasBlock> {
        // SAFETY: the document's array of blocks
        unsafe { ptr_array_items::<CanvasBlock>((*self.0).blocks).to_vec() }
    }

    fn block(&self, i: usize) -> &mut CanvasBlock {
        // SAFETY: a block of the document, alive as long as it
        unsafe { &mut *self.blocks()[i] }
    }

    fn len(&self) -> usize {
        self.blocks().len()
    }

    fn text(&self, x: i32, y: i32, w: i32, t: &str) -> &mut CanvasBlock {
        let t = cstr(t);
        // SAFETY: the live document, a C string
        unsafe { &mut *canvas_doc_add_text(self.0, x, y, w, t.as_ptr()) }
    }

    fn image(&self, x: i32, y: i32, w: i32, h: i32, src: &str) -> &mut CanvasBlock {
        let s = cstr(src);
        // SAFETY: the live document, a C string
        unsafe { &mut *canvas_doc_add_image(self.0, x, y, w, h, s.as_ptr()) }
    }

    fn shape(&self, x: i32, y: i32, w: i32, h: i32, ty: i32) -> &mut CanvasBlock {
        // SAFETY: the live document
        unsafe { &mut *canvas_doc_add_shape(self.0, x, y, w, h, ty) }
    }

    fn xml(&self) -> String {
        // SAFETY: the live document; the text handed over
        unsafe { owned(canvas_doc_to_xml(self.0)) }.unwrap()
    }

    fn markdown(&self, prefix: Option<&str>) -> String {
        let p = prefix.map(cstr);
        // SAFETY: the live document, NULL or a C string; the text handed over
        unsafe { owned(canvas_doc_to_markdown(self.0, p.as_ref().map_or(null(), |p| p.as_ptr()))) }.unwrap()
    }
}

/// canvas_doc_parse(): the document, or the error's presence
fn parse(xml: &str) -> Result<Doc, ()> {
    let x = cstr(xml);
    let mut err: *mut glib::ffi::GError = null_mut();
    // SAFETY: a C string, an error location
    let d = unsafe { canvas_doc_parse(x.as_ptr(), -1, (&mut err as *mut *mut glib::ffi::GError).cast()) };
    take_error(d.is_null(), err)?;
    Ok(Doc(d))
}

/// Ok when not failed (no error set), Err when failed (an error set)
fn take_error(failed: bool, err: *mut glib::ffi::GError) -> Result<(), ()> {
    if failed {
        assert!(!err.is_null());
        // SAFETY: the error set
        unsafe { glib::ffi::g_error_free(err) };
        Err(())
    } else {
        assert!(err.is_null());
        Ok(())
    }
}

fn err_loc(err: &mut *mut glib::ffi::GError) -> *mut *mut c_void {
    (err as *mut *mut glib::ffi::GError).cast()
}

fn load(dir: &Path) -> Result<Doc, ()> {
    let d = cstr(dir.to_str().unwrap());
    let mut err = null_mut();
    // SAFETY: a C string, an error location
    let doc = unsafe { canvas_doc_load(d.as_ptr(), err_loc(&mut err)) };
    take_error(doc.is_null(), err)?;
    Ok(Doc(doc))
}

fn save(doc: &Doc, dir: &Path) -> bool {
    let d = cstr(dir.to_str().unwrap());
    let mut err = null_mut();
    // SAFETY: a document, a C string, an error location
    let ok = unsafe { canvas_doc_save(doc.0, d.as_ptr(), err_loc(&mut err)) } != 0;
    take_error(!ok, err).is_ok()
}

fn create(dir: &Path, title: Option<&str>) -> bool {
    let (d, t) = (cstr(dir.to_str().unwrap()), title.map(cstr));
    // SAFETY: C strings
    unsafe { canvas_doc_create(d.as_ptr(), t.as_ref().map_or(null(), |t| t.as_ptr()), null_mut()) != 0 }
}

fn delete(dir: &Path) -> bool {
    let d = cstr(dir.to_str().unwrap());
    // SAFETY: a C string
    unsafe { canvas_doc_delete(d.as_ptr()) != 0 }
}

fn runs(b: &CanvasBlock) -> &[CanvasRun] {
    // SAFETY: the block's array of runs
    unsafe { array_items::<CanvasRun>(b.runs) }
}

fn run_at(b: &CanvasBlock, i: usize) -> CanvasRun {
    let r = runs(b);
    assert!(i < r.len());
    r[i]
}

fn add_run(b: &mut CanvasBlock, s: i32, e: i32, st: u32) {
    // SAFETY: a block
    unsafe { canvas_block_add_run(b, s, e, st) };
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string alive while the case reads it
    unsafe { borrowed(p) }
}

fn approx(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() <= eps, "{a} != {b}");
}

fn runs_merge() {
    let doc = Doc::new();
    let b = doc.text(0, 0, 0, "héllo world");
    assert!(b.w > 0);
    add_run(b, 0, 5, CANVAS_STYLE_BOLD);
    add_run(b, 3, 8, CANVAS_STYLE_ITALIC);
    add_run(b, 20, 30, CANVAS_STYLE_BOLD); // out of the text: ignored
    add_run(b, 2, 2, CANVAS_STYLE_BOLD); // empty: ignored
    assert_eq!(runs(b).len(), 3);
    assert_eq!(run_at(b, 0).start, 0);
    assert_eq!(run_at(b, 0).end, 3);
    assert_eq!(run_at(b, 0).styles, CANVAS_STYLE_BOLD);
    assert_eq!(run_at(b, 1).styles, CANVAS_STYLE_BOLD | CANVAS_STYLE_ITALIC);
    assert_eq!(run_at(b, 2).start, 5);
    assert_eq!(run_at(b, 2).end, 8);
}

fn xml_round_trip() {
    let doc = Doc::new();
    let t = doc.text(40, 60, 320, "Agenda <today> & é\nline 2");
    add_run(t, 0, 6, CANVAS_STYLE_HEADING | CANVAS_STYLE_BOLD);
    add_run(t, 17, 18, CANVAS_STYLE_CODE);
    t.centered = 1;
    doc.image(400, 60, 480, 300, "media/0001.png");

    let xml = doc.xml();
    assert!(xml.contains("<span s=\"b h\">Agenda</span>"));
    assert!(xml.contains("&lt;today&gt; &amp; "));
    assert!(xml.contains("src=\"media/0001.png\""));
    assert!(xml.contains(" align=\"center\">"));

    let back = parse(&xml).expect("no error");
    assert_eq!(back.len(), 2);
    let bt = back.block(0);
    assert_eq!(bt.kind, CANVAS_BLOCK_TEXT);
    assert_eq!(s(bt.text), s(doc.block(0).text));
    assert_eq!(bt.x, 40);
    assert_eq!(bt.w, 320);
    assert_eq!(bt.h, 0);
    assert_ne!(bt.centered, 0);
    assert_eq!(runs(bt).len(), 2);
    assert_eq!(run_at(bt, 1).start, 17);
    assert_eq!(run_at(bt, 1).styles, CANVAS_STYLE_CODE);
    let bi = back.block(1);
    assert_eq!(bi.kind, CANVAS_BLOCK_IMAGE);
    assert_eq!(bi.h, 300);
    assert_eq!(s(bi.src), Some("media/0001.png"));

    // Same output again
    assert_eq!(xml, back.xml());
}

fn parse_errors() {
    assert!(parse("<notes/>").is_err());
    assert!(parse("<canvas><text>").is_err());
    assert!(parse("").is_err());
    // Unknown elements and images without a source are skipped
    let doc = parse("<canvas><unknown/><image x=\"1\"/><text>a</text></canvas>").expect("no error");
    assert_eq!(doc.len(), 1);
}

fn shape_round_trip() {
    let doc = Doc::new();
    let sh = doc.shape(50, 60, 120, 80, CANVAS_SHAPE_DIAMOND);
    sh.fill_style = CANVAS_FILL_SKETCH;
    // SAFETY: the block's string, g_malloc'd
    unsafe { glib::ffi::g_free(sh.stroke_color.cast()) };
    sh.stroke_color = gstr("accent");
    sh.stroke_width = 3;
    sh.rough = 1;

    let xml = doc.xml();
    assert!(xml.contains("type=\"diamond\""));
    assert!(xml.contains("fill=\"sketch\""));
    assert!(xml.contains("stroke=\"accent\""));
    assert!(xml.contains("stroke_width=\"3\""));

    let back = parse(&xml).expect("no error");
    assert_eq!(back.len(), 1);
    let bs = back.block(0);
    assert_eq!(bs.kind, CANVAS_BLOCK_SHAPE);
    assert_eq!(bs.shape_type, CANVAS_SHAPE_DIAMOND);
    assert_eq!(bs.fill_style, CANVAS_FILL_SKETCH);
    assert_eq!(s(bs.stroke_color), Some("accent"));
    assert_eq!(bs.stroke_width, 3);
    assert_ne!(bs.rough, 0);

    assert_eq!(xml, back.xml());
}

fn cell(b: &CanvasBlock, r: i32, c: i32) -> Option<&'static str> {
    // SAFETY: a table block; the cell's text lives in it
    s(unsafe { canvas_table_get_cell(b, r, c) })
}

fn set_cell(b: &mut CanvasBlock, r: i32, c: i32, t: &str) {
    let t = cstr(t);
    // SAFETY: a table block, a C string
    unsafe { canvas_table_set_cell(b, r, c, t.as_ptr()) };
}

fn table_round_trip() {
    let doc = Doc::new();
    // SAFETY: the live document
    let t = unsafe { &mut *canvas_doc_add_table(doc.0, 10, 20, 2, 2) };
    set_cell(t, 0, 0, "Header A");
    set_cell(t, 0, 1, "Header B");
    set_cell(t, 1, 0, "Cell 1");
    set_cell(t, 1, 1, "Cell 2");

    assert_eq!(cell(t, 0, 0), Some("Header A"));
    assert_eq!(cell(t, 1, 1), Some("Cell 2"));

    let xml = doc.xml();
    assert!(xml.contains("<cell row=\"0\" col=\"0\">Header A</cell>"));

    let back = parse(&xml).expect("no error");
    assert_eq!(back.len(), 1);
    let bt = back.block(0);
    assert_eq!(bt.kind, CANVAS_BLOCK_TABLE);
    assert_eq!(bt.table_rows, 2);
    assert_eq!(bt.table_cols, 2);
    assert_eq!(cell(bt, 0, 0), Some("Header A"));
    assert_eq!(cell(bt, 1, 1), Some("Cell 2"));

    // Test table manipulation
    // SAFETY: a table block
    unsafe {
        canvas_table_insert_row(bt, 1);
        assert_eq!(bt.table_rows, 3);
        assert_eq!(cell(bt, 2, 1), Some("Cell 2"));
        canvas_table_delete_row(bt, 1);
        assert_eq!(bt.table_rows, 2);
        assert_eq!(cell(bt, 1, 1), Some("Cell 2"));

        canvas_table_insert_col(bt, 1);
        assert_eq!(bt.table_cols, 3);
        assert_eq!(cell(bt, 1, 2), Some("Cell 2"));
        canvas_table_delete_col(bt, 1);
        assert_eq!(bt.table_cols, 2);
        assert_eq!(cell(bt, 1, 1), Some("Cell 2"));
    }
}

fn image_crop_round_trip() {
    let doc = Doc::new();
    let img = doc.image(0, 0, 100, 100, "media/0001.png");
    img.crop_x = 0.1;
    img.crop_y = 0.2;
    img.crop_w = 0.5;
    img.crop_h = 0.4;

    let xml = doc.xml();
    assert!(xml.contains("crop=\"0.1000,0.2000,0.5000,0.4000\""));

    let back = parse(&xml).expect("no error");
    let b = back.block(0);
    approx(b.crop_x, 0.1, 0.001);
    approx(b.crop_y, 0.2, 0.001);
    approx(b.crop_w, 0.5, 0.001);
    approx(b.crop_h, 0.4, 0.001);
}

fn raise_remove() {
    let doc = Doc::new();
    let a: *mut CanvasBlock = doc.text(0, 0, 10, "a");
    let b: *mut CanvasBlock = doc.text(0, 0, 10, "b");
    // SAFETY: blocks of the document
    unsafe {
        canvas_doc_raise(doc.0, a);
        assert_eq!(doc.blocks()[1], a);
        assert_ne!(canvas_doc_remove(doc.0, b), 0);
        assert_eq!(canvas_doc_remove(doc.0, b), 0);
    }
    assert_eq!(doc.len(), 1);
}

fn write_file(dir: &Path, name: &str) {
    set_contents(dir.join(name), "x");
}

fn media_path(dir: &Path, ext: Option<&str>) -> Option<String> {
    let (d, e) = (cstr(dir.to_str().unwrap()), ext.map(cstr));
    // SAFETY: C strings; the result handed over
    unsafe { owned(canvas_doc_new_media_path(d.as_ptr(), e.as_ref().map_or(null(), |e| e.as_ptr()))) }
}

fn media_dir() -> &'static str {
    CANVAS_MEDIA_DIR.to_str().unwrap()
}

fn files() {
    let tmp = tmp_dir("canvas-XXXXXX");
    let dir = tmp.join("Note.canvas");

    // Missing directory: error; empty directory: empty page
    assert!(load(&dir).is_err());
    let media = dir.join(media_dir());
    std::fs::create_dir_all(&media).unwrap();
    let empty = load(&dir).expect("no error");
    assert_eq!(empty.len(), 0);

    assert_eq!(media_path(&dir, Some(".png")).as_deref(), Some("media/0001.png"));
    write_file(&media, "0001.png");
    write_file(&media, "0007.jpg");
    assert_eq!(media_path(&dir, None).as_deref(), Some("media/0008.png"));

    let doc = Doc::new();
    doc.image(0, 0, 10, 10, "media/0007.jpg");
    assert!(save(&doc, &dir));
    let dc = cstr(dir.to_str().unwrap());
    // SAFETY: a document, a C string
    assert_eq!(unsafe { canvas_doc_prune_media(doc.0, dc.as_ptr()) }, 1);
    let kept = media.join("0007.jpg");
    let gone = media.join("0001.png");
    assert!(kept.exists());
    assert!(!gone.exists());

    let loaded = load(&dir).expect("no error");
    assert_eq!(loaded.len(), 1);

    let page = dir.join(CANVAS_PAGE_FILE.to_str().unwrap());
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
    assert_eq!(doc.len(), 1);
    let b = doc.block(0);
    assert_eq!(s(b.text), Some("Plan"));
    assert_eq!(run_at(b, 0).styles, CANVAS_STYLE_HEADING);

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
    let (d, o, e) = (cstr(dir.to_str().unwrap()), out.map(cstr), cstr(ext));
    // SAFETY: C strings; the result handed over
    unsafe { owned(canvas_doc_export_path(d.as_ptr(), o.as_ref().map_or(null(), |o| o.as_ptr()), e.as_ptr())) }.unwrap()
}

fn export_md(dir: &Path) -> PathBuf {
    let d = cstr(dir.to_str().unwrap());
    // SAFETY: a C string; the result handed over
    PathBuf::from(unsafe { owned(canvas_doc_export_markdown(d.as_ptr(), null_mut())) }.unwrap())
}

fn export_markdown() {
    let tmp = tmp_dir("canvas-XXXXXX");
    let dir = tmp.join("My Plan.canvas");
    assert!(create(&dir, Some("Plan")));
    let doc = load(&dir).unwrap();
    doc.image(0, 300, 10, 10, "media/0001.png");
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
    let doc = Doc::new();
    doc.image(0, 200, 10, 10, "media/0001.png");
    let t = doc.text(300, 0, 100, "Title\nsome bold and code");
    add_run(t, 0, 5, CANVAS_STYLE_HEADING);
    add_run(t, 11, 15, CANVAS_STYLE_BOLD | CANVAS_STYLE_ITALIC);
    add_run(t, 20, 24, CANVAS_STYLE_CODE);
    doc.text(0, 0, 100, "left");
    doc.text(0, 100, 100, ""); // empty box: skipped

    assert_eq!(
        doc.markdown(Some("My Note.canvas/")),
        concat!("left\n\n", "# Title\nsome ***bold*** and `code`\n\n", "![](<My Note.canvas/media/0001.png>)\n")
    );
    assert!(doc.markdown(None).contains("![](media/0001.png)"));
}

fn ids_and_bindings() {
    let doc = Doc::new();
    let t: *mut CanvasBlock = doc.text(10, 10, 200, "Start");
    let r: *mut CanvasBlock = doc.shape(300, 10, 100, 60, CANVAS_SHAPE_RECT);
    let a: *mut CanvasBlock = doc.shape(200, 20, 100, 30, CANVAS_SHAPE_ARROW);
    // SAFETY: blocks of the document
    let (t, r, a) = unsafe { (&mut *t, &mut *r, &mut *a) };
    assert_eq!(t.id, 1);
    assert_eq!(r.id, 2);
    assert_eq!(a.id, 3);
    a.start_id = t.id;
    a.end_id = r.id;
    r.locked = 1;
    r.angle = 30.0;
    r.group = 4;
    a.group = 4;

    let xml = doc.xml();
    assert!(xml.contains("<text id=\"1\" x="));
    assert!(xml.contains("<shape id=\"3\" start=\"1\" end=\"2\" group=\"4\" type=\"arrow\""));
    let back = parse(&xml).expect("no error");
    let ba = back.block(2);
    assert_eq!(ba.id, 3);
    assert_eq!(ba.start_id, 1);
    assert_eq!(ba.end_id, 2);
    assert_ne!(back.block(1).locked, 0);
    assert_eq!(ba.locked, 0);
    assert_eq!(ba.group, 4);
    assert_eq!(back.block(0).group, 0);
    assert!(xml.contains("<shape id=\"2\" locked=\"1\" group=\"4\" angle=\"30.0\" type=\"rect\""));
    approx(back.block(1).angle, 30.0, 1e-9);
    approx(ba.angle, 0.0, 1e-9);
    approx(canvas_doc_angle(-90.0), 270.0, 1e-9);
    approx(canvas_doc_angle(359.99), 0.0, 1e-9);
    assert_eq!(xml, back.xml());

    // Ids kept out of order; a missing or repeated id gets a new one
    let page = concat!(
        "<canvas version=\"1\">",
        "<shape id=\"7\" type=\"rect\" x=\"0\" y=\"0\" w=\"20\" h=\"20\"/>",
        "<shape type=\"rect\" x=\"0\" y=\"0\" w=\"20\" h=\"20\"/>",
        "<shape id=\"7\" type=\"rect\" x=\"0\" y=\"0\" w=\"20\" h=\"20\"/>",
        "</canvas>"
    );
    let odd = parse(page).expect("no error");
    let (i0, i1, i2) = (odd.block(0).id, odd.block(1).id, odd.block(2).id);
    assert_eq!(i0, 7);
    assert!(i1 > 0);
    assert!(i2 > 0);
    assert_ne!(i1, i0);
    assert_ne!(i2, i0);
    assert_ne!(i2, i1);
}

fn shape_label() {
    let doc = Doc::new();
    let sh = doc.shape(10, 10, 120, 80, CANVAS_SHAPE_ELLIPSE);
    sh.text = gstr("Plan & build\n<v2>");
    doc.shape(200, 10, 120, 80, CANVAS_SHAPE_RECT);

    let xml = doc.xml();
    assert!(xml.contains("label=\"Plan &amp; build&#10;&lt;v2&gt;\"/>"));
    let back = parse(&xml).expect("no error");
    assert_eq!(s(back.block(0).text), Some("Plan & build\n<v2>"));
    assert!(back.block(1).text.is_null());
    assert_eq!(xml, back.xml());

    // Markdown: the label; a shape without one is left out
    assert_eq!(doc.markdown(None), "Plan & build\n<v2>\n");
}

/// Points and crops are written with a '.' decimal point; notes saved with
/// a ',' one (French locale: "16,3,17,0") still load
fn decimal_comma() {
    let doc = Doc::new();
    let b = doc.shape(0, 0, 40, 40, CANVAS_SHAPE_LINE);
    let pt = CanvasPoint { x: 16.5, y: 17.75 };
    // SAFETY: the block's array of CanvasPoint
    unsafe { glib::ffi::g_array_append_vals(b.points.cast(), (&pt as *const CanvasPoint).cast(), 1) };
    assert!(doc.xml().contains("points=\"16.5,17.8\""));

    let old = concat!(
        "<canvas version=\"1\">",
        "<shape type=\"arrow\" x=\"0\" y=\"0\" w=\"40\" h=\"40\" points=\"16,3,17,0 17,2,94,0\"/>",
        "<image x=\"0\" y=\"0\" w=\"10\" h=\"10\" src=\"media/a.png\" crop=\"0,1000,0,2000,0,5000,0,6000\"/>",
        "</canvas>"
    );
    let back = parse(old).expect("no error");
    let line = back.block(0);
    // SAFETY: the block's array of CanvasPoint
    let p = unsafe { array_items::<CanvasPoint>(line.points) };
    assert_eq!(p.len(), 2);
    approx(p[0].x, 16.3, 1e-9);
    approx(p[0].y, 17.0, 1e-9);
    approx(p[1].x, 17.2, 1e-9);
    approx(p[1].y, 94.0, 1e-9);
    let img = back.block(1);
    approx(img.crop_x, 0.1, 1e-9);
    approx(img.crop_h, 0.6, 1e-9);
}
