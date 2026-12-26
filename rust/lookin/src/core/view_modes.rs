//! The choices of the window every layer names: the view of the explorer
//! panel, the order of its listings and the keys of the editors

#![forbid(unsafe_code)]

/// A view of the explorer panel
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SidebarView {
    #[default]
    Files,
    Bookmarks,
    Notes,
    Remote,
    Games,
}

impl SidebarView {
    pub const ALL: [SidebarView; 5] =
        [SidebarView::Files, SidebarView::Bookmarks, SidebarView::Notes, SidebarView::Remote, SidebarView::Games];

    /// The value stored as i, None when there is none
    pub fn from_index(i: i32) -> Option<SidebarView> {
        usize::try_from(i).ok().and_then(|i| Self::ALL.get(i)).copied()
    }
}

/// The order of a listing
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SortMode {
    #[default]
    Name,
    Date,
    Size,
    Ext,
}

impl SortMode {
    pub const ALL: [SortMode; 4] = [SortMode::Name, SortMode::Date, SortMode::Size, SortMode::Ext];

    /// The value stored as i, None when there is none
    pub fn from_index(i: i32) -> Option<SortMode> {
        usize::try_from(i).ok().and_then(|i| Self::ALL.get(i)).copied()
    }

    /// The order after this one, the first after the last
    pub fn next(self) -> SortMode {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }
}

/// The keys an editor follows
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EditorMode {
    #[default]
    Notepad,
    Vim,
    Emacs,
    Orgmode,
}
