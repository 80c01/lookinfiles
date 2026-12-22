//! Side-by-side and unified Diff tabs (preview/diff_tab.rs): movable
//! notebook pages tracked per workspace, read-only with syntax
//! highlighting, synchronized scrolling, intra-line change spans, real
//! source line numbers, hunk navigation and one-key jump to the editor.
//!
//! The tab's state is a Rust struct shared by its page root (the root's
//! data) and held weakly by the closures of its widgets.

use crate::core::app_events::app_notice;
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::file_types::file_content_is_text;
use crate::core::text_encoding;
use crate::core::vfs::{vfs_is_remote, vfs_read};
use crate::editor::editor::editor_open_at;
use crate::editor::editor_notebooks::{add_page_like_file, page_set_movable, remove_page};
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::explorer::nav_keys::{nav_keys_lookup, PANEL_NEXT, PANEL_PREV, PENDING, PREFIX_NONE, TAB_CLOSE, TAB_NEXT,
                                TAB_PREV};
use crate::formats::side_diff::{side_diff_compute, SideDiffDoc};
use crate::gettext::{tr, tr_static_cstr};
use crate::git::git_mirror::git_mirror_head_blob;
use crate::git::git_utils::git_read_head_blob;
use crate::glib::{basename, cstr, printf_s, strdup};
use crate::gtk_glue::{adopt, rust_data, set_rust_data};
use crate::preview::diff_tab_render::{diff_render_split, diff_render_unified, DiffDocRef, DiffGutterPane, DiffUnified};
use crate::theme::icons::{icon_button, icon_image};
use crate::theme::palette::{palette_color, PAL_DIFF_ADDED_FG, PAL_DIFF_REMOVED_FG, PAL_FG_SUBTLE};
#[cfg(have_gsv)]
use crate::theme::text_style::vscode_scheme;
use crate::theme::text_style::{buffer_language, view_monospace, view_text_padding};
use crate::widgets::focus_route;
use crate::widgets::panels::{nav_style, use_thin_handle};
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib, ToGlibPtr};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicPtr, Ordering};

type Gboolean = glib::ffi::gboolean;
type GtkWidget = gtk::ffi::GtkWidget;

/// The key of the tab's state on its page root
const DIFF_TAB_KEY: &str = "diff-tab";
const DIFF_MAX_BYTES: u64 = 4 * 1024 * 1024;
const DIFF_TAB_MAX_CHARS: c_int = 24;
use crate::core::file_types::FILE_SNIFF_BYTES;

/// DiffSourceKind
const DIFF_SRC_FILES: c_int = 0;
const DIFF_SRC_HEAD: c_int = 1;
const DIFF_SRC_TEXTS: c_int = 2;

// GDK key values (gdkkeysyms.h)
const KEY_C: c_uint = gdk::ffi::GDK_KEY_c as c_uint;
const KEY_N: c_uint = gdk::ffi::GDK_KEY_n as c_uint;
const KEY_P: c_uint = gdk::ffi::GDK_KEY_p as c_uint;
const KEY_BRACKETLEFT: c_uint = 0x05b;
const KEY_BRACKETRIGHT: c_uint = 0x05d;
const KEY_UP: c_uint = 0xff52;
const KEY_DOWN: c_uint = 0xff54;
const KEY_F5: c_uint = gdk::ffi::GDK_KEY_F5 as c_uint;
const KEY_RETURN: c_uint = 0xff0d;
const KEY_KP_ENTER: c_uint = 0xff8d;

struct DiffTab {
    app: *mut AppData,
    /// The page root (it holds this state: weak here)
    root: glib::WeakRef<gtk::Widget>,
    tab_label: gtk::Widget,
    stats_label: gtk::Label,
    hunk_label: gtk::Label,
    prev_btn: gtk::Button,
    next_btn: gtk::Button,
    refresh_btn: gtk::Button,
    edit_btn: gtk::Button,
    stack: gtk::Stack,

    // Split view
    left_hdr: gtk::Label,
    right_hdr: gtk::Label,
    left_scroll: gtk::ScrolledWindow,
    right_scroll: gtk::ScrolledWindow,
    left_view: gtk::TextView,
    right_view: gtk::TextView,
    left_buf: gtk::TextBuffer,
    right_buf: gtk::TextBuffer,
    left_gutter: DiffGutterPane,
    right_gutter: DiffGutterPane,
    syncing_scroll: Cell<bool>,

    // Unified view
    unified_view: gtk::TextView,
    unified_buf: gtk::TextBuffer,
    /// The lines of the unified diff shown
    unified: RefCell<DiffUnified>,

    // Source configuration
    src: DiffSource,
    swapped: Cell<bool>,

    // Computed diff & state
    doc: DiffDocRef,
    /// 0-based index into doc->hunks, or -1
    current_hunk: Cell<c_int>,
    cancellable: RefCell<Option<gtk::gio::Cancellable>>,
    closed: Cell<bool>,
    /// '[' or ']' for Vim [c / ]c
    pending_key: Cell<c_uint>,
    nav_prefix: Cell<c_int>,
}

/// What a tab compares
struct DiffSource {
    kind: c_int,
    left_label: String,
    right_label: String,
    left_path: Option<Vec<u8>>,
    right_path: Option<Vec<u8>>,
    left_text: Option<Vec<u8>>,
    right_text: Option<Vec<u8>>,
    lang_hint: Option<CString>,
}

impl Drop for DiffTab {
    fn drop(&mut self) {
        if let Some(c) = self.cancellable.get_mut().take() {
            c.cancel();
        }
    }
}

/// A raw pointer of a widget, for the modules still on the C API
fn raw(w: &impl IsA<gtk::Widget>) -> *mut GtkWidget {
    w.upcast_ref::<gtk::Widget>().to_glib_none().0
}

