//! X.509 certificates and keys for the preview (formats/cert_view.rs)

#![forbid(unsafe_code)]

use crate::preview::preview_doc::{self as pd, DocWriter};
use crate::gettext::{ntr, tr};
use crate::glib;
use gtk4::gio::{self, prelude::InetAddressExt};
use gtk4::glib::ChecksumType;
use std::ffi::{c_int, c_uint, CStr, CString};

/// Most certificates described in detail (a CA bundle has 140)
const MAX_DETAILED: u32 = 20;
const STYLE_BOLD: c_int = pd::STYLE_BOLD;
const STYLE_ERROR: c_int = pd::STYLE_ERROR;
const STYLE_WARNING: c_int = pd::STYLE_WARNING;
const STYLE_SUCCESS: c_int = pd::STYLE_SUCCESS;

const TAG_BOOLEAN: u32 = 0x01;
const TAG_INTEGER: u32 = 0x02;
const TAG_BIT_STRING: u32 = 0x03;
const TAG_OCTET_STRING: u32 = 0x04;
const TAG_OID: u32 = 0x06;
const TAG_SEQUENCE: u32 = 0x30;
const TAG_UTC_TIME: u32 = 0x17;
const TAG_GENERALIZED_TIME: u32 = 0x18;

/// What an X.509 certificate says
#[derive(Default)]
pub struct X509Info {
    /// "CN=x, O=y"
    pub subject: Vec<u8>,
    /// The first common name
    pub subject_cn: Option<Vec<u8>>,
    pub issuer: Vec<u8>,
    /// "0A:FF..."
    pub serial: Vec<u8>,
    /// Unix times, -1 when unknown
    pub not_before: i64,
    pub not_after: i64,
    /// "RSA 2048 bits", "EC P-256"...
    pub key: Vec<u8>,
    pub signature: Vec<u8>,
    /// "DNS:x", "IP:192.0.2.1"...
    pub alt_names: Vec<Vec<u8>>,
    /// 1 for a CA, 0 if not, -1 when not said
    pub is_ca: c_int,
    pub key_usage: Option<Vec<u8>>,
    pub ext_key_usage: Option<Vec<u8>>,
    pub sha256: Vec<u8>,
    pub sha1: Vec<u8>,
    pub version: c_uint,
}

// --- DER reading ---

#[derive(Clone, Copy)]
struct Der<'a>(&'a [u8]);

impl<'a> Der<'a> {
    /// Next element: tag and content; None if damaged
    fn next(&mut self) -> Option<(u32, Der<'a>)> {
        let d = self.0;
        if d.len() < 2 {
            return None;
        }
        let tag = d[0] as u32;
        let mut pos = 2;
        let mut n = d[1] as usize;
        if n & 0x80 != 0 {
            let bytes = n & 0x7f;
            if bytes == 0 || bytes > 4 || pos + bytes > d.len() {
                return None;
            }
            n = 0;
            for _ in 0..bytes {
                n = (n << 8) | d[pos] as usize;
                pos += 1;
            }
        }
        if n > d.len() - pos {
            return None;
        }
        self.0 = &d[pos + n..];
        Some((tag, Der(&d[pos..pos + n])))
    }

    /// Next element, which must have this tag
    fn expect(&mut self, tag: u32) -> Option<Der<'a>> {
        let mut copy = *self;
        match copy.next() {
            Some((t, inner)) if t == tag => {
                *self = copy;
                Some(inner)
            }
            _ => None,
        }
    }
}

fn oid_string(oid: Der) -> String {
    let mut s = String::new();
    let mut value: u64 = 0;
    let mut first = true;
    for &b in oid.0 {
        value = (value << 7) | (b & 0x7f) as u64;
        if b & 0x80 == 0 {
            if first {
                let a = if value < 40 { 0 } else if value < 80 { 1 } else { 2 };
                s.push_str(&format!("{a}.{}", value - a * 40));
                first = false;
            } else {
                s.push_str(&format!(".{value}"));
            }
            value = 0;
        }
    }
    s
}

