//! Unit tests of media_player (rust/lookin/src/media/media_player.rs): the
//! stream without a file and on what is not a player; with GStreamer, on
//! small files made by the test (support/media_test_files.rs, silent): a
//! movie's audio tracks and subtitles (embedded, the files beside it)
//! listed, set, cycled, with a reload for another subtitle file; a seek, a
//! play, a play to the end; the frames and their size (pixel aspect ratio
//! applied); the subtitle shown at each time (drawn by the player: the
//! text of each track, none in a gap, markup kept or escaped), through
//! track changes while paused and a play; the errors of a file that is not
//! a video and of a file that is not local; the file cleared. Needs a
//! display: skipped without one; the GStreamer part skipped without
//! GStreamer or its plugins.

use crate::support::display::no_display;
use crate::support::{setenv, skip, Suite};
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use lookin::media::media_player::{media_player_connect_tracks_changed, media_player_cycle_track,
                                  media_player_get_track, media_player_new, media_player_set_track,
                                  media_player_subtitle, media_player_track_labels, MEDIA_TRACK_AUDIO,
                                  MEDIA_TRACK_SUBTITLE};
use std::cell::{Cell, RefCell};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "media_player",
    display: true,
    cases: &[("no_file", no_file), ("tracks", tracks), ("cues", cues), ("switch", switch), ("files", files)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static CHANGED: Cell<i32> = const { Cell::new(0) };
    /// The folder of the media files, made once
    static DIR: RefCell<Option<String>> = const { RefCell::new(None) };
}

type S = *mut g::GtkMediaStream;

fn init() {
    setenv("LANGUAGE", "C");
}

fn fini() {
    if let Some(dir) = DIR.with_borrow(|d| d.clone()) {
        let ok = std::process::Command::new("rm").args(["-rf", &dir]).status().map(|s| s.success()).unwrap_or(false);
        if !ok {
            eprintln!("{dir} not removed");
        }
    }
}

/// The stream of a pointer (a new reference)
fn ms(s: S) -> gtk4::MediaStream {
    // SAFETY: a live stream
    unsafe { gtk4::glib::translate::from_glib_none(s) }
}

/// A new player, its reference handed over
fn new_stream() -> S {
    gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(media_player_new())
}

/// Count the "tracks changed" calls while watcher lives
fn connect_changed(s: S, watcher: *mut gobject::GObject) {
    // SAFETY: a live object
    let watcher: gtk4::glib::Object = unsafe { gtk4::glib::translate::from_glib_none(watcher) };
    media_player_connect_tracks_changed(&ms(s), &watcher, |_| CHANGED.set(CHANGED.get() + 1));
}

fn joined(s: S, kind: c_int) -> String {
    match media_player_track_labels(&ms(s), kind) {
        Some(v) => v.join("|"),
        None => "(null)".to_string(),
    }
}

fn assert_labels(s: S, kind: c_int, expected: &str) {
    assert_eq!(joined(s, kind), expected);
}

fn width(s: S) -> c_int {
    // SAFETY: a stream is a paintable
    unsafe { gtk4::gdk::ffi::gdk_paintable_get_intrinsic_width(s.cast()) }
}

