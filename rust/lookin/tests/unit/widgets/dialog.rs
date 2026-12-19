//! dialog: the overlay, a dialog's title, buttons and responses, the
//! default button and its style, presenting over the window (the content
//! then inert), Escape, stacked dialogs and the focus given back,
//! app_dialog_run(), a window without an overlay, calls on what is not a
//! dialog, the Rust API. Needs a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, Suite};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkWidget, GtkWindow};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::widgets::dialog::*;
use std::cell::Cell;
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "dialog",
    display: true,
    cases: &[("buttons", buttons), ("present", present), ("escape", escape), ("run", run), ("misuse", misuse), ("safe_api", safe_api)],
    ..Suite::BASE
};

/// AppResponse (dialog.h)
const APP_RESPONSE_NONE: c_int = -1;
const APP_RESPONSE_DELETE_EVENT: c_int = -4;
use lookin::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK, APP_RESPONSE_YES};

fn expect_critical(pattern: &std::ffi::CStr) {
    // SAFETY: a C string
    unsafe { glib::ffi::g_test_expect_message(null(), glib::ffi::G_LOG_LEVEL_CRITICAL, pattern.as_ptr()) };
}

/// g_test_assert_expected_messages()
fn assert_expected() {
    // SAFETY: C strings
    unsafe { glib::ffi::g_test_assert_expected_messages_internal(null(), c"dialog.rs".as_ptr(), line!() as c_int, c"misuse".as_ptr()) };
}

thread_local! {
    static LAST_RESPONSE: Cell<c_int> = const { Cell::new(0) };
}

unsafe extern "C" fn on_response(_dialog: *mut c_void, response: c_int, _data: *mut c_void) {
    LAST_RESPONSE.set(response);
}

fn connect_response(d: *mut GtkWidget) {
    type Handler = unsafe extern "C" fn(*mut c_void, c_int, *mut c_void);
    // SAFETY: a dialog; the handler has the signal's signature
    unsafe {
        gobject::g_signal_connect_data(d.cast(), c"response".as_ptr(), Some(std::mem::transmute::<Handler, unsafe extern "C" fn()>(on_response)), null_mut(), None, 0);
    }
}

struct Win {
    window: *mut GtkWidget,
    content: *mut GtkWidget,
    entry: *mut GtkWidget,
}

fn make_window() -> Win {
    // SAFETY: GTK initialized; the widgets live with the window
    unsafe {
        let content = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        let entry = g::gtk_entry_new();
        g::gtk_box_append(content.cast(), entry);
        let overlay = app_dialog_window_overlay_new(content);
        assert!(gobject::g_type_check_instance_is_a(overlay.cast(), g::gtk_overlay_get_type()) != 0);
        assert_eq!(borrowed(g::gtk_widget_get_name(overlay)), Some("dialog-overlay"));
        let window = display::window(overlay);
        Win { window, content, entry }
    }
}

/// app_dialog_new(): title, parent, then (label, response) pairs
fn dialog_new(title: Option<&std::ffi::CStr>, parent: *mut GtkWidget, buttons: &[(&std::ffi::CStr, c_int)]) -> *mut GtkWidget {
    // SAFETY: NULL or C strings, NULL or a window
    unsafe {
        let d = app_dialog_new_empty(title.map_or(null(), |t| t.as_ptr()), parent.cast());
        for (label, response) in buttons {
            app_dialog_add_button(d.cast(), label.as_ptr(), *response);
        }
        d
    }
}

fn for_response(d: *mut GtkWidget, response: c_int) -> *mut GtkWidget {
    // SAFETY: a dialog
    unsafe { app_dialog_get_widget_for_response(d.cast(), response) }
}

fn has_class(w: *mut GtkWidget, class: &std::ffi::CStr) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_css_class(w, class.as_ptr()) != 0 }
}

fn win(w: &Win) -> *mut GtkWindow {
    w.window.cast()
}

