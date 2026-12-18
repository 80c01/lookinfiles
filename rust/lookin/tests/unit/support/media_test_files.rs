//! Small media files made by the suites of the video and audio players
//! (media_player, track_menu, video, video_tab, audio...), with GStreamer's
//! test sources, and a silent GStreamer: no sound device is opened (the
//! audio sinks get rank none, so playbin plays into a fakesink). The old
//! tests/media_test_files.h.
//!
//! ```ignore
//! if !media_test_init() { skip("..."); return; }
//! let movie = media_test_make(dir, MediaTestKind::Movie);
//! ```
//!
//! Built without GStreamer (have_gstreamer unset), media_test_init() is
//! false and no file is made; media_test_mp3() makes its file by hand, with
//! or without GStreamer.

// Without GStreamer, the helpers of its cases are left unused
#![cfg_attr(not(have_gstreamer), allow(unused_imports, dead_code))]

use std::path::Path;

/// The files media_test_make() makes
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MediaTestKind {
    /// movie.mkv: 4 s of 64x48 video (MJPEG, 10 fps), two audio tracks
    /// (English "Main", French "Commentary"), one subtitle track (German);
    /// beside it movie.srt and movie.fr.srt
    Movie,
    /// clip.mkv: 3 s of 80x40 raw video (I420) with a pixel aspect ratio
    /// of 2:1, no sound, no subtitle
    Clip,
    /// tone.ogg: 3 s of Vorbis, tagged (title "Tone", artist "Lookin",
    /// album "Tests")
    Tone,
    /// beep.wav: 3 s of PCM, no tags
    Beep,
}

#[cfg(have_gstreamer)]
mod gst {
    use std::ffi::{c_char, c_int, c_uint, c_void};

    pub const GST_STATE_NULL: c_int = 1;
    pub const GST_STATE_PLAYING: c_int = 4;
    pub const GST_MESSAGE_EOS: c_uint = 1 << 0;
    pub const GST_MESSAGE_ERROR: c_uint = 1 << 1;
    pub const GST_SECOND: u64 = 1_000_000_000;

    /// The head of GstMessage (gst/gstmessage.h): its type after the
    /// GstMiniObject
    #[repr(C)]
    pub struct GstMessage {
        pub mini_object: MiniObject,
        pub type_: c_uint,
    }

    /// GstMiniObject of gst/gstminiobject.h (its size: the type of a message follows)
    #[repr(C)]
    pub struct MiniObject {
        type_: usize,
        refcount: c_int,
        lockcount: c_int,
        flags: c_uint,
        copy: *mut c_void,
        dispose: *mut c_void,
        free: *mut c_void,
        priv_uint: c_uint,
        priv_pointer: *mut c_void,
    }

    extern "C" {
        pub fn gst_init_check(argc: *mut c_int, argv: *mut *mut *mut c_char, error: *mut *mut glib::ffi::GError)
                              -> glib::ffi::gboolean;
        pub fn gst_parse_launch(desc: *const c_char, error: *mut *mut glib::ffi::GError) -> *mut c_void;
        pub fn gst_element_set_state(element: *mut c_void, state: c_int) -> c_int;
        pub fn gst_element_get_bus(element: *mut c_void) -> *mut c_void;
        pub fn gst_bus_timed_pop_filtered(bus: *mut c_void, timeout: u64, types: c_uint) -> *mut GstMessage;
        pub fn gst_mini_object_unref(object: *mut c_void);
        pub fn gst_object_unref(object: *mut c_void);
        pub fn gst_element_factory_find(name: *const c_char) -> *mut c_void;
    }
}

