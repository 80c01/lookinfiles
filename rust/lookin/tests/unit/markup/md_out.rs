//! md_out and the Markdown parser (markdown_parse): text, tag ranges,
//! links and objects.

use crate::support::md_out::{text_of, Out};
use crate::support::{cstr, owned, Suite};
use gtk4::gdk_pixbuf::ffi as pixbuf;
use lookin::markup::markdown_parse::markdown_parse;
use lookin::markup::md_out::*;
use std::ffi::c_int;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "md_out",
    display: false,
    cases: &[
        ("offsets", offsets),
        ("inline", inline),
        ("blocks", blocks),
        ("math", math),
        ("tables", tables),
        ("missing_image", missing_image),
        ("image_forms", image_forms),
        ("preview_banner", preview_banner),
        ("sources", sources),
    ],
    ..Suite::BASE
};

/// MD_OUT_OBJECT_CHAR (src/markup/md_out.h)
const OBJ: &str = "\u{fffc}";
// MdObjectKind (src/markup/md_out.h)
const MD_OBJECT_IMAGE: c_int = 0;
const MD_OBJECT_GLYPH: c_int = 1;
const MD_OBJECT_TABLE: c_int = 2;
const MD_OBJECT_CODE: c_int = 3;
const MD_OBJECT_MATH: c_int = 4;

/// markdown_parse() with NULL for the strings not given
fn parse(md: &str, doc_path: Option<&str>, is_preview: bool, file_name: Option<&str>, total: i64, widget_tables: bool) -> Out {
    let m = cstr(md);
    let d = doc_path.map(cstr);
    let f = file_name.map(cstr);
    // SAFETY: C strings or NULL; the MdOut is freed by Out
    Out(unsafe {
        markdown_parse(m.as_ptr(), d.as_ref().map_or(null(), |d| d.as_ptr()), is_preview.into(),
                       f.as_ref().map_or(null(), |f| f.as_ptr()), total, widget_tables.into())
    })
}

fn md(text: &str) -> Out {
    parse(text, None, false, None, 0, true)
}

fn find_object(out: &Out, kind: c_int) -> Option<&MdObject> {
    out.objects().iter().find(|o| o.kind == kind)
}

fn offset(out: &Out) -> c_int {
    // SAFETY: a live MdOut
    unsafe { md_out_offset(out.0) }
}

fn offsets() {
    let out = Out(md_out_new());
    // SAFETY: a live MdOut and C string literals
    unsafe { md_out_append(out.0, c"é".as_ptr(), -1) };
    assert_eq!(offset(&out), 1);
    // SAFETY: as above
    unsafe {
        md_out_append_tagged(out.0, c"àb".as_ptr(), c"md_bold".as_ptr());
        md_out_tag_from(out.0, 3, c"md_italic".as_ptr()); // empty: ignored
        md_out_add_glyph(out.0, c"note".as_ptr(), c"md_alert_note".as_ptr());
    }
    assert_eq!(offset(&out), 5);
    assert_eq!(out.text(), format!("éàb{OBJ} "));
    assert_eq!(out.spans().len(), 2);
    assert!(out.has_span("md_bold", "àb"));
    assert!(out.has_span("md_alert_note", &format!("{OBJ} ")));
    let glyph = find_object(&out, MD_OBJECT_GLYPH).expect("a glyph");
    assert_eq!(glyph.offset, 3);
    assert_eq!(text_of(glyph.name), Some("note"));
}

fn inline() {
    let out = md("Un **gras *imbriqué* fin** et `c` et [lien](u.md) \\é &amp;.");
    assert_eq!(out.text(), "Un gras imbriqué fin et c et lien é &.\n");
    assert!(out.has_span("md_bold", "gras imbriqué fin"));
    assert!(out.has_span("md_italic", "imbriqué"));
    assert!(out.has_span("md_inline_code", "c"));
    assert!(out.has_span("md_link", "lien"));
    assert_eq!(out.links().len(), 1);
    let link = &out.links()[0];
    assert_eq!(text_of(link.url), Some("u.md"));
    assert_eq!(out.chars(link.start, link.end), "lien");
    // The whole text has the body tag
    assert!(out.has_span("md_body", out.text()));
}

