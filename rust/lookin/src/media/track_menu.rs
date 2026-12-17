//! Audio and subtitle track buttons of the video players (see
//! src/media/track_menu.h): each opens a popover listing the tracks of a
//! media_player.h stream, the current one marked. A button shows only when
//! there is a choice: two audio tracks or more, one subtitle track or more.

use crate::media::media_player::{media_player_connect_tracks_changed, media_player_get_track,
                                media_player_set_track, media_player_track_labels, MEDIA_TRACK_AUDIO,
                                MEDIA_TRACK_SUBTITLE};
use crate::gettext::tr_static;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
const TRUE: gl::gboolean = 1;
const FALSE: gl::gboolean = 0;

const KIND_KEY: &CStr = c"lookin-track-kind";
const INDEX_KEY: &CStr = c"lookin-track-index";
const MENU_KEY: &CStr = c"lookin-track-menu";

struct TrackMenu {
    stream: *mut gtk::GtkMediaStream, // owned ref
    buttons: [*mut Widget; 2],        // GtkMenuButton per MediaTrackKind
}

unsafe extern "C" fn track_menu_free(data: *mut c_void) {
    let tm = Box::from_raw(data as *mut TrackMenu);
    if !tm.stream.is_null() {
        gobject::g_object_unref(tm.stream.cast());
    }
}

type ClickHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

unsafe fn connect_clicked(item: *mut Widget, handler: ClickHandler, data: *mut c_void) {
    gobject::g_signal_connect_data(item.cast(), c"clicked".as_ptr(),
                                   Some(std::mem::transmute::<ClickHandler, unsafe extern "C" fn()>(handler)), data,
                                   None, 0);
}

unsafe extern "C" fn on_item_clicked(item: *mut gtk::GtkButton, data: *mut c_void) {
    let tm = &*(data as *const TrackMenu);
    let kind = gobject::g_object_get_data(item.cast(), KIND_KEY.as_ptr()) as isize as c_int;
    let index = gobject::g_object_get_data(item.cast(), INDEX_KEY.as_ptr()) as isize as c_int;
    gtk::gtk_menu_button_popdown(tm.buttons[kind as usize].cast());
    media_player_set_track(tm.stream, kind, index);
}

unsafe fn add_item(tm: *mut TrackMenu, bx: *mut Widget, kind: c_int, index: c_int, label: *const c_char,
                   current: c_int) {
    let item = gtk::gtk_button_new_with_label(label);
    gtk::gtk_widget_add_css_class(item, c"flat".as_ptr());
    if index == current {
        gtk::gtk_widget_add_css_class(item, c"menu-item-current".as_ptr());
    }
    let text = gtk::gtk_button_get_child(item.cast());
    if !text.is_null() && gobject::g_type_check_instance_is_a(text.cast(), gtk::gtk_label_get_type()) != FALSE {
        gtk::gtk_label_set_xalign(text.cast(), 0.0);
    }
    gobject::g_object_set_data(item.cast(), KIND_KEY.as_ptr(), kind as isize as *mut c_void);
    gobject::g_object_set_data(item.cast(), INDEX_KEY.as_ptr(), index as isize as *mut c_void);
    connect_clicked(item, on_item_clicked, tm.cast());
    gtk::gtk_box_append(bx.cast(), item);
}

