//! editor_vim: the status line and command line built, activate /
//! deactivate / free, the mode badge and its classes, showcmd, Replace's
//! overwrite, the echo area, the getters, the claimed keys, the :set
//! options of the view (number, colorcolumn, wrap), the file commands
//! (write, update, saveas, wq / x, quit, split, only, edit, tabnext), the
//! command line entry (Tab completion, history, Ctrl+R, Ctrl+U, Escape,
//! BackSpace, losing the focus), the Ctrl+W window commands, the engine
//! shared by the views of a split file, the scrolls (Ctrl+E / Ctrl+Y, zt /
//! zb, H / L). The editor and editor_modes (Rust) are real: saves and save
//! as write the file (the files-changed event seen), a close asks for a
//! modified file (answered Cancel), splits make a second view (closed),
//! :only closes the other views, :set number toggles the view's numbers, :e
//! opens through the open hook, :tabnext steps the tab's notebook.

use gtk4::prelude::*;
use lookin::editor::editor_defs::tab_buffer;
use lookin::core::app_types::Tab;
use lookin::core::app_types::App;
use crate::support::mode_state::Planted;
use crate::support::app::gstr;
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, set_contents, setenv, skip, tmp_dir, Suite};
use glib::ffi::{gboolean, gpointer};
use glib::gobject_ffi as go;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::editor::editor_modes_private::mode_state_take;
use lookin::editor::editor_modes_private::WidgetPtr;
use lookin::core::app_events::{app_events_subscribe, APP_EVENT_FILES_CHANGED, APP_EVENT_FOCUS_NEXT_PANEL,
                               APP_EVENT_FOCUS_PREV_PANEL};
use lookin::core::app_types::EditorTab;
use lookin::editor::editor::editor_close_tab;
use crate::support::editor_raw::{editor_add_view, editor_set_open_hook};
use lookin::editor::editor_defs::EDITOR_MODE_VIM;
use lookin::editor::editor_modes_private::EditorModeState;
use lookin::editor::editor_vim::*;
use lookin::editor::editor_watch::{editor_watch_free, editor_watch_record, editor_watch_retarget};
use lookin::vim::vim_engine::{reset as engine_reset, VimEngine};
use lookin::vim::vim_engine_ex::cmdline_cancel;
use std::rc::Rc;
use lookin::widgets::color_column::{color_column_get, color_column_wrap};
use lookin::widgets::diff_gutter::{diff_gutter_attach, diff_gutter_get_line_numbers, diff_gutter_set_line_numbers};
use lookin::widgets::dialog::app_dialog_is_open;
use crate::support::dialog::{app_dialog_dismiss_top, app_dialog_window_overlay_new};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "editor_vim",
    display: true,
    cases: &[
        ("vimrc", vimrc), // first: it is read once
        ("build", build),
        ("modes", modes),
        ("echo", echo),
        ("getters", getters),
        ("set", set),
        ("files", files),
        ("named_files", named_files),
        ("all_tabs", all_tabs),
        ("cmdline", cmdline),
        ("window_keys", window_keys),
        ("shared", shared),
        ("scroll", scroll),
        ("wildmenu", wildmenu),
        ("cmdline_text", cmdline_text),
        ("disk_changed", disk_changed),
    ],
    init: Some(init),
    ..Suite::BASE
};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    static THE_WORLD: Cell<*mut World> = const { Cell::new(null_mut()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let config = tmp_dir("lookin-vim-XXXXXX");
    std::fs::create_dir(config.join("lookinfiles")).unwrap();
    set_contents(config.join("lookinfiles/vimrc"), "nnoremap \\t x\nautocmd x\nset timeoutlen=20\ninoremap jk <Esc>\n");
    setenv("XDG_CONFIG_HOME", config.to_str().unwrap());
    // SAFETY: the editor's hook; a timeout of the default main context, kept
    // for the run (as the C did)
    unsafe {
        editor_set_open_hook(Some(on_open));
        glib::ffi::g_timeout_add(5, Some(answer_close), null_mut());
    }
}

fn events_push(s: &str) {
    EVENTS.with(|e| e.borrow_mut().push_str(s));
}

fn events_clear() {
    EVENTS.with(|e| e.borrow_mut().clear());
}

#[track_caller]
fn events_are(expected: &str) {
    EVENTS.with(|e| {
        assert_eq!(*e.borrow(), expected);
        e.borrow_mut().clear();
    });
}

/// The editor's open hook (the real editor_open_file() of a file without a
/// tab): the file opened
unsafe fn on_open(_app: App, name: *const c_char, full: *const c_char, _dedicated: c_int)
                             -> c_int {
    events_push(&format!("[open {} {}]", borrowed(name).unwrap_or("(null)"), borrowed(full).unwrap_or("(null)")));
    1
}

/// A save by the real editor_save_current_force(): the files changed
fn on_files_changed(app: App) {
    events_push(&format!("[save {}]", tab_id(app.last_focused().as_ref())));
}

fn on_next_panel(_app: App) {
    events_push("[next panel]");
}

fn on_prev_panel(_app: App) {
    events_push("[prev panel]");
}

/// Two views of one buffer (a split file): the second only when asked
#[repr(C)]
struct World {
    app: App,
    buffer: *mut g::GtkTextBuffer,
    tab: [lookin::core::app_types::Tab; 3],
    st: [Planted; 3],
    holder: [*mut GtkWidget; 3],
    bx: *mut GtkWidget,
    win: *mut GtkWidget,
    ed_nb: *mut GtkWidget, // the editor panel's notebook of t0, when asked
    path: Option<&'static str>,
    n: usize,
}

fn the_world() -> *mut World {
    THE_WORLD.with(Cell::get)
}

fn tabp(w: *mut World, i: usize) -> Tab {
    // SAFETY: a world
    unsafe { (&(*w).tab)[i].clone() }
}

fn stp(w: *mut World, i: usize) -> *mut EditorModeState {
    // SAFETY: a world
    unsafe { (&(*w).st)[i].ptr() }
}

fn tab_id(tab: Option<&Tab>) -> &'static str {
    let w = the_world();
    let is = |i: usize| tab.is_some_and(|t| std::rc::Rc::ptr_eq(t, &tabp(w, i)));
    if is(0) {
        "t0"
    } else if is(1) {
        "t1"
    } else if is(2) {
        "t2"
    } else {
        "?"
    }
}

/// The cursor of the tab's engine put in it
fn vim_cursor_get(t: &Tab, it: &mut g::GtkTextIter) {
    let cursor = vim_cursor(t).expect("the tab has its engine");
    // SAFETY: iterators are copied as plain structs
    *it = unsafe { *gtk4::glib::translate::ToGlibPtr::to_glib_none(&cursor).0 };
}

fn iter() -> g::GtkTextIter {
    // SAFETY: a plain struct, filled by GTK before use
    unsafe { std::mem::zeroed() }
}

fn add_view(w: *mut World, window: bool) {
    // SAFETY: a world of world_new(); the view's widgets owned by its box
    unsafe {
        let i = (*w).n;
        (*w).n += 1;
        let t = tabp(w, i);
        let st = stp(w, i);
        (*t).name.set(lookin::glib::take(gstr("a.txt")).as_deref());
        (*t).path.set(lookin::glib::take((*w).path.map_or(null_mut(), gstr)).as_deref());
        (*t).mode.set(EDITOR_MODE_VIM);
        (&(*w).st)[i].plant(&*t);
        (*t).buffer.set_ptr(go::g_object_ref((*w).buffer.cast()).cast());
        (*st).tab = std::rc::Rc::downgrade(&t);
        (*st).app = Some((*w).app);
        (*t).view.set_ptr(g::gtk_text_view_new_with_buffer((*w).buffer));
        // the view's own cursor, as editor_view_build() keeps it (a split's
        // view closed gives it back)
        let mut start = iter();
        g::gtk_text_buffer_get_start_iter((*w).buffer, &mut start);
        (*t).view_insert.set_ptr(g::gtk_text_buffer_create_mark((*w).buffer, null(), &start, 0));
        (*t).view_bound.set_ptr(g::gtk_text_buffer_create_mark((*w).buffer, null(), &start, 0));
        (*t).scroll.set_ptr(g::gtk_scrolled_window_new());
        g::gtk_scrolled_window_set_child((*t).scroll.ptr().cast(), (*t).view.ptr());
        g::gtk_widget_set_size_request((*t).scroll.ptr(), 300, 80);
        (*w).holder[i] = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append((*w).holder[i].cast(), color_column_wrap((*t).scroll.ptr(), (*t).view.ptr()));
        (*t).window.set_ptr(if window { (*w).holder[i] } else { null_mut() });
        (*t).tab_label.set_ptr(go::g_object_ref_sink(g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0).cast()).cast());
        g::gtk_box_append((*t).tab_label.ptr().cast(), g::gtk_image_new());
        g::gtk_box_append((*t).tab_label.ptr().cast(), g::gtk_label_new(null()));
        vim_build_ui(&t, &mut *st);
        g::gtk_box_append((*w).bx.cast(), (*w).holder[i]);
        g::gtk_box_append((*w).bx.cast(), (*st).vim_box.p());
        crate::support::editor::list_push(&(*(*w).app).editors, &t);
    }
}

fn world_new(path: Option<&'static str>, text: &str) -> *mut World {
    // SAFETY: GTK started; a zeroed World (pointers, integers: valid zeroed)
    unsafe {
        let w = Box::into_raw(Box::new(World {
            app: crate::support::app::app_new(),
            buffer: std::ptr::null_mut(),
            tab: std::array::from_fn(|_| EditorTab::new_tab()),
            st: std::array::from_fn(|_| Planted::new()),
            holder: [std::ptr::null_mut(); 3],
            bx: std::ptr::null_mut(),
            win: std::ptr::null_mut(),
            ed_nb: std::ptr::null_mut(),
            path: None,
            n: 0,
        }));
        THE_WORLD.with(|c| c.set(w));
        (*w).tab = std::array::from_fn(|_| crate::support::editor::tab_new((*w).app, None));
        (*(*w).app).base_dir.set(lookin::glib::take(gstr("/base")).as_deref());
        app_events_subscribe((*w).app, APP_EVENT_FOCUS_NEXT_PANEL, Some(on_next_panel));
        app_events_subscribe((*w).app, APP_EVENT_FOCUS_PREV_PANEL, Some(on_prev_panel));
        (*w).win = g::gtk_window_new();
        (*(*w).app).window.set_ptr((*w).win.cast());
        app_events_subscribe((*w).app, APP_EVENT_FILES_CHANGED, Some(on_files_changed));
        (*w).bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_window_set_child((*w).win.cast(), app_dialog_window_overlay_new((*w).bx));
        #[cfg(have_gsv)]
        {
            extern "C" {
                fn gtk_source_buffer_new(table: *mut std::ffi::c_void) -> *mut g::GtkTextBuffer;
            }
            (*w).buffer = gtk_source_buffer_new(null_mut()); // a split's view shares it
        }
        #[cfg(not(have_gsv))]
        {
            (*w).buffer = g::gtk_text_buffer_new(null_mut());
        }
        let c = cstr(text);
        g::gtk_text_buffer_set_text((*w).buffer, c.as_ptr(), -1);
        let mut s = iter();
        g::gtk_text_buffer_get_start_iter((*w).buffer, &mut s);
        g::gtk_text_buffer_place_cursor((*w).buffer, &s);
        g::gtk_text_buffer_set_modified((*w).buffer, 0);
        (*w).path = path;
        add_view(w, true);
        g::gtk_window_present((*w).win.cast());
        events_clear();
        w
    }
}

/// t0's page in a notebook of the editor panel (the real editor_split_tab()
/// splits it)
fn in_panel(w: *mut World) {
    // SAFETY: the world's widgets
    unsafe {
        g::gtk_window_set_default_size((*w).win.cast(), 1000, 700);
        (*(*w).app).editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_box_prepend((*w).bx.cast(), (*(*w).app).editor_box.ptr());
        (*w).ed_nb = g::gtk_notebook_new();
        g::gtk_box_append((*(*w).app).editor_box.ptr().cast(), (*w).ed_nb);
        go::g_object_ref((*w).holder[0].cast());
        g::gtk_box_remove((*w).bx.cast(), (*w).holder[0]);
        g::gtk_notebook_append_page((*w).ed_nb.cast(), (*w).holder[0], null_mut());
        go::g_object_unref((*w).holder[0].cast());
        (&(*w).tab[0]).container.set_ptr((*w).holder[0]);
        (&(*w).tab[0]).nb.set_ptr((*w).ed_nb);
    }
}

