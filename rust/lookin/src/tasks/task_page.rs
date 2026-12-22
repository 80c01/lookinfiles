//! The Build page of the preview notebook (tasks/task_page.rs): the
//! task run last, its messages above (one row each, in output order; Enter
//! or a double click opens the place in an editor tab) and its output below,
//! in a split. Its header says what runs, where, the counts and the time it
//! took, with Run Again, Stop and Close buttons. One page per workspace; it
//! moves like an editor tab (drag, tab menu).

use crate::core::app_types::{app_static, App, AppData, VirtualLayout};
use crate::editor::editor::editor_open_at;
use crate::editor::editor_notebooks::{editor_page_set_layout_key, notebook_of_page, page_set_movable};
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::gettext::{ntr, tr};
use crate::git::git_tab::git_tab_page;
use crate::glib::{cstring, path_bytes, printf, printf_s, printf_u, Arg};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::tasks::task_parse::{Message, MSG_ERROR, MSG_NOTE, MSG_WARNING};
use crate::theme::icons::{icon_button, icon_image, icon_label};
use crate::theme::palette::{palette_color, PAL_FG_SUBTLE};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route::{self, focus_route_return, focus_route_return_target};
use crate::widgets::panels::use_thin_handle;
use gtk4::ffi::GtkWidget;
use gtk4::glib::translate::from_glib_full;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, pango, Notebook, Widget};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_void, CStr};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};
use std::time::Duration;

type Gboolean = glib::ffi::gboolean;

/// Output lines shown at most (the messages are still read past them)
const MAX_OUTPUT_LINES: u32 = 20000;
/// Output added to the view at most this often
const FLUSH_MS: u64 = 100;

const PAGE_KEY: &str = "task-build-page";

/// One row: a message of the output (a BoxedAnyObject of the store)
struct MsgData {
    kind: c_int,
    /// absolute, or None when the output names no file
    path: Option<Vec<u8>>,
    /// the file as shown: relative to the task's folder when under it
    shown: Option<Vec<u8>>,
    /// 1-based, 0: unknown
    line: c_int,
    /// 1-based, 0: unknown
    column: c_int,
    text: Vec<u8>,
    output_line: u32,
}

// ---------------------------------------------------------------------------
// The application (AppData stays a raw pointer until step 6)
// ---------------------------------------------------------------------------

/// The widget of a raw pointer, None for NULL; a plain reference (a
/// floating widget stays floating)
fn widget_of(p: *mut GtkWidget) -> Option<Widget> {
    // SAFETY: NULL or a live widget of the application's data
    (!p.is_null()).then(|| unsafe { from_glib_full(glib::gobject_ffi::g_object_ref(p.cast()) as *mut GtkWidget) })
}

/// (app->build_page, app->notebook, app->window)
fn app_widgets(app: App) -> (*mut GtkWidget, Option<Notebook>, Option<gtk4::Window>) {
    // SAFETY: the application's data, its widgets NULL or live
    let (page, nb, window) = { (app.build_page.ptr(), app.notebook.ptr(), app.window.ptr()) };
    (page, widget_of(nb).and_then(|w| w.downcast().ok()), widget_of(window.cast()).and_then(|w| w.downcast().ok()))
}

fn set_build_page(app: App, page: *mut GtkWidget) {
    // SAFETY: the application's data
    unsafe { app.build_page.set_ptr(page) };
}

