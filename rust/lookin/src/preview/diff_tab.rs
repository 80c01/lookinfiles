//! Side-by-side and unified Diff tabs (preview/diff_tab.rs): movable
//! notebook pages tracked per workspace, read-only with syntax
//! highlighting, synchronized scrolling, intra-line change spans, real
//! source line numbers, hunk navigation and one-key jump to the editor.
//!
//! The tab's state is a Rust struct shared by its page root (the root's
//! data) and held weakly by the closures of its widgets.

#![forbid(unsafe_code)]

use crate::core::app_events::notice;
use crate::core::app_slots::Slot;
use crate::core::app_types::{App, VirtualLayout};
use crate::core::file_types::file_content_is_text;
use crate::core::nav_keys::NavAction;
use crate::core::nav_keys::NavPrefix;
use crate::core::text_encoding;
use crate::core::vfs::{vfs_is_remote, vfs_read};
use crate::editor::editor::editor_goto;
use crate::editor::editor_notebooks::{add_page_like_file, page_set_movable, remove_page};
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::formats::side_diff::{side_diff_compute, SideDiffDoc};
use crate::gettext::{tr, tr_static};
use crate::git::git_mirror::git_mirror_head_blob;
use crate::git::git_utils::git_read_head_blob;
use crate::glib::{basename, printf_s};
use crate::gtk_glue::{adopt, rust_data, set_rust_data};
use crate::preview::diff_tab_render::{DiffDocRef, DiffGutterPane, DiffUnified};
use crate::theme::icons::{icon_button, icon_image};
use crate::theme::palette::{palette_color, PAL_DIFF_ADDED_FG, PAL_DIFF_REMOVED_FG, PAL_FG_SUBTLE};
#[cfg(have_gsv)]
use crate::theme::text_style::vscode_scheme;
use crate::theme::text_style::{buffer_language, view_monospace, view_text_padding};
use crate::widgets::focus_route;
use crate::widgets::panels::{nav_style, use_thin_handle};
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::gdk::Key;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::{Mutex, MutexGuard};

/// The key of the tab's state on its page root
const DIFF_TAB_KEY: &str = "diff-tab";
const DIFF_MAX_BYTES: u64 = 4 * 1024 * 1024;
const DIFF_TAB_MAX_CHARS: i32 = 24;
use crate::core::file_types::FILE_SNIFF_BYTES;

/// What a comparison compares
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum SourceKind {
    Files,
    Head,
    Texts,
}

// GDK key values (gdkkeysyms.h)

struct DiffTab {
    app: App,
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
    current_hunk: Cell<i32>,
    cancellable: RefCell<Option<gtk::gio::Cancellable>>,
    closed: Cell<bool>,
    /// '[' or ']' for Vim [c / ]c
    pending_key: Cell<Option<Key>>,
    nav_prefix: Cell<NavPrefix>,
}

/// What a tab compares
struct DiffSource {
    kind: SourceKind,
    left_label: String,
    right_label: String,
    left_path: Option<Vec<u8>>,
    right_path: Option<Vec<u8>>,
    left_text: Option<Vec<u8>>,
    right_text: Option<Vec<u8>>,
    lang_hint: Option<String>,
}

impl Drop for DiffTab {
    fn drop(&mut self) {
        if let Some(c) = self.cancellable.get_mut().take() {
            c.cancel();
        }
    }
}

// ---------------------------------------------------------------------------
// Selected file for "Select for Compare" (one per application)
// ---------------------------------------------------------------------------

static COMPARE_SELECTED: Mutex<Option<Vec<u8>>> = Mutex::new(None);

fn compare_selected() -> MutexGuard<'static, Option<Vec<u8>>> {
    COMPARE_SELECTED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Select path (None or empty: nothing) as the file Compare with takes
pub fn diff_tab_select_for_compare(app: App, path: Option<&[u8]>) {
    let path = path.filter(|p| !p.is_empty());
    *compare_selected() = path.map(<[u8]>::to_vec);
    if let Some(path) = path {
        notice(app, Some(&printf_s(&tr("Selected “%s” for compare"), basename(path))), false);
    }
}

/// The file of diff_tab_select_for_compare()
pub fn diff_tab_selected_for_compare() -> Option<Vec<u8>> {
    compare_selected().clone()
}

