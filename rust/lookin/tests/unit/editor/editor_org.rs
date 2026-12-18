//! editor_org: which tabs are Org, folding (startup, TAB on headings and
//! drawers, Shift+TAB, show all, the cursor revealing a fold), structure
//! editing (promote, demote, moves with their folds, new headings and
//! items), TODO keywords, priorities, tags, checkboxes and cookies, tables,
//! timestamps, templates, the prompts (dates, tags, links, regexps), links
//! opened, navigation, the C-c prefixes and their messages, the keys
//! claimed, the M-x names, the tab label updated (the real
//! editor_tab_label_update()). The files opened are seen by the editor's
//! open hook, the URI launcher and the clock go through their hooks, the
//! Emacs minibuffer is real; Vim tabs have a real engine (Insert mode
//! unless set otherwise).

use crate::support::app::gstr;
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor::editor_set_open_hook;
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use lookin::editor::editor_emacs::emacs_build_ui;
use lookin::editor::editor_modes_private::{EditorModeState, EMACS_MINI_CALLBACK, EMACS_PREFIX_CTRL_X,
                                           EMACS_PREFIX_NONE};
use lookin::editor::editor_org::{
    orgmode_editor_add_command_names, orgmode_editor_claims_key, orgmode_editor_command, orgmode_editor_handle_key,
    orgmode_editor_init, orgmode_editor_is_org, orgmode_editor_reset_visibility,
};
use lookin::test_hooks;
use lookin::vim::vim_engine::{vim_engine_feed, vim_engine_free, vim_engine_new, vim_engine_reset, VimHost};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "editor_org",
    display: true,
    cases: &[
        ("is_org", is_org),
        ("folding", folding),
        ("structure", structure),
        ("todo_priority_tags", todo_priority_tags),
        ("dates", dates),
        ("tables_templates", tables_templates),
        ("links_navigation", links_navigation),
        ("sparse_prefixes", sparse_prefixes),
    ],
    init: Some(init),
    ..Suite::BASE
};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    static CUR: Cell<*mut World> = const { Cell::new(null_mut()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    // SAFETY: the open hook of the suite
    unsafe { editor_set_open_hook(Some(on_open)) };
    test_hooks::URI_LAUNCHER_LAUNCH.set(Some(uri_launch));
    test_hooks::DATE_TIME_NEW_NOW_LOCAL.set(Some(now_local));
}

fn events_push(s: &str) {
    EVENTS.with(|e| e.borrow_mut().push_str(s));
}

fn events_clear() {
    EVENTS.with(|e| e.borrow_mut().clear());
}

/// The editor's open hook (a file without a tab): the file opened
unsafe extern "C" fn on_open(_app: *mut AppData, name: *const c_char, full: *const c_char, _dedicated: c_int) -> c_int {
    let full = borrowed(full).unwrap_or("");
    events_push(&format!("[open {} {}]", borrowed(name).unwrap_or("(null)"),
                         &full[full.rfind('/').map_or(0, |i| i + 1)..]));
    1
}

unsafe fn uri_launch(launcher: *mut c_void, _parent: *mut c_void, _cancellable: *mut c_void, _callback: *mut c_void,
                     _data: *mut c_void) {
    // SAFETY: a URI launcher
    let uri = unsafe { borrowed(g::gtk_uri_launcher_get_uri(launcher.cast())) }.unwrap_or("");
    let last = &uri[uri.rfind('/').unwrap_or(0)..];
    events_push(&format!("[launch {}]", if uri.starts_with("file://") { &last[1..] } else { uri }));
}

/// Wednesday 4 November 2026, 10:07
unsafe fn now_local() -> *mut c_void {
    // SAFETY: a new local time
    unsafe { glib::ffi::g_date_time_new_local(2026, 11, 4, 10, 7, 30.0).cast() }
}

// ---------------------------------------------------------------------------

#[repr(C)]
struct World {
    app: *mut AppData,
    tab: EditorTab,
    st: EditorModeState,
    win: *mut GtkWidget,
}

fn iter() -> g::GtkTextIter {
    // SAFETY: a plain struct, filled by GTK before use
    unsafe { std::mem::zeroed() }
}

/// Vim's Insert mode on or off: the engine of the tab (made the first
/// time), the cursor left where it is
fn set_inserting(w: *mut World, on: bool) {
    // SAFETY: the world's tab, buffer and engine; the host lives as long as
    // the program
    unsafe {
        if (*w).st.vim.is_null() {
            let host: &'static VimHost = Box::leak(Box::new(VimHost::default()));
            (*w).st.vim = vim_engine_new((*w).tab.buffer, host, (&mut (*w).tab as *mut EditorTab).cast());
        }
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_mark((*w).tab.buffer, &mut it, g::gtk_text_buffer_get_insert((*w).tab.buffer));
        let at = g::gtk_text_iter_get_offset(&it);
        vim_engine_reset((*w).st.vim);
        if on {
            vim_engine_feed((*w).st.vim, 'i' as u32);
        }
        g::gtk_text_buffer_get_iter_at_offset((*w).tab.buffer, &mut it, at);
        g::gtk_text_buffer_place_cursor((*w).tab.buffer, &it);
    }
}

/// The Emacs echo area
fn echo_now() -> String {
    // SAFETY: the current world's echo label
    unsafe { borrowed(g::gtk_label_get_text((*CUR.get()).st.emacs_mb_echo.cast())).unwrap_or("").to_string() }
}

fn echo_clear() {
    // SAFETY: the current world's echo label
    unsafe { g::gtk_label_set_text((*CUR.get()).st.emacs_mb_echo.cast(), c"".as_ptr()) };
}

/// The prompt opened since the last look, as events: emacs_prompt() sets
/// the prompt label, emptied here once seen
fn flush_prompt() {
    let cur = CUR.get();
    if cur.is_null() {
        return;
    }
    // SAFETY: the current world's minibuffer
    unsafe {
        let st = &mut (*cur).st;
        let l = st.emacs_mb_prompt;
        let text = borrowed(g::gtk_label_get_text(l.cast())).unwrap_or("").to_string();
        if st.emacs_mini_mode != EMACS_MINI_CALLBACK || text.is_empty() {
            return;
        }
        events_push(&format!("[prompt '{}' '{}' {}]", text,
                             borrowed(g::gtk_editable_get_text(st.emacs_mb_entry.cast())).unwrap_or(""),
                             borrowed(st.emacs_prompt_data).unwrap_or("-")));
        if !st.emacs_completions.is_null() {
            events_push(&format!("[completions {}", st.emacs_complete_word));
            for &c in lookin::glib::ptr_array_items::<c_char>(st.emacs_completions.cast()) {
                events_push(&format!(" {}", borrowed(c).unwrap_or("")));
            }
            events_push("]");
        }
        g::gtk_label_set_text(l.cast(), c"".as_ptr());
    }
}

/// The tab label's text (set by editor_tab_label_update(): the name, a dot
/// when modified) and its icon, then "-" again
fn label_was(w: *mut World, text: &str) {
    // SAFETY: the world's tab label
    unsafe {
        let label = g::gtk_widget_get_last_child((*w).tab.tab_label);
        assert_eq!(borrowed(g::gtk_label_get_text(label.cast())), Some(text));
        assert_ne!(g::gtk_image_get_storage_type(g::gtk_widget_get_first_child((*w).tab.tab_label).cast()),
                   g::GTK_IMAGE_EMPTY);
        g::gtk_label_set_text(label.cast(), c"-".as_ptr());
    }
}

fn events_now() -> String {
    flush_prompt();
    EVENTS.with(|e| e.borrow().clone())
}

fn world_new(name: &str, mode: c_int, text: &str) -> *mut World {
    // SAFETY: GTK started; a zeroed World (valid zeroed)
    unsafe {
        let w = Box::into_raw(Box::new(std::mem::zeroed::<World>()));
        (*w).app = glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        (*w).win = g::gtk_window_new();
        (*(*w).app).window = (*w).win.cast();
        (*w).tab.app = (*w).app;
        (*w).tab.name = gstr(name);
        (*w).tab.mode = mode;
        (*w).tab.mode_state = (&mut (*w).st as *mut EditorModeState).cast();
        (*w).st.tab = &mut (*w).tab;
        (*w).st.np_status_label = glib::gobject_ffi::g_object_ref_sink(g::gtk_label_new(c"".as_ptr()).cast()).cast();
        (*w).tab.buffer = g::gtk_text_buffer_new(null_mut());
        let c = cstr(text);
        g::gtk_text_buffer_set_text((*w).tab.buffer, c.as_ptr(), -1);
        let mut s = iter();
        g::gtk_text_buffer_get_start_iter((*w).tab.buffer, &mut s);
        g::gtk_text_buffer_place_cursor((*w).tab.buffer, &s);
        (*w).tab.view = g::gtk_text_view_new_with_buffer((*w).tab.buffer);
        g::gtk_window_set_child((*w).win.cast(), (*w).tab.view);
        (*w).tab.tab_label =
            glib::gobject_ffi::g_object_ref_sink(g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0).cast()).cast();
        g::gtk_box_append((*w).tab.tab_label.cast(), g::gtk_image_new());
        g::gtk_box_append((*w).tab.tab_label.cast(), g::gtk_label_new(c"-".as_ptr()));
        emacs_build_ui(&mut (*w).tab, &mut (*w).st);
        glib::gobject_ffi::g_object_ref_sink((*w).st.emacs_box.cast());
        CUR.set(w);
        events_clear();
        (*w).st.vim_cl_echo = glib::gobject_ffi::g_object_ref_sink(g::gtk_label_new(c"".as_ptr()).cast()).cast();
        if mode == EDITOR_MODE_VIM {
            set_inserting(w, true);
        }
        w
    }
}

