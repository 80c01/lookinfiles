//! The keys of a tagbar's list (widgets/outline_pane.rs): moving by
//! the navigation keys of the owner's mode, and searching the names in the
//! search bar of that mode (Vim /, Emacs I-search, Notepad Find), collapsed
//! rows included.

#![forbid(unsafe_code)]

use super::outline_pane::{Inner, OutlineItem};
use crate::core::nav_keys::NavAction;
use crate::core::nav_keys::NavPrefix;
use crate::core::nav_keys::NavStyle;
use crate::core::nav_keys::SearchKey;
use crate::gettext::tr;
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::gdk::{Key, ModifierType};
use gtk4::gio;
use gtk4::glib;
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

impl Inner {
    /// Open the rows above items[index] and select it
    fn reveal(self: &Rc<Self>, items: &[OutlineItem], parents: &[i32], index: usize, focus: bool) {
        let mut chain = Vec::new();
        let mut i = parents[index];
        while i >= 0 {
            chain.push(&items[i as usize]);
            i = parents[i as usize];
        }
        chain.reverse();
        for it in chain {
            let pos = self.row_of(Some(it));
            if pos == gtk::INVALID_LIST_POSITION {
                break;
            }
            if let Some(row) = self.row_at(pos).filter(|r| !r.is_expanded()) {
                self.set_row_expanded(&row, true);
            }
        }
        self.queue_collapse_button();
        self.select_pos(self.row_of(Some(&items[index])), focus);
    }

    /// The next name holding term in direction (+1 / -1), after the row
    /// selected (from_origin: the one selected when the search started),
    /// wrapping around
    pub(super) fn search_find(
        self: &Rc<Self>,
        term: Option<&str>,
        direction: i32,
        from_origin: bool,
        focus: bool,
    ) -> SearchResult {
        let Some(term) = term.filter(|t| !t.is_empty()) else {
            return SearchResult::Failed;
        };
        let Some(tree) = self.tree() else { return SearchResult::Failed };
        let mut items = Vec::new();
        let mut parents = Vec::new();
        flatten(&tree.model(), -1, &mut items, &mut parents);
        let from = if from_origin { self.search_origin.borrow().clone() } else { self.selected_item() };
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
            self.reveal(&items, &parents, i as usize, focus);
        }
        result
    }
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

impl Inner {
    fn set_echo(&self, text: Option<&str>, css_class: Option<&str>) {
        remove_classes(&self.search_echo, &ECHO_CLASSES);
        if let Some(c) = css_class {
            self.search_echo.add_css_class(c);
        }
        self.search_echo.set_text(text.unwrap_or(""));
        self.search_echo.set_visible(text.is_some_and(|t| !t.is_empty()));
    }

    /// Prompt and message the way the mode's search does (search.c)
    pub(super) fn report_search(&self, result: SearchResult) {
        let term = self.search_entry.text();
        let empty = term.is_empty();
        match self.search_style.get() {
            NavStyle::Emacs => {
                let failing = !empty && result == SearchResult::Failed;
                let wrapped = !empty && result == SearchResult::Wrapped;
                let prompt = format!(
                    "{}{}I-search{}: ",
                    if failing { "Failing " } else { "" },
                    if wrapped { "Wrapped " } else { "" },
                    if self.search_backward.get() { " backward" } else { "" }
                );
                self.search_prompt.set_text(&prompt);
                self.set_echo(None, None);
            }
            NavStyle::Vim => {
                self.search_prompt.set_text("/");
                if !empty && result == SearchResult::Failed {
                    self.set_echo(Some(&format!("E486: Pattern not found: {term}")), Some("vim-message-error"));
                } else if !empty && result == SearchResult::Wrapped {
                    self.set_echo(
                        Some(if self.search_backward.get() {
                            "search hit TOP, continuing at BOTTOM"
                        } else {
                            "search hit BOTTOM, continuing at TOP"
                        }),
                        Some("vim-message-error"),
                    );
                } else {
                    self.set_echo(None, None);
                }
            }
            _ => {
                self.search_prompt.set_text(&tr("Find:"));
                if !empty && result == SearchResult::Failed {
                    // _("Cannot find \"%s\"") with the term
                    let msg = tr("Cannot find \"%s\"").replacen("%s", &term, 1);
                    self.set_echo(Some(&msg), Some("dim-label"));
                } else {
                    self.set_echo(None, Some("dim-label"));
                }
            }
        }
    }

