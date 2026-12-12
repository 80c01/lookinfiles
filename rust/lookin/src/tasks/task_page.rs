//! The Build page of the preview notebook (src/tasks/task_page.h): the
//! task run last, its messages above (one row each, in output order; Enter
//! or a double click opens the place in an editor tab) and its output below,
//! in a split. Its header says what runs, where, the counts and the time it
//! took, with Run Again, Stop and Close buttons. One page per workspace; it
//! moves like an editor tab (drag, tab menu).
//!
//! Written on the C API of GTK, as the C was; its rows are a GObject type of
//! glib-rs (TaskMsgItem).

use crate::git::git_tab::git_tab_page;
use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::editor::editor::editor_open_at;
use crate::editor::editor_notebooks::{editor_page_set_layout_key, editor_page_set_movable, editor_remove_page};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::run_time::run_time_format;
use crate::gettext::{ntr, tr};
use crate::tasks::task_parse::{TaskMessage, MSG_ERROR, MSG_NOTE, MSG_WARNING};
use crate::theme::icons::{icon_button_new, icon_image_new, icon_label_new};
use crate::theme::palette::{palette_color, PAL_FG_SUBTLE};
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::{focus_route_attach_list, focus_route_return, focus_route_return_target};
use crate::widgets::panels::paned_use_thin_handle;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib, IntoGlibPtr};
use gtk4::pango::ffi as pango;
use std::cell::{Cell, UnsafeCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;

/// Output lines shown at most (the messages are still read past them)
const MAX_OUTPUT_LINES: c_uint = 20000;
/// Output added to the view at most this often
const FLUSH_MS: c_uint = 100;

const PAGE_KEY: &CStr = c"task-build-page";

// ---------------------------------------------------------------------------
// One row: a message of the output
// ---------------------------------------------------------------------------

pub struct MsgData {
    kind: c_int,
    /// absolute, or NULL when the output names no file
    path: *mut c_char,
    /// the file as shown: relative to the task's folder when under it
    shown: *mut c_char,
    /// 1-based, 0: unknown
    line: c_int,
    /// 1-based, 0: unknown
    column: c_int,
    text: *mut c_char,
    output_line: c_uint,
}

impl Default for MsgData {
    fn default() -> Self {
        MsgData { kind: MSG_ERROR, path: null_mut(), shown: null_mut(), line: 0, column: 0, text: null_mut(),
                  output_line: 0 }
    }
}

impl Drop for MsgData {
    fn drop(&mut self) {
        // SAFETY: strings of g_strdup(), owned
        unsafe {
            gffi::g_free(self.path.cast());
            gffi::g_free(self.shown.cast());
            gffi::g_free(self.text.cast());
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct TaskMsgItem {
        pub(super) d: UnsafeCell<MsgData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TaskMsgItem {
        const NAME: &'static str = "TaskMsgItem";
        type Type = super::TaskMsgItem;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for TaskMsgItem {}
}

glib::wrapper! {
    pub struct TaskMsgItem(ObjectSubclass<imp::TaskMsgItem>);
}

/// The data of a TaskMsgItem (alive as long as it)
unsafe fn item_of<'a>(item: *mut c_void) -> &'a mut MsgData {
    let obj: Borrowed<TaskMsgItem> =
        from_glib_borrow(item as *mut <TaskMsgItem as glib::object::ObjectType>::GlibType);
    &mut *obj.imp().d.get()
}

fn item_type() -> gffi::GType {
    use glib::prelude::StaticType;
    TaskMsgItem::static_type().into_glib()
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

struct BuildPage {
    app: *mut AppData,
    page: *mut Widget,
    /// tab label (owned ref: kept while the page is set aside)
    label: *mut Widget,
    header: *mut Widget,
    run_again: *mut Widget,
    stop: *mut Widget,
    list: *mut Widget,
    store: *mut gio::GListStore,
    selection: *mut gtk::GtkSingleSelection,
    output: *mut Widget,
    buffer: *mut gtk::GtkTextBuffer,
    end_mark: *mut gtk::GtkTextMark,
    /// output not shown yet
    pending: Vec<u8>,
    flush_id: c_uint,
    /// lines in the buffer
    out_lines: c_uint,
    truncated: bool,
    running: bool,
    /// what runs, or NULL before the first run
    task_label: *mut c_char,
    dir: *mut c_char,
    errors: c_uint,
    warnings: c_uint,
}

/// TaskPageAction: what a header button does
pub type TaskPageAction = Option<unsafe extern "C" fn(app: *mut AppData)>;

thread_local! {
    static ACTIONS: Cell<(TaskPageAction, TaskPageAction)> = const { Cell::new((None, None)) };
}

/// What the header buttons do (task_run sets them)
#[no_mangle]
pub extern "C" fn task_page_set_actions(run_again: TaskPageAction, stop: TaskPageAction) {
    ACTIONS.with(|a| a.set((run_again, stop)));
}

unsafe fn page_state(page: *mut Widget) -> *mut BuildPage {
    if page.is_null() {
        return null_mut();
    }
    gobject::g_object_get_data(page.cast(), PAGE_KEY.as_ptr()).cast()
}

fn ensure_css() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        // SAFETY: a C string
        unsafe {
            theme_add_css(c".task-build { background-color: @bg_view; }\
.task-build listview { background-color: @bg_view; }\
.task-build .task-header { padding: 4px 10px; color: @fg; }\
.task-build .task-row { padding: 3px 10px; }\
.task-build .task-error { color: @error; }\
.task-build .task-warning { color: @warning; }\
.task-build .task-note { color: @fg_subtle; }\
.task-build .task-output, .task-build .task-output text {  font-family: @font_code; background-color: @bg_view; color: @fg; }"
                .as_ptr());
        }
    });
}

fn kind_class(kind: c_int) -> &'static CStr {
    match kind {
        MSG_ERROR => c"task-error",
        MSG_WARNING => c"task-warning",
        _ => c"task-note",
    }
}

fn kind_icon(kind: c_int) -> &'static CStr {
    match kind {
        MSG_ERROR => c"dialog-error",
        MSG_WARNING => c"dialog-warning",
        _ => c"dialog-information",
    }
}

/// An extern "C" callback of any signature as the GCallback g_signal_connect_data() takes
macro_rules! callback {
    ($f:expr, $t:ty) => {
        Some(std::mem::transmute::<$t, unsafe extern "C" fn()>($f))
    };
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: Option<unsafe extern "C" fn()>, data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), handler, data, None, 0);
}

