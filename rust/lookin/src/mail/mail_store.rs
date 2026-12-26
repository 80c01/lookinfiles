//! Mail stores: Outlook .pst / .ost and Outlook Express .dbx headers
//! (mail/mail_store.rs)

#![forbid(unsafe_code)]

use crate::gettext::{ntr, tr};
use crate::glib::{self, Arg};
use crate::preview::preview_doc::{DocWriter, OwnedDoc};

/// Bytes of the file start to pass in
pub const MAIL_STORE_HEADER_BYTES: usize = 1024;

const DBX_MAGIC: &[u8; 4] = b"\xCF\xAD\x12\xFE";
const DBX_MESSAGES: u32 = 0x6F74_FDC5;
const DBX_FOLDERS: u32 = 0x6F74_FDC6;
const DBX_COUNT_OFFSET: usize = 0xC4;

fn u16le(p: &[u8]) -> u16 {
    u16::from_le_bytes([p[0], p[1]])
}

fn u32le(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

fn u64le(p: &[u8]) -> u64 {
    u32le(p) as u64 | ((u32le(&p[4..]) as u64) << 32)
}

fn looks_like(h: &[u8]) -> bool {
    h.len() >= 4 && (&h[..4] == b"!BDN" || &h[..4] == DBX_MAGIC)
}

/// Whether the file start h is an Outlook or Outlook Express store
pub fn mail_store_looks_like(h: &[u8]) -> bool {
    looks_like(h)
}

/// "1.2 MB (1234567 bytes)"
fn size_text(bytes: u64) -> Vec<u8> {
    let format = ntr("%1$s (%2$s byte)", "%1$s (%2$s bytes)", bytes.min(1_000_000));
    glib::printf(&format, &[Arg::S(&glib::format_size(bytes)), Arg::S(bytes.to_string().as_bytes())])
}

fn size_fields(doc: &mut DocWriter, recorded: u64, file_size: i64) {
    if recorded == 0 {
        return;
    }
    doc.field(tr("Size in header").as_bytes(), &size_text(recorded));
    if file_size >= 0 && (file_size as u64) < recorded {
        doc.note(tr("\nThe file is shorter than its header says: it is truncated.").as_bytes());
    }
}

fn pst_card(doc: &mut DocWriter, h: &[u8], name: &[u8], file_size: i64) {
    doc.set_monospace(); // aligned fields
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
    let subtitle = [what.as_bytes(), " · ".as_bytes(), charset.as_bytes()].concat();
    doc.title(name, Some(&subtitle));
    let detail = if ver == 36 {
        tr(" (Unicode, 4 KB pages: Outlook 2013 and later)")
    } else if unicode {
        tr(" (Unicode: Outlook 2003 and later)")
    } else if ansi {
        tr(" (ANSI: Outlook 97-2002, 2 GB at most)")
    } else {
        c"".to_owned()
    };
    doc.field(tr("Format version").as_bytes(), &[ver.to_string().as_bytes(), detail.as_bytes()].concat());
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
        doc.field(tr("Encryption").as_bytes(), value.as_bytes());
    }
    doc.note(
        tr("\nFolders and messages are not read: export them from Outlook (or with readpst) to mbox or .eml files to preview them here.")
        .as_bytes(),
    );
}

fn dbx_card(doc: &mut DocWriter, h: &[u8], name: &[u8], file_size: i64) {
    doc.set_monospace(); // aligned fields
    let type_ = if h.len() >= 8 { u32le(&h[4..]) } else { 0 };
    let kind = match type_ {
        DBX_MESSAGES => tr("Outlook Express mail folder (DBX)"),
        DBX_FOLDERS => tr("Outlook Express folder list (DBX)"),
        _ => tr("Outlook Express database (DBX)"),
    };
    doc.title(name, Some(kind.as_bytes()));
    if type_ == DBX_MESSAGES && h.len() >= DBX_COUNT_OFFSET + 4 {
        let count = u32le(&h[DBX_COUNT_OFFSET..]);
        // A message takes more than 16 bytes: a larger count is not one
        if file_size < 0 || count as i64 * 16 <= file_size {
            doc.field(tr("Messages").as_bytes(), count.to_string().as_bytes());
        }
    }
    if file_size >= 0 {
        doc.field(tr("Size").as_bytes(), &size_text(file_size as u64));
    }
    doc.note(
        tr("\nMessages are not read: export them from Outlook Express (or with undbx) to .eml files to preview them here.")
        .as_bytes(),
    );
}

/// The card of a store from its first bytes h (MAIL_STORE_HEADER_BYTES
/// are enough), None when it is not one
pub fn mail_store_preview(h: &[u8], name: &[u8], file_size: i64) -> Option<OwnedDoc> {
    if !looks_like(h) {
        return None;
    }
    let mut doc = OwnedDoc::new();
    if &h[..4] == b"!BDN" {
        pst_card(&mut doc.writer(), h, name, file_size);
    } else {
        dbx_card(&mut doc.writer(), h, name, file_size);
    }
    Some(doc)
}
