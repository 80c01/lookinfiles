//! Unit tests of diff_tab (rust/lookin/src/preview/diff_tab.rs): the file
//! selected for compare (its notice), Diff tabs of two texts (titles,
//! headers, stats, hunk counter, buttons; identical texts), hunk navigation
//! by buttons and keys (]c, [c, Alt+Down/Up, M-n/M-p), Split / Unified,
//! Swap, of two files (errors: missing, binary, too large; Latin-1
//! converted), against Git HEAD (a temporary repository made with git:
//! working tree, buffer text, outside a repository), Refresh and F5 after a
//! change on disk, Edit / Enter opening the file at the line (the editor's
//! open hook: a stand-in tab), the views scrolled together, closing (Ctrl+W
//! by focus or by the page shown, middle click, a tab closed while it
//! compares), the workspaces (hidden, shown, removed). Every comparison is
//! polled for (up to 10 s). Needs a display: skipped without one.

use crate::support::diff_tab_spy::{find as diff_tab_spy_find, label as label_text, side as diff_tab_spy_side,
                                   stats as diff_tab_spy_stats, text as diff_tab_spy_text, wait as diff_tab_spy_wait};
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, owned, setenv, skip, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_free, app_events_subscribe, app_notice_get};
use lookin::core::app_types::{AppData, EditorTab, VirtualLayout};
use lookin::editor::editor::editor_set_open_hook;
use lookin::preview::diff_tab::{diff_tab_close_shown, diff_tab_free, diff_tab_is_page, diff_tab_open_files, diff_tab_open_head,
                                diff_tab_open_texts, diff_tab_select_for_compare, diff_tab_selected_for_compare,
                                diff_tab_workspace_hidden, diff_tab_workspace_removed, diff_tab_workspace_shown};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, CString};
use std::ptr::{null, null_mut};
use lookin::core::app_events::APP_EVENT_STATUS_CHANGED;

pub const SUITE: Suite = Suite {
    name: "diff_tab",
    display: true,
    cases: &[
        ("select", select),
        ("texts", texts),
        ("files", files),
        ("head", head),
        ("scroll", scroll),
        ("close", close),
        ("workspaces", workspaces),
    ],
    init: Some(init),
    fini: Some(fini),
};


thread_local! {
    /// The folder of the test's files
    static TMP: RefCell<String> = const { RefCell::new(String::new()) };
    /// The editor's openings and the notices, in order
    static OPENED: RefCell<String> = const { RefCell::new(String::new()) };
}

fn tmp() -> String {
    TMP.with_borrow(|t| t.clone())
}

fn opened() -> String {
    OPENED.with_borrow(|o| o.clone())
}

fn clear_opened() {
    OPENED.with_borrow_mut(|o| o.clear());
}

fn init() {
    setenv("LANGUAGE", "C");
    let t = tmp_dir("diff_tab-XXXXXX").to_str().unwrap().to_string();
    let data = format!("{t}/.data");
    setenv("XDG_DATA_HOME", &data);
    setenv("XDG_CONFIG_HOME", &data);
    setenv("GIT_CONFIG_NOSYSTEM", "1");
    TMP.set(t);
    // SAFETY: a hook of the right type, for the process
    unsafe { editor_set_open_hook(Some(on_open)) };
}

fn fini() {
    let _ = std::process::Command::new("rm").args(["-rf", &tmp()]).status();
}

type W = *mut g::GtkWidget;

/// The editor: a stand-in tab per file (300 lines, no view), the opening noted
unsafe extern "C" fn on_open(app: *mut AppData, name: *const c_char, full: *const c_char, _dedicated: c_int)
                             -> c_int {
    // SAFETY (whole function): the app and two strings of the caller
    unsafe {
        OPENED.with_borrow_mut(|o| o.push_str(&format!("[open {}]", borrowed(name).unwrap())));
        let mut l = (*app).editors;
        while !l.is_null() {
            if glib::g_strcmp0((*((*l).data as *mut EditorTab)).path.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr), full) == 0 {
                return 1;
            }
            l = (*l).next;
        }
        let t = crate::support::editor::tab_new(app, None);
        (*t).name.set(lookin::glib::take(glib::g_strdup(name)).as_deref());
        (*t).path.set(lookin::glib::take(glib::g_strdup(full)).as_deref());
        (*t).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        let mut s = String::new();
        for i in 0..300 {
            s.push_str(&format!("line {i}\n"));
        }
        let c = cstr(&s);
        g::gtk_text_buffer_set_text((*t).buffer.ptr(), c.as_ptr(), -1);
        (*app).editors = glib::g_list_append((*app).editors, t.cast());
    }
    1
}

/// The stand-in tabs of the app
fn editor_tabs(w: &World) -> Vec<*mut EditorTab> {
    let mut out = Vec::new();
    // SAFETY: the app's list of stand-in tabs
    unsafe {
        let mut l = (*w.app).editors;
        while !l.is_null() {
            out.push((*l).data as *mut EditorTab);
            l = (*l).next;
        }
    }
    out
}

fn tab_name(t: *mut EditorTab) -> Option<String> {
    // SAFETY: a stand-in tab
    unsafe { crate::support::text(&(*t).name) }
}

/// The cursor line of the stand-in tab of name, -1 without one
fn editor_line(w: &World, name: &str) -> c_int {
    for t in editor_tabs(w) {
        if tab_name(t).as_deref() == Some(name) {
            // SAFETY: a stand-in tab's buffer
            unsafe {
                let mut it: g::GtkTextIter = std::mem::zeroed();
                g::gtk_text_buffer_get_iter_at_mark((*t).buffer.ptr(), &mut it, g::gtk_text_buffer_get_insert((*t).buffer.ptr()));
                return g::gtk_text_iter_get_line(&it);
            }
        }
    }
    -1
}

