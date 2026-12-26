//! PowerPoint 97-2003 records and text styles (the part of
//! src/office/ppt_reader.c before the presentation): little-endian reads
//! and record headers, the TextPFException / TextCFException of style runs
//! and master styles, the effective style of a level and the text atoms.

#![forbid(unsafe_code)]

pub(crate) const MASTER_PER_PT: f64 = 8.0; // master units: 576 per inch
pub(crate) const LEVELS: usize = 5;
pub(crate) const TEXT_TYPES: usize = 9;
pub(crate) const RT_TEXT_CHARS: u32 = 0x0FA0;
pub(crate) const RT_TEXT_BYTES: u32 = 0x0FA8;
pub(crate) const TT_TITLE: i32 = 0;
pub(crate) const TT_BODY: i32 = 1;
pub(crate) const TT_NOTES: i32 = 2;
pub(crate) const TT_OTHER: i32 = 4;
pub(crate) const TT_CENTER_BODY: i32 = 5;
pub(crate) const TT_CENTER_TITLE: i32 = 6;

/// d[i], 0 out of it: one byte before the stream is asked for with a
/// "Current User" too short to name the last edit (its ver/inst, unused)
pub(crate) fn byte(d: &[u8], i: usize) -> u8 {
    d.get(i).copied().unwrap_or(0)
}

pub(crate) fn u16_at(d: &[u8], i: usize) -> u16 {
    byte(d, i) as u16 | ((byte(d, i.wrapping_add(1)) as u16) << 8)
}

pub(crate) fn u32_at(d: &[u8], i: usize) -> u32 {
    u16_at(d, i) as u32 | ((u16_at(d, i.wrapping_add(2)) as u32) << 16)
}

pub(crate) const CP1252: [u32; 32] = [
    0x20AC, 0xFFFD, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0xFFFD,
    0x017D, 0xFFFD, 0xFFFD, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A,
    0x0153, 0xFFFD, 0x017E, 0x0178,
];

/// Record header at p of [p, end)
#[derive(Clone, Copy, Default)]
pub(crate) struct Rec {
    pub(crate) inst: u32,
    pub(crate) ty: u32,
    pub(crate) body: usize,
    pub(crate) len: usize,
}

/// The record at p, None when it does not fit (offsets wrap as gsize does)
pub(crate) fn rec_at(d: &[u8], p: usize, end: usize) -> Option<Rec> {
    if p.wrapping_add(8) > end {
        return None;
    }
    let r = Rec {
        inst: (u16_at(d, p) >> 4) as u32,
        ty: u16_at(d, p.wrapping_add(2)) as u32,
        len: u32_at(d, p.wrapping_add(4)) as usize,
        body: p.wrapping_add(8),
    };
    (r.len <= end.wrapping_sub(p).wrapping_sub(8)).then_some(r)
}

