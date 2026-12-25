//! editor_emacs: the modeline and minibuffer built, the echo area, the
//! prompts with their callbacks and Tab completion, the M-x commands,
//! saving and reverting (with a file changed on disk), the prefixes (C-x,
//! M-g, C-h, C-g), moves with and without the mark, kill / yank, undo /
//! redo, the case and fill keys, pages and C-l, the incremental search
//! (steps, DEL, C-w, wrapping, failing, case, accepting and cancelling,
//! other keys ending it). The editor and editor_modes (Rust) are real: the
//! text the commands change, the alignment tags, the wrapping, the files
//! written (the files-changed event seen), the closes asking (answered
//! Cancel), the splits (closed), the line numbers, the modes switched, the
//! buffer opened, the notebook stepped, the messages in the echo area.

use crate::support::raw_slots::SetPtr;
use crate::support::raw::{diff_gutter_attach, diff_gutter_get_line_numbers};
use lookin::core::app_types::Tab;
use lookin::core::app_types::App;
use crate::support::mode_state::{mode_state_ptr, Planted};
use crate::support::app::gstr;
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, owned, setenv, set_contents, tmp_dir, Suite};
use glib::ffi::{gboolean, gpointer};
use glib::gobject_ffi as go;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::editor::editor_modes_private::mode_state_take;
use lookin::editor::editor_modes_private::WidgetPtr;
use lookin::core::app_events::{app_events_subscribe, APP_EVENT_FILES_CHANGED, APP_EVENT_FOCUS_NEXT_PANEL};
use lookin::core::app_types::EditorTab;
use lookin::editor::editor::editor_close_tab;
use gtk4::prelude::*;
use lookin::editor::editor_emacs_base::rectangle;
use lookin::editor::editor_defs::{tab_buffer, EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE};
use lookin::editor::editor_emacs::*;
use lookin::editor::editor_fold::editor_fold_release;
use lookin::editor::editor_modes_private::*;
use lookin::editor::editor_notepad::notepad_build_ui;
use lookin::editor::editor_vim::{vim_build_ui, vim_free};
use lookin::editor::file_save::Turn;
use lookin::editor::editor_watch::{editor_watch_free, editor_watch_is_saving, editor_watch_record, editor_watch_set_hooks, EditorWatchHooks};
use lookin::widgets::dialog::app_dialog_is_open;
use crate::support::dialog::{app_dialog_dismiss_top, app_dialog_window_overlay_new};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::path::PathBuf;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "editor_emacs",
    display: true,
    cases: &[
        ("compare", compare),
        ("syntax", syntax),
        ("as_emacs", as_emacs),
        ("build", build),
        ("echo", echo_case),
        ("prompt", prompt),
        ("completion", completion),
        ("mx", mx_case),
        ("save_revert", save_revert),
        ("save_busy_disk", save_busy_disk),
        ("prefixes", prefixes),
        ("moves", moves),
        ("moves_column", moves_column),
        ("kill_yank", kill_yank),
        ("pages", pages),
        ("commands", commands),
        ("query_replace", query_replace),
        ("rectangle_mode", rectangle_mode),
        ("isearch", isearch),
        ("isearch_exit", isearch_exit),
        ("isearch_many", isearch_many),
    ],
    init: Some(init),
    ..Suite::BASE
};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    static THE_WORLD: Cell<*mut World> = const { Cell::new(null_mut()) };
    static ANSWERS: Cell<c_int> = const { Cell::new(0) };
    static CLIP_TEXT: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    // SAFETY: a timeout of the default main context, kept for the run (as
    // the C did)
    unsafe { glib::ffi::g_timeout_add(5, Some(answer_close), null_mut()) };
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

#[repr(C)]
struct World {
    app: App,
    tab: lookin::core::app_types::Tab,
    st: Planted,
    win: *mut GtkWidget,
    bx: *mut GtkWidget,
    dir: Option<PathBuf>,
}

fn the_world() -> *mut World {
    THE_WORLD.with(Cell::get)
}

fn tab_id(tab: Option<&Tab>) -> &'static str {
    let w = the_world();
    // SAFETY: the world live while set
    if !w.is_null() && tab.is_some_and(|t| unsafe { std::rc::Rc::ptr_eq(t, &(*w).tab) }) {
        "t0"
    } else if tab.is_none() {
        "null"
    } else {
        "?"
    }
}

/// A save by the real editor_save_current_force(): the files changed
fn on_files_changed(app: App) {
    events_push(&format!("[save {}]", tab_id(app.last_focused().as_ref())));
}

fn on_next_panel(_app: App) {
    events_push("[next panel]");
}

fn iter() -> g::GtkTextIter {
    // SAFETY: a plain struct, filled by GTK before use
    unsafe { std::mem::zeroed() }
}

fn world_new(name: Option<&str>, text: &str) -> *mut World {
    // SAFETY: GTK started; a zeroed World (pointers, integers: valid zeroed)
    unsafe {
        let w = Box::into_raw(Box::new(World { app: crate::support::app::app_new(), tab: EditorTab::new_tab(), st: Planted::new(), win: std::ptr::null_mut(), bx: std::ptr::null_mut(),
                                              dir: None }));
        THE_WORLD.with(|c| c.set(w));
        (*w).tab = crate::support::editor::tab_new((*w).app, None);
        app_events_subscribe((*w).app, APP_EVENT_FOCUS_NEXT_PANEL, Some(on_next_panel));
        app_events_subscribe((*w).app, APP_EVENT_FILES_CHANGED, Some(on_files_changed));
        (*w).win = g::gtk_window_new();
        g::gtk_window_set_default_size((*w).win.cast(), 400, 300);
        (*(*w).app).window.set_ptr((*w).win.cast());
        let t: Tab = (*w).tab.clone();
        (*t).name.set(lookin::glib::take(name.map_or(null_mut(), gstr)).as_deref());
        (*t).mode.set(if name.is_some_and(|n| n.ends_with(".org")) { EDITOR_MODE_ORGMODE } else { EDITOR_MODE_EMACS });
        (*w).st.plant(&*t);
        #[cfg(have_gsv)]
        {
            extern "C" {
                fn gtk_source_buffer_new(table: *mut std::ffi::c_void) -> *mut g::GtkTextBuffer;
            }
            (*t).buffer.set_ptr(gtk_source_buffer_new(null_mut())); // a split's view shares it
        }
        #[cfg(not(have_gsv))]
        {
            (*t).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        }
        let c = cstr(text);
        g::gtk_text_buffer_set_text((*t).buffer.ptr(), c.as_ptr(), -1);
        let mut s = iter();
        g::gtk_text_buffer_get_start_iter((*t).buffer.ptr(), &mut s);
        g::gtk_text_buffer_place_cursor((*t).buffer.ptr(), &s);
        // the view's own cursor, as editor_view_build() keeps it (a split's
        // view closed gives it back)
        (*t).view_insert.set_ptr(g::gtk_text_buffer_create_mark((*t).buffer.ptr(), null(), &s, 0));
        (*t).view_bound.set_ptr(g::gtk_text_buffer_create_mark((*t).buffer.ptr(), null(), &s, 0));
        g::gtk_text_buffer_set_modified((*t).buffer.ptr(), 0);
        (&mut (*w).st).tab = std::rc::Rc::downgrade(&(*w).tab);
        (&mut (*w).st).app = Some((*w).app);
        (*t).view.set_ptr(g::gtk_text_view_new_with_buffer((*t).buffer.ptr()));
        (*t).scroll.set_ptr(g::gtk_scrolled_window_new());
        g::gtk_scrolled_window_set_child((*t).scroll.ptr().cast(), (*t).view.ptr());
        g::gtk_widget_set_vexpand((*t).scroll.ptr(), 1);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append(bx.cast(), (*t).scroll.ptr());
        (*t).tab_label.set_ptr(go::g_object_ref_sink(g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0).cast()).cast());
        g::gtk_box_append((*t).tab_label.ptr().cast(), g::gtk_image_new());
        g::gtk_box_append((*t).tab_label.ptr().cast(), g::gtk_label_new(null()));
        let st: *mut EditorModeState = (*w).st.ptr();
        emacs_build_ui(&t, &mut *st);
        // the other modes' bars too: the real editor_set_tab_mode() switches
        notepad_build_ui(&t, &mut *st);
        vim_build_ui(&t, &mut *st);
        g::gtk_box_append(bx.cast(), (&(*w).st).emacs_box.p());
        g::gtk_box_append(bx.cast(), (&(*w).st).np_box.p());
        g::gtk_box_append(bx.cast(), (&(*w).st).vim_box.p());
        g::gtk_widget_set_visible((&(*w).st).np_box.p(), 0);
        g::gtk_widget_set_visible((&(*w).st).vim_box.p(), 0);
        (*w).bx = bx;
        g::gtk_window_set_child((*w).win.cast(), app_dialog_window_overlay_new(bx));
        crate::support::editor::list_set(&(*(*w).app).editors, &[t]);
        g::gtk_window_present((*w).win.cast());
        events_clear();
        w
    }
}

/// The views the real editor makes (a split's, a buffer's), not the test's
fn made_view(w: *mut World) -> Option<Tab> {
    // SAFETY: the world's editor list
    unsafe {
        for t in crate::support::editor::list_tabs(&(*(*w).app).editors) {
            if !std::rc::Rc::ptr_eq(&t, &tabp(w)) {
                return Some(t);
            }
        }
    }
    None
}

