//! focus_route: the area of the focus (explorer, preview, page, editor
//! tab, terminal), the tab of a page, tab steps over hidden pages, the
//! widget a page focuses, the panes given the focus back when a page
//! closes, the history held, Escape back from the Preview page, panel
//! actions as events, and the keys of a list page and of its filter field
//! (their controllers called as GTK would). Needs a display: skipped
//! without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_events::*;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::widgets::focus_route::*;
use std::cell::Cell;
use std::ffi::{c_int, c_uint, c_void};
use std::mem::MaybeUninit;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "focus_route",
    display: true,
    cases: &[
        ("get", get),
        ("step_tab", step_tab),
        ("focus_page", focus_page),
        ("return", return_case),
        ("preview_back", preview_back),
        ("panel_action", panel_action),
        ("list_keys", list_keys),
        ("vim_prefix", vim_prefix),
    ],
    ..Suite::BASE
};

// NavAction, NavPrefix (nav_keys.rs)
const NAV_DOWN: c_int = 3;
use lookin::explorer::nav_keys::{NAV_PANEL_NEXT, NAV_PANEL_PREV, NAV_PREFIX_NONE, NAV_TAB_CLOSE,
                                 NAV_TAB_NEXT};
const NAV_PREFIX_G: c_int = 1;
/// GTK_INVALID_LIST_POSITION (gtktypes.h)
const GTK_INVALID_LIST_POSITION: c_uint = u32::MAX;

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
    explorer: *mut GtkWidget,
    preview_nb: *mut GtkWidget,
    list_page: *mut GtkWidget,
    list: *mut GtkWidget,
    filter: *mut GtkWidget,
    sel: *mut g::GtkSingleSelection,
    #[allow(dead_code)]
    marked_page: *mut GtkWidget,
    marked: *mut GtkWidget,
    #[allow(dead_code)]
    hidden_page: *mut GtkWidget,
    editor_nb: *mut GtkWidget,
    /// two zeroed EditorTabs (the C test's EditorTab tabs[2])
    tabs: *mut EditorTab,
    terms: *mut GtkWidget,
    term: *mut GtkWidget,
}

thread_local! {
    static EMITTED: [Cell<i32>; 3] = const { [Cell::new(0), Cell::new(0), Cell::new(0)] };
}

fn emitted(i: usize) -> i32 {
    EMITTED.with(|e| e[i].get())
}

unsafe extern "C" fn on_next(_app: *mut AppData) {
    EMITTED.with(|e| e[0].set(e[0].get() + 1));
}

unsafe extern "C" fn on_prev(_app: *mut AppData) {
    EMITTED.with(|e| e[1].set(e[1].get() + 1));
}

unsafe extern "C" fn on_close(_app: *mut AppData) {
    EMITTED.with(|e| e[2].set(e[2].get() + 1));
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        // SAFETY: GTK initialized
        if unsafe { gffi::g_main_context_iteration(null_mut(), 0) } == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

unsafe extern "C" fn setup_row(_f: *mut g::GtkSignalListItemFactory, item: *mut g::GtkListItem, _data: gffi::gpointer) {
    // SAFETY: the item being set up
    unsafe { g::gtk_list_item_set_child(item, g::gtk_label_new(c"row".as_ptr())) };
}

fn new_list(n: i32, out: Option<&mut *mut g::GtkSingleSelection>) -> *mut GtkWidget {
    // SAFETY: GTK initialized; setup_row has setup's signature
    unsafe {
        let rows = g::gtk_string_list_new(std::ptr::null());
        for _ in 0..n {
            g::gtk_string_list_append(rows, c"row".as_ptr());
        }
        let sel = g::gtk_single_selection_new(rows.cast());
        g::gtk_single_selection_set_autoselect(sel, 0);
        g::gtk_single_selection_set_can_unselect(sel, 1);
        g::gtk_single_selection_set_selected(sel, GTK_INVALID_LIST_POSITION);
        let f = g::gtk_signal_list_item_factory_new();
        let setup: unsafe extern "C" fn(*mut g::GtkSignalListItemFactory, *mut g::GtkListItem, gffi::gpointer) = setup_row;
        gobject::g_signal_connect_data(f.cast(), c"setup".as_ptr(), Some(std::mem::transmute::<*const (), unsafe extern "C" fn()>(setup as *const ())), null_mut(), None, 0);
        if let Some(o) = out {
            *o = sel;
        }
        g::gtk_list_view_new(sel.cast(), f)
    }
}

/// A widget of the world, borrowed (NULL: None)
unsafe fn borrow(w: *mut GtkWidget) -> Option<glib::translate::Borrowed<gtk4::Widget>> {
    (!w.is_null()).then(|| glib::translate::from_glib_borrow(w))
}

unsafe extern "C" fn on_focus_widget(_win: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: gffi::gpointer) {
    focus_changed(data.cast());
}

fn on_focus_widget_ptr() -> *const () {
    let f: unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, gffi::gpointer) = on_focus_widget;
    f as *const ()
}

