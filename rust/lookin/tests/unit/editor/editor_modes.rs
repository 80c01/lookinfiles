//! editor_modes: the state and the three bars made for a tab (the old
//! status line hidden), the mode applied (the bar shown, Emacs overwrite
//! off, Vim's engine), the state freed; the text commands (alignments with
//! and without a width, fill paragraph, the case changes, indent /
//! unindent, find forward and backward with and without wrapping, replace
//! one and all, go to a line, the wrapping toggled); save as (relative to
//! the file or to the base folder, absolute, empty, a folder that is
//! missing with its message per mode, the tab renamed and its label); the
//! file's text (a final break, Vim's fixeol given to every view of the
//! buffer); the status bars of each mode and their refresh; the keys (C-u
//! in Emacs and not in Vim, the tab keys of Notepad and Vim stepping the
//! notebook, modifiers keeping C-u, Ctrl+Q left alone, no state), the keys
//! claimed (only with the focus in the view), the pending prefixes
//! cancelled, messages per mode, the tab label (modified, a buffer), the
//! bars' clip and shrinkable labels, the watch's hooks (auto reload per
//! mode, notices).

// Without GtkSourceView, the helpers of its cases are left unused
#![cfg_attr(not(have_gsv), allow(unused_imports, dead_code))]

use lookin::core::app_types::app_static;
use lookin::core::app_types::App;
use crate::support::app::{gstr, notice};
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, owned, set_contents, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::editor::editor_modes_private::{mode_state, mode_state_put, mode_state_take};
use lookin::editor::editor_modes_private::WidgetPtr;
use lookin::core::app_events::{app_events_subscribe, APP_EVENT_FILES_CHANGED, APP_EVENT_STATUS_CHANGED};
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor_defs::{CASE_CAPITALIZE, CASE_LOWER, CASE_TOGGLE, CASE_UPPER, EDITOR_MODE_EMACS,
                                  EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use lookin::editor::editor_fold::{editor_fold_attach, editor_fold_release};
use lookin::editor::editor_modes::*;
use lookin::editor::editor_modes_private::{EditorModeState, EMACS_MINI_GOTO_LINE, EMACS_MINI_NONE,
                                           EMACS_PREFIX_CTRL_X, EMACS_PREFIX_NONE, ORG_PREFIX_C_C, ORG_PREFIX_NONE};
use lookin::editor::editor_watch::{editor_watch_check_tab, editor_watch_free, editor_watch_record};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "editor_modes",
    display: true,
    cases: &[
        ("init_apply_free", init_apply_free),
        ("align", align),
        ("fill", fill),
        ("case_indent", case_indent),
        ("find_replace", find_replace),
        ("goto_wrap", goto_wrap),
        ("save_as", save_as_case),
        ("file_text", file_text_case),
        ("status", status),
        ("keys", keys),
        ("attached_keys", attached_keys),
        ("claims_cancel", claims_cancel),
        ("message_label", message_label),
        ("bars", bars),
        ("watch_hooks", watch_hooks),
    ],
    init: Some(init),
    ..Suite::BASE
};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
}

/// A spare app, nothing subscribed: its events go nowhere
fn no_events() -> lookin::core::app_types::App {
    lookin::core::app_types::app_static(crate::support::app::app_new())
}

fn init() {
    setenv("LANGUAGE", "C");
}

fn events_now() -> String {
    EVENTS.with(|e| e.borrow().clone())
}

fn events_clear() {
    EVENTS.with(|e| e.borrow_mut().clear());
}

fn on_files(_a: App) {
    EVENTS.with(|e| e.borrow_mut().push_str("[files]"));
}

fn on_status(_a: App) {
    EVENTS.with(|e| e.borrow_mut().push_str("[status]"));
}

struct World {
    app: *mut AppData,
    tab: *mut EditorTab,
    win: *mut GtkWidget,
    nb: *mut GtkWidget,
    dir: PathBuf,
}

fn wait_ms(ms: u64) {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < end {
        crate::support::iterate(false);
    }
}

fn iter() -> g::GtkTextIter {
    // SAFETY: a plain struct, filled by GTK before use
    unsafe { std::mem::zeroed() }
}

fn world_new(name: &str, mode: c_int, text: &str) -> World {
    let dir = tmp_dir("test-editor-modes-XXXXXX");
    // SAFETY: GTK started; zeroed AppData and EditorTab (valid zeroed)
    unsafe {
        let app = crate::support::app::app_new();
        (*app).base_dir.set(lookin::glib::take(gstr(&dir.to_string_lossy())).as_deref());
        app_events_subscribe(app_static(app), APP_EVENT_FILES_CHANGED, Some(on_files));
        app_events_subscribe(app_static(app), APP_EVENT_STATUS_CHANGED, Some(on_status));
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 600, 300);
        (*app).window.set_ptr(win.cast());
        let nb = g::gtk_notebook_new();
        g::gtk_window_set_child(win.cast(), nb);
        let t = crate::support::editor::tab_new(app, None);
        (*t).name.set(lookin::glib::take(gstr(name)).as_deref());
        (*t).mode.set(mode);
        #[cfg(have_gsv)]
        {
            extern "C" {
                fn gtk_source_buffer_new(table: *mut c_void) -> *mut g::GtkTextBuffer;
            }
            (*t).buffer.set_ptr(gtk_source_buffer_new(null_mut()));
        }
        #[cfg(not(have_gsv))]
        {
            (*t).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        }
        let c = cstr(text);
        g::gtk_text_buffer_set_text((*t).buffer.ptr(), c.as_ptr(), -1);
        g::gtk_text_buffer_set_modified((*t).buffer.ptr(), 0);
        let mut s = iter();
        g::gtk_text_buffer_get_start_iter((*t).buffer.ptr(), &mut s);
        g::gtk_text_buffer_place_cursor((*t).buffer.ptr(), &s);
        (*t).view.set_ptr(g::gtk_text_view_new_with_buffer((*t).buffer.ptr()));
        (*t).scroll.set_ptr(g::gtk_scrolled_window_new());
        g::gtk_scrolled_window_set_child((*t).scroll.ptr().cast(), (*t).view.ptr());
        g::gtk_widget_set_vexpand((*t).scroll.ptr(), 1);
        (*t).container.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_box_append((*t).container.ptr().cast(), (*t).scroll.ptr());
        (*t).status_bar.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0));
        g::gtk_box_append((*t).container.ptr().cast(), (*t).status_bar.ptr());
        (*t).tab_label.set_ptr(glib::gobject_ffi::g_object_ref_sink(g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0).cast()).cast());
        g::gtk_box_append((*t).tab_label.ptr().cast(), g::gtk_image_new());
        g::gtk_box_append((*t).tab_label.ptr().cast(), g::gtk_label_new(c"-".as_ptr()));
        g::gtk_notebook_append_page(nb.cast(), g::gtk_label_new(c"first".as_ptr()), null_mut());
        g::gtk_notebook_append_page(nb.cast(), (*t).container.ptr(), (*t).tab_label.ptr());
        g::gtk_notebook_append_page(nb.cast(), g::gtk_label_new(c"third".as_ptr()), null_mut());
        (*t).nb.set_ptr(nb);
        crate::support::editor::list_set(&(*app).editors, &[t]);
        editor_modes_init_watch_hooks();
        editor_modes_init_tab(app_static(app), &crate::support::editor::tab_rc(t));
        g::gtk_window_present(win.cast());
        g::gtk_notebook_set_current_page(nb.cast(), 1);
        wait_ms(30);
        events_clear();
        World { app, tab: t, win, nb, dir }
    }
}

fn world_free(w: World) {
    let t = w.tab;
    // SAFETY: the world of world_new(), freed once
    unsafe {
        editor_watch_free(app_static(w.app));
        glib::gobject_ffi::g_signal_handlers_disconnect_matched((*t).buffer.ptr().cast(),
                                                                glib::gobject_ffi::G_SIGNAL_MATCH_DATA, 0, 0,
                                                                null_mut(), null_mut(), t.cast());
        editor_modes_free_tab(&crate::support::editor::tab_rc(t));
        g::gtk_window_destroy(w.win.cast());
        wait_ms(10);
        glib::gobject_ffi::g_object_unref((*t).tab_label.ptr().cast());
        glib::gobject_ffi::g_object_unref((*t).buffer.ptr().cast());
        (*t).path.clear();
        (*t).name.clear();
        crate::support::editor::tab_free(t);
        (*w.app).editors.borrow_mut().clear();
        (*w.app).base_dir.clear();
    }
    let _ = std::fs::remove_dir_all(&w.dir);
}

