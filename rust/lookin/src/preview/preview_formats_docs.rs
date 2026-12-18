//! The document and binary builders of preview_formats
//! (preview/preview_formats.rs): certificates, catalogs, databases,
//! fonts, office documents, notebooks, manual pages, ELF files, mail and
//! the other binary formats.

use super::{
    cprintf, get_contents, is_opendocument, new_mono, new_source, new_source_take, note_truncated_text, set_error, set_label_width, set_pages,
    titled_body, Doc, GStr, PreviewInput, Table, IO_ERROR_INVALID_DATA, IO_ERROR_NOT_SUPPORTED, MAX_TEXT, SOURCE_HTML, SOURCE_MARKDOWN,
};
use crate::preview::preview_doc::{self as pd, PreviewDoc};
use crate::formats::{
    cert_view, class_info, elf_info, sqlite_view, font_info, gettext_view, man_view, notebook, parquet_view, pcap_info, pyc_info, tfm_info, torrent_info, wasm_info,
};
use crate::gettext::{ntr, tr};
use crate::glib::{self, Gboolean};
use crate::mail::mail_store;
use crate::mail::mail_view::MAIL_VIEW_MAX_PART;
use crate::office::{docx, epub, odf, odp_reader, odt_reader, pptx, rtf, spreadsheet};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;
use crate::mail::mail_box::{mail_box_looks_like, MailBoxEntry, mail_box_message, mail_box_scan};
use crate::mail::mail_message::mail_message_parse;
use crate::mail::mail_tnef::{mail_tnef_looks_like, mail_tnef_read};
use crate::mail::mail_view::{mail_view_format_date, mail_view_message};
use crate::office::office97::office97_preview;
use crate::preview::preview_doc::{preview_doc_add_font_file, preview_doc_add_font_span};

/// ODP_MAX_DRAWN, PPTX_MAX_DRAWN, OFFICE97_MAX_DRAWN
const MAX_DRAWN: c_uint = 20;
use crate::mail::mail_store::MAIL_STORE_HEADER_BYTES;
use crate::formats::elf_info::ELF_INFO_LABEL_WIDTH;

