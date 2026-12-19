//! Video player stream on GStreamer playbin (see media/media_player.rs):
//! a GtkMediaFile that plays with playbin and lets the user choose the
//! audio track (language) and the subtitles, those of the file and the
//! subtitle files beside it. Built without GStreamer, a plain GtkMediaFile
//! with no choice of tracks.

use gtk4::glib;
use gtk4::prelude::*;
use std::ffi::c_int;

/// MediaTrackKind
pub const MEDIA_TRACK_AUDIO: c_int = 0;
pub const MEDIA_TRACK_SUBTITLE: c_int = 1;

#[cfg(have_gstreamer)]
mod player {
    use super::MEDIA_TRACK_AUDIO;
    use crate::gettext::tr;
    use crate::media::media_tracks::{media_track_label, subtitle_files};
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
    use std::cell::{Cell, RefCell};
    use std::ffi::c_int;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    const TICK_MS: u64 = 100;
    const MAX_DIR_ENTRIES: usize = 20000; // scanned for subtitle files
    const USECOND: i64 = 1000; // ns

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
            pub next: Arc<Mutex<Next>>, // the streaming thread writes it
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
            pub dir: RefCell<Option<PathBuf>>,          // directory of the file
            pub sub_files: RefCell<Vec<Vec<u8>>>,       // subtitle files beside it (names in dir)
            pub sub_file_loaded: Cell<Option<usize>>,   // index in sub_files set as playbin's suburi
            pub sub_uri_loaded: RefCell<Option<String>>,
            pub sel_embedded: Cell<c_int>, // subtitles chosen: a stream of the file,
            pub sel_file: Cell<c_int>,     // or a subtitle file, or neither (-1: off)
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

