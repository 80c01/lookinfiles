//! Unit tests of search (rust/lookin/src/search/search.rs): case-insensitive
//! matching by characters (utf8_ci_find_from), the explorer bar in Notepad
//! mode (typing selects the first matching row, the selected row kept while
//! it matches, Enter and F3 / Shift+F3 move, a failing text says so,
//! Escape closes and gives the focus back, Find Next clicked), the viewer
//! bar in Emacs mode (matches tagged, the current one apart, [n/total]
//! count, Wrapped prompt, C-g back where it started, the match selected
//! when the bar closes), Vim mode (/ and ? prompts, E486, the wrap
//! message), one bar at a time, the mode changed closing the bar, the
//! explorer search cleared, the viewer match forgotten. Needs a display:
//! skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM};
use lookin::explorer::explorer_row::{explorer_row_append, ExplorerRow};
use lookin::explorer::explorer_tree::{explorer_tree_get_root, explorer_tree_get_widget, explorer_tree_new};
use lookin::explorer::tree_nav::{select_row, tree_nav_selected};
use lookin::search::search::*;
use std::ffi::{c_int, c_uint};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "search",
    display: true,
    cases: &[
        ("find_from", find_from),
        ("explorer_notepad", explorer_notepad),
        ("explorer_emacs", explorer_emacs),
        ("viewer_emacs", viewer_emacs),
        ("viewer_vim", viewer_vim),
    ],
    ..Suite::BASE
};

type W = *mut g::GtkWidget;
type Row = *mut ExplorerRow;

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

struct Fixture {
    app: *mut AppData,
    win: W,
    bars: [W; 2], // explorer, viewer
    rows: [Row; 5],
}

/// Rows alpha, Beta, gamma, ALPHABET, delta; the text of the viewer
fn setup(mode: c_int, text: &str) -> Fixture {
    setenv("LANGUAGE", "C");
    let t = cstr(text);
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    let f = unsafe {
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        (*app).default_editor_mode = mode;
        (*app).tree = explorer_tree_new().cast();
        (*app).tree_view = explorer_tree_get_widget((*app).tree.cast());
        let root = explorer_tree_get_root((*app).tree.cast());
        let mut rows = [null_mut(); 5];
        for (i, name) in ["alpha", "Beta", "gamma", "ALPHABET", "delta"].into_iter().enumerate() {
            let n = cstr(name);
            let p = cstr(&format!("/{name}"));
            rows[i] = explorer_row_append(root, c"file".as_ptr(), n.as_ptr(), n.as_ptr(), p.as_ptr());
        }
        (*app).buffer = g::gtk_text_buffer_new(null_mut());
        g::gtk_text_buffer_set_text((*app).buffer, t.as_ptr(), -1);
        (*app).text_view = g::gtk_text_view_new_with_buffer((*app).buffer);
        search_init(app);
        let hbox = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        let mut bars = [null_mut(); 2];
        for (k, bar) in bars.iter_mut().enumerate() {
            let bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
            let scroll = g::gtk_scrolled_window_new();
            g::gtk_widget_set_size_request(scroll, 200, 120);
            g::gtk_scrolled_window_set_child(scroll.cast(), if k == 0 { (*app).tree_view } else { (*app).text_view });
            g::gtk_box_append(bx.cast(), scroll);
            *bar = search_bar_new(app, k as c_int);
            g::gtk_box_append(bx.cast(), *bar);
            g::gtk_box_append(hbox.cast(), bx);
        }
        let win = window(hbox);
        Fixture { app, win, bars, rows }
    };
    spin(50);
    f
}

fn teardown(f: Fixture) {
    // SAFETY: the fixture's window
    unsafe { g::gtk_window_destroy(f.win.cast()) };
    spin(20);
    // SAFETY: the app, no longer used
    unsafe {
        search_free(f.app);
        assert!((*f.app).search.is_null());
        gobject::g_object_unref((*f.app).buffer.cast());
        gobject::g_object_unref((*f.app).tree.cast());
        drop(Box::from_raw(f.app));
    }
}

