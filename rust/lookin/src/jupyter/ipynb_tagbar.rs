//! The tagbar of a Jupyter notebook tab (see ipynb_tab_private.rs): the
//! headings of its Markdown cells (ipynb_outline.rs) beside the cells, in the
//! widget of the editor tagbar (outline_pane.rs) and with its width. It
//! follows the current cell, is read again after a pause in the changes, and
//! a click or Enter scrolls to the heading's cell and focuses it.

#![forbid(unsafe_code)]

use crate::code::code_outline_tree::CodeOutlineEntry;
use crate::core::nav_keys::NavAction;
use crate::core::nav_keys::NavStyle;
use crate::gettext::tr;
use crate::jupyter::ipynb_outline::{ipynb_outline_headings, ipynb_outline_same};
use crate::jupyter::ipynb_tab_private::*;
use crate::widgets::focus_route;
use crate::widgets::outline_pane::{OutlinePane, OutlinePaneCallbacks};
use crate::widgets::panels::nav_style;
use gtk4::glib::{self, ControlFlow, SourceId};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

const REFRESH_DELAY_MS: u64 = 600; // pause in the changes before the headings are read again
const CURSOR_DELAY_MS: u64 = 80; // moves to another cell are followed after this pause
const TAGBAR_KEY: &str = "ipynb-tagbar";

/// The tagbar of a tab, owned by its GtkPaned (the tab holds it weakly)
struct IpynbTagbar {
    tab: RefCell<Weak<IpynbTab>>, // empty once released
    pane: RefCell<Option<OutlinePane>>,
    paned: glib::WeakRef<gtk4::Widget>, // the pane's widget: the pane lives as long as it
    entries: RefCell<Option<Rc<Vec<CodeOutlineEntry>>>>, // the headings shown
    refresh_source: RefCell<Option<SourceId>>,
    cursor_source: RefCell<Option<SourceId>>,
    scroll_source: RefCell<Option<SourceId>>,
    scroll_key: Cell<u32>, // ipynb_doc_cell_key() of the cell scrolled to
    stale: Cell<bool>,     // the notebook changed while the tagbar was hidden
}

impl IpynbTagbar {
    fn tab(&self) -> Option<Rc<IpynbTab>> {
        self.tab.borrow().upgrade()
    }

    /// The outline pane, while its widget lives
    fn pane(&self) -> Option<OutlinePane> {
        self.paned.upgrade().and_then(|_| self.pane.borrow().clone())
    }

    fn shown(&self) -> bool {
        self.pane().is_some_and(|p| p.shown())
    }

    fn clear_sources(&self) {
        for source in [&self.refresh_source, &self.cursor_source, &self.scroll_source] {
            clear_source(source);
        }
    }

    fn timers(&self) -> bool {
        self.refresh_source.borrow().is_some()
            || self.cursor_source.borrow().is_some()
            || self.scroll_source.borrow().is_some()
    }
}

impl Drop for IpynbTagbar {
    fn drop(&mut self) {
        self.clear_sources();
    }
}

fn clear_source(source: &RefCell<Option<SourceId>>) {
    let id = source.take();
    if let Some(id) = id {
        id.remove();
    }
}

impl IpynbTab {
    fn tagbar(&self) -> Option<Rc<IpynbTagbar>> {
        let weak = self.tagbar.borrow().clone();
        weak.and_then(|w| w.upgrade()).and_then(|tb| tb.downcast::<IpynbTagbar>().ok())
    }
}

// --- Pane callbacks ---

impl IpynbTagbar {
    /// The cell gone to at the top of the view, once laid out: the viewport
    /// has scrolled it into view when it got the focus (only just in view, and
    /// maybe still animating), which setting the value ends
    fn on_scroll_idle(&self) {
        self.scroll_source.take();
        let Some(t) = self.tab() else { return };
        let Some(index) = t.doc.borrow().find_cell(self.scroll_key.get()) else {
            return;
        };
        let (Some(view), Some(cells_box), Some(scroll)) =
            (t.views.at(index as usize), t.cells_box.opt(), t.scroll.opt())
        else {
            return;
        };
        if let Some(top) = view.parent().and_then(|cell| cell.compute_point(&cells_box, &gtk4::graphene::Point::zero()))
        {
            scroll.vadjustment().set_value(top.y() as f64);
        }
    }

