//! Video tabs of the editor area (see media/video_tab.rs): a video file
//! played in a tab of the editor panel, one tab per file, moving like an
//! editor tab and belonging to the workspace it was opened in.

use crate::core::app_types::{AppData, VirtualLayout, app_static, App};
use crate::core::file_types::is_video_file;
use crate::editor::editor_defs::{app_mut, app_ref, widget_of};
use crate::editor::editor_notebooks::{add_page, add_page_to, editor_page_set_file, move_page_to, remove_page};
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::gettext::tr;
use crate::glib::{cstr, cstring, path_from_bytes, printf, Arg};
use crate::gtk_glue::{widget_array, widget_array_add, widget_array_free, widget_array_insert_held, widget_array_remove};
use crate::media::media_player::{media_player_cycle_track, media_player_new, MEDIA_TRACK_AUDIO,
                                 MEDIA_TRACK_SUBTITLE};
use crate::media::track_menu::track_menu_new;
use crate::media::video::video_preview_pause;
use crate::theme::icons::{file_type_image, file_type_image_update};
use crate::theme::theme::theme_add_css_str;
use gtk4::ffi as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::glib::object::ObjectType;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};

const TRUE: glib::ffi::gboolean = 1;
const FALSE: glib::ffi::gboolean = 0;
const TAB_MAX_CHARS: c_int = 24;
const SEEK_STEP_US: i64 = 5 * 1_000_000;

struct VideoTab {
    app: App,
    root: glib::WeakRef<gtk4::Box>, // the notebook page
    tab_label: gtk4::Widget,        // kept while the page moves
    video: gtk4::Video,
    status: gtk4::Label,            // error line of the bar
    stream: gtk4::MediaStream,
    stream_handlers: RefCell<Vec<glib::SignalHandlerId>>,
    path: Vec<u8>,
    play_when_ready: Cell<bool>, // just opened: plays once prepared
    closed: Cell<bool>,
}

impl Drop for VideoTab {
    fn drop(&mut self) {
        for id in self.stream_handlers.take() {
            self.stream.disconnect(id);
        }
    }
}

thread_local! {
    /// The tabs, each until its page is finalized
    static TABS: RefCell<Vec<Rc<VideoTab>>> = const { RefCell::new(Vec::new()) };
}

/// The widget's pointer, for the editor functions
fn ptr(w: &impl IsA<gtk4::Widget>) -> *mut gtk::GtkWidget {
    w.upcast_ref::<gtk4::Widget>().as_ptr()
}

/// The video pages open (app->video_pages), in order
fn app_pages(app: App) -> Vec<gtk4::Widget> {
    app_ref(app).map_or_else(Vec::new, |a| widget_array(&a.video_pages))
}

/// A workspace's fields (None for NULL)
fn ws_mut<'a>(ws: *mut VirtualLayout) -> Option<&'a mut VirtualLayout> {
    // SAFETY: NULL or a workspace of the application, changed on the GTK
    // thread only (the workspaces stay raw until step 6)
    unsafe { ws.as_mut() }
}

/// The preview notebook of the application
fn app_notebook(app: App) -> Option<gtk4::Notebook> {
    widget_of(app_ref(app)?.notebook.ptr())
}

fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css_str(c".video-tab { background-color: @bg_view; }.video-tab .video-tab-bar { padding: 2px 12px; color: @fg_muted; background-color: @bg_bar; border-top: 1px solid @border; font-size: @size_bar; }.video-tab .video-tab-bar menubutton > button { padding: 0 6px; min-height: 0; }");
}

/// The tab whose page is root
fn tab_of(root: &gtk4::Widget) -> Option<Rc<VideoTab>> {
    TABS.with_borrow(|tabs| tabs.iter().find(|vt| vt.root.upgrade().is_some_and(|r| r.upcast_ref::<gtk4::Widget>() == root)).cloned())
}

/// The tab whose page is root, a pointer (the context menu's)
fn tab_of_ptr(root: *mut gtk::GtkWidget) -> Option<Rc<VideoTab>> {
    if root.is_null() {
        return None;
    }
    TABS.with_borrow(|tabs| tabs.iter().find(|vt| vt.root.upgrade().is_some_and(|r| ptr(&r) == root)).cloned())
}