type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);
type ActivateHandler = unsafe extern "C" fn(*mut gtk::GtkListView, c_uint, *mut c_void);
type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type GestureHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);

unsafe extern "C" fn on_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    // One icon per kind (only the row's is shown), then the message
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_widget_add_css_class(row, c"task-row".as_ptr());
    for k in MSG_ERROR..=MSG_NOTE {
        let icon = icon_image_new(kind_icon(k).as_ptr());
        gtk::gtk_widget_add_css_class(icon, kind_class(k).as_ptr());
        gtk::gtk_box_append(row.cast(), icon);
    }
    let label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(label.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_single_line_mode(label.cast(), 1);
    gtk::gtk_widget_set_hexpand(label, 1);
    gtk::gtk_box_append(row.cast(), label);
    gtk::gtk_list_item_set_child(item, row);
}

unsafe extern "C" fn on_bind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem, _data: *mut c_void) {
    let row = gtk::gtk_list_item_get_child(item);
    let it = item_of(gtk::gtk_list_item_get_item(item).cast());
    let mut child = gtk::gtk_widget_get_first_child(row);
    for k in MSG_ERROR..=MSG_NOTE {
        gtk::gtk_widget_set_visible(child, (k == it.kind) as Gboolean);
        child = gtk::gtk_widget_get_next_sibling(child);
    }
    let place = if it.shown.is_null() {
        gffi::g_strdup(c"".as_ptr())
    } else if it.column > 0 {
        gffi::g_strdup_printf(c"%s:%d:%d".as_ptr(), it.shown, it.line, it.column)
    } else if it.line > 0 {
        gffi::g_strdup_printf(c"%s:%d".as_ptr(), it.shown, it.line)
    } else {
        gffi::g_strdup(it.shown)
    };
    let markup = gffi::g_markup_printf_escaped(c"%s  <span foreground=\"%s\">%s</span>".as_ptr(), it.text,
                                               palette_color(PAL_FG_SUBTLE as c_int), place);
    gtk::gtk_label_set_markup(child.cast(), markup);
    gtk::gtk_widget_set_tooltip_text(child, it.text);
    gffi::g_free(markup.cast());
    gffi::g_free(place.cast());
}

