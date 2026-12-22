//! editor_view: the widgets editor_view_build() makes (scrolled text view
//! with its margins, minimap, window and status line by mode, the
//! preferences of new tabs, the mode hook, folding attached), the views of
//! a split file (one active, the others passive with their own cursor saved
//! and given back), editor_view_active() / _twin(), the focus taken, the
//! key controller (a key claimed by the mode, a stuck drag ended without a
//! button down), the cursor kept clear of the edges, the revalidation
//! queued once, the scroll watch (follow_cursor kept),
//! editor_view_release() (the twin takes the cursor back, marks and
//! handlers gone, NULL and twice). The modes (editor_modes) are real: their
//! state and bars made, the status refreshed on focus, the keys they take;
//! no language server (support::fake_lsp turns them off: folds from the
//! built-in scan).

use lookin::core::app_types::app_static;
use crate::support::app::{app_new, gstr};
use crate::support::display::{no_display, window};
use crate::support::text::{iter, set_text};
#[cfg(have_gsv)]
use crate::support::widget_tree::is_type;
use crate::support::widget_tree::{has_class, unref};
use crate::support::{borrowed, fake_lsp, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::{GtkTextBuffer, GtkTextMark, GtkWidget};
use gtk4::gdk::ffi as gdk;
use lookin::editor::editor_modes_private::mode_state;
use lookin::editor::editor_modes_private::WidgetPtr;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor_view::{active_of, set_active};
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use lookin::editor::editor_modes::editor_modes_free_tab;
use lookin::editor::editor_modes_private::EditorModeState;
use lookin::editor::editor_view::{
    editor_view_activate, editor_view_active, editor_view_build, editor_view_queue_revalidate, editor_view_release,
    editor_view_scroll_watch, editor_view_twin, editor_view_watch_scroll, ScrollWatch,
};
use lookin::widgets::color_column::color_column_get;
use lookin::widgets::diff_gutter::diff_gutter_get_line_numbers;
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::null_mut;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "editor_view",
    display: true,
    cases: &[
        ("build", build),
        ("split", split),
        ("handlers_released", handlers_released),
        ("keys", keys),
        ("cursor_clear", cursor_clear),
        ("revalidate", revalidate),
        ("watch_scroll", watch_scroll),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// core/app_types.rs
use lookin::core::app_types::{PREVIEW_TEXT_PADDING_X, PREVIEW_TEXT_PADDING_Y, TEXT_SCROLLBAR_CLEARANCE};

#[cfg(have_gsv)]
extern "C" {
    fn gtk_source_buffer_new(table: *mut c_void) -> *mut GtkTextBuffer;
    fn gtk_source_view_get_type() -> glib::ffi::GType;
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(None, None);
}

fn fini() {
    fake_lsp::cleanup();
}

fn buffer_new(text: &str) -> *mut GtkTextBuffer {
    // SAFETY: GTK started
    #[cfg(have_gsv)]
    let b = unsafe { gtk_source_buffer_new(null_mut()) };
    // SAFETY: GTK started
    #[cfg(not(have_gsv))]
    let b = unsafe { g::gtk_text_buffer_new(null_mut()) };
    set_text(b, text);
    b
}

fn tab_new(app: *mut AppData, name: &str, mode: c_int, b: *mut GtkTextBuffer) -> *mut EditorTab {
    // SAFETY: a zeroed EditorTab added to the app's tabs
    unsafe {
        let t = crate::support::editor::tab_new(app, None);
        (*t).name.set(lookin::glib::take(gstr(name)).as_deref());
        (*t).mode.set(mode);
        editor_view_build(app_static(app), &crate::support::editor::tab_rc(t), b);
        glib::gobject_ffi::g_object_ref_sink((*t).container.ptr().cast());
        crate::support::editor::list_push(&(*app).editors, t);
        t
    }
}

/// The tab freed after editor_view_release() (already out of the app's
/// tabs)
fn tab_drop(t: *mut EditorTab) {
    // SAFETY: a tab of tab_new(), freed once
    unsafe {
        unref((*t).container.ptr());
        editor_modes_free_tab(&crate::support::editor::tab_rc(t));
        (*t).name.clear();
        crate::support::editor::tab_free(t);
    }
}

fn remove_tab(app: *mut AppData, t: *mut EditorTab) {
    // SAFETY: an app and one of its tabs
    unsafe { crate::support::editor::list_remove(&(*app).editors, t) };
}

fn tab_free(app: *mut AppData, t: *mut EditorTab) {
    remove_tab(app, t);
    editor_view_release(&crate::support::editor::tab_rc(t));
    tab_drop(t);
}

fn wait_ms(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        // SAFETY: the default main context
        unsafe { glib::ffi::g_main_context_iteration(null_mut(), 0) };
    }
}

fn offset_of(b: *mut GtkTextBuffer, m: *mut GtkTextMark) -> i32 {
    // SAFETY: a buffer and one of its marks
    unsafe {
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_mark(b, &mut it, m);
        g::gtk_text_iter_get_offset(&it)
    }
}

fn insert_of(b: *mut GtkTextBuffer) -> i32 {
    // SAFETY: a buffer
    offset_of(b, unsafe { g::gtk_text_buffer_get_insert(b) })
}

fn bound_of(b: *mut GtkTextBuffer) -> i32 {
    // SAFETY: a buffer
    offset_of(b, unsafe { g::gtk_text_buffer_get_selection_bound(b) })
}

fn select_offsets(b: *mut GtkTextBuffer, ins: i32, bound: i32) {
    // SAFETY: a buffer
    unsafe {
        let (mut a, mut e) = (iter(), iter());
        g::gtk_text_buffer_get_iter_at_offset(b, &mut a, ins);
        g::gtk_text_buffer_get_iter_at_offset(b, &mut e, bound);
        g::gtk_text_buffer_select_range(b, &a, &e);
    }
}

fn status_text(t: *mut EditorTab) -> String {
    // SAFETY: a tab with its status bar and its "label"
    unsafe {
        let label = glib::gobject_ffi::g_object_get_data((*t).status_bar.ptr().cast(), c"label".as_ptr());
        borrowed(g::gtk_label_get_text(label.cast())).unwrap_or("").to_string()
    }
}

fn controller(view: *mut GtkWidget, ty: glib::ffi::GType, phase: g::GtkPropagationPhase) -> *mut g::GtkEventController {
    let mut found: *mut g::GtkEventController = null_mut();
    // SAFETY: the view's controllers
    unsafe {
        let ctl = g::gtk_widget_observe_controllers(view);
        let mut i = 0;
        while i < gtk4::gio::ffi::g_list_model_get_n_items(ctl) && found.is_null() {
            let c = gtk4::gio::ffi::g_list_model_get_item(ctl, i) as *mut g::GtkEventController;
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), ty) != 0
                && g::gtk_event_controller_get_propagation_phase(c) == phase
            {
                found = c;
            }
            glib::gobject_ffi::g_object_unref(c.cast());
            i += 1;
        }
        glib::gobject_ffi::g_object_unref(ctl.cast());
    }
    found
}