fn world_free(w: *mut World) {
    // SAFETY: a world of world_new(), freed once
    unsafe {
        let st: *mut EditorModeState = (*w).st.ptr();
        while let Some(t) = made_view(w) {
            editor_close_tab((*w).app, &t);
        }
        editor_watch_free((*w).app); // (save watches the file)
        // The test's own tab: its fold timers stopped, or they would read this
        // world's app in a later test's loop
        editor_fold_release(&(*w).tab);
        (*(*w).app).editors.borrow_mut().clear();
        (*(*w).app).editors.borrow_mut().clear();
        vim_free(&(*w).tab);
        THE_WORLD.with(|c| c.set(null_mut())); // (no dialog to answer any more)
        g::gtk_window_destroy((*w).win.cast());
        while glib::ffi::g_main_context_iteration(null_mut(), 0) != 0 {}
        editor_watch_free((*w).app);
        go::g_object_unref((&(*w).tab).buffer.ptr().cast());
        go::g_object_unref((&(*w).tab).tab_label.ptr().cast());
        (&(*w).tab).name.clear();
        (&(*w).tab).path.clear();
        (*st).emacs_last_search = None;
        (*st).emacs_qr_find = None;
        (*st).emacs_prompt_data = None;
        (*st).emacs_completions = None;
        (*st).emacs_is_steps = None;
        if let Some(dir) = &(*w).dir {
            let _ = std::fs::remove_dir_all(dir);
        }
        drop(Box::from_raw(w));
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

/// A split made (the real editor_split_tab(): a second view of the file in
/// a notebook of its own, right of or below the tab's) logged and closed
fn log_split(w: *mut World) {
    let Some(twin) = made_view(w) else {
        return;
    };
    // SAFETY: the world and the view the editor made
    unsafe {
        assert!((*twin).buffer.ptr() == (&(*w).tab).buffer.ptr());
        let paned = g::gtk_widget_get_parent((*twin).nb.ptr());
        assert!(go::g_type_check_instance_is_a(paned.cast(), g::gtk_paned_get_type()) != 0);
        assert!(g::gtk_paned_get_end_child(paned.cast()) == (*twin).nb.ptr());
        let right = g::gtk_orientable_get_orientation(paned.cast()) == g::GTK_ORIENTATION_HORIZONTAL;
        events_push(&format!("[split t0 {}]", if right { "right" } else { "down" }));
        editor_close_tab((*w).app, &twin);
        assert!(made_view(w).is_none());
        g::gtk_widget_grab_focus((&(*w).tab).view.ptr());
        (*(*w).app).set_last_focused(Some(&(*w).tab));
    }
}

fn settle(_w: *mut World, ms: i64) {
    // SAFETY: the default main context
    unsafe {
        let end = glib::ffi::g_get_monotonic_time() + ms * 1000;
        while glib::ffi::g_get_monotonic_time() < end {
            while glib::ffi::g_main_context_iteration(null_mut(), 0) != 0 {}
            glib::ffi::g_usleep(1000);
        }
    }
}

/// events_are(), waited for: a write slower than the editor's patience (a
/// loaded machine) ends from the main loop
#[track_caller]
fn events_come(w: *mut World, expected: &str) {
    for _ in 0..500 {
        if !EVENTS.with(|e| e.borrow().is_empty()) {
            break;
        }
        settle(w, 10);
    }
    events_are(expected);
}

fn st(w: *mut World) -> *mut EditorModeState {
    // SAFETY: a world
    unsafe { (*w).st.ptr() }
}

fn tabp(w: *mut World) -> Tab {
    // SAFETY: a world
    unsafe { (*w).tab.clone() }
}

fn buf(w: *mut World) -> *mut g::GtkTextBuffer {
    // SAFETY: a world
    unsafe { (&(*w).tab).buffer.ptr() }
}

fn key(w: *mut World, keyval: i32, mods: gdk::GdkModifierType) -> bool {
    emacs_handle_key(&tabp(w), keyval as c_uint, mods as c_uint) != 0
}

/// Feed the minibuffer's key controller
fn mb_key(w: *mut World, keyval: i32, mods: gdk::GdkModifierType) -> bool {
    let mut r: gboolean = 0;
    let mut fed = false;
    // SAFETY: the entry's controllers, each a new reference dropped here
    unsafe {
        let ctrls = g::gtk_widget_observe_controllers((*st(w)).emacs_mb_entry.p());
        let n = gtk4::gio::ffi::g_list_model_get_n_items(ctrls);
        let mut i = 0;
        while i < n && !fed {
            let c = gtk4::gio::ffi::g_list_model_get_item(ctrls, i) as *mut go::GObject;
            if go::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0
                && g::gtk_event_controller_get_propagation_phase(c.cast()) == g::GTK_PHASE_CAPTURE
            {
                go::g_signal_emit_by_name(c, c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, mods as c_uint,
                                          &mut r as *mut gboolean);
                fed = true;
            }
            go::g_object_unref(c);
            i += 1;
        }
        go::g_object_unref(ctrls.cast());
    }
    assert!(fed);
    r != 0
}

/// Characters typed in the minibuffer, one at a time
fn type_(w: *mut World, text: &str) {
    for ch in text.chars() {
        let mut b = [0u8; 4];
        let s = ch.encode_utf8(&mut b);
        let mut pos: c_int = -1;
        // SAFETY: the entry; s.len() bytes of UTF-8
        unsafe {
            g::gtk_editable_insert_text((*st(w)).emacs_mb_entry.p().cast(), s.as_ptr().cast(), s.len() as c_int, &mut pos)
        };
    }
}

fn set_entry(w: *mut World, text: &str) {
    let c = cstr(text);
    // SAFETY: the entry
    unsafe { g::gtk_editable_set_text((*st(w)).emacs_mb_entry.p().cast(), c.as_ptr()) };
}

fn activate(w: *mut World, text: &str) {
    set_entry(w, text);
    // SAFETY: the entry
    unsafe { go::g_signal_emit_by_name((*st(w)).emacs_mb_entry.p().cast(), c"activate".as_ptr()) };
}

fn label(l: *mut GtkWidget) -> String {
    // SAFETY: a label
    unsafe { borrowed(g::gtk_label_get_text(l.cast())).unwrap_or("").to_string() }
}

fn echo(w: *mut World) -> String {
    // SAFETY: the world's state
    label(unsafe { (*st(w)).emacs_mb_echo.p() })
}

fn entry(w: *mut World) -> String {
    // SAFETY: the entry
    unsafe { borrowed(g::gtk_editable_get_text((*st(w)).emacs_mb_entry.p().cast())).unwrap_or("").to_string() }
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn has_class(w: *mut GtkWidget, class: &CStr) -> bool {
    // SAFETY: a widget, a C string
    unsafe { g::gtk_widget_has_css_class(w, class.as_ptr()) != 0 }
}

fn mini_mode(w: *mut World) -> EmacsMiniMode {
    // SAFETY: the world's state
    unsafe { (*st(w)).emacs_mini_mode }
}

fn emacs_echo_(w: *mut World, msg: Option<&str>) {
    emacs_echo(&tabp(w), msg.unwrap_or_default());
}

/// The cursor's line after an alignment, as an event: its leading spaces
/// (the padding of a width) and the alignment tags on it
fn note_align(w: *mut World) {
    const NAMES: [&str; 4] = ["align-left", "align-center", "align-right", "align-fill"];
    // SAFETY: the world's buffer, its tags
    unsafe {
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_mark(buf(w), &mut it, g::gtk_text_buffer_get_insert(buf(w)));
        g::gtk_text_iter_set_line_offset(&mut it, 0);
        let mut end = it;
        if g::gtk_text_iter_ends_line(&end) == 0 {
            g::gtk_text_iter_forward_to_line_end(&mut end);
        }
        let line = owned(g::gtk_text_iter_get_text(&it, &end)).unwrap_or_default();
        let pad = line.bytes().take_while(|&b| b == b' ').count();
        events_push(&format!("[{} {}", pad, &line[pad..]));
        let table = g::gtk_text_buffer_get_tag_table(buf(w));
        for name in NAMES {
            let c = cstr(name);
            let t = g::gtk_text_tag_table_lookup(table, c.as_ptr());
            if t.is_null() {
                continue;
            }
            let mut p = it;
            let mut on = false;
            while !on && g::gtk_text_iter_compare(&p, &end) <= 0 {
                on = g::gtk_text_iter_has_tag(&p, t) != 0;
                if g::gtk_text_iter_forward_char(&mut p) == 0 {
                    break;
                }
            }
            if on {
                events_push(&format!(" {name}"));
            }
        }
        events_push("]");
    }
}

/// The text, as an event
fn note_text(w: *mut World) {
    let t = text_of(w);
    events_push(&format!("[{t}]"));
}

fn cursor(w: *mut World) -> c_int {
    // SAFETY: the world's buffer
    unsafe {
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_mark(buf(w), &mut it, g::gtk_text_buffer_get_insert(buf(w)));
        g::gtk_text_iter_get_offset(&it)
    }
}

fn bound(w: *mut World) -> c_int {
    // SAFETY: the world's buffer
    unsafe {
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_mark(buf(w), &mut it, g::gtk_text_buffer_get_selection_bound(buf(w)));
        g::gtk_text_iter_get_offset(&it)
    }
}

fn cursor_at(w: *mut World, offset: c_int) {
    // SAFETY: the world's buffer
    unsafe {
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut it, offset);
        g::gtk_text_buffer_place_cursor(buf(w), &it);
    }
}

fn mark_of(w: *mut World) -> c_int {
    // SAFETY: the world's buffer and mark
    unsafe {
        assert!(!(*st(w)).emacs_mark.is_none());
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_mark(buf(w), &mut it, (*st(w)).emacs_mark.as_ref().map_or(null_mut(), |m| glib::object::ObjectType::as_ptr(m)));
        g::gtk_text_iter_get_offset(&it)
    }
}

fn text_of(w: *mut World) -> String {
    // SAFETY: the world's buffer
    unsafe {
        let (mut a, mut e) = (iter(), iter());
        g::gtk_text_buffer_get_bounds(buf(w), &mut a, &mut e);
        owned(g::gtk_text_buffer_get_text(buf(w), &a, &e, 1)).unwrap_or_default()
    }
}

#[track_caller]
fn assert_text(w: *mut World, expected: &str) {
    assert_eq!(text_of(w), expected);
}

fn set_text(w: *mut World, text: &str) {
    let c = cstr(text);
    // SAFETY: the world's buffer
    unsafe { g::gtk_text_buffer_set_text(buf(w), c.as_ptr(), -1) };
}

/// The ranges of a tag, as "[a b] [c d]"
fn tag_ranges(w: *mut World, name: &str) -> String {
    let mut s = String::new();
    let c = cstr(name);
    // SAFETY: the world's buffer, its tags
    unsafe {
        let t = g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(buf(w)), c.as_ptr());
        if t.is_null() {
            return s;
        }
        let mut it = iter();
        g::gtk_text_buffer_get_start_iter(buf(w), &mut it);
        loop {
            if g::gtk_text_iter_starts_tag(&it, t) != 0 {
                let sep = if !s.is_empty() { " " } else { "" };
                s.push_str(&format!("{sep}[{}", g::gtk_text_iter_get_offset(&it)));
            }
            if g::gtk_text_iter_ends_tag(&it, t) != 0 {
                s.push_str(&format!(" {}]", g::gtk_text_iter_get_offset(&it)));
            }
            if g::gtk_text_iter_forward_char(&mut it) == 0 {
                break;
            }
        }
        if g::gtk_text_iter_ends_tag(&it, t) != 0 {
            s.push_str(&format!(" {}]", g::gtk_text_iter_get_offset(&it)));
        }
    }
    s
}

#[track_caller]
fn assert_tag(w: *mut World, name: &str, expected: &str) {
    assert_eq!(tag_ranges(w, name), expected);
}

/// The strings of a GPtrArray of strings
fn strings(a: &Option<Vec<String>>) -> Vec<String> {
    a.clone().unwrap_or_default()
}

// ---------------------------------------------------------------------------

fn build() {
    if no_display() {
        return;
    }
    let w = world_new(Some("notes.txt"), "x");
    let s = st(w);
    // SAFETY: the world's state and widgets
    unsafe {
        assert!(g::gtk_widget_get_parent((*s).emacs_modeline.p()) == (*s).emacs_box.p());
        assert!(g::gtk_widget_get_next_sibling((*s).emacs_modeline.p()) == (*s).emacs_minibuffer.p());
        assert!(has_class((*s).emacs_modeline.p(), c"emacs-modeline"));
        assert!(has_class((*s).emacs_minibuffer.p(), c"emacs-minibuffer"));
        assert_eq!(g::gtk_orientable_get_orientation((*s).emacs_box.p().cast()), g::GTK_ORIENTATION_VERTICAL);
        assert_eq!(g::gtk_box_get_spacing((*s).emacs_modeline.p().cast()), 6);
        assert_eq!(g::gtk_box_get_spacing((*s).emacs_minibuffer.p().cast()), 0);
        // the modeline: status, name, position, line / column, VC, modes, dashes
        let order = [(*s).emacs_ml_status.p(), (*s).emacs_ml_bufname.p(), (*s).emacs_ml_pos.p(), (*s).emacs_ml_linecol.p(),
                     (*s).emacs_ml_vc.p(), (*s).emacs_ml_modes.p()];
        let mut c = g::gtk_widget_get_first_child((*s).emacs_modeline.p());
        for o in order {
            assert!(c == o);
            c = g::gtk_widget_get_next_sibling(c);
        }
        assert!(!c.is_null());
        assert!(g::gtk_widget_get_next_sibling(c).is_null());
        assert_eq!(label((*s).emacs_ml_status.p()), "-U:--- ");
        assert!(has_class((*s).emacs_ml_status.p(), c"emacs-modeline-status"));
        assert_eq!(label((*s).emacs_ml_bufname.p()), "notes.txt");
        assert!(has_class((*s).emacs_ml_bufname.p(), c"emacs-modeline-bufname"));
        assert_eq!(g::gtk_label_get_ellipsize((*s).emacs_ml_bufname.p().cast()), gtk4::pango::ffi::PANGO_ELLIPSIZE_MIDDLE);
        assert_eq!(label((*s).emacs_ml_modes.p()), "  (Text Fill)  ");
        assert!(has_class((*s).emacs_ml_modes.p(), c"emacs-modeline-mode"));
        assert_eq!(g::gtk_label_get_ellipsize((*s).emacs_ml_modes.p().cast()), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
        let cur = g::gtk_widget_get_cursor((*s).emacs_ml_modes.p());
        assert_eq!(if !cur.is_null() { borrowed(gdk::gdk_cursor_get_name(cur)) } else { None }, Some("pointer"));
        let mut click = false;
        let ctrls = g::gtk_widget_observe_controllers((*s).emacs_ml_modes.p());
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(ctrls) {
            let o = gtk4::gio::ffi::g_list_model_get_item(ctrls, i) as *mut go::GObject;
            if go::g_type_check_instance_is_a(o.cast(), g::gtk_gesture_click_get_type()) != 0 {
                let t = (*(*o).g_type_instance.g_class).g_type;
                click = go::g_signal_has_handler_pending(o.cast(), go::g_signal_lookup(c"released".as_ptr(), t), 0, 0)
                    != 0;
            }
            go::g_object_unref(o);
        }
        go::g_object_unref(ctrls.cast());
        assert!(click);
        assert_eq!(label((*s).emacs_ml_pos.p()), "Top");
        assert_eq!(label((*s).emacs_ml_linecol.p()), "L1 C1");
        assert_eq!(label((*s).emacs_ml_vc.p()), "");
        assert_eq!(g::gtk_label_get_ellipsize((*s).emacs_ml_vc.p().cast()), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
        for l in [(*s).emacs_ml_pos.p(), (*s).emacs_ml_linecol.p(), (*s).emacs_ml_vc.p()] {
            assert!(has_class(l, c"emacs-modeline-pos"));
        }
        // the dashes, clipped, fill the rest
        assert!(go::g_type_check_instance_is_a(c.cast(), g::gtk_scrolled_window_get_type()) != 0);
        let dash = g::gtk_viewport_get_child(g::gtk_scrolled_window_get_child(c.cast()).cast());
        assert!(go::g_type_check_instance_is_a(dash.cast(), g::gtk_label_get_type()) != 0);
        assert_eq!(label(dash).len(), 80);
        assert_ne!(g::gtk_widget_get_hexpand(dash), 0);
        assert_eq!(g::gtk_label_get_xalign(dash.cast()), 0.0);
        assert!(has_class(dash, c"emacs-modeline-pos"));
        // the minibuffer: prompt, entry (hidden), echo
        let c = g::gtk_widget_get_first_child((*s).emacs_minibuffer.p());
        assert!(c == (*s).emacs_mb_prompt.p());
        assert!(g::gtk_widget_get_next_sibling(c) == (*s).emacs_mb_entry.p());
        assert!(g::gtk_widget_get_next_sibling((*s).emacs_mb_entry.p()) == (*s).emacs_mb_echo.p());
        assert!(!visible((*s).emacs_mb_prompt.p()));
        assert!(has_class((*s).emacs_mb_prompt.p(), c"emacs-minibuffer-prompt"));
        assert!(!visible((*s).emacs_mb_entry.p()));
        assert!(has_class((*s).emacs_mb_entry.p(), c"emacs-minibuffer-entry"));
        assert!(has_class((*s).emacs_mb_entry.p(), c"flat"));
        assert_eq!(g::gtk_widget_get_margin_end((*s).emacs_mb_entry.p()), 8);
        assert_ne!(g::gtk_widget_get_hexpand((*s).emacs_mb_entry.p()), 0);
        assert_eq!(echo(w), "Emacs mode ready");
        assert!(visible((*s).emacs_mb_echo.p()));
        assert_ne!(g::gtk_widget_get_hexpand((*s).emacs_mb_echo.p()), 0);
        assert_eq!(g::gtk_label_get_xalign((*s).emacs_mb_echo.p().cast()), 0.0);
        assert_eq!(g::gtk_label_get_ellipsize((*s).emacs_mb_echo.p().cast()), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
        assert!(has_class((*s).emacs_mb_echo.p(), c"emacs-minibuffer-echo"));
    }
    world_free(w);
    // no name: *scratch*
    let w = world_new(None, "");
    // SAFETY: the world's state
    assert_eq!(label(unsafe { (*st(w)).emacs_ml_bufname.p() }), "*scratch*");
    world_free(w);
}

fn echo_case() {
    if no_display() {
        return;
    }
    let w = world_new(Some("a.txt"), "x");
    // SAFETY: the world's tab, state and widgets
    unsafe {
        g::gtk_widget_add_css_class((&(*w).st).emacs_mb_echo.p(), c"editor-diag-error".as_ptr());
        (&mut (*w).st).diag_shown = 1;
        emacs_echo_(w, Some("hello"));
        assert_eq!(echo(w), "hello");
        assert_eq!((&(*w).st).diag_shown, 0);
        assert!(!has_class((&(*w).st).emacs_mb_echo.p(), c"editor-diag-error"));
        assert!(has_class((&(*w).st).emacs_mb_echo.p(), c"emacs-minibuffer-echo"));
        emacs_echo_(w, None);
        assert_eq!(echo(w), "");
        // no widgets yet: the state only
        let l = (&mut (*w).st).emacs_mb_echo.take();
        (&mut (*w).st).diag_shown = 1;
        emacs_echo_(w, Some("x"));
        assert_eq!((&(*w).st).diag_shown, 0);
        (&mut (*w).st).emacs_mb_echo = l;
        // no mode state
        mode_state_take(&(*w).tab);
        emacs_echo_(w, Some("y"));
        (*w).st.plant(&(*w).tab);
        assert_eq!(echo(w), "");
    }
    world_free(w);
}

fn on_answer(tab: &lookin::core::app_types::Tab, text: Option<&str>, d: Option<&str>) {
    let tab = tab;
    let w = the_world();
    ANSWERS.with(|a| a.set(a.get() + 1));
    // closed before the callback
    // SAFETY: the world of the case
    unsafe {
        assert_eq!((&(*w).st).emacs_mini_mode, EMACS_MINI_NONE);
        assert!((&(*w).st).emacs_prompt_cb.is_none());
        assert!((&(*w).st).emacs_prompt_data.is_none());
    }
    events_push(&format!("[answer {} '{}' {}]", tab_id(Some(tab)), text.unwrap_or("(null)"), d.unwrap_or("-")));
    if d == Some("again") {
        emacs_prompt(&tab, "Next: ", "", answer_cb(), Some("next".into()));
    }
}

fn answer_cb() -> EmacsPromptFunc {
    Some(std::rc::Rc::new(on_answer))
}

fn names(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn prompt_(w: *mut World, prompt: &str, initial: Option<&str>, cb: EmacsPromptFunc, data: Option<&str>) {
    emacs_prompt(&tabp(w), prompt, initial.unwrap_or_default(), cb, data.map(String::from));
}

fn set_completions(w: *mut World, a: Vec<String>, word: bool) {
    emacs_prompt_set_completions(&tabp(w), a, word);
}

fn close_mb(w: *mut World) {
    emacs_close_minibuffer(&tabp(w));
}

fn prompt() {
    if no_display() {
        return;
    }
    let w = world_new(Some("a.txt"), "x");
    let st = st(w);
    // SAFETY: the world's state and widgets
    unsafe {
        g::gtk_widget_grab_focus((&(*w).tab).view.ptr());
        prompt_(w, "Question: ", Some("init"), answer_cb(), Some("d1"));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_CALLBACK);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "Question: ");
        assert_eq!(entry(w), "init");
        assert_eq!(g::gtk_editable_get_position((*st).emacs_mb_entry.p().cast()), 4);
        assert!(visible((*st).emacs_mb_prompt.p()));
        assert!(visible((*st).emacs_mb_entry.p()));
        assert!(!visible((*st).emacs_mb_echo.p()));
        assert!(g::gtk_widget_has_focus((*st).emacs_mb_entry.p()) != 0
            || g::gtk_widget_is_focus((*st).emacs_mb_entry.p()) != 0
            || g::gtk_widget_is_ancestor(g::gtk_root_get_focus((*w).win.cast()), (*st).emacs_mb_entry.p()) != 0);
        assert_eq!((*st).emacs_prompt_data.as_deref(), Some("d1"));
        assert!((*st).emacs_completions.is_none()); // none for a prompt
        // another prompt replaces it (its data freed)
        prompt_(w, "Other: ", None, answer_cb(), Some("again"));
        assert_eq!(entry(w), "");
        activate(w, "yes");
        assert_eq!(ANSWERS.with(Cell::get), 1);
        // the callback asked again
        events_are("[answer t0 'yes' again]");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_CALLBACK);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "Next: ");
        assert_eq!((*st).emacs_prompt_data.as_deref(), Some("next"));
        activate(w, "");
        events_are("[answer t0 '' next]");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        assert!(!visible((*st).emacs_mb_prompt.p()));
        assert!(!visible((*st).emacs_mb_entry.p()));
        assert!(visible((*st).emacs_mb_echo.p()));
        assert_ne!(g::gtk_widget_is_focus((&(*w).tab).view.ptr()), 0);
        // no callback: closed only
        prompt_(w, "Q: ", Some(""), None, None);
        activate(w, "x");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        events_are("");
        // typing hides the hint; C-g and Escape quit; Ctrl+Tab does nothing
        prompt_(w, "Q: ", Some(""), answer_cb(), None);
        g::gtk_widget_set_visible((*st).emacs_mb_echo.p(), 1);
        type_(w, "a");
        assert!(!visible((*st).emacs_mb_echo.p()));
        assert!(mb_key(w, gdk::GDK_KEY_Tab, gdk::GDK_CONTROL_MASK));
        assert!(!visible((*st).emacs_mb_echo.p()));
        assert!(mb_key(w, gdk::GDK_KEY_Tab, gdk::GDK_ALT_MASK));
        assert!(!visible((*st).emacs_mb_echo.p()));
        assert!(!mb_key(w, gdk::GDK_KEY_a, 0));
        assert!(!mb_key(w, gdk::GDK_KEY_g, 0));
        assert!(mb_key(w, gdk::GDK_KEY_G, gdk::GDK_CONTROL_MASK));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        assert_eq!(echo(w), "Quit");
        prompt_(w, "Q: ", Some(""), answer_cb(), None);
        emacs_echo_(w, Some(""));
        assert!(mb_key(w, gdk::GDK_KEY_Escape, 0));
        assert_eq!(echo(w), "Quit");
        assert_eq!(ANSWERS.with(Cell::get), 2);
    }
    world_free(w);
}

#[track_caller]
fn complete(w: *mut World, text: &str, entry_after: &str, hint: Option<&str>) {
    set_entry(w, text);
    // SAFETY: the entry
    unsafe { g::gtk_editable_set_position((*st(w)).emacs_mb_entry.p().cast(), 0) };
    assert!(mb_key(w, gdk::GDK_KEY_Tab, 0));
    assert_eq!(entry(w), entry_after);
    if let Some(hint) = hint {
        assert_eq!(echo(w), hint);
    }
    // SAFETY: the world's state
    assert!(visible(unsafe { (*st(w)).emacs_mb_echo.p() }));
}

fn completion() {
    if no_display() {
        return;
    }
    let w = world_new(Some("a.txt"), "x");
    let st = st(w);
    // SAFETY: the world's state and widgets
    unsafe {
        prompt_(w, "Tags: ", Some(""), answer_cb(), None);
        complete(w, "x", "x", Some("[No completions]"));
        set_completions(w, names(&[]), false);
        complete(w, "x", "x", Some("[No completions]"));
        set_completions(w, names(&["alpha", "alpine", "beta"]), false);
        assert_eq!((*st).emacs_complete_word, 0);
        complete(w, "a", "alp", Some("{alpha | alpine}"));
        assert_eq!(g::gtk_editable_get_position((*st).emacs_mb_entry.p().cast()), 3);
        complete(w, "alp", "alp", Some("{alpha | alpine}"));
        g::gtk_editable_set_position((*st).emacs_mb_entry.p().cast(), 1);
        complete(w, "b", "beta", Some("[Sole completion]"));
        assert_eq!(g::gtk_editable_get_position((*st).emacs_mb_entry.p().cast()), 4);
        complete(w, "beta", "beta", Some("[Sole completion]"));
        complete(w, "z", "z", Some("[No match]"));
        complete(w, "", "", Some("{alpha | alpine | beta}"));
        // the whole text, not the last word
        complete(w, "x b", "x b", Some("[No match]"));
        // the last word (after ':' or ' ')
        set_completions(w, names(&["work", "home", "worm"]), true);
        assert_ne!((*st).emacs_complete_word, 0);
        complete(w, "home:wo", "home:wor", Some("{work | worm}"));
        complete(w, "a b:h", "a b:home", Some("[Sole completion]"));
        complete(w, "x h", "x home", Some("[Sole completion]"));
        complete(w, "h:", "h:", Some("{work | home | worm}"));
        // never half a character: é and è share their first byte
        set_completions(w, names(&["éa", "èb"]), false);
        complete(w, "", "", Some("{éa | èb}"));
        set_completions(w, names(&["été", "étage"]), false);
        complete(w, "", "ét", Some("{été | étage}"));
        // at most 30 listed
        let many: Vec<String> = (0..31).map(|i| format!("n{i:02}")).collect();
        set_completions(w, names(&many.iter().map(String::as_str).collect::<Vec<_>>()), false);
        complete(w, "n", "n", None);
        assert!(echo(w).starts_with("{n00 | n01 | "));
        assert!(echo(w).ends_with(" | n29 | ...}"));
        assert!(!echo(w).contains("n30"));
        let many: Vec<String> = (0..30).map(|i| format!("n{i:02}")).collect();
        set_completions(w, names(&many.iter().map(String::as_str).collect::<Vec<_>>()), false);
        complete(w, "n", "n", None);
        assert!(echo(w).ends_with(" | n29}"));
        // Shift+Tab and the keypad's Tab complete too
        set_completions(w, names(&["zeta"]), false);
        set_entry(w, "z");
        assert!(mb_key(w, gdk::GDK_KEY_ISO_Left_Tab, gdk::GDK_SHIFT_MASK));
        assert_eq!(entry(w), "zeta");
        set_entry(w, "z");
        assert!(mb_key(w, gdk::GDK_KEY_KP_Tab, 0));
        assert_eq!(entry(w), "zeta");
        // a prompt drops the completions; closing too
        prompt_(w, "Again: ", Some(""), answer_cb(), None);
        assert!((*st).emacs_completions.is_none());
        set_completions(w, names(&["a"]), true);
        close_mb(w);
        assert!((*st).emacs_completions.is_none());
        assert!((*st).emacs_prompt_cb.is_none());
        assert_eq!((*st).emacs_prefix, EMACS_PREFIX_NONE);
    }
    world_free(w);
}

#[track_caller]
fn mx(w: *mut World, cmd: &str) {
    assert!(key(w, gdk::GDK_KEY_x, gdk::GDK_ALT_MASK));
    assert_eq!(mini_mode(w), EMACS_MINI_MX);
    activate(w, cmd);
}

fn mx_case() {
    if no_display() {
        return;
    }
    let mut w = world_new(Some("a.txt"), "hello world");
    let mut st = st(w);
    // SAFETY: the world's app, tab, state and widgets
    unsafe {
        assert!(key(w, gdk::GDK_KEY_X, gdk::GDK_ALT_MASK));
        assert_eq!(label((*st).emacs_mb_prompt.p()), "M-x ");
        assert!((*st).emacs_completions.is_some());
        assert_eq!((*st).emacs_complete_word, 0);
        let names = strings(&(*st).emacs_completions);
        assert_eq!(names[0], "auto-revert-mode");
        for name in ["write-file", "transpose-words", "fill-paragraph"] {
            assert!(names.iter().any(|n| n == name));
        }
        for i in 1..names.len() {
            assert!(names[i - 1].as_bytes() < names[i].as_bytes());
        }
        complete(w, "set-justification-c", "set-justification-center", Some("[Sole completion]"));
        close_mb(w);
        // unknown: the text as typed
        mx(w, "Nosuch Thing");
        assert_eq!(echo(w), "[Undefined command: Nosuch Thing]");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        // goto-line: a second prompt, then the line
        mx(w, "  Goto-Line ");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_GOTO_LINE);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "Goto line: ");
        set_text(w, "hello\nworld");
        activate(w, "12abc"); // past the last line: the end
        events_are("");
        assert_eq!(cursor(w), 11);
        set_text(w, "hello world");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        // query-replace: the query, the replacement
        mx(w, "query-replace");
        assert_eq!(label((*st).emacs_mb_prompt.p()), "Query replace: ");
        activate(w, "o");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_QUERY_REPLACE_REP);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "Query replace o with: ");
        close_mb(w);
        // commands of editor_modes
        set_text(w, "aaaa bbbb");
        mx(w, "fill-paragraph");
        events_are("");
        assert_text(w, "aaaa bbbb");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        const ALIGN: [(&str, &str, &str); 4] = [
            ("set-justification-center", "[35 aaaa bbbb]", "Center justified"), // 80 columns
            ("set-justification-left", "[0 aaaa bbbb]", "Left justified"),
            ("set-justification-right", "[71 aaaa bbbb]", "Right justified"),
            ("set-justification-full", "[71 aaaa bbbb align-fill]", "Full justified"),
        ];
        for (cmd, ev, e) in ALIGN {
            mx(w, cmd);
            note_align(w);
            events_are(ev);
            assert_eq!(echo(w), e);
            assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        }
        mx(w, "visual-line-mode");
        events_are("");
        assert_eq!(g::gtk_text_view_get_wrap_mode((&(*w).tab).view.ptr().cast()), g::GTK_WRAP_WORD_CHAR);
        assert_eq!(echo(w), "Visual-Line mode enabled");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        mx(w, "toggle-truncate-lines");
        events_are("");
        assert_eq!(g::gtk_text_view_get_wrap_mode((&(*w).tab).view.ptr().cast()), g::GTK_WRAP_NONE);
        assert_eq!(echo(w), "Visual-Line mode disabled");
        // the view's numbers toggled (the real editor_toggle_line_numbers())
        diff_gutter_attach((&(*w).tab).view.ptr(), 1);
        assert_eq!(diff_gutter_get_line_numbers((&(*w).tab).view.ptr()), 0);
        mx(w, "display-line-numbers-mode");
        events_are("");
        assert_ne!(diff_gutter_get_line_numbers((&(*w).tab).view.ptr()), 0);
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        // undo / redo
        set_text(w, "hello world");
        let mut it = iter();
        g::gtk_text_buffer_get_end_iter(buf(w), &mut it);
        g::gtk_text_buffer_insert(buf(w), &mut it, c"!".as_ptr(), -1);
        mx(w, "undo");
        assert_text(w, "hello world");
        assert_eq!(echo(w), "Undo!");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        mx(w, "redo");
        assert_text(w, "hello world!");
        assert_eq!(echo(w), "Redo!");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        // major modes
        mx(w, "Org-Mode");
        events_are("");
        assert_eq!((&(*w).tab).mode.get(), EDITOR_MODE_ORGMODE); // the real editor_set_tab_mode()
        assert!(!(&(*w).tab).text_mode.get());
        assert_eq!(echo(w), "Org-mode enabled");
        // the minibuffer closed by the new mode's bars (editor_set_tab_mode)
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        mx(w, "text-mode");
        events_are("");
        assert_eq!((&(*w).tab).mode.get(), EDITOR_MODE_EMACS);
        assert!((&(*w).tab).text_mode.get());
        assert_eq!(echo(w), "Text mode enabled");
        (&(*w).tab).text_mode.set(false);
        // Org commands only on Org tabs
        mx(w, "org-cycle");
        assert_eq!(echo(w), "[Undefined command: org-cycle]");
        // dunnet: its buffer opened (the real editor_open_buffer(): an Emacs
        // buffer tab in the preview notebook), closed
        (*(*w).app).notebook.set_ptr(go::g_object_ref_sink(g::gtk_notebook_new().cast()).cast());
        mx(w, " Dunnet ");
        events_are("");
        let dungeon = made_view(w).expect("a new view");
        assert_eq!(crate::support::text(&(*dungeon).name).as_deref(), Some("*dungeon*"));
        assert_eq!((*dungeon).mode.get(), EDITOR_MODE_EMACS);
        assert!((*dungeon).is_buffer.get());
        assert!((*dungeon).nb.ptr() == (*(*w).app).notebook.ptr());
        editor_close_tab((*w).app, &dungeon);
        assert!(made_view(w).is_none());
        go::g_object_unref((*(*w).app).notebook.ptr().cast());
        (*(*w).app).notebook.clear();
        (*(*w).app).set_last_focused(Some(&tabp(w)));
        g::gtk_widget_grab_focus((&(*w).tab).view.ptr());
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        // auto-revert-mode toggles
        mx(w, "auto-revert-mode");
        assert_ne!((*st).emacs_auto_revert, 0);
        assert_eq!(echo(w), "Auto-Revert mode enabled in current buffer");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        mx(w, "auto-revert-mode");
        assert_eq!((*st).emacs_auto_revert, 0);
        assert_eq!(echo(w), "Auto-Revert mode disabled in current buffer");
        // without a file
        mx(w, "revert-buffer");
        assert_eq!(echo(w), "Buffer does not seem to be associated with any file");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        mx(w, "save-buffer");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_WRITE_FILE);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "Write file: ");
        assert_eq!(entry(w), "");
        activate(w, "");
        events_are("");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        mx(w, "write-file");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_WRITE_FILE);
        if (*w).dir.is_none() {
            (*w).dir = Some(tmp_dir("test-emacs-XXXXXX"));
        }
        let target = (*w).dir.as_ref().unwrap().join("new.txt").to_string_lossy().into_owned();
        let text = text_of(w);
        activate(w, &target);
        events_come(w, "[save t0]"); // (written: the files changed)
        // written there, the tab that file now
        let written = std::fs::read_to_string(&target).expect("written");
        assert_eq!(written, text);
        assert_eq!(crate::support::text(&(&(*w).tab).path).as_deref(), Some(target.as_str()));
        assert_eq!(crate::support::text(&(&(*w).tab).name).as_deref(), Some("new.txt"));
        assert_eq!(echo(w), format!("Wrote {target}"));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        // code commands: code navigation (a message without a server)
        mx(w, "lsp-rename");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        // a part of a name is no command
        mx(w, "xundo");
        assert_eq!(echo(w), "[Undefined command: xundo]");
        mx(w, "revert-buffer-x");
        assert_eq!(echo(w), "[Undefined command: revert-buffer-x]");
    }
    world_free(w);
    // on an Org tab: its names offered and its commands
    w = world_new(Some("a.org"), "* A\nx\n* B");
    st = self::st(w);
    // SAFETY: the world's state
    unsafe {
        assert!(key(w, gdk::GDK_KEY_x, gdk::GDK_ALT_MASK));
        assert!(strings(&(*st).emacs_completions).len() > 29);
        let names = strings(&(*st).emacs_completions);
        let mut found = false;
        for i in 0..names.len() {
            if names[i] == "org-cycle" {
                found = true;
            }
            if i > 0 {
                assert!(names[i - 1].as_bytes() < names[i].as_bytes());
            }
        }
        assert!(found);
        close_mb(w);
        mx(w, "org-nosuch");
        assert_eq!(echo(w), "[Undefined command: org-nosuch]");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        emacs_echo_(w, Some(""));
        mx(w, "ORG-SHOW-ALL");
        assert_ne!(echo(w), "[Undefined command: org-show-all]");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
    }
    world_free(w);
}

