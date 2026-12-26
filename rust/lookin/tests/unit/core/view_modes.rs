//! The choices of the window: the numbers the session file keeps, the order
//! of the sort button.

use crate::support::Suite;
use lookin::core::view_modes::{SidebarView, SortMode};

pub const SUITE: Suite = Suite {
    name: "view_modes",
    display: false,
    cases: &[("stored_numbers", stored_numbers), ("next_sort", next_sort)],
    ..Suite::BASE
};

/// session.ini keeps them as numbers: they must never change
fn stored_numbers() {
    let views =
        [SidebarView::Files, SidebarView::Bookmarks, SidebarView::Notes, SidebarView::Remote, SidebarView::Games];
    for (i, view) in views.into_iter().enumerate() {
        assert_eq!(view as usize, i);
        assert_eq!(SidebarView::from_index(i as i32), Some(view));
    }
    let sorts = [SortMode::Name, SortMode::Date, SortMode::Size, SortMode::Ext];
    for (i, sort) in sorts.into_iter().enumerate() {
        assert_eq!(sort as usize, i);
        assert_eq!(SortMode::from_index(i as i32), Some(sort));
    }
    for wrong in [-1, 5, i32::MAX, i32::MIN] {
        assert_eq!(SidebarView::from_index(wrong), None);
        assert_eq!(SortMode::from_index(wrong), None);
    }
    assert_eq!(SortMode::from_index(4), None);
}

fn next_sort() {
    assert_eq!(SortMode::Name.next(), SortMode::Date);
    assert_eq!(SortMode::Date.next(), SortMode::Size);
    assert_eq!(SortMode::Size.next(), SortMode::Ext);
    assert_eq!(SortMode::Ext.next(), SortMode::Name);
}
