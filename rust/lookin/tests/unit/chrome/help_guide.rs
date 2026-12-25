//! help_guide, on the real user guide and Markdown renderer: the Help tab
//! goes after the Git, References and Search pages, shows the contents,
//! then a page asked for (history: Back / Forward, Shift+H / Shift+L), a
//! page that does not exist, search results with the searched words
//! highlighted (n / N, F3); its keys scroll, Tab selects links, Enter
//! follows them; close_shown, the Close button, a middle click on the tab;
//! workspaces hidden, shown and removed. Needs a display: skipped without
//! one.

use crate::support::raw_slots::SetPtr;
use crate::support::raw::app_notice_get;
use lookin::core::app_types::App;
use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, setenv, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkNotebook, GtkTextBuffer, GtkTextIter, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::chrome::help::create_help_panel;
use lookin::chrome::help_guide::*;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_CHROME_CHANGED};
use lookin::core::app_types::VirtualLayout;
use lookin::editor::editor_defs::EDITOR_MODE_VIM;
use lookin::markup::markdown_link::*;
use std::cell::Cell;
use std::ffi::{c_int, c_uint};
use std::mem::MaybeUninit;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "help_guide",
    display: true,
    cases: &[("pages", pages), ("search", search), ("close", close)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct World {
    app: App,
    win: *mut GtkWidget,
    #[allow(dead_code)]
    entry: *mut GtkWidget,
}

thread_local! {
    static CHROME_EVENTS: Cell<u32> = const { Cell::new(0) };
}

fn on_chrome(_app: App) {
    CHROME_EVENTS.set(CHROME_EVENTS.get() + 1);
}

fn settle() {
    settle_for(150);
}

fn settle_for(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        crate::support::iterate(false);
    }
}

fn named_page(name: &str) -> *mut GtkWidget {
    let n = cstr(name);
    // SAFETY: GTK initialized, a C string
    unsafe {
        let p = g::gtk_label_new(n.as_ptr());
        g::gtk_widget_set_name(p, n.as_ptr());
        p
    }
}

fn world_new() -> World {
    // SAFETY: a zeroed AppData (as g_new0), set up as the C test does
    let w = unsafe {
        let app = crate::support::app::app_new();
        CHROME_EVENTS.set(0);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
        (*app).num_workspaces.set(2);
        (*app).default_editor_mode.set(EDITOR_MODE_VIM);
        crate::support::app::with_notebook(app);
        let nb: *mut GtkNotebook = (*app).notebook.ptr().cast();
        g::gtk_widget_set_vexpand((*app).notebook.ptr(), 1);
        g::gtk_notebook_append_page(nb, named_page("preview"), null_mut());
        (*app).refs_page.set_ptr(named_page("refs"));
        g::gtk_notebook_append_page(nb, (*app).refs_page.ptr(), null_mut());
        g::gtk_notebook_append_page(nb, named_page("other"), null_mut());
        (*app).viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_widget_set_hexpand((*app).viewer_box.ptr(), 1);
        g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        let entry = g::gtk_entry_new();
        g::gtk_box_append(bx.cast(), entry);
        g::gtk_box_append(bx.cast(), (*app).viewer_box.ptr());
        crate::support::raw_slots::to_c(create_help_panel(app));
        g::gtk_box_append(bx.cast(), (*app).help_window.ptr());
        let win = display::window(bx);
        g::gtk_window_set_default_size(win.cast(), 1000, 800);
        (*app).window.set_ptr(win.cast());
        World { app, win, entry }
    };
    settle();
    w
}

fn world_free(w: &World) {
    // SAFETY: the world's AppData and window
    unsafe {
        for k in 0..(*w.app).num_workspaces.get() as usize {
            let ws = &w.app.workspaces[k];
            ws.help_page.clear();
        }
        g::gtk_window_destroy(w.win.cast());
    }
    settle();
    app_events_free(w.app);
}