fn is_a(w: *mut std::ffi::c_void, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

/// The n-th widget of type t in w, depth first
fn nth(w: W, t: glib::GType, n: &mut i32) -> W {
    if is_a(w.cast(), t) {
        if *n == 0 {
            return w;
        }
        *n -= 1;
    }
    // SAFETY: a live widget and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = nth(c, t, n);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn find(w: W, t: unsafe extern "C" fn() -> glib::GType, mut n: i32) -> W {
    // SAFETY: a GType getter
    nth(w, unsafe { t() }, &mut n)
}

fn entry(f: &Fixture, k: usize) -> W {
    find(f.bars[k], g::gtk_entry_get_type, 0)
}

fn prompt(f: &Fixture, k: usize) -> String {
    // SAFETY: the bar's first label
    unsafe { borrowed(g::gtk_label_get_text(find(f.bars[k], g::gtk_label_get_type, 0).cast())).unwrap().to_owned() }
}

/// The message after the entry or below the buttons: None when hidden
fn echo(f: &Fixture, k: usize) -> Option<String> {
    // SAFETY: the bar's widgets
    unsafe {
        let row = g::gtk_widget_get_first_child(f.bars[k]);
        let mut e = g::gtk_widget_get_next_sibling(entry(f, k));
        if e.is_null() || !is_a(e.cast(), g::gtk_label_get_type()) {
            e = g::gtk_widget_get_next_sibling(row);
        }
        assert!(is_a(e.cast(), g::gtk_label_get_type()));
        if g::gtk_widget_get_visible(e) != 0 {
            borrowed(g::gtk_label_get_text(e.cast())).map(str::to_owned)
        } else {
            None
        }
    }
}

fn key(f: &Fixture, k: usize, keyval: c_int, state: c_uint) -> bool {
    let mut keys: *mut gobject::GObject = null_mut();
    // SAFETY: the entry; the list and items released here (the controller kept by the entry)
    unsafe {
        let ctl = g::gtk_widget_observe_controllers(entry(f, k));
        for i in 0..gio::g_list_model_get_n_items(ctl) {
            let c = gio::g_list_model_get_item(ctl, i);
            if is_a(c, g::gtk_event_controller_key_get_type())
                && g::gtk_event_controller_get_propagation_phase(c.cast()) == g::GTK_PHASE_CAPTURE
            {
                keys = c.cast();
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(ctl.cast());
    }
    assert!(!keys.is_null());
    let mut handled: glib::gboolean = 0;
    // SAFETY: the key controller
    unsafe {
        gobject::g_signal_emit_by_name(keys, c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, state, &mut handled)
    };
    handled != 0
}

fn selected(f: &Fixture) -> Option<String> {
    // SAFETY: the app; the row kept by the tree
    unsafe {
        let row = tree_nav_selected(f.app);
        if row.is_null() {
            None
        } else {
            borrowed((*row).name).map(str::to_owned)
        }
    }
}

fn has_focus(f: &Fixture, w: W) -> bool {
    // SAFETY: the fixture's window
    unsafe {
        let focus = g::gtk_root_get_focus(f.win.cast());
        !focus.is_null() && (focus == w || g::gtk_widget_is_ancestor(focus, w) != 0)
    }
}

/// "a-b c-d" ranges of the tag named name
fn ranges(f: &Fixture, name: &str) -> String {
    let n = cstr(name);
    let mut s = String::new();
    // SAFETY: the app's buffer
    unsafe {
        let tag = g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table((*f.app).buffer), n.as_ptr());
        if tag.is_null() {
            return s;
        }
        let mut it: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_start_iter((*f.app).buffer, &mut it);
        while g::gtk_text_iter_starts_tag(&it, tag) != 0 || g::gtk_text_iter_forward_to_tag_toggle(&mut it, tag) != 0 {
            let a = g::gtk_text_iter_get_offset(&it);
            g::gtk_text_iter_forward_to_tag_toggle(&mut it, tag);
            if !s.is_empty() {
                s.push(' ');
            }
            s.push_str(&format!("{a}-{}", g::gtk_text_iter_get_offset(&it)));
        }
    }
    s
}

fn selection(f: &Fixture) -> Option<(c_int, c_int)> {
    // SAFETY: the app's buffer
    unsafe {
        let mut a: g::GtkTextIter = std::mem::zeroed();
        let mut b: g::GtkTextIter = std::mem::zeroed();
        let any = g::gtk_text_buffer_get_selection_bounds((*f.app).buffer, &mut a, &mut b) != 0;
        any.then(|| (g::gtk_text_iter_get_offset(&a), g::gtk_text_iter_get_offset(&b)))
    }
}

fn assert_selection(f: &Fixture, from: c_int, to: c_int) {
    // SAFETY: the app's buffer
    unsafe {
        let mut a: g::GtkTextIter = std::mem::zeroed();
        let mut b: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_selection_bounds((*f.app).buffer, &mut a, &mut b);
        assert_eq!(g::gtk_text_iter_get_offset(&a), from);
        assert_eq!(g::gtk_text_iter_get_offset(&b), to);
    }
}

fn ci_find(hay: &str, needle: &str, start: c_int) -> c_int {
    let (h, n) = (cstr(hay), cstr(needle));
    // SAFETY: C strings
    unsafe { utf8_ci_find_from(h.as_ptr(), n.as_ptr(), start) }
}

fn set_text(e: W, text: &str) {
    let t = cstr(text);
    // SAFETY: a live editable
    unsafe { g::gtk_editable_set_text(e.cast(), t.as_ptr()) };
}

fn text_of(e: W) -> String {
    // SAFETY: a live editable
    unsafe { borrowed(g::gtk_editable_get_text(e.cast())).unwrap().to_owned() }
}

fn visible(w: W) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn has_class(w: W, class: &std::ffi::CStr) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_css_class(w, class.as_ptr()) != 0 }
}

