//! gif_decoder: LZW, composition, disposal, loops (the C test's paths were
//! /gif/<case>).

use crate::support::gif_writer::{gif_begin, gif_frame, put_byte, PALETTE};
use crate::support::{owned, Suite};
use lookin::media::gif_decoder::*;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "gif_decoder",
    display: false,
    cases: &[
        ("not_a_gif", not_a_gif),
        ("single_frame", single_frame),
        ("long_stream", long_stream),
        ("disposal", disposal),
        ("clipping", clipping),
        ("truncated", truncated),
        ("garbage", garbage),
        ("imagemagick_fixture", imagemagick_fixture),
    ],
    ..Suite::BASE
};

fn bytes_of(data: &[u8]) -> *mut glib::ffi::GBytes {
    // SAFETY: a copy of data
    unsafe { glib::ffi::g_bytes_new(data.as_ptr().cast(), data.len()) }
}

fn decoder(data: &[u8], err: *mut *mut glib::ffi::GError) -> *mut GifDecoder {
    let bytes = bytes_of(data);
    // SAFETY: a GBytes (the decoder keeps its own reference), NULL or an
    // error location
    unsafe {
        let gif = gif_decoder_new(bytes.cast(), err.cast());
        glib::ffi::g_bytes_unref(bytes);
        gif
    }
}

fn gif_end(mut a: Vec<u8>) -> *mut GifDecoder {
    put_byte(&mut a, 0x3B);
    let mut err: *mut glib::ffi::GError = null_mut();
    let gif = decoder(&a, &mut err);
    assert!(err.is_null());
    assert!(!gif.is_null());
    gif
}

fn width(gif: *mut GifDecoder) -> i32 {
    // SAFETY: a live decoder
    unsafe { gif_decoder_get_width(gif) }
}

fn height(gif: *mut GifDecoder) -> i32 {
    // SAFETY: a live decoder
    unsafe { gif_decoder_get_height(gif) }
}

fn frame_count(gif: *mut GifDecoder) -> u32 {
    // SAFETY: a live decoder
    unsafe { gif_decoder_get_frame_count(gif) }
}

fn play_count(gif: *mut GifDecoder) -> u32 {
    // SAFETY: a live decoder
    unsafe { gif_decoder_get_play_count(gif) }
}

fn next(gif: *mut GifDecoder, delay: Option<&mut u32>) -> bool {
    // SAFETY: a live decoder, NULL or a delay to fill
    unsafe { gif_decoder_next_frame(gif, delay.map_or(null_mut(), |d| d as *mut u32)) != 0 }
}

fn free(gif: *mut GifDecoder) {
    // SAFETY: a decoder of gif_decoder_new()
    unsafe { gif_decoder_free(gif) };
}

fn canvas(gif: *mut GifDecoder) -> &'static [u8] {
    let n = (width(gif) * height(gif) * 4) as usize;
    // SAFETY: the RGBA canvas of a live decoder, width x height pixels
    unsafe { std::slice::from_raw_parts(gif_decoder_get_canvas(gif), n) }
}

/// Colour index drawn at x, y: 0..3, or -1 if transparent
fn pixel_at(gif: *mut GifDecoder, x: i32, y: i32) -> i32 {
    let at = ((y * width(gif) + x) * 4) as usize;
    let p = &canvas(gif)[at..at + 4];
    if p[3] == 0 {
        return -1;
    }
    assert_eq!(p[3], 255);
    for i in 0..4 {
        if p[..3] == PALETTE[i * 3..i * 3 + 3] {
            return i as i32;
        }
    }
    unreachable!();
}

// --- Tests ---

fn not_a_gif() {
    let mut err: *mut glib::ffi::GError = null_mut();
    assert!(decoder(b"\x89PNG\r\n\x1a\nxxxxxxxxxx", &mut err).is_null());
    assert!(!err.is_null());
    // SAFETY: the error set above
    unsafe { glib::ffi::g_clear_error(&mut err) };

    // Zero-sized canvas
    assert!(decoder(b"GIF89a\0\0\0\0\0\0\0;", &mut err).is_null());
    // SAFETY: NULL or the error set
    unsafe { glib::ffi::g_clear_error(&mut err) };
}

