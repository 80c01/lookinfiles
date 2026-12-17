//! TeX font metric (.tfm), virtual font (.vf) and PostScript Type 1 (.pfb)
//! parser and preview (src/formats/tfm_info.h)

use crate::preview::preview_doc::{self as pd, PreviewDoc};
use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, strdup, Gboolean};
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

const IO_ERROR_INVALID_DATA: c_int = 35;

/// TfmInfo
#[repr(C)]
pub struct TfmInfo {
    pub format: *const c_char,
    pub font_family: *mut c_char,
    pub coding_scheme: *mut c_char,
    pub full_name: *mut c_char,
    pub comment: *mut c_char,
    pub checksum: u32,
    pub design_size: c_double,
    pub bc: c_uint,
    pub ec: c_uint,
    pub n_chars: c_uint,
    pub nw: c_uint,
    pub nh: c_uint,
    pub nd: c_uint,
    pub ni: c_uint,
    pub nl: c_uint,
    pub nk: c_uint,
    pub ne: c_uint,
    pub np: c_uint,
    pub has_params: Gboolean,
    pub slant: c_double,
    pub space: c_double,
    pub space_stretch: c_double,
    pub space_shrink: c_double,
    pub x_height: c_double,
    pub quad: c_double,
    pub extra_space: c_double,
}

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
}

fn be16(p: &[u8]) -> u16 {
    u16::from_be_bytes([p[0], p[1]])
}

fn be32(p: &[u8]) -> u32 {
    u32::from_be_bytes([p[0], p[1], p[2], p[3]])
}

fn fix_to_double(fix: u32) -> f64 {
    fix as i32 as f64 / 1048576.0 // 2^20
}

/// A new TfmInfo with only its format set
unsafe fn new_info(format: &'static CStr) -> *mut TfmInfo {
    let info = glib::g_malloc0(std::mem::size_of::<TfmInfo>()) as *mut TfmInfo;
    (*info).format = format.as_ptr();
    info
}

unsafe fn fail(error: *mut *mut c_void, message: &CStr) -> *mut TfmInfo {
    g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, message.as_ptr());
    null_mut()
}

/// g_strndup() then g_utf8_make_valid() of all its b.len() bytes, as the C
/// did: the text up to a NUL, then a U+FFFD for each NUL byte of padding
/// (a BCPL length longer than its string, in a damaged file)
fn text_of(b: &[u8]) -> *mut c_char {
    let text = glib::until_nul(b);
    let mut out = glib::make_valid(text);
    out.extend("\u{FFFD}".repeat(b.len() - text.len()).as_bytes());
    strdup(&out)
}

/// # Safety
/// `info` is NULL or from tfm_info_parse().
#[no_mangle]
pub unsafe extern "C" fn tfm_info_free(info: *mut TfmInfo) {
    let Some(i) = info.as_ref() else { return };
    for p in [i.font_family, i.coding_scheme, i.full_name, i.comment] {
        glib::g_free(p.cast());
    }
    glib::g_free(info.cast());
}

unsafe fn parse_tfm(data: &[u8], error: *mut *mut c_void) -> *mut TfmInfo {
    let len = data.len();
    if len < 24 {
        return fail(error, &tr("file too short for TFM"));
    }
    let w = |i: usize| be16(&data[i * 2..]) as u32;
    let (lf, lh, bc, ec) = (w(0), w(1), w(2), w(3));
    let (nw, nh, nd, ni, nl, nk, ne, np) = (w(4), w(5), w(6), w(7), w(8), w(9), w(10), w(11));
    if lf < 6 + lh || ec + 1 < bc {
        return fail(error, &tr("invalid TFM header dimensions"));
    }
    let info = new_info(c"TeX Font Metric (.tfm)");
    let i = &mut *info;
    i.bc = bc;
    i.ec = ec;
    i.n_chars = if ec >= bc { ec - bc + 1 } else { 0 };
    (i.nw, i.nh, i.nd, i.ni, i.nl, i.nk, i.ne, i.np) = (nw, nh, nd, ni, nl, nk, ne, np);

    // Header block at byte 24
    if lh >= 2 && len >= 32 {
        i.checksum = be32(&data[24..]);
        i.design_size = fix_to_double(be32(&data[28..]));
    }
    // Coding scheme (BCPL string at word 2 = byte 32)
    if lh >= 12 && len >= 72 {
        let n = (data[32] as usize).min(39);
        i.coding_scheme = text_of(&data[33..33 + n]);
    }
    // Font family (BCPL string at word 12 = byte 72)
    if lh >= 17 && len >= 92 {
        let n = (data[72] as usize).min(19);
        i.font_family = text_of(&data[73..73 + n]);
    }
    // Font parameters table
    let param_word = (6 + lh + i.n_chars + nw + nh + nd + ni + nl + nk + ne) as usize;
    if np > 0 && (param_word + np as usize) * 4 <= len {
        i.has_params = 1;
        let p = |k: usize| fix_to_double(be32(&data[param_word * 4 + k * 4..]));
        let fields = [&mut i.slant, &mut i.space, &mut i.space_stretch, &mut i.space_shrink, &mut i.x_height, &mut i.quad, &mut i.extra_space];
        for (k, f) in fields.into_iter().enumerate() {
            if (np as usize) > k {
                *f = p(k);
            }
        }
    }
    info
}

