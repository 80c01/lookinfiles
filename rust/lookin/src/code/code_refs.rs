//! References of a symbol (code/code_refs.rs, docs/code-nav.md): the
//! language server's references when one serves the file, else every
//! whole-word occurrence in the project (code_index_references(), in a
//! worker). They are listed in a "References" tab of the preview notebook,
//! after the Git tab: one row per file then one per occurrence (line
//! number, line, the name in bold). Enter or a double click opens the
//! location in an editor tab; the tab's close button removes it. The
//! Search page (text search results, Ctrl+Shift+F) works the same way, in
//! its own tab next to References.
//!
//! The rows are BoxedAnyObjects of Row; a page's state is an Rc in the
//! data of the page widget. The lookups (the server's references, the
//! index in a worker, code_refs_find()) are in code_refs_find.rs.

use crate::code::code_nav::{code_nav_remember, CodeNavMessageFunc};
use crate::git::git_tab::git_tab_page;
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::editor::editor::editor_goto;
use crate::editor::editor_notebooks::{editor_page_set_layout_key, editor_page_set_movable, editor_remove_page};
use crate::core::remote_path;
use crate::code::code_index::CodeReference;
use crate::core::app_types::{app_static, App, AppData, EditorTab, VirtualLayout};
use crate::editor::editor_defs::{tab_alive, tab_buffer, tab_path};
use crate::gettext::{ntr, tr};
use crate::glib as g;
use crate::glib::Arg;
use crate::core::app_types::SearchArea;
use crate::theme::icons::{file_type_image, file_type_image_update, icon_button, icon_label};
use crate::theme::palette::{palette_color, PAL_EDITOR_MATCH, PAL_FG_SUBTLE, PAL_WARNING};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route::{self, focus_route_return, focus_route_return_target};
use crate::widgets::panels::app_nav_style;
use gtk4::ffi as gtk;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_full, from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use std::cell::{Cell, Ref, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;
use std::rc::Rc;

type Widget = gtk::GtkWidget;
type Gboolean = glib::ffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

use crate::widgets::panels::{NAV_PREFIX_NONE, NAV_STYLE_EMACS, NAV_STYLE_VIM};


// ---------------------------------------------------------------------------
// One row: a file header or an occurrence
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Row {
    header: bool,              // file row
    path: CString,
    shown: Vec<u8>,            // path shown (relative to the project; SearchArea: the detail)
    title: Option<Vec<u8>>,    // header: bold name (None: the file name)
    icon_name: Option<CString>, // header: file name of its type icon (None: the file's)
    line: c_int,               // occurrence: line and byte column of the name
    column: c_int,
    length: c_int,             // bytes of the name
    text: Vec<u8>,             // occurrence: the line
    count: c_uint,             // header: occurrences in the file
}

fn row_of(obj: &glib::Object) -> Ref<'_, Row> {
    obj.downcast_ref::<glib::BoxedAnyObject>().expect("a reference row").borrow::<Row>()
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

/// Which page of the application
#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Refs,
    Search,
}

/// The application's field of a page
fn slot_of(app: App, slot: Slot) -> &'static crate::core::app_slots::Slot<gtk4::Widget> {
    match slot {
        Slot::Refs => &app.refs_page,
        Slot::Search => &app.search_page,
    }
}

struct RefsPage {
    app: App,
    slot: Slot,
    /// the page widget, which owns this state (its data)
    page: glib::WeakRef<gtk4::Widget>,
    /// the page's address, to tell it when it is gone
    page_addr: usize,
    label: gtk4::Widget, // tab label (owned ref: kept while the page is detached)
    header: gtk4::Label,
    list: gtk4::ListView,
    store: gio::ListStore,
    selection: gtk4::SingleSelection,
    area: RefCell<Option<SearchArea>>, // how its files show and open (None: as files)
    origin: RefCell<Option<CString>>, // References: where the lookup started
    origin_line: Cell<c_int>,
    origin_column: Cell<c_int>,
}

impl RefsPage {
    /// The page widget (alive while its state is used)
    fn page(&self) -> gtk4::Widget {
        self.page.upgrade().expect("the page of its state")
    }

    /// The page, a raw pointer for the modules that take one (NULL: gone)
    fn page_ptr(&self) -> *mut Widget {
        self.page.upgrade().map_or(null_mut(), |p| p.to_glib_none().0)
    }
}

