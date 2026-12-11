//! "Rendering…" notice of the preview (src/preview/preview_busy.h): when the
//! preview of a newly selected file is not ready after a short delay, the
//! previous preview is dimmed and a spinner with the file name is shown
//! above it, until the new preview is shown or its rendering is cancelled.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_types::AppData;
use crate::gettext::tr;
use crate::widgets::after_frame::{after_frame_cancel, after_frame_new, AfterFrame};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
type SourceFunc = unsafe extern "C" fn(*mut c_void) -> Gboolean;
type DestroyNotify = unsafe extern "C" fn(*mut c_void);

/// Previews ready sooner show no notice (it would only flicker)
const PREVIEW_BUSY_DELAY_MS: c_uint = 150;
/// Opacity of the previous preview while the new one renders
const PREVIEW_BUSY_DIM: f64 = 0.45;
/// Displays expected to take longer show the notice first
const SLOW_DISPLAY_US: f64 = 100.0 * 1000.0;
/// Longest wait for the frame drawing the notice (window hidden: none comes)
const NOTICE_FRAME_WAIT_MS: u32 = 50;
/// Displays of fewer bytes say little about the cost per byte
const LEARN_MIN_BYTES: usize = 4096;
/// Longest wait for the frame of a display being measured
const LEARN_FRAME_WAIT_MS: u32 = 2000;

const BUSY_KEY: &CStr = c"preview-busy";

/// PreviewDisplay of the header
pub const PREVIEW_DISPLAY_TEXT: c_int = 0;
pub const PREVIEW_DISPLAY_DOC: c_int = 1;
pub const PREVIEW_DISPLAY_RENDERED: c_int = 2;

pub struct PreviewBusy {
    content: *mut Widget,
    notice: *mut Widget,
    spinner: *mut Widget,
    label: *mut Widget,
    /// File being rendered
    name: *mut c_char,
    /// Its rendering, or NULL
    cancellable: *mut gio::GCancellable,
    cancelled_id: c_ulong,
    timer_id: c_uint,
    /// Hiding after a cancellation, or 0
    hide_id: c_uint,
    /// Display waiting for the notice to be drawn, or NULL
    then: *mut AfterFrame,
    /// Display measured until its frame, or NULL
    learn: *mut AfterFrame,
}

/// A display measured by preview_busy_learn()
struct BusyLearn {
    pb: *mut PreviewBusy,
    kind: c_int,
    bytes: usize,
    start_us: i64,
}

/// A display of preview_busy_show_then()
struct BusyThen {
    pb: *mut PreviewBusy,
    func: SourceFunc,
    data: *mut c_void,
    destroy: Option<DestroyNotify>,
}

thread_local! {
    /// Microseconds per KB of each kind of display, learnt from the
    /// displays shown; the start values are those of a slow machine
    static US_PER_KB: [Cell<f64>; 3] = const { [Cell::new(100.0), Cell::new(500.0), Cell::new(2000.0)] };
}

fn us_per_kb(kind: c_int) -> f64 {
    US_PER_KB.with(|t| t[kind as usize].get())
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) -> c_ulong {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0)
}

unsafe fn then_cancel(pb: *mut PreviewBusy) {
    let af = (*pb).then;
    (*pb).then = null_mut();
    after_frame_cancel(af);
}

unsafe fn busy_forget(pb: *mut PreviewBusy) {
    if !(*pb).cancellable.is_null() {
        gobject::g_signal_handler_disconnect((*pb).cancellable.cast(), (*pb).cancelled_id);
        (*pb).cancelled_id = 0;
        gobject::g_object_unref((*pb).cancellable.cast());
        (*pb).cancellable = null_mut();
    }
}

