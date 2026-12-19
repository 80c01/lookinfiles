//! Path suggestions under a text field that expects a local path
//! (widgets/path_suggest.rs): a popover listing, as you type, the
//! entries of the folder typed, read in the background, then the extra
//! suggestions of the caller; keys to choose, complete and take one.
//!
//! Rust API: `attach()`, `set_extra()`, `is_open()`; the path_suggest_*
//! functions are thin wrappers for the callers holding raw pointers.

use crate::core::folder_complete;
use crate::glib::{cstr, cstring, path_bytes, path_from_bytes};
use crate::gtk_glue::{self, adopt};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::rc::{Rc, Weak};

use gtk4::ffi::GtkWidget;
use crate::theme::icons::{file_type_image_update, glyph_image, glyph_image_update, icon_image};

/// PathSuggestKind
pub const PATH_SUGGEST_FOLDERS: c_int = 0;
pub const PATH_SUGGEST_PROGRAMS: c_int = 1;

pub const PATH_SUGGEST_MAX: c_uint = 50;

const SUGGEST_KEY: &str = "lookin-path-suggest";
/// Entries read from one folder
const MAX_LISTED: usize = 5000;
/// PATH_SUGGEST_MAX
const SUGGEST_MAX: usize = 50;
/// PATH_SUGGEST_FOLDERS, PATH_SUGGEST_PROGRAMS
const FOLDERS: c_int = 0;
const PROGRAMS: c_int = 1;

type Extra = unsafe extern "C" fn(text: *const c_char, is_path: c_int, out: *mut glib::ffi::GPtrArray, data: *mut c_void);

/// Extra suggestions from a Rust closure: (text typed, whether it is a
/// path) -> the texts to add
pub type ExtraFn = Rc<dyn Fn(&[u8], bool) -> Vec<Vec<u8>>>;

struct Entry {
    name: std::ffi::CString,
    dir: bool,
}

struct Suggest {
    kind: c_int,
    extra: RefCell<Option<ExtraFn>>,
    entry: glib::WeakRef<gtk4::Widget>,
    popover: gtk4::Popover,
    scroll: gtk4::ScrolledWindow,
    list: gtk4::ListView,
    /// Field texts of the suggestions
    shown: gtk4::StringList,
    selection: gtk4::SingleSelection,
    focus: gtk4::EventControllerFocus,
    /// Listing of listed_dir
    cancel: RefCell<Option<gio::Cancellable>>,
    listed_dir: RefCell<Option<Vec<u8>>>,
    /// Entries of listed_dir, None while read
    entries: RefCell<Option<Rc<Vec<Entry>>>>,
    /// Suggestions asked for (typing, Ctrl+Space)
    active: Cell<bool>,
    /// The text is being set here
    quiet: Cell<bool>,
}

impl Suggest {
    /// A suggestion that is a folder: all of them for FOLDERS, those
    /// ending with '/' for PROGRAMS
    fn is_folder_text(&self, text: &[u8]) -> bool {
        self.kind == FOLDERS || text.ends_with(b"/")
    }

    fn forget_listing(&self) {
        if let Some(c) = self.cancel.take() {
            c.cancel();
        }
        self.listed_dir.replace(None);
        self.entries.replace(None);
    }
}

// Reading the folder in the background

struct Listing {
    s: Weak<Suggest>,
    cancel: gio::Cancellable,
    kind: c_int,
    entries: Vec<Entry>,
}

fn listing_finish(l: Listing) {
    if !l.cancel.is_cancelled() {
        if let Some(s) = l.s.upgrade() {
            s.entries.replace(Some(Rc::new(l.entries)));
            refresh(&s);
        }
    }
}

fn next_files(en: gio::FileEnumerator, mut l: Listing) {
    let cancel = l.cancel.clone();
    en.clone().next_files_async(200, glib::Priority::DEFAULT, Some(&cancel), move |res| {
        let infos = res.unwrap_or_default();
        for info in &infos {
            let ty = info.file_type();
            let dir = ty == gio::FileType::Directory;
            let program = l.kind == PROGRAMS
                && ty == gio::FileType::Regular
                && info.boolean(gio::FILE_ATTRIBUTE_ACCESS_CAN_EXECUTE);
            if dir || program {
                l.entries.push(Entry { name: cstring(&path_bytes(&info.name())), dir });
            }
        }
        let more = !infos.is_empty() && l.entries.len() < MAX_LISTED && !l.cancel.is_cancelled();
        if more {
            next_files(en, l);
            return;
        }
        en.close_async(glib::Priority::DEFAULT, None::<&gio::Cancellable>, |_| {});
        drop(en);
        listing_finish(l);
    });
}

