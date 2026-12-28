//! metafile: Windows drawings, two made by LibreOffice
//! (tests/fixtures/preview/drawing.emf and .wmf), others here.

use crate::support::Suite;
use lookin::formats::metafile::{decodable, metafile_to_svg};
use lookin::formats::metafile_canvas::bitmap_pixels;

pub const SUITE: Suite = Suite {
    name: "metafile",
    display: false,
    cases: &[
        ("files", files),
        ("wmf", wmf),
        ("emf", emf),
        ("bitmaps", bitmaps),
        ("repeated", repeated),
        ("damaged", damaged),
    ],
    ..Suite::BASE
};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("tests/fixtures/preview/{name}")).unwrap()
}

fn svg(data: &[u8]) -> String {
    String::from_utf8(metafile_to_svg(data, 1.0).unwrap()).unwrap()
}

fn files() {
    for name in ["drawing.emf", "drawing.wmf"] {
        let s = svg(&fixture(name));
        for part in ["#ff0000", "#0000ff", "#00aa00", "#ffaa00", "#aa00aa", ">Héllo</text>", "DejaVu Sans"] {
            assert!(s.contains(part), "{part} in {s}");
        }
        // Twice as large, the same drawing
        let twice = String::from_utf8(metafile_to_svg(&fixture(name), 2.0).unwrap()).unwrap();
        assert_eq!(s.lines().skip(1).collect::<Vec<_>>(), twice.lines().skip(1).collect::<Vec<_>>());
        assert_ne!(s.lines().next(), twice.lines().next());
        assert!(decodable(b"", fixture(name)).unwrap().starts_with(b"<svg"));
    }
    assert_eq!(decodable(b"a.png", b"abc".to_vec()).unwrap(), b"abc");
    assert!(decodable(b"a.EMF", b"abc".to_vec()).is_none());
}

/// A WMF of 100 x 100 units, an inch wide: its records (function, words)
fn wmf_of(records: &[(u16, &[i16])]) -> Vec<u8> {
    let words = |w: &[i16]| w.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let mut d = b"\xD7\xCD\xC6\x9A\0\0".to_vec();
    d.extend(words(&[0, 0, 100, 100, 100, 0, 0, 0]));
    d.extend(words(&[1, 9, 0x300, 0, 0, 0, 0, 0, 0]));
    for (kind, args) in records {
        d.extend((args.len() as u32 + 3).to_le_bytes());
        d.extend(kind.to_le_bytes());
        d.extend(words(args));
    }
    d.extend(words(&[3, 0, 0]));
    d
}

const EXTENT: (u16, &[i16]) = (0x020C, &[100, 100]);

fn wmf() {
    let s = svg(&wmf_of(&[
        EXTENT,
        (0x02FA, &[0, 3, 0, 0x00ff, 0]), // tool 0: a red pen, 3 wide
        (0x02FC, &[0, 0, 0x00ff, 0]),    // tool 1: a blue brush
        (0x012D, &[0]),
        (0x001E, &[]),
        (0x012D, &[1]),
        (0x041B, &[40, 30, 20, 10]), // the box (10, 20) (30, 40)
        (0x0127, &[-1]),             // the white brush again
        (0x01F0, &[1]),
        (0x02FC, &[1, 0, 0, 0]), // takes the number 1: no brush
        (0x0418, &[40, 30, 20, 10]),
        (0x012D, &[1]),
        (0x0214, &[5, 6]),
        (0x0213, &[7, 8]),
        (0x0817, &[50, 0, 50, 100, 100, 100, 0, 0]), // the upper half
        (0x0521, &[2, 0x4241, 60, 50]),
    ]));
    let lines: Vec<&str> = s.lines().collect();
    assert!(lines[0].contains("width=\"96\" height=\"96\" viewBox=\"0 0 100 100\""), "{s}");
    assert!(
        lines[1].contains("d=\"M10 20L30 20L30 40L10 40Z\" fill=\"#0000ff\"")
            && lines[1].contains("stroke=\"#ff0000\" stroke-width=\"3\""),
        "{s}"
    );
    assert!(lines[2].contains("fill=\"#ffffff\"") && lines[2].contains("M30 30C"), "{s}");
    assert!(lines[3].contains("d=\"M6 5L8 7\" fill=\"none\""), "{s}");
    assert!(lines[4].starts_with("<path d=\"M100 50C100 22.39 77.61 0 50 0C22.39 0 0 22.39 0 50\""), "{s}");
    assert!(lines[5].contains("<text x=\"50\"") && lines[5].ends_with(">AB</text>"), "{s}");
}

