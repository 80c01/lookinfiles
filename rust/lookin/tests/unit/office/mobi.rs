//! mobi: Kindle and PalmDoc e-books.

use crate::support::Suite;
use lookin::office::mobi::{mobi_to_html, palmdoc_unpack};

pub const SUITE: Suite = Suite {
    name: "mobi",
    display: false,
    cases: &[
        ("unpack", unpack),
        ("book", book),
        ("huffman", huffman),
        ("empty_words", empty_words),
        ("damaged", damaged),
    ],
    ..Suite::BASE
};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

fn put(d: &mut [u8], at: usize, v: &[u8]) {
    d[at..at + v.len()].copy_from_slice(v);
}

fn database(records: &[Vec<u8>]) -> Vec<u8> {
    let mut d = vec![0; 78 + records.len() * 8 + 2];
    put(&mut d, 0, b"Palm_name");
    put(&mut d, 60, b"BOOKMOBI");
    put(&mut d, 76, &(records.len() as u16).to_be_bytes());
    let mut at = d.len();
    for (i, r) in records.iter().enumerate() {
        put(&mut d, 78 + i * 8, &(at as u32).to_be_bytes());
        at += r.len();
    }
    [d, records.concat()].concat()
}

/// The first record: the packing, the text records, the first picture, the
/// flags of what follows the text, the HUFF records
fn header(packing: u16, n: u16, picture: u32, flags: u16, huff: (u32, u32), locked: u16) -> Vec<u8> {
    let mut h = vec![0; 16 + 232];
    put(&mut h, 0, &packing.to_be_bytes());
    put(&mut h, 8, &n.to_be_bytes());
    put(&mut h, 12, &locked.to_be_bytes());
    put(&mut h, 16, b"MOBI");
    put(&mut h, 20, &232u32.to_be_bytes());
    put(&mut h, 28, &65001u32.to_be_bytes());
    put(&mut h, 108, &picture.to_be_bytes());
    put(&mut h, 112, &huff.0.to_be_bytes());
    put(&mut h, 116, &huff.1.to_be_bytes());
    put(&mut h, 128, &0x40u32.to_be_bytes());
    put(&mut h, 242, &flags.to_be_bytes());
    let mut exth = Vec::new();
    for (kind, value) in [(100u32, "Ann Writer".as_bytes()), (503, "Café".as_bytes()), (201, &[0, 0, 0, 0])] {
        exth.extend(kind.to_be_bytes());
        exth.extend((value.len() as u32 + 8).to_be_bytes());
        exth.extend(value);
    }
    h.extend(b"EXTH");
    h.extend((exth.len() as u32 + 12).to_be_bytes());
    h.extend(3u32.to_be_bytes());
    [h, exth].concat()
}

fn html(data: &[u8]) -> String {
    String::from_utf8(mobi_to_html(data, 1 << 20).unwrap().0).unwrap()
}

fn unpack() {
    assert_eq!(palmdoc_unpack(b"abc\x80\x18"), b"abcabc"); // 3 back, 3 long
    assert_eq!(palmdoc_unpack(&[2, 0xff, 0xfe, b'x', 0xe1]), [0xff, 0xfe, b'x', b' ', b'a']);
    assert_eq!(palmdoc_unpack(b"a\xbf\xff"), b"a"); // from before the start
}

