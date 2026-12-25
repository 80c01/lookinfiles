//! editor_vim: the status line and command line built, activate /
//! deactivate / free, the mode badge and its classes, showcmd, Replace's
//! overwrite, the echo area, the getters, the claimed keys, the :set
//! options of the view (number, colorcolumn, wrap), the file commands
//! (write, update, saveas, wq / x, quit, split, only, edit, tabnext), the
//! command line entry (Tab completion, history, Ctrl+R, Ctrl+U, Escape,
//! BackSpace, losing the focus), the Ctrl+W window commands, the engine
//! shared by the views of a split file, the scrolls (Ctrl+E / Ctrl+Y, zt /
//! zb, H / L). The editor and editor_modes (Rust) are real: saves and save
//! as write the file (the files-changed event seen), a close asks for a
//! modified file (answered Cancel), splits make a second view (closed),
//! :only closes the other views, :set number toggles the view's numbers, :e
//! opens through the open hook, :tabnext steps the tab's notebook.

use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::editor::{is_tab, list_push, list_remove, list_tabs, source_buffer, tab_new, view};
use crate::support::gui::{all_of, buffer_text, children, first, focus, focus_in, label_text, parent, to};
use crate::support::mode_state::{part, Planted};
use crate::support::{iterate, set_contents, setenv, skip, text, tmp_dir, wait_for, Suite};
use glib::{self, ControlFlow};
use gtk4::gdk::ffi as gd;
use gtk4::prelude::*;
use gtk4::{
    Adjustment, Align, Entry, Image, Label, Notebook, Orientation, Paned, ScrolledWindow, TextBuffer, TextIter,
    TextView, Widget, Window, WrapMode,
};
use lookin::core::app_events::{
    app_events_subscribe, APP_EVENT_FILES_CHANGED, APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_FOCUS_PREV_PANEL,
};
use lookin::core::app_types::{App, Tab};
use lookin::editor::editor::{self, editor_close_tab, editor_set_open_hook};
use lookin::editor::editor_defs::{tab_buffer, EDITOR_MODE_VIM};
use lookin::editor::editor_modes_private::{mode_state_take, EditorModeState};
use lookin::editor::editor_vim::*;
use lookin::editor::editor_watch::{editor_watch_free, editor_watch_record, editor_watch_retarget};
use lookin::gtk_glue::get_data_ptr;
use lookin::vim::vim_engine::{reset as engine_reset, VimEngine, VimOptions};
use lookin::vim::vim_engine_ex::cmdline_cancel;
use lookin::widgets::dialog::{dismiss_top, is_open, window_overlay_new};
use lookin::widgets::{color_column, diff_gutter};
use std::cell::RefCell;
use std::ffi::c_int;
use std::rc::Rc;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "editor_vim",
    display: true,
    cases: &[
        ("vimrc", vimrc), // first: it is read once
        ("build", build),
        ("modes", modes),
        ("echo", echo),
        ("getters", getters),
        ("set", set),
        ("files", files),
        ("named_files", named_files),
        ("all_tabs", all_tabs),
        ("cmdline", cmdline),
        ("window_keys", window_keys),
        ("shared", shared),
        ("scroll", scroll),
        ("wildmenu", wildmenu),
        ("cmdline_text", cmdline_text),
        ("disk_changed", disk_changed),
    ],
    init: Some(init),
    ..Suite::BASE
};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    static THE_WORLD: RefCell<Option<Rc<World>>> = const { RefCell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let config = tmp_dir("lookin-vim-XXXXXX");
    std::fs::create_dir(config.join("lookinfiles")).unwrap();
    set_contents(config.join("lookinfiles/vimrc"), "nnoremap \\t x\nautocmd x\nset timeoutlen=20\ninoremap jk <Esc>\n");
    setenv("XDG_CONFIG_HOME", config.to_str().unwrap());
    editor_set_open_hook(Some(on_open));
    glib::timeout_add_local(Duration::from_millis(5), answer_close); // kept for the run
}

fn events_push(s: &str) {
    EVENTS.with(|e| e.borrow_mut().push_str(s));
}

fn events_clear() {
    EVENTS.with(|e| e.borrow_mut().clear());
}

#[track_caller]
fn events_are(expected: &str) {
    EVENTS.with(|e| {
        assert_eq!(*e.borrow(), expected);
        e.borrow_mut().clear();
    });
}

fn on_open(_app: App, name: Option<&[u8]>, full: &[u8], _dedicated: bool) -> bool {
    let name = String::from_utf8_lossy(name.unwrap_or(b"(null)"));
    events_push(&format!("[open {name} {}]", String::from_utf8_lossy(full)));
    true
}

/// A save by the real editor_save_current_force(): the files changed
fn on_files_changed(app: App) {
    events_push(&format!("[save {}]", tab_id(app.last_focused().as_ref())));
}

fn on_next_panel(_app: App) {
    events_push("[next panel]");
}

fn on_prev_panel(_app: App) {
    events_push("[prev panel]");
}

/// Two views of one buffer (a split file): the second only when asked
struct World {
    app: App,
    buffer: TextBuffer,
    tab: [Tab; 3],
    st: [Planted; 3],
    /// the views made: their boxes, their tab labels (held for the tabs)
    views: RefCell<Vec<(gtk4::Box, gtk4::Box)>>,
    bx: gtk4::Box,
    win: Window,
    path: Option<&'static str>,
}

fn the_world() -> Option<Rc<World>> {
    THE_WORLD.with_borrow(Clone::clone)
}

fn tab_id(tab: Option<&Tab>) -> &'static str {
    let Some((w, tab)) = the_world().zip(tab) else { return "?" };
    let own = w.tab.iter().position(|t| Rc::ptr_eq(t, tab));
    own.map_or("?", |i| ["t0", "t1", "t2"][i])
}

/// The cursor of the tab's engine
fn vim_cursor_get(t: &Tab) -> TextIter {
    vim_cursor(t).expect("the tab has its engine")
}

fn add_view(w: &World, window: bool) {
    let i = w.views.borrow().len();
    let (t, st) = (&w.tab[i], &w.st[i]);
    t.name.set(Some(b"a.txt"));
    set_path(t, w.path);
    t.mode.set(EDITOR_MODE_VIM);
    st.plant(t);
    t.buffer.set(Some(&w.buffer));
    let view = TextView::with_buffer(&w.buffer);
    t.view.set(Some(view.upcast_ref()));
    // the view's own cursor, as editor_view_build() keeps it (a split's
    // view closed gives it back)
    let start = w.buffer.start_iter();
    t.view_insert.set(Some(&w.buffer.create_mark(None, &start, false)));
    t.view_bound.set(Some(&w.buffer.create_mark(None, &start, false)));
    let scroll = ScrolledWindow::new();
    scroll.set_child(Some(&view));
    scroll.set_size_request(300, 80);
    t.scroll.set(Some(scroll.upcast_ref()));
    let holder = gtk4::Box::new(Orientation::Vertical, 0);
    holder.append(&color_column::wrap(&scroll, &view));
    t.window.set(window.then_some(holder.upcast_ref()));
    let tab_label = tab_label_new();
    t.tab_label.set(Some(tab_label.upcast_ref()));
    st.edit(|s| {
        s.tab = Rc::downgrade(t);
        s.app = Some(w.app);
        vim_build_ui(t, s);
    });
    w.bx.append(&holder);
    w.bx.append(&part!(st.vim_box));
    w.views.borrow_mut().push((holder, tab_label));
    list_push(&w.app.editors, t);
}

/// The label of a tab: its icon, its name
fn tab_label_new() -> gtk4::Box {
    let l = gtk4::Box::new(Orientation::Horizontal, 0);
    l.append(&Image::new());
    l.append(&Label::new(None));
    l
}

/// The box of the view number i
fn holder(w: &World, i: usize) -> gtk4::Box {
    w.views.borrow()[i].0.clone()
}

fn world_new(path: Option<&'static str>, text: &str) -> Rc<World> {
    let app = app_new();
    app.base_dir.set(Some(b"/base"));
    app_events_subscribe(app, APP_EVENT_FOCUS_NEXT_PANEL, Some(on_next_panel));
    app_events_subscribe(app, APP_EVENT_FOCUS_PREV_PANEL, Some(on_prev_panel));
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(on_files_changed));
    let win = Window::new();
    app.window.set(Some(&win));
    let bx = gtk4::Box::new(Orientation::Vertical, 0);
    win.set_child(Some(&window_overlay_new(Some(bx.upcast_ref()))));
    let buffer = source_buffer(); // a split's view shares it
    buffer.set_text(text);
    buffer.place_cursor(&buffer.start_iter());
    buffer.set_modified(false);
    let w = Rc::new(World {
        app,
        buffer: buffer.upcast(),
        tab: std::array::from_fn(|_| tab_new(app, None)),
        st: std::array::from_fn(|_| Planted::new()),
        views: Default::default(),
        bx,
        win,
        path,
    });
    THE_WORLD.set(Some(w.clone()));
    add_view(&w, true);
    w.win.present();
    events_clear();
    w
}

fn in_panel(w: &World) -> Notebook {
    w.win.set_default_size(1000, 700);
    let panel = gtk4::Box::new(Orientation::Vertical, 0);
    w.app.editor_box.set(Some(panel.upcast_ref()));
    w.bx.prepend(&panel);
    let nb = Notebook::new();
    panel.append(&nb);
    let page = holder(w, 0);
    w.bx.remove(&page);
    nb.append_page(&page, None::<&Widget>);
    w.tab[0].container.set(Some(page.upcast_ref()));
    w.tab[0].nb.set(Some(nb.upcast_ref()));
    nb
}

fn made_view(w: &World) -> Option<Tab> {
    list_tabs(&w.app.editors).into_iter().find(|t| !w.tab.iter().any(|own| Rc::ptr_eq(own, t)))
}

