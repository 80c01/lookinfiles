//! Date picker popover of the Deep Search form (search/deep_search_date.rs):
//! a GtkCalendar popover next to a date entry; picking a day writes
//! YYYY-MM-DD into the entry, and the button below clears it.

use crate::gettext::tr;
use crate::search::deep_query::deep_query_parse_date;
use crate::theme::icons::{icon_button_set_content, icon_image_new};
use gtk4::glib;
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

/// The calendar's state
#[derive(Default)]
struct Cal {
    shown: Cell<i32>, // year * 12 + month shown
    sync: Cell<bool>, // set while the code moves it
}

/// gtk_calendar_set_day/year/month of GTK 4.14 (the C took them when built
/// with 4.14 or later; the build only asks for 4.12: their properties, in
/// the GTK the program runs with), else gtk_calendar_select_day()
fn calendar_show_date(cal: &gtk4::Calendar, t: &glib::DateTime) {
    if gtk4::major_version() > 4 || gtk4::minor_version() >= 14 {
        cal.set_property("day", 1); // a valid day in any month while it changes
        cal.set_property("year", t.year());
        cal.set_property("month", t.month() - 1);
        cal.set_property("day", t.day_of_month());
    } else {
        cal.select_day(t);
    }
}

fn shown_month(cal: &gtk4::Calendar) -> i32 {
    let t = cal.date();
    t.year() * 12 + t.month()
}

/// The popover opens on the date of the field, else today
fn on_calendar_shown(cal: &gtk4::Calendar, state: &Cal, entry: &gtk4::Editable) {
    let Ok(now) = glib::DateTime::now_local() else { return };
    let when = deep_query_parse_date(entry.text().as_bytes(), &now, false).unwrap_or(0);
    let t = if when > 0 { glib::DateTime::from_unix_local(when).ok() } else { None };
    state.sync.set(true);
    calendar_show_date(cal, t.as_ref().unwrap_or(&now));
    state.sync.set(false);
    state.shown.set(shown_month(cal));
}

/// A day of the month shown was clicked (a day of the month before or after
/// moves to that month: then only the month shown is kept)
fn on_calendar_day(cal: &gtk4::Calendar, state: &Cal, entry: &gtk4::Editable, button: &gtk4::MenuButton) {
    if state.sync.get() {
        return;
    }
    let month = shown_month(cal);
    if month != state.shown.get() {
        state.shown.set(month);
        return;
    }
    let text = cal.date().format("%Y-%m-%d").unwrap_or_default();
    entry.set_text(&text);
    button.popdown();
}

/// A button opening a calendar for entry
pub fn deep_search_calendar_button(entry: &impl IsA<gtk4::Editable>) -> gtk4::MenuButton {
    let entry = entry.upcast_ref::<gtk4::Editable>();
    let button = gtk4::MenuButton::new();
    // SAFETY: a C string; a new widget, floating
    let image: gtk4::Widget = unsafe { from_glib_none(icon_image_new(c"x-office-calendar".as_ptr())) };
    button.set_child(Some(&image));
    button.set_has_frame(false);
    button.set_focus_on_click(false);
    button.set_tooltip_text(Some(&tr("Pick a Day").to_string_lossy()));
    let cal = gtk4::Calendar::new();
    let state = Rc::new(Cal::default());
    cal.connect_day_selected(glib::clone!(#[strong] state, #[weak] entry, #[weak] button, move |cal| {
        on_calendar_day(cal, &state, &entry, &button);
    }));
    // The arrows moved to another month or year
    let moved = glib::clone!(#[strong] state, move |cal: &gtk4::Calendar| state.shown.set(shown_month(cal)));
    cal.connect_prev_month(moved.clone());
    cal.connect_next_month(moved.clone());
    cal.connect_prev_year(moved.clone());
    cal.connect_next_year(moved);
    let clear = gtk4::Button::new();
    let tip = tr("Clear the Date");
    // SAFETY: a button; C strings
    unsafe { icon_button_set_content(clear.upcast_ref::<gtk4::Widget>().to_glib_none().0, c"edit-clear".as_ptr(), tip.as_ptr()) };
    clear.set_halign(gtk4::Align::End);
    // Clear: no date in the field
    clear.connect_clicked(glib::clone!(#[weak] entry, #[weak] button, move |_| {
        entry.set_text("");
        button.popdown();
    }));
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    bx.append(&cal);
    bx.append(&clear);
    let popover = gtk4::Popover::new();
    popover.set_child(Some(&bx));
    popover.connect_show(glib::clone!(#[weak] cal, #[weak] entry, move |_| on_calendar_shown(&cal, &state, &entry)));
    button.set_popover(Some(&popover));
    button
}
