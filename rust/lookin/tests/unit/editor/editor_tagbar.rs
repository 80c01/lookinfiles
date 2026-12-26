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

use crate::support::app::{app_new, spin};
use crate::support::display::no_display;
use crate::support::editor::{is_tab, list_push, list_remove, tab_new};
use crate::support::gui::{
    click, controllers, find, focus, focus_in, has_class, key_to, label_text, last, parent, to, tooltip, visible,
    window,
};
use crate::support::{fake_lsp, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gd;
use gtk4::prelude::*;
use gtk4::{
    Button, EventControllerKey, Label, ListView, Orientation, Paned, ScrolledWindow, SingleSelection, TextBuffer,
    TextView, Widget, Window,
};
use lookin::code::code_intel::code_intel_shutdown;
use lookin::core::app_events::{app_events_subscribe, APP_EVENT_LAYOUT_CHANGED};
use lookin::core::app_types::{App, Tab as EditorTab};
use lookin::editor::editor_tagbar::{
    editor_tagbar_available, editor_tagbar_forget, editor_tagbar_list, editor_tagbar_ptr, editor_tagbar_release,
    editor_tagbar_set_shown, editor_tagbar_set_vim, editor_tagbar_set_width, editor_tagbar_shown,
    editor_tagbar_states_restore, editor_tagbar_states_same, editor_tagbar_states_take, editor_tagbar_toggle,
    editor_tagbar_wrap,
};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, CStr};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "editor_tagbar",
    display: true,
    cases: &[("show", show), ("follow", follow), ("activate", activate), ("vim", vim), ("states", states)],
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

fn path_of(path: &str) -> String {
    match path.strip_prefix("/p/") {
        None => path.to_string(),
        Some(rest) => PROJECT.with(|d| d.borrow().join(rest)).to_string_lossy().into_owned(),
    }
}

