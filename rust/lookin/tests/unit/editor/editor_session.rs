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
//! EditorTab::view_watch_scroll() and canvas_view are the real ones (a Canvas
//! page captured is a label carrying a CanvasPage of its folder; a
//! restored one is a real page).

use crate::support::app::{app_new, new_notebook, notebook};
use crate::support::display::no_display;
use crate::support::editor::{list_push, list_tabs, source_buffer};
use crate::support::gui::{first, window};
#[cfg(have_vte)]
use crate::support::vte_terminal::{is_terminal, terminal_new};
use crate::support::{iterate, set_contents, setenv, text, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{Label, Notebook, Orientation, Paned, TextView, Widget, Window};
use lookin::canvas::canvas_page_private::CanvasPage;
use lookin::canvas::canvas_view::canvas_view_page_dir_of;
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::{App, Tab};
use lookin::editor::editor::{editor_set_open_hook, editor_tab_of_path};
use lookin::editor::editor_notebooks::{page_file, page_set_file, panel_notebooks};
use lookin::editor::editor_session::{editor_session_capture, editor_session_restore, editor_session_set_page_hook};
use lookin::gtk_glue::{paned_frac_data, set_paned_frac_data};
use lookin::preview::browser::{browser_open_in, browser_page_uri};
#[cfg(have_vte)]
use lookin::terminal::terminal::{terminal_workspace_hidden, terminal_workspace_init};
use std::cell::RefCell;
use std::path::PathBuf;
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
    static TABS: RefCell<Vec<Tab>> = const { RefCell::new(Vec::new()) }; // made by a case
}

const NAMES: [&str; 6] = ["a.c", "b.md", "c.txt", "d.bin", "e.ipynb", "f.mp4"];

