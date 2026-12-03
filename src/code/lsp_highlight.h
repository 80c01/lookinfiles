#ifndef LSP_HIGHLIGHT_H
#define LSP_HIGHLIGHT_H

/* textDocument/documentHighlight (docs/code-nav.md, "Occurrences"): the
 * places of the symbol at the cursor in its file, as the server sees them
 * (a local i is not another function's i). Pure GLib, unit-tested. */
#include <glib.h>

#include "formats/json_view.h"

typedef enum {
    LSP_HIGHLIGHT_TEXT = 1,
    LSP_HIGHLIGHT_READ = 2,
    LSP_HIGHLIGHT_WRITE = 3
} LspHighlightKind;

typedef struct {
    gint line, column;         /* start, columns in the server's unit */
    gint end_line, end_column; /* end (excluded) */
    LspHighlightKind kind;
} LspHighlight;

/* DocumentHighlight[] (null: none) as LspHighlight, ranges that are not
 * well formed left out; NULL when result is neither an array nor null */
GArray* lsp_highlight_parse(const JsonValue* result);

#endif /* LSP_HIGHLIGHT_H */
