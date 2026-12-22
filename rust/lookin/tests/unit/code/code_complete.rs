//! code_complete, with the real code_intel and a fake language server
//! (support::fake_lsp): without a server, Ctrl+Space lists the buffer's
//! identifiers with the prefix and Tab inserts the chosen one; typing two
//! word characters asks after the delay; the server's items are ranked
//! (prefix, then case-insensitive prefix, then substring; sort text), the
//! arrows and Ctrl+N/P wrap, the documentation shows flattened, a text edit
//! replaces its range (extended to the cursor); a trigger character asks at
//! once with it; Escape and a newline hide; a stale answer is ignored;
//! can_auto FALSE does not ask.

use lookin::core::app_types::app_static;
use crate::support::app::{app_new, gstr};
use crate::support::display::{no_display, window};
use crate::support::text::{set_text, text};
use crate::support::widget_tree::{is_type, sink, unref};
use crate::support::{borrowed, fake_lsp, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::code::code_complete::*;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::core::app_types::{AppData, EditorTab};
use std::cell::{Cell, RefCell};
use std::ffi::c_uint;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "code_complete",
    display: true,
    cases: &[("fallback", fallback), ("rank", rank), ("server", server)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static AUTO_OK: Cell<bool> = const { Cell::new(true) };
    static PROJECT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

fn init() {
    fake_lsp::init(Some("clangd"), Some("c"));
    PROJECT.set(tmp_dir("complete-test-XXXXXX"));
}

fn fini() {
    fake_lsp::cleanup();
    let _ = std::fs::remove_dir(PROJECT.with_borrow(PathBuf::clone));
}

const COMPLETION: &str = "textDocument/completion";

fn can_auto(_tab: &lookin::core::app_types::Tab) -> bool {
    AUTO_OK.get()
}

struct World {
    app: *mut AppData,
    tab: *mut EditorTab,
    win: *mut GtkWidget,
}

fn world_new(content: &str) -> World {
    let app = app_new();
    let path = PROJECT.with_borrow(|p| p.join("main.c"));
    // SAFETY: a zeroed EditorTab, GTK started
    unsafe {
        let tab = crate::support::editor::tab_new(std::ptr::null_mut(), None);
        (*tab).name.set(lookin::glib::take(gstr("main.c")).as_deref());
        (*tab).path.set(lookin::glib::take(gstr(path.to_str().unwrap())).as_deref());
        (*tab).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        set_text((*tab).buffer.ptr(), content);
        let mut end = crate::support::text::iter();
        g::gtk_text_buffer_get_end_iter((*tab).buffer.ptr(), &mut end);
        g::gtk_text_buffer_place_cursor((*tab).buffer.ptr(), &end);
        (*tab).view.set_ptr(sink(g::gtk_text_view_new_with_buffer((*tab).buffer.ptr())));
        (*tab).container.set_ptr(g::gtk_overlay_new());
        g::gtk_overlay_set_child((*tab).container.ptr().cast(), (*tab).view.ptr());
        crate::support::editor::list_set(&(*app).editors, &[tab]);
        let win = window((*tab).container.ptr());
        g::gtk_widget_grab_focus((*tab).view.ptr());
        // Answers are shown only while the view has the focus: the window
        // active
        let until = Instant::now() + Duration::from_secs(2);
        while g::gtk_widget_has_focus((*tab).view.ptr()) == 0 && Instant::now() < until {
            g::gtk_window_present(win.cast());
            glib::ffi::g_main_context_iteration(null_mut(), 0);
        }
        assert_ne!(g::gtk_widget_has_focus((*tab).view.ptr()), 0);
        fake_lsp::reset();
        fake_lsp::caps("{\"positionEncoding\":\"utf-8\",\"completionProvider\":{\"triggerCharacters\":[\".\"]}}");
        AUTO_OK.set(true);
        code_complete_attach(app_static(app), &crate::support::editor::tab_rc(tab), Some(can_auto));
        World { app, tab, win }
    }
}

fn world_free(w: World) {
    // SAFETY: the world's objects, freed once
    unsafe {
        code_complete_detach(&crate::support::editor::tab_rc(w.tab));
        code_intel_shutdown(app_static(w.app));
        g::gtk_window_destroy(w.win.cast());
        (*w.app).editors.borrow_mut().clear();
        unref((*w.tab).view.ptr());
        unref((*w.tab).buffer.ptr());
        (*w.tab).path.clear();
        (*w.tab).name.clear();
        // tab and app leak: the view's data may still point at them
    }
}

fn wait_ms(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        crate::support::iterate(false);
    }
}

fn find_type(root: *mut GtkWidget, ty: glib::ffi::GType) -> *mut GtkWidget {
    if root.is_null() {
        return null_mut();
    }
    if is_type(root, ty) {
        return root;
    }
    // SAFETY: a live widget tree
    unsafe {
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

fn popover_of(w: &World) -> *mut GtkWidget {
    // SAFETY: the world's container
    unsafe {
        let mut c = g::gtk_widget_get_first_child((*w.tab).container.ptr());
        while !c.is_null() {
            if is_type(c, g::gtk_popover_get_type()) {
                return c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn shown(w: &World) -> bool {
    let p = popover_of(w);
    // SAFETY: a live popover
    !p.is_null() && unsafe { g::gtk_widget_get_visible(p) } != 0
}

fn selected(w: &World) -> u32 {
    // SAFETY: the popover's list view and its single selection
    unsafe {
        let list = find_type(popover_of(w), g::gtk_list_view_get_type());
        g::gtk_single_selection_get_selected(g::gtk_list_view_get_model(list.cast()).cast())
    }
}

/// The labels of the rows shown, "a,b,c" (the rows' second label)
fn rows(w: &World) -> String {
    wait_ms(50);
    let mut s = String::new();
    // SAFETY: the popover's list view
    unsafe {
        let list = find_type(popover_of(w), g::gtk_list_view_get_type());
        let mut row = g::gtk_widget_get_first_child(list);
        while !row.is_null() {
            let bx = g::gtk_widget_get_first_child(row);
            if !bx.is_null() && is_type(bx, g::gtk_box_get_type()) {
                let kind = g::gtk_widget_get_first_child(bx);
                let label = g::gtk_widget_get_next_sibling(kind);
                if !s.is_empty() {
                    s.push(',');
                }
                s.push_str(&format!(
                    "{} {}",
                    borrowed(g::gtk_label_get_text(kind.cast())).unwrap(),
                    borrowed(g::gtk_label_get_text(label.cast())).unwrap()
                ));
            }
            row = g::gtk_widget_get_next_sibling(row);
        }
    }
    s
}

fn text_of(w: &World) -> String {
    // SAFETY: the world's tab
    text(unsafe { (*w.tab).buffer.ptr() })
}

fn key(w: &World, keyval: u32, state: gdk::GdkModifierType) -> bool {
    code_complete_handle_key(&crate::support::editor::tab_rc(w.tab), keyval as c_uint, state)
}

fn trigger(w: &World) {
    code_complete_trigger(app_static(w.app), &crate::support::editor::tab_rc(w.tab));
}

fn insert(w: &World, s: &str) {
    // SAFETY: the world's tab
    crate::support::text::insert_at_cursor(unsafe { (*w.tab).buffer.ptr() }, s);
}

/// The prefix first, then the prefix in another case, then a substring,
/// whatever their names
fn rank() {
    if no_display() {
        return;
    }
    let w = world_new("int acount;\nint count;\nint Acorn;\nint Cobalt;\nco");
    trigger(&w);
    assert_eq!(rows(&w), "var count,var Cobalt,var Acorn,var acount");
    world_free(w);
}

fn fallback() {
    if no_display() {
        return;
    }
    let w = world_new("int counter;\nint count_all;\nint xcount;\nco");
    trigger(&w);
    assert!(shown(&w)); // no server running: the buffer's words
    assert_eq!(rows(&w), "var count_all,var counter,var xcount"); // not "co" itself; "xcount" last
    assert!(key(&w, gdk::GDK_KEY_Down as u32, 0));
    assert!(key(&w, gdk::GDK_KEY_Down as u32, 0));
    assert_eq!(selected(&w), 2);
    assert!(key(&w, gdk::GDK_KEY_Down as u32, 0)); // wraps
    assert_eq!(selected(&w), 0);
    assert!(key(&w, gdk::GDK_KEY_p as u32, gdk::GDK_CONTROL_MASK)); // wraps
    assert_eq!(selected(&w), 2);
    assert!(key(&w, gdk::GDK_KEY_Up as u32, 0));
    assert_eq!(selected(&w), 1);
    assert!(!key(&w, gdk::GDK_KEY_Return as u32, gdk::GDK_CONTROL_MASK));
    assert!(key(&w, gdk::GDK_KEY_Tab as u32, 0));
    assert_eq!(text_of(&w), "int counter;\nint count_all;\nint xcount;\ncounter");
    assert!(!shown(&w));
    assert!(!key(&w, gdk::GDK_KEY_Tab as u32, 0)); // hidden: not consumed

    // Typing two word characters asks after the delay
    insert(&w, "\n");
    insert(&w, "i");
    insert(&w, "n");
    assert!(!shown(&w));
    wait_ms(250);
    assert!(shown(&w));
    assert_eq!(rows(&w), "var int");
    // Escape hides; a newline hides
    assert!(key(&w, gdk::GDK_KEY_Escape as u32, 0));
    assert!(!shown(&w));
    trigger(&w);
    assert!(shown(&w));
    insert(&w, "\n");
    assert!(!shown(&w));

    // can_auto FALSE: typing asks nothing
    AUTO_OK.set(false);
    insert(&w, "cou");
    wait_ms(250);
    assert!(!shown(&w));
    assert_eq!(fake_lsp::count("initialize"), 0); // never a server
    world_free(w);
}

/// The nth completion request: its parameters hold part (and no trigger
/// character unless trigger), answered with result (None: an error)
fn answer(nth: u32, part: &str, trigger: bool, result: Option<&str>) {
    let (id, params) = fake_lsp::wait(COMPLETION, nth);
    if !params.contains(part) {
        panic!("{part} not in {params}");
    }
    assert_eq!(params.contains("triggerCharacter\""), trigger);
    fake_lsp::reply(id, result);
    fake_lsp::barrier();
}

fn server() {
    if no_display() {
        return;
    }
    let w = world_new("x.Co");
    fake_lsp::ready(w.app, w.tab);
    trigger(&w);
    assert!(!shown(&w));
    answer(
        0,
        "\"position\":{\"line\":0,\"character\":4}",
        false,
        Some(concat!(
            "{\"isIncomplete\":false,\"items\":[",
            "{\"label\":\"color\",\"kind\":6},", // case-insensitive prefix: 1
            "{\"label\":\"Count\",\"sortText\":\"b\",\"kind\":3,", // prefix: 0
            "\"textEdit\":{\"range\":{\"start\":{\"line\":0,\"character\":2},",
            "\"end\":{\"line\":0,\"character\":3}},\"newText\":\"Counted\"}},", // "C": extended to the cursor
            "{\"label\":\"Code\",\"sortText\":\"a\",\"kind\":7,", // prefix: 0, sorted first
            "\"documentation\":\"  Line one\\nline two  \"},",
            "{\"label\":\"decode\",\"kind\":2},", // substring: 2
            "{\"label\":\"other\",\"kind\":5}]}" // left out
        )),
    );
    fake_lsp::spin_until(|| shown(&w));
    assert_eq!(rows(&w), "cls Code,fn Count,var color,mtd decode");
    // SAFETY: the popover's child
    let doc_label = unsafe { g::gtk_widget_get_last_child(g::gtk_popover_get_child(popover_of(&w).cast())) };
    // SAFETY: a live label
    unsafe {
        assert_ne!(g::gtk_widget_get_visible(doc_label), 0);
        assert_eq!(borrowed(g::gtk_label_get_text(doc_label.cast())), Some("Line one line two"));
    }
    assert!(key(&w, gdk::GDK_KEY_Up as u32, 0)); // wraps to the last
    assert_eq!(selected(&w), 3);
    // SAFETY: a live label
    assert_eq!(unsafe { g::gtk_widget_get_visible(doc_label) }, 0);
    assert!(key(&w, gdk::GDK_KEY_Page_Up as u32, 0));
    assert_eq!(selected(&w), 0);
    assert!(key(&w, gdk::GDK_KEY_n as u32, gdk::GDK_CONTROL_MASK));
    assert!(key(&w, gdk::GDK_KEY_Return as u32, 0));
    assert_eq!(text_of(&w), "x.Counted");

    // A trigger character asks at once with it
    insert(&w, ".");
    let (_, params) = fake_lsp::wait(COMPLETION, 1);
    assert!(params.contains("\"position\":{\"line\":0,\"character\":10}"));
    assert!(params.contains("\"triggerCharacter\":\".\""));

    // A stale answer (asked again meanwhile) is ignored
    trigger(&w);
    fake_lsp::wait(COMPLETION, 2);
    let one = "{\"isIncomplete\":false,\"items\":[{\"label\":\"member\",\"kind\":5}]}";
    answer(1, "\"character\":10", true, Some(one));
    assert!(!shown(&w));
    answer(2, "\"character\":10", false, Some(one));
    fake_lsp::spin_until(|| shown(&w));
    assert_eq!(rows(&w), "fld member");
    // No item from the server and a manual request without prefix: hidden
    trigger(&w);
    answer(3, "\"character\":10", false, None);
    assert!(!shown(&w));
    world_free(w);
}