fn init() {
    setenv("LANGUAGE", "C");
    setenv("SHELL", "/bin/cat"); // the terminals restored: a quiet program, not a login shell
    #[cfg(have_webkit)]
    setenv("LOOKINFILES_MODULEDIR", concat!(env!("LOOKIN_C_LIB_DIR"), "/tests/fake-webkit/ok"));
    editor_set_open_hook(Some(on_open));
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

/// A page that is the note folder dir for canvas_view_page_dir_of() (only
/// its folder set)
fn canvas_page(dir: &str) -> Label {
    let page = Label::new(Some(dir));
    let p = CanvasPage::new(app_new());
    *p.dir.borrow_mut() = Some(PathBuf::from(dir));
    CanvasPage::set_on(&page, p);
    page
}

/// A page of its own on a file
fn file_page(path: &str) -> Label {
    let page = Label::new(Some(path));
    page_set_file(page.upcast_ref(), Some(path.as_bytes()));
    page
}

/// A tab of path in nb, in no list (None: a buffer in memory)
fn tab_new(app: App, path: Option<&str>, nb: &Notebook) -> Tab {
    let t = crate::support::editor::tab_new(app, path);
    let name = path.map_or("*scratch*", |p| p.rsplit('/').next().unwrap());
    t.name.set(Some(name.as_bytes()));
    let container = gtk4::Box::new(Orientation::Vertical, 0);
    t.container.set(Some(container.upcast_ref()));
    let buffer = source_buffer(); // a second view shares it
    t.buffer.set(Some(&buffer));
    let view = TextView::with_buffer(&buffer);
    t.view.set(Some(&view));
    container.append(&view);
    let label = Label::new(Some(name));
    t.tab_label.set(Some(label.upcast_ref()));
    t.nb.set(Some(nb));
    nb.append_page(&container, Some(&label));
    TABS.with(|v| v.borrow_mut().push(t.clone()));
    t
}

/// A tab of file name (in the test folder) in nb, in app.editors.tabs
fn open_tab(app: App, name: &str, nb: &Notebook) -> Tab {
    let f = if name.starts_with('/') || !name.contains('/') { file_of(name) } else { name.to_string() };
    let t = tab_new(app, Some(&f), nb);
    list_push(&app.editors.tabs, &t);
    t
}

// ---------------------------------------------------------------------------
// Fakes

fn on_open(app: App, name: Option<&[u8]>, full: &[u8], dedicated: bool) -> bool {
    assert!(!dedicated);
    let full = std::str::from_utf8(full).unwrap();
    log_path("open", Some(full));
    calls_push(&format!("[name {}]", name.map_or("(null)", |n| std::str::from_utf8(n).unwrap())));
    if full.ends_with(".bin") {
        return true;
    }
    if full.ends_with(".ipynb") {
        notebook(app).append_page(&file_page(full), Some(&Label::new(Some("tab"))));
        return true;
    }
    list_push(&app.editors.tabs, &tab_new(app, Some(full), &notebook(app)));
    true
}

/// The tabs whose view is watched (EditorTab::view_watch_scroll()), with
/// follow_cursor, in the order made
fn watched() -> String {
    let mut s = String::new();
    TABS.with(|v| {
        let tabs = v.borrow().clone();
        for t in tabs {
            if let Some(w) = t.view_scroll_watch() {
                let name = { text(&t.name) }.unwrap_or_default();
                s.push_str(&format!(
                    "{}{}:{}",
                    if s.is_empty() { "" } else { " " },
                    name,
                    w.follow_cursor.get() as i32
                ));
            }
        }
    });
    s
}

fn assert_watched(expected: &str) {
    assert_eq!(watched(), expected);
}

/// A browser tab on uri out of any notebook, None without WebKit
fn web_page(app: App, uri: &str) -> Option<Widget> {
    let nb = Notebook::new();
    let page = browser_open_in(app, uri.as_bytes(), &nb)?;
    nb.remove_page(Some(0));
    Some(page)
}

/// Takes .mp4 files
fn video_hook(_app: App, path: &[u8], nb: &Notebook) -> Option<Widget> {
    let p = String::from_utf8(path.to_vec()).unwrap();
    log_path("hook", Some(&p));
    if !p.ends_with(".mp4") {
        return None;
    }
    let page = file_page(&p).upcast::<Widget>();
    nb.append_page(&page, Some(&Label::new(Some("tab"))));
    Some(page)
}

// ---------------------------------------------------------------------------
// Worlds

struct World {
    app: App,
    win: Window,
}

fn world_new(panel: bool) -> World {
    let app = app_new();
    app.workspaces.count.set(1);
    let nb = new_notebook(app);
    nb.set_hexpand(true);
    append(&nb, &Label::new(Some("preview")));
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    bx.append(&nb);
    if panel {
        let editors = gtk4::Box::new(Orientation::Vertical, 0);
        app.editors.panel.set(Some(editors.upcast_ref()));
        editors.set_hexpand(true);
        editors.set_size_request(400, 300);
        bx.append(&editors);
    }
    let win = window(&bx);
    TABS.with(|v| v.borrow_mut().clear());
    calls_clear();
    World { app, win }
}

fn editor_box(app: App) -> gtk4::Box {
    app.editors.panel.get().and_downcast().expect("the editor panel")
}

fn world_clear(w: &World) {
    w.win.destroy();
    for i in 1..w.app.workspaces.count.get() as usize {
        let ws = &w.app.workspaces.layouts[i];
        ws.editors.borrow_mut().clear();
        ws.editor_panel.clear();
        for a in [&ws.canvas_pages, &ws.browser_pages, &ws.video_pages, &ws.ipynb_pages] {
            a.clear();
        }
    }
    w.app.editors.tabs.borrow_mut().clear();
    app_events_free(w.app);
    TABS.with(|v| {
        for t in v.borrow_mut().drain(..) {
            t.path.clear();
            t.name.clear();
            drop(t);
        }
    });
}

fn wait_ms(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        iterate(false);
    }
}

#[cfg(not(have_vte))]
fn is_terminal(_p: &Widget) -> bool {
    false
}