/// The widget C passes in, borrowed; None for NULL
fn borrowed(w: *mut GtkWidget) -> Option<Borrowed<gtk::Widget>> {
    // SAFETY: NULL or a live widget of the caller, used during the call
    (!w.is_null()).then(|| unsafe { from_glib_borrow(w) })
}

/// The main window of the application
fn app_window(app: *mut AppData) -> Option<gtk::Window> {
    // SAFETY: the application (AppData stays raw until step 6); its window
    unsafe { borrowed((*app).window.ptr().cast()).and_then(|w| w.downcast_ref::<gtk::Window>().cloned()) }
}

/// The preview notebook of the application
fn app_notebook(app: *mut AppData) -> Option<gtk::Notebook> {
    // SAFETY: as above
    unsafe { borrowed((*app).notebook.ptr()).and_then(|w| w.downcast_ref::<gtk::Notebook>().cloned()) }
}

// ---------------------------------------------------------------------------
// Selected file for "Select for Compare" (one per application)
// ---------------------------------------------------------------------------

static COMPARE_SELECTED: AtomicPtr<c_char> = AtomicPtr::new(null_mut());

/// # Safety
/// `app` NULL or the application, `path` NULL or a C string.
pub unsafe extern "C" fn diff_tab_select_for_compare(app: *mut AppData, path: *const c_char) {
    let new = if !path.is_null() && *path != 0 { glib::ffi::g_strdup(path) } else { null_mut() };
    let old = COMPARE_SELECTED.swap(new, Ordering::Relaxed);
    glib::ffi::g_free(old.cast());
    if !app.is_null() && !new.is_null() {
        let msg = printf_s(&tr("Selected “%s” for compare"), basename(cstr(new).unwrap_or_default()));
        let msg = strdup(&msg);
        app_notice(app, msg, glib::ffi::GFALSE);
        glib::ffi::g_free(msg.cast());
    }
}

/// # Safety
/// Any app pointer (unused).
pub unsafe extern "C" fn diff_tab_selected_for_compare(_app: *mut AppData) -> *const c_char {
    COMPARE_SELECTED.load(Ordering::Relaxed)
}

/// # Safety
/// Any app pointer (unused).
pub unsafe extern "C" fn diff_tab_free(_app: *mut AppData) {
    let old = COMPARE_SELECTED.swap(null_mut(), Ordering::Relaxed);
    glib::ffi::g_free(old.cast());
}

fn tab_of(page: &gtk::Widget) -> Option<Rc<DiffTab>> {
    rust_data::<_, DiffTab>(page, DIFF_TAB_KEY)
}

/// A Diff tab's page root
pub fn diff_tab_is_page(page: &gtk::Widget) -> bool {
    tab_of(page).is_some()
}

fn notebook_of(page: &gtk::Widget) -> Option<gtk::Notebook> {
    page.parent().and_downcast::<gtk::Notebook>()
}

fn close_tab(dt: &DiffTab) {
    if dt.closed.get() {
        return;
    }
    dt.closed.set(true);
    if let Some(c) = dt.cancellable.borrow().as_ref() {
        c.cancel();
    }
    let app = dt.app;
    let Some(root) = dt.root.upgrade() else {
        return;
    };
    let focus_back = focus_route::return_target(app, root.upcast_ref());
    // SAFETY: the application and the page root (held here while it goes)
    unsafe { remove_page(app, &root) };
    focus_route::return_focus(app, focus_back, &root);
}

/// The tab menu closes the page
unsafe extern "C" fn on_close_page(child: *mut GtkWidget, _data: *mut c_void) {
    if let Some(dt) = borrowed(child).and_then(|c| tab_of(&c)) {
        close_tab(&dt);
    }
}

fn on_tab_right_click(dt: &DiffTab) {
    let Some(root) = dt.root.upgrade() else {
        return;
    };
    // SAFETY: the application, the page root and its tab label (alive)
    unsafe { editor_page_show_context_menu(dt.app, raw(&root), raw(&dt.tab_label), Some(on_close_page), null_mut()) };
}

fn on_root_destroy(root: &gtk::Widget, app: *mut AppData, dt: &Weak<DiffTab>) {
    if let Some(c) = dt.upgrade().and_then(|dt| dt.cancellable.borrow().clone()) {
        c.cancel();
    }
    // SAFETY: the application's array of Diff page roots
    unsafe {
        if !app.is_null() && !(*app).diff_pages.is_null() {
            glib::ffi::g_ptr_array_remove((*app).diff_pages, raw(root).cast());
        }
    }
}

// ---------------------------------------------------------------------------
// Synchronized scrolling
// ---------------------------------------------------------------------------

fn sync_adj(from: &gtk::Adjustment, to: &gtk::Adjustment, dt: &DiffTab) {
    if dt.syncing_scroll.get() {
        return;
    }
    dt.syncing_scroll.set(true);
    let val = from.value();
    let lower = to.lower();
    let up = to.upper() - to.page_size();
    let max_v = if lower > up { lower } else { up };
    // CLAMP(val, lower, max_v)
    let v = if val > max_v {
        max_v
    } else if val < lower {
        lower
    } else {
        val
    };
    to.set_value(v);
    dt.syncing_scroll.set(false);
}

fn is_unified_mode(dt: &DiffTab) -> bool {
    dt.stack.visible_child_name().as_deref() == Some("unified")
}

/// The hunks of the mode shown (none without a diff in split mode)
fn shown_hunks(dt: &DiffTab, unified: bool) -> Vec<c_uint> {
    if unified {
        dt.unified.borrow().hunks.clone()
    } else {
        dt.doc.borrow().as_ref().map(|d| d.hunks.clone()).unwrap_or_default()
    }
}

fn update_hunk_ui(dt: &DiffTab) {
    let hunks = shown_hunks(dt, is_unified_mode(dt));
    let total = hunks.len() as c_uint;
    dt.prev_btn.set_sensitive(total > 0);
    dt.next_btn.set_sensitive(total > 0);
    let cur = dt.current_hunk.get();
    if total == 0 {
        dt.hunk_label.set_text("");
    } else if cur >= 0 && (cur as c_uint) < total {
        dt.hunk_label.set_text(&format!("{}/{}", cur + 1, total));
    } else {
        dt.hunk_label.set_text(&format!("0/{}", total));
    }
}

