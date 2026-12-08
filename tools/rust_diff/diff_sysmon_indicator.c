/* Differential test of sysmon_indicator (tools/rust_difftest.sh
 * src/sysmon/sysmon_indicator.c), on the frame of gtk_side.h.
 *
 * The readings are this machine's /proc, read by each side at its own
 * time: in the texts compared (the label, the tooltip) a run of digits is
 * one '#', and they are hidden until a wait past the first reading, the chart's render is not compared. Each round: LOOKIN_SYSMON_FROZEN
 * set or not, an AppData with a notebook (the System Monitor tab opens in
 * it), one or two indicators in a window. Random steps: a click (the tab
 * opened, or closed when shown), the notebook's page changed, sync called
 * (NULL too), a wait past the 2 s tick (2.6 s), an indicator destroyed (its timer
 * goes with it). Compared after each step: the indicators' widget trees
 * (classes, visibility, the label, the tooltip), the notebook's pages and
 * current page, sysmon_tab_is_open(); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "sysmon/sysmon_indicator.h"
#include "sysmon/sysmon_tab.h"
#include "gtk_side.h"

GtkWidget* c_sysmon_indicator_new(AppData* app);
void c_sysmon_indicator_sync(GtkWidget* indicator, AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    GtkWidget* win;
    GtkWidget* box;
    GtkWidget* ind[2];
    gint n;
    AppData* app;
    gboolean known; /* frozen, or waited past the first reading */
} World;

/* The texts of the dump (label[...], tip[...]): a run of digits made one
 * '#' (9% and 10% alike); hidden whole while a reading may or may not have
 * come (known: the first reading is 2 s after the indicator is made) */
static gchar* clean_texts(const gchar* text, gboolean known) {
    GString* out = g_string_new(NULL);
    gint depth = 0;
    for (const gchar* p = text != NULL ? text : "(null)"; *p; p++) {
        if (*p == '[') {
            depth++;
            g_string_append_c(out, *p);
            if (!known && depth == 1) g_string_append_c(out, '*');
        } else if (*p == ']' && depth > 0) {
            depth--;
            g_string_append_c(out, *p);
        } else if (depth > 0 && !known) {
            continue;
        } else if (depth > 0 && g_ascii_isdigit(*p)) {
            if (out->len == 0 || out->str[out->len - 1] != '#') g_string_append_c(out, '#');
        } else {
            g_string_append_c(out, *p);
        }
    }
    return g_string_free(out, FALSE);
}

static void state(World* w, GString* s) {
    for (gint i = 0; i < w->n; i++) {
        if (w->ind[i] == NULL) {
            g_string_append_printf(s, "indicator %d: gone\n", i);
            continue;
        }
        gchar* dump = widget_dump(w->ind[i]);
        gchar* clean = clean_texts(dump, w->known);
        g_string_append_printf(s, "indicator %d:\n%s", i, clean);
        g_free(clean);
        g_free(dump);
    }
    GtkNotebook* nb = GTK_NOTEBOOK(w->app->notebook);
    g_string_append_printf(s, "pages %d current %d open %d sysmon page %d\n", gtk_notebook_get_n_pages(nb),
                           gtk_notebook_get_current_page(nb), sysmon_tab_is_open(w->app),
                           w->app->sysmon_page != NULL ? gtk_notebook_page_num(nb, w->app->sysmon_page) : -1);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.known = gtk_side_pick(3) == 0;
        if (w.known) g_setenv("LOOKIN_SYSMON_FROZEN", "1", TRUE);
        else g_unsetenv("LOOKIN_SYSMON_FROZEN");
        w.app = g_new0(AppData, 1);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 700, 400);
        GtkWidget* outer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        w.box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_box_append(GTK_BOX(outer), w.box);
        w.app->notebook = gtk_notebook_new();
        gtk_widget_set_vexpand(w.app->notebook, TRUE);
        gtk_notebook_append_page(GTK_NOTEBOOK(w.app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
        gtk_box_append(GTK_BOX(outer), w.app->notebook);
        w.app->window = GTK_WINDOW(w.win);
        w.n = 1 + gtk_side_pick(2);
        for (gint i = 0; i < w.n; i++) {
            w.ind[i] = CALL(sysmon_indicator_new)(w.app);
            g_object_add_weak_pointer(G_OBJECT(w.ind[i]), (gpointer*)&w.ind[i]);
            gtk_box_append(GTK_BOX(w.box), w.ind[i]);
        }
        gtk_window_set_child(GTK_WINDOW(w.win), outer);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 100);
        GString* s = g_string_new("build\n");
        state(&w, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 3 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(10);
            gint k = gtk_side_pick(w.n);
            g_string_append_printf(s, "step %d on %d: ", what, k);
            switch (what) {
            case 0:
            case 1:
            case 2: /* a click */
                g_string_append(s, "click");
                if (w.ind[k] != NULL) g_signal_emit_by_name(w.ind[k], "clicked");
                break;
            case 3: /* another page */
                g_string_append(s, "page 0");
                gtk_notebook_set_current_page(GTK_NOTEBOOK(w.app->notebook), 0);
                break;
            case 4:
            case 5:
            case 6: /* synced */
                g_string_append(s, "sync");
                for (gint j = 0; j < w.n; j++) {
                    if (w.ind[j] != NULL) CALL(sysmon_indicator_sync)(w.ind[j], w.app);
                }
                CALL(sysmon_indicator_sync)(NULL, w.app);
                break;
            case 7: /* a tick */
                g_string_append(s, "wait 2.6 s");
                gtk_side_wait(w.win, 2600);
                w.known = TRUE;
                break;
            case 8: /* destroyed */
                g_string_append(s, "destroy");
                if (w.ind[k] != NULL) gtk_box_remove(GTK_BOX(w.box), w.ind[k]);
                break;
            default:
                g_string_append(s, "nothing");
                break;
            }
            gtk_side_wait(w.win, 60);
            g_string_append_c(s, '\n');
            state(&w, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        for (gint i = 0; i < w.n; i++) {
            if (w.ind[i] != NULL) g_object_remove_weak_pointer(G_OBJECT(w.ind[i]), (gpointer*)&w.ind[i]);
        }
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 50);
        /* w.app kept: the System Monitor tab's readers may still hold it */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "sysmon_indicator", run);
}
