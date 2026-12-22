//! editor_watch on real files in a temporary folder: disk changes seen
//! (rewritten, same bytes, removed, retargeted), the reload (errors,
//! Latin-1, line ending and final break on every view, cursor kept, not
//! modified, one undo step, messages per mode), the checks (auto reload of
//! a clean Notepad buffer, conflicts with the banner in Notepad and
//! messages in Vim and Emacs, reported once unless forced, the active view
//! of a split preferred, the file monitor's debounced check), the banner's
//! buttons, the save and reload dialogs answered, editor_watch_free(). The
//! comparison is a real Diff tab (support::diff_tab_spy).

use crate::support::app::{gstr, notice};
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, diff_tab_spy, iterate, owned, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::{GtkTextBuffer, GtkWidget};
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use lookin::editor::editor_watch::{
    editor_watch_before_save, editor_watch_check_all, editor_watch_check_tab, editor_watch_disk_changed,
    editor_watch_free, editor_watch_is_reloading, editor_watch_record, editor_watch_reload_interactive,
    editor_watch_reload_tab, editor_watch_retarget, editor_watch_set_hooks, editor_watch_sync_view, EditorWatchHooks,
    EDITOR_WATCH_SAVE_CANCEL, EDITOR_WATCH_SAVE_OK, EDITOR_WATCH_SAVE_RELOADED,
};
use lookin::widgets::dialog::app_dialog_get_type;
use crate::support::dialog::{app_dialog_response, app_dialog_window_overlay_new};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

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

// src/widgets/dialog.h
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

fn hook_auto(_tab: *mut EditorTab) -> bool {
    AUTO_ANSWER.get() != 0
}

fn hook_notify(tab: *mut EditorTab, msg: &str, is_error: bool) {
    // SAFETY: the tab of the world, its name NULL or a C string
    let name = unsafe { crate::support::text(&(*tab).name) };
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
    let p = cstr(&path_of(name));
    // SAFETY: a path, bytes of their length
    let ok = unsafe {
        glib::ffi::g_file_set_contents(p.as_ptr(), data.as_ptr().cast(), data.len() as isize, null_mut())
    };
    assert_ne!(ok, 0);
}

fn drop_file(name: &str) {
    let _ = std::fs::remove_file(path_of(name));
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
    bx: *mut GtkWidget,
}

fn world() -> World {
    // SAFETY: a zeroed AppData (valid zeroed), GTK started
    unsafe {
        let w = World {
            app: crate::support::app::app_new(),
            win: g::gtk_window_new(),
            bx: g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0),
        };
        (*w.app).window.set_ptr(w.win.cast());
        g::gtk_window_set_child(w.win.cast(), app_dialog_window_overlay_new(w.bx));
        g::gtk_window_present(w.win.cast());
        w
    }
}

fn tab_new(w: &World, name: &str, shared: *mut GtkTextBuffer, text: Option<&str>) -> *mut EditorTab {
    // SAFETY: a zeroed EditorTab (valid zeroed), its widgets made
    unsafe {
        let t = crate::support::editor::tab_new(std::ptr::null_mut(), None);
        (*t).app = w.app;
        (*t).name.set(lookin::glib::take(gstr(name)).as_deref());
        (*t).path.set(lookin::glib::take(gstr(&path_of(name))).as_deref());
        (*t).buffer.set_ptr(if shared.is_null() {
            g::gtk_text_buffer_new(null_mut())
        } else {
            glib::gobject_ffi::g_object_ref(shared.cast()).cast()
        });
        if shared.is_null() {
            let c = cstr(text.unwrap_or(""));
            g::gtk_text_buffer_set_text((*t).buffer.ptr(), c.as_ptr(), -1);
            g::gtk_text_buffer_set_modified((*t).buffer.ptr(), 0);
        }
        (*t).final_break.set(Some(c"\n"));
        (*t).line_ending.set(Some(c"Unix (LF)"));
        (*t).view.set_ptr(g::gtk_text_view_new_with_buffer((*t).buffer.ptr()));
        (*t).scroll.set_ptr(g::gtk_scrolled_window_new());
        g::gtk_scrolled_window_set_child((*t).scroll.ptr().cast(), (*t).view.ptr());
        (*t).container.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_box_append((*t).container.ptr().cast(), (*t).scroll.ptr());
        g::gtk_box_append(w.bx.cast(), (*t).container.ptr());
        (*w.app).editors = glib::ffi::g_list_append((*w.app).editors.cast(), t.cast()).cast();
        t
    }
}

