//! GIF (87a / 89a) decoder: frames composed one at a time on an RGBA
//! canvas (src/media/gif_decoder.h)

use crate::gettext::tr;
use crate::glib::{self, cstring, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

/// Largest canvas accepted, in pixels
const MAX_PIXELS: u64 = 64 * 1024 * 1024;
const LZW_MAX_CODES: usize = 4096;
// GIOErrorEnum
const IO_ERROR_INVALID_DATA: c_int = 35;

// Disposal methods of the Graphic Control Extension
const DISPOSE_NONE: c_int = 0;
const DISPOSE_BACKGROUND: c_int = 2;
const DISPOSE_PREVIOUS: c_int = 3;

extern "C" {
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_ref(bytes: *mut c_void) -> *mut c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
}

/// GifDecoder (opaque to C)
pub struct GifDecoder {
    bytes: *mut c_void,
    data: *const u8,
    len: usize,
    width: c_int,
    height: c_int,
    global_colors: [u8; 256 * 3],
    /// 0: no global colour table
    global_count: c_uint,
    frame_count: c_uint,
    play_count: c_uint,
    /// Next block to read
    pos: usize,
    done: bool,
    /// RGBA, width * height
    canvas: Vec<u8>,
    /// Canvas before a "restore to previous" frame
    saved: Option<Vec<u8>>,
    /// Colour indices of the current frame
    indices: Vec<u8>,
    /// What the previous frame asked to do before the next one is drawn
    prev_dispose: c_int,
    prev: (c_int, c_int, c_int, c_int),
}

fn read_u16(d: &[u8], p: usize) -> c_uint {
    d[p] as c_uint | (d[p + 1] as c_uint) << 8
}

/// Position after a chain of data sub-blocks starting at pos (len if the
/// chain is truncated)
fn skip_sub_blocks(d: &[u8], mut pos: usize) -> usize {
    let len = d.len();
    while pos < len {
        let size = d[pos] as usize;
        pos += 1;
        if size == 0 {
            return pos;
        }
        if size > len - pos {
            return len;
        }
        pos += size;
    }
    len
}

/// Size of a colour table from a packed byte (bit 7: present, bits 0-2: size)
fn color_table_count(packed: u8) -> c_uint {
    if packed & 0x80 != 0 {
        2 << (packed & 0x07)
    } else {
        0
    }
}

impl GifDecoder {
    fn bytes(&self) -> &'static [u8] {
        // SAFETY: the data of the GBytes the decoder holds a reference to
        unsafe { std::slice::from_raw_parts(self.data, self.len) }
    }

    /// Application extension at pos (the byte after the 0xFF label): loop count
    fn read_application(&mut self, mut pos: usize) {
        let d = self.bytes();
        if pos + 12 > d.len() || d[pos] != 11 {
            return;
        }
        let id = &d[pos + 1..pos + 12];
        if id != b"NETSCAPE2.0" && id != b"ANIMEXTS1.0" {
            return;
        }
        pos += 12;
        if pos + 4 <= d.len() && d[pos] >= 3 && d[pos + 1] == 1 {
            let loops = read_u16(d, pos + 2);
            // The extension counts repeats after the first play; 0 = forever
            self.play_count = if loops == 0 { 0 } else { loops + 1 };
        }
    }

    /// Walk the blocks once: count the images, find the loop extension
    fn scan_blocks(&mut self, mut pos: usize) {
        let d = self.bytes();
        let len = d.len();
        while pos < len {
            let kind = d[pos];
            pos += 1;
            if kind == 0x21 {
                if pos >= len {
                    return;
                }
                let label = d[pos];
                pos += 1;
                if label == 0xFF {
                    self.read_application(pos);
                }
                pos = skip_sub_blocks(d, pos);
            } else if kind == 0x2C {
                if pos + 9 > len {
                    return;
                }
                let table = color_table_count(d[pos + 8]) as usize * 3;
                pos += 9;
                if table > len - pos {
                    return;
                }
                // LZW minimum code size
                pos += table + 1;
                if pos > len {
                    return;
                }
                self.frame_count += 1;
                pos = skip_sub_blocks(d, pos);
            } else {
                // Trailer (0x3B) or garbage
                return;
            }
        }
    }

    /// Clip a frame rectangle to the canvas; None if nothing is left
    fn clip(&self, x: c_int, y: c_int, w: c_int, h: c_int) -> Option<(c_int, c_int, c_int, c_int)> {
        let x1 = (x + w).min(self.width);
        let y1 = (y + h).min(self.height);
        if x >= self.width || y >= self.height || x1 <= x || y1 <= y {
            return None;
        }
        Some((x, y, x1 - x, y1 - y))
    }

    /// Apply what the previous frame asked to do with its area
    fn dispose_previous(&mut self) {
        let (x, y, w, h) = self.prev;
        if self.prev_dispose == DISPOSE_BACKGROUND {
            if let Some((x, y, w, h)) = self.clip(x, y, w, h) {
                // Background is transparent, as in browsers
                for row in y..y + h {
                    let start = (row as usize * self.width as usize + x as usize) * 4;
                    self.canvas[start..start + w as usize * 4].fill(0);
                }
            }
        } else if self.prev_dispose == DISPOSE_PREVIOUS {
            if let Some(saved) = &self.saved {
                self.canvas.copy_from_slice(saved);
            }
        }
        self.prev_dispose = DISPOSE_NONE;
    }

    /// Decode the image whose descriptor is at self.pos (after the 0x2C
    /// byte) and draw it. False if the data ends before the image.
    fn draw_image(&mut self, dispose: c_int, transparent: c_int) -> bool {
        let d = self.bytes();
        let len = d.len();
        let mut pos = self.pos;
        if pos + 9 > len {
            return false;
        }
        let fx = read_u16(d, pos) as c_int;
        let fy = read_u16(d, pos + 2) as c_int;
        let fw = read_u16(d, pos + 4) as c_int;
        let fh = read_u16(d, pos + 6) as c_int;
        let packed = d[pos + 8];
        let interlaced = packed & 0x40 != 0;
        pos += 9;
        let mut local_colors = [0u8; 256 * 3];
        let mut use_local = false;
        let mut count = self.global_count;
        let local_count = color_table_count(packed);
        if local_count > 0 {
            let table = local_count as usize * 3;
            if table > len - pos {
                return false;
            }
            local_colors[..table].copy_from_slice(&d[pos..pos + table]);
            pos += table;
            use_local = true;
            count = local_count;
        }
        if pos >= len {
            return false;
        }
        let min_size = d[pos] as c_uint;
        pos += 1;
        let lzw = collect_sub_blocks(d, &mut pos);
        self.pos = pos;
        // The previous frame's disposal, then save the canvas if this one
        // restores it afterwards
        self.dispose_previous();
        if dispose == DISPOSE_PREVIOUS {
            match &mut self.saved {
                Some(saved) => saved.copy_from_slice(&self.canvas),
                None => self.saved = Some(self.canvas.clone()),
            }
        }
        self.prev_dispose = dispose;
        self.prev = (fx, fy, fw, fh);
        // Frame pixels: decoded at full frame size, drawn clipped. The
        // index buffer holds the canvas size, larger frames are clipped at
        // decode.
        let frame_pixels = fw as usize * fh as usize;
        let wanted = frame_pixels.min(self.indices.len());
        let decoded = lzw_decode(&lzw, min_size, &mut self.indices[..wanted]);
        if fw == 0 {
            return true;
        }
        let colors: &[u8] = if use_local { &local_colors } else { &self.global_colors };
        let (width, height) = (self.width, self.height);
        let rows = (decoded / fw as usize) as c_int;
        for n in 0..rows {
            let row = if interlaced { interlaced_row(n, fh) } else { n };
            let cy = fy + row;
            if cy >= height {
                continue;
            }
            let src = &self.indices[n as usize * fw as usize..];
            let dst = cy as usize * width as usize * 4;
            for col in 0..fw {
                let cx = fx + col;
                if cx >= width {
                    break;
                }
                let idx = src[col as usize] as c_uint;
                if idx as c_int == transparent || idx >= count {
                    continue;
                }
                let px = dst + cx as usize * 4;
                let c = idx as usize * 3;
                self.canvas[px..px + 4].copy_from_slice(&[colors[c], colors[c + 1], colors[c + 2], 255]);
            }
        }
        true
    }

    fn next_frame(&mut self) -> Option<c_uint> {
        let d = self.bytes();
        let len = d.len();
        let mut dispose = DISPOSE_NONE;
        let mut transparent = -1;
        let mut delay: c_uint = 0;
        while !self.done && self.pos < len {
            let kind = d[self.pos];
            self.pos += 1;
            if kind == 0x21 {
                if self.pos >= len {
                    break;
                }
                let label = d[self.pos];
                self.pos += 1;
                let p = self.pos;
                if label == 0xF9 && p + 5 <= len && d[p] >= 4 {
                    let packed = d[p + 1];
                    dispose = ((packed >> 2) & 0x07) as c_int;
                    delay = read_u16(d, p + 2) * 10;
                    transparent = if packed & 0x01 != 0 { d[p + 4] as c_int } else { -1 };
                }
                self.pos = skip_sub_blocks(d, p);
            } else if kind == 0x2C {
                if !self.draw_image(dispose, transparent) {
                    break;
                }
                return Some(if delay <= 10 { 100 } else { delay });
            } else {
                // Trailer (0x3B) or garbage
                break;
            }
        }
        self.done = true;
        None
    }
}

