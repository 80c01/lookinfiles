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
use gtk4::prelude::*;
use gtk4::{glib, MediaFile, MediaStream};
use lookin::media::media_player::MediaTrack;
use lookin::media::media_player::{
    media_player_connect_tracks_changed, media_player_cycle_track, media_player_get_track, media_player_new,
    media_player_set_track, media_player_subtitle, media_player_track_labels,
};
use std::cell::{Cell, RefCell};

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

/// Count the "tracks changed" calls while watcher lives
fn connect_changed(s: &MediaStream, watcher: &glib::Object) {
    media_player_connect_tracks_changed(s, watcher, |_| CHANGED.set(CHANGED.get() + 1));
}

/// The stream as the file it plays
fn file(s: &MediaStream) -> &MediaFile {
    s.downcast_ref().expect("a media file")
}

fn joined(s: &MediaStream, kind: MediaTrack) -> String {
    match media_player_track_labels(s, kind) {
        Some(v) => v.join("|"),
        None => "(null)".to_string(),
    }
}

fn assert_labels(s: &MediaStream, kind: MediaTrack, expected: &str) {
    assert_eq!(joined(s, kind), expected);
}

fn width(s: &MediaStream) -> i32 {
    s.intrinsic_width()
}

fn no_file() {
    if no_display() {
        return;
    }
    let s = &media_player_new();
    assert!(file(s).file().is_none());
    #[cfg(have_gstreamer)]
    {
        assert_labels(s, MediaTrack::Audio, "");
        assert_labels(s, MediaTrack::Subtitle, "");
    }
    #[cfg(not(have_gstreamer))]
    assert_labels(s, MediaTrack::Audio, "(null)");
    assert_eq!(media_player_get_track(s, MediaTrack::Audio), None);
    assert_eq!(media_player_get_track(s, MediaTrack::Subtitle), None);
    assert!(!media_player_cycle_track(s, MediaTrack::Audio));
    assert!(!media_player_cycle_track(s, MediaTrack::Subtitle));
    media_player_set_track(s, MediaTrack::Audio, 0);
    #[cfg(have_gstreamer)] // GTK's own streams assert when played with no file
    s.play();
    assert!(!s.is_playing());
    assert_eq!(width(s), 0);
    assert_eq!(media_player_subtitle(s), None);
    // What is not a player: no choice of tracks, nothing connected
    let plain: &MediaStream = &MediaFile::new().upcast();
    assert!(media_player_track_labels(plain, MediaTrack::Audio).is_none());
    assert!(media_player_track_labels(plain, MediaTrack::Subtitle).is_none());
    assert_eq!(media_player_get_track(plain, MediaTrack::Subtitle), None);
    assert_eq!(media_player_get_track(plain, MediaTrack::Audio), None);
    assert_eq!(media_player_subtitle(plain), None);
    assert!(!media_player_cycle_track(plain, MediaTrack::Audio));
    assert!(!media_player_cycle_track(plain, MediaTrack::Subtitle));
    media_player_set_track(plain, MediaTrack::Subtitle, 0);
    connect_changed(plain, &glib::Object::new::<glib::Object>());
}