/// The stand-in tab of name put on line
fn set_editor_line(w: &World, name: &str, line: c_int) {
    for t in editor_tabs(w) {
        if tab_name(t).as_deref() == Some(name) {
            // SAFETY: a stand-in tab's buffer
            unsafe {
                let mut it: g::GtkTextIter = std::mem::zeroed();
                g::gtk_text_buffer_get_iter_at_line((*t).buffer.ptr(), &mut it, line);
                g::gtk_text_buffer_place_cursor((*t).buffer.ptr(), &it);
            }
        }
    }
}

unsafe extern "C" fn on_status(app: *mut AppData) {
    // SAFETY: the app; its notice
    let notice = unsafe { borrowed(app_notice_get(app, null_mut(), null_mut())) }.unwrap_or("(null)").to_string();
    OPENED.with_borrow_mut(|o| o.push_str(&format!("[notice {notice}]")));
}

struct World {
    app: *mut AppData,
    win: W,
    /// an entry outside the tabs
    other: W,
}

fn now() -> i64 {
    // SAFETY: a plain GLib call
    unsafe { glib::g_get_monotonic_time() }
}

fn spin(ms: i64) {
    let end = now() + ms * 1000;
    while now() < end {
        if !iterate(false) {
            // SAFETY: a plain GLib call
            unsafe { glib::g_usleep(1000) };
        }
    }
}

fn world() -> World {
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    let w = unsafe {
        let app: *mut AppData = crate::support::app::app_new();
        let win = g::gtk_window_new();
        let other = g::gtk_entry_new();
        (*app).window.set_ptr(win.cast());
        (*app).num_workspaces.set(2);
        g::gtk_window_set_default_size(win.cast(), 900, 500);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        (*app).viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_widget_set_hexpand((*app).viewer_box.ptr(), 1);
        crate::support::app::with_notebook(app);
        g::gtk_widget_set_vexpand((*app).notebook.ptr(), 1);
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), g::gtk_label_new(c"preview".as_ptr()),
                                    g::gtk_label_new(c"Preview".as_ptr()));
        g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
        g::gtk_box_append(bx.cast(), (*app).viewer_box.ptr());
        // hidden: the tabs go to the preview
        (*app).editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_widget_set_visible((*app).editor_box.ptr(), 0);
        g::gtk_box_append(bx.cast(), (*app).editor_box.ptr());
        g::gtk_box_append(bx.cast(), other);
        g::gtk_window_set_child(win.cast(), bx);
        g::gtk_window_present(win.cast());
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status));
        World { app, win, other }
    };
    clear_opened();
    w
}

fn diff_pages(w: &World) -> *mut glib::GPtrArray {
    // SAFETY: the app
    unsafe { (*w.app).diff_pages.cast() }
}

fn diff_pages_len(w: &World) -> c_uint {
    let p = diff_pages(w);
    // SAFETY: a live array
    unsafe { (*p).len }
}

fn ws(w: &World, k: usize) -> *mut VirtualLayout {
    // SAFETY: the app's workspaces, indexed in bounds
    unsafe { &mut (&mut (*w.app).workspaces)[k] }
}

fn ws_pages(w: &World, k: usize) -> *mut glib::GPtrArray {
    // SAFETY: a workspace of the app
    unsafe { (*ws(w, k)).diff_pages.cast() }
}

fn world_free(w: World) {
    // SAFETY: the world's app and window; the stand-in tabs and the app
    // freed once
    unsafe {
        for k in 0..2 {
            let p = ws_pages(&w, k);
            if !p.is_null() {
                glib::g_ptr_array_unref(p);
                (*ws(&w, k)).diff_pages = null_mut();
            }
        }
        g::gtk_window_destroy(w.win.cast());
        spin(20);
        let p = diff_pages(&w);
        if !p.is_null() {
            for i in 0..(*p).len as usize {
                assert!(g::gtk_widget_get_parent(*(*p).pdata.add(i) as W).is_null()); // closed
            }
            glib::g_ptr_array_unref(p);
            (*w.app).diff_pages = null_mut();
        }
        for t in editor_tabs(&w) {
            gobject::g_object_unref((*t).buffer.ptr().cast());
            (*t).name.clear();
            (*t).path.clear();
            drop(Box::from_raw(t));
        }
        glib::g_list_free((*w.app).editors);
        app_events_free(w.app);
    }
}

fn path_of(name: &str) -> String {
    format!("{}/{}", tmp(), name)
}

fn put(name: &str, data: &[u8]) {
    std::fs::write(path_of(name), data).unwrap();
}

fn notebook(w: &World) -> *mut g::GtkNotebook {
    // SAFETY: the app
    unsafe { (*w.app).notebook.ptr().cast() }
}

fn n_pages(w: &World) -> c_int {
    // SAFETY: a live notebook
    unsafe { g::gtk_notebook_get_n_pages(notebook(w)) }
}

fn nth_page(w: &World, n: c_int) -> W {
    // SAFETY: a live notebook
    unsafe { g::gtk_notebook_get_nth_page(notebook(w), n) }
}

fn set_page(w: &World, n: c_int) {
    // SAFETY: a live notebook
    unsafe { g::gtk_notebook_set_current_page(notebook(w), n) };
}

/// The Diff tab shown last in the preview notebook, its comparison done
fn last_tab(w: &World) -> W {
    let page = nth_page(w, n_pages(w) - 1);
    // SAFETY: a live page
    assert!(diff_tab_is_page(&*unsafe { gtk4::glib::translate::from_glib_borrow::<_, gtk4::Widget>(page) }));
    assert!(diff_tab_spy_wait(page));
    page
}

fn stats(page: W) -> String {
    label_text(diff_tab_spy_stats(page))
}

fn hunk_label(page: W) -> String {
    label_text(next_sibling(diff_tab_spy_stats(page)))
}

fn header(page: W, right: bool) -> String {
    label_text(first_child(diff_tab_spy_side(page, right)))
}

fn first_child(w: W) -> W {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_first_child(w) }
}

fn next_sibling(w: W) -> W {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_next_sibling(w) }
}

fn tooltip(widget: W) -> Option<String> {
    // SAFETY: a live widget; the text borrowed
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(widget)).map(str::to_string) }
}

