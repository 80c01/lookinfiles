//! cert_view: X.509 decoding, PEM blocks, display.

use crate::support::preview_doc::Doc;
use crate::support::Suite;
use lookin::core::parse_error::ParseError;
use lookin::formats::cert_view::{cert_view_append, x509_parse};

pub const SUITE: Suite = Suite {
    name: "cert_view",
    display: false,
    cases: &[
        ("parse_der", parse_der),
        ("pem_and_der_display", pem_and_der_display),
        ("chain_and_keys", chain_and_keys),
        ("not_a_certificate", not_a_certificate),
        ("times_and_base64", times_and_base64),
    ],
    ..Suite::BASE
};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(std::path::Path::new("tests/fixtures/preview").join(name)).unwrap()
}

fn append(doc: &mut Doc, data: &[u8], now: i64) -> Result<(), ParseError> {
    cert_view_append(&mut doc.writer(), data, now)
}

fn s(b: &[u8]) -> &str {
    std::str::from_utf8(b).unwrap()
}

fn parse_der() {
    let der = fixture("server.der");
    let info = x509_parse(&der).expect("a certificate");
    assert_eq!(s(&info.subject), "CN=lookin.example, O=Lookin Test, C=FR");
    assert_eq!(info.subject_cn.as_deref(), Some(&b"lookin.example"[..]));
    assert_eq!(info.issuer, info.subject);
    assert_eq!(s(&info.key), "EC P-256");
    assert_eq!(s(&info.signature), "ECDSA with SHA-256");
    assert_eq!(info.version, 3);
    assert_eq!(info.is_ca, 0);
    assert_eq!(info.alt_names.len(), 3);
    assert_eq!(s(&info.alt_names[0]), "DNS:lookin.example");
    assert_eq!(s(&info.alt_names[2]), "IP:192.0.2.10");
    assert_eq!(info.ext_key_usage.as_deref(), Some(&b"TLS Web Server Authentication"[..]));
    assert_eq!(info.not_after.unwrap() - info.not_before.unwrap(), 3650 * 86400);
    assert_eq!(info.sha256.len(), 32 * 3 - 1);
    assert_eq!(info.sha1.len(), 20 * 3 - 1);
    // Truncated: not a certificate
    assert!(x509_parse(&der[..der.len() / 2]).is_none());
}

fn pem_and_der_display() {
    let pem = fixture("server.crt");
    let der = fixture("server.der");
    let info = x509_parse(&der).expect("a certificate");

    let mut a = Doc::new();
    assert!(append(&mut a, &pem, info.not_before.unwrap() + 86400).is_ok());
    let mut b = Doc::new();
    assert!(append(&mut b, &der, info.not_before.unwrap() + 86400).is_ok());
    assert_eq!(a.text(), b.text());
    assert!(a.text().contains("Subject        CN=lookin.example"));
    assert!(a.text().contains("(self-signed)"));
    assert!(a.text().contains("valid, expires in 3649 days"));
    assert!(a.text().contains("Alt names      DNS:lookin.example\n               DNS:www.lookin.example"));

    let mut expired = Doc::new();
    let _ = append(&mut expired, &pem, info.not_after.unwrap() + 3 * 86400);
    assert!(expired.text().contains("expired 3 days ago"));
    let mut soon = Doc::new();
    let _ = append(&mut soon, &pem, info.not_after.unwrap() - 10 * 86400 - 60);
    assert!(soon.text().contains("valid, expires in 10 days"));
}

fn chain_and_keys() {
    let pem = fixture("server.crt");
    let mut text = pem.clone();
    text.extend_from_slice(&pem);
    // A private key is named, never shown (dummy body)
    text.extend_from_slice(b"-----BEGIN EC PRIVATE KEY-----\nAAAA\n-----END EC PRIVATE KEY-----\n");
    let mut doc = Doc::new();
    assert!(append(&mut doc, &text, 0).is_ok());
    assert!(doc.text().starts_with("2 certificates\n"));
    assert!(doc.text().contains("Certificate 2 of 2"));
    assert!(doc.text().contains("EC private key"));
    assert!(doc.text().contains("The key itself is not shown."));
    assert!(!doc.text().contains("AAAA"));
}

fn not_a_certificate() {
    let mut doc = Doc::new();
    assert_eq!(append(&mut doc, b"hello\n", 0), Err("no certificate or key found".to_string().into()));
    let mut damaged = Doc::new();
    let pem = b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    assert_eq!(append(&mut damaged, pem, 0), Err("not a valid X.509 certificate".to_string().into()));
    assert!(damaged.text().contains("Damaged certificate"));
}

/// The PEM of the fixture, its base64 body cut differently, and a time
/// without seconds decode the same
fn times_and_base64() {
    let pem = String::from_utf8(fixture("server.crt")).unwrap();
    let joined: String =
        pem.lines().map(|l| if l.starts_with("-----") { format!("\n{l}\n") } else { format!("{l} \t") }).collect();
    let mut a = Doc::new();
    let mut b = Doc::new();
    assert!(append(&mut a, pem.as_bytes(), 0).is_ok());
    assert!(append(&mut b, joined.as_bytes(), 0).is_ok());
    assert_eq!(a.text(), b.text());
    assert_eq!(lookin::glib::scan_ints(b"230102 0405Z", &[2, 2, 2, 2, 2, 2]), vec![23, 1, 2, 4, 5]);
    assert_eq!(lookin::glib::scan_ints(b"+1-2x", &[2, 2, 2]), vec![1, -2]);
    assert_eq!(lookin::glib::scan_ints(b"", &[2]), Vec::<i32>::new());
}
