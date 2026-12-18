//! epub: EPUB e-books to HTML.

use crate::support::Suite;
use lookin::office::epub::{epub_file_to_html, EpubInfo};

pub const SUITE: Suite = Suite {
    name: "epub",
    display: false,
    cases: &[("book", book), ("first_chapters_only", first_chapters_only), ("not_an_epub", not_an_epub)],
    ..Suite::BASE
};

fn to_html(path: &str, max_text: usize) -> Result<(String, EpubInfo), glib::Error> {
    epub_file_to_html(path.as_bytes(), max_text).map(|(h, info)| (String::from_utf8(h).unwrap(), info))
}

fn book() {
    let (html, info) = to_html("tests/fixtures/preview/story.epub", 100000).unwrap();
    assert_eq!(info.title.as_deref(), Some("The Lighthouse Keeper".as_bytes()));
    assert_eq!(info.author.as_deref(), Some("Grace Hopper".as_bytes()));
    assert_eq!(info.n_chapters, 2);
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
}

fn first_chapters_only() {
    let (html, _) = to_html("tests/fixtures/preview/story.epub", 10).unwrap();
    assert!(html.contains("Chapter 1. The storm</h1>"));
    assert!(!html.contains("Calm returned"));
    assert!(html.contains("Only the first chapters are shown."));
}

fn not_an_epub() {
    assert!(to_html("tests/fixtures/preview/sample.zip", 100).is_err());
}
