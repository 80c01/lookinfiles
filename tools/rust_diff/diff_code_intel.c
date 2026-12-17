/* Differential test of code_intel: the C of the port's parent (c_ prefix)
 * and the Rust port, each side in its own process (gtk_side.h), against
 * the same random language servers (tools/rust_diff/fake_lsp_intel.py: the
 * answers depend on the round's seed and the rank of the request only).
 *
 * Each round: random capabilities for a C server and a Python one (UTF-8
 * or UTF-16 positions, each provider or not, triggers, a name or none,
 * initialize refused or the server gone), files of a project written
 * (main.c, util.c, sub/lib.c: another root so another server, script.py,
 * data.json and sub/conf.yaml: the built-in checker, notes.txt: nothing;
 * text with accents, a character beyond the BMP, tabs, with and without a
 * final newline), 1 to 4 of them opened in tabs (their text maybe changed
 * since) and attached. Steps: an edit, definition and declaration,
 * references, hover, signature, document and workspace symbols, completion
 * (some cancelled at once), prepare rename and rename, code_intel_request
 * (any level, provider, a missing method or params), formatting (whole,
 * range), code actions (with the diagnostics known), resolving one,
 * executing a command (the server's applyEdit then applied), the queries
 * (provides at each level, supports, rename, utf8 positions, triggers,
 * labels and status) right after a shutdown (the server starting) or
 * later, server_column / byte_index on open, closed and missing files, a
 * tab opened, closed (some with an answer still to come), detached and
 * attached again, an Org-mode tab, a shutdown, a wait (the timers: the
 * documents synchronized, the built-in checker). After each step every
 * open tab of a server asks "zz/barrier" (everything before it answered).
 * Compared after each step: the callbacks with what they got (locations,
 * text, signatures, symbols, completions, prepare rename, workspace edits,
 * text edits, actions, raw results as JSON), the destroy calls, what the
 * functions returned, the diagnostics of the server's open files (all of
 * them and the labels after a wait); at the end of each round what each
 * server received (runs of didChange of a document as their last one).
 * Kept out, both sides alike or a race of the run: two tabs of one file
 * (their texts sent under one uri, their checks racing; a command's edit
 * computed on one buffer applied to the other aborts GTK in code_edits); a
 * byte column inside a character from a server counting bytes (the C keeps
 * it and GTK aborts on the diagnostics' tags, the Rust moves it to the
 * character's start: tests/test_code_intel.c); the order of the sync
 * timers' didChange among the requests (grouped by document, the same text
 * twice in a row once) and of the client's answers to the server's
 * requests (apart). Not covered: remote machines (start_remote and its
 * traces need a mounted machine), the restart of a failed server after
 * 60 s.
 *
 * usage: run <rounds> <seed> */
#include "code/code_diag.h"
#include "code/code_intel.h"
#include "code/code_lint.h"
#include "formats/json_view.h"
#include "gtk_side.h"

gboolean c_code_intel_definition(AppData* app, EditorTab* tab, gint line, gint index, gboolean declaration,
                                 CodeIntelLocationsFunc func, gpointer data);
gboolean c_code_intel_references(AppData* app, EditorTab* tab, gint line, gint index, CodeIntelLocationsFunc func,
                                 gpointer data);
gboolean c_code_intel_hover(AppData* app, EditorTab* tab, gint line, gint index, CodeIntelTextFunc func, gpointer data);
gboolean c_code_intel_signature(AppData* app, EditorTab* tab, gint line, gint index, CodeIntelSignatureFunc func,
                                gpointer data);
gboolean c_code_intel_document_symbols(AppData* app, EditorTab* tab, CodeIntelSymbolsFunc func, gpointer data);
gint64 c_code_intel_workspace_symbols(AppData* app, EditorTab* tab, const gchar* query, CodeIntelSymbolsFunc func,
                                      gpointer data);
gint64 c_code_intel_completion(AppData* app, EditorTab* tab, gint line, gint index, const gchar* trigger_char,
                               CodeIntelCompletionFunc func, gpointer data);
void c_code_intel_cancel(AppData* app, EditorTab* tab, gint64 req_id);
gboolean c_code_intel_supports_rename(AppData* app, EditorTab* tab);
gboolean c_code_intel_utf8_positions(AppData* app, EditorTab* tab);
gboolean c_code_intel_prepare_rename(AppData* app, EditorTab* tab, gint line, gint index,
                                     CodeIntelPrepareRenameFunc func, gpointer data);
gboolean c_code_intel_rename(AppData* app, EditorTab* tab, gint line, gint index, const gchar* new_name,
                             CodeIntelWorkspaceEditFunc func, gpointer data);
void c_code_intel_attach(AppData* app, EditorTab* tab);
void c_code_intel_detach(AppData* app, EditorTab* tab);
gboolean c_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider);
gint64 c_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                            const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func, gpointer data,
                            GDestroyNotify destroy);
gint c_code_intel_server_column(AppData* app, const gchar* path, gint line, gint index, gboolean utf8);
gint c_code_intel_byte_index(AppData* app, const gchar* path, gint line, gint column, gboolean utf8);
gboolean c_code_intel_supports(AppData* app, EditorTab* tab, CodeIntelFeature feature);
gboolean c_code_intel_format(AppData* app, EditorTab* tab, gint start_line, gint start_index, gint end_line,
                             gint end_index, gint tab_size, gboolean insert_spaces, CodeIntelEditsFunc func,
                             gpointer data);
gboolean c_code_intel_code_actions(AppData* app, EditorTab* tab, gint start_line, gint start_index, gint end_line,
                                   gint end_index, CodeIntelActionsFunc func, gpointer data);
