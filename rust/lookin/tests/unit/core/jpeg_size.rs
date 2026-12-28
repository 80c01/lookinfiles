//! The size of the pictures refused before they are decoded

use crate::support::{tmp_dir, Suite};
use lookin::core::jpeg_size::{jpeg_file_too_large, jpeg_too_large};

pub const SUITE: Suite =
    Suite { name: "jpeg_size", display: false, cases: &[("sizes", sizes), ("damaged", damaged)], ..Suite::BASE };

/// The start of a JPEG: a comment, padding, then its frame
fn jpeg(frame: u8, w: u16, h: u16) -> Vec<u8> {
    let mut d = vec![0xff, 0xd8, 0xff, 0xfe, 0, 6, 0xff, 0xc2, 1, 1, 0xff, 0xff, frame, 0, 17, 8];
    d.extend(h.to_be_bytes());
    d.extend(w.to_be_bytes());
    d.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    d
}

fn sizes() {
    assert!(jpeg_too_large(&jpeg(0xc2, 65500, 65500)));
    assert!(jpeg_too_large(&jpeg(0xc2, 15001, 10000)));
    assert!(!jpeg_too_large(&jpeg(0xc2, 15000, 10000)));
    assert!(!jpeg_too_large(&jpeg(0xc0, 65500, 65500))); // decoded line by line
    let file = tmp_dir("jpeg-size-XXXXXX").join("a.jpg");
    std::fs::write(&file, jpeg(0xc2, 32000, 32000)).unwrap();
    assert!(jpeg_file_too_large(&file) && !jpeg_file_too_large(&file.with_extension("no")));
}

fn damaged() {
    let whole = jpeg(0xc2, 65500, 65500);
    for at in 0..16 {
        assert!(!jpeg_too_large(&whole[..at]));
    }
    assert!(!jpeg_too_large(b"\x89PNG") && !jpeg_too_large(b"\xff\xd8\xff\xda\0\x02"));
}
