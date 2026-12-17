/* Differential test: old C lsp_actions (c_*) vs the Rust port, random inputs */
#include "code/lsp_actions.h"
#include "formats/json_view.h"

#include <stdio.h>
#include <string.h>

void c_lsp_code_action_free(LspCodeAction* action);
gchar* c_lsp_params_formatting(const gchar* path, gint tab_size, gboolean insert_spaces);
gchar* c_lsp_params_range_formatting(const gchar* path, gint sl, gint sc, gint el, gint ec, gint tab_size,
                                     gboolean insert_spaces);
gchar* c_lsp_params_code_action(const gchar* path, gint sl, gint sc, gint el, gint ec, const GPtrArray* diagnostics);
gchar* c_lsp_params_execute_command(const gchar* command, const gchar* arguments);
GPtrArray* c_lsp_parse_text_edits(const JsonValue* result);
GPtrArray* c_lsp_parse_code_actions(const JsonValue* result);
LspCodeAction* c_lsp_parse_code_action(const JsonValue* action);
LspWorkspaceEdit* c_lsp_parse_apply_edit(const JsonValue* params);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }

static const gchar* WORDS[] = { "", "a", "quickfix", "quickfix.x", "quickfixy", "refactor", "é\"\\\n", "\x01",
                                "file:///tmp/a b.c", "/tmp/x.c", "true", "false", "null", "title", "zz" };
static const gchar* word(void) { return WORDS[R(G_N_ELEMENTS(WORDS))]; }

static void gen(GString* s, gint depth);

static void gen_string(GString* s) {
    g_string_append_c(s, '"');
    for (const gchar* p = word(); *p; p++) {
        if (*p == '"' || *p == '\\') g_string_append_c(s, '\\');
        if (*p == '\n') { g_string_append(s, "\\n"); continue; }
        if ((guchar)*p < 0x20) { g_string_append_printf(s, "\\u%04x", *p); continue; }
        g_string_append_c(s, *p);
    }
    g_string_append_c(s, '"');
}

static void gen_number(GString* s) {
    static const gchar* N[] = { "0", "1", "-1", "7", "3.9", "-2.5", "1e3", "2147483647", "99999999999", "1e400" };
    g_string_append(s, N[R(G_N_ELEMENTS(N))]);
}

static void gen_position(GString* s) {
    if (R(8) == 0) { gen(s, 3); return; }
    g_string_append(s, "{\"line\":");
    if (R(10) == 0) gen(s, 3); else gen_number(s);
    g_string_append(s, ",\"character\":");
    if (R(10) == 0) gen(s, 3); else gen_number(s);
    g_string_append_c(s, '}');
}

static void gen_range(GString* s) {
    if (R(10) == 0) { gen(s, 3); return; }
    g_string_append(s, "{\"start\":");
    gen_position(s);
    if (R(10)) { g_string_append(s, ",\"end\":"); gen_position(s); }
    g_string_append_c(s, '}');
}

static void gen_text_edit(GString* s) {
    if (R(10) == 0) { gen(s, 3); return; }
    g_string_append(s, "{\"range\":");
    gen_range(s);
    if (R(5)) { g_string_append(s, ",\"newText\":"); if (R(6)) gen_string(s); else gen(s, 3); }
    g_string_append_c(s, '}');
}

static void gen_workspace_edit(GString* s) {
    if (R(6) == 0) { gen(s, 3); return; }
    if (R(2)) {
        g_string_append(s, "{\"changes\":{");
        gint n = R(3);
        for (gint i = 0; i < n; i++) {
            if (i) g_string_append_c(s, ',');
            g_string_append_printf(s, "\"file:///tmp/f%d.c\":[", R(3));
            gint m = R(3);
            for (gint j = 0; j < m; j++) { if (j) g_string_append_c(s, ','); gen_text_edit(s); }
            g_string_append_c(s, ']');
        }
        g_string_append(s, "}}");
    } else {
        g_string_append(s, "{\"documentChanges\":[");
        gint n = R(3);
        for (gint i = 0; i < n; i++) {
            if (i) g_string_append_c(s, ',');
            g_string_append_printf(s, "{\"textDocument\":{\"uri\":\"file:///tmp/d%d.c\"},\"edits\":[", R(3));
            gint m = R(3);
            for (gint j = 0; j < m; j++) { if (j) g_string_append_c(s, ','); gen_text_edit(s); }
            g_string_append(s, "]}");
        }
        g_string_append(s, "]}");
    }
}

