//! code_trust, with the real code_intel and a fake language server
//! (support::fake_lsp): opening a file or asking for a definition starts
//! nothing and shows the bar; Start starts the server and is remembered;
//! the dialog stops it, and a refusal is remembered without a bar; a file
//! without a server.

use crate::support::app::{app_new, keep, notice};
use crate::support::display::no_display;
use crate::support::editor::{buffer_tab, list_push};
use crate::support::{fake_lsp, iterate, set_contents, setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{Button, Label, Orientation, ResponseType, Window};
use lookin::code::code_diag::code_diag_shutdown;
use lookin::code::code_intel::{
    code_intel_attach, code_intel_definition, code_intel_provides, code_intel_shutdown, IntelState,
};
use lookin::code::code_trust::{code_trust_ask, code_trust_refresh};
use lookin::core::app_events::{app_events_free, app_events_subscribe, AppEvent};
use lookin::core::app_types::{App, Tab};
use lookin::core::project_trust::{ProjectTrust, Trusted};
use lookin::widgets::dialog::{is_open, window_overlay_new, AppDialog};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "code_trust",
    display: true,
    cases: &[("bar", bar), ("dialog", dialog)],
    init: Some(init),
    fini: Some(fake_lsp::cleanup),
};

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(Some("clangd"), Some("c"));
    lookin::test_hooks::LSP_TRUSTED.set(None);
}

struct World {
    app: App,
    win: Window,
    project: PathBuf,
}

fn world_new() -> World {
    fake_lsp::reset();
    let project = tmp_dir("trust-test-XXXXXX");
    let app = app_new();
    let win = Window::new();
    win.set_child(Some(&window_overlay_new(None)));
    app.frame.window.set(Some(&win));
    app_events_subscribe(app, AppEvent::ServerTrustNeeded, Some(code_trust_refresh));
    World { app, win, project }
}

/// A tab in a box, as the editor makes it
fn tab(w: &World, name: &str) -> Tab {
    let path = w.project.join(name);
    set_contents(&path, "int x;\n");
    let t = buffer_tab(w.app, path.to_str().unwrap(), "int x;\n");
    let bx = keep(gtk4::Box::new(Orientation::Vertical, 0));
    t.container.set(Some(bx.upcast_ref()));
    list_push(&w.app.editors.tabs, &t);
    t
}

fn free(w: World) {
    code_intel_shutdown(w.app);
    w.app.editors.tabs.borrow_mut().clear();
    code_diag_shutdown(w.app);
    app_events_free(w.app);
    w.win.destroy();
    let _ = std::fs::remove_dir_all(&w.project);
}

/// The bar shown above tab
fn shown(tab: &Tab) -> Option<gtk4::Widget> {
    tab.container.get().unwrap().first_child().filter(|b| b.get_visible())
}

fn click(tab: &Tab, label: &str) {
    let mut child = shown(tab).expect("the bar").first_child();
    while let Some(c) = child {
        if let Some(b) = c.downcast_ref::<Button>().filter(|b| b.label().as_deref() == Some(label)) {
            b.emit_clicked();
            return;
        }
        child = c.next_sibling();
    }
    panic!("no button {label}");
}

/// Past the delay after which a tab attached asks for its server
fn wait() {
    let end = Instant::now() + Duration::from_millis(200);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

fn saved(w: &World) -> Option<bool> {
    let ini = fake_lsp::config().join("lookinfiles").join("trust.ini");
    ProjectTrust::load(&ini).get(w.project.to_str().unwrap().as_bytes(), Trusted::LanguageServer)
}

fn bar() {
    if no_display() {
        return;
    }
    let w = world_new();
    let (a, b) = (tab(&w, "a.c"), tab(&w, "b.c"));
    code_intel_attach(w.app, &a);
    wait();
    // Asked, nothing started, not even by a request
    assert!(!code_intel_definition(w.app, &a, 0, 4, false, Box::new(|_, _, _| {})));
    wait();
    assert_eq!(fake_lsp::count("initialize"), 0);
    assert_eq!(saved(&w), None);
    let text = shown(&a).and_then(|b| b.first_child()).and_downcast::<Label>().unwrap().text();
    assert!(text.contains(w.project.to_str().unwrap()), "{text}");
    assert!(shown(&b).is_some());
    click(&a, "Start");
    assert!(shown(&a).is_none() && shown(&b).is_none());
    assert_eq!(saved(&w), Some(true));
    fake_lsp::wait("textDocument/didOpen", 1); // both tabs
    assert_eq!(fake_lsp::count("initialize"), 1);
    free(w);
}

fn dialog() {
    if no_display() {
        return;
    }
    let w = world_new();
    let a = tab(&w, "a.c");
    let respond = |response| {
        code_trust_ask(w.app, &a);
        assert!(is_open(&w.win));
        let dlg = w.win.child().unwrap().last_child().and_downcast::<AppDialog>().unwrap();
        dlg.response(response);
        assert!(!is_open(&w.win));
    };
    respond(ResponseType::Cancel);
    assert_eq!(saved(&w), None);
    respond(ResponseType::Yes);
    fake_lsp::spin_until(|| code_intel_provides(w.app, &a, IntelState::Ready, None));
    // Changed: the server stops and does not come back, no bar
    respond(ResponseType::No);
    assert_eq!(saved(&w), Some(false));
    assert!(!code_intel_provides(w.app, &a, IntelState::Running, None));
    assert!(!code_intel_provides(w.app, &a, IntelState::Start, None));
    assert!(shown(&a).is_none());
    // No server for the file
    let t = tab(&w, "notes.txt");
    code_trust_ask(w.app, &t);
    assert!(!is_open(&w.win));
    assert_eq!(notice(w.app).as_deref(), Some("No language server for this file"));
    free(w);
}
