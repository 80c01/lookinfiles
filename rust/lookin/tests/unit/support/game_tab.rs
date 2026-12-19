//! A game tab on an application of its own, as the C tests of the arcade
//! games (game_pacman, game_fighter, game_tetris, game_space) each built
//! it: the tab in a window, its header's score and status labels, the key
//! controller of its drawing area, the game's timer held (fired by
//! fire()), APP_EVENT_CLOSE_TAB counted. The card and chess games use
//! the counter, the keys, the render and the label helpers on a world of
//! their own.

use super::display;
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkEventController, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_CLOSE_TAB};
use lookin::core::app_types::AppData;
use std::cell::Cell;
use std::ffi::{c_int, c_uint, CStr};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

thread_local! {
    static CLOSED: Cell<i32> = const { Cell::new(0) };
}

/// The APP_EVENT_CLOSE_TAB handler counting closed()
pub extern "C" fn on_close(_app: *mut AppData) {
    CLOSED.set(CLOSED.get() + 1);
}

/// The tabs closed by APP_EVENT_CLOSE_TAB (`closed` of the C tests)
pub fn closed() -> i32 {
    CLOSED.get()
}

pub fn set_closed(n: i32) {
    CLOSED.set(n);
}

pub struct World {
    pub app: *mut AppData,
    pub win: *mut GtkWidget,
    pub tab: *mut GtkWidget,
    pub area: *mut GtkWidget,
    pub score: *mut GtkWidget,
    pub status: *mut GtkWidget,
    pub keys: *mut GtkEventController,
    pub timer: *mut gffi::GSource,
}

pub fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !super::iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// world_init(): the tab of create (its game data under data_key)
pub fn world_init(create: unsafe extern "C" fn(*mut AppData) -> *mut GtkWidget, data_key: &CStr) -> World {
    // SAFETY: the game's constructor, given a zeroed AppData
    world_init_safe(|app| unsafe { create(app) }, data_key)
}

/// world_init() of a safe constructor
pub fn world_init_safe(create: impl FnOnce(*mut AppData) -> *mut GtkWidget, data_key: &CStr) -> World {
    // SAFETY: a zeroed AppData (as g_new0); GTK initialized; the tab's
    // widgets and its timer
    unsafe {
        let app = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        app_events_subscribe(app, APP_EVENT_CLOSE_TAB, Some(on_close));
        libc::srand(7);
        let tab = create(app);
        let area = gobject::g_object_get_data(tab.cast(), c"game-focus-widget".as_ptr()).cast::<GtkWidget>();
        let header = g::gtk_widget_get_first_child(tab);
        let score = g::gtk_widget_get_next_sibling(g::gtk_widget_get_first_child(header));
        let status = g::gtk_widget_get_next_sibling(score);
        let mut keys = null_mut();
        let list = g::gtk_widget_observe_controllers(area);
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i).cast::<GtkEventController>();
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                keys = c;
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
        // The game's timer, held: fired by fire(); its id under
        // "game-timer", else the game data its user data
        let id = gobject::g_object_get_data(tab.cast(), c"game-timer".as_ptr()) as usize as u32;
        let timer = if id != 0 {
            gffi::g_main_context_find_source_by_id(null_mut(), id)
        } else {
            gffi::g_main_context_find_source_by_user_data(null_mut(), gobject::g_object_get_data(tab.cast(), data_key.as_ptr()))
        };
        assert!(!timer.is_null());
        gffi::g_source_set_ready_time(timer, -1);
        g::gtk_widget_set_size_request(tab, 600, 500);
        let win = display::window(tab);
        World { app, win, tab, area, score, status, keys, timer }
    }
}

pub fn world_free(w: &World) {
    // SAFETY: the world's window and AppData, not used after
    unsafe {
        g::gtk_window_destroy(w.win.cast());
        spin(30);
        app_events_free(w.app);
        gffi::g_free(w.app.cast());
    }
}

/// The timer fired n times
pub fn fire(w: &World, n: i32) {
    for _ in 0..n {
        // SAFETY: the game's timer, alive while the tab is
        unsafe {
            gffi::g_source_set_ready_time(w.timer, 0);
            let end = Instant::now() + Duration::from_secs(2);
            while gffi::g_source_get_ready_time(w.timer) == 0 && Instant::now() < end {
                super::iterate(false);
            }
            gffi::g_source_set_ready_time(w.timer, -1);
        }
    }
}

pub fn press(w: &World, keyval: c_int, state: c_uint) -> bool {
    key_press(w.keys, keyval, state)
}

/// key-pressed sent to keys: whether it was handled
pub fn key_press(keys: *mut GtkEventController, keyval: c_int, state: c_uint) -> bool {
    let mut done: gffi::gboolean = 0;
    // SAFETY: a key controller; key-pressed (guint, guint, GdkModifierType)
    // returns a gboolean
    unsafe { gobject::g_signal_emit_by_name(keys.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, state, &mut done) };
    done != 0
}

/// (key-released has no return value)
pub fn release(w: &World, keyval: c_int, state: c_uint) {
    // SAFETY: the area's key controller; key-released (guint, guint,
    // GdkModifierType)
    unsafe { gobject::g_signal_emit_by_name(w.keys.cast(), c"key-released".as_ptr(), keyval as c_uint, 0 as c_uint, state) };
}

/// What the drawing area draws, as a checksum
pub fn render(area: *mut GtkWidget) -> String {
    // SAFETY: a mapped widget; the snapshot objects freed here
    unsafe {
        let end = Instant::now() + Duration::from_secs(2);
        while g::gtk_widget_get_width(area) <= 0 && Instant::now() < end {
            super::iterate(false);
        }
        let (width, height) = (g::gtk_widget_get_width(area), g::gtk_widget_get_height(area));
        let mut surface = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, width, height).expect("surface");
        let snapshot = g::gtk_snapshot_new();
        let paintable = g::gtk_widget_paintable_new(area);
        gdk::gdk_paintable_snapshot(paintable.cast(), snapshot.cast(), width as f64, height as f64);
        let node = g::gtk_snapshot_free_to_node(snapshot);
        if !node.is_null() {
            let cr = gtk4::cairo::Context::new(&surface).expect("cairo context");
            gtk4::gsk::ffi::gsk_render_node_draw(node, cr.to_raw_none());
            drop(cr);
            gtk4::gsk::ffi::gsk_render_node_unref(node);
        }
        surface.flush();
        let stride = surface.stride() as usize;
        let sum = {
            let data = surface.data().expect("surface data");
            let bytes = &data[..stride * height as usize];
            super::owned(gffi::g_compute_checksum_for_data(gffi::G_CHECKSUM_MD5, bytes.as_ptr(), bytes.len())).unwrap()
        };
        gobject::g_object_unref(paintable.cast());
        sum
    }
}

/// The text of a label
pub fn label(w: *mut GtkWidget) -> &'static str {
    // SAFETY: a live label
    unsafe { super::borrowed(g::gtk_label_get_text(w.cast())) }.unwrap()
}

/// The markup of a label
pub fn markup(w: *mut GtkWidget) -> &'static str {
    // SAFETY: a live label
    unsafe { super::borrowed(g::gtk_label_get_label(w.cast())) }.unwrap()
}

/// The label of a button
pub fn button_label(w: *mut GtkWidget) -> &'static str {
    // SAFETY: a live button
    unsafe { super::borrowed(g::gtk_button_get_label(w.cast())) }.unwrap()
}
