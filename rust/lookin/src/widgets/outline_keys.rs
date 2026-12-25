//! The keys of a tagbar's list (widgets/outline_pane.rs): moving by
//! the navigation keys of the owner's mode, and searching the names in the
//! search bar of that mode (Vim /, Emacs I-search, Notepad Find), collapsed
//! rows included.

#![forbid(unsafe_code)]

use super::outline_pane::{
    call_close, queue_collapse_button, row_of, select_pos, selected_item, set_row_expanded, toggle_collapse_all,
    toggle_sort, Inner, OutlineItem,
};
use crate::core::nav_keys::NavAction;
use crate::core::nav_keys::NavPrefix;
use crate::core::nav_keys::NavStyle;
use crate::core::nav_keys::SearchKey;
use crate::core::nav_keys::{nav_keys_lookup, nav_keys_search_lookup};
use crate::gettext::tr;
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib::{self, translate::IntoGlib};
use gtk4::prelude::*;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum SearchResult {
    Found,
    Wrapped,
    Failed,
}

/// g_utf8_casefold()
fn fold(s: &str) -> String {
    glib::casefold(s).to_string()
}

/// Every item in the order of the rows, collapsed ones included, with the
/// index of its parent (-1 at the top)
fn flatten(model: &gio::ListModel, parent: i32, items: &mut Vec<OutlineItem>, parents: &mut Vec<i32>) {
    for i in 0..model.n_items() {
        let Some(it) = model.item(i).and_downcast::<OutlineItem>() else { continue };
        let children = it.data().children.clone();
        items.push(it);
        parents.push(parent);
        let index = items.len() as i32 - 1;
        if let Some(children) = children {
            flatten(children.upcast_ref(), index, items, parents);
        }
    }
}

pub(super) fn item_matches(it: Option<&OutlineItem>, folded: &str) -> bool {
    let Some(it) = it else { return false };
    let d = it.data();
    if d.group || folded.is_empty() {
        return false;
    }
    fold(&d.name).contains(folded)
}

/// Open the rows above items[index] and select it
fn reveal(p: &Rc<Inner>, items: &[OutlineItem], parents: &[i32], index: usize, focus: bool) {
    let mut chain = Vec::new();
    let mut i = parents[index];
    while i >= 0 {
        chain.push(&items[i as usize]);
        i = parents[i as usize];
    }
    chain.reverse();
    for it in chain {
        let pos = row_of(p, Some(it));
        if pos == gtk::INVALID_LIST_POSITION {
            break;
        }
        if let Some(row) = p.row_at(pos).filter(|r| !r.is_expanded()) {
            set_row_expanded(p, &row, true);
        }
    }
    queue_collapse_button(p);
    select_pos(p, row_of(p, Some(&items[index])), focus);
}

/// The next name holding term in direction (+1 / -1), after the row
/// selected (from_origin: the one selected when the search started),
/// wrapping around
pub(super) fn search_find(
    p: &Rc<Inner>,
    term: Option<&str>,
    direction: i32,
    from_origin: bool,
    focus: bool,
) -> SearchResult {
    let Some(term) = term.filter(|t| !t.is_empty()) else {
        return SearchResult::Failed;
    };
    let Some(tree) = p.tree() else { return SearchResult::Failed };
    let mut items = Vec::new();
    let mut parents = Vec::new();
    flatten(&tree.model(), -1, &mut items, &mut parents);
    let from = if from_origin { p.search_origin.borrow().clone() } else { selected_item(p) };
    let n = items.len() as i32;
    let start = from.as_ref().and_then(|f| items.iter().position(|x| x == f)).map_or(-1, |i| i as i32);
    let folded = fold(term);
    let mut result = SearchResult::Failed;
    let mut k = 1;
    while k <= n && result == SearchResult::Failed {
        let i = if start < 0 {
            if direction > 0 {
                k - 1
            } else {
                n - k
            }
        } else {
            ((start + direction * k) % n + n) % n
        };
        k += 1;
        if !item_matches(Some(&items[i as usize]), &folded) {
            continue;
        }
        let wrapped = start >= 0 && if direction > 0 { i <= start } else { i >= start };
        result = if wrapped { SearchResult::Wrapped } else { SearchResult::Found };
        reveal(p, &items, &parents, i as usize, focus);
    }
    result
}