pub fn diff_tab_free() {
    *compare_selected() = None;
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

impl DiffTab {
    fn close(&self) {
        if self.closed.get() {
            return;
        }
        self.closed.set(true);
        if let Some(c) = self.cancellable.borrow().as_ref() {
            c.cancel();
        }
        let app = self.app;
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let focus_back = focus_route::return_target(app, root.upcast_ref());
        remove_page(app, &root);
        focus_route::return_focus(app, focus_back, &root);
    }
}

/// The tab menu closes the page
fn on_close_page(page: &gtk::Widget) {
    if let Some(dt) = tab_of(page) {
        dt.close();
    }
}

impl DiffTab {
    fn on_tab_right_click(&self) {
        let Some(root) = self.root.upgrade() else {
            return;
        };
        editor_page_show_context_menu(
            self.app,
            root.upcast_ref(),
            self.tab_label.upcast_ref(),
            Some(Rc::new(on_close_page)),
        );
    }
}

fn on_root_destroy(root: &gtk::Widget, app: App, dt: &Weak<DiffTab>) {
    if let Some(c) = dt.upgrade().and_then(|dt| dt.cancellable.borrow().clone()) {
        c.cancel();
    }
    app.pages.diff.remove(root);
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

impl DiffTab {
    fn is_unified(&self) -> bool {
        self.stack.visible_child_name().as_deref() == Some("unified")
    }

    /// The hunks of the mode shown (none without a diff in split mode)
    fn shown_hunks(&self, unified: bool) -> Vec<u32> {
        if unified {
            self.unified.borrow().hunks.clone()
        } else {
            self.doc.borrow().as_ref().map(|d| d.hunks.clone()).unwrap_or_default()
        }
    }

    fn update_hunk_ui(&self) {
        let hunks = self.shown_hunks(self.is_unified());
        let total = hunks.len() as u32;
        self.prev_btn.set_sensitive(total > 0);
        self.next_btn.set_sensitive(total > 0);
        let cur = self.current_hunk.get();
        if total == 0 {
            self.hunk_label.set_text("");
        } else if cur >= 0 && (cur as u32) < total {
            self.hunk_label.set_text(&format!("{}/{}", cur + 1, total));
        } else {
            self.hunk_label.set_text(&format!("0/{}", total));
        }
    }
}

/// The start of line row of buf (its end past the last line)
fn line_iter(buf: &gtk::TextBuffer, row: i32) -> gtk::TextIter {
    buf.iter_at_line(row).unwrap_or_else(|| buf.end_iter())
}

impl DiffTab {
    fn jump_to_hunk(&self, idx: i32) {
        let unified = self.is_unified();
        let hunks = self.shown_hunks(unified);
        if hunks.is_empty() {
            return;
        }
        let n = hunks.len() as i32;
        let mut idx = idx;
        if idx < 0 {
            idx = n - 1;
        }
        if idx >= n {
            idx = 0;
        }
        self.current_hunk.set(idx);

        let row = hunks[idx as usize] as i32;
        let (buf, view) =
            if unified { (&self.unified_buf, &self.unified_view) } else { (&self.right_buf, &self.right_view) };
        let mut it = line_iter(buf, row);
        buf.place_cursor(&it);
        view.scroll_to_iter(&mut it, 0.0, true, 0.0, 0.25);
        if !unified {
            let lit = line_iter(&self.left_buf, row);
            self.left_buf.place_cursor(&lit);
        }
        self.update_hunk_ui();
    }

    fn step_hunk(&self, dir: i32) {
        let hunks = self.shown_hunks(self.is_unified());
        if hunks.is_empty() {
            return;
        }
        let cur = self.current_hunk.get();
        let next = if cur < 0 {
            if dir > 0 {
                0
            } else {
                hunks.len() as i32 - 1
            }
        } else {
            cur + dir
        };
        self.jump_to_hunk(next);
    }

    fn update_headers(&self) {
        let src = &self.src;
        let swapped = self.swapped.get();
        let (l, r) = if swapped { (&src.right_label, &src.left_label) } else { (&src.left_label, &src.right_label) };
        self.left_hdr.set_text(l);
        self.right_hdr.set_text(r);

        let edit_target = if swapped {
            src.left_path.as_ref().or(src.right_path.as_ref())
        } else {
            src.right_path.as_ref().or(src.left_path.as_ref())
        };
        self.edit_btn.set_visible(edit_target.is_some());
        self.refresh_btn.set_visible(src.kind != SourceKind::Texts);
    }
}

impl SideDiffDoc {
    /// The stats of a diff with changes, as Pango markup
    fn stats_markup(&self) -> String {
        let n_hunks = self.hunks.len() as u32;
        let color = |role| glib::markup_escape_text(palette_color(role as i32).as_str());
        let text = |s: String| glib::markup_escape_text(s.as_str());
        format!("<span foreground=\"{}\">+{}</span>  <span foreground=\"{}\">-{}</span>  <span foreground=\"{}\">· {} {}{}</span>",
            color(PAL_DIFF_ADDED_FG), self.added, color(PAL_DIFF_REMOVED_FG), self.removed, color(PAL_FG_SUBTLE), n_hunks,
            text(if n_hunks == 1 { tr("hunk") } else { tr("hunks") }),
            if self.truncated { text(tr(" (truncated)")) } else { glib::GString::new() })
    }
}

impl DiffTab {
    fn apply_result(&self, result: Result<SideDiffDoc, Vec<u8>>) {
        *self.doc.borrow_mut() = None;
        self.current_hunk.set(-1);
        self.update_headers();

        let doc = match result {
            Ok(doc) => doc,
            Err(msg) => {
                let msg = String::from_utf8_lossy(crate::glib::until_nul(&msg)).into_owned();
                self.stats_label.set_text(&msg);
                self.left_buf.set_text(&msg);
                self.right_buf.set_text(&msg);
                self.unified_buf.set_text(&msg);
                self.unified.borrow_mut().hunks.clear();
                self.update_hunk_ui();
                return;
            }
        };

        let n_hunks = doc.hunks.len();
        if n_hunks == 0 {
            self.stats_label.set_text(&tr("Files are identical"));
        } else {
            self.stats_label.set_markup(&doc.stats_markup());
        }

        if let Some(hint) = &self.src.lang_hint {
            buffer_language(&self.left_buf, Some(hint.as_bytes()), false);
            buffer_language(&self.right_buf, Some(hint.as_bytes()), false);
        }
        doc.render_split(&self.left_buf, &self.right_buf, Some(&self.left_gutter), Some(&self.right_gutter));
        let unified = doc.render_unified(&self.unified_buf);
        *self.unified.borrow_mut() = unified;
        // Kept after the rendering, which reads the diff from the gutters
        *self.doc.borrow_mut() = Some(doc);
        self.left_gutter.refresh();
        self.right_gutter.refresh();
        self.update_hunk_ui();
        if n_hunks > 0 {
            self.jump_to_hunk(0);
        }
    }
}

// ---------------------------------------------------------------------------
// Worker: read files / HEAD blob and compute SideDiffDoc
// ---------------------------------------------------------------------------

/// What the worker thread reads and compares (its own copies)
struct DiffJob {
    src_kind: SourceKind,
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
        let (bytes, size) = vfs_read(path, DIFF_MAX_BYTES + 1, None).map_err(|_| false)?;
        if size > DIFF_MAX_BYTES || bytes.len() as u64 > DIFF_MAX_BYTES {
            return Err(true);
        }
        return Ok(bytes.to_vec());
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
        if too_large {
            printf_s(&tr("%s is too large to compare"), &base)
        } else {
            printf_s(&tr("Cannot read %s"), &base)
        }
    })?;
    if crate::glib::utf8_valid(&raw) {
        return Ok(raw);
    }
    if !file_content_is_text(&raw[..raw.len().min(FILE_SNIFF_BYTES)]) {
        return Err(printf_s(&tr("%s is a binary file: cannot compare as text"), &base_name(path)));
    }
    // (up to a NUL byte)
    Ok(crate::glib::until_nul(text_encoding::to_utf8(&raw).0.as_bytes()).to_vec())
}