/// The mappings of the vimrc; a key that may start one waits, then is typed
fn vimrc() {
    if no_display() {
        return;
    }
    let w = &world_new(None, "abc");
    let t = w.tab[0].clone();
    vim_activate(&t);
    echo_is(w, "vimrc, line 2: not supported: autocmd", true);
    let typed = |keys: &str| {
        for c in keys.chars() {
            assert_ne!(vim_handle_key(&t, c as u32, 0), 0, "{c}");
        }
    };
    let buffer = tab_buffer(&t).unwrap();
    let text = || buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
    typed("\\t");
    assert_eq!(text(), "bc");
    typed("ij");
    assert_eq!(text(), "bc");
    while text() == "bc" {
        glib::MainContext::default().iteration(true);
    }
    assert_eq!(text(), "jbc");
    typed("jk");
    assert_eq!(text(), "jbc");
    typed("x");
    assert_eq!(text(), "bc");
    world_free(w);
}

fn world_free(w: &World) {
    while let Some(t) = made_view(w) {
        editor_close_tab(w.app, &t);
    }
    editor_watch_free(w.app); // (save as watches the file)
    let made = w.views.borrow().len();
    for t in &w.tab[..made] {
        vim_free(t);
    }
    THE_WORLD.set(None); // (no dialog to answer any more)
    w.win.destroy();
    while iterate(false) {}
    w.app.editors.borrow_mut().clear();
    w.app.base_dir.clear();
}

/// The tab now dir/name, written with text and not modified; the file removed
#[track_caller]
fn saved_as(w: &World, dir: &std::path::Path, name: &str, expected: &str) {
    let path = dir.join(name).to_string_lossy().into_owned();
    assert_eq!(std::fs::read_to_string(&path).expect("written"), expected);
    assert_eq!(text(&w.tab[0].path).as_deref(), Some(path.as_str()));
    assert_eq!(text(&w.tab[0].name).as_deref(), Some(name));
    assert!(!w.buffer.is_modified());
    let _ = std::fs::remove_file(&path);
}

fn key_on(w: &World, i: usize, keyval: i32, mods: gd::GdkModifierType) -> bool {
    vim_handle_key(&w.tab[i], keyval as u32, mods) != 0
}

fn key(w: &World, keyval: i32, mods: gd::GdkModifierType) -> bool {
    key_on(w, 0, keyval, mods)
}

fn keys(w: &World, s: &str) {
    for b in s.bytes() {
        key(w, b as i32, 0); // (ASCII: its own key value)
    }
}

fn idle() {
    while iterate(false) {}
    let Some(w) = the_world() else { return };
    let Some(twin) = made_view(&w) else { return };
    assert_eq!(twin.buffer.get().as_ref(), Some(&w.buffer));
    let nb = twin.nb.get();
    let paned = to::<Paned>(parent(nb.as_ref().unwrap()));
    assert_eq!(paned.end_child(), nb);
    let side = if paned.orientation() == Orientation::Horizontal { "right" } else { "down" };
    events_push(&format!("[split t0 {side}]"));
    editor_close_tab(w.app, &twin);
    assert!(made_view(&w).is_none());
    while iterate(false) {}
}

fn answer_close() -> ControlFlow {
    const END: &str = " has unsaved changes. Close anyway?";
    if let Some(w) = the_world().filter(|w| is_open(&w.win)) {
        let labels = all_of::<Label>(&w.win);
        let name = labels.iter().find_map(|l| l.text().strip_suffix(END).map(str::to_string)).expect("the question");
        events_push(&format!("[close {name}]"));
        dismiss_top(&w.win);
    }
    ControlFlow::Continue
}

fn idle_asking(w: &World) {
    let t = &w.tab[0];
    let modified = w.buffer.is_modified();
    let is_buffer = t.is_buffer.get();
    let editors = w.app.editors.take();
    if editors.iter().any(|e| Rc::ptr_eq(e, t)) {
        list_push(&w.app.editors, t);
    }
    w.buffer.set_modified(true);
    t.is_buffer.set(false);
    wait_for(Duration::from_secs(2), || EVENTS.with(|e| e.borrow().contains("[close ")));
    while iterate(false) {}
    *w.app.editors.borrow_mut() = editors;
    t.is_buffer.set(is_buffer);
    w.buffer.set_modified(modified);
}

fn label(l: Label) -> String {
    label_text(l)
}

fn has_class(w: impl IsA<Widget>, class: &str) -> bool {
    w.has_css_class(class)
}

fn visible(w: impl IsA<Widget>) -> bool {
    w.get_visible()
}

#[track_caller]
fn echo_is(w: &World, text: &str, error: bool) {
    let st = &w.st[0];
    let l = part!(st.vim_cl_echo);
    assert_eq!(l.text(), text);
    assert_eq!(has_class(l, "vim-message-error"), error);
}

#[track_caller]
fn text_is(w: &World, expected: &str) {
    assert_eq!(buffer_text(&w.buffer, true), expected);
}

fn replace_text(w: &World, text: &str) {
    let (mut start, mut end) = w.buffer.bounds();
    w.buffer.delete(&mut start, &mut end);
    w.buffer.insert(&mut start, text);
}

fn insert_end(w: &World, text: &str) {
    w.buffer.insert(&mut w.buffer.end_iter(), text);
}

fn cursor(w: &World) -> c_int {
    w.buffer.iter_at_mark(&w.buffer.get_insert()).offset()
}

fn badge(w: &World) -> String {
    let st = &w.st[0];
    label(part!(st.vim_sl_mode))
}

/// The focus is on t0's view
fn view_focused(w: &World) -> bool {
    focus(&w.win) == w.tab[0].view.get()
}

fn cl_entry(w: &World) -> Entry {
    let st = &w.st[0];
    part!(st.vim_cl_entry)
}

fn entry_focused(w: &World) -> bool {
    focus_in(&w.win, cl_entry(w))
}

fn cl_key(w: &World, keyval: i32, mods: gd::GdkModifierType) -> bool {
    crate::support::gui::key(cl_entry(w), keyval, mods)
}

fn cl_type(w: &World, text: &str) {
    cl_entry(w).set_text(text);
}

fn cl_text(w: &World) -> String {
    cl_entry(w).text().into()
}

fn cl_pos(w: &World) -> c_int {
    cl_entry(w).position()
}

fn cl_activate(w: &World) {
    cl_entry(w).emit_activate();
}

/// ":" + the command + Enter
#[track_caller]
fn ex(w: &World, cmd: &str) {
    key(w, gd::GDK_KEY_colon, gd::GDK_SHIFT_MASK);
    assert!(visible(cl_entry(w)));
    cl_type(w, cmd);
    cl_activate(w);
    assert!(!visible(cl_entry(w)));
}

fn vecho(t: &Tab, msg: Option<&str>) {
    vim_echo(t, msg.unwrap_or_default());
}

fn vecho_error(t: &Tab, msg: &str) {
    vim_echo_error(t, msg);
}

/// The tab hosting the engine of t's buffer
fn host(t: &Tab) -> Tab {
    vim_host_tab(t).expect("a tab")
}

/// The engine of the tab number i is e
fn has_engine(w: &World, i: usize, e: &Rc<VimEngine>) -> bool {
    w.st[i].vim.as_ref().is_some_and(|v| Rc::ptr_eq(v, e))
}

/// Two tabs of one engine
fn same_engine(w: &World, a: usize, b: usize) -> bool {
    w.st[a].vim.as_ref().zip(w.st[b].vim.as_ref()).is_some_and(|(a, b)| Rc::ptr_eq(a, b))
}

// ---------------------------------------------------------------------------

fn build() {
    if no_display() {
        return;
    }
    let w = &world_new(None, "");
    let st = &w.st[0];
    // the status line in the window box, the command line in vim_box
    assert!(parent(part!(st.vim_statusline)) == holder(w, 0));
    assert!(parent(part!(st.vim_commandline)) == part!(st.vim_box));
    assert!(!visible(part!(st.vim_statusline)));
    assert!(has_class(part!(st.vim_statusline), "vim-statusline"));
    assert!(has_class(part!(st.vim_commandline), "vim-commandline"));
    assert_eq!(badge(w), "NORMAL");
    assert!(has_class(part!(st.vim_sl_mode), "vim-mode-badge"));
    assert!(has_class(part!(st.vim_sl_mode), "vim-mode-normal"));
    assert_eq!(part!(st.vim_sl_mode).width_chars(), 9);
    assert_eq!(label(part!(st.vim_sl_file)), "a.txt");
    assert!(part!(st.vim_sl_file).hexpands());
    assert!(has_class(part!(st.vim_sl_showcmd), "vim-showcmd"));
    assert_eq!(part!(st.vim_sl_showcmd).width_chars(), 10);
    assert_eq!(part!(st.vim_sl_showcmd).max_width_chars(), 10);
    assert_eq!(label(part!(st.vim_sl_ruler)), "  0% ☰    1/1 ㏑ :  1");
    assert!(has_class(part!(st.vim_sl_ruler), "vim-ruler-badge"));
    assert_eq!(part!(st.vim_sl_ruler).halign(), Align::End);
    assert!(!visible(part!(st.vim_wild_label)));
    assert_eq!(label(part!(st.vim_cl_prompt)), ":");
    assert!(!visible(part!(st.vim_cl_prompt)));
    assert!(!visible(part!(st.vim_cl_entry)));
    assert!(has_class(part!(st.vim_cl_entry), "vim-commandline-entry"));
    assert!(has_class(part!(st.vim_cl_entry), "flat"));
    assert!(visible(part!(st.vim_cl_echo)));
    // the order: mode, file, showcmd, info, ruler slot, wildmenu
    let order = children(part!(st.vim_statusline));
    assert!(order[0] == part!(st.vim_sl_mode));
    assert!(order[1] == part!(st.vim_sl_file));
    assert!(order[2] == part!(st.vim_sl_showcmd));
    assert!(order[3] == part!(st.vim_sl_info));
    assert!(order[5] == part!(st.vim_wild_label));
    assert!(st.vim.is_none());
    // no window box: the status line goes in vim_box, above the command line
    add_view(w, false);
    let s1 = &w.st[1];
    assert!(parent(part!(s1.vim_statusline)) == part!(s1.vim_box));
    assert!(first(part!(s1.vim_box)) == part!(s1.vim_statusline));
    // a tab without a name
    w.tab[1].name.clear();
    let mut st2 = EditorModeState { tab: Rc::downgrade(&w.tab[1]), ..Default::default() };
    vim_build_ui(&w.tab[1], &mut st2);
    assert_eq!(label(part!(st2.vim_sl_file)), "[No Name]");
    world_free(w);
}

