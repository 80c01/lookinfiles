/* Differential test of code_outline: the C of HEAD (c_ prefix) and the
 * Rust port, side by side on the same random sequences.
 *
 * Four tabs (C, Python, Markdown, LaTeX, plain text or no path) with random
 * text, open or closed, some in another workspace; the language server is
 * a fake (code_intel_document_symbols() wrapped: no server, or a request
 * kept and answered at a later step with symbols, none or a failure; a
 * request of a closed tab is dropped, as code_intel does) and
 * code_intel_server_label() too. Steps: collect (with or without a
 * cancellable and a destroy, sometimes without app), a server answer, a
 * cancellable cancelled, a tab closed / moved to another workspace /
 * reopened, its text changed, the server wait run out. Compared after each
 * step: the answers (tab, source, entries) and the destroys of the round.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=code_intel_document_symbols
 *   -Wl,--wrap=code_intel_server_label"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_outline.h"
#include "code/code_intel.h"
#include "code/lsp_protocol.h"
#include "gtk_side.h"

void c_code_outline_collect(AppData* app, EditorTab* tab, GCancellable* cancellable, CodeOutlineFunc func,
                            gpointer data, GDestroyNotify destroy);
gboolean c_code_outline_supported(EditorTab* tab);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define N_TABS 4
static GString* events;
static guint round_no;
static gboolean server_on;
static const gchar* server_label;

typedef struct {
    CodeIntelSymbolsFunc func;
    gpointer data;
    EditorTab* tab;
} Pending;
static GPtrArray* pending; /* Pending* */

static AppData* app;
static EditorTab* tabs[N_TABS];

gboolean __wrap_code_intel_document_symbols(AppData* a, EditorTab* tab, CodeIntelSymbolsFunc func, gpointer data);
gboolean __wrap_code_intel_document_symbols(AppData* a, EditorTab* tab, CodeIntelSymbolsFunc func, gpointer data) {
    (void)a;
    g_string_append_printf(events, "[server %s %d]", tab->name, server_on);
    if (!server_on) return FALSE;
    Pending* p = g_new0(Pending, 1);
    p->func = func;
    p->data = data;
    p->tab = tab;
    g_ptr_array_add(pending, p);
    return TRUE;
}

gchar* __wrap_code_intel_server_label(AppData* a, EditorTab* tab);
gchar* __wrap_code_intel_server_label(AppData* a, EditorTab* tab) {
    (void)a;
    (void)tab;
    return g_strdup(server_label);
}

typedef struct {
    guint round;
    gint id;
} Tag;

static gint tab_index(EditorTab* tab) {
    for (gint i = 0; i < N_TABS; i++) {
        if (tabs[i] == tab) return i;
    }
    return -1;
}

static void on_outline(AppData* a, EditorTab* tab, GPtrArray* entries, const gchar* source, gpointer data) {
    Tag* t = data;
    if (t->round != round_no) return; /* a wait of an earlier round run out: when is timing */
    g_string_append_printf(events, "[outline %d of tab %d (app %d) from %s:", t->id, tab_index(tab),
                           a == app, source);
    for (guint i = 0; i < entries->len; i++) {
        CodeOutlineEntry* e = g_ptr_array_index(entries, i);
        g_string_append_printf(events, " %s|%s|%s|%d|%d|%d|%d:%d", e->name, e->detail != NULL ? e->detail : "-",
                               e->container != NULL ? e->container : "-", e->kind, e->level, e->declaration, e->line,
                               e->column);
    }
    g_string_append(events, "]");
}

static void on_destroy(gpointer data) {
    Tag* t = data;
    if (t->round == round_no) g_string_append_printf(events, "[destroy %d]", t->id);
    g_free(t);
}

static const gchar* const C_TEXTS[] = {
    "#define MAX 3\nstruct node { int v; };\nint count(void);\nint main(void) {\n    return 0;\n}\n",
    "static int a;\nvoid f(void) {\n}\nvoid g(int x) {\n}\n",
    "",
    "typedef enum { A, B } letter;\nunion u { int i; };\n",
};
static const gchar* const PY_TEXTS[] = {"class Tool:\n    def run(self):\n        pass\n\ndef main():\n    pass\n",
                                        "x = 1\n", "def é():\n    pass\n"};
static const gchar* const MD_TEXTS[] = {"# Title\n\ntext\n\n## Part\n\n```\n# not\n```\nSub\n===\n", "no heading\n",
                                        "---\ntitle: x\n---\n# A\n### C\n## B\n"};
static const gchar* const TEX_TEXTS[] = {"\\section{Intro}\n\\label{sec:intro}\n\\subsection{More}\n\\begin{figure}\n\\end{figure}\n",
                                         "plain\n"};