impl Drop for RefsPage {
    fn drop(&mut self) {
        let slot = slot_of(self.app, self.slot);
        if slot.get().is_some_and(|w| w.as_ptr() as usize == self.page_addr) {
            slot.clear();
        }
    }
}

const PAGE_KEY: &str = "code-refs-page";

/// The widget of a raw page pointer (NULL: none)
///
/// # Safety
/// `page` is NULL or a widget.
unsafe fn widget(page: *mut Widget) -> Option<gtk4::Widget> {
    (!page.is_null()).then(|| from_glib_none(page))
}

/// The state of a page
fn page_state(page: Option<&gtk4::Widget>) -> Option<Rc<RefsPage>> {
    // SAFETY: the data of PAGE_KEY is only ever set by ensure_page(), an Rc<RefsPage>
    page.and_then(|p| unsafe { p.data::<Rc<RefsPage>>(PAGE_KEY).map(|d| d.as_ref().clone()) })
}

/// The References page, or NULL when it is not open
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_refs_page(app: *mut AppData) -> *mut Widget {
    if app.is_null() {
        null_mut()
    } else {
        app_static(app).refs_page.ptr()
    }
}

/// The Search page, or NULL when it is not open
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_refs_search_page(app: *mut AppData) -> *mut Widget {
    if app.is_null() {
        null_mut()
    } else {
        app_static(app).search_page.ptr()
    }
}

/// A translated sentence with %s and %u arguments put in Pango markup: the
/// sentence is escaped, the arguments are markup already (bold names,
/// count_markup()) or numbers
fn markup_sentence(translated: &CStr, args: &[Arg]) -> Vec<u8> {
    g::printf(&g::cstring(&g::markup_escape(translated.to_bytes())), args)
}

/// "3 files", translated and escaped for markup
fn count_markup(translated: &CStr, n: c_uint) -> Vec<u8> {
    g::markup_escape(&g::printf(translated, &[Arg::U(n)]))
}

/// `<b>text</b>`, text escaped
fn bold(text: &[u8]) -> Vec<u8> {
    [&b"<b>"[..], &g::markup_escape(text), b"</b>"].concat()
}

/// `<span foreground="colour">text</span>`, text escaped
fn colored(role: usize, text: &[u8]) -> Vec<u8> {
    let color = palette_color(role as c_int);
    [&b"<span foreground=\""[..], &g::markup_escape(color.to_bytes()), b"\">", &g::markup_escape(text), b"</span>"].concat()
}

fn set_markup(label: &gtk4::Label, markup: &[u8]) {
    label.set_markup(&String::from_utf8_lossy(markup));
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
    static REFS_SERIAL: Cell<c_uint> = const { Cell::new(0) };
}

pub(crate) fn refs_serial() -> c_uint {
    REFS_SERIAL.with(Cell::get)
}

pub(crate) fn next_refs_serial() -> c_uint {
    REFS_SERIAL.with(|c| {
        c.set(c.get().wrapping_add(1));
        c.get()
    })
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(c".code-refs { background-color: @bg_view; }.code-refs listview { background-color: @bg_view; }.code-refs .refs-header { padding: 6px 10px; color: @fg; }.code-refs .ref-line { font-family: @font_code; padding: 1px 10px 1px 28px; }.code-refs .ref-file { padding: 4px 10px 1px 10px; }");
}

/// Bytes of a result's line shown around the match
const SHOWN_BEFORE_BYTES: c_int = 120;
const SHOWN_MATCH_BYTES: c_int = 200;
const SHOWN_AFTER_BYTES: c_int = 240;

fn continuation(b: u8) -> bool {
    b & 0xC0 == 0x80
}

