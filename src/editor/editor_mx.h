#ifndef EDITOR_MX_H
#define EDITOR_MX_H

/* The Emacs M-x commands of code navigation and language servers
 * (imenu-list, flymake-show-buffer-diagnostics, lsp-rename,
 * lsp-format-buffer / -region, lsp-execute-code-action,
 * lsp-find-implementation, lsp-find-type-definition): the modules they
 * run, named as in Emacs. */
#include "core/app_types.h"

/* Whether cmd (lower case, trimmed) is one of them */
gboolean editor_mx_is_code(const gchar* cmd);
/* Run it in tab (the minibuffer already closed) */
void editor_mx_run_code(EditorTab* tab, const gchar* cmd);

#endif /* EDITOR_MX_H */