fn write_file(path: &str, text: &str, mtime_s: i64) {
    set_contents(path, text);
    let c = cstr(path);
    // SAFETY: a new GFile dropped here
    unsafe {
        let f = gtk4::gio::ffi::g_file_new_for_path(c.as_ptr());
        gtk4::gio::ffi::g_file_set_attribute_uint64(f, c"time::modified".as_ptr(), mtime_s as u64,
                                                    gtk4::gio::ffi::G_FILE_QUERY_INFO_NONE, null_mut(), null_mut());
        go::g_object_unref(f.cast());
    }
}

fn notify_hook(tab: &lookin::core::app_types::Tab, msg: &str, is_error: bool) {
    let tab = tab;
    events_push(&format!("[notify {} {msg} {}]", tab_id(Some(tab)), is_error as c_int));
}

fn auto_reload_hook(tab: &lookin::core::app_types::Tab) -> bool {
    let tab = tab;
    // SAFETY: the world's tab, its mode state NULL or an EditorModeState
    unsafe { !mode_state_ptr(tab).is_null() && (*mode_state_ptr(tab)).emacs_auto_revert != 0 }
}

static NOTIFY: EditorWatchHooks = EditorWatchHooks { auto_reload: None, notify: Some(notify_hook) };
static HOOKS: EditorWatchHooks = EditorWatchHooks { auto_reload: Some(auto_reload_hook), notify: None };

