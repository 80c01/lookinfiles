//! "Rendering…" notice of the preview (preview/preview_busy.rs): when the
//! preview of a newly selected file is not ready after a short delay, the
//! previous preview is dimmed and a spinner with the file name is shown
//! above it, until the new preview is shown or its rendering is cancelled.

use crate::core::app_types::{App, app_static, AppData};
use crate::gettext::tr;
use crate::gtk_glue::{rust_data, set_rust_data, to_c};
use crate::widgets::after_frame::{after_frame, FrameWait};
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_borrow, from_glib_none, Borrowed};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::rc::{Rc, Weak};
use std::time::Duration;

type Widget = gtk4::ffi::GtkWidget;
type Gboolean = glib::ffi::gboolean;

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

const BUSY_KEY: &str = "preview-busy";

/// PreviewDisplay of the header
pub const PREVIEW_DISPLAY_TEXT: c_int = 0;
pub const PREVIEW_DISPLAY_DOC: c_int = 1;
pub const PREVIEW_DISPLAY_RENDERED: c_int = 2;

/// What changes while previews come and go
#[derive(Default)]
struct BusyState {
    /// File being rendered
    name: Option<Vec<u8>>,
    /// Its rendering, and the handler of its "cancelled"
    cancellable: Option<(gio::Cancellable, glib::SignalHandlerId)>,
    timer: Option<glib::SourceId>,
    /// Hiding after a cancellation
    hide: Option<glib::SourceId>,
    /// Display waiting for the notice to be drawn
    then: Option<FrameWait>,
    /// Display measured until its frame
    learn: Option<FrameWait>,
}

impl BusyState {
    /// The display waiting for the notice, not run
    fn then_cancel(&mut self) {
        if let Some(fw) = self.then.take() {
            fw.cancel();
        }
    }

    fn forget(&mut self) {
        if let Some((c, id)) = self.cancellable.take() {
            c.disconnect(id);
        }
    }

    fn remove_timer(&mut self) {
        if let Some(id) = self.timer.take() {
            id.remove();
        }
    }
}

impl Drop for BusyState {
    fn drop(&mut self) {
        self.then_cancel();
        if let Some(fw) = self.learn.take() {
            fw.cancel();
        }
        self.remove_timer();
        if let Some(id) = self.hide.take() {
            id.remove();
        }
        self.forget();
    }
}

/// The notice of a preview page (kept on its overlay)
pub struct PreviewBusy {
    content: gtk4::Widget,
    notice: gtk4::Box,
    spinner: gtk4::Spinner,
    label: gtk4::Label,
    state: RefCell<BusyState>,
    /// Itself, for the closures
    me: Weak<PreviewBusy>,
}

thread_local! {
    /// Microseconds per KB of each kind of display, learnt from the
    /// displays shown; the start values are those of a slow machine
    static US_PER_KB: [Cell<f64>; 3] = const { [Cell::new(100.0), Cell::new(500.0), Cell::new(2000.0)] };
}

fn us_per_kb(kind: c_int) -> f64 {
    US_PER_KB.with(|t| t[kind as usize].get())
}

/// The notice attached to the application (kept by its overlay)
#[derive(Default)]
struct Attached(Weak<PreviewBusy>);

/// The notice of app, if any
fn busy_of(app: App) -> Option<Rc<PreviewBusy>> {
    app.ext.with(|a: &Attached| a.0.upgrade())
}

/// TRUE if a notice is attached to app (preview_busy_attach())
pub fn preview_busy_attached(app: *mut AppData) -> Gboolean {
    let app = app_static(app);
    busy_of(app).is_some() as Gboolean
}

/// A C string (NULL: None)
///
/// # Safety
/// `p` NULL or a C string.
unsafe fn bytes(p: *const c_char) -> Option<Vec<u8>> {
    (!p.is_null()).then(|| CStr::from_ptr(p).to_bytes().to_vec())
}

impl PreviewBusy {
    fn hide(&self) {
        {
            let mut st = self.state.borrow_mut();
            st.then_cancel();
            st.remove_timer();
            if let Some(id) = st.hide.take() {
                id.remove();
            }
            st.forget();
            st.name = None;
        }
        if self.notice.get_visible() {
            self.spinner.stop();
            self.notice.set_visible(false);
            self.content.set_opacity(1.0);
        }
    }

    /// The notice shown, with the file's name
    fn show_notice(&self) {
        let name = self.state.borrow().name.clone().unwrap_or_default();
        // TRANSLATORS: %s is the name of the file whose preview is being built
        let text = crate::glib::printf_s(&tr("Rendering %s…"), &name);
        self.label.set_text(&String::from_utf8_lossy(&text));
        self.content.set_opacity(PREVIEW_BUSY_DIM);
        self.spinner.start();
        self.notice.set_visible(true);
    }

