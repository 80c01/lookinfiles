//! File type detection, by name and by content (magic numbers) (see
//! core/file_types.rs). The only I/O is file_kind_of_path().

#![forbid(unsafe_code)]

use crate::core::text_encoding;
use crate::gettext::{nc, tr_static_cstr};
use crate::glib::{self, is_space};
use std::ffi::{c_int, CStr};

/// FileKind
pub const FILE_KIND_TEXT: c_int = 0;
pub const FILE_KIND_MARKDOWN: c_int = 1;
pub const FILE_KIND_HTML: c_int = 2;
pub const FILE_KIND_ORG: c_int = 3;
pub const FILE_KIND_IMAGE: c_int = 4;
pub const FILE_KIND_PDF: c_int = 5;
pub const FILE_KIND_VIDEO: c_int = 6;
pub const FILE_KIND_AUDIO: c_int = 7;
pub const FILE_KIND_BINARY: c_int = 8;
pub const FILE_KIND_PRESENTATION: c_int = 12;

/// Number of leading bytes file_kind_detect() needs
pub const FILE_SNIFF_BYTES: usize = 4096;

/// FileFamily
pub const FILE_FAMILY_OTHER: c_int = 7;
pub const FILE_FAMILY_COUNT: c_int = 8;

// FileKind
const TEXT: c_int = 0;
const MARKDOWN: c_int = 1;
const HTML: c_int = 2;
const ORG: c_int = 3;
const IMAGE: c_int = 4;
const PDF: c_int = 5;
const VIDEO: c_int = 6;
const AUDIO: c_int = 7;
pub const BINARY: c_int = 8;
const EXECUTABLE: c_int = 9;
const DOCUMENT: c_int = 10;
const SPREADSHEET: c_int = 11;
const PRESENTATION: c_int = 12;
const EBOOK: c_int = 13;
const ARCHIVE: c_int = 14;
const FONT: c_int = 15;
const DATABASE: c_int = 16;
const CERTIFICATE: c_int = 17;
const CSV: c_int = 18;
const JSON: c_int = 19;
const XML: c_int = 20;
const TOML: c_int = 21;
const YAML: c_int = 22;
const NOTEBOOK: c_int = 23;
const DIFF: c_int = 24;
const LOG: c_int = 25;
const CALENDAR: c_int = 26;
const CONTACT: c_int = 27;
const DESKTOP: c_int = 28;
const MANPAGE: c_int = 29;
const RTF: c_int = 30;
const OLE: c_int = 31;
const MAIL: c_int = 32;
const TRANSLATION: c_int = 33;
const CLASS: c_int = 34;
const WASM: c_int = 35;
const TORRENT: c_int = 36;
const PYC: c_int = 37;
const TFM: c_int = 38;
const PCAP: c_int = 39;
pub const PARQUET: c_int = 40;

// FileFamily
const FAMILY_DOCUMENTS: c_int = 0;
const FAMILY_IMAGES: c_int = 1;
const FAMILY_VIDEOS: c_int = 2;
const FAMILY_AUDIO: c_int = 3;
const FAMILY_ARCHIVES: c_int = 4;
const FAMILY_CODE: c_int = 5;
const FAMILY_PROGRAMS: c_int = 6;
const FAMILY_OTHER: c_int = 7;

/// FILE_SNIFF_BYTES
pub const SNIFF_BYTES: usize = 4096;

/// The extension of name (after its last dot, a dot-file's leading dot not
/// counted), "" for none
pub fn ext_of(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&c| c == b'.') {
        Some(dot) if dot > 0 => &name[dot + 1..],
        _ => b"",
    }
}

/// The extension of name (after its last dot, a dot-file's leading dot not
/// counted), "" for none
pub fn file_extension(name: &[u8]) -> &[u8] {
    ext_of(name)
}

fn ext_in(name: Option<&[u8]>, exts: &[&str]) -> bool {
    name.is_some_and(|n| {
        let ext = ext_of(n);
        exts.iter().any(|e| ext.eq_ignore_ascii_case(e.as_bytes()))
    })
}

