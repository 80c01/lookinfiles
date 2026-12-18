//! file_types: name- and content-based detection.

use crate::support::{borrowed, cstr, tmp_dir, Suite};
use lookin::core::file_types::{
    file_extension, file_family_from_name, file_family_name, file_kind_detect, file_kind_from_name, file_kind_is_media,
    file_kind_is_renderable, file_kind_is_text, file_kind_label, file_kind_of_path, is_audio_file, is_html_file,
    is_image_file, is_markdown_file, is_org_file, is_pdf_file, is_renderable_file, is_video_file,
};
use std::ffi::{c_char, c_int};
use std::ptr::null;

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

// FileKind of src/core/file_types.h
const FILE_KIND_TEXT: c_int = 0;
const FILE_KIND_MARKDOWN: c_int = 1;
const FILE_KIND_HTML: c_int = 2;
const FILE_KIND_ORG: c_int = 3;
const FILE_KIND_IMAGE: c_int = 4;
const FILE_KIND_PDF: c_int = 5;
const FILE_KIND_VIDEO: c_int = 6;
const FILE_KIND_AUDIO: c_int = 7;
const FILE_KIND_BINARY: c_int = 8;
const FILE_KIND_EXECUTABLE: c_int = 9;
const FILE_KIND_DOCUMENT: c_int = 10;
const FILE_KIND_SPREADSHEET: c_int = 11;
const FILE_KIND_PRESENTATION: c_int = 12;
const FILE_KIND_EBOOK: c_int = 13;
const FILE_KIND_ARCHIVE: c_int = 14;
const FILE_KIND_FONT: c_int = 15;
const FILE_KIND_DATABASE: c_int = 16;
const FILE_KIND_CERTIFICATE: c_int = 17;
const FILE_KIND_CSV: c_int = 18;
const FILE_KIND_JSON: c_int = 19;
const FILE_KIND_XML: c_int = 20;
const FILE_KIND_TOML: c_int = 21;
const FILE_KIND_YAML: c_int = 22;
const FILE_KIND_NOTEBOOK: c_int = 23;
const FILE_KIND_DIFF: c_int = 24;
const FILE_KIND_LOG: c_int = 25;
const FILE_KIND_CALENDAR: c_int = 26;
const FILE_KIND_CONTACT: c_int = 27;
const FILE_KIND_DESKTOP: c_int = 28;
const FILE_KIND_MANPAGE: c_int = 29;
const FILE_KIND_RTF: c_int = 30;
const FILE_KIND_OLE: c_int = 31;
const FILE_KIND_TRANSLATION: c_int = 33;
const FILE_KIND_CLASS: c_int = 34;
const FILE_KIND_WASM: c_int = 35;
const FILE_KIND_TORRENT: c_int = 36;
const FILE_KIND_PYC: c_int = 37;
const FILE_KIND_TFM: c_int = 38;
const FILE_KIND_PCAP: c_int = 39;
const FILE_KIND_PARQUET: c_int = 40;
const FILE_KIND_LAST: c_int = FILE_KIND_PARQUET;
// FileFamily of src/core/file_types.h
const FILE_FAMILY_DOCUMENTS: c_int = 0;
const FILE_FAMILY_IMAGES: c_int = 1;
const FILE_FAMILY_VIDEOS: c_int = 2;
const FILE_FAMILY_AUDIO: c_int = 3;
const FILE_FAMILY_ARCHIVES: c_int = 4;
const FILE_FAMILY_CODE: c_int = 5;
const FILE_FAMILY_PROGRAMS: c_int = 6;
const FILE_FAMILY_OTHER: c_int = 7;
const FILE_FAMILY_COUNT: c_int = 8;

/// An OLE2 header as the C's `static const guchar ole[]`: sizeof counts its
/// terminating NUL
const OLE: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1\0\0\0";

/// DETECT() of the C: the bytes of the literal, without a NUL
fn detect(name: &str, head: &[u8]) -> c_int {
    let n = cstr(name);
    // SAFETY: a C string; head.len() bytes
    unsafe { file_kind_detect(n.as_ptr(), head.as_ptr(), head.len()) }
}

/// file_kind_detect() with NULL (None) or an empty head, length 0
fn detect_raw(name: &str, head: Option<&[u8]>) -> c_int {
    let n = cstr(name);
    // SAFETY: a C string; NULL or a pointer with length 0
    unsafe { file_kind_detect(n.as_ptr(), head.map_or(null(), |h| h.as_ptr()), 0) }
}

