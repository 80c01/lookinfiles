//! Audio and video tags (src/media/media_tags.h)

use crate::glib;
use std::ffi::{c_char, c_uint, c_void};
use std::io::{Read, Seek, SeekFrom};
use std::ptr::null_mut;

/// Bytes read at the start of a file (ID3v2 tags with covers can be larger:
/// their size is read from the header)
const HEAD_BYTES: usize = 256 * 1024;
const MAX_TAG_BYTES: usize = 16 * 1024 * 1024;
const MAX_MOOV: u64 = 16 * 1024 * 1024;
/// Largest embedded picture kept
const MAX_COVER: usize = 8 * 1024 * 1024;

extern "C" {
    fn g_base64_decode(text: *const c_char, out_len: *mut usize) -> *mut u8;
    fn g_bytes_new(data: *const c_void, size: usize) -> *mut c_void;
    fn g_bytes_unref(bytes: *mut c_void);
}

/// MediaTags (media_tags.h)
#[repr(C)]
pub struct MediaTags {
    pub title: *mut c_char,
    pub artist: *mut c_char,
    pub album: *mut c_char,
    album_artist: *mut c_char,
    pub year: *mut c_char,
    pub track: *mut c_char,
    pub genre: *mut c_char,
    comment: *mut c_char,
    pub cover: *mut c_void,
    codec: *mut c_char,
    sample_rate: c_uint,
    channels: c_uint,
    bits_per_sample: c_uint,
    bitrate: c_uint,
    duration: f64,
    width: c_uint,
    height: c_uint,
}

/// The tags while reading
#[derive(Default)]
struct Tags {
    title: Option<Vec<u8>>,
    artist: Option<Vec<u8>>,
    album: Option<Vec<u8>>,
    album_artist: Option<Vec<u8>>,
    year: Option<Vec<u8>>,
    track: Option<Vec<u8>>,
    genre: Option<Vec<u8>>,
    comment: Option<Vec<u8>>,
    cover: Option<Vec<u8>>,
    codec: Option<Vec<u8>>,
    sample_rate: u32,
    channels: u32,
    bits_per_sample: u32,
    bitrate: u32,
    duration: f64,
    width: u32,
    height: u32,
}

fn be32(p: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]])
}

fn le32(p: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]])
}

fn be64(p: &[u8], at: usize) -> u64 {
    ((be32(p, at) as u64) << 32) | be32(p, at + 4) as u64
}

/// First occurrence of needle in data
fn find_bytes(data: &[u8], needle: &[u8]) -> Option<usize> {
    data.windows(needle.len()).position(|w| w == needle)
}

/// A string GLib returned (C string, from g_malloc), freed
fn take(p: *mut c_char) -> Option<Vec<u8>> {
    // SAFETY: NULL or a new C string
    unsafe { glib::take(p) }
}

/// A pointer GLib can read len bytes from (an empty slice's is dangling)
fn ptr_of(b: &[u8]) -> *const c_char {
    if b.is_empty() {
        c"".as_ptr()
    } else {
        b.as_ptr().cast()
    }
}

/// g_utf8_make_valid() of bytes (a NUL becomes U+FFFD)
fn make_valid(b: &[u8]) -> Option<Vec<u8>> {
    // SAFETY: b.len() bytes at the pointer
    take(unsafe { glib::g_utf8_make_valid(ptr_of(b), b.len() as isize) })
}

/// g_convert() of bytes to UTF-8, None when it fails
fn convert(b: &[u8], from: &std::ffi::CStr) -> Option<Vec<u8>> {
    // SAFETY: b.len() bytes at the pointer, C strings for the charsets
    take(unsafe { glib::g_convert(ptr_of(b), b.len() as isize, c"UTF-8".as_ptr(), from.as_ptr(), null_mut(), null_mut(), null_mut()) })
}

/// A field set once: the value stripped (g_strstrip), unless empty
fn set_field(field: &mut Option<Vec<u8>>, value: Option<Vec<u8>>) {
    let Some(value) = value else {
        return;
    };
    let value = glib::strip(glib::until_nul(&value));
    if value.is_empty() || field.is_some() {
        return;
    }
    *field = Some(value.to_vec());
}

fn set_cover(t: &mut Tags, data: &[u8], front: bool) {
    if data.is_empty() || data.len() > MAX_COVER || (t.cover.is_some() && !front) {
        return;
    }
    t.cover = Some(data.to_vec());
}

