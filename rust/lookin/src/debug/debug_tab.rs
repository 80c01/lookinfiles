//! The Debug tab of the preview notebook (src/debug/debug_tab.h,
//! docs/debugger.md): the state of the session and its buttons (continue,
//! pause, steps, restart, stop), the call stack, the variables of the
//! selected frame (a tree whose children are read when unfolded) and the
//! console (the program's output, the adapter's messages, and an
//! expression evaluated on Enter). What the buttons do is given by the
//! session (debug_tab_set_actions()). One tab per workspace; it moves like
//! an editor tab (drag, tab menu) and saved layouts place it. The session
//! writes to the tab of the workspace it was started from, even while
//! another workspace is shown.
//!
//! Written on the C API of GTK, as the C was; a variable is a GObject type
//! of its own (DebugVar), its data read through a raw pointer.

use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::editor::editor_notebooks::{editor_page_set_layout_key, editor_page_set_movable, editor_remove_page};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::debug::debug_config_view::{debug_config_view_new, debug_config_view_refresh};
use crate::gettext::tr_static;
use crate::theme::icons::{icon_button_new, icon_label_new};
use crate::theme::text_style::{set_view_monospace, set_view_text_padding};
use crate::theme::text_tags::text_tag_make;
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::{focus_route_attach_list, focus_route_focus_page};
use crate::widgets::panels::paned_use_thin_handle;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::prelude::*;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib, IntoGlibPtr};
use std::cell::{Cell, UnsafeCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const MAX_CONSOLE_CHARS: c_int = 2 * 1024 * 1024;
const TAB_KEY: &CStr = c"lookin-debug-tab";
const ACTION_KEY: &CStr = c"debug-action";

/// DebugAction
pub const DEBUG_ACT_CONTINUE: c_int = 0;
pub const DEBUG_ACT_PAUSE: c_int = 1;
pub const DEBUG_ACT_STEP_OVER: c_int = 2;
pub const DEBUG_ACT_STEP_INTO: c_int = 3;
pub const DEBUG_ACT_STEP_OUT: c_int = 4;
pub const DEBUG_ACT_RESTART: c_int = 5;
pub const DEBUG_ACT_STOP: c_int = 6;
const N_ACTIONS: usize = 7;

/// DebugState
pub const DEBUG_STATE_IDLE: c_int = 0;
pub const DEBUG_STATE_STARTING: c_int = 1;
pub const DEBUG_STATE_RUNNING: c_int = 2;
pub const DEBUG_STATE_STOPPED: c_int = 3;

/// DebugOutKind
pub const DEBUG_OUT_PROGRAM: c_int = 0;
pub const DEBUG_OUT_ERROR: c_int = 1;
pub const DEBUG_OUT_INFO: c_int = 2;
pub const DEBUG_OUT_RESULT: c_int = 3;

/// DebugTabActions of debug_tab.h
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DebugTabActions {
    pub act: Option<unsafe extern "C" fn(app: *mut AppData, action: c_int)>,
    /// A frame of the call stack chosen (its index)
    pub select_frame: Option<unsafe extern "C" fn(app: *mut AppData, index: c_uint)>,
    /// Read the children of reference into store (DebugVar items)
    pub fetch: Option<unsafe extern "C" fn(app: *mut AppData, reference: i64, store: *mut gio::GListStore)>,
    /// Evaluate an expression typed in the console
    pub evaluate: Option<unsafe extern "C" fn(app: *mut AppData, expression: *const c_char)>,
}

thread_local! {
    static ACTIONS: Cell<DebugTabActions> =
        const { Cell::new(DebugTabActions { act: None, select_frame: None, fetch: None, evaluate: None }) };
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn actions() -> DebugTabActions {
    ACTIONS.with(|a| a.get())
}

/// # Safety
/// `a` is NULL or the actions.
#[no_mangle]
pub unsafe extern "C" fn debug_tab_set_actions(a: *const DebugTabActions) {
    if !a.is_null() {
        ACTIONS.with(|c| c.set(*a));
    }
}

// --- Variables ---

pub struct VarData {
    name: *mut c_char,
    value: *mut c_char,
    kind: *mut c_char,
    reference: i64,
    children: *mut gio::GListStore, // read on the first unfold
    unfold: bool,                   // a scope unfolded when shown
}

impl Default for VarData {
    fn default() -> Self {
        VarData { name: null_mut(), value: null_mut(), kind: null_mut(), reference: 0, children: null_mut(),
                  unfold: false }
    }
}

impl Drop for VarData {
    fn drop(&mut self) {
        // SAFETY: strings of g_utf8_make_valid(), a reference to the store
        unsafe {
            gffi::g_free(self.name.cast());
            gffi::g_free(self.value.cast());
            gffi::g_free(self.kind.cast());
            if !self.children.is_null() {
                gobject::g_object_unref(self.children.cast());
            }
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct DebugVar {
        pub(super) d: UnsafeCell<VarData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DebugVar {
        const NAME: &'static str = "DebugVar";
        type Type = super::DebugVar;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for DebugVar {}
}

glib::wrapper! {
    pub struct DebugVar(ObjectSubclass<imp::DebugVar>);
}

/// The data of a variable (alive as long as it)
unsafe fn var_of(v: *mut c_void) -> *mut VarData {
    let obj: Borrowed<DebugVar> = from_glib_borrow(v as *mut <DebugVar as ObjectType>::GlibType);
    obj.imp().d.get()
}

#[no_mangle]
pub extern "C" fn debug_var_get_type() -> gffi::GType {
    DebugVar::static_type().into_glib()
}

/// A variable (or a scope) of the tree
///
/// # Safety
/// The strings are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn debug_var_new(name: *const c_char, value: *const c_char, kind: *const c_char,
                                       reference: i64) -> *mut c_void {
    let obj: DebugVar = glib::Object::new();
    let v: *mut c_void = IntoGlibPtr::<*mut <DebugVar as ObjectType>::GlibType>::into_glib_ptr(obj).cast();
    let d = &mut *var_of(v);
    d.name = gffi::g_utf8_make_valid(if name.is_null() { c"".as_ptr() } else { name }, -1);
    d.value = if value.is_null() { null_mut() } else { gffi::g_utf8_make_valid(value, -1) };
    d.kind = if !kind.is_null() && *kind != 0 { gffi::g_utf8_make_valid(kind, -1) } else { null_mut() };
    d.reference = reference;
    v
}

/// A scope unfolded when shown (not the expensive ones, such as registers)
///
/// # Safety
/// `var` is NULL or a DebugVar.
#[no_mangle]
pub unsafe extern "C" fn debug_var_set_unfold(var: *mut c_void, unfold: Gboolean) {
    if !var.is_null() {
        (*var_of(var)).unfold = unfold != FALSE;
    }
}

// --- The page ---

struct DebugTab {
    app: *mut AppData,
    page: *mut Widget,
    label: *mut Widget, // the notebook tab's (owned ref)
    status: *mut Widget,
    config: *mut Widget, // the Configuration section
    buttons: [*mut Widget; N_ACTIONS],
    frames: *mut gtk::GtkStringList,
    frame_sel: *mut gtk::GtkSingleSelection,
    frame_list: *mut Widget,
    vars: *mut gtk::GtkTreeListModel,
    var_list: *mut Widget,
    console: *mut gtk::GtkTextBuffer,
    console_view: *mut Widget,
    console_end: *mut gtk::GtkTextMark,
    entry: *mut Widget,
    selecting: bool, // setting the frames: no select_frame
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

unsafe fn page_tab(page: *mut Widget) -> *mut DebugTab {
    if page.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(page.cast(), TAB_KEY.as_ptr()) as *mut DebugTab
    }
}

/// The Debug tab of the current workspace
unsafe fn tab_of(app: *mut AppData) -> *mut DebugTab {
    if app.is_null() {
        null_mut()
    } else {
        page_tab((*app).debug_page)
    }
}

/// The Debug tab the session writes to: the one of the workspace it was
/// started from, set aside with it while another workspace is shown
unsafe fn session_tab(app: *mut AppData) -> *mut DebugTab {
    if app.is_null() {
        null_mut()
    } else {
        page_tab((*app).debug_session_page)
    }
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    // SAFETY: a C string
    unsafe {
        theme_add_css(c".debug-tab .debug-header { padding: 4px 8px; background-color: @bg_bar; }.debug-tab label.debug-pane-title { color: @fg_subtle; font-weight: bold; padding: 4px 8px; }.debug-tab label.debug-var-value { font-family: @font_code; }.debug-tab label.debug-var-type { color: @fg_subtle; }.debug-tab label.debug-frame { font-family: @font_code; }.debug-tab entry.debug-eval { font-family: @font_code; }".as_ptr());
    }
}

unsafe fn scrolled(child: *mut Widget) -> *mut Widget {
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_widget_set_hexpand(scroll, TRUE);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), child);
    scroll
}

unsafe fn titled(title: *const c_char, child: *mut Widget) -> *mut Widget {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    let label = gtk::gtk_label_new(title);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_add_css_class(label, c"debug-pane-title".as_ptr());
    gtk::gtk_box_append(bx.cast(), label);
    gtk::gtk_box_append(bx.cast(), child);
    bx
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type ButtonHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);
type ClickHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);

unsafe extern "C" fn on_button(button: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut DebugTab;
    let a = gobject::g_object_get_data(button.cast(), ACTION_KEY.as_ptr()) as isize as c_int;
    if let Some(act) = actions().act {
        act((*t).app, a);
    }
}

unsafe extern "C" fn on_frame_selected(sel: *mut gtk::GtkSingleSelection, _pspec: *mut gobject::GParamSpec,
                                       data: *mut c_void) {
    let t = data as *mut DebugTab;
    let pos = gtk::gtk_single_selection_get_selected(sel);
    let Some(select) = actions().select_frame else { return };
    if (*t).selecting || pos == gtk::GTK_INVALID_LIST_POSITION {
        return;
    }
    select((*t).app, pos);
}

unsafe extern "C" fn on_frame_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                    _data: *mut c_void) {
    let label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_MIDDLE);
    gtk::gtk_widget_add_css_class(label, c"debug-frame".as_ptr());
    gtk::gtk_widget_set_margin_start(label, 8);
    gtk::gtk_list_item_set_child(item, label);
}

