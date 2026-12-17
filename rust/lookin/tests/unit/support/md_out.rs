//! The output of the rich text parsers (src/markup/md_out.h) read by the
//! suites: its text, spans and objects.

use lookin::glib::array_items;
use lookin::markup::md_out::{md_out_free, MdLinkSpan, MdObject, MdOut, MdSpan};
use std::ffi::CStr;

/// An MdOut freed when dropped (g_autoptr(MdOut))
pub struct Out(pub *mut MdOut);

impl Drop for Out {
    fn drop(&mut self) {
        // SAFETY: an MdOut of a parser, freed once
        unsafe { md_out_free(self.0) };
    }
}

impl Out {
    fn out(&self) -> &MdOut {
        assert!(!self.0.is_null());
        // SAFETY: a live MdOut
        unsafe { &*self.0 }
    }

    /// The text (out->text->str)
    pub fn text(&self) -> &str {
        // SAFETY: the GString of a live MdOut, valid UTF-8
        unsafe { CStr::from_ptr((*self.out().text).str) }.to_str().expect("UTF-8")
    }

    pub fn spans(&self) -> &[MdSpan] {
        // SAFETY: a GArray of MdSpan of a live MdOut
        unsafe { array_items(self.out().spans) }
    }

    pub fn objects(&self) -> &[MdObject] {
        // SAFETY: a GArray of MdObject of a live MdOut
        unsafe { array_items(self.out().objects) }
    }

    pub fn links(&self) -> &[MdLinkSpan] {
        // SAFETY: a GArray of MdLinkSpan of a live MdOut
        unsafe { array_items(self.out().links) }
    }

    /// out->n_chars
    pub fn n_chars(&self) -> i32 {
        self.out().n_chars
    }

    /// The text of the first span of tag (None: none)
    pub fn span_text(&self, tag: &str) -> Option<String> {
        self.spans().iter().find(|s| span_tag(s) == tag).map(|s| self.chars(s.start, s.end))
    }

    /// The spans of tag
    pub fn count_spans(&self, tag: &str) -> usize {
        self.spans().iter().filter(|s| span_tag(s) == tag).count()
    }

    /// out->sources (a GArray of MdSource)
    pub fn sources(&self) -> *const lookin::glib::GArray {
        self.out().sources
    }

    /// The text from character offset a to b
    pub fn chars(&self, a: i32, b: i32) -> String {
        self.text().chars().skip(a as usize).take((b - a).max(0) as usize).collect()
    }

    /// The text from character offset a on
    pub fn from_char(&self, a: i32) -> &str {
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
    // SAFETY: an interned tag name
    unsafe { CStr::from_ptr(s.tag) }.to_str().unwrap_or("")
}

/// A string of the output (an object's text, a link's URL)
pub fn text_of(p: *const std::ffi::c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of an MdOut alive while compared
    unsafe { super::borrowed(p) }
}
