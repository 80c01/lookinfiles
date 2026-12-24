//! M-% of the Emacs mode, C-M-% for a regular expression: each match from
//! point (or of the region) is shown and replaced only when the user says so.
#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::editor::editor_defs::{tab_buffer, tab_view};
use crate::editor::editor_emacs_base::*;
use crate::editor::editor_emacs_search::{capital, Search};
use crate::editor::emacs_regex::{expand, Match};
use crate::editor::editor_modes_private::{EMACS_MINI_QUERY, EMACS_MINI_QUERY_REPLACE_FIND, EMACS_MINI_QUERY_REPLACE_REP};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextIter, TextMark};
use std::cell::RefCell;
use std::ffi::{c_int, c_uint};

const MAX_SHOWN: usize = 10000;
const HELP: &str = "y / SPC replace, n / DEL skip, ! all the rest, . this one then stop, ^ / u back to the previous one, q / RET stop";

/// A match as it was found, and what replaces it
#[derive(Clone, Default)]
struct Found {
    text: String,
    rep: String,
}

/// A match answered
struct Step {
    at: TextMark,
    found: Found,
    replaced: bool,
}

/// What replaces the matches
struct Replacement {
    text: String,
    regexp: bool,
    follow_case: bool, // nothing typed with a capital
}

/// The replacement running in a tab
struct Query {
    search: Search,
    rep: Replacement,
    found: Found, // the match shown
    from: TextMark,
    to: TextMark,
    end: TextMark, // where the region ends
    steps: Vec<Step>,
    all: usize, // replaced by !
}

impl Query {
    fn count(&self) -> usize {
        self.all + self.steps.iter().filter(|s| s.replaced).count()
    }
}

#[derive(Default)]
struct State {
    regexp: bool, // C-M-% asked
    last: [Option<(String, String)>; 2], // the pair an empty answer takes; of C-M-%
    running: Option<Query>,
}

fn state<R>(tab: &Tab, f: impl FnOnce(&mut State) -> R) -> R {
    f(&mut tab.ext.get_or_init::<RefCell<State>>().borrow_mut())
}

/// The name of the command in its prompts
fn title(regexp: bool) -> &'static str {
    if regexp { "Query replace regexp" } else { "Query replace" }
}

/// M-%, C-M-%: ask what to replace
pub fn replace_ask(tab: &Tab, regexp: bool) {
    let last = state(tab, |s| {
        s.regexp = regexp;
        s.last[regexp as usize].clone()
    });
    let title = title(regexp);
    let prompt = match last {
        Some((find, rep)) => format!("{title} (default {find} → {rep}): "),
        None => format!("{title}: "),
    };
    emacs_open_minibuffer(tab, EMACS_MINI_QUERY_REPLACE_FIND, &prompt, "");
}

/// The text to replace was typed: ask what with
pub fn replace_find_typed(tab: &Tab, find: &str) {
    let regexp = state(tab, |s| s.regexp);
    if find.is_empty() {
        emacs_close_minibuffer(tab);
        if let Some((find, rep)) = state(tab, |s| s.last[regexp as usize].clone()) {
            start(tab, &find, &rep);
        }
        return;
    }
    if let Err(wrong) = Search::new(find, regexp) {
        return emacs_minibuffer_hint(tab, &format!("[{wrong}]"));
    }
    set(tab, |s| s.emacs_qr_find = Some(find.to_string()));
    emacs_open_minibuffer(tab, EMACS_MINI_QUERY_REPLACE_REP, &format!("{} {find} with: ", title(regexp)), "");
}

/// The replacement was typed: go
pub fn replace_rep_typed(tab: &Tab, rep: &str) {
    if state(tab, |s| s.regexp) && expand(rep, &[], 0).is_none() {
        return emacs_minibuffer_hint(tab, "[Invalid use of \\ in replacement text]");
    }
    let find = get(tab, |s| s.emacs_qr_find.take()).unwrap_or_default();
    state(tab, |s| s.last[s.regexp as usize] = Some((find.clone(), rep.to_string())));
    emacs_close_minibuffer(tab);
    start(tab, &find, rep);
}

/// The replacement with the case of the text it replaces: "Foo" and "FOO"
/// give "Bar" and "BAR"
fn cased(found: &str, rep: String) -> String {
    let letters: Vec<char> = found.chars().filter(|c| c.is_uppercase() || c.is_lowercase()).collect();
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        return rep.to_uppercase();
    }
    if letters.first().is_some_and(|c| c.is_uppercase()) {
        let mut chars = rep.chars();
        return chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect());
    }
    rep
}

impl Replacement {
    /// What replaces a match, nth others before
    fn of(&self, m: &Match, nth: usize) -> Found {
        let text = m.groups.first().cloned().flatten().unwrap_or_default();
        let rep = if self.regexp { expand(&self.text, &m.groups, nth).unwrap_or_default() } else { self.text.clone() };
        let rep = if self.follow_case { cased(&text, rep) } else { rep };
        Found { text, rep }
    }
}

