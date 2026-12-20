//! dialog: the overlay, a dialog's title, buttons and responses, the
//! default button and its style, presenting over the window (the content
//! then inert), Escape, stacked dialogs and the focus given back, run(), a
//! window without an overlay, app_dialog_is_open() of the C of
//! web_engine_win.c. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::Suite;
use glib::translate::IntoGlib;
use gtk4::prelude::*;
use lookin::widgets::dialog::*;
use std::cell::Cell;
use std::ffi::c_int;
use std::ptr::null;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "dialog",
    display: true,
    cases: &[("buttons", buttons), ("present", present), ("escape", escape), ("run", run), ("misuse", misuse)],
    ..Suite::BASE
};

/// AppResponse (dialog.h)
const APP_RESPONSE_DELETE_EVENT: c_int = -4;

fn expect_critical(pattern: &std::ffi::CStr) {
    // SAFETY: a C string
    unsafe { glib::ffi::g_test_expect_message(null(), glib::ffi::G_LOG_LEVEL_CRITICAL, pattern.as_ptr()) };
}

/// g_test_assert_expected_messages()
fn assert_expected() {
    // SAFETY: C strings
    unsafe { glib::ffi::g_test_assert_expected_messages_internal(null(), c"dialog.rs".as_ptr(), line!() as c_int, c"misuse".as_ptr()) };
}

/// The last response of d, kept in the cell returned
fn last_response(d: &AppDialog) -> Rc<Cell<c_int>> {
    let last = Rc::new(Cell::new(0));
    let l = last.clone();
    d.connect_response(move |_, r| l.set(r));
    last
}

struct Win {
    window: gtk4::Window,
    content: gtk4::Box,
    entry: gtk4::Entry,
}

fn make_window() -> Win {
    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let entry = gtk4::Entry::new();
    content.append(&entry);
    let overlay = window_overlay_new(Some(content.upcast_ref()));
    assert_eq!(overlay.widget_name(), "dialog-overlay");
    let window = gtk4::Window::new();
    window.set_child(Some(&overlay));
    window.present();
    Win { window, content, entry }
}

/// A dialog: title, parent, then (label, response) pairs
fn dialog_new(title: Option<&str>, parent: Option<&gtk4::Window>, buttons: &[(&str, c_int)]) -> AppDialog {
    let d = AppDialog::new(title, parent);
    for (label, response) in buttons {
        d.add_button(label, *response);
    }
    d
}

fn for_response(d: &AppDialog, response: c_int) -> gtk4::Widget {
    d.widget_for_response(response).expect("a button")
}

fn focus(w: &Win) -> Option<gtk4::Widget> {
    GtkWindowExt::focus(&w.window)
}

/// w is the widget or inside it
fn within(w: Option<&gtk4::Widget>, widget: &impl IsA<gtk4::Widget>) -> bool {
    w.is_some_and(|f| f == widget.upcast_ref() || f.is_ancestor(widget))
}

fn buttons() {
    if no_display() {
        return;
    }
    let w = make_window();
    let d = dialog_new(Some("Delete?"), Some(&w.window), &[("_Cancel", APP_RESPONSE_CANCEL), ("_Delete", APP_RESPONSE_OK)]);
    assert!(d.has_css_class("dialog-scrim"));
    let ok = for_response(&d, APP_RESPONSE_OK);
    let cancel = for_response(&d, APP_RESPONSE_CANCEL);
    let okb = ok.downcast_ref::<gtk4::Button>().expect("a button");
    assert_eq!(okb.label().as_deref(), Some("_Delete"));
    assert!(okb.uses_underline());
    assert!(d.widget_for_response(99).is_none());
    // The default is styled as the primary button, unless it dismisses
    d.set_default_response(APP_RESPONSE_OK);
    assert!(ok.has_css_class("suggested-action"));
    d.set_default_response(APP_RESPONSE_CANCEL);
    assert!(!ok.has_css_class("suggested-action"));
    assert!(!cancel.has_css_class("suggested-action"));
    // A destructive button keeps its style
    let wipe = d.add_button("_Wipe", 5);
    wipe.add_css_class("destructive-action");
    d.set_default_response(5);
    assert!(!wipe.has_css_class("suggested-action"));
    // Clicks and responses
    let last = last_response(&d);
    okb.emit_clicked();
    assert_eq!(last.get(), APP_RESPONSE_OK);
    d.response(3);
    assert_eq!(last.get(), 3);
    let _area: gtk4::Box = d.content_area();
    d.set_width(300);
    // Never shown: destroy() does nothing, dropping it frees it
    d.destroy();
    let weak = d.downgrade();
    drop(d);
    assert!(weak.upgrade().is_none());
    w.window.destroy();
}