/// The start of line row of buf (its end past the last line)
fn line_iter(buf: &gtk::TextBuffer, row: c_int) -> gtk::TextIter {
    buf.iter_at_line(row).unwrap_or_else(|| buf.end_iter())
}

fn jump_to_hunk(dt: &DiffTab, idx: c_int) {
    let unified = is_unified_mode(dt);
    let hunks = shown_hunks(dt, unified);
    if hunks.is_empty() {
        return;
    }
    let n = hunks.len() as c_int;
    let mut idx = idx;
    if idx < 0 {
        idx = n - 1;
    }
    if idx >= n {
        idx = 0;
    }
    dt.current_hunk.set(idx);

    let row = hunks[idx as usize] as c_int;
    let (buf, view) = if unified { (&dt.unified_buf, &dt.unified_view) } else { (&dt.right_buf, &dt.right_view) };
    let mut it = line_iter(buf, row);
    buf.place_cursor(&it);
    view.scroll_to_iter(&mut it, 0.0, true, 0.0, 0.25);
    if !unified {
        let lit = line_iter(&dt.left_buf, row);
        dt.left_buf.place_cursor(&lit);
    }
    update_hunk_ui(dt);
}

fn step_hunk(dt: &DiffTab, dir: c_int) {
    let hunks = shown_hunks(dt, is_unified_mode(dt));
    if hunks.is_empty() {
        return;
    }
    let cur = dt.current_hunk.get();
    let next = if cur < 0 {
        if dir > 0 {
            0
        } else {
            hunks.len() as c_int - 1
        }
    } else {
        cur + dir
    };
    jump_to_hunk(dt, next);
}

fn update_headers(dt: &DiffTab) {
    let src = &dt.src;
    let swapped = dt.swapped.get();
    let (l, r) = if swapped { (&src.right_label, &src.left_label) } else { (&src.left_label, &src.right_label) };
    dt.left_hdr.set_text(l);
    dt.right_hdr.set_text(r);

    let edit_target = if swapped {
        src.left_path.as_ref().or(src.right_path.as_ref())
    } else {
        src.right_path.as_ref().or(src.left_path.as_ref())
    };
    dt.edit_btn.set_visible(edit_target.is_some());
    dt.refresh_btn.set_visible(src.kind != DIFF_SRC_TEXTS);
}

/// The stats of a diff with changes, as Pango markup
fn stats_markup(doc: &SideDiffDoc) -> String {
    let n_hunks = doc.hunks.len() as c_uint;
    let color = |role| glib::markup_escape_text(&String::from_utf8_lossy(palette_color(role as c_int).to_bytes()));
    let text = |s: CString| glib::markup_escape_text(&s.to_string_lossy());
    format!("<span foreground=\"{}\">+{}</span>  <span foreground=\"{}\">-{}</span>  <span foreground=\"{}\">· {} {}{}</span>",
            color(PAL_DIFF_ADDED_FG), doc.added, color(PAL_DIFF_REMOVED_FG), doc.removed, color(PAL_FG_SUBTLE), n_hunks,
            text(if n_hunks == 1 { tr("hunk") } else { tr("hunks") }),
            if doc.truncated { text(tr(" (truncated)")) } else { glib::GString::new() })
}

fn apply_diff_result(dt: &DiffTab, result: Result<SideDiffDoc, Vec<u8>>) {
    *dt.doc.borrow_mut() = None;
    dt.current_hunk.set(-1);
    update_headers(dt);

    let doc = match result {
        Ok(doc) => doc,
        Err(msg) => {
            let msg = String::from_utf8_lossy(crate::glib::until_nul(&msg)).into_owned();
            dt.stats_label.set_text(&msg);
            dt.left_buf.set_text(&msg);
            dt.right_buf.set_text(&msg);
            dt.unified_buf.set_text(&msg);
            dt.unified.borrow_mut().hunks.clear();
            update_hunk_ui(dt);
            return;
        }
    };

    let n_hunks = doc.hunks.len();
    if n_hunks == 0 {
        dt.stats_label.set_text(&tr("Files are identical").to_string_lossy());
    } else {
        dt.stats_label.set_markup(&stats_markup(&doc));
    }

    if let Some(hint) = &dt.src.lang_hint {
        buffer_language(&dt.left_buf, Some(hint.as_bytes()), false);
        buffer_language(&dt.right_buf, Some(hint.as_bytes()), false);
    }
    diff_render_split(&doc, &dt.left_buf, &dt.right_buf, Some(&dt.left_gutter), Some(&dt.right_gutter));
    let unified = diff_render_unified(&doc, &dt.unified_buf);
    *dt.unified.borrow_mut() = unified;
    // Kept after the rendering, which reads the diff from the gutters
    *dt.doc.borrow_mut() = Some(doc);
    dt.left_gutter.refresh();
    dt.right_gutter.refresh();
    update_hunk_ui(dt);
    if n_hunks > 0 {
        jump_to_hunk(dt, 0);
    }
}

// ---------------------------------------------------------------------------
// Worker: read files / HEAD blob and compute SideDiffDoc
// ---------------------------------------------------------------------------

/// What the worker thread reads and compares (its own copies)
struct DiffJob {
    src_kind: c_int,
    left_path: Option<Vec<u8>>,
    right_path: Option<Vec<u8>>,
    left_text: Option<Vec<u8>>,
    right_text: Option<Vec<u8>>,
    swapped: bool,
}

/// The file's name, for the messages
fn base_name(path: &[u8]) -> Vec<u8> {
    let p = crate::glib::path_from_bytes(path);
    gtk4::glib::filename_display_basename(p).as_bytes().to_vec()
}

