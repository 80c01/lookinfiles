//! package_info: Debian, RPM, Python and Android packages.

use crate::support::zip_builder::ZipBuilder;
use crate::support::{tmp_dir, Suite};
use lookin::formats::archive_listing::archive_list;
use lookin::formats::byte_source::ByteSource;
use lookin::formats::package_info::{
    apk_parse, deb_parse, package_info, package_info_append, rpm_parse, wheel_parse, PackageInfo,
};
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "package_info",
    display: false,
    cases: &[
        ("deb", deb),
        ("wheel", wheel),
        ("rpm", rpm),
        ("apk", apk),
        ("same_string", same_string),
        ("damaged", damaged),
    ],
    ..Suite::BASE
};

/// What package_info() says of a file, its entries listed first
fn of_file(path: &str) -> Option<PackageInfo> {
    let list = archive_list(path.as_bytes(), 1000, None).ok()?;
    let names: Vec<&[u8]> = list.entries.iter().map(|e| e.path.as_slice()).collect();
    package_info(path.as_bytes(), &std::fs::read(path).unwrap(), &names, None)
}

fn deb() {
    let i = deb_parse(
        "Package: hello\nVersion: 2.10-3\nArchitecture: amd64\nInstalled-Size: 280\nPre-Depends: dpkg\n\
         Depends: libc6 (>= 2.34),\n libfoo | bar\nDescription: says hello\n More text\n .\n End\nHomepage: https://a.b\n",
    );
    assert_eq!((i.name.as_str(), i.version.as_str(), i.installed), ("hello", "2.10-3", Some(280 * 1024)));
    assert_eq!(i.depends, ["dpkg", "libc6 (>= 2.34)", "libfoo | bar"]);
    assert_eq!((i.summary.as_str(), i.homepage.as_str()), ("says hello", "https://a.b"));
    // The real thing, made by dpkg-deb (listed with libarchive only)
    if let Some(i) = of_file("tests/fixtures/preview/hello.deb") {
        assert_eq!((i.name.as_str(), i.version.as_str()), ("hello", "1.0"));
        let mut doc = OwnedDoc::new();
        package_info_append(&mut doc.writer(), &i);
        let text = doc.into_inner().text;
        assert!(text.contains("libc6 (>= 2.34)") && text.contains("Says hello"), "{text}");
    }
}

const METADATA: &str = "Metadata-Version: 2.1\nName: demo\nVersion: 1.2\nSummary: A demo\nLicense: MIT\nAuthor: Me\n\
    Requires-Python: >=3.8\nRequires-Dist: requests>=2\nRequires-Dist: pytest ; extra == 'test'\n\
    Project-URL: Home, https://x.y\n\nName: not this one\n";

fn wheel() {
    let i = wheel_parse(METADATA);
    assert_eq!((i.name.as_str(), i.version.as_str(), i.needs.as_str()), ("demo", "1.2", "Python >=3.8"));
    assert_eq!((i.depends.as_slice(), i.homepage.as_str()), (&["requests>=2".to_owned()][..], "https://x.y"));
    let dir = tmp_dir("package-XXXXXX");
    let path = dir.join("demo-1.2-py3-none-any.whl");
    let mut zip = ZipBuilder::new(false);
    zip.add("demo/__init__.py", "", false);
    zip.add("demo-1.2.dist-info/METADATA", METADATA, true);
    std::fs::write(&path, zip.finish_vec()).unwrap();
    assert_eq!(of_file(path.to_str().unwrap()).as_ref(), Some(&i));
    // Its description is after the names listed
    let head = std::fs::read(&path).unwrap();
    assert_eq!(package_info(path.to_str().unwrap().as_bytes(), &head, &[b"demo/__init__.py"], None), Some(i));
    std::fs::remove_dir_all(dir).unwrap();
}

/// A header of RPM: tags of texts (6, 8) and of numbers (4)
fn header(tags: &[(u32, u32, &[&str], &[u32])]) -> Vec<u8> {
    let (mut index, mut store) = (Vec::new(), Vec::new());
    for (tag, kind, texts, numbers) in tags {
        let at = store.len() as u32;
        texts.iter().for_each(|t| store.extend([t.as_bytes(), b"\0"].concat()));
        numbers.iter().for_each(|n| store.extend(n.to_be_bytes()));
        let n = (texts.len() + numbers.len()) as u32;
        [*tag, *kind, at, n].iter().for_each(|v| index.extend(v.to_be_bytes()));
    }
    let mut d = b"\x8E\xAD\xE8\x01\0\0\0\0".to_vec();
    d.extend((tags.len() as u32).to_be_bytes());
    d.extend((store.len() as u32).to_be_bytes());
    [d, index, store].concat()
}

