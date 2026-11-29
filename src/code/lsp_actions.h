#ifndef LSP_ACTIONS_H
#define LSP_ACTIONS_H

/* The LSP messages of formatting and code actions (docs/code-nav.md):
 * textDocument/formatting, rangeFormatting, codeAction, codeAction/resolve,
 * workspace/executeCommand and the workspace/applyEdit the server sends
 * back. Positions in the server's encoding. Pure GLib (layer 1),
 * unit-tested. */
#include <glib.h>

#include "code/lsp_protocol.h"

/* One code action of a codeAction answer (a CodeAction or a bare Command) */
typedef struct {
    gchar* title;
    gchar* kind;            /* "quickfix", "refactor.extract"..., or NULL */
    gboolean preferred;     /* isPreferred: the fix to apply first */
    gchar* disabled;        /* why it cannot be applied, or NULL */
    LspWorkspaceEdit* edit; /* its edit, or NULL (a command, or to resolve) */
    gchar* command;         /* command to execute after the edit, or NULL */
    gchar* arguments;       /* its arguments (a JSON array), or NULL */
    gchar* json;            /* the action as received, for codeAction/resolve */
} LspCodeAction;

void lsp_code_action_free(LspCodeAction* action);

/* Format the whole document, or a range of it (tab_size, insert_spaces:
 * the editor's indentation) */
gchar* lsp_params_formatting(const gchar* path, gint tab_size, gboolean insert_spaces);
gchar* lsp_params_range_formatting(const gchar* path, gint start_line, gint start_col, gint end_line, gint end_col,
                                   gint tab_size, gboolean insert_spaces);

/* The actions of a range, with the diagnostics it covers (LspDiagnostic*,
 * server columns; may be NULL) */
gchar* lsp_params_code_action(const gchar* path, gint start_line, gint start_col, gint end_line, gint end_col,
                              const GPtrArray* diagnostics);

/* workspace/executeCommand of command with arguments (a JSON array, or
 * NULL) */
gchar* lsp_params_execute_command(const gchar* command, const gchar* arguments);

/* The TextEdit[] of a formatting answer (LspTextEdit*), NULL when null */
GPtrArray* lsp_parse_text_edits(const JsonValue* result);

/* The actions of a codeAction answer (LspCodeAction*): the preferred ones
 * first, then the quick fixes, then the others, the disabled ones last,
 * each group in the server's order. NULL when null or empty. */
GPtrArray* lsp_parse_code_actions(const JsonValue* result);

/* One action: a codeAction/resolve answer. NULL when invalid. */
LspCodeAction* lsp_parse_code_action(const JsonValue* action);

/* The edit of a workspace/applyEdit request (its params), NULL when none */
LspWorkspaceEdit* lsp_parse_apply_edit(const JsonValue* params);

#endif /* LSP_ACTIONS_H */