unsafe fn refresh_kind(tm: *mut TrackMenu, kind: c_int) {
    let button = (*tm).buttons[kind as usize];
    let labels = media_player_track_labels((*tm).stream, kind);
    let n = if labels.is_null() { 0 } else { gl::g_strv_length(labels) };
    let audio = kind == MEDIA_TRACK_AUDIO;
    gtk::gtk_widget_set_visible(button, if audio { n >= 2 } else { n >= 1 } as gl::gboolean);
    if n == 0 {
        gl::g_strfreev(labels);
        return;
    }
    let current = media_player_get_track((*tm).stream, kind);
    let name: *const c_char = if current >= 0 && (current as c_uint) < n {
        *labels.add(current as usize)
    } else if audio {
        c"-".as_ptr()
    } else {
        c"Off".as_ptr()
    };
    let what: *const c_char = if audio { c"Audio".as_ptr() } else { c"Subtitles".as_ptr() };
    let text = gl::g_strdup_printf(c"%s: %s".as_ptr(), what, name);
    gtk::gtk_menu_button_set_label(button.cast(), text);
    gl::g_free(text.cast());

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 1);
    if !audio {
        add_item(tm, bx, kind, -1, c"Off".as_ptr(), current);
    }
    for i in 0..n {
        add_item(tm, bx, kind, i as c_int, *labels.add(i as usize), current);
    }
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_max_content_height(scroll.cast(), 320);
    gtk::gtk_scrolled_window_set_propagate_natural_height(scroll.cast(), TRUE);
    gtk::gtk_scrolled_window_set_propagate_natural_width(scroll.cast(), TRUE);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), bx);
    gtk::gtk_popover_set_child(gtk::gtk_menu_button_get_popover(button.cast()).cast(), scroll);
    gl::g_strfreev(labels);
}

unsafe extern "C" fn on_tracks_changed(_stream: *mut gtk::GtkMediaStream, data: *mut c_void) {
    let tm = gobject::g_object_get_data(data.cast(), MENU_KEY.as_ptr()) as *mut TrackMenu;
    if tm.is_null() {
        return;
    }
    refresh_kind(tm, MEDIA_TRACK_AUDIO);
    refresh_kind(tm, MEDIA_TRACK_SUBTITLE);
}

unsafe fn kind_button_new(tooltip: *const c_char) -> *mut Widget {
    let button = gtk::gtk_menu_button_new();
    gtk::gtk_menu_button_set_has_frame(button.cast(), FALSE);
    gtk::gtk_menu_button_set_always_show_arrow(button.cast(), TRUE);
    gtk::gtk_widget_set_tooltip_text(button, tooltip);
    let popover = gtk::gtk_popover_new();
    gtk::gtk_popover_set_has_arrow(popover.cast(), FALSE);
    gtk::gtk_menu_button_set_popover(button.cast(), popover.cast());
    gtk::gtk_widget_set_visible(button, FALSE);
    button
}

/// The "Audio: English" and "Subtitles: Off" buttons of a video player.
/// key_hints: the tooltips name the keys of the Video tab (a, s).
///
/// # Safety
/// A media stream (media_player.h).
#[no_mangle]
pub unsafe extern "C" fn track_menu_new(stream: *mut gtk::GtkMediaStream, key_hints: gl::gboolean) -> *mut Widget {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 4);
    gtk::gtk_widget_add_css_class(bx, c"track-menu".as_ptr());
    let hints = key_hints != FALSE;
    let audio = kind_button_new(if hints { tr_static("Audio Track (a)") } else { tr_static("Audio Track") });
    let subtitles = kind_button_new(if hints { tr_static("Subtitles (s)") } else { tr_static("Subtitles") });
    let tm = Box::into_raw(Box::new(TrackMenu { stream: gobject::g_object_ref(stream.cast()).cast(),
                                                buttons: [null_mut(); 2] }));
    (*tm).buttons[MEDIA_TRACK_AUDIO as usize] = audio;
    (*tm).buttons[MEDIA_TRACK_SUBTITLE as usize] = subtitles;
    gtk::gtk_box_append(bx.cast(), audio);
    gtk::gtk_box_append(bx.cast(), subtitles);
    gobject::g_object_set_data_full(bx.cast(), MENU_KEY.as_ptr(), tm.cast(), Some(track_menu_free));
    type Changed = unsafe extern "C" fn(*mut gtk::GtkMediaStream, *mut c_void);
    media_player_connect_tracks_changed(stream,
                                        Some(std::mem::transmute::<Changed, unsafe extern "C" fn()>(
                                            on_tracks_changed)),
                                        bx.cast());
    on_tracks_changed(stream, bx.cast());
    bx
}