fn blocks() {
    let out = md("# Titre\n\n- un\n2. deux\n\n> [!NOTE]\n> texte\n\n```c\nint x;\n```\n");
    assert!(out.has_span("md_h1", "Titre\n"));
    assert!(out.has_span("md_rule", " \n"));
    assert!(out.has_span("md_li_ul_d0", "●\tun"));
    assert!(out.has_span("md_list_bullet", "2.\t"));
    assert!(out.has_span("md_alert_note", "Note\n"));
    assert!(out.has_span("md_code_block", "int x;\n"));
    let code = find_object(&out, MD_OBJECT_CODE).expect("a code object");
    assert_eq!(text_of(code.name), Some("c"));
    assert_eq!(text_of(code.text), Some("int x;\n"));
    assert_eq!(out.chars(code.offset, code.offset + 6), "int x;");
    assert!(find_object(&out, MD_OBJECT_GLYPH).is_some());
}

/// The TeX of the formulas of markdown, "|"-separated, display ones in []
fn formulas(markdown: &str) -> String {
    let out = md(markdown);
    let mut s = String::new();
    for o in out.objects() {
        if o.kind != MD_OBJECT_MATH {
            continue;
        }
        if !s.is_empty() {
            s.push('|');
        }
        let text = text_of(o.text).unwrap_or("(null)");
        if o.name.is_null() {
            s.push_str(text);
        } else {
            s.push_str(&format!("[{text}]"));
        }
    }
    s
}

fn check_formulas(markdown: &str, expected: &str) {
    assert_eq!(formulas(markdown), expected);
}

fn math() {
    check_formulas("Euler: $e^{i\\pi}+1=0$ and \\(a_b\\).", "e^{i\\pi}+1=0|a_b");
    check_formulas("From $5 to $10, $ x $ or \\$y\\$.", ""); // prices, spaces, escapes
    check_formulas("`$HOME` and $PATH and `$x`", ""); // not across code
    check_formulas("Inline $$x^2$$ display", "[x^2]");
    check_formulas("$$\n\\sum_{i=1}^n i\n$$\n", "[\n\\sum_{i=1}^n i\n]");
    check_formulas("\\[ a \\]", "[ a ]");
    check_formulas("\\begin{align}\na &= b\n\\end{align}\n", "[\\begin{align}\na &= b\n\\end{align}]");
    check_formulas("```math\nE = mc^2\n```\n", "[E = mc^2\n]");
    check_formulas("$$ $$ and $a*b*c$ *d*", "a*b*c"); // emphasis not in math

    // A display formula is a centred line of its own
    let out = md("Before $$x$$ after");
    assert_eq!(out.text(), format!("Before \n{OBJ}\nafter\n"));
    assert!(out.has_span("md_math_display", &format!("{OBJ}\n")));
    let block = md("$$\nx\n$$\n\nText");
    assert!(block.text().starts_with(&format!("{OBJ}\n")));
    assert!(!block.text().contains('$'));
}

fn tables() {
    let text_md = "| a | b |\n|:--|--:|\n| 1 | **2** |\n";
    let widgets = md(text_md);
    let table = find_object(&widgets, MD_OBJECT_TABLE).expect("a table");
    assert_eq!(table.cols, 2);
    // SAFETY: the GPtrArrays of a live table object
    unsafe {
        assert_eq!((*table.rows).len, 2);
        assert_eq!((*table.aligns).len, 2);
    }
    assert_eq!(widgets.chars(table.offset, table.offset + 2), format!("{OBJ}\n"));

    let text = parse(text_md, None, false, None, 0, false);
    assert!(find_object(&text, MD_OBJECT_TABLE).is_none());
    assert!(text.text().contains("│ 1   │ 2   │\n")); // columns of at least 3
    assert!(text.has_span("md_table_header", "│ a   │ b   │\n"));
}

fn missing_image() {
    let out = md("![alt](/no/such/picture.png)");
    assert!(find_object(&out, MD_OBJECT_IMAGE).is_none());
    assert!(find_object(&out, MD_OBJECT_GLYPH).is_some());
    assert!(out.has_span("md_image", &format!("{OBJ} [alt]")));
}

/// Count of the pictures of markdown read beside dir
fn count_images(markdown: &str, doc_path: &str) -> usize {
    let out = parse(markdown, Some(doc_path), false, None, 0, true);
    out.objects().iter().filter(|o| o.kind == MD_OBJECT_IMAGE).count()
}

fn save_png(pix: *mut pixbuf::GdkPixbuf, path: &std::path::Path) -> bool {
    let p = cstr(path.to_str().unwrap());
    // SAFETY: a live pixbuf, C strings, NULL option lists (gdk_pixbuf_save()
    // without options)
    unsafe { pixbuf::gdk_pixbuf_savev(pix, p.as_ptr(), c"png".as_ptr(), null_mut(), null_mut(), null_mut()) != 0 }
}

