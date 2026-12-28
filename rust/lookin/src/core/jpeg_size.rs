//! Pictures whose size says that decoding them would fill the memory
//! (core/jpeg_size.rs)

#![forbid(unsafe_code)]

use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

/// Points of a progressive JPEG at most. All its coefficients are kept in
/// memory until its end, 3 to 6 bytes a point, however small it is shown and
/// however short its file
const MAX_PROGRESSIVE: u64 = 150_000_000;

/// Whether a JPEG is a progressive one of more points than are decoded
fn too_large(mut r: impl Read + Seek) -> Option<bool> {
    let mut two = [0u8; 2];
    r.read_exact(&mut two).ok()?;
    if two != [0xff, 0xd8] {
        return None;
    }
    loop {
        let mut byte = [0u8; 1];
        // A marker: 0xff, any number of times, then its kind
        r.read_exact(&mut byte).ok()?;
        while byte[0] != 0xff {
            r.read_exact(&mut byte).ok()?;
        }
        while byte[0] == 0xff {
            r.read_exact(&mut byte).ok()?;
        }
        match byte[0] {
            // Without a content
            0 | 1 | 0xd0..=0xd8 => continue,
            // The end, or the points: no size was found
            0xd9 | 0xda => return None,
            _ => {}
        }
        r.read_exact(&mut two).ok()?;
        let len = u16::from_be_bytes(two);
        if matches!(byte[0], 0xc2 | 0xc6 | 0xca | 0xce) {
            let mut frame = [0u8; 5];
            r.read_exact(&mut frame).ok()?;
            let side = |i: usize| u64::from(u16::from_be_bytes([frame[i], frame[i + 1]]));
            return Some(side(1) * side(3) > MAX_PROGRESSIVE);
        }
        if matches!(byte[0], 0xc0 | 0xc1 | 0xc3) {
            return Some(false);
        }
        r.seek(SeekFrom::Current(i64::from(len.saturating_sub(2)))).ok()?;
    }
}

/// Whether an encoded picture is a JPEG too large to be decoded
pub fn jpeg_too_large(data: &[u8]) -> bool {
    too_large(Cursor::new(data)).unwrap_or(false)
}

/// jpeg_too_large() of a file
pub fn jpeg_file_too_large(path: &Path) -> bool {
    std::fs::File::open(path).ok().and_then(|f| too_large(BufReader::new(f))).unwrap_or(false)
}
