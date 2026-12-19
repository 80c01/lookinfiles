//! Quick open (search/quick_open.rs): Ctrl+P; Emacs C-x C-f. An
//! AppDialog listing every file of the project (its git repository, else
//! the explorer's directory), read in a worker thread with
//! code_index_all_files(), filtered by fuzzy matching as you type; with
//! nothing typed, the recently opened files come first. Enter shows the
//! file in the explorer (preview), Ctrl+Enter opens it in an editor tab.
//! Alt+R: the recent folders, then the recent files, in the same dialog.

use crate::editor::editor::editor_open_file;
use crate::explorer::file_list_nav::{reload_directory, reveal_path_in_tree};
use crate::explorer::nav_history::{nav_history_file_opened, nav_history_recent};
use crate::core::remote_path::remote_path_display_name;
use crate::explorer::tree_nav::explorer_set_view;
use crate::workspace::session_store::RecentList;
use crate::code::code_index::{code_index_all_files, code_index_project_root};
use crate::core::app_events::{app_emit, app_layout_begin, app_notice, APP_EVENT_CHROME_CHANGED,
                              APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::AppData;
use crate::core::vfs::{vfs_file_test, vfs_is_remote};
use crate::gettext::tr_static;
use crate::glib::{cstr, cstring, printf_s, printf_u};
use crate::search::fuzzy_match::{fuzzy_match_positions, fuzzy_match_score};
use crate::search::remote_search::remote_search_all_files;
use crate::theme::icons::{file_type_image_new, file_type_image_set};
use crate::theme::palette::{color_bytes, PAL_ACCENT_FG, PAL_FG_SUBTLE};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_is_open, app_dialog_new_empty, app_dialog_present, app_dialog_response,
                             app_dialog_set_default_response, app_dialog_set_width};
use crate::widgets::focus_route::focus_route_focus_page;
use gtk4::ffi as gtk;
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_uint, CStr, CString};
use std::rc::{Rc, Weak};

type Widget = gtk::GtkWidget;
const FALSE: gtk4::glib::ffi::gboolean = 0;

const RESPONSE_SHOW: c_int = 1;
const RESPONSE_EDIT: c_int = 2;
const MAX_SHOWN: usize = 200;
// AppResponse of dialog.h
use crate::widgets::dialog::APP_RESPONSE_CANCEL;
use crate::core::app_types::SIDEBAR_VIEW_FILES;
const G_FILE_TEST_EXISTS: c_int = gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int;
use crate::code::code_index::CODE_INDEX_MAX_FILES;

struct Picker {
    app: *mut AppData,
    dialog: *mut Widget, // owns the picker (its response handler)
    list: gtk4::ListView,
    note: gtk4::Label,
    shown: gtk4::StringList, // relative paths of the best matches
    shown_files: RefCell<Vec<usize>>, // their indexes in files
    selection: gtk4::SingleSelection,
    cancellable: gio::Cancellable,
    root: RefCell<Option<Vec<u8>>>,
    files: RefCell<Option<Vec<CString>>>, // relative paths (recent: absolute), None while loading
    truncated: Cell<bool>,
    query: RefCell<CString>,
    recent_mode: Cell<bool>,                       // Alt+R: recent folders and files
    folders: RefCell<Option<HashSet<Vec<u8>>>>,    // recent mode: the entries that are folders
    recent_rank: RefCell<Option<HashMap<Vec<u8>, c_int>>>, // project mode: relative path -> 1 + rank in the recent files
}

impl Drop for Picker {
    fn drop(&mut self) {
        self.cancellable.cancel();
    }
}

/// A C string of bytes taken from a C string (no NUL inside)
fn cs(b: &[u8]) -> CString {
    CString::new(b).unwrap_or_default()
}

