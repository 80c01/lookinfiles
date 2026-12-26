//! Text selected on the pages of the PDF preview (preview/pdf_select.rs):
//! dragging selects, over several pages too, a double click takes a word, a
//! triple click a line, Shift+click extends; Ctrl+C or y copies. The text of
//! pages not loaded is read when it is copied.

#![forbid(unsafe_code)]

use crate::core::app_events::notice;
use crate::core::app_types::{App, Preview};
use crate::gettext::tr;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::preview::pdf_pages::{Follower, Pages};
use crate::preview::pdf_text::PageText;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

/// A page, and a place between two of its characters
pub type Place = (usize, usize);

/// Steps of the scroll while the pointer is dragged out of the view
const AUTOSCROLL_STEP: Duration = Duration::from_millis(30);
const ATTACHED_KEY: &str = "pdf-select-attached";

/// A copy waiting for the text of its pages
struct Copying {
    from: Place,
    to: Place,
    primary: bool,
    texts: BTreeMap<usize, String>,
}

pub(crate) struct Select {
    pages: Weak<Pages>,
    anchor: Cell<Place>,
    head: Cell<Place>,
    /// The button went down on a page and drags its selection
    dragging: Cell<bool>,
    /// The pointer, in the view
    pointer: Cell<(f64, f64)>,
    autoscroll: RefCell<Option<glib::SourceId>>,
    copying: RefCell<Option<Copying>>,
}

#[derive(Default)]
struct Slot(RefCell<Weak<Select>>);

impl Preview {
    /// The selection of the pages shown
    fn pdf_select(&self) -> Option<Rc<Select>> {
        self.ext.get::<Slot>().and_then(|s| s.0.borrow().upgrade())
    }
}

impl Drop for Select {
    fn drop(&mut self) {
        if let Some(id) = self.autoscroll.take() {
            id.remove();
        }
    }
}

impl Select {
    /// The selection in order, None when it is empty
    fn range(&self) -> Option<(Place, Place)> {
        let (a, b) = (self.anchor.get(), self.head.get());
        (a != b).then(|| (a.min(b), a.max(b)))
    }

    fn set(&self, anchor: Place, head: Place) {
        if (anchor, head) == (self.anchor.get(), self.head.get()) {
            return;
        }
        self.anchor.set(anchor);
        self.head.set(head);
        if let Some(pages) = self.pages.upgrade() {
            for page in pages.loaded() {
                self.paint(&pages, page);
            }
        }
    }

    /// Paint what is selected of a page
    fn paint(&self, pages: &Pages, page: usize) {
        let (Some(picture), Some(text)) = (pages.page(page), pages.text(page)) else { return };
        let mut marks = picture.marks();
        marks.selected = match self.range().and_then(|r| part_of(r, page)) {
            Some((start, end)) => text.areas(start, end),
            None => Vec::new(),
        };
        picture.set_marks(marks);
    }

    /// The place in the text nearest to a point of the view, None when the
    /// page there is not loaded
    fn place_at(&self, x: f64, y: f64) -> Option<Place> {
        let pages = self.pages.upgrade()?;
        let (bx, by) = pages.view()?.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
        let page = pages.page_at_height(by);
        let (px, py) = pages.to_page(page, bx, by)?;
        Some((page, pages.text(page)?.caret(px as f32, py as f32)))
    }

    /// The button went down at a point of the view: true when it is on a page
    fn press(&self, n_press: i32, x: f64, y: f64, extend: bool) -> bool {
        self.dragging.set(false);
        let Some(pages) = self.pages.upgrade() else { return false };
        let Some(view) = pages.view() else { return false };
        let (bx, by) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
        let hit =
            pages.page_at(bx, by).and_then(|(page, px, py)| Some((page, px as f32, py as f32, pages.text(page)?)));
        let Some((page, px, py, text)) = hit else {
            self.set((0, 0), (0, 0));
            return false;
        };
        let place = (page, text.caret(px, py));
        match n_press {
            2 => {
                let (start, end) = text.word(px, py);
                self.set((page, start), (page, end));
            }
            n if n > 2 => {
                let (start, end) = text.line(px, py);
                self.set((page, start), (page, end));
            }
            _ => {
                self.set(if extend { self.anchor.get() } else { place }, place);
                self.dragging.set(true);
            }
        }
        true
    }

