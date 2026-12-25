//! code_problems, on the real diagnostics (code_diag) and editor_open_at
//! (the cursor put in the open tab of the file; the real editor notebooks
//! and Git tab): the Problems tab, movable with its layout key, goes after
//! the Git and References tabs, lists the workspace's files (a header per
//! file, its count, then its rows), sums them up, filters by severity and
//! text, opens a row; a workspace hidden keeps its tab aside and gets it
//! back; stepping moves the cursor and says the problem; close and
//! close_shown (also from an editor notebook, which then goes).

use crate::support::app::{app_new, keep, label_page, notebook, spin, viewer_box};
use crate::support::display::no_display;
use crate::support::editor::{cursor, cursor_at, is_tab, list_set, text_tab, view};
use crate::support::gui::{all_of, ancestor, children, emit, find, next, to, visible, window};
use crate::support::{cstr, Suite};
use gtk4::prelude::*;
use gtk4::{Label, ListView, Notebook, Orientation, SearchEntry, SingleSelection, ToggleButton, Widget};
use lookin::code::code_diag::{code_diag_forget, code_diag_shutdown, code_diag_store};
use lookin::code::code_problems::*;
use lookin::code::lsp_protocol::LspDiagnostic;
use lookin::core::app_types::{App, Tab};
use lookin::editor::editor_notebooks::{move_page_to, page_is_movable, page_layout_key};
use lookin::git::git_tab::{git_tab_init, git_tab_page};
use std::cell::RefCell;
use std::ffi::{c_int, CStr};

pub const SUITE: Suite = Suite { name: "code_problems", display: true, cases: &[("page", page)], ..Suite::BASE };

// LspSeverity (code/lsp_protocol.rs)
use lookin::code::lsp_protocol::{LSP_SEVERITY_ERROR, LSP_SEVERITY_INFO, LSP_SEVERITY_WARNING};

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
}

fn log() -> String {
    LOG.with_borrow(String::clone)
}

fn log_clear() {
    LOG.with_borrow_mut(String::clear);
}

fn on_message(_tab: &Tab, message: &CStr) {
    LOG.with_borrow_mut(|l| l.push_str(&format!("message {};", message.to_str().unwrap())));
}

fn diag(line: i32, col: i32, sev: c_int, message: &str, source: Option<&str>) -> LspDiagnostic {
    LspDiagnostic {
        line,
        end_line: line,
        column: col,
        end_column: col + 1,
        severity: sev,
        message: cstr(message),
        source: source.map(cstr),
    }
}

fn store(app: App, path: &str, items: Vec<LspDiagnostic>) {
    code_diag_store(app, path.as_bytes(), None, items);
}

fn forget(app: App, path: &str) {
    code_diag_forget(app, path.as_bytes());
}

/// The text of the visible labels of the page, '|' after each
#[track_caller]
fn assert_page(app: App, expected: &str) {
    spin(150);
    let labels = all_of::<Label>(app.problems_page.get().expect("the page"));
    let text: String = labels.iter().filter(|l| l.get_visible()).map(|l| format!("{}|", l.text())).collect();
    assert_eq!(text, expected);
}

/// The notebook holding child as a page
fn page_notebook(child: &Widget) -> Option<Notebook> {
    ancestor::<Notebook>(child.parent()?).filter(|nb| nb.page_num(child).is_some())
}