fn tr_cstr(msgid: &'static str) -> &'static CStr {
    // SAFETY: tr_static() gives a C string kept for the program's life
    unsafe { CStr::from_ptr(tr_static(msgid)) }
}

fn update_note(p: &Picker, matches: c_uint) {
    let text: Vec<u8> = match &*p.files.borrow() {
        None => tr_cstr("Listing the project files…").to_bytes().to_vec(),
        Some(files) if p.recent_mode.get() => printf_u(
            tr_cstr("%1$u of %2$u recent places · Enter opens a folder or shows a file, \
                     Ctrl+Enter edits a file"),
            &[matches, files.len() as u32],
        ),
        Some(files) => printf_u(
            if p.truncated.get() {
                tr_cstr("%1$u of %2$u files (list cut) · Enter shows it, Ctrl+Enter edits it")
            } else {
                tr_cstr("%1$u of %2$u files · Enter shows it, Ctrl+Enter edits it")
            },
            &[matches, files.len() as u32],
        ),
    };
    p.note.set_text(&String::from_utf8_lossy(&text));
}

/// gtk_string_list_splice() of byte strings (file names, not always UTF-8,
/// kept as they are, as the C did)
fn splice_bytes(list: &gtk4::StringList, position: u32, removed: u32, added: &[&CStr]) {
    let mut ptrs: Vec<*const c_char> = added.iter().map(|a| a.as_ptr()).collect();
    ptrs.push(std::ptr::null());
    // SAFETY: a string list; a NULL-ended vector of C strings, copied
    unsafe { gtk::gtk_string_list_splice(list.to_glib_none().0, position, removed, ptrs.as_ptr()) };
}

/// Best matches of the query, best first
fn refilter(p: &Picker) {
    let (paths, matches) = {
        let files = p.files.borrow();
        let Some(files) = &*files else {
            drop(files);
            update_note(p, 0);
            return;
        };
        let query = p.query.borrow();
        let empty = query.as_bytes().is_empty();
        let ranks = p.recent_rank.borrow();
        let mut scored: Vec<(c_int, usize)> = Vec::new();
        for (i, path) in files.iter().enumerate() {
            let mut score = fuzzy_match_score(query.as_bytes(), path.as_bytes());
            if score < 0 {
                continue;
            }
            if empty && p.recent_mode.get() {
                score = 0; // most recent first: the list order
            } else if empty {
                if let Some(ranks) = &*ranks {
                    // Nothing typed: the recently opened files first
                    let rank = ranks.get(path.as_bytes()).copied().unwrap_or(0);
                    if rank > 0 {
                        score = c_int::MAX / 2 - rank;
                    }
                }
            }
            scored.push((score, i));
        }
        // compare_scored: the best score first, then the order of the list (a total order: stable)
        scored.sort_by(|x, y| y.0.cmp(&x.0).then(x.1.cmp(&y.1)));
        let n = scored.len().min(MAX_SHOWN);
        let shown: Vec<usize> = scored[..n].iter().map(|&(_, i)| i).collect();
        let paths: Vec<CString> = shown.iter().map(|&i| files[i].clone()).collect();
        p.shown_files.replace(shown);
        (paths, scored.len())
    };
    // No borrow held: the list binds its rows now
    let refs: Vec<&CStr> = paths.iter().map(CString::as_c_str).collect();
    splice_bytes(&p.shown, 0, p.shown.n_items(), &refs);
    if !paths.is_empty() {
        p.selection.set_selected(0);
        p.list.scroll_to(0, gtk4::ListScrollFlags::NONE, None);
    }
    update_note(p, matches as c_uint);
}

/// The file shown at position (relative, recent: absolute)
fn shown_file(p: &Picker, position: u32) -> Option<CString> {
    let i = *p.shown_files.borrow().get(position as usize)?;
    p.files.borrow().as_ref()?.get(i).cloned()
}

// Listing the project in a worker

/// The files of root, relative to it, and whether the list was cut
fn list_files(root_opt: Option<&[u8]>, cancel: &gio::Cancellable) -> (Vec<CString>, bool) {
    let root = root_opt.unwrap_or_default();
    // A remote machine's files: listed there (git ls-files or find)
    let (abs, truncated) = if vfs_is_remote(root) {
        match remote_search_all_files(root, CODE_INDEX_MAX_FILES, Some(cancel)) {
            Ok((paths, truncated)) => (paths, truncated),
            Err(_) => (Vec::new(), false), // could not run: nothing to pick
        }
    } else {
        code_index_all_files(root_opt, Some(cancel))
    };
    let n = root.len();
    let mut files = Vec::with_capacity(abs.len());
    for path in &abs {
        let path = crate::glib::until_nul(path);
        let under = path.len() > n && path.starts_with(root) && path[n] == b'/';
        files.push(cs(if under { &path[n + 1..] } else { path }));
    }
    (files, truncated)
}

fn listing_done(p: &Picker, files: Vec<CString>, truncated: bool) {
    p.files.replace(Some(files));
    p.truncated.set(truncated);
    // Recent files of this project, by rank
    let mut ranks = HashMap::new();
    let recent = nav_history_recent(p.app);
    let root = p.root.borrow().clone().unwrap_or_default();
    let n = root.len();
    for (i, path) in recent.files.iter().enumerate() {
        let path = path.to_bytes();
        if path.len() > n && path.starts_with(&root) && path[n] == b'/' {
            ranks.insert(path[n + 1..].to_vec(), i as c_int + 1);
        }
    }
    p.recent_rank.replace(Some(ranks));
    refilter(p);
}

// Rows

/// text[from..to) as markup, the bytes at positions in bold accent
fn append_highlighted(out: &mut Vec<u8>, text: &[u8], from: usize, to: usize, positions: Option<&[usize]>) {
    let accent = color_bytes(PAL_ACCENT_FG);
    let mut c = from;
    while c < to {
        // g_utf8_find_next_char(), bounded by to
        let mut next = c + 1;
        while next < to && (text[next] & 0xc0) == 0x80 {
            next += 1;
        }
        let hit = positions.unwrap_or_default().iter().any(|&q| q >= c && q < next);
        let esc = glib::markup_escape_text(&String::from_utf8_lossy(&text[c..next]));
        if hit {
            out.extend_from_slice(b"<span foreground=\"");
            out.extend_from_slice(&accent);
            out.extend_from_slice(b"\"><b>");
            out.extend_from_slice(esc.as_bytes());
            out.extend_from_slice(b"</b></span>");
        } else {
            out.extend_from_slice(esc.as_bytes());
        }
        c = next;
    }
}

fn on_setup(item: &gtk4::ListItem) {
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bx.set_margin_start(6);
    bx.set_margin_end(6);
    // SAFETY: a new widget, floating
    let image: gtk4::Widget = unsafe { from_glib_none(file_type_image_new()) };
    bx.append(&image);
    let label = gtk4::Label::new(None);
    label.set_xalign(0.0);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::Start);
    label.set_hexpand(true);
    bx.append(&label);
    item.set_child(Some(&bx));
}

