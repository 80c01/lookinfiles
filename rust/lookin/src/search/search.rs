//! Search bars of the explorer and the preview (search/search.rs). Each
//! panel has its own bar, at its bottom, drawn like the search of an editor
//! tab in the global mode: Notepad find bar (Find Next / Find Prev), Emacs
//! I-search minibuffer (match count, Failing / Wrapped prompt), Vim "/"
//! command line (E486 message).

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::editor::editor_modes::editor_modes_load_css;
use crate::explorer::explorer_row::RowObj;
use crate::gtk_glue::{app_object, app_widget};
use crate::explorer::nav_keys::nav_keys_search_lookup;
use crate::explorer::tree_nav::{tree_nav_select, tree_nav_selected_row, tree_nav_tree};
use crate::gettext::tr;
use crate::theme::icons::icon_button;
use crate::theme::text_tags::{text_tag_create, TagVal};
use crate::widgets::panels::nav_style;
use gtk4::glib::translate::IntoGlib;
use gtk4::glib::{self, Propagation};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint, CStr};
use std::rc::{Rc, Weak};

type Widget = gtk4::ffi::GtkWidget;

/// matches counted for the Emacs [n/total]
const SEARCH_MAX_COUNT: c_int = 1000;

use crate::explorer::nav_keys::{NAV_STYLE_EMACS, NAV_STYLE_NOTEPAD, NAV_STYLE_VIM};

use crate::explorer::nav_keys::{NAV_SEARCH_KEY_ACCEPT, NAV_SEARCH_KEY_CANCEL, NAV_SEARCH_KEY_NEXT,
                                NAV_SEARCH_KEY_PREV};

/// Search bar of the explorer or the preview, drawn like the search of an
/// editor tab in the global mode: Notepad find bar, Emacs I-search
/// minibuffer, Vim "/" command line
#[derive(Clone)]
struct AppSearchBar {
    bar: gtk4::Box,
    row: gtk4::Box,       // the prompt, the entry, the buttons
    prompt: gtk4::Label,  // "Find:", "I-search:", "/"
    entry: gtk4::Entry,
    echo: gtk4::Label,    // match count, wrap or failure message
    buttons: gtk4::Box,   // Notepad: Find Next, Find Prev, close
}

/// A document shown as pages, which searches its own text (pdf_find.rs)
pub trait PagesSearch {
    /// Go to the next match, or the previous one; mark: the bar is open,
    /// highlight them all. The outcome comes by search_pages_report().
    fn find(&self, term: &str, forward: bool, mark: bool);
    /// The bar closes: the last match stays selected
    fn close(&self);
    /// Forget the last match
    fn cancel(&self);
}

/// Both search bars and the open or last search, private to this file
struct Search {
    explorer_bar: RefCell<Option<AppSearchBar>>, // at the bottom of the explorer
    viewer_bar: RefCell<Option<AppSearchBar>>,   // at the bottom of the preview
    term: RefCell<String>,      // text of the open or last search, empty if none
    in_viewer: Cell<bool>,      // '/' opened from the viewer, not the list
    backward: Cell<bool>,       // bar opened backward (Emacs C-r)
    origin_row: Cell<c_int>,    // explorer row position when the bar opened (C-g goes back)
    origin_scroll: Cell<f64>,   // viewer scroll when the bar opened
    viewer_match: Cell<c_int>,  // last viewer match (char offset), -1 = none
    viewer_match_len: Cell<c_int>, // its length in characters
    pages: RefCell<Option<Weak<dyn PagesSearch>>>, // searched instead of the text while alive
}

/// The search state of an application, in its Ext (search_init() to
/// search_free())
#[derive(Default)]
struct SearchSlot(RefCell<Option<Rc<Search>>>);

/// The search state of the application, if search_init() was done
fn search_of(app: App) -> Option<Rc<Search>> {
    app.ext.get::<SearchSlot>().and_then(|s| s.0.borrow().clone())
}

/// The search state of app is there (search_init() to search_free())
pub fn search_exists(app: App) -> bool {
    app.ext.get::<SearchSlot>().is_some_and(|s| s.0.borrow().is_some())
}