extern "C" {
    fn g_get_real_time() -> i64;
    fn g_clear_error(error: *mut *mut c_void);
    fn g_file_new_for_path(path: *const c_char) -> *mut c_void;
    fn g_file_read(file: *mut c_void, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut c_void;
    fn g_zlib_decompressor_new(format: c_int) -> *mut c_void;
    fn g_converter_input_stream_new(base: *mut c_void, converter: *mut c_void) -> *mut c_void;
    fn g_input_stream_read_all(
        stream: *mut c_void,
        buffer: *mut c_void,
        count: usize,
        bytes_read: *mut usize,
        cancellable: *mut c_void,
        error: *mut *mut c_void,
    ) -> Gboolean;
    fn g_mapped_file_new(path: *const c_char, writable: Gboolean, error: *mut *mut c_void) -> *mut c_void;
    fn g_mapped_file_get_length(file: *mut c_void) -> usize;
    fn g_mapped_file_get_contents(file: *mut c_void) -> *const u8;
    fn g_mapped_file_unref(file: *mut c_void);
}

/// G_ZLIB_COMPRESSOR_FORMAT_GZIP
const ZLIB_FORMAT_GZIP: c_int = 1;

// --- Certificates and keys ---

pub(super) unsafe fn build_certificate(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let (data, len) = if !input.text.is_null() {
        // g_strndup(): the bytes after a NUL are NULs
        let text = std::slice::from_raw_parts(input.text.cast::<u8>(), input.text_len);
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        let mut copy = text[..end].to_vec();
        copy.resize(text.len(), 0);
        (copy, input.text_len)
    } else {
        let Some((data, len)) = get_contents(input.path, error) else { return null_mut() };
        (std::slice::from_raw_parts(data.ptr().cast::<u8>(), len).to_vec(), len)
    };
    let body = Doc::new();
    if let Err(message) = cert_view::cert_view_append(&mut pd::DocWriter::from_raw(body.0), &data[..len], g_get_real_time() / 1_000_000) {
        set_error(error, IO_ERROR_INVALID_DATA, glib::cstring(&message).as_ptr());
        return null_mut();
    }
    titled_body(input, if input.text.is_null() { c"DER".as_ptr() } else { c"PEM".as_ptr() }, body.0)
}

// --- gettext catalogs ---

pub(super) unsafe fn build_translation(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let catalog = if !input.text.is_null() {
        let text = if input.text_len == 0 { &[][..] } else { std::slice::from_raw_parts(input.text.cast::<u8>(), input.text_len) };
        gettext_view::gettext_parse_po(text)
    } else {
        let contents = if input.size > 64 * 1024 * 1024 { None } else { get_contents(input.path, error) };
        let Some((data, len)) = contents else {
            if !error.is_null() && (*error).is_null() {
                set_error(error, IO_ERROR_INVALID_DATA, tr("catalog too large").as_ptr());
            }
            return null_mut();
        };
        let bytes = if len == 0 { &[][..] } else { std::slice::from_raw_parts(data.ptr().cast::<u8>(), len) };
        gettext_view::gettext_parse_mo(bytes)
    };
    let catalog = match catalog {
        Ok(catalog) => catalog,
        Err(message) => {
            set_error(error, IO_ERROR_INVALID_DATA, glib::cstring(&message).as_ptr());
            return null_mut();
        }
    };
    let doc = new_mono();
    let size = super::size_text(input.size);
    let format = if input.text.is_null() { tr("gettext compiled translations (.mo) · %s") } else { tr("gettext translations (.po) · %s") };
    let subtitle = cprintf!(format, size.ptr());
    pd::preview_doc_title(doc, input.name, subtitle.ptr());
    note_truncated_text(doc, input);
    gettext_view::gettext_view_append(&mut pd::DocWriter::from_raw(doc), &catalog);
    doc
}

// --- SQLite databases, Apache Parquet ---

pub(super) unsafe fn build_database(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let body = Doc::new();
    let path = glib::cstr(input.path).unwrap_or_default();
    if let Err(e) = sqlite_view::sqlite_view_append(&mut pd::DocWriter::from_raw(body.0), path, super::bytes(input.head, input.head_len)) {
        give_error(error, e);
        return null_mut();
    }
    titled_body(input, tr("SQLite database").as_ptr(), body.0)
}

/// Hands a GError over to error (NULL: dropped)
///
/// # Safety
/// `error` is NULL or a GError location holding NULL.
unsafe fn give_error(error: *mut *mut c_void, e: gtk4::glib::Error) {
    use gtk4::glib::translate::IntoGlibPtr;
    if !error.is_null() {
        *error = IntoGlibPtr::<*mut gtk4::glib::ffi::GError>::into_glib_ptr(e).cast();
    }
}

/// Apache Parquet: only the footer and the first pages are read
pub(super) unsafe fn build_parquet(input: &PreviewInput, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    use gtk4::glib::translate::{from_glib_full, from_glib_none};
    let body = Doc::new();
    let file: gtk4::gio::File = from_glib_full(g_file_new_for_path(input.path).cast::<gtk4::gio::ffi::GFile>());
    let cancellable: Option<gtk4::gio::Cancellable> = from_glib_none(cancellable.cast::<gtk4::gio::ffi::GCancellable>());
    if let Err(e) = parquet_view::parquet_view_append_file(&mut pd::DocWriter::from_raw(body.0), &file, cancellable.as_ref()) {
        give_error(error, e);
        return null_mut();
    }
    titled_body(input, tr("Apache Parquet").as_ptr(), body.0)
}

// --- Fonts ---

// TRANSLATORS: a pangram of your language for the font sample
fn font_sample() -> std::ffi::CString { tr("The quick brown fox jumps over the lazy dog") }

pub(super) unsafe fn build_font(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    use gtk4::glib::translate::from_glib_full;
    let file: gtk4::gio::File = from_glib_full(g_file_new_for_path(input.path).cast::<gtk4::gio::ffi::GFile>());
    match font_info::font_info_read_file(&file) {
        Ok(info) => font_doc(input, &info),
        Err(e) => {
            give_error(error, e);
            null_mut()
        }
    }
}

unsafe fn font_doc(input: &PreviewInput, info: &font_info::FontInfo) -> *mut PreviewDoc {
    let doc = pd::preview_doc_new();
    pd::set_monospace(doc);
    let mut w = pd::DocWriter::from_raw(doc);
    let size = super::size_text(input.size);
    let weight = font_info::font_info_weight_name(info.weight).map(std::ffi::CStr::to_bytes);
    let style = info.style.as_deref().or(weight);
    let subtitle = match style {
        None => glib::printf_strs(&tr("%1$s font · %2$s"), &[&info.format, size.bytes()]),
        // TRANSLATORS: "%1$s font" names the format, e.g. "TrueType font"
        Some(style) => glib::printf_strs(&tr("%1$s font · %2$s · %3$s"), &[&info.format, style, size.bytes()]),
    };
    w.title(info.family.as_deref().unwrap_or(glib::cstr(input.name).unwrap_or_default()), Some(&subtitle));
    let field = |w: &mut pd::DocWriter, label: std::ffi::CString, value: &Option<Vec<u8>>| w.field(label.as_bytes(), value.as_deref().unwrap_or_default());
    field(&mut w, tr("Full name"), &info.full_name);
    field(&mut w, tr("Version"), &info.version);
    field(&mut w, tr("Designer"), &info.designer);
    field(&mut w, tr("Foundry"), &info.manufacturer);
    if info.n_glyphs > 0 {
        w.field(tr("Glyphs").as_bytes(), &pd::count_text(info.n_glyphs as u64));
    }
    if info.n_fonts > 1 {
        w.field(tr("Fonts").as_bytes(), &glib::printf_u(&tr("%u (the first one is shown)"), &[info.n_fonts]));
    }
    field(&mut w, tr("Copyright"), &info.copyright);
    field(&mut w, tr("License URL"), &info.license_url);

    let Some(family) = &info.family else {
        w.note(tr("\nNo sample: the font names cannot be read (WOFF2 tables are compressed).").as_bytes());
        return doc;
    };
    // Samples in the font itself: family, weight and slant from the file
    preview_doc_add_font_file(doc, input.path);
    let mut face = family.clone();
    face.extend_from_slice(b", ");
    face.extend_from_slice(weight.unwrap_or(b"Regular"));
    if let Some(style) = style {
        if style.windows(6).any(|w| w == b"Italic") || style.windows(7).any(|w| w == b"Oblique") {
            face.extend_from_slice(b" Italic");
        }
    }
    const SIZES: [c_int; 5] = [12, 18, 24, 36, 48];
    const LINES: [&str; 3] = ["ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz", "0123456789 .,;:!? &@#%$€ ()[]{} «»“”"];
    w.section(tr("Sample").as_bytes());
    let font_line = |w: &mut pd::DocWriter, text: &[u8], size: c_int| {
        let start = w.offset();
        w.append_styled(pd::STYLE_PLAIN, text);
        let mut desc = face.clone();
        desc.extend_from_slice(format!(" {size}").as_bytes());
        preview_doc_add_font_span(w.as_ptr(), start, w.offset(), glib::cstring(&desc).as_ptr());
        w.append(b"\n");
    };
    for line in LINES {
        font_line(&mut w, line.as_bytes(), 20);
    }
    w.append(b"\n");
    let sample = font_sample();
    for size in SIZES {
        w.append_styled(pd::STYLE_DIM, format!("{size:2}  ").as_bytes());
        font_line(&mut w, sample.as_bytes(), size);
    }
    if let Some(license) = &info.license {
        w.section(tr("License").as_bytes());
        let license = String::from_utf8_lossy(license);
        let shown: String = license.chars().take(600).collect();
        w.append_styled(pd::STYLE_DIM, shown.as_bytes());
        if license.chars().count() > 600 {
            w.append_styled(pd::STYLE_DIM, "…".as_bytes());
        }
        w.append(b"\n");
    }
    doc
}

// --- Rich Text Format, e-books, presentations ---

/// The text of the input, or the whole file when the text was cut (up to
/// 32 MiB); none when the file cannot be read
unsafe fn whole_text(input: &PreviewInput, error: *mut *mut c_void) -> Option<(Option<GStr>, *const c_char, usize)> {
    if input.text_truncated != 0 && !input.path.is_null() && input.size <= 32 * 1024 * 1024 {
        let (whole, len) = get_contents(input.path, error)?;
        let text = whole.ptr();
        return Some((Some(whole), text, len));
    }
    Some((None, input.text, input.text_len))
}

pub(super) unsafe fn build_rtf(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let Some((whole, text, len)) = whole_text(input, error) else { return null_mut() };
    let data = if text.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(text.cast::<u8>(), len) };
    let html = match rtf::rtf_to_html(data, MAX_TEXT) {
        Ok(html) => glib::strdup(&html),
        Err(message) => {
            set_error(error, IO_ERROR_INVALID_DATA, glib::cstring(&message).as_ptr());
            null_mut()
        }
    };
    drop(whole);
    new_source_take(SOURCE_HTML, html)
}

