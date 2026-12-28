//! yaml_view: YAML preview.

use crate::support::preview_doc::{Doc, Fold};
use crate::support::Suite;
use lookin::core::parse_error::ParseError;
use lookin::formats::yaml_view::{yaml_view_append, yaml_view_build, yaml_view_build_tree, YamlViewInfo};
use lookin::preview::preview_doc::PreviewStyle;
use lookin::preview::preview_doc::{DocWriter, PreviewFold};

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

// PreviewStyle of preview/preview_doc.rs

fn new_info() -> YamlViewInfo {
    YamlViewInfo::default()
}

fn append(
    doc: &mut Doc,
    yaml: &[u8],
    cut: bool,
    fold: Option<&PreviewFold>,
    info: Option<&mut YamlViewInfo>,
    error: Option<&mut Option<String>>,
) -> bool {
    match yaml_view_append(&mut doc.writer(), yaml, cut, fold) {
        Ok(i) => {
            if let Some(info) = info {
                *info = i;
            }
            true
        }
        Err(m) => {
            if let Some(e) = error {
                *e = Some(m.message().to_string());
            }
            false
        }
    }
}

fn view(yaml: &str, cut: bool, fold: Option<&PreviewFold>, info: Option<&mut YamlViewInfo>) -> Doc {
    let mut doc = Doc::new();
    let mut error = None;
    let ok = append(&mut doc, yaml.as_bytes(), cut, fold, info, Some(&mut error));
    assert_eq!(error, None);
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
    let doc = view(CI, false, None, Some(&mut info));
    assert_eq!(doc.text(), CI); // as written
    assert_eq!(info.n_documents, 1);
    assert_eq!(info.root, b'm');
    assert_eq!(info.n_root, 4);
    assert_eq!(
        doc.styled(PreviewStyle::Key),
        "name|on|push|branches|defaults|timeout|retry|jobs|build|<<|steps|uses|name|run|name|if|docs|summary|needs"
    );
    assert_eq!(
        doc.styled(PreviewStyle::String),
        "build & test|main|\"release/*\"|actions/checkout@v4|Build|make|make check # not a comment|'It''s done'|Builds the guide|build"
    );
    assert_eq!(doc.styled(PreviewStyle::Keyword), "&defaults|~|*defaults|||false|>-");
    assert_eq!(doc.styled(PreviewStyle::Number), "10.5");
    assert_eq!(doc.styled(PreviewStyle::Comment), "# CI");
    // The root keys and the keys holding a block below them go to the tagbar
    assert_eq!(doc.styled(PreviewStyle::Outline1), "name|on|defaults|jobs");
    assert_eq!(doc.styled(PreviewStyle::Outline2), "push|build|docs");
    assert_eq!(doc.styled(PreviewStyle::Outline3), "steps|needs");
}

fn paths_and_folds() {
    let doc = view(CI, false, None, None);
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

    let mut fold = Fold::new(2);
    fold.toggle("on");
    let folded = view(CI, false, Some(fold.get()), None);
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
    let doc = view(k8s, false, None, Some(&mut info));
    assert_eq!(info.n_documents, 2);
    assert_eq!(doc.path_of("kind: Service"), Some("[0].kind"));
    assert_eq!(doc.path_of("targetPort"), Some("[0].spec.ports[0].targetPort"));
    assert_eq!(doc.path_of("- name: web"), Some("[1].spec.containers[0].name"));
    assert_eq!(doc.path_of("\"8080\"]"), Some("[1].spec.containers[0].args"));
    assert_eq!(
        fold_ids(&doc),
        "[0].spec.ports[0] [0].spec.ports [0].spec [1].spec.containers[0].args [1].spec.containers[0] [1].spec.containers [1].spec"
    );
    assert_eq!(doc.styled(PreviewStyle::Keyword), "%YAML 1.2|---|---|...");

    // Ansible style: a root sequence; - - nested; a value on the next line
    let play =
        view("- hosts: all\n  tasks:\n  - name:\n      install it\n  - - a\n    - b\n", false, None, Some(&mut info));
    assert_eq!(info.root, b's');
    assert_eq!(info.n_root, 1);
    assert_eq!(play.path_of("install"), Some("[0].tasks[0].name"));
    assert_eq!(play.path_of("- - a"), Some("[0].tasks[1][0]"));
    assert_eq!(play.path_of("- b"), Some("[0].tasks[1][1]"));
}

