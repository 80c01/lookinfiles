/* Differential test: old C dap_protocol (c_*) vs the Rust port */
#include "debug/dap_protocol.h"

#include <stdio.h>
#include <string.h>

gchar* c_dap_request(gint64 seq, const gchar* command, const gchar* arguments);
gchar* c_dap_response_error(gint64 seq, gint64 request_seq, const gchar* command, const gchar* message);
gchar* c_dap_args_initialize(const gchar* adapter_id);
gchar* c_dap_args_set_breakpoints(const gchar* path, const gint* lines, const gchar* const* conditions, guint n);
gchar* c_dap_args_thread(gint64 thread_id);
gchar* c_dap_args_stack_trace(gint64 thread_id, gint levels);
gchar* c_dap_args_scopes(gint64 frame_id);
gchar* c_dap_args_variables(gint64 reference);
gchar* c_dap_args_evaluate(const gchar* expression, gint64 frame_id, const gchar* context);
gchar* c_dap_args_disconnect(gboolean terminate);
DapMessage* c_dap_message_parse(gchar* body, gsize len);
void c_dap_message_free(DapMessage* msg);
void c_dap_parse_capabilities(const JsonValue* body, DapCapabilities* out);
void c_dap_thread_free(DapThread* t);
void c_dap_frame_free(DapFrame* f);
void c_dap_scope_free(DapScope* s);
void c_dap_variable_free(DapVariable* v);
void c_dap_stopped_clear(DapStopped* s);
GPtrArray* c_dap_parse_threads(const JsonValue* body);
GPtrArray* c_dap_parse_stack(const JsonValue* body);
GPtrArray* c_dap_parse_scopes(const JsonValue* body);
GPtrArray* c_dap_parse_variables(const JsonValue* body);
GArray* c_dap_parse_breakpoints(const JsonValue* body, GArray** lines);
gchar* c_dap_parse_evaluate(const JsonValue* body, gint64* reference);
gboolean c_dap_parse_stopped(const JsonValue* body, DapStopped* out);
gchar* c_dap_parse_output(const JsonValue* body, gchar** category);
gint c_dap_parse_exited(const JsonValue* body);
gboolean c_dap_parse_breakpoint_event(const JsonValue* body, gboolean* verified, gint* line, gchar** path);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  input: %s\n  C:    %s\n  Rust: %s\n", what, input, c, r);
    g_free(c);
    g_free(r);
}

static const gchar* STRS[] = { "", "a", "next", "é\"\\\n\t", "/usr/src/a.c", "dir/", "/", "x y", "\x01\x7f", "true",
                               "12", "{\"x\":1}", "[1]" };
static const gchar* S(void) { return STRS[R(G_N_ELEMENTS(STRS))]; }
static const gint64 I64[] = { 0, 1, -1, 7, 2147483647, -2147483648LL, G_MAXINT64, G_MININT64, 4294967296LL };
static gint64 I(void) { return I64[R(G_N_ELEMENTS(I64))]; }

static const gchar* KEYS[] = { "type", "seq", "request_seq", "success", "command", "message", "body", "event",
                               "arguments", "error", "format", "threads", "stackFrames", "scopes", "variables",
                               "breakpoints", "id", "name", "source", "path", "line", "column", "variablesReference",
                               "expensive", "value", "verified", "result", "reason", "text", "description", "threadId",
                               "allThreadsStopped", "category", "output", "exitCode", "breakpoint",
                               "supportsConfigurationDoneRequest", "supportsConditionalBreakpoints",
                               "supportsTerminateRequest", "supportsEvaluateForHovers" };