pub(super) unsafe fn build_ebook(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    match epub::epub_file_to_html(glib::cstr(input.path).unwrap_or_default(), MAX_TEXT) {
        Ok((html, _)) => new_source_take(SOURCE_HTML, glib::strdup(&html)),
        Err(e) => {
            glib::set_gerror(error, e);
            null_mut()
        }
    }
}

pub(super) unsafe fn build_presentation(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let size = super::size_text(input.size);
    let drawn = if input.whole != 0 { c_uint::MAX } else { MAX_DRAWN };
    let (path, name) = (glib::cstr(input.path).unwrap_or_default(), glib::cstr(input.name).unwrap_or_default());
    let preview = if is_opendocument(input) { odp_reader::odp_file_preview(path, name, glib::cstr(size.ptr()), input.zoom, drawn) } else { pptx::pptx_file_preview(path, name, glib::cstr(size.ptr()), input.zoom, drawn) };
    match preview {
        Ok((doc, _)) => doc.into_raw(),
        Err(e) => {
            glib::set_gerror(error, e);
            null_mut()
        }
    }
}

// --- Spreadsheets ---

const SHEETS_SHOWN: c_uint = 3;
const SHEET_ROWS: c_uint = 300;

pub(super) unsafe fn build_spreadsheet(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let path = glib::cstr(input.path).unwrap_or_default();
    let book = match spreadsheet::spreadsheet_read(path, SHEETS_SHOWN, SHEET_ROWS) {
        Ok(book) => book,
        Err(e) => {
            glib::set_gerror(error, e);
            return null_mut();
        }
    };
    let doc = new_mono();
    let size = super::size_text(input.size);
    let sheets = &book.sheets;
    let n = sheets.len() as c_uint;
    let subtitle = cprintf!(ntr("%1$s · %2$u sheet · %3$s", "%1$s · %2$u sheets · %3$s", n as u64), book.format.as_ptr(), n, size.ptr());
    pd::preview_doc_title(doc, input.name, subtitle.ptr());
    if n > 1 {
        let names: Vec<&[u8]> = sheets.iter().map(|s| &s.name[..]).collect();
        pd::preview_doc_field(doc, tr("Sheets").as_ptr(), glib::cstring(&names.join(" · ".as_bytes())).as_ptr());
    }
    spreadsheet::spreadsheet_append_sheets(&mut pd::DocWriter::from_raw(doc), &book, SHEETS_SHOWN, SHEET_ROWS);
    doc
}

