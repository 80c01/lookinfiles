//! latex_synctex: SyncTeX places of a source line.

use crate::support::{tmp_dir, Suite};
use lookin::latex::latex_synctex::{
    edit_arg, parse_edit as parse_edit_output, parse_view as parse_view_output, synctex_file,
};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "latex_synctex",
    display: false,
    cases: &[("parse_view", parse_view), ("parse_none", parse_none), ("edit", edit), ("file", file)],
    ..Suite::BASE
};

fn view(out: Option<&str>, page: &mut c_int, y: &mut f64) -> bool {
    match out.and_then(|o| parse_view_output(o.as_bytes())) {
        Some((p, v)) => {
            (*page, *y) = (p, v);
            true
        }
        None => false,
    }
}

fn parse_edit(out: Option<&str>, input: &mut Option<String>, line: &mut c_int) -> bool {
    match out.and_then(|o| parse_edit_output(o.as_bytes(), Some(b"/doc"))) {
        Some((i, l)) => {
            (*input, *line) = (Some(String::from_utf8(i).unwrap()), l);
            true
        }
        None => false,
    }
}

fn parse_view() {
    let out = "This is SyncTeX command line utility, version 1.5\n\
SyncTeX result begin\n\
Output:main.pdf\n\
Page:3\n\
x:195.232300\n\
y:156.585541\n\
h:133.768356\n\
v:158.522720\n\
W:343.711060\n\
H:8.855677\n\
before:\n\
offset:-1\n\
middle:\n\
after:\n\
Output:main.pdf\n\
Page:4\n\
x:1.0\n\
y:2.0\n\
SyncTeX result end\n";
    let (mut page, mut y) = (-1, 0.0);
    assert!(view(Some(out), &mut page, &mut y));
    assert_eq!(page, 2);
    assert!((y - 156.585541).abs() < 1e-6);
}

fn parse_none() {
    let (mut page, mut y) = (7, 1.0);
    assert!(!view(None, &mut page, &mut y));
    assert!(!view(Some("This is SyncTeX command line utility, version 1.5\n"), &mut page, &mut y));
    assert!(!view(Some("SyncTeX result begin\nSyncTeX result end\n"), &mut page, &mut y));
    assert!(!view(Some("SyncTeX result begin\nPage:2\nSyncTeX result end\n"), &mut page, &mut y));
    assert_eq!(page, 7);
}

fn edit() {
    let arg = edit_arg(2, 120.5, 300.25, b"/doc/main.pdf");
    assert_eq!(arg, b"3:120.50:300.25:/doc/main.pdf");
    let out = "This is SyncTeX command line utility, version 1.5\n\
SyncTeX result begin\n\
Output:/doc/./main.pdf\n\
Input:/doc/./chapters/one.tex\n\
Line:42\n\
Column:-1\n\
Offset:0\n\
Context:\n\
Output:/doc/./main.pdf\n\
Input:/doc/./main.tex\n\
Line:7\n\
SyncTeX result end\n";
    let mut input: Option<String> = None;
    let mut line = -1;
    assert!(parse_edit(Some(out), &mut input, &mut line));
    assert_eq!(input.take().as_deref(), Some("/doc/chapters/one.tex"));
    assert_eq!(line, 41);
    // A relative input, from the folder of the PDF
    assert!(parse_edit(
        Some("SyncTeX result begin\nInput:./intro.tex\nLine:3\nSyncTeX result end\n"),
        &mut input,
        &mut line
    ));
    assert_eq!(input.take().as_deref(), Some("/doc/intro.tex"));
    assert_eq!(line, 2);
    assert!(!parse_edit(None, &mut input, &mut line));
    assert!(!parse_edit(Some("SyncTeX result begin\nSyncTeX result end\n"), &mut input, &mut line));
    assert!(!parse_edit(Some("SyncTeX result begin\nInput:a.tex\nLine:0\n"), &mut input, &mut line));
    assert!(input.is_none());
}

fn synctex_of(pdf: Option<&str>) -> Option<String> {
    pdf.and_then(|p| synctex_file(p.as_bytes())).map(|f| String::from_utf8(f).unwrap())
}

fn file() {
    let dir = tmp_dir("latex_synctex_XXXXXX");
    let pdf = dir.join("main.pdf");
    let gz = dir.join("main.synctex.gz");
    let plain = dir.join("main.synctex");
    let pdf = pdf.to_str().unwrap();
    assert_eq!(synctex_of(Some(pdf)), None);
    std::fs::write(&plain, "").unwrap();
    assert_eq!(synctex_of(Some(pdf)).as_deref(), plain.to_str());
    std::fs::write(&gz, "").unwrap();
    assert_eq!(synctex_of(Some(pdf)).as_deref(), gz.to_str());
    assert_eq!(synctex_of(Some("main.tex")), None);
    assert_eq!(synctex_of(None), None);
    std::fs::remove_file(&gz).unwrap();
    std::fs::remove_file(&plain).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}