fn world_free(w: *mut World) {
    // SAFETY: a world of world_new(), freed once
    unsafe {
        glib::gobject_ffi::g_signal_handlers_disconnect_matched((*w).tab.buffer.cast(),
                                                                glib::gobject_ffi::G_SIGNAL_MATCH_DATA, 0, 0,
                                                                null_mut(), null_mut(),
                                                                (&mut (*w).tab as *mut EditorTab).cast());
        g::gtk_window_destroy((*w).win.cast());
        glib::gobject_ffi::g_object_unref((*w).tab.buffer.cast());
        glib::gobject_ffi::g_object_unref((*w).st.np_status_label.cast());
        glib::gobject_ffi::g_object_unref((*w).st.vim_cl_echo.cast());
        glib::gobject_ffi::g_object_unref((*w).tab.tab_label.cast());
        if !(*w).st.vim.is_null() {
            vim_engine_free((*w).st.vim);
        }
        glib::ffi::g_free((*w).tab.name.cast());
        glib::ffi::g_free((*w).tab.path.cast());
        glib::ffi::g_free((*w).app.cast());
        glib::gobject_ffi::g_object_unref((*w).st.emacs_box.cast());
        glib::ffi::g_free((*w).st.emacs_prompt_data.cast());
        if !(*w).st.emacs_completions.is_null() {
            glib::ffi::g_ptr_array_unref((*w).st.emacs_completions.cast());
        }
        drop(Box::from_raw(w));
    }
    CUR.set(null_mut());
}

fn tabp(w: *mut World) -> *mut EditorTab {
    // SAFETY: a world
    unsafe { &mut (*w).tab }
}

fn buf(w: *mut World) -> *mut g::GtkTextBuffer {
    // SAFETY: a world
    unsafe { (*w).tab.buffer }
}

