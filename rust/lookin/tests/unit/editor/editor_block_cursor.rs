//! editor_block_cursor: the block cursor tag on the character under
//! the cursor (above the other tags), the line-end box instead at a line
//! end and the end, the CSS class, a passive split view leaving the tag
//! alone, off removing the tag and hiding the box, the tag following the
//! cursor and edits (one under the cursor deleted too), raised above a
//! later tag, the box one character wide and placed for 12 frames (hidden
//! on the next one when made passive), the handlers connected once, free
//! stopping the frames and detaching the view.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::editor::tag_ranges;
use crate::support::gui::{has_class, visible, window};
use crate::support::mode_state::Planted;
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::{ScrolledWindow, TextBuffer, TextTag, TextView, Widget, Window};
use lookin::core::app_types::{EditorTab, Tab};
use lookin::editor::editor_block_cursor::{emacs_block_cursor_free, emacs_block_cursor_handlers, emacs_block_cursor_set};
use lookin::editor::editor_defs::EDITOR_MODE_EMACS;

pub const SUITE: Suite = Suite {
    name: "editor_block_cursor",
    display: true,
    cases: &[("block", block)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct World {
    tab: Tab,
    st: Planted,
    win: Window,
    view: TextView,
    buffer: TextBuffer,
}

fn world_init(text: &str) -> World {
    let (tab, st) = (EditorTab::new_tab(), Planted::new());
    let buffer = TextBuffer::new(None);
    buffer.set_text(text);
    tab.buffer.set(Some(&buffer));
    st.reset(&tab);
    st.plant(&tab);
    tab.mode.set(EDITOR_MODE_EMACS);
    let view = TextView::with_buffer(&buffer);
    tab.view.set(Some(view.upcast_ref()));
    let scroll = ScrolledWindow::new();
    scroll.set_child(Some(&view));
    scroll.set_size_request(300, 200);
    let win = window(&scroll);
    spin(50);
    World { tab, st, win, view, buffer }
}

fn world_clear(w: World) {
    emacs_block_cursor_free(&w.tab);
    w.win.destroy();
    spin(20);
}

fn place(b: &TextBuffer, offset: i32) {
    b.place_cursor(&b.iter_at_offset(offset));
}

fn block_tag(b: &TextBuffer) -> TextTag {
    b.tag_table().lookup("emacs_block_cursor").expect("the block's tag")
}

/// The box shown at a line end
fn eol(w: &World) -> Widget {
    w.st.emacs_block_eol.clone().expect("the box")
}

/// The offsets the block tag covers are want, "[s e]" (empty: none)
#[track_caller]
fn check_tagged(b: &TextBuffer, want: &str) {
    assert_eq!(tag_ranges(b, "emacs_block_cursor"), want);
}

fn top_priority(b: &TextBuffer) -> i32 {
    b.tag_table().size() - 1
}

fn block() {
    if no_display() {
        return;
    }
    let w = world_init("abc\ndef");
    let b = &w.buffer;
    b.create_tag(Some("other"), &[("weight", &700i32)]);
    place(b, 1);
    emacs_block_cursor_set(&w.tab, 1);
    assert_ne!(w.st.emacs_block_on, 0);
    assert!(has_class(&w.view, "emacs-block-cursor"));
    assert!(w.st.emacs_block_view.as_ref().and_then(|v| v.upgrade()).as_ref() == Some(w.view.upcast_ref()));
    check_tagged(b, "[1 2]");
    let tag = block_tag(b);
    assert_eq!(tag.priority(), top_priority(b));
    // The cursor moves: the tag follows
    place(b, 5);
    check_tagged(b, "[5 6]");
    // At a line end: the box instead
    place(b, 3);
    assert_ne!(w.st.emacs_block_tick, 0); // placed again over the next frames
    spin(50);
    check_tagged(b, "");
    let eol = eol(&w);
    assert!(visible(&eol));
    assert!(has_class(&eol, "emacs-block-cursor-eol"));
    assert!(!eol.can_target());
    let (bw, bh) = eol.size_request();
    let (mw, mh) = w.view.create_pango_layout(Some("M")).pixel_size();
    assert_eq!(bw, mw.max(2)); // one character wide
    assert!(bh >= mh);
    // Settled after 12 frames
    spin(600);
    assert_eq!(w.st.emacs_block_tick, 0);
    assert_eq!(w.st.emacs_block_frames, 12);
    // Made passive while placing: hidden on the next frame
    place(b, 7);
    w.tab.view_passive.set(true);
    spin(100);
    assert!(!visible(self::eol(&w)));
    w.tab.view_passive.set(false);
    // At the end too
    place(b, 7);
    assert!(visible(self::eol(&w)));
    // Mid-line again: box hidden, the tag back
    place(b, 0);
    assert!(!visible(self::eol(&w)));
    check_tagged(b, "[0 1]");
    // Another tag: the block tag raised above it when placed again
    b.create_tag(Some("later"), &[("style", &gtk4::pango::Style::Italic)]);
    place(b, 1);
    place(b, 0);
    assert_eq!(tag.priority(), top_priority(b));
    // The character under the cursor deleted (the cursor does not
    // move): the next one tagged
    b.delete(&mut b.start_iter(), &mut b.iter_at_offset(1));
    check_tagged(b, "[0 1]");
    b.insert(&mut b.start_iter(), "a");
    place(b, 0);
    // An edit: placed again
    b.insert(&mut b.start_iter(), "zz");
    check_tagged(b, "[2 3]");
    // A passive view leaves the buffer's tag alone (the active view's)
    // and hides its box
    w.tab.view_passive.set(true);
    place(b, 3);
    check_tagged(b, "[2 3]");
    assert!(!visible(self::eol(&w)));
    w.tab.view_passive.set(false);
    place(b, 4);
    check_tagged(b, "[4 5]");
    // Off: no tag, no class, no box
    emacs_block_cursor_set(&w.tab, 0);
    check_tagged(b, "");
    assert!(!has_class(&w.view, "emacs-block-cursor"));
    place(b, 5);
    check_tagged(b, "");
    assert!(!visible(self::eol(&w)));
    // Set again: the buffer's handlers connected once
    emacs_block_cursor_set(&w.tab, 1);
    emacs_block_cursor_set(&w.tab, 1);
    assert_eq!(emacs_block_cursor_handlers(&w.tab), 2);
    // Free while placing: the frames stop
    spin(300);
    assert_eq!(w.st.emacs_block_tick, 0);
    place(b, b.char_count());
    assert_ne!(w.st.emacs_block_tick, 0);
    emacs_block_cursor_free(&w.tab);
    assert_eq!(w.st.emacs_block_tick, 0);
    assert!(w.st.emacs_block_view.is_none());
    assert_eq!(emacs_block_cursor_handlers(&w.tab), 0); // the view forgot the tab
    emacs_block_cursor_free(&w.tab);
    world_clear(w);
}
