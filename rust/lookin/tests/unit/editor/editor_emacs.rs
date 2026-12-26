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

use crate::support::app::{app_new, new_notebook};
use crate::support::display::no_display;
use crate::support::editor::{buffer, is_tab, list_set, list_tabs, source_buffer, tab_new, view};
use crate::support::gui::{
    all_of, buffer_text, capture_key, children, click_of, focus_in, label_text, next, parent, prop, to,
};
use crate::support::mode_state::{part, Planted};
use crate::support::{gdk_key, gdk_mods};
use crate::support::{iterate, set_contents, set_mtime, setenv, text, tmp_dir, Suite};
use glib::{self, ControlFlow};
use gtk4::gdk::ffi as gd;
use gtk4::pango::EllipsizeMode;
use gtk4::prelude::*;
use gtk4::{
    Entry, GestureClick, Image, Label, Notebook, Orientation, Paned, ScrolledWindow, TextBuffer, TextView, Viewport,
    Widget, Window, WrapMode,
};
use lookin::core::app_events::app_events_subscribe;
use lookin::core::app_events::AppEvent;
use lookin::core::app_types::{App, Tab};
use lookin::core::view_modes::EditorMode;
use lookin::editor::editor::editor_close_tab;
use lookin::editor::editor_defs::tab_buffer;
use lookin::editor::editor_emacs::*;
use lookin::editor::editor_emacs_base::rectangle;
use lookin::editor::editor_fold::editor_fold_release;
use lookin::editor::editor_modes_private::*;
use lookin::editor::editor_notepad::notepad_build_ui;
use lookin::editor::editor_vim::{vim_build_ui, vim_free};
use lookin::editor::editor_watch::{
    editor_watch_free, editor_watch_is_saving, editor_watch_record, editor_watch_set_hooks, EditorWatchHooks,
};
use lookin::editor::file_save::Turn;
use lookin::gtk_glue::rust_data;
use lookin::widgets::dialog::{dismiss_top, is_open, window_overlay_new};
use lookin::widgets::diff_gutter;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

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
    static THE_WORLD: RefCell<Option<Rc<World>>> = const { RefCell::new(None) };
    static ANSWERS: Cell<i32> = const { Cell::new(0) };
}

fn init() {
    setenv("LANGUAGE", "C");
    glib::timeout_add_local(Duration::from_millis(5), answer_close); // kept for the run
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

struct World {
    app: App,
    tab: Tab,
    st: Planted,
    win: Window,
    bx: gtk4::Box,
    /// held for the tab
    _tab_label: gtk4::Box,
    dir: RefCell<Option<PathBuf>>,
}

fn the_world() -> Option<Rc<World>> {
    THE_WORLD.with_borrow(Clone::clone)
}

fn tab_id(tab: Option<&Tab>) -> &'static str {
    match (the_world(), tab) {
        (_, None) => "null",
        (Some(w), Some(t)) if Rc::ptr_eq(t, &w.tab) => "t0",
        _ => "?",
    }
}

/// A save by the real editor_save_current_force(): the files changed
fn on_files_changed(app: App) {
    events_push(&format!("[save {}]", tab_id(app.last_focused().as_ref())));
}

fn on_next_panel(_app: App) {
    events_push("[next panel]");
}

fn world_new(name: Option<&str>, text: &str) -> Rc<World> {
    let app = app_new();
    app_events_subscribe(app, AppEvent::FocusNextPanel, Some(on_next_panel));
    app_events_subscribe(app, AppEvent::FilesChanged, Some(on_files_changed));
    let win = Window::new();
    win.set_default_size(400, 300);
    app.window.set(Some(&win));
    let t = tab_new(app, None);
    t.name.set(name.map(str::as_bytes));
    t.mode.set(if name.is_some_and(|n| n.ends_with(".org")) { EditorMode::Orgmode } else { EditorMode::Emacs });
    let st = Planted::new();
    st.plant(&t);
    let b = source_buffer(); // a split's view shares it
    b.set_text(text);
    let start = b.start_iter();
    b.place_cursor(&start);
    t.buffer.set(Some(&b));
    // the view's own cursor, as editor_view_build() keeps it (a split's
    // view closed gives it back)
    t.view_insert.set(Some(&b.create_mark(None, &start, false)));
    t.view_bound.set(Some(&b.create_mark(None, &start, false)));
    b.set_modified(false);
    let view = TextView::with_buffer(&b);
    t.view.set(Some(&view));
    let scroll = ScrolledWindow::new();
    scroll.set_child(Some(&view));
    scroll.set_vexpand(true);
    t.scroll.set(Some(&scroll));
    let bx = gtk4::Box::new(Orientation::Vertical, 0);
    bx.append(&scroll);
    let tab_label = gtk4::Box::new(Orientation::Horizontal, 0);
    tab_label.append(&Image::new());
    tab_label.append(&Label::new(None));
    t.tab_label.set(Some(tab_label.upcast_ref()));
    st.edit(|s| {
        s.tab = Rc::downgrade(&t);
        s.app = Some(app);
        emacs_build_ui(&t, s);
        // the other modes' bars too: the real editor_set_tab_mode() switches
        notepad_build_ui(&t, s);
        vim_build_ui(&t, s);
    });
    for (bar, shown) in [(part!(st.emacs_box), true), (part!(st.np_box), false), (part!(st.vim_box), false)] {
        bx.append(&bar);
        bar.set_visible(shown);
    }
    win.set_child(Some(&window_overlay_new(Some(bx.upcast_ref()))));
    list_set(&app.editors, std::slice::from_ref(&t));
    win.present();
    events_clear();
    let w = Rc::new(World { app, tab: t, st, win, bx, _tab_label: tab_label, dir: RefCell::new(None) });
    THE_WORLD.set(Some(w.clone()));
    w
}

/// A path in the folder of the world, made when first asked
fn path_in(w: &World, name: &str) -> String {
    let mut dir = w.dir.borrow_mut();
    dir.get_or_insert_with(|| tmp_dir("emacs-XXXXXX")).join(name).to_string_lossy().into_owned()
}

fn made_view(w: &World) -> Option<Tab> {
    list_tabs(&w.app.editors).into_iter().find(|t| !Rc::ptr_eq(t, &w.tab))
}

