//! editor_notepad: the bars built, find (typing, F3 / Shift+F3, around the
//! end, not found, the match tags, a selection as the query, closing
//! selects the match), replace and replace all, the keys of the entries, go
//! to line, save and save as, the Notepad keys (undo / redo, alignments,
//! the Ctrl+K chord, whole lines, code navigation messages, Escape),
//! notepad_reset. The editor and editor_modes are real: the modes'
//! messages in the status label, the alignment tags, the cursor of go to
//! line, the files written by save and save as.

use lookin::core::app_types::EditorTab;
use lookin::core::app_types::App;
use crate::support::mode_state::Planted;
use crate::support::app::gstr;
use crate::support::dialog::{app_dialog_dismiss_top, app_dialog_window_overlay_new};
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::editor::editor_modes_private::WidgetPtr;
use lookin::core::app_events::{app_events_subscribe, APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_FOCUS_PREV_PANEL};
use lookin::core::app_types::Tab;
use lookin::editor::editor_defs::EDITOR_MODE_NOTEPAD;
use lookin::editor::editor_modes_private::EditorModeState;
use lookin::editor::editor_notepad::{
    notepad_build_ui, notepad_handle_key, notepad_hide_find, notepad_hide_save_as, notepad_reset, notepad_show_find,
    notepad_show_save_as,
};
use lookin::editor::editor_watch::{editor_watch_free, editor_watch_record};
use lookin::widgets::dialog::app_dialog_is_open;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "editor_notepad",
    display: true,
    cases: &[
        ("build", build),
        ("find", find),
        ("selection_query", selection_query),
        ("replace", replace),
        ("goto", goto),
        ("save", save),
        ("keys", keys),
    ],
    init: Some(init),
    ..Suite::BASE
};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
}

fn events_push(s: &str) {
    EVENTS.with(|e| e.borrow_mut().push_str(s));
}

fn on_next_panel(_app: App) {
    events_push("[next panel]");
}

fn on_prev_panel(_app: App) {
    events_push("[prev panel]");
}

#[repr(C)]
struct World {
    app: App,
    tab: Tab,
    st: Planted,
    win: *mut GtkWidget,
}

fn iter() -> g::GtkTextIter {
    // SAFETY: a plain struct, filled by GTK before use
    unsafe { std::mem::zeroed() }
}

fn world_new(name: &str, path: Option<&str>, text: &str) -> *mut World {
    // SAFETY: GTK started; a zeroed World (valid zeroed)
    unsafe {
        // GtkText selects its text on focus by default: off, the bars select it
        glib::gobject_ffi::g_object_set(g::gtk_settings_get_default().cast(), c"gtk-entry-select-on-focus".as_ptr(),
                                        0 as c_int, std::ptr::null::<i8>());
        let w = Box::into_raw(Box::new(World { app: crate::support::app::app_new(), tab: EditorTab::new_tab(), st: Planted::new(), win: std::ptr::null_mut() }));
        (*w).win = g::gtk_window_new();
        (*(*w).app).window.set_ptr((*w).win.cast());
        (*w).tab = crate::support::editor::tab_new((*w).app, None);
        (&(*w).tab).name.set(lookin::glib::take(gstr(name)).as_deref());
        (&(*w).tab).path.set(lookin::glib::take(path.map_or(null_mut(), gstr)).as_deref());
        (&(*w).tab).mode.set(EDITOR_MODE_NOTEPAD);
        (*w).st.plant(&(*w).tab);
        (&mut (*w).st).tab = std::rc::Rc::downgrade(&(*w).tab);
        (&mut (*w).st).app = Some((*w).app);
        (&(*w).tab).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        let c = cstr(text);
        g::gtk_text_buffer_set_text((&(*w).tab).buffer.ptr(), c.as_ptr(), -1);
        let mut s = iter();
        g::gtk_text_buffer_get_start_iter((&(*w).tab).buffer.ptr(), &mut s);
        g::gtk_text_buffer_place_cursor((&(*w).tab).buffer.ptr(), &s);
        (&(*w).tab).view.set_ptr(g::gtk_text_view_new_with_buffer((&(*w).tab).buffer.ptr()));
        (&(*w).tab).tab_label.set_ptr(glib::gobject_ffi::g_object_ref_sink(g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0).cast()).cast());
        g::gtk_box_append((&(*w).tab).tab_label.ptr().cast(), g::gtk_image_new());
        g::gtk_box_append((&(*w).tab).tab_label.ptr().cast(), g::gtk_label_new(null_mut()));
        notepad_build_ui(&(*w).tab, (*w).st.ptr());
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append(bx.cast(), (&(*w).tab).view.ptr());
        g::gtk_box_append(bx.cast(), (&(*w).st).np_box.p());
        g::gtk_window_set_child((*w).win.cast(), app_dialog_window_overlay_new(bx));
        EVENTS.with(|e| e.borrow_mut().clear());
        w
    }
}

fn world_free(w: *mut World) {
    // SAFETY: a world of world_new(), freed once
    unsafe {
        glib::gobject_ffi::g_signal_handlers_disconnect_matched((&(*w).tab).buffer.ptr().cast(),
                                                                glib::gobject_ffi::G_SIGNAL_MATCH_DATA, 0, 0,
                                                                null_mut(), null_mut(),
                                                                std::rc::Rc::as_ptr(&(*w).tab).cast_mut().cast());
        g::gtk_window_destroy((*w).win.cast());
        glib::gobject_ffi::g_object_unref((&(*w).tab).buffer.ptr().cast());
        glib::gobject_ffi::g_object_unref((&(*w).tab).tab_label.ptr().cast());
        (&(*w).tab).name.clear();
        (&(*w).tab).path.clear();
        drop(Box::from_raw(w));
    }
}

fn tabp(w: *mut World) -> Tab {
    // SAFETY: a world
    unsafe { (*w).tab.clone() }
}

fn st(w: *mut World) -> *mut EditorModeState {
    // SAFETY: a world
    unsafe { (*w).st.ptr() }
}