fn find_type(root: *mut GtkWidget, t: glib::ffi::GType) -> *mut GtkWidget {
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(root.cast(), t) != 0 {
            return root;
        }
        let mut c = g::gtk_widget_get_first_child(root);
        while !c.is_null() {
            let f = find_type(c, t);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn header_child(app: App, n: i32) -> *mut GtkWidget {
    // SAFETY: the Help page's header
    unsafe {
        let mut c = g::gtk_widget_get_first_child(g::gtk_widget_get_first_child((*app).help_page.ptr()));
        for _ in 0..n {
            c = g::gtk_widget_get_next_sibling(c);
        }
        c
    }
}

fn title_of(app: App) -> String {
    // SAFETY: the header's title label
    unsafe { borrowed(g::gtk_label_get_text(header_child(app, 3).cast())) }.unwrap().to_owned()
}

fn view_of(app: App) -> *mut GtkWidget {
    // SAFETY: the Help page
    find_type((*app).help_page.ptr(), unsafe { g::gtk_text_view_get_type() })
}

fn buffer_of(app: App) -> *mut GtkTextBuffer {
    // SAFETY: the Help page's text view
    unsafe { g::gtk_text_view_get_buffer(view_of(app).cast()) }
}

fn text_of(app: App) -> String {
    // SAFETY: the page's buffer; the text freed here
    unsafe {
        let b = buffer_of(app);
        let mut s = MaybeUninit::<GtkTextIter>::uninit();
        let mut e = MaybeUninit::<GtkTextIter>::uninit();
        g::gtk_text_buffer_get_bounds(b, s.as_mut_ptr(), e.as_mut_ptr());
        let t = g::gtk_text_buffer_get_text(b, s.as_ptr(), e.as_ptr(), 0);
        let out = borrowed(t).unwrap().to_owned();
        gffi::g_free(t.cast());
        out
    }
}

fn tag_count(app: App, name: &std::ffi::CStr) -> i32 {
    // SAFETY: the page's buffer and its tag table
    unsafe {
        let b = buffer_of(app);
        let tag = g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(b), name.as_ptr());
        if tag.is_null() {
            return 0;
        }
        let mut it = MaybeUninit::<GtkTextIter>::uninit();
        g::gtk_text_buffer_get_start_iter(b, it.as_mut_ptr());
        let mut n = if g::gtk_text_iter_starts_tag(it.as_ptr(), tag) != 0 { 1 } else { 0 };
        while g::gtk_text_iter_forward_to_tag_toggle(it.as_mut_ptr(), tag) != 0 {
            if g::gtk_text_iter_starts_tag(it.as_ptr(), tag) != 0 {
                n += 1;
            }
        }
        n
    }
}

fn press(app: App, key: c_int, mods: c_uint) -> bool {
    let mut handled: gffi::gboolean = 0;
    // SAFETY: the view's controllers; the capture key controller kept by it
    unsafe {
        let ctls = g::gtk_widget_observe_controllers(view_of(app));
        let mut c: *mut g::GtkEventController = null_mut();
        let mut k = 0;
        while k < gio::g_list_model_get_n_items(ctls) && c.is_null() {
            let x = gio::g_list_model_get_item(ctls, k) as *mut g::GtkEventController;
            if gobject::g_type_check_instance_is_a(x.cast(), g::gtk_event_controller_key_get_type()) != 0
                && g::gtk_event_controller_get_propagation_phase(x) == g::GTK_PHASE_CAPTURE
            {
                c = x;
            }
            gobject::g_object_unref(x.cast());
            k += 1;
        }
        gobject::g_object_unref(ctls.cast());
        gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), key as c_uint, 0 as c_uint, mods, &mut handled as *mut gffi::gboolean);
    }
    settle();
    handled != 0
}

fn show(app: App, page: Option<&str>) {
    help_guide_show(app, page.map(str::as_bytes));
}

fn sensitive(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_sensitive(w) != 0 }
}

fn clicked(w: *mut GtkWidget) {
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(w.cast(), c"clicked".as_ptr()) };
}

fn is_open(app: App) -> bool {
    help_guide_is_open(app)
}

/// Whether the selection of b is the first link
fn first_link_selected(b: *mut GtkTextBuffer) -> bool {
    // SAFETY: a live buffer with a link
    unsafe {
        let mut s = MaybeUninit::<GtkTextIter>::uninit();
        let mut e = MaybeUninit::<GtkTextIter>::uninit();
        g::gtk_text_buffer_get_selection_bounds(b, s.as_mut_ptr(), e.as_mut_ptr());
        let rb: gtk4::TextBuffer = gtk4::glib::translate::from_glib_none(b);
        let (_, ls, le) = markdown_link_get(&rb, 0).unwrap();
        let (ls, le) = (gtk4::glib::translate::ToGlibPtr::to_glib_none(&ls).0, gtk4::glib::translate::ToGlibPtr::to_glib_none(&le).0);
        g::gtk_text_iter_equal(s.as_ptr(), ls) != 0 && g::gtk_text_iter_equal(e.as_ptr(), le) != 0
    }
}

