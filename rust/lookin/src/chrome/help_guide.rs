//! The Help tab: the user guide in a page of the preview notebook
//! (chrome/help_guide.rs).

#![forbid(unsafe_code)]

use crate::chrome::diagnostics_tab::diagnostics_tab_show;
use crate::chrome::help::toggle_help_panel;
use crate::chrome::user_guide::USER_GUIDE_HOME;
use crate::chrome::user_guide::{self, USER_GUIDE_LINK_APP, USER_GUIDE_LINK_PAGE, USER_GUIDE_LINK_WEB};
use crate::chrome::user_guide_search::{user_guide_match_ranges, user_guide_search_page};
use crate::core::app_events::APP_EVENT_SHOW_WELCOME;
use crate::core::app_events::{
    app_emit, app_layout_begin, notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_CLOSE_TAB, APP_EVENT_FOCUS_NEXT_PANEL,
    APP_EVENT_FOCUS_PREV_PANEL, APP_EVENT_LAYOUT_REBUILT,
};
use crate::core::app_types::{App, VirtualLayout};
use crate::explorer::nav_keys as nav;
use crate::games::games::games_check_help_key;
use crate::gettext::{tr, tr_static_cstr};
use crate::git::git_tab::git_tab_page;
use crate::glib::printf_s;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::markup::markdown::{ensure_markdown_tags, render_markdown_to_buffer};
use crate::markup::markdown_link::{
    markdown_link_activate, markdown_link_attach, markdown_link_count, markdown_link_get,
};
use crate::preview::browser::browser_open;
use crate::theme::icons::{icon_button, icon_label};
use crate::theme::text_style::{view_monospace, view_text_padding, viewer_background};
use crate::theme::text_tags::{text_tag_create, TagVal};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route;
use crate::widgets::minimap;
use crate::widgets::panels::app_nav_style;
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib::{self, translate::IntoGlib};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, CStr};
use std::rc::{Rc, Weak};

const PAGE_KEY: &str = "lookin-help-guide";
const MATCH_TAG: &CStr = c"help-search-match";
const CURRENT_TAG: &CStr = c"help-search-current";
/// USER_GUIDE_SEARCH_PREFIX (user_guide_search.rs)
const SEARCH_PREFIX: &[u8] = b"search:";
/// USER_GUIDE_ACTION_WELCOME (user_guide.rs)
const ACTION_WELCOME: &[u8] = b"welcome";

/// A place in the history: a page, the first character shown and the words
/// highlighted
struct HelpPlace {
    page: Vec<u8>,
    offset: i32,
    highlight: Option<Vec<u8>>,
}

#[derive(Default)]
struct GuideState {
    current: Option<Vec<u8>>, // user_guide page name shown
    back: Vec<HelpPlace>,     // most recent last
    forward: Vec<HelpPlace>,
    link: i32,                  // link selected with Tab (markdown_link index), -1: none
    highlight: Option<Vec<u8>>, // words of the search highlighted in the page
    matches: Vec<(i32, i32)>,   // their ranges (character offsets)
    match_: i32,                // current match (n / N), -1: none
}

struct HelpGuide {
    app: App,
    page: glib::WeakRef<gtk::Widget>, // the notebook page (app->help_page)
    title: gtk::Label,                // header label: the title of the page shown
    back_btn: gtk::Button,
    forward_btn: gtk::Button,
    view: gtk::TextView,     // the rendered page
    label: gtk::Widget,      // tab label (kept while the page is detached)
    entry: gtk::SearchEntry, // the search field of the header
    st: RefCell<GuideState>,
    scroll: Rc<Cell<u32>>, // number of the last scroll asked: stops the one that settles
}

/// Frames a scroll may take to settle, at most, and those without a change of
/// the page's height nor of the place shown that end it
const SETTLE_FRAMES: u32 = 60;
const SETTLED_FRAMES: u32 = 3;

fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    theme_add_css_str(
        c".help-guide { background-color: @bg_view; }.help-guide .help-guide-header { padding: 4px 10px; color: @fg; }",
    );
}

