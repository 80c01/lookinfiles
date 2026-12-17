//! epub: EPUB e-books to HTML.

use crate::support::{borrowed, owned, Suite};
use glib::ffi::{g_error_free, GError};
use lookin::office::epub::{epub_file_to_html, epub_info_clear, EpubInfo};
use std::ffi::{c_char, c_uint, c_void, CStr};

pub const SUITE: Suite = Suite {
    name: "epub",
    display: false,
    cases: &[("book", book), ("first_chapters_only", first_chapters_only), ("not_an_epub", not_an_epub)],
    ..Suite::BASE
};

/// EpubInfo of src/office/epub.h (its Rust fields are private)
#[repr(C)]
struct Info {
    title: *mut c_char,
    author: *mut c_char,
    n_chapters: c_uint,
}

fn to_html(path: &CStr, max_text: usize, info: Option<&mut Info>, error: Option<&mut *mut GError>) -> Option<String> {
    let i = info.map_or(std::ptr::null_mut(), |i| i as *mut Info as *mut EpubInfo);
    let e = error.map_or(std::ptr::null_mut(), |e| e as *mut *mut GError as *mut *mut c_void);
    // SAFETY: a C string; i is NULL or an EpubInfo, e NULL or a GError* to fill
    unsafe { owned(epub_file_to_html(path.as_ptr(), max_text, i, e)) }
}

fn book() {
    let mut info = Info { title: std::ptr::null_mut(), author: std::ptr::null_mut(), n_chapters: 0 };
    let mut error: *mut GError = std::ptr::null_mut();
    let html = to_html(c"tests/fixtures/preview/story.epub", 100000, Some(&mut info), Some(&mut error));
    assert!(error.is_null());
    // SAFETY: strings the info keeps
    unsafe {
        assert_eq!(borrowed(info.title), Some("The Lighthouse Keeper"));
        assert_eq!(borrowed(info.author), Some("Grace Hopper"));
    }
    assert_eq!(info.n_chapters, 2);
    let html = html.unwrap();
    assert!(html.contains("<title>The Lighthouse Keeper</title><meta name=\"author\" content=\"Grace Hopper\">"));
    // Cover first, then metadata, contents, chapters in order
    let cover = html.find("<p><img src=\"data:image/png;base64,");
    let contents = html.find(
        "<h2>Contents</h2>\n<ul>\n<li>Chapter 1. The storm</li>\n<li>&#160;&#160;&#160;&#160;The light</li>\n<li>Chapter 2. Morning</li>",
    );
    let ch1 = html.find("<h1>Chapter 1. The storm</h1>");
    let ch2 = html.find("<h1>Chapter 2. Morning</h1>");
    assert!(cover.is_some() && contents.is_some() && ch1.is_some() && ch2.is_some());
    assert!(cover < contents && contents < ch1 && ch1 < ch2);
    assert!(html.contains("<b>Publisher:</b> Lookin Press"));
    // Chapter images are embedded
    assert!(!html.contains("../images/fig.png"));
    // SAFETY: the info filled above
    unsafe { epub_info_clear(&mut info as *mut Info as *mut EpubInfo) };
}

fn first_chapters_only() {
    let html = to_html(c"tests/fixtures/preview/story.epub", 10, None, None).unwrap();
    assert!(html.contains("Chapter 1. The storm</h1>"));
    assert!(!html.contains("Calm returned"));
    assert!(html.contains("Only the first chapters are shown."));
}

fn not_an_epub() {
    let mut error: *mut GError = std::ptr::null_mut();
    assert!(to_html(c"tests/fixtures/preview/sample.zip", 100, None, Some(&mut error)).is_none());
    assert!(!error.is_null());
    // SAFETY: the error set
    unsafe { g_error_free(error) };
}