fn text_of(w: *mut World) -> String {
    // SAFETY: the world's buffer
    unsafe {
        let (mut a, mut e) = (iter(), iter());
        g::gtk_text_buffer_get_bounds(buf(w), &mut a, &mut e);
        owned(g::gtk_text_buffer_get_text(buf(w), &a, &e, 1)).unwrap_or_default()
    }
}

fn assert_text(w: *mut World, expected: &str) {
    assert_eq!(text_of(w), expected);
}

/// The lines hidden by the fold tag, as "0110..."
fn hidden_of(w: *mut World) -> String {
    let mut s = String::new();
    // SAFETY: the world's buffer, its tags
    unsafe {
        let t = g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(buf(w)), c"org_folded".as_ptr());
        for i in 0..g::gtk_text_buffer_get_line_count(buf(w)) {
            let mut it = iter();
            g::gtk_text_buffer_get_iter_at_line(buf(w), &mut it, i);
            s.push(if !t.is_null() && g::gtk_text_iter_has_tag(&it, t) != 0 { '1' } else { '0' });
        }
    }
    s
}

fn assert_hidden(w: *mut World, expected: &str) {
    assert_eq!(hidden_of(w), expected);
}

fn cursor_at(w: *mut World, line: i32, col: i32) {
    // SAFETY: the world's buffer
    unsafe {
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_line_offset(buf(w), &mut it, line, col);
        g::gtk_text_buffer_place_cursor(buf(w), &it);
    }
}

fn cursor_is(w: *mut World, line: i32, col: i32) {
    // SAFETY: the world's buffer
    unsafe {
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_mark(buf(w), &mut it, g::gtk_text_buffer_get_insert(buf(w)));
        assert_eq!(g::gtk_text_iter_get_line(&it), line);
        assert_eq!(g::gtk_text_iter_get_line_offset(&it), col);
    }
}

fn key(w: *mut World, keyval: i32, mods: gdk::GdkModifierType) -> bool {
    // SAFETY: the world's app and tab
    unsafe { orgmode_editor_handle_key((*w).app, tabp(w), keyval as c_uint, mods as c_uint) != 0 }
}

fn claims(w: *mut World, keyval: i32, mods: gdk::GdkModifierType) -> bool {
    // SAFETY: the world's tab
    unsafe { orgmode_editor_claims_key(tabp(w), keyval as c_uint, mods as c_uint) != 0 }
}

fn command(w: *mut World, name: &str) -> bool {
    let c = cstr(name);
    // SAFETY: the world's tab
    unsafe { orgmode_editor_command(tabp(w), c.as_ptr()) != 0 }
}

/// C-c then a key (with Ctrl or not)
fn cc(w: *mut World, keyval: i32, ctrl: bool) {
    assert!(key(w, gdk::GDK_KEY_c, gdk::GDK_CONTROL_MASK));
    assert_eq!(echo_now(), "C-c-");
    assert!(key(w, keyval, if ctrl { gdk::GDK_CONTROL_MASK } else { 0 }));
}

fn echo_is(expected: &str) {
    assert_eq!(echo_now(), expected);
}

fn events_are(expected: &str) {
    flush_prompt();
    EVENTS.with(|e| {
        assert_eq!(*e.borrow(), expected);
        e.borrow_mut().clear();
    });
}

/// The answer typed in the minibuffer (RET)
fn answer(text: &str) {
    flush_prompt();
    let cur = CUR.get();
    let c = cstr(text);
    // SAFETY: the current world's minibuffer
    unsafe {
        let st = &mut (*cur).st;
        assert_eq!(st.emacs_mini_mode, EMACS_MINI_CALLBACK);
        assert!(st.emacs_prompt_cb.is_some());
        g::gtk_editable_set_text(st.emacs_mb_entry.cast(), c.as_ptr());
        glib::gobject_ffi::g_signal_emit_by_name(st.emacs_mb_entry.cast(), c"activate".as_ptr());
    }
}

fn set_text(w: *mut World, text: &str) {
    let c = cstr(text);
    // SAFETY: the world's buffer
    unsafe { g::gtk_text_buffer_set_text(buf(w), c.as_ptr(), -1) };
}

fn label_text(l: *mut GtkWidget) -> String {
    // SAFETY: a label
    unsafe { borrowed(g::gtk_label_get_text(l.cast())).unwrap_or("").to_string() }
}

fn label_label(l: *mut GtkWidget) -> String {
    // SAFETY: a label
    unsafe { borrowed(g::gtk_label_get_label(l.cast())).unwrap_or("").to_string() }
}

// ---------------------------------------------------------------------------

fn is_org() {
    if no_display() {
        return;
    }
    let w = world_new("a.org", EDITOR_MODE_NOTEPAD, "");
    // SAFETY: the world's tab, NULL
    unsafe {
        assert_ne!(orgmode_editor_is_org(tabp(w)), 0);
        (*w).tab.text_mode = 1;
        assert_eq!(orgmode_editor_is_org(tabp(w)), 0);
        (*w).tab.mode = EDITOR_MODE_ORGMODE;
        assert_ne!(orgmode_editor_is_org(tabp(w)), 0);
        (*w).tab.mode = EDITOR_MODE_EMACS;
        (*w).tab.text_mode = 0;
        glib::ffi::g_free((*w).tab.name.cast());
        (*w).tab.name = gstr("a.txt");
        assert_eq!(orgmode_editor_is_org(tabp(w)), 0);
        glib::ffi::g_free((*w).tab.name.cast());
        (*w).tab.name = null_mut();
        assert_eq!(orgmode_editor_is_org(tabp(w)), 0);
        assert_eq!(orgmode_editor_is_org(null_mut()), 0);
        // Not Org: keys, commands and names are not taken
        assert!(!key(w, gdk::GDK_KEY_Tab, 0));
        assert!(!command(w, "org-cycle"));
        let names = glib::ffi::g_ptr_array_new_with_free_func(Some(glib::ffi::g_free));
        orgmode_editor_add_command_names(tabp(w), names.cast());
        assert_eq!((*names).len, 0);
        (*w).tab.mode = EDITOR_MODE_ORGMODE;
        orgmode_editor_add_command_names(tabp(w), names.cast());
        assert_eq!((*names).len, 44);
        let name = |i: usize| borrowed(*(*names).pdata.add(i) as *const c_char);
        assert_eq!(name(0), Some("org-cycle"));
        assert_eq!(name(2), Some("org-shifttab"));
        assert_eq!(name(43), Some("org-table-align"));
        glib::ffi::g_ptr_array_unref(names);
        assert!(!command(w, "org-nothing"));
        // No mode state: no key
        (*w).tab.mode_state = null_mut();
        assert!(!key(w, gdk::GDK_KEY_Tab, 0));
        assert!(!claims(w, gdk::GDK_KEY_Left, gdk::GDK_ALT_MASK));
    }
    world_free(w);
}

