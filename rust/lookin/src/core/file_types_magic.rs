//! file_kind_detect(): the kind of a file from its name and its first bytes
//! (see core/file_types.rs)

#![forbid(unsafe_code)]

use super::*;
use crate::core::file_types::FileKind;

/// The magic numbers of the pictures
fn is_image(head: &[u8], by_name: FileKind) -> bool {
    let h = |off: usize, lit: &[u8]| has(head, off, lit);
    h(0, b"\x89PNG\r\n\x1a\n")
        || h(0, b"\xFF\xD8\xFF")
        || h(0, b"GIF87a")
        || h(0, b"GIF89a")
        || (h(0, b"RIFF") && h(8, b"WEBP"))
        || h(0, b"II*\0")
        || h(0, b"MM\0*")
        || ((h(0, b"\0\0\x01\0") || h(0, b"\0\0\x02\0")) && head.len() >= 6 && (head[4] | head[5]) != 0) // ICO, CUR
        || h(0, b"icns")
        || (h(0, b"\x1F\x8B") && by_name == FileKind::Image) // svgz
        || (h(4, b"ftyp") && (h(8, b"avif") || h(8, b"avis") || h(8, b"heic") || h(8, b"mif1")))
        || h(0, b"\xFF\x0A")
        || h(0, b"\0\0\0\x0CJXL ")
}

