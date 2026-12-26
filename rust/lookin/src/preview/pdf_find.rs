//! Search in the rendered pages of the PDF preview (preview/pdf_find.rs),
//! for the preview's search bar (search.rs): the pages are read from the one
//! shown on, in the worker, until one has a match; every match of the pages
//! loaded is highlighted. The case is ignored, and a line break matches a
//! space.

#![forbid(unsafe_code)]

use crate::core::app_events::notice;
use crate::core::app_types::{App, Preview};
use crate::core::nav_keys::NavStyle;
use crate::gettext::tr;
use crate::preview::pdf_pages::{Follower, Pages};
use crate::preview::pdf_select::Place;
use crate::preview::pdf_text::{find_all, fold, PageText};
use crate::search::search::{search_pages_report, search_set_pages, PagesSearch, SearchResult};
use crate::widgets::panels::nav_style;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// Pages whose text is asked for at once
const READ_AHEAD: usize = 32;

/// Looking for the next match
#[derive(Clone)]
struct Looking {
    page: usize,
    /// Matches from there on (forward) or before it (backward)
    bound: usize,
    forward: bool,
    /// Pages left to look at
    left: usize,
    wrapped: bool,
}

/// What is searched; kept when the same document is shown again
#[derive(Clone, Default)]
pub(crate) struct State {
    term: String,
    needle: Vec<u32>,
    /// The bar is open: the matches are highlighted
    marked: bool,
    /// The last match found
    at: Option<Place>,
    looking: Option<Looking>,
    /// The match to scroll to once its page is loaded
    reveal: Option<Place>,
    /// Waiting for every text to count the matches (Emacs)
    counting: Option<SearchResult>,
}

struct Find {
    app: App,
    pages: Weak<Pages>,
    state: RefCell<State>,
}

#[derive(Default)]
struct Slot(RefCell<Weak<Find>>);

impl Preview {
    /// The search of the pages shown, to keep it for the same document
    pub(crate) fn pdf_find(&self) -> Option<State> {
        let find = self.ext.get::<Slot>().and_then(|s| s.0.borrow().upgrade())?;
        let state = find.state.borrow().clone();
        Some(State { looking: None, reveal: None, counting: None, ..state })
    }
}

/// Search in the pages just shown, with a search kept from the same document
pub(crate) fn find_attach(pages: &Rc<Pages>, kept: Option<State>) {
    let find =
        Rc::new(Find { app: pages.app, pages: Rc::downgrade(pages), state: RefCell::new(kept.unwrap_or_default()) });
    pages.app.preview.ext.get_or_init::<Slot>().0.replace(Rc::downgrade(&find));
    pages.follow(find.clone());
    for page in pages.loaded() {
        find.paint(pages, page);
    }
    let search: Rc<dyn PagesSearch> = find;
    search_set_pages(pages.app, Rc::downgrade(&search));
}

impl Find {
    /// Highlight the matches of a page
    fn paint(&self, pages: &Pages, page: usize) {
        let (Some(picture), Some(text)) = (pages.page(page), pages.text(page)) else { return };
        let mut marks = picture.marks();
        (marks.matches, marks.current) = {
            let s = self.state.borrow();
            let n = s.needle.len();
            let current = s.at.filter(|at| s.marked && at.0 == page).map(|at| at.1);
            let found = if s.marked { find_all(&text.folded, &s.needle) } else { Vec::new() };
            (
                found.into_iter().filter(|&o| Some(o) != current).flat_map(|o| text.areas(o, o + n)).collect(),
                current.map_or_else(Vec::new, |o| text.areas(o, o + n)),
            )
        };
        picture.set_marks(marks);
    }

    fn paint_all(&self) {
        if let Some(pages) = self.pages.upgrade() {
            for page in pages.loaded() {
                self.paint(&pages, page);
            }
        }
    }

    /// Go on looking, as far as the texts read allow
    fn look(&self) {
        let Some(pages) = self.pages.upgrade() else { return };
        let (Some(mut l), needle) = ({
            let s = self.state.borrow();
            (s.looking.clone(), s.needle.clone())
        }) else {
            return;
        };
        let n = pages.count();
        let next = |page: usize| if l.forward { (page + 1) % n } else { (page + n - 1) % n };
        loop {
            let Some(folded) = pages.folded(l.page) else {
                let mut ask = Vec::new();
                let mut page = l.page;
                for _ in 0..l.left.min(READ_AHEAD) {
                    if pages.folded(page).is_none() && !ask.contains(&page) {
                        ask.push(page);
                    }
                    page = next(page);
                }
                self.state.borrow_mut().looking = Some(l);
                pages.ask_texts(&ask);
                return;
            };
            let found = find_all(&folded, &needle);
            let hit = if l.forward {
                found.into_iter().find(|&o| o >= l.bound)
            } else {
                found.into_iter().rev().find(|&o| o < l.bound)
            };
            if let Some(o) = hit {
                self.found(&pages, (l.page, o), l.wrapped);
                return;
            }
            l.left -= 1;
            if l.left == 0 {
                break;
            }
            let page = next(l.page);
            l.wrapped |= if l.forward { page <= l.page } else { page >= l.page };
            l.page = page;
            l.bound = if l.forward { 0 } else { usize::MAX };
        }
        self.state.borrow_mut().looking = None;
        self.paint_all();
        search_pages_report(self.app, SearchResult::Failed, 0, 0);
        if (0..n).all(|i| pages.folded(i).is_some_and(|f| f.iter().all(|&c| c == ' ' as u32))) {
            notice(self.app, Some(tr("This document has no text to search (scanned pages?)").as_bytes()), false);
        }
    }

