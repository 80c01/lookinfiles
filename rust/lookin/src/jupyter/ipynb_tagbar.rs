//! The tagbar of a Jupyter notebook tab (see ipynb_tab_private.rs): the
//! headings of its Markdown cells (ipynb_outline.rs) beside the cells, in the
//! widget of the editor tagbar (outline_pane.rs) and with its width. It
//! follows the current cell, is read again after a pause in the changes, and
//! a click or Enter scrolls to the heading's cell and focuses it.

use crate::core::app_types::app_static;
use crate::code::code_outline_tree::CodeOutlineEntry;
use crate::gettext::tr;
use crate::glib::Gboolean;
use crate::jupyter::ipynb_outline::{ipynb_outline_headings, ipynb_outline_same};
use crate::jupyter::ipynb_tab_private::*;
use crate::widgets::focus_route;
use crate::widgets::outline_pane::{OutlinePane, OutlinePaneCallbacks};
use crate::widgets::panels::{nav_style, NAV_STYLE_NOTEPAD};
use gtk4::glib::{self, ControlFlow, SourceId};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};
use std::time::Duration;

type Widget = gtk4::ffi::GtkWidget;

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
    scroll_key: Cell<c_uint>, // ipynb_doc_cell_key() of the cell scrolled to
    stale: Cell<bool>,        // the notebook changed while the tagbar was hidden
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
        self.refresh_source.borrow().is_some() || self.cursor_source.borrow().is_some() || self.scroll_source.borrow().is_some()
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

fn tagbar_of(t: &IpynbTab) -> Option<Rc<IpynbTagbar>> {
    let weak = t.tagbar.borrow().clone();
    weak.and_then(|w| w.upgrade()).and_then(|tb| tb.downcast::<IpynbTagbar>().ok())
}

// --- Pane callbacks ---

/// The cell gone to at the top of the view, once laid out: the viewport
/// has scrolled it into view when it got the focus (only just in view, and
/// maybe still animating), which setting the value ends
fn on_scroll_idle(tb: &IpynbTagbar) {
    tb.scroll_source.take();
    let Some(t) = tb.tab() else { return };
    let index = t.doc.borrow().find_cell(tb.scroll_key.get());
    if index < 0 {
        return;
    }
    let (Some(view), Some(cells_box), Some(scroll)) = (t.views.at(index as usize), t.cells_box.opt(), t.scroll.opt()) else {
        return;
    };
    if let Some(top) = view.parent().and_then(|cell| cell.compute_point(&cells_box, &gtk4::graphene::Point::zero())) {
        scroll.vadjustment().set_value(top.y() as f64);
    }
}

/// Focus the heading's cell, then scroll it to the top of the view
fn go_to(tb: &IpynbTagbar, entry: &CodeOutlineEntry) {
    let line = entry.line;
    let Some(t) = tb.tab() else { return };
    if line < 0 || line as c_uint >= t.views.len() {
        return;
    }
    ipynb_tab_focus_cell(&t, line as c_uint);
    tb.scroll_key.set(t.doc.borrow().cell_key(line as c_uint));
    clear_source(&tb.scroll_source);
    let weak = t.weak();
    // Gone with the tagbar (its Drop)
    let id = glib::idle_add_local(move || {
        if let Some(tb) = weak.upgrade().and_then(|t| tagbar_of(&t)) {
            on_scroll_idle(&tb);
        }
        ControlFlow::Break
    });
    tb.scroll_source.replace(Some(id));
}

fn panel_action(tb: &IpynbTagbar, action: c_int) {
    if let (Some(t), Some(p)) = (tb.tab(), tb.pane()) {
        let list = p.list().upcast::<gtk4::Widget>();
        focus_route::panel_action(app_static(t.app()), Some(&list), action);
    }
}

/// The pane's callbacks on the tagbar (held weakly: the pane's widget owns both)
fn callbacks(tb: &Rc<IpynbTagbar>) -> OutlinePaneCallbacks {
    let tab = |w: &Weak<IpynbTagbar>| w.upgrade().and_then(|tb| tb.tab());
    let (w1, w2, w3, w4, w5, w6) = (Rc::downgrade(tb), Rc::downgrade(tb), Rc::downgrade(tb), Rc::downgrade(tb),
                                    Rc::downgrade(tb), Rc::downgrade(tb));
    OutlinePaneCallbacks {
        go_to: Some(Box::new(move |e| {
            if let Some(tb) = w1.upgrade() {
                go_to(&tb, e);
            }
        })),
        cursor_line: Some(Box::new(move || tab(&w2).map_or(-1, |t| t.current.get() as c_int))),
        escape: Some(Box::new(move || {
            if let Some(t) = tab(&w3) {
                ipynb_tab_focus_cell(&t, t.current.get());
            }
        })),
        close: Some(Box::new(move || {
            if let Some(t) = tab(&w4) {
                ipynb_tagbar_toggle(&t);
            }
        })),
        // The cells have no editing mode: the keys of the global mode
        nav_style: Some(Box::new(move || tab(&w5).map_or(NAV_STYLE_NOTEPAD, |t| nav_style(app_static(t.app()))))),
        panel_action: Some(Box::new(move |action| {
            if let Some(tb) = w6.upgrade() {
                panel_action(&tb, action);
            }
        })),
        sort_changed: None,
    }
}

// --- Headings and cursor ---

