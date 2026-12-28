//! Kindle e-books (.mobi, .prc, .azw, .azw3) converted to HTML
//! (office/mobi.rs): the text packed by PalmDoc or Huffman codes, its
//! pictures. A book under DRM shows its title only.

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::core::text_encoding;
use crate::formats::byte_source::Fields;
use crate::gettext::tr;
use crate::glib;

/// Bytes of pictures shown at most
const MAX_IMAGES: usize = 12 * 1024 * 1024;
/// Text of a record once unpacked at most (they hold 4 KB)
const MAX_RECORD: usize = 1 << 16;
/// Words read in a book at most: they may be empty, or hold one another
const MAX_WORDS: u32 = 1 << 26;

fn damaged() -> ParseError {
    tr("Not a Kindle e-book, or a damaged one").into()
}

/// The records of a Palm database
struct Records<'a> {
    data: &'a [u8],
    starts: Vec<usize>,
}

impl<'a> Records<'a> {
    fn new(data: &'a [u8]) -> Option<Records<'a>> {
        let f = Fields::be(data);
        let n = f.u16(76)? as usize;
        let starts = (0..n).map(|i| f.u32(78 + i * 8).map(|at| at as usize)).collect::<Option<Vec<_>>>()?;
        Some(Records { data, starts })
    }

    fn get(&self, i: usize) -> Option<&'a [u8]> {
        let end = self.starts.get(i + 1).copied().unwrap_or(self.data.len());
        self.data.get(*self.starts.get(i)?..end.min(self.data.len()))
    }
}

/// The text of a record packed by PalmDoc
pub fn palmdoc_unpack(packed: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4096);
    let mut i = 0;
    while i < packed.len() && out.len() < MAX_RECORD {
        let b = packed[i];
        i += 1;
        match b {
            1..=8 => {
                let end = (i + b as usize).min(packed.len());
                out.extend_from_slice(&packed[i..end]);
                i = end;
            }
            0..=0x7f => out.push(b),
            0xc0.. => out.extend([b' ', b ^ 0x80]),
            _ => {
                // A copy of 3 to 10 bytes from up to 2 KB before
                let Some(&next) = packed.get(i) else { break };
                i += 1;
                let pair = ((b as usize) << 8) | next as usize;
                let (back, len) = ((pair >> 3) & 0x7ff, (pair & 7) + 3);
                if back == 0 || back > out.len() {
                    break;
                }
                for _ in 0..len {
                    out.push(out[out.len() - back]);
                }
            }
        }
    }
    out
}

/// The codes of a book packed by Huffman codes (its HUFF and CDIC records)
struct Huffman<'a> {
    /// By the first 8 bits: the length, whether it is known, the last code
    short: Vec<(u32, bool, u32)>,
    /// By length: the first and the last code
    long: Vec<(u32, u32)>,
    /// The words: packed themselves or not
    words: Vec<(&'a [u8], bool)>,
}

