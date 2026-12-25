//! Previews of OLE2 compound files (see office97.rs): the format comes from
//! the stream names, then its reader builds the preview; encrypted files, reader failures and other compound files show
//! the property card and the stream list.

#![forbid(unsafe_code)]

use crate::gettext::{ntr, tr};
use crate::glib::{self, Arg};
use crate::mail::mail_msg::mail_msg_read;
use crate::mail::mail_view::{mail_view_message, MAIL_VIEW_MAX_PART};
use crate::office::doc_reader::doc_reader_preview;
use crate::office::ole_props::{
    ole_properties_card, ole_properties_new, ole_properties_read, ole_properties_subtitle, OleProperties,
};
use crate::office::ole_reader::OleReader;
use crate::office::ppt_reader::ppt_reader_read;
use crate::office::slide_render::slide_deck_preview;
use crate::office::spreadsheet::{spreadsheet_append_sheets, SheetRequest};
use crate::office::xls_reader::xls_reader_read;
use crate::preview::preview_doc::{DocTable, OwnedDoc, TableView};
use std::ffi::{c_double, c_int, c_uint, CStr};

const MAX_STREAMS_LISTED: u32 = 200;

// Office97Format
const OFFICE97_UNKNOWN: c_int = 0;
const OFFICE97_WORD: c_int = 1;
const OFFICE97_EXCEL: c_int = 2;
const OFFICE97_EXCEL5: c_int = 3;
const OFFICE97_POWERPOINT: c_int = 4;
const OFFICE97_OUTLOOK_MSG: c_int = 5;

// OleEntryType
use crate::office::ole_reader::{OLE_ENTRY_STORAGE, OLE_ENTRY_STREAM};

/// The format from the stream names
pub fn office97_format(ole: &OleReader) -> c_int {
    if ole.has(b"WordDocument") {
        return OFFICE97_WORD;
    }
    if ole.has(b"Workbook") {
        return OFFICE97_EXCEL;
    }
    if ole.has(b"Book") {
        return OFFICE97_EXCEL5;
    }
    if ole.has(b"PowerPoint Document") {
        return OFFICE97_POWERPOINT;
    }
    for i in 0..ole.n_entries() {
        if ole.info(i).is_some_and(|info| info.depth == 0 && info.name.to_bytes().starts_with(b"__substg1.0_")) {
            return OFFICE97_OUTLOOK_MSG;
        }
    }
    OFFICE97_UNKNOWN
}

/// "Word 97-2003 document", "Compound file"...
pub fn office97_format_label(format: c_int) -> Vec<u8> {
    match format {
        OFFICE97_WORD => tr("Word 97-2003 document"),
        OFFICE97_EXCEL => tr("Excel 97-2003 workbook"),
        OFFICE97_EXCEL5 => tr("Excel 5.0/95 workbook"),
        OFFICE97_POWERPOINT => tr("PowerPoint 97-2003 presentation"),
        OFFICE97_OUTLOOK_MSG => tr("Outlook message"),
        _ => tr("Compound file"),
    }
    .into_bytes()
}

/// Stream names start with control characters ("\005SummaryInformation")
fn printable(name: &[u8]) -> Vec<u8> {
    let mut s = Vec::with_capacity(name.len());
    for &c in name {
        if c < 0x20 {
            s.extend_from_slice(format!("\\{c:03o}").as_bytes());
        } else {
            s.push(c);
        }
    }
    s
}

/// The size as text, "" when unknown
fn size_text(size: i64) -> Vec<u8> {
    if size >= 0 {
        glib::format_size(size as u64)
    } else {
        Vec::new()
    }
}

/// "a · b"
fn dot_join(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut s = a.to_vec();
    s.extend_from_slice(" · ".as_bytes());
    s.extend_from_slice(b);
    s
}

/// The fallback: title, property card, a note (the reason, if any) and the
/// stream list
pub fn office97_summary(ole: &mut OleReader, name: &[u8], size: i64, reason: Option<&[u8]>) -> OwnedDoc {
    let mut out = OwnedDoc::new();
    let mut doc = out.writer();
    let format = office97_format(ole);
    doc.title(name, Some(&dot_join(&office97_format_label(format), &size_text(size))));
    let props = ole_properties_read(ole);
    if let Some(p) = &props {
        ole_properties_card(&mut doc, p);
    }
    if let Some(reason) = reason {
        if props.is_some() {
            doc.append(b"\n");
        }
        doc.note(reason);
    }
    doc.section(tr("Streams").as_bytes());
    let n = ole.n_entries();
    let mut table = DocTable::new(2);
    table.set_header(&[tr("Name").as_bytes(), tr("Size").as_bytes()]);
    table.set_right_aligned(1);
    for i in 0..n.min(MAX_STREAMS_LISTED) {
        let Some(info) = ole.info(i) else { continue };
        let mut label = vec![b' '; (info.depth as i64 * 2).unsigned_abs() as usize];
        label.extend_from_slice(&printable(info.name.to_bytes()));
        if info.type_ == OLE_ENTRY_STORAGE {
            label.push(b'/');
        }
        let bytes = if info.type_ == OLE_ENTRY_STREAM { glib::format_size(info.size) } else { Vec::new() };
        table.add_row(&[label, bytes]);
    }
    doc.add_table(&table);
    if n > MAX_STREAMS_LISTED {
        doc.note(&glib::printf_u(&tr("The first %1$u of %2$u entries are listed."), &[MAX_STREAMS_LISTED, n]));
    }
    out
}

/// Why a reader gave up: encrypted, or its error
enum Failure {
    Encrypted,
    Error(::glib::Error),
}

impl Failure {
    fn of(error: ::glib::Error, encrypted: bool) -> Failure {
        if encrypted {
            Failure::Encrypted
        } else {
            Failure::Error(error)
        }
    }
}