/// Scroll the output to the line a message was read on
unsafe fn show_output_line(bp: &BuildPage, line: c_uint) {
    if line >= bp.out_lines {
        return;
    }
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_line(bp.buffer, &mut it, line as c_int);
    gtk::gtk_text_buffer_place_cursor(bp.buffer, &it);
    gtk::gtk_text_view_scroll_to_iter(bp.output.cast(), &mut it, 0.0, 1, 0.0, 0.3);
}

unsafe fn open_item(bp: *mut BuildPage, position: c_uint) {
    let obj = gio::g_list_model_get_item((*bp).store.cast(), position);
    if obj.is_null() {
        return;
    }
    let it = item_of(obj.cast());
    show_output_line(&*bp, it.output_line);
    if !it.path.is_null() {
        editor_open_at((*bp).app, it.path, (it.line - 1).max(0), (it.column - 1).max(0));
    }
    gobject::g_object_unref(obj.cast());
}

unsafe extern "C" fn on_activate(_view: *mut gtk::GtkListView, position: c_uint, data: *mut c_void) {
    open_item(data.cast(), position);
}

/// The notebook holding page (the preview notebook, an editor notebook or a
/// terminal pane), or NULL when it is out of every notebook
unsafe fn page_notebook(page: *mut Widget) -> *mut gtk::GtkNotebook {
    let parent = if page.is_null() { null_mut() } else { gtk::gtk_widget_get_parent(page) };
    let nb = if parent.is_null() { null_mut() } else { gtk::gtk_widget_get_ancestor(parent, gtk::gtk_notebook_get_type()) };
    if !nb.is_null() && gtk::gtk_notebook_page_num(nb.cast(), page) >= 0 {
        nb.cast()
    } else {
        null_mut()
    }
}

/// Take page out of the notebook holding it (an editor notebook left empty goes)
unsafe fn remove_page(app: *mut AppData, page: *mut Widget) {
    let nb = page_notebook(page);
    if nb.is_null() {
        return;
    }
    if nb.cast() == (*app).notebook {
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, page));
    } else {
        editor_remove_page(app, page);
    }
}

unsafe fn close(bp: *mut BuildPage) {
    let app = (*bp).app;
    if (*app).build_page != (*bp).page || (*app).notebook.is_null() {
        return;
    }
    let closed = (*app).build_page;
    let focus_back = focus_route_return_target(app, closed);
    gobject::g_object_ref(closed.cast());
    (*app).build_page = null_mut();
    remove_page(app, closed);
    focus_route_return(app, focus_back, closed);
    gobject::g_object_unref(closed.cast()); // frees bp unless a run still writes to it
}

unsafe extern "C" fn on_close_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    close(data.cast());
}

unsafe extern "C" fn on_run_again_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let bp = data as *mut BuildPage;
    if let Some(run_again) = ACTIONS.with(|a| a.get().0) {
        run_again((*bp).app);
    }
}

unsafe extern "C" fn on_stop_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let bp = data as *mut BuildPage;
    if let Some(stop) = ACTIONS.with(|a| a.get().1) {
        stop((*bp).app);
    }
}

unsafe extern "C" fn on_menu_close(_child: *mut Widget, data: *mut c_void) {
    close(data.cast());
}

/// The tab menu, as for an editor tab: move, close
unsafe extern "C" fn on_label_right_click(gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: f64, _y: f64,
                                          data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let bp = data as *mut BuildPage;
    editor_page_show_context_menu((*bp).app, (*bp).page, (*bp).label, Some(on_menu_close), bp.cast());
}

unsafe extern "C" fn on_label_middle_click(gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: f64, _y: f64,
                                           data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    close(data.cast());
}

unsafe extern "C" fn page_free(p: *mut c_void) {
    let bp = Box::from_raw(p as *mut BuildPage);
    if !bp.app.is_null() && (*bp.app).build_page == bp.page {
        (*bp.app).build_page = null_mut();
    }
    if bp.flush_id != 0 {
        gffi::g_source_remove(bp.flush_id);
    }
    gobject::g_object_unref(bp.store.cast());
    if !bp.label.is_null() {
        gobject::g_object_unref(bp.label.cast());
    }
    gffi::g_free(bp.task_label.cast());
    gffi::g_free(bp.dir.cast());
}

