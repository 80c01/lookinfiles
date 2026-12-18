//! Builds small Outlook .msg files (compound files with MAPI property
//! streams) with support/ole_builder.rs (was tests/msg_builder.h).

use super::ole_builder::{ob_put32, OleBuilder};
use glib::ffi::GBytes;

/// A Unicode string property stream "<prefix>__substg1.0_<id>001F"
pub fn msg_add_string(ob: &mut OleBuilder, prefix: &str, id: u32, utf8: &str) {
    let bytes: Vec<u8> = utf8.encode_utf16().flat_map(u16::to_le_bytes).collect();
    ob.add(&format!("{prefix}__substg1.0_{id:04X}001F"), &bytes);
}

pub fn msg_add_binary(ob: &mut OleBuilder, prefix: &str, id: u32, data: &[u8]) {
    ob.add(&format!("{prefix}__substg1.0_{id:04X}0102"), data);
}

/// The fixed property table with PR_CLIENT_SUBMIT_TIME (Unix time)
pub fn msg_add_time(ob: &mut OleBuilder, unix_time: i64) {
    let mut props = [0u8; 32 + 16];
    let ft = (unix_time as u64 + 11644473600) * 10000000;
    ob_put32(&mut props[32..], (0x0039 << 16) | 0x0040);
    ob_put32(&mut props[40..], ft as u32);
    ob_put32(&mut props[44..], (ft >> 32) as u32);
    ob.add("__properties_version1.0", &props);
}

/// RTF compressed with the "MELA" (stored) method
pub fn msg_stored_rtf(rtf: &str) -> Vec<u8> {
    let n = rtf.len() as u32;
    let mut h = [0u8; 16];
    ob_put32(&mut h, n + 12);
    ob_put32(&mut h[4..], n);
    ob_put32(&mut h[8..], 0x414C454D);
    let mut a = h.to_vec();
    a.extend_from_slice(rtf.as_bytes());
    a
}

/// A message: subject, sender, recipients, date, plain body (or none), one
/// attachment
pub fn msg_build(plain_body: bool, rtf_body: Option<&str>) -> *mut GBytes {
    let mut ob = OleBuilder::new();
    msg_add_string(&mut ob, "", 0x001A, "IPM.Note");
    msg_add_string(&mut ob, "", 0x0037, "Quarterly figures – Q3");
    msg_add_string(&mut ob, "", 0x0C1A, "Ann Müller");
    msg_add_string(&mut ob, "", 0x5D01, "ann@example.org");
    msg_add_string(&mut ob, "", 0x0E04, "Bob; Carol");
    msg_add_string(&mut ob, "", 0x0E03, "Team");
    msg_add_time(&mut ob, 1793293320); // 2026-10-29 17:02 UTC
    if plain_body {
        msg_add_string(&mut ob, "", 0x1000, "Hello Bob,\r\n\r\nThe figures are attached.\r\n\r\n> old quote\r\n");
    }
    if let Some(rtf) = rtf_body {
        msg_add_binary(&mut ob, "", 0x1009, &msg_stored_rtf(rtf));
    }
    let att = "__attach_version1.0_#00000000/";
    msg_add_string(&mut ob, att, 0x3707, "figures.csv");
    msg_add_string(&mut ob, att, 0x370E, "text/csv");
    msg_add_binary(&mut ob, att, 0x3701, b"quarter,files\nQ3,1876\n");
    ob.finish()
}
