//! File type detection, by name and by content (magic numbers) (see
//! core/file_types.rs). The only I/O is file_kind_of_path().

#![forbid(unsafe_code)]

use crate::core::text_encoding;
use crate::gettext::{nc, tr_static};
use crate::glib::{self, is_space};

/// Number of leading bytes file_kind_detect() needs
pub const FILE_SNIFF_BYTES: usize = 4096;

/// The kind of a file, from its name and its first bytes
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FileKind {
    Text,
    Markdown,
    Html,
    Org,
    Image,
    Pdf,
    Video,
    Audio,
    Binary,
    Executable,
    Document,
    Spreadsheet,
    Presentation,
    Ebook,
    Archive,
    Font,
    Database,
    Certificate,
    Csv,
    Json,
    Xml,
    Toml,
    Yaml,
    Notebook,
    Diff,
    Log,
    Calendar,
    Contact,
    Desktop,
    Manpage,
    Rtf,
    Ole,
    Mail,
    Translation,
    Class,
    Wasm,
    Torrent,
    Pyc,
    Tfm,
    Pcap,
    Parquet,
    Pe,
    MachO,
    Subtitles,
    Numpy,
    Model,
    Comic,
    Plist,
    Shortcut,
    Bibliography,
    Playlist,
    Track,
    Rst,
    AsciiDoc,
    Layered,
    Iwork,
    Har,
    Avro,
    Arrow,
    Orc,
    Hdf5,
    Metafile,
    Graphviz,
}

impl FileKind {
    pub const ALL: [FileKind; 63] = [
        FileKind::Text,
        FileKind::Markdown,
        FileKind::Html,
        FileKind::Org,
        FileKind::Image,
        FileKind::Pdf,
        FileKind::Video,
        FileKind::Audio,
        FileKind::Binary,
        FileKind::Executable,
        FileKind::Document,
        FileKind::Spreadsheet,
        FileKind::Presentation,
        FileKind::Ebook,
        FileKind::Archive,
        FileKind::Font,
        FileKind::Database,
        FileKind::Certificate,
        FileKind::Csv,
        FileKind::Json,
        FileKind::Xml,
        FileKind::Toml,
        FileKind::Yaml,
        FileKind::Notebook,
        FileKind::Diff,
        FileKind::Log,
        FileKind::Calendar,
        FileKind::Contact,
        FileKind::Desktop,
        FileKind::Manpage,
        FileKind::Rtf,
        FileKind::Ole,
        FileKind::Mail,
        FileKind::Translation,
        FileKind::Class,
        FileKind::Wasm,
        FileKind::Torrent,
        FileKind::Pyc,
        FileKind::Tfm,
        FileKind::Pcap,
        FileKind::Parquet,
        FileKind::Pe,
        FileKind::MachO,
        FileKind::Subtitles,
        FileKind::Numpy,
        FileKind::Model,
        FileKind::Comic,
        FileKind::Plist,
        FileKind::Shortcut,
        FileKind::Bibliography,
        FileKind::Playlist,
        FileKind::Track,
        FileKind::Rst,
        FileKind::AsciiDoc,
        FileKind::Layered,
        FileKind::Iwork,
        FileKind::Har,
        FileKind::Avro,
        FileKind::Arrow,
        FileKind::Orc,
        FileKind::Hdf5,
        FileKind::Metafile,
        FileKind::Graphviz,
    ];
}

/// A family of file kinds
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FileFamily {
    Documents,
    Images,
    Videos,
    Audio,
    Archives,
    Code,
    Programs,
    Other,
}

impl FileFamily {
    pub const ALL: [FileFamily; 8] = [
        FileFamily::Documents,
        FileFamily::Images,
        FileFamily::Videos,
        FileFamily::Audio,
        FileFamily::Archives,
        FileFamily::Code,
        FileFamily::Programs,
        FileFamily::Other,
    ];
}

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
fn is_djvu(n: Option<&[u8]>) -> bool {
    ext_in(n, &["djvu", "djv"])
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
    is_djvu_file => is_djvu,
    is_word_document_file => is_word,
    is_video_file => is_video,
    is_audio_file => is_audio,
}