const MARKDOWN_EXTS: &[&str] = &["md", "markdown", "mdown", "mkd", "mkdn"];
const HTML_EXTS: &[&str] = &["html", "htm", "xhtml", "shtml"];
const ORG_EXTS: &[&str] = &["org", "org_archive"];
const RAW_EXTS: &[&str] = &[
    "cr2", "nef", "nrw", "arw", "srf", "sr2", "dng", "orf", "rw2", "pef", "srw", "raf", "3fr", "erf", "kdc", "mos",
    "iiq",
];
const IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "svg", "svgz", "bmp", "ico", "webp", "tiff", "tif", "pnm", "pbm", "pgm", "ppm", "xpm",
    "xbm", "tga", "icns", "cur", "heic", "heif", "avif", "jxl",
];
const POSTSCRIPT_EXTS: &[&str] = &["ps", "eps", "epsf", "epsi"];
const WORD_EXTS: &[&str] = &["docx", "docm", "dotx", "dotm"];
const VIDEO_EXTS: &[&str] = &[
    "mp4", "m4v", "mkv", "webm", "mov", "qt", "avi", "flv", "wmv", "asf", "ogv", "ts", "mts", "m2ts", "3gp", "vob",
    "mpg", "mpeg",
];
const AUDIO_EXTS: &[&str] =
    &["mp3", "wav", "wave", "ogg", "oga", "opus", "flac", "aac", "m4a", "wma", "aiff", "aif", "alac", "mid", "midi"];

fn is_markdown(n: Option<&[u8]>) -> bool {
    ext_in(n, MARKDOWN_EXTS)
}
fn is_html(n: Option<&[u8]>) -> bool {
    ext_in(n, HTML_EXTS)
}
fn is_org(n: Option<&[u8]>) -> bool {
    ext_in(n, ORG_EXTS)
}
fn is_raw(n: Option<&[u8]>) -> bool {
    ext_in(Some(n.unwrap_or_default()), RAW_EXTS)
}
fn is_image(n: Option<&[u8]>) -> bool {
    n.is_some() && (ext_in(n, IMAGE_EXTS) || is_raw(n))
}
fn is_pdf(n: Option<&[u8]>) -> bool {
    ext_in(n, &["pdf"])
}
fn is_postscript(n: Option<&[u8]>) -> bool {
    ext_in(n, POSTSCRIPT_EXTS)
}
fn is_dvi(n: Option<&[u8]>) -> bool {
    ext_in(n, &["dvi"])
}
fn is_word(n: Option<&[u8]>) -> bool {
    ext_in(n, WORD_EXTS)
}
fn is_video(n: Option<&[u8]>) -> bool {
    ext_in(n, VIDEO_EXTS)
}
fn is_audio(n: Option<&[u8]>) -> bool {
    ext_in(n, AUDIO_EXTS)
}

macro_rules! name_test {
    ($($c:ident => $f:ident),* $(,)?) => {$(
        /// The name has an extension of the kind
        pub fn $c(name: &[u8]) -> bool {
            $f(Some(name))
        }
    )*};
}

name_test! {
    is_markdown_file => is_markdown,
    is_html_file => is_html,
    is_org_file => is_org,
    is_raw_photo_file => is_raw,
    is_image_file => is_image,
    is_pdf_file => is_pdf,
    is_postscript_file => is_postscript,
    is_dvi_file => is_dvi,
    is_word_document_file => is_word,
    is_video_file => is_video,
    is_audio_file => is_audio,
}

pub fn is_renderable_file(name: &[u8]) -> bool {
    let n = Some(name);
    is_markdown(n)
        || is_html(n)
        || is_org(n)
        || is_image(n)
        || is_pdf(n)
        || is_postscript(n)
        || is_dvi(n)
        || is_video(n)
        || is_audio(n)
        || is_word(n)
}