gboolean c_code_intel_resolve_action(AppData* app, EditorTab* tab, const LspCodeAction* action,
                                     CodeIntelActionFunc func, gpointer data);
gboolean c_code_intel_execute_command(AppData* app, EditorTab* tab, const gchar* command, const gchar* arguments);
const gchar* c_code_intel_signature_triggers(AppData* app, EditorTab* tab);
const gchar* c_code_intel_completion_triggers(AppData* app, EditorTab* tab);
gchar* c_code_intel_server_label(AppData* app, EditorTab* tab);
gchar* c_code_intel_server_status(AppData* app, EditorTab* tab, guint* errors, guint* warnings);
void c_code_intel_shutdown(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const FILES[] = {"main.c",    "util.c",    "sub/lib.c",    "script.py",
                                     "data.json", "notes.txt", "sub/conf.yaml"};
#define N_FILES G_N_ELEMENTS(FILES)
#define MAX_TABS 64

static gchar* base;    /* the side's folder: B in the records */
static gchar* project; /* base/proj */
static GString* ev;
static AppData* app;
static EditorTab* tabs[MAX_TABS]; /* kept until the round ends: no address reused */
static guint n_tabs;
static gint pending_barriers;
static gchar* saved_action; /* the JSON of an action of the last answer */

/* text with base as "B" (NULL: "(null)") */
static gchar* plain(const gchar* s) {
    if (s == NULL) return g_strdup("(null)");
    gchar** parts = g_strsplit(s, base, -1);
    gchar* out = g_strjoinv("B", parts);
    g_strfreev(parts);
    return out;
}

static void add(const gchar* fmt, ...) G_GNUC_PRINTF(1, 2);
static void add(const gchar* fmt, ...) {
    va_list args;
    va_start(args, fmt);
    gchar* text = g_strdup_vprintf(fmt, args);
    va_end(args);
    gchar* p = plain(text);
    g_string_append(ev, p);
    g_free(p);
    g_free(text);
}

static gint tab_no(EditorTab* tab) {
    for (guint i = 0; i < n_tabs; i++) {
        if (tabs[i] == tab) return (gint)i;
    }
    return -1;
}

static gboolean is_open(EditorTab* t) {
    return g_list_find(app->editors, t) != NULL;
}

/* ---- the callbacks ---- */

static void on_locations(AppData* a, EditorTab* tab, GPtrArray* locs, gpointer data) {
    add("[locations t%d d%d a%d", tab_no(tab), GPOINTER_TO_INT(data), a == app);
    if (locs == NULL) add(" NULL");
    for (guint i = 0; locs != NULL && i < locs->len; i++) {
        LspLocation* l = g_ptr_array_index(locs, i);
        add(" %s:%d:%d", l->path, l->line, l->column);
    }
    add("]");
}

static void on_text(AppData* a, EditorTab* tab, const gchar* md, gpointer data) {
    (void)a;
    add("[hover t%d d%d %s]", tab_no(tab), GPOINTER_TO_INT(data), md != NULL ? md : "NULL");
}

static void on_signature(AppData* a, EditorTab* tab, const LspSignature* s, gpointer data) {
    (void)a;
    if (s == NULL) add("[signature t%d d%d NULL]", tab_no(tab), GPOINTER_TO_INT(data));
    else
        add("[signature t%d d%d %s|%s|%d-%d|%u]", tab_no(tab), GPOINTER_TO_INT(data), s->label,
            s->documentation ? s->documentation : "-", s->param_start, s->param_end, s->count);
}

static void on_symbols(AppData* a, EditorTab* tab, GPtrArray* syms, gpointer data) {
    (void)a;
    add("[symbols t%d d%d", tab_no(tab), GPOINTER_TO_INT(data));
    if (syms == NULL) add(" NULL");
    for (guint i = 0; syms != NULL && i < syms->len; i++) {
        LspSymbol* s = g_ptr_array_index(syms, i);
        add(" {%s|%s|%s|%s|%d|%d:%d}", s->name, s->detail ? s->detail : "-", s->container ? s->container : "-",
            s->path ? s->path : "-", s->kind, s->line, s->column);
    }
    add("]");
}

static void on_completion(AppData* a, EditorTab* tab, const LspCompletionList* cl, gpointer data) {
    (void)a;
    add("[completion t%d d%d", tab_no(tab), GPOINTER_TO_INT(data));
    if (cl == NULL) add(" NULL");
    else add(" inc%d", cl->incomplete);
    for (guint i = 0; cl != NULL && i < cl->items->len; i++) {
        LspCompletionItem* it = g_ptr_array_index(cl->items, i);
        add(" {%s|%s|%s|%s|%s|%s|%d|%d %d:%d-%d:%d %s}", it->label, it->detail ? it->detail : "-",
            it->documentation ? it->documentation : "-", it->insert_text ? it->insert_text : "-",
            it->filter_text ? it->filter_text : "-", it->sort_text ? it->sort_text : "-", it->kind, it->has_edit,
            it->edit_start_line, it->edit_start_col, it->edit_end_line, it->edit_end_col,
            it->edit_text ? it->edit_text : "-");
    }
    add("]");
}

static void on_prepare(AppData* a, EditorTab* tab, gboolean ok, const gchar* placeholder, gint sl, gint sc, gint el,
                       gint ec, gpointer data) {
    (void)a;
    add("[prepare t%d d%d %d %s %d:%d-%d:%d]", tab_no(tab), GPOINTER_TO_INT(data), ok,
        placeholder ? placeholder : "NULL", sl, sc, el, ec);
}

static void add_edits(const GPtrArray* edits) {
    if (edits == NULL) add(" NULL");
    for (guint i = 0; edits != NULL && i < edits->len; i++) {
        LspTextEdit* e = g_ptr_array_index(edits, i);
        add(" (%d:%d-%d:%d %s)", e->start_line, e->start_col, e->end_line, e->end_col, e->new_text);
    }
}

static void add_workspace_edit(const LspWorkspaceEdit* edit) {
    if (edit == NULL) {
        add(" NULL");
        return;
    }
    for (guint i = 0; edit->files != NULL && i < edit->files->len; i++) {
        LspFileEdits* f = g_ptr_array_index(edit->files, i);
        add(" %s:", f->path);
        add_edits(f->edits);
    }
}

static void on_rename(AppData* a, EditorTab* tab, LspWorkspaceEdit* edit, gpointer data) {
    (void)a;
    add("[rename t%d d%d", tab_no(tab), GPOINTER_TO_INT(data));
    add_workspace_edit(edit);
    add("]");
}

static void on_edits(AppData* a, EditorTab* tab, gboolean answered, const GPtrArray* edits, gboolean utf8,
                     gpointer data) {
    (void)a;
    add("[edits t%d d%d %d u%d", tab_no(tab), GPOINTER_TO_INT(data), answered, utf8);
    add_edits(edits);
    add("]");
}

static void add_action(const LspCodeAction* x) {
    add(" {%s|%s|%d|%s|%s|%s|%s|", x->title, x->kind ? x->kind : "-", x->preferred, x->disabled ? x->disabled : "-",
        x->command ? x->command : "-", x->arguments ? x->arguments : "-", x->json ? x->json : "-");
    add_workspace_edit(x->edit);
    add("}");
}

static void on_actions(AppData* a, EditorTab* tab, GPtrArray* actions, gboolean utf8, gpointer data) {
    (void)a;
    add("[actions t%d d%d u%d", tab_no(tab), GPOINTER_TO_INT(data), utf8);
    if (actions == NULL) add(" NULL");
    for (guint i = 0; actions != NULL && i < actions->len; i++) {
        LspCodeAction* x = g_ptr_array_index(actions, i);
        add_action(x);
        if (x->json != NULL && gtk_side_pick(2) == 0) {
            g_free(saved_action);
            saved_action = g_strdup(x->json);
        }
    }
    add("]");
}

static void on_action(AppData* a, EditorTab* tab, const LspCodeAction* x, gboolean utf8, gpointer data) {
    (void)a;
    add("[action t%d d%d u%d", tab_no(tab), GPOINTER_TO_INT(data), utf8);
    if (x == NULL) add(" NULL");
    else add_action(x);
    add("]");
}

static void on_result(AppData* a, EditorTab* tab, const JsonValue* result, gboolean utf8, gpointer data) {
    (void)a;
    gchar* json = result != NULL ? json_value_to_json(result) : g_strdup("NULL");
    add("[result t%d d%d u%d %s]", tab_no(tab), GPOINTER_TO_INT(data), utf8, json);
    g_free(json);
}

static gint awaited_destroy; /* the data of a request of a tab closed, 0: none */

static void on_destroy(gpointer data) {
    add("[destroy d%d]", GPOINTER_TO_INT(data));
    if (GPOINTER_TO_INT(data) == awaited_destroy) awaited_destroy = 0;
}

static gchar* params_json(AppData* a, EditorTab* tab, const gchar* path, gboolean utf8, gpointer data) {
    add("[params t%d d%d %s u%d a%d]", tab_no(tab), GPOINTER_TO_INT(data), path, utf8, a == app);
    if (GPOINTER_TO_INT(data) % 5 == 0) return NULL;
    return g_strdup_printf("{\"textDocument\":{\"uri\":\"file://%s\"},\"n\":%d}", path, GPOINTER_TO_INT(data));
}

static void on_barrier(AppData* a, EditorTab* tab, const JsonValue* result, gboolean utf8, gpointer data) {
    (void)a;
    (void)tab;
    (void)result;
    (void)utf8;
    (void)data;
    pending_barriers--;
}

static gchar* barrier_params(AppData* a, EditorTab* tab, const gchar* path, gboolean utf8, gpointer data) {
    (void)a;
    (void)tab;
    (void)path;
    (void)utf8;
    (void)data;
    return g_strdup("{}");
}

/* ---- the world ---- */

static void spin_until_barriers(void) {
    gint64 end = g_get_monotonic_time() + 20 * G_USEC_PER_SEC;
    while (pending_barriers > 0 && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(500);
    }
    if (pending_barriers > 0) add("[barrier timeout]");
    pending_barriers = 0;
}

static gboolean has_server(EditorTab* t) {
    return g_str_has_suffix(t->path, ".c") || g_str_has_suffix(t->path, ".py");
}

/* Every open tab of a server: everything before answered */
static gchar* diag_state(EditorTab* t);
static gchar* format_diags(GPtrArray* d);

static void barrier_all(void) {
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        if (!has_server(t)) continue;
        pending_barriers++;
        if (CALL(code_intel_request)(app, t, CODE_INTEL_START, NULL, "zz/barrier", barrier_params, on_barrier, NULL,
                                     NULL) <= 0) {
            pending_barriers--;
        }
        spin_until_barriers();
    }
    /* the files a command's edit wrote, the tabs it changed */
    for (gint i = 0; i < 20; i++) g_main_context_iteration(NULL, FALSE);
}