fn st(t: *mut EditorTab) -> *mut EditorModeState {
    // SAFETY: a tab with its mode state
    unsafe { mode_state(&crate::support::editor::tab_rc(t)) }
}

// ---------------------------------------------------------------------------

fn build() {
    if no_display() {
        return;
    }
    let app = app_new();
    let b = buffer_new("one\ntwo\n");
    let t = tab_new(app, "a.c", EDITOR_MODE_NOTEPAD, b);
    // SAFETY: the tabs, views and widgets made
    unsafe {
        // The modes' state made, their bars in the container
        assert!(!mode_state(&crate::support::editor::tab_rc(t)).is_null());
        assert!(g::gtk_widget_get_parent((*st(t)).np_box.p()) == (*t).container.ptr());
        assert_ne!(g::gtk_widget_get_visible((*st(t)).np_box.p()), 0);
        assert!(lookin::editor::editor_fold::editor_fold_attached(&gtk4::glib::translate::from_glib_none::<_, gtk4::TextBuffer>(b))); // folding attached
        assert!((*t).buffer.ptr() == b);
        let view: *mut g::GtkTextView = (*t).view.ptr().cast();
        assert!(g::gtk_text_view_get_buffer(view) == b);
        #[cfg(have_gsv)]
        assert!(is_type((*t).view.ptr(), gtk_source_view_get_type()));
        assert!(g::gtk_scrolled_window_get_child((*t).scroll.ptr().cast()) == (*t).view.ptr());
        assert_ne!(g::gtk_text_view_get_editable(view), 0);
        assert_eq!(g::gtk_text_view_get_left_margin(view), PREVIEW_TEXT_PADDING_X);
        assert_eq!(g::gtk_text_view_get_right_margin(view), PREVIEW_TEXT_PADDING_X + TEXT_SCROLLBAR_CLEARANCE);
        assert_eq!(g::gtk_text_view_get_top_margin(view), PREVIEW_TEXT_PADDING_Y);
        assert_eq!(g::gtk_text_view_get_bottom_margin(view), PREVIEW_TEXT_PADDING_Y + TEXT_SCROLLBAR_CLEARANCE);
        assert!(has_class((*t).view.ptr(), "monospace"));
        assert_eq!(g::gtk_text_view_get_wrap_mode(view), g::GTK_WRAP_NONE);
        assert_eq!(diff_gutter_get_line_numbers((*t).view.ptr()), 0);
        assert_eq!(color_column_get((*t).view.ptr()), 0);
        assert!(!(*t).minimap.ptr().is_null());
        assert_ne!(g::gtk_widget_is_ancestor((*t).view.ptr(), (*t).window.ptr()), 0);
        assert_ne!(g::gtk_widget_is_ancestor((*t).minimap.ptr(), (*t).window.ptr()), 0);
        assert_ne!(g::gtk_widget_is_ancestor((*t).window.ptr(), (*t).container.ptr()), 0);
        assert!(g::gtk_widget_get_parent((*t).status_bar.ptr()) == (*t).container.ptr());
        assert!(has_class((*t).status_bar.ptr(), "editor-statusbar"));
        assert_eq!(status_text(t), "Notepad mode");
        // Its own cursor marks, the first view active
        assert!(!(*t).view_insert.ptr().is_null());
        assert!(!(*t).view_passive.get());
        assert!(crate::support::editor::raw(editor_view_active(&crate::support::editor::tab_rc(t))) == t);
        assert!(crate::support::editor::raw(editor_view_twin(app_static(app), &crate::support::editor::tab_rc(t))).is_null());
        assert!(!controller((*t).view.ptr(), g::gtk_event_controller_key_get_type(), g::GTK_PHASE_CAPTURE).is_null());
        assert!(!controller((*t).view.ptr(), g::gtk_event_controller_legacy_get_type(), g::GTK_PHASE_CAPTURE).is_null());
        // A new view watched from the start (not following the cursor)
        assert!(editor_view_scroll_watch(&crate::support::editor::tab_rc(t)).is_some());

        // Each mode's status line; preferences of new tabs
        (*app).settings_update(|s| s.wrap = 1);
        (*app).settings_update(|s| s.line_numbers = 1);
        (*app).settings_update(|s| s.color_column = 81);
        let vim = tab_new(app, "b.c", EDITOR_MODE_VIM, buffer_new(""));
        assert_eq!(status_text(vim), "VIM -- NORMAL --");
        assert_eq!(g::gtk_text_view_get_wrap_mode((*vim).view.ptr().cast()), g::GTK_WRAP_WORD_CHAR);
        assert_ne!(diff_gutter_get_line_numbers((*vim).view.ptr()), 0);
        assert_eq!(color_column_get((*vim).view.ptr()), 81);
        let emacs = tab_new(app, "c.c", EDITOR_MODE_EMACS, buffer_new(""));
        assert_eq!(status_text(emacs), "Emacs mode");
        let org = tab_new(app, "d.org", EDITOR_MODE_NOTEPAD, buffer_new(""));
        assert!(status_text(org).starts_with("Org-mode (Emacs keys)"));
        let org2 = tab_new(app, "e.txt", EDITOR_MODE_ORGMODE, buffer_new(""));
        assert!(status_text(org2).starts_with("Org-mode (Emacs keys)"));
        for x in [vim, emacs, org, org2] {
            let own = (*x).buffer.ptr();
            tab_free(app, x);
            unref(own);
        }
        tab_free(app, t);
        unref(b);
    }
}

