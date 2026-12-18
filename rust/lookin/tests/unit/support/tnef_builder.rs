//! Builds small TNEF streams (winmail.dat) (was tests/tnef_builder.h).

fn tb_put16(a: &mut Vec<u8>, v: u32) {
    a.extend_from_slice(&[v as u8, (v >> 8) as u8]);
}

fn tb_put32(a: &mut Vec<u8>, v: u32) {
    a.extend_from_slice(&v.to_le_bytes());
}

fn tb_pad(a: &mut Vec<u8>) {
    while a.len() % 4 != 0 {
        a.push(0);
    }
}

pub fn tnef_new() -> Vec<u8> {
    let mut a = Vec::new();
    tb_put32(&mut a, 0x223E9F78);
    tb_put16(&mut a, 0x0001);
    a
}

/// One attribute: level, id | type << 16, data, checksum
pub fn tnef_attr(a: &mut Vec<u8>, level: u8, attr: u32, data: &[u8]) {
    a.push(level);
    tb_put32(a, attr);
    tb_put32(a, data.len() as u32);
    a.extend_from_slice(data);
    let sum: u32 = data.iter().map(|&b| b as u32).sum();
    tb_put16(a, sum & 0xFFFF);
}

/// A string attribute, its NUL included (s in the stream's 8-bit charset)
pub fn tnef_attr_string(a: &mut Vec<u8>, level: u8, attr: u32, s: &[u8]) {
    let mut v = s.to_vec();
    v.push(0);
    tnef_attr(a, level, attr, &v);
}

/// MAPI property blocks: count, then type, id, value(s)
pub fn mp_unicode(p: &mut Vec<u8>, id: u32, utf8: &str) {
    let w: Vec<u16> = utf8.encode_utf16().collect();
    let n = w.len() as u32;
    tb_put16(p, 0x001F);
    tb_put16(p, id);
    tb_put32(p, 1);
    tb_put32(p, (n + 1) * 2);
    for i in 0..=w.len() {
        tb_put16(p, if i < w.len() { w[i] as u32 } else { 0 });
    }
    tb_pad(p);
}

pub fn mp_binary(p: &mut Vec<u8>, id: u32, data: &[u8]) {
    tb_put16(p, 0x0102);
    tb_put16(p, id);
    tb_put32(p, 1);
    tb_put32(p, data.len() as u32);
    p.extend_from_slice(data);
    tb_pad(p);
}

pub fn mp_long(p: &mut Vec<u8>, id: u32, v: u32) {
    tb_put16(p, 0x0003);
    tb_put16(p, id);
    tb_put32(p, v);
}

/// A named property (string name), skipped by readers looking for ids
pub fn mp_named_long(p: &mut Vec<u8>, ascii_name: &str, v: u32) {
    tb_put16(p, 0x0003);
    tb_put16(p, 0x8001);
    p.extend_from_slice(&[0x11; 16]);
    tb_put32(p, 1);
    let n = ascii_name.len();
    tb_put32(p, (n as u32 + 1) * 2);
    for i in 0..=n {
        tb_put16(p, if i < n { ascii_name.as_bytes()[i] as u32 } else { 0 });
    }
    tb_pad(p);
    tb_put32(p, v);
}

pub fn mp_block(count: u32) -> Vec<u8> {
    let mut p = Vec::new();
    tb_put32(&mut p, count);
    p
}

/// A winmail.dat: subject and sender as attributes, the HTML body and the
/// sender's address as MAPI properties, two attachments
pub fn tnef_build() -> Vec<u8> {
    let mut a = tnef_new();
    let cp: u32 = 1252;
    tnef_attr(&mut a, 1, 0x00069007, &cp.to_le_bytes()); // attOemCodepage
    tnef_attr_string(&mut a, 1, 0x00078008, b"IPM.Microsoft Mail.Note"); // attMessageClass
    tnef_attr_string(&mut a, 1, 0x00018004, b"Caf\xe9 menu"); // attSubject
    let mut date = [0u8; 14];
    let dtr: [u16; 7] = [2026, 10, 28, 9, 30, 0, 3];
    for i in 0..7 {
        date[2 * i] = dtr[i] as u8;
        date[2 * i + 1] = (dtr[i] >> 8) as u8;
    }
    tnef_attr(&mut a, 1, 0x00038005, &date); // attDateSent

    let mut props = mp_block(4);
    mp_named_long(&mut props, "Flags", 7);
    mp_unicode(&mut props, 0x0C1A, "Chef Léon");
    mp_unicode(&mut props, 0x5D01, "leon@example.org");
    let html = "<html><body><p>Today: <b>soupe à l'oignon</b></p></body></html>";
    mp_binary(&mut props, 0x1013, html.as_bytes());
    tnef_attr(&mut a, 1, 0x00069003, &props); // attMAPIProps

    let renddata = b"\x01\x00\xff\xff\xff\xff\x00\x00\x00\x00\x00\x00\x00\x00";
    // Attachment 1: 8.3 title, long name and MIME type in its properties
    tnef_attr(&mut a, 2, 0x00069002, renddata); // attAttachRenddata
    tnef_attr_string(&mut a, 2, 0x00018010, b"MENU~1.TXT");
    tnef_attr(&mut a, 2, 0x0006800F, b"Soupe\nGratin\nTarte\n");
    let mut props = mp_block(3);
    mp_long(&mut props, 0x3705, 1);
    mp_unicode(&mut props, 0x3707, "menu de la semaine.txt");
    mp_unicode(&mut props, 0x370E, "text/plain");
    tnef_attr(&mut a, 2, 0x00069005, &props);

    // Attachment 2: title and data only
    tnef_attr(&mut a, 2, 0x00069002, renddata);
    tnef_attr_string(&mut a, 2, 0x00018010, b"photo.png");
    let mut png = [0x42u8; 300];
    png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
    tnef_attr(&mut a, 2, 0x0006800F, &png);
    a
}