fn tab_label(w: &World, page: W) -> W {
    // SAFETY: a page of the notebook
    unsafe { g::gtk_notebook_get_tab_label(notebook(w), page) }
}

fn title(w: &World, page: W) -> Option<String> {
    tooltip(tab_label(w, page))
}

fn is_a(x: W, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(x.cast(), t) != 0 }
}

/// The bar's buttons: 0 previous, 1 next, 2 Split, 3 Unified, 4 Swap, 5 Refresh, 6 Edit
fn button(page: W, n: usize) -> W {
    let mut found: [W; 8] = [null_mut(); 8];
    let mut k = 0;
    let mut todo = std::collections::VecDeque::new();
    todo.push_back(first_child(page));
    // SAFETY: a plain GType getter
    let button_type = unsafe { g::gtk_button_get_type() };
    while let Some(x) = todo.pop_front() {
        if is_a(x, button_type) {
            if k < 8 {
                found[k] = x;
                k += 1;
            }
            continue;
        }
        let mut c = first_child(x);
        while !c.is_null() {
            todo.push_back(c);
            c = next_sibling(c);
        }
    }
    // breadth first: the bar's own buttons (Swap, Refresh, Edit) before the linked ones
    let order = [found[3], found[4], found[5], found[6], found[0], found[1], found[2]];
    order[n]
}

/// The text view n: 0 left, 1 right, 2 unified
fn view(page: W, n: c_int) -> W {
    // SAFETY: a plain GType getter
    let tv = unsafe { g::gtk_text_view_get_type() };
    if n < 2 {
        return diff_tab_spy_find(diff_tab_spy_side(page, n == 1), tv);
    }
    // SAFETY: a Diff tab: its last child a stack with a "unified" child
    let unified = unsafe {
        let stack = g::gtk_widget_get_last_child(page);
        g::gtk_stack_get_child_by_name(stack.cast(), c"unified".as_ptr())
    };
    diff_tab_spy_find(unified, tv)
}

fn text(page: W, n: c_int) -> String {
    diff_tab_spy_text(view(page, n))
}

fn assert_text(page: W, n: c_int, want: &str) {
    assert_eq!(text(page, n), want);
}

fn buffer_of(v: W) -> *mut g::GtkTextBuffer {
    // SAFETY: a live text view
    unsafe { g::gtk_text_view_get_buffer(v.cast()) }
}

fn cursor_line(page: W, n: c_int) -> c_int {
    let b = buffer_of(view(page, n));
    // SAFETY: a live buffer
    unsafe {
        let mut it: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_iter_at_mark(b, &mut it, g::gtk_text_buffer_get_insert(b));
        g::gtk_text_iter_get_line(&it)
    }
}

/// The controllers of w (references dropped: w keeps them)
fn controllers(w: W) -> Vec<*mut gobject::GObject> {
    let mut out = Vec::new();
    // SAFETY: a live widget; the list and its items unreferenced here
    unsafe {
        let list = g::gtk_widget_observe_controllers(w);
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i) as *mut gobject::GObject;
            out.push(c);
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
    }
    out
}

/// A key through the tab's key controller: its answer
fn key(page: W, keyval: c_int, state: gdk::GdkModifierType) -> bool {
    // SAFETY: a plain GType getter
    let t = unsafe { g::gtk_event_controller_key_get_type() };
    let keys = controllers(page).into_iter().find(|&c| is_a(c.cast(), t)).expect("a key controller");
    let mut done: glib::gboolean = 0;
    // SAFETY: a live key controller; its signal's arguments and return place
    unsafe {
        gobject::g_signal_emit_by_name(keys.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, state,
                                       &mut done as *mut glib::gboolean);
    }
    done != 0
}

fn click(b: W) {
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(b.cast(), c"clicked".as_ptr()) };
}

fn toggle(b: W) {
    // SAFETY: a live toggle button
    unsafe { g::gtk_toggle_button_set_active(b.cast(), 1) };
}

fn sensitive(b: W) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_sensitive(b) != 0 }
}

fn visible(b: W) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(b) != 0 }
}

fn focus(w: &World) -> W {
    // SAFETY: a live window
    unsafe { g::gtk_window_get_focus(w.win.cast()) }
}

fn grab_focus(x: W) {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_grab_focus(x) };
}

fn opt(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(null(), |c| c.as_ptr())
}

/// diff_tab_open_texts() with its strings
#[allow(clippy::too_many_arguments)]
fn open_texts(app: *mut AppData, title: Option<&str>, ll: Option<&str>, lp: Option<&str>, lt: Option<&str>,
              rl: Option<&str>, rp: Option<&str>, rt: Option<&str>, hint: Option<&str>) {
    let c = |s: Option<&str>| s.map(cstr);
    let (t, ll, lp, lt, rl, rp, rt, h) = (c(title), c(ll), c(lp), c(lt), c(rl), c(rp), c(rt), c(hint));
    // SAFETY: app NULL or live; strings or NULL
    unsafe {
        diff_tab_open_texts(app, opt(&t), opt(&ll), opt(&lp), opt(&lt), opt(&rl), opt(&rp), opt(&rt), opt(&h))
    };
}

fn open_files(app: *mut AppData, l: Option<&str>, r: Option<&str>) {
    let (l, r) = (l.map(cstr), r.map(cstr));
    // SAFETY: app NULL or live; strings or NULL
    unsafe { diff_tab_open_files(app, opt(&l), opt(&r)) };
}

fn open_head(app: *mut AppData, path: Option<&str>, text: Option<&str>) {
    let (p, t) = (path.map(cstr), text.map(cstr));
    // SAFETY: app NULL or live; strings or NULL
    unsafe { diff_tab_open_head(app, opt(&p), opt(&t)) };
}

const LEFT: &str = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n";
const RIGHT: &str = "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\nk\nL\nm\n";

fn select_for(app: *mut AppData, path: Option<&str>) {
    let p = path.map(cstr);
    // SAFETY: app NULL or live; a string or NULL
    unsafe { diff_tab_select_for_compare(app, opt(&p)) };
}

