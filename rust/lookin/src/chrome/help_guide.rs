//! The Help tab: the user guide in a page of the preview notebook
//! (chrome/help_guide.rs).
//!
//! Written on the C API of GTK, as the C was.

use crate::markup::markdown::{ensure_markdown_tags, render_markdown_to_buffer};
use crate::chrome::diagnostics_tab::diagnostics_tab_show;
use crate::chrome::help::toggle_help_panel;
use crate::chrome::user_guide::{self, USER_GUIDE_LINK_APP, USER_GUIDE_LINK_PAGE, USER_GUIDE_LINK_WEB};
use crate::chrome::user_guide_search::{user_guide_match_ranges, user_guide_search_page};
use crate::core::app_events::{app_emit, app_layout_begin, app_notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_CLOSE_TAB,
                              APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_FOCUS_PREV_PANEL, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::explorer::nav_keys as nav;
use crate::games::games::games_check_help_key;
use crate::git::git_tab::git_tab_page;
use crate::gettext::tr_static;
use crate::markup::markdown_link::{markdown_link_activate, markdown_link_attach, markdown_link_count, markdown_link_get};
use crate::preview::browser::browser_open;
use crate::theme::icons::{icon_button_new, icon_label_new};
use crate::theme::text_style::{apply_viewer_background, set_view_monospace, set_view_text_padding};
use crate::theme::text_tags::{text_tag_create, TagVal};
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::{focus_route_mark_nav, focus_route_return, focus_route_return_target,
                                  focus_route_step_tab};
use crate::widgets::minimap::minimap_new_for_view;
use crate::widgets::panels::app_nav_style;
use gtk4::ffi as gtk;
use gtk4::glib::translate::{from_glib_borrow, from_glib_none, ToGlibPtr};
use gtk4::prelude::ObjectType;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};
use crate::core::app_events::APP_EVENT_SHOW_WELCOME;

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const PAGE_KEY: &CStr = c"lookin-help-guide";
const MATCH_TAG: &CStr = c"help-search-match";
const CURRENT_TAG: &CStr = c"help-search-current";
/// USER_GUIDE_SEARCH_PREFIX (user_guide_search.rs)
const SEARCH_PREFIX: &[u8] = b"search:";
use crate::chrome::user_guide::USER_GUIDE_HOME;
/// USER_GUIDE_ACTION_WELCOME (user_guide.rs)
const ACTION_WELCOME: &CStr = c"welcome";
const LINK_PAGE: c_int = USER_GUIDE_LINK_PAGE;
const LINK_WEB: c_int = USER_GUIDE_LINK_WEB;
const LINK_APP: c_int = USER_GUIDE_LINK_APP;

/// A place in the history: a page, the first character shown and the words
/// highlighted
struct HelpPlace {
    page: *mut c_char,
    offset: c_int,
    highlight: *mut c_char,
}

struct HelpGuide {
    app: *mut AppData,
    page: *mut Widget,  // the notebook page (app->help_page)
    title: *mut Widget, // header label: the title of the page shown
    back_btn: *mut Widget,
    forward_btn: *mut Widget,
    view: *mut Widget,     // the rendered page
    current: *mut c_char,  // user_guide page name shown
    back: Vec<HelpPlace>,  // most recent last
    forward: Vec<HelpPlace>,
    link: c_int,           // link selected with Tab (markdown_link index), -1: none
    label: *mut Widget,    // tab label (owned ref: kept while the page is detached)
    entry: *mut Widget,    // the search field of the header
    highlight: *mut c_char, // words of the search highlighted in the page, or NULL
    matches: *mut gffi::GArray, // their ranges (pairs of character offsets)
    match_: c_int,         // current match (n / N), -1: none
}

unsafe fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    theme_add_css(
        c".help-guide { background-color: @bg_view; }.help-guide .help-guide-header { padding: 4px 10px; color: @fg; }"
            .as_ptr(),
    );
}

unsafe fn guide_state(app: *mut AppData) -> *mut HelpGuide {
    if !app.is_null() && !(*app).help_page.is_null() {
        gobject::g_object_get_data((*app).help_page.cast(), PAGE_KEY.as_ptr()).cast()
    } else {
        null_mut()
    }
}

impl Drop for HelpPlace {
    fn drop(&mut self) {
        unsafe {
            gffi::g_free(self.page.cast());
            gffi::g_free(self.highlight.cast());
        }
    }
}

/// g_strstrip() (a macro in C)
unsafe fn g_strstrip(s: *mut c_char) -> *mut c_char {
    gffi::g_strchomp(gffi::g_strchug(s))
}

unsafe fn guide_buffer(hg: *mut HelpGuide) -> *mut gtk::GtkTextBuffer {
    gtk::gtk_text_view_get_buffer((*hg).view.cast())
}