// --- Vorbis comments (FLAC, Ogg) ---

fn vorbis_comment(t: &mut Tags, key: &[u8], value: &[u8]) {
    let v = make_valid(value);
    let is = |k: &[u8]| key.eq_ignore_ascii_case(k);
    if is(b"TITLE") {
        set_field(&mut t.title, v);
    } else if is(b"ARTIST") {
        set_field(&mut t.artist, v);
    } else if is(b"ALBUM") {
        set_field(&mut t.album, v);
    } else if is(b"ALBUMARTIST") {
        set_field(&mut t.album_artist, v);
    } else if is(b"DATE") || is(b"YEAR") {
        set_field(&mut t.year, v);
    } else if is(b"TRACKNUMBER") {
        set_field(&mut t.track, v);
    } else if is(b"GENRE") {
        set_field(&mut t.genre, v);
    } else if is(b"COMMENT") || is(b"DESCRIPTION") {
        set_field(&mut t.comment, v);
    }
}

/// Vorbis comment block: vendor, then "KEY=value" entries (little-endian sizes)
fn parse_vorbis_comments(t: &mut Tags, p: &[u8]) {
    let len = p.len();
    if len < 8 {
        return;
    }
    let mut pos = 4 + le32(p, 0) as usize;
    if pos + 4 > len {
        return;
    }
    let n = le32(p, pos);
    pos += 4;
    let mut i = 0;
    while i < n && pos + 4 <= len {
        let clen = le32(p, pos) as usize;
        pos += 4;
        if clen > len - pos {
            break;
        }
        let c = &p[pos..pos + clen];
        if let Some(eq) = c.iter().position(|&b| b == b'=') {
            // g_strndup(): the key stops at a NUL
            let key = glib::until_nul(&c[..eq]);
            if key.eq_ignore_ascii_case(b"METADATA_BLOCK_PICTURE") {
                let b64 = glib::cstring(&c[eq + 1..]);
                let mut plen = 0usize;
                // SAFETY: a C string; the result is plen bytes from g_malloc
                unsafe {
                    let pic = g_base64_decode(b64.as_ptr(), &mut plen);
                    if !pic.is_null() {
                        parse_flac_picture(t, std::slice::from_raw_parts(pic, plen));
                    }
                    glib::g_free(pic.cast());
                }
            } else {
                vorbis_comment(t, key, &c[eq + 1..]);
            }
        }
        pos += clen;
        i += 1;
    }
}

/// FLAC PICTURE block (also base64 in Vorbis comments)
fn parse_flac_picture(t: &mut Tags, p: &[u8]) {
    let len = p.len();
    if len < 32 {
        return;
    }
    let kind = be32(p, 0);
    let mut pos = 4usize;
    let mime_len = be32(p, pos) as usize;
    pos += 4 + mime_len;
    if pos + 4 > len {
        return;
    }
    let desc_len = be32(p, pos) as usize;
    pos += 4 + desc_len + 16;
    if pos + 4 > len {
        return;
    }
    let data_len = be32(p, pos) as usize;
    pos += 4;
    if data_len <= len - pos {
        set_cover(t, &p[pos..pos + data_len], kind == 3);
    }
}

fn parse_flac(t: &mut Tags, d: &[u8]) {
    t.codec = Some(b"FLAC".to_vec());
    let len = d.len();
    let mut pos = 4;
    while pos + 4 <= len {
        let header = d[pos];
        let blen = ((d[pos + 1] as usize) << 16) | ((d[pos + 2] as usize) << 8) | d[pos + 3] as usize;
        pos += 4;
        if blen > len - pos {
            break;
        }
        let b = &d[pos..pos + blen];
        match header & 0x7F {
            0 => {
                // STREAMINFO
                if blen >= 18 {
                    t.sample_rate = ((b[10] as u32) << 12) | ((b[11] as u32) << 4) | (b[12] >> 4) as u32;
                    t.channels = ((b[12] >> 1) & 0x07) as u32 + 1;
                    t.bits_per_sample = ((((b[12] & 1) as u32) << 4) | (b[13] >> 4) as u32) + 1;
                    let samples = (((b[13] & 0x0F) as u64) << 32) | be32(b, 14) as u64;
                    if t.sample_rate > 0 {
                        t.duration = samples as f64 / t.sample_rate as f64;
                    }
                }
            }
            4 => parse_vorbis_comments(t, b),
            6 => parse_flac_picture(t, b),
            _ => {}
        }
        pos += blen;
        if header & 0x80 != 0 {
            break; // last block
        }
    }
}

