//! editor_session: the capture of the shown workspace (the preview
//! notebook's editor tabs, browser, Canvas, Jupyter and terminal pages,
//! unsaved buffers left out, each file once, the current page and the view
//! last focused; the dedicated panel's splits and their share from the
//! allocation) and of a workspace set aside (its tabs of the preview
//! notebook, its set-aside pages and terminals, its panel with the share
//! kept on the GtkPaned or one half); NULL for nothing or a bad workspace;
//! the restore of both trees (files missing or not editable skipped,
//! browser tabs only with WebKit: built with it, the engine is the
//! stand-in module of the web_engine tests, tests/fake-webkit/ok of the
//! build folder; Canvas notes, the page hook, a second view in another
//! notebook, a Jupyter page moved, the panel's first notebook made,
//! current pages of each kind, the view last focused) and of older
//! sessions (the files only), the views restored watched. The editor's
//! open hook makes plain tabs over plain widgets; the terminals are real
//! (a terminal available, $SHELL a quiet program: terminals set aside with
//! a workspace, terminals restored); the editor notebooks,
//! editor_view_watch_scroll() and canvas_view are the real ones (a Canvas
//! page captured is a label carrying a CanvasPage of its folder; a
//! restored one is a real page).

use crate::support::app::gstr;
use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, set_contents, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::{GtkNotebook, GtkWidget};
use lookin::canvas::canvas_page_private::{CanvasPage, CANVAS_PAGE_KEY};
use lookin::canvas::canvas_view::canvas_view_page_dir;
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor::{editor_find_tab, editor_set_open_hook};
use lookin::editor::editor_notebooks::{editor_get_all_notebooks, editor_page_file, editor_page_set_file};
use lookin::editor::editor_session::{editor_session_capture, editor_session_restore, editor_session_set_page_hook};
use lookin::preview::browser::{browser_open_in, browser_page_uri};
#[cfg(have_vte)]
use lookin::terminal::terminal::{terminal_workspace_hidden, terminal_workspace_init};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "editor_session",
    display: true,
    cases: &[
        ("capture_shown", capture_shown),
        ("capture_hidden", capture_hidden),
        ("restore_preview", restore_preview),
        ("restore_panel", restore_panel),
        ("restore_currents", restore_currents),
        ("restore_old", restore_old),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

#[cfg(have_vte)]
extern "C" {
    fn vte_terminal_new() -> *mut GtkWidget;
    fn vte_terminal_get_type() -> glib::ffi::GType;
}

/// Browser tabs (built with WebKit): the parts of the expected texts that
/// name them
fn web(x: &str) -> &str {
    if cfg!(have_webkit) {
        x
    } else {
        ""
    }
}

const T: &str = if cfg!(have_vte) { ",t" } else { "" };

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    static TMP: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
    static TABS: RefCell<Vec<*mut EditorTab>> = const { RefCell::new(Vec::new()) }; // made by a case
}

const NAMES: [&str; 6] = ["a.c", "b.md", "c.txt", "d.bin", "e.ipynb", "f.mp4"];

fn init() {
    setenv("LANGUAGE", "C");
    setenv("SHELL", "/bin/cat"); // the terminals restored: a quiet program, not a login shell
    #[cfg(have_webkit)]
    setenv("LOOKINFILES_MODULEDIR", concat!(env!("LOOKIN_C_LIB_DIR"), "/tests/fake-webkit/ok"));
    // SAFETY: the open hook of the suite
    unsafe { editor_set_open_hook(Some(on_open)) };
    let tmp = tmp_dir("editor_session-XXXXXX");
    let root = tmp.join("files");
    std::fs::create_dir_all(&root).expect("the files folder");
    TMP.with(|t| *t.borrow_mut() = tmp);
    ROOT.with(|r| *r.borrow_mut() = root.to_string_lossy().into_owned());
    for n in NAMES {
        set_contents(file_of(n), "x\n");
    }
    std::fs::create_dir_all(file_of("g.canvas")).expect("the note folder");
}

fn fini() {
    for n in NAMES {
        let _ = std::fs::remove_file(file_of(n));
    }
    // (what the real Canvas page saved)
    let canvas = file_of("g.canvas");
    let _ = std::fs::remove_file(PathBuf::from(&canvas).join("page.xml"));
    let _ = std::fs::remove_dir(&canvas);
    let _ = std::fs::remove_dir(ROOT.with(|r| r.borrow().clone()));
    let _ = std::fs::remove_dir(TMP.with(|t| t.borrow().clone()));
}

fn calls_push(s: &str) {
    CALLS.with(|c| c.borrow_mut().push_str(s));
}

fn calls() -> String {
    CALLS.with(|c| c.borrow().clone())
}

fn calls_clear() {
    CALLS.with(|c| c.borrow_mut().clear());
}

fn rel(path: Option<&str>) -> String {
    let Some(path) = path else { return "(null)".to_string() };
    let root = ROOT.with(|r| r.borrow().clone());
    match path.strip_prefix(&root) {
        Some(rest) => format!("$D{rest}"),
        None => path.to_string(),
    }
}

fn log_path(what: &str, path: Option<&str>) {
    calls_push(&format!("[{what} {}]", rel(path)));
}