/// C-x C-s on a disk that keeps the write waiting: the editor goes on, what
/// is typed meanwhile stays unsaved, a second save writes it
fn save_busy_disk() {
    use gtk4::prelude::TextBufferExt;
    if no_display() {
        return;
    }
    let w = world_new(Some("f.txt"), "one");
    let dir = tmp_dir("emacs-XXXXXX");
    let path = dir.join("f.txt");
    let name = path.to_string_lossy().into_owned();
    write_file(&name, "disk", 1000000);
    let tab = tabp(w);
    tab.path.set(Some(name.as_bytes()));
    editor_watch_record(&tab);
    let buffer = lookin::editor::editor_defs::tab_buffer(&tab).expect("a buffer");
    let on_disk = || std::fs::read_to_string(&path).expect("readable");
    let save = || {
        assert!(key(w, gdk::GDK_KEY_x, gdk::GDK_CONTROL_MASK));
        assert!(key(w, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
    };
    let settle = || {
        while editor_watch_is_saving(&tab) {
            glib::MainContext::default().iteration(true);
        }
    };
    buffer.set_modified(true);
    let busy = Turn::take();
    save();
    assert_eq!(echo(w), format!("Saving file {name}..."));
    assert!(editor_watch_is_saving(&tab) && buffer.is_modified());
    buffer.insert_at_cursor("two ");
    drop(busy);
    settle();
    assert_eq!(on_disk(), "one");
    assert_eq!(echo(w), format!("Wrote {name}"));
    assert!(buffer.is_modified()); // "two " is not written
    // saved twice while the disk is busy: the last text, no question asked
    let busy = Turn::take();
    save();
    buffer.insert_at_cursor("three ");
    save();
    drop(busy);
    settle();
    assert_eq!(on_disk(), "two three one");
    assert!(!buffer.is_modified());
    std::fs::remove_dir_all(&dir).unwrap();
    world_free(w);
}

fn save_revert() {
    if no_display() {
        return;
    }
    let w = world_new(Some("f.txt"), "buffer");
    let st = st(w);
    // SAFETY: the world's app, tab, state and widgets
    unsafe {
        (*w).dir = Some(tmp_dir("emacs-XXXXXX"));
        let path = (*w).dir.as_ref().unwrap().join("f.txt").to_string_lossy().into_owned();
        write_file(&path, "disk\n", 1000000);
        (&(*w).tab).path.set(lookin::glib::take(gstr(&path)).as_deref());
        editor_watch_record(&tabp(w));
        // C-x C-s: saved
        assert!(key(w, gdk::GDK_KEY_x, gdk::GDK_CONTROL_MASK));
        assert!(key(w, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
        events_come(w, "[save t0]");
        assert!(crate::support::editor::is_tab((*(*w).app).last_focused(), &tabp(w)));
        let wrote = format!("Wrote {path}");
        assert_eq!(echo(w), wrote);
        // changed on disk: asked first
        write_file(&path, "changed\n", 2000000);
        (*(*w).app).set_last_focused(None);
        assert!(key(w, gdk::GDK_KEY_x, gdk::GDK_CONTROL_MASK));
        assert!(key(w, gdk::GDK_KEY_S, gdk::GDK_CONTROL_MASK));
        events_are("");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_CALLBACK);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "f.txt changed on disk; really save the buffer? (y/n) ");
        activate(w, "n");
        events_are("");
        assert_eq!(echo(w), "Save cancelled");
        mx(w, "save-buffer");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_CALLBACK);
        activate(w, " \tYes");
        events_come(w, "[save t0]");
        assert!(crate::support::editor::is_tab((*(*w).app).last_focused(), &tabp(w)));
        assert_eq!(echo(w), wrote);
        // removed on disk; the path as name without one
        let _ = std::fs::remove_file(&path);
        (&(*w).tab).name.clear();
        (&(*w).tab).name.clear();
        assert!(key(w, gdk::GDK_KEY_x, gdk::GDK_CONTROL_MASK));
        assert!(key(w, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
        let removed = format!("{path} removed on disk; really save the buffer? (y/n) ");
        assert_eq!(label((*st).emacs_mb_prompt.p()), removed);
        activate(w, "");
        assert_eq!(echo(w), "Save cancelled");
        (&(*w).tab).name.set(lookin::glib::take(gstr("f.txt")).as_deref());
        // revert: a clean buffer reloads at once
        write_file(&path, "from disk\n", 3000000);
        editor_watch_record(&tabp(w));
        g::gtk_text_buffer_set_modified(buf(w), 0);
        mx(w, "revert-buffer");
        assert_text(w, "from disk");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        // modified: asked
        set_text(w, "edited");
        g::gtk_text_buffer_set_modified(buf(w), 1);
        mx(w, "revert-buffer");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_CALLBACK);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "Revert buffer from file f.txt? (y/n) ");
        activate(w, "no");
        assert_eq!(echo(w), "Revert cancelled");
        assert_text(w, "edited");
        editor_watch_set_hooks(Some(&NOTIFY));
        events_clear();
        mx(w, "revert-buffer");
        activate(w, "y");
        assert_text(w, "from disk");
        events_are("[notify t0 Reverted buffer 'f.txt' 0]"); // with its notice
        editor_watch_set_hooks(None);
        // a note, saved by itself: no question
        set_text(w, "edited");
        g::gtk_text_buffer_set_modified(buf(w), 0);
        (&(*w).tab).is_buffer.set(true);
        mx(w, "revert-buffer");
        assert_text(w, "from disk");
        (&(*w).tab).is_buffer.set(false);
        // revert failing: its message
        let _ = std::fs::remove_file(&path);
        g::gtk_text_buffer_set_modified(buf(w), 0);
        emacs_echo_(w, Some(""));
        mx(w, "revert-buffer");
        assert_ne!(echo(w), "");
        // write-file shows the path
        mx(w, "write-file");
        assert_eq!(entry(w), path);
        close_mb(w);
        // C-x C-w too
        assert!(key(w, gdk::GDK_KEY_x, gdk::GDK_CONTROL_MASK));
        assert!(key(w, gdk::GDK_KEY_W, gdk::GDK_CONTROL_MASK));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_WRITE_FILE);
        assert_eq!(entry(w), path);
        close_mb(w);
        // another file that exists is not overwritten unasked
        let other = (*w).dir.as_ref().unwrap().join("other.txt").to_string_lossy().into_owned();
        write_file(&other, "precious\n", 3000000);
        for (answer, kept) in [("n", true), ("", true), ("y", false)] {
            set_text(w, "mine");
            mx(w, "write-file");
            activate(w, "other.txt"); // from the folder of the file
            assert_eq!(label((*st).emacs_mb_prompt.p()), "File other.txt exists; overwrite? (y/n) ");
            activate(w, answer);
            let on_disk = std::fs::read_to_string(&other).unwrap();
            assert_eq!(on_disk, if kept { "precious\n" } else { "mine\n" });
            assert_eq!(echo(w), if kept { "Canceled".to_string() } else { format!("Wrote {other}") });
        }
        // a new name, the file itself: at once
        for name in [other.as_str(), "new.txt", path.as_str()] {
            let _ = std::fs::remove_file(&path);
            mx(w, "write-file");
            activate(w, name);
            assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
            assert!(echo(w).starts_with("Wrote "));
        }
        // auto-revert checks the file at once (editor_modes' hook: reloaded)
        events_clear();
        editor_watch_set_hooks(Some(&HOOKS));
        write_file(&path, "auto\n", 4000000);
        g::gtk_text_buffer_set_modified(buf(w), 0);
        mx(w, "auto-revert-mode");
        settle(w, 50);
        assert_text(w, "auto");
        editor_watch_set_hooks(None);
        // C-x C-s without a file asks for one
        (&(*w).tab).path.clear();
        (&(*w).tab).path.clear();
        assert!(key(w, gdk::GDK_KEY_x, gdk::GDK_CONTROL_MASK));
        assert!(key(w, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_WRITE_FILE);
        assert_eq!(entry(w), "");
    }
    world_free(w);
}

fn prefixes() {
    if no_display() {
        return;
    }
    let w = world_new(Some("a.txt"), "one two\nthree");
    let st = st(w);
    let ctrl = gdk::GDK_CONTROL_MASK;
    let alt = gdk::GDK_ALT_MASK;
    // SAFETY: the world's app, tab, state and widgets
    unsafe {
        // modifiers alone wait
        assert!(key(w, gdk::GDK_KEY_x, ctrl));
        assert_eq!(echo(w), "C-x-");
        assert_eq!((*st).emacs_prefix, EMACS_PREFIX_CTRL_X);
        const MODS: [i32; 5] =
            [gdk::GDK_KEY_Shift_L, gdk::GDK_KEY_Control_R, gdk::GDK_KEY_Alt_L, gdk::GDK_KEY_Hyper_R,
             gdk::GDK_KEY_ISO_Level3_Shift];
        for m in MODS {
            assert!(!key(w, m, 0));
        }
        assert_eq!((*st).emacs_prefix, EMACS_PREFIX_CTRL_X);
        // C-x keys
        assert!(key(w, gdk::GDK_KEY_h, 0));
        assert_eq!((*st).emacs_prefix, EMACS_PREFIX_NONE);
        assert_eq!(echo(w), "Mark set (buffer)");
        assert_eq!(cursor(w).min(bound(w)), 0);
        assert_eq!(cursor(w).max(bound(w)), 13);
        let cx: [(i32, gdk::GdkModifierType, &str, Option<&str>); 14] = [
            (gdk::GDK_KEY_c, ctrl, "[close a.txt]", None),
            (gdk::GDK_KEY_C, ctrl, "[close a.txt]", None),
            (gdk::GDK_KEY_2, 0, "[split t0 down]", Some("")),
            (gdk::GDK_KEY_3, 0, "[split t0 right]", Some("")),
            (gdk::GDK_KEY_0, 0, "[close a.txt]", None),
            (gdk::GDK_KEY_1, 0, "", Some("")),
            (gdk::GDK_KEY_2, ctrl, "", Some("C-x C-2 is undefined")),
            (gdk::GDK_KEY_0, alt, "", Some("C-x M-0 is undefined")),
            (gdk::GDK_KEY_1, ctrl, "", Some("C-x C-1 is undefined")),
            (gdk::GDK_KEY_o, 0, "[next panel]", None),
            (gdk::GDK_KEY_Right, ctrl, "", Some("")), // the notebook: page 2
            (gdk::GDK_KEY_Left, 0, "", Some("")),     // page 1
            (gdk::GDK_KEY_f, ctrl, "", None),
            (gdk::GDK_KEY_z, 0, "", Some("C-x z is undefined")),
        ];
        // The tab's page in a notebook of three of the editor panel, the second
        // shown (the real editor: closes ask, answered Cancel, for the buffer
        // made modified; splits make a second view, closed; C-x 1 has no other
        // view to close)
        (*(*w).app).editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_box_append((*w).bx.cast(), (*(*w).app).editor_box.ptr());
        g::gtk_window_set_default_size((*w).win.cast(), 1000, 700);
        let nb: *mut GtkWidget = go::g_object_ref(g::gtk_notebook_new().cast()).cast();
        g::gtk_box_append((*(*w).app).editor_box.ptr().cast(), nb);
        for _ in 0..3 {
            g::gtk_notebook_append_page(nb.cast(), g::gtk_label_new(c"p".as_ptr()), null_mut());
        }
        (&(*w).tab).container.set_ptr(g::gtk_notebook_get_nth_page(nb.cast(), 1));
        (&(*w).tab).nb.set_ptr(nb);
        g::gtk_notebook_set_current_page(nb.cast(), 1);
        for (keyval, mods, ev, e) in cx {
            let modified = g::gtk_text_buffer_get_modified(buf(w));
            g::gtk_text_buffer_set_modified(buf(w), 1);
            assert!(key(w, gdk::GDK_KEY_x, ctrl));
            assert!(key(w, keyval, mods));
            log_split(w);
            g::gtk_text_buffer_set_modified(buf(w), modified);
            events_are(ev);
            if keyval == gdk::GDK_KEY_Right {
                assert_eq!(g::gtk_notebook_get_current_page(nb.cast()), 2);
            } else {
                assert_eq!(g::gtk_notebook_get_current_page(nb.cast()), 1);
            }
            match e {
                Some(e) => assert_eq!(echo(w), e),
                None => assert_eq!(echo(w), ""),
            }
            assert_eq!((*st).emacs_prefix, EMACS_PREFIX_NONE);
        }
        (&(*w).tab).container.clear();
        (&(*w).tab).nb.clear();
        go::g_object_unref(nb.cast());
        // C-x u: undo
        let mut it = iter();
        g::gtk_text_buffer_get_end_iter(buf(w), &mut it);
        g::gtk_text_buffer_insert(buf(w), &mut it, c"!".as_ptr(), -1);
        assert!(key(w, gdk::GDK_KEY_x, ctrl));
        assert!(key(w, gdk::GDK_KEY_U, 0));
        assert_text(w, "one two\nthree");
        assert_eq!(echo(w), "Undo!");
        // M-g
        assert!(key(w, gdk::GDK_KEY_G, alt));
        assert_eq!(echo(w), "M-g-");
        assert_eq!((*st).emacs_prefix, EMACS_PREFIX_META_G);
        assert!(key(w, gdk::GDK_KEY_G, 0));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_GOTO_LINE);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "Goto line: ");
        assert_eq!((*st).emacs_prefix, EMACS_PREFIX_NONE);
        close_mb(w);
        events_clear();
        const MG: [i32; 4] = [gdk::GDK_KEY_n, gdk::GDK_KEY_N, gdk::GDK_KEY_p, gdk::GDK_KEY_P];
        for k in MG {
            assert!(key(w, gdk::GDK_KEY_g, alt));
            emacs_echo_(w, Some("-"));
            assert!(key(w, k, 0));
            assert_eq!((*st).emacs_prefix, EMACS_PREFIX_NONE);
            // a message in the echo area
            assert_ne!(echo(w), "-");
            assert_ne!(echo(w), "");
            events_are("");
        }
        assert!(key(w, gdk::GDK_KEY_g, alt));
        assert!(key(w, gdk::GDK_KEY_z, 0));
        events_are("");
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        // C-h
        assert!(key(w, gdk::GDK_KEY_h, ctrl));
        assert_eq!(echo(w), "C-h-");
        assert_eq!((*st).emacs_prefix, EMACS_PREFIX_CTRL_H);
        assert!(key(w, gdk::GDK_KEY_k, 0));
        assert_eq!(echo(w), "C-h: no help command for this key (C-h . describes the symbol at point)");
        assert_eq!((*st).emacs_prefix, EMACS_PREFIX_NONE);
        assert!(key(w, gdk::GDK_KEY_H, ctrl));
        assert!(key(w, gdk::GDK_KEY_period, 0));
        assert_eq!(echo(w), "C-h-");
        assert_eq!((*st).emacs_prefix, EMACS_PREFIX_NONE);
        // C-M-h is not C-h; C-h after C-x is C-x's
        emacs_echo_(w, Some(""));
        assert!(!key(w, gdk::GDK_KEY_h, ctrl | alt));
        assert_eq!(echo(w), "");
        assert!(key(w, gdk::GDK_KEY_x, ctrl));
        assert!(key(w, gdk::GDK_KEY_h, ctrl));
        assert_eq!(echo(w), "Mark set (buffer)");
        // C-g: the prefix, the mark, the minibuffer
        assert!(key(w, gdk::GDK_KEY_space, ctrl));
        assert_ne!((*st).emacs_mark_active, 0);
        assert!(key(w, gdk::GDK_KEY_x, alt));
        assert!(key(w, gdk::GDK_KEY_x, ctrl));
        assert!(key(w, gdk::GDK_KEY_G, ctrl));
        assert_eq!((*st).emacs_prefix, EMACS_PREFIX_NONE);
        assert_eq!((*st).emacs_mark_active, 0);
        assert_eq!(cursor(w), bound(w));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        assert_eq!(echo(w), "Quit");
        assert!(!visible((*st).emacs_mb_entry.p()));
        // a key not Emacs's
        assert!(!key(w, gdk::GDK_KEY_a, 0));
        assert!(!key(w, gdk::GDK_KEY_F5, ctrl));
    }
    world_free(w);
}

#[track_caller]
fn move_(w: *mut World, keyval: i32, mods: gdk::GdkModifierType, expected: c_int) {
    assert!(key(w, keyval, mods));
    assert_eq!(cursor(w), expected);
}

/// C-n / C-p keep the column across shorter lines, with the mark too
fn moves_column() {
    if no_display() {
        return;
    }
    // lines at 0, 9, 12, 13 and 22
    let w = world_new(Some("a.txt"), "abcdefgh\nab\n\nabcdefgh\nabc");
    let ctrl = gdk::GDK_CONTROL_MASK;
    use gtk4::prelude::TextViewExt;
    lookin::editor::editor_defs::tab_view(&tabp(w)).expect("a view").set_monospace(true);
    cursor_at(w, 6);
    for at in [11, 12, 19, 25] {
        move_(w, gdk::GDK_KEY_n, ctrl, at);
    }
    for at in [19, 12, 11, 6] {
        move_(w, gdk::GDK_KEY_p, ctrl, at);
        assert_eq!(bound(w), at);
    }
    // another move starts from its own column
    move_(w, gdk::GDK_KEY_n, ctrl, 11);
    move_(w, gdk::GDK_KEY_b, ctrl, 10);
    move_(w, gdk::GDK_KEY_p, ctrl, 1);
    // the region follows, by the plain arrows too
    cursor_at(w, 6);
    assert!(key(w, gdk::GDK_KEY_space, ctrl));
    for at in [11, 12, 19] {
        move_(w, gdk::GDK_KEY_n, ctrl, at);
        assert_eq!(bound(w), 6);
    }
    for at in [12, 11, 6] {
        move_(w, gdk::GDK_KEY_Up, 0, at);
        assert_eq!(bound(w), 6);
    }
    world_free(w);
}

