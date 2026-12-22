//! The PDF preview follows the cursor of a LaTeX source (latex/latex_sync.rs)
//!
//! The state is an Rc held by the AppData (latex_sync, step 6: still a raw
//! pointer); the signal handlers, timeouts and synctex runs hold it weakly.

use crate::core::app_types::{app_static, App, AppData, EditorTab};
use crate::editor::editor::editor_open_at;
use crate::glib::path_from_bytes;
use crate::latex::latex_synctex;
use crate::preview::pdf::{pdf_preview_page_at, pdf_preview_point_align, pdf_preview_show_point};
use crate::preview::preview_state::{preview_state_path, preview_state_raw};
use gtk4::gdk::ffi as gdk;
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::glib::{self, ControlFlow, SignalHandlerId, SourceId, WeakRef};
use gtk4::prelude::*;
use gtk4::{gio, TextBuffer, TextView};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, OsStr, OsString};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};
use std::time::Duration;

/// Pause after a cursor move before asking SyncTeX
const SYNC_DELAY_MS: u64 = 120;
/// The place is shown again this long after the pages change (the view
/// estimates the height of the pages not laid out yet)
const SETTLE_MS: u64 = 100;
const SETTLE_TIMES: c_int = 3;
/// After a compilation, the new pages are followed this long
const BUILD_FOLLOW_US: i64 = 4 * 1_000_000;

struct LatexSync {
    app: *mut AppData,
    me: RefCell<Weak<LatexSync>>,
    /// window whose focus is watched, and its handler
    window: WeakRef<gtk4::Window>,
    focus_handler: RefCell<Option<SignalHandlerId>>,
    /// buffer of the .tex tab followed, and its cursor handler
    tracked: RefCell<Option<(WeakRef<TextBuffer>, SignalHandlerId)>>,
    /// SyncTeX asked after a pause
    delay_id: RefCell<Option<SourceId>>,
    /// "synctex view" running
    running: RefCell<Option<gio::Cancellable>>,
    /// "synctex edit" running (Ctrl+Click)
    editing: RefCell<Option<gio::Cancellable>>,
    /// the cursor moved meanwhile
    again: Cell<bool>,
    /// PDF, source and line last asked for
    last_key: RefCell<Option<Vec<u8>>>,
    // The place found, shown again while the preview settles
    place_pdf: RefCell<Option<Vec<u8>>>,
    place_page: Cell<c_int>,
    place_y: Cell<f64>,
    /// its height in the preview kept after a compilation, or -1
    keep_align: Cell<f64>,
    settle_id: RefCell<Option<SourceId>>,
    settle_left: Cell<c_int>,
    /// pages followed after a compilation until then
    follow_until: Cell<i64>,
    /// "changed" of the preview buffer while followed
    buffer_handler: RefCell<Option<(TextBuffer, SignalHandlerId)>>,
}

fn is_tex(path: Option<&[u8]>) -> bool {
    path.is_some_and(|p| p.ends_with(b".tex"))
}

/// The path of an editor tab
///
/// # Safety
/// `tab` is a live editor tab.
unsafe fn tab_path(tab: *mut EditorTab) -> Option<Vec<u8>> {
    (*tab).path.get()
}

/// The path of the file previewed
fn preview_path(app: *mut AppData) -> Option<Vec<u8>> {
    // SAFETY: the AppData of the state (alive while it is)
    unsafe { crate::glib::cstr(preview_state_path(app)).map(<[u8]>::to_vec) }
}

/// The editor tabs of the application
fn editor_tabs(app: *mut AppData) -> Vec<*mut EditorTab> {
    let mut tabs = Vec::new();
    // SAFETY: the AppData of the state; its editors a GList of live tabs
    unsafe {
        let mut l = (*app).editors;
        while !l.is_null() {
            let t = (*l).data as *mut EditorTab;
            if !t.is_null() {
                tabs.push(t);
            }
            l = (*l).next;
        }
    }
    tabs
}

/// The editor tab of buffer that has its cursor (a split view shares it)
fn buffer_tab(app: *mut AppData, buffer: Option<&TextBuffer>) -> *mut EditorTab {
    let Some(buffer) = buffer else { return null_mut() };
    let ptr: *mut gtk4::ffi::GtkTextBuffer = buffer.to_glib_none().0;
    let mut found: *mut EditorTab = null_mut();
    for t in editor_tabs(app) {
        // SAFETY: a live tab of the list
        unsafe {
            if (*t).buffer.ptr() == ptr && !(*t).view.ptr().is_null() && is_tex(tab_path(t).as_deref()) {
                if !(*t).view_passive.get() {
                    return t;
                }
                if found.is_null() {
                    found = t;
                }
            }
        }
    }
    found
}

