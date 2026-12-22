//! The tagbar of the preview (preview/preview_tagbar.rs, docs/previews.md):
//! the headings of the rendered preview (Markdown, HTML, Org, documents),
//! or the symbols of source code (preview_symbols.rs), beside the text, read
//! from the heading tags of the buffer (code_outline_heading_tag_level()),
//! so every format that tags its headings has one without a branch of its
//! own; a format whose headings are not in the text (PDF bookmarks) hands
//! them over with preview_tagbar_set_outline(). It follows the scrolling
//! and a click or Enter scrolls to the heading. Shown in previews with
//! headings when turned on; each workspace keeps its own choice, a new one
//! follows the preference (settings.ini: [Preview] tagbar).

use crate::code::code_outline_tree::{code_outline_heading_tag_level, code_outline_sort, CodeOutlineEntry};
use crate::core::app_events::{app_emit, APP_EVENT_LAYOUT_CHANGED};
use crate::core::app_types::{App, app_static, AppData};
use crate::core::settings_store::{settings_store_load, settings_store_path, settings_store_save};
use crate::explorer::nav_keys::NAV_PREFIX_NONE;
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::gtk_glue::{borrow_c, set_rust_data, to_c};
use crate::widgets::focus_route;
use crate::widgets::outline_pane::{OutlinePane, OutlinePaneCallbacks};
use crate::widgets::panels::app_nav_style;
use gtk4::gdk::ffi::{GDK_ALT_MASK, GDK_CONTROL_MASK, GDK_SHIFT_MASK, GDK_SUPER_MASK};
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::{c_int, c_uint};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};
use std::time::Duration;

/// After the last change of the buffer (a render)
const REFRESH_DELAY_MS: u64 = 120;
/// Scrolling is followed after this pause
const SCROLL_DELAY_MS: u64 = 80;

/// GDK keys and modifiers
const KEY_SHIFT_L: c_uint = 0xffe1;
const KEY_HYPER_R: c_uint = 0xffee;
const KEY_K_UPPER: c_uint = 0x04b;
const KEY_O_UPPER: c_uint = 0x04f;
const KEY_K: c_uint = gtk4::gdk::ffi::GDK_KEY_k as c_uint;
const KEY_O: c_uint = gtk4::gdk::ffi::GDK_KEY_o as c_uint;

const TAGBAR_KEY: &str = "preview-tagbar";

/// A source run once: its id while pending
type Source = RefCell<Option<glib::SourceId>>;

fn clear_source(source: &Source) {
    if let Some(id) = source.take() {
        id.remove();
    }
}

/// An object followed weakly, with this tagbar's handler on it
struct Watched<O: IsA<glib::Object>> {
    object: glib::WeakRef<O>,
    handler: Option<glib::SignalHandlerId>,
}

impl<O: IsA<glib::Object>> Watched<O> {
    fn release(&mut self) {
        if let (Some(o), Some(id)) = (self.object.upgrade(), self.handler.take()) {
            o.disconnect(id);
        }
    }
}

pub struct PreviewTagbar {
    app: App,
    view: glib::WeakRef<gtk4::TextView>,
    buffer: RefCell<Option<Watched<gtk4::TextBuffer>>>,
    vadj: RefCell<Option<Watched<gtk4::Adjustment>>>,
    pane: OnceCell<OutlinePane>, // set right after the tagbar is made
    /// preview_tagbar_set_outline()
    outline_owner: RefCell<Option<gio::Cancellable>>,
    outline: RefCell<Option<Rc<Vec<CodeOutlineEntry>>>>,
    refresh_source: Source,
    scroll_source: Source,
    /// Line of the entry gone to, -1
    jump_line: Cell<c_int>,
    /// The preview it was in
    jump_owner: RefCell<Option<gio::Cancellable>>,
    /// Ctrl+K pressed: Ctrl+O comes next
    chord_k: Cell<bool>,
    /// Shown in the current workspace (when there are entries)
    wanted: Cell<bool>,
    me: Weak<PreviewTagbar>,
}

impl Drop for PreviewTagbar {
    fn drop(&mut self) {
        if let Some(pane) = self.pane.get() {
            pane.detach();
        }
        // The text view and its buffer may go first (the wrap destroyed
        // with them)
        if let Some(mut b) = self.buffer.take() {
            b.release();
        }
        if let Some(mut v) = self.vadj.take() {
            v.release();
        }
        clear_source(&self.refresh_source);
        clear_source(&self.scroll_source);
        // (the application's weak reference fails from now on)
    }
}