fn world_free(w: &World) {
    // SAFETY: a world of world(), its tabs
    unsafe {
        editor_watch_free(w.app);
        g::gtk_window_destroy(w.win.cast());
        if !(*w.app).diff_pages.is_null() {
            glib::ffi::g_ptr_array_unref((*w.app).diff_pages.cast());
            (*w.app).diff_pages = null_mut();
        }
        let mut l = (*w.app).editors as *mut glib::ffi::GList;
        while !l.is_null() {
            let t = (*l).data as *mut EditorTab;
            glib::gobject_ffi::g_object_unref((*t).buffer.ptr().cast());
            (*t).name.clear();
            (*t).path.clear();
            crate::support::editor::tab_free(t);
            l = (*l).next;
        }
        glib::ffi::g_list_free((*w.app).editors.cast());
        app_events_free(w.app);
    }
    while iterate(false) {}
    use_hooks(-1);
    calls_clear();
}

fn text_of(t: *mut EditorTab) -> String {
    // SAFETY: a tab's buffer
    unsafe {
        let (mut a, mut b) = (std::mem::zeroed::<g::GtkTextIter>(), std::mem::zeroed::<g::GtkTextIter>());
        g::gtk_text_buffer_get_bounds((*t).buffer.ptr(), &mut a, &mut b);
        owned(g::gtk_text_buffer_get_text((*t).buffer.ptr(), &a, &b, 1)).unwrap_or_default()
    }
}

fn check_text(t: *mut EditorTab, want: &str) {
    assert_eq!(text_of(t), want);
}

fn check_calls(want: &str) {
    CALLS.with(|c| {
        assert_eq!(*c.borrow(), want);
        c.borrow_mut().clear();
    });
}

fn banner(t: *mut EditorTab) -> *mut GtkWidget {
    // SAFETY: a tab's container
    unsafe {
        let b = g::gtk_widget_get_first_child((*t).container.ptr());
        if b == (*t).scroll.ptr() {
            null_mut()
        } else {
            b
        }
    }
}

/// The banner shown: its text, else None; buttons' visibility in shown
fn banner_text(t: *mut EditorTab, shown: &mut String) -> Option<String> {
    let b = banner(t);
    // SAFETY: the banner's widgets
    unsafe {
        if b.is_null() || g::gtk_widget_get_visible(b) == 0 {
            return None;
        }
        let label = g::gtk_widget_get_first_child(b);
        shown.clear();
        let mut c = g::gtk_widget_get_next_sibling(label);
        while !c.is_null() {
            shown.push(if g::gtk_widget_get_visible(c) != 0 { '1' } else { '0' });
            c = g::gtk_widget_get_next_sibling(c);
        }
        borrowed(g::gtk_label_get_text(label.cast())).map(str::to_string)
    }
}

fn button(t: *mut EditorTab, k: i32) -> *mut GtkWidget {
    // SAFETY: the banner's widgets
    unsafe {
        let mut c = g::gtk_widget_get_first_child(banner(t));
        for _ in 0..=k {
            c = g::gtk_widget_get_next_sibling(c);
        }
        c
    }
}

fn button_label(b: *mut GtkWidget) -> Option<String> {
    // SAFETY: a button
    unsafe { borrowed(g::gtk_button_get_label(b.cast())).map(str::to_string) }
}

fn click(b: *mut GtkWidget) {
    // SAFETY: a button
    unsafe { glib::gobject_ffi::g_signal_emit_by_name(b.cast(), c"clicked".as_ptr()) };
}

fn cursor(t: *mut EditorTab) -> i32 {
    // SAFETY: a tab's buffer
    unsafe {
        let mut c = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_iter_at_mark((*t).buffer.ptr(), &mut c, g::gtk_text_buffer_get_insert((*t).buffer.ptr()));
        g::gtk_text_iter_get_offset(&c)
    }
}

