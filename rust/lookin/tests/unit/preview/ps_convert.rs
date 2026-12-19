//! ps_convert: the command lines of Ghostscript and dvips.

use crate::support::Suite;
use lookin::preview::ps_convert::{dvips_args, gs_args};

pub const SUITE: Suite = Suite {
    name: "ps_convert",
    display: false,
    cases: &[("gs_argv", gs_argv), ("dvips_argv", dvips_argv)],
    ..Suite::BASE
};

fn has(argv: &[String], s: &str) -> bool {
    argv.iter().any(|a| a == s)
}

fn strings(argv: Vec<Vec<u8>>) -> Vec<String> {
    argv.into_iter().map(|a| String::from_utf8(a).unwrap()).collect()
}

fn gs_argv() {
    let argv = strings(gs_args(b"/usr/bin/gs", b"/tmp/a.ps", b"/tmp/o.pdf", false, 20));
    assert_eq!(argv[0], "/usr/bin/gs");
    assert!(has(&argv, "-dSAFER"));
    assert!(has(&argv, "-dLastPage=20"));
    assert!(has(&argv, "-sOutputFile=/tmp/o.pdf"));
    assert!(!has(&argv, "-dEPSCrop"));
    assert_eq!(argv[argv.len() - 1], "/tmp/a.ps");

    let argv = strings(gs_args(b"gs", b"/tmp/a.eps", b"/tmp/o.pdf", true, 0));
    assert!(has(&argv, "-dEPSCrop"));
    for p in &argv {
        assert!(!p.starts_with("-dLastPage"));
    }
}

fn dvips_argv() {
    let argv = strings(dvips_args(b"dvips", b"/tmp/a.dvi", b"/tmp/o.ps", 5));
    assert!(has(&argv, "-R2"));
    assert!(has(&argv, "-l=5"));
    assert_eq!(argv[argv.len() - 1], "/tmp/a.dvi");
}
