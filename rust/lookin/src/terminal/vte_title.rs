//! The xterm title of a VTE terminal (terminal/vte_title.rs):
//! vte_terminal_get_termprop_string_by_id(), of VTE 0.78 (the C used it when
//! built with 0.78 or later: VTE_CHECK_VERSION), looked up in the VTE the
//! program runs with.

use crate::glib::cstr;
use gtk4::glib::translate::ToGlibPtr;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

/// VTE_PROPERTY_ID_XTERM_TITLE of VTE
const VTE_PROPERTY_ID_XTERM_TITLE: c_int = 2;

type TermpropString = unsafe extern "C" fn(*mut vte4::ffi::VteTerminal, c_int, *mut usize) -> *const c_char;

/// The function, None before VTE 0.78
fn termprop_string() -> Option<TermpropString> {
    thread_local!(static FOUND: Cell<Option<Option<TermpropString>>> = const { Cell::new(None) });
    FOUND.with(|f| {
        if f.get().is_none() {
            // SAFETY: a symbol of the process, of that type when present
            let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"vte_terminal_get_termprop_string_by_id".as_ptr()) };
            f.set(Some(if p.is_null() {
                None
            } else {
                // SAFETY: the function of vteterminal.h
                Some(unsafe { std::mem::transmute::<*mut c_void, TermpropString>(p) })
            }));
        }
        f.get().flatten()
    })
}

/// VTE tells the xterm title (0.78 or later; before, the tabs keep
/// "Terminal")
pub fn vte_has_title() -> bool {
    termprop_string().is_some()
}

/// The title the shell set, None without one
pub fn vte_title(term: &vte4::Terminal) -> Option<Vec<u8>> {
    let get = termprop_string()?;
    // SAFETY: a live terminal; the title is copied at once
    unsafe { cstr(get(term.to_glib_none().0, VTE_PROPERTY_ID_XTERM_TITLE, null_mut())).map(<[u8]>::to_vec) }
}
