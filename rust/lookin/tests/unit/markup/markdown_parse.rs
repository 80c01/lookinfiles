//! markdown_parse (rust/lookin/src/markup/markdown_parse.rs), beside the
//! md_out suite: lists (bullets by level, ordered, tasks, continuation lines
//! and paragraphs), GitHub alerts, fences (labels of diagram sources, math
//! and katex fences, closing fences), setext headings and the rule under h1
//! / h2 only, rules, the gap of blank lines, emphasis edge cases
//! (snake_case, escapes, empty), prices that are not math, a NULL text. No
//! display needed.

use crate::support::md_out::{text_of, Out};
use crate::support::{cstr, Suite};
use lookin::markup::markdown_parse::markdown_parse;
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "markdown_parse",
    display: false,
    cases: &[("lists", lists), ("alerts", alerts), ("fences", fences), ("headings", headings), ("inline", inline)],
    init: Some(init),
    ..Suite::BASE
};

// MdObjectKind (markup/md_out.rs)
const MD_OBJECT_CODE: c_int = 3;
const MD_OBJECT_MATH: c_int = 4;

fn init() {
    crate::support::setenv("LANGUAGE", "C");
}

fn parse(md: Option<&str>) -> Out {
    let m = md.map(cstr);
    // SAFETY: NULL or a C string; the MdOut is freed by Out
    Out(unsafe { markdown_parse(m.as_ref().map_or(std::ptr::null(), |m| m.as_ptr()), std::ptr::null(), 0, std::ptr::null(), 0, 1) })
}

fn check_span(out: &Out, tag: &str, expected: &str) {
    assert_eq!(out.span_text(tag).as_deref(), Some(expected), "{tag}");
}

fn lists() {
    let out = parse(Some("- one\n  - two\n    - three\n1. first\n2) second\n- [ ] todo\n- [x] done\n- [/] doing\n"));
    // the last blank line: a gap
    assert_eq!(out.text(), "●\tone\n○\ttwo\n■\tthree\n1.\tfirst\n2)\tsecond\n☐\ttodo\n☑\tdone\n◧\tdoing\n\n");
    check_span(&out, "md_li_ul_d0", "●\tone");
    check_span(&out, "md_li_ul_d1", "○\ttwo");
    check_span(&out, "md_li_ul_d2", "■\tthree");
    check_span(&out, "md_li_ol_d0", "1.\tfirst");
    check_span(&out, "md_list_task_done", "☑\t");
    check_span(&out, "md_list_task_running", "◧\t");
    check_span(&out, "md_list_task_todo", "☐\t");
    assert_eq!(out.count_spans("md_list_disc"), 3);
    drop(out);

    // Continuation lines join the item; a paragraph after a blank line is
    // aligned with it
    let out = parse(Some("- item\n  wrapped *on*\nlazy\n\n  more text\n"));
    assert!(out.text().starts_with("●\titem wrapped on lazy\n"));
    check_span(&out, "md_italic", "on");
    let p = out.span_text("md_li_p_ul_d0").expect("a paragraph of the item");
    assert!(p.contains("more text"));
}

fn alerts() {
    let out = parse(Some("> [!WARNING]\n> Be careful\n\n> plain quote\n"));
    check_span(&out, "md_alert_warning", "▌ ");
    assert!(out.text().contains("Warning"));
    assert!(out.text().contains("Be careful"));
    assert_eq!(out.count_spans("md_quote_bar"), 1);
    assert_eq!(out.count_spans("md_quote"), 3);
}

fn fences() {
    let out = parse(Some("```mermaid\ngraph A\n```\n````\n```\nin\n````\n"));
    check_span(&out, "md_code_label", "Mermaid diagram (source)\n");
    assert_eq!(out.count_spans("md_code_block"), 2);
    assert!(out.text().contains("```\nin\n"));
    let codes = out.objects().iter().filter(|o| o.kind == MD_OBJECT_CODE).count();
    assert_eq!(codes, 2);
    drop(out);

    let out = parse(Some("```math\nx^2\n```\n```KaTeX\n\\frac12\n```\n```mathx\ny\n```\n"));
    let maths = out.objects().iter().filter(|o| o.kind == MD_OBJECT_MATH).count();
    assert_eq!(maths, 2);
    assert_eq!(out.count_spans("md_code_block"), 1);
    drop(out);

    // An unclosed fence takes the rest
    let out = parse(Some("```\na\nb"));
    check_span(&out, "md_code_block", "a\nb\n");
}

fn headings() {
    let out = parse(Some("Title\n===\nSub\n--\n### Three ###\n####### seven\n"));
    check_span(&out, "md_h1", "Title\n");
    check_span(&out, "md_h2", "Sub\n");
    check_span(&out, "md_h3", "Three\n");
    assert_eq!(out.count_spans("md_rule"), 2);
    assert!(out.text().contains("####### seven"));
    drop(out);

    let out = parse(Some("a\n\n\n\n***\nb\n"));
    assert_eq!(out.count_spans("md_hr"), 1);
    // one gap for the blank lines, two around the rule, one for the empty
    // last line
    assert_eq!(out.count_spans("md_gap"), 4);
}

fn inline() {
    let out = parse(Some("snake_case_name and \\*not\\* and ** and $5 to $10"));
    assert_eq!(out.span_text("md_italic"), None);
    assert_eq!(out.text(), "snake_case_name and *not* and ** and $5 to $10\n");
    assert_eq!(out.objects().len(), 0);
    drop(out);

    // Inside a word, after another underscore: no emphasis
    let out = parse(Some("x__y_ end"));
    assert_eq!(out.span_text("md_italic"), None);
    drop(out);

    // A formula; a closing dollar needs no space before it and no digit after
    let out = parse(Some("$x$ and $a $b$2 c$\n"));
    assert_eq!(out.objects().len(), 2);
    assert_eq!(text_of(&out.objects()[0].text), Some("x"));
    assert_eq!(text_of(&out.objects()[1].text), Some("a $b$2 c"));
    drop(out);

    let out = parse(Some("[a [nested] label](http://x \"t\") and <https://auto>\n"));
    assert_eq!(out.links().len(), 2);
    assert_eq!(std::str::from_utf8(&out.links()[0].url).ok(), Some("http://x"));
    assert_eq!(std::str::from_utf8(&out.links()[1].url).ok(), Some("https://auto"));
    drop(out);

    let out = parse(None);
    assert_eq!(out.n_chars(), 0);
}