/// Put the page in the preview notebook, after the Git tab and the result
/// pages; it moves from there like an editor tab
unsafe fn insert_page(app: *mut AppData, bp: &BuildPage) {
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let git_page = git_tab_page(app);
    let mut after = if git_page.is_null() { 0 } else { gtk::gtk_notebook_page_num(nb, git_page) };
    if !(*app).refs_page.is_null() {
        after = after.max(gtk::gtk_notebook_page_num(nb, (*app).refs_page));
    }
    if !(*app).search_page.is_null() {
        after = after.max(gtk::gtk_notebook_page_num(nb, (*app).search_page));
    }
    gtk::gtk_notebook_insert_page(nb, bp.page, bp.label, after + 1);
    gtk::gtk_notebook_set_tab_reorderable(nb, bp.page, 1);
    gtk::gtk_notebook_set_tab_detachable(nb, bp.page, 1);
    (*app).build_page = bp.page;
}

unsafe fn scrolled(child: *mut Widget) -> *mut Widget {
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_vexpand(scroll, 1);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), child);
    scroll
}

/// The page, made when missing (create); NULL when it is not open and create
/// is FALSE
unsafe fn ensure_page(app: *mut AppData, create: bool) -> *mut BuildPage {
    let found = page_state((*app).build_page);
    if !found.is_null() || !create || (*app).notebook.is_null() {
        return found;
    }
    ensure_css();
    let bp = Box::into_raw(Box::new(BuildPage {
        app,
        page: null_mut(),
        label: null_mut(),
        header: null_mut(),
        run_again: null_mut(),
        stop: null_mut(),
        list: null_mut(),
        store: gio::g_list_store_new(item_type()),
        selection: null_mut(),
        output: null_mut(),
        buffer: null_mut(),
        end_mark: null_mut(),
        pending: Vec::new(),
        flush_id: 0,
        out_lines: 0,
        truncated: false,
        running: false,
        task_label: null_mut(),
        dir: null_mut(),
        errors: 0,
        warnings: 0,
    }));
    let b = &mut *bp;

    let page = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(page, c"task-build".as_ptr());
    gtk::gtk_widget_set_hexpand(page, 1);
    gtk::gtk_widget_set_vexpand(page, 1);

    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_add_css_class(bar, c"task-header".as_ptr());
    b.header = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(b.header.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(b.header.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(b.header, 1);
    gtk::gtk_box_append(bar.cast(), b.header);
    b.run_again = icon_button_new(c"view-refresh".as_ptr(), tr("Run Again (F7)").as_ptr());
    connect(b.run_again.cast(), c"clicked", callback!(on_run_again_clicked, ClickedHandler), bp.cast());
    gtk::gtk_box_append(bar.cast(), b.run_again);
    b.stop = icon_button_new(c"process-stop".as_ptr(), tr("Stop (Ctrl+F7)").as_ptr());
    gtk::gtk_widget_set_sensitive(b.stop, 0);
    connect(b.stop.cast(), c"clicked", callback!(on_stop_clicked, ClickedHandler), bp.cast());
    gtk::gtk_box_append(bar.cast(), b.stop);
    let close = icon_button_new(c"window-close".as_ptr(), tr("Close Build").as_ptr());
    connect(close.cast(), c"clicked", callback!(on_close_clicked, ClickedHandler), bp.cast());
    gtk::gtk_box_append(bar.cast(), close);
    gtk::gtk_box_append(page.cast(), bar);

    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", callback!(on_setup, FactoryHandler), null_mut());
    connect(factory.cast(), c"bind", callback!(on_bind, FactoryHandler), null_mut());
    b.selection = gtk::gtk_single_selection_new(gobject::g_object_ref(b.store.cast()).cast());
    gtk::gtk_single_selection_set_autoselect(b.selection, 0);
    b.list = gtk::gtk_list_view_new(b.selection.cast(), factory);
    connect(b.list.cast(), c"activate", callback!(on_activate, ActivateHandler), bp.cast());
    focus_route_attach_list(app, b.list, b.selection);

    b.output = gtk::gtk_text_view_new();
    gtk::gtk_widget_add_css_class(b.output, c"task-output".as_ptr());
    gtk::gtk_text_view_set_editable(b.output.cast(), 0);
    gtk::gtk_text_view_set_cursor_visible(b.output.cast(), 0);
    gtk::gtk_text_view_set_left_margin(b.output.cast(), 10);
    b.buffer = gtk::gtk_text_view_get_buffer(b.output.cast());
    let mut end: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_end_iter(b.buffer, &mut end);
    b.end_mark = gtk::gtk_text_buffer_create_mark(b.buffer, null(), &end, 0);

    let paned = gtk::gtk_paned_new(gtk::GTK_ORIENTATION_VERTICAL);
    paned_use_thin_handle(paned);
    gtk::gtk_widget_set_vexpand(paned, 1);
    gtk::gtk_paned_set_start_child(paned.cast(), scrolled(b.list));
    gtk::gtk_paned_set_shrink_start_child(paned.cast(), 0);
    gtk::gtk_paned_set_end_child(paned.cast(), scrolled(b.output));
    gtk::gtk_paned_set_shrink_end_child(paned.cast(), 0);
    gtk::gtk_paned_set_position(paned.cast(), 160);
    gtk::gtk_box_append(page.cast(), paned);

    b.page = page;
    gobject::g_object_set_data_full(page.cast(), PAGE_KEY.as_ptr(), bp.cast(), Some(page_free));
    b.label = gobject::g_object_ref_sink(icon_label_new(c"applications-engineering".as_ptr(), tr("Build").as_ptr()).cast())
        .cast();
    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), gdk::GDK_BUTTON_MIDDLE as c_uint);
    connect(mclick.cast(), c"released", callback!(on_label_middle_click, GestureHandler), bp.cast());
    gtk::gtk_widget_add_controller(b.label, mclick.cast());
    let rclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(rclick.cast(), gdk::GDK_BUTTON_SECONDARY as c_uint);
    connect(rclick.cast(), c"pressed", callback!(on_label_right_click, GestureHandler), bp.cast());
    gtk::gtk_widget_add_controller(b.label, rclick.cast());
    editor_page_set_movable(page);
    editor_page_set_layout_key(page, c"build".as_ptr());

    insert_page(app, b);
    bp
}