fn show(f: &Fixture, from_viewer: bool, backward: bool) {
    // SAFETY: the app
    unsafe { show_search(f.app, from_viewer as c_int, backward as c_int) };
}

fn click(w: W) {
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(w.cast(), c"clicked".as_ptr()) };
}

fn set_mode(f: &Fixture, mode: c_int) {
    // SAFETY: the app
    unsafe {
        (*f.app).default_editor_mode = mode;
        search_mode_changed(f.app);
    }
}

fn find_from() {
    assert_eq!(ci_find("Hello World", "WORLD", 0), 6);
    assert_eq!(ci_find("Hello World", "o", 5), 7);
    assert_eq!(ci_find("Hello World", "o", 8), -1);
    assert_eq!(ci_find("Café CAFÉ", "café", 1), 5); // offsets in characters
    assert_eq!(ci_find("abc", "", 0), -1);
    assert_eq!(ci_find("", "a", 0), -1);
    assert_eq!(ci_find("abc", "abcd", 0), -1);
    assert_eq!(ci_find("abc", "c", -1), -1);
    assert_eq!(ci_find("abc", "c", 2), 2);
    assert_eq!(ci_find("aab", "ab", 0), 1);
    assert_eq!(ci_find("STRASSE", "straße", 0), -1); // by characters, not casefold
}

fn is_type(w: W, t: unsafe extern "C" fn() -> glib::GType) -> bool {
    // SAFETY: a GType getter
    is_a(w.cast(), unsafe { t() })
}

fn next_sibling(w: W) -> W {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_next_sibling(w) }
}

fn explorer_notepad() {
    if no_display() {
        return;
    }
    let f = setup(EDITOR_MODE_NOTEPAD, "");
    show(&f, false, false);
    assert!(visible(f.bars[0]));
    assert!(!visible(f.bars[1]));
    assert!(has_focus(&f, f.bars[0]));
    assert_eq!(prompt(&f, 0), "Find:");
    assert!(has_class(f.bars[0], c"notepad-bar"));
    // SAFETY: a live widget
    assert!(unsafe { g::gtk_widget_is_visible(find(f.bars[0], g::gtk_button_get_type, 0)) } != 0);
    set_text(entry(&f, 0), "alp");
    assert_eq!(selected(&f).as_deref(), Some("alpha"));
    assert_eq!(echo(&f, 0), None);
    // Longer text still matching: the row stays
    set_text(entry(&f, 0), "alpha");
    assert_eq!(selected(&f).as_deref(), Some("alpha"));
    assert!(key(&f, 0, gdk::GDK_KEY_Return, 0));
    assert_eq!(selected(&f).as_deref(), Some("ALPHABET"));
    assert!(key(&f, 0, gdk::GDK_KEY_F3, 0)); // wraps
    assert_eq!(selected(&f).as_deref(), Some("alpha"));
    assert!(key(&f, 0, gdk::GDK_KEY_F3, gdk::GDK_SHIFT_MASK));
    assert_eq!(selected(&f).as_deref(), Some("ALPHABET"));
    assert!(!key(&f, 0, gdk::GDK_KEY_a, 0));
    // Find Next clicked
    click(find(f.bars[0], g::gtk_button_get_type, 0));
    assert_eq!(selected(&f).as_deref(), Some("alpha"));
    assert!(has_focus(&f, f.bars[0]));
    // No match: said so, the selection stays
    set_text(entry(&f, 0), "zz");
    assert_eq!(echo(&f, 0).as_deref(), Some("Cannot find \"zz\""));
    assert_eq!(selected(&f).as_deref(), Some("alpha"));
    // The message on a row of its own below the buttons
    assert!(is_type(next_sibling(entry(&f, 0)), g::gtk_box_get_type));
    // SAFETY: a live widget
    assert!(is_type(next_sibling(unsafe { g::gtk_widget_get_first_child(f.bars[0]) }), g::gtk_label_get_type));
    set_text(entry(&f, 0), "");
    assert_eq!(echo(&f, 0), None);
    // Escape closes, the tree has the focus again
    set_text(entry(&f, 0), "gam");
    assert_eq!(selected(&f).as_deref(), Some("gamma"));
    assert!(key(&f, 0, gdk::GDK_KEY_Escape, 0));
    assert!(!visible(f.bars[0]));
    // SAFETY: the app
    assert!(has_focus(&f, unsafe { (*f.app).tree_view }));
    // n / N (do_search) after the bar closed
    // SAFETY: the app and its rows throughout
    unsafe {
        do_search(f.app, 1);
        assert_eq!(selected(&f).as_deref(), Some("gamma"));
        select_row(f.app, f.rows[0]);
        do_search(f.app, -1);
        assert_eq!(selected(&f).as_deref(), Some("gamma"));
        // The listing changed: the search is forgotten
        search_clear_explorer(f.app);
        assert_eq!(text_of(entry(&f, 0)), "");
        select_row(f.app, f.rows[0]);
        search_again(f.app, 1);
    }
    assert_eq!(selected(&f).as_deref(), Some("alpha"));
    teardown(f);
}