static const gchar* const LINES[] = {"int main(void) {", "    return f(1, 2);", "}", "été = 1;", "\tx = \"Ω\";",
                                     "s = \"\xf0\x9f\x98\x80\" + v;", "", "def f(a, b):", "{\"a\": [1, 2}",
                                     "key: [value", "// comment été"};

static gchar* random_text(void) {
    GString* s = g_string_new(NULL);
    gint n = gtk_side_pick(7);
    for (gint i = 0; i < n; i++) {
        g_string_append(s, GTK_SIDE_SOME(LINES));
        if (i < n - 1 || gtk_side_pick(3) != 0) g_string_append_c(s, '\n');
    }
    return g_string_free(s, FALSE);
}

static EditorTab* open_tab(const gchar* name) {
    if (n_tabs >= MAX_TABS) return NULL;
    /* One tab of a file: two buffers of a document sent under its uri, and
     * their checks, race (which one the server or the checker saw last);
     * a command's edit computed on one buffer and applied to the other may
     * fall inside a character, an assertion of GTK (code_edits, both
     * sides) */
    for (GList* l = app->editors; l != NULL; l = l->next) {
        gchar* b = g_path_get_basename(((EditorTab*)l->data)->path);
        const gchar* slash = strrchr(name, '/');
        gboolean same = strcmp(b, slash != NULL ? slash + 1 : name) == 0;
        g_free(b);
        if (same) return NULL;
    }
    EditorTab* t = g_new0(EditorTab, 1);
    t->app = app;
    t->path = gtk_side_pick(10) == 0 ? g_strdup_printf("%s/./%s", project, name) : g_build_filename(project, name, NULL);
    t->buffer = gtk_text_buffer_new(NULL);
    gchar* text = NULL;
    if (gtk_side_pick(3) == 0 || !g_file_get_contents(t->path, &text, NULL, NULL)) {
        g_free(text);
        text = random_text();
    }
    gtk_text_buffer_set_text(t->buffer, text, -1);
    g_free(text);
    tabs[n_tabs++] = t;
    if (gtk_side_pick(6) != 0) app->editors = g_list_append(app->editors, t);
    CALL(code_intel_attach)(app, t);
    if (!is_open(t)) app->editors = g_list_append(app->editors, t);
    add("[open t%d %s]", tab_no(t), t->path);
    return t;
}