impl DiffJob {
    /// The worker thread: the diff, the message saying why there is none, or
    /// None when cancelled
    fn run(self, cancel: &gtk4::gio::Cancellable) -> Option<Result<SideDiffDoc, Vec<u8>>> {
        if cancel.is_cancelled() {
            return None;
        }
        let right_path = self.right_path.unwrap_or_default();
        let (l, r) = if self.src_kind == SourceKind::Files {
            let l = match read_text_file(&self.left_path.unwrap_or_default()) {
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
        } else if self.src_kind == SourceKind::Head {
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
            let r = match self.right_text {
                Some(t) => t,
                None => match read_text_file(&right_path) {
                    Ok(r) => r,
                    Err(e) => return (!cancel.is_cancelled()).then_some(Err(e)),
                },
            };
            (l, r)
        } else {
            (self.left_text.unwrap_or_default(), self.right_text.unwrap_or_default())
        };
        if cancel.is_cancelled() {
            return None;
        }
        Some(Ok(if self.swapped { side_diff_compute(&r, &l) } else { side_diff_compute(&l, &r) }))
    }
}

fn start_diff_load(dt: &Rc<DiffTab>) {
    if let Some(old) = dt.cancellable.borrow_mut().take() {
        old.cancel();
    }
    let cancellable = gtk::gio::Cancellable::new();
    *dt.cancellable.borrow_mut() = Some(cancellable.clone());
    dt.stats_label.set_text(&tr("Comparing…"));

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
    let worker = gtk::gio::spawn_blocking(move || job.run(&cancel));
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
        dt.apply_result(result);
    });
}

