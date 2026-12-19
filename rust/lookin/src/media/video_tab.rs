//! Video tabs of the editor area (see media/video_tab.rs): a video file
//! played in a tab of the editor panel, one tab per file, moving like an
//! editor tab and belonging to the workspace it was opened in.

use crate::editor::editor_notebooks::{editor_add_page, editor_add_page_to, editor_move_page_to,
                                      editor_page_set_file, editor_remove_page};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::file_types::is_video_file;
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::gettext::tr_static;
use crate::media::media_player::{media_player_cycle_track, media_player_new, MEDIA_TRACK_AUDIO,
                                 MEDIA_TRACK_SUBTITLE};
use crate::media::track_menu::track_menu_new;
use crate::media::video::video_preview_pause;
use crate::theme::icons::{file_type_image_new, file_type_image_set};
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdkffi;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_double, c_int, c_long, c_uint, c_void, CStr};
use std::ptr::null_mut;

const TRUE: gl::gboolean = 1;
const FALSE: gl::gboolean = 0;
const VIDEO_TAB_KEY: &CStr = c"lookin-video-tab";
const TAB_MAX_CHARS: c_int = 24;
const SEEK_STEP_US: i64 = 5 * 1_000_000;

const KEY_SPACE: c_uint = 0x020;
const KEY_K: c_uint = gtk4::gdk::ffi::GDK_KEY_k as c_uint;
const KEY_A: c_uint = gtk4::gdk::ffi::GDK_KEY_a as c_uint;
const KEY_S: c_uint = gtk4::gdk::ffi::GDK_KEY_s as c_uint;
const KEY_LEFT: c_uint = 0xff51;
const KEY_RIGHT: c_uint = 0xff53;
const KEY_HOME: c_uint = 0xff50;

struct VideoTab {
    app: *mut AppData,
    root: *mut gtk::GtkWidget,          // the notebook page
    tab_label: *mut gtk::GtkWidget,     // owned ref: kept while the page moves
    video: *mut gtk::GtkWidget,         // GtkVideo
    status: *mut gtk::GtkWidget,        // error line of the bar
    stream: *mut gtk::GtkMediaStream,   // owned ref
    path: *mut c_char,
    play_when_ready: bool, // just opened: plays once prepared
    closed: bool,
}

type GPtrArray = gl::GPtrArray;

unsafe fn ptr_array_len(a: *mut GPtrArray) -> c_uint {
    if a.is_null() {
        0
    } else {
        (*a).len
    }
}

unsafe fn ptr_array_index(a: *mut GPtrArray, i: c_uint) -> *mut c_void {
    *(*a).pdata.add(i as usize) as *mut c_void
}

unsafe fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css(c".video-tab { background-color: @bg_view; }.video-tab .video-tab-bar { padding: 2px 12px; color: @fg_muted; background-color: @bg_bar; border-top: 1px solid @border; font-size: @size_bar; }.video-tab .video-tab-bar menubutton > button { padding: 0 6px; min-height: 0; }".as_ptr());
}

unsafe fn tab_of<'a>(root: *mut gtk::GtkWidget) -> Option<&'a mut VideoTab> {
    if root.is_null() {
        return None;
    }
    let vt = gobject::g_object_get_data(root.cast(), VIDEO_TAB_KEY.as_ptr()) as *mut VideoTab;
    if vt.is_null() {
        None
    } else {
        Some(&mut *vt)
    }
}

/// The notebook holding page, or NULL
unsafe fn notebook_of(page: *mut gtk::GtkWidget) -> *mut gtk::GtkNotebook {
    let parent = gtk::gtk_widget_get_parent(page);
    let nb = if parent.is_null() { null_mut() } else { gtk::gtk_widget_get_ancestor(parent, gtk::gtk_notebook_get_type()) };
    if !nb.is_null() && gtk::gtk_notebook_page_num(nb.cast(), page) >= 0 {
        nb.cast()
    } else {
        null_mut()
    }
}