unsafe extern "C" fn on_frame_bind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                   _data: *mut c_void) {
    let s = gtk::gtk_list_item_get_item(item) as *mut gtk::GtkStringObject;
    gtk::gtk_label_set_text(gtk::gtk_list_item_get_child(item).cast(), gtk::gtk_string_object_get_string(s));
}

/// GtkTreeListModel: the children of a variable, read when first unfolded
unsafe extern "C" fn var_children(item: *mut gobject::GObject, data: *mut c_void) -> *mut gio::GListModel {
    let t = data as *mut DebugTab;
    let v = &mut *var_of(item.cast());
    if v.reference <= 0 {
        return null_mut();
    }
    if v.children.is_null() {
        v.children = gio::g_list_store_new(debug_var_get_type());
        if let Some(fetch) = actions().fetch {
            fetch((*t).app, v.reference, v.children);
        }
    }
    gobject::g_object_ref(v.children.cast()).cast()
}

unsafe extern "C" fn on_var_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                  _data: *mut c_void) {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    let name = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(name.cast(), 0.0);
    gtk::gtk_box_append(bx.cast(), name);
    let value = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(value.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(value.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_selectable(value.cast(), TRUE);
    gtk::gtk_widget_set_hexpand(value, TRUE);
    gtk::gtk_widget_add_css_class(value, c"debug-var-value".as_ptr());
    gtk::gtk_box_append(bx.cast(), value);
    let kind = gtk::gtk_label_new(null());
    gtk::gtk_widget_add_css_class(kind, c"debug-var-type".as_ptr());
    gtk::gtk_box_append(bx.cast(), kind);
    let expander = gtk::gtk_tree_expander_new();
    gtk::gtk_tree_expander_set_child(expander.cast(), bx);
    gtk::gtk_list_item_set_child(item, expander);
}

unsafe extern "C" fn on_var_bind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                 _data: *mut c_void) {
    let row = gtk::gtk_list_item_get_item(item) as *mut gtk::GtkTreeListRow;
    let obj = gtk::gtk_tree_list_row_get_item(row);
    let v = &*var_of(obj.cast());
    let expander = gtk::gtk_list_item_get_child(item);
    gtk::gtk_tree_expander_set_list_row(expander.cast(), row);
    let bx = gtk::gtk_tree_expander_get_child(expander.cast());
    let name = gtk::gtk_widget_get_first_child(bx);
    let value = gtk::gtk_widget_get_next_sibling(name);
    let kind = gtk::gtk_widget_get_next_sibling(value);
    let shown = if v.value.is_null() {
        gffi::g_strdup(v.name)
    } else {
        gffi::g_strconcat(v.name, c" =".as_ptr(), null::<c_char>())
    };
    gtk::gtk_label_set_text(name.cast(), shown);
    gffi::g_free(shown.cast());
    gtk::gtk_label_set_text(value.cast(), if v.value.is_null() { c"".as_ptr() } else { v.value });
    gtk::gtk_widget_set_tooltip_text(value, v.value);
    gtk::gtk_label_set_text(kind.cast(), if v.kind.is_null() { c"".as_ptr() } else { v.kind });
    gobject::g_object_unref(obj);
}

unsafe extern "C" fn on_eval(entry: *mut gtk::GtkEntry, data: *mut c_void) {
    let t = data as *mut DebugTab;
    let text = gtk::gtk_editable_get_text(entry.cast());
    let Some(evaluate) = actions().evaluate else { return };
    if *text == 0 {
        return;
    }
    let line = gffi::g_strdup_printf(c"> %s\n".as_ptr(), text);
    debug_tab_append((*t).app, line, DEBUG_OUT_INFO);
    gffi::g_free(line.cast());
    evaluate((*t).app, text);
    gtk::gtk_editable_set_text(entry.cast(), c"".as_ptr());
}

unsafe extern "C" fn on_close_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    debug_tab_close((*(data as *mut DebugTab)).app);
}