unsafe fn parse_vf(data: &[u8], error: *mut *mut c_void) -> *mut TfmInfo {
    let len = data.len();
    if len < 11 || data[0] != 0xF7 || data[1] != 202 {
        return fail(error, &tr("not a TeX virtual font"));
    }
    let k = data[2] as usize;
    if 3 + k + 8 > len {
        return fail(error, &tr("truncated VF header"));
    }
    let info = new_info(c"TeX Virtual Font (.vf)");
    if k > 0 {
        (*info).comment = text_of(&data[3..3 + k]);
    }
    (*info).checksum = be32(&data[3 + k..]);
    (*info).design_size = fix_to_double(be32(&data[7 + k..]));
    info
}

/// The value after key in a PostScript header: a (string) on its line, or
/// a /name or word
fn extract_ps_key(text: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    let at = text.windows(key.len()).position(|w| w == key)?;
    let mut p = &text[at + key.len()..];
    while let [b' ' | b'\t', rest @ ..] = p {
        p = rest;
    }
    if let [b'(', rest @ ..] = p {
        let end = rest.iter().position(|&c| c == b')')?;
        let nl = rest.iter().position(|&c| c == b'\n');
        return (nl.map_or(true, |nl| end < nl)).then(|| rest[..end].to_vec());
    }
    if let [b'/', rest @ ..] = p {
        p = rest;
    }
    let end = p.iter().position(|&c| matches!(c, b' ' | b'\t' | b'\r' | b'\n')).unwrap_or(p.len());
    (end > 0).then(|| p[..end].to_vec())
}

unsafe fn parse_pfb(data: &[u8], error: *mut *mut c_void) -> *mut TfmInfo {
    let len = data.len();
    if len < 16 || data[0] != 0x80 || data[1] != 0x01 {
        return fail(error, &tr("not a PostScript Type 1 binary font"));
    }
    let mut seg_len = u32::from_le_bytes([data[2], data[3], data[4], data[5]]) as usize;
    // At most the bytes there are (the C computed 6 + seg_len in 32 bits:
    // a length near 4 GiB wrapped around and read past the data)
    if 6 + seg_len > len {
        seg_len = len - 6;
    }
    let ascii = glib::until_nul(&data[6..6 + seg_len]);
    let info = new_info(c"PostScript Type 1 (.pfb)");
    let dup = |v: Option<Vec<u8>>| v.map_or(null_mut(), |v| strdup(&v));
    (*info).font_family = dup(extract_ps_key(ascii, b"/FamilyName").or_else(|| extract_ps_key(ascii, b"/FontName")));
    (*info).full_name = dup(extract_ps_key(ascii, b"/FullName"));
    (*info).coding_scheme = dup(extract_ps_key(ascii, b"/Encoding"));
    info
}

/// # Safety
/// `data` holds len bytes (or is NULL); `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn tfm_info_parse(data: *const u8, len: usize, error: *mut *mut c_void) -> *mut TfmInfo {
    if data.is_null() || len < 6 {
        return fail(error, &tr("data too short"));
    }
    let data = std::slice::from_raw_parts(data, len);
    match (data[0], data[1]) {
        (0x80, 0x01) => parse_pfb(data, error),
        (0xF7, 202) => parse_vf(data, error),
        _ => parse_tfm(data, error),
    }
}

/// g_strdup_printf() of one double (the locale's decimal separator, as C)
unsafe fn printf_d(format: &CStr, args: &[f64]) -> CStrBuf {
    let p = match args {
        [a] => glib::g_strdup_printf(format.as_ptr(), *a),
        [a, b, c] => glib::g_strdup_printf(format.as_ptr(), *a, *b, *c),
        _ => glib::g_strdup_printf(format.as_ptr()),
    };
    CStrBuf(p)
}