/// In the window: a tab of the workspace shown
unsafe fn tab_shown(vt: &VideoTab) -> bool {
    let window = (*vt.app).window;
    !window.is_null() && gtk::gtk_widget_get_root(vt.root) == window as *mut gtk::GtkRoot
}

/// The open tab of the video at path (any workspace), or NULL
unsafe fn find_tab<'a>(app: *mut AppData, path: *const c_char) -> Option<&'a mut VideoTab> {
    let pages = (*app).video_pages;
    for i in 0..ptr_array_len(pages) {
        if let Some(vt) = tab_of(ptr_array_index(pages, i).cast()) {
            if !vt.closed && gl::g_strcmp0(vt.path, path) == 0 {
                return Some(vt);
            }
        }
    }
    None
}

/// The tab holding the keyboard focus, or NULL
unsafe fn focused_tab<'a>(app: *mut AppData) -> Option<&'a mut VideoTab> {
    let f = if (*app).window.is_null() { null_mut() } else { gtk::gtk_window_get_focus((*app).window) };
    let pages = (*app).video_pages;
    if f.is_null() {
        return None;
    }
    for i in 0..ptr_array_len(pages) {
        let root: *mut gtk::GtkWidget = ptr_array_index(pages, i).cast();
        if f == root || gtk::gtk_widget_is_ancestor(f, root) != FALSE {
            return tab_of(root);
        }
    }
    None
}

/// Stop the pipeline: GStreamer frees its threads and files only then
unsafe fn stop_stream(vt: &VideoTab) {
    if vt.stream.is_null() {
        return;
    }
    if gtk::gtk_media_stream_get_playing(vt.stream) != FALSE {
        gtk::gtk_media_stream_pause(vt.stream);
    }
    gtk::gtk_media_file_clear(vt.stream.cast());
}

/// Take the tab out of its notebook, or of the hidden workspace keeping it
unsafe fn close_tab(vt: &mut VideoTab) {
    let app = vt.app;
    vt.closed = true;
    stop_stream(vt);
    let root: *mut gtk::GtkWidget = gobject::g_object_ref(vt.root.cast()).cast();
    if !(*app).video_pages.is_null() {
        gl::g_ptr_array_remove((*app).video_pages, root.cast());
    }
    let nb = notebook_of(root);
    if !nb.is_null() && tab_shown(vt) {
        editor_remove_page(app, root);
    } else if !nb.is_null() {
        // In the editor panel of a hidden workspace: a notebook left empty
        // goes when the workspace shows again
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, root));
    } else {
        for i in 0..(*app).num_workspaces.max(0) as usize {
            let kept = (&(*app).workspaces)[i].video_pages;
            if !kept.is_null() {
                gl::g_ptr_array_remove(kept, root.cast());
            }
        }
    }
    gobject::g_object_unref(root.cast());
}

unsafe fn toggle_play(vt: &VideoTab) {
    if gtk::gtk_media_stream_get_playing(vt.stream) != FALSE {
        gtk::gtk_media_stream_pause(vt.stream);
    } else {
        if gtk::gtk_media_stream_get_ended(vt.stream) != FALSE {
            gtk::gtk_media_stream_seek(vt.stream, 0);
        }
        gtk::gtk_media_stream_play(vt.stream);
    }
}

unsafe fn seek_by(vt: &VideoTab, step_us: i64) {
    if gtk::gtk_media_stream_is_seekable(vt.stream) == FALSE {
        return;
    }
    let mut to = gtk::gtk_media_stream_get_timestamp(vt.stream) + step_us;
    let duration = gtk::gtk_media_stream_get_duration(vt.stream);
    if duration > 0 && to > duration {
        to = duration;
    }
    gtk::gtk_media_stream_seek(vt.stream, to.max(0));
}