/// An EMF of one screen dot a unit: its records
fn emf_of(records: &[(u32, &[u8])]) -> Vec<u8> {
    let ints = |v: &[i32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    // The bounds, no frame, the signature, then the size of the screen
    let mut d = ints(&[1, 88, 0, 0, 99, 49, 0, 0, 0, 0]);
    d.extend(b" EMF");
    d.extend(ints(&[0x10000, 0, 0, 0, 0, 0, 0, 1000, 1000, 100, 100]));
    for (kind, args) in records {
        d.extend(ints(&[*kind as i32, args.len() as i32 + 8]));
        d.extend(*args);
    }
    d.extend(ints(&[14, 20, 0, 0, 20]));
    d
}

fn emf() {
    let ints = |v: &[i32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    // A picture of 2 x 1 points, red and blue
    let head = [ints(&[40, 2, 1]), vec![1, 0, 24, 0], ints(&[0, 8, 0, 0, 0, 0])].concat();
    let bits = [0, 0, 255, 255, 0, 0, 0, 0];
    let bitmap =
        [ints(&[0, 0, 0, 0, 5, 6, 0, 0, 2, 1, 80, 40, 120, 8, 0, 0xCC0020, 20, 10]), head, bits.to_vec()].concat();
    let world = [1f32, 0.0, 0.0, 1.0, 10.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let s = svg(&emf_of(&[
        (39, &ints(&[1, 0, 0x0000ff, 0])),
        (37, &ints(&[1])),
        (37, &ints(&[0x8000_0008u32 as i32])), // no pen
        (59, &[]),
        (27, &ints(&[1, 2])),
        (54, &ints(&[3, 4])),
        (54, &ints(&[5, 2])),
        (61, &[]),
        (60, &[]),
        (62, &[0; 16]),
        (35, &world),
        (86, &[ints(&[0, 0, 0, 0, 3]), [1i16, 1, 2, 2, 3, 1].iter().flat_map(|v| v.to_le_bytes()).collect()].concat()),
        (81, &bitmap),
    ]));
    let lines: Vec<&str> = s.lines().collect();
    assert!(lines[0].contains("viewBox=\"0 0 100 50\""), "{s}");
    assert!(lines[1].contains("d=\"M1 2L3 4L5 2Z\" fill=\"#ff0000\"") && !lines[1].contains("stroke"), "{s}");
    assert!(lines[2].contains("d=\"M11 1L12 2L13 1Z\""), "{s}");
    assert!(
        lines[3].starts_with("<image x=\"15\" y=\"6\" width=\"20\" height=\"10\"")
            && lines[3].contains("png;base64,iVBOR"),
        "{s}"
    );
    // Nothing drawn: no picture
    assert!(metafile_to_svg(&emf_of(&[]), 1.0).is_none());
}

/// A header of 40 bytes, then the masks or the colours
fn dib(w: i32, h: i32, depth: u16, compression: u32, more: &[u32]) -> Vec<u8> {
    let mut d: Vec<u8> = [40, w, h].iter().flat_map(|v| v.to_le_bytes()).collect();
    d.extend([1, depth].iter().flat_map(|v| v.to_le_bytes()));
    d.extend([compression, 0, 0, 0, 0, 0].iter().chain(more).flat_map(|v| v.to_le_bytes()));
    d
}

fn bitmaps() {
    const RED: [u8; 3] = [255, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    let colors = [0xff_0000, 0x00_00ff]; // red then blue, as numbers
    let read = |header: &[u8], bits: &[u8]| bitmap_pixels(header, bits).map(|b| b.2);
    let red_blue = Some([RED, BLUE].concat());
    assert_eq!(read(&dib(2, 1, 1, 0, &colors), &[0b0100_0000, 0, 0, 0]), red_blue);
    assert_eq!(read(&dib(2, 1, 4, 0, &colors), &[0x01, 0, 0, 0]), red_blue);
    assert_eq!(read(&dib(2, 1, 8, 0, &colors), &[0, 1, 0, 0]), red_blue);
    assert_eq!(read(&dib(2, 1, 16, 0, &[]), &[0, 0x7c, 0x1f, 0]), red_blue);
    assert_eq!(read(&dib(2, 1, 16, 3, &[0xf800, 0x7e0, 0x1f]), &[0, 0xf8, 0x1f, 0]), red_blue);
    assert_eq!(read(&dib(2, 1, 24, 0, &[]), &[0, 0, 255, 255, 0, 0, 0, 0]), red_blue);
    assert_eq!(read(&dib(2, 1, 32, 0, &[]), &[0, 0, 255, 0, 255, 0, 0, 0]), red_blue);
    // Rows from the bottom, or from the top; colours of 3 bytes
    let rows = [0, 0, 0, 0, 1, 0, 0, 0];
    assert_eq!(read(&dib(1, 2, 8, 0, &colors), &rows), Some([BLUE, RED].concat()));
    assert_eq!(read(&dib(1, -2, 8, 0, &colors), &rows), red_blue);
    let old = [12, 0, 0, 0, 2, 0, 1, 0, 1, 0, 8, 0, 0, 0, 255, 255, 0, 0];
    assert_eq!(read(&old, &[0, 1, 0, 0]), red_blue);
    // Compressed, cut, without its colours, of no size or a huge one
    assert_eq!(read(&dib(2, 1, 8, 1, &colors), &[0; 8]), None);
    assert_eq!(read(&dib(2, 1, 24, 0, &[]), &[0; 7]), None);
    assert_eq!(read(&dib(2, 1, 8, 0, &[]), &[0, 9, 0, 0]), Some(vec![0; 6]));
    for (w, h) in [(0, 1), (-1, 1), (1, 0), (i32::MAX, i32::MAX), (1, i32::MIN)] {
        assert_eq!(read(&dib(w, h, 24, 0, &[]), &[0; 8]), None);
    }
}

/// A large bitmap drawn again and again: only the first times
fn repeated() {
    const SIDE: i32 = 5000;
    let ints = |v: &[i32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let header = dib(SIDE, SIDE, 1, 0, &[0, 0xff_ffff]);
    let bits = vec![0u8; (SIDE as usize).div_ceil(32) * 4 * SIDE as usize];
    // EMR_STRETCHDIBITS: the box, where the header and the points are
    let (at, len) = (80, header.len() as i32);
    let mut args = ints(&[0, 0, 9, 9, 0, 0, 0, 0, SIDE, SIDE, at, len, at + len, bits.len() as i32, 0, 0xcc0020, 9, 9]);
    args.extend(&header);
    args.extend(&bits);
    let record: (u32, &[u8]) = (81, &args);
    let drawn = |n: usize| svg(&emf_of(&vec![record; n])).matches("<image ").count();
    assert_eq!((drawn(1), drawn(12)), (1, 4));
}

fn damaged() {
    assert!(metafile_to_svg(b"", 1.0).is_none());
    for data in
        [fixture("drawing.emf"), wmf_of(&[EXTENT, (0x041B, &[4, 3, 2, 1]), (0x0538, &[2, 3, 3, 1, 1, 2, 2, 3, 1])])]
    {
        for at in 0..data.len() {
            let mut bad = data.clone();
            bad[at] ^= 0xff;
            let _ = metafile_to_svg(&data[..at], 1.0);
            let _ = metafile_to_svg(&bad, 1.0);
        }
    }
}