/// The data sub-blocks at *pos in one buffer; *pos moves past them
fn collect_sub_blocks(d: &[u8], pos: &mut usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut p = *pos;
    while p < d.len() {
        let size = d[p] as usize;
        p += 1;
        if size == 0 {
            break;
        }
        let size = size.min(d.len() - p);
        out.extend_from_slice(&d[p..p + size]);
        p += size;
    }
    *pos = p;
    out
}

/// LZW decode of an image's data into out. Returns how many indices were
/// written (fewer on corrupt data).
fn lzw_decode(input: &[u8], min_size: c_uint, out: &mut [u8]) -> usize {
    if !(1..=11).contains(&min_size) {
        return 0;
    }
    let mut prefix = [0u16; LZW_MAX_CODES];
    let mut suffix = [0u8; LZW_MAX_CODES];
    let mut stack = [0u8; LZW_MAX_CODES + 1];
    let clear = 1usize << min_size;
    let eoi = clear + 1;
    let mut next = clear + 2;
    let mut size = min_size + 1;
    let mut old: Option<usize> = None;
    let mut first = 0u8;
    let (mut bits, mut nbits) = (0u32, 0u32);
    let (mut ip, mut op) = (0, 0);
    for (i, s) in suffix.iter_mut().enumerate().take(clear) {
        *s = i as u8;
    }
    while op < out.len() {
        while nbits < size && ip < input.len() {
            bits |= (input[ip] as u32) << nbits;
            ip += 1;
            nbits += 8;
        }
        if nbits < size {
            // Out of data
            break;
        }
        let code = (bits & ((1u32 << size) - 1)) as usize;
        bits >>= size;
        nbits -= size;
        if code == clear {
            size = min_size + 1;
            next = clear + 2;
            old = None;
            continue;
        }
        if code == eoi {
            break;
        }
        let Some(prev) = old else {
            if code >= clear {
                // The first code after a clear must be a literal
                break;
            }
            out[op] = code as u8;
            op += 1;
            first = code as u8;
            old = Some(code);
            continue;
        };
        if code > next || (code == next && next >= LZW_MAX_CODES) {
            // Invalid code
            break;
        }
        let mut sp = 0;
        let mut cur = code;
        if code == next {
            // KwKwK: string(old) + its first byte
            stack[sp] = first;
            sp += 1;
            cur = prev;
        }
        while cur >= clear {
            stack[sp] = suffix[cur];
            sp += 1;
            cur = prefix[cur] as usize;
        }
        first = cur as u8;
        stack[sp] = first;
        sp += 1;
        while sp > 0 && op < out.len() {
            sp -= 1;
            out[op] = stack[sp];
            op += 1;
        }
        if next < LZW_MAX_CODES {
            prefix[next] = prev as u16;
            suffix[next] = first;
            next += 1;
            if next == 1 << size && size < 12 {
                size += 1;
            }
        }
        old = Some(code);
    }
    op
}