fn selected(app: *mut AppData) -> Option<String> {
    // SAFETY: app NULL or live; the string kept by the module
    unsafe { borrowed(diff_tab_selected_for_compare(app)).map(str::to_string) }
}

fn select() {
    if no_display() {
        return;
    }
    let w = world();
    select_for(null_mut(), Some("/x/one.txt"));
    assert_eq!(selected(null_mut()).as_deref(), Some("/x/one.txt"));
    assert_eq!(opened(), "");
    select_for(w.app, Some("/x/dir/two.c"));
    assert_eq!(selected(w.app).as_deref(), Some("/x/dir/two.c"));
    assert_eq!(opened(), "[notice Selected “two.c” for compare]");
    clear_opened();
    select_for(w.app, Some(""));
    assert!(selected(w.app).is_none());
    select_for(w.app, None);
    assert!(selected(w.app).is_none());
    assert_eq!(opened(), "");
    select_for(null_mut(), Some("/x/three"));
    // SAFETY: the app
    unsafe { diff_tab_free(w.app) };
    assert!(selected(null_mut()).is_none());
    world_free(w);
}

fn texts() {
    if no_display() {
        return;
    }
    let w = world();
    // No app, no notebook: nothing
    open_texts(null_mut(), Some("t"), None, None, Some(LEFT), None, None, Some(RIGHT), None);
    // SAFETY: the app
    let nb = unsafe { (*w.app).notebook.ptr() };
    // SAFETY: the app
    unsafe { (*w.app).notebook.clear() };
    open_texts(w.app, Some("t"), None, None, Some(LEFT), None, None, Some(RIGHT), None);
    // SAFETY: the app
    unsafe { (*w.app).notebook.set_ptr(nb) };
    assert_eq!(n_pages(&w), 1);

    open_texts(w.app, Some("Saved ↔ Buffer of a long name"), Some("Saved"), None, Some(LEFT), Some("Buffer"), None,
               Some(RIGHT), Some("x.c"));
    assert_eq!(n_pages(&w), 2);
    // SAFETY: a live notebook
    assert_eq!(unsafe { g::gtk_notebook_get_current_page(nb.cast()) }, 1);
    let page = last_tab(&w);
    assert_eq!(diff_pages_len(&w), 1);
    // SAFETY: a live array of one page
    assert!(unsafe { *(*diff_pages(&w)).pdata } as W == page);
    assert_eq!(title(&w, page).as_deref(), Some("Saved ↔ Buffer of a long name"));
    let tab = tab_label(&w, page);
    // SAFETY: the tab's last child, its label; a page of the notebook
    unsafe {
        let label = g::gtk_widget_get_last_child(tab);
        assert_eq!(g::gtk_label_get_width_chars(label.cast()), 24);
        assert_eq!(g::gtk_label_get_max_width_chars(label.cast()), 24);
        assert_ne!(g::gtk_notebook_get_tab_reorderable(nb.cast(), page), 0);
    }
    assert_eq!(header(page, false), "Saved");
    assert_eq!(header(page, true), "Buffer");
    assert_eq!(stats(page), "+3  -2  · 2 hunks");
    // SAFETY: a live label
    let markup = unsafe { borrowed(g::gtk_label_get_label(diff_tab_spy_stats(page).cast())) }.unwrap();
    assert!(markup.starts_with("<span foreground=\"#"));
    assert_eq!(hunk_label(page), "1/2");
    assert!(sensitive(button(page, 0)));
    assert!(sensitive(button(page, 1)));
    assert!(!visible(button(page, 5))); // texts: no Refresh
    assert!(!visible(button(page, 6))); // no path: no Edit
    assert_eq!(tooltip(button(page, 4)).as_deref(), Some("Swap Left and Right Sides"));
    assert_text(page, 0, "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n");
    assert_text(page, 1, "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\nk\nL\nm");
    assert_eq!(cursor_line(page, 1), 1); // the first hunk
    assert_eq!(cursor_line(page, 0), 1);
    assert!(focus(&w) == view(page, 1));

    // Hunks: buttons, keys, around the ends
    click(button(page, 1));
    assert_eq!(hunk_label(page), "2/2");
    assert_eq!(cursor_line(page, 1), 11);
    click(button(page, 1));
    assert_eq!(hunk_label(page), "1/2");
    click(button(page, 0));
    assert_eq!(hunk_label(page), "2/2");
    assert!(key(page, gdk::GDK_KEY_bracketleft, 0));
    assert!(key(page, gdk::GDK_KEY_c, 0));
    assert_eq!(hunk_label(page), "1/2");
    assert!(key(page, gdk::GDK_KEY_bracketright, 0));
    assert!(key(page, gdk::GDK_KEY_c, 0));
    assert_eq!(hunk_label(page), "2/2");
    assert!(key(page, gdk::GDK_KEY_bracketright, 0));
    assert!(!key(page, gdk::GDK_KEY_x, 0)); // ] then another key: dropped, not handled
    assert_eq!(hunk_label(page), "2/2");
    assert!(key(page, gdk::GDK_KEY_Down, gdk::GDK_ALT_MASK));
    assert_eq!(hunk_label(page), "1/2");
    assert!(key(page, gdk::GDK_KEY_Up, gdk::GDK_ALT_MASK));
    assert_eq!(hunk_label(page), "2/2");
    assert!(key(page, gdk::GDK_KEY_p, gdk::GDK_ALT_MASK));
    assert_eq!(hunk_label(page), "1/2");
    assert!(key(page, gdk::GDK_KEY_n, gdk::GDK_ALT_MASK));
    assert_eq!(hunk_label(page), "2/2");
    assert!(!key(page, gdk::GDK_KEY_Down, gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK));
    assert!(!key(page, gdk::GDK_KEY_F5, 0)); // texts: no refresh
    assert!(!key(page, gdk::GDK_KEY_a, 0));

    // Unified: its own hunks, none current
    toggle(button(page, 3));
    // SAFETY: the page's stack
    let shown = unsafe {
        borrowed(g::gtk_stack_get_visible_child_name(g::gtk_widget_get_last_child(page).cast()))
    };
    assert_eq!(shown, Some("unified"));
    assert_eq!(hunk_label(page), "0/2");
    assert!(focus(&w) == view(page, 2));
    let u = text(page, 2);
    assert!(u.contains("\n    2       - b\n"));
    assert!(u.contains("\n          2 + B\n"));
    click(button(page, 0));
    assert_eq!(hunk_label(page), "2/2");
    toggle(button(page, 2));
    assert_eq!(hunk_label(page), "0/2");
    assert!(focus(&w) == view(page, 1));

    // Swap: the sides and their headers exchanged
    click(button(page, 4));
    assert!(diff_tab_spy_wait(page));
    assert_eq!(header(page, false), "Buffer");
    assert_eq!(header(page, true), "Saved");
    assert_eq!(stats(page), "+2  -3  · 2 hunks");
    assert_text(page, 1, "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n");

    // Defaults; identical texts
    open_texts(w.app, None, None, None, Some("same\n"), None, None, Some("same\n"), None);
    let page = last_tab(&w);
    assert_eq!(title(&w, page).as_deref(), Some("Diff"));
    // SAFETY: the tab's last child, its label
    assert_eq!(unsafe { g::gtk_label_get_width_chars(g::gtk_widget_get_last_child(tab_label(&w, page)).cast()) }, 4);
    assert_eq!(header(page, false), "Left");
    assert_eq!(header(page, true), "Right");
    assert_eq!(stats(page), "Files are identical");
    assert_eq!(hunk_label(page), "");
    assert!(!sensitive(button(page, 0)));
    assert!(!sensitive(button(page, 1)));
    click(button(page, 1));
    assert_eq!(hunk_label(page), "");
    // NULL texts: empty; one hunk
    open_texts(w.app, Some("one"), None, None, None, None, None, Some("x\n"), None);
    let page = last_tab(&w);
    assert_eq!(stats(page), "+1  -0  · 1 hunk");
    assert_eq!(diff_pages_len(&w), 3);
    world_free(w);
}

