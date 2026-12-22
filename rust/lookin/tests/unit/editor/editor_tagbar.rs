//! editor_tagbar: the preference followed by new tabs, available / shown /
//! list by file type; toggle (a message for a text file, the focus in the
//! list or back in the view, the layout event, NULL); set_shown over every
//! workspace; set_width moving the handles; the outline read again after a
//! pause in the edits, a hidden tagbar shown when the file gets an outline;
//! the cursor followed (not while the list has the focus); a row activated
//! (the jump through the real editor_open_at, or the cursor placed and
//! centred by the real editor_center_cursor in a buffer without a file),
//! Escape and q in the list, the close button; Vim mode (the status line,
//! its sort and file, the inactive class by the focus, the command line
//! hidden while the search bar shows); Markdown headings without a sort
//! button; release (the list left takes no key); the states taken,
//! compared (the preference alone too) and restored. The real code_intel
//! asks a fake language server (support::fake_lsp) for C files, which has
//! no symbols: the outline comes from the scanner, each reading seen as a
//! request of the server.

use lookin::core::app_types::app_static;
use lookin::core::app_types::App;
use crate::support::app::gstr;
use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, fake_lsp, iterate, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::core::app_events::{app_events_subscribe, APP_EVENT_LAYOUT_CHANGED};
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor_tagbar::{
    editor_tagbar_available, editor_tagbar_forget, editor_tagbar_list, editor_tagbar_ptr, editor_tagbar_release, editor_tagbar_set_shown,
    editor_tagbar_set_vim, editor_tagbar_set_width, editor_tagbar_shown, editor_tagbar_states_free,
    editor_tagbar_states_restore, editor_tagbar_states_same, editor_tagbar_states_take, editor_tagbar_toggle,
    editor_tagbar_wrap,
};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "editor_tagbar",
    display: true,
    cases: &[
        ("show", show),
        ("follow", follow),
        ("activate", activate),
        ("vim", vim),
        ("states", states),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    static PROJECT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static SYMBOLS_SEEN: Cell<u32> = const { Cell::new(0) }; // the outline requests of the server checked
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(Some("clangd"), Some("c"));
    PROJECT.with(|p| *p.borrow_mut() = tmp_dir("tagbar-test-XXXXXX"));
}

fn fini() {
    fake_lsp::cleanup();
    PROJECT.with(|p| {
        let _ = std::fs::remove_dir(&*p.borrow());
    });
}

fn calls_push(s: &str) {
    CALLS.with(|c| c.borrow_mut().push_str(s));
}

/// A tab's path: "/p/" is the project folder
fn path_of(path: Option<&str>) -> *mut c_char {
    match path {
        None => null_mut(),
        Some(p) => match p.strip_prefix("/p/") {
            None => gstr(p),
            Some(rest) => gstr(&PROJECT.with(|d| d.borrow().join(rest)).to_string_lossy()),
        },
    }
}

fn message(tab: &lookin::core::app_types::Tab, text: &CStr) {
    let tab = crate::support::editor::raw(tab);
    // SAFETY: a tab with its name
    let name = unsafe { crate::support::text(&(*tab).name) }.unwrap_or_default();
    let text = text.to_str().unwrap_or("");
    calls_push(&format!("[message {name}: {text}]"));
}

fn on_layout(_app: App) {
    calls_push("[layout]");
}