/// The tagbar of the application (kept by the preview)
#[derive(Default)]
struct TagbarRef(Weak<PreviewTagbar>);

/// The tagbar of app, if any (app NULL: none)
fn state(app: App) -> Option<Rc<PreviewTagbar>> {
    app.ext.with(|t: &TagbarRef| t.0.upgrade())
}

/// TRUE if app has a tagbar (preview_tagbar_wrap(), the preview alive)
pub fn preview_tagbar_made(app: *mut AppData) -> bool {
    let app = app_static(app);
    state(app).is_some()
}

/// The preview's cancellable of app (NULL as None)
///
/// # Safety
/// `app` the application's data.
fn preview_cancellable(app: App) -> *mut gio::ffi::GCancellable {
    app.preview_cancellable.ptr().cast()
}

fn object_ptr(c: &Option<gio::Cancellable>) -> *mut gio::ffi::GCancellable {
    c.as_ref().map_or(null_mut(), |c| c.to_glib_none().0)
}

// ---------------------------------------------------------------------------
// Headings of the buffer
// ---------------------------------------------------------------------------

fn tag_level(tag: &gtk4::TextTag) -> c_int {
    tag.name().map_or(0, |n| code_outline_heading_tag_level(n.as_bytes()))
}

/// One entry per line of each range of the tag
fn add_ranges(buffer: &gtk4::TextBuffer, tag: &gtk4::TextTag, level: c_int, out: &mut Vec<CodeOutlineEntry>) {
    let mut it = buffer.start_iter();
    loop {
        if it.starts_tag(Some(tag)) {
            let mut end = it;
            end.forward_to_tag_toggle(Some(tag));
            let mut line = it;
            while line < end {
                let mut stop = line;
                if !stop.ends_line() {
                    stop.forward_to_line_end();
                }
                if stop > end {
                    stop = end;
                }
                let text = line.text(&stop);
                out.extend(CodeOutlineEntry::heading(text.as_bytes(), level, line.line()));
                if !line.forward_line() {
                    break;
                }
            }
            it = end;
        }
        if !it.forward_to_tag_toggle(Some(tag)) {
            break;
        }
    }
}

impl PreviewTagbar {
    fn pane(&self) -> &OutlinePane {
        self.pane.get().expect("the pane is set in preview_tagbar_wrap()")
    }

    fn view(&self) -> Option<gtk4::TextView> {
        self.view.upgrade()
    }

    fn focus_view(&self) {
        if let Some(v) = self.view() {
            v.grab_focus();
        }
    }

    fn collect_entries(&self) -> Vec<CodeOutlineEntry> {
        let mut entries = Vec::new();
        let outline = self.outline.borrow().clone();
        let live = self.outline_owner.borrow().as_ref().is_some_and(|c| !c.is_cancelled());
        if let Some(outline) = outline.filter(|_| live) {
            for e in outline.iter() {
                if e.level > 0 {
                    let Some(mut copy) = CodeOutlineEntry::heading(e.name.as_bytes(), e.level, e.line) else { continue };
                    copy.column = e.column;
                    entries.push(copy);
                } else {
                    // A symbol of a code preview (preview_symbols)
                    entries.push(e.clone());
                }
            }
        }
        // None: gone with the text view
        let buffer = self.buffer.borrow().as_ref().and_then(|b| b.object.upgrade());
        if let Some(buffer) = buffer {
            let mut tags = Vec::new();
            buffer.tag_table().foreach(|tag| {
                if tag_level(tag) > 0 {
                    tags.push(tag.clone());
                }
            });
            for tag in &tags {
                add_ranges(&buffer, tag, tag_level(tag), &mut entries);
            }
        }
        code_outline_sort(&mut entries);
        entries
    }

    fn refresh_now(&self) {
        clear_source(&self.refresh_source);
        let entries = Rc::new(self.collect_entries());
        let symbols = entries.iter().any(|e| e.level == 0);
        let any = !entries.is_empty();
        let source = symbols.then(|| tr("built-in scanner").to_string_lossy().into_owned());
        self.pane().set_entries(entries, !symbols, source.as_deref());
        self.pane().set_shown(self.wanted.get() && any);
    }

