//! The output of the rich text parsers (markup/md_out.rs) read by the
//! suites: its text, spans and objects.

use lookin::markup::md_out::{MdLinkSpan, MdObject, MdOut, MdSpan};

/// The MdOut of a parser
pub struct Out(pub Box<MdOut>);

impl Out {
    /// The text (out->text->str)
    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.0.text).expect("UTF-8")
    }

    pub fn spans(&self) -> &[MdSpan] {
        &self.0.spans
    }

    pub fn objects(&self) -> &[MdObject] {
        &self.0.objects
    }

    pub fn links(&self) -> &[MdLinkSpan] {
        &self.0.links
    }

    /// out->n_chars
    pub fn n_chars(&self) -> i32 {
        self.0.n_chars
    }

    /// The text of the first span of tag (None: none)
    pub fn span_text(&self, tag: &str) -> Option<String> {
        self.spans().iter().find(|s| span_tag(s) == tag).map(|s| self.chars(s.start, s.end))
    }

    /// The spans of tag
    pub fn count_spans(&self, tag: &str) -> usize {
        self.spans().iter().filter(|s| span_tag(s) == tag).count()
    }

    /// out->sources
    pub fn sources(&self) -> &[lookin::markup::md_out::MdSource] {
        &self.0.sources
    }

    /// The text from character offset a to b
    pub fn chars(&self, a: i32, b: i32) -> String {
        self.text().chars().skip(a as usize).take((b - a).max(0) as usize).collect()
    }

    /// The text from character offset a on
    pub fn after_char(&self, a: i32) -> &str {
        let t = self.text();
        let at = t.char_indices().nth(a as usize).map_or(t.len(), |(i, _)| i);
        &t[at..]
    }

    /// true if out tags exactly the text expected with tag
    pub fn has_span(&self, tag: &str, expected: &str) -> bool {
        self.spans().iter().any(|s| span_tag(s) == tag && self.chars(s.start, s.end) == expected)
    }
}

/// The tag name of a span
pub fn span_tag(s: &MdSpan) -> &str {
    s.tag.to_str().unwrap_or("")
}

/// A string of the output (an object's text, a link's URL)
pub fn text_of(p: &Option<Vec<u8>>) -> Option<&str> {
    p.as_deref().and_then(|p| std::str::from_utf8(p).ok())
}
