//! Mail stores: Outlook .pst / .ost and Outlook Express .dbx headers
//! (src/mail/mail_store.h)

use crate::preview::preview_doc::{self as pd, PreviewDoc};
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstring, Gboolean};
use std::ffi::{c_char, CStr};
use std::ptr::null_mut;

/// Bytes of the file start to pass in
pub const MAIL_STORE_HEADER_BYTES: usize = 1024;

const DBX_MAGIC: &[u8; 4] = b"\xCF\xAD\x12\xFE";
const DBX_MESSAGES: u32 = 0x6F74_FDC5;
const DBX_FOLDERS: u32 = 0x6F74_FDC6;
const DBX_COUNT_OFFSET: usize = 0xC4;

extern "C" {
    fn g_format_size(size: u64) -> *mut c_char;
}

fn u16le(p: &[u8]) -> u16 {
    u16::from_le_bytes([p[0], p[1]])
}

fn u32le(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

fn u64le(p: &[u8]) -> u64 {
    u32le(p) as u64 | (u32le(&p[4..]) as u64) << 32
}

fn looks_like(h: &[u8]) -> bool {
    h.len() >= 4 && (&h[..4] == b"!BDN" || &h[..4] == DBX_MAGIC)
}

unsafe fn head<'a>(head: *const u8, len: usize) -> Option<&'a [u8]> {
    if head.is_null() {
        None
    } else if len == 0 {
        Some(&[])
    } else {
        Some(std::slice::from_raw_parts(head, len))
    }
}

/// # Safety
/// `head` is NULL or holds len bytes.
pub unsafe extern "C" fn mail_store_looks_like(h: *const u8, len: usize) -> Gboolean {
    head(h, len).is_some_and(looks_like) as Gboolean
}

/// "1.2 MB (1234567 bytes)"
unsafe fn size_text(bytes: u64) -> CStringOwned {
    let s = g_format_size(bytes);
    let count = cstring(bytes.to_string().as_bytes());
    let format = ntr("%1$s (%2$s byte)", "%1$s (%2$s bytes)", bytes.min(1_000_000));
    let out = glib::g_strdup_printf(format.as_ptr(), s, count.as_ptr());
    glib::g_free(s.cast());
    CStringOwned(out)
}

/// A g_malloc'd string, freed on drop
struct CStringOwned(*mut c_char);

impl Drop for CStringOwned {
    fn drop(&mut self) {
        // SAFETY: a g_malloc'd string
        unsafe { glib::g_free(self.0.cast()) }
    }
}

unsafe fn field(doc: *mut PreviewDoc, label: &CStr, value: &[u8]) {
    pd::preview_doc_field(doc, label.as_ptr(), cstring(value).as_ptr());
}

unsafe fn size_fields(doc: *mut PreviewDoc, recorded: u64, file_size: i64) {
    if recorded == 0 {
        return;
    }
    let s = size_text(recorded);
    pd::preview_doc_field(doc, tr("Size in header").as_ptr(), s.0);
    if file_size >= 0 && (file_size as u64) < recorded {
        pd::preview_doc_note(doc, tr("\nThe file is shorter than its header says: it is truncated.").as_ptr());
    }
}

unsafe fn pst_card(h: &[u8], name: *const c_char, file_size: i64) -> *mut PreviewDoc {
    let doc = pd::preview_doc_new();
    pd::set_monospace(doc); // aligned fields
    let len = h.len();
    let ost = len >= 10 && &h[8..10] == b"SO";
    let ver = if len >= 12 { u16le(&h[10..]) } else { 0 };
    let unicode = ver >= 23;
    let ansi = ver == 14 || ver == 15;
    let what = if ost { tr("Outlook offline store (OST)") } else { tr("Outlook data file (PST)") };
    let charset = if unicode {
        c"Unicode".to_owned()
    } else if ansi {
        c"ANSI".to_owned()
    } else {
        tr("unknown version")
    };
    let subtitle = cstring(&[what.as_bytes(), " · ".as_bytes(), charset.as_bytes()].concat());
    pd::preview_doc_title(doc, name, subtitle.as_ptr());
    let detail = if ver == 36 {
        tr(" (Unicode, 4 KB pages: Outlook 2013 and later)")
    } else if unicode {
        tr(" (Unicode: Outlook 2003 and later)")
    } else if ansi {
        tr(" (ANSI: Outlook 97-2002, 2 GB at most)")
    } else {
        c"".to_owned()
    };
    field(doc, &tr("Format version"), &[ver.to_string().as_bytes(), detail.as_bytes()].concat());
    // The root structure and the encryption byte: their place depends on the version
    let (mut eof, mut crypt) = (0u64, -1i32);
    if unicode && len > 513 {
        eof = u64le(&h[184..]);
        crypt = h[513] as i32;
    } else if ansi && len > 461 {
        eof = u32le(&h[168..]) as u64;
        crypt = h[461] as i32;
    }
    size_fields(doc, eof, file_size);
    if crypt >= 0 {
        let value = match crypt {
            0 => tr("none"),
            1 => tr("compressible (permutation)"),
            2 => tr("high (cyclic)"),
            16 => c"Windows Information Protection".to_owned(),
            _ => tr("unknown"),
        };
        pd::preview_doc_field(doc, tr("Encryption").as_ptr(), value.as_ptr());
    }
    pd::preview_doc_note(
        doc,
        tr("\nFolders and messages are not read: export them from Outlook (or with readpst) to mbox or .eml files to preview them here.")
        .as_ptr(),
    );
    doc
}

unsafe fn dbx_card(h: &[u8], name: *const c_char, file_size: i64) -> *mut PreviewDoc {
    let doc = pd::preview_doc_new();
    pd::set_monospace(doc); // aligned fields
    let type_ = if h.len() >= 8 { u32le(&h[4..]) } else { 0 };
    let kind = match type_ {
        DBX_MESSAGES => tr("Outlook Express mail folder (DBX)"),
        DBX_FOLDERS => tr("Outlook Express folder list (DBX)"),
        _ => tr("Outlook Express database (DBX)"),
    };
    pd::preview_doc_title(doc, name, kind.as_ptr());
    if type_ == DBX_MESSAGES && h.len() >= DBX_COUNT_OFFSET + 4 {
        let count = u32le(&h[DBX_COUNT_OFFSET..]);
        // A message takes more than 16 bytes: a larger count is not one
        if file_size < 0 || count as i64 * 16 <= file_size {
            field(doc, &tr("Messages"), count.to_string().as_bytes());
        }
    }
    if file_size >= 0 {
        let s = size_text(file_size as u64);
        pd::preview_doc_field(doc, tr("Size").as_ptr(), s.0);
    }
    pd::preview_doc_note(
        doc,
        tr("\nMessages are not read: export them from Outlook Express (or with undbx) to .eml files to preview them here.")
        .as_ptr(),
    );
    doc
}

/// # Safety
/// `h` is NULL or holds len bytes; `name` a C string.
pub unsafe extern "C" fn mail_store_preview(h: *const u8, len: usize, name: *const c_char, file_size: i64) -> *mut PreviewDoc {
    match head(h, len) {
        Some(h) if looks_like(h) => {
            if &h[..4] == b"!BDN" {
                pst_card(h, name, file_size)
            } else {
                dbx_card(h, name, file_size)
            }
        }
        _ => null_mut(),
    }
}
