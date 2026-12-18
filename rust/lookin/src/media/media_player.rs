//! Video player stream on GStreamer playbin (see media/media_player.rs):
//! a GtkMediaFile that plays with playbin and lets the user choose the
//! audio track (language) and the subtitles, those of the file and the
//! subtitle files beside it. Built without GStreamer, a plain GtkMediaFile
//! with no choice of tracks.

use gtk4::ffi::GtkMediaStream;
use gtk4::glib::ffi as gl;
use std::ffi::{c_char, c_int, c_void};

/// MediaTrackKind
pub const MEDIA_TRACK_AUDIO: c_int = 0;
pub const MEDIA_TRACK_SUBTITLE: c_int = 1;

#[cfg(have_gstreamer)]
mod player {
    use crate::media::media_player_gst::*;
    use super::MEDIA_TRACK_AUDIO;
    use crate::gettext::tr_static;
    use crate::media::media_tracks::{media_track_label, subtitle_files};
    use gtk4::ffi as gtk;
    use gtk4::gdk;
    use gtk4::gdk::ffi as gdkffi;
    use gtk4::gio::ffi as gio;
    use gtk4::glib;
    use gtk4::glib::ffi as gl;
    use gtk4::glib::gobject_ffi as gobject;
    use gtk4::glib::translate::{FromGlibPtrNone, ToGlibPtr};
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;
    use std::cell::Cell;
    use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
    use std::ptr::null_mut;
    use std::sync::Mutex;

    const PLAY_FLAG_TEXT: c_uint = 1 << 2; // GstPlayFlags of playbin: render subtitles
    const TICK_MS: c_uint = 100;
    const MAX_DIR_ENTRIES: usize = 20000; // scanned for subtitle files
    const TRUE: gl::gboolean = 1;
    const FALSE: gl::gboolean = 0;

    /// The frame decoded in the streaming thread, not shown yet
    pub struct Next {
        pub frame: *mut gdkffi::GdkTexture,
        pub width: c_int, // its displayed size (pixel aspect ratio applied)
        pub height: c_int,
        pub queued: bool,
    }
    // Only the texture pointer crosses threads, under the mutex
    unsafe impl Send for Next {}

    pub mod imp {
        use super::*;

        pub struct MediaPlayer {
            pub playbin: Cell<*mut GstElement>, // NULL until the first file, or when GStreamer has no playbin
            pub bus_watch: Cell<c_uint>,
            pub tick_id: Cell<c_uint>,
            pub next: Mutex<Next>, // guarded: the streaming thread writes it
            pub frame: Cell<*mut gdkffi::GdkTexture>, // shown
            pub width: Cell<c_int>,
            pub height: Cell<c_int>,
            pub opened: Cell<bool>,       // a file is loaded in playbin
            pub eos: Cell<bool>,
            pub seeking: Cell<bool>,      // a seek of gtk_media_stream_seek()
            pub reloading: Cell<bool>,    // reopened with another subtitle file
            pub restore_seek: Cell<bool>, // after a reload: back to restore_pos
            pub restore_pos: Cell<i64>,   // ns
            pub restore_play: Cell<bool>,
            pub dir: Cell<*mut c_char>,             // directory of the file
            pub sub_files: Cell<*mut *mut c_char>,  // subtitle files beside it (names in dir)
            pub sub_file_loaded: Cell<c_int>,       // index in sub_files set as playbin's suburi, or -1
            pub sub_uri_loaded: Cell<*mut c_char>,
            pub sel_embedded: Cell<c_int>, // subtitles chosen: a stream of the file,
            pub sel_file: Cell<c_int>,     // or a subtitle file, or neither (off)
        }

        impl Default for MediaPlayer {
            fn default() -> Self {
                MediaPlayer {
                    playbin: Cell::new(null_mut()),
                    bus_watch: Cell::new(0),
                    tick_id: Cell::new(0),
                    next: Mutex::new(Next { frame: null_mut(), width: 0, height: 0, queued: false }),
                    frame: Cell::new(null_mut()),
                    width: Cell::new(0),
                    height: Cell::new(0),
                    opened: Cell::new(false),
                    eos: Cell::new(false),
                    seeking: Cell::new(false),
                    reloading: Cell::new(false),
                    restore_seek: Cell::new(false),
                    restore_pos: Cell::new(0),
                    restore_play: Cell::new(false),
                    dir: Cell::new(null_mut()),
                    sub_files: Cell::new(null_mut()),
                    sub_file_loaded: Cell::new(-1),
                    sub_uri_loaded: Cell::new(null_mut()),
                    sel_embedded: Cell::new(-1),
                    sel_file: Cell::new(-1),
                }
            }
        }

        impl Drop for MediaPlayer {
            fn drop(&mut self) {
                unsafe {
                    gl::g_strfreev(self.sub_files.get());
                    gl::g_free(self.dir.get().cast());
                    gl::g_free(self.sub_uri_loaded.get().cast());
                }
            }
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

            fn dispose(&self) {
                unsafe {
                    stop_tick(self);
                    release_playbin(self);
                    clear_frames(self);
                }
            }
        }

        impl MediaStreamImpl for MediaPlayer {
            fn play(&self) -> bool {
                unsafe { player_play(self) }
            }

            fn pause(&self) {
                unsafe { player_pause(self) }
            }

            fn seek(&self, timestamp: i64) {
                unsafe { player_seek(self, timestamp) }
            }