/// A page of nb: "tab:<file>" (an editor tab of app, "!" when last
/// focused), "web:", "canvas:", "file:", "term", or the label
fn page_text(app: App, nb: &Notebook, p: &Widget) -> String {
    if is_terminal(p) {
        return "term".to_string();
    }
    if let Some(v) = browser_page_uri(p) {
        return format!("web:{}", String::from_utf8(v).unwrap());
    }
    if let Some(v) = canvas_view_page_dir_of(p) {
        return format!("canvas:{}", rel(v.to_str()));
    }
    if let Some(v) = page_file(p) {
        return format!("file:{}", rel(std::str::from_utf8(&v).ok()));
    }
    if let Some(t) = list_tabs(&app.editors.tabs).iter().find(|t| t.container.get().as_ref() == Some(p)) {
        assert_eq!(t.nb.get().as_ref(), Some(nb.upcast_ref()));
        let focused = crate::support::editor::is_tab(app.editors.last_focused(), t);
        return format!("tab:{}{}", rel(text(&t.path).as_deref()), if focused { "!" } else { "" });
    }
    crate::support::gui::label_text(p)
}

/// The pages of nb; "*" marks the current page
fn pages(app: App, nb: &Notebook) -> String {
    let page = |i| {
        let current = if Some(i) == nb.current_page() { "*" } else { "" };
        page_text(app, nb, &nb.nth_page(Some(i)).unwrap()) + current
    };
    format!("[{}]", (0..nb.n_pages()).map(page).collect::<Vec<_>>().join(","))
}

#[track_caller]
fn assert_pages(app: App, nb: Option<Widget>, expected: &str) {
    assert_eq!(pages(app, &nb.and_downcast().expect("a notebook")), expected);
}

fn n_notebooks(app: App) -> usize {
    let nbs = panel_notebooks(app);
    assert!(nbs.iter().all(|nb| nb.widget_name() == "editor-notebook"));
    nbs.len()
}

fn files_text(files: &[Vec<u8>]) -> String {
    files.iter().map(|f| rel(std::str::from_utf8(f).ok()).to_string()).collect::<Vec<_>>().join(" ")
}

/// editor_session_capture() into list: the two trees
fn capture_into(app: App, ws: i32, list: &mut Vec<Vec<u8>>) -> (Option<String>, Option<String>) {
    let (p, e) = editor_session_capture(app, ws, list);
    let text = |t: Option<Vec<u8>>| t.map(|t| String::from_utf8(t).unwrap());
    (text(p), text(e))
}

fn capture(app: App, ws: i32, files: &str, preview: Option<&str>, editor: Option<&str>) {
    let mut list = Vec::new();
    let (p, e) = capture_into(app, ws, &mut list);
    assert_eq!(files_text(&list), files);
    assert_eq!(p.as_deref(), preview);
    assert_eq!(e.as_deref(), editor);
}

fn frac_text(frac: f64) -> String {
    format!("{frac:.3}")
}

fn append(nb: &Notebook, page: &impl IsA<Widget>) {
    nb.append_page(page, None::<&Label>);
}

fn set_current(nb: &Notebook, n: u32) {
    nb.set_current_page(Some(n));
}

fn terminal_or_label() -> Widget {
    #[cfg(have_vte)]
    return terminal_new();
    #[cfg(not(have_vte))]
    Label::new(Some("no terminal")).upcast()
}

/// A split with its two sides
fn paned(orientation: Orientation, start: &impl IsA<Widget>, end: &impl IsA<Widget>) -> Paned {
    let paned = Paned::new(orientation);
    paned.set_start_child(Some(start));
    paned.set_end_child(Some(end));
    paned
}

// ---------------------------------------------------------------------------
// Capture

