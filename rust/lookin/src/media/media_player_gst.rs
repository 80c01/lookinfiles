//! The GStreamer C API media_player.rs calls (the structures of the C headers
//! and constants it reads)
#![cfg(have_gstreamer)]

use gtk4::glib::ffi::{gboolean, GError};
use gtk4::glib::gobject_ffi::GValue;
use std::ffi::{c_char, c_int, c_uint, c_void};

pub type GstElement = c_void;
pub type GstBus = c_void;
pub type GstPad = c_void;
pub type GstCaps = c_void;
pub type GstSample = c_void;
pub type GstBuffer = c_void;
pub type GstQuery = c_void;
pub type GstTagList = c_void;
pub type GstIterator = c_void;
pub type GstAppSink = c_void;

pub const GST_STATE_NULL: c_int = 1;
pub const GST_STATE_READY: c_int = 2;
pub const GST_STATE_PAUSED: c_int = 3;
pub const GST_STATE_PLAYING: c_int = 4;
pub const GST_STATE_CHANGE_ASYNC: c_int = 2;
pub const GST_FORMAT_TIME: c_int = 3;
pub const GST_SEEK_FLAG_FLUSH: c_uint = 1 << 0;
pub const GST_SEEK_FLAG_ACCURATE: c_uint = 1 << 1;
pub const GST_MAP_READ: c_uint = 1 << 0;
pub const GST_FLOW_OK: c_int = 0;
pub const GST_ITERATOR_OK: c_int = 1;
pub const GST_MESSAGE_EOS: c_uint = 1 << 0;
pub const GST_MESSAGE_ERROR: c_uint = 1 << 1;
pub const GST_MESSAGE_ASYNC_DONE: c_uint = 1 << 21;
pub const GST_USECOND: i64 = 1000;
pub const GST_VIDEO_MAX_PLANES: usize = 4;
pub const GST_PADDING: usize = 4;

/// GstMiniObject
#[repr(C)]
pub struct GstMiniObject {
    pub type_: usize,
    pub refcount: c_int,
    pub lockcount: c_int,
    pub flags: c_uint,
    pub copy: *mut c_void,
    pub dispose: *mut c_void,
    pub free: *mut c_void,
    pub priv_uint: c_uint,
    pub priv_pointer: *mut c_void,
}

/// GstMessage (its public start)
#[repr(C)]
pub struct GstMessage {
    pub mini_object: GstMiniObject,
    pub type_: c_uint,
    pub timestamp: u64,
    pub src: *mut c_void,
}

/// GstVideoInfo
#[repr(C)]
pub struct GstVideoInfo {
    pub finfo: *const c_void,
    pub interlace_mode: c_int,
    pub flags: c_int,
    pub width: c_int,
    pub height: c_int,
    pub size: usize,
    pub views: c_int,
    pub chroma_site: c_int,
    pub colorimetry: [c_int; 4],
    pub par_n: c_int,
    pub par_d: c_int,
    pub fps_n: c_int,
    pub fps_d: c_int,
    pub offset: [usize; GST_VIDEO_MAX_PLANES],
    pub stride: [c_int; GST_VIDEO_MAX_PLANES],
    pub abi: [*mut c_void; GST_PADDING],
}

/// GstMapInfo
#[repr(C)]
pub struct GstMapInfo {
    pub memory: *mut c_void,
    pub flags: c_uint,
    pub data: *mut u8,
    pub size: usize,
    pub maxsize: usize,
    pub user_data: [*mut c_void; 4],
    pub reserved: [*mut c_void; GST_PADDING],
}

/// GstVideoFrame
#[repr(C)]
pub struct GstVideoFrame {
    pub info: GstVideoInfo,
    pub flags: c_int,
    pub buffer: *mut GstBuffer,
    pub meta: *mut c_void,
    pub id: c_int,
    pub data: [*mut c_void; GST_VIDEO_MAX_PLANES],
    pub map: [GstMapInfo; GST_VIDEO_MAX_PLANES],
    pub reserved: [*mut c_void; GST_PADDING],
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(std::mem::size_of::<GstVideoInfo>() == 152);
    assert!(std::mem::offset_of!(GstVideoInfo, par_n) == 56);
    assert!(std::mem::offset_of!(GstVideoInfo, stride) == 104);
    assert!(std::mem::size_of::<GstVideoFrame>() == 664);
    assert!(std::mem::offset_of!(GstVideoFrame, data) == 184);
    assert!(std::mem::offset_of!(GstMessage, type_) == 64);
    assert!(std::mem::offset_of!(GstMessage, src) == 80);
    assert!(std::mem::size_of::<GstAppSinkCallbacks>() == 56);
};