/// File-type icon, then "name  folder", the matched characters
/// highlighted. Folders get the folder glyph: in this flat list they need
/// one.
fn on_bind(p: &Picker, item: &gtk4::ListItem) {
    let Some(rel_c) = shown_file(p, item.position()) else { return };
    let rel = rel_c.as_bytes();
    let query = p.query.borrow().clone();
    let pos = if !query.as_bytes().is_empty() { fuzzy_match_positions(query.as_bytes(), rel) } else { None };
    let base = rel.iter().rposition(|&c| c == b'/').map_or(0, |i| i + 1);
    let len = rel.len();

    let Some(row) = item.child() else { return };
    let is_folder = p.folders.borrow().as_ref().is_some_and(|f| f.contains(rel));
    if let Some(image) = row.first_child() {
        let name = cs(&rel[base..]);
        // SAFETY: the row's image; a C string
        unsafe { file_type_image_set(image.to_glib_none().0, name.as_ptr(), is_folder as c_int) };
    }
    let mut markup = Vec::new();
    append_highlighted(&mut markup, rel, base, len, pos.as_deref());
    if base > 0 {
        markup.extend_from_slice(b"  <span foreground=\"");
        markup.extend_from_slice(&color_bytes(PAL_FG_SUBTLE));
        markup.extend_from_slice(b"\">");
        append_highlighted(&mut markup, rel, 0, base - 1, pos.as_deref());
        markup.extend_from_slice(b"</span>");
    }
    if let Some(label) = row.last_child().and_downcast::<gtk4::Label>() {
        label.set_markup(&String::from_utf8_lossy(&markup));
    }
}