fn rpm_file() -> Vec<u8> {
    let mut d = b"\xED\xAB\xEE\xDB\x03\0".to_vec();
    d.resize(96, 0);
    d.extend(header(&[(1000, 6, &["sign"], &[])]));
    d.resize(d.len().next_multiple_of(8), 0);
    d.extend(header(&[
        (1000, 6, &["tree"], &[]),
        (1001, 6, &["2.1"], &[]),
        (1002, 6, &["3.fc40"], &[]),
        (1004, 9, &["Lists folders"], &[]),
        (1009, 4, &[], &[4096]),
        (1022, 6, &["x86_64"], &[]),
        (1048, 4, &[], &[12, 0, 0x100_0008, 0]),
        (1049, 8, &["glibc", "libc.so.6()(64bit)", "rpmlib(X)", "bash"], &[]),
        (1050, 8, &["2.38", "", "1", ""], &[]),
    ]));
    d
}

fn rpm() {
    let i = rpm_parse(&mut ByteSource::from_bytes(&rpm_file())).unwrap();
    assert_eq!((i.name.as_str(), i.version.as_str(), i.architecture.as_str()), ("tree", "2.1-3.fc40", "x86_64"));
    assert_eq!((i.summary.as_str(), i.installed), ("Lists folders", Some(4096)));
    assert_eq!(i.depends, ["glibc >= 2.38", "bash"]);
}

/// A binary manifest, its strings in UTF-16 or UTF-8
fn manifest(utf8: bool) -> Vec<u8> {
    let strings = [
        "manifest",
        "package",
        "org.demo",
        "versionCode",
        "uses-permission",
        "name",
        "android.permission.CAMERA",
        "uses-sdk",
        "minSdkVersion",
        "versionName",
        "1.5",
    ];
    let (mut offsets, mut data) = (Vec::new(), Vec::new());
    for s in strings {
        offsets.extend((data.len() as u32).to_le_bytes());
        if utf8 {
            data.extend([&[s.len() as u8, s.len() as u8][..], s.as_bytes(), b"\0"].concat());
        } else {
            data.extend((s.len() as u16).to_le_bytes());
            s.encode_utf16().for_each(|u| data.extend(u.to_le_bytes()));
            data.extend([0, 0]);
        }
    }
    data.resize(data.len().next_multiple_of(4), 0);
    let words = |w: &[u32]| w.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let start = 28 + offsets.len() as u32;
    let mut out = words(&[
        0x001C_0001,
        start + data.len() as u32,
        strings.len() as u32,
        0,
        if utf8 { 0x100 } else { 0 },
        start,
        0,
    ]);
    out.extend(offsets);
    out.extend(data);
    // (name, text or number)
    let mut element = |name: u32, attrs: &[(u32, Result<u32, u32>)]| {
        out.extend(words(&[0x0010_0102, 36 + attrs.len() as u32 * 20, 1, u32::MAX, u32::MAX, name]));
        out.extend(words(&[0x0014_0014, attrs.len() as u32, 0]));
        for (name, value) in attrs {
            let (raw, kind, data) = match value {
                Ok(text) => (*text, 0x0300_0008, *text),
                Err(number) => (u32::MAX, 0x1000_0008, *number),
            };
            out.extend(words(&[u32::MAX, *name, raw, kind, data]));
        }
    };
    element(0, &[(1, Ok(2)), (3, Err(42)), (9, Ok(10))]);
    element(7, &[(8, Err(26))]);
    element(4, &[(5, Ok(6))]);
    [words(&[0x0008_0003, out.len() as u32 + 8]), out].concat()
}

fn apk() {
    for utf8 in [false, true] {
        let i = apk_parse(&manifest(utf8)).unwrap();
        assert_eq!((i.name.as_str(), i.version.as_str()), ("org.demo", "1.5 (42)"));
        assert_eq!((i.needs.as_str(), i.permissions.as_slice()), ("Android 8.0 (API 26)", &["CAMERA".to_owned()][..]));
    }
}

/// 65,000 strings of a manifest that are the same bytes
fn same_string() {
    let n = 65_000u32;
    let text = [&[0x9f, 0xff, 0x9f, 0xff][..], &vec![b'a'; 0x1fff]].concat();
    let start = 28 + n * 4;
    let words = [0x001c_0001, start + text.len() as u32, n, 0, 0x100, start, 0];
    let mut pool: Vec<u8> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
    pool.resize(start as usize, 0);
    pool.extend(text);
    let manifest = [&0x0008_0003u32.to_le_bytes()[..], &(pool.len() as u32 + 8).to_le_bytes(), &pool].concat();
    assert_eq!(apk_parse(&manifest), None);
}

fn damaged() {
    for data in [rpm_file(), manifest(false), manifest(true)] {
        for at in 0..data.len() {
            let mut bad = data.clone();
            bad[at] ^= 0xff;
            for d in [&data[..at], &bad] {
                let _ = rpm_parse(&mut ByteSource::from_bytes(d));
                let _ = apk_parse(d);
            }
        }
    }
    assert!(package_info(b"/nowhere", b"PK\x03\x04", &[], None).is_none());
    assert_eq!(deb_parse(": x\n y\n"), PackageInfo::default());
}
