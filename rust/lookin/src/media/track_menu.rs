//! Audio and subtitle track buttons of the video players (see
//! media/track_menu.rs): each opens a popover listing the tracks of a
//! media_player.rs stream, the current one marked. A button shows only when
//! there is a choice: two audio tracks or more, one subtitle track or more.
#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::media::media_player::MediaTrack;
use crate::media::media_player::{
    media_player_connect_tracks_changed, media_player_get_track, media_player_set_track, media_player_track_labels,
};
use gtk4::prelude::*;
use std::rc::Rc;

/// The stream and its buttons (a GtkMenuButton per MediaTrackKind)
struct TrackMenu {
    stream: gtk4::MediaStream,
    buttons: [gtk4::MenuButton; 2],
}

impl TrackMenu {
    fn add_item(self: &Rc<Self>, bx: &gtk4::Box, kind: MediaTrack, index: i32, label: &str, current: bool) {
        let item = gtk4::Button::with_label(label);
        item.add_css_class("flat");
        if current {
            item.add_css_class("menu-item-current");
        }
        if let Some(text) = item.child().and_downcast::<gtk4::Label>() {
            text.set_xalign(0.0);
        }
        // (the menu holds the buttons: weak)
        let weak = Rc::downgrade(self);
        item.connect_clicked(move |_| {
            let Some(tm) = weak.upgrade() else { return };
            tm.buttons[kind as usize].popdown();
            media_player_set_track(&tm.stream, kind, index);
        });
        bx.append(&item);
    }

    fn refresh_kind(self: &Rc<Self>, kind: MediaTrack) {
        let button = &self.buttons[kind as usize];
        let labels = media_player_track_labels(&self.stream, kind).unwrap_or_default();
        let n = labels.len();
        let audio = kind == MediaTrack::Audio;
        button.set_visible(if audio { n >= 2 } else { n >= 1 });
        if n == 0 {
            return;
        }
        let current = media_player_get_track(&self.stream, kind);
        let name = match current.and_then(|c| usize::try_from(c).ok()).and_then(|c| labels.get(c)) {
            Some(label) => label.as_str(),
            None if audio => "-",
            None => "Off",
        };
        let what = if audio { "Audio" } else { "Subtitles" };
        button.set_label(&format!("{what}: {name}"));

        let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
        if !audio {
            self.add_item(&bx, kind, -1, "Off", current.is_none());
        }
        for (i, label) in labels.iter().enumerate() {
            self.add_item(&bx, kind, i as i32, label, current == Some(i as i32));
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

    fn refresh(self: &Rc<Self>) {
        self.refresh_kind(MediaTrack::Audio);
        self.refresh_kind(MediaTrack::Subtitle);
    }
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
    let audio = kind_button_new(if key_hints { tr("Audio Track (a)") } else { tr("Audio Track") }.as_str());
    let subtitles = kind_button_new(if key_hints { tr("Subtitles (s)") } else { tr("Subtitles") }.as_str());
    bx.append(&audio);
    bx.append(&subtitles);
    let tm = Rc::new(TrackMenu { stream: stream.clone(), buttons: [audio, subtitles] });
    // The handler keeps the menu (and its reference on the stream) while the
    // box lives
    let held = tm.clone();
    media_player_connect_tracks_changed(stream, bx.upcast_ref(), move |_| held.refresh());
    tm.refresh();
    bx.upcast()
}
