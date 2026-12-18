//! toml_view: TOML preview.

use crate::support::preview_doc::{fold_id, Doc, Fold};
use crate::support::{borrowed, cstr, Suite};
use glib::ffi::{g_error_free, GError};
use lookin::formats::toml_view::{toml_view_append, toml_view_build, toml_view_build_tree};
use lookin::preview::preview_doc::{PreviewFold, STYLE_COMMENT, STYLE_KEY, STYLE_OUTLINE1};
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "toml_view",
    display: false,
    cases: &[
        ("text_and_styles", text_and_styles),
        ("paths_and_folds", paths_and_folds),
        ("errors", errors),
        ("cut", cut),
        ("auto_level", auto_level),
        ("build", build),
        ("tree", tree),
    ],
    ..Suite::BASE
};

// PreviewStyle of src/preview/preview_doc.h
const PREVIEW_STYLE_STRING: c_int = 12;
const PREVIEW_STYLE_NUMBER: c_int = 13;
const PREVIEW_STYLE_KEYWORD: c_int = 14;
const PREVIEW_STYLE_OUTLINE2: c_int = STYLE_OUTLINE1 + 1;

/// TomlViewInfo of src/formats/toml_view.h
#[repr(C)]
#[derive(Default)]
struct TomlViewInfo {
    n_tables: c_uint,
    n_keys: c_uint,
    level: c_int,
    cut: c_int,
}

fn info_ptr(info: Option<&mut TomlViewInfo>) -> *mut lookin::formats::toml_view::TomlViewInfo {
    info.map_or(null_mut(), |i| (i as *mut TomlViewInfo).cast())
}

/// toml_view_append() of text bytes: (ok, error message)
fn append(doc: &Doc, text: &[u8], cut: bool, fold: *const PreviewFold, info: Option<&mut TomlViewInfo>) -> (bool, Option<String>) {
    let mut error: *mut GError = null_mut();
    // SAFETY: a live document; len bytes; fold NULL or live; info of the
    // header's layout; the error handed over, read then freed
    unsafe {
        let ok = toml_view_append(doc.ptr(), text.as_ptr().cast(), text.len(), cut.into(), fold, info_ptr(info), (&mut error as *mut *mut GError).cast())
            != 0;
        let msg = if error.is_null() {
            None
        } else {
            let m = borrowed((*error).message).map(str::to_string);
            g_error_free(error);
            Some(m.unwrap_or_default())
        };
        (ok, msg)
    }
}

fn view(toml: &str, cut: bool, fold: *const PreviewFold, info: Option<&mut TomlViewInfo>) -> Doc {
    let doc = Doc::new();
    let (ok, error) = append(&doc, toml.as_bytes(), cut, fold, info);
    assert_eq!(error, None);
    assert!(ok);
    doc
}

const SAMPLE: &str = "# top\n\
title = \"demo\" # name\n\
when = 1979-05-27 07:32:00Z\n\
\n\
[servers]\n\
on = true\n\
[servers.alpha]\n\
ports = [ 1,\n\
\x20 2 ]\n\
[[plugins]]\n\
name = 'é'\n\
[[plugins]]\n\
[plugins.options]\n\
\"odd key\".x = { a = 1, b = [2] }\n\
notes = \"\"\"\n\
two\n\
lines\"\"\"\n";

fn text_and_styles() {
    let mut info = TomlViewInfo::default();
    let doc = view(SAMPLE, false, null(), Some(&mut info));
    assert_eq!(doc.text(), SAMPLE); // as written
    assert_eq!(info.n_tables, 5);
    assert_eq!(info.n_keys, 7);
    assert!(info.cut == 0);
    assert_eq!(
        doc.styled(STYLE_KEY),
        "title|when|servers|on|servers.alpha|ports|plugins|name|plugins|plugins.options|\"odd key\".x|a|b|notes"
    );
    assert_eq!(doc.styled(PREVIEW_STYLE_STRING), "\"demo\"|'é'|\"\"\"|two|lines\"\"\"");
    assert_eq!(doc.styled(PREVIEW_STYLE_NUMBER), "1979-05-27 07:32:00Z|1|2|1|2");
    assert_eq!(doc.styled(STYLE_COMMENT), "# top|# name");
    assert_eq!(doc.styled(PREVIEW_STYLE_KEYWORD), "[|]|true|[|]|[[|]]|[[|]]|[|]");
    // Headers in the tagbar, by depth
    assert_eq!(doc.styled(STYLE_OUTLINE1), "servers|plugins|plugins");
    assert_eq!(doc.styled(PREVIEW_STYLE_OUTLINE2), "servers.alpha|plugins.options");
}