unsafe fn busy_hide(pb: *mut PreviewBusy) {
    then_cancel(pb);
    if (*pb).timer_id != 0 {
        glib::g_source_remove((*pb).timer_id);
        (*pb).timer_id = 0;
    }
    if (*pb).hide_id != 0 {
        glib::g_source_remove((*pb).hide_id);
        (*pb).hide_id = 0;
    }
    busy_forget(pb);
    glib::g_free((*pb).name.cast());
    (*pb).name = null_mut();
    if gtk::gtk_widget_get_visible((*pb).notice) != 0 {
        gtk::gtk_spinner_stop((*pb).spinner.cast());
        gtk::gtk_widget_set_visible((*pb).notice, 0);
        gtk::gtk_widget_set_opacity((*pb).content, 1.0);
    }
}

unsafe extern "C" fn preview_busy_free(data: *mut c_void) {
    let pb = data as *mut PreviewBusy;
    then_cancel(pb);
    after_frame_cancel((*pb).learn);
    if (*pb).timer_id != 0 {
        glib::g_source_remove((*pb).timer_id);
    }
    if (*pb).hide_id != 0 {
        glib::g_source_remove((*pb).hide_id);
    }
    busy_forget(pb);
    glib::g_free((*pb).name.cast());
    drop(Box::from_raw(pb));
}