fn st_of(w: &World) -> *mut EditorModeState {
    // SAFETY: the world's tab
    unsafe { mode_state(&crate::support::editor::tab_rc(w.tab)) }
}

fn buf(w: &World) -> *mut g::GtkTextBuffer {
    // SAFETY: the world's tab
    unsafe { (*w.tab).buffer.ptr() }
}

fn text_of(w: &World) -> String {
    // SAFETY: the world's buffer
    unsafe {
        let (mut a, mut e) = (iter(), iter());
        g::gtk_text_buffer_get_bounds(buf(w), &mut a, &mut e);
        owned(g::gtk_text_buffer_get_text(buf(w), &a, &e, 1)).unwrap_or_default()
    }
}

#[track_caller]
fn assert_text(w: &World, expected: &str) {
    assert_eq!(text_of(w), expected);
}

fn set_text(w: &World, text: &str) {
    let c = cstr(text);
    // SAFETY: the world's buffer
    unsafe { g::gtk_text_buffer_set_text(buf(w), c.as_ptr(), -1) };
}

fn select_range(w: &World, ins: c_int, bound: c_int) {
    // SAFETY: the world's buffer
    unsafe {
        let (mut a, mut b) = (iter(), iter());
        g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut a, ins);
        g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut b, bound);
        g::gtk_text_buffer_select_range(buf(w), &a, &b);
    }
}

fn cursor_at(w: &World, offset: c_int) {
    select_range(w, offset, offset);
}

/// The selection as "insert-bound" offsets
fn selection(w: &World) -> String {
    // SAFETY: the world's buffer
    unsafe {
        let b = buf(w);
        let (mut a, mut c) = (iter(), iter());
        g::gtk_text_buffer_get_iter_at_mark(b, &mut a, g::gtk_text_buffer_get_insert(b));
        g::gtk_text_buffer_get_iter_at_mark(b, &mut c, g::gtk_text_buffer_get_selection_bound(b));
        format!("{}-{}", g::gtk_text_iter_get_offset(&a), g::gtk_text_iter_get_offset(&c))
    }
}

#[track_caller]
fn assert_selection(w: &World, expected: &str) {
    assert_eq!(selection(w), expected);
}

fn label(l: *mut GtkWidget) -> String {
    // SAFETY: a label
    unsafe { borrowed(g::gtk_label_get_text(l.cast())).unwrap_or("").to_string() }
}

fn label_is_set(l: *mut GtkWidget) -> bool {
    // SAFETY: a label
    unsafe { !g::gtk_label_get_text(l.cast()).is_null() }
}

fn set_label(l: *mut GtkWidget, text: &str) {
    let c = cstr(text);
    // SAFETY: a label
    unsafe { g::gtk_label_set_text(l.cast(), c.as_ptr()) };
}

fn tab_title(w: &World) -> String {
    // SAFETY: the world's tab label
    label(unsafe { g::gtk_widget_get_last_child((*w.tab).tab_label.ptr()) })
}

/// The tag ranges of name as "[a b]"
fn tag_ranges(w: &World, name: &str) -> String {
    let mut s = String::new();
    let c = cstr(name);
    // SAFETY: the world's buffer, its tags
    unsafe {
        let b = buf(w);
        let t = g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(b), c.as_ptr());
        if t.is_null() {
            return s;
        }
        let mut it = iter();
        g::gtk_text_buffer_get_start_iter(b, &mut it);
        loop {
            if g::gtk_text_iter_starts_tag(&it, t) != 0 {
                s.push_str(&format!("[{}", g::gtk_text_iter_get_offset(&it)));
            }
            if g::gtk_text_iter_ends_tag(&it, t) != 0 {
                s.push_str(&format!(" {}]", g::gtk_text_iter_get_offset(&it)));
            }
            if g::gtk_text_iter_forward_to_tag_toggle(&mut it, t) == 0 {
                break;
            }
        }
    }
    s
}

#[track_caller]
fn assert_tag(w: &World, name: &str, expected: &str) {
    assert_eq!(tag_ranges(w, name), expected);
}

fn file_text(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn key(w: &World, keyval: i32, state: gdk::GdkModifierType) -> bool {
    editor_modes_handle_key(app_static(w.app), &crate::support::editor::tab_rc(w.tab), keyval as c_uint, 0, state) != 0
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn find(w: &World, q: Option<&str>, forward: bool, wrap: bool) -> bool {
    let c = q.map(cstr);
    // SAFETY: the world's tab, a string or NULL
    unsafe {
        editor_mode_find_next(&crate::support::editor::tab_rc(w.tab), c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()), forward as c_int,
                              wrap as c_int) != 0
    }
}

fn replace(w: &World, q: &str, r: Option<&str>, all: bool) -> c_int {
    let cq = cstr(q);
    let cr = r.map(cstr);
    // SAFETY: the world's tab, strings or NULL
    unsafe { editor_mode_replace(&crate::support::editor::tab_rc(w.tab), cq.as_ptr(), cr.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()), all as c_int) }
}

fn save_as(app: *mut AppData, t: *mut EditorTab, path: Option<&str>) -> bool {
    let c = path.map(cstr);
    // SAFETY: NULL or the app and tab, a path or NULL
    unsafe { editor_save_tab_as(app_static(app), &crate::support::editor::tab_rc(t), c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr())) != 0 }
}

fn file_text_of(t: *mut EditorTab) -> Option<String> {
    // SAFETY: a tab; a new string
    unsafe { owned(editor_tab_file_text(&crate::support::editor::tab_rc(t))) }
}

// ---------------------------------------------------------------------------