/// Plain keys only: the window keeps its shortcuts (Ctrl+W, Ctrl+Q...)
unsafe extern "C" fn on_key(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                            state: gdkffi::GdkModifierType, data: *mut c_void) -> gl::gboolean {
    let vt = &mut *(data as *mut VideoTab);
    let mods = gdkffi::GDK_CONTROL_MASK | gdkffi::GDK_ALT_MASK | gdkffi::GDK_SUPER_MASK | gdkffi::GDK_SHIFT_MASK;
    if vt.closed || (state & mods) != 0 {
        return FALSE;
    }
    match keyval {
        KEY_SPACE | KEY_K => {
            toggle_play(vt);
            TRUE
        }
        KEY_LEFT => {
            seek_by(vt, -SEEK_STEP_US);
            TRUE
        }
        KEY_RIGHT => {
            seek_by(vt, SEEK_STEP_US);
            TRUE
        }
        KEY_HOME => {
            if gtk::gtk_media_stream_is_seekable(vt.stream) != FALSE {
                gtk::gtk_media_stream_seek(vt.stream, 0);
            }
            TRUE
        }
        KEY_A => {
            media_player_cycle_track(&gtk4::glib::translate::from_glib_none(vt.stream), MEDIA_TRACK_AUDIO);
            TRUE
        }
        KEY_S => {
            media_player_cycle_track(&gtk4::glib::translate::from_glib_none(vt.stream), MEDIA_TRACK_SUBTITLE);
            TRUE
        }
        _ => FALSE,
    }
}

unsafe extern "C" fn on_error(stream: *mut gtk::GtkMediaStream, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    let vt = &mut *(data as *mut VideoTab);
    let err = gtk::gtk_media_stream_get_error(stream);
    if err.is_null() || vt.closed {
        return;
    }
    let m = (*err).message;
    let text = gl::g_strdup_printf(tr_static("Playback error: %s"),
                                   if !m.is_null() && *m != 0 { m as *const c_char } else { tr_static("unknown") });
    gtk::gtk_label_set_text(vt.status.cast(), text);
    gtk::gtk_widget_set_visible(vt.status, TRUE);
    gl::g_free(text.cast());
}

unsafe extern "C" fn on_prepared(stream: *mut gtk::GtkMediaStream, _pspec: *mut gobject::GParamSpec,
                                 data: *mut c_void) {
    let vt = &mut *(data as *mut VideoTab);
    if !vt.play_when_ready || vt.closed || gtk::gtk_media_stream_is_prepared(stream) == FALSE {
        return;
    }
    vt.play_when_ready = false;
    if gtk::gtk_widget_get_mapped(vt.root) != FALSE {
        gtk::gtk_media_stream_play(stream);
    }
}

/// Out of sight (another tab, another workspace): pause
unsafe extern "C" fn on_root_unmap(_widget: *mut gtk::GtkWidget, data: *mut c_void) {
    let vt = &*(data as *const VideoTab);
    if !vt.stream.is_null() && gtk::gtk_media_stream_get_playing(vt.stream) != FALSE {
        gtk::gtk_media_stream_pause(vt.stream);
    }
}

unsafe extern "C" fn on_label_middle_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: c_double,
                                           _y: c_double, data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let vt = &mut *(data as *mut VideoTab);
    if !vt.closed {
        close_tab(vt);
    }
}

unsafe extern "C" fn on_menu_close(child: *mut gtk::GtkWidget, _data: *mut c_void) {
    if let Some(vt) = tab_of(child) {
        if !vt.closed {
            close_tab(vt);
        }
    }
}

/// The tab menu, as for an editor tab: move, close
unsafe extern "C" fn on_label_right_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: c_double,
                                          _y: c_double, data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let vt = &*(data as *const VideoTab);
    if !vt.closed {
        editor_page_show_context_menu(vt.app, vt.root, vt.tab_label, Some(on_menu_close), null_mut());
    }
}

unsafe extern "C" fn on_root_destroy(widget: *mut gtk::GtkWidget, data: *mut c_void) {
    let vt = &mut *(data as *mut VideoTab);
    vt.closed = true;
    stop_stream(vt);
    if !(*vt.app).video_pages.is_null() {
        gl::g_ptr_array_remove((*vt.app).video_pages, widget.cast());
    }
}

