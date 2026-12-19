//! ipynb_complete: completion by the kernel in a tab made by hand
//! (support/ipynb_test_tab.rs), with a real kernel (ipynb_kernel) whose
//! bridge says it is idle and reads the requests without answering: the
//! test answers in its place. Tab and Ctrl+Space, where they ask and where
//! not; one match put in at once, several in a list filtered as you type,
//! the keys of the list, the kinds' tags; answers to an old request, no
//! match, code erased while waiting. Needs a display.

use crate::support::display::no_display;
use crate::support::ipynb_test_tab::{gtk_str, spin, tab};
use crate::support::{owned, setenv, Suite};
use glib::gobject_ffi as go;
use gtk4::gdk::ffi as gd;
use gtk4::ffi as g;
use lookin::jupyter::ipynb_complete::{ipynb_complete_attach, ipynb_complete_hide, ipynb_complete_key, ipynb_complete_release, ipynb_complete_reply};
use lookin::jupyter::ipynb_kernel::{IpynbKernel, IpynbKernelCallbacks};
use lookin::jupyter::ipynb_tab_private::IpynbTab;
use std::ffi::{c_int, c_uint};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "ipynb_complete",
    display: true,
    cases: &[("list", list), ("one_match", one_match), ("where_it_asks", where_it_asks), ("answers_dropped", answers_dropped)],
    ..Suite::BASE
};

// IPYNB_KERNEL_IDLE of jupyter/ipynb_kernel.rs
const IPYNB_KERNEL_IDLE: i32 = 2;

const DOC: &str = concat!(
    "{\"cells\": [{\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [],",
    " \"source\": \"x = 1\\npr\"}, {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": \"pr\"}],",
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}"
);

/// A kernel whose bridge says it is idle (idle: else it says nothing)
fn kernel_new(idle: bool) -> *mut IpynbKernel {
    let k = IpynbKernel::new(IpynbKernelCallbacks::default());
    let script = if idle { "printf '%s\\n' '{\"ev\": \"status\", \"state\": \"idle\"}'; cat > /dev/null" } else { "cat > /dev/null" };
    let tmp = glib::tmp_dir();
    assert!(k.start(&[b"sh", b"-c", script.as_bytes()], None, b"", tmp.to_str().unwrap().as_bytes()).is_ok());
    let end = Instant::now() + Duration::from_secs(10);
    while idle && k.state() != IPYNB_KERNEL_IDLE && Instant::now() < end {
        glib::MainContext::default().iteration(true);
    }
    Box::into_raw(Box::new(k))
}

/// The state of the tab's kernel
fn kernel_state(k: *mut std::ffi::c_void) -> i32 {
    // SAFETY: a kernel of kernel_new()
    unsafe { (*k.cast::<IpynbKernel>()).state() }
}

/// Free a kernel of kernel_new()
fn kernel_free(k: *mut std::ffi::c_void) {
    // SAFETY: a kernel of kernel_new(), not used afterwards
    drop(unsafe { Box::from_raw(k.cast::<IpynbKernel>()) });
}

unsafe fn view_of(t: *mut IpynbTab, i: c_uint) -> *mut g::GtkWidget {
    unsafe {
        assert!(i < (*t).views.len());
        (*t).views.raw(i as usize)
    }
}

unsafe fn setup(kernel: bool) -> (*mut IpynbTab, *mut g::GtkWidget) {
    setenv("LANGUAGE", "C");
    unsafe {
        let (t, win) = tab(Some(DOC));
        ipynb_complete_attach(&*t, &glib::translate::from_glib_borrow::<_, gtk4::TextView>(view_of(t, 0).cast()));
        if kernel {
            (*t).kernel.set(kernel_new(true).cast());
            assert_eq!(kernel_state((*t).kernel.get()), IPYNB_KERNEL_IDLE);
        }
        spin(30);
        (t, win)
    }
}

unsafe fn teardown(t: *mut IpynbTab, win: *mut g::GtkWidget) {
    unsafe {
        ipynb_complete_release(&*t);
        assert!((*t).complete.borrow().is_none());
        spin(10);
        if !(*t).kernel.get().is_null() {
            kernel_free((*t).kernel.get());
            (*t).kernel.set(null_mut());
        }
        g::gtk_window_destroy(win.cast());
    }
    spin(20);
}

unsafe fn buffer_of(t: *mut IpynbTab, index: c_uint) -> *mut g::GtkTextBuffer {
    unsafe { g::gtk_text_view_get_buffer(view_of(t, index).cast()) }
}

