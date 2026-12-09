/* Differential test of code_diag: the C of HEAD (c_ prefix) and the Rust
 * port, side by side on the same random sequences.
 *
 * Three files open in tabs (one twice: a split, the same buffer) and one
 * closed, with random text (ASCII and multi-byte, empty lines, no final
 * newline); editor_find_tab() is a fake (wrapped: the tab of the canonical
 * path). Steps: a server's diagnostics stored (random ranges, in and out
 * of the text, empty, on line ends, every severity, sources, messages
 * with Markdown characters and line breaks; with the buffer, without, or
 * NULL diagnostics; twins at the same place; columns at a character's
 * start: GTK aborts on one inside a character, in C as in Rust),
 * forgotten, a task's messages set (character columns, paths with "."
 * and "..", relative ones, none), underlines applied again,
 * the text changed, a reset (shutdown). Queries after each step (their
 * positions often at a diagnostic of the tab: start, end, around): known,
 * the file's list, at, line, all, step forward and back, count. Compared
 * after each step: the answers, the tags of the buffers (ranges and
 * priorities) and the events emitted.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=editor_find_tab"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_diag.h"
#include "core/app_events.h"
#include "gtk_side.h"

#include <string.h>

void c_code_diag_entry_free(CodeDiagEntry* entry);
void c_code_diag_store(AppData* app, const gchar* path, GtkTextBuffer* buffer, GPtrArray* diags);
void c_code_diag_forget(AppData* app, const gchar* path);
gboolean c_code_diag_known(AppData* app, const gchar* path);
void c_code_diag_apply_buffer(AppData* app, GtkTextBuffer* buf, const gchar* path);
GPtrArray* c_code_diag_file(AppData* app, const gchar* path);
gchar* c_code_diag_at(AppData* app, EditorTab* tab, gint line, gint index);
gchar* c_code_diag_line(AppData* app, EditorTab* tab, gint line, LspSeverity* out_severity);
GPtrArray* c_code_diag_all(AppData* app);
gboolean c_code_diag_step(AppData* app, EditorTab* tab, gint line, gint index, gboolean forward, gint* out_line,
                          gint* out_index, LspDiagnostic** out_diag);
void c_code_diag_count(AppData* app, EditorTab* tab, guint* errors, guint* warnings);
void c_code_diag_set_task(AppData* app, const GPtrArray* entries);
void c_code_diag_shutdown(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define N_TABS 4
static GString* events;
static AppData* app;
static EditorTab* tabs[N_TABS];

EditorTab* __wrap_editor_find_tab(AppData* a, const gchar* path);
EditorTab* __wrap_editor_find_tab(AppData* a, const gchar* path) {
    if (a == NULL || path == NULL) return NULL;
    gchar* want = g_canonicalize_filename(path, NULL);
    EditorTab* found = NULL;
    for (GList* l = a->editors; l != NULL && found == NULL; l = l->next) {
        EditorTab* t = l->data;
        if (t->path != NULL && g_strcmp0(t->path, want) == 0) found = t;
    }
    g_free(want);
    return found;
}

static void on_status(AppData* a) {
    (void)a;
    g_string_append(events, "[status]");
}

static void on_diags(AppData* a) {
    (void)a;
    g_string_append(events, "[diagnostics]");
}

static const gchar* const PATHS[] = {"/p/a.c", "/p/b.py", "/p/c.txt", "/p/closed.c"};
static const gchar* const TASK_PATHS[] = {"/p/a.c", "/p/./a.c", "/p/x/../b.py", "/p/closed.c", "rel.c", "/p/c.txt", NULL};
static const gchar* const TEXTS[] = {
    "int main(void) {\n    return x\n}\n",
    "héllo wörld\n\n  café = 1;\nend",
    "a\n\n\nb c d\n",
    "",
    "x = foo(bar)  \n\tif y:\n        pass\n",
    "only one line",
};
static const gchar* const MESSAGES[] = {"expected ';'", "unused `x` *here*", "line one\nline two\r\n\tthree",
                                        "a_b [c] <d> #e |f \\g", "", "  spaced  out  "};
static const gchar* const SOURCES[] = {NULL, NULL, "clang", "pyflakes", ""};

/* A byte column inside a character makes GTK abort (in C as in Rust: the
 * columns are trusted). The only text with multi-byte characters is
 * TEXTS[1], and any buffer may hold it or show another path's diagnostics:
 * columns are moved to a character's start on its line (the line clamped
 * as iter_at() does); on ASCII text every byte is one. */
