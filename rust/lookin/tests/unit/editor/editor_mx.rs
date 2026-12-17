//! editor_mx: the code command names, and the commands run in real editor
//! tabs (Notepad mode): their messages in the status label, the tagbar
//! toggled, the Problems page opened, names that are not theirs refused.

use crate::support::app::{app_new, gstr, spin};
use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, set_contents, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor::{editor_find_tab, editor_open_file};
use lookin::editor::editor_defs::EDITOR_MODE_NOTEPAD;
use lookin::editor::editor_modes_private::EditorModeState;
use lookin::editor::editor_mx::*;
use lookin::editor::editor_tagbar::editor_tagbar_shown;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "editor_mx",
    display: true,
    cases: &[("is_code", is_code), ("text_file", text_file), ("tagbar", tagbar)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn mx_is_code(cmd: Option<&str>) -> bool {
    let c = cmd.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { editor_mx_is_code(c.as_ref().map_or(null(), |c| c.as_ptr())) != 0 }
}

fn run_ex(tab: *mut EditorTab, name: Option<&str>) -> bool {
    let c = name.map(cstr);
    // SAFETY: NULL or a live tab, NULL or a C string
    unsafe { editor_mx_run_ex(tab, c.as_ref().map_or(null(), |c| c.as_ptr())) != 0 }
}

fn run_code(tab: *mut EditorTab, cmd: Option<&str>) {
    let c = cmd.map(cstr);
    // SAFETY: NULL or a live tab, NULL or a C string
    unsafe { editor_mx_run_code(tab, c.as_ref().map_or(null(), |c| c.as_ptr())) };
}

fn is_code() {
    let yes = [
        "imenu-list",
        "imenu-list-smart-toggle",
        "flymake-show-buffer-diagnostics",
        "lsp-rename",
        "lsp-format-buffer",
        "lsp-format-region",
        "lsp-execute-code-action",
        "lsp-find-implementation",
        "lsp-find-type-definition",
    ];
    for y in yes {
        assert!(mx_is_code(Some(y)), "{y}");
    }
    let no = ["", "imenu", "lsp-find-", "flymake-", "LSP-RENAME", " lsp-rename", "lsp-rename ", "lsp-find-definition", "save-buffer"];
    for n in no {
        assert!(!mx_is_code(Some(n)), "{n}");
    }
    assert!(!mx_is_code(None));
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
    dir: PathBuf,
}

impl World {
    fn new() -> World {
        let app = app_new();
        // SAFETY: a zeroed AppData, GTK started
        unsafe {
            (*app).buffer = g::gtk_text_buffer_new(null_mut());
            (*app).notebook = g::gtk_notebook_new();
            g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_label_new(c"preview".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
            g::gtk_widget_set_size_request((*app).notebook, 600, 400);
            let win = window((*app).notebook);
            (*app).window = win.cast();
            let dir = tmp_dir("editor_mx_XXXXXX");
            (*app).base_dir = gstr(dir.to_str().unwrap());
            World { app, win, dir }
        }
    }

    fn open_file(&self, name: &str, text: &str) -> *mut EditorTab {
        let path = self.dir.join(name);
        set_contents(&path, text);
        let (n, p) = (cstr(name), cstr(path.to_str().unwrap()));
        // SAFETY: the world's AppData, C strings
        let tab = unsafe {
            editor_open_file(self.app, n.as_ptr(), p.as_ptr());
            spin(50);
            editor_find_tab(self.app, p.as_ptr())
        };
        assert!(!tab.is_null());
        tab
    }

    fn clear(self) {
        // SAFETY: the world's window
        unsafe { g::gtk_window_destroy(self.win.cast()) };
        spin(20);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn status_label(tab: *mut EditorTab) -> *mut GtkWidget {
    // SAFETY: a live tab; its mode state is an EditorModeState
    unsafe { (*((*tab).mode_state as *mut EditorModeState)).np_status_label }
}

fn status(tab: *mut EditorTab) -> String {
    // SAFETY: the status label of a live tab
    unsafe { borrowed(g::gtk_label_get_text(status_label(tab).cast())).unwrap().to_string() }
}

fn status_clear(tab: *mut EditorTab) {
    // SAFETY: the status label of a live tab
    unsafe { g::gtk_label_set_text(status_label(tab).cast(), c"".as_ptr()) };
}

fn text_file() {
    if no_display() {
        return;
    }
    let w = World::new();
    let tab = w.open_file("plain.txt", "just words\n");
    // SAFETY: a live tab
    assert_eq!(unsafe { (*tab).mode }, EDITOR_MODE_NOTEPAD);
    assert!(run_ex(tab, Some("TypeDefinition")));
    assert_eq!(status(tab), "No code navigation for this file type");
    status_clear(tab);
    run_code(tab, Some("lsp-find-implementation"));
    assert_eq!(status(tab), "No code navigation for this file type");
    status_clear(tab);
    // Not theirs: nothing
    assert!(!run_ex(tab, Some("Symbol")));
    assert!(!run_ex(tab, Some("")));
    assert!(!run_ex(tab, None));
    assert!(!run_ex(null_mut(), Some("Symbols")));
    run_code(tab, Some("save-buffer"));
    run_code(tab, None);
    run_code(null_mut(), Some("lsp-rename"));
    assert_eq!(status(tab), "");
    // The Problems page
    // SAFETY: the world's AppData
    unsafe {
        assert!((*w.app).problems_page.is_null());
        assert!(run_ex(tab, Some("Problems")));
        spin(30);
        assert!(!(*w.app).problems_page.is_null());
    }
    w.clear();
}

fn shown(tab: *mut EditorTab) -> i32 {
    // SAFETY: a live tab
    unsafe { editor_tagbar_shown(tab) }
}

fn tagbar() {
    if no_display() {
        return;
    }
    let w = World::new();
    let tab = w.open_file("main.c", "static int helper(int x) {\n    return x;\n}\n\nint main(void) {\n    return helper(1);\n}\n");
    let before = shown(tab);
    run_code(tab, Some("imenu-list-smart-toggle"));
    spin(30);
    assert_ne!(shown(tab), before);
    assert!(run_ex(tab, Some("TagbarToggle")));
    spin(30);
    assert_eq!(shown(tab), before);
    run_code(tab, Some("imenu-list"));
    spin(30);
    assert_ne!(shown(tab), before);
    w.clear();
}