fn hex_colon(p: &[u8]) -> Vec<u8> {
    p.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":").into_bytes()
}

/// g_unichar_to_utf8() of any value below 0x10000 (surrogates included)
fn push_unichar(out: &mut Vec<u8>, c: u32) {
    if c < 0x80 {
        out.push(c as u8);
    } else if c < 0x800 {
        out.extend_from_slice(&[0xc0 | (c >> 6) as u8, 0x80 | (c & 0x3f) as u8]);
    } else {
        out.extend_from_slice(&[0xe0 | (c >> 12) as u8, 0x80 | ((c >> 6) & 0x3f) as u8, 0x80 | (c & 0x3f) as u8]);
    }
}

/// Up to a NUL, as C reads a string
fn c_part(s: &[u8]) -> &[u8] {
    &s[..s.iter().position(|&b| b == 0).unwrap_or(s.len())]
}

/// Directory string of a name attribute as UTF-8 (up to a NUL: C kept it
/// as a C string)
fn der_string(tag: u32, v: Der) -> Vec<u8> {
    if tag == 0x1e {
        // BMPString: UTF-16 big-endian
        let mut s = Vec::new();
        for pair in v.0.chunks_exact(2) {
            push_unichar(&mut s, (pair[0] as u32) << 8 | pair[1] as u32);
        }
        return c_part(&s).to_vec();
    }
    if tag == 0x14 {
        // T61String: treated as Latin-1
        if let Some(s) = glib::convert(v.0, c"UTF-8", c"ISO-8859-1") {
            return s;
        }
    }
    c_part(&glib::make_valid(v.0)).to_vec()
}

const NAME_ATTRS: [(&str, &str); 18] = [
    ("2.5.4.3", "CN"),
    ("2.5.4.6", "C"),
    ("2.5.4.7", "L"),
    ("2.5.4.8", "ST"),
    ("2.5.4.10", "O"),
    ("2.5.4.11", "OU"),
    ("2.5.4.5", "serialNumber"),
    ("2.5.4.9", "street"),
    ("2.5.4.17", "postalCode"),
    ("2.5.4.97", "organizationIdentifier"),
    ("1.2.840.113549.1.9.1", "emailAddress"),
    ("0.9.2342.19200300.100.1.25", "DC"),
    ("0.9.2342.19200300.100.1.1", "UID"),
    ("2.5.4.4", "SN"),
    ("2.5.4.42", "GN"),
    ("2.5.4.12", "title"),
    ("1.3.6.1.4.1.311.60.2.1.3", "jurisdictionC"),
    ("2.5.4.15", "businessCategory"),
];

/// "CN=x, O=y", the order of the certificate reversed (as OpenSSL
/// -nameopt RFC2253 does), and the first common name
fn parse_name(mut name: Der) -> (Vec<u8>, Option<Vec<u8>>) {
    let mut parts: Vec<Vec<u8>> = Vec::new();
    let mut cn = None;
    while let Some((_, mut set)) = name.next() {
        while let Some(mut atv) = set.expect(TAG_SEQUENCE) {
            let Some(oid) = atv.expect(TAG_OID) else { continue };
            let Some((vtag, value)) = atv.next() else { continue };
            let id = oid_string(oid);
            let text = der_string(vtag, value);
            let label = NAME_ATTRS.iter().find(|a| a.0 == id).map_or(id.as_str(), |a| a.1);
            if cn.is_none() && id == "2.5.4.3" {
                cn = Some(text.clone());
            }
            parts.insert(0, [label.as_bytes(), b"=", &text].concat());
        }
    }
    (parts.join(&b", "[..]), cn)
}