    /// A refresh after REFRESH_DELAY_MS (the last one pending replaced)
    fn refresh_later(&self) {
        clear_source(&self.refresh_source);
        let me = self.me.clone();
        let id = glib::timeout_add_local(Duration::from_millis(REFRESH_DELAY_MS), move || {
            if let Some(pt) = me.upgrade() {
                pt.refresh_source.take(); // the source ends with this run
                pt.refresh_now();
            }
            glib::ControlFlow::Break
        });
        self.refresh_source.replace(Some(id));
    }

    fn on_buffer_changed(&self) {
        if !self.wanted.get() {
            return; // read again when turned on
        }
        self.refresh_later();
    }

    /// The line at the top of the view: the section being read. After a
    /// jump, the line gone to while it is on screen and not above the top:
    /// near the end of the text it cannot be scrolled to the top.
    fn top_line(&self) -> c_int {
        let Some(view) = self.view() else { return 0 };
        let rect = view.visible_rect();
        let (it, _) = view.line_at_y(rect.y() + 1);
        let top = it.line();
        let current = preview_cancellable(self.app);
        if object_ptr(&self.jump_owner.borrow()) != current {
            self.jump_line.set(-1); // another preview
        }
        let jump = self.jump_line.get();
        if jump >= top {
            let (it, _) = view.line_at_y(rect.y() + rect.height() - 1);
            if jump <= it.line() {
                return jump;
            }
        }
        self.jump_line.set(-1);
        self.jump_owner.replace(None);
        top
    }

    fn go_to(&self, entry: &CodeOutlineEntry) {
        self.jump_line.set(entry.line);
        // SAFETY: the application's data outlives the preview; its
        // cancellable NULL or a GCancellable
        let owner: Option<gio::Cancellable> = unsafe {
            let c = preview_cancellable(self.app);
            (!c.is_null()).then(|| from_glib_none(c))
        };
        self.jump_owner.replace(owner);
        let Some(view) = self.view() else { return };
        let buffer = view.buffer();
        let it = buffer.iter_at_line(entry.line).unwrap_or_else(|| buffer.end_iter());
        buffer.place_cursor(&it);
        // Vertical scroll only: centred lines (PDF page badges) would also
        // scroll sideways with gtk_text_view_scroll_to_mark()
        let rect = view.iter_location(&it);
        let vadj = self.vadj.borrow().as_ref().and_then(|v| v.object.upgrade());
        if let Some(vadj) = vadj {
            let top = (rect.y() as f64).min(vadj.upper() - vadj.page_size());
            vadj.set_value(top.max(vadj.lower()));
        }
        view.grab_focus();
    }

    fn set_wanted(&self, wanted: bool) {
        if self.wanted.get() == wanted {
            return;
        }
        self.wanted.set(wanted);
        if wanted {
            self.refresh_now(); // the buffer was not followed while off
        } else {
            self.pane().set_shown(false);
        }
    }

    /// Show / hide in the current workspace, the focus in the tagbar or the
    /// text; save: also the preference (settings.ini), as o does
    fn toggle(&self, save: bool) {
        self.set_wanted(!self.wanted.get());
        if self.pane().shown() {
            self.pane().focus();
        } else {
            self.focus_view();
        }
        if save {
            self.app.settings_update(|s| s.preview_tagbar = self.wanted.get() as Gboolean);
            save_setting(self.app);
        }
        app_emit(self.app.as_raw(), APP_EVENT_LAYOUT_CHANGED);
        
    }

    fn panel_action(&self, action: c_int) {
        let list = self.pane().list().upcast::<gtk4::Widget>();
        focus_route::panel_action(self.app.as_raw(), Some(&list), action);
    }

    fn on_scrolled(&self) {
        if !self.pane().shown() || self.scroll_source.borrow().is_some() {
            return;
        }
        let me = self.me.clone();
        let id = glib::timeout_add_local(Duration::from_millis(SCROLL_DELAY_MS), move || {
            if let Some(pt) = me.upgrade() {
                pt.scroll_source.take(); // the source ends with this run
                if !pt.pane().has_focus() {
                    pt.pane().follow_cursor();
                }
            }
            glib::ControlFlow::Break
        });
        self.scroll_source.replace(Some(id));
    }
}