    /// Focus the heading's cell, then scroll it to the top of the view
    fn go_to(&self, entry: &CodeOutlineEntry) {
        let line = entry.line;
        let Some(t) = self.tab() else { return };
        if line < 0 || line as u32 >= t.views.len() {
            return;
        }
        t.focus_cell(line as u32);
        self.scroll_key.set(t.doc.borrow().cell_key(line as u32));
        clear_source(&self.scroll_source);
        let weak = t.weak();
        // Gone with the tagbar (its Drop)
        let id = glib::idle_add_local(move || {
            if let Some(tb) = weak.upgrade().and_then(|t| t.tagbar()) {
                tb.on_scroll_idle();
            }
            ControlFlow::Break
        });
        self.scroll_source.replace(Some(id));
    }

    fn panel_action(&self, action: NavAction) {
        if let (Some(t), Some(p)) = (self.tab(), self.pane()) {
            let list = p.list().upcast::<gtk4::Widget>();
            focus_route::panel_action(t.app(), Some(&list), action);
        }
    }

    /// The pane's callbacks on the tagbar (held weakly: the pane's widget owns both)
    fn callbacks(self: &Rc<Self>) -> OutlinePaneCallbacks {
        let tab = |w: &Weak<IpynbTagbar>| w.upgrade().and_then(|tb| tb.tab());
        let (w1, w2, w3, w4, w5, w6) = (
            Rc::downgrade(self),
            Rc::downgrade(self),
            Rc::downgrade(self),
            Rc::downgrade(self),
            Rc::downgrade(self),
            Rc::downgrade(self),
        );
        OutlinePaneCallbacks {
            go_to: Some(Box::new(move |e| {
                if let Some(tb) = w1.upgrade() {
                    tb.go_to(e);
                }
            })),
            cursor_line: Some(Box::new(move || tab(&w2).map_or(-1, |t| t.current.get() as i32))),
            escape: Some(Box::new(move || {
                if let Some(t) = tab(&w3) {
                    t.focus_cell(t.current.get());
                }
            })),
            close: Some(Box::new(move || {
                if let Some(t) = tab(&w4) {
                    t.toggle_tagbar();
                }
            })),
            // The cells have no editing mode: the keys of the global mode
            nav_style: Some(Box::new(move || tab(&w5).map_or(NavStyle::Notepad, |t| nav_style(t.app())))),
            panel_action: Some(Box::new(move |action| {
                if let Some(tb) = w6.upgrade() {
                    tb.panel_action(action);
                }
            })),
            sort_changed: None,
        }
    }
}

// --- Headings and cursor ---

impl IpynbTagbar {
    fn refresh_now(&self) {
        clear_source(&self.refresh_source);
        let (Some(t), Some(pane)) = (self.tab(), self.pane()) else { return };
        self.stale.set(false);
        let entries = ipynb_outline_headings(Some(&*t.doc.borrow()));
        // Outputs coming in change the notebook, not its headings
        if self.entries.borrow().as_ref().is_some_and(|old| ipynb_outline_same(&entries, old)) {
            return;
        }
        let entries = Rc::new(entries);
        self.entries.replace(Some(entries.clone()));
        pane.set_entries(entries, true, None);
    }
}

impl IpynbTab {
    /// The notebook changed: the headings are read again after a pause
    pub fn tagbar_changed(&self) {
        let Some(tb) = self.tagbar() else { return };
        if !tb.shown() {
            tb.stale.set(true);
            return;
        }
        clear_source(&tb.refresh_source);
        let weak = Rc::downgrade(&tb);
        // Gone with the tagbar (its Drop)
        let id = glib::timeout_add_local(Duration::from_millis(REFRESH_DELAY_MS), move || {
            if let Some(tb) = weak.upgrade() {
                tb.refresh_source.take();
                tb.refresh_now();
            }
            ControlFlow::Break
        });
        tb.refresh_source.replace(Some(id));
    }

