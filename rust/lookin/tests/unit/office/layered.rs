//! layered: Photoshop, Krita, OpenRaster and iWork files.

use crate::support::zip_builder::ZipBuilder;
use crate::support::{tmp_dir, Suite};
use lookin::formats::byte_source::ByteSource;
use lookin::office::layered::{layered_append, psd_info, psd_picture, Layer};
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "layered",
    display: false,
    cases: &[("psd", psd), ("modes", modes), ("archives", archives), ("damaged", damaged)],
    ..Suite::BASE
};

const FIXTURE: &str = "tests/fixtures/preview/badge.psd";

/// A flat file: its header, then the planes, not packed
fn flat(mode: u16, depth: u16, channels: u16, w: u32, h: u32, colours: &[u8], planes: &[u8]) -> Vec<u8> {
    let mut d = b"8BPS\0\x01\0\0\0\0\0\0".to_vec();
    d.extend(channels.to_be_bytes());
    d.extend(h.to_be_bytes());
    d.extend(w.to_be_bytes());
    d.extend(depth.to_be_bytes());
    d.extend(mode.to_be_bytes());
    d.extend((colours.len() as u32).to_be_bytes());
    d.extend(colours);
    d.extend([0; 8]); // no resources, no layers
    d.extend([0, 0]);
    d.extend(planes);
    d
}

/// The points of the picture, 0xAARRGGBB
fn points(data: &[u8], max_width: i32) -> Vec<u32> {
    let mut src = ByteSource::from_bytes(data);
    let info = psd_info(&mut src).unwrap();
    let p = psd_picture(&mut src, &info, max_width, None).unwrap();
    p.data.chunks_exact(4).map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]])).collect()
}

fn psd() {
    let data = std::fs::read(FIXTURE).unwrap();
    let mut src = ByteSource::from_bytes(&data);
    let info = psd_info(&mut src).unwrap();
    assert_eq!((info.width, info.height, info.channels, info.depth, info.mode), (40, 30, 3, 8, 3));
    let layer = |name: &str, visible, depth| Layer { name: name.into(), visible, depth };
    assert_eq!(info.layers, [layer("Shapes", true, 0), layer("Café", false, 1), layer("Background", true, 0)]);
    let p = points(&data, 100);
    assert_eq!((p.len(), p[0], p[40 * 15 + 20]), (1200, 0xffff_0000, 0xff00_00ff)); // red, blue inside
    assert_eq!(points(&data, 20).len(), 300); // one point out of two
    let mut doc = OwnedDoc::new();
    layered_append(&mut doc.writer(), FIXTURE.as_bytes(), 1.0, None).unwrap();
    let doc = doc.into_inner();
    assert_eq!(doc.images.len(), 1);
    for part in ["40 × 30", "RGB · 8 bits per channel", "Layers (3)", "Café (hidden)"] {
        assert!(doc.text.contains(part), "{part} in {}", doc.text);
    }
}

fn modes() {
    assert_eq!(points(&flat(1, 8, 1, 2, 1, &[], &[0, 128]), 9), [0xff00_0000, 0xff80_8080]);
    assert_eq!(points(&flat(1, 16, 1, 2, 1, &[], &[255, 255, 128, 3]), 9), [0xffff_ffff, 0xff80_8080]);
    assert_eq!(points(&flat(0, 1, 1, 9, 1, &[], &[0b0100_0000, 0]), 9)[..3], [0xffff_ffff, 0xff00_0000, 0xffff_ffff]);
    // Transparent: premultiplied; no ink, then black
    assert_eq!(points(&flat(3, 8, 4, 1, 1, &[], &[255, 0, 0, 128]), 9), [0x8080_0000]);
    assert_eq!(
        points(&flat(4, 8, 4, 2, 1, &[], &[255, 255, 255, 255, 255, 255, 255, 0]), 9),
        [0xffff_ffff, 0xff00_0000]
    );
    let mut colours = vec![0; 768];
    (colours[7], colours[256 + 7], colours[512 + 7]) = (1, 2, 3);
    assert_eq!(points(&flat(2, 8, 1, 1, 1, &colours, &[7]), 9), [0xff01_0203]);
    let white = points(&flat(9, 8, 3, 1, 1, &[], &[255, 128, 128]), 9)[0];
    assert!((white & 0xff) > 250 && ((white >> 16) & 0xff) > 250, "{white:x}");
    assert_eq!(points(&flat(1, 32, 1, 1, 1, &[], &1f32.to_be_bytes()), 9), [0xffff_ffff]);
}