fn buf(w: *mut World) -> *mut g::GtkTextBuffer {
    // SAFETY: a world
    unsafe { (&(*w).tab).buffer.ptr() }
}

fn key(w: *mut World, keyval: i32, mods: gdk::GdkModifierType) -> bool {
    // SAFETY: a world's tab and state
    unsafe { notepad_handle_key(&tabp(w), st(w), keyval as c_uint, mods as c_uint) != 0 }
}

fn events_are(expected: &str) {
    EVENTS.with(|e| {
        assert_eq!(*e.borrow(), expected);
        e.borrow_mut().clear();
    });
}

fn label(l: *mut GtkWidget) -> String {
    // SAFETY: a label
    unsafe { borrowed(g::gtk_label_get_label(l.cast())).unwrap_or("").to_string() }
}

fn status_is(w: *mut World, expected: &str) {
    // SAFETY: the world's state
    assert_eq!(label(unsafe { (*st(w)).np_status_label.p() }), expected);
}

/// A message of editor_mode_message() in the status label, then emptied
fn message_is(w: *mut World, expected: &str) {
    status_is(w, expected);
    // SAFETY: the world's label
    unsafe { g::gtk_label_set_text((*st(w)).np_status_label.p().cast(), c"".as_ptr()) };
}

/// The cursor's line after an alignment, as an event: its leading spaces
/// (the padding of a width) and the alignment tags on it
fn note_align(w: *mut World) {
    const NAMES: [&std::ffi::CStr; 4] = [c"align-left", c"align-center", c"align-right", c"align-fill"];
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
            let t = g::gtk_text_tag_table_lookup(table, name.as_ptr());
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
                events_push(&format!(" {}", name.to_str().unwrap_or("")));
            }
        }
    }
    events_push("]");
}

fn text_is(w: *mut World, expected: &str) {
    // SAFETY: the world's buffer
    unsafe {
        let (mut a, mut e) = (iter(), iter());
        g::gtk_text_buffer_get_bounds(buf(w), &mut a, &mut e);
        assert_eq!(owned(g::gtk_text_buffer_get_text(buf(w), &a, &e, 1)).unwrap_or_default(), expected);
    }
}

/// cursor (insert) and selection bound offsets
fn cursor_is(w: *mut World, insert: i32, bound: i32) {
    // SAFETY: the world's buffer
    unsafe {
        let (mut i, mut b) = (iter(), iter());
        g::gtk_text_buffer_get_iter_at_mark(buf(w), &mut i, g::gtk_text_buffer_get_insert(buf(w)));
        g::gtk_text_buffer_get_iter_at_mark(buf(w), &mut b, g::gtk_text_buffer_get_selection_bound(buf(w)));
        assert_eq!(g::gtk_text_iter_get_offset(&i), insert);
        assert_eq!(g::gtk_text_iter_get_offset(&b), bound);
    }
}

fn select_range(w: *mut World, from: i32, to: i32) {
    // SAFETY: the world's buffer
    unsafe {
        let (mut a, mut b) = (iter(), iter());
        g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut a, from);
        g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut b, to);
        g::gtk_text_buffer_select_range(buf(w), &b, &a);
    }
}

/// The ranges of a tag, as "[a b][c d]"
fn ranges_of(w: *mut World, name: &std::ffi::CStr) -> String {
    let mut s = String::new();
    // SAFETY: the world's buffer, its tags
    unsafe {
        let t = g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(buf(w)), name.as_ptr());
        if t.is_null() {
            return s;
        }
        let mut it = iter();
        g::gtk_text_buffer_get_start_iter(buf(w), &mut it);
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

fn assert_tags(w: *mut World, all: &str, current: &str) {
    assert_eq!(ranges_of(w, c"np-search-match"), all);
    assert_eq!(ranges_of(w, c"np-search-current"), current);
}

fn set_entry(e: *mut GtkWidget, text: &str) {
    let c = cstr(text);
    // SAFETY: an editable
    unsafe { g::gtk_editable_set_text(e.cast(), c.as_ptr()) };
}

fn entry_text(e: *mut GtkWidget) -> String {
    // SAFETY: an editable
    unsafe { borrowed(g::gtk_editable_get_text(e.cast())).unwrap_or("").to_string() }
}

/// Feed the key controller of an entry
fn entry_key(entry: *mut GtkWidget, keyval: i32, mods: gdk::GdkModifierType) -> bool {
    let mut r: glib::ffi::gboolean = 0;
    // SAFETY: the entry's controllers; "key-pressed" takes (guint, guint,
    // GdkModifierType) and returns a gboolean
    unsafe {
        let ctrls = g::gtk_widget_observe_controllers(entry);
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(ctrls) {
            let c = gtk4::gio::ffi::g_list_model_get_item(ctrls, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0
                && g::gtk_event_controller_get_propagation_phase(c.cast()) == g::GTK_PHASE_CAPTURE
            {
                glib::gobject_ffi::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0u32,
                                                         mods, &mut r);
            }
            glib::gobject_ffi::g_object_unref(c.cast());
        }
        glib::gobject_ffi::g_object_unref(ctrls.cast());
    }
    r != 0
}

/// The buttons of a bar, in tree order
fn buttons_of(w: *mut GtkWidget, out: &mut Vec<*mut GtkWidget>) {
    // SAFETY: a widget tree
    unsafe {
        if glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), g::gtk_button_get_type()) != 0 {
            out.push(w);
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            buttons_of(c, out);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

fn click(bar: *mut GtkWidget, n: usize) {
    let mut b = Vec::new();
    buttons_of(bar, &mut b);
    assert!(n < b.len());
    // SAFETY: a button
    unsafe { glib::gobject_ffi::g_signal_emit_by_name(b[n].cast(), c"clicked".as_ptr()) };
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn has_class(w: *mut GtkWidget, c: &std::ffi::CStr) -> bool {
    // SAFETY: a widget
    unsafe { g::gtk_widget_has_css_class(w, c.as_ptr()) != 0 }
}

fn tooltip(w: *mut GtkWidget) -> Option<String> {
    // SAFETY: a widget
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)).map(str::to_string) }
}