/// # Safety
/// `app` the application's data.
fn save_setting(app: App) {
    let path = settings_store_path();
    let mut s = settings_store_load(&path);
    s.preview_tagbar = app.settings.get().preview_tagbar;
    if let Err(e) = settings_store_save(&path, &s) {
        eprintln!("[ Tagbar setting not saved: {} ]", e.message());
    }
}

/// The pane's callbacks on the tagbar
fn callbacks(pt: &Weak<PreviewTagbar>, app: App) -> OutlinePaneCallbacks {
    let (a, b, c, d, f) = (pt.clone(), pt.clone(), pt.clone(), pt.clone(), pt.clone());
    OutlinePaneCallbacks {
        go_to: Some(Box::new(move |e| {
            if let Some(pt) = a.upgrade() {
                pt.go_to(e);
            }
        })),
        cursor_line: Some(Box::new(move || b.upgrade().map_or(0, |pt| pt.top_line()))),
        escape: Some(Box::new(move || {
            if let Some(pt) = c.upgrade() {
                pt.focus_view();
            }
        })),
        close: Some(Box::new(move || {
            if let Some(pt) = d.upgrade() {
                pt.toggle(true);
            }
        })),
        // The navigation keys of the global mode
        // SAFETY: the application's data outlives the preview
        nav_style: Some(Box::new(move || unsafe { app_nav_style(app.as_raw()) })),
        panel_action: Some(Box::new(move |action| {
            if let Some(pt) = f.upgrade() {
                pt.panel_action(action);
            }
        })),
        sort_changed: None,
    }
}

// ---------------------------------------------------------------------------
// Public
// ---------------------------------------------------------------------------

/// Put content (the preview's scrolled text view) and the tagbar side by
/// side; returns the GtkPaned to put in its place
///
/// # Safety
/// `app` the application's data; widgets of GTK (text_view a GtkTextView).
pub unsafe fn preview_tagbar_wrap(app: *mut AppData, content: *mut gtk4::ffi::GtkWidget,
                                  text_view: *mut gtk4::ffi::GtkWidget) -> *mut gtk4::ffi::GtkWidget {
    let app = app_static(app);
    let view: gtk4::TextView = from_glib_none(text_view.cast::<gtk4::ffi::GtkTextView>());
    let pt = Rc::new_cyclic(|me| PreviewTagbar {
        app,
        view: view.downgrade(),
        buffer: RefCell::new(None),
        vadj: RefCell::new(None),
        pane: OnceCell::new(),
        outline_owner: RefCell::new(None),
        outline: RefCell::new(None),
        refresh_source: RefCell::new(None),
        scroll_source: RefCell::new(None),
        jump_line: Cell::new(-1),
        jump_owner: RefCell::new(None),
        chord_k: Cell::new(false),
        wanted: Cell::new(app.settings.get().preview_tagbar != 0),
        me: me.clone(),
    });
    let weak = Rc::downgrade(&pt);
    app.ext.with_mut(|t: &mut TagbarRef| t.0 = weak);
    let (pane, paned) = OutlinePane::new(&*borrow_c(content), move || app.editor_tagbar_width.get(),
                                         move |w| app.editor_tagbar_width.set(w),
                                         &tr("Reading the headings…").to_string_lossy(), callbacks(&pt.me, app));
    let _ = pt.pane.set(pane);
    let buffer = view.buffer();
    let me = pt.me.clone();
    let handler = buffer.connect_changed(move |_| {
        if let Some(pt) = me.upgrade() {
            pt.on_buffer_changed();
        }
    });
    pt.buffer.replace(Some(Watched { object: buffer.downgrade(), handler: Some(handler) }));
    if let Some(vadj) = view.vadjustment() {
        let me = pt.me.clone();
        let handler = vadj.connect_value_changed(move |_| {
            if let Some(pt) = me.upgrade() {
                pt.on_scrolled();
            }
        });
        pt.vadj.replace(Some(Watched { object: vadj.downgrade(), handler: Some(handler) }));
    }
    set_rust_data(&paned, TAGBAR_KEY, pt);
    to_c(paned)
}