fn modes() {
    if no_display() {
        return;
    }
    let w = &world_new(None, "one two\nthree");
    let st = &w.st[0];
    let t = w.tab[0].clone();
    let v = view(&t);
    v.set_overwrite(true);
    vim_activate(&t);
    assert!(st.vim.is_some());
    assert!(Rc::ptr_eq(&host(&t), &t));
    assert!(visible(part!(st.vim_statusline)));
    assert!(!v.overwrites());
    assert!(view_focused(w));
    assert_eq!(badge(w), "NORMAL");
    assert_ne!(st.emacs_block_on, 0);
    assert_eq!(vim_is_inserting(&t), 0);
    // Insert
    assert!(key(w, gd::GDK_KEY_i, 0));
    assert_eq!(badge(w), "INSERT");
    assert!(has_class(part!(st.vim_sl_mode), "vim-mode-insert"));
    assert!(has_class(part!(st.vim_sl_ruler), "vim-mode-insert"));
    assert!(!has_class(part!(st.vim_sl_mode), "vim-mode-normal"));
    assert!(!has_class(part!(st.vim_sl_ruler), "vim-mode-normal"));
    assert_ne!(vim_is_inserting(&t), 0);
    assert_eq!(st.emacs_block_on, 0);
    // Ctrl+O: Normal for one command, "(insert)" in the label
    key(w, gd::GDK_KEY_o, gd::GDK_CONTROL_MASK);
    assert_eq!(badge(w), "(INSERT)");
    assert!(has_class(part!(st.vim_sl_mode), "vim-mode-normal"));
    assert_eq!(vim_is_inserting(&t), 0);
    keys(w, "l"); // the command done: Insert again
    assert_eq!(badge(w), "INSERT");
    // Ctrl+O i: Insert mode still labelled "(insert)"
    key(w, gd::GDK_KEY_o, gd::GDK_CONTROL_MASK);
    keys(w, "i");
    assert_eq!(badge(w), "(INSERT)");
    assert!(has_class(part!(st.vim_sl_mode), "vim-mode-insert"));
    engine_reset(st.vim.as_ref().unwrap());
    keys(w, "i");
    assert_eq!(badge(w), "INSERT");
    key(w, gd::GDK_KEY_Escape, 0);
    assert_eq!(badge(w), "NORMAL");
    assert_ne!(st.emacs_block_on, 0);
    // Replace: overwrite in the view
    key(w, gd::GDK_KEY_R, gd::GDK_SHIFT_MASK);
    assert_eq!(badge(w), "REPLACE");
    assert!(has_class(part!(st.vim_sl_mode), "vim-mode-replace"));
    assert!(v.overwrites());
    assert_ne!(vim_is_inserting(&t), 0);
    key(w, gd::GDK_KEY_Escape, 0);
    assert!(!v.overwrites());
    // Visual modes
    key(w, gd::GDK_KEY_v, 0);
    assert_eq!(badge(w), "VISUAL");
    assert!(has_class(part!(st.vim_sl_mode), "vim-mode-visual"));
    key(w, gd::GDK_KEY_V, gd::GDK_SHIFT_MASK);
    assert_eq!(badge(w), "V-LINE");
    key(w, gd::GDK_KEY_v, gd::GDK_CONTROL_MASK);
    assert_eq!(badge(w), "V-BLOCK");
    assert!(has_class(part!(st.vim_sl_ruler), "vim-mode-visual"));
    key(w, gd::GDK_KEY_Escape, 0);
    // operator pending, showcmd
    keys(w, "2d");
    assert_eq!(badge(w), "O-PENDING");
    assert_eq!(label(part!(st.vim_sl_showcmd)), "2d");
    key(w, gd::GDK_KEY_Escape, 0);
    assert_eq!(label(part!(st.vim_sl_showcmd)), "");
    // recording
    keys(w, "qa");
    assert_eq!(label(part!(st.vim_sl_showcmd)), "recording @a  ");
    keys(w, "2");
    assert_eq!(label(part!(st.vim_sl_showcmd)), "recording @a  2");
    key(w, gd::GDK_KEY_Escape, 0);
    keys(w, "q");
    assert_eq!(label(part!(st.vim_sl_showcmd)), "");
    // command line
    key(w, gd::GDK_KEY_colon, gd::GDK_SHIFT_MASK);
    assert_eq!(badge(w), "COMMAND");
    assert!(has_class(part!(st.vim_sl_mode), "vim-mode-command"));
    assert!(entry_focused(w));
    assert!(visible(part!(st.vim_cl_prompt)));
    assert!(!visible(part!(st.vim_cl_echo)));
    // the engine leaving it by itself: the entry hides
    cmdline_cancel(st.vim.as_ref().unwrap());
    assert_eq!(badge(w), "NORMAL");
    assert!(!visible(part!(st.vim_cl_entry)));
    assert!(!visible(part!(st.vim_cl_prompt)));
    assert!(visible(part!(st.vim_cl_echo)));
    assert!(view_focused(w));
    // keys the engine does not take
    assert!(!key(w, gd::GDK_KEY_Shift_L, gd::GDK_SHIFT_MASK));
    assert!(!key(w, gd::GDK_KEY_F1, 0));
    // activate again: back to Normal
    key(w, gd::GDK_KEY_i, 0);
    vim_activate(&t);
    assert_eq!(badge(w), "NORMAL");
    // deactivate
    key(w, gd::GDK_KEY_R, gd::GDK_SHIFT_MASK);
    vim_deactivate(&t);
    assert!(st.vim.is_none());
    assert!(!visible(part!(st.vim_statusline)));
    assert!(!v.overwrites());
    assert!(!key(w, gd::GDK_KEY_x, 0));
    assert_eq!(vim_is_inserting(&t), 0);
    text_is(w, "one two\nthree");
    vim_deactivate(&t); // twice: nothing
    world_free(w);
}

fn echo() {
    if no_display() {
        return;
    }
    let w = &world_new(None, "abc");
    let st = &w.st[0];
    let t = w.tab[0].clone();
    st.edit(|s| s.diag_shown = 1);
    vecho(&t, Some("hello"));
    echo_is(w, "hello", false);
    assert_eq!(st.diag_shown, 0);
    assert_eq!(st.vim_echo_sticky, 0);
    vecho_error(&t, "E1: bad");
    echo_is(w, "E1: bad", true);
    vecho(&t, None);
    echo_is(w, "", false);
    // a diagnostic shown in the echo area loses its classes
    part!(st.vim_cl_echo).add_css_class("editor-diag-error");
    vecho(&t, Some("x"));
    assert!(!has_class(part!(st.vim_cl_echo), "editor-diag-error"));
    // a listing (several lines) stays until the next key
    vim_activate(&t);
    vecho(&t, Some("a\nb"));
    assert_ne!(st.vim_echo_sticky, 0);
    key(w, gd::GDK_KEY_l, 0);
    echo_is(w, "", false);
    assert_eq!(st.vim_echo_sticky, 0);
    vecho(&t, Some("one line"));
    key(w, gd::GDK_KEY_l, 0);
    echo_is(w, "one line", false);
    // the engine's messages
    keys(w, "u");
    echo_is(w, "Already at oldest change", true);
    keys(w, "n");
    echo_is(w, "E35: No previous regular expression", true);
    // a tab without mode state, a state without widgets
    mode_state_take(&t);
    vecho(&t, Some("ignored"));
    w.st[0].plant(&t);
    echo_is(w, "E35: No previous regular expression", true);
    let bare = Planted::new();
    bare.edit(|s| s.diag_shown = 1);
    bare.plant(&t);
    vecho(&t, Some("ignored"));
    assert_eq!(bare.diag_shown, 0);
    w.st[0].plant(&t);
    world_free(w);
}