fn from_name(name: &str) -> c_int {
    let n = cstr(name);
    // SAFETY: a C string
    unsafe { file_kind_from_name(n.as_ptr()) }
}

fn family(name: &str) -> c_int {
    let n = cstr(name);
    // SAFETY: a C string
    unsafe { file_family_from_name(n.as_ptr()) }
}

fn of_path(path: Option<&str>, name: &str) -> c_int {
    let (p, n) = (path.map(cstr), cstr(name));
    // SAFETY: NULL or a C string; a C string
    unsafe { file_kind_of_path(p.as_ref().map_or(null(), |p| p.as_ptr()), n.as_ptr()) }
}

fn extension(name: Option<&str>) -> String {
    let n = name.map(cstr);
    // SAFETY: NULL or a C string; the result points into it (or a static
    // ""), copied before the string goes
    unsafe { borrowed(file_extension(n.as_ref().map_or(null(), |p| p.as_ptr()))) }.unwrap().to_string()
}

fn label(kind: c_int) -> Option<&'static str> {
    // SAFETY: a static (translated) label or NULL
    unsafe { borrowed(file_kind_label(kind)) }
}

fn name_is(f: unsafe extern "C" fn(*const c_char) -> i32, name: Option<&str>) -> bool {
    let n = name.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { f(n.as_ref().map_or(null(), |p| p.as_ptr())) != 0 }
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
    assert_eq!(detect("photo", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"), FILE_KIND_IMAGE);
    assert_eq!(detect("photo.txt", b"\xFF\xD8\xFF\xE0\0\x10JFIF"), FILE_KIND_IMAGE);
    assert_eq!(detect("anim", b"GIF89a\x01\0"), FILE_KIND_IMAGE);
    assert_eq!(detect("x", b"RIFF\0\0\0\0WEBPVP8 "), FILE_KIND_IMAGE);
    assert_eq!(detect("doc", b"%PDF-1.7\n%\xE2\xE3"), FILE_KIND_PDF);
    assert_eq!(detect("figure", b"%!PS-Adobe-3.0\n%%Pages: 2\n"), FILE_KIND_PDF);
    assert_eq!(detect("figure.eps", b"%!PS-Adobe-3.0 EPSF-3.0\n"), FILE_KIND_PDF);
    assert_eq!(detect("paper.dvi", b"\xF7\x02\x01\x83\x92\xC0\x1C"), FILE_KIND_PDF);
    assert_ne!(detect("data.bin", b"\xF7\x02\x01\x83\x92\xC0\x1C"), FILE_KIND_PDF);
    assert_eq!(detect("script.sh", b"%!shell\necho\n"), FILE_KIND_TEXT);
    assert_eq!(from_name("a.ps"), FILE_KIND_PDF);
    assert_eq!(from_name("a.DVI"), FILE_KIND_PDF);
    assert_eq!(detect("song", b"ID3\x04\0\0\0\0"), FILE_KIND_AUDIO);
    assert_eq!(detect("song", b"fLaC\0\0\0\x22"), FILE_KIND_AUDIO);
    assert_eq!(detect("sound", b"RIFF\0\0\0\0WAVEfmt "), FILE_KIND_AUDIO);
    assert_eq!(detect("clip", b"\0\0\0\x18ftypisom\0\0\0\0"), FILE_KIND_VIDEO);
    assert_eq!(detect("clip", b"\0\0\0\x18ftypM4A \0\0\0\0"), FILE_KIND_AUDIO);
    assert_eq!(detect("clip", b"\x1A\x45\xDF\xA3\x01\0"), FILE_KIND_VIDEO);
    assert_eq!(detect("x", b"RIFF\0\0\0\0AVI LIST"), FILE_KIND_VIDEO);
    // Ambiguous containers follow the name when it says audio or video
    assert_eq!(detect("song.m4a", b"\0\0\0\x18ftypisom\0\0\0\0"), FILE_KIND_AUDIO);
    assert_eq!(detect("song.mka", b"\x1A\x45\xDF\xA3\x01\0"), FILE_KIND_VIDEO);
    assert_eq!(detect("music.ogg", b"OggS\0\x02\0\0\x01vorbis"), FILE_KIND_AUDIO);
    assert_eq!(detect("film", b"OggS\0\x02\0\0\x80theora"), FILE_KIND_VIDEO);
}

fn detect_text() {
    // TypeScript, not an MPEG transport stream
    assert_eq!(detect("main.ts", b"export const x: number = 1;\n"), FILE_KIND_TEXT);
    // Text with a media extension
    assert_eq!(detect("notes.png", b"just some text\n"), FILE_KIND_TEXT);
    assert_eq!(detect("script", b"#!/bin/sh\necho hi\n"), FILE_KIND_TEXT);
    assert_eq!(detect("latin1.txt", b"caf\xE9 cr\xE8me\n"), FILE_KIND_TEXT);
    // UTF-8 sequence cut by the end of the sniffed bytes
    assert_eq!(detect("cut.txt", b"abc \xC3"), FILE_KIND_TEXT);
    // Markdown and Org are known by name only
    assert_eq!(detect("README.md", b"# Title\n"), FILE_KIND_MARKDOWN);
    assert_eq!(detect("todo.org", b"* TODO x\n"), FILE_KIND_ORG);
    // HTML by content, fragments by name
    assert_eq!(detect("page", b"\n<!DOCTYPE html>\n<html>"), FILE_KIND_HTML);
    assert_eq!(detect("page", b"<html lang=\"en\">"), FILE_KIND_HTML);
    assert_eq!(detect("part.html", b"<div><svg width=\"1\"></svg></div>"), FILE_KIND_HTML);
    assert_eq!(detect("part.txt", b"<div>hi</div>"), FILE_KIND_TEXT);
    // SVG: the root element, after prolog, comments and doctype
    assert_eq!(detect("logo", b"<?xml version=\"1.0\"?>\n<!-- c -->\n<!DOCTYPE svg>\n<svg xmlns=\"\">"), FILE_KIND_IMAGE);
    assert_eq!(detect("logo.svg", b"<svg>"), FILE_KIND_IMAGE);
    assert_eq!(detect("icon.xpm", b"/* XPM */\nstatic char* x[] = {"), FILE_KIND_IMAGE);
    assert_eq!(detect("data.xml", b"<?xml version=\"1.0\"?><root/>"), FILE_KIND_XML); // not an image
}

fn detect_binary() {
    assert_eq!(detect("prog", b"\x7FELF\x02\x01\x01\0\0\0"), FILE_KIND_EXECUTABLE);
    assert_eq!(detect("libz.so.1", b"\x7FELF\x01\x02\x01\0"), FILE_KIND_EXECUTABLE);
    assert_eq!(detect("data.bin", b"\x01\x02\0\x03\x04"), FILE_KIND_BINARY);
    assert_eq!(detect("Main.class", b"\xCA\xFE\xBA\xBE\0\0\0\x3D"), FILE_KIND_CLASS);
    assert_eq!(detect("unknown", b"\xCA\xFE\xBA\xBE\0\0\0\x3D"), FILE_KIND_CLASS);
    assert_eq!(from_name("App.class"), FILE_KIND_CLASS);
    assert_eq!(detect("module.wasm", b"\0asm\x01\0\0\0"), FILE_KIND_WASM);
    assert_eq!(detect("binary", b"\0asm\x01\0\0\0"), FILE_KIND_WASM);
    assert_eq!(from_name("module.wasm"), FILE_KIND_WASM);
    assert_eq!(detect("sample.torrent", b"d8:announce25:http://tracker.example.come"), FILE_KIND_TORRENT);
    assert_eq!(from_name("sample.torrent"), FILE_KIND_TORRENT);
    assert_eq!(detect("sample.pyc", b"\xA7\x0D\r\n\0\0\0\0\0\0\0\0\0\0\0\0"), FILE_KIND_PYC);
    assert_eq!(detect("unknown_pyc", b"\xA7\x0D\r\n\0\0\0\0\0\0\0\0\0\0\0\0"), FILE_KIND_PYC);
    assert_eq!(from_name("code.pyc"), FILE_KIND_PYC);
    assert_eq!(from_name("code.pyo"), FILE_KIND_PYC);
    assert_eq!(from_name("cmr10.tfm"), FILE_KIND_TFM);
    assert_eq!(from_name("aeb10.vf"), FILE_KIND_TFM);
    assert_eq!(from_name("font.pfb"), FILE_KIND_TFM);
    assert_eq!(detect("cmr10.tfm", b"\0\x25\0\x12\0\x41\0\x42\0\x02\0\x01\0\x01\0\0\0\0\0\0\0\0\0\x07"), FILE_KIND_TFM);
    assert_eq!(detect("virtual", b"\xF7\xCA\0\0\0\0\0\0\0\0\0"), FILE_KIND_TFM);
    assert_eq!(detect("postscript", b"\x80\x01\x10\0\0\0"), FILE_KIND_TFM);
    assert_eq!(from_name("traffic.pcap"), FILE_KIND_PCAP);
    assert_eq!(from_name("capture.pcapng"), FILE_KIND_PCAP);
    assert_eq!(detect("traffic.pcap", b"\xA1\xB2\xC3\xD4\0\x02\0\x04\0\0\0\0"), FILE_KIND_PCAP);
    assert_eq!(detect("dump", b"\xD4\xC3\xB2\xA1\0\x02\0\x04\0\0\0\0"), FILE_KIND_PCAP);
    assert_eq!(detect("nextgen", b"\x0A\x0D\x0D\x0A\0\0\0\x1C\x1A\x2B\x3C\x4D"), FILE_KIND_PCAP);
    assert_eq!(from_name("trips.parquet"), FILE_KIND_PARQUET);
    assert_eq!(from_name("part-0.pqt"), FILE_KIND_PARQUET);
    assert_eq!(detect("part-00000", b"PAR1\x15\x04\x15\x80"), FILE_KIND_PARQUET);
    assert_eq!(detect("secret.parquet", b"PARE\x15\x04\x15\x80"), FILE_KIND_PARQUET);
    // Unknown binary signature: trust a media name (TGA has no magic number)
    assert_eq!(detect("pic.tga", b"\0\0\x02\0\0\0\0\0"), FILE_KIND_IMAGE);
    // ZIP archives: Word documents by name or by their first entries
    assert_eq!(detect("report.docx", b"PK\x03\x04\x14\0\x06\0"), FILE_KIND_DOCUMENT);
    assert_eq!(detect("report", b"PK\x03\x04\x14\0\x06\0\x08\0\0\0[Content_Types].xml...PK\x03\x04word/_rels"), FILE_KIND_DOCUMENT);
    assert_eq!(detect("report", b"PK\x03\x04\x14\0\0\0\x08\0\0\0word/document.xml"), FILE_KIND_DOCUMENT);
    assert_eq!(detect("archive.zip", b"PK\x03\x04\x14\0\0\0\x08\0\0\0src/main.c"), FILE_KIND_ARCHIVE);
    assert_eq!(detect("notes.odt", b"PK\x03\x04\x14\0\0\0\0\0mimetype"), FILE_KIND_DOCUMENT);
    // A .docx that is not a ZIP is shown for what it is
    assert_eq!(detect("fake.docx", b"just text"), FILE_KIND_TEXT);
    assert_eq!(detect("fake.docx", b"\x01\x02\0\x03"), FILE_KIND_BINARY);
    assert_eq!(detect_raw("empty.docx", None), FILE_KIND_TEXT);
    // Empty files are text, whatever their name
    assert_eq!(detect_raw("empty.png", None), FILE_KIND_TEXT);
    assert_eq!(detect_raw("empty.md", Some(b"")), FILE_KIND_MARKDOWN);
}

fn detect_containers() {
    // ZIP-based formats: by name, then by the parts named in the first entries
    assert_eq!(detect("book", b"PK\x03\x04\x0a\0\0\0mimetypeapplication/epub+zip"), FILE_KIND_EBOOK);
    assert_eq!(detect("doc", b"PK\x03\x04\0\0mimetypeapplication/vnd.oasis.opendocument.text"), FILE_KIND_DOCUMENT);
    assert_eq!(detect("calc", b"PK\x03\x04\0\0mimetypeapplication/vnd.oasis.opendocument.spreadsheet"), FILE_KIND_SPREADSHEET);
    assert_eq!(detect("show", b"PK\x03\x04\0\0mimetypeapplication/vnd.oasis.opendocument.presentation"), FILE_KIND_PRESENTATION);
    assert_eq!(detect("sheet", b"PK\x03\x04\0\0[Content_Types].xml..PK\x03\x04xl/workbook.xml"), FILE_KIND_SPREADSHEET);
    assert_eq!(detect("deck", b"PK\x03\x04\0\0[Content_Types].xml..PK\x03\x04ppt/slides"), FILE_KIND_PRESENTATION);
    assert_eq!(detect("data.xlsx", b"PK\x03\x04\0\0"), FILE_KIND_SPREADSHEET);
    assert_eq!(detect("lib.jar", b"PK\x03\x04\0\0META-INF/"), FILE_KIND_ARCHIVE);
    assert_eq!(detect("empty.zip", b"PK\x05\x06\0\0\0\0"), FILE_KIND_ARCHIVE);
    // Other archives and compressed files
    assert_eq!(detect("x", b"\x1F\x8B\x08\0\0\0"), FILE_KIND_ARCHIVE);
    assert_eq!(detect("ls.1.gz", b"\x1F\x8B\x08\0\0\0"), FILE_KIND_MANPAGE);
    assert_eq!(detect("x", b"BZh91AY&SY"), FILE_KIND_ARCHIVE);
    assert_eq!(detect("x", b"\xFD7zXZ\0\0"), FILE_KIND_ARCHIVE);
    assert_eq!(detect("x", b"\x28\xB5\x2F\xFD\0"), FILE_KIND_ARCHIVE);
    assert_eq!(detect("x", b"7z\xBC\xAF\x27\x1C\0"), FILE_KIND_ARCHIVE);
    assert_eq!(detect("x", b"Rar!\x1A\x07\x01\0"), FILE_KIND_ARCHIVE);
    assert_eq!(detect("libfoo.a", b"!<arch>\nfoo.o/"), FILE_KIND_ARCHIVE);
    let mut tar = [0u8; 512];
    tar[..9].copy_from_slice(b"hello.txt");
    tar[257..262].copy_from_slice(b"ustar");
    assert_eq!(detect("t", &tar), FILE_KIND_ARCHIVE);
    // Databases, fonts, certificates
    assert_eq!(detect("app.db", b"SQLite format 3\0\x10\0"), FILE_KIND_DATABASE);
    assert_eq!(detect("messages", b"\xDE\x12\x04\x95\0\0\0\0"), FILE_KIND_TRANSLATION);
    assert_eq!(detect("fr.po", b"msgid \"\"\nmsgstr \"\"\n"), FILE_KIND_TRANSLATION);
    assert_eq!(detect("disc.iso", b"\0\0\0\0\x01\x02"), FILE_KIND_ARCHIVE);
    assert_eq!(detect("cache.db", b"\x01\x02\0\x03"), FILE_KIND_BINARY);
    assert_eq!(detect("font", b"OTTO\0\x0a"), FILE_KIND_FONT);
    assert_eq!(detect("font", b"wOF2\0\x01"), FILE_KIND_FONT);
    assert_eq!(detect("Sans.ttf", b"\0\x01\0\0\0\x10"), FILE_KIND_FONT);
    assert_eq!(detect("blob", b"\0\x01\0\0\0\x10"), FILE_KIND_BINARY);
    assert_eq!(detect("ca.der", b"\x30\x82\x03\x0a\x30\x82"), FILE_KIND_CERTIFICATE);
    assert_eq!(detect("server", b"-----BEGIN CERTIFICATE-----\nMIID"), FILE_KIND_CERTIFICATE);
}

fn detect_text_formats() {
    assert_eq!(detect("data.csv", b"a,b\n1,2\n"), FILE_KIND_CSV);
    // UTF-16 text without a byte order mark is text, not binary
    assert_eq!(detect("notes", b"h\0e\0l\0l\0o\0 \0w\0o\0r\0l\0d\0"), FILE_KIND_TEXT);
    assert_eq!(detect("data.json", b"{\"a\": 1}"), FILE_KIND_JSON);
    assert_eq!(detect("config", b"{\n  \"a\": 1}"), FILE_KIND_JSON);
    assert_eq!(detect("list", b"[{\"a\": 1}]"), FILE_KIND_JSON);
    // XML: by name, or an XML declaration under any name (not HTML or SVG)
    assert_eq!(detect("pom.xml", b"<project>"), FILE_KIND_XML);
    assert_eq!(detect("App.csproj", b"<Project Sdk=\"x\">"), FILE_KIND_XML);
    assert_eq!(detect("feed", b"<?xml version=\"1.0\"?>\n<feed>"), FILE_KIND_XML);
    assert_eq!(detect("strings.ts", b"\xEF\xBB\xBF<?xml version=\"1.0\"?><TS>"), FILE_KIND_XML);
    assert_eq!(detect("page.xhtml", b"<?xml version=\"1.0\"?><html>"), FILE_KIND_HTML);
    assert_eq!(detect("note", b"<?xmlish"), FILE_KIND_TEXT);
    assert_eq!(detect_raw("e.xml", None), FILE_KIND_XML);
    assert!(file_kind_is_text(FILE_KIND_XML) != 0);
    // TOML: by name only (INI files look the same)
    assert_eq!(detect("Cargo.toml", b"[package]\nname = \"x\"\n"), FILE_KIND_TOML);
    assert_eq!(detect("Cargo.lock", b"version = 3\n"), FILE_KIND_TOML);
    assert_eq!(detect("Pipfile", b"[packages]\n"), FILE_KIND_TOML);
    assert_eq!(detect("yarn.lock", b"# yarn lockfile v1\n"), FILE_KIND_TEXT);
    assert_eq!(detect("setup.cfg", b"[metadata]\nname = x\n"), FILE_KIND_TEXT);
    // YAML: by name, or a %YAML directive under any name
    assert_eq!(detect("ci.yml", b"on: push\n"), FILE_KIND_YAML);
    assert_eq!(detect("values.yaml", b"a: 1\n"), FILE_KIND_YAML);
    assert_eq!(detect(".clang-format", b"BasedOnStyle: LLVM\n"), FILE_KIND_YAML);
    assert_eq!(detect("config", b"%YAML 1.2\n---\na: 1\n"), FILE_KIND_YAML);
    assert_eq!(detect("notes", b"a: 1\n"), FILE_KIND_TEXT);
    assert_eq!(detect("settings.ini", b"[section]\nkey=1"), FILE_KIND_TEXT);
    assert_eq!(detect("main.js", b"{\"a\": 1}"), FILE_KIND_TEXT);
    assert_eq!(detect("nb.ipynb", b"{\n \"cells\": ["), FILE_KIND_NOTEBOOK);
    assert_eq!(detect("fix.patch", b"From: a\n"), FILE_KIND_DIFF);
    assert_eq!(detect("changes", b"diff --git a/x b/x\n"), FILE_KIND_DIFF);
    assert_eq!(detect("changes.txt", b"--- a/x\n+++ b/x\n@@ -1 +1 @@\n"), FILE_KIND_DIFF);
    assert_eq!(detect("notes.txt", b"--- a list\nitem\n"), FILE_KIND_TEXT);
    assert_eq!(detect("0001-fix.txt", b"From 0123456789abcdef0123456789abcdef01234567 Mon Sep 17 00:00:00 2001\n"), FILE_KIND_DIFF);
    assert_eq!(detect("app.log", b"2026-01-01 INFO start\n"), FILE_KIND_LOG);
    assert_eq!(detect("app.log.1", b"2026-01-01 INFO start\n"), FILE_KIND_LOG);
    assert_eq!(detect("meeting", b"BEGIN:VCALENDAR\r\nVERSION:2.0"), FILE_KIND_CALENDAR);
    assert_eq!(detect("bob", b"begin:vcard\r\n"), FILE_KIND_CONTACT);
    assert_eq!(detect("app.desktop", b"[Desktop Entry]\nName=App"), FILE_KIND_DESKTOP);
    assert_eq!(detect("ls.1", b".TH LS 1\n"), FILE_KIND_MANPAGE);
    assert_eq!(detect("ls.1", b".\\\" comment\n.TH LS 1\n"), FILE_KIND_MANPAGE);
    assert_eq!(detect("page", b".TH X 1\n"), FILE_KIND_MANPAGE);
    assert_eq!(detect("version.1", b"1.2.3\n"), FILE_KIND_TEXT);
    assert_eq!(detect("doc.rtf", b"{\\rtf1\\ansi"), FILE_KIND_RTF);
    // OLE2 compound files: by content whatever the name (a .pot PowerPoint
    // template is not a gettext template), by extension otherwise
    assert_eq!(detect("report.doc", OLE), FILE_KIND_OLE);
    assert_eq!(detect("slides.pot", OLE), FILE_KIND_OLE);
    assert_eq!(detect("noext", OLE), FILE_KIND_OLE);
    assert_eq!(from_name("budget.XLS"), FILE_KIND_OLE);
    assert_eq!(from_name("show.pps"), FILE_KIND_OLE);
    assert_eq!(from_name("fr.pot"), FILE_KIND_TRANSLATION);
    assert_eq!(detect("key.pem", b"-----BEGIN PRIVATE KEY-----\n"), FILE_KIND_CERTIFICATE);
    assert_eq!(detect("key.pem", b"not a pem\n"), FILE_KIND_TEXT);
    // An empty file keeps a text kind from its name only
    assert_eq!(detect_raw("e.csv", None), FILE_KIND_CSV);
    assert_eq!(detect_raw("e.zip", None), FILE_KIND_TEXT);
}

fn kind_labels() {
    assert!(label(FILE_KIND_TEXT).is_none());
    assert_eq!(label(FILE_KIND_CSV), Some("CSV"));
    assert_eq!(label(FILE_KIND_ARCHIVE), Some("Archive"));
    for k in 1..=FILE_KIND_LAST {
        assert!(label(k).is_some());
    }
    assert!(file_kind_is_text(FILE_KIND_JSON) != 0);
    assert!(file_kind_is_text(FILE_KIND_ARCHIVE) == 0);
    assert!(file_kind_is_renderable(FILE_KIND_CSV) != 0);
    assert!(file_kind_is_renderable(FILE_KIND_BINARY) == 0);
}

fn kind_of_path() {
    let dir = tmp_dir("ft-XXXXXX");
    let path = dir.join("image.txt");
    std::fs::write(&path, b"GIF89a\x01\0\x01\0").unwrap();
    let p = path.to_str().unwrap();
    assert_eq!(of_path(Some(p), "image.txt"), FILE_KIND_IMAGE);
    std::fs::remove_file(&path).unwrap();
    // Unreadable: name-based guess
    assert_eq!(of_path(Some(p), "image.txt"), FILE_KIND_TEXT);
    assert_eq!(of_path(None, "a.pdf"), FILE_KIND_PDF);
    std::fs::remove_dir(&dir).unwrap();
}

fn kind_predicates() {
    assert!(file_kind_is_media(FILE_KIND_PDF) != 0);
    assert!(file_kind_is_media(FILE_KIND_HTML) == 0);
    assert!(file_kind_is_media(FILE_KIND_BINARY) == 0);
    assert!(file_kind_is_renderable(FILE_KIND_ORG) != 0);
    assert!(file_kind_is_renderable(FILE_KIND_EXECUTABLE) != 0); // m: summary / hex dump
    assert!(file_kind_is_renderable(FILE_KIND_TEXT) == 0);
    assert_eq!(from_name("a.mp3"), FILE_KIND_AUDIO);
    assert_eq!(from_name("a.c"), FILE_KIND_TEXT);
    assert_eq!(from_name("Report.DOCX"), FILE_KIND_DOCUMENT);
    assert_eq!(from_name("old.doc"), FILE_KIND_OLE);
    assert!(file_kind_is_renderable(FILE_KIND_OLE) != 0); // m: hex dump
    assert!(file_kind_is_renderable(FILE_KIND_DOCUMENT) != 0); // m: hex dump
    assert!(file_kind_is_media(FILE_KIND_DOCUMENT) == 0);
}

fn families() {
    assert_eq!(family("photo.JPG"), FILE_FAMILY_IMAGES);
    assert_eq!(family("clip.mkv"), FILE_FAMILY_VIDEOS);
    assert_eq!(family("song.flac"), FILE_FAMILY_AUDIO);
    assert_eq!(family("report.pdf"), FILE_FAMILY_DOCUMENTS);
    assert_eq!(family("notes.md"), FILE_FAMILY_DOCUMENTS);
    assert_eq!(family("backup.tar.gz"), FILE_FAMILY_ARCHIVES);
    assert_eq!(family("main.c"), FILE_FAMILY_CODE);
    assert_eq!(family("Foo.class"), FILE_FAMILY_PROGRAMS);
    assert_eq!(family("font.ttf"), FILE_FAMILY_OTHER);
    assert_eq!(family("README"), FILE_FAMILY_OTHER); // no extension
    assert_eq!(family(".bashrc"), FILE_FAMILY_OTHER);
    for f in 0..=FILE_FAMILY_COUNT {
        // SAFETY: a static (translated) name or NULL
        assert!(unsafe { borrowed(file_family_name(f)) }.is_some());
    }
}