static void gen_command(GString* s, gboolean bare) {
    g_string_append_c(s, '{');
    gboolean first = TRUE;
#define SEP() do { if (!first) g_string_append_c(s, ','); first = FALSE; } while (0)
    if (R(6)) { SEP(); g_string_append(s, "\"title\":"); if (R(8)) gen_string(s); else gen(s, 2); }
    if (bare || R(2)) { SEP(); g_string_append(s, "\"command\":"); if (R(6)) gen_string(s); else gen(s, 2); }
    if (R(2)) { SEP(); g_string_append(s, "\"arguments\":"); if (R(3)) { g_string_append_c(s, '['); gen(s, 2); g_string_append_c(s, ']'); } else gen(s, 2); }
    g_string_append_c(s, '}');
#undef SEP
}

static void gen_action(GString* s) {
    gint k = R(12);
    if (k == 0) { gen(s, 3); return; }
    if (k <= 3) { gen_command(s, TRUE); return; }
    g_string_append(s, "{\"title\":");
    if (R(10)) gen_string(s); else gen(s, 2);
    if (R(2)) { g_string_append(s, ",\"kind\":"); if (R(5)) gen_string(s); else gen(s, 2); }
    if (R(2)) { g_string_append(s, ",\"isPreferred\":"); static const gchar* B[] = { "true", "false", "1", "\"true\"", "null" }; g_string_append(s, B[R(5)]); }
    if (R(4) == 0) {
        g_string_append(s, ",\"disabled\":");
        if (R(4)) { g_string_append(s, "{"); if (R(2)) { g_string_append(s, "\"reason\":"); if (R(4)) gen_string(s); else gen(s, 2); } g_string_append(s, "}"); }
        else gen(s, 2);
    }
    if (R(2)) { g_string_append(s, ",\"edit\":"); gen_workspace_edit(s); }
    if (R(3) == 0) { g_string_append(s, ",\"command\":"); if (R(4)) gen_command(s, FALSE); else gen(s, 2); }
    if (R(4) == 0) { g_string_append(s, ",\"data\":"); gen(s, 2); }
    g_string_append_c(s, '}');
}

static void gen(GString* s, gint depth) {
    gint k = R(depth > 0 ? 7 : 4);
    switch (k) {
    case 0: gen_string(s); break;
    case 1: gen_number(s); break;
    case 2: { static const gchar* K[] = { "true", "false", "null" }; g_string_append(s, K[R(3)]); break; }
    case 3: g_string_append(s, R(2) ? "[]" : "{}"); break;
    case 4: case 5: {
        g_string_append_c(s, '[');
        gint n = R(4);
        for (gint i = 0; i < n; i++) { if (i) g_string_append_c(s, ','); gen(s, depth - 1); }
        g_string_append_c(s, ']');
        break;
    }
    default: {
        g_string_append_c(s, '{');
        gint n = R(4);
        for (gint i = 0; i < n; i++) {
            if (i) g_string_append_c(s, ',');
            g_string_append_printf(s, "\"%s\":", R(2) ? word() : "k");
            gen(s, depth - 1);
        }
        g_string_append_c(s, '}');
    }
    }
}

/* --- Dumps --- */

static void dump_str(GString* o, const gchar* name, const gchar* v) {
    g_string_append_printf(o, "%s=%s%s%s;", name, v ? "\"" : "", v ? v : "NULL", v ? "\"" : "");
}

static void dump_edit(GString* o, const LspWorkspaceEdit* e) {
    if (e == NULL) { g_string_append(o, "edit=NULL;"); return; }
    g_string_append(o, "edit{");
    if (e->files == NULL) g_string_append(o, "files=NULL");
    for (guint i = 0; e->files && i < e->files->len; i++) {
        const LspFileEdits* fe = g_ptr_array_index(e->files, i);
        dump_str(o, "path", fe->path);
        for (guint j = 0; fe->edits && j < fe->edits->len; j++) {
            const LspTextEdit* t = g_ptr_array_index(fe->edits, j);
            g_string_append_printf(o, "[%d,%d,%d,%d]", t->start_line, t->start_col, t->end_line, t->end_col);
            dump_str(o, "t", t->new_text);
        }
    }
    g_string_append(o, "};");
}