fn world_free(w: &World) {
    while let Some(t) = made_view(w) {
        editor_close_tab(w.app, &t);
    }
    editor_watch_free(w.app); // (save watches the file)
                              // The test's own tab: its fold timers stopped, or they would read this
                              // world's app in a later test's loop
    editor_fold_release(&w.tab);
    w.app.editors.borrow_mut().clear();
    vim_free(&w.tab);
    THE_WORLD.set(None); // (no dialog to answer any more)
    w.win.destroy();
    while iterate(false) {}
    editor_watch_free(w.app);
    if let Some(dir) = w.dir.take() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn answer_close() -> ControlFlow {
    const END: &str = " has unsaved changes. Close anyway?";
    if let Some(w) = the_world().filter(|w| is_open(&w.win)) {
        let labels = all_of::<Label>(&w.win);
        let name = labels.iter().find_map(|l| l.text().strip_suffix(END).map(str::to_string)).expect("the question");
        events_push(&format!("[close {name}]"));
        dismiss_top(&w.win);
    }
    ControlFlow::Continue
}

fn log_split(w: &World) {
    let Some(twin) = made_view(w) else {
        return;
    };
    assert!(buffer(&twin) == buffer(&w.tab));
    let nb = twin.nb.widget();
    let paned = to::<Paned>(parent(nb.as_ref().unwrap()));
    assert_eq!(paned.end_child(), nb);
    let side = if paned.orientation() == Orientation::Horizontal { "right" } else { "down" };
    events_push(&format!("[split t0 {side}]"));
    editor_close_tab(w.app, &twin);
    assert!(made_view(w).is_none());
    view(&w.tab).grab_focus();
    w.app.set_last_focused(Some(&w.tab));
}

fn settle(_w: &World, ms: u64) {
    crate::support::app::spin(ms);
}

/// events_are(), waited for: a write slower than the editor's patience (a
/// loaded machine) ends from the main loop
#[track_caller]
fn events_come(w: &World, expected: &str) {
    for _ in 0..500 {
        if !EVENTS.with(|e| e.borrow().is_empty()) {
            break;
        }
        settle(w, 10);
    }
    events_are(expected);
}

fn mb_entry(w: &World) -> Entry {
    let st = &w.st;
    part!(st.emacs_mb_entry)
}

fn buf(w: &World) -> TextBuffer {
    buffer(&w.tab)
}

fn key(w: &World, keyval: i32, mods: gd::GdkModifierType) -> bool {
    emacs_handle_key(&w.tab, gdk_key(keyval as u32), gdk_mods(mods))
}

fn mb_key(w: &World, keyval: i32, mods: gd::GdkModifierType) -> bool {
    capture_key(mb_entry(w), keyval, mods)
}

fn type_(w: &World, text: &str) {
    for ch in text.chars() {
        mb_entry(w).insert_text(ch.encode_utf8(&mut [0; 4]), &mut -1);
    }
}

fn set_entry(w: &World, text: &str) {
    mb_entry(w).set_text(text);
}

fn activate(w: &World, text: &str) {
    set_entry(w, text);
    mb_entry(w).emit_activate();
}

fn label(l: Label) -> String {
    label_text(l)
}

fn echo(w: &World) -> String {
    let st = &w.st;
    label(part!(st.emacs_mb_echo))
}

fn entry(w: &World) -> String {
    mb_entry(w).text().into()
}

fn visible(w: impl IsA<Widget>) -> bool {
    w.get_visible()
}

fn has_class(w: impl IsA<Widget>, class: &str) -> bool {
    w.has_css_class(class)
}

fn mini_mode(w: &World) -> EmacsMiniMode {
    w.st.emacs_mini_mode
}

fn emacs_echo_(w: &World, msg: Option<&str>) {
    emacs_echo(&w.tab, msg.unwrap_or_default());
}

fn note_align(w: &World) {
    let b = buf(w);
    let mut start = b.iter_at_mark(&b.get_insert());
    start.set_line_offset(0);
    let mut end = start;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    let line = start.text(&end);
    let pad = line.bytes().take_while(|&b| b == b' ').count();
    events_push(&format!("[{} {}", pad, &line[pad..]));
    for name in ["align-left", "align-center", "align-right", "align-fill"] {
        let Some(tag) = b.tag_table().lookup(name) else { continue };
        if (start.offset()..=end.offset()).any(|at| b.iter_at_offset(at).has_tag(&tag)) {
            events_push(&format!(" {name}"));
        }
    }
    events_push("]");
}

/// The text, as an event
fn note_text(w: &World) {
    let t = text_of(w);
    events_push(&format!("[{t}]"));
}

fn cursor(w: &World) -> i32 {
    buf(w).iter_at_mark(&buf(w).get_insert()).offset()
}

fn bound(w: &World) -> i32 {
    buf(w).iter_at_mark(&buf(w).selection_bound()).offset()
}

fn cursor_at(w: &World, offset: i32) {
    buf(w).place_cursor(&buf(w).iter_at_offset(offset));
}

fn mark_of(w: &World) -> i32 {
    buf(w).iter_at_mark(w.st.emacs_mark.as_ref().expect("a mark")).offset()
}

fn text_of(w: &World) -> String {
    buffer_text(&buf(w), true)
}

#[track_caller]
fn assert_text(w: &World, expected: &str) {
    assert_eq!(text_of(w), expected);
}

fn set_text(w: &World, text: &str) {
    buf(w).set_text(text);
}

fn insert_end(w: &World, text: &str) {
    buf(w).insert(&mut buf(w).end_iter(), text);
}

fn tag_ranges(w: &World, name: &str) -> String {
    crate::support::editor::tag_ranges(&buf(w), name).replace("][", "] [")
}

#[track_caller]
fn assert_tag(w: &World, name: &str, expected: &str) {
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
    let w = &world_new(Some("notes.txt"), "x");
    let s = &w.st;
    assert!(parent(part!(s.emacs_modeline)) == part!(s.emacs_box));
    assert!(next(part!(s.emacs_modeline)) == part!(s.emacs_minibuffer));
    assert!(has_class(part!(s.emacs_modeline), "emacs-modeline"));
    assert!(has_class(part!(s.emacs_minibuffer), "emacs-minibuffer"));
    assert_eq!(part!(s.emacs_box).orientation(), Orientation::Vertical);
    assert_eq!(part!(s.emacs_modeline).spacing(), 6);
    assert_eq!(part!(s.emacs_minibuffer).spacing(), 0);
    // the modeline: status, name, position, line / column, VC, modes, dashes
    let order = [
        part!(s.emacs_ml_status),
        part!(s.emacs_ml_bufname),
        part!(s.emacs_ml_pos),
        part!(s.emacs_ml_linecol),
        part!(s.emacs_ml_vc),
        part!(s.emacs_ml_modes),
    ];
    let shown = children(part!(s.emacs_modeline));
    assert_eq!(shown.len(), order.len() + 1);
    assert!(order.iter().zip(&shown).all(|(o, c)| o == c));
    assert_eq!(label(part!(s.emacs_ml_status)), "-U:--- ");
    assert!(has_class(part!(s.emacs_ml_status), "emacs-modeline-status"));
    assert_eq!(label(part!(s.emacs_ml_bufname)), "notes.txt");
    assert!(has_class(part!(s.emacs_ml_bufname), "emacs-modeline-bufname"));
    assert_eq!(part!(s.emacs_ml_bufname).ellipsize(), EllipsizeMode::Middle);
    assert_eq!(label(part!(s.emacs_ml_modes)), "  (Text Fill)  ");
    assert!(has_class(part!(s.emacs_ml_modes), "emacs-modeline-mode"));
    assert_eq!(part!(s.emacs_ml_modes).ellipsize(), EllipsizeMode::End);
    assert_eq!(part!(s.emacs_ml_modes).cursor().and_then(|c| c.name()).as_deref(), Some("pointer"));
    let released = glib::subclass::SignalId::lookup("released", GestureClick::static_type()).unwrap();
    let click = click_of(part!(s.emacs_ml_modes), 0);
    assert!(glib::signal::signal_has_handler_pending(&click, released, None, false));
    assert_eq!(label(part!(s.emacs_ml_pos)), "Top");
    assert_eq!(label(part!(s.emacs_ml_linecol)), "L1 C1");
    assert_eq!(label(part!(s.emacs_ml_vc)), "");
    assert_eq!(part!(s.emacs_ml_vc).ellipsize(), EllipsizeMode::End);
    for l in [part!(s.emacs_ml_pos), part!(s.emacs_ml_linecol), part!(s.emacs_ml_vc)] {
        assert!(has_class(l, "emacs-modeline-pos"));
    }
    // the dashes, clipped, fill the rest
    let clip = to::<ScrolledWindow>(&shown[order.len()]);
    let dash = to::<Label>(to::<Viewport>(clip.child().unwrap()).child().unwrap());
    assert_eq!(dash.text().len(), 80);
    assert!(dash.hexpands());
    assert_eq!(dash.xalign(), 0.0);
    assert!(has_class(dash, "emacs-modeline-pos"));
    // the minibuffer: prompt, entry (hidden), echo
    let shown = children(part!(s.emacs_minibuffer));
    assert!(shown[0] == part!(s.emacs_mb_prompt));
    assert!(shown[1] == part!(s.emacs_mb_entry));
    assert!(shown[2] == part!(s.emacs_mb_echo));
    assert!(!visible(part!(s.emacs_mb_prompt)));
    assert!(has_class(part!(s.emacs_mb_prompt), "emacs-minibuffer-prompt"));
    assert!(!visible(part!(s.emacs_mb_entry)));
    assert!(has_class(part!(s.emacs_mb_entry), "emacs-minibuffer-entry"));
    assert!(has_class(part!(s.emacs_mb_entry), "flat"));
    assert_eq!(part!(s.emacs_mb_entry).margin_end(), 8);
    assert!(part!(s.emacs_mb_entry).hexpands());
    assert_eq!(echo(w), "Emacs mode ready");
    assert!(visible(part!(s.emacs_mb_echo)));
    assert!(part!(s.emacs_mb_echo).hexpands());
    assert_eq!(part!(s.emacs_mb_echo).xalign(), 0.0);
    assert_eq!(part!(s.emacs_mb_echo).ellipsize(), EllipsizeMode::End);
    assert!(has_class(part!(s.emacs_mb_echo), "emacs-minibuffer-echo"));
    world_free(w);
    // no name: *scratch*
    let w = &world_new(None, "");
    assert_eq!(label(w.st.emacs_ml_bufname.clone().unwrap()), "*scratch*");
    world_free(w);
}

fn echo_case() {
    if no_display() {
        return;
    }
    let w = &world_new(Some("a.txt"), "x");
    let st = &w.st;
    part!(st.emacs_mb_echo).add_css_class("editor-diag-error");
    w.st.edit(|s| s.diag_shown = true);
    emacs_echo_(w, Some("hello"));
    assert_eq!(echo(w), "hello");
    assert!(!w.st.diag_shown);
    assert!(!has_class(part!(st.emacs_mb_echo), "editor-diag-error"));
    assert!(has_class(part!(st.emacs_mb_echo), "emacs-minibuffer-echo"));
    emacs_echo_(w, None);
    assert_eq!(echo(w), "");
    // no widgets yet: the state only
    let l = st.state().borrow_mut().emacs_mb_echo.take();
    w.st.edit(|s| s.diag_shown = true);
    emacs_echo_(w, Some("x"));
    assert!(!w.st.diag_shown);
    w.st.edit(|s| s.emacs_mb_echo = l);
    // no mode state
    mode_state_take(&w.tab);
    emacs_echo_(w, Some("y"));
    w.st.plant(&w.tab);
    assert_eq!(echo(w), "");
    world_free(w);
}

fn on_answer(tab: &Tab, text: Option<&str>, d: Option<&str>) {
    let w = &the_world().expect("the world");
    ANSWERS.with(|a| a.set(a.get() + 1));
    // closed before the callback
    assert_eq!(w.st.emacs_mini_mode, EmacsMiniMode::None);
    assert!(w.st.emacs_prompt_cb.is_none());
    assert!(w.st.emacs_prompt_data.is_none());
    events_push(&format!("[answer {} '{}' {}]", tab_id(Some(tab)), text.unwrap_or("(null)"), d.unwrap_or("-")));
    if d == Some("again") {
        emacs_prompt(tab, "Next: ", "", answer_cb(), Some("next".into()));
    }
}

fn answer_cb() -> EmacsPromptFunc {
    Some(Rc::new(on_answer))
}

fn names(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn prompt_(w: &World, prompt: &str, initial: Option<&str>, cb: EmacsPromptFunc, data: Option<&str>) {
    emacs_prompt(&w.tab, prompt, initial.unwrap_or_default(), cb, data.map(String::from));
}

fn set_completions(w: &World, a: Vec<String>, word: bool) {
    emacs_prompt_set_completions(&w.tab, a, word);
}

fn close_mb(w: &World) {
    emacs_close_minibuffer(&w.tab);
}

fn prompt() {
    if no_display() {
        return;
    }
    let w = &world_new(Some("a.txt"), "x");
    let st = &w.st;
    view(&w.tab).grab_focus();
    prompt_(w, "Question: ", Some("init"), answer_cb(), Some("d1"));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::Callback);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "Question: ");
    assert_eq!(entry(w), "init");
    assert_eq!(part!(st.emacs_mb_entry).position(), 4);
    assert!(visible(part!(st.emacs_mb_prompt)));
    assert!(visible(part!(st.emacs_mb_entry)));
    assert!(!visible(part!(st.emacs_mb_echo)));
    assert!(focus_in(&w.win, mb_entry(w)));
    assert_eq!(st.emacs_prompt_data.as_deref(), Some("d1"));
    assert!(st.emacs_completions.is_none()); // none for a prompt
                                             // another prompt replaces it (its data freed)
    prompt_(w, "Other: ", None, answer_cb(), Some("again"));
    assert_eq!(entry(w), "");
    activate(w, "yes");
    assert_eq!(ANSWERS.with(Cell::get), 1);
    // the callback asked again
    events_are("[answer t0 'yes' again]");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::Callback);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "Next: ");
    assert_eq!(st.emacs_prompt_data.as_deref(), Some("next"));
    activate(w, "");
    events_are("[answer t0 '' next]");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    assert!(!visible(part!(st.emacs_mb_prompt)));
    assert!(!visible(part!(st.emacs_mb_entry)));
    assert!(visible(part!(st.emacs_mb_echo)));
    assert!(view(&w.tab).is_focus());
    // no callback: closed only
    prompt_(w, "Q: ", Some(""), None, None);
    activate(w, "x");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    events_are("");
    // typing hides the hint; C-g and Escape quit; Ctrl+Tab does nothing
    prompt_(w, "Q: ", Some(""), answer_cb(), None);
    part!(st.emacs_mb_echo).set_visible(true);
    type_(w, "a");
    assert!(!visible(part!(st.emacs_mb_echo)));
    assert!(mb_key(w, gd::GDK_KEY_Tab, gd::GDK_CONTROL_MASK));
    assert!(!visible(part!(st.emacs_mb_echo)));
    assert!(mb_key(w, gd::GDK_KEY_Tab, gd::GDK_ALT_MASK));
    assert!(!visible(part!(st.emacs_mb_echo)));
    assert!(!mb_key(w, gd::GDK_KEY_a, 0));
    assert!(!mb_key(w, gd::GDK_KEY_g, 0));
    assert!(mb_key(w, gd::GDK_KEY_G, gd::GDK_CONTROL_MASK));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    assert_eq!(echo(w), "Quit");
    prompt_(w, "Q: ", Some(""), answer_cb(), None);
    emacs_echo_(w, Some(""));
    assert!(mb_key(w, gd::GDK_KEY_Escape, 0));
    assert_eq!(echo(w), "Quit");
    assert_eq!(ANSWERS.with(Cell::get), 2);
    world_free(w);
}