/// The bytes of path (over SFTP for a remote machine's file); Err(true)
/// when it is larger than DIFF_MAX_BYTES, Err(false) when it cannot be read
fn load_bytes(path: &[u8]) -> Result<Vec<u8>, bool> {
    if vfs_is_remote(path) {
        let cpath = crate::glib::cstring(path);
        let mut size: u64 = 0;
        // SAFETY: a C string; the bytes returned are ours (copied, then freed)
        unsafe {
            let bytes: *mut glib::ffi::GBytes = vfs_read(cpath.as_ptr(), DIFF_MAX_BYTES + 1, &mut size, null_mut(), null_mut()).cast();
            if bytes.is_null() {
                return Err(false);
            }
            let bytes: glib::Bytes = glib::translate::from_glib_full(bytes);
            if size > DIFF_MAX_BYTES || bytes.len() as u64 > DIFF_MAX_BYTES {
                return Err(true);
            }
            return Ok(bytes.to_vec());
        }
    }
    let p = crate::glib::path_from_bytes(path);
    let meta = std::fs::metadata(&p).map_err(|_| false)?;
    if meta.len() > DIFF_MAX_BYTES {
        return Err(true);
    }
    std::fs::read(&p).map_err(|_| false)
}

/// The text of path as UTF-8, else the message saying why not
fn read_text_file(path: &[u8]) -> Result<Vec<u8>, Vec<u8>> {
    let raw = load_bytes(path).map_err(|too_large| {
        let base = base_name(path);
        if too_large { printf_s(&tr("%s is too large to compare"), &base) } else { printf_s(&tr("Cannot read %s"), &base) }
    })?;
    if crate::glib::utf8_valid(&raw) {
        return Ok(raw);
    }
    if !file_content_is_text(&raw[..raw.len().min(FILE_SNIFF_BYTES)]) {
        return Err(printf_s(&tr("%s is a binary file: cannot compare as text"), &base_name(path)));
    }
    // (up to a NUL byte, as the C string it was)
    Ok(crate::glib::until_nul(text_encoding::to_utf8(&raw).0.as_bytes()).to_vec())
}

/// The worker thread: the diff, the message saying why there is none, or
/// None when cancelled
fn diff_work(job: DiffJob, cancel: &gtk4::gio::Cancellable) -> Option<Result<SideDiffDoc, Vec<u8>>> {
    if cancel.is_cancelled() {
        return None;
    }
    let right_path = job.right_path.unwrap_or_default();
    let (l, r) = if job.src_kind == DIFF_SRC_FILES {
        let l = match read_text_file(&job.left_path.unwrap_or_default()) {
            Ok(l) => l,
            Err(e) => return (!cancel.is_cancelled()).then_some(Err(e)),
        };
        if cancel.is_cancelled() {
            return None;
        }
        match read_text_file(&right_path) {
            Ok(r) => (l, r),
            Err(e) => return (!cancel.is_cancelled()).then_some(Err(e)),
        }
    } else if job.src_kind == DIFF_SRC_HEAD {
        // A remote machine's file: from the copy of its repository's .git
        let l = if vfs_is_remote(&right_path) {
            git_mirror_head_blob(&right_path, Some(cancel))
        } else {
            git_read_head_blob(&right_path)
        };
        let l = l.unwrap_or_default();
        if cancel.is_cancelled() {
            return None;
        }
        let r = match job.right_text {
            Some(t) => t,
            None => match read_text_file(&right_path) {
                Ok(r) => r,
                Err(e) => return (!cancel.is_cancelled()).then_some(Err(e)),
            },
        };
        (l, r)
    } else {
        (job.left_text.unwrap_or_default(), job.right_text.unwrap_or_default())
    };
    if cancel.is_cancelled() {
        return None;
    }
    Some(Ok(if job.swapped { side_diff_compute(&r, &l) } else { side_diff_compute(&l, &r) }))
}

fn start_diff_load(dt: &Rc<DiffTab>) {
    if let Some(old) = dt.cancellable.borrow_mut().take() {
        old.cancel();
    }
    let cancellable = gtk::gio::Cancellable::new();
    *dt.cancellable.borrow_mut() = Some(cancellable.clone());
    dt.stats_label.set_text(&tr("Comparing…").to_string_lossy());

    let src = &dt.src;
    let job = DiffJob {
        src_kind: src.kind,
        left_path: src.left_path.clone(),
        right_path: src.right_path.clone(),
        left_text: src.left_text.clone(),
        right_text: src.right_text.clone(),
        swapped: dt.swapped.get(),
    };
    let cancel = cancellable.clone();
    let worker = gtk::gio::spawn_blocking(move || diff_work(job, &cancel));
    let weak = Rc::downgrade(dt);
    glib::MainContext::default().spawn_local(async move {
        let result = worker.await.ok().flatten();
        // The cancellable first: a tab destroyed while its worker ran
        // cancelled it
        if cancellable.is_cancelled() {
            return;
        }
        let (Some(result), Some(dt)) = (result, weak.upgrade()) else { return };
        if dt.closed.get() {
            return;
        }
        apply_diff_result(&dt, result);
    });
}

// ---------------------------------------------------------------------------
// Actions & keyboard navigation
// ---------------------------------------------------------------------------

/// The line of the cursor of buf
fn cursor_line(buf: &gtk::TextBuffer) -> usize {
    buf.iter_at_mark(&buf.get_insert()).line() as c_uint as usize
}

