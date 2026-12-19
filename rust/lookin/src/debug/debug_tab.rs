//! The Debug tab of the preview notebook (debug/debug_tab.rs,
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
//! A variable is a GObject type of its own (DebugVar), the items of the
//! variables' tree.

use crate::editor::editor_tab_menu::editor_page_show_context_menu;
use crate::editor::editor_notebooks::{editor_page_set_layout_key, editor_page_set_movable, editor_remove_page};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::debug::debug_config_view::{debug_config_view_new, debug_config_view_refresh};
use crate::gettext::{tr, tr_static};
use crate::theme::icons::{icon_button_new, icon_label_new};
use crate::theme::text_style::{set_view_monospace, set_view_text_padding};
use crate::theme::text_tags::{text_tag_create, TagVal};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route::{focus_route_attach_list, focus_route_focus_page};
use crate::widgets::panels::paned_use_thin_handle;
use gtk4::ffi as gtk;
use gtk4::prelude::*;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::{from_glib_full, from_glib_none, IntoGlibPtr, ToGlibPtr};
use gtk4::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};

type Widget = gtk::GtkWidget;
type Gboolean = gtk4::glib::ffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const MAX_CONSOLE_CHARS: i32 = 2 * 1024 * 1024;
const TAB_KEY: &str = "lookin-debug-tab";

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

/// What the buttons do, given by the session
#[derive(Clone, Copy)]
pub struct DebugTabActions {
    pub act: Option<unsafe extern "C" fn(app: *mut AppData, action: c_int)>,
    /// A frame of the call stack chosen (its index)
    pub select_frame: Option<unsafe extern "C" fn(app: *mut AppData, index: c_uint)>,
    /// Read the children of reference into store (DebugVar items)
    pub fetch: Option<unsafe fn(app: *mut AppData, reference: i64, store: &gio::ListStore)>,
    /// Evaluate an expression typed in the console
    pub evaluate: Option<unsafe extern "C" fn(app: *mut AppData, expression: *const c_char)>,
}

const NO_ACTIONS: DebugTabActions = DebugTabActions { act: None, select_frame: None, fetch: None, evaluate: None };