fn world() -> Box<World> {
    EMITTED.with(|e| e.iter().for_each(|c| c.set(0)));
    // SAFETY: a zeroed AppData (leaked as in the C test) and EditorTabs,
    // set up as the C test does
    unsafe {
        let app = crate::support::app::app_new();
        app_events_subscribe(app, APP_EVENT_FOCUS_NEXT_PANEL, Some(on_next));
        app_events_subscribe(app, APP_EVENT_FOCUS_PREV_PANEL, Some(on_prev));
        app_events_subscribe(app, APP_EVENT_CLOSE_TAB, Some(on_close));
        let row = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);

        let explorer = new_list(5, None);
        (*app).tree_view.set_ptr(explorer);
        g::gtk_box_append(row.cast(), explorer);

        let preview_nb = g::gtk_notebook_new();
        (*app).notebook.set_ptr(preview_nb);
        let preview = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        (*app).text_view.set_ptr(g::gtk_text_view_new());
        mark_nav(&*borrow((*app).text_view.ptr()).unwrap());
        g::gtk_box_append(preview.cast(), (*app).text_view.ptr());
        g::gtk_notebook_append_page(preview_nb.cast(), preview, null_mut());
        let list_page = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        let filter = g::gtk_entry_new();
        g::gtk_box_append(list_page.cast(), filter);
        let mut sel = null_mut();
        let list = new_list(100, Some(&mut sel));
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), list);
        g::gtk_widget_set_size_request(scroll, 200, 200);
        g::gtk_box_append(list_page.cast(), scroll);
        attach_list(app, &*borrow(list).unwrap(), &glib::translate::from_glib_none(sel));
        list_search(app, &*borrow(list).unwrap(), borrow(filter).as_deref());
        g::gtk_notebook_append_page(preview_nb.cast(), list_page, null_mut());
        let hidden_page = g::gtk_button_new();
        g::gtk_notebook_append_page(preview_nb.cast(), hidden_page, null_mut());
        g::gtk_widget_set_visible(hidden_page, 0);
        let marked_page = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append(marked_page.cast(), g::gtk_button_new_with_label(c"first".as_ptr()));
        let marked = g::gtk_entry_new();
        mark_focus(&*borrow(marked).unwrap());
        g::gtk_box_append(marked_page.cast(), marked);
        g::gtk_notebook_append_page(preview_nb.cast(), marked_page, null_mut());
        focus_route_attach_notebook(app, preview_nb);
        g::gtk_box_append(row.cast(), preview_nb);

        let editor_nb = g::gtk_notebook_new();
        g::gtk_notebook_set_group_name(editor_nb.cast(), c"editor-tabs".as_ptr());
        let tabs = Box::into_raw(Box::new([EditorTab::default(), EditorTab::default()])).cast::<EditorTab>();
        for i in 0..2 {
            let t = tabs.add(i);
            (*t).container.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
            (*t).view.set_ptr(g::gtk_text_view_new());
            g::gtk_box_append((*t).container.ptr().cast(), (*t).view.ptr());
            g::gtk_notebook_append_page(editor_nb.cast(), (*t).container.ptr(), null_mut());
            (*app).editors = gffi::g_list_append((*app).editors.cast(), t.cast()).cast();
        }
        g::gtk_box_append(row.cast(), editor_nb);

        let terms = g::gtk_notebook_new();
        g::gtk_notebook_set_group_name(terms.cast(), c"term-tabs".as_ptr());
        let term = g::gtk_entry_new();
        mark_nav(&*borrow(term).unwrap());
        g::gtk_notebook_append_page(terms.cast(), term, null_mut());
        g::gtk_box_append(row.cast(), terms);

        let win = display::window(row);
        (*app).window.set_ptr(win.cast());
        gobject::g_signal_connect_data(
            win.cast(),
            c"notify::focus-widget".as_ptr(),
            Some(std::mem::transmute::<*const (), unsafe extern "C" fn()>(on_focus_widget_ptr())),
            app.cast(),
            None,
            0,
        );
        spin(50);
        Box::new(World {
            app,
            win,
            explorer,
            preview_nb,
            list_page,
            list,
            filter,
            sel,
            marked_page,
            marked,
            hidden_page,
            editor_nb,
            tabs,
            terms,
            term,
        })
    }
}

