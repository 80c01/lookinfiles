//! The document and binary builders of preview_formats
//! (preview/preview_formats.rs): certificates, catalogs, databases,
//! fonts, office documents, notebooks, manual pages, ELF files, mail and
//! the other binary formats.

#![forbid(unsafe_code)]

use super::{
    get_contents, invalid, io_error, new_mono, size_text, BuildError, Built, Input, MAX_TEXT, SOURCE_HTML,
    SOURCE_MARKDOWN,
};
use crate::core::file_types::FileKind;
use crate::core::parse_error::ParseError;
use crate::formats::byte_source::ByteSource;
use crate::formats::elf_info::ELF_INFO_LABEL_WIDTH;
use crate::formats::geo_track::{geo_parse_json, geo_parse_xml, GeoData};
use crate::formats::zip_reader::ZipReader;
use crate::formats::{
    arrow_view, avro_view, bibtex_view, cert_view, class_info, elf_info, font_info, gettext_view, har_view, hdf5_view,
    macho_info, man_view, metafile, model_info, notebook, numpy_view, orc_view, parquet_view, pcap_info, pe_info,
    playlist_view, plist_view, pyc_info, shortcut_info, sqlite_view, subtitle_view, tfm_info, torrent_info, wasm_info,
};
use crate::gettext::{ntr, tr};
use crate::glib::{self, Arg};
use crate::mail::mail_box::{mail_box_looks_like, mail_box_scan, MailBoxEntry};
use crate::mail::mail_message::mail_message_parse;
use crate::mail::mail_store;
use crate::mail::mail_store::MAIL_STORE_HEADER_BYTES;
use crate::mail::mail_tnef::{mail_tnef_looks_like, mail_tnef_read};
use crate::mail::mail_view::{mail_view_format_date, MAIL_VIEW_MAX_PART};
use crate::markup::graphviz::{graphviz_svg, svg_zoomed};
use crate::office::office97::office97_preview;
use crate::office::rtf_reader::rtf_to_preview;
use crate::office::sheet_charts;
use crate::office::{comic, docx, epub, fb2, layered, mobi, odf, odp_reader, odt_reader, pptx, spreadsheet};
use crate::preview::preview_doc::PreviewStyle;
use crate::preview::preview_doc::{self as pd, DocTable, DocWriter, OwnedDoc};
use crate::preview::track_view::track_view_append;
use gtk4::gio;
use gtk4::prelude::*;
use std::borrow::Cow;

/// ODP_MAX_DRAWN, PPTX_MAX_DRAWN, OFFICE97_MAX_DRAWN
const MAX_DRAWN: u32 = 20;

impl Input<'_> {
    /// The file of the input
    fn input_file(&self) -> gio::File {
        gio::File::for_path(glib::path_from_bytes(self.path_bytes()))
    }
}

// --- Certificates and keys ---

pub(super) fn build_certificate(input: &Input, _cancellable: Option<&gio::Cancellable>) -> Built {
    let data: Cow<[u8]> = match input.text {
        Some(text) => Cow::Borrowed(text),
        None => Cow::Owned(get_contents(input.path_bytes())?),
    };
    let mut body = OwnedDoc::new();
    cert_view::cert_view_append(&mut body.writer(), &data, gtk4::glib::real_time() / 1_000_000)?;
    Ok(input.titled_body(if input.text.is_none() { b"DER" } else { b"PEM" }, &body))
}

// --- gettext catalogs ---

pub(super) fn build_translation(input: &Input, _cancellable: Option<&gio::Cancellable>) -> Built {
    let catalog = match input.text {
        Some(text) => gettext_view::gettext_parse_po(text),
        None => {
            if input.size > 64 * 1024 * 1024 {
                return Err(invalid(tr("catalog too large").as_bytes()));
            }
            gettext_view::gettext_parse_mo(&get_contents(input.path_bytes())?)
        }
    };
    let catalog = catalog?;
    let mut doc = new_mono();
    let mut w = doc.writer();
    let size = size_text(input.size);
    let format = if input.text.is_none() {
        tr("gettext compiled translations (.mo) · %s")
    } else {
        tr("gettext translations (.po) · %s")
    };
    w.title(input.name, Some(&glib::printf_s(&format, &size)));
    w.note_truncated_text(input);
    gettext_view::gettext_view_append(&mut w, &catalog);
    drop(w);
    Ok(doc)
}