// --- Ogg ---

/// Concatenated payload of the first Ogg pages (headers of the stream)
fn ogg_packets(d: &[u8]) -> Vec<u8> {
    let len = d.len();
    let mut out = Vec::new();
    let mut pos = 0;
    while pos + 27 <= len && &d[pos..pos + 4] == b"OggS" {
        let segments = d[pos + 26] as usize;
        if pos + 27 + segments > len {
            break;
        }
        let body: usize = d[pos + 27..pos + 27 + segments].iter().map(|&b| b as usize).sum();
        let start = pos + 27 + segments;
        if start + body > len {
            break;
        }
        out.extend_from_slice(&d[start..start + body]);
        pos = start + body;
        if out.len() > 4 * 1024 * 1024 {
            break;
        }
    }
    out
}

/// fread() of len bytes at offset: Some only when all were read
fn read_at(f: &mut std::fs::File, offset: u64, len: usize) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = Vec::with_capacity(len);
    f.take(len as u64).read_to_end(&mut buf).ok()?;
    (buf.len() == len).then_some(buf)
}

/// As many bytes as the file gives, up to len (fread())
fn read_up_to(f: &mut std::fs::File, len: usize) -> Vec<u8> {
    let mut buf = Vec::with_capacity(len.min(HEAD_BYTES));
    let _ = f.take(len as u64).read_to_end(&mut buf);
    buf
}

fn parse_ogg(t: &mut Tags, d: &[u8], path: &std::path::Path, size: i64) {
    let p = ogg_packets(d);
    let n = p.len();
    let opus = n >= 19 && &p[..8] == b"OpusHead";
    let vorbis = n >= 30 && &p[..7] == b"\x01vorbis";
    if opus {
        t.codec = Some(b"Opus".to_vec());
        t.channels = p[9] as u32;
        t.sample_rate = 48000;
        if let Some(at) = find_bytes(&p, b"OpusTags") {
            parse_vorbis_comments(t, &p[at + 8..]);
        }
    } else if vorbis {
        t.codec = Some(b"Vorbis".to_vec());
        t.channels = p[11] as u32;
        t.sample_rate = le32(&p, 12);
        let nominal = le32(&p, 20);
        if nominal > 0 && nominal < 10_000_000 {
            t.bitrate = nominal / 1000;
        }
        if let Some(at) = find_bytes(&p, b"\x03vorbis") {
            parse_vorbis_comments(t, &p[at + 7..]);
        }
    } else if find_bytes(&p[..n.min(64)], b"theora").is_some() {
        t.codec = Some(b"Theora".to_vec());
    }
    // Duration: granule position of the last page / sample rate
    if (opus || vorbis) && size > 0 {
        let Ok(mut f) = std::fs::File::open(path) else {
            return;
        };
        let tail = size.min(65536) as usize;
        let Some(buf) = read_at(&mut f, (size - tail as i64) as u64, tail) else {
            return;
        };
        // C looped from tail - 27 down to 1 (a file this short is no Ogg stream)
        for i in (1..=tail.saturating_sub(27)).rev() {
            if &buf[i..i + 4] == b"OggS" {
                let granule = le32(&buf, i + 6) as u64 | ((le32(&buf, i + 10) as u64) << 32);
                let rate = if opus { 48000 } else { t.sample_rate };
                if rate > 0 && granule < i64::MAX as u64 {
                    t.duration = granule as f64 / rate as f64;
                }
                break;
            }
        }
    }
}

// --- ID3 ---

fn syncsafe(p: &[u8], at: usize) -> u32 {
    ((p[at] as u32 & 0x7F) << 21) | ((p[at + 1] as u32 & 0x7F) << 14) | ((p[at + 2] as u32 & 0x7F) << 7) | (p[at + 3] as u32 & 0x7F)
}

/// Text of an ID3 text frame (encoding byte first); several values are
/// separated by NULs: the first one is kept
fn id3_text(p: &[u8]) -> Option<Vec<u8>> {
    let (&enc, s) = p.split_first()?;
    let out = match enc {
        1 => convert(s, c"UTF-16"),
        2 => convert(s, c"UTF-16BE"),
        3 => make_valid(s),
        _ => convert(s, c"ISO-8859-1"),
    };
    out.map(|o| glib::until_nul(&o).to_vec())
}