fn world_free(w: Box<World>) {
    // SAFETY: the world's window and AppData
    unsafe {
        gobject::g_signal_handlers_disconnect_matched(
            w.win.cast(),
            gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA,
            0,
            0,
            null_mut(),
            on_focus_widget_ptr() as *mut c_void,
            w.app.cast(),
        );
        // The program's window outlives its idles; this one does not
        (*w.app).window.clear();
        g::gtk_window_destroy(w.win.cast());
    }
    spin(30);
    // SAFETY: the list of the world's tabs
    unsafe { gffi::g_list_free((*w.app).editors.cast()) };
    // app (and the tabs) leaked: an idle of the module may still name it
}

fn tab(w: &World, i: usize) -> *mut EditorTab {
    // SAFETY: one of the two tabs
    unsafe { w.tabs.add(i) }
}

fn view(w: &World, i: usize) -> *mut GtkWidget {
    // SAFETY: one of the two tabs
    unsafe { (*tab(w, i)).view.ptr() }
}

fn container(w: &World, i: usize) -> *mut GtkWidget {
    // SAFETY: one of the two tabs
    unsafe { (*tab(w, i)).container.ptr() }
}

fn text_view(w: &World) -> *mut GtkWidget {
    // SAFETY: the world's AppData
    unsafe { (*w.app).text_view.ptr() }
}

fn info_of(app: *mut AppData) -> FocusInfo {
    let mut info = MaybeUninit::<FocusInfo>::uninit();
    // SAFETY: NULL or the world's AppData; focus_route_get fills info
    unsafe {
        focus_route_get(app, info.as_mut_ptr());
        info.assume_init()
    }
}

fn grab(wid: *mut GtkWidget) {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_grab_focus(wid) };
}

fn has_focus(wid: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_focus(wid) != 0 }
}

fn focus_in(w: &World, wid: *mut GtkWidget) -> bool {
    // SAFETY: the world's window, a live widget
    unsafe {
        let f = g::gtk_window_get_focus(w.win.cast());
        f == wid || (!f.is_null() && g::gtk_widget_is_ancestor(f, wid) != 0)
    }
}

fn get() {
    if no_display() {
        return;
    }
    let w = world();
    let info = info_of(null_mut());
    assert_eq!(info.area, FOCUS_AREA_NONE);

    grab(w.explorer);
    assert_eq!(info_of(w.app).area, FOCUS_AREA_EXPLORER);

    grab(text_view(&w));
    let info = info_of(w.app);
    assert_eq!(info.area, FOCUS_AREA_PREVIEW);
    assert!(info.nav_keys != 0);
    assert!(info.notebook == w.preview_nb.cast());

    grab(view(&w, 1));
    let info = info_of(w.app);
    assert_eq!(info.area, FOCUS_AREA_EDITOR);
    assert!(info.tab == tab(&w, 1));
    assert!(info.page == container(&w, 1));
    assert!(info.nav_keys == 0);
    // SAFETY: the world's AppData and pages
    unsafe {
        assert!(lookin::widgets::focus_route::page_tab(w.app, &borrow(container(&w, 0)).unwrap()) == tab(&w, 0));
        assert!(lookin::widgets::focus_route::page_tab(w.app, &borrow(w.list_page).unwrap()).is_null());
    }

    // A terminal page: none of the areas, its mark dropped
    grab(w.term);
    let info = info_of(w.app);
    assert_eq!(info.area, FOCUS_AREA_NONE);
    assert!(info.nav_keys == 0);
    world_free(w);
}