/// The notebook holding page
fn notebook_of(page: &gtk4::Widget) -> Option<gtk4::Notebook> {
    page.parent()
        .and_then(|p| p.ancestor(gtk4::Notebook::static_type()))
        .and_downcast::<gtk4::Notebook>()
        .filter(|nb| nb.page_num(page).is_some())
}

impl VideoTab {
    fn root(&self) -> Option<gtk4::Widget> {
        self.root.upgrade().map(|r| r.upcast())
    }

    /// In the window: a tab of the workspace shown
    fn shown(&self) -> bool {
        let Some(window) = app_ref(self.app).map(|a| a.window.ptr()).filter(|w| !w.is_null()) else { return false };
        self.root().and_then(|r| r.root()).is_some_and(|r| r.as_ptr().cast() == window)
    }

    /// Stop the pipeline: GStreamer frees its threads and files only then
    fn stop_stream(&self) {
        if self.stream.is_playing() {
            self.stream.pause();
        }
        if let Some(file) = self.stream.downcast_ref::<gtk4::MediaFile>() {
            file.clear();
        }
    }

    /// Take the tab out of its notebook, or of the hidden workspace keeping it
    fn close(&self) {
        let app = self.app;
        self.closed.set(true);
        self.stop_stream();
        let Some(root) = self.root() else { return }; // a reference while it goes
        let Some(a) = app_ref(app) else { return };
        widget_array_remove(&a.video_pages, &root);
        let nb = notebook_of(&root);
        let n_ws = a.num_workspaces.get().max(0) as usize;
        if nb.is_some() && self.shown() {
            // SAFETY: the tab's application (raw until step 6)
            unsafe { remove_page(app.as_raw(), &root) };
        } else if let Some(nb) = nb {
            // In the editor panel of a hidden workspace: a notebook left empty
            // goes when the workspace shows again
            nb.remove_page(nb.page_num(&root));
        } else {
            for i in 0..n_ws {
                if let Some(a) = app_ref(app) {
                    widget_array_remove(&a.workspaces[i].video_pages, &root);
                }
            }
        }
    }

    fn toggle_play(&self) {
        let s = &self.stream;
        if s.is_playing() {
            s.pause();
        } else {
            if s.is_ended() {
                s.seek(0);
            }
            s.play();
        }
    }

    fn seek_by(&self, step_us: i64) {
        let s = &self.stream;
        if !s.is_seekable() {
            return;
        }
        let mut to = s.timestamp() + step_us;
        let duration = s.duration();
        if duration > 0 && to > duration {
            to = duration;
        }
        s.seek(to.max(0));
    }