fn explorer_emacs() {
    if no_display() {
        return;
    }
    let f = setup(EDITOR_MODE_EMACS, "");
    // SAFETY: the app and its row
    unsafe { select_row(f.app, f.rows[1]) };
    show(&f, false, false);
    assert_eq!(prompt(&f, 0), "I-search: ");
    assert!(has_class(f.bars[0], c"emacs-minibuffer"));
    // SAFETY: a live widget
    assert!(unsafe { g::gtk_widget_is_visible(find(f.bars[0], g::gtk_button_get_type, 0)) } == 0);
    assert!(is_type(next_sibling(entry(&f, 0)), g::gtk_label_get_type)); // the count after the entry
    set_text(entry(&f, 0), "a");
    // Beta matches: kept, 2nd of the 5 rows with an a
    assert_eq!(selected(&f).as_deref(), Some("Beta"));
    assert_eq!(echo(&f, 0).as_deref(), Some("[2/5]"));
    set_text(entry(&f, 0), "alpha");
    assert_eq!(selected(&f).as_deref(), Some("ALPHABET"));
    assert_eq!(echo(&f, 0).as_deref(), Some("[2/2]"));
    assert!(key(&f, 0, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
    assert_eq!(selected(&f).as_deref(), Some("alpha"));
    assert_eq!(prompt(&f, 0), "Wrapped I-search: ");
    assert_eq!(echo(&f, 0).as_deref(), Some("[1/2]"));
    set_text(entry(&f, 0), "alphaz");
    assert_eq!(prompt(&f, 0), "Failing I-search: ");
    assert_eq!(echo(&f, 0).as_deref(), Some("[?/0]"));
    // C-g: back to the row selected when the bar opened
    assert!(key(&f, 0, gdk::GDK_KEY_g, gdk::GDK_CONTROL_MASK));
    assert_eq!(selected(&f).as_deref(), Some("Beta"));
    assert!(!visible(f.bars[0]));
    // C-r opens it backward
    show(&f, false, true);
    assert_eq!(prompt(&f, 0), "I-search backward: ");
    set_text(entry(&f, 0), "lta");
    assert_eq!(selected(&f).as_deref(), Some("delta")); // upward from Beta, wrapped
    assert_eq!(prompt(&f, 0), "Wrapped I-search backward: ");
    // Mode changed: the bar closes
    set_mode(&f, EDITOR_MODE_VIM);
    assert!(!visible(f.bars[0]));
    teardown(f);
}

fn viewer_emacs() {
    if no_display() {
        return;
    }
    let f = setup(EDITOR_MODE_EMACS, "one Two tWo three two");
    show(&f, false, false);
    show(&f, true, false); // one bar at a time
    assert!(!visible(f.bars[0]));
    assert!(visible(f.bars[1]));
    assert!(has_focus(&f, f.bars[1]));
    set_text(entry(&f, 1), "two");
    assert_eq!(ranges(&f, "viewer-search-match"), "4-7 8-11 18-21");
    assert_eq!(ranges(&f, "viewer-search-current"), "4-7");
    assert_selection(&f, 4, 4); // tagged, not selected, while the bar is open
    assert_eq!(echo(&f, 1).as_deref(), Some("[1/3]"));
    assert!(key(&f, 1, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
    assert_eq!(echo(&f, 1).as_deref(), Some("[2/3]"));
    assert!(key(&f, 1, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
    assert!(key(&f, 1, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK));
    assert_eq!(echo(&f, 1).as_deref(), Some("[1/3]"));
    assert_eq!(prompt(&f, 1), "Wrapped I-search: ");
    assert!(key(&f, 1, gdk::GDK_KEY_r, gdk::GDK_CONTROL_MASK));
    assert_eq!(echo(&f, 1).as_deref(), Some("[3/3]"));
    assert_eq!(ranges(&f, "viewer-search-current"), "18-21");
    // Enter closes: the match selected, the tags gone, the focus back
    assert!(key(&f, 1, gdk::GDK_KEY_Return, 0));
    assert!(!visible(f.bars[1]));
    assert_selection(&f, 18, 21);
    assert_eq!(ranges(&f, "viewer-search-match"), "");
    // SAFETY: the app
    assert!(has_focus(&f, unsafe { (*f.app).text_view }));
    // n from the viewer: the next one, selected
    // SAFETY: the app
    unsafe { do_viewer_search(f.app, 1) };
    assert_selection(&f, 4, 7);
    // Forgotten: from the top again
    // SAFETY: the app
    unsafe {
        search_forget_viewer_match(f.app);
        do_viewer_search(f.app, -1);
    }
    assert_selection(&f, 18, 21);
    // C-g: no selection, the bar closed
    show(&f, true, false);
    set_text(entry(&f, 1), "three");
    assert!(key(&f, 1, gdk::GDK_KEY_g, gdk::GDK_CONTROL_MASK));
    assert!(!visible(f.bars[1]));
    assert_eq!(selection(&f), None);
    // An empty text: failing
    // SAFETY: the app's buffer
    unsafe { g::gtk_text_buffer_set_text((*f.app).buffer, c"".as_ptr(), -1) };
    show(&f, true, false);
    set_text(entry(&f, 1), "x");
    assert_eq!(prompt(&f, 1), "Failing I-search: ");
    // SAFETY: the app
    unsafe { hide_search(f.app) };
    teardown(f);
}

fn viewer_vim() {
    if no_display() {
        return;
    }
    let f = setup(EDITOR_MODE_VIM, "ab ab ab");
    show(&f, true, false);
    assert_eq!(prompt(&f, 1), "/");
    assert!(has_class(f.bars[1], c"vim-commandline"));
    assert!(has_class(entry(&f, 1), c"flat"));
    set_text(entry(&f, 1), "xy");
    assert_eq!(echo(&f, 1).as_deref(), Some("E486: Pattern not found: xy"));
    set_text(entry(&f, 1), "ab");
    assert_eq!(echo(&f, 1), None);
    // SAFETY: the app
    unsafe {
        search_again(f.app, 1);
        search_again(f.app, 1);
    }
    assert_eq!(echo(&f, 1), None);
    // SAFETY: the app
    unsafe { search_again(f.app, 1) };
    assert_eq!(echo(&f, 1).as_deref(), Some("search hit BOTTOM, continuing at TOP"));
    assert!(!key(&f, 1, gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK)); // Emacs keys do nothing here
    assert!(key(&f, 1, gdk::GDK_KEY_Escape, 0));
    assert!(!visible(f.bars[1]));
    assert_selection(&f, 0, 2);
    show(&f, true, true);
    assert_eq!(prompt(&f, 1), "?");
    set_text(entry(&f, 1), ""); // the same text again would not be a change
    set_text(entry(&f, 1), "ab");
    assert_eq!(echo(&f, 1).as_deref(), Some("search hit TOP, continuing at BOTTOM"));
    // Notepad now: the look follows at the next opening
    set_mode(&f, EDITOR_MODE_NOTEPAD);
    show(&f, true, false);
    assert_eq!(prompt(&f, 1), "Find:");
    assert!(!has_class(entry(&f, 1), c"flat"));
    assert!(!has_class(f.bars[1], c"vim-commandline"));
    click(find(f.bars[1], g::gtk_button_get_type, 2)); // close
    assert!(!visible(f.bars[1]));
    teardown(f);
}
