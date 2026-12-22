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

use lookin::core::app_types::Tab;
use lookin::preview::diff_tab::{diff_tab_select_for_compare, diff_tab_selected_for_compare};
use lookin::core::app_types::app_static;
use crate::support::app::{gstr, notice};
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, diff_tab_spy, fake_lsp, owned, set_contents, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_types::{AppData};
use lookin::core::vfs::{vfs_mount, SshTarget};
use lookin::editor::editor::editor_close_tab;
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use lookin::editor::editor_modes::editor_modes_init_tab;
use lookin::editor::editor_notebooks::{editor_move_page_to, editor_page_set_movable};
use lookin::editor::editor::EditorPageCloseFunc;
use lookin::editor::editor_tab_menu::{editor_page_show_context_menu, editor_page_show_context_menu_extra,
                                      editor_tab_label_connect, editor_tab_show_context_menu};
use lookin::git::git_state::{git_state_new, git_state_put};
use lookin::widgets::diff_gutter::{diff_gutter_attach, diff_gutter_get_line_numbers, diff_gutter_set_line_numbers};
use lookin::widgets::minimap::{minimap_new_for_view, minimap_view_enabled, minimap_view_set_enabled};
use std::rc::Rc;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;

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
    // SAFETY: a target with its host set (the rest zeroed, as C's
    // designated initializer); vfs_mount copies what it keeps
    unsafe {
        let mut dead: SshTarget = std::mem::zeroed();
        dead.host = c"tab-menu-dead-host".as_ptr();
        vfs_mount(c"/virtual/tab-menu".as_ptr(), &dead, c"/srv".as_ptr());
    }
}

fn fini() {
    fake_lsp::cleanup();
}

/// The file selected for compare (the real one, no notice)
fn select_compare(path: Option<&str>) {
    let c = path.map(cstr);
    // SAFETY: a throwaway app for the notice, NULL or a C string
    unsafe { diff_tab_select_for_compare(app_static(crate::support::app::app_new()), c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr())) };
}

// ---------------------------------------------------------------------------

struct World {
    app: *mut AppData,
    tab: Tab,
    win: *mut GtkWidget,
    ed_nb: *mut GtkWidget,      // an editor notebook (in the editor box)
    outside_nb: *mut GtkWidget, // a notebook outside it
    up_nb: *mut GtkWidget,      // an editor notebook above ed_nb, or NULL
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

fn iter() -> g::GtkTextIter {
    // SAFETY: a plain struct, filled by GTK before use
    unsafe { std::mem::zeroed() }
}

fn label_new(text: &std::ffi::CStr) -> *mut GtkWidget {
    // SAFETY: GTK started
    unsafe { g::gtk_label_new(text.as_ptr()) }
}

fn append(nb: *mut GtkWidget, child: *mut GtkWidget, label: *mut GtkWidget) {
    // SAFETY: a notebook, a child, a label or NULL
    unsafe { g::gtk_notebook_append_page(nb.cast(), child, label) };
}

fn world_new(in_repo: bool, mode: c_int) -> World {
    let dir = tmp_dir("tab-menu-XXXXXX");
    std::fs::create_dir_all(dir.join("repo").join(".git")).expect("made");
    let in_repo_path = dir.join("repo").join("main.c").to_string_lossy().into_owned();
    let outside = dir.join("notes.txt").to_string_lossy().into_owned();
    set_contents(&in_repo_path, "disk text\n");
    set_contents(&outside, "notes\n");
    // SAFETY: GTK started; zeroed AppData and EditorTab (valid zeroed)
    unsafe {
        let app = crate::support::app::app_new();
        let win = g::gtk_window_new();
        (*app).window.set_ptr(win.cast());
        let root = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        crate::support::app::with_notebook(app);
        append((*app).notebook.ptr(), label_new(c"preview"), null_mut());
        g::gtk_box_append(root.cast(), (*app).notebook.ptr());
        (*app).editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_box_append(root.cast(), (*app).editor_box.ptr());
        let ed_nb = g::gtk_notebook_new();
        g::gtk_box_append((*app).editor_box.ptr().cast(), ed_nb);
        let outside_nb = g::gtk_notebook_new();
        append(outside_nb, label_new(c"x"), null_mut());
        append(outside_nb, label_new(c"y"), null_mut());
        g::gtk_box_append(root.cast(), outside_nb);
        let t = crate::support::editor::tab_new(app, Some(if in_repo { &in_repo_path } else { &outside }));
        (*t).name.set(lookin::glib::take(glib::ffi::g_path_get_basename((*t).path.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr))).as_deref());
        (*t).mode.set(mode);
        #[cfg(have_gsv)]
        {
            // a split's second view shares it
            extern "C" {
                fn gtk_source_buffer_new(table: *mut c_void) -> *mut g::GtkTextBuffer;
            }
            (*t).buffer.set_ptr(gtk_source_buffer_new(null_mut()));
        }
        #[cfg(not(have_gsv))]
        {
            (*t).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        }
        g::gtk_text_buffer_set_text((*t).buffer.ptr(), c"buffer text\n".as_ptr(), -1);
        g::gtk_text_buffer_set_modified((*t).buffer.ptr(), 0);
        // The view's own cursor, as editor_view_build() keeps it (a split's
        // second view closed gives it back)
        let mut start = iter();
        g::gtk_text_buffer_get_start_iter((*t).buffer.ptr(), &mut start);
        (*t).view_insert.set_ptr(g::gtk_text_buffer_create_mark((*t).buffer.ptr(), null_mut(), &start, 0));
        (*t).view_bound.set_ptr(g::gtk_text_buffer_create_mark((*t).buffer.ptr(), null_mut(), &start, 0));
        (*t).view.set_ptr(g::gtk_text_view_new_with_buffer((*t).buffer.ptr()));
        diff_gutter_attach((*t).view.ptr(), 1);
        (*t).tab_label.set_ptr(label_new(c"tab"));
        let page = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_widget_set_name(page, c"page".as_ptr());
        g::gtk_box_append(page.cast(), (*t).view.ptr());
        append(ed_nb, page, (*t).tab_label.ptr());
        (*t).container.set_ptr(glib::gobject_ffi::g_object_ref(page.cast()).cast()); // the editor's refs: editor_close_tab() drops them
        glib::gobject_ffi::g_object_ref((*t).tab_label.ptr().cast());
        (*t).nb.set_ptr(ed_nb);
        crate::support::editor::list_set(&(*app).editors, &[t.clone()]);
        g::gtk_window_set_child(win.cast(), root);
        g::gtk_window_present(win.cast());
        wait_ms(50);
        select_compare(None);
        EVENTS.with(|e| e.borrow_mut().clear());
        World { app, tab: t, win, ed_nb, outside_nb, up_nb: null_mut(), dir, in_repo: in_repo_path, outside }
    }
}

