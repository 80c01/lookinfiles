//! code_scan_tex: LaTeX and BibTeX symbols and outlines.

use crate::support::Suite;
use lookin::code::code_outline_tree::OutlineSort;
use lookin::code::code_outline_tree::{code_outline_tree, CodeOutlineNode};
use lookin::code::code_scan::{code_scan_doc_comment, code_scan_preferred, code_scan_supported, code_scan_text};
use lookin::code::code_scan_tex::{code_outline_tex, code_scan_tex};
use lookin::code::code_symbol::code_word_at;
use lookin::code::code_symbol::CodeLang;
use lookin::code::code_symbol::SymbolKind;

pub const SUITE: Suite = Suite {
    name: "code_scan_tex",
    display: false,
    cases: &[
        ("labels", labels),
        ("definitions", definitions),
        ("verbatim", verbatim),
        ("bibtex", bibtex),
        ("outline", outline_case),
        ("tree", tree),
        ("robustness", robustness),
        ("through_code_scan", through_code_scan),
    ],
    ..Suite::BASE
};

// CodeOutlineSort (code/code_outline_tree.rs)

/// Symbols as "kind:name@line:column" (1-based line), separated by spaces
fn symbols(text: &[u8], only: Option<&str>) -> String {
    let syms = code_scan_tex(text, only.map(str::as_bytes));
    let out: Vec<String> = syms
        .iter()
        .map(|s| {
            let kind = match s.kind {
                SymbolKind::Label => "label",
                SymbolKind::Reference => "bib",
                SymbolKind::Macro => "macro",
                SymbolKind::Type => "env",
                _ => "other",
            };
            format!("{kind}:{}@{}:{}", s.name.to_str().unwrap(), s.line + 1, s.column)
        })
        .collect();
    out.join(" ")
}

/// Outline entries as "level:name@line" (level 0 for a symbol)
fn outline(text: &[u8]) -> String {
    let entries = code_outline_tex(text);
    let out: Vec<String> = entries.iter().map(|e| format!("{}:{}@{}", e.level, e.name, e.line + 1)).collect();
    out.join(" ")
}

fn labels() {
    assert_eq!(symbols(b"\\section{Intro}\\label{sec:intro}\nSee \\ref{sec:intro}.\n", None), "label:sec:intro@1:22");
    assert_eq!(symbols(b"  \\label{ fig:a-b }\n", None), "label:fig:a-b@1:10");
    // Comments, escaped percent signs, a parameter of a definition
    assert_eq!(symbols(b"% \\label{old}\n100\\% \\label{new} % \\label{no}\n", None), "label:new@2:13");
    assert_eq!(symbols(b"\\newcommand{\\fig}[1]{\\label{fig:#1}}\n", None), "macro:fig@1:13");
    // Only one name
    assert_eq!(symbols(b"\\label{a}\\label{b}\\label{a}\n", Some("a")), "label:a@1:7 label:a@1:25");
}

fn definitions() {
    assert_eq!(
        symbols(
            concat!(
                "\\newcommand{\\R}{\\mathbb{R}}\n\\renewcommand*\\vec[1]{#1}\n",
                "\\def\\foo#1{x}\n\\DeclareMathOperator{\\Tr}{Tr}\n\\NewDocumentCommand{\\pair}{mm}{}\n"
            )
            .as_bytes(),
            None
        ),
        "macro:R@1:13 macro:vec@2:15 macro:foo@3:5 macro:Tr@4:22 macro:pair@5:21"
    );
    assert_eq!(
        symbols(
            b"\\newenvironment{proofsketch}{}{}\n\\newtheorem{lemma}{Lemma}\n\\newtheorem*{remark}{Remark}\n",
            None
        ),
        "env:proofsketch@1:16 env:lemma@2:12 env:remark@3:13"
    );
    assert_eq!(symbols(b"\\begin{thebibliography}{9}\n\\bibitem[Knuth]{knuth84} D. Knuth\n", None), "bib:knuth84@2:16");
}

fn verbatim() {
    assert_eq!(symbols(b"\\begin{verbatim}\n\\label{no}\n\\end{verbatim}\n\\label{yes}\n", None), "label:yes@4:7");
    assert_eq!(
        symbols(b"\\begin{lstlisting}[language=C]\n\\label{no}\n\\end{lstlisting}\\label{yes}\n", None),
        "label:yes@3:23"
    );
    assert_eq!(symbols(b"\\verb|\\label{no}| \\verb*+\\label{no2}+ \\label{yes}\n", None), "label:yes@1:45");
}