    fn found(&self, pages: &Pages, at: Place, wrapped: bool) {
        let result = if wrapped { SearchResult::Wrapped } else { SearchResult::Found };
        let (marked, len) = {
            let mut s = self.state.borrow_mut();
            s.looking = None;
            s.at = Some(at);
            s.reveal = Some(at);
            s.counting = (nav_style(self.app) == NavStyle::Emacs).then_some(result);
            (s.marked, s.needle.len())
        };
        if marked {
            self.paint_all();
        } else {
            self.app.preview.pdf_select_range(at, (at.0, at.1 + len));
        }
        if pages.text(at.0).is_some() {
            self.reveal(pages, at.0);
        } else {
            pages.ask_page(at.0);
        }
        search_pages_report(self.app, result, 0, 0);
        self.count(pages, true);
    }

    /// Scroll to the match found, its page loaded
    fn reveal(&self, pages: &Pages, page: usize) {
        let (at, len) = {
            let mut s = self.state.borrow_mut();
            (s.reveal.take_if(|at| at.0 == page), s.needle.len())
        };
        let (Some(at), Some(text)) = (at, pages.text(page)) else { return };
        let area = text.areas(at.1, at.1 + len).first().copied().unwrap_or_default();
        pages.show_area(page, area);
    }

    /// The Emacs [n/total], once the text of every page is there (ask: read
    /// those missing)
    fn count(&self, pages: &Pages, ask: bool) {
        let (Some(result), Some(at), needle) = ({
            let s = self.state.borrow();
            (s.counting, s.at, s.needle.clone())
        }) else {
            return;
        };
        let missing: Vec<usize> = (0..pages.count()).filter(|&i| pages.folded(i).is_none()).collect();
        if !missing.is_empty() {
            if ask {
                pages.ask_texts(&missing);
            }
            return;
        }
        self.state.borrow_mut().counting = None;
        let (mut index, mut total) = (0, 0);
        for page in 0..pages.count() {
            let found = pages.folded(page).map_or_else(Vec::new, |f| find_all(&f, &needle));
            if page == at.0 {
                index = total + found.iter().position(|&o| o == at.1).map_or(0, |i| i + 1);
            }
            total += found.len();
        }
        search_pages_report(self.app, result, index as i32, total as i32);
    }
}

impl Follower for Find {
    fn page_loaded(&self, page: usize) {
        if let Some(pages) = self.pages.upgrade() {
            self.paint(&pages, page);
            self.reveal(&pages, page);
        }
    }

    fn texts_loaded(&self, _texts: &[(usize, PageText)]) {
        self.look();
        if let Some(pages) = self.pages.upgrade() {
            self.count(&pages, false);
        }
    }
}

impl PagesSearch for Find {
    fn find(&self, term: &str, forward: bool, mark: bool) {
        let Some(pages) = self.pages.upgrade().filter(|p| p.count() > 0) else { return };
        let (first, last) = pages.shown();
        {
            let mut s = self.state.borrow_mut();
            // The same text: past the match; another one: the match may still do
            let past = usize::from(s.term == term);
            let (page, bound) = match (s.at, forward) {
                (Some((page, o)), true) => (page, o + past),
                (Some((page, o)), false) => (page, o + 1 - past),
                (None, true) => (first, 0),
                (None, false) => (last, usize::MAX),
            };
            s.term = term.to_string();
            s.needle = fold(term);
            s.marked = mark;
            s.reveal = None;
            s.counting = None;
            s.looking = Some(Looking { page, bound, forward, left: pages.count() + 1, wrapped: false });
        }
        self.look();
    }

    fn close(&self) {
        let (at, len) = {
            let mut s = self.state.borrow_mut();
            s.marked = false;
            s.looking = None;
            s.counting = None;
            (s.at, s.needle.len())
        };
        self.paint_all();
        if let Some(at) = at {
            self.app.preview.pdf_select_range(at, (at.0, at.1 + len));
        }
    }

    fn cancel(&self) {
        let mut s = self.state.borrow_mut();
        s.at = None;
        s.reveal = None;
    }
}