/// Extensions of the kinds that have no is_*_file() helper
const KIND_EXTENSIONS: &[(&str, c_int)] = &[
    ("odt", DOCUMENT),
    ("ott", DOCUMENT),
    ("xlsx", SPREADSHEET),
    ("xlsm", SPREADSHEET),
    ("xltx", SPREADSHEET),
    ("xltm", SPREADSHEET),
    ("ods", SPREADSHEET),
    ("ots", SPREADSHEET),
    ("pptx", PRESENTATION),
    ("pptm", PRESENTATION),
    ("ppsx", PRESENTATION),
    ("potx", PRESENTATION),
    ("odp", PRESENTATION),
    ("otp", PRESENTATION),
    ("epub", EBOOK),
    ("zip", ARCHIVE),
    ("jar", ARCHIVE),
    ("war", ARCHIVE),
    ("ear", ARCHIVE),
    ("apk", ARCHIVE),
    ("aar", ARCHIVE),
    ("whl", ARCHIVE),
    ("nupkg", ARCHIVE),
    ("vsix", ARCHIVE),
    ("xpi", ARCHIVE),
    ("cbz", ARCHIVE),
    ("tar", ARCHIVE),
    ("tgz", ARCHIVE),
    ("gz", ARCHIVE),
    ("tbz", ARCHIVE),
    ("tbz2", ARCHIVE),
    ("bz2", ARCHIVE),
    ("xz", ARCHIVE),
    ("txz", ARCHIVE),
    ("lz", ARCHIVE),
    ("lzma", ARCHIVE),
    ("zst", ARCHIVE),
    ("tzst", ARCHIVE),
    ("7z", ARCHIVE),
    ("rar", ARCHIVE),
    ("cbr", ARCHIVE),
    ("deb", ARCHIVE),
    ("a", ARCHIVE),
    ("iso", ARCHIVE),
    ("cpio", ARCHIVE),
    ("rpm", ARCHIVE),
    ("cab", ARCHIVE),
    ("lzh", ARCHIVE),
    ("lha", ARCHIVE),
    ("xar", ARCHIVE),
    ("lz4", ARCHIVE),
    ("Z", ARCHIVE),
    ("ttf", FONT),
    ("otf", FONT),
    ("ttc", FONT),
    ("otc", FONT),
    ("woff", FONT),
    ("woff2", FONT),
    ("sqlite", DATABASE),
    ("sqlite3", DATABASE),
    ("db", DATABASE),
    ("db3", DATABASE),
    ("gpkg", DATABASE),
    ("mbtiles", DATABASE),
    ("pem", CERTIFICATE),
    ("crt", CERTIFICATE),
    ("cer", CERTIFICATE),
    ("der", CERTIFICATE),
    ("csr", CERTIFICATE),
    ("key", CERTIFICATE),
    ("csv", CSV),
    ("tsv", CSV),
    ("tab", CSV),
    ("psv", CSV),
    ("json", JSON),
    ("jsonl", JSON),
    ("ndjson", JSON),
    ("geojson", JSON),
    ("jsonc", JSON),
    ("json5", JSON),
    ("webmanifest", JSON),
    ("har", JSON),
    ("xml", XML),
    ("xsd", XML),
    ("xsl", XML),
    ("xslt", XML),
    ("wsdl", XML),
    ("xaml", XML),
    ("csproj", XML),
    ("vbproj", XML),
    ("fsproj", XML),
    ("vcxproj", XML),
    ("props", XML),
    ("targets", XML),
    ("nuspec", XML),
    ("resx", XML),
    ("plist", XML),
    ("gpx", XML),
    ("kml", XML),
    ("rss", XML),
    ("atom", XML),
    ("opml", XML),
    ("xlf", XML),
    ("xliff", XML),
    ("glade", XML),
    ("xib", XML),
    ("storyboard", XML),
    ("rdf", XML),
    ("xspf", XML),
    ("xul", XML),
    ("musicxml", XML),
    ("fodt", XML),
    ("fods", XML),
    ("fodp", XML),
    ("toml", TOML),
    ("yaml", YAML),
    ("yml", YAML),
    ("cff", YAML),
    ("ipynb", NOTEBOOK),
    ("diff", DIFF),
    ("patch", DIFF),
    ("rej", DIFF),
    ("log", LOG),
    ("ics", CALENDAR),
    ("ical", CALENDAR),
    ("ifb", CALENDAR),
    ("vcs", CALENDAR),
    ("vcf", CONTACT),
    ("vcard", CONTACT),
    ("desktop", DESKTOP),
    ("rtf", RTF),
    ("eml", MAIL),
    ("emlx", MAIL),
    ("mbox", MAIL),
    ("mbx", MAIL),
    ("msf", MAIL),
    ("msg", OLE),
    ("pst", MAIL),
    ("ost", MAIL),
    ("dbx", MAIL),
    // .pot is a gettext template by name; its content decides
    ("doc", OLE),
    ("dot", OLE),
    ("xls", OLE),
    ("xlt", OLE),
    ("ppt", OLE),
    ("pps", OLE),
    ("po", TRANSLATION),
    ("pot", TRANSLATION),
    ("mo", TRANSLATION),
    ("gmo", TRANSLATION),
    ("class", CLASS),
    ("wasm", WASM),
    ("torrent", TORRENT),
    ("pyc", PYC),
    ("pyo", PYC),
    ("tfm", TFM),
    ("vf", TFM),
    ("ofm", TFM),
    ("pfb", TFM),
    ("pcap", PCAP),
    ("pcapng", PCAP),
    ("cap", PCAP),
    ("parquet", PARQUET),
    ("parq", PARQUET),
    ("pqt", PARQUET),
];

