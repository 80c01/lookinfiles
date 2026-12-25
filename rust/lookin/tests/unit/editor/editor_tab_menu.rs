//! editor_tab_menu: the menu of an editor tab (the moves that do something
//! by notebook and side of the preview, the mode items and their dot, the
//! toggles and their check, the shortcuts of each mode, the file items of a
//! file in a Git work tree, outside, modified, a buffer, the file selected
//! for compare), each item's action; the menu of a movable page (moves,
//! extra item, Close Tab, separators, pages outside the editor); the moves
//! done by the real editor notebooks (split, to a neighbour, to the
//! preview, to the editor panel); the tab label's clicks. The comparisons
//! open real Diff tabs (support/diff_tab_spy.rs); the editor's (split, line
//! numbers, modes, preview pause, close) and the wrapping (editor_modes)
//! are the real ones, their effects checked; a remote machine is a mount
//! never reached; no language server (support/fake_lsp.rs turns them off).

use crate::support::app::{app_new, new_notebook, notebook, notice};
use crate::support::display::no_display;
use crate::support::editor::{buffer, is_tab, list_set, list_tabs, source_buffer, tab_text, view};
use crate::support::gui::{all, ancestor, children, controllers, emit, has_class, label_text, parent, same, visible};
use crate::support::{diff_tab_spy, fake_lsp, set_contents, setenv, text, tmp_dir, Suite};
use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Button, GestureClick, Image, Label, Notebook, Orientation, Paned, Popover, PositionType, Separator, TextView,
    Widget, Window, WrapMode,
};
use lookin::core::app_types::{App, Tab};
use lookin::core::vfs::{vfs_mount, SshTarget};
use lookin::editor::editor::editor_close_tab;
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use lookin::editor::editor_modes::editor_modes_init_tab;
use lookin::editor::editor_notebooks::{move_page, page_set_movable};
use lookin::editor::editor_tab_menu::{
    editor_page_show_context_menu, editor_page_show_context_menu_extra, editor_tab_label_connect,
    editor_tab_show_context_menu, EditorPageCloseFunc,
};
use lookin::git::git_state::{git_state_make, git_state_put};
use lookin::preview::diff_tab::{diff_tab_select_for_compare, diff_tab_selected_for_compare};
use lookin::widgets::{diff_gutter, minimap};
use std::cell::RefCell;
use std::ffi::c_int;
use std::path::PathBuf;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "editor_tab_menu",
    display: true,
    cases: &[
        ("tab_menu_items", tab_menu_items),
        ("tab_menu_actions", tab_menu_actions),
        ("tab_menu_moves", tab_menu_moves),
        ("page_menu", page_menu),
        ("label_clicks", label_clicks),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(None, None);
    // A remote machine never reached: its paths are remote (vfs_is_remote)
    vfs_mount(b"/virtual/tab-menu", &SshTarget::new(b"tab-menu-dead-host", None, 0, None), Some(b"/srv"));
}

fn fini() {
    fake_lsp::cleanup();
}

fn select_compare(path: Option<&str>) {
    // A throwaway app for the notice
    diff_tab_select_for_compare(app_new(), path.map(str::as_bytes));
}

// ---------------------------------------------------------------------------

struct World {
    app: App,
    tab: Tab,
    win: Window,
    ed_nb: Notebook,         // an editor notebook (in the editor box)
    outside_nb: Notebook,    // a notebook outside it
    up_nb: Option<Notebook>, // an editor notebook above ed_nb
    minimap: RefCell<Option<Widget>>,
    dir: PathBuf,
    in_repo: String,
    outside: String,
}

fn wait_ms(ms: u64) {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < end {
        crate::support::iterate(false);
    }
}

fn label_new(text: &str) -> Label {
    Label::new(Some(text))
}

fn append(nb: &Notebook, child: &impl IsA<Widget>, label: Option<&Label>) {
    nb.append_page(child, label);
}