/// The PDF shown in the preview when it has SyncTeX data
fn synced_pdf(app: *mut AppData) -> Option<Vec<u8>> {
    let pdf = preview_path(app)?;
    // SAFETY: the AppData of the state
    if !pdf.ends_with(b".pdf") || unsafe { preview_state_raw(app) } != 0 {
        return None;
    }
    latex_synctex::synctex_file(&pdf)?;
    Some(pdf)
}

/// The buffer of an editor tab
///
/// # Safety
/// `tab` is a live editor tab with a buffer.
unsafe fn tab_buffer(tab: *mut EditorTab) -> TextBuffer {
    from_glib_none((*tab).buffer.ptr())
}

/// Height of the cursor in its editor view (0: top, 1: bottom)
fn cursor_align(tab: *mut EditorTab) -> f64 {
    // SAFETY: NULL or a live tab
    if tab.is_null() || unsafe { (*tab).view.ptr().is_null() } {
        return 0.3;
    }
    // SAFETY: a live tab with a text view and a buffer
    let (view, buffer): (TextView, TextBuffer) =
        unsafe { (from_glib_none((*tab).view.ptr().cast::<gtk4::ffi::GtkTextView>()), tab_buffer(tab)) };
    let cursor = buffer.iter_at_mark(&buffer.get_insert());
    let visible = view.visible_rect();
    let line = view.iter_location(&cursor);
    if visible.height() > 0 {
        crate::cmacros::clamp((line.y() - visible.y()) as f64 / visible.height() as f64, 0.0, 1.0)
    } else {
        0.3
    }
}

/// The line of the cursor of an editor tab (1-based)
fn cursor_line(tab: *mut EditorTab) -> c_int {
    // SAFETY: a live tab with a buffer
    let buffer = unsafe { tab_buffer(tab) };
    buffer.iter_at_mark(&buffer.get_insert()).line() + 1
}

/// A launcher whose runs start in the PDF's folder
fn launcher_in(pdf: &[u8]) -> gio::SubprocessLauncher {
    let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE);
    launcher.set_cwd(path_from_bytes(&crate::glib::dirname(pdf)));
    launcher
}

/// "synctex" run with args in the PDF's folder, None if it cannot start
fn spawn_synctex(pdf: &[u8], args: &[&[u8]]) -> Option<gio::Subprocess> {
    let argv: Vec<OsString> = std::iter::once(&b"synctex"[..]).chain(args.iter().copied())
        .map(|a| path_from_bytes(a).into_os_string())
        .collect();
    let argv: Vec<&OsStr> = argv.iter().map(OsString::as_os_str).collect();
    launcher_in(pdf).spawn(&argv).ok()
}

type Communicated = Result<(Option<glib::GString>, Option<glib::GString>), glib::Error>;

fn cancelled(result: &Communicated) -> bool {
    matches!(result, Err(e) if e.matches(gio::IOErrorEnum::Cancelled))
}

impl LatexSync {
    fn weak(&self) -> Weak<LatexSync> {
        self.me.borrow().clone()
    }

    fn tracked_buffer(&self) -> Option<TextBuffer> {
        self.tracked.borrow().as_ref().and_then(|(b, _)| b.upgrade())
    }

    /// Scroll the preview to the place found; false when its page is not shown
    fn show_place(&self) -> bool {
        let Some(place) = self.place_pdf.borrow().clone() else { return false };
        if preview_path(self.app).as_deref() != Some(&place[..]) {
            return false;
        }
        let keep = self.keep_align.get();
        let align = if keep >= 0.0 { keep } else { cursor_align(buffer_tab(self.app, self.tracked_buffer().as_ref())) };
        // SAFETY: the AppData of the state
        unsafe { pdf_preview_show_point(self.app, self.place_page.get(), self.place_y.get(), align) }
    }

    /// Show the place now, then again a few times while the pages are laid out
    fn show_settled(&self) {
        self.show_place();
        self.settle_left.set(SETTLE_TIMES);
        if self.settle_id.borrow().is_some() {
            return;
        }
        let weak = self.weak();
        let id = glib::timeout_add_local(Duration::from_millis(SETTLE_MS), move || {
            let Some(st) = weak.upgrade() else { return ControlFlow::Break };
            st.show_place();
            st.settle_left.set(st.settle_left.get() - 1);
            if st.settle_left.get() > 0 {
                return ControlFlow::Continue;
            }
            st.settle_id.take();
            ControlFlow::Break
        });
        *self.settle_id.borrow_mut() = Some(id);
    }