fn pages() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        let nb: *mut GtkNotebook = (*app).notebook.ptr().cast();
        assert!(!is_open(app));
        show(app, None);
        settle();
        assert!(is_open(app));
        // After the References page
        assert_eq!(g::gtk_notebook_page_num(nb, (*app).help_page.ptr()), 2);
        assert_eq!(g::gtk_notebook_get_current_page(nb), 2);
        assert!(g::gtk_window_get_focus(w.win.cast()) == view_of(app));
        assert_eq!(title_of(app), "LookinFiles User Guide");
        assert!(!sensitive(header_child(app, 0)));
        assert!(!sensitive(header_child(app, 1)));
        // A page: Back now
        show(app, Some("user-guide/vim.md"));
        settle();
        let vim_title = title_of(app);
        assert_ne!(vim_title, "LookinFiles User Guide");
        assert!(sensitive(header_child(app, 0)));
        assert!(press(app, gdk::GDK_KEY_H, gdk::GDK_SHIFT_MASK));
        assert_eq!(title_of(app), "LookinFiles User Guide");
        assert!(sensitive(header_child(app, 1)));
        clicked(header_child(app, 1));
        settle();
        assert_eq!(title_of(app), vim_title);
        // A page that does not exist
        show(app, Some("user-guide/nothing.md"));
        settle();
        assert_eq!(title_of(app), "Page Not Found");
        assert!(text_of(app).contains("user-guide/nothing.md"));
        // Contents
        clicked(header_child(app, 2));
        settle();
        assert_eq!(title_of(app), "LookinFiles User Guide");
        // Tab selects the first link, Enter follows it
        let b = buffer_of(app);
        assert!(markdown_link_count(&gtk4::glib::translate::from_glib_none(b)) > 3);
        assert!(press(app, gdk::GDK_KEY_Tab, 0));
        assert!(first_link_selected(b));
        assert!(press(app, gdk::GDK_KEY_Return, 0));
        assert_ne!(title_of(app), "LookinFiles User Guide");
        // A new page forgets the link: Tab starts again from the first one
        let b = buffer_of(app);
        assert!(markdown_link_count(&gtk4::glib::translate::from_glib_none(b)) > 1);
        assert!(press(app, gdk::GDK_KEY_Tab, 0));
        assert!(first_link_selected(b));
        // j: scrolled down
        let adj = g::gtk_scrollable_get_vadjustment(view_of(app).cast());
        assert!(press(app, gdk::GDK_KEY_G, gdk::GDK_SHIFT_MASK));
        assert!(g::gtk_adjustment_get_value(adj) > 0.0);
        // Back returns to the place left, a new page then clears Forward
        let mut r = MaybeUninit::<gdk::GdkRectangle>::uninit();
        let mut top = MaybeUninit::<GtkTextIter>::uninit();
        g::gtk_text_view_get_visible_rect(view_of(app).cast(), r.as_mut_ptr());
        g::gtk_text_view_get_iter_at_location(view_of(app).cast(), top.as_mut_ptr(), 0, (*r.as_ptr()).y);
        let left = g::gtk_text_iter_get_offset(top.as_ptr());
        assert!(left > 0);
        let here = title_of(app);
        show(app, Some("user-guide/git.md"));
        settle();
        assert!(press(app, gdk::GDK_KEY_H, gdk::GDK_SHIFT_MASK));
        assert_eq!(title_of(app), here);
        g::gtk_text_buffer_get_iter_at_mark(b, top.as_mut_ptr(), g::gtk_text_buffer_get_mark(b, c"help-target".as_ptr()));
        assert_eq!(g::gtk_text_iter_get_offset(top.as_ptr()), left);
        assert!(sensitive(header_child(app, 1)));
        show(app, Some("user-guide/vim.md"));
        settle();
        assert!(!sensitive(header_child(app, 1)));
    }
    world_free(&w);
}

/// Whether the place followed ends at the top of the view (or the page at its
/// end), once the heights of the lines are known
fn place_at_top(app: App) -> bool {
    use gtk4::prelude::*;
    fn text_view(w: gtk4::Widget) -> Option<gtk4::TextView> {
        w.downcast().or_else(|w| std::iter::successors(w.first_child(), |c| c.next_sibling()).find_map(text_view).ok_or(())).ok()
    }
    let view = app.help_page.get().and_then(text_view).expect("the page's view");
    let end = Instant::now() + Duration::from_secs(15);
    let mut good = 0;
    let mut state = String::new();
    while Instant::now() < end && good < 20 {
        settle_for(10);
        let (Some(adj), Some(mark)) = (view.vadjustment(), view.buffer().mark("help-target")) else { return false };
        let line = f64::from(view.line_yrange(&view.buffer().iter_at_mark(&mark)).0 + view.top_margin());
        let at_end = adj.value() >= adj.upper() - adj.page_size() - 1.0;
        good = if (line - adj.value()).abs() < 40.0 || (at_end && line >= adj.value()) { good + 1 } else { 0 };
        state = format!("line {line}, value {}, upper {}, page {}", adj.value(), adj.upper(), adj.page_size());
    }
    if good < 20 {
        eprintln!("the place followed: {state}");
    }
    good >= 20
}

