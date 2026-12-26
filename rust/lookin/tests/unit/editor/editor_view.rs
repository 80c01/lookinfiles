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

use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::editor::{buffer, is_tab, list_push, list_remove, source_buffer, view};
use crate::support::gui::{blocked, controllers, emit, has_class, key_to, label_text, visible, window};
use crate::support::{fake_lsp, iterate, setenv, Suite};
use gtk4::gdk::{ffi as gd, Rectangle};
use gtk4::glib::ControlFlow;
use gtk4::prelude::*;
use gtk4::{
    Adjustment, EventControllerFocus, EventControllerKey, EventControllerLegacy, Label, PropagationPhase, TextBuffer,
    TextMark, WrapMode,
};
use lookin::core::app_types::{App, Tab};
use lookin::core::app_types::{PREVIEW_TEXT_PADDING_X, PREVIEW_TEXT_PADDING_Y, TEXT_SCROLLBAR_CLEARANCE};
use lookin::core::view_modes::EditorMode;
use lookin::editor::editor_fold::editor_fold_attached;
use lookin::editor::editor_modes::editor_modes_free_tab;
use lookin::editor::editor_modes_private::{mode_state, ModeState};
use lookin::editor::editor_view::{
    active_of, editor_view_activate, editor_view_active, editor_view_build, editor_view_queue_revalidate,
    editor_view_release, editor_view_scroll_watch, editor_view_twin, editor_view_watch_scroll, set_active, ScrollWatch,
};
use lookin::gtk_glue::{disconnect_handlers_of, get_data_ptr, set_data_ptr};
use lookin::widgets::{color_column, diff_gutter};
use std::cell::Cell;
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

/// A tab made, its container and its buffer
type Held = (std::rc::Weak<lookin::core::app_types::EditorTab>, gtk4::Widget, TextBuffer);

thread_local! {
    /// The containers and the buffers of the tabs, until tab_drop()
    static HELD: std::cell::RefCell<Vec<Held>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(None, None);
}

fn fini() {
    fake_lsp::cleanup();
}

fn buffer_new(text: &str) -> TextBuffer {
    let b = source_buffer();
    b.set_text(text);
    b
}

fn tab_new(app: App, name: &str, mode: EditorMode, b: &TextBuffer) -> Tab {
    let t = crate::support::editor::tab_new(app, None);
    t.name.set(Some(name.as_bytes()));
    t.mode.set(mode);
    let container = editor_view_build(app, &t, b);
    HELD.with_borrow_mut(|h| h.push((Rc::downgrade(&t), container, b.clone())));
    list_push(&app.editors, &t);
    t
}

fn tab_drop(t: &Tab) {
    HELD.with_borrow_mut(|h| h.retain(|(tab, ..)| !tab.ptr_eq(&Rc::downgrade(t))));
    editor_modes_free_tab(t);
    t.name.clear();
}

fn remove_tab(app: App, t: &Tab) {
    list_remove(&app.editors, t);
}

fn tab_free(app: App, t: Tab) {
    remove_tab(app, &t);
    editor_view_release(&t);
    tab_drop(&t);
}

fn wait_ms(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        iterate(false);
    }
}

fn offset_of(b: &TextBuffer, m: &TextMark) -> i32 {
    b.iter_at_mark(m).offset()
}

fn insert_of(b: &TextBuffer) -> i32 {
    offset_of(b, &b.get_insert())
}

fn bound_of(b: &TextBuffer) -> i32 {
    offset_of(b, &b.selection_bound())
}

fn select_offsets(b: &TextBuffer, ins: i32, bound: i32) {
    b.select_range(&b.iter_at_offset(ins), &b.iter_at_offset(bound));
}

fn status_text(t: &Tab) -> String {
    let bar = t.status_bar.get().expect("a status bar");
    crate::support::gui::all_of::<Label>(bar)[0].text().into()
}

fn capture<T: IsA<gtk4::EventController> + IsA<gtk4::glib::Object>>(t: &Tab) -> Option<T> {
    controllers::<T>(view(t)).into_iter().find(|c| c.propagation_phase() == PropagationPhase::Capture)
}

fn st(t: &Tab) -> ModeState {
    mode_state(t).expect("a mode state")
}