fn no_file() {
    if no_display() {
        return;
    }
    let s = new_stream();
    // SAFETY: our streams and object, dropped here
    unsafe {
        assert!(gobject::g_type_check_instance_is_a(s.cast(), g::gtk_media_file_get_type()) != 0);
        assert!(g::gtk_media_file_get_file(s.cast()).is_null());
        #[cfg(have_gstreamer)]
        {
            assert_labels(s, MEDIA_TRACK_AUDIO, "");
            assert_labels(s, MEDIA_TRACK_SUBTITLE, "");
        }
        #[cfg(not(have_gstreamer))]
        assert_labels(s, MEDIA_TRACK_AUDIO, "(null)");
        assert_eq!(media_player_get_track(&ms(s), MEDIA_TRACK_AUDIO), -1);
        assert_eq!(media_player_get_track(&ms(s), MEDIA_TRACK_SUBTITLE), -1);
        assert!(!media_player_cycle_track(&ms(s), MEDIA_TRACK_AUDIO));
        assert!(!media_player_cycle_track(&ms(s), MEDIA_TRACK_SUBTITLE));
        media_player_set_track(&ms(s), MEDIA_TRACK_AUDIO, 0);
        #[cfg(have_gstreamer)] // GTK's own streams assert when played with no file
        g::gtk_media_stream_play(s);
        assert!(g::gtk_media_stream_get_playing(s) == 0);
        assert_eq!(width(s), 0);
        assert_eq!(media_player_subtitle(&ms(s)), None);
        // What is not a player: no choice of tracks, nothing connected
        let plain: *mut g::GtkMediaStream = g::gtk_media_file_new().cast();
        let object = gobject::g_object_new(gobject::g_object_get_type(), std::ptr::null());
        assert!(media_player_track_labels(&ms(plain), MEDIA_TRACK_AUDIO).is_none());
        assert!(media_player_track_labels(&ms(plain), MEDIA_TRACK_SUBTITLE).is_none());
        assert_eq!(media_player_get_track(&ms(plain), MEDIA_TRACK_SUBTITLE), -1);
        assert_eq!(media_player_get_track(&ms(plain), MEDIA_TRACK_AUDIO), -1);
        assert_eq!(media_player_subtitle(&ms(plain)), None);
        assert!(!media_player_cycle_track(&ms(plain), MEDIA_TRACK_AUDIO));
        assert!(!media_player_cycle_track(&ms(plain), MEDIA_TRACK_SUBTITLE));
        media_player_set_track(&ms(plain), MEDIA_TRACK_SUBTITLE, 0);
        connect_changed(plain, object.cast());
        gobject::g_object_unref(object);
        gobject::g_object_unref(plain.cast());
        gobject::g_object_unref(s.cast());
    }
}

/// The media files made (once), false without GStreamer or its plugins
fn media_ready() -> bool {
    #[cfg(have_gstreamer)]
    {
        use crate::support::media_test_files::{media_test_init, media_test_make, MediaTestKind};
        if DIR.with_borrow(|d| d.is_some()) {
            return true;
        }
        if !media_test_init() {
            return false;
        }
        let dir = crate::support::tmp_dir("test-media-player-XXXXXX").to_str().unwrap().to_string();
        DIR.set(Some(dir.clone()));
        for k in [MediaTestKind::Movie, MediaTestKind::Clip, MediaTestKind::Tone, MediaTestKind::Beep] {
            if media_test_make(&dir, k).is_none() {
                return false;
            }
        }
        // (the C ignored a failure here)
        let _ = std::fs::write(format!("{dir}/notes.mkv"), "These are notes, not a video.\n");
        true
    }
    #[cfg(not(have_gstreamer))]
    false
}

#[cfg(have_gstreamer)]
mod played {
    use super::*;
    use crate::support::{cstr, iterate};
    use gtk4::gdk::ffi as gdk;
    use gtk4::glib::ffi as glib;

    pub use lookin::core::countdown::SECOND;

    fn now() -> i64 {
        // SAFETY: a plain GLib call
        unsafe { glib::g_get_monotonic_time() }
    }

    fn idle() {
        if !iterate(false) {
            // SAFETY: a plain GLib call
            unsafe { glib::g_usleep(1000) };
        }
    }

    pub fn spin(ms: i64) {
        let end = now() + ms * 1000;
        while now() < end {
            idle();
        }
    }

    /// Spin until cond(stream) (at most 10 s)
    pub fn poll_for(s: S, cond: impl Fn(S) -> bool) -> bool {
        let end = now() + 10 * SECOND;
        while !cond(s) && now() < end {
            idle();
        }
        cond(s)
    }

    pub fn is_prepared(s: S) -> bool {
        // SAFETY: a live stream
        unsafe { g::gtk_media_stream_is_prepared(s) != 0 }
    }

    pub fn has_frame(s: S) -> bool {
        width(s) > 0
    }

    pub fn not_seeking(s: S) -> bool {
        // SAFETY: a live stream
        unsafe { g::gtk_media_stream_is_seeking(s) == 0 }
    }

    pub fn has_error(s: S) -> bool {
        // SAFETY: a live stream
        unsafe { !g::gtk_media_stream_get_error(s).is_null() }
    }

    pub fn is_ended(s: S) -> bool {
        // SAFETY: a live stream
        unsafe { g::gtk_media_stream_get_ended(s) != 0 }
    }

    pub fn has_played(s: S) -> bool {
        // SAFETY: a live stream
        unsafe { g::gtk_media_stream_get_timestamp(s) > 200000 }
    }

    pub fn path(name: &str) -> String {
        format!("{}/{name}", DIR.with_borrow(|d| d.clone().unwrap()))
    }

    pub fn set_filename(s: S, path: &str) {
        let p = cstr(path);
        // SAFETY: a GtkMediaFile, a path
        unsafe { g::gtk_media_file_set_filename(s.cast(), p.as_ptr()) };
    }

