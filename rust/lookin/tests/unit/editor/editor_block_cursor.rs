//! editor_block_cursor and the Rust mirror of EditorModeState
//! (editor_modes_private.rs): the block cursor tag on the character under
//! the cursor (above the other tags), the line-end box instead at a line
//! end and the end, the CSS class, a passive split view leaving the tag
//! alone, off removing the tag and hiding the box, the tag following the
//! cursor and edits (one under the cursor deleted too), raised above a
//! later tag, the box one character wide and placed for 12 frames (hidden
//! on the next one when made passive), the handlers connected once, free
//! stopping the frames and detaching the view.
//!
//! The C test compared every field's offset with the C header's
//! (offsetof()); the C structure is gone with the C modules, so the layout
//! case checks editor_mode_state_rust_offset() against the Rust structure's
//! own offsets, the number of fields and the size.

use crate::support::display::{no_display, window};
use crate::support::text::{iter, set_text};
use crate::support::widget_tree::{has_class, unref};
use crate::support::{cstr, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::{GtkTextBuffer, GtkWidget};
use lookin::core::app_types::EditorTab;
use lookin::editor::editor_block_cursor::{emacs_block_cursor_free, emacs_block_cursor_set};
use lookin::editor::editor_defs::EDITOR_MODE_EMACS;
use lookin::editor::editor_modes_private::{editor_mode_state_rust_fields, editor_mode_state_rust_offset, EditorModeState};
use std::mem::{offset_of, size_of};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "editor_block_cursor",
    display: true,
    cases: &[("layout", layout), ("block", block)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn layout() {
    let mut n = 0usize;
    macro_rules! f {
        ($($f:ident),* $(,)?) => {$(
            let name = cstr(stringify!($f));
            // SAFETY: a C string
            assert_eq!(unsafe { editor_mode_state_rust_offset(name.as_ptr()) }, offset_of!(EditorModeState, $f) as isize);
            n += 1;
        )*};
    }
    f!(tab, app, tags_initialized, np_box, np_find_bar, np_find_entry, np_replace_entry, np_replace_box,
       np_file_label, np_status_label, np_info_label, np_save_bar, np_save_entry, np_goto_bar, np_goto_entry,
       np_chord_k, np_ms, np_me, np_origin, np_setting, np_replacing, emacs_box, emacs_modeline, emacs_ml_status,
       emacs_ml_bufname, emacs_ml_modes, emacs_ml_pos, emacs_ml_linecol, emacs_ml_vc, emacs_minibuffer,
       emacs_mb_prompt, emacs_mb_entry, emacs_mb_echo, emacs_prefix, emacs_mini_mode, emacs_mark_active, emacs_mark,
       emacs_last_search, emacs_qr_find, emacs_qr_rep, emacs_qr_count, emacs_search_start_mark, emacs_is_steps,
       emacs_is_origin, emacs_is_ms, emacs_is_me, emacs_is_has, emacs_is_failing, emacs_is_wrapped,
       emacs_is_forward, emacs_is_setting, emacs_block_on, emacs_block_eol, emacs_block_view, emacs_block_tick,
       emacs_block_frames, emacs_prompt_cb, emacs_prompt_data, emacs_completions, emacs_complete_word,
       emacs_universal_arg, emacs_last_set_mark, emacs_recenter_step, emacs_auto_revert, org_prefix, org_revealing,
       vim_box, vim_statusline, vim_sl_mode, vim_sl_file, vim_sl_ruler, vim_sl_info, vim_commandline, vim_cl_prompt,
       vim_cl_entry, vim_cl_echo, vim_sl_showcmd, vim, vim_cl_setting, vim_cl_ctrl_r, vim_echo_sticky, vim_ctrl_w,
       vim_hist_prefix, vim_wild_label, vim_wild, vim_wild_orig, vim_wild_at, vim_wild_index, vim_wild_first,
       vim_cursor_placed, diag_shown);
    assert_eq!(n, editor_mode_state_rust_fields());
    // SAFETY: NULL or a C string
    unsafe {
        assert_eq!(editor_mode_state_rust_offset(null()), size_of::<EditorModeState>() as isize);
        assert_eq!(editor_mode_state_rust_offset(c"nope".as_ptr()), -1);
    }
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        // SAFETY: the default main context
        if unsafe { glib::ffi::g_main_context_iteration(null_mut(), 0) } == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[repr(C)]
struct World {
    tab: EditorTab,
    st: EditorModeState,
    win: *mut GtkWidget,
}

fn world_init(text: &str) -> Box<World> {
    // SAFETY: zeroed is how the C test made it (memset): NULL pointers,
    // zero numbers; GTK started
    unsafe {
        let mut w: Box<World> = Box::new(std::mem::zeroed());
        w.tab.buffer = g::gtk_text_buffer_new(null_mut());
        set_text(w.tab.buffer, text);
        w.tab.mode_state = (&mut w.st as *mut EditorModeState).cast();
        w.st.tab = &mut w.tab;
        w.tab.mode = EDITOR_MODE_EMACS;
        w.tab.view = g::gtk_text_view_new_with_buffer(w.tab.buffer);
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), w.tab.view);
        g::gtk_widget_set_size_request(scroll, 300, 200);
        w.win = window(scroll);
        spin(50);
        w
    }
}

fn world_clear(mut w: Box<World>) {
    // SAFETY: the world's tab, buffer and window
    unsafe {
        emacs_block_cursor_free(&mut w.tab);
        glib::gobject_ffi::g_signal_handlers_disconnect_matched(
            w.tab.buffer.cast(), glib::gobject_ffi::G_SIGNAL_MATCH_DATA, 0, 0, null_mut(), null_mut(),
            (&mut w.tab as *mut EditorTab).cast());
        g::gtk_window_destroy(w.win.cast());
        spin(20);
        unref(w.tab.buffer);
    }
}

fn place(b: *mut GtkTextBuffer, offset: i32) {
    // SAFETY: a buffer
    unsafe {
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_offset(b, &mut it, offset);
        g::gtk_text_buffer_place_cursor(b, &it);
    }
}

fn block_tag(b: *mut GtkTextBuffer) -> *mut g::GtkTextTag {
    // SAFETY: a buffer
    unsafe { g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(b), c"emacs_block_cursor".as_ptr()) }
}