fn file_of(name: &str) -> String {
    ROOT.with(|r| PathBuf::from(&*r.borrow()).join(name).to_string_lossy().into_owned())
}

unsafe extern "C" fn page_free(data: *mut c_void) {
    let p = data as *mut CanvasPage;
    glib::ffi::g_free((*p).dir.cast());
    glib::ffi::g_free(p.cast());
}

/// A page with key set to value; "dir": a Canvas page of that note for
/// canvas_view_page_dir() (only its folder set)
fn page_new(key: Option<&str>, value: &str) -> *mut GtkWidget {
    let v = cstr(value);
    // SAFETY: GTK started; a zeroed CanvasPage (pointers) owned by the page
    unsafe {
        let page = g::gtk_label_new(v.as_ptr());
        match key {
            Some("dir") => {
                let p = glib::ffi::g_malloc0(std::mem::size_of::<CanvasPage>()) as *mut CanvasPage;
                (*p).dir = gstr(value);
                glib::gobject_ffi::g_object_set_data_full(page.cast(), CANVAS_PAGE_KEY.as_ptr(), p.cast(),
                                                          Some(page_free));
            }
            Some("file") => editor_page_set_file(page, v.as_ptr()),
            Some(k) => {
                let k = cstr(k);
                glib::gobject_ffi::g_object_set_data_full(page.cast(), k.as_ptr(), gstr(value).cast(),
                                                          Some(glib::ffi::g_free));
            }
            None => {}
        }
        page
    }
}

#[cfg(have_gsv)]
extern "C" {
    fn gtk_source_buffer_new(table: *mut c_void) -> *mut g::GtkTextBuffer;
}

fn tab_new(app: *mut AppData, path: Option<&str>, nb: *mut GtkWidget) -> *mut EditorTab {
    // SAFETY: a zeroed EditorTab (valid zeroed), its widgets made
    unsafe {
        let t = glib::ffi::g_malloc0(std::mem::size_of::<EditorTab>()) as *mut EditorTab;
        (*t).app = app;
        (*t).path = path.map_or(null_mut(), gstr);
        (*t).name = match path {
            Some(p) => glib::ffi::g_path_get_basename(cstr(p).as_ptr()),
            None => gstr("*scratch*"),
        };
        (*t).container = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        #[cfg(have_gsv)]
        {
            (*t).buffer = gtk_source_buffer_new(null_mut()); // a second view shares it
        }
        #[cfg(not(have_gsv))]
        {
            (*t).buffer = g::gtk_text_buffer_new(null_mut());
        }
        (*t).view = g::gtk_text_view_new_with_buffer((*t).buffer);
        g::gtk_box_append((*t).container.cast(), (*t).view);
        (*t).tab_label = g::gtk_label_new((*t).name);
        (*t).nb = nb;
        if !nb.is_null() {
            g::gtk_notebook_append_page(nb.cast(), (*t).container, (*t).tab_label);
        }
        TABS.with(|v| v.borrow_mut().push(t));
        t
    }
}

fn append_editor(app: *mut AppData, t: *mut EditorTab) {
    // SAFETY: an app
    unsafe { (*app).editors = glib::ffi::g_list_append((*app).editors.cast(), t.cast()).cast() };
}

/// A tab of file name (in the test folder) in nb, in app->editors
fn open_tab(app: *mut AppData, name: &str, nb: *mut GtkWidget) -> *mut EditorTab {
    let f = if name.starts_with('/') || !name.contains('/') { file_of(name) } else { name.to_string() };
    let t = tab_new(app, Some(&f), nb);
    append_editor(app, t);
    t
}

// ---------------------------------------------------------------------------
// Fakes

/// The editor's open hook (the real editor_open_file() of a file without a
/// tab): a tab made by hand; a .bin file is not editable, a .ipynb file
/// opens as a page of its own
unsafe extern "C" fn on_open(app: *mut AppData, name: *const c_char, full: *const c_char, dedicated: c_int) -> c_int {
    assert_eq!(dedicated, 0);
    let full_s = borrowed(full).unwrap_or("").to_string();
    log_path("open", Some(&full_s));
    calls_push(&format!("[name {}]", borrowed(name).unwrap_or("(null)")));
    if full_s.ends_with(".bin") {
        return 1;
    }
    if full_s.ends_with(".ipynb") {
        g::gtk_notebook_append_page((*app).notebook.cast(), page_new(Some("file"), &full_s),
                                    g::gtk_label_new(c"tab".as_ptr()));
        return 1;
    }
    append_editor(app, tab_new(app, Some(&full_s), (*app).notebook));
    1
}

/// ScrollWatch of editor_view.rs (the data "editor-scroll-watch" of a view
/// editor_view_watch_scroll() watches)
#[repr(C)]
struct ScrollWatch {
    frames: u32,
    follow_cursor: c_int,
}

/// The tabs whose view is watched, with follow_cursor, in the order made
fn watched() -> String {
    let mut s = String::new();
    TABS.with(|v| {
        for &t in v.borrow().iter() {
            // SAFETY: a tab of the case, its view
            unsafe {
                let w: *mut ScrollWatch = if (*t).view.is_null() {
                    null_mut()
                } else {
                    glib::gobject_ffi::g_object_get_data((*t).view.cast(), c"editor-scroll-watch".as_ptr()).cast()
                };
                if !w.is_null() {
                    s.push_str(&format!("{}{}:{}", if s.is_empty() { "" } else { " " },
                                        borrowed((*t).name).unwrap_or(""), (*w).follow_cursor));
                }
            }
        }
    });
    s
}

