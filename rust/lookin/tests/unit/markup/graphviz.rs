//! graphviz: diagrams drawn by dot, when it is installed.

use crate::support::Suite;
use lookin::markup::graphviz::{graphviz_svg, svg_zoomed};
use lookin::markup::markdown_parse::markdown_parse;
use lookin::preview::preview_formats::preview_format_build_file;

pub const SUITE: Suite = Suite {
    name: "graphviz",
    display: false,
    cases: &[("drawn", drawn), ("markdown", markdown), ("zoom", zoom)],
    ..Suite::BASE
};

fn installed() -> bool {
    gtk4::glib::find_program_in_path("dot").is_some()
}

fn drawn() {
    let svg = graphviz_svg(b"digraph { a -> b [label=\"oui\"] }");
    assert_eq!(svg.is_some(), installed());
    assert!(svg.is_none_or(|s| String::from_utf8_lossy(&s).contains(">oui</text>")));
    assert!(graphviz_svg(b"digraph { a -> ").is_none());
    assert!(graphviz_svg(b" \n").is_none());
    assert!(graphviz_svg(&[b'a'; 100_000]).is_none());
    // The file: its picture, else its source
    let path = "tests/fixtures/preview/states.gv";
    let doc = preview_format_build_file(path.as_bytes(), b"states.gv", 1 << 20, false, None, None).ok();
    assert_eq!(doc.map(|d| d.into_inner().images.len()), installed().then_some(1));
}

fn markdown() {
    let text = |source: &str| {
        let out = markdown_parse(source.as_bytes(), None, false, None, 0, true);
        String::from_utf8_lossy(&out.text).into_owned()
    };
    let shown = text("Before\n\n```dot\ndigraph { left -> right }\n```\n\nAfter\n");
    assert_eq!(shown.contains("left -> right"), !installed(), "{shown}");
    assert!(shown.contains("After"));
    // What dot refuses stays readable
    assert!(text("```graphviz\ndigraph { left -> \n```\n").contains("left -> "));
}

fn zoom() {
    let svg = b"<?xml?>\n<svg width=\"100pt\" height=\"50pt\"\n viewBox=\"0 0 100 50\"><g width=\"1pt\"/></svg>";
    let twice = b"<?xml?>\n<svg width=\"200pt\" height=\"100pt\"\n viewBox=\"0 0 100 50\"><g width=\"1pt\"/></svg>";
    assert_eq!(svg_zoomed(svg, 2.0), twice);
    assert_eq!(svg_zoomed(b"none", 2.0), b"none");
}