/// Wait until w is laid out
fn wait_allocated(w: *mut GtkWidget) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
    // SAFETY: a widget
    while std::time::Instant::now() < end && unsafe { g::gtk_widget_get_height(w) <= 0 || g::gtk_widget_get_width(w) <= 0 }
    {
        crate::support::iterate(false);
    }
    wait_ms(30);
}

/// An editor notebook above ed_nb: its neighbour up
fn add_up_neighbor(w: &mut World) {
    // SAFETY: the world's widgets
    unsafe {
        w.up_nb = g::gtk_notebook_new();
        append(w.up_nb, label_new(c"u"), null_mut());
        g::gtk_box_prepend((*w.app).editor_box.ptr().cast(), w.up_nb);
    }
    wait_allocated(w.up_nb);
}

fn remove_up_neighbor(w: &mut World) {
    // SAFETY: the world's widgets
    unsafe { g::gtk_box_remove((*w.app).editor_box.ptr().cast(), w.up_nb) };
    w.up_nb = null_mut();
    wait_ms(30);
}

/// The notebook holding child as a page, or NULL
fn page_notebook(child: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a widget
    unsafe {
        let parent = g::gtk_widget_get_parent(child);
        let nb = if parent.is_null() { null_mut() } else { g::gtk_widget_get_ancestor(parent, g::gtk_notebook_get_type()) };
        if !nb.is_null() && g::gtk_notebook_page_num(nb.cast(), child) >= 0 {
            nb
        } else {
            null_mut()
        }
    }
}

/// child is the current page of nb
fn assert_current_in(child: *mut GtkWidget, nb: *mut GtkWidget) {
    assert!(page_notebook(child) == nb);
    // SAFETY: a notebook
    unsafe { assert_eq!(g::gtk_notebook_get_current_page(nb.cast()), g::gtk_notebook_page_num(nb.cast(), child)) };
}

fn world_free(w: World) {
    // (a watch timer may still walk the tabs once the window is gone)
    // SAFETY: the world's app and window
    unsafe {
        (*w.app).editors.borrow_mut().clear();
        (*w.app).editors.borrow_mut().clear();
        g::gtk_window_destroy(w.win.cast());
    }
    wait_ms(10);
    let _ = std::fs::remove_dir_all(&w.dir);
    // app and tab leak: handlers may still point at them
}

/// The Diff tabs opened since the last call (described, closed) as events
fn take_diffs(w: &World) {
    EVENTS.with(|e| diff_tab_spy::take(w.win, &mut e.borrow_mut()));
}