/// The media files made (once), false without the plugins of GStreamer
#[cfg(have_gstreamer)]
fn media_ready() -> bool {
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

#[cfg(have_gstreamer)]
mod played {
    use super::*;
    pub use crate::support::app::spin;
    use crate::support::poll;

    pub use lookin::core::countdown::SECOND;

    /// Spin until cond(stream) (at most 10 s)
    pub fn poll_for(s: &MediaStream, cond: impl Fn(&MediaStream) -> bool) -> bool {
        poll(|| cond(s))
    }

    pub fn is_prepared(s: &MediaStream) -> bool {
        s.is_prepared()
    }

    pub fn has_frame(s: &MediaStream) -> bool {
        width(s) > 0
    }

    pub fn not_seeking(s: &MediaStream) -> bool {
        !s.is_seeking()
    }

    pub fn has_error(s: &MediaStream) -> bool {
        s.error().is_some()
    }

    pub fn is_ended(s: &MediaStream) -> bool {
        s.is_ended()
    }

    pub fn has_played(s: &MediaStream) -> bool {
        s.timestamp() > 200000
    }

    pub fn path(name: &str) -> String {
        format!("{}/{name}", DIR.with_borrow(|d| d.clone().unwrap()))
    }

    pub fn set_filename(s: &MediaStream, path: &str) {
        file(s).set_filename(Some(path));
    }

    /// A new player on the file name, muted
    pub fn open_new(name: &str) -> MediaStream {
        let stream = media_player_new();
        stream.set_muted(true);
        set_filename(&stream, &path(name));
        stream
    }

    pub fn height(s: &MediaStream) -> i32 {
        s.intrinsic_height()
    }

    pub fn ratio(s: &MediaStream) -> f64 {
        s.intrinsic_aspect_ratio()
    }

    pub fn timestamp(s: &MediaStream) -> i64 {
        s.timestamp()
    }

    pub fn playing(s: &MediaStream) -> bool {
        s.is_playing()
    }

    pub fn track(s: &MediaStream, kind: MediaTrack) -> Option<i32> {
        media_player_get_track(s, kind)
    }

    pub fn set_track(s: &MediaStream, kind: MediaTrack, index: i32) {
        media_player_set_track(s, kind, index)
    }

    pub fn cycle(s: &MediaStream, kind: MediaTrack) -> bool {
        media_player_cycle_track(s, kind)
    }

    pub fn subtitle(s: &MediaStream) -> Option<String> {
        media_player_subtitle(s)
    }

    /// Spin until the subtitle shown is text (None: none shown)
    pub fn poll_subtitle(s: &MediaStream, text: Option<&str>) -> bool {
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
    #[cfg(not(have_gstreamer))]
    skip("no GStreamer");
    #[cfg(have_gstreamer)]
    {
        if !media_ready() {
            skip("no plugins to make the media files");
            return;
        }
        use played::*;
        let watcher = glib::Object::new::<glib::Object>();
        CHANGED.set(0);
        let s = &open_new("movie.mkv");
        connect_changed(s, &watcher);
        assert!(poll_for(s, is_prepared));
        assert_eq!(CHANGED.get(), 1);
        assert!(s.has_audio());
        assert!(s.has_video());
        assert!(s.is_seekable());
        assert_eq!(s.duration(), 4 * SECOND);
        assert_labels(s, MediaTrack::Audio, "English - Main|French - Commentary");
        // The embedded track, then the files beside: "<base>.srt" first, the
        // first file shown from the start
        assert_labels(s, MediaTrack::Subtitle, "German|movie.srt|movie.fr.srt");
        assert_eq!(track(s, MediaTrack::Audio), Some(0));
        assert_eq!(track(s, MediaTrack::Subtitle), Some(1));
        assert!(poll_for(s, has_frame));
        assert_eq!(width(s), 64);
        assert_eq!(height(s), 48);
        assert_close(ratio(s), 64.0 / 48.0);
        let image = s.current_image().downcast::<gtk4::gdk::Texture>().expect("a texture");
        assert_eq!(image.width(), 64);

        // A seek while paused
        s.seek(1500000);
        assert!(s.is_seeking());
        assert!(poll_for(s, not_seeking));
        assert_eq!(timestamp(s), 1500000);
        // The first file's subtitle of that time
        assert!(poll_subtitle(s, Some("Subtitle one")));

        // Subtitles while paused: the embedded track, off, the embedded
        // track again, another file (a reload); their texts in switch()
        set_track(s, MediaTrack::Subtitle, 0);
        assert_eq!(CHANGED.get(), 2);
        assert_eq!(track(s, MediaTrack::Subtitle), Some(0));
        set_track(s, MediaTrack::Subtitle, -1);
        assert_eq!(track(s, MediaTrack::Subtitle), None);
        assert_eq!(subtitle(s), None);
        assert_eq!(CHANGED.get(), 3);
        assert!(poll_for(s, not_seeking));
        spin(200);
        assert_eq!(subtitle(s), None);
        // (The text streams stay on with subtitles off: from off, another
        // file reloads with every text stream, the embedded one listed.)
        set_track(s, MediaTrack::Subtitle, 0);
        assert!(poll_for(s, not_seeking));
        spin(200);
        let wanted = CHANGED.get() + 2; // set, then the reload done
        set_track(s, MediaTrack::Subtitle, 2);
        assert!(poll_for(s, |_| CHANGED.get() >= wanted));
        spin(300);
        assert_eq!(timestamp(s), 1500000);
        assert_labels(s, MediaTrack::Subtitle, "German|movie.srt|movie.fr.srt");
        assert_eq!(track(s, MediaTrack::Subtitle), Some(2));
        assert!(poll_subtitle(s, Some("Sous-titre one")));
        // Out of range: nothing
        let mut before = CHANGED.get();
        set_track(s, MediaTrack::Subtitle, 3);
        set_track(s, MediaTrack::Audio, 2);
        set_track(s, MediaTrack::Audio, -1);
        assert_eq!(CHANGED.get(), before);
        assert_eq!(track(s, MediaTrack::Subtitle), Some(2));
        // Cycled: after the last, off, then the first
        assert!(cycle(s, MediaTrack::Subtitle));
        assert_eq!(track(s, MediaTrack::Subtitle), None);
        assert_eq!(subtitle(s), None);
        assert!(cycle(s, MediaTrack::Subtitle));
        assert_eq!(track(s, MediaTrack::Subtitle), Some(0));
        assert!(poll_for(s, not_seeking));
        spin(200);

        // A play: the timestamp moves, then paused
        s.play();
        assert!(playing(s));
        s.seek(0);
        assert!(poll_for(s, has_played));
        s.pause();
        assert!(!playing(s));

        // The audio tracks (the next seek after a play: GStreamer deadlocks
        // on a seek after a change of audio track while paused)
        s.play();
        set_track(s, MediaTrack::Audio, 1);
        assert_eq!(track(s, MediaTrack::Audio), Some(1));
        assert!(cycle(s, MediaTrack::Audio));
        assert_eq!(track(s, MediaTrack::Audio), Some(0));

        // To the end
        s.seek(3600000);
        assert!(poll_for(s, is_ended));
        assert!(!playing(s));
        assert_eq!(timestamp(s), 4 * SECOND);

        // Cleared: no tracks, no frame
        before = CHANGED.get();
        file(s).clear();
        assert_eq!(CHANGED.get(), before + 1);
        assert!(!is_prepared(s));
        assert_labels(s, MediaTrack::Audio, "");
        assert_labels(s, MediaTrack::Subtitle, "");
        assert_eq!(track(s, MediaTrack::Subtitle), None);
        assert_eq!(width(s), 0);
        assert_eq!(subtitle(s), None);
        s.play();
        assert!(!playing(s));

        // The watcher gone: not called any more
        let s = &open_new("movie.mkv");
        connect_changed(s, &watcher);
        drop(watcher);
        before = CHANGED.get();
        assert!(poll_for(s, is_prepared));
        assert_eq!(CHANGED.get(), before);
    }
}

/// A clip with a subtitle file of two cues and gaps: each shown at its
/// time only, while paused and while playing, markup kept, plain text
/// escaped; off and on again
fn cues() {
    if no_display() {
        return;
    }
    #[cfg(not(have_gstreamer))]
    skip("no GStreamer");
    #[cfg(have_gstreamer)]
    {
        if !media_ready() {
            skip("no plugins to make the media files");
            return;
        }
        use gtk4::prelude::*;
        use played::*;
        let dir = path("gap");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(path("clip.mkv"), format!("{dir}/clip.mkv")).unwrap();
        std::fs::write(
            format!("{dir}/clip.srt"),
            crate::support::media_test_files::media_test_srt_body(
                "1\n00:00:00,500 --> 00:00:01,000\n<i>Gap</i> one\n\n\
                        2\n00:00:02,000 --> 00:00:02,500\nTwo & more\n\n",
            ),
        )
        .unwrap();
        let stream = open_new("gap/clip.mkv");
        let s = &stream;
        assert!(poll_for(s, is_prepared));
        assert_labels(s, MediaTrack::Subtitle, "clip.srt");
        assert_eq!(track(s, MediaTrack::Subtitle), Some(0));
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
        set_track(s, MediaTrack::Subtitle, -1);
        assert_eq!(subtitle(s), None);
        spin(200);
        assert_eq!(subtitle(s), None);
        set_track(s, MediaTrack::Subtitle, 0);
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
    #[cfg(not(have_gstreamer))]
    skip("no GStreamer");
    #[cfg(have_gstreamer)]
    {
        if !media_ready() {
            skip("no plugins to make the media files");
            return;
        }
        use gtk4::prelude::*;
        use played::*;
        let stream = open_new("movie.mkv");
        let s = &stream;
        assert!(poll_for(s, is_prepared));
        assert_eq!(track(s, MediaTrack::Subtitle), Some(1));
        stream.seek(2 * SECOND);
        assert!(poll_for(s, not_seeking));
        assert!(poll_subtitle(s, Some("Subtitle two")));
        let settle = || {
            assert!(poll_for(s, not_seeking));
            spin(200);
        };
        // The embedded track, off, the embedded track again
        set_track(s, MediaTrack::Subtitle, 0);
        assert!(poll_subtitle(s, Some("Untertitel two")));
        settle();
        set_track(s, MediaTrack::Subtitle, -1);
        assert_eq!(subtitle(s), None);
        settle();
        assert_eq!(subtitle(s), None);
        set_track(s, MediaTrack::Subtitle, 0);
        assert!(poll_subtitle(s, Some("Untertitel two")));
        settle();
        // Another file: reloaded at the same place
        set_track(s, MediaTrack::Subtitle, 2);
        assert!(poll_subtitle(s, Some("Sous-titre two")));
        settle();
        assert_eq!(timestamp(s), 2 * SECOND);
        assert_eq!(track(s, MediaTrack::Subtitle), Some(2));
        // Back to the embedded track, then the first file (a reload)
        set_track(s, MediaTrack::Subtitle, 0);
        assert!(poll_subtitle(s, Some("Untertitel two")));
        settle();
        set_track(s, MediaTrack::Subtitle, 1);
        assert!(poll_subtitle(s, Some("Subtitle two")));
        settle();
        assert_eq!(timestamp(s), 2 * SECOND);
        // Off, then played from the start: nothing shown; on while playing:
        // the next cue shown
        set_track(s, MediaTrack::Subtitle, -1);
        assert_eq!(subtitle(s), None);
        stream.seek(0);
        assert!(poll_for(s, not_seeking));
        stream.play();
        spin(300);
        assert_eq!(subtitle(s), None);
        set_track(s, MediaTrack::Subtitle, 0);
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
    #[cfg(not(have_gstreamer))]
    skip("no GStreamer");
    #[cfg(have_gstreamer)]
    {
        if !media_ready() {
            skip("no plugins to make the media files");
            return;
        }
        use played::*;
        // Pixel aspect ratio 2:1: shown twice as wide
        let s = &open_new("clip.mkv");
        assert!(poll_for(s, is_prepared));
        assert!(!s.has_audio());
        assert!(s.has_video());
        assert_labels(s, MediaTrack::Audio, "");
        assert_labels(s, MediaTrack::Subtitle, "");
        assert_eq!(track(s, MediaTrack::Audio), None);
        assert!(!cycle(s, MediaTrack::Subtitle));
        assert!(poll_for(s, has_frame));
        assert_eq!(width(s), 160);
        assert_eq!(height(s), 40);
        assert_close(ratio(s), 4.0);
        // Another file in the same stream: the size goes with the old one
        set_filename(s, &path("tone.ogg"));
        assert_eq!(width(s), 0);
        assert!(poll_for(s, is_prepared));
        assert!(s.has_audio());
        assert!(!s.has_video());
        // The track named by its title tag
        assert_labels(s, MediaTrack::Audio, "Tone");
        assert_eq!(track(s, MediaTrack::Audio), Some(0));
        assert!(!cycle(s, MediaTrack::Audio));
        assert_eq!(s.current_image().intrinsic_width(), 0);

        // No tags: the track by its number
        let s = &open_new("beep.wav");
        assert!(poll_for(s, is_prepared));
        assert_labels(s, MediaTrack::Audio, "Track 1");

        // Not a video
        let s = &open_new("notes.mkv");
        assert!(poll_for(s, has_error));

        // A list of addresses under the name of a video: no server is called
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let at = format!("http://{}", server.local_addr().unwrap());
        let hls = format!("#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\n{at}/a.ts\n#EXT-X-ENDLIST\n");
        let dash = format!(
            "<?xml version=\"1.0\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" \
             mediaPresentationDuration=\"PT4S\"><BaseURL>{at}/</BaseURL><Period><AdaptationSet mimeType=\"video/mp4\">\
             <Representation id=\"1\" bandwidth=\"1000\"><BaseURL>a.mp4</BaseURL></Representation>\
             </AdaptationSet></Period></MPD>\n"
        );
        for list in [hls, dash] {
            std::fs::write(path("list.mp4"), list).unwrap();
            let s = &open_new("list.mp4");
            assert!(poll_for(s, has_error));
            spin(300);
            assert!(server.accept().is_err());
        }

        // Not a local file
        let s = &media_player_new();
        file(s).set_file(Some(&gtk4::gio::File::for_uri("http://example.invalid/movie.mkv")));
        assert_eq!(s.error().expect("an error").message(), "Only local files can be played");
    }
}