static void gen(GString* s, gint depth) {
    gint k = R(depth > 0 ? 9 : 5);
    switch (k) {
    case 0: {
        static const gchar* V[] = { "\"response\"", "\"event\"", "\"request\"", "\"x\"", "\"\"", "\"a\\nb\"", "\"true\"" };
        g_string_append(s, V[R(G_N_ELEMENTS(V))]);
        break;
    }
    case 1: {
        static const gchar* N[] = { "0", "1", "-1", "3.7", "-2.5", "1e3", "2147483648", "9223372036854775807",
                                    "1e300", "-1e300", "4294967297", "12345678901" };
        g_string_append(s, N[R(G_N_ELEMENTS(N))]);
        break;
    }
    case 2: { static const gchar* K[] = { "true", "false", "null" }; g_string_append(s, K[R(3)]); break; }
    case 3: g_string_append(s, R(2) ? "[]" : "{}"); break;
    case 4: g_string_append_printf(s, "\"%s\"", R(2) ? "/src/main.c" : "pause"); break;
    case 5: case 6: {
        g_string_append_c(s, '[');
        gint n = R(4);
        for (gint i = 0; i < n; i++) { if (i) g_string_append_c(s, ','); gen(s, depth - 1); }
        g_string_append_c(s, ']');
        break;
    }
    default: {
        g_string_append_c(s, '{');
        gint n = R(6);
        for (gint i = 0; i < n; i++) {
            if (i) g_string_append_c(s, ',');
            g_string_append_printf(s, "\"%s\":", KEYS[R(G_N_ELEMENTS(KEYS))]);
            gen(s, depth - 1);
        }
        g_string_append_c(s, '}');
    }
    }
}

static gchar* dump_ptrs(GPtrArray* a, gint kind) {
    if (a == NULL) return g_strdup("NULL");
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < a->len; i++) {
        gpointer p = g_ptr_array_index(a, i);
        if (kind == 0) { DapThread* t = p; g_string_append_printf(s, "{%" G_GINT64_FORMAT "|%s}", t->id, t->name); }
        if (kind == 1) { DapFrame* f = p; g_string_append_printf(s, "{%" G_GINT64_FORMAT "|%s|%s|%d|%d}", f->id, f->name, f->path ? f->path : "NULL", f->line, f->column); }
        if (kind == 2) { DapScope* c = p; g_string_append_printf(s, "{%s|%" G_GINT64_FORMAT "|%d}", c->name, c->reference, c->expensive); }
        if (kind == 3) { DapVariable* v = p; g_string_append_printf(s, "{%s|%s|%s|%" G_GINT64_FORMAT "}", v->name, v->value, v->type ? v->type : "NULL", v->reference); }
    }
    g_ptr_array_unref(a);
    return g_string_free(s, FALSE);
}