fn step(w: &World, nb: *mut GtkWidget, step: c_int, focus: bool) -> bool {
    // SAFETY: the world's AppData, NULL or a notebook
    unsafe { focus_route_step_tab(w.app, nb.cast(), step, focus as gffi::gboolean) != 0 }
}

fn current(nb: *mut GtkWidget) -> c_int {
    // SAFETY: a live notebook
    unsafe { g::gtk_notebook_get_current_page(nb.cast()) }
}

fn set_current(nb: *mut GtkWidget, n: c_int) {
    // SAFETY: a live notebook
    unsafe { g::gtk_notebook_set_current_page(nb.cast(), n) };
}

fn step_tab() {
    if no_display() {
        return;
    }
    let w = world();
    let nb = w.preview_nb;
    set_current(nb, 1);
    // Page 2 is hidden: 1 -> 3
    assert!(step(&w, nb, 1, true));
    assert_eq!(current(nb), 3);
    spin(20);
    // The page's marked widget took the focus
    assert!(has_focus(w.marked) || focus_in(&w, w.marked));
    // Wraps around: 3 -> 0
    assert!(step(&w, nb, 1, false));
    assert_eq!(current(nb), 0);
    assert!(step(&w, nb, -1, false));
    assert_eq!(current(nb), 3);
    assert!(!step(&w, w.terms, 1, true));
    assert!(!step(&w, null_mut(), 1, true));
    world_free(w);
}

fn focus_page_of(w: &World, page: *mut GtkWidget) {
    // SAFETY: the world's AppData, a page
    unsafe { focus_route_focus_page(w.app, page) };
}

fn focus_page() {
    if no_display() {
        return;
    }
    let w = world();
    focus_page_of(&w, container(&w, 0));
    assert!(has_focus(view(&w, 0)));
    set_current(w.preview_nb, 0);
    // SAFETY: the preview notebook
    focus_page_of(&w, unsafe { g::gtk_notebook_get_nth_page(w.preview_nb.cast(), 0) });
    assert!(has_focus(text_view(&w)));
    // A list page: its list (not the filter field above it)
    set_current(w.preview_nb, 1);
    spin(20);
    // SAFETY: the list's model
    unsafe { g::gtk_single_selection_set_selected(w.sel, 3) };
    focus_page_of(&w, w.list_page);
    assert!(focus_in(&w, w.list));
    world_free(w);
}

fn hold(w: &World, on: bool) {
    // SAFETY: the world's AppData
    unsafe { focus_route_hold_history(w.app, on as gffi::gboolean) };
}

fn return_target(w: &World, page: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: the world's AppData, a page
    unsafe { focus_route_return_target(w.app, page) }
}

fn return_case() {
    if no_display() {
        return;
    }
    let w = world();
    // (The window may have put its first focus there already: no change)
    grab(text_view(&w));
    spin(10);
    grab(w.explorer);
    spin(10);
    grab(view(&w, 0));
    spin(10);
    // The pane before the tab: the explorer
    let target = return_target(&w, container(&w, 0));
    assert!(target == w.explorer);
    assert!(return_target(&w, container(&w, 1)).is_null()); // not focused there
    // SAFETY: the world's notebook and AppData
    unsafe {
        g::gtk_notebook_remove_page(w.editor_nb.cast(), 0);
        (*w.app).editors = gffi::g_list_remove((*w.app).editors.cast(), tab(&w, 0) as gffi::gconstpointer).cast();
        focus_route_return(w.app, target, null_mut());
    }
    assert!(focus_in(&w, w.explorer)); // a row of the list, or the list

    // Held (calls nest): the preview focused is not recorded; the pane
    // before the tab is then still the explorer
    hold(&w, true);
    hold(&w, true);
    hold(&w, false);
    grab(text_view(&w));
    spin(10);
    hold(&w, false);
    hold(&w, false); // never below 0:
    hold(&w, true); // held again
    grab(w.term); // not recorded
    spin(10);
    hold(&w, false);
    grab(view(&w, 1));
    spin(10);
    let t2 = return_target(&w, container(&w, 1));
    assert!(t2 == w.explorer);
    // SAFETY: the reference the call gave
    unsafe { gobject::g_object_unref(t2.cast()) };
    grab(w.explorer);
    spin(10);
    assert!(return_target(&w, container(&w, 1)).is_null()); // the focus left
    world_free(w);
}