fn np_box(t: &Tab) -> gtk4::Box {
    st(t).borrow().np_box.clone().expect("Notepad's bars")
}

/// w is in ancestor
fn within(w: &gtk4::Widget, ancestor: &gtk4::Widget) -> bool {
    w.is_ancestor(ancestor)
}

// ---------------------------------------------------------------------------

fn build() {
    if no_display() {
        return;
    }
    let app = app_new();
    let b = &buffer_new("one\ntwo\n");
    let t = tab_new(app, "a.c", EditorMode::Notepad, b);
    // The modes' state made, their bars in the container
    assert_eq!(np_box(&t).parent(), t.container.get());
    assert!(visible(np_box(&t)));
    assert!(editor_fold_attached(b)); // folding attached
    assert_eq!(t.buffer.get().as_ref(), Some(b));
    let v = view(&t);
    assert_eq!(v.buffer(), *b);
    #[cfg(have_gsv)]
    assert!(v.type_().is_a(gtk4::glib::Type::from_name("GtkSourceView").unwrap()));
    assert_eq!(t.scroll.get().unwrap().child().as_ref(), Some(v.upcast_ref()));
    assert!(v.is_editable());
    assert_eq!(v.left_margin(), PREVIEW_TEXT_PADDING_X);
    assert_eq!(v.right_margin(), PREVIEW_TEXT_PADDING_X + TEXT_SCROLLBAR_CLEARANCE);
    assert_eq!(v.top_margin(), PREVIEW_TEXT_PADDING_Y);
    assert_eq!(v.bottom_margin(), PREVIEW_TEXT_PADDING_Y + TEXT_SCROLLBAR_CLEARANCE);
    assert!(has_class(&v, "monospace"));
    assert_eq!(v.wrap_mode(), WrapMode::None);
    assert!(!diff_gutter::line_numbers(&v));
    assert_eq!(color_column::get(&v), 0);
    let (container, area) = (t.container.get().unwrap(), t.window.get().unwrap());
    assert!(within(v.upcast_ref(), &area));
    assert!(within(&t.minimap.get().expect("a minimap"), &area));
    assert!(within(&area, &container));
    let status = t.status_bar.get().unwrap();
    assert_eq!(status.parent().as_ref(), Some(&container));
    assert!(has_class(&status, "editor-statusbar"));
    assert_eq!(status_text(&t), "Notepad mode");
    // Its own cursor marks, the first view active
    assert!(t.view_insert.is_set());
    assert!(!t.view_passive.get());
    assert!(Rc::ptr_eq(&editor_view_active(&t), &t));
    assert!(editor_view_twin(&app.editors, &t).is_none());
    assert!(capture::<EventControllerKey>(&t).is_some());
    assert!(capture::<EventControllerLegacy>(&t).is_some());
    // A new view watched from the start (not following the cursor)
    assert!(editor_view_scroll_watch(&t).is_some());

    // Each mode's status line; preferences of new tabs
    app.settings_update(|s| s.wrap = true);
    app.settings_update(|s| s.line_numbers = true);
    app.settings_update(|s| s.color_column = 81);
    let vim = tab_new(app, "b.c", EditorMode::Vim, &buffer_new(""));
    assert_eq!(status_text(&vim), "VIM -- NORMAL --");
    assert_eq!(view(&vim).wrap_mode(), WrapMode::WordChar);
    assert!(diff_gutter::line_numbers(&view(&vim)));
    assert_eq!(color_column::get(&view(&vim)), 81);
    let emacs = tab_new(app, "c.c", EditorMode::Emacs, &buffer_new(""));
    assert_eq!(status_text(&emacs), "Emacs mode");
    let org = tab_new(app, "d.org", EditorMode::Notepad, &buffer_new(""));
    assert!(status_text(&org).starts_with("Org-mode (Emacs keys)"));
    let org2 = tab_new(app, "e.txt", EditorMode::Orgmode, &buffer_new(""));
    assert!(status_text(&org2).starts_with("Org-mode (Emacs keys)"));
    for x in [vim, emacs, org, org2] {
        tab_free(app, x);
    }
    tab_free(app, t);
}

