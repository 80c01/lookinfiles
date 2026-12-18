//! latex_root: the main document of a LaTeX file.

use crate::support::{borrowed, cstr, owned, CStrv, Suite};
use lookin::latex::latex_root::*;
use std::ffi::c_int;
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "latex_root",
    display: false,
    cases: &[("magic", magic), ("is_main", is_main), ("engine", engine), ("choose", choose)],
    ..Suite::BASE
};

// LatexEngine (src/latex/latex_root.h)
const LATEX_ENGINE_PDFLATEX: c_int = 0;
const LATEX_ENGINE_XELATEX: c_int = 1;
const LATEX_ENGINE_LUALATEX: c_int = 2;

fn root_magic(text: &str) -> Option<String> {
    let t = cstr(text);
    // SAFETY: a C string; the result is handed over
    unsafe { owned(latex_root_magic(t.as_ptr())) }
}

fn main_doc(text: &str) -> bool {
    let t = cstr(text);
    // SAFETY: a C string
    unsafe { latex_root_is_main(t.as_ptr()) != 0 }
}

fn engine_of(text: &str) -> c_int {
    let t = cstr(text);
    // SAFETY: a C string
    unsafe { latex_root_engine(t.as_ptr()) }
}

fn choose_of(names: &[&str], texts: &[&str], stems: &[&str], n: u32) -> c_int {
    let (a, b, c) = (CStrv::new(names), CStrv::new(texts), CStrv::new(stems));
    // SAFETY: arrays of at least n strings (n is never more than their length)
    unsafe { latex_root_choose(a.as_ptr(), b.as_ptr(), c.as_ptr(), n) }
}

fn magic() {
    assert_eq!(root_magic("% !TEX root = ../thesis.tex\n\\section{Intro}\n").as_deref(), Some("../thesis.tex"));
    assert_eq!(root_magic("  %!TeX root=main.tex\n").as_deref(), Some("main.tex"));
    assert_eq!(root_magic("\\section{Intro}\n% a comment\n"), None);
    assert_eq!(root_magic("% !TEX root =\n"), None);
    // SAFETY: NULL is allowed
    assert!(unsafe { latex_root_magic(null()) }.is_null());
}

fn is_main() {
    assert!(main_doc("\\documentclass[a4paper]{article}\n\\begin{document}\n"));
    assert!(main_doc("% comment\n  \\documentclass{report}"));
    assert!(!main_doc("% \\documentclass{article}\n\\section{A}\n"));
    assert!(!main_doc("100\\% \\documentclassx\n"));
    assert!(main_doc("100\\% done\n\\documentclass{article}\n"));
    // SAFETY: NULL is allowed
    assert!(unsafe { latex_root_is_main(null()) } == 0);
}

fn engine() {
    assert_eq!(engine_of("\\documentclass{article}\n"), LATEX_ENGINE_PDFLATEX);
    assert_eq!(engine_of("% !TEX program = xelatex\n\\documentclass{article}\n"), LATEX_ENGINE_XELATEX);
    assert_eq!(engine_of("% !TEX TS-program = LuaLaTeX\n"), LATEX_ENGINE_LUALATEX);
    assert_eq!(engine_of("\\usepackage[no-math]{fontspec}\n"), LATEX_ENGINE_XELATEX);
    assert_eq!(engine_of("\\usepackage{amsmath, unicode-math}\n"), LATEX_ENGINE_XELATEX);
    assert_eq!(engine_of("\\usepackage{luacode}\n"), LATEX_ENGINE_LUALATEX);
    assert_eq!(engine_of("% \\usepackage{fontspec}\n\\usepackage{fontspecx}\n"), LATEX_ENGINE_PDFLATEX);
    // SAFETY: static strings
    unsafe {
        assert_eq!(borrowed(latex_root_engine_name(LATEX_ENGINE_XELATEX)), Some("xelatex"));
        assert_eq!(borrowed(latex_root_engine_name(LATEX_ENGINE_PDFLATEX)), Some("pdflatex"));
    }
}

fn choose() {
    let names = ["article.tex", "main.tex", "slides.tex"];
    let texts = [
        "\\documentclass{article}\n\\input{other}\n",
        "\\documentclass{article}\n",
        "\\documentclass{beamer}\n\\include{intro}\n",
    ];
    let stems = ["intro", "intro", "intro"];
    // The one that includes the chapter
    assert_eq!(choose_of(&names, &texts, &stems, 3), 2);
    // Else main.tex
    let other = ["conclusion", "conclusion", "conclusion"];
    assert_eq!(choose_of(&names, &texts, &other, 3), 1);
    // The only one
    assert_eq!(choose_of(&names, &texts, &other, 1), 0);
    // None fits
    let two = ["a.tex", "b.tex"];
    assert_eq!(choose_of(&two, &texts, &other, 2), -1);
    // SAFETY: NULL arrays of no item
    assert_eq!(unsafe { latex_root_choose(null(), null(), null(), 0) }, -1);

    // \input forms: with ./ and .tex, without braces; not in a comment
    let up = ["../thesis.tex", "../main.tex"];
    let up_texts = ["\\documentclass{book}\n\\input{./chapters/one.tex}\n", "\\documentclass{book}\n% \\input{chapters/two}\n"];
    let one = ["chapters/one", "chapters/one"];
    assert_eq!(choose_of(&up, &up_texts, &one, 2), 0);
    let two_stem = ["chapters/two", "chapters/two"];
    assert_eq!(choose_of(&up, &up_texts, &two_stem, 2), 1); // main.tex
    let plain = ["\\documentclass{book}\n\\input chapters/two\n", "\\documentclass{book}\n"];
    assert_eq!(choose_of(&up, &plain, &two_stem, 2), 0);
}