fn getters() {
    if no_display() {
        return;
    }
    let w = &world_new(None, "abc def");
    let t = w.tab[0].clone();
    let ctrl = gd::GDK_CONTROL_MASK;
    assert_ne!(vim_autoread_enabled(&t), 0);
    assert_eq!(vim_fixeol_enabled(&t), 0);
    mode_state_take(&t);
    assert_ne!(vim_autoread_enabled(&t), 0);
    assert_eq!(vim_fixeol_enabled(&t), 0);
    assert_eq!(vim_is_inserting(&t), 0);
    assert_eq!(vim_claims_key(&t, gd::GDK_KEY_r as u32, ctrl), 0);
    assert_eq!(vim_cancel_pending(&t), 0);
    vim_deactivate(&t);
    vim_free(&t);
    w.st[0].plant(&t);
    // the cursor: the buffer's without an engine
    w.buffer.place_cursor(&w.buffer.iter_at_offset(7));
    assert!(vim_cursor(&t).is_none());
    mode_state_take(&t);
    assert!(vim_cursor(&t).is_none());
    w.st[0].plant(&t);
    // the engine's: Normal mode stays on the last character
    vim_activate(&t);
    assert_eq!(vim_cursor_get(&t).offset(), 6);
    keys(w, "0");
    assert_eq!(vim_cursor_get(&t).offset(), 0);
    // the options
    let engine = w.st[0].vim.clone().unwrap();
    let o = &engine.opt;
    o.set(VimOptions { autoread: 0, fixendofline: 1, ..o.get() });
    assert_eq!(vim_autoread_enabled(&t), 0);
    assert_ne!(vim_fixeol_enabled(&t), 0);
    o.set(VimOptions { autoread: 1, fixendofline: 0, ..o.get() });
    assert_ne!(vim_autoread_enabled(&t), 0);
    assert_eq!(vim_fixeol_enabled(&t), 0);
    // claimed keys: Ctrl+R always, Ctrl+T in Insert, Ctrl alone
    let claims = |k: i32, m: gd::GdkModifierType| vim_claims_key(&t, k as u32, m) != 0;
    assert!(claims(gd::GDK_KEY_r, ctrl));
    assert!(claims(gd::GDK_KEY_R, ctrl));
    assert!(!claims(gd::GDK_KEY_r, 0));
    assert!(!claims(gd::GDK_KEY_r, ctrl | gd::GDK_SHIFT_MASK));
    assert!(!claims(gd::GDK_KEY_r, ctrl | gd::GDK_ALT_MASK));
    assert!(!claims(gd::GDK_KEY_t, ctrl));
    assert!(!claims(gd::GDK_KEY_x, ctrl));
    keys(w, "i");
    assert!(claims(gd::GDK_KEY_t, ctrl));
    assert!(claims(gd::GDK_KEY_T, ctrl));
    assert!(!claims(gd::GDK_KEY_w, ctrl));
    key(w, gd::GDK_KEY_Escape, 0);
    keys(w, "R");
    assert!(claims(gd::GDK_KEY_t, ctrl));
    key(w, gd::GDK_KEY_Escape, 0);
    // cancel pending: the engine's keys, Ctrl+W
    assert_eq!(vim_cancel_pending(&t), 0);
    keys(w, "d");
    vecho(&t, Some("keep"));
    assert_ne!(vim_cancel_pending(&t), 0);
    echo_is(w, "", false);
    assert_eq!(w.st[0].vim_sl_showcmd.as_ref().unwrap().text(), "");
    keys(w, "x");
    text_is(w, "bc def"); // the d was dropped
    key(w, gd::GDK_KEY_w, ctrl);
    assert_ne!(w.st[0].vim_ctrl_w, 0);
    assert_ne!(vim_cancel_pending(&t), 0);
    assert_eq!(w.st[0].vim_ctrl_w, 0);
    echo_is(w, "", false);
    world_free(w);
}

fn set() {
    if no_display() {
        return;
    }
    let w = &world_new(None, "abc");
    let t = w.tab[0].clone();
    let v = view(&t);
    let numbers = || diff_gutter::line_numbers(&v);
    vim_activate(&t);
    // number: the line numbers are off in the view; toggled by the real
    // editor_toggle_line_numbers()
    diff_gutter::attach(&v, true);
    assert!(!numbers());
    ex(w, "set nu");
    assert!(numbers());
    ex(w, "set number"); // on: kept
    assert!(numbers());
    ex(w, "set nonu");
    assert!(!numbers());
    ex(w, "set nonumber");
    assert!(!numbers());
    ex(w, "set nu!");
    assert!(numbers());
    ex(w, "set number!");
    assert!(!numbers());
    ex(w, "set invnumber");
    assert!(numbers());
    ex(w, "set invnu");
    assert!(!numbers());
    ex(w, "set nu?");
    echo_is(w, "  nonumber", false);
    ex(w, "set number?");
    echo_is(w, "  nonumber", false);
    events_are("");
    // relativenumber
    use diff_gutter::{relative, Relative};
    for (set, shown, rel) in [
        ("rnu", true, Relative::Yes),
        ("nu", true, Relative::Hybrid),
        ("nonu", true, Relative::Yes),
        ("nornu", false, Relative::No),
        ("invrelativenumber", true, Relative::Yes),
        ("number", true, Relative::Hybrid),
        ("relativenumber!", true, Relative::No),
        ("nonumber", false, Relative::No),
    ] {
        ex(w, &format!("set {set}"));
        assert_eq!((numbers(), relative(&v)), (shown, rel), "{set}");
    }
    ex(w, "set rnu?");
    echo_is(w, "  norelativenumber", false);
    // colorcolumn
    ex(w, "set cc");
    echo_is(w, "  colorcolumn=", false);
    ex(w, "set cc=80");
    assert_eq!(color_column::get(&v), 80);
    ex(w, "set cc?");
    echo_is(w, "  colorcolumn=80", false);
    ex(w, "set colorcolumn=1000");
    assert_eq!(color_column::get(&v), 1000);
    ex(w, "set colorcolumn");
    echo_is(w, "  colorcolumn=1000", false);
    ex(w, "set colorcolumn?");
    echo_is(w, "  colorcolumn=1000", false);
    ex(w, "set cc=1");
    assert_eq!(color_column::get(&v), 1);
    const BAD: [&str; 5] = ["set cc=0", "set cc=1001", "set cc=abc", "set cc=5x", "set cc=-3"];
    for b in BAD {
        vecho(&t, Some(""));
        ex(w, b);
        echo_is(w, "E474: Invalid argument: colorcolumn (one column, 1 to 1000)", true);
        assert_eq!(color_column::get(&v), 1);
    }
    ex(w, "set cc=");
    assert_eq!(color_column::get(&v), 0);
    echo_is(w, "", false);
    // other names than cc: engine options
    ex(w, "set ccx");
    assert_eq!(color_column::get(&v), 0);
    ex(w, "set c=3");
    assert_eq!(color_column::get(&v), 0);
    // wrap
    ex(w, "set wrap");
    assert_eq!(v.wrap_mode(), WrapMode::WordChar);
    ex(w, "set nowrap");
    assert_eq!(v.wrap_mode(), WrapMode::None);
    ex(w, "set wrap!");
    assert_eq!(v.wrap_mode(), WrapMode::WordChar);
    ex(w, "set invwrap");
    assert_eq!(v.wrap_mode(), WrapMode::None);
    v.set_wrap_mode(WrapMode::Char);
    ex(w, "set wrap!");
    assert_eq!(v.wrap_mode(), WrapMode::None);
    // an engine option; an unknown one
    ex(w, "set noautoread");
    assert_eq!(vim_autoread_enabled(&t), 0);
    ex(w, "set nosuchoption");
    echo_is(w, "E518: Unknown option: nosuchoption", true);
    // line numbers shown
    diff_gutter::set_line_numbers(&v, 0);
    assert!(numbers());
    ex(w, "set nu");
    assert!(numbers());
    ex(w, "set nonu");
    assert!(!numbers());
    ex(w, "set nu!");
    assert!(numbers());
    ex(w, "set nu?");
    echo_is(w, "  number", false);
    events_are("");
    world_free(w);
}

fn set_path(t: &Tab, path: Option<&str>) {
    t.path.set(path.map(str::as_bytes));
}

/// gf and :e #: the file named, from the folder of the file and those above
/// in its project
fn named_files() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("test-vim-gf-XXXXXX");
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::create_dir_all(dir.join("src/sub")).unwrap();
    std::fs::create_dir_all(dir.join("inc.h")).unwrap(); // a folder: not a file
    for f in ["src/near.h", "src/sub/here.txt", "top.md"] {
        set_contents(dir.join(f), "x");
    }
    let d = dir.to_string_lossy().into_owned();
    let w = &world_new(None, "near.h top.md:1 inc.h");
    let t = w.tab[0].clone();
    set_path(&t, Some(&format!("{d}/src/sub/here.txt")));
    vim_activate(&t);
    let typed = |keys: &str| {
        for c in keys.chars() {
            assert_ne!(vim_handle_key(&t, c as u32, 0), 0, "{c}");
        }
    };
    let run_idles = || while iterate(false) {};
    typed("gf");
    events_are(""); // from the main loop
    run_idles();
    events_are(&format!("[open near.h {d}/src/near.h]"));
    typed("Wgf");
    run_idles();
    events_are(&format!("[open top.md {d}/top.md]"));
    typed("Wgf");
    echo_is(w, "E447: Can't find file \"inc.h\" in path", true);
    run_idles();
    events_are("");
    std::fs::remove_dir_all(&dir).unwrap();
}