unsafe fn is_results(page: *const c_char) -> bool {
    !page.is_null() && CStr::from_ptr(page).to_bytes().starts_with(SEARCH_PREFIX)
}

unsafe fn str_eq(a: *const c_char, b: *const c_char) -> bool {
    gffi::g_strcmp0(a, b) == 0
}

/// Scroll so that iter is the first line shown (once the text is laid out)
unsafe fn scroll_to_iter_top(hg: *mut HelpGuide, iter: *mut gtk::GtkTextIter) {
    let buffer = guide_buffer(hg);
    let mut mark = gtk::gtk_text_buffer_get_mark(buffer, c"help-target".as_ptr());
    if mark.is_null() {
        mark = gtk::gtk_text_buffer_create_mark(buffer, c"help-target".as_ptr(), iter, TRUE);
    } else {
        gtk::gtk_text_buffer_move_mark(buffer, mark, iter);
    }
    gtk::gtk_text_view_scroll_to_mark((*hg).view.cast(), mark, 0.0, TRUE, 0.0, 0.0);
}

/// First character shown at the top of the view
unsafe fn top_offset(hg: *mut HelpGuide) -> c_int {
    let mut rect: gdk::GdkRectangle = std::mem::zeroed();
    gtk::gtk_text_view_get_visible_rect((*hg).view.cast(), &mut rect);
    let mut iter: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_view_get_iter_at_location((*hg).view.cast(), &mut iter, 0, rect.y);
    gtk::gtk_text_iter_get_offset(&iter)
}

/// The rendered heading whose anchor is anchor: true and its start in *iter
unsafe fn find_anchor(hg: *mut HelpGuide, anchor: *const c_char, iter: *mut gtk::GtkTextIter) -> bool {
    let buffer = guide_buffer(hg);
    let table = gtk::gtk_text_buffer_get_tag_table(buffer);
    let mut levels = [null_mut::<gtk::GtkTextTag>(); 6];
    for (i, level) in levels.iter_mut().enumerate() {
        let name = std::ffi::CString::new(format!("md_h{}", i + 1)).unwrap();
        *level = gtk::gtk_text_tag_table_lookup(table, name.as_ptr());
    }
    let mut line: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_start_iter(buffer, &mut line);
    loop {
        let heading = levels.iter().any(|l| !l.is_null() && gtk::gtk_text_iter_has_tag(&line, *l) != 0);
        if heading {
            let mut end = line;
            if gtk::gtk_text_iter_ends_line(&end) == 0 {
                gtk::gtk_text_iter_forward_to_line_end(&mut end);
            }
            let text = gtk::gtk_text_iter_get_text(&line, &end);
            let id = crate::glib::cstring(&user_guide::anchor(crate::glib::cstr(g_strstrip(text)).unwrap_or_default()));
            let found = str_eq(id.as_ptr(), anchor);
            gffi::g_free(text.cast());
            if found {
                *iter = line;
                return true;
            }
        }
        if gtk::gtk_text_iter_forward_line(&mut line) == 0 {
            break;
        }
    }
    false
}

unsafe fn update_buttons(hg: *mut HelpGuide) {
    gtk::gtk_widget_set_sensitive((*hg).back_btn, (!(*hg).back.is_empty()) as Gboolean);
    gtk::gtk_widget_set_sensitive((*hg).forward_btn, (!(*hg).forward.is_empty()) as Gboolean);
}

/// Render page in the view and show its title
unsafe fn load_page(hg: *mut HelpGuide, page: *const c_char) {
    let results = is_results(page);
    let query = page.add(SEARCH_PREFIX.len().min(CStr::from_ptr(page).to_bytes().len()));
    let mut text = if results {
        crate::glib::strdup(&user_guide_search_page(crate::glib::cstr(query).unwrap_or_default()))
    } else {
        user_guide::read_localized(crate::glib::cstr(page)).map_or(null_mut(), |t| crate::glib::strdup(&t))
    };
    if text.is_null() {
        text = crate::glib::g_strdup_printf(tr_static("# Page Not Found\n\nThe user guide has no page `%s`.\n"), page);
    }
    let buffer = guide_buffer(hg);
    ensure_markdown_tags(&gtk4::glib::translate::from_glib_none(buffer));
    render_markdown_to_buffer(&gtk4::glib::translate::from_glib_none(buffer), Option::as_ref(&*gtk4::glib::translate::from_glib_borrow::<_, Option<gtk4::TextView>>((*hg).view.cast::<gtk::GtkTextView>())),
                              crate::glib::cstr(text).unwrap_or_default(), None, false, None, 0);
    let mut start: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_start_iter(buffer, &mut start);
    gtk::gtk_text_buffer_place_cursor(buffer, &start);
    (*hg).link = -1;

    // TRANSLATORS: title of the Help tab's search results; %s is what was searched
    let title = if results {
        crate::glib::g_strdup_printf(tr_static("Search: %s"), query)
    } else {
        crate::glib::cstr(text).and_then(user_guide::title).map_or(null_mut(), |t| crate::glib::strdup(&t))
    };
    gtk::gtk_label_set_text((*hg).title.cast(), if !title.is_null() { title } else { tr_static("User Guide") });
    gffi::g_free(title.cast());
    gffi::g_free(text.cast());
    if page != (*hg).current as *const c_char {
        gffi::g_free((*hg).current.cast());
        (*hg).current = gffi::g_strdup(page);
    }
}