unsafe extern "C" fn on_label_middle_click(_g: *mut gtk::GtkGestureClick, _n: c_int, _x: f64, _y: f64,
                                           data: *mut c_void) {
    debug_tab_close((*(data as *mut DebugTab)).app);
}

unsafe extern "C" fn tab_free(data: *mut c_void) {
    let t = Box::from_raw(data as *mut DebugTab);
    let app = t.app;
    if !app.is_null() && (*app).debug_page == t.page {
        (*app).debug_page = null_mut();
    }
    if !app.is_null() && (*app).debug_session_page == t.page {
        (*app).debug_session_page = null_mut();
    }
    for o in [t.label as *mut c_void, t.frame_sel.cast(), t.vars.cast()] {
        if !o.is_null() {
            gobject::g_object_unref(o.cast());
        }
    }
}

unsafe extern "C" fn on_menu_close(_child: *mut Widget, data: *mut c_void) {
    debug_tab_close((*(data as *mut DebugTab)).app);
}

/// The tab menu, as for an editor tab: move, close
unsafe extern "C" fn on_label_right_click(g: *mut gtk::GtkGestureClick, _n: c_int, _x: f64, _y: f64,
                                          data: *mut c_void) {
    gtk::gtk_gesture_set_state(g.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let t = data as *mut DebugTab;
    editor_page_show_context_menu((*t).app, (*t).page, (*t).label, Some(on_menu_close), t.cast());
}

unsafe fn action_button(t: *mut DebugTab, bar: *mut Widget, a: c_int, icon: &CStr, tip: *const c_char) -> *mut Widget {
    let b = icon_button_new(icon.as_ptr(), tip);
    gobject::g_object_set_data(b.cast(), ACTION_KEY.as_ptr(), a as isize as *mut c_void);
    connect(b.cast(), c"clicked", on_button as ButtonHandler as *const (), t.cast());
    gtk::gtk_box_append(bar.cast(), b);
    (*t).buttons[a as usize] = b;
    b
}

/// text_tag_create() with one string property (a role)
unsafe fn tag_create(buf: *mut gtk::GtkTextBuffer, name: &CStr, property: &CStr, value: &CStr) {
    let mut v: gobject::GValue = std::mem::zeroed();
    gobject::g_value_init(&mut v, gobject::G_TYPE_STRING);
    gobject::g_value_set_static_string(&mut v, value.as_ptr());
    let names = [property.as_ptr()];
    text_tag_make(buf, name.as_ptr(), FALSE, 1, names.as_ptr(), &v, null(), null());
    gobject::g_value_unset(&mut v);
}

unsafe fn ensure_tags(buf: *mut gtk::GtkTextBuffer) {
    if !gtk::gtk_text_tag_table_lookup(gtk::gtk_text_buffer_get_tag_table(buf), c"debug-error".as_ptr()).is_null() {
        return;
    }
    tag_create(buf, c"debug-error", c"foreground", c"@error");
    tag_create(buf, c"debug-info", c"foreground", c"@fg_subtle");
    tag_create(buf, c"debug-result", c"foreground", c"@accent_text");
}

/// Put the page at the end of the preview notebook; it moves from there like
/// an editor tab
unsafe fn insert_page(app: *mut AppData, t: *mut DebugTab) {
    let nb = (*app).notebook as *mut gtk::GtkNotebook;
    gtk::gtk_notebook_append_page(nb, (*t).page, (*t).label);
    gtk::gtk_notebook_set_tab_reorderable(nb, (*t).page, TRUE);
    gtk::gtk_notebook_set_tab_detachable(nb, (*t).page, TRUE);
    (*app).debug_page = (*t).page;
}

unsafe fn add_click(widget: *mut Widget, button: c_uint, signal: &CStr, handler: ClickHandler, t: *mut DebugTab) {
    let g = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(g.cast(), button);
    connect(g.cast(), signal, handler as *const (), t.cast());
    gtk::gtk_widget_add_controller(widget, g.cast());
}

unsafe fn ensure_tab(app: *mut AppData) -> *mut DebugTab {
    let t = tab_of(app);
    if !t.is_null() || app.is_null() || (*app).notebook.is_null() {
        return t;
    }
    if !(*app).debug_parked_page.is_null() {
        // The session's tab closed: back as it was (console, call stack)
        let page = std::mem::replace(&mut (*app).debug_parked_page, null_mut());
        let t = page_tab(page);
        if !t.is_null() {
            insert_page(app, t);
        }
        gobject::g_object_unref(page.cast());
        if !t.is_null() {
            return t;
        }
    }
    ensure_css();
    let t = Box::into_raw(Box::new(DebugTab {
        app,
        page: null_mut(),
        label: null_mut(),
        status: null_mut(),
        config: null_mut(),
        buttons: [null_mut(); N_ACTIONS],
        frames: null_mut(),
        frame_sel: null_mut(),
        frame_list: null_mut(),
        vars: null_mut(),
        var_list: null_mut(),
        console: null_mut(),
        console_view: null_mut(),
        console_end: null_mut(),
        entry: null_mut(),
        selecting: false,
    }));
    let page = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(page, c"debug-tab".as_ptr());
    gtk::gtk_widget_set_hexpand(page, TRUE);
    gtk::gtk_widget_set_vexpand(page, TRUE);

    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 4);
    gtk::gtk_widget_add_css_class(bar, c"debug-header".as_ptr());
    (*t).status = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign((*t).status.cast(), 0.0);
    gtk::gtk_label_set_ellipsize((*t).status.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand((*t).status, TRUE);
    gtk::gtk_box_append(bar.cast(), (*t).status);
    action_button(t, bar, DEBUG_ACT_CONTINUE, c"media-playback-start", tr_static("Start or Continue (F5)"));
    action_button(t, bar, DEBUG_ACT_PAUSE, c"media-playback-pause", tr_static("Pause (F6)"));
    action_button(t, bar, DEBUG_ACT_STEP_OVER, c"go-next", tr_static("Step Over (F10)"));
    action_button(t, bar, DEBUG_ACT_STEP_INTO, c"pan-down", tr_static("Step Into (F11)"));
    action_button(t, bar, DEBUG_ACT_STEP_OUT, c"pan-up", tr_static("Step Out (Shift+F11)"));
    action_button(t, bar, DEBUG_ACT_RESTART, c"view-refresh", tr_static("Restart (Ctrl+Shift+F5)"));
    action_button(t, bar, DEBUG_ACT_STOP, c"process-stop", tr_static("Stop (Shift+F5)"));
    let close = icon_button_new(c"window-close".as_ptr(), tr_static("Close Debug"));
    connect(close.cast(), c"clicked", on_close_clicked as ButtonHandler as *const (), t.cast());
    gtk::gtk_box_append(bar.cast(), close);
    gtk::gtk_box_append(page.cast(), bar);
    (*t).config = debug_config_view_new(app);
    gtk::gtk_box_append(page.cast(), (*t).config);

    // Left: call stack over variables; right: the console
    (*t).frames = gtk::gtk_string_list_new(null());
    (*t).frame_sel = gtk::gtk_single_selection_new((*t).frames.cast()); // takes the list
    gtk::gtk_single_selection_set_autoselect((*t).frame_sel, FALSE);
    type Notify = unsafe extern "C" fn(*mut gtk::GtkSingleSelection, *mut gobject::GParamSpec, *mut c_void);
    connect((*t).frame_sel.cast(), c"notify::selected", on_frame_selected as Notify as *const (), t.cast());
    let ff = gtk::gtk_signal_list_item_factory_new();
    connect(ff.cast(), c"setup", on_frame_setup as FactoryHandler as *const (), null_mut());
    connect(ff.cast(), c"bind", on_frame_bind as FactoryHandler as *const (), null_mut());
    gobject::g_object_ref((*t).frame_sel.cast());
    (*t).frame_list = gtk::gtk_list_view_new((*t).frame_sel.cast(), ff);

    let root = gio::g_list_store_new(debug_var_get_type());
    (*t).vars = gtk::gtk_tree_list_model_new(root.cast(), FALSE, FALSE, Some(var_children), t.cast(), None);
    gobject::g_object_ref((*t).vars.cast());
    let vsel = gtk::gtk_single_selection_new((*t).vars.cast());
    gtk::gtk_single_selection_set_autoselect(vsel, FALSE);
    gtk::gtk_single_selection_set_can_unselect(vsel, TRUE);
    let vf = gtk::gtk_signal_list_item_factory_new();
    connect(vf.cast(), c"setup", on_var_setup as FactoryHandler as *const (), null_mut());
    connect(vf.cast(), c"bind", on_var_bind as FactoryHandler as *const (), null_mut());
    gobject::g_object_ref(vsel.cast());
    (*t).var_list = gtk::gtk_list_view_new(vsel.cast(), vf);
    // The global mode's keys (j / k, gt / gT, Ctrl+W w...) in both lists
    focus_route_attach_list(app, (*t).frame_list, (*t).frame_sel.cast());
    focus_route_attach_list(app, (*t).var_list, vsel.cast());
    gobject::g_object_unref(vsel.cast());

    let left = gtk::gtk_paned_new(gtk::GTK_ORIENTATION_VERTICAL);
    paned_use_thin_handle(left);
    gtk::gtk_paned_set_start_child(left.cast(), titled(tr_static("Call Stack"), scrolled((*t).frame_list)));
    gtk::gtk_paned_set_end_child(left.cast(), titled(tr_static("Variables"), scrolled((*t).var_list)));
    gtk::gtk_paned_set_shrink_start_child(left.cast(), FALSE);
    gtk::gtk_paned_set_shrink_end_child(left.cast(), FALSE);
    gtk::gtk_paned_set_position(left.cast(), 140);

    (*t).console_view = gtk::gtk_text_view_new();
    let cv = (*t).console_view;
    gtk::gtk_text_view_set_editable(cv.cast(), FALSE);
    gtk::gtk_text_view_set_cursor_visible(cv.cast(), FALSE);
    gtk::gtk_text_view_set_wrap_mode(cv.cast(), gtk::GTK_WRAP_WORD_CHAR);
    set_view_text_padding(cv);
    set_view_monospace(cv, TRUE);
    (*t).console = gtk::gtk_text_view_get_buffer(cv.cast());
    ensure_tags((*t).console);
    let mut end: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_end_iter((*t).console, &mut end);
    (*t).console_end = gtk::gtk_text_buffer_create_mark((*t).console, null(), &end, FALSE);
    (*t).entry = gtk::gtk_entry_new();
    gtk::gtk_widget_add_css_class((*t).entry, c"debug-eval".as_ptr());
    gtk::gtk_entry_set_placeholder_text((*t).entry.cast(), tr_static("Expression to evaluate (Enter)"));
    type Activate = unsafe extern "C" fn(*mut gtk::GtkEntry, *mut c_void);
    connect((*t).entry.cast(), c"activate", on_eval as Activate as *const (), t.cast());
    let right = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_box_append(right.cast(), scrolled(cv));
    gtk::gtk_box_append(right.cast(), (*t).entry);

    let paned = gtk::gtk_paned_new(gtk::GTK_ORIENTATION_HORIZONTAL);
    paned_use_thin_handle(paned);
    gtk::gtk_widget_set_vexpand(paned, TRUE);
    gtk::gtk_paned_set_start_child(paned.cast(), left);
    gtk::gtk_paned_set_end_child(paned.cast(), titled(tr_static("Console"), right));
    gtk::gtk_paned_set_shrink_start_child(paned.cast(), FALSE);
    gtk::gtk_paned_set_shrink_end_child(paned.cast(), FALSE);
    gtk::gtk_paned_set_position(paned.cast(), 320);
    gtk::gtk_box_append(page.cast(), paned);

    (*t).page = page;
    gobject::g_object_set_data_full(page.cast(), TAB_KEY.as_ptr(), t.cast(), Some(tab_free));
    (*t).label = gobject::g_object_ref_sink(icon_label_new(c"media-playback-start".as_ptr(), tr_static("Debug")).cast())
        .cast();
    add_click((*t).label, gtk4::gdk::ffi::GDK_BUTTON_MIDDLE as c_uint, c"released", on_label_middle_click, t);
    add_click((*t).label, gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as c_uint, c"pressed", on_label_right_click, t);
    editor_page_set_movable(page); // tab drops move it to an editor pane or a terminal pane
    editor_page_set_layout_key(page, c"debug".as_ptr());
    insert_page(app, t);
    tab_set_state(t, DEBUG_STATE_IDLE, null());
    t
}

/// Show the tab of the current workspace (made when missing), in front when
/// front; the session writes to it from then on
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn debug_tab_show(app: *mut AppData, front: Gboolean) {
    let t = ensure_tab(app);
    if t.is_null() {
        return;
    }
    let old = session_tab(app);
    if old != t {
        // The session moves to this workspace's tab: the other one rests
        if !old.is_null() {
            tab_set_state(old, DEBUG_STATE_IDLE, null());
        }
        (*app).debug_session_page = (*t).page;
        // the old one, closed, goes
        let parked = std::mem::replace(&mut (*app).debug_parked_page, null_mut());
        if !parked.is_null() {
            gobject::g_object_unref(parked.cast());
        }
    }
    debug_config_view_refresh((*t).config);
    if front == FALSE {
        return;
    }
    let nb = page_notebook((*t).page);
    if nb.is_null() {
        return;
    }
    let n = gtk::gtk_notebook_page_num(nb, (*t).page);
    if n < 0 {
        return;
    }
    gtk::gtk_notebook_set_current_page(nb, n);
    // The keys of the global mode work there at once: the call stack once
    // it has frames, the console before
    if gio::g_list_model_get_n_items((*t).frames.cast()) > 0 {
        focus_route_focus_page(app, (*t).page);
    } else {
        gtk::gtk_widget_grab_focus((*t).console_view);
    }
}

/// The state, and the text after it ("main.c:12, breakpoint")
///
/// # Safety
/// `app` is NULL or the application's data; `text` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn debug_tab_set_state(app: *mut AppData, state: c_int, text: *const c_char) {
    let t = session_tab(app);
    if !t.is_null() {
        tab_set_state(t, state, text);
    }
}

