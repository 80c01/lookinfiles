//! Unit tests of track_menu (rust/lookin/src/media/track_menu.rs) on real
//! media_player streams: the buttons shown only when there is a choice, the
//! tooltips with and without the keys; with GStreamer, on files made by the
//! test (support/media_test_files.rs, silent): their labels ("Audio:
//! English - Main", "Subtitles: movie.srt", "Subtitles: Off"), the
//! popovers' items (Off first for subtitles, the current one marked), an
//! item clicked setting the track and closing the popover, a change of
//! tracks followed. Needs a display: skipped without one; the GStreamer part
//! skipped without GStreamer or its plugins.

use crate::support::display::{no_display, window};
use crate::support::media_test_files::{media_test_init, media_test_make, MediaTestKind};
use crate::support::{borrowed, iterate, setenv, skip, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::prelude::*;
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

type W = *mut g::GtkWidget;

fn now() -> i64 {
    // SAFETY: a plain GLib call
    unsafe { glib::g_get_monotonic_time() }
}

fn spin(ms: i64) {
    let end = now() + ms * 1000;
    while now() < end {
        if !iterate(false) {
            // SAFETY: a plain GLib call
            unsafe { glib::g_usleep(1000) };
        }
    }
}

fn button_label(button: W) -> Option<String> {
    // SAFETY: a live menu button
    unsafe { borrowed(g::gtk_menu_button_get_label(button.cast())).map(str::to_string) }
}

/// Spin until the button's label is text (at most 10 s)
fn poll_label(button: W, text: &str) {
    let end = now() + 10_000_000;
    while button_label(button).as_deref() != Some(text) && now() < end {
        if !iterate(false) {
            // SAFETY: a plain GLib call
            unsafe { glib::g_usleep(1000) };
        }
    }
    assert_eq!(button_label(button).as_deref(), Some(text));
}

fn visible(w: W) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn visible_soon(w: W) -> bool {
    let end = now() + 10_000_000;
    while !visible(w) && now() < end {
        if !iterate(false) {
            // SAFETY: a plain GLib call
            unsafe { glib::g_usleep(1000) };
        }
    }
    visible(w)
}

fn is_a(w: W, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

/// The items of a button's popover
fn items_of(button: W) -> Vec<W> {
    let mut items = Vec::new();
    // SAFETY: a live menu button and its popover's widgets
    unsafe {
        let scroll = g::gtk_popover_get_child(g::gtk_menu_button_get_popover(button.cast()));
        if scroll.is_null() {
            return items;
        }
        let mut bx = g::gtk_scrolled_window_get_child(scroll.cast());
        if is_a(bx, g::gtk_viewport_get_type()) {
            bx = g::gtk_viewport_get_child(bx.cast());
        }
        let mut i = g::gtk_widget_get_first_child(bx);
        while !i.is_null() {
            items.push(i);
            i = g::gtk_widget_get_next_sibling(i);
        }
    }
    items
}

fn tooltip(w: W) -> Option<String> {
    // SAFETY: a live widget
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)).map(str::to_string) }
}

fn has_class(w: W, class: &std::ffi::CStr) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_css_class(w, class.as_ptr()) != 0 }
}

fn label_of(b: W) -> Option<String> {
    // SAFETY: a live button
    unsafe { borrowed(g::gtk_button_get_label(b.cast())).map(str::to_string) }
}

fn first_child(w: W) -> W {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_first_child(w) }
}

fn last_child(w: W) -> W {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_last_child(w) }
}

fn buttons() {
    if no_display() {
        return;
    }
    // No file (or no GStreamer): nothing to choose
    let stream = media_player_new();
    let menu_ref = track_menu_new(&stream, true);
    let menu = menu_ref.as_ptr() as W;
    // SAFETY: a widget without a parent
    let win = unsafe { window(menu) };
    assert!(has_class(menu, c"track-menu"));
    let audio = first_child(menu);
    let subs = last_child(menu);
    assert_eq!(tooltip(audio).as_deref(), Some("Audio Track (a)"));
    assert_eq!(tooltip(subs).as_deref(), Some("Subtitles (s)"));
    assert!(!visible(audio));
    assert!(!visible(subs));
    // SAFETY: our window
    unsafe { g::gtk_window_destroy(win.cast()) };
    spin(30);
    // Without the keys, on what is not a player
    // SAFETY: GTK is started; our references, dropped here
    unsafe {
        let plain: *mut g::GtkMediaStream = g::gtk_media_file_new().cast();
        let keyless_ref = track_menu_new(&gtk4::glib::translate::from_glib_none(plain), false);
        let keyless = keyless_ref.as_ptr() as W;
        assert_eq!(tooltip(first_child(keyless)).as_deref(), Some("Audio Track"));
        assert_eq!(tooltip(last_child(keyless)).as_deref(), Some("Subtitles"));
        assert!(!visible(first_child(keyless)));
        drop(keyless_ref);
        gobject::g_object_unref(plain.cast());
        drop(stream);
    }
}