fn world_new(in_repo: bool, mode: c_int) -> World {
    let dir = tmp_dir("tab-menu-XXXXXX");
    std::fs::create_dir_all(dir.join("repo").join(".git")).expect("made");
    let in_repo_path = dir.join("repo").join("main.c").to_string_lossy().into_owned();
    let outside = dir.join("notes.txt").to_string_lossy().into_owned();
    set_contents(&in_repo_path, "disk text\n");
    set_contents(&outside, "notes\n");
    let app = app_new();
    let win = Window::new();
    app.window.set(Some(&win));
    let root = gtk4::Box::new(Orientation::Horizontal, 0);
    let preview = new_notebook(app);
    append(&preview, &label_new("preview"), None);
    root.append(&preview);
    let editors = gtk4::Box::new(Orientation::Vertical, 0);
    app.editor_box.set(Some(editors.upcast_ref()));
    root.append(&editors);
    let ed_nb = Notebook::new();
    editors.append(&ed_nb);
    let outside_nb = Notebook::new();
    append(&outside_nb, &label_new("x"), None);
    append(&outside_nb, &label_new("y"), None);
    root.append(&outside_nb);
    let path = if in_repo { &in_repo_path } else { &outside };
    let t = crate::support::editor::tab_new(app, Some(path));
    t.name.set(path.rsplit('/').next().map(str::as_bytes));
    t.mode.set(mode);
    let b = source_buffer(); // a split's second view shares it
    t.buffer.set(Some(&b));
    b.set_text("buffer text\n");
    b.set_modified(false);
    // The view's own cursor, as editor_view_build() keeps it (a split's
    // second view closed gives it back)
    t.view_insert.set(Some(&b.create_mark(None, &b.start_iter(), false)));
    t.view_bound.set(Some(&b.create_mark(None, &b.start_iter(), false)));
    let view = TextView::with_buffer(&b);
    t.view.set(Some(view.upcast_ref()));
    diff_gutter::attach(&view, true);
    let label = label_new("tab");
    t.tab_label.set(Some(label.upcast_ref()));
    let page = gtk4::Box::new(Orientation::Vertical, 0);
    page.set_widget_name("page");
    page.append(&view);
    append(&ed_nb, &page, Some(&label));
    t.container.set(Some(page.upcast_ref()));
    t.nb.set(Some(ed_nb.upcast_ref()));
    list_set(&app.editors, std::slice::from_ref(&t));
    win.set_child(Some(&root));
    win.present();
    wait_ms(50);
    select_compare(None);
    events_clear();
    World {
        app,
        tab: t,
        win,
        ed_nb,
        outside_nb,
        up_nb: None,
        minimap: RefCell::new(None),
        dir,
        in_repo: in_repo_path,
        outside,
    }
}

fn wait_allocated(w: &impl IsA<Widget>) {
    crate::support::wait_for(std::time::Duration::from_secs(3), || w.height() > 0 && w.width() > 0);
    wait_ms(30);
}

fn editor_box(w: &World) -> gtk4::Box {
    w.app.editor_box.get().and_downcast().expect("the editor panel")
}

fn add_up_neighbor(w: &mut World) {
    let nb = Notebook::new();
    append(&nb, &label_new("u"), None);
    editor_box(w).prepend(&nb);
    wait_allocated(&nb);
    w.up_nb = Some(nb);
}

fn remove_up_neighbor(w: &mut World) {
    editor_box(w).remove(&w.up_nb.take().expect("the neighbour"));
    wait_ms(30);
}

fn page_notebook(child: &impl IsA<Widget>) -> Option<Notebook> {
    ancestor::<Notebook>(child.parent()?).filter(|nb| nb.page_num(child).is_some())
}

#[track_caller]
fn assert_current_in(child: &impl IsA<Widget>, nb: &Notebook) {
    assert_eq!(page_notebook(child).as_ref(), Some(nb));
    assert_eq!(nb.current_page(), nb.page_num(child));
}

fn world_free(w: World) {
    // (a watch timer may still walk the tabs once the window is gone)
    w.app.editors.borrow_mut().clear();
    w.win.destroy();
    wait_ms(10);
    let _ = std::fs::remove_dir_all(&w.dir);
    // app and tab leak: handlers may still point at them
}

/// The Diff tabs opened since the last call (described, closed) as events
fn take_diffs(w: &World) {
    EVENTS.with(|e| diff_tab_spy::take(&w.win, &mut e.borrow_mut()));
}

fn popover_of(target: &impl IsA<Widget>) -> Option<Popover> {
    children(target.upcast_ref::<Widget>()).into_iter().filter_map(|c| c.downcast().ok()).last()
}

/// The items of a menu: its buttons, separators and header labels
fn items(pop: &Popover) -> Vec<Widget> {
    let item = |w: &Widget| w.is::<Button>() || w.is::<Separator>() || (w.is::<Label>() && has_class(w, "dim-label"));
    all(pop).into_iter().filter(|w| item(w) && ancestor::<Button>(parent(w)).is_none()).collect()
}

