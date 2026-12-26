//! The commands of code navigation and language servers typed by name
//! (editor/editor_mx.rs): the Emacs M-x ones (imenu-list,
//! flymake-show-buffer-diagnostics, lsp-rename, lsp-format-buffer / -region,
//! lsp-execute-code-action, lsp-find-implementation,
//! lsp-find-type-definition) and the Vim Ex ones (:Symbols, :WSymbols,
//! :TagbarToggle, :References, :Problems, :Rename, :Format, :CodeAction,
//! :Implementation, :TypeDefinition).
#![forbid(unsafe_code)]

use crate::code::code_actions::{code_actions_format, code_actions_show};
use crate::code::code_goto::code_goto_implementation;
use crate::code::code_nav::CodeNavMessageFunc;
use crate::code::code_problems::code_problems_show;
use crate::code::code_refs_find::code_refs_find;
use crate::code::code_rename::code_rename_start;
use crate::code::code_symbols::code_symbols_show;
use crate::code::code_workspace_symbols::code_workspace_symbols_show;
use crate::core::app_types::EditorTab;
use crate::editor::editor_tagbar::editor_tagbar_toggle;
use std::rc::Rc;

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

const MESSAGE: CodeNavMessageFunc = Some(EditorTab::mode_message);

/// Whether cmd (lower case, trimmed) is one of them
pub fn editor_mx_is_code(cmd: &[u8]) -> bool {
    CODE_COMMANDS.contains(&cmd)
}

impl EditorTab {
    /// Run it in tab (NULL or an editor tab; the minibuffer already closed)
    pub fn mx_run_code(self: &Rc<Self>, c: &[u8]) {
        let Some(app) = self.app() else { return };
        if c.starts_with(b"imenu-list") {
            editor_tagbar_toggle(app, self, MESSAGE); // the tagbar
        } else if c.starts_with(b"flymake-") {
            code_problems_show(app, self);
        } else if c == b"lsp-rename" {
            code_rename_start(app, self, MESSAGE);
        } else if c.starts_with(b"lsp-format-") {
            code_actions_format(app, self, c == b"lsp-format-buffer", MESSAGE);
        } else if c == b"lsp-execute-code-action" {
            code_actions_show(app, self, MESSAGE);
        } else if c.starts_with(b"lsp-find-") {
            code_goto_implementation(app, self, c == b"lsp-find-type-definition", MESSAGE);
        }
    }

    /// Run the Vim Ex command name (full name, without arguments) in tab
    /// (NULL or an editor tab); false when it is not one of them
    pub fn mx_run_ex(self: &Rc<Self>, n: &[u8]) -> bool {
        let Some(app) = self.app() else { return false };
        match n {
            b"Symbols" => code_symbols_show(app, self, MESSAGE),
            b"WSymbols" => code_workspace_symbols_show(app, Some(self), MESSAGE),
            b"TagbarToggle" => editor_tagbar_toggle(app, self, MESSAGE),
            b"References" => {
                code_refs_find(app, self, MESSAGE);
            }
            b"Problems" => code_problems_show(app, self),
            b"Rename" => code_rename_start(app, self, MESSAGE),
            b"Format" => code_actions_format(app, self, true, MESSAGE),
            b"CodeAction" => code_actions_show(app, self, MESSAGE),
            b"Implementation" | b"TypeDefinition" => {
                code_goto_implementation(app, self, n[0] == b'T', MESSAGE);
            }
            _ => return false,
        }
        true
    }
}