fn init_apply_free() {
    if no_display() {
        return;
    }
    let w = world_new("notes.txt", EDITOR_MODE_NOTEPAD, "one\ntwo");
    let t = w.tab;
    let st = st_of(&w);
    // SAFETY: the world's tab, state and widgets
    unsafe {
        assert!(!st.is_null());
        assert!((*st).tab.as_ptr() == t.cast_const());
        assert!((*st).app.is_some_and(|a| std::ptr::eq(a, w.app)));
        // The three bars after the old status line, hidden; Notepad's shown
        assert!(!visible((*t).status_bar.ptr()));
        assert!(g::gtk_widget_get_next_sibling((*t).status_bar.ptr()) == (*st).np_box.p());
        assert!(g::gtk_widget_get_next_sibling((*st).np_box.p()) == (*st).emacs_box.p());
        assert!(g::gtk_widget_get_next_sibling((*st).emacs_box.p()) == (*st).vim_box.p());
        assert!(visible((*st).np_box.p()));
        assert!(!visible((*st).emacs_box.p()));
        assert!(!visible((*st).vim_box.p()));
        // The alignment tags made
        let table = g::gtk_text_buffer_get_tag_table((*t).buffer.ptr());
        let tags: [(&std::ffi::CStr, g::GtkJustification); 4] = [
            (c"align-left", g::GTK_JUSTIFY_LEFT),
            (c"align-center", g::GTK_JUSTIFY_CENTER),
            (c"align-right", g::GTK_JUSTIFY_RIGHT),
            (c"align-fill", g::GTK_JUSTIFY_FILL),
        ];
        for (name, just) in tags {
            let tag = g::gtk_text_tag_table_lookup(table, name.as_ptr());
            assert!(!tag.is_null());
            let mut got: g::GtkJustification = -1;
            glib::gobject_ffi::g_object_get(tag.cast(), c"justification".as_ptr(), &mut got as *mut _,
                                            std::ptr::null::<c_char>());
            assert_eq!(got, just);
        }
        // Emacs: Notepad's find bar closed, its bar, overwrite off, the status
        // event
        assert!(key(&w, gdk::GDK_KEY_f, gdk::GDK_CONTROL_MASK));
        assert!(visible((*st).np_find_bar.p()));
        events_clear();
        g::gtk_text_view_set_overwrite((*t).view.ptr().cast(), 1);
        editor_modes_apply_mode(app_static(w.app), &crate::support::editor::tab_rc(t), EDITOR_MODE_EMACS);
        assert_eq!((*t).mode.get(), EDITOR_MODE_EMACS);
        assert!(!visible((*st).np_box.p()));
        assert!(visible((*st).emacs_box.p()));
        assert_eq!(g::gtk_text_view_get_overwrite((*t).view.ptr().cast()), 0);
        assert!(!visible((*st).np_find_bar.p()));
        assert_eq!(events_now(), "[status]");
        assert_eq!(label((*st).emacs_ml_bufname.p()), "notes.txt");
        // Vim, without app: no event
        events_clear();
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_VIM);
        assert!(visible((*st).vim_box.p()));
        assert!(!visible((*st).emacs_box.p()));
        assert_eq!(label((*st).vim_sl_mode.p()), "NORMAL");
        assert_eq!(events_now(), "");
        // Org-mode: text mode off
        (*t).text_mode.set(true);
        editor_modes_apply_mode(app_static(w.app), &crate::support::editor::tab_rc(t), EDITOR_MODE_ORGMODE);
        assert!(!(*t).text_mode.get());
        assert!(visible((*st).emacs_box.p()));
        assert!(!visible((*st).vim_box.p()));
        // Back to Notepad
        g::gtk_text_view_set_overwrite((*t).view.ptr().cast(), 1);
        editor_modes_apply_mode(app_static(w.app), &crate::support::editor::tab_rc(t), EDITOR_MODE_NOTEPAD);
        assert!(visible((*st).np_box.p()));
        assert_eq!(g::gtk_text_view_get_overwrite((*t).view.ptr().cast()), 0);
        // NULL tab, NULL state: nothing
        // Freed: the state gone, twice is nothing
        editor_modes_free_tab(&crate::support::editor::tab_rc(t));
        assert!(mode_state(&crate::support::editor::tab_rc(t)).is_null());
        editor_modes_free_tab(&crate::support::editor::tab_rc(t));
        editor_modes_apply_mode(app_static(w.app), &crate::support::editor::tab_rc(t), EDITOR_MODE_VIM);
        assert_eq!((*t).mode.get(), EDITOR_MODE_NOTEPAD);
    }
    world_free(w);
}

fn align_text(w: &World, just: g::GtkJustification, width: c_int) {
    editor_mode_align_text(&crate::support::editor::tab_rc(w.tab), just, width);
}

fn align() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "  ab  \ncd\n\nef");
    // No width: the tag only, on the cursor's line
    cursor_at(&w, 3);
    align_text(&w, g::GTK_JUSTIFY_CENTER, 0);
    assert_text(&w, "  ab  \ncd\n\nef");
    assert_tag(&w, "align-center", "[0 6]");
    align_text(&w, g::GTK_JUSTIFY_RIGHT, -1);
    assert_tag(&w, "align-center", "");
    assert_tag(&w, "align-right", "[0 6]");
    // A width: centred / right / left by spaces, the text stripped
    align_text(&w, g::GTK_JUSTIFY_CENTER, 10);
    assert_text(&w, "    ab\ncd\n\nef");
    align_text(&w, g::GTK_JUSTIFY_RIGHT, 10);
    assert_text(&w, "        ab\ncd\n\nef");
    align_text(&w, g::GTK_JUSTIFY_LEFT, 10);
    assert_text(&w, "ab\ncd\n\nef");
    // Wider than the width: no padding
    align_text(&w, g::GTK_JUSTIFY_RIGHT, 1);
    assert_text(&w, "ab\ncd\n\nef");
    // Fill: the tag, the text kept
    align_text(&w, g::GTK_JUSTIFY_FILL, 10);
    assert_text(&w, "ab\ncd\n\nef");
    assert_tag(&w, "align-fill", "[0 2]");
    // A selection over lines (the empty one kept empty), to the end of its
    // last line
    select_range(&w, 0, 4);
    align_text(&w, g::GTK_JUSTIFY_RIGHT, 4);
    assert_text(&w, "  ab\n  cd\n\nef");
    // A selection from an empty line (as the C did: the empty line's end
    // is the next line's end, the two lines become one)
    select_range(&w, 10, 11);
    align_text(&w, g::GTK_JUSTIFY_CENTER, 6);
    assert_text(&w, "  ab\n  cd\n  ef");
    // A selection ending at a line start: to the end of that line
    select_range(&w, 0, 5);
    align_text(&w, g::GTK_JUSTIFY_LEFT, 6);
    assert_text(&w, "ab\ncd\n  ef");
    // An odd room: the half rounded down
    set_text(&w, "abc");
    cursor_at(&w, 0);
    align_text(&w, g::GTK_JUSTIFY_CENTER, 10);
    assert_text(&w, "   abc");
    align_text(&w, g::GTK_JUSTIFY_RIGHT, 10);
    assert_text(&w, "       abc");
    align_text(&w, g::GTK_JUSTIFY_RIGHT, 3); // just fits
    assert_text(&w, "abc");
    // An empty line stays empty
    set_text(&w, "ab\n");
    cursor_at(&w, 3);
    align_text(&w, g::GTK_JUSTIFY_CENTER, 10);
    assert_text(&w, "ab\n");
    assert_tag(&w, "align-center", "");
    world_free(w);
}

fn format_paragraph(w: &World, width: c_int) {
    editor_mode_format_paragraph(&crate::support::editor::tab_rc(w.tab), width);
}

fn fill() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "intro\n\naaaa bbbb cccc\ndddd   eeee ffff gggg\n\nlast one");
    // The paragraph from the cursor at its start, filled at 21 columns; as
    // the C did, the line break ending it goes too (the blank line after it
    // with it)
    cursor_at(&w, 7);
    format_paragraph(&w, 21);
    assert_text(&w, "intro\n\naaaa bbbb cccc dddd\neeee ffff gggg\nlast one");
    // 20 or less: 72
    cursor_at(&w, 7);
    format_paragraph(&w, 20);
    assert_text(&w, "intro\n\naaaa bbbb cccc dddd eeee ffff gggg last one");
    // The cursor inside the paragraph's first line: as the C did, the search
    // starts a line up, here the paragraph before
    set_text(&w, "intro\n\naaaa bbbb\ncccc");
    cursor_at(&w, 10);
    format_paragraph(&w, 30);
    assert_text(&w, "intro\naaaa bbbb\ncccc");
    // A selection: those words only
    set_text(&w, "a  b\nc d");
    select_range(&w, 0, 6);
    format_paragraph(&w, 25);
    assert_text(&w, "a b c d");
    // The last paragraph, a word longer than the width
    set_text(&w, "x\n\nabcdefghijklmnopqrstuvwxyz0123 b");
    cursor_at(&w, 3);
    format_paragraph(&w, 21);
    assert_text(&w, "x\n\nabcdefghijklmnopqrstuvwxyz0123\nb");
    // A line of the width exactly stays one
    set_text(&w, "aaaa bbbb cccc dddd e\tf");
    cursor_at(&w, 0);
    format_paragraph(&w, 21);
    assert_text(&w, "aaaa bbbb cccc dddd e\nf");
    world_free(w);
}

fn change_case(w: &World, mode: c_int) {
    editor_mode_change_case(&crate::support::editor::tab_rc(w.tab), mode);
}

fn indent(w: &World, unindent: bool) {
    editor_mode_indent_selection(&crate::support::editor::tab_rc(w.tab), unindent as c_int);
}