fn start_listing(s: &Rc<Suggest>, dir: &[u8]) {
    s.forget_listing();
    s.listed_dir.replace(Some(dir.to_vec()));
    let cancel = gio::Cancellable::new();
    s.cancel.replace(Some(cancel.clone()));
    let l = Listing { s: Rc::downgrade(s), cancel: cancel.clone(), kind: s.kind, entries: Vec::new() };
    let file = gio::File::for_path(path_from_bytes(dir));
    // Links followed: a venv's bin/python is a link to the real program
    let attributes = "standard::name,standard::type,access::can-execute";
    file.enumerate_children_async(attributes, gio::FileQueryInfoFlags::NONE, glib::Priority::DEFAULT, Some(&cancel), move |res| {
        match res {
            Ok(en) if !l.cancel.is_cancelled() => next_files(en, l),
            // Unreadable: no entry
            _ => listing_finish(l),
        }
    });
}

// The suggestions

fn add_unique(out: &mut Vec<Vec<u8>>, seen: &mut std::collections::HashSet<Vec<u8>>, text: Vec<u8>) {
    if out.len() >= SUGGEST_MAX || seen.contains(&text) {
        return;
    }
    seen.insert(text.clone());
    out.push(text);
}

/// The entries of the folder typed matching the name started
fn collect_path(
    s: &Rc<Suggest>,
    text: &[u8],
    dir: &[u8],
    prefix: &[u8],
    out: &mut Vec<Vec<u8>>,
    seen: &mut std::collections::HashSet<Vec<u8>>,
) {
    if s.listed_dir.borrow().as_deref() != Some(dir) {
        start_listing(s, dir);
    }
    let Some(entries) = s.entries.borrow().clone() else { return };
    let mut scored: Vec<(c_int, bool, &Entry, glib::CollationKey)> = entries
        .iter()
        .filter_map(|e| {
            let name = e.name.as_bytes();
            let score = folder_complete::name_score(name, prefix);
            (score >= 0).then(|| {
                let key = glib::CollationKey::from(String::from_utf8_lossy(name));
                (score, s.kind == PROGRAMS && !e.dir && folder_complete::is_python(name), e, key)
            })
        })
        .collect();
    scored.sort_by(|x, y| {
        if x.0 != y.0 {
            return y.0.cmp(&x.0);
        }
        if x.1 != y.1 {
            return if x.1 { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater };
        }
        x.3.cmp(&y.3)
    });
    for (_, _, e, _) in scored {
        let mut joined = folder_complete::join(Some(text), e.name.as_bytes());
        if e.dir && s.kind == PROGRAMS {
            joined.push(b'/');
        }
        add_unique(out, seen, joined);
    }
}

fn hide(s: &Suggest) {
    s.active.set(false);
    // Read again next time: the folders may change
    s.forget_listing();
    if s.popover.is_visible() {
        s.popover.popdown();
    }
}

fn entry_text(s: &Suggest) -> Vec<u8> {
    let Some(entry) = s.entry.upgrade() else { return Vec::new() };
    entry.dynamic_cast_ref::<gtk4::Editable>().map_or_else(Vec::new, |e| e.text().as_bytes().to_vec())
}

fn refresh(s: &Rc<Suggest>) {
    if !s.active.get() {
        return;
    }
    let text = entry_text(s);
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let home = glib::home_dir();
    let split = folder_complete::split(&text, &path_bytes(&home));
    let is_path = split.is_some();
    if let Some((dir, prefix)) = split {
        collect_path(s, &text, &dir, &prefix, &mut out, &mut seen);
    }
    // Not borrowed while it runs: it may set another extra
    let extra = s.extra.borrow().clone();
    if let Some(extra) = extra {
        for t in extra(&text, is_path) {
            add_unique(&mut out, &mut seen, t);
        }
    }
    let n = out.len();
    let texts: Vec<String> = out.iter().map(|t| String::from_utf8_lossy(t).into_owned()).collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let old = s.shown.n_items();
    s.shown.splice(0, old, &refs);
    s.selection.set_selected(gtk4::INVALID_LIST_POSITION);
    if n == 0 {
        if s.popover.is_visible() {
            s.popover.popdown();
        }
        return;
    }
    // An entry out of its window (removed with the focus, not yet
    // destroyed): nothing shown (the old C crashed)
    if s.entry.upgrade().is_none_or(|e| e.root().is_none()) {
        return;
    }
    s.list.scroll_to(0, gtk4::ListScrollFlags::NONE, None);
    let width = s.entry.upgrade().map_or(0, |e| e.width());
    s.scroll.set_size_request(width.max(240), -1);
    if !s.popover.is_visible() {
        s.popover.popup();
    } else {
        // The entry does not allocate the popover: lay it out again for
        // the rows now shown (else it keeps its first height)
        s.popover.present();
    }
}