static gboolean has_server(EditorTab* t);

/* a random open tab, mostly one of a server (NULL: none) */
static EditorTab* some_tab(void) {
    guint n = g_list_length(app->editors);
    if (n == 0) return NULL;
    EditorTab* t = g_list_nth_data(app->editors, (guint)gtk_side_pick((gint)n));
    for (gint tries = 0; tries < 3 && !has_server(t) && gtk_side_pick(4) != 0; tries++) {
        t = g_list_nth_data(app->editors, (guint)gtk_side_pick((gint)n));
    }
    return t;
}

/* a file to open, mostly one of a server */
static const gchar* some_file(void) {
    static const gchar* const WEIGHTED[] = {"main.c",    "main.c", "main.c",    "util.c",   "util.c",       "sub/lib.c",
                                            "script.py", "script.py", "data.json", "notes.txt", "sub/conf.yaml"};
    return GTK_SIDE_SOME(WEIGHTED);
}

/* index moved to the start of its character in the line of path (an open
 * tab's text, else the file's): a byte column inside a character is a
 * server's bug, the C keeps it (an abort of GTK once a tag or the cursor
 * is put there), the Rust moves it to the character's start */
static gint char_start(const gchar* path, gint line, gint index) {
    gchar* text = NULL;
    for (GList* l = app->editors; l != NULL && text == NULL; l = l->next) {
        EditorTab* t = l->data;
        gchar* a = g_canonicalize_filename(t->path, NULL);
        gchar* b = g_canonicalize_filename(path, NULL);
        if (strcmp(a, b) == 0) {
            GtkTextIter s, e;
            gtk_text_buffer_get_bounds(t->buffer, &s, &e);
            text = gtk_text_buffer_get_text(t->buffer, &s, &e, TRUE);
        }
        g_free(a);
        g_free(b);
    }
    if (text == NULL && !g_file_get_contents(path, &text, NULL, NULL)) return index;
    gchar** lines = g_strsplit(text, "\n", -1);
    if (line >= 0 && line < (gint)g_strv_length(lines)) {
        const gchar* l = lines[line];
        gint len = (gint)strlen(l);
        while (index > 0 && index < len && (l[index] & 0xC0) == 0x80) index--;
    }
    g_strfreev(lines);
    g_free(text);
    return index;
}

static void line_index(EditorTab* t, gint* line, gint* index) {
    gint lines = gtk_text_buffer_get_line_count(t->buffer);
    *line = gtk_side_pick(lines + 1) - (gtk_side_pick(20) == 0 ? 1 : 0);
    *index = gtk_side_pick(24);
}

static void edit(EditorTab* t) {
    GtkTextIter a, b;
    gint chars = gtk_text_buffer_get_char_count(t->buffer);
    gtk_text_buffer_get_iter_at_offset(t->buffer, &a, gtk_side_pick(chars + 1));
    if (gtk_side_pick(3) == 0 && chars > 0) {
        gtk_text_buffer_get_iter_at_offset(t->buffer, &b, gtk_side_pick(chars + 1));
        gtk_text_buffer_delete(t->buffer, &a, &b);
    } else {
        static const gchar* const BITS[] = {"x", "\n", "é", "\xf0\x9f\x98\x80", "f(a, ", "\t", "}\n{"};
        gtk_text_buffer_insert(t->buffer, &a, GTK_SIDE_SOME(BITS), -1);
    }
}