fn click(b: W) {
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(b.cast(), c"clicked".as_ptr()) };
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
    let stream_ref = media_player_new();
    let stream = stream_ref.as_ptr();
    stream_ref.set_muted(true);
    let menu_ref = track_menu_new(&stream_ref, true);
    let menu = menu_ref.as_ptr() as W;
    // SAFETY: a widget without a parent
    let win = unsafe { window(menu) };
    let audio = first_child(menu);
    let subs = last_child(menu);
    let set_file = |path: &str| {
        let c = crate::support::cstr(path);
        // SAFETY: a player, a GtkMediaFile
        unsafe { g::gtk_media_file_set_filename(stream.cast(), c.as_ptr()) };
    };
    // Two audio tracks; one embedded subtitle track and two files beside,
    // the first file shown
    set_file(&movie);
    assert!(visible_soon(audio));
    assert!(visible(subs));
    poll_label(audio, "Audio: English - Main");
    poll_label(subs, "Subtitles: movie.srt");
    let items = items_of(subs);
    assert_eq!(items.len(), 4);
    assert_eq!(label_of(items[0]).as_deref(), Some("Off"));
    assert_eq!(label_of(items[1]).as_deref(), Some("German"));
    assert_eq!(label_of(items[2]).as_deref(), Some("movie.srt"));
    assert_eq!(label_of(items[3]).as_deref(), Some("movie.fr.srt"));
    assert!(!has_class(items[0], c"menu-item-current"));
    assert!(has_class(items[2], c"menu-item-current"));
    // SAFETY: a live button and its label
    unsafe {
        let text = g::gtk_button_get_child(items[1].cast());
        assert_eq!(g::gtk_label_get_xalign(text.cast()), 0.0);
    }
    // Off chosen: set on the stream, the popover closed
    // SAFETY: a live menu button
    unsafe { g::gtk_menu_button_popup(subs.cast()) };
    spin(50);
    click(items[0]);
    spin(50);
    // SAFETY: a player
    assert_eq!(media_player_get_track(&stream_ref, MEDIA_TRACK_SUBTITLE), -1);
    poll_label(subs, "Subtitles: Off");
    // SAFETY: a live menu button
    assert!(!visible(unsafe { g::gtk_menu_button_get_popover(subs.cast()) }.cast()));
    let items = items_of(subs);
    assert!(has_class(items[0], c"menu-item-current"));
    // The audio items: no Off, the current one marked
    let items = items_of(audio);
    assert_eq!(items.len(), 2);
    assert!(has_class(items[0], c"menu-item-current"));
    assert_eq!(label_of(items[1]).as_deref(), Some("French - Commentary"));
    click(items[1]);
    // SAFETY: a player
    assert_eq!(media_player_get_track(&stream_ref, MEDIA_TRACK_AUDIO), 1);
    poll_label(audio, "Audio: French - Commentary");
    // A change made elsewhere followed
    // SAFETY: a player
    unsafe {
        g::gtk_media_stream_play(stream);
        media_player_set_track(&stream_ref, MEDIA_TRACK_AUDIO, 0);
    }
    poll_label(audio, "Audio: English - Main");
    // SAFETY: a player
    unsafe { g::gtk_media_stream_pause(stream) };
    // One audio track, no subtitles: nothing to choose
    set_file(&tone);
    let end = now() + 10_000_000;
    // SAFETY: a live stream
    while unsafe { g::gtk_media_stream_is_prepared(stream) } == 0 && now() < end {
        if !iterate(false) {
            // SAFETY: a plain GLib call
            unsafe { glib::g_usleep(1000) };
        }
    }
    spin(100);
    assert!(!visible(audio));
    assert!(!visible(subs));
    // SAFETY: our window and stream
    unsafe {
        g::gtk_window_destroy(win.cast());
        spin(30);
    }
    drop(menu_ref);
    drop(stream_ref);
    let ok = std::process::Command::new("rm").args(["-rf", &dir]).status().map(|s| s.success()).unwrap_or(false);
    if !ok {
        eprintln!("{dir} not removed");
    }
}