unsafe extern "C" fn tab_free(data: *mut c_void) {
    let vt = Box::from_raw(data as *mut VideoTab);
    if !vt.stream.is_null() {
        gobject::g_signal_handlers_disconnect_matched(vt.stream.cast(), gobject::G_SIGNAL_MATCH_DATA, 0, 0,
                                                      null_mut(), null_mut(), data);
        gobject::g_object_unref(vt.stream.cast());
    }
    if !vt.tab_label.is_null() {
        gobject::g_object_unref(vt.tab_label.cast());
    }
    gl::g_free(vt.path.cast());
}

unsafe fn connect(instance: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(instance.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type ClickHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);
type NotifyHandler = unsafe extern "C" fn(*mut gtk::GtkMediaStream, *mut gobject::GParamSpec, *mut c_void);
type WidgetHandler = unsafe extern "C" fn(*mut gtk::GtkWidget, *mut c_void);
type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdkffi::GdkModifierType,
                                       *mut c_void) -> gl::gboolean;

unsafe fn tab_label_new(vt: *mut VideoTab, name: *const c_char) -> *mut gtk::GtkWidget {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    let image = file_type_image_new();
    file_type_image_set(image, name, FALSE);
    gtk::gtk_box_append(bx.cast(), image);
    let text = gtk::gtk_label_new(name);
    gtk::gtk_label_set_ellipsize(text.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_max_width_chars(text.cast(), TAB_MAX_CHARS);
    // As wide as the name (up to TAB_MAX_CHARS) even when tabs are crowded
    let chars = gl::g_utf8_strlen(name, -1);
    gtk::gtk_label_set_width_chars(text.cast(), chars.min(TAB_MAX_CHARS as c_long) as c_int);
    gtk::gtk_box_append(bx.cast(), text);
    gtk::gtk_widget_set_tooltip_text(bx, (*vt).path);

    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), gdkffi::GDK_BUTTON_MIDDLE as c_uint);
    connect(mclick.cast(), c"released",
            std::mem::transmute::<ClickHandler, unsafe extern "C" fn()>(on_label_middle_click), vt.cast());
    gtk::gtk_widget_add_controller(bx, mclick.cast());
    let rclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(rclick.cast(), gdkffi::GDK_BUTTON_SECONDARY as c_uint);
    connect(rclick.cast(), c"pressed",
            std::mem::transmute::<ClickHandler, unsafe extern "C" fn()>(on_label_right_click), vt.cast());
    gtk::gtk_widget_add_controller(bx, rclick.cast());
    gobject::g_object_ref_sink(bx.cast()).cast()
}