#[cfg(have_gstreamer)]
fn media_test_run(desc: &str) -> bool {
    use gst::*;
    let d = super::cstr(desc);
    // SAFETY: GStreamer initialized (media_test_init()); the pipeline, bus
    // and message released here
    unsafe {
        let mut error: *mut glib::ffi::GError = std::ptr::null_mut();
        let pipeline = gst_parse_launch(d.as_ptr(), &mut error);
        if pipeline.is_null() || !error.is_null() {
            if !error.is_null() {
                glib::ffi::g_error_free(error);
            }
            if !pipeline.is_null() {
                gst_object_unref(pipeline);
            }
            return false;
        }
        gst_element_set_state(pipeline, GST_STATE_PLAYING);
        let bus = gst_element_get_bus(pipeline);
        let msg = gst_bus_timed_pop_filtered(bus, 20 * GST_SECOND, GST_MESSAGE_EOS | GST_MESSAGE_ERROR);
        let ok = !msg.is_null() && (*msg).type_ == GST_MESSAGE_EOS;
        if !msg.is_null() {
            gst_mini_object_unref(msg.cast());
        }
        gst_object_unref(bus);
        gst_element_set_state(pipeline, GST_STATE_NULL);
        gst_object_unref(pipeline);
        ok
    }
}

#[cfg(have_gstreamer)]
fn media_test_srt(path: &Path, text: &str) {
    let body = format!("1\n00:00:00,000 --> 00:00:02,000\n{text} one\n\n2\n00:00:02,000 --> 00:00:04,000\n{text} two\n\n");
    let _ = std::fs::write(path, body);
}

/// A race inside playbin when a track changes on a loaded machine:
/// GStreamer warns about a pad probe it already removed. Not a failure in
/// the tests: logged as a test message by its own handler (the test
/// framework's default handler would report it as "not ok"), and not fatal
#[cfg(have_gstreamer)]
unsafe fn media_test_ignored(domain: *const std::ffi::c_char, message: *const std::ffi::c_char) -> bool {
    super::borrowed(domain) == Some("GStreamer") && super::borrowed(message).is_some_and(|m| m.contains("has no probe with id"))
}

#[cfg(have_gstreamer)]
unsafe extern "C" fn media_test_fatal(domain: *const std::ffi::c_char, _level: glib::ffi::GLogLevelFlags,
                                      message: *const std::ffi::c_char, _data: glib::ffi::gpointer) -> glib::ffi::gboolean {
    (!media_test_ignored(domain, message)) as glib::ffi::gboolean
}

#[cfg(have_gstreamer)]
unsafe extern "C" fn media_test_log(domain: *const std::ffi::c_char, level: glib::ffi::GLogLevelFlags,
                                    message: *const std::ffi::c_char, data: glib::ffi::gpointer) {
    if media_test_ignored(domain, message) {
        glib::ffi::g_test_message(c"ignored: %s".as_ptr(), message);
        return;
    }
    let prev: glib::ffi::GLogFunc = std::mem::transmute::<glib::ffi::gpointer, glib::ffi::GLogFunc>(data);
    if let Some(prev) = prev {
        prev(domain, level, message, std::ptr::null_mut());
    }
}

#[cfg(have_gstreamer)]
thread_local! {
    static STATE: std::cell::Cell<i32> = const { std::cell::Cell::new(-1) };
}