fn parse_time(tag: u32, t: Der) -> i64 {
    if t.0.len() >= 32 {
        return -1;
    }
    let widths: &[usize] = match tag {
        TAG_UTC_TIME => &[2, 2, 2, 2, 2, 2],
        TAG_GENERALIZED_TIME => &[4, 2, 2, 2, 2, 2],
        _ => return -1,
    };
    // sscanf(): the seconds stay 0 when missing
    let mut v = glib::scan_ints(t.0, widths);
    if v.len() < 5 {
        return -1;
    }
    v.resize(6, 0);
    let mut year = v[0];
    if tag == TAG_UTC_TIME {
        year += if year < 50 { 2000 } else { 1900 };
    }
    match gtk4::glib::DateTime::from_utc(year, v[1], v[2], v[3], v[4], v[5] as f64) {
        Ok(dt) => dt.to_unix(),
        Err(_) => -1,
    }
}

const ALGORITHMS: [(&str, &str); 20] = [
    ("1.2.840.113549.1.1.1", "RSA"),
    ("1.2.840.113549.1.1.4", "MD5 with RSA"),
    ("1.2.840.113549.1.1.5", "SHA-1 with RSA"),
    ("1.2.840.113549.1.1.10", "RSASSA-PSS"),
    ("1.2.840.113549.1.1.11", "SHA-256 with RSA"),
    ("1.2.840.113549.1.1.12", "SHA-384 with RSA"),
    ("1.2.840.113549.1.1.13", "SHA-512 with RSA"),
    ("1.2.840.10045.2.1", "EC"),
    ("1.2.840.10045.4.1", "ECDSA with SHA-1"),
    ("1.2.840.10045.4.3.2", "ECDSA with SHA-256"),
    ("1.2.840.10045.4.3.3", "ECDSA with SHA-384"),
    ("1.2.840.10045.4.3.4", "ECDSA with SHA-512"),
    ("1.2.840.10040.4.1", "DSA"),
    ("1.2.840.10040.4.3", "DSA with SHA-1"),
    ("2.16.840.1.101.3.4.3.2", "DSA with SHA-256"),
    ("1.3.101.110", "X25519"),
    ("1.3.101.111", "X448"),
    ("1.3.101.112", "Ed25519"),
    ("1.3.101.113", "Ed448"),
    ("1.2.643.7.1.1.1.1", "GOST R 34.10-2012 256"),
];

const CURVES: [(&str, &str); 5] = [
    ("1.2.840.10045.3.1.7", "P-256"),
    ("1.3.132.0.34", "P-384"),
    ("1.3.132.0.35", "P-521"),
    ("1.3.132.0.10", "secp256k1"),
    ("1.3.36.3.3.2.8.1.1.7", "brainpoolP256r1"),
];

fn algorithm_name(mut alg_id: Der) -> String {
    let Some(oid) = alg_id.expect(TAG_OID) else { return "unknown".into() };
    let id = oid_string(oid);
    ALGORITHMS.iter().find(|a| a.0 == id).map_or(id, |a| a.1.to_string())
}

/// Bits of a big-endian unsigned INTEGER
fn integer_bits(n: Der) -> u32 {
    let n = &n.0[n.0.iter().take_while(|&&b| b == 0).count()..];
    match n.first() {
        None => 0,
        Some(&top) => (n.len() as u32 - 1) * 8 + (8 - top.leading_zeros()),
    }
}

/// "RSA 2048 bits", "EC P-256"... of a SubjectPublicKeyInfo
fn describe_key(mut spki: Der) -> Vec<u8> {
    let (Some(mut alg), Some(key)) = (spki.expect(TAG_SEQUENCE), spki.expect(TAG_BIT_STRING)) else {
        return b"unknown".to_vec();
    };
    let name = algorithm_name(alg);
    alg.expect(TAG_OID);
    if name == "RSA" && key.0.len() > 1 {
        // Skip the unused-bits byte
        let mut bits = Der(&key.0[1..]);
        if let Some(modulus) = bits.expect(TAG_SEQUENCE).and_then(|mut seq| seq.expect(TAG_INTEGER)) {
            return glib::printf_u(&tr("RSA %u bits"), &[integer_bits(modulus)]);
        }
    } else if name == "EC" {
        if let Some(curve) = alg.expect(TAG_OID) {
            let id = oid_string(curve);
            let curve_name = CURVES.iter().find(|c| c.0 == id).map_or(id.as_str(), |c| c.1);
            return format!("EC {curve_name}").into_bytes();
        }
    }
    name.into_bytes()
}