/// dir with the home folder as "~"
unsafe fn short_dir(dir: *const c_char) -> *mut c_char {
    let home = CStr::from_ptr(gffi::g_get_home_dir()).to_bytes();
    let n = home.len();
    if !dir.is_null() && n > 1 {
        let d = CStr::from_ptr(dir).to_bytes();
        if d.starts_with(home) && (d.len() == n || d[n] == b'/') {
            return gffi::g_strconcat(c"~".as_ptr(), dir.add(n), null::<c_char>());
        }
    }
    gffi::g_strdup(if dir.is_null() { c"".as_ptr() } else { dir })
}

/// "2 errors, 1 warning", or NULL when there are none
unsafe fn counts_text(errors: c_uint, warnings: c_uint) -> *mut c_char {
    if errors == 0 && warnings == 0 {
        return null_mut();
    }
    let s = gffi::g_string_new(null());
    if errors > 0 {
        let text = gffi::g_strdup_printf(ntr("%u error", "%u errors", errors as u64).as_ptr(), errors);
        gffi::g_string_append(s, text);
        gffi::g_free(text.cast());
    }
    if warnings > 0 {
        if (*s).len > 0 {
            gffi::g_string_append(s, c", ".as_ptr());
        }
        let text = gffi::g_strdup_printf(ntr("%u warning", "%u warnings", warnings as u64).as_ptr(), warnings);
        gffi::g_string_append(s, text);
        gffi::g_free(text.cast());
    }
    gffi::g_string_free(s, 0)
}

/// The header: "<b>make test</b>  ~/proj  state"
unsafe fn set_header(bp: &BuildPage, state: *const c_char) {
    let dir = short_dir(bp.dir);
    let markup = gffi::g_markup_printf_escaped(c"<b>%s</b>  <span foreground=\"%s\">%s</span>  %s".as_ptr(),
                                               if bp.task_label.is_null() { c"".as_ptr() } else { bp.task_label },
                                               palette_color(PAL_FG_SUBTLE as c_int), dir, state);
    gtk::gtk_label_set_markup(bp.header.cast(), markup);
    gffi::g_free(markup.cast());
    gffi::g_free(dir.cast());
}

