//! Video player stream on GStreamer playbin (see media/media_player.rs):
//! a GtkMediaFile that plays with playbin and lets the user choose the
//! audio track (language) and the subtitles, those of the file and the
//! subtitle files beside it. The subtitles come as text from an appsink
//! (playbin's text-sink, so no subtitleoverlay in the pipeline) and are
//! drawn over the frame by the paintable. Built without GStreamer, a plain
//! GtkMediaFile with no choice of tracks.

use gtk4::glib;
use gtk4::prelude::*;

/// The kind of a track
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MediaTrack {
    Audio,
    Subtitle,
}

#[cfg(have_gstreamer)]
mod player {
    use crate::gettext::tr;
    use crate::media::media_player::MediaTrack;
    use crate::media::media_tracks::{media_track_label, subtitle_files};
    use crate::media::subtitle_cues::{subtitle_markup, SubtitleCues};
    use crate::theme::fonts::FontRole;
    use crate::theme::fonts::FONT_SCALE_SMALL;
    use crate::theme::palette::{rgb, PAL_FG_BRIGHT, PAL_SHADOW};
    use gstreamer as gst;
    use gstreamer::prelude::*;
    use gstreamer_app as gst_app;
    use gstreamer_video as gst_video;
    use gstreamer_video::prelude::*;
    use gtk4::gdk;
    use gtk4::gio;
    use gtk4::glib;
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;
    use gtk4::{graphene, gsk, pango};
    use std::cell::{Cell, RefCell};

    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    const TICK_MS: u64 = 100;
    const MAX_DIR_ENTRIES: usize = 20000; // scanned for subtitle files
    const USECOND: i64 = 1000; // ns
    const SUB_SIZE_RATIO: f64 = 0.055; // subtitle text size, of the picture's height
    const SUB_PAD_RATIO: f64 = 0.35; // box padding, of the text size
    const SUB_MARGIN_RATIO: f64 = 0.04; // box to the bottom edge, of the picture's height
    const SUB_BOX_ALPHA: f32 = 0.6;

    /// gst_tag_get_language_name() of gstreamer-tag, which no crate binds
    mod gst_tag {
        use std::ffi::{c_char, CStr, CString};

        extern "C" {
            fn gst_tag_get_language_name(language_code: *const c_char) -> *const c_char;
        }

        /// The name of an ISO 639 language code in the user's language
        pub fn language_name(code: &str) -> Option<String> {
            let code = CString::new(code).ok()?;
            // SAFETY: a C string; GStreamer returns NULL or a static string
            unsafe {
                let name = gst_tag_get_language_name(code.as_ptr());
                (!name.is_null()).then(|| CStr::from_ptr(name).to_string_lossy().into_owned())
            }
        }
    }

    /// The frame decoded in the streaming thread, not shown yet
    #[derive(Default)]
    pub struct Next {
        frame: Option<gdk::Texture>,
        width: i32, // its displayed size (pixel aspect ratio applied)
        height: i32,
        queued: bool,
    }

    /// The subtitle cues, written by the streaming thread of the text sink
    #[derive(Default)]
    pub struct TextState {
        cues: SubtitleCues,
        epoch: u64,     // flushes and stream starts the text sink saw
        min_epoch: u64, // cues of an earlier epoch are of a track left: dropped
        queued: bool,   // a refresh of the shown subtitle is queued
    }

    /// The layout of the shown subtitle and what it was made for (markup,
    /// width, size in Pango units, font family)
    type LayoutKey = (String, i32, i32, String);

    /// A mapped video frame: the bytes of a texture, unmapped with it
    struct FrameBytes {
        frame: gst_video::VideoFrame<gst_video::video_frame::Readable>,
        size: usize,
    }

    impl AsRef<[u8]> for FrameBytes {
        fn as_ref(&self) -> &[u8] {
            let data = self.frame.plane_data(0).unwrap_or_default();
            &data[..self.size.min(data.len())]
        }
    }

    pub mod imp {
        use super::*;

        #[derive(Default)]
        pub struct MediaPlayer {
            pub playbin: RefCell<Option<gst::Element>>, // None until the first file, or when GStreamer has no playbin
            pub bus_watch: RefCell<Option<gst::bus::BusWatchGuard>>,
            pub tick: RefCell<Option<glib::SourceId>>,
            pub next: Arc<Mutex<Next>>,               // the streaming thread writes it
            pub frame: RefCell<Option<gdk::Texture>>, // shown
            pub width: Cell<i32>,
            pub height: Cell<i32>,
            pub opened: Cell<bool>, // a file is loaded in playbin
            pub eos: Cell<bool>,
            pub seeking: Cell<bool>,      // a seek of gtk_media_stream_seek()
            pub reloading: Cell<bool>,    // reopened with another subtitle file
            pub restore_seek: Cell<bool>, // after a reload: back to restore_pos
            pub restore_pos: Cell<i64>,   // ns
            pub restore_play: Cell<bool>,
            pub dir: RefCell<Option<PathBuf>>,        // directory of the file
            pub sub_files: RefCell<Vec<Vec<u8>>>,     // subtitle files beside it (names in dir)
            pub sub_file_loaded: Cell<Option<usize>>, // index in sub_files set as playbin's suburi
            pub sub_uri_loaded: RefCell<Option<String>>,
            pub sel_embedded: Cell<i32>,           // subtitles chosen: a stream of the file,
            pub sel_file: Cell<i32>,               // or a subtitle file, or neither (-1: off)
            pub text: Arc<Mutex<TextState>>,       // the text sink's streaming thread writes it
            pub subtitle: RefCell<Option<String>>, // markup drawn over the frame
            pub sub_layout: RefCell<Option<(LayoutKey, pango::Layout)>>,
            pub text_sink: RefCell<Option<gst::Element>>, // the appsink in playbin's text sink, locked in PLAYING
        }

        #[glib::object_subclass]
        impl ObjectSubclass for MediaPlayer {
            const NAME: &'static str = "MediaPlayer";
            type Type = super::MediaPlayer;
            type ParentType = gtk4::MediaFile;
            type Interfaces = (gdk::Paintable,);
        }