thread_local! {
    static ACTIONS: Cell<DebugTabActions> = const { Cell::new(NO_ACTIONS) };
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn actions() -> DebugTabActions {
    ACTIONS.with(|a| a.get())
}

/// The actions of the buttons (None: none)
pub fn debug_tab_set_actions(a: Option<&DebugTabActions>) {
    if let Some(a) = a {
        ACTIONS.with(|c| c.set(*a));
    }
}

// --- Variables ---

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct DebugVar {
        pub(super) name: RefCell<String>,
        pub(super) value: RefCell<Option<String>>,
        pub(super) kind: RefCell<Option<String>>,
        pub(super) reference: Cell<i64>,
        pub(super) children: RefCell<Option<gio::ListStore>>, // read on the first unfold
        pub(super) unfold: Cell<bool>,                       // a scope unfolded when shown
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
    /// A variable (or a scope) of the tree
    pub struct DebugVar(ObjectSubclass<imp::DebugVar>);
}

fn valid(b: &[u8]) -> String {
    String::from_utf8(crate::glib::make_valid(b)).unwrap_or_default()
}

impl DebugVar {
    /// A variable: its name, its value (None: a scope) and its type (None
    /// or empty: none); children read through reference when > 0
    pub fn new(name: &[u8], value: Option<&[u8]>, kind: Option<&[u8]>, reference: i64) -> DebugVar {
        let v: DebugVar = glib::Object::new();
        let d = v.imp();
        d.name.replace(valid(name));
        d.value.replace(value.map(valid));
        d.kind.replace(kind.filter(|k| !k.is_empty()).map(valid));
        d.reference.set(reference);
        v
    }

    /// A scope unfolded when shown (not the expensive ones, such as registers)
    pub fn set_unfold(&self, unfold: bool) {
        self.imp().unfold.set(unfold);
    }
}

// --- The page ---

struct DebugTab {
    app: *mut AppData,
    page: *mut Widget,    // compared, the page owns this state
    label: gtk4::Widget,  // the notebook tab's (owned ref)
    status: gtk4::Label,
    config: gtk4::Widget, // the Configuration section
    buttons: Vec<gtk4::Widget>,
    frames: gtk4::StringList,
    frame_sel: gtk4::SingleSelection,
    vars: gtk4::TreeListModel,
    console: gtk4::TextBuffer,
    console_view: gtk4::TextView,
    console_end: gtk4::TextMark,
    entry: gtk4::Entry,
    selecting: Cell<bool>, // setting the frames: no select_frame
}

impl Drop for DebugTab {
    fn drop(&mut self) {
        // SAFETY: the application outlives its pages
        unsafe {
            let app = self.app;
            if !app.is_null() && (*app).debug_page == self.page {
                (*app).debug_page = null_mut();
            }
            if !app.is_null() && (*app).debug_session_page == self.page {
                (*app).debug_session_page = null_mut();
            }
        }
    }
}

/// The widget of a page
///
/// # Safety
/// `page` is a widget.
unsafe fn widget(page: *mut Widget) -> gtk4::Widget {
    from_glib_none(page)
}

/// The notebook holding page (the preview notebook, an editor notebook or a
/// terminal pane), or None when it is out of every notebook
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

/// The state of a Debug page
///
/// # Safety
/// `page` is NULL or a widget.
unsafe fn page_tab(page: *mut Widget) -> Option<Rc<DebugTab>> {
    if page.is_null() {
        return None;
    }
    // SAFETY: only this module sets this key, always to an Rc<DebugTab>
    widget(page).data::<Rc<DebugTab>>(TAB_KEY).map(|t| t.as_ref().clone())
}

/// The Debug tab of the current workspace
unsafe fn tab_of(app: *mut AppData) -> Option<Rc<DebugTab>> {
    if app.is_null() { None } else { page_tab((*app).debug_page) }
}

/// The Debug tab the session writes to: the one of the workspace it was
/// started from, set aside with it while another workspace is shown
unsafe fn session_tab(app: *mut AppData) -> Option<Rc<DebugTab>> {
    if app.is_null() { None } else { page_tab((*app).debug_session_page) }
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(c".debug-tab .debug-header { padding: 4px 8px; background-color: @bg_bar; }.debug-tab label.debug-pane-title { color: @fg_subtle; font-weight: bold; padding: 4px 8px; }.debug-tab label.debug-var-value { font-family: @font_code; }.debug-tab label.debug-var-type { color: @fg_subtle; }.debug-tab label.debug-frame { font-family: @font_code; }.debug-tab entry.debug-eval { font-family: @font_code; }");
}

fn scrolled(child: &impl IsA<gtk4::Widget>) -> gtk4::ScrolledWindow {
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_hexpand(true);
    scroll.set_child(Some(child));
    scroll
}

fn titled(title: &CStr, child: &impl IsA<gtk4::Widget>) -> gtk4::Box {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let label = gtk4::Label::new(Some(&title.to_string_lossy()));
    label.set_xalign(0.0);
    label.add_css_class("debug-pane-title");
    bx.append(&label);
    bx.append(child);
    bx
}

/// A raw C string of tr_static() as a CStr
fn tr_cstr(msgid: &'static str) -> &'static CStr {
    // SAFETY: tr_static() gives a C string kept for the program's life
    unsafe { CStr::from_ptr(tr_static(msgid)) }
}

fn frame_factory() -> gtk4::SignalListItemFactory {
    let f = gtk4::SignalListItemFactory::new();
    f.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk4::ListItem>() else { return };
        let label = gtk4::Label::new(None);
        label.set_xalign(0.0);
        label.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
        label.add_css_class("debug-frame");
        label.set_margin_start(8);
        item.set_child(Some(&label));
    });
    f.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk4::ListItem>() else { return };
        let (Some(s), Some(label)) = (item.item().and_downcast::<gtk4::StringObject>(),
                                      item.child().and_downcast::<gtk4::Label>()) else { return };
        label.set_text(&s.string());
    });
    f
}