fn split() {
    if no_display() {
        return;
    }
    let app = app_new();
    let b = buffer_new("0123456789\nabcdefghij\n");
    let a = tab_new(app, "a", EDITOR_MODE_NOTEPAD, b);
    select_offsets(b, 3, 5);
    let c = tab_new(app, "c", EDITOR_MODE_NOTEPAD, b);
    // SAFETY: the tabs, views and widgets made
    unsafe {
        // The second view is passive until focused, its marks at the cursor
        assert!((*c).view_passive.get());
        assert!(!(*a).view_passive.get());
        assert_eq!(offset_of(b, (*c).view_insert.ptr()), 3);
        assert_eq!(offset_of(b, (*c).view_bound.ptr()), 5);
        assert!(crate::support::editor::raw(editor_view_active(&crate::support::editor::tab_rc(c))) == a);
        assert!(crate::support::editor::raw(editor_view_twin(app_static(app), &crate::support::editor::tab_rc(a))) == c);
        assert!(crate::support::editor::raw(editor_view_twin(app_static(app), &crate::support::editor::tab_rc(c))) == a);
        // No view with the cursor recorded: the tab itself
        set_active(b, None);
        assert!(crate::support::editor::raw(editor_view_active(&crate::support::editor::tab_rc(c))) == c);
        set_active(b, Some(&crate::support::editor::tab_rc(a)));

        // c moves its own cursor while a has it; activated, it gets its own
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_offset(b, &mut it, 14);
        g::gtk_text_buffer_move_mark(b, (*c).view_insert.ptr(), &it);
        g::gtk_text_buffer_move_mark(b, (*c).view_bound.ptr(), &it);
        select_offsets(b, 7, 2);
        editor_view_activate(&crate::support::editor::tab_rc(c));
        assert!((*a).view_passive.get());
        assert!(!(*c).view_passive.get());
        assert!(crate::support::editor::raw(editor_view_active(&crate::support::editor::tab_rc(a))) == c);
        assert_eq!(offset_of(b, (*a).view_insert.ptr()), 7);
        assert_eq!(offset_of(b, (*a).view_bound.ptr()), 2);
        assert_eq!(insert_of(b), 14);
        assert_eq!(bound_of(b), 14);
        // Again: nothing moves (its own marks kept as they were)
        select_offsets(b, 1, 1);
        editor_view_activate(&crate::support::editor::tab_rc(c));
        assert_eq!(offset_of(b, (*a).view_insert.ptr()), 7);
        assert_eq!(offset_of(b, (*c).view_insert.ptr()), 14);
        assert!(!(*c).view_passive.get());
        assert_eq!(insert_of(b), 1);
        // Back to a: its selection again
        editor_view_activate(&crate::support::editor::tab_rc(a));
        assert_eq!(insert_of(b), 7);
        assert_eq!(bound_of(b), 2);
        assert_eq!(offset_of(b, (*c).view_insert.ptr()), 1);
        assert!((*c).view_passive.get());

        // The focus taken: activated, last focused, status updated
        let info: *mut g::GtkLabel = (*st(c)).np_info_label.p().cast();
        g::gtk_label_set_text(info, c"-".as_ptr());
        // (each focus controller of the view: the modes add theirs)
        let ctl = g::gtk_widget_observe_controllers((*c).view.ptr());
        let mut focus_ctls = 0;
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(ctl) {
            let f = gtk4::gio::ffi::g_list_model_get_item(ctl, i) as *mut g::GtkEventController;
            if glib::gobject_ffi::g_type_check_instance_is_a(f.cast(), g::gtk_event_controller_focus_get_type()) != 0
                && g::gtk_event_controller_get_propagation_phase(f) == g::GTK_PHASE_BUBBLE
            {
                glib::gobject_ffi::g_signal_emit_by_name(f.cast(), c"enter".as_ptr());
                focus_ctls += 1;
            }
            glib::gobject_ffi::g_object_unref(f.cast());
        }
        glib::gobject_ffi::g_object_unref(ctl.cast());
        assert!(focus_ctls >= 1);
        assert!(crate::support::editor::raw(editor_view_active(&crate::support::editor::tab_rc(a))) == c);
        assert!(crate::support::editor::raw((*app).last_focused()) == c);
        assert_ne!(borrowed(g::gtk_label_get_text(info)), Some("-")); // the status refreshed
        assert_eq!(insert_of(b), 1);

        // c closed while active: a takes its cursor back
        g::gtk_label_set_text(info, c"-".as_ptr());
        remove_tab(app, c);
        editor_view_release(&crate::support::editor::tab_rc(c));
        assert_eq!(borrowed(g::gtk_label_get_text(info)), Some("-"));
        assert!(crate::support::editor::raw(editor_view_active(&crate::support::editor::tab_rc(a))) == a);
        assert!(!(*a).view_passive.get());
        assert_eq!(insert_of(b), 7);
        assert_eq!(bound_of(b), 2);
        assert!((*c).view_insert.ptr().is_null());
        assert!((*c).view_bound.ptr().is_null());
        // Released, it cannot take the cursor
        editor_view_activate(&crate::support::editor::tab_rc(c));
        assert!(crate::support::editor::raw(editor_view_active(&crate::support::editor::tab_rc(a))) == a);
        assert!(!(*a).view_passive.get());
        // Twice: nothing more
        editor_view_release(&crate::support::editor::tab_rc(c));
        tab_drop(c);

        // The last view closed: no view left with the cursor
        tab_free(app, a);
        assert!(active_of(b).is_none());
        unref(b);
    }
}