impl<'a> Huffman<'a> {
    fn new(records: &Records<'a>, first: usize, n: usize) -> Option<Huffman<'a>> {
        let huff = records.get(first).filter(|h| h.starts_with(b"HUFF"))?;
        let f = Fields::be(huff);
        let (at1, at2) = (f.u32(8)? as usize, f.u32(12)? as usize);
        let mut short = Vec::with_capacity(256);
        for i in 0..256 {
            let v = f.u32(at1 + i * 4)?;
            let len = v & 0x1f;
            if len == 0 {
                return None;
            }
            let last = (((u64::from(v >> 8) + 1) << (32 - len)) - 1) as u32;
            short.push((len, v & 0x80 != 0, last));
        }
        let mut long = vec![(0, 0)];
        for len in 1..=32u32 {
            let at = at2 + (len as usize - 1) * 8;
            let (low, high) = (u64::from(f.u32(at)?), u64::from(f.u32(at + 4)?));
            long.push(((low << (32 - len)) as u32, (((high + 1) << (32 - len)) - 1) as u32));
        }
        let mut words = Vec::new();
        for r in 1..n {
            let cdic = records.get(first + r).filter(|c| c.starts_with(b"CDIC"))?;
            let f = Fields::be(cdic);
            let (total, bits) = (f.u32(8)? as usize, f.u32(12)?.min(16));
            for i in 0..(1usize << bits).min(total.saturating_sub(words.len())) {
                let at = 16 + f.u16(16 + i * 2)? as usize;
                let head = f.u16(at)?;
                words.push((cdic.get(at + 2..at + 2 + (head & 0x7fff) as usize)?, head & 0x8000 != 0));
            }
        }
        Some(Huffman { short, long, words })
    }

    /// None: damaged, or no more words may be read (words: how many still may)
    fn unpack(&self, packed: &[u8], out: &mut Vec<u8>, depth: u32, words: &mut u32) -> Option<()> {
        let mut left = packed.len() as i64 * 8;
        let mut at = 0usize; // in bits
        while left > 0 && out.len() < MAX_RECORD {
            *words = words.checked_sub(1)?;
            // The next 32 bits
            let byte = |i: usize| u64::from(packed.get(i).copied().unwrap_or(0));
            let i = at / 8;
            let five = (0..5).fold(0u64, |n, k| (n << 8) | byte(i + k));
            let code = ((five >> (8 - at % 8)) & 0xffff_ffff) as u32;
            let (mut len, known, mut last) = self.short[(code >> 24) as usize];
            if !known {
                while code < self.long.get(len as usize)?.0 {
                    len += 1;
                }
                last = self.long.get(len as usize)?.1;
            }
            at += len as usize;
            left -= i64::from(len);
            if left < 0 {
                break;
            }
            let word = (last.wrapping_sub(code) >> (32 - len)) as usize;
            let &(text, plain) = self.words.get(word)?;
            if plain {
                out.extend_from_slice(text);
            } else if depth < 16 {
                self.unpack(text, out, depth + 1, words)?;
            }
        }
        Some(())
    }
}

/// The length of what follows the text of a record, by the flags of the book
fn trailing(record: &[u8], flags: u16) -> usize {
    let mut end = record.len();
    for bit in 1..16 {
        if (flags >> bit) & 1 == 0 {
            continue;
        }
        // A size written backwards, 7 bits a byte, the first one marked
        let (mut size, mut shift) = (0usize, 0);
        for &b in record[..end].iter().rev().take(4) {
            size |= ((b & 0x7f) as usize) << shift;
            shift += 7;
            if b & 0x80 != 0 {
                break;
            }
        }
        end = end.saturating_sub(size);
    }
    if flags & 1 != 0 && end > 0 {
        end = end.saturating_sub((record[end - 1] & 3) as usize + 1);
    }
    record.len() - end
}

/// What the book says of itself
#[derive(Debug, Default, PartialEq)]
pub struct MobiInfo {
    pub title: String,
    pub authors: Vec<String>,
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The type of a picture by its first bytes
fn picture_type(data: &[u8]) -> Option<&'static str> {
    let types: [(&[u8], &str); 4] =
        [(b"\xff\xd8", "image/jpeg"), (b"\x89PNG", "image/png"), (b"GIF8", "image/gif"), (b"BM", "image/bmp")];
    types.into_iter().find(|t| data.starts_with(t.0)).map(|t| t.1)
}

/// The number of the picture that a tag names: recindex="00012" from 1, or
/// kindle:embed:000C in base 32
fn picture_number(tag: &str) -> Option<usize> {
    let value = |after: &str| -> Option<String> {
        let rest = tag.split_once(after)?.1;
        Some(rest.chars().skip_while(|c| matches!(c, '"' | '\'')).take_while(char::is_ascii_alphanumeric).collect())
    };
    if let Some(n) = value("kindle:embed:") {
        return usize::from_str_radix(&n, 32).ok();
    }
    value("recindex=")?.parse().ok()
}

/// The HTML with its pictures inside, and without what only a Kindle reads
fn with_pictures(html: &str, picture: impl Fn(usize) -> Option<String>) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[..=end];
        rest = &rest[end + 1..];
        let lower: String = tag.chars().take(16).collect::<String>().to_ascii_lowercase();
        if lower.starts_with("<img") || lower.starts_with("<image") {
            if let Some(data) = picture_number(tag).and_then(&picture) {
                out.push_str(&format!("<img src=\"{data}\">"));
            }
        } else if lower.starts_with("<mbp:pagebreak") {
            out.push_str("<hr>");
        } else {
            out.push_str(tag);
        }
    }
    out.push_str(rest);
    out
}