#[track_caller]
fn complete(w: &World, text: &str, entry_after: &str, hint: Option<&str>) {
    set_entry(w, text);
    mb_entry(w).set_position(0);
    assert!(mb_key(w, gd::GDK_KEY_Tab, 0));
    assert_eq!(entry(w), entry_after);
    if let Some(hint) = hint {
        assert_eq!(echo(w), hint);
    }
    assert!(visible(w.st.emacs_mb_echo.clone().unwrap()));
}

fn completion() {
    if no_display() {
        return;
    }
    let w = &world_new(Some("a.txt"), "x");
    let st = &w.st;
    prompt_(w, "Tags: ", Some(""), answer_cb(), None);
    complete(w, "x", "x", Some("[No completions]"));
    set_completions(w, names(&[]), false);
    complete(w, "x", "x", Some("[No completions]"));
    set_completions(w, names(&["alpha", "alpine", "beta"]), false);
    assert!(!st.emacs_complete_word);
    complete(w, "a", "alp", Some("{alpha | alpine}"));
    assert_eq!(part!(st.emacs_mb_entry).position(), 3);
    complete(w, "alp", "alp", Some("{alpha | alpine}"));
    part!(st.emacs_mb_entry).set_position(1);
    complete(w, "b", "beta", Some("[Sole completion]"));
    assert_eq!(part!(st.emacs_mb_entry).position(), 4);
    complete(w, "beta", "beta", Some("[Sole completion]"));
    complete(w, "z", "z", Some("[No match]"));
    complete(w, "", "", Some("{alpha | alpine | beta}"));
    // the whole text, not the last word
    complete(w, "x b", "x b", Some("[No match]"));
    // the last word (after ':' or ' ')
    set_completions(w, names(&["work", "home", "worm"]), true);
    assert!(st.emacs_complete_word);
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
    assert!(mb_key(w, gd::GDK_KEY_ISO_Left_Tab, gd::GDK_SHIFT_MASK));
    assert_eq!(entry(w), "zeta");
    set_entry(w, "z");
    assert!(mb_key(w, gd::GDK_KEY_KP_Tab, 0));
    assert_eq!(entry(w), "zeta");
    // a prompt drops the completions; closing too
    prompt_(w, "Again: ", Some(""), answer_cb(), None);
    assert!(st.emacs_completions.is_none());
    set_completions(w, names(&["a"]), true);
    close_mb(w);
    assert!(st.emacs_completions.is_none());
    assert!(st.emacs_prompt_cb.is_none());
    assert_eq!(st.emacs_prefix, EmacsPrefix::None);
    world_free(w);
}

#[track_caller]
fn mx(w: &World, cmd: &str) {
    assert!(key(w, gd::GDK_KEY_x, gd::GDK_ALT_MASK));
    assert_eq!(mini_mode(w), EmacsMiniMode::Mx);
    activate(w, cmd);
}

fn mx_case() {
    if no_display() {
        return;
    }
    let w = &world_new(Some("a.txt"), "hello world");
    let st = &w.st;
    assert!(key(w, gd::GDK_KEY_X, gd::GDK_ALT_MASK));
    assert_eq!(label(part!(st.emacs_mb_prompt)), "M-x ");
    assert!(st.emacs_completions.is_some());
    assert!(!st.emacs_complete_word);
    let names = strings(&st.emacs_completions);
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
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    // goto-line: a second prompt, then the line
    mx(w, "  Goto-Line ");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::GotoLine);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "Goto line: ");
    set_text(w, "hello\nworld");
    activate(w, "12abc"); // past the last line: the end
    events_are("");
    assert_eq!(cursor(w), 11);
    set_text(w, "hello world");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    // query-replace: the query, the replacement
    mx(w, "query-replace");
    assert_eq!(label(part!(st.emacs_mb_prompt)), "Query replace: ");
    activate(w, "o");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::QueryReplaceRep);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "Query replace o with: ");
    close_mb(w);
    // commands of editor_modes
    set_text(w, "aaaa bbbb");
    mx(w, "fill-paragraph");
    events_are("");
    assert_text(w, "aaaa bbbb");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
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
        assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    }
    mx(w, "visual-line-mode");
    events_are("");
    assert_eq!(view(&w.tab).wrap_mode(), WrapMode::WordChar);
    assert_eq!(echo(w), "Visual-Line mode enabled");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    mx(w, "toggle-truncate-lines");
    events_are("");
    assert_eq!(view(&w.tab).wrap_mode(), WrapMode::None);
    assert_eq!(echo(w), "Visual-Line mode disabled");
    // the view's numbers toggled (the real editor_toggle_line_numbers())
    diff_gutter::attach(&view(&w.tab), true);
    assert!(!diff_gutter::line_numbers(&view(&w.tab)));
    mx(w, "display-line-numbers-mode");
    events_are("");
    assert!(diff_gutter::line_numbers(&view(&w.tab)));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    // undo / redo
    set_text(w, "hello world");
    insert_end(w, "!");
    mx(w, "undo");
    assert_text(w, "hello world");
    assert_eq!(echo(w), "Undo!");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    mx(w, "redo");
    assert_text(w, "hello world!");
    assert_eq!(echo(w), "Redo!");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    // major modes
    mx(w, "Org-Mode");
    events_are("");
    assert_eq!(w.tab.mode.get(), EditorMode::Orgmode); // the real editor_set_tab_mode()
    assert!(!w.tab.text_mode.get());
    assert_eq!(echo(w), "Org-mode enabled");
    // the minibuffer closed by the new mode's bars (editor_set_tab_mode)
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    mx(w, "text-mode");
    events_are("");
    assert_eq!(w.tab.mode.get(), EditorMode::Emacs);
    assert!(w.tab.text_mode.get());
    assert_eq!(echo(w), "Text mode enabled");
    w.tab.text_mode.set(false);
    // Org commands only on Org tabs
    mx(w, "org-cycle");
    assert_eq!(echo(w), "[Undefined command: org-cycle]");
    // dunnet: its buffer opened (the real editor_open_buffer(): an Emacs
    // buffer tab in the preview notebook), closed
    let nb = new_notebook(w.app);
    mx(w, " Dunnet ");
    events_are("");
    let dungeon = made_view(w).expect("a new view");
    assert_eq!(text(&dungeon.name).as_deref(), Some("*dungeon*"));
    assert_eq!(dungeon.mode.get(), EditorMode::Emacs);
    assert!(dungeon.is_buffer.get());
    assert_eq!(dungeon.nb.get().as_ref(), Some(nb.upcast_ref()));
    editor_close_tab(w.app, &dungeon);
    assert!(made_view(w).is_none());
    w.app.notebook.clear();
    w.app.set_last_focused(Some(&w.tab));
    view(&w.tab).grab_focus();
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    // auto-revert-mode toggles
    mx(w, "auto-revert-mode");
    assert!(st.emacs_auto_revert);
    assert_eq!(echo(w), "Auto-Revert mode enabled in current buffer");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    mx(w, "auto-revert-mode");
    assert!(!st.emacs_auto_revert);
    assert_eq!(echo(w), "Auto-Revert mode disabled in current buffer");
    // without a file
    mx(w, "revert-buffer");
    assert_eq!(echo(w), "Buffer does not seem to be associated with any file");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    mx(w, "save-buffer");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::WriteFile);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "Write file: ");
    assert_eq!(entry(w), "");
    activate(w, "");
    events_are("");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    mx(w, "write-file");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::WriteFile);
    let target = path_in(w, "new.txt");
    let expected = text_of(w);
    activate(w, &target);
    events_come(w, "[save t0]"); // (written: the files changed)
                                 // written there, the tab that file now
    let written = std::fs::read_to_string(&target).expect("written");
    assert_eq!(written, expected);
    assert_eq!(text(&w.tab.path).as_deref(), Some(target.as_str()));
    assert_eq!(text(&w.tab.name).as_deref(), Some("new.txt"));
    assert_eq!(echo(w), format!("Wrote {target}"));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    // code commands: code navigation (a message without a server)
    mx(w, "lsp-rename");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    // a part of a name is no command
    mx(w, "xundo");
    assert_eq!(echo(w), "[Undefined command: xundo]");
    mx(w, "revert-buffer-x");
    assert_eq!(echo(w), "[Undefined command: revert-buffer-x]");
    world_free(w);
    // on an Org tab: its names offered and its commands
    let w = &world_new(Some("a.org"), "* A\nx\n* B");
    let st = &w.st;
    assert!(key(w, gd::GDK_KEY_x, gd::GDK_ALT_MASK));
    assert!(strings(&st.emacs_completions).len() > 29);
    let names = strings(&st.emacs_completions);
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
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    emacs_echo_(w, Some(""));
    mx(w, "ORG-SHOW-ALL");
    assert_ne!(echo(w), "[Undefined command: org-show-all]");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    world_free(w);
}

fn write_file(path: &str, text: &str, mtime_s: u64) {
    set_contents(path, text);
    set_mtime(path, mtime_s);
}

fn notify_hook(tab: &Tab, msg: &str, is_error: bool) {
    events_push(&format!("[notify {} {msg} {}]", tab_id(Some(tab)), is_error as i32));
}

fn auto_reload_hook(tab: &Tab) -> bool {
    mode_state(tab).is_some_and(|s| s.borrow().emacs_auto_revert)
}