fn moves() {
    if no_display() {
        return;
    }
    let mut w = world_new(Some("a.txt"), "one two\nthree four\nfive");
    let st = st(w);
    let ctrl = gdk::GDK_CONTROL_MASK;
    let alt = gdk::GDK_ALT_MASK;
    // SAFETY: the world's state and buffer
    unsafe {
        move_(w, gdk::GDK_KEY_f, ctrl, 1);
        move_(w, gdk::GDK_KEY_F, ctrl, 2);
        move_(w, gdk::GDK_KEY_b, ctrl, 1);
        move_(w, gdk::GDK_KEY_B, ctrl, 0);
        move_(w, gdk::GDK_KEY_n, ctrl, 8);
        move_(w, gdk::GDK_KEY_N, ctrl, 19);
        move_(w, gdk::GDK_KEY_p, ctrl, 8);
        move_(w, gdk::GDK_KEY_P, ctrl, 0);
        move_(w, gdk::GDK_KEY_f, alt, 3);
        move_(w, gdk::GDK_KEY_F, alt, 7);
        move_(w, gdk::GDK_KEY_b, alt, 4);
        move_(w, gdk::GDK_KEY_B, alt, 0);
        move_(w, gdk::GDK_KEY_e, ctrl, 7);
        move_(w, gdk::GDK_KEY_E, ctrl, 7); // at the end already
        move_(w, gdk::GDK_KEY_a, ctrl, 0);
        cursor_at(w, 3);
        move_(w, gdk::GDK_KEY_A, ctrl, 0);
        move_(w, gdk::GDK_KEY_greater, alt, 23);
        move_(w, gdk::GDK_KEY_less, alt, 0);
        assert_eq!(bound(w), 0);
        // plain arrows: GtkTextView's own without the mark
        assert!(!key(w, gdk::GDK_KEY_Right, 0));
        // the mark: set, moves extend the region
        cursor_at(w, 4);
        assert!(key(w, gdk::GDK_KEY_space, ctrl));
        assert_eq!(echo(w), "Mark set");
        assert_ne!((*st).emacs_mark_active, 0);
        assert_ne!((*st).emacs_last_set_mark, 0);
        assert_eq!(mark_of(w), 4);
        assert_eq!(borrowed(g::gtk_text_mark_get_name((*st).emacs_mark.as_ref().map_or(null_mut(), |m| glib::object::ObjectType::as_ptr(m)))), Some("emacs_mark"));
        assert_ne!(g::gtk_text_mark_get_left_gravity((*st).emacs_mark.as_ref().map_or(null_mut(), |m| glib::object::ObjectType::as_ptr(m))), 0);
        (*st).emacs_last_set_mark = 0;
        move_(w, gdk::GDK_KEY_f, alt, 7);
        assert_eq!(bound(w), 4);
        move_(w, gdk::GDK_KEY_Right, 0, 8);
        move_(w, gdk::GDK_KEY_Left, 0, 7);
        move_(w, gdk::GDK_KEY_Home, 0, 0);
        move_(w, gdk::GDK_KEY_Down, 0, 8);
        move_(w, gdk::GDK_KEY_End, 0, 18);
        move_(w, gdk::GDK_KEY_Up, 0, 7); // a shorter line: its end
        move_(w, gdk::GDK_KEY_Home, 0, 0);
        move_(w, gdk::GDK_KEY_f, alt, 3);
        move_(w, gdk::GDK_KEY_Home, 0, 0);
        move_(w, gdk::GDK_KEY_End, 0, 7);
        move_(w, gdk::GDK_KEY_End, 0, 7);
        assert_eq!(bound(w), 4);
        // with a modifier: GtkTextView's
        assert!(!key(w, gdk::GDK_KEY_Right, gdk::GDK_SHIFT_MASK));
        assert!(!key(w, gdk::GDK_KEY_F6, 0));
        // C-SPC C-SPC: the mark deactivated, activated again where it is
        (*st).emacs_last_set_mark = 1;
        assert!(key(w, gdk::GDK_KEY_space, ctrl));
        assert_eq!(echo(w), "Mark deactivated");
        assert_eq!((*st).emacs_mark_active, 0);
        assert_eq!(cursor(w), 7);
        assert_eq!(bound(w), 7);
        assert!(key(w, gdk::GDK_KEY_at, ctrl));
        assert_eq!(echo(w), "Mark activated");
        assert_ne!((*st).emacs_mark_active, 0);
        assert_eq!(mark_of(w), 4);
        assert_eq!(bound(w), 4);
        // C-SPC elsewhere moves the mark
        (*st).emacs_last_set_mark = 0;
        cursor_at(w, 9);
        assert!(key(w, gdk::GDK_KEY_space, ctrl));
        assert_eq!(mark_of(w), 9);
        assert_eq!(echo(w), "Mark set");
    }
    // without a mark, C-SPC C-SPC sets one
    world_free(w);
    w = world_new(Some("a.txt"), "abc");
    // SAFETY: the world's state
    unsafe {
        (&mut (*w).st).emacs_last_set_mark = 1;
        assert!(key(w, gdk::GDK_KEY_space, ctrl));
        assert_eq!(echo(w), "Mark set");
        assert!(!(&(*w).st).emacs_mark.is_none());
    }
    world_free(w);
}

unsafe extern "C" fn on_clip_text(src: *mut go::GObject, res: *mut gtk4::gio::ffi::GAsyncResult, _data: gpointer) {
    let t = owned(gdk::gdk_clipboard_read_text_finish(src.cast(), res, null_mut()));
    CLIP_TEXT.with(|c| *c.borrow_mut() = Some(t.unwrap_or_else(|| "(none)".to_string())));
}

fn clipboard_text(w: *mut World) -> Option<String> {
    CLIP_TEXT.with(|c| *c.borrow_mut() = None);
    // SAFETY: the view's clipboard; the default main context
    unsafe {
        gdk::gdk_clipboard_read_text_async(g::gtk_widget_get_clipboard((&(*w).tab).view.ptr()), null_mut(), Some(on_clip_text),
                                           null_mut());
        let mut i = 0;
        while i < 2000 && CLIP_TEXT.with(|c| c.borrow().is_none()) {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
            glib::ffi::g_usleep(500);
            i += 1;
        }
    }
    CLIP_TEXT.with(|c| c.borrow_mut().take())
}

fn kill_yank() {
    if no_display() {
        return;
    }
    let w = world_new(Some("a.txt"), "one two\nthree four");
    let st = st(w);
    let ctrl = gdk::GDK_CONTROL_MASK;
    let alt = gdk::GDK_ALT_MASK;
    // SAFETY: the world's state and buffer
    unsafe {
        // C-k: to the line end, then the newline
        cursor_at(w, 4);
        assert!(key(w, gdk::GDK_KEY_k, ctrl));
        assert_text(w, "one \nthree four");
        assert_eq!(clipboard_text(w).as_deref(), Some("two"));
        assert!(key(w, gdk::GDK_KEY_K, ctrl));
        assert_text(w, "one three four");
        assert_eq!(clipboard_text(w).as_deref(), Some("two\n")); // kills in a row make one
        // C-d, M-d, M-DEL
        assert!(key(w, gdk::GDK_KEY_d, ctrl));
        assert_text(w, "one hree four");
        assert!(key(w, gdk::GDK_KEY_D, alt));
        assert_text(w, "one  four");
        cursor_at(w, 9);
        assert!(key(w, gdk::GDK_KEY_d, ctrl)); // at the end: nothing
        assert_text(w, "one  four");
        assert!(key(w, gdk::GDK_KEY_BackSpace, alt));
        assert_text(w, "one  ");
        assert!(key(w, gdk::GDK_KEY_Delete, alt));
        assert_text(w, "");
        // undo / redo (GTK merges the deletions into undo steps)
        assert!(key(w, gdk::GDK_KEY_slash, ctrl));
        assert_eq!(echo(w), "Undo!");
        let t1 = text_of(w);
        assert_ne!(t1, "");
        assert!(key(w, gdk::GDK_KEY_underscore, ctrl));
        let t2 = text_of(w);
        assert_ne!(t2, t1);
        emacs_echo_(w, Some(""));
        assert!(key(w, gdk::GDK_KEY_underscore, alt));
        assert_text(w, &t1);
        assert_eq!(echo(w), "Redo!");
        // C-S-_ is undo (C-_ comes first): redo never reached that way
        emacs_echo_(w, Some(""));
        assert!(key(w, gdk::GDK_KEY_underscore, ctrl | gdk::GDK_SHIFT_MASK));
        assert_eq!(echo(w), "Undo!");
        assert_text(w, &t2);
        // the region: M-w copies and deactivates, C-w kills
        set_text(w, "alpha beta");
        cursor_at(w, 0);
        (*st).emacs_last_set_mark = 0;
        assert!(key(w, gdk::GDK_KEY_space, ctrl));
        move_(w, gdk::GDK_KEY_f, alt, 5);
        assert!(key(w, gdk::GDK_KEY_W, alt));
        assert_eq!(echo(w), "Kill ring save");
        assert_eq!((*st).emacs_mark_active, 0);
        assert_eq!(bound(w), 5);
        assert_eq!(clipboard_text(w).as_deref(), Some("alpha"));
        // C-y at point, the region dropped first
        (*st).emacs_last_set_mark = 0;
        cursor_at(w, 10);
        assert!(key(w, gdk::GDK_KEY_space, ctrl));
        move_(w, gdk::GDK_KEY_b, alt, 6);
        assert!(key(w, gdk::GDK_KEY_y, ctrl));
        assert_eq!((*st).emacs_mark_active, 0);
        settle(w, 100);
        assert_text(w, "alpha alphabeta");
        // C-w
        cursor_at(w, 0);
        (*st).emacs_last_set_mark = 0;
        assert!(key(w, gdk::GDK_KEY_space, ctrl));
        move_(w, gdk::GDK_KEY_f, ctrl, 1);
        assert!(key(w, gdk::GDK_KEY_w, ctrl));
        assert_text(w, "lpha alphabeta");
        assert_eq!((*st).emacs_mark_active, 0);
        assert_eq!(clipboard_text(w).as_deref(), Some("a"));
        // the case and fill keys
        events_clear();
        cursor_at(w, 0);
        assert!(key(w, gdk::GDK_KEY_u, alt)); // the word upcased
        note_text(w);
        cursor_at(w, 0);
        assert!(key(w, gdk::GDK_KEY_L, alt)); // downcased
        note_text(w);
        cursor_at(w, 0);
        assert!(key(w, gdk::GDK_KEY_c, alt)); // capitalized
        note_text(w);
        events_are("[LPHA alphabeta][lpha alphabeta][Lpha alphabeta]");
        set_text(w, "aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj kkkk llll mmmm nnnn oooo pppp");
        cursor_at(w, 0);
        assert!(key(w, gdk::GDK_KEY_Q, alt)); // filled at 72 columns
        note_text(w);
        events_are("[aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj kkkk llll mmmm nnnn\noooo pppp]");
        // M-%: query replace
        assert!(key(w, gdk::GDK_KEY_percent, alt));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_QUERY_REPLACE_FIND);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "Query replace: ");
        close_mb(w);
        assert!(key(w, gdk::GDK_KEY_5, alt | gdk::GDK_SHIFT_MASK));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_QUERY_REPLACE_FIND);
        close_mb(w);
        assert!(!key(w, gdk::GDK_KEY_5, alt));
        // code keys: messages without a server
        let code: [(i32, gdk::GdkModifierType); 4] = [(gdk::GDK_KEY_period, alt), (gdk::GDK_KEY_question, alt),
                                                      (gdk::GDK_KEY_comma, alt), (gdk::GDK_KEY_comma, alt | ctrl)];
        for (k, m) in code {
            emacs_echo_(w, Some("-"));
            assert!(key(w, k, m));
            // a message in the echo area
            assert_ne!(echo(w), "-");
            assert_ne!(echo(w), "");
            events_are("");
        }
        assert!(key(w, gdk::GDK_KEY_slash, alt));
        assert!(key(w, gdk::GDK_KEY_I, alt | ctrl));
        // C-M-/ is not M-/: undo (C-/)
        emacs_echo_(w, Some(""));
        assert!(key(w, gdk::GDK_KEY_slash, alt | ctrl));
        assert_eq!(echo(w), "Undo!");
        assert!(!key(w, gdk::GDK_KEY_i, alt));
    }
    world_free(w);
}

/// `g_assert_cmpfloat_with_epsilon`: the difference strictly below epsilon
#[track_caller]
fn assert_near(a: f64, b: f64, epsilon: f64) {
    assert!((if a > b { a - b } else { b - a }) < epsilon, "{a} != {b} +- {epsilon}");
}

fn pages() {
    if no_display() {
        return;
    }
    let mut text = String::new();
    for i in 0..200 {
        text.push_str(&format!("line {i}\n"));
    }
    let w = world_new(Some("a.txt"), &text);
    let st = st(w);
    let ctrl = gdk::GDK_CONTROL_MASK;
    // SAFETY: the world's state, view and buffer
    unsafe {
        settle(w, 200);
        let adj = g::gtk_scrolled_window_get_vadjustment((&(*w).tab).scroll.ptr().cast());
        let page = g::gtk_adjustment_get_page_size(adj);
        assert!(page > 0.0);
        // a page: the text scrolls and point goes with it
        let mut at = vec![0];
        for (k, m) in [(gdk::GDK_KEY_v, ctrl), (gdk::GDK_KEY_V, ctrl), (gdk::GDK_KEY_v, gdk::GDK_ALT_MASK)] {
            assert!(key(w, k, m));
            settle(w, 60);
            at.push(cursor(w));
        }
        assert!(at[0] < at[1] && at[1] < at[2] && at[3] < at[2], "{at:?}");
        assert!(g::gtk_adjustment_get_value(adj) > 0.0);
        // C-l: the cursor line middle, top, bottom
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_line(buf(w), &mut it, 100);
        g::gtk_text_buffer_place_cursor(buf(w), &it);
        let (mut y, mut h): (c_int, c_int) = (0, 0);
        g::gtk_text_view_get_line_yrange((&(*w).tab).view.ptr().cast(), &it, &mut y, &mut h);
        assert_eq!((*st).emacs_recenter_step, 0);
        assert!(key(w, gdk::GDK_KEY_l, ctrl));
        settle(w, 50);
        assert_eq!((*st).emacs_recenter_step, 1);
        assert_near(g::gtk_adjustment_get_value(adj), (y + h / 2 - page as c_int / 2) as f64, 1.5);
        assert!(key(w, gdk::GDK_KEY_L, ctrl));
        settle(w, 50);
        assert_eq!((*st).emacs_recenter_step, 2);
        assert_near(g::gtk_adjustment_get_value(adj), y as f64, 1.5);
        assert!(key(w, gdk::GDK_KEY_l, ctrl));
        settle(w, 50);
        assert_eq!((*st).emacs_recenter_step, 0);
        assert_near(g::gtk_adjustment_get_value(adj), (y + h) as f64 - page, 1.5);
    }
    world_free(w);
}

/// C-s / C-r
#[track_caller]
fn search(w: *mut World, forward: bool) {
    assert!(key(w, if forward { gdk::GDK_KEY_s } else { gdk::GDK_KEY_R }, gdk::GDK_CONTROL_MASK));
    assert_eq!(mini_mode(w), if forward { EMACS_MINI_ISEARCH_FWD } else { EMACS_MINI_ISEARCH_BWD });
}

fn steps_len(w: *mut World) -> c_uint {
    // SAFETY: the world's state, its steps made
    unsafe { (*st(w)).emacs_is_steps.as_ref().unwrap().len() as c_uint }
}

/// Press keys written as in Emacs ("C-u C-SPC M-f x DEL"); a key left to
/// GtkTextView types itself, as there, over the selection
fn press(keys: &str) {
    let w = the_world();
    for name in keys.split_whitespace() {
        let (mut mods, mut k) = (0, name);
        while let Some((m, rest)) = k.split_once('-').filter(|(m, rest)| ["C", "M", "S"].contains(m) && !rest.is_empty()) {
            mods |= match m {
                "C" => gdk::GDK_CONTROL_MASK,
                "M" => gdk::GDK_ALT_MASK,
                _ => gdk::GDK_SHIFT_MASK,
            };
            k = rest;
        }
        let keyval = match k {
            "TAB" if mods & gdk::GDK_SHIFT_MASK != 0 => gdk::GDK_KEY_ISO_Left_Tab,
            "SPC" => gdk::GDK_KEY_space,
            "DEL" => gdk::GDK_KEY_BackSpace,
            "RET" => gdk::GDK_KEY_Return,
            "TAB" => gdk::GDK_KEY_Tab,
            "next" => gdk::GDK_KEY_Page_Down,
            "F3" | "<f3>" => gdk::GDK_KEY_F3,
            "F4" | "<f4>" => gdk::GDK_KEY_F4,
            _ => k.chars().next().unwrap() as i32,
        };
        let app = tabp(w).app.get().unwrap();
        // a prompt takes the keys while it is open
        let used = if mini_mode(w) != EMACS_MINI_NONE {
            mb_key(w, keyval, mods)
        } else {
            lookin::editor::editor_modes::editor_modes_handle_key(app, &tabp(w), keyval as c_uint, 0, mods) != 0
        };
        if used {
            continue;
        }
        let typed = match k {
            "SPC" => " ",
            "RET" => "\n",
            "TAB" => "\t",
            k => k,
        };
        if mini_mode(w) != EMACS_MINI_NONE {
            if k == "RET" {
                let t = entry(w);
                activate(w, &t);
            } else {
                type_(w, typed);
            }
            continue;
        }
        let b = tab_buffer(&tabp(w)).unwrap();
        let had = b.delete_selection(false, true);
        if k == "DEL" {
            if !had {
                b.backspace(&mut b.iter_at_mark(&b.get_insert()), false, true);
            }
        } else if mods == 0 && k != "next" {
            b.insert_at_cursor(typed);
        }
    }
}

