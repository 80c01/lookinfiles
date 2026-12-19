//! Unit tests of deep_search_date (rust/lookin/src/search/deep_search_date.rs):
//! the calendar button (icon, tooltip, popover with a calendar and a clear
//! button); shown, the calendar goes to the entry's date, else today; a day
//! of the month shown written as YYYY-MM-DD and the popover closed; a day
//! of another month only moves the calendar; the arrows; Clear empties the
//! entry. Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, owned, setenv, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::search::deep_search_date::deep_search_calendar_button;
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use std::ffi::c_int;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "deep_search_date",
    display: true,
    cases: &[
        ("build", build),
        ("shown_on_date", shown_on_date),
        ("today", today),
        ("other_month", other_month),
        ("arrows", arrows),
        ("clear", clear),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

type W = *mut g::GtkWidget;

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn is_a(w: W, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn has_text(w: W, text: &str) -> bool {
    // SAFETY: a live widget and its children
    unsafe {
        if is_a(w, g::gtk_label_get_type()) && borrowed(g::gtk_label_get_text(w.cast())) == Some(text) {
            return true;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            if has_text(c, text) {
                return true;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    false
}

struct World {
    win: W,
    entry: W,
    button: W,
    popover: *mut g::GtkPopover,
    cal: *mut g::GtkCalendar,
    clear: W,
}

fn world_new(text: &str) -> World {
    let t = cstr(text);
    // SAFETY: GTK is started; new widgets owned by the window
    unsafe {
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        let entry = g::gtk_entry_new();
        g::gtk_editable_set_text(entry.cast(), t.as_ptr());
        g::gtk_box_append(bx.cast(), entry); // owned by the box before Rust refs it
        let b = deep_search_calendar_button(&from_glib_none::<_, gtk4::Entry>(entry.cast::<g::GtkEntry>()));
        let button: W = b.upcast_ref::<gtk4::Widget>().to_glib_none().0;
        g::gtk_box_append(bx.cast(), button);
        let win = window(bx);
        let popover = g::gtk_menu_button_get_popover(button.cast());
        let inner = g::gtk_popover_get_child(popover);
        let cal = g::gtk_widget_get_first_child(inner).cast();
        let clear = g::gtk_widget_get_last_child(inner);
        World { win, entry, button, popover, cal, clear }
    }
}

fn world_free(w: World) {
    // SAFETY: the world's widgets
    unsafe { g::gtk_menu_button_popdown(w.button.cast()) };
    spin(30);
    // SAFETY: as above
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(30);
}

fn cal_date(cal: *mut g::GtkCalendar) -> String {
    // SAFETY: a live calendar; the date released here
    unsafe {
        let t = g::gtk_calendar_get_date(cal);
        let s = owned(glib::g_date_time_format(t, c"%Y-%m-%d".as_ptr())).unwrap();
        glib::g_date_time_unref(t);
        s
    }
}

fn pick(cal: *mut g::GtkCalendar, y: c_int, m: c_int, d: c_int) {
    // SAFETY: a live calendar; the date released here
    unsafe {
        let t = glib::g_date_time_new_local(y, m, d, 0, 0, 0.0);
        g::gtk_calendar_select_day(cal, t);
        glib::g_date_time_unref(t);
    }
}

fn text(w: &World) -> String {
    // SAFETY: a live entry
    unsafe { borrowed(g::gtk_editable_get_text(w.entry.cast())).unwrap().to_owned() }
}

fn set_text(w: &World, text: &str) {
    let t = cstr(text);
    // SAFETY: a live entry
    unsafe { g::gtk_editable_set_text(w.entry.cast(), t.as_ptr()) };
}

fn popup(w: &World) {
    // SAFETY: a live menu button
    unsafe { g::gtk_menu_button_popup(w.button.cast()) };
}

fn popover_visible(w: &World) -> bool {
    // SAFETY: a live popover
    unsafe { g::gtk_widget_get_visible(w.popover.cast()) != 0 }
}

fn build() {
    if no_display() {
        return;
    }
    let w = world_new("");
    // SAFETY: a plain GType getter
    assert!(is_a(w.button, unsafe { g::gtk_menu_button_get_type() }));
    // SAFETY: the world's widgets
    unsafe {
        assert_eq!(borrowed(g::gtk_widget_get_tooltip_text(w.button)), Some("Pick a Day"));
        assert_eq!(g::gtk_menu_button_get_has_frame(w.button.cast()), 0);
        assert_eq!(g::gtk_widget_get_focus_on_click(w.button), 0);
        assert!(is_a(w.cal.cast(), g::gtk_calendar_get_type()));
        assert!(is_a(w.clear, g::gtk_button_get_type()));
        assert_eq!(g::gtk_widget_get_halign(w.clear), g::GTK_ALIGN_END);
    }
    assert!(has_text(w.clear, "Clear the Date"));
    world_free(w);
}

fn shown_on_date() {
    if no_display() {
        return;
    }
    let w = world_new("2021-07-04");
    popup(&w);
    spin(30);
    assert!(popover_visible(&w));
    assert_eq!(cal_date(w.cal), "2021-07-04");
    // Shown on the date: the entry unchanged
    assert_eq!(text(&w), "2021-07-04");
    // A day of that month: written, the popover closed
    pick(w.cal, 2021, 7, 19);
    spin(30);
    assert_eq!(text(&w), "2021-07-19");
    assert!(!popover_visible(&w));
    world_free(w);
}

fn today() {
    if no_display() {
        return;
    }
    // Shown on a date first, so that the calendar is elsewhere
    let w = world_new("2021-07-04");
    popup(&w);
    spin(30);
    // SAFETY: a live menu button
    unsafe { g::gtk_menu_button_popdown(w.button.cast()) };
    spin(30);
    set_text(&w, "not a date");
    // SAFETY: a new date, released here
    let today = unsafe {
        let now = glib::g_date_time_new_now_local();
        let s = owned(glib::g_date_time_format(now, c"%Y-%m-%d".as_ptr())).unwrap();
        glib::g_date_time_unref(now);
        s
    };
    popup(&w);
    spin(30);
    assert_eq!(cal_date(w.cal), today);
    assert_eq!(text(&w), "not a date");
    world_free(w);
}

fn other_month() {
    if no_display() {
        return;
    }
    let w = world_new("2020-02-10");
    popup(&w);
    spin(30);
    // A day of the next month (clicked in the grid): the calendar moves, nothing written
    pick(w.cal, 2020, 3, 2);
    spin(30);
    assert_eq!(text(&w), "2020-02-10");
    assert!(popover_visible(&w));
    // Then a day of that month: written
    pick(w.cal, 2020, 3, 5);
    spin(30);
    assert_eq!(text(&w), "2020-03-05");
    assert!(!popover_visible(&w));
    world_free(w);
}

fn collect_buttons(w: W, out: &mut Vec<W>) {
    // SAFETY: a live widget and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            if is_a(c, g::gtk_button_get_type()) {
                out.push(c);
            } else {
                collect_buttons(c, out);
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

fn click(b: W) {
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(b.cast(), c"clicked".as_ptr()) };
}

fn arrows() {
    if no_display() {
        return;
    }
    let w = world_new("2022-05-10");
    popup(&w);
    spin(30);
    let mut arrows = Vec::new();
    collect_buttons(w.cal.cast(), &mut arrows);
    assert_eq!(arrows.len(), 4);
    // Each arrow moves the calendar, nothing written
    for &a in &arrows {
        let before = cal_date(w.cal);
        click(a);
        let after = cal_date(w.cal);
        assert_ne!(before, after);
        assert_eq!(text(&w), "2022-05-10");
    }
    // An arrow, then a day of the month it moved to: written
    click(*arrows.last().unwrap());
    // SAFETY: a live calendar; the date released here
    let (y, m) = unsafe {
        let t = g::gtk_calendar_get_date(w.cal);
        let ym = (glib::g_date_time_get_year(t), glib::g_date_time_get_month(t));
        glib::g_date_time_unref(t);
        ym
    };
    pick(w.cal, y, m, 3);
    spin(20);
    assert_eq!(text(&w), format!("{y:04}-{m:02}-03"));
    world_free(w);
}

fn clear() {
    if no_display() {
        return;
    }
    let w = world_new("2024-01-31");
    popup(&w);
    spin(30);
    click(w.clear);
    spin(30);
    assert_eq!(text(&w), "");
    assert!(!popover_visible(&w));
    world_free(w);
}
