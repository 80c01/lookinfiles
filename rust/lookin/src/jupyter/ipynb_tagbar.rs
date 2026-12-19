//! The tagbar of a Jupyter notebook tab (see ipynb_tab_private.rs): the
//! headings of its Markdown cells (ipynb_outline.rs) beside the cells, in the
//! widget of the editor tagbar (outline_pane.rs) and with its width. It
//! follows the current cell, is read again after a pause in the changes, and
//! a click or Enter scrolls to the heading's cell and focuses it.

use crate::code::code_outline_tree::CodeOutlineEntry;
use crate::gettext::tr_static;
use crate::glib::Gboolean;
use crate::jupyter::ipynb_outline::{ipynb_outline_headings, ipynb_outline_same};
use crate::jupyter::ipynb_tab_private::*;
use crate::widgets::focus_route::focus_route_panel_action;
use crate::widgets::outline_pane::*;
use crate::widgets::panels::{app_nav_style, NAV_STYLE_NOTEPAD};
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::glib::{self, ControlFlow, SourceId};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint, c_void};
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
    pane: Cell<*mut Pane>,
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
    fn pane(&self) -> Option<*mut Pane> {
        self.paned.upgrade().map(|_| self.pane.get()).filter(|p| !p.is_null())
    }

    fn shown(&self) -> bool {
        // SAFETY: a live pane (its widget alive)
        self.pane().is_some_and(|p| unsafe { outline_pane_shown(p) != 0 })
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

/// The tagbar of a pane callback's data
///
/// # Safety
/// `data` is the tagbar given to outline_pane_new(), alive while its pane is
/// (the pane's widget owns it).
unsafe fn tb_of<'a>(data: *mut c_void) -> &'a IpynbTagbar {
    &*(data as *const IpynbTagbar)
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
unsafe extern "C" fn go_to(data: *mut c_void, entry: *const CodeOutlineEntry) {
    let tb = tb_of(data);
    let line = (*entry).line;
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

unsafe extern "C" fn cursor_line(data: *mut c_void) -> c_int {
    tb_of(data).tab().map_or(-1, |t| t.current.get() as c_int)
}

unsafe extern "C" fn escape(data: *mut c_void) {
    if let Some(t) = tb_of(data).tab() {
        ipynb_tab_focus_cell(&t, t.current.get());
    }
}

unsafe extern "C" fn close_tagbar(data: *mut c_void) {
    if let Some(t) = tb_of(data).tab() {
        ipynb_tagbar_toggle(&t);
    }
}

/// The cells have no editing mode: the keys of the global mode
unsafe extern "C" fn nav_style(data: *mut c_void) -> c_int {
    tb_of(data).tab().map_or(NAV_STYLE_NOTEPAD, |t| app_nav_style(t.app()))
}

unsafe extern "C" fn panel_action(data: *mut c_void, action: c_int) {
    let tb = tb_of(data);
    if let (Some(t), Some(p)) = (tb.tab(), tb.pane()) {
        focus_route_panel_action(t.app(), outline_pane_list(p), action);
    }
}

static CALLBACKS: OutlinePaneCallbacks = OutlinePaneCallbacks {
    go_to: Some(go_to),
    cursor_line: Some(cursor_line),
    escape: Some(escape),
    close: Some(close_tagbar),
    nav_style: Some(nav_style),
    panel_action: Some(panel_action),
    sort_changed: None,
};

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
    // SAFETY: a live pane
    unsafe { outline_pane_set_entries(pane, entries, 1, std::ptr::null()) };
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
                // SAFETY: a live pane
                unsafe {
                    if outline_pane_has_focus(p) == 0 {
                        outline_pane_follow_cursor(p);
                    }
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
        pane: Cell::new(null_mut()),
        paned: glib::WeakRef::new(),
        entries: RefCell::new(None),
        refresh_source: RefCell::new(None),
        cursor_source: RefCell::new(None),
        scroll_source: RefCell::new(None),
        scroll_key: Cell::new(0),
        stale: Cell::new(true),
    });
    // SAFETY: a live widget; the application's width (step 6: still raw),
    // alive as long as the pane; the tagbar handed as the callbacks' data
    // lives as long as the pane's widget (which owns it, below); the
    // GtkPaned returned (floating) owned from here
    let paned: gtk4::Widget = unsafe {
        let pane = outline_pane_new(content.to_glib_none().0, &mut (*t.app()).editor_tagbar_width,
                                    tr_static("Reading the headings…"), &CALLBACKS, Rc::as_ptr(&tb).cast_mut().cast());
        tb.pane.set(pane);
        from_glib_none(outline_pane_widget(pane))
    };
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
        // SAFETY: a live pane
        unsafe { outline_pane_detach(p) };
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
    // SAFETY: a live pane
    unsafe { outline_pane_set_shown(p, shown) };
    if on && (tb.entries.borrow().is_none() || tb.stale.get()) {
        refresh_now(&tb);
    }
    if on {
        // SAFETY: a live pane
        unsafe { outline_pane_follow_cursor(p) };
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
            // SAFETY: a live pane
            unsafe { outline_pane_focus(p) };
        }
    } else {
        ipynb_tab_focus_cell(t, t.current.get());
    }
}

/// The tagbar's list while shown, else NULL (held by the pane)
pub fn ipynb_tagbar_list(t: &IpynbTab) -> *mut Widget {
    match tagbar_of(t).filter(|tb| tb.shown()).and_then(|tb| tb.pane()) {
        // SAFETY: a live pane
        Some(p) => unsafe { outline_pane_list(p) },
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
