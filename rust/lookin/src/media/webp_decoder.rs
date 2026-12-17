//! WebP frames through libwebpdemux (src/media/webp_decoder.h): still and
//! animated pictures, as RGBA canvases. Without WebP (`have_webp`) no file
//! is decoded.

use crate::glib::Gboolean;


/// RIFF....WEBP
fn is_webp(head: &[u8]) -> bool {
    head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP"
}

/// # Safety
/// `head` holds `len` bytes (or is NULL with 0).
#[no_mangle]
pub unsafe extern "C" fn webp_is_webp(head: *const u8, len: usize) -> Gboolean {
    (len >= 12 && !head.is_null() && is_webp(std::slice::from_raw_parts(head, len))) as Gboolean
}

#[cfg(have_webp)]
mod decoder {
    use super::is_webp;
    use crate::glib::Gboolean;
    use std::ffi::{c_int, c_uint, c_void};
    use std::ptr::null_mut;

    /// WEBP_MAX_PIXELS (webp_decoder.h)
    const MAX_PIXELS: u64 = 64 * 1024 * 1024;

    /// WEBP_DEMUX_ABI_VERSION of webp/demux.h 1.x: the library refuses only
    /// another major version
    const DEMUX_ABI_VERSION: c_int = 0x0107;

    #[repr(C)]
    struct AnimDecoder {
        _private: [u8; 0],
    }

    /// WebPData (webp/mux_types.h)
    #[repr(C)]
    struct WebpData {
        bytes: *const u8,
        size: usize,
    }

    /// WebPAnimInfo (webp/demux.h)
    #[repr(C)]
    #[derive(Default)]
    struct AnimInfo {
        canvas_width: u32,
        canvas_height: u32,
        loop_count: u32,
        bgcolor: u32,
        frame_count: u32,
        pad: [u32; 4],
    }

    extern "C" {
        fn WebPGetInfo(data: *const u8, size: usize, width: *mut c_int, height: *mut c_int) -> c_int;
        fn WebPAnimDecoderNewInternal(data: *const WebpData, options: *const c_void, version: c_int) -> *mut AnimDecoder;
        fn WebPAnimDecoderGetInfo(dec: *const AnimDecoder, info: *mut AnimInfo) -> c_int;
        fn WebPAnimDecoderHasMoreFrames(dec: *const AnimDecoder) -> c_int;
        fn WebPAnimDecoderGetNext(dec: *mut AnimDecoder, buf: *mut *mut u8, timestamp: *mut c_int) -> c_int;
        fn WebPAnimDecoderDelete(dec: *mut AnimDecoder);

        fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
        fn g_bytes_ref(bytes: *mut c_void) -> *mut c_void;
        fn g_bytes_unref(bytes: *mut c_void);
    }

    /// WebpDecoder (opaque to C): the decoder reads the bytes it keeps
    pub struct WebpDecoder {
        data: *mut c_void,
        anim: *mut AnimDecoder,
        info: AnimInfo,
        canvas: *const u8, // owned by anim
        shown_until: c_int, // end of the last frame, ms
    }

    impl Drop for WebpDecoder {
        fn drop(&mut self) {
            // SAFETY: the decoder and a reference of the bytes, freed once
            unsafe {
                WebPAnimDecoderDelete(self.anim);
                g_bytes_unref(self.data);
            }
        }
    }

    #[no_mangle]
    pub unsafe extern "C" fn webp_decoder_new(data: *mut c_void) -> *mut WebpDecoder {
        let mut len = 0usize;
        let bytes = g_bytes_get_data(data, &mut len).cast::<u8>();
        let (mut w, mut h) = (0, 0);
        if bytes.is_null()
            || !is_webp(std::slice::from_raw_parts(bytes, len))
            || WebPGetInfo(bytes, len, &mut w, &mut h) == 0
            || w <= 0
            || h <= 0
            || w as u64 * h as u64 > MAX_PIXELS
        {
            return null_mut();
        }
        let input = WebpData { bytes, size: len };
        let anim = WebPAnimDecoderNewInternal(&input, std::ptr::null(), DEMUX_ABI_VERSION);
        if anim.is_null() {
            return null_mut();
        }
        let mut webp = Box::new(WebpDecoder { data: g_bytes_ref(data), anim, info: AnimInfo::default(), canvas: std::ptr::null(), shown_until: 0 });
        if WebPAnimDecoderGetInfo(anim, &mut webp.info) == 0 || webp.info.canvas_width == 0 || webp.info.canvas_height == 0 {
            return null_mut();
        }
        Box::into_raw(webp)
    }