/// The offsets the block tag covers, as "s-e" (empty: none)
fn tagged(b: *mut GtkTextBuffer) -> String {
    let mut s = String::new();
    let tag = block_tag(b);
    if !tag.is_null() {
        // SAFETY: a buffer and its tag
        unsafe {
            let mut it = iter();
            g::gtk_text_buffer_get_start_iter(b, &mut it);
            loop {
                if g::gtk_text_iter_starts_tag(&it, tag) != 0 {
                    let mut e = it;
                    g::gtk_text_iter_forward_to_tag_toggle(&mut e, tag);
                    s.push_str(&format!("{}-{}", g::gtk_text_iter_get_offset(&it), g::gtk_text_iter_get_offset(&e)));
                }
                if g::gtk_text_iter_forward_char(&mut it) == 0 {
                    break;
                }
            }
        }
    }
    s
}

#[track_caller]
fn check_tagged(b: *mut GtkTextBuffer, want: &str) {
    assert_eq!(tagged(b), want);
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn top_priority(b: *mut GtkTextBuffer) -> i32 {
    // SAFETY: a buffer
    unsafe { g::gtk_text_tag_table_get_size(g::gtk_text_buffer_get_tag_table(b)) - 1 }
}

fn block() {
    if no_display() {
        return;
    }
    let mut w = world_init("abc\ndef");
    let b = w.tab.buffer;
    // SAFETY: the world's tab, buffer, view and widgets
    unsafe {
        g::gtk_text_buffer_create_tag(b, c"other".as_ptr(), c"weight".as_ptr(), 700i32, null::<i8>());
        place(b, 1);
        emacs_block_cursor_set(&mut w.tab, 1);
        assert_ne!(w.st.emacs_block_on, 0);
        assert!(has_class(w.tab.view, "emacs-block-cursor"));
        assert!(w.st.emacs_block_view == w.tab.view);
        check_tagged(b, "1-2");
        let tag = block_tag(b);
        assert_eq!(g::gtk_text_tag_get_priority(tag), top_priority(b));
        // The cursor moves: the tag follows
        place(b, 5);
        check_tagged(b, "5-6");
        // At a line end: the box instead
        place(b, 3);
        assert_ne!(w.st.emacs_block_tick, 0); // placed again over the next frames
        spin(50);
        check_tagged(b, "");
        let eol = w.st.emacs_block_eol;
        assert!(!eol.is_null());
        assert!(visible(eol));
        assert!(has_class(eol, "emacs-block-cursor-eol"));
        assert_eq!(g::gtk_widget_get_can_target(eol), 0);
        let (mut bw, mut bh) = (0, 0);
        g::gtk_widget_get_size_request(eol, &mut bw, &mut bh);
        let m = g::gtk_widget_create_pango_layout(w.tab.view, c"M".as_ptr());
        let (mut mw, mut mh) = (0, 0);
        gtk4::pango::ffi::pango_layout_get_pixel_size(m, &mut mw, &mut mh);
        glib::gobject_ffi::g_object_unref(m.cast());
        assert_eq!(bw, mw.max(2)); // one character wide
        assert!(bh >= mh);
        // Settled after 12 frames
        spin(600);
        assert_eq!(w.st.emacs_block_tick, 0);
        assert_eq!(w.st.emacs_block_frames, 12);
        // Made passive while placing: hidden on the next frame
        place(b, 7);
        w.tab.view_passive = 1;
        spin(100);
        assert!(!visible(w.st.emacs_block_eol));
        w.tab.view_passive = 0;
        // At the end too
        place(b, 7);
        assert!(visible(w.st.emacs_block_eol));
        // Mid-line again: box hidden, the tag back
        place(b, 0);
        assert!(!visible(w.st.emacs_block_eol));
        check_tagged(b, "0-1");
        // Another tag: the block tag raised above it when placed again
        g::gtk_text_buffer_create_tag(b, c"later".as_ptr(), c"style".as_ptr(), gtk4::pango::ffi::PANGO_STYLE_ITALIC,
                                      null::<i8>());
        place(b, 1);
        place(b, 0);
        assert_eq!(g::gtk_text_tag_get_priority(tag), top_priority(b));
        // The character under the cursor deleted (the cursor does not
        // move): the next one tagged
        let (mut it, mut e) = (iter(), iter());
        g::gtk_text_buffer_get_iter_at_offset(b, &mut it, 0);
        g::gtk_text_buffer_get_iter_at_offset(b, &mut e, 1);
        g::gtk_text_buffer_delete(b, &mut it, &mut e);
        check_tagged(b, "0-1");
        g::gtk_text_buffer_get_start_iter(b, &mut it);
        g::gtk_text_buffer_insert(b, &mut it, c"a".as_ptr(), -1);
        place(b, 0);
        // An edit: placed again
        g::gtk_text_buffer_get_start_iter(b, &mut it);
        g::gtk_text_buffer_insert(b, &mut it, c"zz".as_ptr(), -1);
        check_tagged(b, "2-3");
        // A passive view leaves the buffer's tag alone (the active view's)
        // and hides its box
        w.tab.view_passive = 1;
        place(b, 3);
        check_tagged(b, "2-3");
        assert!(!visible(w.st.emacs_block_eol));
        w.tab.view_passive = 0;
        place(b, 4);
        check_tagged(b, "4-5");
        // Off: no tag, no class, no box
        emacs_block_cursor_set(&mut w.tab, 0);
        check_tagged(b, "");
        assert!(!has_class(w.tab.view, "emacs-block-cursor"));
        place(b, 5);
        check_tagged(b, "");
        assert!(!visible(w.st.emacs_block_eol));
        // Set again: the buffer's handlers connected once
        emacs_block_cursor_set(&mut w.tab, 1);
        emacs_block_cursor_set(&mut w.tab, 1);
        let data = (&mut w.tab as *mut EditorTab).cast();
        let n = glib::gobject_ffi::g_signal_handlers_block_matched(
            b.cast(), glib::gobject_ffi::G_SIGNAL_MATCH_DATA, 0, 0, null_mut(), null_mut(), data);
        glib::gobject_ffi::g_signal_handlers_unblock_matched(
            b.cast(), glib::gobject_ffi::G_SIGNAL_MATCH_DATA, 0, 0, null_mut(), null_mut(), data);
        assert_eq!(n, 2);
        // Free while placing: the frames stop
        spin(300);
        assert_eq!(w.st.emacs_block_tick, 0);
        place(b, g::gtk_text_buffer_get_char_count(b));
        assert_ne!(w.st.emacs_block_tick, 0);
        emacs_block_cursor_free(&mut w.tab);
        assert_eq!(w.st.emacs_block_tick, 0);
        assert!(w.st.emacs_block_view.is_null());
        assert!(glib::gobject_ffi::g_object_get_data(w.tab.view.cast(), c"emacs-block-cursor-tab".as_ptr()).is_null());
        emacs_block_cursor_free(&mut w.tab);
    }
    world_clear(w);
}