/// Magic numbers that cannot be mistaken for text
fn detect_binary_magic(name: Option<&[u8]>, head: &[u8], by_name: FileKind) -> FileKind {
    let h = |off: usize, lit: &[u8]| has(head, off, lit);
    let len = head.len();
    let ci = |needle: &[u8]| find_ci(head, needle).is_some();
    let name_media_av = by_name == FileKind::Audio || by_name == FileKind::Video;

    if is_image(head, by_name) {
        return FileKind::Image;
    }
    if h(0, b"FUJIFILMCCD-RAW") || h(0, b"IIRO") || (h(0, b"IIU\0") && by_name == FileKind::Image) {
        return FileKind::Image; // camera RAW photos
    }
    if h(0, b"\x7FELF") {
        return FileKind::Executable;
    }
    if h(0, b"%PDF-") || head_is_ps(head) || head_is_dvi_of(name, head) || head_is_djvu(head) {
        return FileKind::Pdf; // PostScript, DVI and DjVu are converted to PDF
    }
    // Weights of a model: GGUF, or the length of a JSON header, then it
    if h(0, b"GGUF") || (by_name == FileKind::Model && h(8, b"{")) {
        return FileKind::Model;
    }
    if h(0, b"\x93NUMPY") || (h(0, b"PK\x03\x04") && by_name == FileKind::Numpy) {
        return FileKind::Numpy; // an array (.npy), an archive of them (.npz)
    }
    if h(0, b"bplist") {
        return FileKind::Plist; // the binary form (the other one is XML)
    }
    if h(0, b"\x4C\0\0\0\x01\x14\x02\0") {
        return FileKind::Shortcut; // Windows .lnk
    }
    if h(0, b"PK\x03\x04") && by_name == FileKind::Track {
        return FileKind::Track; // .kmz: a zipped KML
    }
    if h(0, b"8BPS\0\x01") || h(0, b"8BPS\0\x02") {
        return FileKind::Layered;
    }
    if h(60, b"BOOKMOBI") || h(60, b"TEXtREAd") {
        return FileKind::Ebook;
    }
    if h(0, b"Obj\x01") {
        return FileKind::Avro;
    }
    if h(0, b"ARROW1\0\0") || (by_name == FileKind::Arrow && (h(0, b"\xFF\xFF\xFF\xFF") || h(0, b"FEA1"))) {
        return FileKind::Arrow; // a file, a stream, an old Feather
    }
    if h(0, b"ORC") && by_name == FileKind::Orc {
        return FileKind::Orc;
    }
    // HDF5, at the start or after a block of the user (MATLAB 7.3)
    if h(0, b"\x89HDF\r\n\x1A\n") || h(512, b"\x89HDF\r\n\x1A\n") {
        return FileKind::Hdf5;
    }
    // Windows metafiles: EMF, WMF with its size or not
    if (h(0, b"\x01\0\0\0") && h(40, b" EMF"))
        || h(0, b"\xD7\xCD\xC6\x9A")
        || (by_name == FileKind::Metafile && (h(0, b"\x01\0\x09\0") || h(0, b"\x02\0\x09\0")))
    {
        return FileKind::Metafile;
    }
    // A comic book is an archive of pictures, known by its name
    if by_name == FileKind::Comic
        && (h(0, b"PK\x03\x04") || h(0, b"Rar!\x1A\x07") || h(0, b"7z\xBC\xAF\x27\x1C") || h(257, b"ustar"))
    {
        return FileKind::Comic;
    }
    // ZIP: an office document or e-book if the name says so, or if its
    // first entries (local file names are not compressed) show the parts
    if h(0, b"PK\x03\x04") || h(0, b"PK\x05\x06") {
        if matches!(by_name, FileKind::Document | FileKind::Spreadsheet | FileKind::Presentation | FileKind::Ebook) {
            return by_name;
        }
        // Krita, OpenRaster; the .key of iWork is known by its parts
        if by_name == FileKind::Layered || ci(b"application/x-krita") || ci(b"image/openraster") {
            return FileKind::Layered;
        }
        if by_name == FileKind::Iwork || (ci(b"Index/") && ci(b".iwa")) {
            return FileKind::Iwork;
        }
        if ci(b"application/epub+zip") {
            return FileKind::Ebook;
        }
        if ci(b"application/vnd.oasis.opendocument.text") {
            return FileKind::Document;
        }
        if ci(b"application/vnd.oasis.opendocument.spreadsheet") {
            return FileKind::Spreadsheet;
        }
        if ci(b"application/vnd.oasis.opendocument.presentation") {
            return FileKind::Presentation;
        }
        let ooxml = ci(b"[Content_Types].xml");
        if ci(b"word/document.xml") || (ooxml && ci(b"word/")) {
            return FileKind::Document;
        }
        if ci(b"xl/workbook.xml") || (ooxml && ci(b"xl/")) {
            return FileKind::Spreadsheet;
        }
        if ci(b"ppt/presentation.xml") || (ooxml && ci(b"ppt/")) {
            return FileKind::Presentation;
        }
        return FileKind::Archive;
    }
    if h(0, b"SQLite format 3") {
        return FileKind::Database;
    }
    if h(0, b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1") {
        return FileKind::Ole; // compound file: the preview reads its streams
    }
    if h(0, b"\x78\x9F\x3E\x22") {
        return FileKind::Mail; // TNEF winmail.dat
    }
    if h(0, b"!BDN") || h(0, b"\xCF\xAD\x12\xFE") {
        return FileKind::Mail; // Outlook PST / OST, Outlook Express DBX
    }
    if h(0, b"\xDE\x12\x04\x95") || h(0, b"\x95\x04\x12\xDE") {
        return FileKind::Translation; // gettext .mo
    }
    if h(0, b"\xCA\xFE\xBA\xBE")
        && (by_name == FileKind::Class || (len >= 8 && head[4] == 0 && head[6] == 0 && head[7] >= 45))
    {
        return FileKind::Class; // Java bytecode
    }
    // Mach-O, 32 / 64 bits in both byte orders; universal files have the magic
    // of the Java classes and a small count where these have their version
    if h(0, b"\xCF\xFA\xED\xFE")
        || h(0, b"\xCE\xFA\xED\xFE")
        || h(0, b"\xFE\xED\xFA\xCF")
        || h(0, b"\xFE\xED\xFA\xCE")
        || ((h(0, b"\xCA\xFE\xBA\xBE\0\0\0") || h(0, b"\xCA\xFE\xBA\xBF\0\0\0"))
            && len >= 8
            && (1..45).contains(&head[7]))
    {
        return FileKind::MachO;
    }
    // Windows programs: a DOS header giving the place of the PE one
    if h(0, b"MZ") && len >= 0x40 {
        let at = u32::from_le_bytes([head[0x3c], head[0x3d], head[0x3e], head[0x3f]]) as usize;
        if h(at, b"PE\0\0") {
            return FileKind::Pe;
        }
    }
    if h(0, b"\0asm") && (by_name == FileKind::Wasm || len >= 8) {
        return FileKind::Wasm; // WebAssembly binary
    }
    if h(0, b"d") && (by_name == FileKind::Torrent || ci(b"8:announce") || ci(b"4:info")) {
        return FileKind::Torrent; // BitTorrent metainfo
    }
    if h(0, b"\xA1\xB2\xC3\xD4") || h(0, b"\xD4\xC3\xB2\xA1") || h(0, b"\xA1\xB2\x3C\x4D") || h(0, b"\x4D\x3C\xB2\xA1")
    {
        return FileKind::Pcap; // libpcap capture
    }
    if h(0, b"\x0A\x0D\x0D\x0A") && (by_name == FileKind::Pcap || len >= 12) {
        return FileKind::Pcap; // pcapng capture
    }
    if h(0, b"PAR1") || (h(0, b"PARE") && by_name == FileKind::Parquet) {
        return FileKind::Parquet; // Apache Parquet (the footer is encrypted with PARE)
    }
    if len >= 4 && head[2] == b'\r' && head[3] == b'\n' {
        let pym = u16::from(head[0]) | (u16::from(head[1]) << 8);
        if by_name == FileKind::Pyc || (3000..=4000).contains(&pym) || pym == 62211 {
            return FileKind::Pyc; // Python bytecode
        }
    }
    if h(0, b"\x80\x01") && (by_name == FileKind::Tfm || len >= 6) {
        return FileKind::Tfm; // PostScript Type 1 binary font (.pfb)
    }
    if h(0, b"\xF7\xCA") && (by_name == FileKind::Tfm || len >= 11) {
        return FileKind::Tfm; // TeX virtual font (.vf)
    }
    if by_name == FileKind::Tfm && len >= 24 {
        let word = |i: usize| (i32::from(head[i]) << 8) | i32::from(head[i + 1]);
        let (lf, lh, bc, ec) = (word(0), word(2), word(4), word(6));
        if lf >= 6 + lh && ec + 1 >= bc {
            return FileKind::Tfm; // TeX font metric (.tfm)
        }
    }
    if h(0, b"OTTO")
        || h(0, b"ttcf")
        || h(0, b"wOFF")
        || h(0, b"wOF2")
        || ((h(0, b"\0\x01\0\0") || h(0, b"true")) && by_name == FileKind::Font)
    {
        return FileKind::Font;
    }
    if h(0, b"\x1F\x8B") {
        // gzip: a compressed manual page, image (svgz, above) or anything else
        return if by_name == FileKind::Manpage { FileKind::Manpage } else { FileKind::Archive };
    }
    if h(257, b"ustar")
        || h(0, b"\xFD7zXZ")
        || h(0, b"\x28\xB5\x2F\xFD")
        || h(0, b"7z\xBC\xAF\x27\x1C")
        || h(0, b"Rar!\x1A\x07")
        || h(0, b"LZIP")
        || h(0, b"!<arch>\n")
        || h(0, b"\xED\xAB\xEE\xDB")
        || h(0, b"MSCF\0\0\0\0")
        || h(0, b"\x04\x22\x4D\x18")
        || (h(0, b"BZh") && len > 3 && (b'1'..=b'9').contains(&head[3]))
    {
        return FileKind::Archive;
    }
    if h(0, b"fLaC")
        || h(0, b"ID3")
        || h(0, b"MThd")
        || (h(0, b"RIFF") && h(8, b"WAVE"))
        || (h(0, b"FORM") && (h(8, b"AIFF") || h(8, b"AIFC")))
        || (h(4, b"ftyp") && (h(8, b"M4A ") || h(8, b"M4B ") || h(8, b"M4P ") || h(8, b"F4A ")))
    {
        return FileKind::Audio;
    }
    if (h(0, b"RIFF") && h(8, b"AVI ")) || h(0, b"FLV\x01") || h(0, b"\0\0\x01\xBA") || h(0, b"\0\0\x01\xB3") {
        return FileKind::Video;
    }
    // Containers that hold audio or video: trust the name if it says which
    let ogg = h(0, b"OggS");
    if ogg || h(0, b"\x1A\x45\xDF\xA3") || h(4, b"ftyp") || h(0, b"\x30\x26\xB2\x75\x8E\x66\xCF\x11") {
        if name_media_av {
            return by_name;
        }
        if ogg {
            return if ci(b"theora") || ci(b"\x01video") { FileKind::Video } else { FileKind::Audio };
        }
        return FileKind::Video;
    }
    FileKind::Text // no match
}