fn menu_text(target: &impl IsA<Widget>) -> String {
    popover_of(target)
        .map_or("(none)".to_string(), |pop| items(&pop).iter().map(item_text).collect::<Vec<_>>().join(";"))
}

fn item_text(item: &Widget) -> String {
    let Some(button) = item.downcast_ref::<Button>() else {
        return if item.is::<Separator>() { "-".to_string() } else { format!("({})", label_text(item)) };
    };
    let row = children(button.child().expect("a row"));
    let marker = row[0].is::<Image>() || (row[0].is::<Label>() && label_text(&row[0]) == "●");
    let mut s = String::from(if marker && row[0].opacity() > 0.5 { "*" } else { "" });
    for l in row[usize::from(marker)..].iter().filter(|c| c.is::<Label>()) {
        s += &if has_class(l, "shortcut-badge") { format!(" [{}]", label_text(l)) } else { label_text(l) };
    }
    s
}

#[track_caller]
fn assert_menu(target: &impl IsA<Widget>, expected: &str) {
    assert_eq!(menu_text(target), expected);
}

fn click(target: &impl IsA<Widget>, prefix: &str) {
    let starts =
        |b: &Button| children(b.child().unwrap()).iter().any(|c| c.is::<Label>() && label_text(c).starts_with(prefix));
    let items = items(&popover_of(target).expect("a menu"));
    let hit = items.into_iter().filter_map(|w| w.downcast().ok()).find(starts).expect("the item");
    emit(&hit, "clicked");
    drop(hit);
    wait_ms(30);
    assert!(popover_of(target).is_none()); // popped down, unparented
}

fn close_menu(target: &impl IsA<Widget>) {
    if let Some(pop) = popover_of(target) {
        pop.popdown();
    }
    wait_ms(20);
}

fn events_are(expected: &str) {
    EVENTS.with(|e| {
        assert_eq!(*e.borrow(), expected);
        e.borrow_mut().clear();
    });
}

fn events_now() -> String {
    EVENTS.with(|e| e.borrow().clone())
}

fn events_clear() {
    EVENTS.with(|e| e.borrow_mut().clear());
}

#[allow(non_snake_case)]
fn SHOW(w: &World) {
    editor_tab_show_context_menu(w.app, &w.tab, &w.tab.tab_label.get().expect("a label"));
}

fn tl(w: &World) -> Widget {
    w.tab.tab_label.get().expect("a label")
}

fn set_name(w: &World, name: Option<&str>) {
    w.tab.name.set(name.map(str::as_bytes));
}

fn set_path(w: &World, path: &str) {
    w.tab.path.set(Some(path.as_bytes()));
}

fn editors_len(app: App) -> usize {
    app.editors.borrow().len()
}

// ---------------------------------------------------------------------------