fn case_indent() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "héllo wörld\nsecond line");
    // No selection: to the end of the word
    cursor_at(&w, 0);
    change_case(&w, CASE_UPPER);
    assert_text(&w, "HÉLLO wörld\nsecond line");
    cursor_at(&w, 2);
    change_case(&w, CASE_LOWER);
    assert_text(&w, "HÉllo wörld\nsecond line");
    // A selection
    select_range(&w, 0, 11);
    change_case(&w, CASE_TOGGLE);
    assert_text(&w, "héLLO WÖRLD\nsecond line");
    select_range(&w, 0, 23);
    change_case(&w, CASE_CAPITALIZE);
    assert_text(&w, "Héllo Wörld\nSecond Line");
    // Nothing to change: at the end
    cursor_at(&w, 23);
    change_case(&w, CASE_UPPER);
    assert_text(&w, "Héllo Wörld\nSecond Line");
    // Indent the cursor's line, then the selected lines; unindent by up to
    // four spaces or one tab
    cursor_at(&w, 13);
    indent(&w, false);
    assert_text(&w, "Héllo Wörld\n    Second Line");
    select_range(&w, 20, 2);
    indent(&w, false);
    assert_text(&w, "    Héllo Wörld\n        Second Line");
    set_text(&w, "      six\n\ttab\n  two\nnone\n\t\tx");
    select_range(&w, 0, 30);
    indent(&w, true);
    assert_text(&w, "  six\ntab\ntwo\nnone\n\tx");
    world_free(w);
}

fn find_replace() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "foo bar foo\nFoo baz foo");
    // Forward from the cursor, the match selected; again from its end
    cursor_at(&w, 1);
    assert!(find(&w, Some("foo"), true, false));
    assert_selection(&w, "8-11");
    assert!(find(&w, Some("foo"), true, false));
    assert_selection(&w, "20-23"); // case matters
    assert!(!find(&w, Some("foo"), true, false));
    assert_selection(&w, "20-23");
    assert!(find(&w, Some("foo"), true, true)); // wrapped
    assert_selection(&w, "0-3");
    // Backward from the selection's start
    assert!(!find(&w, Some("foo"), false, false));
    assert!(find(&w, Some("foo"), false, true));
    assert_selection(&w, "20-23");
    assert!(find(&w, Some("foo"), false, false));
    assert_selection(&w, "8-11");
    cursor_at(&w, 9);
    assert!(find(&w, Some("o"), false, false));
    assert_selection(&w, "2-3");
    // Wrapping stops at the cursor: a match across it is not found
    set_text(&w, "xx foo");
    cursor_at(&w, 4);
    assert!(!find(&w, Some("foo"), true, true));
    cursor_at(&w, 4);
    assert!(!find(&w, Some("foo"), false, true));
    set_text(&w, "foo bar foo\nFoo baz foo");
    // The match scrolled to
    let mut lines = String::new();
    for i in 0..300 {
        lines.push_str(&format!("line {i}\n"));
    }
    lines.push_str("target");
    set_text(&w, &lines);
    cursor_at(&w, 0);
    wait_ms(50);
    // SAFETY: the world's view
    let v = unsafe { g::gtk_scrollable_get_vadjustment((*w.tab).view.ptr().cast()) };
    // SAFETY: an adjustment
    assert_eq!(unsafe { g::gtk_adjustment_get_value(v) }, 0.0);
    assert!(find(&w, Some("target"), true, false));
    wait_ms(100);
    // SAFETY: an adjustment
    assert!(unsafe { g::gtk_adjustment_get_value(v) } > 0.0);
    set_text(&w, "foo bar foo\nFoo baz foo");
    // Not found, empty, NULL
    assert!(!find(&w, Some("zzz"), true, true));
    assert!(!find(&w, Some(""), true, true));
    assert!(!find(&w, None, true, true));
    // SAFETY: NULL tab
    // Replace one: the selected match, then the next one selected
    select_range(&w, 8, 11);
    assert_eq!(replace(&w, "foo", Some("X"), false), 1);
    assert_text(&w, "foo bar X\nFoo baz foo");
    assert_selection(&w, "18-21");
    // A selection that is not the query: the next match
    select_range(&w, 0, 2);
    assert_eq!(replace(&w, "foo", Some("Y"), false), 1);
    assert_text(&w, "foo bar X\nFoo baz Y");
    assert_selection(&w, "0-3"); // the next (wrapped)
    assert_eq!(replace(&w, "nope", Some("Y"), false), 0);
    // All, NULL replacement as empty; the replacement holding the query
    assert_eq!(replace(&w, "o", Some("oo"), true), 4);
    assert_text(&w, "foooo bar X\nFoooo baz Y");
    assert_eq!(replace(&w, "oo", None, true), 4);
    assert_text(&w, "f bar X\nF baz Y");
    // One undo step
    // SAFETY: the world's buffer
    unsafe { g::gtk_text_buffer_undo(buf(&w)) };
    assert_text(&w, "foooo bar X\nFoooo baz Y");
    // The text ending with the query
    set_text(&w, "ab");
    assert_eq!(replace(&w, "b", Some(""), true), 1);
    assert_text(&w, "a");
    assert_eq!(replace(&w, "", Some("x"), true), 0);
    // SAFETY: NULL tab
    world_free(w);
}

fn goto(w: &World, line: c_int) {
    editor_mode_goto_line(&crate::support::editor::tab_rc(w.tab), line);
}

fn goto_wrap() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "one\ntwo\nthree");
    let st = st_of(&w);
    // SAFETY: the world's tab, state and view
    unsafe {
        goto(&w, 2);
        assert_selection(&w, "4-4");
        assert!(label_is_set((*st).np_info_label.p()));
        goto(&w, 99);
        assert_selection(&w, "8-8");
        goto(&w, -3);
        assert_selection(&w, "0-0");
        goto(&w, 3);
        goto(&w, 0);
        assert_selection(&w, "0-0");
        // The bars refreshed even with the cursor already there
        set_label((*st).np_info_label.p(), "-");
        goto(&w, 1);
        assert_ne!(label((*st).np_info_label.p()), "-");
        // Wrap
        let t = w.tab;
        assert_eq!(editor_mode_get_wrap(&crate::support::editor::tab_rc(t)), 0);
        assert_ne!(editor_mode_toggle_wrap(&crate::support::editor::tab_rc(t)), 0);
        assert_eq!(g::gtk_text_view_get_wrap_mode((*t).view.ptr().cast()), g::GTK_WRAP_WORD_CHAR);
        assert_ne!(editor_mode_get_wrap(&crate::support::editor::tab_rc(t)), 0);
        g::gtk_text_view_set_wrap_mode((*t).view.ptr().cast(), g::GTK_WRAP_CHAR);
        assert_ne!(editor_mode_get_wrap(&crate::support::editor::tab_rc(t)), 0);
        assert_eq!(editor_mode_toggle_wrap(&crate::support::editor::tab_rc(t)), 0);
        assert_eq!(g::gtk_text_view_get_wrap_mode((*t).view.ptr().cast()), g::GTK_WRAP_NONE);
    }
    world_free(w);
}