/// The buffer's handlers whose data is data, blocked (counted) then
/// unblocked when unblock
fn handlers(b: *mut GtkTextBuffer, data: *mut c_void, unblock: bool) -> c_uint {
    use glib::gobject_ffi::{g_signal_handlers_block_matched, g_signal_handlers_unblock_matched, G_SIGNAL_MATCH_DATA};
    // SAFETY: a buffer
    unsafe {
        let n = g_signal_handlers_block_matched(b.cast(), G_SIGNAL_MATCH_DATA, 0, 0, null_mut(), null_mut(), data);
        if unblock {
            g_signal_handlers_unblock_matched(b.cast(), G_SIGNAL_MATCH_DATA, 0, 0, null_mut(), null_mut(), data);
        }
        n
    }
}

fn handlers_released() {
    if no_display() {
        return;
    }
    let app = app_new();
    let b = buffer_new("text\n");
    let a = tab_new(app, "a", EDITOR_MODE_NOTEPAD, b);
    let c = tab_new(app, "c", EDITOR_MODE_NOTEPAD, b);
    // SAFETY: the tabs made
    unsafe {
        let view = (*c).view.ptr();
        // mark-set and changed among those on the view (the gutter, minimap...)
        let on_view = handlers(b, view.cast(), true);
        assert!(on_view >= 2);
        let on_a = handlers(b, (*a).view.ptr().cast(), true);
        assert_eq!(on_a, on_view);
        remove_tab(app, c);
        editor_view_release(&crate::support::editor::tab_rc(c));
        assert_eq!(handlers(b, view.cast(), false), 0);
        assert_eq!(handlers(b, c.cast(), false), 0);
        // a's are still there
        assert_eq!(handlers(b, (*a).view.ptr().cast(), true), on_a);
        tab_drop(c);
        tab_free(app, a);
        unref(b);
    }
}