    /// The current cell changed: its heading is selected after a pause
    pub fn tagbar_cursor_moved(&self) {
        let Some(tb) = self.tagbar() else { return };
        if !tb.shown() || tb.cursor_source.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(&tb);
        // Gone with the tagbar (its Drop)
        let id = glib::timeout_add_local(Duration::from_millis(CURSOR_DELAY_MS), move || {
            if let Some(tb) = weak.upgrade() {
                tb.cursor_source.take();
                if let (Some(_), Some(p)) = (tb.tab(), tb.pane()) {
                    if !p.has_focus() {
                        p.follow_cursor();
                    }
                }
            }
            ControlFlow::Break
        });
        tb.cursor_source.replace(Some(id));
    }
}

// --- Public ---

impl IpynbTab {
    /// Put content (the scrolled cells) and the tagbar side by side; returns
    /// the GtkPaned to add to the tab
    pub fn wrap_tagbar(&self, content: &gtk4::Widget) -> gtk4::Widget {
        let tb = Rc::new(IpynbTagbar {
            tab: RefCell::new(self.weak()),
            pane: RefCell::new(None),
            paned: glib::WeakRef::new(),
            entries: RefCell::new(None),
            refresh_source: RefCell::new(None),
            cursor_source: RefCell::new(None),
            scroll_source: RefCell::new(None),
            scroll_key: Cell::new(0),
            stale: Cell::new(true),
        });
        let app = self.app();
        let (pane, paned) = OutlinePane::new(
            content,
            move || app.editors.tagbar_width.get(),
            move |w| app.editors.tagbar_width.set(w),
            &tr("Reading the headings…"),
            tb.callbacks(),
        );
        tb.pane.replace(Some(pane));
        let paned = paned.upcast::<gtk4::Widget>();
        tb.paned.set(Some(&paned));
        let any: Rc<dyn std::any::Any> = tb.clone();
        self.tagbar.replace(Some(Rc::downgrade(&any)));
        crate::gtk_glue::set_rust_data(&paned, TAGBAR_KEY, tb);
        paned
    }

    /// Stop following the tab (it is closing)
    pub fn release_tagbar(&self) {
        let Some(tb) = self.tagbar() else { return };
        tb.clear_sources();
        if let Some(p) = tb.pane() {
            p.detach();
        }
        tb.tab.replace(Weak::new());
        self.tagbar.replace(None);
    }

    /// Show or hide the tagbar (focus unchanged)
    pub fn set_tagbar_shown(&self, shown: bool) {
        let Some(tb) = self.tagbar() else { return };
        let Some(p) = tb.pane() else { return };
        let on = shown;
        if on == tb.shown() {
            return;
        }
        p.set_shown(on);
        if on && (tb.entries.borrow().is_none() || tb.stale.get()) {
            tb.refresh_now();
        }
        if on {
            p.follow_cursor();
        }
    }

    /// Whether the tagbar is shown
    pub fn tagbar_shown(&self) -> bool {
        self.tagbar().is_some_and(|tb| tb.shown())
    }

    /// Show the tagbar, the focus in it, or hide it, the focus back in the
    /// current cell (this tab only, not saved)
    pub fn toggle_tagbar(&self) {
        let Some(tb) = self.tagbar() else { return };
        let show = !tb.shown();
        self.set_tagbar_shown(show);
        if show {
            if let Some(p) = self.tagbar().and_then(|tb| tb.pane()) {
                p.focus();
            }
        } else {
            self.focus_cell(self.current.get());
        }
    }

    /// The tagbar's list, when the tagbar is shown
    pub fn tagbar_list(&self) -> Option<gtk4::Widget> {
        let pane = self.tagbar().filter(|tb| tb.shown()).and_then(|tb| tb.pane())?;
        Some(pane.list().clone().upcast())
    }

    /// Whether the focus is in the tagbar (its list or search bar)
    pub fn tagbar_has_focus(&self) -> bool {
        let Some(tb) = self.tagbar().filter(|tb| tb.shown()) else { return false };
        let Some(paned) = tb.paned.upgrade().and_downcast::<gtk4::Paned>() else { return false };
        let Some(panel) = paned.end_child() else { return false };
        let focus = panel.root().and_then(|root| root.focus());
        focus.is_some_and(|f| f.is_ancestor(&panel))
    }
}

/// Whether a timer of the tagbar (t->tagbar, upgraded) is pending (tests)
pub fn ipynb_tagbar_timers(tagbar: &dyn std::any::Any) -> bool {
    tagbar.downcast_ref::<IpynbTagbar>().is_some_and(IpynbTagbar::timers)
}