fn set_text(w: *mut World, text: &str) {
    let c = cstr(text);
    // SAFETY: the world's buffer
    unsafe { g::gtk_text_buffer_set_text(buf(w), c.as_ptr(), -1) };
}

fn activate(w: *mut GtkWidget) {
    // SAFETY: an entry
    unsafe { glib::gobject_ffi::g_signal_emit_by_name(w.cast(), c"activate".as_ptr()) };
}

// ---------------------------------------------------------------------------

fn build() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", None, "");
    let st = st(w);
    // SAFETY: the world's state and widgets
    unsafe {
        assert_eq!((*st).np_ms, -1);
        assert_eq!((*st).np_me, -1);
        assert!(!visible((*st).np_find_bar.p()));
        assert!(!visible((*st).np_goto_bar.p()));
        assert!(!visible((*st).np_save_bar.p()));
        assert!(has_class((*st).np_find_bar.p(), c"notepad-bar"));
        assert!(has_class((*st).np_goto_bar.p(), c"notepad-bar"));
        assert!(has_class((*st).np_save_bar.p(), c"notepad-bar"));
        assert!(!g::gtk_widget_get_parent((*st).np_replace_box.p()).is_null());
        status_is(w, "Ready");
        assert_eq!(label((*st).np_info_label.p()), "Ln 1, Col 1   |   100%   |   Unix (LF)   |   UTF-8");
        assert_eq!(tooltip((*st).np_info_label.p()).as_deref(), Some("Click to open Problems panel (Ctrl+Shift+M)"));
        assert_eq!(label((*st).np_file_label.p()), "");
        assert_eq!(g::gtk_label_get_ellipsize((*st).np_file_label.p().cast()), gtk4::pango::ffi::PANGO_ELLIPSIZE_START);
        assert_eq!(g::gtk_label_get_ellipsize((*st).np_status_label.p().cast()), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
        assert_ne!(g::gtk_widget_get_hexpand((*st).np_status_label.p()), 0);
        assert_eq!(g::gtk_label_get_xalign((*st).np_info_label.p().cast()), 1.0);
        assert_eq!(g::gtk_editable_get_width_chars((*st).np_goto_entry.p().cast()), 8);
        assert_eq!(g::gtk_entry_get_input_purpose((*st).np_goto_entry.p().cast()), g::GTK_INPUT_PURPOSE_DIGITS);
        assert_ne!(g::gtk_widget_get_hexpand((*st).np_find_entry.p()), 0);
        // The find bar: Find Next, Find Prev, close, Replace, Replace All, Left, Center, Right
        let mut b = Vec::new();
        buttons_of((*st).np_find_bar.p(), &mut b);
        assert_eq!(b.len(), 8);
        assert_eq!(borrowed(g::gtk_button_get_label(b[0].cast())), Some("Find Next"));
        assert_eq!(tooltip(b[1]).as_deref(), Some("Find Previous (Shift+Enter / Shift+F3)"));
        assert_eq!(tooltip(b[2]).as_deref(), Some("Close Find Bar (Esc)"));
        assert_eq!(borrowed(g::gtk_button_get_label(b[7].cast())), Some("Right"));
        // The alignment buttons
        set_text(w, "ab");
        click((*st).np_find_bar.p(), 5);
        note_align(w);
        click((*st).np_find_bar.p(), 6);
        note_align(w);
        click((*st).np_find_bar.p(), 7);
        note_align(w);
        events_are("[0 ab][39 ab][78 ab]"); // 80 columns
    }
    world_free(w);
    // NULL tabs and tabs without a mode state
    {
        let bare = EditorTab::new_tab();
        notepad_show_find(&bare, 1);
        notepad_reset(&bare);
        notepad_show_save_as(&bare);
        Planted::new().plant(&bare);
        notepad_reset(&bare); // the bars not built: nothing
    }
}

