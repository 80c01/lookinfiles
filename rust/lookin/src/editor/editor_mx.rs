//! The commands of code navigation and language servers typed by name
//! (src/editor/editor_mx.h): the Emacs M-x ones (imenu-list,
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
use crate::editor::editor_tagbar::editor_tagbar_toggle;
use crate::glib::{cstr, Gboolean, FALSE, TRUE};
use std::ffi::c_char;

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
///
/// # Safety
/// `cmd` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn editor_mx_is_code(cmd: *const c_char) -> Gboolean {
    cstr(cmd).is_some_and(|c| CODE_COMMANDS.contains(&c)) as Gboolean
}

/// Run it in tab (the minibuffer already closed)
///
/// # Safety
/// `tab` is NULL or an editor tab, `cmd` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn editor_mx_run_code(tab: *mut EditorTab, cmd: *const c_char) {
    let Some(c) = cstr(cmd).filter(|_| !tab.is_null()) else { return };
    let app = (*tab).app;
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

/// Run the Vim Ex command name (full name, without arguments); FALSE when
/// it is not one of them
///
/// # Safety
/// `tab` is NULL or an editor tab, `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn editor_mx_run_ex(tab: *mut EditorTab, name: *const c_char) -> Gboolean {
    let Some(n) = cstr(name).filter(|_| !tab.is_null()) else { return FALSE };
    let app = (*tab).app;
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
        _ => return FALSE,
    }
    TRUE
}
