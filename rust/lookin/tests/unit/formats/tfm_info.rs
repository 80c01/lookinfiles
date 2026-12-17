//! tfm_info: TeX font metric preview.

use crate::support::preview_doc::Doc;
use crate::support::{borrowed, Suite};
use glib::ffi::{g_clear_error, GError};
use lookin::formats::tfm_info::{tfm_info_append, tfm_info_free, tfm_info_parse, TfmInfo};
use std::ffi::c_void;

pub const SUITE: Suite = Suite {
    name: "tfm_info",
    display: false,
    cases: &[
        ("parsing", tfm_parsing),
        ("doc_append", tfm_doc_append),
        ("vf_parsing", vf_parsing),
        ("pfb_parsing", pfb_parsing),
        ("invalid", tfm_invalid),
    ],
    ..Suite::BASE
};

fn append_be16(b: &mut Vec<u8>, val: u16) {
    b.extend_from_slice(&val.to_be_bytes());
}

fn append_be32(b: &mut Vec<u8>, val: u32) {
    b.extend_from_slice(&val.to_be_bytes());
}

fn build_synthetic_tfm() -> Vec<u8> {
    let mut b = Vec::new();

    let lh: u16 = 18;
    let bc: u16 = 65;
    let ec: u16 = 66;
    let nw: u16 = 2;
    let nh: u16 = 1;
    let nd: u16 = 1;
    let ni: u16 = 0;
    let nl: u16 = 0;
    let nk: u16 = 0;
    let ne: u16 = 0;
    let np: u16 = 7;
    let lf: u16 = 6 + lh + (ec - bc + 1) + nw + nh + nd + ni + nl + nk + ne + np;

    // 12 header dimension words
    for v in [lf, lh, bc, ec, nw, nh, nd, ni, nl, nk, ne, np] {
        append_be16(&mut b, v);
    }

    // Header block (lh = 18 words = 72 bytes)
    append_be32(&mut b, 0x12345678); // checksum
    append_be32(&mut b, 10 << 20); // design size = 10.0 pt

    // Word 2 (byte 32): coding scheme
    let mut scheme_buf = [0u8; 40];
    scheme_buf[0] = 8;
    scheme_buf[1..9].copy_from_slice(b"TeX text");
    b.extend_from_slice(&scheme_buf); // 10 words

    // Word 12 (byte 72): font family
    let mut family_buf = [0u8; 20];
    family_buf[0] = 3;
    family_buf[1..4].copy_from_slice(b"CMR");
    b.extend_from_slice(&family_buf); // 5 words

    append_be32(&mut b, 0); // word 17 (7-bit safe flag)

    // Char info table: 2 words
    append_be32(&mut b, 0);
    append_be32(&mut b, 0);

    // Width table: 2 words
    append_be32(&mut b, 0);
    append_be32(&mut b, 1 << 19); // 0.5

    // Height table: 1 word
    append_be32(&mut b, 1 << 19);

    // Depth table: 1 word
    append_be32(&mut b, 0);

    // Font parameters: 7 words
    append_be32(&mut b, 0); // slant = 0
    append_be32(&mut b, 1 << 19); // space = 0.5
    append_be32(&mut b, 1 << 18); // stretch = 0.25
    append_be32(&mut b, 1 << 17); // shrink = 0.125
    append_be32(&mut b, 450000); // x_height
    append_be32(&mut b, 1 << 20); // quad = 1.0
    append_be32(&mut b, 1 << 18); // extra_space = 0.25

    b
}

fn parse(data: Option<&[u8]>, error: &mut *mut GError) -> *mut TfmInfo {
    let (p, n) = data.map_or((std::ptr::null(), 0), |d| (d.as_ptr(), d.len()));
    // SAFETY: NULL or len bytes; error a GError* to fill
    unsafe { tfm_info_parse(p, n, error as *mut *mut GError as *mut *mut c_void) }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.001
}