/// The markup of a row
fn row_markup(it: &Row, icon: &gtk4::Widget) -> Vec<u8> {
    if it.header {
        let base = g::basename(it.path.as_bytes()).to_vec();
        let icon_name = it.icon_name.clone().unwrap_or_else(|| g::cstring(&base));
        if let Some(image) = icon.downcast_ref::<gtk4::Image>() {
            file_type_image_update(image, &icon_name, false);
        }
        let mut detail = it.shown.clone();
        detail.extend_from_slice(format!(" · {}", it.count).as_bytes());
        return [bold(it.title.as_deref().unwrap_or(&base)), b"  ".to_vec(), colored(PAL_FG_SUBTLE, &detail)].concat();
    }
    // Leading spaces dropped, the name in bold on a highlight; a long
    // line (minified code) cut around it: a label lays out all it holds
    let t = &it.text[..];
    let mut skip = 0usize;
    while skip < t.len() && t[skip] == b' ' && (skip as c_int) < it.column {
        skip += 1;
    }
    let line = &t[skip..];
    let line_len = line.len() as c_int;
    let col = (it.column - skip as c_int).clamp(0, line_len);
    let len = it.length.clamp(0, line_len - col).min(SHOWN_MATCH_BYTES);
    let mut from = (col - SHOWN_BEFORE_BYTES).max(0) as usize;
    while from > 0 && from < line.len() && continuation(line[from]) {
        from -= 1; // a character's start
    }
    let hit = col as usize;
    let mut hit_end = hit + len as usize;
    while hit_end < line.len() && continuation(line[hit_end]) {
        hit_end += 1; // whole characters
    }
    let mut to = hit_end + (line_len - hit_end as c_int).min(SHOWN_AFTER_BYTES) as usize;
    while to < line.len() && continuation(line[to]) {
        to += 1;
    }
    let before = &line[from.min(hit)..hit];
    let name = &line[hit..hit_end];
    let after = &line[hit_end..to];
    let mut m = colored(PAL_FG_SUBTLE, format!("{:5}", it.line + 1).as_bytes());
    m.extend_from_slice(b"  ");
    if from > 0 {
        m.extend_from_slice("…".as_bytes());
    }
    m.extend_from_slice(&g::markup_escape(before));
    m.extend_from_slice(b"<span background=\"");
    m.extend_from_slice(&g::markup_escape(palette_color(PAL_EDITOR_MATCH as c_int).to_bytes()));
    m.extend_from_slice(b"\">");
    m.extend_from_slice(&bold(name));
    m.extend_from_slice(b"</span>");
    m.extend_from_slice(&g::markup_escape(after));
    if to < line.len() {
        m.extend_from_slice("…".as_bytes());
    }
    m
}

/// The rows: a file-type icon (file headers only), then the text
fn factory() -> gtk4::SignalListItemFactory {
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let icon = file_type_image();
        bx.append(&icon);
        let label = gtk4::Label::new(None);
        label.set_xalign(0.0);
        label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        label.set_single_line_mode(true);
        label.set_hexpand(true);
        bx.append(&label);
        item.downcast_ref::<gtk4::ListItem>().expect("a list item").set_child(Some(&bx));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk4::ListItem>().expect("a list item");
        let (Some(obj), Some(bx)) = (item.item(), item.child()) else { return };
        let (Some(icon), Some(label)) = (bx.first_child(), bx.last_child().and_downcast::<gtk4::Label>()) else { return };
        let it = row_of(&obj);
        bx.remove_css_class(if it.header { "ref-line" } else { "ref-file" });
        bx.add_css_class(if it.header { "ref-file" } else { "ref-line" });
        icon.set_visible(it.header);
        set_markup(&label, &row_markup(&it, &icon));
    });
    factory
}

impl RefsPage {
    /// An occurrence: the area's way first, else in an editor tab
    fn open_at(&self, path: &CStr, line: c_int, column: c_int) {
        let open = self.area.borrow().as_ref().and_then(|a| a.open.clone());
        if let Some(open) = open {
            if open(path, line, column) {
                return;
            }
        }
        // The jump starts where the lookup did: back (Ctrl-O...) returns there
        if !editor_goto(self.app.as_raw(), path.to_bytes(), line, column).is_null() {
            if let Some(origin) = self.origin.borrow().as_ref() {
                code_nav_remember(self.app.as_raw(), origin.to_bytes(), self.origin_line.get(), self.origin_column.get());
            }
        }
    }

    /// The row at position: a header opens the file's first occurrence
    fn open_item(&self, position: c_uint) {
        let Some(obj) = self.store.item(position) else { return };
        let target = {
            let it = row_of(&obj);
            if it.header {
                // The file's first occurrence
                if position + 1 >= self.store.n_items() {
                    return;
                }
                let Some(next) = self.store.item(position + 1) else { return };
                let nd = row_of(&next);
                (nd.path.clone(), nd.line, nd.column)
            } else {
                (it.path.clone(), it.line, it.column)
            }
        };
        self.open_at(&target.0, target.1, target.2);
    }
}