unsafe fn match_tag(buffer: *mut gtk::GtkTextBuffer, name: &CStr, bg: &'static CStr) -> *mut gtk::GtkTextTag {
    let tag = gtk4::glib::object::ObjectType::as_ptr(&text_tag_create(&gtk4::glib::translate::from_glib_none(buffer), Some(name), true, &[(c"background", TagVal::S(bg))]));
    // Above the Markdown tags
    gtk::gtk_text_tag_set_priority(tag, gtk::gtk_text_tag_table_get_size(gtk::gtk_text_buffer_get_tag_table(buffer)) - 1);
    tag
}

unsafe fn range_at(hg: *mut HelpGuide, i: c_int) -> (c_int, c_int) {
    let data = (*(*hg).matches).data as *const c_int;
    (*data.add(2 * i as usize), *data.add(2 * i as usize + 1))
}

/// Highlight the words of query in the page (NULL: none)
unsafe fn set_highlight(hg: *mut HelpGuide, query: *const c_char) {
    let buffer = guide_buffer(hg);
    let mut start: gtk::GtkTextIter = std::mem::zeroed();
    let mut end: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds(buffer, &mut start, &mut end);
    let all = match_tag(buffer, MATCH_TAG, c"@editor_match");
    let current = match_tag(buffer, CURRENT_TAG, c"@editor_match_current");
    gtk::gtk_text_buffer_remove_tag(buffer, all, &start, &end);
    gtk::gtk_text_buffer_remove_tag(buffer, current, &start, &end);
    if query != (*hg).highlight as *const c_char {
        gffi::g_free((*hg).highlight.cast());
        (*hg).highlight = if !query.is_null() && *query != 0 { gffi::g_strdup(query) } else { null_mut() };
    }
    if !(*hg).matches.is_null() {
        gffi::g_array_unref((*hg).matches);
        (*hg).matches = null_mut();
    }
    (*hg).match_ = -1;
    if (*hg).highlight.is_null() {
        return;
    }
    // The slice counts pictures and widgets: its offsets are the buffer's
    let text = gtk::gtk_text_buffer_get_slice(buffer, &start, &end, TRUE);
    let ranges = user_guide_match_ranges(crate::glib::cstr(text).unwrap_or_default(),
                                         crate::glib::cstr((*hg).highlight).unwrap_or_default());
    let flat: Vec<[c_int; 2]> = ranges.iter().map(|&(s, e)| [s, e]).collect();
    (*hg).matches = crate::glib::array_from(&flat).cast();
    gffi::g_free(text.cast());
    for i in 0..(*(*hg).matches).len as c_int {
        let (a, b) = range_at(hg, i);
        let mut s: gtk::GtkTextIter = std::mem::zeroed();
        let mut e: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_offset(buffer, &mut s, a);
        gtk::gtk_text_buffer_get_iter_at_offset(buffer, &mut e, b);
        gtk::gtk_text_buffer_apply_tag(buffer, all, &s, &e);
    }
}

/// n / N: the next (step 1) or previous (-1) highlighted word, from the
/// current one or the top of the view
unsafe fn step_match(hg: *mut HelpGuide, step: c_int) {
    if (*hg).matches.is_null() || (*(*hg).matches).len == 0 {
        app_notice(
            (*hg).app,
            if !(*hg).highlight.is_null() {
                tr_static("The searched words are not in this page")
            } else {
                tr_static("Search the guide first (the search key of your mode)")
            },
            FALSE,
        );
        return;
    }
    let n = (*(*hg).matches).len as c_int;
    let i = if (*hg).match_ >= 0 {
        (((*hg).match_ + step) % n + n) % n
    } else {
        let top = top_offset(hg);
        let mut i = if step > 0 { 0 } else { n - 1 };
        for k in 0..n {
            if range_at(hg, k).0 >= top {
                i = if step > 0 { k } else if k > 0 { k - 1 } else { n - 1 };
                break;
            }
        }
        i
    };
    let buffer = guide_buffer(hg);
    let current = match_tag(buffer, CURRENT_TAG, c"@editor_match_current");
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    let mut e: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds(buffer, &mut s, &mut e);
    gtk::gtk_text_buffer_remove_tag(buffer, current, &s, &e);
    let (a, b) = range_at(hg, i);
    gtk::gtk_text_buffer_get_iter_at_offset(buffer, &mut s, a);
    gtk::gtk_text_buffer_get_iter_at_offset(buffer, &mut e, b);
    gtk::gtk_text_buffer_apply_tag(buffer, current, &s, &e);
    gtk::gtk_text_view_scroll_to_iter((*hg).view.cast(), &mut s, 0.2, FALSE, 0.0, 0.0);
    (*hg).match_ = i;
}

