//! Unit tests of track_menu (rust/lookin/src/media/track_menu.rs) on real
//! media_player streams: the buttons shown only when there is a choice, the
//! tooltips with and without the keys; with GStreamer, on files made by the
//! test (support/media_test_files.rs, silent): their labels ("Audio:
//! English - Main", "Subtitles: movie.srt", "Subtitles: Off"), the
//! popovers' items (Off first for subtitles, the current one marked), an
//! item clicked setting the track and closing the popover, a change of
//! tracks followed. Needs a display: skipped without one; the GStreamer part
//! skipped without GStreamer or its plugins.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{all_of, click, first, has_class, last, to, tooltip, visible, window};
use crate::support::media_test_files::{media_test_init, media_test_make, MediaTestKind};
use crate::support::{poll, setenv, skip, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{Button, MenuButton};
use lookin::media::media_player::{media_player_get_track, media_player_new, media_player_set_track,
                                  MEDIA_TRACK_AUDIO, MEDIA_TRACK_SUBTITLE};
use lookin::media::track_menu::track_menu_new;

pub const SUITE: Suite = Suite {
    name: "track_menu",
    display: true,
    cases: &[("buttons", buttons), ("movie", movie)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

/// Spin until the button's label is text (at most 10 s)
fn poll_label(button: &MenuButton, text: &str) {
    poll(|| button.label().as_deref() == Some(text));
    assert_eq!(button.label().as_deref(), Some(text));
}

/// The items of a button's popover
fn items_of(button: &MenuButton) -> Vec<Button> {
    all_of(button.popover().expect("a popover").child().expect("the items"))
}

fn buttons() {
    if no_display() {
        return;
    }
    // No file (or no GStreamer): nothing to choose
    let stream = media_player_new();
    let menu = track_menu_new(&stream, true);
    let win = window(&menu);
    assert!(has_class(&menu, "track-menu"));
    let (audio, subs) = (first(&menu), last(&menu));
    assert_eq!(tooltip(&audio).as_deref(), Some("Audio Track (a)"));
    assert_eq!(tooltip(&subs).as_deref(), Some("Subtitles (s)"));
    assert!(!visible(&audio));
    assert!(!visible(&subs));
    win.destroy();
    spin(30);
    // Without the keys, on what is not a player
    let keyless = track_menu_new(gtk4::MediaFile::new().upcast_ref(), false);
    assert_eq!(tooltip(first(&keyless)).as_deref(), Some("Audio Track"));
    assert_eq!(tooltip(last(&keyless)).as_deref(), Some("Subtitles"));
    assert!(!visible(first(&keyless)));
}

fn movie() {
    if no_display() {
        return;
    }
    if !media_test_init() {
        skip("no GStreamer or no plugins to make the media files");
        return;
    }
    let dir = tmp_dir("test-track-menu-XXXXXX").to_str().unwrap().to_string();
    let movie = media_test_make(&dir, MediaTestKind::Movie);
    let tone = media_test_make(&dir, MediaTestKind::Tone);
    let (Some(movie), Some(tone)) = (movie, tone) else {
        skip("the media files could not be made");
        return;
    };
    let stream = media_player_new();
    stream.set_muted(true);
    let menu = track_menu_new(&stream, true);
    let win = window(&menu);
    let (audio, subs): (&MenuButton, &MenuButton) = (&to(first(&menu)), &to(last(&menu)));
    let set_file = |path: &str| stream.downcast_ref::<gtk4::MediaFile>().unwrap().set_filename(Some(path));
    // Two audio tracks; one embedded subtitle track and two files beside,
    // the first file shown
    set_file(&movie);
    assert!(poll(|| visible(audio)));
    assert!(visible(subs));
    poll_label(audio, "Audio: English - Main");
    poll_label(subs, "Subtitles: movie.srt");
    let items = items_of(subs);
    assert_eq!(items.len(), 4);
    assert_eq!(items[0].label().as_deref(), Some("Off"));
    assert_eq!(items[1].label().as_deref(), Some("German"));
    assert_eq!(items[2].label().as_deref(), Some("movie.srt"));
    assert_eq!(items[3].label().as_deref(), Some("movie.fr.srt"));
    assert!(!has_class(&items[0], "menu-item-current"));
    assert!(has_class(&items[2], "menu-item-current"));
    assert_eq!(to::<gtk4::Label>(items[1].child().unwrap()).xalign(), 0.0);
    // Off chosen: set on the stream, the popover closed
    subs.popup();
    spin(50);
    click(&items[0]);
    spin(50);
    assert_eq!(media_player_get_track(&stream, MEDIA_TRACK_SUBTITLE), -1);
    poll_label(subs, "Subtitles: Off");
    assert!(!visible(subs.popover().unwrap()));
    let items = items_of(subs);
    assert!(has_class(&items[0], "menu-item-current"));
    // The audio items: no Off, the current one marked
    let items = items_of(audio);
    assert_eq!(items.len(), 2);
    assert!(has_class(&items[0], "menu-item-current"));
    assert_eq!(items[1].label().as_deref(), Some("French - Commentary"));
    click(&items[1]);
    assert_eq!(media_player_get_track(&stream, MEDIA_TRACK_AUDIO), 1);
    poll_label(audio, "Audio: French - Commentary");
    // A change made elsewhere followed
    stream.play();
    media_player_set_track(&stream, MEDIA_TRACK_AUDIO, 0);
    poll_label(audio, "Audio: English - Main");
    stream.pause();
    // One audio track, no subtitles: nothing to choose
    set_file(&tone);
    poll(|| stream.is_prepared());
    spin(100);
    assert!(!visible(audio));
    assert!(!visible(subs));
    win.destroy();
    spin(30);
    drop(menu);
    drop(stream);
    let ok = std::process::Command::new("rm").args(["-rf", &dir]).status().map(|s| s.success()).unwrap_or(false);
    if !ok {
        eprintln!("{dir} not removed");
    }
}
