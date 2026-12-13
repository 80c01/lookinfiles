//! Previews of OLE2 compound files (see office97.h): the format comes from
//! the stream names, then its reader builds the preview; encrypted files, reader failures and other compound files show
//! the property card and the stream list.

use crate::mail::mail_message::mail_message_free;
use crate::mail::mail_msg::mail_msg_read;
use crate::mail::mail_view::{mail_view_message, MAIL_VIEW_MAX_PART};
use crate::office::doc_reader::doc_reader_preview;
use crate::office::ppt_reader::ppt_reader_read;
use crate::office::slide_render::{slide_deck_free, slide_deck_preview};
use crate::office::xls_reader::xls_reader_read;
use crate::office::ole_props::{ole_properties_card, ole_properties_free, ole_properties_new, ole_properties_read, ole_properties_subtitle, OleProperties};
use crate::preview::preview_doc::{self, preview_doc_add_table, preview_doc_append_len, preview_doc_field, preview_doc_new, preview_doc_note, preview_doc_section, preview_doc_title, preview_table_add_row, preview_table_free, preview_table_new, preview_table_set_header, preview_table_set_right_aligned, PreviewDoc};
use crate::gettext::{ntr, tr, tr_static};
use crate::glib::{self, GErrorHead, Gboolean};
use crate::office::ole_reader::{ole_reader_free, ole_reader_get_info, ole_reader_get_n_entries, ole_reader_has, ole_reader_open, OleEntryInfo, OleReader};
use crate::office::spreadsheet::{spreadsheet_append_sheets, workbook_free, Sheet};
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

const MAX_STREAMS_LISTED: u32 = 200;
const SHEETS_SHOWN: c_uint = 3;
const SHEET_ROWS: c_uint = 300;

// Office97Format
const OFFICE97_UNKNOWN: c_int = 0;
const OFFICE97_WORD: c_int = 1;
const OFFICE97_EXCEL: c_int = 2;
const OFFICE97_EXCEL5: c_int = 3;
const OFFICE97_POWERPOINT: c_int = 4;
const OFFICE97_OUTLOOK_MSG: c_int = 5;

// OleEntryType
const OLE_ENTRY_STORAGE: c_int = 1;
const OLE_ENTRY_STREAM: c_int = 2;

extern "C" {
    fn g_format_size(size: u64) -> *mut c_char;
    fn g_clear_error(error: *mut *mut c_void);
}

/// Frees what it holds when it goes (g_autoptr / g_free of the C)
struct Owned<T>(*mut T, unsafe extern "C" fn(*mut T));

impl<T> Drop for Owned<T> {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer is owned and freed by its own function
            unsafe { (self.1)(self.0) }
        }
    }
}

/// A GError location as the readers take it
fn err_out(e: &mut *mut GErrorHead) -> *mut *mut c_void {
    (e as *mut *mut GErrorHead).cast()
}

unsafe extern "C" fn free(p: *mut c_char) {
    glib::g_free(p.cast());
}

/// A string to g_free()
fn owned(p: *mut c_char) -> Owned<c_char> {
    Owned(p, free)
}

unsafe fn has(ole: *const OleReader, path: &CStr) -> bool {
    ole_reader_has(ole, path.as_ptr()) != 0
}

/// The format from the stream names
///
/// # Safety
/// `ole` is an OleReader
#[no_mangle]
pub unsafe extern "C" fn office97_format(ole: *const OleReader) -> c_int {
    if has(ole, c"WordDocument") {
        return OFFICE97_WORD;
    }
    if has(ole, c"Workbook") {
        return OFFICE97_EXCEL;
    }
    if has(ole, c"Book") {
        return OFFICE97_EXCEL5;
    }
    if has(ole, c"PowerPoint Document") {
        return OFFICE97_POWERPOINT;
    }
    for i in 0..ole_reader_get_n_entries(ole) {
        let mut info: OleEntryInfo = std::mem::zeroed();
        if ole_reader_get_info(ole, i, &mut info) != 0 && info.depth == 0 && CStr::from_ptr(info.name).to_bytes().starts_with(b"__substg1.0_") {
            return OFFICE97_OUTLOOK_MSG;
        }
    }
    OFFICE97_UNKNOWN
}

