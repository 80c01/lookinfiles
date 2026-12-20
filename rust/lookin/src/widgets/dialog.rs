//! Modal dialog drawn inside the main window (src/widgets/dialog.h): a card
//! with a title, a content area and a row of response buttons, centred
//! over a dimmed layer that covers the window and blocks the interface
//! behind it. The GObject type AppDialog (a GtkBox) is defined here, with
//! its Rust API (`AppDialog::new`, `add_button`, `connect_response`,
//! `present`, `destroy`, `run`...). Of the C functions of dialog.h, only
//! app_dialog_get_type() and app_dialog_is_open() are left, for the C of
//! web_engine_win.c.
//!
//! Ownership in Rust: the `AppDialog` value is the caller's reference; once
//! presented the window's overlay holds the dialog too, until `destroy()`.
//! A response closure gets the dialog as its argument: capturing it
//! strongly there would keep it alive forever.

use crate::gtk_glue::adopt;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_borrow, Borrowed};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::ffi::c_int;

use gtk4::ffi::GtkWindow;

/// AppResponse
pub const APP_RESPONSE_REJECT: c_int = -2;
pub const APP_RESPONSE_OK: c_int = -5;
pub const APP_RESPONSE_CANCEL: c_int = -6;
pub const APP_RESPONSE_CLOSE: c_int = -7;
pub const APP_RESPONSE_YES: c_int = -8;
pub const APP_RESPONSE_NO: c_int = -9;
pub const APP_RESPONSE_APPLY: c_int = -10;

/// APP_RESPONSE_* of dialog.h
use gtk4::ffi::GTK_RESPONSE_NONE as RESPONSE_NONE;
use gtk4::ffi::GTK_RESPONSE_REJECT as RESPONSE_REJECT;
use gtk4::ffi::GTK_RESPONSE_DELETE_EVENT as RESPONSE_DELETE_EVENT;
use gtk4::ffi::GTK_RESPONSE_CANCEL as RESPONSE_CANCEL;
use gtk4::ffi::GTK_RESPONSE_NO as RESPONSE_NO;

mod imp {
    use super::*;
    use glib::subclass::Signal;
    use std::cell::{Cell, OnceCell, RefCell};
    use std::sync::OnceLock;

    #[derive(Default)]
    pub struct AppDialog {
        /// Parent window (not referenced)
        pub window: glib::WeakRef<gtk4::Window>,
        pub card: OnceCell<gtk4::Box>,
        pub title: OnceCell<gtk4::Label>,
        pub content_area: OnceCell<gtk4::Box>,
        pub action_area: OnceCell<gtk4::Box>,
        /// The response of each button added
        pub responses: RefCell<Vec<(glib::WeakRef<gtk4::Widget>, i32)>>,
        /// A child of the action area (not referenced)
        pub default_button: glib::WeakRef<gtk4::Widget>,
        /// The default button got "suggested-action" from this dialog
        pub default_auto_suggested: Cell<bool>,
        /// Focus to restore
        pub previous_focus: glib::WeakRef<gtk4::Widget>,
        pub shown: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AppDialog {
        const NAME: &'static str = "AppDialog";
        type Type = super::AppDialog;
        type ParentType = gtk4::Box;
    }

    impl ObjectImpl for AppDialog {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("response").param_types([i32::static_type()]).run_last().build()])
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            // Dimmed layer: fills the window and swallows clicks on the interface behind
            obj.set_orientation(gtk4::Orientation::Vertical);
            obj.add_css_class("dialog-scrim");
            obj.set_hexpand(true);
            obj.set_vexpand(true);
            obj.set_halign(gtk4::Align::Fill);
            obj.set_valign(gtk4::Align::Fill);
            obj.add_controller(gtk4::GestureClick::new());

            let card = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            card.add_css_class("dialog-card");
            card.set_halign(gtk4::Align::Center);
            card.set_valign(gtk4::Align::Center);
            card.set_hexpand(true);
            card.set_vexpand(true);
            obj.append(&card);

