//! editor_info: the branch and path relative to the repository, the base
//! folder or home (read once until forgotten), the language from the name,
//! the Dungeon buffer, the backend without a server, the line diagnostic in
//! each mode's style and its clearing.

use lookin::core::app_types::app_static;
use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::text::set_text;
use crate::support::widget_tree::{has_class, sink, tooltip, unref};
use crate::support::{borrowed, cstr, set_contents, setenv, tmp_dir, Suite};
use glib::ffi as gf;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::code::code_diag::{code_diag_shutdown, code_diag_store};
use lookin::code::lsp_protocol::LspDiagnostic;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor_defs::*;
use lookin::editor::editor_info::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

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

fn tab_new(app: *mut AppData, path: &Path, name: &str) -> *mut EditorTab {
    // SAFETY: a zeroed EditorTab, GTK started
    unsafe {
        let t = crate::support::editor::tab_new(app, Some(path.to_str().unwrap()));
        (*t).name.set(lookin::glib::take(gstr(name)).as_deref());
        (*t).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        set_text((*t).buffer.ptr(), "one\ntwo\nthree\n");
        (*t).view.set_ptr(sink(g::gtk_text_view_new_with_buffer((*t).buffer.ptr())));
        t
    }
}

fn tab_free(t: *mut EditorTab) {
    // SAFETY: a tab of tab_new(), freed once
    unsafe {
        unref((*t).view.ptr());
        unref((*t).buffer.ptr());
        (*t).path.clear();
        (*t).name.clear();
        crate::support::editor::tab_free(t);
    }
}

fn info_new() -> EditorInfo {
    EditorInfo::default()
}

fn get(app: *mut AppData, t: *mut EditorTab, info: &mut EditorInfo) {
    *info = editor_info_get(app_static(app), &crate::support::editor::tab_rc(t));
}

fn clear(info: &mut EditorInfo) {
    *info = EditorInfo::default();
}

fn forget(t: *mut EditorTab) {
    editor_info_forget(&crate::support::editor::tab_rc(t));
}

fn s(v: &Option<Vec<u8>>) -> Option<&str> {
    v.as_deref().map(|b| std::str::from_utf8(b).unwrap())
}

fn sp(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string alive while the case reads it
    unsafe { borrowed(p) }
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
    get(app, t, &mut info);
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
    get(app, t, &mut info);
    assert_eq!(s(&info.branch), Some("topic"));
    clear(&mut info);
    forget(t);
    get(app, t, &mut info);
    assert_eq!(s(&info.branch), Some("other"));
    clear(&mut info);
    // SAFETY: the app and the tab, their string fields g_malloc'd
    unsafe {
        // Outside a repository: from the base folder (trailing slashes too), else
        // home, else the full path
        let base = tmp.join("base");
        let tool = base.join("lib").join("tool.PY");
        write_file(&tool, "x = 1\n");
        (*app).base_dir.set(Some(&format!("{}//", p(&base)).as_bytes()));
        (*t).path.set(Some(p(&tool)).map(str::as_bytes));
        (*t).name.set(Some("tool.PY").map(str::as_bytes));
        get(app, t, &mut info); // another path: read again
        assert!(info.branch.is_none());
        assert_eq!(s(&info.relpath), Some("lib/tool.PY"));
        assert_eq!(s(&info.language), Some("PY"));
        assert_eq!(s(&info.language_id), Some("py"));
        clear(&mut info);
        (*app).base_dir.set(Some("/nowhere").map(str::as_bytes));
        let home = sp(gf::g_get_home_dir()).unwrap().to_string();
        let home_file = Path::new(&home).join("editor_info_test_file");
        (*t).path.set(Some(p(&home_file)).map(str::as_bytes));
        (*t).name.set(Some("Makefile").map(str::as_bytes));
        get(app, t, &mut info);
        assert_eq!(s(&info.relpath), Some("~/editor_info_test_file"));
        assert_eq!(s(&info.language), Some("Text"));
        assert_eq!(s(&info.language_id), Some("text"));
        clear(&mut info);
        (*t).path.set(Some("/etc/hostname.d/x").map(str::as_bytes));
        get(app, t, &mut info);
        assert_eq!(s(&info.relpath), Some("/etc/hostname.d/x"));
        clear(&mut info);
        // Not below a folder only sharing its start: from home or in full
        (*app).base_dir.set(Some(&format!("{}/li", p(&base)).as_bytes()));
        (*t).path.set(Some(p(&tool)).map(str::as_bytes));
        get(app, t, &mut info);
        assert_eq!(s(&info.relpath), Some(p(&tool)));
        clear(&mut info);
        // Buffers: their name (also with a path); the Dungeon
        (*t).is_buffer.set(true);
        (*t).name.set(Some("*scratch*").map(str::as_bytes));
        forget(t);
        get(app, t, &mut info);
        assert_eq!(s(&info.relpath), Some("*scratch*"));
        assert!(info.branch.is_none());
        clear(&mut info);
        (*t).path.set(None.map(str::as_bytes));
        (*t).name.set(Some("*dungeon*").map(str::as_bytes));
        get(app, t, &mut info);
        assert_eq!(s(&info.relpath), Some("*dungeon*"));
        assert_eq!(s(&info.language), Some("Dungeon"));
        assert_eq!(s(&info.language_id), Some("dungeon"));
        clear(&mut info);
        // Nothing without a view, a tab or an app
        assert!(info.relpath.is_none());
        let view = (*t).view.ptr();
        (*t).view.clear();
        get(app, t, &mut info);
        assert!(info.language.is_none());
        forget(t);
        (*t).view.set_ptr(view);
        tab_free(t);
        (*app).base_dir.clear();
    }
}

