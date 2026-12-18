//! code_refs (code_refs.rs and code_refs_find.rs) on a small project on
//! disk, with the real code_intel and a fake language server
//! (support::fake_lsp), the real editor (the files opened as tabs made by
//! hand by its open hook, the tab focused and its cursor recorded), editor
//! notebooks, Git tab and remote_path_display_name (no machine, base
//! names): the server's references are listed in a References tab after
//! the Git tab (the file of the lookup first, a header per file with its
//! count, then its lines), a row opens its place (remembered first), the
//! back key returns to the lookup; without a server the project's whole
//! words are found in a worker (an unsaved tab's text used); not code or no
//! word is said; the Search tab shows "searching", then the results
//! (relative paths, a note, an area that describes and opens its files),
//! and a page set aside gets its results; close_shown, open / close, and
//! the workspaces hidden / shown / removed.

use crate::support::app::{app_new, gstr};
use crate::support::display::{no_display, window};
use crate::support::text::{iter, iter_at_line, set_text};
use crate::support::widget_tree::is_type;
use crate::support::{borrowed, cstr, fake_lsp, set_contents, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::code::code_index::{code_reference_free, CodeReference};
use lookin::code::code_intel::code_intel_shutdown;
use lookin::code::code_nav::code_nav_back;
use lookin::code::code_refs::{
    code_refs_attach_search, code_refs_close, code_refs_close_shown, code_refs_detach_search, code_refs_open,
    code_refs_page, code_refs_search_page, code_refs_set_search, code_refs_show_search, code_refs_show_searching,
    code_refs_workspace_hidden, code_refs_workspace_removed, code_refs_workspace_shown,
};
use lookin::code::code_refs_find::code_refs_find;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor::editor_set_open_hook;
use lookin::editor::editor_notebooks::{editor_page_is_movable, editor_page_layout_key};
use lookin::git::git_tab::{git_tab_init, git_tab_page};
use lookin::search::project_search::SearchArea;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "code_refs",
    display: true,
    cases: &[("server", server), ("index", index), ("search", search), ("pages", pages)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
    static THE_APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
}

fn init() {
    fake_lsp::init(Some("clangd"), None);
    // SAFETY: a hook of the right type
    unsafe { editor_set_open_hook(Some(on_open)) };
}

fn fini() {
    fake_lsp::cleanup();
}

const REFERENCES: &str = "textDocument/references";

fn root() -> String {
    ROOT.with_borrow(String::clone)
}

fn log_clear() {
    LOG.with_borrow_mut(String::clear);
}

fn log_push(s: &str) {
    LOG.with_borrow_mut(|l| l.push_str(s));
}

/// text with root as <p>
fn log_rooted(text: Option<&str>) {
    log_push(&text.unwrap_or("(null)").replace(&root(), "<p>"));
}

/// A location of the project in JSON
fn loc(name: &str, line: i32, column: i32) -> String {
    format!(
        "{{\"uri\":\"file://{}/{name}\",\"range\":{{\"start\":{{\"line\":{line},\"character\":{column}}},\
         \"end\":{{\"line\":{line},\"character\":{column}}}}}}}",
        root()
    )
}

/// The editor's open hook (the real editor_open_at() opening a file
/// without a tab): a tab made by hand on it, its text read from the file
unsafe extern "C" fn on_open(app: *mut AppData, name: *const c_char, full: *const c_char, _dedicated: c_int) -> c_int {
    let t = glib::ffi::g_malloc0(std::mem::size_of::<EditorTab>()) as *mut EditorTab;
    (*t).app = app;
    (*t).name = glib::ffi::g_strdup(name);
    (*t).path = glib::ffi::g_strdup(full);
    let text = std::fs::read_to_string(borrowed(full).unwrap()).unwrap();
    (*t).buffer = g::gtk_text_buffer_new(null_mut());
    set_text((*t).buffer, &text);
    (*t).view = glib::gobject_ffi::g_object_ref_sink(g::gtk_text_view_new_with_buffer((*t).buffer).cast()).cast();
    (*app).editors = glib::ffi::g_list_append((*app).editors.cast(), t.cast()).cast();
    1
}

/// The place editor_open_at() went to: the tab it focused, its cursor
fn log_opened() {
    let app = THE_APP.get();
    // SAFETY: the world's app; its focused tab
    unsafe {
        let t = if app.is_null() { null_mut() } else { (*app).last_focused_editor };
        if t.is_null() {
            return;
        }
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_mark((*t).buffer, &mut it, g::gtk_text_buffer_get_insert((*t).buffer));
        log_push("open ");
        log_rooted(borrowed((*t).path));
        log_push(&format!(" {}:{};", g::gtk_text_iter_get_line(&it), g::gtk_text_iter_get_line_index(&it)));
        (*app).last_focused_editor = null_mut();
    }
}

/// The log, the places opened first
fn logged() -> String {
    log_opened();
    LOG.with_borrow(String::clone)
}

unsafe extern "C" fn on_message(_tab: *mut EditorTab, message: *const c_char) {
    log_opened();
    log_push("message ");
    log_rooted(borrowed(message));
    log_push(";");
}

/// The visible labels under w, '|' after each, root as <p>, its name as
/// <name>
fn labels(s: &mut String, w: *mut GtkWidget) {
    // SAFETY: a live widget tree
    unsafe {
        if is_type(w, g::gtk_label_get_type()) && g::gtk_widget_get_visible(w) != 0 {
            let r = root();
            let name = std::path::Path::new(&r).file_name().unwrap().to_str().unwrap().to_string();
            let t = borrowed(g::gtk_label_get_text(w.cast())).unwrap_or("").replace(&r, "<p>").replace(&name, "<name>");
            s.push_str(&t);
            s.push('|');
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            labels(s, c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

fn find_type(w: *mut GtkWidget, ty: glib::ffi::GType) -> *mut GtkWidget {
    if is_type(w, ty) {
        return w;
    }
    // SAFETY: a live widget tree
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find_type(c, ty);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn settle(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        // SAFETY: the default main context
        unsafe { glib::ffi::g_main_context_iteration(null_mut(), 0) };
    }
}

#[track_caller]
fn assert_labels(page: *mut GtkWidget, expected: &str) {
    settle(120);
    let mut s = String::new();
    labels(&mut s, page);
    assert_eq!(s, expected);
}

struct World {
    app: *mut AppData,
    tab: *mut EditorTab,
    win: *mut GtkWidget,
}

fn write_file(name: &str, text: &str) {
    set_contents(PathBuf::from(root()).join(name), text);
}

/// A project (a.c open in a tab, cursor in "count" on line 1; b.c and a
/// header on disk), a window with the preview notebook: preview, Git,
/// other; the fake language server serves C when server
fn world_new(server: bool) -> World {
    fake_lsp::reset();
    fake_lsp::serve(if server { Some("c") } else { None });
    fake_lsp::caps("{\"positionEncoding\":\"utf-8\",\"referencesProvider\":true}");
    let r = tmp_dir("lookin-refs-XXXXXX");
    std::fs::create_dir(r.join(".git")).unwrap();
    ROOT.set(r.to_str().unwrap().to_string());
    write_file("a.c", "int count;\n");
    write_file("b.c", "extern int count;\nint counter = 1;\nint g(void) { return count; }\n");
    write_file("c.h", "int count(void);\n");
    let app = app_new();
    // SAFETY: a zeroed EditorTab, GTK started
    unsafe {
        let tab = glib::ffi::g_malloc0(std::mem::size_of::<EditorTab>()) as *mut EditorTab;
        (*tab).name = gstr("a.c");
        (*tab).path = gstr(r.join("a.c").to_str().unwrap());
        (*tab).buffer = g::gtk_text_buffer_new(null_mut());
        set_text((*tab).buffer, "int count;\nint f(void) { return count + 1; }\n");
        g::gtk_text_buffer_set_modified((*tab).buffer, 1); // not saved: its text is searched
        let it = iter_at_line((*tab).buffer, 1, 23);
        g::gtk_text_buffer_place_cursor((*tab).buffer, &it);
        (*tab).view = g::gtk_text_view_new_with_buffer((*tab).buffer);
        (*app).editors = glib::ffi::g_list_append(null_mut(), tab.cast()).cast();
        THE_APP.set(app);
        (*app).notebook = g::gtk_notebook_new();
        g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_label_new(c"preview".as_ptr()), null_mut());
        git_tab_init(app); // the real Git tab, second
        let _git_page = git_tab_page(app);
        g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_label_new(c"other".as_ptr()), null_mut());
        (*app).viewer_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_widget_set_size_request((*app).viewer_box, 600, 400);
        g::gtk_box_append((*app).viewer_box.cast(), (*app).notebook);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(bx.cast(), (*tab).view);
        g::gtk_box_append(bx.cast(), (*app).viewer_box);
        let win = window(bx);
        (*app).window = win.cast();
        log_clear();
        World { app, tab, win }
    }
}

fn world_free(w: World) {
    // SAFETY: the world's app and window
    unsafe {
        code_intel_shutdown(w.app);
        g::gtk_window_destroy(w.win.cast());
    }
    THE_APP.set(null_mut());
    let _ = std::fs::remove_dir_all(root());
    ROOT.set(String::new());
    log_clear();
    // app and tab leak: pages may still point at them
    let _ = w.tab;
}

fn list_of(page: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a type getter
    find_type(page, unsafe { g::gtk_list_view_get_type() })
}

fn n_rows(page: *mut GtkWidget) -> u32 {
    // SAFETY: the page's list view and its model
    unsafe { gtk4::gio::ffi::g_list_model_get_n_items(g::gtk_list_view_get_model(list_of(page).cast()).cast()) }
}

/// The key controllers of the list, newest first, until one handles it
fn list_key(page: *mut GtkWidget, keyval: u32, state: gdk::GdkModifierType) -> bool {
    let list = list_of(page);
    let mut handled: glib::ffi::gboolean = 0;
    // SAFETY: the list's controllers; "key-pressed" takes (guint, guint,
    // GdkModifierType) and returns a gboolean
    unsafe {
        let ctls = g::gtk_widget_observe_controllers(list);
        let mut i = 0;
        while i < gtk4::gio::ffi::g_list_model_get_n_items(ctls) && handled == 0 {
            let c = gtk4::gio::ffi::g_list_model_get_item(ctls, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                glib::gobject_ffi::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0u32, state, &mut handled);
            }
            glib::gobject_ffi::g_object_unref(c.cast());
            i += 1;
        }
        glib::gobject_ffi::g_object_unref(ctls.cast());
    }
    handled != 0
}

fn activate(list: *mut GtkWidget, position: u32) {
    // SAFETY: a list view; "activate" takes a guint
    unsafe { glib::gobject_ffi::g_signal_emit_by_name(list.cast(), c"activate".as_ptr(), position as c_uint) };
}

fn find(w: &World) -> bool {
    // SAFETY: the world's app and tab
    unsafe { code_refs_find(w.app, w.tab, Some(on_message)) != 0 }
}

fn server() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    assert!(find(&w));
    assert_eq!(logged(), "message Searching the references of count...;");
    let (id, params) = fake_lsp::wait(REFERENCES, 0);
    assert!(params.contains("\"position\":{\"line\":1,\"character\":21}")); // the word's start
    assert!(params.contains("\"includeDeclaration\":true"));
    // SAFETY: the world's app
    assert!(unsafe { code_refs_page(w.app) }.is_null());
    // Answered: b.c's then the tab's own; the lookup's file comes first
    let locs = format!("[{},{},{},{}]", loc("b.c", 2, 21), loc("a.c", 1, 23), loc("b.c", 0, 11), loc("a.c", 0, 4));
    log_clear();
    fake_lsp::reply(id, Some(&locs));
    // SAFETY: the world's app
    fake_lsp::spin_until(|| !unsafe { code_refs_page(w.app) }.is_null());
    // SAFETY: the world's app, notebook and buffers
    unsafe {
        let page = code_refs_page(w.app);
        assert!(!page.is_null());
        let nb: *mut g::GtkNotebook = (*w.app).notebook.cast();
        assert_eq!(g::gtk_notebook_page_num(nb, page), 2); // after Git
        assert_eq!(g::gtk_notebook_get_current_page(nb), 2);
        assert_eq!(borrowed(editor_page_layout_key(page)), Some("references"));
        assert_ne!(editor_page_is_movable(page), 0);
        assert_eq!(n_rows(page), 6);
        assert_labels(
            page,
            concat!(
                "References to count: 4 in 2 files (clangd; Enter opens)|",
                "a.c  a.c · 2|    1  int count;|    2  int f(void) { return count + 1; }|", // the tab's text
                "b.c  b.c · 2|    1  extern int count;|    3  int g(void) { return count; }|"
            ),
        );

        // A row opens its place, the lookup remembered first
        let list = list_of(page);
        log_clear();
        activate(list, 4);
        log_opened();
        activate(list, 0); // a header: nothing
        log_opened();
        // a header: its file's first occurrence; the cursor of the lookup remembered
        assert_eq!(logged(), "open <p>/b.c 0:11;open <p>/a.c 0:4;");
        // The back key (Notepad: Ctrl+Alt+-) returns to the lookup
        log_clear();
        assert!(!list_key(page, gdk::GDK_KEY_a as u32, gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK));
        assert!(list_key(page, gdk::GDK_KEY_minus as u32, gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK));
        assert_eq!(logged(), "open <p>/a.c 1:23;");
        // The cursor of the lookup was remembered in the jump history: once
        // the cursor moved, Back returns there
        let mut start = iter();
        g::gtk_text_buffer_get_start_iter((*w.tab).buffer, &mut start);
        g::gtk_text_buffer_place_cursor((*w.tab).buffer, &start);
        log_clear();
        assert_ne!(code_nav_back(w.app, w.tab, Some(on_message)), 0);
        assert_eq!(logged(), "open <p>/a.c 1:23;message Back to a.c:2;");
        g::gtk_text_buffer_get_iter_at_line_index((*w.tab).buffer, &mut start, 1, 23);
        g::gtk_text_buffer_place_cursor((*w.tab).buffer, &start);

        // None found: said in the page
        find(&w);
        log_clear();
        fake_lsp::reply(fake_lsp::wait(REFERENCES, 1).0, Some("[]"));
        fake_lsp::spin_until(|| LOG.with_borrow(|l| !l.is_empty()));
        assert_eq!(logged(), "message 0 references to count (References tab);");
        assert_labels(page, "No references to count found (clangd)|");
    }
    world_free(w);
}

fn index() {
    if no_display() {
        return;
    }
    let w = world_new(false);
    // No server: whole words of the project, the tab's unsaved text
    assert!(find(&w));
    let mut page = null_mut();
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end && {
        // SAFETY: the world's app
        page = unsafe { code_refs_page(w.app) };
        page.is_null()
    } {
        // SAFETY: the default main context
        unsafe { glib::ffi::g_main_context_iteration(null_mut(), 0) };
    }
    assert!(!page.is_null());
    assert_labels(
        page,
        concat!(
            "References to count: 5 in 3 files (whole words in the project; Enter opens)|",
            "a.c  a.c · 2|    1  int count;|    2  int f(void) { return count + 1; }|",
            "b.c  b.c · 2|    1  extern int count;|    3  int g(void) { return count; }|", // not counter
            "c.h  c.h · 1|    1  int count(void);|"
        ),
    );
    assert_eq!(
        logged(),
        concat!("message Searching the references of count...;", "message 5 references to count (References tab);")
    );

    // Not on a word; not code
    log_clear();
    // SAFETY: the world's tab
    unsafe {
        let it = iter_at_line((*w.tab).buffer, 1, 12); // on "{"
        g::gtk_text_buffer_place_cursor((*w.tab).buffer, &it);
        assert!(!find(&w));
        glib::ffi::g_free((*w.tab).path.cast());
        (*w.tab).path = gstr(PathBuf::from(root()).join("notes.txt").to_str().unwrap());
    }
    assert!(!find(&w));
    assert_eq!(logged(), "message No identifier under the cursor;message No code navigation for this file type;");
    world_free(w);
}

unsafe extern "C" fn area_describe(_app: *mut AppData, path: *const c_char, title: *mut *mut c_char,
                                   detail: *mut *mut c_char, icon_name: *mut *mut c_char) -> c_int {
    if !borrowed(path).unwrap().ends_with(".h") {
        return 0;
    }
    *title = gstr("Header");
    *detail = gstr("in notes");
    *icon_name = gstr("x.h");
    1
}

unsafe extern "C" fn area_open(_app: *mut AppData, path: *const c_char, line: c_int, column: c_int) -> c_int {
    log_push("area open ");
    log_rooted(borrowed(path));
    log_push(&format!(" {line}:{column};"));
    1
}

fn area() -> SearchArea {
    SearchArea {
        exclude: null(),
        xml_name: null(),
        describe: area_describe as *const c_void,
        open: area_open as *const c_void,
    }
}

fn reference(name: &str, line: i32, column: i32, length: i32, text: &str) -> *mut CodeReference {
    // SAFETY: a zeroed CodeReference, its strings g_malloc'd
    unsafe {
        let r = glib::ffi::g_malloc0(std::mem::size_of::<CodeReference>()) as *mut CodeReference;
        (*r).path = gstr(PathBuf::from(root()).join(name).to_str().unwrap());
        (*r).line = line;
        (*r).column = column;
        (*r).length = length;
        (*r).text = gstr(text);
        r
    }
}

fn some_refs() -> *mut glib::ffi::GPtrArray {
    // SAFETY: code_reference_free frees a CodeReference
    unsafe {
        let free: unsafe extern "C" fn(glib::ffi::gpointer) =
            std::mem::transmute(code_reference_free as unsafe extern "C" fn(*mut CodeReference));
        let refs = glib::ffi::g_ptr_array_new_with_free_func(Some(free));
        glib::ffi::g_ptr_array_add(refs, reference("b.c", 1, 4, 5, "int counter = 1;").cast());
        glib::ffi::g_ptr_array_add(refs, reference("c.h", 0, 4, 5, "int count(void);").cast());
        refs
    }
}

fn search() {
    if no_display() {
        return;
    }
    let w = world_new(false);
    let r = cstr(&root());
    let a = area();
    // SAFETY: the world's app; the arrays and strings alive over the calls
    unsafe {
        code_refs_show_searching(w.app, c"count".as_ptr(), r.as_ptr());
        let page = code_refs_search_page(w.app);
        assert!(!page.is_null());
        assert_labels(page, "Searching for count in <name>…|");
        let refs = some_refs();
        code_refs_show_search(w.app, c"count".as_ptr(), refs.cast(), r.as_ptr(), c"any case".as_ptr(), c"stopped at 2".as_ptr(), &a);
        glib::ffi::g_ptr_array_unref(refs);
        assert_labels(
            page,
            concat!(
                "count: 2 results in 2 files · stopped at 2 (any case; Enter opens)|",
                "b.c  b.c · 1|    2  int counter = 1;|Header  in notes · 1|    1  int count(void);|"
            ),
        );
        // The area opens its files its own way
        log_clear();
        activate(list_of(page), 3);
        assert_eq!(logged(), "area open <p>/c.h 0:4;");

        // Set aside with its workspace's results, then back
        let aside = code_refs_detach_search(w.app);
        assert!(aside == page);
        assert!(code_refs_search_page(w.app).is_null());
        let refs = some_refs();
        code_refs_set_search(aside, c"counter".as_ptr(), refs.cast(), r.as_ptr(), c"whole words".as_ptr(), null(), null());
        glib::ffi::g_ptr_array_unref(refs);
        code_refs_attach_search(w.app, aside);
        assert!(code_refs_search_page(w.app) == page);
        assert_labels(
            page,
            concat!(
                "counter: 2 results in 2 files (whole words; Enter opens)|",
                "b.c  b.c · 1|    2  int counter = 1;|c.h  c.h · 1|    1  int count(void);|"
            ),
        ); // no area now
    }
    world_free(w);
}

fn pages() {
    if no_display() {
        return;
    }
    let w = world_new(false);
    // SAFETY: the world's app and notebook; its workspaces
    unsafe {
        let nb: *mut g::GtkNotebook = (*w.app).notebook.cast();
        let refs = code_refs_open(w.app, 0);
        let search = code_refs_open(w.app, 1);
        assert!(!refs.is_null());
        assert!(!search.is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 5);
        assert_eq!(g::gtk_notebook_page_num(nb, refs), 2);
        assert_eq!(g::gtk_notebook_page_num(nb, search), 3);
        // close_shown: only the current one
        g::gtk_notebook_set_current_page(nb, 0);
        settle(50);
        assert_eq!(code_refs_close_shown(w.app), 0);
        g::gtk_notebook_set_current_page(nb, 3);
        settle(50);
        assert_ne!(code_refs_close_shown(w.app), 0);
        assert!(code_refs_search_page(w.app).is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 4);
        // Workspaces: set aside, back, dropped
        (*w.app).num_workspaces = 2;
        (*w.app).current_ws = 0;
        let ws0 = &mut (&mut (*w.app).workspaces)[0] as *mut _;
        code_refs_workspace_hidden(w.app, ws0);
        assert!(code_refs_page(w.app).is_null());
        assert!((*ws0).refs_page == refs);
        code_refs_workspace_shown(w.app, ws0);
        assert!(code_refs_page(w.app) == refs);
        assert_eq!(g::gtk_notebook_page_num(nb, refs), 2);
        // The tab label's menu closes it
        log_clear();
        code_refs_close(w.app, 0);
        assert!(code_refs_page(w.app).is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);
        code_refs_open(w.app, 0);
        code_refs_workspace_removed(w.app, ws0);
        assert!(code_refs_page(w.app).is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);
    }
    world_free(w);
}