fn parse_alt_names(names: &mut Vec<Vec<u8>>, mut value: Der) {
    let Some(mut seq) = value.expect(TAG_SEQUENCE) else { return };
    while let Some((tag, item)) = seq.next() {
        let prefix: &[u8] = match tag {
            0x82 => b"DNS:",
            0x81 => b"email:",
            0x86 => b"URI:",
            0x87 if item.0.len() == 4 || item.0.len() == 16 => {
                let bytes = match item.0.len() {
                    4 => gio::InetAddressBytes::V4(item.0.try_into().expect("4 bytes")),
                    _ => gio::InetAddressBytes::V6(item.0.try_into().expect("16 bytes")),
                };
                let text = gio::InetAddress::from_bytes(bytes).to_str();
                names.push([&b"IP:"[..], text.as_bytes()].concat());
                continue;
            }
            _ => continue,
        };
        // "%.*s": up to a NUL
        names.push([prefix, c_part(item.0)].concat());
    }
}

fn key_usage_name(i: usize) -> CString {
    match i {
        0 => tr("Digital Signature"),
        1 => tr("Non Repudiation"),
        2 => tr("Key Encipherment"),
        3 => tr("Data Encipherment"),
        4 => tr("Key Agreement"),
        5 => tr("Certificate Sign"),
        6 => tr("CRL Sign"),
        7 => tr("Encipher Only"),
        _ => tr("Decipher Only"),
    }
}

/// The names joined with ", " as C appended them (no separator while the
/// text is empty), None when empty
fn join_nonempty(names: Vec<Vec<u8>>) -> Option<Vec<u8>> {
    let mut joined = Vec::new();
    for name in names {
        if !joined.is_empty() {
            joined.extend_from_slice(b", ");
        }
        joined.extend(name);
    }
    (!joined.is_empty()).then_some(joined)
}

fn parse_key_usage(mut value: Der) -> Option<Vec<u8>> {
    let bits = value.expect(TAG_BIT_STRING).filter(|b| b.0.len() >= 2)?;
    let names = (0..9).filter(|&i| bits.0.get(1 + i / 8).is_some_and(|&b| b & (0x80 >> (i % 8)) != 0)).map(|i| key_usage_name(i).into_bytes()).collect();
    join_nonempty(names)
}

fn ext_key_usage_name(oid: &str) -> Option<CString> {
    Some(match oid {
        "1.3.6.1.5.5.7.3.1" => tr("TLS Web Server Authentication"),
        "1.3.6.1.5.5.7.3.2" => tr("TLS Web Client Authentication"),
        "1.3.6.1.5.5.7.3.3" => tr("Code Signing"),
        "1.3.6.1.5.5.7.3.4" => tr("E-mail Protection"),
        "1.3.6.1.5.5.7.3.8" => tr("Time Stamping"),
        "1.3.6.1.5.5.7.3.9" => tr("OCSP Signing"),
        "2.5.29.37.0" => tr("Any"),
        _ => return None,
    })
}

fn parse_ext_key_usage(mut value: Der) -> Option<Vec<u8>> {
    let mut seq = value.expect(TAG_SEQUENCE)?;
    let mut names = Vec::new();
    while let Some(oid) = seq.expect(TAG_OID) {
        let id = oid_string(oid);
        names.push(ext_key_usage_name(&id).map_or(id.into_bytes(), CString::into_bytes));
    }
    join_nonempty(names)
}