fn save_as_case() {
    if no_display() {
        return;
    }
    let w = world_new("doc.txt", EDITOR_MODE_EMACS, "body");
    let t = w.tab;
    let st = st_of(&w);
    let d = |p: &[&str]| -> String {
        let mut b = w.dir.clone();
        for x in p {
            b.push(x);
        }
        b.to_string_lossy().into_owned()
    };
    // SAFETY: the world's app, tab, state and widgets
    unsafe {
        g::gtk_text_buffer_set_modified((*t).buffer.ptr(), 1);
        // Relative without a path: as the C did, by the base folder taken as a
        // file (in its parent folder)
        (*w.app).base_dir.set(lookin::glib::take(gstr(&d(&["base"]))).as_deref());
        assert!(save_as(w.app, t, Some("a.txt")));
        let a = d(&["a.txt"]);
        assert_eq!(file_text(&a).as_deref(), Some("body"));
        assert_eq!(crate::support::text(&(*t).path).as_deref(), Some(a.as_str()));
        assert_eq!(crate::support::text(&(*t).name).as_deref(), Some("a.txt"));
        assert_eq!(g::gtk_text_buffer_get_modified((*t).buffer.ptr()), 0);
        assert_eq!(tab_title(&w), "a.txt");
        assert_eq!(events_now(), "[files][status]");
        let wrote = format!("Wrote {a}");
        assert_eq!(label((*st).emacs_mb_echo.p()), wrote);
        // Relative to the file's folder
        let sub = d(&["sub"]);
        std::fs::create_dir(&sub).expect("made");
        let abs = d(&["sub", "b.txt"]);
        assert!(save_as(w.app, t, Some(&abs))); // absolute
        assert_eq!(crate::support::text(&(*t).path).as_deref(), Some(abs.as_str()));
        assert!(save_as(w.app, t, Some("c.txt"))); // relative
        let c = d(&["sub", "c.txt"]);
        assert_eq!(crate::support::text(&(*t).path).as_deref(), Some(c.as_str()));
        assert_eq!(file_text(&c).as_deref(), Some("body"));
        // A missing folder: FALSE, the message, the tab unchanged
        events_clear();
        let missing = d(&["no", "x.txt"]);
        g::gtk_text_buffer_set_modified((*t).buffer.ptr(), 1);
        assert!(!save_as(w.app, t, Some(&missing)));
        assert_eq!(crate::support::text(&(*t).path).as_deref(), Some(c.as_str()));
        assert_ne!(g::gtk_text_buffer_get_modified((*t).buffer.ptr()), 0);
        assert!(label((*st).emacs_mb_echo.p()).starts_with("Cannot save to "));
        assert_eq!(events_now(), "");
        // Vim: its message, written as Vim says
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_VIM);
        assert!(!save_as(w.app, t, Some(&missing)));
        assert!(label((*st).vim_cl_echo.p()).starts_with("Cannot save to "));
        let dd = d(&["sub", "d.txt"]);
        assert!(save_as(w.app, t, Some(&dd)));
        assert_eq!(label((*st).vim_cl_echo.p()), "\"d.txt\" 1L, 4B written"); // (the buffer's count)
        assert_eq!(file_text(&dd).as_deref(), Some("body\n")); // fixeol
        // Empty, NULL: FALSE
        assert!(!save_as(w.app, t, Some("")));
        assert!(!save_as(w.app, t, None));
        assert_eq!(crate::support::text(&(*t).path).as_deref(), Some(dd.as_str()));
    }
    world_free(w);
}

fn file_text_case() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "x\ny");
    let t = w.tab;
    // SAFETY: the world's app, tab and buffer; tabs on the stack listed
    // and removed before they go
    unsafe {
        assert_eq!(file_text_of(t).as_deref(), Some("x\ny"));
        (*t).final_break.set(Some(c"\r\n"));
        assert_eq!(file_text_of(t).as_deref(), Some("x\ny\r\n"));
        // Vim's fixeol: a break of the line ending, for every view
        let other = EditorTab::new_tab();
        other.buffer.set_ptr((*t).buffer.ptr());
        let stranger = EditorTab::new_tab();
        stranger.buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        let po: *mut EditorTab = EditorTab::as_raw(&other);
        let ps: *mut EditorTab = EditorTab::as_raw(&stranger);
        crate::support::editor::list_push(&(*w.app).editors, po);
        crate::support::editor::list_push(&(*w.app).editors, ps);
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_VIM);
        (*t).final_break.set(Some(c""));
        (*t).line_ending.set(Some(c"Windows (CRLF)"));
        assert_eq!(file_text_of(t).as_deref(), Some("x\ny\r\n"));
        assert_eq!((*t).final_break.get().map(|c| c.to_str().unwrap()), Some("\r\n"));
        assert_eq!((*po).final_break.get().map(|c| c.to_str().unwrap()), Some("\r\n"));
        assert!((*ps).final_break.get().is_none());
        // An empty text: no break added
        (*t).final_break.set(None);
        set_text(&w, "");
        assert_eq!(file_text_of(t).as_deref(), Some(""));
        assert!((*t).final_break.get().is_none());
        crate::support::editor::list_remove(&(*w.app).editors, po);
        crate::support::editor::list_remove(&(*w.app).editors, null_mut());
        crate::support::editor::list_remove(&(*w.app).editors, ps);
        glib::gobject_ffi::g_object_unref((*ps).buffer.ptr().cast());
    }
    world_free(w);
}

fn status() {
    if no_display() {
        return;
    }
    let w = world_new("notes.txt", EDITOR_MODE_NOTEPAD, "one\ntwo\nthree");
    let t = w.tab;
    let st = st_of(&w);
    // SAFETY: the world's app, tab, state and widgets
    unsafe {
        (*t).line_ending.set(Some(c"Windows (CRLF)"));
        cursor_at(&w, 5);
        editor_modes_update_status(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).np_file_label.p()), "notes.txt");
        assert!(label((*st).np_info_label.p()).contains("Ln 2, Col 2"));
        assert!(label((*st).np_info_label.p()).contains("Windows (CRLF)"));
        assert_eq!(label((*st).emacs_ml_linecol.p()), "L2 C2");
        assert_eq!(label((*st).emacs_ml_bufname.p()), "notes.txt");
        assert_eq!(label((*st).emacs_ml_status.p()), "-U\\--- "); // \\ : DOS
        assert!(label((*st).vim_sl_info.p()).contains("dos"));
        // Modified: each bar says so
        g::gtk_text_buffer_set_modified((*t).buffer.ptr(), 1);
        assert_eq!(label((*st).emacs_ml_status.p()), "-U\\**- ");
        assert!(label((*st).vim_sl_file.p()).contains("[+]"));
        // The labels follow the cursor and edits
        cursor_at(&w, 0);
        assert_eq!(label((*st).emacs_ml_linecol.p()), "L1 C1");
        // Refresh: every tab; NULL
        set_label((*st).emacs_ml_linecol.p(), "-");
        editor_modes_refresh_bars(app_static(w.app));
        assert_eq!(label((*st).emacs_ml_linecol.p()), "L1 C1");
        set_label((*st).emacs_ml_linecol.p(), "-");
        editor_modes_refresh_git(app_static(w.app)); // the Git facts forgotten, the bars refreshed
        assert_eq!(label((*st).emacs_ml_linecol.p()), "L1 C1");
        // Emacs' position: Top on the first line of more than 100, Bot on the
        // last, All between
        assert_eq!(label((*st).emacs_ml_pos.p()), "All (33%)");
        set_text(&w, &"x\n".repeat(150));
        cursor_at(&w, 0);
        assert_eq!(label((*st).emacs_ml_pos.p()), "Top (0%)");
        cursor_at(&w, 300);
        assert_eq!(label((*st).emacs_ml_pos.p()), "Bot (100%)");
        set_text(&w, "one\ntwo\nthree");
        // A diagnostic shown, none on the line now: cleared ("Ready" in
        // Notepad), unless a prompt, a prefix, a chord or a sticky message
        // holds the place
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_NOTEPAD);
        (*st).diag_shown = 1;
        (*st).np_chord_k = 1;
        set_label((*st).np_status_label.p(), "chord");
        editor_modes_update_status(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).np_status_label.p()), "chord");
        (*st).np_chord_k = 0;
        editor_modes_update_status(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).np_status_label.p()), "Ready");
        assert_eq!((*st).diag_shown, 0);
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_EMACS);
        (*st).diag_shown = 1;
        (*st).emacs_mini_mode = EMACS_MINI_GOTO_LINE;
        set_label((*st).emacs_mb_echo.p(), "held");
        editor_modes_update_status(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).emacs_mb_echo.p()), "held");
        (*st).emacs_mini_mode = EMACS_MINI_NONE;
        (*st).org_prefix = ORG_PREFIX_C_C;
        editor_modes_update_status(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).emacs_mb_echo.p()), "held");
        (*st).org_prefix = ORG_PREFIX_NONE;
        (*st).emacs_prefix = EMACS_PREFIX_CTRL_X;
        editor_modes_update_status(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).emacs_mb_echo.p()), "held");
        (*st).emacs_prefix = EMACS_PREFIX_NONE;
        editor_modes_update_status(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).emacs_mb_echo.p()), "");
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_VIM);
        (*st).diag_shown = 1;
        set_label((*st).vim_cl_echo.p(), "held");
        (*st).vim_echo_sticky = 1;
        editor_modes_update_status(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).vim_cl_echo.p()), "held");
        (*st).vim_echo_sticky = 0;
        (*st).vim_ctrl_w = 1;
        editor_modes_update_status(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).vim_cl_echo.p()), "held");
        (*st).vim_ctrl_w = 0;
        editor_modes_update_status(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).vim_cl_echo.p()), "");
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_EMACS);
        // No name: the facts kept until Git's refresh forgets them (an empty
        // path then, never *scratch* nor [No Name]); Vim's info: the word, the
        // type, the line ending
        let name = (*t).name.take();
        editor_modes_update_status(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).emacs_ml_bufname.p()), "notes.txt"); // the facts kept
        editor_modes_refresh_git(app_static(w.app)); // forgotten, read again
        assert_eq!(label((*st).emacs_ml_bufname.p()), ""); // (an empty path, never *scratch*)
        assert_eq!(label((*st).vim_sl_file.p()), " [+]"); // (never [No Name])
        (*t).name.set(lookin::glib::take(gstr("a.py")).as_deref());
        editor_modes_refresh_git(app_static(w.app));
        assert_eq!(label((*st).vim_sl_info.p()), "three  py  utf-8[dos]"); // word, type, line ending
        (*t).name.set(name.as_deref());
        #[cfg(have_gsv)]
        {
            extern "C" {
                fn gtk_source_buffer_get_language(buffer: *mut c_void) -> *mut c_void;
                fn gtk_source_language_get_id(language: *mut c_void) -> *const c_char;
            }
            // The highlighting by the path's name, not the tab's; Python's "python3"
            // shown "python"
            let real = (*t).path.get();
            (*t).path.set(lookin::glib::take(gstr(&w.dir.join("a.py").to_string_lossy())).as_deref());
            editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_VIM);
            let lang = gtk_source_buffer_get_language((*t).buffer.ptr().cast());
            assert!(!lang.is_null());
            assert_eq!(borrowed(gtk_source_language_get_id(lang)), Some("python3"));
            editor_modes_refresh_git(app_static(w.app));
            assert!(label((*st).vim_sl_info.p()).contains("  python  "));
            (*t).path.clear();
            (*t).path.set(real.as_deref());
            editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_EMACS);
            editor_modes_refresh_git(app_static(w.app));
        }
        // Vim's Visual mode, either way: the column of Vim's cursor
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_VIM);
        cursor_at(&w, 0);
        key(&w, gdk::GDK_KEY_v, 0);
        key(&w, gdk::GDK_KEY_l, 0);
        assert_eq!(label((*st).vim_sl_mode.p()), "VISUAL");
        assert!(label((*st).vim_sl_ruler.p()).ends_with(":  2"));
        key(&w, gdk::GDK_KEY_Escape, 0);
        cursor_at(&w, 2);
        key(&w, gdk::GDK_KEY_v, 0);
        key(&w, gdk::GDK_KEY_h, 0);
        assert!(label((*st).vim_sl_ruler.p()).ends_with(":  2"));
        // A passive view: the cursor it keeps
        key(&w, gdk::GDK_KEY_Escape, 0);
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_EMACS);
        let mut at = iter();
        g::gtk_text_buffer_get_iter_at_offset((*t).buffer.ptr(), &mut at, 9);
        (*t).view_insert.set_ptr(g::gtk_text_buffer_create_mark((*t).buffer.ptr(), null_mut(), &at, 0));
        (*t).view_passive.set(true);
        cursor_at(&w, 0);
        assert_eq!(label((*st).emacs_ml_linecol.p()), "L3 C2");
        (*t).view_passive.set(false);
        editor_modes_update_status(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).emacs_ml_linecol.p()), "L1 C1");
    }
    world_free(w);
}

