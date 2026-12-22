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
use crate::editor::editor_notebooks::{editor_page_set_layout_key, page_set_movable, remove_page};
use crate::core::app_types::{app_static, App, AppData, VirtualLayout};
use crate::debug::debug_config_view::{debug_config_view_new, debug_config_view_refresh};
use crate::gettext::tr;
use crate::theme::icons::{icon_button, icon_label};
use crate::gettext::tr_static_cstr;
use crate::theme::text_style::{view_monospace, view_text_padding};
use crate::theme::text_tags::{text_tag_create, TagVal};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route;
use crate::widgets::panels::use_thin_handle;
use gtk4::ffi as gtk;
use gtk4::prelude::*;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::from_glib_none;
use gtk4::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};

type Widget = gtk::GtkWidget;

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
    pub act: Option<fn(action: c_int)>,
    /// A frame of the call stack chosen (its index)
    pub select_frame: Option<fn(index: c_uint)>,
    /// Read the children of reference into store (DebugVar items)
    pub fetch: Option<fn(reference: i64, store: &gio::ListStore)>,
    /// Evaluate an expression typed in the console
    pub evaluate: Option<fn(expression: &str)>,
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
    page: glib::WeakRef<gtk4::Widget>, // the page owns this state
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

impl DebugTab {
    /// Its page (alive while the state is used)
    fn page(&self) -> Option<gtk4::Widget> {
        self.page.upgrade()
    }
}

// --- The fields of AppData this module uses (AppData stays raw: step 6) ---

/// A page pointer of AppData
#[derive(Clone, Copy)]
enum Slot {
    Page,    // the Debug tab of the current workspace
    Session, // the one the session writes to
}

fn slot(app: App, s: Slot) -> Option<gtk4::Widget> {
    let page = match s {
        Slot::Page => app.debug_page.ptr(),
        Slot::Session => app.debug_session_page.ptr(),
    };
    // SAFETY: the page pointers are NULL or live Debug pages (cleared when
    // they go)
    (!page.is_null()).then(|| unsafe { from_glib_none(page) })
}

/// Set a page pointer of AppData (the page owned elsewhere)
fn set_slot(app: App, s: Slot, page: Option<&gtk4::Widget>) {
    let page = page.map_or(null_mut(), |p| p.as_ptr());
    // SAFETY: a live Debug page, or NULL
    unsafe {
        match s {
            Slot::Page => app.debug_page.set_ptr(page),
            Slot::Session => app.debug_session_page.set_ptr(page),
        }
    }
}

/// Clear the page pointers of AppData that point to page (going)
fn forget_page(app: *mut AppData, page: &gtk4::Widget) {
    for s in [Slot::Page, Slot::Session] {
        // SAFETY: as slot(); only the pointers are compared (page is being destroyed)
        let is = !app.is_null() && unsafe {
            match s {
                Slot::Page => (*app).debug_page.ptr() == page.as_ptr(),
                Slot::Session => (*app).debug_session_page.ptr() == page.as_ptr(),
            }
        };
        if is {
            set_slot(app_static(app), s, None);
        }
    }
}

/// Whether the session's closed tab is kept aside (AppData owns a reference)
fn has_parked(app: *mut AppData) -> bool {
    // SAFETY: as slot()
    !app.is_null() && unsafe { !(*app).debug_parked_page.ptr().is_null() }
}

/// Take the parked page out (its reference with it)
fn take_parked(app: *mut AppData) -> Option<gtk4::Widget> {
    if app.is_null() {
        return None;
    }
    // SAFETY: as slot()
    unsafe { (*app).debug_parked_page.take() }
}

/// Park a page (the one parked before dropped)
fn park(app: App, page: gtk4::Widget) {
    drop(take_parked(app.as_raw()));
    // SAFETY: as slot(); AppData keeps the reference
    { app.debug_parked_page.set(Some(page)) };
}

/// A workspace's parked page taken out (its reference with it)
fn ws_take(ws: &VirtualLayout) -> Option<gtk4::Widget> {
    ws.debug_page.take()
}

