//! TeX font metric (.tfm), virtual font (.vf) and PostScript Type 1 (.pfb)
//! parser and preview (formats/tfm_info.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::gettext::tr;
use crate::glib;
use crate::preview::preview_doc::{DocTable, DocWriter};

/// What a font metric, virtual font or Type 1 font file declares
#[derive(Debug)]
pub struct TfmInfo {
    pub format: &'static str,
    pub font_family: Option<Vec<u8>>,
    pub coding_scheme: Option<Vec<u8>>,
    pub full_name: Option<Vec<u8>>,
    pub comment: Option<Vec<u8>>,
    pub checksum: u32,
    pub design_size: f64,
    pub bc: u32,
    pub ec: u32,
    pub n_chars: u32,
    pub nw: u32,
    pub nh: u32,
    pub nd: u32,
    pub ni: u32,
    pub nl: u32,
    pub nk: u32,
    pub ne: u32,
    pub np: u32,
    pub has_params: bool,
    pub slant: f64,
    pub space: f64,
    pub space_stretch: f64,
    pub space_shrink: f64,
    pub x_height: f64,
    pub quad: f64,
    pub extra_space: f64,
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
fn new_info(format: &'static str) -> TfmInfo {
    TfmInfo {
        format,
        font_family: None,
        coding_scheme: None,
        full_name: None,
        comment: None,
        checksum: 0,
        design_size: 0.0,
        bc: 0,
        ec: 0,
        n_chars: 0,
        nw: 0,
        nh: 0,
        nd: 0,
        ni: 0,
        nl: 0,
        nk: 0,
        ne: 0,
        np: 0,
        has_params: false,
        slant: 0.0,
        space: 0.0,
        space_stretch: 0.0,
        space_shrink: 0.0,
        x_height: 0.0,
        quad: 0.0,
        extra_space: 0.0,
    }
}

fn fail(message: String) -> Result<TfmInfo, ParseError> {
    Err(message.into())
}

/// g_strndup() then g_utf8_make_valid() of all its b.len() bytes, as the C
/// did: the text up to a NUL, then a U+FFFD for each NUL byte of padding
/// (a BCPL length longer than its string, in a damaged file)
fn text_of(b: &[u8]) -> Option<Vec<u8>> {
    let text = glib::until_nul(b);
    let mut out = glib::make_valid(text);
    out.extend("\u{FFFD}".repeat(b.len() - text.len()).as_bytes());
    Some(out)
}

fn parse_tfm(data: &[u8]) -> Result<TfmInfo, ParseError> {
    let len = data.len();
    if len < 24 {
        return fail(tr("file too short for TFM"));
    }
    let w = |i: usize| be16(&data[i * 2..]) as u32;
    let (lf, lh, bc, ec) = (w(0), w(1), w(2), w(3));
    let (nw, nh, nd, ni, nl, nk, ne, np) = (w(4), w(5), w(6), w(7), w(8), w(9), w(10), w(11));
    if lf < 6 + lh || ec + 1 < bc {
        return fail(tr("invalid TFM header dimensions"));
    }
    let mut info = new_info("TeX Font Metric (.tfm)");
    let i = &mut info;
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
        i.has_params = true;
        let p = |k: usize| fix_to_double(be32(&data[param_word * 4 + k * 4..]));
        let fields = [
            &mut i.slant,
            &mut i.space,
            &mut i.space_stretch,
            &mut i.space_shrink,
            &mut i.x_height,
            &mut i.quad,
            &mut i.extra_space,
        ];
        for (k, f) in fields.into_iter().enumerate() {
            if (np as usize) > k {
                *f = p(k);
            }
        }
    }
    Ok(info)
}

fn parse_vf(data: &[u8]) -> Result<TfmInfo, ParseError> {
    let len = data.len();
    if len < 11 || data[0] != 0xF7 || data[1] != 202 {
        return fail(tr("not a TeX virtual font"));
    }
    let k = data[2] as usize;
    if 3 + k + 8 > len {
        return fail(tr("truncated VF header"));
    }
    let mut info = new_info("TeX Virtual Font (.vf)");
    if k > 0 {
        info.comment = text_of(&data[3..3 + k]);
    }
    info.checksum = be32(&data[3 + k..]);
    info.design_size = fix_to_double(be32(&data[7 + k..]));
    Ok(info)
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
        return nl.is_none_or(|nl| end < nl).then(|| rest[..end].to_vec());
    }
    if let [b'/', rest @ ..] = p {
        p = rest;
    }
    let end = p.iter().position(|&c| matches!(c, b' ' | b'\t' | b'\r' | b'\n')).unwrap_or(p.len());
    (end > 0).then(|| p[..end].to_vec())
}