fn place(t: *mut EditorTab, line: i32, col: i32) {
    // SAFETY: a tab's buffer
    unsafe {
        let mut it = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_iter_at_line_offset((*t).buffer.ptr(), &mut it, line, col);
        g::gtk_text_buffer_place_cursor((*t).buffer.ptr(), &it);
    }
}

fn changed(t: *mut EditorTab, removed: Option<&mut bool>) -> bool {
    editor_watch_disk_changed(t, removed)
}

fn set_text(t: *mut EditorTab, text: &str) {
    let c = cstr(text);
    // SAFETY: a tab's buffer
    unsafe { g::gtk_text_buffer_set_text((*t).buffer.ptr(), c.as_ptr(), -1) };
}

fn set_modified(t: *mut EditorTab, m: bool) {
    // SAFETY: a tab's buffer
    unsafe { g::gtk_text_buffer_set_modified((*t).buffer.ptr(), m as c_int) };
}

fn modified(t: *mut EditorTab) -> bool {
    // SAFETY: a tab's buffer
    unsafe { g::gtk_text_buffer_get_modified((*t).buffer.ptr()) != 0 }
}

fn disk_changed() {
    if no_display() {
        return;
    }
    let w = world();
    put("a.txt", b"one\ntwo\n");
    let t = tab_new(&w, "a.txt", null_mut(), Some("one\ntwo"));
    let mut removed = true;
    assert!(!changed(t, Some(&mut removed))); // nothing recorded
    assert!(!removed);
    // SAFETY: the tabs of the world; the big tab's strings outlive it
    unsafe {
        editor_watch_record(t);
        assert!(!changed(t, Some(&mut removed)));
        put("a.txt", b"one\nTWO\n");
        assert!(changed(t, Some(&mut removed)));
        assert!(!removed);
        assert!(changed(t, None));
        put("a.txt", b"one\ntwo\n"); // the buffer's bytes: the stamp taken
        assert!(!changed(t, Some(&mut removed)));
        put("a.txt", b"one\ntwo"); // no final break
        assert!(changed(t, Some(&mut removed)));
        drop_file("a.txt");
        assert!(changed(t, Some(&mut removed)));
        assert!(removed);
        assert!(changed(t, None));
        // Retargeted: the new file is the one watched
        put("b.txt", b"bee\n");
        (*t).path.set(lookin::glib::take(gstr(&path_of("b.txt"))).as_deref());
        editor_watch_retarget(t);
        assert!(!changed(t, Some(&mut removed)));
        put("a.txt", b"again\n");
        assert!(!changed(t, Some(&mut removed)));
        put("b.txt", b"bee2\n");
        assert!(changed(t, Some(&mut removed)));
        assert!(!changed(null_mut(), Some(&mut removed)));
        // Over 2 MiB: never compared with the buffer (a tab without a view)
        let n = 2 * 1024 * 1024 + 1;
        let big = vec![b'x'; n];
        put("big.txt", &big);
        let mut bt: EditorTab = EditorTab::default();
        bt.app = w.app;
        bt.name.set(lookin::glib::cstr(c"big.txt".as_ptr() as *mut c_char));
        bt.final_break.set(Some(c""));
        bt.path.set(lookin::glib::take(gstr(&path_of("big.txt"))).as_deref());
        bt.buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        g::gtk_text_buffer_set_text(bt.buffer.ptr(), big.as_ptr().cast(), n as c_int);
        editor_watch_record(&mut bt);
        put("big.txt", &big);
        assert!(changed(&mut bt, Some(&mut removed)));
        put("big.txt", b"x");
        g::gtk_text_buffer_set_text(bt.buffer.ptr(), c"x".as_ptr(), -1);
        editor_watch_record(&mut bt);
        put("big.txt", b"x");
        assert!(!changed(&mut bt, Some(&mut removed))); // small: compared
        glib::gobject_ffi::g_object_unref(bt.buffer.ptr().cast());
        bt.path.clear();
    }
    world_free(&w);
}

/// editor_watch_is_reloading() of a buffer
fn reloading(b: *mut GtkTextBuffer) -> c_int {
    // SAFETY: a live buffer, borrowed for the call
    let b: glib::translate::Borrowed<gtk4::TextBuffer> = unsafe { glib::translate::from_glib_borrow(b) };
    editor_watch_is_reloading(&*b) as c_int
}

