//! The icon picker of dialogs (widgets/icon_picker.rs): a grid of toggle
//! buttons, one per theme glyph (icons.rs), exactly one active.
//!
//! Its API: `new()` and `icon()`.

#![forbid(unsafe_code)]

use crate::gtk_glue;
use crate::theme::icons::glyph_image;
use gtk4::prelude::*;
use std::cell::Cell;
use std::ffi::CStr;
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
