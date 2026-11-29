/* The LSP messages of formatting and code actions (see lsp_actions.h) */
#include "code/lsp_actions.h"
#include "formats/json_view.h"

#include <string.h>

void lsp_code_action_free(LspCodeAction* action) {
    if (action == NULL) return;
    g_free(action->title);
    g_free(action->kind);
    g_free(action->disabled);
    lsp_workspace_edit_free(action->edit);
    g_free(action->command);
    g_free(action->arguments);
    g_free(action->json);
    g_free(action);
}

/* --- Parameters --- */

static void append_document(GString* s, const gchar* path) {
    gchar* uri = lsp_path_to_uri(path);
    g_string_append(s, "\"textDocument\":{\"uri\":");
    lsp_json_append_string(s, uri != NULL ? uri : "");
    g_string_append_c(s, '}');
    g_free(uri);
}

static void append_range(GString* s, gint sl, gint sc, gint el, gint ec) {
    g_string_append_printf(s, "\"range\":{\"start\":{\"line\":%d,\"character\":%d},"
                              "\"end\":{\"line\":%d,\"character\":%d}}",
                           MAX(sl, 0), MAX(sc, 0), MAX(el, 0), MAX(ec, 0));
}

static void append_options(GString* s, gint tab_size, gboolean insert_spaces) {
    g_string_append_printf(s, "\"options\":{\"tabSize\":%d,\"insertSpaces\":%s,\"trimTrailingWhitespace\":true,"
                              "\"insertFinalNewline\":true}",
                           tab_size > 0 ? tab_size : 4, insert_spaces ? "true" : "false");
}

gchar* lsp_params_formatting(const gchar* path, gint tab_size, gboolean insert_spaces) {
    GString* s = g_string_new("{");
    append_document(s, path);
    g_string_append_c(s, ',');
    append_options(s, tab_size, insert_spaces);
    g_string_append_c(s, '}');
    return g_string_free(s, FALSE);
}

gchar* lsp_params_range_formatting(const gchar* path, gint start_line, gint start_col, gint end_line, gint end_col,
                                   gint tab_size, gboolean insert_spaces) {
    GString* s = g_string_new("{");
    append_document(s, path);
    g_string_append_c(s, ',');
    append_range(s, start_line, start_col, end_line, end_col);
    g_string_append_c(s, ',');
    append_options(s, tab_size, insert_spaces);
    g_string_append_c(s, '}');
    return g_string_free(s, FALSE);
}

gchar* lsp_params_code_action(const gchar* path, gint start_line, gint start_col, gint end_line, gint end_col,
                              const GPtrArray* diagnostics) {
    GString* s = g_string_new("{");
    append_document(s, path);
    g_string_append_c(s, ',');
    append_range(s, start_line, start_col, end_line, end_col);
    g_string_append(s, ",\"context\":{\"diagnostics\":[");
    for (guint i = 0; diagnostics != NULL && i < diagnostics->len; i++) {
        const LspDiagnostic* d = g_ptr_array_index(diagnostics, i);
        if (i > 0) g_string_append_c(s, ',');
        g_string_append_c(s, '{');
        append_range(s, d->line, d->column, d->end_line, d->end_column);
        g_string_append_printf(s, ",\"severity\":%d,\"message\":", (gint)d->severity);
        lsp_json_append_string(s, d->message != NULL ? d->message : "");
        if (d->source != NULL) {
            g_string_append(s, ",\"source\":");
            lsp_json_append_string(s, d->source);
        }
        g_string_append_c(s, '}');
    }
    g_string_append(s, "]}}");
    return g_string_free(s, FALSE);
}

gchar* lsp_params_execute_command(const gchar* command, const gchar* arguments) {
    GString* s = g_string_new("{\"command\":");
    lsp_json_append_string(s, command != NULL ? command : "");
    if (arguments != NULL && arguments[0] == '[') {
        g_string_append(s, ",\"arguments\":");
        g_string_append(s, arguments);
    }
    g_string_append_c(s, '}');
    return g_string_free(s, FALSE);
}

/* --- Results --- */

static gboolean is_type(const JsonValue* v, JsonValueType type) {
    return v != NULL && json_value_get_type(v) == type;
}

static gchar* dup_string(const JsonValue* obj, const gchar* key) {
    const JsonValue* v = obj != NULL ? json_value_get(obj, key) : NULL;
    return is_type(v, JSON_VALUE_STRING) ? json_value_dup_string(v) : NULL;
}

static gboolean is_true(const JsonValue* v) {
    if (!is_type(v, JSON_VALUE_KEYWORD)) return FALSE;
    gchar* s = json_value_dup_string(v);
    gboolean yes = g_strcmp0(s, "true") == 0;
    g_free(s);
    return yes;
}

