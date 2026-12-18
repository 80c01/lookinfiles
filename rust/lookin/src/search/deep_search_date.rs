//! Date picker popover of the Deep Search form (search/deep_search_date.rs):
//! a GtkCalendar popover next to a date entry; picking a day writes
//! YYYY-MM-DD into the entry, and the button below clears it.
//!
//! Written on the C API of GTK, as the C was.

use crate::gettext::tr_static;
use crate::search::deep_query::deep_query_parse_date;
use crate::theme::icons::{icon_button_set_content, icon_image_new};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_int, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;

const CAL_ENTRY_KEY: &CStr = c"lookin-deep-search-date-entry";
const CAL_SHOWN_KEY: &CStr = c"lookin-deep-search-date-shown"; // year * 12 + month shown
const CAL_SYNC_KEY: &CStr = c"lookin-deep-search-date-sync"; // set while the code moves it

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn get_data(object: *mut c_void, key: &CStr) -> *mut c_void {
    gobject::g_object_get_data(object.cast(), key.as_ptr())
}

unsafe fn set_data(object: *mut c_void, key: &CStr, data: *mut c_void) {
    gobject::g_object_set_data(object.cast(), key.as_ptr(), data);
}

type SetInt = unsafe extern "C" fn(*mut gtk::GtkCalendar, c_int);

/// gtk_calendar_set_day/year/month of GTK 4.14 (the C took them when built
/// with 4.14 or later), looked up in the GTK the program runs with: the
/// build only asks for 4.12
unsafe fn calendar_setters() -> Option<[SetInt; 3]> {
    let look = |name: &CStr| crate::glib::library_symbol(c"libgtk-4-1.dll", name);
    let (day, year, month) = (look(c"gtk_calendar_set_day"), look(c"gtk_calendar_set_year"),
                              look(c"gtk_calendar_set_month"));
    if day.is_null() || year.is_null() || month.is_null() {
        return None;
    }
    Some([std::mem::transmute::<*mut c_void, SetInt>(day), std::mem::transmute::<*mut c_void, SetInt>(year),
          std::mem::transmute::<*mut c_void, SetInt>(month)])
}

unsafe fn calendar_show_date(cal: *mut gtk::GtkCalendar, t: *mut glib::GDateTime) {
    match calendar_setters() {
        Some([set_day, set_year, set_month]) => {
            set_day(cal, 1); // a valid day in any month while it changes
            set_year(cal, glib::g_date_time_get_year(t));
            set_month(cal, glib::g_date_time_get_month(t) - 1);
            set_day(cal, glib::g_date_time_get_day_of_month(t));
        }
        None => gtk::gtk_calendar_select_day(cal, t),
    }
}

unsafe fn shown_month(cal: *mut gtk::GtkCalendar) -> c_int {
    let t = gtk::gtk_calendar_get_date(cal);
    let m = glib::g_date_time_get_year(t) * 12 + glib::g_date_time_get_month(t);
    glib::g_date_time_unref(t);
    m
}

/// The popover opens on the date of the field, else today
unsafe extern "C" fn on_calendar_shown(_popover: *mut gtk::GtkPopover, data: *mut c_void) {
    let cal = data as *mut gtk::GtkCalendar;
    let entry = get_data(cal.cast(), CAL_ENTRY_KEY) as *mut gtk::GtkEditable;
    let now = glib::g_date_time_new_now_local();
    let mut t: *mut glib::GDateTime = null_mut();
    let text = crate::glib::cstr(gtk::gtk_editable_get_text(entry)).unwrap_or_default();
    let now_rs: gtk4::glib::DateTime = gtk4::glib::translate::from_glib_none(now.cast::<gtk4::glib::ffi::GDateTime>());
    let when = deep_query_parse_date(text, &now_rs, false).unwrap_or(0);
    if when > 0 {
        t = glib::g_date_time_new_from_unix_local(when);
    }
    set_data(cal.cast(), CAL_SYNC_KEY, 1 as *mut c_void);
    calendar_show_date(cal, if t.is_null() { now } else { t });
    set_data(cal.cast(), CAL_SYNC_KEY, null_mut());
    set_data(cal.cast(), CAL_SHOWN_KEY, shown_month(cal) as isize as *mut c_void);
    if !t.is_null() {
        glib::g_date_time_unref(t);
    }
    glib::g_date_time_unref(now);
}

