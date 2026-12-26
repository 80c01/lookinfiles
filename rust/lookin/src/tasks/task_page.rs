//! The Build page of the preview notebook (tasks/task_page.rs): the
//! task run last, its messages above (one row each, in output order; Enter
//! or a double click opens the place in an editor tab) and its output below,
//! in a split. Its header says what runs, where, the counts and the time it
//! took, with Run Again, Stop and Close buttons. One page per workspace; it
//! moves like an editor tab (drag, tab menu).

#![forbid(unsafe_code)]

use crate::core::app_types::{App, VirtualLayout};
use crate::editor::editor::editor_goto;
use crate::editor::editor_notebooks::{notebook_of_page, page_set_layout_key, page_set_movable};
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::gettext::{ntr, tr};
use crate::git::git_tab::git_tab_page;
use crate::glib::{path_bytes, printf, printf_s, printf_u, Arg};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::tasks::task_parse::Message;
use crate::tasks::task_parse::MessageKind;
use crate::theme::icons::{icon_button, icon_image, icon_label};
use crate::theme::palette::{palette_color, PAL_FG_SUBTLE};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route;
use crate::widgets::panels::use_thin_handle;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, pango, Notebook, Widget};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

/// Output lines shown at most (the messages are still read past them)
const MAX_OUTPUT_LINES: u32 = 20000;
/// Output added to the view at most this often
const FLUSH_MS: u64 = 100;

const PAGE_KEY: &str = "task-build-page";

/// One row: a message of the output (a BoxedAnyObject of the store)
struct MsgData {
    kind: MessageKind,
    /// absolute, or None when the output names no file
    path: Option<Vec<u8>>,
    /// the file as shown: relative to the task's folder when under it
    shown: Option<Vec<u8>>,
    /// 1-based, 0: unknown
    line: i32,
    /// 1-based, 0: unknown
    column: i32,
    text: Vec<u8>,
    output_line: u32,
}

// ---------------------------------------------------------------------------
// The application
// ---------------------------------------------------------------------------

fn is_preview(app: App, nb: &Notebook) -> bool {
    app.frame.notebook.get().as_ref() == Some(nb.upcast_ref())
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

struct BuildPage {
    app: App,
    /// the page whose data this is
    page: glib::WeakRef<Widget>,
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
        if let Some(id) = self.flush_id.take() {
            id.remove();
        }
    }
}

/// TaskPageAction: what a header button does
pub type TaskPageAction = Option<fn(app: App)>;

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

/// The page of app.pages.build
fn app_page(app: App) -> Option<(Widget, Rc<BuildPage>)> {
    let page = app.pages.build.get()?;
    let bp = page_state(&page)?;
    Some((page, bp))
}

fn ensure_css() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        theme_add_css_str(".task-build { background-color: @bg_view; }\
.task-build listview { background-color: @bg_view; }\
.task-build .task-header { padding: 4px 10px; color: @fg; }\
.task-build .task-row { padding: 3px 10px; }\
.task-build .task-error { color: @error; }\
.task-build .task-warning { color: @warning; }\
.task-build .task-note { color: @fg_subtle; }\
.task-build .task-output, .task-build .task-output text {  font-family: @font_code; background-color: @bg_view; color: @fg; }");
    });
}

impl MessageKind {
    fn css_class(self) -> &'static str {
        match self {
            MessageKind::Error => "task-error",
            MessageKind::Warning => "task-warning",
            _ => "task-note",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            MessageKind::Error => "dialog-error",
            MessageKind::Warning => "dialog-warning",
            _ => "dialog-information",
        }
    }
}

fn escape(b: &[u8]) -> glib::GString {
    glib::markup_escape_text(&String::from_utf8_lossy(b))
}

fn subtle() -> glib::GString {
    glib::markup_escape_text(palette_color(PAL_FG_SUBTLE as i32).as_str())
}

