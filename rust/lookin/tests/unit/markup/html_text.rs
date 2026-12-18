//! html_text: entities, attributes, tag stripping.

use crate::support::Suite;
use lookin::markup::html_text as ht;

pub const SUITE: Suite = Suite {
    name: "html_text",
    display: false,
    cases: &[
        ("entities", entities),
        ("attr", attr),
        ("find_case", find_case),
        ("strip", strip),
        ("code_lang", code_lang),
        ("meta", meta),
    ],
    ..Suite::BASE
};

fn text(v: Vec<u8>) -> String {
    String::from_utf8(v).unwrap()
}

/// Decode every entity of s
fn decode(s: &str) -> String {
    let s = s.as_bytes();
    let mut out = Vec::new();
    let mut p = 0;
    while p < s.len() {
        if s[p] == b'&' {
            let (t, n) = ht::entity(&s[p..]);
            out.extend_from_slice(&t);
            p += n;
        } else {
            out.push(s[p]);
            p += 1;
        }
    }
    text(out)
}

fn check_decode(input: &str, expected: &str) {
    assert_eq!(decode(input), expected);
}

fn entities() {
    check_decode("a &amp; b &lt;c&gt;", "a & b <c>");
    check_decode("&quot;x&apos;", "\"x'");
    check_decode("&AMP;", "&"); // names ignore case
    check_decode("caf&#233; &#xE9;&#XE9;", "café éé");
    check_decode("wait&hellip; &rarr; &alpha;", "wait… → α");
    check_decode("&Delta;&delta;", "Δδ"); // names are case-sensitive
    check_decode("&Dagger;&dagger; &rArr;&rarr;", "‡† ⇒→");
    check_decode("&unknown; stays", "&unknown; stays");
    check_decode("R&D no semicolon", "R&D no semicolon");
    check_decode("&#0; &#xD800;", "&#0; &#xD800;"); // not a character
    check_decode("&averyveryverylongname;", "&averyveryverylongname;");
}

fn check_attr(tag: &str, name: &str, expected: Option<&str>) {
    assert_eq!(ht::attr(tag.as_bytes(), name.as_bytes()).map(text).as_deref(), expected);
}

fn attr() {
    check_attr("<a href=\"x.html\" title='T'>", "href", Some("x.html"));
    check_attr("<a href=\"x.html\" title='T'>", "title", Some("T"));
    check_attr("<img SRC=pic.png width=10>", "src", Some("pic.png"));
    check_attr("<img src=pic.png/>", "src", Some("pic.png"));
    check_attr("<input value = \"v\">", "value", Some("v"));
    check_attr("<a data-href=\"no\" href=\"yes\">", "href", Some("yes")); // whole name only
    check_attr("<a href=\"x\">", "title", None);
    check_attr("<br>", "class", None);
    check_attr("", "href", None);
}

fn find_case() {
    let s = b"abc <TITLE>x</title>";
    assert_eq!(ht::find_case(s, b"<title>", None), Some(4));
    assert_eq!(ht::find_case(s, b"</TITLE>", None), Some(12));
    assert_eq!(ht::find_case(s, b"<title>", Some(8)), None); // would end past limit
    assert_eq!(ht::find_case(s, b"<body", None), None);
    assert_eq!(ht::find_case(b"", b"x", None), None);
}

fn check_strip(input: &str, expected: &str) {
    assert_eq!(text(ht::strip(input.as_bytes())), expected);
}

fn strip() {
    check_strip("<b>Bold</b> and <i>it&amp;alic</i>", "Bold and it&alic");
    check_strip("  lots \n\t of   space  ", "lots of space");
    check_strip("<p>a</p><p>b</p>", "ab");
    check_strip("unclosed <tag", "unclosed tag");
    check_strip("", "");
}

fn check_lang(tag: &str, expected: Option<&str>) {
    assert_eq!(ht::code_lang(tag.as_bytes()).map(text).as_deref(), expected);
}

fn code_lang() {
    check_lang("<code class=\"language-python\">", Some("python"));
    check_lang("<code class=\"hljs lang-c extra\">", Some("c"));
    check_lang("<code class=\"plain\">", None);
    check_lang("<code>", None);
}

fn check_meta(html: &str, name: &str, expected: Option<&str>) {
    assert_eq!(ht::meta(html.as_bytes(), name.as_bytes()).map(text).as_deref(), expected);
}

fn meta() {
    let html = concat!(
        "<head><META name=\"Author\" content=\"Ada\">",
        "<meta property=\"og:title\" content=\"Hello\"/>",
        "<meta charset=\"utf-8\"></head>"
    );
    check_meta(html, "author", Some("Ada"));
    check_meta(html, "og:title", Some("Hello"));
    check_meta(html, "description", None);
}
