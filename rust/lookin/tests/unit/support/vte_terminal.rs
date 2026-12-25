//! A terminal widget for the suites: VTE's, or the built-in terminal where
//! it stands in for VTE (its type takes the same name, VteTerminal)

use gtk4::ffi::GtkWidget;

#[cfg(not(have_builtin_term))]
extern "C" {
    fn vte_terminal_new() -> *mut GtkWidget;
    fn vte_terminal_get_type() -> gtk4::glib::ffi::GType;
}

/// A new terminal, floating as vte_terminal_new() returns it
pub fn terminal_new() -> *mut GtkWidget {
    #[cfg(not(have_builtin_term))]
    // SAFETY: GTK started
    return unsafe { vte_terminal_new() };
    #[cfg(have_builtin_term)]
    {
        use gtk4::glib::translate::IntoGlibPtr;
        use gtk4::prelude::*;
        let w = lookin::terminal::term_widget::Terminal::new().upcast::<gtk4::Widget>();
        // SAFETY: the reference given up, made floating again
        unsafe {
            let p: *mut GtkWidget = w.into_glib_ptr();
            gtk4::glib::gobject_ffi::g_object_force_floating(p.cast());
            p
        }
    }
}

/// The terminal's type
pub fn terminal_type() -> gtk4::glib::ffi::GType {
    #[cfg(not(have_builtin_term))]
    // SAFETY: VTE is linked
    return unsafe { vte_terminal_get_type() };
    #[cfg(have_builtin_term)]
    {
        use gtk4::prelude::*;
        use gtk4::glib::translate::IntoGlib;
        lookin::terminal::term_widget::Terminal::static_type().into_glib()
    }
}

/// Whether w is a terminal
pub fn is_terminal(w: &gtk4::Widget) -> bool {
    use gtk4::glib::translate::from_glib;
    use gtk4::prelude::ObjectExt;
    // SAFETY: a type registered by the call before
    w.type_().is_a(unsafe { from_glib(terminal_type()) })
}
