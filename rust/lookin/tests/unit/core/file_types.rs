//! file_types: name- and content-based detection.

use crate::support::{tmp_dir, Suite};
use lookin::core::file_types::FileFamily;
use lookin::core::file_types::FileKind;
use lookin::core::file_types::{
    file_extension, file_family_from_name, file_kind_detect, file_kind_from_name, file_kind_of_path, is_audio_file,
    is_html_file, is_image_file, is_markdown_file, is_org_file, is_pdf_file, is_renderable_file, is_video_file,
};

pub const SUITE: Suite = Suite {
    name: "file_types",
    display: false,
    cases: &[
        ("extension", extension_case),
        ("documents", document_types),
        ("media", media_types),
        ("null_safety", null_safety),
        ("renderable", renderable),
        ("detect_magic", detect_magic),
        ("detect_text", detect_text),
        ("detect_binary", detect_binary),
        ("detect_containers", detect_containers),
        ("detect_text_formats", detect_text_formats),
        ("kind_labels", kind_labels),
        ("kind_of_path", kind_of_path),
        ("kind_predicates", kind_predicates),
        ("families", families),
    ],
    ..Suite::BASE
};

/// An OLE2 header as the C's `static const guchar ole[]`: sizeof counts its
/// terminating NUL
const OLE: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1\0\0\0";

/// DETECT() of the C: the bytes of the literal, without a NUL
fn detect(name: &str, head: &[u8]) -> FileKind {
    file_kind_detect(name.as_bytes(), head)
}

/// file_kind_detect() with no head (None, NULL in C) or an empty one
fn detect_raw(name: &str, head: Option<&[u8]>) -> FileKind {
    file_kind_detect(name.as_bytes(), head.unwrap_or_default())
}

fn from_name(name: &str) -> FileKind {
    file_kind_from_name(name.as_bytes())
}

fn family(name: &str) -> FileFamily {
    file_family_from_name(name.as_bytes())
}

fn of_path(path: Option<&str>, name: &str) -> FileKind {
    file_kind_of_path(path.unwrap_or_default().as_bytes(), name.as_bytes())
}

fn extension(name: Option<&str>) -> String {
    String::from_utf8(file_extension(name.unwrap_or_default().as_bytes()).to_vec()).unwrap()
}

fn label(kind: FileKind) -> Option<&'static str> {
    kind.label()
}

fn name_is(f: fn(&[u8]) -> bool, name: Option<&str>) -> bool {
    f(name.unwrap_or_default().as_bytes())
}

fn extension_case() {
    assert_eq!(extension(Some("notes.md")), "md");
    assert_eq!(extension(Some("archive.tar.gz")), "gz");
    assert_eq!(extension(Some("Makefile")), "");
    assert_eq!(extension(Some(".bashrc")), "");
    assert_eq!(extension(Some(".config.json")), "json");
    assert_eq!(extension(Some("")), "");
    assert_eq!(extension(None), "");
}

fn document_types() {
    assert!(name_is(is_markdown_file, Some("README.md")));
    assert!(name_is(is_markdown_file, Some("README.MD")));
    assert!(name_is(is_markdown_file, Some("doc.markdown")));
    assert!(!name_is(is_markdown_file, Some("md")));
    assert!(name_is(is_html_file, Some("index.html")));
    assert!(name_is(is_html_file, Some("page.HTM")));
    assert!(name_is(is_org_file, Some("todo.org")));
    assert!(name_is(is_pdf_file, Some("paper.pdf")));
    assert!(!name_is(is_pdf_file, Some("paper.pdf.txt")));
}

fn media_types() {
    assert!(name_is(is_image_file, Some("photo.JPG")));
    assert!(name_is(is_image_file, Some("icon.png")));
    assert!(name_is(is_video_file, Some("clip.mp4")));
    assert!(name_is(is_audio_file, Some("song.mp3")));
    assert!(!name_is(is_image_file, Some("main.c")));
    assert!(!name_is(is_video_file, Some("main.c")));
    assert!(!name_is(is_audio_file, Some("main.c")));
}