unsafe extern "C" fn on_changed(b: *mut GtkTextBuffer, _data: *mut c_void) {
    calls_push(&format!("[changed {}]", reloading(b)));
}

/// editor_watch_reload_tab(): its result and its error (owned)
fn reload_err(app: *mut AppData, t: *mut EditorTab, notice: bool) -> (bool, Option<String>) {
    match editor_watch_reload_tab(app, t, notice) {
        Ok(()) => (true, None),
        Err(e) => (false, Some(e)),
    }
}

fn reload_tab(app: *mut AppData, t: *mut EditorTab, notice: bool) -> bool {
    editor_watch_reload_tab(app, t, notice).is_ok()
}

fn reload() {
    if no_display() {
        return;
    }
    let w = world();
    use_hooks(0);
    put("r.txt", b"alpha\nbeta\ngamma\n");
    let t = tab_new(&w, "r.txt", null_mut(), Some("alpha\nbeta\ngamma"));
    // SAFETY: the tab's buffer
    let split = tab_new(&w, "r.txt", unsafe { (*t).buffer.ptr() }, None);
    // SAFETY: the tabs of the world
    unsafe {
        (*t).mode.set(EDITOR_MODE_VIM);
        editor_watch_record(t);
        // Errors
        let (ok, err) = reload_err(w.app, null_mut(), true);
        assert!(!ok);
        assert_eq!(err.as_deref(), Some("No file to reload"));
        put("r.txt", b"\x01\x02\x00\x03\xff\xfe");
        let (ok, err) = reload_err(w.app, t, true);
        assert!(!ok);
        assert_eq!(err.as_deref(), Some("r.txt is now a binary file: not reloaded"));
        put("r.txt", &vec![b'x'; 2 * 1024 * 1024 + 1]);
        let (ok, err) = reload_err(w.app, t, true);
        assert!(!ok);
        assert_eq!(err.as_deref(), Some("r.txt is too large to reload"));
        drop_file("r.txt");
        let (ok, err) = reload_err(w.app, t, true);
        assert!(!ok);
        assert_eq!(err.as_deref(), Some("Cannot read r.txt: file does not exist"));
        assert!(!reload_tab(w.app, t, true));
        check_text(t, "alpha\nbeta\ngamma");
        check_calls("");
        // Reloaded: CRLF without a final break, one user action, the cursor kept
        let handler: unsafe extern "C" fn(*mut GtkTextBuffer, *mut c_void) = on_changed;
        glib::gobject_ffi::g_signal_connect_data(
            (*t).buffer.ptr().cast(), c"changed".as_ptr(),
            Some(std::mem::transmute::<unsafe extern "C" fn(*mut GtkTextBuffer, *mut c_void), unsafe extern "C" fn()>(handler)),
            null_mut(), None, 0);
        put("r.txt", b"alpha\r\nBETA!\r\nc");
        place(t, 1, 3);
        set_modified(t, true);
        let (ok, err) = reload_err(w.app, t, true);
        assert!(ok);
        assert!(err.is_none());
        check_text(t, "alpha\r\nBETA!\r\nc");
        assert_eq!(cursor(t), 7 + 3);
        assert!(!modified(t));
        assert_eq!(reloading((*t).buffer.ptr()), 0);
        assert_eq!((*t).line_ending.get().map(|c| c.to_str().unwrap()), Some("Windows (CRLF)"));
        assert_eq!((*t).final_break.get().map(|c| c.to_str().unwrap()), Some(""));
        assert_eq!((*split).line_ending.get().map(|c| c.to_str().unwrap()), Some("Windows (CRLF)"));
        assert_eq!((*split).final_break.get().map(|c| c.to_str().unwrap()), Some(""));
        check_calls("[changed 1][changed 1][r.txt: \"r.txt\" reloaded (changed on disk) 0]");
        g::gtk_text_buffer_undo((*t).buffer.ptr());
        check_text(t, "alpha\nbeta\ngamma");
        calls_clear();
        // Latin-1, the cursor clamped to the shorter line then the last line
        put("r.txt", b"caf\xe9\nab\n");
        place(t, 1, 4);
        (*t).mode.set(EDITOR_MODE_EMACS);
        assert!(reload_tab(w.app, t, true));
        check_text(t, "café\nab");
        assert_eq!(cursor(t), 7);
        assert_eq!((*t).final_break.get().map(|c| c.to_str().unwrap()), Some("\n"));
        check_calls("[changed 1][changed 1][r.txt: Reverted buffer 'r.txt' 0]");
        put("r.txt", b"x\nab\ny\n"); // past a middle line's end: at its end
        set_text(t, "line zero\nlong line one\nz");
        place(t, 1, 9);
        assert!(reload_tab(w.app, t, false));
        assert_eq!(cursor(t), 4);
        calls_clear();
        put("r.txt", b"x\n");
        place(t, 1, 1);
        (*t).mode.set(EDITOR_MODE_ORGMODE);
        assert!(reload_tab(w.app, t, true));
        assert_eq!(cursor(t), 1);
        put("r.txt", b"x\n\nlong line\n");
        place(t, 0, 0);
        assert!(reload_tab(w.app, t, true));
        assert_eq!(cursor(t), 0);
        check_calls("[changed 1][changed 1][r.txt: Reverted buffer 'r.txt' 0][changed 1][changed 1]\
                     [r.txt: Reverted buffer 'r.txt' 0]");
        // Notepad, without notice; without app: only this tab's fields
        (*t).mode.set(EDITOR_MODE_NOTEPAD);
        (*t).name.clear();
        (*t).name.clear();
        put("r.txt", b"n\r\n");
        assert!(reload_tab(w.app, t, true));
        assert!(reload_tab(w.app, t, false));
        let want = format!("[changed 1][changed 1][(null): Reloaded {} (changed on disk) 0][changed 1][changed 1]",
                           crate::support::text(&(*t).path).as_deref().unwrap_or(""));
        check_calls(&want);
        (*split).final_break.set(Some(c"\n"));
        (*t).final_break.set(Some(c"\n"));
        assert!(reload_tab(null_mut(), t, false));
        assert_eq!((*t).final_break.get().map(|c| c.to_str().unwrap()), Some("\r\n"));
        assert_eq!((*split).final_break.get().map(|c| c.to_str().unwrap()), Some("\n"));
        (*t).name.set(lookin::glib::take(gstr("r.txt")).as_deref());
    }
    world_free(&w);
}