fn refresh_now(tb: &IpynbTagbar) {
    clear_source(&tb.refresh_source);
    let (Some(t), Some(pane)) = (tb.tab(), tb.pane()) else { return };
    tb.stale.set(false);
    let entries = ipynb_outline_headings(Some(&*t.doc.borrow()));
    // Outputs coming in change the notebook, not its headings
    if tb.entries.borrow().as_ref().is_some_and(|old| ipynb_outline_same(&entries, old) != 0) {
        return;
    }
    let entries = Rc::new(entries);
    tb.entries.replace(Some(entries.clone()));
    pane.set_entries(entries, true, None);
}

/// The notebook changed: the headings are read again after a pause
pub fn ipynb_tagbar_changed(t: &IpynbTab) {
    let Some(tb) = tagbar_of(t) else { return };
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
            refresh_now(&tb);
        }
        ControlFlow::Break
    });
    tb.refresh_source.replace(Some(id));
}

/// The current cell changed: its heading is selected after a pause
pub fn ipynb_tagbar_cursor_moved(t: &IpynbTab) {
    let Some(tb) = tagbar_of(t) else { return };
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

// --- Public ---

/// Put content (the scrolled cells) and the tagbar side by side; returns
/// the GtkPaned to add to the tab
pub fn ipynb_tagbar_wrap(t: &IpynbTab, content: &gtk4::Widget) -> gtk4::Widget {
    let tb = Rc::new(IpynbTagbar {
        tab: RefCell::new(t.weak()),
        pane: RefCell::new(None),
        paned: glib::WeakRef::new(),
        entries: RefCell::new(None),
        refresh_source: RefCell::new(None),
        cursor_source: RefCell::new(None),
        scroll_source: RefCell::new(None),
        scroll_key: Cell::new(0),
        stale: Cell::new(true),
    });
    let app = t.app();
    // SAFETY (the width closures): the application (step 6: still raw)
    // outlives its tabs
    let (pane, paned) = OutlinePane::new(content, move || unsafe { (*app).editor_tagbar_width.get() },
                                         move |w| unsafe { (*app).editor_tagbar_width.set(w) },
                                         &tr("Reading the headings…").to_string_lossy(), callbacks(&tb));
    tb.pane.replace(Some(pane));
    let paned = paned.upcast::<gtk4::Widget>();
    tb.paned.set(Some(&paned));
    let any: Rc<dyn std::any::Any> = tb.clone();
    t.tagbar.replace(Some(Rc::downgrade(&any)));
    crate::gtk_glue::set_rust_data(&paned, TAGBAR_KEY, tb);
    paned
}

/// Stop following the tab (it is closing)
pub fn ipynb_tagbar_release(t: &IpynbTab) {
    let Some(tb) = tagbar_of(t) else { return };
    tb.clear_sources();
    if let Some(p) = tb.pane() {
        p.detach();
    }
    tb.tab.replace(Weak::new());
    t.tagbar.replace(None);
}

/// Show or hide the tagbar (focus unchanged)
pub fn ipynb_tagbar_set_shown(t: &IpynbTab, shown: Gboolean) {
    let Some(tb) = tagbar_of(t) else { return };
    let Some(p) = tb.pane() else { return };
    let on = shown != 0;
    if on == tb.shown() {
        return;
    }
    p.set_shown(on);
    if on && (tb.entries.borrow().is_none() || tb.stale.get()) {
        refresh_now(&tb);
    }
    if on {
        p.follow_cursor();
    }
}

/// Whether the tagbar is shown
pub fn ipynb_tagbar_shown(t: &IpynbTab) -> Gboolean {
    tagbar_of(t).is_some_and(|tb| tb.shown()) as Gboolean
}

/// Show the tagbar, the focus in it, or hide it, the focus back in the
/// current cell (this tab only, not saved)
pub fn ipynb_tagbar_toggle(t: &IpynbTab) {
    let Some(tb) = tagbar_of(t) else { return };
    let show = !tb.shown();
    ipynb_tagbar_set_shown(t, show as Gboolean);
    if show {
        if let Some(p) = tagbar_of(t).and_then(|tb| tb.pane()) {
            p.focus();
        }
    } else {
        ipynb_tab_focus_cell(t, t.current.get());
    }
}

/// The tagbar's list while shown, else NULL (held by the pane)
pub fn ipynb_tagbar_list(t: &IpynbTab) -> *mut Widget {
    match tagbar_of(t).filter(|tb| tb.shown()).and_then(|tb| tb.pane()) {
        // held by the pane
        Some(p) => p.list().upcast_ref::<gtk4::Widget>().as_ptr(),
        None => null_mut(),
    }
}

/// Whether the focus is in the tagbar (its list or search bar)
pub fn ipynb_tagbar_has_focus(t: &IpynbTab) -> Gboolean {
    let Some(tb) = tagbar_of(t).filter(|tb| tb.shown()) else { return 0 };
    let Some(paned) = tb.paned.upgrade().and_downcast::<gtk4::Paned>() else { return 0 };
    let Some(panel) = paned.end_child() else { return 0 };
    let focus = panel.root().and_then(|root| root.focus());
    focus.is_some_and(|f| f.is_ancestor(&panel)) as Gboolean
}

/// Whether a timer of the tagbar (t->tagbar, upgraded) is pending (tests)
pub fn ipynb_tagbar_timers(tagbar: &dyn std::any::Any) -> bool {
    tagbar.downcast_ref::<IpynbTagbar>().is_some_and(IpynbTagbar::timers)
}