/// Skip a NUL-terminated string in an ID3 encoding; the offset after it
fn skip_id3_string(p: &[u8], mut pos: usize, enc: u8) -> usize {
    let len = p.len();
    if enc == 1 || enc == 2 {
        while pos + 1 < len && (p[pos] != 0 || p[pos + 1] != 0) {
            pos += 2;
        }
        return pos + 2;
    }
    while pos < len && p[pos] != 0 {
        pos += 1;
    }
    pos + 1
}

fn id3_picture(t: &mut Tags, p: &[u8], v22: bool) {
    let len = p.len();
    if len < 4 {
        return;
    }
    let enc = p[0];
    let mut pos;
    if v22 {
        pos = 4; // 3-letter image format
    } else {
        pos = 1;
        while pos < len && p[pos] != 0 {
            pos += 1; // MIME type
        }
        pos += 1;
    }
    if pos >= len {
        return;
    }
    let kind = p[pos];
    pos += 1;
    pos = skip_id3_string(p, pos, enc);
    if pos < len {
        set_cover(t, &p[pos..], kind == 3);
    }
}

fn parse_id3v2(t: &mut Tags, d: &[u8]) {
    let len = d.len();
    let version = d[3];
    let flags = d[5];
    let size = syncsafe(d, 6) as usize;
    let end = len.min(10 + size);
    let mut pos = 10usize;
    if flags & 0x40 != 0 && version >= 3 {
        // C read these bytes even past the data; frames need more anyway
        let mut ext_bytes = [0u8; 4];
        for (k, b) in ext_bytes.iter_mut().enumerate() {
            *b = d.get(10 + k).copied().unwrap_or(0);
        }
        let ext = if version == 4 { syncsafe(&ext_bytes, 0) as usize } else { be32(&ext_bytes, 0) as usize + 4 };
        pos += ext;
    }
    let v22 = version == 2;
    let header = if v22 { 6 } else { 10 };
    while pos + header <= end {
        if d[pos] == 0 {
            break; // padding
        }
        let id = glib::until_nul(&d[pos..pos + if v22 { 3 } else { 4 }]);
        let fsize = if v22 {
            ((d[pos + 3] as usize) << 16) | ((d[pos + 4] as usize) << 8) | d[pos + 5] as usize
        } else if version == 4 {
            syncsafe(d, pos + 4) as usize
        } else {
            be32(d, pos + 4) as usize
        };
        pos += header;
        if fsize > end - pos {
            break;
        }
        let f = &d[pos..pos + fsize];
        match id {
            b"TIT2" | b"TT2" => set_field(&mut t.title, id3_text(f)),
            b"TPE1" | b"TP1" => set_field(&mut t.artist, id3_text(f)),
            b"TALB" | b"TAL" => set_field(&mut t.album, id3_text(f)),
            b"TPE2" | b"TP2" => set_field(&mut t.album_artist, id3_text(f)),
            b"TDRC" | b"TYER" | b"TYE" => set_field(&mut t.year, id3_text(f)),
            b"TRCK" | b"TRK" => set_field(&mut t.track, id3_text(f)),
            b"TCON" | b"TCO" => set_field(&mut t.genre, id3_text(f)),
            b"APIC" | b"PIC" => id3_picture(t, f, v22),
            _ => {}
        }
        pos += fsize;
    }
}

/// ID3v1 at the end of the file: 128 bytes "TAG" title artist album year
fn parse_id3v1(t: &mut Tags, tag: &[u8]) {
    if &tag[..3] != b"TAG" {
        return;
    }
    let latin1 = |from: usize| convert(glib::until_nul(&tag[from..from + 30]), c"ISO-8859-1");
    set_field(&mut t.title, latin1(3));
    set_field(&mut t.artist, latin1(33));
    set_field(&mut t.album, latin1(63));
    set_field(&mut t.year, Some(glib::until_nul(&tag[93..97]).to_vec()));
    if tag[125] == 0 && tag[126] != 0 {
        set_field(&mut t.track, Some(tag[126].to_string().into_bytes()));
    }
}