fn open_current_in_editor(dt: &DiffTab) {
    if dt.app.is_null() {
        return;
    }
    let src = &dt.src;
    let (lpath, rpath) = if dt.swapped.get() {
        (src.right_path.as_deref(), src.left_path.as_deref())
    } else {
        (src.left_path.as_deref(), src.right_path.as_deref())
    };
    let mut target: Option<&[u8]> = None;
    let mut line: c_int = 0;

    let rows = dt.doc.borrow().as_ref().map(|d| d.rows.iter().map(|r| (r.left_line, r.right_line)).collect::<Vec<_>>());
    if is_unified_mode(dt) {
        let uline = cursor_line(&dt.unified_buf);
        let u = dt.unified.borrow();
        if uline < u.src_lines.len() {
            let sl = u.src_lines[uline];
            let sr = u.src_right.get(uline).copied().unwrap_or(false);
            target = if sr && rpath.is_some() { rpath } else { lpath.or(rpath) };
            line = (sl - 1).max(0);
        }
    } else if let Some(rows) = rows.filter(|r| !r.is_empty()) {
        let focus = app_window(dt.app).and_then(|w| GtkWindowExt::focus(&w));
        let on_left = focus.as_ref() == Some(dt.left_view.upcast_ref());
        let buf = if on_left { &dt.left_buf } else { &dt.right_buf };
        let row_idx = cursor_line(buf).min(rows.len() - 1);
        let r = &rows[row_idx];
        if on_left && lpath.is_some() {
            target = lpath;
            line = if r.0 > 0 { r.0 - 1 } else { (r.1 - 1).max(0) };
        } else if rpath.is_some() {
            target = rpath;
            line = if r.1 > 0 { r.1 - 1 } else { (r.0 - 1).max(0) };
        } else if lpath.is_some() {
            target = lpath;
            line = if r.0 > 0 { r.0 - 1 } else { 0 };
        }
    }
    if let Some(target) = target.or(rpath).or(lpath) {
        let target = crate::glib::cstring(target);
        // SAFETY: the application and a C string
        unsafe { editor_open_at(dt.app, target.as_ptr(), line, 0) };
    }
}

fn on_key_pressed(dt: &Rc<DiffTab>, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    let keyval: c_uint = keyval.into_glib();
    let ctrl_m = state.contains(gdk::ModifierType::CONTROL_MASK);
    let alt_m = state.contains(gdk::ModifierType::ALT_MASK);
    let shift_m = state.contains(gdk::ModifierType::SHIFT_MASK);

    // Vim ]c / [c hunk navigation
    let prev = dt.pending_key.replace(0);
    if prev != 0 && !ctrl_m && !alt_m && keyval == KEY_C {
        step_hunk(dt, if prev == KEY_BRACKETRIGHT { 1 } else { -1 });
        return glib::Propagation::Stop;
    }
    if !ctrl_m && !alt_m && (keyval == KEY_BRACKETRIGHT || keyval == KEY_BRACKETLEFT) {
        dt.pending_key.set(keyval);
        return glib::Propagation::Stop;
    }

    // Alt+Down / Alt+Up (every mode), Emacs M-n / M-p
    if alt_m && !ctrl_m && !shift_m {
        if keyval == KEY_DOWN || keyval == KEY_N {
            step_hunk(dt, 1);
            return glib::Propagation::Stop;
        }
        if keyval == KEY_UP || keyval == KEY_P {
            step_hunk(dt, -1);
            return glib::Propagation::Stop;
        }
    }

    if !ctrl_m && !alt_m && !shift_m {
        if keyval == KEY_F5 && dt.src.kind != DIFF_SRC_TEXTS {
            start_diff_load(dt);
            return glib::Propagation::Stop;
        }
        if keyval == KEY_RETURN || keyval == KEY_KP_ENTER {
            open_current_in_editor(dt);
            return glib::Propagation::Stop;
        }
    }

    // Panel/tab navigation keys from the global mode
    let style = nav_style(dt.app);
    let mut next_pref = PREFIX_NONE;
    let act = nav_keys_lookup(style, dt.nav_prefix.get(), keyval, state.bits(), Some(&mut next_pref));
    dt.nav_prefix.set(next_pref);
    if act == PENDING {
        return glib::Propagation::Stop;
    }
    if act == PANEL_NEXT || act == PANEL_PREV || act == TAB_CLOSE || act == TAB_NEXT || act == TAB_PREV {
        if let Some(root) = dt.root.upgrade() {
            focus_route::panel_action(dt.app, Some(root.upcast_ref()), act);
        }
        return glib::Propagation::Stop;
    }
    glib::Propagation::Proceed
}

// ---------------------------------------------------------------------------
// Widget construction & tab creation
// ---------------------------------------------------------------------------

/// A read-only diff view and its buffer (a source view with GtkSourceView)
fn make_diff_view() -> (gtk::TextView, gtk::TextBuffer) {
    #[cfg(have_gsv)]
    let (view, buf) = {
        let buf = sourceview5::Buffer::new(None);
        (sourceview5::View::with_buffer(&buf).upcast::<gtk::TextView>(), buf.upcast::<gtk::TextBuffer>())
    };
    #[cfg(not(have_gsv))]
    let (view, buf) = {
        let buf = gtk::TextBuffer::new(None);
        (gtk::TextView::with_buffer(&buf), buf)
    };
    view.set_editable(false);
    view.set_cursor_visible(true);
    view.set_wrap_mode(gtk::WrapMode::None);
    view_monospace(&view, true);
    view_text_padding(&view);
    #[cfg(have_gsv)]
    vscode_scheme(&buf, &view);
    (view, buf)
}

/// The double click on a view opens the file at the line
fn view_open_on_double_click(view: &gtk::TextView, dt: &Weak<DiffTab>) {
    let click = gtk::GestureClick::new();
    let dt = dt.clone();
    click.connect_pressed(move |_, n_press, _, _| {
        if let (2, Some(dt)) = (n_press, dt.upgrade()) {
            open_current_in_editor(&dt);
        }
    });
    view.add_controller(click);
}

fn tab_label_new(title: &str) -> gtk::Widget {
    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    hbox.append(&icon_image(c"view-dual"));

    let lbl = gtk::Label::new(Some(title));
    lbl.set_ellipsize(gtk::pango::EllipsizeMode::End);
    lbl.set_max_width_chars(DIFF_TAB_MAX_CHARS);
    // As wide as the title (up to DIFF_TAB_MAX_CHARS) even when tabs are crowded
    lbl.set_width_chars((title.chars().count() as c_int).min(DIFF_TAB_MAX_CHARS));
    hbox.append(&lbl);
    hbox.set_tooltip_text(Some(title));
    hbox.upcast()
}