/// Focus the view at index, the cursor at offset (-1: the end)
unsafe fn focus_at(t: *mut IpynbTab, index: c_uint, offset: c_int) {
    unsafe {
        g::gtk_widget_grab_focus(view_of(t, index));
        let mut at: g::GtkTextIter = std::mem::zeroed();
        if offset < 0 {
            g::gtk_text_buffer_get_end_iter(buffer_of(t, index), &mut at);
        } else {
            g::gtk_text_buffer_get_iter_at_offset(buffer_of(t, index), &mut at, offset);
        }
        g::gtk_text_buffer_place_cursor(buffer_of(t, index), &at);
    }
    spin(10);
}

unsafe fn assert_text(t: *mut IpynbTab, index: c_uint, expected: &str) {
    unsafe {
        let (mut start, mut end): (g::GtkTextIter, g::GtkTextIter) = (std::mem::zeroed(), std::mem::zeroed());
        g::gtk_text_buffer_get_bounds(buffer_of(t, index), &mut start, &mut end);
        let text = owned(g::gtk_text_buffer_get_text(buffer_of(t, index), &start, &end, 1));
        assert_eq!(text.as_deref(), Some(expected));
    }
}

unsafe fn set_text(t: *mut IpynbTab, index: c_uint, text: &std::ffi::CStr) {
    unsafe { g::gtk_text_buffer_set_text(buffer_of(t, index), text.as_ptr(), -1) };
}

unsafe fn insert(t: *mut IpynbTab, index: c_uint, text: &std::ffi::CStr) {
    unsafe { g::gtk_text_buffer_insert_at_cursor(buffer_of(t, index), text.as_ptr(), -1) };
}

