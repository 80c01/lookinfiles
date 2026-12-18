//! A PreviewDoc of a test (preview_doc.rs): made, read, freed.

use lookin::preview::preview_doc::{
    preview_doc_fold_find, preview_doc_free, preview_doc_new, preview_doc_path_at, preview_fold_free, preview_fold_new, preview_fold_toggle,
    PreviewDoc, PreviewFold, PreviewFoldPoint, PreviewSpan,
};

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

    /// A writer of the document, for the safe functions filling it
    pub fn writer(&mut self) -> lookin::preview::preview_doc::DocWriter<'_> {
        assert!(!self.0.is_null());
        // SAFETY: a live document, written only through the writer while
        // it borrows self
        unsafe { lookin::preview::preview_doc::DocWriter::from_raw(self.0) }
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

impl Doc {
    /// The text styled with style, joined by "|"
    pub fn styled(&self, style: std::ffi::c_int) -> String {
        let chars: Vec<char> = self.text().chars().collect();
        let parts: Vec<String> =
            self.spans().iter().filter(|s| s.style == style).map(|s| chars[s.start as usize..s.end as usize].iter().collect()).collect();
        parts.join("|")
    }

    /// The fold point holding a character offset
    pub fn fold_at(&self, offset: std::ffi::c_int) -> Option<&PreviewFoldPoint> {
        // SAFETY: a live document; the point it keeps
        unsafe { lookin::preview::preview_doc::preview_doc_fold_at(self.0, offset).as_ref() }
    }

    /// How many images it holds
    pub fn n_images(&self) -> usize {
        // SAFETY: a live document; its images are a GArray
        unsafe { (*self.get().images.cast::<glib::ffi::GArray>()).len as usize }
    }

    /// The path of the value at a character offset
    pub fn path_at(&self, offset: std::ffi::c_int) -> Option<&str> {
        // SAFETY: a live document; the path it keeps
        unsafe { super::borrowed(preview_doc_path_at(self.0, offset)) }
    }

    /// Path of the value on the line holding text (the text must be there)
    pub fn path_of(&self, text: &str) -> Option<&str> {
        let at = self.text().find(text).expect("text in the document");
        let offset = self.text()[..at].chars().count();
        // SAFETY: a live document; the path it keeps
        unsafe { super::borrowed(preview_doc_path_at(self.0, offset as std::ffi::c_int)) }
    }

    /// The fold point of an id (preview_doc_fold_find())
    pub fn fold_find(&self, id: &str) -> Option<&PreviewFoldPoint> {
        let id = super::cstr(id);
        // SAFETY: a live document, a C string; the point it keeps
        unsafe { preview_doc_fold_find(self.0, id.as_ptr()).as_ref() }
    }

    /// Its fold points (doc->folds)
    pub fn folds(&self) -> &[PreviewFoldPoint] {
        // SAFETY: a GArray of PreviewFoldPoint the document keeps
        unsafe { super::garray::items(self.get().folds.cast()) }
    }
}

/// A fold state, freed with it
pub struct Fold(*mut PreviewFold);

impl Fold {
    pub fn new(level: std::ffi::c_int) -> Self {
        Fold(preview_fold_new(level))
    }

    pub fn toggle(&self, id: &str) {
        let id = super::cstr(id);
        // SAFETY: a live fold state, a C string
        unsafe { preview_fold_toggle(self.0, id.as_ptr()) };
    }

    pub fn ptr(&self) -> *const PreviewFold {
        self.0
    }

    /// The fold state, for the safe functions reading it
    pub fn get(&self) -> &PreviewFold {
        // SAFETY: the fold state of new()
        unsafe { &*self.0 }
    }
}

impl Drop for Fold {
    fn drop(&mut self) {
        // SAFETY: the fold state of new(), freed once
        unsafe { preview_fold_free(self.0) };
    }
}

/// The fold id of a point
pub fn fold_id(p: &PreviewFoldPoint) -> Option<&str> {
    // SAFETY: the id the point keeps
    unsafe { super::borrowed(p.id) }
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

/// Reading an OwnedDoc in tests: its text as &str, its styled runs
pub trait DocRead {
    /// Its text (UTF-8)
    fn text_str(&self) -> &str;
    /// Its spans
    fn doc_spans(&self) -> &[PreviewSpan];

    /// The text of the nth span of a style (None: not as many)
    fn styled_text(&self, style: std::ffi::c_int, nth: usize) -> Option<String> {
        let s = self.doc_spans().iter().filter(|s| s.style == style).nth(nth)?;
        Some(self.text_str().chars().skip(s.start as usize).take((s.end - s.start) as usize).collect())
    }

    /// The text styled with style, joined by "|"
    fn styled(&self, style: std::ffi::c_int) -> String {
        let chars: Vec<char> = self.text_str().chars().collect();
        let parts: Vec<String> =
            self.doc_spans().iter().filter(|s| s.style == style).map(|s| chars[s.start as usize..s.end as usize].iter().collect()).collect();
        parts.join("|")
    }

    /// The path of the value at a character offset
    fn doc_path_at(&self, offset: std::ffi::c_int) -> Option<&str>;

    /// Path of the value on the line holding text (the text must be there)
    fn path_of(&self, text: &str) -> Option<&str> {
        let at = self.text_str().find(text).expect("text in the document");
        self.doc_path_at(self.text_str()[..at].chars().count() as std::ffi::c_int)
    }
}

impl DocRead for lookin::preview::preview_doc::OwnedDoc {
    fn text_str(&self) -> &str {
        std::str::from_utf8(self.text()).expect("UTF-8")
    }

    fn doc_spans(&self) -> &[PreviewSpan] {
        self.spans()
    }

    fn doc_path_at(&self, offset: std::ffi::c_int) -> Option<&str> {
        self.path_at(offset).map(|p| std::str::from_utf8(p).expect("UTF-8"))
    }
}