/// Manual page section suffix: "1".."9", optionally followed by letters ("3pm", "1ssl")
fn is_man_section(ext: &[u8]) -> bool {
    if !matches!(ext.first(), Some(b'1'..=b'9')) {
        return false;
    }
    let n = 1 + ext[1..].iter().take_while(|c| c.is_ascii_alphabetic()).count();
    n == ext.len() && n <= 4
}

fn head_is_ps(head: &[u8]) -> bool {
    head.starts_with(b"%!PS") || head.starts_with(b"\xC5\xD0\xD3\xC6")
}

pub fn head_is_postscript(head: &[u8]) -> bool {
    head_is_ps(head)
}

fn head_is_dvi_of(name: Option<&[u8]>, head: &[u8]) -> bool {
    head.len() >= 2 && head[0] == 0xF7 && head[1] == 0x02 && is_dvi(name)
}

pub fn head_is_dvi(name: &[u8], head: &[u8]) -> bool {
    head_is_dvi_of(Some(name), head)
}

/// Kind of the name without a compression suffix: "ls.1.gz" -> manual page
fn is_manpage_name(name: &[u8]) -> bool {
    let ext = ext_of(name);
    if is_man_section(ext) {
        return true;
    }
    if !["gz", "bz2", "xz", "zst"].iter().any(|e| ext.eq_ignore_ascii_case(e.as_bytes())) {
        return false;
    }
    is_man_section(ext_of(&name[..name.len() - ext.len() - 1]))
}

/// Rotated logs: "syslog.log.1", "app.log.2.gz"
fn is_rotated_log_name(name: &[u8]) -> bool {
    name.windows(5).position(|w| w == b".log.").is_some_and(|p| name.get(p + 5).is_some_and(u8::is_ascii_digit))
}

fn kind_from_name(n: Option<&[u8]>) -> c_int {
    if is_markdown(n) {
        return MARKDOWN;
    }
    if is_html(n) {
        return HTML;
    }
    if is_org(n) {
        return ORG;
    }
    if is_image(n) {
        return IMAGE;
    }
    if is_pdf(n) || is_postscript(n) || is_dvi(n) {
        return PDF;
    }
    if is_video(n) {
        return VIDEO;
    }
    if is_audio(n) {
        return AUDIO;
    }
    if is_word(n) {
        return DOCUMENT;
    }
    let Some(name) = n else { return TEXT };
    if is_rotated_log_name(name) {
        return LOG;
    }
    if is_manpage_name(name) {
        return MANPAGE;
    }
    let base = glib::basename(name);
    if base.eq_ignore_ascii_case(b"winmail.dat") {
        return MAIL; // TNEF attachment of Outlook mails
    }
    const TOML_NAMES: &[&[u8]] = &[b"Cargo.lock", b"poetry.lock", b"uv.lock", b"pdm.lock", b"Pipfile"];
    const YAML_NAMES: &[&[u8]] = &[b".clang-format", b".clang-tidy", b".yamllint"];
    if TOML_NAMES.contains(&base) {
        return TOML;
    }
    if YAML_NAMES.contains(&base) {
        return YAML;
    }
    let ext = ext_of(name);
    KIND_EXTENSIONS.iter().find(|(e, _)| ext.eq_ignore_ascii_case(e.as_bytes())).map_or(TEXT, |&(_, k)| k)
}

