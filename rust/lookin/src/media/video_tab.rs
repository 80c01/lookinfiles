//! Video tabs of the editor area (see media/video_tab.rs): a video file
//! played in a tab of the editor panel, one tab per file, moving like an
//! editor tab and belonging to the workspace it was opened in.

use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::file_types::is_video_file;
use crate::editor::editor_notebooks::{editor_add_page, editor_add_page_to, editor_move_page_to,
                                      editor_page_set_file, editor_remove_page};
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::gettext::tr;
use crate::glib::{cstr, cstring, path_from_bytes, printf, Arg};
use crate::media::media_player::{media_player_cycle_track, media_player_new, MEDIA_TRACK_AUDIO,
                                 MEDIA_TRACK_SUBTITLE};
use crate::media::track_menu::track_menu_new;
use crate::media::video::video_preview_pause;
use crate::theme::icons::{file_type_image_new, file_type_image_set};
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_borrow, from_glib_none, Borrowed};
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
    app: *mut AppData,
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

/// The widget's pointer, for the editor functions and AppData's lists
fn ptr(w: &impl IsA<gtk4::Widget>) -> *mut gtk::GtkWidget {
    w.upcast_ref::<gtk4::Widget>().as_ptr()
}

/// The pages of a GPtrArray (AppData's lists of video pages)
unsafe fn ptr_items<'a>(a: *mut glib::ffi::GPtrArray) -> &'a [*mut gtk::GtkWidget] {
    if a.is_null() || (*a).len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts((*a).pdata.cast(), (*a).len as usize)
    }
}

fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    // SAFETY: a C string
    unsafe {
        theme_add_css(c".video-tab { background-color: @bg_view; }.video-tab .video-tab-bar { padding: 2px 12px; color: @fg_muted; background-color: @bg_bar; border-top: 1px solid @border; font-size: @size_bar; }.video-tab .video-tab-bar menubutton > button { padding: 0 6px; min-height: 0; }".as_ptr());
    }
}

/// The tab whose page is root
fn tab_of(root: *mut gtk::GtkWidget) -> Option<Rc<VideoTab>> {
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
    unsafe fn shown(&self) -> bool {
        let window = (*self.app).window;
        !window.is_null() && self.root().and_then(|r| r.root()).is_some_and(|r| r.as_ptr().cast() == window)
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
    unsafe fn close(&self) {
        let app = self.app;
        self.closed.set(true);
        self.stop_stream();
        let Some(root) = self.root() else { return }; // a reference while it goes
        let root_ptr = ptr(&root);
        if !(*app).video_pages.is_null() {
            glib::ffi::g_ptr_array_remove((*app).video_pages, root_ptr.cast());
        }
        let nb = notebook_of(&root);
        if nb.is_some() && self.shown() {
            editor_remove_page(app, root_ptr);
        } else if let Some(nb) = nb {
            // In the editor panel of a hidden workspace: a notebook left empty
            // goes when the workspace shows again
            nb.remove_page(nb.page_num(&root));
        } else {
            for i in 0..(*app).num_workspaces.max(0) as usize {
                let kept = (&(*app).workspaces)[i].video_pages;
                if !kept.is_null() {
                    glib::ffi::g_ptr_array_remove(kept, root_ptr.cast());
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
unsafe fn find_tab(app: *mut AppData, path: &[u8]) -> Option<Rc<VideoTab>> {
    ptr_items((*app).video_pages).iter().filter_map(|&p| tab_of(p)).find(|vt| !vt.closed.get() && vt.path == path)
}

/// The tab holding the keyboard focus
unsafe fn focused_tab(app: *mut AppData) -> Option<Rc<VideoTab>> {
    if (*app).window.is_null() {
        return None;
    }
    let window: Borrowed<gtk4::Window> = from_glib_borrow((*app).window);
    let f = gtk4::prelude::GtkWindowExt::focus(&*window)?;
    for &root in ptr_items((*app).video_pages) {
        let r: Borrowed<gtk4::Widget> = from_glib_borrow(root);
        if f == *r || f.is_ancestor(&*r) {
            return tab_of(root);
        }
    }
    None
}

unsafe extern "C" fn on_menu_close(child: *mut gtk::GtkWidget, _data: *mut c_void) {
    if let Some(vt) = tab_of(child) {
        if !vt.closed.get() {
            vt.close();
        }
    }
}

fn tab_label_new(vt: &Weak<VideoTab>, name: &[u8], path: &[u8]) -> gtk4::Widget {
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    // SAFETY: a new floating image (sunk by from_glib_none), a C string
    let image: gtk4::Widget = unsafe {
        let image = file_type_image_new();
        file_type_image_set(image, cstring(name).as_ptr(), FALSE);
        from_glib_none(image)
    };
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
            // SAFETY: the tab's app
            unsafe { vt.close() };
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
            editor_page_show_context_menu(vt.app, ptr(&root), ptr(&vt.tab_label), Some(on_menu_close), null_mut())
        };
    }));
    bx.add_controller(rclick);
    bx.upcast()
}

/// A new tab playing path, in no notebook yet, and its page (the only
/// reference to it until a notebook takes it)
unsafe fn tab_new(app: *mut AppData, name: &[u8], path: &[u8]) -> (Rc<VideoTab>, gtk4::Box) {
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
    let root_ptr = ptr(&root);
    editor_page_set_file(root_ptr, cstring(path).as_ptr()); // kept by the session and workspace bookmarks
    root.connect_destroy(glib::clone!(#[strong] weak, move |widget| {
        let Some(vt) = weak.upgrade() else { return };
        vt.closed.set(true);
        vt.stop_stream();
        // SAFETY: the tab's app
        unsafe {
            if !(*vt.app).video_pages.is_null() {
                glib::ffi::g_ptr_array_remove((*vt.app).video_pages, ptr(widget).cast());
            }
        }
    }));
    // Out of sight (another tab, another workspace): pause
    root.connect_unmap(glib::clone!(#[strong] weak, move |_| {
        if let Some(vt) = weak.upgrade().filter(|vt| vt.stream.is_playing()) {
            vt.stream.pause();
        }
    }));
    if (*app).video_pages.is_null() {
        (*app).video_pages = glib::ffi::g_ptr_array_new();
    }
    glib::ffi::g_ptr_array_add((*app).video_pages, root_ptr.cast());
    (vt, root)
}