fn capture_shown() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let app = w.app;
    let pnb = &notebook(app);
    open_tab(app, "a.c", pnb);
    if let Some(web) = web_page(app, "https://example.org/x") {
        append(pnb, &web);
    }
    let canvas = file_of("g.canvas");
    let ipynb = file_of("e.ipynb");
    append(pnb, &canvas_page(&canvas));
    append(pnb, &file_page(&ipynb));
    append(pnb, &terminal_or_label());
    let relative = open_tab(app, "x", pnb); // not saved: a relative path
    relative.path.set(Some(b"relative.c"));
    let scratch = open_tab(app, "x", pnb);
    scratch.path.clear(); // an in-memory buffer
    open_tab(app, "b.md", pnb);
    set_current(pnb, 8);

    // The panel: a.c again and c.txt beside c.txt
    let (nb1, nb2) = (&Notebook::new(), &Notebook::new());
    let split = paned(Orientation::Horizontal, nb1, nb2);
    editor_box(app).append(&split);
    open_tab(app, "a.c", nb1);
    open_tab(app, "c.txt", nb1);
    set_current(nb1, 0);
    app.set_last_focused(Some(&open_tab(app, "c.txt", nb2)));
    split.set_position(150);
    wait_ms(100);
    assert!(split.width() > 40);
    let frac = frac_text(150.0 / split.width() as f64);
    let preview = if cfg!(have_vte) { "[0,1,2,3,t,4*]" } else { "[0,1,2,3,4*]" };
    let editor = format!("H:{frac}([0*,5],[5*!])");
    capture(
        app,
        0,
        "$D/a.c https://example.org/x $D/g.canvas $D/e.ipynb $D/b.md $D/c.txt",
        Some(preview),
        Some(&editor),
    );

    // The preview page current: no current tab; files already there kept
    set_current(pnb, 0);
    set_current(nb1, 1);
    let mut list = vec![file_of("b.md").to_string().into_bytes()];
    let (p, e) = capture_into(app, 0, &mut list);
    assert_eq!(files_text(&list), "$D/b.md $D/a.c https://example.org/x $D/g.canvas $D/e.ipynb $D/c.txt");
    if cfg!(have_vte) {
        assert_eq!(p.as_deref(), Some("[1,2,3,4,t,0]"));
    } else {
        assert_eq!(p.as_deref(), Some("[1,2,3,4,0]"));
    }
    assert!(e.as_deref().expect("a panel tree").ends_with("([1,5*],[5*!])"));

    // A small split: its saved share, or one half
    editor_box(app).set_size_request(-1, -1);
    editor_box(app).set_visible(false);
    wait_ms(50);
    editor_box(app).remove(&split);
    let nb3 = &Notebook::new();
    let vsplit = paned(Orientation::Vertical, &split, nb3);
    open_tab(app, "b.md", nb3);
    editor_box(app).append(&vsplit);
    set_paned_frac_data(&vsplit, 0.25);
    let mut list = Vec::new();
    let (_p, e) = capture_into(app, 0, &mut list);
    assert_eq!(e.as_deref(), Some("V:0.250(H:0.500([0,5*],[5*!]),[4*])"));

    // No panel box: no panel tree
    let bx = editor_box(app);
    app.editors.panel.clear();
    if cfg!(have_webkit) {
        capture(
            app,
            0,
            "$D/a.c https://example.org/x $D/g.canvas $D/e.ipynb $D/b.md",
            Some(&format!("[0,1,2,3{T},4]")),
            None,
        );
        // A browser tab current
        set_current(pnb, 2);
        capture(
            app,
            0,
            "$D/a.c https://example.org/x $D/g.canvas $D/e.ipynb $D/b.md",
            Some(&format!("[0,1*,2,3{T},4]")),
            None,
        );
    } else {
        capture(app, 0, "$D/a.c $D/g.canvas $D/e.ipynb $D/b.md", Some(&format!("[0,1,2{T},3]")), None);
        // A Canvas page current
        set_current(pnb, 2);
        capture(app, 0, "$D/a.c $D/g.canvas $D/e.ipynb $D/b.md", Some(&format!("[0,1*,2{T},3]")), None);
    }
    app.editors.panel.set(Some(bx.upcast_ref()));
    world_clear(&w);
}