    /// Plain keys only: the window keeps its shortcuts (Ctrl+W, Ctrl+Q...)
    fn on_key(&self, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        let mods = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK |
                   gdk::ModifierType::SHIFT_MASK;
        if self.closed.get() || state.intersects(mods) {
            return glib::Propagation::Proceed;
        }
        match keyval {
            gdk::Key::space | gdk::Key::k => self.toggle_play(),
            gdk::Key::Left => self.seek_by(-SEEK_STEP_US),
            gdk::Key::Right => self.seek_by(SEEK_STEP_US),
            gdk::Key::Home => {
                if self.stream.is_seekable() {
                    self.stream.seek(0);
                }
            }
            gdk::Key::a => {
                media_player_cycle_track(&self.stream, MEDIA_TRACK_AUDIO);
            }
            gdk::Key::s => {
                media_player_cycle_track(&self.stream, MEDIA_TRACK_SUBTITLE);
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }

    fn on_error(&self) {
        let Some(err) = self.stream.error() else { return };
        if self.closed.get() {
            return;
        }
        let unknown = tr("unknown");
        let m = err.message();
        let why = if m.is_empty() { unknown.as_bytes() } else { m.as_bytes() };
        let text = printf(&tr("Playback error: %s"), &[Arg::S(why)]);
        self.status.set_text(&String::from_utf8_lossy(&text));
        self.status.set_visible(true);
    }

    fn on_prepared(&self) {
        if !self.play_when_ready.get() || self.closed.get() || !self.stream.is_prepared() {
            return;
        }
        self.play_when_ready.set(false);
        if self.root().is_some_and(|r| r.is_mapped()) {
            self.stream.play();
        }
    }
}

/// The open tab of the video at path (any workspace)
fn find_tab(app: App, path: &[u8]) -> Option<Rc<VideoTab>> {
    app_pages(app).iter().filter_map(tab_of).find(|vt| !vt.closed.get() && vt.path == path)
}

/// The tab holding the keyboard focus
fn focused_tab(app: App) -> Option<Rc<VideoTab>> {
    let window = crate::editor::editor_defs::app_window(app)?;
    let f = gtk4::prelude::GtkWindowExt::focus(&window)?;
    for r in app_pages(app) {
        if f == r || f.is_ancestor(&r) {
            return tab_of(&r);
        }
    }
    None
}

unsafe extern "C" fn on_menu_close(child: *mut gtk::GtkWidget, _data: *mut c_void) {
    if let Some(vt) = tab_of_ptr(child) {
        if !vt.closed.get() {
            vt.close();
        }
    }
}

fn tab_label_new(vt: &Weak<VideoTab>, name: &[u8], path: &[u8]) -> gtk4::Widget {
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let image = file_type_image();
    file_type_image_update(&image, &cstring(name), false);
    bx.append(&image);
    let name = String::from_utf8_lossy(name);
    let text = gtk4::Label::new(Some(&name));
    text.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    text.set_max_width_chars(TAB_MAX_CHARS);
    // As wide as the name (up to TAB_MAX_CHARS) even when tabs are crowded
    text.set_width_chars((name.chars().count() as c_int).min(TAB_MAX_CHARS));
    bx.append(&text);
    bx.set_tooltip_text(Some(&String::from_utf8_lossy(path)));

    let mclick = gtk4::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    mclick.connect_released(glib::clone!(#[strong] vt, move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        if let Some(vt) = vt.upgrade().filter(|vt| !vt.closed.get()) {
            vt.close();
        }
    }));
    bx.add_controller(mclick);
    // The tab menu, as for an editor tab: move, close
    let rclick = gtk4::GestureClick::new();
    rclick.set_button(gdk::BUTTON_SECONDARY);
    rclick.connect_pressed(glib::clone!(#[strong] vt, move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        let Some(vt) = vt.upgrade().filter(|vt| !vt.closed.get()) else { return };
        let Some(root) = vt.root() else { return };
        // SAFETY: the tab's app and widgets
        unsafe {
            editor_page_show_context_menu(vt.app.as_raw(), ptr(&root), ptr(&vt.tab_label), Some(on_menu_close), null_mut())
        };
    }));
    bx.add_controller(rclick);
    bx.upcast()
}