/// Weak signatures, only checked on content that is not text
fn detect_weak_magic(head: &[u8], by_name: FileKind) -> FileKind {
    let len = head.len();
    // DER certificate: an ASN.1 SEQUENCE, known by its name
    if by_name == FileKind::Certificate && head[0] == 0x30 {
        return FileKind::Certificate;
    }
    // MPEG transport stream: a sync byte every 188 bytes
    if len > 376 && head[0] == 0x47 && head[188] == 0x47 && head[376] == 0x47 {
        return FileKind::Video;
    }
    // MPEG audio frame or AAC ADTS header
    if len >= 2 && head[0] == 0xFF && (head[1] & 0xE0) == 0xE0 {
        return FileKind::Audio;
    }
    if has(head, 0, b"BM") && len >= 14 {
        return FileKind::Image;
    }
    FileKind::Binary
}

/// g_strstr_len(head + i, len - i, needle): the first match, a NUL ends
/// the search
fn strstr_len(head: &[u8], i: usize, needle: &[u8]) -> Option<usize> {
    let hay = &head[i..];
    if hay.len() < needle.len() {
        return None;
    }
    let mut p = 0;
    while p + needle.len() <= hay.len() && hay[p] != 0 {
        if hay[p..].starts_with(needle) {
            return Some(i + p);
        }
        p += 1;
    }
    None
}