/// "Word 97-2003 document", "Compound file"...
#[no_mangle]
pub extern "C" fn office97_format_label(format: c_int) -> *const c_char {
    match format {
        OFFICE97_WORD => tr_static("Word 97-2003 document"),
        OFFICE97_EXCEL => tr_static("Excel 97-2003 workbook"),
        OFFICE97_EXCEL5 => tr_static("Excel 5.0/95 workbook"),
        OFFICE97_POWERPOINT => tr_static("PowerPoint 97-2003 presentation"),
        OFFICE97_OUTLOOK_MSG => tr_static("Outlook message"),
        _ => tr_static("Compound file"),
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

/// g_format_size() as bytes
fn format_size(size: u64) -> Vec<u8> {
    // SAFETY: a new string, copied then freed
    unsafe { glib::take(g_format_size(size)).unwrap_or_default() }
}

/// The size as text, "" when unknown
fn size_text(size: i64) -> Vec<u8> {
    if size >= 0 {
        format_size(size as u64)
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

/// The fallback: title, property card, a note (reason, may be NULL) and the
/// stream list
///
/// # Safety
/// `ole` is an OleReader; `name` and `reason` are NULL or C strings
#[no_mangle]
pub unsafe extern "C" fn office97_summary(ole: *mut OleReader, name: *const c_char, size: i64, reason: *const c_char) -> *mut PreviewDoc {
    let doc = preview_doc_new();
    let format = office97_format(ole);
    let subtitle = glib::cstring(&dot_join(CStr::from_ptr(office97_format_label(format)).to_bytes(), &size_text(size)));
    preview_doc_title(doc, name, subtitle.as_ptr());
    let props = Owned(ole_properties_read(ole.cast()), ole_properties_free);
    if !props.0.is_null() {
        ole_properties_card(doc, props.0);
    }
    if !reason.is_null() {
        if !props.0.is_null() {
            preview_doc_append_len(doc, c"\n".as_ptr(), 1);
        }
        preview_doc_note(doc, reason);
    }
    preview_doc_section(doc, tr("Streams").as_ptr());
    let n = ole_reader_get_n_entries(ole);
    let table = Owned(preview_table_new(2), preview_table_free);
    let (h_name, h_size) = (tr("Name"), tr("Size"));
    let header = [h_name.as_ptr(), h_size.as_ptr()];
    preview_table_set_header(table.0, header.as_ptr());
    preview_table_set_right_aligned(table.0, 1);
    for i in 0..n.min(MAX_STREAMS_LISTED) {
        let mut info: OleEntryInfo = std::mem::zeroed();
        if ole_reader_get_info(ole, i, &mut info) == 0 {
            continue;
        }
        let mut label = vec![b' '; (info.depth as i64 * 2).unsigned_abs() as usize];
        label.extend_from_slice(&printable(CStr::from_ptr(info.name).to_bytes()));
        if info.type_ == OLE_ENTRY_STORAGE {
            label.push(b'/');
        }
        let bytes = if info.type_ == OLE_ENTRY_STREAM { format_size(info.size) } else { Vec::new() };
        let (label, bytes) = (glib::cstring(&label), glib::cstring(&bytes));
        let row = [label.as_ptr(), bytes.as_ptr()];
        preview_table_add_row(table.0, row.as_ptr(), 2);
    }
    preview_doc_add_table(doc, table.0);
    if n > MAX_STREAMS_LISTED {
        let note = glib::printf_u(&tr("The first %1$u of %2$u entries are listed."), &[MAX_STREAMS_LISTED, n]);
        let note = glib::cstring(&note);
        preview_doc_note(doc, note.as_ptr());
    }
    doc
}

/// g_strdup_printf(format, message) as a C string to keep
unsafe fn with_message(format: &CStr, err: *mut GErrorHead) -> Owned<c_char> {
    owned(glib::g_strdup_printf(format.as_ptr(), (*err).message))
}

/// The summary with the reason a reader gave up
/// (format: the translated "... cannot be read: %s.")
unsafe fn summary_because(ole: *mut OleReader, name: *const c_char, size: i64, encrypted: Gboolean, format: &CStr, err: &mut *mut GErrorHead) -> *mut PreviewDoc {
    let reason = if encrypted != 0 { owned(glib::strdup(tr("Encrypted: the content needs the password.").to_bytes())) } else { with_message(format, *err) };
    g_clear_error((err as *mut *mut GErrorHead).cast());
    office97_summary(ole, name, size, reason.0)
}

/// The subtitle of the properties with the size after it
unsafe fn subtitle_with_size(props: *const OleProperties, format: c_int, size: i64) -> Vec<u8> {
    let subtitle = glib::take(ole_properties_subtitle(props, office97_format_label(format))).unwrap_or_default();
    if size >= 0 {
        dot_join(&subtitle, &format_size(size as u64))
    } else {
        subtitle
    }
}

/// The preview of the compound file at path (see office97.h)
///
/// # Safety
/// `path` is a C string, `name` NULL or one, `error` NULL or a GError slot
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn office97_preview(path: *const c_char, name: *const c_char, size: i64, max_text: usize, zoom: c_double, max_drawn: c_uint, raw: Gboolean, error: *mut *mut c_void) -> *mut PreviewDoc {
    let ole_guard = Owned(ole_reader_open(path, error), ole_reader_free);
    if ole_guard.0.is_null() {
        return null_mut();
    }
    let ole = ole_guard.0;
    if raw != 0 && office97_format(ole) != OFFICE97_WORD {
        return null_mut(); // the hex dump
    }
    // Encrypted documents: only their properties can be read
    if has(ole, c"EncryptedSummary") || has(ole, c"EncryptionInfo") {
        let reason = tr("Encrypted: the content needs the password.");
        return office97_summary(ole, name, size, reason.as_ptr());
    }
    let format = office97_format(ole);
    let mut err: *mut GErrorHead = null_mut();
    let mut encrypted: Gboolean = 0;
    match format {
        OFFICE97_OUTLOOK_MSG => {
            let msg = Owned(mail_msg_read(ole.cast(), MAIL_VIEW_MAX_PART, err_out(&mut err)), mail_message_free);
            if msg.0.is_null() {
                return summary_because(ole, name, size, 0, &tr("The message cannot be read: %s."), &mut err);
            }
            let size_text = glib::cstring(&size_text(size));
            let subtitle = owned(glib::g_strdup_printf(tr("Outlook message · %s").as_ptr(), size_text.as_ptr()));
            mail_view_message(msg.0.cast(), subtitle.0)
        }
        OFFICE97_WORD => {
            let props = Owned(ole_properties_read(ole.cast()), ole_properties_free);
            let subtitle = glib::cstring(&subtitle_with_size(props.0, format, size));
            let title = if !props.0.is_null() && !(*props.0).title.is_null() { (*props.0).title.cast_const() } else { name };
            let text = doc_reader_preview(ole.cast(), title, subtitle.as_ptr(), max_text, (raw == 0) as Gboolean, zoom, &mut encrypted, err_out(&mut err));
            if !text.is_null() {
                return text;
            }
            summary_because(ole, name, size, encrypted, &tr("The text cannot be read: %s."), &mut err)
        }
        OFFICE97_EXCEL | OFFICE97_EXCEL5 => {
            let book = Owned(xls_reader_read(ole.cast(), SHEETS_SHOWN, SHEET_ROWS, &mut encrypted, err_out(&mut err)), workbook_free);
            if book.0.is_null() {
                return summary_because(ole, name, size, encrypted, &tr("The cells cannot be read: %s."), &mut err);
            }
            // Like .xlsx: title, properties, sheet names, then the grids
            let doc = preview_doc_new();
            preview_doc::set_layout(doc, true, false);
            let sheets = glib::ptr_array_items::<Sheet>((*book.0).sheets);
            let size_text = glib::cstring(&size_text(size));
            let format = ntr("%1$s · %2$u sheet · %3$s", "%1$s · %2$u sheets · %3$s", sheets.len() as u64);
            let subtitle = owned(glib::g_strdup_printf(format.as_ptr(), (*book.0).format, sheets.len() as c_uint, size_text.as_ptr()));
            preview_doc_title(doc, name, subtitle.0);
            let props = Owned(ole_properties_read(ole.cast()), ole_properties_free);
            if !props.0.is_null() {
                ole_properties_card(doc, props.0);
            }
            if sheets.len() > 1 {
                let mut names = Vec::new();
                for (i, &sheet) in sheets.iter().enumerate() {
                    if i > 0 {
                        names.extend_from_slice(" · ".as_bytes());
                    }
                    names.extend_from_slice(glib::cstr((*sheet).name).unwrap_or(b"(null)")); // %s of NULL
                }
                let names = glib::cstring(&names);
                preview_doc_field(doc, tr("Sheets").as_ptr(), names.as_ptr());
            }
            spreadsheet_append_sheets(doc, book.0, SHEETS_SHOWN, SHEET_ROWS);
            doc
        }
        OFFICE97_POWERPOINT => {
            let deck = Owned(ppt_reader_read(ole.cast(), &mut encrypted, err_out(&mut err)), slide_deck_free);
            if deck.0.is_null() {
                return summary_because(ole, name, size, encrypted, &tr("The slides cannot be read: %s."), &mut err);
            }
            // Title and subtitle with the slide count found
            let mut props = Owned(ole_properties_read(ole.cast()), ole_properties_free);
            if props.0.is_null() {
                props.0 = ole_properties_new();
            }
            (*props.0).slides = (*(*deck.0).slides).len as c_int;
            let subtitle = glib::cstring(&subtitle_with_size(props.0, format, size));
            let title = if !(*props.0).title.is_null() { (*props.0).title.cast_const() } else { name };
            slide_deck_preview(deck.0, title, subtitle.as_ptr(), max_drawn, zoom)
        }
        _ => office97_summary(ole, name, size, null_mut()),
    }
}