/// The text with "|" at point, and "^" at the other end of the region
fn shown() -> String {
    let w = the_world();
    let text = text_of(w);
    let mut out = String::new();
    for (i, c) in text.chars().map(Some).chain([None]).enumerate() {
        if bound(w) == i as c_int && bound(w) != cursor(w) {
            out.push('^');
        }
        if cursor(w) == i as c_int {
            out.push('|');
        }
        out.extend(c);
    }
    out
}

/// text ("|" point), keys, text after
fn check(cases: &[(&str, &str, &str)]) {
    check_in("a.txt", cases);
}

fn check_in(name: &str, cases: &[(&str, &str, &str)]) {
    let mut wrong = String::new();
    for &(before, keys, after) in cases {
        let w = world_new(Some(name), &before.replace('|', ""));
        cursor_at(w, before.chars().position(|c| c == '|').unwrap() as c_int);
        press(keys);
        if shown() != after {
            wrong.push_str(&format!("{before:?} {keys}: {:?}, not {after:?}\n", shown()));
        }
        world_free(w);
    }
    assert!(wrong.is_empty(), "DIFF {wrong}");
}

fn commands() {
    if no_display() {
        return;
    }
    // C-t and M-t are the tab's, and every key after a prefix
    let w = world_new(Some("a.txt"), "ab");
    let (ctrl, alt) = (gdk::GDK_CONTROL_MASK, gdk::GDK_ALT_MASK);
    let claims = |k: i32, mods| emacs_claims_key(&tabp(w), k as c_uint, mods);
    assert!(claims(gdk::GDK_KEY_t, ctrl) && claims(gdk::GDK_KEY_t, alt));
    assert!(!claims(gdk::GDK_KEY_T, ctrl | gdk::GDK_SHIFT_MASK) && !claims(gdk::GDK_KEY_1, alt) && !claims(gdk::GDK_KEY_t, 0));
    press("C-x");
    assert!(claims(gdk::GDK_KEY_l, ctrl));
    press("C-g");
    assert!(!claims(gdk::GDK_KEY_l, ctrl));
    // what is at point, the words counted, an argument shown, unknown keys
    for (keys, said) in [("C-x =", "Char: a (97, #o141, #x61) point=1 of 2 (0%) column=0"),
                         ("M-x c o u n t - w o r d s RET", "Buffer has 1 line, 1 word, and 2 characters"),
                         ("C-u - 1 2", "C-u - 12-"), ("C-g C-u C-u", "C-u C-u-"),
                         ("C-g C-x C-q", "C-x C-q is undefined"), ("M-g z", "M-g z is undefined"),
                         ("C-e C-t C-t C-a C-t", "Beginning of buffer"), ("M-t", "Don't have two things to transpose")] {
        press(keys);
        assert_eq!(echo(w), said, "{keys}");
    }
    world_free(w);
    check(&[
        // kills in a row make one, whatever their direction
        ("a |b\nc\nd", "C-k C-k C-k C-y", "a b\nc|\nd"),
        ("a b|c d", "M-d M-DEL C-y", "a bc| d"),
        ("one |two three", "M-d C-f M-d C-y", "one  three|"),
        ("one |two three", "M-d C-f M-d C-y M-y", "one  two|"),
        ("one |two three", "M-d C-f M-d C-y M-y M-y", "one  three|"),
        ("one |two", "M-d M-y", "one |"), // no yank before
        ("a|b", "C-k C-k C-y", "ab|"),    // nothing killed: nothing lost
        ("|ab cd", "M-d C-e C-k C-y", " cdab|"),
        // the region: copied, killed, also with the mark not active
        ("|ab cd", "C-SPC M-f M-w C-e C-y", "ab cdab|"),
        ("|ab cd", "C-SPC M-f C-w", "| cd"),
        ("|ab cd", "C-SPC C-SPC M-f C-w", "| cd"),
        ("|ab cd", "C-w", "|ab cd"),
        // typing goes to point: the region is not replaced
        ("|ab cd", "C-SPC M-f x", "abx| cd"),
        ("|ab cd", "C-SPC M-f RET C-f", "ab\n |cd"),
        ("|ab cd", "C-SPC M-f DEL C-f", " |cd"),
        ("|ab cd", "C-SPC M-f next C-f", "^ab cd|"),
        ("|ab cd", "C-SPC M-f C-d C-f", "abc|d"),
        // the mark: exchanged, gone back to
        ("|ab cd", "C-SPC M-f C-x C-x", "|ab^ cd"),
        ("|ab cd", "C-SPC M-f C-x C-x C-x C-x", "^ab| cd"),
        ("ab| cd", "C-x C-x", "ab| cd"),
        ("ab| cd", "M-> C-u C-SPC", "ab| cd"),
        ("ab| cd ef", "C-SPC C-SPC M-f C-SPC C-SPC M-< C-u C-SPC", "ab cd| ef"),
        ("ab| cd ef", "C-SPC C-SPC M-f C-SPC C-SPC M-< C-u C-SPC C-u C-SPC C-u C-SPC", "ab| cd ef"),
        ("ab| cd", "M-> C-x C-x", "ab| cd^"),
        ("ab| cd", "C-x h", "|ab cd^"),
        ("ab| cd", "C-x h C-f", "a|b cd^"),
        // C-u: how many, C-u alone four, C-u C-u sixteen, a negative one back
        ("|abcdefgh", "C-u C-f", "abcd|efgh"),
        ("|abcdefgh", "C-u 2 C-f", "ab|cdefgh"),
        ("abcdef|gh", "C-u - 2 C-f", "abcd|efgh"),
        ("abcdef|gh", "C-u - C-f", "abcde|fgh"),
        ("|abcdefgh", "C-u 2 C-f C-f", "abc|defgh"),
        ("|a", "C-u C-u *", "****************|a"),
        ("|a", "C-u 1 2 x", "xxxxxxxxxxxx|a"),
        ("|abcdefgh", "C-u 5 C-g C-f", "a|bcdefgh"),
        ("|a\nb\nc\nd", "C-u 2 C-n", "a\nb\n|c\nd"),
        ("|a\nb\nc\nd", "C-u 3 M-g g", "a\nb\n|c\nd"),
        ("|a b c d", "C-u 2 M-d C-y", "a b| c d"),
        ("|a\nb\nc", "C-u 2 C-k C-y C-y", "a\nb\na\nb\n|c"),
        ("ab|c", "C-u 0 C-k", "|c"),
        ("abcd|", "C-u 3 DEL", "a|"),
        ("|abcd", "C-u 2 C-d", "|cd"),
        // sentences, paragraphs, the indentation
        ("|A b. C d.", "M-e", "A b.| C d."),
        ("A b. C d|.", "M-a", "A b. |C d."),
        ("|a\nb\n\nc\n\nd", "M-}", "a\nb\n|\nc\n\nd"),
        ("|a\nb\n\nc\n\nd", "C-u 2 M-}", "a\nb\n\nc\n|\nd"),
        ("a\nb\n\nc\nd|", "M-{", "a\nb\n|\nc\nd"),
        ("a\n\nb|", "C-u 2 M-{", "|a\n\nb"),
        ("a\n\nb\nc|\n\nd", "M-h", "a\n|\nb\nc\n^\nd"),
        ("  ab|", "M-m", "  |ab"),
        // expressions
        ("|f(a, (b)) c", "C-M-f C-M-f", "f(a, (b))| c"),
        ("f(a, (b))| c", "C-M-b", "f|(a, (b)) c"),
        ("(a|) b", "C-M-f", "(a|) b"),
        ("(|a) b", "C-M-b", "(|a) b"),
        ("(|a", "C-M-u C-M-f", "|(a"), // never closed
        ("f(a, [b|])", "C-M-u", "f(a, |[b])"),
        ("f(a, [b|])", "C-u 2 C-M-u", "f|(a, [b])"),
        ("|f(a)", "C-M-d", "f(|a)"),
        ("|(a b) c", "C-M-SPC C-w", "| c"),
        ("|", "C-M-f C-M-b C-M-u C-M-d", "|"),
        // transposing
        ("ab|cd", "C-t", "acb|d"),
        ("abcd|", "C-t", "abdc|"),
        ("|ab", "C-t", "|ab"),
        ("a|", "C-t", "|a"),
        ("|abcd", "C-f C-u 2 C-t", "bca|d"),
        ("aa |bb cc", "M-t", "bb aa| cc"),
        ("a|a, bb cc", "M-t", "bb, aa| cc"),
        ("aa bb|", "M-t", "aa |bb"),
        ("a\nb|\nc", "C-x C-t", "b\na\n|c"),
        ("a|\nb\nc", "C-x C-t", "b\na\n|c"),
        ("a\nb|", "C-x C-t", "b\na\n|"),
        ("a|", "C-x C-t", "\na\n|"),
        // lines and blanks
        ("ab|cd", "C-o", "ab|\ncd"),
        ("  ab |cd", "C-j", "  ab\n  |cd"),
        ("ab\n   c|d", "M-^", "ab| cd"),
        ("f(\n  a|)", "M-^", "f(|a)"),
        ("ab|", "M-^", "|ab"),
        ("a  | b", "M-\\", "a|b"),
        ("a  | b", "M-SPC", "a |b"),
        ("a|b", "M-SPC", "a |b"),
        ("a\n\n|\n\nb", "C-x C-o", "a\n|\nb"),
        ("a\n|\nb", "C-x C-o", "a\n|b"),
        ("a|\n\n\nb", "C-x C-o", "a|\nb"),
        ("a|\nb", "C-x C-o", "a|\nb"),
        // kills
        ("ab|cdc", "M-z c", "ab|dc"),
        ("|abcdc", "C-u 2 M-z c C-y", "abcdc|"),
        ("|ab", "M-z x", "|ab"),
        ("a\nb|b\nc", "C-S-DEL", "a\n|c"),
        ("|Aa. Bb.", "M-k", "| Bb."),
        // a control character
        ("|", "M-x q u o t e d - i n s e r t RET C-l x", "\u{c}x|"),
        // fill, case, indentation
        ("aa|a\nbbb\n\ncc\ndd", "M-q", "aa|a bbb\n\ncc\ndd"),
        ("// aa bb c|c dd", "C-u 1 0 C-x f M-q", "// aa bb\n// c|c dd"),
        ("|aa bb cc", "C-u 2 M-u", "AA BB| cc"),
        ("a|a bb", "C-SPC M-f C-x C-u", "aA| bb"),
        ("|a\nb\nc", "C-SPC C-n C-n C-x TAB", "    a\n    b\n|c"),
        ("|   a\n b", "C-SPC M-> C-u - 2 C-x TAB", " a\nb|"),
        // by name
        ("|c\na\nb\na", "C-x h M-x s o r t - l i n e s RET", "|a\na\nb\nc"),
        ("|a\nb\na", "C-x h M-x d e l e t e - d u p l i c a t e - l i n e s RET", "|a\nb\n"),
        ("|a\nb", "C-x h M-x r e v e r s e - r e g i o n RET", "|b\na"),
        ("a  \n  b\t|\n", "M-x d e l e t e - t r a i l i n g - w h i t e s p a c e RET", "a\n  b|\n"),
        ("a|b", "M-x n o - u n d o RET", "a|b"), // no part of a name runs
        ("a|b", "C-x ! C-f", "ab|"),
        // keyboard macros: moves, typing, a search, the minibuffer
        ("|a\nb\nc\nd", "C-x ( - C-n C-a C-x ) C-x e", "-a\n-b\n|c\nd"),
        ("|a\nb\nc\nd", "F3 - C-n C-a F4 F4 e", "-a\n-b\n-c\n|d"),
        ("|a\nb\nc\nd", "F3 - C-n C-a C-u 2 C-x e", "-a\n-b\n-c\n|d"),
        ("|a\nb\nc", "F3 C-e ; C-n F4 C-u 0 F4", "a;\nb;\nc;|"), // up to the last line
        ("|x1 x2 x3", "F3 C-s x RET y F4 C-u 0 F4", "xy1 xy2 xy|3"),
        ("|a\nb\nc", "F3 - C-n C-a F4 C-u 0 F4 C-/ C-/", "|a\nb\nc"), // each run one undo
        ("|a b", "F3 M-x u p c a s e - w o r d RET F4 F4", "A B|"),
        ("|ab", "F3 x DEL RET F4 F4", "\n\n|ab"),
        ("|ab", "F3 x C-g F4 C-f", "x\na|b"), // C-g: the macro before stays
        // a search starts at point, whatever the one before was
        ("|a b a b a", "C-s a RET C-s b RET", "a b| a b a"),
        ("|a b a b a", "C-s a C-s RET C-s b RET", "a b a b| a"),
        ("a b a b| a", "C-r a RET C-r a RET", "|a b a b a"),
        // shell commands: shown, inserted, the region given and replaced
        ("a|b", "M-! e c h o SPC x RET", "a|b"),
        ("a|b", "C-u M-! e c h o SPC x RET", "a|xb"),
        ("|b\na\n", "C-x h C-u M-| s o r t RET", "a\nb\n|"),
        ("|b\na", "C-x h M-| s o r t RET", "|b\na^"),
        ("|b\na", "C-x h C-u M-| f a l s e RET", "|b\na^"), // it failed: nothing changed
        // the answers given before
        ("|ab", "M-! t r u e RET C-u M-! e c h o SPC z RET C-u M-! M-p RET", "|zzab"),
        ("|ab", "C-u M-! e c h o SPC z RET C-u M-! t M-p M-n r u e RET", "|zab"),
        ("|a b a b", "C-s b RET C-s M-p RET", "a b a b|"),
        // expressions: C-M-s, C-M-r, C-u C-s; the match may start before the one of a shorter query
        ("|a1 b22 c", "C-M-s [ 0 - 9 ] + RET", "a1| b22 c"),
        ("|a1 b22 c", "C-M-s [ 0 - 9 ] + C-s RET", "a1 b22| c"),
        ("|a1 b22 c", "C-u C-s [ 0 - 9 ] + C-M-s RET", "a1 b22| c"),
        ("a1 b22 c|", "C-M-r [ 0 - 9 ] + RET", "a1 b|22 c"),
        ("a1 b22 c|", "C-M-r [ 0 - 9 ] + C-r RET", "a|1 b22 c"),
        ("a1 b22 c|", "C-M-r [ 0 - 9 ] + C-r C-r C-r RET", "a1 b|22 c"), // around the start
        ("a1 b22 c|", "C-M-r [ 0 - 9 ] + C-s C-s RET", "a1 b22| c"),
        ("|ab a abb", "C-M-s a b b * RET", "ab| a abb"),
        ("|ab a abb", "C-M-s a b b DEL RET", "ab| a abb"),
        ("|ab cd", "C-M-s x \\ | c RET", "ab c|d"), // x fails, x\| is half typed
        ("|ab cd", "C-M-s c \\ ( RET", "ab c|d"),
        ("|a\nb\nc", "C-M-s ^ C-s C-s RET", "a\nb\n|c"),
        ("|a.b axb a.b", "C-M-s a C-w C-s RET", "a.b axb a.b|"),
        ("|a1 a.", "C-M-s [ 0 - 9 ] RET C-a C-M-s C-s RET", "a1| a."),
        ("|a1 a.", "C-s a RET C-M-s 1 RET C-a C-s C-s RET", "a|1 a."), // each its last one
        ("|a1 b22 c", "M-x i s e a r c h - f o r w a r d - r e g e x p RET 2 + RET", "a1 b22| c"),
        ("|a1 b2", "C-M-s \\ d C-g C-f", "a|1 b2"),
        // rectangles
        ("a|bc\ndef\nghi", "C-SPC C-n C-n C-f C-x r k", "ac\ndf\ng|i"),
        ("a|bc\ndef\nghi", "C-SPC C-n C-n C-f C-x r k M-< C-x r y", "bac\nedf\nh|gi"),
        ("a|bc\nd\nghi", "C-SPC C-n C-n C-u 2 C-f C-x r k M-> RET C-x r y", "a\nd\ng\nbc\n  \nhi|"),
        ("a|bc\ndef", "C-SPC C-n C-f C-x r M-w M-> C-x r y", "abc\ndefb\n   e|"),
        ("a|bc\ndef", "C-SPC C-n C-f C-x r c", "a c\nd| f"),
        ("a|bc\ndef", "C-SPC C-n C-f C-x r o", "a| bc\nd ef"),
        ("a|bc\ndef", "C-SPC C-n C-f C-x r t X Y RET", "aXYc\ndXY|f"),
        ("|a\nb", "C-SPC C-n C-x r N", "1 a\n|2 b"),
        ("a|bc\ndef", "C-x r z C-f", "ab|c\ndef"),
        // C-x SPC: the columns followed past the end of the lines
        ("a|bcd\ne\nfghi", "C-x SPC C-u 2 C-f C-n C-n C-w", "ad\ne\nf|i"),
        ("a|bcd\ne\nfghi", "C-x SPC C-f C-n C-f C-n DEL", "ad\ne\nf|i"),
        ("a|bcd\ne\nfghi", "C-x SPC C-n C-f C-f C-b C-n C-x r k", "acd\ne\nf|hi"),
        ("a|bcd\nefgh", "C-SPC C-n C-f C-x SPC C-w", "acd\ne|gh"), // the region made columns
        ("a|bcd\nefgh", "C-x SPC C-n C-e C-w", "a\ne|"),
        ("ab|cd\nefgh", "C-x SPC C-n C-a C-w", "cd\n|gh"),
        ("a|bc\ndef", "C-x SPC C-n C-f M-w M-> C-y", "abc\ndefb\n   e|"),
        ("a|bc\ndef", "C-x SPC C-n C-f C-w C-y", "ac\ndbf\n e|"),
        ("a|bc\ndef", "C-x SPC C-n C-f M-w C-a C-k C-y", "abc\ndef|"), // another kill since
        ("a|bc\ndef", "C-x SPC C-n C-f C-t X Y RET", "aXYc\ndXY|f"),
        ("a|bc\ndef", "C-x SPC C-n C-f C-o", "a| bc\nd ef"),
        ("a|bc\ndef", "C-x SPC C-n C-f x", "abc\ndex|f"),  // typing ends it
        ("a|bc\ndef", "C-x SPC C-n C-f C-g C-w", "a|f"),   // the plain region again
        ("a|bc\ndef", "C-x SPC C-n C-f C-x SPC", "a^bc\nde|f"),
        ("a|bc\ndef", "C-x SPC C-n C-f C-x SPC C-w", "a|f"),
        // C-x C-x: the corners in turn
        ("a|bcd\nefgh", "C-x SPC C-n C-f C-f C-x C-x", "a|bcd\nefgh"),
        ("a|bcd\nefgh", "C-x SPC C-n C-f C-f C-x C-x C-x C-x", "abcd\ne|fgh"),
        ("a|bcd\nefgh", "C-x SPC C-n C-f C-f C-x C-x C-x C-x C-x C-x", "abc|d\nefgh"),
        ("a|bcd\nefgh", "C-x SPC C-n C-f C-f C-x C-x C-x C-x C-x C-x C-x C-x", "abcd\nefg|h"),
        ("a|bcd\nefgh", "C-x SPC C-n C-f C-f C-x C-x C-x C-x C-w", "ad\ne|h"),
        // a macro plays it
        ("|ab\ncd\nef\ngh", "F3 C-x SPC C-n C-f C-w C-n C-a F4 F4", "b\nd\nf\nh|"),
        // registers
        ("|ab cd", "C-SPC M-f C-x r s q C-e C-x r i q", "ab cdab|"),
        ("ab| cd", "C-x r SPC p M-> C-x r j p", "ab| cd"),
        ("a|b\ncd", "C-SPC C-n C-f C-x r r t M-> C-x r i t", "ab\ncdb\n  d|"),
        ("a|b", "C-x r j Z", "a|b"),
        // C-y leaves the mark before the text
        ("|ab cd", "C-k C-y C-x C-x", "|ab cd^"),
    ]);
}