pub fn file_kind_from_name(name: &[u8]) -> c_int {
    kind_from_name(Some(name))
}

fn is_media(kind: c_int) -> bool {
    matches!(kind, IMAGE | PDF | VIDEO | AUDIO)
}

pub fn file_kind_is_media(kind: c_int) -> bool {
    is_media(kind)
}

pub fn file_kind_is_renderable(kind: c_int) -> bool {
    kind != TEXT && kind != BINARY
}

fn is_text_kind(kind: c_int) -> bool {
    // MAIL: messages and mailboxes, m shows their source; TRANSLATION: .po
    // text, .mo files are binary
    matches!(
        kind,
        TEXT | MARKDOWN
            | HTML
            | ORG
            | CSV
            | JSON
            | XML
            | TOML
            | YAML
            | NOTEBOOK
            | DIFF
            | LOG
            | CALENDAR
            | CONTACT
            | DESKTOP
            | MANPAGE
            | RTF
            | MAIL
            | TRANSLATION
    )
}

pub fn file_kind_is_text(kind: c_int) -> bool {
    is_text_kind(kind)
}

pub fn file_kind_label(kind: c_int) -> Option<&'static CStr> {
    // The untranslated names (NC_() in C): shown with g_dpgettext2()
    let label: &CStr = match kind {
        MARKDOWN => nc("file kind", c"Markdown"),
        HTML => nc("file kind", c"HTML"),
        ORG => nc("file kind", c"Org-mode"),
        IMAGE => nc("file kind", c"Image"),
        PDF => nc("file kind", c"PDF"),
        VIDEO => nc("file kind", c"Video"),
        AUDIO => nc("file kind", c"Audio"),
        BINARY => nc("file kind", c"Binary"),
        EXECUTABLE => nc("file kind", c"ELF"),
        DOCUMENT => nc("file kind", c"Document"),
        SPREADSHEET => nc("file kind", c"Spreadsheet"),
        PRESENTATION => nc("file kind", c"Presentation"),
        EBOOK => nc("file kind", c"EPUB"),
        ARCHIVE => nc("file kind", c"Archive"),
        FONT => nc("file kind", c"Font"),
        DATABASE => nc("file kind", c"SQLite"),
        CERTIFICATE => nc("file kind", c"Certificate"),
        CSV => nc("file kind", c"CSV"),
        JSON => nc("file kind", c"JSON"),
        XML => nc("file kind", c"XML"),
        TOML => nc("file kind", c"TOML"),
        YAML => nc("file kind", c"YAML"),
        NOTEBOOK => nc("file kind", c"Jupyter"),
        DIFF => nc("file kind", c"Diff"),
        LOG => nc("file kind", c"Log"),
        CALENDAR => nc("file kind", c"Calendar"),
        CONTACT => nc("file kind", c"vCard"),
        DESKTOP => nc("file kind", c"Desktop Entry"),
        MANPAGE => nc("file kind", c"Man Page"),
        RTF => nc("file kind", c"Rich Text"),
        OLE => nc("file kind", c"Office 97-2003"),
        MAIL => nc("file kind", c"Mail"),
        TRANSLATION => nc("file kind", c"Translations"),
        CLASS => nc("file kind", c"Java Class"),
        WASM => nc("file kind", c"WebAssembly"),
        TORRENT => nc("file kind", c"BitTorrent"),
        PYC => nc("file kind", c"Python Bytecode"),
        TFM => nc("file kind", c"TeX Font Metric"),
        PCAP => nc("file kind", c"Packet Capture"),
        PARQUET => nc("file kind", c"Parquet"),
        _ => return None, // TEXT: the syntax language names it
    };
    Some(label)
}

/// The bytes at off are lit
fn has(head: &[u8], off: usize, lit: &[u8]) -> bool {
    head.get(off..).is_some_and(|h| h.starts_with(lit))
}

/// Offset of the first case-insensitive match of needle in head
fn find_ci(head: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > head.len() {
        return None;
    }
    head.windows(needle.len()).position(|w| w.eq_ignore_ascii_case(needle))
}