    #[no_mangle]
    pub unsafe extern "C" fn webp_decoder_free(webp: *mut WebpDecoder) {
        if !webp.is_null() {
            drop(Box::from_raw(webp));
        }
    }

    #[no_mangle]
    pub unsafe extern "C" fn webp_decoder_get_width(webp: *mut WebpDecoder) -> c_int {
        webp.as_ref().map_or(0, |w| w.info.canvas_width as c_int)
    }

    #[no_mangle]
    pub unsafe extern "C" fn webp_decoder_get_height(webp: *mut WebpDecoder) -> c_int {
        webp.as_ref().map_or(0, |w| w.info.canvas_height as c_int)
    }

    #[no_mangle]
    pub unsafe extern "C" fn webp_decoder_get_frame_count(webp: *mut WebpDecoder) -> c_uint {
        webp.as_ref().map_or(0, |w| w.info.frame_count)
    }

    #[no_mangle]
    pub unsafe extern "C" fn webp_decoder_get_play_count(webp: *mut WebpDecoder) -> c_uint {
        webp.as_ref().map_or(0, |w| w.info.loop_count)
    }

    #[no_mangle]
    pub unsafe extern "C" fn webp_decoder_next_frame(webp: *mut WebpDecoder, delay_ms: *mut c_uint) -> Gboolean {
        let Some(webp) = webp.as_mut() else { return 0 };
        let mut canvas = null_mut();
        let mut until = 0;
        if WebPAnimDecoderHasMoreFrames(webp.anim) == 0 || WebPAnimDecoderGetNext(webp.anim, &mut canvas, &mut until) == 0 {
            return 0;
        }
        webp.canvas = canvas;
        let delay = until.wrapping_sub(webp.shown_until);
        webp.shown_until = until;
        if !delay_ms.is_null() {
            *delay_ms = if delay <= 10 { 100 } else { delay as c_uint };
        }
        1
    }

    #[no_mangle]
    pub unsafe extern "C" fn webp_decoder_get_canvas(webp: *mut WebpDecoder) -> *const u8 {
        webp.as_ref().map_or(std::ptr::null(), |w| w.canvas)
    }
}

/// Without WebP: no decoder, every getter 0
#[cfg(not(have_webp))]
mod decoder {
    use crate::glib::Gboolean;
    use std::ffi::{c_int, c_uint, c_void};

    /// WebpDecoder: never made without WebP
    pub enum WebpDecoder {}

    #[no_mangle]
    pub extern "C" fn webp_decoder_new(_data: *mut c_void) -> *mut WebpDecoder {
        std::ptr::null_mut()
    }

    #[no_mangle]
    pub extern "C" fn webp_decoder_free(_webp: *mut WebpDecoder) {}

    #[no_mangle]
    pub extern "C" fn webp_decoder_get_width(_webp: *mut WebpDecoder) -> c_int {
        0
    }

    #[no_mangle]
    pub extern "C" fn webp_decoder_get_height(_webp: *mut WebpDecoder) -> c_int {
        0
    }

    #[no_mangle]
    pub extern "C" fn webp_decoder_get_frame_count(_webp: *mut WebpDecoder) -> c_uint {
        0
    }

    #[no_mangle]
    pub extern "C" fn webp_decoder_get_play_count(_webp: *mut WebpDecoder) -> c_uint {
        0
    }

    #[no_mangle]
    pub extern "C" fn webp_decoder_next_frame(_webp: *mut WebpDecoder, _delay_ms: *mut c_uint) -> Gboolean {
        0
    }

    #[no_mangle]
    pub extern "C" fn webp_decoder_get_canvas(_webp: *mut WebpDecoder) -> *const u8 {
        std::ptr::null()
    }
}

pub use decoder::*;


#[cfg(test)]
mod tests {
    #[test]
    fn detection() {
        assert!(super::is_webp(b"RIFF\0\0\0\0WEBPVP8 "));
        assert!(!super::is_webp(b"RIFF\0\0\0\0WEBP"[..11].as_ref()));
        assert!(!super::is_webp(b"RIFF....WAVE"));
    }
}
