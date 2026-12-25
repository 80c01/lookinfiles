//! toml_view: TOML preview.

use crate::support::preview_doc::{fold_id, Doc, Fold};
use crate::support::Suite;
use lookin::formats::toml_view::{toml_view_append, toml_view_build, toml_view_build_tree, TomlViewInfo};
use lookin::preview::preview_doc::{DocWriter, PreviewFold, STYLE_COMMENT, STYLE_KEY, STYLE_OUTLINE1};
use std::ffi::c_int;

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

// PreviewStyle of preview/preview_doc.rs
const PREVIEW_STYLE_STRING: c_int = 12;
const PREVIEW_STYLE_NUMBER: c_int = 13;
const PREVIEW_STYLE_KEYWORD: c_int = 14;
const PREVIEW_STYLE_OUTLINE2: c_int = STYLE_OUTLINE1 + 1;

/// toml_view_append() of text bytes: (ok, error message)
fn append(
    doc: &mut Doc,
    text: &[u8],
    cut: bool,
    fold: Option<&PreviewFold>,
    info: Option<&mut TomlViewInfo>,
) -> (bool, Option<String>) {
    match toml_view_append(&mut doc.writer(), text, cut, fold) {
        Ok(i) => {
            if let Some(info) = info {
                *info = i;
            }
            (true, None)
        }
        Err(m) => (false, Some(String::from_utf8(m).unwrap())),
    }
}

fn view(toml: &str, cut: bool, fold: Option<&PreviewFold>, info: Option<&mut TomlViewInfo>) -> Doc {
    let mut doc = Doc::new();
    let (ok, error) = append(&mut doc, toml.as_bytes(), cut, fold, info);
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
    let doc = view(SAMPLE, false, None, Some(&mut info));
    assert_eq!(doc.text(), SAMPLE); // as written
    assert_eq!(info.n_tables, 5);
    assert_eq!(info.n_keys, 7);
    assert!(!info.cut);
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
    let doc = view(SAMPLE, false, None, None);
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
    let mut fold = Fold::new(1);
    fold.toggle("servers");
    fold.toggle("servers.alpha"); // the array stays folded by the level
    let folded = view(SAMPLE, false, Some(fold.get()), None);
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
    assert!(folded.fold_find("plugins[1]").unwrap().folded);
    assert!(!folded.fold_find("servers").unwrap().folded);
    assert!(folded.fold_find("plugins[1].options").is_none());
}

fn errors() {
    const BAD: &[&str] = &[
        "",
        "\n\n",
        "key: value\n",
        "key = some words\n",
        "[section\n",
        "a = \"open\n",
        "a = [1, 2\n",
        "a =\n",
        "a = 1 2\n",
        "[[a]\n",
        "= 1\n",
        "a = {b = 1\n",
        "a = yes\n",
        "plain text\n",
    ];
    for bad in BAD {
        let mut doc = Doc::new();
        let (ok, error) = append(&mut doc, bad.as_bytes(), false, None, None);
        assert!(!ok, "{bad:?}");
        assert!(error.is_some());
        assert_eq!(doc.text().len(), 0);
    }
    let mut doc = Doc::new();
    let (ok, error) = append(&mut doc, &b"a = 1\nb = 2 3\n"[..14], false, None, None);
    assert!(!ok);
    assert_eq!(error.as_deref(), Some("line 2, column 7: expected the end of the line"));
    // Comments only, CRLF line ends, no final line break
    let _comments = view("# nothing yet\n", false, None, None);
    let crlf = view("[a]\r\nb = 1\r\n", false, None, None);
    assert_eq!(crlf.text(), "[a]\nb = 1\n");
    let last = view("a = 1", false, None, None);
    assert_eq!(last.text(), "a = 1\n");
}

fn cut() {
    let mut info = TomlViewInfo::default();
    // The incomplete last line is left out
    let line = view("[a]\nb = 1\nc = \"lo", true, None, Some(&mut info));
    assert_eq!(line.text(), "[a]\nb = 1\n…\n");
    assert!(!info.cut);
    // An array and a string still open at the cut
    let array = view("[a]\nlist = [\n  1,\n  2,\n  3", true, None, Some(&mut info));
    assert_eq!(array.text(), "[a]\nlist = [\n  1,\n  2,\n…\n");
    assert!(info.cut);
    assert!(array.fold_find("a.list").is_some());
    let text = view("s = \"\"\"\none\ntw", true, None, Some(&mut info));
    assert_eq!(text.text(), "s = \"\"\"\none\n…\n");
    assert!(info.cut);
}

fn auto_level() {
    // 2,000 tables of 6 lines: 12,000 lines open; the subtables folded: 6,000
    let mut big = String::new();
    for i in 0..2000 {
        big.push_str(&format!("[t{i}]\na = 1\n[t{i}.sub]\nb = 2\nc = 3\nd = 4\n"));
    }
    let mut info = TomlViewInfo::default();
    let doc = view(&big, false, None, Some(&mut info));
    assert_eq!(info.level, 2);
    assert!(doc.text().starts_with("Long document"));
    assert!(doc.fold_find("t7.sub").unwrap().folded);
    assert!(!doc.fold_find("t7").unwrap().folded);
}

type BuildFn = fn(&mut DocWriter, &[u8], bool, Option<&PreviewFold>, Option<&[u8]>) -> Result<(), Vec<u8>>;

/// toml_view_build() / toml_view_build_tree(): (ok, error set)
fn build_with(f: BuildFn, doc: &mut Doc, text: &[u8], cut: bool, note: Option<&str>) -> (bool, bool) {
    match f(&mut doc.writer(), text, cut, None, note.map(str::as_bytes)) {
        Ok(()) => (true, false),
        Err(m) => (false, !m.is_empty()),
    }
}

fn build() {
    let mut doc = Doc::new();
    assert!(build_with(toml_view_build, &mut doc, &b"[a]\n[b]\nc = 1\n"[..14], false, None).0);
    assert_eq!(doc.text(), "TOML · 2 tables\n\n[a]\n[b]\nc = 1\n");
    assert!(doc.get().monospace);
    assert!(doc.fold_find("b").is_some());
    assert!(doc.fold_find("a").is_none()); // on one line: nothing to fold
    let mut keys = Doc::new();
    assert!(build_with(toml_view_build, &mut keys, &b"a = 1\n"[..6], false, Some("Note.")).0);
    assert_eq!(keys.text(), "TOML · 1 key\nNote.\n\na = 1\n");
}

fn tree() {
    let text = "# c\na.b = 1 # n\n[x.y]\nz = [1, {k = true}]\n[x]\nw = 'q'\n[[t]]\nn = 1\n[[t]]\n";
    let mut doc = Doc::new();
    assert!(build_with(toml_view_build_tree, &mut doc, text.as_bytes(), false, None).0);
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
    let mut part = Doc::new();
    assert!(build_with(toml_view_build_tree, &mut part, b"[a]\nb = 1\nc = 2", true, None).0);
    assert!(part.text().ends_with("▾ a    1 key\n    b  1\n…\n"));

    let mut bad = Doc::new();
    let (ok, had_error) = build_with(toml_view_build_tree, &mut bad, &b"[a\n"[..3], false, None);
    assert!(!ok);
    assert!(had_error);
}