    pub fn open_new(name: &str, watcher: *mut gobject::GObject) -> S {
        let s = new_stream();
        // SAFETY: our stream; the watcher is NULL or a live object
        unsafe {
            g::gtk_media_stream_set_muted(s, 1);
            if !watcher.is_null() {
                connect_changed(s, watcher);
            }
        }
        set_filename(s, &path(name));
        s
    }

    /// A new player on the file name, muted (safe: the stream owned)
    pub fn open_safe(name: &str) -> gtk4::MediaStream {
        use gtk4::prelude::*;
        let stream = media_player_new();
        stream.set_muted(true);
        stream.downcast_ref::<gtk4::MediaFile>().unwrap().set_filename(Some(path(name)));
        stream
    }

    pub fn height(s: S) -> c_int {
        // SAFETY: a stream is a paintable
        unsafe { gdk::gdk_paintable_get_intrinsic_height(s.cast()) }
    }

    pub fn ratio(s: S) -> f64 {
        // SAFETY: a stream is a paintable
        unsafe { gdk::gdk_paintable_get_intrinsic_aspect_ratio(s.cast()) }
    }

    pub fn timestamp(s: S) -> i64 {
        // SAFETY: a live stream
        unsafe { g::gtk_media_stream_get_timestamp(s) }
    }

    pub fn playing(s: S) -> bool {
        // SAFETY: a live stream
        unsafe { g::gtk_media_stream_get_playing(s) != 0 }
    }

    pub fn track(s: S, kind: c_int) -> c_int {
        // SAFETY: a live stream
        media_player_get_track(&ms(s), kind)
    }

    pub fn set_track(s: S, kind: c_int, index: c_int) {
        // SAFETY: a live stream
        media_player_set_track(&ms(s), kind, index)
    }

    pub fn cycle(s: S, kind: c_int) -> bool {
        // SAFETY: a live stream
        media_player_cycle_track(&ms(s), kind)
    }

    pub fn subtitle(s: S) -> Option<String> {
        media_player_subtitle(&ms(s))
    }

    /// Spin until the subtitle shown is text (None: none shown)
    pub fn poll_subtitle(s: S, text: Option<&str>) -> bool {
        poll_for(s, |s| subtitle(s).as_deref() == text)
    }

    pub fn assert_close(a: f64, b: f64) {
        assert!((a - b).abs() <= 1e-9, "{a} != {b}");
    }
}