fn place_cursor(b: *mut g::GtkTextBuffer, it: &g::GtkTextIter) {
    // SAFETY: a live buffer and one of its iters
    unsafe { g::gtk_text_buffer_place_cursor(b, it) };
}

fn files() {
    if no_display() {
        return;
    }
    let w = world();
    put("l.txt", LEFT.as_bytes());
    put("r.txt", RIGHT.as_bytes());
    let l = path_of("l.txt");
    let r = path_of("r.txt");
    open_files(w.app, Some(&l), None);
    open_files(w.app, None, Some(&r));
    open_files(null_mut(), Some(&l), Some(&r));
    assert_eq!(n_pages(&w), 1);
    open_files(w.app, Some(&l), Some(&r));
    let page = last_tab(&w);
    assert_eq!(title(&w, page).as_deref(), Some("l.txt ↔ r.txt"));
    assert_eq!(header(page, false), l);
    assert_eq!(header(page, true), r);
    assert_eq!(stats(page), "+3  -2  · 2 hunks");
    assert!(visible(button(page, 5)));
    assert!(visible(button(page, 6)));

    // Refresh after a change on disk; F5
    put("r.txt", b"a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\nz\n");
    click(button(page, 5));
    assert_eq!(stats(page), "Comparing…");
    assert!(diff_tab_spy_wait(page));
    assert_eq!(stats(page), "+1  -0  · 1 hunk");
    put("r.txt", LEFT.as_bytes());
    assert!(key(page, gdk::GDK_KEY_F5, 0));
    assert!(diff_tab_spy_wait(page));
    assert_eq!(stats(page), "Files are identical");
    put("r.txt", RIGHT.as_bytes());
    assert!(!key(page, gdk::GDK_KEY_F5, gdk::GDK_SHIFT_MASK));
    assert_eq!(stats(page), "Files are identical");
    assert!(key(page, gdk::GDK_KEY_F5, 0));
    assert!(diff_tab_spy_wait(page));

    // Edit / Enter / double click: the file at the line of the cursor
    click(button(page, 6));
    assert_eq!(opened(), "[open r.txt]");
    assert_eq!(editor_line(&w, "r.txt"), 1); // row of hunk 1: line 2
    click(button(page, 1));
    assert!(key(page, gdk::GDK_KEY_Return, 0));
    assert_eq!(editor_line(&w, "r.txt"), 11);
    // The left view focused: the left file, its line
    grab_focus(view(page, 0));
    assert!(key(page, gdk::GDK_KEY_KP_Enter, 0));
    assert_eq!(editor_line(&w, "l.txt"), 11);
    // An added row on the left: the right line
    let lb = buffer_of(view(page, 0));
    // SAFETY: a plain structure, filled by GTK
    let mut it: g::GtkTextIter = unsafe { std::mem::zeroed() };
    // SAFETY: a live buffer
    unsafe { g::gtk_text_buffer_get_iter_at_line(lb, &mut it, 12) };
    place_cursor(lb, &it);
    assert!(key(page, gdk::GDK_KEY_Return, 0));
    assert_eq!(editor_line(&w, "l.txt"), 12);
    // Unified: the source line of the unified line
    toggle(button(page, 3));
    click(button(page, 1));
    let ub = buffer_of(view(page, 2));
    // SAFETY: a live buffer
    unsafe {
        g::gtk_text_buffer_get_iter_at_mark(ub, &mut it, g::gtk_text_buffer_get_insert(ub));
        g::gtk_text_iter_forward_lines(&mut it, 2); // "@@", "a", then "- b": the left file
    }
    place_cursor(ub, &it);
    assert!(key(page, gdk::GDK_KEY_Return, 0));
    assert_eq!(editor_line(&w, "l.txt"), 1);
    // SAFETY: an iter of the buffer
    unsafe { g::gtk_text_iter_forward_line(&mut it) }; // "+ B"
    place_cursor(ub, &it);
    assert!(key(page, gdk::GDK_KEY_Return, 0));
    assert_eq!(editor_line(&w, "r.txt"), 1);
    // SAFETY: a live buffer
    unsafe { g::gtk_text_buffer_get_end_iter(ub, &mut it) }; // the last line, "+ m": line 13 of the right file
    place_cursor(ub, &it);
    assert!(key(page, gdk::GDK_KEY_Return, 0));
    assert_eq!(editor_line(&w, "r.txt"), 12);
    // Swapped: Edit opens the other side
    toggle(button(page, 2));
    click(button(page, 4));
    assert!(diff_tab_spy_wait(page));
    set_editor_line(&w, "l.txt", 200);
    set_editor_line(&w, "r.txt", 200);
    click(button(page, 6));
    assert_eq!(editor_line(&w, "l.txt"), 1);
    assert_eq!(editor_line(&w, "r.txt"), 200);

    // Errors
    let missing = path_of("missing.txt");
    open_files(w.app, Some(&missing), Some(&r));
    let page = last_tab(&w);
    assert_eq!(stats(page), "Cannot read missing.txt");
    assert_text(page, 0, "Cannot read missing.txt");
    assert_text(page, 2, "Cannot read missing.txt");
    assert_eq!(hunk_label(page), "");
    put("bin.dat", b"\x00\x01\x02\x00\xff\xfe");
    let bin = path_of("bin.dat");
    open_files(w.app, Some(&l), Some(&bin));
    assert_eq!(stats(last_tab(&w)), "bin.dat is a binary file: cannot compare as text");
    let big = vec![b'x'; 4 * 1024 * 1024 + 1];
    put("big.txt", &big);
    put("max.txt", &big[..4 * 1024 * 1024]);
    let bigp = path_of("big.txt");
    open_files(w.app, Some(&bigp), Some(&l));
    assert_eq!(stats(last_tab(&w)), "big.txt is too large to compare");
    let maxp = path_of("max.txt");
    open_files(w.app, Some(&maxp), Some(&maxp));
    assert_eq!(stats(last_tab(&w)), "Files are identical");
    let t = tmp();
    open_files(w.app, Some(&t), Some(&l));
    let base = std::path::Path::new(&t).file_name().unwrap().to_str().unwrap().to_string();
    assert_eq!(stats(last_tab(&w)), format!("Cannot read {base}"));
    // Latin-1: converted
    put("lat.txt", b"caf\xe9 cr\xe8me br\xfbl\xe9\x65 na\xefve\n");
    let lat = path_of("lat.txt");
    open_files(w.app, Some(&lat), Some(&l));
    let page = last_tab(&w);
    assert_text(page, 0, "café crème brûlée naïve\n\n\n\n\n\n\n\n\n\n\n");
    world_free(w);
}

