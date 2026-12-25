//! latex_root: the main document of a LaTeX file.

use crate::support::Suite;
use lookin::latex::latex_root::LatexEngine;
use lookin::latex::latex_root::*;
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "latex_root",
    display: false,
    cases: &[("magic", magic), ("is_main", is_main), ("engine", engine), ("choose", choose)],
    ..Suite::BASE
};

const LATEX_ENGINE_PDFLATEX: LatexEngine = LatexEngine::PdfLatex;
const LATEX_ENGINE_XELATEX: LatexEngine = LatexEngine::XeLatex;
const LATEX_ENGINE_LUALATEX: LatexEngine = LatexEngine::LuaLatex;

fn root_magic(text: &str) -> Option<String> {
    latex_root_magic(text.as_bytes()).map(|m| String::from_utf8(m).unwrap())
}

fn main_doc(text: &str) -> bool {
    latex_root_is_main(text.as_bytes())
}

fn engine_of(text: &str) -> LatexEngine {
    latex_root_engine(text.as_bytes())
}

fn choose_of(names: &[&str], texts: &[&str], stems: &[&str], n: u32) -> c_int {
    let candidates: Vec<(&[u8], &[u8], &[u8])> =
        (0..n as usize).map(|i| (names[i].as_bytes(), texts[i].as_bytes(), stems[i].as_bytes())).collect();
    latex_root_choose(&candidates)
}

fn magic() {
    assert_eq!(root_magic("% !TEX root = ../thesis.tex\n\\section{Intro}\n").as_deref(), Some("../thesis.tex"));
    assert_eq!(root_magic("  %!TeX root=main.tex\n").as_deref(), Some("main.tex"));
    assert_eq!(root_magic("\\section{Intro}\n% a comment\n"), None);
    assert_eq!(root_magic("% !TEX root =\n"), None);
}

fn is_main() {
    assert!(main_doc("\\documentclass[a4paper]{article}\n\\begin{document}\n"));
    assert!(main_doc("% comment\n  \\documentclass{report}"));
    assert!(!main_doc("% \\documentclass{article}\n\\section{A}\n"));
    assert!(!main_doc("100\\% \\documentclassx\n"));
    assert!(main_doc("100\\% done\n\\documentclass{article}\n"));
    assert!(!main_doc(""));
}

fn engine() {
    assert_eq!(engine_of("\\documentclass{article}\n"), LATEX_ENGINE_PDFLATEX);
    assert_eq!(engine_of("% !TEX program = xelatex\n\\documentclass{article}\n"), LATEX_ENGINE_XELATEX);
    assert_eq!(engine_of("% !TEX TS-program = LuaLaTeX\n"), LATEX_ENGINE_LUALATEX);
    assert_eq!(engine_of("\\usepackage[no-math]{fontspec}\n"), LATEX_ENGINE_XELATEX);
    assert_eq!(engine_of("\\usepackage{amsmath, unicode-math}\n"), LATEX_ENGINE_XELATEX);
    assert_eq!(engine_of("\\usepackage{luacode}\n"), LATEX_ENGINE_LUALATEX);
    assert_eq!(engine_of("% \\usepackage{fontspec}\n\\usepackage{fontspecx}\n"), LATEX_ENGINE_PDFLATEX);
    assert_eq!(latex_root_engine_name(LATEX_ENGINE_XELATEX), c"xelatex");
    assert_eq!(latex_root_engine_name(LATEX_ENGINE_PDFLATEX), c"pdflatex");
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
    assert_eq!(latex_root_choose(&[]), -1);

    // \input forms: with ./ and .tex, without braces; not in a comment
    let up = ["../thesis.tex", "../main.tex"];
    let up_texts =
        ["\\documentclass{book}\n\\input{./chapters/one.tex}\n", "\\documentclass{book}\n% \\input{chapters/two}\n"];
    let one = ["chapters/one", "chapters/one"];
    assert_eq!(choose_of(&up, &up_texts, &one, 2), 0);
    let two_stem = ["chapters/two", "chapters/two"];
    assert_eq!(choose_of(&up, &up_texts, &two_stem, 2), 1); // main.tex
    let plain = ["\\documentclass{book}\n\\input chapters/two\n", "\\documentclass{book}\n"];
    assert_eq!(choose_of(&up, &plain, &two_stem, 2), 0);
}
