//! The + button of the tab bars and its menu of new tabs
//! (src/chrome/new_tab_menu.h).
//!
//! Written on the C API of GTK, as the C was.

use crate::chrome::diagnostics_tab::diagnostics_tab_show;
use crate::chrome::launcher_tab::launcher_tab_open;
use crate::core::app_types::AppData;
use crate::editor::editor::editor_open_untitled;
use crate::editor::editor_notebooks::editor_set_notebook_hook;
use crate::gettext::tr_static;
#[cfg(have_vte)]
use crate::terminal::terminal::terminal_add_tab;
use crate::widgets::add_button::add_button_new;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_void, CStr};
use std::ptr::null;

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const NOTEBOOK_KEY: &CStr = c"lookin-new-tab-notebook";
const KIND_KEY: &CStr = c"lookin-new-tab-kind";

// NewTabKind
const NEW_TAB_APPLICATION: usize = 0;
const NEW_TAB_EDITOR: usize = 1;
const NEW_TAB_TERMINAL: usize = 2;
const NEW_TAB_DIAGNOSTICS: usize = 3;

unsafe fn open_new_tab(app: *mut AppData, nb: *mut gtk::GtkNotebook, kind: usize) {
    match kind {
        NEW_TAB_APPLICATION => launcher_tab_open(app, nb),
        NEW_TAB_EDITOR => {
            // In the mode of the Preferences; the other modes are in Applications
            editor_open_untitled(app, nb, (*app).default_editor_mode);
        }
        NEW_TAB_TERMINAL => {
            #[cfg(have_vte)]
            gtk::gtk_widget_grab_focus(terminal_add_tab(app, nb.cast()));
        }
        NEW_TAB_DIAGNOSTICS => diagnostics_tab_show(app, null()),
        _ => {}
    }
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

unsafe extern "C" fn on_item_clicked(item: *mut gtk::GtkButton, data: *mut c_void) {
    let app = data as *mut AppData;
    let popover = gtk::gtk_widget_get_ancestor(item.cast(), gtk::gtk_popover_get_type());
    let nb = gobject::g_object_get_data(item.cast(), NOTEBOOK_KEY.as_ptr()) as *mut gtk::GtkNotebook;
    let kind = gobject::g_object_get_data(item.cast(), KIND_KEY.as_ptr()) as usize;
    // The notebook is referenced: it may go while the menu is open
    gobject::g_object_ref(nb.cast());
    if !popover.is_null() {
        gtk::gtk_popover_popdown(popover.cast());
    }
    if !gtk::gtk_widget_get_root(nb.cast()).is_null() {
        open_new_tab(app, nb, kind);
    }
    gobject::g_object_unref(nb.cast());
}

unsafe fn menu_item(b: *mut Widget, app: *mut AppData, nb: *mut gtk::GtkNotebook, label: *const c_char, kind: usize,
                    available: bool, missing: *const c_char) {
    let item = gtk::gtk_button_new();
    gtk::gtk_widget_set_name(item, c"tab-context-btn".as_ptr());
    gtk::gtk_button_set_has_frame(item.cast(), FALSE);
    let text = gtk::gtk_label_new(label);
    gtk::gtk_label_set_xalign(text.cast(), 0.0);
    gtk::gtk_button_set_child(item.cast(), text);
    gobject::g_object_set_data(item.cast(), NOTEBOOK_KEY.as_ptr(), nb.cast());
    gobject::g_object_set_data(item.cast(), KIND_KEY.as_ptr(), kind as *mut c_void);
    connect(item.cast(), c"clicked", on_item_clicked as ClickedHandler as *const (), app.cast());
    if !available {
        gtk::gtk_widget_set_sensitive(item, FALSE);
        gtk::gtk_widget_set_tooltip_text(item, missing);
    }
    gtk::gtk_box_append(b.cast(), item);
}

unsafe extern "C" fn unparent_popover(popover: *mut c_void) -> Gboolean {
    let popover = popover as *mut Widget;
    if !gtk::gtk_widget_get_parent(popover).is_null() {
        gtk::gtk_widget_unparent(popover);
    }
    gobject::g_object_unref(popover.cast());
    FALSE
}

unsafe extern "C" fn on_popover_closed(popover: *mut Widget) {
    // At idle: "closed" comes from inside gtk_popover_popdown(), which still
    // uses the popover after it (an item's click pops it down)
    gobject::g_object_ref(popover.cast());
    gffi::g_idle_add(Some(unparent_popover), popover.cast());
}

unsafe extern "C" fn on_plus_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let app = data as *mut AppData;
    let nb = gobject::g_object_get_data(button.cast(), NOTEBOOK_KEY.as_ptr()) as *mut gtk::GtkNotebook;
    let has_terminal = cfg!(have_vte);
    let popover = gtk::gtk_popover_new();
    gtk::gtk_widget_set_parent(popover, button.cast());
    gtk::gtk_popover_set_has_arrow(popover.cast(), TRUE);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    let b = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    gtk::gtk_widget_set_margin_start(b, 4);
    gtk::gtk_widget_set_margin_end(b, 4);
    menu_item(b, app, nb, tr_static("Applications"), NEW_TAB_APPLICATION, true, null());
    menu_item(b, app, nb, tr_static("Editor"), NEW_TAB_EDITOR, true, null());
    menu_item(b, app, nb, tr_static("Terminal"), NEW_TAB_TERMINAL, has_terminal, tr_static("Needs VTE for GTK 4"));
    menu_item(b, app, nb, tr_static("Diagnostics"), NEW_TAB_DIAGNOSTICS, true, null());
    gtk::gtk_popover_set_child(popover.cast(), b);
    let closed = on_popover_closed as unsafe extern "C" fn(*mut Widget);
    gobject::g_signal_connect_data(popover.cast(), c"closed".as_ptr(),
                                   Some(std::mem::transmute::<unsafe extern "C" fn(*mut Widget), unsafe extern "C" fn()>(closed)),
                                   popover.cast(), None, gobject::G_CONNECT_SWAPPED);
    gtk::gtk_popover_popup(popover.cast());
}

/// # Safety
/// `app` NULL or the application, `nb` NULL or a notebook.
#[no_mangle]
pub unsafe extern "C" fn new_tab_menu_attach(app: *mut AppData, nb: *mut gtk::GtkNotebook) {
    if app.is_null() || nb.is_null() {
        return;
    }
    // The + of the workspace switcher
    let button = add_button_new(tr_static("New Tab"));
    gtk::gtk_widget_set_name(button, c"tab-new-btn".as_ptr());
    gtk::gtk_widget_set_focusable(button, FALSE);
    gobject::g_object_set_data(button.cast(), NOTEBOOK_KEY.as_ptr(), nb.cast());
    connect(button.cast(), c"clicked", on_plus_clicked as ClickedHandler as *const (), app.cast());
    gtk::gtk_notebook_set_action_widget(nb, button, gtk::GTK_PACK_END);
}

/// # Safety
/// No requirement.
#[no_mangle]
pub unsafe extern "C" fn new_tab_menu_init() {
    editor_set_notebook_hook(Some(new_tab_menu_attach));
}