fn tab_menu_items() {
    if no_display() {
        return;
    }
    let mut w = world_new(true, EDITOR_MODE_NOTEPAD);
    // Editor notebook with one page, no neighbour: Move Left (to the preview) only
    SHOW(&w);
    assert_menu(
        &tl(&w),
        concat!(
            "Move Left [Ctrl+Alt+Left];-;(Tab Mode);*Notepad;Emacs;Vim;-;Line Numbers [Ctrl+Alt+N];Wrap Lines;-;",
            "Split Right;Split Down;-;Reload from Disk;Compare with HEAD;Select for Compare;Copy Name;",
            "Copy Git Relative Path;Copy Path;-;Close Tab [Ctrl+W]"
        ),
    );
    let pop = popover_of(&tl(&w)).expect("a menu");
    assert!(pop.has_arrow());
    assert_eq!(pop.position(), PositionType::Bottom);
    assert!(!pop.hexpands());
    assert!(pop.is_hexpand_set());
    drop(pop);
    close_menu(&tl(&w));
    assert!(popover_of(&tl(&w)).is_none());

    // More pages and neighbours; Vim keys; toggles marked; modified; a file selected
    append(&w.ed_nb, &label_new("2"), None);
    add_up_neighbor(&mut w);
    w.tab.mode.set(EDITOR_MODE_VIM);
    diff_gutter::set_line_numbers(&view(&w.tab), 1);
    view(&w.tab).set_wrap_mode(WrapMode::WordChar);
    set_name(&w, Some("main.md")); // renderable: its saves update the preview
    buffer(&w.tab).set_modified(true);
    select_compare(Some("/x/other.c"));
    minimap_new(&w);
    minimap::set_view_enabled(&minimap_of(&w), false);
    SHOW(&w);
    assert_menu(
        &tl(&w),
        concat!(
            "Move Right [Ctrl+Alt+Right];Move Left [Ctrl+Alt+Left];Move Down [Ctrl+Alt+Down];Move Up [Ctrl+Alt+Up];-;",
            "(Tab Mode);Notepad;Emacs;*Vim;-;*Line Numbers [Ctrl+Alt+N];*Wrap Lines;Minimap;*Update Preview;-;",
            "Split Right [Ctrl+W v];Split Down [Ctrl+W s];-;Reload from Disk [:e!];Compare with Saved;",
            "Compare with HEAD;Select for Compare;Compare with “other.c”;Copy Name;Copy Git Relative Path;",
            "Copy Path;-;Close Tab [Ctrl+W]"
        ),
    );
    close_menu(&tl(&w));

    // The preview notebook: every move but toward the preview's side; Org-mode
    w.tab.nb.set(w.app.notebook.get().as_ref());
    w.tab.mode.set(EDITOR_MODE_ORGMODE);
    w.tab.preview_paused.set(true);
    let own = text(&w.tab.path);
    select_compare(own.as_deref()); // itself: no Compare with
    SHOW(&w);
    assert_menu(
        &tl(&w),
        concat!(
            "Move Right [Ctrl+Alt+Right];Move Down [Ctrl+Alt+Down];Move Up [Ctrl+Alt+Up];-;(Tab Mode);Notepad;",
            "*Emacs (Org-mode);Vim;-;*Line Numbers [Ctrl+Alt+N];*Wrap Lines;Minimap;Update Preview;-;",
            "Split Right [C-x 3];Split Down [C-x 2];-;Reload from Disk [M-x revert-buffer];Compare with Saved;",
            "Compare with HEAD;Select for Compare;Copy Name;Copy Git Relative Path;Copy Path;-;Close Tab [Ctrl+W]"
        ),
    );
    close_menu(&tl(&w));
    // The editor panel left of the preview: the preview is right
    w.app.num_workspaces.set(1);
    w.app.current_ws.set(0);
    w.app.workspaces[0].editor_first.set(true);
    w.tab.mode.set(EDITOR_MODE_EMACS);
    SHOW(&w);
    let t = menu_text(&tl(&w));
    assert!(t.starts_with(concat!(
        "Move Left [Ctrl+Alt+Left];Move Down [Ctrl+Alt+Down];Move Up [Ctrl+Alt+Up];-;",
        "(Tab Mode);Notepad;*Emacs;Vim"
    )));
    close_menu(&tl(&w));
    // No notebook of its own: the target notebook's moves (the editor
    // panel's first notebook, one page, ed_nb below it)
    w.tab.nb.clear();
    SHOW(&w);
    let t = menu_text(&tl(&w));
    assert!(t.starts_with("Move Right [Ctrl+Alt+Right];Move Down [Ctrl+Alt+Down];-;(Tab Mode)"));
    close_menu(&tl(&w));
    // No notebook at all: no moves
    let preview = notebook(w.app);
    w.app.notebook.clear();
    editor_box(&w).set_visible(false);
    SHOW(&w);
    let t = menu_text(&tl(&w));
    assert!(t.starts_with("(Tab Mode);Notepad;*Emacs;Vim;-;"));
    close_menu(&tl(&w));
    w.app.notebook.set(Some(preview.upcast_ref()));
    editor_box(&w).set_visible(true);
    // A lone page of an editor notebook moving away from the preview, no neighbour: not offered
    w.tab.nb.set(Some(w.ed_nb.upcast_ref()));
    w.ed_nb.remove_page(Some(1));
    remove_up_neighbor(&mut w);
    wait_allocated(&w.ed_nb);
    SHOW(&w);
    let t = menu_text(&tl(&w));
    assert!(t.starts_with("Move Right [Ctrl+Alt+Right];-;(Tab Mode)"));
    close_menu(&tl(&w));
    world_free(w);

    // Outside a work tree: no HEAD nor relative path
    let w = world_new(false, EDITOR_MODE_NOTEPAD);
    SHOW(&w);
    assert_menu(
        &tl(&w),
        concat!(
            "Move Left [Ctrl+Alt+Left];-;(Tab Mode);*Notepad;Emacs;Vim;-;Line Numbers [Ctrl+Alt+N];Wrap Lines;-;",
            "Split Right;Split Down;-;Reload from Disk;Select for Compare;Copy Name;Copy Path;-;Close Tab [Ctrl+W]"
        ),
    );
    close_menu(&tl(&w));
    // A remote file: Compare with HEAD when the explorer's Git state covers it
    set_path(&w, "/virtual/tab-menu/src/x.c");
    SHOW(&w);
    let t = menu_text(&tl(&w));
    assert!(!t.contains("Compare with HEAD"));
    close_menu(&tl(&w));
    git_state_put(
        &w.app.ext,
        Some(git_state_make(Default::default(), Some(b"/virtual/tab-menu"), false, 0, 0, None).into()),
    );
    SHOW(&w);
    let t = menu_text(&tl(&w));
    assert!(t.contains("Reload from Disk;Compare with HEAD;Select for Compare;Copy Name;Copy Path;-;"));
    close_menu(&tl(&w));
    // Not remote: the Git state alone does not offer it
    set_path(&w, "/elsewhere/tab-menu/x.c");
    git_state_put(&w.app.ext, None);
    git_state_put(
        &w.app.ext,
        Some(git_state_make(Default::default(), Some(b"/elsewhere/tab-menu"), false, 0, 0, None).into()),
    );
    SHOW(&w);
    let t = menu_text(&tl(&w));
    assert!(!t.contains("Compare with HEAD"));
    close_menu(&tl(&w));
    // A buffer: no file items
    w.tab.is_buffer.set(true);
    SHOW(&w);
    assert_menu(
        &tl(&w),
        concat!(
            "Move Left [Ctrl+Alt+Left];-;(Tab Mode);*Notepad;Emacs;Vim;-;Line Numbers [Ctrl+Alt+N];Wrap Lines;-;",
            "Split Right;Split Down;-;Close Tab [Ctrl+W]"
        ),
    );
    close_menu(&tl(&w));
    world_free(w);
}

