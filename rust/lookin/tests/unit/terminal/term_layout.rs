//! term_layout on the real terminal panel (VTE terminals, their "shell" a
//! fake that waits): the pane tree captured as text (one pane, tab counts,
//! splits with their saved fraction or their position once laid out,
//! clamped, NULL box), applied (running terminals kept in order, new
//! shells for the missing panes, the extra ones stacked in the last pane,
//! invalid text left alone, no box), applied with spare terminals (used
//! after the running ones, the rest given back), snapshots taken and
//! restored (splits, tabs, current tab, a closed terminal skipped, a
//! terminal moved to another notebook brought back, the new ones stacked
//! or set aside), same_panes, detach / attach. Needs a display and VTE:
//! no case without VTE.

use crate::support::Suite;

pub const SUITE: Suite = Suite {
    name: "term_layout",
    display: true,
    cases: CASES,
    init: Some(init),
    ..Suite::BASE
};

#[cfg(have_vte)]
const CASES: &[(&str, fn())] = &[
    ("capture_apply", vte::capture_apply),
    ("apply_spare", vte::apply_spare),
    ("capture_made", vte::capture_made),
    ("snapshot", vte::snapshot),
    ("snapshot_more", vte::snapshot_more),
];

#[cfg(not(have_vte))]
const CASES: &[(&str, fn())] = &[];

fn init() {
    crate::support::setenv("LANGUAGE", "C");
}

#[cfg(have_vte)]
mod vte {
    use lookin::core::app_types::app_static;
    use crate::support::display::{no_display, window};
    use crate::support::{cstr, owned, setenv, tmp_dir};
    use glib::ffi::{g_free, g_log_set_always_fatal, g_malloc0, g_ptr_array_add, g_ptr_array_new, g_ptr_array_new_with_free_func, g_ptr_array_unref, GPtrArray, G_LOG_FATAL_MASK, G_LOG_LEVEL_CRITICAL};
    use glib::gobject_ffi::{g_object_get_data, g_object_ref_sink, g_object_set_data_full, g_object_unref, GObject};
    use gtk4::ffi as g;
    use lookin::core::app_types::AppData;
    use lookin::terminal::term_layout::{
        term_layout_apply, term_layout_apply_spare, term_layout_capture, term_layout_capture_box, term_pane_count, term_snapshot_free, term_snapshot_restore,
        term_snapshot_same_panes, term_snapshot_take, terminal_attach_tab, terminal_detach_tab,
    };
    use lookin::terminal::terminal::{
        term_all_panes, term_current_box, term_new_pane, term_notebook_of, term_spawn_pane, terminal_free, terminal_init, terminal_last_focused, terminal_move_tab,
        terminal_workspace_box, terminal_workspace_init,
    };
    use std::cell::Cell;
    use std::path::PathBuf;
    use std::ptr::null_mut;
    use std::time::{Duration, Instant};

    thread_local! {
        static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
        static WIN: Cell<*mut g::GtkWidget> = const { Cell::new(null_mut()) };
        static OTHER_NB: Cell<*mut g::GtkWidget> = const { Cell::new(null_mut()) };
        static DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    }

    fn app() -> *mut AppData {
        APP.get()
    }

    fn other_nb() -> *mut g::GtkNotebook {
        OTHER_NB.get().cast()
    }

    /// An empty notebook shown makes GTK warn about its tab bar under Xvfb
    /// (GtkGizmo min height -3): warnings not fatal, criticals still (the
    /// C main() set it after g_test_init(); set again at each case)
    fn not_fatal_warnings() {
        // SAFETY: plain GLib call
        unsafe { g_log_set_always_fatal(G_LOG_FATAL_MASK as u32 | G_LOG_LEVEL_CRITICAL) };
    }