fn files() {
    if no_display() {
        return;
    }
    let w = &world_new(None, "one\ntwo");
    let t = w.tab[0].clone();
    vim_activate(&t);
    // no file name
    ex(w, "w");
    echo_is(w, "E32: No file name", true);
    events_are("");
    let dir = tmp_dir("test-vim-XXXXXX");
    let d = dir.to_string_lossy().into_owned();
    ex(w, &format!("w {d}/new.txt"));
    events_are("[save ?]"); // (written by save as: the files changed)
    saved_as(w, &dir, "new.txt", "one\ntwo\n");
    ex(w, "saveas");
    echo_is(w, "E471: Argument required", true);
    ex(w, "saveas b.txt"); // by the file's folder
    events_are("[save ?]");
    saved_as(w, &dir, "b.txt", "one\ntwo\n");
    // with a path (the real save writes it)
    let a_path = dir.join("a.txt").to_string_lossy().into_owned();
    set_path(&t, Some(&a_path));
    editor_watch_retarget(&t); // (save as watched the file written)
    t.name.set(Some(b"a.txt"));
    t.final_break.set(None); // (set by the write: Vim's fixeol)
    w.app.set_last_focused(None);
    ex(w, "w");
    events_are("[save t0]");
    assert!(is_tab(w.app.last_focused(), &t));
    echo_is(w, "\"a.txt\" 2L, 8B written", false);
    assert_eq!(std::fs::read_to_string(&a_path).expect("written"), "one\ntwo\n");
    t.final_break.set(Some(c"\r\n"));
    ex(w, "w!");
    echo_is(w, "\"a.txt\" 2L, 9B written", false);
    events_are("[save t0]");
    t.final_break.set(None);
    // in a folder that does not exist: not written, the buffer still modified
    set_path(&t, Some("/nonexistent/dir/a.txt"));
    editor_watch_retarget(&t);
    w.buffer.set_modified(true);
    ex(w, "write");
    echo_is(w, "E212: Cannot open file for writing: /nonexistent/dir/a.txt", true);
    events_are("");
    set_path(&t, Some(&a_path));
    editor_watch_retarget(&t);
    ex(w, "wall");
    events_are("[save t0]");
    echo_is(w, "1 file written", false);
    ex(w, "wall"); // only what changed
    events_are("");
    echo_is(w, "0 files written", false);
    // update: only when modified
    ex(w, "update");
    events_are("");
    w.buffer.set_modified(true);
    ex(w, "update");
    events_are("[save t0]");
    // an empty file (no final line break: the write set one)
    replace_text(w, "");
    t.final_break.set(None);
    ex(w, "w");
    echo_is(w, "\"a.txt\" 0L, 0B written", false);
    events_are("[save t0]");
    replace_text(w, "x");
    w.buffer.set_modified(false);
    // quit: closed from the main loop (the real editor_close_tab(): it asks
    // for the buffer made modified meanwhile, answered Cancel)
    ex(w, "q");
    events_are("");
    idle_asking(w);
    events_are("[close a.txt]");
    w.buffer.set_modified(true);
    ex(w, "q");
    echo_is(w, "E37: No write since last change (add ! to override)", true);
    ex(w, "close");
    echo_is(w, "E37: No write since last change (add ! to override)", true);
    idle();
    events_are("");
    // a buffer tab (no file) closes
    t.is_buffer.set(true);
    let path = t.path.take();
    ex(w, "qall");
    idle_asking(w);
    events_are("[close a.txt]");
    t.path.set(path.as_deref());
    t.is_buffer.set(false);
    assert!(w.buffer.is_modified());
    ex(w, "q!");
    assert!(!w.buffer.is_modified());
    idle_asking(w);
    events_are("[close a.txt]");
    // closed in the meantime: nothing
    ex(w, "q");
    list_remove(&w.app.editors, &t);
    idle();
    events_are("");
    list_push(&w.app.editors, &t);
    // wq / x
    ex(w, "x");
    idle_asking(w);
    events_are("[close a.txt]");
    ex(w, "wq");
    idle_asking(w);
    events_are("[save t0][close a.txt]");
    w.buffer.set_modified(true);
    ex(w, "xit");
    idle_asking(w);
    events_are("[save t0][close a.txt]");
    w.buffer.set_modified(true);
    ex(w, "xall");
    idle_asking(w);
    events_are("[save t0][close a.txt]");
    ex(w, "wqall"); // (nothing left to save)
    idle_asking(w);
    events_are("[close a.txt]");
    // not written: not closed
    set_path(&t, Some("/nonexistent/dir/a.txt"));
    editor_watch_retarget(&t);
    w.buffer.set_modified(true);
    ex(w, "wq");
    idle_asking(w);
    events_are("");
    echo_is(w, "E212: Cannot open file for writing: /nonexistent/dir/a.txt", true);
    // a copy: the tab keeps its file, its changes are still unsaved
    let c_path = dir.join("c.txt");
    ex(w, &format!("wq {d}/c.txt"));
    idle();
    events_are("[save t0]"); // (the files changed)
    echo_is(w, "E37: No write since last change (add ! to override)", true);
    assert_eq!(std::fs::read_to_string(&c_path).expect("written"), "x\n");
    assert_eq!(text(&t.path).as_deref(), Some("/nonexistent/dir/a.txt"));
    assert!(w.buffer.is_modified());
    // an existing file is kept, but with !
    replace_text(w, "one\ntwo\nthree");
    for cmd in ["w", "2,3w", "saveas"] {
        ex(w, &format!("{cmd} {d}/c.txt"));
        echo_is(w, "E13: File exists (add ! to override)", true);
    }
    assert_eq!(std::fs::read_to_string(&c_path).expect("kept"), "x\n");
    events_are("");
    ex(w, &format!("w! {d}/c.txt"));
    echo_is(w, "\"c.txt\" 3L, 14B written", false);
    assert_eq!(std::fs::read_to_string(&c_path).expect("written"), "one\ntwo\nthree\n");
    // a part of the text
    for (range, text) in [("1,2", "one\ntwo\n"), ("2,3", "two\nthree\n"), ("3", "three\n"), ("%", "one\ntwo\nthree\n")]
    {
        ex(w, &format!("{range}w! {d}/c.txt"));
        assert_eq!(std::fs::read_to_string(&c_path).expect("written"), text, "{range}");
    }
    events_are("[save t0][save t0][save t0][save t0][save t0]");
    ex(w, "1w!");
    echo_is(w, "E140: Part of the text: name another file to write it to", true);
    ex(w, "w !cat"); // to a command, not a file
    echo_is(w, "one\ntwo\nthree", false);
    ex(w, "wq !cat");
    echo_is(w, "E492: :wq !command and :w >>file are not supported", true);
    events_are("");
    ex(w, &format!("wq! {d}/c.txt"));
    idle_asking(w);
    events_are("[save t0][close a.txt]");
    replace_text(w, "x");
    w.buffer.set_modified(true);
    let _ = std::fs::remove_file(&c_path);
    let _ = std::fs::remove_file(&a_path);
    let _ = std::fs::remove_dir(&dir);
    set_path(&t, Some("/nonexistent/dir/a.txt"));
    editor_watch_retarget(&t);
    // split (the real editor_split_tab(): t0's notebook in the editor panel)
    let nb = in_panel(w);
    ex(w, "split");
    events_are("");
    idle();
    events_are("[split t0 down]");
    ex(w, "vsplit");
    idle();
    events_are("[split t0 right]");
    ex(w, "split other.txt");
    echo_is(w, "E488: Trailing characters (the split view shows this file)", true);
    idle();
    events_are("");
    ex(w, "split");
    list_remove(&w.app.editors, &t);
    idle();
    events_are("");
    list_push(&w.app.editors, &t);
    // only (the real editor_close_other_views()): none; two views made by
    // the editor, closed
    vecho(&t, Some(""));
    ex(w, "only");
    events_are("");
    echo_is(w, "Already only one window", false);
    editor::add_view(w.app, &t, &nb);
    editor::add_view(w.app, &t, &nb);
    assert_eq!(w.app.editors.borrow().len() as u32, 3);
    grab(&t); // (the engine back in t0's view)
    w.app.set_last_focused(Some(&t));
    vecho(&t, Some(""));
    ex(w, "only");
    events_are("");
    echo_is(w, "", false);
    assert!(made_view(w).is_none());
    // edit
    w.buffer.set_modified(true);
    ex(w, "e");
    echo_is(w, "E37: No write since last change (add ! to override)", true);
    ex(w, "e other.txt");
    events_are("[open other.txt /nonexistent/dir/other.txt]");
    ex(w, "e sub/x.c");
    events_are("[open x.c /nonexistent/dir/sub/x.c]");
    ex(w, "e /abs/y.txt");
    events_are("[open y.txt /abs/y.txt]");
    set_path(&t, None);
    ex(w, "e z.txt");
    events_are("[open z.txt /base/z.txt]");
    // tabs: the notebook of the tab's page steps
    let nb = Notebook::new();
    for _ in 0..3 {
        nb.append_page(&Label::new(Some("p")), None::<&Widget>);
    }
    t.container.set(nb.nth_page(Some(1)).as_ref());
    nb.set_current_page(Some(1));
    ex(w, "tabnext");
    assert_eq!(nb.current_page(), Some(2));
    ex(w, "tabprevious");
    ex(w, "tabprevious");
    assert_eq!(nb.current_page(), Some(0));
    events_are("");
    t.container.clear();
    // unknown; known to the engine but not done here
    ex(w, "nosuch");
    echo_is(w, "E492: Not an editor command: nosuch", true);
    events_are("");
    vecho(&t, Some(""));
    ex(w, "enew");
    echo_is(w, "E492: Not an editor command", true);
    vecho(&t, Some(""));
    ex(w, "help");
    echo_is(w, "E492: Not an editor command", true);
    events_are("");
    world_free(w);
}

fn other_tab(app: App, path: Option<&str>, name: &str, text: &str) -> (Tab, TextBuffer, gtk4::Box) {
    let t = tab_new(app, path);
    t.name.set(Some(name.as_bytes()));
    let b = TextBuffer::new(None);
    b.set_text(text);
    b.set_modified(true);
    let l = tab_label_new();
    t.buffer.set(Some(&b));
    t.tab_label.set(Some(l.upcast_ref()));
    list_push(&app.editors, &t);
    (t, b, l)
}

/// :wall, :qall and :wqall act on every editor tab of the workspace
fn all_tabs() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("test-vim-all-XXXXXX");
    let at = |n: &str| dir.join(n).to_string_lossy().into_owned();
    let read = |n: &str| std::fs::read_to_string(dir.join(n)).ok();
    let w = &world_new(None, "one");
    let t = w.tab[0].clone();
    let app = t.app.get().expect("the world's app");
    let own = tab_buffer(&t).expect("the world's buffer");
    set_path(&t, Some(&at("a.txt")));
    vim_activate(&t);
    let b = other_tab(app, Some(&at("b.txt")), "b.txt", "two\n");
    ex(w, "wall"); // t0 not modified: not written
    echo_is(w, "1 file written", false);
    assert_eq!((read("a.txt"), read("b.txt").as_deref()), (None, Some("two\n")));
    assert!(!b.1.is_modified());
    // one that cannot be written does not stop the others; none closes
    let c = other_tab(app, None, "c.txt", "three");
    own.set_modified(true);
    b.1.set_modified(true);
    ex(w, "wqall");
    echo_is(w, "E141: No file name for buffer c.txt", true);
    assert_eq!(read("a.txt").as_deref(), Some("one\n"));
    assert!(c.1.is_modified() && !b.1.is_modified() && !own.is_modified());
    ex(w, "qall");
    echo_is(w, "E162: No write since last change for buffer \"c.txt\" (add ! to override)", true);
    while iterate(false) {}
    assert_eq!(app.editors.borrow().len(), 3);
    list_remove(&app.editors, &b.0);
    list_remove(&app.editors, &c.0);
    events_clear();
    world_free(w);
    let _ = std::fs::remove_file(dir.join("a.txt"));
    let _ = std::fs::remove_file(dir.join("b.txt"));
    let _ = std::fs::remove_dir(&dir);
}

fn strv_len(v: Option<Vec<Vec<u8>>>) -> c_int {
    v.map_or(0, |v| v.len() as c_int)
}

