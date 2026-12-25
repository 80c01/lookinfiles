//! editor_mx: the code command names, and the commands run in real editor
//! tabs (Notepad mode): their messages in the status label, the tagbar
//! toggled, the Problems page opened, names that are not theirs refused.

use crate::support::app::{app_new, label_page, new_notebook, spin};
use crate::support::display::no_display;
use crate::support::gui::window;
use crate::support::{set_contents, setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{Label, TextBuffer, Window};
use lookin::core::app_types::{App, Tab};
use lookin::editor::editor::{editor_tab_of_path, open_file};
use lookin::editor::editor_defs::EDITOR_MODE_NOTEPAD;
use lookin::editor::editor_modes_private::mode_state;
use lookin::editor::editor_mx::*;
use lookin::editor::editor_tagbar::editor_tagbar_shown;
use std::path::PathBuf;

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
    editor_mx_is_code(cmd.unwrap_or_default().as_bytes())
}

fn run_ex(tab: &Tab, name: Option<&str>) -> bool {
    editor_mx_run_ex(tab, name.unwrap_or_default().as_bytes())
}

fn run_code(tab: &Tab, cmd: Option<&str>) {
    editor_mx_run_code(tab, cmd.unwrap_or_default().as_bytes());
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
    let no = [
        "",
        "imenu",
        "lsp-find-",
        "flymake-",
        "LSP-RENAME",
        " lsp-rename",
        "lsp-rename ",
        "lsp-find-definition",
        "save-buffer",
    ];
    for n in no {
        assert!(!mx_is_code(Some(n)), "{n}");
    }
    assert!(!mx_is_code(None));
}

struct World {
    app: App,
    win: Window,
    dir: PathBuf,
    /// held for app.buffer
    _buffer: TextBuffer,
}

impl World {
    fn new() -> World {
        let app = app_new();
        let buffer = TextBuffer::new(None);
        app.buffer.set(Some(&buffer));
        let nb = new_notebook(app);
        label_page(&nb, "preview", "Preview");
        nb.set_size_request(600, 400);
        let win = window(&nb);
        app.window.set(Some(&win));
        let dir = tmp_dir("editor_mx_XXXXXX");
        app.base_dir.set(Some(dir.to_str().unwrap().as_bytes()));
        World { app, win, dir, _buffer: buffer }
    }

    fn open_file(&self, name: &str, text: &str) -> Tab {
        let path = self.dir.join(name);
        set_contents(&path, text);
        let path = path.to_str().unwrap().as_bytes();
        open_file(self.app, Some(name.as_bytes()), Some(path));
        spin(50);
        editor_tab_of_path(self.app, path).expect("a tab")
    }

    fn clear(self) {
        self.win.destroy();
        spin(20);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn status_label(tab: &Tab) -> Label {
    mode_state(tab).and_then(|s| s.borrow().np_status_label.clone()).expect("the status label")
}

fn status(tab: &Tab) -> String {
    status_label(tab).text().into()
}

fn status_clear(tab: &Tab) {
    status_label(tab).set_text("");
}

fn text_file() {
    if no_display() {
        return;
    }
    let w = World::new();
    let tab = w.open_file("plain.txt", "just words\n");
    assert_eq!(tab.mode.get(), EDITOR_MODE_NOTEPAD);
    assert!(run_ex(&tab, Some("TypeDefinition")));
    assert_eq!(status(&tab), "No code navigation for this file type");
    status_clear(&tab);
    run_code(&tab, Some("lsp-find-implementation"));
    assert_eq!(status(&tab), "No code navigation for this file type");
    status_clear(&tab);
    // Not theirs: nothing
    assert!(!run_ex(&tab, Some("Symbol")));
    assert!(!run_ex(&tab, Some("")));
    assert!(!run_ex(&tab, None));
    run_code(&tab, Some("save-buffer"));
    run_code(&tab, None);
    assert_eq!(status(&tab), "");
    // The Problems page
    assert!(!w.app.problems_page.is_set());
    assert!(run_ex(&tab, Some("Problems")));
    spin(30);
    assert!(w.app.problems_page.is_set());
    w.clear();
}

fn shown(tab: &Tab) -> bool {
    editor_tagbar_shown(tab)
}

fn tagbar() {
    if no_display() {
        return;
    }
    let w = World::new();
    let tab = w.open_file(
        "main.c",
        "static int helper(int x) {\n    return x;\n}\n\nint main(void) {\n    return helper(1);\n}\n",
    );
    let before = shown(&tab);
    run_code(&tab, Some("imenu-list-smart-toggle"));
    spin(30);
    assert_ne!(shown(&tab), before);
    assert!(run_ex(&tab, Some("TagbarToggle")));
    spin(30);
    assert_eq!(shown(&tab), before);
    run_code(&tab, Some("imenu-list"));
    spin(30);
    assert_ne!(shown(&tab), before);
    w.clear();
}