// ---------------------------------------------------------------------------
// Actions & keyboard navigation
// ---------------------------------------------------------------------------

/// The line of the cursor of buf
fn cursor_line(buf: &gtk::TextBuffer) -> usize {
    buf.iter_at_mark(&buf.get_insert()).line() as u32 as usize
}

impl DiffTab {
    fn open_current_in_editor(&self) {
        let src = &self.src;
        let (lpath, rpath) = if self.swapped.get() {
            (src.right_path.as_deref(), src.left_path.as_deref())
        } else {
            (src.left_path.as_deref(), src.right_path.as_deref())
        };
        let mut target: Option<&[u8]> = None;
        let mut line: i32 = 0;

        let rows =
            self.doc.borrow().as_ref().map(|d| d.rows.iter().map(|r| (r.left_line, r.right_line)).collect::<Vec<_>>());
        if self.is_unified() {
            let uline = cursor_line(&self.unified_buf);
            let u = self.unified.borrow();
            if uline < u.src_lines.len() {
                let sl = u.src_lines[uline];
                let sr = u.src_right.get(uline).copied().unwrap_or(false);
                target = if sr && rpath.is_some() { rpath } else { lpath.or(rpath) };
                line = (sl - 1).max(0);
            }
        } else if let Some(rows) = rows.filter(|r| !r.is_empty()) {
            let focus = self.app.frame.window.get().and_then(|w| GtkWindowExt::focus(&w));
            let on_left = focus.as_ref() == Some(self.left_view.upcast_ref());
            let buf = if on_left { &self.left_buf } else { &self.right_buf };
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
            editor_goto(self.app, target, line, 0);
        }
    }
}

fn on_key_pressed(dt: &Rc<DiffTab>, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    let ctrl_m = state.contains(gdk::ModifierType::CONTROL_MASK);
    let alt_m = state.contains(gdk::ModifierType::ALT_MASK);
    let shift_m = state.contains(gdk::ModifierType::SHIFT_MASK);

    // Vim ]c / [c hunk navigation
    let prev = dt.pending_key.take();
    if let (Some(prev), false, false, Key::c) = (prev, ctrl_m, alt_m, keyval) {
        dt.step_hunk(if prev == Key::bracketright { 1 } else { -1 });
        return glib::Propagation::Stop;
    }
    if !ctrl_m && !alt_m && (keyval == Key::bracketright || keyval == Key::bracketleft) {
        dt.pending_key.set(Some(keyval));
        return glib::Propagation::Stop;
    }

    // Alt+Down / Alt+Up (every mode), Emacs M-n / M-p
    if alt_m && !ctrl_m && !shift_m {
        if keyval == Key::Down || keyval == Key::n {
            dt.step_hunk(1);
            return glib::Propagation::Stop;
        }
        if keyval == Key::Up || keyval == Key::p {
            dt.step_hunk(-1);
            return glib::Propagation::Stop;
        }
    }

    if !ctrl_m && !alt_m && !shift_m {
        if keyval == Key::F5 && dt.src.kind != SourceKind::Texts {
            start_diff_load(dt);
            return glib::Propagation::Stop;
        }
        if keyval == Key::Return || keyval == Key::KP_Enter {
            dt.open_current_in_editor();
            return glib::Propagation::Stop;
        }
    }

    // Panel/tab navigation keys from the global mode
    let style = nav_style(dt.app);
    let mut next_pref = NavPrefix::None;
    let act = style.lookup(dt.nav_prefix.get(), keyval, state, Some(&mut next_pref));
    dt.nav_prefix.set(next_pref);
    if act == NavAction::Pending {
        return glib::Propagation::Stop;
    }
    if act == NavAction::PanelNext
        || act == NavAction::PanelPrev
        || act == NavAction::TabClose
        || act == NavAction::TabNext
        || act == NavAction::TabPrev
    {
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
            dt.open_current_in_editor();
        }
    });
    view.add_controller(click);
}