unsafe fn place_here(hg: *mut HelpGuide) -> HelpPlace {
    HelpPlace { page: gffi::g_strdup((*hg).current), offset: top_offset(hg), highlight: gffi::g_strdup((*hg).highlight) }
}

/// Show page at anchor (NULL: its top, or offset when >= 0), the words of
/// highlight highlighted; record the place left in the back history when push
/// is true
unsafe fn go_to(hg: *mut HelpGuide, page: *const c_char, anchor: *const c_char, offset: c_int, push: bool,
                highlight: *const c_char) {
    if push && !(*hg).current.is_null() {
        let place = place_here(hg);
        (*hg).back.push(place);
        (*hg).forward.clear();
    }
    if !str_eq(page, (*hg).current) {
        load_page(hg, page);
    }
    let words = gffi::g_strdup(highlight);
    set_highlight(hg, words);
    gffi::g_free(words.cast());
    let mut iter: gtk::GtkTextIter = std::mem::zeroed();
    if anchor.is_null() || !find_anchor(hg, anchor, &mut iter) {
        gtk::gtk_text_buffer_get_iter_at_offset(guide_buffer(hg), &mut iter, if offset > 0 { offset } else { 0 });
    }
    scroll_to_iter_top(hg, &mut iter);
    update_buttons(hg);
}

/// Search the guide for query: its results page
unsafe fn search_guide(hg: *mut HelpGuide, query: *const c_char) {
    let words = g_strstrip(gffi::g_strdup(if !query.is_null() { query } else { c"".as_ptr() }));
    let page = gffi::g_strconcat(c"search:".as_ptr(), words, null::<c_char>());
    go_to(hg, page, null(), 0, true, words);
    gffi::g_free(page.cast());
    gffi::g_free(words.cast());
}

/// Back (step -1) or forward (1) in the history
unsafe fn step_history(hg: *mut HelpGuide, step: c_int) {
    let from_len = if step < 0 { (*hg).back.len() } else { (*hg).forward.len() };
    if from_len == 0 {
        return;
    }
    let here = place_here(hg);
    let place = if step < 0 {
        (*hg).forward.push(here);
        (*hg).back.pop().unwrap()
    } else {
        (*hg).back.push(here);
        (*hg).forward.pop().unwrap()
    };
    go_to(hg, place.page, null(), place.offset, false, place.highlight);
}

/// A link of the page was clicked or chosen with Enter
unsafe extern "C" fn on_link(_view: *mut gtk::GtkTextView, url: *const c_char, data: *mut c_void) {
    let hg = data as *mut HelpGuide;
    // The results page names pages from docs/; the page a result opens
    // keeps the searched words highlighted
    let results = is_results((*hg).current);
    let (kind, page, anchor) = match crate::glib::cstr(url) {
        Some(href) => user_guide::resolve_link(if results { None } else { crate::glib::cstr((*hg).current) }, href),
        None => (user_guide::USER_GUIDE_LINK_NONE, None, None),
    };
    let page = page.map(|p| crate::glib::cstring(&p));
    let anchor = anchor.map(|a| crate::glib::cstring(&a));
    let page = page.as_ref().map_or(null(), |p| p.as_ptr());
    let anchor = anchor.as_ref().map_or(null(), |a| a.as_ptr());
    match kind {
        LINK_PAGE => go_to(hg, page, anchor, 0, true, if results { (*hg).highlight } else { null() }),
        LINK_WEB => browser_open((*hg).app, url), // a browser tab, or the default browser
        LINK_APP => {
            if str_eq(page, ACTION_WELCOME.as_ptr()) {
                app_emit((*hg).app, APP_EVENT_SHOW_WELCOME); // welcome_tab.rs uses help_guide.rs: the guide cannot call it back
            } else {
                diagnostics_tab_show((*hg).app, anchor);
            }
        }
        _ => {
            let msg = crate::glib::g_strdup_printf(tr_static("Not in the built-in guide: %s"),
                                                   if !page.is_null() { page as *const c_char } else { url });
            app_notice((*hg).app, msg, FALSE);
            gffi::g_free(msg.cast());
        }
    }
}