/// The views the real editor makes (a split's), not the test's
fn made_view(w: *mut World) -> Option<Tab> {
    // SAFETY: the world's editor list
    unsafe {
        for t in crate::support::editor::list_tabs(&(*(*w).app).editors) {
            if !std::rc::Rc::ptr_eq(&t, &tabp(w, 0)) && !std::rc::Rc::ptr_eq(&t, &tabp(w, 1)) && !std::rc::Rc::ptr_eq(&t, &tabp(w, 2)) {
                return Some(t);
            }
        }
    }
    None
}

/// The mappings of the vimrc; a key that may start one waits, then is typed
fn vimrc() {
    if no_display() {
        return;
    }
    let w = world_new(None, "abc");
    let t = tabp(w, 0);
    vim_activate(&t);
    echo_is(w, "vimrc, line 2: not supported: autocmd", true);
    let typed = |keys: &str| {
        for c in keys.chars() {
            assert_ne!(vim_handle_key(&t, c as c_uint, 0), 0, "{c}");
        }
    };
    let buffer = tab_buffer(&t).unwrap();
    let text = || buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
    typed("\\t");
    assert_eq!(text(), "bc");
    typed("ij");
    assert_eq!(text(), "bc");
    while text() == "bc" {
        gtk4::glib::MainContext::default().iteration(true);
    }
    assert_eq!(text(), "jbc");
    typed("jk");
    assert_eq!(text(), "jbc");
    typed("x");
    assert_eq!(text(), "bc");
    world_free(w);
}

fn world_free(w: *mut World) {
    // SAFETY: a world of world_new(), freed once
    unsafe {
        while let Some(t) = made_view(w) {
            editor_close_tab((*w).app, &t);
        }
        editor_watch_free((*w).app); // (save as watches the file)
        for i in 0..(*w).n {
            vim_free(&tabp(w, i));
        }
        THE_WORLD.with(|c| c.set(null_mut())); // (no dialog to answer any more)
        g::gtk_window_destroy((*w).win.cast());
        while glib::ffi::g_main_context_iteration(null_mut(), 0) != 0 {}
        for i in 0..(*w).n {
            let t = tabp(w, i);
            go::g_signal_handlers_disconnect_matched((*w).buffer.cast(), go::G_SIGNAL_MATCH_DATA, 0, 0, null_mut(),
                                                     null_mut(), std::rc::Rc::as_ptr(&t).cast_mut().cast());
            go::g_object_unref((*t).buffer.ptr().cast());
            go::g_object_unref((*t).tab_label.ptr().cast());
            (*t).name.clear();
            (*t).path.clear();
        }
        go::g_object_unref((*w).buffer.cast());
        (*(*w).app).editors.borrow_mut().clear();
        (*(*w).app).base_dir.clear();
        drop(Box::from_raw(w));
    }
}

/// The tab now dir/name, written with text and not modified; the file removed
#[track_caller]
fn saved_as(w: *mut World, dir: &std::path::Path, name: &str, text: &str) {
    let path = dir.join(name).to_string_lossy().into_owned();
    let written = std::fs::read_to_string(&path).expect("written");
    assert_eq!(written, text);
    // SAFETY: the world's tab and buffer
    unsafe {
        assert_eq!(crate::support::text(&(&(*w).tab[0]).path).as_deref(), Some(path.as_str()));
        assert_eq!(crate::support::text(&(&(*w).tab[0]).name).as_deref(), Some(name));
        assert_eq!(g::gtk_text_buffer_get_modified((*w).buffer), 0);
    }
    let _ = std::fs::remove_file(&path);
}

fn key_on(w: *mut World, i: usize, keyval: i32, mods: gdk::GdkModifierType) -> bool {
    vim_handle_key(&tabp(w, i), keyval as c_uint, mods as c_uint) != 0
}

fn key(w: *mut World, keyval: i32, mods: gdk::GdkModifierType) -> bool {
    key_on(w, 0, keyval, mods)
}

fn keys(w: *mut World, s: &str) {
    for b in s.bytes() {
        // SAFETY: a pure function
        key(w, unsafe { gdk::gdk_unicode_to_keyval(b as u32) } as i32, 0);
    }
}

/// The main loop run; a split made meanwhile (the real editor_split_tab():
/// a second view of the file in a notebook of its own, right of or below
/// t0's) logged and closed
fn idle() {
    // SAFETY: the default main context; the world and the view the editor made
    unsafe {
        while glib::ffi::g_main_context_iteration(null_mut(), 0) != 0 {}
        let w = the_world();
        let twin = if !w.is_null() { made_view(w) } else { None };
        let Some(twin) = twin else {
            return;
        };
        assert!((*twin).buffer.ptr() == (*w).buffer);
        let paned = g::gtk_widget_get_parent((*twin).nb.ptr());
        assert!(go::g_type_check_instance_is_a(paned.cast(), g::gtk_paned_get_type()) != 0);
        assert!(g::gtk_paned_get_end_child(paned.cast()) == (*twin).nb.ptr());
        let right = g::gtk_orientable_get_orientation(paned.cast()) == g::GTK_ORIENTATION_HORIZONTAL;
        events_push(&format!("[split t0 {}]", if right { "right" } else { "down" }));
        editor_close_tab((*w).app, &twin);
        assert!(made_view(w).is_none());
        while glib::ffi::g_main_context_iteration(null_mut(), 0) != 0 {}
    }
}

/// The question the real editor_close_tab() asks for a modified file
/// without another view: logged as [close <name>], answered Cancel (the
/// tab kept)
unsafe fn find_label_ending(w: *mut GtkWidget, end: &str) -> *mut GtkWidget {
    if go::g_type_check_instance_is_a(w.cast(), g::gtk_label_get_type()) != 0
        && borrowed(g::gtk_label_get_text(w.cast())).unwrap_or("").ends_with(end)
    {
        return w;
    }
    let mut c = g::gtk_widget_get_first_child(w);
    while !c.is_null() {
        let f = find_label_ending(c, end);
        if !f.is_null() {
            return f;
        }
        c = g::gtk_widget_get_next_sibling(c);
    }
    null_mut()
}

unsafe extern "C" fn answer_close(_data: gpointer) -> gboolean {
    let w = the_world();
    if w.is_null() || app_dialog_is_open((*w).win.cast()) == 0 {
        return glib::ffi::G_SOURCE_CONTINUE;
    }
    const END: &str = " has unsaved changes. Close anyway?";
    let l = find_label_ending((*w).win, END);
    assert!(!l.is_null());
    let text = borrowed(g::gtk_label_get_text(l.cast())).unwrap_or("").to_string();
    events_push(&format!("[close {}]", &text[..text.len() - END.len()]));
    app_dialog_dismiss_top((*w).win.cast());
    glib::ffi::G_SOURCE_CONTINUE
}

/// idle() with t0's close asking (its buffer modified, not a buffer tab,
/// the other views out of the list meanwhile), their states put back
fn idle_asking(w: *mut World) {
    // SAFETY: the world's app, tab and buffer
    unsafe {
        let t = tabp(w, 0);
        let modified = g::gtk_text_buffer_get_modified((*w).buffer);
        let is_buffer = (*t).is_buffer.get();
        let editors = std::mem::take(&mut *(*(*w).app).editors.borrow_mut());
        let listed = editors.iter().any(|e| std::ptr::eq(std::rc::Rc::as_ptr(e), std::rc::Rc::as_ptr(&t)));
        (*(*w).app).editors.borrow_mut().clear();
        if listed {
            crate::support::editor::list_push(&(*(*w).app).editors, &t);
        }
        g::gtk_text_buffer_set_modified((*w).buffer, 1);
        (*t).is_buffer.set(false);
        let end = glib::ffi::g_get_monotonic_time() + 2 * glib::ffi::G_USEC_PER_SEC as i64;
        while glib::ffi::g_get_monotonic_time() < end && !EVENTS.with(|e| e.borrow().contains("[close ")) {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
        }
        while glib::ffi::g_main_context_iteration(null_mut(), 0) != 0 {}
        (*(*w).app).editors.borrow_mut().clear();
        *(*(*w).app).editors.borrow_mut() = editors;
        (*t).is_buffer.set(is_buffer);
        g::gtk_text_buffer_set_modified((*w).buffer, modified);
    }
}

fn label(l: *mut GtkWidget) -> String {
    // SAFETY: a label
    unsafe { borrowed(g::gtk_label_get_text(l.cast())).unwrap_or("").to_string() }
}

fn has_class(w: *mut GtkWidget, class: &CStr) -> bool {
    // SAFETY: a widget, a C string
    unsafe { g::gtk_widget_has_css_class(w, class.as_ptr()) != 0 }
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

#[track_caller]
fn echo_is(w: *mut World, text: &str, error: bool) {
    // SAFETY: the world's state
    let l = unsafe { (&(*w).st[0]).vim_cl_echo.p() };
    assert_eq!(label(l), text);
    assert_eq!(has_class(l, c"vim-message-error"), error);
}

#[track_caller]
fn text_is(w: *mut World, expected: &str) {
    // SAFETY: the world's buffer
    unsafe {
        let (mut a, mut e) = (iter(), iter());
        g::gtk_text_buffer_get_bounds((*w).buffer, &mut a, &mut e);
        let t = crate::support::owned(g::gtk_text_buffer_get_text((*w).buffer, &a, &e, 1)).unwrap_or_default();
        assert_eq!(t, expected);
    }
}

/// not gtk_text_buffer_set_text(): an irreversible action, refused while
/// the engine has a user action open
fn replace_text(w: *mut World, text: &str) {
    let c = cstr(text);
    // SAFETY: the world's buffer
    unsafe {
        let (mut a, mut e) = (iter(), iter());
        g::gtk_text_buffer_get_bounds((*w).buffer, &mut a, &mut e);
        g::gtk_text_buffer_delete((*w).buffer, &mut a, &mut e);
        g::gtk_text_buffer_insert((*w).buffer, &mut a, c.as_ptr(), -1);
    }
}

fn cursor(w: *mut World) -> c_int {
    // SAFETY: the world's buffer
    unsafe {
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_mark((*w).buffer, &mut it, g::gtk_text_buffer_get_insert((*w).buffer));
        g::gtk_text_iter_get_offset(&it)
    }
}

fn badge(w: *mut World) -> String {
    // SAFETY: the world's state
    label(unsafe { (&(*w).st[0]).vim_sl_mode.p() })
}

fn focus(w: *mut World) -> *mut GtkWidget {
    // SAFETY: the world's window
    unsafe { g::gtk_root_get_focus((*w).win.cast()) }
}

fn entry_focused(w: *mut World, i: usize) -> bool {
    let f = focus(w);
    // SAFETY: the world's state
    unsafe {
        let e = (*stp(w, i)).vim_cl_entry.p();
        !f.is_null() && (f == e || g::gtk_widget_is_ancestor(f, e) != 0)
    }
}

/// Feed the key controller of the command line entry
fn cl_key(w: *mut World, keyval: i32, mods: gdk::GdkModifierType) -> bool {
    let mut r: gboolean = 0;
    // SAFETY: the entry's controllers, each a new reference dropped here
    unsafe {
        let ctrls = g::gtk_widget_observe_controllers((&(*w).st[0]).vim_cl_entry.p());
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(ctrls) {
            let c = gtk4::gio::ffi::g_list_model_get_item(ctrls, i) as *mut go::GObject;
            if go::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                go::g_signal_emit_by_name(c, c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, mods as c_uint,
                                          &mut r as *mut gboolean);
            }
            go::g_object_unref(c);
        }
        go::g_object_unref(ctrls.cast());
    }
    r != 0
}

fn cl_type(w: *mut World, text: &str) {
    let c = cstr(text);
    // SAFETY: the entry
    unsafe { g::gtk_editable_set_text((&(*w).st[0]).vim_cl_entry.p().cast(), c.as_ptr()) };
}

fn cl_text(w: *mut World) -> String {
    // SAFETY: the entry
    unsafe { borrowed(g::gtk_editable_get_text((&(*w).st[0]).vim_cl_entry.p().cast())).unwrap_or("").to_string() }
}