/// Show the tab of the video at path, opened in the editor panel and
/// played when it is not open; a tab of another workspace moves to this one
///
/// # Safety
/// app: NULL or an AppData; name, path: NULL or strings.
pub unsafe fn video_tab_open(app: *mut AppData, name: *const c_char, path: *const c_char) {
    let (Some(name), Some(path)) = (cstr(name), cstr(path)) else { return };
    if app.is_null() || (*app).notebook.is_null() {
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
            editor_add_page(app, ptr(&root), ptr(&t.tab_label));
            t
        }
    };
    if let Some(root) = vt.root() {
        if let Some(nb) = notebook_of(&root) {
            nb.set_current_page(nb.page_num(&root));
        }
    }
    // One player at a time: the preview's stops playing
    video_preview_pause(app);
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
    let Some(path) = cstr(path) else { return null_mut() };
    if app.is_null() || nb.is_null() || !is_video_file(path) {
        return null_mut();
    }
    crate::gtk_glue::adopt();
    if let Some(vt) = find_tab(app, path) {
        if let Some(root) = vt.root().filter(|_| vt.shown()) {
            if notebook_of(&root).map_or(null_mut(), |n| n.as_ptr()) != nb {
                editor_move_page_to(app, ptr(&root), nb, -1);
            }
            return ptr(&root);
        }
        vt.close(); // open in another workspace: it moves to this one
    }
    let (vt, root) = tab_new(app, crate::glib::basename(path), path);
    editor_add_page_to(app, nb, ptr(&root), ptr(&vt.tab_label));
    ptr(&root)
}

/// Close the Video tab with the focus, else the one shown as the current
/// page of the preview notebook (Ctrl+W). TRUE if one was closed.
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe fn video_tab_close_shown(app: *mut AppData) -> glib::ffi::gboolean {
    if app.is_null() {
        return FALSE;
    }
    let mut vt = focused_tab(app);
    if vt.is_none() && !(*app).notebook.is_null() {
        // Else the current page of the preview notebook
        let nb: Borrowed<gtk4::Notebook> = from_glib_borrow((*app).notebook.cast::<gtk::GtkNotebook>());
        vt = nb.nth_page(nb.current_page()).and_then(|page| tab_of(ptr(&page)));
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
///
/// # Safety
/// app: NULL or an AppData; ws: NULL or a VirtualLayout.
pub unsafe fn video_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: Borrowed<gtk4::Notebook> = from_glib_borrow((*app).notebook.cast::<gtk::GtkNotebook>());
    for i in (0..nb.n_pages()).rev() {
        let Some(page) = nb.nth_page(Some(i)) else { continue };
        if tab_of(ptr(&page)).is_some() {
            if (*ws).video_pages.is_null() {
                (*ws).video_pages = glib::ffi::g_ptr_array_new_with_free_func(Some(unref));
            }
            // A reference of the list's
            let held: *mut gtk::GtkWidget = glib::translate::IntoGlibPtr::into_glib_ptr(page);
            glib::ffi::g_ptr_array_insert((*ws).video_pages, 0, held.cast());
            nb.remove_page(Some(i));
        }
    }
}

unsafe extern "C" fn unref(data: *mut c_void) {
    glib::gobject_ffi::g_object_unref(data.cast());
}

/// Video tabs come back with their workspace
///
/// # Safety
/// app: NULL or an AppData; ws: NULL or a VirtualLayout.
pub unsafe fn video_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).video_pages.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: Borrowed<gtk4::Notebook> = from_glib_borrow((*app).notebook.cast::<gtk::GtkNotebook>());
    for &root in ptr_items((*ws).video_pages) {
        let Some(vt) = tab_of(root) else { continue };
        let root: Borrowed<gtk4::Widget> = from_glib_borrow(root);
        nb.append_page(&*root, Some(&vt.tab_label));
        nb.set_tab_reorderable(&*root, true);
        nb.set_tab_detachable(&*root, true);
    }
    glib::ffi::g_ptr_array_unref((*ws).video_pages);
    (*ws).video_pages = null_mut();
}

/// Video tabs close with their workspace
///
/// # Safety
/// app: NULL or an AppData; ws: NULL or a VirtualLayout.
pub unsafe fn video_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let cur = (*app).current_ws;
    if cur >= 0 && cur < (*app).num_workspaces && ws == &mut (&mut (*app).workspaces)[cur as usize] as *mut VirtualLayout {
        video_tab_workspace_hidden(app, ws);
    }
    if !(*ws).video_pages.is_null() {
        glib::ffi::g_ptr_array_unref((*ws).video_pages);
        (*ws).video_pages = null_mut();
    }
}