fn single_frame() {
    let idx: [u8; 6] = [0, 1, 2, 3, 2, 1];
    let mut a = gif_begin(3, 2, -1);
    gif_frame(&mut a, 0, 0, 3, 2, &idx, 0, -1, 0);
    let gif = gif_end(a);
    assert_eq!(width(gif), 3);
    assert_eq!(height(gif), 2);
    assert_eq!(frame_count(gif), 1);
    assert_eq!(play_count(gif), 1);
    let mut delay = 0;
    assert!(next(gif, Some(&mut delay)));
    assert_eq!(delay, 100); // 0 cs is shown 100 ms
    for i in 0..6 {
        assert_eq!(pixel_at(gif, i % 3, i / 3), idx[i as usize] as i32);
    }
    assert!(!next(gif, Some(&mut delay)));
    assert!(!next(gif, Some(&mut delay)));
    free(gif);
}

/// Large frame: the code size grows to 12 bits and the table is cleared
fn long_stream() {
    let (w, h) = (100u32, 90u32);
    let idx: Vec<u8> = (0..w * h).map(|i| ((i * 7 + i / 13) % 4) as u8).collect();
    let mut a = gif_begin(w, h, -1);
    gif_frame(&mut a, 0, 0, w, h, &idx, 0, -1, 4);
    let gif = gif_end(a);
    let mut delay = 0;
    assert!(next(gif, Some(&mut delay)));
    assert_eq!(delay, 40);
    for i in 0..w * h {
        assert_eq!(pixel_at(gif, (i % w) as i32, (i / w) as i32), idx[i as usize] as i32);
    }
    free(gif);
}

/// Disposal methods and transparency over a 4 x 1 canvas
fn disposal() {
    let full: [u8; 4] = [1, 1, 1, 1]; // red everywhere
    let two_green: [u8; 2] = [2, 2];
    let blue_hole: [u8; 2] = [3, 0]; // 0 is transparent in that frame
    let mut a = gif_begin(4, 1, 0);
    gif_frame(&mut a, 0, 0, 4, 1, &full, 1, -1, 5); // keep
    gif_frame(&mut a, 1, 0, 2, 1, &two_green, 3, -1, 5); // then restore previous
    gif_frame(&mut a, 2, 0, 2, 1, &blue_hole, 2, 0, 5); // then clear its area
    gif_frame(&mut a, 0, 0, 1, 1, &two_green, 0, -1, 5);
    let gif = gif_end(a);
    assert_eq!(frame_count(gif), 4);
    assert_eq!(play_count(gif), 0); // forever

    assert!(next(gif, None));
    for x in 0..4 {
        assert_eq!(pixel_at(gif, x, 0), 1);
    }
    assert!(next(gif, None));
    let f2 = [1, 2, 2, 1];
    for x in 0..4 {
        assert_eq!(pixel_at(gif, x, 0), f2[x as usize]);
    }
    // Frame 2 restored: red again, then blue at 2, transparent pixel keeps red
    assert!(next(gif, None));
    let f3 = [1, 1, 3, 1];
    for x in 0..4 {
        assert_eq!(pixel_at(gif, x, 0), f3[x as usize]);
    }
    // Frame 3's area cleared to transparent, green drawn at 0
    assert!(next(gif, None));
    let f4 = [2, 1, -1, -1];
    for x in 0..4 {
        assert_eq!(pixel_at(gif, x, 0), f4[x as usize]);
    }
    assert!(!next(gif, None));
    free(gif);
}

/// Frames partly outside the canvas are clipped
fn clipping() {
    let idx = [3u8; 9];
    let mut a = gif_begin(4, 4, 1);
    gif_frame(&mut a, 2, 2, 3, 3, &idx, 0, -1, 1);
    gif_frame(&mut a, 9, 9, 3, 3, &idx, 0, -1, 1);
    let gif = gif_end(a);
    assert_eq!(play_count(gif), 2);
    assert!(next(gif, None));
    for y in 0..4 {
        for x in 0..4 {
            assert_eq!(pixel_at(gif, x, y), if x >= 2 && y >= 2 { 3 } else { -1 });
        }
    }
    assert!(next(gif, None)); // fully outside: no change
    assert_eq!(pixel_at(gif, 3, 3), 3);
    free(gif);
}

