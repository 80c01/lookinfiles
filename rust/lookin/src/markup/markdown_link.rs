//! Links that can be followed in rendered Markdown (src/markup/markdown_link.h)
//!
//! Written on the C API of GTK, as the C was.

use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

const LINKS_KEY: &CStr = c"lookin-md-links"; // buffer: GArray of MdLink (links on)
const HANDLER_KEY: &CStr = c"lookin-md-handler"; // view: LinkHandler

#[repr(C)]
struct MdLink {
    start: c_int, // character offsets in the buffer
    end: c_int,
    url: *mut c_char,
}

/// Called with the view, the URL and the data given to markdown_link_attach()
pub type MarkdownLinkFunc = Option<unsafe extern "C" fn(*mut gtk::GtkTextView, *const c_char, *mut c_void)>;

struct LinkHandler {
    func: unsafe extern "C" fn(*mut gtk::GtkTextView, *const c_char, *mut c_void),
    data: *mut c_void,
}

macro_rules! callback {
    ($f:expr, $t:ty) => {
        std::mem::transmute::<$t, unsafe extern "C" fn()>($f)
    };
}

unsafe extern "C" fn link_clear(p: *mut c_void) {
    glib::g_free((*(p as *mut MdLink)).url.cast());
}

unsafe fn links_of(buffer: *mut gtk::GtkTextBuffer) -> *mut glib::GArray {
    if buffer.is_null() {
        return null_mut();
    }
    gobject::g_object_get_data(buffer.cast(), LINKS_KEY.as_ptr()) as *mut glib::GArray
}

unsafe fn link_at(links: *mut glib::GArray, i: c_uint) -> *mut MdLink {
    ((*links).data as *mut MdLink).add(i as usize)
}

/// Renderer side: TRUE when the links of buffer are recorded
///
/// # Safety
/// `buffer` is NULL or a GtkTextBuffer.
#[no_mangle]
pub unsafe extern "C" fn markdown_link_enabled(buffer: *mut gtk::GtkTextBuffer) -> glib::gboolean {
    (!links_of(buffer).is_null()) as glib::gboolean
}

/// Forget the recorded links (the buffer is rendered again)
///
/// # Safety
/// `buffer` is NULL or a GtkTextBuffer.
#[no_mangle]
pub unsafe extern "C" fn markdown_link_clear(buffer: *mut gtk::GtkTextBuffer) {
    let links = links_of(buffer);
    if !links.is_null() {
        glib::g_array_set_size(links, 0);
    }
}

/// Record a link to url on the text from start to end
///
/// # Safety
/// `buffer` is NULL or a GtkTextBuffer, start and end iterators of it,
/// `url` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn markdown_link_add(buffer: *mut gtk::GtkTextBuffer, start: *const gtk::GtkTextIter,
                                           end: *const gtk::GtkTextIter, url: *const c_char) {
    let links = links_of(buffer);
    if links.is_null() || url.is_null() {
        return;
    }
    let l = MdLink { start: gtk::gtk_text_iter_get_offset(start), end: gtk::gtk_text_iter_get_offset(end),
                     url: glib::g_strdup(url) };
    glib::g_array_append_vals(links, (&l as *const MdLink).cast(), 1);
}

/// Links recorded in buffer, in text order (table cells not included)
///
/// # Safety
/// `buffer` is NULL or a GtkTextBuffer.
#[no_mangle]
pub unsafe extern "C" fn markdown_link_count(buffer: *mut gtk::GtkTextBuffer) -> c_uint {
    let links = links_of(buffer);
    if links.is_null() {
        0
    } else {
        (*links).len
    }
}

/// URL of link i and its text range (start / end may be NULL), or NULL
///
/// # Safety
/// `buffer` is NULL or a GtkTextBuffer, start and end NULL or iterators to fill.
#[no_mangle]
pub unsafe extern "C" fn markdown_link_get(buffer: *mut gtk::GtkTextBuffer, i: c_uint, start: *mut gtk::GtkTextIter,
                                           end: *mut gtk::GtkTextIter) -> *const c_char {
    let links = links_of(buffer);
    if links.is_null() || i >= (*links).len {
        return std::ptr::null();
    }
    let l = &*link_at(links, i);
    if !start.is_null() {
        gtk::gtk_text_buffer_get_iter_at_offset(buffer, start, l.start);
    }
    if !end.is_null() {
        gtk::gtk_text_buffer_get_iter_at_offset(buffer, end, l.end);
    }
    l.url
}

/// Index of the link at iter, or -1
///
/// # Safety
/// `buffer` is NULL or a GtkTextBuffer, `iter` an iterator.
#[no_mangle]
pub unsafe extern "C" fn markdown_link_index_at(buffer: *mut gtk::GtkTextBuffer, iter: *const gtk::GtkTextIter) -> c_int {
    let links = links_of(buffer);
    if links.is_null() {
        return -1;
    }
    let offset = gtk::gtk_text_iter_get_offset(iter);
    for i in 0..(*links).len {
        let l = &*link_at(links, i);
        if offset >= l.start && offset < l.end {
            return i as c_int;
        }
    }
    -1
}