/// Put the suggestion chosen (none: the first with drill) in the field. A
/// folder taken with drill (and with Enter for PROGRAMS: a folder is no
/// program) gets a '/' and lists its entries.
fn accept(s: &Rc<Suggest>, drill: bool) {
    let mut pos = s.selection.selected();
    if pos == gtk4::INVALID_LIST_POSITION && drill && s.shown.n_items() > 0 {
        pos = 0;
    }
    if pos == gtk4::INVALID_LIST_POSITION {
        return;
    }
    let text = s.shown.string(pos).map_or_else(Vec::new, |t| t.as_bytes().to_vec());
    let folder = s.is_folder_text(&text);
    let open = folder && (drill || s.kind == PROGRAMS);
    let mut set = text.clone();
    if open && !text.ends_with(b"/") {
        set.push(b'/');
    }
    s.quiet.set(true);
    if let Some(e) = s.entry.upgrade().and_then(|e| e.dynamic_cast::<gtk4::Editable>().ok()) {
        e.set_text(&String::from_utf8_lossy(&set));
        e.set_position(-1);
    }
    s.quiet.set(false);
    if open {
        refresh(s);
    } else {
        hide(s);
    }
}

fn move_selection(s: &Suggest, delta: i32) {
    let n = s.shown.n_items();
    if n == 0 {
        return;
    }
    let cur = s.selection.selected();
    let next = if cur == gtk4::INVALID_LIST_POSITION {
        if delta > 0 {
            0
        } else {
            -1
        }
    } else {
        cur as i32 + delta
    };
    if next < 0 {
        // Up past the first: back to the text typed
        s.selection.set_selected(gtk4::INVALID_LIST_POSITION);
        return;
    }
    let next = next.min(n as i32 - 1);
    s.selection.set_selected(next as u32);
    s.list.scroll_to(next as u32, gtk4::ListScrollFlags::NONE, None);
}

fn on_key(s: &Rc<Suggest>, keyval: gtk4::gdk::Key, state: gtk4::gdk::ModifierType) -> glib::Propagation {
    use gtk4::gdk::{Key, ModifierType as M};
    let mods = state & (M::CONTROL_MASK | M::ALT_MASK | M::SHIFT_MASK);
    if mods == M::CONTROL_MASK && keyval == Key::space {
        s.active.set(true);
        refresh(s);
        return glib::Propagation::Stop;
    }
    if !s.popover.is_visible() {
        return glib::Propagation::Proceed;
    }
    if mods == M::CONTROL_MASK {
        return match keyval.to_lower() {
            Key::n | Key::j => {
                move_selection(s, 1);
                glib::Propagation::Stop
            }
            Key::p | Key::k => {
                move_selection(s, -1);
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        };
    }
    if !mods.is_empty() {
        return glib::Propagation::Proceed;
    }
    match keyval {
        Key::Down | Key::KP_Down => move_selection(s, 1),
        Key::Up | Key::KP_Up => move_selection(s, -1),
        Key::Page_Down | Key::KP_Page_Down => move_selection(s, 8),
        Key::Page_Up | Key::KP_Page_Up => move_selection(s, -8),
        Key::Tab | Key::KP_Tab => accept(s, true),
        Key::Return | Key::KP_Enter | Key::ISO_Enter => {
            if s.selection.selected() != gtk4::INVALID_LIST_POSITION {
                accept(s, false);
                return glib::Propagation::Stop;
            }
            hide(s);
            // The field's own Enter
            return glib::Propagation::Proceed;
        }
        Key::Escape => hide(s),
        _ => return glib::Propagation::Proceed,
    }
    glib::Propagation::Stop
}

fn on_setup(kind: c_int, item: &gtk4::ListItem) {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    row.set_margin_start(4);
    row.set_margin_end(4);
    let image: gtk4::Widget = if kind == FOLDERS { icon_image(c"folder") } else { glyph_image(Some(b"folder")).upcast() };
    row.append(&image);
    let label = gtk4::Label::new(None);
    label.set_xalign(0.0);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::Start);
    label.set_hexpand(true);
    row.append(&label);
    item.set_child(Some(&row));
}