fn key_pressed(keys: *mut g::GtkEventController, keyval: u32, state: gdk::GdkModifierType) -> bool {
    let mut handled: glib::ffi::gboolean = 0;
    // SAFETY: a key controller; "key-pressed" takes (guint, guint,
    // GdkModifierType) and returns a gboolean
    unsafe {
        glib::gobject_ffi::g_signal_emit_by_name(keys.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0u32, state,
                                                 &mut handled);
    }
    handled != 0
}

fn pointer_down(t: *mut EditorTab) -> bool {
    // SAFETY: a tab with its view
    unsafe { !glib::gobject_ffi::g_object_get_data((*t).view.ptr().cast(), c"editor-pointer-down".as_ptr()).is_null() }
}

fn set_pointer_down(t: *mut EditorTab, down: bool) {
    // SAFETY: a tab with its view
    unsafe {
        glib::gobject_ffi::g_object_set_data((*t).view.ptr().cast(), c"editor-pointer-down".as_ptr(),
                                             if down { 1usize as *mut c_void } else { null_mut() });
    }
}

fn keys() {
    if no_display() {
        return;
    }
    let app = app_new();
    let b = buffer_new("text\n");
    let t = tab_new(app, "k", EDITOR_MODE_NOTEPAD, b);
    // SAFETY: the tab made, its widgets
    unsafe {
        let keys = controller((*t).view.ptr(), g::gtk_event_controller_key_get_type(), g::GTK_PHASE_CAPTURE);
        // Ctrl+F taken by Notepad (its find bar), Down not
        let find = (*st(t)).np_find_bar.p();
        assert!(key_pressed(keys, gdk::GDK_KEY_f as u32, gdk::GDK_CONTROL_MASK));
        assert_ne!(g::gtk_widget_get_visible(find), 0);
        assert!(!key_pressed(keys, gdk::GDK_KEY_Down as u32, 0));
        g::gtk_widget_set_visible(find, 0);
        // A key with no button down ends a press left behind; held, kept
        set_pointer_down(t, true);
        key_pressed(keys, gdk::GDK_KEY_Down as u32, gdk::GDK_BUTTON1_MASK);
        assert!(pointer_down(t));
        key_pressed(keys, gdk::GDK_KEY_Down as u32, gdk::GDK_BUTTON3_MASK);
        assert!(pointer_down(t));
        key_pressed(keys, gdk::GDK_KEY_Down as u32, gdk::GDK_CONTROL_MASK);
        assert!(!pointer_down(t));
        // A tab without app: the mode is not asked
        (*t).app = None;
        assert!(!key_pressed(keys, gdk::GDK_KEY_f as u32, gdk::GDK_CONTROL_MASK));
        assert_eq!(g::gtk_widget_get_visible(find), 0);
        (*t).app = app.as_ref();
        tab_free(app, t);
        unref(b);
    }
}

/// The cursor's place in buffer coordinates at offset k of line
fn cursor_at(t: *mut EditorTab, line: i32, k: i32) -> gdk::GdkRectangle {
    let mut c = gdk::GdkRectangle { x: 0, y: 0, width: 0, height: 0 };
    // SAFETY: a tab with its view
    unsafe {
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_line_offset((*t).buffer.ptr(), &mut it, line, k);
        g::gtk_text_view_get_cursor_locations((*t).view.ptr().cast(), &it, &mut c, null_mut());
    }
    c
}