/// Every truncation of a valid file decodes without reading past the end
fn truncated() {
    let idx: Vec<u8> = (0..64).map(|i| (i % 4) as u8).collect();
    let mut a = gif_begin(8, 8, 0);
    gif_frame(&mut a, 0, 0, 8, 8, &idx, 2, 1, 3);
    gif_frame(&mut a, 0, 0, 8, 8, &idx, 3, -1, 3);
    put_byte(&mut a, 0x3B);
    for len in 0..a.len() {
        // A copy of exactly len bytes, so overreads show under valgrind / ASan
        let gif = decoder(&a[..len], null_mut());
        if !gif.is_null() {
            let mut frames = 0;
            while next(gif, None) {
                frames += 1;
            }
            assert!(frames <= 2);
            free(gif);
        }
    }
}

/// Garbage after a valid header never crashes
fn garbage() {
    // SAFETY: a GRand freed at the end (the C's sequence: seed 42)
    let rand = unsafe { glib::ffi::g_rand_new_with_seed(42) };
    let range = |a: i32, b: i32| {
        // SAFETY: the live GRand
        unsafe { glib::ffi::g_rand_int_range(rand, a, b) }
    };
    for _round in 0..300 {
        let mut a = gif_begin(16, 16, -1);
        let n = range(1, 400);
        for _ in 0..n {
            // Bias towards block introducers so frames get parsed
            let r = range(0, 10);
            put_byte(&mut a, if r == 0 { 0x2C } else if r == 1 { 0x21 } else { range(0, 256) as u32 });
        }
        let gif = decoder(&a, null_mut());
        assert!(!gif.is_null());
        let mut guard = 0;
        while next(gif, None) && guard < 1000 {
            guard += 1;
        }
        assert!(guard < 1000);
        free(gif);
    }
    // SAFETY: the GRand made above
    unsafe { glib::ffi::g_rand_free(rand) };
}

/// Compressed, interlaced, optimized (sub-rectangle and transparent) frames
/// written by ImageMagick, compared with its own coalesced frames:
/// magick layers.gif -coalesce rgba:-, transparent pixels zeroed, SHA-256
fn imagemagick_fixture() {
    const EXPECTED: [&str; 4] = [
        "a21a0ef154a6cff3a49af77efefe7c16b67efdc52f1e976d06f4e43aac1fcddb",
        "2c3c9762d25a6e8e2b79a572ca08782a28af0bc47eb4bcce4137ddcb73a87066",
        "77989910db5ee891dfde39081b0bb233c5148e4f9e0dd8269c47ebfce0c5dc73",
        "75613b18253362eac4d569b6b67f4ef20b20f1e793afb099077a0b276d78be58",
    ];
    let contents = std::fs::read("tests/fixtures/gif/layers.gif").unwrap();
    let gif = decoder(&contents, null_mut());
    assert!(!gif.is_null());
    assert_eq!(width(gif), 48);
    assert_eq!(height(gif), 32);
    assert_eq!(frame_count(gif), 4);
    assert_eq!(play_count(gif), 2); // -loop 2: one repeat stored
    for expected in EXPECTED {
        let mut delay = 0;
        assert!(next(gif, Some(&mut delay)));
        assert_eq!(delay, 70);
        let mut frame = canvas(gif).to_vec();
        for p in frame.chunks_mut(4) {
            if p[3] == 0 {
                p[..3].fill(0);
            }
        }
        // SAFETY: the frame bytes; the sum is g_malloc'd
        let sum = unsafe {
            owned(glib::ffi::g_compute_checksum_for_data(glib::ffi::G_CHECKSUM_SHA256, frame.as_ptr(), frame.len()))
        };
        assert_eq!(sum.as_deref(), Some(expected));
    }
    assert!(!next(gif, None));
    free(gif);
}
