//! The constants of the editor headers (editor/editor.rs,
//! editor/editor_modes.rs, core/app_types.rs) the Rust editor
//! modules share.

#![forbid(unsafe_code)]

use crate::core::app_types::{App, Editors};
use crate::core::app_types::{AppData, EditorTab, Tab};
use gtk4::prelude::*;

/// EDIT_MAX_BYTES: the editing size cap
pub const EDIT_MAX_BYTES: i64 = 2 * 1024 * 1024;

/// Where a tab moves, or splits
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorMoveDirection {
    Right,
    Left,
    Up,
    Down,
}

/// What a command of the menu of a tab does
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TabAction {
    MoveRight,
    MoveLeft,
    MoveUp,
    MoveDown,
    Close,
    ModeNotepad,
    ModeEmacs,
    ModeVim,
    LineNumbers,
    Wrap,
    Tagbar,
    Minimap,
    SplitRight,
    SplitDown,
    CopyName,
    CopyRelative,
    CopyPath,
    PreviewUpdates,
    Reload,
    CompareSaved,
    CompareHead,
    CompareSelect,
    CompareWith,
    PageExtra,
}

/// A change of the case of a text
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CaseChange {
    Lower,
    Upper,
    Toggle,
    Capitalize,
}

impl EditorTab {
    /// The name of a tab (its file's base name, a buffer's name)
    pub fn name(&self) -> Option<Vec<u8>> {
        self.name.get()
    }

    /// The application of a tab (None for one made without)
    pub fn app(&self) -> Option<App> {
        self.app.get()
    }

    /// The path of a tab's file (None for a buffer without one)
    pub fn path(&self) -> Option<Vec<u8>> {
        self.path.get()
    }

    /// The path of a tab's file, else its name (a buffer's)
    pub fn path_or_name(&self) -> Option<Vec<u8>> {
        if self.path.is_set() {
            self.path.get()
        } else {
            self.name.get()
        }
    }

    /// The text buffer of a tab
    pub fn buffer(&self) -> Option<gtk4::TextBuffer> {
        self.buffer.get()
    }

    /// Whether tab has changes its file does not have: not a buffer without a
    /// file (*scratch*); a note only when it could not be saved by itself
    pub fn is_unsaved(&self) -> bool {
        (!self.is_buffer.get() || self.path.is_set()) && self.buffer().is_some_and(|b| b.is_modified())
    }

    /// The text view of a tab
    pub fn view(&self) -> Option<gtk4::TextView> {
        self.view.get()
    }
}

impl Editors {
    /// The editor tabs of the application, in app.editors.tabs order (a snapshot)
    pub fn open_tabs(&self) -> Vec<Tab> {
        self.tabs.borrow().clone()
    }
}

impl EditorTab {
    /// The minimap of a tab (None without one)
    pub fn minimap(&self) -> Option<gtk4::Widget> {
        self.minimap.get().and_downcast()
    }

    /// The container of a tab (its page's widget; None without one)
    pub fn container(&self) -> Option<gtk4::Widget> {
        self.container.get().and_downcast()
    }
}

impl Editors {
    /// Whether tab is one of the application's open tabs
    pub fn tab_alive(&self, tab: &EditorTab) -> bool {
        self.tabs.borrow().iter().any(|t| std::ptr::eq(std::rc::Rc::as_ptr(t), tab))
    }
}

/// Whether tab is open in the current workspace or another one
pub fn tab_open_anywhere(app: App, tab: &EditorTab) -> bool {
    let a: &AppData = app;
    let listed =
        |l: &std::cell::RefCell<Vec<Tab>>| l.borrow().iter().any(|t| std::ptr::eq(std::rc::Rc::as_ptr(t), tab));
    listed(&a.editors.tabs)
        || (0..a.workspaces.count.get())
            .any(|i| i != a.workspaces.current.get() && listed(&a.workspaces.layouts[i as usize].editors))
}

/// The window of the application app (None: none)
pub fn app_window(app: App) -> Option<gtk4::Window> {
    app.frame.window.get()
}

/// The application's current folder (app.explorer.base_dir; None: none)
pub fn app_base_dir(app: App) -> Option<Vec<u8>> {
    app.explorer.base_dir.get()
}

impl EditorTab {
    /// The scrolled window of a tab's view (None without one)
    pub fn scroll(&self) -> Option<gtk4::ScrolledWindow> {
        self.scroll.get()
    }

    /// The final line break of a tab's file ("" for none)
    pub fn final_break(&self) -> Vec<u8> {
        self.final_break.get().map_or(Vec::new(), |b| b.as_bytes().to_vec())
    }
}