fn place(t: *mut EditorTab, line: i32, k: i32) {
    // SAFETY: a tab
    unsafe {
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_line_offset((*t).buffer.ptr(), &mut it, line, k);
        g::gtk_text_buffer_place_cursor((*t).buffer.ptr(), &it);
    }
    wait_ms(300);
}

fn adjustment(t: *mut EditorTab, vertical: bool) -> *mut g::GtkAdjustment {
    // SAFETY: a tab with its view
    unsafe {
        let s: *mut g::GtkScrollable = (*t).view.ptr().cast();
        if vertical {
            g::gtk_scrollable_get_vadjustment(s)
        } else {
            g::gtk_scrollable_get_hadjustment(s)
        }
    }
}

fn value(t: *mut EditorTab, vertical: bool) -> f64 {
    // SAFETY: an adjustment of the view
    unsafe { g::gtk_adjustment_get_value(adjustment(t, vertical)) }
}

fn set_value(t: *mut EditorTab, vertical: bool, v: f64) {
    // SAFETY: an adjustment of the view
    unsafe { g::gtk_adjustment_set_value(adjustment(t, vertical), v) };
    wait_ms(100);
}

const LONG_LINE: i32 = 30;

fn cursor_clear() {
    if no_display() {
        return;
    }
    let app = app_new();
    let mut text = String::new();
    for i in 0..60 {
        text.push_str(&format!("line {i}"));
        if i == LONG_LINE {
            for _ in 0..40 {
                text.push_str(" long long long");
            }
        }
        text.push('\n');
    }
    let b = buffer_new(&text);
    let t = tab_new(app, "long", EDITOR_MODE_NOTEPAD, b);
    let p = tab_new(app, "passive", EDITOR_MODE_NOTEPAD, b); // a split: passive
    // SAFETY: the tabs made, their widgets
    unsafe {
        // (the modes' bars hidden: their labels, refreshed as the cursor
        // moves, would change the width of the views)
        g::gtk_widget_set_visible((*st(t)).np_box.p(), 0);
        g::gtk_widget_set_visible((*st(p)).np_box.p(), 0);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_widget_set_size_request((*t).container.ptr(), 400, 300);
        g::gtk_widget_set_size_request((*p).container.ptr(), 400, 300);
        g::gtk_box_append(bx.cast(), (*t).container.ptr());
        g::gtk_box_append(bx.cast(), (*p).container.ptr());
        let win = window(bx);
        wait_ms(300);
        let h = adjustment(t, false);
        let pad_right = (PREVIEW_TEXT_PADDING_X + TEXT_SCROLLBAR_CLEARANCE) as f64;
        let hp = g::gtk_adjustment_get_page_size(h);
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_line(b, &mut it, LONG_LINE);
        let len = g::gtk_text_iter_get_chars_in_line(&it) - 1;

        // The end of the long line: its right side clear of the scrollbar,
        // within the adjustment's range
        place(t, LONG_LINE, len);
        let c = cursor_at(t, LONG_LINE, len);
        let hv = value(t, false);
        let max = g::gtk_adjustment_get_upper(h) - hp;
        assert!(hv > 0.0);
        assert!(hv <= max);
        assert_eq!(hv, max.min(c.x as f64 + c.width.max(2) as f64 + pad_right - hp));
        // The passive view stays where it is
        assert_eq!(value(p, false), 0.0);
        // Typed there: the same
        g::gtk_text_buffer_insert_at_cursor(b, c" more".as_ptr(), -1);
        wait_ms(300);
        assert_eq!(value(p, false), 0.0);
        assert!(value(t, false) > 0.0);

        // Back to the line start: the line start shown with its padding
        place(t, LONG_LINE + 1, 0);
        assert_eq!(value(t, false), g::gtk_adjustment_get_lower(h));

        // A place that fits in the page, but not with its padding: scrolled
        // by the difference
        let mut fit = -1;
        let mut k = 0;
        while k < len && fit < 0 {
            let r = cursor_at(t, LONG_LINE, k);
            let right = (r.x + r.width.max(2)) as f64;
            if right <= hp && right + pad_right > hp {
                fit = k;
            }
            k += 1;
        }
        assert!(fit >= 0);
        place(t, LONG_LINE, fit);
        let c = cursor_at(t, LONG_LINE, fit);
        assert_eq!(value(t, false), c.x as f64 + c.width.max(2) as f64 + pad_right - hp);

        // Left of the page (scrolled to the line end): its left padding kept
        place(t, LONG_LINE, len);
        let hv = value(t, false);
        let mut left = -1;
        let mut k = len;
        while k > 0 && left < 0 {
            let r = cursor_at(t, LONG_LINE, k);
            if (r.x as f64) < hv - 50.0 && r.x as f64 > hp {
                left = k;
            }
            k -= 1;
        }
        assert!(left > 0);
        place(t, LONG_LINE, left);
        let c = cursor_at(t, LONG_LINE, left);
        assert_eq!(value(t, false), (c.x - PREVIEW_TEXT_PADDING_X) as f64);

        // Below and above the page: the padding kept under and over it
        set_value(t, true, 0.0);
        place(t, 59, 0);
        let c = cursor_at(t, 59, 0);
        let v = adjustment(t, true);
        let vmax = g::gtk_adjustment_get_upper(v) - g::gtk_adjustment_get_page_size(v);
        assert_eq!(
            value(t, true),
            vmax.min((c.y + c.height + PREVIEW_TEXT_PADDING_Y + TEXT_SCROLLBAR_CLEARANCE) as f64
                - g::gtk_adjustment_get_page_size(v))
        );
        place(t, 20, 0);
        let c = cursor_at(t, 20, 0);
        assert_eq!(value(t, true), (c.y - PREVIEW_TEXT_PADDING_Y) as f64);

        // Placed with the mouse (a button down): the view left where it is
        set_value(t, false, 0.0);
        set_pointer_down(t, true);
        place(t, LONG_LINE, len);
        assert_eq!(value(t, false), 0.0);
        set_pointer_down(t, false);
        g::gtk_window_destroy(win.cast());
        tab_free(app, p);
        tab_free(app, t);
        unref(b);
    }
}