fn assert_watched(expected: &str) {
    assert_eq!(watched(), expected);
}

/// A browser tab on uri out of any notebook (a ref), NULL without WebKit
fn web_page(app: *mut AppData, uri: &str) -> *mut GtkWidget {
    let u = cstr(uri);
    // SAFETY: GTK started, an app
    unsafe {
        let nb = glib::gobject_ffi::g_object_ref_sink(g::gtk_notebook_new().cast()) as *mut GtkWidget;
        let page = browser_open_in(app, u.as_ptr(), nb.cast());
        if !page.is_null() {
            glib::gobject_ffi::g_object_ref(page.cast());
            g::gtk_notebook_remove_page(nb.cast(), 0);
        }
        glib::gobject_ffi::g_object_unref(nb.cast());
        page
    }
}

/// Takes .mp4 files
unsafe extern "C" fn video_hook(_app: *mut AppData, path: *const c_char, nb: *mut GtkNotebook) -> *mut GtkWidget {
    let p = borrowed(path).unwrap_or("").to_string();
    log_path("hook", Some(&p));
    if !p.ends_with(".mp4") {
        return null_mut();
    }
    let page = page_new(Some("file"), &p);
    g::gtk_notebook_append_page(nb, page, g::gtk_label_new(c"tab".as_ptr()));
    page
}

// ---------------------------------------------------------------------------
// Worlds

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
}

fn world_new(panel: bool) -> World {
    // SAFETY: a zeroed AppData (valid zeroed), GTK started
    unsafe {
        let app = glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        (*app).num_workspaces = 1;
        (*app).notebook = g::gtk_notebook_new();
        g::gtk_widget_set_hexpand((*app).notebook, 1);
        g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_label_new(c"preview".as_ptr()), null_mut());
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(bx.cast(), (*app).notebook);
        if panel {
            (*app).editor_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
            g::gtk_widget_set_hexpand((*app).editor_box, 1);
            g::gtk_widget_set_size_request((*app).editor_box, 400, 300);
            g::gtk_box_append(bx.cast(), (*app).editor_box);
        }
        let win = window(bx);
        TABS.with(|v| v.borrow_mut().clear());
        calls_clear();
        World { app, win }
    }
}

fn world_clear(w: &World) {
    // SAFETY: a world of world_new(), its tabs
    unsafe {
        g::gtk_window_destroy(w.win.cast());
        for i in 1..(*w.app).num_workspaces as usize {
            let ws = &mut (&mut (*w.app).workspaces)[i];
            glib::ffi::g_list_free(ws.editors.cast());
            if !ws.editor_panel.is_null() {
                glib::gobject_ffi::g_object_unref(ws.editor_panel.cast());
                ws.editor_panel = null_mut();
            }
            for a in [ws.canvas_pages, ws.browser_pages, ws.video_pages, ws.ipynb_pages] {
                if !a.is_null() {
                    glib::ffi::g_ptr_array_unref(a.cast());
                }
            }
        }
        glib::ffi::g_list_free((*w.app).editors.cast());
        app_events_free(w.app);
        glib::ffi::g_free(w.app.cast());
        TABS.with(|v| {
            for t in v.borrow_mut().drain(..) {
                glib::ffi::g_free((*t).path.cast());
                glib::ffi::g_free((*t).name.cast());
                glib::ffi::g_free(t.cast());
            }
        });
    }
}

fn wait_ms(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        iterate(false);
    }
}

/// The pages of nb: "tab:<file>" (an editor tab of app, "!" when last
/// focused), "web:", "canvas:", "file:", "term", or the label; "*" marks
/// the current page
fn is_terminal(p: *mut GtkWidget) -> bool {
    #[cfg(have_vte)]
    // SAFETY: a widget
    return unsafe { glib::gobject_ffi::g_type_check_instance_is_a(p.cast(), vte_terminal_get_type()) != 0 };
    #[cfg(not(have_vte))]
    {
        let _ = p;
        false
    }
}

fn pages(app: *mut AppData, nb: *mut GtkWidget) -> String {
    let mut s = String::from("[");
    // SAFETY: a notebook and its pages, the app's tabs
    unsafe {
        for i in 0..g::gtk_notebook_get_n_pages(nb.cast()) {
            let p = g::gtk_notebook_get_nth_page(nb.cast(), i);
            if i > 0 {
                s.push(',');
            }
            if is_terminal(p) {
                s.push_str("term");
            } else if let Some(v) = borrowed(browser_page_uri(p)) {
                s.push_str(&format!("web:{v}"));
            } else if let Some(v) = borrowed(canvas_view_page_dir(p)) {
                s.push_str(&format!("canvas:{}", rel(Some(v))));
            } else if let Some(v) = borrowed(editor_page_file(p)) {
                s.push_str(&format!("file:{}", rel(Some(v))));
            } else {
                let mut found = false;
                let mut l = (*app).editors as *mut glib::ffi::GList;
                while !l.is_null() && !found {
                    let t = (*l).data as *mut EditorTab;
                    l = (*l).next;
                    if (*t).container != p {
                        continue;
                    }
                    assert!((*t).nb == nb);
                    s.push_str(&format!("tab:{}{}", rel(borrowed((*t).path)),
                                        if t == (*app).last_focused_editor { "!" } else { "" }));
                    found = true;
                }
                if !found {
                    s.push_str(borrowed(g::gtk_label_get_text(p.cast())).unwrap_or(""));
                }
            }
            if i == g::gtk_notebook_get_current_page(nb.cast()) {
                s.push('*');
            }
        }
    }
    s.push(']');
    s
}

