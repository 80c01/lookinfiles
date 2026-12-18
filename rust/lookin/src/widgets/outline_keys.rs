//! The keys of a tagbar's list (widgets/outline_pane.rs): moving by
//! the navigation keys of the owner's mode, and searching the names in the
//! search bar of that mode (Vim /, Emacs I-search, Notepad Find), collapsed
//! rows included.

use super::outline_pane::{call_close, item_of, queue_collapse_button, row_at, row_of, select_pos, selected_item,
                          set_row_expanded, toggle_collapse_all, toggle_sort, Item, Pane, P};
use crate::explorer::nav_keys::{self, nav_keys_lookup, nav_keys_search_lookup};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use crate::gettext::tr;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;

type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum SearchResult {
    Found,
    Wrapped,
    Failed,
}

/// g_utf8_casefold() as a Rust string
fn fold(s: &CStr) -> String {
    // SAFETY: a C string; the copy is freed here
    unsafe {
        let f = glib::g_utf8_casefold(s.as_ptr(), -1);
        let out = CStr::from_ptr(f).to_string_lossy().into_owned();
        glib::g_free(f.cast());
        out
    }
}

/// Every item in the order of the rows, collapsed ones included, with the
/// index of its parent (-1 at the top); referenced
unsafe fn flatten(model: *mut gtk4::gio::ffi::GListModel, parent: i32, items: &mut Vec<Item>, parents: &mut Vec<i32>) {
    let n = gtk4::gio::ffi::g_list_model_get_n_items(model);
    for i in 0..n {
        let it = gtk4::gio::ffi::g_list_model_get_item(model, i) as Item;
        items.push(it);
        parents.push(parent);
        let index = items.len() as i32 - 1;
        let children = (*item_of(it)).children;
        if !children.is_null() {
            flatten(children.cast(), index, items, parents);
        }
    }
}

pub(super) unsafe fn item_matches(it: Item, folded: &str) -> bool {
    if it.is_null() {
        return false;
    }
    let d = &*item_of(it);
    if d.group || d.name.is_null() || folded.is_empty() {
        return false;
    }
    fold(CStr::from_ptr(d.name)).contains(folded)
}

/// Open the rows above items[index] and select it
unsafe fn reveal(p: P, items: &[Item], parents: &[i32], index: usize, focus: bool) {
    let mut chain = Vec::new();
    let mut i = parents[index];
    while i >= 0 {
        chain.push(items[i as usize]);
        i = parents[i as usize];
    }
    chain.reverse();
    for it in chain {
        let pos = row_of(p, it);
        if pos == gtk::GTK_INVALID_LIST_POSITION {
            break;
        }
        let row = gtk4::gio::ffi::g_list_model_get_item((*p).tree.cast(), pos) as *mut gtk::GtkTreeListRow;
        if gtk::gtk_tree_list_row_get_expanded(row) == FALSE {
            set_row_expanded(p, row, true);
        }
        gobject::g_object_unref(row.cast());
    }
    queue_collapse_button(p);
    select_pos(p, row_of(p, items[index]), focus);
}

/// The next name holding term in direction (+1 / -1), after the row
/// selected (from_origin: the one selected when the search started),
/// wrapping around
pub(super) unsafe fn search_find(p: P, term: Option<&CStr>, direction: i32, from_origin: bool, focus: bool)
                                 -> SearchResult {
    let Some(term) = term.filter(|t| !t.is_empty()) else {
        return SearchResult::Failed;
    };
    if (*p).tree.is_null() {
        return SearchResult::Failed;
    }
    let mut items = Vec::new();
    let mut parents = Vec::new();
    flatten(gtk::gtk_tree_list_model_get_model((*p).tree), -1, &mut items, &mut parents);
    let from = if from_origin {
        if (*p).search_origin.is_null() {
            null_mut()
        } else {
            gobject::g_object_ref((*p).search_origin.cast()) as Item
        }
    } else {
        selected_item(p)
    };
    let n = items.len() as i32;
    let start = if from.is_null() { -1 } else { items.iter().position(|x| *x == from).map_or(-1, |i| i as i32) };
    if !from.is_null() {
        gobject::g_object_unref(from.cast());
    }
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
        if !item_matches(items[i as usize], &folded) {
            continue;
        }
        let wrapped = start >= 0 && if direction > 0 { i <= start } else { i >= start };
        result = if wrapped { SearchResult::Wrapped } else { SearchResult::Found };
        reveal(p, &items, &parents, i as usize, focus);
    }
    for it in items {
        gobject::g_object_unref(it.cast());
    }
    result
}