/// True when GStreamer can make and play the files (the plugins are
/// there): sets the environment of a silent GStreamer first
pub fn media_test_init() -> bool {
    #[cfg(have_gstreamer)]
    {
        use gst::*;
        let state = STATE.get();
        if state >= 0 {
            return state != 0;
        }
        // SAFETY: the handlers are 'static functions; prev is GLib's handler
        let mut ok = unsafe {
            glib::ffi::g_test_log_set_fatal_handler(Some(media_test_fatal), std::ptr::null_mut());
            let prev = glib::ffi::g_log_set_default_handler(Some(glib::ffi::g_log_default_handler), std::ptr::null_mut());
            glib::ffi::g_log_set_default_handler(prev, std::ptr::null_mut());
            glib::ffi::g_log_set_handler(c"GStreamer".as_ptr(),
                                         glib::ffi::G_LOG_LEVEL_WARNING | glib::ffi::G_LOG_FLAG_FATAL,
                                         Some(media_test_log),
                                         std::mem::transmute::<glib::ffi::GLogFunc, glib::ffi::gpointer>(prev));
            super::setenv("GST_PLUGIN_FEATURE_RANK",
                          "pulsesink:NONE,alsasink:NONE,pipewiresink:NONE,jackaudiosink:NONE,osssink:NONE,oss4sink:NONE,\
                           openalsink:NONE,directsoundsink:NONE,wasapisink:NONE,wasapi2sink:NONE,osxaudiosink:NONE,\
                           sdlaudiosink:NONE");
            gst_init_check(std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0
        };
        const NEEDED: [&std::ffi::CStr; 17] = [
            c"playbin", c"appsink", c"videotestsrc", c"audiotestsrc", c"jpegenc", c"jpegdec", c"vorbisenc",
            c"vorbisdec", c"matroskamux", c"matroskademux", c"oggmux", c"oggdemux", c"subparse", c"wavenc",
            c"wavparse", c"taginject", c"fakesink",
        ];
        for n in NEEDED {
            if !ok {
                break;
            }
            // SAFETY: GStreamer initialized; the factory released here
            unsafe {
                let f = gst_element_factory_find(n.as_ptr());
                if f.is_null() {
                    ok = false;
                } else {
                    gst_object_unref(f);
                }
            }
        }
        STATE.set(ok as i32);
        ok
    }
    #[cfg(not(have_gstreamer))]
    false
}

/// The file of kind made in dir (its path), None when it could not be made
pub fn media_test_make(dir: &str, kind: MediaTestKind) -> Option<String> {
    #[cfg(have_gstreamer)]
    {
        if !media_test_init() {
            return None;
        }
        let name = match kind {
            MediaTestKind::Movie => "movie.mkv",
            MediaTestKind::Clip => "clip.mkv",
            MediaTestKind::Tone => "tone.ogg",
            MediaTestKind::Beep => "beep.wav",
        };
        let path = Path::new(dir).join(name).to_str().unwrap().to_owned();
        let desc = match kind {
            MediaTestKind::Movie => {
                let embedded = Path::new(dir).join("embedded.tmp.srt");
                media_test_srt(&embedded, "Untertitel");
                let desc = format!(
                    "matroskamux name=m ! filesink location=\"{path}\" \
                     videotestsrc num-buffers=40 ! video/x-raw,width=64,height=48,framerate=10/1 ! jpegenc ! queue ! m. \
                     audiotestsrc num-buffers=40 samplesperbuffer=4410 ! audio/x-raw,rate=44100,channels=1 ! audioconvert ! \
                     vorbisenc ! taginject tags=\"language-code=en,title=Main\" ! queue ! m. \
                     audiotestsrc num-buffers=40 samplesperbuffer=4410 wave=sine freq=880 ! audio/x-raw,rate=44100,channels=1 ! \
                     audioconvert ! vorbisenc ! taginject tags=\"language-code=fr,title=Commentary\" ! queue ! m. \
                     filesrc location=\"{}\" ! subparse ! taginject tags=\"language-code=de\" ! queue ! m.",
                    embedded.to_str().unwrap()
                );
                let ok = media_test_run(&desc);
                let _ = std::fs::remove_file(&embedded);
                if ok {
                    media_test_srt(&Path::new(dir).join("movie.srt"), "Subtitle");
                    media_test_srt(&Path::new(dir).join("movie.fr.srt"), "Sous-titre");
                    return Some(path);
                }
                None
            }
            MediaTestKind::Clip => Some(format!(
                "videotestsrc num-buffers=30 pattern=ball ! \
                 video/x-raw,format=I420,width=80,height=40,framerate=10/1,pixel-aspect-ratio=2/1 ! \
                 matroskamux ! filesink location=\"{path}\""
            )),
            MediaTestKind::Tone => Some(format!(
                "audiotestsrc num-buffers=30 samplesperbuffer=4410 ! \
                 audio/x-raw,rate=44100,channels=1 ! audioconvert ! \
                 taginject tags=\"title=Tone,artist=Lookin,album=Tests\" ! vorbisenc ! oggmux ! \
                 filesink location=\"{path}\""
            )),
            MediaTestKind::Beep => Some(format!(
                "audiotestsrc num-buffers=30 samplesperbuffer=800 ! \
                 audio/x-raw,format=S16LE,rate=8000,channels=1 ! wavenc ! filesink location=\"{path}\""
            )),
        };
        if let Some(desc) = desc {
            if media_test_run(&desc) {
                return Some(path);
            }
        }
        None
    }
    #[cfg(not(have_gstreamer))]
    {
        let _ = (dir, kind);
        None
    }
}

/// ID3v2.3 text frame id = text
fn media_test_id3_text(tag: &mut Vec<u8>, id: &str, text: &str) {
    let size = text.len() as u32 + 1;
    let id = id.as_bytes();
    tag.extend_from_slice(&[id[0], id[1], id[2], id[3]]);
    tag.extend_from_slice(&size.to_be_bytes());
    tag.extend_from_slice(&[0, 0]);
    tag.push(0); // the encoding
    tag.extend_from_slice(text.as_bytes());
}

/// A 30x20 PNG filled with 0x336699
fn cover_png() -> Vec<u8> {
    use gtk4::gdk_pixbuf::ffi as px;
    // SAFETY: a new pixbuf and buffer, released here
    unsafe {
        let pix = px::gdk_pixbuf_new(px::GDK_COLORSPACE_RGB, 0, 8, 30, 20);
        px::gdk_pixbuf_fill(pix, 0x336699ff);
        let mut png: *mut u8 = std::ptr::null_mut();
        let mut len: usize = 0;
        px::gdk_pixbuf_save_to_buffer(pix, (&mut png as *mut *mut u8).cast(), &mut len, c"png".as_ptr(),
                                      std::ptr::null_mut(), std::ptr::null::<std::ffi::c_char>());
        glib::gobject_ffi::g_object_unref(pix.cast());
        let out = std::slice::from_raw_parts(png, len).to_vec();
        glib::ffi::g_free(png.cast());
        out
    }
}

/// An MP3 at path made of ID3v2.3 tags and no audio: title "Song", artist
/// "Band", year "2024-05-01", track "3/12", genre "Jazz"; with cover, also
/// album "Record" and a 30x20 PNG front cover
pub fn media_test_mp3(path: &str, cover: bool) {
    let mut frames = Vec::new();
    media_test_id3_text(&mut frames, "TIT2", "Song");
    media_test_id3_text(&mut frames, "TPE1", "Band");
    if cover {
        media_test_id3_text(&mut frames, "TALB", "Record");
    }
    media_test_id3_text(&mut frames, "TYER", "2024-05-01");
    media_test_id3_text(&mut frames, "TRCK", "3/12");
    media_test_id3_text(&mut frames, "TCON", "Jazz");
    if cover {
        let png = cover_png();
        let pre: &[u8] = b"\0image/png\0\x03\0";
        let size = (pre.len() + png.len()) as u32;
        frames.extend_from_slice(b"APIC");
        frames.extend_from_slice(&size.to_be_bytes());
        frames.extend_from_slice(&[0, 0]);
        frames.extend_from_slice(pre);
        frames.extend_from_slice(&png);
    }
    let n = frames.len() as u32;
    let mut file = vec![b'I', b'D', b'3', 3, 0, 0, ((n >> 21) & 0x7f) as u8, ((n >> 14) & 0x7f) as u8,
                        ((n >> 7) & 0x7f) as u8, (n & 0x7f) as u8];
    file.extend_from_slice(&frames);
    let junk = b"no audio frames here, only tags and words.";
    for _ in 0..20 {
        file.extend_from_slice(junk);
    }
    let _ = std::fs::write(path, file);
}