/// The preview notebook
fn app_notebook(app: *mut AppData) -> Option<gtk4::Notebook> {
    if app.is_null() {
        return None;
    }
    // SAFETY: as slot(); the notebook is NULL or a live GtkNotebook
    unsafe {
        let nb = (*app).notebook.ptr();
        (!nb.is_null()).then(|| from_glib_none(nb.cast::<gtk::GtkNotebook>()))
    }
}

/// The notebook holding page (the preview notebook, an editor notebook or a
/// terminal pane), or None when it is out of every notebook
fn page_notebook(page: &gtk4::Widget) -> Option<gtk4::Notebook> {
    let nb = page.parent()?.ancestor(gtk4::Notebook::static_type())?.downcast::<gtk4::Notebook>().ok()?;
    nb.page_num(page).is_some().then_some(nb)
}

/// Whether nb is app's preview notebook
fn is_preview(app: App, nb: &gtk4::Notebook) -> bool {
    app_notebook(app.as_raw()).as_ref() == Some(nb)
}

/// The state of a Debug page
fn page_tab(page: Option<&gtk4::Widget>) -> Option<Rc<DebugTab>> {
    // SAFETY: only this module sets this key, always to an Rc<DebugTab>
    unsafe { page?.data::<Rc<DebugTab>>(TAB_KEY).map(|t| t.as_ref().clone()) }
}

/// The Debug tab of the current workspace
fn tab_of(app: App) -> Option<Rc<DebugTab>> {
    page_tab(slot(app, Slot::Page).as_ref())
}