fn find() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", None, "Foo bar\nfoo FOO x");
    let st = st(w);
    // SAFETY: the world's state, widgets and buffer
    unsafe {
        cursor_is(w, 0, 0);
        assert!(key(w, gdk::GDK_KEY_f, gdk::GDK_CONTROL_MASK));
        assert!(visible((*st).np_find_bar.p()));
        assert!(!visible((*st).np_replace_box.p()));
        status_is(w, "");
        // Typing: the first match from where the search started, all tagged; a
        // status drops the diagnostic shown on the label
        (*st).diag_shown = 1;
        g::gtk_widget_add_css_class((*st).np_status_label.p(), c"editor-diag-error".as_ptr());
        set_entry((*st).np_find_entry.p(), "foo");
        assert_eq!((*st).diag_shown, 0);
        assert!(!has_class((*st).np_status_label.p(), c"editor-diag-error"));
        assert_eq!((*st).np_ms, 0);
        assert_eq!((*st).np_me, 3);
        assert_tags(w, "[0 3][8 11][12 15]", "[0 3]");
        cursor_is(w, 0, 0);
        // F3 and the buttons
        assert!(key(w, gdk::GDK_KEY_F3, 0));
        assert_eq!((*st).np_ms, 8);
        cursor_is(w, 8, 8);
        assert_tags(w, "[0 3][8 11][12 15]", "[8 11]");
        click((*st).np_find_bar.p(), 0);
        assert_eq!((*st).np_ms, 12);
        click((*st).np_find_bar.p(), 0); // around the end
        assert_eq!((*st).np_ms, 0);
        assert!(key(w, gdk::GDK_KEY_F3, gdk::GDK_SHIFT_MASK)); // around the start
        assert_eq!((*st).np_ms, 12);
        click((*st).np_find_bar.p(), 1);
        assert_eq!((*st).np_ms, 8);
        // The entry's keys
        assert!(entry_key((*st).np_find_entry.p(), gdk::GDK_KEY_Return, 0));
        assert_eq!((*st).np_ms, 12);
        assert!(entry_key((*st).np_find_entry.p(), gdk::GDK_KEY_KP_Enter, gdk::GDK_SHIFT_MASK));
        assert_eq!((*st).np_ms, 8);
        assert!(entry_key((*st).np_find_entry.p(), gdk::GDK_KEY_ISO_Enter, 0));
        assert_eq!((*st).np_ms, 12);
        assert!(entry_key((*st).np_find_entry.p(), gdk::GDK_KEY_F3, gdk::GDK_SHIFT_MASK));
        assert_eq!((*st).np_ms, 8);
        assert!(!entry_key((*st).np_find_entry.p(), gdk::GDK_KEY_Return, gdk::GDK_CONTROL_MASK));
        assert!(!entry_key((*st).np_find_entry.p(), gdk::GDK_KEY_a, 0));
        assert_eq!((*st).np_ms, 8);
        // Typing in the view: the current match goes, the tags follow
        let mut it = iter();
        g::gtk_text_buffer_get_start_iter(buf(w), &mut it);
        g::gtk_text_buffer_insert(buf(w), &mut it, c"foo ".as_ptr(), -1);
        assert_eq!((*st).np_ms, -1);
        assert_tags(w, "[0 3][4 7][12 15][16 19]", "");
        // Not found: the cursor back where the search started
        set_entry((*st).np_find_entry.p(), "zzz");
        status_is(w, "Cannot find \"zzz\"");
        assert_tags(w, "", "");
        cursor_is(w, 0, 0);
        assert!(key(w, gdk::GDK_KEY_F3, 0));
        status_is(w, "Cannot find \"zzz\"");
        // An empty query: no tags, the cursor back
        set_entry((*st).np_find_entry.p(), "bar");
        assert_eq!((*st).np_ms, 8);
        let mut end: c_int = -1;
        g::gtk_editable_insert_text((*st).np_find_entry.p().cast(), c"z".as_ptr(), -1, &mut end); // "barz": one change
        status_is(w, "Cannot find \"barz\""); // not found: the current match goes
        assert_eq!((*st).np_ms, -1);
        assert_tags(w, "", "");
        set_entry((*st).np_find_entry.p(), "");
        assert_eq!((*st).np_ms, -1);
        status_is(w, "");
        cursor_is(w, 0, 0);
        // F3 with nothing to find opens the bar
        notepad_hide_find(&tabp(w));
        assert!(key(w, gdk::GDK_KEY_F3, 0));
        assert!(visible((*st).np_find_bar.p()));
        // Escape in the entry closes the bar; the match becomes the selection
        set_entry((*st).np_find_entry.p(), "bar");
        assert!(entry_key((*st).np_find_entry.p(), gdk::GDK_KEY_Escape, 0));
        assert!(!visible((*st).np_find_bar.p()));
        cursor_is(w, 11, 8);
        assert_tags(w, "", "");
        assert_eq!((*st).np_ms, -1);
        // With the bar closed, F3 selects the next match (past the selection)
        assert!(key(w, gdk::GDK_KEY_F3, 0));
        cursor_is(w, 11, 8); // the only one, found again around the end
        set_text(w, "bar bar");
        select_range(w, 0, 3);
        assert!(key(w, gdk::GDK_KEY_F3, 0));
        cursor_is(w, 7, 4);
        assert!(key(w, gdk::GDK_KEY_F3, gdk::GDK_SHIFT_MASK));
        cursor_is(w, 3, 0);
        // Overlapping matches: tagged one after the other
        set_text(w, "aaa");
        notepad_show_find(&tabp(w), 0);
        set_entry((*st).np_find_entry.p(), "aa");
        assert_tags(w, "[0 2]", "[0 2]");
        // A selection ending where the current match starts: found again
        set_text(w, "xbar bar");
        notepad_show_find(&tabp(w), 0);
        set_entry((*st).np_find_entry.p(), "zz");
        set_entry((*st).np_find_entry.p(), "bar");
        assert_eq!((*st).np_ms, 1);
        select_range(w, 0, 1);
        assert!(key(w, gdk::GDK_KEY_F3, 0));
        assert_eq!((*st).np_ms, 1);
        notepad_hide_find(&tabp(w));
    }
    // Ctrl+Shift+F and Ctrl+F6 are not taken
    assert!(!key(w, gdk::GDK_KEY_f, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK));
    world_free(w);
}

fn selection_query() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", None, "one two\nthree two");
    let st = st(w);
    // SAFETY: the world's state and widgets
    unsafe {
        // A selection on one line becomes the query, the search from its start
        select_range(w, 4, 7);
        notepad_show_find(&tabp(w), 1);
        assert_eq!(entry_text((*st).np_find_entry.p()), "two");
        assert_eq!((*st).np_origin, 4);
        assert_eq!((*st).np_ms, -1); // set without a search
        let (mut a, mut b) = (-1, -1);
        assert_ne!(g::gtk_editable_get_selection_bounds((*st).np_find_entry.p().cast(), &mut a, &mut b), 0);
        assert_eq!(a, 0);
        assert_eq!(b, 3);
        assert!(visible((*st).np_replace_box.p()));
        assert_tags(w, "[4 7][14 17]", "");
        // Across lines: kept
        select_range(w, 2, 10);
        notepad_show_find(&tabp(w), 0);
        assert_eq!(entry_text((*st).np_find_entry.p()), "two");
        assert!(!visible((*st).np_replace_box.p()));
        assert_eq!((*st).np_origin, 2);
        // Longer than 200 characters: kept
        set_text(w, &"a".repeat(201));
        select_range(w, 0, 201);
        notepad_show_find(&tabp(w), 0);
        assert_eq!(entry_text((*st).np_find_entry.p()), "two");
        select_range(w, 0, 200);
        notepad_show_find(&tabp(w), 0);
        assert_eq!(entry_text((*st).np_find_entry.p()).len(), 200);
        // The go to bar closes when the find bar opens
        g::gtk_widget_set_visible((*st).np_goto_bar.p(), 1);
        notepad_show_find(&tabp(w), 0);
        assert!(!visible((*st).np_goto_bar.p()));
    }
    world_free(w);
}