/// Tab / Shift+Tab: select the next / previous link of the page
unsafe fn select_link(hg: *mut HelpGuide, step: c_int) {
    let buffer = guide_buffer(hg);
    let n = markdown_link_count(&from_glib_none(buffer)) as c_int;
    if n == 0 {
        return;
    }
    let i = if (*hg).link < 0 {
        // From the top of the view: the first link shown (going forward)
        let mut top: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_offset(buffer, &mut top, top_offset(hg));
        let mut i = if step > 0 { 0 } else { n - 1 };
        for k in 0..n {
            let mut s: gtk::GtkTextIter = std::mem::zeroed();
            if let Some((_, start, _)) = markdown_link_get(&from_glib_none(buffer), k as c_uint) {
                s = *start.to_glib_none().0;
            }
            if gtk::gtk_text_iter_compare(&s, &top) >= 0 {
                i = if step > 0 { k } else if k > 0 { k - 1 } else { n - 1 };
                break;
            }
        }
        i
    } else {
        (((*hg).link + step) % n + n) % n
    };
    (*hg).link = i;
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    let mut e: gtk::GtkTextIter = std::mem::zeroed();
    if let Some((_, start, end)) = markdown_link_get(&from_glib_none(buffer), i as c_uint) {
        s = *start.to_glib_none().0;
        e = *end.to_glib_none().0;
    }
    gtk::gtk_text_buffer_select_range(buffer, &s, &e);
    gtk::gtk_text_view_scroll_to_iter((*hg).view.cast(), &mut s, 0.1, FALSE, 0.0, 0.0);
}

unsafe fn scroll_by(hg: *mut HelpGuide, lines: c_double, pages: c_double) {
    let adj = gtk::gtk_scrollable_get_vadjustment((*hg).view.cast());
    let mut first: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_start_iter(guide_buffer(hg), &mut first);
    let mut rect: gdk::GdkRectangle = std::mem::zeroed();
    gtk::gtk_text_view_get_iter_location((*hg).view.cast(), &first, &mut rect);
    let line_h = if rect.height > 0 { rect.height as c_double } else { 14.0 };
    gtk::gtk_adjustment_set_value(adj, gtk::gtk_adjustment_get_value(adj) + lines * line_h
                                       + pages * gtk::gtk_adjustment_get_page_size(adj));
}

unsafe fn scroll_end(hg: *mut HelpGuide, top: bool) {
    let adj = gtk::gtk_scrollable_get_vadjustment((*hg).view.cast());
    gtk::gtk_adjustment_set_value(adj, if top { gtk::gtk_adjustment_get_lower(adj) } else { gtk::gtk_adjustment_get_upper(adj) });
}

unsafe fn close_page(app: *mut AppData) {
    if (*app).help_page.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let closed = (*app).help_page;
    let focus_back = focus_route_return_target(app, closed);
    gobject::g_object_ref(closed.cast());
    let num = gtk::gtk_notebook_page_num(nb, closed);
    (*app).help_page = null_mut();
    if num >= 0 {
        gtk::gtk_notebook_remove_page(nb, num); // frees the state
    }
    focus_route_return(app, focus_back, closed);
    gobject::g_object_unref(closed.cast());
    app_emit(app, APP_EVENT_CHROME_CHANGED); // the Help button
}

/// Navigation keys of the global mode scroll the page; their search key
/// goes to the search field, next / previous match to the highlighted words;
/// Tab / Enter choose and follow links; Shift+H / Shift+L go back / forward;
/// ? shows the cheat sheet
unsafe extern "C" fn on_key(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                            state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let hg = data as *mut HelpGuide;
    let app = (*hg).app;
    if games_check_help_key(app, keyval, state) != 0 {
        return TRUE;
    }
    let mut next = nav::PREFIX_NONE;
    let action = nav_keys_lookup_of(app, keyval, state, &mut next);
    (*app).nav_prefix = next;
    match action {
        nav::NONE => {}
        nav::FORWARD | nav::BACKWARD => return FALSE,
        nav::DOWN => {
            scroll_by(hg, 1.0, 0.0);
            return TRUE;
        }
        nav::UP => {
            scroll_by(hg, -1.0, 0.0);
            return TRUE;
        }
        nav::PAGE_DOWN => {
            scroll_by(hg, 0.0, 1.0);
            return TRUE;
        }
        nav::PAGE_UP => {
            scroll_by(hg, 0.0, -1.0);
            return TRUE;
        }
        nav::FIRST => {
            scroll_end(hg, true);
            return TRUE;
        }
        nav::LAST => {
            scroll_end(hg, false);
            return TRUE;
        }
        nav::PANEL_NEXT => {
            app_emit(app, APP_EVENT_FOCUS_NEXT_PANEL);
            return TRUE;
        }
        nav::PANEL_PREV => {
            app_emit(app, APP_EVENT_FOCUS_PREV_PANEL);
            return TRUE;
        }
        nav::TAB_CLOSE => {
            app_emit(app, APP_EVENT_CLOSE_TAB);
            return TRUE;
        }
        nav::TAB_NEXT | nav::TAB_PREV => {
            focus_route_step_tab(app, (*app).notebook.cast(), if action == nav::TAB_NEXT { 1 } else { -1 }, TRUE);
            return TRUE;
        }
        nav::SEARCH | nav::SEARCH_BACKWARD => {
            gtk::gtk_widget_grab_focus((*hg).entry);
            gtk::gtk_editable_select_region((*hg).entry.cast(), 0, -1);
            return TRUE;
        }
        nav::SEARCH_NEXT => {
            step_match(hg, 1);
            return TRUE;
        }
        nav::SEARCH_PREV => {
            step_match(hg, -1);
            return TRUE;
        }
        _ => return TRUE, // prefixes, and keys the page has no use for
    }

    if (state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK)) != 0 {
        return FALSE;
    }
    match keyval as c_int {
        gdk::GDK_KEY_Tab => {
            select_link(hg, 1);
            TRUE
        }
        gdk::GDK_KEY_ISO_Left_Tab => {
            select_link(hg, -1);
            TRUE
        }
        gdk::GDK_KEY_Return | gdk::GDK_KEY_KP_Enter => {
            if (*hg).link >= 0 {
                if let Some((url, _, _)) = markdown_link_get(&from_glib_none(guide_buffer(hg)), (*hg).link as c_uint) {
                    markdown_link_activate(&from_glib_borrow((*hg).view.cast::<gtk::GtkTextView>()), &url);
                }
            }
            TRUE
        }
        gdk::GDK_KEY_H => {
            step_history(hg, -1);
            TRUE
        }
        gdk::GDK_KEY_L => {
            step_history(hg, 1);
            TRUE
        }
        gdk::GDK_KEY_question => {
            toggle_help_panel(app);
            TRUE
        }
        gdk::GDK_KEY_Escape => {
            if !(*app).help_window.is_null() && gtk::gtk_widget_get_visible((*app).help_window) != 0 {
                toggle_help_panel(app);
                return TRUE;
            }
            FALSE
        }
        _ => FALSE,
    }
}