/// The calls since the last check: the outline read for a file ("[symbols
/// name]", in this order, a request of the server) then the other calls
fn check_calls(want: &str) {
    let mut others = String::new();
    let mut symbols = String::new();
    let mut n = 0;
    let mut p = want;
    while !p.is_empty() {
        let end = p.find(']').expect("a call ends with ]");
        if p.starts_with("[symbols ") {
            symbols.push_str(&p[..=end]);
            n += 1;
        } else {
            others.push_str(&p[..=end]);
        }
        p = &p[end + 1..];
    }
    let seen = SYMBOLS_SEEN.get();
    if n > 0 {
        fake_lsp::spin_until(|| fake_lsp::count("textDocument/documentSymbol") >= seen + n);
        fake_lsp::barrier(); // and no more
    }
    let mut got = String::new();
    let mut i = SYMBOLS_SEEN.get();
    while i < fake_lsp::count("textDocument/documentSymbol") {
        let (_, params) = fake_lsp::find("textDocument/documentSymbol", i).expect("a request");
        let uri_end = params.find("\"}").expect("the end of the uri");
        let uri = &params[..uri_end];
        got.push_str(&format!("[symbols {}]", &uri[uri.rfind('/').expect("a /") + 1..]));
        SYMBOLS_SEEN.set(SYMBOLS_SEEN.get() + 1);
        i += 1;
    }
    assert_eq!(got, symbols);
    CALLS.with(|c| {
        assert_eq!(*c.borrow(), others);
        c.borrow_mut().clear();
    });
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

const C_TEXT: &str = "int alpha(void) {\n    return 1;\n}\n\nstruct beta {\n    int x;\n};\n\nvoid \
                      delta(int a) {\n    alpha();\n}\n";
const MD_TEXT: &str = "# Title\n\ntext\n\n## Sub part\n\nmore\n";

#[repr(C)]
struct Tab {
    tab: lookin::core::app_types::Tab,
    paned: *mut GtkWidget,
    statusline: *mut GtkWidget,
    commandline: *mut GtkWidget,
    host: *mut GtkWidget,
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
    bx: *mut GtkWidget,
}

fn world_init(pref: bool) -> World {
    fake_lsp::reset();
    fake_lsp::caps("{\"documentSymbolProvider\":true}");
    fake_lsp::auto("textDocument/documentSymbol", Some("[]"));
    SYMBOLS_SEEN.set(0);
    // SAFETY: a zeroed AppData (valid zeroed), GTK started
    unsafe {
        let app = crate::support::app::app_new();
        app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
        (*app).settings_update(|s| s.tagbar = pref as c_int);
        (*app).editor_tagbar_width.set(200);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_widget_set_size_request(bx, 700, 600);
        let win = window(bx);
        World { app, win, bx }
    }
}

fn tab_init(w: &World, path: Option<&str>, name: &str, text: &str) -> Box<Tab> {
    // SAFETY: a zeroed Tab (pointers and integers), its widgets made; the
    // box keeps it in place while it is in the app's tabs
    unsafe {
        let mut t = Box::new(Tab {
            tab: EditorTab::new_tab(),
            paned: null_mut(),
            statusline: null_mut(),
            commandline: null_mut(),
            host: null_mut(),
        });
        std::rc::Rc::get_mut(&mut t.tab).unwrap().app = w.app.as_ref();
        t.tab.path.set(lookin::glib::take(path_of(path)).as_deref());
        t.tab.name.set(lookin::glib::take(gstr(name)).as_deref());
        t.tab.buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        let c = cstr(text);
        g::gtk_text_buffer_set_text(t.tab.buffer.ptr(), c.as_ptr(), -1);
        let mut start = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_start_iter(t.tab.buffer.ptr(), &mut start);
        g::gtk_text_buffer_place_cursor(t.tab.buffer.ptr(), &start);
        t.tab.view.set_ptr(g::gtk_text_view_new_with_buffer(t.tab.buffer.ptr()));
        let sw = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(sw.cast(), t.tab.view.ptr());
        g::gtk_widget_set_hexpand(sw, 1);
        t.paned = editor_tagbar_wrap(app_static(w.app), &t.tab, sw);
        g::gtk_widget_set_vexpand(t.paned, 1);
        g::gtk_box_append(w.bx.cast(), t.paned);
        t.statusline = g::gtk_label_new(c"status".as_ptr());
        g::gtk_box_append(w.bx.cast(), t.statusline);
        t.host = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        t.commandline = g::gtk_label_new(c"command".as_ptr());
        g::gtk_box_append(t.host.cast(), t.commandline);
        g::gtk_box_append(w.bx.cast(), t.host);
        crate::support::editor::list_push(&(*w.app).editors, EditorTab::as_raw(&t.tab));
        t
    }
}

fn tab_clear(t: &mut Tab) {
    // SAFETY: a tab of tab_init()
    unsafe {
        editor_tagbar_release(&t.tab);
        glib::gobject_ffi::g_object_unref(t.tab.buffer.ptr().cast());
        t.tab.path.clear();
        t.tab.name.clear();
    }
}

fn world_clear(w: &World) {
    // SAFETY: a world of world_init()
    unsafe {
        code_intel_shutdown(app_static(w.app));
        g::gtk_window_destroy(w.win.cast());
        spin(30);
        (*w.app).editors.borrow_mut().clear();
        for i in 0..(*w.app).num_workspaces.get() as usize {
            (&(*w.app).workspaces)[i].editors.borrow_mut().clear();
        }
    }
    CALLS.with(|c| c.borrow_mut().clear());
}

fn tp(t: &mut Tab) -> *mut EditorTab {
    EditorTab::as_raw(&t.tab)
}

fn rows(t: &mut Tab) -> c_uint {
    // SAFETY: a tab with a tagbar
    unsafe {
        let list = editor_tagbar_list(&crate::support::editor::tab_rc(tp(t)));
        assert!(!list.is_null());
        gtk4::gio::ffi::g_list_model_get_n_items(g::gtk_list_view_get_model(list.cast()).cast())
    }
}

fn selected(t: &mut Tab) -> c_uint {
    // SAFETY: a tab with a tagbar (its model a GtkSingleSelection)
    unsafe {
        let list = editor_tagbar_list(&crate::support::editor::tab_rc(tp(t)));
        g::gtk_single_selection_get_selected(g::gtk_list_view_get_model(list.cast()).cast())
    }
}

/// Wait until the list of t has n rows (5 s at most)
fn wait_rows(t: &mut Tab, n: c_uint) {
    let end = Instant::now() + Duration::from_secs(5);
    while rows(t) != n && Instant::now() < end {
        spin(10);
    }
    assert_eq!(rows(t), n);
}

fn focus_of(w: &World) -> *mut GtkWidget {
    // SAFETY: the world's window
    unsafe { g::gtk_root_get_focus(w.win.cast()) }
}

fn focus_in(w: &World, widget: *mut GtkWidget) -> bool {
    let f = focus_of(w);
    // SAFETY: widgets
    !f.is_null() && (f == widget || unsafe { g::gtk_widget_is_ancestor(f, widget) } != 0)
}

fn place_line(t: &mut Tab, line: c_int) {
    // SAFETY: a tab's buffer
    unsafe {
        let mut it = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_iter_at_line(t.tab.buffer.ptr(), &mut it, line);
        g::gtk_text_buffer_place_cursor(t.tab.buffer.ptr(), &it);
    }
}

/// A key typed in the list (its key controller, or an ancestor's)
fn key(w: *mut GtkWidget, keyval: u32) -> bool {
    // SAFETY: widgets and their controllers; "key-pressed" takes (guint,
    // guint, GdkModifierType) and returns a gboolean
    unsafe {
        let mut x = w;
        while !x.is_null() {
            let ctl = g::gtk_widget_observe_controllers(x);
            for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(ctl) {
                let c = gtk4::gio::ffi::g_list_model_get_item(ctl, i);
                glib::gobject_ffi::g_object_unref(c.cast());
                if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                    glib::gobject_ffi::g_object_unref(ctl.cast());
                    let mut handled: glib::ffi::gboolean = 0;
                    glib::gobject_ffi::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0u32,
                                                             0u32, &mut handled);
                    return handled != 0;
                }
            }
            glib::gobject_ffi::g_object_unref(ctl.cast());
            x = g::gtk_widget_get_parent(x);
        }
    }
    false
}