/// A new tab playing path, in no notebook yet
unsafe fn tab_new<'a>(app: *mut AppData, name: *const c_char, path: *const c_char) -> &'a mut VideoTab {
    ensure_css();
    let vt = Box::into_raw(Box::new(VideoTab { app, root: null_mut(), tab_label: null_mut(), video: null_mut(),
                                               status: null_mut(), stream: null_mut(), path: gl::g_strdup(path),
                                               play_when_ready: false, closed: false }));
    let data: *mut c_void = vt.cast();

    let root = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(root, c"video-tab".as_ptr());
    gtk::gtk_widget_set_hexpand(root, TRUE);
    gtk::gtk_widget_set_vexpand(root, TRUE);
    (*vt).root = root;

    // Its own stream: the preview player keeps its file
    // (a new reference, kept in VideoTab)
    let stream: *mut gtk::GtkMediaStream = gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(media_player_new());
    (*vt).stream = stream;
    gtk::gtk_media_file_set_filename(stream.cast(), path);
    connect(stream.cast(), c"notify::error", std::mem::transmute::<NotifyHandler, unsafe extern "C" fn()>(on_error),
            data);
    connect(stream.cast(), c"notify::prepared",
            std::mem::transmute::<NotifyHandler, unsafe extern "C" fn()>(on_prepared), data);
    let video = gtk::gtk_video_new();
    (*vt).video = video;
    gtk::gtk_widget_set_hexpand(video, TRUE);
    gtk::gtk_widget_set_vexpand(video, TRUE);
    gtk::gtk_widget_set_focusable(video, TRUE);
    gtk::gtk_video_set_autoplay(video.cast(), FALSE);
    gtk::gtk_video_set_media_stream(video.cast(), stream);
    gtk::gtk_box_append(root.cast(), video);

    // Bar (bottom): the file's path, the track menus, a playback error
    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_widget_add_css_class(bar, c"video-tab-bar".as_ptr());
    let where_ = gtk::gtk_label_new(path);
    gtk::gtk_label_set_ellipsize(where_.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_START);
    gtk::gtk_label_set_xalign(where_.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(where_, TRUE);
    gtk::gtk_widget_set_tooltip_text(where_, tr_static("Space: play / pause; Left / Right: 5 s back / forward; Home: start; a: next audio track; s: next subtitles"));
    gtk::gtk_box_append(bar.cast(), where_);
    let tracks = track_menu_new(&gtk4::glib::translate::from_glib_none(stream), true);
    gtk::gtk_box_append(bar.cast(), gtk4::glib::object::ObjectType::as_ptr(&tracks));
    let status = gtk::gtk_label_new(null_mut());
    (*vt).status = status;
    gtk::gtk_label_set_ellipsize(status.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_visible(status, FALSE);
    gtk::gtk_box_append(bar.cast(), status);
    gtk::gtk_box_append(root.cast(), bar);

    // Capture: the player's buttons would take Space and the arrows first
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(on_key), data);
    gtk::gtk_widget_add_controller(root, keys);

    (*vt).tab_label = tab_label_new(vt, name);
    gobject::g_object_set_data_full(root.cast(), VIDEO_TAB_KEY.as_ptr(), data, Some(tab_free));
    editor_page_set_file(root, path); // kept by the session and workspace bookmarks
    connect(root.cast(), c"destroy", std::mem::transmute::<WidgetHandler, unsafe extern "C" fn()>(on_root_destroy),
            data);
    connect(root.cast(), c"unmap", std::mem::transmute::<WidgetHandler, unsafe extern "C" fn()>(on_root_unmap), data);
    if (*app).video_pages.is_null() {
        (*app).video_pages = gl::g_ptr_array_new();
    }
    gl::g_ptr_array_add((*app).video_pages, root.cast());
    &mut *vt
}

/// Show the tab of the video at path, opened in the editor panel and
/// played when it is not open; a tab of another workspace moves to this one
///
/// # Safety
/// app: NULL or an AppData; name, path: NULL or strings.
pub unsafe extern "C" fn video_tab_open(app: *mut AppData, name: *const c_char, path: *const c_char) {
    if app.is_null() || name.is_null() || path.is_null() || (*app).notebook.is_null() {
        return;
    }
    crate::gtk_glue::adopt();
    let mut vt = find_tab(app, path);
    if let Some(t) = vt.as_deref_mut() {
        if !tab_shown(t) {
            // Open in another workspace: it moves to this one
            close_tab(t);
            vt = None;
        }
    }
    let opened = vt.is_none();
    let vt = match vt {
        Some(t) => t,
        None => {
            let t = tab_new(app, name, path);
            editor_add_page(app, t.root, t.tab_label);
            t
        }
    };
    let nb = notebook_of(vt.root);
    if !nb.is_null() {
        gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, vt.root));
    }
    // One player at a time: the preview's stops playing
    video_preview_pause(app);
    if opened {
        vt.play_when_ready = true;
        on_prepared(vt.stream, null_mut(), (vt as *mut VideoTab).cast());
    }
    gtk::gtk_widget_grab_focus(vt.video);
}