fn buttons() {
    if no_display() {
        return;
    }
    let w = make_window();
    let d = dialog_new(Some(c"Delete?"), w.window, &[(c"_Cancel", APP_RESPONSE_CANCEL), (c"_Delete", APP_RESPONSE_OK)]);
    // SAFETY (the calls of the case): the dialog and its buttons
    unsafe {
        assert!(gobject::g_type_check_instance_is_a(d.cast(), app_dialog_get_type()) != 0);
        assert!(gobject::g_object_is_floating(d.cast()) == 0);
        assert!(has_class(d, c"dialog-scrim"));
        let ok = for_response(d, APP_RESPONSE_OK);
        let cancel = for_response(d, APP_RESPONSE_CANCEL);
        assert!(gobject::g_type_check_instance_is_a(ok.cast(), g::gtk_button_get_type()) != 0);
        assert_eq!(borrowed(g::gtk_button_get_label(ok.cast())), Some("_Delete"));
        assert!(g::gtk_button_get_use_underline(ok.cast()) != 0);
        assert!(for_response(d, 99).is_null());
        // The default is styled as the primary button, unless it dismisses
        app_dialog_set_default_response(d.cast(), APP_RESPONSE_OK);
        assert!(has_class(ok, c"suggested-action"));
        app_dialog_set_default_response(d.cast(), APP_RESPONSE_CANCEL);
        assert!(!has_class(ok, c"suggested-action"));
        assert!(!has_class(cancel, c"suggested-action"));
        // A destructive button keeps its style
        let wipe = app_dialog_add_button(d.cast(), c"_Wipe".as_ptr(), 5);
        g::gtk_widget_add_css_class(wipe, c"destructive-action".as_ptr());
        app_dialog_set_default_response(d.cast(), 5);
        assert!(!has_class(wipe, c"suggested-action"));
        // Clicks and responses
        connect_response(d);
        gobject::g_signal_emit_by_name(ok.cast(), c"clicked".as_ptr());
        assert_eq!(LAST_RESPONSE.get(), APP_RESPONSE_OK);
        app_dialog_response(d.cast(), 3);
        assert_eq!(LAST_RESPONSE.get(), 3);
        let area = app_dialog_get_content_area(d.cast());
        assert!(gobject::g_type_check_instance_is_a(area.cast(), g::gtk_box_get_type()) != 0);
        app_dialog_destroy(d.cast()); // never shown: the caller's reference goes
        g::gtk_window_destroy(win(&w));
    }
}

fn present() {
    if no_display() {
        return;
    }
    let w = make_window();
    // SAFETY (the calls of the case): the window, its widgets and dialogs
    unsafe {
        g::gtk_widget_grab_focus(w.entry);
        assert!(app_dialog_is_open(win(&w)) == 0);
        let d = dialog_new(None, w.window, &[(c"_OK", APP_RESPONSE_OK)]);
        let ok = for_response(d, APP_RESPONSE_OK);
        app_dialog_set_default_response(d.cast(), APP_RESPONSE_OK);
        app_dialog_present(d.cast());
        assert!(app_dialog_is_open(win(&w)) != 0);
        assert!(g::gtk_widget_get_can_target(w.content) == 0);
        assert!(g::gtk_widget_get_can_focus(w.content) == 0);
        assert!(g::gtk_window_get_default_widget(win(&w)) == ok);
        assert!(g::gtk_window_get_focus(win(&w)) == ok);

        // A second dialog on top: only it takes clicks
        let d2 = dialog_new(Some(c"Second"), w.window, &[]);
        let entry2 = g::gtk_entry_new();
        g::gtk_box_append(app_dialog_get_content_area(d2.cast()).cast(), entry2);
        app_dialog_present(d2.cast());
        assert!(g::gtk_widget_get_can_target(d) == 0);
        assert!(g::gtk_widget_get_can_target(d2) != 0);
        let focus = g::gtk_window_get_focus(win(&w));
        assert!(g::gtk_widget_is_ancestor(focus, entry2) != 0 || focus == entry2);

        // Escape answers the top one
        connect_response(d2);
        LAST_RESPONSE.set(0);
        app_dialog_dismiss_top(win(&w));
        assert_eq!(LAST_RESPONSE.get(), APP_RESPONSE_DELETE_EVENT);
        app_dialog_destroy(d2.cast());
        assert!(g::gtk_widget_get_can_target(d) != 0);
        assert!(g::gtk_window_get_default_widget(win(&w)) == ok);

        // The last one gone: the content is live again, the focus back
        app_dialog_destroy(d.cast());
        assert!(app_dialog_is_open(win(&w)) == 0);
        assert!(g::gtk_widget_get_can_target(w.content) != 0);
        assert!(g::gtk_window_get_default_widget(win(&w)).is_null());
        let focus = g::gtk_window_get_focus(win(&w));
        assert!(focus == w.entry || g::gtk_widget_is_ancestor(focus, w.entry) != 0);
        g::gtk_window_destroy(win(&w));
    }
}