    fn setup() {
        let dir = tmp_dir("test-term-layout-XXXXXX");
        let shell = dir.join("shell");
        std::fs::write(&shell, "#!/bin/sh\nexec sleep 600\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        setenv("SHELL", shell.to_str().unwrap());
        // SAFETY: a zeroed AppData (g_new0), GTK initialized; the panel's
        // widgets parented in the window of the test
        unsafe {
            let app = crate::support::app::app_new();
            (*app).base_dir.set(lookin::glib::cstr(cstr(dir.to_str().unwrap()).as_ptr()));
            let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
            (*app).term_scroll.set_ptr(g::gtk_scrolled_window_new());
            g::gtk_widget_set_hexpand((*app).term_scroll.ptr(), 1);
            g::gtk_box_append(bx.cast(), (*app).term_scroll.ptr());
            let other = g::gtk_notebook_new();
            g::gtk_box_append(bx.cast(), other);
            terminal_init(app_static(app), (*app).term_scroll.ptr());
            (*app).num_workspaces.set(2);
            terminal_workspace_init(app_static(app), &mut (*app).workspaces[0]);
            terminal_workspace_init(app_static(app), &mut (*app).workspaces[1]);
            let win = window(bx);
            (*app).window.set_ptr(win.cast());
            APP.set(app);
            WIN.set(win);
            OTHER_NB.set(other);
        }
        DIR.with_borrow_mut(|d| *d = Some(dir));
    }

    fn spin(ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            if !crate::support::iterate(false) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn teardown() {
        let app = app();
        // SAFETY: the window and AppData of setup()
        unsafe {
            g::gtk_window_destroy(WIN.get().cast());
            (*app).term_scroll.clear(); // the panel's "close when empty" idle comes after
            spin(20);
            terminal_free(app_static(app));
            (*app).base_dir.clear();
        }
        APP.set(null_mut());
        if let Some(dir) = DIR.take() {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    fn capture() -> String {
        // SAFETY: the case's AppData; the text handed over
        unsafe { owned(term_layout_capture(app_static(app()))) }.unwrap()
    }

    fn check_capture(want: &str) {
        assert_eq!(capture(), want);
    }

    fn capture_box(b: *mut g::GtkWidget) -> String {
        // SAFETY: NULL or a box of panes; the text handed over
        unsafe { owned(term_layout_capture_box(b)) }.unwrap()
    }

    fn apply(text: &str) {
        let t = cstr(text);
        // SAFETY: the case's AppData; a C string
        unsafe { term_layout_apply(app_static(app()), t.as_ptr()) };
    }

    fn apply_spare_text(text: &str, spare: *mut GPtrArray) {
        let t = cstr(text);
        // SAFETY: the case's AppData; a C string; a live array of terminals
        unsafe { term_layout_apply_spare(app_static(app()), t.as_ptr(), spare) };
    }

    fn pane_count() -> u32 {
        term_pane_count(app_static(app()))
    }

    fn spawn(new_row: bool) {
        term_spawn_pane(app_static(app()), new_row as i32);
    }

    fn len(a: *mut GPtrArray) -> usize {
        // SAFETY: a live array
        unsafe { (*a).len as usize }
    }

    fn item(a: *mut GPtrArray, i: usize) -> *mut g::GtkWidget {
        assert!(i < len(a));
        // SAFETY: a live array of widgets
        unsafe { *(*a).pdata.add(i) as *mut g::GtkWidget }
    }

    fn unref(a: *mut GPtrArray) {
        // SAFETY: our reference
        unsafe { g_ptr_array_unref(a) };
    }

    fn panes_now() -> *mut GPtrArray {
        // SAFETY: the case's AppData; a new array of the panes (no references:
        // the panel holds them)
        unsafe {
            let a = g_ptr_array_new();
            for p in term_all_panes(app_static(app())) {
                g_ptr_array_add(a, gtk4::prelude::ObjectType::as_ptr(&p).cast());
            }
            a
        }
    }

    /// The terminals of the panel in order, as their index in known (0 if absent)
    fn order(known: *mut GPtrArray) -> String {
        let panes = panes_now();
        let mut s = String::new();
        for i in 0..len(panes) {
            let w = item(panes, i);
            let at = (0..len(known)).find(|&k| item(known, k) == w);
            if i > 0 {
                s.push(' ');
            }
            s.push_str(&at.map_or(0, |a| a + 1).to_string());
        }
        unref(panes);
        s
    }

    fn check_order(known: *mut GPtrArray, want: &str) {
        assert_eq!(order(known), want);
    }

    fn notebook_of(w: *mut g::GtkWidget) -> *mut g::GtkNotebook {
        // SAFETY: a terminal of the panel
        unsafe { term_notebook_of(w) }
    }

    fn current_page(nb: *mut g::GtkNotebook) -> i32 {
        // SAFETY: a live notebook
        unsafe { g::gtk_notebook_get_current_page(nb) }
    }

    fn n_pages(nb: *mut g::GtkNotebook) -> i32 {
        // SAFETY: a live notebook
        unsafe { g::gtk_notebook_get_n_pages(nb) }
    }

    fn new_spare() -> *mut GPtrArray {
        // SAFETY: an array owning a reference to each terminal
        unsafe { g_ptr_array_new_with_free_func(Some(g_object_unref_ptr)) }
    }

    unsafe extern "C" fn g_object_unref_ptr(p: glib::ffi::gpointer) {
        // SAFETY: a reference the array owns
        unsafe { g_object_unref(p.cast()) };
    }

    fn add(a: *mut GPtrArray, w: *mut g::GtkWidget) {
        // SAFETY: a live array
        unsafe { g_ptr_array_add(a, w.cast()) };
    }

    pub fn capture_apply() {
        if no_display() {
            return;
        }
        not_fatal_warnings();
        setup();
        check_capture("");
        assert_eq!(capture_box(null_mut()), "");
        assert_eq!(pane_count(), 0);
        spawn(false);
        spawn(false);
        check_capture("T2");
        let first = panes_now();
        // A split: the two running terminals in the first pane, a new shell in each other
        apply("H:0.300(T2,V:0.990(T,T))");
        assert_eq!(pane_count(), 4);
        check_order(first, "1 2 0 0");
        // Each pane's first tab in front
        assert_eq!(current_page(notebook_of(item(first, 0))), 0);
        // Not laid out yet: the fractions saved, clamped
        check_capture("H:0.300(T2,V:0.950(T,T))");
        // SAFETY: the case's AppData
        let ws_box = unsafe { terminal_workspace_box(&(*app()).workspaces[0]) };
        assert_eq!(capture_box(ws_box), "H:0.300(T2,V:0.950(T,T))");
        // Laid out: from the positions
        // SAFETY: the window of setup()
        unsafe { g::gtk_window_set_default_size(WIN.get().cast(), 800, 600) };
        spin(300);
        assert!(capture().starts_with("H:"));
        // Fewer panes: the extra terminals stacked in the last one, nothing closes
        let four = panes_now();
        apply("T");
        check_order(four, "1 2 3 4");
        check_capture("T4");
        // Invalid: left as it is
        apply("H:(T");
        check_capture("T4");
        // No box (no workspace shown): nothing
        // SAFETY: the case's AppData
        unsafe { (*app()).current_ws.set(-1) };
        apply("T2");
        // SAFETY: as above
        unsafe { (*app()).current_ws.set(0) };
        check_capture("T4");
        unref(first);
        unref(four);
        teardown();
    }

    pub fn apply_spare() {
        if no_display() {
            return;
        }
        not_fatal_warnings();
        setup();
        spawn(false);
        let running = panes_now();
        let spare = new_spare();
        for _ in 0..3 {
            // SAFETY: the case's AppData; the floating terminal sunk into the array's reference
            add(spare, unsafe { g_object_ref_sink(term_new_pane(app_static(app()), std::ptr::null()).cast()) }.cast());
        }
        // SAFETY: a new array without free function
        let known = unsafe { g_ptr_array_new() };
        add(known, item(running, 0));
        for i in 0..len(spare) {
            add(known, item(spare, i));
        }
        // Running first, then the spare ones; the spare left goes back
        apply_spare_text("V:0.500(T,T2)", spare);
        check_order(known, "1 2 3");
        assert_eq!(len(spare), 1);
        assert!(item(spare, 0) == item(known, 3));
        check_capture("V:0.500(T,T2)");
        // Fewer panes with spare: the running ones beyond the tree stacked
        apply_spare_text("T", spare);
        check_order(known, "1 2 3");
        assert_eq!(len(spare), 1);
        unref(known);
        unref(spare);
        unref(running);
        teardown();
    }

    pub fn snapshot() {
        if no_display() {
            return;
        }
        not_fatal_warnings();
        setup();
        let app = app();
        // SAFETY: the case's AppData and its widgets; snapshots of ours, freed at the end
        unsafe {
            assert!(term_snapshot_take(app_static(app)).is_null());
            spawn(false);
            spawn(false);
            spawn(true);
            let known = panes_now();
            check_capture("V:0.500(T2,T)");
            let top = notebook_of(item(known, 0));
            g::gtk_notebook_set_current_page(top, 1);
            let snap = term_snapshot_take(app_static(app));
            let same = term_snapshot_take(app_static(app));
            assert!(!snap.is_null());
            assert!(term_snapshot_same_panes(snap, same) != 0);
            assert!(term_snapshot_same_panes(snap, snap) != 0);
            assert!(term_snapshot_same_panes(snap, null_mut()) == 0);
            assert!(term_snapshot_same_panes(null_mut(), null_mut()) != 0);

            // Rearranged: one pane, a terminal moved to another notebook, a new one
            apply("T");
            check_order(known, "1 2 3");
            let flat = term_snapshot_take(app_static(app));
            assert!(term_snapshot_same_panes(snap, flat) == 0);
            terminal_move_tab(item(known, 1), other_nb());
            spawn(false);
            let now = panes_now();
            let added = item(now, len(now) - 1);
            unref(now);
            add(known, added);
            // Put back: splits, tabs (the moved one brought back), the current tab, the new one stacked last
            term_snapshot_restore(app_static(app), snap, null_mut());
            check_capture("V:0.500(T2,T2)");
            check_order(known, "1 2 3 4");
            assert_eq!(n_pages(other_nb()), 0);
            assert_eq!(current_page(notebook_of(item(known, 0))), 1);
            assert_eq!(current_page(notebook_of(item(known, 2))), 0);

            // With spare: the terminals not in the snapshot set aside
            let spare = new_spare();
            term_snapshot_restore(app_static(app), snap, spare);
            assert_eq!(len(spare), 1);
            assert!(item(spare, 0) == added);
            check_order(known, "1 2 3");
            // A terminal closed meanwhile is skipped; a pane left empty goes
            let nb3 = notebook_of(item(known, 2));
            g::gtk_notebook_remove_page(nb3, g::gtk_notebook_page_num(nb3, item(known, 2)));
            spin(20);
            term_snapshot_restore(app_static(app), snap, null_mut());
            check_capture("T2");
            // detach / attach
            let mut vte = terminal_detach_tab(item(known, 0));
            assert!(vte == item(known, 0));
            check_capture("T");
            assert!(terminal_detach_tab(vte).is_null());
            assert!(terminal_detach_tab(null_mut()).is_null());
            terminal_attach_tab(vte, other_nb());
            g_object_unref(vte.cast());
            assert_eq!(n_pages(other_nb()), 1);
            assert!(g::gtk_notebook_get_tab_detachable(other_nb(), vte) != 0);
            // Not detachable: removed as a page
            g::gtk_notebook_set_tab_detachable(other_nb(), vte, 0);
            vte = terminal_detach_tab(vte);
            assert!(!vte.is_null());
            assert_eq!(n_pages(other_nb()), 0);
            g_object_unref(vte.cast());
            term_snapshot_free(snap);
            term_snapshot_free(same);
            term_snapshot_free(flat);
            term_snapshot_free(null_mut());
            unref(spare);
            unref(known);
        }
        teardown();
    }

    unsafe extern "C" fn free_double(p: glib::ffi::gpointer) {
        // SAFETY: the g_malloc'd double of made_split()
        unsafe { g_free(p) };
    }

    const FRAC_KEY: &std::ffi::CStr = c"term-paned-frac";

    /// A pane tree made by the test: a split of fraction frac (< 0: none
    /// saved) of a pane of n tabs (0: no start child) and one of three
    fn made_split(frac: f64, n: i32) -> *mut g::GtkWidget {
        // SAFETY: new widgets, GTK initialized
        unsafe {
            let paned = g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL);
            if frac >= 0.0 {
                let saved = g_malloc0(std::mem::size_of::<f64>()) as *mut f64;
                *saved = frac;
                g_object_set_data_full(paned.cast(), FRAC_KEY.as_ptr(), saved.cast(), Some(free_double));
            }
            for k in 0..2 {
                let tabs = if k == 0 { n } else { 3 };
                if tabs == 0 {
                    continue;
                }
                let nb = g::gtk_notebook_new();
                for _ in 0..tabs {
                    g::gtk_notebook_append_page(nb.cast(), g::gtk_label_new(c"x".as_ptr()), null_mut());
                }
                if k == 0 {
                    g::gtk_paned_set_start_child(paned.cast(), nb);
                } else {
                    g::gtk_paned_set_end_child(paned.cast(), nb);
                }
            }
            paned
        }
    }

    fn check_made(frac: f64, n: i32, want: &str) {
        // SAFETY: a box of ours, its reference dropped at the end
        unsafe {
            let bx: *mut g::GtkWidget = g_object_ref_sink(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0).cast()).cast();
            g::gtk_box_append(bx.cast(), made_split(frac, n));
            assert_eq!(capture_box(bx), want);
            g_object_unref(bx.cast());
        }
    }

    pub fn capture_made() {
        if no_display() {
            return;
        }
        not_fatal_warnings();
        // Never laid out: the saved fraction, clamped; none saved: a half
        check_made(0.01, 1, "H:0.050(T,T3)");
        check_made(0.99, 2, "H:0.950(T2,T3)");
        check_made(0.3, 1, "H:0.300(T,T3)");
        check_made(-1.0, 1, "H:0.500(T,T3)");
        // A split missing a child: the other one
        check_made(0.3, 0, "T3");
        // Laid out: from its position
        // SAFETY: widgets of ours in a window of the test, destroyed at the end
        unsafe {
            let bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
            let paned = made_split(0.9, 1);
            g::gtk_widget_set_vexpand(paned, 1);
            g::gtk_box_append(bx.cast(), paned);
            let w = window(bx);
            g::gtk_window_set_default_size(w.cast(), 400, 300);
            let end = Instant::now() + Duration::from_secs(2);
            while g::gtk_widget_get_width(paned) <= 40 && Instant::now() < end {
                crate::support::iterate(false);
            }
            g::gtk_paned_set_position(paned.cast(), g::gtk_widget_get_width(paned) / 4);
            let end = Instant::now() + Duration::from_secs(1);
            while Instant::now() < end {
                crate::support::iterate(false);
            }
            let mut buf = [0 as std::ffi::c_char; glib::ffi::G_ASCII_DTOSTR_BUF_SIZE as usize];
            let value = g::gtk_paned_get_position(paned.cast()) as f64 / g::gtk_widget_get_width(paned) as f64;
            glib::ffi::g_ascii_formatd(buf.as_mut_ptr(), buf.len() as i32, c"%.3f".as_ptr(), value);
            let num = std::ffi::CStr::from_ptr(buf.as_ptr()).to_str().unwrap().to_string();
            let want = format!("H:{num}(T,T3)");
            assert_eq!(capture_box(bx), want);
            assert_ne!(num, "0.900");
            g::gtk_window_destroy(w.cast());
        }
    }

    fn frac_of(w: *mut g::GtkWidget) -> *mut f64 {
        // SAFETY: a live widget; its data NULL or a double
        unsafe { g_object_get_data(w.cast::<GObject>(), FRAC_KEY.as_ptr()) as *mut f64 }
    }

    pub fn snapshot_more() {
        if no_display() {
            return;
        }
        not_fatal_warnings();
        setup();
        let app = app();
        // SAFETY: the case's AppData and its widgets; snapshots of ours, freed at the end
        unsafe {
            // Only an empty pane: no snapshot
            spawn(false);
            let one = panes_now();
            let a = item(one, 0);
            unref(one);
            let end = Instant::now() + Duration::from_secs(2);
            while g::gtk_widget_get_realized(a) == 0 && Instant::now() < end {
                crate::support::iterate(false);
            }
            spawn(false);
            let one = panes_now();
            let b = item(one, 1);
            unref(one);
            spin(100);
            assert!(terminal_last_focused(app_static(app)) == b);
            let spare = new_spare();
            add(spare, terminal_detach_tab(a));
            add(spare, terminal_detach_tab(b));
            assert!(term_snapshot_take(app_static(app)).is_null());
            // The last focused terminal set aside (it was in spare): forgotten (the
            // panel hidden: a, put back, does not take the focus)
            assert!(terminal_last_focused(app_static(app)) == b);
            g::gtk_widget_set_visible((*app).term_scroll.ptr(), 0);
            apply_spare_text("T", spare);
            assert_eq!(len(spare), 1);
            assert!(item(spare, 0) == b);
            spin(50);
            assert!(terminal_last_focused(app_static(app)).is_null());
            g::gtk_widget_set_visible((*app).term_scroll.ptr(), 1);
            // A split's fraction kept by its snapshot (not laid out yet: the saved one)
            apply_spare_text("V:0.300(T2,T)", spare);
            let snap = term_snapshot_take(app_static(app));
            let mut root = g::gtk_widget_get_first_child(term_current_box(app_static(app)));
            let mut frac = frac_of(root);
            assert!(!frac.is_null());
            let mut taken = *frac;
            if g::gtk_widget_get_height(root) > 40 {
                taken = g::gtk_paned_get_position(root.cast()) as f64 / g::gtk_widget_get_height(root) as f64;
            }
            let known = panes_now();
            // A terminal added in a pane: the others in the same panes still
            spawn(false);
            let more = term_snapshot_take(app_static(app));
            assert!(term_snapshot_same_panes(more, snap) != 0);
            assert!(term_snapshot_same_panes(snap, more) != 0);
            // Every terminal out of the panel, in spare: put back from there
            let all = panes_now();
            for i in 0..len(all) {
                add(spare, terminal_detach_tab(item(all, i)));
            }
            unref(all);
            assert_eq!(pane_count(), 0);
            term_snapshot_restore(app_static(app), snap, spare);
            check_order(known, "1 2 3");
            assert_eq!(len(spare), 1); // the one added
            root = g::gtk_widget_get_first_child(term_current_box(app_static(app)));
            frac = frac_of(root);
            assert!(!frac.is_null());
            assert!((*frac - taken).abs() < 1e-9);
            assert!((*frac - 0.5).abs() > 0.01);
            term_snapshot_free(snap);
            term_snapshot_free(more);
            unref(known);
            unref(spare);
        }
        teardown();
    }
}