    fn drag_to(self: &Rc<Self>, x: f64, y: f64) {
        if !self.dragging.get() {
            return;
        }
        self.pointer.set((x, y));
        if let Some(place) = self.place_at(x, y) {
            self.set(self.anchor.get(), place);
        }
        if self.pull() != 0.0 && self.autoscroll.borrow().is_none() {
            let weak = Rc::downgrade(self);
            let id = glib::timeout_add_local(AUTOSCROLL_STEP, move || match weak.upgrade() {
                Some(s) => s.autoscroll_step(),
                None => glib::ControlFlow::Break,
            });
            self.autoscroll.replace(Some(id));
        }
    }

    /// How far the pointer is above (< 0) or below the view
    fn pull(&self) -> f64 {
        let height = self.pages.upgrade().and_then(|p| p.view()).map_or(0.0, |v| v.height() as f64);
        let y = self.pointer.get().1;
        if y < 0.0 {
            y
        } else {
            (y - height).max(0.0)
        }
    }

    fn autoscroll_step(&self) -> glib::ControlFlow {
        let vadj = self.pages.upgrade().and_then(|p| p.view()).and_then(|v| v.vadjustment());
        let pull = self.pull();
        let Some(vadj) = vadj.filter(|_| self.dragging.get() && pull != 0.0) else {
            self.autoscroll.replace(None);
            return glib::ControlFlow::Break;
        };
        vadj.set_value(vadj.value() + pull.clamp(-80.0, 80.0));
        let (x, y) = self.pointer.get();
        if let Some(place) = self.place_at(x, y) {
            self.set(self.anchor.get(), place);
        }
        glib::ControlFlow::Continue
    }

    fn release(&self) {
        if self.dragging.replace(false) || self.range().is_some() {
            self.copy(true);
        }
    }

    /// Copy the selection (primary: for the middle click); false without one
    fn copy(&self, primary: bool) -> bool {
        let (Some((from, to)), Some(pages)) = (self.range(), self.pages.upgrade()) else { return false };
        let mut texts = BTreeMap::new();
        let mut missing = Vec::new();
        for page in from.0..=to.0 {
            match pages.text(page) {
                Some(text) => {
                    texts.insert(page, text.part_text((from, to), page));
                }
                None => missing.push(page),
            }
        }
        self.copying.replace(Some(Copying { from, to, primary, texts }));
        if missing.is_empty() {
            self.finish_copy();
        } else {
            pages.ask_texts(&missing);
        }
        true
    }

    /// Every text of the copy is there: to the clipboard
    fn finish_copy(&self) {
        let done = self.copying.borrow().as_ref().is_some_and(|c| c.texts.len() == c.to.0 - c.from.0 + 1);
        let Some(copy) = self.copying.borrow_mut().take_if(|_| done) else { return };
        let Some(view) = self.pages.upgrade().and_then(|p| p.view()) else { return };
        let text = copy.texts.into_values().collect::<Vec<_>>().join("\n");
        let clipboard = if copy.primary { view.primary_clipboard() } else { view.clipboard() };
        clipboard.set_text(&text);
    }
}

/// The part of a page in a selection
fn part_of((from, to): (Place, Place), page: usize) -> Option<(usize, usize)> {
    if page < from.0 || page > to.0 {
        return None;
    }
    Some((if page == from.0 { from.1 } else { 0 }, if page == to.0 { to.1 } else { usize::MAX }))
}

impl PageText {
    fn part_text(&self, range: (Place, Place), page: usize) -> String {
        part_of(range, page).map(|(start, end)| self.text(start, end)).unwrap_or_default()
    }
}