fn on_setup(item: &glib::Object) {
    let Some(item) = item.downcast_ref::<gtk4::ListItem>() else { return };
    // One icon per kind (only the row's is shown), then the message
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    row.add_css_class("task-row");
    for k in MessageKind::ALL {
        let icon = icon_image(k.icon());
        icon.add_css_class(k.css_class());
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
    for k in MessageKind::ALL {
        let Some(c) = child else { return };
        c.set_visible(k == it.kind);
        child = c.next_sibling();
    }
    let Some(label) = child.and_downcast::<gtk4::Label>() else { return };
    let place = match &it.shown {
        None => String::new(),
        Some(shown) if it.column > 0 => format!("{}:{}:{}", String::from_utf8_lossy(shown), it.line, it.column),
        Some(shown) if it.line > 0 => format!("{}:{}", String::from_utf8_lossy(shown), it.line),
        Some(shown) => String::from_utf8_lossy(shown).into_owned(),
    };
    label.set_markup(&format!(
        "{}  <span foreground=\"{}\">{}</span>",
        escape(&it.text),
        subtle(),
        glib::markup_escape_text(&place)
    ));
    label.set_tooltip_text(Some(&String::from_utf8_lossy(&it.text)));
}

impl BuildPage {
    /// Scroll the output to the line a message was read on
    fn show_output_line(&self, line: u32) {
        if line >= self.out_lines.get() {
            return;
        }
        if let Some(mut it) = self.buffer.iter_at_line(line as i32) {
            self.buffer.place_cursor(&it);
            self.output.scroll_to_iter(&mut it, 0.0, true, 0.0, 0.3);
        }
    }

    fn open_item(&self, position: u32) {
        let Some(obj) = self.store.item(position).and_downcast::<glib::BoxedAnyObject>() else { return };
        let (output_line, path, line, column) = {
            let it = obj.borrow::<MsgData>();
            (it.output_line, it.path.clone(), it.line, it.column)
        };
        self.show_output_line(output_line);
        if let Some(path) = path {
            editor_goto(self.app, &path, (line - 1).max(0), (column - 1).max(0));
        }
    }
}

/// Take page out of the notebook holding it (an editor notebook left empty goes)
fn remove_page(app: App, page: &Widget) {
    let Some(nb) = notebook_of_page(page) else { return };
    if is_preview(app, &nb) {
        nb.remove_page(nb.page_num(page));
    } else {
        crate::editor::editor_notebooks::remove_page(app, page);
    }
}

impl BuildPage {
    fn close(&self) {
        let app = self.app;
        let Some(closed) = app.pages.build.get().filter(|p| self.page.upgrade().as_ref() == Some(p)) else { return };
        if !app.frame.notebook.is_set() {
            return;
        }
        let focus_back = focus_route::return_target(app, &closed);
        app.pages.build.clear();
        remove_page(app, &closed);
        focus_route::return_focus(app, focus_back, &closed);
        drop(closed); // frees bp unless a run still writes to it
    }
}

/// The tab menu's Close
fn on_menu_close(page: &Widget) {
    if let Some(bp) = page_state(page) {
        bp.close();
    }
}

/// Put the page in the preview notebook, after the Git tab and the result
/// pages; it moves from there like an editor tab
fn insert_page(app: App, bp: &BuildPage, page: &Widget) {
    let Some(nb) = app.frame.notebook.get() else { return };
    let num = |p: Widget| nb.page_num(&p).map_or(-1, |n| n as i32);
    let mut after = git_tab_page(app).map_or(0, num);
    for p in [&app.pages.refs, &app.pages.search].into_iter().filter_map(|p| p.get()) {
        after = after.max(num(p));
    }
    nb.insert_page(page, Some(&bp.label), Some((after + 1) as u32));
    nb.set_tab_reorderable(page, true);
    nb.set_tab_detachable(page, true);
    app.pages.build.set(Some(page));
}

fn scrolled(child: &impl IsA<Widget>) -> gtk4::ScrolledWindow {
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(child));
    scroll
}

/// A header button calling an action of task_run
fn action_button(app: App, icon: &str, tooltip: &str, second: bool) -> gtk4::Button {
    let button = icon_button(icon, Some(tooltip));
    button.connect_clicked(move |_| {
        let (run_again, stop) = ACTIONS.with(Cell::get);
        if let Some(action) = if second { stop } else { run_again } {
            action(app);
        }
    });
    button
}

