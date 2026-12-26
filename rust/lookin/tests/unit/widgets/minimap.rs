//! minimap (minimap.rs and minimap_render.rs): shown while the text is
//! taller than the view (the view's scrollbar given to it then, back when
//! hidden), turned off one by one and all at once (the ones made next too),
//! the extra condition, the preview's minimap only on the Preview page; a
//! press below the slider and the wheel scrolling the view; the render
//! drawing the text and following it. Needs a display: skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{controller, draw, press, release, visible, window};
use crate::support::{wait_for, Suite};
use gtk4::prelude::*;
use lookin::widgets::minimap::*;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "minimap",
    display: true,
    cases: &[
        ("shown", shown),
        ("enabled", enabled),
        ("viewer", viewer),
        ("scrolling", scrolling),
        ("render", render_case),
    ],
    ..Suite::BASE
};

struct World {
    win: gtk4::Window,
    view: gtk4::TextView,
    sw: gtk4::ScrolledWindow,
    minimap: gtk4::Widget,
}

/// The minimap shows or hides once the text is laid out, later under load
/// (make check): wait up to 5 s for the expected state
fn visible_soon(m: &gtk4::Widget, want: bool) -> bool {
    wait_for(Duration::from_secs(5), || visible(m) == want);
    visible(m)
}

fn set_lines(w: &World, n: i32) {
    let text: String = (0..n).map(|i| format!("line {i} of the text, some words\n")).collect();
    w.view.buffer().set_text(&text);
    spin(300);
}

/// The view in its scrolled window, in a row
fn view_row() -> (gtk4::TextView, gtk4::ScrolledWindow, gtk4::Box) {
    let view = gtk4::TextView::new();
    let sw = gtk4::ScrolledWindow::new();
    sw.set_child(Some(&view));
    sw.set_hexpand(true);
    sw.set_size_request(300, 200);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    row.append(&sw);
    (view, sw, row)
}

fn world() -> World {
    let (view, sw, row) = view_row();
    let minimap = new_for_view(&view, "test").upcast();
    row.append(&minimap);
    let win = window(&row);
    spin(100);
    World { win, view, sw, minimap }
}

fn world_free(w: World) {
    w.win.destroy();
    spin(50);
}

fn vpolicy(w: &World) -> gtk4::PolicyType {
    w.sw.policy().1
}

fn value(w: &World) -> f64 {
    w.sw.vadjustment().value()
}

fn shown() {
    if no_display() {
        return;
    }
    let w = world();
    assert!(!visible_soon(&w.minimap, false));
    set_lines(&w, 300);
    assert!(visible_soon(&w.minimap, true));
    assert_eq!(vpolicy(&w), gtk4::PolicyType::External);
    set_lines(&w, 2);
    assert!(!visible_soon(&w.minimap, false));
    assert_eq!(vpolicy(&w), gtk4::PolicyType::Automatic);
    world_free(w);
}

fn enabled() {
    if no_display() {
        return;
    }
    let w = world();
    set_lines(&w, 300);
    assert!(view_enabled(&w.minimap));
    set_view_enabled(&w.minimap, false);
    spin(50);
    assert!(!visible_soon(&w.minimap, false));
    assert_eq!(vpolicy(&w), gtk4::PolicyType::Automatic);
    set_view_enabled(&w.minimap, true);
    spin(100);
    assert!(visible_soon(&w.minimap, true));
    // All of them, and the next ones
    minimap_set_enabled(false);
    spin(50);
    assert!(!visible_soon(&w.minimap, false));
    let view = gtk4::TextView::new();
    let next = new_for_view(&view, "next");
    assert!(!view_enabled(&next));
    minimap_set_enabled(true);
    spin(100);
    assert!(visible_soon(&w.minimap, true));
    // The extra condition
    let allowed = std::rc::Rc::new(std::cell::Cell::new(false));
    let seen = allowed.clone();
    set_shown_if(&w.minimap, Some(std::rc::Rc::new(move || seen.get())));
    update_visibility(&w.minimap);
    spin(100);
    assert!(!visible_soon(&w.minimap, false));
    allowed.set(true);
    update_visibility(&w.minimap);
    spin(100);
    assert!(visible_soon(&w.minimap, true));
    // Another widget is refused quietly
    assert!(!view_enabled(&w.view));
    update_visibility(&w.view);
    world_free(w);
}