fn is_preview(app: App, nb: &Notebook) -> bool {
    // SAFETY: the application's data
    app.notebook.ptr() == nb.upcast_ref::<Widget>().as_ptr()
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

struct BuildPage {
    app: *mut AppData,
    /// the page whose data this is, to tell app->build_page it is gone
    page_ptr: Cell<*mut GtkWidget>,
    /// tab label (kept while the page is set aside)
    label: gtk4::Box,
    header: gtk4::Label,
    stop: gtk4::Button,
    list: gtk4::ListView,
    store: gio::ListStore,
    selection: gtk4::SingleSelection,
    output: gtk4::TextView,
    buffer: gtk4::TextBuffer,
    end_mark: gtk4::TextMark,
    /// output not shown yet
    pending: RefCell<Vec<u8>>,
    flush_id: RefCell<Option<glib::SourceId>>,
    /// lines in the buffer
    out_lines: Cell<u32>,
    truncated: Cell<bool>,
    running: Cell<bool>,
    /// what runs, or None before the first run
    task_label: RefCell<Option<Vec<u8>>>,
    dir: RefCell<Option<Vec<u8>>>,
    errors: Cell<u32>,
    warnings: Cell<u32>,
}

impl Drop for BuildPage {
    fn drop(&mut self) {
        // SAFETY: NULL or the application's data
        if !self.app.is_null() && unsafe { (*self.app).build_page.ptr() } == self.page_ptr.get() {
            set_build_page(app_static(self.app), null_mut());
        }
        if let Some(id) = self.flush_id.take() {
            id.remove();
        }
    }
}

/// TaskPageAction: what a header button does
pub type TaskPageAction = Option<fn(app: *mut AppData)>;

thread_local! {
    static ACTIONS: Cell<(TaskPageAction, TaskPageAction)> = const { Cell::new((None, None)) };
}

/// What the header buttons do (task_run sets them)
pub fn task_page_set_actions(run_again: TaskPageAction, stop: TaskPageAction) {
    ACTIONS.with(|a| a.set((run_again, stop)));
}

fn page_state(page: &Widget) -> Option<Rc<BuildPage>> {
    rust_data(page, PAGE_KEY)
}

/// The page of app->build_page
fn app_page(app: App) -> Option<(Widget, Rc<BuildPage>)> {
    let page = widget_of(app_widgets(app).0)?;
    let bp = page_state(&page)?;
    Some((page, bp))
}

fn ensure_css() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        theme_add_css_str(c".task-build { background-color: @bg_view; }\
.task-build listview { background-color: @bg_view; }\
.task-build .task-header { padding: 4px 10px; color: @fg; }\
.task-build .task-row { padding: 3px 10px; }\
.task-build .task-error { color: @error; }\
.task-build .task-warning { color: @warning; }\
.task-build .task-note { color: @fg_subtle; }\
.task-build .task-output, .task-build .task-output text {  font-family: @font_code; background-color: @bg_view; color: @fg; }");
    });
}

fn kind_class(kind: c_int) -> &'static str {
    match kind {
        MSG_ERROR => "task-error",
        MSG_WARNING => "task-warning",
        _ => "task-note",
    }
}

fn kind_icon(kind: c_int) -> &'static CStr {
    match kind {
        MSG_ERROR => c"dialog-error",
        MSG_WARNING => c"dialog-warning",
        _ => c"dialog-information",
    }
}

fn lossy(b: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(b)
}

fn escape(b: &[u8]) -> glib::GString {
    glib::markup_escape_text(&lossy(b))
}

fn subtle() -> glib::GString {
    glib::markup_escape_text(palette_color(PAL_FG_SUBTLE as c_int).as_str())
}

fn on_setup(item: &glib::Object) {
    let Some(item) = item.downcast_ref::<gtk4::ListItem>() else { return };
    // One icon per kind (only the row's is shown), then the message
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    row.add_css_class("task-row");
    for k in MSG_ERROR..=MSG_NOTE {
        let icon = icon_image(kind_icon(k));
        icon.add_css_class(kind_class(k));
        row.append(&icon);
    }
    let label = gtk4::Label::new(None);
    label.set_xalign(0.0);
    label.set_ellipsize(pango::EllipsizeMode::End);
    label.set_single_line_mode(true);
    label.set_hexpand(true);
    row.append(&label);
    item.set_child(Some(&row));
}