fn start(tab: &Tab, find: &str, rep: &str) {
    let (Some(b), Some(view)) = (tab_buffer(tab), tab_view(tab)) else { return };
    if !view.is_editable() {
        emacs_echo(tab, "Buffer is read-only");
        return;
    }
    let regexp = state(tab, |s| s.regexp);
    let Ok(search) = Search::new(find, regexp) else { return };
    replace_forget(tab);
    // The region, else from point to the end
    let point = b.iter_at_mark(&b.get_insert());
    let (from, to) = b.selection_bounds().unwrap_or((point, b.end_iter()));
    set_mark(tab, &from);
    emacs_deactivate_mark(tab);
    let lazy = isearch_tag(&b, ISEARCH_LAZY_TAG, c"@editor_match");
    for m in search.all(&b, from.offset(), Some(to.offset()), MAX_SHOWN) {
        b.apply_tag(&lazy, &b.iter_at_offset(m.start), &b.iter_at_offset(m.end));
    }
    let query = Query {
        search,
        rep: Replacement { text: rep.to_string(), regexp, follow_case: !capital(find, regexp) && !capital(rep, regexp) },
        found: Found::default(),
        from: b.create_mark(None, &from, true),
        to: b.create_mark(None, &from, true),
        end: b.create_mark(None, &to, false),
        steps: Vec::new(),
        all: 0,
    };
    state(tab, |s| s.running = Some(query));
    if next(tab, from.offset()) {
        let what = if regexp { "Query replacing regexp" } else { "Query replacing" };
        emacs_open_minibuffer(tab, EMACS_MINI_QUERY, &format!("{what} {find} with {rep}: (y/n/!/./^/q, ? help) "), "");
    } else {
        finish(tab);
    }
}

/// Show the next match from an offset; false: none is left (an empty one at
/// the very end is none: ^ over whole lines leaves the next one. Emacs takes
/// the empty last line of the text)
fn next(tab: &Tab, from: c_int) -> bool {
    let Some(b) = tab_buffer(tab) else { return false };
    let found = state(tab, |s| {
        let q = s.running.as_mut()?;
        let end = b.iter_at_mark(&q.end).offset();
        let m = q.search.forward(&b, from, Some(end)).filter(|m| m.start < end)?;
        q.found = q.rep.of(&m, q.count());
        Some((q.from.clone(), q.to.clone(), m))
    });
    let Some((from, to, m)) = found else { return false };
    show(tab, &b, (&from, &to), &b.iter_at_offset(m.start), &b.iter_at_offset(m.end));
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

/// The match shown: its bounds, itself. None: the text changed under it
/// (reloaded, edited meanwhile)
fn current(tab: &Tab, b: &TextBuffer) -> Option<(TextIter, TextIter, Found)> {
    let (from, to, found) = state(tab, |s| s.running.as_ref().map(|q| (q.from.clone(), q.to.clone(), q.found.clone())))?;
    let (s, e) = (b.iter_at_mark(&from), b.iter_at_mark(&to));
    (b.text(&s, &e, true) == found.text).then_some((s, e, found))
}

/// Replace the match shown, or skip it; where to go on from
fn answer(tab: &Tab, replaced: bool) -> Option<c_int> {
    let b = tab_buffer(tab)?;
    let (mut s, mut e, found) = current(tab, &b)?;
    let at = b.create_mark(None, &s, true);
    if replaced {
        b.begin_user_action();
        b.delete(&mut s, &mut e);
        b.insert(&mut s, &found.rep);
        b.end_user_action();
        e = s;
    }
    b.place_cursor(&e);
    // An empty match (^, x*) would be found again there
    let on = e.offset() + found.text.is_empty() as c_int;
    let more = on <= b.char_count();
    state(tab, |s| {
        if let Some(q) = s.running.as_mut() {
            q.steps.push(Step { at, found, replaced });
        }
    });
    more.then_some(on)
}

/// !: this match and all the ones after, one undo step
fn answer_all(tab: &Tab) {
    let Some(b) = tab_buffer(tab) else { return };
    let Some((from, ..)) = current(tab, &b) else { return };
    let found: Vec<(Match, String)> = state(tab, |s| {
        let Some(q) = s.running.as_mut() else { return Vec::new() };
        let end = b.iter_at_mark(&q.end).offset();
        let mut all = q.search.all(&b, from.offset(), Some(end), usize::MAX);
        all.retain(|m| m.start < end);
        let before = q.count();
        q.all += all.len();
        all.into_iter().enumerate().map(|(i, m)| (q.rep.of(&m, before + i).rep, m)).map(|(rep, m)| (m, rep)).collect()
    });
    b.begin_user_action();
    let mut last = None;
    // From the last one: the places of the others stay true
    for (m, rep) in found.iter().rev() {
        let (mut s, mut e) = (b.iter_at_offset(m.start), b.iter_at_offset(m.end));
        b.delete(&mut s, &mut e);
        b.insert(&mut s, rep);
        last.get_or_insert_with(|| b.create_mark(None, &s, true));
    }
    b.end_user_action();
    if let Some(last) = last {
        b.place_cursor(&b.iter_at_mark(&last));
        b.delete_mark(&last);
    }
}

/// ^ / u: the match before this one again, with the text it had
fn back(tab: &Tab) {
    let Some(b) = tab_buffer(tab) else { return };
    let step = state(tab, |s| {
        let q = s.running.as_mut()?;
        let step = q.steps.pop()?;
        q.found = step.found.clone();
        Some((step, q.from.clone(), q.to.clone()))
    });
    let Some((step, from, to)) = step else {
        emacs_minibuffer_hint(tab, "No previous match");
        return;
    };
    let mut s = b.iter_at_mark(&step.at);
    let now = if step.replaced { &step.found.rep } else { &step.found.text };
    let mut e = s;
    e.forward_chars(now.chars().count() as c_int);
    if step.replaced {
        b.begin_user_action();
        b.delete(&mut s, &mut e);
        b.insert(&mut s, &step.found.text);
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
    let count = state(tab, |s| s.running.as_ref().map_or(0, Query::count));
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
        if !answer(tab, yes).is_some_and(|from| next(tab, from)) {
            finish(tab);
        }
    } else if is(gdk::GDK_KEY_exclam) {
        answer_all(tab);
        finish(tab);
    } else if is(gdk::GDK_KEY_period) {
        answer(tab, true);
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