/// The clicks on the tab label: its menu, a middle click closes the tab
fn tab_label_connect(label: &gtk::Widget, dt: &Weak<DiffTab>) {
    let rclick = gtk::GestureClick::new();
    rclick.set_button(gdk::BUTTON_SECONDARY);
    rclick.connect_pressed(glib::clone!(#[strong] dt, move |g, _, _, _| {
        g.set_state(gtk::EventSequenceState::Claimed);
        if let Some(dt) = dt.upgrade() {
            on_tab_right_click(&dt);
        }
    }));
    label.add_controller(rclick);

    let mclick = gtk::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    mclick.connect_released(glib::clone!(#[strong] dt, move |g, _, _, _| {
        g.set_state(gtk::EventSequenceState::Claimed);
        if let Some(dt) = dt.upgrade() {
            close_tab(&dt);
        }
    }));
    label.add_controller(mclick);
}

fn header_new(text: &str) -> gtk::Label {
    let hdr = gtk::Label::new(Some(text));
    hdr.add_css_class("diff-pane-header");
    hdr.set_xalign(0.0);
    hdr.set_ellipsize(gtk::pango::EllipsizeMode::Start);
    hdr
}

fn scroll_new(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hexpand(true);
    scroll.set_vexpand(true);
    scroll.set_child(Some(child));
    scroll
}

fn diff_bar_button(icon: &CStr, tip: &'static str) -> gtk::Button {
    let b = icon_button(icon, Some(tr_static_cstr(tip)));
    b.set_focusable(false);
    b
}

/// The buttons of the bar, with their handlers
fn bar_connect(b: &gtk::Button, dt: &Weak<DiffTab>, handler: fn(&Rc<DiffTab>)) {
    let dt = dt.clone();
    b.connect_clicked(move |_| {
        if let Some(dt) = dt.upgrade() {
            handler(&dt);
        }
    });
}

/// The other view follows the scrolling of a view (to_other picks the
/// adjustment of the other side)
fn scroll_connect(from: &gtk::Adjustment, dt: &Weak<DiffTab>, to_other: fn(&DiffTab) -> gtk::Adjustment) {
    let dt = dt.clone();
    from.connect_value_changed(move |adj| {
        if let Some(dt) = dt.upgrade() {
            sync_adj(adj, &to_other(&dt), &dt);
        }
    });
}