const BAR_CLASSES: [&CStr; 3] = [c"notepad-bar", c"emacs-minibuffer", c"vim-commandline"];
const PROMPT_CLASSES: [&CStr; 2] = [c"emacs-minibuffer-prompt", c"vim-commandline-prompt"];
const ENTRY_CLASSES: [&CStr; 3] = [c"emacs-minibuffer-entry", c"vim-commandline-entry", c"flat"];
const ECHO_CLASSES: [&CStr; 2] = [c"vim-message-error", c"dim-label"];

unsafe fn remove_classes(w: *mut gtk::GtkWidget, classes: &[&CStr]) {
    for c in classes {
        gtk::gtk_widget_remove_css_class(w, c.as_ptr());
    }
}

unsafe fn set_echo(p: &Pane, text: Option<&CStr>, css_class: Option<&CStr>) {
    remove_classes(p.search_echo, &ECHO_CLASSES);
    if let Some(c) = css_class {
        gtk::gtk_widget_add_css_class(p.search_echo, c.as_ptr());
    }
    gtk::gtk_label_set_text(p.search_echo.cast(), text.unwrap_or(c"").as_ptr());
    gtk::gtk_widget_set_visible(p.search_echo, text.is_some_and(|t| !t.is_empty()) as Gboolean);
}

unsafe fn entry_text(p: &Pane) -> &CStr {
    CStr::from_ptr(gtk::gtk_editable_get_text(p.search_entry.cast()))
}

/// Prompt and message the way the mode's search does (search.c)
pub(super) unsafe fn search_report(p: P, result: SearchResult) {
    let p = &*p;
    let term = entry_text(p);
    let empty = term.is_empty();
    match p.search_style {
        nav_keys::EMACS => {
            let failing = !empty && result == SearchResult::Failed;
            let wrapped = !empty && result == SearchResult::Wrapped;
            let prompt = format!("{}{}I-search{}: ", if failing { "Failing " } else { "" },
                                 if wrapped { "Wrapped " } else { "" },
                                 if p.search_backward { " backward" } else { "" });
            let prompt = CString::new(prompt).unwrap_or_default();
            gtk::gtk_label_set_text(p.search_prompt.cast(), prompt.as_ptr());
            set_echo(p, None, None);
        }
        nav_keys::VIM => {
            gtk::gtk_label_set_text(p.search_prompt.cast(), c"/".as_ptr());
            if !empty && result == SearchResult::Failed {
                let mut msg = b"E486: Pattern not found: ".to_vec();
                msg.extend_from_slice(term.to_bytes());
                let msg = CString::new(msg).unwrap_or_default();
                set_echo(p, Some(&msg), Some(c"vim-message-error"));
            } else if !empty && result == SearchResult::Wrapped {
                set_echo(p,
                         Some(if p.search_backward {
                             c"search hit TOP, continuing at BOTTOM"
                         } else {
                             c"search hit BOTTOM, continuing at TOP"
                         }),
                         Some(c"vim-message-error"));
            } else {
                set_echo(p, None, None);
            }
        }
        _ => {
            gtk::gtk_label_set_text(p.search_prompt.cast(), tr("Find:").as_ptr());
            if !empty && result == SearchResult::Failed {
                // _("Cannot find \"%s\"") with the term
                let format = tr("Cannot find \"%s\"");
                let msg = glib::g_strdup_printf(format.as_ptr(), term.as_ptr());
                set_echo(p, Some(CStr::from_ptr(msg)), Some(c"dim-label"));
                glib::g_free(msg.cast());
            } else {
                set_echo(p, None, Some(c"dim-label"));
            }
        }
    }
}

