//! A game tab on an application of its own, as the C tests of the arcade
//! games (game_pacman, game_fighter, game_tetris, game_space) each built
//! it: the tab in a window, its header's score and status labels, the key
//! controller of its drawing area, the game's timer held (fired by
//! fire()), AppEvent::CloseTab counted. The card and chess games use
//! the counter, the keys, the render and the label helpers on a world of
//! their own.

use super::gui;
use gtk4::prelude::*;
use gtk4::{glib, Button, EventControllerKey, Label, Widget, Window};
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::App;
use lookin::games::game_rand::game_srand;
use std::cell::Cell;
use std::ffi::{c_int, c_uint};
use std::rc::Rc;
use std::time::Duration;

pub use super::app::spin;

thread_local! {
    static CLOSED: Cell<i32> = const { Cell::new(0) };
}

/// The AppEvent::CloseTab handler counting closed()
pub fn on_close(_app: App) {
    CLOSED.set(CLOSED.get() + 1);
}

/// The tabs closed by AppEvent::CloseTab (`closed` of the C tests)
pub fn closed() -> i32 {
    CLOSED.get()
}

pub fn set_closed(n: i32) {
    CLOSED.set(n);
}

pub struct World {
    pub app: App,
    pub win: Window,
    pub tab: Widget,
    pub area: Widget,
    pub score: Widget,
    pub status: Widget,
    pub keys: EventControllerKey,
    pub timer: Rc<glib::Source>,
}

/// The widget of a game tab that takes the focus
#[track_caller]
pub fn focus_of(tab: &Widget) -> Widget {
    lookin::widgets::focus_route::page_focus(tab).expect("a widget taking the focus")
}

/// When source is dispatched next: 0 at once, -1 never
fn set_ready_time(source: &glib::Source, time: i64) {
    use glib::translate::ToGlibPtr;
    // SAFETY: a live source (glib-rs has no such call)
    unsafe { glib::ffi::g_source_set_ready_time(source.to_glib_none().0, time) };
}

/// The tab of create in a window, its timer held
pub fn world_init(create: impl FnOnce(App) -> Widget) -> World {
    let app = super::app::app_new();
    app_events_subscribe(app, AppEvent::CloseTab, Some(on_close));
    game_srand(7);
    let tab = create(app);
    let area = focus_of(&tab);
    let score = gui::child(gui::first(&tab), 1);
    let status = gui::next(&score);
    let keys = gui::controller(&area);
    // The game's timer, held: fired by fire()
    let timer = lookin::gtk_glue::rust_data::<_, glib::Source>(&tab, "game-timer").expect("the timer");
    set_ready_time(&timer, -1);
    tab.set_size_request(600, 500);
    let win = gui::window(&tab);
    World { app, win, tab, area, score, status, keys, timer }
}

pub fn world_free(w: &World) {
    w.win.destroy();
    spin(30);
    app_events_free(w.app);
}

/// The timer fired n times
pub fn fire(w: &World, n: i32) {
    for _ in 0..n {
        set_ready_time(&w.timer, 0);
        super::wait_for(Duration::from_secs(2), || w.timer.ready_time() != 0);
        set_ready_time(&w.timer, -1);
    }
}

pub fn press(w: &World, keyval: c_int, state: c_uint) -> bool {
    gui::key_to(&w.keys, keyval, state)
}

/// (key-released has no return value)
pub fn release(w: &World, keyval: c_int, state: c_uint) {
    let state = gtk4::gdk::ModifierType::from_bits_truncate(state);
    w.keys.emit_by_name::<()>("key-released", &[&(keyval as c_uint), &0u32, &state]);
}

/// The focus of the window is on the board
pub fn board_focused(w: &World) -> bool {
    gtk4::prelude::GtkWindowExt::focus(&w.win).as_ref() == Some(&w.area)
}

/// What the drawing area draws, as a checksum
pub fn render(area: &Widget) -> String {
    super::wait_for(Duration::from_secs(2), || area.width() > 0);
    let mut surface = gui::draw(area);
    let bytes = surface.data().expect("surface data");
    glib::compute_checksum_for_data(glib::ChecksumType::Md5, &bytes[..]).expect("a checksum").into()
}

/// The text of a label
pub fn label(w: &Widget) -> String {
    gui::to::<Label>(w).text().into()
}

/// The markup of a label
pub fn markup(w: &Widget) -> String {
    let label = gui::to::<Label>(w);
    assert!(label.uses_markup());
    label.label().into()
}

/// The label of a button
pub fn button_label(w: &Widget) -> String {
    gui::to::<Button>(w).label().expect("a label").into()
}
