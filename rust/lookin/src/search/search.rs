//! Search bars of the explorer and the preview (search/search.rs). Each
//! panel has its own bar, at its bottom, drawn like the search of an editor
//! tab in the global mode: Notepad find bar (Find Next / Find Prev), Emacs
//! I-search minibuffer (match count, Failing / Wrapped prompt), Vim "/"
//! command line (E486 message).

use crate::core::app_types::AppData;
use crate::editor::editor_modes::editor_modes_load_css;
use crate::explorer::explorer_row::ExplorerRow;
use crate::explorer::explorer_tree::{explorer_tree_n_visible, explorer_tree_position, explorer_tree_visible_row};
use crate::explorer::nav_keys::nav_keys_search_lookup;
use crate::explorer::tree_nav::{select_row, tree_nav_selected};
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE};
use crate::theme::icons::icon_button;
use crate::theme::text_tags::{text_tag_create, TagVal};
use crate::widgets::panels::app_nav_style;
use gtk4::glib::ffi as gffi;
use gtk4::glib::translate::{from_glib_borrow, from_glib_none, IntoGlib};
use gtk4::glib::{self, Propagation};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::ptr::null_mut;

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

/// Both search bars and the open or last search, private to this file
#[derive(Default)]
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
}

/// The search state of the application (search_init() done)
fn search<'a>(app: *mut AppData) -> &'a Search {
    // SAFETY: the application's data; its search is set by search_init()
    // and lives until search_free() at exit
    unsafe { &*((*app).search as *const Search) }
}

/// A widget of the application's data (NULL: None)
fn wrap<T: IsA<gtk4::Widget>>(w: *mut Widget) -> Option<T> {
    // SAFETY: NULL or a live widget of the application (borrowed, then
    // referenced: a floating one stays floating)
    (!w.is_null()).then(|| unsafe { from_glib_borrow::<_, gtk4::Widget>(w).clone() }).and_then(|w| w.downcast().ok())
}

/// The text of the preview, or None
fn viewer_buffer(app: *mut AppData) -> Option<gtk4::TextBuffer> {
    // SAFETY: the application's data; its buffer NULL or live
    unsafe { (!(*app).buffer.is_null()).then(|| from_glib_none((*app).buffer)) }
}

fn text_view(app: *mut AppData) -> Option<gtk4::TextView> {
    // SAFETY: the application's data
    wrap(unsafe { (*app).text_view })
}

/// Search state: created before the bars, freed at exit
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn search_init(app: *mut AppData) {
    let s = Box::new(Search { viewer_match: Cell::new(-1), ..Search::default() });
    (*app).search = Box::into_raw(s).cast();
}

/// # Safety
/// `app` the application.
pub unsafe extern "C" fn search_free(app: *mut AppData) {
    if (*app).search.is_null() {
        return;
    }
    drop(Box::from_raw((*app).search as *mut Search));
    (*app).search = null_mut();
}

