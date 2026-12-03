/* textDocument/selectionRange (see lsp_selection.h) */
#include "code/lsp_selection.h"
#include "code/lsp_protocol.h"

#include <string.h>

#define SELECTION_DEPTH_MAX 200

gchar* lsp_selection_params(const gchar* path, gint line, gint column) {
    gchar* doc = lsp_params_document(path); /* {"textDocument":{...}} */
    gsize n = strlen(doc);
    if (n == 0 || doc[n - 1] != '}') return doc;
    doc[n - 1] = '\0';
    gchar* out = g_strdup_printf("%s,\"positions\":[{\"line\":%d,\"character\":%d}]}", doc, MAX(line, 0), MAX(column, 0));
    g_free(doc);
    return out;
}

static gint number(const JsonValue* v, const gchar* key) {
    const JsonValue* m = v != NULL ? json_value_get(v, key) : NULL;
    if (m == NULL || json_value_get_type(m) != JSON_VALUE_NUMBER) return -1;
    gdouble d = json_value_get_number(m);
    return d >= 0 && d < G_MAXINT ? (gint)d : -1;
}

GArray* lsp_selection_parse(const JsonValue* result) {
    if (result == NULL || json_value_get_type(result) != JSON_VALUE_ARRAY || json_value_get_length(result) == 0) {
        return NULL;
    }
    GArray* out = g_array_new(FALSE, FALSE, sizeof(LspSelection));
    const JsonValue* sel = json_value_get_item(result, 0);
    for (gint depth = 0; sel != NULL && json_value_get_type(sel) == JSON_VALUE_OBJECT && depth < SELECTION_DEPTH_MAX;
         depth++) {
        const JsonValue* range = json_value_get(sel, "range");
        const JsonValue* start = range != NULL ? json_value_get(range, "start") : NULL;
        const JsonValue* end = range != NULL ? json_value_get(range, "end") : NULL;
        LspSelection s = {number(start, "line"), number(start, "character"), number(end, "line"),
                          number(end, "character")};
        if (s.line >= 0 && s.column >= 0 && s.end_line >= 0 && s.end_column >= 0) g_array_append_val(out, s);
        sel = json_value_get(sel, "parent");
    }
    if (out->len == 0) {
        g_array_unref(out);
        return NULL;
    }
    return out;
}