/// A new tab playing path, in no notebook yet, and its page (the only
/// reference to it until a notebook takes it)
fn tab_new(app: App, name: &[u8], path: &[u8]) -> (Rc<VideoTab>, gtk4::Box) {
    ensure_css();
    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    root.add_css_class("video-tab");
    root.set_hexpand(true);
    root.set_vexpand(true);

    // Its own stream: the preview player keeps its file
    let stream = media_player_new();
    if let Some(file) = stream.downcast_ref::<gtk4::MediaFile>() {
        file.set_filename(Some(path_from_bytes(path)));
    }
    let video = gtk4::Video::new();
    video.set_hexpand(true);
    video.set_vexpand(true);
    video.set_focusable(true);
    video.set_autoplay(false);
    video.set_media_stream(Some(&stream));
    root.append(&video);

    // Bar (bottom): the file's path, the track menus, a playback error
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    bar.add_css_class("video-tab-bar");
    let where_ = gtk4::Label::new(Some(&String::from_utf8_lossy(path)));
    where_.set_ellipsize(gtk4::pango::EllipsizeMode::Start);
    where_.set_xalign(0.0);
    where_.set_hexpand(true);
    where_.set_tooltip_text(Some(&tr("Space: play / pause; Left / Right: 5 s back / forward; Home: start; a: next audio track; s: next subtitles").to_string_lossy()));
    bar.append(&where_);
    let tracks = track_menu_new(&stream, true);
    bar.append(&tracks);
    let status = gtk4::Label::new(None);
    status.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    status.set_visible(false);
    bar.append(&status);
    root.append(&bar);

    let vt = Rc::new_cyclic(|weak: &Weak<VideoTab>| VideoTab {
        app,
        root: root.downgrade(),
        tab_label: tab_label_new(weak, name, path),
        video,
        status,
        stream: stream.clone(),
        stream_handlers: RefCell::new(Vec::new()),
        path: path.to_vec(),
        play_when_ready: Cell::new(false),
        closed: Cell::new(false),
    });
    let weak = Rc::downgrade(&vt);
    let on_error = stream.connect_error_notify(glib::clone!(#[strong] weak, move |_| {
        if let Some(vt) = weak.upgrade() {
            vt.on_error();
        }
    }));
    let on_prepared = stream.connect_prepared_notify(glib::clone!(#[strong] weak, move |_| {
        if let Some(vt) = weak.upgrade() {
            vt.on_prepared();
        }
    }));
    vt.stream_handlers.replace(vec![on_error, on_prepared]);

    // Capture: the player's buttons would take Space and the arrows first
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(#[strong] weak, move |_, keyval, _, state| {
        weak.upgrade().map_or(glib::Propagation::Proceed, |vt| vt.on_key(keyval, state))
    }));
    root.add_controller(keys);

    // The tab lives as long as its page
    TABS.with_borrow_mut(|tabs| tabs.push(vt.clone()));
    root.add_weak_ref_notify_local(glib::clone!(#[strong] weak, move || {
        let gone = TABS.with_borrow_mut(|tabs| {
            let i = tabs.iter().position(|t| std::ptr::eq(Rc::as_ptr(t), weak.as_ptr()))?;
            Some(tabs.remove(i))
        });
        drop(gone); // out of the borrow
    }));
    // SAFETY: a widget; a C string
    unsafe { editor_page_set_file(ptr(&root), cstring(path).as_ptr()) }; // kept by the session and workspace bookmarks
    root.connect_destroy(glib::clone!(#[strong] weak, move |widget| {
        let Some(vt) = weak.upgrade() else { return };
        vt.closed.set(true);
        vt.stop_stream();
        if let Some(a) = app_ref(vt.app) {
            widget_array_remove(&a.video_pages, widget);
        }
    }));
    // Out of sight (another tab, another workspace): pause
    root.connect_unmap(glib::clone!(#[strong] weak, move |_| {
        if let Some(vt) = weak.upgrade().filter(|vt| vt.stream.is_playing()) {
            vt.stream.pause();
        }
    }));
    if let Some(a) = app_mut(app.as_raw()) {
        widget_array_add(&a.video_pages, &root);
    }
    (vt, root)
}

/// Show the tab of the video at path, opened in the editor panel and
/// played when it is not open; a tab of another workspace moves to this one
/// (app NULL or the application, raw until step 6)
pub fn video_tab_open(app: *mut AppData, name: &[u8], path: &[u8]) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    if app_ref(app).is_none_or(|a| a.notebook.ptr().is_null()) {
        return;
    }
    crate::gtk_glue::adopt();
    let mut vt = find_tab(app, path);
    if let Some(t) = &vt {
        if !t.shown() {
            // Open in another workspace: it moves to this one
            t.close();
            vt = None;
        }
    }
    let opened = vt.is_none();
    let vt = match vt {
        Some(t) => t,
        None => {
            let (t, root) = tab_new(app, name, path);
            // SAFETY: the application
            unsafe { add_page(app.as_raw(), root.upcast_ref(), Some(&t.tab_label)) };
            t
        }
    };
    if let Some(root) = vt.root() {
        if let Some(nb) = notebook_of(&root) {
            nb.set_current_page(nb.page_num(&root));
        }
    }
    // One player at a time: the preview's stops playing
    video_preview_pause(app.as_raw());
    if opened {
        vt.play_when_ready.set(true);
        vt.on_prepared();
    }
    vt.video.grab_focus();
}