/// The Debug tab the session writes to: the one of the workspace it was
/// started from, set aside with it while another workspace is shown
fn session_tab(app: App) -> Option<Rc<DebugTab>> {
    page_tab(slot(app, Slot::Session).as_ref())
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
    tr_static_cstr(msgid)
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
fn var_children(item: &glib::Object) -> Option<gio::ListModel> {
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
                fetch(reference, &c);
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
fn insert_page(app: App, t: &DebugTab) {
    let (Some(nb), Some(page)) = (app_notebook(app.as_raw()), t.page()) else { return };
    nb.append_page(&page, Some(&t.label));
    nb.set_tab_reorderable(&page, true);
    nb.set_tab_detachable(&page, true);
    set_slot(app, Slot::Page, Some(&page));
}

unsafe extern "C" fn on_menu_close(_child: *mut Widget, data: *mut c_void) {
    debug_tab_close(data.cast());
}

fn ensure_tab(app: App) -> Option<Rc<DebugTab>> {
    let t = tab_of(app);
    if t.is_some() || app_notebook(app.as_raw()).is_none() {
        return t;
    }
    if has_parked(app.as_raw()) {
        // The session's tab closed: back as it was (console, call stack)
        let page = take_parked(app.as_raw());
        let t = page_tab(page.as_ref());
        if let Some(t) = &t {
            insert_page(app, t);
        }
        drop(page); // the parked reference
        if t.is_some() {
            return t;
        }
    }
    ensure_css();
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    page.add_css_class("debug-tab");
    page.set_hexpand(true);
    page.set_vexpand(true);

    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    bar.add_css_class("debug-header");
    let status = gtk4::Label::new(None);
    status.set_xalign(0.0);
    status.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    status.set_hexpand(true);
    bar.append(&status);
    let mut buttons = Vec::with_capacity(N_ACTIONS);
    for (a, icon, tip) in [
        (DEBUG_ACT_CONTINUE, c"media-playback-start", tr_static_cstr("Start or Continue (F5)")),
        (DEBUG_ACT_PAUSE, c"media-playback-pause", tr_static_cstr("Pause (F6)")),
        (DEBUG_ACT_STEP_OVER, c"go-next", tr_static_cstr("Step Over (F10)")),
        (DEBUG_ACT_STEP_INTO, c"pan-down", tr_static_cstr("Step Into (F11)")),
        (DEBUG_ACT_STEP_OUT, c"pan-up", tr_static_cstr("Step Out (Shift+F11)")),
        (DEBUG_ACT_RESTART, c"view-refresh", tr_static_cstr("Restart (Ctrl+Shift+F5)")),
        (DEBUG_ACT_STOP, c"process-stop", tr_static_cstr("Stop (Shift+F5)")),
    ] {
        let b = icon_button(icon, Some(tip));
        b.connect_clicked(move |_| {
            if let Some(act) = actions().act {
                act(a);
            }
        });
        bar.append(&b);
        buttons.push(b.upcast::<gtk4::Widget>());
    }
    let close = icon_button(c"window-close", Some(tr_static_cstr("Close Debug")));
    close.connect_clicked(move |_| debug_tab_close(app.as_raw()));
    bar.append(&close);
    page.append(&bar);
    let config = debug_config_view_new(app.as_raw());
    page.append(&config);

    // Left: call stack over variables; right: the console
    let frames = gtk4::StringList::new(&[]);
    let frame_sel = gtk4::SingleSelection::new(Some(frames.clone()));
    frame_sel.set_autoselect(false);
    let frame_list = gtk4::ListView::new(Some(frame_sel.clone()), Some(frame_factory()));

    let root = gio::ListStore::new::<DebugVar>();
    let vars = gtk4::TreeListModel::new(root, false, false, var_children);
    let vsel = gtk4::SingleSelection::new(Some(vars.clone()));
    vsel.set_autoselect(false);
    vsel.set_can_unselect(true);
    let var_list = gtk4::ListView::new(Some(vsel.clone()), Some(var_factory()));
    // The global mode's keys (j / k, gt / gT, Ctrl+W w...) in both lists
    focus_route::attach_list(app.as_raw(), &frame_list, &frame_sel);
    focus_route::attach_list(app.as_raw(), &var_list, &vsel);

    let left = gtk4::Paned::new(gtk4::Orientation::Vertical);
    use_thin_handle(&left);
    left.set_start_child(Some(&titled(tr_cstr("Call Stack"), &scrolled(&frame_list))));
    left.set_end_child(Some(&titled(tr_cstr("Variables"), &scrolled(&var_list))));
    left.set_shrink_start_child(false);
    left.set_shrink_end_child(false);
    left.set_position(140);

    let console_view = gtk4::TextView::new();
    console_view.set_editable(false);
    console_view.set_cursor_visible(false);
    console_view.set_wrap_mode(gtk4::WrapMode::WordChar);
    view_text_padding(&console_view);
    view_monospace(&console_view, true);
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
    use_thin_handle(&paned);
    paned.set_vexpand(true);
    paned.set_start_child(Some(&left));
    paned.set_end_child(Some(&titled(tr_cstr("Console"), &right)));
    paned.set_shrink_start_child(false);
    paned.set_shrink_end_child(false);
    paned.set_position(320);
    page.append(&paned);

    let label: gtk4::Widget = icon_label(c"media-playback-start", Some(tr_static_cstr("Debug"))).upcast();
    let t = Rc::new(DebugTab { page: page.upcast_ref::<gtk4::Widget>().downgrade(), label: label.clone(), status, config, buttons, frames,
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
        select(pos);
    }));
    entry.connect_activate(move |entry| {
        let text = entry.text();
        let Some(evaluate) = actions().evaluate else { return };
        if text.is_empty() {
            return;
        }
        debug_tab_append(app.as_raw(), format!("> {text}\n").as_bytes(), DEBUG_OUT_INFO);
        evaluate(&text);
        entry.set_text("");
    });
    // SAFETY: as page_tab(); the page owns its state and drops it with itself
    unsafe { page.set_data(TAB_KEY, t.clone()) };
    // AppData's pointers to the page cleared when it goes
    page.connect_destroy(move |page| forget_page(app.as_raw(), page.upcast_ref()));

    let mclick = gtk4::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    mclick.connect_released(move |_, _, _, _| debug_tab_close(app.as_raw()));
    label.add_controller(mclick);
    let rclick = gtk4::GestureClick::new();
    rclick.set_button(gdk::BUTTON_SECONDARY);
    rclick.connect_pressed(glib::clone!(#[weak] page, move |g, _, _, _| {
        g.set_state(gtk4::EventSequenceState::Claimed);
        let Some(label) = g.widget() else { return };
        // The tab menu, as for an editor tab: move, close
        // SAFETY: the page and its label, alive while the label's gesture is
        unsafe {
            editor_page_show_context_menu(app.as_raw(), page.upcast_ref::<gtk4::Widget>().as_ptr(), label.as_ptr(),
                                          Some(on_menu_close), app.as_raw().cast())
        };
    }));
    label.add_controller(rclick);
    page_set_movable(page.upcast_ref()); // tab drops move it to an editor pane or a terminal pane
    // SAFETY: a live page; a static string
    unsafe { editor_page_set_layout_key(page.upcast_ref::<gtk4::Widget>().as_ptr(), c"debug".as_ptr()) };
    insert_page(app, &t);
    tab_set_state(&t, DEBUG_STATE_IDLE, None);
    Some(t)
}

