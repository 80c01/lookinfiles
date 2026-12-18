//! Unit tests of html (rust/lookin/src/markup/html.rs): HTML parsed into
//! text and tags: headings and inline styles, white space folded, entities,
//! links with their URL unless it is the text, anchors, abbreviations,
//! pre with its language, quotes with a bar, lists (bullets by depth,
//! numbers, letters and roman numerals, start, tasks from a checkbox),
//! tables with box borders (numbers right-aligned, a header row, long cells
//! cut), the title and meta subtitle, skipped scripts and comments, a
//! picture missing and its placeholder, the preview header; shown in a
//! buffer. No display needed but for the last test.

use crate::support::display::no_display;
use crate::support::md_out::{span_tag, Out};
use crate::support::{cstr, owned, setenv, Suite};
use gtk4::ffi as g;
use lookin::markup::html::{html_parse, render_html_to_buffer};
use lookin::markup::html_tags::ensure_html_tags;
use std::ffi::c_int;
use std::mem::MaybeUninit;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "html",
    display: true,
    cases: &[
        ("inline", inline),
        ("blocks", blocks),
        ("lists", lists),
        ("table", table),
        ("head_and_preview", head_and_preview),
        ("show", show),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

/// MD_OBJECT_GLYPH (markup/md_out.rs)
const MD_OBJECT_GLYPH: c_int = 1;

/// The texts of the spans of tag, joined with "|" (a span going on where
/// the last one ended: no "|")
fn spans(out: &Out, tag: &str) -> String {
    let mut s = String::new();
    let mut last_end = -1;
    for sp in out.spans() {
        if span_tag(sp) != tag {
            continue;
        }
        let t = out.chars(sp.start, sp.end);
        if !s.is_empty() && sp.start != last_end {
            s.push('|');
        }
        s.push_str(&t);
        last_end = sp.end;
    }
    s
}

#[track_caller]
fn check(out: &Out, tag: &str, expected: &str) {
    assert_eq!(spans(out, tag), expected);
}

fn parse(html: &str) -> Out {
    let h = cstr(html);
    // SAFETY: a C string
    Out(unsafe { html_parse(h.as_ptr(), null(), 0, null(), 0) })
}

fn inline() {
    let out = parse(
        "<h1>Big  title</h1><p>Some <b>bold</b>   and <i>it</i>&amp;<code>x</code></p>\
         <p>A <a href=\"http://x.org\">site</a>, <a href=\"http://y.org\">http://y.org</a>, \
         <a href=\"#top\">up</a>, <abbr title=\"HyperText\">HTML</abbr>.</p>",
    );
    assert_eq!(
        out.text(),
        "Big title\n\nSome bold and it&x\n\nA site ↗ [http://x.org], http://y.org, up [#top], \
         HTML (HyperText).\n\n"
    );
    check(&out, "html_h1", "Big title");
    check(&out, "html_bold", "bold");
    check(&out, "html_italic", "it");
    check(&out, "html_code", "x");
    check(&out, "html_link", "site|http://y.org|up");
    check(&out, "html_tag", " ↗ [http://x.org]| [#top]| (HyperText)");
}

fn blocks() {
    let out = parse(
        "<pre><code class=\"language-c\">int x;\n  y;</code></pre>\
         <blockquote>quoted <br>two</blockquote><script>hidden()</script><!-- no -->\
         <hr><dl><dt>Term</dt><dd>Def</dd></dl>",
    );
    assert_eq!(
        out.text(),
        "  ──  c  ──\nint x;\n  y;\n\n  │ quoted \n  │ two\n\n\
         ────────────────────────────────────────────────────────────────────────\n\n\
         Term\nDef\n"
    );
    check(&out, "html_code_header", "  ──  c  ──\n");
    check(&out, "html_pre", "int x;\n  y;");
    check(&out, "html_quote_bar", "  │ |  │ ");
    check(&out, "html_dt", "Term");
}

fn lists() {
    let out = parse(
        "<ul><li>a<ul><li>b<ul><li>c</li></ul></li></ul></li></ul>\
         <ol start=\"3\"><li>three</li><li>four</li></ol>\
         <ol type=\"a\"><li>x</li></ol><ol type=\"I\"><li>y</li><li>z</li></ol>\
         <ul><li><input type=\"checkbox\" checked> done</li><li><input type=checkbox> todo</li></ul>\
         <ul><li>first<p>second para</p></li></ul>",
    );
    assert_eq!(out.text(), "• a\n◦ b\n▪ c\n3. three\n4. four\na. x\nI. y\nII. z\n☑ done\n☐ todo\n• first\nsecond para\n");
    check(&out, "html_li_ul_d0", "• a|• first");
    check(&out, "html_li_ul_d2", "▪ c");
    check(&out, "html_li_task_d0", "☑ done|☐ todo");
    check(&out, "html_li_p_ul_d0", "second para");
    check(&out, "html_task_done", "☑ ");
}

fn table() {
    let out = parse(
        "<table><caption>Sizes</caption><tr><td>name</td><td>size</td></tr>\
         <tr><td>a</td><td>12</td></tr>\
         <tr><td>an extremely long cell that goes on past forty characters</td></tr></table>",
    );
    assert_eq!(
        out.text(),
        concat!(
            "  Sizes\n\n\n", // the caption's line break counted, then reset by its text
            "  ┌──────────────────────────────────────────┬──────┐\n",
            "  │ name                                     │ size │\n",
            "  ├──────────────────────────────────────────┼──────┤\n",
            "  │ a                                        │   12 │\n",
            "  │ an extremely long cell that goes on pas… │      │\n",
            "  └──────────────────────────────────────────┴──────┘\n\n\n"
        )
    );
    check(&out, "html_table_caption", "  Sizes\n");
    check(&out, "html_table_header", "  │ name                                     │ size │\n");
}

fn head_and_preview() {
    let h = cstr(
        "<head><title>The &amp; Title</title><meta name=\"author\" content=\"Ann\">\
         <meta name=\"description\" content=\"About it\"></head><body>text<img src=\"no.png\" \
         alt=\"Alt text\"></body>",
    );
    // SAFETY: C strings
    let out = Out(unsafe { html_parse(h.as_ptr(), c"/nonexistent/doc.html".as_ptr(), 1, c"doc.html".as_ptr(), 2048) });
    assert!(out
        .text()
        .starts_with("[ PREVIEW ] doc.html (2.0\u{a0}kB in all)\nShowing the first 64 KB of this large file.\n\n"));
    assert!(out.text().contains("The & Title\n"));
    assert!(out.text().contains("Ann  •  "));
    assert!(out.text().contains("About it\n"));
    assert!(out.text().ends_with("text\u{fffc} [Alt text]\n"));
    let glyphs = out.objects().iter().filter(|o| o.kind == MD_OBJECT_GLYPH).count();
    assert_eq!(glyphs, 4); // link, author, description, image
}

fn show() {
    if no_display() {
        return;
    }
    // SAFETY: GTK is started; the buffer is released below
    unsafe {
        let buffer = g::gtk_text_buffer_new(null_mut());
        ensure_html_tags(&gtk4::glib::translate::from_glib_none(buffer));
        render_html_to_buffer(buffer, null_mut(), c"<b>bold</b> text".as_ptr(), null(), 0, null(), 0);
        let mut a = MaybeUninit::<g::GtkTextIter>::uninit();
        let mut b = MaybeUninit::<g::GtkTextIter>::uninit();
        g::gtk_text_buffer_get_bounds(buffer, a.as_mut_ptr(), b.as_mut_ptr());
        let text = owned(g::gtk_text_buffer_get_text(buffer, a.as_ptr(), b.as_ptr(), 0));
        assert_eq!(text.as_deref(), Some("bold text\n"));
        let bold = g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(buffer), c"html_bold".as_ptr());
        assert!(g::gtk_text_iter_has_tag(a.as_ptr(), bold) != 0);
        glib::gobject_ffi::g_object_unref(buffer.cast());
    }
}