/// The root element of an XML document is <svg>: skips the XML
/// declaration, comments and the doctype before the first element
fn is_svg_document(head: &[u8], mut i: usize) -> bool {
    let len = head.len();
    while i < len && head[i] == b'<' {
        let close: &[u8] = if has(head, i, b"<?") {
            b"?>"
        } else if has(head, i, b"<!--") {
            b"-->"
        } else if has(head, i, b"<!") {
            b">"
        } else {
            return has(head, i, b"<svg") && i + 4 < len && (is_space(head[i + 4]) || head[i + 4] == b'>');
        };
        let Some(end) = strstr_len(head, i, close) else { return false };
        i = end + close.len();
        while i < len && is_space(head[i]) {
            i += 1;
        }
    }
    false
}

/// Text images: SVG (any name), XPM / XBM / ASCII PNM (when the name says image)
fn is_text_image(head: &[u8], start: usize, by_name: FileKind) -> bool {
    if is_svg_document(head, start) {
        return true;
    }
    if by_name != FileKind::Image {
        return false;
    }
    has(head, start, b"/* XPM */")
        || has(head, start, b"#define")
        || (head.len() >= start + 3
            && head[start] == b'P'
            && (b'1'..=b'3').contains(&head[start + 1])
            && is_space(head[start + 2]))
}