fn tab_label_new(title: &str) -> gtk::Widget {
    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    hbox.append(&icon_image("view-dual"));

    let lbl = gtk::Label::new(Some(title));
    lbl.set_ellipsize(gtk::pango::EllipsizeMode::End);
    lbl.set_max_width_chars(DIFF_TAB_MAX_CHARS);
    // As wide as the title (up to DIFF_TAB_MAX_CHARS) even when tabs are crowded
    lbl.set_width_chars((title.chars().count() as i32).min(DIFF_TAB_MAX_CHARS));
    hbox.append(&lbl);
    hbox.set_tooltip_text(Some(title));
    hbox.upcast()
}

/// The clicks on the tab label: its menu, a middle click closes the tab
fn tab_label_connect(label: &gtk::Widget, dt: &Weak<DiffTab>) {
    let rclick = gtk::GestureClick::new();
    rclick.set_button(gdk::BUTTON_SECONDARY);
    rclick.connect_pressed(glib::clone!(
        #[strong]
        dt,
        move |g, _, _, _| {
            g.set_state(gtk::EventSequenceState::Claimed);
            if let Some(dt) = dt.upgrade() {
                dt.on_tab_right_click();
            }
        }
    ));
    label.add_controller(rclick);

    let mclick = gtk::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    mclick.connect_released(glib::clone!(
        #[strong]
        dt,
        move |g, _, _, _| {
            g.set_state(gtk::EventSequenceState::Claimed);
            if let Some(dt) = dt.upgrade() {
                dt.close();
            }
        }
    ));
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

fn diff_bar_button(icon: &str, tip: &'static str) -> gtk::Button {
    let b = icon_button(icon, Some(tr_static(tip)));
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

impl DiffTab {
    /// The buttons of the bar and the views scrolled together
    fn connect_controls(
        self: &Rc<Self>,
        split_btn: &gtk::ToggleButton,
        unified_btn: &gtk::ToggleButton,
        swap_btn: &gtk::Button,
    ) {
        let weak = Rc::downgrade(self);
        bar_connect(&self.prev_btn, &weak, |dt| dt.step_hunk(-1));
        bar_connect(&self.next_btn, &weak, |dt| dt.step_hunk(1));
        for (btn, unified) in [(split_btn, false), (unified_btn, true)] {
            btn.connect_toggled(glib::clone!(
                #[strong]
                weak,
                move |btn| {
                    let Some(dt) = weak.upgrade().filter(|_| btn.is_active()) else { return };
                    dt.stack.set_visible_child_name(if unified { "unified" } else { "split" });
                    dt.current_hunk.set(-1);
                    dt.update_hunk_ui();
                    if unified {
                        dt.unified_view.grab_focus()
                    } else {
                        dt.right_view.grab_focus()
                    };
                }
            ));
        }
        bar_connect(swap_btn, &weak, |dt| {
            dt.swapped.set(!dt.swapped.get());
            start_diff_load(dt);
        });
        bar_connect(&self.refresh_btn, &weak, start_diff_load);
        bar_connect(&self.edit_btn, &weak, |dt| dt.open_current_in_editor());
        for view in [&self.left_view, &self.right_view, &self.unified_view] {
            view_open_on_double_click(view, &weak);
        }
        scroll_connect(&self.left_scroll.vadjustment(), &weak, |dt| dt.right_scroll.vadjustment());
        scroll_connect(&self.right_scroll.vadjustment(), &weak, |dt| dt.left_scroll.vadjustment());
        scroll_connect(&self.left_scroll.hadjustment(), &weak, |dt| dt.right_scroll.hadjustment());
        scroll_connect(&self.right_scroll.hadjustment(), &weak, |dt| dt.left_scroll.hadjustment());
    }
}

impl DiffTab {
    /// The tab of the page root_w, its keys, shown and loaded
    fn open(self: &Rc<Self>, root_w: &gtk::Widget) {
        let (app, weak) = (self.app, Rc::downgrade(self));
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[strong]
            weak,
            move |_, keyval, _, state| {
                match weak.upgrade() {
                    Some(dt) => on_key_pressed(&dt, keyval, state),
                    None => glib::Propagation::Proceed,
                }
            }
        ));
        root_w.add_controller(keys);

        tab_label_connect(&self.tab_label, &weak);
        set_rust_data(root_w, DIFF_TAB_KEY, self.clone());
        root_w.connect_destroy(glib::clone!(
            #[strong]
            weak,
            move |root| on_root_destroy(root, app, &weak)
        ));

        app.pages.diff.push_weak(root_w);
        add_page_like_file(app, root_w, Some(&self.tab_label));
        if let Some(nb) = notebook_of(root_w) {
            nb.set_current_page(nb.page_num(root_w));
        }
        self.right_view.grab_focus();
        self.update_headers();
        start_diff_load(self);
    }
}