/// Row of the image that the n-th decoded row goes to (interlaced order)
fn interlaced_row(mut n: c_int, height: c_int) -> c_int {
    const START: [c_int; 4] = [0, 4, 2, 1];
    const STEP: [c_int; 4] = [8, 8, 4, 2];
    for pass in 0..4 {
        let rows = if START[pass] < height { (height - START[pass] + STEP[pass] - 1) / STEP[pass] } else { 0 };
        if n < rows {
            return START[pass] + n * STEP[pass];
        }
        n -= rows;
    }
    height - 1
}

unsafe fn fail(error: *mut *mut c_void, message: &[u8]) -> *mut GifDecoder {
    g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, cstring(message).as_ptr());
    null_mut()
}

/// # Safety
/// `data` is a GBytes; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn gif_decoder_new(data: *mut c_void, error: *mut *mut c_void) -> *mut GifDecoder {
    if data.is_null() {
        glib::return_if_fail_warning(c"gif_decoder_new", c"data != NULL");
        return null_mut();
    }
    let mut len = 0;
    let p = g_bytes_get_data(data, &mut len) as *const u8;
    let d: &[u8] = if p.is_null() { &[] } else { std::slice::from_raw_parts(p, len) };
    if len < 13 || (&d[..6] != b"GIF87a" && &d[..6] != b"GIF89a") {
        return fail(error, tr("Not a GIF image").as_bytes());
    }
    let width = read_u16(d, 6) as c_int;
    let height = read_u16(d, 8) as c_int;
    if width <= 0 || height <= 0 || width as u64 * height as u64 > MAX_PIXELS {
        let msg = glib::g_strdup_printf(tr("Invalid GIF size %1$d x %2$d").as_ptr(), width, height);
        return fail(error, &glib::take(msg).unwrap_or_default());
    }
    let pixels = width as usize * height as usize;
    let mut gif = Box::new(GifDecoder {
        bytes: g_bytes_ref(data),
        data: p,
        len,
        width,
        height,
        global_colors: [0; 256 * 3],
        global_count: color_table_count(d[10]),
        frame_count: 0,
        play_count: 1,
        pos: 13,
        done: false,
        canvas: vec![0; pixels * 4],
        saved: None,
        indices: vec![0; pixels],
        prev_dispose: DISPOSE_NONE,
        prev: (0, 0, 0, 0),
    });
    let mut pos = 13;
    if gif.global_count > 0 {
        let table = gif.global_count as usize * 3;
        // Truncated: keep what is there, rest black
        let kept = table.min(len - pos);
        gif.global_colors[..kept].copy_from_slice(&d[pos..pos + kept]);
        pos += table;
    }
    gif.pos = pos;
    if pos < len {
        gif.scan_blocks(pos);
    } else {
        gif.done = true;
    }
    Box::into_raw(gif)
}