fn cl_pos(w: *mut World) -> c_int {
    // SAFETY: the entry
    unsafe { g::gtk_editable_get_position((&(*w).st[0]).vim_cl_entry.p().cast()) }
}

fn cl_activate(w: *mut World) {
    // SAFETY: the entry
    unsafe { go::g_signal_emit_by_name((&(*w).st[0]).vim_cl_entry.p().cast(), c"activate".as_ptr()) };
}

/// ":" + the command + Enter
#[track_caller]
fn ex(w: *mut World, cmd: &str) {
    key(w, gdk::GDK_KEY_colon, gdk::GDK_SHIFT_MASK);
    // SAFETY: the world's state
    assert!(visible(unsafe { (&(*w).st[0]).vim_cl_entry.p() }));
    cl_type(w, cmd);
    cl_activate(w);
    // SAFETY: the world's state
    assert!(!visible(unsafe { (&(*w).st[0]).vim_cl_entry.p() }));
}

fn vecho(t: &Tab, msg: Option<&str>) {
    vim_echo(&t, msg.unwrap_or_default());
}

fn vecho_error(t: &Tab, msg: &str) {
    vim_echo_error(&t, msg);
}

/// The tab hosting the engine of t's buffer
fn host(t: &Tab) -> Tab {
    vim_host_tab(&t).expect("a tab")
}

/// The engine of a mode state, for identity checks (NULL: none)
fn eng(vim: &Option<Rc<VimEngine>>) -> *const VimEngine {
    vim.as_ref().map_or(std::ptr::null(), Rc::as_ptr)
}

// ---------------------------------------------------------------------------

fn build() {
    if no_display() {
        return;
    }
    let w = world_new(None, "");
    let st = stp(w, 0);
    // SAFETY: the world's state and widgets
    unsafe {
        // the status line in the window box, the command line in vim_box
        assert!(g::gtk_widget_get_parent((*st).vim_statusline.p()) == (*w).holder[0]);
        assert!(g::gtk_widget_get_parent((*st).vim_commandline.p()) == (*st).vim_box.p());
        assert!(!visible((*st).vim_statusline.p()));
        assert!(has_class((*st).vim_statusline.p(), c"vim-statusline"));
        assert!(has_class((*st).vim_commandline.p(), c"vim-commandline"));
        assert_eq!(badge(w), "NORMAL");
        assert!(has_class((*st).vim_sl_mode.p(), c"vim-mode-badge"));
        assert!(has_class((*st).vim_sl_mode.p(), c"vim-mode-normal"));
        assert_eq!(g::gtk_label_get_width_chars((*st).vim_sl_mode.p().cast()), 9);
        assert_eq!(label((*st).vim_sl_file.p()), "a.txt");
        assert_ne!(g::gtk_widget_get_hexpand((*st).vim_sl_file.p()), 0);
        assert!(has_class((*st).vim_sl_showcmd.p(), c"vim-showcmd"));
        assert_eq!(g::gtk_label_get_width_chars((*st).vim_sl_showcmd.p().cast()), 10);
        assert_eq!(g::gtk_label_get_max_width_chars((*st).vim_sl_showcmd.p().cast()), 10);
        assert_eq!(label((*st).vim_sl_ruler.p()), "  0% ☰    1/1 ㏑ :  1");
        assert!(has_class((*st).vim_sl_ruler.p(), c"vim-ruler-badge"));
        assert_eq!(g::gtk_widget_get_halign((*st).vim_sl_ruler.p()), g::GTK_ALIGN_END);
        assert!(!visible((*st).vim_wild_label.p()));
        assert_eq!(label((*st).vim_cl_prompt.p()), ":");
        assert!(!visible((*st).vim_cl_prompt.p()));
        assert!(!visible((*st).vim_cl_entry.p()));
        assert!(has_class((*st).vim_cl_entry.p(), c"vim-commandline-entry"));
        assert!(has_class((*st).vim_cl_entry.p(), c"flat"));
        assert!(visible((*st).vim_cl_echo.p()));
        // the order: mode, file, showcmd, info, ruler slot, wildmenu
        let mut c = g::gtk_widget_get_first_child((*st).vim_statusline.p());
        assert!(c == (*st).vim_sl_mode.p());
        c = g::gtk_widget_get_next_sibling(c);
        assert!(c == (*st).vim_sl_file.p());
        c = g::gtk_widget_get_next_sibling(c);
        assert!(c == (*st).vim_sl_showcmd.p());
        c = g::gtk_widget_get_next_sibling(c);
        assert!(c == (*st).vim_sl_info.p());
        c = g::gtk_widget_get_next_sibling(g::gtk_widget_get_next_sibling(c));
        assert!(c == (*st).vim_wild_label.p());
        assert!((*st).vim.is_none());
        // no window box: the status line goes in vim_box, above the command line
        add_view(w, false);
        let s1 = stp(w, 1);
        assert!(g::gtk_widget_get_parent((*s1).vim_statusline.p()) == (*s1).vim_box.p());
        assert!(g::gtk_widget_get_first_child((*s1).vim_box.p()) == (*s1).vim_statusline.p());
        // a tab without a name
        (&(*w).tab[1]).name.clear();
        (&(*w).tab[1]).name.clear();
        let mut st2: EditorModeState = EditorModeState::default();
        st2.tab = std::rc::Rc::downgrade(&tabp(w, 1));
        vim_build_ui(&tabp(w, 1), &mut st2);
        assert_eq!(label(st2.vim_sl_file.p()), "[No Name]");
        go::g_object_ref_sink(st2.vim_box.p().cast());
        go::g_object_unref(st2.vim_box.p().cast());
    }
    world_free(w);
}

fn modes() {
    if no_display() {
        return;
    }
    let w = world_new(None, "one two\nthree");
    let st = stp(w, 0);
    let t = tabp(w, 0);
    // SAFETY: the world's state and widgets
    unsafe {
        let v: *mut g::GtkTextView = (*t).view.ptr().cast();
        g::gtk_text_view_set_overwrite(v, 1);
        vim_activate(&t);
        assert!(!(*st).vim.is_none());
        assert!(std::rc::Rc::ptr_eq(&host(&t), &t));
        assert!(visible((*st).vim_statusline.p()));
        assert_eq!(g::gtk_text_view_get_overwrite(v), 0);
        assert!(focus(w) == (*t).view.ptr());
        assert_eq!(badge(w), "NORMAL");
        assert_ne!((*st).emacs_block_on, 0);
        assert_eq!(vim_is_inserting(&t), 0);
        // Insert
        assert!(key(w, gdk::GDK_KEY_i, 0));
        assert_eq!(badge(w), "INSERT");
        assert!(has_class((*st).vim_sl_mode.p(), c"vim-mode-insert"));
        assert!(has_class((*st).vim_sl_ruler.p(), c"vim-mode-insert"));
        assert!(!has_class((*st).vim_sl_mode.p(), c"vim-mode-normal"));
        assert!(!has_class((*st).vim_sl_ruler.p(), c"vim-mode-normal"));
        assert_ne!(vim_is_inserting(&t), 0);
        assert_eq!((*st).emacs_block_on, 0);
        // Ctrl+O: Normal for one command, "(insert)" in the label
        key(w, gdk::GDK_KEY_o, gdk::GDK_CONTROL_MASK);
        assert_eq!(badge(w), "(INSERT)");
        assert!(has_class((*st).vim_sl_mode.p(), c"vim-mode-normal"));
        assert_eq!(vim_is_inserting(&t), 0);
        keys(w, "l"); // the command done: Insert again
        assert_eq!(badge(w), "INSERT");
        // Ctrl+O i: Insert mode still labelled "(insert)"
        key(w, gdk::GDK_KEY_o, gdk::GDK_CONTROL_MASK);
        keys(w, "i");
        assert_eq!(badge(w), "(INSERT)");
        assert!(has_class((*st).vim_sl_mode.p(), c"vim-mode-insert"));
        engine_reset((*st).vim.as_ref().unwrap());
        keys(w, "i");
        assert_eq!(badge(w), "INSERT");
        key(w, gdk::GDK_KEY_Escape, 0);
        assert_eq!(badge(w), "NORMAL");
        assert_ne!((*st).emacs_block_on, 0);
        // Replace: overwrite in the view
        key(w, gdk::GDK_KEY_R, gdk::GDK_SHIFT_MASK);
        assert_eq!(badge(w), "REPLACE");
        assert!(has_class((*st).vim_sl_mode.p(), c"vim-mode-replace"));
        assert_ne!(g::gtk_text_view_get_overwrite(v), 0);
        assert_ne!(vim_is_inserting(&t), 0);
        key(w, gdk::GDK_KEY_Escape, 0);
        assert_eq!(g::gtk_text_view_get_overwrite(v), 0);
        // Visual modes
        key(w, gdk::GDK_KEY_v, 0);
        assert_eq!(badge(w), "VISUAL");
        assert!(has_class((*st).vim_sl_mode.p(), c"vim-mode-visual"));
        key(w, gdk::GDK_KEY_V, gdk::GDK_SHIFT_MASK);
        assert_eq!(badge(w), "V-LINE");
        key(w, gdk::GDK_KEY_v, gdk::GDK_CONTROL_MASK);
        assert_eq!(badge(w), "V-BLOCK");
        assert!(has_class((*st).vim_sl_ruler.p(), c"vim-mode-visual"));
        key(w, gdk::GDK_KEY_Escape, 0);
        // operator pending, showcmd
        keys(w, "2d");
        assert_eq!(badge(w), "O-PENDING");
        assert_eq!(label((*st).vim_sl_showcmd.p()), "2d");
        key(w, gdk::GDK_KEY_Escape, 0);
        assert_eq!(label((*st).vim_sl_showcmd.p()), "");
        // recording
        keys(w, "qa");
        assert_eq!(label((*st).vim_sl_showcmd.p()), "recording @a  ");
        keys(w, "2");
        assert_eq!(label((*st).vim_sl_showcmd.p()), "recording @a  2");
        key(w, gdk::GDK_KEY_Escape, 0);
        keys(w, "q");
        assert_eq!(label((*st).vim_sl_showcmd.p()), "");
        // command line
        key(w, gdk::GDK_KEY_colon, gdk::GDK_SHIFT_MASK);
        assert_eq!(badge(w), "COMMAND");
        assert!(has_class((*st).vim_sl_mode.p(), c"vim-mode-command"));
        assert!(entry_focused(w, 0));
        assert!(visible((*st).vim_cl_prompt.p()));
        assert!(!visible((*st).vim_cl_echo.p()));
        // the engine leaving it by itself: the entry hides
        cmdline_cancel((*st).vim.as_ref().unwrap());
        assert_eq!(badge(w), "NORMAL");
        assert!(!visible((*st).vim_cl_entry.p()));
        assert!(!visible((*st).vim_cl_prompt.p()));
        assert!(visible((*st).vim_cl_echo.p()));
        assert!(focus(w) == (*t).view.ptr());
        // keys the engine does not take
        assert!(!key(w, gdk::GDK_KEY_Shift_L, gdk::GDK_SHIFT_MASK));
        assert!(!key(w, gdk::GDK_KEY_F1, 0));
        // activate again: back to Normal
        key(w, gdk::GDK_KEY_i, 0);
        vim_activate(&t);
        assert_eq!(badge(w), "NORMAL");
        // deactivate
        key(w, gdk::GDK_KEY_R, gdk::GDK_SHIFT_MASK);
        vim_deactivate(&t);
        assert!((*st).vim.is_none());
        assert!(!visible((*st).vim_statusline.p()));
        assert_eq!(g::gtk_text_view_get_overwrite(v), 0);
        assert!(!key(w, gdk::GDK_KEY_x, 0));
        assert_eq!(vim_is_inserting(&t), 0);
        text_is(w, "one two\nthree");
        vim_deactivate(&t); // twice: nothing
    }
    world_free(w);
}