fn on_bind(item: &glib::Object) {
    let Some(item) = item.downcast_ref::<gtk4::ListItem>() else { return };
    let (Some(row), Some(obj)) = (item.child(), item.item().and_downcast::<glib::BoxedAnyObject>()) else { return };
    let it = obj.borrow::<MsgData>();
    let mut child = row.first_child();
    for k in MSG_ERROR..=MSG_NOTE {
        let Some(c) = child else { return };
        c.set_visible(k == it.kind);
        child = c.next_sibling();
    }
    let Some(label) = child.and_downcast::<gtk4::Label>() else { return };
    let place = match &it.shown {
        None => String::new(),
        Some(shown) if it.column > 0 => format!("{}:{}:{}", lossy(shown), it.line, it.column),
        Some(shown) if it.line > 0 => format!("{}:{}", lossy(shown), it.line),
        Some(shown) => lossy(shown).into_owned(),
    };
    label.set_markup(&format!("{}  <span foreground=\"{}\">{}</span>", escape(&it.text), subtle(),
                              glib::markup_escape_text(&place)));
    label.set_tooltip_text(Some(&lossy(&it.text)));
}

/// Scroll the output to the line a message was read on
fn show_output_line(bp: &BuildPage, line: u32) {
    if line >= bp.out_lines.get() {
        return;
    }
    if let Some(mut it) = bp.buffer.iter_at_line(line as i32) {
        bp.buffer.place_cursor(&it);
        bp.output.scroll_to_iter(&mut it, 0.0, true, 0.0, 0.3);
    }
}

fn open_item(bp: &BuildPage, position: u32) {
    let Some(obj) = bp.store.item(position).and_downcast::<glib::BoxedAnyObject>() else { return };
    let (output_line, path, line, column) = {
        let it = obj.borrow::<MsgData>();
        (it.output_line, it.path.clone(), it.line, it.column)
    };
    show_output_line(bp, output_line);
    if let Some(path) = path {
        let path = cstring(&path);
        // SAFETY: the application's data, a C string
        unsafe { editor_open_at(bp.app, path.as_ptr(), (line - 1).max(0), (column - 1).max(0)) };
    }
}

/// Take page out of the notebook holding it (an editor notebook left empty goes)
fn remove_page(app: App, page: &Widget) {
    let Some(nb) = notebook_of_page(page) else { return };
    if is_preview(app, &nb) {
        nb.remove_page(nb.page_num(page));
    } else {
        // SAFETY: the application's data
        unsafe { crate::editor::editor_notebooks::remove_page(app.as_raw(), page) };
    }
}

fn close(bp: &BuildPage) {
    let app = bp.app;
    let (build_page, nb, _) = app_widgets(app_static(app));
    if build_page != bp.page_ptr.get() || nb.is_none() {
        return;
    }
    let Some(closed) = widget_of(build_page) else { return };
    // SAFETY: the application's data, its Build page
    let focus_back = unsafe { focus_route_return_target(app_static(app), build_page) };
    set_build_page(app_static(app), null_mut());
    remove_page(app_static(app), &closed);
    // SAFETY: the application's data, the target given above, the page held
    unsafe { focus_route_return(app_static(app), focus_back, closed.as_ptr()) };
    drop(closed); // frees bp unless a run still writes to it
}

/// The tab menu's Close
unsafe extern "C" fn on_menu_close(child: *mut GtkWidget, _data: *mut c_void) {
    if let Some(bp) = widget_of(child).and_then(|page| page_state(&page)) {
        close(&bp);
    }
}

/// Put the page in the preview notebook, after the Git tab and the result
/// pages; it moves from there like an editor tab
fn insert_page(app: App, bp: &BuildPage, page: &Widget) {
    let Some(nb) = app_widgets(app).1 else { return };
    let num = |p: *mut GtkWidget| widget_of(p).and_then(|w| nb.page_num(&w)).map_or(-1, |n| n as c_int);
    // SAFETY: the application's data, its pages NULL or live
    let (git_page, refs_page, search_page) = { (git_tab_page(app.as_raw()), app.refs_page.ptr(), app.search_page.ptr()) };
    let mut after = if git_page.is_null() { 0 } else { num(git_page) };
    if !refs_page.is_null() {
        after = after.max(num(refs_page));
    }
    if !search_page.is_null() {
        after = after.max(num(search_page));
    }
    nb.insert_page(page, Some(&bp.label), Some((after + 1) as u32));
    nb.set_tab_reorderable(page, true);
    nb.set_tab_detachable(page, true);
    set_build_page(app, page.as_ptr());
}

fn scrolled(child: &impl IsA<Widget>) -> gtk4::ScrolledWindow {
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(child));
    scroll
}

