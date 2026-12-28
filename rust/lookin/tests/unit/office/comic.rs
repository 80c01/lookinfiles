//! comic: comic books, an archive of pictures.

use crate::support::Suite;
use gtk4::gdk_pixbuf::{Colorspace, Pixbuf};
use lookin::office::comic::{comic_pages, comic_preview, natural_cmp};
use std::cmp::Ordering;

pub const SUITE: Suite = Suite {
    name: "comic",
    display: false,
    cases: &[("order", order), ("pages", pages), ("not_a_comic", not_a_comic)],
    ..Suite::BASE
};

fn order() {
    let mut names = ["p10.jpg", "p2.jpg", "P1.jpg", "p02b.jpg", "p.jpg", "ch2/p1", "ch10/p1"];
    names.sort_by(|a, b| natural_cmp(a.as_bytes(), b.as_bytes()));
    assert_eq!(names, ["ch2/p1", "ch10/p1", "p.jpg", "P1.jpg", "p2.jpg", "p02b.jpg", "p10.jpg"]);
    assert_eq!(natural_cmp(b"a1", b"a1"), Ordering::Equal);
    assert_ne!(natural_cmp(b"a01", b"a1"), Ordering::Equal); // a total order
    assert_eq!(natural_cmp(b"9999999999999999999998", b"9999999999999999999999"), Ordering::Less);
}

/// A tar archive (its own reader, no library) of the files
fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, data) in files {
        let mut h = [0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..107].copy_from_slice(b"0000644");
        h[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        h[136..147].copy_from_slice(b"00000000000");
        h[148..156].copy_from_slice(b"        ");
        h[156] = b'0';
        h[257..263].copy_from_slice(b"ustar\0");
        let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
        h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        out.extend(h);
        out.extend(*data);
        out.resize(out.len().next_multiple_of(512), 0);
    }
    out.resize(out.len() + 1024, 0);
    out
}

fn write(name: &str, data: &[u8]) -> (std::path::PathBuf, Vec<u8>) {
    let path = std::env::temp_dir().join(format!("lookin-comic-{}-{name}", std::process::id()));
    std::fs::write(&path, data).unwrap();
    let bytes = path.to_str().unwrap().as_bytes().to_vec();
    (path, bytes)
}

fn pages() {
    let pix = Pixbuf::new(Colorspace::Rgb, false, 8, 20, 30).unwrap();
    pix.fill(0x1122_33ff);
    let png = pix.save_to_bufferv("png", &[]).unwrap();
    let files: [(&str, &[u8]); 6] = [
        ("p10.png", &png),
        ("p2.png", b"broken"),
        ("p1.PNG", &png),
        ("info.xml", b"<a/>"),
        (".x.png", b""),
        ("__MACOSX/p1.png", b""),
    ];
    let (path, name) = write("a.cbt", &tar(&files));
    assert_eq!(comic_pages(&name, None).unwrap(), [b"p1.PNG".to_vec(), b"p2.png".to_vec(), b"p10.png".to_vec()]);

    let page = |n: u32, zoom: f64| comic_preview(&name, b"a.cbt", n, zoom, None).unwrap().into_inner();
    let first = page(0, 0.0);
    assert_eq!((first.pages, first.paged, first.images.len()), (2, true, 1));
    assert_eq!((first.images[0].width, first.images[0].height), (20, 30));
    assert!(first.text.contains("Page 1 of 3"));
    let broken = page(1, 2.0);
    assert!(broken.images.is_empty() && broken.text.contains("cannot be decoded"), "{}", broken.text);
    assert_eq!(broken.pages, 2);
    assert!(page(99, 0.0).text.contains("Page 3 of 3"));
    std::fs::remove_file(path).unwrap();
}

fn not_a_comic() {
    let (path, name) = write("b.cbt", &tar(&[("readme.txt", b"hi")]));
    assert!(comic_preview(&name, b"b.cbt", 0, 0.0, None).is_err());
    std::fs::remove_file(path).unwrap();
    assert!(comic_preview(b"/nonexistent.cbz", b"x.cbz", 0, 0.0, None).is_err());
}