fn page(w: &World) -> c_int {
    // SAFETY: the world's notebook
    unsafe { g::gtk_notebook_get_current_page(w.nb.cast()) }
}

fn keys() {
    if no_display() {
        return;
    }
    let w = world_new("notes.txt", EDITOR_MODE_EMACS, "one two");
    let t = w.tab;
    let st = st_of(&w);
    let ctrl = gdk::GDK_CONTROL_MASK;
    // SAFETY: the world's app, tab, state and widgets
    unsafe {
        // C-u: the argument, kept by modifiers, cleared by a command
        assert!(key(&w, gdk::GDK_KEY_u, ctrl));
        assert_ne!((*st).emacs_universal_arg, 0);
        assert_eq!(label((*st).emacs_mb_echo.p()), "C-u-");
        key(&w, gdk::GDK_KEY_Shift_L, gdk::GDK_SHIFT_MASK);
        assert_ne!((*st).emacs_universal_arg, 0);
        key(&w, gdk::GDK_KEY_f, ctrl);
        assert_eq!((*st).emacs_universal_arg, 0);
        // C-M-u is not C-u
        key(&w, gdk::GDK_KEY_u, ctrl | gdk::GDK_ALT_MASK);
        assert_eq!((*st).emacs_universal_arg, 0);
        // Under a prefix, C-u belongs to it
        assert!(key(&w, gdk::GDK_KEY_x, ctrl));
        assert_ne!((*st).emacs_prefix, EMACS_PREFIX_NONE);
        key(&w, gdk::GDK_KEY_u, ctrl);
        assert_eq!((*st).emacs_universal_arg, 0);
        (*st).emacs_prefix = EMACS_PREFIX_NONE;
        (*st).org_prefix = ORG_PREFIX_C_C; // an Org prefix: neither
        key(&w, gdk::GDK_KEY_u, ctrl);
        assert_eq!((*st).emacs_universal_arg, 0);
        (*st).org_prefix = ORG_PREFIX_NONE;
        // C-SPC C-SPC and C-@ C-@ (the mark toggled when pressed in a row)
        key(&w, gdk::GDK_KEY_g, ctrl);
        key(&w, gdk::GDK_KEY_space, ctrl);
        key(&w, gdk::GDK_KEY_space, ctrl);
        let twice = label((*st).emacs_mb_echo.p());
        key(&w, gdk::GDK_KEY_g, ctrl);
        key(&w, gdk::GDK_KEY_at, ctrl);
        key(&w, gdk::GDK_KEY_at, ctrl);
        assert_eq!(label((*st).emacs_mb_echo.p()), twice);
        key(&w, gdk::GDK_KEY_g, ctrl);
        key(&w, gdk::GDK_KEY_at, ctrl);
        assert_ne!(label((*st).emacs_mb_echo.p()), twice);
        // The C-l cycle restarts on another key, not on a modifier
        (*st).emacs_recenter_step = 2;
        key(&w, gdk::GDK_KEY_Control_L, ctrl);
        assert_eq!((*st).emacs_recenter_step, 2);
        key(&w, gdk::GDK_KEY_Caps_Lock, 0);
        key(&w, gdk::GDK_KEY_ISO_Level3_Shift, 0);
        assert_eq!((*st).emacs_recenter_step, 2);
        key(&w, gdk::GDK_KEY_l, 0); // l alone: another key
        assert_eq!((*st).emacs_recenter_step, 0);
        (*st).emacs_recenter_step = 2;
        key(&w, gdk::GDK_KEY_b, ctrl);
        assert_eq!((*st).emacs_recenter_step, 0);
        (*st).emacs_last_set_mark = 1;
        key(&w, gdk::GDK_KEY_Alt_L, gdk::GDK_ALT_MASK);
        assert_ne!((*st).emacs_last_set_mark, 0);
        key(&w, gdk::GDK_KEY_b, ctrl);
        assert_eq!((*st).emacs_last_set_mark, 0);
        // Vim: C-u is not the argument
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_VIM);
        key(&w, gdk::GDK_KEY_u, ctrl);
        assert_eq!((*st).emacs_universal_arg, 0);
        // The tab keys: Notepad / Vim Ctrl+PgDn steps the notebook
        assert_eq!(page(&w), 1);
        assert!(key(&w, gdk::GDK_KEY_Page_Down, ctrl));
        assert_eq!(page(&w), 2);
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_NOTEPAD);
        assert!(key(&w, gdk::GDK_KEY_Page_Up, ctrl));
        assert_eq!(page(&w), 1);
        assert!(key(&w, gdk::GDK_KEY_Tab, ctrl));
        assert_eq!(page(&w), 2);
        // Emacs: not those
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_EMACS);
        key(&w, gdk::GDK_KEY_Page_Down, ctrl);
        assert_eq!(page(&w), 2);
        // Ctrl+Q never; no state, no tab
        assert!(!key(&w, gdk::GDK_KEY_q, ctrl));
        // step_tab: the notebook holding the page; the tab's nb; none
        g::gtk_notebook_set_current_page(w.nb.cast(), 1);
        editor_modes_step_tab(&crate::support::editor::tab_rc(t), -1);
        assert_eq!(page(&w), 0);
        (*t).nb.clear(); // the notebook holding the page, whatever tab->nb says
        editor_modes_step_tab(&crate::support::editor::tab_rc(t), -1); // around
        assert_eq!(page(&w), 2);
        (*t).nb.set_ptr(w.nb);
        let loose: *mut GtkWidget = glib::gobject_ffi::g_object_ref_sink(g::gtk_label_new(c"loose".as_ptr()).cast()).cast();
        let container = (*t).container.ptr();
        (*t).container.set_ptr(loose);
        editor_modes_step_tab(&crate::support::editor::tab_rc(t), 1);
        assert_eq!(page(&w), 0);
        (*t).nb.clear();
        editor_modes_step_tab(&crate::support::editor::tab_rc(t), 1);
        assert_eq!(page(&w), 0);
        (*t).container.clear();
        editor_modes_step_tab(&crate::support::editor::tab_rc(t), 1);
        (*t).container.set_ptr(container);
        (*t).nb.set_ptr(w.nb);
        glib::gobject_ffi::g_object_unref(loose.cast());
        g::gtk_notebook_set_current_page(w.nb.cast(), 1);
        // Without a state
        let saved = mode_state_take(&*t).expect("a state");
        assert!(!key(&w, gdk::GDK_KEY_u, ctrl));
        mode_state_put(&*t, saved);
    }
    world_free(w);
}