fn split() {
    if no_display() {
        return;
    }
    let app = app_new();
    let b = &buffer_new("0123456789\nabcdefghij\n");
    let a = tab_new(app, "a", EditorMode::Notepad, b);
    select_offsets(b, 3, 5);
    let c = tab_new(app, "c", EditorMode::Notepad, b);
    // The second view is passive until focused, its marks at the cursor
    assert!(c.view_passive.get());
    assert!(!a.view_passive.get());
    assert_eq!(offset_of(b, &c.view_insert.get().unwrap()), 3);
    assert_eq!(offset_of(b, &c.view_bound.get().unwrap()), 5);
    assert!(Rc::ptr_eq(&editor_view_active(&c), &a));
    assert!(is_tab(editor_view_twin(&app.editors, &a), &c));
    assert!(is_tab(editor_view_twin(&app.editors, &c), &a));
    // No view with the cursor recorded: the tab itself
    set_active(b, None);
    assert!(Rc::ptr_eq(&editor_view_active(&c), &c));
    set_active(b, Some(&a));

    // c moves its own cursor while a has it; activated, it gets its own
    let it = b.iter_at_offset(14);
    b.move_mark(&c.view_insert.get().unwrap(), &it);
    b.move_mark(&c.view_bound.get().unwrap(), &it);
    select_offsets(b, 7, 2);
    editor_view_activate(&c);
    assert!(a.view_passive.get());
    assert!(!c.view_passive.get());
    assert!(Rc::ptr_eq(&editor_view_active(&a), &c));
    assert_eq!(offset_of(b, &a.view_insert.get().unwrap()), 7);
    assert_eq!(offset_of(b, &a.view_bound.get().unwrap()), 2);
    assert_eq!(insert_of(b), 14);
    assert_eq!(bound_of(b), 14);
    // Again: nothing moves (its own marks kept as they were)
    select_offsets(b, 1, 1);
    editor_view_activate(&c);
    assert_eq!(offset_of(b, &a.view_insert.get().unwrap()), 7);
    assert_eq!(offset_of(b, &c.view_insert.get().unwrap()), 14);
    assert!(!c.view_passive.get());
    assert_eq!(insert_of(b), 1);
    // Back to a: its selection again
    editor_view_activate(&a);
    assert_eq!(insert_of(b), 7);
    assert_eq!(bound_of(b), 2);
    assert_eq!(offset_of(b, &c.view_insert.get().unwrap()), 1);
    assert!(c.view_passive.get());

    // The focus taken: activated, last focused, status updated
    let info = st(&c).borrow().np_info_label.clone().unwrap();
    info.set_text("-");
    // (each focus controller of the view: the modes add theirs)
    let mut focus = controllers::<EventControllerFocus>(view(&c));
    focus.retain(|f| f.propagation_phase() == PropagationPhase::Bubble);
    assert!(!focus.is_empty());
    for f in &focus {
        emit(f, "enter");
    }
    assert!(Rc::ptr_eq(&editor_view_active(&a), &c));
    assert!(is_tab(app.last_focused(), &c));
    assert_ne!(label_text(&info), "-"); // the status refreshed
    assert_eq!(insert_of(b), 1);

    // c closed while active: a takes its cursor back
    info.set_text("-");
    remove_tab(app, &c);
    editor_view_release(&c);
    assert_eq!(label_text(&info), "-");
    assert!(Rc::ptr_eq(&editor_view_active(&a), &a));
    assert!(!a.view_passive.get());
    assert_eq!(insert_of(b), 7);
    assert_eq!(bound_of(b), 2);
    assert!(!c.view_insert.is_set());
    assert!(!c.view_bound.is_set());
    // Released, it cannot take the cursor
    editor_view_activate(&c);
    assert!(Rc::ptr_eq(&editor_view_active(&a), &a));
    assert!(!a.view_passive.get());
    // Twice: nothing more
    editor_view_release(&c);
    tab_drop(&c);

    // The last view closed: no view left with the cursor
    tab_free(app, a);
    assert!(active_of(b).is_none());
}