fn diff_tab_create(app: *mut AppData, title: &str, src: DiffSource) {
    adopt();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.set_hexpand(true);
    root.set_vexpand(true);

    // Top toolbar
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    bar.add_css_class("diff-tab-bar");

    let stats_label = gtk::Label::new(Some(&tr("Comparing…").to_string_lossy()));
    stats_label.set_xalign(0.0);
    stats_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    stats_label.set_hexpand(true);
    bar.append(&stats_label);

    let hunk_label = gtk::Label::new(Some(""));
    hunk_label.add_css_class("dim-label");
    bar.append(&hunk_label);

    let nav_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    nav_box.add_css_class("linked");
    let prev_btn = diff_bar_button(c"go-previous", "Previous Hunk (Alt+Up / [c)");
    let next_btn = diff_bar_button(c"go-next", "Next Hunk (Alt+Down / ]c)");
    nav_box.append(&prev_btn);
    nav_box.append(&next_btn);
    bar.append(&nav_box);

    let mode_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    mode_box.add_css_class("linked");
    let split_btn = gtk::ToggleButton::with_label(&tr("Split").to_string_lossy());
    let unified_btn = gtk::ToggleButton::with_label(&tr("Unified").to_string_lossy());
    unified_btn.set_group(Some(&split_btn));
    split_btn.set_active(true);
    split_btn.set_focusable(false);
    unified_btn.set_focusable(false);
    mode_box.append(&split_btn);
    mode_box.append(&unified_btn);
    bar.append(&mode_box);

    let swap_btn = diff_bar_button(c"swap-horizontal", "Swap Left and Right Sides");
    bar.append(&swap_btn);
    let refresh_btn = diff_bar_button(c"view-refresh", "Refresh Comparison (F5)");
    bar.append(&refresh_btn);
    let edit_btn = diff_bar_button(c"document-edit", "Edit File at Current Line (Enter)");
    bar.append(&edit_btn);

    root.append(&bar);

    // Stack: Split vs Unified
    let stack = gtk::Stack::new();
    stack.set_hexpand(true);
    stack.set_vexpand(true);

    // Split page
    let paned = gtk::Paned::new(gtk::Orientation::Horizontal);
    use_thin_handle(&paned);
    paned.set_resize_start_child(true);
    paned.set_resize_end_child(true);
    paned.set_shrink_start_child(true);
    paned.set_shrink_end_child(true);

    let doc = DiffDocRef::default();
    let lbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let left_hdr = header_new(&src.left_label);
    lbox.append(&left_hdr);
    let (left_view, left_buf) = make_diff_view();
    let left_scroll = scroll_new(&left_view);
    lbox.append(&left_scroll);
    let left_gutter = DiffGutterPane::new(&doc, &left_view, &left_scroll, false);

    let rbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let right_hdr = header_new(&src.right_label);
    rbox.append(&right_hdr);
    let (right_view, right_buf) = make_diff_view();
    let right_scroll = scroll_new(&right_view);
    rbox.append(&right_scroll);
    let right_gutter = DiffGutterPane::new(&doc, &right_view, &right_scroll, true);

    paned.set_start_child(Some(&lbox));
    paned.set_end_child(Some(&rbox));
    stack.add_named(&paned, Some("split"));

    // Unified page
    let (unified_view, unified_buf) = make_diff_view();
    let unified_scroll = scroll_new(&unified_view);
    stack.add_named(&unified_scroll, Some("unified"));

    stack.set_visible_child_name("split");
    root.append(&stack);

    focus_route::mark_focus(&right_view);
    page_set_movable(root.upcast_ref());

    let root_w: gtk::Widget = root.clone().upcast();
    let dt = Rc::new(DiffTab {
        app,
        root: root_w.downgrade(),
        tab_label: tab_label_new(title),
        stats_label,
        hunk_label,
        prev_btn,
        next_btn,
        refresh_btn,
        edit_btn,
        stack,
        left_hdr,
        right_hdr,
        left_scroll,
        right_scroll,
        left_view,
        right_view,
        left_buf,
        right_buf,
        left_gutter,
        right_gutter,
        syncing_scroll: Cell::new(false),
        unified_view,
        unified_buf,
        unified: RefCell::new(DiffUnified::default()),
        src,
        swapped: Cell::new(false),
        doc,
        current_hunk: Cell::new(-1),
        cancellable: RefCell::new(None),
        closed: Cell::new(false),
        pending_key: Cell::new(0),
        nav_prefix: Cell::new(PREFIX_NONE),
    });
    let weak = Rc::downgrade(&dt);

    bar_connect(&dt.prev_btn, &weak, |dt| step_hunk(dt, -1));
    bar_connect(&dt.next_btn, &weak, |dt| step_hunk(dt, 1));
    for (btn, unified) in [(&split_btn, false), (&unified_btn, true)] {
        btn.connect_toggled(glib::clone!(#[strong] weak, move |btn| {
            let Some(dt) = weak.upgrade().filter(|_| btn.is_active()) else { return };
            dt.stack.set_visible_child_name(if unified { "unified" } else { "split" });
            dt.current_hunk.set(-1);
            update_hunk_ui(&dt);
            if unified { dt.unified_view.grab_focus() } else { dt.right_view.grab_focus() };
        }));
    }
    bar_connect(&swap_btn, &weak, |dt| {
        dt.swapped.set(!dt.swapped.get());
        start_diff_load(dt);
    });
    bar_connect(&dt.refresh_btn, &weak, start_diff_load);
    bar_connect(&dt.edit_btn, &weak, |dt| open_current_in_editor(dt));
    for view in [&dt.left_view, &dt.right_view, &dt.unified_view] {
        view_open_on_double_click(view, &weak);
    }
    scroll_connect(&dt.left_scroll.vadjustment(), &weak, |dt| dt.right_scroll.vadjustment());
    scroll_connect(&dt.right_scroll.vadjustment(), &weak, |dt| dt.left_scroll.vadjustment());
    scroll_connect(&dt.left_scroll.hadjustment(), &weak, |dt| dt.right_scroll.hadjustment());
    scroll_connect(&dt.right_scroll.hadjustment(), &weak, |dt| dt.left_scroll.hadjustment());

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(#[strong] weak, move |_, keyval, _, state| {
        match weak.upgrade() {
            Some(dt) => on_key_pressed(&dt, keyval, state),
            None => glib::Propagation::Proceed,
        }
    }));
    root.add_controller(keys);

    tab_label_connect(&dt.tab_label, &weak);
    set_rust_data(&root_w, DIFF_TAB_KEY, dt.clone());
    root_w.connect_destroy(glib::clone!(#[strong] weak, move |root| on_root_destroy(root, app, &weak)));

    // SAFETY: the application and its array of Diff page roots (unowned)
    unsafe {
        if (*app).diff_pages.is_null() {
            (*app).diff_pages = glib::ffi::g_ptr_array_new();
        }
        glib::ffi::g_ptr_array_add((*app).diff_pages, raw(&root_w).cast());
        add_page_like_file(app, &root_w, Some(&dt.tab_label));
    }
    if let Some(nb) = notebook_of(&root_w) {
        nb.set_current_page(nb.page_num(&root_w));
    }
    dt.right_view.grab_focus();
    update_headers(&dt);
    start_diff_load(&dt);
}

// ---------------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------------

/// The bytes of a C string, owned; None for NULL
fn own(p: *const c_char) -> Option<Vec<u8>> {
    // SAFETY: NULL or a C string of the caller
    unsafe { cstr(p) }.map(<[u8]>::to_vec)
}

/// The text of a C string for a label, or dflt for NULL
fn label_text(p: *const c_char, dflt: &str) -> String {
    match own(p) {
        Some(b) => String::from_utf8_lossy(&b).into_owned(),
        None => tr(dflt).to_string_lossy().into_owned(),
    }
}

/// Whether the application has its preview notebook
fn has_notebook(app: *mut AppData) -> bool {
    // SAFETY: NULL or the application
    !app.is_null() && unsafe { !(*app).notebook.ptr().is_null() }
}

/// # Safety
/// `app` NULL or the application; paths NULL or C strings.
pub unsafe extern "C" fn diff_tab_open_files(app: *mut AppData, left_path: *const c_char, right_path: *const c_char) {
    let (Some(lpath), Some(rpath)) = (own(left_path), own(right_path)) else {
        return;
    };
    if !has_notebook(app) {
        return;
    }
    let (lbase, rbase) = (basename(&lpath), basename(&rpath));
    let mut title = lbase.to_vec();
    title.extend_from_slice(" ↔ ".as_bytes());
    title.extend_from_slice(rbase);
    let src = DiffSource {
        kind: DIFF_SRC_FILES,
        left_label: String::from_utf8_lossy(&lpath).into_owned(),
        right_label: String::from_utf8_lossy(&rpath).into_owned(),
        lang_hint: Some(crate::glib::cstring(rbase)),
        left_path: Some(lpath.clone()),
        right_path: Some(rpath.clone()),
        left_text: None,
        right_text: None,
    };
    diff_tab_create(app, &String::from_utf8_lossy(&title), src);
}

/// # Safety
/// `app` NULL or the application; `path`, `right_text` NULL or C strings.
pub unsafe extern "C" fn diff_tab_open_head(app: *mut AppData, path: *const c_char, right_text: *const c_char) {
    let Some(path) = own(path) else {
        return;
    };
    if !has_notebook(app) {
        return;
    }
    let base = basename(&path);
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    let title = text(printf_s(&tr("%s (HEAD)"), base));
    let llabel = text(printf_s(&tr("%s (HEAD)"), base));
    let right_text = own(right_text);
    let rlabel = if right_text.is_some() {
        text(printf_s(&tr("%s (Buffer)"), base))
    } else {
        text(printf_s(&tr("%s (Working Tree)"), base))
    };
    let src = DiffSource {
        kind: DIFF_SRC_HEAD,
        left_label: llabel,
        right_label: rlabel,
        lang_hint: Some(crate::glib::cstring(base)),
        left_path: None,
        right_path: Some(path.clone()),
        left_text: None,
        right_text,
    };
    diff_tab_create(app, &title, src);
}

/// # Safety
/// `app` NULL or the application; the strings NULL or C strings.
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn diff_tab_open_texts(app: *mut AppData, title: *const c_char, left_label: *const c_char,
                                             left_path: *const c_char, left_text: *const c_char,
                                             right_label: *const c_char, right_path: *const c_char,
                                             right_text: *const c_char, lang_hint: *const c_char) {
    if !has_notebook(app) {
        return;
    }
    let src = DiffSource {
        kind: DIFF_SRC_TEXTS,
        left_label: label_text(left_label, "Left"),
        right_label: label_text(right_label, "Right"),
        left_path: own(left_path),
        right_path: own(right_path),
        left_text: own(left_text),
        right_text: own(right_text),
        lang_hint: own(lang_hint).map(|h| crate::glib::cstring(&h)),
    };
    diff_tab_create(app, &label_text(title, "Diff"), src);
}

/// A Diff tab of two texts of the file path (the safe twin of
/// diff_tab_open_texts(), its labels given)
pub fn diff_tab_open_two_texts(app: *mut AppData, title: &str, left_label: &str, left_text: &[u8],
                               right_label: &str, right_text: &[u8], path: Option<&[u8]>, lang_hint: Option<&[u8]>) {
    if !has_notebook(app) {
        return;
    }
    let src = DiffSource {
        kind: DIFF_SRC_TEXTS,
        left_label: left_label.to_string(),
        right_label: right_label.to_string(),
        left_path: path.map(<[u8]>::to_vec),
        right_path: path.map(<[u8]>::to_vec),
        left_text: Some(crate::glib::until_nul(left_text).to_vec()),
        right_text: Some(crate::glib::until_nul(right_text).to_vec()),
        lang_hint: lang_hint.map(crate::glib::cstring),
    };
    diff_tab_create(app, title, src);
}

fn focused_diff_tab(app: *mut AppData) -> Option<Rc<DiffTab>> {
    let mut w = GtkWindowExt::focus(&app_window(app)?);
    while let Some(cur) = w {
        if let Some(dt) = tab_of(&cur) {
            return Some(dt);
        }
        w = cur.parent();
    }
    None
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn diff_tab_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return glib::ffi::GFALSE;
    }
    let dt = focused_diff_tab(app).or_else(|| {
        let nb = app_notebook(app)?;
        let dt = tab_of(&nb.nth_page(nb.current_page())?)?;
        dt.root.upgrade().is_some_and(|r| r.is_mapped()).then_some(dt)
    });
    match dt.filter(|dt| !dt.closed.get()) {
        Some(dt) => {
            close_tab(&dt);
            glib::ffi::GTRUE
        }
        None => glib::ffi::GFALSE,
    }
}