unsafe extern "C" fn on_delay(data: *mut c_void) -> Gboolean {
    let pb = data as *mut PreviewBusy;
    (*pb).timer_id = 0;
    // TRANSLATORS: %s is the name of the file whose preview is being built
    let format = tr("Rendering %s…");
    let name = if (*pb).name.is_null() { c"".as_ptr() } else { (*pb).name as *const c_char };
    let text = glib::g_strdup_printf(format.as_ptr(), name);
    gtk::gtk_label_set_text((*pb).label.cast(), text);
    glib::g_free(text.cast());
    gtk::gtk_widget_set_opacity((*pb).content, PREVIEW_BUSY_DIM);
    gtk::gtk_spinner_start((*pb).spinner.cast());
    gtk::gtk_widget_set_visible((*pb).notice, 1);
    glib::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_hide(data: *mut c_void) -> Gboolean {
    let pb = data as *mut PreviewBusy;
    (*pb).hide_id = 0;
    busy_hide(pb);
    glib::G_SOURCE_REMOVE
}

/// Cancelled on the UI thread: another entry or a newer rendering replaced
/// it. Hidden once idle, so that a rendering started right after (the next
/// file) keeps the notice up instead of waiting the delay again.
unsafe extern "C" fn on_cancelled(_cancellable: *mut gio::GCancellable, data: *mut c_void) {
    let pb = data as *mut PreviewBusy;
    then_cancel(pb);
    busy_forget(pb);
    if (*pb).timer_id != 0 {
        glib::g_source_remove((*pb).timer_id);
        (*pb).timer_id = 0;
    }
    if (*pb).hide_id == 0 {
        // Above idle priority: the text view validating a large preview
        // keeps the main loop busy just below the redraw priority
        (*pb).hide_id = glib::g_idle_add_full(glib::G_PRIORITY_DEFAULT, Some(on_hide), pb.cast(), None);
    }
}

/// Put the notice above content (the Preview page); returns the widget to
/// put in its place
#[no_mangle]
pub unsafe extern "C" fn preview_busy_wrap(content: *mut Widget) -> *mut Widget {
    let notice = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_widget_add_css_class(notice, c"preview-busy".as_ptr());
    gtk::gtk_widget_set_halign(notice, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_valign(notice, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_margin_top(notice, 24);
    gtk::gtk_widget_set_margin_start(notice, 16);
    gtk::gtk_widget_set_margin_end(notice, 16);
    // Clicks and scrolling still reach the previous preview
    gtk::gtk_widget_set_can_target(notice, 0);
    let spinner = gtk::gtk_spinner_new();
    gtk::gtk_box_append(notice.cast(), spinner);
    let label = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_label_set_ellipsize(label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_MIDDLE);
    gtk::gtk_box_append(notice.cast(), label);
    gtk::gtk_widget_set_visible(notice, 0);
    let pb = Box::into_raw(Box::new(PreviewBusy {
        content,
        notice,
        spinner,
        label,
        name: null_mut(),
        cancellable: null_mut(),
        cancelled_id: 0,
        timer_id: 0,
        hide_id: 0,
        then: null_mut(),
        learn: null_mut(),
    }));

    let overlay = gtk::gtk_overlay_new();
    gtk::gtk_widget_set_hexpand(overlay, 1);
    gtk::gtk_widget_set_vexpand(overlay, 1);
    gtk::gtk_overlay_set_child(overlay.cast(), content);
    gtk::gtk_overlay_add_overlay(overlay.cast(), notice);
    gobject::g_object_set_data_full(overlay.cast(), BUSY_KEY.as_ptr(), pb.cast(), Some(preview_busy_free));
    overlay
}

/// The notice of wrap (from preview_busy_wrap()) is app's preview notice
#[no_mangle]
pub unsafe extern "C" fn preview_busy_attach(app: *mut AppData, wrap: *mut Widget) {
    (*app).preview_busy = gobject::g_object_get_data(wrap.cast(), BUSY_KEY.as_ptr());
}

/// The preview of name is being rendered under cancellable: show the notice
/// if it is still rendering after the delay (cancelling it ends the notice)
#[no_mangle]
pub unsafe extern "C" fn preview_busy_start(app: *mut AppData, name: *const c_char, cancellable: *mut gio::GCancellable) {
    let pb = (*app).preview_busy as *mut PreviewBusy;
    if pb.is_null() || cancellable.is_null() || gio::g_cancellable_is_cancelled(cancellable) != 0 {
        return;
    }
    let shown = gtk::gtk_widget_get_visible((*pb).notice) != 0;
    let label = glib::g_strdup(name);
    busy_hide(pb);
    (*pb).name = label;
    (*pb).cancellable = gobject::g_object_ref(cancellable.cast()).cast();
    (*pb).cancelled_id = connect(cancellable.cast(), c"cancelled", on_cancelled as *const (), pb.cast());
    if shown {
        on_delay(pb.cast()); // still rendering: the notice moves to the new file at once
    } else {
        (*pb).timer_id = glib::g_timeout_add(PREVIEW_BUSY_DELAY_MS, Some(on_delay), pb.cast());
    }
}

/// The preview is shown (or another entry is selected): hide the notice
#[no_mangle]
pub unsafe extern "C" fn preview_busy_stop(app: *mut AppData) {
    if !(*app).preview_busy.is_null() {
        busy_hide((*app).preview_busy as *mut PreviewBusy);
    }
}

/// TRUE if displaying bytes of this kind is expected to freeze the window a
/// while (from the cost of the displays measured so far)
#[no_mangle]
pub extern "C" fn preview_busy_expect_slow(kind: c_int, bytes: usize) -> Gboolean {
    if !(PREVIEW_DISPLAY_TEXT..=PREVIEW_DISPLAY_RENDERED).contains(&kind) {
        return 0; // the C read out of its table
    }
    (us_per_kb(kind) * (bytes as f64 / 1024.0) > SLOW_DISPLAY_US) as Gboolean
}

unsafe extern "C" fn on_learn_frame(data: *mut c_void) -> Gboolean {
    let bl = &*(data as *mut BusyLearn);
    let pb = bl.pb;
    (*pb).learn = null_mut(); // freed after this run
    let us = glib::g_get_monotonic_time() - bl.start_us;
    // Not drawn (preview hidden): the wait says nothing of the cost
    if gtk::gtk_widget_get_mapped((*pb).content) == 0 {
        return glib::G_SOURCE_REMOVE;
    }
    // Half the last measure: one unusual display does not decide alone
    let measured = us as f64 / (bl.bytes as f64 / 1024.0);
    US_PER_KB.with(|t| {
        let cell = &t[bl.kind as usize];
        cell.set((cell.get() + measured) / 2.0);
    });
    glib::G_SOURCE_REMOVE
}

unsafe extern "C" fn busy_learn_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut BusyLearn));
}

