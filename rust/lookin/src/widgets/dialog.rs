//! Modal dialog drawn inside the main window (src/widgets/dialog.h): a card
//! with a title, a content area and a row of response buttons, centred
//! over a dimmed layer that covers the window and blocks the interface
//! behind it. The GObject type AppDialog (a GtkBox) is defined here;
//! app_dialog_new() is a C wrapper of the header (C-variadic) that calls
//! app_dialog_new_empty() then app_dialog_add_button().

use crate::gtk_glue::{adopt, get_data_ptr, set_data_full, set_data_ptr, to_c};
use gtk4::glib;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlibPtr, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

use gtk4::ffi::{GtkWidget, GtkWindow};
use gtk4::glib::gobject_ffi as gobject;

/// AppResponse
pub const APP_RESPONSE_REJECT: c_int = -2;
pub const APP_RESPONSE_OK: c_int = -5;
pub const APP_RESPONSE_CANCEL: c_int = -6;
pub const APP_RESPONSE_CLOSE: c_int = -7;
pub const APP_RESPONSE_YES: c_int = -8;
pub const APP_RESPONSE_NO: c_int = -9;
pub const APP_RESPONSE_APPLY: c_int = -10;

const RESPONSE_KEY: &CStr = c"app-dialog-response";
/// The dialogs shown, on the overlay (a Box<Stack>)
const STACK_KEY: &CStr = c"app-dialog-stack";
const AUTO_SUGGESTED: &CStr = c"auto-suggested";

/// APP_RESPONSE_* of dialog.h
use gtk4::ffi::GTK_RESPONSE_NONE as RESPONSE_NONE;
use gtk4::ffi::GTK_RESPONSE_REJECT as RESPONSE_REJECT;
use gtk4::ffi::GTK_RESPONSE_DELETE_EVENT as RESPONSE_DELETE_EVENT;
use gtk4::ffi::GTK_RESPONSE_CANCEL as RESPONSE_CANCEL;
use gtk4::ffi::GTK_RESPONSE_NO as RESPONSE_NO;

extern "C" {
    fn g_return_if_fail_warning(domain: *const c_char, function: *const c_char, expression: *const c_char);
    fn g_log(domain: *const c_char, level: c_int, format: *const c_char, ...);
}
const LOG_LEVEL_CRITICAL: c_int = gtk4::glib::ffi::G_LOG_LEVEL_CRITICAL as c_int;

mod imp {
    use super::*;
    use glib::subclass::Signal;
    use std::cell::{Cell, OnceCell, RefCell};
    use std::sync::OnceLock;

    pub struct AppDialog {
        /// Parent window (not referenced)
        pub window: Cell<*mut GtkWindow>,
        pub card: OnceCell<gtk4::Box>,
        pub title: OnceCell<gtk4::Label>,
        pub content_area: OnceCell<gtk4::Box>,
        pub action_area: OnceCell<gtk4::Box>,
        /// A child of the action area (not referenced)
        pub default_button: Cell<*mut GtkWidget>,
        /// Focus to restore
        pub previous_focus: RefCell<glib::WeakRef<gtk4::Widget>>,
        pub shown: Cell<bool>,
    }

    impl Default for AppDialog {
        fn default() -> Self {
            AppDialog {
                window: Cell::new(std::ptr::null_mut()),
                card: OnceCell::new(),
                title: OnceCell::new(),
                content_area: OnceCell::new(),
                action_area: OnceCell::new(),
                default_button: Cell::new(std::ptr::null_mut()),
                previous_focus: RefCell::default(),
                shown: Cell::new(false),
            }
        }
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
                        d.emit_by_name::<()>("response", &[&RESPONSE_DELETE_EVENT]);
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

/// app_dialog_get_type()
#[no_mangle]
pub extern "C" fn app_dialog_get_type() -> glib::ffi::GType {
    adopt();
    use glib::translate::IntoGlib;
    AppDialog::static_type().into_glib()
}

/// The dialog of a C pointer, None (and the critical of
/// g_return_val_if_fail()) when it is not one
unsafe fn dialog_of(ptr: *mut c_void, function: &CStr) -> Option<Borrowed<AppDialog>> {
    adopt();
    let ok = !ptr.is_null()
        && gobject::g_type_check_instance_is_a(ptr as *mut gobject::GTypeInstance, app_dialog_get_type()) != 0;
    if !ok {
        g_return_if_fail_warning(null_mut::<c_char>(), function.as_ptr(), c"APP_IS_DIALOG(dialog)".as_ptr());
        return None;
    }
    Some(borrow_dialog(ptr))
}

/// A dialog C passes in, borrowed: no reference taken
unsafe fn borrow_dialog(ptr: *mut c_void) -> Borrowed<AppDialog> {
    from_glib_borrow(ptr as *mut <AppDialog as glib::object::ObjectType>::GlibType)
}

/// The dialogs shown over an overlay, bottom first (not referenced: the
/// overlay holds them)
type Stack = Vec<*mut c_void>;

unsafe extern "C" fn stack_free(p: *mut c_void) {
    drop(Box::from_raw(p as *mut Stack));
}

fn stack_of(overlay: &gtk4::Overlay) -> Option<&'static mut Stack> {
    let p = get_data_ptr(overlay, STACK_KEY) as *mut Stack;
    // SAFETY: set below, freed with the overlay
    unsafe { p.as_mut() }
}

fn stack_mut(overlay: &gtk4::Overlay) -> &'static mut Stack {
    if stack_of(overlay).is_none() {
        let b: Box<Stack> = Box::default();
        set_data_full(overlay, STACK_KEY, Box::into_raw(b).cast(), Some(stack_free));
    }
    stack_of(overlay).unwrap()
}