// --- Jupyter notebooks ---

pub(super) unsafe fn build_notebook(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let Some((whole, text, len)) = whole_text(input, error) else { return null_mut() };
    let data = if text.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(text.cast::<u8>(), len) };
    let result = notebook::notebook_to_markdown(data);
    drop(whole);
    let (md, info) = match result {
        Ok(r) => r,
        Err(message) => {
            set_error(error, IO_ERROR_INVALID_DATA, glib::cstring(&message).as_ptr());
            return null_mut();
        }
    };
    let cells = cprintf!(ntr("Jupyter notebook · %1$u cell (%2$u code)", "Jupyter notebook · %1$u cells (%2$u code)", info.n_cells as u64), info.n_cells, info.n_code);
    let mut page = b"*".to_vec();
    page.extend_from_slice(cells.bytes());
    if let Some(kernel) = &info.kernel {
        page.extend_from_slice(" · ".as_bytes());
        page.extend_from_slice(kernel);
    }
    page.extend_from_slice(b"*\n\n");
    page.extend_from_slice(&md);
    new_source(SOURCE_MARKDOWN, &page)
}

// --- Manual pages ---

const MAN_MAX_TEXT: usize = 2 * 1024 * 1024;

/// Start of a gzipped file, decompressed (at most max bytes), valid UTF-8
unsafe fn gunzip_text(path: *const c_char, max: usize, error: *mut *mut c_void) -> Option<GStr> {
    let file = g_file_new_for_path(path);
    let raw = g_file_read(file, null_mut(), error);
    glib::g_object_unref(file);
    if raw.is_null() {
        return None;
    }
    let dec = g_zlib_decompressor_new(ZLIB_FORMAT_GZIP);
    let stream = g_converter_input_stream_new(raw, dec);
    glib::g_object_unref(dec);
    glib::g_object_unref(raw);
    let mut data = vec![0u8; max + 1];
    let mut len = 0;
    let ok = g_input_stream_read_all(stream, data.as_mut_ptr().cast(), max, &mut len, null_mut(), error) != 0;
    glib::g_object_unref(stream);
    if !ok && len == 0 {
        return None;
    }
    g_clear_error(error);
    Some(GStr(glib::g_utf8_make_valid(data.as_ptr().cast(), len as isize)))
}

