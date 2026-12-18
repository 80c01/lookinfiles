//! rich_parse: the HTML and Org parsers into MdOut (src/markup/html.c,
//! src/org/org_render.c): text, tags, objects and Org preview lines.

use crate::support::md_out::Out;
use crate::support::{borrowed, cstr, Suite};
use lookin::markup::html::html_parse;
use lookin::markup::md_out::{md_source_line, md_source_offset};
use lookin::org::org_render::{org_render_parse, OrgLineInfo};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "rich_parse",
    display: false,
    cases: &[("html", html), ("org_lines", org_lines), ("org_fold", org_fold)],
    ..Suite::BASE
};

// MdObjectKind (src/markup/md_out.h)
const MD_OBJECT_GLYPH: c_int = 1;
/// MD_OUT_OBJECT_CHAR (src/markup/md_out.h)
const MD_OUT_OBJECT_CHAR: &str = "\u{fffc}";
// OrgGlobalFold (src/org/org_render.h)
use lookin::org::org_render::ORG_GLOBAL_SHOW_ALL;

fn html() {
    let text = cstr("<h1>Titre</h1><p>Un <b>gras</b> et <i>é</i>.</p><img src=\"/no/such.png\" alt=\"pic\">");
    // SAFETY: a C string; the MdOut is freed by Out
    let out = Out(unsafe { html_parse(text.as_ptr(), std::ptr::null(), 0, std::ptr::null(), 0) });
    assert!(out.text().contains("Titre"));
    assert!(out.has_span("html_bold", "gras"));
    assert!(out.text().contains("[pic]"));
    // The missing picture is a glyph object on its own character
    assert_eq!(out.objects().len(), 1);
    let glyph = &out.objects()[0];
    assert_eq!(glyph.kind, MD_OBJECT_GLYPH);
    assert!(out.from_char(glyph.offset).starts_with(MD_OUT_OBJECT_CHAR));
}

/// The OrgLineInfo items of a line map (unreferenced when dropped)
struct Lines(*mut glib::ffi::GPtrArray);

impl Drop for Lines {
    fn drop(&mut self) {
        // SAFETY: the array org_render_parse() handed over
        unsafe { glib::ffi::g_ptr_array_unref(self.0) };
    }
}

impl Lines {
    fn len(&self) -> usize {
        // SAFETY: a live array
        unsafe { (*self.0).len as usize }
    }
    fn get(&self, i: usize) -> &OrgLineInfo {
        assert!(i < self.len());
        // SAFETY: an item of a live array of OrgLineInfo
        unsafe { &*(*(*self.0).pdata.add(i) as *const OrgLineInfo) }
    }
}

fn parse_org(org: &str, folded: *mut glib::ffi::GHashTable, global: c_int) -> (Out, Lines) {
    let text = cstr(org);
    let mut lines: *mut glib::ffi::GPtrArray = std::ptr::null_mut();
    // SAFETY: a C string, NULL or a table, an out pointer
    let out = unsafe {
        org_render_parse(text.as_ptr(), std::ptr::null(), 0, std::ptr::null(), 0, folded.cast(), global, (&mut lines as *mut *mut glib::ffi::GPtrArray).cast())
    };
    (Out(out), Lines(lines))
}

fn org_lines() {
    let org = "#+TITLE: Doc\n* TODO [#A] Tâche :work:\nTexte é *gras* fin.\n- [X] fait\n** Sous-titre\ncorps\n";
    let (out, lines) = parse_org(org, std::ptr::null_mut(), 0);
    assert!(out.has_span("org_title", "Doc\n"));
    assert!(out.has_span("org_todo", " TODO "));
    assert!(out.has_span("org_prio_a", "[#A] "));
    assert!(out.has_span("org_tag", ":work:"));
    assert!(out.has_span("org_bold", "gras"));
    assert!(out.has_span("org_checkbox_checked", "☑ "));
    // Multi-byte characters are kept whole
    assert!(out.text().contains("  Texte é gras fin.\n"));
    // (out.text() checks the text is valid UTF-8)

    // Preview lines of the heading, text, item, subheading, body and end
    let shown: Vec<&str> = out.text().split('\n').collect();
    let expected_files = [1, 2, 3, 4, 5, 6]; // 6: the empty last line
    assert_eq!(lines.len(), expected_files.len());
    for (i, f) in expected_files.iter().enumerate() {
        let info = lines.get(i);
        assert_eq!(info.file_line, *f);
        assert!(info.buffer_line < shown.len() as c_int);
    }
    // Each file line starts where it is shown (the editor's line in the
    // preview)
    // SAFETY: the sources of a live MdOut
    let body = unsafe { md_source_offset(out.sources(), 5) };
    assert!(out.from_char(body).starts_with("  corps"));
    // SAFETY: as above
    assert_eq!(unsafe { md_source_line(out.sources(), body + 3) }, 5);
    let heading = lines.get(0);
    assert_eq!(heading.heading_level, 1);
    // SAFETY: the info's string
    assert_eq!(unsafe { borrowed(heading.todo_state) }, Some("TODO"));
    assert!(shown[heading.buffer_line as usize].starts_with("▼  TODO  [#A] Tâche  :work:"));
    let item = lines.get(2);
    assert!(item.is_checkbox != 0 && item.checkbox_done != 0);
    assert!(shown[item.buffer_line as usize].starts_with("  ☑ fait"));
}

fn org_fold() {
    let org = "* Un\ncorps\n** Deux\n* Trois\n";
    // SAFETY: a table of direct keys, unreferenced at the end
    let folded = unsafe { glib::ffi::g_hash_table_new(Some(glib::ffi::g_direct_hash), Some(glib::ffi::g_direct_equal)) };
    // SAFETY: GINT_TO_POINTER(0) as a key
    unsafe { glib::ffi::g_hash_table_add(folded, std::ptr::null_mut()) };
    {
        let (out, lines) = parse_org(org, folded, ORG_GLOBAL_SHOW_ALL);
        assert_eq!(out.text(), "▶ Un ...\n▼ Trois\n  \n"); // last: the empty end line
        assert!(out.has_span("org_fold_cookie", " ..."));
        assert_eq!(lines.len(), 3);
        assert_eq!(lines.get(1).buffer_line, 1);
        assert_eq!(lines.get(1).file_line, 3);
    }
    // SAFETY: the table made above
    unsafe { glib::ffi::g_hash_table_unref(folded) };
}
