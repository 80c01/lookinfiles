//! The icon picker of dialogs (widgets/icon_picker.rs): a grid of toggle
//! buttons, one per theme glyph (icons.rs), exactly one active.
//!
//! Rust API: `new()` and `icon()`; icon_picker_new() / icon_picker_get_icon()
//! are thin C-shaped wrappers for the callers holding raw pointers.

use crate::gtk_glue::{self, GtkWidget};
use crate::theme::icons::glyph_image;
use gtk4::prelude::*;
use std::cell::Cell;
use std::ffi::{c_char, c_void, CStr};
use std::rc::Rc;

const PER_ROW: i32 = 11;

/// The key of the picker's state on its grid
const STATE_KEY: &str = "icon-picker";

/// A callback of the picker: the icon chosen
pub type IconPickerCallback = Box<dyn Fn(&'static CStr)>;

/// The state of a picker, held by its grid
struct PickerState {
    /// The active icon, one of the names given
    icon: Cell<Option<&'static CStr>>,
    on_changed: Option<IconPickerCallback>,
}

/// A grid of a toggle button per icon (static glyph names), `selected`
/// active (none when absent); on_changed runs when another icon is chosen
pub fn new(icons: &[&'static CStr], selected: Option<&CStr>, on_changed: Option<IconPickerCallback>) -> gtk4::Grid {
    gtk_glue::adopt();
    let grid = gtk4::Grid::new();
    grid.set_row_spacing(4);
    grid.set_column_spacing(4);
    let state = Rc::new(PickerState { icon: Cell::new(None), on_changed });
    gtk_glue::set_rust_data(&grid, STATE_KEY, state.clone());

    let mut group: Option<gtk4::ToggleButton> = None;
    for (i, &icon) in icons.iter().enumerate() {
        let b = gtk4::ToggleButton::new();
        b.set_child(Some(&glyph_image(Some(icon.to_bytes()))));
        match &group {
            Some(g) => b.set_group(Some(g)),
            None => group = Some(b.clone()),
        }
        if selected == Some(icon) {
            b.set_active(true);
            state.icon.set(Some(icon));
        }
        let state = Rc::downgrade(&state);
        b.connect_toggled(move |b| {
            if !b.is_active() {
                return;
            }
            let Some(state) = state.upgrade() else { return };
            state.icon.set(Some(icon));
            if let Some(f) = &state.on_changed {
                f(icon);
            }
        });
        grid.attach(&b, i as i32 % PER_ROW, i as i32 / PER_ROW, 1, 1);
    }
    grid
}

/// The chosen icon (one of the names given), None when none is active or
/// picker is not a picker
pub fn icon(picker: &impl IsA<gtk4::Widget>) -> Option<&'static CStr> {
    gtk_glue::rust_data::<_, PickerState>(picker.upcast_ref::<gtk4::Widget>(), STATE_KEY).and_then(|s| s.icon.get())
}

/// IconPickerChanged
type Changed = unsafe extern "C" fn(icon: *const c_char, data: *mut c_void);

/// new() for C-shaped callers: `icons` a NULL-terminated array of static
/// glyph names; on_changed (may be NULL) gets the chosen name and data
///
/// # Safety
/// `icons` is a NULL-terminated array of static C strings, `selected` NULL
/// or a C string; data lives as long as the picker.
pub unsafe extern "C" fn icon_picker_new(icons: *const *const c_char, selected: *const c_char, on_changed: Option<Changed>, data: *mut c_void) -> *mut GtkWidget {
    let mut names: Vec<&'static CStr> = Vec::new();
    let mut i = 0;
    while !(*icons.add(i)).is_null() {
        names.push(CStr::from_ptr(*icons.add(i)));
        i += 1;
    }
    let selected = if selected.is_null() { None } else { Some(CStr::from_ptr(selected)) };
    let callback = on_changed.map(|f| -> IconPickerCallback {
        // SAFETY: the caller's function and data, alive with the picker
        Box::new(move |icon: &'static CStr| unsafe { f(icon.as_ptr(), data) })
    });
    gtk_glue::to_c(new(&names, selected, callback))
}

/// icon() for C-shaped callers: a string of the icons given, NULL when none
/// is active
///
/// # Safety
/// `picker` is a widget of icon_picker_new().
pub unsafe extern "C" fn icon_picker_get_icon(picker: *mut GtkWidget) -> *const c_char {
    icon(&*gtk_glue::borrow_c(picker)).map_or(std::ptr::null(), CStr::as_ptr)
}