fn echo() {
    if no_display() {
        return;
    }
    let w = world_new(None, "abc");
    let st = stp(w, 0);
    let t = tabp(w, 0);
    // SAFETY: the world's state and widgets
    unsafe {
        (*st).diag_shown = 1;
        vecho(&t, Some("hello"));
        echo_is(w, "hello", false);
        assert_eq!((*st).diag_shown, 0);
        assert_eq!((*st).vim_echo_sticky, 0);
        vecho_error(&t, "E1: bad");
        echo_is(w, "E1: bad", true);
        vecho(&t, None);
        echo_is(w, "", false);
        // a diagnostic shown in the echo area loses its classes
        g::gtk_widget_add_css_class((*st).vim_cl_echo.p(), c"editor-diag-error".as_ptr());
        vecho(&t, Some("x"));
        assert!(!has_class((*st).vim_cl_echo.p(), c"editor-diag-error"));
        // a listing (several lines) stays until the next key
        vim_activate(&t);
        vecho(&t, Some("a\nb"));
        assert_ne!((*st).vim_echo_sticky, 0);
        key(w, gdk::GDK_KEY_l, 0);
        echo_is(w, "", false);
        assert_eq!((*st).vim_echo_sticky, 0);
        vecho(&t, Some("one line"));
        key(w, gdk::GDK_KEY_l, 0);
        echo_is(w, "one line", false);
        // the engine's messages
        keys(w, "u");
        echo_is(w, "Already at oldest change", true);
        keys(w, "n");
        echo_is(w, "E35: No previous regular expression", true);
        // a tab without mode state, a state without widgets
        mode_state_take(&*t);
        vecho(&t, Some("ignored"));
        (&(*w).st)[0].plant(&*t);
        echo_is(w, "E35: No previous regular expression", true);
        let mut bare = Planted::new();
        bare.diag_shown = 1;
        bare.plant(&*t);
        vecho(&t, Some("ignored"));
        assert_eq!(bare.diag_shown, 0);
        (&(*w).st)[0].plant(&*t);
    }
    world_free(w);
}

fn getters() {
    if no_display() {
        return;
    }
    let w = world_new(None, "abc def");
    let t = tabp(w, 0);
    let ctrl = gdk::GDK_CONTROL_MASK;
    // SAFETY: the world's state, buffer and widgets
    unsafe {
        assert_ne!(vim_autoread_enabled(&t), 0);
        assert_eq!(vim_fixeol_enabled(&t), 0);
        mode_state_take(&*t);
        assert_ne!(vim_autoread_enabled(&t), 0);
        assert_eq!(vim_fixeol_enabled(&t), 0);
        assert_eq!(vim_is_inserting(&t), 0);
        assert_eq!(vim_claims_key(&t, gdk::GDK_KEY_r as c_uint, ctrl), 0);
        assert_eq!(vim_cancel_pending(&t), 0);
        vim_deactivate(&t);
        vim_free(&t);
        (&(*w).st)[0].plant(&*t);
        // the cursor: the buffer's without an engine
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_offset((*w).buffer, &mut it, 7);
        g::gtk_text_buffer_place_cursor((*w).buffer, &it);
        assert!(vim_cursor(&t).is_none());
        mode_state_take(&*t);
        assert!(vim_cursor(&t).is_none());
        (&(*w).st)[0].plant(&*t);
        // the engine's: Normal mode stays on the last character
        vim_activate(&t);
        vim_cursor_get(&t, &mut it);
        assert_eq!(g::gtk_text_iter_get_offset(&it), 6);
        keys(w, "0");
        vim_cursor_get(&t, &mut it);
        assert_eq!(g::gtk_text_iter_get_offset(&it), 0);
        // the options
        let o = &(&(*w).st[0]).vim.as_ref().unwrap().opt;
        o.set(lookin::vim::vim_engine::VimOptions { autoread: 0, fixendofline: 1, ..o.get() });
        assert_eq!(vim_autoread_enabled(&t), 0);
        assert_ne!(vim_fixeol_enabled(&t), 0);
        o.set(lookin::vim::vim_engine::VimOptions { autoread: 1, fixendofline: 0, ..o.get() });
        assert_ne!(vim_autoread_enabled(&t), 0);
        assert_eq!(vim_fixeol_enabled(&t), 0);
        // claimed keys: Ctrl+R always, Ctrl+T in Insert, Ctrl alone
        let claims = |k: i32, m: gdk::GdkModifierType| vim_claims_key(&t, k as c_uint, m) != 0;
        assert!(claims(gdk::GDK_KEY_r, ctrl));
        assert!(claims(gdk::GDK_KEY_R, ctrl));
        assert!(!claims(gdk::GDK_KEY_r, 0));
        assert!(!claims(gdk::GDK_KEY_r, ctrl | gdk::GDK_SHIFT_MASK));
        assert!(!claims(gdk::GDK_KEY_r, ctrl | gdk::GDK_ALT_MASK));
        assert!(!claims(gdk::GDK_KEY_t, ctrl));
        assert!(!claims(gdk::GDK_KEY_x, ctrl));
        keys(w, "i");
        assert!(claims(gdk::GDK_KEY_t, ctrl));
        assert!(claims(gdk::GDK_KEY_T, ctrl));
        assert!(!claims(gdk::GDK_KEY_w, ctrl));
        key(w, gdk::GDK_KEY_Escape, 0);
        keys(w, "R");
        assert!(claims(gdk::GDK_KEY_t, ctrl));
        key(w, gdk::GDK_KEY_Escape, 0);
        // cancel pending: the engine's keys, Ctrl+W
        assert_eq!(vim_cancel_pending(&t), 0);
        keys(w, "d");
        vecho(&t, Some("keep"));
        assert_ne!(vim_cancel_pending(&t), 0);
        echo_is(w, "", false);
        assert_eq!(label((&(*w).st[0]).vim_sl_showcmd.p()), "");
        keys(w, "x");
        text_is(w, "bc def"); // the d was dropped
        key(w, gdk::GDK_KEY_w, ctrl);
        assert_ne!((&(*w).st[0]).vim_ctrl_w, 0);
        assert_ne!(vim_cancel_pending(&t), 0);
        assert_eq!((&(*w).st[0]).vim_ctrl_w, 0);
        echo_is(w, "", false);
    }
    world_free(w);
}

fn set() {
    if no_display() {
        return;
    }
    let w = world_new(None, "abc");
    let t = tabp(w, 0);
    // SAFETY: the world's tab and widgets
    unsafe {
        let v: *mut g::GtkTextView = (*t).view.ptr().cast();
        let numbers = || diff_gutter_get_line_numbers((*t).view.ptr()) != 0;
        vim_activate(&t);
        // number: the line numbers are off in the view; toggled by the real
        // editor_toggle_line_numbers()
        diff_gutter_attach((*t).view.ptr(), 1);
        assert!(!numbers());
        ex(w, "set nu");
        assert!(numbers());
        ex(w, "set number"); // on: kept
        assert!(numbers());
        ex(w, "set nonu");
        assert!(!numbers());
        ex(w, "set nonumber");
        assert!(!numbers());
        ex(w, "set nu!");
        assert!(numbers());
        ex(w, "set number!");
        assert!(!numbers());
        ex(w, "set invnumber");
        assert!(numbers());
        ex(w, "set invnu");
        assert!(!numbers());
        ex(w, "set nu?");
        echo_is(w, "  nonumber", false);
        ex(w, "set number?");
        echo_is(w, "  nonumber", false);
        events_are("");
        // relativenumber
        use lookin::widgets::diff_gutter::{relative, Relative};
        let view = lookin::editor::editor_defs::tab_view(&t).unwrap();
        for (set, shown, rel) in [
            ("rnu", true, Relative::Yes),
            ("nu", true, Relative::Hybrid),
            ("nonu", true, Relative::Yes),
            ("nornu", false, Relative::No),
            ("invrelativenumber", true, Relative::Yes),
            ("number", true, Relative::Hybrid),
            ("relativenumber!", true, Relative::No),
            ("nonumber", false, Relative::No),
        ] {
            ex(w, &format!("set {set}"));
            assert_eq!((numbers(), relative(&view)), (shown, rel), "{set}");
        }
        ex(w, "set rnu?");
        echo_is(w, "  norelativenumber", false);
        // colorcolumn
        ex(w, "set cc");
        echo_is(w, "  colorcolumn=", false);
        ex(w, "set cc=80");
        assert_eq!(color_column_get((*t).view.ptr()), 80);
        ex(w, "set cc?");
        echo_is(w, "  colorcolumn=80", false);
        ex(w, "set colorcolumn=1000");
        assert_eq!(color_column_get((*t).view.ptr()), 1000);
        ex(w, "set colorcolumn");
        echo_is(w, "  colorcolumn=1000", false);
        ex(w, "set colorcolumn?");
        echo_is(w, "  colorcolumn=1000", false);
        ex(w, "set cc=1");
        assert_eq!(color_column_get((*t).view.ptr()), 1);
        const BAD: [&str; 5] = ["set cc=0", "set cc=1001", "set cc=abc", "set cc=5x", "set cc=-3"];
        for b in BAD {
            vecho(&t, Some(""));
            ex(w, b);
            echo_is(w, "E474: Invalid argument: colorcolumn (one column, 1 to 1000)", true);
            assert_eq!(color_column_get((*t).view.ptr()), 1);
        }
        ex(w, "set cc=");
        assert_eq!(color_column_get((*t).view.ptr()), 0);
        echo_is(w, "", false);
        // other names than cc: engine options
        ex(w, "set ccx");
        assert_eq!(color_column_get((*t).view.ptr()), 0);
        ex(w, "set c=3");
        assert_eq!(color_column_get((*t).view.ptr()), 0);
        // wrap
        ex(w, "set wrap");
        assert_eq!(g::gtk_text_view_get_wrap_mode(v), g::GTK_WRAP_WORD_CHAR);
        ex(w, "set nowrap");
        assert_eq!(g::gtk_text_view_get_wrap_mode(v), g::GTK_WRAP_NONE);
        ex(w, "set wrap!");
        assert_eq!(g::gtk_text_view_get_wrap_mode(v), g::GTK_WRAP_WORD_CHAR);
        ex(w, "set invwrap");
        assert_eq!(g::gtk_text_view_get_wrap_mode(v), g::GTK_WRAP_NONE);
        g::gtk_text_view_set_wrap_mode(v, g::GTK_WRAP_CHAR);
        ex(w, "set wrap!");
        assert_eq!(g::gtk_text_view_get_wrap_mode(v), g::GTK_WRAP_NONE);
        // an engine option; an unknown one
        ex(w, "set noautoread");
        assert_eq!(vim_autoread_enabled(&t), 0);
        ex(w, "set nosuchoption");
        echo_is(w, "E518: Unknown option: nosuchoption", true);
        // line numbers shown
        diff_gutter_set_line_numbers((*t).view.ptr(), 0);
        assert!(numbers());
        ex(w, "set nu");
        assert!(numbers());
        ex(w, "set nonu");
        assert!(!numbers());
        ex(w, "set nu!");
        assert!(numbers());
        ex(w, "set nu?");
        echo_is(w, "  number", false);
        events_are("");
    }
    world_free(w);
}

fn set_path(t: &Tab, path: Option<&str>) {
    t.path.set(path.map(str::as_bytes));
}

/// gf and :e #: the file named, from the folder of the file and those above
/// in its project
fn named_files() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("test-vim-gf-XXXXXX");
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::create_dir_all(dir.join("src/sub")).unwrap();
    std::fs::create_dir_all(dir.join("inc.h")).unwrap(); // a folder: not a file
    for f in ["src/near.h", "src/sub/here.txt", "top.md"] {
        set_contents(dir.join(f), "x");
    }
    let d = dir.to_string_lossy().into_owned();
    let w = world_new(None, "near.h top.md:1 inc.h");
    let t = tabp(w, 0);
    set_path(&t, Some(&format!("{d}/src/sub/here.txt")));
    vim_activate(&t);
    let typed = |keys: &str| {
        for c in keys.chars() {
            assert_ne!(vim_handle_key(&t, c as c_uint, 0), 0, "{c}");
        }
    };
    let run_idles = || while gtk4::glib::MainContext::default().iteration(false) {};
    typed("gf");
    events_are(""); // from the main loop
    run_idles();
    events_are(&format!("[open near.h {d}/src/near.h]"));
    typed("Wgf");
    run_idles();
    events_are(&format!("[open top.md {d}/top.md]"));
    typed("Wgf");
    echo_is(w, "E447: Can't find file \"inc.h\" in path", true);
    run_idles();
    events_are("");
    std::fs::remove_dir_all(&dir).unwrap();
}

