//! For the suites of the editor modes: a mode state of their own, planted
//! in a tab and still read and written by the suite.

use lookin::core::app_types::{EditorTab, Tab};
use lookin::editor::editor_modes_private::{mode_state, mode_state_put, EditorModeState, ModeState};
use std::cell::RefCell;
use std::rc::Rc;

/// A widget of a planted state, as its mode built it
macro_rules! part {
    ($st:ident.$field:ident) => {
        $st.$field.clone().expect("built")
    };
}
pub(crate) use part;

thread_local! {
    static MESSAGES: gtk4::Label = gtk4::Label::new(None);
}

/// The message label the suites share (Planted::reset())
pub fn message_label() -> gtk4::Label {
    MESSAGES.with(Clone::clone)
}

/// A mode state shared by the suite (it derefs to it) and the tabs it is
/// planted in
pub struct Planted(ModeState);

impl Planted {
    /// An empty state (no tab, no application, no widget)
    pub fn new() -> Planted {
        Planted(Rc::new(RefCell::new(EditorModeState::default())))
    }

    /// The mode state of tab, made by the program
    pub fn of(tab: &Tab) -> Planted {
        Planted(mode_state(tab).expect("a mode state"))
    }

    /// Make it the mode state of tab
    pub fn plant(&self, tab: &EditorTab) {
        mode_state_put(tab, self.0.clone());
    }

    /// The state itself, shared
    pub fn state(&self) -> ModeState {
        self.0.clone()
    }

    /// Change it
    pub fn edit(&self, f: impl FnOnce(&mut EditorModeState)) {
        f(&mut self.0.borrow_mut());
    }

    /// An empty state of tab again, its messages (Notepad's status, Emacs'
    /// echo, Vim's command line) in message_label()
    pub fn reset(&self, tab: &Tab) {
        let label = Some(message_label());
        self.0.replace(EditorModeState {
            tab: Rc::downgrade(tab),
            np_status_label: label.clone(),
            emacs_mb_echo: label.clone(),
            vim_cl_echo: label,
            ..Default::default()
        });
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