    fn stop_following(&self) {
        if let Some((buffer, id)) = self.buffer_handler.take() {
            buffer.disconnect(id);
        }
        self.follow_until.set(0);
    }

    /// The preview buffer changed after a compilation (the new PDF, its next pages)
    fn on_preview_changed(&self) {
        if glib::monotonic_time() > self.follow_until.get() {
            self.stop_following();
            return;
        }
        self.show_settled();
    }

    /// "synctex view" ended: show the place it found
    fn on_view_done(&self, pdf: Vec<u8>, out: Option<glib::GString>) {
        self.running.take();
        if let Some((page, y)) = out.as_deref().and_then(|o| latex_synctex::parse_view(o.as_bytes())) {
            *self.place_pdf.borrow_mut() = Some(pdf);
            self.place_page.set(page);
            self.place_y.set(y);
            self.show_settled();
        }
        if self.again.get() {
            self.again.set(false);
            self.query(false);
        }
    }

    /// Ask SyncTeX where the cursor's line is in the PDF shown (force: even
    /// when it is the line asked for last)
    fn query(&self, force: bool) {
        let tab = buffer_tab(self.app, self.tracked_buffer().as_ref());
        if tab.is_null() {
            return;
        }
        let Some(pdf) = synced_pdf(self.app) else { return };
        let line = cursor_line(tab);
        // SAFETY: a live tab
        let path = unsafe { tab_path(tab) }.unwrap_or_default().to_vec();
        let key = [&pdf[..], b"\n", &path, b"\n", line.to_string().as_bytes()].concat();
        if !force && self.last_key.borrow().as_deref() == Some(&key[..]) {
            self.show_place(); // same line: the view may have moved
            return;
        }
        if self.running.borrow().is_some() {
            self.again.set(true);
            return;
        }
        *self.last_key.borrow_mut() = Some(key);

        let input = [format!("{line}:0:").as_bytes(), &path].concat();
        let Some(proc_) = spawn_synctex(&pdf, &[b"view", b"-i", &input, b"-o", &pdf]) else {
            return; // synctex is not installed
        };
        let cancel = gio::Cancellable::new();
        *self.running.borrow_mut() = Some(cancel.clone());
        let weak = self.weak();
        proc_.communicate_utf8_async(None, Some(&cancel), move |result| {
            if cancelled(&result) {
                return; // at exit: the state is gone
            }
            if let Some(st) = weak.upgrade() {
                st.on_view_done(pdf, result.ok().and_then(|(out, _)| out));
            }
        });
    }

    /// The cursor of the followed buffer moved
    fn on_cursor_moved(&self, buffer: &TextBuffer) {
        let tab = buffer_tab(self.app, Some(buffer));
        // The user moves in the editor (not a reload of the tab)
        // SAFETY: a live tab with a view
        if tab.is_null() || unsafe { gtk4::ffi::gtk_widget_has_focus((*tab).view.ptr()) } == 0 || synced_pdf(self.app).is_none() {
            return;
        }
        self.keep_align.set(-1.0);
        if let Some(id) = self.delay_id.take() {
            id.remove();
        }
        let weak = self.weak();
        let id = glib::timeout_add_local(Duration::from_millis(SYNC_DELAY_MS), move || {
            if let Some(st) = weak.upgrade() {
                st.delay_id.take();
                st.query(false);
            }
            ControlFlow::Break
        });
        *self.delay_id.borrow_mut() = Some(id);
    }

    fn untrack(&self) {
        if let Some((buffer, id)) = self.tracked.take() {
            if let Some(buffer) = buffer.upgrade() {
                buffer.disconnect(id);
            }
        }
    }

    fn track(&self, buffer: &TextBuffer) {
        if self.tracked_buffer().as_ref() == Some(buffer) {
            return;
        }
        self.untrack();
        let weak = self.weak();
        let id = buffer.connect_cursor_position_notify(move |b| {
            if let Some(st) = weak.upgrade() {
                st.on_cursor_moved(b);
            }
        });
        *self.tracked.borrow_mut() = Some((buffer.downgrade(), id));
    }

    /// The tab's buffer followed (a tab without a buffer: nothing)
    fn track_tab(&self, tab: *mut EditorTab) {
        // SAFETY: a live tab
        if unsafe { (*tab).buffer.ptr().is_null() } {
            return;
        }
        // SAFETY: a live tab with a buffer
        self.track(&unsafe { tab_buffer(tab) });
    }