fn s(text: &'static CStr) -> &'static str {
    text.to_str().unwrap_or_default()
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

// --- The application's raw widgets ---

fn notebook(app: App) -> Option<gtk::Notebook> {
    app.notebook.get().and_downcast::<gtk::Notebook>()
}

fn help_page(app: App) -> Option<gtk::Widget> {
    app.help_page.get()
}

fn set_help_page(app: App, page: Option<&gtk::Widget>) {
    app.help_page.set(page.as_ref().map(|p| p.upcast_ref()));
}

fn emit(app: App, event: c_int) {
    app_emit(app, event);
}

fn guide_state(app: App) -> Option<Rc<HelpGuide>> {
    help_page(app).and_then(|p| rust_data::<_, HelpGuide>(&p, PAGE_KEY))
}

fn is_results(page: Option<&[u8]>) -> bool {
    page.is_some_and(|p| p.starts_with(SEARCH_PREFIX))
}

/// Scroll to iter: the first line shown (top), or only as far as needed to
/// show it, margin (a share of the view) away from the edges.
/// The lines of a new page, its tables above all, get their real height over
/// a few frames: scrolled again at each frame until the height of the page
/// stops changing and the scroll, animated, has arrived.
fn scroll_to_place(hg: &HelpGuide, iter: &gtk::TextIter, top: bool, margin: f64) {
    let buffer = hg.view.buffer();
    let mark = match buffer.mark("help-target") {
        Some(mark) => {
            buffer.move_mark(&mark, iter);
            mark
        }
        None => buffer.create_mark(Some("help-target"), iter, true),
    };
    hg.view.scroll_to_mark(&mark, margin, top, 0.0, 0.0);
    let (scroll, this) = (hg.scroll.clone(), stop_settling(hg));
    let (last, still, frames) = (Cell::new((-1.0, -1.0)), Cell::new(0), Cell::new(0));
    hg.view.add_tick_callback(move |view, _| {
        if scroll.get() != this || mark.is_deleted() {
            return glib::ControlFlow::Break;
        }
        let now = view.vadjustment().map_or((0.0, 0.0), |v| (v.upper(), v.value()));
        still.set(if now == last.replace(now) { still.get() + 1 } else { 0 });
        frames.set(frames.get() + 1);
        view.scroll_to_mark(&mark, margin, top, 0.0, 0.0);
        if still.get() >= SETTLED_FRAMES || frames.get() >= SETTLE_FRAMES {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

/// The page scrolls elsewhere: no more scroll to the place asked before.
/// Returns the number of the scroll that starts
fn stop_settling(hg: &HelpGuide) -> u32 {
    hg.scroll.set(hg.scroll.get().wrapping_add(1));
    hg.scroll.get()
}

/// The iter at the start of the line shown at y (buffer coordinates): the
/// one under x = 0, also when that point is in a margin
fn iter_at_y(view: &gtk::TextView, y: i32) -> gtk::TextIter {
    if let Some(iter) = view.iter_at_location(0, y) {
        return iter;
    }
    // Not over text: the display line holding y, as GTK finds it
    let (mut iter, _) = view.line_at_y(y);
    loop {
        let mut next = iter;
        if !view.forward_display_line(&mut next) || next.line() != iter.line() || view.iter_location(&next).y() > y {
            break;
        }
        iter = next;
    }
    iter
}

/// First character shown at the top of the view
fn top_offset(hg: &HelpGuide) -> i32 {
    let rect = hg.view.visible_rect();
    iter_at_y(&hg.view, rect.y()).offset()
}

/// The rendered heading whose anchor is anchor: its start
fn find_anchor(hg: &HelpGuide, anchor: &[u8]) -> Option<gtk::TextIter> {
    let buffer = hg.view.buffer();
    let table = buffer.tag_table();
    let levels: Vec<gtk::TextTag> = (1..=6).filter_map(|i| table.lookup(&format!("md_h{i}"))).collect();
    let mut line = buffer.start_iter();
    loop {
        if levels.iter().any(|l| line.has_tag(l)) {
            let mut end = line;
            if !end.ends_line() {
                end.forward_to_line_end();
            }
            let text = line.text(&end);
            if user_guide::anchor(crate::glib::strip(text.as_bytes())) == anchor {
                return Some(line);
            }
        }
        if !line.forward_line() {
            break;
        }
    }
    None
}

fn update_buttons(hg: &HelpGuide) {
    let (back, forward) = {
        let st = hg.st.borrow();
        (!st.back.is_empty(), !st.forward.is_empty())
    };
    hg.back_btn.set_sensitive(back);
    hg.forward_btn.set_sensitive(forward);
}

/// Render page in the view and show its title
fn load_page(hg: &HelpGuide, page: &[u8]) {
    let results = is_results(Some(page));
    let query = &page[SEARCH_PREFIX.len().min(page.len())..];
    let text = if results { Some(user_guide_search_page(query)) } else { user_guide::read_localized(Some(page)) };
    let text = text.unwrap_or_else(|| printf_s(&tr("# Page Not Found\n\nThe user guide has no page `%s`.\n"), page));
    let buffer = hg.view.buffer();
    ensure_markdown_tags(&buffer);
    render_markdown_to_buffer(&buffer, Some(&hg.view), &text, None, false, None, 0);
    buffer.place_cursor(&buffer.start_iter());
    hg.st.borrow_mut().link = -1;

    // TRANSLATORS: title of the Help tab's search results; %s is what was searched
    let title = if results { Some(printf_s(&tr("Search: %s"), query)) } else { user_guide::title(&text) };
    match title {
        Some(t) => hg.title.set_text(&lossy(&t)),
        None => hg.title.set_text(s(tr_static_cstr("User Guide"))),
    }
    hg.st.borrow_mut().current = Some(page.to_vec());
}

fn match_tag(buffer: &gtk::TextBuffer, name: &CStr, bg: &'static CStr) -> gtk::TextTag {
    let tag = text_tag_create(buffer, Some(name), true, &[(c"background", TagVal::S(bg))]);
    // Above the Markdown tags
    tag.set_priority(buffer.tag_table().size() - 1);
    tag
}

/// Highlight the words of query in the page (None: none)
fn set_highlight(hg: &HelpGuide, query: Option<&[u8]>) {
    let buffer = hg.view.buffer();
    let (start, end) = buffer.bounds();
    let all = match_tag(&buffer, MATCH_TAG, c"@editor_match");
    let current = match_tag(&buffer, CURRENT_TAG, c"@editor_match_current");
    buffer.remove_tag(&all, &start, &end);
    buffer.remove_tag(&current, &start, &end);
    let highlight = query.filter(|q| !q.is_empty()).map(<[u8]>::to_vec);
    {
        let mut st = hg.st.borrow_mut();
        st.highlight = highlight.clone();
        st.matches.clear();
        st.match_ = -1;
    }
    let Some(highlight) = highlight else { return };
    // The slice counts pictures and widgets: its offsets are the buffer's
    let text = buffer.slice(&start, &end, true);
    let ranges = user_guide_match_ranges(text.as_bytes(), &highlight);
    for &(a, b) in &ranges {
        buffer.apply_tag(&all, &buffer.iter_at_offset(a), &buffer.iter_at_offset(b));
    }
    hg.st.borrow_mut().matches = ranges;
}

/// n / N: the next (step 1) or previous (-1) highlighted word, from the
/// current one or the top of the view
fn step_match(hg: &HelpGuide, step: i32) {
    let (matches, current_match, has_highlight) = {
        let st = hg.st.borrow();
        (st.matches.clone(), st.match_, st.highlight.is_some())
    };
    if matches.is_empty() {
        let msg = if has_highlight {
            s(tr_static_cstr("The searched words are not in this page"))
        } else {
            s(tr_static_cstr("Search the guide first (the search key of your mode)"))
        };
        notice(hg.app, Some(msg.as_bytes()), false);
        return;
    }
    let n = matches.len() as i32;
    let i = if current_match >= 0 {
        ((current_match + step) % n + n) % n
    } else {
        let top = top_offset(hg);
        let mut i = if step > 0 { 0 } else { n - 1 };
        for k in 0..n {
            if matches[k as usize].0 >= top {
                i = if step > 0 {
                    k
                } else if k > 0 {
                    k - 1
                } else {
                    n - 1
                };
                break;
            }
        }
        i
    };
    let buffer = hg.view.buffer();
    let current = match_tag(&buffer, CURRENT_TAG, c"@editor_match_current");
    let (s0, e0) = buffer.bounds();
    buffer.remove_tag(&current, &s0, &e0);
    let (a, b) = matches[i as usize];
    let s = buffer.iter_at_offset(a);
    let e = buffer.iter_at_offset(b);
    buffer.apply_tag(&current, &s, &e);
    scroll_to_place(hg, &s, false, 0.2);
    hg.st.borrow_mut().match_ = i;
}

fn place_here(hg: &HelpGuide) -> Option<HelpPlace> {
    let offset = top_offset(hg);
    let st = hg.st.borrow();
    Some(HelpPlace { page: st.current.clone()?, offset, highlight: st.highlight.clone() })
}

/// Show page at anchor (None: its top, or offset when > 0), the words of
/// highlight highlighted; record the place left in the back history when push
/// is true
fn go_to(hg: &HelpGuide, page: &[u8], anchor: Option<&[u8]>, offset: i32, push: bool, highlight: Option<&[u8]>) {
    if push {
        if let Some(place) = place_here(hg) {
            let mut st = hg.st.borrow_mut();
            st.back.push(place);
            st.forward.clear();
        }
    }
    let same = hg.st.borrow().current.as_deref() == Some(page);
    if !same {
        load_page(hg, page);
    }
    set_highlight(hg, highlight);
    let iter =
        anchor.and_then(|a| find_anchor(hg, a)).unwrap_or_else(|| hg.view.buffer().iter_at_offset(offset.max(0)));
    scroll_to_place(hg, &iter, true, 0.0);
    update_buttons(hg);
}

/// Search the guide for query: its results page
fn search_guide(hg: &HelpGuide, query: &str) {
    let words = crate::glib::strip(query.as_bytes()).to_vec();
    let page = [SEARCH_PREFIX, &words].concat();
    go_to(hg, &page, None, 0, true, Some(&words));
}

/// Back (step -1) or forward (1) in the history
fn step_history(hg: &HelpGuide, step: i32) {
    let empty = {
        let st = hg.st.borrow();
        if step < 0 {
            st.back.is_empty()
        } else {
            st.forward.is_empty()
        }
    };
    if empty {
        return;
    }
    let here = place_here(hg);
    let place = {
        let mut st = hg.st.borrow_mut();
        if step < 0 {
            st.forward.extend(here);
            st.back.pop()
        } else {
            st.back.extend(here);
            st.forward.pop()
        }
    };
    if let Some(place) = place {
        go_to(hg, &place.page, None, place.offset, false, place.highlight.as_deref());
    }
}

/// A link of the page was clicked or chosen with Enter
fn on_link(hg: &HelpGuide, url: &[u8]) {
    // The results page names pages from docs/; the page a result opens
    // keeps the searched words highlighted
    let (current, highlight) = {
        let st = hg.st.borrow();
        (st.current.clone(), st.highlight.clone())
    };
    let results = is_results(current.as_deref());
    let (kind, page, anchor) = user_guide::resolve_link(if results { None } else { current.as_deref() }, url);
    match kind {
        USER_GUIDE_LINK_PAGE => {
            go_to(
                hg,
                page.as_deref().unwrap_or_default(),
                anchor.as_deref(),
                0,
                true,
                if results { highlight.as_deref() } else { None },
            );
        }
        USER_GUIDE_LINK_WEB => {
            browser_open(hg.app, Some(url)); // a browser tab, or the default browser
        }
        USER_GUIDE_LINK_APP => {
            if page.as_deref() == Some(ACTION_WELCOME) {
                emit(hg.app, APP_EVENT_SHOW_WELCOME); // welcome_tab.rs uses help_guide.rs: the guide cannot call it back
            } else {
                diagnostics_tab_show(hg.app, anchor.as_deref().map(crate::glib::until_nul));
            }
        }
        _ => {
            let msg = printf_s(&tr("Not in the built-in guide: %s"), page.as_deref().unwrap_or(url));
            notice(hg.app, Some(&msg), false);
        }
    }
}

/// Tab / Shift+Tab: select the next / previous link of the page
fn select_link(hg: &HelpGuide, step: i32) {
    let buffer = hg.view.buffer();
    let n = markdown_link_count(&buffer) as i32;
    if n == 0 {
        return;
    }
    let link = hg.st.borrow().link;
    let i = if link < 0 {
        // From the top of the view: the first link shown (going forward)
        let top = buffer.iter_at_offset(top_offset(hg));
        let mut i = if step > 0 { 0 } else { n - 1 };
        for k in 0..n {
            let s = markdown_link_get(&buffer, k as u32).map_or_else(|| buffer.start_iter(), |(_, s, _)| s);
            if s >= top {
                i = if step > 0 {
                    k
                } else if k > 0 {
                    k - 1
                } else {
                    n - 1
                };
                break;
            }
        }
        i
    } else {
        ((link + step) % n + n) % n
    };
    hg.st.borrow_mut().link = i;
    let (s, e) = markdown_link_get(&buffer, i as u32)
        .map_or_else(|| (buffer.start_iter(), buffer.start_iter()), |(_, s, e)| (s, e));
    buffer.select_range(&s, &e);
    scroll_to_place(hg, &s, false, 0.1);
}

fn scroll_by(hg: &HelpGuide, lines: f64, pages: f64) {
    let Some(adj) = hg.view.vadjustment() else { return };
    stop_settling(hg);
    let first = hg.view.buffer().start_iter();
    let rect = hg.view.iter_location(&first);
    let line_h = if rect.height() > 0 { rect.height() as f64 } else { 14.0 };
    adj.set_value(adj.value() + lines * line_h + pages * adj.page_size());
}

fn scroll_end(hg: &HelpGuide, top: bool) {
    let Some(adj) = hg.view.vadjustment() else { return };
    stop_settling(hg);
    adj.set_value(if top { adj.lower() } else { adj.upper() });
}

fn close_page(app: App) {
    let (Some(closed), Some(nb)) = (help_page(app), notebook(app)) else { return };
    let focus_back = focus_route::return_target(app, &closed);
    let num = nb.page_num(&closed);
    set_help_page(app, None);
    if num.is_some() {
        nb.remove_page(num); // frees the state
    }
    focus_route::return_focus(app, focus_back, &closed);
    emit(app, APP_EVENT_CHROME_CHANGED); // the Help button
}

/// Navigation keys of the global mode scroll the page; their search key
/// goes to the search field, next / previous match to the highlighted words;
/// Tab / Enter choose and follow links; Shift+H / Shift+L go back / forward;
/// ? shows the cheat sheet
fn on_key(hg: &HelpGuide, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    use glib::Propagation::{Proceed, Stop};
    let app = hg.app;
    if games_check_help_key(app, keyval, state) {
        return Stop;
    }
    let mut next = nav::PREFIX_NONE;
    let action = {
        let action = nav::nav_keys_lookup(
            app_nav_style(app),
            app.nav_prefix.get(),
            keyval.into_glib(),
            state.bits(),
            Some(&mut next),
        );
        app.nav_prefix.set(next);
        action
    };
    match action {
        nav::NONE => {}
        nav::FORWARD | nav::BACKWARD => return Proceed,
        nav::DOWN => scroll_by(hg, 1.0, 0.0),
        nav::UP => scroll_by(hg, -1.0, 0.0),
        nav::PAGE_DOWN => scroll_by(hg, 0.0, 1.0),
        nav::PAGE_UP => scroll_by(hg, 0.0, -1.0),
        nav::FIRST => scroll_end(hg, true),
        nav::LAST => scroll_end(hg, false),
        nav::PANEL_NEXT => emit(app, APP_EVENT_FOCUS_NEXT_PANEL),
        nav::PANEL_PREV => emit(app, APP_EVENT_FOCUS_PREV_PANEL),
        nav::TAB_CLOSE => emit(app, APP_EVENT_CLOSE_TAB),
        nav::TAB_NEXT | nav::TAB_PREV => {
            if let Some(nb) = notebook(app) {
                focus_route::step_tab(app, &nb, if action == nav::TAB_NEXT { 1 } else { -1 }, true);
            }
        }
        nav::SEARCH | nav::SEARCH_BACKWARD => {
            hg.entry.grab_focus();
            hg.entry.select_region(0, -1);
        }
        nav::SEARCH_NEXT => step_match(hg, 1),
        nav::SEARCH_PREV => step_match(hg, -1),
        _ => {} // prefixes, and keys the page has no use for
    }
    if action != nav::NONE {
        return Stop;
    }

    if state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK) {
        return Proceed;
    }
    match keyval {
        gdk::Key::Tab => select_link(hg, 1),
        gdk::Key::ISO_Left_Tab => select_link(hg, -1),
        gdk::Key::Return | gdk::Key::KP_Enter => {
            let link = hg.st.borrow().link;
            if link >= 0 {
                if let Some((url, _, _)) = markdown_link_get(&hg.view.buffer(), link as u32) {
                    markdown_link_activate(&hg.view, &url);
                }
            }
        }
        gdk::Key::H => step_history(hg, -1),
        gdk::Key::L => step_history(hg, 1),
        gdk::Key::question => toggle_help_panel(app),
        gdk::Key::Escape => {
            if app.help_window.get().is_some_and(|w| w.get_visible()) {
                toggle_help_panel(app);
                return Stop;
            }
            return Proceed;
        }
        _ => return Proceed,
    }
    Stop
}

/// A header button calling f with the guide
fn header_button(
    bar: &gtk::Box,
    icon: &CStr,
    tooltip: &'static CStr,
    weak: &Weak<HelpGuide>,
    f: impl Fn(&HelpGuide) + 'static,
) -> gtk::Button {
    let btn = icon_button(icon, Some(tooltip));
    let weak = weak.clone();
    btn.connect_clicked(move |_| {
        if let Some(hg) = weak.upgrade() {
            f(&hg);
        }
    });
    bar.append(&btn);
    btn
}

/// Put the page in the notebook: after the Git tab and the result pages,
/// before the editor tabs
fn insert_page(app: App, hg: &HelpGuide) {
    let (Some(nb), Some(page)) = (notebook(app), hg.page.upgrade()) else { return };
    let num = |w: Option<gtk::Widget>| w.and_then(|w| nb.page_num(&w)).map_or(-1, |n| n as i32);
    let git_page = git_tab_page(app);
    let mut after = if git_page.is_some() { num(git_page) } else { 0 };
    let (refs, search) = (app.refs_page.get(), app.search_page.get());
    if refs.is_some() {
        after = after.max(num(refs));
    }
    if search.is_some() {
        after = after.max(num(search));
    }
    nb.insert_page(&page, Some(&hg.label), u32::try_from(after + 1).ok());
    set_help_page(app, Some(&page));
    emit(app, APP_EVENT_CHROME_CHANGED); // the Help button
}

/// Take the page out of the notebook with its tab (held by the value)
fn detach_page(app: App) -> Option<gtk::Widget> {
    let page = help_page(app)?;
    let nb = notebook(app)?;
    if let Some(root) = page.root() {
        if root.focus().is_some_and(|f| f.is_ancestor(&page)) {
            root.set_focus(None::<&gtk::Widget>);
        }
    }
    let n = nb.page_num(&page);
    set_help_page(app, None);
    if n.is_some() {
        nb.remove_page(n);
    }
    emit(app, APP_EVENT_CHROME_CHANGED); // the Help button
    Some(page)
}

/// The Help page, made when missing: after the Git tab, the result pages and
/// the Canvas page, before the editor tabs
fn ensure_page(app: App) -> Option<Rc<HelpGuide>> {
    let hg = guide_state(app);
    if hg.is_some() {
        return hg;
    }
    notebook(app)?;
    ensure_css();

    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.add_css_class("help-guide");
    page.set_hexpand(true);
    page.set_vexpand(true);

    let view = gtk::TextView::new();
    let entry = gtk::SearchEntry::new();
    let title = gtk::Label::new(None);
    let label = icon_label(c"dialog-question", Some(tr_static_cstr("Help"))).upcast::<gtk::Widget>();

    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    bar.add_css_class("help-guide-header");

    let hg = Rc::new_cyclic(|weak: &Weak<HelpGuide>| {
        let back_btn =
            header_button(&bar, c"go-previous", tr_static_cstr("Back (Shift+H)"), weak, |hg| step_history(hg, -1));
        let forward_btn =
            header_button(&bar, c"go-next", tr_static_cstr("Forward (Shift+L)"), weak, |hg| step_history(hg, 1));
        header_button(&bar, c"go-home", tr_static_cstr("Contents of the User Guide"), weak, |hg| {
            go_to(hg, USER_GUIDE_HOME.to_bytes(), None, 0, true, None);
            hg.view.grab_focus();
        });
        HelpGuide {
            app,
            page: page.upcast_ref::<gtk::Widget>().downgrade(),
            title: title.clone(),
            back_btn,
            forward_btn,
            view: view.clone(),
            label: label.clone(),
            entry: entry.clone(),
            st: RefCell::new(GuideState { link: -1, match_: -1, ..Default::default() }),
            scroll: Rc::default(),
        }
    });
    let weak = Rc::downgrade(&hg);

    title.set_xalign(0.0);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_hexpand(true);
    bar.append(&title);
    entry.set_placeholder_text(Some(s(tr_static_cstr("Search the guide"))));
    entry.set_tooltip_text(Some(s(tr_static_cstr("Search every page of the guide (the search key of your mode: Ctrl+F, / or C-s; Enter lists the sections that hold every word)"))));
    entry.set_width_chars(18);
    entry.set_valign(gtk::Align::Center);
    // Enter in the search field: the results page, the keys back to the page
    entry.connect_activate(glib::clone!(
        #[strong]
        weak,
        move |entry| {
            if let Some(hg) = weak.upgrade() {
                search_guide(&hg, &entry.text());
                hg.view.grab_focus();
            }
        }
    ));
    // Escape in the search field: back to the page
    entry.connect_stop_search(glib::clone!(
        #[strong]
        weak,
        move |_| {
            if let Some(hg) = weak.upgrade() {
                hg.view.grab_focus();
            }
        }
    ));
    bar.append(&entry);
    header_button(&bar, c"dialog-question", tr_static_cstr("Show Keyboard Shortcuts (?)"), &weak, |hg| {
        toggle_help_panel(hg.app)
    });
    header_button(&bar, c"window-close", tr_static_cstr("Close Help"), &weak, |hg| close_page(hg.app));
    page.append(&bar);

    view.set_editable(false);
    view.set_cursor_visible(false);
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view_monospace(&view, false);
    view_text_padding(&view);
    viewer_background(&view);
    markdown_link_attach(
        &view,
        glib::clone!(
            #[strong]
            weak,
            move |_, url| {
                if let Some(hg) = weak.upgrade() {
                    on_link(&hg, url);
                }
            }
        ),
    );
    focus_route::mark_nav(&view);
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(
        #[strong]
        weak,
        move |_, keyval, _, state| {
            match weak.upgrade() {
                Some(hg) => on_key(&hg, keyval, state),
                None => glib::Propagation::Proceed,
            }
        }
    ));
    view.add_controller(keys);
    // The mouse's back / forward buttons
    let side = gtk::GestureClick::new();
    side.set_button(0);
    side.connect_pressed(glib::clone!(
        #[strong]
        weak,
        move |gesture, _, _, _| {
            let button = gesture.current_button();
            if button != 8 && button != 9 {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(hg) = weak.upgrade() {
                step_history(&hg, if button == 8 { -1 } else { 1 });
            }
        }
    ));
    view.add_controller(side);

    let scroll = gtk::ScrolledWindow::new();
    // Not PolicyType::Never: a wide table or picture would hold the page at its
    // width (cut by the panel); tables scroll in their own frame
    scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_hexpand(true);
    scroll.set_child(Some(&view));
    // The wheel: the user goes elsewhere
    let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
    wheel.connect_scroll(glib::clone!(
        #[strong]
        weak,
        move |_, _, _| {
            if let Some(hg) = weak.upgrade() {
                stop_settling(&hg);
            }
            glib::Propagation::Proceed
        }
    ));
    scroll.add_controller(wheel);
    let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    body.append(&scroll);
    body.append(&minimap::new_for_view(&view, "help"));
    page.append(&body);

    set_rust_data(&page, PAGE_KEY, hg.clone());
    update_buttons(&hg);

    let mclick = gtk::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    mclick.connect_released(move |gesture, _, _, _| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        close_page(app);
    });
    label.add_controller(mclick);
    insert_page(app, &hg);
    Some(hg)
}

/// Show the Help tab at page (None: where it is, the guide's contents when it
/// opens)
pub fn help_guide_show(app: App, page: Option<&[u8]>) {
    crate::gtk_glue::adopt();
    let opened = guide_state(app).is_some();
    let Some(hg) = ensure_page(app) else { return };
    if !opened {
        go_to(&hg, page.unwrap_or(USER_GUIDE_HOME.to_bytes()), None, 0, false, None);
    } else if let Some(page) = page {
        if hg.st.borrow().current.as_deref() != Some(page) {
            go_to(&hg, page, None, 0, true, None);
        }
    }
    // The preview panel holds the tab: show it when hidden
    if let Some(viewer) = app.viewer_box.get().filter(|v| !v.get_visible()) {
        app_layout_begin(app);
        viewer.set_visible(true);
        emit(app, APP_EVENT_CHROME_CHANGED);
        emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    if let (Some(nb), Some(p)) = (notebook(app), hg.page.upgrade()) {
        nb.set_current_page(nb.page_num(&p));
    }
    hg.view.grab_focus();
}

/// Whether the Help tab is open
pub fn help_guide_is_open(app: App) -> bool {
    guide_state(app).is_some()
}

/// Close the Help tab when it is the page shown: whether it was
pub fn help_guide_close_shown(app: App) -> bool {
    let (Some(page), Some(nb)) = (help_page(app), notebook(app)) else { return false };
    if nb.current_page() != nb.page_num(&page) || !page.is_mapped() {
        return false;
    }
    close_page(app);
    true
}

pub fn help_guide_workspace_hidden(app: App, ws: &VirtualLayout) {
    let Some(page) = detach_page(app) else { return };
    // The workspace holds the page (an owned reference)
    ws.help_page.set(Some(page));
}

pub fn help_guide_workspace_shown(app: App, ws: &VirtualLayout) {
    if !ws.help_page.is_set() {
        return;
    }
    // The workspace's reference, taken over
    let page: gtk::Widget = ws.help_page.take().expect("a page held");
    if let Some(hg) = rust_data::<_, HelpGuide>(&page, PAGE_KEY) {
        if notebook(app).is_some() && !app.help_page.is_set() {
            insert_page(app, &hg);
        }
    }
}

pub fn help_guide_workspace_removed(app: App, ws: &VirtualLayout) {
    if app.current_ws.get() >= 0
        && app.current_ws.get() < app.num_workspaces.get()
        && std::ptr::eq(ws, &app.workspaces[app.current_ws.get() as usize])
    {
        drop(detach_page(app));
    }
    ws.help_page.clear();
}