pub fn is_renderable_file(name: &[u8]) -> bool {
    let n = Some(name);
    is_markdown(n)
        || is_html(n)
        || is_org(n)
        || matches!(file_kind_from_name(name), FileKind::Rst | FileKind::AsciiDoc)
        || is_image(n)
        || is_pdf(n)
        || is_postscript(n)
        || is_dvi(n)
        || is_djvu(n)
        || is_video(n)
        || is_audio(n)
        || is_word(n)
}

/// Extensions of the kinds that have no is_*_file() helper
const KIND_EXTENSIONS: &[(&str, FileKind)] = &[
    ("odt", FileKind::Document),
    ("ott", FileKind::Document),
    ("xlsx", FileKind::Spreadsheet),
    ("xlsm", FileKind::Spreadsheet),
    ("xltx", FileKind::Spreadsheet),
    ("xltm", FileKind::Spreadsheet),
    ("ods", FileKind::Spreadsheet),
    ("ots", FileKind::Spreadsheet),
    ("pptx", FileKind::Presentation),
    ("pptm", FileKind::Presentation),
    ("ppsx", FileKind::Presentation),
    ("potx", FileKind::Presentation),
    ("odp", FileKind::Presentation),
    ("otp", FileKind::Presentation),
    ("epub", FileKind::Ebook),
    ("fb2", FileKind::Ebook),
    ("fbz", FileKind::Ebook),
    ("mobi", FileKind::Ebook),
    ("prc", FileKind::Ebook),
    ("azw", FileKind::Ebook),
    ("azw3", FileKind::Ebook),
    ("zip", FileKind::Archive),
    ("jar", FileKind::Archive),
    ("war", FileKind::Archive),
    ("ear", FileKind::Archive),
    ("apk", FileKind::Archive),
    ("aar", FileKind::Archive),
    ("whl", FileKind::Archive),
    ("nupkg", FileKind::Archive),
    ("vsix", FileKind::Archive),
    ("xpi", FileKind::Archive),
    ("tar", FileKind::Archive),
    ("tgz", FileKind::Archive),
    ("gz", FileKind::Archive),
    ("tbz", FileKind::Archive),
    ("tbz2", FileKind::Archive),
    ("bz2", FileKind::Archive),
    ("xz", FileKind::Archive),
    ("txz", FileKind::Archive),
    ("lz", FileKind::Archive),
    ("lzma", FileKind::Archive),
    ("zst", FileKind::Archive),
    ("tzst", FileKind::Archive),
    ("7z", FileKind::Archive),
    ("rar", FileKind::Archive),
    ("deb", FileKind::Archive),
    ("a", FileKind::Archive),
    ("iso", FileKind::Archive),
    ("cpio", FileKind::Archive),
    ("rpm", FileKind::Archive),
    ("cab", FileKind::Archive),
    ("lzh", FileKind::Archive),
    ("lha", FileKind::Archive),
    ("xar", FileKind::Archive),
    ("lz4", FileKind::Archive),
    ("Z", FileKind::Archive),
    ("ttf", FileKind::Font),
    ("otf", FileKind::Font),
    ("ttc", FileKind::Font),
    ("otc", FileKind::Font),
    ("woff", FileKind::Font),
    ("woff2", FileKind::Font),
    ("sqlite", FileKind::Database),
    ("sqlite3", FileKind::Database),
    ("db", FileKind::Database),
    ("db3", FileKind::Database),
    ("gpkg", FileKind::Database),
    ("mbtiles", FileKind::Database),
    ("pem", FileKind::Certificate),
    ("crt", FileKind::Certificate),
    ("cer", FileKind::Certificate),
    ("der", FileKind::Certificate),
    ("csr", FileKind::Certificate),
    ("key", FileKind::Certificate),
    ("csv", FileKind::Csv),
    ("tsv", FileKind::Csv),
    ("tab", FileKind::Csv),
    ("psv", FileKind::Csv),
    ("json", FileKind::Json),
    ("jsonl", FileKind::Json),
    ("ndjson", FileKind::Json),
    ("jsonc", FileKind::Json),
    ("json5", FileKind::Json),
    ("webmanifest", FileKind::Json),
    ("xml", FileKind::Xml),
    ("xsd", FileKind::Xml),
    ("xsl", FileKind::Xml),
    ("xslt", FileKind::Xml),
    ("wsdl", FileKind::Xml),
    ("xaml", FileKind::Xml),
    ("csproj", FileKind::Xml),
    ("vbproj", FileKind::Xml),
    ("fsproj", FileKind::Xml),
    ("vcxproj", FileKind::Xml),
    ("props", FileKind::Xml),
    ("targets", FileKind::Xml),
    ("nuspec", FileKind::Xml),
    ("resx", FileKind::Xml),
    ("plist", FileKind::Xml),
    ("rss", FileKind::Xml),
    ("atom", FileKind::Xml),
    ("opml", FileKind::Xml),
    ("xlf", FileKind::Xml),
    ("xliff", FileKind::Xml),
    ("glade", FileKind::Xml),
    ("xib", FileKind::Xml),
    ("storyboard", FileKind::Xml),
    ("rdf", FileKind::Xml),
    ("xspf", FileKind::Xml),
    ("xul", FileKind::Xml),
    ("musicxml", FileKind::Xml),
    ("fodt", FileKind::Xml),
    ("fods", FileKind::Xml),
    ("fodp", FileKind::Xml),
    ("toml", FileKind::Toml),
    ("yaml", FileKind::Yaml),
    ("yml", FileKind::Yaml),
    ("cff", FileKind::Yaml),
    ("ipynb", FileKind::Notebook),
    ("diff", FileKind::Diff),
    ("patch", FileKind::Diff),
    ("rej", FileKind::Diff),
    ("log", FileKind::Log),
    ("ics", FileKind::Calendar),
    ("ical", FileKind::Calendar),
    ("ifb", FileKind::Calendar),
    ("vcs", FileKind::Calendar),
    ("vcf", FileKind::Contact),
    ("vcard", FileKind::Contact),
    ("desktop", FileKind::Desktop),
    ("rtf", FileKind::Rtf),
    ("eml", FileKind::Mail),
    ("emlx", FileKind::Mail),
    ("mbox", FileKind::Mail),
    ("mbx", FileKind::Mail),
    ("msf", FileKind::Mail),
    ("msg", FileKind::Ole),
    ("pst", FileKind::Mail),
    ("ost", FileKind::Mail),
    ("dbx", FileKind::Mail),
    // .pot is a gettext template by name; its content decides
    ("doc", FileKind::Ole),
    ("dot", FileKind::Ole),
    ("xls", FileKind::Ole),
    ("xlt", FileKind::Ole),
    ("ppt", FileKind::Ole),
    ("pps", FileKind::Ole),
    ("po", FileKind::Translation),
    ("pot", FileKind::Translation),
    ("mo", FileKind::Translation),
    ("gmo", FileKind::Translation),
    ("class", FileKind::Class),
    ("wasm", FileKind::Wasm),
    ("torrent", FileKind::Torrent),
    ("pyc", FileKind::Pyc),
    ("pyo", FileKind::Pyc),
    ("tfm", FileKind::Tfm),
    ("vf", FileKind::Tfm),
    ("ofm", FileKind::Tfm),
    ("pfb", FileKind::Tfm),
    ("pcap", FileKind::Pcap),
    ("pcapng", FileKind::Pcap),
    ("cap", FileKind::Pcap),
    ("parquet", FileKind::Parquet),
    ("parq", FileKind::Parquet),
    ("pqt", FileKind::Parquet),
    ("exe", FileKind::Pe),
    ("dll", FileKind::Pe),
    ("sys", FileKind::Pe),
    ("ocx", FileKind::Pe),
    ("scr", FileKind::Pe),
    ("cpl", FileKind::Pe),
    ("efi", FileKind::Pe),
    ("mui", FileKind::Pe),
    ("dylib", FileKind::MachO),
    ("srt", FileKind::Subtitles),
    ("vtt", FileKind::Subtitles),
    ("ass", FileKind::Subtitles),
    ("ssa", FileKind::Subtitles),
    ("npy", FileKind::Numpy),
    ("npz", FileKind::Numpy),
    ("safetensors", FileKind::Model),
    ("gguf", FileKind::Model),
    ("cbz", FileKind::Comic),
    ("cbr", FileKind::Comic),
    ("cb7", FileKind::Comic),
    ("cbt", FileKind::Comic),
    ("lnk", FileKind::Shortcut),
    ("bib", FileKind::Bibliography),
    ("m3u", FileKind::Playlist),
    ("m3u8", FileKind::Playlist),
    ("pls", FileKind::Playlist),
    ("gpx", FileKind::Track),
    ("kml", FileKind::Track),
    ("geojson", FileKind::Track),
    ("kmz", FileKind::Track),
    ("rst", FileKind::Rst),
    ("rest", FileKind::Rst),
    ("adoc", FileKind::AsciiDoc),
    ("asciidoc", FileKind::AsciiDoc),
    ("psd", FileKind::Layered),
    ("psb", FileKind::Layered),
    ("kra", FileKind::Layered),
    ("ora", FileKind::Layered),
    ("pages", FileKind::Iwork),
    ("numbers", FileKind::Iwork),
    ("har", FileKind::Har),
    ("avro", FileKind::Avro),
    ("arrow", FileKind::Arrow),
    ("feather", FileKind::Arrow),
    ("arrows", FileKind::Arrow),
    ("orc", FileKind::Orc),
    ("h5", FileKind::Hdf5),
    ("hdf5", FileKind::Hdf5),
    ("he5", FileKind::Hdf5),
    ("emf", FileKind::Metafile),
    ("wmf", FileKind::Metafile),
    ("gv", FileKind::Graphviz),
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

pub fn head_is_djvu(head: &[u8]) -> bool {
    head.starts_with(b"AT&TFORM")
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

fn kind_from_name(n: Option<&[u8]>) -> FileKind {
    if is_markdown(n) {
        return FileKind::Markdown;
    }
    if is_html(n) {
        return FileKind::Html;
    }
    if is_org(n) {
        return FileKind::Org;
    }
    if is_image(n) {
        return FileKind::Image;
    }
    if is_pdf(n) || is_postscript(n) || is_dvi(n) || is_djvu(n) {
        return FileKind::Pdf;
    }
    if is_video(n) {
        return FileKind::Video;
    }
    if is_audio(n) {
        return FileKind::Audio;
    }
    if is_word(n) {
        return FileKind::Document;
    }
    let Some(name) = n else { return FileKind::Text };
    if is_rotated_log_name(name) {
        return FileKind::Log;
    }
    if is_manpage_name(name) {
        return FileKind::Manpage;
    }
    let base = glib::basename(name);
    if base.eq_ignore_ascii_case(b"winmail.dat") {
        return FileKind::Mail; // TNEF attachment of Outlook mails
    }
    const TOML_NAMES: &[&[u8]] = &[b"Cargo.lock", b"poetry.lock", b"uv.lock", b"pdm.lock", b"Pipfile"];
    const YAML_NAMES: &[&[u8]] = &[b".clang-format", b".clang-tidy", b".yamllint"];
    if TOML_NAMES.contains(&base) {
        return FileKind::Toml;
    }
    if YAML_NAMES.contains(&base) {
        return FileKind::Yaml;
    }
    let ext = ext_of(name);
    KIND_EXTENSIONS.iter().find(|(e, _)| ext.eq_ignore_ascii_case(e.as_bytes())).map_or(FileKind::Text, |&(_, k)| k)
}

pub fn file_kind_from_name(name: &[u8]) -> FileKind {
    kind_from_name(Some(name))
}

impl FileKind {
    pub fn is_media(self) -> bool {
        matches!(self, FileKind::Image | FileKind::Pdf | FileKind::Video | FileKind::Audio)
    }

    pub fn is_renderable(self) -> bool {
        self != FileKind::Text && self != FileKind::Binary
    }

    pub fn is_text(self) -> bool {
        // FileKind::Mail: messages and mailboxes, m shows their source; FileKind::Translation: .po
        // text, .mo files are binary
        matches!(
            self,
            FileKind::Text
                | FileKind::Markdown
                | FileKind::Html
                | FileKind::Org
                | FileKind::Rst
                | FileKind::AsciiDoc
                | FileKind::Csv
                | FileKind::Json
                | FileKind::Xml
                | FileKind::Toml
                | FileKind::Yaml
                | FileKind::Notebook
                | FileKind::Diff
                | FileKind::Log
                | FileKind::Calendar
                | FileKind::Contact
                | FileKind::Desktop
                | FileKind::Manpage
                | FileKind::Rtf
                | FileKind::Mail
                | FileKind::Translation
                | FileKind::Subtitles
                | FileKind::Graphviz
        )
    }

    pub fn label(self) -> Option<&'static str> {
        // The untranslated names (NC_() in C): shown with g_dpgettext2()
        let label: &str = match self {
            FileKind::Markdown => nc("file kind", "Markdown"),
            FileKind::Html => nc("file kind", "HTML"),
            FileKind::Org => nc("file kind", "Org-mode"),
            FileKind::Image => nc("file kind", "Image"),
            FileKind::Pdf => nc("file kind", "PDF"),
            FileKind::Video => nc("file kind", "Video"),
            FileKind::Audio => nc("file kind", "Audio"),
            FileKind::Binary => nc("file kind", "Binary"),
            FileKind::Executable => nc("file kind", "ELF"),
            FileKind::Document => nc("file kind", "Document"),
            FileKind::Spreadsheet => nc("file kind", "Spreadsheet"),
            FileKind::Presentation => nc("file kind", "Presentation"),
            FileKind::Ebook => nc("file kind", "E-book"),
            FileKind::Archive => nc("file kind", "Archive"),
            FileKind::Font => nc("file kind", "Font"),
            FileKind::Database => nc("file kind", "SQLite"),
            FileKind::Certificate => nc("file kind", "Certificate"),
            FileKind::Csv => nc("file kind", "CSV"),
            FileKind::Json => nc("file kind", "JSON"),
            FileKind::Xml => nc("file kind", "XML"),
            FileKind::Toml => nc("file kind", "TOML"),
            FileKind::Yaml => nc("file kind", "YAML"),
            FileKind::Notebook => nc("file kind", "Jupyter"),
            FileKind::Diff => nc("file kind", "Diff"),
            FileKind::Log => nc("file kind", "Log"),
            FileKind::Calendar => nc("file kind", "Calendar"),
            FileKind::Contact => nc("file kind", "vCard"),
            FileKind::Desktop => nc("file kind", "Desktop Entry"),
            FileKind::Manpage => nc("file kind", "Man Page"),
            FileKind::Rtf => nc("file kind", "Rich Text"),
            FileKind::Ole => nc("file kind", "Office 97-2003"),
            FileKind::Mail => nc("file kind", "Mail"),
            FileKind::Translation => nc("file kind", "Translations"),
            FileKind::Class => nc("file kind", "Java Class"),
            FileKind::Wasm => nc("file kind", "WebAssembly"),
            FileKind::Torrent => nc("file kind", "BitTorrent"),
            FileKind::Pyc => nc("file kind", "Python Bytecode"),
            FileKind::Tfm => nc("file kind", "TeX Font Metric"),
            FileKind::Pcap => nc("file kind", "Packet Capture"),
            FileKind::Parquet => nc("file kind", "Parquet"),
            FileKind::Pe => nc("file kind", "Windows Program"),
            FileKind::MachO => nc("file kind", "macOS Program"),
            FileKind::Subtitles => nc("file kind", "Subtitles"),
            FileKind::Numpy => nc("file kind", "NumPy Array"),
            FileKind::Model => nc("file kind", "Model Weights"),
            FileKind::Comic => nc("file kind", "Comic Book"),
            FileKind::Plist => nc("file kind", "Property List"),
            FileKind::Shortcut => nc("file kind", "Windows Shortcut"),
            FileKind::Bibliography => nc("file kind", "Bibliography"),
            FileKind::Playlist => nc("file kind", "Playlist"),
            FileKind::Track => nc("file kind", "Track"),
            FileKind::Rst => nc("file kind", "reStructuredText"),
            FileKind::AsciiDoc => nc("file kind", "AsciiDoc"),
            FileKind::Layered => nc("file kind", "Layered Image"),
            FileKind::Iwork => nc("file kind", "iWork"),
            FileKind::Har => nc("file kind", "HTTP Archive"),
            FileKind::Avro => nc("file kind", "Avro"),
            FileKind::Arrow => nc("file kind", "Arrow"),
            FileKind::Orc => nc("file kind", "ORC"),
            FileKind::Hdf5 => nc("file kind", "HDF5"),
            FileKind::Metafile => nc("file kind", "Windows Drawing"),
            FileKind::Graphviz => nc("file kind", "Graphviz Diagram"),
            _ => return None, // FileKind::Text: the syntax language names it
        };
        Some(label)
    }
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
    let encoding = text_encoding::detect(head).as_bytes();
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
pub fn file_kind_detect(name: &[u8], head: &[u8]) -> FileKind {
    magic::detect(Some(name), Some(head))
}

/// The kind of the file at path ("": none) from its first bytes, from its
/// name when it cannot be read
pub fn file_kind_of_path(path: &[u8], name: &[u8]) -> FileKind {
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

impl FileKind {
    pub fn family(self) -> FileFamily {
        match self {
            FileKind::Markdown
            | FileKind::Html
            | FileKind::Org
            | FileKind::Rst
            | FileKind::AsciiDoc
            | FileKind::Pdf
            | FileKind::Document
            | FileKind::Spreadsheet
            | FileKind::Presentation
            | FileKind::Ebook
            | FileKind::Notebook
            | FileKind::Rtf
            | FileKind::Ole
            | FileKind::Mail
            | FileKind::Comic
            | FileKind::Bibliography
            | FileKind::Iwork => FileFamily::Documents,
            FileKind::Image | FileKind::Layered | FileKind::Metafile | FileKind::Graphviz => FileFamily::Images,
            FileKind::Video => FileFamily::Videos,
            FileKind::Audio | FileKind::Playlist => FileFamily::Audio,
            FileKind::Archive => FileFamily::Archives,
            FileKind::Executable
            | FileKind::Class
            | FileKind::Wasm
            | FileKind::Pyc
            | FileKind::Pe
            | FileKind::MachO => FileFamily::Programs,
            FileKind::Text
            | FileKind::Csv
            | FileKind::Json
            | FileKind::Xml
            | FileKind::Toml
            | FileKind::Yaml
            | FileKind::Diff
            | FileKind::Log
            | FileKind::Desktop
            | FileKind::Manpage
            | FileKind::Translation
            | FileKind::Calendar
            | FileKind::Contact
            | FileKind::Certificate
            | FileKind::Subtitles
            | FileKind::Plist
            | FileKind::Har => FileFamily::Code,
            _ => FileFamily::Other,
        }
    }
}

pub fn file_family_from_name(name: &[u8]) -> FileFamily {
    if ext_of(name).is_empty() {
        FileFamily::Other
    } else {
        kind_from_name(Some(name)).family()
    }
}

impl FileFamily {
    /// The translated name of a family, kept for the program
    pub fn name(self) -> &'static str {
        match self {
            FileFamily::Documents => tr_static("Documents"),
            FileFamily::Images => tr_static("Images"),
            FileFamily::Videos => tr_static("Videos"),
            FileFamily::Audio => tr_static("Audio"),
            FileFamily::Archives => tr_static("Archives"),
            FileFamily::Code => tr_static("Text and code"),
            FileFamily::Programs => tr_static("Programs"),
            _ => tr_static("Other"),
        }
    }
}