fn capture_hidden() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let app = w.app;
    open_tab(app, "a.c", &notebook(app)); // of the shown workspace
    app.workspaces.count.set(3);
    app.workspaces.current.set(0);
    let ws = &app.workspaces.layouts[1];
    let x = tab_new(app, None, &notebook(app));
    x.path.set(Some(file_of("x.c").as_bytes()));
    list_push(&ws.editors, &x);
    list_push(&ws.editors, &tab_new(app, None, &notebook(app))); // in memory
    let canvas = file_of("g.canvas");
    let mp4 = file_of("f.mp4");
    let ipynb = file_of("e.ipynb");
    ws.canvas_pages.push_held(canvas_page(&canvas).upcast_ref());
    let web = web_page(app, "https://example.org/y");
    if let Some(web) = &web {
        ws.browser_pages.push_weak(web); // (held here)
    }
    ws.video_pages.push_held(file_page(&mp4).upcast_ref());
    ws.ipynb_pages.push_held(file_page(&ipynb).upcast_ref());
    #[cfg(have_vte)]
    {
        // Two terminal tabs set aside with it (the real terminal_workspace_hidden())
        terminal_workspace_init(app, ws);
        for _ in 0..2 {
            notebook(app).append_page(&terminal_new(), Some(&Label::new(Some("t"))));
        }
        terminal_workspace_hidden(&app.frame.notebook, ws);
    }
    // Its panel, set aside (not allocated): the share kept, or one half
    let (nb1, nb2, nb3) = (&Notebook::new(), &Notebook::new(), &Notebook::new());
    let h = paned(Orientation::Horizontal, nb2, nb3);
    let v = paned(Orientation::Vertical, nb1, &h);
    set_paned_frac_data(&v, 0.25);
    ws.editor_panel.set(Some(v.upcast()));
    let y = tab_new(app, None, nb1);
    y.path.set(Some(file_of("y.c").as_bytes()));
    list_push(&ws.editors, &y);
    let z = tab_new(app, None, nb2);
    z.path.set(Some(file_of("z.md").as_bytes()));
    list_push(&ws.editors, &z);
    append(nb3, &file_page(&ipynb));
    app.set_last_focused(Some(&y)); // of the shown workspace: not marked
    if cfg!(have_webkit) {
        capture(
            app,
            1,
            "$D/x.c $D/g.canvas https://example.org/y $D/f.mp4 $D/e.ipynb $D/y.c $D/z.md",
            Some(&format!("[0,1,2,3,4{T}{T}]")),
            Some("V:0.250([5*],H:0.500([6*],[4*]))"),
        );
    } else {
        capture(
            app,
            1,
            "$D/x.c $D/g.canvas $D/f.mp4 $D/e.ipynb $D/y.c $D/z.md",
            Some(&format!("[0,1,2,3{T}{T}]")),
            Some("V:0.250([4*],H:0.500([5*],[3*]))"),
        );
    }

    // A workspace with nothing
    capture(app, 2, "", None, None);
    // Outside the workspaces, or no app
    capture(app, -1, "", None, None);
    capture(app, 3, "", None, None);
    app.workspaces.count.set(1); // the one set aside now past the end
    capture(app, 1, "", None, None);
    app.workspaces.count.set(3);
    // The shown one with nothing but the preview, no preview notebook
    let editors = std::mem::take(&mut *app.editors.tabs.borrow_mut());
    notebook(app).remove_page(Some(1));
    capture(app, 0, "", None, None);
    let nb = notebook(app);
    app.frame.notebook.clear();
    capture(app, 0, "", None, None);
    app.frame.notebook.set(Some(&nb));
    *app.editors.tabs.borrow_mut() = editors;
    world_clear(&w);
}

// ---------------------------------------------------------------------------
// Restore

fn session_files() -> Vec<Vec<u8>> {
    let own = |n: &str| file_of(n).to_string().into_bytes();
    let web = |u: &str| u.as_bytes().to_vec();
    vec![
        own("a.c"),
        own("b.md"),
        own("c.txt"),
        own("missing.c"),
        web("https://example.org/ok"),
        web("https://example.org/fail"),
        own("g.canvas"),
        own("f.mp4"),
        own("e.ipynb"),
        own("d.bin"),
    ]
}