/// The back key of the global mode: Vim Ctrl-O, Emacs M-, Notepad Ctrl+Alt+-
fn is_back_key(style: c_int, keyval: gdk::Key, state: gdk::ModifierType) -> bool {
    use gdk::ModifierType as M;
    let mods = state & (M::CONTROL_MASK | M::ALT_MASK | M::SHIFT_MASK);
    match style {
        NAV_STYLE_VIM => mods == M::CONTROL_MASK && (keyval == gdk::Key::o || keyval == gdk::Key::O),
        NAV_STYLE_EMACS => mods == M::ALT_MASK && keyval == gdk::Key::comma,
        _ => mods == (M::CONTROL_MASK | M::ALT_MASK) && (keyval == gdk::Key::minus || keyval == gdk::Key::KP_Subtract),
    }
}

/// The notebook holding page (the preview notebook, an editor notebook or
/// a terminal pane), or None when it is out of every notebook
fn page_notebook(page: &gtk4::Widget) -> Option<gtk4::Notebook> {
    let nb = page.parent()?.ancestor(gtk4::Notebook::static_type())?.downcast::<gtk4::Notebook>().ok()?;
    nb.page_num(page).is_some().then_some(nb)
}

/// Whether nb is app's preview notebook
fn is_preview(app: App, nb: &gtk4::Notebook) -> bool {
    app.notebook.get().is_some_and(|n| n == *nb.upcast_ref::<gtk4::Widget>())
}

/// Take page out of the notebook holding it (an editor notebook left
/// empty goes)
fn remove_page(app: App, page: &gtk4::Widget) {
    let Some(nb) = page_notebook(page) else { return };
    if is_preview(app, &nb) {
        nb.remove_page(nb.page_num(page));
    } else {
        // SAFETY: the application's data and a live widget
        unsafe { editor_remove_page(app.as_raw(), page.to_glib_none().0) };
    }
}

/// Close the page of slot
fn close_slot(app: App, slot: Slot) {
    let s = slot_of(app, slot);
    let Some(closed) = s.get() else { return };
    if !app.notebook.is_set() {
        return;
    }
    // SAFETY: the application's data and a live page
    let focus_back = unsafe { focus_route_return_target(app.as_raw(), closed.to_glib_none().0) };
    s.clear();
    remove_page(app, &closed);
    // SAFETY: the target of focus_route_return_target(), handed over; the page is still alive
    unsafe { focus_route_return(app.as_raw(), focus_back, closed.to_glib_none().0) };
    drop(closed); // frees the state
}

unsafe extern "C" fn on_menu_close(child: *mut Widget, _data: *mut c_void) {
    if let Some(rp) = page_state(widget(child).as_ref()) {
        let (app, slot) = (rp.app, rp.slot);
        drop(rp);
        close_slot(app, slot);
    }
}

/// Put the page in the notebook, right after the Git tab and the other
/// result page (editor tabs follow); it moves from there like an editor tab
fn insert_page(app: App, rp: &RefsPage) {
    let Some(nb) = app.notebook.get().and_downcast::<gtk4::Notebook>() else { return };
    let num = |p: &gtk4::Widget| nb.page_num(p).map_or(-1, |n| n as c_int);
    // SAFETY: the application's data; the Git page NULL or a live widget
    let git_page = unsafe { widget(git_tab_page(app.as_raw())) };
    let mut after = git_page.as_ref().map_or(0, num);
    let other = if rp.slot == Slot::Refs { app.search_page.get() } else { app.refs_page.get() };
    if let Some(other) = other {
        after = after.max(num(&other));
    }
    let page = rp.page();
    nb.insert_page(&page, Some(&rp.label), Some((after + 1) as u32));
    nb.set_tab_reorderable(&page, true);
    nb.set_tab_detachable(&page, true);
    slot_of(app, rp.slot).set(Some(&page));
}