unsafe fn running_header(bp: &BuildPage) {
    let counts = counts_text(bp.errors, bp.warnings);
    let state = if counts.is_null() {
        gffi::g_strdup(tr("running…").as_ptr())
    } else {
        gffi::g_strdup_printf(tr("running… %s").as_ptr(), counts)
    };
    set_header(bp, state);
    gffi::g_free(state.cast());
    gffi::g_free(counts.cast());
}

unsafe fn flush_output(bp: &mut BuildPage) {
    if bp.flush_id != 0 {
        gffi::g_source_remove(bp.flush_id);
        bp.flush_id = 0;
    }
    if bp.pending.is_empty() {
        return;
    }
    let mut end: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_end_iter(bp.buffer, &mut end);
    gtk::gtk_text_buffer_insert(bp.buffer, &mut end, bp.pending.as_ptr().cast(), bp.pending.len() as c_int);
    bp.pending.clear();
    gtk::gtk_text_view_scroll_mark_onscreen(bp.output.cast(), bp.end_mark);
}

unsafe extern "C" fn on_flush(data: *mut c_void) -> Gboolean {
    let bp = &mut *(data as *mut BuildPage);
    bp.flush_id = 0;
    flush_output(bp);
    gffi::G_SOURCE_REMOVE
}

/// The page of the current workspace, made when missing and (front) shown
/// in front of its notebook, emptied for the task label running in dir;
/// returns the page (a new reference)
///
/// # Safety
/// `app` is the application's data; `label`, `dir` NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn task_page_begin(app: *mut AppData, label: *const c_char, dir: *const c_char,
                                         front: Gboolean) -> *mut Widget {
    let bp = ensure_page(app, true);
    if bp.is_null() {
        return null_mut();
    }
    let b = &mut *bp;
    gio::g_list_store_remove_all(b.store);
    if b.flush_id != 0 {
        gffi::g_source_remove(b.flush_id);
        b.flush_id = 0;
    }
    b.pending.clear();
    gtk::gtk_text_buffer_set_text(b.buffer, c"".as_ptr(), 0);
    b.out_lines = 0;
    b.truncated = false;
    b.errors = 0;
    b.warnings = 0;
    b.running = true;
    gffi::g_free(b.task_label.cast());
    b.task_label = gffi::g_strdup(label);
    gffi::g_free(b.dir.cast());
    b.dir = gffi::g_strdup(dir);
    gtk::gtk_widget_set_sensitive(b.stop, 1);
    running_header(b);
    if front != 0 {
        task_page_present(b.page);
    }
    gobject::g_object_ref(b.page.cast()).cast()
}

/// Show page in front of its notebook (not focused)
///
/// # Safety
/// `page` is NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn task_page_present(page: *mut Widget) {
    let nb = page_notebook(page);
    if !nb.is_null() {
        gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, page));
    }
}

/// Output lines read (each ends with '\n'): kept and shown in batches
///
/// # Safety
/// `page` is NULL or a widget; `text` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn task_page_append_output(page: *mut Widget, text: *const c_char) {
    let bp = page_state(page);
    if bp.is_null() || text.is_null() || (*bp).truncated {
        return;
    }
    let b = &mut *bp;
    let t = CStr::from_ptr(text).to_bytes();
    b.out_lines += t.iter().filter(|&&c| c == b'\n').count() as c_uint;
    b.pending.extend_from_slice(t);
    if b.out_lines >= MAX_OUTPUT_LINES {
        b.truncated = true;
        b.pending.extend_from_slice(tr("(the rest of the output is not shown)").to_bytes());
        b.pending.push(b'\n');
    }
    if b.flush_id == 0 {
        b.flush_id = gffi::g_timeout_add(FLUSH_MS, Some(on_flush), bp.cast());
    }
}

/// The file of a message as shown: relative to the task's folder when under it
unsafe fn shown_file(bp: &BuildPage, path: *const c_char) -> *mut c_char {
    let p = CStr::from_ptr(path).to_bytes();
    let d = if bp.dir.is_null() { &b""[..] } else { CStr::from_ptr(bp.dir).to_bytes() };
    let n = d.len();
    if n > 0 && p.starts_with(d) && p.len() > n && (p[n] == b'/' || p[n] == b'\\') {
        return gffi::g_strdup(path.add(n + 1));
    }
    gffi::g_strdup(path)
}