/// # Safety
/// `gif` is NULL or a decoder of gif_decoder_new().
#[no_mangle]
pub unsafe extern "C" fn gif_decoder_free(gif: *mut GifDecoder) {
    if gif.is_null() {
        return;
    }
    let gif = Box::from_raw(gif);
    g_bytes_unref(gif.bytes);
}

/// # Safety
/// `gif` is a decoder of gif_decoder_new().
#[no_mangle]
pub unsafe extern "C" fn gif_decoder_get_width(gif: *mut GifDecoder) -> c_int {
    (*gif).width
}

/// # Safety
/// `gif` is a decoder of gif_decoder_new().
#[no_mangle]
pub unsafe extern "C" fn gif_decoder_get_height(gif: *mut GifDecoder) -> c_int {
    (*gif).height
}

/// # Safety
/// `gif` is a decoder of gif_decoder_new().
#[no_mangle]
pub unsafe extern "C" fn gif_decoder_get_frame_count(gif: *mut GifDecoder) -> c_uint {
    (*gif).frame_count
}

/// # Safety
/// `gif` is a decoder of gif_decoder_new().
#[no_mangle]
pub unsafe extern "C" fn gif_decoder_get_play_count(gif: *mut GifDecoder) -> c_uint {
    (*gif).play_count
}

/// # Safety
/// `gif` is a decoder of gif_decoder_new().
#[no_mangle]
pub unsafe extern "C" fn gif_decoder_get_canvas(gif: *mut GifDecoder) -> *const u8 {
    (*gif).canvas.as_ptr()
}

/// # Safety
/// `gif` is a decoder of gif_decoder_new(); `delay_ms` NULL or a location.
#[no_mangle]
pub unsafe extern "C" fn gif_decoder_next_frame(gif: *mut GifDecoder, delay_ms: *mut c_uint) -> Gboolean {
    match (*gif).next_frame() {
        Some(delay) => {
            if !delay_ms.is_null() {
                *delay_ms = delay;
            }
            1
        }
        None => 0,
    }
}