fn errors() {
    const BAD: &[&str] = &[
        "",
        "\n  \n",
        "a:\n\tb: 1\n",
        "a: 1\n  b: 2\n",
        "a:\n  b: 1\n c: 2\n",
        "a: 1\nplain line\n",
        "? complex\n: key\n",
        "a: \"open\n",
        "a: [1, 2\n",
        "a: 'x' trailing\n",
        "- a\nb: 1\n",
    ];
    for bad in BAD {
        let mut doc = Doc::new();
        let mut error = None;
        assert!(!append(&mut doc, bad.as_bytes(), false, None, None, Some(&mut error)), "{bad:?}");
        assert!(error.is_some());
        assert_eq!(doc.text().len(), 0);
    }
    let mut doc = Doc::new();
    let mut error = None;
    assert!(!append(&mut doc, &b"a:\n  b: 1\n    c: 2\n"[..19], false, None, None, Some(&mut error)));
    assert_eq!(error.as_deref(), Some("line 3, column 5: bad indentation"));
    // Comments only, a scalar document, CRLF line ends, a byte order mark
    let _comments = view("# nothing yet\n", false, None, None);
    let mut info = new_info();
    let _scalar = view("just some\ntext\n", false, None, Some(&mut info));
    assert_eq!(info.root, 0);
    let crlf = view("a:\r\n  b: 1\r\n", false, None, None);
    assert_eq!(crlf.text(), "a:\n  b: 1\n");
    let bom = view("\u{FEFF}a: 1\n", false, None, None);
    assert_eq!(bom.path_of("a: 1"), Some("a"));
}

fn cut() {
    let mut info = new_info();
    let line = view("a:\n  b: 1\n  c: lo", true, None, Some(&mut info));
    assert_eq!(line.text(), "a:\n  b: 1\n…\n");
    assert!(!info.cut);
    let flow = view("a:\n  list: [1,\n    2,\n    3", true, None, Some(&mut info));
    assert_eq!(flow.text(), "a:\n  list: [1,\n    2,\n…\n");
    assert!(info.cut);
    assert!(flow.fold_find("a").is_some());
}

fn auto_level() {
    // 2,000 items of 6 lines: 12,000 lines open; their maps folded: 4,000
    let mut big = String::from("items:\n");
    for i in 0..2000 {
        big.push_str(&format!("- id: {i}\n  meta:\n    a: 1\n    b: 2\n    c: 3\n  done: true\n"));
    }
    let mut info = new_info();
    let doc = view(&big, false, None, Some(&mut info));
    assert_eq!(info.level, 3);
    assert!(doc.text().starts_with("Long document"));
    assert!(doc.fold_find("items[7].meta").unwrap().folded);
    assert!(!doc.fold_find("items[7]").unwrap().folded);
}

type BuildFn = fn(&mut DocWriter, &[u8], bool, Option<&PreviewFold>, Option<&[u8]>) -> Result<(), ParseError>;

fn build_with(
    f: BuildFn,
    doc: &mut Doc,
    text: &[u8],
    cut: bool,
    note: Option<&str>,
    error: Option<&mut Option<String>>,
) -> bool {
    match f(&mut doc.writer(), text, cut, None, note.map(str::as_bytes)) {
        Ok(()) => true,
        Err(m) => {
            if let Some(e) = error {
                *e = Some(m.message().to_string());
            }
            false
        }
    }
}

fn build() {
    let mut doc = Doc::new();
    assert!(build_with(yaml_view_build, &mut doc, &b"a: 1\nb: 2\n"[..10], false, Some("Note."), None));
    assert_eq!(doc.text(), "YAML · 2 keys\nNote.\n\na: 1\nb: 2\n");
    assert!(doc.get().monospace);
    let mut docs = Doc::new();
    assert!(build_with(yaml_view_build, &mut docs, &b"a: 1\n---\nb: 2\n"[..14], false, None, None));
    assert!(docs.text().starts_with("YAML · 2 documents\n"));
    let mut items = Doc::new();
    assert!(build_with(yaml_view_build, &mut items, &b"- 1\n"[..4], false, None, None));
    assert!(items.text().starts_with("YAML · 1 item\n"));
}

fn tree() {
    let text = "# c\nname: x # note\nlist:\n  - 1\n  - k: v\n    l: |\n      a\n      b\nempty:\n";
    let mut doc = Doc::new();
    assert!(build_with(yaml_view_build_tree, &mut doc, text.as_bytes(), false, None, None));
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
    let n = doc.text().chars().count() as i32;
    assert_eq!(doc.path_at(n - 3), Some("empty"));

    // Several documents, the first a scalar
    let mut many = Doc::new();
    assert!(build_with(yaml_view_build_tree, &mut many, b"--- hi\n---\n- a\n", false, None, None));
    assert_eq!(many.text(), "YAML · 2 documents\n\n  0    hi\n▾ 1    1 item\n    0  a\n");
    assert!(many.fold_find("[1]").is_some());

    // Cut: the last line is left out, "…" after the rest
    let mut part = Doc::new();
    assert!(build_with(yaml_view_build_tree, &mut part, b"a:\n  b: 1\n  c: 2", true, None, None));
    assert!(part.text().ends_with("▾ a    1 key\n    b  1\n…\n"));

    // A tag or an anchor alone at the end of the text: an empty value
    for text in ["!t", "&a", "--- !t", "a: !t", "- !t", "a:\n  !t"] {
        for build in [yaml_view_build, yaml_view_build_tree] {
            assert!(build_with(build, &mut Doc::new(), text.as_bytes(), false, None, None), "{text}");
        }
    }

    let mut error = None;
    let mut bad = Doc::new();
    assert!(!build_with(yaml_view_build_tree, &mut bad, &b"a:\n\tb: 1\n"[..9], false, None, Some(&mut error)));
    assert!(error.is_some());
}