/// A header button calling an action of task_run
fn action_button(app: App, icon: &CStr, tooltip: &CStr, second: bool) -> gtk4::Button {
    let button = icon_button(icon, Some(tooltip));
    button.connect_clicked(move |_| {
        let (run_again, stop) = ACTIONS.with(Cell::get);
        if let Some(action) = if second { stop } else { run_again } {
            action(app.as_raw());
        }
    });
    button
}

/// The page, made when missing (create); None when it is not open and create
/// is false
fn ensure_page(app: App, create: bool) -> Option<(Widget, Rc<BuildPage>)> {
    let found = app_page(app);
    if found.is_some() || !create || app_widgets(app).1.is_none() {
        return found;
    }
    ensure_css();

    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    page.add_css_class("task-build");
    page.set_hexpand(true);
    page.set_vexpand(true);

    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bar.add_css_class("task-header");
    let header = gtk4::Label::new(None);
    header.set_xalign(0.0);
    header.set_ellipsize(pango::EllipsizeMode::End);
    header.set_hexpand(true);
    bar.append(&header);
    bar.append(&action_button(app, c"view-refresh", &tr("Run Again (F7)"), false));
    let stop = action_button(app, c"process-stop", &tr("Stop (Ctrl+F7)"), true);
    stop.set_sensitive(false);
    bar.append(&stop);
    let close_button = icon_button(c"window-close", Some(&tr("Close Build")));
    bar.append(&close_button);
    page.append(&bar);

    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(|_, item| on_setup(item));
    factory.connect_bind(|_, item| on_bind(item));
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let selection = gtk4::SingleSelection::new(Some(store.clone()));
    selection.set_autoselect(false);
    let list = gtk4::ListView::new(Some(selection.clone()), Some(factory));
    focus_route::attach_list(app, &list, &selection);

    let output = gtk4::TextView::new();
    output.add_css_class("task-output");
    output.set_editable(false);
    output.set_cursor_visible(false);
    output.set_left_margin(10);
    let buffer = output.buffer();
    let end_mark = buffer.create_mark(None, &buffer.end_iter(), false);

    let paned = gtk4::Paned::new(gtk4::Orientation::Vertical);
    use_thin_handle(&paned);
    paned.set_vexpand(true);
    paned.set_start_child(Some(&scrolled(&list)));
    paned.set_shrink_start_child(false);
    paned.set_end_child(Some(&scrolled(&output)));
    paned.set_shrink_end_child(false);
    paned.set_position(160);
    page.append(&paned);

    let label = icon_label(c"applications-engineering", Some(&tr("Build")));
    let page: Widget = page.upcast();
    let bp = Rc::new(BuildPage {
        app: app.as_raw(),
        page_ptr: Cell::new(page.as_ptr()),
        label,
        header,
        stop,
        list: list.clone(),
        store,
        selection,
        output,
        buffer,
        end_mark,
        pending: RefCell::new(Vec::new()),
        flush_id: RefCell::new(None),
        out_lines: Cell::new(0),
        truncated: Cell::new(false),
        running: Cell::new(false),
        task_label: RefCell::new(None),
        dir: RefCell::new(None),
        errors: Cell::new(0),
        warnings: Cell::new(0),
    });
    set_rust_data(&page, PAGE_KEY, bp.clone());
    let weak = Rc::downgrade(&bp);
    let with_page = move |f: &dyn Fn(&BuildPage)| {
        if let Some(bp) = weak.upgrade() {
            f(&bp);
        }
    };
    let with = with_page.clone();
    list.connect_activate(move |_, position| with(&|bp| open_item(bp, position)));
    let with = with_page.clone();
    close_button.connect_clicked(move |_| with(&close));

    let mclick = gtk4::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    let with = with_page;
    mclick.connect_released(move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        with(&close);
    });
    bp.label.add_controller(mclick);
    // The tab menu, as for an editor tab: move, close
    let rclick = gtk4::GestureClick::new();
    rclick.set_button(gdk::BUTTON_SECONDARY);
    let weak: Weak<BuildPage> = Rc::downgrade(&bp);
    rclick.connect_pressed(move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        let Some(bp) = weak.upgrade() else { return };
        let page = bp.page_ptr.get();
        // SAFETY: the application's data, the page and its tab label (live)
        unsafe {
            editor_page_show_context_menu(bp.app, page, bp.label.upcast_ref::<Widget>().as_ptr(), Some(on_menu_close),
                                          null_mut())
        };
    });
    bp.label.add_controller(rclick);
    page_set_movable(&page);
    // SAFETY: a live widget, a static C string
    unsafe { editor_page_set_layout_key(page.as_ptr(), c"build".as_ptr()) };

    insert_page(app, &bp, &page);
    Some((page, bp))
}