fn assert_pages(app: *mut AppData, nb: *mut GtkWidget, expected: &str) {
    assert_eq!(pages(app, nb), expected);
}

/// The notebooks of the editor panel
fn n_notebooks(app: *mut AppData) -> u32 {
    // SAFETY: an app; the array returned is ours
    unsafe {
        let nbs = editor_get_all_notebooks(app);
        let items = lookin::glib::ptr_array_items::<GtkWidget>(nbs.cast());
        let n = items.len() as u32;
        for &nb in items {
            assert_eq!(borrowed(g::gtk_widget_get_name(nb)), Some("editor-notebook"));
        }
        glib::ffi::g_ptr_array_unref(nbs.cast());
        n
    }
}

fn files_text(files: *mut glib::ffi::GPtrArray) -> String {
    let mut s = String::new();
    // SAFETY: an array of strings
    unsafe {
        for i in 0..(*files).len as usize {
            let f = *(*files).pdata.add(i) as *const c_char;
            s.push_str(&format!("{}{}", if i > 0 { " " } else { "" }, rel(borrowed(f))));
        }
    }
    s
}

fn new_list() -> *mut glib::ffi::GPtrArray {
    // SAFETY: an array of g_malloc'd strings
    unsafe { glib::ffi::g_ptr_array_new_with_free_func(Some(glib::ffi::g_free)) }
}

/// editor_session_capture() into list: the two trees (owned)
fn capture_into(app: *mut AppData, ws: c_int, list: *mut glib::ffi::GPtrArray) -> (Option<String>, Option<String>) {
    let unset = cstr("unset");
    let mut p = unset.as_ptr() as *mut c_char;
    let mut e = unset.as_ptr() as *mut c_char;
    // SAFETY: NULL or an app, an array of strings; the trees given back are
    // g_malloc'd or NULL
    unsafe {
        editor_session_capture(app, ws, list.cast(), &mut p, &mut e);
        assert!(p != unset.as_ptr() as *mut c_char && e != unset.as_ptr() as *mut c_char);
        (crate::support::owned(p), crate::support::owned(e))
    }
}

fn capture(app: *mut AppData, ws: c_int, files: &str, preview: Option<&str>, editor: Option<&str>) {
    let list = new_list();
    let (p, e) = capture_into(app, ws, list);
    assert_eq!(files_text(list), files);
    assert_eq!(p.as_deref(), preview);
    assert_eq!(e.as_deref(), editor);
    // SAFETY: the array made here
    unsafe { glib::ffi::g_ptr_array_unref(list) };
}

fn frac_text(frac: f64) -> String {
    format!("{frac:.3}")
}

fn append(nb: *mut GtkWidget, page: *mut GtkWidget) {
    // SAFETY: a notebook and a page
    unsafe { g::gtk_notebook_append_page(nb.cast(), page, null_mut()) };
}

fn set_current(nb: *mut GtkWidget, n: c_int) {
    // SAFETY: a notebook
    unsafe { g::gtk_notebook_set_current_page(nb.cast(), n) };
}

fn terminal_or_label() -> *mut GtkWidget {
    #[cfg(have_vte)]
    // SAFETY: GTK started
    return unsafe { vte_terminal_new() };
    #[cfg(not(have_vte))]
    // SAFETY: GTK started
    unsafe {
        g::gtk_label_new(c"no terminal".as_ptr())
    }
}

// ---------------------------------------------------------------------------
// Capture