fn var_factory() -> gtk4::SignalListItemFactory {
    let f = gtk4::SignalListItemFactory::new();
    f.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk4::ListItem>() else { return };
        let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let name = gtk4::Label::new(None);
        name.set_xalign(0.0);
        bx.append(&name);
        let value = gtk4::Label::new(None);
        value.set_xalign(0.0);
        value.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        value.set_selectable(true);
        value.set_hexpand(true);
        value.add_css_class("debug-var-value");
        bx.append(&value);
        let kind = gtk4::Label::new(None);
        kind.add_css_class("debug-var-type");
        bx.append(&kind);
        let expander = gtk4::TreeExpander::new();
        expander.set_child(Some(&bx));
        item.set_child(Some(&expander));
    });
    f.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk4::ListItem>() else { return };
        let Some(row) = item.item().and_downcast::<gtk4::TreeListRow>() else { return };
        let Some(v) = row.item().and_downcast::<DebugVar>() else { return };
        let Some(expander) = item.child().and_downcast::<gtk4::TreeExpander>() else { return };
        expander.set_list_row(Some(&row));
        let Some(bx) = expander.child() else { return };
        let labels: Vec<gtk4::Label> = [bx.first_child(), bx.first_child().and_then(|n| n.next_sibling()),
                                        bx.last_child()]
            .into_iter().map(|w| w.and_downcast::<gtk4::Label>().expect("a label")).collect();
        let d = v.imp();
        let value = d.value.borrow().clone();
        let shown = match value {
            None => d.name.borrow().clone(),
            Some(_) => format!("{} =", d.name.borrow()),
        };
        let kind = d.kind.borrow().clone().unwrap_or_default();
        labels[0].set_text(&shown);
        labels[1].set_text(value.as_deref().unwrap_or(""));
        labels[1].set_tooltip_text(value.as_deref());
        labels[2].set_text(&kind);
    });
    f
}

/// GtkTreeListModel: the children of a variable, read when first unfolded
unsafe fn var_children(app: *mut AppData, item: &glib::Object) -> Option<gio::ListModel> {
    let v = item.downcast_ref::<DebugVar>()?;
    let d = v.imp();
    let reference = d.reference.get();
    if reference <= 0 {
        return None;
    }
    let known = d.children.borrow().clone();
    let children = match known {
        Some(c) => c,
        None => {
            let c = gio::ListStore::new::<DebugVar>();
            d.children.replace(Some(c.clone()));
            if let Some(fetch) = actions().fetch {
                fetch(app, reference, &c);
            }
            c
        }
    };
    Some(children.upcast())
}

/// The console's colours
fn ensure_tags(buf: &gtk4::TextBuffer) {
    if buf.tag_table().lookup("debug-error").is_some() {
        return;
    }
    for (name, role) in [(c"debug-error", c"@error"), (c"debug-info", c"@fg_subtle"), (c"debug-result", c"@accent_text")] {
        text_tag_create(buf, Some(name), false, &[(c"foreground", TagVal::S(role))]);
    }
}

/// Put the page at the end of the preview notebook; it moves from there like
/// an editor tab
unsafe fn insert_page(app: *mut AppData, t: &DebugTab) {
    let nb: gtk4::Notebook = from_glib_none((*app).notebook.cast::<gtk::GtkNotebook>());
    let page = widget(t.page);
    nb.append_page(&page, Some(&t.label));
    nb.set_tab_reorderable(&page, true);
    nb.set_tab_detachable(&page, true);
    (*app).debug_page = t.page;
}

unsafe extern "C" fn on_menu_close(_child: *mut Widget, data: *mut c_void) {
    debug_tab_close(data.cast());
}