unsafe fn nav_keys_lookup_of(app: *mut AppData, keyval: c_uint, state: gdk::GdkModifierType, next: &mut c_int) -> c_int {
    nav::nav_keys_lookup(app_nav_style(app), (*app).nav_prefix, keyval, state, Some(next))
}

/// The mouse's back / forward buttons
unsafe extern "C" fn on_side_button(gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: c_double, _y: c_double,
                                    data: *mut c_void) {
    let button = gtk::gtk_gesture_single_get_current_button(gesture.cast());
    if button != 8 && button != 9 {
        gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_DENIED);
        return;
    }
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    step_history(data.cast(), if button == 8 { -1 } else { 1 });
}

unsafe extern "C" fn on_close_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    close_page((*(data as *mut HelpGuide)).app);
}

unsafe extern "C" fn on_label_middle_click(gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: c_double, _y: c_double,
                                           data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    close_page((*(data as *mut HelpGuide)).app);
}

unsafe extern "C" fn on_shortcuts_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    toggle_help_panel((*(data as *mut HelpGuide)).app);
}

unsafe extern "C" fn on_contents_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let hg = data as *mut HelpGuide;
    go_to(hg, USER_GUIDE_HOME.as_ptr(), null(), 0, true, null());
    gtk::gtk_widget_grab_focus((*hg).view);
}

unsafe extern "C" fn on_back_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    step_history(data.cast(), -1);
}

unsafe extern "C" fn on_forward_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    step_history(data.cast(), 1);
}

/// Enter in the search field: the results page, the keys back to the page
unsafe extern "C" fn on_search_activate(entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    let hg = data as *mut HelpGuide;
    search_guide(hg, gtk::gtk_editable_get_text(entry.cast()));
    gtk::gtk_widget_grab_focus((*hg).view);
}

/// Escape in the search field: back to the page
unsafe extern "C" fn on_search_stop(_entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    gtk::gtk_widget_grab_focus((*(data as *mut HelpGuide)).view);
}

unsafe extern "C" fn guide_free(data: *mut c_void) {
    let hg = Box::from_raw(data as *mut HelpGuide);
    if !hg.matches.is_null() {
        gffi::g_array_unref(hg.matches);
    }
    gffi::g_free(hg.highlight.cast());
    gffi::g_free(hg.current.cast());
    if !hg.label.is_null() {
        gobject::g_object_unref(hg.label.cast());
    }
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type SearchHandler = unsafe extern "C" fn(*mut gtk::GtkSearchEntry, *mut c_void);
type GestureHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);
type KeyHandler =
    unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void) -> Gboolean;

unsafe fn header_button(bar: *mut Widget, icon: &CStr, tooltip: *const c_char, cb: ClickedHandler,
                        hg: *mut HelpGuide) -> *mut Widget {
    let btn = icon_button_new(icon.as_ptr(), tooltip);
    connect(btn.cast(), c"clicked", cb as *const (), hg.cast());
    gtk::gtk_box_append(bar.cast(), btn);
    btn
}