    /// Cancelled on the UI thread: another entry or a newer rendering
    /// replaced it. Hidden once idle, so that a rendering started right
    /// after (the next file) keeps the notice up instead of waiting the
    /// delay again.
    fn on_cancelled(&self) {
        let mut st = self.state.borrow_mut();
        st.then_cancel();
        st.forget();
        st.remove_timer();
        if st.hide.is_none() {
            let me = self.me.clone();
            // Above idle priority: the text view validating a large preview
            // keeps the main loop busy just below the redraw priority
            st.hide = Some(glib::idle_add_local_full(glib::Priority::DEFAULT, move || {
                if let Some(pb) = me.upgrade() {
                    pb.state.borrow_mut().hide = None; // the source ends with this run
                    pb.hide();
                }
                glib::ControlFlow::Break
            }));
        }
    }

    fn start(&self, name: Option<Vec<u8>>, cancellable: &gio::Cancellable) {
        let shown = self.notice.get_visible();
        self.hide();
        let me = self.me.clone();
        let id = cancellable.connect_local("cancelled", false, move |_| {
            if let Some(pb) = me.upgrade() {
                pb.on_cancelled();
            }
            None
        });
        let mut st = self.state.borrow_mut();
        st.name = name;
        st.cancellable = Some((cancellable.clone(), id));
        if shown {
            drop(st);
            self.show_notice(); // still rendering: the notice moves to the new file at once
        } else {
            let me = self.me.clone();
            st.timer = Some(glib::timeout_add_local(Duration::from_millis(PREVIEW_BUSY_DELAY_MS as u64), move || {
                if let Some(pb) = me.upgrade() {
                    pb.state.borrow_mut().timer = None; // the source ends with this run
                    pb.show_notice();
                }
                glib::ControlFlow::Break
            }));
        }
    }
}

/// Put the notice above content (the Preview page); returns the widget to
/// put in its place (floating)
///
/// # Safety
/// `content` a GtkWidget.
pub unsafe fn preview_busy_wrap(content: *mut Widget) -> *mut Widget {
    let content: Borrowed<gtk4::Widget> = from_glib_borrow(content);
    let notice = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    notice.add_css_class("preview-busy");
    notice.set_halign(gtk4::Align::Center);
    notice.set_valign(gtk4::Align::Start);
    notice.set_margin_top(24);
    notice.set_margin_start(16);
    notice.set_margin_end(16);
    // Clicks and scrolling still reach the previous preview
    notice.set_can_target(false);
    let spinner = gtk4::Spinner::new();
    notice.append(&spinner);
    let label = gtk4::Label::new(None);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    notice.append(&label);
    notice.set_visible(false);

    let overlay = gtk4::Overlay::new();
    overlay.set_hexpand(true);
    overlay.set_vexpand(true);
    overlay.set_child(Some(&*content));
    overlay.add_overlay(&notice);
    let pb = Rc::new_cyclic(|me| PreviewBusy {
        content: content.clone(),
        notice,
        spinner,
        label,
        state: RefCell::new(BusyState::default()),
        me: me.clone(),
    });
    set_rust_data(&overlay, BUSY_KEY, pb);
    to_c(overlay)
}

/// The notice of wrap (from preview_busy_wrap()) is app's preview notice
///
/// # Safety
/// `app` the application's data; `wrap` a widget of preview_busy_wrap(),
/// alive as long as app uses it.
pub unsafe fn preview_busy_attach(app: *mut AppData, wrap: *mut Widget) {
    let wrap: Borrowed<gtk4::Widget> = from_glib_borrow(wrap);
    let weak = rust_data::<_, PreviewBusy>(&*wrap, BUSY_KEY).map_or_else(Weak::new, |pb| Rc::downgrade(&pb));
    app_static(app).ext.with_mut(|a: &mut Attached| a.0 = weak);
}

/// The preview of name is being rendered under cancellable: show the notice
/// if it is still rendering after the delay (cancelling it ends the notice)
///
/// # Safety
/// `app` the application's data; `name` NULL or a C string; `cancellable`
/// NULL or a GCancellable.
pub unsafe fn preview_busy_start(app: *mut AppData, name: *const c_char, cancellable: *mut gio::ffi::GCancellable) {
    let app = app_static(app);
    let Some(pb) = busy_of(app) else { return };
    if cancellable.is_null() {
        return;
    }
    let cancellable: Borrowed<gio::Cancellable> = from_glib_borrow(cancellable);
    if cancellable.is_cancelled() {
        return;
    }
    pb.start(bytes(name), &cancellable);
}