/// A line of head starts with prefix
fn has_line_prefix(head: &[u8], prefix: &[u8]) -> bool {
    (0..head.len()).any(|i| (i == 0 || head[i - 1] == b'\n') && head[i..].starts_with(prefix))
}

/// First non-blank byte from offset i, or 0
fn next_non_blank(head: &[u8], mut i: usize) -> u8 {
    while i < head.len() && is_space(head[i]) {
        i += 1;
    }
    head.get(i).copied().unwrap_or(0)
}

/// A mail message: header lines up to a blank line, with at least two
/// headers mail clients write (an emlx file starts with a byte count line)
fn looks_like_message(head: &[u8], start: usize) -> bool {
    const KNOWN: &[&[u8]] = &[
        b"from:",
        b"to:",
        b"subject:",
        b"date:",
        b"received:",
        b"return-path:",
        b"mime-version:",
        b"message-id:",
        b"delivered-to:",
        b"x-mailer:",
        b"reply-to:",
    ];
    let len = head.len();
    let mut p = start;
    let digits = head[p..].iter().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && p + digits < len && head[p + digits] == b'\n' {
        p += digits + 1;
    }
    // mbox: a "From " separator line first
    if len - p > 5 && head[p..].starts_with(b"From ") {
        let Some(nl) = head[p..].iter().position(|&c| c == b'\n') else { return false };
        p += nl + 1;
    }
    let (mut known, mut lines) = (0, 0);
    while p < len {
        let nl = head[p..].iter().position(|&c| c == b'\n');
        let mut ll = nl.unwrap_or(len - p);
        if ll > 0 && head[p + ll - 1] == b'\r' {
            ll -= 1;
        }
        if ll == 0 {
            break; // end of the headers
        }
        if head[p] != b' ' && head[p] != b'\t' {
            let line = &head[p..p + ll];
            let colon = match line.iter().position(|&c| c == b':') {
                Some(c) if c > 0 => c,
                _ => return false,
            };
            if line[..colon].iter().any(|&c| c <= b' ' || c > b'~') {
                return false;
            }
            let field = &line[..=colon];
            known += KNOWN.iter().filter(|k| field.eq_ignore_ascii_case(k)).count();
            lines += 1;
        }
        let Some(nl) = nl else { break };
        p += nl + 1;
    }
    known >= 2 && lines >= 2
}

/// Text formats recognized by their content (start: the first non-blank byte)
fn detect_text_format(name: Option<&[u8]>, head: &[u8], start: usize, by_name: FileKind) -> FileKind {
    let h = |off: usize, lit: &[u8]| has(head, off, lit);
    let len = head.len();
    // A name that already says which text format wins over content guesses
    if matches!(
        by_name,
        FileKind::Markdown
            | FileKind::Org
            | FileKind::Rst
            | FileKind::AsciiDoc
            | FileKind::Html
            | FileKind::Csv
            | FileKind::Json
            | FileKind::Log
            | FileKind::Xml
            | FileKind::Toml
            | FileKind::Yaml
    ) {
        return by_name;
    }
    // An XML declaration: any name (HTML and SVG are recognised before)
    if h(start, b"<?xml") && start + 5 < len && is_space(head[start + 5]) {
        return FileKind::Xml;
    }
    // A YAML directive: any name
    if h(start, b"WEBVTT") {
        return FileKind::Subtitles;
    }
    if h(start, b"%YAML ") {
        return FileKind::Yaml;
    }
    if h(start, b"-----BEGIN ") {
        return FileKind::Certificate;
    }
    if h(start, b"{\\rtf") {
        return FileKind::Rtf;
    }
    let rest = &head[start..];
    if rest.len() >= 15 && rest[..15].eq_ignore_ascii_case(b"BEGIN:VCALENDAR") {
        return FileKind::Calendar;
    }
    if rest.len() >= 11 && rest[..11].eq_ignore_ascii_case(b"BEGIN:VCARD") {
        return FileKind::Contact;
    }
    if by_name == FileKind::Desktop || h(start, b"[Desktop Entry]") {
        return if h(start, b"[") || h(start, b"#") { FileKind::Desktop } else { FileKind::Text };
    }
    if by_name == FileKind::Notebook && h(start, b"{") {
        return FileKind::Notebook;
    }
    // Manual page: roff requests (a manN name, or a .TH title line)
    if (by_name == FileKind::Manpage && (h(start, b".") || h(start, b"'\\\""))) || has_line_prefix(head, b".TH ") {
        return FileKind::Manpage;
    }
    // Unified diff, git diff / format-patch, svn diff
    if h(start, b"diff --git ")
        || h(start, b"diff -")
        || (h(start, b"From ") && find_ci(&head[..len.min(80)], b" Mon Sep 17 00:00:00 2001").is_some())
        || (h(start, b"--- ") && has_line_prefix(head, b"+++ "))
        || (h(start, b"Index: ") && has_line_prefix(head, b"===="))
    {
        return FileKind::Diff;
    }
    if by_name == FileKind::Mail || looks_like_message(head, start) {
        return FileKind::Mail;
    }
    // JSON without a JSON name: only for names without an extension
    if by_name == FileKind::Text && ext_of(name.unwrap_or_default()).is_empty() {
        let next = next_non_blank(head, start + 1);
        if (h(start, b"{") && (next == b'"' || next == b'}'))
            || (h(start, b"[") && matches!(next, b'{' | b'[' | b'"' | b']'))
        {
            return FileKind::Json;
        }
    }
    FileKind::Text
}