fn restore(app: App, files: &[Vec<u8>], preview: Option<&str>, editor: Option<&str>) {
    let files: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
    editor_session_restore(app, &files, preview.map(str::as_bytes), editor.map(str::as_bytes));
}

fn restore_preview() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let app = w.app;
    editor_box(app).set_visible(false); // the editor panel, empty
    let files = session_files();
    // No panel box: its tree is left
    let bx = editor_box(app);
    app.editors.panel.clear();
    restore(app, &files, None, Some("[2]"));
    assert_eq!(calls(), "");
    app.editors.panel.set(Some(bx.upcast_ref()));
    editor_session_set_page_hook(Some(video_hook));
    restore(app, &files, Some("[0,4,5,6,7,8,9,3,t,40,o,1*!]"), None);
    wait_ms(30);
    // a.c and b.md opened in place; the panel stays hidden
    assert_pages(
        app,
        app.frame.notebook.widget(),
        &format!(
            "[preview,tab:$D/a.c,{}canvas:$D/g.canvas,file:$D/f.mp4,file:$D/e.ipynb,term,tab:$D/b.md!*]",
            web("web:https://example.org/ok,web:https://example.org/fail,")
        ),
    );
    assert_eq!(text(&app.editors.last_focused().expect("a tab").name).as_deref(), Some("b.md"));
    assert!(!editor_box(app).get_visible());
    assert!(editor_box(app).first_child().is_none());
    // The Canvas page is the real one, titled from its folder (the editor
    // panel hidden: editor_add_page_like_file() puts it in the preview)
    let canvas_at = if cfg!(have_webkit) { 4 } else { 2 };
    let cp = CanvasPage::of(&notebook(app).nth_page(Some(canvas_at)).unwrap());
    assert!(cp.is_some());
    assert_eq!(cp.unwrap().ui().title.text(), "g");
    assert_eq!(
        calls(),
        "[hook $D/a.c][open $D/a.c][name a.c]\
                [hook $D/f.mp4]\
                [hook $D/e.ipynb][open $D/e.ipynb][name e.ipynb]\
                [hook $D/d.bin][open $D/d.bin][name d.bin]\
                [hook $D/b.md][open $D/b.md][name b.md]"
    );
    // The views restored put back on their cursor
    assert_watched("a.c:1 b.md:1");
    calls_clear();

    // Again: the files already open are found, not opened twice (a web
    // page is: a tab more); no current page: the preview in front
    editor_session_set_page_hook(None);
    restore(app, &files, Some("[1,0,4]"), None);
    assert_eq!(notebook(app).current_page(), Some(0));
    assert_eq!(calls(), "");
    if cfg!(have_webkit) {
        assert_eq!(notebook(app).n_pages(), 10);
    } else {
        assert_eq!(notebook(app).n_pages(), 7);
    }

    // No app or no files: nothing
    restore(app, &[], Some("[0]"), None);
    assert_eq!(calls(), "");
    world_clear(&w);
}

