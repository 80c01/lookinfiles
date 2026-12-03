/* textDocument/documentHighlight (see lsp_highlight.h) */
#include "code/lsp_highlight.h"

/* A whole number >= 0 member of v, or -1 */
static gint number(const JsonValue* v, const gchar* key) {
    const JsonValue* m = v != NULL ? json_value_get(v, key) : NULL;
    if (m == NULL || json_value_get_type(m) != JSON_VALUE_NUMBER) return -1;
    gdouble d = json_value_get_number(m);
    return d >= 0 && d < G_MAXINT ? (gint)d : -1;
}

GArray* lsp_highlight_parse(const JsonValue* result) {
    if (result == NULL) return NULL;
    if (json_value_get_type(result) == JSON_VALUE_KEYWORD) {
        return g_array_new(FALSE, FALSE, sizeof(LspHighlight)); /* null: none */
    }
    if (json_value_get_type(result) != JSON_VALUE_ARRAY) return NULL;
    GArray* out = g_array_new(FALSE, FALSE, sizeof(LspHighlight));
    guint n = json_value_get_length(result);
    for (guint i = 0; i < n; i++) {
        const JsonValue* item = json_value_get_item(result, i);
        const JsonValue* range = item != NULL ? json_value_get(item, "range") : NULL;
        const JsonValue* start = range != NULL ? json_value_get(range, "start") : NULL;
        const JsonValue* end = range != NULL ? json_value_get(range, "end") : NULL;
        LspHighlight h = {number(start, "line"), number(start, "character"), number(end, "line"),
                          number(end, "character"), LSP_HIGHLIGHT_TEXT};
        if (h.line < 0 || h.column < 0 || h.end_line < 0 || h.end_column < 0) continue;
        if (h.end_line < h.line || (h.end_line == h.line && h.end_column <= h.column)) continue;
        gint kind = number(item, "kind");
        if (kind == LSP_HIGHLIGHT_READ || kind == LSP_HIGHLIGHT_WRITE) h.kind = (LspHighlightKind)kind;
        g_array_append_val(out, h);
    }
    return out;
}