fn escape() {
    if no_display() {
        return;
    }
    let d = dialog_new(None, null_mut(), &[]);
    connect_response(d);
    // SAFETY (the calls of the case): the dialog and its key controller;
    // the list and its items unreferenced here
    unsafe {
        let list = g::gtk_widget_observe_controllers(d);
        let mut keys: *mut gobject::GObject = null_mut();
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i) as *mut gobject::GObject;
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                keys = c;
            }
            gobject::g_object_unref(c);
        }
        gobject::g_object_unref(list.cast());
        assert!(!keys.is_null());
        let mut handled: glib::ffi::gboolean = 1;
        LAST_RESPONSE.set(0);
        gobject::g_signal_emit_by_name(keys, c"key-pressed".as_ptr(), gdk::GDK_KEY_a as c_uint, 0 as c_uint, 0 as c_uint, &mut handled as *mut glib::ffi::gboolean);
        assert!(handled == 0);
        assert_eq!(LAST_RESPONSE.get(), 0);
        gobject::g_signal_emit_by_name(keys, c"key-pressed".as_ptr(), gdk::GDK_KEY_Escape as c_uint, 0 as c_uint, 0 as c_uint, &mut handled as *mut glib::ffi::gboolean);
        assert!(handled != 0);
        assert_eq!(LAST_RESPONSE.get(), APP_RESPONSE_DELETE_EVENT);
        app_dialog_destroy(d.cast());
    }
}

unsafe extern "C" fn click_later(data: *mut c_void) -> glib::ffi::gboolean {
    // SAFETY: the Yes button, alive while the dialog runs
    unsafe { gobject::g_signal_emit_by_name(data.cast(), c"clicked".as_ptr()) };
    glib::ffi::GFALSE
}

fn run() {
    if no_display() {
        return;
    }
    let w = make_window();
    let d = dialog_new(Some(c"Run"), w.window, &[(c"_Yes", APP_RESPONSE_YES)]);
    let yes = for_response(d, APP_RESPONSE_YES);
    // SAFETY (the calls of the case): the dialog, its button, the window
    unsafe {
        glib::ffi::g_idle_add(Some(click_later), yes.cast());
        assert_eq!(app_dialog_run(d.cast(), null_mut()), APP_RESPONSE_YES);
        assert!(app_dialog_is_open(win(&w)) != 0);
        app_dialog_destroy(d.cast());
        g::gtk_window_destroy(win(&w));
    }
}