fn parse_extensions(info: &mut X509Info, mut exts: Der) {
    let Some(mut seq) = exts.expect(TAG_SEQUENCE) else { return };
    while let Some(mut ext) = seq.expect(TAG_SEQUENCE) {
        let Some(oid) = ext.expect(TAG_OID) else { continue };
        ext.expect(TAG_BOOLEAN);
        let Some(mut value) = ext.expect(TAG_OCTET_STRING) else { continue };
        match oid_string(oid).as_str() {
            "2.5.29.17" => parse_alt_names(&mut info.alt_names, value),
            "2.5.29.19" => {
                let ca = value.expect(TAG_SEQUENCE).and_then(|mut bc| bc.expect(TAG_BOOLEAN));
                info.is_ca = ca.is_some_and(|ca| ca.0.len() == 1 && ca.0[0] != 0) as c_int;
            }
            "2.5.29.15" => info.key_usage = parse_key_usage(value),
            "2.5.29.37" => info.ext_key_usage = parse_ext_key_usage(value),
            _ => {}
        }
    }
}

fn fingerprint(kind: ChecksumType, der: &[u8]) -> Vec<u8> {
    let mut sum = gtk4::glib::Checksum::new(kind).expect("a checksum type GLib has");
    sum.update(der);
    hex_colon(&sum.digest())
}

/// The fields of a DER certificate, or none when it is not one
pub fn x509_parse(der: &[u8]) -> Option<X509Info> {
    let mut all = Der(der);
    let mut cert = all.expect(TAG_SEQUENCE)?;
    let mut tbs = cert.expect(TAG_SEQUENCE)?;
    let sig_alg = cert.expect(TAG_SEQUENCE)?;
    let mut info = X509Info { is_ca: -1, version: 1, not_before: -1, not_after: -1, ..Default::default() };
    if let Some(mut version) = tbs.expect(0xa0) {
        if let Some(v) = version.expect(TAG_INTEGER).filter(|v| v.0.len() == 1) {
            info.version = v.0[0] as u32 + 1;
        }
    }
    let serial = tbs.expect(TAG_INTEGER)?;
    tbs.expect(TAG_SEQUENCE)?;
    let issuer = tbs.expect(TAG_SEQUENCE)?;
    let mut validity = tbs.expect(TAG_SEQUENCE)?;
    let subject = tbs.expect(TAG_SEQUENCE)?;
    let spki = tbs.expect(TAG_SEQUENCE)?;
    info.serial = hex_colon(serial.0);
    info.signature = algorithm_name(sig_alg).into_bytes();
    info.issuer = parse_name(issuer).0;
    (info.subject, info.subject_cn) = parse_name(subject);
    if let Some((tag, t)) = validity.next() {
        info.not_before = parse_time(tag, t);
    }
    if let Some((tag, t)) = validity.next() {
        info.not_after = parse_time(tag, t);
    }
    info.key = describe_key(spki);
    while let Some((tag, ext)) = tbs.next() {
        if tag == 0xa3 {
            parse_extensions(&mut info, ext);
        }
    }
    let cert_len = der.len() - all.0.len();
    info.sha256 = fingerprint(ChecksumType::Sha256, &der[..cert_len]);
    info.sha1 = fingerprint(ChecksumType::Sha1, &der[..cert_len]);
    Some(info)
}

// --- PEM ---

struct PemBlock {
    /// "CERTIFICATE", "PRIVATE KEY"...
    label: Vec<u8>,
    der: Vec<u8>,
}

/// g_strstr_len(): needle in text[from..end], stopping at a NUL
fn strstr_len(text: &[u8], from: usize, end: usize, needle: &[u8]) -> Option<usize> {
    if end - from < needle.len() {
        return None;
    }
    let mut p = from;
    while p <= end - needle.len() && text[p] != 0 {
        if &text[p..p + needle.len()] == needle {
            return Some(p);
        }
        p += 1;
    }
    None
}