fn diff_tab_create(app: App, title: &str, src: DiffSource) {
    adopt();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.set_hexpand(true);
    root.set_vexpand(true);

    // Top toolbar
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    bar.add_css_class("diff-tab-bar");

    let stats_label = gtk::Label::new(Some(&tr("Comparing…")));
    stats_label.set_xalign(0.0);
    stats_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    stats_label.set_hexpand(true);
    bar.append(&stats_label);

    let hunk_label = gtk::Label::new(Some(""));
    hunk_label.add_css_class("dim-label");
    bar.append(&hunk_label);

    let nav_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    nav_box.add_css_class("linked");
    let prev_btn = diff_bar_button("go-previous", "Previous Hunk (Alt+Up / [c)");
    let next_btn = diff_bar_button("go-next", "Next Hunk (Alt+Down / ]c)");
    nav_box.append(&prev_btn);
    nav_box.append(&next_btn);
    bar.append(&nav_box);

    let mode_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    mode_box.add_css_class("linked");
    let split_btn = gtk::ToggleButton::with_label(&tr("Split"));
    let unified_btn = gtk::ToggleButton::with_label(&tr("Unified"));
    unified_btn.set_group(Some(&split_btn));
    split_btn.set_active(true);
    split_btn.set_focusable(false);
    unified_btn.set_focusable(false);
    mode_box.append(&split_btn);
    mode_box.append(&unified_btn);
    bar.append(&mode_box);

    let swap_btn = diff_bar_button("swap-horizontal", "Swap Left and Right Sides");
    bar.append(&swap_btn);
    let refresh_btn = diff_bar_button("view-refresh", "Refresh Comparison (F5)");
    bar.append(&refresh_btn);
    let edit_btn = diff_bar_button("document-edit", "Edit File at Current Line (Enter)");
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
        pending_key: Cell::new(None),
        nav_prefix: Cell::new(NavPrefix::None),
    });

    dt.connect_controls(&split_btn, &unified_btn, &swap_btn);

    dt.open(&root_w);
}

// ---------------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------------

/// A Diff tab of two files
pub fn diff_tab_open_files(app: App, lpath: &[u8], rpath: &[u8]) {
    if !app.frame.notebook.is_set() {
        return;
    }
    let (lbase, rbase) = (basename(lpath), basename(rpath));
    let mut title = lbase.to_vec();
    title.extend_from_slice(" ↔ ".as_bytes());
    title.extend_from_slice(rbase);
    let src = DiffSource {
        kind: SourceKind::Files,
        left_label: String::from_utf8_lossy(lpath).into_owned(),
        right_label: String::from_utf8_lossy(rpath).into_owned(),
        lang_hint: Some(crate::glib::lossy(rbase)),
        left_path: Some(lpath.to_vec()),
        right_path: Some(rpath.to_vec()),
        left_text: None,
        right_text: None,
    };
    diff_tab_create(app, &String::from_utf8_lossy(&title), src);
}