/// First MPEG audio frame after the tag: bitrate, rate, channels, duration
fn parse_mpeg_audio(t: &mut Tags, d: &[u8], start: usize, size: i64) {
    const BITRATES_V1_L3: [u32; 16] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0];
    const BITRATES_V2_L3: [u32; 16] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0];
    const RATES: [u32; 3] = [44100, 48000, 32000];
    let len = d.len();
    let mut i = start;
    while i + 4 <= len && i < start + 65536 {
        if d[i] != 0xFF || (d[i + 1] & 0xE0) != 0xE0 {
            i += 1;
            continue;
        }
        let version = (d[i + 1] >> 3) & 3; // 3: MPEG-1, 2: MPEG-2, 0: MPEG-2.5
        let layer = (d[i + 1] >> 1) & 3; // 1: layer III
        let br_index = (d[i + 2] >> 4) as usize;
        let sr_index = ((d[i + 2] >> 2) & 3) as usize;
        if version == 1 || layer == 0 || br_index == 0 || br_index == 15 || sr_index == 3 {
            i += 1;
            continue;
        }
        let bitrate = if version == 3 { BITRATES_V1_L3[br_index] } else { BITRATES_V2_L3[br_index] };
        let rate = RATES[sr_index] >> if version == 3 { 0 } else if version == 2 { 1 } else { 2 };
        let channels = if d[i + 3] >> 6 == 3 { 1 } else { 2 };
        t.codec = Some(match layer {
            1 => b"MP3".to_vec(),
            2 => b"MP2".to_vec(),
            _ => b"MP1".to_vec(),
        });
        t.sample_rate = rate;
        t.channels = channels;
        t.bitrate = bitrate;
        // Xing / Info header: exact frame count (variable bitrate)
        let side = if version == 3 { if channels == 1 { 17 } else { 32 } } else if channels == 1 { 9 } else { 17 };
        let x = i + 4 + side;
        if x + 12 <= len && (&d[x..x + 4] == b"Xing" || &d[x..x + 4] == b"Info") && d[x + 7] & 1 != 0 {
            let frames = be32(d, x + 8);
            let samples_per_frame = if version == 3 { 1152 } else { 576 };
            t.duration = frames as f64 * samples_per_frame as f64 / rate as f64;
            if t.duration > 0.0 && size > 0 {
                // (guint) of a double as x86-64 converts it
                t.bitrate = glib::c_i64_of((size - start as i64) as f64 * 8.0 / t.duration / 1000.0) as u32;
            }
        } else if bitrate > 0 && size > 0 {
            t.duration = (size - start as i64) as f64 * 8.0 / (bitrate as f64 * 1000.0);
        }
        return;
    }
}

// --- MP4 ---

fn mp4_ilst(t: &mut Tags, p: &[u8]) {
    let len = p.len();
    let mut pos = 0;
    while pos + 8 <= len {
        let size = be32(p, pos) as usize;
        if size < 8 || size > len - pos {
            break;
        }
        let kind = &p[pos + 4..pos + 8];
        // data atom inside: size, "data", type(4), locale(4), value
        if let Some(at) = find_bytes(&p[pos + 8..pos + size], b"data") {
            let data = pos + 8 + at;
            if data >= pos + 12 {
                let dsize = be32(p, data - 4) as usize;
                let value = data + 12;
                let vlen = dsize.saturating_sub(16);
                if value + vlen <= pos + size {
                    let v = &p[value..value + vlen];
                    match kind {
                        b"\xA9nam" => set_field(&mut t.title, make_valid(v)),
                        b"\xA9ART" => set_field(&mut t.artist, make_valid(v)),
                        b"\xA9alb" => set_field(&mut t.album, make_valid(v)),
                        b"aART" => set_field(&mut t.album_artist, make_valid(v)),
                        b"\xA9day" => set_field(&mut t.year, make_valid(v)),
                        b"\xA9gen" => set_field(&mut t.genre, make_valid(v)),
                        b"\xA9cmt" => set_field(&mut t.comment, make_valid(v)),
                        b"trkn" if vlen >= 6 => {
                            let n = ((v[2] as u32) << 8) | v[3] as u32;
                            let total = ((v[4] as u32) << 8) | v[5] as u32;
                            let text = if total > 0 { format!("{n}/{total}") } else { n.to_string() };
                            set_field(&mut t.track, Some(text.into_bytes()));
                        }
                        b"covr" => set_cover(t, v, true),
                        _ => {}
                    }
                }
            }
        }
        pos += size;
    }
}