static NOTIFY: EditorWatchHooks = EditorWatchHooks { auto_reload: None, notify: Some(notify_hook) };
static HOOKS: EditorWatchHooks = EditorWatchHooks { auto_reload: Some(auto_reload_hook), notify: None };

/// C-x C-s on a disk that keeps the write waiting: the editor goes on, what
/// is typed meanwhile stays unsaved, a second save writes it
fn save_busy_disk() {
    if no_display() {
        return;
    }
    let w = &world_new(Some("f.txt"), "one");
    let dir = tmp_dir("emacs-XXXXXX");
    let path = dir.join("f.txt");
    let name = path.to_string_lossy().into_owned();
    write_file(&name, "disk", 1000000);
    let tab = w.tab.clone();
    tab.path.set(Some(name.as_bytes()));
    editor_watch_record(&tab);
    let buffer = lookin::editor::editor_defs::tab_buffer(&tab).expect("a buffer");
    let on_disk = || std::fs::read_to_string(&path).expect("readable");
    let save = || {
        assert!(key(w, gd::GDK_KEY_x, gd::GDK_CONTROL_MASK));
        assert!(key(w, gd::GDK_KEY_s, gd::GDK_CONTROL_MASK));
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
    let w = &world_new(Some("f.txt"), "buffer");
    let st = &w.st;
    let path = path_in(w, "f.txt");
    write_file(&path, "disk\n", 1000000);
    w.tab.path.set(Some(path.as_bytes()));
    editor_watch_record(&w.tab);
    // C-x C-s: saved
    assert!(key(w, gd::GDK_KEY_x, gd::GDK_CONTROL_MASK));
    assert!(key(w, gd::GDK_KEY_s, gd::GDK_CONTROL_MASK));
    events_come(w, "[save t0]");
    assert!(is_tab(w.app.last_focused(), &w.tab));
    let wrote = format!("Wrote {path}");
    assert_eq!(echo(w), wrote);
    // changed on disk: asked first
    write_file(&path, "changed\n", 2000000);
    w.app.set_last_focused(None);
    assert!(key(w, gd::GDK_KEY_x, gd::GDK_CONTROL_MASK));
    assert!(key(w, gd::GDK_KEY_S, gd::GDK_CONTROL_MASK));
    events_are("");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::Callback);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "f.txt changed on disk; really save the buffer? (y/n) ");
    activate(w, "n");
    events_are("");
    assert_eq!(echo(w), "Save cancelled");
    mx(w, "save-buffer");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::Callback);
    activate(w, " \tYes");
    events_come(w, "[save t0]");
    assert!(is_tab(w.app.last_focused(), &w.tab));
    assert_eq!(echo(w), wrote);
    // removed on disk; the path as name without one
    let _ = std::fs::remove_file(&path);
    w.tab.name.clear();
    assert!(key(w, gd::GDK_KEY_x, gd::GDK_CONTROL_MASK));
    assert!(key(w, gd::GDK_KEY_s, gd::GDK_CONTROL_MASK));
    let removed = format!("{path} removed on disk; really save the buffer? (y/n) ");
    assert_eq!(label(part!(st.emacs_mb_prompt)), removed);
    activate(w, "");
    assert_eq!(echo(w), "Save cancelled");
    w.tab.name.set(Some(b"f.txt"));
    // revert: a clean buffer reloads at once
    write_file(&path, "from disk\n", 3000000);
    editor_watch_record(&w.tab);
    buf(w).set_modified(false);
    mx(w, "revert-buffer");
    assert_text(w, "from disk");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    // modified: asked
    set_text(w, "edited");
    buf(w).set_modified(true);
    mx(w, "revert-buffer");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::Callback);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "Revert buffer from file f.txt? (y/n) ");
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
    buf(w).set_modified(false);
    w.tab.is_buffer.set(true);
    mx(w, "revert-buffer");
    assert_text(w, "from disk");
    w.tab.is_buffer.set(false);
    // revert failing: its message
    let _ = std::fs::remove_file(&path);
    buf(w).set_modified(false);
    emacs_echo_(w, Some(""));
    mx(w, "revert-buffer");
    assert_ne!(echo(w), "");
    // write-file shows the path
    mx(w, "write-file");
    assert_eq!(entry(w), path);
    close_mb(w);
    // C-x C-w too
    assert!(key(w, gd::GDK_KEY_x, gd::GDK_CONTROL_MASK));
    assert!(key(w, gd::GDK_KEY_W, gd::GDK_CONTROL_MASK));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::WriteFile);
    assert_eq!(entry(w), path);
    close_mb(w);
    // another file that exists is not overwritten unasked
    let other = path_in(w, "other.txt");
    write_file(&other, "precious\n", 3000000);
    for (answer, kept) in [("n", true), ("", true), ("y", false)] {
        set_text(w, "mine");
        mx(w, "write-file");
        activate(w, "other.txt"); // from the folder of the file
        assert_eq!(label(part!(st.emacs_mb_prompt)), "File other.txt exists; overwrite? (y/n) ");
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
        assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
        assert!(echo(w).starts_with("Wrote "));
    }
    // auto-revert checks the file at once (editor_modes' hook: reloaded)
    events_clear();
    editor_watch_set_hooks(Some(&HOOKS));
    write_file(&path, "auto\n", 4000000);
    buf(w).set_modified(false);
    mx(w, "auto-revert-mode");
    settle(w, 50);
    assert_text(w, "auto");
    editor_watch_set_hooks(None);
    // C-x C-s without a file asks for one
    w.tab.path.clear();
    assert!(key(w, gd::GDK_KEY_x, gd::GDK_CONTROL_MASK));
    assert!(key(w, gd::GDK_KEY_s, gd::GDK_CONTROL_MASK));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::WriteFile);
    assert_eq!(entry(w), "");
    world_free(w);
}

fn prefixes() {
    if no_display() {
        return;
    }
    let w = &world_new(Some("a.txt"), "one two\nthree");
    let st = &w.st;
    let ctrl = gd::GDK_CONTROL_MASK;
    let alt = gd::GDK_ALT_MASK;
    // modifiers alone wait
    assert!(key(w, gd::GDK_KEY_x, ctrl));
    assert_eq!(echo(w), "C-x-");
    assert_eq!(st.emacs_prefix, EmacsPrefix::CtrlX);
    const MODS: [i32; 5] = [
        gd::GDK_KEY_Shift_L,
        gd::GDK_KEY_Control_R,
        gd::GDK_KEY_Alt_L,
        gd::GDK_KEY_Hyper_R,
        gd::GDK_KEY_ISO_Level3_Shift,
    ];
    for m in MODS {
        assert!(!key(w, m, 0));
    }
    assert_eq!(st.emacs_prefix, EmacsPrefix::CtrlX);
    // C-x keys
    assert!(key(w, gd::GDK_KEY_h, 0));
    assert_eq!(st.emacs_prefix, EmacsPrefix::None);
    assert_eq!(echo(w), "Mark set (buffer)");
    assert_eq!(cursor(w).min(bound(w)), 0);
    assert_eq!(cursor(w).max(bound(w)), 13);
    let cx: [(i32, gd::GdkModifierType, &str, Option<&str>); 14] = [
        (gd::GDK_KEY_c, ctrl, "[close a.txt]", None),
        (gd::GDK_KEY_C, ctrl, "[close a.txt]", None),
        (gd::GDK_KEY_2, 0, "[split t0 down]", Some("")),
        (gd::GDK_KEY_3, 0, "[split t0 right]", Some("")),
        (gd::GDK_KEY_0, 0, "[close a.txt]", None),
        (gd::GDK_KEY_1, 0, "", Some("")),
        (gd::GDK_KEY_2, ctrl, "", Some("C-x C-2 is undefined")),
        (gd::GDK_KEY_0, alt, "", Some("C-x M-0 is undefined")),
        (gd::GDK_KEY_1, ctrl, "", Some("C-x C-1 is undefined")),
        (gd::GDK_KEY_o, 0, "[next panel]", None),
        (gd::GDK_KEY_Right, ctrl, "", Some("")), // the notebook: page 2
        (gd::GDK_KEY_Left, 0, "", Some("")),     // page 1
        (gd::GDK_KEY_f, ctrl, "", None),
        (gd::GDK_KEY_z, 0, "", Some("C-x z is undefined")),
    ];
    // The tab's page in a notebook of three of the editor panel, the second
    // shown (the real editor: closes ask, answered Cancel, for the buffer
    // made modified; splits make a second view, closed; C-x 1 has no other
    // view to close)
    let panel = gtk4::Box::new(Orientation::Vertical, 0);
    w.app.editor_box.set(Some(panel.upcast_ref()));
    w.bx.append(&panel);
    w.win.set_default_size(1000, 700);
    let nb = Notebook::new();
    panel.append(&nb);
    for _ in 0..3 {
        nb.append_page(&Label::new(Some("p")), None::<&Widget>);
    }
    w.tab.container.set(nb.nth_page(Some(1)).as_ref());
    w.tab.nb.set(Some(&nb));
    nb.set_current_page(Some(1));
    for (keyval, mods, ev, e) in cx {
        let modified = buf(w).is_modified();
        buf(w).set_modified(true);
        assert!(key(w, gd::GDK_KEY_x, ctrl));
        assert!(key(w, keyval, mods));
        log_split(w);
        buf(w).set_modified(modified);
        events_are(ev);
        assert_eq!(nb.current_page(), Some(if keyval == gd::GDK_KEY_Right { 2 } else { 1 }));
        match e {
            Some(e) => assert_eq!(echo(w), e),
            None => assert_eq!(echo(w), ""),
        }
        assert_eq!(st.emacs_prefix, EmacsPrefix::None);
    }
    w.tab.container.clear();
    w.tab.nb.clear();
    // C-x u: undo
    insert_end(w, "!");
    assert!(key(w, gd::GDK_KEY_x, ctrl));
    assert!(key(w, gd::GDK_KEY_U, 0));
    assert_text(w, "one two\nthree");
    assert_eq!(echo(w), "Undo!");
    // M-g
    assert!(key(w, gd::GDK_KEY_G, alt));
    assert_eq!(echo(w), "M-g-");
    assert_eq!(st.emacs_prefix, EmacsPrefix::MetaG);
    assert!(key(w, gd::GDK_KEY_G, 0));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::GotoLine);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "Goto line: ");
    assert_eq!(st.emacs_prefix, EmacsPrefix::None);
    close_mb(w);
    events_clear();
    const MG: [i32; 4] = [gd::GDK_KEY_n, gd::GDK_KEY_N, gd::GDK_KEY_p, gd::GDK_KEY_P];
    for k in MG {
        assert!(key(w, gd::GDK_KEY_g, alt));
        emacs_echo_(w, Some("-"));
        assert!(key(w, k, 0));
        assert_eq!(st.emacs_prefix, EmacsPrefix::None);
        // a message in the echo area
        assert_ne!(echo(w), "-");
        assert_ne!(echo(w), "");
        events_are("");
    }
    assert!(key(w, gd::GDK_KEY_g, alt));
    assert!(key(w, gd::GDK_KEY_z, 0));
    events_are("");
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    // C-h
    assert!(key(w, gd::GDK_KEY_h, ctrl));
    assert_eq!(echo(w), "C-h-");
    assert_eq!(st.emacs_prefix, EmacsPrefix::CtrlH);
    assert!(key(w, gd::GDK_KEY_k, 0));
    assert_eq!(echo(w), "C-h: no help command for this key (C-h . describes the symbol at point)");
    assert_eq!(st.emacs_prefix, EmacsPrefix::None);
    assert!(key(w, gd::GDK_KEY_H, ctrl));
    assert!(key(w, gd::GDK_KEY_period, 0));
    assert_eq!(echo(w), "C-h-");
    assert_eq!(st.emacs_prefix, EmacsPrefix::None);
    // C-M-h is not C-h; C-h after C-x is C-x's
    emacs_echo_(w, Some(""));
    assert!(!key(w, gd::GDK_KEY_h, ctrl | alt));
    assert_eq!(echo(w), "");
    assert!(key(w, gd::GDK_KEY_x, ctrl));
    assert!(key(w, gd::GDK_KEY_h, ctrl));
    assert_eq!(echo(w), "Mark set (buffer)");
    // C-g: the prefix, the mark, the minibuffer
    assert!(key(w, gd::GDK_KEY_space, ctrl));
    assert!(st.emacs_mark_active);
    assert!(key(w, gd::GDK_KEY_x, alt));
    assert!(key(w, gd::GDK_KEY_x, ctrl));
    assert!(key(w, gd::GDK_KEY_G, ctrl));
    assert_eq!(st.emacs_prefix, EmacsPrefix::None);
    assert!(!st.emacs_mark_active);
    assert_eq!(cursor(w), bound(w));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    assert_eq!(echo(w), "Quit");
    assert!(!visible(part!(st.emacs_mb_entry)));
    // a key not Emacs's
    assert!(!key(w, gd::GDK_KEY_a, 0));
    assert!(!key(w, gd::GDK_KEY_F5, ctrl));
    world_free(w);
}

