/* The Debug Adapter Protocol (see dap_protocol.h) */
#include "debug/dap_protocol.h"
#include "code/lsp_protocol.h"

#include <string.h>

/* --- Outgoing --- */

gchar* dap_request(gint64 seq, const gchar* command, const gchar* arguments) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "{\"seq\":%" G_GINT64_FORMAT ",\"type\":\"request\",\"command\":", seq);
    lsp_json_append_string(s, command != NULL ? command : "");
    if (arguments != NULL) {
        g_string_append(s, ",\"arguments\":");
        g_string_append(s, arguments);
    }
    g_string_append_c(s, '}');
    return g_string_free(s, FALSE);
}

gchar* dap_response_error(gint64 seq, gint64 request_seq, const gchar* command, const gchar* message) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s,
                           "{\"seq\":%" G_GINT64_FORMAT ",\"type\":\"response\",\"request_seq\":%" G_GINT64_FORMAT
                           ",\"success\":false,\"command\":",
                           seq, request_seq);
    lsp_json_append_string(s, command != NULL ? command : "");
    g_string_append(s, ",\"message\":");
    lsp_json_append_string(s, message != NULL ? message : "");
    g_string_append_c(s, '}');
    return g_string_free(s, FALSE);
}

gchar* dap_args_initialize(const gchar* adapter_id) {
    GString* s = g_string_new("{\"clientID\":\"lookinfiles\",\"clientName\":\"LookinFiles\",\"adapterID\":");
    lsp_json_append_string(s, adapter_id != NULL ? adapter_id : "");
    g_string_append(s, ",\"locale\":\"en\",\"linesStartAt1\":true,\"columnsStartAt1\":true,\"pathFormat\":\"path\","
                       "\"supportsVariableType\":true,\"supportsVariablePaging\":false,"
                       "\"supportsRunInTerminalRequest\":false,\"supportsProgressReporting\":false}");
    return g_string_free(s, FALSE);
}

gchar* dap_args_set_breakpoints(const gchar* path, const gint* lines, const gchar* const* conditions, guint n) {
    GString* s = g_string_new("{\"source\":{\"path\":");
    lsp_json_append_string(s, path != NULL ? path : "");
    gchar* name = path != NULL ? g_path_get_basename(path) : g_strdup("");
    g_string_append(s, ",\"name\":");
    lsp_json_append_string(s, name);
    g_free(name);
    g_string_append(s, "},\"breakpoints\":[");
    for (guint i = 0; i < n; i++) {
        if (i > 0) g_string_append_c(s, ',');
        g_string_append_printf(s, "{\"line\":%d", lines[i]);
        if (conditions != NULL && conditions[i] != NULL && conditions[i][0] != '\0') {
            g_string_append(s, ",\"condition\":");
            lsp_json_append_string(s, conditions[i]);
        }
        g_string_append_c(s, '}');
    }
    g_string_append(s, "],\"sourceModified\":false}");
    return g_string_free(s, FALSE);
}

gchar* dap_args_thread(gint64 thread_id) {
    return g_strdup_printf("{\"threadId\":%" G_GINT64_FORMAT "}", thread_id);
}

gchar* dap_args_stack_trace(gint64 thread_id, gint levels) {
    return g_strdup_printf("{\"threadId\":%" G_GINT64_FORMAT ",\"startFrame\":0,\"levels\":%d}", thread_id,
                           levels > 0 ? levels : 64);
}

gchar* dap_args_scopes(gint64 frame_id) {
    return g_strdup_printf("{\"frameId\":%" G_GINT64_FORMAT "}", frame_id);
}

gchar* dap_args_variables(gint64 reference) {
    return g_strdup_printf("{\"variablesReference\":%" G_GINT64_FORMAT "}", reference);
}

gchar* dap_args_evaluate(const gchar* expression, gint64 frame_id, const gchar* context) {
    GString* s = g_string_new("{\"expression\":");
    lsp_json_append_string(s, expression != NULL ? expression : "");
    if (frame_id >= 0) g_string_append_printf(s, ",\"frameId\":%" G_GINT64_FORMAT, frame_id);
    g_string_append(s, ",\"context\":");
    lsp_json_append_string(s, context != NULL ? context : "repl");
    g_string_append_c(s, '}');
    return g_string_free(s, FALSE);
}

gchar* dap_args_disconnect(gboolean terminate) {
    return g_strdup_printf("{\"restart\":false,\"terminateDebuggee\":%s}", terminate ? "true" : "false");
}

/* --- Incoming --- */

static gboolean is_type(const JsonValue* v, JsonValueType type) {
    return v != NULL && json_value_get_type(v) == type;
}

static gchar* dup_string(const JsonValue* obj, const gchar* key) {
    const JsonValue* v = obj != NULL ? json_value_get(obj, key) : NULL;
    if (is_type(v, JSON_VALUE_STRING)) return json_value_dup_string(v);
    return NULL;
}

/* A string, or the raw text of a number or keyword (a value printed by
 * some adapters as a number) */