/// The keys of the modules attached go first: LaTeX's (by the path), the
/// folds'
fn attached_keys() {
    if no_display() {
        return;
    }
    let w = world_new("a.tex", EDITOR_MODE_NOTEPAD, "");
    // SAFETY: the world's app and tab
    unsafe {
        (*w.tab).path.set(lookin::glib::take(gstr(&w.dir.join("a.tex").to_string_lossy())).as_deref());
        assert!(key(&w, gdk::GDK_KEY_b, gdk::GDK_CONTROL_MASK));
        assert_text(&w, "\\textbf{}");
    }
    world_free(w);
    let w = world_new("main.c", EDITOR_MODE_NOTEPAD, "x");
    // SAFETY: the world's app, tab and state
    unsafe {
        (*w.tab).path.set(lookin::glib::take(gstr(&w.dir.join("main.c").to_string_lossy())).as_deref());
        editor_fold_attach(app_static(w.app), &crate::support::editor::tab_rc(w.tab));
        assert!(key(&w, gdk::GDK_KEY_bracketright, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK));
        assert_eq!(label((*st_of(&w)).np_status_label.p()), "No fold here");
        editor_fold_release(&crate::support::editor::tab_rc(w.tab));
    }
    world_free(w);
}

fn claims(w: &World, keyval: i32, state: gdk::GdkModifierType) -> bool {
    editor_modes_claims_key(app_static(w.app), keyval as c_uint, state) != 0
}

fn claims_cancel() {
    if no_display() {
        return;
    }
    let w = world_new("todo.org", EDITOR_MODE_ORGMODE, "* A\nx");
    let t = w.tab;
    let st = st_of(&w);
    let alt = gdk::GDK_ALT_MASK;
    // SAFETY: the world's app, tab, state and widgets
    unsafe {
        // Claimed: Org's M-Right, with the focus in the view
        (*w.app).set_last_focused(Some(&crate::support::editor::tab_rc(t)));
        g::gtk_widget_grab_focus((*t).view.ptr());
        wait_ms(20);
        assert!(claims(&w, gdk::GDK_KEY_Right, alt));
        assert!(!claims(&w, gdk::GDK_KEY_a, 0));
        // Focus elsewhere, no tab, no window, no app, no state
        g::gtk_root_set_focus(w.win.cast(), null_mut());
        assert!(!claims(&w, gdk::GDK_KEY_Right, alt));
        g::gtk_widget_grab_focus((*t).view.ptr());
        (*w.app).set_last_focused(None);
        assert!(!claims(&w, gdk::GDK_KEY_Right, alt));
        (*w.app).set_last_focused(Some(&crate::support::editor::tab_rc(t)));
        let taken = mode_state_take(&*t).expect("a state");
        assert!(!claims(&w, gdk::GDK_KEY_Right, alt));
        mode_state_put(&*t, taken);
        (*w.app).window.clear();
        assert!(!claims(&w, gdk::GDK_KEY_Right, alt));
        (*w.app).window.set_ptr(w.win.cast());
        // Vim's keys (Ctrl+R: redo): claimed in Vim only
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_VIM);
        assert!(claims(&w, gdk::GDK_KEY_r, gdk::GDK_CONTROL_MASK));
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_NOTEPAD);
        assert!(!claims(&w, gdk::GDK_KEY_r, gdk::GDK_CONTROL_MASK));
        // Cancel: the prefixes and C-u gone, the message cleared
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_EMACS);
        (*st).emacs_prefix = EMACS_PREFIX_CTRL_X;
        (*st).org_prefix = ORG_PREFIX_C_C;
        (*st).emacs_universal_arg = 1;
        set_label((*st).emacs_mb_echo.p(), "C-x-");
        editor_modes_cancel_pending(&crate::support::editor::tab_rc(t));
        assert_eq!((*st).emacs_prefix, EMACS_PREFIX_NONE);
        assert_eq!((*st).org_prefix, ORG_PREFIX_NONE);
        assert_eq!((*st).emacs_universal_arg, 0);
        assert_eq!(label((*st).emacs_mb_echo.p()), "");
        // Nothing pending: the message stays
        set_label((*st).emacs_mb_echo.p(), "kept");
        editor_modes_cancel_pending(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).emacs_mb_echo.p()), "kept");
        (*st).emacs_universal_arg = 1;
        editor_modes_cancel_pending(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).emacs_mb_echo.p()), "");
        (*st).org_prefix = ORG_PREFIX_C_C;
        set_label((*st).emacs_mb_echo.p(), "C-c-");
        editor_modes_cancel_pending(&crate::support::editor::tab_rc(t));
        assert_eq!(label((*st).emacs_mb_echo.p()), "");
        // Vim: its pending keys cancelled (its command line cleared)
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_VIM);
        key(&w, gdk::GDK_KEY_d, 0);
        (*st).emacs_universal_arg = 1;
        set_label((*st).vim_cl_echo.p(), "x");
        editor_modes_cancel_pending(&crate::support::editor::tab_rc(t));
        assert_eq!((*st).emacs_universal_arg, 0);
        assert_eq!(label((*st).vim_cl_echo.p()), "");
    }
    world_free(w);
}

fn message(t: *mut EditorTab, msg: Option<&str>) {
    let c = msg.map(cstr);
    // SAFETY: NULL or a tab, a string or NULL
    unsafe { editor_mode_message(&crate::support::editor::tab_rc(t), c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr())) };
}

