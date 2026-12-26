//! Incremental search of the Emacs mode (C-s / C-r, C-M-s / C-M-r for a
//! regular expression), as in Emacs: the match grows as the query is typed,
//! DEL undoes a step.
#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::editor::editor_defs::{tab_buffer, tab_view};
use crate::editor::editor_emacs_base::*;
use crate::editor::editor_emacs_history::{history_add, history_step};
use crate::editor::editor_emacs_rect_mode::jump_point;
use crate::editor::editor_emacs_search::Search;
use crate::editor::editor_modes_private::{EmacsIsearchStep, EMACS_MINI_ISEARCH_BWD, EMACS_MINI_ISEARCH_FWD};
use crate::editor::emacs_regex::quote;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::gtk_glue::{rust_data, set_rust_data};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint};

const ISEARCH_MAX_LAZY: usize = 10000;
const ISEARCH_QUERY_KEY: &str = "isearch-query";

const MOVES: [(c_int, gtk4::MovementStep, c_int); 8] = [
    (gdk::GDK_KEY_Left, gtk4::MovementStep::VisualPositions, -1),
    (gdk::GDK_KEY_Right, gtk4::MovementStep::VisualPositions, 1),
    (gdk::GDK_KEY_Up, gtk4::MovementStep::DisplayLines, -1),
    (gdk::GDK_KEY_Down, gtk4::MovementStep::DisplayLines, 1),
    (gdk::GDK_KEY_Home, gtk4::MovementStep::DisplayLineEnds, -1),
    (gdk::GDK_KEY_End, gtk4::MovementStep::DisplayLineEnds, 1),
    (gdk::GDK_KEY_Page_Up, gtk4::MovementStep::Pages, -1),
    (gdk::GDK_KEY_Page_Down, gtk4::MovementStep::Pages, 1),
];

/// What isearch_key() did with a key
pub enum IsearchKey {
    Used,
    /// The entry takes it
    Entry,
    /// It ended the search: a command to run (true: a motion key)
    Run(bool),
}

/// The search state of the mode state
#[derive(Default, Clone, Copy)]
struct Is {
    origin: c_int,
    base: c_int,
    regexp: bool,
    ms: c_int,
    me: c_int,
    has: bool,
    failing: bool,
    wrapped: bool,
    forward: bool,
}

fn is_get(tab: &Tab) -> Is {
    get(tab, |s| Is {
        origin: s.emacs_is_origin,
        base: s.emacs_is_base,
        regexp: s.emacs_is_regexp != FALSE,
        ms: s.emacs_is_ms,
        me: s.emacs_is_me,
        has: s.emacs_is_has != FALSE,
        failing: s.emacs_is_failing != FALSE,
        wrapped: s.emacs_is_wrapped != FALSE,
        forward: s.emacs_is_forward != FALSE,
    })
}

fn is_set(tab: &Tab, is: Is) {
    set(tab, |s| {
        s.emacs_is_origin = is.origin;
        s.emacs_is_base = is.base;
        s.emacs_is_regexp = is.regexp as Gboolean;
        s.emacs_is_ms = is.ms;
        s.emacs_is_me = is.me;
        s.emacs_is_has = is.has as Gboolean;
        s.emacs_is_failing = is.failing as Gboolean;
        s.emacs_is_wrapped = is.wrapped as Gboolean;
        s.emacs_is_forward = is.forward as Gboolean;
    });
}

pub fn isearch_query(tab: &Tab) -> String {
    mb_entry(tab).map(|e| e.text().to_string()).unwrap_or_default()
}

/// The prompt the searches of this kind are remembered under
fn history(is: Is) -> &'static str {
    if is.regexp {
        "Regexp I-search: "
    } else {
        "I-search: "
    }
}

/// Search from offset from; forward finds a match starting at or after it,
/// backward one before it
fn isearch_find(buffer: &gtk4::TextBuffer, search: &Search, from: c_int, forward: bool) -> Option<(c_int, c_int)> {
    let found = if forward { search.forward(buffer, from, None) } else { search.backward(buffer, from) };
    found.map(|m| (m.start, m.end))
}