fn strv_at(v: Option<Vec<Vec<u8>>>, i: c_int) -> String {
    v.and_then(|v| v.get(i as usize).map(|s| String::from_utf8_lossy(s).into_owned())).unwrap_or_default()
}

fn cmdline() {
    if no_display() {
        return;
    }
    let w = &world_new(None, "alpha beta\ngamma");
    let t = w.tab[0].clone();
    let st = &w.st[0];
    let ctrl = gd::GDK_CONTROL_MASK;
    let shift = gd::GDK_SHIFT_MASK;
    vim_activate(&t);
    // the prompt; Escape
    key(w, gd::GDK_KEY_slash, 0);
    assert_eq!(label(part!(st.vim_cl_prompt)), "/");
    assert!(entry_focused(w));
    assert!(cl_key(w, gd::GDK_KEY_Tab, 0)); // no completion in a search
    assert_eq!(cl_text(w), "");
    assert!(!visible(part!(st.vim_wild_label)));
    cl_type(w, "gam");
    assert!(cl_key(w, gd::GDK_KEY_Escape, 0));
    assert!(!visible(part!(st.vim_cl_entry)));
    assert!(view_focused(w));
    assert_eq!(badge(w), "NORMAL");
    assert_eq!(cursor(w), 0);
    // Enter submits
    key(w, gd::GDK_KEY_slash, 0);
    cl_type(w, "gam");
    cl_activate(w);
    assert_eq!(cursor(w), 11);
    // Ctrl+C, Ctrl+[ cancel; BackSpace on an empty line cancels
    key(w, gd::GDK_KEY_colon, shift);
    assert_eq!(label(part!(st.vim_cl_prompt)), ":");
    assert!(cl_key(w, gd::GDK_KEY_c, ctrl));
    assert!(!visible(part!(st.vim_cl_entry)));
    key(w, gd::GDK_KEY_colon, shift);
    assert!(cl_key(w, gd::GDK_KEY_bracketleft, ctrl));
    assert!(!visible(part!(st.vim_cl_entry)));
    key(w, gd::GDK_KEY_colon, shift);
    cl_type(w, "x");
    assert!(!cl_key(w, gd::GDK_KEY_BackSpace, 0));
    assert!(!cl_key(w, gd::GDK_KEY_c, 0));
    assert!(!cl_key(w, gd::GDK_KEY_bracketleft, 0));
    assert!(visible(part!(st.vim_cl_entry)));
    cl_type(w, "");
    assert!(cl_key(w, gd::GDK_KEY_BackSpace, 0));
    assert!(!visible(part!(st.vim_cl_entry)));
    // losing the focus cancels
    key(w, gd::GDK_KEY_colon, shift);
    cl_type(w, "set nu");
    grab(&t);
    assert!(!visible(part!(st.vim_cl_entry)));
    assert_eq!(badge(w), "NORMAL");
    events_are("");
    // Ctrl+U clears
    key(w, gd::GDK_KEY_colon, shift);
    cl_type(w, "abc");
    assert!(cl_key(w, gd::GDK_KEY_u, ctrl));
    assert_eq!(cl_text(w), "");
    assert!(visible(part!(st.vim_cl_entry)));
    // Tab: one match completes
    cl_type(w, "tabn");
    assert!(cl_key(w, gd::GDK_KEY_Tab, 0));
    assert_eq!(cl_text(w), "tabnext");
    assert_eq!(cl_pos(w), 7);
    assert!(st.vim_wild.is_none());
    // several: the wildmenu replaces the status line, Tab cycles
    cl_type(w, "w");
    assert!(cl_key(w, gd::GDK_KEY_Tab, 0));
    assert!(st.vim_wild.is_some());
    let n = strv_len(st.vim_wild.clone());
    assert!(n > 1);
    assert_eq!(st.vim_wild_orig.as_deref(), Some(&b"w"[..]));
    assert_eq!(st.vim_wild_index, 0);
    let first = strv_at(st.vim_wild.clone(), 0);
    assert_eq!(cl_text(w), first);
    for c in children(part!(st.vim_statusline)) {
        assert_eq!(c.get_visible(), c == part!(st.vim_wild_label));
    }
    let shown = part!(st.vim_wild_label).label();
    assert!(shown.contains("<span background="));
    assert!(shown.contains(first.as_str()));
    assert!(cl_key(w, gd::GDK_KEY_Tab, 0));
    assert_eq!(st.vim_wild_index, 1);
    assert_eq!(cl_text(w), strv_at(st.vim_wild.clone(), 1));
    assert!(cl_key(w, gd::GDK_KEY_ISO_Left_Tab, shift));
    assert_eq!(st.vim_wild_index, 0);
    assert!(cl_key(w, gd::GDK_KEY_Tab, shift));
    assert_eq!(st.vim_wild_index, -1);
    assert_eq!(cl_text(w), "w"); // back to the text typed
    assert!(cl_key(w, gd::GDK_KEY_Tab, shift));
    assert_eq!(st.vim_wild_index, n - 1);
    assert!(cl_key(w, gd::GDK_KEY_Tab, 0));
    assert_eq!(st.vim_wild_index, -1);
    assert!(cl_key(w, gd::GDK_KEY_Tab, 0));
    assert_eq!(st.vim_wild_index, 0);
    // typing ends it: the status line comes back
    cl_type(w, "set");
    assert!(st.vim_wild.is_none());
    assert!(st.vim_wild_orig.is_none());
    for c in children(part!(st.vim_statusline)) {
        assert_eq!(c.get_visible(), c != part!(st.vim_wild_label));
    }
    // completing an argument keeps the text before it
    cl_type(w, "set nu");
    cl_key(w, gd::GDK_KEY_Tab, 0);
    assert!(cl_text(w).starts_with("set nu"));
    // history: commands run, by prefix, Up / Down / Ctrl+P / Ctrl+N
    cl_key(w, gd::GDK_KEY_Escape, 0);
    ex(w, "set cc=10");
    ex(w, "set cc=20");
    ex(w, "noh");
    key(w, gd::GDK_KEY_colon, shift);
    assert!(cl_key(w, gd::GDK_KEY_Up, 0));
    assert_eq!(cl_text(w), "noh");
    assert_eq!(cl_pos(w), 3);
    assert!(cl_key(w, gd::GDK_KEY_p, ctrl));
    assert_eq!(cl_text(w), "set cc=20");
    assert!(cl_key(w, gd::GDK_KEY_n, ctrl));
    assert_eq!(cl_text(w), "noh");
    assert!(!cl_key(w, gd::GDK_KEY_p, 0));
    cl_type(w, "se");
    assert!(st.vim_hist_prefix.is_none());
    assert!(cl_key(w, gd::GDK_KEY_Up, 0));
    assert_eq!(st.vim_hist_prefix.as_deref(), Some("se"));
    assert_eq!(cl_text(w), "set cc=20");
    assert!(cl_key(w, gd::GDK_KEY_Up, 0));
    assert_eq!(cl_text(w), "set cc=10");
    assert!(cl_key(w, gd::GDK_KEY_Down, 0));
    assert_eq!(cl_text(w), "set cc=20");
    assert_eq!(st.vim_hist_prefix.as_deref(), Some("se"));
    // a history step ends the wildmenu
    cl_type(w, "w");
    cl_key(w, gd::GDK_KEY_Tab, 0);
    assert!(st.vim_wild.is_some());
    cl_key(w, gd::GDK_KEY_Up, 0);
    assert!(st.vim_wild.is_none());
    // reopening drops the prefix
    cl_key(w, gd::GDK_KEY_Escape, 0);
    key(w, gd::GDK_KEY_colon, shift);
    assert!(st.vim_hist_prefix.is_none());
    // Ctrl+R {register}: its text, one line
    cl_key(w, gd::GDK_KEY_Escape, 0);
    keys(w, "gg");
    keys(w, "yw");
    key(w, gd::GDK_KEY_colon, shift);
    cl_type(w, "s/");
    cl_entry(w).set_position(-1);
    assert!(cl_key(w, gd::GDK_KEY_r, ctrl));
    assert_ne!(st.vim_cl_ctrl_r, 0);
    assert!(cl_key(w, gd::GDK_KEY_quotedbl, shift));
    assert_eq!(st.vim_cl_ctrl_r, 0);
    assert_eq!(cl_text(w), "s/alpha"); // trailing blanks dropped
    assert_eq!(cl_pos(w), 7);
    cl_key(w, gd::GDK_KEY_Escape, 0);
    keys(w, "yy");
    key(w, gd::GDK_KEY_colon, shift);
    cl_key(w, gd::GDK_KEY_r, ctrl);
    cl_key(w, gd::GDK_KEY_0, 0);
    assert_eq!(cl_text(w), "alpha beta"); // the line break dropped
                                          // an empty register, a modifier alone
    cl_type(w, "");
    cl_key(w, gd::GDK_KEY_r, ctrl);
    assert!(cl_key(w, gd::GDK_KEY_z, 0));
    assert_eq!(cl_text(w), "");
    cl_key(w, gd::GDK_KEY_r, ctrl);
    assert!(cl_key(w, gd::GDK_KEY_Shift_L, shift));
    assert_eq!(st.vim_cl_ctrl_r, 0);
    // Ctrl+R Ctrl+W: the word under the cursor
    cl_key(w, gd::GDK_KEY_Escape, 0);
    keys(w, "w");
    key(w, gd::GDK_KEY_colon, shift);
    cl_key(w, gd::GDK_KEY_r, ctrl);
    assert!(cl_key(w, gd::GDK_KEY_w, ctrl));
    assert_eq!(cl_text(w), "beta");
    cl_key(w, gd::GDK_KEY_Escape, 0);
    keys(w, "l");
    key(w, gd::GDK_KEY_colon, shift);
    cl_type(w, "x ");
    cl_entry(w).set_position(-1);
    cl_key(w, gd::GDK_KEY_r, ctrl);
    cl_key(w, gd::GDK_KEY_w, ctrl);
    assert_eq!(cl_text(w), "x beta"); // from the word start
                                      // without an engine: nothing
    cl_key(w, gd::GDK_KEY_Escape, 0);
    vim_deactivate(&t);
    assert!(!cl_key(w, gd::GDK_KEY_Escape, 0));
    cl_type(w, "abc");
    cl_activate(w);
    world_free(w);
}