/// The page, made when missing (create); None when it is not open and create
/// is false
fn ensure_page(app: App, create: bool) -> Option<(Widget, Rc<BuildPage>)> {
    let found = app_page(app);
    if found.is_some() || !create || !app.frame.notebook.is_set() {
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
    bar.append(&action_button(app, "view-refresh", &tr("Run Again (F7)"), false));
    let stop = action_button(app, "process-stop", &tr("Stop (Ctrl+F7)"), true);
    stop.set_sensitive(false);
    bar.append(&stop);
    let close_button = icon_button("window-close", Some(&tr("Close Build")));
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

    let label = icon_label("applications-engineering", Some(&tr("Build")));
    let page: Widget = page.upcast();
    let bp = Rc::new(BuildPage {
        app,
        page: page.downgrade(),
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
    list.connect_activate(move |_, position| with(&|bp| bp.open_item(position)));
    let with = with_page.clone();
    close_button.connect_clicked(move |_| with(&BuildPage::close));

    let mclick = gtk4::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    let with = with_page;
    mclick.connect_released(move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        with(&BuildPage::close);
    });
    bp.label.add_controller(mclick);
    // The tab menu, as for an editor tab: move, close
    let rclick = gtk4::GestureClick::new();
    rclick.set_button(gdk::BUTTON_SECONDARY);
    let weak: Weak<BuildPage> = Rc::downgrade(&bp);
    rclick.connect_pressed(move |gesture, _, _, _| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        let Some(bp) = weak.upgrade() else { return };
        let Some(page) = bp.page.upgrade() else { return };
        editor_page_show_context_menu(bp.app, &page, bp.label.upcast_ref(), Some(Rc::new(on_menu_close)));
    });
    bp.label.add_controller(rclick);
    page_set_movable(&page);
    page_set_layout_key(&page, "build");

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

impl BuildPage {
    /// The header: "<b>make test</b>  ~/proj  state"
    fn set_header(&self, state: &[u8]) {
        let dir = short_dir(self.dir.borrow().as_deref());
        let label = self.task_label.borrow().clone().unwrap_or_default();
        self.header.set_markup(&format!(
            "<b>{}</b>  <span foreground=\"{}\">{}</span>  {}",
            escape(&label),
            subtle(),
            escape(&dir),
            escape(state)
        ));
    }

    fn running_header(&self) {
        let state = match counts_text(self.errors.get(), self.warnings.get()) {
            None => tr("running…").into_bytes(),
            Some(counts) => printf_s(&tr("running… %s"), &counts),
        };
        self.set_header(&state);
    }

    fn flush_output(&self) {
        if let Some(id) = self.flush_id.take() {
            id.remove();
        }
        let pending = std::mem::take(&mut *self.pending.borrow_mut());
        if pending.is_empty() {
            return;
        }
        self.buffer.insert(&mut self.buffer.end_iter(), &String::from_utf8_lossy(&pending));
        self.output.scroll_mark_onscreen(&self.end_mark);
    }
}

/// The page of the current workspace, made when missing and (front) shown
/// in front of its notebook, emptied for the task label running in dir;
/// returns the page
pub fn task_page_begin(app: App, label: Option<&[u8]>, dir: &[u8], front: bool) -> Option<Widget> {
    let (page, bp) = ensure_page(app, true)?;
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
    *bp.task_label.borrow_mut() = label.map(|l| l.to_vec());
    *bp.dir.borrow_mut() = Some(dir.to_vec());
    bp.stop.set_sensitive(true);
    bp.running_header();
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
            pending.extend_from_slice(tr("(the rest of the output is not shown)").as_bytes());
            pending.push(b'\n');
        }
    }
    if bp.flush_id.borrow().is_none() {
        let weak = Rc::downgrade(&bp);
        let id = glib::timeout_add_local_once(Duration::from_millis(FLUSH_MS), move || {
            if let Some(bp) = weak.upgrade() {
                bp.flush_id.take(); // removed when this returns
                bp.flush_output();
            }
        });
        *bp.flush_id.borrow_mut() = Some(id);
    }
}

impl BuildPage {
    /// The file of a message as shown: relative to the task's folder when under it
    fn shown_file(&self, path: &[u8]) -> Vec<u8> {
        let dir = self.dir.borrow();
        let d = dir.as_deref().unwrap_or_default();
        let n = d.len();
        if n > 0 && path.starts_with(d) && path.len() > n && (path[n] == b'/' || path[n] == b'\\') {
            return path[n + 1..].to_vec();
        }
        path.to_vec()
    }
}

/// A message read in the output
pub fn task_page_add_message(page: &Widget, m: &Message) {
    let Some(bp) = page_state(page) else { return };
    let path = m.file.as_deref().map(|f| f.to_vec());
    let shown = path.as_deref().map(|p| bp.shown_file(p));
    let data = MsgData {
        kind: m.kind,
        path,
        shown,
        line: m.line,
        column: m.column,
        text: m.text.clone(),
        output_line: m.output_line,
    };
    bp.store.append(&glib::BoxedAnyObject::new(data));
    if m.kind == MessageKind::Error {
        bp.errors.set(bp.errors.get() + 1);
    }
    if m.kind == MessageKind::Warning {
        bp.warnings.set(bp.warnings.get() + 1);
    }
    if bp.running.get() {
        bp.running_header();
    }
}

/// The run ended: success, exit status (-1: did not start or was stopped),
/// stopped by the user, its time in microseconds and the counts
pub fn task_page_finish(
    page: &Widget,
    success: bool,
    status: i32,
    stopped: bool,
    usec: i64,
    errors: u32,
    warnings: u32,
) {
    let Some(bp) = page_state(page) else { return };
    bp.flush_output();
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
    bp.set_header(&state);
}