// --- SQLite databases, Apache Parquet ---

pub(super) fn build_database(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    // (written in place, not a body: its columns are at their offsets)
    let mut doc = input.titled_body(tr("SQLite database").as_bytes(), &OwnedDoc::new());
    let result =
        sqlite_view::sqlite_view_append(&mut doc.writer(), input.path_bytes(), input.head, input.table, cancellable);
    result?;
    Ok(doc)
}

/// Apache Parquet: only the footer and the first pages are read
pub(super) fn build_parquet(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    let mut body = OwnedDoc::new();
    let result = parquet_view::parquet_view_append_file(&mut body.writer(), &input.input_file(), cancellable);
    result?;
    Ok(input.titled_body(tr("Apache Parquet").as_bytes(), &body))
}

// --- Fonts ---

fn font_sample() -> String {
    // TRANSLATORS: a pangram of your language for the font sample
    tr("The quick brown fox jumps over the lazy dog")
}

pub(super) fn build_font(input: &Input, _cancellable: Option<&gio::Cancellable>) -> Built {
    let info = font_info::font_info_read_file(&input.input_file())?;
    Ok(font_doc(input, &info))
}

fn font_doc(input: &Input, info: &font_info::FontInfo) -> OwnedDoc {
    let mut doc = OwnedDoc::new();
    let mut w = doc.writer();
    w.set_monospace();
    let size = size_text(input.size);
    let weight = font_info::font_info_weight_name(info.weight).map(str::as_bytes);
    let style = info.style.as_deref().or(weight);
    let subtitle = match style {
        None => glib::printf_strs(&tr("%1$s font · %2$s"), &[&info.format, &size]),
        // TRANSLATORS: "%1$s font" names the format, e.g. "TrueType font"
        Some(style) => glib::printf_strs(&tr("%1$s font · %2$s · %3$s"), &[&info.format, style, &size]),
    };
    w.title(info.family.as_deref().unwrap_or(input.name), Some(&subtitle));
    let field = |w: &mut DocWriter, label: String, value: &Option<Vec<u8>>| {
        w.field(label.as_bytes(), value.as_deref().unwrap_or_default())
    };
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
        drop(w);
        return doc;
    };
    // Samples in the font itself: family, weight and slant from the file
    w.add_font_file(input.path_bytes());
    let mut face = family.clone();
    face.extend_from_slice(b", ");
    face.extend_from_slice(weight.unwrap_or(b"Regular"));
    if let Some(style) = style {
        if style.windows(6).any(|w| w == b"Italic") || style.windows(7).any(|w| w == b"Oblique") {
            face.extend_from_slice(b" Italic");
        }
    }
    const SIZES: [i32; 5] = [12, 18, 24, 36, 48];
    const LINES: [&str; 3] =
        ["ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz", "0123456789 .,;:!? &@#%$€ ()[]{} «»“”"];
    w.section(tr("Sample").as_bytes());
    let font_line = |w: &mut DocWriter, text: &[u8], size: i32| {
        let start = w.offset();
        w.append_styled(PreviewStyle::Plain, text);
        let mut desc = face.clone();
        desc.extend_from_slice(format!(" {size}").as_bytes());
        let end = w.offset();
        w.add_arg_span(start, end, PreviewStyle::Font, &desc);
        w.append(b"\n");
    };
    for line in LINES {
        font_line(&mut w, line.as_bytes(), 20);
    }
    w.append(b"\n");
    let sample = font_sample();
    for size in SIZES {
        w.append_styled(PreviewStyle::Dim, format!("{size:2}  ").as_bytes());
        font_line(&mut w, sample.as_bytes(), size);
    }
    if let Some(license) = &info.license {
        w.section(tr("License").as_bytes());
        let license = String::from_utf8_lossy(license);
        let shown: String = license.chars().take(600).collect();
        w.append_styled(PreviewStyle::Dim, shown.as_bytes());
        if license.chars().count() > 600 {
            w.append_styled(PreviewStyle::Dim, "…".as_bytes());
        }
        w.append(b"\n");
    }
    drop(w);
    doc
}

// --- Rich Text Format, e-books, presentations ---

impl<'a> Input<'a> {
    /// The text of the input, or the whole file when the text was cut (up to
    /// 32 MiB)
    fn whole_text(&self) -> Result<Cow<'a, [u8]>, BuildError> {
        match self.path {
            Some(path) if self.text_truncated && self.size <= 32 * 1024 * 1024 => Ok(Cow::Owned(get_contents(path)?)),
            _ => Ok(Cow::Borrowed(self.text.unwrap_or_default())),
        }
    }
}

