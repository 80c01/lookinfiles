//! Minimal GIF writer for the suites (palette of 4 colours, literal LZW
//! codes): what tests/gif_writer.h was

pub const PALETTE: [u8; 4 * 3] = [
    0, 0, 0, // 0 black
    255, 0, 0, // 1 red
    0, 255, 0, // 2 green
    0, 0, 255, // 3 blue
];

struct BitWriter {
    bits: u32,
    nbits: u32,
    block: Vec<u8>,
}

fn put_code(w: &mut BitWriter, code: u32, size: u32) {
    w.bits |= code << w.nbits;
    w.nbits += size;
    while w.nbits >= 8 {
        w.block.push((w.bits & 0xFF) as u8);
        w.bits >>= 8;
        w.nbits -= 8;
    }
}

/// LZW stream of indices using literal codes only, mirroring the decoder's
/// table growth so the code size stays in step
fn lzw_literals(idx: &[u8], min_size: u32) -> Vec<u8> {
    let mut w = BitWriter { bits: 0, nbits: 0, block: Vec::new() };
    let clear = 1u32 << min_size;
    let mut size = min_size + 1;
    let mut next = clear + 2;
    let mut have_old = false;
    put_code(&mut w, clear, size);
    for &i in idx {
        if next >= 4000 {
            put_code(&mut w, clear, size);
            size = min_size + 1;
            next = clear + 2;
            have_old = false;
        }
        put_code(&mut w, i as u32, size);
        if have_old && next < 4096 {
            next += 1;
            if next == (1u32 << size) && size < 12 {
                size += 1;
            }
        }
        have_old = true;
    }
    put_code(&mut w, clear + 1, size);
    if w.nbits > 0 {
        w.block.push(w.bits as u8);
    }
    w.block
}

pub fn put_u16(a: &mut Vec<u8>, v: u32) {
    a.push((v & 0xFF) as u8);
    a.push((v >> 8) as u8);
}

pub fn put_byte(a: &mut Vec<u8>, v: u32) {
    a.push(v as u8);
}

pub fn gif_begin(width: u32, height: u32, loops: i32) -> Vec<u8> {
    let mut a = Vec::new();
    a.extend_from_slice(b"GIF89a");
    put_u16(&mut a, width);
    put_u16(&mut a, height);
    put_byte(&mut a, 0x80 | 0x01); // global table of 4 colours
    put_byte(&mut a, 0);
    put_byte(&mut a, 0);
    a.extend_from_slice(&PALETTE);
    if loops >= 0 {
        put_byte(&mut a, 0x21);
        put_byte(&mut a, 0xFF);
        put_byte(&mut a, 11);
        a.extend_from_slice(b"NETSCAPE2.0");
        put_byte(&mut a, 3);
        put_byte(&mut a, 1);
        put_u16(&mut a, loops as u32);
        put_byte(&mut a, 0);
    }
    a
}

/// One frame: Graphic Control Extension + image of w x h indices at x, y
#[allow(clippy::too_many_arguments)]
pub fn gif_frame(
    a: &mut Vec<u8>,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    idx: &[u8],
    dispose: u32,
    transparent: i32,
    delay_cs: u32,
) {
    put_byte(a, 0x21);
    put_byte(a, 0xF9);
    put_byte(a, 4);
    put_byte(a, (dispose << 2) | if transparent >= 0 { 1 } else { 0 });
    put_u16(a, delay_cs);
    put_byte(a, if transparent >= 0 { transparent as u32 } else { 0 });
    put_byte(a, 0);

    put_byte(a, 0x2C);
    put_u16(a, x);
    put_u16(a, y);
    put_u16(a, w);
    put_u16(a, h);
    put_byte(a, 0);
    put_byte(a, 2); // minimum code size
    let lzw = lzw_literals(&idx[..(w * h) as usize], 2);
    for chunk in lzw.chunks(255) {
        put_byte(a, chunk.len() as u32);
        a.extend_from_slice(chunk);
    }
    put_byte(a, 0);
}

/// The GIF written: its bytes (the trailer appended)
pub fn gif_finish(mut a: Vec<u8>) -> Vec<u8> {
    put_byte(&mut a, 0x3B);
    a
}