fn replace() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", None, "a cat, a Cat, a dog");
    let st = st(w);
    // SAFETY: the world's state, widgets and buffer
    unsafe {
        assert!(key(w, gdk::GDK_KEY_h, gdk::GDK_CONTROL_MASK));
        assert!(visible((*st).np_replace_box.p()));
        set_entry((*st).np_replace_entry.p(), "lion");
        // Nothing to replace yet: Replace finds first
        set_entry((*st).np_find_entry.p(), "zzz");
        set_entry((*st).np_find_entry.p(), "");
        click((*st).np_find_bar.p(), 3);
        text_is(w, "a cat, a Cat, a dog");
        set_entry((*st).np_find_entry.p(), "cat");
        assert_eq!((*st).np_ms, 2);
        click((*st).np_find_bar.p(), 3);
        text_is(w, "a lion, a Cat, a dog");
        status_is(w, "Occurrence replaced");
        assert_eq!((*st).np_ms, 10);
        cursor_is(w, 10, 10);
        // One undo step
        g::gtk_text_buffer_undo(buf(w));
        text_is(w, "a cat, a Cat, a dog");
        g::gtk_text_buffer_redo(buf(w));
        // The text changed: the match is dropped, Enter finds first
        assert_eq!((*st).np_ms, -1);
        assert!(entry_key((*st).np_replace_entry.p(), gdk::GDK_KEY_Return, 0));
        text_is(w, "a lion, a Cat, a dog");
        assert_eq!((*st).np_ms, 10);
        // Enter again replaces; the last one: not found after
        assert!(entry_key((*st).np_replace_entry.p(), gdk::GDK_KEY_Return, 0));
        text_is(w, "a lion, a lion, a dog");
        status_is(w, "Cannot find \"cat\"");
        // Shift+Enter in the replace entry: the previous match
        set_entry((*st).np_find_entry.p(), "a");
        assert!(entry_key((*st).np_replace_entry.p(), gdk::GDK_KEY_Return, gdk::GDK_SHIFT_MASK));
        text_is(w, "a lion, a lion, a dog");
        // A selection equal to the query is replaced
        notepad_hide_find(&tabp(w));
        set_text(w, "x dog y");
        notepad_show_find(&tabp(w), 1);
        set_entry((*st).np_find_entry.p(), "zz");
        set_entry((*st).np_find_entry.p(), "DOG");
        (*st).np_ms = -1;
        (*st).np_me = -1;
        select_range(w, 2, 5);
        click((*st).np_find_bar.p(), 3);
        text_is(w, "x lion y");
        // A selection that is not the query: found first
        set_entry((*st).np_find_entry.p(), "zz");
        set_entry((*st).np_find_entry.p(), "y");
        (*st).np_ms = -1;
        (*st).np_me = -1;
        select_range(w, 0, 3);
        click((*st).np_find_bar.p(), 3);
        text_is(w, "x lion y");
        assert_eq!((*st).np_ms, 7);
        // A selection longer than the match
        (*st).np_ms = -1;
        (*st).np_me = -1;
        select_range(w, 6, 8);
        click((*st).np_find_bar.p(), 3);
        text_is(w, "x lion y");
        set_text(w, "x lion yy");
        (*st).np_ms = -1;
        (*st).np_me = -1;
        select_range(w, 7, 9); // starts with the match, longer
        click((*st).np_find_bar.p(), 3);
        text_is(w, "x lion yy");
        // The cursor moved off the current match: replaced there, the cursor after
        set_text(w, "a cat, a dog");
        set_entry((*st).np_find_entry.p(), "zz");
        set_entry((*st).np_find_entry.p(), "cat");
        assert_eq!((*st).np_ms, 2);
        let mut at = iter();
        g::gtk_text_buffer_get_iter_at_offset(buf(w), &mut at, 10);
        g::gtk_text_buffer_place_cursor(buf(w), &at);
        click((*st).np_find_bar.p(), 3);
        text_is(w, "a lion, a dog");
        status_is(w, "Cannot find \"cat\"");
        cursor_is(w, 6, 6);
        // Replace All
        set_text(w, "aaa Aa");
        set_entry((*st).np_find_entry.p(), "a");
        set_entry((*st).np_replace_entry.p(), "ab");
        click((*st).np_find_bar.p(), 4);
        text_is(w, "ababab abab");
        status_is(w, "Replaced 5 occurrences");
        assert_tags(w, "[0 1][2 3][4 5][7 8][9 10]", ""); // the "a" in the new text
        g::gtk_text_buffer_undo(buf(w));
        text_is(w, "aaa Aa");
        set_entry((*st).np_find_entry.p(), "aaa");
        click((*st).np_find_bar.p(), 4);
        status_is(w, "Replaced 1 occurrence");
        set_entry((*st).np_find_entry.p(), "q");
        click((*st).np_find_bar.p(), 4);
        status_is(w, "Cannot find \"q\"");
        // An empty query: nothing
        set_entry((*st).np_find_entry.p(), "");
        status_is(w, "");
        click((*st).np_find_bar.p(), 4);
        click((*st).np_find_bar.p(), 3);
        status_is(w, "");
        text_is(w, "ab Aa");
        // The close button
        click((*st).np_find_bar.p(), 2);
        assert!(!visible((*st).np_find_bar.p()));
    }
    world_free(w);
}