// Choosing

/// Show the preview panel if hidden, switch to its Preview tab and focus it
unsafe fn focus_preview_tab(app: *mut AppData) {
    let a = &mut *app;
    if !a.viewer_box.is_null() {
        let viewer: gtk4::Widget = from_glib_none(a.viewer_box);
        if !viewer.is_visible() {
            app_layout_begin(app);
            viewer.set_visible(true);
            app_emit(app, APP_EVENT_CHROME_CHANGED);
            app_emit(app, APP_EVENT_LAYOUT_REBUILT);
        }
    }
    if a.notebook.is_null() {
        return;
    }
    let nb: gtk4::Notebook = from_glib_none(a.notebook.cast::<gtk::GtkNotebook>());
    nb.set_current_page(Some(0));
    let page = nb.nth_page(Some(0));
    focus_route_focus_page(app, page.as_ref().map_or(std::ptr::null_mut(), |w| w.to_glib_none().0));
}

unsafe fn choose(p: &Picker, edit: bool) {
    let pos = p.selection.selected();
    if pos == gtk4::INVALID_LIST_POSITION {
        return;
    }
    let Some(rel) = shown_file(p, pos) else { return };
    let root = p.root.borrow().clone();
    let path = match root {
        Some(root) if !crate::glib::path_is_absolute(rel.as_bytes()) => crate::glib::build_filename(&root, rel.as_bytes()),
        _ => rel.as_bytes().to_vec(),
    };
    let app = p.app;
    let is_folder = p.folders.borrow().as_ref().is_some_and(|f| f.contains(rel.as_bytes()));
    app_dialog_destroy(p.dialog.cast()); // drops the picker once its handlers return
    if !vfs_file_test(&path, G_FILE_TEST_EXISTS) {
        let msg = cstring(&printf_s(tr_cstr("“%s” no longer exists"), &path));
        app_notice(app, msg.as_ptr(), FALSE);
        return;
    }
    let path_c = cstring(&path);
    if is_folder {
        // A recent folder becomes the explorer's folder
        explorer_set_view(app, SIDEBAR_VIEW_FILES);
        reload_directory(app, path_c.as_ptr());
        if !(*app).tree_view.is_null() {
            from_glib_none::<_, gtk4::Widget>((*app).tree_view).grab_focus();
        }
        return;
    }
    nav_history_file_opened(app, path_c.as_ptr());
    reveal_path_in_tree(app, path_c.as_ptr());
    if edit {
        let name = cstring(crate::glib::basename(&path));
        editor_open_file(app, name.as_ptr(), path_c.as_ptr());
    } else {
        focus_preview_tab(app);
    }
}

fn move_selection(p: &Picker, delta: c_int) {
    let n = p.shown.n_items();
    if n == 0 {
        return;
    }
    let cur = p.selection.selected();
    let next = if cur == gtk4::INVALID_LIST_POSITION { 0 } else { (cur as c_int).wrapping_add(delta) };
    let next = next.clamp(0, n as c_int - 1);
    p.selection.set_selected(next as c_uint);
    p.list.scroll_to(next as c_uint, gtk4::ListScrollFlags::NONE, None);
}