/// F8 / Shift+F8: the next / previous error or warning of the Build page,
/// opened in an editor tab; false when the page is closed or has none
pub fn task_page_step(app: App, forward: bool) -> bool {
    let Some((_, bp)) = app_page(app) else { return false };
    let n = bp.store.n_items();
    if n == 0 {
        return false;
    }
    let cur = bp.selection.selected();
    for k in 1..=n {
        let i = if cur == gtk4::INVALID_LIST_POSITION {
            if forward {
                k - 1
            } else {
                n - k
            }
        } else if forward {
            (cur + k) % n
        } else {
            (cur + n - k) % n
        };
        let wanted = bp.store.item(i).and_downcast::<glib::BoxedAnyObject>().is_some_and(|obj| {
            let it = obj.borrow::<MsgData>();
            it.path.is_some() && it.kind != MessageKind::Note
        });
        if !wanted {
            continue;
        }
        bp.selection.set_selected(i);
        bp.list.scroll_to(i, gtk4::ListScrollFlags::NONE, None);
        bp.open_item(i);
        return true;
    }
    false
}

/// The page of the workspace left (or None): taken out of the preview
/// notebook with its tab; in the editor panel or a terminal pane, it
/// already left with them (detach_tabs())
fn detach_page(app: App) -> Option<Widget> {
    let (page, _) = app_page(app)?;
    let nb = app.frame.notebook.get()?;
    if let Some(root) = page.root() {
        if RootExt::focus(&root).is_some_and(|focus| focus.is_ancestor(&page)) {
            root.set_focus(None::<&Widget>);
        }
    }
    app.pages.build.clear();
    if notebook_of_page(&page).is_some_and(|holder| holder == nb) {
        nb.remove_page(nb.page_num(&page));
    }
    Some(page)
}

/// The Build page of the workspace left, set aside in ws
pub fn task_page_workspace_hidden(app: App, ws: &VirtualLayout) {
    let Some(page) = detach_page(app) else { return };
    ws.build_page.set(Some(page));
}

/// The Build page of ws put back
pub fn task_page_workspace_shown(app: App, ws: &VirtualLayout) {
    let Some(page) = ws.build_page.take() else { return };
    if let Some(bp) = page_state(&page).filter(|_| app.frame.notebook.is_set() && !app.pages.build.is_set()) {
        if notebook_of_page(&page).is_some() {
            app.pages.build.set(Some(&page)); // back with the editor panel or the terminal panes
        } else {
            insert_page(app, &bp, &page);
        }
    }
}

/// The Build page of ws dropped with it
pub fn task_page_workspace_removed(app: App, ws: &VirtualLayout) {
    if app.workspaces.current.get() >= 0
        && app.workspaces.current.get() < app.workspaces.count.get()
        && std::ptr::eq(ws, &app.workspaces.layouts[app.workspaces.current.get() as usize])
    {
        if let Some(page) = detach_page(app) {
            remove_page(app, &page); // still in the editor panel shown
        }
    }
    ws.build_page.clear();
}

/// page has the focus, or is the current page of the preview notebook, and shows
fn page_shown(app: App, page: &Widget) -> bool {
    let Some(nb) = app.frame.notebook.get() else { return false };
    let focus = app.frame.window.get().and_then(|w| GtkWindowExt::focus(&w));
    let focused = focus.is_some_and(|f| &f == page || f.is_ancestor(page));
    if !focused && nb.current_page() != nb.page_num(page) {
        return false;
    }
    page.is_mapped()
}

/// Close the Build tab if it has the focus or is the current page of
/// app.frame.notebook (Ctrl+W); true when closed
pub fn task_page_close_shown(app: App) -> bool {
    let Some((page, bp)) = app_page(app) else { return false };
    if !page_shown(app, &page) {
        return false;
    }
    bp.close();
    true
}

/// The Build page, opened empty where it goes when closed, not shown nor
/// focused; None without a preview
pub fn task_page_open(app: App) -> Option<Widget> {
    let fresh = !app.pages.build.is_set();
    let (page, bp) = ensure_page(app, true)?;
    if fresh {
        let empty = tr("No task run yet — press F7 to build the project");
        bp.header.set_markup(&format!("<span foreground=\"{}\">{}</span>", subtle(), escape(empty.as_bytes())));
    }
    Some(page)
}

/// Close the Build page when open
pub fn task_page_close(app: App) {
    if let Some((_, bp)) = app_page(app) {
        bp.close();
    }
}