fn tab_menu_actions() {
    if no_display() {
        return;
    }
    let mut w = world_new(true, EDITOR_MODE_NOTEPAD);
    editor_modes_init_tab(w.app, &w.tab); // its modes' state: the modes switch
    append(&w.ed_nb, &label_new("2"), None);
    add_up_neighbor(&mut w);
    let items: [(&str, &str); 9] = [
        ("Split Right", ""),
        ("Split Down", ""),
        ("Line Numbers", ""),
        ("Wrap Lines", ""),
        ("Emacs", ""),
        ("Vim", ""),
        ("Notepad", ""),
        ("Select for Compare", ""),
        ("Compare with HEAD", "[diff main.c (HEAD)|main.c (HEAD)|main.c (Working Tree)|+1  -0  · 1 hunk||disk text]"),
    ];
    for (i, (item, ev)) in items.iter().enumerate() {
        let numbers = diff_gutter::line_numbers(&view(&w.tab));
        SHOW(&w);
        click(&tl(&w), item);
        take_diffs(&w);
        events_are(ev);
        if i == 7 {
            // Select for Compare: the file selected, noticed
            assert_eq!(diff_tab_selected_for_compare(w.app), w.tab.path.get());
            assert_eq!(notice(w.app).as_deref(), Some("Selected “main.c” for compare"));
        }
        if i <= 1 {
            // A split (the real editor_split_tab()): a second view of the
            // file in a notebook of its own, right of or below ed_nb; closed
            assert_eq!(editors_len(w.app), 2);
            let twin = list_tabs(&w.app.editors).last().unwrap().clone();
            assert_eq!(text(&twin.path).as_deref(), text(&w.tab.path).as_deref());
            assert_eq!(twin.buffer.get(), w.tab.buffer.get());
            let paned = parent(twin.nb.get().unwrap()).downcast::<Paned>().expect("a split");
            assert_eq!(paned.end_child(), twin.nb.get());
            assert_eq!(paned.orientation(), if i == 0 { Orientation::Horizontal } else { Orientation::Vertical });
            editor_close_tab(w.app, &twin);
            assert_eq!(editors_len(w.app), 1);
            wait_ms(20);
        }
        // Line Numbers: the view's numbers toggled (the real
        // editor_toggle_line_numbers())
        assert_eq!(diff_gutter::line_numbers(&view(&w.tab)), if i == 2 { !numbers } else { numbers });
        // The modes: the tab's (the real editor_set_tab_mode())
        if (4..=6).contains(&i) {
            assert_eq!(
                w.tab.mode.get(),
                if i == 4 {
                    EDITOR_MODE_EMACS
                } else if i == 5 {
                    EDITOR_MODE_VIM
                } else {
                    EDITOR_MODE_NOTEPAD
                }
            );
        }
        // Wrap Lines: the view's wrapping toggled (editor_mode_toggle_wrap)
        assert_eq!(view(&w.tab).wrap_mode(), if i >= 3 { WrapMode::WordChar } else { WrapMode::None });
    }
    // Copies: the notice says what
    SHOW(&w);
    click(&tl(&w), "Copy Name");
    assert_eq!(notice(w.app).as_deref(), Some("Copied “main.c”"));
    SHOW(&w);
    click(&tl(&w), "Copy Git Relative Path");
    assert_eq!(notice(w.app).as_deref(), Some("Copied “main.c”"));
    SHOW(&w);
    click(&tl(&w), "Copy Path");
    let expected = format!("Copied “{}”", w.in_repo);
    assert_eq!(notice(w.app).as_deref(), Some(expected.as_str()));
    // Update Preview (a renderable file): paused toggled (the real
    // editor_set_preview_paused())
    set_name(&w, Some("main.md"));
    w.tab.preview_paused.set(true);
    SHOW(&w);
    click(&tl(&w), "Update Preview");
    assert!(!w.tab.preview_paused.get());
    SHOW(&w);
    click(&tl(&w), "Update Preview");
    assert!(w.tab.preview_paused.get());
    events_are("");
    set_name(&w, Some("main.c"));
    // Minimap: this tab's toggled
    minimap_new(&w);
    minimap::set_view_enabled(&minimap_of(&w), true);
    SHOW(&w);
    click(&tl(&w), "Minimap");
    assert!(!minimap::view_enabled(&minimap_of(&w)));
    SHOW(&w);
    click(&tl(&w), "Minimap");
    assert!(minimap::view_enabled(&minimap_of(&w)));
    // Compare with Saved, with HEAD on a modified buffer, with the selected file
    buffer(&w.tab).set_modified(true);
    SHOW(&w);
    click(&tl(&w), "Compare with Saved");
    take_diffs(&w);
    events_are("[diff main.c (Saved ↔ Buffer)|main.c (Saved)|main.c (Buffer)|+1  -1  · 1 hunk|disk text|buffer text]");
    set_name(&w, None);
    SHOW(&w);
    click(&tl(&w), "Compare with Saved");
    take_diffs(&w);
    let ev = events_now();
    assert!(ev.starts_with("[diff /"));
    assert!(ev.contains("/repo/main.c (Saved)|/"));
    assert!(ev.ends_with("|disk text|buffer text]"));
    events_clear();
    SHOW(&w);
    click(&tl(&w), "Compare with HEAD");
    take_diffs(&w);
    events_are("[diff main.c (HEAD)|main.c (HEAD)|main.c (Buffer)|+1  -0  · 1 hunk||buffer text]");
    select_compare(Some(&w.outside));
    SHOW(&w);
    click(&tl(&w), "Compare with “notes.txt”");
    take_diffs(&w);
    let both = format!("[diff notes.txt ↔ main.c|{}|{}|+1  -1  · 1 hunk|notes|disk text]", w.outside, w.in_repo);
    events_are(&both);
    // Saved file gone: nothing
    let _ = std::fs::remove_file(&w.in_repo);
    SHOW(&w);
    click(&tl(&w), "Compare with Saved");
    take_diffs(&w);
    events_are("");
    // Reload from Disk: the buffer reads the file again
    set_contents(&w.in_repo, "new disk\n");
    buffer(&w.tab).set_modified(false);
    SHOW(&w);
    click(&tl(&w), "Reload from Disk");
    assert_eq!(tab_text(&w.tab), "new disk"); // the reload drops the last newline
                                              // Close Tab: the real editor_close_tab(), its page gone
    buffer(&w.tab).set_modified(false);
    let page = w.tab.container.get().unwrap();
    assert!(w.ed_nb.page_num(&page).is_some());
    SHOW(&w);
    click(&tl(&w), "Close Tab");
    assert!(w.app.editors.borrow().is_empty());
    assert!(w.ed_nb.page_num(&page).is_none());
    events_are("");
    world_free(w);
}