fn handlers_released() {
    if no_display() {
        return;
    }
    let app = app_new();
    let b = &buffer_new("text\n");
    let a = tab_new(app, "a", EditorMode::Notepad, b);
    let c = tab_new(app, "c", EditorMode::Notepad, b);
    let (view_a, view_c) = (view(&a), view(&c));
    remove_tab(app, &c);
    editor_view_release(&c);
    // GTK's own handlers for the view closed are gone, a's still there
    assert_eq!(disconnect_handlers_of(b, &view_c), 0);
    // Nothing of the view closed answers an edit any more
    wait_ms(100);
    b.insert_at_cursor("x");
    assert!(revalidate_queued(&a));
    assert!(get_data_ptr(&view_c, c"editor-revalidate").is_null());
    tab_drop(&c);
    assert!(disconnect_handlers_of(b, &view_a) >= 2);
    tab_free(app, a);
}

fn pointer_down(t: &Tab) -> bool {
    !get_data_ptr(&view(t), c"editor-pointer-down").is_null()
}

fn set_pointer_down(t: &Tab, down: bool) {
    set_data_ptr(&view(t), c"editor-pointer-down", usize::from(down) as *mut std::ffi::c_void);
}

fn keys() {
    if no_display() {
        return;
    }
    let app = app_new();
    let b = &buffer_new("text\n");
    let t = tab_new(app, "k", EditorMode::Notepad, b);
    let keys = &capture::<EventControllerKey>(&t).unwrap();
    // Ctrl+F taken by Notepad (its find bar), Down not
    let find = st(&t).borrow().np_find_bar.clone().unwrap();
    assert!(key_to(keys, gd::GDK_KEY_f, gd::GDK_CONTROL_MASK));
    assert!(visible(&find));
    assert!(!key_to(keys, gd::GDK_KEY_Down, 0));
    find.set_visible(false);
    // A key with no button down ends a press left behind; held, kept
    set_pointer_down(&t, true);
    key_to(keys, gd::GDK_KEY_Down, gd::GDK_BUTTON1_MASK);
    assert!(pointer_down(&t));
    key_to(keys, gd::GDK_KEY_Down, gd::GDK_BUTTON3_MASK);
    assert!(pointer_down(&t));
    key_to(keys, gd::GDK_KEY_Down, gd::GDK_CONTROL_MASK);
    assert!(!pointer_down(&t));
    // A tab without app: the mode is not asked
    t.app.set(None);
    assert!(!key_to(keys, gd::GDK_KEY_f, gd::GDK_CONTROL_MASK));
    assert!(!visible(&find));
    t.app.set(Some(app));
    tab_free(app, t);
}

fn cursor_at(t: &Tab, line: i32, k: i32) -> Rectangle {
    view(t).cursor_locations(Some(&buffer(t).iter_at_line_offset(line, k).unwrap())).0
}

fn place(t: &Tab, line: i32, k: i32) {
    crate::support::editor::cursor_at_line(t, line, k);
    wait_ms(300);
}

fn adjustment(t: &Tab, vertical: bool) -> Adjustment {
    if vertical { view(t).vadjustment() } else { view(t).hadjustment() }.expect("an adjustment")
}

fn value(t: &Tab, vertical: bool) -> f64 {
    adjustment(t, vertical).value()
}