    pub(super) fn search_open(&self, style: NavStyle, backward: bool) {
        self.search_style.set(style);
        self.search_backward.set(backward);
        let origin = self.selected_item();
        self.search_origin.replace(origin);
        remove_classes(&self.search_bar, &BAR_CLASSES);
        remove_classes(&self.search_prompt, &PROMPT_CLASSES);
        remove_classes(&self.search_entry, &ENTRY_CLASSES);
        self.search_prompt.set_margin_end(if style == NavStyle::Notepad { 6 } else { 0 });
        match style {
            NavStyle::Emacs => {
                self.search_bar.add_css_class("emacs-minibuffer");
                self.search_prompt.add_css_class("emacs-minibuffer-prompt");
                self.search_entry.add_css_class("emacs-minibuffer-entry");
                self.search_entry.add_css_class("flat");
            }
            NavStyle::Vim => {
                self.search_bar.add_css_class("vim-commandline");
                self.search_prompt.add_css_class("vim-commandline-prompt");
                self.search_entry.add_css_class("vim-commandline-entry");
                self.search_entry.add_css_class("flat");
            }
            _ => self.search_bar.add_css_class("notepad-bar"),
        }
        self.search_setting.set(true);
        self.search_entry.set_text("");
        self.search_setting.set(false);
        self.report_search(SearchResult::Found);
        self.search_bar.set_visible(true);
        self.search_entry.grab_focus();
    }

    /// Close the bar, the focus back on the selected row (restore: on the one
    /// selected when the search started)
    pub(super) fn search_close(&self, restore: bool) {
        if !self.search_bar.get_visible() {
            return;
        }
        let origin = self.search_origin.take();
        if restore {
            self.select_pos(self.row_of(origin.as_ref()), false);
        }
        self.search_bar.set_visible(false);
        self.list.grab_focus();
        let pos = self.selection.selected();
        if pos != gtk::INVALID_LIST_POSITION {
            self.select_pos(pos, true);
        }
    }

    /// As you type: the selected name while it still holds the text, else the
    /// next one from where the search started
    pub(super) fn on_search_changed(self: &Rc<Self>, entry: &gtk::Entry) {
        if self.search_setting.get() || self.detached.get() {
            return;
        }
        let term = entry.text().to_string();
        if term.is_empty() {
            let origin = self.search_origin.borrow().clone();
            self.select_pos(self.row_of(origin.as_ref()), false);
            self.report_search(SearchResult::Found);
            return;
        }
        self.search_term.replace(Some(term.clone()));
        let cur = self.selected_item();
        let origin = self.search_origin.borrow().clone();
        let keep = cur.is_some() && cur != origin && item_matches(cur.as_ref(), &fold(&term));
        let result = if keep {
            SearchResult::Found
        } else {
            self.search_find(Some(&term), if self.search_backward.get() { -1 } else { 1 }, true, false)
        };
        self.report_search(result);
    }

    /// Keys of the mode in the bar (NavStyle::search_lookup()): next / previous
    /// match (Emacs C-s / C-r, Notepad Enter / F3 / Shift+F3; on an empty bar,
    /// the last text), Enter / Escape close it on the match, C-g goes back
    pub(super) fn on_search_key(self: &Rc<Self>, keyval: Key, state: ModifierType) -> bool {
        if self.detached.get() {
            return false;
        }
        let key = self.search_style.get().search_lookup(keyval, state);
        match key {
            SearchKey::Next | SearchKey::Prev => {
                self.search_backward.set(key == SearchKey::Prev);
                let term = self.search_entry.text().to_string();
                if term.is_empty() {
                    // Inner::on_search_changed() searches it
                    let last = self.search_term.borrow().clone();
                    if let Some(last) = last {
                        self.search_entry.set_text(&last);
                    }
                    self.search_entry.set_position(-1);
                } else {
                    let r =
                        self.search_find(Some(&term), if self.search_backward.get() { -1 } else { 1 }, false, false);
                    self.report_search(r);
                }
                true
            }
            SearchKey::Accept => {
                self.search_close(false);
                true
            }
            SearchKey::Cancel => {
                self.search_close(true);
                true
            }
            _ => false,
        }
    }

    /// Vim n / N, Notepad F3 / Shift+F3 in the list: the last text again (Vim
    /// N the other way)
    pub(super) fn search_again(self: &Rc<Self>, style: NavStyle, next: bool) {
        let mut direction = if next { 1 } else { -1 };
        if style == NavStyle::Vim && self.search_backward.get() {
            direction = -direction;
        }
        let term = self.search_term.borrow().clone();
        if self.search_find(term.as_deref(), direction, false, true) == SearchResult::Failed {
            self.list.error_bell();
        }
    }
}

// --- Moving: the navigation keys of the mode -------------------------------