/// A display of bytes of this kind started at start_us (monotonic) has just
/// filled the preview: its cost, up to its frame on screen, is learnt once
/// that frame is painted
#[no_mangle]
pub unsafe extern "C" fn preview_busy_learn(app: *mut AppData, kind: c_int, bytes: usize, start_us: i64) {
    let pb = (*app).preview_busy as *mut PreviewBusy;
    if pb.is_null() || bytes < LEARN_MIN_BYTES || !(PREVIEW_DISPLAY_TEXT..=PREVIEW_DISPLAY_RENDERED).contains(&kind) {
        return;
    }
    // A newer display: the frame now also draws it
    let previous = (*pb).learn;
    (*pb).learn = null_mut();
    after_frame_cancel(previous);
    let bl = Box::into_raw(Box::new(BusyLearn { pb, kind, bytes, start_us }));
    (*pb).learn = after_frame_new((*pb).content, LEARN_FRAME_WAIT_MS, Some(on_learn_frame), bl.cast(), Some(busy_learn_free));
    if (*pb).learn.is_null() {
        busy_learn_free(bl.cast());
    }
}

unsafe extern "C" fn busy_then_free(data: *mut c_void) {
    let bt = Box::from_raw(data as *mut BusyThen);
    if let Some(destroy) = bt.destroy {
        if !bt.data.is_null() {
            destroy(bt.data);
        }
    }
}

unsafe extern "C" fn run_then(data: *mut c_void) -> Gboolean {
    let bt = data as *mut BusyThen;
    (*(*bt).pb).then = null_mut(); // freed after this run
    ((*bt).func)((*bt).data)
}

/// A display expected to be slow: the notice for name is shown at once and
/// then(data) runs once it is on screen. Not run if cancellable is cancelled
/// first or another display or stop comes; destroy(data) is called in
/// every case.
#[no_mangle]
pub unsafe extern "C" fn preview_busy_show_then(app: *mut AppData, name: *const c_char, cancellable: *mut gio::GCancellable,
                                                then: Option<SourceFunc>, data: *mut c_void,
                                                destroy: Option<DestroyNotify>) {
    let pb = (*app).preview_busy as *mut PreviewBusy;
    let on_screen = !pb.is_null() && gtk::gtk_widget_get_mapped((*pb).content) != 0;
    let Some(then) = then else {
        // The C called NULL: a crash; nothing to run here
        if let Some(destroy) = destroy {
            if !data.is_null() {
                destroy(data);
            }
        }
        return;
    };
    if !on_screen || cancellable.is_null() || gio::g_cancellable_is_cancelled(cancellable) != 0 {
        // No notice to draw (preview not on screen): display now
        if cancellable.is_null() || gio::g_cancellable_is_cancelled(cancellable) == 0 {
            then(data);
        }
        if let Some(destroy) = destroy {
            if !data.is_null() {
                destroy(data);
            }
        }
        return;
    }
    if (*pb).cancellable != cancellable {
        preview_busy_start(app, name, cancellable);
    } else {
        then_cancel(pb);
    }
    if (*pb).timer_id != 0 {
        glib::g_source_remove((*pb).timer_id);
        (*pb).timer_id = 0;
    }
    if (*pb).name.is_null() {
        (*pb).name = glib::g_strdup(name);
    }
    on_delay(pb.cast());
    let bt = Box::into_raw(Box::new(BusyThen { pb, func: then, data, destroy }));
    (*pb).then = after_frame_new((*pb).content, NOTICE_FRAME_WAIT_MS, Some(run_then), bt.cast(), Some(busy_then_free));
    if (*pb).then.is_null() {
        run_then(bt.cast());
        busy_then_free(bt.cast());
    }
}