pub(super) fn build_rtf(input: &Input, _cancellable: Option<&gio::Cancellable>) -> Built {
    let data = input.whole_text()?;
    let size = size_text(input.size);
    Ok(rtf_to_preview(&data, input.name, Some(&size), MAX_TEXT, !input.raw, input.zoom)?)
}

pub(super) fn build_ebook(input: &Input, _cancellable: Option<&gio::Cancellable>) -> Built {
    let head = input.head;
    let is = |ext: &[u8]| input.name.to_ascii_lowercase().ends_with(ext);
    let html = if matches!(head.get(60..68), Some(b"BOOKMOBI" | b"TEXtREAd")) {
        mobi::mobi_to_html(&get_contents(input.path_bytes())?, MAX_TEXT)?.0
    } else if !head.starts_with(b"PK") || is(b".fbz") {
        fb2::fb2_file_to_html(input.path_bytes(), MAX_TEXT)?
    } else {
        epub::epub_file_to_html(input.path_bytes(), MAX_TEXT)?.0
    };
    Ok(OwnedDoc::new_source(SOURCE_HTML, &html))
}

pub(super) fn build_presentation(input: &Input, _cancellable: Option<&gio::Cancellable>) -> Built {
    let size = size_text(input.size);
    let drawn = if input.whole { u32::MAX } else { MAX_DRAWN };
    let (path, name) = (input.path_bytes(), input.name);
    let preview = if input.is_opendocument() {
        odp_reader::odp_file_preview(path, name, Some(&size), input.zoom, drawn)
    } else {
        pptx::pptx_file_preview(path, name, Some(&size), input.zoom, drawn)
    };
    Ok(preview?.0)
}

// --- Spreadsheets ---

pub(super) fn build_spreadsheet(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    let book = spreadsheet::spreadsheet_read(
        input.path_bytes(),
        &spreadsheet::SheetRequest::for_view(input.table, cancellable),
    )?;
    let mut doc = new_mono();
    let mut w = doc.writer();
    let size = size_text(input.size);
    let sheets = &book.sheets;
    let n = sheets.len() as u32;
    let format = ntr("%1$s · %2$u sheet · %3$s", "%1$s · %2$u sheets · %3$s", n as u64);
    let subtitle = glib::printf(&format, &[Arg::S(book.format.as_bytes()), Arg::U(n), Arg::S(&size)]);
    w.title(input.name, Some(&subtitle));
    if n > 1 {
        let names: Vec<&[u8]> = sheets.iter().map(|s| glib::until_nul(&s.name)).collect();
        w.field(tr("Sheets").as_bytes(), &names.join(" · ".as_bytes()));
    }
    spreadsheet::spreadsheet_append_sheets(&mut w, &book, input.table);
    let filtered = input.table.is_some_and(|v| !v.filter.trim().is_empty());
    if !filtered && !cancellable.is_some_and(|c| c.is_cancelled()) {
        let shown = input.table.and_then(|v| v.sheet).filter(|_| n > 1);
        sheet_charts::sheet_charts_append(&mut w, input.path_bytes(), shown);
    }
    drop(w);
    Ok(doc)
}

// --- Jupyter notebooks ---

pub(super) fn build_notebook(input: &Input, _cancellable: Option<&gio::Cancellable>) -> Built {
    let data = input.whole_text()?;
    let (md, info) = notebook::notebook_to_markdown(&data)?;
    let format = ntr(
        "Jupyter notebook · %1$u cell (%2$u code)",
        "Jupyter notebook · %1$u cells (%2$u code)",
        info.n_cells as u64,
    );
    let cells = glib::printf_u(&format, &[info.n_cells, info.n_code]);
    let mut page = b"*".to_vec();
    page.extend_from_slice(&cells);
    if let Some(kernel) = &info.kernel {
        page.extend_from_slice(" · ".as_bytes());
        page.extend_from_slice(kernel);
    }
    page.extend_from_slice(b"*\n\n");
    page.extend_from_slice(&md);
    Ok(OwnedDoc::new_source(SOURCE_MARKDOWN, &page))
}

// --- Manual pages ---

const MAN_MAX_TEXT: usize = 2 * 1024 * 1024;