fn back(w: &World) -> bool {
    // SAFETY: the world's AppData
    unsafe { focus_route_preview_back(w.app) != 0 }
}

fn preview_from(w: &World, from: *mut GtkWidget) {
    // SAFETY: the world's AppData, a live widget
    unsafe { lookin::widgets::focus_route::preview_from(w.app, borrow(from).as_deref()) };
}

fn preview_back() {
    if no_display() {
        return;
    }
    let w = world();
    assert!(!back(&w));
    grab(view(&w, 1));
    spin(10);
    preview_from(&w, view(&w, 1));
    spin(10);
    assert!(has_focus(text_view(&w)));
    assert!(back(&w));
    assert!(has_focus(view(&w, 1)));
    assert!(!back(&w)); // once
    // The focus left the preview: no way back
    preview_from(&w, w.explorer);
    spin(10);
    grab(view(&w, 1));
    spin(10);
    assert!(!back(&w));
    world_free(w);
}

fn panel_action() {
    if no_display() {
        return;
    }
    let w = world();
    // SAFETY: the world's AppData, NULL, a live view
    unsafe {
        lookin::widgets::focus_route::panel_action(w.app, None, NAV_PANEL_NEXT);
        lookin::widgets::focus_route::panel_action(w.app, None, NAV_PANEL_PREV);
        lookin::widgets::focus_route::panel_action(w.app, None, NAV_TAB_CLOSE);
        lookin::widgets::focus_route::panel_action(w.app, None, NAV_DOWN);
        lookin::widgets::focus_route::panel_action(null_mut(), None, NAV_PANEL_NEXT);
        assert_eq!(emitted(0), 1);
        assert_eq!(emitted(1), 1);
        assert_eq!(emitted(2), 1);
        set_current(w.editor_nb, 0);
        lookin::widgets::focus_route::panel_action(w.app, borrow(view(&w, 0)).as_deref(), NAV_TAB_NEXT);
    }
    assert_eq!(current(w.editor_nb), 1);
    world_free(w);
}

