//! webp_decoder: detection, frames, bad data.

use crate::support::Suite;
use lookin::media::webp_decoder::webp_is_webp;
#[cfg(have_webp)]
use lookin::media::webp_decoder::{
    webp_decoder_get_canvas, webp_decoder_get_frame_count, webp_decoder_get_height, webp_decoder_get_play_count,
    webp_decoder_get_width,
};
use lookin::media::webp_decoder::{webp_decoder_free, webp_decoder_new, webp_decoder_next_frame};

pub const SUITE: Suite = Suite {
    name: "webp_decoder",
    display: false,
    cases: &[
        ("detection", detection),
        #[cfg(have_webp)]
        ("frames", frames),
        ("bad_data", bad_data),
    ],
    ..Suite::BASE
};

/// Two 2x2 lossless frames, red then blue, 80 and 120 ms, played 3 times
static WEBP: [u8; 140] = [
    0x52, 0x49, 0x46, 0x46, 0x84, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x58,
    0x0a, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x41, 0x4e,
    0x49, 0x4d, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x41, 0x4e, 0x4d, 0x46,
    0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00,
    0x50, 0x00, 0x00, 0x02, 0x56, 0x50, 0x38, 0x4c, 0x0f, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x40, 0x00,
    0x00, 0x07, 0x10, 0xfd, 0x8f, 0xfe, 0x07, 0x22, 0xa2, 0xff, 0x01, 0x00, 0x41, 0x4e, 0x4d, 0x46,
    0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00,
    0x78, 0x00, 0x00, 0x00, 0x56, 0x50, 0x38, 0x4c, 0x0f, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x40, 0x00,
    0x00, 0x07, 0x10, 0xd1, 0xff, 0xfe, 0x07, 0x22, 0xa2, 0xff, 0x01, 0x00,
];

fn is_webp(data: &[u8]) -> bool {
    // SAFETY: data holds len bytes
    unsafe { webp_is_webp(data.as_ptr(), data.len()) != 0 }
}

fn detection() {
    assert!(is_webp(&WEBP));
    assert!(!is_webp(&WEBP[..11]));
    assert!(!is_webp(b"RIFF....WAVE"));
}

#[cfg(have_webp)]
fn frames() {
    // SAFETY: a static buffer; the decoder takes its own reference of the
    // bytes, freed at the end
    unsafe {
        let bytes = glib::ffi::g_bytes_new_static(WEBP.as_ptr().cast(), WEBP.len());
        let webp = webp_decoder_new(bytes.cast());
        glib::ffi::g_bytes_unref(bytes);
        assert!(!webp.is_null());
        assert_eq!(webp_decoder_get_width(webp), 2);
        assert_eq!(webp_decoder_get_height(webp), 2);
        assert_eq!(webp_decoder_get_frame_count(webp), 2);
        assert_eq!(webp_decoder_get_play_count(webp), 3);
        let mut delay = 0u32;
        assert!(webp_decoder_next_frame(webp, &mut delay) != 0);
        assert_eq!(delay, 80);
        assert_eq!(*webp_decoder_get_canvas(webp), 255);
        assert_eq!(*webp_decoder_get_canvas(webp).add(2), 0);
        assert!(webp_decoder_next_frame(webp, &mut delay) != 0);
        assert_eq!(delay, 120);
        assert_eq!(*webp_decoder_get_canvas(webp), 0);
        assert_eq!(*webp_decoder_get_canvas(webp).add(2), 255);
        assert!(webp_decoder_next_frame(webp, &mut delay) == 0);
        webp_decoder_free(webp);
    }
}

fn bad_data() {
    for len in 0..WEBP.len() {
        // truncated: no crash
        // SAFETY: as frames(); the decoder may be NULL
        unsafe {
            let bytes = glib::ffi::g_bytes_new(WEBP.as_ptr().cast(), len);
            let webp = webp_decoder_new(bytes.cast());
            glib::ffi::g_bytes_unref(bytes);
            while !webp.is_null() && webp_decoder_next_frame(webp, std::ptr::null_mut()) != 0 {}
            webp_decoder_free(webp);
        }
    }
}