unsafe extern "C" fn unref_page(data: *mut c_void) {
    glib::gobject_ffi::g_object_unref(data.cast());
}

/// # Safety
/// `app` NULL or the application; `ws` NULL or one of its workspaces.
pub unsafe extern "C" fn diff_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let Some(nb) = app_notebook(app) else {
        return;
    };
    for i in (0..nb.n_pages()).rev() {
        let Some(page) = nb.nth_page(Some(i)) else {
            continue;
        };
        if tab_of(&page).is_some() {
            if (*ws).diff_pages.is_null() {
                (*ws).diff_pages = glib::ffi::g_ptr_array_new_with_free_func(Some(unref_page));
            }
            let ptr: *mut GtkWidget = page.to_glib_full();
            glib::ffi::g_ptr_array_insert((*ws).diff_pages, 0, ptr.cast());
            nb.remove_page(Some(i));
        }
    }
}

/// # Safety
/// As diff_tab_workspace_hidden().
pub unsafe extern "C" fn diff_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).diff_pages.is_null() {
        return;
    }
    let Some(nb) = app_notebook(app) else {
        return;
    };
    let pages = (*ws).diff_pages;
    for i in 0..(*pages).len as usize {
        let Some(root) = borrowed((*(*pages).pdata.add(i)).cast()) else {
            continue;
        };
        let Some(dt) = tab_of(&root) else {
            continue;
        };
        nb.append_page(&*root, Some(&dt.tab_label));
        nb.set_tab_reorderable(&*root, true);
        nb.set_tab_detachable(&*root, true);
    }
    (*ws).diff_pages = null_mut();
    glib::ffi::g_ptr_array_unref(pages);
}

/// # Safety
/// As diff_tab_workspace_hidden().
pub unsafe extern "C" fn diff_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let cur = (*app).current_ws.get();
    if cur >= 0 && cur < (*app).num_workspaces.get() && (cur as usize) < (&(*app).workspaces).len()
        && std::ptr::eq(ws, &(&(*app).workspaces)[cur as usize])
    {
        diff_tab_workspace_hidden(app, ws);
    }
    if !(*ws).diff_pages.is_null() {
        let pages = (*ws).diff_pages;
        (*ws).diff_pages = null_mut();
        glib::ffi::g_ptr_array_unref(pages);
    }
}
