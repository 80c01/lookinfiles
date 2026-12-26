//! The keyboard macro of the Emacs mode (C-x ( C-x ) C-x e, F3 F4): the keys
//! recorded, one macro for all the tabs. editor_emacs plays it.
#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::editor::editor_emacs_base::{emacs_echo, is_modifier};
use gtk4::gdk::{Key, ModifierType};
use std::cell::RefCell;

/// A key pressed: its value and modifiers
pub type KeyPress = (Key, ModifierType);

#[derive(Default)]
struct Macro {
    recording: Option<Vec<KeyPress>>,
    last: Vec<KeyPress>,
    playing: bool,
}

thread_local! {
    static MACRO: RefCell<Macro> = RefCell::default();
}

fn with<R>(f: impl FnOnce(&mut Macro) -> R) -> R {
    MACRO.with(|m| f(&mut m.borrow_mut()))
}

/// A key pressed in the text or the minibuffer
pub fn macro_record(keyval: Key, state: ModifierType) {
    with(|m| {
        if let Some(keys) = m.recording.as_mut().filter(|_| !m.playing && !is_modifier(keyval)) {
            keys.push((keyval, state));
        }
    });
}

pub fn macro_recording() -> bool {
    with(|m| m.recording.is_some() && !m.playing)
}

pub fn macro_start(tab: &Tab) {
    if macro_recording() {
        return emacs_echo(tab, "Already defining kbd macro");
    }
    with(|m| m.recording = Some(Vec::new()));
    emacs_echo(tab, "Defining kbd macro...");
}

/// End the macro; typed: how many keys said so (they are not in it)
pub fn macro_stop(tab: &Tab, typed: usize) {
    let Some(mut keys) = with(|m| m.recording.take()) else { return emacs_echo(tab, "Not defining kbd macro") };
    keys.truncate(keys.len().saturating_sub(typed));
    if keys.is_empty() {
        return emacs_echo(tab, "Ignore empty macro");
    }
    with(|m| m.last = keys);
    emacs_echo(tab, "Keyboard macro defined");
}

/// C-g: the macro being recorded is forgotten, the one before stays
pub fn macro_abort() {
    with(|m| {
        if !m.playing {
            m.recording = None;
        }
    });
}

/// The keys to play; None: none, or it is playing (a macro does not call
/// itself). macro_played() ends it
pub fn macro_play() -> Option<Vec<KeyPress>> {
    with(|m| {
        if m.playing || m.last.is_empty() {
            return None;
        }
        m.playing = true;
        Some(m.last.clone())
    })
}

pub fn macro_played() {
    with(|m| m.playing = false);
}
