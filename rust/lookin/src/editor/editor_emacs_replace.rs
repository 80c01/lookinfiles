//! M-% of the Emacs mode: each match from point (or of the region) is shown
//! and replaced only when the user says so.
#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::editor::editor_defs::{tab_buffer, tab_view};
use crate::editor::editor_emacs_base::*;
use crate::editor::editor_modes_private::{EMACS_MINI_QUERY, EMACS_MINI_QUERY_REPLACE_FIND, EMACS_MINI_QUERY_REPLACE_REP};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextIter, TextMark};
use std::cell::RefCell;
use std::ffi::{c_int, c_uint};

const MAX_SHOWN: usize = 10000;
const HELP: &str = "y / SPC replace, n / DEL skip, ! all the rest, . this one then stop, ^ / u back to the previous one, q / RET stop";

/// A match answered: where, and its text when it was replaced
struct Step {
    at: TextMark,
    before: Option<String>,
}

/// The replacement running in a tab
struct Query {
    find: String,
    rep: String,
    from: TextMark, // the match shown
    to: TextMark,
    end: TextMark, // where the region ends
    steps: Vec<Step>,
    all: usize, // replaced by !
}

#[derive(Default)]
struct State {
    last: Option<(String, String)>, // the pair an empty answer takes
    running: Option<Query>,
}

fn state<R>(tab: &Tab, f: impl FnOnce(&mut State) -> R) -> R {
    f(&mut tab.ext.get_or_init::<RefCell<State>>().borrow_mut())
}

/// M-%: ask what to replace
pub fn replace_ask(tab: &Tab) {
    let prompt = match state(tab, |s| s.last.clone()) {
        Some((find, rep)) => format!("Query replace (default {find} → {rep}): "),
        None => "Query replace: ".to_string(),
    };
    emacs_open_minibuffer(tab, EMACS_MINI_QUERY_REPLACE_FIND, &prompt, "");
}

/// The text to replace was typed: ask what with
pub fn replace_find_typed(tab: &Tab, find: &str) {
    if find.is_empty() {
        emacs_close_minibuffer(tab);
        if let Some((find, rep)) = state(tab, |s| s.last.clone()) {
            start(tab, &find, &rep);
        }
        return;
    }
    set(tab, |s| s.emacs_qr_find = Some(find.to_string()));
    emacs_open_minibuffer(tab, EMACS_MINI_QUERY_REPLACE_REP, &format!("Query replace {find} with: "), "");
}

/// The replacement was typed: go
pub fn replace_rep_typed(tab: &Tab, rep: &str) {
    let find = get(tab, |s| s.emacs_qr_find.take()).unwrap_or_default();
    state(tab, |s| s.last = Some((find.clone(), rep.to_string())));
    emacs_close_minibuffer(tab);
    start(tab, &find, rep);
}

/// The replacement with the case of the text it replaces: "Foo" and "FOO"
/// give "Bar" and "BAR" when both were typed in lower case
fn cased(found: &str, find: &str, rep: &str) -> String {
    if find.chars().chain(rep.chars()).any(char::is_uppercase) {
        return rep.to_string();
    }
    let letters: Vec<char> = found.chars().filter(|c| c.is_uppercase() || c.is_lowercase()).collect();
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        return rep.to_uppercase();
    }
    if letters.first().is_some_and(|c| c.is_uppercase()) {
        let mut chars = rep.chars();
        return chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect());
    }
    rep.to_string()
}

fn find_from(b: &TextBuffer, find: &str, from: &TextIter, end: &TextMark) -> Option<(TextIter, TextIter)> {
    from.forward_search(find, isearch_flags(find), Some(&b.iter_at_mark(end)))
}

fn start(tab: &Tab, find: &str, rep: &str) {
    let (Some(b), Some(view)) = (tab_buffer(tab), tab_view(tab)) else { return };
    if !view.is_editable() {
        emacs_echo(tab, "Buffer is read-only");
        return;
    }
    replace_forget(tab);
    // The region, else from point to the end
    let point = b.iter_at_mark(&b.get_insert());
    let (from, to) = b.selection_bounds().unwrap_or((point, b.end_iter()));
    set_mark(tab, &from);
    emacs_deactivate_mark(tab);
    let query = Query {
        find: find.to_string(),
        rep: rep.to_string(),
        from: b.create_mark(None, &from, true),
        to: b.create_mark(None, &from, true),
        end: b.create_mark(None, &to, false),
        steps: Vec::new(),
        all: 0,
    };
    let lazy = isearch_tag(&b, ISEARCH_LAZY_TAG, c"@editor_match");
    let mut it = from;
    for _ in 0..MAX_SHOWN {
        let Some((s, e)) = find_from(&b, find, &it, &query.end) else { break };
        b.apply_tag(&lazy, &s, &e);
        it = e;
    }
    state(tab, |s| s.running = Some(query));
    if next(tab, from.offset(), true) {
        emacs_open_minibuffer(tab, EMACS_MINI_QUERY, &format!("Query replacing {find} with {rep}: (y/n/!/./^/q, ? help) "), "");
    } else {
        finish(tab);
    }
}

/// Go to the next match from an offset, shown or not; false: none is left
fn next(tab: &Tab, from: c_int, shown: bool) -> bool {
    let Some(b) = tab_buffer(tab) else { return false };
    let found = state(tab, |s| {
        let q = s.running.as_ref()?;
        let (s, e) = find_from(&b, &q.find, &b.iter_at_offset(from), &q.end)?;
        Some((q.from.clone(), q.to.clone(), s, e))
    });
    let Some((from, to, s, e)) = found else { return false };
    if shown {
        show(tab, &b, (&from, &to), &s, &e);
    } else {
        b.move_mark(&from, &s);
        b.move_mark(&to, &e);
    }
    true
}