/// dir with the home folder as "~"
fn short_dir(dir: Option<&[u8]>) -> Vec<u8> {
    let home = glib::home_dir();
    let home = path_bytes(&home);
    let n = home.len();
    let d = dir.unwrap_or_default();
    if n > 1 && d.starts_with(&home) && (d.len() == n || d[n] == b'/') {
        return [&b"~"[..], &d[n..]].concat();
    }
    d.to_vec()
}

/// "2 errors, 1 warning", or None when there are none
fn counts_text(errors: u32, warnings: u32) -> Option<Vec<u8>> {
    if errors == 0 && warnings == 0 {
        return None;
    }
    let mut s = Vec::new();
    if errors > 0 {
        s.extend(printf_u(&ntr("%u error", "%u errors", errors as u64), &[errors]));
    }
    if warnings > 0 {
        if !s.is_empty() {
            s.extend_from_slice(b", ");
        }
        s.extend(printf_u(&ntr("%u warning", "%u warnings", warnings as u64), &[warnings]));
    }
    Some(s)
}

/// The header: "<b>make test</b>  ~/proj  state"
fn set_header(bp: &BuildPage, state: &[u8]) {
    let dir = short_dir(bp.dir.borrow().as_deref());
    let label = bp.task_label.borrow().clone().unwrap_or_default();
    bp.header.set_markup(&format!("<b>{}</b>  <span foreground=\"{}\">{}</span>  {}", escape(&label), subtle(),
                                  escape(&dir), escape(state)));
}

fn running_header(bp: &BuildPage) {
    let state = match counts_text(bp.errors.get(), bp.warnings.get()) {
        None => tr("running…").into_bytes(),
        Some(counts) => printf_s(&tr("running… %s"), &counts),
    };
    set_header(bp, &state);
}

fn flush_output(bp: &BuildPage) {
    if let Some(id) = bp.flush_id.take() {
        id.remove();
    }
    let pending = std::mem::take(&mut *bp.pending.borrow_mut());
    if pending.is_empty() {
        return;
    }
    bp.buffer.insert(&mut bp.buffer.end_iter(), &lossy(&pending));
    bp.output.scroll_mark_onscreen(&bp.end_mark);
}

/// The page of the current workspace, made when missing and (front) shown
/// in front of its notebook, emptied for the task label running in dir;
/// returns the page
pub fn task_page_begin(app: *mut AppData, label: Option<&[u8]>, dir: &[u8], front: bool) -> Option<Widget> {
    if app.is_null() {
        return None;
    }
    let (page, bp) = ensure_page(app_static(app), true)?;
    bp.store.remove_all();
    if let Some(id) = bp.flush_id.take() {
        id.remove();
    }
    bp.pending.borrow_mut().clear();
    bp.buffer.set_text("");
    bp.out_lines.set(0);
    bp.truncated.set(false);
    bp.errors.set(0);
    bp.warnings.set(0);
    bp.running.set(true);
    *bp.task_label.borrow_mut() = label.map(|l| cstring(l).into_bytes());
    *bp.dir.borrow_mut() = Some(cstring(dir).into_bytes());
    bp.stop.set_sensitive(true);
    running_header(&bp);
    if front {
        task_page_present(&page);
    }
    Some(page)
}

/// Show page in front of its notebook (not focused)
pub fn task_page_present(page: &Widget) {
    if let Some(nb) = notebook_of_page(page) {
        nb.set_current_page(nb.page_num(page));
    }
}