static gchar* dup_text(const JsonValue* obj, const gchar* key) {
    const JsonValue* v = obj != NULL ? json_value_get(obj, key) : NULL;
    if (v == NULL || is_type(v, JSON_VALUE_OBJECT) || is_type(v, JSON_VALUE_ARRAY)) return NULL;
    return json_value_dup_string(v);
}

static gint64 get_int(const JsonValue* obj, const gchar* key, gint64 fallback) {
    const JsonValue* v = obj != NULL ? json_value_get(obj, key) : NULL;
    return is_type(v, JSON_VALUE_NUMBER) ? (gint64)json_value_get_number(v) : fallback;
}

static gboolean get_bool(const JsonValue* obj, const gchar* key) {
    const JsonValue* v = obj != NULL ? json_value_get(obj, key) : NULL;
    if (!is_type(v, JSON_VALUE_KEYWORD)) return FALSE;
    gchar* s = json_value_dup_string(v);
    gboolean yes = g_strcmp0(s, "true") == 0;
    g_free(s);
    return yes;
}

DapMessage* dap_message_parse(gchar* body, gsize len) {
    if (body == NULL) return NULL;
    JsonValue* root = json_value_parse(body, len, NULL);
    if (root == NULL || !is_type(root, JSON_VALUE_OBJECT)) {
        if (root != NULL) json_value_free(root);
        g_free(body);
        return NULL;
    }
    gchar* type = dup_string(root, "type");
    DapMessage* m = g_new0(DapMessage, 1);
    m->text = body;
    m->root = root;
    m->seq = get_int(root, "seq", 0);
    if (g_strcmp0(type, "response") == 0) {
        m->type = DAP_MSG_RESPONSE;
        m->request_seq = get_int(root, "request_seq", -1);
        m->success = get_bool(root, "success");
        m->command = dup_string(root, "command");
        m->message = dup_string(root, "message");
        const JsonValue* err = json_value_get(json_value_get(root, "body"), "error");
        if (!m->success && err != NULL) { /* a richer message: body.error.format */
            gchar* format = dup_string(err, "format");
            if (format != NULL) {
                g_free(m->message);
                m->message = format;
            }
        }
        m->body = json_value_get(root, "body");
    } else if (g_strcmp0(type, "event") == 0) {
        m->type = DAP_MSG_EVENT;
        m->event = dup_string(root, "event");
        m->body = json_value_get(root, "body");
    } else if (g_strcmp0(type, "request") == 0) {
        m->type = DAP_MSG_REQUEST;
        m->command = dup_string(root, "command");
        m->arguments = json_value_get(root, "arguments");
    } else {
        g_free(type);
        dap_message_free(m);
        return NULL;
    }
    g_free(type);
    return m;
}

void dap_message_free(DapMessage* msg) {
    if (msg == NULL) return;
    if (msg->root != NULL) json_value_free(msg->root);
    g_free(msg->text);
    g_free(msg->command);
    g_free(msg->event);
    g_free(msg->message);
    g_free(msg);
}

void dap_parse_capabilities(const JsonValue* body, DapCapabilities* out) {
    out->configuration_done = get_bool(body, "supportsConfigurationDoneRequest");
    out->conditional_breakpoints = get_bool(body, "supportsConditionalBreakpoints");
    out->terminate = get_bool(body, "supportsTerminateRequest");
    out->evaluate_for_hovers = get_bool(body, "supportsEvaluateForHovers");
}

void dap_thread_free(DapThread* t) {
    if (t == NULL) return;
    g_free(t->name);
    g_free(t);
}

void dap_frame_free(DapFrame* f) {
    if (f == NULL) return;
    g_free(f->name);
    g_free(f->path);
    g_free(f);
}

void dap_scope_free(DapScope* s) {
    if (s == NULL) return;
    g_free(s->name);
    g_free(s);
}

void dap_variable_free(DapVariable* v) {
    if (v == NULL) return;
    g_free(v->name);
    g_free(v->value);
    g_free(v->type);
    g_free(v);
}

void dap_stopped_clear(DapStopped* s) {
    g_clear_pointer(&s->reason, g_free);
    g_clear_pointer(&s->text, g_free);
}

/* The items of body.key, an array (NULL when none) */
static const JsonValue* list_of(const JsonValue* body, const gchar* key) {
    const JsonValue* v = body != NULL ? json_value_get(body, key) : NULL;
    return is_type(v, JSON_VALUE_ARRAY) ? v : NULL;
}

GPtrArray* dap_parse_threads(const JsonValue* body) {
    const JsonValue* list = list_of(body, "threads");
    if (list == NULL) return NULL;
    GPtrArray* out = g_ptr_array_new_with_free_func((GDestroyNotify)dap_thread_free);
    for (guint i = 0; i < json_value_get_length(list); i++) {
        const JsonValue* t = json_value_get_item(list, i);
        DapThread* th = g_new0(DapThread, 1);
        th->id = get_int(t, "id", 0);
        th->name = dup_text(t, "name");
        if (th->name == NULL) th->name = g_strdup_printf("%" G_GINT64_FORMAT, th->id);
        g_ptr_array_add(out, th);
    }
    return out;
}

