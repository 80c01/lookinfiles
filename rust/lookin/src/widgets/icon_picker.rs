//! The icon picker of dialogs (src/widgets/icon_picker.h): a grid of toggle
//! buttons, one per theme glyph (icons.h), exactly one active.

use crate::gtk_glue::{self, GtkWidget};
use gtk4::prelude::*;
use std::ffi::{c_char, c_void, CStr};

const PER_ROW: i32 = 11;

/// IconPickerChanged
type Changed = unsafe extern "C" fn(icon: *const c_char, data: *mut c_void);

extern "C" {
    fn glyph_image_new(name: *const c_char) -> *mut GtkWidget;
}

/// The callback of a picker, freed with its grid ("callback")
#[repr(C)]
struct PickerCallback {
    on_changed: Option<Changed>,
    data: *mut c_void,
}

unsafe extern "C" fn callback_free(p: *mut c_void) {
    drop(Box::from_raw(p as *mut PickerCallback));
}

/// A grid of a toggle button per icon (`icons`: NULL-terminated static
/// glyph names), `selected` active (none when absent); on_changed (may be
/// NULL) runs when another icon is chosen
///
/// # Safety
/// `icons` is a NULL-terminated array of static C strings, `selected` NULL
/// or a C string.
#[no_mangle]
pub unsafe extern "C" fn icon_picker_new(icons: *const *const c_char, selected: *const c_char, on_changed: Option<Changed>, data: *mut c_void) -> *mut GtkWidget {
    gtk_glue::adopt();
    let grid = gtk4::Grid::new();
    grid.set_row_spacing(4);
    grid.set_column_spacing(4);
    let cb = Box::into_raw(Box::new(PickerCallback { on_changed, data }));
    gtk_glue::set_data_full(&grid, c"callback", cb.cast(), Some(callback_free));

    let selected = if selected.is_null() { None } else { Some(CStr::from_ptr(selected)) };
    let mut group: Option<gtk4::ToggleButton> = None;
    let mut i = 0;
    while !(*icons.add(i)).is_null() {
        let icon = *icons.add(i);
        let b = gtk4::ToggleButton::new();
        b.set_child(Some(&gtk_glue::take_c(glyph_image_new(icon))));
        gtk_glue::set_data_ptr(&b, c"icon", icon as *mut c_void);
        match &group {
            Some(g) => b.set_group(Some(g)),
            None => group = Some(b.clone()),
        }
        if selected == Some(CStr::from_ptr(icon)) {
            b.set_active(true);
            gtk_glue::set_data_ptr(&grid, c"icon", icon as *mut c_void);
        }
        let picker = grid.downgrade();
        b.connect_toggled(move |b| {
            if !b.is_active() {
                return;
            }
            let Some(picker) = picker.upgrade() else { return };
            let icon = gtk_glue::get_data_ptr(b, c"icon");
            gtk_glue::set_data_ptr(&picker, c"icon", icon);
            let cb = gtk_glue::get_data_ptr(&picker, c"callback") as *const PickerCallback;
            // SAFETY: the callback of the picker lives as long as it
            if let Some(f) = cb.as_ref().and_then(|cb| cb.on_changed) {
                f(icon as *const c_char, (*cb).data);
            }
        });
        grid.attach(&b, i as i32 % PER_ROW, i as i32 / PER_ROW, 1, 1);
        i += 1;
    }
    gtk_glue::to_c(grid)
}

/// The chosen icon (a string of the icons given), NULL when none is active
///
/// # Safety
/// `picker` is a widget of icon_picker_new().
#[no_mangle]
pub unsafe extern "C" fn icon_picker_get_icon(picker: *mut GtkWidget) -> *const c_char {
    gtk_glue::get_data_ptr(&*gtk_glue::borrow_c(picker), c"icon") as *const c_char
}