pub type FlowFunc = unsafe extern "C" fn(*mut GstAppSink, *mut c_void) -> c_int;

/// GstAppSinkCallbacks
#[repr(C)]
pub struct GstAppSinkCallbacks {
    pub eos: Option<unsafe extern "C" fn(*mut GstAppSink, *mut c_void)>,
    pub new_preroll: Option<FlowFunc>,
    pub new_sample: Option<FlowFunc>,
    pub new_event: Option<unsafe extern "C" fn(*mut GstAppSink, *mut c_void) -> gboolean>,
    pub propose_allocation: Option<unsafe extern "C" fn(*mut GstAppSink, *mut GstQuery, *mut c_void) -> gboolean>,
    pub reserved: [*mut c_void; GST_PADDING - 2],
}

pub type BusFunc = unsafe extern "C" fn(*mut GstBus, *mut GstMessage, *mut c_void) -> gboolean;

extern "C" {
    pub fn gst_init_check(argc: *mut c_int, argv: *mut *mut *mut c_char, error: *mut *mut GError) -> gboolean;
    pub fn gst_element_factory_make(factory: *const c_char, name: *const c_char) -> *mut GstElement;
    pub fn gst_object_unref(object: *mut c_void);
    pub fn gst_object_ref_sink(object: *mut c_void) -> *mut c_void;
    pub fn gst_mini_object_unref(object: *mut c_void);
    pub fn gst_caps_new_simple(media_type: *const c_char, field: *const c_char, ...) -> *mut GstCaps;
    pub fn gst_app_sink_set_callbacks(sink: *mut GstAppSink, callbacks: *mut GstAppSinkCallbacks,
                                      user_data: *mut c_void, notify: Option<unsafe extern "C" fn(*mut c_void)>);
    pub fn gst_app_sink_pull_sample(sink: *mut GstAppSink) -> *mut GstSample;
    pub fn gst_app_sink_pull_preroll(sink: *mut GstAppSink) -> *mut GstSample;
    pub fn gst_sample_get_buffer(sample: *mut GstSample) -> *mut GstBuffer;
    pub fn gst_sample_get_caps(sample: *mut GstSample) -> *mut GstCaps;
    pub fn gst_video_info_from_caps(info: *mut GstVideoInfo, caps: *const GstCaps) -> gboolean;
    pub fn gst_video_frame_map(frame: *mut GstVideoFrame, info: *const GstVideoInfo, buffer: *mut GstBuffer,
                               flags: c_uint) -> gboolean;
    pub fn gst_video_frame_unmap(frame: *mut GstVideoFrame);
    pub fn gst_element_set_state(element: *mut GstElement, state: c_int) -> c_int;
    pub fn gst_element_get_state(element: *mut GstElement, state: *mut c_int, pending: *mut c_int, timeout: u64)
                                 -> c_int;
    pub fn gst_element_get_bus(element: *mut GstElement) -> *mut GstBus;
    pub fn gst_bus_add_watch(bus: *mut GstBus, func: BusFunc, data: *mut c_void) -> c_uint;
    pub fn gst_bus_set_flushing(bus: *mut GstBus, flushing: gboolean);
    pub fn gst_element_query_position(element: *mut GstElement, format: c_int, cur: *mut i64) -> gboolean;
    pub fn gst_element_query_duration(element: *mut GstElement, format: c_int, duration: *mut i64) -> gboolean;
    pub fn gst_element_seek_simple(element: *mut GstElement, format: c_int, flags: c_uint, pos: i64) -> gboolean;
    pub fn gst_element_query(element: *mut GstElement, query: *mut GstQuery) -> gboolean;
    pub fn gst_query_new_seeking(format: c_int) -> *mut GstQuery;
    pub fn gst_query_parse_seeking(query: *mut GstQuery, format: *mut c_int, seekable: *mut gboolean,
                                   start: *mut i64, end: *mut i64);
    pub fn gst_message_parse_error(message: *mut GstMessage, error: *mut *mut GError, debug: *mut *mut c_char);
    pub fn gst_pad_get_peer(pad: *mut GstPad) -> *mut GstPad;
    pub fn gst_pad_get_parent_element(pad: *mut GstPad) -> *mut GstElement;
    pub fn gst_element_iterate_sink_pads(element: *mut GstElement) -> *mut GstIterator;
    pub fn gst_iterator_next(it: *mut GstIterator, elem: *mut GValue) -> c_int;
    pub fn gst_iterator_free(it: *mut GstIterator);
    pub fn gst_tag_list_get_string(list: *const GstTagList, tag: *const c_char, value: *mut *mut c_char)
                                   -> gboolean;
    pub fn gst_tag_get_language_name(language_code: *const c_char) -> *const c_char;
}