/// Start of a gzipped file, decompressed (at most max bytes), valid UTF-8
fn gunzip_text(path: &[u8], max: usize) -> Result<Vec<u8>, BuildError> {
    let raw = gio::File::for_path(glib::path_from_bytes(path)).read(gio::Cancellable::NONE)?;
    let dec = gio::ZlibDecompressor::new(gio::ZlibCompressorFormat::Gzip);
    let stream = gio::ConverterInputStream::new(&raw, &dec);
    let mut data = vec![0u8; max];
    // (an error after some bytes: those bytes)
    let len = stream.read_all(&mut data[..], gio::Cancellable::NONE)?.0;
    Ok(glib::until_nul(&glib::make_valid(&data[..len])).to_vec())
}

pub(super) fn build_manpage(input: &Input, _cancellable: Option<&gio::Cancellable>) -> Built {
    let text: Cow<[u8]> = match input.text {
        Some(text) => Cow::Borrowed(text),
        None => {
            let head = input.head;
            if head.len() < 2 || head[0] != 0x1F || head[1] != 0x8B {
                return Err(io_error(
                    gio::IOErrorEnum::NotSupported,
                    tr("only gzip-compressed pages can be read").as_bytes(),
                ));
            }
            Cow::Owned(gunzip_text(input.path_bytes(), MAN_MAX_TEXT)?)
        }
    };
    let mut doc = OwnedDoc::new();
    let mut w = doc.writer();
    w.set_monospace();
    if !man_view::man_view_append(&mut w, &text) {
        return Err(invalid(tr("not a manual page").as_bytes()));
    }
    drop(w);
    Ok(doc)
}

// --- ELF executables, libraries, objects ---

pub(super) fn build_elf(input: &Input, _cancellable: Option<&gio::Cancellable>) -> Built {
    let info = elf_info::elf_info_read_file(input.path_bytes())?;
    let mut doc = new_mono();
    let mut w = doc.writer();
    w.set_label_width(ELF_INFO_LABEL_WIDTH as i32);
    let size = size_text(input.size);
    let subtitle = [info.type_name().as_bytes(), " · ".as_bytes(), &size].concat();
    w.title(input.name, Some(&subtitle));

    // Field lines: label padded to ELF_INFO_LABEL_WIDTH; list items start with
    // two spaces; any other non-empty line is a section title
    let summary = info.format_text();
    let lines: Vec<&[u8]> = summary.split(|&c| c == b'\n').collect();
    for (i, line) in lines.iter().enumerate() {
        if i + 1 == lines.len() && line.is_empty() {
            break;
        }
        // The label width counts characters (translated labels)
        let mut end = None;
        if line.len() > ELF_INFO_LABEL_WIDTH && line[0] != b' ' {
            let e = match std::str::from_utf8(line) {
                Ok(s) if glib::utf8_valid(line) && s.chars().count() > ELF_INFO_LABEL_WIDTH => {
                    s.char_indices().nth(ELF_INFO_LABEL_WIDTH).map_or(line.len(), |(i, _)| i)
                }
                _ => ELF_INFO_LABEL_WIDTH,
            };
            if line[e - 1] == b' ' && line[e] == b' ' {
                end = Some(e);
            }
        }
        if let Some(end) = end {
            w.append_styled(PreviewStyle::Dim, &line[..end]);
            w.append(&line[end..]);
        } else if !line.is_empty() && line[0] != b' ' {
            w.append_styled(PreviewStyle::Section, line);
        } else {
            w.append(line);
        }
        w.append(b"\n");
    }
    drop(w);
    Ok(doc)
}

// --- Mail ---

const MAIL_MAX_FILE: usize = 32 * 1024 * 1024;
const MAILBOX_ROWS_SHOWN: u32 = 500;

impl DocTable {
    fn mailbox_row(&mut self, e: &MailBoxEntry, number: u32) {
        let num = number.to_string().into_bytes();
        let date = mail_view_format_date(e.date).unwrap_or_default();
        let size = size_text(e.length as i64);
        let from = e.from.clone().unwrap_or_default();
        let subject = e.subject.clone().unwrap_or_else(|| tr("(no subject)").into_bytes());
        let attachments = if e.attachments { tr("yes").into_bytes() } else { Vec::new() };
        self.add_row(&[num, date, from, subject, size, attachments]);
    }
}