const BAR_CLASSES: [&str; 3] = ["notepad-bar", "emacs-minibuffer", "vim-commandline"];
const PROMPT_CLASSES: [&str; 2] = ["emacs-minibuffer-prompt", "vim-commandline-prompt"];
const ENTRY_CLASSES: [&str; 3] = ["emacs-minibuffer-entry", "vim-commandline-entry", "flat"];
const ECHO_CLASSES: [&str; 2] = ["vim-message-error", "dim-label"];

fn remove_classes(w: &impl IsA<gtk::Widget>, classes: &[&str]) {
    for c in classes {
        w.remove_css_class(c);
    }
}

fn set_echo(p: &Inner, text: Option<&str>, css_class: Option<&str>) {
    remove_classes(&p.search_echo, &ECHO_CLASSES);
    if let Some(c) = css_class {
        p.search_echo.add_css_class(c);
    }
    p.search_echo.set_text(text.unwrap_or(""));
    p.search_echo.set_visible(text.is_some_and(|t| !t.is_empty()));
}

/// Prompt and message the way the mode's search does (search.c)
pub(super) fn search_report(p: &Inner, result: SearchResult) {
    let term = p.search_entry.text();
    let empty = term.is_empty();
    match p.search_style.get() {
        NavStyle::Emacs => {
            let failing = !empty && result == SearchResult::Failed;
            let wrapped = !empty && result == SearchResult::Wrapped;
            let prompt = format!(
                "{}{}I-search{}: ",
                if failing { "Failing " } else { "" },
                if wrapped { "Wrapped " } else { "" },
                if p.search_backward.get() { " backward" } else { "" }
            );
            p.search_prompt.set_text(&prompt);
            set_echo(p, None, None);
        }
        NavStyle::Vim => {
            p.search_prompt.set_text("/");
            if !empty && result == SearchResult::Failed {
                set_echo(p, Some(&format!("E486: Pattern not found: {term}")), Some("vim-message-error"));
            } else if !empty && result == SearchResult::Wrapped {
                set_echo(
                    p,
                    Some(if p.search_backward.get() {
                        "search hit TOP, continuing at BOTTOM"
                    } else {
                        "search hit BOTTOM, continuing at TOP"
                    }),
                    Some("vim-message-error"),
                );
            } else {
                set_echo(p, None, None);
            }
        }
        _ => {
            p.search_prompt.set_text(&tr("Find:").to_string_lossy());
            if !empty && result == SearchResult::Failed {
                // _("Cannot find \"%s\"") with the term
                let msg = tr("Cannot find \"%s\"").to_string_lossy().replacen("%s", &term, 1);
                set_echo(p, Some(&msg), Some("dim-label"));
            } else {
                set_echo(p, None, Some("dim-label"));
            }
        }
    }
}

pub(super) fn search_open(p: &Inner, style: NavStyle, backward: bool) {
    p.search_style.set(style);
    p.search_backward.set(backward);
    let origin = selected_item(p);
    p.search_origin.replace(origin);
    remove_classes(&p.search_bar, &BAR_CLASSES);
    remove_classes(&p.search_prompt, &PROMPT_CLASSES);
    remove_classes(&p.search_entry, &ENTRY_CLASSES);
    p.search_prompt.set_margin_end(if style == NavStyle::Notepad { 6 } else { 0 });
    match style {
        NavStyle::Emacs => {
            p.search_bar.add_css_class("emacs-minibuffer");
            p.search_prompt.add_css_class("emacs-minibuffer-prompt");
            p.search_entry.add_css_class("emacs-minibuffer-entry");
            p.search_entry.add_css_class("flat");
        }
        NavStyle::Vim => {
            p.search_bar.add_css_class("vim-commandline");
            p.search_prompt.add_css_class("vim-commandline-prompt");
            p.search_entry.add_css_class("vim-commandline-entry");
            p.search_entry.add_css_class("flat");
        }
        _ => p.search_bar.add_css_class("notepad-bar"),
    }
    p.search_setting.set(true);
    p.search_entry.set_text("");
    p.search_setting.set(false);
    search_report(p, SearchResult::Found);
    p.search_bar.set_visible(true);
    p.search_entry.grab_focus();
}

/// Close the bar, the focus back on the selected row (restore: on the one
/// selected when the search started)
pub(super) fn search_close(p: &Inner, restore: bool) {
    if !p.search_bar.get_visible() {
        return;
    }
    let origin = p.search_origin.take();
    if restore {
        select_pos(p, row_of(p, origin.as_ref()), false);
    }
    p.search_bar.set_visible(false);
    p.list.grab_focus();
    let pos = p.selection.selected();
    if pos != gtk::INVALID_LIST_POSITION {
        select_pos(p, pos, true);
    }
}