/// A Diff tab of the file path in HEAD and right_text (None: the file)
pub fn diff_tab_open_head(app: App, path: &[u8], right_text: Option<&[u8]>) {
    if !app.frame.notebook.is_set() {
        return;
    }
    let base = basename(path);
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    let title = text(printf_s(&tr("%s (HEAD)"), base));
    let llabel = text(printf_s(&tr("%s (HEAD)"), base));
    let right_text = right_text.map(|t| crate::glib::until_nul(t).to_vec());
    let rlabel = if right_text.is_some() {
        text(printf_s(&tr("%s (Buffer)"), base))
    } else {
        text(printf_s(&tr("%s (Working Tree)"), base))
    };
    let src = DiffSource {
        kind: SourceKind::Head,
        left_label: llabel,
        right_label: rlabel,
        lang_hint: Some(crate::glib::lossy(base)),
        left_path: None,
        right_path: Some(path.to_vec()),
        left_text: None,
        right_text,
    };
    diff_tab_create(app, &title, src);
}

/// A Diff tab of two texts of the file path
pub fn diff_tab_open_two_texts(
    app: App,
    title: &str,
    left_label: &str,
    left_text: &[u8],
    right_label: &str,
    right_text: &[u8],
    path: Option<&[u8]>,
    lang_hint: Option<&[u8]>,
) {
    if !app.frame.notebook.is_set() {
        return;
    }
    let src = DiffSource {
        kind: SourceKind::Texts,
        left_label: left_label.to_string(),
        right_label: right_label.to_string(),
        left_path: path.map(<[u8]>::to_vec),
        right_path: path.map(<[u8]>::to_vec),
        left_text: Some(crate::glib::until_nul(left_text).to_vec()),
        right_text: Some(crate::glib::until_nul(right_text).to_vec()),
        lang_hint: lang_hint.map(crate::glib::lossy),
    };
    diff_tab_create(app, title, src);
}

fn focused_diff_tab(window: &Slot<gtk::Window>) -> Option<Rc<DiffTab>> {
    let mut w = GtkWindowExt::focus(&window.get()?);
    while let Some(cur) = w {
        if let Some(dt) = tab_of(&cur) {
            return Some(dt);
        }
        w = cur.parent();
    }
    None
}

pub fn diff_tab_close_shown(app: App) -> bool {
    let dt = focused_diff_tab(&app.frame.window).or_else(|| {
        let nb = app.frame.notebook.get()?;
        let dt = tab_of(&nb.nth_page(nb.current_page())?)?;
        dt.root.upgrade().is_some_and(|r| r.is_mapped()).then_some(dt)
    });
    match dt.filter(|dt| !dt.closed.get()) {
        Some(dt) => {
            dt.close();
            true
        }
        None => false,
    }
}

pub fn diff_tab_workspace_hidden(notebook: &Slot<gtk4::Notebook>, ws: &VirtualLayout) {
    let Some(nb) = notebook.get() else {
        return;
    };
    for i in (0..nb.n_pages()).rev() {
        let Some(page) = nb.nth_page(Some(i)) else {
            continue;
        };
        if tab_of(&page).is_some() {
            ws.diff_pages.insert_held(0, &page);
            nb.remove_page(Some(i));
        }
    }
}

pub fn diff_tab_workspace_shown(notebook: &Slot<gtk4::Notebook>, ws: &VirtualLayout) {
    if ws.diff_pages.is_empty() {
        return;
    }
    let Some(nb) = notebook.get() else {
        return;
    };
    for root in ws.diff_pages.take() {
        let Some(dt) = tab_of(&root) else {
            continue;
        };
        nb.append_page(&root, Some(&dt.tab_label));
        nb.set_tab_reorderable(&root, true);
        nb.set_tab_detachable(&root, true);
    }
}

pub fn diff_tab_workspace_removed(app: App, ws: &VirtualLayout) {
    let cur = app.workspaces.current.get();
    if cur >= 0
        && cur < app.workspaces.count.get()
        && (cur as usize) < app.workspaces.layouts.len()
        && std::ptr::eq(ws, &(&app.workspaces.layouts)[cur as usize])
    {
        diff_tab_workspace_hidden(&app.frame.notebook, ws);
    }
    ws.diff_pages.clear();
}