/// The tab of the video at path as a page of nb, paused; a tab of another
/// workspace moves to this one. NULL when path is not a video.
///
/// # Safety
/// app: NULL or an AppData; path: NULL or a string; nb: NULL or a notebook.
pub unsafe extern "C" fn video_tab_open_in(app: *mut AppData, path: *const c_char, nb: *mut gtk::GtkNotebook)
                                           -> *mut gtk::GtkWidget {
    if app.is_null() {
        return std::ptr::null_mut();
    }
    let app = app_static(app);
    let Some(path) = cstr(path) else { return null_mut() };
    if nb.is_null() || !is_video_file(path) {
        return null_mut();
    }
    crate::gtk_glue::adopt();
    let Some(nb) = widget_of::<gtk4::Notebook>(nb.cast()) else { return null_mut() };
    if let Some(vt) = find_tab(app, path) {
        if let Some(root) = vt.root().filter(|_| vt.shown()) {
            if notebook_of(&root).as_ref() != Some(&nb) {
                move_page_to(app.as_raw(), &root, &nb, -1);
            }
            return ptr(&root);
        }
        vt.close(); // open in another workspace: it moves to this one
    }
    let (vt, root) = tab_new(app, crate::glib::basename(path), path);
    add_page_to(app.as_raw(), &nb, root.upcast_ref(), Some(&vt.tab_label));
    ptr(&root)
}

/// Close the Video tab with the focus, else the one shown as the current
/// page of the preview notebook (Ctrl+W). TRUE if one was closed.
/// (app NULL or the application, raw until step 6)
pub fn video_tab_close_shown(app: *mut AppData) -> glib::ffi::gboolean {
    if app.is_null() {
        return FALSE;
    }
    let app = app_static(app);
    let mut vt = focused_tab(app);
    if vt.is_none() {
        // Else the current page of the preview notebook
        vt = app_notebook(app).and_then(|nb| nb.nth_page(nb.current_page())).and_then(|page| tab_of(&page));
        if vt.as_ref().is_some_and(|t| !t.root().is_some_and(|r| r.is_mapped())) {
            vt = None;
        }
    }
    match vt {
        Some(t) if !t.closed.get() => {
            t.close();
            TRUE
        }
        _ => FALSE,
    }
}

/// Video tabs of the preview notebook leave it with their workspace
/// (app NULL or the application, ws NULL or one of its workspaces)
pub fn video_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let Some(w) = ws_mut(ws) else { return };
    let Some(nb) = app_notebook(app) else { return };
    for i in (0..nb.n_pages()).rev() {
        let Some(page) = nb.nth_page(Some(i)) else { continue };
        if tab_of(&page).is_some() {
            widget_array_insert_held(&w.video_pages, 0, &page); // a reference of the list's
            nb.remove_page(Some(i));
        }
    }
}

/// Video tabs come back with their workspace (as
/// video_tab_workspace_hidden())
pub fn video_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let Some(w) = ws_mut(ws).filter(|w| !w.video_pages.is_empty()) else { return };
    let Some(nb) = app_notebook(app) else { return };
    for root in widget_array(&w.video_pages) {
        let Some(vt) = tab_of(&root) else { continue };
        nb.append_page(&root, Some(&vt.tab_label));
        nb.set_tab_reorderable(&root, true);
        nb.set_tab_detachable(&root, true);
    }
    widget_array_free(&w.video_pages);
}

/// Video tabs close with their workspace (as video_tab_workspace_hidden())
pub fn video_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let Some(a) = app_ref(app) else { return };
    if ws.is_null() {
        return;
    }
    let cur = a.current_ws.get();
    if cur >= 0 && cur < a.num_workspaces.get() && std::ptr::eq(ws, &a.workspaces[cur as usize]) {
        video_tab_workspace_hidden(app.as_raw(), ws);
    }
    if let Some(w) = ws_mut(ws) {
        widget_array_free(&w.video_pages);
    }
}