/// o, or Ctrl+K Ctrl+O, in the preview: show / hide the tagbar in the
/// current workspace, and save it as the preference. TRUE when the key was
/// taken.
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe fn preview_tagbar_key(app: *mut AppData, keyval: c_uint, state_mask: c_uint) -> Gboolean {
    if app.is_null() {
        return 0;
    }
    let app = app_static(app);
    let Some(pt) = state(app) else { return FALSE };
    let mods = state_mask & (GDK_CONTROL_MASK | GDK_ALT_MASK | GDK_SUPER_MASK | GDK_SHIFT_MASK);
    if pt.chord_k.get() {
        // Shift, Control... alone keep the chord waiting
        if (KEY_SHIFT_L..=KEY_HYPER_R).contains(&keyval) {
            return FALSE;
        }
        pt.chord_k.set(false);
        if mods == GDK_CONTROL_MASK && (keyval == KEY_O || keyval == KEY_O_UPPER) {
            pt.toggle(true);
        }
        return TRUE;
    }
    if mods == GDK_CONTROL_MASK && (keyval == KEY_K || keyval == KEY_K_UPPER) {
        pt.chord_k.set(true);
        return TRUE;
    }
    if mods == 0 && keyval == KEY_O && app.nav_prefix.get() == NAV_PREFIX_NONE {
        pt.toggle(true);
        return TRUE;
    }
    FALSE
}

/// Headings that are not tagged in the buffer, or symbols (level 0): listed
/// with the tagged ones while owner (referenced) is not cancelled
///
/// # Safety
/// `app` NULL or the application's data; owner NULL or a GCancellable.
pub unsafe fn preview_tagbar_set_outline(app: *mut AppData, owner: *mut gio::ffi::GCancellable,
                                         entries: Option<Rc<Vec<CodeOutlineEntry>>>) {
    let app = app_static(app);
    let Some(pt) = state(app) else { return };
    let owner: Option<gio::Cancellable> = (!owner.is_null()).then(|| from_glib_none(owner));
    let entries = entries.filter(|_| owner.is_some());
    pt.outline_owner.replace(if entries.is_some() { owner } else { None });
    pt.outline.replace(entries);
    if !pt.wanted.get() {
        return;
    }
    pt.refresh_later();
}

/// Show the tagbar, the focus in it, or hide it, the focus back in the text,
/// in the current workspace only (not saved)
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe fn preview_tagbar_toggle(app: *mut AppData) {
    let app = app_static(app);
    if let Some(pt) = state(app) {
        pt.toggle(false);
    }
}

/// Whether the preview has headings or symbols to list
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe fn preview_tagbar_available(app: *mut AppData) -> Gboolean {
    let app = app_static(app);
    let Some(pt) = state(app) else { return FALSE };
    if pt.pane().shown() {
        return TRUE;
    }
    (!pt.collect_entries().is_empty()) as Gboolean
}

/// Whether the tagbar shows
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe fn preview_tagbar_shown(app: *mut AppData) -> Gboolean {
    let app = app_static(app);
    state(app).is_some_and(|pt| pt.pane().shown()) as Gboolean
}

/// Turn the tagbar on or off, the preference too (not saved, focus unchanged)
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe fn preview_tagbar_set_shown(app: *mut AppData, shown: Gboolean) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    app.settings_update(|s| s.preview_tagbar = shown);
    preview_tagbar_set_wanted(app.as_raw(), shown);
}

/// Turn it on or off in the current workspace only (preference unchanged)
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe fn preview_tagbar_set_wanted(app: *mut AppData, shown: Gboolean) {
    let app = app_static(app);
    if let Some(pt) = state(app) {
        pt.set_wanted(shown != 0);
    }
}

/// Whether it is on in the current workspace
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe fn preview_tagbar_wanted(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return 0;
    }
    let app = app_static(app);
    if let Some(pt) = state(app) {
        return pt.wanted.get() as Gboolean;
    }
    (app.settings.get().preview_tagbar != 0) as Gboolean
}

/// Move the handle to the shared tagbar width (editor_tagbar_set_width())
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe fn preview_tagbar_place(app: *mut AppData) {
    let app = app_static(app);
    if let Some(pt) = state(app) {
        pt.pane().place();
    }
}

/// The list of the tagbar, to focus (Alt+Left / Alt+Right), or NULL
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe fn preview_tagbar_list(app: *mut AppData) -> *mut gtk4::ffi::GtkWidget {
    let app = app_static(app);
    match state(app).filter(|pt| pt.pane().shown()) {
        // held by the pane
        Some(pt) => pt.pane().list().upcast_ref::<gtk4::Widget>().to_glib_none().0,
        None => null_mut(),
    }
}