/// The first descendant of w of type t
fn find(w: *mut GtkWidget, ty: glib::ffi::GType) -> *mut GtkWidget {
    // SAFETY: a widget tree
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), ty) != 0 {
                return c;
            }
            let d = find(c, ty);
            if !d.is_null() {
                return d;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// The tagbar's "Tagbar" status line (its first label is the badge)
fn status_of(t: &Tab) -> *mut GtkWidget {
    let mut stack: Vec<*mut GtkWidget> = vec![t.paned];
    // SAFETY: a widget tree
    unsafe {
        while let Some(x) = stack.pop() {
            if g::gtk_widget_has_css_class(x, c"vim-statusline".as_ptr()) != 0 {
                return x;
            }
            let mut c = g::gtk_widget_get_first_child(x);
            while !c.is_null() && stack.len() < 64 {
                stack.push(c);
                c = g::gtk_widget_get_next_sibling(c);
            }
        }
    }
    null_mut()
}

fn label_text(status: *mut GtkWidget, index: usize) -> String {
    // SAFETY: a status line of labels
    unsafe {
        let mut c = g::gtk_widget_get_first_child(status);
        for _ in 0..index {
            c = g::gtk_widget_get_next_sibling(c);
        }
        borrowed(g::gtk_label_get_text(c.cast())).unwrap_or("").to_string()
    }
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn has_class(w: *mut GtkWidget, class: &std::ffi::CStr) -> bool {
    // SAFETY: a widget
    unsafe { g::gtk_widget_has_css_class(w, class.as_ptr()) != 0 }
}

fn grab(w: *mut GtkWidget) {
    // SAFETY: a widget
    unsafe { g::gtk_widget_grab_focus(w) };
}

fn emit(w: *mut c_void, signal: &std::ffi::CStr) {
    // SAFETY: an object with a signal without arguments
    unsafe { glib::gobject_ffi::g_signal_emit_by_name(w.cast(), signal.as_ptr()) };
}

fn activate_row(t: &mut Tab, row: c_uint) {
    // SAFETY: the tagbar's list view ("activate" takes a guint)
    unsafe { glib::gobject_ffi::g_signal_emit_by_name(editor_tagbar_list(&crate::support::editor::tab_rc(tp(t))).cast(), c"activate".as_ptr(), row) };
}

fn append_end(t: &mut Tab, text: &str) {
    // SAFETY: a tab's buffer
    unsafe {
        let mut end = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_end_iter(t.tab.buffer.ptr(), &mut end);
        let c = cstr(text);
        g::gtk_text_buffer_insert(t.tab.buffer.ptr(), &mut end, c.as_ptr(), -1);
    }
}

fn shown(t: &mut Tab) -> bool {
    editor_tagbar_shown(&crate::support::editor::tab_rc(tp(t))) != 0
}

fn available(t: &mut Tab) -> bool {
    editor_tagbar_available(&crate::support::editor::tab_rc(tp(t))) != 0
}

fn toggle(app: *mut AppData, t: *mut EditorTab, with_message: bool) {
    editor_tagbar_toggle(app_static(app), &crate::support::editor::tab_rc(t), if with_message { Some(message) } else { None });
}

fn move_to_ws1(w: &World, t: &mut Tab) {
    // SAFETY: the world's app
    unsafe {
        (*w.app).num_workspaces.set(2);
        (*w.app).current_ws.set(0);
        crate::support::editor::list_remove(&(*w.app).editors, tp(t));
        crate::support::editor::list_push(&(&(*w.app).workspaces)[1].editors, tp(t));
    }
}

fn show() {
    if no_display() {
        return;
    }
    let w = world_init(true);
    let mut c = tab_init(&w, Some("/p/main.c"), "main.c", C_TEXT);
    let mut md = tab_init(&w, Some("/p/notes.md"), "notes.md", MD_TEXT);
    let mut txt = tab_init(&w, Some("/p/plain.txt"), "plain.txt", "words\n");
    spin(50);
    // New tabs follow the preference, by file type
    assert!(available(&mut c));
    assert!(shown(&mut c));
    assert!(available(&mut md));
    assert!(shown(&mut md));
    assert!(!available(&mut txt));
    assert!(!shown(&mut txt));
    // SAFETY: NULL or the tabs
    unsafe {
        assert!(editor_tagbar_list(&crate::support::editor::tab_rc(tp(&mut txt))).is_null());
    }
    wait_rows(&mut c, 7);
    wait_rows(&mut md, 2);
    check_calls("[symbols main.c]");
    // Toggle: a message for a text file
    toggle(w.app, tp(&mut txt), true);
    check_calls("[message plain.txt: No tagbar for this file type (code and Markdown files)]");
    toggle(w.app, tp(&mut txt), false);
    check_calls("");
    assert!(shown(&mut c));
    // Hidden, the focus in the view; shown, the focus in the list
    toggle(w.app, tp(&mut c), true);
    assert!(!shown(&mut c));
    assert!(focus_of(&w) == c.tab.view.ptr());
    toggle(w.app, tp(&mut c), true);
    assert!(shown(&mut c));
    spin(30);
    // SAFETY: the tab
    assert!(focus_in(&w, unsafe { editor_tagbar_list(&crate::support::editor::tab_rc(tp(&mut c))) }));
    check_calls("[layout][layout]");
    // SAFETY: the world's app
    assert_ne!(unsafe { (*w.app).settings.get().tagbar }, 0); // this tab only
    // The preference: every tab, here and in another workspace
    move_to_ws1(&w, &mut md);
    // SAFETY: the world's app
    unsafe {
        editor_tagbar_set_shown(app_static(w.app), 0);
        assert_eq!((*w.app).settings.get().tagbar, 0);
    }
    assert!(!shown(&mut c));
    assert!(!shown(&mut md));
    // A tab opened next: hidden
    let mut c2 = tab_init(&w, Some("/p/two.c"), "two.c", C_TEXT);
    assert!(!shown(&mut c2));
    editor_tagbar_set_shown(app_static(w.app), 1);
    assert!(shown(&mut md));
    assert!(shown(&mut c2));
    assert!(!shown(&mut txt));
    // The width: the handles moved
    spin(100);
    // SAFETY: the panes, the world's app
    unsafe {
        let before = g::gtk_paned_get_position(c.paned.cast());
        editor_tagbar_set_width(app_static(w.app), 300);
        spin(100);
        assert_eq!((*w.app).editor_tagbar_width.get(), 300);
        assert_eq!(g::gtk_paned_get_position(c.paned.cast()), before - 100);
        assert_eq!(g::gtk_paned_get_position(md.paned.cast()), before - 100);
    }
    check_calls("[symbols two.c]");
    tab_clear(&mut c);
    tab_clear(&mut md);
    tab_clear(&mut txt);
    tab_clear(&mut c2);
    world_clear(&w);
}

fn follow() {
    if no_display() {
        return;
    }
    let w = world_init(true);
    let mut c = tab_init(&w, Some("/p/main.c"), "main.c", C_TEXT);
    let mut txt = tab_init(&w, Some("/p/plain.txt"), "plain.txt", "words\n");
    wait_rows(&mut c, 7);
    check_calls("[symbols main.c]");
    // An edit: read again after a pause (that starts again at each edit)
    append_end(&mut c, "\nint epsilon(void) { return 0; }\n");
    spin(300);
    append_end(&mut c, "\n");
    spin(400);
    check_calls("");
    wait_rows(&mut c, 8);
    check_calls("[symbols main.c]");
    // The cursor followed
    grab(c.tab.view.ptr());
    place_line(&mut c, 8);
    spin(150);
    assert_eq!(selected(&mut c), 4);
    place_line(&mut c, 0);
    spin(150);
    assert_eq!(selected(&mut c), 3);
    // Another mark: not followed (the cursor moved while the list had the
    // focus, then the view focused)
    // SAFETY: the tab
    grab(unsafe { editor_tagbar_list(&crate::support::editor::tab_rc(tp(&mut c))) });
    place_line(&mut c, 8);
    spin(150);
    grab(c.tab.view.ptr());
    spin(30);
    assert_eq!(selected(&mut c), 3);
    // SAFETY: the tab's buffer
    unsafe {
        let mut it = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_iter_at_line(c.tab.buffer.ptr(), &mut it, 8);
        g::gtk_text_buffer_create_mark(c.tab.buffer.ptr(), c"other".as_ptr(), &it, 1);
    }
    spin(150);
    assert_eq!(selected(&mut c), 3);
    // A passive view: its own cursor
    c.tab.view_passive.set(true);
    // SAFETY: the tab's buffer
    unsafe { c.tab.view_insert.set_ptr(g::gtk_text_buffer_get_mark(c.tab.buffer.ptr(), c"other".as_ptr())) };
    place_line(&mut c, 1);
    spin(150);
    assert_eq!(selected(&mut c), 4);
    c.tab.view_passive.set(false);
    c.tab.view_insert.clear();
    // Not while the list has the focus
    // SAFETY: the tab
    grab(unsafe { editor_tagbar_list(&crate::support::editor::tab_rc(tp(&mut c))) });
    place_line(&mut c, 0);
    spin(150);
    assert_eq!(selected(&mut c), 4);
    // Hidden: the cursor not followed
    grab(c.tab.view.ptr());
    place_line(&mut c, 0);
    spin(150);
    assert_eq!(selected(&mut c), 3);
    toggle(w.app, tp(&mut c), false);
    place_line(&mut c, 8);
    spin(150);
    toggle(w.app, tp(&mut c), false);
    assert_eq!(selected(&mut c), 3);
    check_calls("[layout][layout]");
    // Hidden: no reading; an edit read when shown again
    toggle(w.app, tp(&mut c), false);
    append_end(&mut c, "int zeta(void) { return 0; }\n");
    spin(700);
    check_calls("[layout]");
    toggle(w.app, tp(&mut c), false);
    check_calls("[symbols main.c][layout]");
    // Shown again without an edit: not read again
    toggle(w.app, tp(&mut c), false);
    toggle(w.app, tp(&mut c), false);
    check_calls("[layout][layout]");
    // A text file renamed to a C file: shown at its next edit
    // SAFETY: the tab's strings, buffer and tagbar
    unsafe {
        txt.tab.path.set(lookin::glib::take(path_of(Some("/p/plain.c"))).as_deref());
        txt.tab.name.set(lookin::glib::take(gstr("plain.c")).as_deref());
        assert!(!shown(&mut txt));
        g::gtk_text_buffer_set_text(txt.tab.buffer.ptr(), c"int one(void) { return 1; }\n".as_ptr(), -1);
        assert!(shown(&mut txt));
        wait_rows(&mut txt, 2);
        spin(700);
        check_calls("[symbols plain.c][symbols plain.c]"); // set_text: a deletion (shown), an insertion (later)
        // Release: nothing followed any more
        let tb = editor_tagbar_ptr(&txt.tab);
        assert!(!tb.is_null());
        editor_tagbar_release(&crate::support::editor::tab_rc(tp(&mut txt)));
        assert!(editor_tagbar_ptr(&txt.tab).is_null());
        assert_eq!(
            glib::gobject_ffi::g_signal_handler_find(txt.tab.buffer.ptr().cast(), glib::gobject_ffi::G_SIGNAL_MATCH_DATA, 0,
                                                     0, null_mut(), null_mut(), tb),
            0
        );
    }
    // The list left in the pane takes no key
    // SAFETY: the GType of GtkListView
    let left = find(txt.paned, unsafe { g::gtk_list_view_get_type() });
    assert!(!left.is_null());
    assert!(!key(left, gdk::GDK_KEY_Down as u32));
    assert!(!key(left, gdk::GDK_KEY_Escape as u32));
    toggle(w.app, tp(&mut txt), true);
    // SAFETY: the tab and its widgets
    unsafe { editor_tagbar_set_vim(&crate::support::editor::tab_rc(tp(&mut txt)), txt.statusline, txt.commandline) };
    assert!(!shown(&mut txt));
    assert!(!available(&mut txt));
    editor_tagbar_release(&crate::support::editor::tab_rc(tp(&mut txt)));
    check_calls("");
    tab_clear(&mut c);
    tab_clear(&mut txt);
    world_clear(&w);
}

fn insert_line(t: &mut Tab) -> (c_int, c_int) {
    // SAFETY: a tab's buffer
    unsafe {
        let mut it = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_iter_at_mark(t.tab.buffer.ptr(), &mut it, g::gtk_text_buffer_get_insert(t.tab.buffer.ptr()));
        (g::gtk_text_iter_get_line(&it), g::gtk_text_iter_get_line_index(&it))
    }
}

fn activate() {
    if no_display() {
        return;
    }
    let w = world_init(true);
    let mut c = tab_init(&w, Some("/p/main.c"), "main.c", C_TEXT);
    // A long scratch text: its heading far down, the view scrolled to it
    let mut long_md = String::from("# Title\n");
    for _ in 0..200 {
        long_md.push_str("line\n");
    }
    long_md.push_str("## Sub part\n\nmore\n");
    let mut md = tab_init(&w, None, "scratch.md", &long_md);
    wait_rows(&mut c, 7);
    wait_rows(&mut md, 2);
    check_calls("[symbols main.c]");
    // SAFETY: the GType of GtkButton
    let button_type = unsafe { g::gtk_button_get_type() };
    // Markdown: headings, no sort button
    assert!(visible(find(c.paned, button_type)));
    assert!(!visible(find(md.paned, button_type)));
    // A file: the jump (the real editor_open_at(): the tab of the file
    // focused, its cursor on the symbol)
    activate_row(&mut c, 4);
    spin(30);
    check_calls("");
    let (line, index) = insert_line(&mut c);
    assert_eq!(line, 8);
    assert_eq!(index, 5);
    // SAFETY: the world's app
    assert!(unsafe { crate::support::editor::raw((*w.app).last_focused()) } == tp(&mut c));
    assert!(focus_of(&w) == c.tab.view.ptr());
    // No file: the cursor placed and centred (the real
    // editor_center_cursor(): the view scrolled down to it)
    // SAFETY: the view's adjustment
    unsafe {
        let vadj = g::gtk_scrollable_get_vadjustment(md.tab.view.ptr().cast());
        g::gtk_adjustment_set_value(vadj, 0.0);
        spin(30);
        assert_eq!(g::gtk_adjustment_get_value(vadj), 0.0);
        activate_row(&mut md, 1);
        spin(60);
        check_calls("");
        assert_eq!(insert_line(&mut md).0, 201);
        let mut i = 0;
        while i < 100 && g::gtk_adjustment_get_value(vadj) == 0.0 {
            spin(20);
            i += 1;
        }
        assert!(g::gtk_adjustment_get_value(vadj) > 0.0);
        assert!(focus_of(&w) == md.tab.view.ptr());
        // An empty path is no file either: back to the top
        md.tab.path.set(lookin::glib::take(gstr("")).as_deref());
        activate_row(&mut md, 0);
        spin(60);
        check_calls("");
        assert_eq!(insert_line(&mut md).0, 0);
        let mut i = 0;
        while i < 100 && g::gtk_adjustment_get_value(vadj) > 0.0 {
            spin(20);
            i += 1;
        }
        assert_eq!(g::gtk_adjustment_get_value(vadj), 0.0);
    }
    // Escape: back to the view; q: closed
    // SAFETY: the tab
    grab(unsafe { editor_tagbar_list(&crate::support::editor::tab_rc(tp(&mut c))) });
    assert!(key(focus_of(&w), gdk::GDK_KEY_Escape as u32));
    assert!(focus_of(&w) == c.tab.view.ptr());
    assert!(shown(&mut c));
    // SAFETY: the tab
    grab(unsafe { editor_tagbar_list(&crate::support::editor::tab_rc(tp(&mut c))) });
    assert!(key(focus_of(&w), gdk::GDK_KEY_q as u32));
    assert!(!shown(&mut c));
    assert!(focus_of(&w) == c.tab.view.ptr());
    check_calls("[layout]");
    // The close button
    // SAFETY: the tagbar's widgets
    unsafe {
        let button = g::gtk_widget_get_last_child(g::gtk_widget_get_parent(find(md.paned, button_type)));
        assert_eq!(borrowed(g::gtk_widget_get_tooltip_text(button)), Some("Hide Tagbar (q)"));
        assert!(!button.is_null());
        emit(button.cast(), c"clicked");
    }
    assert!(!shown(&mut md));
    check_calls("[layout]");
    tab_clear(&mut c);
    tab_clear(&mut md);
    world_clear(&w);
}

fn vim() {
    if no_display() {
        return;
    }
    let w = world_init(true);
    let mut c = tab_init(&w, Some("/p/main.c"), "main.c", C_TEXT);
    wait_rows(&mut c, 7);
    let status = status_of(&c);
    assert!(!status.is_null());
    assert!(!visible(status));
    // Hidden: not filled
    assert_eq!(label_text(status, 1), "");
    assert_eq!(label_text(status, 2), "");
    // SAFETY: the tab and its widgets
    unsafe { editor_tagbar_set_vim(&crate::support::editor::tab_rc(tp(&mut c)), c.statusline, c.commandline) };
    assert!(visible(status));
    assert_eq!(label_text(status, 0), "Tagbar");
    assert_eq!(label_text(status, 1), "Name");
    assert_eq!(label_text(status, 2), "main.c");
    // The sort button: "Order" (file order), "Name" again
    // SAFETY: the GType of GtkButton
    let sort = find(c.paned, unsafe { g::gtk_button_get_type() });
    emit(sort.cast(), c"clicked");
    assert_eq!(label_text(status, 1), "Order");
    emit(sort.cast(), c"clicked");
    assert_eq!(label_text(status, 1), "Name");
    // By the focus: the tagbar's status line or the view's greyed
    grab(c.tab.view.ptr());
    spin(30);
    assert!(has_class(status, c"vim-statusline-inactive"));
    assert!(!has_class(c.statusline, c"vim-statusline-inactive"));
    // SAFETY: the tab
    grab(unsafe { editor_tagbar_list(&crate::support::editor::tab_rc(tp(&mut c))) });
    spin(30);
    assert!(!has_class(status, c"vim-statusline-inactive"));
    assert!(has_class(c.statusline, c"vim-statusline-inactive"));
    // The search bar in the command line area, in place of the command line
    // SAFETY: the tab's widgets
    unsafe {
        let bar = g::gtk_widget_get_last_child(c.host);
        assert!(bar != c.commandline);
        g::gtk_widget_set_visible(bar, 1);
        assert!(!visible(c.commandline));
        g::gtk_widget_set_visible(bar, 0);
        assert!(visible(c.commandline));
        g::gtk_widget_set_visible(bar, 1);
        // The file renamed: shown at the next outline
        c.tab.name.set(lookin::glib::take(gstr("renamed.c")).as_deref());
    }
    append_end(&mut c, "int eta(void) { return 0; }\n");
    spin(700);
    assert_eq!(label_text(status, 2), "renamed.c");
    // Out of Vim: the command line back, the view's status line as it was
    // SAFETY: the tab and its widgets, NULL
    unsafe {
        editor_tagbar_set_vim(&crate::support::editor::tab_rc(tp(&mut c)), null_mut(), null_mut());
        assert!(!visible(status));
        assert!(visible(c.commandline));
        assert!(!has_class(c.statusline, c"vim-statusline-inactive"));
        assert!(g::gtk_widget_get_last_child(c.host) == c.commandline);
        // Release takes Vim mode away too
        editor_tagbar_set_vim(&crate::support::editor::tab_rc(tp(&mut c)), c.statusline, c.commandline);
        g::gtk_widget_set_visible(g::gtk_widget_get_last_child(c.host), 1);
        grab(editor_tagbar_list(&crate::support::editor::tab_rc(tp(&mut c))));
        spin(30);
        editor_tagbar_release(&crate::support::editor::tab_rc(tp(&mut c)));
    }
    assert!(visible(c.commandline));
    assert!(!has_class(c.statusline, c"vim-statusline-inactive"));
    tab_clear(&mut c);
    world_clear(&w);
}

fn states() {
    if no_display() {
        return;
    }
    let w = world_init(false);
    let mut a = tab_init(&w, Some("/p/a.c"), "a.c", C_TEXT);
    let mut b = tab_init(&w, Some("/p/b.md"), "b.md", MD_TEXT);
    let mut d = tab_init(&w, Some("/p/d.c"), "d.c", C_TEXT);
    move_to_ws1(&w, &mut d);
    // SAFETY: the world's app and tabs; states taken and freed once
    unsafe {
        let s0 = editor_tagbar_states_take(app_static(w.app));
        assert_ne!(editor_tagbar_states_same(s0, s0), 0);
        assert_eq!(editor_tagbar_states_same(s0, null_mut()), 0);
        assert_eq!(editor_tagbar_states_same(null_mut(), s0), 0);
        assert_ne!(editor_tagbar_states_same(null_mut(), null_mut()), 0);
        // Only the preference differs
        (*w.app).settings_update(|s| s.tagbar = ((*w.app).settings.get().tagbar == 0) as c_int);
        let pref = editor_tagbar_states_take(app_static(w.app));
        assert_eq!(editor_tagbar_states_same(s0, pref), 0);
        editor_tagbar_states_free(pref);
        (*w.app).settings_update(|s| s.tagbar = ((*w.app).settings.get().tagbar == 0) as c_int);
        toggle(w.app, tp(&mut b), false);
        toggle(w.app, tp(&mut d), false);
        let s1 = editor_tagbar_states_take(app_static(w.app));
        assert_eq!(editor_tagbar_states_same(s0, s1), 0);
        // Back: the tabs and the preference
        editor_tagbar_set_shown(app_static(w.app), 1);
        let s2 = editor_tagbar_states_take(app_static(w.app));
        assert_eq!(editor_tagbar_states_same(s1, s2), 0); // the preference
        editor_tagbar_states_restore(app_static(w.app), s0);
        assert_eq!((*w.app).settings.get().tagbar, 0);
        assert!(!shown(&mut a));
        assert!(!shown(&mut b));
        assert!(!shown(&mut d));
        let s3 = editor_tagbar_states_take(app_static(w.app));
        assert_ne!(editor_tagbar_states_same(s0, s3), 0);
        editor_tagbar_states_restore(app_static(w.app), s1);
        assert!(shown(&mut b));
        assert!(shown(&mut d));
        assert!(!shown(&mut a));
        // A tab released or closed meanwhile: skipped
        editor_tagbar_release(&crate::support::editor::tab_rc(tp(&mut a)));
        editor_tagbar_states_restore(app_static(w.app), s2);
        assert!(!shown(&mut a));
        let gone = editor_tagbar_ptr(&b.tab);
        g::gtk_box_remove(w.bx.cast(), b.paned);
        glib::gobject_ffi::g_signal_handlers_disconnect_matched(b.tab.buffer.ptr().cast(),
                                                                glib::gobject_ffi::G_SIGNAL_MATCH_DATA, 0, 0,
                                                                null_mut(), null_mut(), gone);
        editor_tagbar_forget(&b.tab); // the tab closed
        crate::support::editor::list_remove(&(*w.app).editors, tp(&mut b));
        editor_tagbar_states_restore(app_static(w.app), s0);
        assert!(editor_tagbar_states_same(s1, s0) == 0);
        editor_tagbar_states_restore(app_static(w.app), null_mut());
        // Only the panes still alive in both count
        let s4 = editor_tagbar_states_take(app_static(w.app));
        assert!(!shown(&mut d));
        assert_ne!(editor_tagbar_states_same(s3, s4), 0);
        editor_tagbar_states_free(s0);
        editor_tagbar_states_free(s1);
        editor_tagbar_states_free(s2);
        editor_tagbar_states_free(s3);
        editor_tagbar_states_free(s4);
        editor_tagbar_states_free(null_mut());
    }
    tab_clear(&mut a);
    tab_clear(&mut b);
    tab_clear(&mut d);
    world_clear(&w);
}