fn notice_default() {
    if no_display() {
        return;
    }
    let w = world();
    put("d.txt", b"d\n");
    let t = tab_new(&w, "d.txt", null_mut(), Some("d"));
    editor_watch_record(t);
    put("d.txt", b"dd\n");
    assert!(reload_tab(w.app, t, true)); // no hooks: app_notice()
    assert_eq!(notice(w.app).as_deref(), Some("Reloaded d.txt (changed on disk)"));
    world_free(&w);
}

fn check_tab(app: *mut AppData, t: *mut EditorTab, force: bool) {
    editor_watch_check_tab(app, t, force);
}

fn check() {
    if no_display() {
        return;
    }
    let w = world();
    put("c.txt", b"c1\n");
    let t = tab_new(&w, "c.txt", null_mut(), Some("c1"));
    let mut shown = String::new();
    // Not recorded yet: recorded
    check_tab(w.app, t, false);
    assert!(!changed(t, None));
    // A clean Notepad buffer: reloaded in place
    put("c.txt", b"c2\n");
    check_tab(w.app, t, false);
    check_text(t, "c2");
    assert!(banner_text(t, &mut shown).is_none());
    // Modified: the banner
    set_modified(t, true);
    put("c.txt", b"c3\n");
    check_tab(w.app, t, false);
    check_text(t, "c2");
    assert_eq!(banner_text(t, &mut shown).as_deref(), Some("This file changed on disk."));
    assert_eq!(shown, "111");
    assert_eq!(button_label(button(t, 2)).as_deref(), Some("Keep Mine"));
    // Back to the stamp's bytes on disk: the conflict cleared
    put("c.txt", b"c2\n");
    check_tab(w.app, t, false);
    assert!(banner_text(t, &mut shown).is_none());
    // Removed
    drop_file("c.txt");
    check_tab(w.app, t, false);
    assert_eq!(banner_text(t, &mut shown).as_deref(), Some("This file was removed from disk."));
    assert_eq!(shown, "001");
    assert_eq!(button_label(button(t, 2)).as_deref(), Some("Keep"));
    // Other modes: no banner; messages once, again when forced
    use_hooks(0);
    // SAFETY: the tab of the world
    unsafe {
        (*t).mode.set(EDITOR_MODE_VIM);
        editor_watch_sync_view(t);
    }
    assert!(banner_text(t, &mut shown).is_none());
    check_tab(w.app, t, false); // this stamp reported already (in Notepad: no message)
    check_calls("");
    check_tab(w.app, t, true);
    check_calls("[c.txt: W12: Warning: File \"c.txt\" no longer exists 1]");
    check_tab(w.app, t, false);
    check_calls("");
    put("c.txt", b"c4\n");
    check_tab(w.app, t, false);
    check_calls("[c.txt: W11: Warning: File \"c.txt\" has changed since editing started (use :e! to reload) 1]");
    // SAFETY: the tab of the world
    unsafe { (*t).mode.set(EDITOR_MODE_EMACS) };
    put("c.txt", b"c5\n");
    check_tab(w.app, t, false);
    check_calls("[c.txt: c.txt changed on disk; type M-x revert-buffer to reload 0]");
    drop_file("c.txt");
    // SAFETY: the tab of the world
    unsafe { (*t).mode.set(EDITOR_MODE_ORGMODE) };
    check_tab(w.app, t, false);
    check_calls("[c.txt: c.txt no longer exists on disk 0]");
    // The hook's auto reload: a clean Emacs buffer reloaded, or not
    put("c.txt", b"c6\n");
    set_modified(t, false);
    check_tab(w.app, t, false);
    check_calls("[c.txt: c.txt changed on disk; type M-x revert-buffer to reload 0]");
    use_hooks(1);
    check_tab(w.app, t, false);
    check_text(t, "c6");
    check_calls("[c.txt: Reverted buffer 'c.txt' 0]");
    // A reload failing: the conflict, the error
    put("c.txt", b"\x01\x00\xff");
    // SAFETY: the tab of the world
    unsafe { (*t).mode.set(EDITOR_MODE_NOTEPAD) };
    check_tab(w.app, t, false);
    check_calls("[c.txt: c.txt is now a binary file: not reloaded 1]");
    assert_eq!(banner_text(t, &mut shown).as_deref(), Some("This file changed on disk."));
    check_tab(null_mut(), t, false);
    check_tab(w.app, null_mut(), false);
    world_free(&w);
}