fn capture_shown() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        let pnb = (*app).notebook;
        open_tab(app, "a.c", pnb);
        let web = web_page(app, "https://example.org/x");
        if !web.is_null() {
            append(pnb, web);
            glib::gobject_ffi::g_object_unref(web.cast());
        }
        let canvas = file_of("g.canvas");
        let ipynb = file_of("e.ipynb");
        append(pnb, page_new(Some("dir"), &canvas));
        append(pnb, page_new(Some("file"), &ipynb));
        append(pnb, terminal_or_label());
        let relative = open_tab(app, "x", pnb); // not saved: a relative path
        glib::ffi::g_free((*relative).path.cast());
        (*relative).path = gstr("relative.c");
        let scratch = open_tab(app, "x", pnb);
        glib::ffi::g_free((*scratch).path.cast());
        (*scratch).path = null_mut(); // an in-memory buffer
        open_tab(app, "b.md", pnb);
        set_current(pnb, 8);

        // The panel: a.c again and c.txt beside c.txt
        let paned = g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL);
        let nb1 = g::gtk_notebook_new();
        let nb2 = g::gtk_notebook_new();
        g::gtk_paned_set_start_child(paned.cast(), nb1);
        g::gtk_paned_set_end_child(paned.cast(), nb2);
        g::gtk_box_append((*app).editor_box.cast(), paned);
        open_tab(app, "a.c", nb1);
        open_tab(app, "c.txt", nb1);
        set_current(nb1, 0);
        (*app).last_focused_editor = open_tab(app, "c.txt", nb2);
        g::gtk_paned_set_position(paned.cast(), 150);
        wait_ms(100);
        assert!(g::gtk_widget_get_width(paned) > 40);
        let frac = frac_text(150.0 / g::gtk_widget_get_width(paned) as f64);
        let preview = if cfg!(have_vte) { "[0,1,2,3,t,4*]" } else { "[0,1,2,3,4*]" };
        let editor = format!("H:{frac}([0*,5],[5*!])");
        capture(app, 0, "$D/a.c https://example.org/x $D/g.canvas $D/e.ipynb $D/b.md $D/c.txt", Some(preview),
                Some(&editor));

        // The preview page current: no current tab; files already there kept
        set_current(pnb, 0);
        set_current(nb1, 1);
        let list = new_list();
        glib::ffi::g_ptr_array_add(list, gstr(&file_of("b.md")).cast());
        let (p, e) = capture_into(app, 0, list);
        assert_eq!(files_text(list), "$D/b.md $D/a.c https://example.org/x $D/g.canvas $D/e.ipynb $D/c.txt");
        if cfg!(have_vte) {
            assert_eq!(p.as_deref(), Some("[1,2,3,4,t,0]"));
        } else {
            assert_eq!(p.as_deref(), Some("[1,2,3,4,0]"));
        }
        assert!(e.as_deref().expect("a panel tree").ends_with("([1,5*],[5*!])"));
        glib::ffi::g_ptr_array_unref(list);

        // A small split: its saved share, or one half
        g::gtk_widget_set_size_request((*app).editor_box, -1, -1);
        g::gtk_widget_set_visible((*app).editor_box, 0);
        wait_ms(50);
        let vpaned = g::gtk_paned_new(g::GTK_ORIENTATION_VERTICAL);
        glib::gobject_ffi::g_object_ref(paned.cast());
        g::gtk_box_remove((*app).editor_box.cast(), paned);
        g::gtk_paned_set_start_child(vpaned.cast(), paned);
        glib::gobject_ffi::g_object_unref(paned.cast());
        let nb3 = g::gtk_notebook_new();
        g::gtk_paned_set_end_child(vpaned.cast(), nb3);
        open_tab(app, "b.md", nb3);
        g::gtk_box_append((*app).editor_box.cast(), vpaned);
        let saved = glib::ffi::g_malloc(std::mem::size_of::<f64>()) as *mut f64;
        *saved = 0.25;
        glib::gobject_ffi::g_object_set_data_full(vpaned.cast(), c"term-paned-frac".as_ptr(), saved.cast(),
                                                  Some(glib::ffi::g_free));
        let list = new_list();
        let (_p, e) = capture_into(app, 0, list);
        assert_eq!(e.as_deref(), Some("V:0.250(H:0.500([0,5*],[5*!]),[4*])"));
        glib::ffi::g_ptr_array_unref(list);

        // No panel box: no panel tree
        let bx = (*app).editor_box;
        (*app).editor_box = null_mut();
        if cfg!(have_webkit) {
            capture(app, 0, "$D/a.c https://example.org/x $D/g.canvas $D/e.ipynb $D/b.md",
                    Some(&format!("[0,1,2,3{T},4]")), None);
            // A browser tab current
            set_current(pnb, 2);
            capture(app, 0, "$D/a.c https://example.org/x $D/g.canvas $D/e.ipynb $D/b.md",
                    Some(&format!("[0,1*,2,3{T},4]")), None);
        } else {
            capture(app, 0, "$D/a.c $D/g.canvas $D/e.ipynb $D/b.md", Some(&format!("[0,1,2{T},3]")), None);
            // A Canvas page current
            set_current(pnb, 2);
            capture(app, 0, "$D/a.c $D/g.canvas $D/e.ipynb $D/b.md", Some(&format!("[0,1*,2{T},3]")), None);
        }
        (*app).editor_box = bx;
    }
    world_clear(&w);
}

fn page_array() -> *mut glib::ffi::GPtrArray {
    // SAFETY: an array of object references
    unsafe {
        glib::ffi::g_ptr_array_new_with_free_func(Some(std::mem::transmute::<unsafe extern "C" fn(*mut glib::gobject_ffi::GObject), unsafe extern "C" fn(glib::ffi::gpointer)>(glib::gobject_ffi::g_object_unref)))
    }
}

fn add_ref(a: *mut glib::ffi::GPtrArray, page: *mut GtkWidget) {
    // SAFETY: an array of object references, a page sunk into it
    unsafe { glib::ffi::g_ptr_array_add(a, glib::gobject_ffi::g_object_ref_sink(page.cast()).cast()) };
}