fn goto() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", None, "one\ntwo\nthree");
    let st = st(w);
    // SAFETY: the world's state, widgets and buffer
    unsafe {
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_line(buf(w), &mut it, 1);
        g::gtk_text_buffer_place_cursor(buf(w), &it);
        notepad_show_find(&tabp(w), 0);
        set_entry((*st).np_find_entry.p(), "three");
        assert!(key(w, gdk::GDK_KEY_g, gdk::GDK_CONTROL_MASK));
        assert!(visible((*st).np_goto_bar.p()));
        assert!(!visible((*st).np_find_bar.p())); // closed, the match selected
        cursor_is(w, 13, 8);
        assert_eq!(entry_text((*st).np_goto_entry.p()), "3"); // the line of the cursor: the match
        let (mut a, mut b) = (-1, -1);
        assert_ne!(g::gtk_editable_get_selection_bounds((*st).np_goto_entry.p().cast(), &mut a, &mut b), 0);
        assert_eq!(a, 0);
        assert_eq!(b, 1);
        let bad: [(&str, &str); 7] = [
            ("abc", "Type a line number"),
            ("", "Type a line number"),
            ("0", "Type a line number"),
            ("-1", "Type a line number"),
            ("2x", "Type a line number"),
            ("4", "The file has 3 lines"),
            ("99", "The file has 3 lines"),
        ];
        for (text, status) in bad {
            set_entry((*st).np_goto_entry.p(), text);
            activate((*st).np_goto_entry.p());
            status_is(w, status);
            assert!(visible((*st).np_goto_bar.p()));
        }
        events_are("");
        set_entry((*st).np_goto_entry.p(), " 3 \t");
        click((*st).np_goto_bar.p(), 0);
        events_are("");
        let mut cursor = iter();
        g::gtk_text_buffer_get_iter_at_mark(buf(w), &mut cursor, g::gtk_text_buffer_get_insert(buf(w)));
        assert_eq!(g::gtk_text_iter_get_line(&cursor), 2);
        assert_ne!(g::gtk_text_iter_starts_line(&cursor), 0);
        status_is(w, "");
        assert!(!visible((*st).np_goto_bar.p()));
        // Escape in the entry, the close button
        assert!(key(w, gdk::GDK_KEY_G, gdk::GDK_CONTROL_MASK));
        assert!(!entry_key((*st).np_goto_entry.p(), gdk::GDK_KEY_a, 0));
        assert!(entry_key((*st).np_goto_entry.p(), gdk::GDK_KEY_Escape, 0));
        assert!(!visible((*st).np_goto_bar.p()));
        assert!(key(w, gdk::GDK_KEY_g, gdk::GDK_CONTROL_MASK));
        click((*st).np_goto_bar.p(), 1);
        assert!(!visible((*st).np_goto_bar.p()));
        // One line
        set_text(w, "x");
        assert!(key(w, gdk::GDK_KEY_g, gdk::GDK_CONTROL_MASK));
        set_entry((*st).np_goto_entry.p(), "2");
        activate((*st).np_goto_entry.p());
        status_is(w, "The file has 1 line");
        // notepad_reset closes it
        notepad_reset(&tabp(w));
        assert!(!visible((*st).np_goto_bar.p()));
    }
    world_free(w);
}