#[track_caller]
fn move_(w: &World, keyval: i32, mods: gd::GdkModifierType, expected: i32) {
    assert!(key(w, keyval, mods));
    assert_eq!(cursor(w), expected);
}

/// C-n / C-p keep the column across shorter lines, with the mark too
fn moves_column() {
    if no_display() {
        return;
    }
    // lines at 0, 9, 12, 13 and 22
    let w = &world_new(Some("a.txt"), "abcdefgh\nab\n\nabcdefgh\nabc");
    let ctrl = gd::GDK_CONTROL_MASK;
    view(&w.tab).set_monospace(true);
    cursor_at(w, 6);
    for at in [11, 12, 19, 25] {
        move_(w, gd::GDK_KEY_n, ctrl, at);
    }
    for at in [19, 12, 11, 6] {
        move_(w, gd::GDK_KEY_p, ctrl, at);
        assert_eq!(bound(w), at);
    }
    // another move starts from its own column
    move_(w, gd::GDK_KEY_n, ctrl, 11);
    move_(w, gd::GDK_KEY_b, ctrl, 10);
    move_(w, gd::GDK_KEY_p, ctrl, 1);
    // the region follows, by the plain arrows too
    cursor_at(w, 6);
    assert!(key(w, gd::GDK_KEY_space, ctrl));
    for at in [11, 12, 19] {
        move_(w, gd::GDK_KEY_n, ctrl, at);
        assert_eq!(bound(w), 6);
    }
    for at in [12, 11, 6] {
        move_(w, gd::GDK_KEY_Up, 0, at);
        assert_eq!(bound(w), 6);
    }
    world_free(w);
}

fn moves() {
    if no_display() {
        return;
    }
    let w = &world_new(Some("a.txt"), "one two\nthree four\nfive");
    let st = &w.st;
    let ctrl = gd::GDK_CONTROL_MASK;
    let alt = gd::GDK_ALT_MASK;
    move_(w, gd::GDK_KEY_f, ctrl, 1);
    move_(w, gd::GDK_KEY_F, ctrl, 2);
    move_(w, gd::GDK_KEY_b, ctrl, 1);
    move_(w, gd::GDK_KEY_B, ctrl, 0);
    move_(w, gd::GDK_KEY_n, ctrl, 8);
    move_(w, gd::GDK_KEY_N, ctrl, 19);
    move_(w, gd::GDK_KEY_p, ctrl, 8);
    move_(w, gd::GDK_KEY_P, ctrl, 0);
    move_(w, gd::GDK_KEY_f, alt, 3);
    move_(w, gd::GDK_KEY_F, alt, 7);
    move_(w, gd::GDK_KEY_b, alt, 4);
    move_(w, gd::GDK_KEY_B, alt, 0);
    move_(w, gd::GDK_KEY_e, ctrl, 7);
    move_(w, gd::GDK_KEY_E, ctrl, 7); // at the end already
    move_(w, gd::GDK_KEY_a, ctrl, 0);
    cursor_at(w, 3);
    move_(w, gd::GDK_KEY_A, ctrl, 0);
    move_(w, gd::GDK_KEY_greater, alt, 23);
    move_(w, gd::GDK_KEY_less, alt, 0);
    assert_eq!(bound(w), 0);
    // plain arrows: GtkTextView's own without the mark
    assert!(!key(w, gd::GDK_KEY_Right, 0));
    // the mark: set, moves extend the region
    cursor_at(w, 4);
    assert!(key(w, gd::GDK_KEY_space, ctrl));
    assert_eq!(echo(w), "Mark set");
    assert!(st.emacs_mark_active);
    assert!(st.emacs_last_set_mark);
    assert_eq!(mark_of(w), 4);
    let mark = st.emacs_mark.clone().unwrap();
    assert_eq!(mark.name().as_deref(), Some("emacs_mark"));
    assert!(mark.is_left_gravity());
    st.edit(|s| s.emacs_last_set_mark = false);
    move_(w, gd::GDK_KEY_f, alt, 7);
    assert_eq!(bound(w), 4);
    move_(w, gd::GDK_KEY_Right, 0, 8);
    move_(w, gd::GDK_KEY_Left, 0, 7);
    move_(w, gd::GDK_KEY_Home, 0, 0);
    move_(w, gd::GDK_KEY_Down, 0, 8);
    move_(w, gd::GDK_KEY_End, 0, 18);
    move_(w, gd::GDK_KEY_Up, 0, 7); // a shorter line: its end
    move_(w, gd::GDK_KEY_Home, 0, 0);
    move_(w, gd::GDK_KEY_f, alt, 3);
    move_(w, gd::GDK_KEY_Home, 0, 0);
    move_(w, gd::GDK_KEY_End, 0, 7);
    move_(w, gd::GDK_KEY_End, 0, 7);
    assert_eq!(bound(w), 4);
    // with a modifier: GtkTextView's
    assert!(!key(w, gd::GDK_KEY_Right, gd::GDK_SHIFT_MASK));
    assert!(!key(w, gd::GDK_KEY_F6, 0));
    // C-SPC C-SPC: the mark deactivated, activated again where it is
    st.edit(|s| s.emacs_last_set_mark = true);
    assert!(key(w, gd::GDK_KEY_space, ctrl));
    assert_eq!(echo(w), "Mark deactivated");
    assert!(!st.emacs_mark_active);
    assert_eq!(cursor(w), 7);
    assert_eq!(bound(w), 7);
    assert!(key(w, gd::GDK_KEY_at, ctrl));
    assert_eq!(echo(w), "Mark activated");
    assert!(st.emacs_mark_active);
    assert_eq!(mark_of(w), 4);
    assert_eq!(bound(w), 4);
    // C-SPC elsewhere moves the mark
    st.edit(|s| s.emacs_last_set_mark = false);
    cursor_at(w, 9);
    assert!(key(w, gd::GDK_KEY_space, ctrl));
    assert_eq!(mark_of(w), 9);
    assert_eq!(echo(w), "Mark set");
    // without a mark, C-SPC C-SPC sets one
    world_free(w);
    let w = &world_new(Some("a.txt"), "abc");
    w.st.edit(|s| s.emacs_last_set_mark = true);
    assert!(key(w, gd::GDK_KEY_space, ctrl));
    assert_eq!(echo(w), "Mark set");
    assert!(w.st.emacs_mark.is_some());
    world_free(w);
}

fn clipboard_text(w: &World) -> Option<String> {
    crate::support::gui::clipboard_text(&view(&w.tab))
}

