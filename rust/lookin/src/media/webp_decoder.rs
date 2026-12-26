//! WebP frames through libwebpdemux (media/webp_decoder.rs): still and
//! animated pictures, as RGBA canvases. Without WebP (`have_webp`) no file
//! is decoded.

/// RIFF....WEBP
fn is_webp(head: &[u8]) -> bool {
    head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP"
}

/// Whether a file starting with head is a WebP picture
pub fn webp_is_webp(head: &[u8]) -> bool {
    is_webp(head)
}

#[cfg(have_webp)]
mod decoder {
    use super::is_webp;
    use gtk4::glib;
    use std::ffi::{c_int, c_uint, c_void};
    use std::ptr::{null, null_mut, NonNull};

    /// WEBP_MAX_PIXELS (webp_decoder.rs)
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
        fn WebPAnimDecoderNewInternal(
            data: *const WebpData,
            options: *const c_void,
            version: c_int,
        ) -> *mut AnimDecoder;
        fn WebPAnimDecoderGetInfo(dec: *const AnimDecoder, info: *mut AnimInfo) -> c_int;
        fn WebPAnimDecoderHasMoreFrames(dec: *const AnimDecoder) -> c_int;
        fn WebPAnimDecoderGetNext(dec: *mut AnimDecoder, buf: *mut *mut u8, timestamp: *mut c_int) -> c_int;
        fn WebPAnimDecoderDelete(dec: *mut AnimDecoder);
    }

    /// A WebP picture being decoded, frame by frame, into an RGBA canvas
    pub struct WebpDecoder {
        anim: NonNull<AnimDecoder>,
        /// The bytes the decoder reads (dropped after it)
        _data: glib::Bytes,
        info: AnimInfo,
        canvas: *const u8,  // owned by anim
        shown_until: c_int, // end of the last frame, ms
    }

    impl Drop for WebpDecoder {
        fn drop(&mut self) {
            // SAFETY: the decoder, freed once (before the bytes it reads)
            unsafe { WebPAnimDecoderDelete(self.anim.as_ptr()) };
        }
    }

    /// The size of a WebP picture, None if not one
    fn picture_size(bytes: &[u8]) -> Option<(c_int, c_int)> {
        let (mut w, mut h) = (0, 0);
        // SAFETY: the pointer and length describe bytes; two out locations
        let ok = unsafe { WebPGetInfo(bytes.as_ptr(), bytes.len(), &mut w, &mut h) } != 0;
        ok.then_some((w, h))
    }

    /// A new animation decoder of bytes (which outlive it)
    fn anim_new(bytes: &[u8]) -> Option<NonNull<AnimDecoder>> {
        let input = WebpData { bytes: bytes.as_ptr(), size: bytes.len() };
        // SAFETY: input describes bytes, kept by the caller as long as the decoder
        NonNull::new(unsafe { WebPAnimDecoderNewInternal(&input, null(), DEMUX_ABI_VERSION) })
    }

    impl WebpDecoder {
        /// A decoder of the picture in data, None if it is not a WebP
        /// picture (or a too large one)
        pub fn new(data: &glib::Bytes) -> Option<WebpDecoder> {
            let bytes: &[u8] = data;
            if !is_webp(bytes) {
                return None;
            }
            let (w, h) = picture_size(bytes)?;
            if w <= 0 || h <= 0 || w as u64 * h as u64 > MAX_PIXELS {
                return None;
            }
            let anim = anim_new(bytes)?;
            let mut webp =
                WebpDecoder { anim, _data: data.clone(), info: AnimInfo::default(), canvas: null(), shown_until: 0 };
            // SAFETY: the live decoder, a location for its information
            let ok = unsafe { WebPAnimDecoderGetInfo(webp.anim.as_ptr(), &mut webp.info) } != 0;
            (ok && webp.info.canvas_width != 0 && webp.info.canvas_height != 0).then_some(webp)
        }

        pub fn width(&self) -> c_int {
            self.info.canvas_width as c_int
        }

        pub fn height(&self) -> c_int {
            self.info.canvas_height as c_int
        }

        pub fn frame_count(&self) -> c_uint {
            self.info.frame_count
        }

        /// 0: forever
        pub fn play_count(&self) -> c_uint {
            self.info.loop_count
        }

        /// The next frame decoded into the canvas: its delay in ms, None
        /// at the end
        pub fn next_frame(&mut self) -> Option<c_uint> {
            let mut canvas = null_mut();
            let mut until = 0;
            // SAFETY: the live decoder, two out locations; the canvas it
            // returns lives until the next frame or the decoder's end
            let ok = unsafe {
                WebPAnimDecoderHasMoreFrames(self.anim.as_ptr()) != 0
                    && WebPAnimDecoderGetNext(self.anim.as_ptr(), &mut canvas, &mut until) != 0
            };
            if !ok {
                return None;
            }
            self.canvas = canvas;
            let delay = until.wrapping_sub(self.shown_until);
            self.shown_until = until;
            Some(if delay <= 10 { 100 } else { delay as c_uint })
        }

        /// The RGBA pixels of the last frame (width * 4 bytes a row), empty
        /// before the first one
        pub fn canvas(&self) -> &[u8] {
            if self.canvas.is_null() {
                return &[];
            }
            let len = self.info.canvas_width as usize * self.info.canvas_height as usize * 4;
            // SAFETY: the canvas of the decoder, width x height RGBA pixels,
            // valid while self is not changed
            unsafe { std::slice::from_raw_parts(self.canvas, len) }
        }
    }
}

/// Without WebP: no decoder
#[cfg(not(have_webp))]
mod decoder {
    use gtk4::glib;
    use std::ffi::{c_int, c_uint};

    /// WebpDecoder: never made without WebP
    pub enum WebpDecoder {}

    impl WebpDecoder {
        pub fn new(_data: &glib::Bytes) -> Option<WebpDecoder> {
            None
        }

        pub fn width(&self) -> c_int {
            match *self {}
        }

        pub fn height(&self) -> c_int {
            match *self {}
        }

        pub fn frame_count(&self) -> c_uint {
            match *self {}
        }

        pub fn play_count(&self) -> c_uint {
            match *self {}
        }

        pub fn next_frame(&mut self) -> Option<c_uint> {
            match *self {}
        }

        pub fn canvas(&self) -> &[u8] {
            match *self {}
        }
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