/// The search state of the application (search_init() done)
fn search(app: App) -> Rc<Search> {
    search_of(app).expect("search_init() done")
}

/// The visible rows of the explorer: their number, the row at a position
fn n_visible(app: App) -> c_uint {
    tree_nav_tree(app).map_or(0, |t| t.n_visible())
}

fn visible_row(app: App, position: c_uint) -> Option<RowObj> {
    tree_nav_tree(app)?.visible_row(position)
}

/// The position of the selected row among the visible ones, -1 if none
fn selected_position(app: App) -> c_int {
    let (Some(tree), Some(row)) = (tree_nav_tree(app), tree_nav_selected_row(app)) else { return -1 };
    tree.position(&row).map_or(-1, |p| p as c_int)
}

/// A widget of the application's data (NULL: None; referenced without
/// sinking: a floating one stays floating)
fn wrap<T: IsA<gtk4::Widget>>(w: *mut Widget) -> Option<T> {
    app_widget::<gtk4::Widget>(w).and_then(|w| w.downcast().ok())
}

/// The text of the preview, or None
fn viewer_buffer(app: App) -> Option<gtk4::TextBuffer> {
    app_object(app.buffer.ptr())
}

fn text_view(app: App) -> Option<gtk4::TextView> {
    wrap(app.text_view.ptr())
}

/// Search state: created before the bars, freed at exit (`app` the
/// application)
pub fn search_init(app: App) {
    let s = Rc::new(Search {
        explorer_bar: RefCell::new(None),
        viewer_bar: RefCell::new(None),
        term: RefCell::new(String::new()),
        in_viewer: Cell::new(false),
        backward: Cell::new(false),
        origin_row: Cell::new(0),
        origin_scroll: Cell::new(0.0),
        viewer_match: Cell::new(-1),
        viewer_match_len: Cell::new(0),
        pages: RefCell::new(None),
    });
    let old = app.ext.get_or_init::<SearchSlot>().0.replace(Some(s));
    drop(old); // out of the borrow
}

pub fn search_free(app: App) {
    let old = app.ext.take::<SearchSlot>();
    drop(old); // out of the borrow
}

/// The preview shows something else: the next search starts from the top
pub fn search_forget_viewer_match(app: App) {
    if let Some(s) = search_of(app) {
        s.viewer_match.set(-1);
    }
}

/// The preview shows a document that searches its own pages, as long as it
/// is alive
pub fn search_set_pages(app: App, pages: Weak<dyn PagesSearch>) {
    if let Some(s) = search_of(app) {
        s.pages.replace(Some(pages));
    }
}

/// The pages shown in the preview, if it shows some
fn pages_search(app: App) -> Option<Rc<dyn PagesSearch>> {
    search_of(app)?.pages.borrow().as_ref()?.upgrade()
}