fn banner_buttons() {
    if no_display() {
        return;
    }
    let w = world();
    // Where Diff tabs open: the preview notebook (the editor panel hidden)
    // SAFETY: the world's app and widgets
    unsafe {
        (*w.app).notebook.set_ptr(g::gtk_notebook_new());
        g::gtk_box_append(w.bx.cast(), (*w.app).notebook.ptr());
        (*w.app).editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_widget_set_visible((*w.app).editor_box.ptr(), 0);
        g::gtk_box_append(w.bx.cast(), (*w.app).editor_box.ptr());
    }
    put("b.txt", b"disk\n");
    let t = tab_new(&w, "b.txt", null_mut(), Some("mine"));
    editor_watch_record(t);
    set_modified(t, true);
    put("b.txt", b"disk \xe9\n");
    check_tab(w.app, t, false);
    let mut shown = String::new();
    assert!(banner_text(t, &mut shown).is_some());
    click(button(t, 0)); // Compare
    // Not UTF-8: converted (too short to tell Latin-1: a replacement character)
    let mut out = String::new();
    assert!(diff_tab_spy::take(w.win, &mut out));
    calls_push(&out);
    check_calls("[diff b.txt (Disk ↔ Buffer)|b.txt (On Disk)|b.txt (Current Buffer)|+1  -1  · 1 hunk|\
                 disk \u{fffd}|mine]");
    click(button(t, 2)); // Keep Mine
    assert!(banner_text(t, &mut shown).is_none());
    check_tab(w.app, t, false);
    assert!(banner_text(t, &mut shown).is_none());
    check_text(t, "mine");
    put("b.txt", b"disk2\n");
    check_tab(w.app, t, false);
    assert!(banner_text(t, &mut shown).is_some());
    click(button(t, 1)); // Reload
    check_text(t, "disk2");
    assert!(banner_text(t, &mut shown).is_none());
    assert_eq!(notice(w.app).as_deref(), Some("Reloaded b.txt (changed on disk)"));
    // Reload failing: the error noticed
    set_modified(t, true);
    put("b.txt", b"disk3\n");
    check_tab(w.app, t, false);
    put("b.txt", b"\x01\x00\xff");
    click(button(t, 1));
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
    let active = tab_new(&w, "s.txt", null_mut(), Some("s"));
    // SAFETY: the tab's buffer
    let passive = tab_new(&w, "s.txt", unsafe { (*active).buffer.ptr() }, None);
    let other = tab_new(&w, "u.txt", null_mut(), Some("u"));
    // SAFETY: the tabs and the app of the world
    unsafe {
        (*passive).name.set(lookin::glib::take(gstr("passive")).as_deref());
        (*passive).view_passive.set(true);
        (*active).mode.set(EDITOR_MODE_VIM);
        (*passive).mode.set(EDITOR_MODE_EMACS);
        (*other).mode.set(EDITOR_MODE_EMACS);
        editor_watch_check_all(w.app); // records
        put("s.txt", b"s2\n");
        editor_watch_check_all(w.app);
        check_calls("[s.txt: W11: Warning: File \"s.txt\" has changed since editing started (use :e! to reload) 1]");
        // The passive view first in the list: the active one still checked
        (*w.app).editors = glib::ffi::g_list_remove((*w.app).editors.cast(), active.cast()).cast();
        (*w.app).editors = glib::ffi::g_list_append((*w.app).editors.cast(), active.cast()).cast();
        editor_watch_check_all(w.app);
        check_calls("");
        put("s.txt", b"s3\n");
        editor_watch_check_all(w.app);
        check_calls("[s.txt: W11: Warning: File \"s.txt\" has changed since editing started (use :e! to reload) 1]");
    }
    // The monitor: a change seen without a call, after the debounce
    use_hooks(1);
    put("u.txt", b"u2\n");
    let end = Instant::now() + Duration::from_secs(5);
    let mut s = String::new();
    while Instant::now() < end {
        s = text_of(other);
        if s == "u2" {
            break;
        }
        iterate(false);
        std::thread::sleep(Duration::from_micros(2000));
    }
    assert_eq!(s, "u2");
    // After editor_watch_free(): no more
    // SAFETY: the world's app
    editor_watch_free(w.app);
    put("u.txt", b"u3\n");
    let end = Instant::now() + Duration::from_millis(400);
    while Instant::now() < end {
        iterate(false);
        std::thread::sleep(Duration::from_micros(2000));
    }
    check_text(other, "u2");
    world_free(&w);
}