/// Walk the boxes of moov: mvhd (duration), tkhd (video size), stsd
/// (codec), udta/meta/ilst (tags). buf is the whole moov, p its part
/// from `from` to `to`: C read a short mvhd past its box, in the moov.
fn mp4_boxes(t: &mut Tags, buf: &[u8], from: usize, to: usize, depth: u32) {
    let len = to - from;
    let p = &buf[from..to];
    let at = |i: usize| buf.get(from + i).copied().unwrap_or(0);
    let mut pos = 0usize;
    while pos + 8 <= len && depth < 8 {
        let mut size = be32(p, pos) as u64;
        let mut header = 8usize;
        if size == 1 && pos + 16 <= len {
            size = be64(p, pos + 8);
            header = 16;
        } else if size == 0 {
            size = (len - pos) as u64;
        }
        if size < header as u64 || size > (len - pos) as u64 {
            break;
        }
        let size = size as usize;
        let kind = &p[pos + 4..pos + 8];
        let body = pos + header;
        let blen = size - header;
        let b = &p[body..body + blen];
        if kind == b"mvhd" && blen >= 20 {
            let v1 = b[0] == 1;
            // A version 1 header shorter than 24 bytes: C read the scale past the box
            let word = |i: usize| u32::from_be_bytes([at(body + i), at(body + i + 1), at(body + i + 2), at(body + i + 3)]);
            let scale = if v1 { word(20) } else { be32(b, 12) };
            let dur = if v1 { if blen >= 32 { be64(b, 24) } else { 0 } } else { be32(b, 16) as u64 };
            if scale > 0 {
                t.duration = dur as f64 / scale as f64;
            }
        } else if kind == b"tkhd" && blen >= 84 {
            let off = if b[0] == 1 { 88 } else { 76 };
            if off + 8 <= blen {
                let w = be32(b, off) >> 16;
                let h = be32(b, off + 4) >> 16;
                if w > 0 && h > 0 && t.width == 0 {
                    t.width = w;
                    t.height = h;
                }
            }
        } else if kind == b"stsd" && blen >= 16 {
            let fmt = &b[12..16];
            let codec: Option<&[u8]> = match fmt {
                b"mp4a" => Some(b"AAC"),
                b"alac" => Some(b"ALAC"),
                b"avc1" | b"avc3" => Some(b"H.264"),
                b"hvc1" | b"hev1" => Some(b"H.265"),
                b"av01" => Some(b"AV1"),
                b"vp09" => Some(b"VP9"),
                b"Opus" => Some(b"Opus"),
                _ => None,
            };
            if let Some(codec) = codec {
                match &mut t.codec {
                    None => t.codec = Some(codec.to_vec()),
                    Some(c) if find_bytes(c, codec).is_none() => {
                        c.extend_from_slice(b" / ");
                        c.extend_from_slice(codec);
                    }
                    Some(_) => {}
                }
            }
            // Audio sample entry: channels and rate
            if (fmt == b"mp4a" || fmt == b"alac") && blen >= 44 {
                let e = 32;
                t.channels = ((b[e] as u32) << 8) | b[e + 1] as u32;
                t.bits_per_sample = ((b[e + 2] as u32) << 8) | b[e + 3] as u32;
                t.sample_rate = be32(b, e + 8) >> 16;
            }
        } else if kind == b"ilst" {
            mp4_ilst(t, b);
        } else if kind == b"meta" && blen > 4 {
            // iTunes: a full box (version and flags, then hdlr); QuickTime: hdlr first
            let full = blen >= 12 && &b[8..12] == b"hdlr";
            let skip = if full { 4 } else { 0 };
            mp4_boxes(t, buf, from + body + skip, from + body + blen, depth + 1);
        } else if matches!(kind, b"trak" | b"mdia" | b"minf" | b"stbl" | b"udta" | b"moov") {
            mp4_boxes(t, buf, from + body, from + body + blen, depth + 1);
        }
        pos += size;
    }
}

/// Find the moov box in the file (it may follow a large mdat) and parse it
fn parse_mp4(t: &mut Tags, f: &mut std::fs::File, size: i64) {
    let mut pos: i64 = 0;
    while pos + 8 <= size {
        let Some(h) = read_at(f, pos as u64, 8) else {
            return;
        };
        let mut bsize = be32(&h, 0) as u64;
        let mut header = 8usize;
        if bsize == 1 {
            let Some(h2) = read_at(f, pos as u64 + 8, 8) else {
                return;
            };
            bsize = be64(&h2, 0);
            header = 16;
        } else if bsize == 0 {
            bsize = (size - pos) as u64;
        }
        if bsize < header as u64 {
            return;
        }
        if &h[4..8] == b"moov" {
            if bsize > MAX_MOOV {
                return;
            }
            if let Some(moov) = read_at(f, (pos + header as i64) as u64, bsize as usize - header) {
                mp4_boxes(t, &moov, 0, moov.len(), 0);
            }
            return;
        }
        // C added the size as a gint64: past 2^63 it went backwards and
        // could loop for ever
        if bsize > i64::MAX as u64 {
            return;
        }
        pos = pos.saturating_add(bsize as i64);
    }
}