/// The four moves, each from ed_nb with two pages and a neighbour up (one
/// page; the preview to the left)
fn tab_menu_moves() {
    if no_display() {
        return;
    }
    const MOVES: [&str; 4] = ["Move Right", "Move Left", "Move Up", "Move Down"];
    for (i, mv) in MOVES.iter().enumerate() {
        let mut w = world_new(true, EDITOR_MODE_NOTEPAD);
        let other = label_new("2");
        append(&w.ed_nb, &other, None);
        add_up_neighbor(&mut w);
        let page = w.tab.container.get().unwrap();
        SHOW(&w);
        click(&tl(&w), mv);
        events_are("");
        let nb = w.tab.nb.get().and_downcast::<Notebook>().unwrap();
        assert!(is_tab(w.app.last_focused(), &w.tab));
        assert_eq!(nb.tab_label(&page), w.tab.tab_label.get());
        assert!(nb.tab_is_reorderable(&page));
        assert!(nb.tab_is_detachable(&page));
        assert_current_in(&page, &nb);
        assert_current_in(&other, &w.ed_nb); // left alone in ed_nb
        assert!(visible(editor_box(&w)));
        if i == 1 {
            // toward the preview: into it
            assert!(same(&nb, &notebook(w.app)));
            assert_eq!(nb.page_num(&page), Some(1));
        } else if i == 2 {
            // the neighbour
            assert_eq!(Some(&nb), w.up_nb.as_ref());
        } else {
            // ed_nb split: the new notebook right of it, or below
            let paned = parent(&nb).downcast::<Paned>().expect("a split");
            assert_eq!(parent(&paned), editor_box(&w));
            assert_eq!(paned.start_child().as_ref(), Some(w.ed_nb.upcast_ref()));
            assert_eq!(paned.end_child().as_ref(), Some(nb.upcast_ref()));
            assert_eq!(paned.orientation(), if i == 0 { Orientation::Horizontal } else { Orientation::Vertical });
            assert_eq!(nb.widget_name(), "editor-notebook");
            assert_eq!(nb.group_name().as_deref(), Some("editor-tabs"));
        }
        world_free(w);
    }
}