/// As you type: the selected name while it still holds the text, else the
/// next one from where the search started
pub(super) fn on_search_changed(p: &Rc<Inner>, entry: &gtk::Entry) {
    if p.search_setting.get() || p.detached.get() {
        return;
    }
    let term = entry.text().to_string();
    if term.is_empty() {
        let origin = p.search_origin.borrow().clone();
        select_pos(p, row_of(p, origin.as_ref()), false);
        search_report(p, SearchResult::Found);
        return;
    }
    p.search_term.replace(Some(term.clone()));
    let cur = selected_item(p);
    let origin = p.search_origin.borrow().clone();
    let keep = cur.is_some() && cur != origin && item_matches(cur.as_ref(), &fold(&term));
    let result = if keep {
        SearchResult::Found
    } else {
        search_find(p, Some(&term), if p.search_backward.get() { -1 } else { 1 }, true, false)
    };
    search_report(p, result);
}

/// Keys of the mode in the bar (nav_keys_search_lookup()): next / previous
/// match (Emacs C-s / C-r, Notepad Enter / F3 / Shift+F3; on an empty bar,
/// the last text), Enter / Escape close it on the match, C-g goes back
pub(super) fn on_search_key(p: &Rc<Inner>, keyval: u32, state: u32) -> bool {
    if p.detached.get() {
        return false;
    }
    let key = nav_keys_search_lookup(p.search_style.get(), keyval, state);
    match key {
        SearchKey::Next | SearchKey::Prev => {
            p.search_backward.set(key == SearchKey::Prev);
            let term = p.search_entry.text().to_string();
            if term.is_empty() {
                // on_search_changed() searches it
                let last = p.search_term.borrow().clone();
                if let Some(last) = last {
                    p.search_entry.set_text(&last);
                }
                p.search_entry.set_position(-1);
            } else {
                let r = search_find(p, Some(&term), if p.search_backward.get() { -1 } else { 1 }, false, false);
                search_report(p, r);
            }
            true
        }
        SearchKey::Accept => {
            search_close(p, false);
            true
        }
        SearchKey::Cancel => {
            search_close(p, true);
            true
        }
        _ => false,
    }
}

/// Vim n / N, Notepad F3 / Shift+F3 in the list: the last text again (Vim
/// N the other way)
pub(super) fn search_again(p: &Rc<Inner>, style: NavStyle, next: bool) {
    let mut direction = if next { 1 } else { -1 };
    if style == NavStyle::Vim && p.search_backward.get() {
        direction = -direction;
    }
    let term = p.search_term.borrow().clone();
    if search_find(p, term.as_deref(), direction, false, true) == SearchResult::Failed {
        p.list.error_bell();
    }
}

// --- Moving: the navigation keys of the mode -------------------------------

/// Rows shown at once, from the scroll adjustment
fn page_rows(p: &Inner, n: u32) -> u32 {
    let adj = p.list.vadjustment();
    let upper = adj.as_ref().map_or(0.0, |a| a.upper());
    let Some(adj) = adj.filter(|_| upper > 0.0 && n != 0) else { return 10 };
    let rows = (adj.page_size() * n as f64 / upper) as u32;
    if rows > 1 {
        rows - 1 // one row of the page stays in view
    } else {
        1
    }
}

/// Scroll so that the selected row is at where of the view (0 top, 0.5
/// middle, 1 bottom: Vim zt / zz / zb, Emacs C-l)
fn scroll_selected(p: &Inner, where_: f64) {
    let n = p.selection.n_items();
    let pos = p.selection.selected();
    let Some(adj) = p.list.vadjustment() else { return };
    if n == 0 || pos >= n {
        return;
    }
    let row = adj.upper() / n as f64;
    let page = adj.page_size();
    adj.set_value(pos as f64 * row - (page - row) * where_);
}