fn tracks() {
    if no_display() {
        return;
    }
    if !media_ready() {
        skip("no GStreamer or no plugins to make the media files");
        return;
    }
    #[cfg(have_gstreamer)]
    // SAFETY: our streams and watcher, on the main thread
    unsafe {
        use gtk4::gdk::ffi as gdk;
        use played::*;
        let watcher: *mut gobject::GObject = gobject::g_object_new(gobject::g_object_get_type(), std::ptr::null());
        CHANGED.set(0);
        let mut s = open_new("movie.mkv", watcher);
        assert!(poll_for(s, is_prepared));
        assert_eq!(CHANGED.get(), 1);
        assert!(g::gtk_media_stream_has_audio(s) != 0);
        assert!(g::gtk_media_stream_has_video(s) != 0);
        assert!(g::gtk_media_stream_is_seekable(s) != 0);
        assert_eq!(g::gtk_media_stream_get_duration(s), 4 * SECOND);
        assert_labels(s, MEDIA_TRACK_AUDIO, "English - Main|French - Commentary");
        // The embedded track, then the files beside: "<base>.srt" first, the
        // first file shown from the start
        assert_labels(s, MEDIA_TRACK_SUBTITLE, "German|movie.srt|movie.fr.srt");
        assert_eq!(track(s, MEDIA_TRACK_AUDIO), 0);
        assert_eq!(track(s, MEDIA_TRACK_SUBTITLE), 1);
        assert!(poll_for(s, has_frame));
        assert_eq!(width(s), 64);
        assert_eq!(height(s), 48);
        assert_close(ratio(s), 64.0 / 48.0);
        let image = gdk::gdk_paintable_get_current_image(s.cast());
        assert!(gobject::g_type_check_instance_is_a(image.cast(), gdk::gdk_texture_get_type()) != 0);
        assert_eq!(gdk::gdk_texture_get_width(image.cast()), 64);
        gobject::g_object_unref(image.cast());

        // A seek while paused
        g::gtk_media_stream_seek(s, 1500000);
        assert!(g::gtk_media_stream_is_seeking(s) != 0);
        assert!(poll_for(s, not_seeking));
        assert_eq!(timestamp(s), 1500000);
        // The first file's subtitle of that time
        assert!(poll_subtitle(s, Some("Subtitle one")));

        // Subtitles while paused: the embedded track, off, the embedded
        // track again, another file (a reload); their texts in switch()
        set_track(s, MEDIA_TRACK_SUBTITLE, 0);
        assert_eq!(CHANGED.get(), 2);
        assert_eq!(track(s, MEDIA_TRACK_SUBTITLE), 0);
        set_track(s, MEDIA_TRACK_SUBTITLE, -1);
        assert_eq!(track(s, MEDIA_TRACK_SUBTITLE), -1);
        assert_eq!(subtitle(s), None);
        assert_eq!(CHANGED.get(), 3);
        assert!(poll_for(s, not_seeking));
        spin(200);
        assert_eq!(subtitle(s), None);
        // (The text streams stay on with subtitles off: from off, another
        // file reloads with every text stream, the embedded one listed.)
        set_track(s, MEDIA_TRACK_SUBTITLE, 0);
        assert!(poll_for(s, not_seeking));
        spin(200);
        let wanted = CHANGED.get() + 2; // set, then the reload done
        set_track(s, MEDIA_TRACK_SUBTITLE, 2);
        assert!(poll_for(s, |_| CHANGED.get() >= wanted));
        spin(300);
        assert_eq!(timestamp(s), 1500000);
        assert_labels(s, MEDIA_TRACK_SUBTITLE, "German|movie.srt|movie.fr.srt");
        assert_eq!(track(s, MEDIA_TRACK_SUBTITLE), 2);
        assert!(poll_subtitle(s, Some("Sous-titre one")));
        // Out of range: nothing
        let mut before = CHANGED.get();
        set_track(s, MEDIA_TRACK_SUBTITLE, 3);
        set_track(s, MEDIA_TRACK_AUDIO, 2);
        set_track(s, MEDIA_TRACK_AUDIO, -1);
        assert_eq!(CHANGED.get(), before);
        assert_eq!(track(s, MEDIA_TRACK_SUBTITLE), 2);
        // Cycled: after the last, off, then the first
        assert!(cycle(s, MEDIA_TRACK_SUBTITLE));
        assert_eq!(track(s, MEDIA_TRACK_SUBTITLE), -1);
        assert_eq!(subtitle(s), None);
        assert!(cycle(s, MEDIA_TRACK_SUBTITLE));
        assert_eq!(track(s, MEDIA_TRACK_SUBTITLE), 0);
        assert!(poll_for(s, not_seeking));
        spin(200);

        // A play: the timestamp moves, then paused
        g::gtk_media_stream_play(s);
        assert!(playing(s));
        g::gtk_media_stream_seek(s, 0);
        assert!(poll_for(s, has_played));
        g::gtk_media_stream_pause(s);
        assert!(!playing(s));

        // The audio tracks (the next seek after a play: GStreamer deadlocks
        // on a seek after a change of audio track while paused)
        g::gtk_media_stream_play(s);
        set_track(s, MEDIA_TRACK_AUDIO, 1);
        assert_eq!(track(s, MEDIA_TRACK_AUDIO), 1);
        assert!(cycle(s, MEDIA_TRACK_AUDIO));
        assert_eq!(track(s, MEDIA_TRACK_AUDIO), 0);

        // To the end
        g::gtk_media_stream_seek(s, 3600000);
        assert!(poll_for(s, is_ended));
        assert!(!playing(s));
        assert_eq!(timestamp(s), 4 * SECOND);

        // Cleared: no tracks, no frame
        before = CHANGED.get();
        g::gtk_media_file_clear(s.cast());
        assert_eq!(CHANGED.get(), before + 1);
        assert!(!is_prepared(s));
        assert_labels(s, MEDIA_TRACK_AUDIO, "");
        assert_labels(s, MEDIA_TRACK_SUBTITLE, "");
        assert_eq!(track(s, MEDIA_TRACK_SUBTITLE), -1);
        assert_eq!(width(s), 0);
        assert_eq!(subtitle(s), None);
        g::gtk_media_stream_play(s);
        assert!(!playing(s));
        gobject::g_object_unref(s.cast());

        // The watcher gone: not called any more
        s = open_new("movie.mkv", watcher);
        gobject::g_object_unref(watcher.cast());
        before = CHANGED.get();
        assert!(poll_for(s, is_prepared));
        assert_eq!(CHANGED.get(), before);
        gobject::g_object_unref(s.cast());
    }
}