/// Keys of the entry: Up / Down (also Ctrl+N / Ctrl+P, Ctrl+J / Ctrl+K),
/// Page Up / Down move in the list; Enter shows, Ctrl+Enter edits; Escape
/// cancels (the search entry would otherwise swallow it)
fn on_entry_key(p: &Picker, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    let ctrl_down = state.contains(gdk::ModifierType::CONTROL_MASK);
    use gdk::Key;
    let delta = match keyval {
        Key::Down | Key::KP_Down => Some(1),
        Key::Up | Key::KP_Up => Some(-1),
        Key::Page_Down | Key::KP_Page_Down => Some(10),
        Key::Page_Up | Key::KP_Page_Up => Some(-10),
        _ => None,
    };
    if let Some(delta) = delta {
        move_selection(p, delta);
        return glib::Propagation::Stop;
    }
    match keyval {
        Key::Return | Key::KP_Enter | Key::ISO_Enter => {
            // SAFETY: the picker's application
            unsafe { choose(p, ctrl_down) };
            return glib::Propagation::Stop;
        }
        Key::Escape => {
            // SAFETY: the picker's dialog
            unsafe { app_dialog_response(p.dialog.cast(), APP_RESPONSE_CANCEL) };
            return glib::Propagation::Stop;
        }
        _ => {}
    }
    if ctrl_down {
        match keyval.to_lower() {
            Key::n | Key::j => {
                move_selection(p, 1);
                return glib::Propagation::Stop;
            }
            Key::p | Key::k => {
                move_selection(p, -1);
                return glib::Propagation::Stop;
            }
            _ => {}
        }
    }
    glib::Propagation::Proceed
}