fn page() {
    if no_display() {
        return;
    }
    log_clear();
    let app = app_new();
    app.base_dir.set(Some(b"/p"));
    let tab = text_tab(None, "/q/open.c", "int x;\nint y\nint z\n");
    list_set(&app.editors, std::slice::from_ref(&tab));
    let viewer = keep(viewer_box(app));
    let nb = &notebook(app);
    label_page(nb, "preview", "preview");
    git_tab_init(app); // the real Git tab, second
    assert!(git_tab_page(app).is_some());
    label_page(nb, "other", "other");
    viewer.set_visible(false);
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    bx.append(&view(&tab));
    bx.append(&viewer);
    let win = window(&bx);
    app.window.set(Some(&win));

    store(
        app,
        "/q/open.c",
        vec![
            diag(1, 5, LSP_SEVERITY_ERROR, "expected ';'\r\nhere", Some("clang")),
            diag(0, 4, LSP_SEVERITY_WARNING, "unused x", None),
        ],
    ); // open in the workspace
    store(app, "/p/sub/b.py", vec![diag(2, 0, LSP_SEVERITY_INFO, "note", Some(""))]); // under the folder
    store(app, "/z/far.c", vec![diag(0, 0, LSP_SEVERITY_ERROR, "elsewhere", None)]); // neither

    code_problems_show(app, &tab);
    let page = keep(app.problems_page.get().expect("the page"));
    assert!(visible(&viewer));
    assert_eq!(nb.page_num(&page), Some(2)); // after Git
    assert_eq!(nb.current_page(), Some(2));
    assert_eq!(log(), "");
    assert_eq!(page_layout_key(&page), Some(c"problems"));
    assert!(page_is_movable(&page));
    assert_page(
        app,
        concat!(
            "1 error · 1 warning · 1 info|Errors|Warnings|Info|Filter…|",
            "sub/b.py  (1)|info  note   (3:1)|",
            "open.c  (2)|warning  unused x   (1:5)|error  expected ';' here   [clang] (2:6)|"
        ),
    );
    let list: ListView = find(&page).unwrap();
    let sel: SingleSelection = list.model().and_downcast().unwrap();
    assert_eq!(sel.selected(), 1); // the first row

    // Rows open their place (the open tab of the file: the cursor
    // there); headers nothing
    log_clear();
    list.emit_by_name::<()>("activate", &[&4u32]);
    assert_eq!(cursor(&tab), (1, 5));
    assert!(is_tab(app.last_focused(), &tab));
    cursor_at(&tab, 0);
    list.emit_by_name::<()>("activate", &[&0u32]);
    assert_eq!(cursor(&tab), (0, 0));
    assert_eq!(log(), "");

    // Filters: the warnings off, then a text
    let warn: ToggleButton = to(next(find::<ToggleButton>(&page).unwrap()));
    warn.set_active(false);
    assert_page(
        app,
        concat!(
            "1 error · 1 warning · 1 info|Errors|Warnings|Info|Filter…|",
            "sub/b.py  (1)|info  note   (3:1)|open.c  (1)|error  expected ';' here   [clang] (2:6)|"
        ),
    );
    let entry: SearchEntry = find(&page).unwrap();
    entry.set_text("CLANG");
    emit(&entry, "search-changed");
    assert_page(
        app,
        concat!(
            "1 error · 1 warning · 1 info|Errors|Warnings|Info|Filter…|",
            "open.c  (1)|error  expected ';' here   [clang] (2:6)|"
        ),
    );
    entry.set_text("");
    emit(&entry, "search-changed");
    warn.set_active(true);

    // Another folder: what is under it
    app.base_dir.set(Some("/z".as_bytes()));
    code_problems_folder_changed(app);
    assert_page(
        app,
        concat!(
            "2 errors · 1 warning|Errors|Warnings|Info|Filter…|",
            "open.c  (2)|warning  unused x   (1:5)|error  expected ';' here   [clang] (2:6)|",
            "far.c  (1)|error  elsewhere   (1:1)|"
        ),
    ); // by full path

    // Stepping: forward from the start of the tab, wrapping; nothing in
    // a clean file
    log_clear();
    assert!(code_problems_step(app, &tab, true, Some(on_message)));
    assert!(code_problems_step(app, &tab, true, Some(on_message)));
    assert!(code_problems_step(app, &tab, true, Some(on_message)));
    assert_eq!(
        log(),
        concat!(
            "message [warning] unused x (1:5);message [error] expected ';' here (2:6);",
            "message [warning] unused x (1:5);"
        )
    );
    assert_eq!(cursor(&tab), (0, 4));
    assert!(code_problems_step(app, &tab, false, None));
    assert_eq!(cursor(&tab), (1, 5));
    forget(app, "/q/open.c");
    log_clear();
    assert!(!code_problems_step(app, &tab, true, Some(on_message)));
    assert_eq!(log(), "message No diagnostics in this file;");
    code_problems_refresh(app);
    assert_page(app, "1 error · 0 warnings|Errors|Warnings|Info|Filter…|far.c  (1)|error  elsewhere   (1:1)|");
    forget(app, "/z/far.c");
    code_problems_refresh(app);
    assert_page(app, "No problems detected in this workspace's files|Errors|Warnings|Info|Filter…|");

    // A workspace hidden keeps the tab aside, shown puts it back
    app.num_workspaces.set(2);
    app.current_ws.set(0);
    let ws = &app.workspaces[0];
    code_problems_workspace_hidden(app, ws);
    assert!(!app.problems_page.is_set());
    assert!(ws.problems_page.get().as_ref() == Some(&page));
    assert_eq!(nb.page_num(&page), None);
    code_problems_workspace_shown(app, ws);
    assert!(app.problems_page.get().as_ref() == Some(&page));
    assert!(!ws.problems_page.is_set());
    assert_eq!(nb.page_num(&page), Some(2));

    // Close it when it is the current page; not when another one is
    nb.set_current_page(Some(0));
    spin(150);
    assert_eq!(code_problems_close_shown(app), 0);
    nb.set_current_page(nb.page_num(&page));
    spin(150);
    assert_ne!(code_problems_close_shown(app), 0);
    assert!(!app.problems_page.is_set());
    assert_eq!(nb.n_pages(), 3);
    assert_eq!(code_problems_close_shown(app), 0);

    // Opened without being shown; closed; removed with its workspace
    assert!(code_problems_open(app).is_some());
    nb.set_current_page(Some(0));
    code_problems_close(app);
    assert!(!app.problems_page.is_set());
    code_problems_open(app);
    code_problems_workspace_removed(app, ws);
    assert!(!app.problems_page.is_set());
    assert_eq!(nb.n_pages(), 3);

    // In an editor notebook (the real editor_remove_page): closed, the
    // notebook left empty goes and the editor panel hides
    let editor_box = gtk4::Box::new(Orientation::Horizontal, 0);
    app.editor_box.set(Some(editor_box.upcast_ref()));
    bx.append(&editor_box);
    let enb = Notebook::new();
    editor_box.append(&enb);
    let page = code_problems_open(app).unwrap();
    move_page_to(app, &page, &enb, -1);
    assert!(page_notebook(&page) == Some(enb));
    assert_eq!(nb.n_pages(), 3);
    code_problems_close(app);
    assert!(!app.problems_page.is_set());
    assert!(children(&editor_box).is_empty());
    assert!(!visible(&editor_box));
    assert_eq!(nb.n_pages(), 3);

    win.destroy();
    code_diag_shutdown(app);
}