/// The summary with the reason a reader gave up
/// (format: the translated "... cannot be read: %s.")
fn summary_because(ole: &mut OleReader, name: &[u8], size: i64, failure: Failure, format: &CStr) -> OwnedDoc {
    let reason = match failure {
        Failure::Encrypted => tr("Encrypted: the content needs the password.").into_bytes(),
        Failure::Error(e) => glib::printf_s(format, e.message().as_bytes()),
    };
    office97_summary(ole, name, size, Some(&reason))
}

/// The subtitle of the properties with the size after it
fn subtitle_with_size(props: Option<&OleProperties>, format: c_int, size: i64) -> Vec<u8> {
    let subtitle = ole_properties_subtitle(props, &office97_format_label(format));
    if size >= 0 {
        dot_join(&subtitle, &glib::format_size(size as u64))
    } else {
        subtitle
    }
}

/// The Outlook message of a compound file as mail_view shows it
fn outlook_message(ole: &mut OleReader, subtitle: &[u8]) -> Result<OwnedDoc, ::glib::Error> {
    let msg = mail_msg_read(ole, MAIL_VIEW_MAX_PART)
        .map_err(|message| glib::io_error(::gio::IOErrorEnum::InvalidData, &message))?;
    Ok(mail_view_message(&msg, Some(subtitle)))
}

/// The preview of the compound file at path (see office97.rs); None for
/// the hex dump (raw, not a Word document)
#[allow(clippy::too_many_arguments)]
pub fn office97_preview(
    path: &CStr,
    name: &[u8],
    size: i64,
    max_text: usize,
    zoom: c_double,
    max_drawn: c_uint,
    raw: bool,
    table: Option<&TableView>,
    cancel: Option<&::gio::Cancellable>,
) -> Result<Option<OwnedDoc>, ::glib::Error> {
    let mut reader = OleReader::open(path)?;
    let ole = &mut reader;
    if raw && office97_format(ole) != OFFICE97_WORD {
        return Ok(None); // the hex dump
    }
    // Encrypted documents: only their properties can be read
    if ole.has(b"EncryptedSummary") || ole.has(b"EncryptionInfo") {
        let reason = tr("Encrypted: the content needs the password.");
        return Ok(Some(office97_summary(ole, name, size, Some(reason.as_bytes()))));
    }
    let format = office97_format(ole);
    let doc = match format {
        OFFICE97_OUTLOOK_MSG => {
            let subtitle = glib::printf_s(&tr("Outlook message · %s"), &size_text(size));
            match outlook_message(ole, &subtitle) {
                Ok(doc) => doc,
                Err(e) => summary_because(ole, name, size, Failure::Error(e), &tr("The message cannot be read: %s.")),
            }
        }
        OFFICE97_WORD => {
            let props = ole_properties_read(ole);
            let subtitle = subtitle_with_size(props.as_ref(), format, size);
            let title = props.as_ref().and_then(|p| p.title.as_deref()).map(glib::until_nul).unwrap_or(name).to_vec();
            match doc_reader_preview(ole, &title, Some(&subtitle), max_text, !raw, zoom) {
                Ok(text) => text,
                Err(e) => summary_because(
                    ole,
                    name,
                    size,
                    Failure::of(e.error, e.encrypted),
                    &tr("The text cannot be read: %s."),
                ),
            }
        }
        OFFICE97_EXCEL | OFFICE97_EXCEL5 => {
            let book = match xls_reader_read(ole, &SheetRequest::for_view(table, cancel)) {
                Ok(book) => book,
                Err(e) => {
                    let failure = Failure::of(e.error, e.encrypted);
                    return Ok(Some(summary_because(ole, name, size, failure, &tr("The cells cannot be read: %s."))));
                }
            };
            // Like .xlsx: title, properties, sheet names, then the grids
            let mut out = OwnedDoc::new();
            let mut doc = out.writer();
            doc.set_layout(true, false);
            let sheets = &book.sheets;
            let format = ntr("%1$s · %2$u sheet · %3$s", "%1$s · %2$u sheets · %3$s", sheets.len() as u64);
            let subtitle = glib::printf(
                &format,
                &[Arg::S(book.format.as_bytes()), Arg::U(sheets.len() as c_uint), Arg::S(&size_text(size))],
            );
            doc.title(name, Some(&subtitle));
            if let Some(p) = ole_properties_read(ole) {
                ole_properties_card(&mut doc, &p);
            }
            if sheets.len() > 1 {
                let mut names = Vec::new();
                for (i, sheet) in sheets.iter().enumerate() {
                    if i > 0 {
                        names.extend_from_slice(" · ".as_bytes());
                    }
                    names.extend_from_slice(&sheet.name);
                }
                doc.field(tr("Sheets").as_bytes(), &names);
            }
            spreadsheet_append_sheets(&mut doc, &book, table);
            out
        }
        OFFICE97_POWERPOINT => {
            let deck = match ppt_reader_read(ole) {
                Ok(deck) => deck,
                Err(e) => {
                    let failure = Failure::of(e.error, e.encrypted);
                    return Ok(Some(summary_because(ole, name, size, failure, &tr("The slides cannot be read: %s."))));
                }
            };
            // Title and subtitle with the slide count found
            let mut props = ole_properties_read(ole).unwrap_or_else(ole_properties_new);
            props.slides = deck.slides.len() as c_int;
            let subtitle = subtitle_with_size(Some(&props), format, size);
            let title = props.title.as_deref().map(glib::until_nul).unwrap_or(name);
            slide_deck_preview(&deck, title, Some(&subtitle), max_drawn, zoom)
        }
        _ => office97_summary(ole, name, size, None),
    };
    Ok(Some(doc))
}