unsafe fn tab_set_state(t: *mut DebugTab, state: c_int, text: *const c_char) {
    let word = match state {
        DEBUG_STATE_STARTING => tr_static("Starting…"),
        DEBUG_STATE_RUNNING => tr_static("Running"),
        DEBUG_STATE_STOPPED => tr_static("Paused"),
        _ => tr_static("Not debugging (F5 starts)"),
    };
    let markup = if !text.is_null() && *text != 0 {
        gffi::g_markup_printf_escaped(c"<b>%s</b>  %s".as_ptr(), word, text)
    } else {
        gffi::g_markup_printf_escaped(c"<b>%s</b>".as_ptr(), word)
    };
    gtk::gtk_label_set_markup((*t).status.cast(), markup);
    gffi::g_free(markup.cast());
    let on = state != DEBUG_STATE_IDLE;
    let stopped = state == DEBUG_STATE_STOPPED;
    let b = &(*t).buttons;
    gtk::gtk_widget_set_sensitive(b[DEBUG_ACT_CONTINUE as usize], (!on || stopped) as Gboolean);
    gtk::gtk_widget_set_sensitive(b[DEBUG_ACT_PAUSE as usize], (state == DEBUG_STATE_RUNNING) as Gboolean);
    gtk::gtk_widget_set_sensitive(b[DEBUG_ACT_STEP_OVER as usize], stopped as Gboolean);
    gtk::gtk_widget_set_sensitive(b[DEBUG_ACT_STEP_INTO as usize], stopped as Gboolean);
    gtk::gtk_widget_set_sensitive(b[DEBUG_ACT_STEP_OUT as usize], stopped as Gboolean);
    gtk::gtk_widget_set_sensitive(b[DEBUG_ACT_RESTART as usize], on as Gboolean);
    gtk::gtk_widget_set_sensitive(b[DEBUG_ACT_STOP as usize], on as Gboolean);
    gtk::gtk_widget_set_sensitive((*t).entry, stopped as Gboolean);
}