            let title = gtk4::Label::new(None);
            title.add_css_class("dialog-title");
            title.set_xalign(0.0);
            title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            title.set_visible(false);
            card.append(&title);

            let content_area = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            content_area.set_vexpand(true);
            card.append(&content_area);

            // Spacing and margins come from the theme (.dialog-action-area)
            let action_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            action_box.add_css_class("dialog-action-box");
            let action_area = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            action_area.add_css_class("dialog-action-area");
            action_area.set_hexpand(true);
            action_area.set_halign(gtk4::Align::End);
            action_box.append(&action_area);
            card.append(&action_box);

            let keys = gtk4::EventControllerKey::new();
            let weak = obj.downgrade();
            keys.connect_key_pressed(move |_, keyval, _, _| {
                if keyval == gtk4::gdk::Key::Escape {
                    if let Some(d) = weak.upgrade() {
                        d.response(RESPONSE_DELETE_EVENT);
                    }
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
            obj.add_controller(keys);

            let _ = self.card.set(card);
            let _ = self.title.set(title);
            let _ = self.content_area.set(content_area);
            let _ = self.action_area.set(action_area);
        }
    }

    impl WidgetImpl for AppDialog {}
    impl BoxImpl for AppDialog {}
}

glib::wrapper! {
    pub struct AppDialog(ObjectSubclass<imp::AppDialog>)
        @extends gtk4::Box, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget, gtk4::Orientable;
}

/// The window's dialog overlay, None when its child is not an overlay
fn window_overlay(window: &gtk4::Window) -> Option<gtk4::Overlay> {
    window.child().and_downcast::<gtk4::Overlay>()
}

/// The dialogs shown over an overlay, bottom first: its children that are
/// presented dialogs, in the order they were added
fn shown_dialogs(overlay: &gtk4::Overlay) -> Vec<AppDialog> {
    let mut out = Vec::new();
    let mut child = overlay.first_child();
    while let Some(c) = child {
        if let Some(d) = c.downcast_ref::<AppDialog>() {
            if d.imp().shown.get() {
                out.push(d.clone());
            }
        }
        child = c.next_sibling();
    }
    out
}

/// Only the topmost layer takes focus and clicks: the window content while
/// no dialog is shown, otherwise the last dialog
fn update_interactive_layer(overlay: &gtk4::Overlay) {
    let stack = shown_dialogs(overlay);
    let content_active = stack.is_empty();
    if let Some(content) = overlay.child() {
        content.set_can_focus(content_active);
        content.set_can_target(content_active);
    }
    for (i, d) in stack.iter().enumerate() {
        let top = i + 1 == stack.len();
        d.set_can_focus(top);
        d.set_can_target(top);
    }
}

/// The default button is the primary one (blue), unless it only dismisses
/// the dialog (destructive confirmations default to Cancel)
fn is_dismiss_response(response: c_int) -> bool {
    matches!(response, RESPONSE_CANCEL | RESPONSE_NO | RESPONSE_REJECT | RESPONSE_DELETE_EVENT)
}

/// Overlay to use as the main window's child, around its content
pub fn window_overlay_new(content: Option<&gtk4::Widget>) -> gtk4::Overlay {
    let overlay = gtk4::Overlay::new();
    overlay.set_widget_name("dialog-overlay");
    overlay.set_child(content);
    overlay
}

/// True while a dialog is shown over this window
pub fn is_open(window: &impl IsA<gtk4::Window>) -> bool {
    window_overlay(window.upcast_ref()).is_some_and(|o| !shown_dialogs(&o).is_empty())
}

/// Answer the topmost dialog of the window with APP_RESPONSE_DELETE_EVENT
pub fn dismiss_top(window: &impl IsA<gtk4::Window>) {
    let top = window_overlay(window.upcast_ref()).and_then(|o| shown_dialogs(&o).pop());
    if let Some(top) = top {
        top.response(RESPONSE_DELETE_EVENT);
    }
}

impl AppDialog {
    /// A new dialog for window parent, without buttons; not shown until
    /// `present()` / `run()`
    pub fn new(title: Option<&str>, parent: Option<&impl IsA<gtk4::Window>>) -> AppDialog {
        let dialog: AppDialog = glib::Object::new();
        let imp = dialog.imp();
        imp.window.set(parent.map(|p| p.upcast_ref()));
        if let Some(t) = title.filter(|t| !t.is_empty()) {
            let label = imp.title.get().unwrap();
            label.set_text(t);
            label.set_visible(true);
        }
        dialog
    }