fn viewer() {
    if no_display() {
        return;
    }
    let app = crate::support::app::app_new();
    assert!(!app.preview.minimap_is_hidden());
    app.preview.minimap_update_visibility(); // before it exists: nothing
    let (view, sw, row) = view_row();
    app.preview.text_view.set(Some(&view));
    let nb = gtk4::Notebook::new();
    nb.append_page(&row, Some(&gtk4::Label::new(Some("Preview"))));
    nb.append_page(&gtk4::Label::new(Some("other")), Some(&gtk4::Label::new(Some("Git"))));
    app.frame.notebook.set(Some(&nb));
    let minimap = minimap_viewer_new(app);
    assert!(app.preview.minimap.get().as_ref() == Some(&minimap));
    row.append(&minimap);
    let w = World { win: window(&nb), view, sw, minimap };
    set_lines(&w, 300);
    assert!(visible_soon(&w.minimap, true));
    assert!(!app.preview.minimap_is_hidden());
    // Another page: hidden
    nb.set_current_page(Some(1));
    app.preview.minimap_update_visibility();
    spin(100);
    assert!(!visible_soon(&w.minimap, false));
    assert!(app.preview.minimap_is_hidden());
    nb.set_current_page(Some(0));
    app.preview.minimap_update_visibility();
    spin(100);
    assert!(visible_soon(&w.minimap, true));
    // Turned off: not "hidden" (it would not show)
    app.preview.minimap_set_enabled(false);
    spin(50);
    assert!(!app.preview.minimap_enabled());
    assert!(!app.preview.minimap_is_hidden());
    app.preview.minimap_set_enabled(true);
    app.preview.minimap_cache_clear();
    invalidate(&app.preview.minimap.get().unwrap());
    spin(100);
    assert!(visible_soon(&w.minimap, true));
    w.win.destroy();
    spin(50);
}

fn scrolling() {
    if no_display() {
        return;
    }
    let w = world();
    set_lines(&w, 1000);
    assert_eq!(value(&w), 0.0);
    // A press near the bottom: the view centred on what is there
    let click = controller::<gtk4::GestureClick>(&w.minimap);
    let wheel = controller::<gtk4::EventControllerScroll>(&w.minimap);
    // Under load (make check) the layout and the scroll come late: poll
    wait_for(Duration::from_secs(5), || w.minimap.height() > 0);
    let y = w.minimap.height() as f64 - 5.0;
    press(&click, 1, 10.0, y);
    release(&click, 1, 10.0, y);
    spin(30);
    wait_for(Duration::from_secs(5), || value(&w) > 0.0);
    let pressed = value(&w);
    assert!(pressed > 0.0);
    // The wheel: up scrolls back
    let scroll = |dy: f64| wheel.emit_by_name::<bool>("scroll", &[&0.0f64, &dy]);
    assert!(scroll(-1.0));
    assert!(value(&w) < pressed);
    assert!(!scroll(0.0));
    world_free(w);
}

/// What w draws now, as a checksum
fn render(w: &gtk4::Widget) -> String {
    let mut surface = draw(w);
    let bytes = surface.data().expect("surface data");
    glib::compute_checksum_for_data(glib::ChecksumType::Md5, &bytes[..]).expect("a checksum").into()
}

fn render_case() {
    if no_display() {
        return;
    }
    let w = world();
    set_lines(&w, 300);
    let first = render(&w.minimap);
    // The same text: the same render
    let again = render(&w.minimap);
    assert_eq!(first, again);
    // Scrolled: the slider moves
    w.sw.vadjustment().set_value(2000.0);
    spin(100);
    let scrolled = render(&w.minimap);
    assert_ne!(first, scrolled);
    // A tag coloured: the render follows
    let b = w.view.buffer();
    let tag = gtk4::TextTag::new(None);
    b.tag_table().add(&tag);
    tag.set_paragraph_background(Some("#ff0000")); // in the table: told to the minimap
    b.apply_tag(&tag, &b.start_iter(), &b.end_iter());
    spin(300);
    let coloured = render(&w.minimap);
    assert_ne!(scrolled, coloured);
    world_free(w);
}