static gint snap(gint line, gint col) {
    gchar** lines = g_strsplit(TEXTS[1], "\n", -1);
    gint n = (gint)g_strv_length(lines);
    const gchar* l = lines[CLAMP(line, 0, n - 1)];
    gint len = (gint)strlen(l);
    if (col > 0 && col < len) {
        while (col > 0 && (l[col] & 0xC0) == 0x80) col--;
    }
    g_strfreev(lines);
    return col;
}

static LspDiagnostic* some_diag(void) {
    LspDiagnostic* d = g_new0(LspDiagnostic, 1);
    d->line = gtk_side_pick(6) - (gtk_side_pick(10) == 0 ? 2 : 0);
    d->column = gtk_side_pick(5) == 0 ? 40 : gtk_side_pick(14) - (gtk_side_pick(12) == 0 ? 3 : 0);
    gint shape = gtk_side_pick(5);
    if (shape == 0) { /* empty */
        d->end_line = d->line;
        d->end_column = d->column;
    } else if (shape == 1) { /* over lines */
        d->end_line = d->line + 1 + gtk_side_pick(2);
        d->end_column = gtk_side_pick(8);
    } else if (shape == 2) { /* backwards */
        d->end_line = d->line;
        d->end_column = d->column - 1 - gtk_side_pick(3);
    } else {
        d->end_line = d->line;
        d->end_column = d->column + 1 + gtk_side_pick(6);
    }
    d->column = snap(d->line, d->column);
    d->end_column = snap(d->end_line, d->end_column);
    d->severity = 1 + gtk_side_pick(4);
    d->message = g_strdup(GTK_SIDE_SOME(MESSAGES));
    d->source = g_strdup(GTK_SIDE_SOME(SOURCES));
    return d;
}

static void dump_diag(GString* s, const LspDiagnostic* d) {
    g_string_append_printf(s, "%d:%d-%d:%d s%d '%s' '%s'; ", d->line, d->column, d->end_line, d->end_column,
                           d->severity, d->message != NULL ? d->message : "(null)", d->source != NULL ? d->source : "(null)");
}

static void dump_tags(GString* s, GtkTextBuffer* buf) {
    static const gchar* const TAGS[] = {"lsp-error-line", "lsp-error", "lsp-warning", "lsp-info", "lsp-hint"};
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(buf);
    g_string_append_printf(s, "  tags %d:", gtk_text_tag_table_get_size(table));
    for (guint k = 0; k < G_N_ELEMENTS(TAGS); k++) {
        GtkTextTag* tag = gtk_text_tag_table_lookup(table, TAGS[k]);
        if (tag == NULL) continue;
        g_string_append_printf(s, " %s p%d [", TAGS[k], gtk_text_tag_get_priority(tag));
        GtkTextIter it; /* the toggles */
        gtk_text_buffer_get_start_iter(buf, &it);
        if (gtk_text_iter_has_tag(&it, tag)) g_string_append(s, "0 ");
        while (gtk_text_iter_forward_to_tag_toggle(&it, tag)) g_string_append_printf(s, "%d ", gtk_text_iter_get_offset(&it));
        g_string_append_c(s, ']');
        GValue v = G_VALUE_INIT;
        if (k > 0) {
            g_object_get_property(G_OBJECT(tag), "underline", (g_value_init(&v, PANGO_TYPE_UNDERLINE), &v));
            g_string_append_printf(s, " u%d", g_value_get_enum(&v));
            g_value_unset(&v);
        }
        gboolean set = FALSE;
        g_object_get(tag, k == 0 ? "paragraph-background-set" : "underline-rgba-set", &set, NULL);
        g_string_append_printf(s, " c%d", set);
    }
    g_string_append_c(s, '\n');
}

