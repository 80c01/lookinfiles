//! macho_info: macOS programs, on small files built here.

use crate::support::Suite;
use lookin::formats::byte_source::ByteSource;
use lookin::formats::macho_info::macho_info_read;
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "macho_info",
    display: false,
    cases: &[("library", library), ("universal", universal), ("damaged", damaged)],
    ..Suite::BASE
};

fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// A command holding a text after its words
fn text_command(kind: u32, fixed: &[u32], text: &str) -> Vec<u8> {
    let offset = 12 + fixed.len() * 4;
    let size = (offset + text.len() + 1).next_multiple_of(8);
    let mut b = words(&[kind, size as u32, offset as u32]);
    b.extend(words(fixed));
    b.extend(text.as_bytes());
    b.resize(size, 0);
    b
}

/// An arm64 library
fn build() -> Vec<u8> {
    let strings = b"\0_open\0_hidden\0_printf\0_close\0";
    let mut commands = vec![
        text_command(0xd, &[0, 0, 0], "@rpath/libheron.dylib"),
        text_command(0xc, &[0, 0, 0], "/usr/lib/libSystem.B.dylib"),
        text_command(0x8000_001c, &[], "@loader_path"),
        words(&[0x32, 24, 1, 0x000b_0000, 0x000e_0201, 0]),
        [words(&[0x1b, 24]), (0..16).collect()].concat(),
        words(&[0x1d, 16, 0, 0]),
    ];
    let size = commands.iter().map(Vec::len).sum::<usize>() + 24;
    let table = 32 + size as u32;
    commands.push(words(&[0x2, 24, table, 4, table + 64, strings.len() as u32]));
    let mut b = words(&[0xfeed_facf, 0x0100_000c, 0, 6, commands.len() as u32, size as u32, 0, 0]);
    b.extend(commands.concat());
    // (name, type): exported, private, undefined, exported
    for (name, kind) in [(1u32, 0x0fu8), (7, 0x1e), (15, 0x01), (23, 0x0f)] {
        b.extend(name.to_le_bytes());
        b.extend([kind, 1, 0, 0]);
        b.extend([0; 8]);
    }
    b.extend(strings);
    b
}

fn library() {
    let b = build();
    let i = macho_info_read(&mut ByteSource::from_bytes(&b)).unwrap();
    assert_eq!(i.architectures, ["arm64"]);
    assert_eq!(i.type_name(), "macOS library");
    assert_eq!(i.system.as_deref(), Some("macOS 11.0"));
    assert_eq!(i.sdk.as_deref(), Some("14.2.1"));
    assert_eq!(i.install_name.as_deref(), Some(&b"@rpath/libheron.dylib"[..]));
    assert_eq!(i.libraries, [b"/usr/lib/libSystem.B.dylib".to_vec()]);
    assert_eq!(i.run_paths, [b"@loader_path".to_vec()]);
    assert!(i.signed && !i.encrypted);
    assert_eq!(i.uuid.as_ref().map(Vec::len), Some(16));
    assert_eq!(i.n_exported, 2);
    assert_eq!(i.exported, [b"_close".to_vec(), b"_open".to_vec()]);
}

fn universal() {
    let image = build();
    let mut b = Vec::new();
    for w in [0xcafe_babeu32, 2, 0x0100_000c, 0, 64, image.len() as u32, 14, 0x0100_0007, 3, 0, 0, 14] {
        b.extend(w.to_be_bytes());
    }
    b.resize(64, 0);
    b.extend(image);
    let i = macho_info_read(&mut ByteSource::from_bytes(&b)).unwrap();
    assert_eq!(i.architectures, ["arm64", "x86-64"]);
    assert_eq!(i.n_exported, 2); // offsets are those of the image
    let mut doc = OwnedDoc::new();
    i.append(&mut doc.writer());
    let text = std::str::from_utf8(doc.text()).unwrap();
    for part in ["arm64 · x86-64", "those of arm64", "libSystem.B.dylib", "_open"] {
        assert!(text.contains(part), "{part} in {text}");
    }
}

fn damaged() {
    let b = build();
    assert!(macho_info_read(&mut ByteSource::from_bytes(b"")).is_err());
    assert!(macho_info_read(&mut ByteSource::from_bytes(b"\xCF\xFA\xED\xFE")).is_err());
    // Cut in its commands: what is read still shows
    assert_eq!(macho_info_read(&mut ByteSource::from_bytes(&b[..40])).unwrap().architectures, ["arm64"]);
    for at in 0..b.len() {
        for v in [0, 0xff] {
            let mut bad = b.clone();
            bad[at] = v;
            let _ = macho_info_read(&mut ByteSource::from_bytes(&bad));
        }
    }
}