/// The References or Search page (slot), made when missing: right after
/// the Git tab, or after the other result page
fn ensure_page(app: App, slot: Slot, title: &CStr) -> Option<Rc<RefsPage>> {
    if let Some(found) = page_state(slot_of(app, slot).get().as_ref()) {
        return Some(found);
    }
    if !app.notebook.is_set() {
        return None;
    }
    ensure_css();

    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    page.add_css_class("code-refs");
    page.set_hexpand(true);
    page.set_vexpand(true);
    let page_ptr: *mut Widget = page.upcast_ref::<gtk4::Widget>().to_glib_none().0;

    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bar.add_css_class("refs-header");
    let header = gtk4::Label::new(None);
    header.set_xalign(0.0);
    header.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    header.set_hexpand(true);
    bar.append(&header);
    let tip = g::cstring(&g::printf(&tr("Close %s"), &[Arg::S(title.to_bytes())]));
    let close = icon_button(c"window-close", Some(&tip));
    close.connect_clicked(move |_| close_slot(app, slot));
    bar.append(&close);
    page.append(&bar);

    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let selection = gtk4::SingleSelection::new(Some(store.clone()));
    let list = gtk4::ListView::new(Some(selection.clone()), Some(factory()));
    let label: gtk4::Widget = icon_label(c"edit-find", Some(title)).upcast();
    let rp = Rc::new(RefsPage { app,
                                slot,
                                page: page.upcast_ref::<gtk4::Widget>().downgrade(),
                                page_addr: page_ptr as usize,
                                label: label.clone(),
                                header,
                                list: list.clone(),
                                store,
                                selection: selection.clone(),
                                area: RefCell::new(None),
                                origin: RefCell::new(None),
                                origin_line: Cell::new(0),
                                origin_column: Cell::new(0) });
    let weak = Rc::downgrade(&rp);
    list.connect_activate(glib::clone!(#[strong] weak, move |_, position| {
        if let Some(rp) = weak.upgrade() {
            rp.open_item(position);
        }
    }));
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(#[strong] weak, move |_, keyval, _, state| {
        let Some(rp) = weak.upgrade() else { return glib::Propagation::Proceed };
        let origin = rp.origin.borrow().clone();
        // SAFETY: the application's data
        let back = unsafe { app_nav_style(rp.app.as_raw()) };
        let Some(origin) = origin.filter(|_| is_back_key(back, keyval, state)) else {
            return glib::Propagation::Proceed;
        };
        rp.app.nav_prefix.set(NAV_PREFIX_NONE);
        editor_goto(rp.app.as_raw(), origin.to_bytes(), rp.origin_line.get(), rp.origin_column.get());
        glib::Propagation::Stop
    }));
    list.add_controller(keys);
    focus_route::attach_list(app.as_raw(), &list, &selection);
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&list));
    page.append(&scroll);

    // SAFETY: PAGE_KEY holds an Rc<RefsPage>, read by page_state() only
    unsafe { page.set_data(PAGE_KEY, rp.clone()) };
    let mclick = gtk4::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    mclick.connect_released(move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        close_slot(app, slot);
    });
    label.add_controller(mclick);
    let rclick = gtk4::GestureClick::new();
    rclick.set_button(gdk::BUTTON_SECONDARY);
    let label_ptr: *mut Widget = label.to_glib_none().0;
    rclick.connect_pressed(move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        // The tab menu, as for an editor tab: move, close
        // SAFETY: the page and its label, alive while the label's gesture is
        unsafe { editor_page_show_context_menu(app.as_raw(), page_ptr, label_ptr, Some(on_menu_close), null_mut()) };
    });
    label.add_controller(rclick);
    // SAFETY: the page, a live widget; a static C string
    unsafe {
        editor_page_set_movable(page_ptr);
        editor_page_set_layout_key(page_ptr, if slot == Slot::Refs { c"references" } else { c"search" }.as_ptr());
    }
    insert_page(app, &rp);
    Some(rp)
}

/// Fill the page: a header row per file then the occurrences (grouped by
/// file), their length (else length) bytes highlighted. Returns the files.
fn fill_page(rp: &RefsPage, list: &[CodeReference], root: Option<&[u8]>, length: usize, area: Option<SearchArea>) -> c_uint {
    rp.store.remove_all();
    *rp.area.borrow_mut() = area.clone();
    let mut files = 0;
    let mut header_path: Option<&CStr> = None;
    for (i, r) in list.iter().enumerate() {
        if header_path != Some(r.path.as_c_str()) {
            // Count first: rows are drawn as soon as they are added
            let count = list[i..].iter().take_while(|x| x.path == r.path).count() as c_uint;
            let mut d = Row { header: true, path: r.path.clone(), count, ..Default::default() };
            if !describe(area.as_ref(), &r.path, &mut d) {
                let path = r.path.as_bytes();
                let root = root.unwrap_or_default();
                let n = root.len();
                let rel = n > 0 && path.starts_with(root) && path.get(n) == Some(&b'/');
                d.shown = if rel { &path[n + 1..] } else { path }.to_vec();
            }
            rp.store.append(&glib::BoxedAnyObject::new(d));
            header_path = Some(&r.path);
            files += 1;
        }
        rp.store.append(&glib::BoxedAnyObject::new(Row { path: r.path.clone(), line: r.line, column: r.column,
                                                          length: if r.length > 0 { r.length } else { length as c_int },
                                                          text: r.text.as_bytes().to_vec(), ..Default::default() }));
    }
    files
}