fn kill_yank() {
    if no_display() {
        return;
    }
    let w = &world_new(Some("a.txt"), "one two\nthree four");
    let st = &w.st;
    let ctrl = gd::GDK_CONTROL_MASK;
    let alt = gd::GDK_ALT_MASK;
    // C-k: to the line end, then the newline
    cursor_at(w, 4);
    assert!(key(w, gd::GDK_KEY_k, ctrl));
    assert_text(w, "one \nthree four");
    assert_eq!(clipboard_text(w).as_deref(), Some("two"));
    assert!(key(w, gd::GDK_KEY_K, ctrl));
    assert_text(w, "one three four");
    assert_eq!(clipboard_text(w).as_deref(), Some("two\n")); // kills in a row make one
                                                             // C-d, M-d, M-DEL
    assert!(key(w, gd::GDK_KEY_d, ctrl));
    assert_text(w, "one hree four");
    assert!(key(w, gd::GDK_KEY_D, alt));
    assert_text(w, "one  four");
    cursor_at(w, 9);
    assert!(key(w, gd::GDK_KEY_d, ctrl)); // at the end: nothing
    assert_text(w, "one  four");
    assert!(key(w, gd::GDK_KEY_BackSpace, alt));
    assert_text(w, "one  ");
    assert!(key(w, gd::GDK_KEY_Delete, alt));
    assert_text(w, "");
    // undo / redo (GTK merges the deletions into undo steps)
    assert!(key(w, gd::GDK_KEY_slash, ctrl));
    assert_eq!(echo(w), "Undo!");
    let t1 = text_of(w);
    assert_ne!(t1, "");
    assert!(key(w, gd::GDK_KEY_underscore, ctrl));
    let t2 = text_of(w);
    assert_ne!(t2, t1);
    emacs_echo_(w, Some(""));
    assert!(key(w, gd::GDK_KEY_underscore, alt));
    assert_text(w, &t1);
    assert_eq!(echo(w), "Redo!");
    // C-S-_ is undo (C-_ comes first): redo never reached that way
    emacs_echo_(w, Some(""));
    assert!(key(w, gd::GDK_KEY_underscore, ctrl | gd::GDK_SHIFT_MASK));
    assert_eq!(echo(w), "Undo!");
    assert_text(w, &t2);
    // the region: M-w copies and deactivates, C-w kills
    set_text(w, "alpha beta");
    cursor_at(w, 0);
    st.edit(|s| s.emacs_last_set_mark = false);
    assert!(key(w, gd::GDK_KEY_space, ctrl));
    move_(w, gd::GDK_KEY_f, alt, 5);
    assert!(key(w, gd::GDK_KEY_W, alt));
    assert_eq!(echo(w), "Kill ring save");
    assert!(!st.emacs_mark_active);
    assert_eq!(bound(w), 5);
    assert_eq!(clipboard_text(w).as_deref(), Some("alpha"));
    // C-y at point, the region dropped first
    st.edit(|s| s.emacs_last_set_mark = false);
    cursor_at(w, 10);
    assert!(key(w, gd::GDK_KEY_space, ctrl));
    move_(w, gd::GDK_KEY_b, alt, 6);
    assert!(key(w, gd::GDK_KEY_y, ctrl));
    assert!(!st.emacs_mark_active);
    settle(w, 100);
    assert_text(w, "alpha alphabeta");
    // C-w
    cursor_at(w, 0);
    st.edit(|s| s.emacs_last_set_mark = false);
    assert!(key(w, gd::GDK_KEY_space, ctrl));
    move_(w, gd::GDK_KEY_f, ctrl, 1);
    assert!(key(w, gd::GDK_KEY_w, ctrl));
    assert_text(w, "lpha alphabeta");
    assert!(!st.emacs_mark_active);
    assert_eq!(clipboard_text(w).as_deref(), Some("a"));
    // the case and fill keys
    events_clear();
    cursor_at(w, 0);
    assert!(key(w, gd::GDK_KEY_u, alt)); // the word upcased
    note_text(w);
    cursor_at(w, 0);
    assert!(key(w, gd::GDK_KEY_L, alt)); // downcased
    note_text(w);
    cursor_at(w, 0);
    assert!(key(w, gd::GDK_KEY_c, alt)); // capitalized
    note_text(w);
    events_are("[LPHA alphabeta][lpha alphabeta][Lpha alphabeta]");
    set_text(w, "aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj kkkk llll mmmm nnnn oooo pppp");
    cursor_at(w, 0);
    assert!(key(w, gd::GDK_KEY_Q, alt)); // filled at 72 columns
    note_text(w);
    events_are("[aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj kkkk llll mmmm nnnn\noooo pppp]");
    // M-%: query replace
    assert!(key(w, gd::GDK_KEY_percent, alt));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::QueryReplaceFind);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "Query replace: ");
    close_mb(w);
    assert!(key(w, gd::GDK_KEY_5, alt | gd::GDK_SHIFT_MASK));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::QueryReplaceFind);
    close_mb(w);
    assert!(!key(w, gd::GDK_KEY_5, alt));
    // code keys: messages without a server
    let code: [(i32, gd::GdkModifierType); 4] = [
        (gd::GDK_KEY_period, alt),
        (gd::GDK_KEY_question, alt),
        (gd::GDK_KEY_comma, alt),
        (gd::GDK_KEY_comma, alt | ctrl),
    ];
    for (k, m) in code {
        emacs_echo_(w, Some("-"));
        assert!(key(w, k, m));
        // a message in the echo area
        assert_ne!(echo(w), "-");
        assert_ne!(echo(w), "");
        events_are("");
    }
    assert!(key(w, gd::GDK_KEY_slash, alt));
    assert!(key(w, gd::GDK_KEY_I, alt | ctrl));
    // C-M-/ is not M-/: undo (C-/)
    emacs_echo_(w, Some(""));
    assert!(key(w, gd::GDK_KEY_slash, alt | ctrl));
    assert_eq!(echo(w), "Undo!");
    assert!(!key(w, gd::GDK_KEY_i, alt));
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
    let w = &world_new(Some("a.txt"), &text);
    let st = &w.st;
    let ctrl = gd::GDK_CONTROL_MASK;
    settle(w, 200);
    let adj = view(&w.tab).vadjustment().unwrap();
    let page = adj.page_size();
    assert!(page > 0.0);
    // a page: the text scrolls and point goes with it
    let mut at = vec![0];
    for (k, m) in [(gd::GDK_KEY_v, ctrl), (gd::GDK_KEY_V, ctrl), (gd::GDK_KEY_v, gd::GDK_ALT_MASK)] {
        assert!(key(w, k, m));
        settle(w, 60);
        at.push(cursor(w));
    }
    assert!(at[0] < at[1] && at[1] < at[2] && at[3] < at[2], "{at:?}");
    assert!(adj.value() > 0.0);
    // C-l: the cursor line middle, top, bottom
    let it = buf(w).iter_at_line(100).unwrap();
    buf(w).place_cursor(&it);
    let (y, h) = view(&w.tab).line_yrange(&it);
    assert_eq!(st.emacs_recenter_step, 0);
    assert!(key(w, gd::GDK_KEY_l, ctrl));
    settle(w, 50);
    assert_eq!(st.emacs_recenter_step, 1);
    assert_near(adj.value(), (y + h / 2 - page as i32 / 2) as f64, 1.5);
    assert!(key(w, gd::GDK_KEY_L, ctrl));
    settle(w, 50);
    assert_eq!(st.emacs_recenter_step, 2);
    assert_near(adj.value(), y as f64, 1.5);
    assert!(key(w, gd::GDK_KEY_l, ctrl));
    settle(w, 50);
    assert_eq!(st.emacs_recenter_step, 0);
    assert_near(adj.value(), (y + h) as f64 - page, 1.5);
    world_free(w);
}

/// C-s / C-r
#[track_caller]
fn search(w: &World, forward: bool) {
    assert!(key(w, if forward { gd::GDK_KEY_s } else { gd::GDK_KEY_R }, gd::GDK_CONTROL_MASK));
    assert_eq!(mini_mode(w), if forward { EmacsMiniMode::IsearchFwd } else { EmacsMiniMode::IsearchBwd });
}

fn steps_len(w: &World) -> usize {
    w.st.emacs_is_steps.as_ref().unwrap().len()
}

