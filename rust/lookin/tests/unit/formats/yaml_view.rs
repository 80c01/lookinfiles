//! yaml_view: YAML preview.

use crate::support::preview_doc::{Doc, Fold};
use crate::support::{borrowed, cstr, Suite};
use glib::ffi::{g_error_free, GError};
use lookin::formats::yaml_view::{yaml_view_append, yaml_view_build, yaml_view_build_tree, YamlViewInfo};
use lookin::preview::preview_doc::{preview_doc_path_at, PreviewFold, STYLE_COMMENT, STYLE_KEY, STYLE_OUTLINE1};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "yaml_view",
    display: false,
    cases: &[
        ("text_and_styles", text_and_styles),
        ("paths_and_folds", paths_and_folds),
        ("documents_and_sequences", documents_and_sequences),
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
const PREVIEW_STYLE_OUTLINE3: c_int = STYLE_OUTLINE1 + 2;

fn new_info() -> YamlViewInfo {
    YamlViewInfo { n_documents: 0, root: 0, n_root: 0, level: 0, cut: 0 }
}

fn err_ptr(error: Option<&mut *mut GError>) -> *mut *mut c_void {
    error.map_or(null_mut(), |e| (e as *mut *mut GError).cast())
}

/// The message of an error, freed
fn take_error(error: *mut GError) -> Option<String> {
    if error.is_null() {
        return None;
    }
    // SAFETY: an error handed over, read then freed
    unsafe {
        let m = borrowed((*error).message).unwrap_or("").to_string();
        g_error_free(error);
        Some(m)
    }
}

fn append(doc: &Doc, yaml: &[u8], cut: bool, fold: *const PreviewFold, info: Option<&mut YamlViewInfo>, error: Option<&mut *mut GError>) -> bool {
    let info = info.map_or(null_mut(), |i| i as *mut YamlViewInfo);
    // SAFETY: a live document; len bytes; fold NULL or live
    unsafe { yaml_view_append(doc.ptr(), yaml.as_ptr().cast(), yaml.len(), cut.into(), fold, info, err_ptr(error)) != 0 }
}

fn view(yaml: &str, cut: bool, fold: *const PreviewFold, info: Option<&mut YamlViewInfo>) -> Doc {
    let doc = Doc::new();
    let mut error = null_mut();
    let ok = append(&doc, yaml.as_bytes(), cut, fold, info, Some(&mut error));
    assert_eq!(take_error(error), None);
    assert!(ok);
    doc
}

fn fold_ids(doc: &Doc) -> String {
    doc.folds().iter().map(|p| crate::support::preview_doc::fold_id(p).unwrap_or("")).collect::<Vec<_>>().join(" ")
}

const CI: &str = "# CI\n\
name: build & test\n\
on:\n\
\x20 push:\n\
\x20   branches: [main, \"release/*\"]\n\
defaults: &defaults\n\
\x20 timeout: 10.5\n\
\x20 retry: ~\n\
jobs:\n\
\x20 build:\n\
\x20   <<: *defaults\n\
\x20   steps:\n\
\x20   - uses: actions/checkout@v4\n\
\x20   - name: Build\n\
\x20     run: |\n\
\x20       make\n\
\n\
\x20       make check # not a comment\n\
\x20   - name: 'It''s done'\n\
\x20     if: false\n\
\x20 docs:\n\
\x20   summary: >-\n\
\x20     Builds the guide\n\
\x20   needs:\n\
\x20     - build\n";

fn text_and_styles() {
    let mut info = new_info();
    let doc = view(CI, false, null(), Some(&mut info));
    assert_eq!(doc.text(), CI); // as written
    assert_eq!(info.n_documents, 1);
    assert_eq!(info.root, b'm' as c_char);
    assert_eq!(info.n_root, 4);
    assert_eq!(
        doc.styled(STYLE_KEY),
        "name|on|push|branches|defaults|timeout|retry|jobs|build|<<|steps|uses|name|run|name|if|docs|summary|needs"
    );
    assert_eq!(
        doc.styled(PREVIEW_STYLE_STRING),
        "build & test|main|\"release/*\"|actions/checkout@v4|Build|make|make check # not a comment|'It''s done'|Builds the guide|build"
    );
    assert_eq!(doc.styled(PREVIEW_STYLE_KEYWORD), "&defaults|~|*defaults|||false|>-");
    assert_eq!(doc.styled(PREVIEW_STYLE_NUMBER), "10.5");
    assert_eq!(doc.styled(STYLE_COMMENT), "# CI");
    // The root keys and the keys holding a block below them go to the tagbar
    assert_eq!(doc.styled(STYLE_OUTLINE1), "name|on|defaults|jobs");
    assert_eq!(doc.styled(PREVIEW_STYLE_OUTLINE2), "push|build|docs");
    assert_eq!(doc.styled(PREVIEW_STYLE_OUTLINE3), "steps|needs");
}

fn paths_and_folds() {
    let doc = view(CI, false, null(), None);
    assert_eq!(doc.path_of("# CI"), None);
    assert_eq!(doc.path_of("branches"), Some("on.push.branches"));
    assert_eq!(doc.path_of("<<"), Some("jobs.build.<<"));
    assert_eq!(doc.path_of("- uses"), Some("jobs.build.steps[0].uses"));
    assert_eq!(doc.path_of("make check"), Some("jobs.build.steps[1].run"));
    assert_eq!(doc.path_of("'It''s"), Some("jobs.build.steps[2].name"));
    assert_eq!(doc.path_of("Builds the guide"), Some("jobs.docs.summary"));
    assert_eq!(doc.path_of("- build"), Some("jobs.docs.needs[0]"));
    assert_eq!(
        fold_ids(&doc),
        "on.push on defaults jobs.build.steps[1] jobs.build.steps[2] jobs.build.steps jobs.build jobs.docs.needs jobs.docs jobs"
    );

    let fold = Fold::new(2);
    fold.toggle("on");
    let folded = view(CI, false, fold.ptr(), None);
    assert_eq!(
        folded.text(),
        "# CI\n\
         name: build & test\n\
         on:  1 key\n\
         defaults: &defaults\n\
         \x20 timeout: 10.5\n\
         \x20 retry: ~\n\
         jobs:\n\
         \x20 build:  2 keys\n\
         \x20 docs:  2 keys\n"
    );
}

fn documents_and_sequences() {
    // Kubernetes style: several documents, compact mappings in sequences
    let k8s = "%YAML 1.2\n\
               ---\n\
               kind: Service\n\
               spec:\n\
               \x20 ports:\n\
               \x20 - port: 80\n\
               \x20   targetPort: 8080\n\
               ---\n\
               kind: Deployment\n\
               spec:\n\
               \x20 containers:\n\
               \x20   - name: web\n\
               \x20     args: [\"--port\",\n\
               \x20            \"8080\"]\n\
               ...\n";
    let mut info = new_info();
    let doc = view(k8s, false, null(), Some(&mut info));
    assert_eq!(info.n_documents, 2);
    assert_eq!(doc.path_of("kind: Service"), Some("[0].kind"));
    assert_eq!(doc.path_of("targetPort"), Some("[0].spec.ports[0].targetPort"));
    assert_eq!(doc.path_of("- name: web"), Some("[1].spec.containers[0].name"));
    assert_eq!(doc.path_of("\"8080\"]"), Some("[1].spec.containers[0].args"));
    assert_eq!(
        fold_ids(&doc),
        "[0].spec.ports[0] [0].spec.ports [0].spec [1].spec.containers[0].args [1].spec.containers[0] [1].spec.containers [1].spec"
    );
    assert_eq!(doc.styled(PREVIEW_STYLE_KEYWORD), "%YAML 1.2|---|---|...");

    // Ansible style: a root sequence; - - nested; a value on the next line
    let play = view("- hosts: all\n  tasks:\n  - name:\n      install it\n  - - a\n    - b\n", false, null(), Some(&mut info));
    assert_eq!(info.root, b's' as c_char);
    assert_eq!(info.n_root, 1);
    assert_eq!(play.path_of("install"), Some("[0].tasks[0].name"));
    assert_eq!(play.path_of("- - a"), Some("[0].tasks[1][0]"));
    assert_eq!(play.path_of("- b"), Some("[0].tasks[1][1]"));
}

fn errors() {
    const BAD: &[&str] = &[
        "", "\n  \n", "a:\n\tb: 1\n", "a: 1\n  b: 2\n", "a:\n  b: 1\n c: 2\n", "a: 1\nplain line\n",
        "? complex\n: key\n", "a: \"open\n", "a: [1, 2\n", "a: 'x' trailing\n", "- a\nb: 1\n",
    ];
    for bad in BAD {
        let doc = Doc::new();
        let mut error = null_mut();
        assert!(!append(&doc, bad.as_bytes(), false, null(), None, Some(&mut error)), "{bad:?}");
        assert!(take_error(error).is_some());
        assert_eq!(doc.text().len(), 0);
    }
    let doc = Doc::new();
    let mut error = null_mut();
    assert!(!append(&doc, &b"a:\n  b: 1\n    c: 2\n"[..19], false, null(), None, Some(&mut error)));
    assert_eq!(take_error(error).as_deref(), Some("line 3, column 5: bad indentation"));
    // Comments only, a scalar document, CRLF line ends, a byte order mark
    let _comments = view("# nothing yet\n", false, null(), None);
    let mut info = new_info();
    let _scalar = view("just some\ntext\n", false, null(), Some(&mut info));
    assert_eq!(info.root, 0);
    let crlf = view("a:\r\n  b: 1\r\n", false, null(), None);
    assert_eq!(crlf.text(), "a:\n  b: 1\n");
    let bom = view("\u{FEFF}a: 1\n", false, null(), None);
    assert_eq!(bom.path_of("a: 1"), Some("a"));
}

fn cut() {
    let mut info = new_info();
    let line = view("a:\n  b: 1\n  c: lo", true, null(), Some(&mut info));
    assert_eq!(line.text(), "a:\n  b: 1\n…\n");
    assert!(info.cut == 0);
    let flow = view("a:\n  list: [1,\n    2,\n    3", true, null(), Some(&mut info));
    assert_eq!(flow.text(), "a:\n  list: [1,\n    2,\n…\n");
    assert!(info.cut != 0);
    assert!(flow.fold_find("a").is_some());
}

fn auto_level() {
    // 2,000 items of 6 lines: 12,000 lines open; their maps folded: 4,000
    let mut big = String::from("items:\n");
    for i in 0..2000 {
        big.push_str(&format!("- id: {i}\n  meta:\n    a: 1\n    b: 2\n    c: 3\n  done: true\n"));
    }
    let mut info = new_info();
    let doc = view(&big, false, null(), Some(&mut info));
    assert_eq!(info.level, 3);
    assert!(doc.text().starts_with("Long document"));
    assert!(doc.fold_find("items[7].meta").unwrap().folded != 0);
    assert!(doc.fold_find("items[7]").unwrap().folded == 0);
}

type BuildFn = unsafe extern "C" fn(
    *mut lookin::preview::preview_doc::PreviewDoc,
    *const c_char,
    usize,
    lookin::glib::Gboolean,
    *const PreviewFold,
    *const c_char,
    *mut *mut c_void,
) -> lookin::glib::Gboolean;

fn build_with(f: BuildFn, doc: &Doc, text: &[u8], cut: bool, note: Option<&str>, error: Option<&mut *mut GError>) -> bool {
    let n = note.map(cstr);
    // SAFETY: a live document; len bytes; NULL or a C string
    unsafe { f(doc.ptr(), text.as_ptr().cast(), text.len(), cut.into(), null(), n.as_ref().map_or(null(), |n| n.as_ptr()), err_ptr(error)) != 0 }
}

fn build() {
    let doc = Doc::new();
    assert!(build_with(yaml_view_build, &doc, &b"a: 1\nb: 2\n"[..10], false, Some("Note."), None));
    assert_eq!(doc.text(), "YAML · 2 keys\nNote.\n\na: 1\nb: 2\n");
    assert!(doc.get().monospace != 0);
    let docs = Doc::new();
    assert!(build_with(yaml_view_build, &docs, &b"a: 1\n---\nb: 2\n"[..14], false, None, None));
    assert!(docs.text().starts_with("YAML · 2 documents\n"));
    let items = Doc::new();
    assert!(build_with(yaml_view_build, &items, &b"- 1\n"[..4], false, None, None));
    assert!(items.text().starts_with("YAML · 1 item\n"));
}

fn tree() {
    let text = "# c\nname: x # note\nlist:\n  - 1\n  - k: v\n    l: |\n      a\n      b\nempty:\n";
    let doc = Doc::new();
    assert!(build_with(yaml_view_build_tree, &doc, text.as_bytes(), false, None, None));
    assert_eq!(
        doc.text(),
        "YAML · 3 keys\n\n\
         \x20 name   x\n\
         ▾ list   2 items\n\
         \x20   0    1\n\
         \x20 ▾ 1    2 keys\n\
         \x20     k  v\n\
         \x20     l  a↵b\n\
         \x20 empty  \n"
    );
    assert!(doc.fold_find("list[1]").is_some());
    let n = doc.text().chars().count() as c_int;
    // SAFETY: a live document; the path it keeps
    assert_eq!(unsafe { borrowed(preview_doc_path_at(doc.ptr(), n - 3)) }, Some("empty"));

    // Several documents, the first a scalar
    let many = Doc::new();
    assert!(build_with(yaml_view_build_tree, &many, b"--- hi\n---\n- a\n", false, None, None));
    assert_eq!(many.text(), "YAML · 2 documents\n\n  0    hi\n▾ 1    1 item\n    0  a\n");
    assert!(many.fold_find("[1]").is_some());

    // Cut: the last line is left out, "…" after the rest
    let part = Doc::new();
    assert!(build_with(yaml_view_build_tree, &part, b"a:\n  b: 1\n  c: 2", true, None, None));
    assert!(part.text().ends_with("▾ a    1 key\n    b  1\n…\n"));

    let mut error = null_mut();
    let bad = Doc::new();
    assert!(!build_with(yaml_view_build_tree, &bad, &b"a:\n\tb: 1\n"[..9], false, None, Some(&mut error)));
    assert!(take_error(error).is_some());
}