static void dump_action(GString* o, const LspCodeAction* a) {
    if (a == NULL) { g_string_append(o, "action=NULL;"); return; }
    g_string_append(o, "action{");
    dump_str(o, "title", a->title);
    dump_str(o, "kind", a->kind);
    g_string_append_printf(o, "pref=%d;", a->preferred);
    dump_str(o, "disabled", a->disabled);
    dump_edit(o, a->edit);
    dump_str(o, "cmd", a->command);
    dump_str(o, "args", a->arguments);
    dump_str(o, "json", a->json);
    g_string_append(o, "}");
}

static void dump_actions(GString* o, const GPtrArray* arr) {
    if (arr == NULL) { g_string_append(o, "NULL"); return; }
    g_string_append_printf(o, "n=%u:", arr->len);
    for (guint i = 0; i < arr->len; i++) dump_action(o, g_ptr_array_index(arr, i));
}

static void dump_text_edits(GString* o, const GPtrArray* arr) {
    if (arr == NULL) { g_string_append(o, "NULL"); return; }
    for (guint i = 0; i < arr->len; i++) {
        const LspTextEdit* t = g_ptr_array_index(arr, i);
        g_string_append_printf(o, "[%d,%d,%d,%d]", t->start_line, t->start_col, t->end_line, t->end_col);
        dump_str(o, "t", t->new_text);
    }
}

