//! code_symbols, with the built-in scanner (the real code_intel, no
//! language server: support::fake_lsp turns them all off) and the real
//! editor_open_at (the cursor put in the tab): the picker of a C file lists
//! its symbols with kind and line, the one at or before the cursor
//! selected, the note counting them; the filter keeps the names holding
//! the text (any case), the kind drop-down counts and filters; Down / Page
//! Up move the selection, Enter jumps and closes, Escape closes; a Markdown
//! file lists its headings without the drop-down; a text file gets a
//! message.

use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::text::{iter, iter_at_line, set_text};
use crate::support::widget_tree::{is_type, unref};
use crate::support::{borrowed, fake_lsp, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::code::code_nav::code_nav_back;
use lookin::code::code_symbols::code_symbols_show;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::widgets::dialog::{app_dialog_dismiss_top, app_dialog_get_type, app_dialog_window_overlay_new};
use std::cell::RefCell;
use std::ffi::{CStr, c_char, c_uint};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "code_symbols",
    display: true,
    cases: &[("c_file", c_file), ("markdown", markdown), ("not_code", not_code)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static MESSAGES: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(None, None);
}

fn fini() {
    fake_lsp::cleanup();
}

fn messages() -> String {
    MESSAGES.with_borrow(String::clone)
}

/// The real code_nav_jump() opens the destination with editor_open_at():
/// where editor_open_at put the cursor ("line:index") when it took the tab
/// (the last focused one), else ""; the tab not focused any more
fn jumped(w: &World) -> String {
    // SAFETY: the world's app and tab
    unsafe {
        if (*w.app).last_focused_editor != w.tab {
            return String::new();
        }
        (*w.app).last_focused_editor = null_mut();
        let b = (*w.tab).buffer;
        let mut it = iter();
        g::gtk_text_buffer_get_iter_at_mark(b, &mut it, g::gtk_text_buffer_get_insert(b));
        format!("{}:{}", g::gtk_text_iter_get_line(&it), g::gtk_text_iter_get_line_index(&it))
    }
}

fn on_message(tab: *mut EditorTab, message: &CStr) {
    // SAFETY: a live tab; a C string
    unsafe { on_message_c(tab, message.as_ptr()) }
}

unsafe fn on_message_c(tab: *mut EditorTab, message: *const c_char) {
    let s = format!("{}: {};", borrowed((*tab).name).unwrap(), borrowed(message).unwrap());
    MESSAGES.with_borrow_mut(|m| m.push_str(&s));
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        // SAFETY: the default main context
        if unsafe { glib::ffi::g_main_context_iteration(null_mut(), 0) } == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn find_type(root: *mut GtkWidget, ty: glib::ffi::GType) -> *mut GtkWidget {
    if root.is_null() {
        return null_mut();
    }
    if is_type(root, ty) {
        return root;
    }
    // SAFETY: a type getter; a live widget tree
    unsafe {
        if is_type(root, g::gtk_drop_down_get_type()) {
            return null_mut(); // not the rows of its popover
        }
        let mut c = g::gtk_widget_get_first_child(root);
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

struct World {
    app: *mut AppData,
    tab: *mut EditorTab,
    win: *mut GtkWidget,
}

fn world_new(path: &str, content: &str, cursor_line: i32) -> World {
    let app = app_new();
    // SAFETY: a zeroed EditorTab, GTK started
    unsafe {
        let tab = glib::ffi::g_malloc0(std::mem::size_of::<EditorTab>()) as *mut EditorTab;
        (*tab).path = gstr(path);
        (*tab).name = gstr(std::path::Path::new(path).file_name().unwrap().to_str().unwrap());
        (*tab).buffer = g::gtk_text_buffer_new(null_mut());
        set_text((*tab).buffer, content);
        let it = iter_at_line((*tab).buffer, cursor_line, 0);
        g::gtk_text_buffer_place_cursor((*tab).buffer, &it);
        (*app).editors = glib::ffi::g_list_append(null_mut(), tab.cast()).cast();
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 800, 600);
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(g::gtk_label_new(c"editor".as_ptr())));
        (*app).window = win.cast();
        g::gtk_window_present(win.cast());
        MESSAGES.with_borrow_mut(String::clear);
        World { app, tab, win }
    }
}

fn world_free(w: World) {
    // SAFETY: the world's objects, freed once
    unsafe {
        code_intel_shutdown(w.app);
        app_dialog_dismiss_top(w.win.cast());
        spin(20);
        g::gtk_window_destroy(w.win.cast());
        spin(20);
        glib::ffi::g_list_free((*w.app).editors.cast());
        unref((*w.tab).buffer);
        glib::ffi::g_free((*w.tab).path.cast());
        glib::ffi::g_free((*w.tab).name.cast());
        glib::ffi::g_free(w.tab.cast());
        glib::ffi::g_free(w.app.cast());
    }
}

fn dialog_of(w: &World) -> *mut GtkWidget {
    // SAFETY: the world's window
    find_type(unsafe { g::gtk_window_get_child(w.win.cast()) }, app_dialog_get_type())
}

/// Until the scanner's answer opened the dialog
fn wait_dialog(w: &World) -> *mut GtkWidget {
    let mut i = 0;
    while i < 300 && dialog_of(w).is_null() {
        spin(10);
        i += 1;
    }
    dialog_of(w)
}

fn selection_of(d: *mut GtkWidget) -> *mut g::GtkSingleSelection {
    // SAFETY: the dialog's list view
    unsafe { g::gtk_list_view_get_model(find_type(d, g::gtk_list_view_get_type()).cast()).cast() }
}

fn n_items(sel: *mut g::GtkSingleSelection) -> u32 {
    // SAFETY: a live model
    unsafe { gtk4::gio::ffi::g_list_model_get_n_items(sel.cast()) }
}

fn selected(sel: *mut g::GtkSingleSelection) -> u32 {
    // SAFETY: a live selection
    unsafe { g::gtk_single_selection_get_selected(sel) }
}

fn key(entry: *mut GtkWidget, keyval: u32, mods: gdk::GdkModifierType) -> bool {
    let mut handled: glib::ffi::gboolean = 0;
    // SAFETY: the entry's controllers; "key-pressed" takes (guint, guint,
    // GdkModifierType) and returns a gboolean
    unsafe {
        let list = g::gtk_widget_observe_controllers(entry);
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(list) {
            let c = gtk4::gio::ffi::g_list_model_get_item(list, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0
                && g::gtk_event_controller_get_propagation_phase(c.cast()) == g::GTK_PHASE_CAPTURE
            {
                glib::gobject_ffi::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0u32, mods, &mut handled);
                glib::gobject_ffi::g_object_unref(c.cast());
                break;
            }
            glib::gobject_ffi::g_object_unref(c.cast());
        }
        glib::gobject_ffi::g_object_unref(list.cast());
    }
    handled != 0
}

/// The text of the label of the selected row
fn selected_text(d: *mut GtkWidget) -> Option<String> {
    // SAFETY: the dialog's list view and its rows
    unsafe {
        let list = find_type(d, g::gtk_list_view_get_type());
        let sel = selected(selection_of(d));
        let mut i = 0;
        let mut c = g::gtk_widget_get_first_child(list);
        while !c.is_null() {
            if i == sel {
                return borrowed(g::gtk_label_get_text(find_type(c, g::gtk_label_get_type()).cast())).map(str::to_string);
            }
            c = g::gtk_widget_get_next_sibling(c);
            i += 1;
        }
    }
    None
}

const C_TEXT: &str = concat!(
    "#define MAX_LEN 10\n",
    "struct node { int value; };\n",
    "static int count;\n",
    "int node_count(void) {\n",
    "    return count;\n",
    "}\n",
    "void node_free(struct node* n) {\n",
    "}\n",
    "int main(void) {\n",
    "    return 0;\n",
    "}\n"
);

fn show(w: &World) {
    // SAFETY: the world's app and tab
    unsafe { code_symbols_show(w.app, w.tab, Some(on_message)) };
}

fn c_file() {
    if no_display() {
        return;
    }
    let w = world_new("/nowhere/proj/list.c", C_TEXT, 6);
    show(&w);
    let d = wait_dialog(&w);
    assert!(!d.is_null());
    spin(50);
    let sel = selection_of(d);
    let n = n_items(sel);
    assert!(n >= 5);
    // node_free, on the cursor's line 6, is the last at or before it
    let dump = selected_text(d).unwrap();
    assert!(dump.starts_with("node_free  function"));
    assert!(dump.ends_with(" · 7"));
    // The note and the title
    let (mut saw_note, mut saw_title) = (false, false);
    let mut stack = vec![d];
    // SAFETY: the dialog's widget tree
    unsafe {
        while let Some(x) = stack.pop() {
            if is_type(x, g::gtk_label_get_type()) {
                let expect = format!("{n} symbols (built-in scanner)");
                let t = borrowed(g::gtk_label_get_text(x.cast())).unwrap_or("");
                if t == expect {
                    saw_note = true;
                }
                if t == "Symbols of list.c" {
                    saw_title = true;
                }
            }
            let mut c = g::gtk_widget_get_first_child(x);
            while !c.is_null() && stack.len() < 64 {
                stack.push(c);
                c = g::gtk_widget_get_next_sibling(c);
            }
        }
    }
    assert!(saw_note);
    assert!(saw_title);

    // SAFETY: the dialog's widgets
    unsafe {
        // Filtered by name, any case
        let entry = find_type(d, g::gtk_search_entry_get_type());
        g::gtk_editable_set_text(entry.cast(), c"NODE_".as_ptr());
        let mut i = 0;
        while i < 100 && n_items(sel) != 2 {
            spin(10);
            i += 1;
        }
        assert_eq!(n_items(sel), 2);
        assert_eq!(selected(sel), 0);
        // The drop-down counts what matches: two functions
        let drop = find_type(d, g::gtk_drop_down_get_type());
        let rows = g::gtk_drop_down_get_model(drop.cast());
        assert_eq!(borrowed(g::gtk_string_list_get_string(rows.cast(), 0)), Some("All kinds (2)"));
        assert_eq!(borrowed(g::gtk_string_list_get_string(rows.cast(), 1)), Some("Functions (2)"));
        // Macros only: none of them
        g::gtk_drop_down_set_selected(drop.cast(), 3);
        assert_eq!(n_items(sel), 0);
        assert!(key(entry, gdk::GDK_KEY_Down as u32, 0));
        g::gtk_drop_down_set_selected(drop.cast(), 0);
        assert_eq!(n_items(sel), 2);
        // Keys move the selection
        assert!(key(entry, gdk::GDK_KEY_Down as u32, 0));
        assert_eq!(selected(sel), 1);
        assert!(key(entry, gdk::GDK_KEY_Page_Up as u32, 0));
        assert_eq!(selected(sel), 0);
        assert!(key(entry, gdk::GDK_KEY_Page_Down as u32, 0));
        assert_eq!(selected(sel), 1);
        assert!(!key(entry, gdk::GDK_KEY_a as u32, 0));
        // Alt+K: functions (the next kind with matches)
        assert!(key(entry, gdk::GDK_KEY_k as u32, gdk::GDK_ALT_MASK));
        assert_eq!(g::gtk_drop_down_get_selected(drop.cast()), 1);
        g::gtk_drop_down_set_selected(drop.cast(), 0);
        // Enter jumps to the one selected, and closes
        glib::gobject_ffi::g_signal_emit_by_name(entry.cast(), c"activate".as_ptr());
        spin(20);
        assert!(dialog_of(&w).is_null());
        assert_ne!(jumped(&w), "");
        assert_eq!(messages(), "");

        // Escape closes without a jump; the kind is remembered
        show(&w);
        let d = wait_dialog(&w);
        assert!(!d.is_null());
        let entry = find_type(d, g::gtk_search_entry_get_type());
        assert!(key(entry, gdk::GDK_KEY_Escape as u32, 0));
        spin(20);
        assert!(dialog_of(&w).is_null());
        assert_eq!(jumped(&w), "");
    }
    world_free(w);
}

fn markdown() {
    if no_display() {
        return;
    }
    let w = world_new("/nowhere/notes.md", "# Intro\n\ntext\n\n## Usage\n\nmore\n", 0);
    show(&w);
    let d = wait_dialog(&w);
    assert!(!d.is_null());
    spin(50);
    // SAFETY: the dialog's widgets; the world's tab
    unsafe {
        assert!(find_type(d, g::gtk_drop_down_get_type()).is_null());
        let sel = selection_of(d);
        assert_eq!(n_items(sel), 2);
        assert_eq!(selected_text(d).as_deref(), Some("Intro  heading · 1"));
        // A double click (activate) on the second heading
        glib::gobject_ffi::g_signal_emit_by_name(find_type(d, g::gtk_list_view_get_type()).cast(), c"activate".as_ptr(), 1u32);
        spin(20);
        assert!(dialog_of(&w).is_null());
        assert_eq!(jumped(&w), "4:3");
        // The jump was remembered: once the cursor moved (the
        // destination), Back returns to the cursor it started from
        let it = iter_at_line((*w.tab).buffer, 4, 0);
        g::gtk_text_buffer_place_cursor((*w.tab).buffer, &it);
        MESSAGES.with_borrow_mut(String::clear);
        assert_ne!(code_nav_back(w.app, w.tab, Some(on_message)), 0);
        assert_eq!(jumped(&w), "0:0");
        assert_eq!(messages(), "notes.md: Back to notes.md:1;");
    }
    world_free(w);
}

fn not_code() {
    if no_display() {
        return;
    }
    let w = world_new("/nowhere/notes.txt", "plain\n", 0);
    show(&w);
    spin(30);
    assert!(dialog_of(&w).is_null());
    assert_eq!(messages(), "notes.txt: No code navigation for this file type;");
    // SAFETY: NULL app or tab
    unsafe {
        code_symbols_show(null_mut(), w.tab, Some(on_message));
        code_symbols_show(w.app, null_mut(), Some(on_message));
    }
    world_free(w);
    // A C file without any symbol
    let w = world_new("/nowhere/empty.c", "/* nothing */\n", 0);
    show(&w);
    let mut i = 0;
    while i < 300 && messages().is_empty() {
        spin(10);
        i += 1;
    }
    assert_eq!(messages(), "empty.c: No symbols found in this file;");
    assert!(dialog_of(&w).is_null());
    world_free(w);
}