pub(super) unsafe fn build_manpage(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let unzipped;
    let (text, len) = if input.text.is_null() {
        let head = super::bytes(input.head, input.head_len);
        if head.len() < 2 || head[0] != 0x1F || head[1] != 0x8B {
            set_error(error, IO_ERROR_NOT_SUPPORTED, tr("only gzip-compressed pages can be read").as_ptr());
            return null_mut();
        }
        let Some(text) = gunzip_text(input.path, MAN_MAX_TEXT, error) else { return null_mut() };
        unzipped = text;
        (unzipped.ptr(), unzipped.bytes().len())
    } else {
        (input.text, input.text_len)
    };
    let doc = pd::preview_doc_new();
    pd::set_monospace(doc);
    let text = if text.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(text.cast(), len) };
    if !man_view::man_view_append(&mut pd::DocWriter::from_raw(doc), text) {
        pd::preview_doc_free(doc);
        set_error(error, IO_ERROR_INVALID_DATA, tr("not a manual page").as_ptr());
        return null_mut();
    }
    doc
}

// --- ELF executables, libraries, objects ---

pub(super) unsafe fn build_elf(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let info = match elf_info::elf_info_read_file(glib::cstr(input.path).unwrap_or_default()) {
        Ok(info) => info,
        Err(why) => {
            set_error(error, IO_ERROR_INVALID_DATA, glib::cstring(&why).as_ptr());
            return null_mut();
        }
    };
    let doc = new_mono();
    set_label_width(doc, ELF_INFO_LABEL_WIDTH as c_int);
    let size = super::size_text(input.size);
    let subtitle = cprintf!(c"%s · %s", elf_info::elf_info_type_name(&info).as_ptr(), size.ptr());
    pd::preview_doc_title(doc, input.name, subtitle.ptr());

    // Field lines: label padded to ELF_INFO_LABEL_WIDTH; list items start with
    // two spaces; any other non-empty line is a section title
    let summary = elf_info::elf_info_format(&info);
    let lines: Vec<&[u8]> = summary.split(|&c| c == b'\n').collect();
    for (i, line) in lines.iter().enumerate() {
        if i + 1 == lines.len() && line.is_empty() {
            break;
        }
        // The label width counts characters (translated labels)
        let mut end = None;
        if line.len() > ELF_INFO_LABEL_WIDTH && line[0] != b' ' {
            let e = match std::str::from_utf8(line) {
                Ok(s) if glib::utf8_valid(line) && s.chars().count() > ELF_INFO_LABEL_WIDTH => s.char_indices().nth(ELF_INFO_LABEL_WIDTH).map_or(line.len(), |(i, _)| i),
                _ => ELF_INFO_LABEL_WIDTH,
            };
            if line[e - 1] == b' ' && line[e] == b' ' {
                end = Some(e);
            }
        }
        if let Some(end) = end {
            pd::preview_doc_append(doc, pd::STYLE_DIM, glib::cstring(&line[..end]).as_ptr());
            pd::append(doc, &line[end..]);
        } else if !line.is_empty() && line[0] != b' ' {
            pd::preview_doc_append(doc, pd::STYLE_SECTION, glib::cstring(line).as_ptr());
        } else {
            pd::append(doc, line);
        }
        pd::append(doc, b"\n");
    }
    doc
}