/// The records of [p, end) in order
pub(crate) fn records(d: &[u8], mut p: usize, end: usize) -> impl Iterator<Item = Rec> + '_ {
    std::iter::from_fn(move || {
        let r = rec_at(d, p, end)?;
        p = r.body + r.len;
        Some(r)
    })
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Pf {
    pub(crate) masks: u32,
    pub(crate) bullet_flags: u16,
    pub(crate) bullet_char: u32,
    pub(crate) bullet_color: u32,
    pub(crate) align: u16,
    pub(crate) left: i16,
    pub(crate) indent: i16,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Cf {
    pub(crate) masks: u32,
    pub(crate) style: u16,
    pub(crate) font: u16,
    pub(crate) size: u16,
    pub(crate) color: u32,
}

/// Bytes read, None when it does not fit
pub(crate) fn parse_pf(p: &[u8], pf: &mut Pf) -> Option<usize> {
    *pf = Pf::default();
    if p.len() < 4 {
        return None;
    }
    let m = u32_at(p, 0);
    pf.masks = m;
    let mut i = 4;
    let need = |i: usize, n: usize| (i + n <= p.len()).then_some(());
    if m & 0x0F != 0 {
        need(i, 2)?;
        pf.bullet_flags = u16_at(p, i);
        i += 2;
    }
    if m & 0x80 != 0 {
        need(i, 2)?;
        pf.bullet_char = u16_at(p, i) as u32;
        i += 2;
    }
    for (bit, n) in [(0x10, 2), (0x40, 2)] {
        if m & bit != 0 {
            need(i, n)?;
            i += n;
        }
    }
    if m & 0x20 != 0 {
        need(i, 4)?;
        pf.bullet_color = u32_at(p, i);
        i += 4;
    }
    if m & 0x800 != 0 {
        need(i, 2)?;
        pf.align = u16_at(p, i);
        i += 2;
    }
    for bit in [0x1000, 0x2000, 0x4000] {
        if m & bit != 0 {
            need(i, 2)?;
            i += 2;
        }
    }
    if m & 0x100 != 0 {
        need(i, 2)?;
        pf.left = u16_at(p, i) as i16;
        i += 2;
    }
    if m & 0x400 != 0 {
        need(i, 2)?;
        pf.indent = u16_at(p, i) as i16;
        i += 2;
    }
    if m & 0x8000 != 0 {
        need(i, 2)?;
        i += 2;
    }
    if m & 0x100000 != 0 {
        need(i, 2)?;
        i += 2 + 4 * u16_at(p, i) as usize;
        need(i, 0)?;
    }
    for bit in [0x10000, 0xE0000, 0x200000] {
        if m & bit != 0 {
            need(i, 2)?;
            i += 2;
        }
    }
    Some(i)
}

pub(crate) fn parse_cf(p: &[u8], cf: &mut Cf) -> Option<usize> {
    *cf = Cf::default();
    if p.len() < 4 {
        return None;
    }
    let m = u32_at(p, 0);
    cf.masks = m;
    let mut i = 4;
    let need = |i: usize, n: usize| (i + n <= p.len()).then_some(());
    if m & 0x3EB7 != 0 {
        need(i, 2)?;
        cf.style = u16_at(p, i);
        i += 2;
    }
    if m & 0x10000 != 0 {
        need(i, 2)?;
        cf.font = u16_at(p, i);
        i += 2;
    }
    for bit in [0x200000, 0x400000, 0x800000] {
        if m & bit != 0 {
            need(i, 2)?;
            i += 2;
        }
    }
    if m & 0x20000 != 0 {
        need(i, 2)?;
        cf.size = u16_at(p, i);
        i += 2;
    }
    if m & 0x40000 != 0 {
        need(i, 4)?;
        cf.color = u32_at(p, i);
        i += 4;
    }
    for (bit, n) in [(0x80000, 2), (0x100000, 4), (0x1000000, 2), (0x2000000, 2), (0x4000000, 4)] {
        if m & bit != 0 {
            need(i, n)?;
            i += n;
        }
    }
    Some(i)
}

/// Effective style of a level
#[derive(Clone, Copy, Default)]
pub(crate) struct Look {
    pub(crate) bullet: bool,
    pub(crate) bullet_char: u32,
    pub(crate) bullet_color: u32, // raw ColorIndexStruct, 0: the text's
    pub(crate) align: u32,
    pub(crate) left: f64, // points
    pub(crate) indent: f64,
    pub(crate) size: f64,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) underline: bool,
    pub(crate) color: u32, // raw ColorIndexStruct
    pub(crate) font: i32,  // index in the font collection, -1
}

impl Look {
    pub(crate) fn apply_pf(&mut self, pf: &Pf) {
        let m = pf.masks;
        if m & 0x01 != 0 {
            self.bullet = pf.bullet_flags & 1 != 0;
        }
        if m & 0x80 != 0 && pf.bullet_char != 0 {
            self.bullet_char = pf.bullet_char;
        }
        if m & 0x04 != 0 && pf.bullet_flags & 4 != 0 && m & 0x20 != 0 {
            self.bullet_color = pf.bullet_color;
        }
        if m & 0x800 != 0 {
            self.align = pf.align as u32;
        }
        if m & 0x100 != 0 {
            self.left = pf.left as f64 / MASTER_PER_PT;
        }
        if m & 0x400 != 0 {
            self.indent = pf.indent as f64 / MASTER_PER_PT;
        }
    }

    pub(crate) fn apply_cf(&mut self, cf: &Cf) {
        let m = cf.masks;
        if m & 0x01 != 0 {
            self.bold = cf.style & 0x01 != 0;
        }
        if m & 0x02 != 0 {
            self.italic = cf.style & 0x02 != 0;
        }
        if m & 0x04 != 0 {
            self.underline = cf.style & 0x04 != 0;
        }
        if m & 0x20000 != 0 && cf.size > 0 {
            self.size = cf.size as f64;
        }
        if m & 0x40000 != 0 {
            self.color = cf.color | 0x8000_0000; // high bit: set
        }
        if m & 0x10000 != 0 {
            self.font = cf.font as i32;
        }
    }
}

