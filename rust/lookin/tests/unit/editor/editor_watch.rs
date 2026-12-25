//! editor_watch on real files in a temporary folder: disk changes seen
//! (rewritten, same bytes, removed, retargeted), the reload (errors,
//! Latin-1, line ending and final break on every view, cursor kept, not
//! modified, one undo step, messages per mode), the checks (auto reload of
//! a clean Notepad buffer, conflicts with the banner in Notepad and
//! messages in Vim and Emacs, reported once unless forced, the active view
//! of a split preferred, the file monitor's debounced check), the banner's
//! buttons, the save and reload dialogs answered, editor_watch_free(). The
//! comparison is a real Diff tab (support::diff_tab_spy).

use crate::support::app::{app_new, new_notebook, notice};
use crate::support::display::no_display;
use crate::support::editor::{buffer, list_push, list_remove, tab_text as text_of};
use crate::support::gui::{all_of, child, children, click, label_text, visible};
use crate::support::{diff_tab_spy, iterate, setenv, text, tmp_dir, wait_for, Suite};
use gtk4::glib::{self, ControlFlow};
use gtk4::prelude::*;
use gtk4::{Button, Label, Orientation, ScrolledWindow, TextBuffer, TextView, Widget, Window};
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::{App, Tab};
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use lookin::editor::editor_watch::{
    editor_watch_before_save, editor_watch_check_all, editor_watch_check_tab, editor_watch_disk_changed,
    editor_watch_free, editor_watch_is_reloading, editor_watch_record, editor_watch_reload_interactive,
    editor_watch_reload_tab, editor_watch_retarget, editor_watch_set_hooks, editor_watch_sync_view, EditorWatchHooks,
    EDITOR_WATCH_SAVE_CANCEL, EDITOR_WATCH_SAVE_OK, EDITOR_WATCH_SAVE_RELOADED,
};
use lookin::widgets::dialog::{window_overlay_new, AppDialog};
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::path::PathBuf;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "editor_watch",
    display: true,
    cases: &[
        ("disk_changed", disk_changed),
        ("reload", reload),
        ("notice_default", notice_default),
        ("check", check),
        ("banner_buttons", banner_buttons),
        ("check_all", check_all),
        ("before_save", before_save),
        ("reload_interactive", reload_interactive),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// widgets/dialog.rs
const APP_RESPONSE_DELETE_EVENT: c_int = -4;

thread_local! {
    static TMP: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    static AUTO_ANSWER: Cell<c_int> = const { Cell::new(-1) }; // -1: no hooks
    static ANSWER: Cell<c_int> = const { Cell::new(0) }; // button of the next dialog; -1 Escape
}

fn init() {
    setenv("LANGUAGE", "C");
    TMP.with(|t| *t.borrow_mut() = tmp_dir("editor_watch_XXXXXX"));
}

fn fini() {
    let _ = std::fs::remove_dir_all(TMP.with(|t| t.borrow().clone()));
}

fn calls_push(s: &str) {
    CALLS.with(|c| c.borrow_mut().push_str(s));
}

fn calls_clear() {
    CALLS.with(|c| c.borrow_mut().clear());
}

fn hook_auto(_tab: &Tab) -> bool {
    AUTO_ANSWER.get() != 0
}

fn hook_notify(tab: &Tab, msg: &str, is_error: bool) {
    let name = text(&tab.name);
    calls_push(&format!("[{}: {msg} {}]", name.as_deref().unwrap_or("(null)"), is_error as c_int));
}

fn use_hooks(a: c_int) {
    AUTO_ANSWER.set(a);
    let hooks = EditorWatchHooks { auto_reload: Some(hook_auto), notify: Some(hook_notify) };
    editor_watch_set_hooks(if a < 0 { None } else { Some(&hooks) });
}

fn path_of(name: &str) -> String {
    TMP.with(|t| t.borrow().join(name).to_string_lossy().into_owned())
}

fn put(name: &str, data: &[u8]) {
    std::thread::sleep(Duration::from_micros(2000));
    glib::file_set_contents(path_of(name), data).unwrap();
}

fn drop_file(name: &str) {
    let _ = std::fs::remove_file(path_of(name));
}

struct World {
    app: App,
    win: Window,
    bx: gtk4::Box,
}

fn world() -> World {
    let (app, win, bx) = (app_new(), Window::new(), gtk4::Box::new(Orientation::Horizontal, 0));
    app.window.set(Some(&win));
    win.set_child(Some(&window_overlay_new(Some(bx.upcast_ref()))));
    win.present();
    World { app, win, bx }
}

fn tab_new(w: &World, name: &str, text: &str) -> Tab {
    let buffer = TextBuffer::new(None);
    buffer.set_text(text);
    buffer.set_modified(false);
    tab_on(w, name, &buffer)
}

/// A tab of file name on buffer (shared: a split)
fn tab_on(w: &World, name: &str, buffer: &TextBuffer) -> Tab {
    let t = crate::support::editor::tab_new(w.app, Some(&path_of(name)));
    t.name.set(Some(name.as_bytes()));
    t.buffer.set(Some(buffer));
    t.final_break.set(Some(c"\n"));
    t.line_ending.set(Some(c"Unix (LF)"));
    let view = TextView::with_buffer(buffer);
    t.view.set(Some(view.upcast_ref()));
    let scroll = ScrolledWindow::new();
    scroll.set_child(Some(&view));
    t.scroll.set(Some(scroll.upcast_ref()));
    let container = gtk4::Box::new(Orientation::Vertical, 0);
    container.append(&scroll);
    t.container.set(Some(container.upcast_ref()));
    w.bx.append(&container);
    list_push(&w.app.editors, &t);
    t
}

fn world_free(w: &World) {
    editor_watch_free(w.app);
    w.win.destroy();
    w.app.diff_pages.clear();
    w.app.editors.borrow_mut().clear();
    app_events_free(w.app);
    while iterate(false) {}
    use_hooks(-1);
    calls_clear();
}

fn check_text(t: &Tab, want: &str) {
    assert_eq!(text_of(t), want);
}

fn check_calls(want: &str) {
    CALLS.with(|c| {
        assert_eq!(*c.borrow(), want);
        c.borrow_mut().clear();
    });
}

fn banner(t: &Tab) -> Option<Widget> {
    t.container.get().unwrap().first_child().filter(|b| Some(b) != t.scroll.get().as_ref())
}

fn banner_text(t: &Tab, shown: &mut String) -> Option<String> {
    let widgets = children(banner(t).filter(|b| visible(b))?);
    *shown = widgets[1..].iter().map(|b| if visible(b) { '1' } else { '0' }).collect();
    Some(label_text(&widgets[0]))
}

fn button(t: &Tab, k: usize) -> Button {
    child(banner(t).expect("a banner"), k + 1).downcast().unwrap()
}

fn cursor(t: &Tab) -> i32 {
    let b = buffer(t);
    b.iter_at_mark(&b.get_insert()).offset()
}

fn place(t: &Tab, line: i32, col: i32) {
    crate::support::editor::cursor_at_line(t, line, col);
}

fn changed(t: &Tab, removed: Option<&mut bool>) -> bool {
    editor_watch_disk_changed(t, removed)
}

fn set_text(t: &Tab, text: &str) {
    buffer(t).set_text(text);
}

fn set_modified(t: &Tab, m: bool) {
    buffer(t).set_modified(m);
}

fn modified(t: &Tab) -> bool {
    buffer(t).is_modified()
}

fn disk_changed() {
    if no_display() {
        return;
    }
    let w = world();
    put("a.txt", b"one\ntwo\n");
    let t = tab_new(&w, "a.txt", "one\ntwo");
    let mut removed = true;
    assert!(!changed(&t, Some(&mut removed))); // nothing recorded
    assert!(!removed);
    editor_watch_record(&t);
    assert!(!changed(&t, Some(&mut removed)));
    put("a.txt", b"one\nTWO\n");
    assert!(changed(&t, Some(&mut removed)));
    assert!(!removed);
    assert!(changed(&t, None));
    put("a.txt", b"one\ntwo\n"); // the buffer's bytes: the stamp taken
    assert!(!changed(&t, Some(&mut removed)));
    put("a.txt", b"one\ntwo"); // no final break
    assert!(changed(&t, Some(&mut removed)));
    drop_file("a.txt");
    assert!(changed(&t, Some(&mut removed)));
    assert!(removed);
    assert!(changed(&t, None));
    // Retargeted: the new file is the one watched
    put("b.txt", b"bee\n");
    t.path.set(Some(path_of("b.txt").as_bytes()));
    editor_watch_retarget(&t);
    assert!(!changed(&t, Some(&mut removed)));
    put("a.txt", b"again\n");
    assert!(!changed(&t, Some(&mut removed)));
    put("b.txt", b"bee2\n");
    assert!(changed(&t, Some(&mut removed)));
    // Over 2 MiB: never compared with the buffer (a tab without a view)
    let n = 2 * 1024 * 1024 + 1;
    let big = vec![b'x'; n];
    put("big.txt", &big);
    let bt = crate::support::editor::tab_new(w.app, None);
    bt.name.set(Some(b"big.txt"));
    bt.final_break.set(Some(c""));
    bt.path.set(Some(path_of("big.txt").as_bytes()));
    let bb = TextBuffer::new(None);
    bt.buffer.set(Some(&bb));
    bb.set_text(std::str::from_utf8(&big).unwrap());
    editor_watch_record(&bt);
    put("big.txt", &big);
    assert!(changed(&bt, Some(&mut removed)));
    put("big.txt", b"x");
    bb.set_text("x");
    editor_watch_record(&bt);
    put("big.txt", b"x");
    assert!(!changed(&bt, Some(&mut removed))); // small: compared
    bt.path.clear();
    world_free(&w);
}

/// editor_watch_reload_tab(): its result and its error (owned)
fn reload_err(app: App, t: &Tab, notice: bool) -> (bool, Option<String>) {
    match editor_watch_reload_tab(app, t, notice) {
        Ok(()) => (true, None),
        Err(e) => (false, Some(e)),
    }
}

fn reload_tab(app: App, t: &Tab, notice: bool) -> bool {
    editor_watch_reload_tab(app, t, notice).is_ok()
}

fn reload() {
    if no_display() {
        return;
    }
    let w = world();
    use_hooks(0);
    put("r.txt", b"alpha\nbeta\ngamma\n");
    let t = tab_new(&w, "r.txt", "alpha\nbeta\ngamma");
    let split = tab_on(&w, "r.txt", &buffer(&t));
    t.mode.set(EDITOR_MODE_VIM);
    editor_watch_record(&t);
    // Errors
    put("r.txt", b"\x01\x02\x00\x03\xff\xfe");
    let (ok, err) = reload_err(w.app, &t, true);
    assert!(!ok);
    assert_eq!(err.as_deref(), Some("r.txt is now a binary file: not reloaded"));
    put("r.txt", &vec![b'x'; 2 * 1024 * 1024 + 1]);
    let (ok, err) = reload_err(w.app, &t, true);
    assert!(!ok);
    assert_eq!(err.as_deref(), Some("r.txt is too large to reload"));
    drop_file("r.txt");
    let (ok, err) = reload_err(w.app, &t, true);
    assert!(!ok);
    assert_eq!(err.as_deref(), Some("Cannot read r.txt: file does not exist"));
    assert!(!reload_tab(w.app, &t, true));
    check_text(&t, "alpha\nbeta\ngamma");
    check_calls("");
    // Reloaded: CRLF without a final break, one user action, the cursor kept
    buffer(&t).connect_changed(|b| calls_push(&format!("[changed {}]", editor_watch_is_reloading(b) as c_int)));
    put("r.txt", b"alpha\r\nBETA!\r\nc");
    place(&t, 1, 3);
    set_modified(&t, true);
    let (ok, err) = reload_err(w.app, &t, true);
    assert!(ok);
    assert!(err.is_none());
    check_text(&t, "alpha\r\nBETA!\r\nc");
    assert_eq!(cursor(&t), 7 + 3);
    assert!(!modified(&t));
    assert!(!editor_watch_is_reloading(&buffer(&t)));
    assert_eq!(t.line_ending.get().map(|c| c.to_str().unwrap()), Some("Windows (CRLF)"));
    assert_eq!(t.final_break.get().map(|c| c.to_str().unwrap()), Some(""));
    assert_eq!(split.line_ending.get().map(|c| c.to_str().unwrap()), Some("Windows (CRLF)"));
    assert_eq!(split.final_break.get().map(|c| c.to_str().unwrap()), Some(""));
    check_calls("[changed 1][changed 1][r.txt: \"r.txt\" reloaded (changed on disk) 0]");
    buffer(&t).undo();
    check_text(&t, "alpha\nbeta\ngamma");
    calls_clear();
    // Latin-1, the cursor clamped to the shorter line then the last line
    put("r.txt", b"caf\xe9\nab\n");
    place(&t, 1, 4);
    t.mode.set(EDITOR_MODE_EMACS);
    assert!(reload_tab(w.app, &t, true));
    check_text(&t, "café\nab");
    assert_eq!(cursor(&t), 7);
    assert_eq!(t.final_break.get().map(|c| c.to_str().unwrap()), Some("\n"));
    check_calls("[changed 1][changed 1][r.txt: Reverted buffer 'r.txt' 0]");
    put("r.txt", b"x\nab\ny\n"); // past a middle line's end: at its end
    set_text(&t, "line zero\nlong line one\nz");
    place(&t, 1, 9);
    assert!(reload_tab(w.app, &t, false));
    assert_eq!(cursor(&t), 4);
    calls_clear();
    put("r.txt", b"x\n");
    place(&t, 1, 1);
    t.mode.set(EDITOR_MODE_ORGMODE);
    assert!(reload_tab(w.app, &t, true));
    assert_eq!(cursor(&t), 1);
    put("r.txt", b"x\n\nlong line\n");
    place(&t, 0, 0);
    assert!(reload_tab(w.app, &t, true));
    assert_eq!(cursor(&t), 0);
    check_calls(
        "[changed 1][changed 1][r.txt: Reverted buffer 'r.txt' 0][changed 1][changed 1]\
                 [r.txt: Reverted buffer 'r.txt' 0]",
    );
    // Notepad, without notice; without app: only this tab's fields
    t.mode.set(EDITOR_MODE_NOTEPAD);
    t.name.clear();
    put("r.txt", b"n\r\n");
    assert!(reload_tab(w.app, &t, true));
    assert!(reload_tab(w.app, &t, false));
    let want = format!(
        "[changed 1][changed 1][(null): Reloaded {} (changed on disk) 0][changed 1][changed 1]",
        text(&t.path).as_deref().unwrap_or("")
    );
    check_calls(&want);
    t.name.set(Some(b"r.txt"));
    world_free(&w);
}

fn notice_default() {
    if no_display() {
        return;
    }
    let w = world();
    put("d.txt", b"d\n");
    let t = tab_new(&w, "d.txt", "d");
    editor_watch_record(&t);
    put("d.txt", b"dd\n");
    assert!(reload_tab(w.app, &t, true)); // no hooks: app_notice()
    assert_eq!(notice(w.app).as_deref(), Some("Reloaded d.txt (changed on disk)"));
    world_free(&w);
}

fn check_tab(app: App, t: &Tab, force: bool) {
    editor_watch_check_tab(app, t, force);
}

fn check() {
    if no_display() {
        return;
    }
    let w = world();
    put("c.txt", b"c1\n");
    let t = tab_new(&w, "c.txt", "c1");
    let mut shown = String::new();
    // Not recorded yet: recorded
    check_tab(w.app, &t, false);
    assert!(!changed(&t, None));
    // A clean Notepad buffer: reloaded in place
    put("c.txt", b"c2\n");
    check_tab(w.app, &t, false);
    check_text(&t, "c2");
    assert!(banner_text(&t, &mut shown).is_none());
    // Modified: the banner
    set_modified(&t, true);
    put("c.txt", b"c3\n");
    check_tab(w.app, &t, false);
    check_text(&t, "c2");
    assert_eq!(banner_text(&t, &mut shown).as_deref(), Some("This file changed on disk."));
    assert_eq!(shown, "111");
    assert_eq!(button(&t, 2).label().as_deref(), Some("Keep Mine"));
    // Back to the stamp's bytes on disk: the conflict cleared
    put("c.txt", b"c2\n");
    check_tab(w.app, &t, false);
    assert!(banner_text(&t, &mut shown).is_none());
    // Removed
    drop_file("c.txt");
    check_tab(w.app, &t, false);
    assert_eq!(banner_text(&t, &mut shown).as_deref(), Some("This file was removed from disk."));
    assert_eq!(shown, "001");
    assert_eq!(button(&t, 2).label().as_deref(), Some("Keep"));
    // Other modes: no banner; messages once, again when forced
    use_hooks(0);
    t.mode.set(EDITOR_MODE_VIM);
    editor_watch_sync_view(&t);
    assert!(banner_text(&t, &mut shown).is_none());
    check_tab(w.app, &t, false); // this stamp reported already (in Notepad: no message)
    check_calls("");
    check_tab(w.app, &t, true);
    check_calls("[c.txt: W12: Warning: File \"c.txt\" no longer exists 1]");
    check_tab(w.app, &t, false);
    check_calls("");
    put("c.txt", b"c4\n");
    check_tab(w.app, &t, false);
    check_calls("[c.txt: W11: Warning: File \"c.txt\" has changed since editing started (use :e! to reload) 1]");
    t.mode.set(EDITOR_MODE_EMACS);
    put("c.txt", b"c5\n");
    check_tab(w.app, &t, false);
    check_calls("[c.txt: c.txt changed on disk; type M-x revert-buffer to reload 0]");
    drop_file("c.txt");
    t.mode.set(EDITOR_MODE_ORGMODE);
    check_tab(w.app, &t, false);
    check_calls("[c.txt: c.txt no longer exists on disk 0]");
    // The hook's auto reload: a clean Emacs buffer reloaded, or not
    put("c.txt", b"c6\n");
    set_modified(&t, false);
    check_tab(w.app, &t, false);
    check_calls("[c.txt: c.txt changed on disk; type M-x revert-buffer to reload 0]");
    use_hooks(1);
    check_tab(w.app, &t, false);
    check_text(&t, "c6");
    check_calls("[c.txt: Reverted buffer 'c.txt' 0]");
    // A reload failing: the conflict, the error
    put("c.txt", b"\x01\x00\xff");
    t.mode.set(EDITOR_MODE_NOTEPAD);
    check_tab(w.app, &t, false);
    check_calls("[c.txt: c.txt is now a binary file: not reloaded 1]");
    assert_eq!(banner_text(&t, &mut shown).as_deref(), Some("This file changed on disk."));
    world_free(&w);
}

fn banner_buttons() {
    if no_display() {
        return;
    }
    let w = world();
    // Where Diff tabs open: the preview notebook (the editor panel hidden)
    let nb = new_notebook(w.app);
    w.bx.append(&nb);
    let editors = gtk4::Box::new(Orientation::Vertical, 0);
    editors.set_visible(false);
    w.app.editor_box.set(Some(editors.upcast_ref()));
    w.bx.append(&editors);
    put("b.txt", b"disk\n");
    let t = tab_new(&w, "b.txt", "mine");
    editor_watch_record(&t);
    set_modified(&t, true);
    put("b.txt", b"disk \xe9\n");
    check_tab(w.app, &t, false);
    let mut shown = String::new();
    assert!(banner_text(&t, &mut shown).is_some());
    click(button(&t, 0)); // Compare
                          // Not UTF-8: converted (too short to tell Latin-1: a replacement character)
    let mut out = String::new();
    assert!(diff_tab_spy::take(&w.win, &mut out));
    calls_push(&out);
    check_calls(
        "[diff b.txt (Disk ↔ Buffer)|b.txt (On Disk)|b.txt (Current Buffer)|+1  -1  · 1 hunk|\
                 disk \u{fffd}|mine]",
    );
    click(button(&t, 2)); // Keep Mine
    assert!(banner_text(&t, &mut shown).is_none());
    check_tab(w.app, &t, false);
    assert!(banner_text(&t, &mut shown).is_none());
    check_text(&t, "mine");
    put("b.txt", b"disk2\n");
    check_tab(w.app, &t, false);
    assert!(banner_text(&t, &mut shown).is_some());
    click(button(&t, 1)); // Reload
    check_text(&t, "disk2");
    assert!(banner_text(&t, &mut shown).is_none());
    assert_eq!(notice(w.app).as_deref(), Some("Reloaded b.txt (changed on disk)"));
    // Reload failing: the error noticed
    set_modified(&t, true);
    put("b.txt", b"disk3\n");
    check_tab(w.app, &t, false);
    put("b.txt", b"\x01\x00\xff");
    click(button(&t, 1));
    assert_eq!(notice(w.app).as_deref(), Some("b.txt is now a binary file: not reloaded"));
    world_free(&w);
}

fn check_all() {
    if no_display() {
        return;
    }
    let w = world();
    use_hooks(0);
    put("s.txt", b"s\n");
    put("u.txt", b"u\n");
    let active = tab_new(&w, "s.txt", "s");
    let passive = tab_on(&w, "s.txt", &buffer(&active));
    let other = tab_new(&w, "u.txt", "u");
    passive.name.set(Some(b"passive"));
    passive.view_passive.set(true);
    active.mode.set(EDITOR_MODE_VIM);
    passive.mode.set(EDITOR_MODE_EMACS);
    other.mode.set(EDITOR_MODE_EMACS);
    editor_watch_check_all(w.app); // records
    put("s.txt", b"s2\n");
    editor_watch_check_all(w.app);
    check_calls("[s.txt: W11: Warning: File \"s.txt\" has changed since editing started (use :e! to reload) 1]");
    // The passive view first in the list: the active one still checked
    list_remove(&w.app.editors, &active);
    list_push(&w.app.editors, &active);
    editor_watch_check_all(w.app);
    check_calls("");
    put("s.txt", b"s3\n");
    editor_watch_check_all(w.app);
    check_calls("[s.txt: W11: Warning: File \"s.txt\" has changed since editing started (use :e! to reload) 1]");
    // The monitor: a change seen without a call, after the debounce
    use_hooks(1);
    put("u.txt", b"u2\n");
    wait_for(Duration::from_secs(5), || text_of(&other) == "u2");
    assert_eq!(text_of(&other), "u2");
    // After editor_watch_free(): no more
    editor_watch_free(w.app);
    put("u.txt", b"u3\n");
    wait_for(Duration::from_millis(400), || false);
    check_text(&other, "u2");
    world_free(&w);
}

/// Answer the dialog shown in win as ANSWER says, its message and its
/// buttons logged
fn answer_dialog(win: &Window) {
    let Some(d) = all_of::<AppDialog>(win).into_iter().find(|d| d.get_visible()) else { return };
    for l in all_of::<Label>(&d).iter().filter(|l| l.wraps()) {
        calls_push(&format!("{{{}}}", l.text()));
    }
    let buttons: Vec<Button> = all_of::<Button>(&d).into_iter().filter(|b| b.label().is_some()).collect();
    for b in &buttons {
        calls_push(&format!("<{}>", b.label().unwrap()));
    }
    match usize::try_from(ANSWER.get()) {
        Ok(n) => click(&buttons[n]),
        Err(_) => d.response(APP_RESPONSE_DELETE_EVENT),
    }
}

fn answer_source(w: &World) -> glib::SourceId {
    let win = w.win.clone();
    glib::timeout_add_local(Duration::from_millis(10), move || {
        answer_dialog(&win);
        ControlFlow::Continue
    })
}

fn before(app: App, t: &Tab) -> c_int {
    editor_watch_before_save(app, t)
}

fn before_save() {
    if no_display() {
        return;
    }
    let w = world();
    let src = answer_source(&w);
    put("v.txt", b"v\n");
    let t = tab_new(&w, "v.txt", "mine");
    assert_eq!(before(w.app, &t), EDITOR_WATCH_SAVE_OK); // no stamp
    editor_watch_record(&t);
    assert_eq!(before(w.app, &t), EDITOR_WATCH_SAVE_OK);
    check_calls("");
    put("v.txt", b"v2\n");
    ANSWER.set(0);
    assert_eq!(before(w.app, &t), EDITOR_WATCH_SAVE_CANCEL);
    check_calls(
        "{“v.txt” has changed on disk since it was opened. Overwrite it with your changes, or reload from \
                 disk?}<_Cancel><_Reload><_Overwrite>",
    );
    ANSWER.set(-1);
    assert_eq!(before(w.app, &t), EDITOR_WATCH_SAVE_CANCEL);
    calls_clear();
    ANSWER.set(2);
    assert_eq!(before(w.app, &t), EDITOR_WATCH_SAVE_OK);
    check_text(&t, "mine");
    calls_clear();
    ANSWER.set(1);
    assert_eq!(before(w.app, &t), EDITOR_WATCH_SAVE_RELOADED);
    check_text(&t, "v2");
    assert_eq!(notice(w.app).as_deref(), Some("Reloaded v.txt (changed on disk)"));
    calls_clear();
    drop_file("v.txt");
    ANSWER.set(1);
    assert_eq!(before(w.app, &t), EDITOR_WATCH_SAVE_OK);
    check_calls("{“v.txt” was removed from disk. Save the current buffer anyway?}<_Cancel><_Save>");
    check_calls("");
    src.remove();
    world_free(&w);
}

fn reload_interactive() {
    if no_display() {
        return;
    }
    let w = world();
    let src = answer_source(&w);
    use_hooks(0);
    put("i.txt", b"disk\n");
    let t = tab_new(&w, "i.txt", "mine");
    set_modified(&t, true);
    ANSWER.set(0);
    editor_watch_reload_interactive(w.app, &t);
    check_calls("{Discard unsaved changes in “i.txt” and reload from disk?}<_Cancel><_Reload>");
    check_text(&t, "mine");
    ANSWER.set(1);
    editor_watch_reload_interactive(w.app, &t);
    check_text(&t, "disk");
    check_calls(
        "{Discard unsaved changes in “i.txt” and reload from disk?}<_Cancel><_Reload>\
                 [i.txt: Reloaded i.txt (changed on disk) 0]",
    );
    // A note, saved by itself: no question
    set_text(&t, "mine");
    t.is_buffer.set(true);
    set_modified(&t, false);
    editor_watch_reload_interactive(w.app, &t);
    check_text(&t, "disk");
    check_calls("[i.txt: Reloaded i.txt (changed on disk) 0]");
    drop_file("i.txt");
    editor_watch_reload_interactive(w.app, &t);
    check_calls("[i.txt: Cannot read i.txt: file does not exist 1]");
    src.remove();
    world_free(&w);
}