fn tfm_parsing() {
    let b = build_synthetic_tfm();
    let mut error: *mut GError = std::ptr::null_mut();
    let info = parse(Some(&b), &mut error);
    assert!(error.is_null());
    assert!(!info.is_null());
    // SAFETY: the info parsed, freed at the end
    unsafe {
        let i = &*info;
        assert_eq!(borrowed(i.format), Some("TeX Font Metric (.tfm)"));
        assert_eq!(borrowed(i.coding_scheme), Some("TeX text"));
        assert_eq!(borrowed(i.font_family), Some("CMR"));
        assert_eq!(i.checksum, 0x12345678);
        assert!(close(i.design_size, 10.0));
        assert_eq!(i.bc, 65);
        assert_eq!(i.ec, 66);
        assert_eq!(i.n_chars, 2);

        assert!(i.has_params != 0);
        assert!(close(i.space, 0.5));
        assert!(close(i.quad, 1.0));

        tfm_info_free(info);
    }
}

fn tfm_doc_append() {
    let b = build_synthetic_tfm();
    let doc = Doc::new();
    let mut error: *mut GError = std::ptr::null_mut();
    // SAFETY: a live document; b.len() bytes; error a GError* to fill
    let ok = unsafe { tfm_info_append(doc.ptr(), b.as_ptr(), b.len(), &mut error as *mut *mut GError as *mut *mut c_void) };
    assert!(error.is_null());
    assert!(ok != 0);

    let text = doc.text();
    assert!(text.contains("TeX Font Metric"));
    assert!(text.contains("CMR"));
    assert!(text.contains("TeX text"));
    assert!(text.contains("10.00 pt"));
    assert!(text.contains("12345678"));
    assert!(text.contains("2 glyphs"));
    assert!(text.contains("Normal space"));
    assert!(text.contains("Quad width"));
}

fn vf_parsing() {
    let mut b = vec![0xF7, 202, 7];
    b.extend_from_slice(b"test_vf");
    append_be32(&mut b, 0xAABBCCDD);
    append_be32(&mut b, 12 << 20); // 12.0 pt

    let mut error: *mut GError = std::ptr::null_mut();
    let info = parse(Some(&b), &mut error);
    assert!(error.is_null());
    assert!(!info.is_null());
    // SAFETY: the info parsed, freed at the end
    unsafe {
        let i = &*info;
        assert_eq!(borrowed(i.format), Some("TeX Virtual Font (.vf)"));
        assert_eq!(borrowed(i.comment), Some("test_vf"));
        assert_eq!(i.checksum, 0xAABBCCDD);
        assert!(close(i.design_size, 12.0));
        tfm_info_free(info);
    }
}

fn pfb_parsing() {
    let ps_text = "%!FontType1-1.0\n\
                   /FontName /MyPostScriptFont def\n\
                   /FamilyName (MyFontFamily) def\n\
                   /FullName (My Font Full Name) def\n";
    let tlen = ps_text.len() as u32;

    let mut b = vec![0x80, 0x01];
    b.extend_from_slice(&tlen.to_le_bytes());
    b.extend_from_slice(ps_text.as_bytes());

    let mut error: *mut GError = std::ptr::null_mut();
    let info = parse(Some(&b), &mut error);
    assert!(error.is_null());
    assert!(!info.is_null());
    // SAFETY: the info parsed, freed at the end
    unsafe {
        let i = &*info;
        assert_eq!(borrowed(i.format), Some("PostScript Type 1 (.pfb)"));
        assert_eq!(borrowed(i.font_family), Some("MyFontFamily"));
        assert_eq!(borrowed(i.full_name), Some("My Font Full Name"));
        tfm_info_free(info);
    }
}

fn tfm_invalid() {
    let mut error: *mut GError = std::ptr::null_mut();
    assert!(parse(None, &mut error).is_null());
    // SAFETY: NULL or the error set
    unsafe { g_clear_error(&mut error) };

    let tiny = [0, 1, 2];
    assert!(parse(Some(&tiny), &mut error).is_null());
    // SAFETY: NULL or the error set
    unsafe { g_clear_error(&mut error) };
}