static const gchar* const PATHS[] = {"/p/a.c", "/p/tool.py", "/p/README.md", "/p/paper.tex", "/p/notes.txt", NULL,
                                     "/p/b.h", "/p/a.c", "/p/b.h", "/p/a.c"};

static void set_tab(EditorTab* tab) {
    gint k = gtk_side_pick(G_N_ELEMENTS(PATHS));
    g_free(tab->path);
    g_free(tab->name);
    tab->path = g_strdup(PATHS[k]);
    tab->name = PATHS[k] != NULL ? g_path_get_basename(PATHS[k]) : g_strdup(gtk_side_pick(2) ? "notes.md" : "untitled");
    tab->mode = gtk_side_pick(10) == 0 ? EDITOR_MODE_ORGMODE : EDITOR_MODE_NOTEPAD;
    const gchar* text;
    switch (k) {
    case 0: case 6: case 7: case 8: case 9: text = GTK_SIDE_SOME(C_TEXTS); break;
    case 1: text = GTK_SIDE_SOME(PY_TEXTS); break;
    case 2: text = GTK_SIDE_SOME(MD_TEXTS); break;
    case 3: text = GTK_SIDE_SOME(TEX_TEXTS); break;
    default: text = gtk_side_pick(2) ? GTK_SIDE_SOME(MD_TEXTS) : GTK_SIDE_SOME(C_TEXTS); break;
    }
    if (tab->buffer == NULL) tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(tab->buffer, text, -1);
}

static GPtrArray* server_symbols(void) {
    gint what = gtk_side_pick(5);
    if (what == 0) return NULL;
    GPtrArray* out = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_symbol_free);
    if (what == 1) return out; /* none */
    static const gchar* const NAMES[] = {"main", "Node", "run", "x", "<b>"};
    static const gchar* const MORE[] = {NULL, NULL, "int ()", "Node"};
    gint n = 1 + gtk_side_pick(6);
    for (gint i = 0; i < n; i++) {
        LspSymbol* s = g_new0(LspSymbol, 1);
        s->name = g_strdup(GTK_SIDE_SOME(NAMES));
        s->detail = g_strdup(GTK_SIDE_SOME(MORE));
        s->container = g_strdup(GTK_SIDE_SOME(MORE));
        s->kind = gtk_side_pick(CODE_SYM_N_KINDS);
        s->line = gtk_side_pick(4) == 0 ? 3 : gtk_side_pick(20);
        s->column = gtk_side_pick(3) == 0 ? 2 : gtk_side_pick(9);
        g_ptr_array_add(out, s);
    }
    return out;
}

static gboolean in_editors(EditorTab* tab) {
    return g_list_find(app->editors, tab) != NULL;
}