// --- Mail ---

const MAIL_MAX_FILE: usize = 32 * 1024 * 1024;
const MAILBOX_ROWS_SHOWN: c_uint = 500;

unsafe fn mailbox_row(table: &Table, e: &MailBoxEntry, number: c_uint) {
    let num = cprintf!(c"%u", number);
    let date = glib::cstring(&mail_view_format_date(e.date).unwrap_or_default());
    let size = super::size_text(e.length as i64);
    let (no_subject, yes) = (tr("(no subject)"), tr("yes"));
    let from = glib::cstring(e.from.as_deref().unwrap_or_default());
    let subject = e.subject.as_deref().map_or(no_subject, glib::cstring);
    let attachments = if e.attachments { yes.as_ptr() } else { c"".as_ptr() };
    table.row(&[num.ptr(), date.as_ptr(), from.as_ptr(), subject.as_ptr(), size.ptr(), attachments]);
}

/// An mbox: the message list (page 0), then one message per page
unsafe fn build_mailbox(input: &PreviewInput, data: *const c_char, len: usize) -> *mut PreviewDoc {
    let bytes = super::bytes(data, len);
    let mailbox = mail_box_scan(bytes);
    let entries = mailbox.as_ref().map_or(&[][..], |m| &m.entries[..]);
    let n = entries.len() as c_uint;
    let size = super::size_text(input.size);
    let doc;
    if input.page > 0 && input.page <= n {
        let mailbox = mailbox.as_ref().expect("entries come from a scan");
        let msg = mail_box_message(mailbox, input.page - 1, bytes, MAIL_VIEW_MAX_PART);
        let more = if mailbox.complete { c"".as_ptr() } else { c"+".as_ptr() };
        // TRANSLATORS: %3$s is "+" when the mailbox was not read to the end
        let subtitle = cprintf!(tr("Message %1$u of %2$u%3$s · %4$s · PgUp / PgDn"), input.page, n, more, input.name);
        // A message past the data: an empty one
        doc = match msg {
            Some(msg) => mail_view_message(&msg, glib::cstr(subtitle.ptr())).into_raw(),
            None => mail_view_message(&Default::default(), glib::cstr(subtitle.ptr())).into_raw(),
        };
    } else {
        doc = new_mono();
        let subtitle = if mailbox.as_ref().is_some_and(|m| m.complete) {
            cprintf!(ntr("Mailbox · %1$u message · %2$s", "Mailbox · %1$u messages · %2$s", n as u64), n, size.ptr())
        } else {
            let head = mailbox.as_ref().map_or(0, |m| m.head_count);
            cprintf!(tr("Mailbox · %1$s · the first %2$u and last %3$u messages shown"), size.ptr(), head, n.wrapping_sub(head))
        };
        pd::preview_doc_title(doc, input.name, subtitle.ptr());
        let table = Table::new(6);
        let header = [tr("Date"), tr("From"), tr("Subject"), tr("Size"), tr("Attachments")];
        table.header(&[c"#".as_ptr(), header[0].as_ptr(), header[1].as_ptr(), header[2].as_ptr(), header[3].as_ptr(), header[4].as_ptr()]);
        pd::preview_table_set_right_aligned(table.0, 4);
        let mut i = 0;
        while i < n {
            // Long mailboxes: the oldest and the newest messages
            if n > 2 * MAILBOX_ROWS_SHOWN && i == MAILBOX_ROWS_SHOWN {
                table.row(&[c"…".as_ptr(), c"".as_ptr(), c"".as_ptr(), c"".as_ptr(), c"".as_ptr(), c"".as_ptr()]);
                i = n - MAILBOX_ROWS_SHOWN;
            }
            mailbox_row(&table, &entries[i as usize], i + 1);
            i += 1;
        }
        pd::preview_doc_add_table(doc, table.0);
        if n > 0 {
            pd::preview_doc_note(doc, tr("\nPgDn opens the messages one by one, PgUp comes back.").as_ptr());
        }
    }
    set_pages(doc, n);
    doc
}