fn store(app: *mut AppData, path: &str, line: i32, sev: c_int, msg: &str) {
    let d = LspDiagnostic { line, end_line: line, end_column: 1, severity: sev, message: cstr(msg), ..Default::default() };
    code_diag_store(app_static(app), path.as_bytes(), None, vec![d]);
}

fn update(app: *mut AppData, t: *mut EditorTab, label: *mut GtkWidget, clear: Option<&str>, line: i32, shown: Option<&mut i32>) {
    // SAFETY: NULL or a label
    let label: Option<glib::translate::Borrowed<gtk4::Label>> =
        (!label.is_null()).then(|| unsafe { glib::translate::from_glib_borrow(label.cast::<g::GtkLabel>()) });
    editor_info_update_line_diag(app_static(app), &crate::support::editor::tab_rc(t), label.as_deref(), clear.unwrap_or(""), line, shown);
}

fn text(label: *mut GtkWidget) -> String {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_text(label.cast())) }.unwrap_or("").to_string()
}

fn add_class(w: *mut GtkWidget, c: &str) {
    let c = cstr(c);
    // SAFETY: a live widget
    unsafe { g::gtk_widget_add_css_class(w, c.as_ptr()) };
}

fn line_diag() {
    if no_display() {
        return;
    }
    let app = app_new();
    let path = tmp().join("diag.c");
    write_file(&path, "a\nb\nc\n");
    let pc = cstr(p(&path));
    // SAFETY: a C string; the result handed over
    let canon = unsafe { crate::support::owned(gf::g_canonicalize_filename(pc.as_ptr(), std::ptr::null())) }.unwrap();
    let t = tab_new(app, &path, "diag.c");
    // SAFETY: GTK started; the tab's fields
    unsafe {
        let label = sink(g::gtk_label_new(c"before".as_ptr()));
        let mut shown = 0;
        // Clean line, nothing shown: untouched
        update(app, t, label, Some("clean"), 0, Some(&mut shown));
        assert_eq!(text(label), "before");
        store(app, &canon, 1, LSP_SEVERITY_WARNING, "unused");
        (*t).mode.set(EDITOR_MODE_NOTEPAD);
        update(app, t, label, Some("clean"), 1, Some(&mut shown));
        assert_ne!(shown, 0);
        assert_eq!(text(label), "Warning: unused");
        assert_eq!(tooltip(label).as_deref(), Some("Warning: unused"));
        assert!(has_class(label, "editor-diag-warning"));
        (*t).mode.set(EDITOR_MODE_VIM);
        add_class(label, "vim-message-error");
        update(app, t, label, Some("clean"), 1, Some(&mut shown));
        assert_eq!(text(label), "W: unused");
        assert!(!has_class(label, "vim-message-error"));
        store(app, &canon, 1, LSP_SEVERITY_ERROR, "bad");
        update(app, t, label, Some("clean"), 1, Some(&mut shown));
        assert_eq!(text(label), "E: bad");
        assert!(has_class(label, "editor-diag-error"));
        assert!(!has_class(label, "editor-diag-warning"));
        (*t).mode.set(EDITOR_MODE_EMACS);
        store(app, &canon, 1, LSP_SEVERITY_INFO, "note");
        update(app, t, label, Some("clean"), 1, Some(&mut shown));
        assert_eq!(text(label), "Flymake: note");
        assert!(has_class(label, "editor-diag-info"));
        (*t).mode.set(EDITOR_MODE_ORGMODE);
        update(app, t, label, Some("clean"), 1, Some(&mut shown));
        assert_eq!(text(label), "Flymake: note");
        (*t).mode.set(EDITOR_MODE_NOTEPAD);
        update(app, t, label, Some("clean"), 1, Some(&mut shown));
        assert_eq!(text(label), "Info: note");
        store(app, &canon, 1, LSP_SEVERITY_ERROR, "bad");
        update(app, t, label, Some("clean"), 1, Some(&mut shown));
        assert_eq!(text(label), "Error: bad");
        // A clean line: back to the clear text, classes and tooltip gone
        update(app, t, label, Some("clean"), 2, Some(&mut shown));
        assert_eq!(shown, 0);
        assert_eq!(text(label), "clean");
        assert!(!has_class(label, "editor-diag-error"));
        assert_eq!(tooltip(label), None);
        shown = 1;
        update(app, t, label, None, 2, Some(&mut shown));
        assert_eq!(text(label), "");
        update(app, t, null_mut(), None, 1, Some(&mut shown));
        update(app, t, label, None, 1, None);
        assert_eq!(text(label), "");
        // Clearing the classes
        add_class(label, "editor-diag-warning");
        add_class(label, "editor-diag-info");
        g::gtk_widget_set_tooltip_text(label, c"tip".as_ptr());
        editor_info_clear_diag_classes(&lookin::gtk_glue::borrow_c(label));
        assert!(!has_class(label, "editor-diag-warning"));
        assert!(!has_class(label, "editor-diag-info"));
        assert_eq!(tooltip(label), None);
        code_diag_shutdown(app_static(app));
        unref(label);
        tab_free(t);
    }
}