/// "%%" for each "%" of text: text put as is into a printf format
fn printf_escape(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for &c in glib::until_nul(text) {
        out.push(c);
        if c == b'%' {
            out.push(b'%');
        }
    }
    out
}

/// text with each `from` replaced by `to`
fn replace_all(text: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(text[i]);
            i += 1;
        }
    }
    out
}

/// An mbox: the message list (page 0), then one message per page
fn build_mailbox(input: &Input, bytes: &[u8]) -> OwnedDoc {
    let mailbox = mail_box_scan(bytes);
    let entries = mailbox.as_ref().map_or(&[][..], |m| &m.entries[..]);
    let n = entries.len() as u32;
    let size = size_text(input.size);
    let mut doc;
    if input.page > 0 && input.page <= n {
        let mailbox = mailbox.as_ref().expect("entries come from a scan");
        let msg = mailbox.message(input.page - 1, bytes, MAIL_VIEW_MAX_PART);
        let more: &[u8] = if mailbox.complete { b"" } else { b"+" };
        // TRANSLATORS: %3$s is "+" when the mailbox was not read to the end
        let format = tr("Message %1$u of %2$u%3$s · %4$s · PgUp / PgDn");
        // (four arguments: the name, the last, goes into the format)
        let format = glib::lossy(&replace_all(format.as_bytes(), b"%4$s", &printf_escape(input.name)));
        let subtitle = glib::printf(&format, &[Arg::U(input.page), Arg::U(n), Arg::S(more)]);
        // A message past the data: an empty one
        doc = match msg {
            Some(msg) => msg.show(Some(&subtitle)),
            None => crate::mail::mail_view::MailMessage::default().show(Some(&subtitle)),
        };
    } else {
        doc = new_mono();
        let mut w = doc.writer();
        let subtitle = if mailbox.as_ref().is_some_and(|m| m.complete) {
            glib::printf(
                &ntr("Mailbox · %1$u message · %2$s", "Mailbox · %1$u messages · %2$s", n as u64),
                &[Arg::U(n), Arg::S(&size)],
            )
        } else {
            let head = mailbox.as_ref().map_or(0, |m| m.head_count);
            glib::printf(
                &tr("Mailbox · %1$s · the first %2$u and last %3$u messages shown"),
                &[Arg::S(&size), Arg::U(head), Arg::U(n.wrapping_sub(head))],
            )
        };
        w.title(input.name, Some(&subtitle));
        let mut table = DocTable::new(6);
        table.set_header(&[
            b"#".to_vec(),
            tr("Date").into_bytes(),
            tr("From").into_bytes(),
            tr("Subject").into_bytes(),
            tr("Size").into_bytes(),
            tr("Attachments").into_bytes(),
        ]);
        table.set_right_aligned(4);
        let mut i = 0;
        while i < n {
            // Long mailboxes: the oldest and the newest messages
            if n > 2 * MAILBOX_ROWS_SHOWN && i == MAILBOX_ROWS_SHOWN {
                table.add_row(&["…".as_bytes(), b"", b"", b"", b"", b""]);
                i = n - MAILBOX_ROWS_SHOWN;
            }
            table.mailbox_row(&entries[i as usize], i + 1);
            i += 1;
        }
        w.add_table(&table);
        if n > 0 {
            w.note(tr("\nPgDn opens the messages one by one, PgUp comes back.").as_bytes());
        }
    }
    doc.writer().set_pages(n);
    doc
}

pub(super) fn build_mail(input: &Input, _cancellable: Option<&gio::Cancellable>) -> Built {
    // The raw bytes: the viewer's text is converted to UTF-8 already
    let Some(path) = input.path else {
        return Err(io_error(gio::IOErrorEnum::NotSupported, tr("no file").as_bytes()));
    };
    let map = glib::map_file(&glib::cstring(path))?;
    let data: &[u8] = &map;
    if !data.is_empty() && mail_store::mail_store_looks_like(data) {
        // Outlook stores can be gigabytes: their header only
        let head = &data[..data.len().min(MAIL_STORE_HEADER_BYTES)];
        return mail_store::mail_store_preview(head, input.name, data.len() as i64).ok_or(BuildError::NoPreview);
    }
    if !data.is_empty() && mail_box_looks_like(data) {
        return Ok(build_mailbox(input, data));
    }
    if data.starts_with(b"// <!-- <mdb:mork") {
        return Ok(mork_doc(input));
    }
    let bytes = &data[..data.len().min(MAIL_MAX_FILE)];
    let tnef = mail_tnef_looks_like(bytes);
    let msg = if tnef {
        mail_tnef_read(bytes, MAIL_VIEW_MAX_PART).ok()
    } else {
        Some(mail_message_parse(bytes, MAIL_VIEW_MAX_PART))
    };
    drop(map);
    let size = size_text(input.size);
    let kind = if tnef { "Outlook TNEF (winmail.dat)".to_owned() } else { tr("Mail message") };
    let subtitle = [kind.as_bytes(), " · ".as_bytes(), &size].concat();
    Ok(match msg {
        Some(msg) => msg.show(Some(&subtitle)),
        None => OwnedDoc::new(), // never: TNEF was checked
    })
}