/// The arrows moved to another month or year
unsafe extern "C" fn on_calendar_moved(cal: *mut gtk::GtkCalendar, _data: *mut c_void) {
    set_data(cal.cast(), CAL_SHOWN_KEY, shown_month(cal) as isize as *mut c_void);
}

/// A day of the month shown was clicked (a day of the month before or after
/// moves to that month: then only the month shown is kept)
unsafe extern "C" fn on_calendar_day(cal: *mut gtk::GtkCalendar, data: *mut c_void) {
    let button = data as *mut gtk::GtkMenuButton;
    if !get_data(cal.cast(), CAL_SYNC_KEY).is_null() {
        return;
    }
    let month = shown_month(cal);
    if month != get_data(cal.cast(), CAL_SHOWN_KEY) as isize as c_int {
        set_data(cal.cast(), CAL_SHOWN_KEY, month as isize as *mut c_void);
        return;
    }
    let t = gtk::gtk_calendar_get_date(cal);
    let text = glib::g_date_time_format(t, c"%Y-%m-%d".as_ptr());
    gtk::gtk_editable_set_text(get_data(cal.cast(), CAL_ENTRY_KEY).cast(), text);
    glib::g_free(text.cast());
    glib::g_date_time_unref(t);
    gtk::gtk_menu_button_popdown(button);
}

/// Clear: no date in the field
unsafe extern "C" fn on_calendar_clear(clear: *mut gtk::GtkButton, data: *mut c_void) {
    let entry = get_data(clear.cast(), CAL_ENTRY_KEY) as *mut gtk::GtkEditable;
    gtk::gtk_editable_set_text(entry, c"".as_ptr());
    gtk::gtk_menu_button_popdown(data.cast());
}

type CalHandler = unsafe extern "C" fn(*mut gtk::GtkCalendar, *mut c_void);
type PopoverHandler = unsafe extern "C" fn(*mut gtk::GtkPopover, *mut c_void);
type ButtonHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

pub unsafe extern "C" fn deep_search_calendar_button(entry: *mut Widget) -> *mut Widget {
    let button = gtk::gtk_menu_button_new();
    let mb = button as *mut gtk::GtkMenuButton;
    gtk::gtk_menu_button_set_child(mb, icon_image_new(c"x-office-calendar".as_ptr()));
    gtk::gtk_menu_button_set_has_frame(mb, 0);
    gtk::gtk_widget_set_focus_on_click(button, 0);
    gtk::gtk_widget_set_tooltip_text(button, tr_static("Pick a Day"));
    let cal = gtk::gtk_calendar_new();
    set_data(cal.cast(), CAL_ENTRY_KEY, entry.cast());
    let day = std::mem::transmute::<CalHandler, unsafe extern "C" fn()>(on_calendar_day);
    connect(cal.cast(), c"day-selected", day, button.cast());
    let moved = std::mem::transmute::<CalHandler, unsafe extern "C" fn()>(on_calendar_moved);
    for m in [c"prev-month", c"next-month", c"prev-year", c"next-year"] {
        connect(cal.cast(), m, moved, null_mut());
    }
    let clear = gtk::gtk_button_new();
    icon_button_set_content(clear, c"edit-clear".as_ptr(), tr_static("Clear the Date"));
    gtk::gtk_widget_set_halign(clear, gtk::GTK_ALIGN_END);
    set_data(clear.cast(), CAL_ENTRY_KEY, entry.cast());
    connect(clear.cast(), c"clicked", std::mem::transmute::<ButtonHandler, unsafe extern "C" fn()>(on_calendar_clear),
            button.cast());
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 6);
    gtk::gtk_box_append(bx.cast(), cal);
    gtk::gtk_box_append(bx.cast(), clear);
    let popover = gtk::gtk_popover_new();
    gtk::gtk_popover_set_child(popover.cast(), bx);
    connect(popover.cast(), c"show", std::mem::transmute::<PopoverHandler, unsafe extern "C" fn()>(on_calendar_shown),
            cal.cast());
    gtk::gtk_menu_button_set_popover(mb, popover.cast());
    button
}