/// The tab of the video at path as a page of nb, paused; a tab of another
/// workspace moves to this one. NULL when path is not a video.
///
/// # Safety
/// app: NULL or an AppData; path: NULL or a string; nb: NULL or a notebook.
pub unsafe extern "C" fn video_tab_open_in(app: *mut AppData, path: *const c_char, nb: *mut gtk::GtkNotebook)
                                           -> *mut gtk::GtkWidget {
    if app.is_null() || path.is_null() || nb.is_null() || !is_video_file(crate::glib::cstr(path).unwrap_or_default()) {
        return null_mut();
    }
    crate::gtk_glue::adopt();
    if let Some(vt) = find_tab(app, path) {
        if tab_shown(vt) {
            if notebook_of(vt.root) != nb {
                editor_move_page_to(app, vt.root, nb, -1);
            }
            return vt.root;
        }
        close_tab(vt); // open in another workspace: it moves to this one
    }
    let name = gl::g_path_get_basename(path);
    let vt = tab_new(app, name, path);
    gl::g_free(name.cast());
    editor_add_page_to(app, nb, vt.root, vt.tab_label);
    vt.root
}

/// Close the Video tab with the focus, else the one shown as the current
/// page of the preview notebook (Ctrl+W). TRUE if one was closed.
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe extern "C" fn video_tab_close_shown(app: *mut AppData) -> gl::gboolean {
    if app.is_null() {
        return FALSE;
    }
    let mut vt = focused_tab(app);
    if vt.is_none() && !(*app).notebook.is_null() {
        // Else the current page of the preview notebook
        let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
        let cur = gtk::gtk_notebook_get_current_page(nb);
        vt = if cur >= 0 { tab_of(gtk::gtk_notebook_get_nth_page(nb, cur)) } else { None };
        if let Some(t) = vt.as_deref() {
            if gtk::gtk_widget_get_mapped(t.root) == FALSE {
                vt = None;
            }
        }
    }
    match vt {
        Some(t) if !t.closed => {
            close_tab(t);
            TRUE
        }
        _ => FALSE,
    }
}

/// Video tabs of the preview notebook leave it with their workspace
///
/// # Safety
/// app: NULL or an AppData; ws: NULL or a VirtualLayout.
pub unsafe extern "C" fn video_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let mut i = gtk::gtk_notebook_get_n_pages(nb) - 1;
    while i >= 0 {
        let page = gtk::gtk_notebook_get_nth_page(nb, i);
        if tab_of(page).is_some() {
            if (*ws).video_pages.is_null() {
                (*ws).video_pages = gl::g_ptr_array_new_with_free_func(Some(unref));
            }
            gl::g_ptr_array_insert((*ws).video_pages, 0, gobject::g_object_ref(page.cast()).cast());
            gtk::gtk_notebook_remove_page(nb, i);
        }
        i -= 1;
    }
}

unsafe extern "C" fn unref(data: *mut c_void) {
    gobject::g_object_unref(data.cast());
}

/// Video tabs come back with their workspace
///
/// # Safety
/// app: NULL or an AppData; ws: NULL or a VirtualLayout.
pub unsafe extern "C" fn video_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).video_pages.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let pages = (*ws).video_pages;
    for i in 0..ptr_array_len(pages) {
        let root: *mut gtk::GtkWidget = ptr_array_index(pages, i).cast();
        let Some(vt) = tab_of(root) else { continue };
        gtk::gtk_notebook_append_page(nb, root, vt.tab_label);
        gtk::gtk_notebook_set_tab_reorderable(nb, root, TRUE);
        gtk::gtk_notebook_set_tab_detachable(nb, root, TRUE);
    }
    gl::g_ptr_array_unref((*ws).video_pages);
    (*ws).video_pages = null_mut();
}

/// Video tabs close with their workspace
///
/// # Safety
/// app: NULL or an AppData; ws: NULL or a VirtualLayout.
pub unsafe extern "C" fn video_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let cur = (*app).current_ws;
    if cur >= 0 && cur < (*app).num_workspaces && ws == &mut (&mut (*app).workspaces)[cur as usize] as *mut VirtualLayout {
        video_tab_workspace_hidden(app, ws);
    }
    if !(*ws).video_pages.is_null() {
        gl::g_ptr_array_unref((*ws).video_pages);
        (*ws).video_pages = null_mut();
    }
}