/// Show the search state: prompt, highlighted matches, match count, cursor
fn isearch_update(tab: &Tab) {
    let Some(buffer) = tab_buffer(tab) else { return };
    let q = isearch_query(tab);
    let is = is_get(tab);
    // "Failing wrapped I-search backward: "
    let failing = is.failing && !q.is_empty();
    let words = [(failing, "failing "), (is.wrapped, "wrapped "), (is.regexp, "regexp ")];
    let mut prompt: String = words.iter().filter(|w| w.0).map(|w| w.1).collect();
    if let Some(first) = prompt.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    prompt.push_str(if is.forward { "I-search: " } else { "I-search backward: " });
    if let Some(l) = mb_prompt(tab) {
        l.set_text(&prompt);
    }
    // The query this state belongs to: a typed character pushes it (DEL)
    if let Some(e) = mb_entry(tab) {
        set_rust_data(&e, ISEARCH_QUERY_KEY, std::rc::Rc::new(q.clone()));
    }

    isearch_clear_highlight(&buffer);
    let search = Search::new(&q, is.regexp);
    let (mut total, mut index) = (0, 0);
    if let Some(search) = search.as_ref().ok().filter(|_| !q.is_empty()) {
        let lazy = isearch_tag(&buffer, ISEARCH_LAZY_TAG, c"@editor_match");
        let all = search.all(&buffer, 0, None, ISEARCH_MAX_LAZY);
        total = all.len();
        index = all.iter().filter(|m| is.has && m.start <= is.ms).count();
        for m in all {
            buffer.apply_tag(&lazy, &buffer.iter_at_offset(m.start), &buffer.iter_at_offset(m.end));
        }
    }
    let mut cur = if is.has {
        let s = buffer.iter_at_offset(is.ms);
        let e = buffer.iter_at_offset(is.me);
        buffer.apply_tag(&isearch_tag(&buffer, ISEARCH_TAG, c"@editor_match_current"), &s, &e);
        if is.forward {
            e
        } else {
            s
        }
    } else {
        buffer.iter_at_offset(is.origin)
    };
    jump_point(tab, &cur);
    if let Some(v) = tab_view(tab) {
        v.scroll_to_iter(&mut cur, 0.15, false, 0.0, 0.0);
    }

    let plus = if total >= ISEARCH_MAX_LAZY { "+" } else { "" };
    let hint = if q.is_empty() {
        String::new()
    } else if let Err(wrong) = search {
        format!("[{wrong}]") // half typed: the match before stays
    } else if is.failing {
        format!("[?/{total}{plus}]")
    } else {
        format!("[{index}/{total}{plus}]")
    };
    if let Some(l) = mb_echo(tab) {
        l.set_text(&hint);
        l.set_visible(!hint.is_empty());
    }
}

fn steps_push(tab: &Tab, query: String) {
    let is = is_get(tab);
    let step = EmacsIsearchStep {
        query,
        base: is.base,
        ms: is.ms,
        me: is.me,
        has: is.has as Gboolean,
        failing: is.failing as Gboolean,
        wrapped: is.wrapped as Gboolean,
        forward: is.forward as Gboolean,
    };
    set(tab, |s| s.emacs_is_steps.get_or_insert_with(Vec::new).push(step));
}

/// Remember the current state, for DEL
fn isearch_push(tab: &Tab) {
    steps_push(tab, isearch_query(tab));
}

fn steps_len(tab: &Tab) -> usize {
    get(tab, |s| s.emacs_is_steps.as_ref().map_or(0, Vec::len))
}

fn isearch_set_query(tab: &Tab, q: &str) {
    set(tab, |s| s.emacs_is_setting = TRUE);
    if let Some(e) = mb_entry(tab) {
        e.set_text(q);
        e.set_position(-1);
    }
    set(tab, |s| s.emacs_is_setting = FALSE);
}

/// The query changed (typing, C-w): extend the match in place, or fail
fn isearch_query_changed(tab: &Tab) {
    let q = isearch_query(tab);
    let mut is = is_get(tab);
    if q.is_empty() {
        is.has = false;
        is.failing = false;
        is.wrapped = false;
        is.base = is.origin;
    } else if is.regexp || !is.failing {
        let Some(buffer) = tab_buffer(tab) else { return };
        let Ok(search) = Search::new(&q, is.regexp) else { return isearch_update(tab) };
        let from = if is.regexp {
            is.base // "ab*" may match before "ab" did, and after it failed
        } else if is.forward {
            if is.has {
                is.ms
            } else {
                is.origin
            }
        } else {
            let end = buffer.char_count();
            if is.has {
                (is.ms + q.chars().count() as c_int).min(end)
            } else {
                is.origin
            }
        };
        match isearch_find(&buffer, &search, from, is.forward) {
            Some((ms, me)) => {
                is.ms = ms;
                is.me = me;
                is.has = true;
                is.failing = false;
            }
            None => {
                is.failing = true;
                fail(tab);
            }
        }
    }
    is_set(tab, is);
    isearch_update(tab);
}