fn save() {
    if no_display() {
        return;
    }
    let w = world_new("doc.txt", None, "x");
    let st = st(w);
    // SAFETY: the world's state, widgets, buffer and tab
    unsafe {
        // No path: Ctrl+S asks for one
        assert!(key(w, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
        events_are("");
        assert!(visible((*st).np_save_bar.p()));
        assert_eq!(entry_text((*st).np_save_entry.p()), "doc.txt");
        set_entry((*st).np_save_entry.p(), "");
        activate((*st).np_save_entry.p());
        events_are("");
        assert!(!visible((*st).np_save_bar.p()));
        notepad_show_save_as(&tabp(w));
        let dir = tmp_dir("test-notepad-XXXXXX");
        let target = dir.join("new.txt").to_string_lossy().into_owned();
        set_entry((*st).np_save_entry.p(), &target);
        click((*st).np_save_bar.p(), 0);
        events_are("");
        // Written there; the tab now that file
        assert_eq!(std::fs::read_to_string(&target).expect("written"), "x");
        assert_eq!(crate::support::text(&(&(*w).tab).path).as_deref(), Some(target.as_str()));
        assert_eq!(crate::support::text(&(&(*w).tab).name).as_deref(), Some("new.txt"));
        assert_eq!(borrowed(g::gtk_label_get_text(g::gtk_widget_get_last_child((&(*w).tab).tab_label.ptr()).cast())),
                   Some("new.txt"));
        let _ = std::fs::remove_file(&target);
        let _ = std::fs::remove_dir(&dir);
        assert!(!visible((*st).np_save_bar.p()));
        // Cancel, Escape
        notepad_show_save_as(&tabp(w));
        click((*st).np_save_bar.p(), 1);
        assert!(!visible((*st).np_save_bar.p()));
        events_are("");
        notepad_show_save_as(&tabp(w));
        assert!(entry_key((*st).np_save_entry.p(), gdk::GDK_KEY_Escape, 0));
        assert!(!visible((*st).np_save_bar.p()));
        // An empty path as no path; no name: untitled.txt
        (&(*w).tab).path.set(lookin::glib::take(gstr("")).as_deref());
        (&(*w).tab).name.clear();
        (&(*w).tab).name.clear();
        assert!(key(w, gdk::GDK_KEY_S, gdk::GDK_CONTROL_MASK));
        assert_eq!(entry_text((*st).np_save_entry.p()), "untitled.txt");
        notepad_hide_save_as(&tabp(w));
        // A path: saved (the real editor_save_current(): the current tab
        // written over the file, unmodified); Ctrl+Shift+S asks
        let save_dir = tmp_dir("test_editor_notepad-XXXXXX");
        (&(*w).tab).path.clear();
        let path = save_dir.join("doc.txt");
        (&(*w).tab).path.set(lookin::glib::take(gstr(&path.to_string_lossy())).as_deref());
        (&(*w).tab).final_break.set(Some(c"\n"));
        (&(*w).tab).line_ending.set(Some(c"Unix (LF)"));
        crate::support::editor::list_set(&(*(*w).app).editors, &[tabp(w)]);
        let p = cstr(&path.to_string_lossy());
        assert_ne!(glib::ffi::g_file_set_contents(p.as_ptr(), c"older text\n".as_ptr().cast(), -1, null_mut()), 0);
        editor_watch_record(&tabp(w)); // as opened from it: no conflict
        g::gtk_text_buffer_set_modified(buf(w), 1);
        assert!(key(w, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
        let (mut ws, mut we) = (iter(), iter());
        g::gtk_text_buffer_get_bounds(buf(w), &mut ws, &mut we);
        let want = owned(g::gtk_text_buffer_get_text(buf(w), &ws, &we, 0)).unwrap_or_default();
        let want_file = format!("{want}\n");
        assert_eq!(std::fs::read_to_string(&path).expect("saved"), want_file);
        assert_eq!(g::gtk_text_buffer_get_modified(buf(w)), 0);
        editor_watch_free((*w).app);
        (*(*w).app).editors.borrow_mut().clear();
        (*(*w).app).editors.borrow_mut().clear();
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&save_dir);
        events_are("");
        assert!(!visible((*st).np_save_bar.p()));
        assert!(key(w, gdk::GDK_KEY_S, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK));
        assert!(visible((*st).np_save_bar.p()));
        events_are("");
        // notepad_reset closes every bar
        g::gtk_widget_set_visible((*st).np_goto_bar.p(), 1);
        notepad_show_find(&tabp(w), 0);
        notepad_reset(&tabp(w));
        assert!(!visible((*st).np_find_bar.p()));
        assert!(!visible((*st).np_goto_bar.p()));
        assert!(!visible((*st).np_save_bar.p()));
        // Escape closes them too
        notepad_show_save_as(&tabp(w));
        g::gtk_widget_set_visible((*st).np_goto_bar.p(), 1);
        notepad_show_find(&tabp(w), 0);
        g::gtk_widget_set_visible((*st).np_goto_bar.p(), 1);
        assert!(key(w, gdk::GDK_KEY_Escape, 0));
        assert!(!visible((*st).np_find_bar.p()));
        assert!(!visible((*st).np_goto_bar.p()));
        assert!(!visible((*st).np_save_bar.p()));

        // Save As over another file asks first; a failure is said
        world_free(w);
        let dir = tmp_dir("test-notepad-XXXXXX");
        let (doc, other) = (dir.join("doc.txt"), dir.join("other.txt"));
        std::fs::write(&doc, "x").unwrap();
        std::fs::write(&other, "kept").unwrap();
        let w = world_new("doc.txt", Some(&doc.to_string_lossy()), "x");
        let st = (*w).st.ptr();
        let read = || std::fs::read_to_string(&other).unwrap();
        let win = (*w).win;
        let asked = || app_dialog_is_open(win.cast()) != 0;
        let save = |name: &str| {
            notepad_show_save_as(&tabp(w));
            set_entry((*st).np_save_entry.p(), name);
            activate((*st).np_save_entry.p());
        };
        // No: nothing written, the bar still there for another name
        save("other.txt");
        assert!(asked());
        assert_eq!(read(), "kept");
        app_dialog_dismiss_top(win.cast());
        assert!(!asked());
        assert_eq!(read(), "kept");
        assert!(visible((*st).np_save_bar.p()));
        assert_eq!(crate::support::text(&(&(*w).tab).name).as_deref(), Some("doc.txt"));
        // Replace, the last button
        save("other.txt");
        let mut buttons = Vec::new();
        buttons_of(win, &mut buttons);
        glib::gobject_ffi::g_signal_emit_by_name(buttons.last().unwrap().cast(), c"clicked".as_ptr());
        assert!(!asked());
        assert_eq!(read(), "x");
        assert!(!visible((*st).np_save_bar.p()));
        assert_eq!(crate::support::text(&(&(*w).tab).name).as_deref(), Some("other.txt"));
        // Its own file: no question
        save("other.txt");
        assert!(!asked() && !visible((*st).np_save_bar.p()));
        // A folder that is not there: said, the bar stays
        save("none/a.txt");
        assert!(!asked() && visible((*st).np_save_bar.p()));
        let said = borrowed(g::gtk_label_get_text((*st).np_status_label.p().cast())).unwrap();
        assert!(said.starts_with("Cannot save to "), "{said}");
        // No file yet: the name is taken from the application's folder
        (&(*w).tab).path.clear();
        (*(*w).app).base_dir.set(Some(dir.to_string_lossy().as_bytes()));
        save("new.txt");
        assert_eq!(std::fs::read_to_string(dir.join("new.txt")).unwrap(), "x");
        let _ = std::fs::remove_dir_all(&dir);
        world_free(w);
    }
}

fn keys() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", None, "one\ntwo\nthree");
    let st = st(w);
    let c = gdk::GDK_CONTROL_MASK;
    // SAFETY: the world's state, widgets, buffer and tab
    unsafe {
        // Undo, redo (Ctrl+Y, Ctrl+Shift+Z)
        let mut it = iter();
        g::gtk_text_buffer_get_end_iter(buf(w), &mut it);
        g::gtk_text_buffer_insert(buf(w), &mut it, c"!".as_ptr(), -1);
        assert!(key(w, gdk::GDK_KEY_z, c));
        text_is(w, "one\ntwo\nthree");
        assert!(key(w, gdk::GDK_KEY_y, c));
        text_is(w, "one\ntwo\nthree!");
        assert!(key(w, gdk::GDK_KEY_Z, c));
        assert!(key(w, gdk::GDK_KEY_Z, c | gdk::GDK_SHIFT_MASK));
        text_is(w, "one\ntwo\nthree!");
        // Alignments
        assert!(key(w, gdk::GDK_KEY_l, c));
        note_align(w);
        assert!(key(w, gdk::GDK_KEY_E, c));
        note_align(w);
        assert!(key(w, gdk::GDK_KEY_r, c));
        note_align(w);
        assert!(key(w, gdk::GDK_KEY_J, c));
        note_align(w);
        events_are("[0 three!][37 three!][74 three!][74 three! align-fill]"); // 80 columns; fill keeps the spaces
        assert!(!key(w, gdk::GDK_KEY_l, c | gdk::GDK_SHIFT_MASK));
        // The Ctrl+K chord
        assert!(key(w, gdk::GDK_KEY_k, c));
        assert_ne!((*st).np_chord_k, 0);
        status_is(w, "Ctrl+K was pressed: waiting for the second key");
        assert!(!key(w, gdk::GDK_KEY_Control_L, c));
        assert!(!key(w, gdk::GDK_KEY_ISO_Level3_Shift, 0));
        assert_ne!((*st).np_chord_k, 0);
        assert!(key(w, gdk::GDK_KEY_x, c));
        assert_eq!((*st).np_chord_k, 0);
        status_is(w, "Ctrl+K: no command for this key");
        assert!(key(w, gdk::GDK_KEY_K, c));
        assert!(key(w, gdk::GDK_KEY_o, 0));
        status_is(w, "Ctrl+K: no command for this key");
        assert!(key(w, gdk::GDK_KEY_k, c));
        assert!(key(w, gdk::GDK_KEY_I, c)); // no help card: nothing
        status_is(w, "");
        assert!(!key(w, gdk::GDK_KEY_k, c | gdk::GDK_ALT_MASK));
        // Ctrl+K Ctrl+R: rename (no language server here)
        assert!(key(w, gdk::GDK_KEY_k, c));
        assert!(key(w, gdk::GDK_KEY_r, c));
        assert_eq!((*st).np_chord_k, 0);
        events_are("");
        message_is(w, "No code navigation for this file type");
        // Whole lines
        set_text(w, "one\ntwo\nthree");
        g::gtk_text_buffer_get_iter_at_line(buf(w), &mut it, 1);
        g::gtk_text_buffer_place_cursor(buf(w), &it);
        assert!(key(w, gdk::GDK_KEY_Up, gdk::GDK_ALT_MASK));
        text_is(w, "two\none\nthree");
        assert!(key(w, gdk::GDK_KEY_KP_Down, gdk::GDK_ALT_MASK));
        text_is(w, "one\ntwo\nthree");
        assert!(key(w, gdk::GDK_KEY_KP_Up, gdk::GDK_ALT_MASK));
        text_is(w, "two\none\nthree");
        assert!(key(w, gdk::GDK_KEY_Down, gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK));
        text_is(w, "two\ntwo\none\nthree");
        assert!(key(w, gdk::GDK_KEY_K, c | gdk::GDK_SHIFT_MASK));
        text_is(w, "two\none\nthree");
        assert!(!key(w, gdk::GDK_KEY_Up, gdk::GDK_ALT_MASK | c));
        // Comments: none known for a text file
        assert!(key(w, gdk::GDK_KEY_slash, c));
        message_is(w, "No comments known for this file type");
        assert!(key(w, gdk::GDK_KEY_KP_Divide, c));
        message_is(w, "No comments known for this file type");
        (&(*w).tab).name.set(lookin::glib::take(gstr("a.c")).as_deref());
        assert!(key(w, gdk::GDK_KEY_slash, c));
        events_are("");
        status_is(w, "");
        text_is(w, "two\n// one\nthree"); // the line of the cursor
        // Code navigation without a language server: messages
        assert!(key(w, gdk::GDK_KEY_minus, c | gdk::GDK_ALT_MASK));
        message_is(w, "No previous location");
        assert!(key(w, gdk::GDK_KEY_minus, c | gdk::GDK_SHIFT_MASK));
        message_is(w, "No next location");
        assert!(key(w, gdk::GDK_KEY_underscore, c | gdk::GDK_SHIFT_MASK));
        message_is(w, "No next location");
        assert!(key(w, gdk::GDK_KEY_KP_Subtract, c | gdk::GDK_ALT_MASK));
        message_is(w, "No previous location");
        events_are("");
        // F6: the panels; Ctrl+F6 not taken
        app_events_subscribe((*w).app, APP_EVENT_FOCUS_NEXT_PANEL, Some(on_next_panel));
        app_events_subscribe((*w).app, APP_EVENT_FOCUS_PREV_PANEL, Some(on_prev_panel));
        assert!(key(w, gdk::GDK_KEY_F6, 0));
        assert!(key(w, gdk::GDK_KEY_F6, gdk::GDK_SHIFT_MASK));
        events_are("[next panel][prev panel]");
        assert!(!key(w, gdk::GDK_KEY_F6, c));
        assert!(!key(w, gdk::GDK_KEY_F3, c));
        // Other keys taken
        let taken: [(i32, gdk::GdkModifierType); 6] = [
            (gdk::GDK_KEY_space, c),
            (gdk::GDK_KEY_space, c | gdk::GDK_SHIFT_MASK),
            (gdk::GDK_KEY_M, c | gdk::GDK_SHIFT_MASK),
            (gdk::GDK_KEY_period, c),
            (gdk::GDK_KEY_F8, 0),
            (gdk::GDK_KEY_F8, gdk::GDK_SHIFT_MASK),
        ];
        for (k, m) in taken {
            assert!(key(w, k, m));
        }
        // Not taken
        assert!(!key(w, gdk::GDK_KEY_a, 0));
        assert!(!key(w, gdk::GDK_KEY_q, c));
        assert!(!key(w, gdk::GDK_KEY_F8, c));
        assert!(!key(w, gdk::GDK_KEY_F2, 0));
        assert!(!key(w, gdk::GDK_KEY_period, c | gdk::GDK_ALT_MASK));
        // A click on the info label opens the Problems panel (kept to the end:
        // the page stays)
        let nb = g::gtk_notebook_new();
        glib::gobject_ffi::g_object_ref_sink(nb.cast());
        (*(*w).app).notebook.set_ptr(nb);
        let ctrls = g::gtk_widget_observe_controllers((*st).np_info_label.p());
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(ctrls) {
            let ct = gtk4::gio::ffi::g_list_model_get_item(ctrls, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(ct.cast(), g::gtk_gesture_click_get_type()) != 0 {
                glib::gobject_ffi::g_signal_emit_by_name(ct.cast(), c"released".as_ptr(), 1 as c_int, 1.0f64, 1.0f64);
            }
            glib::gobject_ffi::g_object_unref(ct.cast());
        }
        glib::gobject_ffi::g_object_unref(ctrls.cast());
        assert_eq!(g::gtk_notebook_get_n_pages(nb.cast()), 1);
        let _ = std::ptr::null::<c_void>();
    }
    world_free(w);
}