const DOC: &str = concat!(
    "#+STARTUP: overview\n",
    "* One\n",
    "text one\n",
    "** Two\n",
    "text two\n",
    "* Three\n",
    ":PROPERTIES:\n",
    ":ID: 1\n",
    ":END:\n",
    "body"
);

fn folding() {
    if no_display() {
        return;
    }
    let w = world_new("a.org", EDITOR_MODE_ORGMODE, DOC);
    cursor_at(w, 4, 0);
    // SAFETY: the world's tab
    unsafe { orgmode_editor_init(tabp(w)) };
    assert_hidden(w, "0011101111");
    cursor_is(w, 1, 0); // the cursor left the hidden lines
    // TAB on a folded heading: its children, then the subtree, then folded
    assert!(key(w, gdk::GDK_KEY_Tab, 0));
    echo_is("CHILDREN");
    assert_hidden(w, "0000101111");
    assert!(key(w, gdk::GDK_KEY_Tab, 0));
    echo_is("SUBTREE");
    assert_hidden(w, "0000001111");
    assert!(key(w, gdk::GDK_KEY_Tab, 0));
    echo_is("FOLDED");
    assert_hidden(w, "0011101111");
    // A heading without children: its drawer stays folded
    cursor_at(w, 5, 0);
    assert!(key(w, gdk::GDK_KEY_Tab, 0));
    echo_is("SUBTREE (NO CHILDREN)");
    assert_hidden(w, "0011100110");
    // A drawer shows and folds
    cursor_at(w, 6, 0);
    assert!(key(w, gdk::GDK_KEY_Tab, 0));
    echo_is("Shown");
    assert_hidden(w, "0011100000");
    assert!(key(w, gdk::GDK_KEY_Tab, 0));
    echo_is("Folded");
    assert_hidden(w, "0011100110");
    // Nothing to fold: TAB not taken, the command says so
    cursor_at(w, 0, 0);
    assert!(!key(w, gdk::GDK_KEY_Tab, 0));
    assert!(command(w, "org-cycle"));
    echo_is("Nothing to fold here");
    // Global cycling: OVERVIEW -> CONTENTS -> SHOW ALL -> OVERVIEW
    assert!(key(w, gdk::GDK_KEY_ISO_Left_Tab, gdk::GDK_SHIFT_MASK));
    echo_is("CONTENTS");
    assert_hidden(w, "0010101111");
    assert!(key(w, gdk::GDK_KEY_Tab, gdk::GDK_SHIFT_MASK));
    echo_is("SHOW ALL");
    assert_hidden(w, "0000000000");
    assert!(command(w, "org-global-cycle"));
    echo_is("OVERVIEW");
    assert_hidden(w, "0011101111");
    // The cursor moved into a fold reveals the entry and its parents
    cursor_at(w, 4, 2);
    assert_hidden(w, "0010001111");
    // Show all
    assert!(command(w, "org-show-all"));
    echo_is("SHOW ALL");
    assert_hidden(w, "0000000000");
    assert!(key(w, gdk::GDK_KEY_ISO_Left_Tab, 0));
    echo_is("OVERVIEW");
    // Text mode: reset shows everything
    // SAFETY: the world's tab
    unsafe {
        (*w).tab.text_mode = 1;
        (*w).tab.mode = EDITOR_MODE_EMACS;
        orgmode_editor_reset_visibility(tabp(w));
    }
    assert_hidden(w, "0000000000");
    world_free(w);

    // An empty heading, #+STARTUP: content, Vim and Notepad messages
    let w = world_new("a.org", EDITOR_MODE_VIM, "#+STARTUP: content\n* A\n* B\nx\n** C\ny");
    // SAFETY: the world's tab
    unsafe { orgmode_editor_init(tabp(w)) };
    assert_hidden(w, "000101");
    cursor_at(w, 1, 0);
    assert!(key(w, gdk::GDK_KEY_Tab, 0));
    // SAFETY: the world's state and tab
    unsafe {
        assert_eq!(label_text((*w).st.vim_cl_echo), "EMPTY ENTRY"); // vim_echo
        (*w).tab.mode = EDITOR_MODE_NOTEPAD;
        cursor_at(w, 2, 0);
        assert!(key(w, gdk::GDK_KEY_Tab, 0));
        assert_eq!(label_label((*w).st.np_status_label), "CHILDREN");
    }
    world_free(w);

    // OVERVIEW folds only the level-1 subtrees; the cursor in a deep fold
    // reveals every parent
    let w = world_new("a.org", EDITOR_MODE_ORGMODE, "#+STARTUP: overview\n** X\nx\n* A\n** B\n*** C\nc");
    // SAFETY: the world's tab
    unsafe { orgmode_editor_init(tabp(w)) };
    assert_hidden(w, "0000111");
    cursor_at(w, 6, 0);
    assert_hidden(w, "0000000");
    world_free(w);
}

