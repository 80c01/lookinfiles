#ifndef LSP_SELECTION_H
#define LSP_SELECTION_H

/* textDocument/selectionRange (docs/code-nav.md, "Expanding the
 * selection"): the ranges around one position, smallest first. Pure GLib,
 * unit-tested. */
#include <glib.h>

#include "formats/json_view.h"

typedef struct {
    gint line, column;         /* start, columns in the server's unit */
    gint end_line, end_column; /* end (excluded) */
} LspSelection;

/* The params for one position (caller frees) */
gchar* lsp_selection_params(const gchar* path, gint line, gint column);
/* The first SelectionRange of result and its parents, smallest first, as
 * LspSelection; NULL when result has none */
GArray* lsp_selection_parse(const JsonValue* result);

#endif /* LSP_SELECTION_H */