fn is_a(w: *mut g::GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: a live widget
    unsafe { go::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

/// The list's popover on the tab's root, or NULL
unsafe fn list_popover(t: *mut IpynbTab) -> *mut g::GtkWidget {
    unsafe {
        let mut c = g::gtk_widget_get_first_child((*t).root.get());
        while !c.is_null() {
            if is_a(c, g::gtk_popover_get_type()) && g::gtk_widget_has_css_class(c, c"ipynb-complete".as_ptr()) != 0 {
                return c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
        null_mut()
    }
}

unsafe fn list_shown(t: *mut IpynbTab) -> bool {
    unsafe {
        let p = list_popover(t);
        !p.is_null() && g::gtk_widget_get_visible(p) != 0
    }
}

/// The labels of the list's rows with class, joined by spaces
unsafe fn collect(w: *mut g::GtkWidget, klass: &std::ffi::CStr, out: &mut String) {
    unsafe {
        if is_a(w, g::gtk_label_get_type()) && g::gtk_widget_has_css_class(w, klass.as_ptr()) != 0 && g::gtk_widget_get_visible(w) != 0 {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(gtk_str(g::gtk_label_get_text(w.cast())).unwrap_or("(null)"));
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            collect(c, klass, out);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

unsafe fn assert_rows(t: *mut IpynbTab, klass: &std::ffi::CStr, expected: &str) {
    spin(60);
    let mut s = String::new();
    unsafe { collect(list_popover(t), klass, &mut s) };
    assert_eq!(s, expected);
}

/// Strings as the kernel gives them
fn strv(a: &[&str]) -> Vec<Vec<u8>> {
    a.iter().map(|s| s.as_bytes().to_vec()).collect()
}

fn matches() -> Vec<Vec<u8>> {
    strv(&["print", "property", "Pr_x"])
}

fn kinds() -> Vec<Vec<u8>> {
    strv(&["function", "property", ""])
}

unsafe fn reply(t: *mut IpynbTab, request: c_uint, m: &[Vec<u8>], k: &[Vec<u8>], start: c_int, end: c_int) {
    unsafe { ipynb_complete_reply(&*t, request, m, k, start, end) };
}

unsafe fn key(t: *mut IpynbTab, keyval: i32, mods: gd::GdkModifierType) -> bool {
    unsafe { ipynb_complete_key(&*t, glib::translate::from_glib(keyval as c_uint), gtk4::gdk::ModifierType::from_bits_truncate(mods)) }
}

unsafe fn status(t: *mut IpynbTab) -> Option<String> {
    unsafe { gtk_str(g::gtk_label_get_text((*t).status.get().cast())).map(String::from) }
}

fn list() {
    if no_display() {
        return;
    }
    let (m, k) = (matches(), kinds());
    // SAFETY: GTK initialized; the tab of the case, live until its window goes
    unsafe {
        let (t, win) = setup(true);
        focus_at(t, 0, -1);
        assert!(key(t, gd::GDK_KEY_Tab, 0));
        // Nothing typed since: every match, under the word
        reply(t, 1, &m, &k, 6, 8);
        assert!(list_shown(t));
        assert_rows(t, c"ipynb-complete-name", "print property Pr_x");
        assert_rows(t, c"ipynb-complete-kind", "fn prop");
        // Down, then Enter puts the match in place of the word
        assert!(key(t, gd::GDK_KEY_Down, 0));
        assert!(key(t, gd::GDK_KEY_Return, 0));
        assert!(!list_shown(t));
        assert_text(t, 0, "x = 1\nproperty");

        // Typing filters the list (case folded); Page Down stops at the last
        set_text(t, 0, c"x = 1\npr");
        focus_at(t, 0, -1);
        assert!(key(t, gd::GDK_KEY_space, gd::GDK_CONTROL_MASK));
        reply(t, 2, &m, &k, 6, 8);
        assert!(list_shown(t));
        insert(t, 0, c"_");
        spin(20);
        assert_rows(t, c"ipynb-complete-name", "Pr_x");
        assert!(key(t, gd::GDK_KEY_Page_Down, 0));
        assert!(key(t, gd::GDK_KEY_Tab, 0));
        assert_text(t, 0, "x = 1\nPr_x");

        // A space typed, Escape, Left: the list goes
        set_text(t, 0, c"pr");
        focus_at(t, 0, -1);
        assert!(key(t, gd::GDK_KEY_Tab, 0));
        reply(t, 3, &m, &k, 0, 2);
        assert!(list_shown(t));
        insert(t, 0, c" ");
        spin(20);
        assert!(!list_shown(t));
        assert!(key(t, gd::GDK_KEY_space, gd::GDK_CONTROL_MASK));
        reply(t, 4, &m, &k, 3, 3);
        assert!(list_shown(t));
        assert!(key(t, gd::GDK_KEY_Escape, 0));
        assert!(!list_shown(t));
        assert!(key(t, gd::GDK_KEY_space, gd::GDK_CONTROL_MASK));
        reply(t, 5, &m, &k, 3, 3);
        // A capital typed keeps it, Left and Shift+Enter hide it, not taken
        assert!(!key(t, gd::GDK_KEY_P, gd::GDK_SHIFT_MASK));
        assert!(list_shown(t));
        assert!(!key(t, gd::GDK_KEY_Left, 0));
        assert!(!list_shown(t));
        assert!(key(t, gd::GDK_KEY_space, gd::GDK_CONTROL_MASK));
        reply(t, 6, &m, &k, 3, 3);
        assert!(list_shown(t));
        assert!(!key(t, gd::GDK_KEY_Return, gd::GDK_SHIFT_MASK));
        assert!(!list_shown(t));
        assert_text(t, 0, "pr ");

        // Capitals typed filter case folded too; a space ends the word even
        // when a match goes on with one
        let spaced = strv(&["PRint", "pr all", "pr any"]);
        let no_kinds = strv(&["", "", ""]);
        set_text(t, 0, c"PR");
        focus_at(t, 0, -1);
        assert!(key(t, gd::GDK_KEY_space, gd::GDK_CONTROL_MASK));
        reply(t, 7, &spaced, &no_kinds, 0, 2);
        assert_rows(t, c"ipynb-complete-name", "PRint pr all pr any");
        insert(t, 0, c"I");
        spin(20);
        assert!(list_shown(t));
        assert_rows(t, c"ipynb-complete-name", "PRint");
        set_text(t, 0, c"pr");
        focus_at(t, 0, -1);
        assert!(key(t, gd::GDK_KEY_space, gd::GDK_CONTROL_MASK));
        reply(t, 8, &spaced, &no_kinds, 0, 2);
        assert!(list_shown(t));
        insert(t, 0, c" ");
        spin(20);
        assert!(!list_shown(t));
        teardown(t, win);
    }
}

fn one_match() {
    if no_display() {
        return;
    }
    // SAFETY: as in list()
    unsafe {
        let (t, win) = setup(true);
        focus_at(t, 0, -1);
        let one = strv(&["print"]);
        let one_kind = strv(&["function"]);
        assert!(key(t, gd::GDK_KEY_Tab, 0));
        reply(t, 1, &one, &one_kind, 6, 8);
        assert!(!list_shown(t));
        assert_text(t, 0, "x = 1\nprint");
        // Typed since the request: shown in the list, not put in
        set_text(t, 0, c"x = 1\npr");
        focus_at(t, 0, -1);
        assert!(key(t, gd::GDK_KEY_Tab, 0));
        insert(t, 0, c"i");
        reply(t, 2, &one, &one_kind, 6, 8);
        assert!(list_shown(t));
        assert_text(t, 0, "x = 1\npri");
        // Enter: the word and what was typed since replaced
        assert!(key(t, gd::GDK_KEY_KP_Enter, 0));
        assert_text(t, 0, "x = 1\nprint");
        teardown(t, win);
    }
}

fn where_it_asks() {
    if no_display() {
        return;
    }
    // SAFETY: as in list()
    unsafe {
        let (t, win) = setup(false);
        // No kernel: Tab indents, Ctrl+Space says why
        focus_at(t, 0, -1);
        assert!(!key(t, gd::GDK_KEY_Tab, 0));
        assert!(key(t, gd::GDK_KEY_space, gd::GDK_CONTROL_MASK));
        assert_eq!(status(t).as_deref(), Some("Completion asks the kernel: run a cell to start it"));
        // A kernel starting: not yet
        (*t).kernel.set(kernel_new(false).cast());
        g::gtk_label_set_text((*t).status.get().cast(), c"".as_ptr());
        assert!(key(t, gd::GDK_KEY_space, gd::GDK_CONTROL_MASK));
        assert_eq!(status(t).as_deref(), Some("Completion asks the kernel: run a cell to start it"));
        kernel_free((*t).kernel.get());
        (*t).kernel.set(kernel_new(true).cast());
        // Tab at the start of a line, after a space, with a selection: indents
        focus_at(t, 0, 0);
        assert!(!key(t, gd::GDK_KEY_Tab, 0));
        focus_at(t, 0, 2);
        assert!(!key(t, gd::GDK_KEY_Tab, 0));
        let (mut a, mut z): (g::GtkTextIter, g::GtkTextIter) = (std::mem::zeroed(), std::mem::zeroed());
        g::gtk_text_buffer_get_iter_at_offset(buffer_of(t, 0), &mut a, 7);
        g::gtk_text_buffer_get_iter_at_offset(buffer_of(t, 0), &mut z, 8);
        g::gtk_text_buffer_select_range(buffer_of(t, 0), &a, &z);
        assert!(!key(t, gd::GDK_KEY_Tab, 0));
        // Not in a Markdown cell, nor with another modifier
        focus_at(t, 1, -1);
        assert!(!key(t, gd::GDK_KEY_Tab, 0));
        assert!(!key(t, gd::GDK_KEY_space, gd::GDK_CONTROL_MASK));
        focus_at(t, 0, -1);
        assert!(!key(t, gd::GDK_KEY_Tab, gd::GDK_CONTROL_MASK));
        assert!(!key(t, gd::GDK_KEY_space, 0));
        assert!(key(t, gd::GDK_KEY_Tab, 0));
        teardown(t, win);
    }
}

fn answers_dropped() {
    if no_display() {
        return;
    }
    let (m, k) = (matches(), kinds());
    // SAFETY: as in list()
    unsafe {
        let (t, win) = setup(true);
        focus_at(t, 0, -1);
        assert!(key(t, gd::GDK_KEY_Tab, 0));
        assert!(key(t, gd::GDK_KEY_Tab, 0));
        // The first request: replaced by the second
        reply(t, 1, &m, &k, 6, 8);
        assert!(!list_shown(t));
        reply(t, 0, &m, &k, 6, 8);
        assert!(!list_shown(t));
        // No match: said so
        let none = strv(&[]);
        reply(t, 2, &none, &none, 6, 8);
        assert_eq!(status(t).as_deref(), Some("No completions"));
        // Answered once only
        reply(t, 2, &m, &k, 6, 8);
        assert!(!list_shown(t));
        // Code erased while waiting: the answer is for other code
        assert!(key(t, gd::GDK_KEY_Tab, 0));
        let mut end: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_end_iter(buffer_of(t, 0), &mut end);
        g::gtk_text_buffer_backspace(buffer_of(t, 0), &mut end, 1, 1);
        reply(t, 3, &m, &k, 6, 7);
        assert!(!list_shown(t));
        assert_text(t, 0, "x = 1\np");
        // The view lost the focus: dropped too
        assert!(key(t, gd::GDK_KEY_Tab, 0));
        focus_at(t, 1, -1);
        reply(t, 4, &m, &k, 6, 7);
        assert!(!list_shown(t));
        // Hidden while waiting: dropped
        focus_at(t, 0, -1);
        assert!(key(t, gd::GDK_KEY_Tab, 0));
        ipynb_complete_hide(&*t);
        reply(t, 5, &m, &k, 6, 7);
        assert!(!list_shown(t));
        // The list goes when the view loses the focus
        assert!(key(t, gd::GDK_KEY_Tab, 0));
        reply(t, 6, &m, &k, 6, 7);
        assert!(list_shown(t));
        focus_at(t, 1, -1);
        assert!(!list_shown(t));
        teardown(t, win);
    }
}
