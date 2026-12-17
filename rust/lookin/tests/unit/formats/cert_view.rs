//! cert_view: X.509 decoding, PEM blocks, display.

use crate::support::garray::{ptr_len, ptr_str};
use crate::support::preview_doc::Doc;
use crate::support::{borrowed, Suite};
use glib::ffi::{g_error_free, GError, GPtrArray};
use lookin::formats::cert_view::{cert_view_append, x509_info_free, x509_parse, X509Info};
use std::ffi::{c_char, c_int, c_uint, c_void};

pub const SUITE: Suite = Suite {
    name: "cert_view",
    display: false,
    cases: &[
        ("parse_der", parse_der),
        ("pem_and_der_display", pem_and_der_display),
        ("chain_and_keys", chain_and_keys),
        ("not_a_certificate", not_a_certificate),
    ],
    ..Suite::BASE
};

/// X509Info of src/formats/cert_view.h (its Rust fields are private)
#[repr(C)]
struct Info {
    subject: *mut c_char,
    subject_cn: *mut c_char,
    issuer: *mut c_char,
    serial: *mut c_char,
    not_before: i64,
    not_after: i64,
    key: *mut c_char,
    signature: *mut c_char,
    alt_names: *mut GPtrArray,
    is_ca: c_int,
    key_usage: *mut c_char,
    ext_key_usage: *mut c_char,
    sha256: *mut c_char,
    sha1: *mut c_char,
    version: c_uint,
}

/// A parsed certificate, freed with it
struct Parsed(*mut X509Info);

impl Drop for Parsed {
    fn drop(&mut self) {
        // SAFETY: the info of x509_parse(), freed once
        unsafe { x509_info_free(self.0) };
    }
}

impl Parsed {
    fn get(&self) -> &Info {
        // SAFETY: a live X509Info, laid out as Info
        unsafe { &*(self.0 as *const Info) }
    }
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(std::path::Path::new("tests/fixtures/preview").join(name)).unwrap()
}

fn parse(der: &[u8], error: Option<&mut *mut GError>) -> Option<Parsed> {
    let e = error.map_or(std::ptr::null_mut(), |e| e as *mut *mut GError as *mut *mut c_void);
    // SAFETY: der holds len bytes; e NULL or a GError* to fill
    let p = unsafe { x509_parse(der.as_ptr(), der.len(), e) };
    (!p.is_null()).then(|| Parsed(p))
}

fn append(doc: &Doc, data: &[u8], now: i64, error: Option<&mut *mut GError>) -> bool {
    let e = error.map_or(std::ptr::null_mut(), |e| e as *mut *mut GError as *mut *mut c_void);
    // SAFETY: a live document, data holds len bytes; e NULL or a GError* to fill
    unsafe { cert_view_append(doc.ptr(), data.as_ptr(), data.len(), now, e) != 0 }
}

fn s<'a>(p: *mut c_char) -> Option<&'a str> {
    // SAFETY: a string of a live info
    unsafe { borrowed(p) }
}

fn parse_der() {
    let der = fixture("server.der");
    let mut error: *mut GError = std::ptr::null_mut();
    let parsed = parse(&der, Some(&mut error));
    assert!(error.is_null());
    let parsed = parsed.expect("a certificate");
    let info = parsed.get();
    assert_eq!(s(info.subject), Some("CN=lookin.example, O=Lookin Test, C=FR"));
    assert_eq!(s(info.subject_cn), Some("lookin.example"));
    assert_eq!(s(info.issuer), s(info.subject));
    assert_eq!(s(info.key), Some("EC P-256"));
    assert_eq!(s(info.signature), Some("ECDSA with SHA-256"));
    assert_eq!(info.version, 3);
    assert_eq!(info.is_ca, 0);
    // SAFETY: the info's array of strings
    unsafe {
        assert_eq!(ptr_len(info.alt_names), 3);
        assert_eq!(ptr_str(info.alt_names, 0), "DNS:lookin.example");
        assert_eq!(ptr_str(info.alt_names, 2), "IP:192.0.2.10");
    }
    assert_eq!(s(info.ext_key_usage), Some("TLS Web Server Authentication"));
    assert_eq!(info.not_after - info.not_before, 3650 * 86400);
    assert_eq!(s(info.sha256).unwrap().len(), 32 * 3 - 1);
    // Truncated: not a certificate
    assert!(parse(&der[..der.len() / 2], None).is_none());
}

fn pem_and_der_display() {
    let pem = fixture("server.crt");
    let der = fixture("server.der");
    let parsed = parse(&der, None).expect("a certificate");
    let info = parsed.get();

    let a = Doc::new();
    assert!(append(&a, &pem, info.not_before + 86400, None));
    let b = Doc::new();
    assert!(append(&b, &der, info.not_before + 86400, None));
    assert_eq!(a.text(), b.text());
    assert!(a.text().contains("Subject        CN=lookin.example"));
    assert!(a.text().contains("(self-signed)"));
    assert!(a.text().contains("valid, expires in 3649 days"));
    assert!(a.text().contains("Alt names      DNS:lookin.example\n               DNS:www.lookin.example"));

    let expired = Doc::new();
    append(&expired, &pem, info.not_after + 3 * 86400, None);
    assert!(expired.text().contains("expired 3 days ago"));
    let soon = Doc::new();
    append(&soon, &pem, info.not_after - 10 * 86400 - 60, None);
    assert!(soon.text().contains("valid, expires in 10 days"));
}

fn chain_and_keys() {
    let pem = fixture("server.crt");
    let mut text = pem.clone();
    text.extend_from_slice(&pem);
    // A private key is named, never shown (dummy body)
    text.extend_from_slice(b"-----BEGIN EC PRIVATE KEY-----\nAAAA\n-----END EC PRIVATE KEY-----\n");
    let doc = Doc::new();
    assert!(append(&doc, &text, 0, None));
    assert!(doc.text().starts_with("2 certificates\n"));
    assert!(doc.text().contains("Certificate 2 of 2"));
    assert!(doc.text().contains("EC private key"));
    assert!(doc.text().contains("The key itself is not shown."));
    assert!(!doc.text().contains("AAAA"));
}

fn not_a_certificate() {
    let doc = Doc::new();
    let mut error: *mut GError = std::ptr::null_mut();
    assert!(!append(&doc, b"hello\n", 0, Some(&mut error)));
    assert!(!error.is_null());
    // SAFETY: the error set
    unsafe { g_error_free(error) };
}