fn files() {
    if no_display() {
        return;
    }
    let w = world_new(None, "one\ntwo");
    let t = tabp(w, 0);
    // SAFETY: the world's app, tab, buffer and widgets
    unsafe {
        vim_activate(&t);
        // no file name
        ex(w, "w");
        echo_is(w, "E32: No file name", true);
        events_are("");
        let dir = tmp_dir("test-vim-XXXXXX");
        let d = dir.to_string_lossy().into_owned();
        ex(w, &format!("w {d}/new.txt"));
        events_are("[save ?]"); // (written by save as: the files changed)
        saved_as(w, &dir, "new.txt", "one\ntwo\n");
        ex(w, "saveas");
        echo_is(w, "E471: Argument required", true);
        ex(w, "saveas b.txt"); // by the file's folder
        events_are("[save ?]");
        saved_as(w, &dir, "b.txt", "one\ntwo\n");
        // with a path (the real save writes it)
        let a_path = dir.join("a.txt").to_string_lossy().into_owned();
        set_path(&t, Some(&a_path));
        editor_watch_retarget(&t); // (save as watched the file written)
        (*t).name.set(lookin::glib::take(gstr("a.txt")).as_deref());
        (*t).final_break.set(None); // (set by the write: Vim's fixeol)
        (*(*w).app).set_last_focused(None);
        ex(w, "w");
        events_are("[save t0]");
        assert!(crate::support::editor::is_tab((*(*w).app).last_focused(), &t));
        echo_is(w, "\"a.txt\" 2L, 8B written", false);
        assert_eq!(std::fs::read_to_string(&a_path).expect("written"), "one\ntwo\n");
        (*t).final_break.set(Some(c"\r\n"));
        ex(w, "w!");
        echo_is(w, "\"a.txt\" 2L, 9B written", false);
        events_are("[save t0]");
        (*t).final_break.set(None);
        // in a folder that does not exist: not written, the buffer still modified
        set_path(&t, Some("/nonexistent/dir/a.txt"));
        editor_watch_retarget(&t);
        g::gtk_text_buffer_set_modified((*w).buffer, 1);
        ex(w, "write");
        echo_is(w, "E212: Cannot open file for writing: /nonexistent/dir/a.txt", true);
        events_are("");
        set_path(&t, Some(&a_path));
        editor_watch_retarget(&t);
        ex(w, "wall");
        events_are("[save t0]");
        echo_is(w, "1 file written", false);
        ex(w, "wall"); // only what changed
        events_are("");
        echo_is(w, "0 files written", false);
        // update: only when modified
        ex(w, "update");
        events_are("");
        g::gtk_text_buffer_set_modified((*w).buffer, 1);
        ex(w, "update");
        events_are("[save t0]");
        // an empty file (no final line break: the write set one)
        replace_text(w, "");
        (*t).final_break.set(None);
        ex(w, "w");
        echo_is(w, "\"a.txt\" 0L, 0B written", false);
        events_are("[save t0]");
        replace_text(w, "x");
        g::gtk_text_buffer_set_modified((*w).buffer, 0);
        // quit: closed from the main loop (the real editor_close_tab(): it asks
        // for the buffer made modified meanwhile, answered Cancel)
        ex(w, "q");
        events_are("");
        idle_asking(w);
        events_are("[close a.txt]");
        g::gtk_text_buffer_set_modified((*w).buffer, 1);
        ex(w, "q");
        echo_is(w, "E37: No write since last change (add ! to override)", true);
        ex(w, "close");
        echo_is(w, "E37: No write since last change (add ! to override)", true);
        idle();
        events_are("");
        // a buffer tab (no file) closes
        (*t).is_buffer.set(true);
        let path = (*t).path.take();
        ex(w, "qall");
        idle_asking(w);
        events_are("[close a.txt]");
        (*t).path.set(path.as_deref());
        (*t).is_buffer.set(false);
        assert_ne!(g::gtk_text_buffer_get_modified((*w).buffer), 0);
        ex(w, "q!");
        assert_eq!(g::gtk_text_buffer_get_modified((*w).buffer), 0);
        idle_asking(w);
        events_are("[close a.txt]");
        // closed in the meantime: nothing
        ex(w, "q");
        crate::support::editor::list_remove(&(*(*w).app).editors, &t);
        idle();
        events_are("");
        crate::support::editor::list_push(&(*(*w).app).editors, &t);
        // wq / x
        ex(w, "x");
        idle_asking(w);
        events_are("[close a.txt]");
        ex(w, "wq");
        idle_asking(w);
        events_are("[save t0][close a.txt]");
        g::gtk_text_buffer_set_modified((*w).buffer, 1);
        ex(w, "xit");
        idle_asking(w);
        events_are("[save t0][close a.txt]");
        g::gtk_text_buffer_set_modified((*w).buffer, 1);
        ex(w, "xall");
        idle_asking(w);
        events_are("[save t0][close a.txt]");
        ex(w, "wqall"); // (nothing left to save)
        idle_asking(w);
        events_are("[close a.txt]");
        // not written: not closed
        set_path(&t, Some("/nonexistent/dir/a.txt"));
        editor_watch_retarget(&t);
        g::gtk_text_buffer_set_modified((*w).buffer, 1);
        ex(w, "wq");
        idle_asking(w);
        events_are("");
        echo_is(w, "E212: Cannot open file for writing: /nonexistent/dir/a.txt", true);
        // a copy: the tab keeps its file, its changes are still unsaved
        let c_path = dir.join("c.txt");
        ex(w, &format!("wq {d}/c.txt"));
        idle();
        events_are("[save t0]"); // (the files changed)
        echo_is(w, "E37: No write since last change (add ! to override)", true);
        assert_eq!(std::fs::read_to_string(&c_path).expect("written"), "x\n");
        assert_eq!(crate::support::text(&(*t).path).as_deref(), Some("/nonexistent/dir/a.txt"));
        assert_ne!(g::gtk_text_buffer_get_modified((*w).buffer), 0);
        // an existing file is kept, but with !
        replace_text(w, "one\ntwo\nthree");
        for cmd in ["w", "2,3w", "saveas"] {
            ex(w, &format!("{cmd} {d}/c.txt"));
            echo_is(w, "E13: File exists (add ! to override)", true);
        }
        assert_eq!(std::fs::read_to_string(&c_path).expect("kept"), "x\n");
        events_are("");
        ex(w, &format!("w! {d}/c.txt"));
        echo_is(w, "\"c.txt\" 3L, 14B written", false);
        assert_eq!(std::fs::read_to_string(&c_path).expect("written"), "one\ntwo\nthree\n");
        // a part of the text
        for (range, text) in [("1,2", "one\ntwo\n"), ("2,3", "two\nthree\n"), ("3", "three\n"), ("%", "one\ntwo\nthree\n")] {
            ex(w, &format!("{range}w! {d}/c.txt"));
            assert_eq!(std::fs::read_to_string(&c_path).expect("written"), text, "{range}");
        }
        events_are("[save t0][save t0][save t0][save t0][save t0]");
        ex(w, "1w!");
        echo_is(w, "E140: Part of the text: name another file to write it to", true);
        ex(w, "w !cat"); // to a command, not a file
        echo_is(w, "one\ntwo\nthree", false);
        ex(w, "wq !cat");
        echo_is(w, "E492: :wq !command and :w >>file are not supported", true);
        events_are("");
        ex(w, &format!("wq! {d}/c.txt"));
        idle_asking(w);
        events_are("[save t0][close a.txt]");
        replace_text(w, "x");
        g::gtk_text_buffer_set_modified((*w).buffer, 1);
        let _ = std::fs::remove_file(&c_path);
        let _ = std::fs::remove_file(&a_path);
        let _ = std::fs::remove_dir(&dir);
        set_path(&t, Some("/nonexistent/dir/a.txt"));
        editor_watch_retarget(&t);
        // split (the real editor_split_tab(): t0's notebook in the editor panel)
        in_panel(w);
        ex(w, "split");
        events_are("");
        idle();
        events_are("[split t0 down]");
        ex(w, "vsplit");
        idle();
        events_are("[split t0 right]");
        ex(w, "split other.txt");
        echo_is(w, "E488: Trailing characters (the split view shows this file)", true);
        idle();
        events_are("");
        ex(w, "split");
        crate::support::editor::list_remove(&(*(*w).app).editors, &t);
        idle();
        events_are("");
        crate::support::editor::list_push(&(*(*w).app).editors, &t);
        // only (the real editor_close_other_views()): none; two views made by
        // the editor, closed
        vecho(&t, Some(""));
        ex(w, "only");
        events_are("");
        echo_is(w, "Already only one window", false);
        editor_add_view((*w).app, &t, (*w).ed_nb.cast());
        editor_add_view((*w).app, &t, (*w).ed_nb.cast());
        assert_eq!((*(*w).app).editors.borrow().len() as u32, 3);
        g::gtk_widget_grab_focus((*t).view.ptr()); // (the engine back in t0's view)
        (*(*w).app).set_last_focused(Some(&t));
        vecho(&t, Some(""));
        ex(w, "only");
        events_are("");
        echo_is(w, "", false);
        assert!(made_view(w).is_none());
        // edit
        g::gtk_text_buffer_set_modified((*w).buffer, 1);
        ex(w, "e");
        echo_is(w, "E37: No write since last change (add ! to override)", true);
        ex(w, "e other.txt");
        events_are("[open other.txt /nonexistent/dir/other.txt]");
        ex(w, "e sub/x.c");
        events_are("[open x.c /nonexistent/dir/sub/x.c]");
        ex(w, "e /abs/y.txt");
        events_are("[open y.txt /abs/y.txt]");
        set_path(&t, None);
        ex(w, "e z.txt");
        events_are("[open z.txt /base/z.txt]");
        // tabs: the notebook of the tab's page steps
        let nb: *mut GtkWidget = go::g_object_ref_sink(g::gtk_notebook_new().cast()).cast();
        for _ in 0..3 {
            g::gtk_notebook_append_page(nb.cast(), g::gtk_label_new(c"p".as_ptr()), null_mut());
        }
        (*t).container.set_ptr(g::gtk_notebook_get_nth_page(nb.cast(), 1));
        g::gtk_notebook_set_current_page(nb.cast(), 1);
        ex(w, "tabnext");
        assert_eq!(g::gtk_notebook_get_current_page(nb.cast()), 2);
        ex(w, "tabprevious");
        ex(w, "tabprevious");
        assert_eq!(g::gtk_notebook_get_current_page(nb.cast()), 0);
        events_are("");
        (*t).container.clear();
        go::g_object_unref(nb.cast());
        // unknown; known to the engine but not done here
        ex(w, "nosuch");
        echo_is(w, "E492: Not an editor command: nosuch", true);
        events_are("");
        vecho(&t, Some(""));
        ex(w, "enew");
        echo_is(w, "E492: Not an editor command", true);
        vecho(&t, Some(""));
        ex(w, "help");
        echo_is(w, "E492: Not an editor command", true);
        events_are("");
    }
    world_free(w);
}

/// A modified tab of its own buffer, in the application's list (its
/// objects, which it does not hold)
fn other_tab(app: App, path: Option<&str>, name: &str, text: &str) -> (Tab, gtk4::TextBuffer, gtk4::Box) {
    let t = crate::support::editor::tab_new(app, path);
    t.name.set(Some(name.as_bytes()));
    let b = gtk4::TextBuffer::new(None);
    b.set_text(text);
    b.set_modified(true);
    let l = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    l.append(&gtk4::Image::new());
    l.append(&gtk4::Label::new(None));
    // SAFETY: live objects of the slots' types
    unsafe {
        t.buffer.set_ptr(b.as_ptr().cast());
        t.tab_label.set_ptr(l.as_ptr().cast());
    }
    crate::support::editor::list_push(&app.editors, &t);
    (t, b, l)
}