/// on_close() / on_extra() of the menus: logged
fn closing() -> EditorPageCloseFunc {
    Rc::new(|child| events_push(&format!("[on_close {}]", child.widget_name())))
}

fn extra() -> EditorPageCloseFunc {
    Rc::new(|child| events_push(&format!("[on_extra {}]", child.widget_name())))
}

fn events_push(s: &str) {
    EVENTS.with(|e| e.borrow_mut().push_str(s));
}

fn minimap_new(w: &World) {
    let map = minimap::new_for_view(&view(&w.tab), "editor").upcast();
    w.tab.minimap.set(Some(&map));
    w.minimap.replace(Some(map));
}

fn minimap_of(w: &World) -> Widget {
    w.tab.minimap.get().expect("a minimap")
}

fn page_menu() {
    if no_display() {
        return;
    }
    let w = world_new(true, EDITOR_MODE_NOTEPAD);
    // A movable page alone in ed_nb (the editor tab gone)
    let child = label_new("p");
    child.set_widget_name("page");
    page_set_movable(child.upcast_ref());
    append(&w.ed_nb, &child, Some(&label_new("p")));
    w.ed_nb.remove_page(Some(0));
    w.app.editors.borrow_mut().clear();
    let target = label_new("target");
    parent(editor_box(&w)).downcast::<gtk4::Box>().unwrap().append(&target);
    wait_allocated(&target);
    let (child, target) = (child.upcast_ref::<Widget>(), target.upcast_ref::<Widget>());
    editor_page_show_context_menu(w.app, child, target, Some(closing()));
    assert_menu(target, "Move Left [Ctrl+Alt+Left];-;Close Tab [Ctrl+W]");
    click(target, "Close Tab");
    events_are("[on_close page]");
    // No close: no Close Tab
    editor_page_show_context_menu(w.app, child, target, None);
    assert_menu(target, "Move Left [Ctrl+Alt+Left]");
    close_menu(target);
    // An extra item first
    editor_page_show_context_menu_extra(w.app, child, target, Some(closing()), "Extra", extra());
    assert_menu(target, "Extra;-;Move Left [Ctrl+Alt+Left];-;Close Tab [Ctrl+W]");
    click(target, "Extra");
    events_are("[on_extra page]");
    // Outside the editor box (the terminal panel), in no notebook: no moves
    let outside = &w.outside_nb.nth_page(Some(0)).unwrap();
    outside.set_widget_name("out");
    editor_page_show_context_menu_extra(w.app, outside, target, Some(closing()), "Extra", extra());
    assert_menu(target, "Extra;-;Close Tab [Ctrl+W]");
    close_menu(target);
    let loose = &label_new("loose").upcast::<Widget>();
    editor_page_show_context_menu(w.app, loose, target, Some(closing()));
    assert_menu(target, "Close Tab [Ctrl+W]");
    close_menu(target);
    // Move Left: into the preview notebook; ed_nb left empty goes, the
    // editor panel hides
    editor_page_show_context_menu(w.app, child, target, Some(closing()));
    click(target, "Move Left");
    assert_current_in(child, &notebook(w.app));
    assert_eq!(notebook(w.app).n_pages(), 2);
    assert!(editor_box(&w).first_child().is_none());
    assert!(!visible(editor_box(&w)));
    assert!(notebook(w.app).tab_is_detachable(child));
    // The preview notebook: away from the preview's side only, each into a
    // notebook of the editor panel (made when there is none), the preview
    // back on its first page
    const MOVES: [&str; 3] = ["Move Up", "Move Down", "Move Right"];
    let mut panel_nb = None;
    for mv in MOVES {
        notebook(w.app).set_current_page(Some(1));
        editor_page_show_context_menu(w.app, child, target, Some(closing()));
        assert_menu(
            target,
            "Move Right [Ctrl+Alt+Right];Move Down [Ctrl+Alt+Down];Move Up [Ctrl+Alt+Up];-;Close Tab [Ctrl+W]",
        );
        click(target, mv);
        let nb = w.app.editor_notebook.get().and_downcast::<Notebook>().expect("a notebook");
        assert_eq!(panel_nb.get_or_insert_with(|| nb.clone()), &nb); // made once
        assert_eq!(parent(&nb), editor_box(&w));
        assert_current_in(child, &nb);
        assert!(visible(editor_box(&w)));
        assert_eq!(notebook(w.app).current_page(), Some(0));
        move_page(w.app, child, &notebook(w.app), -1);
        assert_current_in(child, &notebook(w.app));
    }
    events_are("");
    world_free(w);
}