unsafe extern "C" fn count_value_changed(_adj: *mut g::GtkAdjustment, data: *mut c_void) {
    *(data as *mut i32) += 1;
}

fn revalidate_queued(t: *mut EditorTab) -> bool {
    // SAFETY: a tab with its view
    unsafe { !glib::gobject_ffi::g_object_get_data((*t).view.ptr().cast(), c"editor-revalidate".as_ptr()).is_null() }
}

fn revalidate() {
    if no_display() {
        return;
    }
    let app = app_new();
    let b = buffer_new("a\nb\n");
    let t = tab_new(app, "r", EDITOR_MODE_NOTEPAD, b);
    // SAFETY: the tab made, its widgets; the counter alive while connected
    unsafe {
        let win = window((*t).container.ptr());
        wait_ms(100);
        let v = adjustment(t, true);
        let mut changed = 0i32;
        let handler: unsafe extern "C" fn(*mut g::GtkAdjustment, *mut c_void) = count_value_changed;
        let id = glib::gobject_ffi::g_signal_connect_data(
            v.cast(), c"value-changed".as_ptr(), Some(std::mem::transmute::<_, unsafe extern "C" fn()>(handler)),
            (&mut changed as *mut i32).cast(), None, 0);
        // Queued once however many times asked
        editor_view_queue_revalidate((*t).view.ptr());
        editor_view_queue_revalidate((*t).view.ptr());
        assert!(revalidate_queued(t));
        wait_ms(100);
        assert_eq!(changed, 1);
        assert!(!revalidate_queued(t));
        // Asked again later: again
        editor_view_queue_revalidate((*t).view.ptr());
        wait_ms(100);
        assert_eq!(changed, 2);
        // An edit queues one
        g::gtk_text_buffer_insert_at_cursor(b, c"x".as_ptr(), -1);
        assert!(revalidate_queued(t));
        wait_ms(100);
        assert!(changed >= 3);
        assert!(!revalidate_queued(t));
        glib::gobject_ffi::g_signal_handler_disconnect(v.cast(), id);
        g::gtk_window_destroy(win.cast());
        tab_free(app, t);
        unref(b);
    }
}

fn watch_of(t: *mut EditorTab) -> Option<Rc<ScrollWatch>> {
    editor_view_scroll_watch(&crate::support::editor::tab_rc(t))
}

fn wait_watch_ended(t: *mut EditorTab) {
    let end = Instant::now() + Duration::from_secs(8);
    while watch_of(t).is_some() && Instant::now() < end {
        // SAFETY: the default main context
        unsafe { glib::ffi::g_main_context_iteration(null_mut(), 0) };
    }
    assert!(watch_of(t).is_none());
}

fn visible_rect(t: *mut EditorTab) -> gdk::GdkRectangle {
    let mut r = gdk::GdkRectangle { x: 0, y: 0, width: 0, height: 0 };
    // SAFETY: a tab with its view
    unsafe { g::gtk_text_view_get_visible_rect((*t).view.ptr().cast(), &mut r) };
    r
}