static gchar* diag_state(EditorTab* t) {
    gchar* canon = g_canonicalize_filename(t->path, NULL);
    GPtrArray* d = code_diag_file(app, canon);
    gchar* out = format_diags(d);
    if (d != NULL) g_ptr_array_unref(d);
    g_free(canon);
    return out;
}

static gchar* format_diags(GPtrArray* d) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; d != NULL && i < d->len; i++) {
        LspDiagnostic* x = g_ptr_array_index(d, i);
        g_string_append_printf(s, " (%d:%d-%d:%d s%d %s %s)", x->line, x->column, x->end_line, x->end_column, x->severity,
                               x->message, x->source ? x->source : "-");
    }
    return g_string_free(s, FALSE);
}

/* The built-in checker's diagnostics of every tab without a server what
 * it finds in the tab's text now (its check done on a worker after the
 * sync timer: its result comes when it comes on a loaded machine), 4 s at
 * most */
static void wait_lint(void) {
    gint64 cap = g_get_monotonic_time() + 4 * G_USEC_PER_SEC;
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        if (has_server(t) || code_lint_source_name(t->path) == NULL) continue;
        gchar* canon = g_canonicalize_filename(t->path, NULL);
        GtkTextIter a, b;
        gtk_text_buffer_get_bounds(t->buffer, &a, &b);
        gchar* text = gtk_text_buffer_get_text(t->buffer, &a, &b, TRUE);
        GPtrArray* d = code_lint_check(canon, text, strlen(text));
        gchar* want = format_diags(d);
        if (d != NULL) g_ptr_array_unref(d);
        g_free(text);
        g_free(canon);
        for (;;) {
            gchar* now = diag_state(t);
            gboolean same = strcmp(now, want) == 0;
            g_free(now);
            if (same || g_get_monotonic_time() >= cap) break;
            gtk_side_wait(NULL, 20);
        }
        g_free(want);
    }
}

static void queries(EditorTab* t) {
    if (!has_server(t)) wait_lint();
    static const gchar* const PROVIDERS[] = {NULL, "hoverProvider", "foldingRangeProvider", "renameProvider",
                                             "nothingProvider"};
    for (gint w = 0; w < 3; w++) {
        const gchar* p = GTK_SIDE_SOME(PROVIDERS);
        add("[provides %d %s %d]", w, p ? p : "NULL", CALL(code_intel_provides)(app, t, w, p));
    }
    add("[supports %d %d %d rename %d utf8 %d]", CALL(code_intel_supports)(app, t, CODE_INTEL_FORMAT),
        CALL(code_intel_supports)(app, t, CODE_INTEL_FORMAT_RANGE), CALL(code_intel_supports)(app, t, CODE_INTEL_CODE_ACTIONS),
        CALL(code_intel_supports_rename)(app, t), CALL(code_intel_utf8_positions)(app, t));
    const gchar* ct = CALL(code_intel_completion_triggers)(app, t);
    add("[triggers %s %s]", CALL(code_intel_signature_triggers)(app, t), ct ? ct : "NULL");
    gchar* label = CALL(code_intel_server_label)(app, t);
    guint e = 9, w = 9;
    gchar* status = CALL(code_intel_server_status)(app, t, &e, &w);
    add("[label %s status %s %u %u]", label ? label : "NULL", status ? status : "NULL", e, w);
    g_free(label);
    g_free(status);
}

static gint step_data;