fn book() {
    // Two bytes after the text: a size of 2, by the flag 2
    let text = [&b"<p>Hi <b>you</b></p><img recindex=\"00001\"><mbp:pagebreak/>\xc3"[..], b"z\x82"].concat();
    let next = [&b"\xa9 <img src=\"kindle:embed:0001?mime=image/png\"/><img recindex=\"9\">"[..], b"z\x82"].concat();
    let d = database(&[header(1, 2, 3, 2, (0, 0), 0), text, next, PNG.to_vec()]);
    let (h, info) = mobi_to_html(&d, 1 << 20).unwrap();
    let h = String::from_utf8(h).unwrap();
    assert_eq!((info.title.as_str(), info.authors.as_slice()), ("Café", &["Ann Writer".to_owned()][..]));
    assert!(h.starts_with("<h1>Café</h1>\n<p><em>Ann Writer</em></p>\n<p><img src=\"data:image/png;base64,"), "{h}");
    // (a character over two records)
    assert!(h.contains("<p>Hi <b>you</b></p><img src=\"data:image/png") && h.contains("<hr>é <img src=\"data:"), "{h}");
    assert_eq!(h.matches("<img").count(), 3); // the ninth picture is missing
                                              // Protected: its title only
    let h = html(&database(&[header(2, 1, 9, 0, (0, 0), 2), b"secret".to_vec()]));
    assert!(h.contains("Café") && h.contains("DRM") && !h.contains("secret"));
    // PalmDoc without the header of Mobipocket: a plain text
    let h = html(&database(&[
        [&[0u8, 1, 0, 0, 0, 0, 0, 9, 0, 1, 16, 0, 0, 0, 0, 0][..], &[0; 4]].concat(),
        b"a <b\nc".to_vec(),
    ]));
    assert_eq!(h, "<h1>Palm_name</h1>\n<p>a &lt;b</p>\n<p>c</p>\n");
}

/// Codes of 8 bits: 255 - n for the word n; the word 2 is made of the others
fn huffman() {
    let mut huff = b"HUFF\0\0\0\x18".to_vec();
    huff.extend(24u32.to_be_bytes());
    huff.extend((24 + 1024u32).to_be_bytes());
    huff.resize(24, 0);
    (0..256).for_each(|_| huff.extend(((255u32 << 8) | 0x80 | 8).to_be_bytes()));
    huff.extend([0; 256]);
    let mut cdic = b"CDIC\0\0\0\x10".to_vec();
    cdic.extend(3u32.to_be_bytes());
    cdic.extend(2u32.to_be_bytes());
    let words: [(u16, &[u8]); 3] = [(0x8003, b"<p>"), (0x8002, b"Hi"), (0x0002, &[255, 254])];
    let mut at = 6u16;
    for (_, w) in &words {
        cdic.extend(at.to_be_bytes());
        at += 2 + w.len() as u16;
    }
    for (head, w) in &words {
        cdic.extend(head.to_be_bytes());
        cdic.extend(*w);
    }
    let d = database(&[header(17480, 1, 9, 0, (2, 2), 0), vec![253, 254], huff, cdic]);
    assert!(html(&d).ends_with("<p>HiHi"), "{}", html(&d));
}

/// Words that hold one another and never give a text
fn empty_words() {
    let mut huff = b"HUFF\0\0\0\x18".to_vec();
    huff.extend([24u32, 24 + 1024, 0, 0].iter().flat_map(|v| v.to_be_bytes()));
    huff.extend([0x81u8; 1024].chunks(4).flat_map(|_| [0, 0, 1, 0x81])); // codes of a bit
    huff.extend([0; 256]);
    // Two words, both packed: sixteen codes, those of these words
    let mut cdic = b"CDIC\0\0\0\x10\0\0\0\x02\0\0\0\x01".to_vec();
    cdic.extend([0, 4, 0, 8, 0, 2, 0x55, 0x55, 0, 2, 0x55, 0x55]);
    let d = database(&[header(17480, 1, 9, 0, (2, 2), 0), vec![0x55; 64], huff, cdic]);
    let start = std::time::Instant::now();
    let _ = mobi_to_html(&d, 1000);
    assert!(start.elapsed().as_secs() < 20);
}

fn damaged() {
    let d = database(&[header(2, 1, 2, 3, (1, 2), 0), b"abc\x80\x18\x82".to_vec(), PNG.to_vec()]);
    let h = database(&[header(17480, 1, 9, 0, (2, 2), 0), vec![253, 254], b"HUFF".to_vec(), b"CDIC".to_vec()]);
    assert!(mobi_to_html(b"", 100).is_err() && mobi_to_html(&h, 100).is_err());
    for d in [d, h] {
        for at in 0..d.len() {
            let mut bad = d.clone();
            bad[at] ^= 0xff;
            let _ = mobi_to_html(&d[..at], 1000);
            let _ = mobi_to_html(&bad, 1000);
        }
    }
}