fn structure() {
    if no_display() {
        return;
    }
    let alt = gdk::GDK_ALT_MASK;
    let shift = gdk::GDK_SHIFT_MASK;
    let ctrl = gdk::GDK_CONTROL_MASK;
    let w = world_new("a.org", EDITOR_MODE_ORGMODE, "* A\na\n** B\n* C\nc");
    // SAFETY: the world's tab
    unsafe { orgmode_editor_reset_visibility(tabp(w)) };
    command(w, "org-show-all");
    // Demote a heading, then its subtree
    cursor_at(w, 0, 2);
    assert!(claims(w, gdk::GDK_KEY_Right, alt));
    assert!(!claims(w, gdk::GDK_KEY_Right, alt | ctrl));
    assert!(!claims(w, gdk::GDK_KEY_Up, alt));
    assert!(key(w, gdk::GDK_KEY_Right, alt));
    assert_text(w, "** A\na\n** B\n* C\nc");
    events_are("");
    label_was(w, "a.org  \u{2022}");
    // SAFETY: the world's buffer
    unsafe { g::gtk_text_buffer_set_modified(buf(w), 0) };
    assert!(key(w, gdk::GDK_KEY_Left, alt));
    assert!(key(w, gdk::GDK_KEY_Right, alt | shift));
    assert_text(w, "** A\na\n*** B\n* C\nc");
    assert!(key(w, gdk::GDK_KEY_Left, alt | shift));
    assert_text(w, "* A\na\n** B\n* C\nc");
    // Move the subtree down: folds travel with it
    cursor_at(w, 3, 0);
    key(w, gdk::GDK_KEY_Tab, 0);
    assert_hidden(w, "00001");
    cursor_at(w, 0, 0);
    assert!(key(w, gdk::GDK_KEY_Down, alt));
    assert_text(w, "* C\nc\n* A\na\n** B");
    assert_hidden(w, "01000");
    cursor_is(w, 2, 0);
    assert!(!key(w, gdk::GDK_KEY_Down, alt | shift));
    assert!(key(w, gdk::GDK_KEY_Up, alt));
    assert_text(w, "* A\na\n** B\n* C\nc");
    assert_hidden(w, "00001");
    command(w, "org-show-all");
    // New headings: M-RET, M-S-RET (TODO), C-RET after the subtree
    cursor_at(w, 0, 3);
    assert!(key(w, gdk::GDK_KEY_Return, alt));
    assert_text(w, "* A\na\n** B\n* \n* C\nc");
    assert!(key(w, gdk::GDK_KEY_Return, alt | shift));
    assert_text(w, "* A\na\n** B\n* \n* TODO \n* C\nc");
    cursor_at(w, 0, 0);
    assert!(key(w, gdk::GDK_KEY_Return, ctrl));
    assert_text(w, "* A\na\n** B\n* \n* \n* TODO \n* C\nc");
    assert!(key(w, gdk::GDK_KEY_Return, ctrl | shift));
    assert_text(w, "* A\na\n** B\n* \n* TODO \n* \n* TODO \n* C\nc");
    world_free(w);

    // Lists: M-RET new item (checkbox with Shift), indent, move, bullets
    let w = world_new("a.org", EDITOR_MODE_EMACS, "- one\n- two");
    cursor_at(w, 0, 5);
    assert!(claims(w, gdk::GDK_KEY_Left, alt));
    assert!(key(w, gdk::GDK_KEY_Return, alt));
    assert_text(w, "- one\n- \n- two");
    assert!(key(w, gdk::GDK_KEY_Return, alt | shift));
    assert_text(w, "- one\n- \n- [ ] \n- two");
    cursor_at(w, 3, 2);
    assert!(key(w, gdk::GDK_KEY_Up, alt));
    assert_text(w, "- one\n- \n- two\n- [ ] ");
    assert!(!key(w, gdk::GDK_KEY_Up, alt | shift));
    cursor_at(w, 2, 0);
    assert!(key(w, gdk::GDK_KEY_Right, alt));
    assert_text(w, "- one\n- \n  - two\n- [ ] ");
    assert!(key(w, gdk::GDK_KEY_Right, shift));
    assert_text(w, "- one\n- \n  + two\n- [ ] ");
    assert!(!key(w, gdk::GDK_KEY_Up, shift));
    // A full item: TAB leaves it; an empty item: TAB indents it
    cursor_at(w, 0, 5);
    assert!(!key(w, gdk::GDK_KEY_Tab, 0));
    cursor_at(w, 1, 2);
    assert!(key(w, gdk::GDK_KEY_Tab, 0));
    assert_text(w, "- one\n  - \n    + two\n- [ ] ");
    // Ctrl+Space on a checkbox toggles it; elsewhere it is not taken
    cursor_at(w, 3, 0);
    assert!(key(w, gdk::GDK_KEY_space, ctrl));
    assert_text(w, "- one\n  - \n    + two\n- [X] ");
    cursor_at(w, 0, 0);
    assert!(!key(w, gdk::GDK_KEY_space, ctrl));
    // C-c * makes a heading
    cc(w, gdk::GDK_KEY_asterisk, false);
    assert_text(w, "* one\n  - \n    + two\n- [X] ");
    world_free(w);
    // M-Left/Right is taken on the next lines of an item
    let w = world_new("a.org", EDITOR_MODE_EMACS, "- one\n  more\n- two");
    cursor_at(w, 2, 5);
    assert!(!key(w, gdk::GDK_KEY_Tab, 0)); // a full item that could be indented
    assert_text(w, "- one\n  more\n- two");
    cursor_at(w, 1, 1);
    assert!(claims(w, gdk::GDK_KEY_Left, alt));
    world_free(w);
}

