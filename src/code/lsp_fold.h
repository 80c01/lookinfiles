#ifndef LSP_FOLD_H
#define LSP_FOLD_H

/* textDocument/foldingRange (docs/code-nav.md, "Folding"): the client
 * capability asks for whole lines (lineFoldingOnly), so a range shows its
 * startLine and hides the lines after it up to its endLine. Pure GLib,
 * unit-tested. */
#include <glib.h>

#include "code/fold_ranges.h"
#include "formats/json_view.h"

/* The params of the request (caller frees) */
gchar* lsp_fold_params(const gchar* path);
/* FoldingRange[] (null: none) as FoldRange, normalized for n_lines (< 0:
 * not clamped); NULL when result is not an array */
GArray* lsp_fold_parse(const JsonValue* result, gint n_lines);

#endif /* LSP_FOLD_H */
