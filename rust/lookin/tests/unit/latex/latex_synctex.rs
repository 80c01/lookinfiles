//! latex_synctex: SyncTeX places of a source line.

use crate::support::{cstr, owned, tmp_dir, Suite};
use lookin::latex::latex_synctex::*;
use std::ffi::{c_char, c_int};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "latex_synctex",
    display: false,
    cases: &[("parse_view", parse_view), ("parse_none", parse_none), ("edit", edit), ("file", file)],
    ..Suite::BASE
};

fn view(out: Option<&str>, page: &mut c_int, y: &mut f64) -> bool {
    let o = out.map(cstr);
    // SAFETY: NULL or a C string, two locations
    unsafe { latex_synctex_parse_view(o.as_ref().map_or(null(), |o| o.as_ptr()), page, y) != 0 }
}

fn parse_edit(out: Option<&str>, input: &mut *mut c_char, line: &mut c_int) -> bool {
    let o = out.map(cstr);
    // SAFETY: NULL or a C string, two locations
    unsafe { latex_synctex_parse_edit(o.as_ref().map_or(null(), |o| o.as_ptr()), c"/doc".as_ptr(), input, line) != 0 }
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
    // SAFETY: a C string; the result is handed over
    let arg = unsafe { owned(latex_synctex_edit_arg(2, 120.5, 300.25, c"/doc/main.pdf".as_ptr())) };
    assert_eq!(arg.as_deref(), Some("3:120.50:300.25:/doc/main.pdf"));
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
    let mut input: *mut c_char = null_mut();
    let mut line = -1;
    assert!(parse_edit(Some(out), &mut input, &mut line));
    // SAFETY: the input handed over
    assert_eq!(unsafe { owned(input) }.as_deref(), Some("/doc/chapters/one.tex"));
    assert_eq!(line, 41);
    // A relative input, from the folder of the PDF
    assert!(parse_edit(Some("SyncTeX result begin\nInput:./intro.tex\nLine:3\nSyncTeX result end\n"), &mut input, &mut line));
    // SAFETY: the input handed over
    assert_eq!(unsafe { owned(input) }.as_deref(), Some("/doc/intro.tex"));
    assert_eq!(line, 2);
    input = null_mut();
    assert!(!parse_edit(None, &mut input, &mut line));
    assert!(!parse_edit(Some("SyncTeX result begin\nSyncTeX result end\n"), &mut input, &mut line));
    assert!(!parse_edit(Some("SyncTeX result begin\nInput:a.tex\nLine:0\n"), &mut input, &mut line));
    assert!(input.is_null());
}

fn synctex_of(pdf: Option<&str>) -> Option<String> {
    let p = pdf.map(cstr);
    // SAFETY: NULL or a C string; the result is handed over
    unsafe { owned(latex_synctex_file(p.as_ref().map_or(null(), |p| p.as_ptr()))) }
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