/// Put the page in the notebook: after the Git tab and the result pages,
/// before the editor tabs
unsafe fn insert_page(app: *mut AppData, hg: *mut HelpGuide) {
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let git_page = git_tab_page(app);
    let mut after = if !git_page.is_null() { gtk::gtk_notebook_page_num(nb, git_page) } else { 0 };
    if !(*app).refs_page.is_null() {
        after = after.max(gtk::gtk_notebook_page_num(nb, (*app).refs_page));
    }
    if !(*app).search_page.is_null() {
        after = after.max(gtk::gtk_notebook_page_num(nb, (*app).search_page));
    }
    gtk::gtk_notebook_insert_page(nb, (*hg).page, (*hg).label, after + 1);
    (*app).help_page = (*hg).page;
    app_emit(app, APP_EVENT_CHROME_CHANGED); // the Help button
}

/// Take the page out of the notebook with its tab: an owned ref, or NULL
unsafe fn detach_page(app: *mut AppData) -> *mut Widget {
    let page = (*app).help_page;
    if page.is_null() || (*app).notebook.is_null() {
        return null_mut();
    }
    let root = gtk::gtk_widget_get_root(page);
    let focus = if !root.is_null() { gtk::gtk_root_get_focus(root) } else { null_mut() };
    if !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, page) != 0 {
        gtk::gtk_root_set_focus(root, null_mut());
    }
    gobject::g_object_ref(page.cast());
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let n = gtk::gtk_notebook_page_num(nb, page);
    (*app).help_page = null_mut();
    if n >= 0 {
        gtk::gtk_notebook_remove_page(nb, n);
    }
    app_emit(app, APP_EVENT_CHROME_CHANGED); // the Help button
    page
}

/// The Help page, made when missing: after the Git tab, the result pages and
/// the Canvas page, before the editor tabs
unsafe fn ensure_page(app: *mut AppData) -> *mut HelpGuide {
    let hg = guide_state(app);
    if !hg.is_null() || (*app).notebook.is_null() {
        return hg;
    }
    ensure_css();
    let hg = Box::into_raw(Box::new(HelpGuide {
        app,
        page: null_mut(),
        title: null_mut(),
        back_btn: null_mut(),
        forward_btn: null_mut(),
        view: null_mut(),
        current: null_mut(),
        back: Vec::new(),
        forward: Vec::new(),
        link: -1,
        label: null_mut(),
        entry: null_mut(),
        highlight: null_mut(),
        matches: null_mut(),
        match_: -1,
    }));

    let page = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(page, c"help-guide".as_ptr());
    gtk::gtk_widget_set_hexpand(page, TRUE);
    gtk::gtk_widget_set_vexpand(page, TRUE);

    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_add_css_class(bar, c"help-guide-header".as_ptr());
    (*hg).back_btn = header_button(bar, c"go-previous", tr_static("Back (Shift+H)"), on_back_clicked, hg);
    (*hg).forward_btn = header_button(bar, c"go-next", tr_static("Forward (Shift+L)"), on_forward_clicked, hg);
    header_button(bar, c"go-home", tr_static("Contents of the User Guide"), on_contents_clicked, hg);
    (*hg).title = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign((*hg).title.cast(), 0.0);
    gtk::gtk_label_set_ellipsize((*hg).title.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand((*hg).title, TRUE);
    gtk::gtk_box_append(bar.cast(), (*hg).title);
    (*hg).entry = gtk::gtk_search_entry_new();
    gtk::gtk_search_entry_set_placeholder_text((*hg).entry.cast(), tr_static("Search the guide"));
    gtk::gtk_widget_set_tooltip_text(
        (*hg).entry,
        tr_static("Search every page of the guide (the search key of your mode: Ctrl+F, / or C-s; Enter lists the sections that hold every word)"),
    );
    gtk::gtk_editable_set_width_chars((*hg).entry.cast(), 18);
    gtk::gtk_widget_set_valign((*hg).entry, gtk::GTK_ALIGN_CENTER);
    connect((*hg).entry.cast(), c"activate", on_search_activate as SearchHandler as *const (), hg.cast());
    connect((*hg).entry.cast(), c"stop-search", on_search_stop as SearchHandler as *const (), hg.cast());
    gtk::gtk_box_append(bar.cast(), (*hg).entry);
    header_button(bar, c"dialog-question", tr_static("Show Keyboard Shortcuts (?)"), on_shortcuts_clicked, hg);
    header_button(bar, c"window-close", tr_static("Close Help"), on_close_clicked, hg);
    gtk::gtk_box_append(page.cast(), bar);

    let view = gtk::gtk_text_view_new();
    (*hg).view = view;
    gtk::gtk_text_view_set_editable(view.cast(), FALSE);
    gtk::gtk_text_view_set_cursor_visible(view.cast(), FALSE);
    gtk::gtk_text_view_set_wrap_mode(view.cast(), gtk::GTK_WRAP_WORD_CHAR);
    set_view_monospace(view, FALSE);
    set_view_text_padding(view);
    apply_viewer_background(view);
    // borrowed: the view may still be floating
    markdown_link_attach(&from_glib_borrow(view.cast::<gtk::GtkTextView>()), move |v, url| {
        let url = std::ffi::CString::new(url).unwrap_or_default();
        // SAFETY: the guide lives as long as its view
        unsafe { on_link(v.as_ptr(), url.as_ptr(), hg.cast()) }
    });
    focus_route_mark_nav(view);
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", on_key as KeyHandler as *const (), hg.cast());
    gtk::gtk_widget_add_controller(view, keys);
    let side = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(side.cast(), 0);
    connect(side.cast(), c"pressed", on_side_button as GestureHandler as *const (), hg.cast());
    gtk::gtk_widget_add_controller(view, side.cast());

    let scroll = gtk::gtk_scrolled_window_new();
    // Not GTK_POLICY_NEVER: a wide table or picture would hold the page at its
    // width (cut by the panel); tables scroll in their own frame
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_widget_set_hexpand(scroll, TRUE);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), view);
    let body = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_box_append(body.cast(), scroll);
    gtk::gtk_box_append(body.cast(), minimap_new_for_view(view, c"help".as_ptr()));
    gtk::gtk_box_append(page.cast(), body);

    (*hg).page = page;
    gobject::g_object_set_data_full(page.cast(), PAGE_KEY.as_ptr(), hg.cast(), Some(guide_free));
    update_buttons(hg);

    (*hg).label = gobject::g_object_ref(icon_label_new(c"dialog-question".as_ptr(), tr_static("Help")).cast()).cast();
    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), gdk::GDK_BUTTON_MIDDLE as c_uint);
    connect(mclick.cast(), c"released", on_label_middle_click as GestureHandler as *const (), hg.cast());
    gtk::gtk_widget_add_controller((*hg).label, mclick.cast());
    insert_page(app, hg);
    hg
}