        impl ObjectImpl for MediaPlayer {
            fn signals() -> &'static [glib::subclass::Signal] {
                static SIGNALS: std::sync::OnceLock<Vec<glib::subclass::Signal>> = std::sync::OnceLock::new();
                SIGNALS.get_or_init(|| vec![glib::subclass::Signal::builder("tracks-changed").run_last().build()])
            }

            fn constructed(&self) {
                self.parent_constructed();
                self.sub_file_loaded.set(None);
                self.sel_embedded.set(-1);
                self.sel_file.set(-1);
            }

            fn dispose(&self) {
                stop_tick(self);
                release_playbin(self);
                clear_frames(self);
            }
        }

        impl MediaStreamImpl for MediaPlayer {
            fn play(&self) -> bool {
                player_play(self)
            }

            fn pause(&self) {
                player_pause(self)
            }

            fn seek(&self, timestamp: i64) {
                player_seek(self, timestamp)
            }

            fn update_audio(&self, muted: bool, volume: f64) {
                if let Some(playbin) = playbin(self) {
                    set_audio(&playbin, muted, volume);
                }
            }
        }

        impl MediaFileImpl for MediaPlayer {
            fn open(&self) {
                player_open(self)
            }

            fn close(&self) {
                player_close(self)
            }
        }

        impl PaintableImpl for MediaPlayer {
            fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
                let frame = self.frame.borrow().clone();
                if let Some(frame) = frame {
                    frame.snapshot(snapshot, width, height);
                    draw_subtitle(self, snapshot, width, height);
                }
            }

            fn current_image(&self) -> gdk::Paintable {
                if let Some(frame) = self.frame.borrow().as_ref() {
                    return frame.clone().upcast();
                }
                gdk::Paintable::new_empty(self.width.get(), self.height.get())
            }

            fn intrinsic_width(&self) -> i32 {
                self.width.get()
            }

            fn intrinsic_height(&self) -> i32 {
                self.height.get()
            }