unsafe fn ensure_tab(app: *mut AppData) -> Option<Rc<DebugTab>> {
    let t = tab_of(app);
    if t.is_some() || app.is_null() || (*app).notebook.is_null() {
        return t;
    }
    if !(*app).debug_parked_page.is_null() {
        // The session's tab closed: back as it was (console, call stack)
        let page = std::mem::replace(&mut (*app).debug_parked_page, null_mut());
        let t = page_tab(page);
        if let Some(t) = &t {
            insert_page(app, t);
        }
        drop(from_glib_full::<_, gtk4::Widget>(page)); // the parked reference
        if t.is_some() {
            return t;
        }
    }
    ensure_css();
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    page.add_css_class("debug-tab");
    page.set_hexpand(true);
    page.set_vexpand(true);
    let page_ptr: *mut Widget = page.upcast_ref::<gtk4::Widget>().to_glib_none().0;

    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    bar.add_css_class("debug-header");
    let status = gtk4::Label::new(None);
    status.set_xalign(0.0);
    status.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    status.set_hexpand(true);
    bar.append(&status);
    let mut buttons = Vec::with_capacity(N_ACTIONS);
    for (a, icon, tip) in [
        (DEBUG_ACT_CONTINUE, c"media-playback-start", tr_static("Start or Continue (F5)")),
        (DEBUG_ACT_PAUSE, c"media-playback-pause", tr_static("Pause (F6)")),
        (DEBUG_ACT_STEP_OVER, c"go-next", tr_static("Step Over (F10)")),
        (DEBUG_ACT_STEP_INTO, c"pan-down", tr_static("Step Into (F11)")),
        (DEBUG_ACT_STEP_OUT, c"pan-up", tr_static("Step Out (Shift+F11)")),
        (DEBUG_ACT_RESTART, c"view-refresh", tr_static("Restart (Ctrl+Shift+F5)")),
        (DEBUG_ACT_STOP, c"process-stop", tr_static("Stop (Shift+F5)")),
    ] {
        let b: gtk4::Button = from_glib_none(icon_button_new(icon.as_ptr(), tip).cast::<gtk::GtkButton>());
        b.connect_clicked(move |_| {
            if let Some(act) = actions().act {
                // SAFETY: the application outlives its pages
                unsafe { act(app, a) };
            }
        });
        bar.append(&b);
        buttons.push(b.upcast::<gtk4::Widget>());
    }
    let close: gtk4::Button =
        from_glib_none(icon_button_new(c"window-close".as_ptr(), tr_static("Close Debug")).cast::<gtk::GtkButton>());
    // SAFETY: the application outlives its pages
    close.connect_clicked(move |_| unsafe { debug_tab_close(app) });
    bar.append(&close);
    page.append(&bar);
    let config: gtk4::Widget = from_glib_none(debug_config_view_new(app));
    page.append(&config);

    // Left: call stack over variables; right: the console
    let frames = gtk4::StringList::new(&[]);
    let frame_sel = gtk4::SingleSelection::new(Some(frames.clone()));
    frame_sel.set_autoselect(false);
    let frame_list = gtk4::ListView::new(Some(frame_sel.clone()), Some(frame_factory()));

    let root = gio::ListStore::new::<DebugVar>();
    // SAFETY: the application outlives its pages
    let vars = gtk4::TreeListModel::new(root, false, false, move |item| unsafe { var_children(app, item) });
    let vsel = gtk4::SingleSelection::new(Some(vars.clone()));
    vsel.set_autoselect(false);
    vsel.set_can_unselect(true);
    let var_list = gtk4::ListView::new(Some(vsel.clone()), Some(var_factory()));
    // The global mode's keys (j / k, gt / gT, Ctrl+W w...) in both lists
    focus_route_attach_list(app, frame_list.upcast_ref::<gtk4::Widget>().to_glib_none().0,
                            frame_sel.to_glib_none().0);
    focus_route_attach_list(app, var_list.upcast_ref::<gtk4::Widget>().to_glib_none().0,
                            vsel.to_glib_none().0);

    let left = gtk4::Paned::new(gtk4::Orientation::Vertical);
    paned_use_thin_handle(left.upcast_ref::<gtk4::Widget>().to_glib_none().0);
    left.set_start_child(Some(&titled(tr_cstr("Call Stack"), &scrolled(&frame_list))));
    left.set_end_child(Some(&titled(tr_cstr("Variables"), &scrolled(&var_list))));
    left.set_shrink_start_child(false);
    left.set_shrink_end_child(false);
    left.set_position(140);

    let console_view = gtk4::TextView::new();
    console_view.set_editable(false);
    console_view.set_cursor_visible(false);
    console_view.set_wrap_mode(gtk4::WrapMode::WordChar);
    let cv_ptr: *mut Widget = console_view.upcast_ref::<gtk4::Widget>().to_glib_none().0;
    set_view_text_padding(cv_ptr);
    set_view_monospace(cv_ptr, TRUE);
    let console = console_view.buffer();
    ensure_tags(&console);
    let console_end = console.create_mark(None, &console.end_iter(), false);
    let entry = gtk4::Entry::new();
    entry.add_css_class("debug-eval");
    entry.set_placeholder_text(Some(&tr("Expression to evaluate (Enter)").to_string_lossy()));
    let right = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    right.append(&scrolled(&console_view));
    right.append(&entry);

    let paned = gtk4::Paned::new(gtk4::Orientation::Horizontal);
    paned_use_thin_handle(paned.upcast_ref::<gtk4::Widget>().to_glib_none().0);
    paned.set_vexpand(true);
    paned.set_start_child(Some(&left));
    paned.set_end_child(Some(&titled(tr_cstr("Console"), &right)));
    paned.set_shrink_start_child(false);
    paned.set_shrink_end_child(false);
    paned.set_position(320);
    page.append(&paned);

    let label: gtk4::Widget = from_glib_none(icon_label_new(c"media-playback-start".as_ptr(), tr_static("Debug")));
    let t = Rc::new(DebugTab { app, page: page_ptr, label: label.clone(), status, config, buttons, frames,
                               frame_sel: frame_sel.clone(), vars, console, console_view, console_end,
                               entry: entry.clone(), selecting: Cell::new(false) });
    let weak: Weak<DebugTab> = Rc::downgrade(&t);
    frame_sel.connect_selected_notify(glib::clone!(#[strong] weak, move |sel| {
        let Some(t) = weak.upgrade() else { return };
        let pos = sel.selected();
        let Some(select) = actions().select_frame else { return };
        if t.selecting.get() || pos == gtk4::INVALID_LIST_POSITION {
            return;
        }
        // SAFETY: the application outlives its pages
        unsafe { select(t.app, pos) };
    }));
    entry.connect_activate(move |entry| {
        let text = entry.text();
        let Some(evaluate) = actions().evaluate else { return };
        if text.is_empty() {
            return;
        }
        let line = crate::glib::cstring(format!("> {text}\n").as_bytes());
        let expression = crate::glib::cstring(text.as_bytes());
        // SAFETY: the application outlives its pages; C strings
        unsafe {
            debug_tab_append(app, line.as_ptr(), DEBUG_OUT_INFO);
            evaluate(app, expression.as_ptr());
        }
        entry.set_text("");
    });
    // SAFETY: as page_tab(); the page owns its state and drops it with itself
    page.set_data(TAB_KEY, t.clone());

    let mclick = gtk4::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    // SAFETY: the application outlives its pages
    mclick.connect_released(move |_, _, _, _| unsafe { debug_tab_close(app) });
    label.add_controller(mclick);
    let rclick = gtk4::GestureClick::new();
    rclick.set_button(gdk::BUTTON_SECONDARY);
    let label_ptr: *mut Widget = label.to_glib_none().0;
    rclick.connect_pressed(move |g, _, _, _| {
        g.set_state(gtk4::EventSequenceState::Claimed);
        // The tab menu, as for an editor tab: move, close
        // SAFETY: the page and its label, alive while the label's gesture is
        unsafe { editor_page_show_context_menu(app, page_ptr, label_ptr, Some(on_menu_close), app.cast()) };
    });
    label.add_controller(rclick);
    editor_page_set_movable(page_ptr); // tab drops move it to an editor pane or a terminal pane
    editor_page_set_layout_key(page_ptr, c"debug".as_ptr());
    insert_page(app, &t);
    tab_set_state(&t, DEBUG_STATE_IDLE, None);
    Some(t)
}

