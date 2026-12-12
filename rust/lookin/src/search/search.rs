//! Search bars of the explorer and the preview (src/search/search.h). Each
//! panel has its own bar, at its bottom, drawn like the search of an editor
//! tab in the global mode: Notepad find bar (Find Next / Find Prev), Emacs
//! I-search minibuffer (match count, Failing / Wrapped prompt), Vim "/"
//! command line (E486 message).
//!
//! Written on the C API of GTK, as the C was.

use crate::editor::editor_modes::editor_modes_load_css;
use crate::core::app_types::AppData;
use crate::explorer::explorer_row::ExplorerRow;
use crate::explorer::explorer_tree::{explorer_tree_n_visible, explorer_tree_position, explorer_tree_visible_row};
use crate::explorer::nav_keys::nav_keys_search_lookup;
use crate::explorer::tree_nav::{select_row, tree_nav_selected};
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::theme::icons::icon_button_new;
use crate::theme::text_tags::text_tag_make;
use crate::widgets::panels::app_nav_style;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;

/// matches counted for the Emacs [n/total]
const SEARCH_MAX_COUNT: c_int = 1000;

/// NavStyle (nav_keys.h)
const NAV_STYLE_VIM: c_int = 1;
const NAV_STYLE_EMACS: c_int = 2;
const NAV_STYLE_NOTEPAD: c_int = 0;

/// NavSearchKey (nav_keys.h)
const NAV_SEARCH_KEY_NEXT: c_int = 1;
const NAV_SEARCH_KEY_PREV: c_int = 2;
const NAV_SEARCH_KEY_ACCEPT: c_int = 3;
const NAV_SEARCH_KEY_CANCEL: c_int = 4;

/// Search bar of the explorer or the preview, drawn like the search of an
/// editor tab in the global mode: Notepad find bar, Emacs I-search
/// minibuffer, Vim "/" command line
#[derive(Clone, Copy)]
struct AppSearchBar {
    bar: *mut Widget,
    prompt: *mut Widget,  // "Find:", "I-search:", "/"
    entry: *mut Widget,
    echo: *mut Widget,    // match count, wrap or failure message
    buttons: *mut Widget, // Notepad: Find Next, Find Prev, close
}

const NO_BAR: AppSearchBar =
    AppSearchBar { bar: null_mut(), prompt: null_mut(), entry: null_mut(), echo: null_mut(), buttons: null_mut() };

/// Both search bars and the open or last search, private to this file
struct Search {
    explorer_bar: AppSearchBar, // at the bottom of the explorer
    viewer_bar: AppSearchBar,   // at the bottom of the preview
    term: *mut c_char,          // text of the open or last search, NULL if none
    in_viewer: bool,            // '/' opened from the viewer, not the list
    backward: bool,             // bar opened backward (Emacs C-r)
    origin_row: c_int,          // explorer row position when the bar opened (C-g goes back)
    origin_scroll: f64,         // viewer scroll when the bar opened
    viewer_match: c_int,        // last viewer match (char offset), -1 = none
    viewer_match_len: c_int,    // its length in characters
}

unsafe fn search<'a>(app: *mut AppData) -> &'a mut Search {
    &mut *((*app).search as *mut Search)
}

/// Search state: created before the bars, freed at exit
///
/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn search_init(app: *mut AppData) {
    let s = Box::new(Search {
        explorer_bar: NO_BAR,
        viewer_bar: NO_BAR,
        term: null_mut(),
        in_viewer: false,
        backward: false,
        origin_row: 0,
        origin_scroll: 0.0,
        viewer_match: -1,
        viewer_match_len: 0,
    });
    (*app).search = Box::into_raw(s).cast();
}

/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn search_free(app: *mut AppData) {
    if (*app).search.is_null() {
        return;
    }
    let s = Box::from_raw((*app).search as *mut Search);
    gffi::g_free(s.term.cast());
    (*app).search = null_mut();
}

/// The preview shows something else: the next search starts from the top
///
/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn search_forget_viewer_match(app: *mut AppData) {
    if !(*app).search.is_null() {
        search(app).viewer_match = -1;
    }
}

