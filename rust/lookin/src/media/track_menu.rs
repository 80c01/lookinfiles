//! Audio and subtitle track buttons of the video players (see
//! media/track_menu.rs): each opens a popover listing the tracks of a
//! media_player.rs stream, the current one marked. A button shows only when
//! there is a choice: two audio tracks or more, one subtitle track or more.
#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::media::media_player::{media_player_connect_tracks_changed, media_player_get_track,
                                media_player_set_track, media_player_track_labels, MEDIA_TRACK_AUDIO,
                                MEDIA_TRACK_SUBTITLE};
use gtk4::prelude::*;
use std::ffi::c_int;
use std::rc::Rc;

/// The stream and its buttons (a GtkMenuButton per MediaTrackKind)
struct TrackMenu {
    stream: gtk4::MediaStream,
    buttons: [gtk4::MenuButton; 2],
}

fn add_item(tm: &Rc<TrackMenu>, bx: &gtk4::Box, kind: c_int, index: c_int, label: &str, current: c_int) {
    let item = gtk4::Button::with_label(label);
    item.add_css_class("flat");
    if index == current {
        item.add_css_class("menu-item-current");
    }
    if let Some(text) = item.child().and_downcast::<gtk4::Label>() {
        text.set_xalign(0.0);
    }
    // (the menu holds the buttons: weak)
    let weak = Rc::downgrade(tm);
    item.connect_clicked(move |_| {
        let Some(tm) = weak.upgrade() else { return };
        tm.buttons[kind as usize].popdown();
        media_player_set_track(&tm.stream, kind, index);
    });
    bx.append(&item);
}

fn refresh_kind(tm: &Rc<TrackMenu>, kind: c_int) {
    let button = &tm.buttons[kind as usize];
    let labels = media_player_track_labels(&tm.stream, kind).unwrap_or_default();
    let n = labels.len();
    let audio = kind == MEDIA_TRACK_AUDIO;
    button.set_visible(if audio { n >= 2 } else { n >= 1 });
    if n == 0 {
        return;
    }
    let current = media_player_get_track(&tm.stream, kind);
    let name = match usize::try_from(current).ok().and_then(|c| labels.get(c)) {
        Some(label) => label.as_str(),
        None if audio => "-",
        None => "Off",
    };
    let what = if audio { "Audio" } else { "Subtitles" };
    button.set_label(&format!("{what}: {name}"));

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
    if !audio {
        add_item(tm, &bx, kind, -1, "Off", current);
    }
    for (i, label) in labels.iter().enumerate() {
        add_item(tm, &bx, kind, i as c_int, label, current);
    }
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_max_content_height(320);
    scroll.set_propagate_natural_height(true);
    scroll.set_propagate_natural_width(true);
    scroll.set_child(Some(&bx));
    if let Some(popover) = button.popover() {
        popover.set_child(Some(&scroll));
    }
}

fn refresh(tm: &Rc<TrackMenu>) {
    refresh_kind(tm, MEDIA_TRACK_AUDIO);
    refresh_kind(tm, MEDIA_TRACK_SUBTITLE);
}

fn kind_button_new(tooltip: &str) -> gtk4::MenuButton {
    let button = gtk4::MenuButton::new();
    button.set_has_frame(false);
    button.set_always_show_arrow(true);
    button.set_tooltip_text(Some(tooltip));
    let popover = gtk4::Popover::new();
    popover.set_has_arrow(false);
    button.set_popover(Some(&popover));
    button.set_visible(false);
    button
}

/// The "Audio: English" and "Subtitles: Off" buttons of a video player.
/// key_hints: the tooltips name the keys of the Video tab (a, s).
pub fn track_menu_new(stream: &gtk4::MediaStream, key_hints: bool) -> gtk4::Widget {
    crate::gtk_glue::adopt();
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    bx.add_css_class("track-menu");
    let audio = kind_button_new(&if key_hints { tr("Audio Track (a)") } else { tr("Audio Track") }.to_string_lossy());
    let subtitles = kind_button_new(&if key_hints { tr("Subtitles (s)") } else { tr("Subtitles") }.to_string_lossy());
    bx.append(&audio);
    bx.append(&subtitles);
    let tm = Rc::new(TrackMenu { stream: stream.clone(), buttons: [audio, subtitles] });
    // The handler keeps the menu (and its reference on the stream) while the
    // box lives
    let held = tm.clone();
    media_player_connect_tracks_changed(stream, bx.upcast_ref(), move |_| refresh(&held));
    refresh(&tm);
    bx.upcast()
}
