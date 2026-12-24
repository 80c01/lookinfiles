//! Shell commands of the Emacs mode: M-! runs one, M-| gives it the region;
//! after C-u the output goes into the text.
#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::core::shell_command::{output_shown, output_text, shell_command, Ran};
use crate::editor::editor_defs::{tab_buffer, tab_path};
use crate::editor::editor_emacs_base::*;
use crate::editor::editor_emacs_edit::writable;
use crate::editor::editor_emacs_kill::region;
use crate::glib::{dirname, path_from_bytes};
use gtk4::prelude::*;
use std::rc::Rc;

/// Run command in the folder of the tab's file (not of a remote one). None:
/// it failed, which is said
fn run(tab: &Tab, command: &str, input: Option<&[u8]>) -> Option<Vec<u8>> {
    let dir = tab_path(tab).map(|p| dirname(&p)).filter(|d| path_from_bytes(d).is_dir());
    match shell_command(command.as_bytes(), dir.as_deref(), input) {
        Ok(Ran { out, error: None }) => Some(out),
        Ok(Ran { error: Some(error), .. }) | Err(error) => {
            fail(tab);
            emacs_echo(tab, &String::from_utf8_lossy(&error));
            None
        }
    }
}

fn show(tab: &Tab, out: &[u8]) {
    let shown = output_shown(out);
    emacs_echo(tab, if shown.is_empty() { "(Shell command succeeded with no output)" } else { &shown });
}

fn text(out: &[u8]) -> String {
    String::from_utf8_lossy(&output_text(out)).into_owned()
}

/// M-! answered: the output shown, or inserted at point
fn on_command(tab: &Tab, command: &str, insert: bool) {
    if command.trim().is_empty() || (insert && writable(tab).is_none()) {
        return;
    }
    let (Some(out), Some(b)) = (run(tab, command, None), tab_buffer(tab)) else { return };
    if !insert {
        return show(tab, &out);
    }
    let mut p = b.iter_at_mark(&b.get_insert());
    let at = p.offset();
    b.begin_user_action();
    b.insert(&mut p, &text(&out));
    b.end_user_action();
    set_mark(tab, &p);
    b.place_cursor(&b.iter_at_offset(at));
}

/// M-| answered: the region given to the command; what it makes of it shown,
/// or put in its place (a command that fails leaves it)
fn on_region(tab: &Tab, command: &str, replace: bool) {
    if command.trim().is_empty() || (replace && writable(tab).is_none()) {
        return;
    }
    let (Some((mut s, mut e)), Some(b)) = (region(tab), tab_buffer(tab)) else { return };
    let old = b.text(&s, &e, true).to_string();
    let Some(out) = run(tab, command, Some(old.as_bytes())) else { return };
    if !replace {
        return show(tab, &out);
    }
    // The last line break as the region had it
    let mut new = text(&out);
    if old.ends_with('\n') && !new.is_empty() {
        new.push('\n');
    }
    if new != old {
        b.begin_user_action();
        b.delete(&mut s, &mut e);
        b.insert(&mut s, &new);
        b.end_user_action();
    }
    emacs_deactivate_mark(tab);
}

pub fn ask_command(tab: &Tab, insert: bool) {
    let answered: EmacsAnswer = Rc::new(move |tab, text, _| on_command(tab, text.unwrap_or_default(), insert));
    emacs_prompt(tab, "Shell command: ", "", Some(answered), None);
}

pub fn ask_region(tab: &Tab, replace: bool) {
    if region(tab).is_none() {
        return emacs_echo(tab, "The mark is not set now, so there is no region");
    }
    let answered: EmacsAnswer = Rc::new(move |tab, text, _| on_region(tab, text.unwrap_or_default(), replace));
    emacs_prompt(tab, "Shell command on region: ", "", Some(answered), None);
}
