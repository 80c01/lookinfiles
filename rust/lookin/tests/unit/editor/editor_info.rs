//! editor_info: the branch and path relative to the repository, the base
//! folder or home (read once until forgotten), the language from the name,
//! the Dungeon buffer, the backend without a server, the line diagnostic in
//! each mode's style and its clearing.

use crate::support::app::{app_new, gstr, set_str};
use crate::support::display::no_display;
use crate::support::text::set_text;
use crate::support::widget_tree::{has_class, sink, tooltip, unref};
use crate::support::{borrowed, cstr, set_contents, setenv, tmp_dir, Suite};
use glib::ffi as gf;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::code::code_diag::{code_diag_shutdown, code_diag_store};
use lookin::code::lsp_protocol::{lsp_diagnostic_free, LspDiagnostic};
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

// LspSeverity (src/code/lsp_protocol.h)
const LSP_SEVERITY_ERROR: c_int = 1;
const LSP_SEVERITY_WARNING: c_int = 2;
const LSP_SEVERITY_INFO: c_int = 3;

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
        let t = gf::g_malloc0(std::mem::size_of::<EditorTab>()) as *mut EditorTab;
        (*t).app = app;
        (*t).path = gstr(path.to_str().unwrap());
        (*t).name = gstr(name);
        (*t).buffer = g::gtk_text_buffer_new(null_mut());
        set_text((*t).buffer, "one\ntwo\nthree\n");
        (*t).view = sink(g::gtk_text_view_new_with_buffer((*t).buffer));
        t
    }
}

fn tab_free(t: *mut EditorTab) {
    // SAFETY: a tab of tab_new(), freed once
    unsafe {
        unref((*t).view);
        unref((*t).buffer);
        gf::g_free((*t).path.cast());
        gf::g_free((*t).name.cast());
        gf::g_free(t.cast());
    }
}

fn info_new() -> EditorInfo {
    // SAFETY: plain C data, valid zeroed
    unsafe { std::mem::zeroed() }
}

fn get(app: *mut AppData, t: *mut EditorTab, info: &mut EditorInfo) {
    // SAFETY: NULL or the app, a tab, a writable info
    unsafe { editor_info_get(app, t, info) };
}

fn clear(info: &mut EditorInfo) {
    // SAFETY: an info filled by editor_info_get()
    unsafe { editor_info_clear(info) };
}

fn forget(t: *mut EditorTab) {
    // SAFETY: NULL or a tab
    unsafe { editor_info_forget(t) };
}

fn s(p: *const c_char) -> Option<&'static str> {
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
    assert_eq!(s(info.branch), Some("topic"));
    assert_eq!(s(info.relpath), Some("src/main.c"));
    assert_eq!(s(info.language), Some("C"));
    assert_eq!(s(info.language_id), Some("c"));
    assert_eq!(info.server, 0);
    assert!(!info.backend.is_null());
    clear(&mut info);
    assert!(info.branch.is_null());
    assert!(info.backend.is_null());
    // Read once: a new branch shows after editor_info_forget()
    write_file(&head, "ref: refs/heads/other\n");
    get(app, t, &mut info);
    assert_eq!(s(info.branch), Some("topic"));
    clear(&mut info);
    forget(t);
    get(app, t, &mut info);
    assert_eq!(s(info.branch), Some("other"));
    clear(&mut info);
    // SAFETY: the app and the tab, their string fields g_malloc'd
    unsafe {
        // Outside a repository: from the base folder (trailing slashes too), else
        // home, else the full path
        let base = tmp.join("base");
        let tool = base.join("lib").join("tool.PY");
        write_file(&tool, "x = 1\n");
        set_str(&mut (*app).base_dir, Some(&format!("{}//", p(&base))));
        set_str(&mut (*t).path, Some(p(&tool)));
        set_str(&mut (*t).name, Some("tool.PY"));
        get(app, t, &mut info); // another path: read again
        assert!(info.branch.is_null());
        assert_eq!(s(info.relpath), Some("lib/tool.PY"));
        assert_eq!(s(info.language), Some("PY"));
        assert_eq!(s(info.language_id), Some("py"));
        clear(&mut info);
        set_str(&mut (*app).base_dir, Some("/nowhere"));
        let home = s(gf::g_get_home_dir()).unwrap().to_string();
        let home_file = Path::new(&home).join("editor_info_test_file");
        set_str(&mut (*t).path, Some(p(&home_file)));
        set_str(&mut (*t).name, Some("Makefile"));
        get(app, t, &mut info);
        assert_eq!(s(info.relpath), Some("~/editor_info_test_file"));
        assert_eq!(s(info.language), Some("Text"));
        assert_eq!(s(info.language_id), Some("text"));
        clear(&mut info);
        set_str(&mut (*t).path, Some("/etc/hostname.d/x"));
        get(app, t, &mut info);
        assert_eq!(s(info.relpath), Some("/etc/hostname.d/x"));
        clear(&mut info);
        // Not below a folder only sharing its start: from home or in full
        set_str(&mut (*app).base_dir, Some(&format!("{}/li", p(&base))));
        set_str(&mut (*t).path, Some(p(&tool)));
        get(app, t, &mut info);
        assert_eq!(s(info.relpath), Some(p(&tool)));
        clear(&mut info);
        // Buffers: their name (also with a path); the Dungeon
        (*t).is_buffer = 1;
        set_str(&mut (*t).name, Some("*scratch*"));
        forget(t);
        get(app, t, &mut info);
        assert_eq!(s(info.relpath), Some("*scratch*"));
        assert!(info.branch.is_null());
        clear(&mut info);
        set_str(&mut (*t).path, None);
        set_str(&mut (*t).name, Some("*dungeon*"));
        get(app, t, &mut info);
        assert_eq!(s(info.relpath), Some("*dungeon*"));
        assert_eq!(s(info.language), Some("Dungeon"));
        assert_eq!(s(info.language_id), Some("dungeon"));
        clear(&mut info);
        // Nothing without a view, a tab or an app
        get(null_mut(), t, &mut info);
        assert!(info.relpath.is_null());
        let view = (*t).view;
        (*t).view = null_mut();
        get(app, t, &mut info);
        assert!(info.language.is_null());
        forget(t);
        (*t).view = view;
        forget(null_mut());
        tab_free(t);
        gf::g_free((*app).base_dir.cast());
        gf::g_free(app.cast());
    }
}

