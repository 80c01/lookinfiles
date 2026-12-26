//! The kill ring of the Emacs mode, one for all the tabs: C-k C-w M-w M-d
//! M-DEL put texts on it (kills in a row make one), C-y inserts the last,
//! M-y after it the one before. Its top is the system clipboard.
#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::editor::editor_defs::{tab_alive, tab_buffer, tab_view};
use crate::editor::editor_emacs_base::*;
use gtk4::gdk::ContentProvider;
use gtk4::prelude::*;
use gtk4::{TextIter, TextMark};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_int;
use std::rc::Rc;

const RING_MAX: usize = 60;
const NO_REGION: &str = "The mark is not set now, so there is no region";

#[derive(Default)]
struct Ring {
    texts: VecDeque<String>,       // the last kill first
    at: usize,                     // the one yanked last
    ours: Option<ContentProvider>, // what the clipboard holds when the top came from here
}

thread_local! {
    static RING: RefCell<Ring> = RefCell::default();
}

/// Where the last kill or yank of a tab was
#[derive(Default)]
struct Place {
    kill: Option<(c_int, c_int)>, // point and the size of the text after it
    yank: Option<(TextMark, TextMark)>,
}

fn place<R>(tab: &Tab, f: impl FnOnce(&mut Place) -> R) -> R {
    f(&mut tab.ext.get_or_init::<RefCell<Place>>().borrow_mut())
}

/// The top of the ring goes to the clipboard
fn publish(tab: &Tab) {
    let Some(view) = tab_view(tab) else { return };
    let Some(text) = RING.with(|r| r.borrow().texts.front().cloned()) else { return };
    let clipboard = view.clipboard();
    clipboard.set_text(&text); // may run handlers: nothing borrowed
    RING.with(|r| r.borrow_mut().ours = clipboard.content());
}

fn push(text: String) {
    RING.with(|r| {
        let mut r = r.borrow_mut();
        r.at = 0;
        r.texts.push_front(text);
        r.texts.truncate(RING_MAX);
    });
}

/// A kill whose text is not taken from here
pub fn kill_text(tab: &Tab, text: String) {
    push(text);
    publish(tab);
}

/// The last kill (None: another program put something on the clipboard since)
pub fn last_kill(tab: &Tab) -> Option<String> {
    let content = tab_view(tab)?.clipboard().content()?;
    RING.with(|r| {
        let r = r.borrow();
        r.texts.front().filter(|_| r.ours.as_ref() == Some(&content)).cloned()
    })
}

/// Kill from start to end (either order; point is at one of them): added to
/// the last kill when it was the command before, else a new one. Of nothing
/// too, as in Emacs: C-y then inserts nothing (the clipboard keeps its text)
pub fn kill(tab: &Tab, start: &TextIter, end: &TextIter) {
    let (Some(b), Some(view)) = (tab_buffer(tab), tab_view(tab)) else { return };
    let (mut s, mut e) = (*start.min(end), *start.max(end));
    if !view.is_editable() {
        emacs_echo(tab, "Text is read-only");
        return;
    }
    let point = b.iter_at_mark(&b.get_insert());
    let backward = point == e;
    let text = b.text(&s, &e, true).to_string();
    let here = Some((point.offset(), b.char_count()));
    let joined = last_command(tab) == Command::Kill
        && place(tab, |p| p.kill) == here
        && RING.with(|r| {
            let mut r = r.borrow_mut();
            r.at = 0;
            r.texts
                .front_mut()
                .map(|top| if backward { top.insert_str(0, &text) } else { top.push_str(&text) })
                .is_some()
        });
    if !joined {
        push(text);
    }
    let nothing = s == e;
    b.begin_user_action();
    b.delete(&mut s, &mut e);
    b.end_user_action();
    set_command(tab, Command::Kill);
    place(tab, |p| p.kill = Some((s.offset(), b.char_count())));
    if nothing {
        emacs_deactivate_mark(tab);
    } else {
        publish(tab);
    }
}