/// A clip with a subtitle file of two cues and gaps: each shown at its
/// time only, while paused and while playing, markup kept, plain text
/// escaped; off and on again
fn cues() {
    if no_display() {
        return;
    }
    if !media_ready() {
        skip("no GStreamer or no plugins to make the media files");
        return;
    }
    #[cfg(have_gstreamer)]
    {
        use gtk4::prelude::*;
        use played::*;
        let dir = path("gap");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(path("clip.mkv"), format!("{dir}/clip.mkv")).unwrap();
        std::fs::write(format!("{dir}/clip.srt"),
                       "1\n00:00:00,500 --> 00:00:01,000\n<i>Gap</i> one\n\n\
                        2\n00:00:02,000 --> 00:00:02,500\nTwo & more\n\n").unwrap();
        let stream = open_safe("gap/clip.mkv");
        let s = stream.as_ptr();
        assert!(poll_for(s, is_prepared));
        assert_labels(s, MEDIA_TRACK_SUBTITLE, "clip.srt");
        assert_eq!(track(s, MEDIA_TRACK_SUBTITLE), 0);
        assert!(poll_for(s, has_frame));

        // Paused: a seek into each cue and into the gaps
        let seek = |t: i64| {
            stream.seek(t);
            assert!(poll_for(s, not_seeking));
            assert_eq!(timestamp(s), t);
        };
        seek(700000);
        assert!(poll_subtitle(s, Some("<i>Gap</i> one")));
        seek(1500000);
        spin(300);
        assert_eq!(subtitle(s), None);
        seek(2200000);
        assert!(poll_subtitle(s, Some("Two &amp; more")));
        seek(2700000);
        spin(300);
        assert_eq!(subtitle(s), None);
        seek(600000);
        assert!(poll_subtitle(s, Some("<i>Gap</i> one")));

        // Off, then on again (the same file: no reload)
        set_track(s, MEDIA_TRACK_SUBTITLE, -1);
        assert_eq!(subtitle(s), None);
        spin(200);
        assert_eq!(subtitle(s), None);
        set_track(s, MEDIA_TRACK_SUBTITLE, 0);
        assert!(poll_subtitle(s, Some("<i>Gap</i> one")));

        // Played from the start to the end: each cue in turn, none between
        // and after (every change seen while polling)
        seek(0);
        assert!(poll_subtitle(s, None));
        let seen = RefCell::new(vec![subtitle(s)]);
        stream.play();
        assert!(poll_for(s, |s| {
            let now = subtitle(s);
            if seen.borrow().last() != Some(&now) {
                seen.borrow_mut().push(now);
            }
            is_ended(s)
        }));
        spin(200);
        let now = subtitle(s);
        if seen.borrow().last() != Some(&now) {
            seen.borrow_mut().push(now);
        }
        let expected = [None, Some("<i>Gap</i> one"), None, Some("Two &amp; more"), None];
        assert_eq!(seen.borrow().iter().map(Option::as_deref).collect::<Vec<_>>(), expected);
    }
}