impl Inner {
    /// Rows shown at once, from the scroll adjustment
    fn page_rows(&self, n: u32) -> u32 {
        let adj = self.list.vadjustment();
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
    fn scroll_selected(&self, where_: f64) {
        let n = self.selection.n_items();
        let pos = self.selection.selected();
        let Some(adj) = self.list.vadjustment() else { return };
        if n == 0 || pos >= n {
            return;
        }
        let row = adj.upper() / n as f64;
        let page = adj.page_size();
        adj.set_value(pos as f64 * row - (page - row) * where_);
    }

    /// Next / previous row, first / last, a page down / up; forward opens the
    /// row (or steps into it), backward closes it (or goes to its parent)
    fn move_by(self: &Rc<Self>, action: NavAction) {
        let n = self.selection.n_items();
        let cur = self.selection.selected();
        let none = cur == gtk::INVALID_LIST_POSITION || cur >= n;
        if n == 0 {
            return;
        }
        match action {
            NavAction::Down => self.select_pos(if none { 0 } else { (cur + 1).min(n - 1) }, true),
            NavAction::Up => self.select_pos(if none || cur == 0 { 0 } else { cur - 1 }, true),
            NavAction::First => self.select_pos(0, true),
            NavAction::Last => self.select_pos(n - 1, true),
            NavAction::PageDown => self.select_pos(if none { 0 } else { (cur + self.page_rows(n)).min(n - 1) }, true),
            NavAction::PageUp => {
                let rows = self.page_rows(n);
                self.select_pos(if none || cur < rows { 0 } else { cur - rows }, true);
            }
            NavAction::Forward | NavAction::Backward => {
                if none {
                    return;
                }
                let Some(row) = self.row_at(cur) else { return };
                let expandable = row.is_expandable();
                let expanded = row.is_expanded();
                if action == NavAction::Forward {
                    if expandable && !expanded {
                        self.set_row_expanded(&row, true);
                    } else if expanded && cur + 1 < n {
                        self.select_pos(cur + 1, true);
                    }
                } else if expandable && expanded {
                    self.set_row_expanded(&row, false);
                } else if let Some(parent) = row.parent() {
                    self.select_pos(parent.position(), true);
                }
                self.queue_collapse_button();
            }
            NavAction::Center => self.scroll_selected(0.5),
            NavAction::Top => self.scroll_selected(0.0),
            NavAction::Bottom => self.scroll_selected(1.0),
            NavAction::Recenter => {
                const WHERE: [f64; 3] = [0.5, 0.0, 1.0];
                let step = self.recenter_step.get();
                self.scroll_selected(WHERE[step]);
                self.recenter_step.set((step + 1) % 3);
            }
            _ => {}
        }
    }
}

// --- Keys of the list ------------------------------------------------------

impl Inner {
    /// A prefix typed before the focus left does not carry over
    pub(super) fn on_list_focus_enter(&self) {
        self.prefix.set(NavPrefix::None);
        self.recenter_step.set(0);
    }

    /// The navigation keys of the owner's mode (moving, searching, panel
    /// keys); Escape: back to the content; s: sort; c: collapse / expand all;
    /// q: hide (Enter goes to the entry)
    pub(super) fn on_list_key(self: &Rc<Self>, keyval: Key, state: ModifierType) -> bool {
        if self.detached.get() {
            return false;
        }
        let cb = self.callbacks();
        let style = cb.as_ref().and_then(|cb| cb.nav_style.as_ref()).map_or(NavStyle::Notepad, |f| f());
        let mut next = NavPrefix::None;
        let action = style.lookup(self.prefix.get(), keyval, state, Some(&mut next));
        self.prefix.set(next);
        if action != NavAction::Recenter && action != NavAction::Pending {
            self.recenter_step.set(0);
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
                self.move_by(action);
                return true;
            }
            NavAction::Search | NavAction::SearchBackward => {
                self.search_open(style, action == NavAction::SearchBackward);
                return true;
            }
            NavAction::SearchNext | NavAction::SearchPrev => {
                self.search_again(style, action == NavAction::SearchNext);
                return true;
            }
            NavAction::PanelNext
            | NavAction::PanelPrev
            | NavAction::TabNext
            | NavAction::TabPrev
            | NavAction::TabClose => {
                if let Some(f) = cb.as_ref().and_then(|cb| cb.panel_action.as_ref()) {
                    f(action);
                }
                return true;
            }
            _ => return true, // prefixes, and keys with no use here
        }
        let mods = state;
        if mods
            .intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK)
        {
            return false;
        }
        if keyval == gdk::Key::Escape {
            if let Some(f) = cb.as_ref().and_then(|cb| cb.escape.as_ref()) {
                f();
            }
            true
        } else if keyval == gdk::Key::s {
            if self.entries.borrow().is_some() && self.sort_button.get_visible() {
                self.toggle_sort();
            }
            true
        } else if keyval == gdk::Key::c {
            self.toggle_collapse_all();
            true
        } else if keyval == gdk::Key::q {
            self.call_close();
            true
        } else {
            false
        }
    }
}