/// Follow url in view as if it was clicked
///
/// # Safety
/// `view` is NULL or a GtkTextView, `url` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn markdown_link_activate(view: *mut gtk::GtkTextView, url: *const c_char) {
    let h = if view.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(view.cast(), HANDLER_KEY.as_ptr()) as *mut LinkHandler
    };
    if !h.is_null() && !url.is_null() {
        ((*h).func)(view, url, (*h).data);
    }
}

/// Link under the widget point (x, y) of view, or -1
unsafe fn link_at_point(view: *mut gtk::GtkTextView, x: f64, y: f64) -> c_int {
    let (mut bx, mut by) = (0, 0);
    gtk::gtk_text_view_window_to_buffer_coords(view, gtk::GTK_TEXT_WINDOW_WIDGET, x as c_int, y as c_int, &mut bx,
                                               &mut by);
    let mut iter = std::mem::zeroed::<gtk::GtkTextIter>();
    if gtk::gtk_text_view_get_iter_at_location(view, &mut iter, bx, by) == 0 {
        return -1;
    }
    markdown_link_index_at(gtk::gtk_text_view_get_buffer(view), &iter)
}

unsafe extern "C" fn on_released(gesture: *mut gtk::GtkGestureClick, n_press: c_int, x: f64, y: f64, _data: *mut c_void) {
    let view = gtk::gtk_event_controller_get_widget(gesture.cast()) as *mut gtk::GtkTextView;
    let buffer = gtk::gtk_text_view_get_buffer(view);
    // Not at the end of a selection drag
    if n_press != 1 || gtk::gtk_text_buffer_get_has_selection(buffer) != 0 {
        return;
    }
    let i = link_at_point(view, x, y);
    if i >= 0 {
        markdown_link_activate(view, markdown_link_get(buffer, i as c_uint, null_mut(), null_mut()));
    }
}

unsafe extern "C" fn on_motion(motion: *mut gtk::GtkEventControllerMotion, x: f64, y: f64, _data: *mut c_void) {
    let view = gtk::gtk_event_controller_get_widget(motion.cast());
    let name = if link_at_point(view.cast(), x, y) >= 0 { c"pointer".as_ptr() } else { std::ptr::null() };
    gtk::gtk_widget_set_cursor_from_name(view, name);
}

unsafe extern "C" fn on_label_link(_label: *mut gtk::GtkLabel, uri: *const c_char, data: *mut c_void) -> glib::gboolean {
    markdown_link_activate(data.cast(), uri);
    glib::GTRUE // not GTK's default (open with the system)
}

type LabelLinkHandler = unsafe extern "C" fn(*mut gtk::GtkLabel, *const c_char, *mut c_void) -> glib::gboolean;
type ReleasedHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);
type MotionHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerMotion, f64, f64, *mut c_void);

/// A table cell label with <a href> links: clicking one follows it in view
///
/// # Safety
/// `label` is a GtkLabel, `view` a GtkTextView.
#[no_mangle]
pub unsafe extern "C" fn markdown_link_connect_label(label: *mut gtk::GtkWidget, view: *mut gtk::GtkTextView) {
    gobject::g_signal_connect_object(label.cast(), c"activate-link".as_ptr(),
                                     Some(callback!(on_label_link, LabelLinkHandler)), view.cast(), 0);
}

unsafe extern "C" fn handler_free(p: *mut c_void) {
    drop(Box::from_raw(p as *mut LinkHandler));
}

unsafe extern "C" fn links_unref(p: *mut c_void) {
    glib::g_array_unref(p.cast());
}

/// Follow the links rendered in view with func (data: its user data)
///
/// # Safety
/// `view` is NULL or a GtkTextView; data stays valid as long as the view.
#[no_mangle]
pub unsafe extern "C" fn markdown_link_attach(view: *mut gtk::GtkTextView, func: MarkdownLinkFunc, data: *mut c_void) {
    let Some(func) = func else { return };
    if view.is_null() {
        return;
    }
    let h = Box::into_raw(Box::new(LinkHandler { func, data }));
    gobject::g_object_set_data_full(view.cast(), HANDLER_KEY.as_ptr(), h.cast(), Some(handler_free));

    let links = glib::g_array_new(glib::GFALSE, glib::GFALSE, std::mem::size_of::<MdLink>() as c_uint);
    glib::g_array_set_clear_func(links, Some(link_clear));
    gobject::g_object_set_data_full(gtk::gtk_text_view_get_buffer(view).cast(), LINKS_KEY.as_ptr(), links.cast(),
                                    Some(links_unref));

    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gtk4::gdk::ffi::GDK_BUTTON_PRIMARY as c_uint);
    gobject::g_signal_connect_data(click.cast(), c"released".as_ptr(), Some(callback!(on_released, ReleasedHandler)),
                                   null_mut(), None, 0);
    gtk::gtk_widget_add_controller(view.cast(), click.cast());

    let motion = gtk::gtk_event_controller_motion_new();
    gobject::g_signal_connect_data(motion.cast(), c"motion".as_ptr(), Some(callback!(on_motion, MotionHandler)),
                                   null_mut(), None, 0);
    gtk::gtk_widget_add_controller(view.cast(), motion);
}