/// Overlay to use as the main window's child, around its content
///
/// # Safety
/// `content` is NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn app_dialog_window_overlay_new(content: *mut GtkWidget) -> *mut GtkWidget {
    adopt();
    let overlay = gtk4::Overlay::new();
    overlay.set_widget_name("dialog-overlay");
    gtk4::ffi::gtk_overlay_set_child(overlay.to_glib_none().0, content);
    to_c(overlay)
}

/// The window's dialog overlay, None when its child is not an overlay
unsafe fn window_overlay(window: *mut GtkWindow) -> Option<gtk4::Overlay> {
    if window.is_null() {
        return None;
    }
    let child = gtk4::ffi::gtk_window_get_child(window);
    if child.is_null() {
        return None;
    }
    let w: Borrowed<gtk4::Widget> = from_glib_borrow(child);
    w.downcast_ref::<gtk4::Overlay>().cloned()
}

fn stack_is_open(overlay: Option<&gtk4::Overlay>) -> bool {
    overlay.and_then(stack_of).is_some_and(|s| !s.is_empty())
}

/// TRUE while a dialog is shown over this window
///
/// # Safety
/// `window` is NULL or a GtkWindow.
#[no_mangle]
pub unsafe extern "C" fn app_dialog_is_open(window: *mut GtkWindow) -> c_int {
    adopt();
    stack_is_open(window_overlay(window).as_ref()) as c_int
}

/// Answer the topmost dialog of the window with APP_RESPONSE_DELETE_EVENT
///
/// # Safety
/// `window` is NULL or a GtkWindow.
#[no_mangle]
pub unsafe extern "C" fn app_dialog_dismiss_top(window: *mut GtkWindow) {
    adopt();
    let top = window_overlay(window).as_ref().and_then(stack_of).and_then(|s| s.last().copied());
    if let Some(top) = top {
        app_dialog_response(top, RESPONSE_DELETE_EVENT);
    }
}

/// Only the topmost layer takes focus and clicks: the window content while
/// no dialog is shown, otherwise the last dialog
fn update_interactive_layer(overlay: &gtk4::Overlay) {
    let stack: Stack = stack_of(overlay).map(|s| s.clone()).unwrap_or_default();
    let content_active = stack.is_empty();
    if let Some(content) = overlay.child() {
        content.set_can_focus(content_active);
        content.set_can_target(content_active);
    }
    for (i, &d) in stack.iter().enumerate() {
        let top = i + 1 == stack.len();
        // SAFETY: a dialog the overlay holds
        unsafe {
            gtk4::ffi::gtk_widget_set_can_focus(d.cast(), top as c_int);
            gtk4::ffi::gtk_widget_set_can_target(d.cast(), top as c_int);
        }
    }
}

/// A new dialog for window parent, without buttons, owned by the caller
/// (not floating) until presented
///
/// # Safety
/// `title` is NULL or a C string; `parent` NULL or a GtkWindow.
#[no_mangle]
pub unsafe extern "C" fn app_dialog_new_empty(title: *const c_char, parent: *mut GtkWindow) -> *mut GtkWidget {
    adopt();
    let dialog: AppDialog = glib::Object::new();
    let imp = dialog.imp();
    imp.window.set(parent);
    if crate::glib::cstr(title).is_some_and(|t| !t.is_empty()) {
        let label = imp.title.get().unwrap();
        gtk4::ffi::gtk_label_set_text(label.to_glib_none().0, title);
        label.set_visible(true);
    }
    // The reference the caller owns (gtk4-rs sank the floating one)
    let ptr: *mut gobject::GObject = dialog.upcast::<glib::Object>().into_glib_ptr();
    ptr.cast()
}