/// M-%: text ("|" point, "^" the other end of a region), what and with
/// what, the keys answered; the text and message after
/// "\\n", "\\t" and "\\\\" of a field; the place of its "\\c"
fn unescape(s: &str) -> (String, c_int) {
    let (mut out, mut at) = (String::new(), 0);
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match if c == '\\' { it.next() } else { out.push(c); continue } {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('c') => at = out.chars().count() as c_int,
            Some(c) => out.push(c),
            None => {}
        }
    }
    (out, at)
}

/// The keys of tests/fixtures/emacs/cases.txt, with what GNU Emacs gave
/// (written by tools/emacs_expected.py; EMACS_CASES=<file>: random ones)
fn compare() {
    if no_display() {
        return;
    }
    use lookin::editor::editor_emacs_base::get;
    use lookin::editor::editor_emacs_kill::{kill_text, last_kill};
    let escape = |s: &str| s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n");
    let random = std::env::var("EMACS_CASES").ok();
    let file = std::fs::read_to_string(random.as_deref().unwrap_or("tests/fixtures/emacs/cases.txt")).expect("the cases");
    let (mut played, mut wrong) = (0, 0);
    for line in file.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = line.splitn(3, '\t').collect();
        let [start, keys, expected] = f[..] else { panic!("bad case: {line}") };
        let (text, at) = unescape(start);
        let w = world_new(Some("a.txt"), &text);
        cursor_at(w, at);
        // C-n goes by the width of the characters
        lookin::editor::editor_defs::tab_view(&tabp(w)).unwrap().set_monospace(true);
        while glib::MainContext::default().iteration(false) {}
        kill_text(&tabp(w), "old".into());
        kill_text(&tabp(w), "KILL".into());
        press(keys);
        let mark = get(&tabp(w), |s| s.emacs_mark.clone().filter(|_| s.emacs_mark_active != 0));
        let mark = mark.map_or("-".to_string(), |m| m.buffer().unwrap().iter_at_mark(&m).offset().to_string());
        let got = format!("{}\t{}\t{mark}\t{}", escape(&text_of(w)), cursor(w), escape(&last_kill(&tabp(w)).unwrap_or_default()));
        world_free(w);
        played += 1;
        if got != expected {
            wrong += 1;
            println!("DIFF {start}\n  keys   {keys}\n  Emacs  {expected}\n  here   {got}");
        }
    }
    assert!(played > 0 && wrong == 0, "{wrong} of {played} cases differ from Emacs");
}

/// What a word and an expression are: not the same in a text and in code
fn syntax() {
    if no_display() {
        return;
    }
    check(&[
        ("|l'été don't", "M-f", "l'été| don't"),
        ("l'été don't|", "M-b M-b", "|l'été don't"),
        ("|a/b-c d", "C-M-f", "a/b-c| d"),
        ("|don't", "M-c", "Don't|"),
    ]);
    check_in("a.c", &[
        ("|l'x'", "M-f", "l|'x'"),
        ("|a->b", "C-M-f", "a|->b"),
    ]);
    check_in("a.json", &[
        ("|(a \")\" b) c", "C-M-f", "(a \")\" b)| c"),
        ("(a \")\" b)| c", "C-M-b", "|(a \")\" b) c"),
        ("\"a\\\"b\"| c", "C-M-b", "|\"a\\\"b\" c"),
    ]);
}

/// Where Emacs gave something else than was thought (tools/emacs_expected.py)
fn as_emacs() {
    if no_display() {
        return;
    }
    check(&[
        // two keys, one command: the kill is added
        ("|ab cd ef", "M-d M-z d C-y", "ab cd| ef"),
        ("|aB b", "M-z b", "| b"),
        ("|ab B b", "M-z B", "| b"),
        // only blanks left: the line break too
        ("a|  \nb", "C-k", "a|b"),
        // the text of a paragraph is one, over its lines
        ("|ab\ncd\n\nef", "M-e", "ab\ncd|\n\nef"),
        ("ab\ncd|\n\nef", "M-a", "|ab\ncd\n\nef"),
        // the region: as far as it goes in its lines
        ("a|b\naa\nc", "C-SPC M-> M-x s o r t - l i n e s RET", "aaa\nb\nc|"),
        ("a|b\nc\nd", "C-SPC M-> C-u 2 C-x TAB", "ab\n  c\n  d|"),
        // C-u n C-d kills; more than there is: nothing
        ("|abcd", "C-u 2 C-d C-e C-y", "cdab|"),
        ("ab|c", "C-u 2 C-d", "ab|c"),
        // a search, a line number: the region goes on
        ("|ab cd", "C-SPC C-s c RET", "^ab c|d"),
        ("|ab\ncd\nef", "C-SPC M-g g 2 RET", "^ab\n|cd\nef"),
        ("|ab", "M-g g 9 RET", "ab|"),
        // C-u ends a search and is an argument
        ("|abcdef", "C-s a C-u 2 C-f", "abc|def"),
        // the rectangle in M-%
        ("|aa\naa", "C-x SPC C-n C-f M-% a RET b RET !", "ba\nb|a"),
        // blanks at the end of no line
        ("a|bc\nde", "C-SPC C-n C-e C-f C-x r c", "a c\nd|"),
        // two blanks after a sentence stay
        ("|Aa.  Bb.\nCc dd", "M-q", "|Aa.  Bb.  Cc dd"),
        ("|Aa. Bb.\nCc dd", "M-q", "|Aa. Bb. Cc dd"),
    ]);
}

/// C-x SPC: what is shown, and what ends it
fn rectangle_mode() {
    if no_display() {
        return;
    }
    let w = world_new(Some("a.txt"), "abcd\ne\nfghi");
    let b = lookin::editor::editor_defs::tab_buffer(&tabp(w)).unwrap();
    // the characters tagged, "." the others
    let tagged = || -> String {
        let tag = b.tag_table().lookup("emacs_rectangle");
        text_of(w).chars().enumerate()
            .map(|(i, c)| if c == '\n' || tag.as_ref().is_some_and(|t| b.iter_at_offset(i as c_int).has_tag(t)) { c } else { '.' })
            .collect()
    };
    cursor_at(w, 1);
    for (keys, want) in [("C-x SPC", "....\n.\n...."), ("C-f C-f", ".bc.\n.\n...."), ("C-n", ".bc.\n.\n...."),
                         ("C-n", ".bc.\n.\n.gh."), ("C-b C-b C-b", "a...\n e\nf..."), ("C-x C-x", "a...\n e\nf..."),
                         ("C-x SPC", "....\n.\n....")] {
        press(keys);
        assert_eq!(tagged(), want.replace(' ', ""), "{keys}");
        assert_eq!(b.has_selection(), rectangle(&tabp(w)).is_none(), "{keys}"); // the plain region at the end
    }
    assert!(b.has_selection());
    // a click: the region is no more
    press("C-g M-< C-x SPC C-n C-n C-f");
    assert_eq!(tagged(), "a...\ne\nf...");
    b.place_cursor(&b.iter_at_offset(3));
    assert_eq!(tagged(), "....\n.\n....");
    press("C-f x");
    assert_eq!(shown(), "abcdx|\ne\nfghi");
    world_free(w);
}

fn query_replace() {
    if no_display() {
        return;
    }
    // C-M-%: expressions, groups, empty matches; ! as one by one
    check(&[
        ("|a1 b22", "C-M-% [ 0 - 9 ] + RET < \\ & > RET y y", "a<1> b<22>|"),
        ("|a1 b22", "C-M-% [ 0 - 9 ] + RET < \\ & > RET !", "a<1> b<22>|"),
        ("|ab cd", "C-M-% \\ ( . \\ ) \\ ( . \\ ) RET \\ 2 \\ 1 RET !", "bac |d"),
        ("|a\nb\n", "C-M-% ^ RET > RET y y y", ">a\n>b\n>|"),
        ("|a\nb", "C-M-% ^ RET > RET y y", ">a\n>|b"),
        ("|a\nb", "C-M-% ^ RET > RET !", ">a\n>|b"),
        ("|a\nb", "C-M-% ^ RET > RET n y", "a\n>|b"),
        ("|axb", "C-M-% x * RET - RET !", "-a-|b"),
        ("|a\nb c", "C-M-% \\ n RET SPC RET !", "a |b c"),
        ("|a a a", "C-M-% a RET \\ # RET y ! C-/", "0 a| a"),
        ("|a a a", "C-M-% a RET \\ # RET !", "0 1 2|"),
        ("|a1 a2 a3", "C-M-% a \\ ( . \\ ) RET \\ 1 \\ 1 RET y y ^ q", "11 22| a3"),
        ("|a1 a2", "C-M-% a \\ ( . \\ ) RET \\ 1 \\ 1 RET y ^ y q", "11 a2|"),
        ("|foo FOO Foo", "C-M-% f \\ ( o + \\ ) RET b \\ 1 RET !", "boo BOO Boo|"),
        // only the region, whose end is not one of a line
        ("|ab ab ab", "C-SPC C-u 5 C-f C-M-% a b $ RET x RET", "|ab ab ab"),
        ("|a a a", "C-SPC C-u 3 C-f C-M-% a RET b RET !", "b b| a"),
        ("|a\nb\nc", "C-SPC C-n C-n C-M-% ^ RET > RET !", ">a\n>b\n>|c"),
        // half an expression: asked again; the last pair, not that of M-%
        ("|a a", "C-M-% a \\ ( RET C-g", "|a a"),
        ("|a a", "C-M-% a RET \\ q RET C-g", "|a a"),
        ("|a a a a a a", "C-M-% a RET b RET y q M-% a RET c RET y q C-M-% RET y q", "b a c a c a|"),
        ("|a. ab", "M-% a . RET x RET !", "x| ab"),
    ]);
    const CASES: &[(&str, &str, &str, &str, &str, &str)] = &[
        // each match asked, from point
        ("a |a a a", "a", "b", "yny", "a b a b|", "Replaced 2 occurrences"),
        ("|a a a", "a", "b", " nq", "b a a|", "Replaced 1 occurrence"),
        ("|a a a", "a", "bb", "y!", "bb bb bb|", "Replaced 3 occurrences"),
        ("|a a a", "a", "b", ".", "b| a a", "Replaced 1 occurrence"),
        ("|a a", "x", "b", "", "|a a", "Replaced 0 occurrences"),
        // only the region
        ("a |a a^ a", "a", "b", "!", "a b b| a", "Replaced 2 occurrences"),
        ("a ^a a| a", "a", "aa", "!", "a aa aa| a", "Replaced 2 occurrences"),
        // back: the text it had, asked again
        ("|a a a", "a", "bb", "yyunn", "bb a a|", "Replaced 1 occurrence"),
        ("|a a a", "a", "b", "yuy!", "b b b|", "Replaced 3 occurrences"),
        ("|a a", "a", "b", "^q", "a| a", "Replaced 0 occurrences"),
        // the case follows, unless a capital was typed
        ("|foo Foo FOO", "foo", "bar", "!", "bar Bar BAR|", "Replaced 3 occurrences"),
        ("|foo Foo FOO", "Foo", "bar", "!", "foo bar| FOO", "Replaced 1 occurrence"),
        ("|foo Foo", "foo", "Bar", "!", "Bar Bar|", "Replaced 2 occurrences"),
        ("|a.a b", "a.", "", "!", "|a b", "Replaced 1 occurrence"),
        // an unknown key explains, and changes nothing
        ("|a a", "a", "b", "z?q", "a| a", "Replaced 0 occurrences"),
    ];
    for &(before, find, rep, keys, after, said) in CASES {
        let point = before.replace('^', "").find('|').unwrap() as c_int;
        let mark = before.replace('|', "").find('^').map(|m| m as c_int);
        let w = world_new(Some("a.txt"), &before.replace(['|', '^'], ""));
        cursor_at(w, mark.unwrap_or(point));
        if mark.is_some() {
            assert!(key(w, gdk::GDK_KEY_space, gdk::GDK_CONTROL_MASK));
            let by = point - mark.unwrap();
            for _ in 0..by.abs() {
                key(w, if by > 0 { gdk::GDK_KEY_f } else { gdk::GDK_KEY_b }, gdk::GDK_CONTROL_MASK);
            }
        }
        assert!(key(w, gdk::GDK_KEY_percent, gdk::GDK_ALT_MASK));
        activate(w, find);
        activate(w, rep);
        for k in keys.chars() {
            assert_eq!(mini_mode(w), EMACS_MINI_QUERY, "{before} {keys}");
            assert!(mb_key(w, k as i32, 0));
        }
        let mut shown = text_of(w);
        shown.insert(cursor(w) as usize, '|');
        assert_eq!((shown.as_str(), echo(w).as_str()), (after, said), "{before} {find} {rep} {keys}");
        assert_eq!(mini_mode(w), EMACS_MINI_NONE);
        assert_tag(w, "emacs_isearch", "");
        assert_tag(w, "emacs_isearch_lazy", "");
        // an empty answer: the same pair again
        if said.starts_with("Replaced 3") {
            set_text(w, "a foo");
            cursor_at(w, 0);
            assert!(key(w, gdk::GDK_KEY_percent, gdk::GDK_ALT_MASK));
            activate(w, "");
            assert!(mb_key(w, gdk::GDK_KEY_exclam, 0));
            assert_ne!(text_of(w), "a foo");
            // one undo for all of them; C-g and command keys stop
            assert!(key(w, gdk::GDK_KEY_slash, gdk::GDK_CONTROL_MASK));
            assert_text(w, "a foo");
            for (k, at) in [(gdk::GDK_KEY_g, None), (gdk::GDK_KEY_a, Some(0))] {
                cursor_at(w, 0);
                assert!(key(w, gdk::GDK_KEY_percent, gdk::GDK_ALT_MASK));
                activate(w, "");
                assert!(mb_key(w, k, gdk::GDK_CONTROL_MASK));
                assert_eq!(mini_mode(w), EMACS_MINI_NONE);
                assert_text(w, "a foo");
                assert!(at.is_none_or(|at| cursor(w) == at)); // C-a ran
            }
        }
        // the text changed under the question: nothing is replaced
        if keys == "!" && find == "a" {
            set_text(w, "a a");
            cursor_at(w, 0);
            assert!(key(w, gdk::GDK_KEY_percent, gdk::GDK_ALT_MASK));
            activate(w, "");
            set_text(w, "zzz");
            assert!(mb_key(w, gdk::GDK_KEY_y, 0));
            assert_text(w, "zzz");
        }
        world_free(w);
    }
}