/// Show the tab of the current workspace (made when missing), in front when
/// front; the session writes to it from then on (`app` NULL or the
/// application's data)
pub fn debug_tab_show(app: *mut AppData, front: bool) {
    if app.is_null() {
        return;
    }
    let Some(t) = ensure_tab(app_static(app)) else { return };
    let old = session_tab(app_static(app));
    if !old.as_ref().is_some_and(|o| Rc::ptr_eq(o, &t)) {
        // The session moves to this workspace's tab: the other one rests
        if let Some(old) = &old {
            tab_set_state(old, DEBUG_STATE_IDLE, None);
        }
        set_slot(app_static(app), Slot::Session, t.page().as_ref());
        drop(take_parked(app)); // the old one, closed, goes
    }
    debug_config_view_refresh(&t.config);
    if !front {
        return;
    }
    let Some(page) = t.page() else { return };
    let Some(nb) = page_notebook(&page) else { return };
    let Some(n) = nb.page_num(&page) else { return };
    nb.set_current_page(Some(n));
    // The keys of the global mode work there at once: the call stack once
    // it has frames, the console before
    if t.frames.n_items() > 0 {
        focus_route::focus_page(app, &page);
    } else {
        t.console_view.grab_focus();
    }
}

/// The state, and the text after it ("main.c:12, breakpoint")
pub fn debug_tab_set_state(app: *mut AppData, state: c_int, text: Option<&[u8]>) {
    if app.is_null() {
        return;
    }
    if let Some(t) = session_tab(app_static(app)) {
        tab_set_state(&t, state, text);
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
pub fn debug_tab_clear(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let Some(t) = session_tab(app_static(app)) else { return };
    t.console.set_text("");
    debug_tab_set_frames(app, &[], 0);
    debug_tab_set_scopes(app, None);
}

/// Text at the end of the console (made valid UTF-8), coloured by kind
pub fn debug_tab_append(app: *mut AppData, text: &[u8], kind: c_int) {
    if app.is_null() {
        return;
    }
    let Some(t) = session_tab(app_static(app)) else { return };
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

/// The call stack ("name  file:line" each; empty: none), selected
pub fn debug_tab_set_frames(app: *mut AppData, frames: &[&str], selected: c_uint) {
    if app.is_null() {
        return;
    }
    let Some(t) = session_tab(app_static(app)) else { return };
    t.selecting.set(true);
    t.frames.splice(0, t.frames.n_items(), frames);
    if !frames.is_empty() {
        t.frame_sel.set_selected(selected);
    }
    t.selecting.set(false);
}

/// The scopes of the selected frame (DebugVar items; None: none)
pub fn debug_tab_set_scopes(app: *mut AppData, scopes: Option<&gio::ListStore>) {
    if app.is_null() {
        return;
    }
    let Some(t) = session_tab(app_static(app)) else { return };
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
pub fn debug_tab_has_focus(app: *mut AppData) -> bool {
    if app.is_null() {
        return false;
    }
    let Some(page) = tab_of(app_static(app)).and_then(|t| t.page()) else { return false };
    let Some(window) = page.root() else { return false };
    window.focus().is_some_and(|f| f == page || f.is_ancestor(&page))
}

/// Close the tab (Ctrl+W or its cross); the session's tab is kept aside,
/// still written to, and debug_tab_show() brings it back as it was
pub fn debug_tab_close(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let Some(page) = tab_of(app_static(app)).and_then(|t| t.page()) else { return };
    let Some(nb) = page_notebook(&page) else { return };
    // The session's tab is kept aside, still written to, until reopened
    if slot(app_static(app), Slot::Session).as_ref() == Some(&page) {
        park(app_static(app), page.clone());
    }
    set_slot(app_static(app), Slot::Page, None);
    if is_preview(app_static(app), &nb) {
        nb.remove_page(nb.page_num(&page)); // frees the tab unless kept aside
    } else {
        // SAFETY: app is the application's data
        unsafe { remove_page(app, &page) }; // an editor notebook left empty goes
    }
}

/// Close the tab when it is the one shown (Ctrl+W); false otherwise
pub fn debug_tab_close_shown(app: *mut AppData) -> bool {
    if app.is_null() {
        return false;
    }
    let Some(page) = tab_of(app_static(app)).and_then(|t| t.page()) else { return false };
    let Some(nb) = page_notebook(&page) else { return false };
    let n = nb.page_num(&page);
    if n.is_none() || nb.current_page() != n || !page.is_mapped() {
        return false;
    }
    debug_tab_close(app);
    true
}

/// The session's tab back in the current workspace when it was closed (not
/// in front); nothing otherwise
pub fn debug_tab_reopen_closed(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    if has_parked(app) && tab_of(app_static(app)).is_none() {
        ensure_tab(app_static(app));
    }
}

/// The tab, opened empty where it goes when closed, not shown nor focused
/// (saved layouts open it); None without a preview
pub fn debug_tab_open(app: *mut AppData) -> Option<gtk4::Widget> {
    if app.is_null() {
        return None;
    }
    ensure_tab(app_static(app)).and_then(|t| t.page())
}

/// The page of the workspace left, an owned ref (or None): taken out of the
/// preview notebook with its tab; in the editor panel or a terminal pane, it
/// already left with them (editor_detach_tabs())
fn detach_page(app: App) -> Option<gtk4::Widget> {
    let w = slot(app, Slot::Page)?;
    page_tab(Some(&w))?;
    app_notebook(app.as_raw())?;
    if let Some(root) = w.root() {
        if root.focus().is_some_and(|f| f.is_ancestor(&w)) {
            root.set_focus(None::<&gtk4::Widget>);
        }
    }
    set_slot(app, Slot::Page, None);
    if let Some(nb) = page_notebook(&w).filter(|nb| is_preview(app, nb)) {
        nb.remove_page(nb.page_num(&w));
    }
    Some(w)
}

/// Each workspace has its own Debug tab: set aside in ws when ws is hidden
/// (`app` and `ws` NULL or the application's data and one of its workspaces)
pub fn debug_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() {
        return;
    }
    // SAFETY: NULL or a workspace of the application, on the GTK thread
    let Some(layout) = (unsafe { ws.as_ref() }) else { return };
    let Some(page) = detach_page(app_static(app)) else { return };
    drop(ws_take(layout));
    // SAFETY: ws is one of the application's workspaces; it keeps the reference
    unsafe { (*ws).debug_page.set(Some(page)) };
}

/// Put back when ws is shown (as debug_tab_workspace_hidden())
pub fn debug_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() {
        return;
    }
    // SAFETY: NULL or a workspace of the application, on the GTK thread
    let Some(layout) = (unsafe { ws.as_ref() }) else { return };
    let Some(w) = ws_take(layout) else { return }; // the workspace's reference
    let fits = app_notebook(app).is_some() && slot(app_static(app), Slot::Page).is_none();
    if let Some(t) = page_tab(Some(&w)).filter(|_| fits) {
        if page_notebook(&w).is_some() {
            set_slot(app_static(app), Slot::Page, Some(&w)); // back with the editor panel or the terminal panes
        } else {
            insert_page(app_static(app), &t);
        }
    }
}

/// Dropped with ws (as debug_tab_workspace_hidden())
pub fn debug_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() {
        return;
    }
    // SAFETY: NULL or a workspace of the application, on the GTK thread
    let Some(layout) = (unsafe { ws.as_ref() }) else { return };
    // SAFETY: app is the application's data
    let current = unsafe {
        let a = &*app;
        a.current_ws.get() >= 0 && a.current_ws.get() < a.num_workspaces.get() && std::ptr::eq(ws, &a.workspaces[a.current_ws.get() as usize])
    };
    if current {
        if let Some(w) = detach_page(app_static(app)) {
            if page_notebook(&w).is_some() {
                // SAFETY: app is the application's data
                unsafe { remove_page(app, &w) }; // still in the editor panel shown
            }
        }
    }
    drop(ws_take(layout));
}