/// Vertical box above the buttons, where the caller puts its widgets
///
/// # Safety
/// `dialog` is a pointer.
#[no_mangle]
pub unsafe extern "C" fn app_dialog_get_content_area(dialog: *mut c_void) -> *mut GtkWidget {
    let Some(d) = dialog_of(dialog, c"app_dialog_get_content_area") else { return null_mut() };
    d.imp().content_area.get().unwrap().upcast_ref::<gtk4::Widget>().to_glib_none().0
}

/// Add a button (label with mnemonic) emitting response when clicked
///
/// # Safety
/// `dialog` is a pointer; label a C string.
#[no_mangle]
pub unsafe extern "C" fn app_dialog_add_button(dialog: *mut c_void, label: *const c_char, response: c_int) -> *mut GtkWidget {
    let Some(d) = dialog_of(dialog, c"app_dialog_add_button") else { return null_mut() };
    let button: Borrowed<gtk4::Button> = from_glib_borrow(gtk4::ffi::gtk_button_new_with_mnemonic(label) as *mut gtk4::ffi::GtkButton);
    set_data_ptr(&*button, RESPONSE_KEY, response as isize as *mut c_void);
    let weak = d.downgrade();
    button.connect_clicked(move |b| {
        let r = get_data_ptr(b, RESPONSE_KEY) as isize as c_int;
        if let Some(d) = weak.upgrade() {
            d.emit_by_name::<()>("response", &[&r]);
        }
    });
    // The action area sinks the floating reference
    d.imp().action_area.get().unwrap().append(&*button);
    button.upcast_ref::<gtk4::Widget>().to_glib_none().0
}

/// The button of response, NULL when none
fn widget_for_response(d: &AppDialog, response: c_int) -> *mut GtkWidget {
    let mut child = d.imp().action_area.get().unwrap().first_child();
    while let Some(c) = child {
        if get_data_ptr(&c, RESPONSE_KEY) as isize as c_int == response {
            return c.to_glib_none().0;
        }
        child = c.next_sibling();
    }
    null_mut()
}

///
/// # Safety
/// `dialog` is a pointer.
#[no_mangle]
pub unsafe extern "C" fn app_dialog_get_widget_for_response(dialog: *mut c_void, response: c_int) -> *mut GtkWidget {
    let Some(d) = dialog_of(dialog, c"app_dialog_get_widget_for_response") else { return null_mut() };
    widget_for_response(&d, response)
}

/// The default button is the primary one (blue), unless it only dismisses
/// the dialog (destructive confirmations default to Cancel)
fn is_dismiss_response(response: c_int) -> bool {
    matches!(response, RESPONSE_CANCEL | RESPONSE_NO | RESPONSE_REJECT | RESPONSE_DELETE_EVENT)
}

/// Button activated by Enter (in entries with activates-default)
///
/// # Safety
/// `dialog` is a pointer.
#[no_mangle]
pub unsafe extern "C" fn app_dialog_set_default_response(dialog: *mut c_void, response: c_int) {
    let Some(d) = dialog_of(dialog, c"app_dialog_set_default_response") else { return };
    let imp = d.imp();
    let old = imp.default_button.get();
    if !old.is_null() {
        let old: Borrowed<gtk4::Widget> = from_glib_borrow(old);
        if !get_data_ptr(&*old, AUTO_SUGGESTED).is_null() {
            old.remove_css_class("suggested-action");
            set_data_ptr(&*old, AUTO_SUGGESTED, null_mut());
        }
    }
    let b = widget_for_response(&d, response);
    imp.default_button.set(b);
    if !b.is_null() {
        let w: Borrowed<gtk4::Widget> = from_glib_borrow(b);
        if !is_dismiss_response(response) && !w.has_css_class("destructive-action") && !w.has_css_class("suggested-action") {
            w.add_css_class("suggested-action");
            set_data_ptr(&*w, AUTO_SUGGESTED, 1 as *mut c_void);
        }
    }
    if imp.shown.get() && !imp.window.get().is_null() {
        gtk4::ffi::gtk_window_set_default_widget(imp.window.get(), b);
    }
}

/// Minimum card width in pixels
///
/// # Safety
/// `dialog` is a pointer.
#[no_mangle]
pub unsafe extern "C" fn app_dialog_set_width(dialog: *mut c_void, width: c_int) {
    let Some(d) = dialog_of(dialog, c"app_dialog_set_width") else { return };
    d.imp().card.get().unwrap().set_size_request(width, -1);
}

/// Emit "response"
///
/// # Safety
/// `dialog` is a pointer.
#[no_mangle]
pub unsafe extern "C" fn app_dialog_response(dialog: *mut c_void, response: c_int) {
    let Some(d) = dialog_of(dialog, c"app_dialog_response") else { return };
    d.emit_by_name::<()>("response", &[&response]);
}