fn bibtex() {
    let bib = concat!(
        "@string{tug = \"TUGboat\"}\n",
        "@Article{knuth:1984,\n  title = {Literate {P}rogramming},\n}\n",
        "  @book { lamport94 ,\n}\n",
        "@comment{ignored}\n",
        "@misc(web-page, url = {x})\n"
    );
    assert_eq!(symbols(bib.as_bytes(), None), "bib:knuth:1984@2:9 bib:lamport94@5:10 bib:web-page@8:6");
    // An address in the text is no entry
    assert_eq!(symbols(b"mail me at name@example.org{x,\n", None), "");
}

fn outline_case() {
    assert_eq!(
        outline(
            concat!(
                "\\documentclass{book}\n\\newcommand{\\R}{}\n\\begin{document}\n",
                "\\part{One}\n\\chapter[Short]{A long\n  title}\\label{ch:a}\n",
                "\\section*{Intro to \\LaTeX}\n\\subsection{Sub}\n\\paragraph{Para}\n",
                "% \\section{Commented}\n\\end{document}\n"
            )
            .as_bytes()
        ),
        "0:R@2 1:One@4 2:A long title@5 0:ch:a@6 3:Intro to \\LaTeX@7 4:Sub@8 6:Para@9"
    );
    // Beamer frames: the title on the line of \begin{frame}, else \frametitle
    assert_eq!(
        outline(
            concat!(
                "\\section{S}\n\\begin{frame}<1->[fragile]{First}\n\\end{frame}\n",
                "\\begin{frame}\n\\frametitle{Second}\n\\end{frame}\n",
                "\\begin{frame}\n\\end{frame}\n\\frametitle{Outside}\n"
            )
            .as_bytes()
        ),
        "3:S@1 8:First@2 8:Second@5"
    );
    // A heading inside a definition is not one
    assert_eq!(outline(b"\\newcommand{\\chap}[1]{\\chapter{#1}}\n"), "0:chap@1");
}

fn tree() {
    let text = "\\newcommand{\\R}{}\n\\section{A}\n\\label{a}\n\\subsection{B}\n\\label{b}\n\\section{C}\n";
    let entries = code_outline_tex(text.as_bytes());
    let r: Vec<CodeOutlineNode> = code_outline_tree(&entries, OutlineSort::Kind);
    // Sections A and C, then the Macros group
    assert_eq!(r.len(), 3);
    let a = &r[0];
    let ac = &a.children;
    assert_eq!(ac.len(), 2); // label a, subsection B
    let b = &ac[1];
    assert_eq!(b.children.len(), 1); // label b
    let group = &r[2];
    assert_eq!(group.entry, -1);
    assert_eq!(group.group, SymbolKind::Macro);
}

fn robustness() {
    assert_eq!(symbols(b"\\label{unclosed\n\\section{x", None), "");
    assert_eq!(symbols(b"\\", None), "");
    assert_eq!(symbols(b"\\label", None), "");
    assert_eq!(symbols(b"\\newcommand{", None), "");
    assert_eq!(symbols(b"@", None), "");
    assert_eq!(symbols(b"\\begin{verbatim}\n\\label{x}", None), "");
    assert_eq!(outline(b"\\section"), "");
    assert_eq!(outline(b"\\section{\xff\xfe bad}"), "3:\u{FFFD}\u{FFFD} bad@1");
}

fn through_code_scan() {
    let text = "\\label{sec:x}\n";
    assert!(code_scan_supported(CodeLang::Latex));
    assert!(code_scan_preferred(CodeLang::Latex));
    assert!(!code_scan_preferred(CodeLang::C));
    let syms = code_scan_text(text.as_bytes(), CodeLang::Latex, Some(b"sec:x"));
    assert_eq!(syms.len(), 1);
    // \ref{sec:x}: the label is the word under the cursor
    assert_eq!(code_word_at(b"see \\ref{sec:x-y}.", 11, CodeLang::Latex), Some((9, 16)));
    // The comment above a definition
    let doc = "% The real numbers\n%% (blackboard bold)\n\\newcommand{\\R}{\\mathbb{R}}\n";
    let comment =
        String::from_utf8(code_scan_doc_comment(doc.as_bytes(), CodeLang::Latex, 2).expect("a comment")).unwrap();
    assert!(comment.contains("The real numbers"));
    assert!(!comment.contains('%'));
}
