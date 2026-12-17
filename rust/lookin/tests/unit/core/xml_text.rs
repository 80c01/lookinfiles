//! xml_text: the visible text of an XML line.

use crate::support::{cstr, owned, Suite};
use lookin::core::xml_text::xml_text_line;

pub const SUITE: Suite = Suite {
    name: "xml_text",
    display: false,
    cases: &[("plain", plain), ("tags", tags), ("markup_hits", markup_hits), ("entities", entities)],
    ..Suite::BASE
};

/// The text of line with the match of needle (its first occurrence) moved
/// onto it; checks that the match still shows needle_text
fn clean(line: &str, needle: &str, needle_text: &str) -> Option<String> {
    let at = line.find(needle).expect("needle in line");
    let mut column = at as i32;
    let mut length = needle.len() as i32;
    let l = cstr(line);
    // SAFETY: a C string and two ints to update; the result is handed over
    let text = unsafe { owned(xml_text_line(l.as_ptr(), &mut column, &mut length)) };
    if let Some(t) = &text {
        assert_eq!(length, needle_text.len() as i32);
        assert_eq!(&t.as_bytes()[column as usize..(column + length) as usize], needle_text.as_bytes());
    }
    text
}

fn plain() {
    assert_eq!(clean("just words", "words", "words").as_deref(), Some("just words"));
}

fn tags() {
    let t = clean("  <text id=\"2\" x=\"60\">First <span s=\"b\">idea</span>", "idea", "idea");
    assert_eq!(t.as_deref(), Some("  First idea"));
    // The second line of an element's text
    assert_eq!(clean("second line</text>", "line", "line").as_deref(), Some("second line"));
    // The end of a tag begun on the line before
    assert_eq!(clean(" w=\"3\">tail", "tail", "tail").as_deref(), Some("tail"));
}

fn markup_hits() {
    // In an attribute, a tag name, or across a tag
    assert!(clean("  <shape fill=\"none\"/>", "fill", "").is_none());
    assert!(clean("  <text x=\"1\">a</text>", "text", "").is_none());
    assert!(clean("First <span s=\"b\">idea", "First <span", "").is_none());
    // Inside an entity
    assert!(clean("a &amp; b", "amp", "").is_none());
}

fn entities() {
    let t = clean("&lt;tag&gt; &amp; &#233;t&#xE9; word", "word", "word");
    assert_eq!(t.as_deref(), Some("<tag> & \u{e9}t\u{e9} word"));
    // Not an entity: kept as is
    assert_eq!(clean("R&D team", "team", "team").as_deref(), Some("R&D team"));
}