fn restore_panel() {
    if no_display() {
        return;
    }
    let w = world_new(true);
    let app = w.app;
    let files = session_files();
    editor_session_set_page_hook(Some(video_hook));
    restore(app, &files, Some("[8,2*]"), Some("H:0.300([0!,2*,6],V:0.700([1,2,8,7*],[4,0]))"));
    wait_ms(30);
    // The panel's first notebook made, split twice
    assert_eq!(n_notebooks(app), 3);
    let h = first(editor_box(app)).downcast::<Paned>().expect("a split");
    assert_eq!(app.editors.notebook.widget(), h.start_child());
    assert_eq!(paned_frac_data(&h), Some(0.3));
    let v = h.end_child().and_downcast::<Paned>().expect("a split");
    assert_eq!(v.orientation(), Orientation::Vertical);
    assert_eq!(paned_frac_data(&v), Some(0.7));
    // a.c last focused; c.txt and a.c get second views (the real
    // editor_add_view(): the same buffer, their page made current); the
    // Jupyter page opened in the preview and moved to the panel, opened
    // again for the preview's own entry; the real Canvas page goes into
    // the panel's notebook, the target of editor_add_page_like_file()
    assert_pages(app, app.editors.notebook.widget(), "[tab:$D/a.c!,tab:$D/c.txt*,canvas:$D/g.canvas]");
    assert_pages(app, v.start_child(), "[tab:$D/b.md,tab:$D/c.txt,file:$D/e.ipynb,file:$D/f.mp4*]");
    if cfg!(have_webkit) {
        assert_pages(app, v.end_child(), "[web:https://example.org/ok,tab:$D/a.c*]");
    } else {
        assert_pages(app, v.end_child(), "[tab:$D/a.c*]");
    }
    assert_pages(app, app.frame.notebook.widget(), "[preview*,file:$D/e.ipynb]");
    assert!(crate::support::editor::is_tab(app.editors.last_focused(), &list_tabs(&app.editors.tabs)[0]));
    for t in list_tabs(&app.editors.tabs) {
        let first = editor_tab_of_path(app, &t.path.get().unwrap()).expect("a tab");
        assert_eq!(t.buffer.get(), first.buffer.get());
    }
    assert_eq!(
        calls(),
        "[hook $D/a.c][open $D/a.c][name a.c]\
                [hook $D/c.txt][open $D/c.txt][name c.txt]\
                [hook $D/b.md][open $D/b.md][name b.md]\
                [hook $D/c.txt]\
                [hook $D/e.ipynb][open $D/e.ipynb][name e.ipynb]\
                [hook $D/f.mp4]\
                [hook $D/a.c]\
                [hook $D/e.ipynb][open $D/e.ipynb][name e.ipynb]\
                [hook $D/c.txt]"
    );
    // The views moved to the panel; not the second views
    assert_watched("a.c:1 c.txt:1 b.md:1");
    calls_clear();
    world_clear(&w);

    // A panel there: its first notebook used, a.c moved into it (the tab
    // moved last is the one last focused: the tree marks none)
    let w = world_new(true);
    let app = w.app;
    let files = session_files();
    restore(app, &files, None, Some("[1]"));
    assert_pages(app, app.editors.notebook.widget(), "[tab:$D/b.md!*]");
    calls_clear();
    restore(app, &files, None, Some("[9,0]"));
    assert_eq!(n_notebooks(app), 1);
    assert_eq!(calls(), "[hook $D/d.bin][open $D/d.bin][name d.bin][hook $D/a.c][open $D/a.c][name a.c]");
    assert_pages(app, app.editors.notebook.widget(), "[tab:$D/b.md,tab:$D/a.c!*]");
    assert!(editor_box(app).get_visible());
    editor_session_set_page_hook(None);
    world_clear(&w);
}

/// The current page of the preview notebook: each kind of page
fn restore_current(preview: &str, expected: &str) {
    let w = world_new(false);
    let app = w.app;
    let files = session_files();
    append(&notebook(app), &Label::new(Some("other")));
    set_current(&notebook(app), 1);
    restore(app, &files, Some(preview), None);
    assert_pages(app, app.frame.notebook.widget(), expected);
    calls_clear();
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
    let files = session_files();
    // No trees (older session files, or text not understood): the
    // editable files opened in order, no panel
    restore(app, &files, Some("garbage(("), Some(""));
    assert_eq!(
        calls(),
        "[open $D/a.c][name a.c][open $D/b.md][name b.md][open $D/c.txt][name c.txt]\
                [open $D/f.mp4][name f.mp4][open $D/e.ipynb][name e.ipynb][open $D/d.bin][name d.bin]"
    );
    assert!(editor_box(app).first_child().is_none());
    assert!(app.editors.last_focused().is_none());
    world_clear(&w);
}