            fn intrinsic_aspect_ratio(&self) -> f64 {
                if self.height.get() > 0 {
                    self.width.get() as f64 / self.height.get() as f64
                } else {
                    0.0
                }
            }
        }
    }

    glib::wrapper! {
        pub struct MediaPlayer(ObjectSubclass<imp::MediaPlayer>)
            @extends gtk4::MediaFile, gtk4::MediaStream, @implements gdk::Paintable;
    }

    type Imp = imp::MediaPlayer;

    fn playbin(p: &Imp) -> Option<gst::Element> {
        p.playbin.borrow().clone()
    }

    fn emit_tracks_changed(p: &Imp) {
        p.obj().emit_by_name::<()>("tracks-changed", &[]);
    }

    /// The volume slider is perceptual, playbin's volume linear
    fn set_audio(playbin: &gst::Element, muted: bool, volume: f64) {
        playbin.set_property("mute", muted);
        playbin.set_property("volume", volume * volume * volume);
    }

    // --- Frames: decoded in the streaming thread, shown in the main loop ---

    fn show_next_frame(p: &Imp) {
        let (tex, w, h) = {
            let mut next = p.next.lock().unwrap();
            next.queued = false;
            (next.frame.take(), next.width, next.height)
        };
        let Some(tex) = tex else { return };
        let resized = w != p.width.get() || h != p.height.get();
        p.frame.replace(Some(tex));
        p.width.set(w);
        p.height.set(h);
        refresh_subtitle_quiet(p);
        let obj = p.obj();
        if resized {
            obj.invalidate_size();
        }
        obj.invalidate_contents();
    }

    /// Streaming thread: the sample as a texture, shown at the next idle
    ///
    /// player: a weak reference made on the main thread, only cloned (as an
    /// Arc) here: cloning the reference itself would take a strong one in
    /// this thread for a moment
    fn take_sample(next: &Mutex<Next>, player: &Arc<glib::SendWeakRef<MediaPlayer>>, sample: &gst::Sample) {
        let (Some(buffer), Some(caps)) = (sample.buffer_owned(), sample.caps()) else { return };
        let Ok(info) = gst_video::VideoInfo::from_caps(caps) else { return };
        let Ok(frame) = gst_video::VideoFrame::from_buffer_readable(buffer, &info) else { return };
        let w = frame.width() as i32;
        let h = frame.height() as i32;
        let stride = frame.plane_stride()[0] as usize;
        let size = stride.wrapping_mul((h - 1) as usize).wrapping_add(w as usize * 4);
        let bytes = glib::Bytes::from_owned(FrameBytes { frame, size });
        let tex = gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::B8g8r8a8, &bytes, stride).upcast::<gdk::Texture>();

        let par = info.par();
        let (par_n, par_d) = (par.numer(), par.denom());
        let shown_w = if par_n > 0 && par_d > 0 { (w as i64 * par_n as i64 / par_d as i64) as i32 } else { w };

        let queue = {
            let mut next = next.lock().unwrap();
            let queue = !next.queued;
            *next = Next { frame: Some(tex), width: shown_w, height: h, queued: true };
            queue
        };
        if queue {
            let player = player.clone();
            glib::idle_add_once(move || {
                if let Some(player) = player.upgrade() {
                    show_next_frame(player.imp());
                }
            });
        }
    }

    // --- Subtitles: text samples of the text sink, drawn over the frame ---

    /// The stream time of a buffer time in the segment of its sample (ns)
    fn stream_time(sample: &gst::Sample, pts: gst::ClockTime) -> i64 {
        let segment = sample.segment().and_then(|s| s.downcast_ref::<gst::ClockTime>());
        match segment.and_then(|s| s.to_stream_time_full(pts)) {
            Some(gst::format::Signed::Positive(t)) => t.nseconds() as i64,
            Some(gst::format::Signed::Negative(t)) => -(t.nseconds() as i64),
            None => pts.nseconds() as i64,
        }
    }

    /// Streaming thread: queue a refresh of the shown subtitle (state locked)
    fn queue_refresh(st: &mut TextState, player: &Arc<glib::SendWeakRef<MediaPlayer>>) {
        if st.queued {
            return;
        }
        st.queued = true;
        let player = player.clone();
        glib::idle_add_once(move || {
            if let Some(player) = player.upgrade() {
                refresh_subtitle(player.imp());
            }
        });
    }

    /// Streaming thread: a text sample kept as a cue (player as in
    /// take_sample)
    fn take_text(text: &Mutex<TextState>, player: &Arc<glib::SendWeakRef<MediaPlayer>>, sample: &gst::Sample) {
        let (Some(buffer), Some(caps)) = (sample.buffer(), sample.caps()) else { return };
        let Some(pts) = buffer.pts() else { return };
        let start = stream_time(sample, pts);
        let duration = buffer.duration().map(|d| d.nseconds() as i64);
        let is_markup = caps.structure(0).and_then(|s| s.get::<&str>("format").ok()) == Some("pango-markup");
        let Ok(map) = buffer.map_readable() else { return };
        let markup = subtitle_markup(map.as_slice(), is_markup);
        let mut st = text.lock().unwrap();
        if st.epoch < st.min_epoch {
            return;
        }
        st.cues.push(start, duration, markup);
        queue_refresh(&mut st, player);
    }

    /// Streaming thread: an event reaching the text sink. A flush or a new
    /// stream ends the data of a track left (see clear_text())
    fn text_event(text: &Mutex<TextState>, event: &gst::Event) {
        if matches!(event.type_(), gst::EventType::FlushStop | gst::EventType::StreamStart) {
            text.lock().unwrap().epoch += 1;
        }
    }

    /// Forget the cues (another track coming, a reload). gate: the track
    /// changes, the cues still on their way are of the old one: drop them
    /// until the text sink sees a flush or a stream start. A seek keeps
    /// them: they are kept by time, and the cues before the place of a seek
    /// back may not come again (subparse can still clip them with its old
    /// segment)
    fn clear_text(p: &Imp, gate: bool) {
        {
            let mut st = p.text.lock().unwrap();
            st.cues.clear();
            if gate {
                st.min_epoch = st.epoch + 1;
            }
        }
        if p.subtitle.replace(None).is_some() {
            p.obj().invalidate_contents();
        }
    }

    /// The subtitle to show now (None: subtitles off or none at this time)
    fn current_subtitle(p: &Imp) -> Option<String> {
        if (p.sel_embedded.get() < 0 && p.sel_file.get() < 0) || p.reloading.get() {
            return None;
        }
        let playbin = playbin(p)?;
        let pos = position(&playbin).unwrap_or_else(|| p.obj().timestamp().max(0) * USECOND);
        p.text.lock().unwrap().cues.at(pos)
    }

    /// Update the shown subtitle; true when it changed
    fn refresh_subtitle_quiet(p: &Imp) -> bool {
        p.text.lock().unwrap().queued = false;
        let shown = current_subtitle(p);
        if *p.subtitle.borrow() == shown {
            return false;
        }
        p.subtitle.replace(shown);
        true
    }

    fn refresh_subtitle(p: &Imp) {
        if refresh_subtitle_quiet(p) {
            p.obj().invalidate_contents();
        }
    }

    /// The layout of a subtitle (kept while the same one is drawn)
    fn subtitle_layout(p: &Imp, markup: &str, width: f64, size: f64) -> pango::Layout {
        let family = FontRole::Ui.family();
        let key: LayoutKey =
            (markup.to_owned(), (width * pango::SCALE as f64) as i32, (size * pango::SCALE as f64) as i32, family);
        if let Some((k, layout)) = p.sub_layout.borrow().as_ref() {
            if *k == key {
                return layout.clone();
            }
        }
        let layout = pango::Layout::new(&pangocairo::FontMap::default().create_context());
        let mut font = pango::FontDescription::new();
        font.set_family(&key.3);
        font.set_weight(pango::Weight::Semibold);
        font.set_absolute_size(key.2 as f64);
        layout.set_font_description(Some(&font));
        layout.set_alignment(pango::Alignment::Center);
        layout.set_wrap(pango::WrapMode::WordChar);
        layout.set_width(key.1);
        layout.set_markup(markup);
        p.sub_layout.replace(Some((key, layout.clone())));
        layout
    }

    fn rgba(role: usize, alpha: f32) -> gdk::RGBA {
        let (r, g, b) = rgb(role);
        gdk::RGBA::new(r as f32, g as f32, b as f32, alpha)
    }

    /// The shown subtitle over the frame drawn at width x height: centred
    /// near the bottom, wrapped to the frame, on a translucent box
    fn draw_subtitle(p: &Imp, snapshot: &gdk::Snapshot, width: f64, height: f64) {
        let Some(markup) = p.subtitle.borrow().clone() else { return };
        let Some(snapshot) = snapshot.downcast_ref::<gtk4::Snapshot>() else { return };
        if width < 1.0 || height < 1.0 {
            return;
        }
        let size = (height * SUB_SIZE_RATIO).max(FontRole::Ui.size() as f64 * FONT_SCALE_SMALL);
        let pad = (size * SUB_PAD_RATIO).round();
        let margin = (height * SUB_MARGIN_RATIO).round();
        let avail = (width - 2.0 * (margin + pad)).max(size);
        let layout = subtitle_layout(p, &markup, avail, size);
        let (_, logical) = layout.pixel_extents();
        let x0 = ((width - avail) / 2.0) as f32;
        let y0 = (height - margin - pad) as f32 - logical.height() as f32;
        let pad = pad as f32;
        let rect = graphene::Rect::new(
            x0 + logical.x() as f32 - pad,
            y0 + logical.y() as f32 - pad,
            logical.width() as f32 + 2.0 * pad,
            logical.height() as f32 + 2.0 * pad,
        );
        snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(rect, pad / 2.0));
        snapshot.append_color(&rgba(PAL_SHADOW, SUB_BOX_ALPHA), &rect);
        snapshot.pop();
        snapshot.save();
        snapshot.translate(&graphene::Point::new(x0, y0));
        snapshot.append_layout(&layout, &rgba(PAL_FG_BRIGHT, 1.0));
        snapshot.restore();
    }

    pub(super) fn clear_frames(p: &Imp) {
        p.next.lock().unwrap().frame = None;
        p.text.lock().unwrap().cues.clear();
        p.subtitle.replace(None);
        p.sub_layout.replace(None);
        let had = p.frame.borrow().is_some() || p.width.get() != 0;
        p.frame.replace(None);
        p.width.set(0);
        p.height.set(0);
        if had {
            let obj = p.obj();
            obj.invalidate_size();
            obj.invalidate_contents();
        }
    }

    // --- Position updates while playing ---

    fn position(playbin: &gst::Element) -> Option<i64> {
        playbin.query_position::<gst::ClockTime>().map(|t| t.nseconds() as i64).filter(|&t| t >= 0)
    }

    fn update_position(p: &Imp) {
        if let Some(pos) = playbin(p).as_ref().and_then(position) {
            p.obj().update(pos / USECOND);
        }
        refresh_subtitle(p);
    }

    pub(super) fn stop_tick(p: &Imp) {
        if let Some(id) = p.tick.take() {
            id.remove();
        }
    }

    fn start_tick(p: &Imp) {
        if p.tick.borrow().is_some() {
            return;
        }
        let player = p.obj().downgrade();
        let id = glib::timeout_add_local(std::time::Duration::from_millis(TICK_MS), move || {
            let Some(player) = player.upgrade() else { return glib::ControlFlow::Break };
            let p = player.imp();
            if !p.seeking.get() && !p.reloading.get() {
                update_position(p);
            }
            glib::ControlFlow::Continue
        });
        p.tick.replace(Some(id));
    }

    fn seek_to(playbin: &gst::Element, flags: gst::SeekFlags, ns: i64) -> bool {
        playbin.seek_simple(flags, gst::ClockTime::from_nseconds(ns as u64)).is_ok()
    }

    fn set_state(playbin: &gst::Element, state: gst::State) {
        let _ = playbin.set_state(state);
    }

    // --- Tracks ---

    /// pad (a sink pad of playbin's text selector) is fed by the decoder of uri
    fn pad_from_uri(pad: &gst::Pad, uri: &str, depth: i32) -> bool {
        if depth <= 0 {
            return false;
        }
        let Some(el) = pad.peer().and_then(|peer| peer.parent_element()) else { return false };
        if el.find_property("uri").is_some() {
            return el.property::<Option<String>>("uri").as_deref() == Some(uri);
        }
        let mut it = el.iterate_sink_pads();
        while let Ok(Some(pad)) = it.next() {
            if pad_from_uri(&pad, uri, depth - 1) {
                return true;
            }
        }
        false
    }

    /// playbin text stream i comes from the subtitle file (suburi)
    fn text_is_external(p: &Imp, playbin: &gst::Element, i: i32) -> bool {
        let Some(uri) = p.sub_uri_loaded.borrow().clone() else { return false };
        let Some(pad) = playbin.emit_by_name::<Option<gst::Pad>>("get-text-pad", &[&i]) else { return false };
        pad_from_uri(&pad, &uri, 8)
    }

    fn n_streams(p: &Imp, prop: &str) -> i32 {
        match playbin(p) {
            Some(playbin) if p.obj().is_prepared() => playbin.property::<i32>(prop),
            _ => 0,
        }
    }

    /// playbin indices of the subtitle streams of the file itself, and of
    /// the loaded subtitle file (-1 if none)
    fn embedded_text_streams(p: &Imp) -> (Vec<i32>, i32) {
        let mut idx = Vec::new();
        let n = n_streams(p, "n-text");
        let mut ext = -1;
        if let Some(playbin) = playbin(p) {
            for i in 0..n {
                if ext < 0 && text_is_external(p, &playbin, i) {
                    ext = i;
                } else {
                    idx.push(i);
                }
            }
        }
        if ext < 0 && p.sub_uri_loaded.borrow().is_some() && !idx.is_empty() {
            // Not found from the pads: playbin adds the file's stream last
            ext = idx.pop().unwrap();
        }
        (idx, ext)
    }

    fn stream_label(playbin: &gst::Element, signal: &str, i: i32, shown_index: u32) -> String {
        let tags = playbin.emit_by_name::<Option<gst::TagList>>(signal, &[&i]);
        let get = |tag: &str| tags.as_ref().and_then(|t| t.generic(tag)).and_then(|v| v.get::<String>().ok());
        let code = get("language-code");
        let lang_name = get("language-name");
        let title = get("title");
        let language =
            lang_name.or_else(|| code.as_deref().map(|c| gst_tag::language_name(c).unwrap_or_else(|| c.to_string())));
        let label =
            media_track_label(language.as_deref().map(str::as_bytes), title.as_deref().map(str::as_bytes), shown_index);
        String::from_utf8_lossy(&label).into_owned()
    }

    /// Turn playbin's "text" flag (render subtitles) on or off
    fn set_text_flag(playbin: &gst::Element, on: bool) {
        let value = playbin.property_value("flags");
        let Some(class) = glib::FlagsClass::with_type(value.type_()) else { return };
        let Some(builder) = class.builder_with_value(value) else { return };
        let builder = if on { builder.set_by_nick("text") } else { builder.unset_by_nick("text") };
        if let Some(value) = builder.build() {
            playbin.set_property_from_value("flags", &value);
        }
    }

    /// Set playbin's text stream to the subtitles chosen; true when it
    /// changed. The text flag stays on (set at open): with subtitles off
    /// the text still comes, not shown, so that playsink is never
    /// reconfigured while playing or paused
    fn apply_subtitles(p: &Imp) -> bool {
        let Some(playbin) = playbin(p) else { return false };
        if !p.obj().is_prepared() {
            return false;
        }
        let (embedded, external) = embedded_text_streams(p);
        let mut pb = -1;
        let sel_file = p.sel_file.get();
        if sel_file >= 0 && Some(sel_file as usize) == p.sub_file_loaded.get() {
            pb = external;
        } else if p.sel_embedded.get() >= 0 && (p.sel_embedded.get() as usize) < embedded.len() {
            pb = embedded[p.sel_embedded.get() as usize];
        }
        let mut changed = false;
        if pb >= 0 && playbin.property::<i32>("current-text") != pb {
            clear_text(p, true);
            playbin.set_property("current-text", pb);
            changed = true;
        }
        refresh_subtitle(p);
        changed
    }

    fn set_sub_uri(p: &Imp, playbin: &gst::Element, file_index: i32) {
        p.sub_uri_loaded.replace(None);
        p.sub_file_loaded.set(None);
        let name = usize::try_from(file_index).ok().and_then(|i| p.sub_files.borrow().get(i).cloned());
        let dir = p.dir.borrow().clone();
        if let (Some(name), Some(dir)) = (name, dir) {
            let path = dir.join(crate::glib::path_from_bytes(&name));
            if let Ok(uri) = glib::filename_to_uri(&path, None) {
                p.sub_uri_loaded.replace(Some(uri.into()));
                p.sub_file_loaded.set(Some(file_index as usize));
            }
        }
        let uri = p.sub_uri_loaded.borrow().clone();
        playbin.set_property("suburi", uri);
    }

    /// Drop the messages not handled yet: they are about the previous state
    fn flush_bus(playbin: &gst::Element) {
        if let Some(bus) = playbin.bus() {
            bus.set_flushing(true);
            bus.set_flushing(false);
        }
    }

    /// The data of the current position again, for the text of the new
    /// subtitle track: what the file had for it is gone (the text sink
    /// takes the cues as soon as they come, so the track's own were read
    /// ahead and dropped while it was not chosen). Also while playing
    fn refetch_text(p: &Imp) {
        let Some(playbin) = playbin(p) else { return };
        if p.seeking.get() || p.reloading.get() {
            return;
        }
        let Some(pos) = position(&playbin) else { return };
        if seek_to(&playbin, gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, pos) {
            p.restore_seek.set(true);
        }
    }

    /// Another subtitle file: playbin takes a new suburi only when
    /// reopened, at the same place
    fn reload_with_sub_file(p: &Imp, file_index: i32) {
        let Some(playbin) = playbin(p) else { return };
        let obj = p.obj();
        // (no position while a seek flushes: where the stream was last
        // shown, a seek to -1 being refused)
        let pos = position(&playbin).unwrap_or_else(|| obj.timestamp().max(0) * USECOND);
        p.restore_pos.set(pos);
        p.restore_play.set(obj.is_playing());
        stop_tick(p);
        set_state(&playbin, gst::State::Ready);
        flush_bus(&playbin);
        if p.seeking.get() {
            p.seeking.set(false);
            obj.seek_success();
        }
        p.restore_seek.set(false);
        clear_text(p, false);
        set_sub_uri(p, &playbin, file_index);
        p.reloading.set(true);
        set_state(&playbin, gst::State::Paused);
    }

    // --- Bus ---

    fn on_prepared(p: &Imp, playbin: &gst::Element) {
        let duration = playbin.query_duration::<gst::ClockTime>().map_or(0, |d| d.nseconds() as i64).max(0);
        let mut q = gst::query::Seeking::new(gst::Format::Time);
        let seekable = playbin.query(&mut q) && q.result().0;
        let n_video = playbin.property::<i32>("n-video");
        let n_audio = playbin.property::<i32>("n-audio");
        p.obj().stream_prepared(n_audio > 0, n_video > 0, seekable, duration / USECOND);
        apply_subtitles(p);
        emit_tracks_changed(p);
    }

    /// An ASYNC_DONE that cannot end a seek: one left from an earlier
    /// state change (the preroll of a pause) can come after the seek
    /// started. The seek is done once the pipeline is no longer on its way
    /// to PAUSED (prerolled) and tells a position; its own ASYNC_DONE
    /// follows otherwise
    fn seek_in_flight(playbin: &gst::Element) -> bool {
        let (ret, _, pending) = playbin.state(gst::ClockTime::ZERO);
        if ret != Ok(gst::StateChangeSuccess::Async) {
            return false;
        }
        pending == gst::State::Paused || position(playbin).is_none()
    }

    fn on_async_done(p: &Imp, playbin: &gst::Element) {
        let obj = p.obj();
        if (p.seeking.get() || p.restore_seek.get())
            && !p.reloading.get()
            && obj.is_prepared()
            && seek_in_flight(playbin)
        {
            return;
        }
        if !obj.is_prepared() {
            on_prepared(p, playbin);
        } else if p.reloading.get() {
            p.reloading.set(false);
            apply_subtitles(p);
            emit_tracks_changed(p);
            p.restore_seek.set(true);
            seek_to(playbin, gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, p.restore_pos.get());
            if p.restore_play.get() {
                set_state(playbin, gst::State::Playing);
                start_tick(p);
            }
        } else if p.seeking.get() {
            p.seeking.set(false);
            obj.seek_success();
            update_position(p);
        } else if p.restore_seek.get() {
            p.restore_seek.set(false);
            update_position(p);
        }
    }

    fn on_bus(p: &Imp, msg: &gst::Message) {
        if !p.opened.get() {
            return; // about a file closed since
        }
        let obj = p.obj();
        match msg.view() {
            gst::MessageView::Error(err) => {
                stop_tick(p);
                if p.seeking.get() {
                    p.seeking.set(false);
                    obj.seek_failed();
                }
                obj.set_error(err.error());
            }
            gst::MessageView::Eos(_) => {
                stop_tick(p);
                p.eos.set(true);
                if obj.is_prepared() {
                    obj.update(obj.duration());
                    obj.stream_ended();
                }
            }
            gst::MessageView::AsyncDone(_) => {
                let Some(playbin) = playbin(p) else { return };
                if msg.src() == Some(playbin.upcast_ref::<gst::Object>()) {
                    on_async_done(p, &playbin);
                }
            }
            _ => {}
        }
    }

    // --- GtkMediaStream / GtkMediaFile ---

    /// Whether an element of GStreamer opens addresses found in what it reads
    fn reads_addresses(klass: &str, name: &str) -> bool {
        let named = ["hls", "dash", "mss", "sdp", "rtsp", "applehttp", "concat"].iter().any(|n| name.contains(n));
        let demuxer = klass.contains("Demux") || klass.contains("Source");
        klass.contains("Adaptive") || (demuxer && (klass.contains("Network") || named))
    }

    /// The files that are lists of addresses (HLS, DASH, SDP...) are never
    /// played, whatever their name: showing one would call its servers
    fn refuse_addresses() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            for factory in gst::ElementFactory::factories_with_type(gst::ElementFactoryType::ANY, gst::Rank::MARGINAL) {
                let klass = factory.metadata("klass").unwrap_or_default();
                if reads_addresses(klass, &factory.name()) {
                    factory.set_rank(gst::Rank::NONE);
                }
            }
        });
    }

    fn ensure_playbin(p: &Imp) -> Option<gst::Element> {
        if let Some(playbin) = playbin(p) {
            return Some(playbin);
        }
        gst::init().ok()?;
        refuse_addresses();
        let playbin = gst::ElementFactory::make("playbin").build().ok()?;
        let sink = gst::ElementFactory::make("appsink").build().ok()?.downcast::<gst_app::AppSink>().ok()?;
        let caps = gst::Caps::builder("video/x-raw").field("format", "BGRA").build();
        sink.set_property("caps", &caps);
        sink.set_property("enable-last-sample", false);
        sink.set_property("max-buffers", 2u32);
        let obj = p.obj();
        let player = Arc::new(glib::SendWeakRef::from(obj.downgrade()));
        let (next, next2) = (p.next.clone(), p.next.clone());
        let (player2, player3) = (player.clone(), player);
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_preroll(move |sink| {
                    if let Ok(sample) = sink.pull_preroll() {
                        take_sample(&next, &player2, &sample);
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .new_sample(move |sink| {
                    if let Ok(sample) = sink.pull_sample() {
                        take_sample(&next2, &player3, &sample);
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        playbin.set_property("video-sink", &sink);
        playbin.set_property("text-sink", &text_sink(p)?);
        p.playbin.replace(Some(playbin.clone()));
        // A new playbin per file: keep the volume of the previous one
        set_audio(&playbin, obj.is_muted(), obj.volume());
        if let Some(bus) = playbin.bus() {
            let player = obj.downgrade();
            let watch = bus.add_watch_local(move |_, msg| {
                if let Some(player) = player.upgrade() {
                    on_bus(player.imp(), msg);
                }
                glib::ControlFlow::Continue
            });
            p.bus_watch.replace(watch.ok());
        }
        Some(playbin)
    }

    /// The bin of the text sink: its position and duration are 0 (a bin
    /// answers them with the furthest of its sinks, and the text sink,
    /// which takes the cues as soon as they come, is ahead of the frame
    /// shown); still a sink, so that seeks reach a subtitle file
    mod text_bin {
        use gstreamer as gst;
        use gstreamer::glib;
        use gstreamer::subclass::prelude::*;

        #[derive(Default)]
        pub struct TextBin;

        #[glib::object_subclass]
        impl ObjectSubclass for TextBin {
            const NAME: &'static str = "LookinTextBin";
            type Type = super::TextBin;
            type ParentType = gst::Bin;
        }

        impl ObjectImpl for TextBin {}
        impl GstObjectImpl for TextBin {}
        impl BinImpl for TextBin {}

        impl ElementImpl for TextBin {
            /// A position or duration in time: 0, which never wins over
            /// the other sinks' (refused, the bin would ask upstream)
            fn query(&self, query: &mut gst::QueryRef) -> bool {
                match query.view_mut() {
                    gst::QueryViewMut::Position(q) if q.format() == gst::Format::Time => {
                        q.set(gst::ClockTime::ZERO);
                        true
                    }
                    gst::QueryViewMut::Duration(q) if q.format() == gst::Format::Time => {
                        q.set(gst::ClockTime::ZERO);
                        true
                    }
                    _ => self.parent_query(query),
                }
            }
        }
    }

    glib::wrapper! {
        pub struct TextBin(ObjectSubclass<text_bin::TextBin>) @extends gst::Bin, gst::Element, gst::Object;
    }

    /// playbin's text sink: the subtitles as text, kept as cues (with a
    /// text sink of its own, playbin puts no subtitleoverlay in the
    /// pipeline); an appsink in a TextBin
    fn text_sink(p: &Imp) -> Option<gst::Element> {
        let sink = gst::ElementFactory::make("appsink").build().ok()?.downcast::<gst_app::AppSink>().ok()?;
        let caps = gst::Caps::builder("text/x-raw").field("format", gst::List::new(["utf8", "pango-markup"])).build();
        sink.set_property("caps", &caps);
        sink.set_property("enable-last-sample", false);
        // Locked in PLAYING, not synchronized: every cue as soon as it comes
        // (a subtitle file whole, the cues of the file as it is read), never
        // waiting for a preroll while paused. (playsink sets sync: undone)
        sink.set_property("sync", false);
        sink.connect_notify(Some("sync"), |sink, _| {
            if sink.property::<bool>("sync") {
                sink.set_property("sync", false);
            }
        });
        sink.set_locked_state(true);
        sink.set_state(gst::State::Playing).ok()?;
        p.text_sink.replace(Some(sink.clone().upcast()));
        let player = Arc::new(glib::SendWeakRef::from(p.obj().downgrade()));
        let (text, text2, text3) = (p.text.clone(), p.text.clone(), p.text.clone());
        let (player2, player3) = (player.clone(), player);
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_preroll(move |sink| {
                    if let Ok(sample) = sink.pull_preroll() {
                        take_text(&text, &player2, &sample);
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .new_sample(move |sink| {
                    if let Ok(sample) = sink.pull_sample() {
                        take_text(&text2, &player3, &sample);
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        // The flushes and stream starts, in order with the samples
        let pad = sink.static_pad("sink")?;
        pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM | gst::PadProbeType::EVENT_FLUSH, move |_, info| {
            if let Some(gst::PadProbeData::Event(event)) = &info.data {
                text_event(&text3, event);
            }
            gst::PadProbeReturn::Ok
        });
        let bin = glib::Object::new::<TextBin>();
        bin.add(&sink).ok()?;
        bin.add_pad(&gst::GhostPad::with_target(&pad).ok()?).ok()?;
        Some(bin.upcast())
    }

    /// A playbin is never reused for another file: its stream synchronizer
    /// numbers its pads from 0 again once in NULL, while pads requested late
    /// by a streaming thread can survive, and the next file then aborts
    /// GStreamer with "Padname sink_1 is not unique".
    pub(super) fn release_playbin(p: &Imp) {
        let Some(playbin) = playbin(p) else { return };
        set_state(&playbin, gst::State::Null);
        if let Some(sink) = p.text_sink.take() {
            set_state(&sink, gst::State::Null);
        }
        p.bus_watch.replace(None);
        p.playbin.replace(None);
    }

    fn find_sub_files(p: &Imp, path: &std::path::Path) {
        let dir = path.parent().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        let mut names: Vec<Vec<u8>> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.take(MAX_DIR_ENTRIES) {
                let Ok(entry) = entry else { break };
                names.push(crate::glib::path_bytes(std::path::Path::new(&entry.file_name())).into_owned());
            }
        }
        let base = path.file_name().map(|b| crate::glib::path_bytes(std::path::Path::new(b)).into_owned());
        let list: Vec<&[u8]> = names.iter().map(Vec::as_slice).collect();
        let files =
            subtitle_files(base.as_deref().unwrap_or_default(), &list).into_iter().map(<[u8]>::to_vec).collect();
        p.dir.replace(Some(dir));
        p.sub_files.replace(files);
    }

    fn player_open(p: &Imp) {
        let obj = p.obj();
        let gfile = obj.file();
        let Some(path) = gfile.as_ref().and_then(|f| f.path()) else {
            obj.set_error(glib::Error::new(gio::IOErrorEnum::NotSupported, &tr("Only local files can be played")));
            return;
        };
        let Some(playbin) = ensure_playbin(p) else {
            obj.set_error(glib::Error::new(
                gio::IOErrorEnum::NotSupported,
                "GStreamer has no playbin (install gstreamer1.0-plugins-base)",
            ));
            return;
        };
        p.eos.set(false);
        p.seeking.set(false);
        p.reloading.set(false);
        p.restore_seek.set(false);
        find_sub_files(p, &path);
        // A subtitle file beside the video is shown from the start
        p.sel_embedded.set(-1);
        p.sel_file.set(if p.sub_files.borrow().is_empty() { -1 } else { 0 });

        let uri = gfile.map(|f| f.uri());
        playbin.set_property("uri", uri.as_deref());
        set_sub_uri(p, &playbin, p.sel_file.get());
        set_text_flag(&playbin, true);
        p.opened.set(true);
        set_state(&playbin, gst::State::Paused);
    }

    fn player_close(p: &Imp) {
        // First: unpreparing pauses the stream, which must not reopen the file
        p.opened.set(false);
        stop_tick(p);
        release_playbin(p);
        clear_frames(p);
        p.sub_files.replace(Vec::new());
        p.dir.replace(None);
        p.sub_uri_loaded.replace(None);
        p.sub_file_loaded.set(None);
        p.sel_embedded.set(-1);
        p.sel_file.set(-1);
        p.seeking.set(false);
        p.reloading.set(false);
        p.restore_seek.set(false);
        let obj = p.obj();
        if obj.is_prepared() {
            obj.stream_unprepared();
        }
        emit_tracks_changed(p);
    }

    fn player_play(p: &Imp) -> bool {
        if !p.opened.get() {
            return false;
        }
        let Some(playbin) = playbin(p) else { return false };
        if p.eos.get() {
            p.eos.set(false);
            seek_to(&playbin, gst::SeekFlags::FLUSH, 0);
        }
        if p.reloading.get() {
            p.restore_play.set(true);
            return true;
        }
        set_state(&playbin, gst::State::Playing);
        start_tick(p);
        true
    }

    fn player_pause(p: &Imp) {
        stop_tick(p);
        if p.reloading.get() {
            p.restore_play.set(false);
            return;
        }
        if !p.opened.get() {
            return;
        }
        if let Some(playbin) = playbin(p) {
            set_state(&playbin, gst::State::Paused);
        }
        update_position(p);
    }

    fn player_seek(p: &Imp, timestamp: i64) {
        let playbin = playbin(p);
        if !p.opened.get()
            || p.reloading.get()
            || !playbin.is_some_and(|pb| {
                seek_to(&pb, gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, timestamp.wrapping_mul(USECOND))
            })
        {
            p.obj().seek_failed();
            return;
        }
        p.eos.set(false);
        p.seeking.set(true);
    }

    // --- Public API ---

    pub fn new() -> gtk4::MediaStream {
        crate::gtk_glue::adopt();
        glib::Object::new::<MediaPlayer>().upcast()
    }

    pub fn track_labels(player: &MediaPlayer, kind: MediaTrack) -> Vec<String> {
        let p = player.imp();
        let mut labels = Vec::new();
        let Some(playbin) = playbin(p) else { return labels };
        if kind == MediaTrack::Audio {
            for i in 0..n_streams(p, "n-audio") {
                labels.push(stream_label(&playbin, "get-audio-tags", i, i as u32));
            }
        } else if player.is_prepared() {
            let (embedded, _) = embedded_text_streams(p);
            for (i, &e) in embedded.iter().enumerate() {
                labels.push(stream_label(&playbin, "get-text-tags", e, i as u32));
            }
            labels.extend(p.sub_files.borrow().iter().map(|f| String::from_utf8_lossy(f).into_owned()));
        }
        labels
    }

    pub fn subtitle(player: &MediaPlayer) -> Option<String> {
        player.imp().subtitle.borrow().clone()
    }

    fn n_embedded_text(p: &Imp) -> i32 {
        embedded_text_streams(p).0.len() as i32
    }

    pub fn get_track(player: &MediaPlayer, kind: MediaTrack) -> Option<i32> {
        let p = player.imp();
        if !player.is_prepared() {
            return None;
        }
        if kind == MediaTrack::Audio {
            let n = n_streams(p, "n-audio");
            let cur = match playbin(p) {
                Some(playbin) if n > 0 => playbin.property::<i32>("current-audio").max(0),
                _ => 0,
            };
            return (cur < n).then_some(cur);
        }
        if p.sel_file.get() >= 0 {
            return Some(n_embedded_text(p) + p.sel_file.get());
        }
        Some(p.sel_embedded.get()).filter(|&i| i >= 0)
    }

    pub fn set_track(player: &MediaPlayer, kind: MediaTrack, index: i32) {
        let p = player.imp();
        if !player.is_prepared() || p.reloading.get() {
            return;
        }
        let Some(playbin) = playbin(p) else { return };
        if kind == MediaTrack::Audio {
            if index < 0 || index >= n_streams(p, "n-audio") {
                return;
            }
            playbin.set_property("current-audio", index);
            emit_tracks_changed(p);
            return;
        }
        let n_embedded = n_embedded_text(p);
        let n_files = p.sub_files.borrow().len() as i32;
        if index >= n_embedded + n_files {
            return;
        }
        p.sel_embedded.set(if index >= 0 && index < n_embedded { index } else { -1 });
        p.sel_file.set(if index >= n_embedded { index - n_embedded } else { -1 });
        let sel_file = p.sel_file.get();
        if sel_file >= 0 && Some(sel_file as usize) != p.sub_file_loaded.get() {
            reload_with_sub_file(p, sel_file);
        } else if apply_subtitles(p) {
            refetch_text(p);
        }
        emit_tracks_changed(p);
    }
}

/// The player behind a stream, if it is one
#[cfg(have_gstreamer)]
fn player_of(stream: &gtk4::MediaStream) -> Option<&player::MediaPlayer> {
    stream.downcast_ref::<player::MediaPlayer>()
}

/// A new stream with no file
pub fn media_player_new() -> gtk4::MediaStream {
    #[cfg(have_gstreamer)]
    {
        player::new()
    }
    #[cfg(not(have_gstreamer))]
    {
        crate::gtk_glue::adopt();
        gtk4::MediaFile::new().upcast()
    }
}

/// Labels of the tracks of kind; None when the stream has no choice of
/// tracks
pub fn media_player_track_labels(stream: &gtk4::MediaStream, kind: MediaTrack) -> Option<Vec<String>> {
    #[cfg(have_gstreamer)]
    {
        player_of(stream).map(|p| player::track_labels(p, kind))
    }
    #[cfg(not(have_gstreamer))]
    {
        let _ = (stream, kind);
        None
    }
}

/// Index of the current track of kind in the labels; None for none
pub fn media_player_get_track(stream: &gtk4::MediaStream, kind: MediaTrack) -> Option<i32> {
    #[cfg(have_gstreamer)]
    {
        player_of(stream).and_then(|p| player::get_track(p, kind))
    }
    #[cfg(not(have_gstreamer))]
    {
        let _ = (stream, kind);
        None
    }
}

/// Play track index of kind (-1: subtitles off)
pub fn media_player_set_track(stream: &gtk4::MediaStream, kind: MediaTrack, index: i32) {
    #[cfg(have_gstreamer)]
    if let Some(p) = player_of(stream) {
        player::set_track(p, kind, index);
    }
    #[cfg(not(have_gstreamer))]
    let _ = (stream, kind, index);
}

/// The subtitle shown over the video now, as Pango markup; None when
/// there is none (subtitles off, none at this time, not a player)
pub fn media_player_subtitle(stream: &gtk4::MediaStream) -> Option<String> {
    #[cfg(have_gstreamer)]
    {
        player_of(stream).and_then(player::subtitle)
    }
    #[cfg(not(have_gstreamer))]
    {
        let _ = stream;
        None
    }
}

/// The next track of kind, after the last the first; subtitles go through
/// "off" after the last. False when there is nothing to change.
pub fn media_player_cycle_track(stream: &gtk4::MediaStream, kind: MediaTrack) -> bool {
    let n = media_player_track_labels(stream, kind).map_or(0, |l| l.len() as i32);
    let next = media_player_get_track(stream, kind).map_or(0, |cur| cur + 1);
    if kind == MediaTrack::Audio {
        if n < 2 {
            return false;
        }
        media_player_set_track(stream, kind, next % n);
    } else {
        if n < 1 {
            return false;
        }
        media_player_set_track(stream, kind, if next < n { next } else { -1 });
    }
    true
}

/// Call callback(stream) when the tracks or the current ones change, while
/// object lives
pub fn media_player_connect_tracks_changed<F: Fn(&gtk4::MediaStream) + 'static>(
    stream: &gtk4::MediaStream,
    object: &glib::Object,
    callback: F,
) {
    #[cfg(have_gstreamer)]
    if player_of(stream).is_some() {
        let closure = glib::RustClosure::new_local(move |values| {
            if let Some(Ok(stream)) = values.first().map(|v| v.get::<gtk4::MediaStream>()) {
                callback(&stream);
            }
            None
        });
        object.watch_closure(&closure);
        stream.connect_closure("tracks-changed", false, closure);
    }
    #[cfg(not(have_gstreamer))]
    let _ = (stream, object, callback);
}