    /// The focus went into a .tex editor tab: follow its cursor
    fn on_focus_changed(&self, window: &gtk4::Window) {
        let Some(focus) = gtk4::prelude::GtkWindowExt::focus(window) else { return };
        let focus_ptr: *mut gtk4::ffi::GtkWidget = focus.to_glib_none().0;
        for t in editor_tabs(self.app) {
            // SAFETY: a live tab of the list
            if unsafe { (*t).view.ptr() == focus_ptr && is_tex(tab_path(t).as_deref()) } {
                self.track_tab(t);
                return;
            }
        }
    }

    // -----------------------------------------------------------------------
    // Back from the PDF: Ctrl+Click opens the source at the place (synctex edit)
    // -----------------------------------------------------------------------

    /// "synctex edit" ended: open the source at the line, the PDF where it is
    fn on_edit_done(&self, click: EditClick, out: Option<glib::GString>) {
        self.editing.take();
        let dir = crate::glib::dirname(&click.pdf);
        let Some((input, line)) = out.as_deref().and_then(|o| latex_synctex::parse_edit(o.as_bytes(), Some(&dir))) else {
            return;
        };
        if !path_from_bytes(&input).is_file() {
            return;
        }
        // The PDF stays where it is: the place clicked is the cursor's
        *self.last_key.borrow_mut() = Some([&click.pdf[..], b"\n", &input, b"\n", (line + 1).to_string().as_bytes()].concat());
        *self.place_pdf.borrow_mut() = Some(click.pdf);
        self.place_page.set(click.page);
        self.place_y.set(click.y);
        self.keep_align.set(click.align);
        let cinput = crate::glib::cstring(&input);
        // SAFETY: the AppData of the state; a C string
        let tab = unsafe { editor_open_at(self.app, cinput.as_ptr(), line, 0) };
        if !tab.is_null() {
            self.track_tab(tab);
        }
    }

    fn on_preview_click(&self, gesture: &gtk4::GestureClick, n_press: c_int, x: f64, y: f64) {
        let app = self.app;
        let controller: *mut gtk4::ffi::GtkEventController = gesture.upcast_ref::<gtk4::EventController>().to_glib_none().0;
        // SAFETY: a live controller handling its event
        let mods = unsafe { crate::test_hooks::gtk_event_controller_get_current_event_state(controller) };
        if n_press != 1 || (mods & gdk::GDK_CONTROL_MASK) == 0 || (mods & (gdk::GDK_SHIFT_MASK | gdk::GDK_ALT_MASK)) != 0 {
            return;
        }
        let Some(pdf) = synced_pdf(app) else { return };
        let Some(view) = gesture.widget().and_downcast::<TextView>() else { return };
        let (bx, by) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as c_int, y as c_int);
        // SAFETY: the AppData of the state
        let Some((page, px, py)) = (unsafe { pdf_preview_page_at(app, bx, by) }) else {
            return;
        };
        gesture.set_state(gtk4::EventSequenceState::Claimed);

        let edit = latex_synctex::edit_arg(page, px, py, &pdf);
        let Some(proc_) = spawn_synctex(&pdf, &[b"edit", b"-o", &edit]) else {
            return; // synctex is not installed
        };
        // SAFETY: the AppData of the state
        let align = unsafe { pdf_preview_point_align(app, page, py) };
        let click = EditClick { pdf, page, y: py, align };
        if let Some(old) = self.editing.take() {
            old.cancel(); // the newer click wins
        }
        let cancel = gio::Cancellable::new();
        *self.editing.borrow_mut() = Some(cancel.clone());
        let weak = self.weak();
        proc_.communicate_utf8_async(None, Some(&cancel), move |result| {
            if cancelled(&result) {
                return; // at exit, or a newer click: the state may be gone
            }
            if let Some(st) = weak.upgrade() {
                st.on_edit_done(click, result.ok().and_then(|(out, _)| out));
            }
        });
    }
}

/// Where a Ctrl+Click on the preview was
struct EditClick {
    pdf: Vec<u8>,
    page: c_int,
    y: f64,
    /// height of the click in the preview
    align: f64,
}

/// The state of an application, in its Ext (latex_sync_init() to
/// latex_sync_free())
#[derive(Default)]
struct SyncSlot(RefCell<Option<Rc<LatexSync>>>);

/// The state of the application, None before latex_sync_init(); app NULL
/// or the AppData
fn state(app: *mut AppData) -> Option<Rc<LatexSync>> {
    if app.is_null() {
        return None;
    }
    app_static(app).ext.get::<SyncSlot>().and_then(|s| s.0.borrow().clone())
}