fn store(app: *mut AppData, path: &str, line: i32, sev: c_int, msg: &str) {
    let pc = cstr(path);
    type Free = unsafe extern "C" fn(*mut LspDiagnostic);
    // SAFETY: an array of LspDiagnostic handed to code_diag_store()
    unsafe {
        let free = std::mem::transmute::<Free, unsafe extern "C" fn(gf::gpointer)>(lsp_diagnostic_free as Free);
        let diags = gf::g_ptr_array_new_with_free_func(Some(free));
        let d = gf::g_malloc0(std::mem::size_of::<LspDiagnostic>()) as *mut LspDiagnostic;
        (*d).line = line;
        (*d).end_line = line;
        (*d).end_column = 1;
        (*d).severity = sev;
        (*d).message = gstr(msg);
        gf::g_ptr_array_add(diags, d.cast());
        code_diag_store(app, pc.as_ptr(), null_mut(), diags.cast());
    }
}

fn update(app: *mut AppData, t: *mut EditorTab, label: *mut GtkWidget, clear: Option<&str>, line: i32, shown: Option<&mut i32>) {
    let c = clear.map(cstr);
    // SAFETY: the app, a tab, NULL or a label, NULL or a C string, NULL or writable
    unsafe {
        editor_info_update_line_diag(
            app,
            t,
            label,
            c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
            line,
            shown.map_or(null_mut(), |s| s as *mut i32),
        )
    };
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
        (*t).mode = EDITOR_MODE_NOTEPAD;
        update(app, t, label, Some("clean"), 1, Some(&mut shown));
        assert_ne!(shown, 0);
        assert_eq!(text(label), "Warning: unused");
        assert_eq!(tooltip(label).as_deref(), Some("Warning: unused"));
        assert!(has_class(label, "editor-diag-warning"));
        (*t).mode = EDITOR_MODE_VIM;
        add_class(label, "vim-message-error");
        update(app, t, label, Some("clean"), 1, Some(&mut shown));
        assert_eq!(text(label), "W: unused");
        assert!(!has_class(label, "vim-message-error"));
        store(app, &canon, 1, LSP_SEVERITY_ERROR, "bad");
        update(app, t, label, Some("clean"), 1, Some(&mut shown));
        assert_eq!(text(label), "E: bad");
        assert!(has_class(label, "editor-diag-error"));
        assert!(!has_class(label, "editor-diag-warning"));
        (*t).mode = EDITOR_MODE_EMACS;
        store(app, &canon, 1, LSP_SEVERITY_INFO, "note");
        update(app, t, label, Some("clean"), 1, Some(&mut shown));
        assert_eq!(text(label), "Flymake: note");
        assert!(has_class(label, "editor-diag-info"));
        (*t).mode = EDITOR_MODE_ORGMODE;
        update(app, t, label, Some("clean"), 1, Some(&mut shown));
        assert_eq!(text(label), "Flymake: note");
        (*t).mode = EDITOR_MODE_NOTEPAD;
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
        editor_info_clear_diag_classes(label);
        assert!(!has_class(label, "editor-diag-warning"));
        assert!(!has_class(label, "editor-diag-info"));
        assert_eq!(tooltip(label), None);
        editor_info_clear_diag_classes(null_mut());
        code_diag_shutdown(app);
        unref(label);
        tab_free(t);
        gf::g_free(app.cast());
    }
}