static void query(GString* s) {
    EditorTab* tab = tabs[gtk_side_pick(N_TABS)];
    if (gtk_side_pick(15) == 0) tab = NULL;
    const gchar* path = gtk_side_pick(8) == 0 ? "/p/none.c" : GTK_SIDE_SOME(PATHS);
    g_string_append_printf(s, "known %s %d\n", path, CALL(code_diag_known)(gtk_side_pick(20) == 0 ? NULL : app, path));
    GPtrArray* list = CALL(code_diag_file)(app, path);
    g_string_append(s, "file ");
    for (guint i = 0; list != NULL && i < list->len; i++) dump_diag(s, g_ptr_array_index(list, i));
    g_string_append_printf(s, "%s\n", list == NULL ? "(null)" : "");
    if (list != NULL) g_ptr_array_unref(list);
    for (gint k = 0; k < 3; k++) {
        gint line = gtk_side_pick(7) - 1;
        gint index = gtk_side_pick(16) - 1;
        GPtrArray* near = tab != NULL && tab->path != NULL ? CALL(code_diag_file)(app, tab->path) : NULL;
        if (near != NULL && gtk_side_pick(3) != 0) { /* aimed at a diagnostic: its start, its end, around */
            const LspDiagnostic* d = g_ptr_array_index(near, gtk_side_pick(near->len));
            gboolean end = gtk_side_pick(2);
            line = end ? d->end_line : d->line;
            index = (end ? d->end_column : d->column) + gtk_side_pick(3) - 1;
        }
        if (near != NULL) g_ptr_array_unref(near);
        gchar* at = CALL(code_diag_at)(app, tab, line, index);
        LspSeverity sev = 0;
        gchar* one = CALL(code_diag_line)(app, tab, line, gtk_side_pick(4) == 0 ? NULL : &sev);
        g_string_append_printf(s, "at %d:%d '%s' line '%s' s%d\n", line, index, at != NULL ? at : "(null)",
                               one != NULL ? one : "(null)", sev);
        g_free(at);
        g_free(one);
        gint ol = -9, oi = -9;
        LspDiagnostic* od = NULL;
        gboolean fw = gtk_side_pick(2);
        gboolean ok = CALL(code_diag_step)(app, tab, line, index, fw, gtk_side_pick(5) == 0 ? NULL : &ol,
                                           &oi, gtk_side_pick(3) == 0 ? NULL : &od);
        g_string_append_printf(s, "step %d: %d %d:%d ", fw, ok, ol, oi);
        if (od != NULL) {
            dump_diag(s, od);
            lsp_diagnostic_free(od);
        }
        g_string_append_c(s, '\n');
    }
    if (tab != NULL || gtk_side_pick(4) != 0) {
        guint e = 99, w = 99;
        CALL(code_diag_count)(app, tab, &e, &w);
        g_string_append_printf(s, "count %u %u\n", e, w);
    }
    GPtrArray* all = CALL(code_diag_all)(gtk_side_pick(20) == 0 ? NULL : app);
    g_string_append_printf(s, "all %u: ", all->len);
    for (guint i = 0; i < all->len; i++) {
        CodeDiagEntry* e = g_ptr_array_index(all, i);
        g_string_append_printf(s, "%s ", e->path);
        dump_diag(s, &e->diag);
    }
    g_string_append_c(s, '\n');
    g_ptr_array_unref(all);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
        app_events_subscribe(app, APP_EVENT_DIAGNOSTICS_CHANGED, on_diags);
        GtkTextBuffer* bufs[3];
        for (gint k = 0; k < 3; k++) {
            bufs[k] = gtk_text_buffer_new(NULL);
            gtk_text_buffer_set_text(bufs[k], GTK_SIDE_SOME(TEXTS), -1);
            if (gtk_side_pick(3) == 0) gtk_text_buffer_create_tag(bufs[k], "syntax", "weight", 700, NULL);
        }
        for (gint k = 0; k < N_TABS; k++) {
            tabs[k] = g_new0(EditorTab, 1);
            tabs[k]->path = k < 3 ? g_strdup(PATHS[k]) : gtk_side_pick(4) == 0 ? NULL : g_strdup("/p/./a.c");
            tabs[k]->buffer = bufs[k < 3 ? k : 0]; /* the last: a split of a.c */
            if (k != 1 || gtk_side_pick(3) != 0) app->editors = g_list_append(app->editors, tabs[k]);
        }
        GString* s = g_string_new(NULL);
        g_string_truncate(events, 0);
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(16);
            switch (what) {
            case 0: case 1: case 2: case 3: case 4: {
                gint k = gtk_side_pick(G_N_ELEMENTS(PATHS));
                GPtrArray* diags = NULL;
                if (gtk_side_pick(10) != 0) {
                    diags = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_diagnostic_free);
                    gint n = gtk_side_pick(6);
                    for (gint j = 0; j < n; j++) {
                        LspDiagnostic* d = some_diag();
                        g_ptr_array_add(diags, d);
                        if (gtk_side_pick(4) == 0) { /* a twin: the same place and severity, another message */
                            LspDiagnostic* t = g_new0(LspDiagnostic, 1);
                            *t = *d;
                            t->message = g_strdup_printf("twin %d", j);
                            t->source = g_strdup(d->source);
                            g_ptr_array_add(diags, t);
                        }
                    }
                }
                gint with = gtk_side_pick(3);
                GtkTextBuffer* buf = with == 0 && k < 3 ? bufs[k] : with == 1 ? bufs[gtk_side_pick(3)] : NULL;
                g_string_append_printf(s, "store %s %d diags %d", PATHS[k], with, diags != NULL ? (gint)diags->len : -1);
                CALL(code_diag_store)(gtk_side_pick(30) == 0 ? NULL : app, PATHS[k], buf, diags);
                break;
            }
            case 5: {
                const gchar* path = GTK_SIDE_SOME(PATHS);
                g_string_append_printf(s, "forget %s", path);
                CALL(code_diag_forget)(app, gtk_side_pick(20) == 0 ? NULL : path);
                break;
            }
            case 6: case 7: case 8: {
                GPtrArray* entries = NULL;
                if (gtk_side_pick(6) != 0) {
                    entries = g_ptr_array_new_with_free_func((GDestroyNotify)CALL(code_diag_entry_free));
                    gint n = gtk_side_pick(5);
                    for (gint j = 0; j < n; j++) {
                        CodeDiagEntry* e = g_new0(CodeDiagEntry, 1);
                        e->path = g_strdup(GTK_SIDE_SOME(TASK_PATHS));
                        LspDiagnostic* d = some_diag();
                        e->diag = *d;
                        g_free(d);
                        g_ptr_array_add(entries, e);
                    }
                }
                g_string_append_printf(s, "task %d", entries != NULL ? (gint)entries->len : -1);
                CALL(code_diag_set_task)(gtk_side_pick(30) == 0 ? NULL : app, entries);
                if (entries != NULL) g_ptr_array_unref(entries);
                break;
            }
            case 9: {
                gint k = gtk_side_pick(3);
                const gchar* path = gtk_side_pick(4) == 0 ? GTK_SIDE_SOME(PATHS) : PATHS[k];
                g_string_append_printf(s, "apply %d %s", k, path);
                CALL(code_diag_apply_buffer)(app, bufs[k], path);
                break;
            }
            case 10: {
                gint k = gtk_side_pick(3);
                gtk_text_buffer_set_text(bufs[k], GTK_SIDE_SOME(TEXTS), -1);
                g_string_append_printf(s, "text %d", k);
                break;
            }
            case 11:
                if (gtk_side_pick(3) == 0) {
                    g_string_append(s, "shutdown");
                    CALL(code_diag_shutdown)(gtk_side_pick(10) == 0 ? NULL : app);
                    break;
                }
                /* fall through */
            default:
                g_string_append(s, "query");
                break;
            }
            g_string_append_c(s, '\n');
            query(s);
            for (gint k = 0; k < 3; k++) dump_tags(s, bufs[k]);
            g_string_append_printf(s, "events %s\n", events->str);
            g_string_truncate(events, 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        CALL(code_diag_shutdown)(app);
        g_list_free(app->editors);
        for (gint k = 0; k < N_TABS; k++) {
            g_free(tabs[k]->path);
            g_free(tabs[k]);
        }
        for (gint k = 0; k < 3; k++) g_object_unref(bufs[k]);
        /* app leaks: its event table */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_diag", run);
}