fn capture_hidden() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        open_tab(app, "a.c", (*app).notebook); // of the shown workspace
        (*app).num_workspaces = 3;
        (*app).current_ws = 0;
        let ws = &mut (&mut (*app).workspaces)[1] as *mut lookin::core::app_types::VirtualLayout;
        let x = tab_new(app, None, (*app).notebook);
        glib::ffi::g_free((*x).path.cast());
        (*x).path = gstr(&file_of("x.c"));
        (*ws).editors = glib::ffi::g_list_append((*ws).editors.cast(), x.cast()).cast();
        (*ws).editors =
            glib::ffi::g_list_append((*ws).editors.cast(), tab_new(app, None, (*app).notebook).cast()).cast(); // in memory
        (*ws).editors = glib::ffi::g_list_append((*ws).editors.cast(), null_mut()).cast();
        let canvas = file_of("g.canvas");
        let mp4 = file_of("f.mp4");
        let ipynb = file_of("e.ipynb");
        (*ws).canvas_pages = page_array();
        add_ref((*ws).canvas_pages, page_new(Some("dir"), &canvas));
        (*ws).browser_pages = page_array();
        let web = web_page(app, "https://example.org/y");
        if !web.is_null() {
            glib::ffi::g_ptr_array_add((*ws).browser_pages.cast(), web.cast());
        }
        (*ws).video_pages = page_array();
        add_ref((*ws).video_pages, page_new(Some("file"), &mp4));
        (*ws).ipynb_pages = page_array();
        add_ref((*ws).ipynb_pages, page_new(Some("file"), &ipynb));
        #[cfg(have_vte)]
        {
            // Two terminal tabs set aside with it (the real terminal_workspace_hidden())
            terminal_workspace_init(app, ws);
            for _ in 0..2 {
                g::gtk_notebook_append_page((*app).notebook.cast(), vte_terminal_new(), g::gtk_label_new(c"t".as_ptr()));
            }
            terminal_workspace_hidden(app, ws);
        }
        // Its panel, set aside (not allocated): the share kept, or one half
        let v = g::gtk_paned_new(g::GTK_ORIENTATION_VERTICAL);
        let h = g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL);
        let nb1 = g::gtk_notebook_new();
        let nb2 = g::gtk_notebook_new();
        let nb3 = g::gtk_notebook_new();
        g::gtk_paned_set_start_child(v.cast(), nb1);
        g::gtk_paned_set_end_child(v.cast(), h);
        g::gtk_paned_set_start_child(h.cast(), nb2);
        g::gtk_paned_set_end_child(h.cast(), nb3);
        let saved = glib::ffi::g_malloc(std::mem::size_of::<f64>()) as *mut f64;
        *saved = 0.25;
        glib::gobject_ffi::g_object_set_data_full(v.cast(), c"term-paned-frac".as_ptr(), saved.cast(),
                                                  Some(glib::ffi::g_free));
        (*ws).editor_panel = glib::gobject_ffi::g_object_ref_sink(v.cast()).cast();
        let y = tab_new(app, None, nb1);
        (*y).path = gstr(&file_of("y.c"));
        (*ws).editors = glib::ffi::g_list_append((*ws).editors.cast(), y.cast()).cast();
        let z = tab_new(app, None, nb2);
        (*z).path = gstr(&file_of("z.md"));
        (*ws).editors = glib::ffi::g_list_append((*ws).editors.cast(), z.cast()).cast();
        append(nb3, page_new(Some("file"), &ipynb));
        (*app).last_focused_editor = y; // of the shown workspace: not marked
        if cfg!(have_webkit) {
            capture(app, 1, "$D/x.c $D/g.canvas https://example.org/y $D/f.mp4 $D/e.ipynb $D/y.c $D/z.md",
                    Some(&format!("[0,1,2,3,4{T}{T}]")), Some("V:0.250([5*],H:0.500([6*],[4*]))"));
        } else {
            capture(app, 1, "$D/x.c $D/g.canvas $D/f.mp4 $D/e.ipynb $D/y.c $D/z.md",
                    Some(&format!("[0,1,2,3{T}{T}]")), Some("V:0.250([4*],H:0.500([5*],[3*]))"));
        }

        // A workspace with nothing
        capture(app, 2, "", None, None);
        // Outside the workspaces, or no app
        capture(app, -1, "", None, None);
        capture(app, 3, "", None, None);
        (*app).num_workspaces = 1; // the one set aside now past the end
        capture(app, 1, "", None, None);
        (*app).num_workspaces = 3;
        capture(null_mut(), 0, "", None, None);
        // The shown one with nothing but the preview, no preview notebook
        let editors = (*app).editors;
        (*app).editors = null_mut();
        g::gtk_notebook_remove_page((*app).notebook.cast(), 1);
        capture(app, 0, "", None, None);
        let nb = (*app).notebook;
        (*app).notebook = null_mut();
        capture(app, 0, "", None, None);
        (*app).notebook = nb;
        (*app).editors = editors;
    }
    world_clear(&w);
}

// ---------------------------------------------------------------------------
// Restore

/// The files of a session (owned C strings), NULL-terminated
struct Files(Vec<*mut c_char>);

impl Files {
    fn as_ptr(&self) -> *const *const c_char {
        self.0.as_ptr() as *const *const c_char
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        for &p in &self.0 {
            // SAFETY: g_malloc'd strings or NULL
            unsafe { glib::ffi::g_free(p.cast()) };
        }
    }
}