/// Text of a TextCharsAtom / TextBytesAtom
pub(crate) fn atom_chars(ty: u32, d: &[u8]) -> Vec<u32> {
    let n = if ty == RT_TEXT_CHARS { d.len() / 2 } else { d.len() };
    (0..n)
        .map(|i| {
            let mut c = if ty == RT_TEXT_CHARS { u16_at(d, 2 * i) as u32 } else { d[i] as u32 };
            if ty == RT_TEXT_BYTES && (0x80..0xA0).contains(&c) {
                c = CP1252[c as usize - 0x80];
            }
            if (0xD800..0xE000).contains(&c) {
                c = 0xFFFD;
            }
            c
        })
        .collect()
}

pub(crate) fn default_styles() -> [[Look; LEVELS]; TEXT_TYPES] {
    const BODY: [f64; LEVELS] = [32.0, 28.0, 24.0, 20.0, 20.0];
    let mut styles = [[Look::default(); LEVELS]; TEXT_TYPES];
    for (t, row) in styles.iter_mut().enumerate() {
        let t = t as i32;
        for (l, look) in row.iter_mut().enumerate() {
            let title = t == TT_TITLE || t == TT_CENTER_TITLE;
            let body = t == TT_BODY || t == TT_CENTER_BODY || t == 7 || t == 8;
            *look = Look {
                font: 0,
                bullet_char: 0x2022,
                size: if title {
                    44.0
                } else if body {
                    BODY[l]
                } else if t == TT_NOTES {
                    12.0
                } else {
                    18.0
                },
                bullet: t == TT_BODY,
                align: (t == TT_CENTER_TITLE || t == TT_CENTER_BODY) as u32,
                left: if body { 27.0 * (l + 1) as f64 } else { 0.0 },
                indent: if body { 27.0 * l as f64 } else { 0.0 },
                color: 0x8000_0000 | if title { 0x0300_0000 } else { 0x0100_0000 }, // scheme: title text, text
                ..Look::default()
            };
        }
    }
    styles
}

/// TxMasterStyleAtom: the levels of one text type
pub(crate) fn read_master_style(styles: &mut [[Look; LEVELS]; TEXT_TYPES], inst: u32, d: &[u8]) {
    let inst = inst as usize;
    if inst >= TEXT_TYPES || d.len() < 2 {
        return;
    }
    let levels = (u16_at(d, 0) as usize).min(LEVELS);
    let mut i = 2;
    let mut done = true;
    for l in 0..levels {
        if inst >= 5 {
            if i + 2 > d.len() {
                done = false;
                break;
            }
            i += 2;
        }
        let (mut pf, mut cf) = (Pf::default(), Cf::default());
        let Some(n) = parse_pf(&d[i..], &mut pf) else {
            done = false;
            break;
        };
        i += n;
        let Some(n) = parse_cf(&d[i..], &mut cf) else {
            done = false;
            break;
        };
        i += n;
        // Each level starts from the one above it
        if l > 0 {
            styles[inst][l] = styles[inst][l - 1];
        }
        styles[inst][l].apply_pf(&pf);
        styles[inst][l].apply_cf(&cf);
    }
    if !done {
        return;
    }
    // The variants without their own styles follow title and body
    if inst == TT_TITLE as usize {
        styles[TT_CENTER_TITLE as usize] = styles[TT_TITLE as usize];
    }
    if inst == TT_BODY as usize {
        styles[7] = styles[TT_BODY as usize];
        styles[8] = styles[TT_BODY as usize];
    }
}

pub(crate) fn style_type(t: i32) -> usize {
    if (0..TEXT_TYPES as i32).contains(&t) {
        t as usize
    } else {
        TT_OTHER as usize
    }
}

/// UTF-8 of a code point as g_unichar_to_utf8() writes it (surrogates too)
pub(crate) fn unichar_utf8(c: u32, out: &mut Vec<u8>) {
    if c < 0x80 {
        out.push(c as u8);
    } else if c < 0x800 {
        out.extend_from_slice(&[0xC0 | (c >> 6) as u8, 0x80 | (c & 0x3F) as u8]);
    } else {
        out.extend_from_slice(&[0xE0 | (c >> 12) as u8, 0x80 | ((c >> 6) & 0x3F) as u8, 0x80 | (c & 0x3F) as u8]);
    }
}

pub(crate) struct PRun {
    pub(crate) count: u32,
    pub(crate) level: u32,
    pub(crate) pf: Pf,
}

pub(crate) struct CRun {
    pub(crate) count: u32,
    pub(crate) cf: Cf,
}