fn show(tab: &Tab, b: &TextBuffer, marks: (&TextMark, &TextMark), s: &TextIter, e: &TextIter) {
    let current = isearch_tag(b, ISEARCH_TAG, c"@editor_match_current");
    b.remove_tag(&current, &b.start_iter(), &b.end_iter());
    b.apply_tag(&current, s, e);
    b.move_mark(marks.0, s);
    b.move_mark(marks.1, e);
    b.place_cursor(e);
    if let Some(v) = tab_view(tab) {
        v.scroll_to_mark(&b.get_insert(), 0.15, false, 0.0, 0.0);
    }
}

/// Replace the match shown, or skip it; where to go on from. None: the text
/// changed under it (reloaded, edited meanwhile). all: ! was answered, no
/// way back to remember
fn answer(tab: &Tab, replace: bool, all: bool) -> Option<c_int> {
    let b = tab_buffer(tab)?;
    let (from, to, find, rep) = state(tab, |s| {
        s.running.as_ref().map(|q| (q.from.clone(), q.to.clone(), q.find.clone(), q.rep.clone()))
    })?;
    let (mut s, mut e) = (b.iter_at_mark(&from), b.iter_at_mark(&to));
    let found = b.text(&s, &e, true).to_string();
    if found.to_lowercase() != find.to_lowercase() {
        return None;
    }
    let at = (!all).then(|| b.create_mark(None, &s, true));
    if replace {
        let rep = cased(&found, &find, &rep);
        b.begin_user_action();
        b.delete(&mut s, &mut e);
        b.insert(&mut s, &rep);
        b.end_user_action();
        e = s;
    }
    state(tab, |s| {
        if let Some(q) = s.running.as_mut() {
            match at {
                Some(at) => q.steps.push(Step { at, before: replace.then_some(found) }),
                None => q.all += 1,
            }
        }
    });
    b.place_cursor(&e);
    Some(e.offset())
}

/// ^ / u: the match before this one again, with the text it had
fn back(tab: &Tab) {
    let Some(b) = tab_buffer(tab) else { return };
    let step = state(tab, |s| {
        s.running.as_mut().and_then(|q| q.steps.pop().map(|p| (p, q.find.clone(), q.rep.clone(), q.from.clone(), q.to.clone())))
    });
    let Some((step, find, rep, from, to)) = step else {
        emacs_minibuffer_hint(tab, "No previous match");
        return;
    };
    let mut s = b.iter_at_mark(&step.at);
    let length = step.before.as_deref().map_or(find.chars().count(), |t| cased(t, &find, &rep).chars().count());
    let mut e = s;
    e.forward_chars(length as c_int);
    if let Some(before) = &step.before {
        b.begin_user_action();
        b.delete(&mut s, &mut e);
        b.insert(&mut s, before);
        b.end_user_action();
        e = s;
        s = b.iter_at_mark(&step.at);
    }
    b.delete_mark(&step.at);
    show(tab, &b, (&from, &to), &s, &e);
}

/// The marks of a replacement that is over
pub fn replace_forget(tab: &Tab) {
    let Some(b) = tab_buffer(tab) else { return };
    if let Some(q) = state(tab, |s| s.running.take()) {
        for m in q.steps.iter().map(|s| &s.at).chain([&q.from, &q.to, &q.end]) {
            b.delete_mark(m);
        }
    }
}

/// Stop: say how many were replaced
fn finish(tab: &Tab) {
    let count = state(tab, |s| s.running.as_ref().map_or(0, |q| q.all + q.steps.iter().filter(|s| s.before.is_some()).count()));
    replace_forget(tab);
    if let Some(b) = tab_buffer(tab) {
        isearch_clear_highlight(&b);
    }
    emacs_close_minibuffer(tab);
    emacs_echo(tab, &format!("Replaced {count} occurrence{}", if count == 1 { "" } else { "s" }));
}

/// A key while a match is shown. false: a command key, which ended the
/// replacement and is still to run
pub fn replace_key(tab: &Tab, keyval: c_uint, state: c_uint) -> bool {
    if is_modifier(keyval) {
        return true;
    }
    let is = |k: c_int| keyval == key(k);
    if state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK) != 0 {
        finish(tab);
        return lower(keyval) == key(gdk::GDK_KEY_g);
    }
    let yes = is(gdk::GDK_KEY_y) || is(gdk::GDK_KEY_Y) || is(gdk::GDK_KEY_space);
    let no = [gdk::GDK_KEY_n, gdk::GDK_KEY_N, gdk::GDK_KEY_BackSpace, gdk::GDK_KEY_Delete].into_iter().any(is);
    if yes || no {
        if !answer(tab, yes, false).is_some_and(|from| next(tab, from, true)) {
            finish(tab);
        }
    } else if is(gdk::GDK_KEY_exclam) {
        let Some(b) = tab_buffer(tab) else { return true };
        b.begin_user_action(); // one undo step
        while answer(tab, true, true).is_some_and(|from| next(tab, from, false)) {}
        b.end_user_action();
        finish(tab);
    } else if is(gdk::GDK_KEY_period) {
        answer(tab, true, false);
        finish(tab);
    } else if is(gdk::GDK_KEY_asciicircum) || is(gdk::GDK_KEY_u) {
        back(tab);
    } else if [gdk::GDK_KEY_q, gdk::GDK_KEY_Q, gdk::GDK_KEY_Return, gdk::GDK_KEY_KP_Enter, gdk::GDK_KEY_Escape].into_iter().any(is) {
        finish(tab);
    } else {
        emacs_minibuffer_hint(tab, HELP);
    }
    true
}