pub(super) unsafe fn search_open(p: P, style: c_int, backward: bool) {
    (*p).search_style = style;
    (*p).search_backward = backward;
    if !(*p).search_origin.is_null() {
        gobject::g_object_unref((*p).search_origin.cast());
    }
    (*p).search_origin = selected_item(p);
    let q = &*p;
    remove_classes(q.search_bar, &BAR_CLASSES);
    remove_classes(q.search_prompt, &PROMPT_CLASSES);
    remove_classes(q.search_entry, &ENTRY_CLASSES);
    gtk::gtk_widget_set_margin_end(q.search_prompt, if style == nav_keys::NOTEPAD { 6 } else { 0 });
    match style {
        nav_keys::EMACS => {
            gtk::gtk_widget_add_css_class(q.search_bar, c"emacs-minibuffer".as_ptr());
            gtk::gtk_widget_add_css_class(q.search_prompt, c"emacs-minibuffer-prompt".as_ptr());
            gtk::gtk_widget_add_css_class(q.search_entry, c"emacs-minibuffer-entry".as_ptr());
            gtk::gtk_widget_add_css_class(q.search_entry, c"flat".as_ptr());
        }
        nav_keys::VIM => {
            gtk::gtk_widget_add_css_class(q.search_bar, c"vim-commandline".as_ptr());
            gtk::gtk_widget_add_css_class(q.search_prompt, c"vim-commandline-prompt".as_ptr());
            gtk::gtk_widget_add_css_class(q.search_entry, c"vim-commandline-entry".as_ptr());
            gtk::gtk_widget_add_css_class(q.search_entry, c"flat".as_ptr());
        }
        _ => gtk::gtk_widget_add_css_class(q.search_bar, c"notepad-bar".as_ptr()),
    }
    (*p).search_setting = true;
    gtk::gtk_editable_set_text(q.search_entry.cast(), c"".as_ptr());
    (*p).search_setting = false;
    search_report(p, SearchResult::Found);
    gtk::gtk_widget_set_visible(q.search_bar, TRUE);
    gtk::gtk_widget_grab_focus(q.search_entry);
}

/// Close the bar, the focus back on the selected row (restore: on the one
/// selected when the search started)
pub(super) unsafe fn search_close(p: P, restore: bool) {
    if gtk::gtk_widget_get_visible((*p).search_bar) == FALSE {
        return;
    }
    if restore {
        select_pos(p, row_of(p, (*p).search_origin), false);
    }
    if !(*p).search_origin.is_null() {
        gobject::g_object_unref((*p).search_origin.cast());
        (*p).search_origin = null_mut();
    }
    gtk::gtk_widget_set_visible((*p).search_bar, FALSE);
    gtk::gtk_widget_grab_focus((*p).list);
    let pos = gtk::gtk_single_selection_get_selected((*p).selection);
    if pos != gtk::GTK_INVALID_LIST_POSITION {
        select_pos(p, pos, true);
    }
}

/// As you type: the selected name while it still holds the text, else the
/// next one from where the search started
pub(super) unsafe extern "C" fn on_search_changed(entry: *mut gtk::GtkEditable, data: *mut c_void) {
    let p = data as P;
    if (*p).search_setting || (*p).detached {
        return;
    }
    let term = CStr::from_ptr(gtk::gtk_editable_get_text(entry));
    if term.is_empty() {
        select_pos(p, row_of(p, (*p).search_origin), false);
        search_report(p, SearchResult::Found);
        return;
    }
    glib::g_free((*p).search_term.cast());
    (*p).search_term = glib::g_strdup(term.as_ptr());
    let cur = selected_item(p);
    let keep = !cur.is_null() && cur != (*p).search_origin && item_matches(cur, &fold(term));
    if !cur.is_null() {
        gobject::g_object_unref(cur.cast());
    }
    let result = if keep {
        SearchResult::Found
    } else {
        // A copy: the search may change the entry's text
        let term = term.to_owned();
        search_find(p, Some(&term), if (*p).search_backward { -1 } else { 1 }, true, false)
    };
    search_report(p, result);
}

/// NavSearchKey
const SEARCH_KEY_NEXT: c_int = 1;
const SEARCH_KEY_PREV: c_int = 2;
const SEARCH_KEY_ACCEPT: c_int = 3;
const SEARCH_KEY_CANCEL: c_int = 4;