impl Follower for Select {
    fn page_loaded(&self, page: usize) {
        if let Some(pages) = self.pages.upgrade() {
            self.paint(&pages, page);
        }
    }

    fn texts_loaded(&self, texts: &[(usize, PageText)]) {
        if let Some(c) = self.copying.borrow_mut().as_mut() {
            for (page, text) in texts {
                if (c.from.0..=c.to.0).contains(page) {
                    c.texts.insert(*page, text.part_text((c.from, c.to), *page));
                }
            }
        }
        self.finish_copy();
    }
}

/// Follow the pages just shown, with a selection kept from the same document
pub(crate) fn select_attach(pages: &Rc<Pages>, kept: Option<(Place, Place)>) {
    let s = Rc::new(Select {
        pages: Rc::downgrade(pages),
        anchor: Cell::new((0, 0)),
        head: Cell::new((0, 0)),
        dragging: Cell::new(false),
        pointer: Cell::new((0.0, 0.0)),
        autoscroll: RefCell::new(None),
        copying: RefCell::new(None),
    });
    pages.app.preview.ext.get_or_init::<Slot>().0.replace(Rc::downgrade(&s));
    pages.follow(s.clone());
    if let Some((from, to)) = kept {
        s.set(from, to);
    }
    if let Some(view) = pages.view() {
        pages.app.preview.pdf_select_attach(&view);
    }
}

impl Preview {
    /// The mouse and the copy key of the view, once
    fn pdf_select_attach(&'static self, view: &gtk4::TextView) {
        if rust_data::<_, ()>(view, ATTACHED_KEY).is_some() {
            return;
        }
        set_rust_data(view, ATTACHED_KEY, Rc::new(()));

        let click = gtk4::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        click.connect_pressed(move |click, n_press, x, y| {
            let mods = click.current_event_state();
            let Some(s) = self.pdf_select().filter(|_| self.pdf_pages().is_some()) else { return };
            // Ctrl+click: the LaTeX source (latex_sync.rs)
            if mods.contains(gdk::ModifierType::CONTROL_MASK) {
                return;
            }
            if s.press(n_press, x, y, mods.contains(gdk::ModifierType::SHIFT_MASK)) {
                if let Some(view) = click.widget() {
                    view.grab_focus();
                }
                click.set_state(gtk4::EventSequenceState::Claimed);
            }
        });
        let drag = gtk4::GestureDrag::new();
        drag.set_button(gdk::BUTTON_PRIMARY);
        drag.set_propagation_phase(gtk4::PropagationPhase::Capture);
        drag.connect_drag_update(move |drag, dx, dy| {
            if let (Some(s), Some((x, y))) = (self.pdf_select(), drag.start_point()) {
                s.drag_to(x + dx, y + dy);
            }
        });
        drag.connect_drag_end(move |_, _, _| {
            if let Some(s) = self.pdf_select() {
                s.release();
            }
        });
        view.add_controller(click.clone());
        view.add_controller(drag.clone());
        drag.group_with(&click);

        // Ctrl+C, Ctrl+Insert: the text of the pages rather than the view's
        view.connect_copy_clipboard(move |view| {
            if self.pdf_select().is_some_and(|s| s.copy(false)) {
                view.stop_signal_emission_by_name("copy-clipboard");
            }
        });
    }

    /// The selection of the pages shown, in order
    pub fn pdf_selection(&self) -> Option<(Place, Place)> {
        self.pdf_select().and_then(|s| s.range())
    }

    /// Select from a place to another of the pages shown
    pub fn pdf_select_range(&self, from: Place, to: Place) {
        if let Some(s) = self.pdf_select() {
            s.set(from, to);
        }
    }
}

/// Copy the selected text, and say so; false without a selection
pub(crate) fn copy_selection(app: App) -> bool {
    let copied = app.preview.pdf_select().is_some_and(|s| s.copy(false));
    if copied {
        notice(app, Some(tr("Copied the selected text").as_bytes()), false);
    }
    copied
}