fn is_a(w: *mut GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: a widget
    unsafe { glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn popover_of(target: *mut GtkWidget) -> *mut GtkWidget {
    let mut found = null_mut();
    // SAFETY: a widget tree
    unsafe {
        let mut c = g::gtk_widget_get_first_child(target);
        while !c.is_null() {
            if is_a(c, g::gtk_popover_get_type()) {
                found = c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    found
}

fn collect(w: *mut GtkWidget, out: &mut Vec<*mut GtkWidget>) {
    // SAFETY: a widget tree
    unsafe {
        let button = is_a(w, g::gtk_button_get_type());
        if button || is_a(w, g::gtk_separator_get_type())
            || (is_a(w, g::gtk_label_get_type()) && g::gtk_widget_has_css_class(w, c"dim-label".as_ptr()) != 0)
        {
            out.push(w);
            if button {
                return;
            }
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            collect(c, out);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

fn label_of(l: *mut GtkWidget) -> String {
    // SAFETY: a label
    unsafe { borrowed(g::gtk_label_get_label(l.cast())).unwrap_or("").to_string() }
}

/// The menu as text: "Label [key]" per item, "*" before a marked one (dot
/// or check shown), "-" per separator, "(Header)" for the mode label
fn menu_text(target: *mut GtkWidget) -> String {
    let pop = popover_of(target);
    if pop.is_null() {
        return "(none)".to_string();
    }
    let mut items = Vec::new();
    collect(pop, &mut items);
    let mut s = String::new();
    // SAFETY: the menu's widgets
    unsafe {
        for &it in &items {
            if !s.is_empty() {
                s.push(';');
            }
            if is_a(it, g::gtk_separator_get_type()) {
                s.push('-');
                continue;
            }
            if is_a(it, g::gtk_label_get_type()) {
                s.push_str(&format!("({})", label_of(it)));
                continue;
            }
            let row = g::gtk_button_get_child(it.cast());
            let first = g::gtk_widget_get_first_child(row);
            let marker = is_a(first, g::gtk_image_get_type())
                || (is_a(first, g::gtk_label_get_type()) && label_of(first) == "●");
            if marker && g::gtk_widget_get_opacity(first) > 0.5 {
                s.push('*');
            }
            let mut c = if marker { g::gtk_widget_get_next_sibling(first) } else { first };
            while !c.is_null() {
                if is_a(c, g::gtk_label_get_type()) {
                    if g::gtk_widget_has_css_class(c, c"shortcut-badge".as_ptr()) != 0 {
                        s.push_str(&format!(" [{}]", label_of(c)));
                    } else {
                        s.push_str(&label_of(c));
                    }
                }
                c = g::gtk_widget_get_next_sibling(c);
            }
        }
    }
    s
}

fn assert_menu(target: *mut GtkWidget, expected: &str) {
    assert_eq!(menu_text(target), expected);
}

/// The item whose label starts with prefix clicked; the popover then closes
fn click(target: *mut GtkWidget, prefix: &str) {
    let pop = popover_of(target);
    assert!(!pop.is_null());
    let mut items = Vec::new();
    collect(pop, &mut items);
    let mut hit: *mut GtkWidget = null_mut();
    // SAFETY: the menu's widgets
    unsafe {
        for &it in &items {
            if !hit.is_null() {
                break;
            }
            if !is_a(it, g::gtk_button_get_type()) {
                continue;
            }
            let mut c = g::gtk_widget_get_first_child(g::gtk_button_get_child(it.cast()));
            while !c.is_null() {
                if is_a(c, g::gtk_label_get_type()) && label_of(c).starts_with(prefix) {
                    hit = it;
                }
                c = g::gtk_widget_get_next_sibling(c);
            }
        }
        assert!(!hit.is_null());
        glib::gobject_ffi::g_signal_emit_by_name(hit.cast(), c"clicked".as_ptr());
    }
    wait_ms(30);
    assert!(popover_of(target).is_null()); // popped down, unparented
}

fn close_menu(target: *mut GtkWidget) {
    let pop = popover_of(target);
    if !pop.is_null() {
        // SAFETY: a popover
        unsafe { g::gtk_popover_popdown(pop.cast()) };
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
    // SAFETY: the world's app and tab
    unsafe { editor_tab_show_context_menu(app_static(w.app), &w.tab, (*w.tab).tab_label.ptr()) };
}

fn tl(w: &World) -> *mut GtkWidget {
    (*w.tab).tab_label.ptr()
}

fn set_name(w: &World, name: Option<&str>) {
    // SAFETY: the world's tab
    unsafe {
        (*w.tab).name.set(lookin::glib::take(name.map_or(null_mut(), gstr)).as_deref());
    }
}

fn set_path(w: &World, path: &str) {
    // SAFETY: the world's tab
    unsafe {
        (*w.tab).path.set(lookin::glib::take(gstr(path)).as_deref());
    }
}

fn editors_len(app: *mut AppData) -> c_uint {
    // SAFETY: the app's list
    unsafe { (*app).editors.borrow().len() as u32 }
}

// ---------------------------------------------------------------------------

fn tab_menu_items() {
    if no_display() {
        return;
    }
    let mut w = world_new(true, EDITOR_MODE_NOTEPAD);
    // Editor notebook with one page, no neighbour: Move Left (to the preview) only
    SHOW(&w);
    assert_menu(tl(&w),
                concat!("Move Left [Ctrl+Alt+Left];-;(Tab Mode);*Notepad;Emacs;Vim;-;Line Numbers [Ctrl+Alt+N];Wrap Lines;-;",
                        "Split Right;Split Down;-;Reload from Disk;Compare with HEAD;Select for Compare;Copy Name;",
                        "Copy Git Relative Path;Copy Path;-;Close Tab [Ctrl+W]"));
    let pop = popover_of(tl(&w));
    // SAFETY: the popover, the world's widgets and tab
    unsafe {
        assert_ne!(g::gtk_popover_get_has_arrow(pop.cast()), 0);
        assert_eq!(g::gtk_popover_get_position(pop.cast()), g::GTK_POS_BOTTOM);
        assert_eq!(g::gtk_widget_get_hexpand(pop), 0);
        assert_ne!(g::gtk_widget_get_hexpand_set(pop), 0);
        close_menu(tl(&w));
        assert!(popover_of(tl(&w)).is_null());

        // More pages and neighbours; Vim keys; toggles marked; modified; a file selected
        append(w.ed_nb, label_new(c"2"), null_mut());
        add_up_neighbor(&mut w);
        (*w.tab).mode.set(EDITOR_MODE_VIM);
        diff_gutter_set_line_numbers((*w.tab).view.ptr(), 1);
        g::gtk_text_view_set_wrap_mode((*w.tab).view.ptr().cast(), g::GTK_WRAP_WORD_CHAR);
        set_name(&w, Some("main.md")); // renderable: its saves update the preview
        g::gtk_text_buffer_set_modified((*w.tab).buffer.ptr(), 1);
        select_compare(Some("/x/other.c"));
        (*w.tab).minimap.set_ptr(minimap_new_for_view((*w.tab).view.ptr().cast(), c"editor".as_ptr()).cast());
        minimap_view_set_enabled((*w.tab).minimap.ptr().cast(), 0);
        SHOW(&w);
        assert_menu(tl(&w),
                    concat!("Move Right [Ctrl+Alt+Right];Move Left [Ctrl+Alt+Left];Move Down [Ctrl+Alt+Down];Move Up [Ctrl+Alt+Up];-;",
                            "(Tab Mode);Notepad;Emacs;*Vim;-;*Line Numbers [Ctrl+Alt+N];*Wrap Lines;Minimap;*Update Preview;-;",
                            "Split Right [Ctrl+W v];Split Down [Ctrl+W s];-;Reload from Disk [:e!];Compare with Saved;",
                            "Compare with HEAD;Select for Compare;Compare with “other.c”;Copy Name;Copy Git Relative Path;",
                            "Copy Path;-;Close Tab [Ctrl+W]"));
        close_menu(tl(&w));

        // The preview notebook: every move but toward the preview's side; Org-mode
        (*w.tab).nb.set_ptr((*w.app).notebook.ptr());
        (*w.tab).mode.set(EDITOR_MODE_ORGMODE);
        (*w.tab).preview_paused.set(true);
        let own = crate::support::text(&(*w.tab).path).as_deref().map(str::to_string);
        select_compare(own.as_deref()); // itself: no Compare with
        SHOW(&w);
        assert_menu(tl(&w),
                    concat!("Move Right [Ctrl+Alt+Right];Move Down [Ctrl+Alt+Down];Move Up [Ctrl+Alt+Up];-;(Tab Mode);Notepad;",
                            "*Emacs (Org-mode);Vim;-;*Line Numbers [Ctrl+Alt+N];*Wrap Lines;Minimap;Update Preview;-;",
                            "Split Right [C-x 3];Split Down [C-x 2];-;Reload from Disk [M-x revert-buffer];Compare with Saved;",
                            "Compare with HEAD;Select for Compare;Copy Name;Copy Git Relative Path;Copy Path;-;Close Tab [Ctrl+W]"));
        close_menu(tl(&w));
        // The editor panel left of the preview: the preview is right
        (*w.app).num_workspaces.set(1);
        (*w.app).current_ws.set(0);
        (&mut (*w.app).workspaces)[0].editor_first.set(true);
        (*w.tab).mode.set(EDITOR_MODE_EMACS);
        SHOW(&w);
        let t = menu_text(tl(&w));
        assert!(t.starts_with(concat!("Move Left [Ctrl+Alt+Left];Move Down [Ctrl+Alt+Down];Move Up [Ctrl+Alt+Up];-;",
                                      "(Tab Mode);Notepad;*Emacs;Vim")));
        close_menu(tl(&w));
        // No notebook of its own: the target notebook's moves (the editor
        // panel's first notebook, one page, ed_nb below it)
        (*w.tab).nb.clear();
        SHOW(&w);
        let t = menu_text(tl(&w));
        assert!(t.starts_with("Move Right [Ctrl+Alt+Right];Move Down [Ctrl+Alt+Down];-;(Tab Mode)"));
        close_menu(tl(&w));
        // No notebook at all: no moves
        let preview = (*w.app).notebook.ptr();
        (*w.app).notebook.clear();
        g::gtk_widget_set_visible((*w.app).editor_box.ptr(), 0);
        SHOW(&w);
        let t = menu_text(tl(&w));
        assert!(t.starts_with("(Tab Mode);Notepad;*Emacs;Vim;-;"));
        close_menu(tl(&w));
        (*w.app).notebook.set_ptr(preview);
        g::gtk_widget_set_visible((*w.app).editor_box.ptr(), 1);
        // A lone page of an editor notebook moving away from the preview, no neighbour: not offered
        (*w.tab).nb.set_ptr(w.ed_nb);
        g::gtk_notebook_remove_page(w.ed_nb.cast(), 1);
        remove_up_neighbor(&mut w);
        wait_allocated(w.ed_nb);
        SHOW(&w);
        let t = menu_text(tl(&w));
        assert!(t.starts_with("Move Right [Ctrl+Alt+Right];-;(Tab Mode)"));
        close_menu(tl(&w));
        editor_tab_show_context_menu(app_static(w.app), &w.tab, null_mut());
        assert!(popover_of(tl(&w)).is_null());
    }
    world_free(w);

    // Outside a work tree: no HEAD nor relative path
    let w = world_new(false, EDITOR_MODE_NOTEPAD);
    SHOW(&w);
    assert_menu(tl(&w),
                concat!("Move Left [Ctrl+Alt+Left];-;(Tab Mode);*Notepad;Emacs;Vim;-;Line Numbers [Ctrl+Alt+N];Wrap Lines;-;",
                        "Split Right;Split Down;-;Reload from Disk;Select for Compare;Copy Name;Copy Path;-;Close Tab [Ctrl+W]"));
    close_menu(tl(&w));
    // A remote file: Compare with HEAD when the explorer's Git state covers it
    set_path(&w, "/virtual/tab-menu/src/x.c");
    SHOW(&w);
    let t = menu_text(tl(&w));
    assert!(!t.contains("Compare with HEAD"));
    close_menu(tl(&w));
    // SAFETY: the world's app; new Git states over empty tables
    unsafe {
        let table = glib::ffi::g_hash_table_new(Some(glib::ffi::g_str_hash), Some(glib::ffi::g_str_equal));
        git_state_put(&(*w.app).ext, Some(Box::from_raw(git_state_new(table.cast(), c"/virtual/tab-menu".as_ptr(), 0, 0, 0))));
        SHOW(&w);
        let t = menu_text(tl(&w));
        assert!(t.contains("Reload from Disk;Compare with HEAD;Select for Compare;Copy Name;Copy Path;-;"));
        close_menu(tl(&w));
        // Not remote: the Git state alone does not offer it
        set_path(&w, "/elsewhere/tab-menu/x.c");
        git_state_put(&(*w.app).ext, None);
        let table = glib::ffi::g_hash_table_new(Some(glib::ffi::g_str_hash), Some(glib::ffi::g_str_equal));
        git_state_put(&(*w.app).ext, Some(Box::from_raw(git_state_new(table.cast(), c"/elsewhere/tab-menu".as_ptr(), 0, 0, 0))));
        SHOW(&w);
        let t = menu_text(tl(&w));
        assert!(!t.contains("Compare with HEAD"));
        close_menu(tl(&w));
        // A buffer: no file items
        (*w.tab).is_buffer.set(true);
    }
    SHOW(&w);
    assert_menu(tl(&w),
                concat!("Move Left [Ctrl+Alt+Left];-;(Tab Mode);*Notepad;Emacs;Vim;-;Line Numbers [Ctrl+Alt+N];Wrap Lines;-;",
                        "Split Right;Split Down;-;Close Tab [Ctrl+W]"));
    close_menu(tl(&w));
    world_free(w);
}

fn tab_menu_actions() {
    if no_display() {
        return;
    }
    let mut w = world_new(true, EDITOR_MODE_NOTEPAD);
    // SAFETY: the world's app, tab and widgets
    unsafe {
        editor_modes_init_tab(app_static(w.app), &w.tab); // its modes' state: the modes switch
        append(w.ed_nb, label_new(c"2"), null_mut());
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
            let numbers = diff_gutter_get_line_numbers((*w.tab).view.ptr()) != 0;
            SHOW(&w);
            click(tl(&w), item);
            take_diffs(&w);
            events_are(ev);
            if i == 7 {
                // Select for Compare: the file selected, noticed
                assert_eq!(borrowed(diff_tab_selected_for_compare(app_static(w.app))), crate::support::text(&(*w.tab).path).as_deref());
                assert_eq!(notice(w.app).as_deref(), Some("Selected “main.c” for compare"));
            }
            if i <= 1 {
                // A split (the real editor_split_tab()): a second view of the
                // file in a notebook of its own, right of or below ed_nb; closed
                assert_eq!(editors_len(w.app), 2);
                let twin = crate::support::editor::list_tabs(&(*w.app).editors).last().unwrap().clone();
                assert_eq!(crate::support::text(&(*twin).path).as_deref(), crate::support::text(&(*w.tab).path).as_deref());
                assert!((*twin).buffer.ptr() == (*w.tab).buffer.ptr());
                let paned = g::gtk_widget_get_parent((*twin).nb.ptr());
                assert!(is_a(paned, g::gtk_paned_get_type()));
                assert!(g::gtk_paned_get_end_child(paned.cast()) == (*twin).nb.ptr());
                assert!(g::gtk_orientable_get_orientation(paned.cast())
                    == if i == 0 { g::GTK_ORIENTATION_HORIZONTAL } else { g::GTK_ORIENTATION_VERTICAL });
                editor_close_tab(app_static(w.app), &twin);
                assert_eq!(editors_len(w.app), 1);
                wait_ms(20);
            }
            // Line Numbers: the view's numbers toggled (the real
            // editor_toggle_line_numbers())
            assert_eq!(diff_gutter_get_line_numbers((*w.tab).view.ptr()) != 0, if i == 2 { !numbers } else { numbers });
            // The modes: the tab's (the real editor_set_tab_mode())
            if (4..=6).contains(&i) {
                assert_eq!((*w.tab).mode.get(),
                           if i == 4 { EDITOR_MODE_EMACS } else if i == 5 { EDITOR_MODE_VIM } else { EDITOR_MODE_NOTEPAD });
            }
            // Wrap Lines: the view's wrapping toggled (editor_mode_toggle_wrap)
            assert_eq!(g::gtk_text_view_get_wrap_mode((*w.tab).view.ptr().cast()),
                       if i >= 3 { g::GTK_WRAP_WORD_CHAR } else { g::GTK_WRAP_NONE });
        }
        // Copies: the notice says what
        SHOW(&w);
        click(tl(&w), "Copy Name");
        assert_eq!(notice(w.app).as_deref(), Some("Copied “main.c”"));
        SHOW(&w);
        click(tl(&w), "Copy Git Relative Path");
        assert_eq!(notice(w.app).as_deref(), Some("Copied “main.c”"));
        SHOW(&w);
        click(tl(&w), "Copy Path");
        let expected = format!("Copied “{}”", w.in_repo);
        assert_eq!(notice(w.app).as_deref(), Some(expected.as_str()));
        // Update Preview (a renderable file): paused toggled (the real
        // editor_set_preview_paused())
        set_name(&w, Some("main.md"));
        (*w.tab).preview_paused.set(true);
        SHOW(&w);
        click(tl(&w), "Update Preview");
        assert!(!(*w.tab).preview_paused.get());
        SHOW(&w);
        click(tl(&w), "Update Preview");
        assert!((*w.tab).preview_paused.get());
        events_are("");
        set_name(&w, Some("main.c"));
        // Minimap: this tab's toggled
        (*w.tab).minimap.set_ptr(minimap_new_for_view((*w.tab).view.ptr().cast(), c"editor".as_ptr()).cast());
        minimap_view_set_enabled((*w.tab).minimap.ptr().cast(), 1);
        SHOW(&w);
        click(tl(&w), "Minimap");
        assert_eq!(minimap_view_enabled((*w.tab).minimap.ptr().cast()), 0);
        SHOW(&w);
        click(tl(&w), "Minimap");
        assert_ne!(minimap_view_enabled((*w.tab).minimap.ptr().cast()), 0);
        // Compare with Saved, with HEAD on a modified buffer, with the selected file
        g::gtk_text_buffer_set_modified((*w.tab).buffer.ptr(), 1);
        SHOW(&w);
        click(tl(&w), "Compare with Saved");
        take_diffs(&w);
        events_are("[diff main.c (Saved ↔ Buffer)|main.c (Saved)|main.c (Buffer)|+1  -1  · 1 hunk|disk text|buffer text]");
        set_name(&w, None);
        SHOW(&w);
        click(tl(&w), "Compare with Saved");
        take_diffs(&w);
        let ev = events_now();
        assert!(ev.starts_with("[diff /"));
        assert!(ev.contains("/repo/main.c (Saved)|/"));
        assert!(ev.ends_with("|disk text|buffer text]"));
        events_clear();
        SHOW(&w);
        click(tl(&w), "Compare with HEAD");
        take_diffs(&w);
        events_are("[diff main.c (HEAD)|main.c (HEAD)|main.c (Buffer)|+1  -0  · 1 hunk||buffer text]");
        select_compare(Some(&w.outside));
        SHOW(&w);
        click(tl(&w), "Compare with “notes.txt”");
        take_diffs(&w);
        let both = format!("[diff notes.txt ↔ main.c|{}|{}|+1  -1  · 1 hunk|notes|disk text]", w.outside, w.in_repo);
        events_are(&both);
        // Saved file gone: nothing
        let _ = std::fs::remove_file(&w.in_repo);
        SHOW(&w);
        click(tl(&w), "Compare with Saved");
        take_diffs(&w);
        events_are("");
        // Reload from Disk: the buffer reads the file again
        set_contents(&w.in_repo, "new disk\n");
        g::gtk_text_buffer_set_modified((*w.tab).buffer.ptr(), 0);
        SHOW(&w);
        click(tl(&w), "Reload from Disk");
        let (mut a, mut e) = (iter(), iter());
        g::gtk_text_buffer_get_bounds((*w.tab).buffer.ptr(), &mut a, &mut e);
        let text = owned(g::gtk_text_buffer_get_text((*w.tab).buffer.ptr(), &a, &e, 1));
        assert_eq!(text.as_deref(), Some("new disk")); // the reload drops the last newline
        // Close Tab: the real editor_close_tab(), its page gone
        g::gtk_text_buffer_set_modified((*w.tab).buffer.ptr(), 0);
        let page = (*w.tab).container.ptr();
        assert!(g::gtk_notebook_page_num(w.ed_nb.cast(), page) >= 0);
        SHOW(&w);
        click(tl(&w), "Close Tab");
        assert!((*w.app).editors.borrow().is_empty());
        assert_eq!(g::gtk_notebook_page_num(w.ed_nb.cast(), page), -1);
        events_are("");
    }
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
        let other = label_new(c"2");
        append(w.ed_nb, other, null_mut());
        add_up_neighbor(&mut w);
        // SAFETY: the world's app, tab and widgets
        unsafe {
            let page = (*w.tab).container.ptr();
            SHOW(&w);
            click(tl(&w), mv);
            events_are("");
            let nb = (*w.tab).nb.ptr();
            assert!(crate::support::editor::is_tab((*w.app).last_focused(), &w.tab));
            assert!(g::gtk_notebook_get_tab_label(nb.cast(), page) == (*w.tab).tab_label.ptr());
            assert_ne!(g::gtk_notebook_get_tab_reorderable(nb.cast(), page), 0);
            assert_ne!(g::gtk_notebook_get_tab_detachable(nb.cast(), page), 0);
            assert_current_in(page, nb);
            assert_current_in(other, w.ed_nb); // left alone in ed_nb
            assert_ne!(g::gtk_widget_get_visible((*w.app).editor_box.ptr()), 0);
            if i == 1 {
                // toward the preview: into it
                assert!(nb == (*w.app).notebook.ptr());
                assert_eq!(g::gtk_notebook_page_num(nb.cast(), page), 1);
            } else if i == 2 {
                // the neighbour
                assert!(nb == w.up_nb);
            } else {
                // ed_nb split: the new notebook right of it, or below
                let paned = g::gtk_widget_get_parent(nb);
                assert!(is_a(paned, g::gtk_paned_get_type()));
                assert!(g::gtk_widget_get_parent(paned) == (*w.app).editor_box.ptr());
                assert!(g::gtk_paned_get_start_child(paned.cast()) == w.ed_nb);
                assert!(g::gtk_paned_get_end_child(paned.cast()) == nb);
                assert_eq!(g::gtk_orientable_get_orientation(paned.cast()),
                           if i == 0 { g::GTK_ORIENTATION_HORIZONTAL } else { g::GTK_ORIENTATION_VERTICAL });
                assert_eq!(borrowed(g::gtk_widget_get_name(nb)), Some("editor-notebook"));
                assert_eq!(borrowed(g::gtk_notebook_get_group_name(nb.cast())), Some("editor-tabs"));
            }
        }
        world_free(w);
    }
}

unsafe fn on_close(child: *mut GtkWidget, data: *mut c_void) {
    // SAFETY: a widget, the C string of the test
    let s = unsafe {
        format!("[on_close {} {}]", borrowed(g::gtk_widget_get_name(child)).unwrap_or(""),
                borrowed(data as *const c_char).unwrap_or(""))
    };
    EVENTS.with(|e| e.borrow_mut().push_str(&s));
}

unsafe fn on_extra(child: *mut GtkWidget, data: *mut c_void) {
    // SAFETY: a widget, the C string of the test
    let s = unsafe {
        format!("[on_extra {} {}]", borrowed(g::gtk_widget_get_name(child)).unwrap_or(""),
                borrowed(data as *const c_char).unwrap_or(""))
    };
    EVENTS.with(|e| e.borrow_mut().push_str(&s));
}

const D: *mut c_void = c"d".as_ptr() as *mut c_void;

/// on_close() / on_extra() as the menu takes them, given D
fn closing() -> EditorPageCloseFunc {
    Rc::new(|child| unsafe { on_close(child, D) })
}

fn extra() -> EditorPageCloseFunc {
    Rc::new(|child| unsafe { on_extra(child, D) })
}

fn page_menu() {
    if no_display() {
        return;
    }
    let mut w = world_new(true, EDITOR_MODE_NOTEPAD);
    // SAFETY: the world's app and widgets
    unsafe {
        // A movable page alone in ed_nb (the editor tab gone)
        let child = label_new(c"p");
        g::gtk_widget_set_name(child, c"page".as_ptr());
        editor_page_set_movable(child);
        append(w.ed_nb, child, label_new(c"p"));
        g::gtk_notebook_remove_page(w.ed_nb.cast(), 0);
        (*w.app).editors.borrow_mut().clear();
        (*w.app).editors.borrow_mut().clear();
        let target = label_new(c"target");
        g::gtk_box_append(g::gtk_widget_get_parent((*w.app).editor_box.ptr()).cast(), target);
        wait_allocated(target);
        editor_page_show_context_menu(app_static(w.app), child, target, Some(closing()));
        assert_menu(target, "Move Left [Ctrl+Alt+Left];-;Close Tab [Ctrl+W]");
        click(target, "Close Tab");
        events_are("[on_close page d]");
        // No close: no Close Tab
        editor_page_show_context_menu(app_static(w.app), child, target, None);
        assert_menu(target, "Move Left [Ctrl+Alt+Left]");
        close_menu(target);
        // An extra item first
        editor_page_show_context_menu_extra(app_static(w.app), child, target, Some(closing()), c"Extra".as_ptr(), Some(extra()));
        assert_menu(target, "Extra;-;Move Left [Ctrl+Alt+Left];-;Close Tab [Ctrl+W]");
        click(target, "Extra");
        events_are("[on_extra page d]");
        // Without its function: no extra item
        editor_page_show_context_menu_extra(app_static(w.app), child, target, Some(closing()), c"Extra".as_ptr(), None);
        assert_menu(target, "Move Left [Ctrl+Alt+Left];-;Close Tab [Ctrl+W]");
        close_menu(target);
        // Outside the editor box (the terminal panel), in no notebook: no moves
        let outside = g::gtk_notebook_get_nth_page(w.outside_nb.cast(), 0);
        g::gtk_widget_set_name(outside, c"out".as_ptr());
        editor_page_show_context_menu_extra(app_static(w.app), outside, target, Some(closing()), c"Extra".as_ptr(), Some(extra()));
        assert_menu(target, "Extra;-;Close Tab [Ctrl+W]");
        close_menu(target);
        let loose: *mut GtkWidget = glib::gobject_ffi::g_object_ref_sink(label_new(c"loose").cast()).cast();
        editor_page_show_context_menu(app_static(w.app), loose, target, Some(closing()));
        assert_menu(target, "Close Tab [Ctrl+W]");
        close_menu(target);
        glib::gobject_ffi::g_object_unref(loose.cast());
        // Move Left: into the preview notebook; ed_nb left empty goes, the
        // editor panel hides
        editor_page_show_context_menu(app_static(w.app), child, target, Some(closing()));
        click(target, "Move Left");
        assert_current_in(child, (*w.app).notebook.ptr());
        assert_eq!(g::gtk_notebook_get_n_pages((*w.app).notebook.ptr().cast()), 2);
        assert!(g::gtk_widget_get_first_child((*w.app).editor_box.ptr()).is_null());
        assert_eq!(g::gtk_widget_get_visible((*w.app).editor_box.ptr()), 0);
        assert_ne!(g::gtk_notebook_get_tab_detachable((*w.app).notebook.ptr().cast(), child), 0);
        w.ed_nb = null_mut();
        // The preview notebook: away from the preview's side only, each into a
        // notebook of the editor panel (made when there is none), the preview
        // back on its first page
        const MOVES: [&str; 3] = ["Move Up", "Move Down", "Move Right"];
        let mut panel_nb: *mut GtkWidget = null_mut();
        for mv in MOVES {
            g::gtk_notebook_set_current_page((*w.app).notebook.ptr().cast(), 1);
            editor_page_show_context_menu(app_static(w.app), child, target, Some(closing()));
            assert_menu(target,
                        "Move Right [Ctrl+Alt+Right];Move Down [Ctrl+Alt+Down];Move Up [Ctrl+Alt+Up];-;Close Tab [Ctrl+W]");
            click(target, mv);
            assert!(!(*w.app).editor_notebook.ptr().is_null());
            if panel_nb.is_null() {
                panel_nb = (*w.app).editor_notebook.ptr();
            }
            assert!((*w.app).editor_notebook.ptr() == panel_nb); // made once
            assert!(g::gtk_widget_get_parent(panel_nb) == (*w.app).editor_box.ptr());
            assert_current_in(child, panel_nb);
            assert_ne!(g::gtk_widget_get_visible((*w.app).editor_box.ptr()), 0);
            assert_eq!(g::gtk_notebook_get_current_page((*w.app).notebook.ptr().cast()), 0);
            editor_move_page_to(app_static(w.app), child, (*w.app).notebook.ptr().cast(), -1);
            assert_current_in(child, (*w.app).notebook.ptr());
        }
        events_are("");
        editor_page_show_context_menu(app_static(w.app), null_mut(), target, Some(closing()));
        editor_page_show_context_menu(app_static(w.app), child, null_mut(), Some(closing()));
        assert!(popover_of(target).is_null());
    }
    world_free(w);
}

fn emit_click(label: *mut GtkWidget, button: c_uint, signal: &std::ffi::CStr) {
    let mut found = 0;
    // SAFETY: the label's controllers; "pressed" / "released" take (gint,
    // gdouble, gdouble)
    unsafe {
        let ctls = g::gtk_widget_observe_controllers(label);
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(ctls) {
            let c = gtk4::gio::ffi::g_list_model_get_item(ctls, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0
                && g::gtk_gesture_single_get_button(c.cast()) == button
            {
                glib::gobject_ffi::g_signal_emit_by_name(c.cast(), signal.as_ptr(), 1 as c_int, 3.0f64, 4.0f64);
                found += 1;
            }
            glib::gobject_ffi::g_object_unref(c.cast());
        }
        glib::gobject_ffi::g_object_unref(ctls.cast());
    }
    assert_eq!(found, 1);
}

fn label_clicks() {
    if no_display() {
        return;
    }
    let w = world_new(true, EDITOR_MODE_NOTEPAD);
    // SAFETY: the world's app, tab and widgets
    unsafe {
        editor_tab_label_connect(&w.tab);
        emit_click(tl(&w), gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as c_uint, c"pressed");
        assert!(!popover_of(tl(&w)).is_null());
        close_menu(tl(&w));
        assert!((*w.app).last_focused().is_none());
        emit_click(tl(&w), gtk4::gdk::ffi::GDK_BUTTON_PRIMARY as c_uint, c"pressed");
        assert!(crate::support::editor::is_tab((*w.app).last_focused(), &w.tab));
        wait_ms(20);
        assert_ne!(g::gtk_widget_has_focus((*w.tab).view.ptr()), 0);
        events_are("");
        // No app: nothing
        (*w.tab).app.set(None);
        emit_click(tl(&w), gtk4::gdk::ffi::GDK_BUTTON_MIDDLE as c_uint, c"released");
        emit_click(tl(&w), gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as c_uint, c"pressed");
        assert!(popover_of(tl(&w)).is_null());
        assert!(!(*w.app).editors.borrow().is_empty());
        (*w.tab).app.set(w.app.as_ref());
        // The middle button released: closed (the real editor_close_tab())
        emit_click(tl(&w), gtk4::gdk::ffi::GDK_BUTTON_MIDDLE as c_uint, c"pressed");
        assert!(!(*w.app).editors.borrow().is_empty());
        emit_click(tl(&w), gtk4::gdk::ffi::GDK_BUTTON_MIDDLE as c_uint, c"released");
        assert!((*w.app).editors.borrow().is_empty());
        events_are("");
    }
    world_free(w);
}