/// The area's title, detail and icon of a file header; false when it has
/// none for it
fn describe(area: Option<&SearchArea>, path: &CStr, d: &mut Row) -> bool {
    let Some(describe) = area.and_then(|a| a.describe.as_ref()) else { return false };
    let Some(f) = describe(path) else { return false };
    d.title = Some(f.title);
    d.shown = f.detail;
    d.icon_name = Some(g::cstring(&f.icon));
    true
}

/// Show the page with its first occurrence selected and the focus in it
fn present_page(app: App, rp: &RefsPage, any: bool) {
    let page = rp.page();
    let Some(nb) = page_notebook(&page) else { return };
    // The preview panel shows when the tab is there and the panel hidden
    if is_preview(app, &nb) {
        if let Some(viewer) = app.viewer_box.get() {
            if !viewer.get_visible() {
                viewer.set_visible(true);
            }
        }
    }
    nb.set_current_page(nb.page_num(&page));
    if any {
        rp.selection.set_selected(1);
    }
    rp.list.grab_focus();
}

/// Show the references of name (app: the application's data)
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_references(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc, name: &CStr,
                              refs: &[CodeReference], root: Option<&CStr>, source: &CStr, truncated: bool,
                              implementations: bool) {
    if app.is_null() {
        return;
    }
    let app_raw = app;
    let app = app_static(app);
    let Some(rp) = ensure_page(app, Slot::Refs, &tr("References")) else { return };
    let (name, source) = (name.to_bytes(), source.to_bytes());
    rp.origin.replace(None);
    let listed = tab_alive(app_raw, tab);
    if let (true, Some(path), Some(buffer)) = (listed, tab_path(tab), tab_buffer(tab)) {
        let it = buffer.iter_at_mark(&buffer.get_insert());
        rp.origin.replace(Some(g::cstring(&path)));
        rp.origin_line.set(it.line());
        rp.origin_column.set(it.line_index());
    }
    let files = fill_page(&rp, refs, root.map(CStr::to_bytes), name.len(), None);
    let n = refs.len() as c_uint;
    let b = bold(name);
    let (mut sentence, hint);
    if n == 0 {
        sentence = markup_sentence(&tr("No references to %s found"), &[Arg::S(&b)]);
        hint = source.to_vec();
    } else {
        let in_files = count_markup(&ntr("%u file", "%u files", files as u64), files);
        // TRANSLATORS: "References to NAME: 12 in 3 files"
        let format = if implementations { tr("Implementations of %1$s: %2$u in %3$s") } else { tr("References to %1$s: %2$u in %3$s") };
        sentence = markup_sentence(&format, &[Arg::S(&b), Arg::U(n), Arg::S(&in_files)]);
        if truncated {
            sentence.extend_from_slice(&g::markup_escape(tr(", list cut").to_bytes()));
        }
        hint = g::printf(&tr("%s; Enter opens"), &[Arg::S(source)]);
    }
    sentence.push(b' ');
    sentence.extend_from_slice(&colored(PAL_FG_SUBTLE, &[&b"("[..], &hint, b")"].concat()));
    set_markup(&rp.header, &sentence);
    present_page(app, &rp, n > 0);
    if let Some(message) = message {
        if tab_alive(app_raw, tab) {
            let format = if implementations {
                ntr("%1$u implementation of %2$s (References tab)", "%1$u implementations of %2$s (References tab)",
                    n as u64)
            } else {
                ntr("%1$u reference to %2$s (References tab)", "%1$u references to %2$s (References tab)", n as u64)
            };
            let msg = g::cstring(&g::printf(&format, &[Arg::U(n), Arg::S(name)]));
            message(tab, &msg);
        }
    }
}

/// Show the Search page, emptied, while query is searched for under root
///
/// # Safety
/// `app` is the application's data; `query` and `root` C strings.
pub unsafe extern "C" fn code_refs_show_searching(app: *mut AppData, query: *const c_char, root: *const c_char) {
    let app_raw = app;
    let app = app_static(app);
    let Some(rp) = ensure_page(app, Slot::Search, &tr("Search")) else { return };
    rp.store.remove_all();
    let base = g::cstr(root).and_then(|r| remote_path::display_name(app_raw, r)).unwrap_or_default(); // a machine's name, not its folder's
    let markup = markup_sentence(&tr("Searching for %1$s in %2$s…"),
                                 &[Arg::S(&bold(g::cstr(query).unwrap_or_default())), Arg::S(&g::markup_escape(&base))]);
    set_markup(&rp.header, &markup);
    rp.header.set_tooltip_text(None);
    present_page(app, &rp, false);
}

