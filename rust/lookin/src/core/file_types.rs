//! File type detection, by name and by content (magic numbers) (see
//! src/core/file_types.h). The only I/O is file_kind_of_path().

use crate::gettext::tr_static;
use crate::glib::{self, cstr, is_space, Gboolean};
use std::ffi::{c_char, c_int, CStr};
use crate::core::text_encoding::text_encoding_detect;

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

extern "C" {
    fn g_path_get_basename(file_name: *const c_char) -> *mut c_char;
}

/// The extension of name (after its last dot, a dot-file's leading dot not
/// counted), "" for none
fn ext_of(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&c| c == b'.') {
        Some(dot) if dot > 0 => &name[dot + 1..],
        _ => b"",
    }
}

/// # Safety
/// `name` is NULL or a C string
pub unsafe extern "C" fn file_extension(name: *const c_char) -> *const c_char {
    let Some(n) = cstr(name) else { return c"".as_ptr() };
    match n.iter().rposition(|&c| c == b'.') {
        Some(dot) if dot > 0 => name.add(dot + 1),
        _ => c"".as_ptr(),
    }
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
const RAW_EXTS: &[&str] = &["cr2", "nef", "nrw", "arw", "srf", "sr2", "dng", "orf", "rw2", "pef", "srw", "raf", "3fr", "erf", "kdc", "mos", "iiq"];
const IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "svg", "svgz", "bmp", "ico", "webp", "tiff", "tif", "pnm", "pbm", "pgm", "ppm", "xpm", "xbm", "tga", "icns", "cur", "heic", "heif", "avif", "jxl",
];
const POSTSCRIPT_EXTS: &[&str] = &["ps", "eps", "epsf", "epsi"];
const WORD_EXTS: &[&str] = &["docx", "docm", "dotx", "dotm"];
const VIDEO_EXTS: &[&str] = &["mp4", "m4v", "mkv", "webm", "mov", "qt", "avi", "flv", "wmv", "asf", "ogv", "ts", "mts", "m2ts", "3gp", "vob", "mpg", "mpeg"];
const AUDIO_EXTS: &[&str] = &["mp3", "wav", "wave", "ogg", "oga", "opus", "flac", "aac", "m4a", "wma", "aiff", "aif", "alac", "mid", "midi"];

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
        /// # Safety
        /// `name` is NULL or a C string
        #[no_mangle]
        pub unsafe extern "C" fn $c(name: *const c_char) -> Gboolean {
            $f(cstr(name)) as Gboolean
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

/// # Safety
/// `name` is NULL or a C string
pub unsafe extern "C" fn is_renderable_file(name: *const c_char) -> Gboolean {
    let n = cstr(name);
    (is_markdown(n) || is_html(n) || is_org(n) || is_image(n) || is_pdf(n) || is_postscript(n) || is_dvi(n) || is_video(n) || is_audio(n) || is_word(n)) as Gboolean
}

/// Extensions of the kinds that have no is_*_file() helper
const KIND_EXTENSIONS: &[(&str, c_int)] = &[
    ("odt", DOCUMENT), ("ott", DOCUMENT),
    ("xlsx", SPREADSHEET), ("xlsm", SPREADSHEET), ("xltx", SPREADSHEET), ("xltm", SPREADSHEET), ("ods", SPREADSHEET), ("ots", SPREADSHEET),
    ("pptx", PRESENTATION), ("pptm", PRESENTATION), ("ppsx", PRESENTATION), ("potx", PRESENTATION), ("odp", PRESENTATION), ("otp", PRESENTATION),
    ("epub", EBOOK),
    ("zip", ARCHIVE), ("jar", ARCHIVE), ("war", ARCHIVE), ("ear", ARCHIVE), ("apk", ARCHIVE), ("aar", ARCHIVE), ("whl", ARCHIVE), ("nupkg", ARCHIVE),
    ("vsix", ARCHIVE), ("xpi", ARCHIVE), ("cbz", ARCHIVE), ("tar", ARCHIVE), ("tgz", ARCHIVE), ("gz", ARCHIVE), ("tbz", ARCHIVE), ("tbz2", ARCHIVE),
    ("bz2", ARCHIVE), ("xz", ARCHIVE), ("txz", ARCHIVE), ("lz", ARCHIVE), ("lzma", ARCHIVE), ("zst", ARCHIVE), ("tzst", ARCHIVE), ("7z", ARCHIVE),
    ("rar", ARCHIVE), ("cbr", ARCHIVE), ("deb", ARCHIVE), ("a", ARCHIVE), ("iso", ARCHIVE), ("cpio", ARCHIVE), ("rpm", ARCHIVE), ("cab", ARCHIVE),
    ("lzh", ARCHIVE), ("lha", ARCHIVE), ("xar", ARCHIVE), ("lz4", ARCHIVE), ("Z", ARCHIVE),
    ("ttf", FONT), ("otf", FONT), ("ttc", FONT), ("otc", FONT), ("woff", FONT), ("woff2", FONT),
    ("sqlite", DATABASE), ("sqlite3", DATABASE), ("db", DATABASE), ("db3", DATABASE), ("gpkg", DATABASE), ("mbtiles", DATABASE),
    ("pem", CERTIFICATE), ("crt", CERTIFICATE), ("cer", CERTIFICATE), ("der", CERTIFICATE), ("csr", CERTIFICATE), ("key", CERTIFICATE),
    ("csv", CSV), ("tsv", CSV), ("tab", CSV), ("psv", CSV),
    ("json", JSON), ("jsonl", JSON), ("ndjson", JSON), ("geojson", JSON), ("jsonc", JSON), ("json5", JSON), ("webmanifest", JSON), ("har", JSON),
    ("xml", XML), ("xsd", XML), ("xsl", XML), ("xslt", XML), ("wsdl", XML), ("xaml", XML), ("csproj", XML), ("vbproj", XML), ("fsproj", XML),
    ("vcxproj", XML), ("props", XML), ("targets", XML), ("nuspec", XML), ("resx", XML), ("plist", XML), ("gpx", XML), ("kml", XML), ("rss", XML),
    ("atom", XML), ("opml", XML), ("xlf", XML), ("xliff", XML), ("glade", XML), ("xib", XML), ("storyboard", XML), ("rdf", XML), ("xspf", XML),
    ("xul", XML), ("musicxml", XML), ("fodt", XML), ("fods", XML), ("fodp", XML),
    ("toml", TOML),
    ("yaml", YAML), ("yml", YAML), ("cff", YAML),
    ("ipynb", NOTEBOOK),
    ("diff", DIFF), ("patch", DIFF), ("rej", DIFF),
    ("log", LOG),
    ("ics", CALENDAR), ("ical", CALENDAR), ("ifb", CALENDAR), ("vcs", CALENDAR),
    ("vcf", CONTACT), ("vcard", CONTACT),
    ("desktop", DESKTOP),
    ("rtf", RTF),
    ("eml", MAIL), ("emlx", MAIL), ("mbox", MAIL), ("mbx", MAIL), ("msf", MAIL), ("msg", OLE), ("pst", MAIL), ("ost", MAIL), ("dbx", MAIL),
    // .pot is a gettext template by name; its content decides
    ("doc", OLE), ("dot", OLE), ("xls", OLE), ("xlt", OLE), ("ppt", OLE), ("pps", OLE),
    ("po", TRANSLATION), ("pot", TRANSLATION), ("mo", TRANSLATION), ("gmo", TRANSLATION),
    ("class", CLASS),
    ("wasm", WASM),
    ("torrent", TORRENT),
    ("pyc", PYC), ("pyo", PYC),
    ("tfm", TFM), ("vf", TFM), ("ofm", TFM), ("pfb", TFM),
    ("pcap", PCAP), ("pcapng", PCAP), ("cap", PCAP),
    ("parquet", PARQUET), ("parq", PARQUET), ("pqt", PARQUET),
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

/// # Safety
/// `head` is NULL or holds len bytes
pub unsafe extern "C" fn head_is_postscript(head: *const u8, len: usize) -> Gboolean {
    (!head.is_null() && head_is_ps(std::slice::from_raw_parts(head, len))) as Gboolean
}

fn head_is_dvi_of(name: Option<&[u8]>, head: &[u8]) -> bool {
    head.len() >= 2 && head[0] == 0xF7 && head[1] == 0x02 && is_dvi(name)
}

/// # Safety
/// `name` is NULL or a C string; `head` NULL or holds len bytes
pub unsafe extern "C" fn head_is_dvi(name: *const c_char, head: *const u8, len: usize) -> Gboolean {
    (!head.is_null() && head_is_dvi_of(cstr(name), std::slice::from_raw_parts(head, len))) as Gboolean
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
    let c = glib::cstring(name);
    // SAFETY: a C string; the result is a new string
    let base = unsafe { glib::take(g_path_get_basename(c.as_ptr())) }.unwrap_or_default();
    if base.eq_ignore_ascii_case(b"winmail.dat") {
        return MAIL; // TNEF attachment of Outlook mails
    }
    const TOML_NAMES: &[&[u8]] = &[b"Cargo.lock", b"poetry.lock", b"uv.lock", b"pdm.lock", b"Pipfile"];
    const YAML_NAMES: &[&[u8]] = &[b".clang-format", b".clang-tidy", b".yamllint"];
    if TOML_NAMES.contains(&&base[..]) {
        return TOML;
    }
    if YAML_NAMES.contains(&&base[..]) {
        return YAML;
    }
    let ext = ext_of(name);
    KIND_EXTENSIONS.iter().find(|(e, _)| ext.eq_ignore_ascii_case(e.as_bytes())).map_or(TEXT, |&(_, k)| k)
}

/// # Safety
/// `name` is NULL or a C string
pub unsafe extern "C" fn file_kind_from_name(name: *const c_char) -> c_int {
    kind_from_name(cstr(name))
}

fn is_media(kind: c_int) -> bool {
    matches!(kind, IMAGE | PDF | VIDEO | AUDIO)
}

pub extern "C" fn file_kind_is_media(kind: c_int) -> Gboolean {
    is_media(kind) as Gboolean
}

pub extern "C" fn file_kind_is_renderable(kind: c_int) -> Gboolean {
    (kind != TEXT && kind != BINARY) as Gboolean
}

fn is_text_kind(kind: c_int) -> bool {
    // MAIL: messages and mailboxes, m shows their source; TRANSLATION: .po
    // text, .mo files are binary
    matches!(kind, TEXT | MARKDOWN | HTML | ORG | CSV | JSON | XML | TOML | YAML | NOTEBOOK | DIFF | LOG | CALENDAR | CONTACT | DESKTOP | MANPAGE | RTF | MAIL | TRANSLATION)
}

pub extern "C" fn file_kind_is_text(kind: c_int) -> Gboolean {
    is_text_kind(kind) as Gboolean
}

pub extern "C" fn file_kind_label(kind: c_int) -> *const c_char {
    // The untranslated names (NC_() in C): shown with g_dpgettext2()
    let label: &CStr = match kind {
        MARKDOWN => c"Markdown",
        HTML => c"HTML",
        ORG => c"Org-mode",
        IMAGE => c"Image",
        PDF => c"PDF",
        VIDEO => c"Video",
        AUDIO => c"Audio",
        BINARY => c"Binary",
        EXECUTABLE => c"ELF",
        DOCUMENT => c"Document",
        SPREADSHEET => c"Spreadsheet",
        PRESENTATION => c"Presentation",
        EBOOK => c"EPUB",
        ARCHIVE => c"Archive",
        FONT => c"Font",
        DATABASE => c"SQLite",
        CERTIFICATE => c"Certificate",
        CSV => c"CSV",
        JSON => c"JSON",
        XML => c"XML",
        TOML => c"TOML",
        YAML => c"YAML",
        NOTEBOOK => c"Jupyter",
        DIFF => c"Diff",
        LOG => c"Log",
        CALENDAR => c"Calendar",
        CONTACT => c"vCard",
        DESKTOP => c"Desktop Entry",
        MANPAGE => c"Man Page",
        RTF => c"Rich Text",
        OLE => c"Office 97-2003",
        MAIL => c"Mail",
        TRANSLATION => c"Translations",
        CLASS => c"Java Class",
        WASM => c"WebAssembly",
        TORRENT => c"BitTorrent",
        PYC => c"Python Bytecode",
        TFM => c"TeX Font Metric",
        PCAP => c"Packet Capture",
        PARQUET => c"Parquet",
        _ => return std::ptr::null(), // TEXT: the syntax language names it
    };
    label.as_ptr()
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
    // SAFETY: head holds head.len() bytes; the result is a static name
    let encoding = unsafe { cstr(text_encoding_detect(head.as_ptr(), head.len())) }.unwrap_or_default();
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
    let controls = head.iter().filter(|&&c| c < 0x20 && !matches!(c, b'\t' | b'\n' | b'\r' | 0x0c | 0x08 | 0x1b)).count();
    controls * 32 <= head.len()
}

/// # Safety
/// `head` is NULL or holds len bytes
pub unsafe extern "C" fn file_content_is_text(head: *const u8, len: usize) -> Gboolean {
    (head.is_null() || len == 0 || looks_like_text(std::slice::from_raw_parts(head, len))) as Gboolean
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

/// # Safety
/// `name` is NULL or a C string; `head` NULL or holds len bytes
pub unsafe extern "C" fn file_kind_detect(name: *const c_char, head: *const u8, len: usize) -> c_int {
    let head = if head.is_null() { None } else { Some(std::slice::from_raw_parts(head, len)) };
    magic::detect(cstr(name), head)
}

/// # Safety
/// `path` and `name` are NULL or C strings
pub unsafe extern "C" fn file_kind_of_path(path: *const c_char, name: *const c_char) -> c_int {
    use std::io::Read;
    let Some(p) = cstr(path) else { return file_kind_from_name(name) };
    let Ok(mut file) = std::fs::File::open(glib::path_from_bytes(p)) else { return file_kind_from_name(name) };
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
    magic::detect(cstr(name), Some(&head[..len]))
}

pub extern "C" fn file_family_of_kind(kind: c_int) -> c_int {
    match kind {
        MARKDOWN | HTML | ORG | PDF | DOCUMENT | SPREADSHEET | PRESENTATION | EBOOK | NOTEBOOK | RTF | OLE | MAIL => FAMILY_DOCUMENTS,
        IMAGE => FAMILY_IMAGES,
        VIDEO => FAMILY_VIDEOS,
        AUDIO => FAMILY_AUDIO,
        ARCHIVE => FAMILY_ARCHIVES,
        EXECUTABLE | CLASS | WASM | PYC => FAMILY_PROGRAMS,
        TEXT | CSV | JSON | XML | TOML | YAML | DIFF | LOG | DESKTOP | MANPAGE | TRANSLATION | CALENDAR | CONTACT | CERTIFICATE => FAMILY_CODE,
        _ => FAMILY_OTHER,
    }
}

/// # Safety
/// `name` is NULL or a C string
pub unsafe extern "C" fn file_family_from_name(name: *const c_char) -> c_int {
    match cstr(name) {
        Some(n) if !ext_of(n).is_empty() => file_family_of_kind(kind_from_name(Some(n))),
        _ => FAMILY_OTHER,
    }
}

pub extern "C" fn file_family_name(family: c_int) -> *const c_char {
    tr_static(match family {
        FAMILY_DOCUMENTS => "Documents",
        FAMILY_IMAGES => "Images",
        FAMILY_VIDEOS => "Videos",
        FAMILY_AUDIO => "Audio",
        FAMILY_ARCHIVES => "Archives",
        FAMILY_CODE => "Text and code",
        FAMILY_PROGRAMS => "Programs",
        _ => "Other",
    })
}