/// The preview is shown (or another entry is selected): hide the notice
///
/// # Safety
/// `app` the application's data.
pub unsafe fn preview_busy_stop(app: *mut AppData) {
    let app = app_static(app);
    if let Some(pb) = busy_of(app) {
        pb.hide();
    }
}

/// TRUE if displaying bytes of this kind is expected to freeze the window a
/// while (from the cost of the displays measured so far)
pub fn preview_busy_expect_slow(kind: c_int, bytes: usize) -> Gboolean {
    if !(PREVIEW_DISPLAY_TEXT..=PREVIEW_DISPLAY_RENDERED).contains(&kind) {
        return 0; // the C read out of its table
    }
    (us_per_kb(kind) * (bytes as f64 / 1024.0) > SLOW_DISPLAY_US) as Gboolean
}

/// A display of bytes of this kind started at start_us (monotonic) has just
/// filled the preview: its cost, up to its frame on screen, is learnt once
/// that frame is painted
///
/// # Safety
/// `app` the application's data.
pub unsafe fn preview_busy_learn(app: *mut AppData, kind: c_int, bytes: usize, start_us: i64) {
    let app = app_static(app);
    let Some(pb) = busy_of(app) else { return };
    if bytes < LEARN_MIN_BYTES || !(PREVIEW_DISPLAY_TEXT..=PREVIEW_DISPLAY_RENDERED).contains(&kind) {
        return;
    }
    // A newer display: the frame now also draws it
    let previous = pb.state.borrow_mut().learn.take();
    if let Some(fw) = previous {
        fw.cancel();
    }
    let me = pb.me.clone();
    let learn = after_frame(&pb.content, LEARN_FRAME_WAIT_MS, move || {
        let Some(pb) = me.upgrade() else { return };
        pb.state.borrow_mut().learn = None; // ends with this run
        let us = glib::monotonic_time() - start_us;
        // Not drawn (preview hidden): the wait says nothing of the cost
        if !pb.content.is_mapped() {
            return;
        }
        // Half the last measure: one unusual display does not decide alone
        let measured = us as f64 / (bytes as f64 / 1024.0);
        US_PER_KB.with(|t| {
            let cell = &t[kind as usize];
            cell.set((cell.get() + measured) / 2.0);
        });
    });
    pb.state.borrow_mut().learn = learn;
}

/// A display expected to be slow: the notice for name is shown at once and
/// then runs once it is on screen. Not run if cancellable is cancelled
/// first or another display or stop comes; then is dropped in every case.
///
/// # Safety
/// `app` the application's data; `name` a C string; `cancellable` NULL or
/// a cancellable.
pub unsafe fn preview_busy_show_then(app: *mut AppData, name: *const c_char, cancellable: *mut gio::ffi::GCancellable,
                                     then: Box<dyn FnOnce()>) {
    let app = app_static(app);
    let cancel: Option<gio::Cancellable> = (!cancellable.is_null()).then(|| from_glib_none(cancellable));
    let pb = busy_of(app).filter(|pb| pb.content.is_mapped());
    let (Some(pb), Some(cancel)) = (pb, cancel.as_ref().filter(|c| !c.is_cancelled())) else {
        // No notice to draw (preview not on screen): display now
        if !cancel.is_some_and(|c| c.is_cancelled()) {
            then();
        }
        return;
    };
    let same = pb.state.borrow().cancellable.as_ref().is_some_and(|(c, _)| c == cancel);
    if !same {
        pb.start(bytes(name), cancel);
    } else {
        pb.state.borrow_mut().then_cancel();
    }
    {
        let mut st = pb.state.borrow_mut();
        st.remove_timer();
        if st.name.is_none() {
            st.name = bytes(name);
        }
    }
    pb.show_notice();
    let me = pb.me.clone();
    let run = Rc::new(RefCell::new(Some(then)));
    let run2 = run.clone();
    let fw = after_frame(&pb.content, NOTICE_FRAME_WAIT_MS, move || {
        if let Some(pb) = me.upgrade() {
            pb.state.borrow_mut().then = None; // ends with this run
        }
        let then = run2.borrow_mut().take();
        if let Some(then) = then {
            then();
        }
    });
    match fw {
        Some(fw) => pb.state.borrow_mut().then = Some(fw),
        None => {
            let then = run.borrow_mut().take();
            if let Some(then) = then {
                then();
            }
        }
    }
}