// --- WAVE ---

fn parse_wave(t: &mut Tags, d: &[u8]) {
    let len = d.len();
    let mut pos = 12usize;
    let mut byte_rate = 0u32;
    while pos + 8 <= len {
        let csize = le32(d, pos + 4);
        let c = pos + 8;
        if &d[pos..pos + 4] == b"fmt " && csize >= 16 && pos + 8 + 16 <= len {
            let fmt = d[c] as u32 | ((d[c + 1] as u32) << 8);
            t.codec = Some(
                match fmt {
                    1 | 0xFFFE => &b"PCM"[..],
                    3 => b"PCM (float)",
                    0x55 => b"MP3",
                    _ => b"WAVE",
                }
                .to_vec(),
            );
            t.channels = d[c + 2] as u32 | ((d[c + 3] as u32) << 8);
            t.sample_rate = le32(d, c + 4);
            byte_rate = le32(d, c + 8);
            t.bits_per_sample = d[c + 14] as u32 | ((d[c + 15] as u32) << 8);
            t.bitrate = byte_rate.wrapping_mul(8) / 1000;
        } else if &d[pos..pos + 4] == b"data" {
            if byte_rate > 0 {
                t.duration = csize as f64 / byte_rate as f64;
            }
            return;
        }
        pos += 8 + csize as usize + (csize & 1) as usize;
    }
}

fn read_tags(path: &std::path::Path) -> Option<Tags> {
    let mut f = std::fs::File::open(path).ok()?;
    let size = std::fs::metadata(path).map_or(0, |m| m.len() as i64);
    let mut d = read_up_to(&mut f, HEAD_BYTES);
    let mut t = Tags::default();
    let len = d.len();
    if len >= 10 && &d[..3] == b"ID3" {
        let tag = 10 + syncsafe(&d, 6) as usize;
        if tag > len && tag <= MAX_TAG_BYTES && tag as i64 <= size {
            let more = read_up_to(&mut f, tag + 65536 - len);
            d.extend_from_slice(&more);
        }
        let len = d.len();
        parse_id3v2(&mut t, &d);
        let at = tag.min(len - 4);
        if &d[at..at + 4] == b"fLaC" {
            // C read past the data when the tag announced more than it held
            parse_flac(&mut t, &d[tag.min(len)..]);
        } else {
            parse_mpeg_audio(&mut t, &d, tag.min(len), size);
        }
    } else if len >= 4 && &d[..4] == b"fLaC" {
        parse_flac(&mut t, &d);
    } else if len >= 4 && &d[..4] == b"OggS" {
        parse_ogg(&mut t, &d, path, size);
    } else if len >= 12 && &d[4..8] == b"ftyp" {
        parse_mp4(&mut t, &mut f, size);
    } else if len >= 12 && &d[..4] == b"RIFF" && &d[8..12] == b"WAVE" {
        parse_wave(&mut t, &d);
    } else if len >= 2 && d[0] == 0xFF && (d[1] & 0xE0) == 0xE0 {
        parse_mpeg_audio(&mut t, &d, 0, size);
    }
    // ID3v1 at the end of MP3 files without (complete) ID3v2 tags
    if t.title.is_none() && size >= 128 {
        if let Some(tag) = read_at(&mut f, (size - 128) as u64, 128) {
            parse_id3v1(&mut t, &tag);
        }
    }
    if t.codec.is_none() && t.title.is_none() && t.cover.is_none() && t.duration == 0.0 {
        return None;
    }
    Some(t)
}

fn c_field(v: &Option<Vec<u8>>) -> *mut c_char {
    v.as_ref().map_or(null_mut(), |v| glib::strdup(glib::until_nul(v)))
}