pub(super) unsafe fn build_mail(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    // The raw bytes: the viewer's text is converted to UTF-8 already
    if input.path.is_null() {
        set_error(error, IO_ERROR_NOT_SUPPORTED, tr("no file").as_ptr());
        return null_mut();
    }
    let map = g_mapped_file_new(input.path, 0, error);
    if map.is_null() {
        return null_mut();
    }
    let full_len = g_mapped_file_get_length(map);
    let data = g_mapped_file_get_contents(map).cast::<c_char>();
    if !data.is_null() && mail_store::mail_store_looks_like(super::bytes(data, full_len)) {
        // Outlook stores can be gigabytes: their header only
        let head = super::bytes(data, full_len.min(MAIL_STORE_HEADER_BYTES));
        let doc = mail_store::mail_store_preview(head, glib::cstr(input.name).unwrap_or_default(), full_len as i64);
        g_mapped_file_unref(map);
        return doc.map_or(null_mut(), |d| d.into_raw());
    }
    if !data.is_null() && mail_box_looks_like(super::bytes(data, full_len)) {
        let doc = build_mailbox(input, data, full_len);
        g_mapped_file_unref(map);
        return doc;
    }
    // A file of 16 bytes compares its 17th, past the end: a NUL of the page
    if !data.is_null() && full_len >= 17 && super::bytes(data, 17) == b"// <!-- <mdb:mork" {
        g_mapped_file_unref(map);
        return mork_doc(input);
    }
    let len = full_len.min(MAIL_MAX_FILE);
    let bytes = super::bytes(data, len);
    let tnef = mail_tnef_looks_like(bytes);
    let msg = if tnef { mail_tnef_read(bytes, MAIL_VIEW_MAX_PART).ok() } else { Some(mail_message_parse(bytes, MAIL_VIEW_MAX_PART)) };
    g_mapped_file_unref(map);
    let size = super::size_text(input.size);
    let kind = if tnef { c"Outlook TNEF (winmail.dat)".to_owned() } else { tr("Mail message") };
    let subtitle = cprintf!(c"%s · %s", kind.as_ptr(), size.ptr());
    match msg {
        Some(msg) => mail_view_message(&msg, glib::cstr(subtitle.ptr())).into_raw(),
        None => crate::preview::preview_doc::preview_doc_new(), // never: TNEF was checked
    }
}

/// A Thunderbird index (.msf)
unsafe fn mork_doc(input: &PreviewInput) -> *mut PreviewDoc {
    let doc = pd::preview_doc_new();
    let name = glib::cstr(input.name).unwrap_or_default();
    let mailbox = if name.len() > 4 { &name[..name.len() - 4] } else { name };
    let line = cprintf!(tr("Thunderbird index of %s"), glib::cstring(mailbox).as_ptr());
    let size = super::size_text(input.size);
    pd::preview_doc_title(doc, input.name, size.ptr());
    pd::preview_doc_note(doc, line.ptr());
    doc
}

// --- Office 97-2003 and other compound files, Word and OpenDocument ---

pub(super) unsafe fn build_ole(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    let drawn = if input.whole != 0 { c_uint::MAX } else { MAX_DRAWN };
    let path = std::ffi::CStr::from_ptr(input.path);
    match office97_preview(path, glib::cstr(input.name).unwrap_or_default(), input.size, MAX_TEXT, input.zoom, drawn, input.raw != 0) {
        Ok(doc) => doc.map_or(null_mut(), pd::OwnedDoc::into_raw),
        Err(e) => {
            glib::set_gerror(error, e);
            null_mut()
        }
    }
}