static gint failures = 0;
static gint nonnull[4];
static void same(const gchar* what, const gchar* input, const gchar* c, const gchar* r) {
    if (g_strcmp0(c, r) == 0) return;
    if (failures++ < 5) printf("DIFF %s\n  input: %s\n  C:    %s\n  Rust: %s\n", what, input, c, r);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 20000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    static const gchar* PATHS[] = { "/tmp/a.c", "/tmp/a b/é.c", "rel/x", "", "/x\"y\\z", "/t\x7f\x01", "/\xff\xfe" };
    static const gint INTS[] = { 0, 1, -1, 4, 8, 7, G_MAXINT, G_MININT, 100000 };
    for (gint it = 0; it < iters; it++) {
        const gchar* path = R(10) ? PATHS[R(G_N_ELEMENTS(PATHS))] : NULL;
        gint v[6];
        for (gint i = 0; i < 6; i++) v[i] = INTS[R(G_N_ELEMENTS(INTS))];
        gboolean ins = R(3) == 0 ? R(5) - 1 : R(2);

        gchar *c, *r;
        if (path != NULL) {
            c = c_lsp_params_formatting(path, v[0], ins);
            r = lsp_params_formatting(path, v[0], ins);
            same("formatting", path, c, r);
            g_free(c); g_free(r);
            c = c_lsp_params_range_formatting(path, v[0], v[1], v[2], v[3], v[4], ins);
            r = lsp_params_range_formatting(path, v[0], v[1], v[2], v[3], v[4], ins);
            same("range_formatting", path, c, r);
            g_free(c); g_free(r);

            GPtrArray* diags = NULL;
            if (R(4)) {
                diags = g_ptr_array_new();
                gint n = R(4);
                for (gint i = 0; i < n; i++) {
                    LspDiagnostic* d = g_new0(LspDiagnostic, 1);
                    d->line = INTS[R(G_N_ELEMENTS(INTS))]; d->column = INTS[R(G_N_ELEMENTS(INTS))];
                    d->end_line = INTS[R(G_N_ELEMENTS(INTS))]; d->end_column = INTS[R(G_N_ELEMENTS(INTS))];
                    d->severity = R(7) - 1;
                    d->message = R(5) ? g_strdup(word()) : NULL;
                    d->source = R(2) ? g_strdup(word()) : NULL;
                    g_ptr_array_add(diags, d);
                }
            }
            c = c_lsp_params_code_action(path, v[0], v[1], v[2], v[3], diags);
            r = lsp_params_code_action(path, v[0], v[1], v[2], v[3], diags);
            same("code_action", path, c, r);
            g_free(c); g_free(r);
            if (diags) { g_ptr_array_set_free_func(diags, (GDestroyNotify)lsp_diagnostic_free); g_ptr_array_unref(diags); }
        }
        {
            const gchar* cmd = R(8) ? word() : NULL;
            GString* args = g_string_new(NULL);
            const gchar* a = NULL;
            if (R(3)) { if (R(3)) { g_string_append_c(args, '['); gen(args, 2); g_string_append_c(args, ']'); } else gen(args, 2); a = args->str; }
            c = c_lsp_params_execute_command(cmd, a);
            r = lsp_params_execute_command(cmd, a);
            same("execute_command", a ? a : "(null)", c, r);
            g_free(c); g_free(r);
            g_string_free(args, TRUE);
        }

        /* Parsers */
        GString* s = g_string_new(NULL);
        gint shape = R(5);
        if (shape == 0) { gen(s, 4); }
        else if (shape == 1) { g_string_append_c(s, '['); gint n = R(5); for (gint i = 0; i < n; i++) { if (i) g_string_append_c(s, ','); gen_text_edit(s); } g_string_append_c(s, ']'); }
        else if (shape == 2) { gen_action(s); }
        else if (shape == 3) { g_string_append(s, "{\"edit\":"); gen_workspace_edit(s); g_string_append(s, R(2) ? ",\"label\":\"x\"}" : "}"); }
        else { g_string_append_c(s, '['); gint n = R(6); for (gint i = 0; i < n; i++) { if (i) g_string_append_c(s, ','); gen_action(s); } g_string_append_c(s, ']'); }

        JsonValue* json = json_value_parse(s->str, s->len, NULL);
        GString* oc = g_string_new(NULL);
        GString* orr = g_string_new(NULL);

        GPtrArray* tc = c_lsp_parse_text_edits(json);
        GPtrArray* tr = lsp_parse_text_edits(json);
        dump_text_edits(oc, tc); dump_text_edits(orr, tr);
        if (tc && tc->len) nonnull[0]++;
        same("parse_text_edits", s->str, oc->str, orr->str);
        if (tc) g_ptr_array_unref(tc);
        if (tr) g_ptr_array_unref(tr);

        g_string_truncate(oc, 0); g_string_truncate(orr, 0);
        GPtrArray* ac = c_lsp_parse_code_actions(json);
        GPtrArray* ar = lsp_parse_code_actions(json);
        dump_actions(oc, ac); dump_actions(orr, ar);
        if (ac) nonnull[1]++;
        same("parse_code_actions", s->str, oc->str, orr->str);
        if (ac) { g_ptr_array_set_free_func(ac, (GDestroyNotify)c_lsp_code_action_free); g_ptr_array_unref(ac); }
        if (ar) g_ptr_array_unref(ar);

        g_string_truncate(oc, 0); g_string_truncate(orr, 0);
        LspCodeAction* xc = c_lsp_parse_code_action(json);
        LspCodeAction* xr = lsp_parse_code_action(json);
        dump_action(oc, xc); dump_action(orr, xr);
        if (xc && xc->edit) nonnull[2]++;
        same("parse_code_action", s->str, oc->str, orr->str);
        c_lsp_code_action_free(xc);
        lsp_code_action_free(xr);

        g_string_truncate(oc, 0); g_string_truncate(orr, 0);
        LspWorkspaceEdit* ec = c_lsp_parse_apply_edit(json);
        LspWorkspaceEdit* er = lsp_parse_apply_edit(json);
        dump_edit(oc, ec); dump_edit(orr, er);
        if (ec && ec->files && ec->files->len) nonnull[3]++;
        same("parse_apply_edit", s->str, oc->str, orr->str);
        lsp_workspace_edit_free(ec);
        lsp_workspace_edit_free(er);

        g_string_free(oc, TRUE); g_string_free(orr, TRUE);
        if (json) json_value_free(json);
        g_string_free(s, TRUE);
    }
    printf("%d iterations, %d differences (non-empty: edits %d, actions %d, action+edit %d, apply %d)\n", iters, failures, nonnull[0], nonnull[1], nonnull[2], nonnull[3]);
    return failures != 0;
}