/// Show the tab of the current workspace (made when missing), in front when
/// front; the session writes to it from then on
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn debug_tab_show(app: *mut AppData, front: Gboolean) {
    let Some(t) = ensure_tab(app) else { return };
    let old = session_tab(app);
    if !old.as_ref().is_some_and(|o| Rc::ptr_eq(o, &t)) {
        // The session moves to this workspace's tab: the other one rests
        if let Some(old) = &old {
            tab_set_state(old, DEBUG_STATE_IDLE, None);
        }
        (*app).debug_session_page = t.page;
        // the old one, closed, goes
        let parked = std::mem::replace(&mut (*app).debug_parked_page, null_mut());
        if !parked.is_null() {
            drop(from_glib_full::<_, gtk4::Widget>(parked));
        }
    }
    debug_config_view_refresh(t.config.to_glib_none().0);
    if front == FALSE {
        return;
    }
    let page = widget(t.page);
    let Some(nb) = page_notebook(&page) else { return };
    let Some(n) = nb.page_num(&page) else { return };
    nb.set_current_page(Some(n));
    // The keys of the global mode work there at once: the call stack once
    // it has frames, the console before
    if t.frames.n_items() > 0 {
        focus_route_focus_page(app, t.page);
    } else {
        t.console_view.grab_focus();
    }
}