static void step(void) {
    EditorTab* t = some_tab();
    gint d = ++step_data;
    gpointer data = GINT_TO_POINTER(d);
    gint line = 0, index = 0;
    if (t != NULL) line_index(t, &line, &index);
    gint op = gtk_side_pick(26);
    if (t == NULL && op < 22) op = 22;
    switch (op) {
        case 0:
        case 1: edit(t); add("[edit t%d]", tab_no(t)); break;
        case 2:
        case 3: {
            gboolean decl = gtk_side_pick(2);
            add("[definition %d -> %d]", decl, CALL(code_intel_definition)(app, t, line, index, decl, on_locations, data));
            break;
        }
        case 4: add("[references -> %d]", CALL(code_intel_references)(app, t, line, index, on_locations, data)); break;
        case 5: add("[hover -> %d]", CALL(code_intel_hover)(app, t, line, index, on_text, data)); break;
        case 6: add("[signature -> %d]", CALL(code_intel_signature)(app, t, line, index, on_signature, data)); break;
        case 7: add("[symbols -> %d]", CALL(code_intel_document_symbols)(app, t, on_symbols, data)); break;
        case 8: {
            static const gchar* const Q[] = {NULL, "", "ma", "été"};
            gint64 id = CALL(code_intel_workspace_symbols)(app, t, GTK_SIDE_SOME(Q), on_symbols, data);
            add("[workspace -> %d]", id > 0);
            if (gtk_side_pick(3) == 0) CALL(code_intel_cancel)(app, t, id);
            break;
        }
        case 9: {
            static const gchar* const TRIG[] = {NULL, ".", "("};
            gint64 id = CALL(code_intel_completion)(app, t, line, index, GTK_SIDE_SOME(TRIG), on_completion, data);
            add("[completion -> %d]", id > 0);
            if (gtk_side_pick(3) == 0) CALL(code_intel_cancel)(app, t, id + gtk_side_pick(2));
            break;
        }
        case 10:
            add("[prepare -> %d]", CALL(code_intel_prepare_rename)(app, t, line, index, on_prepare, data));
            break;
        case 11:
            add("[rename -> %d]",
                CALL(code_intel_rename)(app, t, line, index, gtk_side_pick(5) == 0 ? NULL : "nouveau", on_rename, data));
            break;
        case 12: {
            static const gchar* const PROVIDERS[] = {NULL, "hoverProvider", "foldingRangeProvider"};
            static const gchar* const METHODS[] = {NULL, "textDocument/foldingRange", "zz/custom"};
            gint when = gtk_side_pick(3);
            const gchar* provider = GTK_SIDE_SOME(PROVIDERS);
            const gchar* method = GTK_SIDE_SOME(METHODS);
            gboolean no_params = gtk_side_pick(8) == 0;
            gboolean destroy = gtk_side_pick(4) != 0;
            gint64 id = CALL(code_intel_request)(app, t, when, provider, method,
                                                 no_params ? NULL : params_json, on_result, data,
                                                 destroy ? on_destroy : NULL);
            add("[request %d -> %d]", when, id > 0);
            if (gtk_side_pick(4) == 0) CALL(code_intel_cancel)(app, t, id);
            if (gtk_side_pick(6) == 0 && id > 0) { /* closed before the answer */
                gchar* done = g_strdup_printf("[destroy d%d]", GPOINTER_TO_INT(data));
                if (destroy && strstr(ev->str, done) == NULL) awaited_destroy = GPOINTER_TO_INT(data);
                g_free(done);
                CALL(code_intel_detach)(app, t);
                app->editors = g_list_remove(app->editors, t);
                add("[closed t%d]", tab_no(t));
                /* its answer (no other tab may ask the server again):
                 * only the destroy call */
                gint64 cap = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
                while (awaited_destroy != 0 && g_get_monotonic_time() < cap) {
                    if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
                }
                awaited_destroy = 0;
            }
            break;
        }
        case 13: {
            /* the columns of open, closed and missing files */
            gchar* path = gtk_side_pick(4) == 0 ? g_build_filename(project, "gone.c", NULL)
                                                : g_build_filename(project, FILES[gtk_side_pick(N_FILES)], NULL);
            gboolean utf8 = gtk_side_pick(2);
            if (utf8) index = char_start(path, line, index);
            add("[columns %s %d:%d u%d -> %d %d]", path, line, index, utf8,
                CALL(code_intel_server_column)(app, path, line, index, utf8),
                CALL(code_intel_byte_index)(app, path, line, index, utf8));
            g_free(path);
            break;
        }
        case 14: {
            gboolean range = gtk_side_pick(2);
            gint l2 = 0, i2 = 0;
            line_index(t, &l2, &i2);
            add("[format %d -> %d]", range,
                CALL(code_intel_format)(app, t, range ? line : -1, index, l2, i2, 1 + gtk_side_pick(8), gtk_side_pick(2),
                                        on_edits, data));
            break;
        }
        case 15: {
            gint l2 = 0, i2 = 0;
            line_index(t, &l2, &i2);
            add("[actions -> %d]", CALL(code_intel_code_actions)(app, t, MIN(line, l2), index, MAX(line, l2), i2,
                                                                 on_actions, data));
            break;
        }
        case 16: {
            LspCodeAction x = {0};
            x.title = "t";
            x.json = gtk_side_pick(5) == 0 ? NULL : saved_action;
            add("[resolve -> %d]", CALL(code_intel_resolve_action)(app, t, gtk_side_pick(8) == 0 ? NULL : &x, on_action,
                                                                   data));
            break;
        }
        case 17:
            add("[execute -> %d]", CALL(code_intel_execute_command)(app, t, gtk_side_pick(5) == 0 ? NULL : "cmd.run",
                                                                    gtk_side_pick(2) ? "[1,\"a\"]" : NULL));
            break;
        case 18: queries(t); break;
        case 19: /* detached, attached again */
            CALL(code_intel_detach)(app, t);
            if (gtk_side_pick(2)) CALL(code_intel_attach)(app, t);
            add("[detach t%d]", tab_no(t));
            break;
        case 20: /* Org-mode for a step */
            t->mode = EDITOR_MODE_ORGMODE;
            queries(t);
            add("[org definition -> %d]", CALL(code_intel_definition)(app, t, line, index, FALSE, on_locations, data));
            t->mode = EDITOR_MODE_NOTEPAD;
            break;
        case 21: /* closed */
            CALL(code_intel_detach)(app, t);
            app->editors = g_list_remove(app->editors, t);
            add("[closed t%d]", tab_no(t));
            break;
        case 22:
        case 23: open_tab(some_file()); break;
        case 24: { /* shut down: the queries while a server starts */
            CALL(code_intel_shutdown)(app);
            add("[shutdown]");
            if (t != NULL && gtk_side_pick(2)) {
                add("[symbols -> %d]", CALL(code_intel_document_symbols)(app, t, on_symbols, data));
                queries(t);
            }
            break;
        }
        case 25: { /* a wait: timers, the built-in checker */
            gtk_side_wait(NULL, 750);
            barrier_all();
            wait_lint();
            for (GList* l = app->editors; l != NULL; l = l->next) {
                EditorTab* x = l->data;
                gchar* label = CALL(code_intel_server_label)(app, x);
                gchar* diags = diag_state(x);
                add("[after wait t%d %s%s]", tab_no(x), label ? label : "NULL", diags);
                g_free(label);
                g_free(diags);
            }
            break;
        }
    }
    barrier_all();
    /* the servers' files' diagnostics */
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* x = l->data;
        if (!has_server(x)) continue;
        gchar* diags = diag_state(x);
        if (diags[0] != '\0') add("[diags t%d%s]", tab_no(x), diags);
        g_free(diags);
    }
}

static void write_file(const gchar* path, const gchar* text) {
    gchar* tmp = g_strconcat(path, ".tmp", NULL);
    g_file_set_contents(tmp, text, -1, NULL);
    g_rename(tmp, path);
    g_free(tmp);
}