/// Empty the console, the frames and the variables (a new session)
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn debug_tab_clear(app: *mut AppData) {
    let t = session_tab(app);
    if t.is_null() {
        return;
    }
    gtk::gtk_text_buffer_set_text((*t).console, c"".as_ptr(), 0);
    debug_tab_set_frames(app, null(), 0);
    debug_tab_set_scopes(app, null_mut());
}

/// # Safety
/// `app` is NULL or the application's data; `text` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn debug_tab_append(app: *mut AppData, text: *const c_char, kind: c_int) {
    let t = session_tab(app);
    if t.is_null() || text.is_null() {
        return;
    }
    let valid = gffi::g_utf8_make_valid(text, -1);
    let console = (*t).console;
    let mut end: gtk::GtkTextIter = std::mem::zeroed();
    if gtk::gtk_text_buffer_get_char_count(console) > MAX_CONSOLE_CHARS {
        let mut start: gtk::GtkTextIter = std::mem::zeroed();
        let mut cut: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_start_iter(console, &mut start);
        gtk::gtk_text_buffer_get_iter_at_offset(console, &mut cut, MAX_CONSOLE_CHARS / 2);
        gtk::gtk_text_buffer_delete(console, &mut start, &mut cut);
    }
    gtk::gtk_text_buffer_get_end_iter(console, &mut end);
    let tag: Option<&CStr> = match kind {
        DEBUG_OUT_ERROR => Some(c"debug-error"),
        DEBUG_OUT_INFO => Some(c"debug-info"),
        DEBUG_OUT_RESULT => Some(c"debug-result"),
        _ => None,
    };
    match tag {
        Some(tag) => {
            gtk::gtk_text_buffer_insert_with_tags_by_name(console, &mut end, valid, -1, tag.as_ptr(), null::<c_char>())
        }
        None => gtk::gtk_text_buffer_insert(console, &mut end, valid, -1),
    }
    gffi::g_free(valid.cast());
    gtk::gtk_text_view_scroll_mark_onscreen((*t).console_view.cast(), (*t).console_end);
}