fn message(tab: &EditorTab, text: &CStr) {
    let name = crate::support::text(&tab.name).unwrap_or_default();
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

const C_TEXT: &str = "int alpha(void) {\n    return 1;\n}\n\nstruct beta {\n    int x;\n};\n\nvoid \
                      delta(int a) {\n    alpha();\n}\n";
const MD_TEXT: &str = "# Title\n\ntext\n\n## Sub part\n\nmore\n";

struct Tab {
    tab: EditorTab,
    buffer: TextBuffer,
    view: TextView,
    paned: Paned,
    statusline: Label,
    commandline: Label,
    host: gtk4::Box,
}

struct World {
    app: App,
    win: Window,
    bx: gtk4::Box,
}

fn world_init(pref: bool) -> World {
    fake_lsp::reset();
    fake_lsp::caps("{\"documentSymbolProvider\":true}");
    fake_lsp::auto("textDocument/documentSymbol", Some("[]"));
    SYMBOLS_SEEN.set(0);
    let app = app_new();
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
    app.settings_update(|s| s.tagbar = pref as c_int);
    app.editor_tagbar_width.set(200);
    let bx = gtk4::Box::new(Orientation::Vertical, 0);
    bx.set_size_request(700, 600);
    let win = window(&bx);
    World { app, win, bx }
}

fn tab_init(w: &World, path: Option<&str>, name: &str, text: &str) -> Tab {
    let tab = tab_new(w.app, path.map(path_of).as_deref());
    tab.name.set(Some(name.as_bytes()));
    let buffer = TextBuffer::new(None);
    buffer.set_text(text);
    buffer.place_cursor(&buffer.start_iter());
    tab.buffer.set(Some(&buffer));
    let view = TextView::with_buffer(&buffer);
    tab.view.set(Some(view.upcast_ref()));
    let sw = ScrolledWindow::new();
    sw.set_child(Some(&view));
    sw.set_hexpand(true);
    let paned = editor_tagbar_wrap(w.app, &tab, &sw);
    paned.set_vexpand(true);
    w.bx.append(&paned);
    let statusline = Label::new(Some("status"));
    w.bx.append(&statusline);
    let host = gtk4::Box::new(Orientation::Horizontal, 0);
    let commandline = Label::new(Some("command"));
    host.append(&commandline);
    w.bx.append(&host);
    list_push(&w.app.editors, &tab);
    Tab { tab, buffer, view, paned, statusline, commandline, host }
}

fn tab_clear(t: &Tab) {
    editor_tagbar_release(&t.tab);
    t.tab.path.clear();
    t.tab.name.clear();
}

fn world_clear(w: &World) {
    code_intel_shutdown(w.app);
    w.win.destroy();
    spin(30);
    w.app.editors.borrow_mut().clear();
    for ws in &w.app.workspaces[..w.app.num_workspaces.get() as usize] {
        ws.editors.borrow_mut().clear();
    }
    CALLS.with(|c| c.borrow_mut().clear());
}

fn set_vim(t: &Tab) {
    editor_tagbar_set_vim(&t.tab, Some(t.statusline.clone().upcast()), Some(t.commandline.clone().upcast()));
}

fn list_of(t: &Tab) -> ListView {
    to(editor_tagbar_list(&t.tab).expect("the tagbar shown"))
}

fn rows(t: &Tab) -> u32 {
    list_of(t).model().unwrap().n_items()
}

fn selected(t: &Tab) -> u32 {
    list_of(t).model().and_downcast::<SingleSelection>().unwrap().selected()
}

/// Wait until the list of t has n rows (5 s at most)
fn wait_rows(t: &Tab, n: u32) {
    let end = Instant::now() + Duration::from_secs(5);
    while rows(t) != n && Instant::now() < end {
        spin(10);
    }
    assert_eq!(rows(t), n);
}

/// The view has the focus
fn view_focused(w: &World, t: &Tab) -> bool {
    focus(&w.win).as_ref() == Some(t.view.upcast_ref())
}

fn place_line(t: &Tab, line: i32) {
    t.buffer.place_cursor(&t.buffer.iter_at_line(line).unwrap());
}

fn key(w: impl IsA<Widget>, keyval: i32) -> bool {
    std::iter::successors(Some(w.upcast()), Widget::parent)
        .find_map(|w| controllers::<EventControllerKey>(w).into_iter().next())
        .is_some_and(|keys| key_to(&keys, keyval, 0))
}

fn status_of(t: &Tab) -> Widget {
    crate::support::gui::all(&t.paned).into_iter().find(|w| w.has_css_class("vim-statusline")).expect("a status line")
}

fn status_text(status: &Widget, index: usize) -> String {
    label_text(crate::support::gui::child(status, index))
}

fn grab(w: &impl IsA<Widget>) {
    w.grab_focus();
}

fn activate_row(t: &Tab, row: u32) {
    list_of(t).emit_by_name::<()>("activate", &[&row]);
}

fn append_end(t: &Tab, text: &str) {
    t.buffer.insert(&mut t.buffer.end_iter(), text);
}

fn shown(t: &Tab) -> bool {
    editor_tagbar_shown(&t.tab) != 0
}

fn available(t: &Tab) -> bool {
    editor_tagbar_available(&t.tab) != 0
}

fn toggle(app: App, t: &EditorTab, with_message: bool) {
    editor_tagbar_toggle(app, t, if with_message { Some(message) } else { None });
}

fn move_to_ws1(w: &World, t: &Tab) {
    w.app.num_workspaces.set(2);
    w.app.current_ws.set(0);
    list_remove(&w.app.editors, &t.tab);
    list_push(&w.app.workspaces[1].editors, &t.tab);
}

fn show() {
    if no_display() {
        return;
    }
    let w = world_init(true);
    let c = tab_init(&w, Some("/p/main.c"), "main.c", C_TEXT);
    let md = tab_init(&w, Some("/p/notes.md"), "notes.md", MD_TEXT);
    let txt = tab_init(&w, Some("/p/plain.txt"), "plain.txt", "words\n");
    spin(50);
    // New tabs follow the preference, by file type
    assert!(available(&c));
    assert!(shown(&c));
    assert!(available(&md));
    assert!(shown(&md));
    assert!(!available(&txt));
    assert!(!shown(&txt));
    assert!(editor_tagbar_list(&txt.tab).is_none());
    wait_rows(&c, 7);
    wait_rows(&md, 2);
    check_calls("[symbols main.c]");
    // Toggle: a message for a text file
    toggle(w.app, &txt.tab, true);
    check_calls("[message plain.txt: No tagbar for this file type (code and Markdown files)]");
    toggle(w.app, &txt.tab, false);
    check_calls("");
    assert!(shown(&c));
    // Hidden, the focus in the view; shown, the focus in the list
    toggle(w.app, &c.tab, true);
    assert!(!shown(&c));
    assert!(view_focused(&w, &c));
    toggle(w.app, &c.tab, true);
    assert!(shown(&c));
    spin(30);
    assert!(focus_in(&w.win, list_of(&c)));
    check_calls("[layout][layout]");
    assert_ne!(w.app.settings.get().tagbar, 0); // this tab only
                                                // The preference: every tab, here and in another workspace
    move_to_ws1(&w, &md);
    editor_tagbar_set_shown(w.app, 0);
    assert_eq!(w.app.settings.get().tagbar, 0);
    assert!(!shown(&c));
    assert!(!shown(&md));
    // A tab opened next: hidden
    let c2 = tab_init(&w, Some("/p/two.c"), "two.c", C_TEXT);
    assert!(!shown(&c2));
    editor_tagbar_set_shown(w.app, 1);
    assert!(shown(&md));
    assert!(shown(&c2));
    assert!(!shown(&txt));
    // The width: the handles moved
    spin(100);
    let before = c.paned.position();
    editor_tagbar_set_width(w.app, 300);
    spin(100);
    assert_eq!(w.app.editor_tagbar_width.get(), 300);
    assert_eq!(c.paned.position(), before - 100);
    assert_eq!(md.paned.position(), before - 100);
    check_calls("[symbols two.c]");
    tab_clear(&c);
    tab_clear(&md);
    tab_clear(&txt);
    tab_clear(&c2);
    world_clear(&w);
}

fn follow() {
    if no_display() {
        return;
    }
    let w = world_init(true);
    let c = tab_init(&w, Some("/p/main.c"), "main.c", C_TEXT);
    let txt = tab_init(&w, Some("/p/plain.txt"), "plain.txt", "words\n");
    wait_rows(&c, 7);
    check_calls("[symbols main.c]");
    // An edit: read again after a pause (that starts again at each edit)
    append_end(&c, "\nint epsilon(void) { return 0; }\n");
    spin(300);
    append_end(&c, "\n");
    spin(400);
    check_calls("");
    wait_rows(&c, 8);
    check_calls("[symbols main.c]");
    // The cursor followed
    grab(&c.view);
    place_line(&c, 8);
    spin(150);
    assert_eq!(selected(&c), 4);
    place_line(&c, 0);
    spin(150);
    assert_eq!(selected(&c), 3);
    // Another mark: not followed (the cursor moved while the list had the
    // focus, then the view focused)
    grab(&list_of(&c));
    place_line(&c, 8);
    spin(150);
    grab(&c.view);
    spin(30);
    assert_eq!(selected(&c), 3);
    c.buffer.create_mark(Some("other"), &c.buffer.iter_at_line(8).unwrap(), true);
    spin(150);
    assert_eq!(selected(&c), 3);
    // A passive view: its own cursor
    c.tab.view_passive.set(true);
    c.tab.view_insert.set(c.buffer.mark("other").as_ref());
    place_line(&c, 1);
    spin(150);
    assert_eq!(selected(&c), 4);
    c.tab.view_passive.set(false);
    c.tab.view_insert.clear();
    // Not while the list has the focus
    grab(&list_of(&c));
    place_line(&c, 0);
    spin(150);
    assert_eq!(selected(&c), 4);
    // Hidden: the cursor not followed
    grab(&c.view);
    place_line(&c, 0);
    spin(150);
    assert_eq!(selected(&c), 3);
    toggle(w.app, &c.tab, false);
    place_line(&c, 8);
    spin(150);
    toggle(w.app, &c.tab, false);
    assert_eq!(selected(&c), 3);
    check_calls("[layout][layout]");
    // Hidden: no reading; an edit read when shown again
    toggle(w.app, &c.tab, false);
    append_end(&c, "int zeta(void) { return 0; }\n");
    spin(700);
    check_calls("[layout]");
    toggle(w.app, &c.tab, false);
    check_calls("[symbols main.c][layout]");
    // Shown again without an edit: not read again
    toggle(w.app, &c.tab, false);
    toggle(w.app, &c.tab, false);
    check_calls("[layout][layout]");
    // A text file renamed to a C file: shown at its next edit
    txt.tab.path.set(Some(path_of("/p/plain.c").as_bytes()));
    txt.tab.name.set(Some(b"plain.c"));
    assert!(!shown(&txt));
    txt.buffer.set_text("int one(void) { return 1; }\n");
    assert!(shown(&txt));
    wait_rows(&txt, 2);
    spin(700);
    check_calls("[symbols plain.c][symbols plain.c]"); // set_text: a deletion (shown), an insertion (later)
                                                       // Release: nothing followed any more
    assert!(!editor_tagbar_ptr(&txt.tab).is_null());
    editor_tagbar_release(&txt.tab);
    assert!(editor_tagbar_ptr(&txt.tab).is_null());
    append_end(&txt, "\n");
    spin(700);
    check_calls("");
    // The list left in the pane takes no key
    let left = find::<ListView>(&txt.paned).expect("a list");
    assert!(!key(left.clone(), gd::GDK_KEY_Down));
    assert!(!key(left, gd::GDK_KEY_Escape));
    toggle(w.app, &txt.tab, true);
    set_vim(&txt);
    assert!(!shown(&txt));
    assert!(!available(&txt));
    editor_tagbar_release(&txt.tab);
    check_calls("");
    tab_clear(&c);
    tab_clear(&txt);
    world_clear(&w);
}

fn insert_line(t: &Tab) -> (i32, i32) {
    crate::support::editor::cursor(&t.tab)
}

fn activate() {
    if no_display() {
        return;
    }
    let w = world_init(true);
    let c = tab_init(&w, Some("/p/main.c"), "main.c", C_TEXT);
    // A long scratch text: its heading far down, the view scrolled to it
    let mut long_md = String::from("# Title\n");
    for _ in 0..200 {
        long_md.push_str("line\n");
    }
    long_md.push_str("## Sub part\n\nmore\n");
    let md = tab_init(&w, None, "scratch.md", &long_md);
    wait_rows(&c, 7);
    wait_rows(&md, 2);
    check_calls("[symbols main.c]");
    // Markdown: headings, no sort button
    assert!(visible(find::<Button>(&c.paned).unwrap()));
    assert!(!visible(find::<Button>(&md.paned).unwrap()));
    // A file: the jump (the real editor_open_at(): the tab of the file
    // focused, its cursor on the symbol)
    activate_row(&c, 4);
    spin(30);
    check_calls("");
    let (line, index) = insert_line(&c);
    assert_eq!(line, 8);
    assert_eq!(index, 5);
    assert!(is_tab(w.app.last_focused(), &c.tab));
    assert!(view_focused(&w, &c));
    // No file: the cursor placed and centred (the real
    // editor_center_cursor(): the view scrolled down to it)
    let vadj = md.view.vadjustment().unwrap();
    vadj.set_value(0.0);
    spin(30);
    assert_eq!(vadj.value(), 0.0);
    activate_row(&md, 1);
    spin(60);
    check_calls("");
    assert_eq!(insert_line(&md).0, 201);
    let mut i = 0;
    while i < 100 && vadj.value() == 0.0 {
        spin(20);
        i += 1;
    }
    assert!(vadj.value() > 0.0);
    assert!(view_focused(&w, &md));
    // An empty path is no file either: back to the top
    md.tab.path.set(Some(b""));
    activate_row(&md, 0);
    spin(60);
    check_calls("");
    assert_eq!(insert_line(&md).0, 0);
    let mut i = 0;
    while i < 100 && vadj.value() > 0.0 {
        spin(20);
        i += 1;
    }
    assert_eq!(vadj.value(), 0.0);
    // Escape: back to the view; q: closed
    grab(&list_of(&c));
    assert!(key(focus(&w.win).unwrap(), gd::GDK_KEY_Escape));
    assert!(view_focused(&w, &c));
    assert!(shown(&c));
    grab(&list_of(&c));
    assert!(key(focus(&w.win).unwrap(), gd::GDK_KEY_q));
    assert!(!shown(&c));
    assert!(view_focused(&w, &c));
    check_calls("[layout]");
    // The close button
    let button = last(parent(find::<Button>(&md.paned).unwrap()));
    assert_eq!(tooltip(&button).as_deref(), Some("Hide Tagbar (q)"));
    click(button);
    assert!(!shown(&md));
    check_calls("[layout]");
    tab_clear(&c);
    tab_clear(&md);
    world_clear(&w);
}

fn vim() {
    if no_display() {
        return;
    }
    let w = world_init(true);
    let c = tab_init(&w, Some("/p/main.c"), "main.c", C_TEXT);
    wait_rows(&c, 7);
    let status = status_of(&c);
    assert!(!visible(&status));
    // Hidden: not filled
    assert_eq!(status_text(&status, 1), "");
    assert_eq!(status_text(&status, 2), "");
    set_vim(&c);
    assert!(visible(&status));
    assert_eq!(status_text(&status, 0), "Tagbar");
    assert_eq!(status_text(&status, 1), "Name");
    assert_eq!(status_text(&status, 2), "main.c");
    // The sort button: "Order" (file order), "Name" again
    let sort = find::<Button>(&c.paned).unwrap();
    click(&sort);
    assert_eq!(status_text(&status, 1), "Order");
    click(&sort);
    assert_eq!(status_text(&status, 1), "Name");
    // By the focus: the tagbar's status line or the view's greyed
    grab(&c.view);
    spin(30);
    assert!(has_class(&status, "vim-statusline-inactive"));
    assert!(!has_class(&c.statusline, "vim-statusline-inactive"));
    grab(&list_of(&c));
    spin(30);
    assert!(!has_class(&status, "vim-statusline-inactive"));
    assert!(has_class(&c.statusline, "vim-statusline-inactive"));
    // The search bar in the command line area, in place of the command line
    let bar = last(&c.host);
    assert_ne!(bar, c.commandline);
    bar.set_visible(true);
    assert!(!visible(&c.commandline));
    bar.set_visible(false);
    assert!(visible(&c.commandline));
    bar.set_visible(true);
    // The file renamed: shown at the next outline
    c.tab.name.set(Some(b"renamed.c"));
    append_end(&c, "int eta(void) { return 0; }\n");
    spin(700);
    assert_eq!(status_text(&status, 2), "renamed.c");
    // Out of Vim: the command line back, the view's status line as it was
    editor_tagbar_set_vim(&c.tab, None, None);
    assert!(!visible(&status));
    assert!(visible(&c.commandline));
    assert!(!has_class(&c.statusline, "vim-statusline-inactive"));
    assert_eq!(last(&c.host), c.commandline);
    // Release takes Vim mode away too
    set_vim(&c);
    last(&c.host).set_visible(true);
    grab(&list_of(&c));
    spin(30);
    editor_tagbar_release(&c.tab);
    assert!(visible(&c.commandline));
    assert!(!has_class(&c.statusline, "vim-statusline-inactive"));
    tab_clear(&c);
    world_clear(&w);
}

fn states() {
    if no_display() {
        return;
    }
    let w = world_init(false);
    let a = tab_init(&w, Some("/p/a.c"), "a.c", C_TEXT);
    let b = tab_init(&w, Some("/p/b.md"), "b.md", MD_TEXT);
    let d = tab_init(&w, Some("/p/d.c"), "d.c", C_TEXT);
    move_to_ws1(&w, &d);
    let s0 = editor_tagbar_states_take(w.app);
    assert!(editor_tagbar_states_same(&s0, &s0));
    // Only the preference differs
    w.app.settings_update(|s| s.tagbar = (w.app.settings.get().tagbar == 0) as c_int);
    let pref = editor_tagbar_states_take(w.app);
    assert!(!editor_tagbar_states_same(&s0, &pref));
    w.app.settings_update(|s| s.tagbar = (w.app.settings.get().tagbar == 0) as c_int);
    toggle(w.app, &b.tab, false);
    toggle(w.app, &d.tab, false);
    let s1 = editor_tagbar_states_take(w.app);
    assert!(!editor_tagbar_states_same(&s0, &s1));
    // Back: the tabs and the preference
    editor_tagbar_set_shown(w.app, 1);
    let s2 = editor_tagbar_states_take(w.app);
    assert!(!editor_tagbar_states_same(&s1, &s2)); // the preference
    editor_tagbar_states_restore(w.app, &s0);
    assert_eq!(w.app.settings.get().tagbar, 0);
    assert!(!shown(&a));
    assert!(!shown(&b));
    assert!(!shown(&d));
    let s3 = editor_tagbar_states_take(w.app);
    assert!(editor_tagbar_states_same(&s0, &s3));
    editor_tagbar_states_restore(w.app, &s1);
    assert!(shown(&b));
    assert!(shown(&d));
    assert!(!shown(&a));
    // A tab released or closed meanwhile: skipped
    editor_tagbar_release(&a.tab);
    editor_tagbar_states_restore(w.app, &s2);
    assert!(!shown(&a));
    w.bx.remove(&b.paned);
    editor_tagbar_forget(&b.tab); // the tab closed
    list_remove(&w.app.editors, &b.tab);
    editor_tagbar_states_restore(w.app, &s0);
    assert!(!editor_tagbar_states_same(&s1, &s0));
    // Only the panes still alive in both count
    let s4 = editor_tagbar_states_take(w.app);
    assert!(!shown(&d));
    assert!(editor_tagbar_states_same(&s3, &s4));
    tab_clear(&a);
    tab_clear(&b);
    tab_clear(&d);
    world_clear(&w);
}