fn misuse() {
    if no_display() {
        return;
    }
    // SAFETY (the calls of the case): a bare window, its dialog, a label
    // passed where a dialog is expected (refused with a critical)
    unsafe {
        // A window without the overlay: not shown, a critical
        let bare = g::gtk_window_new();
        let d = dialog_new(None, bare, &[]);
        expect_critical(c"app_dialog_present: the parent window has no dialog overlay*");
        app_dialog_present(d.cast());
        assert_expected();
        assert!(app_dialog_is_open(bare.cast()) == 0);
        assert!(app_dialog_is_open(null_mut()) == 0);
        app_dialog_dismiss_top(null_mut());
        app_dialog_destroy(d.cast());
        g::gtk_window_destroy(bare.cast());
        // Not a dialog
        let label = gobject::g_object_ref_sink(g::gtk_label_new(c"x".as_ptr()).cast()) as *mut GtkWidget;
        expect_critical(c"app_dialog_get_content_area: assertion*failed");
        assert!(app_dialog_get_content_area(label.cast()).is_null());
        assert_expected();
        expect_critical(c"app_dialog_run: assertion*failed");
        assert_eq!(app_dialog_run(null_mut(), null_mut()), APP_RESPONSE_NONE);
        assert_expected();
        gobject::g_object_unref(label.cast());
    }
}

/// The Rust API: new, buttons, the response closure, present, run, destroy
fn safe_api() {
    if no_display() {
        return;
    }
    use gtk4::prelude::*;
    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let entry = gtk4::Entry::new();
    content.append(&entry);
    let overlay = window_overlay_new(Some(content.upcast_ref()));
    assert_eq!(overlay.widget_name(), "dialog-overlay");
    let window = gtk4::Window::new();
    window.set_child(Some(&overlay));
    window.present();
    entry.grab_focus();
    assert!(!is_open(&window));

    let d = AppDialog::new(Some("Safe"), Some(&window));
    let ok = d.add_button("_OK", APP_RESPONSE_OK);
    let cancel = d.add_button("_Cancel", APP_RESPONSE_CANCEL);
    assert_eq!(ok.label().as_deref(), Some("_OK"));
    assert!(ok.uses_underline());
    assert!(d.widget_for_response(APP_RESPONSE_CANCEL).as_ref() == Some(cancel.upcast_ref()));
    assert!(d.widget_for_response(99).is_none());
    d.set_default_response(APP_RESPONSE_OK);
    assert!(ok.has_css_class("suggested-action"));
    d.set_default_response(APP_RESPONSE_CANCEL);
    assert!(!ok.has_css_class("suggested-action"));
    d.set_default_response(APP_RESPONSE_OK);
    let label = gtk4::Label::new(Some("body"));
    d.content_area().append(&label);
    d.set_width(300);

    let got = std::rc::Rc::new(Cell::new(0));
    let id = {
        let got = got.clone();
        d.connect_response(move |_, r| got.set(r))
    };
    d.present();
    assert!(is_open(&window));
    assert!(!content.can_target());
    assert!(window.default_widget().as_ref() == Some(ok.upcast_ref()));
    ok.emit_clicked();
    assert_eq!(got.get(), APP_RESPONSE_OK);
    dismiss_top(&window);
    assert_eq!(got.get(), APP_RESPONSE_DELETE_EVENT);
    d.disconnect(id);

    // run(): a response from an idle ends it
    let c = cancel.clone();
    glib::idle_add_local_once(move || c.emit_clicked());
    assert_eq!(d.run(None::<&gtk4::Widget>), APP_RESPONSE_CANCEL);

    // destroy(): the content is live again, the focus back on the entry
    let weak = d.downgrade();
    d.destroy();
    assert!(!is_open(&window));
    assert!(content.can_target());
    assert!(window.default_widget().is_none());
    let focus = GtkWindowExt::focus(&window);
    assert!(focus.as_ref().is_some_and(|f| *f == *entry.upcast_ref::<gtk4::Widget>() || f.is_ancestor(&entry)));
    drop(d);
    assert!(weak.upgrade().is_none());
    // Never presented: destroy() does nothing, dropping it frees it
    let d = AppDialog::new(None, None::<&gtk4::Window>);
    d.destroy();
    let weak = d.downgrade();
    drop(d);
    assert!(weak.upgrade().is_none());
    window.destroy();
}