fn null_safety() {
    assert!(!name_is(is_markdown_file, None));
    assert!(!name_is(is_html_file, None));
    assert!(!name_is(is_org_file, None));
    assert!(!name_is(is_image_file, None));
    assert!(!name_is(is_pdf_file, None));
    assert!(!name_is(is_video_file, None));
    assert!(!name_is(is_audio_file, None));
    assert!(!name_is(is_renderable_file, None));
}

fn renderable() {
    assert!(name_is(is_renderable_file, Some("a.md")));
    assert!(name_is(is_renderable_file, Some("a.html")));
    assert!(name_is(is_renderable_file, Some("a.org")));
    assert!(name_is(is_renderable_file, Some("a.png")));
    assert!(name_is(is_renderable_file, Some("a.pdf")));
    assert!(!name_is(is_renderable_file, Some("a.c")));
    assert!(!name_is(is_renderable_file, Some("Makefile")));
}

fn detect_magic() {
    // Content wins over a missing or wrong extension
    assert_eq!(detect("photo", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"), FileKind::Image);
    assert_eq!(detect("photo.txt", b"\xFF\xD8\xFF\xE0\0\x10JFIF"), FileKind::Image);
    assert_eq!(detect("anim", b"GIF89a\x01\0"), FileKind::Image);
    assert_eq!(detect("x", b"RIFF\0\0\0\0WEBPVP8 "), FileKind::Image);
    assert_eq!(detect("doc", b"%PDF-1.7\n%\xE2\xE3"), FileKind::Pdf);
    assert_eq!(detect("figure", b"%!PS-Adobe-3.0\n%%Pages: 2\n"), FileKind::Pdf);
    assert_eq!(detect("figure.eps", b"%!PS-Adobe-3.0 EPSF-3.0\n"), FileKind::Pdf);
    assert_eq!(detect("paper.dvi", b"\xF7\x02\x01\x83\x92\xC0\x1C"), FileKind::Pdf);
    assert_ne!(detect("data.bin", b"\xF7\x02\x01\x83\x92\xC0\x1C"), FileKind::Pdf);
    assert_eq!(detect("script.sh", b"%!shell\necho\n"), FileKind::Text);
    assert_eq!(from_name("a.ps"), FileKind::Pdf);
    assert_eq!(from_name("a.DVI"), FileKind::Pdf);
    assert_eq!(from_name("a.djvu"), FileKind::Pdf);
    assert_eq!(detect("a.gv", b"// states\ndigraph { a -> b }"), FileKind::Graphviz);
    assert_eq!(detect("scan", b"AT&TFORM\0\0\0\x20DJVM"), FileKind::Pdf);
    assert_eq!(detect("song", b"ID3\x04\0\0\0\0"), FileKind::Audio);
    assert_eq!(detect("song", b"fLaC\0\0\0\x22"), FileKind::Audio);
    assert_eq!(detect("sound", b"RIFF\0\0\0\0WAVEfmt "), FileKind::Audio);
    assert_eq!(detect("clip", b"\0\0\0\x18ftypisom\0\0\0\0"), FileKind::Video);
    assert_eq!(detect("clip", b"\0\0\0\x18ftypM4A \0\0\0\0"), FileKind::Audio);
    assert_eq!(detect("clip", b"\x1A\x45\xDF\xA3\x01\0"), FileKind::Video);
    assert_eq!(detect("x", b"RIFF\0\0\0\0AVI LIST"), FileKind::Video);
    // Ambiguous containers follow the name when it says audio or video
    assert_eq!(detect("song.m4a", b"\0\0\0\x18ftypisom\0\0\0\0"), FileKind::Audio);
    assert_eq!(detect("song.mka", b"\x1A\x45\xDF\xA3\x01\0"), FileKind::Video);
    assert_eq!(detect("music.ogg", b"OggS\0\x02\0\0\x01vorbis"), FileKind::Audio);
    assert_eq!(detect("film", b"OggS\0\x02\0\0\x80theora"), FileKind::Video);
}

fn detect_text() {
    // TypeScript, not an MPEG transport stream
    assert_eq!(detect("main.ts", b"export const x: number = 1;\n"), FileKind::Text);
    // Text with a media extension
    assert_eq!(detect("notes.png", b"just some text\n"), FileKind::Text);
    assert_eq!(detect("script", b"#!/bin/sh\necho hi\n"), FileKind::Text);
    assert_eq!(detect("latin1.txt", b"caf\xE9 cr\xE8me\n"), FileKind::Text);
    // UTF-8 sequence cut by the end of the sniffed bytes
    assert_eq!(detect("cut.txt", b"abc \xC3"), FileKind::Text);
    // Markdown and Org are known by name only
    assert_eq!(detect("README.md", b"# Title\n"), FileKind::Markdown);
    assert_eq!(detect("todo.org", b"* TODO x\n"), FileKind::Org);
    // HTML by content, fragments by name
    assert_eq!(detect("page", b"\n<!DOCTYPE html>\n<html>"), FileKind::Html);
    assert_eq!(detect("page", b"<html lang=\"en\">"), FileKind::Html);
    assert_eq!(detect("part.html", b"<div><svg width=\"1\"></svg></div>"), FileKind::Html);
    assert_eq!(detect("part.txt", b"<div>hi</div>"), FileKind::Text);
    // SVG: the root element, after prolog, comments and doctype
    assert_eq!(
        detect("logo", b"<?xml version=\"1.0\"?>\n<!-- c -->\n<!DOCTYPE svg>\n<svg xmlns=\"\">"),
        FileKind::Image
    );
    assert_eq!(detect("logo.svg", b"<svg>"), FileKind::Image);
    assert_eq!(detect("icon.xpm", b"/* XPM */\nstatic char* x[] = {"), FileKind::Image);
    assert_eq!(detect("data.xml", b"<?xml version=\"1.0\"?><root/>"), FileKind::Xml);
    // not an image
}

fn detect_binary() {
    assert_eq!(detect("prog", b"\x7FELF\x02\x01\x01\0\0\0"), FileKind::Executable);
    assert_eq!(detect("libz.so.1", b"\x7FELF\x01\x02\x01\0"), FileKind::Executable);
    assert_eq!(detect("data.bin", b"\x01\x02\0\x03\x04"), FileKind::Binary);
    assert_eq!(detect("Main.class", b"\xCA\xFE\xBA\xBE\0\0\0\x3D"), FileKind::Class);
    assert_eq!(detect("unknown", b"\xCA\xFE\xBA\xBE\0\0\0\x3D"), FileKind::Class);
    assert_eq!(from_name("App.class"), FileKind::Class);
    assert_eq!(detect("film.srt", b"1\n00:00:01,000 --> 00:00:02,000\nHi\n"), FileKind::Subtitles);
    assert_eq!(detect("cues", b"WEBVTT\n\n"), FileKind::Subtitles);
    assert!(FileKind::Subtitles.is_text());
    assert_eq!(detect("weights", b"\x93NUMPY\x01\0\x76\0{"), FileKind::Numpy);
    assert_eq!(detect("data.npz", b"PK\x03\x04\x14\0"), FileKind::Numpy);
    assert_eq!(detect("model", b"GGUF\x03\0\0\0"), FileKind::Model);
    assert_eq!(detect("model.safetensors", b"\x40\0\0\0\0\0\0\0{\"a\""), FileKind::Model);
    assert_eq!(detect("a.cbz", b"PK\x03\x04\x14\0"), FileKind::Comic);
    assert_eq!(detect("a.cbr", b"Rar!\x1A\x07\0"), FileKind::Comic);
    assert_eq!(detect("Info.plist", b"bplist00\xd1\x01\x02"), FileKind::Plist);
    assert_eq!(detect("Info.plist", b"<?xml version=\"1.0\"?><plist/>"), FileKind::Xml);
    assert_eq!(detect("App.lnk", b"\x4C\0\0\0\x01\x14\x02\0\0\0"), FileKind::Shortcut);
    assert_eq!(detect("refs.bib", b"@book{k, year=1999}\n"), FileKind::Bibliography);
    assert_eq!(detect("mix.m3u8", b"#EXTM3U\n"), FileKind::Playlist);
    assert_eq!(detect("run.gpx", b"<?xml version=\"1.0\"?><gpx/>"), FileKind::Track);
    assert_eq!(detect("a.geojson", b"{\"type\":\"Point\"}"), FileKind::Track);
    assert_eq!(detect("a.kmz", b"PK\x03\x04\x14\0"), FileKind::Track);
    assert_eq!(detect("a.rst", b"Title\n=====\n"), FileKind::Rst);
    assert_eq!(detect("a.adoc", b"= Title\n"), FileKind::AsciiDoc);
    assert!(name_is(is_renderable_file, Some("a.rst")));
    assert_eq!(detect("a.bin", b"8BPS\0\x01\0\0"), FileKind::Layered);
    assert_eq!(detect("a.kra", b"PK\x03\x04"), FileKind::Layered);
    assert_eq!(detect("a.pages", b"PK\x03\x04"), FileKind::Iwork);
    assert_eq!(detect("a.key", b"PK\x03\x04 Index/Document.iwa"), FileKind::Iwork);
    assert_eq!(detect("site.har", b"{\"log\": {}}"), FileKind::Har);
    assert_eq!(detect("a.fb2", b"<?xml version=\"1.0\"?><FictionBook>"), FileKind::Ebook);
    let mut palm = vec![0u8; 80];
    palm[60..68].copy_from_slice(b"BOOKMOBI");
    assert_eq!(detect("a.bin", &palm), FileKind::Ebook);
    assert_eq!(detect("a.bin", b"Obj\x01\x04"), FileKind::Avro);
    assert_eq!(detect("a.bin", b"ARROW1\0\0\xFF"), FileKind::Arrow);
    assert_eq!(detect("a.arrows", b"\xFF\xFF\xFF\xFF\x10\0"), FileKind::Arrow);
    assert_eq!(detect("a.orc", b"ORC\x01"), FileKind::Orc);
    assert_eq!(detect("a.nc", b"\x89HDF\r\n\x1A\n\0"), FileKind::Hdf5);
    assert_eq!(detect("a.bin", b"\xD7\xCD\xC6\x9A\0\0"), FileKind::Metafile);
    assert_eq!(detect("a.wmf", b"\x01\0\x09\0\0\x03"), FileKind::Metafile);
    let mut pe = vec![0u8; 0x60];
    pe[..2].copy_from_slice(b"MZ");
    pe[0x3c] = 0x40;
    assert_eq!(detect("setup.exe", &pe), FileKind::Binary); // a DOS program
    pe[0x40..0x44].copy_from_slice(b"PE\0\0");
    assert_eq!(detect("setup", &pe), FileKind::Pe);
    assert_eq!(detect("tool", b"\xCF\xFA\xED\xFE\x07\0\0\x01"), FileKind::MachO);
    assert_eq!(detect("fat", b"\xCA\xFE\xBA\xBE\0\0\0\x02"), FileKind::MachO);
    assert_eq!(detect("Foo", b"\xCA\xFE\xBA\xBE\0\0\0\x34"), FileKind::Class);
    assert_eq!(detect("module.wasm", b"\0asm\x01\0\0\0"), FileKind::Wasm);
    assert_eq!(detect("binary", b"\0asm\x01\0\0\0"), FileKind::Wasm);
    assert_eq!(from_name("module.wasm"), FileKind::Wasm);
    assert_eq!(detect("sample.torrent", b"d8:announce25:http://tracker.example.come"), FileKind::Torrent);
    assert_eq!(from_name("sample.torrent"), FileKind::Torrent);
    assert_eq!(detect("sample.pyc", b"\xA7\x0D\r\n\0\0\0\0\0\0\0\0\0\0\0\0"), FileKind::Pyc);
    assert_eq!(detect("unknown_pyc", b"\xA7\x0D\r\n\0\0\0\0\0\0\0\0\0\0\0\0"), FileKind::Pyc);
    assert_eq!(from_name("code.pyc"), FileKind::Pyc);
    assert_eq!(from_name("code.pyo"), FileKind::Pyc);
    assert_eq!(from_name("cmr10.tfm"), FileKind::Tfm);
    assert_eq!(from_name("aeb10.vf"), FileKind::Tfm);
    assert_eq!(from_name("font.pfb"), FileKind::Tfm);
    assert_eq!(detect("cmr10.tfm", b"\0\x25\0\x12\0\x41\0\x42\0\x02\0\x01\0\x01\0\0\0\0\0\0\0\0\0\x07"), FileKind::Tfm);
    assert_eq!(detect("virtual", b"\xF7\xCA\0\0\0\0\0\0\0\0\0"), FileKind::Tfm);
    assert_eq!(detect("postscript", b"\x80\x01\x10\0\0\0"), FileKind::Tfm);
    assert_eq!(from_name("traffic.pcap"), FileKind::Pcap);
    assert_eq!(from_name("capture.pcapng"), FileKind::Pcap);
    assert_eq!(detect("traffic.pcap", b"\xA1\xB2\xC3\xD4\0\x02\0\x04\0\0\0\0"), FileKind::Pcap);
    assert_eq!(detect("dump", b"\xD4\xC3\xB2\xA1\0\x02\0\x04\0\0\0\0"), FileKind::Pcap);
    assert_eq!(detect("nextgen", b"\x0A\x0D\x0D\x0A\0\0\0\x1C\x1A\x2B\x3C\x4D"), FileKind::Pcap);
    assert_eq!(from_name("trips.parquet"), FileKind::Parquet);
    assert_eq!(from_name("part-0.pqt"), FileKind::Parquet);
    assert_eq!(detect("part-00000", b"PAR1\x15\x04\x15\x80"), FileKind::Parquet);
    assert_eq!(detect("secret.parquet", b"PARE\x15\x04\x15\x80"), FileKind::Parquet);
    // Unknown binary signature: trust a media name (TGA has no magic number)
    assert_eq!(detect("pic.tga", b"\0\0\x02\0\0\0\0\0"), FileKind::Image);
    // ZIP archives: Word documents by name or by their first entries
    assert_eq!(detect("report.docx", b"PK\x03\x04\x14\0\x06\0"), FileKind::Document);
    assert_eq!(
        detect("report", b"PK\x03\x04\x14\0\x06\0\x08\0\0\0[Content_Types].xml...PK\x03\x04word/_rels"),
        FileKind::Document
    );
    assert_eq!(detect("report", b"PK\x03\x04\x14\0\0\0\x08\0\0\0word/document.xml"), FileKind::Document);
    assert_eq!(detect("archive.zip", b"PK\x03\x04\x14\0\0\0\x08\0\0\0src/main.c"), FileKind::Archive);
    assert_eq!(detect("notes.odt", b"PK\x03\x04\x14\0\0\0\0\0mimetype"), FileKind::Document);
    // A .docx that is not a ZIP is shown for what it is
    assert_eq!(detect("fake.docx", b"just text"), FileKind::Text);
    assert_eq!(detect("fake.docx", b"\x01\x02\0\x03"), FileKind::Binary);
    assert_eq!(detect_raw("empty.docx", None), FileKind::Text);
    // Empty files are text, whatever their name
    assert_eq!(detect_raw("empty.png", None), FileKind::Text);
    assert_eq!(detect_raw("empty.md", Some(b"")), FileKind::Markdown);
}

fn detect_containers() {
    // ZIP-based formats: by name, then by the parts named in the first entries
    assert_eq!(detect("book", b"PK\x03\x04\x0a\0\0\0mimetypeapplication/epub+zip"), FileKind::Ebook);
    assert_eq!(detect("doc", b"PK\x03\x04\0\0mimetypeapplication/vnd.oasis.opendocument.text"), FileKind::Document);
    assert_eq!(
        detect("calc", b"PK\x03\x04\0\0mimetypeapplication/vnd.oasis.opendocument.spreadsheet"),
        FileKind::Spreadsheet
    );
    assert_eq!(
        detect("show", b"PK\x03\x04\0\0mimetypeapplication/vnd.oasis.opendocument.presentation"),
        FileKind::Presentation
    );
    assert_eq!(detect("sheet", b"PK\x03\x04\0\0[Content_Types].xml..PK\x03\x04xl/workbook.xml"), FileKind::Spreadsheet);
    assert_eq!(detect("deck", b"PK\x03\x04\0\0[Content_Types].xml..PK\x03\x04ppt/slides"), FileKind::Presentation);
    assert_eq!(detect("data.xlsx", b"PK\x03\x04\0\0"), FileKind::Spreadsheet);
    assert_eq!(detect("lib.jar", b"PK\x03\x04\0\0META-INF/"), FileKind::Archive);
    assert_eq!(detect("empty.zip", b"PK\x05\x06\0\0\0\0"), FileKind::Archive);
    // Other archives and compressed files
    assert_eq!(detect("x", b"\x1F\x8B\x08\0\0\0"), FileKind::Archive);
    assert_eq!(detect("ls.1.gz", b"\x1F\x8B\x08\0\0\0"), FileKind::Manpage);
    assert_eq!(detect("x", b"BZh91AY&SY"), FileKind::Archive);
    assert_eq!(detect("x", b"\xFD7zXZ\0\0"), FileKind::Archive);
    assert_eq!(detect("x", b"\x28\xB5\x2F\xFD\0"), FileKind::Archive);
    assert_eq!(detect("x", b"7z\xBC\xAF\x27\x1C\0"), FileKind::Archive);
    assert_eq!(detect("x", b"Rar!\x1A\x07\x01\0"), FileKind::Archive);
    assert_eq!(detect("libfoo.a", b"!<arch>\nfoo.o/"), FileKind::Archive);
    let mut tar = [0u8; 512];
    tar[..9].copy_from_slice(b"hello.txt");
    tar[257..262].copy_from_slice(b"ustar");
    assert_eq!(detect("t", &tar), FileKind::Archive);
    // Databases, fonts, certificates
    assert_eq!(detect("app.db", b"SQLite format 3\0\x10\0"), FileKind::Database);
    assert_eq!(detect("messages", b"\xDE\x12\x04\x95\0\0\0\0"), FileKind::Translation);
    assert_eq!(detect("fr.po", b"msgid \"\"\nmsgstr \"\"\n"), FileKind::Translation);
    assert_eq!(detect("disc.iso", b"\0\0\0\0\x01\x02"), FileKind::Archive);
    assert_eq!(detect("cache.db", b"\x01\x02\0\x03"), FileKind::Binary);
    assert_eq!(detect("font", b"OTTO\0\x0a"), FileKind::Font);
    assert_eq!(detect("font", b"wOF2\0\x01"), FileKind::Font);
    assert_eq!(detect("Sans.ttf", b"\0\x01\0\0\0\x10"), FileKind::Font);
    assert_eq!(detect("blob", b"\0\x01\0\0\0\x10"), FileKind::Binary);
    assert_eq!(detect("ca.der", b"\x30\x82\x03\x0a\x30\x82"), FileKind::Certificate);
    assert_eq!(detect("server", b"-----BEGIN CERTIFICATE-----\nMIID"), FileKind::Certificate);
}

fn detect_text_formats() {
    assert_eq!(detect("data.csv", b"a,b\n1,2\n"), FileKind::Csv);
    // UTF-16 text without a byte order mark is text, not binary
    assert_eq!(detect("notes", b"h\0e\0l\0l\0o\0 \0w\0o\0r\0l\0d\0"), FileKind::Text);
    assert_eq!(detect("data.json", b"{\"a\": 1}"), FileKind::Json);
    assert_eq!(detect("config", b"{\n  \"a\": 1}"), FileKind::Json);
    assert_eq!(detect("list", b"[{\"a\": 1}]"), FileKind::Json);
    // XML: by name, or an XML declaration under any name (not HTML or SVG)
    assert_eq!(detect("pom.xml", b"<project>"), FileKind::Xml);
    assert_eq!(detect("App.csproj", b"<Project Sdk=\"x\">"), FileKind::Xml);
    assert_eq!(detect("feed", b"<?xml version=\"1.0\"?>\n<feed>"), FileKind::Xml);
    assert_eq!(detect("strings.ts", b"\xEF\xBB\xBF<?xml version=\"1.0\"?><TS>"), FileKind::Xml);
    assert_eq!(detect("page.xhtml", b"<?xml version=\"1.0\"?><html>"), FileKind::Html);
    assert_eq!(detect("note", b"<?xmlish"), FileKind::Text);
    assert_eq!(detect_raw("e.xml", None), FileKind::Xml);
    assert!(FileKind::Xml.is_text());
    // TOML: by name only (INI files look the same)
    assert_eq!(detect("Cargo.toml", b"[package]\nname = \"x\"\n"), FileKind::Toml);
    assert_eq!(detect("Cargo.lock", b"version = 3\n"), FileKind::Toml);
    assert_eq!(detect("Pipfile", b"[packages]\n"), FileKind::Toml);
    assert_eq!(detect("yarn.lock", b"# yarn lockfile v1\n"), FileKind::Text);
    assert_eq!(detect("setup.cfg", b"[metadata]\nname = x\n"), FileKind::Text);
    // YAML: by name, or a %YAML directive under any name
    assert_eq!(detect("ci.yml", b"on: push\n"), FileKind::Yaml);
    assert_eq!(detect("values.yaml", b"a: 1\n"), FileKind::Yaml);
    assert_eq!(detect(".clang-format", b"BasedOnStyle: LLVM\n"), FileKind::Yaml);
    assert_eq!(detect("config", b"%YAML 1.2\n---\na: 1\n"), FileKind::Yaml);
    assert_eq!(detect("notes", b"a: 1\n"), FileKind::Text);
    assert_eq!(detect("settings.ini", b"[section]\nkey=1"), FileKind::Text);
    assert_eq!(detect("main.js", b"{\"a\": 1}"), FileKind::Text);
    assert_eq!(detect("nb.ipynb", b"{\n \"cells\": ["), FileKind::Notebook);
    assert_eq!(detect("fix.patch", b"From: a\n"), FileKind::Diff);
    assert_eq!(detect("changes", b"diff --git a/x b/x\n"), FileKind::Diff);
    assert_eq!(detect("changes.txt", b"--- a/x\n+++ b/x\n@@ -1 +1 @@\n"), FileKind::Diff);
    assert_eq!(detect("notes.txt", b"--- a list\nitem\n"), FileKind::Text);
    assert_eq!(
        detect("0001-fix.txt", b"From 0123456789abcdef0123456789abcdef01234567 Mon Sep 17 00:00:00 2001\n"),
        FileKind::Diff
    );
    assert_eq!(detect("app.log", b"2026-01-01 INFO start\n"), FileKind::Log);
    assert_eq!(detect("app.log.1", b"2026-01-01 INFO start\n"), FileKind::Log);
    assert_eq!(detect("meeting", b"BEGIN:VCALENDAR\r\nVERSION:2.0"), FileKind::Calendar);
    assert_eq!(detect("bob", b"begin:vcard\r\n"), FileKind::Contact);
    assert_eq!(detect("app.desktop", b"[Desktop Entry]\nName=App"), FileKind::Desktop);
    assert_eq!(detect("ls.1", b".TH LS 1\n"), FileKind::Manpage);
    assert_eq!(detect("ls.1", b".\\\" comment\n.TH LS 1\n"), FileKind::Manpage);
    assert_eq!(detect("page", b".TH X 1\n"), FileKind::Manpage);
    assert_eq!(detect("version.1", b"1.2.3\n"), FileKind::Text);
    assert_eq!(detect("doc.rtf", b"{\\rtf1\\ansi"), FileKind::Rtf);
    // OLE2 compound files: by content whatever the name (a .pot PowerPoint
    // template is not a gettext template), by extension otherwise
    assert_eq!(detect("report.doc", OLE), FileKind::Ole);
    assert_eq!(detect("slides.pot", OLE), FileKind::Ole);
    assert_eq!(detect("noext", OLE), FileKind::Ole);
    assert_eq!(from_name("budget.XLS"), FileKind::Ole);
    assert_eq!(from_name("show.pps"), FileKind::Ole);
    assert_eq!(from_name("fr.pot"), FileKind::Translation);
    assert_eq!(detect("key.pem", b"-----BEGIN PRIVATE KEY-----\n"), FileKind::Certificate);
    assert_eq!(detect("key.pem", b"not a pem\n"), FileKind::Text);
    // An empty file keeps a text kind from its name only
    assert_eq!(detect_raw("e.csv", None), FileKind::Csv);
    assert_eq!(detect_raw("e.zip", None), FileKind::Text);
}

fn kind_labels() {
    assert!(label(FileKind::Text).is_none());
    assert_eq!(label(FileKind::Csv), Some("CSV"));
    assert_eq!(label(FileKind::Archive), Some("Archive"));
    for k in FileKind::ALL.into_iter().filter(|&k| k != FileKind::Text) {
        assert!(label(k).is_some());
    }
    assert!(FileKind::Json.is_text());
    assert!(!FileKind::Archive.is_text());
    assert!(FileKind::Csv.is_renderable());
    assert!(!FileKind::Binary.is_renderable());
}

fn kind_of_path() {
    let dir = tmp_dir("ft-XXXXXX");
    let path = dir.join("image.txt");
    std::fs::write(&path, b"GIF89a\x01\0\x01\0").unwrap();
    let p = path.to_str().unwrap();
    assert_eq!(of_path(Some(p), "image.txt"), FileKind::Image);
    std::fs::remove_file(&path).unwrap();
    // Unreadable: name-based guess
    assert_eq!(of_path(Some(p), "image.txt"), FileKind::Text);
    assert_eq!(of_path(None, "a.pdf"), FileKind::Pdf);
    std::fs::remove_dir(&dir).unwrap();
}

fn kind_predicates() {
    assert!(FileKind::Pdf.is_media());
    assert!(!FileKind::Html.is_media());
    assert!(!FileKind::Binary.is_media());
    assert!(FileKind::Org.is_renderable());
    assert!(FileKind::Executable.is_renderable()); // m: summary / hex dump
    assert!(!FileKind::Text.is_renderable());
    assert_eq!(from_name("a.mp3"), FileKind::Audio);
    assert_eq!(from_name("a.c"), FileKind::Text);
    assert_eq!(from_name("Report.DOCX"), FileKind::Document);
    assert_eq!(from_name("old.doc"), FileKind::Ole);
    assert!(FileKind::Ole.is_renderable()); // m: hex dump
    assert!(FileKind::Document.is_renderable()); // m: hex dump
    assert!(!FileKind::Document.is_media());
}

fn families() {
    assert_eq!(family("photo.JPG"), FileFamily::Images);
    assert_eq!(family("clip.mkv"), FileFamily::Videos);
    assert_eq!(family("song.flac"), FileFamily::Audio);
    assert_eq!(family("report.pdf"), FileFamily::Documents);
    assert_eq!(family("notes.md"), FileFamily::Documents);
    assert_eq!(family("backup.tar.gz"), FileFamily::Archives);
    assert_eq!(family("main.c"), FileFamily::Code);
    assert_eq!(family("Foo.class"), FileFamily::Programs);
    assert_eq!(family("font.ttf"), FileFamily::Other);
    assert_eq!(family("README"), FileFamily::Other); // no extension
    assert_eq!(family(".bashrc"), FileFamily::Other);
    for f in FileFamily::ALL {
        assert!(!f.name().is_empty());
    }
}