fn window_keys() {
    if no_display() {
        return;
    }
    let w = &world_new(Some("/nonexistent/a.txt"), "abc");
    let t = w.tab[0].clone();
    let st = &w.st[0];
    let ctrl = gd::GDK_CONTROL_MASK;
    let shift = gd::GDK_SHIFT_MASK;
    in_panel(w); // (splits)
    vim_activate(&t);
    // Ctrl+W: only in Normal mode with nothing pending
    keys(w, "d");
    key(w, gd::GDK_KEY_w, ctrl);
    assert_eq!(st.vim_ctrl_w, 0);
    key(w, gd::GDK_KEY_Escape, 0);
    keys(w, "i");
    key(w, gd::GDK_KEY_w, ctrl);
    assert_eq!(st.vim_ctrl_w, 0);
    key(w, gd::GDK_KEY_Escape, 0);
    assert!(key(w, gd::GDK_KEY_w, ctrl));
    assert_ne!(st.vim_ctrl_w, 0);
    echo_is(w, "^W", false);
    // a modifier alone keeps it
    assert!(key(w, gd::GDK_KEY_Control_L, ctrl));
    assert_ne!(st.vim_ctrl_w, 0);
    // split keys, Ctrl held or not
    assert!(key(w, gd::GDK_KEY_v, 0));
    assert_eq!(st.vim_ctrl_w, 0);
    echo_is(w, "", false);
    idle();
    events_are("[split t0 right]");
    key(w, gd::GDK_KEY_w, ctrl);
    key(w, gd::GDK_KEY_s, ctrl);
    idle();
    events_are("[split t0 down]");
    key(w, gd::GDK_KEY_w, ctrl);
    key(w, gd::GDK_KEY_S, shift);
    idle();
    events_are("[split t0 down]");
    key(w, gd::GDK_KEY_w, ctrl);
    key(w, gd::GDK_KEY_V, ctrl);
    idle();
    events_are("[split t0 right]");
    key(w, gd::GDK_KEY_w, ctrl);
    key(w, gd::GDK_KEY_o, 0);
    events_are("");
    echo_is(w, "Already only one window", false);
    // q: like :q
    key(w, gd::GDK_KEY_w, ctrl);
    key(w, gd::GDK_KEY_q, 0);
    idle_asking(w);
    events_are("[close a.txt]");
    w.buffer.set_modified(true);
    key(w, gd::GDK_KEY_w, ctrl);
    key(w, gd::GDK_KEY_q, ctrl);
    echo_is(w, "E37: No write since last change (add ! to override)", true);
    idle();
    events_are("");
    // Alt: not a split key
    key(w, gd::GDK_KEY_w, ctrl);
    assert!(key(w, gd::GDK_KEY_v, gd::GDK_ALT_MASK));
    assert_eq!(st.vim_ctrl_w, 0);
    idle();
    events_are("");
    // panels, closing the tab
    key(w, gd::GDK_KEY_w, ctrl);
    key(w, gd::GDK_KEY_w, 0);
    events_are("[next panel]");
    key(w, gd::GDK_KEY_w, ctrl);
    key(w, gd::GDK_KEY_W, shift);
    events_are("[prev panel]");
    key(w, gd::GDK_KEY_w, ctrl);
    key(w, gd::GDK_KEY_c, 0);
    events_are("");
    idle_asking(w);
    events_are("[close a.txt]"); // asks itself, modified or not
                                 // an unknown key ends it
    key(w, gd::GDK_KEY_w, ctrl);
    vecho(&t, Some("^W"));
    assert!(key(w, gd::GDK_KEY_z, 0));
    assert_eq!(st.vim_ctrl_w, 0);
    echo_is(w, "", false);
    events_are("");
    text_is(w, "abc");
    // Ctrl+Space in Insert: completion, not the engine
    keys(w, "i");
    assert!(key(w, gd::GDK_KEY_space, ctrl));
    text_is(w, "abc");
    assert!(!key(w, gd::GDK_KEY_space, 0)); // typed by the view
    let shifted = key(w, gd::GDK_KEY_space, ctrl | shift);
    assert!(!shifted); // not completion: the engine's (none)
    key(w, gd::GDK_KEY_Escape, 0);
    world_free(w);
}

fn grab(t: &Tab) {
    view(t).grab_focus();
}

fn shared() {
    if no_display() {
        return;
    }
    let w = &world_new(Some("/nonexistent/a.txt"), "one\ntwo");
    add_view(w, true);
    let t0 = w.tab[0].clone();
    let t1 = w.tab[1].clone();
    vim_activate(&t0);
    let e = w.st[0].vim.clone().expect("an engine");
    vim_activate(&t1);
    assert!(has_engine(w, 1, &e)); // one engine for the buffer
    assert!(Rc::ptr_eq(&host(&t0), &t1));
    // the focused view hosts it, and shows its state
    key_on(w, 1, gd::GDK_KEY_i, 0);
    assert_eq!(w.st[1].vim_sl_mode.as_ref().unwrap().text(), "INSERT");
    assert_eq!(w.st[0].vim_sl_mode.as_ref().unwrap().text(), "NORMAL");
    grab(&t0);
    assert!(Rc::ptr_eq(&host(&t0), &t0));
    assert_eq!(w.st[0].vim_sl_mode.as_ref().unwrap().text(), "INSERT");
    grab(&t1);
    assert!(Rc::ptr_eq(&host(&t0), &t1));
    key_on(w, 1, gd::GDK_KEY_Escape, 0);
    // a view of a split file closes without asking (the command line opens
    // in the host view)
    grab(&t0);
    w.buffer.set_modified(true);
    ex(w, "q");
    assert!(w.buffer.is_modified());
    idle_asking(w); // (the other view out of the list: it asks)
    events_are("[close a.txt]");
    ex(w, "q!");
    assert!(w.buffer.is_modified()); // the other view keeps the changes
    idle_asking(w);
    events_are("[close a.txt]");
    // activating a view again keeps the shared engine
    vim_activate(&t0);
    assert!(has_engine(w, 0, &e));
    // the host view goes: the other one hosts it
    vim_deactivate(&t1);
    assert!(w.st[1].vim.is_none());
    assert!(has_engine(w, 0, &e));
    assert!(Rc::ptr_eq(&host(&t0), &t0));
    keys(w, "x");
    text_is(w, "ne\ntwo");
    // a view that is not the host goes: the host stays
    vim_activate(&t1);
    assert!(has_engine(w, 1, &e));
    grab(&t0);
    assert!(Rc::ptr_eq(&host(&t0), &t0));
    vim_free(&t1);
    assert!(w.st[1].vim.is_none());
    assert!(Rc::ptr_eq(&host(&t0), &t0));
    // three views, the host not the newest: it stays the host
    add_view(w, true);
    let t2 = w.tab[2].clone();
    vim_activate(&t1);
    vim_activate(&t2);
    assert!(has_engine(w, 2, &e));
    grab(&t0);
    assert!(Rc::ptr_eq(&host(&t0), &t0));
    vim_deactivate(&t2);
    assert!(Rc::ptr_eq(&host(&t0), &t0));
    // the host goes: the newest left hosts it
    vim_activate(&t2);
    grab(&t0);
    vim_deactivate(&t0);
    assert!(Rc::ptr_eq(&host(&t0), &t2));
    vim_activate(&t0);
    vim_deactivate(&t2);
    vim_deactivate(&t1);
    assert!(Rc::ptr_eq(&host(&t0), &t0));
    // the last one: a new engine afterwards
    vim_deactivate(&t0);
    assert!(w.st[0].vim.is_none());
    assert!(get_data_ptr(&w.buffer, c"vim-shared-engine").is_null());
    vim_activate(&t1);
    assert!(w.st[1].vim.is_some());
    vim_activate(&t0);
    assert!(same_engine(w, 0, 1));
    // vim_free drops the wildmenu and the history prefix
    key_on(w, 0, gd::GDK_KEY_colon, gd::GDK_SHIFT_MASK);
    cl_type(w, "w");
    cl_key(w, gd::GDK_KEY_Up, 0);
    cl_key(w, gd::GDK_KEY_Tab, 0);
    vim_free(&t0);
    assert!(w.st[0].vim_wild.is_none());
    assert!(w.st[0].vim_wild_orig.is_none());
    assert!(w.st[0].vim_hist_prefix.is_none());
    vim_free(&t0);
    world_free(w);
}

fn laid_out(w: &World) -> bool {
    let adj = adjustment(w);
    wait_for(Duration::from_secs(5), || adj.page_size() > 0.0 && adj.upper() > adj.page_size() * 2.0)
}

fn adjustment(w: &World) -> Adjustment {
    to::<ScrolledWindow>(w.tab[0].scroll.get().unwrap()).vadjustment()
}

fn settle() {
    crate::support::app::spin(200);
}

fn value_near(adj: &Adjustment, target: f64) -> f64 {
    wait_for(Duration::from_secs(5), || (adj.value() - target).abs() <= 1.0);
    adj.value()
}

/// `g_assert_cmpfloat_with_epsilon`: the difference strictly below epsilon
#[track_caller]
fn assert_near(a: f64, b: f64, epsilon: f64) {
    assert!((if a > b { a - b } else { b - a }) < epsilon, "{a} != {b} +- {epsilon}");
}