fn paths_and_folds() {
    let doc = view(SAMPLE, false, null(), None);
    assert_eq!(doc.path_of("# top"), None);
    assert_eq!(doc.path_of("title"), Some("title"));
    assert_eq!(doc.path_of("[servers]"), Some("servers"));
    assert_eq!(doc.path_of("on ="), Some("servers.on"));
    assert_eq!(doc.path_of("ports"), Some("servers.alpha.ports"));
    assert_eq!(doc.path_of("  2 ]"), Some("servers.alpha.ports[1]"));
    assert_eq!(doc.path_of("name = 'é'"), Some("plugins[0].name"));
    assert_eq!(doc.path_of("[plugins.options]"), Some("plugins[1].options"));
    assert_eq!(doc.path_of("\"odd key\""), Some("plugins[1].options.\"odd key\".x"));
    assert_eq!(doc.path_of("lines"), Some("plugins[1].options.notes"));
    let ids = ["servers.alpha.ports", "servers.alpha", "servers", "plugins[0]", "plugins[1].options", "plugins[1]"];
    assert_eq!(doc.folds().len(), ids.len());
    for (p, id) in doc.folds().iter().zip(ids) {
        assert_eq!(fold_id(p), Some(id));
    }

    // Folded: the header line and its count; an array keeps its first line
    let fold = Fold::new(1);
    fold.toggle("servers");
    fold.toggle("servers.alpha"); // the array stays folded by the level
    let folded = view(SAMPLE, false, fold.ptr(), None);
    assert_eq!(
        folded.text(),
        "# top\n\
         title = \"demo\" # name\n\
         when = 1979-05-27 07:32:00Z\n\
         \n\
         [servers]\n\
         on = true\n\
         [servers.alpha]\n\
         ports = [ 1,…  2 items\n\
         [[plugins]]  1 key\n\
         [[plugins]]  1 key\n"
    );
    assert!(folded.fold_find("plugins[1]").unwrap().folded != 0);
    assert!(folded.fold_find("servers").unwrap().folded == 0);
    assert!(folded.fold_find("plugins[1].options").is_none());
}

fn errors() {
    const BAD: &[&str] = &[
        "", "\n\n", "key: value\n", "key = some words\n", "[section\n", "a = \"open\n", "a = [1, 2\n",
        "a =\n", "a = 1 2\n", "[[a]\n", "= 1\n", "a = {b = 1\n", "a = yes\n", "plain text\n",
    ];
    for bad in BAD {
        let doc = Doc::new();
        let (ok, error) = append(&doc, bad.as_bytes(), false, null(), None);
        assert!(!ok, "{bad:?}");
        assert!(error.is_some());
        assert_eq!(doc.text().len(), 0);
    }
    let doc = Doc::new();
    let (ok, error) = append(&doc, &b"a = 1\nb = 2 3\n"[..14], false, null(), None);
    assert!(!ok);
    assert_eq!(error.as_deref(), Some("line 2, column 7: expected the end of the line"));
    // Comments only, CRLF line ends, no final line break
    let _comments = view("# nothing yet\n", false, null(), None);
    let crlf = view("[a]\r\nb = 1\r\n", false, null(), None);
    assert_eq!(crlf.text(), "[a]\nb = 1\n");
    let last = view("a = 1", false, null(), None);
    assert_eq!(last.text(), "a = 1\n");
}

fn cut() {
    let mut info = TomlViewInfo::default();
    // The incomplete last line is left out
    let line = view("[a]\nb = 1\nc = \"lo", true, null(), Some(&mut info));
    assert_eq!(line.text(), "[a]\nb = 1\n…\n");
    assert!(info.cut == 0);
    // An array and a string still open at the cut
    let array = view("[a]\nlist = [\n  1,\n  2,\n  3", true, null(), Some(&mut info));
    assert_eq!(array.text(), "[a]\nlist = [\n  1,\n  2,\n…\n");
    assert!(info.cut != 0);
    assert!(array.fold_find("a.list").is_some());
    let text = view("s = \"\"\"\none\ntw", true, null(), Some(&mut info));
    assert_eq!(text.text(), "s = \"\"\"\none\n…\n");
    assert!(info.cut != 0);
}