/// g_base64_decode() of text (up to a NUL): characters outside the
/// alphabet skipped, '=' ends a group
fn base64_decode(text: &[u8]) -> Vec<u8> {
    fn rank(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a') as u32 + 26,
            b'0'..=b'9' => (c - b'0') as u32 + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => 0,
            _ => return None,
        })
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 3);
    let (mut v, mut i, mut last) = (0u32, 0, [0u8; 2]);
    for &c in glib::until_nul(text) {
        let Some(r) = rank(c) else { continue };
        last = [c, last[0]];
        v = (v << 6) | r;
        i += 1;
        if i == 4 {
            out.push((v >> 16) as u8);
            if last[1] != b'=' {
                out.push((v >> 8) as u8);
            }
            if last[0] != b'=' {
                out.push(v as u8);
            }
            i = 0;
        }
    }
    out
}

fn pem_blocks(text: &[u8]) -> Vec<PemBlock> {
    let end = text.len();
    let mut blocks = Vec::new();
    let mut p = 0;
    while p < end {
        let Some(begin) = strstr_len(text, p, end, b"-----BEGIN ") else { break };
        let label_start = begin + 11;
        let Some(label_end) = strstr_len(text, label_start, end, b"-----") else { break };
        let label = text[label_start..label_end].to_vec();
        let marker = [&b"-----END "[..], &label, b"-----"].concat();
        let body = label_end + 5;
        let Some(stop) = strstr_len(text, body, end, &marker) else { break };
        // Base64 body, skipping headers ("Proc-Type: ...") and blank lines
        let mut b64 = Vec::new();
        for line in text[body..stop].split(|&b| b == b'\n') {
            let line = glib::strip(line);
            if !line.contains(&b':') {
                b64.extend_from_slice(line);
            }
        }
        blocks.push(PemBlock { label, der: base64_decode(&b64) });
        p = stop + 1;
    }
    blocks
}

// --- Display ---

fn format_date(t: i64) -> Vec<u8> {
    if t < 0 {
        return b"unknown".to_vec();
    }
    let date = gtk4::glib::DateTime::from_unix_utc(t).ok().and_then(|dt| dt.format("%Y-%m-%d %H:%M UTC").ok());
    date.map(|d| d.as_bytes().to_vec()).unwrap_or_default()
}

/// A "label  value" line (nothing for none)
fn field(doc: &mut DocWriter, label: &CStr, value: Option<&[u8]>) {
    if let Some(value) = value {
        doc.field(label.to_bytes(), value);
    }
}

fn field_styled(doc: &mut DocWriter, label: &CStr, value: &[u8], style: c_int) {
    doc.field_styled(label.to_bytes(), value, style);
}

/// A format taking one int
fn printf_d(format: &CStr, n: c_int) -> Vec<u8> {
    glib::printf(format, &[glib::Arg::D(n)])
}

fn append_validity(doc: &mut DocWriter, info: &X509Info, now: i64) {
    field(doc, &tr("Valid from"), Some(&format_date(info.not_before)));
    field(doc, &tr("Valid until"), Some(&format_date(info.not_after)));
    if info.not_after < 0 {
        return;
    }
    let days = (info.not_after - now) / 86400;
    let (status, style) = if info.not_before > now {
        (tr("not valid yet").into_bytes(), STYLE_WARNING)
    } else if info.not_after < now {
        let ago = (now - info.not_after) / 86400;
        let status = if ago == 0 { tr("expired today").into_bytes() } else { printf_d(&ntr("expired %d day ago", "expired %d days ago", ago as u64), ago as c_int) };
        (status, STYLE_ERROR)
    } else {
        let status = printf_d(&ntr("valid, expires in %d day", "valid, expires in %d days", days as u64), days as c_int);
        (status, if days < 30 { STYLE_WARNING } else { STYLE_SUCCESS })
    };
    field_styled(doc, &tr("Status"), &status, style);
}

