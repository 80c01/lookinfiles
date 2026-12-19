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
use crate::editor::editor::editor_open_at;
use crate::editor::editor_notebooks::{editor_page_set_layout_key, editor_page_set_movable, editor_remove_page};
use crate::core::remote_path::remote_path_display_name;
use crate::code::code_index::CodeReference;
use crate::core::app_types::{AppData, EditorTab, VirtualLayout};
use crate::gettext::{ntr, tr};
use crate::glib as g;
use crate::glib::Arg;
use crate::search::project_search::SearchArea;
use crate::theme::icons::{file_type_image_new, file_type_image_set, icon_button_new, icon_label_new};
use crate::theme::palette::{palette_color, PAL_EDITOR_MATCH, PAL_FG_SUBTLE, PAL_WARNING};
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::{focus_route_attach_list, focus_route_return, focus_route_return_target};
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

type DescribeFunc =
    unsafe extern "C" fn(*mut AppData, *const c_char, *mut *mut c_char, *mut *mut c_char, *mut *mut c_char) -> Gboolean;
type OpenFunc = unsafe extern "C" fn(*mut AppData, *const c_char, c_int, c_int) -> Gboolean;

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
///
/// # Safety
/// `app` is the application's data.
unsafe fn slot_of<'a>(app: *mut AppData, slot: Slot) -> &'a mut *mut Widget {
    match slot {
        Slot::Refs => &mut (*app).refs_page,
        Slot::Search => &mut (*app).search_page,
    }
}

struct RefsPage {
    app: *mut AppData,
    slot: Slot,
    page: *mut Widget,
    label: gtk4::Widget, // tab label (owned ref: kept while the page is detached)
    header: gtk4::Label,
    list: gtk4::ListView,
    store: gio::ListStore,
    selection: gtk4::SingleSelection,
    area: Cell<*const SearchArea>, // how its files show and open (NULL: as files)
    origin: RefCell<Option<CString>>, // References: where the lookup started
    origin_line: Cell<c_int>,
    origin_column: Cell<c_int>,
}

impl Drop for RefsPage {
    fn drop(&mut self) {
        // SAFETY: the application outlives its pages
        unsafe {
            let slot = slot_of(self.app, self.slot);
            if *slot == self.page {
                *slot = null_mut();
            }
        }
    }
}

const PAGE_KEY: &str = "code-refs-page";

/// The widget of a page
///
/// # Safety
/// `page` is a widget.
unsafe fn widget(page: *mut Widget) -> gtk4::Widget {
    from_glib_none(page)
}

/// The state of a page
///
/// # Safety
/// `page` is NULL or a widget.
unsafe fn page_state(page: *mut Widget) -> Option<Rc<RefsPage>> {
    if page.is_null() {
        return None;
    }
    widget(page).data::<Rc<RefsPage>>(PAGE_KEY).map(|p| p.as_ref().clone())
}