fn git(repo: &str, a: &str, b: &str) {
    let status = std::process::Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com", "-C", repo, a, b])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("git");
    assert_eq!(status.code(), Some(0));
}

fn head() {
    if no_display() {
        return;
    }
    // SAFETY: a program name; the path handed over
    if unsafe { owned(glib::g_find_program_in_path(c"git".as_ptr())) }.is_none() {
        skip("no git");
        return;
    }
    let w = world();
    let repo = path_of("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, "init", "-q");
    put("repo/f.txt", b"one\ntwo\nthree\n");
    git(&repo, "add", "f.txt");
    git(&repo, "commit", "-qminit");
    put("repo/f.txt", b"one\n2\nthree\nfour\n");
    let f = path_of("repo/f.txt");
    open_head(null_mut(), Some(&f), None);
    open_head(w.app, None, None);
    assert_eq!(n_pages(&w), 1);
    open_head(w.app, Some(&f), None);
    let page = last_tab(&w);
    assert_eq!(title(&w, page).as_deref(), Some("f.txt (HEAD)"));
    assert_eq!(header(page, false), "f.txt (HEAD)");
    assert_eq!(header(page, true), "f.txt (Working Tree)");
    assert_eq!(stats(page), "+2  -1  · 2 hunks");
    assert_text(page, 0, "one\ntwo\nthree\n");
    assert_text(page, 1, "one\n2\nthree\nfour");
    assert!(visible(button(page, 5)));
    assert!(visible(button(page, 6)));
    // A change on disk, refreshed
    put("repo/f.txt", b"one\ntwo\nthree\n");
    assert!(key(page, gdk::GDK_KEY_F5, 0));
    assert!(diff_tab_spy_wait(page));
    assert_eq!(stats(page), "Files are identical");
    // Edit: the working file (the HEAD side has no path), swapped too
    click(button(page, 4));
    assert!(diff_tab_spy_wait(page));
    assert_eq!(header(page, false), "f.txt (Working Tree)");
    click(button(page, 6));
    assert_eq!(opened(), "[open f.txt]");
    // A buffer's text
    open_head(w.app, Some(&f), Some("one\nthree\n"));
    let page = last_tab(&w);
    assert_eq!(header(page, true), "f.txt (Buffer)");
    assert_eq!(stats(page), "+0  -1  · 1 hunk");
    // Outside a repository: an empty HEAD side
    put("out.txt", b"x\n");
    let out = path_of("out.txt");
    open_head(w.app, Some(&out), None);
    let page = last_tab(&w);
    assert_eq!(stats(page), "+1  -0  · 1 hunk");
    assert_text(page, 0, "");
    // Not committed and gone: HEAD empty, the file unreadable
    let gone = path_of("repo/gone.txt");
    open_head(w.app, Some(&gone), None);
    assert_eq!(stats(last_tab(&w)), "Cannot read gone.txt");
    world_free(w);
}

fn adj_of(v: W, vertical: bool) -> *mut g::GtkAdjustment {
    // SAFETY: a text view in its scrolled window
    unsafe {
        let sw = g::gtk_widget_get_parent(v);
        if vertical {
            g::gtk_scrolled_window_get_vadjustment(sw.cast())
        } else {
            g::gtk_scrolled_window_get_hadjustment(sw.cast())
        }
    }
}

fn value(a: *mut g::GtkAdjustment) -> f64 {
    // SAFETY: a live adjustment
    unsafe { g::gtk_adjustment_get_value(a) }
}

fn upper(a: *mut g::GtkAdjustment) -> f64 {
    // SAFETY: a live adjustment
    unsafe { g::gtk_adjustment_get_upper(a) }
}

fn page_size(a: *mut g::GtkAdjustment) -> f64 {
    // SAFETY: a live adjustment
    unsafe { g::gtk_adjustment_get_page_size(a) }
}

fn set_value(a: *mut g::GtkAdjustment, v: f64) {
    // SAFETY: a live adjustment
    unsafe { g::gtk_adjustment_set_value(a, v) };
}

fn scroll() {
    if no_display() {
        return;
    }
    let w = world();
    let mut a = String::new();
    let mut b = String::new();
    for i in 0..400 {
        a.push_str(&format!("line {i} {}\n", if i % 50 == 0 { "x" } else { "" }));
        b.push_str(&format!("line {i} {}\n",
                            if i % 70 == 0 { "y and a much longer text to scroll across, wider than the view" } else { "" }));
    }
    open_texts(w.app, Some("scroll"), None, None, Some(&a), None, None, Some(&b), None);
    let page = last_tab(&w);
    let lv = adj_of(view(page, 0), true);
    let rv = adj_of(view(page, 1), true);
    let rh = adj_of(view(page, 1), false);
    let lh = adj_of(view(page, 0), false);
    // Laid out (polled)
    let end = now() + 10_000_000;
    while now() < end && (upper(lv) < 1000.0 || upper(rv) < 1000.0 || upper(rh) <= page_size(rh)) {
        spin(20);
    }
    set_value(lv, 500.0);
    assert_eq!(value(rv), 500.0);
    set_value(rv, 300.0);
    assert_eq!(value(lv), 300.0);
    // Clamped to the other side's range
    set_value(rh, 40.0);
    assert_eq!(value(lh), 40.0f64.min(0.0f64.max(upper(lh) - page_size(lh))));
    world_free(w);
}

fn tab_gesture(tab: W, b: c_uint) -> *mut g::GtkGesture {
    // SAFETY: a plain GType getter
    let t = unsafe { g::gtk_gesture_click_get_type() };
    let mut found = null_mut();
    for c in controllers(tab) {
        // SAFETY: a click gesture
        if is_a(c.cast(), t) && unsafe { g::gtk_gesture_single_get_button(c.cast()) } == b {
            found = c.cast();
        }
    }
    found
}

/// The button of w whose first label is text
fn button_labelled(w: W, text: &str) -> W {
    // SAFETY: plain GType getters
    let (bt, lt) = unsafe { (g::gtk_button_get_type(), g::gtk_label_get_type()) };
    if is_a(w, bt) {
        let l = diff_tab_spy_find(w, lt);
        return if !l.is_null() && label_text(l) == text { w } else { null_mut() };
    }
    let mut c = first_child(w);
    while !c.is_null() {
        let f = button_labelled(c, text);
        if !f.is_null() {
            return f;
        }
        c = next_sibling(c);
    }
    null_mut()
}

fn close_shown(app: *mut AppData) -> bool {
    // SAFETY: app NULL or live
    unsafe { diff_tab_close_shown(app) != 0 }
}

fn mapped(x: W) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_mapped(x) != 0 }
}