/// :wall, :qall and :wqall act on every editor tab of the workspace
fn all_tabs() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("test-vim-all-XXXXXX");
    let at = |n: &str| dir.join(n).to_string_lossy().into_owned();
    let read = |n: &str| std::fs::read_to_string(dir.join(n)).ok();
    let w = world_new(None, "one");
    let t = tabp(w, 0);
    let app = t.app.get().expect("the world's app");
    let own = tab_buffer(&t).expect("the world's buffer");
    set_path(&t, Some(&at("a.txt")));
    vim_activate(&t);
    let b = other_tab(app, Some(&at("b.txt")), "b.txt", "two\n");
    ex(w, "wall"); // t0 not modified: not written
    echo_is(w, "1 file written", false);
    assert_eq!((read("a.txt"), read("b.txt").as_deref()), (None, Some("two\n")));
    assert!(!b.1.is_modified());
    // one that cannot be written does not stop the others; none closes
    let c = other_tab(app, None, "c.txt", "three");
    own.set_modified(true);
    b.1.set_modified(true);
    ex(w, "wqall");
    echo_is(w, "E141: No file name for buffer c.txt", true);
    assert_eq!(read("a.txt").as_deref(), Some("one\n"));
    assert!(c.1.is_modified() && !b.1.is_modified() && !own.is_modified());
    ex(w, "qall");
    echo_is(w, "E162: No write since last change for buffer \"c.txt\" (add ! to override)", true);
    while gtk4::glib::MainContext::default().iteration(false) {}
    assert_eq!(app.editors.borrow().len(), 3);
    crate::support::editor::list_remove(&app.editors, &b.0);
    crate::support::editor::list_remove(&app.editors, &c.0);
    events_clear();
    world_free(w);
    let _ = std::fs::remove_file(dir.join("a.txt"));
    let _ = std::fs::remove_file(dir.join("b.txt"));
    let _ = std::fs::remove_dir(&dir);
}

fn strv_len(v: Option<Vec<Vec<u8>>>) -> c_int {
    v.map_or(0, |v| v.len() as c_int)
}

fn strv_at(v: Option<Vec<Vec<u8>>>, i: c_int) -> String {
    v.and_then(|v| v.get(i as usize).map(|s| String::from_utf8_lossy(s).into_owned())).unwrap_or_default()
}

fn cmdline() {
    if no_display() {
        return;
    }
    let w = world_new(None, "alpha beta\ngamma");
    let t = tabp(w, 0);
    let st = stp(w, 0);
    let ctrl = gdk::GDK_CONTROL_MASK;
    let shift = gdk::GDK_SHIFT_MASK;
    // SAFETY: the world's state and widgets
    unsafe {
        vim_activate(&t);
        // the prompt; Escape
        key(w, gdk::GDK_KEY_slash, 0);
        assert_eq!(label((*st).vim_cl_prompt.p()), "/");
        assert!(entry_focused(w, 0));
        assert!(cl_key(w, gdk::GDK_KEY_Tab, 0)); // no completion in a search
        assert_eq!(cl_text(w), "");
        assert!(!visible((*st).vim_wild_label.p()));
        cl_type(w, "gam");
        assert!(cl_key(w, gdk::GDK_KEY_Escape, 0));
        assert!(!visible((*st).vim_cl_entry.p()));
        assert!(focus(w) == (*t).view.ptr());
        assert_eq!(badge(w), "NORMAL");
        assert_eq!(cursor(w), 0);
        // Enter submits
        key(w, gdk::GDK_KEY_slash, 0);
        cl_type(w, "gam");
        cl_activate(w);
        assert_eq!(cursor(w), 11);
        // Ctrl+C, Ctrl+[ cancel; BackSpace on an empty line cancels
        key(w, gdk::GDK_KEY_colon, shift);
        assert_eq!(label((*st).vim_cl_prompt.p()), ":");
        assert!(cl_key(w, gdk::GDK_KEY_c, ctrl));
        assert!(!visible((*st).vim_cl_entry.p()));
        key(w, gdk::GDK_KEY_colon, shift);
        assert!(cl_key(w, gdk::GDK_KEY_bracketleft, ctrl));
        assert!(!visible((*st).vim_cl_entry.p()));
        key(w, gdk::GDK_KEY_colon, shift);
        cl_type(w, "x");
        assert!(!cl_key(w, gdk::GDK_KEY_BackSpace, 0));
        assert!(!cl_key(w, gdk::GDK_KEY_c, 0));
        assert!(!cl_key(w, gdk::GDK_KEY_bracketleft, 0));
        assert!(visible((*st).vim_cl_entry.p()));
        cl_type(w, "");
        assert!(cl_key(w, gdk::GDK_KEY_BackSpace, 0));
        assert!(!visible((*st).vim_cl_entry.p()));
        // losing the focus cancels
        key(w, gdk::GDK_KEY_colon, shift);
        cl_type(w, "set nu");
        g::gtk_widget_grab_focus((*t).view.ptr());
        assert!(!visible((*st).vim_cl_entry.p()));
        assert_eq!(badge(w), "NORMAL");
        events_are("");
        // Ctrl+U clears
        key(w, gdk::GDK_KEY_colon, shift);
        cl_type(w, "abc");
        assert!(cl_key(w, gdk::GDK_KEY_u, ctrl));
        assert_eq!(cl_text(w), "");
        assert!(visible((*st).vim_cl_entry.p()));
        // Tab: one match completes
        cl_type(w, "tabn");
        assert!(cl_key(w, gdk::GDK_KEY_Tab, 0));
        assert_eq!(cl_text(w), "tabnext");
        assert_eq!(cl_pos(w), 7);
        assert!((*st).vim_wild.is_none());
        // several: the wildmenu replaces the status line, Tab cycles
        cl_type(w, "w");
        assert!(cl_key(w, gdk::GDK_KEY_Tab, 0));
        assert!(!(*st).vim_wild.is_none());
        let n = strv_len((*st).vim_wild.clone());
        assert!(n > 1);
        assert_eq!((*st).vim_wild_orig.as_deref(), Some(&b"w"[..]));
        assert_eq!((*st).vim_wild_index, 0);
        let first = strv_at((*st).vim_wild.clone(), 0);
        assert_eq!(cl_text(w), first);
        let mut c = g::gtk_widget_get_first_child((*st).vim_statusline.p());
        while !c.is_null() {
            assert_eq!(visible(c), c == (*st).vim_wild_label.p());
            c = g::gtk_widget_get_next_sibling(c);
        }
        let shown = borrowed(g::gtk_label_get_label((*st).vim_wild_label.p().cast())).unwrap_or("").to_string();
        assert!(shown.contains("<span background="));
        assert!(shown.contains(&first));
        assert!(cl_key(w, gdk::GDK_KEY_Tab, 0));
        assert_eq!((*st).vim_wild_index, 1);
        assert_eq!(cl_text(w), strv_at((*st).vim_wild.clone(), 1));
        assert!(cl_key(w, gdk::GDK_KEY_ISO_Left_Tab, shift));
        assert_eq!((*st).vim_wild_index, 0);
        assert!(cl_key(w, gdk::GDK_KEY_Tab, shift));
        assert_eq!((*st).vim_wild_index, -1);
        assert_eq!(cl_text(w), "w"); // back to the text typed
        assert!(cl_key(w, gdk::GDK_KEY_Tab, shift));
        assert_eq!((*st).vim_wild_index, n - 1);
        assert!(cl_key(w, gdk::GDK_KEY_Tab, 0));
        assert_eq!((*st).vim_wild_index, -1);
        assert!(cl_key(w, gdk::GDK_KEY_Tab, 0));
        assert_eq!((*st).vim_wild_index, 0);
        // typing ends it: the status line comes back
        cl_type(w, "set");
        assert!((*st).vim_wild.is_none());
        assert!((*st).vim_wild_orig.is_none());
        let mut c = g::gtk_widget_get_first_child((*st).vim_statusline.p());
        while !c.is_null() {
            assert_eq!(visible(c), c != (*st).vim_wild_label.p());
            c = g::gtk_widget_get_next_sibling(c);
        }
        // completing an argument keeps the text before it
        cl_type(w, "set nu");
        cl_key(w, gdk::GDK_KEY_Tab, 0);
        assert!(cl_text(w).starts_with("set nu"));
        // history: commands run, by prefix, Up / Down / Ctrl+P / Ctrl+N
        cl_key(w, gdk::GDK_KEY_Escape, 0);
        ex(w, "set cc=10");
        ex(w, "set cc=20");
        ex(w, "noh");
        key(w, gdk::GDK_KEY_colon, shift);
        assert!(cl_key(w, gdk::GDK_KEY_Up, 0));
        assert_eq!(cl_text(w), "noh");
        assert_eq!(cl_pos(w), 3);
        assert!(cl_key(w, gdk::GDK_KEY_p, ctrl));
        assert_eq!(cl_text(w), "set cc=20");
        assert!(cl_key(w, gdk::GDK_KEY_n, ctrl));
        assert_eq!(cl_text(w), "noh");
        assert!(!cl_key(w, gdk::GDK_KEY_p, 0));
        cl_type(w, "se");
        assert!((*st).vim_hist_prefix.is_none());
        assert!(cl_key(w, gdk::GDK_KEY_Up, 0));
        assert_eq!((*st).vim_hist_prefix.as_deref(), Some("se"));
        assert_eq!(cl_text(w), "set cc=20");
        assert!(cl_key(w, gdk::GDK_KEY_Up, 0));
        assert_eq!(cl_text(w), "set cc=10");
        assert!(cl_key(w, gdk::GDK_KEY_Down, 0));
        assert_eq!(cl_text(w), "set cc=20");
        assert_eq!((*st).vim_hist_prefix.as_deref(), Some("se"));
        // a history step ends the wildmenu
        cl_type(w, "w");
        cl_key(w, gdk::GDK_KEY_Tab, 0);
        assert!(!(*st).vim_wild.is_none());
        cl_key(w, gdk::GDK_KEY_Up, 0);
        assert!((*st).vim_wild.is_none());
        // reopening drops the prefix
        cl_key(w, gdk::GDK_KEY_Escape, 0);
        key(w, gdk::GDK_KEY_colon, shift);
        assert!((*st).vim_hist_prefix.is_none());
        // Ctrl+R {register}: its text, one line
        cl_key(w, gdk::GDK_KEY_Escape, 0);
        keys(w, "gg");
        keys(w, "yw");
        key(w, gdk::GDK_KEY_colon, shift);
        cl_type(w, "s/");
        g::gtk_editable_set_position((*st).vim_cl_entry.p().cast(), -1);
        assert!(cl_key(w, gdk::GDK_KEY_r, ctrl));
        assert_ne!((*st).vim_cl_ctrl_r, 0);
        assert!(cl_key(w, gdk::GDK_KEY_quotedbl, shift));
        assert_eq!((*st).vim_cl_ctrl_r, 0);
        assert_eq!(cl_text(w), "s/alpha"); // trailing blanks dropped
        assert_eq!(cl_pos(w), 7);
        cl_key(w, gdk::GDK_KEY_Escape, 0);
        keys(w, "yy");
        key(w, gdk::GDK_KEY_colon, shift);
        cl_key(w, gdk::GDK_KEY_r, ctrl);
        cl_key(w, gdk::GDK_KEY_0, 0);
        assert_eq!(cl_text(w), "alpha beta"); // the line break dropped
        // an empty register, a modifier alone
        cl_type(w, "");
        cl_key(w, gdk::GDK_KEY_r, ctrl);
        assert!(cl_key(w, gdk::GDK_KEY_z, 0));
        assert_eq!(cl_text(w), "");
        cl_key(w, gdk::GDK_KEY_r, ctrl);
        assert!(cl_key(w, gdk::GDK_KEY_Shift_L, shift));
        assert_eq!((*st).vim_cl_ctrl_r, 0);
        // Ctrl+R Ctrl+W: the word under the cursor
        cl_key(w, gdk::GDK_KEY_Escape, 0);
        keys(w, "w");
        key(w, gdk::GDK_KEY_colon, shift);
        cl_key(w, gdk::GDK_KEY_r, ctrl);
        assert!(cl_key(w, gdk::GDK_KEY_w, ctrl));
        assert_eq!(cl_text(w), "beta");
        cl_key(w, gdk::GDK_KEY_Escape, 0);
        keys(w, "l");
        key(w, gdk::GDK_KEY_colon, shift);
        cl_type(w, "x ");
        g::gtk_editable_set_position((*st).vim_cl_entry.p().cast(), -1);
        cl_key(w, gdk::GDK_KEY_r, ctrl);
        cl_key(w, gdk::GDK_KEY_w, ctrl);
        assert_eq!(cl_text(w), "x beta"); // from the word start
        // without an engine: nothing
        cl_key(w, gdk::GDK_KEY_Escape, 0);
        vim_deactivate(&t);
        assert!(!cl_key(w, gdk::GDK_KEY_Escape, 0));
        cl_type(w, "abc");
        cl_activate(w);
    }
    world_free(w);
}