/// A message read in the output
///
/// # Safety
/// `page` is NULL or a widget; `msg` NULL or a TaskMessage.
#[no_mangle]
pub unsafe extern "C" fn task_page_add_message(page: *mut Widget, msg: *const TaskMessage) {
    let bp = page_state(page);
    if bp.is_null() || msg.is_null() {
        return;
    }
    let b = &mut *bp;
    let m = &*msg;
    let obj: TaskMsgItem = glib::Object::new();
    {
        let it = &mut *obj.imp().d.get();
        it.kind = m.kind;
        it.path = gffi::g_strdup(m.file);
        it.shown = if m.file.is_null() { null_mut() } else { shown_file(b, m.file) };
        it.line = m.line;
        it.column = m.column;
        it.text = gffi::g_strdup(m.text);
        it.output_line = m.output_line;
    }
    let ptr: *mut gobject::GObject =
        IntoGlibPtr::<*mut <TaskMsgItem as glib::object::ObjectType>::GlibType>::into_glib_ptr(obj).cast();
    gio::g_list_store_append(b.store, ptr);
    gobject::g_object_unref(ptr);
    if m.kind == MSG_ERROR {
        b.errors += 1;
    }
    if m.kind == MSG_WARNING {
        b.warnings += 1;
    }
    if b.running {
        running_header(b);
    }
}

/// The run ended: success, exit status (-1: did not start or was stopped),
/// stopped by the user, its time in microseconds and the counts
///
/// # Safety
/// `page` is NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn task_page_finish(page: *mut Widget, success: Gboolean, status: c_int, stopped: Gboolean,
                                          usec: i64, errors: c_uint, warnings: c_uint) {
    let bp = page_state(page);
    if bp.is_null() {
        return;
    }
    let b = &mut *bp;
    flush_output(b);
    b.running = false;
    gtk::gtk_widget_set_sensitive(b.stop, 0);
    let time = run_time_format(usec);
    let counts = counts_text(errors, warnings);
    let end = if stopped != 0 {
        gffi::g_strdup(tr("stopped").as_ptr())
    } else if success != 0 {
        gffi::g_strdup(tr("done").as_ptr())
    } else if status > 0 {
        gffi::g_strdup_printf(tr("failed (exit status %d)").as_ptr(), status)
    } else {
        gffi::g_strdup(tr("failed").as_ptr())
    };
    let state = if counts.is_null() {
        gffi::g_strdup_printf(c"%s · %s".as_ptr(), end, time)
    } else {
        gffi::g_strdup_printf(c"%s, %s · %s".as_ptr(), counts, end, time)
    };
    set_header(b, state);
    gffi::g_free(state.cast());
    gffi::g_free(end.cast());
    gffi::g_free(counts.cast());
    gffi::g_free(time.cast());
}

/// F8 / Shift+F8: the next / previous error or warning of the Build page,
/// opened in an editor tab; FALSE when the page is closed or has none
///
/// # Safety
/// `app` is the application's data.
#[no_mangle]
pub unsafe extern "C" fn task_page_step(app: *mut AppData, forward: Gboolean) -> Gboolean {
    let bp = page_state((*app).build_page);
    if bp.is_null() {
        return 0;
    }
    let b = &*bp;
    let n = gio::g_list_model_get_n_items(b.store.cast());
    if n == 0 {
        return 0;
    }
    let cur = gtk::gtk_single_selection_get_selected(b.selection);
    for k in 1..=n {
        let i = if cur == gtk::GTK_INVALID_LIST_POSITION {
            if forward != 0 { k - 1 } else { n - k }
        } else if forward != 0 {
            (cur + k) % n
        } else {
            (cur + n - k) % n
        };
        let obj = gio::g_list_model_get_item(b.store.cast(), i);
        let it = item_of(obj.cast());
        let wanted = !it.path.is_null() && it.kind != MSG_NOTE;
        gobject::g_object_unref(obj.cast());
        if !wanted {
            continue;
        }
        gtk::gtk_single_selection_set_selected(b.selection, i);
        gtk::gtk_list_view_scroll_to(b.list.cast(), i, gtk::GTK_LIST_SCROLL_NONE, null_mut());
        open_item(bp, i);
        return 1;
    }
    0
}

