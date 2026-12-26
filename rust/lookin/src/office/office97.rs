//! Previews of OLE2 compound files (see office97.rs): the format comes from
//! the stream names, then its reader builds the preview; encrypted files, reader failures and other compound files show
//! the property card and the stream list.

#![forbid(unsafe_code)]

use crate::gettext::{ntr, tr};
use crate::glib::{self, Arg};
use crate::mail::mail_msg::mail_msg_read;
use crate::mail::mail_view::{mail_view_message, MAIL_VIEW_MAX_PART};
use crate::office::ole_props::{ole_properties_card, ole_properties_subtitle, OleProperties};
use crate::office::ole_reader::OleReader;
use crate::office::spreadsheet::{spreadsheet_append_sheets, SheetRequest};
use crate::preview::preview_doc::{DocTable, OwnedDoc, TableView};
use std::ffi::{c_double, CStr};

const MAX_STREAMS_LISTED: u32 = 200;

// Office97Format
/// The format of a compound file
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OleKind {
    Unknown,
    Word,
    Excel,
    Excel5,
    Powerpoint,
    OutlookMsg,
}

// OleEntryType
use crate::office::ole_reader::OleEntryKind;

impl OleReader {
    /// The format from the stream names
    pub fn office97_kind(&self) -> OleKind {
        if self.has(b"WordDocument") {
            return OleKind::Word;
        }
        if self.has(b"Workbook") {
            return OleKind::Excel;
        }
        if self.has(b"Book") {
            return OleKind::Excel5;
        }
        if self.has(b"PowerPoint Document") {
            return OleKind::Powerpoint;
        }
        for i in 0..self.n_entries() {
            if self.info(i).is_some_and(|info| info.depth == 0 && info.name.to_bytes().starts_with(b"__substg1.0_")) {
                return OleKind::OutlookMsg;
            }
        }
        OleKind::Unknown
    }
}