fn message_label() {
    if no_display() {
        return;
    }
    let w = world_new("notes.txt", EDITOR_MODE_NOTEPAD, "x");
    let t = w.tab;
    let st = st_of(&w);
    // SAFETY: the world's tab, state and widgets
    unsafe {
        // Each mode its own place, the diagnostic flag cleared
        (*st).diag_shown = 1;
        g::gtk_widget_add_css_class((*st).np_status_label.p(), c"editor-diag-error".as_ptr());
        message(t, Some("np"));
        assert_eq!(label((*st).np_status_label.p()), "np");
        assert_eq!((*st).diag_shown, 0);
        assert_eq!(g::gtk_widget_has_css_class((*st).np_status_label.p(), c"editor-diag-error".as_ptr()), 0);
        message(t, None);
        assert_eq!(label((*st).np_status_label.p()), "");
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_EMACS);
        message(t, Some("em"));
        assert_eq!(label((*st).emacs_mb_echo.p()), "em");
        assert_eq!(label((*st).np_status_label.p()), "");
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_ORGMODE);
        message(t, Some("org"));
        assert_eq!(label((*st).emacs_mb_echo.p()), "org");
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_VIM);
        (*st).diag_shown = 1;
        message(t, Some("vi"));
        assert_eq!(label((*st).vim_cl_echo.p()), "vi");
        assert_eq!((*st).diag_shown, 0);
        // The tab label: the name, a dot when modified (not for a buffer), the
        // icon
        editor_tab_label_update(&crate::support::editor::tab_rc(t));
        assert_eq!(tab_title(&w), "notes.txt");
        assert_ne!(g::gtk_image_get_storage_type(g::gtk_widget_get_first_child((*t).tab_label.ptr()).cast()),
                   g::GTK_IMAGE_EMPTY);
        g::gtk_text_buffer_set_modified((*t).buffer.ptr(), 1);
        editor_tab_label_update(&crate::support::editor::tab_rc(t));
        assert_eq!(tab_title(&w), "notes.txt  \u{2022}");
        (*t).is_buffer.set(true);
        editor_tab_label_update(&crate::support::editor::tab_rc(t));
        assert_eq!(tab_title(&w), "notes.txt");
    }
    world_free(w);
}

fn bars() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started; widgets owned here
    unsafe {
        let l = g::gtk_label_new(c"text".as_ptr());
        editor_bar_label_shrinkable(l, gtk4::pango::ffi::PANGO_ELLIPSIZE_MIDDLE);
        assert_eq!(g::gtk_label_get_ellipsize(l.cast()), gtk4::pango::ffi::PANGO_ELLIPSIZE_MIDDLE);
        // The clip takes the child's hexpand, never the pointer
        g::gtk_widget_set_hexpand(l, 1);
        let clip: *mut GtkWidget = glib::gobject_ffi::g_object_ref_sink(editor_bar_clip(l).cast()).cast();
        assert_eq!(g::gtk_widget_get_can_target(clip), 0);
        assert!(glib::gobject_ffi::g_type_check_instance_is_a(clip.cast(), g::gtk_scrolled_window_get_type()) != 0);
        assert!(g::gtk_widget_get_parent(l) == g::gtk_scrolled_window_get_child(clip.cast())); // (in a viewport)
        let (mut h, mut v): (g::GtkPolicyType, g::GtkPolicyType) = (0, 0);
        g::gtk_scrolled_window_get_policy(clip.cast(), &mut h, &mut v);
        assert_eq!(h, g::GTK_POLICY_EXTERNAL);
        assert_eq!(v, g::GTK_POLICY_NEVER);
        assert_ne!(g::gtk_widget_get_hexpand(clip), 0);
        assert_ne!(g::gtk_scrolled_window_get_propagate_natural_height(clip.cast()), 0);
        glib::gobject_ffi::g_object_unref(clip.cast());
        let l2 = g::gtk_label_new(c"x".as_ptr());
        let clip: *mut GtkWidget = glib::gobject_ffi::g_object_ref_sink(editor_bar_clip(l2).cast()).cast();
        assert_eq!(g::gtk_widget_get_hexpand(clip), 0);
        glib::gobject_ffi::g_object_unref(clip.cast());
        // The CSS loaded once (twice is nothing)
        editor_modes_load_css();
        editor_modes_load_css();
    }
}

fn set_mtime(f: *mut gtk4::gio::ffi::GFile, info: *mut gtk4::gio::ffi::GFileInfo, at: *mut glib::ffi::GDateTime) {
    // SAFETY: a file, an info, a date
    unsafe {
        gtk4::gio::ffi::g_file_info_set_modification_date_time(info, at);
        gtk4::gio::ffi::g_file_set_attributes_from_info(f, info, gtk4::gio::ffi::G_FILE_QUERY_INFO_NONE, null_mut(),
                                                        null_mut());
    }
}

fn watch_hooks() {
    if no_display() {
        return;
    }
    let w = world_new("f.txt", EDITOR_MODE_NOTEPAD, "old\n");
    let t = w.tab;
    let st = st_of(&w);
    let path = w.dir.join("f.txt").to_string_lossy().into_owned();
    // SAFETY: the world's app, tab, state and widgets; GIO objects freed here
    unsafe {
        (*t).path.set(lookin::glib::take(gstr(&path)).as_deref());
        set_contents(&path, "old\n");
        editor_watch_record(&crate::support::editor::tab_rc(t));
        // Changed on disk: Notepad reloads, with a notice
        set_contents(&path, "new\n");
        let f = gtk4::gio::ffi::g_file_new_for_path((*t).path.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr));
        let info = gtk4::gio::ffi::g_file_info_new();
        let now = glib::ffi::g_date_time_new_now_utc();
        let later = glib::ffi::g_date_time_add_seconds(now, 10.0);
        set_mtime(f, info, later);
        editor_watch_check_tab(app_static(w.app), &crate::support::editor::tab_rc(t), false);
        assert_text(&w, "new"); // (the final break apart)
        assert!(notice(w.app).is_some());
        // Emacs: not reloaded without auto-revert, said in the echo area
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_EMACS);
        set_contents(&path, "newer\n");
        let later2 = glib::ffi::g_date_time_add_seconds(now, 20.0);
        set_mtime(f, info, later2);
        set_label((*st).emacs_mb_echo.p(), "-");
        editor_watch_check_tab(app_static(w.app), &crate::support::editor::tab_rc(t), true);
        assert_text(&w, "new"); // (the final break apart)
        assert_ne!(label((*st).emacs_mb_echo.p()), "-");
        // Modified in Notepad: not reloaded, the conflict banner (first in the
        // page) shown; hidden in Emacs, shown again back in Notepad
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_NOTEPAD);
        g::gtk_text_buffer_set_modified((*t).buffer.ptr(), 1);
        let later4 = glib::ffi::g_date_time_add_seconds(now, 25.0);
        set_mtime(f, info, later4);
        glib::ffi::g_date_time_unref(later4);
        editor_watch_check_tab(app_static(w.app), &crate::support::editor::tab_rc(t), false);
        assert_text(&w, "new");
        let banner = g::gtk_widget_get_first_child((*t).container.ptr());
        assert!(banner != (*t).scroll.ptr());
        assert!(visible(banner));
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_EMACS);
        assert!(!visible(banner));
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_NOTEPAD);
        assert!(visible(banner));
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_EMACS);
        g::gtk_text_buffer_set_modified((*t).buffer.ptr(), 0);
        // With auto-revert: reloaded
        (*st).emacs_auto_revert = 1;
        let later3 = glib::ffi::g_date_time_add_seconds(now, 30.0);
        set_mtime(f, info, later3);
        editor_watch_check_tab(app_static(w.app), &crate::support::editor::tab_rc(t), false);
        assert_text(&w, "newer");
        // Vim with 'noautoread': not reloaded, said on its command line; with
        // 'autoread': reloaded
        editor_modes_apply_mode(no_events(), &crate::support::editor::tab_rc(t), EDITOR_MODE_VIM);
        let o = &(*st).vim.as_ref().unwrap().opt;
        o.set(lookin::vim::vim_engine::VimOptions { autoread: 0, ..o.get() });
        set_contents(&path, "newest\n");
        let later5 = glib::ffi::g_date_time_add_seconds(now, 40.0);
        set_mtime(f, info, later5);
        set_label((*st).vim_cl_echo.p(), "-");
        editor_watch_check_tab(app_static(w.app), &crate::support::editor::tab_rc(t), true);
        assert_text(&w, "newer");
        assert_ne!(label((*st).vim_cl_echo.p()), "-");
        o.set(lookin::vim::vim_engine::VimOptions { autoread: 1, ..o.get() });
        let later6 = glib::ffi::g_date_time_add_seconds(now, 50.0);
        set_mtime(f, info, later6);
        editor_watch_check_tab(app_static(w.app), &crate::support::editor::tab_rc(t), false);
        assert_text(&w, "newest");
        for d in [later5, later6, later, later2, later3, now] {
            glib::ffi::g_date_time_unref(d);
        }
        glib::gobject_ffi::g_object_unref(info.cast());
        glib::gobject_ffi::g_object_unref(f.cast());
    }
    world_free(w);
}
