//! The commands of code navigation and language servers typed by name
//! (editor/editor_mx.rs): the Emacs M-x ones (imenu-list,
//! flymake-show-buffer-diagnostics, lsp-rename, lsp-format-buffer / -region,
//! lsp-execute-code-action, lsp-find-implementation,
//! lsp-find-type-definition) and the Vim Ex ones (:Symbols, :WSymbols,
//! :TagbarToggle, :References, :Problems, :Rename, :Format, :CodeAction,
//! :Implementation, :TypeDefinition).

use crate::editor::editor_modes::editor_mode_message;
use crate::code::code_actions::{code_actions_format, code_actions_show};
use crate::code::code_goto::code_goto_implementation;
use crate::code::code_nav::CodeNavMessageFunc;
use crate::code::code_problems::code_problems_show;
use crate::code::code_refs_find::code_refs_find;
use crate::code::code_rename::code_rename_start;
use crate::code::code_symbols::code_symbols_show;
use crate::code::code_workspace_symbols::code_workspace_symbols_show;
use crate::core::app_types::EditorTab;
use crate::editor::editor_defs::tab_app;
use crate::editor::editor_tagbar::editor_tagbar_toggle;
use crate::glib::{Gboolean, TRUE};

const CODE_COMMANDS: [&[u8]; 9] = [
    b"imenu-list",
    b"imenu-list-smart-toggle",
    b"flymake-show-buffer-diagnostics",
    b"lsp-rename",
    b"lsp-format-buffer",
    b"lsp-format-region",
    b"lsp-execute-code-action",
    b"lsp-find-implementation",
    b"lsp-find-type-definition",
];

const MESSAGE: CodeNavMessageFunc = Some(editor_mode_message);

/// Whether cmd (lower case, trimmed) is one of them
pub fn editor_mx_is_code(cmd: &[u8]) -> bool {
    CODE_COMMANDS.contains(&cmd)
}

/// Run it in tab (NULL or an editor tab; the minibuffer already closed)
pub fn editor_mx_run_code(tab: *mut EditorTab, c: &[u8]) {
    if tab.is_null() {
        return;
    }
    let app = tab_app(tab);
    // SAFETY: the tab and its application, alive during the call
    unsafe {
        if c.starts_with(b"imenu-list") {
            editor_tagbar_toggle(app, tab, MESSAGE); // the tagbar
        } else if c.starts_with(b"flymake-") {
            code_problems_show(app, tab);
        } else if c == b"lsp-rename" {
            code_rename_start(app, tab, MESSAGE);
        } else if c.starts_with(b"lsp-format-") {
            code_actions_format(app, tab, (c == b"lsp-format-buffer") as Gboolean, MESSAGE);
        } else if c == b"lsp-execute-code-action" {
            code_actions_show(app, tab, MESSAGE);
        } else if c.starts_with(b"lsp-find-") {
            code_goto_implementation(app, tab, (c == b"lsp-find-type-definition") as Gboolean, MESSAGE);
        }
    }
}

/// Run the Vim Ex command name (full name, without arguments) in tab
/// (NULL or an editor tab); FALSE when it is not one of them
pub fn editor_mx_run_ex(tab: *mut EditorTab, n: &[u8]) -> bool {
    if tab.is_null() {
        return false;
    }
    let app = tab_app(tab);
    // SAFETY: the tab and its application, alive during the call
    unsafe {
        match n {
            b"Symbols" => code_symbols_show(app, tab, MESSAGE),
            b"WSymbols" => code_workspace_symbols_show(app, tab, MESSAGE),
            b"TagbarToggle" => editor_tagbar_toggle(app, tab, MESSAGE),
            b"References" => {
                code_refs_find(app, tab, MESSAGE);
            }
            b"Problems" => code_problems_show(app, tab),
            b"Rename" => code_rename_start(app, tab, MESSAGE),
            b"Format" => code_actions_format(app, tab, TRUE, MESSAGE),
            b"CodeAction" => code_actions_show(app, tab, MESSAGE),
            b"Implementation" | b"TypeDefinition" => {
                code_goto_implementation(app, tab, (n[0] == b'T') as Gboolean, MESSAGE);
            }
            _ => return false,
        }
    }
    true
}