/// The outcome of PagesSearch::find()
pub fn search_pages_report(app: App, result: SearchResult, index: c_int, total: c_int) {
    if search_of(app).is_some_and(|s| s.in_viewer.get()) {
        report(app, result, index, total.min(SEARCH_MAX_COUNT));
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SearchResult {
    Found,
    Wrapped, // found after going around the end
    Failed,
}

fn active_bar(app: App) -> Option<AppSearchBar> {
    let s = search(app);
    if s.in_viewer.get() { s.viewer_bar.borrow().clone() } else { s.explorer_bar.borrow().clone() }
}

/// Vertical scroll of the preview
fn viewer_vadj(app: App) -> Option<gtk4::Adjustment> {
    text_view(app).and_then(|v| v.vadjustment())
}

fn bar_open(app: App) -> bool {
    active_bar(app).is_some_and(|sb| sb.bar.get_visible())
}

// ---------------------------------------------------------------------------
// Case-insensitive matching (char-wise folding)
// ---------------------------------------------------------------------------

/// g_utf8_skip
fn utf8_skip(b: u8) -> usize {
    match b {
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        0xF8..=0xFB => 5,
        0xFC..=0xFD => 6,
        _ => 1,
    }
}

/// g_utf8_get_char(): the code point at the start of p ((gunichar) -1 for a
/// bad lead or continuation byte); p holds the whole sequence
fn utf8_get_char(p: &[u8]) -> u32 {
    let c = p[0];
    let (len, mask) = match c {
        0x00..=0x7F => (1, 0x7F),
        _ if c & 0xE0 == 0xC0 => (2, 0x1F),
        _ if c & 0xF0 == 0xE0 => (3, 0x0F),
        _ if c & 0xF8 == 0xF0 => (4, 0x07),
        _ if c & 0xFC == 0xF8 => (5, 0x03),
        _ if c & 0xFE == 0xFC => (6, 0x01),
        _ => return u32::MAX,
    };
    let mut r = (c & mask) as u32;
    for &b in &p[1..len] {
        if b & 0xC0 != 0x80 {
            return u32::MAX;
        }
        r = (r << 6) | (b & 0x3F) as u32;
    }
    r
}

/// Lower-cased code points of s (the walk of g_utf8_strlen() and
/// g_utf8_next_char(); a sequence cut by the end of s ends the walk where
/// the C read past it)
fn fold_chars(bytes: &[u8]) -> Vec<u32> {
    // g_utf8_get_char() reads the bytes its lead byte announces: NULs after
    // the end stop it as the NUL of the C string did
    let mut padded = Vec::with_capacity(bytes.len() + 8);
    padded.extend_from_slice(bytes);
    padded.extend_from_slice(&[0; 8]);
    let mut cv = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        cv.push(crate::glib::unichar_tolower(utf8_get_char(&padded[i..])));
        i += utf8_skip(bytes[i]);
    }
    cv
}

fn folded_find_from(hcv: &[u32], ncv: &[u32], start: c_int) -> c_int {
    let (hlen, nlen) = (hcv.len() as c_int, ncv.len() as c_int);
    if nlen == 0 || hlen == 0 || nlen > hlen || start < 0 {
        return -1;
    }
    let mut k = start;
    while k <= hlen - nlen {
        if hcv[k as usize] == ncv[0] {
            let mut j = 1;
            while j < nlen && hcv[(k + j) as usize] == ncv[j as usize] {
                j += 1;
            }
            if j == nlen {
                return k;
            }
        }
        k += 1;
    }
    -1
}

/// Case-insensitive search (char-wise folding) from a char-offset anchor
pub fn utf8_ci_find_from(hay: &[u8], needle: &[u8], start: c_int) -> c_int {
    let hcv = fold_chars(crate::glib::until_nul(hay));
    let ncv = fold_chars(crate::glib::until_nul(needle));
    folded_find_from(&hcv, &ncv, start)
}

// ---------------------------------------------------------------------------
// Bar look: the search of an editor tab in the global mode
// ---------------------------------------------------------------------------

const BAR_CLASSES: [&str; 3] = ["notepad-bar", "emacs-minibuffer", "vim-commandline"];
const PROMPT_CLASSES: [&str; 2] = ["emacs-minibuffer-prompt", "vim-commandline-prompt"];
const ENTRY_CLASSES: [&str; 2] = ["emacs-minibuffer-entry", "vim-commandline-entry"];
const ECHO_CLASSES: [&str; 3] = ["emacs-minibuffer-echo", "vim-message-error", "dim-label"];

fn remove_classes(w: &impl IsA<gtk4::Widget>, classes: &[&str]) {
    for c in classes {
        w.remove_css_class(c);
    }
}

fn set_echo(sb: &AppSearchBar, text: Option<&[u8]>, css_class: Option<&str>) {
    remove_classes(&sb.echo, &ECHO_CLASSES);
    if let Some(c) = css_class {
        sb.echo.add_css_class(c);
    }
    let t = crate::glib::until_nul(text.unwrap_or(b""));
    sb.echo.set_text(&String::from_utf8_lossy(t));
    sb.echo.set_visible(!t.is_empty());
}

/// Emacs prompt: "I-search: ", "Failing wrapped I-search backward: "...
fn set_emacs_prompt(app: App, sb: &AppSearchBar, failing: bool, wrapped: bool) {
    let prompt = format!(
        "{}{}I-search{}: ",
        if failing { "Failing " } else { "" },
        if wrapped {
            if failing { "wrapped " } else { "Wrapped " }
        } else {
            ""
        },
        if search(app).backward.get() { " backward" } else { "" }
    );
    sb.prompt.set_text(&prompt);
}

/// The message goes after the entry (Emacs count, Vim message), or on a row
/// of its own below the Notepad buttons, which keep the width of the panel
fn place_echo(sb: &AppSearchBar, own_row: bool) {
    let target: &gtk4::Box = if own_row { &sb.bar } else { &sb.row };
    let Some(parent) = sb.echo.parent().and_downcast::<gtk4::Box>() else { return };
    if &parent == target {
        return;
    }
    parent.remove(&sb.echo); // kept by the bar's state
    if own_row {
        sb.bar.append(&sb.echo);
    } else {
        sb.row.insert_child_after(&sb.echo, Some(&sb.entry));
    }
}

/// Give the bar the look of the global mode (it may change between searches)
fn style_bar(app: App, sb: &AppSearchBar) {
    // SAFETY: the application's data
    let style = nav_style(app);
    let notepad = style == NAV_STYLE_NOTEPAD;
    place_echo(sb, notepad);
    remove_classes(&sb.bar, &BAR_CLASSES);
    remove_classes(&sb.prompt, &PROMPT_CLASSES);
    remove_classes(&sb.entry, &ENTRY_CLASSES);
    sb.buttons.set_visible(notepad);
    // Emacs and Vim: the typed text follows the prompt, with no field frame
    sb.prompt.set_margin_end(if notepad { 6 } else { 0 });
    if notepad {
        sb.entry.remove_css_class("flat");
    } else {
        sb.entry.add_css_class("flat");
    }
    set_echo(sb, None, None);
    match style {
        NAV_STYLE_EMACS => {
            sb.bar.add_css_class("emacs-minibuffer");
            sb.prompt.add_css_class("emacs-minibuffer-prompt");
            sb.entry.add_css_class("emacs-minibuffer-entry");
            set_emacs_prompt(app, sb, false, false);
        }
        NAV_STYLE_VIM => {
            sb.bar.add_css_class("vim-commandline");
            sb.prompt.add_css_class("vim-commandline-prompt");
            sb.entry.add_css_class("vim-commandline-entry");
            sb.prompt.set_text(if search(app).backward.get() { "?" } else { "/" });
        }
        _ => {
            sb.bar.add_css_class("notepad-bar");
            sb.prompt.set_text(&tr("Find:").to_string_lossy());
        }
    }
}

/// Show the outcome of a search the way the mode's editor does
fn report(app: App, result: SearchResult, index: c_int, total: c_int) {
    if !bar_open(app) {
        return;
    }
    let Some(sb) = active_bar(app) else { return };
    let term = search(app).term.borrow().clone();
    let empty = term.is_empty();
    // SAFETY: the application's data
    match nav_style(app) {
        NAV_STYLE_EMACS => {
            let failing = !empty && result == SearchResult::Failed;
            set_emacs_prompt(app, &sb, failing, !empty && result == SearchResult::Wrapped);
            let more = if total >= SEARCH_MAX_COUNT { "+" } else { "" };
            let msg = (!empty).then(|| {
                if failing {
                    format!("[?/{total}{more}]")
                } else {
                    format!("[{index}/{total}{more}]")
                }
            });
            set_echo(&sb, msg.as_ref().map(|m| m.as_bytes()), Some("emacs-minibuffer-echo"));
        }
        NAV_STYLE_VIM => {
            if !empty && result == SearchResult::Failed {
                let msg = format!("E486: Pattern not found: {term}");
                set_echo(&sb, Some(msg.as_bytes()), Some("vim-message-error"));
            } else if !empty && result == SearchResult::Wrapped {
                let msg: &[u8] = if search(app).backward.get() {
                    b"search hit TOP, continuing at BOTTOM"
                } else {
                    b"search hit BOTTOM, continuing at TOP"
                };
                set_echo(&sb, Some(msg), Some("vim-message-error"));
            } else {
                set_echo(&sb, None, None);
            }
        }
        _ => {
            let msg = (!empty && result == SearchResult::Failed)
                .then(|| crate::glib::printf_s(&tr("Cannot find \"%s\""), term.as_bytes()));
            set_echo(&sb, msg.as_deref(), Some("dim-label"));
        }
    }
}

// ---------------------------------------------------------------------------
// Explorer search: row names
// ---------------------------------------------------------------------------

fn row_matches(app: App, row: Option<&RowObj>) -> bool {
    let term = search(app).term.borrow().clone();
    let Some(row) = row.filter(|_| !term.is_empty()) else { return false };
    let hay = crate::glib::casefold(&row.name_bytes());
    let needle = crate::glib::casefold(term.as_bytes());
    hay.windows(needle.len().max(1)).any(|w| w == needle.as_slice()) || needle.is_empty()
}

/// Matching visible rows, and the 1-based index of the selected one
fn report_rows(app: App, result: SearchResult) {
    if search(app).in_viewer.get() || !bar_open(app) {
        return;
    }
    let (mut total, mut index) = (0, 0);
    let selected = tree_nav_selected_row(app);
    let n = n_visible(app);
    let mut i: c_uint = 0;
    while i < n && total < SEARCH_MAX_COUNT {
        let row = visible_row(app, i);
        if row_matches(app, row.as_ref()) {
            total += 1;
            if row.is_some() && row == selected {
                index = total;
            }
        }
        i += 1;
    }
    report(app, result, index, total);
}

/// `app` the application
fn explorer_search(app: App, direction: c_int) -> SearchResult {
    let n = n_visible(app) as c_int;
    if n == 0 {
        return SearchResult::Failed;
    }
    let cur = selected_position(app);
    for k in 1..=n {
        let idx = if direction > 0 {
            ((cur + k) % n + n) % n
        } else {
            ((cur - k) % n + n) % n
        };
        let row = visible_row(app, idx as c_uint);
        if let Some(row) = row.filter(|r| row_matches(app, Some(r))) {
            tree_nav_select(app, &row);
            let wrapped = cur >= 0 && if direction > 0 { idx <= cur } else { idx >= cur };
            return if wrapped { SearchResult::Wrapped } else { SearchResult::Found };
        }
    }
    SearchResult::Failed
}

fn term_empty(app: App) -> bool {
    search(app).term.borrow().is_empty()
}

/// Select the next (direction > 0) or previous visible row whose name matches
pub fn do_search(app: App, direction: c_int) {
    if term_empty(app) {
        return;
    }
    let result = explorer_search(app, direction);
    report_rows(app, result);
}

// ---------------------------------------------------------------------------
// Preview search: the text of the viewer
// ---------------------------------------------------------------------------

/// Matches in the text (capped), and the 1-based index of the one at match
fn count_matches(hcv: &[u32], ncv: &[u32], match_: c_int, index: &mut c_int) -> c_int {
    let mut total = 0;
    *index = 0;
    let mut m = folded_find_from(hcv, ncv, 0);
    while m >= 0 && total < SEARCH_MAX_COUNT {
        total += 1;
        if m == match_ {
            *index = total;
        }
        m = folded_find_from(hcv, ncv, m + 1);
    }
    total
}

// Viewer matches are tagged (palette roles editor_match and
// editor_match_current) rather than selected while the bar is open: the
// unfocused selection is too faint to see. The bar closing selects the
// current match.
const VIEWER_MATCH_TAG: &CStr = c"viewer-search-match";
const VIEWER_CURRENT_TAG: &CStr = c"viewer-search-current";
const VIEWER_MAX_TAGGED: c_int = 20000;

fn viewer_tag(buf: &gtk4::TextBuffer, name: &CStr, bg: &'static CStr) -> gtk4::TextTag {
    let tag = text_tag_create(buf, Some(name), true, &[(c"background", TagVal::S(bg))]);
    // Above the syntax highlighting
    tag.set_priority(buf.tag_table().size() - 1);
    tag
}

fn viewer_clear_tags(buf: &gtk4::TextBuffer) {
    let (s, e) = buf.bounds();
    for name in [VIEWER_MATCH_TAG, VIEWER_CURRENT_TAG] {
        if let Some(tag) = buf.tag_table().lookup(name.to_str().unwrap_or_default()) {
            buf.remove_tag(&tag, &s, &e);
        }
    }
}

fn viewer_tag_range(buf: &gtk4::TextBuffer, tag: &gtk4::TextTag, offset: c_int, len: c_int) {
    let s = buf.iter_at_offset(offset);
    let e = buf.iter_at_offset(offset + len);
    buf.apply_tag(tag, &s, &e);
}

fn viewer_tag_matches(buf: &gtk4::TextBuffer, hcv: &[u32], ncv: &[u32], match_: c_int) {
    let all = viewer_tag(buf, VIEWER_MATCH_TAG, c"@editor_match");
    let current = viewer_tag(buf, VIEWER_CURRENT_TAG, c"@editor_match_current");
    let nlen = ncv.len() as c_int;
    let mut count = 0;
    let mut m = folded_find_from(hcv, ncv, 0);
    while m >= 0 && count < VIEWER_MAX_TAGGED {
        viewer_tag_range(buf, &all, m, nlen);
        count += 1;
        m = folded_find_from(hcv, ncv, m + nlen);
    }
    if match_ >= 0 {
        viewer_tag_range(buf, &current, match_, nlen);
    }
}

pub fn do_viewer_search(app: App, direction: c_int) {
    if term_empty(app) {
        return;
    }
    let s = search(app);
    if let Some(pages) = pages_search(app) {
        let term = s.term.borrow().clone();
        pages.find(&term, direction > 0, s.in_viewer.get() && bar_open(app));
        return;
    }
    let Some(buf) = viewer_buffer(app) else { return };
    let text = buf.text(&buf.start_iter(), &buf.end_iter(), false);
    if text.is_empty() {
        if s.in_viewer.get() {
            report(app, SearchResult::Failed, 0, 0);
        }
        return;
    }

    let hcv = fold_chars(text.as_bytes());
    drop(text);
    let ncv = fold_chars(s.term.borrow().as_bytes());
    let (hlen, nlen) = (hcv.len() as c_int, ncv.len() as c_int);
    let vm = s.viewer_match.get();
    let anchor = if vm >= 0 && vm < hlen { vm } else { -1 };

    let mut match_ = -1;
    let mut wrapped = false;
    if direction > 0 {
        let from = if anchor >= 0 { anchor + 1 } else { 0 };
        match_ = folded_find_from(&hcv, &ncv, from);
        if match_ < 0 && from > 0 {
            match_ = folded_find_from(&hcv, &ncv, 0);
            wrapped = match_ >= 0;
        }
    } else {
        // Last match before the anchor, else the last one of the text
        let limit = if anchor >= 0 { anchor } else { hlen };
        let mut last = -1;
        let mut m = folded_find_from(&hcv, &ncv, 0);
        while m >= 0 {
            if m < limit {
                match_ = m;
            }
            last = m;
            m = folded_find_from(&hcv, &ncv, m + 1);
        }
        if match_ < 0 && anchor >= 0 && last >= 0 {
            match_ = last;
            wrapped = true;
        }
    }

    let mut index = 0;
    let mut total = 0;
    let tagged = s.in_viewer.get() && bar_open(app);
    viewer_clear_tags(&buf);
    if tagged {
        viewer_tag_matches(&buf, &hcv, &ncv, match_);
    }
    if match_ >= 0 {
        let mut ms = buf.iter_at_offset(match_);
        let me = buf.iter_at_offset(match_ + nlen);
        buf.select_range(&ms, if tagged { &ms } else { &me });
        s.viewer_match_len.set(nlen);
        if let Some(view) = text_view(app) {
            view.scroll_to_iter(&mut ms, 0.0, true, 0.0, 0.5);
        }
        s.viewer_match.set(match_);
    }
    if s.in_viewer.get() && bar_open(app) {
        if nav_style(app) == NAV_STYLE_EMACS {
            total = count_matches(&hcv, &ncv, match_, &mut index);
        }
        let result = if match_ < 0 {
            SearchResult::Failed
        } else if wrapped {
            SearchResult::Wrapped
        } else {
            SearchResult::Found
        };
        report(app, result, index, total);
    }
}

// ---------------------------------------------------------------------------
// Opening, closing and keys
// ---------------------------------------------------------------------------

/// Open the search bar of the explorer or of the viewer; backward (Emacs
/// C-r) searches upward as you type
pub fn show_search(app: App, from_viewer: bool, backward: bool) {
    // One bar at a time: the other panel's one closes
    let s = search(app);
    let other = if from_viewer { s.explorer_bar.borrow().clone() } else { s.viewer_bar.borrow().clone() };
    if let Some(other) = other {
        other.bar.set_visible(false);
    }
    s.in_viewer.set(from_viewer);
    s.backward.set(backward);
    // Where C-g (Emacs) goes back to
    let origin = selected_position(app);
    s.origin_row.set(origin);
    s.origin_scroll.set(viewer_vadj(app).map_or(0.0, |v| v.value()));
    let Some(sb) = active_bar(app) else { return };
    style_bar(app, &sb);
    sb.bar.set_visible(true);
    sb.entry.grab_focus();
    // The last text stays selected: typing starts a new search, Emacs C-s /
    // Notepad F3 search it again
    sb.entry.select_region(0, -1);
}

pub fn hide_search(app: App) {
    let s = search(app);
    if let Some(sb) = active_bar(app) {
        sb.bar.set_visible(false);
    }
    let pages = pages_search(app).filter(|_| s.in_viewer.get());
    if let Some(pages) = pages {
        pages.close();
    } else if let Some(buf) = viewer_buffer(app).filter(|_| s.in_viewer.get()) {
        viewer_clear_tags(&buf);
        // Select the match the bar left (cancel_search resets it)
        let (m, len) = (s.viewer_match.get(), s.viewer_match_len.get());
        if m >= 0 && m + len <= buf.end_iter().offset() {
            buf.select_range(&buf.iter_at_offset(m), &buf.iter_at_offset(m + len));
        }
    }
    // Return to the panel that opened the bar
    let back = if s.in_viewer.get() { app.text_view.ptr() } else { app.tree_view.ptr() };
    if let Some(w) = wrap::<gtk4::Widget>(back) {
        w.grab_focus();
    }
}

/// Next (+1) / previous (-1) match of the open or last search
pub fn search_again(app: App, direction: c_int) {
    if search(app).in_viewer.get() {
        do_viewer_search(app, direction);
    } else {
        do_search(app, direction);
    }
}

/// The global mode changed: close an open bar
pub fn search_mode_changed(app: App) {
    if bar_open(app) {
        hide_search(app);
    }
}

/// Forget the explorer search (the listing changed; nothing before
/// search_init())
pub fn search_clear_explorer(app: App) {
    let Some(s) = search_of(app) else { return };
    s.term.borrow_mut().clear();
    let bar = s.explorer_bar.borrow().clone();
    if let Some(sb) = bar {
        sb.entry.set_text("");
    }
}

/// Close the bar and go back where the search started
fn cancel_search(app: App) {
    let s = search(app);
    if s.in_viewer.get() {
        if let Some(pages) = pages_search(app) {
            pages.cancel();
        }
        if let Some(buf) = viewer_buffer(app) {
            let it = buf.iter_at_mark(&buf.get_insert());
            buf.select_range(&it, &it);
        }
        if let Some(vadj) = viewer_vadj(app) {
            vadj.set_value(s.origin_scroll.get());
        }
        s.viewer_match.set(-1);
    } else {
        let origin = s.origin_row.get();
        if origin >= 0 && (origin as c_uint) < n_visible(app) {
            if let Some(row) = visible_row(app, origin as c_uint) {
                tree_nav_select(app, &row);
            }
        }
    }
    hide_search(app);
}

fn on_search_changed(app: App, entry: &gtk4::Entry) {
    if !bar_open(app) || active_bar(app).is_none_or(|sb| &sb.entry != entry) {
        return; // text set by the program (cleared on directory change)
    }
    let s = search(app);
    let term = entry.text().to_string();
    let empty = term.is_empty();
    *s.term.borrow_mut() = term;
    let direction = if s.backward.get() { -1 } else { 1 };
    if empty {
        report(app, SearchResult::Found, 0, 0);
    } else if s.in_viewer.get() {
        do_viewer_search(app, direction);
    } else if row_matches(app, tree_nav_selected_row(app).as_ref()) {
        // The selected row stays while it still matches the longer text
        report_rows(app, SearchResult::Found);
    } else {
        do_search(app, direction);
    }
}

/// Keys of the global mode (nav_keys.rs): Emacs C-s / C-r / C-g, Notepad
/// Enter / F3 / Shift+F3; Escape closes the bar in every mode
fn on_search_key_press(app: App, keyval: gtk4::gdk::Key, state: gtk4::gdk::ModifierType) -> Propagation {
    match nav_keys_search_lookup(nav_style(app), keyval.into_glib(), state.bits()) {
        NAV_SEARCH_KEY_NEXT => search_again(app, 1),
        NAV_SEARCH_KEY_PREV => search_again(app, -1),
        NAV_SEARCH_KEY_ACCEPT => hide_search(app),
        NAV_SEARCH_KEY_CANCEL => cancel_search(app),
        _ => return Propagation::Proceed,
    }
    Propagation::Stop
}

/// A Notepad bar button whose label shrinks with the panel
fn bar_button_new(text: &CStr, tooltip: &CStr) -> gtk4::Button {
    let label = gtk4::Label::new(Some(&text.to_string_lossy()));
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    let btn = gtk4::Button::new();
    btn.set_child(Some(&label));
    btn.set_tooltip_text(Some(&tooltip.to_string_lossy()));
    btn
}

/// Find Next / Find Prev: the focus back in the entry
fn find_again(app: App, direction: c_int) {
    search_again(app, direction);
    if let Some(sb) = active_bar(app) {
        sb.entry.grab_focus();
    }
}

/// Build the search bar of the explorer or of the preview; returns its
/// widget, to put at the bottom of the panel (the search state keeps a
/// reference until search_free(); `app` the application, search_init()
/// done, outliving the bar's handlers)
pub fn search_bar_new(app: App, in_viewer: bool) -> *mut Widget {
    editor_modes_load_css();

    let bar = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    bar.set_visible(false);
    // The prompt's margin (style_bar()) sets the gap before the entry
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    bar.append(&row);

    let prompt = gtk4::Label::new(Some(&tr("Find:").to_string_lossy()));
    let entry = gtk4::Entry::new();
    entry.set_width_chars(5);
    entry.set_hexpand(true);
    entry.set_margin_end(6);

    let echo = gtk4::Label::new(Some(""));
    echo.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    echo.set_xalign(0.0);
    echo.set_visible(false);

    let buttons = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let next = bar_button_new(&tr("Find Next"), &tr("Find Next (Enter / F3)"));
    let prev = bar_button_new(&tr("Find Prev"), &tr("Find Previous (Shift+Enter / Shift+F3)"));
    let close = icon_button(c"window-close", Some(&tr("Close Find Bar (Esc)")));
    next.connect_clicked(move |_| find_again(app, 1));
    prev.connect_clicked(move |_| find_again(app, -1));
    close.connect_clicked(move |_| hide_search(app));
    buttons.append(&next);
    buttons.append(&prev);
    buttons.append(&close);

    row.append(&prompt);
    row.append(&entry);
    row.append(&echo);
    row.append(&buttons);

    // The bar is in place before its signals (the C wrote to it as it went)
    let sb = AppSearchBar { bar: bar.clone(), row, prompt, entry: entry.clone(), echo, buttons };
    let s = search(app);
    if in_viewer {
        *s.viewer_bar.borrow_mut() = Some(sb);
    } else {
        *s.explorer_bar.borrow_mut() = Some(sb);
    }
    entry.connect_changed(move |entry| on_search_changed(app, entry));
    entry.connect_activate(move |_| hide_search(app));
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, keyval, _, state| on_search_key_press(app, keyval, state));
    entry.add_controller(keys);
    glib::object::ObjectType::as_ptr(&bar).cast()
}