/// A string of g_malloc, freed when dropped
struct CStrBuf(*mut c_char);

impl Drop for CStrBuf {
    fn drop(&mut self) {
        // SAFETY: from g_strdup_printf()
        unsafe { glib::g_free(self.0.cast()) }
    }
}

unsafe fn field(doc: *mut PreviewDoc, label: &CStr, value: *const c_char) {
    pd::preview_doc_field(doc, label.as_ptr(), value);
}

/// # Safety
/// `doc` is a PreviewDoc; `data` holds len bytes; `error` NULL or a GError
/// location.
#[no_mangle]
pub unsafe extern "C" fn tfm_info_append(doc: *mut PreviewDoc, data: *const u8, len: usize, error: *mut *mut c_void) -> Gboolean {
    let info = tfm_info_parse(data, len, error);
    let Some(i) = info.as_ref() else { return 0 };
    pd::set_layout(doc, true, false);

    field(doc, &tr("Format"), i.format);
    if !i.font_family.is_null() {
        field(doc, &tr("Family"), i.font_family);
    }
    if !i.full_name.is_null() {
        field(doc, &tr("Full name"), i.full_name);
    }
    if cstr(i.comment).is_some_and(|c| !c.is_empty()) {
        field(doc, &tr("Comment"), i.comment);
    }
    if !i.coding_scheme.is_null() {
        field(doc, &tr("Coding scheme"), i.coding_scheme);
    }
    if i.design_size > 0.0 {
        field(doc, &tr("Design size"), printf_d(c"%.2f pt", &[i.design_size]).0);
    }
    if i.checksum != 0 {
        field(doc, &tr("Checksum"), cstring(format!("0x{:08X}", i.checksum).as_bytes()).as_ptr());
    }
    if i.n_chars > 0 {
        let s = glib::printf_u(&tr("%1$u glyphs (code %2$u .. %3$u)"), &[i.n_chars, i.bc, i.ec]);
        field(doc, &tr("Characters"), cstring(&s).as_ptr());
    }
    if i.has_params != 0 {
        pd::append(doc, b"\n");
        pd::preview_doc_section(doc, tr("Font Metric Parameters").as_ptr());
        field(doc, &tr("Normal space"), printf_d(&tr("%1$.4f (stretch %2$.4f, shrink %3$.4f)"), &[i.space, i.space_stretch, i.space_shrink]).0);
        field(doc, &tr("x-height (ex)"), printf_d(c"%.4f", &[i.x_height]).0);
        field(doc, &tr("Quad width (em)"), printf_d(c"%.4f", &[i.quad]).0);
        if i.slant != 0.0 {
            field(doc, &tr("Slant ratio"), printf_d(c"%.4f", &[i.slant]).0);
        }
    }
    if i.nw > 0 || i.nh > 0 || i.nd > 0 {
        pd::append(doc, b"\n");
        pd::preview_doc_section(doc, tr("Metric Tables").as_ptr());
        let table = pd::preview_table_new(3);
        let header = [tr("Table"), tr("Words"), tr("Description")];
        let hp: Vec<*const c_char> = header.iter().map(|h| h.as_ptr()).collect();
        pd::preview_table_set_header(table, hp.as_ptr());
        pd::preview_table_set_right_aligned(table, 1);
        pd::preview_table_set_max_cell_width(table, 50);
        let tables = [
            (c"Width (nw)", i.nw, tr("Character widths")),
            (c"Height (nh)", i.nh, tr("Character heights")),
            (c"Depth (nd)", i.nd, tr("Character depths")),
            (c"Italic (ni)", i.ni, tr("Italic corrections")),
            (c"Lig/Kern (nl)", i.nl, tr("Ligature and kerning steps")),
            (c"Kern (nk)", i.nk, tr("Kerning distances")),
            (c"Extensible (ne)", i.ne, tr("Extensible character recipes")),
            (c"Param (np)", i.np, tr("Font parameter words")),
        ];
        for (name, words, desc) in &tables {
            if *words > 0 {
                let w = cstring(words.to_string().as_bytes());
                let row = [name.as_ptr(), w.as_ptr(), desc.as_ptr()];
                pd::preview_table_add_row(table, row.as_ptr(), 3);
            }
        }
        pd::preview_doc_add_table(doc, table);
        pd::preview_table_free(table);
    }
    tfm_info_free(info);
    1
}