fn isearch() {
    if no_display() {
        return;
    }
    let w = world_new(Some("a.txt"), "foo bar foo\nFoo baz foo");
    let st = st(w);
    let ctrl = gdk::GDK_CONTROL_MASK;
    // SAFETY: the world's state, buffer and widgets
    unsafe {
        cursor_at(w, 2);
        // the mark stays active (here there is none: a selection is dropped)
        (*st).emacs_mark_active = 1;
        let (mut a, mut b) = (iter(), iter());
        g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut a, 2);
        g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut b, 5);
        g::gtk_text_buffer_select_range(buf(w), &a, &b);
        search(w, true);
        assert_eq!((*st).emacs_mark_active, 1);
        assert_eq!((*st).emacs_is_origin, 2);
        assert_eq!(cursor(w), 2);
        assert_eq!(bound(w), 2);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "I-search: ");
        assert!(!visible((*st).emacs_mb_echo.p()));
        assert!((*st).emacs_is_steps.is_some());
        assert_eq!(steps_len(w), 0);
        // typed: the next match from the origin, the others lit, the count
        type_(w, "f");
        assert_eq!(steps_len(w), 1);
        assert_ne!((*st).emacs_is_has, 0);
        assert_eq!((*st).emacs_is_ms, 8);
        assert_eq!((*st).emacs_is_me, 9);
        assert_eq!(cursor(w), 9);
        assert_tag(w, "emacs_isearch", "[8 9]");
        assert_tag(w, "emacs_isearch_lazy", "[0 1] [8 9] [12 13] [20 21]");
        assert_eq!(echo(w), "[2/4]");
        assert!(visible((*st).emacs_mb_echo.p()));
        let table = g::gtk_text_buffer_get_tag_table(buf(w));
        let cur = g::gtk_text_tag_table_lookup(table, c"emacs_isearch".as_ptr());
        let lazy = g::gtk_text_tag_table_lookup(table, c"emacs_isearch_lazy".as_ptr());
        assert_eq!(g::gtk_text_tag_get_priority(cur), g::gtk_text_tag_table_get_size(table) - 1);
        assert!(g::gtk_text_tag_get_priority(lazy) < g::gtk_text_tag_get_priority(cur));
        let mut bg_set: gboolean = 0;
        go::g_object_get(cur.cast(), c"background-set".as_ptr(), &mut bg_set as *mut gboolean, null::<c_char>());
        assert_ne!(bg_set, 0);
        type_(w, "o");
        assert_eq!((*st).emacs_is_ms, 8);
        assert_eq!(cursor(w), 10);
        assert_eq!(echo(w), "[2/4]");
        let mb_entry: gtk4::Widget = glib::translate::from_glib_none((*st).emacs_mb_entry.p());
        assert_eq!(lookin::gtk_glue::rust_data::<_, String>(&mb_entry, "isearch-query").as_deref().map(String::as_str), Some("fo"));
        // C-s: the next ones, then failing, then wrapped
        assert!(mb_key(w, gdk::GDK_KEY_s, ctrl));
        assert_eq!((*st).emacs_is_ms, 12);
        assert_eq!(echo(w), "[3/4]");
        assert!(mb_key(w, gdk::GDK_KEY_S, ctrl));
        assert_eq!((*st).emacs_is_ms, 20);
        assert_eq!(echo(w), "[4/4]");
        assert!(mb_key(w, gdk::GDK_KEY_s, ctrl));
        assert_ne!((*st).emacs_is_failing, 0);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "Failing I-search: ");
        assert_eq!(echo(w), "[?/4]");
        assert_eq!((*st).emacs_is_ms, 20);
        assert!(mb_key(w, gdk::GDK_KEY_s, ctrl));
        assert_eq!((*st).emacs_is_failing, 0);
        assert_ne!((*st).emacs_is_wrapped, 0);
        assert_eq!((*st).emacs_is_ms, 0);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "Wrapped I-search: ");
        assert_eq!(echo(w), "[1/4]");
        // C-r: the same match, the cursor at its start
        assert!(mb_key(w, gdk::GDK_KEY_r, ctrl));
        assert_eq!((*st).emacs_is_ms, 0);
        assert_eq!(cursor(w), 0);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "Wrapped I-search backward: ");
        assert!(mb_key(w, gdk::GDK_KEY_r, ctrl));
        assert_ne!((*st).emacs_is_failing, 0);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "Failing wrapped I-search backward: ");
        assert!(mb_key(w, gdk::GDK_KEY_r, ctrl));
        assert_eq!((*st).emacs_is_ms, 20);
        assert_eq!(cursor(w), 20);
        assert!(mb_key(w, gdk::GDK_KEY_r, ctrl));
        assert_eq!((*st).emacs_is_ms, 12);
        // DEL: the steps back one by one
        let n = steps_len(w);
        assert_eq!(n, 10);
        assert!(mb_key(w, gdk::GDK_KEY_BackSpace, 0));
        assert_eq!((*st).emacs_is_ms, 20);
        assert_eq!(steps_len(w), n - 1);
        for _ in 0..n - 3 {
            assert!(mb_key(w, gdk::GDK_KEY_BackSpace, 0));
        }
        assert_eq!(entry(w), "fo");
        assert_eq!((*st).emacs_is_ms, 8);
        assert_ne!((*st).emacs_is_forward, 0);
        assert_eq!((*st).emacs_is_wrapped, 0);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "I-search: ");
        assert!(mb_key(w, gdk::GDK_KEY_BackSpace, 0));
        assert_eq!(entry(w), "f");
        assert!(mb_key(w, gdk::GDK_KEY_BackSpace, 0));
        assert_eq!(entry(w), "");
        assert_eq!((*st).emacs_is_has, 0);
        assert_eq!(cursor(w), 2);
        assert_eq!(echo(w), "");
        assert!(!visible((*st).emacs_mb_echo.p()));
        assert_tag(w, "emacs_isearch", "");
        assert_tag(w, "emacs_isearch_lazy", "");
        assert!(mb_key(w, gdk::GDK_KEY_BackSpace, 0)); // no step left
        assert_eq!(steps_len(w), 0);
        // C-w: the word after the match
        type_(w, "b");
        assert_eq!((*st).emacs_is_ms, 4);
        assert!(mb_key(w, gdk::GDK_KEY_w, ctrl));
        assert_eq!(entry(w), "bar");
        assert_eq!((*st).emacs_is_me, 7);
        assert_eq!(steps_len(w), 2);
        assert!(mb_key(w, gdk::GDK_KEY_BackSpace, 0));
        assert_eq!(entry(w), "b");
        // upper case: case-sensitive
        assert!(mb_key(w, gdk::GDK_KEY_BackSpace, 0));
        assert_eq!(entry(w), "");
        assert_eq!(steps_len(w), 0);
        type_(w, "F");
        assert_eq!((*st).emacs_is_ms, 12);
        assert_eq!(echo(w), "[1/1]");
        // typing on failing stays failing
        type_(w, "x");
        assert_ne!((*st).emacs_is_failing, 0);
        type_(w, "y");
        assert_ne!((*st).emacs_is_failing, 0);
        assert_eq!((*st).emacs_is_ms, 12);
        // C-g: the failing part dropped first, then cancelled
        assert!(mb_key(w, gdk::GDK_KEY_g, ctrl));
        assert_eq!(entry(w), "F");
        assert_eq!((*st).emacs_is_failing, 0);
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_ISEARCH_FWD);
        assert!(mb_key(w, gdk::GDK_KEY_Escape, 0));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        assert_eq!(cursor(w), 2);
        assert_eq!(echo(w), "Quit");
        assert_eq!(steps_len(w), 0);
        assert_tag(w, "emacs_isearch", "");
        assert_tag(w, "emacs_isearch_lazy", "");
        assert!((*st).emacs_last_search.is_none());
    }
    world_free(w);
}

fn isearch_exit_(w: *mut World, accept: bool) {
    emacs_isearch_exit(&tabp(w), accept as c_int);
}

fn isearch_exit() {
    if no_display() {
        return;
    }
    let w = world_new(Some("a.txt"), "foo bar foo\nbaz");
    let st = st(w);
    let ctrl = gdk::GDK_CONTROL_MASK;
    // SAFETY: the world's state, buffer and widgets
    unsafe {
        isearch_exit_(w, true); // not searching: nothing
        assert_eq!(echo(w), "Emacs mode ready");
        // RET: kept, the mark at the origin, the query remembered
        cursor_at(w, 1);
        search(w, true);
        type_(w, "ba");
        assert!(mb_key(w, gdk::GDK_KEY_Return, 0));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        assert_eq!(cursor(w), 6);
        assert_eq!((*st).emacs_last_search.as_deref(), Some("ba"));
        assert_eq!(mark_of(w), 1);
        assert_eq!(echo(w), "Mark saved where search started");
        assert_tag(w, "emacs_isearch_lazy", "");
        assert_ne!(g::gtk_widget_is_focus((&(*w).tab).view.ptr()), 0);
        // a wrapped search accepted: the next one starts unwrapped
        cursor_at(w, 13);
        search(w, true);
        type_(w, "fo");
        assert!(mb_key(w, gdk::GDK_KEY_s, ctrl));
        assert!(mb_key(w, gdk::GDK_KEY_s, ctrl));
        assert_ne!((*st).emacs_is_wrapped, 0);
        isearch_exit_(w, true);
        search(w, true);
        assert_eq!((*st).emacs_is_wrapped, 0);
        type_(w, "o");
        assert_eq!(label((*st).emacs_mb_prompt.p()), "I-search: ");
        isearch_exit_(w, false);
        (*st).emacs_last_search = None;
        (*st).emacs_last_search = Some("ba".into());
        set_entry(w, "ba");
        cursor_at(w, 6);
        (*st).emacs_is_origin = 1;
        // The entry still holds "ba": the new search starts at point all the
        // same, not where the one before did
        assert!(key(w, gdk::GDK_KEY_s, ctrl));
        assert_eq!((*st).emacs_is_origin, 6);
        assert_eq!(cursor(w), 6);
        assert_eq!(entry(w), "");
        assert_eq!(steps_len(w), 0);
        isearch_exit_(w, false);
        cursor_at(w, 6);
        // C-s C-s: the last search again; C-r C-r backward
        search(w, true);
        assert!(mb_key(w, gdk::GDK_KEY_s, ctrl));
        assert_eq!(entry(w), "ba");
        assert_eq!((*st).emacs_is_ms, 12);
        assert_eq!(steps_len(w), 1);
        assert!(mb_key(w, gdk::GDK_KEY_KP_Enter, 0));
        assert_eq!(mark_of(w), 6); // moved
        search(w, false);
        assert_eq!(label((*st).emacs_mb_prompt.p()), "I-search backward: ");
        assert!(mb_key(w, gdk::GDK_KEY_r, ctrl));
        assert_eq!((*st).emacs_is_ms, 12); // ending at the origin
        assert!(mb_key(w, gdk::GDK_KEY_r, ctrl));
        assert_eq!((*st).emacs_is_ms, 4);
        assert_eq!(cursor(w), 4);
        assert_eq!(echo(w), "[1/2]");
        // backward typing extends at the match
        type_(w, "r");
        assert_eq!((*st).emacs_is_ms, 4);
        assert_eq!(entry(w), "bar");
        // accepted where it started: no mark message
        isearch_exit_(w, true);
        cursor_at(w, 3);
        search(w, true);
        isearch_exit_(w, true);
        assert_eq!(echo(w), "");
        assert_eq!((*st).emacs_last_search.as_deref(), Some("bar")); // an empty query keeps it
        // C-s with nothing searched before: nothing
        (*st).emacs_last_search = None;
        (*st).emacs_last_search = None;
        search(w, true);
        assert!(mb_key(w, gdk::GDK_KEY_s, ctrl));
        assert_eq!(entry(w), "");
        assert_eq!(steps_len(w), 0);
        (*st).emacs_last_search = Some("".into());
        assert!(mb_key(w, gdk::GDK_KEY_s, ctrl));
        assert_eq!(steps_len(w), 0);
        // C-g with an empty query: cancelled
        assert!(mb_key(w, gdk::GDK_KEY_G, ctrl));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        // C-g with a failing query from the start: cancelled at once
        search(w, true);
        type_(w, "zz");
        assert_ne!((*st).emacs_is_failing, 0);
        assert_eq!(steps_len(w), 2);
        set_entry(w, "q");
        (*st).emacs_is_steps.as_mut().unwrap().clear();
        assert!(mb_key(w, gdk::GDK_KEY_g, ctrl));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        assert_eq!(cursor(w), 3);
        // another key: the search ends and the key runs
        search(w, true);
        type_(w, "baz");
        assert!(mb_key(w, gdk::GDK_KEY_a, ctrl));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        assert_eq!((*st).emacs_last_search.as_deref(), Some("baz"));
        assert_eq!(cursor(w), 12);
        search(w, true);
        type_(w, "foo");
        assert!(mb_key(w, gdk::GDK_KEY_x, gdk::GDK_ALT_MASK));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_MX);
        close_mb(w);
        // a motion: ended, the view moves
        cursor_at(w, 0);
        search(w, true);
        type_(w, "bar");
        assert_eq!(cursor(w), 7);
        assert!(mb_key(w, gdk::GDK_KEY_Right, 0));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        assert_eq!(cursor(w), 8);
        search(w, true);
        type_(w, "baz");
        assert!(mb_key(w, gdk::GDK_KEY_Home, 0));
        assert_eq!(cursor(w), 12);
        // the mark active: the region goes on to the match
        (*st).emacs_last_set_mark = 0;
        assert!(key(w, gdk::GDK_KEY_space, ctrl));
        search(w, true);
        assert_eq!((*st).emacs_mark_active, 1);
        type_(w, "z");
        assert!(mb_key(w, gdk::GDK_KEY_Tab, 0));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
        // characters and modifiers alone: the entry's
        search(w, true);
        assert!(!mb_key(w, gdk::GDK_KEY_a, 0));
        assert!(!mb_key(w, gdk::GDK_KEY_Control_L, ctrl));
        assert!(!mb_key(w, gdk::GDK_KEY_ISO_Level3_Shift, 0));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_ISEARCH_FWD);
        assert!(mb_key(w, gdk::GDK_KEY_BackSpace, ctrl));
        assert_eq!((*st).emacs_mini_mode, EMACS_MINI_NONE);
    }
    world_free(w);
}

fn isearch_many() {
    if no_display() {
        return;
    }
    let text = "a".repeat(10002);
    let mut w = world_new(Some("a.txt"), &text);
    // SAFETY: the world's state
    unsafe {
        search(w, true);
        type_(w, "a");
        assert_eq!(if !(&(*w).st).emacs_mb_echo.is_none() { Some(echo(w)) } else { None }.as_deref(), Some("[1/10000+]"));
        assert!(mb_key(w, gdk::GDK_KEY_r, gdk::GDK_CONTROL_MASK));
        assert!(mb_key(w, gdk::GDK_KEY_r, gdk::GDK_CONTROL_MASK));
        assert_eq!(echo(w), "[?/10000+]");
        isearch_exit_(w, false);
    }
    world_free(w);
    // C-w with no word left: the rest of the buffer
    w = world_new(Some("a.txt"), "foo bar  ");
    search(w, true);
    type_(w, "bar");
    assert!(mb_key(w, gdk::GDK_KEY_w, gdk::GDK_CONTROL_MASK));
    assert_eq!(entry(w), "bar  ");
    // SAFETY: the world's state
    assert_eq!(unsafe { (&(*w).st).emacs_is_me }, 9);
    world_free(w);
    // accents: lower case folds, upper case does not
    w = world_new(Some("a.txt"), "é É e");
    search(w, true);
    type_(w, "É");
    assert_eq!(echo(w), "[1/1]");
    // SAFETY: the world's state
    assert_eq!(unsafe { (&(*w).st).emacs_is_ms }, 2);
    assert!(mb_key(w, gdk::GDK_KEY_BackSpace, 0));
    type_(w, "é");
    assert_eq!(echo(w), "[1/2]");
    world_free(w);
}
