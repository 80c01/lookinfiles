//! icon_picker: the grid of toggle buttons, the selected icon (the very
//! string of the list given), the callback on a change.

use crate::support::display::no_display;
use crate::support::Suite;
use gtk4::prelude::*;
use lookin::widgets::icon_picker::{icon, new, IconPickerCallback};
use std::cell::RefCell;
use std::ffi::CStr;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "icon_picker",
    display: true,
    cases: &[("layout", layout), ("none_selected", none_selected), ("choose", choose)],
    ..Suite::BASE
};

const ICONS: [&CStr; 13] = [
    c"folder",
    c"notebook",
    c"trash",
    c"home",
    c"root",
    c"canvas",
    c"image",
    c"note",
    c"tip",
    c"author",
    c"link",
    c"remote",
    c"missing",
];

fn nth_button(grid: &gtk4::Grid, n: usize) -> gtk4::ToggleButton {
    let mut c = grid.first_child();
    for _ in 0..n {
        c = c.and_then(|c| c.next_sibling());
    }
    c.and_downcast::<gtk4::ToggleButton>().expect("a toggle button")
}

fn active(grid: &gtk4::Grid, n: usize) -> bool {
    nth_button(grid, n).is_active()
}

fn set_active(grid: &gtk4::Grid, n: usize, on: bool) {
    nth_button(grid, n).set_active(on);
}

/// The icon chosen, as a pointer: the very string of the list
fn icon_ptr(grid: &gtk4::Grid) -> Option<*const std::ffi::c_char> {
    icon(grid).map(CStr::as_ptr)
}

fn layout() {
    if no_display() {
        return;
    }
    let grid = new(&ICONS, Some(c"trash"), None);
    assert_eq!(grid.row_spacing(), 4);
    assert_eq!(grid.column_spacing(), 4);
    // Eleven a row: the 12th icon starts the second row
    assert_eq!(grid.query_child(&nth_button(&grid, 11)), (0, 1, 1, 1));
    assert_eq!(grid.query_child(&nth_button(&grid, 10)), (10, 0, 1, 1));
    assert!(nth_button(&grid, 12).next_sibling().is_none());
    assert!(nth_button(&grid, 0).child().is_some_and(|c| c.is::<gtk4::Image>()));
    assert_eq!(icon_ptr(&grid), Some(ICONS[2].as_ptr()));
    assert!(active(&grid, 2));
    assert!(!active(&grid, 0));
}

fn none_selected() {
    if no_display() {
        return;
    }
    assert!(icon(&new(&ICONS, Some(c"no-such-icon"), None)).is_none());
    assert!(icon(&new(&ICONS, None, None)).is_none());
    let grid = new(&[], Some(c"folder"), None);
    assert!(grid.first_child().is_none());
    assert!(icon(&grid).is_none());
    assert!(icon(&gtk4::Label::new(None)).is_none());
}

fn choose() {
    if no_display() {
        return;
    }
    let calls = Rc::new(RefCell::new(String::new()));
    let seen = calls.clone();
    let cb: IconPickerCallback = Box::new(move |i| seen.borrow_mut().push_str(&format!("{}:d ", i.to_str().unwrap())));
    let grid = new(&ICONS, Some(c"folder"), Some(cb));
    set_active(&grid, 7, true);
    assert_eq!(icon_ptr(&grid), Some(ICONS[7].as_ptr()));
    // One group: the previous one goes off
    assert!(!active(&grid, 0));
    // Turning the active one off chooses nothing, keeps the icon
    set_active(&grid, 7, false);
    assert_eq!(icon_ptr(&grid), Some(ICONS[7].as_ptr()));
    set_active(&grid, 12, true);
    assert_eq!(*calls.borrow(), "note:d missing:d ");
    // Without a callback
    let grid = new(&ICONS, None, None);
    set_active(&grid, 1, true);
    assert_eq!(icon_ptr(&grid), Some(ICONS[1].as_ptr()));
    assert_eq!(*calls.borrow(), "note:d missing:d ");
}