/// The state, and the text after it ("main.c:12, breakpoint")
///
/// # Safety
/// `app` is NULL or the application's data; `text` NULL or a C string.
pub unsafe extern "C" fn debug_tab_set_state(app: *mut AppData, state: c_int, text: *const c_char) {
    if let Some(t) = session_tab(app) {
        tab_set_state(&t, state, crate::glib::cstr(text));
    }
}

fn tab_set_state(t: &DebugTab, state: c_int, text: Option<&[u8]>) {
    let word = match state {
        DEBUG_STATE_STARTING => tr("Starting…"),
        DEBUG_STATE_RUNNING => tr("Running"),
        DEBUG_STATE_STOPPED => tr("Paused"),
        _ => tr("Not debugging (F5 starts)"),
    };
    let word = glib::markup_escape_text(&word.to_string_lossy());
    let markup = match text.filter(|t| !t.is_empty()) {
        Some(text) => format!("<b>{word}</b>  {}", glib::markup_escape_text(&String::from_utf8_lossy(text))),
        None => format!("<b>{word}</b>"),
    };
    t.status.set_markup(&markup);
    let on = state != DEBUG_STATE_IDLE;
    let stopped = state == DEBUG_STATE_STOPPED;
    let b = &t.buttons;
    b[DEBUG_ACT_CONTINUE as usize].set_sensitive(!on || stopped);
    b[DEBUG_ACT_PAUSE as usize].set_sensitive(state == DEBUG_STATE_RUNNING);
    b[DEBUG_ACT_STEP_OVER as usize].set_sensitive(stopped);
    b[DEBUG_ACT_STEP_INTO as usize].set_sensitive(stopped);
    b[DEBUG_ACT_STEP_OUT as usize].set_sensitive(stopped);
    b[DEBUG_ACT_RESTART as usize].set_sensitive(on);
    b[DEBUG_ACT_STOP as usize].set_sensitive(on);
    t.entry.set_sensitive(stopped);
}

/// Empty the console, the frames and the variables (a new session)
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn debug_tab_clear(app: *mut AppData) {
    let Some(t) = session_tab(app) else { return };
    t.console.set_text("");
    debug_tab_set_frames(app, std::ptr::null(), 0);
    debug_tab_set_scopes(app, None);
}