/// # Safety
/// `app` NULL or the application, `page` NULL or a string.
pub unsafe extern "C" fn help_guide_show(app: *mut AppData, page: *const c_char) {
    if app.is_null() {
        return;
    }
    let opened = !guide_state(app).is_null();
    let hg = ensure_page(app);
    if hg.is_null() {
        return;
    }
    if !opened {
        go_to(hg, if !page.is_null() { page } else { USER_GUIDE_HOME.as_ptr() }, null(), 0, false, null());
    } else if !page.is_null() && !str_eq(page, (*hg).current) {
        go_to(hg, page, null(), 0, true, null());
    }
    // The preview panel holds the tab: show it when hidden
    if !(*app).viewer_box.is_null() && gtk::gtk_widget_get_visible((*app).viewer_box) == 0 {
        app_layout_begin(app);
        gtk::gtk_widget_set_visible((*app).viewer_box, TRUE);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, (*hg).page));
    gtk::gtk_widget_grab_focus((*hg).view);
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn help_guide_is_open(app: *mut AppData) -> Gboolean {
    (!guide_state(app).is_null()) as Gboolean
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn help_guide_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() || (*app).help_page.is_null() || (*app).notebook.is_null() {
        return FALSE;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    if gtk::gtk_notebook_get_current_page(nb) != gtk::gtk_notebook_page_num(nb, (*app).help_page) {
        return FALSE;
    }
    if gtk::gtk_widget_get_mapped((*app).help_page) == 0 {
        return FALSE;
    }
    close_page(app);
    TRUE
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
pub unsafe extern "C" fn help_guide_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let page = detach_page(app);
    if page.is_null() {
        return;
    }
    if !(*ws).help_page.is_null() {
        gobject::g_object_unref((*ws).help_page.cast());
    }
    (*ws).help_page = page;
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
pub unsafe extern "C" fn help_guide_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).help_page.is_null() {
        return;
    }
    let page = (*ws).help_page;
    (*ws).help_page = null_mut();
    let hg = gobject::g_object_get_data(page.cast(), PAGE_KEY.as_ptr()) as *mut HelpGuide;
    if !hg.is_null() && !(*app).notebook.is_null() && (*app).help_page.is_null() {
        insert_page(app, hg);
    }
    gobject::g_object_unref(page.cast());
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
pub unsafe extern "C" fn help_guide_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    if (*app).current_ws >= 0
        && (*app).current_ws < (*app).num_workspaces
        && ws == std::ptr::addr_of_mut!((&mut (*app).workspaces)[(*app).current_ws as usize])
    {
        let page = detach_page(app);
        if !page.is_null() {
            gobject::g_object_unref(page.cast());
        }
    }
    if !(*ws).help_page.is_null() {
        let p = (*ws).help_page;
        (*ws).help_page = null_mut();
        gobject::g_object_unref(p.cast());
    }
}