static gchar* random_caps(gboolean c) {
    GString* s = g_string_new("{");
    static const gchar* const ENC[] = {NULL, "utf-8", "utf-16"};
    const gchar* enc = GTK_SIDE_SOME(ENC);
    if (enc != NULL) g_string_append_printf(s, "\"positionEncoding\":\"%s\",", enc);
    static const gchar* const SIMPLE[] = {"definitionProvider",         "declarationProvider",  "referencesProvider",
                                          "hoverProvider",              "documentSymbolProvider",
                                          "workspaceSymbolProvider",    "documentFormattingProvider",
                                          "documentRangeFormattingProvider", "foldingRangeProvider"};
    for (guint i = 0; i < G_N_ELEMENTS(SIMPLE); i++) {
        if (gtk_side_pick(4) != 0) g_string_append_printf(s, "\"%s\":%s,", SIMPLE[i], gtk_side_pick(4) ? "true" : "{}");
    }
    if (gtk_side_pick(4) != 0) g_string_append_printf(s, "\"signatureHelpProvider\":{\"triggerCharacters\":[%s]},",
                                                      gtk_side_pick(2) ? "\"(\",\",\"" : "");
    if (gtk_side_pick(4) != 0) g_string_append_printf(s, "\"completionProvider\":{\"triggerCharacters\":[%s]},",
                                                      gtk_side_pick(2) ? "\".\",\">\"" : "");
    if (gtk_side_pick(4) != 0) g_string_append_printf(s, "\"renameProvider\":%s,",
                                                      gtk_side_pick(2) ? "true" : "{\"prepareProvider\":true}");
    if (gtk_side_pick(4) != 0) g_string_append_printf(s, "\"codeActionProvider\":%s,",
                                                      gtk_side_pick(2) ? "true" : "{\"resolveProvider\":true}");
    if (gtk_side_pick(3) != 0) g_string_append(s, "\"executeCommandProvider\":{\"commands\":[\"cmd.run\"]},");
    if (gtk_side_pick(2) != 0) g_string_append_printf(s, "\"serverInfo\":\"%s\",", c ? "fakec" : "fakepy");
    gint fail = gtk_side_pick(14);
    if (fail == 0) g_string_append(s, "\"fail\":\"error\",");
    if (fail == 1) g_string_append(s, "\"fail\":\"exit\",");
    if (s->str[s->len - 1] == ',') g_string_truncate(s, s->len - 1);
    g_string_append(s, "}");
    return g_string_free(s, FALSE);
}

static gint by_name(gconstpointer a, gconstpointer b) {
    return g_strcmp0(*(const gchar* const*)a, *(const gchar* const*)b);
}

/* The servers' logs, runs of didChange of a document as their last one */
static void record_logs(guint round) {
    GDir* dir = g_dir_open(base, 0, NULL);
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    const gchar* name;
    while (dir != NULL && (name = g_dir_read_name(dir)) != NULL) {
        if (g_str_has_prefix(name, "log-")) g_ptr_array_add(names, g_strdup(name));
    }
    if (dir != NULL) g_dir_close(dir);
    g_ptr_array_sort(names, by_name);
    for (guint i = 0; i < names->len; i++) {
        gchar* path = g_build_filename(base, g_ptr_array_index(names, i), NULL);
        gchar* text = NULL;
        g_file_get_contents(path, &text, NULL, NULL);
        g_unlink(path);
        gchar** lines = g_strsplit(text != NULL ? text : "", "\n", -1);
        GString* out = g_string_new(NULL);
        GString* answers = g_string_new(NULL);
        /* uri -> its didChange texts, in their order, the same twice in a row
         * as one */
        GHashTable* changes = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
        GHashTable* last = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_free);
        for (gint k = 0; lines[k] != NULL; k++) {
            const gchar* l = lines[k];
            if (strstr(l, "\"method\": \"textDocument/didChange\"") != NULL) {
                const gchar* u = strstr(l, "\"uri\": \"");
                gchar* uri = u != NULL ? g_strndup(u, strcspn(u + 8, "\"") + 8) : g_strdup("?");
                const gchar* c = strstr(l, "\"contentChanges\": ");
                gchar* change = g_strndup(c != NULL ? c : l, c != NULL && u != NULL && u > c ? (gsize)(u - c) : strlen(c != NULL ? c : l));
                if (g_strcmp0(g_hash_table_lookup(last, uri), change) != 0) {
                    GString* list = g_hash_table_lookup(changes, uri);
                    if (list == NULL) {
                        list = g_string_new(NULL);
                        g_hash_table_insert(changes, g_strdup(uri), list);
                    }
                    g_string_append_printf(list, " %s\n", change);
                    g_hash_table_insert(last, g_strdup(uri), change);
                } else {
                    g_free(change);
                }
                g_free(uri);
            } else if (l[0] == '{' && strstr(l, "\"method\": ") == NULL) {
                /* The client's answers to the server's requests: in their
                 * order, apart (sent when the client reads the request,
                 * before or after its next request: a race of the run) */
                g_string_append(answers, l);
                g_string_append_c(answers, '\n');
            } else if (l[0] != '\0') {
                g_string_append(out, l);
                g_string_append_c(out, '\n');
            }
        }
        /* The changes apart, by document: a sync timer sends a document
         * when its 600 ms are over, before or after the next request on a
         * loaded machine */
        GList* uris = g_list_sort(g_hash_table_get_keys(changes), (GCompareFunc)g_strcmp0);
        for (GList* u = uris; u != NULL; u = u->next) {
            GString* list = g_hash_table_lookup(changes, u->data);
            g_string_append_printf(out, "changes of %s:\n%s", (gchar*)u->data, list->str);
            g_string_free(list, TRUE);
        }
        g_list_free(uris);
        g_hash_table_destroy(changes);
        g_hash_table_destroy(last);
        g_string_append_printf(out, "answers:\n%s", answers->str);
        g_string_free(answers, TRUE);
        gchar* label = g_strdup_printf("round %u log %s", round, (gchar*)g_ptr_array_index(names, i));
        gchar* p = plain(out->str);
        gtk_side_record(label, p);
        g_free(p);
        g_free(label);
        g_string_free(out, TRUE);
        g_strfreev(lines);
        g_free(text);
        g_free(path);
    }
    g_ptr_array_unref(names);
}