fn archives() {
    let dir = tmp_dir("layered-XXXXXX");
    let png = std::fs::read("tests/fixtures/preview/comic.cbz").unwrap();
    let png = lookin::formats::zip_reader::ZipReader::from_bytes(&gtk4::glib::Bytes::from(&png)).unwrap();
    let png = png.read(b"page1.png", 1 << 20).unwrap();
    let show = |name: &str, parts: &[(&str, &[u8])]| {
        let mut zip = ZipBuilder::new(false);
        parts.iter().for_each(|(n, d)| zip.add_full(n, d, false, 0));
        let path = dir.join(name);
        std::fs::write(&path, zip.finish_vec()).unwrap();
        let mut doc = OwnedDoc::new();
        let shown = layered_append(&mut doc.writer(), path.to_str().unwrap().as_bytes(), 1.0, None);
        shown.map(|()| doc.into_inner())
    };
    let main = br#"<DOC><IMAGE width="60" height="90"><layers><layer name="Group" nodetype="grouplayer" visible="1"><layers>
<layer name="Ink" nodetype="paintlayer" visible="0"/></layers></layer><layer name="Paper" nodetype="paintlayer"/></layers></IMAGE></DOC>"#;
    let doc = show("a.kra", &[("mergedimage.png", &png), ("maindoc.xml", main)]).unwrap();
    assert_eq!((doc.images.len(), doc.images[0].width), (1, 60));
    assert!(doc.text.contains("60 × 90") && doc.text.contains("    Ink (hidden)\n"), "{}", doc.text);
    let paper = doc.text.lines().find(|l| l.contains("Paper")).unwrap();
    assert!(!paper.contains("    Paper"), "{paper:?}"); // out of the group
    let doc = show(
        "b.ora",
        &[("mergedimage.png", &png), ("stack.xml", br#"<image w="6" h="9"><stack><layer name="L"/></stack></image>"#)],
    );
    assert!(doc.unwrap().text.contains("6 × 9"));
    assert_eq!(show("c.pages", &[("preview.jpg", &png), ("Index.zip", b"")]).unwrap().images.len(), 1);
    assert!(show("d.pages", &[("Index.zip", b"")]).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

fn damaged() {
    let data = std::fs::read(FIXTURE).unwrap();
    for n in 0..data.len().min(900) {
        let mut src = ByteSource::from_bytes(&data[..n]);
        if let Ok(info) = psd_info(&mut src) {
            let _ = psd_picture(&mut src, &info, 100, None);
        }
        let mut bad = data.clone();
        bad[n] ^= 0xff;
        let mut src = ByteSource::from_bytes(&bad);
        if let Ok(info) = psd_info(&mut src) {
            let _ = psd_picture(&mut src, &info, 100, None);
        }
    }
    // Sides that no memory holds: refused, not reserved
    let huge = flat(3, 8, 3, 300_000, 300_000, &[], &[0; 10]);
    let mut src = ByteSource::from_bytes(&huge);
    let info = psd_info(&mut src).unwrap();
    let _ = psd_picture(&mut src, &info, 100, None);
    assert!(psd_info(&mut ByteSource::from_bytes(&flat(3, 8, 3, 300_001, 1, &[], &[]))).is_err());
}