/// The References page, or NULL when it is not open
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_refs_page(app: *mut AppData) -> *mut Widget {
    if app.is_null() {
        null_mut()
    } else {
        (*app).refs_page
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
        (*app).search_page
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
    // SAFETY: a C string
    unsafe {
        theme_add_css(c".code-refs { background-color: @bg_view; }.code-refs listview { background-color: @bg_view; }.code-refs .refs-header { padding: 6px 10px; color: @fg; }.code-refs .ref-line { font-family: @font_code; padding: 1px 10px 1px 28px; }.code-refs .ref-file { padding: 4px 10px 1px 10px; }".as_ptr());
    }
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
        // SAFETY: the row's image; a C string
        unsafe { file_type_image_set(icon.to_glib_none().0, icon_name.as_ptr(), FALSE) };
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
        // SAFETY: a new image
        let icon: gtk4::Widget = unsafe { from_glib_none(file_type_image_new()) };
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
        let area = self.area.get();
        // SAFETY: NULL or a static table whose open is NULL or an OpenFunc
        unsafe {
            if !area.is_null() && !(*area).open.is_null() {
                let open = std::mem::transmute::<*const c_void, OpenFunc>((*area).open);
                if open(self.app, path.as_ptr(), line, column) != FALSE {
                    return;
                }
            }
            // The jump starts where the lookup did: back (Ctrl-O...) returns there
            if !editor_open_at(self.app, path.as_ptr(), line, column).is_null() {
                if let Some(origin) = self.origin.borrow().as_ref() {
                    code_nav_remember(self.app, origin.as_ptr(), self.origin_line.get(), self.origin_column.get());
                }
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
///
/// # Safety
/// `app` is the application's data.
unsafe fn is_preview(app: *mut AppData, nb: &gtk4::Notebook) -> bool {
    let p: *mut gtk::GtkNotebook = nb.to_glib_none().0;
    p.cast() == (*app).notebook
}

/// Take page out of the notebook holding it (an editor notebook left
/// empty goes)
///
/// # Safety
/// `app` is the application's data; `page` a widget.
unsafe fn remove_page(app: *mut AppData, page: *mut Widget) {
    let w = widget(page);
    let Some(nb) = page_notebook(&w) else { return };
    if is_preview(app, &nb) {
        nb.remove_page(nb.page_num(&w));
    } else {
        editor_remove_page(app, page);
    }
}

/// Close the page of slot
///
/// # Safety
/// `app` is the application's data.
unsafe fn close_slot(app: *mut AppData, slot: Slot) {
    let s = slot_of(app, slot);
    if (*s).is_null() || (*app).notebook.is_null() {
        return;
    }
    let closed = *s;
    let focus_back = focus_route_return_target(app, closed);
    let keep = widget(closed);
    *s = null_mut();
    remove_page(app, closed);
    focus_route_return(app, focus_back, closed);
    drop(keep); // frees the state
}

unsafe extern "C" fn on_menu_close(child: *mut Widget, _data: *mut c_void) {
    if let Some(rp) = page_state(child) {
        let (app, slot) = (rp.app, rp.slot);
        drop(rp);
        close_slot(app, slot);
    }
}

/// Put the page in the notebook, right after the Git tab and the other
/// result page (editor tabs follow); it moves from there like an editor tab
///
/// # Safety
/// `app` is the application's data, with a preview notebook.
unsafe fn insert_page(app: *mut AppData, rp: &RefsPage) {
    let nb: gtk4::Notebook = from_glib_none((*app).notebook.cast::<gtk::GtkNotebook>());
    let num = |p: *mut Widget| nb.page_num(&widget(p)).map_or(-1, |n| n as c_int);
    let git_page = git_tab_page(app);
    let mut after = if git_page.is_null() { 0 } else { num(git_page) };
    let other = if rp.slot == Slot::Refs { (*app).search_page } else { (*app).refs_page };
    if !other.is_null() {
        after = after.max(num(other));
    }
    let page = widget(rp.page);
    nb.insert_page(&page, Some(&rp.label), Some((after + 1) as u32));
    nb.set_tab_reorderable(&page, true);
    nb.set_tab_detachable(&page, true);
    *slot_of(app, rp.slot) = rp.page;
}

/// The References or Search page (slot), made when missing: right after
/// the Git tab, or after the other result page
///
/// # Safety
/// `app` is the application's data.
unsafe fn ensure_page(app: *mut AppData, slot: Slot, title: &CStr) -> Option<Rc<RefsPage>> {
    if let Some(found) = page_state(*slot_of(app, slot)) {
        return Some(found);
    }
    if (*app).notebook.is_null() {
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
    let close: gtk4::Button = from_glib_none(icon_button_new(c"window-close".as_ptr(), tip.as_ptr()).cast::<gtk::GtkButton>());
    // SAFETY: the application outlives its pages
    close.connect_clicked(move |_| unsafe { close_slot(app, slot) });
    bar.append(&close);
    page.append(&bar);

    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let selection = gtk4::SingleSelection::new(Some(store.clone()));
    let list = gtk4::ListView::new(Some(selection.clone()), Some(factory()));
    let label: gtk4::Widget = from_glib_none(icon_label_new(c"edit-find".as_ptr(), title.as_ptr()));
    let rp = Rc::new(RefsPage { app,
                                slot,
                                page: page_ptr,
                                label: label.clone(),
                                header,
                                list: list.clone(),
                                store,
                                selection: selection.clone(),
                                area: Cell::new(std::ptr::null()),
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
        // SAFETY: the application outlives its pages
        unsafe {
            let Some(origin) = origin.filter(|_| is_back_key(app_nav_style(rp.app), keyval, state)) else {
                return glib::Propagation::Proceed;
            };
            (*rp.app).nav_prefix = NAV_PREFIX_NONE;
            editor_open_at(rp.app, origin.as_ptr(), rp.origin_line.get(), rp.origin_column.get());
        }
        glib::Propagation::Stop
    }));
    list.add_controller(keys);
    focus_route_attach_list(app, list.upcast_ref::<gtk4::Widget>().to_glib_none().0, selection.to_glib_none().0);
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&list));
    page.append(&scroll);

    page.set_data(PAGE_KEY, rp.clone());
    let mclick = gtk4::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    mclick.connect_released(move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        // SAFETY: the application outlives its pages
        unsafe { close_slot(app, slot) };
    });
    label.add_controller(mclick);
    let rclick = gtk4::GestureClick::new();
    rclick.set_button(gdk::BUTTON_SECONDARY);
    let label_ptr: *mut Widget = label.to_glib_none().0;
    rclick.connect_pressed(move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        // The tab menu, as for an editor tab: move, close
        // SAFETY: the page and its label, alive while the label's gesture is
        unsafe { editor_page_show_context_menu(app, page_ptr, label_ptr, Some(on_menu_close), null_mut()) };
    });
    label.add_controller(rclick);
    editor_page_set_movable(page_ptr);
    editor_page_set_layout_key(page_ptr, if slot == Slot::Refs { c"references" } else { c"search" }.as_ptr());
    insert_page(app, &rp);
    Some(rp)
}