fn close() {
    if no_display() {
        return;
    }
    let w = world();
    assert!(!close_shown(null_mut()));
    assert!(!close_shown(w.app)); // no Diff tab
    open_texts(w.app, Some("one"), None, None, Some("a\n"), None, None, Some("b\n"), None);
    open_texts(w.app, Some("two"), None, None, Some("a\n"), None, None, Some("c\n"), None);
    let two = last_tab(&w);
    let one = nth_page(&w, 1);
    diff_tab_spy_wait(one);
    // The focused one
    grab_focus(view(one, 0));
    assert!(close_shown(w.app));
    assert_eq!(n_pages(&w), 2);
    assert!(nth_page(&w, 1) == two);
    let end = now() + 10_000_000;
    while diff_pages_len(&w) != 1 && now() < end {
        spin(10);
    }
    assert_eq!(diff_pages_len(&w), 1); // destroyed
    // Not focused: the page shown, once mapped
    grab_focus(w.other);
    set_page(&w, 1);
    let end = now() + 10_000_000;
    while !mapped(two) && now() < end {
        spin(10);
    }
    set_page(&w, 0);
    assert!(!close_shown(w.app)); // the preview page shown
    set_page(&w, 1);
    assert!(close_shown(w.app));
    assert_eq!(n_pages(&w), 1);
    assert_eq!(diff_pages_len(&w), 0);
    // Hidden notebook page: not mapped, not closed
    open_texts(w.app, Some("three"), None, None, Some("a\n"), None, None, Some("b\n"), None);
    let three = last_tab(&w);
    grab_focus(w.other);
    // SAFETY: the app's viewer box
    unsafe { g::gtk_widget_set_visible((*w.app).viewer_box.ptr(), 0) };
    spin(30);
    assert!(!close_shown(w.app));
    // SAFETY: as above
    unsafe { g::gtk_widget_set_visible((*w.app).viewer_box.ptr(), 1) };
    // Middle click on its tab
    let tab = tab_label(&w, three);
    // SAFETY: the tab's middle-button gesture; its signal's arguments
    unsafe {
        gobject::g_signal_emit_by_name(tab_gesture(tab, gdk::GDK_BUTTON_MIDDLE as c_uint).cast(),
                                       c"released".as_ptr(), 1 as c_int, 1.0f64, 1.0f64);
    }
    assert_eq!(n_pages(&w), 1);
    spin(50);
    // Closed while comparing: nothing left to call
    for _ in 0..5 {
        open_texts(w.app, Some("busy"), None, None, Some("a\n"), None, None, Some("b\n"), None);
        // SAFETY: a live notebook
        unsafe { g::gtk_notebook_remove_page(notebook(&w), 1) };
    }
    spin(200);
    assert_eq!(n_pages(&w), 1);
    let until = now() + 10_000_000;
    while diff_pages_len(&w) > 0 && now() < until {
        spin(10);
    }
    assert_eq!(diff_pages_len(&w), 0);
    // Its menu (Move, Close Tab): dismissed. The menu keeps the page
    // (editor_tab_menu's PageMenu) as long as GTK keeps the popover
    open_texts(w.app, Some("four"), None, None, Some("a\n"), None, None, Some("b\n"), None);
    let four = last_tab(&w);
    let tab = tab_label(&w, four);
    let end = now() + 10_000_000;
    // SAFETY: a live widget
    while unsafe { g::gtk_widget_get_width(tab) } <= 0 && now() < end {
        spin(10);
    }
    // SAFETY: the tab's right-button gesture; its signal's arguments
    unsafe {
        gobject::g_signal_emit_by_name(tab_gesture(tab, gdk::GDK_BUTTON_SECONDARY as c_uint).cast(),
                                       c"pressed".as_ptr(), 1 as c_int, 1.0f64, 1.0f64);
    }
    spin(30);
    let mut pop = null_mut();
    // SAFETY: a plain GType getter
    let popover_type = unsafe { g::gtk_popover_get_type() };
    let mut c = first_child(tab);
    while !c.is_null() {
        if is_a(c, popover_type) {
            pop = c;
        }
        c = next_sibling(c);
    }
    assert!(!pop.is_null());
    // Shown (its "closed" lets the page go)
    let end = now() + 10_000_000;
    while !mapped(pop) && now() < end {
        spin(10);
    }
    let close_button = button_labelled(pop, "Close Tab");
    assert!(!close_button.is_null());
    // (its Close Tab is the menu's own, the editor_tab_menu suite: dismissed here)
    // SAFETY: a live popover
    unsafe { g::gtk_popover_popdown(pop.cast()) };
    spin(50);
    set_page(&w, 1);
    assert!(close_shown(w.app));
    assert_eq!(n_pages(&w), 1);
    let gone = now() + 1_000_000;
    while diff_pages_len(&w) > 1 && now() < gone {
        spin(10);
    }
    assert!(diff_pages_len(&w) <= 1);
    // SAFETY: a live widget (kept by the popover's menu)
    assert!(unsafe { g::gtk_widget_get_parent(four) }.is_null());
    world_free(w);
}