fn session_files() -> Files {
    let names: [Option<&str>; 10] =
        [Some("a.c"), Some("b.md"), Some("c.txt"), Some("missing.c"), None, None, Some("g.canvas"), Some("f.mp4"),
         Some("e.ipynb"), Some("d.bin")];
    let mut f: Vec<*mut c_char> = names.iter().map(|n| n.map_or(null_mut(), |n| gstr(&file_of(n)))).collect();
    f[4] = gstr("https://example.org/ok");
    f[5] = gstr("https://example.org/fail");
    f.push(null_mut());
    Files(f)
}

fn restore(app: *mut AppData, files: Option<&Files>, preview: Option<&str>, editor: Option<&str>) {
    let p = preview.map(cstr);
    let e = editor.map(cstr);
    // SAFETY: NULL or an app, NULL or a NULL-terminated array of strings
    unsafe {
        editor_session_restore(app, files.map_or(std::ptr::null(), |f| f.as_ptr()),
                               p.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
                               e.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()));
    }
}

fn restore_preview() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        g::gtk_widget_set_visible((*app).editor_box, 0); // the editor panel, empty
        let files = session_files();
        // No panel box: its tree is left
        let bx = (*app).editor_box;
        (*app).editor_box = null_mut();
        restore(app, Some(&files), None, Some("[2]"));
        assert_eq!(calls(), "");
        (*app).editor_box = bx;
        editor_session_set_page_hook(Some(video_hook));
        restore(app, Some(&files), Some("[0,4,5,6,7,8,9,3,t,40,o,1*!]"), None);
        wait_ms(30);
        // a.c and b.md opened in place; the panel stays hidden
        assert_pages(app, (*app).notebook,
                     &format!("[preview,tab:$D/a.c,{}canvas:$D/g.canvas,file:$D/f.mp4,file:$D/e.ipynb,term,tab:$D/b.md!*]",
                              web("web:https://example.org/ok,web:https://example.org/fail,")));
        assert_eq!(borrowed((*(*app).last_focused_editor).name), Some("b.md"));
        assert_eq!(g::gtk_widget_get_visible((*app).editor_box), 0);
        assert!(g::gtk_widget_get_first_child((*app).editor_box).is_null());
        // The Canvas page is the real one, titled from its folder (the editor
        // panel hidden: editor_add_page_like_file() puts it in the preview)
        let canvas_at = if cfg!(have_webkit) { 4 } else { 2 };
        let cp = glib::gobject_ffi::g_object_get_data(
            g::gtk_notebook_get_nth_page((*app).notebook.cast(), canvas_at).cast(), CANVAS_PAGE_KEY.as_ptr())
            as *mut CanvasPage;
        assert!(!cp.is_null());
        assert_eq!(borrowed(g::gtk_label_get_text((*cp).title.cast())), Some("g"));
        assert_eq!(calls(),
                   "[hook $D/a.c][open $D/a.c][name a.c]\
                    [hook $D/f.mp4]\
                    [hook $D/e.ipynb][open $D/e.ipynb][name e.ipynb]\
                    [hook $D/d.bin][open $D/d.bin][name d.bin]\
                    [hook $D/b.md][open $D/b.md][name b.md]");
        // The views restored put back on their cursor
        assert_watched("a.c:1 b.md:1");
        calls_clear();

        // Again: the files already open are found, not opened twice (a web
        // page is: a tab more); no current page: the preview in front
        editor_session_set_page_hook(None);
        restore(app, Some(&files), Some("[1,0,4]"), None);
        assert_eq!(g::gtk_notebook_get_current_page((*app).notebook.cast()), 0);
        assert_eq!(calls(), "");
        if cfg!(have_webkit) {
            assert_eq!(g::gtk_notebook_get_n_pages((*app).notebook.cast()), 10);
        } else {
            assert_eq!(g::gtk_notebook_get_n_pages((*app).notebook.cast()), 7);
        }

        // No app or no files: nothing
        restore(null_mut(), Some(&files), Some("[0]"), None);
        restore(app, None, Some("[0]"), None);
        assert_eq!(calls(), "");
    }
    world_clear(&w);
}

