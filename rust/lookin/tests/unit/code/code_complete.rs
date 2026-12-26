//! code_complete, with the real code_intel and a fake language server
//! (support::fake_lsp): without a server, Ctrl+Space lists the buffer's
//! identifiers with the prefix and Tab inserts the chosen one; typing two
//! word characters asks after the delay; the server's items are ranked
//! (prefix, then case-insensitive prefix, then substring; sort text), the
//! arrows and Ctrl+N/P wrap, the documentation shows flattened, a text edit
//! replaces its range (extended to the cursor); a trigger character asks at
//! once with it; Escape and a newline hide; a stale answer is ignored;
//! can_auto FALSE does not ask.

use crate::support::app::{app_new, spin};
use crate::support::display::no_display;
use crate::support::editor::{buffer, list_set, overlay, popover, popover_shown, tab_text, text_tab, view};
use crate::support::gui::{children, find, is, label_text, last, visible, window};
use crate::support::{fake_lsp, tmp_dir, wait_for, Suite};
use crate::support::{gdk_key, gdk_mods};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{ListView, SingleSelection, Window};
use lookin::code::code_complete::*;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::core::app_types::{App, Tab};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::Duration;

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
    app: App,
    tab: Tab,
    win: Window,
}

fn world_new(content: &str) -> World {
    let app = app_new();
    let path = PROJECT.with_borrow(|p| p.join("main.c"));
    let tab = text_tab(None, path.to_str().unwrap(), content);
    buffer(&tab).place_cursor(&buffer(&tab).end_iter());
    list_set(&app.editors.tabs, std::slice::from_ref(&tab));
    let win = window(overlay(&tab));
    let view = view(&tab);
    view.grab_focus();
    // Answers are shown only while the view has the focus: the window active
    assert!(wait_for(Duration::from_secs(2), || {
        win.present();
        view.has_focus()
    }));
    fake_lsp::reset();
    fake_lsp::caps("{\"positionEncoding\":\"utf-8\",\"completionProvider\":{\"triggerCharacters\":[\".\"]}}");
    AUTO_OK.set(true);
    code_complete_attach(app, &tab, Some(can_auto));
    World { app, tab, win }
}

fn world_free(w: World) {
    w.tab.code_complete_detach();
    code_intel_shutdown(w.app);
    w.win.destroy();
    w.app.editors.tabs.borrow_mut().clear();
}

fn shown(w: &World) -> bool {
    popover_shown(&w.tab)
}

fn list(w: &World) -> ListView {
    find(popover(&w.tab).expect("a popover")).expect("a list")
}

fn selected(w: &World) -> u32 {
    list(w).model().and_downcast::<SingleSelection>().unwrap().selected()
}

/// The labels of the rows shown, "a,b,c" (the rows' second label)
fn rows(w: &World) -> String {
    spin(50);
    let row = |row| {
        let bx = children(row).into_iter().next().filter(|w| is::<gtk4::Box>(w))?;
        let labels = children(bx);
        Some(format!("{} {}", label_text(&labels[0]), label_text(&labels[1])))
    };
    children(list(w)).into_iter().filter_map(row).collect::<Vec<_>>().join(",")
}

fn text_of(w: &World) -> String {
    tab_text(&w.tab)
}

fn key(w: &World, keyval: i32, state: gdk::GdkModifierType) -> bool {
    w.tab.code_complete_handle_key(gdk_key(keyval as u32), gdk_mods(state))
}

fn trigger(w: &World) {
    w.tab.code_complete_trigger();
}

fn insert(w: &World, s: &str) {
    buffer(&w.tab).insert_at_cursor(s);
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
    assert!(key(&w, gdk::GDK_KEY_Down, 0));
    assert!(key(&w, gdk::GDK_KEY_Down, 0));
    assert_eq!(selected(&w), 2);
    assert!(key(&w, gdk::GDK_KEY_Down, 0)); // wraps
    assert_eq!(selected(&w), 0);
    assert!(key(&w, gdk::GDK_KEY_p, gdk::GDK_CONTROL_MASK)); // wraps
    assert_eq!(selected(&w), 2);
    assert!(key(&w, gdk::GDK_KEY_Up, 0));
    assert_eq!(selected(&w), 1);
    assert!(!key(&w, gdk::GDK_KEY_Return, gdk::GDK_CONTROL_MASK));
    assert!(key(&w, gdk::GDK_KEY_Tab, 0));
    assert_eq!(text_of(&w), "int counter;\nint count_all;\nint xcount;\ncounter");
    assert!(!shown(&w));
    assert!(!key(&w, gdk::GDK_KEY_Tab, 0)); // hidden: not consumed

    // Typing two word characters asks after the delay
    insert(&w, "\n");
    insert(&w, "i");
    insert(&w, "n");
    assert!(!shown(&w));
    spin(250);
    assert!(shown(&w));
    assert_eq!(rows(&w), "var int");
    // Escape hides; a newline hides
    assert!(key(&w, gdk::GDK_KEY_Escape, 0));
    assert!(!shown(&w));
    trigger(&w);
    assert!(shown(&w));
    insert(&w, "\n");
    assert!(!shown(&w));

    // can_auto FALSE: typing asks nothing
    AUTO_OK.set(false);
    insert(&w, "cou");
    spin(250);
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
    fake_lsp::ready(w.app, &w.tab);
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
            "{\"label\":\"Code\",\"sortText\":\"a\",\"kind\":7,",               // prefix: 0, sorted first
            "\"documentation\":\"  Line one\\nline two  \"},",
            "{\"label\":\"decode\",\"kind\":2},", // substring: 2
            "{\"label\":\"other\",\"kind\":5}]}"  // left out
        )),
    );
    fake_lsp::spin_until(|| shown(&w));
    assert_eq!(rows(&w), "cls Code,fn Count,var color,mtd decode");
    let doc_label = last(popover(&w.tab).unwrap().child().unwrap());
    assert!(visible(&doc_label));
    assert_eq!(label_text(&doc_label), "Line one line two");
    assert!(key(&w, gdk::GDK_KEY_Up, 0)); // wraps to the last
    assert_eq!(selected(&w), 3);
    assert!(!visible(&doc_label));
    assert!(key(&w, gdk::GDK_KEY_Page_Up, 0));
    assert_eq!(selected(&w), 0);
    assert!(key(&w, gdk::GDK_KEY_n, gdk::GDK_CONTROL_MASK));
    assert!(key(&w, gdk::GDK_KEY_Return, 0));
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