/// Press keys written as in Emacs ("C-u C-SPC M-f x DEL"); a key left to
/// GtkTextView types itself, as there, over the selection
fn press(keys: &str) {
    let w = &the_world().expect("the world");
    for name in keys.split_whitespace() {
        let (mut mods, mut k) = (0, name);
        while let Some((m, rest)) =
            k.split_once('-').filter(|(m, rest)| ["C", "M", "S"].contains(m) && !rest.is_empty())
        {
            mods |= match m {
                "C" => gd::GDK_CONTROL_MASK,
                "M" => gd::GDK_ALT_MASK,
                _ => gd::GDK_SHIFT_MASK,
            };
            k = rest;
        }
        let keyval = match k {
            "TAB" if mods & gd::GDK_SHIFT_MASK != 0 => gd::GDK_KEY_ISO_Left_Tab,
            "SPC" => gd::GDK_KEY_space,
            "DEL" => gd::GDK_KEY_BackSpace,
            "RET" => gd::GDK_KEY_Return,
            "TAB" => gd::GDK_KEY_Tab,
            "next" => gd::GDK_KEY_Page_Down,
            "F3" | "<f3>" => gd::GDK_KEY_F3,
            "F4" | "<f4>" => gd::GDK_KEY_F4,
            _ => k.chars().next().unwrap() as i32,
        };
        let app = w.tab.app.get().unwrap();
        // a prompt takes the keys while it is open
        let used = if mini_mode(w) != EmacsMiniMode::None {
            mb_key(w, keyval, mods)
        } else {
            lookin::editor::editor_modes::editor_modes_handle_key(
                app,
                &w.tab,
                gdk_key(keyval as u32),
                0,
                gdk_mods(mods),
            )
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
        if mini_mode(w) != EmacsMiniMode::None {
            if k == "RET" {
                let t = entry(w);
                activate(w, &t);
            } else {
                type_(w, typed);
            }
            continue;
        }
        let b = tab_buffer(&w.tab).unwrap();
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
    let w = &the_world().expect("the world");
    let text = text_of(w);
    let mut out = String::new();
    for (i, c) in text.chars().map(Some).chain([None]).enumerate() {
        if bound(w) == i as i32 && bound(w) != cursor(w) {
            out.push('^');
        }
        if cursor(w) == i as i32 {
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
        let w = &world_new(Some(name), &before.replace('|', ""));
        cursor_at(w, before.chars().position(|c| c == '|').unwrap() as i32);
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
    let w = &world_new(Some("a.txt"), "ab");
    let (ctrl, alt) = (gd::GDK_CONTROL_MASK, gd::GDK_ALT_MASK);
    let claims = |k: i32, mods| emacs_claims_key(&w.tab, gdk_key(k as u32), gdk_mods(mods));
    assert!(claims(gd::GDK_KEY_t, ctrl) && claims(gd::GDK_KEY_t, alt));
    assert!(
        !claims(gd::GDK_KEY_T, ctrl | gd::GDK_SHIFT_MASK) && !claims(gd::GDK_KEY_1, alt) && !claims(gd::GDK_KEY_t, 0)
    );
    press("C-x");
    assert!(claims(gd::GDK_KEY_l, ctrl));
    press("C-g");
    assert!(!claims(gd::GDK_KEY_l, ctrl));
    // what is at point, the words counted, an argument shown, unknown keys
    for (keys, said) in [
        ("C-x =", "Char: a (97, #o141, #x61) point=1 of 2 (0%) column=0"),
        ("M-x c o u n t - w o r d s RET", "Buffer has 1 line, 1 word, and 2 characters"),
        ("C-u - 1 2", "C-u - 12-"),
        ("C-g C-u C-u", "C-u C-u-"),
        ("C-g C-x C-q", "C-x C-q is undefined"),
        ("M-g z", "M-g z is undefined"),
        ("C-e C-t C-t C-a C-t", "Beginning of buffer"),
        ("M-t", "Don't have two things to transpose"),
    ] {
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
        ("a|bc\ndef", "C-x SPC C-n C-f x", "abc\ndex|f"), // typing ends it
        ("a|bc\ndef", "C-x SPC C-n C-f C-g C-w", "a|f"),  // the plain region again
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
fn unescape(s: &str) -> (String, i32) {
    let (mut out, mut at) = (String::new(), 0);
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match if c == '\\' {
            it.next()
        } else {
            out.push(c);
            continue;
        } {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('c') => at = out.chars().count() as i32,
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
    let file =
        std::fs::read_to_string(random.as_deref().unwrap_or("tests/fixtures/emacs/cases.txt")).expect("the cases");
    let (mut played, mut wrong) = (0, 0);
    for line in file.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = line.splitn(3, '\t').collect();
        let [start, keys, expected] = f[..] else { panic!("bad case: {line}") };
        let (text, at) = unescape(start);
        let w = &world_new(Some("a.txt"), &text);
        cursor_at(w, at);
        // C-n goes by the width of the characters
        view(&w.tab).set_monospace(true);
        while glib::MainContext::default().iteration(false) {}
        kill_text(&w.tab, "old".into());
        kill_text(&w.tab, "KILL".into());
        press(keys);
        let mark = get(&w.tab, |s| s.emacs_mark.clone().filter(|_| s.emacs_mark_active));
        let mark = mark.map_or("-".to_string(), |m| m.buffer().unwrap().iter_at_mark(&m).offset().to_string());
        let got = format!(
            "{}\t{}\t{mark}\t{}",
            escape(&text_of(w)),
            cursor(w),
            escape(&last_kill(&w.tab).unwrap_or_default())
        );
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
    check_in("a.c", &[("|l'x'", "M-f", "l|'x'"), ("|a->b", "C-M-f", "a|->b")]);
    check_in(
        "a.json",
        &[
            ("|(a \")\" b) c", "C-M-f", "(a \")\" b)| c"),
            ("(a \")\" b)| c", "C-M-b", "|(a \")\" b) c"),
            ("\"a\\\"b\"| c", "C-M-b", "|\"a\\\"b\" c"),
        ],
    );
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
    let w = &world_new(Some("a.txt"), "abcd\ne\nfghi");
    let b = lookin::editor::editor_defs::tab_buffer(&w.tab).unwrap();
    // the characters tagged, "." the others
    let tagged =
        || -> String {
            let tag = b.tag_table().lookup("emacs_rectangle");
            text_of(w)
                .chars()
                .enumerate()
                .map(|(i, c)| {
                    if c == '\n' || tag.as_ref().is_some_and(|t| b.iter_at_offset(i as i32).has_tag(t)) {
                        c
                    } else {
                        '.'
                    }
                })
                .collect()
        };
    cursor_at(w, 1);
    for (keys, want) in [
        ("C-x SPC", "....\n.\n...."),
        ("C-f C-f", ".bc.\n.\n...."),
        ("C-n", ".bc.\n.\n...."),
        ("C-n", ".bc.\n.\n.gh."),
        ("C-b C-b C-b", "a...\n e\nf..."),
        ("C-x C-x", "a...\n e\nf..."),
        ("C-x SPC", "....\n.\n...."),
    ] {
        press(keys);
        assert_eq!(tagged(), want.replace(' ', ""), "{keys}");
        assert_eq!(b.has_selection(), rectangle(&w.tab).is_none(), "{keys}"); // the plain region at the end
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
        let point = before.replace('^', "").find('|').unwrap() as i32;
        let mark = before.replace('|', "").find('^').map(|m| m as i32);
        let w = &world_new(Some("a.txt"), &before.replace(['|', '^'], ""));
        cursor_at(w, mark.unwrap_or(point));
        if let Some(mark) = mark {
            assert!(key(w, gd::GDK_KEY_space, gd::GDK_CONTROL_MASK));
            let by = point - mark;
            for _ in 0..by.abs() {
                key(w, if by > 0 { gd::GDK_KEY_f } else { gd::GDK_KEY_b }, gd::GDK_CONTROL_MASK);
            }
        }
        assert!(key(w, gd::GDK_KEY_percent, gd::GDK_ALT_MASK));
        activate(w, find);
        activate(w, rep);
        for k in keys.chars() {
            assert_eq!(mini_mode(w), EmacsMiniMode::Query, "{before} {keys}");
            assert!(mb_key(w, k as i32, 0));
        }
        let mut shown = text_of(w);
        shown.insert(cursor(w) as usize, '|');
        assert_eq!((shown.as_str(), echo(w).as_str()), (after, said), "{before} {find} {rep} {keys}");
        assert_eq!(mini_mode(w), EmacsMiniMode::None);
        assert_tag(w, "emacs_isearch", "");
        assert_tag(w, "emacs_isearch_lazy", "");
        // an empty answer: the same pair again
        if said.starts_with("Replaced 3") {
            set_text(w, "a foo");
            cursor_at(w, 0);
            assert!(key(w, gd::GDK_KEY_percent, gd::GDK_ALT_MASK));
            activate(w, "");
            assert!(mb_key(w, gd::GDK_KEY_exclam, 0));
            assert_ne!(text_of(w), "a foo");
            // one undo for all of them; C-g and command keys stop
            assert!(key(w, gd::GDK_KEY_slash, gd::GDK_CONTROL_MASK));
            assert_text(w, "a foo");
            for (k, at) in [(gd::GDK_KEY_g, None), (gd::GDK_KEY_a, Some(0))] {
                cursor_at(w, 0);
                assert!(key(w, gd::GDK_KEY_percent, gd::GDK_ALT_MASK));
                activate(w, "");
                assert!(mb_key(w, k, gd::GDK_CONTROL_MASK));
                assert_eq!(mini_mode(w), EmacsMiniMode::None);
                assert_text(w, "a foo");
                assert!(at.is_none_or(|at| cursor(w) == at)); // C-a ran
            }
        }
        // the text changed under the question: nothing is replaced
        if keys == "!" && find == "a" {
            set_text(w, "a a");
            cursor_at(w, 0);
            assert!(key(w, gd::GDK_KEY_percent, gd::GDK_ALT_MASK));
            activate(w, "");
            set_text(w, "zzz");
            assert!(mb_key(w, gd::GDK_KEY_y, 0));
            assert_text(w, "zzz");
        }
        world_free(w);
    }
}

fn isearch() {
    if no_display() {
        return;
    }
    let w = &world_new(Some("a.txt"), "foo bar foo\nFoo baz foo");
    let st = &w.st;
    let ctrl = gd::GDK_CONTROL_MASK;
    cursor_at(w, 2);
    // the mark stays active (here there is none: a selection is dropped)
    st.edit(|s| s.emacs_mark_active = true);
    buf(w).select_range(&buf(w).iter_at_offset(2), &buf(w).iter_at_offset(5));
    search(w, true);
    assert!(st.emacs_mark_active);
    assert_eq!(st.emacs_is_origin, 2);
    assert_eq!(cursor(w), 2);
    assert_eq!(bound(w), 2);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "I-search: ");
    assert!(!visible(part!(st.emacs_mb_echo)));
    assert!(st.emacs_is_steps.is_some());
    assert_eq!(steps_len(w), 0);
    // typed: the next match from the origin, the others lit, the count
    type_(w, "f");
    assert_eq!(steps_len(w), 1);
    assert!(st.emacs_is_has);
    assert_eq!(st.emacs_is_ms, 8);
    assert_eq!(st.emacs_is_me, 9);
    assert_eq!(cursor(w), 9);
    assert_tag(w, "emacs_isearch", "[8 9]");
    assert_tag(w, "emacs_isearch_lazy", "[0 1] [8 9] [12 13] [20 21]");
    assert_eq!(echo(w), "[2/4]");
    assert!(visible(part!(st.emacs_mb_echo)));
    let table = buf(w).tag_table();
    let tag = |name| table.lookup(name).expect("a tag");
    let current = tag("emacs_isearch");
    assert_eq!(current.priority(), table.size() - 1);
    assert!(tag("emacs_isearch_lazy").priority() < current.priority());
    assert!(prop::<bool>(&current, "background-set"));
    type_(w, "o");
    assert_eq!(st.emacs_is_ms, 8);
    assert_eq!(cursor(w), 10);
    assert_eq!(echo(w), "[2/4]");
    let query = rust_data::<_, String>(&mb_entry(w), "isearch-query");
    assert_eq!(query.unwrap().as_str(), "fo");
    // C-s: the next ones, then failing, then wrapped
    assert!(mb_key(w, gd::GDK_KEY_s, ctrl));
    assert_eq!(st.emacs_is_ms, 12);
    assert_eq!(echo(w), "[3/4]");
    assert!(mb_key(w, gd::GDK_KEY_S, ctrl));
    assert_eq!(st.emacs_is_ms, 20);
    assert_eq!(echo(w), "[4/4]");
    assert!(mb_key(w, gd::GDK_KEY_s, ctrl));
    assert!(st.emacs_is_failing);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "Failing I-search: ");
    assert_eq!(echo(w), "[?/4]");
    assert_eq!(st.emacs_is_ms, 20);
    assert!(mb_key(w, gd::GDK_KEY_s, ctrl));
    assert!(!st.emacs_is_failing);
    assert!(st.emacs_is_wrapped);
    assert_eq!(st.emacs_is_ms, 0);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "Wrapped I-search: ");
    assert_eq!(echo(w), "[1/4]");
    // C-r: the same match, the cursor at its start
    assert!(mb_key(w, gd::GDK_KEY_r, ctrl));
    assert_eq!(st.emacs_is_ms, 0);
    assert_eq!(cursor(w), 0);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "Wrapped I-search backward: ");
    assert!(mb_key(w, gd::GDK_KEY_r, ctrl));
    assert!(st.emacs_is_failing);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "Failing wrapped I-search backward: ");
    assert!(mb_key(w, gd::GDK_KEY_r, ctrl));
    assert_eq!(st.emacs_is_ms, 20);
    assert_eq!(cursor(w), 20);
    assert!(mb_key(w, gd::GDK_KEY_r, ctrl));
    assert_eq!(st.emacs_is_ms, 12);
    // DEL: the steps back one by one
    let n = steps_len(w);
    assert_eq!(n, 10);
    assert!(mb_key(w, gd::GDK_KEY_BackSpace, 0));
    assert_eq!(st.emacs_is_ms, 20);
    assert_eq!(steps_len(w), n - 1);
    for _ in 0..n - 3 {
        assert!(mb_key(w, gd::GDK_KEY_BackSpace, 0));
    }
    assert_eq!(entry(w), "fo");
    assert_eq!(st.emacs_is_ms, 8);
    assert!(st.emacs_is_forward);
    assert!(!st.emacs_is_wrapped);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "I-search: ");
    assert!(mb_key(w, gd::GDK_KEY_BackSpace, 0));
    assert_eq!(entry(w), "f");
    assert!(mb_key(w, gd::GDK_KEY_BackSpace, 0));
    assert_eq!(entry(w), "");
    assert!(!st.emacs_is_has);
    assert_eq!(cursor(w), 2);
    assert_eq!(echo(w), "");
    assert!(!visible(part!(st.emacs_mb_echo)));
    assert_tag(w, "emacs_isearch", "");
    assert_tag(w, "emacs_isearch_lazy", "");
    assert!(mb_key(w, gd::GDK_KEY_BackSpace, 0)); // no step left
    assert_eq!(steps_len(w), 0);
    // C-w: the word after the match
    type_(w, "b");
    assert_eq!(st.emacs_is_ms, 4);
    assert!(mb_key(w, gd::GDK_KEY_w, ctrl));
    assert_eq!(entry(w), "bar");
    assert_eq!(st.emacs_is_me, 7);
    assert_eq!(steps_len(w), 2);
    assert!(mb_key(w, gd::GDK_KEY_BackSpace, 0));
    assert_eq!(entry(w), "b");
    // upper case: case-sensitive
    assert!(mb_key(w, gd::GDK_KEY_BackSpace, 0));
    assert_eq!(entry(w), "");
    assert_eq!(steps_len(w), 0);
    type_(w, "F");
    assert_eq!(st.emacs_is_ms, 12);
    assert_eq!(echo(w), "[1/1]");
    // typing on failing stays failing
    type_(w, "x");
    assert!(st.emacs_is_failing);
    type_(w, "y");
    assert!(st.emacs_is_failing);
    assert_eq!(st.emacs_is_ms, 12);
    // C-g: the failing part dropped first, then cancelled
    assert!(mb_key(w, gd::GDK_KEY_g, ctrl));
    assert_eq!(entry(w), "F");
    assert!(!st.emacs_is_failing);
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::IsearchFwd);
    assert!(mb_key(w, gd::GDK_KEY_Escape, 0));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    assert_eq!(cursor(w), 2);
    assert_eq!(echo(w), "Quit");
    assert_eq!(steps_len(w), 0);
    assert_tag(w, "emacs_isearch", "");
    assert_tag(w, "emacs_isearch_lazy", "");
    assert!(st.emacs_last_search.is_none());
    world_free(w);
}