/// The preview shows something else: the next search starts from the top
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn search_forget_viewer_match(app: *mut AppData) {
    if !(*app).search.is_null() {
        search(app).viewer_match.set(-1);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum SearchResult {
    Found,
    Wrapped, // found after going around the end
    Failed,
}

fn active_bar(app: *mut AppData) -> Option<AppSearchBar> {
    let s = search(app);
    if s.in_viewer.get() { s.viewer_bar.borrow().clone() } else { s.explorer_bar.borrow().clone() }
}

/// Vertical scroll of the preview
fn viewer_vadj(app: *mut AppData) -> Option<gtk4::Adjustment> {
    text_view(app).and_then(|v| v.vadjustment())
}

fn bar_open(app: *mut AppData) -> bool {
    active_bar(app).is_some_and(|sb| sb.bar.is_visible())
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
        // SAFETY: padded holds the longest sequence past i
        cv.push(crate::glib::unichar_tolower(unsafe { gffi::g_utf8_get_char(padded.as_ptr().add(i).cast()) }));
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
///
/// # Safety
/// C strings.
pub unsafe extern "C" fn utf8_ci_find_from(hay: *const c_char, needle: *const c_char, start: c_int) -> c_int {
    let hcv = fold_chars(CStr::from_ptr(hay).to_bytes());
    let ncv = fold_chars(CStr::from_ptr(needle).to_bytes());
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
fn set_emacs_prompt(app: *mut AppData, sb: &AppSearchBar, failing: bool, wrapped: bool) {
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
fn style_bar(app: *mut AppData, sb: &AppSearchBar) {
    // SAFETY: the application's data
    let style = unsafe { app_nav_style(app) };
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
fn report(app: *mut AppData, result: SearchResult, index: c_int, total: c_int) {
    if !bar_open(app) {
        return;
    }
    let Some(sb) = active_bar(app) else { return };
    let term = search(app).term.borrow().clone();
    let empty = term.is_empty();
    // SAFETY: the application's data
    match unsafe { app_nav_style(app) } {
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

fn row_matches(app: *mut AppData, row: *mut ExplorerRow) -> bool {
    let term = search(app).term.borrow().clone();
    if row.is_null() || term.is_empty() {
        return false;
    }
    // SAFETY: a live row of the explorer, its name NULL or a C string
    let name = unsafe { crate::glib::cstr((*row).name) }.unwrap_or(b"");
    let hay = crate::glib::casefold(name);
    let needle = crate::glib::casefold(term.as_bytes());
    hay.windows(needle.len().max(1)).any(|w| w == needle.as_slice()) || needle.is_empty()
}

/// Matching visible rows, and the 1-based index of the selected one
fn report_rows(app: *mut AppData, result: SearchResult) {
    if search(app).in_viewer.get() || !bar_open(app) {
        return;
    }
    let (mut total, mut index) = (0, 0);
    // SAFETY: the application's data and its explorer tree
    unsafe {
        let selected = tree_nav_selected(app);
        let n = explorer_tree_n_visible((*app).tree);
        let mut i: c_uint = 0;
        while i < n && total < SEARCH_MAX_COUNT {
            let row = explorer_tree_visible_row((*app).tree, i);
            if row_matches(app, row) {
                total += 1;
                if row == selected {
                    index = total;
                }
            }
            i += 1;
        }
    }
    report(app, result, index, total);
}

/// # Safety
/// `app` the application, its explorer tree live.
unsafe fn explorer_search(app: *mut AppData, direction: c_int) -> SearchResult {
    let n = explorer_tree_n_visible((*app).tree) as c_int;
    if n == 0 {
        return SearchResult::Failed;
    }
    let selected = tree_nav_selected(app);
    let cur = if selected.is_null() { -1 } else { explorer_tree_position((*app).tree, selected) };
    for k in 1..=n {
        let idx = if direction > 0 {
            ((cur + k) % n + n) % n
        } else {
            ((cur - k) % n + n) % n
        };
        let row = explorer_tree_visible_row((*app).tree, idx as c_uint);
        if row_matches(app, row) {
            select_row(app, row);
            let wrapped = cur >= 0 && if direction > 0 { idx <= cur } else { idx >= cur };
            return if wrapped { SearchResult::Wrapped } else { SearchResult::Found };
        }
    }
    SearchResult::Failed
}

fn term_empty(app: *mut AppData) -> bool {
    search(app).term.borrow().is_empty()
}

/// Select the next (direction > 0) or previous visible row whose name matches
///
/// # Safety
/// `app` the application, search_init() done.
pub unsafe extern "C" fn do_search(app: *mut AppData, direction: c_int) {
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

/// # Safety
/// `app` the application, search_init() done.
pub unsafe extern "C" fn do_viewer_search(app: *mut AppData, direction: c_int) {
    if term_empty(app) {
        return;
    }
    let s = search(app);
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
        if app_nav_style(app) == NAV_STYLE_EMACS {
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
///
/// # Safety
/// `app` the application, search_init() done.
pub unsafe extern "C" fn show_search(app: *mut AppData, from_viewer: Gboolean, backward: Gboolean) {
    // One bar at a time: the other panel's one closes
    let s = search(app);
    let other = if from_viewer != FALSE { s.explorer_bar.borrow().clone() } else { s.viewer_bar.borrow().clone() };
    if let Some(other) = other {
        other.bar.set_visible(false);
    }
    s.in_viewer.set(from_viewer != FALSE);
    s.backward.set(backward != FALSE);
    // Where C-g (Emacs) goes back to
    let selected = tree_nav_selected(app);
    s.origin_row.set(if selected.is_null() { -1 } else { explorer_tree_position((*app).tree, selected) });
    s.origin_scroll.set(viewer_vadj(app).map_or(0.0, |v| v.value()));
    let Some(sb) = active_bar(app) else { return };
    style_bar(app, &sb);
    sb.bar.set_visible(true);
    sb.entry.grab_focus();
    // The last text stays selected: typing starts a new search, Emacs C-s /
    // Notepad F3 search it again
    sb.entry.select_region(0, -1);
}

/// # Safety
/// `app` the application, search_init() done.
pub unsafe extern "C" fn hide_search(app: *mut AppData) {
    let s = search(app);
    if let Some(sb) = active_bar(app) {
        sb.bar.set_visible(false);
    }
    if let Some(buf) = viewer_buffer(app).filter(|_| s.in_viewer.get()) {
        viewer_clear_tags(&buf);
        // Select the match the bar left (cancel_search resets it)
        let (m, len) = (s.viewer_match.get(), s.viewer_match_len.get());
        if m >= 0 && m + len <= buf.end_iter().offset() {
            buf.select_range(&buf.iter_at_offset(m), &buf.iter_at_offset(m + len));
        }
    }
    // Return to the panel that opened the bar
    let back = if s.in_viewer.get() { (*app).text_view } else { (*app).tree_view };
    if let Some(w) = wrap::<gtk4::Widget>(back) {
        w.grab_focus();
    }
}

/// Next (+1) / previous (-1) match of the open or last search
///
/// # Safety
/// `app` the application, search_init() done.
pub unsafe extern "C" fn search_again(app: *mut AppData, direction: c_int) {
    if search(app).in_viewer.get() {
        do_viewer_search(app, direction);
    } else {
        do_search(app, direction);
    }
}

/// The global mode changed: close an open bar
///
/// # Safety
/// `app` the application, search_init() done.
pub unsafe extern "C" fn search_mode_changed(app: *mut AppData) {
    if bar_open(app) {
        hide_search(app);
    }
}

/// Forget the explorer search (the listing changed)
///
/// # Safety
/// `app` the application (the C crashed before search_init(): nothing to
/// forget then).
pub unsafe extern "C" fn search_clear_explorer(app: *mut AppData) {
    if (*app).search.is_null() {
        return;
    }
    let s = search(app);
    s.term.borrow_mut().clear();
    let bar = s.explorer_bar.borrow().clone();
    if let Some(sb) = bar {
        sb.entry.set_text("");
    }
}

/// Close the bar and go back where the search started
///
/// # Safety
/// `app` the application, search_init() done.
unsafe fn cancel_search(app: *mut AppData) {
    let s = search(app);
    if s.in_viewer.get() {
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
        if origin >= 0 && (origin as c_uint) < explorer_tree_n_visible((*app).tree) {
            select_row(app, explorer_tree_visible_row((*app).tree, origin as c_uint));
        }
    }
    hide_search(app);
}

/// # Safety
/// `app` the application, search_init() done.
unsafe fn on_search_changed(app: *mut AppData, entry: &gtk4::Entry) {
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
    } else if row_matches(app, tree_nav_selected(app)) {
        // The selected row stays while it still matches the longer text
        report_rows(app, SearchResult::Found);
    } else {
        do_search(app, direction);
    }
}

/// Keys of the global mode (nav_keys.rs): Emacs C-s / C-r / C-g, Notepad
/// Enter / F3 / Shift+F3; Escape closes the bar in every mode
///
/// # Safety
/// `app` the application, search_init() done.
unsafe fn on_search_key_press(app: *mut AppData, keyval: gtk4::gdk::Key, state: gtk4::gdk::ModifierType) -> Propagation {
    match nav_keys_search_lookup(app_nav_style(app), keyval.into_glib(), state.bits()) {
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
///
/// # Safety
/// `app` the application, search_init() done.
unsafe fn find_again(app: *mut AppData, direction: c_int) {
    search_again(app, direction);
    if let Some(sb) = active_bar(app) {
        sb.entry.grab_focus();
    }
}

/// Build the search bar of the explorer or of the preview; returns its
/// widget, to put at the bottom of the panel (the search state keeps a
/// reference until search_free())
///
/// # Safety
/// `app` the application, search_init() done; it outlives the bar's
/// handlers (the bars go with the window, before search_free()).
pub unsafe fn search_bar_new(app: *mut AppData, in_viewer: Gboolean) -> *mut Widget {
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
    // SAFETY (each handler): the application outlives its bars
    next.connect_clicked(move |_| unsafe { find_again(app, 1) });
    prev.connect_clicked(move |_| unsafe { find_again(app, -1) });
    close.connect_clicked(move |_| unsafe { hide_search(app) });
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
    if in_viewer != FALSE {
        *s.viewer_bar.borrow_mut() = Some(sb);
    } else {
        *s.explorer_bar.borrow_mut() = Some(sb);
    }
    // SAFETY (each handler): the application outlives its bars
    entry.connect_changed(move |entry| unsafe { on_search_changed(app, entry) });
    entry.connect_activate(move |_| unsafe { hide_search(app) });
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, keyval, _, state| unsafe { on_search_key_press(app, keyval, state) });
    entry.add_controller(keys);
    glib::object::ObjectType::as_ptr(&bar).cast()
}
