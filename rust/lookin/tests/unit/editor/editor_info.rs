//! editor_info: the branch and path relative to the repository, the base
//! folder or home (read once until forgotten), the language from the name,
//! the Dungeon buffer, the backend without a server, the line diagnostic in
//! each mode's style and its clearing.

use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::editor::text_tab;
use crate::support::gui::{has_class, label_text as text, tooltip};
use crate::support::{cstr, set_contents, setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::Label;
use lookin::code::code_diag::{code_diag_shutdown, code_diag_store};
use lookin::code::lsp_protocol::LspDiagnostic;
use lookin::core::app_types::{App, Tab};
use lookin::core::view_modes::EditorMode;
use lookin::editor::editor_info::*;
use std::cell::RefCell;
use std::ffi::c_int;
use std::path::{Path, PathBuf};

pub const SUITE: Suite = Suite {
    name: "editor_info",
    display: true,
    cases: &[("place", place), ("line_diag", line_diag)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// LspSeverity (code/lsp_protocol.rs)
use lookin::code::lsp_protocol::{LSP_SEVERITY_ERROR, LSP_SEVERITY_INFO, LSP_SEVERITY_WARNING};

thread_local! {
    static TMP: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

fn tmp() -> PathBuf {
    TMP.with_borrow(PathBuf::clone)
}

fn init() {
    setenv("LANGUAGE", "C");
    TMP.set(tmp_dir("editor_info_XXXXXX"));
}

fn fini() {
    let _ = std::fs::remove_dir_all(tmp());
}

fn write_file(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    set_contents(path, text);
}

fn tab_new(app: App, path: &Path, name: &str) -> Tab {
    let t = text_tab(app, p(path), "one\ntwo\nthree\n");
    t.name.set(Some(name.as_bytes()));
    t
}

fn info_new() -> EditorInfo {
    EditorInfo::default()
}

fn get(app: App, t: &Tab, info: &mut EditorInfo) {
    *info = editor_info_get(app, t);
}

fn clear(info: &mut EditorInfo) {
    *info = EditorInfo::default();
}

fn forget(t: &Tab) {
    editor_info_forget(t);
}

fn s(v: &Option<Vec<u8>>) -> Option<&str> {
    v.as_deref().map(|b| std::str::from_utf8(b).unwrap())
}

fn p(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn place() {
    if no_display() {
        return;
    }
    let app = app_new();
    let tmp = tmp();
    let repo_file = tmp.join("repo").join("src").join("main.c");
    let head = tmp.join("repo").join(".git").join("HEAD");
    write_file(&repo_file, "int x;\n");
    write_file(&head, "ref: refs/heads/topic\n");
    let t = tab_new(app, &repo_file, "main.c");
    let mut info = info_new();
    get(app, &t, &mut info);
    assert_eq!(s(&info.branch), Some("topic"));
    assert_eq!(s(&info.relpath), Some("src/main.c"));
    assert_eq!(s(&info.language), Some("C"));
    assert_eq!(s(&info.language_id), Some("c"));
    assert!(!info.server);
    assert!(info.backend.is_some());
    clear(&mut info);
    assert!(info.branch.is_none());
    assert!(info.backend.is_none());
    // Read once: a new branch shows after editor_info_forget()
    write_file(&head, "ref: refs/heads/other\n");
    get(app, &t, &mut info);
    assert_eq!(s(&info.branch), Some("topic"));
    clear(&mut info);
    forget(&t);
    get(app, &t, &mut info);
    assert_eq!(s(&info.branch), Some("other"));
    clear(&mut info);
    // Outside a repository: from the base folder (trailing slashes too), else
    // home, else the full path
    let base = tmp.join("base");
    let tool = base.join("lib").join("tool.PY");
    write_file(&tool, "x = 1\n");
    app.base_dir.set(Some(format!("{}//", p(&base)).as_bytes()));
    t.path.set(Some(p(&tool).as_bytes()));
    t.name.set(Some(b"tool.PY"));
    get(app, &t, &mut info); // another path: read again
    assert!(info.branch.is_none());
    assert_eq!(s(&info.relpath), Some("lib/tool.PY"));
    assert_eq!(s(&info.language), Some("PY"));
    assert_eq!(s(&info.language_id), Some("py"));
    clear(&mut info);
    app.base_dir.set(Some(b"/nowhere"));
    let home = glib::home_dir();
    let home_file = home.join("editor_info_test_file");
    t.path.set(Some(p(&home_file).as_bytes()));
    t.name.set(Some(b"Makefile"));
    get(app, &t, &mut info);
    assert_eq!(s(&info.relpath), Some("~/editor_info_test_file"));
    assert_eq!(s(&info.language), Some("Text"));
    assert_eq!(s(&info.language_id), Some("text"));
    clear(&mut info);
    t.path.set(Some(b"/etc/hostname.d/x"));
    get(app, &t, &mut info);
    assert_eq!(s(&info.relpath), Some("/etc/hostname.d/x"));
    clear(&mut info);
    // Not below a folder only sharing its start: from home or in full
    app.base_dir.set(Some(format!("{}/li", p(&base)).as_bytes()));
    t.path.set(Some(p(&tool).as_bytes()));
    get(app, &t, &mut info);
    assert_eq!(s(&info.relpath), Some(p(&tool)));
    clear(&mut info);
    // Buffers: their name (also with a path); the Dungeon
    t.is_buffer.set(true);
    t.name.set(Some(b"*scratch*"));
    forget(&t);
    get(app, &t, &mut info);
    assert_eq!(s(&info.relpath), Some("*scratch*"));
    assert!(info.branch.is_none());
    clear(&mut info);
    t.path.clear();
    t.name.set(Some(b"*dungeon*"));
    get(app, &t, &mut info);
    assert_eq!(s(&info.relpath), Some("*dungeon*"));
    assert_eq!(s(&info.language), Some("Dungeon"));
    assert_eq!(s(&info.language_id), Some("dungeon"));
    clear(&mut info);
    // Nothing without a view, a tab or an app
    assert!(info.relpath.is_none());
    let view = t.view.get();
    t.view.clear();
    get(app, &t, &mut info);
    assert!(info.language.is_none());
    forget(&t);
    t.view.set(view.as_ref());
    app.base_dir.clear();
}

fn store(app: App, path: &str, line: i32, sev: c_int, msg: &str) {
    let d =
        LspDiagnostic { line, end_line: line, end_column: 1, severity: sev, message: cstr(msg), ..Default::default() };
    code_diag_store(app, path.as_bytes(), None, vec![d]);
}

fn update(app: App, t: &Tab, label: Option<&Label>, clear: Option<&str>, line: i32, shown: Option<&mut bool>) {
    editor_info_update_line_diag(app, t, label, clear.unwrap_or(""), line, shown);
}

fn line_diag() {
    if no_display() {
        return;
    }
    let app = app_new();
    let path = tmp().join("diag.c");
    write_file(&path, "a\nb\nc\n");
    let canon = path.canonicalize().unwrap();
    let canon = p(&canon);
    let t = tab_new(app, &path, "diag.c");
    let label = &Label::new(Some("before"));
    let mut shown = false;
    // Clean line, nothing shown: untouched
    update(app, &t, Some(label), Some("clean"), 0, Some(&mut shown));
    assert_eq!(text(label), "before");
    store(app, canon, 1, LSP_SEVERITY_WARNING, "unused");
    t.mode.set(EditorMode::Notepad);
    update(app, &t, Some(label), Some("clean"), 1, Some(&mut shown));
    assert!(shown);
    assert_eq!(text(label), "Warning: unused");
    assert_eq!(tooltip(label).as_deref(), Some("Warning: unused"));
    assert!(has_class(label, "editor-diag-warning"));
    t.mode.set(EditorMode::Vim);
    label.add_css_class("vim-message-error");
    update(app, &t, Some(label), Some("clean"), 1, Some(&mut shown));
    assert_eq!(text(label), "W: unused");
    assert!(!has_class(label, "vim-message-error"));
    store(app, canon, 1, LSP_SEVERITY_ERROR, "bad");
    update(app, &t, Some(label), Some("clean"), 1, Some(&mut shown));
    assert_eq!(text(label), "E: bad");
    assert!(has_class(label, "editor-diag-error"));
    assert!(!has_class(label, "editor-diag-warning"));
    t.mode.set(EditorMode::Emacs);
    store(app, canon, 1, LSP_SEVERITY_INFO, "note");
    update(app, &t, Some(label), Some("clean"), 1, Some(&mut shown));
    assert_eq!(text(label), "Flymake: note");
    assert!(has_class(label, "editor-diag-info"));
    t.mode.set(EditorMode::Orgmode);
    update(app, &t, Some(label), Some("clean"), 1, Some(&mut shown));
    assert_eq!(text(label), "Flymake: note");
    t.mode.set(EditorMode::Notepad);
    update(app, &t, Some(label), Some("clean"), 1, Some(&mut shown));
    assert_eq!(text(label), "Info: note");
    store(app, canon, 1, LSP_SEVERITY_ERROR, "bad");
    update(app, &t, Some(label), Some("clean"), 1, Some(&mut shown));
    assert_eq!(text(label), "Error: bad");
    // A clean line: back to the clear text, classes and tooltip gone
    update(app, &t, Some(label), Some("clean"), 2, Some(&mut shown));
    assert!(!shown);
    assert_eq!(text(label), "clean");
    assert!(!has_class(label, "editor-diag-error"));
    assert_eq!(tooltip(label), None);
    shown = true;
    update(app, &t, Some(label), None, 2, Some(&mut shown));
    assert_eq!(text(label), "");
    update(app, &t, None, None, 1, Some(&mut shown));
    update(app, &t, Some(label), None, 1, None);
    assert_eq!(text(label), "");
    // Clearing the classes
    label.add_css_class("editor-diag-warning");
    label.add_css_class("editor-diag-info");
    label.set_tooltip_text(Some("tip"));
    editor_info_clear_diag_classes(label.upcast_ref());
    assert!(!has_class(label, "editor-diag-warning"));
    assert!(!has_class(label, "editor-diag-info"));
    assert_eq!(tooltip(label), None);
    code_diag_shutdown(app);
}