/// The call stack ("name  file:line" each; NULL: none), selected
///
/// # Safety
/// `app` is NULL or the application's data; `frames` NULL or a
/// NULL-terminated vector of C strings.
#[no_mangle]
pub unsafe extern "C" fn debug_tab_set_frames(app: *mut AppData, frames: *const *const c_char, selected: c_uint) {
    let t = session_tab(app);
    if t.is_null() {
        return;
    }
    (*t).selecting = true;
    gtk::gtk_string_list_splice((*t).frames, 0, gio::g_list_model_get_n_items((*t).frames.cast()), frames);
    if !frames.is_null() && !(*frames).is_null() {
        gtk::gtk_single_selection_set_selected((*t).frame_sel, selected);
    }
    (*t).selecting = false;
}

/// The scopes of the selected frame (DebugVar items, taken; NULL: none)
///
/// # Safety
/// `app` is NULL or the application's data; `scopes` NULL or a GListStore
/// of DebugVar items (its reference taken).
#[no_mangle]
pub unsafe extern "C" fn debug_tab_set_scopes(app: *mut AppData, scopes: *mut gio::GListStore) {
    let t = session_tab(app);
    if t.is_null() {
        if !scopes.is_null() {
            gobject::g_object_unref(scopes.cast());
        }
        return;
    }
    let store = gtk::gtk_tree_list_model_get_model((*t).vars) as *mut gio::GListStore;
    gio::g_list_store_remove_all(store);
    let n = if scopes.is_null() { 0 } else { gio::g_list_model_get_n_items(scopes.cast()) };
    for i in 0..n {
        let item = gio::g_list_model_get_item(scopes.cast(), i);
        gio::g_list_store_append(store, item.cast());
        gobject::g_object_unref(item.cast());
    }
    if !scopes.is_null() {
        gobject::g_object_unref(scopes.cast());
    }
    // The scopes unfolded (their rows move down as the ones above unfold:
    // the last first)
    for i in (0..n).rev() {
        let v = gio::g_list_model_get_item(store.cast(), i);
        let row = gtk::gtk_tree_list_model_get_child_row((*t).vars, i);
        if !row.is_null() && !v.is_null() && (*var_of(v.cast())).unfold {
            gtk::gtk_tree_list_row_set_expanded(row, TRUE);
        }
        if !row.is_null() {
            gobject::g_object_unref(row.cast());
        }
        if !v.is_null() {
            gobject::g_object_unref(v.cast());
        }
    }
}