fn window_keys() {
    if no_display() {
        return;
    }
    let w = world_new(Some("/nonexistent/a.txt"), "abc");
    let t = tabp(w, 0);
    let st = stp(w, 0);
    let ctrl = gdk::GDK_CONTROL_MASK;
    let shift = gdk::GDK_SHIFT_MASK;
    // SAFETY: the world's state and buffer
    unsafe {
        in_panel(w); // (splits)
        vim_activate(&t);
        // Ctrl+W: only in Normal mode with nothing pending
        keys(w, "d");
        key(w, gdk::GDK_KEY_w, ctrl);
        assert_eq!((*st).vim_ctrl_w, 0);
        key(w, gdk::GDK_KEY_Escape, 0);
        keys(w, "i");
        key(w, gdk::GDK_KEY_w, ctrl);
        assert_eq!((*st).vim_ctrl_w, 0);
        key(w, gdk::GDK_KEY_Escape, 0);
        assert!(key(w, gdk::GDK_KEY_w, ctrl));
        assert_ne!((*st).vim_ctrl_w, 0);
        echo_is(w, "^W", false);
        // a modifier alone keeps it
        assert!(key(w, gdk::GDK_KEY_Control_L, ctrl));
        assert_ne!((*st).vim_ctrl_w, 0);
        // split keys, Ctrl held or not
        assert!(key(w, gdk::GDK_KEY_v, 0));
        assert_eq!((*st).vim_ctrl_w, 0);
        echo_is(w, "", false);
        idle();
        events_are("[split t0 right]");
        key(w, gdk::GDK_KEY_w, ctrl);
        key(w, gdk::GDK_KEY_s, ctrl);
        idle();
        events_are("[split t0 down]");
        key(w, gdk::GDK_KEY_w, ctrl);
        key(w, gdk::GDK_KEY_S, shift);
        idle();
        events_are("[split t0 down]");
        key(w, gdk::GDK_KEY_w, ctrl);
        key(w, gdk::GDK_KEY_V, ctrl);
        idle();
        events_are("[split t0 right]");
        key(w, gdk::GDK_KEY_w, ctrl);
        key(w, gdk::GDK_KEY_o, 0);
        events_are("");
        echo_is(w, "Already only one window", false);
        // q: like :q
        key(w, gdk::GDK_KEY_w, ctrl);
        key(w, gdk::GDK_KEY_q, 0);
        idle_asking(w);
        events_are("[close a.txt]");
        g::gtk_text_buffer_set_modified((*w).buffer, 1);
        key(w, gdk::GDK_KEY_w, ctrl);
        key(w, gdk::GDK_KEY_q, ctrl);
        echo_is(w, "E37: No write since last change (add ! to override)", true);
        idle();
        events_are("");
        // Alt: not a split key
        key(w, gdk::GDK_KEY_w, ctrl);
        assert!(key(w, gdk::GDK_KEY_v, gdk::GDK_ALT_MASK));
        assert_eq!((*st).vim_ctrl_w, 0);
        idle();
        events_are("");
        // panels, closing the tab
        key(w, gdk::GDK_KEY_w, ctrl);
        key(w, gdk::GDK_KEY_w, 0);
        events_are("[next panel]");
        key(w, gdk::GDK_KEY_w, ctrl);
        key(w, gdk::GDK_KEY_W, shift);
        events_are("[prev panel]");
        key(w, gdk::GDK_KEY_w, ctrl);
        key(w, gdk::GDK_KEY_c, 0);
        events_are("");
        idle_asking(w);
        events_are("[close a.txt]"); // asks itself, modified or not
        // an unknown key ends it
        key(w, gdk::GDK_KEY_w, ctrl);
        vecho(&t, Some("^W"));
        assert!(key(w, gdk::GDK_KEY_z, 0));
        assert_eq!((*st).vim_ctrl_w, 0);
        echo_is(w, "", false);
        events_are("");
        text_is(w, "abc");
        // Ctrl+Space in Insert: completion, not the engine
        keys(w, "i");
        assert!(key(w, gdk::GDK_KEY_space, ctrl));
        text_is(w, "abc");
        assert!(!key(w, gdk::GDK_KEY_space, 0)); // typed by the view
        let shifted = key(w, gdk::GDK_KEY_space, ctrl | shift);
        assert!(!shifted); // not completion: the engine's (none)
        key(w, gdk::GDK_KEY_Escape, 0);
    }
    world_free(w);
}

fn grab(t: &Tab) {
    // SAFETY: a tab's view
    unsafe { g::gtk_widget_grab_focus((*t).view.ptr()) };
}

fn shared() {
    if no_display() {
        return;
    }
    let w = world_new(Some("/nonexistent/a.txt"), "one\ntwo");
    // SAFETY: the world's views, states and buffer
    unsafe {
        add_view(w, true);
        let t0 = tabp(w, 0);
        let t1 = tabp(w, 1);
        vim_activate(&t0);
        let e = eng(&(&(*w).st[0]).vim);
        vim_activate(&t1);
        assert!(eng(&(&(*w).st[1]).vim) == e); // one engine for the buffer
        assert!(std::rc::Rc::ptr_eq(&host(&t0), &t1));
        // the focused view hosts it, and shows its state
        key_on(w, 1, gdk::GDK_KEY_i, 0);
        assert_eq!(label((&(*w).st[1]).vim_sl_mode.p()), "INSERT");
        assert_eq!(label((&(*w).st[0]).vim_sl_mode.p()), "NORMAL");
        grab(&t0);
        assert!(std::rc::Rc::ptr_eq(&host(&t0), &t0));
        assert_eq!(label((&(*w).st[0]).vim_sl_mode.p()), "INSERT");
        grab(&t1);
        assert!(std::rc::Rc::ptr_eq(&host(&t0), &t1));
        key_on(w, 1, gdk::GDK_KEY_Escape, 0);
        // a view of a split file closes without asking (the command line opens
        // in the host view)
        grab(&t0);
        g::gtk_text_buffer_set_modified((*w).buffer, 1);
        ex(w, "q");
        assert_ne!(g::gtk_text_buffer_get_modified((*w).buffer), 0);
        idle_asking(w); // (the other view out of the list: it asks)
        events_are("[close a.txt]");
        ex(w, "q!");
        assert_ne!(g::gtk_text_buffer_get_modified((*w).buffer), 0); // the other view keeps the changes
        idle_asking(w);
        events_are("[close a.txt]");
        // activating a view again keeps the shared engine
        vim_activate(&t0);
        assert!(eng(&(&(*w).st[0]).vim) == e);
        // the host view goes: the other one hosts it
        vim_deactivate(&t1);
        assert!((&(*w).st[1]).vim.is_none());
        assert!(eng(&(&(*w).st[0]).vim) == e);
        assert!(std::rc::Rc::ptr_eq(&host(&t0), &t0));
        keys(w, "x");
        text_is(w, "ne\ntwo");
        // a view that is not the host goes: the host stays
        vim_activate(&t1);
        assert!(eng(&(&(*w).st[1]).vim) == e);
        grab(&t0);
        assert!(std::rc::Rc::ptr_eq(&host(&t0), &t0));
        vim_free(&t1);
        assert!((&(*w).st[1]).vim.is_none());
        assert!(std::rc::Rc::ptr_eq(&host(&t0), &t0));
        // three views, the host not the newest: it stays the host
        add_view(w, true);
        let t2 = tabp(w, 2);
        vim_activate(&t1);
        vim_activate(&t2);
        assert!(eng(&(&(*w).st[2]).vim) == e);
        grab(&t0);
        assert!(std::rc::Rc::ptr_eq(&host(&t0), &t0));
        vim_deactivate(&t2);
        assert!(std::rc::Rc::ptr_eq(&host(&t0), &t0));
        // the host goes: the newest left hosts it
        vim_activate(&t2);
        grab(&t0);
        vim_deactivate(&t0);
        assert!(std::rc::Rc::ptr_eq(&host(&t0), &t2));
        vim_activate(&t0);
        vim_deactivate(&t2);
        vim_deactivate(&t1);
        assert!(std::rc::Rc::ptr_eq(&host(&t0), &t0));
        // the last one: a new engine afterwards
        vim_deactivate(&t0);
        assert!((&(*w).st[0]).vim.is_none());
        assert!(go::g_object_get_data((*w).buffer.cast(), c"vim-shared-engine".as_ptr()).is_null());
        vim_activate(&t1);
        assert!(!(&(*w).st[1]).vim.is_none());
        vim_activate(&t0);
        assert!(eng(&(&(*w).st[0]).vim) == eng(&(&(*w).st[1]).vim));
        // vim_free drops the wildmenu and the history prefix
        key_on(w, 0, gdk::GDK_KEY_colon, gdk::GDK_SHIFT_MASK);
        cl_type(w, "w");
        cl_key(w, gdk::GDK_KEY_Up, 0);
        cl_key(w, gdk::GDK_KEY_Tab, 0);
        vim_free(&t0);
        assert!((&(*w).st[0]).vim_wild.is_none());
        assert!((&(*w).st[0]).vim_wild_orig.is_none());
        assert!((&(*w).st[0]).vim_hist_prefix.is_none());
        vim_free(&t0);
    }
    world_free(w);
}

/// Wait (5 s at most) until the view is laid out and its lines measured
fn laid_out(w: *mut World) -> bool {
    // SAFETY: the world's scroll; the default main context
    unsafe {
        let adj = g::gtk_scrolled_window_get_vadjustment((&(*w).tab[0]).scroll.ptr().cast());
        let end = glib::ffi::g_get_monotonic_time() + 5 * glib::ffi::G_USEC_PER_SEC as i64;
        while glib::ffi::g_get_monotonic_time() < end {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
            if g::gtk_adjustment_get_page_size(adj) > 0.0
                && g::gtk_adjustment_get_upper(adj) > g::gtk_adjustment_get_page_size(adj) * 2.0
            {
                return true;
            }
            glib::ffi::g_usleep(1000);
        }
    }
    false
}

/// The main loop run for a while (the view laid out again after a move)
fn settle() {
    // SAFETY: the default main context
    unsafe {
        let end = glib::ffi::g_get_monotonic_time() + glib::ffi::G_USEC_PER_SEC as i64 / 5;
        while glib::ffi::g_get_monotonic_time() < end {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
            glib::ffi::g_usleep(1000);
        }
    }
}

/// The adjustment's value once near target (scroll_to_mark waits for a
/// frame), 5 s at most
fn value_near(adj: *mut g::GtkAdjustment, target: f64) -> f64 {
    // SAFETY: an adjustment; the default main context
    unsafe {
        let end = glib::ffi::g_get_monotonic_time() + 5 * glib::ffi::G_USEC_PER_SEC as i64;
        while glib::ffi::g_get_monotonic_time() < end && (g::gtk_adjustment_get_value(adj) - target).abs() > 1.0 {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
            glib::ffi::g_usleep(1000);
        }
        g::gtk_adjustment_get_value(adj)
    }
}

/// `g_assert_cmpfloat_with_epsilon`: the difference strictly below epsilon
#[track_caller]
fn assert_near(a: f64, b: f64, epsilon: f64) {
    assert!((if a > b { a - b } else { b - a }) < epsilon, "{a} != {b} +- {epsilon}");
}