    pub(super) fn clear_frames(p: &Imp) {
        p.next.lock().unwrap().frame = None;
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
    fn pad_from_uri(pad: &gst::Pad, uri: &str, depth: c_int) -> bool {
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
    fn text_is_external(p: &Imp, playbin: &gst::Element, i: c_int) -> bool {
        let Some(uri) = p.sub_uri_loaded.borrow().clone() else { return false };
        let Some(pad) = playbin.emit_by_name::<Option<gst::Pad>>("get-text-pad", &[&i]) else { return false };
        pad_from_uri(&pad, &uri, 8)
    }

    fn n_streams(p: &Imp, prop: &str) -> c_int {
        match playbin(p) {
            Some(playbin) if p.obj().is_prepared() => playbin.property::<c_int>(prop),
            _ => 0,
        }
    }

    /// playbin indices of the subtitle streams of the file itself, and of
    /// the loaded subtitle file (-1 if none)
    fn embedded_text_streams(p: &Imp) -> (Vec<c_int>, c_int) {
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

    fn stream_label(playbin: &gst::Element, signal: &str, i: c_int, shown_index: u32) -> String {
        let tags = playbin.emit_by_name::<Option<gst::TagList>>(signal, &[&i]);
        let get = |tag: &str| tags.as_ref().and_then(|t| t.generic(tag)).and_then(|v| v.get::<String>().ok());
        let code = get("language-code");
        let lang_name = get("language-name");
        let title = get("title");
        let language =
            lang_name.or_else(|| code.as_deref().map(|c| gst_tag::language_name(c).unwrap_or_else(|| c.to_string())));
        let label = media_track_label(language.as_deref().map(str::as_bytes), title.as_deref().map(str::as_bytes),
                                      shown_index);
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

    fn apply_subtitles(p: &Imp) {
        let Some(playbin) = playbin(p) else { return };
        if !p.obj().is_prepared() {
            return;
        }
        let (embedded, external) = embedded_text_streams(p);
        let mut pb = -1;
        let sel_file = p.sel_file.get();
        if sel_file >= 0 && Some(sel_file as usize) == p.sub_file_loaded.get() {
            pb = external;
        } else if p.sel_embedded.get() >= 0 && (p.sel_embedded.get() as usize) < embedded.len() {
            pb = embedded[p.sel_embedded.get() as usize];
        }
        if pb >= 0 {
            playbin.set_property("current-text", pb);
        }
        set_text_flag(&playbin, pb >= 0);
    }

    fn set_sub_uri(p: &Imp, playbin: &gst::Element, file_index: c_int) {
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

    /// Paused: decode the current frame again (with the new subtitles)
    fn redraw_paused(p: &Imp) {
        let Some(playbin) = playbin(p) else { return };
        if p.obj().is_playing() || p.seeking.get() || p.reloading.get() {
            return;
        }
        let Some(pos) = position(&playbin) else { return };
        if seek_to(&playbin, gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, pos) {
            p.restore_seek.set(true);
        }
    }

    /// Another subtitle file: playbin takes a new suburi only when
    /// reopened, at the same place
    fn reload_with_sub_file(p: &Imp, file_index: c_int) {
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
        set_sub_uri(p, &playbin, file_index);
        p.reloading.set(true);
        set_state(&playbin, gst::State::Paused);
    }

    // --- Bus ---

    fn on_prepared(p: &Imp, playbin: &gst::Element) {
        let duration = playbin.query_duration::<gst::ClockTime>().map_or(0, |d| d.nseconds() as i64).max(0);
        let mut q = gst::query::Seeking::new(gst::Format::Time);
        let seekable = playbin.query(&mut q) && q.result().0;
        let n_video = playbin.property::<c_int>("n-video");
        let n_audio = playbin.property::<c_int>("n-audio");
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
        if (p.seeking.get() || p.restore_seek.get()) && !p.reloading.get() && obj.is_prepared() &&
           seek_in_flight(playbin)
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

    fn ensure_playbin(p: &Imp) -> Option<gst::Element> {
        if let Some(playbin) = playbin(p) {
            return Some(playbin);
        }
        gst::init().ok()?;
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

    /// A playbin is never reused for another file: its stream synchronizer
    /// numbers its pads from 0 again once in NULL, while pads requested late
    /// by a streaming thread can survive, and the next file then aborts
    /// GStreamer with "Padname sink_1 is not unique".
    pub(super) fn release_playbin(p: &Imp) {
        let Some(playbin) = playbin(p) else { return };
        set_state(&playbin, gst::State::Null);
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
        let files = subtitle_files(base.as_deref().unwrap_or_default(), &list).into_iter().map(<[u8]>::to_vec).collect();
        p.dir.replace(Some(dir));
        p.sub_files.replace(files);
    }

    fn player_open(p: &Imp) {
        let obj = p.obj();
        let gfile = obj.file();
        let Some(path) = gfile.as_ref().and_then(|f| f.path()) else {
            obj.set_error(glib::Error::new(gio::IOErrorEnum::NotSupported, &tr("Only local files can be played").to_string_lossy()));
            return;
        };
        let Some(playbin) = ensure_playbin(p) else {
            obj.set_error(glib::Error::new(gio::IOErrorEnum::NotSupported,
                                           "GStreamer has no playbin (install gstreamer1.0-plugins-base)"));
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
        if !p.opened.get() || p.reloading.get() ||
           !playbin.is_some_and(|pb| {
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

    pub fn track_labels(player: &MediaPlayer, kind: c_int) -> Vec<String> {
        let p = player.imp();
        let mut labels = Vec::new();
        let Some(playbin) = playbin(p) else { return labels };
        if kind == MEDIA_TRACK_AUDIO {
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

    fn n_embedded_text(p: &Imp) -> c_int {
        embedded_text_streams(p).0.len() as c_int
    }

    pub fn get_track(player: &MediaPlayer, kind: c_int) -> c_int {
        let p = player.imp();
        if !player.is_prepared() {
            return -1;
        }
        if kind == MEDIA_TRACK_AUDIO {
            let n = n_streams(p, "n-audio");
            let cur = match playbin(p) {
                Some(playbin) if n > 0 => playbin.property::<c_int>("current-audio"),
                _ => -1,
            };
            return if cur.max(0) < n { cur.max(0) } else { -1 };
        }
        if p.sel_file.get() >= 0 {
            return n_embedded_text(p) + p.sel_file.get();
        }
        p.sel_embedded.get()
    }

    pub fn set_track(player: &MediaPlayer, kind: c_int, index: c_int) {
        let p = player.imp();
        if !player.is_prepared() || p.reloading.get() {
            return;
        }
        let Some(playbin) = playbin(p) else { return };
        if kind == MEDIA_TRACK_AUDIO {
            if index < 0 || index >= n_streams(p, "n-audio") {
                return;
            }
            playbin.set_property("current-audio", index);
            emit_tracks_changed(p);
            return;
        }
        let n_embedded = n_embedded_text(p);
        let n_files = p.sub_files.borrow().len() as c_int;
        if index >= n_embedded + n_files {
            return;
        }
        p.sel_embedded.set(if index >= 0 && index < n_embedded { index } else { -1 });
        p.sel_file.set(if index >= n_embedded { index - n_embedded } else { -1 });
        let sel_file = p.sel_file.get();
        if sel_file >= 0 && Some(sel_file as usize) != p.sub_file_loaded.get() {
            reload_with_sub_file(p, sel_file);
        } else {
            apply_subtitles(p);
            redraw_paused(p);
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
pub fn media_player_track_labels(stream: &gtk4::MediaStream, kind: c_int) -> Option<Vec<String>> {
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

/// Index of the current track of kind in the labels; -1 for none
pub fn media_player_get_track(stream: &gtk4::MediaStream, kind: c_int) -> c_int {
    #[cfg(have_gstreamer)]
    {
        player_of(stream).map_or(-1, |p| player::get_track(p, kind))
    }
    #[cfg(not(have_gstreamer))]
    {
        let _ = (stream, kind);
        -1
    }
}

/// Play track index of kind (-1: subtitles off)
pub fn media_player_set_track(stream: &gtk4::MediaStream, kind: c_int, index: c_int) {
    #[cfg(have_gstreamer)]
    if let Some(p) = player_of(stream) {
        player::set_track(p, kind, index);
    }
    #[cfg(not(have_gstreamer))]
    let _ = (stream, kind, index);
}

/// The next track of kind, after the last the first; subtitles go through
/// "off" after the last. False when there is nothing to change.
pub fn media_player_cycle_track(stream: &gtk4::MediaStream, kind: c_int) -> bool {
    let n = media_player_track_labels(stream, kind).map_or(0, |l| l.len() as c_int);
    let cur = media_player_get_track(stream, kind);
    if kind == MEDIA_TRACK_AUDIO {
        if n < 2 {
            return false;
        }
        media_player_set_track(stream, kind, (cur + 1) % n);
    } else {
        if n < 1 {
            return false;
        }
        media_player_set_track(stream, kind, if cur + 1 < n { cur + 1 } else { -1 });
    }
    true
}

/// Call callback(stream) when the tracks or the current ones change, while
/// object lives
pub fn media_player_connect_tracks_changed<F: Fn(&gtk4::MediaStream) + 'static>(stream: &gtk4::MediaStream,
                                                                                 object: &glib::Object, callback: F) {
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