pub(super) fn detect(name: Option<&[u8]>, head: Option<&[u8]>) -> FileKind {
    let by_name = kind_from_name(name);
    let head = match head {
        Some(h) if !h.is_empty() => h,
        // Empty file: nothing to show but text
        _ => return if by_name.is_text() { by_name } else { FileKind::Text },
    };
    let magic = detect_binary_magic(name, head, by_name);
    if magic != FileKind::Text {
        return magic;
    }
    if !looks_like_text(head) {
        let weak = detect_weak_magic(head, by_name);
        if weak == FileKind::Binary && (by_name.is_media() || by_name == FileKind::Archive) {
            return by_name; // a format without a signature at its start (TGA, WMA, ISO...)
        }
        return weak;
    }

    let start = skip_blank(head);
    if is_text_image(head, start, by_name) {
        return FileKind::Image;
    }
    let rest = &head[start..];
    let ci_prefix = |needle: &[u8]| rest.len() >= needle.len() && rest[..needle.len()].eq_ignore_ascii_case(needle);
    if has(head, start, b"<")
        && (ci_prefix(b"<!doctype html")
            || ci_prefix(b"<html")
            || (has(head, start, b"<?xml") && find_ci(head, b"<html").is_some()))
    {
        return FileKind::Html;
    }
    let text_kind = detect_text_format(name, head, start, by_name);
    // GPX and KML are XML, GeoJSON is JSON: known by their name
    if by_name == FileKind::Ebook && has(head, start, b"<") {
        return by_name; // FictionBook
    }
    if by_name == FileKind::Track && (has(head, start, b"<") || has(head, start, b"{"))
        || by_name == FileKind::Har && has(head, start, b"{")
    {
        return by_name;
    }
    if text_kind != FileKind::Text {
        return text_kind;
    }
    // Markdown, Org, HTML fragments and the other text formats below are
    // only known by their name
    match by_name {
        FileKind::Markdown
        | FileKind::Org
        | FileKind::Html
        | FileKind::Csv
        | FileKind::Json
        | FileKind::Xml
        | FileKind::Toml
        | FileKind::Yaml
        | FileKind::Diff
        | FileKind::Log
        | FileKind::Translation
        | FileKind::Subtitles
        | FileKind::Graphviz
        | FileKind::Bibliography
        | FileKind::Playlist => by_name,
        _ => FileKind::Text,
    }
}