/// # Safety
/// `app` is NULL or the application's data; `text` NULL or a C string.
pub unsafe extern "C" fn debug_tab_append(app: *mut AppData, text: *const c_char, kind: c_int) {
    let (Some(t), Some(text)) = (session_tab(app), crate::glib::cstr(text)) else { return };
    let text = valid(text);
    let console = &t.console;
    if console.char_count() > MAX_CONSOLE_CHARS {
        let mut start = console.start_iter();
        let mut cut = console.iter_at_offset(MAX_CONSOLE_CHARS / 2);
        console.delete(&mut start, &mut cut);
    }
    let mut end = console.end_iter();
    let tag = match kind {
        DEBUG_OUT_ERROR => Some("debug-error"),
        DEBUG_OUT_INFO => Some("debug-info"),
        DEBUG_OUT_RESULT => Some("debug-result"),
        _ => None,
    };
    match tag {
        Some(tag) => console.insert_with_tags_by_name(&mut end, &text, &[tag]),
        None => console.insert(&mut end, &text),
    }
    t.console_view.scroll_mark_onscreen(&t.console_end);
}

/// The call stack ("name  file:line" each; NULL: none), selected
///
/// # Safety
/// `app` is NULL or the application's data; `frames` NULL or a
/// NULL-terminated vector of C strings.
pub unsafe extern "C" fn debug_tab_set_frames(app: *mut AppData, frames: *const *const c_char, selected: c_uint) {
    let Some(t) = session_tab(app) else { return };
    let mut items = Vec::new();
    let mut p = frames;
    while !p.is_null() && !(*p).is_null() {
        items.push(CStr::from_ptr(*p).to_string_lossy().into_owned());
        p = p.add(1);
    }
    t.selecting.set(true);
    let strs: Vec<&str> = items.iter().map(String::as_str).collect();
    t.frames.splice(0, t.frames.n_items(), &strs);
    if !items.is_empty() {
        t.frame_sel.set_selected(selected);
    }
    t.selecting.set(false);
}

/// The scopes of the selected frame (DebugVar items; None: none)
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe fn debug_tab_set_scopes(app: *mut AppData, scopes: Option<&gio::ListStore>) {
    let Some(t) = session_tab(app) else { return };
    let Some(store) = t.vars.model().downcast::<gio::ListStore>().ok() else { return };
    store.remove_all();
    let n = scopes.map_or(0, |s| s.n_items());
    for item in scopes.iter().flat_map(|s| (0..n).filter_map(|i| s.item(i))) {
        store.append(&item);
    }
    // The scopes unfolded (their rows move down as the ones above unfold:
    // the last first)
    for i in (0..n).rev() {
        let v = store.item(i).and_downcast::<DebugVar>();
        if let (Some(row), Some(v)) = (t.vars.child_row(i), v) {
            if v.imp().unfold.get() {
                row.set_expanded(true);
            }
        }
    }
}

/// Whether the tab holds the keyboard focus
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn debug_tab_has_focus(app: *mut AppData) -> Gboolean {
    let Some(t) = tab_of(app) else { return FALSE };
    if (*app).window.is_null() {
        return FALSE;
    }
    let window: gtk4::Window = from_glib_none((*app).window.cast::<gtk::GtkWindow>());
    let page = widget(t.page);
    GtkWindowExt::focus(&window).is_some_and(|f| f == page || f.is_ancestor(&page)) as Gboolean
}

/// Close the tab (Ctrl+W or its cross); the session's tab is kept aside,
/// still written to, and debug_tab_show() brings it back as it was
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn debug_tab_close(app: *mut AppData) {
    let Some(t) = tab_of(app) else { return };
    let page = widget(t.page);
    let Some(nb) = page_notebook(&page) else { return };
    // The session's tab is kept aside, still written to, until reopened
    if (*app).debug_session_page == t.page {
        let parked = std::mem::replace(&mut (*app).debug_parked_page, null_mut());
        if !parked.is_null() {
            drop(from_glib_full::<_, gtk4::Widget>(parked));
        }
        (*app).debug_parked_page = page.clone().into_glib_ptr();
    }
    (*app).debug_page = null_mut();
    let page_ptr = t.page;
    drop(t);
    if is_preview(app, &nb) {
        nb.remove_page(nb.page_num(&page)); // frees the tab unless kept aside
    } else {
        editor_remove_page(app, page_ptr); // an editor notebook left empty goes
    }
}

