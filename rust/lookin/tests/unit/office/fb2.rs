//! fb2: FictionBook e-books.

use crate::support::zip_builder::ZipBuilder;
use crate::support::{tmp_dir, Suite};
use lookin::office::fb2::{fb2_file_to_html, fb2_to_html};

pub const SUITE: Suite = Suite {
    name: "fb2",
    display: false,
    cases: &[("book", book), ("encoding", encoding), ("nested", nested), ("damaged", damaged)],
    ..Suite::BASE
};

const FIXTURE: &str = "tests/fixtures/preview/tale.fb2";

fn html(data: &[u8]) -> String {
    String::from_utf8(fb2_to_html(data, 1 << 20).unwrap()).unwrap()
}

fn book() {
    let data = std::fs::read(FIXTURE).unwrap();
    let h = html(&data);
    assert!(
        h.starts_with(
            "<h1>A Tale &amp; more</h1>\n<p><em>Ann B. Writer</em></p>\n<p><img src=\"data:image/png;base64,iVBOR"
        ),
        "{h}"
    );
    for part in [
        "<p>What it tells.</p>",
        "<h2>Chapter 1<br>The start</h2>",
        "<p>Once <em>upon</em> a <strong>time</strong>.</p>",
        "<h3>Inside</h3>",
        "<p>First line<br>Second line<br></p>",
        "<p><em>— A poet</em></p>",
    ] {
        assert!(h.contains(part), "{part} in {h}");
    }
    assert!(!h.contains("Translator"));
    // In a ZIP archive
    let dir = tmp_dir("fb2-XXXXXX");
    let path = dir.join("tale.fb2.zip");
    let mut zip = ZipBuilder::new(false);
    zip.add_full("tale.FB2", &data, true, 0);
    std::fs::write(&path, zip.finish_vec()).unwrap();
    assert_eq!(fb2_file_to_html(path.to_str().unwrap().as_bytes(), 1 << 20).unwrap(), h.as_bytes());
    std::fs::remove_dir_all(dir).unwrap();
}

fn encoding() {
    let mut data =
        b"<?xml version=\"1.0\" encoding=\"windows-1251\"?><FictionBook><description><title-info><book-title>".to_vec();
    data.extend([0xcc, 0xe8, 0xf0]); // "Mir"
    data.extend(b"</book-title></title-info></description><body><p>x</p></body></FictionBook>");
    assert!(html(&data).starts_with("<h1>\u{41c}\u{438}\u{440}</h1>"));
}

/// Sections inside one another without end: read up to some depth
fn nested() {
    let data = ["<FictionBook><body><p>Start</p>", &"<section>".repeat(200_000)].concat();
    let start = std::time::Instant::now();
    assert!(html(data.as_bytes()).contains("Start"));
    assert!(start.elapsed().as_secs() < 5);
}

fn damaged() {
    assert!(fb2_to_html(b"", 100).is_err());
    assert!(fb2_to_html(b"<a>", 100).is_err());
    let data = std::fs::read(FIXTURE).unwrap();
    for at in 0..data.len() {
        let _ = fb2_to_html(&data[..at], 100);
    }
    // Cut in its text: what it has
    let at = String::from_utf8_lossy(&data).find("Inside").unwrap();
    assert!(html(&data[..at]).contains("Once"));
}