static gboolean read_position(const JsonValue* pos, gint* line, gint* col) {
    const JsonValue* l = pos != NULL ? json_value_get(pos, "line") : NULL;
    const JsonValue* c = pos != NULL ? json_value_get(pos, "character") : NULL;
    if (!is_type(l, JSON_VALUE_NUMBER) || !is_type(c, JSON_VALUE_NUMBER)) return FALSE;
    *line = (gint)json_value_get_number(l);
    *col = (gint)json_value_get_number(c);
    return TRUE;
}

GPtrArray* lsp_parse_text_edits(const JsonValue* result) {
    if (!is_type(result, JSON_VALUE_ARRAY)) return NULL;
    GPtrArray* out = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_text_edit_free);
    for (guint i = 0; i < json_value_get_length(result); i++) {
        const JsonValue* item = json_value_get_item(result, i);
        const JsonValue* range = is_type(item, JSON_VALUE_OBJECT) ? json_value_get(item, "range") : NULL;
        LspTextEdit te = { 0 };
        if (range == NULL || !read_position(json_value_get(range, "start"), &te.start_line, &te.start_col) ||
            !read_position(json_value_get(range, "end"), &te.end_line, &te.end_col)) {
            continue;
        }
        LspTextEdit* e = g_new0(LspTextEdit, 1);
        *e = te;
        e->new_text = dup_string(item, "newText");
        if (e->new_text == NULL) e->new_text = g_strdup("");
        g_ptr_array_add(out, e);
    }
    return out;
}

/* A Command ({title, command, arguments}) into action */
static void read_command(LspCodeAction* action, const JsonValue* cmd) {
    gchar* name = dup_string(cmd, "command");
    if (name == NULL) return;
    g_free(action->command);
    action->command = name;
    const JsonValue* args = json_value_get(cmd, "arguments");
    g_free(action->arguments);
    action->arguments = is_type(args, JSON_VALUE_ARRAY) ? json_value_to_json(args) : NULL;
}

LspCodeAction* lsp_parse_code_action(const JsonValue* item) {
    if (!is_type(item, JSON_VALUE_OBJECT)) return NULL;
    gchar* title = dup_string(item, "title");
    if (title == NULL) return NULL;
    LspCodeAction* a = g_new0(LspCodeAction, 1);
    a->title = title;
    a->json = json_value_to_json(item);
    const JsonValue* command = json_value_get(item, "command");
    if (is_type(command, JSON_VALUE_STRING)) { /* a bare Command */
        read_command(a, item);
        return a;
    }
    a->kind = dup_string(item, "kind");
    a->preferred = is_true(json_value_get(item, "isPreferred"));
    const JsonValue* disabled = json_value_get(item, "disabled");
    if (is_type(disabled, JSON_VALUE_OBJECT)) {
        a->disabled = dup_string(disabled, "reason");
        if (a->disabled == NULL) a->disabled = g_strdup("");
    }
    a->edit = lsp_parse_workspace_edit(json_value_get(item, "edit"));
    if (is_type(command, JSON_VALUE_OBJECT)) read_command(a, command);
    return a;
}

/* The group of an action in the list: preferred, quick fix, other, disabled */
static gint rank(const LspCodeAction* a) {
    if (a->disabled != NULL) return 3;
    if (a->preferred) return 0;
    if (a->kind != NULL && (strcmp(a->kind, "quickfix") == 0 || g_str_has_prefix(a->kind, "quickfix."))) return 1;
    return 2;
}

GPtrArray* lsp_parse_code_actions(const JsonValue* result) {
    if (!is_type(result, JSON_VALUE_ARRAY)) return NULL;
    GPtrArray* groups[4];
    for (gint g = 0; g < 4; g++) groups[g] = g_ptr_array_new();
    for (guint i = 0; i < json_value_get_length(result); i++) {
        LspCodeAction* a = lsp_parse_code_action(json_value_get_item(result, i));
        if (a != NULL) g_ptr_array_add(groups[rank(a)], a);
    }
    GPtrArray* out = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_code_action_free);
    for (gint g = 0; g < 4; g++) {
        for (guint i = 0; i < groups[g]->len; i++) g_ptr_array_add(out, g_ptr_array_index(groups[g], i));
        g_ptr_array_free(groups[g], TRUE);
    }
    if (out->len == 0) {
        g_ptr_array_unref(out);
        return NULL;
    }
    return out;
}

LspWorkspaceEdit* lsp_parse_apply_edit(const JsonValue* params) {
    return is_type(params, JSON_VALUE_OBJECT) ? lsp_parse_workspace_edit(json_value_get(params, "edit")) : NULL;
}