fn append_certificate(doc: &mut DocWriter, info: &X509Info, now: i64) {
    // The strings were C strings
    let subject = glib::until_nul(&info.subject);
    let issuer = glib::until_nul(&info.issuer);
    field_styled(doc, &tr("Subject"), subject, STYLE_BOLD);
    let issuer = if subject == issuer { glib::printf_s(&tr("%s (self-signed)"), issuer) } else { issuer.to_vec() };
    field(doc, &tr("Issuer"), Some(&issuer));
    append_validity(doc, info, now);
    let alt_names = &info.alt_names;
    if !alt_names.is_empty() {
        let mut names = alt_names.iter().take(50).map(|n| glib::until_nul(n)).collect::<Vec<_>>().join(&b'\n');
        if alt_names.len() > 50 {
            names.extend(glib::printf_u(&tr("\n… %u more"), &[(alt_names.len() - 50) as u32]));
        }
        field(doc, &tr("Alt names"), Some(&names));
    }
    field(doc, &tr("Public key"), Some(&info.key));
    field(doc, &tr("Signature"), Some(&info.signature));
    if info.is_ca >= 0 {
        field(doc, &tr("CA"), Some(if info.is_ca != 0 { tr("yes") } else { tr("no") }.as_bytes()));
    }
    field(doc, &tr("Key usage"), info.key_usage.as_deref());
    field(doc, &tr("Extended use"), info.ext_key_usage.as_deref());
    field(doc, &tr("Serial"), Some(&info.serial));
    field(doc, &tr("Version"), Some(info.version.to_string().as_bytes()));
    field(doc, &tr("SHA-256"), Some(&info.sha256));
    field(doc, &tr("SHA-1"), Some(&info.sha1));
}

/// Name of a private key block, from its PEM label
fn key_kind(label: &[u8]) -> Option<&'static [u8]> {
    Some(match label {
        b"RSA PRIVATE KEY" => b"RSA private key (PKCS #1)",
        b"EC PRIVATE KEY" => b"EC private key",
        b"DSA PRIVATE KEY" => b"DSA private key",
        b"OPENSSH PRIVATE KEY" => b"OpenSSH private key",
        b"ENCRYPTED PRIVATE KEY" => b"Encrypted private key (PKCS #8)",
        b"PRIVATE KEY" => b"Private key (PKCS #8)",
        _ => return None,
    })
}

/// PKCS #8 PrivateKeyInfo: SEQUENCE { version, AlgorithmIdentifier, key }
fn pkcs8_algorithm(der: &[u8]) -> Option<Vec<u8>> {
    let mut seq = Der(der).expect(TAG_SEQUENCE)?;
    seq.expect(TAG_INTEGER)?;
    seq.expect(TAG_SEQUENCE).map(|alg| algorithm_name(alg).into_bytes())
}

/// PKCS #10 request: SEQUENCE { info SEQUENCE { version, subject, spki, ... }, ... }
fn append_request(doc: &mut DocWriter, der: &[u8]) {
    let parts = (|| {
        let mut info = Der(der).expect(TAG_SEQUENCE)?.expect(TAG_SEQUENCE)?;
        info.expect(TAG_INTEGER)?;
        Some((info.expect(TAG_SEQUENCE)?, info.expect(TAG_SEQUENCE)?))
    })();
    if let Some((subject, spki)) = parts {
        let name = parse_name(subject).0;
        let key = describe_key(spki);
        field_styled(doc, &tr("Subject"), &name, STYLE_BOLD);
        field(doc, &tr("Public key"), Some(&key));
    }
}

fn section(doc: &mut DocWriter, title: &[u8]) {
    doc.section(title);
}

fn is_certificate(label: &[u8]) -> bool {
    label == b"CERTIFICATE" || label == b"TRUSTED CERTIFICATE"
}