GPtrArray* dap_parse_stack(const JsonValue* body) {
    const JsonValue* list = list_of(body, "stackFrames");
    if (list == NULL) return NULL;
    GPtrArray* out = g_ptr_array_new_with_free_func((GDestroyNotify)dap_frame_free);
    for (guint i = 0; i < json_value_get_length(list); i++) {
        const JsonValue* f = json_value_get_item(list, i);
        DapFrame* fr = g_new0(DapFrame, 1);
        fr->id = get_int(f, "id", 0);
        fr->name = dup_text(f, "name");
        if (fr->name == NULL) fr->name = g_strdup("?");
        const JsonValue* src = json_value_get(f, "source");
        fr->path = dup_string(src, "path");
        fr->line = (gint)get_int(f, "line", 0);
        fr->column = (gint)get_int(f, "column", 0);
        g_ptr_array_add(out, fr);
    }
    return out;
}

GPtrArray* dap_parse_scopes(const JsonValue* body) {
    const JsonValue* list = list_of(body, "scopes");
    if (list == NULL) return NULL;
    GPtrArray* out = g_ptr_array_new_with_free_func((GDestroyNotify)dap_scope_free);
    for (guint i = 0; i < json_value_get_length(list); i++) {
        const JsonValue* sc = json_value_get_item(list, i);
        DapScope* s = g_new0(DapScope, 1);
        s->name = dup_text(sc, "name");
        if (s->name == NULL) s->name = g_strdup("?");
        s->reference = get_int(sc, "variablesReference", 0);
        s->expensive = get_bool(sc, "expensive");
        g_ptr_array_add(out, s);
    }
    return out;
}

GPtrArray* dap_parse_variables(const JsonValue* body) {
    const JsonValue* list = list_of(body, "variables");
    if (list == NULL) return NULL;
    GPtrArray* out = g_ptr_array_new_with_free_func((GDestroyNotify)dap_variable_free);
    for (guint i = 0; i < json_value_get_length(list); i++) {
        const JsonValue* va = json_value_get_item(list, i);
        DapVariable* v = g_new0(DapVariable, 1);
        v->name = dup_text(va, "name");
        if (v->name == NULL) v->name = g_strdup("?");
        v->value = dup_text(va, "value");
        if (v->value == NULL) v->value = g_strdup("");
        v->type = dup_text(va, "type");
        v->reference = get_int(va, "variablesReference", 0);
        g_ptr_array_add(out, v);
    }
    return out;
}

GArray* dap_parse_breakpoints(const JsonValue* body, GArray** lines) {
    const JsonValue* list = list_of(body, "breakpoints");
    if (lines != NULL) *lines = g_array_new(FALSE, TRUE, sizeof(gint));
    GArray* out = g_array_new(FALSE, TRUE, sizeof(gboolean));
    for (guint i = 0; list != NULL && i < json_value_get_length(list); i++) {
        const JsonValue* b = json_value_get_item(list, i);
        gboolean verified = get_bool(b, "verified");
        g_array_append_val(out, verified);
        if (lines != NULL) {
            gint line = (gint)get_int(b, "line", 0);
            g_array_append_val(*lines, line);
        }
    }
    return out;
}

gchar* dap_parse_evaluate(const JsonValue* body, gint64* reference) {
    if (reference != NULL) *reference = get_int(body, "variablesReference", 0);
    return dup_text(body, "result");
}

gboolean dap_parse_stopped(const JsonValue* body, DapStopped* out) {
    memset(out, 0, sizeof *out);
    if (!is_type(body, JSON_VALUE_OBJECT)) return FALSE;
    out->reason = dup_string(body, "reason");
    if (out->reason == NULL) out->reason = g_strdup("pause");
    out->text = dup_string(body, "text");
    if (out->text == NULL) out->text = dup_string(body, "description");
    out->thread_id = get_int(body, "threadId", 0);
    out->all_threads = get_bool(body, "allThreadsStopped");
    return TRUE;
}

gchar* dap_parse_output(const JsonValue* body, gchar** category) {
    if (category != NULL) *category = dup_string(body, "category");
    return dup_string(body, "output");
}

gint dap_parse_exited(const JsonValue* body) {
    return (gint)get_int(body, "exitCode", -1);
}

gboolean dap_parse_breakpoint_event(const JsonValue* body, gboolean* verified, gint* line, gchar** path) {
    const JsonValue* bp = body != NULL ? json_value_get(body, "breakpoint") : NULL;
    if (!is_type(bp, JSON_VALUE_OBJECT)) return FALSE;
    *verified = get_bool(bp, "verified");
    *line = (gint)get_int(bp, "line", 0);
    *path = dup_string(json_value_get(bp, "source"), "path");
    return TRUE;
}