/// Fill the Search page with the results, without showing it
fn set_search(rp: &RefsPage, query: &[u8], refs: &[CodeReference], root: Option<&[u8]>, how: &[u8], note: Option<&[u8]>,
              area: Option<SearchArea>) {
    let files = fill_page(rp, refs, root, query.len(), area);
    let n = refs.len() as c_uint;
    let b = bold(query);
    let mut all = if n == 0 {
        markup_sentence(&tr("No results for %s"), &[Arg::S(&b)])
    } else {
        let in_files = count_markup(&ntr("%u file", "%u files", files as u64), files);
        // TRANSLATORS: "QUERY: 12 results in 3 files"
        let format = ntr("%1$s: %2$u result in %3$s", "%1$s: %2$u results in %3$s", n as u64);
        markup_sentence(&format, &[Arg::S(&b), Arg::U(n), Arg::S(&in_files)])
    };
    // Why the search stopped early first: the header is ellipsized
    if let Some(note) = note {
        all.push(b' ');
        all.extend_from_slice(&colored(PAL_WARNING, &[&"· ".as_bytes()[..], note].concat()));
    }
    let hint = if n > 0 { g::printf(&tr("%s; Enter opens"), &[Arg::S(how)]) } else { how.to_vec() };
    all.push(b' ');
    all.extend_from_slice(&colored(PAL_FG_SUBTLE, &[&b"("[..], &hint, b")"].concat()));
    set_markup(&rp.header, &all);
    rp.header.set_tooltip_markup(Some(&String::from_utf8_lossy(&all)));
}

/// Show the occurrences of query (grouped by file)
///
/// # Safety
/// `app` is the application's data; the strings C strings (note may be
/// NULL).
pub unsafe fn code_refs_show_search(app: *mut AppData, query: *const c_char, refs: &[CodeReference],
                                               root: *const c_char, how: *const c_char, note: *const c_char,
                                               area: Option<SearchArea>) {
    let app = app_static(app);
    let Some(rp) = ensure_page(app, Slot::Search, &tr("Search")) else { return };
    set_search(&rp, g::cstr(query).unwrap_or_default(), refs, g::cstr(root), g::cstr(how).unwrap_or_default(), g::cstr(note),
               area);
    present_page(app, &rp, !refs.is_empty());
}

/// The same results put in a Search page that is not shown
///
/// # Safety
/// As code_refs_show_search(), `page` NULL or a Search page.
pub unsafe fn code_refs_set_search(page: *mut Widget, query: *const c_char, refs: &[CodeReference],
                                              root: *const c_char, how: *const c_char, note: *const c_char,
                                              area: Option<SearchArea>) {
    if let Some(rp) = page_state(widget(page).as_ref()) {
        set_search(&rp, g::cstr(query).unwrap_or_default(), refs, g::cstr(root), g::cstr(how).unwrap_or_default(),
                   g::cstr(note), area);
    }
}

/// The page of slot for the workspace left, an owned ref (or None): taken
/// out of the preview notebook with its tab; in the editor panel or a
/// terminal pane, it already left with them (editor_detach_tabs())
fn detach_slot(app: App, slot: Slot) -> Option<gtk4::Widget> {
    let s = slot_of(app, slot);
    let w = s.get().filter(|p| page_state(Some(p)).is_some() && app.notebook.is_set())?;
    if let Some(root) = w.root() {
        if root.focus().is_some_and(|f| f.is_ancestor(&w)) {
            root.set_focus(None::<&gtk4::Widget>);
        }
    }
    s.clear();
    if let Some(nb) = page_notebook(&w).filter(|nb| is_preview(app, nb)) {
        nb.remove_page(nb.page_num(&w));
    }
    Some(w)
}

/// Put back a page taken by detach_slot()
fn attach_slot(app: App, slot: Slot, w: &gtk4::Widget) {
    if let Some(rp) = page_state(Some(w)).filter(|_| app.notebook.is_set() && !slot_of(app, slot).is_set()) {
        if page_notebook(w).is_some() {
            slot_of(app, slot).set(Some(w)); // back with the editor panel or the terminal panes
        } else {
            insert_page(app, &rp);
        }
    }
}

