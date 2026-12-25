//! A PreviewDoc of a test (preview_doc.rs): made, read.

use lookin::preview::preview_doc::PreviewStyle;
use lookin::preview::preview_doc::{OwnedDoc, PreviewDoc, PreviewFold, PreviewFoldPoint, PreviewSpan};

/// A document of a test (or none: what a function failing returned)
pub struct Doc(Option<OwnedDoc>);

impl Doc {
    pub fn new() -> Self {
        Doc(Some(OwnedDoc::new()))
    }

    /// No document
    pub fn none() -> Self {
        Doc(None)
    }

    pub fn is_null(&self) -> bool {
        self.0.is_none()
    }

    /// A writer of the document
    pub fn writer(&mut self) -> lookin::preview::preview_doc::DocWriter<'_> {
        self.0.as_mut().expect("a document").writer()
    }

    /// Its fields
    pub fn get(&self) -> &PreviewDoc {
        self.0.as_ref().expect("a document")
    }

    /// Its text
    pub fn text(&self) -> &str {
        &self.get().text
    }
}

impl From<OwnedDoc> for Doc {
    fn from(doc: OwnedDoc) -> Self {
        Doc(Some(doc))
    }
}

impl Doc {
    /// Its spans (doc->spans)
    pub fn spans(&self) -> &[PreviewSpan] {
        &self.get().spans
    }

    /// The text of the nth span of a style (None: not as many)
    pub fn styled_text(&self, style: PreviewStyle, nth: usize) -> Option<String> {
        let s = self.spans().iter().filter(|s| s.style == style).nth(nth)?;
        Some(self.text().chars().skip(s.start as usize).take((s.end - s.start) as usize).collect())
    }
}

impl Doc {
    /// The text styled with style, joined by "|"
    pub fn styled(&self, style: PreviewStyle) -> String {
        let chars: Vec<char> = self.text().chars().collect();
        let parts: Vec<String> = self
            .spans()
            .iter()
            .filter(|s| s.style == style)
            .map(|s| chars[s.start as usize..s.end as usize].iter().collect())
            .collect();
        parts.join("|")
    }

    /// The fold point holding a character offset
    pub fn fold_at(&self, offset: std::ffi::c_int) -> Option<&PreviewFoldPoint> {
        self.get().fold_at(offset)
    }

    /// How many images it holds
    pub fn n_images(&self) -> usize {
        self.get().images.len()
    }

    /// The path of the value at a character offset
    pub fn path_at(&self, offset: std::ffi::c_int) -> Option<&str> {
        self.get().path_at(offset).map(|p| std::str::from_utf8(p).expect("UTF-8"))
    }

    /// Path of the value on the line holding text (the text must be there)
    pub fn path_of(&self, text: &str) -> Option<&str> {
        let at = self.text().find(text).expect("text in the document");
        let offset = self.text()[..at].chars().count();
        self.path_at(offset as std::ffi::c_int)
    }

    /// The fold point of an id
    pub fn fold_find(&self, id: &str) -> Option<&PreviewFoldPoint> {
        self.get().fold_find(id.as_bytes())
    }

    /// Its fold points (doc->folds)
    pub fn folds(&self) -> &[PreviewFoldPoint] {
        &self.get().folds
    }
}

/// A fold state
pub struct Fold(PreviewFold);

impl Fold {
    pub fn new(level: std::ffi::c_int) -> Self {
        Fold(PreviewFold::new(level))
    }

    pub fn toggle(&mut self, id: &str) {
        self.0.toggle(id.as_bytes());
    }

    /// The fold state, for the functions reading it
    pub fn get(&self) -> &PreviewFold {
        &self.0
    }
}

/// The fold id of a point
pub fn fold_id(p: &PreviewFoldPoint) -> Option<&str> {
    p.id.as_deref().map(|i| std::str::from_utf8(i).expect("UTF-8"))
}

impl Default for Doc {
    fn default() -> Self {
        Self::new()
    }
}

/// Reading an OwnedDoc in tests: its text as &str, its styled runs
pub trait DocRead {
    /// Its text (UTF-8)
    fn text_str(&self) -> &str;
    /// Its spans
    fn doc_spans(&self) -> &[PreviewSpan];

    /// The text of the nth span of a style (None: not as many)
    fn styled_text(&self, style: PreviewStyle, nth: usize) -> Option<String> {
        let s = self.doc_spans().iter().filter(|s| s.style == style).nth(nth)?;
        Some(self.text_str().chars().skip(s.start as usize).take((s.end - s.start) as usize).collect())
    }

    /// The text styled with style, joined by "|"
    fn styled(&self, style: PreviewStyle) -> String {
        let chars: Vec<char> = self.text_str().chars().collect();
        let parts: Vec<String> = self
            .doc_spans()
            .iter()
            .filter(|s| s.style == style)
            .map(|s| chars[s.start as usize..s.end as usize].iter().collect())
            .collect();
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