fn set_value(t: &Tab, vertical: bool, v: f64) {
    adjustment(t, vertical).set_value(v);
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
    let b = &buffer_new(&text);
    let t = tab_new(app, "long", EditorMode::Notepad, b);
    let p = tab_new(app, "passive", EditorMode::Notepad, b); // a split: passive
                                                             // (the modes' bars hidden: their labels, refreshed as the cursor
                                                             // moves, would change the width of the views)
    np_box(&t).set_visible(false);
    np_box(&p).set_visible(false);
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    t.container.get().unwrap().set_size_request(400, 300);
    p.container.get().unwrap().set_size_request(400, 300);
    bx.append(&t.container.get().unwrap());
    bx.append(&p.container.get().unwrap());
    let win = window(&bx);
    wait_ms(300);
    let h = adjustment(&t, false);
    let pad_right = (PREVIEW_TEXT_PADDING_X + TEXT_SCROLLBAR_CLEARANCE) as f64;
    let hp = h.page_size();
    let len = b.iter_at_line(LONG_LINE).unwrap().chars_in_line() - 1;

    // The end of the long line: its right side clear of the scrollbar,
    // within the adjustment's range
    place(&t, LONG_LINE, len);
    let c = cursor_at(&t, LONG_LINE, len);
    let hv = value(&t, false);
    let max = h.upper() - hp;
    assert!(hv > 0.0);
    assert!(hv <= max);
    assert_eq!(hv, max.min(c.x() as f64 + c.width().max(2) as f64 + pad_right - hp));
    // The passive view stays where it is
    assert_eq!(value(&p, false), 0.0);
    // Typed there: the same
    b.insert_at_cursor(" more");
    wait_ms(300);
    assert_eq!(value(&p, false), 0.0);
    assert!(value(&t, false) > 0.0);

    // Back to the line start: the line start shown with its padding
    place(&t, LONG_LINE + 1, 0);
    assert_eq!(value(&t, false), h.lower());

    // A place that fits in the page, but not with its padding: scrolled
    // by the difference
    let mut fit = -1;
    let mut k = 0;
    while k < len && fit < 0 {
        let r = cursor_at(&t, LONG_LINE, k);
        let right = (r.x() + r.width().max(2)) as f64;
        if right <= hp && right + pad_right > hp {
            fit = k;
        }
        k += 1;
    }
    assert!(fit >= 0);
    place(&t, LONG_LINE, fit);
    let c = cursor_at(&t, LONG_LINE, fit);
    assert_eq!(value(&t, false), c.x() as f64 + c.width().max(2) as f64 + pad_right - hp);

    // Left of the page (scrolled to the line end): its left padding kept
    place(&t, LONG_LINE, len);
    let hv = value(&t, false);
    let mut left = -1;
    let mut k = len;
    while k > 0 && left < 0 {
        let r = cursor_at(&t, LONG_LINE, k);
        if (r.x() as f64) < hv - 50.0 && r.x() as f64 > hp {
            left = k;
        }
        k -= 1;
    }
    assert!(left > 0);
    place(&t, LONG_LINE, left);
    let c = cursor_at(&t, LONG_LINE, left);
    assert_eq!(value(&t, false), (c.x() - PREVIEW_TEXT_PADDING_X) as f64);

    // Below and above the page: the padding kept under and over it
    set_value(&t, true, 0.0);
    place(&t, 59, 0);
    let c = cursor_at(&t, 59, 0);
    let v = adjustment(&t, true);
    let vmax = v.upper() - v.page_size();
    assert_eq!(
        value(&t, true),
        vmax.min((c.y() + c.height() + PREVIEW_TEXT_PADDING_Y + TEXT_SCROLLBAR_CLEARANCE) as f64 - v.page_size())
    );
    place(&t, 20, 0);
    let c = cursor_at(&t, 20, 0);
    assert_eq!(value(&t, true), (c.y() - PREVIEW_TEXT_PADDING_Y) as f64);

    // Placed with the mouse (a button down): the view left where it is
    set_value(&t, false, 0.0);
    set_pointer_down(&t, true);
    place(&t, LONG_LINE, len);
    assert_eq!(value(&t, false), 0.0);
    set_pointer_down(&t, false);
    win.destroy();
    tab_free(app, p);
    tab_free(app, t);
}

fn revalidate_queued(t: &Tab) -> bool {
    !get_data_ptr(&view(t), c"editor-revalidate").is_null()
}

fn revalidate() {
    if no_display() {
        return;
    }
    let app = app_new();
    let b = &buffer_new("a\nb\n");
    let t = tab_new(app, "r", EditorMode::Notepad, b);
    let win = window(t.container.get().unwrap());
    wait_ms(100);
    let v = adjustment(&t, true);
    let changed = Rc::new(Cell::new(0));
    let count = changed.clone();
    let id = v.connect_value_changed(move |_| count.set(count.get() + 1));
    // Until the timer queued ran, however busy the machine
    let ran = |t: &Tab| {
        let end = Instant::now() + Duration::from_secs(8);
        while revalidate_queued(t) && Instant::now() < end {
            iterate(false);
        }
        wait_ms(20);
    };
    // Queued once however many times asked
    editor_view_queue_revalidate(&view(&t));
    editor_view_queue_revalidate(&view(&t));
    assert!(revalidate_queued(&t));
    ran(&t);
    assert_eq!(changed.get(), 1);
    assert!(!revalidate_queued(&t));
    // Asked again later: again
    editor_view_queue_revalidate(&view(&t));
    ran(&t);
    assert_eq!(changed.get(), 2);
    // An edit queues one
    b.insert_at_cursor("x");
    assert!(revalidate_queued(&t));
    ran(&t);
    assert!(changed.get() >= 3);
    assert!(!revalidate_queued(&t));
    v.disconnect(id);
    win.destroy();
    tab_free(app, t);
}