fn todo_priority_tags() {
    if no_display() {
        return;
    }
    let shift = gdk::GDK_SHIFT_MASK;
    let w = world_new("a.org", EDITOR_MODE_ORGMODE, "intro\n* Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    // Before the first heading
    cc(w, gdk::GDK_KEY_t, false);
    echo_is("Before first heading");
    cursor_at(w, 1, 3);
    assert!(key(w, gdk::GDK_KEY_Right, shift));
    assert_text(w, "intro\n* TODO Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, gdk::GDK_KEY_t, false);
    assert_text(w, "intro\n* DONE Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    assert!(key(w, gdk::GDK_KEY_Left, shift));
    assert_text(w, "intro\n* TODO Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    // Priorities: Shift+Up, C-c , letter, C-c , space
    assert!(key(w, gdk::GDK_KEY_Up, shift));
    assert_text(w, "intro\n* TODO [#A] Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    assert!(key(w, gdk::GDK_KEY_Down, shift));
    assert_text(w, "intro\n* TODO [#B] Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, gdk::GDK_KEY_comma, false);
    echo_is("Priority A-C (SPC removes it): ");
    assert!(claims(w, gdk::GDK_KEY_a, 0));
    assert!(key(w, gdk::GDK_KEY_c, 0));
    assert_text(w, "intro\n* TODO [#C] Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, gdk::GDK_KEY_comma, false);
    assert!(key(w, gdk::GDK_KEY_a, 0));
    assert_text(w, "intro\n* TODO [#A] Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, gdk::GDK_KEY_comma, false);
    assert!(key(w, gdk::GDK_KEY_space, 0));
    assert_text(w, "intro\n* TODO Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, gdk::GDK_KEY_comma, false);
    assert!(key(w, gdk::GDK_KEY_1, 0));
    echo_is("Priority must be a letter (SPC removes it)");
    // Tags: the prompt with the current ones and the file's
    events_clear();
    cc(w, gdk::GDK_KEY_q, false);
    events_are("[prompt 'Tags (a:b or a b): ' '' -][completions 1]");
    answer("work home");
    let t = text_of(w);
    assert!(t.starts_with("intro\n* TODO Task "));
    assert!(t.ends_with(" :work:home:\n* Sum [1/2]\n- [ ] a\n- [X] b"));
    events_are("");
    label_was(w, "a.org  \u{2022}");
    cc(w, gdk::GDK_KEY_q, false);
    events_are("[prompt 'Tags (a:b or a b): ' 'work:home' -][completions 1 home work]");
    answer("");
    // C-c C-c on a heading: tags; on a checkbox: toggled with the cookies
    cc(w, gdk::GDK_KEY_c, true);
    assert!(events_now().contains("[prompt 'Tags"));
    events_clear();
    cursor_at(w, 3, 0);
    cc(w, gdk::GDK_KEY_c, true);
    assert_text(w, "intro\n* TODO Task\n* Sum [2/2]\n- [X] a\n- [X] b");
    // C-c C-c sees only an empty cookie ([/] or [%]): a filled one is a heading
    cursor_at(w, 2, 0);
    events_clear();
    cc(w, gdk::GDK_KEY_c, true);
    events_are("[prompt 'Tags (a:b or a b): ' '' -][completions 1]"); // the empty answer removed the tags
    set_text(w, "intro\n* Sum [/]\n- [X] a");
    cursor_at(w, 1, 0);
    cc(w, gdk::GDK_KEY_c, true);
    echo_is("Statistics cookies updated");
    assert_text(w, "intro\n* Sum [1/1]\n- [X] a");
    set_text(w, "intro\n* Sum [%]\n- [X] a");
    cursor_at(w, 1, 0);
    cc(w, gdk::GDK_KEY_c, true);
    assert_text(w, "intro\n* Sum [100%]\n- [X] a");
    cc(w, gdk::GDK_KEY_numbersign, false);
    echo_is("Statistics cookies are up to date");
    cursor_at(w, 0, 0);
    cc(w, gdk::GDK_KEY_c, true);
    echo_is("C-c C-c can do nothing useful here");
    // Not Emacs: commands asking a question refuse
    // SAFETY: the world's tab and state (the old name leaks as in C)
    unsafe {
        (*w).tab.mode = EDITOR_MODE_NOTEPAD;
        (*w).tab.name = gstr("b.org");
        assert!(command(w, "org-set-tags-command"));
        assert_eq!(label_label((*w).st.np_status_label),
                   "This Org command asks a question: use the Emacs or Org-mode editor mode");
    }
    // Not Emacs: C-c is not a prefix
    assert!(!key(w, gdk::GDK_KEY_c, gdk::GDK_CONTROL_MASK));
    world_free(w);
}

fn dates() {
    if no_display() {
        return;
    }
    let shift = gdk::GDK_SHIFT_MASK;
    let w = world_new("a.org", EDITOR_MODE_EMACS, "* Task\nAt <2026-11-02 Mon 10:00> ok");
    cursor_at(w, 0, 0);
    cc(w, gdk::GDK_KEY_s, false);
    events_are("[prompt 'Scheduled (today, +3, +2w, mon, 2026-11-02 10:00, none): ' '' SCHEDULED]");
    answer("+3");
    assert_text(w, "* Task\nSCHEDULED: <2026-11-07 Sat>\nAt <2026-11-02 Mon 10:00> ok");
    echo_is("SCHEDULED <2026-11-07 Sat>");
    cc(w, gdk::GDK_KEY_s, false);
    answer("none");
    assert_text(w, "* Task\nAt <2026-11-02 Mon 10:00> ok");
    echo_is("SCHEDULED removed");
    cc(w, gdk::GDK_KEY_d, false);
    answer("nonsense");
    echo_is("Cannot read the date \"nonsense\"");
    // Timestamps at the cursor: active, inactive, with the time (C-u)
    cursor_at(w, 0, 6);
    events_clear();
    cc(w, gdk::GDK_KEY_period, false);
    events_are("[prompt 'Date (today, +3, +2w, mon, 2026-11-02 10:00): ' '' <]");
    answer("today");
    assert_text(w, "* Task<2026-11-04 Wed>\nAt <2026-11-02 Mon 10:00> ok");
    // SAFETY: the world's state
    unsafe { (*w).st.emacs_universal_arg = 1 };
    cc(w, gdk::GDK_KEY_exclam, false);
    assert!(events_now().contains("'Date and time (now, +3, +2w, mon, 2026-11-02 10:00): ' '' @["));
    answer("today"); // the cursor is on the new timestamp: replaced
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2026-11-02 Mon 10:00> ok");
    // On a timestamp: replaced
    cursor_at(w, 1, 6);
    cc(w, gdk::GDK_KEY_period, false);
    answer("2026-12-25");
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2026-12-25 Fri 10:07> ok");
    // SAFETY: the world's state
    unsafe { (*w).st.emacs_universal_arg = 0 };
    // Shift+arrows on a timestamp: the day, the field under the cursor, minutes by 5
    cursor_at(w, 1, 6);
    assert!(key(w, gdk::GDK_KEY_Right, shift));
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2026-12-26 Sat 10:07> ok");
    assert!(key(w, gdk::GDK_KEY_Up, shift));
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2027-12-26 Sun 10:07> ok");
    cursor_at(w, 1, 24);
    assert!(key(w, gdk::GDK_KEY_Down, shift));
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2027-12-26 Sun 10:02> ok");
    // A selection: Shift+arrows are not taken
    // SAFETY: the world's buffer
    unsafe {
        let mut a = iter();
        g::gtk_text_buffer_get_iter_at_line(buf(w), &mut a, 1);
        let mut b = a;
        g::gtk_text_iter_forward_chars(&mut b, 3);
        g::gtk_text_buffer_select_range(buf(w), &a, &b);
    }
    assert!(!key(w, gdk::GDK_KEY_Right, shift));
    // Clocking
    cursor_at(w, 0, 0);
    cc(w, gdk::GDK_KEY_x, true);
    echo_is("C-c C-x-");
    assert!(key(w, gdk::GDK_KEY_i, 0));
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\n:LOGBOOK:\nCLOCK: [2026-11-04 Wed 10:07]\n:END:\n\
                    At <2027-12-26 Sun 10:02> ok");
    cc(w, gdk::GDK_KEY_x, true);
    assert!(key(w, gdk::GDK_KEY_o, 0));
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\n:LOGBOOK:\n\
                    CLOCK: [2026-11-04 Wed 10:07]--[2026-11-04 Wed 10:07] =>  0:00\n:END:\n\
                    At <2027-12-26 Sun 10:02> ok");
    cc(w, gdk::GDK_KEY_x, true);
    assert!(key(w, gdk::GDK_KEY_z, 0));
    echo_is("C-c C-x z is undefined");
    world_free(w);
}

fn line_count(w: *mut World) -> i32 {
    // SAFETY: the world's buffer
    unsafe { g::gtk_text_buffer_get_line_count(buf(w)) }
}

fn tables_templates() {
    if no_display() {
        return;
    }
    let alt = gdk::GDK_ALT_MASK;
    let shift = gdk::GDK_SHIFT_MASK;
    let w = world_new("a.org", EDITOR_MODE_EMACS, "| a | bb |\n|-\n| ccc | d |\n<s");
    cursor_at(w, 0, 2);
    assert!(claims(w, gdk::GDK_KEY_Right, alt));
    assert!(key(w, gdk::GDK_KEY_Tab, 0));
    assert_text(w, "| a   | bb |\n|-----+----|\n| ccc | d  |\n<s");
    cursor_is(w, 0, 8);
    assert!(key(w, gdk::GDK_KEY_ISO_Left_Tab, shift));
    cursor_is(w, 0, 2);
    assert!(key(w, gdk::GDK_KEY_Right, alt));
    assert_text(w, "| bb | a   |\n|----+-----|\n| d  | ccc |\n<s");
    assert!(key(w, gdk::GDK_KEY_Right, alt | shift));
    assert!(key(w, gdk::GDK_KEY_Left, alt | shift));
    assert!(key(w, gdk::GDK_KEY_Down, alt));
    assert!(key(w, gdk::GDK_KEY_Down, alt | shift));
    assert!(key(w, gdk::GDK_KEY_Up, alt | shift));
    cc(w, gdk::GDK_KEY_minus, false);
    assert!(key(w, gdk::GDK_KEY_Return, 0));
    assert!(text_of(w).ends_with("\n<s"));
    assert!(command(w, "org-table-align"));
    // Outside a table
    cursor_at(w, line_count(w) - 1, 2);
    assert!(command(w, "org-table-align"));
    echo_is("Not in a table");
    assert!(!key(w, gdk::GDK_KEY_Return, 0));
    // RET in a table in Vim's normal mode: not taken
    // SAFETY: the world's tab
    unsafe { (*w).tab.mode = EDITOR_MODE_VIM };
    set_inserting(w, false);
    cursor_at(w, 0, 2);
    assert!(!key(w, gdk::GDK_KEY_Return, 0));
    cursor_at(w, line_count(w) - 1, 2);
    // The template: TAB expands it (not in Vim's normal mode)
    // SAFETY: the world's tab
    unsafe { (*w).tab.mode = EDITOR_MODE_VIM };
    set_inserting(w, false);
    assert!(!key(w, gdk::GDK_KEY_Tab, 0));
    set_inserting(w, true);
    assert!(key(w, gdk::GDK_KEY_Tab, 0));
    assert!(text_of(w).ends_with("\n#+begin_src \n\n#+end_src"));
    world_free(w);
}

fn links_navigation() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("editor-org-XXXXXX");
    std::fs::write(dir.join("other.org"), "* x\n").expect("written");
    std::fs::write(dir.join("pic.png"), b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").expect("written");
    std::fs::create_dir(dir.join("sub")).expect("made");
    let w = world_new("a.org", EDITOR_MODE_ORGMODE,
                      "* Top\n[[https://e.org][site]] [[*Sub]] [[file:other.org::x]] [[pic.png]] [[file:sub]] \
                       [[./gone.txt]] [[*None]] [[*Top]]\n** Sub\n*** Deep\n** Sub2\nend");
    // SAFETY: the world's tab
    unsafe { (*w).tab.path = gstr(&dir.join("a.org").to_string_lossy()) };
    let links: [(i32, &str, Option<&str>); 8] = [
        (3, "[launch https://e.org]", Some("https://e.org")),
        (24, "", None),
        (33, "[open other.org other.org]", None),
        (55, "[launch pic.png]", None),
        (68, "[launch sub]", None),
        (81, "", Some("No match for link \"./gone.txt\"")),
        (98, "", Some("No match for link \"*None\"")),
        (-1, "", Some("No link under the cursor")),
    ];
    for (col, ev, echo) in links {
        if col < 0 {
            cursor_at(w, 5, 1);
        } else {
            cursor_at(w, 1, col);
        }
        echo_clear();
        cc(w, gdk::GDK_KEY_o, false);
        events_are(ev);
        if let Some(e) = echo {
            echo_is(e);
        }
    }
    cursor_at(w, 1, 110);
    cc(w, gdk::GDK_KEY_o, false);
    cursor_is(w, 0, 0); // to the first line
    cursor_at(w, 1, 24);
    cc(w, gdk::GDK_KEY_o, false);
    cursor_is(w, 2, 0); // the internal link
    // Navigation
    cc(w, gdk::GDK_KEY_n, false);
    cursor_is(w, 3, 0);
    cc(w, gdk::GDK_KEY_u, false);
    cursor_is(w, 2, 0);
    cc(w, gdk::GDK_KEY_f, false);
    cursor_is(w, 4, 0);
    cc(w, gdk::GDK_KEY_b, false);
    cursor_is(w, 2, 0);
    cc(w, gdk::GDK_KEY_p, false);
    cursor_is(w, 0, 0);
    cc(w, gdk::GDK_KEY_p, false);
    echo_is("No more headings");
    cc(w, gdk::GDK_KEY_u, false);
    echo_is("Already at top level of the outline");
    // Insert a link: target, then its description
    cursor_at(w, 5, 3);
    cc(w, gdk::GDK_KEY_l, false);
    events_are("[prompt 'Link (URL, file:path, *Heading): ' '' -][completions 0 *Top *Sub *Deep *Sub2]");
    answer("  ");
    echo_is("No link inserted");
    cc(w, gdk::GDK_KEY_l, false);
    answer(" https://x.org ");
    events_clear();
    answer("X");
    assert!(text_of(w).ends_with("\nend[[https://x.org][X]]"));
    world_free(w);
    let _ = std::fs::remove_dir_all(&dir);
}

fn sparse_prefixes() {
    if no_display() {
        return;
    }
    let w = world_new("a.org", EDITOR_MODE_ORGMODE, "head\n* TODO A\nx\n* DONE B\n* C\nfoo\n** TODO D\n");
    cc(w, gdk::GDK_KEY_slash, false);
    echo_is("Sparse tree: [t]odo entries, [/] regexp");
    assert!(key(w, gdk::GDK_KEY_t, 0));
    echo_is("2 TODO entries found");
    assert_hidden(w, "00110100");
    cc(w, gdk::GDK_KEY_slash, false);
    assert!(key(w, gdk::GDK_KEY_r, 0));
    events_are("[prompt 'Regexp: ' '' -]");
    answer("FOO");
    echo_is("1 match found");
    assert_hidden(w, "01110010");
    assert!(command(w, "org-occur"));
    answer("[");
    assert_ne!(echo_now(), "");
    assert!(command(w, "org-sparse-tree"));
    answer("TODO|DONE");
    echo_is("3 matches found");
    echo_clear();
    assert!(command(w, "org-sparse-tree"));
    answer("");
    assert_eq!(echo_now(), "");
    cc(w, gdk::GDK_KEY_slash, false);
    assert!(key(w, gdk::GDK_KEY_x, 0));
    echo_is("C-c / x is undefined");
    // C-g and Escape quit a prefix; unknown second keys
    cc(w, gdk::GDK_KEY_g, true);
    echo_is("Quit");
    assert!(key(w, gdk::GDK_KEY_c, gdk::GDK_CONTROL_MASK));
    assert!(key(w, gdk::GDK_KEY_Escape, 0));
    echo_is("Quit");
    cc(w, gdk::GDK_KEY_c, false);
    echo_is("C-c c is undefined");
    cc(w, gdk::GDK_KEY_z, true);
    echo_is("C-c C-z is undefined");
    assert!(!claims(w, gdk::GDK_KEY_a, 0));
    // Modifier keys and an Emacs prefix are left alone
    assert!(key(w, gdk::GDK_KEY_c, gdk::GDK_CONTROL_MASK));
    assert!(!key(w, gdk::GDK_KEY_Shift_L, gdk::GDK_SHIFT_MASK));
    assert!(!key(w, gdk::GDK_KEY_ISO_Level3_Shift, 0));
    assert!(!key(w, gdk::GDK_KEY_Num_Lock, 0));
    assert!(key(w, gdk::GDK_KEY_t, 0)); // the prefix stayed
    // SAFETY: the world's state
    unsafe {
        (*w).st.emacs_prefix = EMACS_PREFIX_CTRL_X;
        assert!(!key(w, gdk::GDK_KEY_c, gdk::GDK_CONTROL_MASK));
        (*w).st.emacs_prefix = EMACS_PREFIX_NONE;
    }
    // C-c C-c on #+ lines
    set_text(w, "#+TITLE: x");
    cc(w, gdk::GDK_KEY_c, true);
    echo_is("Local setup has been refreshed");
    world_free(w);
}