/// Close the tab when it is the one shown (Ctrl+W); FALSE otherwise
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn debug_tab_close_shown(app: *mut AppData) -> Gboolean {
    let Some(t) = tab_of(app) else { return FALSE };
    let page = widget(t.page);
    let Some(nb) = page_notebook(&page) else { return FALSE };
    let n = nb.page_num(&page);
    if n.is_none() || nb.current_page() != n || !page.is_mapped() {
        return FALSE;
    }
    drop(t);
    debug_tab_close(app);
    TRUE
}

/// The session's tab back in the current workspace when it was closed (not
/// in front); nothing otherwise
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn debug_tab_reopen_closed(app: *mut AppData) {
    if !app.is_null() && !(*app).debug_parked_page.is_null() && tab_of(app).is_none() {
        ensure_tab(app);
    }
}

/// The tab, opened empty where it goes when closed, not shown nor focused
/// (saved layouts open it); NULL without a preview
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn debug_tab_open(app: *mut AppData) -> *mut Widget {
    ensure_tab(app).map_or(null_mut(), |t| t.page)
}

/// The page of the workspace left, an owned ref (or NULL): taken out of the
/// preview notebook with its tab; in the editor panel or a terminal pane, it
/// already left with them (editor_detach_tabs())
unsafe fn detach_page(app: *mut AppData) -> *mut Widget {
    let page = (*app).debug_page;
    if page_tab(page).is_none() || (*app).notebook.is_null() {
        return null_mut();
    }
    let w = widget(page);
    if let Some(root) = w.root() {
        if root.focus().is_some_and(|f| f.is_ancestor(&w)) {
            root.set_focus(None::<&gtk4::Widget>);
        }
    }
    (*app).debug_page = null_mut();
    if let Some(nb) = page_notebook(&w).filter(|nb| is_preview(app, nb)) {
        nb.remove_page(nb.page_num(&w));
    }
    w.into_glib_ptr()
}

/// Each workspace has its own Debug tab: set aside in ws when ws is hidden
///
/// # Safety
/// `app` and `ws` are NULL or the application's data and one of its
/// workspaces.
pub unsafe extern "C" fn debug_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let page = detach_page(app);
    if page.is_null() {
        return;
    }
    if !(*ws).debug_page.is_null() {
        drop(from_glib_full::<_, gtk4::Widget>((*ws).debug_page));
    }
    (*ws).debug_page = page;
}

/// Put back when ws is shown
///
/// # Safety
/// As debug_tab_workspace_hidden().
pub unsafe extern "C" fn debug_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).debug_page.is_null() {
        return;
    }
    let page = std::mem::replace(&mut (*ws).debug_page, null_mut());
    let w: gtk4::Widget = from_glib_full(page); // the workspace's reference
    if let Some(t) = page_tab(page).filter(|_| !(*app).notebook.is_null() && (*app).debug_page.is_null()) {
        if page_notebook(&w).is_some() {
            (*app).debug_page = page; // back with the editor panel or the terminal panes
        } else {
            insert_page(app, &t);
        }
    }
}

/// Dropped with ws
///
/// # Safety
/// As debug_tab_workspace_hidden().
pub unsafe extern "C" fn debug_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let a = &mut *app;
    if a.current_ws >= 0 && a.current_ws < a.num_workspaces && std::ptr::eq(ws, &a.workspaces[a.current_ws as usize]) {
        let page = detach_page(app);
        if !page.is_null() {
            let w: gtk4::Widget = from_glib_full(page);
            if page_notebook(&w).is_some() {
                editor_remove_page(app, page); // still in the editor panel shown
            }
        }
    }
    let page = std::mem::replace(&mut (*ws).debug_page, null_mut());
    if !page.is_null() {
        drop(from_glib_full::<_, gtk4::Widget>(page));
    }
}