/// "name  parent", the parent dimmed; for PROGRAMS the icon of a folder, a
/// Python or another program
fn on_bind(s: &Suggest, item: &gtk4::ListItem) {
    let Some(obj) = item.item().and_downcast::<gtk4::StringObject>() else { return };
    let text = obj.string().as_bytes().to_vec();
    let folder = s.is_folder_text(&text);
    let mut path = text;
    while path.len() > 1 && path.last() == Some(&b'/') {
        path.pop();
    }
    let slash = path.iter().rposition(|&c| c == b'/');
    let name: &[u8] = match slash {
        Some(i) if i + 1 < path.len() => &path[i + 1..],
        _ => &path,
    };
    let Some(row) = item.child() else { return };
    // The row made by on_setup: an image then a label
    if s.kind == PROGRAMS {
        if let Some(image) = row.first_child().and_downcast::<gtk4::Image>() {
            if folder {
                glyph_image_update(&image, Some(b"folder"));
            } else if folder_complete::is_python(name) {
                file_type_image_update(&image, c"python.py", false);
            } else {
                glyph_image_update(&image, Some(b"utilities-terminal"));
            }
        }
    }
    let escape = |b: &[u8]| glib::markup_escape_text(&String::from_utf8_lossy(b));
    let markup = match slash {
        Some(i) if i + 1 < path.len() => {
            let parent: &[u8] = if i == 0 { b"/" } else { &path[..i] };
            let colour = crate::theme::palette::palette_color(crate::theme::palette::PAL_FG_SUBTLE as c_int);
            format!("{}  <span foreground=\"{}\">{}</span>", escape(&path[i + 1..]), escape(colour.to_bytes()), escape(parent))
        }
        _ => escape(&path).to_string(),
    };
    if let Some(label) = row.last_child().and_downcast::<gtk4::Label>() {
        label.set_markup(&markup);
    }
}

/// Suggestions under entry (a GtkEditable widget): PATH_SUGGEST_FOLDERS or
/// PATH_SUGGEST_PROGRAMS
pub fn attach(entry: &impl IsA<gtk4::Widget>, kind: c_int) {
    adopt();
    let entry_w = entry.upcast_ref::<gtk4::Widget>();
    let shown = gtk4::StringList::new(&[]);
    let selection = gtk4::SingleSelection::new(Some(shown.clone()));
    selection.set_autoselect(false);
    selection.set_can_unselect(true);
    let factory = gtk4::SignalListItemFactory::new();
    let list = gtk4::ListView::new(Some(selection.clone()), Some(factory.clone()));
    list.set_single_click_activate(true);
    // The focus stays in the field
    list.set_can_focus(false);
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_propagate_natural_height(true);
    scroll.set_max_content_height(320);
    scroll.set_child(Some(&list));
    let popover = gtk4::Popover::new();
    popover.set_child(Some(&scroll));
    popover.set_autohide(false);
    popover.set_has_arrow(false);
    popover.set_position(gtk4::PositionType::Bottom);
    popover.set_halign(gtk4::Align::Start);
    popover.set_can_focus(false);
    popover.set_parent(&*entry_w);
    let focus = gtk4::EventControllerFocus::new();
    let s = Rc::new(Suggest {
        kind,
        extra: RefCell::new(None),
        entry: entry_w.downgrade(),
        popover,
        scroll,
        list,
        shown,
        selection,
        focus: focus.clone(),
        cancel: RefCell::new(None),
        listed_dir: RefCell::new(None),
        entries: RefCell::new(None),
        active: Cell::new(false),
        quiet: Cell::new(false),
    });
    factory.connect_setup(move |_, obj| {
        if let Some(item) = obj.downcast_ref::<gtk4::ListItem>() {
            on_setup(kind, item);
        }
    });
    {
        let w = Rc::downgrade(&s);
        factory.connect_bind(move |_, obj| {
            if let (Some(s), Some(item)) = (w.upgrade(), obj.downcast_ref::<gtk4::ListItem>()) {
                on_bind(&s, item);
            }
        });
    }
    {
        let w = Rc::downgrade(&s);
        s.list.connect_activate(move |_, position| {
            if let Some(s) = w.upgrade() {
                s.selection.set_selected(position);
                accept(&s, false);
            }
        });
    }
    {
        let w = Rc::downgrade(&s);
        focus.connect_leave(move |_| {
            if let Some(s) = w.upgrade() {
                hide(&s);
            }
        });
    }
    entry_w.add_controller(focus);
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    {
        let w = Rc::downgrade(&s);
        keys.connect_key_pressed(move |_, keyval, _, state| match w.upgrade() {
            Some(s) => on_key(&s, keyval, state),
            None => glib::Propagation::Proceed,
        });
    }
    entry_w.add_controller(keys);
    {
        let w = Rc::downgrade(&s);
        entry_w.connect_local("changed", false, move |_| {
            if let Some(s) = w.upgrade() {
                if !s.quiet.get() && s.focus.contains_focus() {
                    s.active.set(true);
                    refresh(&s);
                }
            }
            None
        });
    }
    entry_w.connect_destroy(move |entry| {
        if let Some(s) = of_entry(entry) {
            s.forget_listing();
            s.popover.unparent();
            // Frees the state (the reference on the entry)
            gtk_glue::clear_rust_data::<_, Suggest>(entry, SUGGEST_KEY);
        }
    });
    gtk_glue::set_rust_data(entry_w, SUGGEST_KEY, s);
}