    /// Vertical box above the buttons, where the caller puts its widgets
    pub fn content_area(&self) -> gtk4::Box {
        self.imp().content_area.get().unwrap().clone()
    }

    /// Add a button (label with mnemonic) emitting response when clicked
    pub fn add_button(&self, label: &str, response: i32) -> gtk4::Button {
        let button = gtk4::Button::with_mnemonic(label);
        self.imp().responses.borrow_mut().push((button.upcast_ref::<gtk4::Widget>().downgrade(), response));
        let weak = self.downgrade();
        button.connect_clicked(move |_| {
            if let Some(d) = weak.upgrade() {
                d.response(response);
            }
        });
        self.imp().action_area.get().unwrap().append(&button);
        button
    }

    /// The response of a button added, None for another widget
    fn response_of(&self, w: &gtk4::Widget) -> Option<i32> {
        self.imp().responses.borrow().iter().find(|(b, _)| b.upgrade().as_ref() == Some(w)).map(|(_, r)| *r)
    }

    /// The button of response, None when none
    pub fn widget_for_response(&self, response: i32) -> Option<gtk4::Widget> {
        let mut child = self.imp().action_area.get().unwrap().first_child();
        while let Some(c) = child {
            if self.response_of(&c) == Some(response) {
                return Some(c);
            }
            child = c.next_sibling();
        }
        None
    }

    /// Button activated by Enter (in entries with activates-default)
    pub fn set_default_response(&self, response: i32) {
        let imp = self.imp();
        if let Some(old) = imp.default_button.upgrade() {
            if imp.default_auto_suggested.get() {
                old.remove_css_class("suggested-action");
            }
        }
        imp.default_auto_suggested.set(false);
        let b = self.widget_for_response(response);
        imp.default_button.set(b.as_ref());
        if let Some(w) = &b {
            if !is_dismiss_response(response) && !w.has_css_class("destructive-action") && !w.has_css_class("suggested-action") {
                w.add_css_class("suggested-action");
                imp.default_auto_suggested.set(true);
            }
        }
        if imp.shown.get() {
            if let Some(window) = imp.window.upgrade() {
                window.set_default_widget(b.as_ref());
            }
        }
    }

    /// Minimum card width in pixels
    pub fn set_width(&self, width: i32) {
        self.imp().card.get().unwrap().set_size_request(width, -1);
    }

    /// Emit "response"
    pub fn response(&self, response: i32) {
        self.emit_by_name::<()>("response", &[&response]);
    }

    /// Call f(dialog, response) on each response
    pub fn connect_response<F: Fn(&AppDialog, i32) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("response", false, move |args| {
            let d = args[0].get::<AppDialog>().ok()?;
            f(&d, args[1].get::<i32>().unwrap_or(RESPONSE_NONE));
            None
        })
    }

    /// First focusable widget of the card: an entry or the default button
    fn focus_first(&self) {
        let imp = self.imp();
        if !imp.card.get().unwrap().child_focus(gtk4::DirectionType::TabForward) {
            if let Some(b) = imp.default_button.upgrade() {
                b.grab_focus();
            }
        }
    }