fn search() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    show(app, None);
    settle();
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        // n before any search: a notice
        assert!(press(app, gdk::GDK_KEY_n, 0));
        assert_eq!(borrowed(app_notice_get(app, null_mut(), null_mut())), Some("Search the guide first (the search key of your mode)"));
        // /: the search field
        assert!(press(app, gdk::GDK_KEY_slash, 0));
        let entry = header_child(app, 4);
        let focus = g::gtk_window_get_focus(w.win.cast());
        assert!(focus == entry || g::gtk_widget_is_ancestor(focus, entry) != 0);
        g::gtk_editable_set_text(entry.cast(), c"  minimap  ".as_ptr());
        gobject::g_signal_emit_by_name(entry.cast(), c"activate".as_ptr());
        settle();
        assert_eq!(title_of(app), "Search: minimap");
        assert!(g::gtk_window_get_focus(w.win.cast()) == view_of(app));
        let matches = tag_count(app, c"help-search-match");
        assert!(matches > 1);
        assert!(press(app, gdk::GDK_KEY_n, 0));
        assert_eq!(tag_count(app, c"help-search-current"), 1);
        // A result followed: the words still highlighted
        let b = buffer_of(app);
        assert!(markdown_link_count(&gtk4::glib::translate::from_glib_none(b)) > 0);
        let (url, _, _) = markdown_link_get(&gtk4::glib::translate::from_glib_none(b), 0).unwrap();
        markdown_link_activate(&gtk4::glib::translate::from_glib_none(view_of(app).cast::<g::GtkTextView>()), &url);
        settle();
        assert_ne!(title_of(app), "Search: minimap");
        assert!(tag_count(app, c"help-search-match") > 0);
        assert!(place_at_top(app));
        // Back: the results again
        assert!(press(app, gdk::GDK_KEY_H, gdk::GDK_SHIFT_MASK));
        assert_eq!(title_of(app), "Search: minimap");
        // Words in no page
        g::gtk_editable_set_text(entry.cast(), c"zzqqxx".as_ptr());
        gobject::g_signal_emit_by_name(entry.cast(), c"activate".as_ptr());
        settle();
        // only the title of the results page holds them
        assert_eq!(tag_count(app, c"help-search-match"), 1);
        assert!(press(app, gdk::GDK_KEY_n, 0));
        assert_eq!(tag_count(app, c"help-search-current"), 1);
        // ?: the cheat sheet
        assert!(press(app, gdk::GDK_KEY_question, gdk::GDK_SHIFT_MASK));
        assert!(g::gtk_widget_get_visible((*app).help_window.ptr()) != 0);
    }
    world_free(&w);
}

fn ws(app: App, i: usize) -> &'static VirtualLayout {
    &app.workspaces[i]
}

fn close() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        let nb: *mut GtkNotebook = (*app).notebook.ptr().cast();
        show(app, None);
        settle();
        g::gtk_notebook_set_current_page(nb, 0);
        settle();
        assert!(!help_guide_close_shown(app));
        show(app, None);
        settle();
        // Current but not shown (viewer hidden): not closed
        g::gtk_widget_set_visible((*app).viewer_box.ptr(), 0);
        settle();
        assert!(!help_guide_close_shown(app));
        g::gtk_widget_set_visible((*app).viewer_box.ptr(), 1);
        settle();
        assert!(help_guide_close_shown(app));
        assert!(!is_open(app));
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);
        // Close button, middle click
        show(app, None);
        settle();
        clicked(header_child(app, 6));
        settle();
        assert!(!is_open(app));
        show(app, None);
        settle();
        let label = g::gtk_notebook_get_tab_label(nb, (*app).help_page.ptr());
        let ctls = g::gtk_widget_observe_controllers(label);
        for k in 0..gio::g_list_model_get_n_items(ctls) {
            let c = gio::g_list_model_get_item(ctls, k);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 {
                gobject::g_signal_emit_by_name(c.cast(), c"released".as_ptr(), 1 as c_int, 2.0f64, 2.0f64);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(ctls.cast());
        settle();
        assert!(!is_open(app));
        // Workspaces: put aside with its page, back, removed
        show(app, Some("user-guide/git.md"));
        settle();
        let title = title_of(app);
        let page = (*app).help_page.ptr();
        help_guide_workspace_hidden(app, ws(app, 0));
        assert!(!is_open(app));
        assert!(ws(app, 0).help_page.ptr() == page);
        help_guide_workspace_shown(app, ws(app, 0));
        assert!((*app).help_page.ptr() == page);
        assert_eq!(title_of(app), title);
        (*app).current_ws.set(0);
        help_guide_workspace_removed(app, ws(app, 1));
        assert!(is_open(app));
        help_guide_workspace_removed(app, ws(app, 0));
        assert!(!is_open(app));
    }
    world_free(&w);
}