/// The Search page taken out of the notebook with its tab (an owned ref,
/// or NULL when it is not open)
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_refs_detach_search(app: *mut AppData) -> *mut Widget {
    if app.is_null() {
        null_mut()
    } else {
        detach_slot(app_static(app), Slot::Search).map_or(null_mut(), |w| w.to_glib_full())
    }
}

/// The Search page put back (takes the ref)
///
/// # Safety
/// `app` is NULL or the application's data; `page` NULL or a Search page.
pub unsafe extern "C" fn code_refs_attach_search(app: *mut AppData, page: *mut Widget) {
    if page.is_null() {
        return;
    }
    let w: gtk4::Widget = from_glib_full(page);
    if !app.is_null() {
        attach_slot(app_static(app), Slot::Search, &w);
    }
}

/// The References page of the workspace left, set aside in ws (a lookup
/// still running is dropped)
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
pub unsafe extern "C" fn code_refs_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    next_refs_serial(); // a lookup still running is for the workspace left: dropped
    let Some(page) = detach_slot(app_static(app), Slot::Refs) else { return };
    (*ws).refs_page.set_ptr_full(page.to_glib_full()); // the page held before is dropped
}

/// The References page of ws put back
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
pub unsafe extern "C" fn code_refs_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).refs_page.ptr().is_null() {
        return;
    }
    let page = (*ws).refs_page.take_ptr();
    if let Some(w) = widget_full(page) {
        attach_slot(app_static(app), Slot::Refs, &w);
    }
}

/// The widget of an owned reference (NULL: none)
///
/// # Safety
/// `page` is NULL or a widget, whose reference is handed over.
unsafe fn widget_full(page: *mut Widget) -> Option<gtk4::Widget> {
    (!page.is_null()).then(|| from_glib_full(page))
}

/// The References page of ws dropped with it
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
pub unsafe extern "C" fn code_refs_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let app = app_static(app);
    let current = app.current_ws.get();
    if current >= 0 && current < app.num_workspaces.get() && std::ptr::eq(ws, &app.workspaces[current as usize]) {
        if let Some(page) = detach_slot(app, Slot::Refs) {
            remove_page(app, &page); // still in the editor panel shown
        }
    }
    (*ws).refs_page.clear();
}

/// page has the focus, or is the current page of the preview notebook,
/// and shows
fn page_shown(app: App, w: &gtk4::Widget) -> bool {
    let Some(nb) = app.notebook.get().and_downcast::<gtk4::Notebook>() else { return false };
    let focus = app.window.get().and_downcast::<gtk4::Window>().and_then(|win| GtkWindowExt::focus(&win));
    let focused = focus.is_some_and(|f| f == *w || f.is_ancestor(w));
    if !focused && (nb.current_page().is_none() || nb.current_page() != nb.page_num(w)) {
        return false;
    }
    w.is_mapped()
}

/// Close the References or Search tab if it has the focus or is the
/// current page of app->notebook (Ctrl+W); TRUE when closed
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_refs_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return FALSE;
    }
    let app = app_static(app);
    for slot in [Slot::Refs, Slot::Search] {
        let page = slot_of(app, slot).get();
        if page.as_ref().is_some_and(|p| page_state(Some(p)).is_some() && page_shown(app, p)) {
            close_slot(app, slot);
            return TRUE;
        }
    }
    FALSE
}

/// The References (search FALSE) or Search page, opened empty where it
/// goes when closed, not shown nor focused; NULL without a preview
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_refs_open(app: *mut AppData, search: Gboolean) -> *mut Widget {
    if app.is_null() {
        return null_mut();
    }
    let app = app_static(app);
    let slot = if search != FALSE { Slot::Search } else { Slot::Refs };
    let fresh = !slot_of(app, slot).is_set();
    let Some(rp) = ensure_page(app, slot, &if search != FALSE { tr("Search") } else { tr("References") }) else {
        return null_mut();
    };
    if fresh {
        let empty = if search != FALSE {
            tr("No search yet — press Ctrl+Shift+F to search in files")
        } else {
            tr("No references yet — press Shift+F12 on a name in an editor tab")
        };
        set_markup(&rp.header, &colored(PAL_FG_SUBTLE, empty.to_bytes()));
    }
    rp.page_ptr()
}

/// Close the References or Search page when open
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_refs_close(app: *mut AppData, search: Gboolean) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let slot = if search != FALSE { Slot::Search } else { Slot::Refs };
    if page_state(slot_of(app, slot).get().as_ref()).is_some() {
        close_slot(app, slot);
    }
}