/* A few turns of the main loop: the scans of the worker answer */
static void settle(void) {
    gtk_side_wait(NULL, 40);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    pending = g_ptr_array_new_with_free_func(g_free);
    app = g_new0(AppData, 1);
    app->num_workspaces = 3;
    /* The tabs live for the whole run: a late timeout of a round may still read one */
    for (gint i = 0; i < N_TABS; i++) {
        tabs[i] = g_new0(EditorTab, 1);
        tabs[i]->app = app;
    }
    GPtrArray* cancels = g_ptr_array_new_with_free_func(g_object_unref);
    for (round_no = 1; round_no <= rounds; round_no++) {
        g_list_free(app->editors);
        app->editors = NULL;
        for (gint w = 0; w < 3; w++) {
            g_list_free(app->workspaces[w].editors);
            app->workspaces[w].editors = NULL;
        }
        app->current_ws = gtk_side_pick(3);
        for (gint i = 0; i < N_TABS; i++) {
            set_tab(tabs[i]);
            if (gtk_side_pick(4) != 0) app->editors = g_list_append(app->editors, tabs[i]);
        }
        server_on = gtk_side_pick(3) != 0;
        server_label = gtk_side_pick(3) == 0 ? NULL : "clangd: 1 error";
        g_ptr_array_set_size(pending, 0);
        g_ptr_array_set_size(cancels, 0);
        gint next_id = 0;
        GString* s = g_string_new(NULL);
        gint steps = 3 + gtk_side_pick(12);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            g_string_truncate(events, 0);
            gint what = gtk_side_pick(18);
            switch (what) {
            case 0: case 1: case 2: case 12: case 13: {
                EditorTab* tab = gtk_side_pick(12) == 0 ? NULL : tabs[gtk_side_pick(N_TABS)];
                gboolean with_app = gtk_side_pick(12) != 0;
                GCancellable* c = gtk_side_pick(2) ? g_cancellable_new() : NULL;
                if (c != NULL) g_ptr_array_add(cancels, c);
                gboolean with_destroy = gtk_side_pick(3) != 0;
                Tag* t = g_new0(Tag, 1);
                t->round = round_no;
                t->id = next_id++;
                g_string_append_printf(s, "collect %d tab %d app %d cancellable %d destroy %d supported %d", t->id,
                                       tab_index(tab), with_app, c != NULL, with_destroy,
                                       CALL(code_outline_supported)(tab));
                CALL(code_outline_collect)(with_app ? app : NULL, tab, c, on_outline, t,
                                           with_destroy ? on_destroy : NULL);
                if (c != NULL && gtk_side_pick(4) == 0) { /* before the scan answers */
                    g_string_append(s, " cancelled");
                    g_cancellable_cancel(c);
                }
                if (tab != NULL && gtk_side_pick(6) == 0) { /* closed before the scan answers */
                    gint w = gtk_side_pick(4) - 1;
                    g_string_append_printf(s, " closed (%d)", w);
                    app->editors = g_list_remove(app->editors, tab);
                    if (w >= 0 && g_list_find(app->workspaces[w].editors, tab) == NULL) {
                        app->workspaces[w].editors = g_list_append(app->workspaces[w].editors, tab);
                    }
                }
                /* without destroy, t is a leak of the harness */
                break;
            }
            case 3: case 4: case 14: case 15: case 16: case 17: {
                g_string_append_printf(s, "answer of %u", pending->len);
                if (pending->len == 0) break;
                guint k = (guint)gtk_side_pick((gint)pending->len);
                Pending* p = g_ptr_array_steal_index(pending, k);
                /* code_intel drops the answer of a closed tab */
                if (in_editors(p->tab)) {
                    GPtrArray* syms = server_symbols();
                    g_string_append_printf(s, " %u: %d symbols", k, syms != NULL ? (gint)syms->len : -1);
                    p->func(app, p->tab, syms, p->data);
                    if (syms != NULL) g_ptr_array_unref(syms);
                } else {
                    g_string_append_printf(s, " %u: dropped", k);
                }
                g_free(p);
                break;
            }
            case 5: {
                g_string_append_printf(s, "cancel of %u", cancels->len);
                if (cancels->len > 0) g_cancellable_cancel(g_ptr_array_index(cancels, gtk_side_pick((gint)cancels->len)));
                break;
            }
            case 6: {
                gint k = gtk_side_pick(N_TABS);
                gint where = gtk_side_pick(3);
                g_string_append_printf(s, "close tab %d (%d)", k, where);
                app->editors = g_list_remove(app->editors, tabs[k]);
                for (gint w = 0; w < 3; w++) {
                    app->workspaces[w].editors = g_list_remove(app->workspaces[w].editors, tabs[k]);
                }
                if (where > 0) { /* in a workspace: the current one's list does not count */
                    gint w = gtk_side_pick(3);
                    app->workspaces[w].editors = g_list_append(app->workspaces[w].editors, tabs[k]);
                }
                break;
            }
            case 7: {
                gint k = gtk_side_pick(N_TABS);
                g_string_append_printf(s, "open tab %d", k);
                if (!in_editors(tabs[k])) app->editors = g_list_append(app->editors, tabs[k]);
                break;
            }
            case 8: {
                gint k = gtk_side_pick(N_TABS);
                g_string_append_printf(s, "text of tab %d", k);
                gtk_text_buffer_set_text(tabs[k]->buffer, gtk_side_pick(2) ? GTK_SIDE_SOME(MD_TEXTS) : GTK_SIDE_SOME(C_TEXTS), -1);
                break;
            }
            case 9:
                server_on = !server_on;
                g_string_append_printf(s, "server %d", server_on);
                break;
            case 10:
                if (gtk_side_pick(3) != 0) {
                    g_string_append(s, "server wait over");
                    gtk_side_wait(NULL, 2650);
                } else {
                    g_string_append(s, "idle");
                }
                break;
            default:
                app->current_ws = gtk_side_pick(3);
                g_string_append_printf(s, "workspace %d", app->current_ws);
                break;
            }
            settle();
            g_string_append_printf(s, "\nevents %s\n", events->str);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round_no, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        /* The requests left: their tabs closed, their cancellables cancelled */
        for (guint k = 0; k < cancels->len; k++) g_cancellable_cancel(g_ptr_array_index(cancels, k));
    }
    /* The waits of the last round run out with nothing open */
    g_list_free(app->editors);
    app->editors = NULL;
    for (gint w = 0; w < 3; w++) {
        g_list_free(app->workspaces[w].editors);
        app->workspaces[w].editors = NULL;
    }
    gtk_side_wait(NULL, 2700);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_outline", run);
}