/// The view scrolled to y while its adjustment says 0 (GtkTextView lost
/// track of it)
fn desync(t: *mut EditorTab, y: f64) {
    use glib::gobject_ffi::{g_signal_handlers_block_matched, g_signal_handlers_unblock_matched, G_SIGNAL_MATCH_DATA};
    let v = adjustment(t, true);
    set_value(t, true, y);
    // SAFETY: the view's adjustment
    unsafe {
        let view = (*t).view.ptr().cast();
        g_signal_handlers_block_matched(v.cast(), G_SIGNAL_MATCH_DATA, 0, 0, null_mut(), null_mut(), view);
        g::gtk_adjustment_set_value(v, 0.0);
        g_signal_handlers_unblock_matched(v.cast(), G_SIGNAL_MATCH_DATA, 0, 0, null_mut(), null_mut(), view);
    }
    assert!(visible_rect(t).y > 100);
}

/// Where the cursor's line is in the page, 0 to 1
fn cursor_in_page(t: *mut EditorTab) -> f64 {
    // SAFETY: a tab with its view
    unsafe {
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_mark((*t).buffer.ptr(), &mut it, g::gtk_text_buffer_get_insert((*t).buffer.ptr()));
        let (mut y, mut h) = (0, 0);
        g::gtk_text_view_get_line_yrange((*t).view.ptr().cast(), &it, &mut y, &mut h);
        let r = visible_rect(t);
        (y - r.y) as f64 / r.height as f64
    }
}

unsafe extern "C" fn count_tick(_w: *mut GtkWidget, _clock: *mut gdk::GdkFrameClock, data: *mut c_void) -> c_int {
    *(data as *mut i32) += 1;
    glib::ffi::GTRUE
}

fn watch(t: *mut EditorTab, follow: bool) {
    editor_view_watch_scroll(&crate::support::editor::tab_rc(t), follow);
}

fn watch_scroll() {
    if no_display() {
        return;
    }
    let app = app_new();
    let mut text = String::new();
    for i in 0..300 {
        text.push_str(&format!("line {i}\n"));
    }
    let b = buffer_new(&text);
    let t = tab_new(app, "w", EDITOR_MODE_NOTEPAD, b);
    let w = watch_of(t).expect("watched");
    // SAFETY: the tab made, its widgets
    unsafe {
        assert!(!w.follow_cursor.get());
        // Following the cursor, kept when asked again without
        w.frames.set(7);
        watch(t, true);
        assert!(watch_of(t).is_some_and(|x| Rc::ptr_eq(&x, &w)));
        assert_eq!(w.frames.get(), 0);
        assert!(w.follow_cursor.get());
        watch(t, false);
        assert!(w.follow_cursor.get());
        drop(w);
        // No view: nothing
        let view = (*t).view.ptr();
        (*t).view.clear();
        watch(t, false);
        (*t).view.set_ptr(view);

        // Shown: watched for its first 60 frames, then left
        g::gtk_widget_set_size_request((*t).container.ptr(), 300, 300);
        let win = window((*t).container.ptr());
        let mut frames = 0i32;
        g::gtk_widget_add_tick_callback((*t).view.ptr(), Some(count_tick), (&mut frames as *mut i32).cast(), None);
        wait_watch_ended(t);
        assert!(frames >= 55);

        // Lost track of: put back on the cursor (at the top: the view back
        // at the start)
        place(t, 0, 0);
        desync(t, 1500.0);
        watch(t, false);
        assert!(watch_of(t).is_some_and(|w| !w.follow_cursor.get()));
        wait_ms(300);
        assert!(visible_rect(t).y <= 0); // (its top margin above)
        wait_watch_ended(t);
        // The cursor in the middle of the text: in the middle of the page,
        // or at a third when following the cursor
        place(t, 150, 0);
        desync(t, 3000.0);
        watch(t, false);
        wait_ms(300);
        assert!((cursor_in_page(t) - 0.5).abs() < 0.08);
        wait_watch_ended(t);
        // (a cursor at 0.4 of a page from the top: at the top unless
        // aligned at a third)
        let page = visible_rect(t);
        let mut it = iter();
        g::gtk_text_view_get_line_at_y((*t).view.ptr().cast(), &mut it, (0.4 * page.height as f64) as i32, null_mut());
        g::gtk_text_buffer_place_cursor(b, &it);
        wait_ms(300);
        desync(t, 3000.0);
        watch(t, true);
        wait_ms(300);
        assert!((cursor_in_page(t) - 0.3).abs() < 0.05);
        wait_watch_ended(t);

        // Following the cursor: an off-screen cursor brought back; else not
        place(t, 150, 0);
        set_value(t, true, 0.0);
        watch(t, false);
        wait_ms(300);
        assert_eq!(value(t, true), 0.0);
        watch(t, true);
        wait_ms(300);
        assert!((cursor_in_page(t) - 0.3).abs() < 0.08);
        g::gtk_window_destroy(win.cast());
        tab_free(app, t);
        unref(b);
    }
}