fn ws_page(w: &World, k: usize, i: usize) -> W {
    // SAFETY: a live array of pages
    unsafe { *(*ws_pages(w, k)).pdata.add(i) as W }
}

fn workspaces() {
    if no_display() {
        return;
    }
    let w = world();
    open_texts(w.app, Some("one"), None, None, Some("a\n"), None, None, Some("b\n"), None);
    let one = last_tab(&w);
    open_texts(w.app, Some("two"), None, None, Some("a\n"), None, None, Some("c\n"), None);
    let two = last_tab(&w);
    // SAFETY: the app (or NULL) and its workspaces (or NULL)
    unsafe {
        diff_tab_workspace_hidden(null_mut(), ws(&w, 0));
        diff_tab_workspace_hidden(w.app, null_mut());
    }
    assert_eq!(n_pages(&w), 3);
    // SAFETY: as above
    unsafe { diff_tab_workspace_hidden(w.app, ws(&w, 0)) };
    assert_eq!(n_pages(&w), 1);
    // SAFETY: a live array
    assert_eq!(unsafe { (*ws_pages(&w, 0)).len }, 2);
    assert!(ws_page(&w, 0, 0) == one);
    assert!(ws_page(&w, 0, 1) == two);
    assert_eq!(diff_pages_len(&w), 2); // still alive
    // SAFETY: as above
    unsafe {
        diff_tab_workspace_shown(w.app, ws(&w, 1)); // nothing kept there
        diff_tab_workspace_shown(w.app, ws(&w, 0));
    }
    assert!(ws_pages(&w, 0).is_null());
    assert_eq!(n_pages(&w), 3);
    let nb = notebook(&w);
    assert!(nth_page(&w, 1) == one);
    assert!(nth_page(&w, 2) == two);
    // SAFETY: a page of the notebook
    unsafe {
        assert_ne!(g::gtk_notebook_get_tab_reorderable(nb, two), 0);
        assert_ne!(g::gtk_notebook_get_tab_detachable(nb, two), 0);
    }
    assert_eq!(title(&w, two).as_deref(), Some("two"));
    // Another workspace removed: the shown tabs stay
    // SAFETY: the app (or NULL) and its workspaces
    unsafe {
        (*w.app).current_ws.set(0);
        diff_tab_workspace_removed(w.app, ws(&w, 1));
    }
    assert_eq!(n_pages(&w), 3);
    // SAFETY: as above
    unsafe { diff_tab_workspace_removed(null_mut(), ws(&w, 0)) };
    assert_eq!(n_pages(&w), 3);
    // The current one removed: its tabs go
    // SAFETY: as above
    unsafe { diff_tab_workspace_removed(w.app, ws(&w, 0)) };
    assert_eq!(n_pages(&w), 1);
    assert!(ws_pages(&w, 0).is_null());
    spin(20);
    assert_eq!(diff_pages_len(&w), 0);
    // Hidden tabs removed with their workspace
    open_texts(w.app, Some("three"), None, None, Some("a\n"), None, None, Some("b\n"), None);
    last_tab(&w);
    // SAFETY: as above
    unsafe {
        diff_tab_workspace_hidden(w.app, ws(&w, 0));
        (*w.app).current_ws.set(1);
        diff_tab_workspace_removed(w.app, ws(&w, 0));
    }
    assert!(ws_pages(&w, 0).is_null());
    assert_eq!(diff_pages_len(&w), 0);
    world_free(w);
}