fn parse_pfb(data: &[u8]) -> Result<TfmInfo, ParseError> {
    let len = data.len();
    if len < 16 || data[0] != 0x80 || data[1] != 0x01 {
        return fail(tr("not a PostScript Type 1 binary font"));
    }
    let mut seg_len = u32::from_le_bytes([data[2], data[3], data[4], data[5]]) as usize;
    // At most the bytes there are (the C computed 6 + seg_len in 32 bits:
    // a length near 4 GiB wrapped around and read past the data)
    if 6 + seg_len > len {
        seg_len = len - 6;
    }
    let ascii = glib::until_nul(&data[6..6 + seg_len]);
    let mut info = new_info("PostScript Type 1 (.pfb)");
    info.font_family = extract_ps_key(ascii, b"/FamilyName").or_else(|| extract_ps_key(ascii, b"/FontName"));
    info.full_name = extract_ps_key(ascii, b"/FullName");
    info.coding_scheme = extract_ps_key(ascii, b"/Encoding");
    Ok(info)
}

/// The font's metrics, or why they cannot be read
pub fn tfm_info_parse(data: &[u8]) -> Result<TfmInfo, ParseError> {
    if data.len() < 6 {
        return fail(tr("data too short"));
    }
    match (data[0], data[1]) {
        (0x80, 0x01) => parse_pfb(data),
        (0xF7, 202) => parse_vf(data),
        _ => parse_tfm(data),
    }
}

/// The preview of a font metric file, or why it cannot be read
pub fn tfm_info_append(doc: &mut DocWriter, data: &[u8]) -> Result<(), ParseError> {
    let i = tfm_info_parse(data)?;
    doc.set_layout(true, false);

    doc.field(tr("Format").as_bytes(), i.format.as_bytes());
    if let Some(v) = &i.font_family {
        doc.field(tr("Family").as_bytes(), v);
    }
    if let Some(v) = &i.full_name {
        doc.field(tr("Full name").as_bytes(), v);
    }
    if let Some(v) = i.comment.as_ref().filter(|c| !c.is_empty()) {
        doc.field(tr("Comment").as_bytes(), v);
    }
    if let Some(v) = &i.coding_scheme {
        doc.field(tr("Coding scheme").as_bytes(), v);
    }
    if i.design_size > 0.0 {
        doc.field(tr("Design size").as_bytes(), &glib::printf_f("%.2f pt", &[i.design_size]));
    }
    if i.checksum != 0 {
        doc.field(tr("Checksum").as_bytes(), format!("0x{:08X}", i.checksum).as_bytes());
    }
    if i.n_chars > 0 {
        let s = glib::printf_u(&tr("%1$u glyphs (code %2$u .. %3$u)"), &[i.n_chars, i.bc, i.ec]);
        doc.field(tr("Characters").as_bytes(), &s);
    }
    if i.has_params {
        doc.append(b"\n");
        doc.section(tr("Font Metric Parameters").as_bytes());
        doc.field(
            tr("Normal space").as_bytes(),
            &glib::printf_f(&tr("%1$.4f (stretch %2$.4f, shrink %3$.4f)"), &[i.space, i.space_stretch, i.space_shrink]),
        );
        doc.field(tr("x-height (ex)").as_bytes(), &glib::printf_f("%.4f", &[i.x_height]));
        doc.field(tr("Quad width (em)").as_bytes(), &glib::printf_f("%.4f", &[i.quad]));
        if i.slant != 0.0 {
            doc.field(tr("Slant ratio").as_bytes(), &glib::printf_f("%.4f", &[i.slant]));
        }
    }
    if i.nw > 0 || i.nh > 0 || i.nd > 0 {
        doc.append(b"\n");
        doc.section(tr("Metric Tables").as_bytes());
        let mut table = DocTable::new(3);
        table.set_header(&[tr("Table").as_bytes(), tr("Words").as_bytes(), tr("Description").as_bytes()]);
        table.set_right_aligned(1);
        table.set_max_cell_width(50);
        let tables = [
            ("Width (nw)", i.nw, tr("Character widths")),
            ("Height (nh)", i.nh, tr("Character heights")),
            ("Depth (nd)", i.nd, tr("Character depths")),
            ("Italic (ni)", i.ni, tr("Italic corrections")),
            ("Lig/Kern (nl)", i.nl, tr("Ligature and kerning steps")),
            ("Kern (nk)", i.nk, tr("Kerning distances")),
            ("Extensible (ne)", i.ne, tr("Extensible character recipes")),
            ("Param (np)", i.np, tr("Font parameter words")),
        ];
        for (name, words, desc) in &tables {
            if *words > 0 {
                table.add_row(&[name.as_bytes(), words.to_string().as_bytes(), desc.as_bytes()]);
            }
        }
        doc.add_table(&table);
    }
    Ok(())
}