/// # Safety
/// `path` is a C string.
#[no_mangle]
pub unsafe extern "C" fn media_tags_read_file(path: *const c_char) -> *mut MediaTags {
    let Some(path) = glib::cstr(path) else {
        return null_mut();
    };
    let Some(t) = read_tags(&glib::path_from_bytes(path)) else {
        return null_mut();
    };
    let cover = t.cover.as_ref().map_or(null_mut(), |c| g_bytes_new(c.as_ptr().cast(), c.len()));
    Box::into_raw(Box::new(MediaTags {
        title: c_field(&t.title),
        artist: c_field(&t.artist),
        album: c_field(&t.album),
        album_artist: c_field(&t.album_artist),
        year: c_field(&t.year),
        track: c_field(&t.track),
        genre: c_field(&t.genre),
        comment: c_field(&t.comment),
        cover,
        codec: c_field(&t.codec),
        sample_rate: t.sample_rate,
        channels: t.channels,
        bits_per_sample: t.bits_per_sample,
        bitrate: t.bitrate,
        duration: t.duration,
        width: t.width,
        height: t.height,
    }))
}

/// # Safety
/// `tags` is NULL or from media_tags_read_file().
#[no_mangle]
pub unsafe extern "C" fn media_tags_free(tags: *mut MediaTags) {
    if tags.is_null() {
        return;
    }
    let t = Box::from_raw(tags);
    for s in [t.title, t.artist, t.album, t.album_artist, t.year, t.track, t.genre, t.comment, t.codec] {
        glib::g_free(s.cast());
    }
    if !t.cover.is_null() {
        g_bytes_unref(t.cover);
    }
}

fn format_duration(seconds: f64) -> String {
    let s = glib::c_i64_of(seconds + 0.5);
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, ((s / 60) % 60) as i32, (s % 60) as i32)
    } else {
        format!("{}:{:02}", (s / 60) as i32, (s % 60) as i32)
    }
}

/// "3:45", "1:02:03"
#[no_mangle]
pub extern "C" fn media_tags_format_duration(seconds: f64) -> *mut c_char {
    glib::strdup(format_duration(seconds).as_bytes())
}

/// # Safety
/// `tags` is a MediaTags.
#[no_mangle]
pub unsafe extern "C" fn media_tags_technical_line(tags: *const MediaTags) -> *mut c_char {
    let t = &*tags;
    let codec = glib::cstr(t.codec);
    let mut s = codec.unwrap_or_default().to_vec();
    let sep = |s: &mut Vec<u8>| {
        if !s.is_empty() {
            s.extend_from_slice(" · ".as_bytes());
        }
    };
    if t.width > 0 {
        sep(&mut s);
        s.extend_from_slice(format!("{} × {}", t.width, t.height).as_bytes());
    }
    if t.bitrate > 0 {
        sep(&mut s);
        s.extend_from_slice(format!("{} kbit/s", t.bitrate).as_bytes());
    }
    if t.sample_rate > 0 {
        sep(&mut s);
        if t.sample_rate % 1000 == 0 {
            s.extend_from_slice(format!("{} kHz", t.sample_rate / 1000).as_bytes());
        } else {
            // %.1f as printf writes it (the locale's decimal separator)
            let text = glib::take(glib::g_strdup_printf(c"%.1f kHz".as_ptr(), t.sample_rate as f64 / 1000.0)).unwrap_or_default();
            s.extend_from_slice(&text);
        }
    }
    let lossless = codec.is_some_and(|c| c == b"FLAC" || c.starts_with(b"PCM") || c == b"ALAC");
    if t.bits_per_sample > 0 && lossless {
        sep(&mut s);
        s.extend_from_slice(format!("{}-bit", t.bits_per_sample).as_bytes());
    }
    if t.channels > 0 {
        sep(&mut s);
        s.extend_from_slice(match t.channels {
            1 => b"mono".as_slice(),
            2 => b"stereo",
            _ => b"",
        });
        if t.channels > 2 {
            s.extend_from_slice(format!("{} channels", t.channels).as_bytes());
        }
    }
    if t.duration > 0.0 {
        sep(&mut s);
        s.extend_from_slice(format_duration(t.duration).as_bytes());
    }
    glib::strdup(&s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(format_duration(225.0), "3:45");
        assert_eq!(format_duration(3723.0), "1:02:03");
        assert_eq!(format_duration(-5.0), "0:-4");
    }

    #[test]
    fn fields() {
        let mut f = None;
        set_field(&mut f, Some(b"  x ".to_vec()));
        set_field(&mut f, Some(b"y".to_vec()));
        assert_eq!(f.as_deref(), Some(&b"x"[..]));
    }
}
