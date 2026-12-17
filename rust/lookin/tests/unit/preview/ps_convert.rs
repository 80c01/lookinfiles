//! ps_convert: the command lines of Ghostscript and dvips.

use crate::support::{strv, Suite};
use lookin::preview::ps_convert::{ps_dvips_argv, ps_gs_argv};

pub const SUITE: Suite = Suite {
    name: "ps_convert",
    display: false,
    cases: &[("gs_argv", gs_argv), ("dvips_argv", dvips_argv)],
    ..Suite::BASE
};

fn has(argv: &[String], s: &str) -> bool {
    argv.iter().any(|a| a == s)
}

fn gs_argv() {
    // SAFETY: C strings; the result is a g_malloc'd strv
    let argv = unsafe { strv(ps_gs_argv(c"/usr/bin/gs".as_ptr(), c"/tmp/a.ps".as_ptr(), c"/tmp/o.pdf".as_ptr(), 0, 20)) };
    assert_eq!(argv[0], "/usr/bin/gs");
    assert!(has(&argv, "-dSAFER"));
    assert!(has(&argv, "-dLastPage=20"));
    assert!(has(&argv, "-sOutputFile=/tmp/o.pdf"));
    assert!(!has(&argv, "-dEPSCrop"));
    assert_eq!(argv[argv.len() - 1], "/tmp/a.ps");

    // SAFETY: as above
    let argv = unsafe { strv(ps_gs_argv(c"gs".as_ptr(), c"/tmp/a.eps".as_ptr(), c"/tmp/o.pdf".as_ptr(), 1, 0)) };
    assert!(has(&argv, "-dEPSCrop"));
    for p in &argv {
        assert!(!p.starts_with("-dLastPage"));
    }
}

fn dvips_argv() {
    // SAFETY: C strings; the result is a g_malloc'd strv
    let argv = unsafe { strv(ps_dvips_argv(c"dvips".as_ptr(), c"/tmp/a.dvi".as_ptr(), c"/tmp/o.ps".as_ptr(), 5)) };
    assert!(has(&argv, "-R2"));
    assert!(has(&argv, "-l=5"));
    assert_eq!(argv[argv.len() - 1], "/tmp/a.dvi");
}