/// The text between the mark and point (the selection, else the mark even
/// when it is not active, as in Emacs)
pub fn region(tab: &Tab) -> Option<(TextIter, TextIter)> {
    let b = tab_buffer(tab)?;
    b.selection_bounds().or_else(|| {
        let mark = get(tab, |s| s.emacs_mark.clone())?;
        let (m, p) = (b.iter_at_mark(&mark), b.iter_at_mark(&b.get_insert()));
        Some((m.min(p), m.max(p)))
    })
}

/// C-w
pub fn kill_region(tab: &Tab) {
    let Some((s, e)) = region(tab) else { return emacs_echo(tab, NO_REGION) };
    kill(tab, &s, &e);
    set(tab, |s| s.emacs_mark_active = crate::glib::FALSE);
}

/// M-w
pub fn copy_region(tab: &Tab) {
    let (Some((s, e)), Some(b)) = (region(tab), tab_buffer(tab)) else { return emacs_echo(tab, NO_REGION) };
    push(b.text(&s, &e, true).to_string());
    if s != e {
        publish(tab);
    }
    emacs_deactivate_mark(tab);
    emacs_echo(tab, "Kill ring save");
}

/// Insert text at point as the yank M-y replaces: the mark before it, point
/// after it
fn insert_yank(tab: &Tab, text: &str) {
    let (Some(b), Some(view)) = (tab_buffer(tab), tab_view(tab)) else { return };
    if !view.is_editable() {
        emacs_echo(tab, "Text is read-only");
        return;
    }
    emacs_deactivate_mark(tab);
    let mut it = b.iter_at_mark(&b.get_insert());
    set_mark(tab, &it);
    let start = b.create_mark(None, &it, true);
    b.begin_user_action();
    b.insert(&mut it, text);
    b.end_user_action();
    let end = b.create_mark(None, &it, true);
    let old = place(tab, |p| p.yank.replace((start, end)));
    for m in old.iter().flat_map(|(s, e)| [s, e]) {
        b.delete_mark(m);
    }
    view.scroll_mark_onscreen(&b.get_insert());
}

/// C-y: the last kill, or what another program put on the clipboard since;
/// nth: the one that many kills before (from 1)
pub fn yank(tab: &Tab, nth: c_int) {
    let Some(view) = tab_view(tab) else { return };
    let clipboard = view.clipboard();
    let content = clipboard.content();
    let ours = content.is_some() && RING.with(|r| r.borrow().ours == content);
    set_command(tab, Command::Yank);
    if ours || nth > 1 {
        yank_ring(tab, nth.max(1) - 1);
        return;
    }
    let weak = Rc::downgrade(tab);
    clipboard.read_text_async(gtk4::gio::Cancellable::NONE, move |text| {
        let Some(tab) = weak.upgrade().filter(|t| t.app.get().is_some_and(|app| tab_alive(app, t))) else { return };
        match text.ok().flatten().filter(|t| !t.is_empty()) {
            Some(text) => {
                if RING.with(|r| r.borrow().texts.front().is_none_or(|t| *t != *text)) {
                    push(text.to_string());
                }
                insert_yank(&tab, &text);
            }
            None => yank_ring(&tab, 0),
        }
    });
}

/// Insert the kill that many before the one yanked last
fn yank_ring(tab: &Tab, by: c_int) {
    let text = RING.with(|r| {
        let mut r = r.borrow_mut();
        let n = r.texts.len();
        if n > 0 {
            r.at = (r.at as i64 + i64::from(by)).rem_euclid(n as i64) as usize;
        }
        r.texts.get(r.at).cloned()
    });
    match text {
        Some(text) => insert_yank(tab, &text),
        None => emacs_echo(tab, "Kill ring is empty"),
    }
}

/// M-y: the kill before, in place of the one just yanked
pub fn yank_pop(tab: &Tab, by: c_int) {
    let Some(b) = tab_buffer(tab) else { return };
    let yanked = place(tab, |p| p.yank.clone()).filter(|_| last_command(tab) == Command::Yank);
    let Some((start, end)) = yanked else { return emacs_echo(tab, "Previous command was not a yank") };
    b.begin_user_action();
    b.delete(&mut b.iter_at_mark(&start), &mut b.iter_at_mark(&end));
    yank_ring(tab, by);
    b.end_user_action();
    set_command(tab, Command::Yank);
}