fn isearch_exit_(w: &World, accept: bool) {
    emacs_isearch_exit(&w.tab, accept);
}

fn isearch_exit() {
    if no_display() {
        return;
    }
    let w = &world_new(Some("a.txt"), "foo bar foo\nbaz");
    let st = &w.st;
    let ctrl = gd::GDK_CONTROL_MASK;
    isearch_exit_(w, true); // not searching: nothing
    assert_eq!(echo(w), "Emacs mode ready");
    // RET: kept, the mark at the origin, the query remembered
    cursor_at(w, 1);
    search(w, true);
    type_(w, "ba");
    assert!(mb_key(w, gd::GDK_KEY_Return, 0));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    assert_eq!(cursor(w), 6);
    assert_eq!(st.emacs_last_search.as_deref(), Some("ba"));
    assert_eq!(mark_of(w), 1);
    assert_eq!(echo(w), "Mark saved where search started");
    assert_tag(w, "emacs_isearch_lazy", "");
    assert!(view(&w.tab).is_focus());
    // a wrapped search accepted: the next one starts unwrapped
    cursor_at(w, 13);
    search(w, true);
    type_(w, "fo");
    assert!(mb_key(w, gd::GDK_KEY_s, ctrl));
    assert!(mb_key(w, gd::GDK_KEY_s, ctrl));
    assert!(st.emacs_is_wrapped);
    isearch_exit_(w, true);
    search(w, true);
    assert!(!st.emacs_is_wrapped);
    type_(w, "o");
    assert_eq!(label(part!(st.emacs_mb_prompt)), "I-search: ");
    isearch_exit_(w, false);
    st.edit(|s| s.emacs_last_search = None);
    st.edit(|s| s.emacs_last_search = Some("ba".into()));
    set_entry(w, "ba");
    cursor_at(w, 6);
    st.edit(|s| s.emacs_is_origin = 1);
    // The entry still holds "ba": the new search starts at point all the
    // same, not where the one before did
    assert!(key(w, gd::GDK_KEY_s, ctrl));
    assert_eq!(st.emacs_is_origin, 6);
    assert_eq!(cursor(w), 6);
    assert_eq!(entry(w), "");
    assert_eq!(steps_len(w), 0);
    isearch_exit_(w, false);
    cursor_at(w, 6);
    // C-s C-s: the last search again; C-r C-r backward
    search(w, true);
    assert!(mb_key(w, gd::GDK_KEY_s, ctrl));
    assert_eq!(entry(w), "ba");
    assert_eq!(st.emacs_is_ms, 12);
    assert_eq!(steps_len(w), 1);
    assert!(mb_key(w, gd::GDK_KEY_KP_Enter, 0));
    assert_eq!(mark_of(w), 6); // moved
    search(w, false);
    assert_eq!(label(part!(st.emacs_mb_prompt)), "I-search backward: ");
    assert!(mb_key(w, gd::GDK_KEY_r, ctrl));
    assert_eq!(st.emacs_is_ms, 12); // ending at the origin
    assert!(mb_key(w, gd::GDK_KEY_r, ctrl));
    assert_eq!(st.emacs_is_ms, 4);
    assert_eq!(cursor(w), 4);
    assert_eq!(echo(w), "[1/2]");
    // backward typing extends at the match
    type_(w, "r");
    assert_eq!(st.emacs_is_ms, 4);
    assert_eq!(entry(w), "bar");
    // accepted where it started: no mark message
    isearch_exit_(w, true);
    cursor_at(w, 3);
    search(w, true);
    isearch_exit_(w, true);
    assert_eq!(echo(w), "");
    assert_eq!(st.emacs_last_search.as_deref(), Some("bar")); // an empty query keeps it
                                                              // C-s with nothing searched before: nothing
    st.edit(|s| s.emacs_last_search = None);
    st.edit(|s| s.emacs_last_search = None);
    search(w, true);
    assert!(mb_key(w, gd::GDK_KEY_s, ctrl));
    assert_eq!(entry(w), "");
    assert_eq!(steps_len(w), 0);
    st.edit(|s| s.emacs_last_search = Some("".into()));
    assert!(mb_key(w, gd::GDK_KEY_s, ctrl));
    assert_eq!(steps_len(w), 0);
    // C-g with an empty query: cancelled
    assert!(mb_key(w, gd::GDK_KEY_G, ctrl));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    // C-g with a failing query from the start: cancelled at once
    search(w, true);
    type_(w, "zz");
    assert!(st.emacs_is_failing);
    assert_eq!(steps_len(w), 2);
    set_entry(w, "q");
    st.edit(|s| s.emacs_is_steps.as_mut().unwrap().clear());
    assert!(mb_key(w, gd::GDK_KEY_g, ctrl));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    assert_eq!(cursor(w), 3);
    // another key: the search ends and the key runs
    search(w, true);
    type_(w, "baz");
    assert!(mb_key(w, gd::GDK_KEY_a, ctrl));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    assert_eq!(st.emacs_last_search.as_deref(), Some("baz"));
    assert_eq!(cursor(w), 12);
    search(w, true);
    type_(w, "foo");
    assert!(mb_key(w, gd::GDK_KEY_x, gd::GDK_ALT_MASK));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::Mx);
    close_mb(w);
    // a motion: ended, the view moves
    cursor_at(w, 0);
    search(w, true);
    type_(w, "bar");
    assert_eq!(cursor(w), 7);
    assert!(mb_key(w, gd::GDK_KEY_Right, 0));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    assert_eq!(cursor(w), 8);
    search(w, true);
    type_(w, "baz");
    assert!(mb_key(w, gd::GDK_KEY_Home, 0));
    assert_eq!(cursor(w), 12);
    // the mark active: the region goes on to the match
    st.edit(|s| s.emacs_last_set_mark = false);
    assert!(key(w, gd::GDK_KEY_space, ctrl));
    search(w, true);
    assert!(st.emacs_mark_active);
    type_(w, "z");
    assert!(mb_key(w, gd::GDK_KEY_Tab, 0));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    // characters and modifiers alone: the entry's
    search(w, true);
    assert!(!mb_key(w, gd::GDK_KEY_a, 0));
    assert!(!mb_key(w, gd::GDK_KEY_Control_L, ctrl));
    assert!(!mb_key(w, gd::GDK_KEY_ISO_Level3_Shift, 0));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::IsearchFwd);
    assert!(mb_key(w, gd::GDK_KEY_BackSpace, ctrl));
    assert_eq!(st.emacs_mini_mode, EmacsMiniMode::None);
    world_free(w);
}

fn isearch_many() {
    if no_display() {
        return;
    }
    let text = "a".repeat(10002);
    let w = &world_new(Some("a.txt"), &text);
    search(w, true);
    type_(w, "a");
    assert_eq!(echo(w), "[1/10000+]");
    assert!(mb_key(w, gd::GDK_KEY_r, gd::GDK_CONTROL_MASK));
    assert!(mb_key(w, gd::GDK_KEY_r, gd::GDK_CONTROL_MASK));
    assert_eq!(echo(w), "[?/10000+]");
    isearch_exit_(w, false);
    world_free(w);
    // C-w with no word left: the rest of the buffer
    let w = &world_new(Some("a.txt"), "foo bar  ");
    search(w, true);
    type_(w, "bar");
    assert!(mb_key(w, gd::GDK_KEY_w, gd::GDK_CONTROL_MASK));
    assert_eq!(entry(w), "bar  ");
    assert_eq!(w.st.emacs_is_me, 9);
    world_free(w);
    // accents: lower case folds, upper case does not
    let w = &world_new(Some("a.txt"), "é É e");
    search(w, true);
    type_(w, "É");
    assert_eq!(echo(w), "[1/1]");
    assert_eq!(w.st.emacs_is_ms, 2);
    assert!(mb_key(w, gd::GDK_KEY_BackSpace, 0));
    type_(w, "é");
    assert_eq!(echo(w), "[1/2]");
    world_free(w);
}