/// Keys of the mode in the bar (nav_keys_search_lookup()): next / previous
/// match (Emacs C-s / C-r, Notepad Enter / F3 / Shift+F3; on an empty bar,
/// the last text), Enter / Escape close it on the match, C-g goes back
pub(super) unsafe extern "C" fn on_search_key(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint,
                                              _keycode: c_uint, state: c_uint, data: *mut c_void) -> Gboolean {
    let p = data as P;
    if (*p).detached {
        return FALSE;
    }
    let key = nav_keys_search_lookup((*p).search_style, keyval, state);
    match key {
        SEARCH_KEY_NEXT | SEARCH_KEY_PREV => {
            (*p).search_backward = key == SEARCH_KEY_PREV;
            let term = entry_text(&*p).to_owned();
            if term.is_empty() {
                // on_search_changed() searches it
                if !(*p).search_term.is_null() {
                    gtk::gtk_editable_set_text((*p).search_entry.cast(), (*p).search_term);
                }
                gtk::gtk_editable_set_position((*p).search_entry.cast(), -1);
            } else {
                let r = search_find(p, Some(&term), if (*p).search_backward { -1 } else { 1 }, false, false);
                search_report(p, r);
            }
            TRUE
        }
        SEARCH_KEY_ACCEPT => {
            search_close(p, false);
            TRUE
        }
        SEARCH_KEY_CANCEL => {
            search_close(p, true);
            TRUE
        }
        _ => FALSE,
    }
}

/// Vim n / N, Notepad F3 / Shift+F3 in the list: the last text again (Vim
/// N the other way)
pub(super) unsafe fn search_again(p: P, style: c_int, next: bool) {
    let mut direction = if next { 1 } else { -1 };
    if style == nav_keys::VIM && (*p).search_backward {
        direction = -direction;
    }
    let term = if (*p).search_term.is_null() { None } else { Some(CStr::from_ptr((*p).search_term).to_owned()) };
    if search_find(p, term.as_deref(), direction, false, true) == SearchResult::Failed {
        gtk::gtk_widget_error_bell((*p).list);
    }
}

// --- Moving: the navigation keys of the mode -------------------------------

unsafe fn vadjustment(p: P) -> *mut gtk::GtkAdjustment {
    gtk::gtk_scrollable_get_vadjustment((*p).list.cast())
}

/// Rows shown at once, from the scroll adjustment
unsafe fn page_rows(p: P, n: c_uint) -> c_uint {
    let adj = vadjustment(p);
    let upper = if adj.is_null() { 0.0 } else { gtk::gtk_adjustment_get_upper(adj) };
    if upper <= 0.0 || n == 0 {
        return 10;
    }
    let rows = (gtk::gtk_adjustment_get_page_size(adj) * n as f64 / upper) as c_uint;
    if rows > 1 {
        rows - 1 // one row of the page stays in view
    } else {
        1
    }
}

/// Scroll so that the selected row is at where of the view (0 top, 0.5
/// middle, 1 bottom: Vim zt / zz / zb, Emacs C-l)
unsafe fn scroll_selected(p: P, where_: f64) {
    let n = gio::g_list_model_get_n_items((*p).selection.cast());
    let pos = gtk::gtk_single_selection_get_selected((*p).selection);
    let adj = vadjustment(p);
    if adj.is_null() || n == 0 || pos >= n {
        return;
    }
    let row = gtk::gtk_adjustment_get_upper(adj) / n as f64;
    let page = gtk::gtk_adjustment_get_page_size(adj);
    gtk::gtk_adjustment_set_value(adj, pos as f64 * row - (page - row) * where_);
}

/// Next / previous row, first / last, a page down / up; forward opens the
/// row (or steps into it), backward closes it (or goes to its parent)
unsafe fn move_by(p: P, action: c_int) {
    let n = gio::g_list_model_get_n_items((*p).selection.cast());
    let cur = gtk::gtk_single_selection_get_selected((*p).selection);
    let none = cur == gtk::GTK_INVALID_LIST_POSITION || cur >= n;
    if n == 0 {
        return;
    }
    match action {
        nav_keys::DOWN => select_pos(p, if none { 0 } else { (cur + 1).min(n - 1) }, true),
        nav_keys::UP => select_pos(p, if none || cur == 0 { 0 } else { cur - 1 }, true),
        nav_keys::FIRST => select_pos(p, 0, true),
        nav_keys::LAST => select_pos(p, n - 1, true),
        nav_keys::PAGE_DOWN => select_pos(p, if none { 0 } else { (cur + page_rows(p, n)).min(n - 1) }, true),
        nav_keys::PAGE_UP => {
            let rows = page_rows(p, n);
            select_pos(p, if none || cur < rows { 0 } else { cur - rows }, true);
        }
        nav_keys::FORWARD | nav_keys::BACKWARD => {
            if none {
                return;
            }
            let row = row_at(p, cur);
            let expandable = gtk::gtk_tree_list_row_is_expandable(row) != FALSE;
            let expanded = gtk::gtk_tree_list_row_get_expanded(row) != FALSE;
            if action == nav_keys::FORWARD {
                if expandable && !expanded {
                    set_row_expanded(p, row, true);
                } else if expanded && cur + 1 < n {
                    select_pos(p, cur + 1, true);
                }
            } else if expandable && expanded {
                set_row_expanded(p, row, false);
            } else {
                let parent = gtk::gtk_tree_list_row_get_parent(row);
                if !parent.is_null() {
                    select_pos(p, gtk::gtk_tree_list_row_get_position(parent), true);
                    gobject::g_object_unref(parent.cast());
                }
            }
            gobject::g_object_unref(row.cast());
            queue_collapse_button(p);
        }
        nav_keys::CENTER => scroll_selected(p, 0.5),
        nav_keys::TOP => scroll_selected(p, 0.0),
        nav_keys::BOTTOM => scroll_selected(p, 1.0),
        nav_keys::RECENTER => {
            const WHERE: [f64; 3] = [0.5, 0.0, 1.0];
            scroll_selected(p, WHERE[(*p).recenter_step]);
            (*p).recenter_step = ((*p).recenter_step + 1) % 3;
        }
        _ => {}
    }
}

