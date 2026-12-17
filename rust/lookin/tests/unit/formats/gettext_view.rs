//! gettext_view: .po and .mo catalogs.

use crate::support::garray::items;
use crate::support::preview_doc::Doc;
use crate::support::{borrowed, cstr, owned, Suite};
use glib::ffi::GError;
use lookin::formats::gettext_view::{
    gettext_catalog_free, gettext_header_field, gettext_parse_mo, gettext_parse_po, gettext_view_append, GettextCatalog, GettextMessage,
};
use std::ffi::c_void;

pub const SUITE: Suite = Suite { name: "gettext_view", display: false, cases: &[("po", po), ("mo", mo)], ..Suite::BASE };

/// A catalog, freed with it
struct Catalog(*mut GettextCatalog);

impl Drop for Catalog {
    fn drop(&mut self) {
        // SAFETY: a catalog of a parse, freed once
        unsafe { gettext_catalog_free(self.0) };
    }
}

impl Catalog {
    fn messages(&self) -> &[GettextMessage] {
        // SAFETY: a live catalog: a GArray of GettextMessage
        unsafe { items((*self.0).messages.cast()) }
    }
    fn message(&self, i: usize) -> &GettextMessage {
        &self.messages()[i]
    }
    fn header_field(&self, field: &str) -> Option<String> {
        let f = cstr(field);
        // SAFETY: a live catalog, a C string; the result is handed over
        unsafe { owned(gettext_header_field(self.0, f.as_ptr())) }
    }
}

fn s<'a>(p: *mut std::ffi::c_char) -> Option<&'a str> {
    // SAFETY: NULL or a string of a live catalog
    unsafe { borrowed(p) }
}

fn err_ptr(e: &mut *mut GError) -> *mut *mut c_void {
    e as *mut *mut GError as *mut *mut c_void
}

fn po() {
    let text = std::fs::read("tests/fixtures/preview/fr.po").unwrap();
    let mut error: *mut GError = std::ptr::null_mut();
    // SAFETY: text holds len bytes
    let c = Catalog(unsafe { gettext_parse_po(text.as_ptr().cast(), text.len(), err_ptr(&mut error)) });
    assert!(error.is_null());
    assert_eq!(c.messages().len(), 5);
    assert_eq!(s(c.message(0).id), Some("Open"));
    assert_eq!(s(c.message(0).translation), Some("Ouvrir"));
    assert_eq!(s(c.message(1).context), Some("menu"));
    assert_eq!(s(c.message(1).translation), Some("Fichier"));
    assert!(c.message(2).fuzzy != 0);
    assert!(c.message(3).fuzzy == 0);
    assert_eq!(s(c.message(3).plural), Some("%d files"));
    assert_eq!(s(c.message(3).translation), Some("%d fichier"));
    assert_eq!(s(c.message(4).id), Some("A long message on two lines"));
    assert_eq!(s(c.message(4).translation), Some(""));
    assert_eq!(c.header_field("Language").as_deref(), Some("fr"));
    let doc = Doc::new();
    // SAFETY: a live document and catalog
    unsafe { gettext_view_append(doc.ptr(), c.0) };
    assert!(doc.text().contains("Translator     Ada Lovelace <ada@example.org>"));
    assert!(doc.text().contains("3 translated, 1 fuzzy, 1 untranslated"));
    assert!(doc.text().contains("File [menu]"));
    assert!(doc.text().contains("Aperçu (fuzzy)"));
}

fn mo() {
    let data = std::fs::read("tests/fixtures/preview/fr.mo").unwrap();
    let mut error: *mut GError = std::ptr::null_mut();
    // SAFETY: data holds len bytes
    let c = Catalog(unsafe { gettext_parse_mo(data.as_ptr(), data.len(), err_ptr(&mut error)) });
    assert!(error.is_null());
    assert_eq!(c.messages().len(), 3);
    assert_eq!(s(c.message(0).id), Some("%d file"));
    assert_eq!(s(c.message(0).plural), Some("%d files"));
    assert_eq!(s(c.message(0).translation), Some("%d fichier"));
    assert_eq!(s(c.message(2).context), Some("menu"));
    assert_eq!(c.header_field("Plural-Forms").as_deref(), Some("nplurals=2; plural=(n > 1);"));
    // SAFETY: 4 bytes
    assert!(unsafe { gettext_parse_mo(b"nope".as_ptr(), 4, std::ptr::null_mut()) }.is_null());
    // Truncated tables stop early
    // SAFETY: data holds more than 40 bytes
    let cut = Catalog(unsafe { gettext_parse_mo(data.as_ptr(), 40, std::ptr::null_mut()) });
    assert_eq!(cut.messages().len(), 0);
}