#[derive(Clone, Copy, PartialEq)]
enum SearchResult {
    Found,
    Wrapped, // found after going around the end
    Failed,
}

unsafe fn active_bar<'a>(app: *mut AppData) -> &'a mut AppSearchBar {
    let s = search(app);
    if s.in_viewer {
        &mut s.viewer_bar
    } else {
        &mut s.explorer_bar
    }
}

/// Vertical scroll of the preview
unsafe fn viewer_vadj(app: *mut AppData) -> *mut gtk::GtkAdjustment {
    if (*app).text_view.is_null() {
        null_mut()
    } else {
        gtk::gtk_scrollable_get_vadjustment((*app).text_view.cast())
    }
}

unsafe fn bar_open(app: *mut AppData) -> bool {
    let sb = active_bar(app);
    !sb.bar.is_null() && gtk::gtk_widget_get_visible(sb.bar) != FALSE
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
unsafe fn fold_chars(s: *const c_char) -> Vec<u32> {
    let bytes = CStr::from_ptr(s).to_bytes();
    // g_utf8_get_char() reads the bytes its lead byte announces: NULs after
    // the end stop it as the NUL of the C string did
    let mut padded = Vec::with_capacity(bytes.len() + 8);
    padded.extend_from_slice(bytes);
    padded.extend_from_slice(&[0; 8]);
    let mut cv = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        cv.push(gffi::g_unichar_tolower(gffi::g_utf8_get_char(padded.as_ptr().add(i).cast())));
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
#[no_mangle]
pub unsafe extern "C" fn utf8_ci_find_from(hay: *const c_char, needle: *const c_char, start: c_int) -> c_int {
    let hcv = fold_chars(hay);
    let ncv = fold_chars(needle);
    folded_find_from(&hcv, &ncv, start)
}

// ---------------------------------------------------------------------------
// Bar look: the search of an editor tab in the global mode
// ---------------------------------------------------------------------------

const BAR_CLASSES: [&CStr; 3] = [c"notepad-bar", c"emacs-minibuffer", c"vim-commandline"];
const PROMPT_CLASSES: [&CStr; 2] = [c"emacs-minibuffer-prompt", c"vim-commandline-prompt"];
const ENTRY_CLASSES: [&CStr; 2] = [c"emacs-minibuffer-entry", c"vim-commandline-entry"];
const ECHO_CLASSES: [&CStr; 3] = [c"emacs-minibuffer-echo", c"vim-message-error", c"dim-label"];

unsafe fn remove_classes(w: *mut Widget, classes: &[&CStr]) {
    for c in classes {
        gtk::gtk_widget_remove_css_class(w, c.as_ptr());
    }
}

unsafe fn set_echo(sb: &AppSearchBar, text: Option<&[u8]>, css_class: Option<&CStr>) {
    remove_classes(sb.echo, &ECHO_CLASSES);
    if let Some(c) = css_class {
        gtk::gtk_widget_add_css_class(sb.echo, c.as_ptr());
    }
    let t = crate::glib::cstring(text.unwrap_or(b""));
    gtk::gtk_label_set_text(sb.echo.cast(), t.as_ptr());
    gtk::gtk_widget_set_visible(sb.echo, (text.is_some_and(|t| !t.is_empty() && t[0] != 0)) as Gboolean);
}

/// Emacs prompt: "I-search: ", "Failing wrapped I-search backward: "...
unsafe fn set_emacs_prompt(app: *mut AppData, sb: &AppSearchBar, failing: bool, wrapped: bool) {
    let prompt = format!(
        "{}{}I-search{}: \0",
        if failing { "Failing " } else { "" },
        if wrapped {
            if failing { "wrapped " } else { "Wrapped " }
        } else {
            ""
        },
        if search(app).backward { " backward" } else { "" }
    );
    gtk::gtk_label_set_text(sb.prompt.cast(), prompt.as_ptr().cast());
}

/// The message goes after the entry (Emacs count, Vim message), or on a row
/// of its own below the Notepad buttons, which keep the width of the panel
unsafe fn place_echo(sb: &AppSearchBar, own_row: bool) {
    let row = gobject::g_object_get_data(sb.bar.cast(), c"search-row".as_ptr()) as *mut Widget;
    let parent = gtk::gtk_widget_get_parent(sb.echo);
    if parent == (if own_row { sb.bar } else { row }) {
        return;
    }
    gobject::g_object_ref(sb.echo.cast());
    gtk::gtk_box_remove(parent.cast(), sb.echo);
    if own_row {
        gtk::gtk_box_append(sb.bar.cast(), sb.echo);
    } else {
        gtk::gtk_box_insert_child_after(row.cast(), sb.echo, sb.entry);
    }
    gobject::g_object_unref(sb.echo.cast());
}

/// Give the bar the look of the global mode (it may change between searches)
unsafe fn style_bar(app: *mut AppData, sb: &AppSearchBar) {
    let style = app_nav_style(app);
    let notepad = style == NAV_STYLE_NOTEPAD;
    place_echo(sb, notepad);
    remove_classes(sb.bar, &BAR_CLASSES);
    remove_classes(sb.prompt, &PROMPT_CLASSES);
    remove_classes(sb.entry, &ENTRY_CLASSES);
    gtk::gtk_widget_set_visible(sb.buttons, notepad as Gboolean);
    // Emacs and Vim: the typed text follows the prompt, with no field frame
    gtk::gtk_widget_set_margin_end(sb.prompt, if notepad { 6 } else { 0 });
    if notepad {
        gtk::gtk_widget_remove_css_class(sb.entry, c"flat".as_ptr());
    } else {
        gtk::gtk_widget_add_css_class(sb.entry, c"flat".as_ptr());
    }
    set_echo(sb, None, None);
    match style {
        NAV_STYLE_EMACS => {
            gtk::gtk_widget_add_css_class(sb.bar, c"emacs-minibuffer".as_ptr());
            gtk::gtk_widget_add_css_class(sb.prompt, c"emacs-minibuffer-prompt".as_ptr());
            gtk::gtk_widget_add_css_class(sb.entry, c"emacs-minibuffer-entry".as_ptr());
            set_emacs_prompt(app, sb, false, false);
        }
        NAV_STYLE_VIM => {
            gtk::gtk_widget_add_css_class(sb.bar, c"vim-commandline".as_ptr());
            gtk::gtk_widget_add_css_class(sb.prompt, c"vim-commandline-prompt".as_ptr());
            gtk::gtk_widget_add_css_class(sb.entry, c"vim-commandline-entry".as_ptr());
            let p = if search(app).backward { c"?" } else { c"/" };
            gtk::gtk_label_set_text(sb.prompt.cast(), p.as_ptr());
        }
        _ => {
            gtk::gtk_widget_add_css_class(sb.bar, c"notepad-bar".as_ptr());
            gtk::gtk_label_set_text(sb.prompt.cast(), tr("Find:").as_ptr());
        }
    }
}

/// Show the outcome of a search the way the mode's editor does
unsafe fn report(app: *mut AppData, result: SearchResult, index: c_int, total: c_int) {
    if !bar_open(app) {
        return;
    }
    let sb = *active_bar(app);
    let term: &[u8] = crate::glib::cstr(search(app).term).unwrap_or(b"");
    let empty = term.is_empty();
    match app_nav_style(app) {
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
            set_echo(&sb, msg.as_ref().map(|m| m.as_bytes()), Some(c"emacs-minibuffer-echo"));
        }
        NAV_STYLE_VIM => {
            if !empty && result == SearchResult::Failed {
                let mut msg = b"E486: Pattern not found: ".to_vec();
                msg.extend_from_slice(term);
                set_echo(&sb, Some(&msg), Some(c"vim-message-error"));
            } else if !empty && result == SearchResult::Wrapped {
                let msg: &[u8] = if search(app).backward {
                    b"search hit TOP, continuing at BOTTOM"
                } else {
                    b"search hit BOTTOM, continuing at TOP"
                };
                set_echo(&sb, Some(msg), Some(c"vim-message-error"));
            } else {
                set_echo(&sb, None, None);
            }
        }
        _ => {
            let msg = (!empty && result == SearchResult::Failed)
                .then(|| crate::glib::printf_s(&tr("Cannot find \"%s\""), term));
            set_echo(&sb, msg.as_deref(), Some(c"dim-label"));
        }
    }
}

// ---------------------------------------------------------------------------
// Explorer search: row names
// ---------------------------------------------------------------------------

unsafe fn row_matches(app: *mut AppData, row: *mut ExplorerRow) -> bool {
    let term = search(app).term;
    if row.is_null() || term.is_null() || *term == 0 {
        return false;
    }
    let hay = gffi::g_utf8_casefold((*row).name, -1);
    let needle = gffi::g_utf8_casefold(term, -1);
    let res = !libc::strstr(hay, needle).is_null();
    gffi::g_free(hay.cast());
    gffi::g_free(needle.cast());
    res
}

/// Matching visible rows, and the 1-based index of the selected one
unsafe fn report_rows(app: *mut AppData, result: SearchResult) {
    if search(app).in_viewer || !bar_open(app) {
        return;
    }
    let (mut total, mut index) = (0, 0);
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
    report(app, result, index, total);
}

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

unsafe fn term_empty(app: *mut AppData) -> bool {
    let term = search(app).term;
    term.is_null() || *term == 0
}

/// Select the next (direction > 0) or previous visible row whose name matches
///
/// # Safety
/// `app` the application, search_init() done.
#[no_mangle]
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

unsafe fn viewer_tag(buf: *mut gtk::GtkTextBuffer, name: &CStr, bg: &'static CStr) -> *mut gtk::GtkTextTag {
    let table = gtk::gtk_text_buffer_get_tag_table(buf);
    // text_tag_ensure(buf, name, "background", bg, NULL)
    let mut v: gobject::GValue = std::mem::zeroed();
    gobject::g_value_init(&mut v, gobject::G_TYPE_STRING);
    gobject::g_value_set_static_string(&mut v, bg.as_ptr());
    let names = [c"background".as_ptr()];
    let tag = text_tag_make(buf, name.as_ptr(), TRUE, 1, names.as_ptr(), &v, null(), null());
    gobject::g_value_unset(&mut v);
    // Above the syntax highlighting
    gtk::gtk_text_tag_set_priority(tag, gtk::gtk_text_tag_table_get_size(table) - 1);
    tag
}

unsafe fn viewer_clear_tags(app: *mut AppData) {
    let buf = (*app).buffer;
    let table = gtk::gtk_text_buffer_get_tag_table(buf);
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    let mut e: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds(buf, &mut s, &mut e);
    for name in [VIEWER_MATCH_TAG, VIEWER_CURRENT_TAG] {
        let tag = gtk::gtk_text_tag_table_lookup(table, name.as_ptr());
        if !tag.is_null() {
            gtk::gtk_text_buffer_remove_tag(buf, tag, &s, &e);
        }
    }
}

unsafe fn viewer_tag_range(app: *mut AppData, tag: *mut gtk::GtkTextTag, offset: c_int, len: c_int) {
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    let mut e: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_offset((*app).buffer, &mut s, offset);
    gtk::gtk_text_buffer_get_iter_at_offset((*app).buffer, &mut e, offset + len);
    gtk::gtk_text_buffer_apply_tag((*app).buffer, tag, &s, &e);
}

unsafe fn viewer_tag_matches(app: *mut AppData, hcv: &[u32], ncv: &[u32], match_: c_int) {
    let all = viewer_tag((*app).buffer, VIEWER_MATCH_TAG, c"@editor_match");
    let current = viewer_tag((*app).buffer, VIEWER_CURRENT_TAG, c"@editor_match_current");
    let nlen = ncv.len() as c_int;
    let mut count = 0;
    let mut m = folded_find_from(hcv, ncv, 0);
    while m >= 0 && count < VIEWER_MAX_TAGGED {
        viewer_tag_range(app, all, m, nlen);
        count += 1;
        m = folded_find_from(hcv, ncv, m + nlen);
    }
    if match_ >= 0 {
        viewer_tag_range(app, current, match_, nlen);
    }
}

/// # Safety
/// `app` the application, search_init() done.
#[no_mangle]
pub unsafe extern "C" fn do_viewer_search(app: *mut AppData, direction: c_int) {
    if term_empty(app) {
        return;
    }
    let buf = (*app).buffer;
    let mut start: gtk::GtkTextIter = std::mem::zeroed();
    let mut end: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds(buf, &mut start, &mut end);
    let text = gtk::gtk_text_buffer_get_text(buf, &start, &end, FALSE);
    if text.is_null() || *text == 0 {
        gffi::g_free(text.cast());
        if search(app).in_viewer {
            report(app, SearchResult::Failed, 0, 0);
        }
        return;
    }

    let hcv = fold_chars(text);
    gffi::g_free(text.cast());
    let ncv = fold_chars(search(app).term);
    let (hlen, nlen) = (hcv.len() as c_int, ncv.len() as c_int);
    let vm = search(app).viewer_match;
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
    let tagged = search(app).in_viewer && bar_open(app);
    viewer_clear_tags(app);
    if tagged {
        viewer_tag_matches(app, &hcv, &ncv, match_);
    }
    if match_ >= 0 {
        let mut ms: gtk::GtkTextIter = std::mem::zeroed();
        let mut me: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_offset(buf, &mut ms, match_);
        gtk::gtk_text_buffer_get_iter_at_offset(buf, &mut me, match_ + nlen);
        gtk::gtk_text_buffer_select_range(buf, &ms, if tagged { &ms } else { &me });
        search(app).viewer_match_len = nlen;
        gtk::gtk_text_view_scroll_to_iter((*app).text_view.cast(), &mut ms, 0.0, TRUE, 0.0, 0.5);
        search(app).viewer_match = match_;
    }
    if search(app).in_viewer && bar_open(app) {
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
#[no_mangle]
pub unsafe extern "C" fn show_search(app: *mut AppData, from_viewer: Gboolean, backward: Gboolean) {
    // One bar at a time: the other panel's one closes
    let s = search(app);
    let other = if from_viewer != FALSE { s.explorer_bar } else { s.viewer_bar };
    if !other.bar.is_null() {
        gtk::gtk_widget_set_visible(other.bar, FALSE);
    }
    s.in_viewer = from_viewer != FALSE;
    s.backward = backward != FALSE;
    // Where C-g (Emacs) goes back to
    let selected = tree_nav_selected(app);
    search(app).origin_row = if selected.is_null() { -1 } else { explorer_tree_position((*app).tree, selected) };
    let vadj = viewer_vadj(app);
    search(app).origin_scroll = if vadj.is_null() { 0.0 } else { gtk::gtk_adjustment_get_value(vadj) };
    let sb = *active_bar(app);
    style_bar(app, &sb);
    gtk::gtk_widget_set_visible(sb.bar, TRUE);
    gtk::gtk_widget_grab_focus(sb.entry);
    // The last text stays selected: typing starts a new search, Emacs C-s /
    // Notepad F3 search it again
    gtk::gtk_editable_select_region(sb.entry.cast(), 0, -1);
}

/// # Safety
/// `app` the application, search_init() done.
#[no_mangle]
pub unsafe extern "C" fn hide_search(app: *mut AppData) {
    gtk::gtk_widget_set_visible(active_bar(app).bar, FALSE);
    let buf = (*app).buffer;
    if search(app).in_viewer && !buf.is_null() {
        viewer_clear_tags(app);
        // Select the match the bar left (cancel_search resets it)
        let mut s: gtk::GtkTextIter = std::mem::zeroed();
        let mut e: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_end_iter(buf, &mut e);
        let (m, len) = (search(app).viewer_match, search(app).viewer_match_len);
        if m >= 0 && m + len <= gtk::gtk_text_iter_get_offset(&e) {
            gtk::gtk_text_buffer_get_iter_at_offset(buf, &mut s, m);
            gtk::gtk_text_buffer_get_iter_at_offset(buf, &mut e, m + len);
            gtk::gtk_text_buffer_select_range(buf, &s, &e);
        }
    }
    // Return to the panel that opened the bar
    gtk::gtk_widget_grab_focus(if search(app).in_viewer { (*app).text_view } else { (*app).tree_view });
}

/// Next (+1) / previous (-1) match of the open or last search
///
/// # Safety
/// `app` the application, search_init() done.
#[no_mangle]
pub unsafe extern "C" fn search_again(app: *mut AppData, direction: c_int) {
    if search(app).in_viewer {
        do_viewer_search(app, direction);
    } else {
        do_search(app, direction);
    }
}

/// The global mode changed: close an open bar
///
/// # Safety
/// `app` the application, search_init() done.
#[no_mangle]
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
#[no_mangle]
pub unsafe extern "C" fn search_clear_explorer(app: *mut AppData) {
    if (*app).search.is_null() {
        return;
    }
    let s = search(app);
    gffi::g_free(s.term.cast());
    s.term = null_mut();
    if !s.explorer_bar.entry.is_null() {
        gtk::gtk_editable_set_text(s.explorer_bar.entry.cast(), c"".as_ptr());
    }
}

/// Close the bar and go back where the search started
unsafe fn cancel_search(app: *mut AppData) {
    if search(app).in_viewer {
        let buf = (*app).buffer;
        let mut it: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut it, gtk::gtk_text_buffer_get_insert(buf));
        gtk::gtk_text_buffer_select_range(buf, &it, &it);
        let vadj = viewer_vadj(app);
        if !vadj.is_null() {
            gtk::gtk_adjustment_set_value(vadj, search(app).origin_scroll);
        }
        search(app).viewer_match = -1;
    } else {
        let origin = search(app).origin_row;
        if origin >= 0 && (origin as c_uint) < explorer_tree_n_visible((*app).tree) {
            select_row(app, explorer_tree_visible_row((*app).tree, origin as c_uint));
        }
    }
    hide_search(app);
}

unsafe extern "C" fn on_search_changed(entry: *mut gtk::GtkEditable, data: *mut c_void) {
    let app = data as *mut AppData;
    if !bar_open(app) || active_bar(app).entry != entry.cast() {
        return; // text set by the program (cleared on directory change)
    }
    let s = search(app);
    gffi::g_free(s.term.cast());
    s.term = gffi::g_strdup(gtk::gtk_editable_get_text(entry));
    let direction = if s.backward { -1 } else { 1 };
    if *s.term == 0 {
        report(app, SearchResult::Found, 0, 0);
    } else if s.in_viewer {
        do_viewer_search(app, direction);
    } else if row_matches(app, tree_nav_selected(app)) {
        // The selected row stays while it still matches the longer text
        report_rows(app, SearchResult::Found);
    } else {
        do_search(app, direction);
    }
}

/// Keys of the global mode (nav_keys.h): Emacs C-s / C-r / C-g, Notepad
/// Enter / F3 / Shift+F3; Escape closes the bar in every mode
unsafe extern "C" fn on_search_key_press(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint,
                                         _keycode: c_uint, state: gtk4::gdk::ffi::GdkModifierType,
                                         data: *mut c_void) -> Gboolean {
    let app = data as *mut AppData;
    match nav_keys_search_lookup(app_nav_style(app), keyval, state) {
        NAV_SEARCH_KEY_NEXT => {
            search_again(app, 1);
            TRUE
        }
        NAV_SEARCH_KEY_PREV => {
            search_again(app, -1);
            TRUE
        }
        NAV_SEARCH_KEY_ACCEPT => {
            hide_search(app);
            TRUE
        }
        NAV_SEARCH_KEY_CANCEL => {
            cancel_search(app);
            TRUE
        }
        _ => FALSE,
    }
}

unsafe extern "C" fn on_search_activate(_entry: *mut gtk::GtkEntry, data: *mut c_void) {
    hide_search(data as *mut AppData);
}

unsafe extern "C" fn on_find_next_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    let app = data as *mut AppData;
    search_again(app, 1);
    gtk::gtk_widget_grab_focus(active_bar(app).entry);
}

unsafe extern "C" fn on_find_prev_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    let app = data as *mut AppData;
    search_again(app, -1);
    gtk::gtk_widget_grab_focus(active_bar(app).entry);
}