/// The page of the workspace left, an owned ref (or NULL): taken out of the
/// preview notebook with its tab; in the editor panel or a terminal pane, it
/// already left with them (editor_detach_tabs())
unsafe fn detach_page(app: *mut AppData) -> *mut Widget {
    let page = (*app).build_page;
    if page_state(page).is_null() || (*app).notebook.is_null() {
        return null_mut();
    }
    let root = gtk::gtk_widget_get_root(page);
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    if !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, page) != 0 {
        gtk::gtk_root_set_focus(root, null_mut());
    }
    gobject::g_object_ref(page.cast());
    (*app).build_page = null_mut();
    let nb = page_notebook(page);
    if !nb.is_null() && nb.cast() == (*app).notebook {
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, page));
    }
    page
}

/// The Build page of the workspace left, set aside in ws
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
#[no_mangle]
pub unsafe extern "C" fn task_page_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let page = detach_page(app);
    if page.is_null() {
        return;
    }
    if !(*ws).build_page.is_null() {
        gobject::g_object_unref((*ws).build_page.cast());
    }
    (*ws).build_page = page;
}

/// The Build page of ws put back
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
#[no_mangle]
pub unsafe extern "C" fn task_page_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).build_page.is_null() {
        return;
    }
    let page = (*ws).build_page;
    (*ws).build_page = null_mut();
    let bp = page_state(page);
    if !bp.is_null() && !(*app).notebook.is_null() && (*app).build_page.is_null() {
        if !page_notebook(page).is_null() {
            (*app).build_page = page; // back with the editor panel or the terminal panes
        } else {
            insert_page(app, &*bp);
        }
    }
    gobject::g_object_unref(page.cast());
}

/// The Build page of ws dropped with it
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or a workspace.
#[no_mangle]
pub unsafe extern "C" fn task_page_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let a = &mut *app;
    if a.current_ws >= 0 && a.current_ws < a.num_workspaces && std::ptr::eq(ws, &a.workspaces[a.current_ws as usize]) {
        let page = detach_page(app);
        if !page.is_null() {
            remove_page(app, page); // still in the editor panel shown
            gobject::g_object_unref(page.cast());
        }
    }
    if !(*ws).build_page.is_null() {
        gobject::g_object_unref((*ws).build_page.cast());
        (*ws).build_page = null_mut();
    }
}

/// page has the focus, or is the current page of the preview notebook, and shows
unsafe fn page_shown(app: *mut AppData, page: *mut Widget) -> bool {
    if page.is_null() || (*app).notebook.is_null() {
        return false;
    }
    let focus = if (*app).window.is_null() { null_mut() } else { gtk::gtk_window_get_focus((*app).window.cast()) };
    let focused = !focus.is_null() && (focus == page || gtk::gtk_widget_is_ancestor(focus, page) != 0);
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    if !focused && gtk::gtk_notebook_get_current_page(nb) != gtk::gtk_notebook_page_num(nb, page) {
        return false;
    }
    gtk::gtk_widget_get_mapped(page) != 0
}

/// Close the Build tab if it has the focus or is the current page of
/// app->notebook (Ctrl+W); TRUE when closed
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn task_page_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return 0;
    }
    let bp = page_state((*app).build_page);
    if bp.is_null() || !page_shown(app, (*app).build_page) {
        return 0;
    }
    close(bp);
    1
}

/// The Build page, opened empty where it goes when closed, not shown nor
/// focused; NULL without a preview
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn task_page_open(app: *mut AppData) -> *mut Widget {
    if app.is_null() {
        return null_mut();
    }
    let fresh = (*app).build_page.is_null();
    let bp = ensure_page(app, true);
    if bp.is_null() {
        return null_mut();
    }
    if fresh {
        let markup = gffi::g_markup_printf_escaped(c"<span foreground=\"%s\">%s</span>".as_ptr(),
                                                   palette_color(PAL_FG_SUBTLE as c_int),
                                                   tr("No task run yet — press F7 to build the project").as_ptr());
        gtk::gtk_label_set_markup((*bp).header.cast(), markup);
        gffi::g_free(markup.cast());
    }
    (*bp).page
}

/// Close the Build page when open
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn task_page_close(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let bp = page_state((*app).build_page);
    if !bp.is_null() {
        close(bp);
    }
}