/// The bytes look like text: no NUL, valid UTF-8 (a sequence cut by the end
/// of the buffer is fine) or few control characters (legacy 8-bit text)
fn looks_like_text(head: &[u8]) -> bool {
    if head.starts_with(b"\xFF\xFE") || head.starts_with(b"\xFE\xFF") {
        return true; // UTF-16 byte order mark
    }
    let encoding = text_encoding::detect(head).to_bytes();
    if encoding.starts_with(b"UTF-16") {
        return true; // UTF-16 without a mark
    }
    if head.contains(&0) {
        return false;
    }
    let valid = match std::str::from_utf8(head) {
        Ok(_) => head.len(),
        Err(e) => e.valid_up_to(),
    };
    if valid == head.len() || valid + 4 > head.len() {
        return true;
    }
    let controls =
        head.iter().filter(|&&c| c < 0x20 && !matches!(c, b'\t' | b'\n' | b'\r' | 0x0c | 0x08 | 0x1b)).count();
    controls * 32 <= head.len()
}

pub fn file_content_is_text(head: &[u8]) -> bool {
    head.is_empty() || looks_like_text(head)
}

/// Offset of the first non-blank byte, skipping a UTF-8 byte order mark
fn skip_blank(head: &[u8]) -> usize {
    let mut i = if head.starts_with(b"\xEF\xBB\xBF") { 3 } else { 0 };
    while i < head.len() && is_space(head[i]) {
        i += 1;
    }
    i
}

#[path = "file_types_magic.rs"]
mod magic;

/// The kind of a file from its name and its first bytes (empty: an empty
/// file)
pub fn file_kind_detect(name: &[u8], head: &[u8]) -> c_int {
    magic::detect(Some(name), Some(head))
}

/// The kind of the file at path ("": none) from its first bytes, from its
/// name when it cannot be read
pub fn file_kind_of_path(path: &[u8], name: &[u8]) -> c_int {
    use std::io::Read;
    if path.is_empty() {
        return file_kind_from_name(name);
    }
    let Ok(mut file) = std::fs::File::open(glib::path_from_bytes(path)) else { return file_kind_from_name(name) };
    // fread(): as many bytes as it can, to the end or the first error
    let mut head = [0u8; SNIFF_BYTES];
    let mut len = 0;
    while len < SNIFF_BYTES {
        match file.read(&mut head[len..]) {
            Ok(0) => break,
            Ok(n) => len += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    magic::detect(Some(name), Some(&head[..len]))
}

pub fn file_family_of_kind(kind: c_int) -> c_int {
    match kind {
        MARKDOWN | HTML | ORG | PDF | DOCUMENT | SPREADSHEET | PRESENTATION | EBOOK | NOTEBOOK | RTF | OLE | MAIL => {
            FAMILY_DOCUMENTS
        }
        IMAGE => FAMILY_IMAGES,
        VIDEO => FAMILY_VIDEOS,
        AUDIO => FAMILY_AUDIO,
        ARCHIVE => FAMILY_ARCHIVES,
        EXECUTABLE | CLASS | WASM | PYC => FAMILY_PROGRAMS,
        TEXT | CSV | JSON | XML | TOML | YAML | DIFF | LOG | DESKTOP | MANPAGE | TRANSLATION | CALENDAR | CONTACT
        | CERTIFICATE => FAMILY_CODE,
        _ => FAMILY_OTHER,
    }
}

pub fn file_family_from_name(name: &[u8]) -> c_int {
    if ext_of(name).is_empty() {
        FAMILY_OTHER
    } else {
        file_family_of_kind(kind_from_name(Some(name)))
    }
}

/// The translated name of a family, kept for the program
pub fn file_family_name(family: c_int) -> &'static CStr {
    match family {
        FAMILY_DOCUMENTS => tr_static_cstr("Documents"),
        FAMILY_IMAGES => tr_static_cstr("Images"),
        FAMILY_VIDEOS => tr_static_cstr("Videos"),
        FAMILY_AUDIO => tr_static_cstr("Audio"),
        FAMILY_ARCHIVES => tr_static_cstr("Archives"),
        FAMILY_CODE => tr_static_cstr("Text and code"),
        FAMILY_PROGRAMS => tr_static_cstr("Programs"),
        _ => tr_static_cstr("Other"),
    }
}