fn scroll() {
    if no_display() {
        return;
    }
    let mut text = String::new();
    for i in 0..60 {
        text.push_str(&format!("{}line {i}", if i > 0 { "\n" } else { "" }));
    }
    let w = world_new(None, &text);
    let t = tabp(w, 0);
    // SAFETY: the world's view, scroll and buffer
    unsafe {
        let v: *mut g::GtkTextView = (*t).view.ptr().cast();
        let adj = g::gtk_scrolled_window_get_vadjustment((*t).scroll.ptr().cast());
        vim_activate(&t);
        if !laid_out(w) {
            skip("the view was not laid out");
            world_free(w);
            return;
        }
        let mut it = iter();
        let (mut y, mut h): (c_int, c_int) = (0, 0);
        g::gtk_text_buffer_get_start_iter((*w).buffer, &mut it);
        g::gtk_text_view_get_line_yrange(v, &it, &mut y, &mut h);
        assert!(h > 0);
        // the whole buffer measured: a scroll is then done at once (else it
        // waits, and the next one asked replaces it)
        let end = glib::ffi::g_get_monotonic_time() + 5 * glib::ffi::G_USEC_PER_SEC as i64;
        while glib::ffi::g_get_monotonic_time() < end && g::gtk_adjustment_get_upper(adj) < (60 * h) as f64 {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
            glib::ffi::g_usleep(1000);
        }
        assert!(g::gtk_adjustment_get_upper(adj) >= (60 * h) as f64);
        assert_eq!(g::gtk_adjustment_get_value(adj), 0.0);
        // Ctrl+E / Ctrl+Y: one line, counts, clamped at the top
        key(w, gdk::GDK_KEY_e, gdk::GDK_CONTROL_MASK);
        assert_eq!(g::gtk_adjustment_get_value(adj), h as f64);
        keys(w, "3");
        key(w, gdk::GDK_KEY_e, gdk::GDK_CONTROL_MASK);
        assert_eq!(g::gtk_adjustment_get_value(adj), (4 * h) as f64);
        key(w, gdk::GDK_KEY_y, gdk::GDK_CONTROL_MASK);
        assert_eq!(g::gtk_adjustment_get_value(adj), (3 * h) as f64);
        keys(w, "9");
        key(w, gdk::GDK_KEY_y, gdk::GDK_CONTROL_MASK);
        assert_eq!(g::gtk_adjustment_get_value(adj), 0.0);
        // clamped at the bottom
        keys(w, "99");
        key(w, gdk::GDK_KEY_e, gdk::GDK_CONTROL_MASK);
        let max = g::gtk_adjustment_get_upper(adj) - g::gtk_adjustment_get_page_size(adj);
        assert_eq!(g::gtk_adjustment_get_value(adj), max);
        keys(w, "99");
        key(w, gdk::GDK_KEY_y, gdk::GDK_CONTROL_MASK);
        assert_eq!(g::gtk_adjustment_get_value(adj), 0.0);
        // H / L: the first and last lines wholly visible
        g::gtk_adjustment_set_value(adj, (10 * h + h / 2) as f64);
        while glib::ffi::g_main_context_iteration(null_mut(), 0) != 0 {}
        keys(w, "H");
        vim_cursor_get(&t, &mut it);
        assert_eq!(g::gtk_text_iter_get_line(&it), 11);
        keys(w, "L");
        vim_cursor_get(&t, &mut it);
        let mut r: gdk::GdkRectangle = std::mem::zeroed();
        g::gtk_text_view_get_visible_rect(v, &mut r);
        let mut top: c_int = 0;
        g::gtk_text_view_get_line_yrange(v, &it, &mut top, &mut h);
        assert!(top + h <= r.y + r.height);
        let mut next = it;
        g::gtk_text_iter_forward_line(&mut next);
        let (mut ntop, mut nh): (c_int, c_int) = (0, 0);
        g::gtk_text_view_get_line_yrange(v, &next, &mut ntop, &mut nh);
        assert!(ntop + nh > r.y + r.height);
        // zt: the cursor line at the top
        keys(w, "20G");
        settle();
        keys(w, "zt");
        vim_cursor_get(&t, &mut it);
        assert_eq!(g::gtk_text_iter_get_line(&it), 19);
        g::gtk_text_view_get_line_yrange(v, &it, &mut top, &mut h);
        assert_near(value_near(adj, top as f64), top as f64, 1.0);
        // zb: at the bottom
        settle();
        keys(w, "zb");
        let page = g::gtk_adjustment_get_page_size(adj);
        assert_near(value_near(adj, (top + h) as f64 - page) + page, (top + h) as f64, 1.0);
        // Text not measured again yet: the scroll waits, and is not lost to the
        // one that keeps the cursor on screen after each command
        settle();
        g::gtk_text_buffer_get_end_iter((*w).buffer, &mut it);
        g::gtk_text_buffer_insert((*w).buffer, &mut it, c" end".as_ptr(), -1);
        keys(w, "zt");
        assert_near(value_near(adj, top as f64), top as f64, 1.0);
        settle();
        g::gtk_text_buffer_get_end_iter((*w).buffer, &mut it);
        g::gtk_text_buffer_insert((*w).buffer, &mut it, c" end".as_ptr(), -1);
        keys(w, "zb");
        assert_near(value_near(adj, (top + h) as f64 - page) + page, (top + h) as f64, 1.0);
        // 'scrolloff': a line more on each side (four are on screen)
        settle();
        ex(w, "set so=1");
        for (typed, value) in [
            ("zt", (top - h) as f64),
            ("kkk", (top - 4 * h) as f64),
            ("zb", (top - h) as f64 - page),
            ("j", top as f64 - page),
        ] {
            keys(w, typed);
            // Where the scroll stops, not only passes
            settle();
            settle();
            assert_near(g::gtk_adjustment_get_value(adj), value, 1.0);
        }
        keys(w, "gg");
        assert_near(value_near(adj, 0.0), 0.0, 1.0);
    }
    world_free(w);
}

/// The completions shown: "< " when some are hidden before, " >" after
unsafe fn wild_check(st: *mut EditorModeState) {
    let n = strv_len((*st).vim_wild.clone());
    let shown = label((*st).vim_wild_label.p());
    let left = shown.starts_with("< ");
    let right = shown.ends_with(" >");
    let body = &shown[if left { 2 } else { 0 }..shown.len() - if right { 2 } else { 0 }];
    let items: Vec<&str> = body.split("  ").collect();
    let k = items.len() as c_int;
    assert!(k > 0);
    // the items shown are a run of the completions, the current one in it
    let mut first = -1;
    let mut i = 0;
    while i < n && first < 0 {
        if strv_at((*st).vim_wild.clone(), i) == items[0] {
            first = i;
        }
        i += 1;
    }
    assert!(first >= 0);
    for i in 0..k {
        assert_eq!(items[i as usize], strv_at((*st).vim_wild.clone(), first + i));
    }
    assert_eq!(left, first > 0);
    assert_eq!(right, first + k < n);
    if (*st).vim_wild_index >= 0 {
        assert!((*st).vim_wild_index >= first);
        assert!((*st).vim_wild_index < first + k);
        let hl = format!(">{}</span>", strv_at((*st).vim_wild.clone(), (*st).vim_wild_index));
        assert!(borrowed(g::gtk_label_get_label((*st).vim_wild_label.p().cast())).unwrap_or("").contains(&hl));
    }
}

fn wildmenu() {
    if no_display() {
        return;
    }
    let w = world_new(None, "abc");
    let st = stp(w, 0);
    // SAFETY: the world's state and widgets
    unsafe {
        vim_activate(&tabp(w, 0));
        let end = glib::ffi::g_get_monotonic_time() + 5 * glib::ffi::G_USEC_PER_SEC as i64;
        while glib::ffi::g_get_monotonic_time() < end && g::gtk_widget_get_width((*st).vim_statusline.p()) <= 0 {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
            glib::ffi::g_usleep(1000);
        }
        if g::gtk_widget_get_width((*st).vim_statusline.p()) <= 0 {
            skip("the status line was not laid out");
            world_free(w);
            return;
        }
        key(w, gdk::GDK_KEY_colon, gdk::GDK_SHIFT_MASK);
        cl_type(w, "");
        cl_key(w, gdk::GDK_KEY_Tab, 0);
        assert!(!(*st).vim_wild.is_none());
        let n = strv_len((*st).vim_wild.clone());
        assert!(n > 20); // more than the line holds
        wild_check(st);
        assert!(!label((*st).vim_wild_label.p()).starts_with("< "));
        assert!(label((*st).vim_wild_label.p()).ends_with(" >"));
        // forward to the end, the window following
        for i in 1..n {
            cl_key(w, gdk::GDK_KEY_Tab, 0);
            assert_eq!((*st).vim_wild_index, i);
            wild_check(st);
        }
        assert!(label((*st).vim_wild_label.p()).starts_with("< "));
        // the text typed (no current one), then the first again: back left
        cl_key(w, gdk::GDK_KEY_Tab, 0);
        assert_eq!((*st).vim_wild_index, -1);
        cl_key(w, gdk::GDK_KEY_Tab, 0);
        assert_eq!((*st).vim_wild_index, 0);
        wild_check(st);
        assert_eq!((*st).vim_wild_first, 0);
        assert!(!label((*st).vim_wild_label.p()).starts_with("< "));
        // backward from the end
        cl_key(w, gdk::GDK_KEY_ISO_Left_Tab, gdk::GDK_SHIFT_MASK);
        cl_key(w, gdk::GDK_KEY_ISO_Left_Tab, gdk::GDK_SHIFT_MASK);
        assert_eq!((*st).vim_wild_index, n - 1);
        for i in (0..=n - 2).rev() {
            cl_key(w, gdk::GDK_KEY_ISO_Left_Tab, gdk::GDK_SHIFT_MASK);
            assert_eq!((*st).vim_wild_index, i);
            wild_check(st);
        }
    }
    world_free(w);
}

fn cmdline_text() {
    if no_display() {
        return;
    }
    let w = world_new(Some("/nonexistent/dir/a.txt"), "alpha beta\ngamma");
    let t = tabp(w, 0);
    let st = stp(w, 0);
    // SAFETY: the world's state and widgets
    unsafe {
        vim_activate(&t);
        // ':' from Visual mode: the range typed, the cursor after it
        keys(w, "vl");
        key(w, gdk::GDK_KEY_colon, gdk::GDK_SHIFT_MASK);
        assert_eq!(cl_text(w), "'<,'>");
        assert_eq!(cl_pos(w), 5);
        assert_eq!(g::gtk_editable_get_selection_bounds((*st).vim_cl_entry.p().cast(), null_mut(), null_mut()), 0);
        assert_eq!((*st).vim_cl_setting, 0);
        cl_key(w, gdk::GDK_KEY_Escape, 0);
        key(w, gdk::GDK_KEY_Escape, 0);
        // the file name the engine shows: the path
        key(w, gdk::GDK_KEY_g, gdk::GDK_CONTROL_MASK);
        assert!(label((*st).vim_cl_echo.p()).starts_with("\"/nonexistent/dir/a.txt\""));
        set_path(&t, None);
        key(w, gdk::GDK_KEY_g, gdk::GDK_CONTROL_MASK);
        assert!(label((*st).vim_cl_echo.p()).starts_with("\"a.txt\""));
        // a search typed moves the cursor; Ctrl+U takes it back
        let origin = cursor(w);
        key(w, gdk::GDK_KEY_slash, 0);
        cl_type(w, "gam");
        assert_eq!(cursor(w), 11);
        cl_key(w, gdk::GDK_KEY_u, gdk::GDK_CONTROL_MASK);
        assert_eq!(cursor(w), origin);
        cl_key(w, gdk::GDK_KEY_Escape, 0);
    }
    world_free(w);
}

fn disk_changed() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("test_editor_vim-XXXXXX");
    let path = dir.join("a.txt").to_string_lossy().into_owned();
    set_contents(&path, "one\ntwo\n");
    // the world keeps the path for its views: leaked for the case (as the C
    // kept its string until the end)
    let leaked: &'static str = Box::leak(path.clone().into_boxed_str());
    let w = world_new(Some(leaked), "one\ntwo");
    let t = tabp(w, 0);
    // SAFETY: the world's tab and app
    unsafe {
        (*t).final_break.set(Some(c"\n"));
        vim_activate(&t);
        editor_watch_record(&t);
        ex(w, "w");
        events_are("[save t0]");
        // changed on disk: :w refuses, :w! writes
        set_contents(&path, "one\nTWO and more\n");
        ex(w, "w");
        events_are("");
        echo_is(w, "WARNING: The file has been changed since reading it!!! (use :w! to override)", true);
        ex(w, "w!");
        events_are("[save t0]");
        echo_is(w, "\"a.txt\" 2L, 8B written", false);
        // (written: the disk matches; changed again)
        set_contents(&path, "changed again\n");
        ex(w, "wq");
        idle();
        events_are("");
        ex(w, "wq!");
        idle_asking(w);
        events_are("[save t0][close a.txt]");
        editor_watch_free((*w).app);
    }
    world_free(w);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}