pub(super) unsafe fn build_document(input: &PreviewInput, _cancellable: *mut c_void, error: *mut *mut c_void) -> *mut PreviewDoc {
    if !is_opendocument(input) {
        let size = super::size_text(input.size);
        let (path, name) = (glib::cstr(input.path).unwrap_or_default(), glib::cstr(input.name).unwrap_or_default());
        return match docx::docx_file_preview(path, name, glib::cstr(size.ptr()), MAX_TEXT, input.raw == 0, input.zoom) {
            Ok(doc) => doc.into_raw(),
            Err(e) => {
                glib::set_gerror(error, e);
                null_mut()
            }
        };
    }
    if input.raw == 0 {
        let size = super::size_text(input.size);
        let (path, name) = (glib::cstr(input.path).unwrap_or_default(), glib::cstr(input.name).unwrap_or_default());
        return match odt_reader::odt_file_pages(path, name, glib::cstr(size.ptr()), MAX_TEXT, input.zoom) {
            Ok(doc) => doc.into_raw(),
            Err(e) => {
                glib::set_gerror(error, e);
                null_mut()
            }
        };
    }
    // The text view (m)
    match odf::odf_file_to_html(glib::cstr(input.path).unwrap_or_default(), MAX_TEXT) {
        Ok(html) => new_source_take(SOURCE_HTML, glib::strdup(&html)),
        Err(e) => {
            glib::set_gerror(error, e);
            null_mut()
        }
    }
}

// --- Binary formats read whole ---

/// A parser that writes the preview of a file's bytes, or says why it cannot
type AppendSafe = fn(&mut pd::DocWriter, &[u8]) -> Result<(), Vec<u8>>;

unsafe fn build_binary_doc(input: &PreviewInput, label: std::ffi::CString, max_size: usize, append: AppendSafe,
                                error: *mut *mut c_void) -> *mut PreviewDoc {
    let contents = if input.size > max_size as i64 { None } else { get_contents(input.path, error) };
    let Some((data, len)) = contents else {
        if !error.is_null() && (*error).is_null() {
            set_error(error, IO_ERROR_INVALID_DATA, tr("file too large").as_ptr());
        }
        return null_mut();
    };
    let bytes = if len == 0 { &[][..] } else { std::slice::from_raw_parts(data.ptr().cast::<u8>(), len) };
    let mut body = pd::OwnedDoc::new();
    let result = append(&mut body.writer(), bytes);
    drop(data);
    if let Err(message) = result {
        set_error(error, IO_ERROR_INVALID_DATA, glib::cstring(&message).as_ptr());
        return null_mut();
    }
    titled_body(input, label.as_ptr(), body.as_ptr()) // copied: body is freed here
}

pub(super) unsafe fn build_class(input: &PreviewInput, _c: *mut c_void, e: *mut *mut c_void) -> *mut PreviewDoc {
    build_binary_doc(input, tr("Java class file"), 16 * 1024 * 1024, class_info::class_info_append, e)
}

pub(super) unsafe fn build_wasm(input: &PreviewInput, _c: *mut c_void, e: *mut *mut c_void) -> *mut PreviewDoc {
    build_binary_doc(input, tr("WebAssembly binary"), 32 * 1024 * 1024, wasm_info::wasm_info_append, e)
}

pub(super) unsafe fn build_torrent(input: &PreviewInput, _c: *mut c_void, e: *mut *mut c_void) -> *mut PreviewDoc {
    build_binary_doc(input, tr("BitTorrent metainfo"), 16 * 1024 * 1024, torrent_info::torrent_info_append, e)
}

pub(super) unsafe fn build_pyc(input: &PreviewInput, _c: *mut c_void, e: *mut *mut c_void) -> *mut PreviewDoc {
    build_binary_doc(input, tr("Python bytecode"), 16 * 1024 * 1024, pyc_info::pyc_info_append, e)
}

pub(super) unsafe fn build_tfm(input: &PreviewInput, _c: *mut c_void, e: *mut *mut c_void) -> *mut PreviewDoc {
    build_binary_doc(input, tr("TeX font metric"), 16 * 1024 * 1024, tfm_info::tfm_info_append, e)
}

pub(super) unsafe fn build_pcap(input: &PreviewInput, _c: *mut c_void, e: *mut *mut c_void) -> *mut PreviewDoc {
    build_binary_doc(input, tr("Packet capture"), 32 * 1024 * 1024, pcap_info::pcap_info_append, e)
}