impl OleKind {
    /// "Word 97-2003 document", "Compound file"...
    pub fn label(self) -> Vec<u8> {
        match self {
            OleKind::Word => tr("Word 97-2003 document"),
            OleKind::Excel => tr("Excel 97-2003 workbook"),
            OleKind::Excel5 => tr("Excel 5.0/95 workbook"),
            OleKind::Powerpoint => tr("PowerPoint 97-2003 presentation"),
            OleKind::OutlookMsg => tr("Outlook message"),
            _ => tr("Compound file"),
        }
        .into_bytes()
    }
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

impl OleReader {
    /// The fallback: title, property card, a note (the reason, if any) and the
    /// stream list
    pub fn office97_summary(&mut self, name: &[u8], size: i64, reason: Option<&[u8]>) -> OwnedDoc {
        let mut out = OwnedDoc::new();
        let mut doc = out.writer();
        let format = self.office97_kind();
        doc.title(name, Some(&dot_join(&format.label(), &size_text(size))));
        let props = self.read_properties();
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
        let n = self.n_entries();
        let mut table = DocTable::new(2);
        table.set_header(&[tr("Name").as_bytes(), tr("Size").as_bytes()]);
        table.set_right_aligned(1);
        for i in 0..n.min(MAX_STREAMS_LISTED) {
            let Some(info) = self.info(i) else { continue };
            let mut label = vec![b' '; (info.depth as i64 * 2).unsigned_abs() as usize];
            label.extend_from_slice(&printable(info.name.to_bytes()));
            if info.type_ == OleEntryKind::Storage {
                label.push(b'/');
            }
            let bytes = if info.type_ == OleEntryKind::Stream { glib::format_size(info.size) } else { Vec::new() };
            table.add_row(&[label, bytes]);
        }
        doc.add_table(&table);
        if n > MAX_STREAMS_LISTED {
            doc.note(&glib::printf_u(&tr("The first %1$u of %2$u entries are listed."), &[MAX_STREAMS_LISTED, n]));
        }
        out
    }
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

impl OleReader {
    /// The summary with the reason a reader gave up
    /// (format: the translated "... cannot be read: %s.")
    fn summary_because(&mut self, name: &[u8], size: i64, failure: Failure, format: &str) -> OwnedDoc {
        let reason = match failure {
            Failure::Encrypted => tr("Encrypted: the content needs the password.").into_bytes(),
            Failure::Error(e) => glib::printf_s(format, e.message().as_bytes()),
        };
        self.office97_summary(name, size, Some(&reason))
    }
}

/// The subtitle of the properties with the size after it
fn subtitle_with_size(props: Option<&OleProperties>, format: OleKind, size: i64) -> Vec<u8> {
    let subtitle = ole_properties_subtitle(props, &format.label());
    if size >= 0 {
        dot_join(&subtitle, &glib::format_size(size as u64))
    } else {
        subtitle
    }
}

impl OleReader {
    /// The Outlook message of a compound file as mail_view shows it
    fn outlook_message(&mut self, subtitle: &[u8]) -> Result<OwnedDoc, ::glib::Error> {
        let msg = mail_msg_read(self, MAIL_VIEW_MAX_PART)?;
        Ok(mail_view_message(&msg, Some(subtitle)))
    }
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
    max_drawn: u32,
    raw: bool,
    table: Option<&TableView>,
    cancel: Option<&::gio::Cancellable>,
) -> Result<Option<OwnedDoc>, ::glib::Error> {
    let mut reader = OleReader::open(path)?;
    let ole = &mut reader;
    if raw && ole.office97_kind() != OleKind::Word {
        return Ok(None); // the hex dump
    }
    // Encrypted documents: only their properties can be read
    if ole.has(b"EncryptedSummary") || ole.has(b"EncryptionInfo") {
        let reason = tr("Encrypted: the content needs the password.");
        return Ok(Some(ole.office97_summary(name, size, Some(reason.as_bytes()))));
    }
    let format = ole.office97_kind();
    let doc = match format {
        OleKind::OutlookMsg => {
            let subtitle = glib::printf_s(&tr("Outlook message · %s"), &size_text(size));
            match ole.outlook_message(&subtitle) {
                Ok(doc) => doc,
                Err(e) => ole.summary_because(name, size, Failure::Error(e), &tr("The message cannot be read: %s.")),
            }
        }
        OleKind::Word => {
            let props = ole.read_properties();
            let subtitle = subtitle_with_size(props.as_ref(), format, size);
            let title = props.as_ref().and_then(|p| p.title.as_deref()).map(glib::until_nul).unwrap_or(name).to_vec();
            match ole.preview_doc(&title, Some(&subtitle), max_text, !raw, zoom) {
                Ok(text) => text,
                Err(e) => ole.summary_because(
                    name,
                    size,
                    Failure::of(e.error, e.encrypted),
                    &tr("The text cannot be read: %s."),
                ),
            }
        }
        OleKind::Excel | OleKind::Excel5 => {
            let book = match ole.read_xls(&SheetRequest::for_view(table, cancel)) {
                Ok(book) => book,
                Err(e) => {
                    let failure = Failure::of(e.error, e.encrypted);
                    return Ok(Some(ole.summary_because(name, size, failure, &tr("The cells cannot be read: %s."))));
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
                &[Arg::S(book.format.as_bytes()), Arg::U(sheets.len() as u32), Arg::S(&size_text(size))],
            );
            doc.title(name, Some(&subtitle));
            if let Some(p) = ole.read_properties() {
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
        OleKind::Powerpoint => {
            let deck = match ole.read_ppt() {
                Ok(deck) => deck,
                Err(e) => {
                    let failure = Failure::of(e.error, e.encrypted);
                    return Ok(Some(ole.summary_because(name, size, failure, &tr("The slides cannot be read: %s."))));
                }
            };
            // Title and subtitle with the slide count found
            let mut props = ole.read_properties().unwrap_or_else(OleProperties::new);
            props.slides = deck.slides.len() as i32;
            let subtitle = subtitle_with_size(Some(&props), format, size);
            let title = props.title.as_deref().map(glib::until_nul).unwrap_or(name);
            deck.preview(title, Some(&subtitle), max_drawn, zoom)
        }
        _ => ole.office97_summary(name, size, None),
    };
    Ok(Some(doc))
}