fn emit_click(label: &Widget, button: u32, signal: &str) {
    let clicks = controllers::<GestureClick>(label).into_iter().filter(|c| c.button() == button).collect::<Vec<_>>();
    assert_eq!(clicks.len(), 1);
    clicks[0].emit_by_name::<()>(signal, &[&1i32, &3.0f64, &4.0f64]);
}

fn label_clicks() {
    if no_display() {
        return;
    }
    let w = world_new(true, EDITOR_MODE_NOTEPAD);
    editor_tab_label_connect(&w.tab);
    emit_click(&tl(&w), gdk::BUTTON_SECONDARY, "pressed");
    assert!(popover_of(&tl(&w)).is_some());
    close_menu(&tl(&w));
    assert!(w.app.last_focused().is_none());
    emit_click(&tl(&w), gdk::BUTTON_PRIMARY, "pressed");
    assert!(is_tab(w.app.last_focused(), &w.tab));
    wait_ms(20);
    assert!(view(&w.tab).has_focus());
    events_are("");
    // No app: nothing
    w.tab.app.set(None);
    emit_click(&tl(&w), gdk::BUTTON_MIDDLE, "released");
    emit_click(&tl(&w), gdk::BUTTON_SECONDARY, "pressed");
    assert!(popover_of(&tl(&w)).is_none());
    assert!(!w.app.editors.borrow().is_empty());
    w.tab.app.set(Some(w.app));
    // The middle button released: closed (the real editor_close_tab())
    emit_click(&tl(&w), gdk::BUTTON_MIDDLE, "pressed");
    assert!(!w.app.editors.borrow().is_empty());
    emit_click(&tl(&w), gdk::BUTTON_MIDDLE, "released");
    assert!(w.app.editors.borrow().is_empty());
    events_are("");
    world_free(w);
}