fn of_entry(entry: &impl IsA<gtk4::Widget>) -> Option<Rc<Suggest>> {
    gtk_glue::rust_data::<_, Suggest>(entry.upcast_ref::<gtk4::Widget>(), SUGGEST_KEY)
}

/// The caller's suggestions after the folder's entries (None: none);
/// ignored for an entry without suggestions
pub fn set_extra(entry: &impl IsA<gtk4::Widget>, extra: Option<ExtraFn>) {
    let Some(s) = of_entry(entry) else { return };
    s.extra.replace(extra);
}

/// True while the suggestions of entry are on screen
pub fn is_open(entry: &impl IsA<gtk4::Widget>) -> bool {
    adopt();
    of_entry(entry).is_some_and(|s| s.popover.is_visible())
}

/// attach() for C-shaped callers
///
/// # Safety
/// `entry` is a GtkEntry (a GtkEditable).
pub unsafe extern "C" fn path_suggest_attach(entry: *mut GtkWidget, kind: c_int) {
    adopt();
    attach(&*gtk_glue::borrow_c(entry), kind);
}

/// set_extra() for C-shaped callers: extra fills a GPtrArray with newly
/// allocated strings, taken here
///
/// # Safety
/// `entry` is a widget; extra takes data, alive with the entry.
pub unsafe extern "C" fn path_suggest_set_extra(entry: *mut GtkWidget, extra: Option<Extra>, data: *mut c_void) {
    if entry.is_null() {
        return;
    }
    let extra = extra.map(|f| -> ExtraFn {
        Rc::new(move |text: &[u8], is_path: bool| {
            let mut out = Vec::new();
            // SAFETY: a new GPtrArray handed to the caller's function, its
            // strings (newly allocated) taken here
            unsafe {
                let array = glib::ffi::g_ptr_array_new();
                let t = cstring(text);
                f(t.as_ptr(), is_path as c_int, array, data);
                for i in 0..(*array).len as usize {
                    let p = *(*array).pdata.add(i) as *mut c_char;
                    if let Some(b) = cstr(p) {
                        out.push(b.to_vec());
                    }
                    glib::ffi::g_free(p.cast());
                }
                glib::ffi::g_ptr_array_unref(array);
            }
            out
        })
    });
    set_extra(&*gtk_glue::borrow_c(entry), extra);
}

/// is_open() for C-shaped callers
///
/// # Safety
/// `entry` is NULL or a widget.
pub unsafe extern "C" fn path_suggest_is_open(entry: *mut GtkWidget) -> c_int {
    (!entry.is_null() && is_open(&*gtk_glue::borrow_c(entry))) as c_int
}

/// attach() on an editable widget (any other: nothing)
pub fn path_suggest_attach_to(entry: &gtk4::Widget, kind: c_int) {
    if entry.is::<gtk4::Editable>() {
        attach(entry, kind);
    }
}

/// The extra suggestions of an entry attached, from a closure
pub fn path_suggest_set_extra_fn(entry: &gtk4::Widget, extra: ExtraFn) {
    set_extra(entry, Some(extra));
}

/// The suggestions of entry are on screen
pub fn path_suggest_open(entry: &gtk4::Widget) -> bool {
    is_open(entry)
}