fn auto_level() {
    // 2,000 tables of 6 lines: 12,000 lines open; the subtables folded: 6,000
    let mut big = String::new();
    for i in 0..2000 {
        big.push_str(&format!("[t{i}]\na = 1\n[t{i}.sub]\nb = 2\nc = 3\nd = 4\n"));
    }
    let mut info = TomlViewInfo::default();
    let doc = view(&big, false, null(), Some(&mut info));
    assert_eq!(info.level, 2);
    assert!(doc.text().starts_with("Long document"));
    assert!(doc.fold_find("t7.sub").unwrap().folded != 0);
    assert!(doc.fold_find("t7").unwrap().folded == 0);
}

type BuildFn = unsafe extern "C" fn(
    *mut lookin::preview::preview_doc::PreviewDoc,
    *const c_char,
    usize,
    lookin::glib::Gboolean,
    *const PreviewFold,
    *const c_char,
    *mut *mut std::ffi::c_void,
) -> lookin::glib::Gboolean;

/// toml_view_build() / toml_view_build_tree(): (ok, error set)
fn build_with(f: BuildFn, doc: &Doc, text: &[u8], cut: bool, note: Option<&str>, want_error: bool) -> (bool, bool) {
    let n = note.map(cstr);
    let mut error: *mut GError = null_mut();
    // SAFETY: a live document; len bytes; NULL or a C string; the error
    // handed over and freed
    unsafe {
        let ok = f(
            doc.ptr(),
            text.as_ptr().cast(),
            text.len(),
            cut.into(),
            null(),
            n.as_ref().map_or(null(), |n| n.as_ptr()),
            if want_error { (&mut error as *mut *mut GError).cast() } else { null_mut() },
        ) != 0;
        let had = !error.is_null();
        if had {
            g_error_free(error);
        }
        (ok, had)
    }
}

fn build() {
    let doc = Doc::new();
    assert!(build_with(toml_view_build, &doc, &b"[a]\n[b]\nc = 1\n"[..14], false, None, false).0);
    assert_eq!(doc.text(), "TOML · 2 tables\n\n[a]\n[b]\nc = 1\n");
    assert!(doc.get().monospace != 0);
    assert!(doc.fold_find("b").is_some());
    assert!(doc.fold_find("a").is_none()); // on one line: nothing to fold
    let keys = Doc::new();
    assert!(build_with(toml_view_build, &keys, &b"a = 1\n"[..6], false, Some("Note."), false).0);
    assert_eq!(keys.text(), "TOML · 1 key\nNote.\n\na = 1\n");
}

fn tree() {
    let text = "# c\na.b = 1 # n\n[x.y]\nz = [1, {k = true}]\n[x]\nw = 'q'\n[[t]]\nn = 1\n[[t]]\n";
    let doc = Doc::new();
    assert!(build_with(toml_view_build_tree, &doc, text.as_bytes(), false, None, false).0);
    assert_eq!(
        doc.text(),
        "TOML · 4 tables\n\n\
         ▾ a          1 key\n\
         \x20   b        1\n\
         ▾ x          2 keys\n\
         \x20 ▾ y        1 key\n\
         \x20   ▾ z      2 items\n\
         \x20       0    1\n\
         \x20     ▾ 1    1 key\n\
         \x20         k  true\n\
         \x20   w        'q'\n\
         ▾ t          2 items\n\
         \x20 ▾ 0        1 key\n\
         \x20     n      1\n\
         \x20   1        {}\n"
    );
    assert!(doc.fold_find("x.y.z[1]").is_some());
    assert!(doc.fold_find("t[0]").is_some());

    // Cut: the last line is left out, "…" after the rest
    let part = Doc::new();
    assert!(build_with(toml_view_build_tree, &part, b"[a]\nb = 1\nc = 2", true, None, false).0);
    assert!(part.text().ends_with("▾ a    1 key\n    b  1\n…\n"));

    let bad = Doc::new();
    let (ok, had_error) = build_with(toml_view_build_tree, &bad, &b"[a\n"[..3], false, None, true);
    assert!(!ok);
    assert!(had_error);
}