unsafe extern "C" fn answer_dialog(data: *mut c_void) -> c_int {
    let w = &*(data as *const World);
    let mut d: *mut GtkWidget = null_mut();
    let mut stack: Vec<*mut GtkWidget> = vec![w.win];
    while d.is_null() {
        let Some(x) = stack.pop() else { break };
        if glib::gobject_ffi::g_type_check_instance_is_a(x.cast(), app_dialog_get_type()) != 0
            && g::gtk_widget_get_visible(x) != 0
        {
            d = x;
        }
        let mut c = g::gtk_widget_get_first_child(x);
        while !c.is_null() && stack.len() < 64 {
            stack.push(c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    if d.is_null() {
        return glib::ffi::GTRUE; // G_SOURCE_CONTINUE
    }
    // The buttons in their order, the message
    let mut buttons: Vec<*mut GtkWidget> = Vec::new();
    let mut stack: Vec<*mut GtkWidget> = vec![d];
    while let Some(x) = stack.pop() {
        if glib::gobject_ffi::g_type_check_instance_is_a(x.cast(), g::gtk_button_get_type()) != 0 {
            buttons.insert(0, x);
        }
        if glib::gobject_ffi::g_type_check_instance_is_a(x.cast(), g::gtk_label_get_type()) != 0
            && g::gtk_label_get_wrap(x.cast()) != 0
        {
            calls_push(&format!("{{{}}}", borrowed(g::gtk_label_get_text(x.cast())).unwrap_or("")));
        }
        let mut c = g::gtk_widget_get_first_child(x);
        while !c.is_null() && stack.len() < 64 {
            stack.push(c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    for &b in &buttons {
        if let Some(l) = button_label(b) {
            calls_push(&format!("<{l}>"));
        }
    }
    let answer = ANSWER.get();
    if answer < 0 {
        app_dialog_response(d.cast(), APP_RESPONSE_DELETE_EVENT);
    } else {
        let mut b: *mut GtkWidget = null_mut();
        let mut k = 0;
        for &x in &buttons {
            if button_label(x).is_some() {
                if k == answer {
                    b = x;
                }
                k += 1;
            }
        }
        click(b);
    }
    glib::ffi::GTRUE // G_SOURCE_CONTINUE
}

fn answer_source(w: &World) -> u32 {
    // SAFETY: the world outlives the source (removed before world_free())
    unsafe { glib::ffi::g_timeout_add(10, Some(answer_dialog), w as *const World as *mut c_void) }
}

fn before(app: *mut AppData, t: *mut EditorTab) -> c_int {
    editor_watch_before_save(app, t)
}

fn before_save() {
    if no_display() {
        return;
    }
    let w = world();
    let src = answer_source(&w);
    put("v.txt", b"v\n");
    let t = tab_new(&w, "v.txt", null_mut(), Some("mine"));
    assert_eq!(before(w.app, t), EDITOR_WATCH_SAVE_OK); // no stamp
    editor_watch_record(t);
    assert_eq!(before(w.app, t), EDITOR_WATCH_SAVE_OK);
    check_calls("");
    put("v.txt", b"v2\n");
    ANSWER.set(0);
    assert_eq!(before(w.app, t), EDITOR_WATCH_SAVE_CANCEL);
    check_calls("{“v.txt” has changed on disk since it was opened. Overwrite it with your changes, or reload from \
                 disk?}<_Cancel><_Reload><_Overwrite>");
    ANSWER.set(-1);
    assert_eq!(before(w.app, t), EDITOR_WATCH_SAVE_CANCEL);
    calls_clear();
    ANSWER.set(2);
    assert_eq!(before(w.app, t), EDITOR_WATCH_SAVE_OK);
    check_text(t, "mine");
    calls_clear();
    ANSWER.set(1);
    assert_eq!(before(w.app, t), EDITOR_WATCH_SAVE_RELOADED);
    check_text(t, "v2");
    assert_eq!(notice(w.app).as_deref(), Some("Reloaded v.txt (changed on disk)"));
    calls_clear();
    drop_file("v.txt");
    ANSWER.set(1);
    assert_eq!(before(w.app, t), EDITOR_WATCH_SAVE_OK);
    check_calls("{“v.txt” was removed from disk. Save the current buffer anyway?}<_Cancel><_Save>");
    assert_eq!(before(null_mut(), t), EDITOR_WATCH_SAVE_OK);
    check_calls("");
    // SAFETY: the source added here
    unsafe { glib::ffi::g_source_remove(src) };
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
    let t = tab_new(&w, "i.txt", null_mut(), Some("mine"));
    set_modified(t, true);
    // SAFETY: the app and the tab of the world
    unsafe {
        ANSWER.set(0);
        editor_watch_reload_interactive(w.app, t);
        check_calls("{Discard unsaved changes in “i.txt” and reload from disk?}<_Cancel><_Reload>");
        check_text(t, "mine");
        ANSWER.set(1);
        editor_watch_reload_interactive(w.app, t);
        check_text(t, "disk");
        check_calls("{Discard unsaved changes in “i.txt” and reload from disk?}<_Cancel><_Reload>\
                     [i.txt: Reloaded i.txt (changed on disk) 0]");
        // A buffer tab (*scratch*): no question
        set_text(t, "mine");
        (*t).is_buffer.set(true);
        editor_watch_reload_interactive(w.app, t);
        check_text(t, "disk");
        check_calls("[i.txt: Reloaded i.txt (changed on disk) 0]");
        drop_file("i.txt");
        editor_watch_reload_interactive(w.app, t);
        check_calls("[i.txt: Cannot read i.txt: file does not exist 1]");
        glib::ffi::g_source_remove(src);
    }
    world_free(&w);
}
