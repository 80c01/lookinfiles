//! For the suites of the editor modes: a mode state of their own, planted
//! in a tab and still read and written by the suite.

use lookin::core::app_types::{EditorTab, Tab};
use lookin::editor::editor_modes_private::{mode_state, mode_state_put, EditorModeState, ModeState};
use std::cell::RefCell;
use std::rc::Rc;

/// The address of the mode state of tab (NULL: none), for the suites that
/// read and write it between two calls of the module under test
pub fn mode_state_ptr(tab: &Tab) -> *mut EditorModeState {
    mode_state(tab).map_or(std::ptr::null_mut(), |s| s.as_ptr())
}

/// A mode state shared by the suite (it derefs to it) and the tabs it is
/// planted in
pub struct Planted(ModeState);

impl Planted {
    /// An empty state (no tab, no application, no widget)
    pub fn new() -> Planted {
        Planted(Rc::new(RefCell::new(EditorModeState::default())))
    }

    /// Make it the mode state of tab
    pub fn plant(&self, tab: &EditorTab) {
        mode_state_put(tab, self.0.clone());
    }

    /// Its address, the one mode_state_ptr() gives for a tab it is planted in
    pub fn ptr(&self) -> *mut EditorModeState {
        self.0.as_ptr()
    }
}

impl std::ops::Deref for Planted {
    type Target = EditorModeState;

    fn deref(&self) -> &EditorModeState {
        // SAFETY: the suites run on one thread and keep no reference across
        // a call of the module under test that changes the state
        unsafe { &*self.0.as_ptr() }
    }
}

impl std::ops::DerefMut for Planted {
    fn deref_mut(&mut self) -> &mut EditorModeState {
        // SAFETY: as for deref()
        unsafe { &mut *self.0.as_ptr() }
    }
}