static void run(guint rounds) {
    base = g_strdup_printf("%s/side%d-files", gtk_side_dir, gtk_side_me);
    project = g_build_filename(base, "proj", NULL);
    gchar* sub = g_build_filename(project, "sub", NULL);
    g_mkdir_with_parents(sub, 0700);
    g_free(sub);
    g_setenv("FAKE_LSP_DIR", base, TRUE);
    /* lsp.ini (the same for both sides: the folder comes from the
     * environment) */
    gchar* bin = g_build_filename(gtk_side_dir, "fakels", NULL);
    gchar* cwd = g_get_current_dir();
    gchar* script = g_strdup_printf("#!/bin/sh\nexec python3 -I %s/tools/rust_diff/fake_lsp_intel.py \"$FAKE_LSP_DIR\" \"$@\"\n",
                                    cwd);
    write_file(bin, script);
    g_chmod(bin, 0755);
    gchar* conf = g_build_filename(g_get_user_config_dir(), "lookinfiles", NULL);
    g_mkdir_with_parents(conf, 0700);
    gchar* ini = g_build_filename(conf, "lsp.ini", NULL);
    static const gchar* const KEYS[] = {"c", "cpp", "objective-c", "java", "csharp", "python", "shellscript",
                                        "javascript", "go", "rust", "lua", "ruby", "php", "perl", "kotlin", "swift",
                                        "scala", "dart", "haskell", "elixir", "erlang", "latex"};
    GString* text = g_string_new("[servers]\n");
    for (guint i = 0; i < G_N_ELEMENTS(KEYS); i++) {
        if (strcmp(KEYS[i], "c") == 0) g_string_append_printf(text, "c=%s c\n", bin);
        else if (strcmp(KEYS[i], "python") == 0) g_string_append_printf(text, "python=%s py\n", bin);
        else g_string_append_printf(text, "%s=none\n", KEYS[i]);
    }
    write_file(ini, text->str);
    g_string_free(text, TRUE);
    ev = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        gchar* seed = g_strdup_printf("%d", gtk_side_pick(1 << 30));
        gchar* p = g_build_filename(base, "seed", NULL);
        write_file(p, seed);
        g_free(p);
        g_free(seed);
        for (gint k = 0; k < 2; k++) {
            gchar* caps = random_caps(k == 0);
            gchar* path = g_build_filename(base, k == 0 ? "caps-c.json" : "caps-py.json", NULL);
            write_file(path, caps);
            add("[caps %s]", caps);
            g_free(path);
            g_free(caps);
        }
        for (guint i = 0; i < N_FILES; i++) {
            gchar* path = g_build_filename(project, FILES[i], NULL);
            gchar* t = random_text();
            write_file(path, t);
            g_free(t);
            g_free(path);
        }
        gchar* gone = g_build_filename(project, "gone.c", NULL);
        g_unlink(gone);
        g_free(gone);
        app = g_new0(AppData, 1);
        n_tabs = 0;
        step_data = 0;
        g_clear_pointer(&saved_action, g_free);
        gint n = 1 + gtk_side_pick(4);
        for (gint i = 0; i < n; i++) open_tab(some_file());
        barrier_all();
        gchar* label = g_strdup_printf("round %u open", round);
        gtk_side_record(label, ev->str);
        g_free(label);
        g_string_truncate(ev, 0);
        gint steps = 8 + gtk_side_pick(16);
        for (gint s = 0; s < steps; s++) {
            step();
            label = g_strdup_printf("round %u step %d", round, s);
            gtk_side_record(label, ev->str);
            g_free(label);
            g_string_truncate(ev, 0);
        }
        /* The sync timers of the last edits fired first (a didChange after
         * the last barrier or not: the run's timing) */
        gtk_side_wait(NULL, 750);
        barrier_all();
        record_logs(round);
        for (GList* l = app->editors; l != NULL; l = l->next) CALL(code_intel_detach)(app, l->data);
        g_list_free(app->editors);
        app->editors = NULL;
        CALL(code_intel_shutdown)(app);
        code_diag_shutdown(app);
        for (guint i = 0; i < n_tabs; i++) {
            g_object_unref(tabs[i]->buffer);
            g_free(tabs[i]->path);
            g_free(tabs[i]);
        }
        /* the servers told to go: their last lines not compared */
        gtk_side_wait(NULL, 30);
        GDir* dir = g_dir_open(base, 0, NULL);
        const gchar* name;
        while (dir != NULL && (name = g_dir_read_name(dir)) != NULL) {
            if (g_str_has_prefix(name, "log-")) {
                gchar* path = g_build_filename(base, name, NULL);
                g_unlink(path);
                g_free(path);
            }
        }
        if (dir != NULL) g_dir_close(dir);
        app = NULL; /* not freed: a check of the built-in checker may still come back to it */
    }
    g_free(ini);
    g_free(conf);
    g_free(script);
    g_free(cwd);
    g_free(bin);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_intel", run);
}