/// Whether the tab holds the keyboard focus
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn debug_tab_has_focus(app: *mut AppData) -> Gboolean {
    let t = tab_of(app);
    if t.is_null() || (*app).window.is_null() {
        return FALSE;
    }
    let focus = gtk::gtk_root_get_focus((*app).window.cast());
    (!focus.is_null() && (focus == (*t).page || gtk::gtk_widget_is_ancestor(focus, (*t).page) != FALSE)) as Gboolean
}

/// Close the tab (Ctrl+W or its cross); the session's tab is kept aside,
/// still written to, and debug_tab_show() brings it back as it was
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn debug_tab_close(app: *mut AppData) {
    let t = tab_of(app);
    if t.is_null() {
        return;
    }
    let nb = page_notebook((*t).page);
    if nb.is_null() {
        return;
    }
    let page = (*t).page;
    // The session's tab is kept aside, still written to, until reopened
    if (*app).debug_session_page == page {
        let parked = std::mem::replace(&mut (*app).debug_parked_page, null_mut());
        if !parked.is_null() {
            gobject::g_object_unref(parked.cast());
        }
        (*app).debug_parked_page = gobject::g_object_ref(page.cast()).cast();
    }
    (*app).debug_page = null_mut();
    if nb as *mut Widget == (*app).notebook {
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, page)); // frees t unless kept aside
    } else {
        editor_remove_page(app, page); // an editor notebook left empty goes
    }
}

