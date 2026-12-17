//! A PreviewDoc of a test (preview_doc.h): made, read, freed.

use lookin::preview::preview_doc::{preview_doc_free, preview_doc_new, PreviewDoc, PreviewSpan};

/// A new document, freed with it
pub struct Doc(*mut PreviewDoc);

impl Doc {
    pub fn new() -> Self {
        Doc(preview_doc_new())
    }

    /// A document a function returned (NULL allowed), freed with it
    pub fn from_raw(doc: *mut PreviewDoc) -> Self {
        Doc(doc)
    }

    pub fn is_null(&self) -> bool {
        self.0.is_null()
    }

    /// The document, for the functions filling it
    pub fn ptr(&self) -> *mut PreviewDoc {
        self.0
    }

    /// Its fields
    pub fn get(&self) -> &PreviewDoc {
        assert!(!self.0.is_null());
        // SAFETY: a live document
        unsafe { &*self.0 }
    }

    /// Its text (doc->text->str)
    pub fn text(&self) -> &str {
        // SAFETY: a live document; its text is a GString of UTF-8
        unsafe {
            let s = &*self.get().text;
            std::str::from_utf8(std::slice::from_raw_parts(s.str as *const u8, s.len)).expect("UTF-8")
        }
    }
}

impl Doc {
    /// Its spans (doc->spans)
    pub fn spans(&self) -> &[PreviewSpan] {
        // SAFETY: a GArray of PreviewSpan the document keeps
        unsafe { super::garray::items(self.get().spans.cast()) }
    }

    /// The text of the nth span of a style (None: not as many)
    pub fn styled_text(&self, style: std::ffi::c_int, nth: usize) -> Option<String> {
        let s = self.spans().iter().filter(|s| s.style == style).nth(nth)?;
        Some(self.text().chars().skip(s.start as usize).take((s.end - s.start) as usize).collect())
    }
}

impl Default for Doc {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Doc {
    fn drop(&mut self) {
        // SAFETY: the document of new(), freed once
        unsafe { preview_doc_free(self.0) };
    }
}