fn watch_of(t: &Tab) -> Option<Rc<ScrollWatch>> {
    editor_view_scroll_watch(t)
}

fn wait_watch_ended(t: &Tab) {
    let end = Instant::now() + Duration::from_secs(8);
    while watch_of(t).is_some() && Instant::now() < end {
        iterate(false);
    }
    assert!(watch_of(t).is_none());
}

fn visible_rect(t: &Tab) -> Rectangle {
    view(t).visible_rect()
}

fn desync(t: &Tab, y: f64) {
    set_value(t, true, y);
    let v = adjustment(t, true);
    blocked(&v, "value-changed", "", || v.set_value(0.0));
    assert!(visible_rect(t).y() > 100);
}

fn cursor_in_page(t: &Tab) -> f64 {
    let b = buffer(t);
    let (y, _) = view(t).line_yrange(&b.iter_at_mark(&b.get_insert()));
    let r = visible_rect(t);
    (y - r.y()) as f64 / r.height() as f64
}

fn watch(t: &Tab, follow: bool) {
    editor_view_watch_scroll(t, follow);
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
    let b = &buffer_new(&text);
    let t = tab_new(app, "w", EditorMode::Notepad, b);
    let w = watch_of(&t).expect("watched");
    assert!(!w.follow_cursor.get());
    // Following the cursor, kept when asked again without
    w.frames.set(7);
    watch(&t, true);
    assert!(watch_of(&t).is_some_and(|x| Rc::ptr_eq(&x, &w)));
    assert_eq!(w.frames.get(), 0);
    assert!(w.follow_cursor.get());
    watch(&t, false);
    assert!(w.follow_cursor.get());
    drop(w);
    // No view: nothing
    let held = view(&t);
    t.view.clear();
    watch(&t, false);
    t.view.set(Some(&held));

    // Shown: watched for its first 60 frames, then left
    t.container.get().unwrap().set_size_request(300, 300);
    let win = window(t.container.get().unwrap());
    let frames = Rc::new(Cell::new(0));
    let count = frames.clone();
    view(&t).add_tick_callback(move |_, _| {
        count.set(count.get() + 1);
        ControlFlow::Continue
    });
    wait_watch_ended(&t);
    assert!(frames.get() >= 55);

    // Lost track of: put back on the cursor (at the top: the view back
    // at the start)
    place(&t, 0, 0);
    desync(&t, 1500.0);
    watch(&t, false);
    assert!(watch_of(&t).is_some_and(|w| !w.follow_cursor.get()));
    wait_ms(300);
    assert!(visible_rect(&t).y() <= 0); // (its top margin above)
    wait_watch_ended(&t);
    // The cursor in the middle of the text: in the middle of the page,
    // or at a third when following the cursor
    place(&t, 150, 0);
    desync(&t, 3000.0);
    watch(&t, false);
    wait_ms(300);
    assert!((cursor_in_page(&t) - 0.5).abs() < 0.08);
    wait_watch_ended(&t);
    // (a cursor at 0.4 of a page from the top: at the top unless
    // aligned at a third)
    let page = visible_rect(&t);
    b.place_cursor(&view(&t).line_at_y((0.4 * page.height() as f64) as i32).0);
    wait_ms(300);
    desync(&t, 3000.0);
    watch(&t, true);
    wait_ms(300);
    assert!((cursor_in_page(&t) - 0.3).abs() < 0.05);
    wait_watch_ended(&t);

    // Following the cursor: an off-screen cursor brought back; else not
    place(&t, 150, 0);
    set_value(&t, true, 0.0);
    watch(&t, false);
    wait_ms(300);
    assert_eq!(value(&t, true), 0.0);
    watch(&t, true);
    wait_ms(300);
    assert!((cursor_in_page(&t) - 0.3).abs() < 0.08);
    win.destroy();
    tab_free(app, t);
}