// --- Keys of the list ------------------------------------------------------

/// A prefix typed before the focus left does not carry over
pub(super) unsafe extern "C" fn on_list_focus_enter(_ctrl: *mut gtk::GtkEventControllerFocus, data: *mut c_void) {
    let p = data as P;
    (*p).prefix = nav_keys::PREFIX_NONE;
    (*p).recenter_step = 0;
}

/// The navigation keys of the owner's mode (moving, searching, panel
/// keys); Escape: back to the content; s: sort; c: collapse / expand all;
/// q: hide (Enter goes to the entry)
pub(super) unsafe extern "C" fn on_list_key(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                 state: c_uint, data: *mut c_void) -> Gboolean {
    let p = data as P;
    if (*p).detached {
        return FALSE;
    }
    let style = match (*p).cb.nav_style {
        Some(f) => f((*p).data),
        None => nav_keys::NOTEPAD,
    };
    let mut next = nav_keys::PREFIX_NONE;
    let action = nav_keys_lookup(style, (*p).prefix, keyval, state, Some(&mut next));
    (*p).prefix = next;
    if action != nav_keys::RECENTER && action != nav_keys::PENDING {
        (*p).recenter_step = 0;
    }
    match action {
        nav_keys::NONE => {}
        nav_keys::DOWN | nav_keys::UP | nav_keys::FORWARD | nav_keys::BACKWARD | nav_keys::FIRST | nav_keys::LAST |
        nav_keys::PAGE_DOWN | nav_keys::PAGE_UP | nav_keys::CENTER | nav_keys::TOP | nav_keys::BOTTOM |
        nav_keys::RECENTER => {
            move_by(p, action);
            return TRUE;
        }
        nav_keys::SEARCH | nav_keys::SEARCH_BACKWARD => {
            search_open(p, style, action == nav_keys::SEARCH_BACKWARD);
            return TRUE;
        }
        nav_keys::SEARCH_NEXT | nav_keys::SEARCH_PREV => {
            search_again(p, style, action == nav_keys::SEARCH_NEXT);
            return TRUE;
        }
        nav_keys::PANEL_NEXT | nav_keys::PANEL_PREV | nav_keys::TAB_NEXT | nav_keys::TAB_PREV | nav_keys::TAB_CLOSE => {
            if let Some(f) = (*p).cb.panel_action {
                f((*p).data, action);
            }
            return TRUE;
        }
        _ => return TRUE, // prefixes, and keys with no use here
    }
    if state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SUPER_MASK) != 0 {
        return FALSE;
    }
    match keyval as i32 {
        gdk::GDK_KEY_Escape => {
            if let Some(f) = (*p).cb.escape {
                f((*p).data);
            }
            TRUE
        }
        gdk::GDK_KEY_s => {
            if !(*p).entries.is_null() && gtk::gtk_widget_get_visible((*p).sort_button) != FALSE {
                toggle_sort(p);
            }
            TRUE
        }
        gdk::GDK_KEY_c => {
            toggle_collapse_all(p);
            TRUE
        }
        gdk::GDK_KEY_q => {
            call_close(p);
            TRUE
        }
        _ => FALSE,
    }
}