/// The HTML of the book data, its text up to max_text bytes
pub fn mobi_to_html(data: &[u8], max_text: usize) -> Result<(Vec<u8>, MobiInfo), ParseError> {
    let records = Records::new(data).ok_or_else(damaged)?;
    let head = records.get(0).ok_or_else(damaged)?;
    let f = Fields::be(head);
    let (Some(packing), Some(n_text), Some(locked)) = (f.u16(0), f.u16(8), f.u16(12)) else {
        return Err(damaged());
    };
    let is_mobi = head.get(16..20) == Some(b"MOBI");
    let field = |at: usize| if is_mobi { f.u32(at) } else { None };
    let header = field(20).unwrap_or(0) as usize;
    let utf8 = field(28) == Some(65001);
    let decode = |text: &[u8]| {
        if utf8 {
            String::from_utf8_lossy(text).into_owned()
        } else {
            glib::convert(text, "UTF-8", "WINDOWS-1252")
                .map_or_else(|| text_encoding::to_utf8(text).0.to_string(), |t| glib::lossy(&t))
        }
    };
    let mut info = MobiInfo::default();
    if let (Some(at), Some(len)) = (field(84), field(88)) {
        let name = head.get(at as usize..(at as usize).saturating_add(len as usize)).unwrap_or(&[]);
        info.title = decode(name);
    }
    // The records of EXTH: a type, a length, a value
    let mut cover = None;
    if field(128).is_some_and(|flags| flags & 0x40 != 0) && head.get(16 + header..20 + header) == Some(b"EXTH") {
        let mut at = 16 + header + 12;
        for _ in 0..f.u32(16 + header + 8).unwrap_or(0).min(1000) {
            let (Some(kind), Some(len)) = (f.u32(at), f.u32(at + 4)) else { break };
            let value = head.get(at + 8..at.saturating_add(len as usize)).unwrap_or(&[]);
            match kind {
                100 => info.authors.push(decode(value)),
                503 => info.title = decode(value),
                201 => cover = Fields::be(value).u32(0).map(|n| n as usize),
                _ => {}
            }
            at += (len as usize).max(8);
        }
    }
    if info.title.is_empty() {
        let name = &data[..data.len().min(32)];
        info.title = decode(name.split(|&b| b == 0).next().unwrap_or(&[]));
    }
    let mut out = format!("<h1>{}</h1>\n", escape(&info.title));
    if !info.authors.is_empty() {
        out.push_str(&format!("<p><em>{}</em></p>\n", escape(&info.authors.join(", "))));
    }
    if locked != 0 {
        out.push_str(&format!("<p>{}</p>\n", escape(&tr("This book is protected (DRM): its text cannot be shown."))));
        return Ok((out.into_bytes(), info));
    }
    let huffman = match packing {
        17480 => {
            let (first, n) = field(112).zip(field(116)).ok_or_else(damaged)?;
            Some(Huffman::new(&records, first as usize, (n as usize).min(1000)).ok_or_else(damaged)?)
        }
        1 | 2 => None,
        _ => return Err(damaged()),
    };
    let flags = if header >= 228 { f.u16(242).unwrap_or(0) } else { 0 };
    let mut text = Vec::new();
    let mut words = MAX_WORDS;
    for i in 1..=n_text as usize {
        let Some(record) = records.get(i).filter(|_| text.len() < max_text && words > 0) else { break };
        let record = &record[..record.len() - trailing(record, flags)];
        match (&huffman, packing) {
            (Some(h), _) => {
                let mut part = Vec::new();
                h.unpack(record, &mut part, 0, &mut words);
                text.append(&mut part);
            }
            (None, 2) => text.append(&mut palmdoc_unpack(record)),
            _ => text.extend_from_slice(record),
        }
    }
    let first_picture = field(108).unwrap_or(u32::MAX) as usize;
    let used = std::cell::Cell::new(0);
    // Numbered from 1
    let picture = |n: usize| {
        let data = records.get(first_picture.checked_add(n.checked_sub(1)?)?)?;
        let kind = picture_type(data)?;
        used.set(used.get() + data.len());
        (used.get() <= MAX_IMAGES).then(|| format!("data:{kind};base64,{}", glib::lossy(&glib::base64_encode(data))))
    };
    if let Some(data) = cover.and_then(|c| picture(c + 1)) {
        out.push_str(&format!("<p><img src=\"{data}\"></p>\n"));
    }
    let text = decode(&text);
    if is_mobi {
        out.push_str(&with_pictures(&text, picture));
    } else {
        // PalmDoc: a plain text
        let lines = text.split('\n').map(|l| format!("<p>{}</p>\n", escape(l)));
        out.extend(lines);
    }
    Ok((out.into_bytes(), info))
}