/// C-s / C-r while searching: next match, change direction, wrap, or reuse
/// the last search when the query is empty
fn isearch_repeat(tab: &Tab, forward: bool) {
    let q = isearch_query(tab);
    isearch_push(tab);
    let mut is = is_get(tab);
    if q.is_empty() {
        let last = get(tab, |s| if is.regexp { s.emacs_last_regexp.clone() } else { s.emacs_last_search.clone() })
            .unwrap_or_default();
        if last.is_empty() {
            set(tab, |s| {
                if let Some(v) = s.emacs_is_steps.as_mut() {
                    v.pop();
                }
            });
            return;
        }
        is.forward = forward;
        is_set(tab, is);
        isearch_set_query(tab, &last);
        isearch_query_changed(tab);
        return;
    }
    if forward != is.forward {
        // Reversing keeps the match: the cursor goes to its other end
        is.forward = forward;
        if is.has {
            is.base = if forward { is.ms } else { is.ms + 1 };
        }
        is_set(tab, is);
        isearch_update(tab);
        return;
    }
    let Some(buffer) = tab_buffer(tab) else { return };
    let Ok(search) = Search::new(&q, is.regexp) else { return isearch_update(tab) };
    let from = if is.failing {
        is.wrapped = true;
        if forward {
            0
        } else {
            buffer.char_count() + is.regexp as c_int // an empty match at the end too
        }
    } else if is.has {
        let mut from = if forward { is.me } else { is.ms };
        if is.ms == is.me && (forward || !is.regexp) {
            from += if forward { 1 } else { -1 };
        }
        from
    } else {
        is.origin
    };
    is.base = from;
    match isearch_find(&buffer, &search, from, forward) {
        Some((ms, me)) => {
            is.ms = ms;
            is.me = me;
            is.has = true;
            is.failing = false;
        }
        None => {
            is.failing = true;
            fail(tab);
        }
    }
    is_set(tab, is);
    isearch_update(tab);
}

/// DEL: undo the last search step (a typed character or a C-s / C-r)
fn isearch_backspace(tab: &Tab) {
    let Some(step) = get(tab, |s| s.emacs_is_steps.as_mut().and_then(Vec::pop)) else { return };
    isearch_set_query(tab, &step.query);
    let Is { origin, regexp, .. } = is_get(tab);
    is_set(
        tab,
        Is {
            origin,
            regexp,
            base: step.base,
            ms: step.ms,
            me: step.me,
            has: step.has != FALSE,
            failing: step.failing != FALSE,
            wrapped: step.wrapped != FALSE,
            forward: step.forward != FALSE,
        },
    );
    isearch_update(tab);
}

/// C-w: add the rest of the word after the cursor to the query
fn isearch_yank_word(tab: &Tab) {
    let Some(buffer) = tab_buffer(tab) else { return };
    let is = is_get(tab);
    let from = if is.has { is.me } else { is.origin };
    let s = buffer.iter_at_offset(from);
    let mut e = s;
    if !e.forward_word_end() {
        e = buffer.end_iter();
    }
    let word = buffer.text(&s, &e, false);
    if !word.is_empty() {
        isearch_push(tab);
        let word = if is.regexp { quote(&word) } else { word.to_string() };
        let q = format!("{}{word}", isearch_query(tab));
        isearch_set_query(tab, &q);
        isearch_query_changed(tab);
    }
}

/// A character typed in the entry: one search step
pub fn isearch_typed(tab: &Tab) {
    if get(tab, |s| s.emacs_is_setting == FALSE && s.emacs_is_steps.is_some()) {
        let prev = mb_entry(tab).and_then(|e| rust_data::<_, String>(&e, ISEARCH_QUERY_KEY));
        steps_push(tab, prev.map(|p| p.to_string()).unwrap_or_default());
        isearch_query_changed(tab);
    }
}

/// C-s, C-r; regexp: C-M-s, C-M-r
pub fn isearch_start(tab: &Tab, forward: bool, regexp: bool) {
    let is = Is { forward, regexp, ..is_get(tab) };
    is_set(tab, is);
    emacs_open_minibuffer(tab, if forward { EMACS_MINI_ISEARCH_FWD } else { EMACS_MINI_ISEARCH_BWD }, history(is), "");
    let Some(b) = tab_buffer(tab) else { return };
    let it = b.iter_at_mark(&b.get_insert());
    set(tab, |s| {
        s.emacs_is_steps.get_or_insert_with(Vec::new).clear();
    });
    is_set(tab, Is { origin: it.offset(), base: it.offset(), ..is });
    set(tab, |s| {
        s.emacs_is_has = FALSE;
        s.emacs_is_failing = FALSE;
        s.emacs_is_wrapped = FALSE;
    });
    isearch_update(tab);
}