/// Output lines read (each ends with '\n'): kept and shown in batches
pub fn task_page_append_output(page: &Widget, text: &[u8]) {
    let Some(bp) = page_state(page).filter(|bp| !bp.truncated.get()) else { return };
    bp.out_lines.set(bp.out_lines.get() + text.iter().filter(|&&c| c == b'\n').count() as u32);
    {
        let mut pending = bp.pending.borrow_mut();
        pending.extend_from_slice(text);
        if bp.out_lines.get() >= MAX_OUTPUT_LINES {
            bp.truncated.set(true);
            pending.extend_from_slice(tr("(the rest of the output is not shown)").to_bytes());
            pending.push(b'\n');
        }
    }
    if bp.flush_id.borrow().is_none() {
        let weak = Rc::downgrade(&bp);
        let id = glib::timeout_add_local_once(Duration::from_millis(FLUSH_MS), move || {
            if let Some(bp) = weak.upgrade() {
                bp.flush_id.take(); // removed when this returns
                flush_output(&bp);
            }
        });
        *bp.flush_id.borrow_mut() = Some(id);
    }
}

/// The file of a message as shown: relative to the task's folder when under it
fn shown_file(bp: &BuildPage, path: &[u8]) -> Vec<u8> {
    let dir = bp.dir.borrow();
    let d = dir.as_deref().unwrap_or_default();
    let n = d.len();
    if n > 0 && path.starts_with(d) && path.len() > n && (path[n] == b'/' || path[n] == b'\\') {
        return path[n + 1..].to_vec();
    }
    path.to_vec()
}

/// A message read in the output
pub fn task_page_add_message(page: &Widget, m: &Message) {
    let Some(bp) = page_state(page) else { return };
    let path = m.file.as_deref().map(|f| cstring(f).into_bytes());
    let shown = path.as_deref().map(|p| shown_file(&bp, p));
    let data = MsgData { kind: m.kind, path, shown, line: m.line, column: m.column, text: cstring(&m.text).into_bytes(),
                         output_line: m.output_line };
    bp.store.append(&glib::BoxedAnyObject::new(data));
    if m.kind == MSG_ERROR {
        bp.errors.set(bp.errors.get() + 1);
    }
    if m.kind == MSG_WARNING {
        bp.warnings.set(bp.warnings.get() + 1);
    }
    if bp.running.get() {
        running_header(&bp);
    }
}

/// The run ended: success, exit status (-1: did not start or was stopped),
/// stopped by the user, its time in microseconds and the counts
pub fn task_page_finish(page: &Widget, success: bool, status: c_int, stopped: bool, usec: i64, errors: u32,
                        warnings: u32) {
    let Some(bp) = page_state(page) else { return };
    flush_output(&bp);
    bp.running.set(false);
    bp.stop.set_sensitive(false);
    let time = crate::core::run_time::format(usec);
    let end = if stopped {
        tr("stopped").into_bytes()
    } else if success {
        tr("done").into_bytes()
    } else if status > 0 {
        printf(&tr("failed (exit status %d)"), &[Arg::D(status)])
    } else {
        tr("failed").into_bytes()
    };
    let mut state = Vec::new();
    if let Some(counts) = counts_text(errors, warnings) {
        state.extend(counts);
        state.extend_from_slice(b", ");
    }
    state.extend(end);
    state.extend_from_slice(" · ".as_bytes());
    state.extend_from_slice(time.as_bytes());
    set_header(&bp, &state);
}

/// F8 / Shift+F8: the next / previous error or warning of the Build page,
/// opened in an editor tab; FALSE when the page is closed or has none
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn task_page_step(app: *mut AppData, forward: Gboolean) -> Gboolean {
    if app.is_null() {
        return 0;
    }
    let Some((_, bp)) = app_page(app_static(app)) else { return 0 };
    let n = bp.store.n_items();
    if n == 0 {
        return 0;
    }
    let cur = bp.selection.selected();
    for k in 1..=n {
        let i = if cur == gtk4::INVALID_LIST_POSITION {
            if forward != 0 { k - 1 } else { n - k }
        } else if forward != 0 {
            (cur + k) % n
        } else {
            (cur + n - k) % n
        };
        let wanted = bp.store.item(i).and_downcast::<glib::BoxedAnyObject>().is_some_and(|obj| {
            let it = obj.borrow::<MsgData>();
            it.path.is_some() && it.kind != MSG_NOTE
        });
        if !wanted {
            continue;
        }
        bp.selection.set_selected(i);
        bp.list.scroll_to(i, gtk4::ListScrollFlags::NONE, None);
        open_item(&bp, i);
        return 1;
    }
    0
}