static gchar* dump_msg(DapMessage* m) {
    if (m == NULL) return g_strdup("NULL");
    gchar* body = m->body ? json_value_to_json(m->body) : g_strdup("NULL");
    gchar* args = m->arguments ? json_value_to_json(m->arguments) : g_strdup("NULL");
    gchar* out = g_strdup_printf("t=%d seq=%" G_GINT64_FORMAT " rs=%" G_GINT64_FORMAT " ok=%d cmd=%s ev=%s msg=%s body=%s args=%s",
                                 m->type, m->seq, m->request_seq, m->success, m->command ? m->command : "NULL",
                                 m->event ? m->event : "NULL", m->message ? m->message : "NULL", body, args);
    g_free(body);
    g_free(args);
    return out;
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 20000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    gint stats[3] = { 0 };
    for (gint it = 0; it < iters; it++) {
        const gchar* a = R(6) ? S() : NULL;
        const gchar* b = R(6) ? S() : NULL;
        gint64 x = I(), y = I();
        same("request", "", c_dap_request(x, a, b), dap_request(x, a, b));
        same("response_error", "", c_dap_response_error(x, y, a, b), dap_response_error(x, y, a, b));
        same("initialize", "", c_dap_args_initialize(a), dap_args_initialize(a));
        {
            gint lines[4];
            const gchar* conds[4];
            guint n = R(5);
            for (guint i = 0; i < n; i++) { lines[i] = (gint)I(); conds[i] = R(3) ? S() : NULL; }
            const gchar* const* cs = R(2) ? conds : NULL;
            same("set_breakpoints", a ? a : "NULL", c_dap_args_set_breakpoints(a, lines, cs, n), dap_args_set_breakpoints(a, lines, cs, n));
        }
        same("thread", "", c_dap_args_thread(x), dap_args_thread(x));
        gint lv = (gint)I();
        same("stack_trace", "", c_dap_args_stack_trace(x, lv), dap_args_stack_trace(x, lv));
        same("scopes", "", c_dap_args_scopes(x), dap_args_scopes(x));
        same("variables", "", c_dap_args_variables(x), dap_args_variables(x));
        same("evaluate", "", c_dap_args_evaluate(a, x, b), dap_args_evaluate(a, x, b));
        gint t = R(3) - (R(5) == 0 ? 3 : 0);
        same("disconnect", "", c_dap_args_disconnect(t), dap_args_disconnect(t));

        /* A message */
        GString* s = g_string_new(NULL);
        if (R(4)) {
            g_string_append_printf(s, "{\"type\":%s", R(5) ? (R(3) == 0 ? "\"response\"" : R(2) ? "\"event\"" : "\"request\"") : "\"other\"");
            gint n = R(7);
            for (gint i = 0; i < n; i++) { g_string_append_printf(s, ",\"%s\":", KEYS[R(G_N_ELEMENTS(KEYS))]); gen(s, 4); }
            if (R(3) == 0) { g_string_append(s, ",\"body\":{\"error\":{\"format\":"); gen(s, 1); g_string_append(s, "}}"); }
            g_string_append_c(s, '}');
        } else {
            gen(s, 4);
        }
        gsize len = R(10) ? s->len : (gsize)R((gint)s->len + 1);
        gboolean nul = R(30) == 0;
        DapMessage* mc = c_dap_message_parse(nul ? NULL : g_strndup(s->str, s->len), len);
        DapMessage* mr = dap_message_parse(nul ? NULL : g_strndup(s->str, s->len), len);
        if (mc != NULL) stats[0]++;
        same("message_parse", s->str, dump_msg(mc), dump_msg(mr));
        c_dap_message_free(mc);
        dap_message_free(mr);

        /* Bodies */
        g_string_truncate(s, 0);
        if (R(3)) {
            static const gchar* LISTS[] = { "threads", "stackFrames", "scopes", "variables", "breakpoints" };
            g_string_append_printf(s, "{\"%s\":[", LISTS[R(G_N_ELEMENTS(LISTS))]);
            gint n = R(4);
            for (gint i = 0; i < n; i++) {
                if (i) g_string_append_c(s, ',');
                if (R(6) == 0) { gen(s, 2); continue; }
                g_string_append_c(s, '{');
                gint m = R(6);
                for (gint j = 0; j < m; j++) {
                    if (j) g_string_append_c(s, ',');
                    g_string_append_printf(s, "\"%s\":", KEYS[16 + R(14)]);
                    if (R(4) == 0) g_string_append(s, "{\"path\":\"/a/b.c\"}"); else gen(s, 1);
                }
                g_string_append_c(s, '}');
            }
            g_string_append(s, "]}");
        } else {
            gen(s, 5);
        }
        JsonValue* body = json_value_parse(s->str, s->len, NULL);
        const JsonValue* bv = R(10) ? body : NULL;
        DapCapabilities cc, cr;
        c_dap_parse_capabilities(bv, &cc);
        dap_parse_capabilities(bv, &cr);
        same("capabilities", s->str, g_strdup_printf("%d%d%d%d", cc.configuration_done, cc.conditional_breakpoints, cc.terminate, cc.evaluate_for_hovers),
             g_strdup_printf("%d%d%d%d", cr.configuration_done, cr.conditional_breakpoints, cr.terminate, cr.evaluate_for_hovers));
        same("threads", s->str, dump_ptrs(c_dap_parse_threads(bv), 0), dump_ptrs(dap_parse_threads(bv), 0));
        same("stack", s->str, dump_ptrs(c_dap_parse_stack(bv), 1), dump_ptrs(dap_parse_stack(bv), 1));
        same("scopes", s->str, dump_ptrs(c_dap_parse_scopes(bv), 2), dump_ptrs(dap_parse_scopes(bv), 2));
        GPtrArray* vc = c_dap_parse_variables(bv);
        if (vc && vc->len) stats[1]++;
        same("variables", s->str, dump_ptrs(vc, 3), dump_ptrs(dap_parse_variables(bv), 3));
        {
            GArray *lc = NULL, *lr = NULL;
            gboolean want = R(2);
            GArray* oc = c_dap_parse_breakpoints(bv, want ? &lc : NULL);
            GArray* orr = dap_parse_breakpoints(bv, want ? &lr : NULL);
            GString* dc = g_string_new(NULL);
            GString* dr = g_string_new(NULL);
            for (guint i = 0; i < oc->len; i++) g_string_append_printf(dc, "%d/%d,", g_array_index(oc, gboolean, i), lc ? g_array_index(lc, gint, i) : -9);
            for (guint i = 0; i < orr->len; i++) g_string_append_printf(dr, "%d/%d,", g_array_index(orr, gboolean, i), lr ? g_array_index(lr, gint, i) : -9);
            if (oc->len) stats[2]++;
            same("breakpoints", s->str, g_string_free(dc, FALSE), g_string_free(dr, FALSE));
            g_array_unref(oc); g_array_unref(orr);
            if (lc) g_array_unref(lc);
            if (lr) g_array_unref(lr);
        }
        {
            gint64 rc = 5, rr = 5;
            gboolean want = R(2);
            gchar* ec = c_dap_parse_evaluate(bv, want ? &rc : NULL);
            gchar* er = dap_parse_evaluate(bv, want ? &rr : NULL);
            same("evaluate", s->str, g_strdup_printf("%s|%" G_GINT64_FORMAT, ec ? ec : "NULL", rc), g_strdup_printf("%s|%" G_GINT64_FORMAT, er ? er : "NULL", rr));
            g_free(ec); g_free(er);
        }
        {
            DapStopped sc, sr;
            gboolean okc = c_dap_parse_stopped(bv, &sc), okr = dap_parse_stopped(bv, &sr);
            same("stopped", s->str,
                 g_strdup_printf("%d|%s|%s|%" G_GINT64_FORMAT "|%d", okc, sc.reason ? sc.reason : "NULL", sc.text ? sc.text : "NULL", sc.thread_id, sc.all_threads),
                 g_strdup_printf("%d|%s|%s|%" G_GINT64_FORMAT "|%d", okr, sr.reason ? sr.reason : "NULL", sr.text ? sr.text : "NULL", sr.thread_id, sr.all_threads));
            c_dap_stopped_clear(&sc);
            dap_stopped_clear(&sr);
        }
        {
            gchar *cc2 = (gchar*)"junk", *cr2 = (gchar*)"junk";
            gboolean want = R(2);
            gchar* oc = c_dap_parse_output(bv, want ? &cc2 : NULL);
            gchar* orr = dap_parse_output(bv, want ? &cr2 : NULL);
            same("output", s->str, g_strdup_printf("%s|%s", oc ? oc : "NULL", want ? (cc2 ? cc2 : "NULL") : "-"),
                 g_strdup_printf("%s|%s", orr ? orr : "NULL", want ? (cr2 ? cr2 : "NULL") : "-"));
            g_free(oc); g_free(orr);
            if (want) { g_free(cc2); g_free(cr2); }
        }
        same("exited", s->str, g_strdup_printf("%d", c_dap_parse_exited(bv)), g_strdup_printf("%d", dap_parse_exited(bv)));
        {
            gboolean vc2 = 7, vr2 = 7;
            gint lc2 = 7, lr2 = 7;
            gchar *pc = NULL, *pr = NULL;
            gboolean oc = c_dap_parse_breakpoint_event(bv, &vc2, &lc2, &pc);
            gboolean orr = dap_parse_breakpoint_event(bv, &vr2, &lr2, &pr);
            same("bp_event", s->str, g_strdup_printf("%d|%d|%d|%s", oc, vc2, lc2, pc ? pc : "NULL"),
                 g_strdup_printf("%d|%d|%d|%s", orr, vr2, lr2, pr ? pr : "NULL"));
            g_free(pc); g_free(pr);
        }
        if (body) json_value_free(body);
        g_string_free(s, TRUE);
    }
    printf("%d iterations, %d differences (messages %d, variables %d, breakpoints %d)\n", iters, failures, stats[0], stats[1], stats[2]);
    return failures != 0;
}