            fn update_audio(&self, muted: bool, volume: f64) {
                let playbin = self.playbin.get();
                if playbin.is_null() {
                    return;
                }
                // The volume slider is perceptual, playbin's volume linear
                unsafe {
                    gobject::g_object_set(playbin.cast(), c"mute".as_ptr(), muted as gl::gboolean,
                                          c"volume".as_ptr(), volume * volume * volume, null_mut::<c_char>());
                }
            }
        }

        impl MediaFileImpl for MediaPlayer {
            fn open(&self) {
                unsafe { player_open(self) }
            }

            fn close(&self) {
                unsafe { player_close(self) }
            }
        }

        impl PaintableImpl for MediaPlayer {
            fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
                let frame = self.frame.get();
                if !frame.is_null() {
                    unsafe { gdkffi::gdk_paintable_snapshot(frame.cast(), snapshot.to_glib_none().0, width, height) };
                }
            }

            fn current_image(&self) -> gdk::Paintable {
                let frame = self.frame.get();
                if !frame.is_null() {
                    return unsafe { gdk::Paintable::from_glib_none(frame as *mut gdkffi::GdkPaintable) };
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

    fn stream(p: &Imp) -> *mut gtk::GtkMediaStream {
        p.obj().as_ptr() as *mut gtk::GtkMediaStream
    }

    fn paintable(p: &Imp) -> *mut gdkffi::GdkPaintable {
        p.obj().as_ptr() as *mut gdkffi::GdkPaintable
    }

    unsafe fn emit_tracks_changed(p: &Imp) {
        p.obj().emit_by_name::<()>("tracks-changed", &[]);
    }

    /// The player of a GObject pointer known to be one
    unsafe fn imp_of<'a>(ptr: *mut c_void) -> &'a Imp {
        let obj = &*(ptr as *const <Imp as ObjectSubclass>::Instance);
        glib::subclass::types::InstanceStructExt::imp(obj)
    }

    unsafe extern "C" fn unref(data: *mut c_void) {
        gobject::g_object_unref(data.cast());
    }

    // --- Frames: decoded in the streaming thread, shown in the main loop ---

    unsafe extern "C" fn show_next_frame(data: *mut c_void) -> gl::gboolean {
        let p = imp_of(data);
        let (tex, w, h) = {
            let mut next = p.next.lock().unwrap();
            let t = (next.frame, next.width, next.height);
            next.frame = null_mut();
            next.queued = false;
            t
        };
        if tex.is_null() {
            return gl::GFALSE;
        }
        let resized = w != p.width.get() || h != p.height.get();
        let old = p.frame.replace(tex); // g_set_object then unref: the reference moves in
        if !old.is_null() {
            gobject::g_object_unref(old.cast());
        }
        p.width.set(w);
        p.height.set(h);
        if resized {
            gdkffi::gdk_paintable_invalidate_size(paintable(p));
        }
        gdkffi::gdk_paintable_invalidate_contents(paintable(p));
        gl::GFALSE
    }

    unsafe extern "C" fn video_frame_free(data: *mut c_void) {
        let frame = data as *mut GstVideoFrame;
        gst_video_frame_unmap(frame);
        gl::g_free(frame.cast());
    }

    /// Streaming thread: the sample as a texture, shown at the next idle
    unsafe fn take_sample(data: *mut c_void, sample: *mut GstSample) {
        let mut info: GstVideoInfo = std::mem::zeroed();
        let buffer = gst_sample_get_buffer(sample);
        let caps = gst_sample_get_caps(sample);
        if buffer.is_null() || caps.is_null() || gst_video_info_from_caps(&mut info, caps) == FALSE {
            return;
        }
        let frame = gl::g_malloc(std::mem::size_of::<GstVideoFrame>()) as *mut GstVideoFrame;
        if gst_video_frame_map(frame, &info, buffer, GST_MAP_READ) == FALSE {
            // takes a ref on buffer
            gl::g_free(frame.cast());
            return;
        }
        let w = (*frame).info.width;
        let h = (*frame).info.height;
        let stride = (&(*frame).info.stride)[0] as usize;
        let size = stride.wrapping_mul((h - 1) as usize).wrapping_add(w as usize * 4);
        let bytes = gl::g_bytes_new_with_free_func((&(*frame).data)[0], size, Some(video_frame_free), frame.cast());
        let tex = gdkffi::gdk_memory_texture_new(w, h, gdkffi::GDK_MEMORY_B8G8R8A8, bytes, stride)
            as *mut gdkffi::GdkTexture;
        gl::g_bytes_unref(bytes);

        let par_n = info.par_n;
        let par_d = info.par_d;
        let shown_w = if par_n > 0 && par_d > 0 { (w as i64 * par_n as i64 / par_d as i64) as c_int } else { w };

        let p = imp_of(data);
        let queue = {
            let mut next = p.next.lock().unwrap();
            let queue = !next.queued;
            if !next.frame.is_null() {
                gobject::g_object_unref(next.frame.cast());
            }
            next.frame = tex;
            next.width = shown_w;
            next.height = h;
            next.queued = true;
            queue
        };
        if queue {
            gl::g_idle_add_full(gl::G_PRIORITY_DEFAULT, Some(show_next_frame), gobject::g_object_ref(data.cast()).cast(),
                                Some(unref));
        }
    }

    unsafe extern "C" fn on_new_sample(sink: *mut GstAppSink, data: *mut c_void) -> c_int {
        let sample = gst_app_sink_pull_sample(sink);
        if sample.is_null() {
            return GST_FLOW_OK;
        }
        take_sample(data, sample);
        gst_mini_object_unref(sample);
        GST_FLOW_OK
    }

    unsafe extern "C" fn on_new_preroll(sink: *mut GstAppSink, data: *mut c_void) -> c_int {
        let sample = gst_app_sink_pull_preroll(sink);
        if sample.is_null() {
            return GST_FLOW_OK;
        }
        take_sample(data, sample);
        gst_mini_object_unref(sample);
        GST_FLOW_OK
    }

    pub(super) unsafe fn clear_frames(p: &Imp) {
        {
            let mut next = p.next.lock().unwrap();
            if !next.frame.is_null() {
                gobject::g_object_unref(next.frame.cast());
                next.frame = null_mut();
            }
        }
        let had = !p.frame.get().is_null() || p.width.get() != 0;
        let frame = p.frame.replace(null_mut());
        if !frame.is_null() {
            gobject::g_object_unref(frame.cast());
        }
        p.width.set(0);
        p.height.set(0);
        if had {
            gdkffi::gdk_paintable_invalidate_size(paintable(p));
            gdkffi::gdk_paintable_invalidate_contents(paintable(p));
        }
    }

    // --- Position updates while playing ---

    unsafe fn update_position(p: &Imp) {
        let mut pos: i64 = 0;
        let playbin = p.playbin.get();
        if !playbin.is_null() && gst_element_query_position(playbin, GST_FORMAT_TIME, &mut pos) != FALSE && pos >= 0 {
            gtk::gtk_media_stream_update(stream(p), pos / GST_USECOND);
        }
    }

    unsafe extern "C" fn on_tick(data: *mut c_void) -> gl::gboolean {
        let p = imp_of(data);
        if !p.seeking.get() && !p.reloading.get() {
            update_position(p);
        }
        gl::GTRUE
    }

    pub(super) unsafe fn stop_tick(p: &Imp) {
        if p.tick_id.get() != 0 {
            gl::g_source_remove(p.tick_id.get());
            p.tick_id.set(0);
        }
    }

    unsafe fn start_tick(p: &Imp) {
        if p.tick_id.get() == 0 {
            p.tick_id.set(gl::g_timeout_add(TICK_MS, Some(on_tick), p.obj().as_ptr().cast()));
        }
    }

    // --- Tracks ---

    /// pad (a sink pad of playbin's text selector) is fed by the decoder of uri
    unsafe fn pad_from_uri(pad: *mut GstPad, uri: *const c_char, depth: c_int) -> bool {
        if depth <= 0 {
            return false;
        }
        let peer = gst_pad_get_peer(pad);
        if peer.is_null() {
            return false;
        }
        let el = gst_pad_get_parent_element(peer);
        gst_object_unref(peer);
        if el.is_null() {
            return false;
        }
        let mut found = false;
        let class = (*(el as *mut gobject::GTypeInstance)).g_class as *mut gobject::GObjectClass;
        if !gobject::g_object_class_find_property(class, c"uri".as_ptr()).is_null() {
            let mut el_uri: *mut c_char = null_mut();
            gobject::g_object_get(el.cast(), c"uri".as_ptr(), &mut el_uri as *mut *mut c_char, null_mut::<c_char>());
            found = gl::g_strcmp0(el_uri, uri) == 0;
            gl::g_free(el_uri.cast());
        } else {
            let it = gst_element_iterate_sink_pads(el);
            let mut item: gobject::GValue = std::mem::zeroed();
            while !found && gst_iterator_next(it, &mut item) == GST_ITERATOR_OK {
                found = pad_from_uri(gobject::g_value_get_object(&item).cast(), uri, depth - 1);
                gobject::g_value_reset(&mut item);
            }
            gobject::g_value_unset(&mut item);
            gst_iterator_free(it);
        }
        gst_object_unref(el);
        found
    }

    /// playbin text stream i comes from the subtitle file (suburi)
    unsafe fn text_is_external(p: &Imp, i: c_int) -> bool {
        if p.sub_uri_loaded.get().is_null() {
            return false;
        }
        let mut pad: *mut GstPad = null_mut();
        gobject::g_signal_emit_by_name(p.playbin.get().cast(), c"get-text-pad".as_ptr(), i,
                                       &mut pad as *mut *mut GstPad);
        if pad.is_null() {
            return false;
        }
        let ext = pad_from_uri(pad, p.sub_uri_loaded.get(), 8);
        gst_object_unref(pad);
        ext
    }

    unsafe fn n_streams(p: &Imp, prop: &CStr) -> c_int {
        let mut n: c_int = 0;
        if !p.playbin.get().is_null() && gtk::gtk_media_stream_is_prepared(stream(p)) != FALSE {
            gobject::g_object_get(p.playbin.get().cast(), prop.as_ptr(), &mut n as *mut c_int, null_mut::<c_char>());
        }
        n
    }

    /// playbin indices of the subtitle streams of the file itself, and of
    /// the loaded subtitle file (-1 if none)
    unsafe fn embedded_text_streams(p: &Imp) -> (Vec<c_int>, c_int) {
        let mut idx = Vec::new();
        let n = n_streams(p, c"n-text");
        let mut ext = -1;
        for i in 0..n {
            if ext < 0 && text_is_external(p, i) {
                ext = i;
            } else {
                idx.push(i);
            }
        }
        if ext < 0 && !p.sub_uri_loaded.get().is_null() && !idx.is_empty() {
            // Not found from the pads: playbin adds the file's stream last
            ext = idx.pop().unwrap();
        }
        (idx, ext)
    }

    unsafe fn stream_label(p: &Imp, signal: &CStr, i: c_int, shown_index: c_uint) -> *mut c_char {
        let mut tags: *mut GstTagList = null_mut();
        gobject::g_signal_emit_by_name(p.playbin.get().cast(), signal.as_ptr(), i, &mut tags as *mut *mut GstTagList);
        let mut code: *mut c_char = null_mut();
        let mut lang_name: *mut c_char = null_mut();
        let mut title: *mut c_char = null_mut();
        if !tags.is_null() {
            gst_tag_list_get_string(tags, c"language-code".as_ptr(), &mut code);
            gst_tag_list_get_string(tags, c"language-name".as_ptr(), &mut lang_name);
            gst_tag_list_get_string(tags, c"title".as_ptr(), &mut title);
            gst_mini_object_unref(tags);
        }
        let mut language: *const c_char = lang_name;
        if language.is_null() && !code.is_null() {
            language = gst_tag_get_language_name(code);
            if language.is_null() {
                language = code;
            }
        }
        let label = crate::glib::strdup(&media_track_label(crate::glib::cstr(language), crate::glib::cstr(title), shown_index));
        gl::g_free(code.cast());
        gl::g_free(lang_name.cast());
        gl::g_free(title.cast());
        label
    }

    unsafe fn apply_subtitles(p: &Imp) {
        let playbin = p.playbin.get();
        if playbin.is_null() || gtk::gtk_media_stream_is_prepared(stream(p)) == FALSE {
            return;
        }
        let (embedded, external) = embedded_text_streams(p);
        let mut pb = -1;
        if p.sel_file.get() >= 0 && p.sel_file.get() == p.sub_file_loaded.get() {
            pb = external;
        } else if p.sel_embedded.get() >= 0 && (p.sel_embedded.get() as usize) < embedded.len() {
            pb = embedded[p.sel_embedded.get() as usize];
        }
        let mut flags: c_uint = 0;
        gobject::g_object_get(playbin.cast(), c"flags".as_ptr(), &mut flags as *mut c_uint, null_mut::<c_char>());
        if pb >= 0 {
            gobject::g_object_set(playbin.cast(), c"current-text".as_ptr(), pb, null_mut::<c_char>());
            flags |= PLAY_FLAG_TEXT;
        } else {
            flags &= !PLAY_FLAG_TEXT;
        }
        gobject::g_object_set(playbin.cast(), c"flags".as_ptr(), flags, null_mut::<c_char>());
    }

    unsafe fn set_sub_uri(p: &Imp, file_index: c_int) {
        gl::g_free(p.sub_uri_loaded.replace(null_mut()).cast());
        p.sub_file_loaded.set(-1);
        let files = p.sub_files.get();
        if file_index >= 0 && !files.is_null() && !(*files.add(file_index as usize)).is_null() {
            let path = gl::g_build_filename(p.dir.get(), *files.add(file_index as usize), null_mut::<c_char>());
            p.sub_uri_loaded.set(gl::g_filename_to_uri(path, std::ptr::null(), null_mut()));
            p.sub_file_loaded.set(if p.sub_uri_loaded.get().is_null() { -1 } else { file_index });
            gl::g_free(path.cast());
        }
        gobject::g_object_set(p.playbin.get().cast(), c"suburi".as_ptr(), p.sub_uri_loaded.get(),
                              null_mut::<c_char>());
    }

    /// Drop the messages not handled yet: they are about the previous state
    unsafe fn flush_bus(p: &Imp) {
        let bus = gst_element_get_bus(p.playbin.get());
        gst_bus_set_flushing(bus, TRUE);
        gst_bus_set_flushing(bus, FALSE);
        gst_object_unref(bus);
    }

    /// Paused: decode the current frame again (with the new subtitles)
    unsafe fn redraw_paused(p: &Imp) {
        let mut pos: i64 = 0;
        if gtk::gtk_media_stream_get_playing(stream(p)) != FALSE || p.seeking.get() || p.reloading.get() ||
           gst_element_query_position(p.playbin.get(), GST_FORMAT_TIME, &mut pos) == FALSE || pos < 0
        {
            return;
        }
        if gst_element_seek_simple(p.playbin.get(), GST_FORMAT_TIME, GST_SEEK_FLAG_FLUSH | GST_SEEK_FLAG_ACCURATE,
                                   pos) != FALSE
        {
            p.restore_seek.set(true);
        }
    }

    /// Another subtitle file: playbin takes a new suburi only when
    /// reopened, at the same place
    unsafe fn reload_with_sub_file(p: &Imp, file_index: c_int) {
        let mut pos: i64 = 0;
        // (no position while a seek flushes: where the stream was last
        // shown, a seek to -1 being refused)
        if gst_element_query_position(p.playbin.get(), GST_FORMAT_TIME, &mut pos) == FALSE || pos < 0 {
            pos = gtk::gtk_media_stream_get_timestamp(stream(p)).max(0) * GST_USECOND;
        }
        p.restore_pos.set(pos);
        p.restore_play.set(gtk::gtk_media_stream_get_playing(stream(p)) != FALSE);
        stop_tick(p);
        gst_element_set_state(p.playbin.get(), GST_STATE_READY);
        flush_bus(p);
        if p.seeking.get() {
            p.seeking.set(false);
            gtk::gtk_media_stream_seek_success(stream(p));
        }
        p.restore_seek.set(false);
        set_sub_uri(p, file_index);
        p.reloading.set(true);
        gst_element_set_state(p.playbin.get(), GST_STATE_PAUSED);
    }

    // --- Bus ---

    unsafe fn on_prepared(p: &Imp) {
        let playbin = p.playbin.get();
        let mut duration: i64 = 0;
        if gst_element_query_duration(playbin, GST_FORMAT_TIME, &mut duration) == FALSE || duration < 0 {
            duration = 0;
        }
        let mut seekable: gl::gboolean = FALSE;
        let q = gst_query_new_seeking(GST_FORMAT_TIME);
        if gst_element_query(playbin, q) != FALSE {
            gst_query_parse_seeking(q, null_mut(), &mut seekable, null_mut(), null_mut());
        }
        gst_mini_object_unref(q);
        let mut n_video: c_int = 0;
        let mut n_audio: c_int = 0;
        gobject::g_object_get(playbin.cast(), c"n-video".as_ptr(), &mut n_video as *mut c_int, c"n-audio".as_ptr(),
                              &mut n_audio as *mut c_int, null_mut::<c_char>());
        gtk::gtk_media_stream_stream_prepared(stream(p), (n_audio > 0) as gl::gboolean, (n_video > 0) as gl::gboolean,
                                              seekable, duration / GST_USECOND);
        apply_subtitles(p);
        emit_tracks_changed(p);
    }

    /// An ASYNC_DONE that cannot end a seek: one left from an earlier
    /// state change (the preroll of a pause) can come after the seek
    /// started. The seek is done once the pipeline is no longer on its way
    /// to PAUSED (prerolled) and tells a position; its own ASYNC_DONE
    /// follows otherwise
    unsafe fn seek_in_flight(p: &Imp) -> bool {
        let playbin = p.playbin.get();
        let mut pending: c_int = 0;
        if gst_element_get_state(playbin, null_mut(), &mut pending, 0) != GST_STATE_CHANGE_ASYNC {
            return false;
        }
        let mut pos: i64 = 0;
        pending == GST_STATE_PAUSED ||
            gst_element_query_position(playbin, GST_FORMAT_TIME, &mut pos) == FALSE || pos < 0
    }

    unsafe fn on_async_done(p: &Imp) {
        let s = stream(p);
        if (p.seeking.get() || p.restore_seek.get()) && !p.reloading.get() &&
           gtk::gtk_media_stream_is_prepared(s) != FALSE && seek_in_flight(p)
        {
            return;
        }
        if gtk::gtk_media_stream_is_prepared(s) == FALSE {
            on_prepared(p);
        } else if p.reloading.get() {
            p.reloading.set(false);
            apply_subtitles(p);
            emit_tracks_changed(p);
            p.restore_seek.set(true);
            gst_element_seek_simple(p.playbin.get(), GST_FORMAT_TIME, GST_SEEK_FLAG_FLUSH | GST_SEEK_FLAG_ACCURATE,
                                    p.restore_pos.get());
            if p.restore_play.get() {
                gst_element_set_state(p.playbin.get(), GST_STATE_PLAYING);
                start_tick(p);
            }
        } else if p.seeking.get() {
            p.seeking.set(false);
            gtk::gtk_media_stream_seek_success(s);
            update_position(p);
        } else if p.restore_seek.get() {
            p.restore_seek.set(false);
            update_position(p);
        }
    }

    unsafe extern "C" fn on_bus(_bus: *mut GstBus, msg: *mut GstMessage, data: *mut c_void) -> gl::gboolean {
        let p = imp_of(data);
        let s = stream(p);
        if !p.opened.get() {
            return TRUE; // about a file closed since
        }
        match (*msg).type_ {
            GST_MESSAGE_ERROR => {
                let mut err: *mut gl::GError = null_mut();
                gst_message_parse_error(msg, &mut err, null_mut());
                stop_tick(p);
                if p.seeking.get() {
                    p.seeking.set(false);
                    gtk::gtk_media_stream_seek_failed(s);
                }
                if !err.is_null() {
                    gtk::gtk_media_stream_gerror(s, err); // takes err
                }
            }
            GST_MESSAGE_EOS => {
                stop_tick(p);
                p.eos.set(true);
                if gtk::gtk_media_stream_is_prepared(s) != FALSE {
                    gtk::gtk_media_stream_update(s, gtk::gtk_media_stream_get_duration(s));
                    gtk::gtk_media_stream_stream_ended(s);
                }
            }
            GST_MESSAGE_ASYNC_DONE => {
                if (*msg).src == p.playbin.get() {
                    on_async_done(p);
                }
            }
            _ => {}
        }
        TRUE
    }

    // --- GtkMediaStream / GtkMediaFile ---

    unsafe fn ensure_playbin(p: &Imp) -> bool {
        if !p.playbin.get().is_null() {
            return true;
        }
        if gst_init_check(null_mut(), null_mut(), null_mut()) == FALSE {
            return false;
        }
        let playbin = gst_element_factory_make(c"playbin".as_ptr(), std::ptr::null());
        let sink = gst_element_factory_make(c"appsink".as_ptr(), std::ptr::null());
        if playbin.is_null() || sink.is_null() {
            if !playbin.is_null() {
                gst_object_unref(playbin);
            }
            if !sink.is_null() {
                gst_object_unref(sink);
            }
            return false;
        }
        let caps = gst_caps_new_simple(c"video/x-raw".as_ptr(), c"format".as_ptr(), gobject::G_TYPE_STRING,
                                       c"BGRA".as_ptr(), null_mut::<c_char>());
        gobject::g_object_set(sink.cast(), c"caps".as_ptr(), caps, c"enable-last-sample".as_ptr(), FALSE,
                              c"max-buffers".as_ptr(), 2 as c_uint, null_mut::<c_char>());
        gst_mini_object_unref(caps);
        let mut callbacks = GstAppSinkCallbacks { eos: None, new_preroll: Some(on_new_preroll),
                                                  new_sample: Some(on_new_sample), new_event: None,
                                                  propose_allocation: None, reserved: [null_mut(); GST_PADDING - 2] };
        let me = p.obj().as_ptr() as *mut c_void;
        gst_app_sink_set_callbacks(sink, &mut callbacks, me, None);
        gobject::g_object_set(playbin.cast(), c"video-sink".as_ptr(), sink, null_mut::<c_char>());
        p.playbin.set(gst_object_ref_sink(playbin));
        // A new playbin per file: keep the volume of the previous one
        let s = stream(p);
        let volume = gtk::gtk_media_stream_get_volume(s);
        gobject::g_object_set(playbin.cast(), c"mute".as_ptr(), gtk::gtk_media_stream_get_muted(s),
                              c"volume".as_ptr(), volume * volume * volume, null_mut::<c_char>());
        let bus = gst_element_get_bus(playbin);
        p.bus_watch.set(gst_bus_add_watch(bus, on_bus, me));
        gst_object_unref(bus);
        true
    }

    /// A playbin is never reused for another file: its stream synchronizer
    /// numbers its pads from 0 again once in NULL, while pads requested late
    /// by a streaming thread can survive, and the next file then aborts
    /// GStreamer with "Padname sink_1 is not unique".
    pub(super) unsafe fn release_playbin(p: &Imp) {
        let playbin = p.playbin.get();
        if playbin.is_null() {
            return;
        }
        gst_element_set_state(playbin, GST_STATE_NULL);
        if p.bus_watch.get() != 0 {
            gl::g_source_remove(p.bus_watch.get());
        }
        p.bus_watch.set(0);
        p.playbin.set(null_mut());
        gst_object_unref(playbin);
    }

    unsafe fn find_sub_files(p: &Imp, path: *const c_char) {
        gl::g_free(p.dir.replace(null_mut()).cast());
        gl::g_strfreev(p.sub_files.replace(null_mut()));
        p.dir.set(gl::g_path_get_dirname(path));
        let dir = gl::g_dir_open(p.dir.get(), 0, null_mut());
        if dir.is_null() {
            return;
        }
        let mut names: Vec<*mut c_char> = Vec::new();
        while names.len() < MAX_DIR_ENTRIES {
            let n = gl::g_dir_read_name(dir);
            if n.is_null() {
                break;
            }
            names.push(gl::g_strdup(n));
        }
        gl::g_dir_close(dir);
        let base = gl::g_path_get_basename(path);
        let list: Vec<&[u8]> = names.iter().filter_map(|&n| crate::glib::cstr(n)).collect();
        p.sub_files.set(crate::glib::strv(&subtitle_files(crate::glib::cstr(base).unwrap_or_default(), &list)));
        gl::g_free(base.cast());
        for n in names {
            gl::g_free(n.cast());
        }
    }

    unsafe fn player_open(p: &Imp) {
        let s = stream(p);
        let file = p.obj().as_ptr() as *mut gtk::GtkMediaFile;
        let gfile = gtk::gtk_media_file_get_file(file);
        let path = if gfile.is_null() { null_mut() } else { gio::g_file_get_path(gfile) };
        if path.is_null() {
            gtk::gtk_media_stream_error(s, gio::g_io_error_quark(), gio::G_IO_ERROR_NOT_SUPPORTED,
                                        tr_static("Only local files can be played"));
            return;
        }
        if !ensure_playbin(p) {
            gtk::gtk_media_stream_error(s, gio::g_io_error_quark(), gio::G_IO_ERROR_NOT_SUPPORTED,
                                        c"GStreamer has no playbin (install gstreamer1.0-plugins-base)".as_ptr());
            gl::g_free(path.cast());
            return;
        }
        p.eos.set(false);
        p.seeking.set(false);
        p.reloading.set(false);
        p.restore_seek.set(false);
        find_sub_files(p, path);
        // A subtitle file beside the video is shown from the start
        p.sel_embedded.set(-1);
        let files = p.sub_files.get();
        p.sel_file.set(if !files.is_null() && !(*files).is_null() { 0 } else { -1 });

        let playbin = p.playbin.get();
        let uri = gio::g_file_get_uri(gfile);
        gobject::g_object_set(playbin.cast(), c"uri".as_ptr(), uri, null_mut::<c_char>());
        set_sub_uri(p, p.sel_file.get());
        let mut flags: c_uint = 0;
        gobject::g_object_get(playbin.cast(), c"flags".as_ptr(), &mut flags as *mut c_uint, null_mut::<c_char>());
        gobject::g_object_set(playbin.cast(), c"flags".as_ptr(), flags | PLAY_FLAG_TEXT, null_mut::<c_char>());
        gl::g_free(uri.cast());
        gl::g_free(path.cast());
        p.opened.set(true);
        gst_element_set_state(playbin, GST_STATE_PAUSED);
    }

    unsafe fn player_close(p: &Imp) {
        let s = stream(p);
        // First: unpreparing pauses the stream, which must not reopen the file
        p.opened.set(false);
        stop_tick(p);
        release_playbin(p);
        clear_frames(p);
        gl::g_strfreev(p.sub_files.replace(null_mut()));
        gl::g_free(p.dir.replace(null_mut()).cast());
        gl::g_free(p.sub_uri_loaded.replace(null_mut()).cast());
        p.sub_file_loaded.set(-1);
        p.sel_embedded.set(-1);
        p.sel_file.set(-1);
        p.seeking.set(false);
        p.reloading.set(false);
        p.restore_seek.set(false);
        if gtk::gtk_media_stream_is_prepared(s) != FALSE {
            gtk::gtk_media_stream_stream_unprepared(s);
        }
        emit_tracks_changed(p);
    }

    unsafe fn player_play(p: &Imp) -> bool {
        if !p.opened.get() {
            return false;
        }
        if p.eos.get() {
            p.eos.set(false);
            gst_element_seek_simple(p.playbin.get(), GST_FORMAT_TIME, GST_SEEK_FLAG_FLUSH, 0);
        }
        if p.reloading.get() {
            p.restore_play.set(true);
            return true;
        }
        gst_element_set_state(p.playbin.get(), GST_STATE_PLAYING);
        start_tick(p);
        true
    }

    unsafe fn player_pause(p: &Imp) {
        stop_tick(p);
        if p.reloading.get() {
            p.restore_play.set(false);
            return;
        }
        if !p.opened.get() {
            return;
        }
        gst_element_set_state(p.playbin.get(), GST_STATE_PAUSED);
        update_position(p);
    }

    unsafe fn player_seek(p: &Imp, timestamp: i64) {
        if !p.opened.get() || p.reloading.get() ||
           gst_element_seek_simple(p.playbin.get(), GST_FORMAT_TIME, GST_SEEK_FLAG_FLUSH | GST_SEEK_FLAG_ACCURATE,
                                   timestamp.wrapping_mul(GST_USECOND)) == FALSE
        {
            gtk::gtk_media_stream_seek_failed(stream(p));
            return;
        }
        p.eos.set(false);
        p.seeking.set(true);
    }

    // --- Public API ---

    pub fn new() -> *mut gtk::GtkMediaStream {
        crate::gtk_glue::adopt();
        let player: MediaPlayer = glib::Object::new();
        use gtk4::glib::translate::IntoGlibPtr;
        IntoGlibPtr::<*mut gtk::GtkMediaStream>::into_glib_ptr(player.upcast::<gtk4::MediaStream>())
    }

    /// The player behind stream, if it is one
    unsafe fn player_of<'a>(s: *mut gtk::GtkMediaStream) -> Option<&'a Imp> {
        if s.is_null() ||
           gobject::g_type_check_instance_is_a(s.cast(), { use gtk4::glib::translate::IntoGlib; MediaPlayer::static_type().into_glib() }) == FALSE
        {
            return None;
        }
        Some(imp_of(s.cast()))
    }

    pub unsafe fn track_labels(s: *mut gtk::GtkMediaStream, kind: c_int) -> *mut *mut c_char {
        let Some(p) = player_of(s) else { return null_mut() };
        let mut labels: Vec<*mut c_char> = Vec::new();
        if kind == MEDIA_TRACK_AUDIO {
            let n = n_streams(p, c"n-audio");
            for i in 0..n {
                labels.push(stream_label(p, c"get-audio-tags", i, i as c_uint));
            }
        } else if gtk::gtk_media_stream_is_prepared(s) != FALSE {
            let (embedded, _) = embedded_text_streams(p);
            for (i, &e) in embedded.iter().enumerate() {
                labels.push(stream_label(p, c"get-text-tags", e, i as c_uint));
            }
            let files = p.sub_files.get();
            let mut i = 0;
            while !files.is_null() && !(*files.add(i)).is_null() {
                labels.push(gl::g_strdup(*files.add(i)));
                i += 1;
            }
        }
        let out = gl::g_malloc((labels.len() + 1) * std::mem::size_of::<*mut c_char>()) as *mut *mut c_char;
        for (i, l) in labels.iter().enumerate() {
            *out.add(i) = *l;
        }
        *out.add(labels.len()) = null_mut();
        out
    }

    unsafe fn n_embedded_text(p: &Imp) -> c_uint {
        embedded_text_streams(p).0.len() as c_uint
    }

    pub unsafe fn get_track(s: *mut gtk::GtkMediaStream, kind: c_int) -> c_int {
        let Some(p) = player_of(s) else { return -1 };
        if gtk::gtk_media_stream_is_prepared(s) == FALSE {
            return -1;
        }
        if kind == MEDIA_TRACK_AUDIO {
            let mut cur: c_int = -1;
            if n_streams(p, c"n-audio") > 0 {
                gobject::g_object_get(p.playbin.get().cast(), c"current-audio".as_ptr(), &mut cur as *mut c_int,
                                      null_mut::<c_char>());
            }
            return if cur.max(0) < n_streams(p, c"n-audio") { cur.max(0) } else { -1 };
        }
        if p.sel_file.get() >= 0 {
            return n_embedded_text(p) as c_int + p.sel_file.get();
        }
        p.sel_embedded.get()
    }

    pub unsafe fn set_track(s: *mut gtk::GtkMediaStream, kind: c_int, index: c_int) {
        let Some(p) = player_of(s) else { return };
        if gtk::gtk_media_stream_is_prepared(s) == FALSE || p.reloading.get() {
            return;
        }
        if kind == MEDIA_TRACK_AUDIO {
            if index < 0 || index >= n_streams(p, c"n-audio") {
                return;
            }
            gobject::g_object_set(p.playbin.get().cast(), c"current-audio".as_ptr(), index, null_mut::<c_char>());
            emit_tracks_changed(p);
            return;
        }
        let n_embedded = n_embedded_text(p) as c_int;
        let files = p.sub_files.get();
        let n_files = if files.is_null() { 0 } else { gl::g_strv_length(files) as c_int };
        if index >= n_embedded + n_files {
            return;
        }
        p.sel_embedded.set(if index >= 0 && index < n_embedded { index } else { -1 });
        p.sel_file.set(if index >= n_embedded { index - n_embedded } else { -1 });
        if p.sel_file.get() >= 0 && p.sel_file.get() != p.sub_file_loaded.get() {
            reload_with_sub_file(p, p.sel_file.get());
        } else {
            apply_subtitles(p);
            redraw_paused(p);
        }
        emit_tracks_changed(p);
    }

    pub unsafe fn connect_tracks_changed(s: *mut gtk::GtkMediaStream, callback: Option<unsafe extern "C" fn()>,
                                         object: *mut c_void) {
        if player_of(s).is_some() {
            gobject::g_signal_connect_object(s.cast(), c"tracks-changed".as_ptr(), callback, object.cast(), 0);
        }
    }

}

/// A new stream with no file
pub extern "C" fn media_player_new() -> *mut GtkMediaStream {
    #[cfg(have_gstreamer)]
    {
        player::new()
    }
    #[cfg(not(have_gstreamer))]
    unsafe {
        gtk4::ffi::gtk_media_file_new() as *mut GtkMediaStream
    }
}

/// Labels of the tracks of kind, NULL-terminated; NULL when the stream has
/// no choice of tracks
///
/// # Safety
/// stream: NULL or a GtkMediaStream.
pub unsafe extern "C" fn media_player_track_labels(stream: *mut GtkMediaStream, kind: c_int) -> *mut *mut c_char {
    #[cfg(have_gstreamer)]
    {
        player::track_labels(stream, kind)
    }
    #[cfg(not(have_gstreamer))]
    {
        let _ = (stream, kind);
        std::ptr::null_mut()
    }
}

/// Index of the current track of kind in the labels; -1 for none
///
/// # Safety
/// stream: NULL or a GtkMediaStream.
pub unsafe extern "C" fn media_player_get_track(stream: *mut GtkMediaStream, kind: c_int) -> c_int {
    #[cfg(have_gstreamer)]
    {
        player::get_track(stream, kind)
    }
    #[cfg(not(have_gstreamer))]
    {
        let _ = (stream, kind);
        -1
    }
}

/// Play track index of kind (-1: subtitles off)
///
/// # Safety
/// stream: NULL or a GtkMediaStream.
pub unsafe extern "C" fn media_player_set_track(stream: *mut GtkMediaStream, kind: c_int, index: c_int) {
    #[cfg(have_gstreamer)]
    player::set_track(stream, kind, index);
    #[cfg(not(have_gstreamer))]
    let _ = (stream, kind, index);
}

/// The next track of kind, after the last the first; subtitles go through
/// "off" after the last. FALSE when there is nothing to change.
///
/// # Safety
/// stream: NULL or a GtkMediaStream.
pub unsafe extern "C" fn media_player_cycle_track(stream: *mut GtkMediaStream, kind: c_int) -> gl::gboolean {
    let labels = media_player_track_labels(stream, kind);
    let n = if labels.is_null() { 0 } else { gl::g_strv_length(labels) as c_int };
    gl::g_strfreev(labels);
    let cur = media_player_get_track(stream, kind);
    if kind == MEDIA_TRACK_AUDIO {
        if n < 2 {
            return gl::GFALSE;
        }
        media_player_set_track(stream, kind, (cur + 1) % n);
    } else {
        if n < 1 {
            return gl::GFALSE;
        }
        media_player_set_track(stream, kind, if cur + 1 < n { cur + 1 } else { -1 });
    }
    gl::GTRUE
}

/// Call callback(stream, object) when the tracks or the current ones
/// change, while object lives
///
/// # Safety
/// stream: NULL or a GtkMediaStream; object a GObject.
pub unsafe extern "C" fn media_player_connect_tracks_changed(stream: *mut GtkMediaStream,
                                                             callback: Option<unsafe extern "C" fn()>,
                                                             object: *mut c_void) {
    #[cfg(have_gstreamer)]
    player::connect_tracks_changed(stream, callback, object);
    #[cfg(not(have_gstreamer))]
    let _ = (stream, callback, object);
}