fn scroll() {
    if no_display() {
        return;
    }
    let mut text = String::new();
    for i in 0..60 {
        text.push_str(&format!("{}line {i}", if i > 0 { "\n" } else { "" }));
    }
    let w = &world_new(None, &text);
    let t = w.tab[0].clone();
    let v = view(&t);
    let adj = &adjustment(w);
    vim_activate(&t);
    if !laid_out(w) {
        skip("the view was not laid out");
        world_free(w);
        return;
    }
    let h = v.line_yrange(&w.buffer.start_iter()).1;
    assert!(h > 0);
    // the whole buffer measured: a scroll is then done at once (else it
    // waits, and the next one asked replaces it)
    wait_for(Duration::from_secs(5), || adj.upper() >= (60 * h) as f64);
    assert!(adj.upper() >= (60 * h) as f64);
    assert_eq!(adj.value(), 0.0);
    // Ctrl+E / Ctrl+Y: one line, counts, clamped at the top
    key(w, gd::GDK_KEY_e, gd::GDK_CONTROL_MASK);
    assert_eq!(adj.value(), h as f64);
    keys(w, "3");
    key(w, gd::GDK_KEY_e, gd::GDK_CONTROL_MASK);
    assert_eq!(adj.value(), (4 * h) as f64);
    key(w, gd::GDK_KEY_y, gd::GDK_CONTROL_MASK);
    assert_eq!(adj.value(), (3 * h) as f64);
    keys(w, "9");
    key(w, gd::GDK_KEY_y, gd::GDK_CONTROL_MASK);
    assert_eq!(adj.value(), 0.0);
    // clamped at the bottom
    keys(w, "99");
    key(w, gd::GDK_KEY_e, gd::GDK_CONTROL_MASK);
    let max = adj.upper() - adj.page_size();
    assert_eq!(adj.value(), max);
    keys(w, "99");
    key(w, gd::GDK_KEY_y, gd::GDK_CONTROL_MASK);
    assert_eq!(adj.value(), 0.0);
    // H / L: the first and last lines wholly visible
    adj.set_value((10 * h + h / 2) as f64);
    while iterate(false) {}
    keys(w, "H");
    assert_eq!(vim_cursor_get(&t).line(), 11);
    keys(w, "L");
    let it = vim_cursor_get(&t);
    let shown = v.visible_rect();
    let below = |it: &TextIter| {
        let (top, h) = v.line_yrange(it);
        top + h > shown.y() + shown.height()
    };
    assert!(!below(&it));
    let mut next = it;
    next.forward_line();
    assert!(below(&next));
    // zt: the cursor line at the top
    keys(w, "20G");
    settle();
    keys(w, "zt");
    let it = vim_cursor_get(&t);
    assert_eq!(it.line(), 19);
    let (top, h) = v.line_yrange(&it);
    assert_near(value_near(adj, top as f64), top as f64, 1.0);
    // zb: at the bottom
    settle();
    keys(w, "zb");
    let page = adj.page_size();
    assert_near(value_near(adj, (top + h) as f64 - page) + page, (top + h) as f64, 1.0);
    // Text not measured again yet: the scroll waits, and is not lost to the
    // one that keeps the cursor on screen after each command
    settle();
    insert_end(w, " end");
    keys(w, "zt");
    assert_near(value_near(adj, top as f64), top as f64, 1.0);
    settle();
    insert_end(w, " end");
    keys(w, "zb");
    assert_near(value_near(adj, (top + h) as f64 - page) + page, (top + h) as f64, 1.0);
    // 'scrolloff': a line more on each side (four are on screen)
    settle();
    ex(w, "set so=1");
    for (typed, value) in [
        ("zt", (top - h) as f64),
        ("kkk", (top - 4 * h) as f64),
        ("zb", (top - h) as f64 - page),
        ("j", top as f64 - page),
    ] {
        keys(w, typed);
        // Where the scroll stops, not only passes
        settle();
        settle();
        assert_near(adj.value(), value, 1.0);
    }
    keys(w, "gg");
    assert_near(value_near(adj, 0.0), 0.0, 1.0);
    world_free(w);
}

/// The completions shown: "< " when some are hidden before, " >" after
fn wild_check(st: &Planted) {
    let n = strv_len(st.vim_wild.clone());
    let shown = label(part!(st.vim_wild_label));
    let left = shown.starts_with("< ");
    let right = shown.ends_with(" >");
    let body = &shown[if left { 2 } else { 0 }..shown.len() - if right { 2 } else { 0 }];
    let items: Vec<&str> = body.split("  ").collect();
    let k = items.len() as c_int;
    assert!(k > 0);
    // the items shown are a run of the completions, the current one in it
    let mut first = -1;
    let mut i = 0;
    while i < n && first < 0 {
        if strv_at(st.vim_wild.clone(), i) == items[0] {
            first = i;
        }
        i += 1;
    }
    assert!(first >= 0);
    for i in 0..k {
        assert_eq!(items[i as usize], strv_at(st.vim_wild.clone(), first + i));
    }
    assert_eq!(left, first > 0);
    assert_eq!(right, first + k < n);
    if st.vim_wild_index >= 0 {
        assert!(st.vim_wild_index >= first);
        assert!(st.vim_wild_index < first + k);
        let hl = format!(">{}</span>", strv_at(st.vim_wild.clone(), st.vim_wild_index));
        assert!(part!(st.vim_wild_label).label().contains(&hl));
    }
}

fn wildmenu() {
    if no_display() {
        return;
    }
    let w = &world_new(None, "abc");
    let st = &w.st[0];
    vim_activate(&w.tab[0]);
    let line = part!(st.vim_statusline);
    if !wait_for(Duration::from_secs(5), || line.width() > 0) {
        skip("the status line was not laid out");
        world_free(w);
        return;
    }
    key(w, gd::GDK_KEY_colon, gd::GDK_SHIFT_MASK);
    cl_type(w, "");
    cl_key(w, gd::GDK_KEY_Tab, 0);
    assert!(st.vim_wild.is_some());
    let n = strv_len(st.vim_wild.clone());
    assert!(n > 20); // more than the line holds
    wild_check(st);
    assert!(!label(part!(st.vim_wild_label)).starts_with("< "));
    assert!(label(part!(st.vim_wild_label)).ends_with(" >"));
    // forward to the end, the window following
    for i in 1..n {
        cl_key(w, gd::GDK_KEY_Tab, 0);
        assert_eq!(st.vim_wild_index, i);
        wild_check(st);
    }
    assert!(label(part!(st.vim_wild_label)).starts_with("< "));
    // the text typed (no current one), then the first again: back left
    cl_key(w, gd::GDK_KEY_Tab, 0);
    assert_eq!(st.vim_wild_index, -1);
    cl_key(w, gd::GDK_KEY_Tab, 0);
    assert_eq!(st.vim_wild_index, 0);
    wild_check(st);
    assert_eq!(st.vim_wild_first, 0);
    assert!(!label(part!(st.vim_wild_label)).starts_with("< "));
    // backward from the end
    cl_key(w, gd::GDK_KEY_ISO_Left_Tab, gd::GDK_SHIFT_MASK);
    cl_key(w, gd::GDK_KEY_ISO_Left_Tab, gd::GDK_SHIFT_MASK);
    assert_eq!(st.vim_wild_index, n - 1);
    for i in (0..=n - 2).rev() {
        cl_key(w, gd::GDK_KEY_ISO_Left_Tab, gd::GDK_SHIFT_MASK);
        assert_eq!(st.vim_wild_index, i);
        wild_check(st);
    }
    world_free(w);
}

fn cmdline_text() {
    if no_display() {
        return;
    }
    let w = &world_new(Some("/nonexistent/dir/a.txt"), "alpha beta\ngamma");
    let t = w.tab[0].clone();
    let st = &w.st[0];
    vim_activate(&t);
    // ':' from Visual mode: the range typed, the cursor after it
    keys(w, "vl");
    key(w, gd::GDK_KEY_colon, gd::GDK_SHIFT_MASK);
    assert_eq!(cl_text(w), "'<,'>");
    assert_eq!(cl_pos(w), 5);
    assert_eq!(cl_entry(w).selection_bounds(), None);
    assert_eq!(st.vim_cl_setting, 0);
    cl_key(w, gd::GDK_KEY_Escape, 0);
    key(w, gd::GDK_KEY_Escape, 0);
    // the file name the engine shows: the path
    key(w, gd::GDK_KEY_g, gd::GDK_CONTROL_MASK);
    assert!(label(part!(st.vim_cl_echo)).starts_with("\"/nonexistent/dir/a.txt\""));
    set_path(&t, None);
    key(w, gd::GDK_KEY_g, gd::GDK_CONTROL_MASK);
    assert!(label(part!(st.vim_cl_echo)).starts_with("\"a.txt\""));
    // a search typed moves the cursor; Ctrl+U takes it back
    let origin = cursor(w);
    key(w, gd::GDK_KEY_slash, 0);
    cl_type(w, "gam");
    assert_eq!(cursor(w), 11);
    cl_key(w, gd::GDK_KEY_u, gd::GDK_CONTROL_MASK);
    assert_eq!(cursor(w), origin);
    cl_key(w, gd::GDK_KEY_Escape, 0);
    world_free(w);
}

fn disk_changed() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("test_editor_vim-XXXXXX");
    let path = dir.join("a.txt").to_string_lossy().into_owned();
    set_contents(&path, "one\ntwo\n");
    // the world keeps the path for its views: leaked for the case (as the C
    // kept its string until the end)
    let leaked: &'static str = path.clone().leak();
    let w = &world_new(Some(leaked), "one\ntwo");
    let t = w.tab[0].clone();
    t.final_break.set(Some(c"\n"));
    vim_activate(&t);
    editor_watch_record(&t);
    ex(w, "w");
    events_are("[save t0]");
    // changed on disk: :w refuses, :w! writes
    set_contents(&path, "one\nTWO and more\n");
    ex(w, "w");
    events_are("");
    echo_is(w, "WARNING: The file has been changed since reading it!!! (use :w! to override)", true);
    ex(w, "w!");
    events_are("[save t0]");
    echo_is(w, "\"a.txt\" 2L, 8B written", false);
    // (written: the disk matches; changed again)
    set_contents(&path, "changed again\n");
    ex(w, "wq");
    idle();
    events_are("");
    ex(w, "wq!");
    idle_asking(w);
    events_are("[save t0][close a.txt]");
    editor_watch_free(w.app);
    world_free(w);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}