fn image_forms() {
    let dir = crate::support::tmp_dir("md_out_XXXXXX");
    // SAFETY: a new 4x4 RGB pixbuf, unreferenced at the end
    let pix = unsafe { pixbuf::gdk_pixbuf_new(pixbuf::GDK_COLORSPACE_RGB, 0, 8, 4, 4) };
    assert!(!pix.is_null());
    // SAFETY: as above
    unsafe { pixbuf::gdk_pixbuf_fill(pix, 0) };
    let png = dir.join("a.png");
    let spaced = dir.join("my pic.png");
    assert!(save_png(pix, &png));
    assert!(save_png(pix, &spaced));
    let doc = dir.join("README.md");
    let doc = doc.to_str().unwrap();
    let p = cstr(png.to_str().unwrap());
    // SAFETY: a C string; the URI is g_malloc'd
    let uri = unsafe { owned(glib::ffi::g_filename_to_uri(p.as_ptr(), null(), null_mut())) }.unwrap();
    let by_uri = format!("![x]({uri})");
    let shown = [
        "![x](a.png)", "![x](./a.png \"title\")", "![x](<my pic.png>)", "![x](my%20pic.png)",
        "![x](a.png?raw=true)", "<img src=\"a.png\">", "<p align=\"center\">\n  <img width=\"2\" src='a.png'/>\n</p>",
        &by_uri,
    ];
    for s in shown {
        assert_eq!(count_images(s, doc), 1, "{s}");
    }
    assert_eq!(count_images("![x](https://example.com/a.png)", doc), 0); // never fetched
    // A badge: a picture inside a link
    let badge = parse("[![b](a.png)](https://example.com/ci) after", Some(doc), false, None, 0, true);
    assert!(find_object(&badge, MD_OBJECT_IMAGE).is_some());
    assert!(badge.has_span("md_link", OBJ));
    assert_eq!(text_of(badge.links()[0].url), Some("https://example.com/ci"));
    assert!(badge.text().contains(" after"));
    drop(badge);
    // SAFETY: the pixbuf made above
    unsafe { glib::gobject_ffi::g_object_unref(pix.cast()) };
    let _ = std::fs::remove_file(&png);
    let _ = std::fs::remove_file(&spaced);
    let _ = std::fs::remove_dir(&dir);
}

fn preview_banner() {
    let out = parse("x", None, true, Some("big.md"), 1234, true);
    assert!(out.text().starts_with("  [ PREVIEW ] big.md (1234 bytes total)"));
}

fn source_offset(out: Option<&Out>, line: c_int) -> c_int {
    // SAFETY: NULL or the sources of a live MdOut
    unsafe { md_source_offset(out.map_or(null(), |o| o.sources()), line) }
}

fn source_line(out: Option<&Out>, offset: c_int) -> c_int {
    // SAFETY: as above
    unsafe { md_source_line(out.map_or(null(), |o| o.sources()), offset) }
}

/// The text shown from the offset of source line line
fn text_at_line(out: &Out, line: c_int) -> String {
    let offset = source_offset(Some(out), line);
    assert!(offset >= 0);
    out.chars(offset, (offset + 4).min(out.n_chars()))
}

fn sources() {
    let text = "# Title\n\nPara one\nline two\n\n```c\nint a;\nint b;\n```\n- item\n";
    let out = parse(text, None, true, Some("doc.md"), 99, true);
    assert_eq!(text_at_line(&out, 0), "Titl");
    // The lines of a paragraph are one point, a blank line goes with the line before
    assert_eq!(text_at_line(&out, 3), "Para");
    assert_eq!(source_offset(Some(&out), 2), source_offset(Some(&out), 3));
    assert_eq!(text_at_line(&out, 6), "int ");
    assert_eq!(source_offset(Some(&out), 7), source_offset(Some(&out), 6) + 7);
    let item = text_at_line(&out, 9);
    assert!(item.contains("it"));
    // Back from the text to the source; the banner goes with the first line
    assert_eq!(source_line(Some(&out), source_offset(Some(&out), 7)), 7);
    assert_eq!(source_line(Some(&out), 0), 0);
    assert_eq!(source_offset(None, 3), -1);
    assert_eq!(source_line(None, 3), -1);
}