/// The dialog, its list empty
unsafe fn picker_new(app: *mut AppData, title: *const c_char, placeholder: &CStr) -> Rc<Picker> {
    let dialog = app_dialog_new_empty(title, (*app).window);
    app_dialog_add_button(dialog.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    app_dialog_add_button(dialog.cast(), tr_static("_Edit"), RESPONSE_EDIT);
    app_dialog_add_button(dialog.cast(), tr_static("_Open"), RESPONSE_SHOW);
    app_dialog_set_width(dialog.cast(), 640);
    app_dialog_set_default_response(dialog.cast(), RESPONSE_SHOW);
    let area = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    area.set_margin_top(14);
    area.set_margin_bottom(14);
    area.set_margin_start(16);
    area.set_margin_end(16);
    let content: gtk4::Box = from_glib_none(app_dialog_get_content_area(dialog.cast()).cast::<gtk::GtkBox>());
    content.append(&area);

    let entry = gtk4::SearchEntry::new();
    entry.set_placeholder_text(Some(&placeholder.to_string_lossy()));
    entry.set_search_delay(60);
    area.append(&entry);

    let shown = gtk4::StringList::new(&[]);
    let selection = gtk4::SingleSelection::new(Some(shown.clone()));
    let factory = gtk4::SignalListItemFactory::new();
    let list = gtk4::ListView::new(Some(selection.clone()), Some(factory.clone()));
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_size_request(-1, 340);
    scroll.set_child(Some(&list));
    scroll.add_css_class("dialog-list");
    scroll.set_margin_top(6);
    area.append(&scroll);

    let note = gtk4::Label::new(None);
    note.add_css_class("dim-label");
    note.set_xalign(0.0);
    note.set_margin_top(4);
    area.append(&note);

    let p = Rc::new(Picker {
        app,
        dialog,
        list: list.clone(),
        note,
        shown,
        shown_files: RefCell::new(Vec::new()),
        selection,
        cancellable: gio::Cancellable::new(),
        root: RefCell::new(None),
        files: RefCell::new(None),
        truncated: Cell::new(false),
        query: RefCell::new(CString::default()),
        recent_mode: Cell::new(false),
        folders: RefCell::new(None),
        recent_rank: RefCell::new(None),
    });
    let weak: Weak<Picker> = Rc::downgrade(&p);
    entry.connect_search_changed(glib::clone!(#[strong] weak, move |entry| {
        let Some(p) = weak.upgrade() else { return };
        p.query.replace(cs(entry.text().as_bytes()));
        refilter(&p);
    }));
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(#[strong] weak, move |_, keyval, _, state| {
        weak.upgrade().map_or(glib::Propagation::Proceed, |p| on_entry_key(&p, keyval, state))
    }));
    entry.add_controller(keys);
    factory.connect_setup(|_, item| {
        if let Some(item) = item.downcast_ref::<gtk4::ListItem>() {
            on_setup(item);
        }
    });
    factory.connect_bind(glib::clone!(#[strong] weak, move |_, item| {
        if let (Some(p), Some(item)) = (weak.upgrade(), item.downcast_ref::<gtk4::ListItem>()) {
            on_bind(&p, item);
        }
    }));
    list.connect_activate(glib::clone!(#[strong] weak, move |_, position| {
        let Some(p) = weak.upgrade() else { return };
        p.selection.set_selected(position);
        // SAFETY: the picker's application
        unsafe { choose(&p, false) };
    }));
    update_note(&p, 0);

    // The dialog owns the picker: its handler goes with it
    let dialog_obj: glib::Object = from_glib_none(dialog.cast::<glib::gobject_ffi::GObject>());
    let owner = p.clone();
    dialog_obj.connect_local("response", false, move |args| {
        let response = args.get(1).and_then(|v| v.get::<i32>().ok()).unwrap_or(APP_RESPONSE_CANCEL);
        // SAFETY: the picker's application and dialog
        unsafe {
            if response == RESPONSE_SHOW || response == RESPONSE_EDIT {
                choose(&owner, response == RESPONSE_EDIT);
            } else {
                app_dialog_destroy(owner.dialog.cast());
            }
        }
        None
    });
    app_dialog_present(dialog.cast());
    entry.grab_focus();
    p
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn quick_open_show(app: *mut AppData) {
    if app.is_null() || (*app).window.is_null() || (*app).base_dir.is_null() || app_dialog_is_open((*app).window) != 0 {
        return;
    }
    let root = code_index_project_root(cstr((*app).base_dir).unwrap_or_default());
    let root_c = root.as_deref().map(cstring);
    // the machine's name for its folder
    let root_name = crate::glib::take(remote_path_display_name(app, root_c.as_ref().map_or(std::ptr::null(), |r| r.as_ptr())));
    let title = cstring(&printf_s(tr_cstr("Go to File in %s"), &root_name.unwrap_or_else(|| b"(null)".to_vec())));
    let p = picker_new(app, title.as_ptr(), tr_cstr("Type part of a file name or path"));
    p.root.replace(root.clone());

    let cancel = p.cancellable.clone();
    let weak = Rc::downgrade(&p);
    glib::MainContext::default().spawn_local(async move {
        let worker_cancel = cancel.clone();
        let listed = gio::spawn_blocking(move || list_files(root.as_deref(), &worker_cancel)).await;
        if cancel.is_cancelled() {
            return; // the dialog is gone
        }
        if let (Some(p), Ok((files, truncated))) = (weak.upgrade(), listed) {
            listing_done(&p, files, truncated);
        }
    });
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn quick_open_show_recent(app: *mut AppData) {
    if app.is_null() || (*app).window.is_null() || app_dialog_is_open((*app).window) != 0 {
        return;
    }
    let p = picker_new(app, tr_static("Recent Folders and Files"), tr_cstr("Type part of a folder or file name"));
    p.recent_mode.set(true);
    let mut folders = HashSet::new();
    let mut files = Vec::new();
    let recent: RecentList = nav_history_recent(app);
    let base = cstr((*app).base_dir);
    for dir in &recent.folders {
        let dir = dir.to_bytes();
        if Some(dir) == base {
            continue; // the folder shown
        }
        files.push(cs(dir));
        folders.insert(dir.to_vec());
    }
    for f in &recent.files {
        files.push(f.clone());
    }
    p.folders.replace(Some(folders));
    p.files.replace(Some(files));
    refilter(&p);
}