/// First focusable widget of the card: an entry or the default button
fn focus_first(d: &AppDialog) {
    let imp = d.imp();
    if !imp.card.get().unwrap().child_focus(gtk4::DirectionType::TabForward) && !imp.default_button.get().is_null() {
        // SAFETY: a child of the dialog
        unsafe { gtk4::ffi::gtk_widget_grab_focus(imp.default_button.get()) };
    }
}

/// Show the dialog over its window and move the focus into it
///
/// # Safety
/// `dialog` is a pointer.
#[no_mangle]
pub unsafe extern "C" fn app_dialog_present(dialog: *mut c_void) {
    let Some(d) = dialog_of(dialog, c"app_dialog_present") else { return };
    let imp = d.imp();
    let overlay = window_overlay(imp.window.get());
    if imp.shown.get() {
        return;
    }
    let Some(overlay) = overlay else {
        g_log(
            null_mut::<c_char>(),
            LOG_LEVEL_CRITICAL,
            c"%s".as_ptr(),
            c"app_dialog_present: the parent window has no dialog overlay (see app_dialog_window_overlay_new())".as_ptr(),
        );
        return;
    };
    imp.shown.set(true);

    let focus = gtk4::ffi::gtk_window_get_focus(imp.window.get());
    if !focus.is_null() {
        let f: Borrowed<gtk4::Widget> = from_glib_borrow(focus);
        imp.previous_focus.replace(f.downgrade());
    }

    gtk4::ffi::gtk_overlay_add_overlay(overlay.to_glib_none().0, dialog.cast());
    // Now owned by the overlay
    gobject::g_object_unref(dialog.cast());
    stack_mut(&overlay).push(dialog);
    update_interactive_layer(&overlay);

    gtk4::ffi::gtk_window_set_default_widget(imp.window.get(), imp.default_button.get());
    focus_first(&d);
}

/// Remove the dialog and give the focus back to where it was
///
/// # Safety
/// `dialog` is a pointer.
#[no_mangle]
pub unsafe extern "C" fn app_dialog_destroy(dialog: *mut c_void) {
    let Some(d) = dialog_of(dialog, c"app_dialog_destroy") else { return };
    let imp = d.imp();
    if !imp.shown.get() {
        // Never presented: drop the caller's reference
        gobject::g_object_unref(dialog.cast());
        return;
    }
    let window = imp.window.get();
    let overlay = window_overlay(window);
    let previous = imp.previous_focus.borrow().upgrade();
    imp.shown.set(false);
    let Some(overlay) = overlay else { return };
    let stack = stack_mut(&overlay);
    if let Some(i) = stack.iter().position(|&p| p == dialog) {
        stack.remove(i);
    }
    let below = stack.last().copied();
    update_interactive_layer(&overlay);

    // The dialog below (if any) gets Enter and the focus back
    let below: Option<Borrowed<AppDialog>> = below.map(|b| borrow_dialog(b));
    gtk4::ffi::gtk_window_set_default_widget(window, below.as_ref().map_or(null_mut(), |b| b.imp().default_button.get()));
    // The focus leaves the dialog before it goes: on Windows, an entry
    // finalized while focused leaves its input method context behind, and
    // the next window message crashes in it
    let in_window = previous
        .as_ref()
        .is_some_and(|p| gtk4::ffi::gtk_widget_get_root(p.to_glib_none().0) as *mut c_void == window as *mut c_void);
    if in_window {
        previous.as_ref().unwrap().grab_focus();
    } else if let Some(b) = &below {
        focus_first(b);
    } else {
        gtk4::ffi::gtk_window_set_focus(window, null_mut());
    }
    drop(previous);
    drop(below);
    // May finalize the dialog
    gtk4::ffi::gtk_overlay_remove_overlay(overlay.to_glib_none().0, dialog.cast());
}

/// Present the dialog, focus `focus` (if not NULL) and wait in a nested
/// main loop until a response is chosen. Returns it; the caller destroys
/// the dialog.
///
/// # Safety
/// `dialog` is a pointer; focus NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn app_dialog_run(dialog: *mut c_void, focus: *mut GtkWidget) -> c_int {
    let Some(d) = dialog_of(dialog, c"app_dialog_run") else { return RESPONSE_NONE };
    let main_loop = glib::MainLoop::new(None, false);
    let response = std::rc::Rc::new(std::cell::Cell::new(RESPONSE_NONE));
    let d: AppDialog = (*d).clone();
    let id = {
        let (main_loop, response) = (main_loop.clone(), response.clone());
        d.connect_local("response", false, move |args| {
            response.set(args[1].get::<i32>().unwrap_or(RESPONSE_NONE));
            if main_loop.is_running() {
                main_loop.quit();
            }
            None
        })
    };
    app_dialog_present(dialog);
    if !focus.is_null() {
        gtk4::ffi::gtk_widget_grab_focus(focus);
    }
    main_loop.run();
    d.disconnect(id);
    drop(d);
    response.get()
}