fn restore_panel() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        let files = session_files();
        editor_session_set_page_hook(Some(video_hook));
        restore(app, Some(&files), Some("[8,2*]"), Some("H:0.300([0!,2*,6],V:0.700([1,2,8,7*],[4,0]))"));
        wait_ms(30);
        // The panel's first notebook made, split twice
        assert_eq!(n_notebooks(app), 3);
        let h = g::gtk_widget_get_first_child((*app).editor_box);
        assert!(glib::gobject_ffi::g_type_check_instance_is_a(h.cast(), g::gtk_paned_get_type()) != 0);
        assert!((*app).editor_notebook == g::gtk_paned_get_start_child(h.cast()));
        let frac = glib::gobject_ffi::g_object_get_data(h.cast(), c"term-paned-frac".as_ptr()) as *mut f64;
        assert!(!frac.is_null());
        assert_eq!(*frac, 0.3);
        let v = g::gtk_paned_get_end_child(h.cast());
        assert!(g::gtk_orientable_get_orientation(v.cast()) == g::GTK_ORIENTATION_VERTICAL);
        let frac = glib::gobject_ffi::g_object_get_data(v.cast(), c"term-paned-frac".as_ptr()) as *mut f64;
        assert_eq!(*frac, 0.7);
        // a.c last focused; c.txt and a.c get second views (the real
        // editor_add_view(): the same buffer, their page made current); the
        // Jupyter page opened in the preview and moved to the panel, opened
        // again for the preview's own entry; the real Canvas page goes into
        // the panel's notebook, the target of editor_add_page_like_file()
        assert_pages(app, (*app).editor_notebook, "[tab:$D/a.c!,tab:$D/c.txt*,canvas:$D/g.canvas]");
        assert_pages(app, g::gtk_paned_get_start_child(v.cast()),
                     "[tab:$D/b.md,tab:$D/c.txt,file:$D/e.ipynb,file:$D/f.mp4*]");
        if cfg!(have_webkit) {
            assert_pages(app, g::gtk_paned_get_end_child(v.cast()), "[web:https://example.org/ok,tab:$D/a.c*]");
        } else {
            assert_pages(app, g::gtk_paned_get_end_child(v.cast()), "[tab:$D/a.c*]");
        }
        assert_pages(app, (*app).notebook, "[preview*,file:$D/e.ipynb]");
        let first_list = glib::ffi::g_list_first((*app).editors.cast());
        assert!((*app).last_focused_editor == (*first_list).data as *mut EditorTab);
        let mut l = (*app).editors as *mut glib::ffi::GList;
        while !l.is_null() {
            let t = (*l).data as *mut EditorTab;
            let first = editor_find_tab(app, (*t).path);
            assert!(!first.is_null());
            assert!((*t).buffer == (*first).buffer);
            l = (*l).next;
        }
        assert_eq!(calls(),
                   "[hook $D/a.c][open $D/a.c][name a.c]\
                    [hook $D/c.txt][open $D/c.txt][name c.txt]\
                    [hook $D/b.md][open $D/b.md][name b.md]\
                    [hook $D/c.txt]\
                    [hook $D/e.ipynb][open $D/e.ipynb][name e.ipynb]\
                    [hook $D/f.mp4]\
                    [hook $D/a.c]\
                    [hook $D/e.ipynb][open $D/e.ipynb][name e.ipynb]\
                    [hook $D/c.txt]");
        // The views moved to the panel; not the second views
        assert_watched("a.c:1 c.txt:1 b.md:1");
        calls_clear();
    }
    world_clear(&w);

    // A panel there: its first notebook used, a.c moved into it (the tab
    // moved last is the one last focused: the tree marks none)
    let w = world_new(true);
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        let files = session_files();
        restore(app, Some(&files), None, Some("[1]"));
        assert_pages(app, (*app).editor_notebook, "[tab:$D/b.md!*]");
        calls_clear();
        restore(app, Some(&files), None, Some("[9,0]"));
        assert_eq!(n_notebooks(app), 1);
        assert_eq!(calls(), "[hook $D/d.bin][open $D/d.bin][name d.bin][hook $D/a.c][open $D/a.c][name a.c]");
        assert_pages(app, (*app).editor_notebook, "[tab:$D/b.md,tab:$D/a.c!*]");
        assert_ne!(g::gtk_widget_get_visible((*app).editor_box), 0);
        editor_session_set_page_hook(None);
    }
    world_clear(&w);
}

/// The current page of the preview notebook: each kind of page
fn restore_current(preview: &str, expected: &str) {
    let w = world_new(false);
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        let files = session_files();
        append((*app).notebook, g::gtk_label_new(c"other".as_ptr()));
        set_current((*app).notebook, 1);
        restore(app, Some(&files), Some(preview), None);
        assert_pages(app, (*app).notebook, expected);
        calls_clear();
    }
    world_clear(&w);
}

fn restore_currents() {
    if no_display() {
        return;
    }
    // A Jupyter page (opened, then found as a page of its own)
    restore_current("[8*,0]", "[preview,other,file:$D/e.ipynb*,tab:$D/a.c]");
    // A browser tab
    if cfg!(have_webkit) {
        restore_current("[0,4*]", "[preview,other,tab:$D/a.c,web:https://example.org/ok*]");
    } else {
        restore_current("[0,4*]", "[preview,other*,tab:$D/a.c]"); // no browser tabs: the page in front kept
    }
    // A terminal
    if cfg!(have_vte) {
        restore_current("[0,t*]", "[preview,other,tab:$D/a.c,term*]");
    }
    // The current page not restored (not editable): the page in front kept
    restore_current("[9*,0]", "[preview,other*,tab:$D/a.c]");
}

fn restore_old() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let app = w.app;
    // SAFETY: the world's app and widgets
    unsafe {
        let files = session_files();
        // No trees (older session files, or text not understood): the
        // editable files opened in order, no panel
        restore(app, Some(&files), Some("garbage(("), Some(""));
        assert_eq!(calls(),
                   "[open $D/a.c][name a.c][open $D/b.md][name b.md][open $D/c.txt][name c.txt]\
                    [open $D/f.mp4][name f.mp4][open $D/e.ipynb][name e.ipynb][open $D/d.bin][name d.bin]");
        assert!(g::gtk_widget_get_first_child((*app).editor_box).is_null());
        assert!((*app).last_focused_editor.is_null());
    }
    world_clear(&w);
}