/// The subtitle shown through track changes while paused: a file, the
/// embedded track, off, another file (a reload), back. At 2 s, where a cue
/// of every track starts (after a seek, matroska sends the cues that start
/// from the seek point on: one started before is not sent again)
fn switch() {
    if no_display() {
        return;
    }
    if !media_ready() {
        skip("no GStreamer or no plugins to make the media files");
        return;
    }
    #[cfg(have_gstreamer)]
    {
        use gtk4::prelude::*;
        use played::*;
        let stream = open_safe("movie.mkv");
        let s = stream.as_ptr();
        assert!(poll_for(s, is_prepared));
        assert_eq!(track(s, MEDIA_TRACK_SUBTITLE), 1);
        stream.seek(2 * SECOND);
        assert!(poll_for(s, not_seeking));
        assert!(poll_subtitle(s, Some("Subtitle two")));
        let settle = || {
            assert!(poll_for(s, not_seeking));
            spin(200);
        };
        // The embedded track, off, the embedded track again
        set_track(s, MEDIA_TRACK_SUBTITLE, 0);
        assert!(poll_subtitle(s, Some("Untertitel two")));
        settle();
        set_track(s, MEDIA_TRACK_SUBTITLE, -1);
        assert_eq!(subtitle(s), None);
        settle();
        assert_eq!(subtitle(s), None);
        set_track(s, MEDIA_TRACK_SUBTITLE, 0);
        assert!(poll_subtitle(s, Some("Untertitel two")));
        settle();
        // Another file: reloaded at the same place
        set_track(s, MEDIA_TRACK_SUBTITLE, 2);
        assert!(poll_subtitle(s, Some("Sous-titre two")));
        settle();
        assert_eq!(timestamp(s), 2 * SECOND);
        assert_eq!(track(s, MEDIA_TRACK_SUBTITLE), 2);
        // Back to the embedded track, then the first file (a reload)
        set_track(s, MEDIA_TRACK_SUBTITLE, 0);
        assert!(poll_subtitle(s, Some("Untertitel two")));
        settle();
        set_track(s, MEDIA_TRACK_SUBTITLE, 1);
        assert!(poll_subtitle(s, Some("Subtitle two")));
        settle();
        assert_eq!(timestamp(s), 2 * SECOND);
        // Off, then played from the start: nothing shown; on while playing:
        // the next cue shown
        set_track(s, MEDIA_TRACK_SUBTITLE, -1);
        assert_eq!(subtitle(s), None);
        stream.seek(0);
        assert!(poll_for(s, not_seeking));
        stream.play();
        spin(300);
        assert_eq!(subtitle(s), None);
        set_track(s, MEDIA_TRACK_SUBTITLE, 0);
        assert!(poll_subtitle(s, Some("Untertitel two")));
        // The end: cleared
        assert!(poll_for(s, is_ended));
        assert!(poll_subtitle(s, None));
    }
}

fn files() {
    if no_display() {
        return;
    }
    if !media_ready() {
        skip("no GStreamer or no plugins to make the media files");
        return;
    }
    #[cfg(have_gstreamer)]
    // SAFETY: our streams, on the main thread
    unsafe {
        use gtk4::gdk::ffi as gdk;
        use played::*;
        // Pixel aspect ratio 2:1: shown twice as wide
        let mut s = open_new("clip.mkv", std::ptr::null_mut());
        assert!(poll_for(s, is_prepared));
        assert!(g::gtk_media_stream_has_audio(s) == 0);
        assert!(g::gtk_media_stream_has_video(s) != 0);
        assert_labels(s, MEDIA_TRACK_AUDIO, "");
        assert_labels(s, MEDIA_TRACK_SUBTITLE, "");
        assert_eq!(track(s, MEDIA_TRACK_AUDIO), -1);
        assert!(!cycle(s, MEDIA_TRACK_SUBTITLE));
        assert!(poll_for(s, has_frame));
        assert_eq!(width(s), 160);
        assert_eq!(height(s), 40);
        assert_close(ratio(s), 4.0);
        // Another file in the same stream: the size goes with the old one
        set_filename(s, &path("tone.ogg"));
        assert_eq!(width(s), 0);
        assert!(poll_for(s, is_prepared));
        assert!(g::gtk_media_stream_has_audio(s) != 0);
        assert!(g::gtk_media_stream_has_video(s) == 0);
        // The track named by its title tag
        assert_labels(s, MEDIA_TRACK_AUDIO, "Tone");
        assert_eq!(track(s, MEDIA_TRACK_AUDIO), 0);
        assert!(!cycle(s, MEDIA_TRACK_AUDIO));
        let image = gdk::gdk_paintable_get_current_image(s.cast());
        assert_eq!(gdk::gdk_paintable_get_intrinsic_width(image), 0);
        gobject::g_object_unref(image.cast());
        gobject::g_object_unref(s.cast());

        // No tags: the track by its number
        s = open_new("beep.wav", std::ptr::null_mut());
        assert!(poll_for(s, is_prepared));
        assert_labels(s, MEDIA_TRACK_AUDIO, "Track 1");
        gobject::g_object_unref(s.cast());

        // Not a video
        s = open_new("notes.mkv", std::ptr::null_mut());
        assert!(poll_for(s, has_error));
        gobject::g_object_unref(s.cast());

        // Not a local file
        s = new_stream();
        let remote = gtk4::gio::ffi::g_file_new_for_uri(c"http://example.invalid/movie.mkv".as_ptr());
        g::gtk_media_file_set_file(s.cast(), remote);
        gobject::g_object_unref(remote.cast());
        let error = g::gtk_media_stream_get_error(s);
        assert!(!error.is_null());
        assert_eq!(crate::support::borrowed((*error).message), Some("Only local files can be played"));
        gobject::g_object_unref(s.cast());
    }
}