/// Fill the page: a header row per file then the occurrences (grouped by
/// file), their length (else length) bytes highlighted. Returns the files.
fn fill_page(rp: &RefsPage, list: &[CodeReference], root: Option<&[u8]>, length: usize, area: *const SearchArea) -> c_uint {
    rp.store.remove_all();
    rp.area.set(area);
    let mut files = 0;
    let mut header_path: Option<&CStr> = None;
    for (i, r) in list.iter().enumerate() {
        if header_path != Some(r.path.as_c_str()) {
            // Count first: rows are drawn as soon as they are added
            let count = list[i..].iter().take_while(|x| x.path == r.path).count() as c_uint;
            let mut d = Row { header: true, path: r.path.clone(), count, ..Default::default() };
            if !describe(rp, area, &r.path, &mut d) {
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
fn describe(rp: &RefsPage, area: *const SearchArea, path: &CStr, d: &mut Row) -> bool {
    let (mut title, mut detail, mut icon): (*mut c_char, *mut c_char, *mut c_char) = (null_mut(), null_mut(), null_mut());
    // SAFETY: NULL or a static table whose describe is NULL or a
    // DescribeFunc; its strings taken back
    unsafe {
        if area.is_null() || (*area).describe.is_null() {
            return false;
        }
        let describe = std::mem::transmute::<*const c_void, DescribeFunc>((*area).describe);
        let described = describe(rp.app, path.as_ptr(), &mut title, &mut detail, &mut icon) != FALSE;
        let (title, detail, icon) = (g::take(title), g::take(detail), g::take(icon));
        if described {
            d.title = title;
            d.shown = detail.unwrap_or_default();
            d.icon_name = icon.map(|i| g::cstring(&i));
        }
        described
    }
}

/// Show the page with its first occurrence selected and the focus in it
///
/// # Safety
/// `app` is the application's data.
unsafe fn present_page(app: *mut AppData, rp: &RefsPage, any: bool) {
    let page = widget(rp.page);
    let Some(nb) = page_notebook(&page) else { return };
    // The preview panel shows when the tab is there and the panel hidden
    if is_preview(app, &nb) && !(*app).viewer_box.is_null() {
        let viewer = widget((*app).viewer_box);
        if !viewer.is_visible() {
            viewer.set_visible(true);
        }
    }
    nb.set_current_page(nb.page_num(&page));
    if any {
        rp.selection.set_selected(1);
    }
    rp.list.grab_focus();
}

/// Whether tab is still open
///
/// # Safety
/// `app` is the application's data.
unsafe fn tab_listed(app: *mut AppData, tab: *mut EditorTab) -> bool {
    !glib::ffi::g_list_find((*app).editors, tab.cast()).is_null()
}

/// Show the references of name
///
/// # Safety
/// `app` is the application's data; `tab` NULL or a tab; the strings C
/// strings (`root` may be NULL).
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn show_references(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc, name: *const c_char,
                          refs: &[CodeReference], root: *const c_char, source: *const c_char, truncated: bool,
                          implementations: bool) {
    let Some(rp) = ensure_page(app, Slot::Refs, &tr("References")) else { return };
    let name = g::cstr(name).unwrap_or_default();
    let source = g::cstr(source).unwrap_or_default();
    rp.origin.replace(None);
    if !tab.is_null() && tab_listed(app, tab) && !(*tab).path.is_null() && !(*tab).buffer.is_null() {
        let buffer: gtk4::TextBuffer = from_glib_none((*tab).buffer);
        let it = buffer.iter_at_mark(&buffer.get_insert());
        rp.origin.replace(g::cstr((*tab).path).map(g::cstring));
        rp.origin_line.set(it.line());
        rp.origin_column.set(it.line_index());
    }
    let files = fill_page(&rp, refs, g::cstr(root), name.len(), std::ptr::null());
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
        if !tab.is_null() && tab_listed(app, tab) {
            let format = if implementations {
                ntr("%1$u implementation of %2$s (References tab)", "%1$u implementations of %2$s (References tab)",
                    n as u64)
            } else {
                ntr("%1$u reference to %2$s (References tab)", "%1$u references to %2$s (References tab)", n as u64)
            };
            let msg = g::cstring(&g::printf(&format, &[Arg::U(n), Arg::S(name)]));
            message(tab, msg.as_ptr());
        }
    }
}

/// Show the Search page, emptied, while query is searched for under root
///
/// # Safety
/// `app` is the application's data; `query` and `root` C strings.
pub unsafe extern "C" fn code_refs_show_searching(app: *mut AppData, query: *const c_char, root: *const c_char) {
    let Some(rp) = ensure_page(app, Slot::Search, &tr("Search")) else { return };
    rp.store.remove_all();
    let base = g::take(remote_path_display_name(app, root)).unwrap_or_default(); // a machine's name, not its folder's
    let markup = markup_sentence(&tr("Searching for %1$s in %2$s…"),
                                 &[Arg::S(&bold(g::cstr(query).unwrap_or_default())), Arg::S(&g::markup_escape(&base))]);
    set_markup(&rp.header, &markup);
    rp.header.set_tooltip_text(None);
    present_page(app, &rp, false);
}

/// Fill the Search page with the results, without showing it
fn set_search(rp: &RefsPage, query: &[u8], refs: &[CodeReference], root: Option<&[u8]>, how: &[u8], note: Option<&[u8]>,
              area: *const SearchArea) {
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
/// NULL); `area` NULL or a static table.
pub unsafe fn code_refs_show_search(app: *mut AppData, query: *const c_char, refs: &[CodeReference],
                                               root: *const c_char, how: *const c_char, note: *const c_char,
                                               area: *const SearchArea) {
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
                                              area: *const SearchArea) {
    if let Some(rp) = page_state(page) {
        set_search(&rp, g::cstr(query).unwrap_or_default(), refs, g::cstr(root), g::cstr(how).unwrap_or_default(),
                   g::cstr(note), area);
    }
}

/// The page of slot for the workspace left, an owned ref (or NULL): taken
/// out of the preview notebook with its tab; in the editor panel or a
/// terminal pane, it already left with them (editor_detach_tabs())
///
/// # Safety
/// `app` is the application's data.
unsafe fn detach_slot(app: *mut AppData, slot: Slot) -> *mut Widget {
    let s = slot_of(app, slot);
    let page = *s;
    if page_state(page).is_none() || (*app).notebook.is_null() {
        return null_mut();
    }
    let w = widget(page);
    if let Some(root) = w.root() {
        if root.focus().is_some_and(|f| f.is_ancestor(&w)) {
            root.set_focus(None::<&gtk4::Widget>);
        }
    }
    *s = null_mut();
    if let Some(nb) = page_notebook(&w).filter(|nb| is_preview(app, nb)) {
        nb.remove_page(nb.page_num(&w));
    }
    w.to_glib_full()
}

/// Put back a page taken by detach_slot() (takes the ref)
///
/// # Safety
/// `app` is the application's data; `page` NULL or a page of detach_slot().
unsafe fn attach_slot(app: *mut AppData, slot: Slot, page: *mut Widget) {
    if page.is_null() {
        return;
    }
    let w: gtk4::Widget = from_glib_full(page);
    if let Some(rp) = page_state(page).filter(|_| !(*app).notebook.is_null() && (*slot_of(app, slot)).is_null()) {
        if page_notebook(&w).is_some() {
            *slot_of(app, slot) = page; // back with the editor panel or the terminal panes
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
        detach_slot(app, Slot::Search)
    }
}

/// The Search page put back (takes the ref)
///
/// # Safety
/// `app` is NULL or the application's data; `page` NULL or a Search page.
pub unsafe extern "C" fn code_refs_attach_search(app: *mut AppData, page: *mut Widget) {
    if !app.is_null() {
        attach_slot(app, Slot::Search, page);
    } else if !page.is_null() {
        drop(from_glib_full::<_, gtk4::Widget>(page));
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
    let page = detach_slot(app, Slot::Refs);
    if page.is_null() {
        return;
    }
    if !(*ws).refs_page.is_null() {
        drop(from_glib_full::<_, gtk4::Widget>((*ws).refs_page));
    }
    (*ws).refs_page = page;
}

/// The References page of ws put back
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
pub unsafe extern "C" fn code_refs_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).refs_page.is_null() {
        return;
    }
    let page = (*ws).refs_page;
    (*ws).refs_page = null_mut();
    attach_slot(app, Slot::Refs, page);
}

/// The References page of ws dropped with it
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
pub unsafe extern "C" fn code_refs_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let a = &mut *app;
    if a.current_ws >= 0 && a.current_ws < a.num_workspaces && std::ptr::eq(ws, &a.workspaces[a.current_ws as usize]) {
        let page = detach_slot(app, Slot::Refs);
        if !page.is_null() {
            let _owned: gtk4::Widget = from_glib_full(page);
            remove_page(app, page); // still in the editor panel shown
        }
    }
    if !(*ws).refs_page.is_null() {
        drop(from_glib_full::<_, gtk4::Widget>((*ws).refs_page));
        (*ws).refs_page = null_mut();
    }
}

/// page has the focus, or is the current page of the preview notebook,
/// and shows
///
/// # Safety
/// `app` is the application's data; `page` NULL or a widget.
unsafe fn page_shown(app: *mut AppData, page: *mut Widget) -> bool {
    if page.is_null() || (*app).notebook.is_null() {
        return false;
    }
    let w = widget(page);
    let focus = if (*app).window.is_null() {
        None
    } else {
        GtkWindowExt::focus(&from_glib_none::<_, gtk4::Window>((*app).window))
    };
    let focused = focus.is_some_and(|f| f == w || f.is_ancestor(&w));
    let nb: gtk4::Notebook = from_glib_none((*app).notebook.cast::<gtk::GtkNotebook>());
    if !focused && (nb.current_page().is_none() || nb.current_page() != nb.page_num(&w)) {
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
    for slot in [Slot::Refs, Slot::Search] {
        let page = *slot_of(app, slot);
        if page_state(page).is_some() && page_shown(app, page) {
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
    let slot = if search != FALSE { Slot::Search } else { Slot::Refs };
    let fresh = (*slot_of(app, slot)).is_null();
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
    rp.page
}

/// Close the References or Search page when open
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_refs_close(app: *mut AppData, search: Gboolean) {
    if app.is_null() {
        return;
    }
    let slot = if search != FALSE { Slot::Search } else { Slot::Refs };
    if page_state(*slot_of(app, slot)).is_some() {
        close_slot(app, slot);
    }
}
