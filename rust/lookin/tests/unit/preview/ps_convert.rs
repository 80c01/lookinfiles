//! ps_convert: the command lines of Ghostscript and dvips.

use crate::support::{setenv, tmp_dir, Suite};
use lookin::preview::ps_convert::{ddjvu_args, djvu_page_texts, dvips_args, gs_args, PsSource};

pub const SUITE: Suite = Suite {
    name: "ps_convert",
    display: false,
    cases: &[("gs_argv", gs_argv), ("dvips_argv", dvips_argv), ("djvu", djvu)],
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

fn djvu() {
    let argv = strings(ddjvu_args(b"ddjvu", b"/tmp/a.djvu", b"/tmp/o.pdf", 20));
    assert_eq!(argv, ["ddjvu", "-format=pdf", "-quality=85", "-page=1-20", "/tmp/a.djvu", "/tmp/o.pdf"]);
    let book = b"tests/fixtures/preview/book.djvu";
    let texts = djvu_page_texts(book, 20, &gtk4::gio::Cancellable::new());
    if gtk4::glib::find_program_in_path("djvutxt").is_some() {
        let texts = strings(texts.unwrap());
        assert_eq!(texts.iter().map(|t| t.trim()).collect::<Vec<_>>(), ["Première page", "Second page"]);
    } else {
        assert!(texts.is_none());
    }
    if PsSource::Djvu.can_convert() {
        setenv("XDG_CACHE_HOME", tmp_dir("ps-convert-XXXXXX").to_str().unwrap());
        let pdf = lookin::preview::ps_convert::ps_convert_to_pdf(book, PsSource::Djvu, 20, None).unwrap();
        assert!(std::fs::read(lookin::glib::path_from_bytes(&pdf)).unwrap().starts_with(b"%PDF-"));
    }
}