/// The certificates and keys of PEM or DER data, `now` (a Unix time)
/// telling whether they are valid; or the error
pub fn cert_view_append(doc: &mut DocWriter, data: &[u8], now: i64) -> Result<(), Vec<u8>> {
    let blocks = if data.len() > 1 && data[0] == 0x30 && (0x81..=0x84).contains(&data[1]) {
        // DER certificate (a SEQUENCE longer than 127 bytes)
        vec![PemBlock { label: b"CERTIFICATE".to_vec(), der: data.to_vec() }]
    } else {
        pem_blocks(data)
    };
    if blocks.is_empty() {
        return Err(tr("no certificate or key found").into_bytes());
    }

    let n_certs = blocks.iter().filter(|b| is_certificate(&b.label)).count() as u32;
    if n_certs > 1 {
        let format = if n_certs > MAX_DETAILED { tr("%u certificates (the first ones in detail)\n") } else { tr("%u certificates\n") };
        doc.append_styled(pd::STYLE_DIM, &glib::printf_u(&format, &[n_certs]));
    }

    let mut cert_index = 0u32;
    let mut any = false;
    for b in &blocks {
        if is_certificate(&b.label) {
            cert_index += 1;
            let info = x509_parse(&b.der);
            if cert_index > MAX_DETAILED {
                if let Some(i) = &info {
                    let until = format_date(i.not_after);
                    let name = i.subject_cn.as_deref().unwrap_or(&i.subject);
                    let line = glib::printf(&tr("%1$u. %2$s — until %3$s"), &[glib::Arg::U(cert_index), glib::Arg::S(name), glib::Arg::S(&until)]);
                    if cert_index == MAX_DETAILED + 1 {
                        doc.section(tr("Other certificates").as_bytes());
                    }
                    doc.item(&line);
                }
                any |= info.is_some();
                continue;
            }
            let title = if n_certs > 1 { glib::printf_u(&tr("Certificate %1$u of %2$u"), &[cert_index, n_certs]) } else { tr("Certificate").into_bytes() };
            section(doc, &title);
            match &info {
                None => doc.note(tr("Damaged certificate: it cannot be decoded.").as_bytes()),
                Some(i) => {
                    append_certificate(doc, i, now);
                    any = true;
                }
            }
            continue;
        }
        if let Some(key) = key_kind(&b.label) {
            section(doc, key);
            let alg = if b.label == b"PRIVATE KEY" { pkcs8_algorithm(&b.der) } else { None };
            field(doc, &tr("Algorithm"), alg.as_deref());
            doc.note(tr("The key itself is not shown.").as_bytes());
            any = true;
            continue;
        }
        if b.label == b"PUBLIC KEY" {
            doc.section(tr("Public key").as_bytes());
            if let Some(spki) = Der(&b.der).expect(TAG_SEQUENCE) {
                field(doc, &tr("Algorithm"), Some(&describe_key(spki)));
            }
            any = true;
            continue;
        }
        if b.label == b"CERTIFICATE REQUEST" || b.label == b"NEW CERTIFICATE REQUEST" {
            doc.section(tr("Certificate request").as_bytes());
            append_request(doc, &b.der);
            any = true;
            continue;
        }
        section(doc, &b.label);
        any = true;
    }
    if !any {
        return Err(tr("not a valid X.509 certificate").into_bytes());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn der() {
        assert_eq!(oid_string(Der(&[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b])), "1.2.840.113549.1.1.11");
        assert_eq!(oid_string(Der(&[0x55, 0x04, 0x03])), "2.5.4.3");
        assert_eq!(hex_colon(&[0x0a, 0xff]), b"0A:FF");
        assert_eq!(integer_bits(Der(&[0x00, 0x80, 0x00])), 16);
        assert_eq!(integer_bits(Der(&[0x00])), 0);
        let mut d = Der(&[0x30, 0x03, 0x02, 0x01, 0x05, 0xff]);
        let (tag, mut inner) = d.next().unwrap();
        assert_eq!((tag, d.0), (0x30, &[0xff][..]));
        assert_eq!(inner.expect(TAG_INTEGER).unwrap().0, &[5]);
        assert!(Der(&[0x30, 0x85, 0, 0, 0, 0, 1]).next().is_none());
        assert_eq!(strstr_len(b"ab-cd\0-c", 0, 8, b"-c"), Some(2));
        assert_eq!(strstr_len(b"ab\0-c", 0, 5, b"-c"), None);
    }
}