/// End the incremental search: accept leaves the cursor at the match, else
/// back where it started (tab: an editor tab whose Emacs widgets are built)
pub fn emacs_isearch_exit(tab: &Tab, accept: Gboolean) {
    if !is_isearch(tab) {
        return;
    }
    let Some(b) = tab_buffer(tab) else { return };
    let q = isearch_query(tab);
    let origin = b.iter_at_offset(is_get(tab).origin);
    if accept != FALSE {
        if !q.is_empty() {
            let is = is_get(tab);
            history_add(history(is), &q);
            set(tab, |s| {
                *if is.regexp { &mut s.emacs_last_regexp } else { &mut s.emacs_last_search } = Some(q.clone())
            });
        }
        // The mark stays where the search started (C-x C-x / C-u C-SPC),
        // that of an active region where it is
        let active = get(tab, |s| s.emacs_mark_active != FALSE);
        let moved = !active && origin != b.iter_at_mark(&b.get_insert());
        if moved {
            set_mark(tab, &origin);
        }
        emacs_close_minibuffer(tab);
        emacs_echo(tab, if moved { "Mark saved where search started" } else { "" });
    } else {
        jump_point(tab, &origin);
        emacs_close_minibuffer(tab);
        if let Some(v) = tab_view(tab) {
            v.scroll_mark_onscreen(&b.get_insert());
        }
        emacs_echo(tab, "Quit");
    }
}

/// Keys while searching. Editing keys of the entry stay; C-s / C-r repeat,
/// DEL undoes a step, C-w adds a word, RET accepts, C-g cancels, and any
/// other command key ends the search and runs.
pub fn isearch_key(tab: &Tab, keyval: c_uint, state: c_uint) -> IsearchKey {
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    let k = lower(keyval);
    if is_modifier(keyval) {
        return IsearchKey::Entry;
    }
    if ctrl && k == key(gdk::GDK_KEY_s) {
        isearch_repeat(tab, true);
        return IsearchKey::Used;
    }
    if ctrl && k == key(gdk::GDK_KEY_r) {
        isearch_repeat(tab, false);
        return IsearchKey::Used;
    }
    if ctrl && k == key(gdk::GDK_KEY_w) {
        isearch_yank_word(tab);
        return IsearchKey::Used;
    }
    if alt && !ctrl && (k == key(gdk::GDK_KEY_p) || k == key(gdk::GDK_KEY_n)) {
        if let Some(q) = history_step(history(is_get(tab)), &isearch_query(tab), k == key(gdk::GDK_KEY_p)) {
            isearch_push(tab);
            // Another search: from where this one started
            let is = is_get(tab);
            is_set(tab, Is { base: is.origin, has: false, failing: false, wrapped: false, ..is });
            isearch_set_query(tab, &q);
            isearch_query_changed(tab);
        }
        return IsearchKey::Used;
    }
    if (ctrl && k == key(gdk::GDK_KEY_g)) || keyval == key(gdk::GDK_KEY_Escape) {
        // C-g first drops the part that fails, then cancels
        if is_get(tab).failing && !isearch_query(tab).is_empty() {
            while steps_len(tab) > 0 && is_get(tab).failing {
                isearch_backspace(tab);
            }
            if !is_get(tab).failing {
                return IsearchKey::Used;
            }
        }
        emacs_isearch_exit(tab, FALSE);
        return IsearchKey::Used;
    }
    if keyval == key(gdk::GDK_KEY_BackSpace) && !ctrl && !alt {
        isearch_backspace(tab);
        return IsearchKey::Used;
    }
    if keyval == key(gdk::GDK_KEY_Return) || keyval == key(gdk::GDK_KEY_KP_Enter) {
        emacs_isearch_exit(tab, TRUE);
        return IsearchKey::Used;
    }
    let motion = MOVES.iter().any(|m| key(m.0) == keyval)
        || keyval == key(gdk::GDK_KEY_Tab)
        || keyval == key(gdk::GDK_KEY_ISO_Left_Tab);
    if ctrl || alt || motion {
        // Leave the search at the match, then run the key in the buffer
        emacs_isearch_exit(tab, TRUE);
        return IsearchKey::Run(motion);
    }
    IsearchKey::Entry // a character: the entry inserts it (one search step)
}

/// The move of a motion key that ended the search (the view has no key press
/// to answer)
pub fn run_motion(tab: &Tab, keyval: c_uint, extend: bool) {
    for (k, step, count) in MOVES {
        if key(k) == keyval {
            if let Some(v) = tab_view(tab) {
                v.emit_move_cursor(step, count, extend);
            }
        }
    }
}