/// The state of app is there (latex_sync_init() to latex_sync_free())
pub fn latex_sync_exists(app: App) -> bool {
    app.ext.get::<SyncSlot>().is_some_and(|s| s.0.borrow().is_some())
}

/// Follow the editor tabs focused in the window
///
/// # Safety
/// `app` is the AppData.
pub unsafe fn latex_sync_init(app: *mut AppData) {
    if state(app).is_some() || (*app).window.ptr().is_null() {
        return;
    }
    let window: gtk4::Window = from_glib_none((*app).window.ptr());
    let st = Rc::new(LatexSync {
        app,
        me: RefCell::new(Weak::new()),
        window: window.downgrade(),
        focus_handler: RefCell::new(None),
        tracked: RefCell::new(None),
        delay_id: RefCell::new(None),
        running: RefCell::new(None),
        editing: RefCell::new(None),
        again: Cell::new(false),
        last_key: RefCell::new(None),
        place_pdf: RefCell::new(None),
        place_page: Cell::new(0),
        place_y: Cell::new(0.0),
        keep_align: Cell::new(-1.0),
        settle_id: RefCell::new(None),
        settle_left: Cell::new(0),
        follow_until: Cell::new(0),
        buffer_handler: RefCell::new(None),
    });
    *st.me.borrow_mut() = Rc::downgrade(&st);
    let weak = Rc::downgrade(&st);
    let id = window.connect_focus_widget_notify(move |w| {
        if let Some(st) = weak.upgrade() {
            st.on_focus_changed(w);
        }
    });
    *st.focus_handler.borrow_mut() = Some(id);
    drop(app_static(app).ext.get_or_init::<SyncSlot>().0.replace(Some(st)));
}

/// Follow the Ctrl+Clicks on the preview (app->text_view, once set)
///
/// # Safety
/// `app` is NULL or the AppData.
pub unsafe fn latex_sync_attach_preview(app: *mut AppData) {
    let Some(st) = state(app) else { return };
    if (*app).text_view.ptr().is_null() {
        return;
    }
    let view: gtk4::Widget = from_glib_none((*app).text_view.ptr());
    let click = gtk4::GestureClick::new();
    click.set_button(gdk::GDK_BUTTON_PRIMARY as u32);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = Rc::downgrade(&st);
    click.connect_pressed(move |g, n, x, y| {
        if let Some(st) = weak.upgrade() {
            st.on_preview_click(g, n, x, y);
        }
    });
    view.add_controller(click);
}

/// A compilation showed its PDF: bring the cursor's line into it once its
/// pages are in the preview
///
/// # Safety
/// `app` is the AppData.
pub unsafe fn latex_sync_after_build(app: *mut AppData) {
    let Some(st) = state(app) else { return };
    let last = (*app).last_focused_editor;
    if buffer_tab(app, st.tracked_buffer().as_ref()).is_null() && !last.is_null() && is_tex(tab_path(last).as_deref()) {
        st.track_tab(last);
    }
    // The place of the cursor stays where it is in the preview (the old PDF
    // is still shown): saving does not scroll it
    st.keep_align.set(-1.0);
    let place = st.place_pdf.borrow().clone();
    if place.is_some() && preview_path(app) == place {
        st.keep_align.set(pdf_preview_point_align(app, st.place_page.get(), st.place_y.get()));
    }
    // The new PDF and its pages come in over the next moments
    st.follow_until.set(glib::monotonic_time() + BUILD_FOLLOW_US);
    let following = st.buffer_handler.borrow().is_some();
    if !following && !(*app).buffer.ptr().is_null() {
        let buffer: TextBuffer = from_glib_none((*app).buffer.ptr());
        let weak = Rc::downgrade(&st);
        let id = buffer.connect_changed(move |_| {
            if let Some(st) = weak.upgrade() {
                st.on_preview_changed();
            }
        });
        *st.buffer_handler.borrow_mut() = Some((buffer, id));
    }
    st.query(true);
}

/// Stop following and free the state
///
/// # Safety
/// `app` is NULL or the AppData.
pub unsafe fn latex_sync_free(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let Some(st) = app_static(app).ext.take::<SyncSlot>().and_then(|s| s.0.take()) else { return };
    if let Some(c) = st.running.take() {
        c.cancel();
    }
    if let Some(c) = st.editing.take() {
        c.cancel();
    }
    if let Some(id) = st.delay_id.take() {
        id.remove();
    }
    if let Some(id) = st.settle_id.take() {
        id.remove();
    }
    st.stop_following();
    if let (Some(window), Some(id)) = (st.window.upgrade(), st.focus_handler.take()) {
        window.disconnect(id);
    }
    st.untrack();
}