/// Close the tab when it is the one shown (Ctrl+W); FALSE otherwise
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn debug_tab_close_shown(app: *mut AppData) -> Gboolean {
    let t = tab_of(app);
    if t.is_null() {
        return FALSE;
    }
    let nb = page_notebook((*t).page);
    if nb.is_null() {
        return FALSE;
    }
    let n = gtk::gtk_notebook_page_num(nb, (*t).page);
    if n < 0 || gtk::gtk_notebook_get_current_page(nb) != n || gtk::gtk_widget_get_mapped((*t).page) == FALSE {
        return FALSE;
    }
    debug_tab_close(app);
    TRUE
}

/// The session's tab back in the current workspace when it was closed (not
/// in front); nothing otherwise
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn debug_tab_reopen_closed(app: *mut AppData) {
    if !app.is_null() && !(*app).debug_parked_page.is_null() && tab_of(app).is_null() {
        ensure_tab(app);
    }
}

/// The tab, opened empty where it goes when closed, not shown nor focused
/// (saved layouts open it); NULL without a preview
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn debug_tab_open(app: *mut AppData) -> *mut Widget {
    let t = ensure_tab(app);
    if t.is_null() {
        null_mut()
    } else {
        (*t).page
    }
}

/// The page of the workspace left, an owned ref (or NULL): taken out of the
/// preview notebook with its tab; in the editor panel or a terminal pane, it
/// already left with them (editor_detach_tabs())
unsafe fn detach_page(app: *mut AppData) -> *mut Widget {
    let page = (*app).debug_page;
    if page_tab(page).is_null() || (*app).notebook.is_null() {
        return null_mut();
    }
    let root = gtk::gtk_widget_get_root(page);
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    if !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, page) != FALSE {
        gtk::gtk_root_set_focus(root, null_mut());
    }
    gobject::g_object_ref(page.cast());
    (*app).debug_page = null_mut();
    let nb = page_notebook(page);
    if !nb.is_null() && nb as *mut Widget == (*app).notebook {
        gtk::gtk_notebook_remove_page(nb, gtk::gtk_notebook_page_num(nb, page));
    }
    page
}

/// Each workspace has its own Debug tab: set aside in ws when ws is hidden
///
/// # Safety
/// `app` and `ws` are NULL or the application's data and one of its
/// workspaces.
#[no_mangle]
pub unsafe extern "C" fn debug_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let page = detach_page(app);
    if page.is_null() {
        return;
    }
    if !(*ws).debug_page.is_null() {
        gobject::g_object_unref((*ws).debug_page.cast());
    }
    (*ws).debug_page = page;
}

/// Put back when ws is shown
///
/// # Safety
/// As debug_tab_workspace_hidden().
#[no_mangle]
pub unsafe extern "C" fn debug_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).debug_page.is_null() {
        return;
    }
    let page = std::mem::replace(&mut (*ws).debug_page, null_mut());
    let t = page_tab(page);
    if !t.is_null() && !(*app).notebook.is_null() && (*app).debug_page.is_null() {
        if !page_notebook(page).is_null() {
            (*app).debug_page = page; // back with the editor panel or the terminal panes
        } else {
            insert_page(app, t);
        }
    }
    gobject::g_object_unref(page.cast());
}

/// Dropped with ws
///
/// # Safety
/// As debug_tab_workspace_hidden().
#[no_mangle]
pub unsafe extern "C" fn debug_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let cur = (*app).current_ws;
    if cur >= 0 && cur < (*app).num_workspaces && ws == &mut (*app).workspaces[cur as usize] as *mut VirtualLayout {
        let page = detach_page(app);
        if !page.is_null() {
            let nb = page_notebook(page);
            if !nb.is_null() {
                editor_remove_page(app, page); // still in the editor panel shown
            }
            gobject::g_object_unref(page.cast());
        }
    }
    let page = std::mem::replace(&mut (*ws).debug_page, null_mut());
    if !page.is_null() {
        gobject::g_object_unref(page.cast());
    }
}