/// A Thunderbird index (.msf)
fn mork_doc(input: &Input) -> OwnedDoc {
    let mut doc = OwnedDoc::new();
    let mut w = doc.writer();
    let name = glib::until_nul(input.name);
    let mailbox = if name.len() > 4 { &name[..name.len() - 4] } else { name };
    let line = glib::printf_s(&tr("Thunderbird index of %s"), mailbox);
    let size = size_text(input.size);
    w.title(input.name, Some(&size));
    w.note(&line);
    drop(w);
    doc
}

// --- Office 97-2003 and other compound files, Word and OpenDocument ---

pub(super) fn build_ole(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    let drawn = if input.whole { u32::MAX } else { MAX_DRAWN };
    let path = glib::cstring(input.path_bytes());
    match office97_preview(
        &path,
        input.name,
        input.size,
        MAX_TEXT,
        input.zoom,
        drawn,
        input.raw,
        input.table,
        cancellable,
    ) {
        Ok(doc) => doc.ok_or(BuildError::NoPreview),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn build_document(input: &Input, _cancellable: Option<&gio::Cancellable>) -> Built {
    let (path, name) = (input.path_bytes(), input.name);
    if !input.is_opendocument() {
        let size = size_text(input.size);
        return docx::docx_file_preview(path, name, Some(&size), MAX_TEXT, !input.raw, input.zoom)
            .map_err(BuildError::Failed);
    }
    if !input.raw {
        let size = size_text(input.size);
        return odt_reader::odt_file_pages(path, name, Some(&size), MAX_TEXT, input.zoom).map_err(BuildError::Failed);
    }
    // The text view (m)
    let html = odf::odf_file_to_html(path, MAX_TEXT)?;
    Ok(OwnedDoc::new_source(SOURCE_HTML, &html))
}

// --- Comic books ---

pub(super) fn build_comic(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    if input.raw {
        return super::build_archive(input, cancellable); // m: what the archive holds
    }
    comic::comic_preview(input.path_bytes(), input.name, input.page, input.zoom, cancellable)
        .map_err(BuildError::Failed)
}

// --- Bibliographies ---

pub(super) fn build_bibliography(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    let mut doc = OwnedDoc::new();
    let note = input.truncated_note();
    bibtex_view::bibtex_view_append(&mut doc.writer(), input.text_bytes(), input.table, note.as_deref())?;
    Ok(doc)
}

// --- Playlists ---

pub(super) fn build_playlist(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    let mut doc = new_mono();
    let note = input.truncated_note();
    playlist_view::playlist_view_append(&mut doc.writer(), input.text_bytes(), note.as_deref())?;
    Ok(doc)
}

// --- Tracks ---

/// The KML of a .kmz archive
fn zipped_kml(path: &[u8]) -> Result<Vec<u8>, BuildError> {
    let zip = ZipReader::open(path)?;
    let kml = (0..zip.n_entries()).filter_map(|i| zip.name(i)).find(|n| n.to_ascii_lowercase().ends_with(b".kml"));
    let kml = kml.ok_or_else(|| invalid(tr("no track nor place found").as_bytes()))?;
    Ok(zip.read(kml, 32 * 1024 * 1024)?)
}

pub(super) fn build_track(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    let zipped = input.head.starts_with(b"PK");
    let text = if zipped { Cow::Owned(zipped_kml(input.path_bytes())?) } else { input.whole_text()? };
    let is_xml = text.trim_ascii_start().starts_with(b"<") || text.starts_with(b"\xEF\xBB\xBF<");
    let parsed: Result<GeoData, ParseError> = if is_xml { geo_parse_xml(&text) } else { geo_parse_json(&text) };
    match parsed {
        Ok(data) if !input.raw => {
            // (written in place, not a body: its picture is at its offset)
            let mut doc = input.titled_body(tr("Track").as_bytes(), &OwnedDoc::new());
            track_view_append(&mut doc.writer(), &data, input.zoom);
            Ok(doc)
        }
        Err(e) if zipped => Err(e.into()),
        // m, or nothing to draw: the tree of the XML or JSON file
        _ => {
            let kind = if is_xml { FileKind::Xml } else { FileKind::Json };
            super::build_data(&Input { kind, text: Some(&text), raw: false, ..*input })
        }
    }
}

// --- Pictures made of layers, iWork ---

pub(super) fn build_layered(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    if input.raw && input.head.starts_with(b"PK") {
        return super::build_archive(input, cancellable); // m: what the archive holds
    }
    if input.raw {
        return Err(BuildError::NoPreview); // the bytes
    }
    let kind = if input.kind == FileKind::Iwork { tr("iWork document") } else { tr("Layered image") };
    let mut doc = input.titled_body(kind.as_bytes(), &OwnedDoc::new());
    layered::layered_append(&mut doc.writer(), input.path_bytes(), input.zoom, cancellable)?;
    Ok(doc)
}

// --- Recordings of a browser's network ---

pub(super) fn build_har(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    let text = input.whole_text()?;
    if input.raw {
        // m: the tree of the JSON
        return super::build_data(&Input { kind: FileKind::Json, text: Some(&text), raw: false, ..*input });
    }
    let mut doc = OwnedDoc::new();
    har_view::har_view_append(&mut doc.writer(), &text, input.table)?;
    Ok(doc)
}

// --- Files of records ---

/// Apache Avro: the first blocks are read, the others only counted
pub(super) fn build_avro(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    let mut body = OwnedDoc::new();
    avro_view::avro_view_append(&mut body.writer(), input.path_bytes(), cancellable)?;
    Ok(input.titled_body(tr("Apache Avro").as_bytes(), &body))
}

/// Apache Arrow and Feather
pub(super) fn build_arrow(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    let mut body = OwnedDoc::new();
    arrow_view::arrow_view_append(&mut body.writer(), input.path_bytes(), cancellable)?;
    Ok(input.titled_body(tr("Apache Arrow").as_bytes(), &body))
}

/// Apache ORC
pub(super) fn build_orc(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    let mut body = OwnedDoc::new();
    orc_view::orc_view_append(&mut body.writer(), input.path_bytes(), cancellable)?;
    Ok(input.titled_body(tr("Apache ORC").as_bytes(), &body))
}

/// HDF5: the tree of its objects
pub(super) fn build_hdf5(input: &Input, cancellable: Option<&gio::Cancellable>) -> Built {
    let mut body = OwnedDoc::new();
    hdf5_view::hdf5_append(&mut body.writer(), ByteSource::open(input.path_bytes())?, cancellable)?;
    Ok(input.titled_body(tr("HDF5").as_bytes(), &body))
}

// --- Windows metafiles ---

pub(super) fn build_metafile(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    if input.raw {
        return Err(BuildError::NoPreview); // the bytes
    }
    let mut doc = input.titled_body(tr("Windows drawing").as_bytes(), &OwnedDoc::new());
    let zoom = if input.zoom > 0.0 { input.zoom.min(4.0) } else { 1.0 };
    let svg = metafile::metafile_to_svg(&get_contents(input.path_bytes())?, zoom);
    let mut writer = doc.writer();
    match svg {
        Some(svg) => {
            writer.set_paged(true); // + and - zoom its picture
            writer.set_image_zoom(zoom);
            writer.append(b"\n");
            writer.add_image(&gtk4::glib::Bytes::from_owned(svg), 0);
            writer.append(b"\n");
        }
        None => writer.note(tr("Nothing in this drawing can be shown.").as_bytes()),
    }
    drop(writer);
    Ok(doc)
}

// --- Graphviz ---

pub(super) fn build_graphviz(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    if input.raw {
        return Err(BuildError::NoPreview); // the source
    }
    let svg = graphviz_svg(&input.whole_text()?).ok_or(BuildError::NoPreview)?;
    let zoom = if input.zoom > 0.0 { input.zoom.min(4.0) } else { 1.0 };
    let mut doc = input.titled_body(tr("Graphviz diagram").as_bytes(), &OwnedDoc::new());
    let mut writer = doc.writer();
    writer.set_paged(true); // + and - zoom its picture
    writer.set_image_zoom(zoom);
    writer.append(b"\n");
    writer.add_image(&gtk4::glib::Bytes::from_owned(svg_zoomed(&svg, zoom)), 0);
    writer.append(b"\n");
    drop(writer);
    Ok(doc)
}

// --- Subtitles ---

pub(super) fn build_subtitles(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    let mut doc = new_mono();
    let note = input.truncated_note();
    subtitle_view::subtitle_view_append(&mut doc.writer(), input.text_bytes(), note.as_deref())?;
    Ok(doc)
}

// --- Binary formats read in parts ---

pub(super) fn build_pe(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    let info = pe_info::pe_info_read(&mut ByteSource::open(input.path_bytes())?)?;
    let mut body = OwnedDoc::new();
    info.append(&mut body.writer());
    Ok(input.titled_body(info.type_name().as_bytes(), &body))
}

pub(super) fn build_macho(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    let info = macho_info::macho_info_read(&mut ByteSource::open(input.path_bytes())?)?;
    let mut body = OwnedDoc::new();
    info.append(&mut body.writer());
    Ok(input.titled_body(info.type_name().as_bytes(), &body))
}

pub(super) fn build_numpy(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    let mut body = OwnedDoc::new();
    let label = if input.head.starts_with(b"PK") {
        numpy_view::numpy_archive_append(&mut body.writer(), &ZipReader::open(input.path_bytes())?)?;
        tr("NumPy archive")
    } else {
        numpy_view::numpy_view_append(&mut body.writer(), &mut ByteSource::open(input.path_bytes())?)?;
        tr("NumPy array")
    };
    Ok(input.titled_body(label.as_bytes(), &body))
}

pub(super) fn build_model(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    let mut source = ByteSource::open(input.path_bytes())?;
    let gguf = input.head.starts_with(b"GGUF");
    let info = if gguf { model_info::gguf_read(&mut source) } else { model_info::safetensors_read(&mut source) }?;
    let mut body = OwnedDoc::new();
    info.append(&mut body.writer());
    Ok(input.titled_body(tr("Model weights").as_bytes(), &body))
}

pub(super) fn build_plist(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    if input.size > 32 * 1024 * 1024 {
        return Err(invalid(tr("file too large").as_bytes()));
    }
    let mut doc = OwnedDoc::new();
    plist_view::plist_view_append(&mut doc.writer(), &get_contents(input.path_bytes())?, input.fold)?;
    Ok(doc)
}

// --- Binary formats read whole ---

/// A parser that writes the preview of a file's bytes, or says why it cannot
type AppendSafe = fn(&mut DocWriter, &[u8]) -> Result<(), ParseError>;

fn build_binary_doc(input: &Input, label: String, max_size: usize, append: AppendSafe) -> Built {
    if input.size > max_size as i64 {
        return Err(invalid(tr("file too large").as_bytes()));
    }
    let data = get_contents(input.path_bytes())?;
    let mut body = OwnedDoc::new();
    let result = append(&mut body.writer(), &data);
    drop(data);
    result?;
    Ok(input.titled_body(label.as_bytes(), &body))
}

pub(super) fn build_class(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    build_binary_doc(input, tr("Java class file"), 16 * 1024 * 1024, class_info::class_info_append)
}

pub(super) fn build_wasm(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    build_binary_doc(input, tr("WebAssembly binary"), 32 * 1024 * 1024, wasm_info::wasm_info_append)
}

pub(super) fn build_torrent(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    build_binary_doc(input, tr("BitTorrent metainfo"), 16 * 1024 * 1024, torrent_info::torrent_info_append)
}

pub(super) fn build_pyc(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    build_binary_doc(input, tr("Python bytecode"), 16 * 1024 * 1024, pyc_info::pyc_info_append)
}

pub(super) fn build_tfm(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    build_binary_doc(input, tr("TeX font metric"), 16 * 1024 * 1024, tfm_info::tfm_info_append)
}

pub(super) fn build_pcap(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    build_binary_doc(input, tr("Packet capture"), 32 * 1024 * 1024, pcap_info::pcap_info_append)
}

pub(super) fn build_shortcut(input: &Input, _c: Option<&gio::Cancellable>) -> Built {
    build_binary_doc(input, tr("Windows shortcut"), 1024 * 1024, shortcut_info::shortcut_info_append)
}
