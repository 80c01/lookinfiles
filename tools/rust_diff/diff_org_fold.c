/* Differential test of org_fold (tools/rust_difftest.sh src/org/org_fold.c),
 * on the frame of gtk_side.h.
 *
 * Each round: an AppData whose preview shows an Org file, another file or
 * nothing (preview_state_set_file()), APP_EVENT_PREVIEW_STALE counted;
 * random steps: a heading line folded or unfolded (lines often the same,
 * negative and large ones), the global state cycled, the state and its
 * copy read (with or without the global out), the state freed (then used
 * again), a NULL app given to each function, the preview's file changed.
 * Compared after each step: what each call returned, the lines folded
 * (sorted, each found by GINT_TO_POINTER()), the global state, the copy
 * (a new table, the same lines), the events emitted; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "org/org_fold.h"
#include "core/app_events.h"
#include "preview/preview_state.h"
#include "gtk_side.h"

gboolean c_orgmode_toggle_heading_fold(AppData* app, gint file_line);
void c_orgmode_cycle_global_fold(AppData* app);
GHashTable* c_org_fold_state(AppData* app, gint* global);
GHashTable* c_org_fold_state_copy(AppData* app, gint* global);
void c_org_fold_free(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gint stale;

static void on_stale(AppData* app) {
    (void)app;
    stale++;
}

static gint cmp_int(gconstpointer a, gconstpointer b) {
    return *(const gint*)a - *(const gint*)b;
}

static void dump_lines(GString* s, GHashTable* t) {
    if (t == NULL) {
        g_string_append(s, " NULL");
        return;
    }
    GArray* a = g_array_new(FALSE, FALSE, sizeof(gint));
    GHashTableIter it;
    gpointer k;
    g_hash_table_iter_init(&it, t);
    while (g_hash_table_iter_next(&it, &k, NULL)) {
        gint v = GPOINTER_TO_INT(k);
        g_array_append_val(a, v);
    }
    g_array_sort(a, cmp_int);
    g_string_append_printf(s, " %u:", a->len);
    for (guint i = 0; i < a->len; i++) {
        gint v = g_array_index(a, gint, i);
        /* readers look lines up with GINT_TO_POINTER() */
        g_string_append_printf(s, " %d%s", v, g_hash_table_contains(t, GINT_TO_POINTER(v)) ? "" : "!");
    }
    g_array_unref(a);
}

static const gchar* const PATHS[] = {"/tmp/notes.org", "/tmp/NOTES.ORG", "/tmp/readme.md", "/tmp/x.org_archive", NULL};

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
        stale = 0;
        GString* s = g_string_new(NULL);
        gint steps = 1 + gtk_side_pick(30);
        for (gint k = 0; k < steps; k++) {
            gint step = gtk_side_pick(10);
            if (step <= 3) {
                gint line = gtk_side_pick(5) == 0 ? (gint)gtk_side_pick(100000) - 50000 : gtk_side_pick(6);
                gboolean r = CALL(orgmode_toggle_heading_fold)(gtk_side_pick(15) == 0 ? NULL : app, line);
                g_string_append_printf(s, "toggle %d -> %d", line, r);
            } else if (step == 4) {
                CALL(orgmode_cycle_global_fold)(gtk_side_pick(15) == 0 ? NULL : app);
                g_string_append(s, "cycle");
            } else if (step == 5) {
                gint global = -7;
                gboolean with = gtk_side_pick(4) > 0;
                GHashTable* t = CALL(org_fold_state)(gtk_side_pick(15) == 0 ? NULL : app, with ? &global : NULL);
                g_string_append_printf(s, "state global %d", global);
                dump_lines(s, t);
                g_string_append_printf(s, " same %d", t != NULL && t == org_fold_state(app, NULL));
            } else if (step == 6) {
                gint global = -7;
                gboolean with = gtk_side_pick(4) > 0;
                GHashTable* t = CALL(org_fold_state_copy)(gtk_side_pick(15) == 0 ? NULL : app, with ? &global : NULL);
                g_string_append_printf(s, "copy global %d", global);
                dump_lines(s, t);
                if (t != NULL) {
                    g_string_append_printf(s, " new %d", t != org_fold_state(app, NULL));
                    g_hash_table_unref(t);
                }
            } else if (step == 7) {
                CALL(org_fold_free)(gtk_side_pick(10) == 0 ? NULL : app);
                g_string_append_printf(s, "free -> %d", app->org_fold == NULL);
            } else {
                const gchar* p = GTK_SIDE_SOME(PATHS);
                preview_state_set_file(app, p, p != NULL ? "name" : NULL);
                g_string_append_printf(s, "file %s", p ? p : "NULL");
            }
            g_string_append_printf(s, " | stale %d\n", stale);
        }
        CALL(org_fold_free)(app);
        g_string_append_printf(s, "freed %d\n", app->org_fold == NULL);
        gchar* l = g_strdup_printf("round %u", round);
        gtk_side_record(l, s->str);
        g_free(l);
        g_string_free(s, TRUE);
        preview_state_free(app);
        app_events_free(app);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "org_fold", run);
}
