#ifndef EDITOR_MX_H
#define EDITOR_MX_H

/* The commands of code navigation and language servers typed by name: the
 * Emacs M-x ones (imenu-list, flymake-show-buffer-diagnostics, lsp-rename,
 * lsp-format-buffer / -region, lsp-execute-code-action,
 * lsp-find-implementation, lsp-find-type-definition) and the Vim Ex ones
 * (:Symbols, :WSymbols, :TagbarToggle, :References, :Problems, :Rename,
 * :Format, :CodeAction, :Implementation, :TypeDefinition). */
#include "core/app_types.h"

/* Whether cmd (lower case, trimmed) is one of them */
gboolean editor_mx_is_code(const gchar* cmd);
/* Run it in tab (the minibuffer already closed) */
void editor_mx_run_code(EditorTab* tab, const gchar* cmd);
/* Run the Vim Ex command name (full name, without arguments); FALSE when it
 * is not one of them */
gboolean editor_mx_run_ex(EditorTab* tab, const gchar* name);

#endif /* EDITOR_MX_H */