    /// present(); true when the dialog was put on the overlay
    fn present_on_overlay(&self) -> bool {
        let imp = self.imp();
        let window = imp.window.upgrade();
        let overlay = window.as_ref().and_then(window_overlay);
        if imp.shown.get() {
            return false;
        }
        let (Some(window), Some(overlay)) = (window, overlay) else {
            glib::g_critical!(
                None::<&str>,
                "app_dialog_present: the parent window has no dialog overlay (see window_overlay_new())"
            );
            return false;
        };
        imp.shown.set(true);
        if let Some(f) = GtkWindowExt::focus(&window) {
            imp.previous_focus.set(Some(&f));
        }
        overlay.add_overlay(self);
        update_interactive_layer(&overlay);
        window.set_default_widget(imp.default_button.upgrade().as_ref());
        self.focus_first();
        true
    }

    /// Show the dialog over its window and move the focus into it
    pub fn present(&self) {
        self.present_on_overlay();
    }

    /// Remove the dialog and give the focus back to where it was (nothing
    /// when it was never presented)
    pub fn destroy(&self) {
        let imp = self.imp();
        if !imp.shown.get() {
            return;
        }
        let window = imp.window.upgrade();
        let overlay = window.as_ref().and_then(window_overlay);
        let previous = imp.previous_focus.upgrade();
        imp.shown.set(false);
        let (Some(window), Some(overlay)) = (window, overlay) else { return };
        let below = shown_dialogs(&overlay).pop();
        update_interactive_layer(&overlay);

        // The dialog below (if any) gets Enter and the focus back
        window.set_default_widget(below.as_ref().and_then(|b| b.imp().default_button.upgrade()).as_ref());
        // The focus leaves the dialog before it goes: on Windows, an entry
        // finalized while focused leaves its input method context behind, and
        // the next window message crashes in it
        let in_window = previous
            .as_ref()
            .and_then(|p| p.root())
            .is_some_and(|r| r.upcast_ref::<gtk4::Widget>() == window.upcast_ref::<gtk4::Widget>());
        if in_window {
            previous.as_ref().unwrap().grab_focus();
        } else if let Some(b) = &below {
            b.focus_first();
        } else {
            GtkWindowExt::set_focus(&window, None::<&gtk4::Widget>);
        }
        drop(previous);
        drop(below);
        // Finalizes the dialog when the caller holds no reference
        overlay.remove_overlay(self);
    }

    /// Present the dialog, focus `focus` (if any) and wait in a nested main
    /// loop until a response is chosen. Returns it; the caller destroys the
    /// dialog.
    pub fn run(&self, focus: Option<&impl IsA<gtk4::Widget>>) -> i32 {
        let main_loop = glib::MainLoop::new(None, false);
        let response = std::rc::Rc::new(std::cell::Cell::new(RESPONSE_NONE));
        let id = {
            let (main_loop, response) = (main_loop.clone(), response.clone());
            self.connect_response(move |_, r| {
                response.set(r);
                if main_loop.is_running() {
                    main_loop.quit();
                }
            })
        };
        self.present();
        if let Some(f) = focus {
            f.grab_focus();
        }
        main_loop.run();
        self.disconnect(id);
        response.get()
    }
}

/// app_dialog_get_type()
#[no_mangle]
pub extern "C" fn app_dialog_get_type() -> glib::ffi::GType {
    adopt();
    use glib::translate::IntoGlib;
    AppDialog::static_type().into_glib()
}

/// A window C passes in (`AppData.window`), borrowed; None for NULL
///
/// # Safety
/// `window` is NULL or a GtkWindow alive while the result is.
pub unsafe fn window_of(window: *mut GtkWindow) -> Option<Borrowed<gtk4::Window>> {
    adopt();
    (!window.is_null()).then(|| from_glib_borrow(window))
}

/// TRUE while a dialog is shown over this window (web_engine_win.c)
///
/// # Safety
/// `window` is NULL or a GtkWindow.
#[no_mangle]
pub unsafe extern "C" fn app_dialog_is_open(window: *mut GtkWindow) -> c_int {
    window_of(window).is_some_and(|w| is_open(&*w)) as c_int
}