fn present() {
    if no_display() {
        return;
    }
    let w = make_window();
    w.entry.grab_focus();
    assert!(!is_open(&w.window));
    let d = dialog_new(None, Some(&w.window), &[("_OK", APP_RESPONSE_OK)]);
    let ok = for_response(&d, APP_RESPONSE_OK);
    d.set_default_response(APP_RESPONSE_OK);
    d.present();
    assert!(is_open(&w.window));
    assert!(!w.content.can_target());
    assert!(!w.content.can_focus());
    assert!(w.window.default_widget().as_ref() == Some(&ok));
    assert!(focus(&w).as_ref() == Some(&ok));

    // A second dialog on top: only it takes clicks
    let d2 = dialog_new(Some("Second"), Some(&w.window), &[]);
    let entry2 = gtk4::Entry::new();
    d2.content_area().append(&entry2);
    d2.present();
    assert!(!d.can_target());
    assert!(d2.can_target());
    assert!(within(focus(&w).as_ref(), &entry2));

    // Escape answers the top one
    let last = last_response(&d2);
    dismiss_top(&w.window);
    assert_eq!(last.get(), APP_RESPONSE_DELETE_EVENT);
    d2.destroy();
    assert!(d.can_target());
    assert!(w.window.default_widget().as_ref() == Some(&ok));

    // The last one gone: the content is live again, the focus back
    let weak = d.downgrade();
    d.destroy();
    assert!(!is_open(&w.window));
    assert!(w.content.can_target());
    assert!(w.window.default_widget().is_none());
    assert!(within(focus(&w).as_ref(), &w.entry));
    // Only the caller's reference left
    drop(d);
    assert!(weak.upgrade().is_none());
    w.window.destroy();
}

fn escape() {
    if no_display() {
        return;
    }
    let d = dialog_new(None, None, &[]);
    let last = last_response(&d);
    let controllers = d.observe_controllers();
    let keys = (0..controllers.n_items())
        .filter_map(|i| controllers.item(i))
        .filter_map(|c| c.downcast::<gtk4::EventControllerKey>().ok())
        .last()
        .expect("a key controller");
    let handled: bool = keys.emit_by_name("key-pressed", &[&gtk4::gdk::Key::a.into_glib(), &0u32, &gtk4::gdk::ModifierType::empty()]);
    assert!(!handled);
    assert_eq!(last.get(), 0);
    let handled: bool = keys.emit_by_name("key-pressed", &[&gtk4::gdk::Key::Escape.into_glib(), &0u32, &gtk4::gdk::ModifierType::empty()]);
    assert!(handled);
    assert_eq!(last.get(), APP_RESPONSE_DELETE_EVENT);
    d.destroy();
}

fn run() {
    if no_display() {
        return;
    }
    let w = make_window();
    let d = dialog_new(Some("Run"), Some(&w.window), &[("_Yes", APP_RESPONSE_YES)]);
    let yes = for_response(&d, APP_RESPONSE_YES).downcast::<gtk4::Button>().expect("a button");
    glib::idle_add_local_once(move || yes.emit_clicked());
    assert_eq!(d.run(None::<&gtk4::Widget>), APP_RESPONSE_YES);
    assert!(is_open(&w.window));
    d.destroy();
    assert!(!is_open(&w.window));
    // Focus given: it gets the focus once shown
    let d = dialog_new(Some("Run"), Some(&w.window), &[("_Cancel", APP_RESPONSE_CANCEL)]);
    let entry = gtk4::Entry::new();
    d.content_area().append(&entry);
    let cancel = for_response(&d, APP_RESPONSE_CANCEL).downcast::<gtk4::Button>().expect("a button");
    let (e, win) = (entry.clone(), w.window.clone());
    let focused = Rc::new(Cell::new(false));
    let f = focused.clone();
    glib::idle_add_local_once(move || {
        f.set(within(GtkWindowExt::focus(&win).as_ref(), &e));
        cancel.emit_clicked();
    });
    assert_eq!(d.run(Some(&entry)), APP_RESPONSE_CANCEL);
    assert!(focused.get());
    d.destroy();
    w.window.destroy();
}

fn misuse() {
    if no_display() {
        return;
    }
    // A window without the overlay: not shown, a critical
    let bare = gtk4::Window::new();
    let d = dialog_new(None, Some(&bare), &[]);
    expect_critical(c"app_dialog_present: the parent window has no dialog overlay*");
    d.present();
    assert_expected();
    assert!(!is_open(&bare));
    dismiss_top(&bare);
    d.destroy();
    // The C function of web_engine_win.c, NULL included
    use glib::translate::ToGlibPtr;
    let ptr: *mut gtk4::ffi::GtkWindow = bare.to_glib_none().0;
    // SAFETY: NULL or a live window
    unsafe {
        assert_eq!(app_dialog_is_open(ptr), 0);
        assert_eq!(app_dialog_is_open(std::ptr::null_mut()), 0);
    }
    bare.destroy();
}