/// The page of the workspace left (or None): taken out of the preview
/// notebook with its tab; in the editor panel or a terminal pane, it
/// already left with them (editor_detach_tabs())
fn detach_page(app: App) -> Option<Widget> {
    let (page, _) = app_page(app)?;
    let nb = app_widgets(app).1?;
    if let Some(root) = page.root() {
        if RootExt::focus(&root).is_some_and(|focus| focus.is_ancestor(&page)) {
            root.set_focus(None::<&Widget>);
        }
    }
    set_build_page(app, null_mut());
    if notebook_of_page(&page).is_some_and(|holder| holder == nb) {
        nb.remove_page(nb.page_num(&page));
    }
    Some(page)
}

/// The Build page of the workspace left, set aside in ws
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
pub unsafe fn task_page_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let Some(page) = detach_page(app_static(app)) else { return };
    (*ws).build_page.set(Some(page));
}

/// The Build page of ws put back
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
pub unsafe fn task_page_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).build_page.ptr().is_null() {
        return;
    }
    let page: Widget = (*ws).build_page.take().expect("a page held");
    let (build_page, nb, _) = app_widgets(app_static(app));
    if let Some(bp) = page_state(&page).filter(|_| nb.is_some() && build_page.is_null()) {
        if notebook_of_page(&page).is_some() {
            set_build_page(app_static(app), page.as_ptr()); // back with the editor panel or the terminal panes
        } else {
            insert_page(app_static(app), &bp, &page);
        }
    }
}

/// The Build page of ws dropped with it
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
pub unsafe fn task_page_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let a = &mut *app;
    if a.current_ws.get() >= 0 && a.current_ws.get() < a.num_workspaces.get() && std::ptr::eq(ws, &a.workspaces[a.current_ws.get() as usize]) {
        if let Some(page) = detach_page(app_static(app)) {
            remove_page(app_static(app), &page); // still in the editor panel shown
        }
    }
    if !(*ws).build_page.ptr().is_null() {
        drop((*ws).build_page.take().expect("a page held"));
    }
}

/// page has the focus, or is the current page of the preview notebook, and shows
fn page_shown(app: App, page: &Widget) -> bool {
    let (_, Some(nb), window) = app_widgets(app) else { return false };
    let focus = window.and_then(|w| GtkWindowExt::focus(&w));
    let focused = focus.is_some_and(|f| &f == page || f.is_ancestor(page));
    if !focused && nb.current_page() != nb.page_num(page) {
        return false;
    }
    page.is_mapped()
}

/// Close the Build tab if it has the focus or is the current page of
/// app->notebook (Ctrl+W); TRUE when closed
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe fn task_page_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return 0;
    }
    let Some((page, bp)) = app_page(app_static(app)) else { return 0 };
    if !page_shown(app_static(app), &page) {
        return 0;
    }
    close(&bp);
    1
}

/// The Build page, opened empty where it goes when closed, not shown nor
/// focused; None without a preview (`app` NULL or the application's data)
pub fn task_page_open(app: *mut AppData) -> Option<Widget> {
    if app.is_null() {
        return None;
    }
    let fresh = app_widgets(app_static(app)).0.is_null();
    let (page, bp) = ensure_page(app_static(app), true)?;
    if fresh {
        let empty = tr("No task run yet — press F7 to build the project");
        bp.header.set_markup(&format!("<span foreground=\"{}\">{}</span>", subtle(), escape(empty.to_bytes())));
    }
    Some(page)
}

/// Close the Build page when open (`app` NULL or the application's data)
pub fn task_page_close(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    if let Some((_, bp)) = app_page(app_static(app)) {
        close(&bp);
    }
}