unsafe extern "C" fn on_close_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    hide_search(data as *mut AppData);
}

/// A Notepad bar button whose label shrinks with the panel
unsafe fn bar_button_new(text: &CStr, tooltip: &CStr) -> *mut Widget {
    let label = gtk::gtk_label_new(text.as_ptr());
    gtk::gtk_label_set_ellipsize(label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    let btn = gtk::gtk_button_new();
    gtk::gtk_button_set_child(btn.cast(), label);
    gtk::gtk_widget_set_tooltip_text(btn, tooltip.as_ptr());
    btn
}

unsafe fn connect(object: *mut Widget, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type ChangedHandler = unsafe extern "C" fn(*mut gtk::GtkEditable, *mut c_void);
type ActivateHandler = unsafe extern "C" fn(*mut gtk::GtkEntry, *mut c_void);
type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint,
                                       gtk4::gdk::ffi::GdkModifierType, *mut c_void) -> Gboolean;

/// Build the search bar of the explorer or of the preview; returns its
/// widget, to put at the bottom of the panel
///
/// # Safety
/// `app` the application, search_init() done.
#[no_mangle]
pub unsafe extern "C" fn search_bar_new(app: *mut AppData, in_viewer: Gboolean) -> *mut Widget {
    editor_modes_load_css();
    let data = app.cast::<c_void>();

    let mut sb = NO_BAR;
    sb.bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 4);
    gtk::gtk_widget_set_visible(sb.bar, FALSE);
    // The prompt's margin (style_bar()) sets the gap before the entry
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gobject::g_object_set_data(sb.bar.cast(), c"search-row".as_ptr(), row.cast());
    gtk::gtk_box_append(sb.bar.cast(), row);

    sb.prompt = gtk::gtk_label_new(tr("Find:").as_ptr());
    sb.entry = gtk::gtk_entry_new();
    gtk::gtk_editable_set_width_chars(sb.entry.cast(), 5);
    gtk::gtk_widget_set_hexpand(sb.entry, TRUE);
    gtk::gtk_widget_set_margin_end(sb.entry, 6);

    sb.echo = gtk::gtk_label_new(c"".as_ptr());
    gtk::gtk_label_set_ellipsize(sb.echo.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_xalign(sb.echo.cast(), 0.0);
    gtk::gtk_widget_set_visible(sb.echo, FALSE);

    sb.buttons = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    let next = bar_button_new(&tr("Find Next"), &tr("Find Next (Enter / F3)"));
    let prev = bar_button_new(&tr("Find Prev"), &tr("Find Previous (Shift+Enter / Shift+F3)"));
    let close = icon_button_new(c"window-close".as_ptr(), tr("Close Find Bar (Esc)").as_ptr());
    connect(next, c"clicked", on_find_next_clicked as ClickedHandler as *const (), data);
    connect(prev, c"clicked", on_find_prev_clicked as ClickedHandler as *const (), data);
    connect(close, c"clicked", on_close_clicked as ClickedHandler as *const (), data);
    gtk::gtk_box_append(sb.buttons.cast(), next);
    gtk::gtk_box_append(sb.buttons.cast(), prev);
    gtk::gtk_box_append(sb.buttons.cast(), close);

    gtk::gtk_box_append(row.cast(), sb.prompt);
    gtk::gtk_box_append(row.cast(), sb.entry);
    gtk::gtk_box_append(row.cast(), sb.echo);
    gtk::gtk_box_append(row.cast(), sb.buttons);

    // The bar is in place before its signals (the C wrote to it as it went)
    let s = search(app);
    if in_viewer != FALSE {
        s.viewer_bar = sb;
    } else {
        s.explorer_bar = sb;
    }
    connect(sb.entry, c"changed", on_search_changed as ChangedHandler as *const (), data);
    connect(sb.entry, c"activate", on_search_activate as ActivateHandler as *const (), data);
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", on_search_key_press as KeyHandler as *const (), data);
    gtk::gtk_widget_add_controller(sb.entry, keys);
    sb.bar
}