/// key-pressed of the key controller of widget in phase, as GTK sends it
fn press(widget: *mut GtkWidget, phase: g::GtkPropagationPhase, keyval: c_int, state: c_uint) -> bool {
    let mut handled: gffi::gboolean = 0;
    // SAFETY: the widget's controllers (kept by it); key-pressed (guint,
    // guint, GdkModifierType) returns a gboolean
    unsafe {
        let ctrls = g::gtk_widget_observe_controllers(widget);
        for i in 0..gio::g_list_model_get_n_items(ctrls) {
            let c = gio::g_list_model_get_item(ctrls, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0
                && g::gtk_event_controller_get_propagation_phase(c.cast()) == phase
            {
                gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, state, &mut handled as *mut gffi::gboolean);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(ctrls.cast());
    }
    handled != 0
}

fn selected(w: &World) -> c_uint {
    // SAFETY: the list's model
    unsafe { g::gtk_single_selection_get_selected(w.sel) }
}

const CAPTURE: g::GtkPropagationPhase = g::GTK_PHASE_CAPTURE;

fn list_keys() {
    if no_display() {
        return;
    }
    let w = world();
    set_current(w.preview_nb, 1);
    spin(30);
    // SAFETY: the world's AppData
    unsafe { (*w.app).default_editor_mode.set(0) }; // Notepad
    assert!(press(w.list, CAPTURE, gdk::GDK_KEY_Down, 0));
    assert_eq!(selected(&w), 0); // none: the first
    press(w.list, CAPTURE, gdk::GDK_KEY_Down, 0);
    press(w.list, CAPTURE, gdk::GDK_KEY_Down, 0);
    assert_eq!(selected(&w), 2);
    press(w.list, CAPTURE, gdk::GDK_KEY_Up, 0);
    assert_eq!(selected(&w), 1);
    press(w.list, CAPTURE, gdk::GDK_KEY_End, gdk::GDK_CONTROL_MASK);
    assert_eq!(selected(&w), 99);
    press(w.list, CAPTURE, gdk::GDK_KEY_Home, gdk::GDK_CONTROL_MASK);
    assert_eq!(selected(&w), 0);
    // Page Down: the rows shown less one
    // SAFETY: the list's adjustment
    let rows = unsafe {
        let adj = g::gtk_scrollable_get_vadjustment(w.list.cast());
        (g::gtk_adjustment_get_page_size(adj) * 100.0 / g::gtk_adjustment_get_upper(adj)) as c_uint
    };
    press(w.list, CAPTURE, gdk::GDK_KEY_Page_Down, 0);
    assert_eq!(selected(&w), if rows > 1 { rows - 1 } else { 1 });
    // Enter is the list's
    assert!(!press(w.list, CAPTURE, gdk::GDK_KEY_Return, 0));
    // F6: the next panel
    press(w.list, CAPTURE, gdk::GDK_KEY_F6, 0);
    assert_eq!(emitted(0), 1);
    // Ctrl+F: the filter field, its text selected
    // SAFETY: the filter entry
    unsafe { g::gtk_editable_set_text(w.filter.cast(), c"ab".as_ptr()) };
    press(w.list, CAPTURE, gdk::GDK_KEY_f, gdk::GDK_CONTROL_MASK);
    assert!(focus_in(&w, w.filter));
    // Escape empties the field, then goes back to the list
    assert!(press(w.filter, CAPTURE, gdk::GDK_KEY_Escape, 0));
    // SAFETY: the filter entry
    assert_eq!(unsafe { borrowed(g::gtk_editable_get_text(w.filter.cast())) }, Some(""));
    assert!(focus_in(&w, w.filter));
    press(w.filter, CAPTURE, gdk::GDK_KEY_Escape, 0);
    assert!(focus_in(&w, w.list));
    // Down from the field: the list, on its first row when none is selected
    // SAFETY: the list's model
    unsafe { g::gtk_single_selection_set_selected(w.sel, GTK_INVALID_LIST_POSITION) };
    grab(w.filter);
    assert!(press(w.filter, CAPTURE, gdk::GDK_KEY_Down, 0));
    assert_eq!(selected(&w), 0);
    assert!(!press(w.filter, CAPTURE, gdk::GDK_KEY_a, 0));
    world_free(w);
}

fn nav_prefix(w: &World) -> c_int {
    // SAFETY: the world's AppData
    unsafe { (*w.app).nav_prefix.get() }
}

fn vim_prefix() {
    if no_display() {
        return;
    }
    let w = world();
    set_current(w.preview_nb, 1);
    spin(30);
    // SAFETY: the world's AppData
    unsafe { (*w.app).default_editor_mode.set(1) }; // Vim
    grab(w.list);
    spin(10);
    press(w.list, CAPTURE, gdk::GDK_KEY_G, gdk::GDK_SHIFT_MASK);
    assert_eq!(selected(&w), 99);
    assert!(press(w.list, CAPTURE, gdk::GDK_KEY_g, 0));
    assert_eq!(nav_prefix(&w), NAV_PREFIX_G);
    press(w.list, CAPTURE, gdk::GDK_KEY_g, 0);
    assert_eq!(selected(&w), 0);
    assert_eq!(nav_prefix(&w), NAV_PREFIX_NONE);
    // The focus moving drops a prefix
    press(w.list, CAPTURE, gdk::GDK_KEY_g, 0);
    grab(w.explorer);
    assert_eq!(nav_prefix(&w), NAV_PREFIX_NONE);
    world_free(w);
}
