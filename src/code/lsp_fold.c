/* textDocument/foldingRange (see lsp_fold.h) */
#include "code/lsp_fold.h"
#include "code/lsp_protocol.h"

gchar* lsp_fold_params(const gchar* path) {
    return lsp_params_document(path);
}

/* A whole-number member, or -1 */
static gint line_member(const JsonValue* v, const gchar* key) {
    const JsonValue* m = json_value_get(v, key);
    if (m == NULL || json_value_get_type(m) != JSON_VALUE_NUMBER) return -1;
    gdouble d = json_value_get_number(m);
    return d >= 0 && d < G_MAXINT ? (gint)d : -1;
}

GArray* lsp_fold_parse(const JsonValue* result, gint n_lines) {
    if (result == NULL || json_value_get_type(result) != JSON_VALUE_ARRAY) {
        if (result != NULL && json_value_get_type(result) == JSON_VALUE_KEYWORD) {
            return g_array_new(FALSE, FALSE, sizeof(FoldRange)); /* null: no ranges */
        }
        return NULL;
    }
    GArray* out = g_array_new(FALSE, FALSE, sizeof(FoldRange));
    guint n = json_value_get_length(result);
    for (guint i = 0; i < n; i++) {
        const JsonValue* item = json_value_get_item(result, i);
        FoldRange r = {line_member(item, "startLine"), line_member(item, "endLine"), FOLD_KIND_REGION};
        if (r.start < 0 || r.end < 0) continue;
        const JsonValue* kind = json_value_get(item, "kind");
        gchar* k = kind != NULL ? json_value_dup_string(kind) : NULL;
        if (g_strcmp0(k, "comment") == 0) r.kind = FOLD_KIND_COMMENT;
        else if (g_strcmp0(k, "imports") == 0) r.kind = FOLD_KIND_IMPORTS;
        g_free(k);
        g_array_append_val(out, r);
    }
    fold_ranges_normalize(out, n_lines);
    return out;
}