/// Next / previous row, first / last, a page down / up; forward opens the
/// row (or steps into it), backward closes it (or goes to its parent)
fn move_by(p: &Rc<Inner>, action: NavAction) {
    let n = p.selection.n_items();
    let cur = p.selection.selected();
    let none = cur == gtk::INVALID_LIST_POSITION || cur >= n;
    if n == 0 {
        return;
    }
    match action {
        NavAction::Down => select_pos(p, if none { 0 } else { (cur + 1).min(n - 1) }, true),
        NavAction::Up => select_pos(p, if none || cur == 0 { 0 } else { cur - 1 }, true),
        NavAction::First => select_pos(p, 0, true),
        NavAction::Last => select_pos(p, n - 1, true),
        NavAction::PageDown => select_pos(p, if none { 0 } else { (cur + page_rows(p, n)).min(n - 1) }, true),
        NavAction::PageUp => {
            let rows = page_rows(p, n);
            select_pos(p, if none || cur < rows { 0 } else { cur - rows }, true);
        }
        NavAction::Forward | NavAction::Backward => {
            if none {
                return;
            }
            let Some(row) = p.row_at(cur) else { return };
            let expandable = row.is_expandable();
            let expanded = row.is_expanded();
            if action == NavAction::Forward {
                if expandable && !expanded {
                    set_row_expanded(p, &row, true);
                } else if expanded && cur + 1 < n {
                    select_pos(p, cur + 1, true);
                }
            } else if expandable && expanded {
                set_row_expanded(p, &row, false);
            } else if let Some(parent) = row.parent() {
                select_pos(p, parent.position(), true);
            }
            queue_collapse_button(p);
        }
        NavAction::Center => scroll_selected(p, 0.5),
        NavAction::Top => scroll_selected(p, 0.0),
        NavAction::Bottom => scroll_selected(p, 1.0),
        NavAction::Recenter => {
            const WHERE: [f64; 3] = [0.5, 0.0, 1.0];
            let step = p.recenter_step.get();
            scroll_selected(p, WHERE[step]);
            p.recenter_step.set((step + 1) % 3);
        }
        _ => {}
    }
}

// --- Keys of the list ------------------------------------------------------

/// A prefix typed before the focus left does not carry over
pub(super) fn on_list_focus_enter(p: &Inner) {
    p.prefix.set(NavPrefix::None);
    p.recenter_step.set(0);
}

/// The navigation keys of the owner's mode (moving, searching, panel
/// keys); Escape: back to the content; s: sort; c: collapse / expand all;
/// q: hide (Enter goes to the entry)
pub(super) fn on_list_key(p: &Rc<Inner>, keyval: u32, state: u32) -> bool {
    if p.detached.get() {
        return false;
    }
    let cb = p.callbacks();
    let style = cb.as_ref().and_then(|cb| cb.nav_style.as_ref()).map_or(NavStyle::Notepad, |f| f());
    let mut next = NavPrefix::None;
    let action = nav_keys_lookup(style, p.prefix.get(), keyval, state, Some(&mut next));
    p.prefix.set(next);
    if action != NavAction::Recenter && action != NavAction::Pending {
        p.recenter_step.set(0);
    }
    match action {
        NavAction::None => {}
        NavAction::Down
        | NavAction::Up
        | NavAction::Forward
        | NavAction::Backward
        | NavAction::First
        | NavAction::Last
        | NavAction::PageDown
        | NavAction::PageUp
        | NavAction::Center
        | NavAction::Top
        | NavAction::Bottom
        | NavAction::Recenter => {
            move_by(p, action);
            return true;
        }
        NavAction::Search | NavAction::SearchBackward => {
            search_open(p, style, action == NavAction::SearchBackward);
            return true;
        }
        NavAction::SearchNext | NavAction::SearchPrev => {
            search_again(p, style, action == NavAction::SearchNext);
            return true;
        }
        NavAction::PanelNext | NavAction::PanelPrev | NavAction::TabNext | NavAction::TabPrev | NavAction::TabClose => {
            if let Some(f) = cb.as_ref().and_then(|cb| cb.panel_action.as_ref()) {
                f(action);
            }
            return true;
        }
        _ => return true, // prefixes, and keys with no use here
    }
    let mods = gdk::ModifierType::from_bits_truncate(state);
    if mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK) {
        return false;
    }
    if keyval == gdk::Key::Escape.into_glib() {
        if let Some(f) = cb.as_ref().and_then(|cb| cb.escape.as_ref()) {
            f();
        }
        true
    } else if keyval == gdk::Key::s.into_glib() {
        if p.entries.borrow().is_some() && p.sort_button.get_visible() {
            toggle_sort(p);
        }
        true
    } else if keyval == gdk::Key::c.into_glib() {
        toggle_collapse_all(p);
        true
    } else if keyval == gdk::Key::q.into_glib() {
        call_close(p);
        true
    } else {
        false
    }
}
